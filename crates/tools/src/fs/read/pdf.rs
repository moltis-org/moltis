//! PDF text extraction for the `Read` tool.
//!
//! Intercepts `.pdf` files before the binary rejection and extracts
//! text per-page using the pure-Rust `pdf-extract` crate on bounded
//! in-memory bytes (supporting both host and sandboxed sessions).
//!
//! Decompression and text-amplification guards live in [`super::pdf_guard`].

use {
    serde_json::{Map, Value, json},
    std::io,
};

use {
    super::pdf_guard::{
        BoundedTextWriter, LoadBudgetGuard, MAX_PDF_EXTRACTED_PAGE_BYTES,
        MAX_PDF_EXTRACTED_TOTAL_BYTES, validate_loaded_document, validate_objstm_during_load,
        validate_xref_chain_before_load,
    },
    crate::{Result, error::Error},
};

#[cfg(test)]
pub(crate) use super::pdf_guard::MAX_PDF_DECOMPRESSED_STREAM_BYTES;

/// Maximum pages allowed in a single PDF Read call.
pub(crate) const MAX_PDF_PAGES_PER_REQUEST: usize = 20;

/// Maximum byte length of a single resumable chunk when paginating an
/// oversized PDF page via `offset`.
const PDF_CHUNK_MAX_BYTES: usize = 2_000;

/// Typed result of PDF extraction so callers (metrics, FsState tracking)
/// branch on Rust types rather than serialized JSON strings.
pub(crate) enum PdfExtractOutcome {
    Extracted {
        payload: Value,
        start_page: usize,
        end_page: usize,
    },
    Error {
        payload: Value,
    },
}

/// Parse a page-range string like `"1-5"`, `"3"`, or `"10-20"` into a
/// `(start, end)` pair (1-indexed, inclusive).
pub(crate) fn parse_page_range(raw: &str) -> Result<(usize, usize)> {
    let raw = raw.trim();
    if let Some((start_str, end_str)) = raw.split_once('-') {
        let start: usize = start_str
            .trim()
            .parse()
            .map_err(|_| Error::message(format!("invalid page range start: '{start_str}'")))?;
        let end: usize = end_str
            .trim()
            .parse()
            .map_err(|_| Error::message(format!("invalid page range end: '{end_str}'")))?;
        if start == 0 || end == 0 {
            return Err(Error::message(
                "page numbers are 1-indexed (0 is not valid)",
            ));
        }
        if start > end {
            return Err(Error::message(format!(
                "page range start ({start}) must be <= end ({end})"
            )));
        }
        Ok((start, end))
    } else {
        let page: usize = raw
            .parse()
            .map_err(|_| Error::message(format!("invalid page number: '{raw}'")))?;
        if page == 0 {
            return Err(Error::message(
                "page numbers are 1-indexed (0 is not valid)",
            ));
        }
        Ok((page, page))
    }
}

fn truncate_utf8(s: &str, max_bytes: usize) -> &str {
    if s.len() <= max_bytes {
        return s;
    }
    let mut end = max_bytes;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

fn pdf_error_payload(file_path: &str, error: String) -> Value {
    json!({
        "kind": "pdf_error",
        "file_path": file_path,
        "error": error,
        "detail": "The file may be encrypted, corrupted, not a valid PDF, exceed safe decompression limits, or use an unsupported PDF feature.",
    })
}

fn extract_page_text_bounded(
    doc: &pdf_extract::Document,
    page_num: u32,
    page_budget: usize,
) -> std::result::Result<String, String> {
    let mut writer = BoundedTextWriter::new(page_budget);
    let outcome = {
        let dyn_writer: &mut dyn io::Write = &mut writer;
        let mut output = pdf_extract::PlainTextOutput::new(dyn_writer);
        pdf_extract::output_doc_page(doc, &mut output, page_num)
    };
    if writer.exceeded {
        return Err(format!(
            "PDF page {page_num} extracted text exceeds safety limit ({page_budget} bytes)"
        ));
    }
    outcome.map_err(|e| format!("failed to extract text from PDF page {page_num}: {e}"))?;
    Ok(String::from_utf8(writer.buf)
        .unwrap_or_else(|e| String::from_utf8_lossy(&e.into_bytes()).into_owned()))
}

/// Split a page's text into resumable chunks (`\n`-delimited lines, with any
/// single line longer than `chunk_cap` split on UTF-8 char boundaries) so even
/// a single giant line on a 1-page PDF can be resumed via `offset`.
fn split_page_chunks(text: &str, chunk_cap: usize) -> Vec<&str> {
    let cap = chunk_cap.max(1);
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }
    let mut chunks = Vec::new();
    for line in trimmed.split('\n') {
        if line.len() <= cap {
            chunks.push(line);
            continue;
        }
        let mut rest = line;
        while !rest.is_empty() {
            let piece = truncate_utf8(rest, cap);
            if piece.is_empty() {
                let Some(ch) = rest.chars().next() else {
                    break;
                };
                let len = ch.len_utf8();
                chunks.push(&rest[..len]);
                rest = &rest[len..];
            } else {
                chunks.push(piece);
                rest = &rest[piece.len()..];
            }
        }
    }
    chunks
}

struct PartialPageRender {
    content: String,
    partial_page: bool,
    next_offset: Option<usize>,
    total_chunks: usize,
}

fn render_single_page_from_offset(
    page_num: usize,
    page_text: &str,
    offset: usize,
    max_output_bytes: usize,
) -> PartialPageRender {
    let header = format!("--- Page {page_num} ---\n");
    let body_budget = max_output_bytes.saturating_sub(header.len());
    let chunk_cap = body_budget.clamp(1, PDF_CHUNK_MAX_BYTES);
    let chunks = split_page_chunks(page_text, chunk_cap);
    let total_chunks = chunks.len();

    let start_idx = offset.saturating_sub(1);
    if start_idx >= total_chunks {
        return PartialPageRender {
            content: String::new(),
            partial_page: false,
            next_offset: None,
            total_chunks,
        };
    }

    let mut content = String::new();
    if header.len() <= max_output_bytes {
        content.push_str(&header);
    } else {
        content.push_str(truncate_utf8(&header, max_output_bytes));
    }

    let mut rendered_chunks = 0usize;
    for chunk in &chunks[start_idx..] {
        let sep = if rendered_chunks == 0 {
            ""
        } else {
            "\n"
        };
        let needed = sep.len() + chunk.len();
        if content.len().saturating_add(needed) <= max_output_bytes {
            content.push_str(sep);
            content.push_str(chunk);
            rendered_chunks += 1;
        } else if rendered_chunks == 0 {
            let remaining = max_output_bytes.saturating_sub(content.len());
            if remaining > 0 {
                content.push_str(truncate_utf8(chunk, remaining));
            }
            rendered_chunks = 1;
            break;
        } else {
            break;
        }
    }

    let next_idx = start_idx + rendered_chunks;
    let partial_page = next_idx < total_chunks;
    let next_offset = partial_page.then_some(next_idx + 1);

    PartialPageRender {
        content,
        partial_page,
        next_offset,
        total_chunks,
    }
}

