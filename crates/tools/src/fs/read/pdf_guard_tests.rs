//! Regression tests for PDF decompression, xref validation, Form XObject cycle,
//! page-tree cycle, and wall-clock deadline guards.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use {
    super::{
        pdf::{
            MAX_PDF_DECOMPRESSED_STREAM_BYTES, PdfExtractOutcome, extract_pdf_from_bytes,
            extract_pdf_from_bytes_with_timeout,
            test_fixtures::{
                assemble_pdf, build_single_stream_pdf, build_single_stream_pdf_with_eol,
                minimal_valid_pdf_with_catalog_nesting,
            },
        },
        pdf_guard::{
            LoadAbort, LoadBudgetGuard, MAX_PDF_OBJECTS, MAX_XREF_ENTRIES,
            validate_object_during_load,
        },
        pdf_page_guard::{MAX_PDF_CONTENT_OPS, MAX_PDF_PAGE_EXPANDED_CONTENT_BYTES},
    },
    crate::fs::shared::MAX_READ_OUTPUT_BYTES,
    std::{
        io::Write as _,
        time::{Duration, Instant},
    },
};

fn into_payload(outcome: PdfExtractOutcome) -> serde_json::Value {
    match outcome {
        PdfExtractOutcome::Extracted { payload, .. } | PdfExtractOutcome::Error { payload } => {
            payload
        },
    }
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
    let outcome = extract_pdf_from_bytes("/tmp/lzw.pdf", pdf_bytes, None, 1, MAX_READ_OUTPUT_BYTES)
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
        b"3 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R >>\nendobj\n"
            .to_vec(),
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
    let fake_pdf = assemble_pdf(&objects, "");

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
    let bytes = minimal_valid_pdf_with_catalog_nesting(Some("Hello Moltis Security"), 8_000, false);

    let outcome = extract_pdf_from_bytes("/tmp/nested.pdf", bytes, None, 1, MAX_READ_OUTPUT_BYTES)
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
async fn read_pdf_rejects_junk_bytes_before_pdf_header() {
    // Nonzero `%PDF-` header offsets can desynchronize xref byte offsets
    // between pre-parse validation and `lopdf` 0.42; fail closed on any prefix.
    let valid_pdf = minimal_valid_pdf_with_catalog_nesting(Some("Hello"), 0, false);
    let mut prefixed = b"JUNK_PREFIX_BYTES\n".to_vec();
    prefixed.extend_from_slice(&valid_pdf);

    let outcome = extract_pdf_from_bytes(
        "/tmp/junk-prefix.pdf",
        prefixed,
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
            .contains("%PDF- header at byte offset 0"),
        "expected nonzero-offset header rejection, got: {result}"
    );
}

#[tokio::test]
async fn read_pdf_rejects_duplicate_prev_and_xref_stm_keys() {
    // Duplicate `/Prev`, `/XRefStm` (including `#HH` hex-escaped duplicates),
    // and other duplicate top-level keys in trailer or `/XRef` dictionaries
    // must be rejected fail-closed so key-precedence differences cannot bypass
    // xref-chain validation.
    let valid_objects = vec![
        b"1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n".to_vec(),
        b"2 0 obj\n<< /Type /Pages /Kids [3 0 R] /Count 1 >>\nendobj\n".to_vec(),
        b"3 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] >>\nendobj\n".to_vec(),
    ];

    for (label, dup_trailer_entry, expected_key) in [
        ("duplicate /Prev", " /Prev 10 /Prev 20", "/Prev"),
        (
            "hex-escaped duplicate /Prev",
            " /Prev 10 /Pr#65v 20",
            "/Prev",
        ),
        ("duplicate /XRefStm", " /XRefStm 10 /XRefStm 20", "/XRefStm"),
        ("duplicate /Size", " /Size 4", "/Size"),
    ] {
        let pdf = assemble_pdf(&valid_objects, dup_trailer_entry);
        let outcome = extract_pdf_from_bytes(
            "/tmp/dup-trailer-key.pdf",
            pdf,
            None,
            1,
            MAX_READ_OUTPUT_BYTES,
        )
        .await
        .unwrap();
        assert!(
            matches!(outcome, PdfExtractOutcome::Error { .. }),
            "expected {label} to be rejected"
        );
        let result = into_payload(outcome);
        assert_eq!(result["kind"], "pdf_error");
        let err = result["error"].as_str().unwrap();
        assert!(
            err.contains("duplicate key") && err.contains(expected_key),
            "expected duplicate key error for {label}, got: {err}"
        );
    }

    // Also verify duplicate `/Prev` and `/XRefStm` inside an `/XRef` stream dictionary.
    for (label, extra_entries, expected_key) in [
        ("xref stream duplicate /Prev", " /Prev 0 /Prev 9", "/Prev"),
        (
            "xref stream duplicate /XRefStm",
            " /XRefStm 0 /XRefStm 9",
            "/XRefStm",
        ),
    ] {
        let mut pdf = b"%PDF-1.5\n".to_vec();
        let xref_offset = pdf.len();
        pdf.extend_from_slice(
            format!(
                "1 0 obj\n<< /Type /XRef /Size 2 /W [1 2 1] /Length 4{extra_entries} >>\nstream\n0000\nendstream\nendobj\nstartxref\n{xref_offset}\n%%EOF\n"
            )
            .as_bytes(),
        );
        let outcome = extract_pdf_from_bytes(
            "/tmp/dup-xref-stream-key.pdf",
            pdf,
            None,
            1,
            MAX_READ_OUTPUT_BYTES,
        )
        .await
        .unwrap();
        assert!(
            matches!(outcome, PdfExtractOutcome::Error { .. }),
            "expected {label} to be rejected"
        );
        let result = into_payload(outcome);
        assert_eq!(result["kind"], "pdf_error");
        let err = result["error"].as_str().unwrap();
        assert!(
            err.contains("duplicate key") && err.contains(expected_key),
            "expected duplicate key error for {label}, got: {err}"
        );
    }
}

#[tokio::test]
async fn read_pdf_rejects_direct_cyclic_form_xobject_without_hanging() {
    // Form XObject `5 0 R` invokes `/X1 Do` on itself while emitting zero text
    // (so a text-output byte cap alone would never trigger). Pre-extraction
    // cycle detection must reject it immediately without recursing or hanging.
    let page_stream = b"/X1 Do";
    let xobj_stream = b"/X1 Do";
    let objects = vec![
        b"1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n".to_vec(),
        b"2 0 obj\n<< /Type /Pages /Kids [3 0 R] /Count 1 >>\nendobj\n".to_vec(),
        b"3 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R /Resources << /XObject << /X1 5 0 R >> >> >>\nendobj\n".to_vec(),
        format!(
            "4 0 obj\n<< /Length {} >>\nstream\n{}\nendstream\nendobj\n",
            page_stream.len(),
            String::from_utf8_lossy(page_stream)
        )
        .into_bytes(),
        format!(
            "5 0 obj\n<< /Type /XObject /Subtype /Form /BBox [0 0 100 100] /Length {} >>\nstream\n{}\nendstream\nendobj\n",
            xobj_stream.len(),
            String::from_utf8_lossy(xobj_stream)
        )
        .into_bytes(),
    ];
    let pdf = assemble_pdf(&objects, "");

    let outcome = extract_pdf_from_bytes(
        "/tmp/cyclic-xobject.pdf",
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
            .contains("recursive cycle"),
        "expected cyclic Form XObject error, got: {result}"
    );
}

#[tokio::test]
async fn read_pdf_rejects_mutual_cyclic_form_xobjects() {
    // Mutual recursion `X1 -> X2 -> X1` emitting zero text must be rejected
    // before `pdf_extract::output_doc_page` runs.
    let objects = vec![
        b"1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n".to_vec(),
        b"2 0 obj\n<< /Type /Pages /Kids [3 0 R] /Count 1 >>\nendobj\n".to_vec(),
        b"3 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R /Resources << /XObject << /X1 5 0 R /X2 6 0 R >> >> >>\nendobj\n".to_vec(),
        b"4 0 obj\n<< /Length 6 >>\nstream\n/X1 Do\nendstream\nendobj\n".to_vec(),
        b"5 0 obj\n<< /Type /XObject /Subtype /Form /BBox [0 0 100 100] /Length 6 >>\nstream\n/X2 Do\nendstream\nendobj\n".to_vec(),
        b"6 0 obj\n<< /Type /XObject /Subtype /Form /BBox [0 0 100 100] /Length 6 >>\nstream\n/X1 Do\nendstream\nendobj\n".to_vec(),
    ];
    let pdf = assemble_pdf(&objects, "");

    let outcome = extract_pdf_from_bytes(
        "/tmp/mutual-cyclic-xobject.pdf",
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
            .contains("recursive cycle"),
        "expected mutual cyclic Form XObject error, got: {result}"
    );
}

#[tokio::test]
async fn read_pdf_rejects_exponential_form_xobject_dag_bomb() {
    // Acyclic DAG of depth 12 where each level invokes the next level twice
    // (2^12 = 4,096 `Do` calls, emitting zero text). Even without cycles or
    // exceeding depth 16, the cumulative invocation budget stops exponential
    // blowup in milliseconds.
    let levels = 12usize;
    let mut xobj_entries = String::new();
    for idx in 0..=levels {
        let obj_num = 5 + idx;
        xobj_entries.push_str(&format!(" /X{idx} {obj_num} 0 R"));
    }

    let mut objects = vec![
        b"1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n".to_vec(),
        b"2 0 obj\n<< /Type /Pages /Kids [3 0 R] /Count 1 >>\nendobj\n".to_vec(),
        format!(
            "3 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R /Resources << /XObject <<{xobj_entries} >> >> >>\nendobj\n"
        )
        .into_bytes(),
        b"4 0 obj\n<< /Length 6 >>\nstream\n/X0 Do\nendstream\nendobj\n".to_vec(),
    ];

    for idx in 0..=levels {
        let obj_num = 5 + idx;
        let body = if idx < levels {
            let next = idx + 1;
            format!("/X{next} Do /X{next} Do")
        } else {
            String::new()
        };
        objects.push(
            format!(
                "{obj_num} 0 obj\n<< /Type /XObject /Subtype /Form /BBox [0 0 100 100] /Length {} >>\nstream\n{body}\nendstream\nendobj\n",
                body.len()
            )
            .into_bytes(),
        );
    }

    let pdf = assemble_pdf(&objects, "");
    let outcome = extract_pdf_from_bytes(
        "/tmp/xobject-dag-bomb.pdf",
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
            .contains("Form XObject invocation count"),
        "expected Form XObject call budget error, got: {result}"
    );
}

#[tokio::test]
async fn read_pdf_allows_legitimate_non_cyclic_form_xobject_reuse() {
    // Reusing a legitimate Form XObject multiple times on the same page (e.g.
    // header/footer/watermark) is acyclic and well within the invocation cap.
    let page_stream = b"/Header Do /Header Do";
    let xobj_stream = b"BT /F1 12 Tf 72 720 Td (Reusable Banner) Tj ET";
    let objects = vec![
        b"1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n".to_vec(),
        b"2 0 obj\n<< /Type /Pages /Kids [3 0 R] /Count 1 >>\nendobj\n".to_vec(),
        b"3 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R /Resources << /Font << /F1 5 0 R >> /XObject << /Header 6 0 R >> >> >>\nendobj\n".to_vec(),
        format!(
            "4 0 obj\n<< /Length {} >>\nstream\n{}\nendstream\nendobj\n",
            page_stream.len(),
            String::from_utf8_lossy(page_stream)
        )
        .into_bytes(),
        b"5 0 obj\n<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>\nendobj\n".to_vec(),
        format!(
            "6 0 obj\n<< /Type /XObject /Subtype /Form /BBox [0 0 100 100] /Length {} >>\nstream\n{}\nendstream\nendobj\n",
            xobj_stream.len(),
            String::from_utf8_lossy(xobj_stream)
        )
        .into_bytes(),
    ];
    let pdf = assemble_pdf(&objects, "");

    let outcome = extract_pdf_from_bytes(
        "/tmp/reused-xobject.pdf",
        pdf,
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
            .contains("Reusable Banner"),
        "expected reused Form XObject text, got: {result}"
    );
}

#[tokio::test]
async fn read_pdf_rejects_cyclic_parent_page_tree() {
    // Page 3 omits `/MediaBox` and points `/Parent` at Pages node 2, which
    // points `/Parent` back at itself (`2 -> 2`). Without cycle detection,
    // `pdf_extract::get_inherited` recurses infinitely on `/Parent`.
    let objects = vec![
        b"1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n".to_vec(),
        b"2 0 obj\n<< /Type /Pages /Parent 2 0 R /Kids [3 0 R] /Count 1 >>\nendobj\n".to_vec(),
        b"3 0 obj\n<< /Type /Page /Parent 2 0 R /Contents 4 0 R >>\nendobj\n".to_vec(),
        b"4 0 obj\n<< /Length 0 >>\nstream\n\nendstream\nendobj\n".to_vec(),
    ];
    let pdf = assemble_pdf(&objects, "");

    let outcome = extract_pdf_from_bytes(
        "/tmp/cyclic-parent.pdf",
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
        result["error"].as_str().unwrap().contains("cyclic /Parent"),
        "expected cyclic /Parent rejection, got: {result}"
    );
}

#[tokio::test]
async fn read_pdf_enforces_extraction_timeout_deadline() {
    let valid_pdf = minimal_valid_pdf_with_catalog_nesting(Some("Hello deadline"), 0, false);
    let outcome = extract_pdf_from_bytes_with_timeout(
        "/tmp/timeout.pdf",
        valid_pdf,
        None,
        1,
        MAX_READ_OUTPUT_BYTES,
        Duration::ZERO,
    )
    .await
    .unwrap();
    assert!(matches!(outcome, PdfExtractOutcome::Error { .. }));
    let result = into_payload(outcome);
    assert_eq!(result["kind"], "pdf_error");
    assert!(
        result["error"].as_str().unwrap().contains("timed out"),
        "expected timeout error, got: {result}"
    );
}

#[tokio::test]
async fn read_pdf_allows_repeated_large_image_xobjects_without_blocking() {
    // A valid page that repeats a 1.1 MiB JPEG (`/Subtype /Image`) 20 times
    // (22 MiB > 16 MiB Form expanded-bytes cap) AND another scanned page that
    // draws an image XObject 300 times (> 256 Form call cap) must succeed
    // without hitting Form-only limits.
    let fake_jpeg = vec![0xFFu8; 1_100 * 1024];
    let mut page_stream =
        String::from("BT /F1 12 Tf 72 720 Td (Report with repeated logo) Tj ET\n");
    for _ in 0..20 {
        page_stream.push_str("/Im1 Do\n");
    }

    let mut image_obj = format!(
        "6 0 obj\n<< /Type /XObject /Subtype /Image /Width 100 /Height 100 /ColorSpace /DeviceRGB /BitsPerComponent 8 /Filter /DCTDecode /Length {} >>\nstream\n",
        fake_jpeg.len()
    )
    .into_bytes();
    image_obj.extend_from_slice(&fake_jpeg);
    image_obj.extend_from_slice(b"\nendstream\nendobj\n");

    let objects = vec![
        b"1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n".to_vec(),
        b"2 0 obj\n<< /Type /Pages /Kids [3 0 R] /Count 1 >>\nendobj\n".to_vec(),
        b"3 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R /Resources << /Font << /F1 5 0 R >> /XObject << /Im1 6 0 R >> >> >>\nendobj\n".to_vec(),
        format!(
            "4 0 obj\n<< /Length {} >>\nstream\n{page_stream}\nendstream\nendobj\n",
            page_stream.len()
        )
        .into_bytes(),
        b"5 0 obj\n<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>\nendobj\n".to_vec(),
        image_obj,
    ];
    let pdf = assemble_pdf(&objects, "");

    let outcome = extract_pdf_from_bytes(
        "/tmp/repeated-large-image.pdf",
        pdf,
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
            .contains("Report with repeated logo"),
        "expected text alongside repeated images, got: {result}"
    );

    // 300 repeated image `Do` calls (> 256 Form call limit) on a scanned page
    // must return the scanned-PDF response (`has_text: false`), not `pdf_error`.
    let many_images_stream = "/Im1 Do\n".repeat(300);
    let scanned_objects = vec![
        b"1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n".to_vec(),
        b"2 0 obj\n<< /Type /Pages /Kids [3 0 R] /Count 1 >>\nendobj\n".to_vec(),
        b"3 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R /Resources << /XObject << /Im1 5 0 R >> >> >>\nendobj\n".to_vec(),
        format!(
            "4 0 obj\n<< /Length {} >>\nstream\n{many_images_stream}\nendstream\nendobj\n",
            many_images_stream.len()
        )
        .into_bytes(),
        b"5 0 obj\n<< /Type /XObject /Subtype /Image /Width 1 /Height 1 /ColorSpace /DeviceGray /BitsPerComponent 8 /Length 1 >>\nstream\n\x00\nendstream\nendobj\n".to_vec(),
    ];
    let scanned_pdf = assemble_pdf(&scanned_objects, "");

    let scanned_outcome = extract_pdf_from_bytes(
        "/tmp/many-scanned-images.pdf",
        scanned_pdf,
        None,
        1,
        MAX_READ_OUTPUT_BYTES,
    )
    .await
    .unwrap();
    assert!(matches!(
        scanned_outcome,
        PdfExtractOutcome::Extracted { .. }
    ));
    let scanned_result = into_payload(scanned_outcome);
    assert_eq!(scanned_result["kind"], "pdf");
    assert_eq!(scanned_result["has_text"], false);
}

#[tokio::test]
async fn read_pdf_neutralizes_spoofed_image_xobject_cyclic_do() {
    // A crafted stream marked `/Subtype /Image` whose payload is `/Im1 Do`
    // must be neutralized before `pdf_extract::output_doc_page` runs so it
    // cannot smuggle Form XObject recursion past the image skip.
    let objects = vec![
        b"1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n".to_vec(),
        b"2 0 obj\n<< /Type /Pages /Kids [3 0 R] /Count 1 >>\nendobj\n".to_vec(),
        b"3 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R /Resources << /XObject << /Im1 5 0 R >> >> >>\nendobj\n".to_vec(),
        b"4 0 obj\n<< /Length 7 >>\nstream\n/Im1 Do\nendstream\nendobj\n".to_vec(),
        b"5 0 obj\n<< /Type /XObject /Subtype /Image /Width 1 /Height 1 /Length 7 >>\nstream\n/Im1 Do\nendstream\nendobj\n".to_vec(),
    ];
    let pdf = assemble_pdf(&objects, "");

    let outcome = extract_pdf_from_bytes(
        "/tmp/spoofed-image-cycle.pdf",
        pdf,
        None,
        1,
        MAX_READ_OUTPUT_BYTES,
    )
    .await
    .unwrap();
    assert!(matches!(outcome, PdfExtractOutcome::Extracted { .. }));
    let result = into_payload(outcome);
    assert_eq!(result["kind"], "pdf");
    assert_eq!(result["has_text"], false);
}

#[tokio::test]
async fn read_pdf_rejects_xref_stream_excessive_entries_and_invalid_widths() {
    let over_cap = MAX_XREF_ENTRIES + 1;

    // 1. `/Size` exceeding MAX_XREF_ENTRIES without `/Index`
    // 2. `/Index` count exceeding MAX_XREF_ENTRIES even with small `/Size`
    // 3. `/W [0 0 0]` zero-byte synthetic-entry bomb
    // 4. `/W [1000000000 0 0]` huge field-width allocation bomb
    for (label, dict_entries, expected_substr) in [
        (
            "oversized /Size",
            format!("/Type /XRef /Size {over_cap} /W [1 2 0] /Length 4"),
            "maximum entry count",
        ),
        (
            "oversized /Index",
            format!("/Type /XRef /Size 10 /Index [0 {over_cap}] /W [1 2 0] /Length 4"),
            "maximum entry count",
        ),
        (
            "zero-sum /W",
            "/Type /XRef /Size 10 /W [0 0 0] /Length 4".to_string(),
            "must sum to at least 1",
        ),
        (
            "huge /W field width",
            "/Type /XRef /Size 10 /W [1000000000 0 0] /Length 4".to_string(),
            "invalid /W field widths",
        ),
    ] {
        let mut pdf = b"%PDF-1.5\n".to_vec();
        let xref_offset = pdf.len();
        pdf.extend_from_slice(
            format!(
                "1 0 obj\n<< {dict_entries} >>\nstream\n0000\nendstream\nendobj\nstartxref\n{xref_offset}\n%%EOF\n"
            )
            .as_bytes(),
        );
        let outcome = extract_pdf_from_bytes(
            "/tmp/bad-xref-stream.pdf",
            pdf,
            None,
            1,
            MAX_READ_OUTPUT_BYTES,
        )
        .await
        .unwrap();
        assert!(
            matches!(outcome, PdfExtractOutcome::Error { .. }),
            "expected {label} to be rejected"
        );
        let result = into_payload(outcome);
        assert_eq!(result["kind"], "pdf_error");
        let err = result["error"].as_str().unwrap();
        assert!(
            err.contains(expected_substr),
            "expected '{expected_substr}' for {label}, got: {err}"
        );
    }

    // 5. Compressed `/XRef` stream whose decompressed bytes encode > MAX_XREF_ENTRIES
    //    records with `/W [1 2 0]` (3 bytes/record -> 300,003 bytes = 100,001 records)
    //    even though compressed size is tiny (~1 KiB) and `/Size` is small.
    let mut enc = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::best());
    let raw_records = vec![0u8; over_cap * 3];
    enc.write_all(&raw_records).unwrap();
    let compressed = enc.finish().unwrap();
    assert!(compressed.len() < 4_096);

    let mut pdf = b"%PDF-1.5\n".to_vec();
    let xref_offset = pdf.len();
    pdf.extend_from_slice(
        format!(
            "1 0 obj\n<< /Type /XRef /Size 2 /W [1 2 0] /Filter /FlateDecode /Length {} >>\nstream\n",
            compressed.len()
        )
        .as_bytes(),
    );
    pdf.extend_from_slice(&compressed);
    pdf.extend_from_slice(
        format!("\nendstream\nendobj\nstartxref\n{xref_offset}\n%%EOF\n").as_bytes(),
    );

    let outcome = extract_pdf_from_bytes(
        "/tmp/compressed-xref-records.pdf",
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
            .contains("decoded record count exceeds maximum"),
        "expected decoded xref record cap error, got: {result}"
    );
}

