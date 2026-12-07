//! Defense-in-depth PDF decompression and text-amplification guards.
//!
//! `lopdf` 0.42 decompresses `/XRef` and `/ObjStm` streams during
//! `Document::load_mem`, and `pdf_extract` decompresses content/font/XObject
//! streams during `output_doc_page`, using unbounded `flate2::read_to_end` /
//! `weezl` buffers. This module bounds every stage using a **strict filter
//! allowlist** and fail-closed validation:
//!
//! 1. Pre-parse raw stream validation matching `lopdf::parser::stream`
//!    (`dictionary`, `space`, `stream`, `space0`, `eol` including lone `\r`):
//!    - Requires a balanced `<< ... >>` stream dictionary immediately before
//!      `stream` (modulo whitespace and `%` comments), so ordinary page text
//!      containing `stream\n` is neither counted as stream objects nor probed
//!      as compressed data.
//!    - Parses the dictionary's top-level `/Filter` entry fail-closed against a
//!      strict allowlist (`None`, `FlateDecode`, `ASCII85Decode`,
//!      `[ASCII85Decode, FlateDecode]`, or opaque image filters that `lopdf`
//!      does not decompress), rejecting `LZWDecode`, `ASCIIHexDecode`,
//!      `RunLengthDecode`, short filter names, deep filter chains, and indirect
//!      `/Filter` references.
//!    - Measures allowed `FlateDecode` / `ASCII85Decode` streams against the
//!      full remaining buffer `&bytes[data_start..]` (never truncating at a
//!      forged literal `endstream` inside a deflate stored block), charging
//!      both ASCII85 and FlateDecode output to a shared document-wide budget.
//! 2. Load-time `lopdf::FilterFunc` validating `/ObjStm` streams using
//!    `lopdf`'s own `/Length`-parsed `Stream` BEFORE `ObjectStream::new` runs.
//! 3. Post-load `Document` stream sweep validating every parsed stream filter
//!    (fail-closed when `/Filter` is present and cannot be resolved as direct
//!    allowlisted names) and decompressed size.
//! 4. Per-page `BoundedTextWriter` capping extracted text against Form XObject
//!    amplification bombs.

use {
    flate2::read::{DeflateDecoder, ZlibDecoder},
    std::io,
};

/// Maximum decompressed bytes permitted for any single PDF stream.
pub(crate) const MAX_PDF_DECOMPRESSED_STREAM_BYTES: usize = 8 * 1024 * 1024;

/// Maximum total decompressed/decoded bytes permitted across all streams in
/// one PDF (shared across ASCII85 and FlateDecode stages).
pub(crate) const MAX_PDF_TOTAL_DECOMPRESSED_BYTES: usize = 32 * 1024 * 1024;

/// Maximum number of stream objects permitted in one PDF.
const MAX_PDF_STREAMS: usize = 4_096;

/// Maximum dictionary scan window before a `stream` keyword.
const MAX_STREAM_DICT_BYTES: usize = 64 * 1024;

/// Maximum extracted text bytes buffered for any single page (guards against
/// Form XObject / text-amplification bombs even in uncompressed PDFs).
pub(crate) const MAX_PDF_EXTRACTED_PAGE_BYTES: usize = 2 * 1024 * 1024;

/// Maximum extracted text bytes buffered across all requested pages.
pub(crate) const MAX_PDF_EXTRACTED_TOTAL_BYTES: usize = 4 * 1024 * 1024;

/// Internal dictionary key inserted by [`validate_objstm_during_load`] when a
/// stream fails load-time validation, avoiding thread-locals/globals even if
/// `lopdf` parses objects on a Rayon thread pool.
const REJECTED_STREAM_MARKER_KEY: &[u8] = b"__moltis_rejected_pdf_stream__";

/// Strict allowlist of PDF stream filters permitted for text extraction.
/// Any other filter or filter chain (including `LZWDecode`, `ASCIIHexDecode`,
/// `RunLengthDecode`, short names like `/Fl`, deep chains, or indirect
/// `/Filter` references) is rejected fail-closed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AllowedStreamFilter {
    None,
    Flate,
    Ascii85,
    Ascii85Flate,
    OpaqueImage,
}

