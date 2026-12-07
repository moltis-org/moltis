//! PDF text extraction for the `Read` tool.
//!
//! Intercepts `.pdf` files before the binary rejection and extracts
//! text per-page using the pure-Rust `pdf-extract` crate on bounded
//! in-memory bytes (supporting both host and sandboxed sessions).

use serde_json::{Map, Value, json};

use crate::{Result, error::Error};

/// Maximum pages allowed in a single PDF Read call.
pub(crate) const MAX_PDF_PAGES_PER_REQUEST: usize = 20;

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
        "detail": "The file may be encrypted, corrupted, not a valid PDF, or use an unsupported PDF feature.",
    })
}

fn build_continuation_hint(
    actual_end_page: usize,
    total_pages: usize,
    byte_truncated: bool,
) -> Option<String> {
    if actual_end_page < total_pages {
        let next_start = actual_end_page + 1;
        let next_end = (next_start + MAX_PDF_PAGES_PER_REQUEST - 1).min(total_pages);
        let range = if next_start == next_end {
            format!("{next_start}")
        } else {
            format!("{next_start}-{next_end}")
        };
        return Some(format!(
            "PDF output was truncated. Re-run Read with pages=\"{range}\" to continue."
        ));
    }
    if byte_truncated {
        return Some(
            "PDF text output exceeded the output byte limit and was truncated. \
             Re-run Read with a narrower `pages` range to read more."
                .to_string(),
        );
    }
    None
}