#[test]
fn read_pdf_load_filter_aborts_immediately_on_deadline_and_object_cap() {
    // 1. Expired deadline during `Document::load_mem_with_options` unwinds
    //    immediately via `LoadAbort` instead of letting lopdf keep parsing.
    let expired = Instant::now().checked_sub(Duration::from_secs(1)).unwrap();
    let guard = LoadBudgetGuard::enter(0, expired);
    let mut obj = pdf_extract::Object::Integer(1);
    let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        validate_object_during_load((1, 0), &mut obj)
    }));
    drop(guard);
    let payload = res.expect_err("expired deadline must abort load immediately");
    let abort = payload
        .downcast_ref::<LoadAbort>()
        .expect("must unwind with LoadAbort sentinel");
    assert!(
        abort.0.contains("timed out"),
        "unexpected abort: {}",
        abort.0
    );

    // 2. Exceeding `MAX_PDF_OBJECTS` across ordinary (non-ObjStm) objects
    //    aborts immediately via `LoadAbort`.
    let future = Instant::now() + Duration::from_secs(30);
    let guard = LoadBudgetGuard::enter(0, future);
    let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        for idx in 1..=(MAX_PDF_OBJECTS + 1) {
            let mut plain = pdf_extract::Object::Null;
            let _ = validate_object_during_load((u32::try_from(idx).unwrap(), 0), &mut plain);
        }
    }));
    drop(guard);
    let payload = res.expect_err("object count overflow must abort load immediately");
    let abort = payload
        .downcast_ref::<LoadAbort>()
        .expect("must unwind with LoadAbort sentinel");
    assert!(
        abort.0.contains("maximum object count"),
        "unexpected abort: {}",
        abort.0
    );
}

