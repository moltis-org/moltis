use axum::{
    http::header,
    response::{IntoResponse, Response},
};

/// Build a `Content-Disposition` header value for a session media file.
///
/// Uses `inline` for safe types browsers can render natively (raster images,
/// audio, PDF, plain text) and `attachment` for active/scriptable content
/// (`text/html`, `image/svg+xml`, XML, archives, unknown binary) so opening the
/// media URL directly cannot execute scripts on our origin.
pub(super) fn media_content_disposition(filename: &str, content_type: &str) -> String {
    let base_type = content_type
        .split(';')
        .next()
        .unwrap_or(content_type)
        .trim()
        .to_ascii_lowercase();
    let is_safe_inline_image = base_type.starts_with("image/")
        && !base_type.contains("svg")
        && !base_type.ends_with("+xml");
    let inline = is_safe_inline_image
        || base_type.starts_with("audio/")
        || matches!(
            base_type.as_str(),
            "application/pdf" | "text/plain" | "text/csv" | "text/markdown"
        );
    let disposition = if inline {
        "inline"
    } else {
        "attachment"
    };
    // Sanitise filename for the header (strip quotes, newlines, semicolons,
    // backslashes — all of which can break or inject Content-Disposition).
    let safe_name: String = filename
        .chars()
        .filter(|c| *c != '"' && *c != '\n' && *c != '\r' && *c != ';' && *c != '\\')
        .collect();
    format!("{disposition}; filename=\"{safe_name}\"")
}

/// Restrictive CSP for user/session media served from `/api/sessions/.../media/...`.
///
/// Prevents script execution even if a client ignores `Content-Disposition: attachment`
/// or navigates directly to an uploaded SVG/HTML/XML document.
pub(super) fn media_content_security_policy(content_type: &str) -> &'static str {
    let base_type = content_type
        .split(';')
        .next()
        .unwrap_or(content_type)
        .trim()
        .to_ascii_lowercase();
    if base_type == "application/pdf" {
        "default-src 'none'; script-src 'none'"
    } else {
        "default-src 'none'; sandbox"
    }
}

/// Build an HTTP response for a session media payload with hardened security
/// headers (`Content-Disposition`, `Content-Security-Policy`, and
/// `X-Content-Type-Options: nosniff`).
pub(super) fn build_media_response(filename: &str, data: Vec<u8>) -> Response {
    let content_type = filename
        .rsplit('.')
        .next()
        .and_then(moltis_media::mime::mime_from_extension)
        .unwrap_or("application/octet-stream");
    let disposition = media_content_disposition(filename, content_type);
    let csp = media_content_security_policy(content_type);
    (
        [
            (header::CONTENT_TYPE, content_type.to_string()),
            (header::CONTENT_DISPOSITION, disposition),
            (header::CONTENT_SECURITY_POLICY, csp.to_string()),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff".to_string()),
        ],
        data,
    )
        .into_response()
}

