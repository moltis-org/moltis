//! PDF text extraction for the `Read` tool.
//!
//! Intercepts `.pdf` files before the binary rejection and extracts
//! text per-page using the pure-Rust `pdf-extract` crate.

use {
    serde_json::{Value, json},
    tokio::fs,
};

use crate::{Result, error::Error, fs::shared::require_absolute};

/// Maximum pages allowed in a single PDF Read call.
const MAX_PDF_PAGES_PER_REQUEST: usize = 20;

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

/// Read a PDF file and extract text by pages. Returns a structured
/// payload with `kind: "pdf"`.
///
/// Uses the `pdf-extract` crate which is pure Rust and works on all
/// platforms without native dependencies.
pub(crate) async fn read_pdf(file_path: &str, pages: Option<&str>) -> Result<Value> {
    require_absolute(file_path, "file_path")?;

    let path = std::path::PathBuf::from(file_path);
    if !fs::try_exists(&path).await.unwrap_or(false) {
        return Ok(json!({
            "kind": "not_found",
            "file_path": file_path,
            "error": "file does not exist",
            "detail": "",
        }));
    }

    let path_for_blocking = path.clone();
    let pages_owned = pages.map(str::to_string);

    tokio::task::spawn_blocking(move || -> Result<Value> {
        let all_pages = match pdf_extract::extract_text_by_pages(&path_for_blocking) {
            Ok(pages) => pages,
            Err(e) => {
                return Ok(json!({
                    "kind": "pdf_error",
                    "file_path": path_for_blocking.to_string_lossy(),
                    "error": format!("failed to extract text from PDF: {e}"),
                    "detail": "The file may be encrypted, corrupted, or use an unsupported PDF feature.",
                }));
            },
        };

        let total_pages = all_pages.len();

        let (selected_pages, start_page, end_page) = if let Some(ref range_str) = pages_owned {
            let (start, end) = parse_page_range(range_str)?;
            let end = end.min(total_pages);
            if start > total_pages {
                return Ok(json!({
                    "kind": "pdf",
                    "file_path": path_for_blocking.to_string_lossy(),
                    "total_pages": total_pages,
                    "pages_returned": 0,
                    "start_page": start,
                    "end_page": end,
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
            let selected: Vec<&str> = all_pages[start - 1..end]
                .iter()
                .map(String::as_str)
                .collect();
            (selected, start, end)
        } else {
            // No pages specified: return all, capped at MAX_PDF_PAGES_PER_REQUEST.
            let end = total_pages.min(MAX_PDF_PAGES_PER_REQUEST);
            let selected: Vec<&str> = all_pages[..end]
                .iter()
                .map(String::as_str)
                .collect();
            (selected, 1, end)
        };

        // Build content with page markers.
        let mut content = String::new();
        for (idx, page_text) in selected_pages.iter().enumerate() {
            let page_num = start_page + idx;
            if !content.is_empty() {
                content.push_str("\n\n");
            }
            content.push_str(&format!("--- Page {page_num} ---\n"));
            content.push_str(page_text.trim());
        }

        Ok(json!({
            "kind": "pdf",
            "file_path": path_for_blocking.to_string_lossy(),
            "total_pages": total_pages,
            "pages_returned": selected_pages.len(),
            "start_page": start_page,
            "end_page": end_page,
            "truncated": end_page < total_pages,
            "content": content,
        }))
    })
    .await
    .map_err(|e| Error::message(format!("PDF extraction task failed: {e}")))?
}

#[allow(clippy::unwrap_used, clippy::expect_used)]
#[cfg(test)]
mod tests {
    use super::read_pdf;

    fn minimal_valid_pdf_with_catalog_nesting(text: &str, array_depth: usize) -> Vec<u8> {
        let stream = format!("BT /F1 12 Tf 72 720 Td ({text}) Tj ET");
        let nested_entry = if array_depth == 0 {
            String::new()
        } else {
            let mut s = String::with_capacity(array_depth * 2 + 8);
            s.push_str(" /Extra ");
            s.extend(std::iter::repeat_n('[', array_depth));
            s.extend(std::iter::repeat_n(']', array_depth));
            s
        };
        let objects = [
            "1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n".to_string(),
            "2 0 obj\n<< /Type /Pages /Kids [3 0 R] /Count 1 >>\nendobj\n".to_string(),
            "3 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R /Resources << /Font << /F1 5 0 R >> >> >>\nendobj\n".to_string(),
            format!(
                "4 0 obj\n<< /Length {} >>\nstream\n{stream}\nendstream\nendobj\n",
                stream.len()
            ),
            "5 0 obj\n<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>\nendobj\n".to_string(),
        ];

        let mut out = b"%PDF-1.4\n".to_vec();
        let mut offsets = Vec::with_capacity(objects.len());
        for obj in &objects {
            offsets.push(out.len());
            out.extend_from_slice(obj.as_bytes());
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

    #[tokio::test]
    async fn read_pdf_extracts_text_from_valid_pdf() {
        let dir = tempfile::tempdir().unwrap();
        let pdf_path = dir.path().join("valid.pdf");
        // Verify structurally valid PDF including modest array nesting within lopdf's limit.
        std::fs::write(
            &pdf_path,
            minimal_valid_pdf_with_catalog_nesting("Hello Moltis Security", 10),
        )
        .unwrap();

        let result = read_pdf(pdf_path.to_str().unwrap(), None).await.unwrap();
        assert_eq!(result["kind"], "pdf");
        assert_eq!(result["total_pages"], 1);
        assert_eq!(result["pages_returned"], 1);
        assert!(
            result["content"]
                .as_str()
                .unwrap()
                .contains("Hello Moltis Security")
        );
    }

    #[tokio::test]
    async fn read_pdf_handles_deeply_nested_pdf_without_stack_overflow() {
        // Regression coverage for lopdf < 0.42.0 stack overflow on deeply nested
        // PDF objects (Dependabot alert #158). Uses the exact same structurally
        // valid PDF (with valid xref/trailer/startxref) as the passing control
        // test above, differing only in exceeding lopdf's MAX_NESTING_DEPTH (100).
        let dir = tempfile::tempdir().unwrap();
        let pdf_path = dir.path().join("nested.pdf");
        std::fs::write(
            &pdf_path,
            minimal_valid_pdf_with_catalog_nesting("Hello Moltis Security", 8_000),
        )
        .unwrap();

        let result = read_pdf(pdf_path.to_str().unwrap(), None).await.unwrap();
        assert_eq!(result["kind"], "pdf_error");
        let err = result["error"].as_str().unwrap();
        assert!(
            err.contains("failed to extract text from PDF"),
            "unexpected error payload: {err}"
        );
    }
}