fn classify_filter_list(filters: &[&[u8]]) -> Result<AllowedStreamFilter, String> {
    match filters {
        [] => Ok(AllowedStreamFilter::None),
        [b"FlateDecode"] => Ok(AllowedStreamFilter::Flate),
        [b"ASCII85Decode"] => Ok(AllowedStreamFilter::Ascii85),
        [b"ASCII85Decode", b"FlateDecode"] => Ok(AllowedStreamFilter::Ascii85Flate),
        [b"DCTDecode" | b"JPXDecode" | b"JBIG2Decode" | b"CCITTFaxDecode"] => {
            Ok(AllowedStreamFilter::OpaqueImage)
        },
        _ => {
            let names: Vec<String> = filters
                .iter()
                .map(|f| String::from_utf8_lossy(f).into_owned())
                .collect();
            Err(format!(
                "PDF stream uses unsupported or disallowed filter(s): [{}]",
                names.join(", ")
            ))
        },
    }
}

fn is_pdf_delimiter_or_whitespace(b: u8) -> bool {
    matches!(
        b,
        0x00 | b'\t'
            | b'\n'
            | 0x0c
            | b'\r'
            | b' '
            | b'('
            | b')'
            | b'<'
            | b'>'
            | b'['
            | b']'
            | b'{'
            | b'}'
            | b'/'
            | b'%'
    )
}

fn is_pdf_whitespace(b: u8) -> bool {
    matches!(b, 0x00 | b'\t' | b'\n' | 0x0c | b'\r' | b' ')
}