fn build_next_pages_range(next_start: usize, total_pages: usize) -> String {
    let next_end = (next_start + MAX_PDF_PAGES_PER_REQUEST - 1).min(total_pages);
    if next_start == next_end {
        format!("{next_start}")
    } else {
        format!("{next_start}-{next_end}")
    }
}

fn build_continuation_hint(
    actual_end_page: usize,
    total_pages: usize,
    partial_page: bool,
    next_offset: Option<usize>,
) -> Option<String> {
    if partial_page && let Some(next_off) = next_offset {
        if actual_end_page < total_pages {
            let next_range = build_next_pages_range(actual_end_page + 1, total_pages);
            return Some(format!(
                "Page {actual_end_page} exceeded the output byte limit and was partially \
                 returned. Re-run Read with pages=\"{actual_end_page}\" and offset={next_off} \
                 to continue reading page {actual_end_page} (or pages=\"{next_range}\" to skip \
                 to subsequent pages)."
            ));
        }
        return Some(format!(
            "Page {actual_end_page} exceeded the output byte limit and was partially \
             returned. Re-run Read with pages=\"{actual_end_page}\" and offset={next_off} \
             to continue reading this page."
        ));
    }

    if actual_end_page < total_pages {
        let range = build_next_pages_range(actual_end_page + 1, total_pages);
        return Some(format!(
            "PDF output was truncated. Re-run Read with pages=\"{range}\" to continue."
        ));
    }

    None
}