/// Extract text by pages from bounded in-memory PDF bytes. Returns a
/// structured payload with `kind: "pdf"` (or `kind: "pdf_error"` when the
/// bytes cannot be parsed as a PDF).
///
/// Works identically for both host and sandboxed sessions because it
/// operates solely on bytes already fetched through the caller's
/// host/sandbox boundary and never touches the filesystem.
pub(crate) async fn extract_pdf_from_bytes(
    file_path: &str,
    bytes: Vec<u8>,
    pages: Option<&str>,
    max_output_bytes: usize,
) -> Result<Value> {
    let requested_range = pages.map(parse_page_range).transpose()?;
    let file_path_owned = file_path.to_string();

    tokio::task::spawn_blocking(move || -> Result<Value> {
        let extracted = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            pdf_extract::extract_text_from_mem_by_pages(&bytes)
        }));

        let all_pages = match extracted {
            Ok(Ok(pages)) => pages,
            Ok(Err(e)) => {
                return Ok(pdf_error_payload(
                    &file_path_owned,
                    format!("failed to extract text from PDF: {e}"),
                ));
            },
            Err(_) => {
                return Ok(pdf_error_payload(
                    &file_path_owned,
                    "failed to extract text from PDF: parser panicked on malformed document"
                        .to_string(),
                ));
            },
        };

        let total_pages = all_pages.len();
        if total_pages == 0 {
            if let Some((start, _)) = requested_range {
                return Ok(json!({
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
                }));
            }
            return Ok(json!({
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
            }));
        }

        let (selected_pages, start_page, end_page) = if let Some((start, end)) = requested_range {
            let end = end.min(total_pages);
            if start > total_pages {
                return Ok(json!({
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
                }));
            }
            let page_count = end - start + 1;
            if page_count > MAX_PDF_PAGES_PER_REQUEST {
                return Err(Error::message(format!(
                    "page range {start}-{end} spans {page_count} pages; maximum is {MAX_PDF_PAGES_PER_REQUEST} per request"
                )));
            }
            (&all_pages[start - 1..end], start, end)
        } else {
            let end = total_pages.min(MAX_PDF_PAGES_PER_REQUEST);
            (&all_pages[..end], 1, end)
        };

        let selected_has_text = selected_pages.iter().any(|p| !p.trim().is_empty());
        if !selected_has_text {
            let doc_has_text = all_pages.iter().any(|p| !p.trim().is_empty());
            let message = if doc_has_text {
                "No extractable text found in the requested PDF pages. Those pages may be \
                 scanned or image-only; other pages in the document contain text."
            } else {
                "No extractable text found in this PDF. The document appears to be a scanned \
                 or image-only PDF (no extractable text layer)."
            };
            let truncated = end_page < total_pages;
            let mut payload = Map::from_iter([
                ("kind".to_string(), json!("pdf")),
                ("file_path".to_string(), json!(file_path_owned)),
                ("total_pages".to_string(), json!(total_pages)),
                ("pages_returned".to_string(), json!(selected_pages.len())),
                ("start_page".to_string(), json!(start_page)),
                ("end_page".to_string(), json!(end_page)),
                ("truncated".to_string(), json!(truncated)),
                ("has_text".to_string(), json!(false)),
                ("content".to_string(), json!("")),
                ("message".to_string(), json!(message)),
            ]);
            if let Some(hint) = build_continuation_hint(end_page, total_pages, false) {
                payload.insert("continuation_hint".to_string(), json!(hint));
            }
            return Ok(Value::Object(payload));
        }

        // Build content with page markers while respecting the output byte cap.
        let mut content = String::new();
        let mut rendered_pages = 0usize;
        let mut byte_truncated = false;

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
                let combined = format!("{header}{body}");
                content.push_str(truncate_utf8(&combined, max_output_bytes));
                rendered_pages = 1;
                byte_truncated = true;
                break;
            } else {
                byte_truncated = true;
                break;
            }
        }

        let actual_end_page = if rendered_pages == 0 {
            start_page
        } else {
            start_page + rendered_pages - 1
        };
        let truncated = byte_truncated || actual_end_page < total_pages;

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
        if let Some(hint) = build_continuation_hint(actual_end_page, total_pages, byte_truncated) {
            payload.insert("continuation_hint".to_string(), json!(hint));
        }
        Ok(Value::Object(payload))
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
            "4 0 obj\n<< /Length {}{filter_entry} >>\nstream\n",
            stream_bytes.len()
        )
        .into_bytes();
        obj4.extend_from_slice(&stream_bytes);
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
            extract_pdf_from_bytes,
            test_fixtures::{minimal_valid_pdf_with_catalog_nesting, multi_page_pdf},
        },
        crate::fs::shared::MAX_READ_OUTPUT_BYTES,
    };

    #[tokio::test]
    async fn read_pdf_extracts_text_from_valid_pdf() {
        let bytes =
            minimal_valid_pdf_with_catalog_nesting(Some("Hello Moltis Security"), 10, false);
        let result = extract_pdf_from_bytes("/tmp/valid.pdf", bytes, None, MAX_READ_OUTPUT_BYTES)
            .await
            .unwrap();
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
        let result =
            extract_pdf_from_bytes("/tmp/compressed.pdf", bytes, None, MAX_READ_OUTPUT_BYTES)
                .await
                .unwrap();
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
    async fn read_pdf_reports_scanned_pdf_without_text_layer() {
        let bytes = minimal_valid_pdf_with_catalog_nesting(None, 0, false);
        let result = extract_pdf_from_bytes("/tmp/scan.pdf", bytes, None, MAX_READ_OUTPUT_BYTES)
            .await
            .unwrap();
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

        let result = extract_pdf_from_bytes("/tmp/big.pdf", bytes, None, 250)
            .await
            .unwrap();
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
    async fn read_pdf_handles_deeply_nested_pdf_without_stack_overflow() {
        // Regression coverage for lopdf < 0.42.0 stack overflow on deeply nested
        // PDF objects (Dependabot alert #158). Uses the exact same structurally
        // valid PDF (with valid xref/trailer/startxref) as the passing control
        // test above, differing only in exceeding lopdf's MAX_NESTING_DEPTH (100).
        let bytes =
            minimal_valid_pdf_with_catalog_nesting(Some("Hello Moltis Security"), 8_000, false);

        let result = extract_pdf_from_bytes("/tmp/nested.pdf", bytes, None, MAX_READ_OUTPUT_BYTES)
            .await
            .unwrap();
        assert_eq!(result["kind"], "pdf_error");
        let err = result["error"].as_str().unwrap();
        assert!(
            err.contains("failed to extract text from PDF"),
            "unexpected error payload: {err}"
        );
    }

    #[tokio::test]
    async fn read_pdf_rejects_corrupt_and_non_pdf_bytes_cleanly() {
        let plain = extract_pdf_from_bytes(
            "/tmp/fake.pdf",
            b"not actually a pdf".to_vec(),
            None,
            MAX_READ_OUTPUT_BYTES,
        )
        .await
        .unwrap();
        assert_eq!(plain["kind"], "pdf_error");

        let truncated = extract_pdf_from_bytes(
            "/tmp/corrupt.pdf",
            b"%PDF-1.4\n1 0 obj\n<< /Broken".to_vec(),
            None,
            MAX_READ_OUTPUT_BYTES,
        )
        .await
        .unwrap();
        assert_eq!(truncated["kind"], "pdf_error");
    }
}