#[allow(clippy::unwrap_used, clippy::expect_used)]
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn content_disposition_inline_for_pdf() {
        let result = media_content_disposition("report.pdf", "application/pdf");
        assert!(result.starts_with("inline;"));
        assert!(result.contains("report.pdf"));
    }

    #[test]
    fn content_disposition_inline_for_text() {
        let result = media_content_disposition("notes.txt", "text/plain");
        assert!(result.starts_with("inline;"));
    }

    #[test]
    fn content_disposition_attachment_for_html() {
        // HTML is forced to attachment to prevent stored XSS.
        let result = media_content_disposition("page.html", "text/html");
        assert!(result.starts_with("attachment;"));
    }

    #[test]
    fn content_disposition_attachment_for_svg() {
        // SVG can contain executable <script> tags and must never be served inline.
        for (name, ct) in [
            ("pwn.svg", "image/svg+xml"),
            ("diagram.svg", "image/svg+xml; charset=utf-8"),
            ("UPPER.SVG", "IMAGE/SVG+XML"),
            ("vector.svgz", "image/svg+xml"),
            ("custom.xmlimg", "image/x-custom+xml"),
        ] {
            let result = media_content_disposition(name, ct);
            assert!(
                result.starts_with("attachment;"),
                "{name} ({ct}) must be attachment, got: {result}"
            );
        }
    }

    #[test]
    fn content_disposition_inline_for_csv() {
        let result = media_content_disposition("data.csv", "text/csv");
        assert!(result.starts_with("inline;"));
    }

    #[test]
    fn content_disposition_inline_for_raster_images() {
        for (name, ct) in [
            ("photo.png", "image/png"),
            ("photo.jpg", "image/jpeg"),
            ("anim.gif", "image/gif"),
            ("pic.webp", "image/webp"),
        ] {
            let result = media_content_disposition(name, ct);
            assert!(
                result.starts_with("inline;"),
                "{name} ({ct}) should be inline, got: {result}"
            );
        }
    }

    #[test]
    fn content_disposition_attachment_for_zip() {
        let result = media_content_disposition("archive.zip", "application/zip");
        assert!(result.starts_with("attachment;"));
        assert!(result.contains("archive.zip"));
    }

    #[test]
    fn content_disposition_attachment_for_docx() {
        let result = media_content_disposition(
            "report.docx",
            "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        );
        assert!(result.starts_with("attachment;"));
    }

    #[test]
    fn content_disposition_attachment_for_xlsx() {
        let result = media_content_disposition(
            "data.xlsx",
            "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        );
        assert!(result.starts_with("attachment;"));
    }

    #[test]
    fn content_disposition_sanitises_quotes() {
        let result = media_content_disposition("my\"file.pdf", "application/pdf");
        assert!(!result.contains(r#"my""#));
        assert!(result.contains("myfile.pdf"));
    }

    #[test]
    fn content_disposition_attachment_for_octet_stream() {
        let result = media_content_disposition("data.bin", "application/octet-stream");
        assert!(result.starts_with("attachment;"));
    }

    #[test]
    fn content_disposition_sanitises_semicolons_and_backslashes() {
        let result = media_content_disposition("my;file\\.pdf", "application/pdf");
        // The filename should have semicolons and backslashes stripped.
        assert!(result.contains("myfile.pdf"));
        assert!(!result.contains("my;"));
        assert!(!result.contains('\\'));
    }

    #[test]
    fn media_response_hardens_svg_against_stored_xss() {
        let payload = b"<svg xmlns=\"http://www.w3.org/2000/svg\"><script>alert(1)</script></svg>";
        let resp = build_media_response("pwn.svg", payload.to_vec());
        let headers = resp.headers();

        assert_eq!(headers.get(header::CONTENT_TYPE).unwrap(), "image/svg+xml");
        assert_eq!(
            headers.get(header::CONTENT_DISPOSITION).unwrap(),
            "attachment; filename=\"pwn.svg\""
        );
        assert_eq!(
            headers.get(header::CONTENT_SECURITY_POLICY).unwrap(),
            "default-src 'none'; sandbox"
        );
        assert_eq!(
            headers.get(header::X_CONTENT_TYPE_OPTIONS).unwrap(),
            "nosniff"
        );
    }

    #[test]
    fn media_response_keeps_raster_images_inline_with_security_headers() {
        let resp = build_media_response("photo.png", vec![0x89, b'P', b'N', b'G']);
        let headers = resp.headers();

        assert_eq!(headers.get(header::CONTENT_TYPE).unwrap(), "image/png");
        assert_eq!(
            headers.get(header::CONTENT_DISPOSITION).unwrap(),
            "inline; filename=\"photo.png\""
        );
        assert_eq!(
            headers.get(header::CONTENT_SECURITY_POLICY).unwrap(),
            "default-src 'none'; sandbox"
        );
        assert_eq!(
            headers.get(header::X_CONTENT_TYPE_OPTIONS).unwrap(),
            "nosniff"
        );
    }

    #[test]
    fn media_response_keeps_pdf_inline_with_nosniff_and_no_scripts() {
        let resp = build_media_response("report.pdf", b"%PDF-1.7".to_vec());
        let headers = resp.headers();

        assert_eq!(
            headers.get(header::CONTENT_TYPE).unwrap(),
            "application/pdf"
        );
        assert_eq!(
            headers.get(header::CONTENT_DISPOSITION).unwrap(),
            "inline; filename=\"report.pdf\""
        );
        assert_eq!(
            headers.get(header::CONTENT_SECURITY_POLICY).unwrap(),
            "default-src 'none'; script-src 'none'"
        );
        assert_eq!(
            headers.get(header::X_CONTENT_TYPE_OPTIONS).unwrap(),
            "nosniff"
        );
    }
}