/// Extract text by pages from bounded in-memory PDF bytes. Returns a typed
/// [`PdfExtractOutcome`] so callers can inspect success/failure and page bounds
/// without parsing serialized JSON strings.
///
/// Works identically for both host and sandboxed sessions because it operates
/// solely on bytes already fetched through the caller's host/sandbox boundary
/// and never touches the filesystem.
pub(crate) async fn extract_pdf_from_bytes(
    file_path: &str,
    bytes: Vec<u8>,
    pages: Option<&str>,
    offset: usize,
    max_output_bytes: usize,
) -> Result<PdfExtractOutcome> {
    let requested_range = pages.map(parse_page_range).transpose()?;
    let file_path_owned = file_path.to_string();
    let offset = offset.max(1);

    tokio::task::spawn_blocking(move || -> Result<PdfExtractOutcome> {
        let xref_budget_used = match validate_xref_chain_before_load(&bytes) {
            Ok(used) => used,
            Err(reason) => {
                return Ok(PdfExtractOutcome::Error {
                    payload: pdf_error_payload(
                        &file_path_owned,
                        format!("failed to extract text from PDF: {reason}"),
                    ),
                });
            },
        };

        let budget_guard = LoadBudgetGuard::enter(xref_budget_used);
        let loaded = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            pdf_extract::Document::load_mem_with_options(
                &bytes,
                pdf_extract::LoadOptions::with_filter(validate_objstm_during_load),
            )
        }));
        let budget_after_load = budget_guard.total_used();
        drop(budget_guard);

        let mut doc = match loaded {
            Ok(Ok(doc)) => doc,
            Ok(Err(e)) => {
                return Ok(PdfExtractOutcome::Error {
                    payload: pdf_error_payload(
                        &file_path_owned,
                        format!("failed to extract text from PDF: {e}"),
                    ),
                });
            },
            Err(_) => {
                return Ok(PdfExtractOutcome::Error {
                    payload: pdf_error_payload(
                        &file_path_owned,
                        "failed to extract text from PDF: parser panicked on malformed document"
                            .to_string(),
                    ),
                });
            },
        };

        if doc.is_encrypted() && doc.decrypt("").is_err() {
            return Ok(PdfExtractOutcome::Error {
                payload: pdf_error_payload(
                    &file_path_owned,
                    "failed to extract text from PDF: document is encrypted and requires a password"
                        .to_string(),
                ),
            });
        }

        if let Err(reason) = validate_loaded_document(&doc, budget_after_load) {
            return Ok(PdfExtractOutcome::Error {
                payload: pdf_error_payload(
                    &file_path_owned,
                    format!("failed to extract text from PDF: {reason}"),
                ),
            });
        }

        let total_pages = doc.get_pages().len();
        if total_pages == 0 {
            if let Some((start, _)) = requested_range {
                return Ok(PdfExtractOutcome::Extracted {
                    payload: json!({
                        "kind": "pdf",
                        "file_path": file_path_owned,
                        "total_pages": 0,
                        "pages_returned": 0,
                        "start_page": start,
                        "end_page": 0,
                        "truncated": false,
                        "has_text": false,
                        "content": "",
                        "error": format!("start page {start} exceeds total pages 0"),
                    }),
                    start_page: start,
                    end_page: 0,
                });
            }
            return Ok(PdfExtractOutcome::Extracted {
                payload: json!({
                    "kind": "pdf",
                    "file_path": file_path_owned,
                    "total_pages": 0,
                    "pages_returned": 0,
                    "start_page": 0,
                    "end_page": 0,
                    "truncated": false,
                    "has_text": false,
                    "content": "",
                    "message": "This PDF contains no pages or extractable text.",
                }),
                start_page: 0,
                end_page: 0,
            });
        }

        let (start_page, end_page) = if let Some((start, end)) = requested_range {
            let end = end.min(total_pages);
            if start > total_pages {
                return Ok(PdfExtractOutcome::Extracted {
                    payload: json!({
                        "kind": "pdf",
                        "file_path": file_path_owned,
                        "total_pages": total_pages,
                        "pages_returned": 0,
                        "start_page": start,
                        "end_page": end,
                        "truncated": false,
                        "has_text": false,
                        "content": "",
                        "error": format!("start page {start} exceeds total pages {total_pages}"),
                    }),
                    start_page: start,
                    end_page: end,
                });
            }
            let page_count = end - start + 1;
            if page_count > MAX_PDF_PAGES_PER_REQUEST {
                return Err(Error::message(format!(
                    "page range {start}-{end} spans {page_count} pages; maximum is {MAX_PDF_PAGES_PER_REQUEST} per request"
                )));
            }
            (start, end)
        } else {
            (1, total_pages.min(MAX_PDF_PAGES_PER_REQUEST))
        };

        // Extract only the requested page range with strict per-page and total
        // text budgets. When resuming a partial page (`offset > 1`), only
        // extract `start_page` so we don't waste work on subsequent pages.
        let extract_end = if offset > 1 { start_page } else { end_page };
        let mut selected_pages = Vec::with_capacity(extract_end - start_page + 1);
        let mut total_extracted_bytes = 0usize;

        for page_num in start_page..=extract_end {
            let page_num_u32 = u32::try_from(page_num)
                .map_err(|_| Error::message(format!("page number {page_num} overflows u32")))?;
            let remaining_total =
                MAX_PDF_EXTRACTED_TOTAL_BYTES.saturating_sub(total_extracted_bytes);
            let page_budget = MAX_PDF_EXTRACTED_PAGE_BYTES.min(remaining_total);

            let extracted = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                extract_page_text_bounded(&doc, page_num_u32, page_budget)
            }));
            let page_text = match extracted {
                Ok(Ok(text)) => text,
                Ok(Err(reason)) => {
                    return Ok(PdfExtractOutcome::Error {
                        payload: pdf_error_payload(&file_path_owned, reason),
                    });
                },
                Err(_) => {
                    return Ok(PdfExtractOutcome::Error {
                        payload: pdf_error_payload(
                            &file_path_owned,
                            "failed to extract text from PDF: parser panicked on malformed document"
                                .to_string(),
                        ),
                    });
                },
            };
            total_extracted_bytes = total_extracted_bytes.saturating_add(page_text.len());
            selected_pages.push(page_text);
        }

        let selected_has_text = selected_pages.iter().any(|p| !p.trim().is_empty());
        if !selected_has_text {
            let checked_whole_doc = start_page == 1 && extract_end == total_pages;
            let message = if checked_whole_doc {
                "No extractable text found in this PDF. The document appears to be a scanned \
                 or image-only PDF (no extractable text layer)."
            } else {
                "No extractable text found in the requested PDF pages. Those pages may be \
                 scanned or image-only; try reading other pages if the document has more."
            };
            let truncated = extract_end < total_pages;
            let mut payload = Map::from_iter([
                ("kind".to_string(), json!("pdf")),
                ("file_path".to_string(), json!(file_path_owned)),
                ("total_pages".to_string(), json!(total_pages)),
                ("pages_returned".to_string(), json!(selected_pages.len())),
                ("start_page".to_string(), json!(start_page)),
                ("end_page".to_string(), json!(extract_end)),
                ("truncated".to_string(), json!(truncated)),
                ("has_text".to_string(), json!(false)),
                ("content".to_string(), json!("")),
                ("message".to_string(), json!(message)),
            ]);
            if let Some(hint) = build_continuation_hint(extract_end, total_pages, false, None) {
                payload.insert("continuation_hint".to_string(), json!(hint));
            }
            return Ok(PdfExtractOutcome::Extracted {
                payload: Value::Object(payload),
                start_page,
                end_page: extract_end,
            });
        }

        // Resuming within a single oversized page (`offset > 1`).
        if offset > 1 {
            let partial = render_single_page_from_offset(
                start_page,
                &selected_pages[0],
                offset,
                max_output_bytes,
            );
            let truncated = partial.partial_page || start_page < total_pages;
            let mut payload = Map::from_iter([
                ("kind".to_string(), json!("pdf")),
                ("file_path".to_string(), json!(file_path_owned)),
                ("total_pages".to_string(), json!(total_pages)),
                ("pages_returned".to_string(), json!(1usize)),
                ("start_page".to_string(), json!(start_page)),
                ("end_page".to_string(), json!(start_page)),
                ("truncated".to_string(), json!(truncated)),
                ("partial_page".to_string(), json!(partial.partial_page)),
                ("has_text".to_string(), json!(true)),
                ("content".to_string(), json!(partial.content)),
            ]);
            if let Some(next_off) = partial.next_offset {
                payload.insert("next_offset".to_string(), json!(next_off));
            } else if offset > partial.total_chunks {
                payload.insert(
                    "message".to_string(),
                    json!(format!(
                        "offset {offset} exceeds the end of page {start_page} ({} chunks)",
                        partial.total_chunks
                    )),
                );
            }
            if let Some(hint) = build_continuation_hint(
                start_page,
                total_pages,
                partial.partial_page,
                partial.next_offset,
            ) {
                payload.insert("continuation_hint".to_string(), json!(hint));
            }
            return Ok(PdfExtractOutcome::Extracted {
                payload: Value::Object(payload),
                start_page,
                end_page: start_page,
            });
        }

        // Normal multi-page assembly: include complete pages until the byte
        // budget is reached. If the very first page exceeds `max_output_bytes`,
        // switch to resumable chunk pagination for that page so no text is lost.
        let mut content = String::new();
        let mut rendered_pages = 0usize;
        let mut partial_page = false;
        let mut next_offset: Option<usize> = None;

        for (idx, page_text) in selected_pages.iter().enumerate() {
            let page_num = start_page + idx;
            let separator = if content.is_empty() { "" } else { "\n\n" };
            let header = format!("{separator}--- Page {page_num} ---\n");
            let body = page_text.trim();
            let needed = header.len() + body.len();

            if content.len().saturating_add(needed) <= max_output_bytes {
                content.push_str(&header);
                content.push_str(body);
                rendered_pages += 1;
            } else if rendered_pages == 0 {
                let partial =
                    render_single_page_from_offset(page_num, page_text, 1, max_output_bytes);
                content = partial.content;
                rendered_pages = 1;
                partial_page = partial.partial_page;
                next_offset = partial.next_offset;
                break;
            } else {
                break;
            }
        }

        let actual_end_page = if rendered_pages == 0 {
            start_page
        } else {
            start_page + rendered_pages - 1
        };
        let truncated = partial_page || actual_end_page < total_pages;

        let mut payload = Map::from_iter([
            ("kind".to_string(), json!("pdf")),
            ("file_path".to_string(), json!(file_path_owned)),
            ("total_pages".to_string(), json!(total_pages)),
            ("pages_returned".to_string(), json!(rendered_pages)),
            ("start_page".to_string(), json!(start_page)),
            ("end_page".to_string(), json!(actual_end_page)),
            ("truncated".to_string(), json!(truncated)),
            ("has_text".to_string(), json!(true)),
            ("content".to_string(), json!(content)),
        ]);
        if partial_page {
            payload.insert("partial_page".to_string(), json!(true));
        }
        if let Some(next_off) = next_offset {
            payload.insert("next_offset".to_string(), json!(next_off));
        }
        if let Some(hint) =
            build_continuation_hint(actual_end_page, total_pages, partial_page, next_offset)
        {
            payload.insert("continuation_hint".to_string(), json!(hint));
        }

        Ok(PdfExtractOutcome::Extracted {
            payload: Value::Object(payload),
            start_page,
            end_page: actual_end_page,
        })
    })
    .await
    .map_err(|e| Error::message(format!("PDF extraction task failed: {e}")))?
}