#[tokio::test]
async fn read_pdf_rejects_tiny_operator_flood_and_oversized_page_content() {
    // 1. 210,000 tiny `0 0 m\n` operators (~1.26 MiB < 2 MiB expanded cap,
    //    compressed to a few KiB) must be rejected by the zero-allocation
    //    lexical pre-scan BEFORE `Content::decode` allocates `Vec<Operation>`.
    let op_flood = "0 0 m\n".repeat(MAX_PDF_CONTENT_OPS + 10_000);
    assert!(op_flood.len() < MAX_PDF_PAGE_EXPANDED_CONTENT_BYTES);
    let mut enc = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::best());
    enc.write_all(op_flood.as_bytes()).unwrap();
    let compressed_ops = enc.finish().unwrap();

    let pdf = build_single_stream_pdf(&compressed_ops, " /Filter /FlateDecode", 0);
    let outcome = extract_pdf_from_bytes("/tmp/op-flood.pdf", pdf, None, 1, MAX_READ_OUTPUT_BYTES)
        .await
        .unwrap();
    assert!(matches!(outcome, PdfExtractOutcome::Error { .. }));
    let result = into_payload(outcome);
    assert_eq!(result["kind"], "pdf_error");
    assert!(
        result["error"]
            .as_str()
            .unwrap()
            .contains("maximum operation count"),
        "expected operation-count cap error, got: {result}"
    );

    // 2. Decoded page content exceeding MAX_PDF_PAGE_EXPANDED_CONTENT_BYTES (2 MiB)
    //    is rejected before `Content::decode` runs.
    let huge_comment = vec![b' '; MAX_PDF_PAGE_EXPANDED_CONTENT_BYTES + 4_096];
    let mut enc2 = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::best());
    enc2.write_all(&huge_comment).unwrap();
    let compressed_huge = enc2.finish().unwrap();

    let pdf2 = build_single_stream_pdf(&compressed_huge, " /Filter /FlateDecode", 0);
    let outcome2 = extract_pdf_from_bytes(
        "/tmp/oversized-page-content.pdf",
        pdf2,
        None,
        1,
        MAX_READ_OUTPUT_BYTES,
    )
    .await
    .unwrap();
    assert!(matches!(outcome2, PdfExtractOutcome::Error { .. }));
    let result2 = into_payload(outcome2);
    assert_eq!(result2["kind"], "pdf_error");
    assert!(
        result2["error"]
            .as_str()
            .unwrap()
            .contains("maximum expanded size"),
        "expected expanded content cap error, got: {result2}"
    );
}