fn hex_nibble(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn find_subslice(haystack: &[u8], needle: &[u8], from: usize) -> Option<usize> {
    if needle.is_empty() || from + needle.len() > haystack.len() {
        return None;
    }
    haystack[from..]
        .windows(needle.len())
        .position(|w| w == needle)
        .map(|pos| from + pos)
}

/// Skip PDF whitespace and `% ...` comments moving forward.
fn skip_ws_and_comments(buf: &[u8], mut i: usize) -> usize {
    while i < buf.len() {
        if is_pdf_whitespace(buf[i]) {
            i += 1;
        } else if buf[i] == b'%' {
            while i < buf.len() && !matches!(buf[i], b'\n' | b'\r') {
                i += 1;
            }
        } else {
            break;
        }
    }
    i
}

/// Skip a PDF literal string `(...)` starting at `buf[i] == b'('`, returning
/// the index immediately after its closing `)`.
fn skip_literal_string(buf: &[u8], mut i: usize) -> Option<usize> {
    if buf.get(i) != Some(&b'(') {
        return None;
    }
    let mut depth = 1usize;
    i += 1;
    while i < buf.len() && depth > 0 {
        match buf[i] {
            b'\\' => i = (i + 2).min(buf.len()),
            b'(' => {
                depth += 1;
                i += 1;
            },
            b')' => {
                depth -= 1;
                i += 1;
            },
            _ => i += 1,
        }
    }
    (depth == 0).then_some(i)
}

/// Skip a PDF hex string `<...>` (not `<<`) starting at `buf[i] == b'<'`.
fn skip_hex_string(buf: &[u8], mut i: usize) -> Option<usize> {
    if buf.get(i) != Some(&b'<') || buf.get(i + 1) == Some(&b'<') {
        return None;
    }
    i += 1;
    while i < buf.len() && buf[i] != b'>' {
        i += 1;
    }
    if buf.get(i) == Some(&b'>') {
        Some(i + 1)
    } else {
        None
    }
}

/// Decode a PDF `/Name` token starting at `buf[i] == b'/'` (resolving `#HH`
/// hex escapes). Returns `(decoded_bytes, next_index)`.
fn parse_pdf_name(buf: &[u8], mut i: usize) -> Option<(Vec<u8>, usize)> {
    if buf.get(i) != Some(&b'/') {
        return None;
    }
    i += 1;
    let mut decoded = Vec::with_capacity(24);
    while i < buf.len() && !is_pdf_delimiter_or_whitespace(buf[i]) {
        if buf[i] == b'#'
            && i + 2 < buf.len()
            && let (Some(hi), Some(lo)) = (hex_nibble(buf[i + 1]), hex_nibble(buf[i + 2]))
        {
            decoded.push((hi << 4) | lo);
            i += 3;
            continue;
        }
        decoded.push(buf[i]);
        i += 1;
    }
    Some((decoded, i))
}

/// Scan forward from `start` (where `&bytes[start..start+2] == b"<<"`) to find
/// the matching `>>`, properly skipping literal strings `(...)`, hex strings
/// `<...>`, `%` comments, and nested `<< ... >>`. Returns `None` on unmatched
/// `)` (which cannot occur outside strings/comments in a valid PDF dictionary
/// and catches `<<` tokens embedded inside a preceding string literal).
fn scan_balanced_dict_end(bytes: &[u8], start: usize, limit_end: usize) -> Option<usize> {
    if bytes.get(start..start + 2) != Some(b"<<") {
        return None;
    }
    let mut i = start;
    let mut depth = 0usize;
    while i < limit_end {
        match bytes[i] {
            b'%' => {
                while i < limit_end && !matches!(bytes[i], b'\n' | b'\r') {
                    i += 1;
                }
            },
            b'(' => {
                i = skip_literal_string(&bytes[..limit_end], i)?;
            },
            b')' => {
                return None;
            },
            b'<' if bytes.get(i + 1) == Some(&b'<') && i + 2 <= limit_end => {
                depth += 1;
                i += 2;
            },
            b'>' if bytes.get(i + 1) == Some(&b'>') && i + 2 <= limit_end => {
                depth = depth.checked_sub(1)?;
                i += 2;
                if depth == 0 {
                    return Some(i);
                }
            },
            b'<' => {
                i = skip_hex_string(&bytes[..limit_end], i)?;
            },
            _ => i += 1,
        }
    }
    None
}

enum DictBeforeStream {
    /// Found closing `>>` ending at this byte offset immediately before `stream`.
    Found(usize),
    /// Hit a non-whitespace, non-comment, non-`>>` byte (e.g. ordinary page text
    /// containing `stream\n`).
    NotPrecededByDict,
    /// Exhausted `MAX_STREAM_DICT_BYTES` while still scanning whitespace/comments
    /// (e.g. >64 KiB of spaces padding `>>` away from `stream`); fail closed.
    WindowExhausted,
}

/// Walk backwards from `stream_pos` over PDF whitespace and `%` comment lines
/// to verify whether `stream` is immediately preceded by a closing `>>`
/// (as required by `lopdf::parser::stream`). Fails closed via
/// [`DictBeforeStream::WindowExhausted`] if the 64 KiB scan window fills with
/// whitespace/comments before finding a non-whitespace token.
fn dict_end_before_stream(bytes: &[u8], stream_pos: usize) -> DictBeforeStream {
    let floor = stream_pos.saturating_sub(MAX_STREAM_DICT_BYTES);
    let mut end = stream_pos;
    loop {
        while end > floor && is_pdf_whitespace(bytes[end - 1]) {
            end -= 1;
        }
        if end >= 2 && &bytes[end - 2..end] == b">>" {
            return DictBeforeStream::Found(end);
        }
        if end <= floor && floor > 0 {
            return DictBeforeStream::WindowExhausted;
        }
        // Check the full current line (not clamped to `floor`) for a `%`
        // comment marker so a >64 KiB single comment line still triggers
        // `WindowExhausted` instead of looking like ordinary text.
        let line_start = bytes[..end]
            .iter()
            .rposition(|&b| b == b'\n' || b == b'\r')
            .map_or(0, |idx| idx + 1);
        if let Some(pct_rel) = bytes[line_start..end].iter().position(|&b| b == b'%') {
            end = line_start + pct_rel;
            if end <= floor && floor > 0 {
                return DictBeforeStream::WindowExhausted;
            }
            continue;
        }
        return DictBeforeStream::NotPrecededByDict;
    }
}

/// Collect every `<< ... >>` slice ending at `dict_end` within
/// `MAX_STREAM_DICT_BYTES` that balances cleanly under
/// [`scan_balanced_dict_end`].
///
/// Checking *all* balanced candidates (rather than picking only the leftmost or
/// rightmost one) closes both attack directions: a string literal containing
/// `(<< hello)` fails `scan_balanced_dict_end` on its unmatched `)`, while a
/// forged comment opening like `% << /Note (\n1 0 obj\n<< /Filter /FlateDecode % )\n>>`
/// cannot shadow the real inner stream dictionary because both balanced
/// candidates are validated and enforced.
fn collect_balanced_dicts_ending_at(bytes: &[u8], dict_end: usize) -> Vec<&[u8]> {
    let floor = dict_end.saturating_sub(MAX_STREAM_DICT_BYTES);
    let Some(last_start) = dict_end.checked_sub(2) else {
        return Vec::new();
    };
    let mut matches = Vec::new();
    for idx in floor..=last_start {
        if bytes.get(idx..idx + 2) == Some(b"<<")
            && scan_balanced_dict_end(bytes, idx, dict_end) == Some(dict_end)
        {
            matches.push(&bytes[idx..dict_end]);
        }
    }
    matches
}

/// Skip a single PDF value inside a dictionary (nested `<<...>>`, `[...]`,
/// `(...)`, `<...>`, `/Name`, or primitive/indirect-ref tokens) when advancing
/// past non-`/Filter` dictionary entries.
fn skip_dict_value(dict: &[u8], mut i: usize) -> Result<usize, String> {
    i = skip_ws_and_comments(dict, i);
    if i >= dict.len() {
        return Ok(i);
    }
    match dict[i] {
        b'<' if dict.get(i + 1) == Some(&b'<') => scan_balanced_dict_end(dict, i, dict.len())
            .ok_or_else(|| "malformed nested dictionary in PDF stream header".to_string()),
        b'(' => skip_literal_string(dict, i)
            .ok_or_else(|| "unterminated string literal in PDF stream header".to_string()),
        b'<' => skip_hex_string(dict, i)
            .ok_or_else(|| "unterminated hex string in PDF stream header".to_string()),
        b'[' => {
            let mut depth = 1usize;
            i += 1;
            while i < dict.len() && depth > 0 {
                match dict[i] {
                    b'%' => {
                        while i < dict.len() && !matches!(dict[i], b'\n' | b'\r') {
                            i += 1;
                        }
                    },
                    b'(' => {
                        i = skip_literal_string(dict, i).ok_or_else(|| {
                            "unterminated string in PDF stream header array".to_string()
                        })?;
                    },
                    b'<' if dict.get(i + 1) == Some(&b'<') => {
                        i = scan_balanced_dict_end(dict, i, dict.len()).ok_or_else(|| {
                            "malformed dictionary in PDF stream header array".to_string()
                        })?;
                    },
                    b'<' => {
                        i = skip_hex_string(dict, i).ok_or_else(|| {
                            "unterminated hex string in PDF stream header array".to_string()
                        })?;
                    },
                    b'[' => {
                        depth += 1;
                        i += 1;
                    },
                    b']' => {
                        depth -= 1;
                        i += 1;
                    },
                    _ => i += 1,
                }
            }
            if depth != 0 {
                return Err("unterminated array in PDF stream header".to_string());
            }
            Ok(i)
        },
        b'/' => parse_pdf_name(dict, i)
            .map(|(_, next)| next)
            .ok_or_else(|| "malformed name in PDF stream header".to_string()),
        _ => {
            // Primitive token (number, bool, null) or indirect reference `n g R`.
            let token_end = |start: usize| {
                let mut k = start;
                while k < dict.len() && !is_pdf_delimiter_or_whitespace(dict[k]) {
                    k += 1;
                }
                k
            };
            let t1_end = token_end(i);
            let t2_start = skip_ws_and_comments(dict, t1_end);
            if t2_start < dict.len() && dict[t2_start].is_ascii_digit() {
                let t2_end = token_end(t2_start);
                let t3_start = skip_ws_and_comments(dict, t2_end);
                if dict.get(t3_start) == Some(&b'R')
                    && dict
                        .get(t3_start + 1)
                        .is_none_or(|&b| is_pdf_delimiter_or_whitespace(b))
                {
                    return Ok(t3_start + 1);
                }
            }
            Ok(t1_end)
        },
    }
}

/// Parse the top-level `/Filter` entry of a balanced stream dictionary
/// `<< ... >>` fail-closed against [`classify_filter_list`].
fn parse_stream_dict_filter(dict: &[u8]) -> Result<AllowedStreamFilter, String> {
    if dict.len() < 4 || !dict.starts_with(b"<<") || !dict.ends_with(b">>") {
        return Err("invalid PDF stream dictionary boundaries".to_string());
    }
    let body = &dict[2..dict.len() - 2];
    let mut i = 0usize;
    let mut parsed_filter: Option<AllowedStreamFilter> = None;

    while i < body.len() {
        i = skip_ws_and_comments(body, i);
        if i >= body.len() {
            break;
        }
        let Some((key, after_key)) = parse_pdf_name(body, i) else {
            return Err("unexpected token in PDF stream dictionary".to_string());
        };
        let val_start = skip_ws_and_comments(body, after_key);
        if key == b"Filter" {
            if parsed_filter.is_some() {
                return Err("PDF stream dictionary contains duplicate /Filter entries".to_string());
            }
            let (filters, next_i) = parse_direct_filter_value(body, val_start)?;
            let refs: Vec<&[u8]> = filters.iter().map(Vec::as_slice).collect();
            parsed_filter = Some(classify_filter_list(&refs)?);
            i = next_i;
        } else {
            i = skip_dict_value(body, val_start)?;
        }
    }

    Ok(parsed_filter.unwrap_or(AllowedStreamFilter::None))
}

/// Parse a direct `/Filter` value (either `/Name` or `[ /Name1 /Name2 ... ]`).
/// Rejects indirect references (`10 0 R`) or any non-name elements fail-closed.
fn parse_direct_filter_value(buf: &[u8], start: usize) -> Result<(Vec<Vec<u8>>, usize), String> {
    if buf.get(start) == Some(&b'/') {
        let (name, next) =
            parse_pdf_name(buf, start).ok_or_else(|| "malformed /Filter name".to_string())?;
        return Ok((vec![name], next));
    }
    if buf.get(start) == Some(&b'[') {
        let mut i = start + 1;
        let mut names = Vec::new();
        loop {
            i = skip_ws_and_comments(buf, i);
            if i >= buf.len() {
                return Err("unterminated /Filter array in PDF stream dictionary".to_string());
            }
            if buf[i] == b']' {
                return Ok((names, i + 1));
            }
            let Some((name, next)) = parse_pdf_name(buf, i) else {
                return Err(
                    "PDF stream /Filter array contains indirect or non-name entry".to_string(),
                );
            };
            names.push(name);
            i = next;
        }
    }
    Err("PDF stream /Filter entry is indirect or unsupported".to_string())
}

/// Read from `reader` using a fixed 16 KiB scratch buffer, returning `Err(())`
/// as soon as decompressed output exceeds `limit`.
fn bounded_measure_stream<R: io::Read>(mut reader: R, limit: usize) -> Result<usize, ()> {
    let mut scratch = [0u8; 16 * 1024];
    let mut total = 0usize;

    loop {
        match reader.read(&mut scratch) {
            Ok(0) => break,
            Ok(n) => {
                total = total.saturating_add(n);
                if total > limit {
                    return Err(());
                }
            },
            Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
            Err(_) => break,
        }
    }

    Ok(total)
}

/// Bounded ASCII85 decoder matching `lopdf::Stream::decode_ascii85` with both
/// a per-stream cap and a shared document-wide work budget. Stops cleanly at
/// `~>` or any byte outside `'!'..='u'` (matching `lopdf`).
fn decode_ascii85_bounded(
    input: &[u8],
    stream_limit: usize,
    total_budget_used: &mut usize,
    total_limit: usize,
) -> Result<Vec<u8>, String> {
    let remaining_doc = total_limit.saturating_sub(*total_budget_used);
    let effective_limit = stream_limit.min(remaining_doc);
    let mut output = Vec::new();
    let mut buffer: u32 = 0;
    let mut count = 0usize;
    let mut i = 0usize;

    while i < input.len() {
        if input.get(i..i + 2) == Some(b"~>") {
            break;
        }
        let ch = input[i];
        i += 1;

        if ch == b'z' {
            if count != 0 {
                return Err(
                    "invalid ASCII85 stream: 'z' is not allowed inside a 5-character group"
                        .to_string(),
                );
            }
            if output.len().saturating_add(4) > effective_limit {
                return Err(format!(
                    "PDF ASCII85 stream exceeds maximum decoded size ({effective_limit} bytes)"
                ));
            }
            output.extend_from_slice(&[0, 0, 0, 0]);
            continue;
        }
        if ch.is_ascii_whitespace() {
            continue;
        }
        if !(b'!'..=b'u').contains(&ch) {
            break;
        }
        let mul = buffer
            .checked_mul(85)
            .ok_or_else(|| "invalid ASCII85 stream: group overflow".to_string())?;
        let next = mul
            .checked_add(u32::from(ch - b'!'))
            .ok_or_else(|| "invalid ASCII85 stream: group overflow".to_string())?;
        buffer = next;
        count += 1;
        if count == 5 {
            if output.len().saturating_add(4) > effective_limit {
                return Err(format!(
                    "PDF ASCII85 stream exceeds maximum decoded size ({effective_limit} bytes)"
                ));
            }
            output.extend_from_slice(&buffer.to_be_bytes());
            buffer = 0;
            count = 0;
        }
    }

    if count > 0 {
        for _ in count..5 {
            let mul = buffer
                .checked_mul(85)
                .ok_or_else(|| "invalid ASCII85 stream: trailing group overflow".to_string())?;
            let next = mul
                .checked_add(84)
                .ok_or_else(|| "invalid ASCII85 stream: trailing group overflow".to_string())?;
            buffer = next;
        }
        let bytes = buffer.to_be_bytes();
        let tail = count.saturating_sub(1);
        if output.len().saturating_add(tail) > effective_limit {
            return Err(format!(
                "PDF ASCII85 stream exceeds maximum decoded size ({effective_limit} bytes)"
            ));
        }
        output.extend_from_slice(&bytes[..tail]);
    }

    *total_budget_used = total_budget_used.saturating_add(output.len());
    if *total_budget_used > total_limit {
        return Err(format!(
            "PDF total decompressed stream size exceeds maximum ({total_limit} bytes)"
        ));
    }

    Ok(output)
}

/// Measure bounded FlateDecode decompression (including `lopdf`'s raw-deflate
/// fallback at `&payload[2..]`), charging output to the shared document budget.
fn check_flate_stream_bounded(
    payload: &[u8],
    stream_limit: usize,
    total_budget_used: &mut usize,
    total_limit: usize,
) -> Result<(), String> {
    if payload.is_empty() {
        return Ok(());
    }

    let remaining_doc = total_limit.saturating_sub(*total_budget_used);
    let effective_limit = stream_limit.min(remaining_doc);

    let mut decoded_len = bounded_measure_stream(ZlibDecoder::new(payload), effective_limit)
        .map_err(|()| {
            format!("PDF stream exceeds maximum decompressed size ({stream_limit} bytes)")
        })?;

    // Mirror `lopdf::Stream::decompress_zlib`: when zlib fails with empty
    // output (e.g. bad checksum), lopdf retries raw deflate at `&input[2..]`.
    if decoded_len == 0 && payload.len() > 2 {
        decoded_len = bounded_measure_stream(DeflateDecoder::new(&payload[2..]), effective_limit)
            .map_err(|()| {
            format!("PDF stream exceeds maximum decompressed size ({stream_limit} bytes)")
        })?;
    }

    *total_budget_used = total_budget_used.saturating_add(decoded_len);
    if *total_budget_used > total_limit {
        return Err(format!(
            "PDF total decompressed stream size exceeds maximum ({total_limit} bytes)"
        ));
    }

    Ok(())
}

fn measure_allowed_filter(
    filter: AllowedStreamFilter,
    payload: &[u8],
    total_budget_used: &mut usize,
) -> Result<(), String> {
    match filter {
        AllowedStreamFilter::None | AllowedStreamFilter::OpaqueImage => Ok(()),
        AllowedStreamFilter::Flate => check_flate_stream_bounded(
            payload,
            MAX_PDF_DECOMPRESSED_STREAM_BYTES,
            total_budget_used,
            MAX_PDF_TOTAL_DECOMPRESSED_BYTES,
        ),
        AllowedStreamFilter::Ascii85 => {
            let _decoded = decode_ascii85_bounded(
                payload,
                MAX_PDF_DECOMPRESSED_STREAM_BYTES,
                total_budget_used,
                MAX_PDF_TOTAL_DECOMPRESSED_BYTES,
            )?;
            Ok(())
        },
        AllowedStreamFilter::Ascii85Flate => {
            let decoded = decode_ascii85_bounded(
                payload,
                MAX_PDF_DECOMPRESSED_STREAM_BYTES,
                total_budget_used,
                MAX_PDF_TOTAL_DECOMPRESSED_BYTES,
            )?;
            check_flate_stream_bounded(
                &decoded,
                MAX_PDF_DECOMPRESSED_STREAM_BYTES,
                total_budget_used,
                MAX_PDF_TOTAL_DECOMPRESSED_BYTES,
            )
        },
    }
}

/// Pre-parse guard: scan real PDF streams BEFORE `lopdf::Document::load_mem`
/// can decompress `/XRef` or `/ObjStm` streams into unbounded memory.
///
/// Matches `lopdf::parser::stream` (`dictionary`, `space`, `stream`, `space0`,
/// `eol` including lone `\r`), validates the preceding stream dictionary
/// fail-closed against [`AllowedStreamFilter`], and passes the full remaining
/// buffer `&bytes[data_start..]` to self-delimiting zlib/deflate and ASCII85
/// decoders (never truncating at a forged literal `endstream` inside a deflate
/// stored block).
pub(crate) fn validate_raw_pdf_streams(bytes: &[u8]) -> Result<(), String> {
    let mut total_budget_used = 0usize;
    let mut stream_count = 0usize;
    let mut cursor = 0usize;

    while let Some(pos) = find_subslice(bytes, b"stream", cursor) {
        let preceded_ok = pos == 0 || is_pdf_delimiter_or_whitespace(bytes[pos - 1]);
        let after_kw = pos + b"stream".len();

        // Match `lopdf::parser::stream`: `tag("stream"), space0, eol`, where
        // `space0` is `' '` / `'\t'` and `eol` is `\r\n` | `\n` | `\r`.
        let mut idx = after_kw;
        while idx < bytes.len() && matches!(bytes[idx], b' ' | b'\t') {
            idx += 1;
        }
        let data_start = if bytes.get(idx..idx + 2) == Some(b"\r\n") {
            Some(idx + 2)
        } else if matches!(bytes.get(idx), Some(b'\n' | b'\r')) {
            Some(idx + 1)
        } else {
            None
        };

        let Some(data_start) = data_start.filter(|_| preceded_ok) else {
            cursor = after_kw;
            continue;
        };

        // Only tokens immediately preceded by a closing `>>` (modulo PDF
        // whitespace/comments) can be parsed as streams by `lopdf::parser::stream`.
        // Page text containing `stream\n` is skipped, whereas >64 KiB of
        // whitespace/comment padding before `stream` fails closed so padded
        // /XRef bombs cannot hide past the scan window.
        let dict_end = match dict_end_before_stream(bytes, pos) {
            DictBeforeStream::Found(end) => end,
            DictBeforeStream::NotPrecededByDict => {
                cursor = data_start;
                continue;
            },
            DictBeforeStream::WindowExhausted => {
                return Err(
                    "PDF whitespace/comment gap before stream exceeds safety limit".to_string(),
                );
            },
        };

        stream_count += 1;
        if stream_count > MAX_PDF_STREAMS {
            return Err(format!(
                "PDF exceeds maximum stream count ({MAX_PDF_STREAMS})"
            ));
        }

        // Validate EVERY balanced `<< ... >>` candidate ending at `dict_end`
        // (fail closed if none exist or if any candidate declares a disallowed
        // filter) so a forged opening inside an earlier comment can never hide
        // the real stream dictionary's `/Filter`.
        let dicts = collect_balanced_dicts_ending_at(bytes, dict_end);
        if dicts.is_empty() {
            return Err("PDF stream dictionary could not be validated safely".to_string());
        }
        let mut distinct_filters: Vec<AllowedStreamFilter> = Vec::with_capacity(dicts.len());
        for dict in dicts {
            let filter = parse_stream_dict_filter(dict)?;
            if !distinct_filters.contains(&filter) {
                distinct_filters.push(filter);
            }
        }

        // Measure against the full remaining tail (not bounded by a literal
        // `endstream` search) because zlib/deflate and ASCII85 are
        // self-delimiting and `lopdf` resolves stream extent from `/Length`.
        for filter in distinct_filters {
            measure_allowed_filter(filter, &bytes[data_start..], &mut total_budget_used)?;
        }

        cursor = data_start;
    }

    Ok(())
}

/// Validate a single parsed `lopdf::Stream` object fail-closed against the
/// strict filter allowlist and decompressed-size limits.
fn validate_parsed_stream(
    stream: &pdf_extract::Stream,
    total_budget_used: &mut usize,
) -> Result<(), String> {
    if !stream.dict.has(b"Filter") {
        return Ok(());
    }

    // Fail closed if `/Filter` is present but cannot be resolved directly
    // (e.g. an indirect reference `/Filter 10 0 R` or non-name array element).
    let filters = stream
        .filters()
        .map_err(|_| "PDF stream /Filter entry is indirect or invalid".to_string())?;
    let allowed = classify_filter_list(&filters)?;
    measure_allowed_filter(allowed, &stream.content, total_budget_used)
}

/// `lopdf::FilterFunc` invoked during `Document::load_mem_with_options` on
/// every parsed object BEFORE `ObjectStream::new` decompresses `/ObjStm`
/// containers, closing any parser/scanner discrepancy on object streams.
///
/// When an `/ObjStm` fails validation, the object is replaced in place with a
/// marker dictionary so `ObjectStream::new` never runs on it and
/// [`validate_loaded_document`] surfaces the exact error without any
/// thread-local or global state.
pub(crate) fn validate_objstm_during_load(
    object_id: (u32, u16),
    object: &mut pdf_extract::Object,
) -> Option<((u32, u16), pdf_extract::Object)> {
    if let Ok(stream) = object.as_stream()
        && stream.dict.has_type(b"ObjStm")
    {
        let mut single_total = 0usize;
        if let Err(reason) = validate_parsed_stream(stream, &mut single_total) {
            let mut marker = pdf_extract::Dictionary::new();
            marker.set(
                REJECTED_STREAM_MARKER_KEY,
                pdf_extract::Object::String(
                    reason.into_bytes(),
                    pdf_extract::StringFormat::Literal,
                ),
            );
            *object = pdf_extract::Object::Dictionary(marker);
            return Some((object_id, object.clone()));
        }
    }
    Some((object_id, object.clone()))
}

/// Post-load guard: inspect parsed `Object::Stream` filter arrays using
/// `lopdf`'s own dictionary parser (and check for any load-time `/ObjStm`
/// rejection markers) so indirect/hex-escaped filter tricks cannot trigger
/// unbounded decompression during text extraction.
pub(crate) fn validate_loaded_document(doc: &pdf_extract::Document) -> Result<(), String> {
    let mut total_budget_used = 0usize;
    let mut stream_count = 0usize;

    for obj in doc.objects.values() {
        if let pdf_extract::Object::Dictionary(dict) = obj
            && let Ok(pdf_extract::Object::String(reason, _)) = dict.get(REJECTED_STREAM_MARKER_KEY)
        {
            return Err(String::from_utf8_lossy(reason).into_owned());
        }

        let pdf_extract::Object::Stream(stream) = obj else {
            continue;
        };
        stream_count += 1;
        if stream_count > MAX_PDF_STREAMS {
            return Err(format!(
                "PDF exceeds maximum stream count ({MAX_PDF_STREAMS})"
            ));
        }

        validate_parsed_stream(stream, &mut total_budget_used)?;
    }

    Ok(())
}

/// Bounded `io::Write` sink used with `pdf_extract::PlainTextOutput` so text
/// amplification (e.g. recursive Form XObjects) aborts immediately once the
/// per-page budget is exceeded.
pub(crate) struct BoundedTextWriter {
    pub(crate) buf: Vec<u8>,
    limit: usize,
    pub(crate) exceeded: bool,
}

impl BoundedTextWriter {
    pub(crate) fn new(limit: usize) -> Self {
        Self {
            buf: Vec::new(),
            limit,
            exceeded: false,
        }
    }
}

impl io::Write for BoundedTextWriter {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        let remaining = self.limit.saturating_sub(self.buf.len());
        if data.len() <= remaining {
            self.buf.extend_from_slice(data);
            return Ok(data.len());
        }
        self.buf.extend_from_slice(&data[..remaining]);
        self.exceeded = true;
        Err(io::Error::other("PDF extracted text exceeded safety limit"))
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