#[allow(clippy::unwrap_used, clippy::expect_used)]
#[cfg(test)]
pub(crate) mod test_fixtures {
    use std::io::Write as _;

    /// Build a minimal structurally valid single-page PDF containing `text`
    /// (or no text operators when `text` is `None`, simulating a scanned/blank PDF).
    pub(crate) fn minimal_valid_pdf_with_catalog_nesting(
        text: Option<&str>,
        array_depth: usize,
        compress: bool,
    ) -> Vec<u8> {
        let raw_stream = match text {
            Some(t) => format!("BT /F1 12 Tf 72 720 Td ({t}) Tj ET").into_bytes(),
            None => Vec::new(),
        };
        let (stream_bytes, filter_entry) = if compress {
            let mut encoder =
                flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
            encoder.write_all(&raw_stream).unwrap();
            (encoder.finish().unwrap(), " /Filter /FlateDecode")
        } else {
            (raw_stream, "")
        };

        build_single_stream_pdf(&stream_bytes, filter_entry, array_depth)
    }

    /// Build a single-page PDF with arbitrary raw stream bytes and filter spec.
    pub(crate) fn build_single_stream_pdf(
        stream_bytes: &[u8],
        filter_entry: &str,
        array_depth: usize,
    ) -> Vec<u8> {
        build_single_stream_pdf_with_eol(stream_bytes, filter_entry, array_depth, "\n")
    }

    /// Build a single-page PDF with a customizable `stream` line ending (e.g.
    /// `"   \r"` to test `space0 + CR` parser parity).
    pub(crate) fn build_single_stream_pdf_with_eol(
        stream_bytes: &[u8],
        filter_entry: &str,
        array_depth: usize,
        stream_eol: &str,
    ) -> Vec<u8> {
        let nested_entry = if array_depth == 0 {
            String::new()
        } else {
            let mut s = String::with_capacity(array_depth * 2 + 8);
            s.push_str(" /Extra ");
            s.extend(std::iter::repeat_n('[', array_depth));
            s.extend(std::iter::repeat_n(']', array_depth));
            s
        };

        let mut obj4 = format!(
            "4 0 obj\n<< /Length {}{filter_entry} >>\nstream{stream_eol}",
            stream_bytes.len()
        )
        .into_bytes();
        obj4.extend_from_slice(stream_bytes);
        obj4.extend_from_slice(b"\nendstream\nendobj\n");

        let objects: Vec<Vec<u8>> = vec![
            b"1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n".to_vec(),
            b"2 0 obj\n<< /Type /Pages /Kids [3 0 R] /Count 1 >>\nendobj\n".to_vec(),
            b"3 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R /Resources << /Font << /F1 5 0 R >> >> >>\nendobj\n".to_vec(),
            obj4,
            b"5 0 obj\n<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>\nendobj\n".to_vec(),
        ];

        assemble_pdf(&objects, &nested_entry)
    }

    /// Build a structurally valid multi-page PDF where each entry in `pages`
    /// is optional text for that page (`None` produces a blank/scanned page).
    pub(crate) fn multi_page_pdf(pages: &[Option<&str>]) -> Vec<u8> {
        let font_obj_num = 3 + pages.len() * 2;
        let kids: String = (0..pages.len())
            .map(|i| format!("{} 0 R", 3 + i * 2))
            .collect::<Vec<_>>()
            .join(" ");

        let mut objects: Vec<Vec<u8>> = Vec::with_capacity(font_obj_num);
        objects.push(b"1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n".to_vec());
        objects.push(
            format!(
                "2 0 obj\n<< /Type /Pages /Kids [{kids}] /Count {} >>\nendobj\n",
                pages.len()
            )
            .into_bytes(),
        );

        for (i, text) in pages.iter().enumerate() {
            let page_num = 3 + i * 2;
            let content_num = page_num + 1;
            objects.push(
                format!(
                    "{page_num} 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents {content_num} 0 R /Resources << /Font << /F1 {font_obj_num} 0 R >> >> >>\nendobj\n"
                )
                .into_bytes(),
            );
            let stream = match text {
                Some(t) => format!("BT /F1 12 Tf 72 720 Td ({t}) Tj ET"),
                None => String::new(),
            };
            objects.push(
                format!(
                    "{content_num} 0 obj\n<< /Length {} >>\nstream\n{stream}\nendstream\nendobj\n",
                    stream.len()
                )
                .into_bytes(),
            );
        }

        objects.push(
            format!(
                "{font_obj_num} 0 obj\n<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>\nendobj\n"
            )
            .into_bytes(),
        );

        assemble_pdf(&objects, "")
    }

    fn assemble_pdf(objects: &[Vec<u8>], nested_entry: &str) -> Vec<u8> {
        let mut out = b"%PDF-1.4\n".to_vec();
        let mut offsets = Vec::with_capacity(objects.len());
        for obj in objects {
            offsets.push(out.len());
            out.extend_from_slice(obj);
        }
        let xref_offset = out.len();
        out.extend_from_slice(
            format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1).as_bytes(),
        );
        for offset in offsets {
            out.extend_from_slice(format!("{offset:010} 00000 n \n").as_bytes());
        }
        out.extend_from_slice(
            format!(
                "trailer\n<< /Size {}{nested_entry} /Root 1 0 R >>\nstartxref\n{xref_offset}\n%%EOF\n",
                objects.len() + 1
            )
            .as_bytes(),
        );
        out
    }
}

#[allow(clippy::unwrap_used, clippy::expect_used)]
#[cfg(test)]
mod tests {
    use {
        super::{
            MAX_PDF_DECOMPRESSED_STREAM_BYTES, PdfExtractOutcome, extract_pdf_from_bytes,
            test_fixtures::{
                build_single_stream_pdf, build_single_stream_pdf_with_eol,
                minimal_valid_pdf_with_catalog_nesting, multi_page_pdf,
            },
        },
        crate::fs::shared::MAX_READ_OUTPUT_BYTES,
        std::io::Write as _,
    };

    fn into_payload(outcome: PdfExtractOutcome) -> serde_json::Value {
        match outcome {
            PdfExtractOutcome::Extracted { payload, .. } | PdfExtractOutcome::Error { payload } => {
                payload
            },
        }
    }

    #[tokio::test]
    async fn read_pdf_extracts_text_from_valid_pdf() {
        let bytes =
            minimal_valid_pdf_with_catalog_nesting(Some("Hello Moltis Security"), 10, false);
        let outcome =
            extract_pdf_from_bytes("/tmp/valid.pdf", bytes, None, 1, MAX_READ_OUTPUT_BYTES)
                .await
                .unwrap();
        assert!(matches!(outcome, PdfExtractOutcome::Extracted { .. }));
        let result = into_payload(outcome);
        assert_eq!(result["kind"], "pdf");
        assert_eq!(result["total_pages"], 1);
        assert_eq!(result["pages_returned"], 1);
        assert_eq!(result["has_text"], true);
        assert_eq!(result["truncated"], false);
        assert!(
            result["content"]
                .as_str()
                .unwrap()
                .contains("Hello Moltis Security")
        );
    }

    #[tokio::test]
    async fn read_pdf_extracts_text_from_flate_compressed_pdf() {
        let bytes =
            minimal_valid_pdf_with_catalog_nesting(Some("Compressed Invoice Total 420"), 0, true);
        let result = into_payload(
            extract_pdf_from_bytes("/tmp/compressed.pdf", bytes, None, 1, MAX_READ_OUTPUT_BYTES)
                .await
                .unwrap(),
        );
        assert_eq!(result["kind"], "pdf");
        assert_eq!(result["has_text"], true);
        assert!(
            result["content"]
                .as_str()
                .unwrap()
                .contains("Compressed Invoice Total 420")
        );
    }

    #[tokio::test]
    async fn read_pdf_allows_ordinary_text_mentioning_lzw_decode() {
        let bytes =
            minimal_valid_pdf_with_catalog_nesting(Some("See /LZWDecode for details"), 0, false);
        let outcome = extract_pdf_from_bytes(
            "/tmp/mention-lzw.pdf",
            bytes,
            None,
            1,
            MAX_READ_OUTPUT_BYTES,
        )
        .await
        .unwrap();
        assert!(matches!(outcome, PdfExtractOutcome::Extracted { .. }));
        let result = into_payload(outcome);
        assert_eq!(result["kind"], "pdf");
        assert_eq!(result["has_text"], true);
        assert!(
            result["content"]
                .as_str()
                .unwrap()
                .contains("See /LZWDecode for details")
        );
    }

    #[tokio::test]
    async fn read_pdf_reports_scanned_pdf_without_text_layer() {
        let bytes = minimal_valid_pdf_with_catalog_nesting(None, 0, false);
        let result = into_payload(
            extract_pdf_from_bytes("/tmp/scan.pdf", bytes, None, 1, MAX_READ_OUTPUT_BYTES)
                .await
                .unwrap(),
        );
        assert_eq!(result["kind"], "pdf");
        assert_eq!(result["total_pages"], 1);
        assert_eq!(result["pages_returned"], 1);
        assert_eq!(result["has_text"], false);
        assert_eq!(result["content"], "");
        let msg = result["message"].as_str().unwrap().to_ascii_lowercase();
        assert!(
            msg.contains("scanned") || msg.contains("no extractable text"),
            "unexpected scan message: {msg}"
        );
    }

    #[tokio::test]
    async fn read_pdf_truncates_output_at_byte_cap_with_continuation_hint() {
        let page1 = "A".repeat(200);
        let page2 = "B".repeat(200);
        let bytes = multi_page_pdf(&[Some(&page1), Some(&page2)]);

        let result = into_payload(
            extract_pdf_from_bytes("/tmp/big.pdf", bytes, None, 1, 250)
                .await
                .unwrap(),
        );
        assert_eq!(result["kind"], "pdf");
        assert_eq!(result["total_pages"], 2);
        assert_eq!(result["pages_returned"], 1);
        assert_eq!(result["start_page"], 1);
        assert_eq!(result["end_page"], 1);
        assert_eq!(result["truncated"], true);
        assert!(result["content"].as_str().unwrap().len() <= 250);
        assert!(
            result["continuation_hint"]
                .as_str()
                .unwrap()
                .contains("pages=\"2\"")
        );
    }

    #[tokio::test]
    async fn read_pdf_resumes_partial_oversized_page_without_losing_content() {
        let page1 = format!("{}{}", "A".repeat(120), "Z".repeat(120));
        let page2 = "SecondPageMarker";
        let bytes = multi_page_pdf(&[Some(&page1), Some(page2)]);

        let first = into_payload(
            extract_pdf_from_bytes("/tmp/huge-page.pdf", bytes.clone(), None, 1, 160)
                .await
                .unwrap(),
        );
        assert_eq!(first["kind"], "pdf");
        assert_eq!(first["truncated"], true);
        assert_eq!(first["partial_page"], true);
        assert_eq!(first["start_page"], 1);
        assert_eq!(first["end_page"], 1);
        let next_offset = first["next_offset"]
            .as_u64()
            .expect("partial page should expose next_offset") as usize;
        let hint = first["continuation_hint"].as_str().unwrap();
        assert!(
            hint.contains("pages=\"1\"") && hint.contains(&format!("offset={next_offset}")),
            "continuation hint must resume page 1 before moving to page 2: {hint}"
        );

        let second = into_payload(
            extract_pdf_from_bytes("/tmp/huge-page.pdf", bytes, Some("1"), next_offset, 160)
                .await
                .unwrap(),
        );
        assert_eq!(second["kind"], "pdf");
        assert_eq!(second["partial_page"], false);
        assert_eq!(second["truncated"], true);
        assert!(second["content"].as_str().unwrap().contains("ZZZZ"));
        assert!(
            second["continuation_hint"]
                .as_str()
                .unwrap()
                .contains("pages=\"2\"")
        );
    }

    #[tokio::test]
    async fn read_pdf_rejects_flate_decompression_bomb() {
        let mut encoder = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::best());
        let zeros = vec![b'0'; 64 * 1024];
        let mut written = 0usize;
        while written <= MAX_PDF_DECOMPRESSED_STREAM_BYTES + 256 * 1024 {
            encoder.write_all(&zeros).unwrap();
            written += zeros.len();
        }
        let bomb_stream = encoder.finish().unwrap();
        assert!(
            bomb_stream.len() < 100 * 1024,
            "compressed bomb should stay tiny on disk"
        );
        let pdf_bytes = build_single_stream_pdf(&bomb_stream, " /Filter /FlateDecode", 0);

        let outcome =
            extract_pdf_from_bytes("/tmp/bomb.pdf", pdf_bytes, None, 1, MAX_READ_OUTPUT_BYTES)
                .await
                .unwrap();
        assert!(matches!(outcome, PdfExtractOutcome::Error { .. }));
        let result = into_payload(outcome);
        assert_eq!(result["kind"], "pdf_error");
        assert!(
            result["error"]
                .as_str()
                .unwrap()
                .contains("maximum decompressed size"),
            "unexpected bomb error: {result}"
        );
    }

    #[tokio::test]
    async fn read_pdf_rejects_flate_bomb_with_embedded_fake_endstream_and_lone_cr() {
        // Construct a valid zlib stream whose first deflate block is a
        // non-final stored block holding the literal 9 bytes `endstream`,
        // followed immediately by a compressed 9 MiB bomb, preceded by
        // `stream   \r` (trailing spaces + lone CR). A naive `endstream`
        // scanner would stop after 9 bytes and miss the bomb.
        let mut raw_deflate_bomb =
            flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::best());
        let zeros = vec![b'0'; 64 * 1024];
        let mut written = 0usize;
        while written <= MAX_PDF_DECOMPRESSED_STREAM_BYTES + 256 * 1024 {
            raw_deflate_bomb.write_all(&zeros).unwrap();
            written += zeros.len();
        }
        let bomb_block = raw_deflate_bomb.finish().unwrap();

        let mut crafted_zlib = vec![
            0x78, 0x9c, // zlib header
            0x00, // BFINAL=0, BTYPE=00 (non-final stored block)
            0x09, 0x00, // LEN = 9
            0xf6, 0xff, // NLEN = !9
        ];
        crafted_zlib.extend_from_slice(b"endstream");
        crafted_zlib.extend_from_slice(&bomb_block);

        assert!(
            crafted_zlib
                .windows(b"endstream".len())
                .any(|w| w == b"endstream"),
            "crafted stream must contain literal 'endstream' bytes"
        );

        let pdf_bytes =
            build_single_stream_pdf_with_eol(&crafted_zlib, " /Filter /FlateDecode", 0, "   \r");
        let outcome = extract_pdf_from_bytes(
            "/tmp/fake-endstream-bomb.pdf",
            pdf_bytes,
            None,
            1,
            MAX_READ_OUTPUT_BYTES,
        )
        .await
        .unwrap();
        assert!(matches!(outcome, PdfExtractOutcome::Error { .. }));
        let result = into_payload(outcome);
        assert_eq!(result["kind"], "pdf_error");
        assert!(
            result["error"]
                .as_str()
                .unwrap()
                .contains("maximum decompressed size"),
            "unexpected fake-endstream bomb error: {result}"
        );
    }

    #[tokio::test]
    async fn read_pdf_rejects_lzw_including_hex_escaped_filter_name() {
        let pdf_bytes = build_single_stream_pdf(b"dummy", " /Filter /L#5aWDecode", 0);
        let outcome =
            extract_pdf_from_bytes("/tmp/lzw.pdf", pdf_bytes, None, 1, MAX_READ_OUTPUT_BYTES)
                .await
                .unwrap();
        assert!(matches!(outcome, PdfExtractOutcome::Error { .. }));
        let result = into_payload(outcome);
        assert_eq!(result["kind"], "pdf_error");
        assert!(
            result["error"].as_str().unwrap().contains("LZWDecode"),
            "unexpected LZW error: {result}"
        );
    }

    #[tokio::test]
    async fn read_pdf_rejects_disallowed_filters_indirect_and_obj_in_string() {
        // 1. ASCIIHexDecode-wrapped FlateDecode, RunLengthDecode, short names,
        //    indirect `/Filter`, and `( obj )` string literal hiding `/Filter`.
        for filter_spec in [
            " /Filter [/ASCIIHexDecode /FlateDecode]",
            " /Filter /RunLengthDecode",
            " /Filter /Fl",
            " /Filter /AHx",
            " /Filter 99 0 R",
            " /Type /XRef /Filter /LZWDecode /Note ( obj )",
        ] {
            let pdf_bytes = build_single_stream_pdf(b"789c", filter_spec, 0);
            let outcome = extract_pdf_from_bytes(
                "/tmp/disallowed.pdf",
                pdf_bytes,
                None,
                1,
                MAX_READ_OUTPUT_BYTES,
            )
            .await
            .unwrap();
            assert!(
                matches!(outcome, PdfExtractOutcome::Error { .. }),
                "expected filter spec '{filter_spec}' to be rejected"
            );
        }

        // 2. Duplicate `/Filter` keys in an `/XRef` stream dictionary are
        //    rejected fail-closed before `Document::load_mem`.
        let mut dup_xref = b"%PDF-1.5\n".to_vec();
        let xref_offset = dup_xref.len();
        dup_xref.extend_from_slice(
            format!(
                "1 0 obj\n<< /Type /XRef /Size 2 /W [1 2 1] /Length 4 /Filter /FlateDecode /Filter [] >>\nstream\n789c\nendstream\nendobj\nstartxref\n{xref_offset}\n%%EOF\n"
            )
            .as_bytes(),
        );
        let dup_outcome = extract_pdf_from_bytes(
            "/tmp/dup-xref-filter.pdf",
            dup_xref,
            None,
            1,
            MAX_READ_OUTPUT_BYTES,
        )
        .await
        .unwrap();
        assert!(matches!(dup_outcome, PdfExtractOutcome::Error { .. }));
    }

    #[tokio::test]
    async fn read_pdf_enforces_document_wide_ascii85_work_budget() {
        // 5 streams × ~7.2 MiB of ASCII85 `z` runs (= 36 MiB > 32 MiB total budget)
        // inside a structurally valid PDF must fail fast against the shared
        // document-wide work budget.
        let z_run = vec![b'z'; 1_800_000];
        let mut objects: Vec<Vec<u8>> = vec![
            b"1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n".to_vec(),
            b"2 0 obj\n<< /Type /Pages /Kids [3 0 R] /Count 1 >>\nendobj\n".to_vec(),
            b"3 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R >>\nendobj\n".to_vec(),
        ];
        for obj_num in 4..=8 {
            let mut obj = format!(
                "{obj_num} 0 obj\n<< /Length {} /Filter /ASCII85Decode >>\nstream\n",
                z_run.len() + 2
            )
            .into_bytes();
            obj.extend_from_slice(&z_run);
            obj.extend_from_slice(b"~>\nendstream\nendobj\n");
            objects.push(obj);
        }
        let mut fake_pdf = b"%PDF-1.4\n".to_vec();
        let mut offsets = Vec::new();
        for obj in &objects {
            offsets.push(fake_pdf.len());
            fake_pdf.extend_from_slice(obj);
        }
        let xref_offset = fake_pdf.len();
        fake_pdf.extend_from_slice(
            format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1).as_bytes(),
        );
        for off in offsets {
            fake_pdf.extend_from_slice(format!("{off:010} 00000 n \n").as_bytes());
        }
        fake_pdf.extend_from_slice(
            format!(
                "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref_offset}\n%%EOF\n",
                objects.len() + 1
            )
            .as_bytes(),
        );

        let outcome = extract_pdf_from_bytes(
            "/tmp/ascii85-budget.pdf",
            fake_pdf,
            None,
            1,
            MAX_READ_OUTPUT_BYTES,
        )
        .await
        .unwrap();
        assert!(matches!(outcome, PdfExtractOutcome::Error { .. }));
        let result = into_payload(outcome);
        assert_eq!(result["kind"], "pdf_error");
        assert!(
            result["error"]
                .as_str()
                .unwrap()
                .contains("maximum decoded size"),
            "expected ASCII85 budget error, got: {result}"
        );
    }

    #[tokio::test]
    async fn read_pdf_allows_page_text_with_many_stream_keywords() {
        // An uncompressed page containing 5,000 occurrences of `stream\n` in
        // ordinary text (> MAX_PDF_STREAMS = 4,096) must not be mistaken for
        // 5,000 PDF stream objects.
        let mut raw_stream = String::from("BT /F1 12 Tf 72 720 Td (hello stream) Tj ");
        for _ in 0..5_000 {
            raw_stream.push_str("(stream\n) Tj ");
        }
        raw_stream.push_str("ET");
        let pdf_bytes = build_single_stream_pdf(raw_stream.as_bytes(), "", 0);

        let outcome = extract_pdf_from_bytes(
            "/tmp/many-stream-words.pdf",
            pdf_bytes,
            None,
            1,
            MAX_READ_OUTPUT_BYTES,
        )
        .await
        .unwrap();
        assert!(matches!(outcome, PdfExtractOutcome::Extracted { .. }));
        let result = into_payload(outcome);
        assert_eq!(result["kind"], "pdf");
        assert_eq!(result["has_text"], true);
        assert!(result["content"].as_str().unwrap().contains("hello stream"));
    }

    #[tokio::test]
    async fn read_pdf_allows_stream_dict_string_literal_containing_double_lt() {
        // `<< /Length N /Note (<< hello) >>` contains `<<` inside a literal
        // string; dictionary discovery must select the outer `<< ... >>`.
        let raw_stream = b"BT /F1 12 Tf 72 720 Td (Note with double lt ok) Tj ET";
        let pdf_bytes = build_single_stream_pdf(raw_stream, " /Note (<< hello)", 0);

        let outcome = extract_pdf_from_bytes(
            "/tmp/dict-string-lt.pdf",
            pdf_bytes,
            None,
            1,
            MAX_READ_OUTPUT_BYTES,
        )
        .await
        .unwrap();
        assert!(matches!(outcome, PdfExtractOutcome::Extracted { .. }));
        let result = into_payload(outcome);
        assert_eq!(result["kind"], "pdf");
        assert!(
            result["content"]
                .as_str()
                .unwrap()
                .contains("Note with double lt ok")
        );
    }

    #[tokio::test]
    async fn read_pdf_rejects_padded_xref_stream_bomb() {
        // Even with >64 KiB of whitespace or `%` comments separating `>>` from
        // `stream` in an `/XRef` stream, forward parsing from `startxref`
        // catches the FlateDecode bomb before `Document::load_mem` runs.
        let mut encoder = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::best());
        let zeros = vec![b'0'; 64 * 1024];
        let mut written = 0usize;
        while written <= MAX_PDF_DECOMPRESSED_STREAM_BYTES + 256 * 1024 {
            encoder.write_all(&zeros).unwrap();
            written += zeros.len();
        }
        let bomb_stream = encoder.finish().unwrap();

        let space_pad = " ".repeat(70 * 1024);
        let comment_pad = format!("\n%{}\n", "a".repeat(70 * 1024));
        for gap in [space_pad, comment_pad] {
            let mut pdf = b"%PDF-1.5\n".to_vec();
            let xref_offset = pdf.len();
            pdf.extend_from_slice(
                format!(
                    "1 0 obj\n<< /Type /XRef /Size 2 /W [1 2 1] /Length {} /Filter /FlateDecode >>",
                    bomb_stream.len()
                )
                .as_bytes(),
            );
            pdf.extend_from_slice(gap.as_bytes());
            pdf.extend_from_slice(b"stream\n");
            pdf.extend_from_slice(&bomb_stream);
            pdf.extend_from_slice(
                format!("\nendstream\nendobj\nstartxref\n{xref_offset}\n%%EOF\n").as_bytes(),
            );

            let outcome = extract_pdf_from_bytes(
                "/tmp/padded-xref-bomb.pdf",
                pdf,
                None,
                1,
                MAX_READ_OUTPUT_BYTES,
            )
            .await
            .unwrap();
            assert!(matches!(outcome, PdfExtractOutcome::Error { .. }));
            let result = into_payload(outcome);
            assert_eq!(result["kind"], "pdf_error");
            assert!(
                result["error"]
                    .as_str()
                    .unwrap()
                    .contains("maximum decompressed size"),
                "expected padded XRef bomb rejection, got: {result}"
            );
        }
    }

    #[tokio::test]
    async fn read_pdf_allows_valid_comments_with_double_lt_and_avoids_quadratic_scan() {
        // Regression for both:
        // 1. `<< /Length N % << hello\n>>\nstream\n` (valid comment inside stream dict)
        // 2. 20,000 `<< ` tokens inside a 60 KiB comment (must stay O(n)).
        let raw_stream = b"BT /F1 12 Tf 72 720 Td (Comment with many double lt ok) Tj ET";
        let many_lt_comment = format!(" % {} hello\n", "<< ".repeat(20_000));
        let pdf_bytes = build_single_stream_pdf(raw_stream, &many_lt_comment, 0);

        let outcome = extract_pdf_from_bytes(
            "/tmp/many-lt-comment.pdf",
            pdf_bytes,
            None,
            1,
            MAX_READ_OUTPUT_BYTES,
        )
        .await
        .unwrap();
        assert!(matches!(outcome, PdfExtractOutcome::Extracted { .. }));
        let result = into_payload(outcome);
        assert_eq!(result["kind"], "pdf");
        assert!(
            result["content"]
                .as_str()
                .unwrap()
                .contains("Comment with many double lt ok")
        );
    }

    #[tokio::test]
    async fn read_pdf_rejects_malformed_ascii85_mid_group_z_and_overflow() {
        // Mid-group `z` (`abz`) and u32 overflow (`uuuuu`) in an ASCII85
        // stream must fail closed instead of returning empty bytes.
        for bad_ascii85 in [b"abz~>".as_slice(), b"uuuuu~>".as_slice()] {
            let pdf_bytes =
                build_single_stream_pdf(bad_ascii85, " /Filter [/ASCII85Decode /FlateDecode]", 0);
            let outcome = extract_pdf_from_bytes(
                "/tmp/bad-ascii85.pdf",
                pdf_bytes,
                None,
                1,
                MAX_READ_OUTPUT_BYTES,
            )
            .await
            .unwrap();
            assert!(matches!(outcome, PdfExtractOutcome::Error { .. }));
            let result = into_payload(outcome);
            assert_eq!(result["kind"], "pdf_error");
            assert!(
                result["error"]
                    .as_str()
                    .unwrap()
                    .contains("invalid ASCII85"),
                "expected fail-closed ASCII85 error, got: {result}"
            );
        }
    }

    #[tokio::test]
    async fn read_pdf_rejects_comment_spoofed_dict_hiding_flate_bomb() {
        // Regression for `% << /Note (\n1 0 obj\n<< /Type /XRef /Length N /Filter /FlateDecode % )\n>>\nstream\n`:
        // a fake `<<` inside an earlier `%` comment must not hide the real
        // stream dictionary's `/Filter /FlateDecode` bomb.
        let mut encoder = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::best());
        let zeros = vec![b'0'; 64 * 1024];
        let mut written = 0usize;
        while written <= MAX_PDF_DECOMPRESSED_STREAM_BYTES + 256 * 1024 {
            encoder.write_all(&zeros).unwrap();
            written += zeros.len();
        }
        let bomb_stream = encoder.finish().unwrap();

        let mut pdf = b"%PDF-1.5\n% << /Note (\n".to_vec();
        let xref_offset = pdf.len();
        pdf.extend_from_slice(
            format!(
                "1 0 obj\n<< /Type /XRef /Size 2 /W [1 2 1] /Length {} /Filter /FlateDecode % )\n>>\nstream\n",
                bomb_stream.len()
            )
            .as_bytes(),
        );
        pdf.extend_from_slice(&bomb_stream);
        pdf.extend_from_slice(
            format!("\nendstream\nendobj\nstartxref\n{xref_offset}\n%%EOF\n").as_bytes(),
        );

        let outcome = extract_pdf_from_bytes(
            "/tmp/comment-spoof-bomb.pdf",
            pdf,
            None,
            1,
            MAX_READ_OUTPUT_BYTES,
        )
        .await
        .unwrap();
        assert!(matches!(outcome, PdfExtractOutcome::Error { .. }));
        let result = into_payload(outcome);
        assert_eq!(result["kind"], "pdf_error");
        assert!(
            result["error"]
                .as_str()
                .unwrap()
                .contains("maximum decompressed size"),
            "expected comment-spoofed bomb to be rejected, got: {result}"
        );
    }

    #[tokio::test]
    async fn read_pdf_rejects_chained_flate_filters() {
        let mut inner = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
        inner.write_all(b"BT /F1 12 Tf (nested) Tj ET").unwrap();
        let once = inner.finish().unwrap();

        let mut outer = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
        outer.write_all(&once).unwrap();
        let twice = outer.finish().unwrap();

        let pdf_bytes = build_single_stream_pdf(&twice, " /Filter [/FlateDecode /FlateDecode]", 0);
        let outcome = extract_pdf_from_bytes(
            "/tmp/chained.pdf",
            pdf_bytes,
            None,
            1,
            MAX_READ_OUTPUT_BYTES,
        )
        .await
        .unwrap();
        assert!(matches!(outcome, PdfExtractOutcome::Error { .. }));
        let result = into_payload(outcome);
        assert_eq!(result["kind"], "pdf_error");
    }

    #[tokio::test]
    async fn read_pdf_handles_deeply_nested_pdf_without_stack_overflow() {
        // Regression coverage for lopdf < 0.42.0 stack overflow on deeply nested
        // PDF objects (Dependabot alert #158). Uses the exact same structurally
        // valid PDF (with valid xref/trailer/startxref) as the passing control
        // test above, differing only in exceeding lopdf's MAX_NESTING_DEPTH (100).
        let bytes =
            minimal_valid_pdf_with_catalog_nesting(Some("Hello Moltis Security"), 8_000, false);

        let outcome =
            extract_pdf_from_bytes("/tmp/nested.pdf", bytes, None, 1, MAX_READ_OUTPUT_BYTES)
                .await
                .unwrap();
        assert!(matches!(outcome, PdfExtractOutcome::Error { .. }));
        let result = into_payload(outcome);
        assert_eq!(result["kind"], "pdf_error");
        let err = result["error"].as_str().unwrap();
        assert!(
            err.contains("failed to extract text from PDF"),
            "unexpected error payload: {err}"
        );
    }

    #[tokio::test]
    async fn read_pdf_rejects_corrupt_and_non_pdf_bytes_cleanly() {
        let plain = into_payload(
            extract_pdf_from_bytes(
                "/tmp/fake.pdf",
                b"not actually a pdf".to_vec(),
                None,
                1,
                MAX_READ_OUTPUT_BYTES,
            )
            .await
            .unwrap(),
        );
        assert_eq!(plain["kind"], "pdf_error");

        let truncated = into_payload(
            extract_pdf_from_bytes(
                "/tmp/corrupt.pdf",
                b"%PDF-1.4\n1 0 obj\n<< /Broken".to_vec(),
                None,
                1,
                MAX_READ_OUTPUT_BYTES,
            )
            .await
            .unwrap(),
        );
        assert_eq!(truncated["kind"], "pdf_error");
    }
}
