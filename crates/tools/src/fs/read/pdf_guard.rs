//! Defense-in-depth PDF decompression and text-amplification guards.
//!
//! `lopdf` 0.42 decompresses streams in three places using unbounded
//! `flate2::read_to_end` / `weezl` buffers:
//! 1. `/XRef` streams during `Reader::read` (reached via `startxref`, `/Prev`,
//!    and `/XRefStm` byte offsets).
//! 2. `/ObjStm` streams during `Reader::load_objects_raw` (via
//!    `ObjectStream::new`).
//! 3. Content/font/XObject streams during `pdf_extract::output_doc_page`.
//!
//! This module bounds every one of those stages in single-pass O(N) time with
//! zero backward heuristics and a strict fail-closed filter allowlist:
//! - [`validate_xref_chain_before_load`] mirrors `lopdf::Reader::get_xref_start`
//!   and walks the exact `startxref` -> `/Prev` / `/XRefStm` chain forward from
//!   known top-level byte offsets, rejecting `/Encrypt` trailers (which bypass
//!   `load_objects_raw`'s filter hook), enforcing [`AllowedStreamFilter`], and
//!   measuring `/XRef` streams against the full remaining tail
//!   `&buf[data_start..]` (so embedded literal `endstream` bytes cannot hide a
//!   FlateDecode bomb).
//! - [`LoadBudgetGuard`] + [`validate_objstm_during_load`] validate every
//!   `/ObjStm` stream using `lopdf`'s own `/Length`-parsed `Stream` BEFORE
//!   `ObjectStream::new` runs, charging a shared document-wide 32 MiB budget.
//! - [`validate_loaded_document`] sweeps every remaining `Object::Stream` in
//!   `doc.objects` fail-closed before `output_doc_page` runs.
//! - [`BoundedTextWriter`] caps extracted page text (2 MiB/page, 4 MiB/request)
//!   against Form XObject text-amplification bombs.

use {
    flate2::read::{DeflateDecoder, ZlibDecoder},
    std::{
        cell::RefCell,
        collections::HashSet,
        io,
        time::{Duration, Instant},
    },
};

/// Maximum decompressed bytes permitted for any single PDF stream.
pub(crate) const MAX_PDF_DECOMPRESSED_STREAM_BYTES: usize = 8 * 1024 * 1024;

/// Maximum total decompressed/decoded bytes permitted across all streams in
/// one PDF (shared across `/XRef`, `/ObjStm`, ASCII85, and FlateDecode stages).
pub(crate) const MAX_PDF_TOTAL_DECOMPRESSED_BYTES: usize = 32 * 1024 * 1024;

/// Maximum number of stream objects permitted in one PDF.
const MAX_PDF_STREAMS: usize = 4_096;

/// Maximum number of xref sections followed through `/Prev` and `/XRefStm`.
const MAX_XREF_SECTIONS: usize = 256;

/// Maximum total xref entries scanned across plain-text `xref` tables.
const MAX_XREF_TABLE_ENTRIES: usize = 250_000;

/// Maximum extracted text bytes buffered for any single page (guards against
/// Form XObject / text-amplification bombs even in uncompressed PDFs).
pub(crate) const MAX_PDF_EXTRACTED_PAGE_BYTES: usize = 2 * 1024 * 1024;

/// Maximum extracted text bytes buffered across all requested pages.
pub(crate) const MAX_PDF_EXTRACTED_TOTAL_BYTES: usize = 4 * 1024 * 1024;

/// Maximum `/Parent` inheritance chain depth allowed on a page (guards against
/// cyclic `/Parent` links in `pdf_extract::get_inherited`).
const MAX_PDF_PARENT_DEPTH: usize = 64;

/// Maximum number of content-stream references in a page's `/Contents` array.
const MAX_PDF_PAGE_CONTENT_STREAMS: usize = 256;

/// Maximum Form XObject `Do` recursion depth permitted on a single page.
const MAX_PDF_XOBJECT_DEPTH: usize = 16;

/// Maximum cumulative Form XObject `Do` invocations permitted on a single page
/// (blocks exponential DAG expansion bombs like `X0 -> 2*X1 -> 4*X2 -> ...`).
const MAX_PDF_XOBJECT_CALLS: usize = 256;

/// Maximum cumulative content-stream bytes decoded across a page and all
/// expanded Form XObjects.
const MAX_PDF_PAGE_EXPANDED_CONTENT_BYTES: usize = 16 * 1024 * 1024;

/// Maximum cumulative PDF content-stream operations permitted across a page
/// and all expanded Form XObjects.
const MAX_PDF_CONTENT_OPS: usize = 200_000;

/// Wall-clock deadline for a single PDF extraction request.
pub(crate) const PDF_EXTRACT_TIMEOUT: Duration = Duration::from_secs(30);

/// Internal dictionary key inserted by [`validate_objstm_during_load`] when an
/// `/ObjStm` fails load-time validation so `ObjectStream::new` never runs on it.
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

/// Skip PDF whitespace and `% ...` comments moving forward in O(n).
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

/// Parse an unsigned ASCII decimal integer starting at `buf[i]`.
fn parse_usize_token(buf: &[u8], i: usize) -> Option<(usize, usize)> {
    let mut end = i;
    while end < buf.len() && buf[end].is_ascii_digit() {
        end += 1;
    }
    if end == i {
        return None;
    }
    let val = std::str::from_utf8(&buf[i..end])
        .ok()?
        .parse::<usize>()
        .ok()?;
    Some((val, end))
}

/// Parse a non-negative integer dictionary value (rejecting indirect
/// references `<obj> <gen> R` and non-integers fail-closed).
fn parse_direct_offset(buf: &[u8], start: usize) -> Result<(usize, usize), String> {
    let Some((val, end)) = parse_usize_token(buf, start) else {
        return Err("PDF xref /Prev or /XRefStm entry is not a direct offset".to_string());
    };
    let next = skip_ws_and_comments(buf, end);
    if next < buf.len() && buf[next].is_ascii_digit() {
        // Guard against `<obj> <gen> R` indirect references.
        if let Some((_, gen_end)) = parse_usize_token(buf, next) {
            let after_gen = skip_ws_and_comments(buf, gen_end);
            if buf.get(after_gen) == Some(&b'R') {
                return Err("PDF xref /Prev or /XRefStm entry is an indirect reference".to_string());
            }
        }
    }
    Ok((val, end))
}

/// Scan forward from `start` (where `&bytes[start..start+2] == b"<<"`) to find
/// the matching `>>`, properly skipping literal strings `(...)`, hex strings
/// `<...>`, `%` comments, and nested `<< ... >>`.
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

/// Skip a single PDF value inside a dictionary (nested `<<...>>`, `[...]`,
/// `(...)`, `<...>`, `/Name`, or primitive/indirect-ref tokens).
fn skip_dict_value(dict: &[u8], mut i: usize) -> Result<usize, String> {
    i = skip_ws_and_comments(dict, i);
    if i >= dict.len() {
        return Ok(i);
    }
    match dict[i] {
        b'<' if dict.get(i + 1) == Some(&b'<') => scan_balanced_dict_end(dict, i, dict.len())
            .ok_or_else(|| "malformed nested dictionary in PDF header".to_string()),
        b'(' => skip_literal_string(dict, i)
            .ok_or_else(|| "unterminated string literal in PDF header".to_string()),
        b'<' => skip_hex_string(dict, i)
            .ok_or_else(|| "unterminated hex string in PDF header".to_string()),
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
                        i = skip_literal_string(dict, i)
                            .ok_or_else(|| "unterminated string in PDF header array".to_string())?;
                    },
                    b'<' if dict.get(i + 1) == Some(&b'<') => {
                        i = scan_balanced_dict_end(dict, i, dict.len()).ok_or_else(|| {
                            "malformed dictionary in PDF header array".to_string()
                        })?;
                    },
                    b'<' => {
                        i = skip_hex_string(dict, i).ok_or_else(|| {
                            "unterminated hex string in PDF header array".to_string()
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
                return Err("unterminated array in PDF header".to_string());
            }
            Ok(i)
        },
        b'/' => parse_pdf_name(dict, i)
            .map(|(_, next)| next)
            .ok_or_else(|| "malformed name in PDF header".to_string()),
        _ => {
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

struct XrefDictMeta {
    filter: AllowedStreamFilter,
    prev: Option<usize>,
    xref_stm: Option<usize>,
    has_encrypt: bool,
}

/// Parse top-level `/Filter`, `/Prev`, `/XRefStm`, and `/Encrypt` entries from
/// a balanced trailer or `/XRef` stream dictionary in a single forward pass.
///
/// Rejects any duplicate top-level key (e.g. duplicate `/Prev`, `/XRefStm`,
/// `/Encrypt`, `/Size`, `/Filter`, `/DecodeParms`, `/Length`) so parser
/// key-precedence differences cannot hide an extra xref chain or filter.
fn parse_xref_dict_meta(dict: &[u8], check_filter: bool) -> Result<XrefDictMeta, String> {
    if dict.len() < 4 || !dict.starts_with(b"<<") || !dict.ends_with(b">>") {
        return Err("invalid PDF trailer/xref dictionary boundaries".to_string());
    }
    let body = &dict[2..dict.len() - 2];
    let mut i = 0usize;
    let mut seen_keys: HashSet<Vec<u8>> = HashSet::new();
    let mut parsed_filter: Option<AllowedStreamFilter> = None;
    let mut prev: Option<usize> = None;
    let mut xref_stm: Option<usize> = None;
    let mut has_encrypt = false;

    while i < body.len() {
        i = skip_ws_and_comments(body, i);
        if i >= body.len() {
            break;
        }
        let Some((key, after_key)) = parse_pdf_name(body, i) else {
            return Err("unexpected token in PDF trailer/xref dictionary".to_string());
        };
        if !seen_keys.insert(key.clone()) {
            return Err(format!(
                "PDF trailer/xref dictionary contains duplicate key /{}",
                String::from_utf8_lossy(&key)
            ));
        }
        let val_start = skip_ws_and_comments(body, after_key);
        if check_filter && key == b"Filter" {
            let (filters, next_i) = parse_direct_filter_value(body, val_start)?;
            let refs: Vec<&[u8]> = filters.iter().map(Vec::as_slice).collect();
            parsed_filter = Some(classify_filter_list(&refs)?);
            i = next_i;
        } else if key == b"Prev" {
            let (offset, next_i) = parse_direct_offset(body, val_start)?;
            prev = Some(offset);
            i = next_i;
        } else if key == b"XRefStm" {
            let (offset, next_i) = parse_direct_offset(body, val_start)?;
            xref_stm = Some(offset);
            i = next_i;
        } else if key == b"Encrypt" {
            has_encrypt = true;
            i = skip_dict_value(body, val_start)?;
        } else {
            i = skip_dict_value(body, val_start)?;
        }
    }

    Ok(XrefDictMeta {
        filter: parsed_filter.unwrap_or(AllowedStreamFilter::None),
        prev,
        xref_stm,
        has_encrypt,
    })
}

/// Mirror `lopdf::Reader::get_xref_start` byte-for-byte.
fn find_xref_start(buf: &[u8]) -> Result<usize, String> {
    let seek_pos = buf.len().saturating_sub(512);
    let eof_pos = buf[seek_pos..]
        .windows(b"%%EOF".len())
        .rposition(|w| w == b"%%EOF")
        .map(|rel| seek_pos + rel)
        .filter(|&pos| pos > 25)
        .ok_or_else(|| "missing PDF %%EOF marker".to_string())?;

    let start_search = eof_pos - 25;
    let startxref_pos = buf[start_search..eof_pos]
        .windows(b"startxref".len())
        .rposition(|w| w == b"startxref")
        .map(|rel| start_search + rel)
        .ok_or_else(|| "missing PDF startxref marker".to_string())?;

    let num_start = skip_ws_and_comments(buf, startxref_pos + b"startxref".len());
    let (xref_offset, _) = parse_usize_token(buf, num_start)
        .ok_or_else(|| "invalid PDF startxref offset".to_string())?;
    if xref_offset > buf.len() {
        return Err("PDF startxref offset exceeds file length".to_string());
    }
    Ok(xref_offset)
}

fn keyword_at(buf: &[u8], i: usize, kw: &[u8]) -> bool {
    buf.get(i..i + kw.len()) == Some(kw)
        && buf
            .get(i + kw.len())
            .is_none_or(|&b| is_pdf_delimiter_or_whitespace(b))
}

/// Advance forward past a plain-text `xref` table (starting right after the
/// `xref` keyword) to the `trailer` keyword and return the offset right after
/// `trailer`.
fn skip_plain_xref_table_to_trailer(buf: &[u8], mut i: usize) -> Result<usize, String> {
    let mut total_entries = 0usize;
    loop {
        i = skip_ws_and_comments(buf, i);
        if i >= buf.len() {
            return Err("unexpected EOF while scanning PDF xref table".to_string());
        }
        if keyword_at(buf, i, b"trailer") {
            return Ok(i + b"trailer".len());
        }
        // Subsection header: `<first_obj> <entry_count>`.
        let (_, after_first) = parse_usize_token(buf, i)
            .ok_or_else(|| "malformed PDF xref subsection header".to_string())?;
        let count_start = skip_ws_and_comments(buf, after_first);
        let (count, after_count) = parse_usize_token(buf, count_start)
            .ok_or_else(|| "malformed PDF xref subsection count".to_string())?;
        total_entries = total_entries.saturating_add(count);
        if total_entries > MAX_XREF_TABLE_ENTRIES {
            return Err("PDF xref table exceeds maximum entry count".to_string());
        }
        i = after_count;
        for _ in 0..count {
            // Each entry is `<offset> <generation> <f|n>`.
            i = skip_ws_and_comments(buf, i);
            let (_, after_off) = parse_usize_token(buf, i)
                .ok_or_else(|| "malformed PDF xref entry offset".to_string())?;
            let gen_start = skip_ws_and_comments(buf, after_off);
            let (_, after_gen) = parse_usize_token(buf, gen_start)
                .ok_or_else(|| "malformed PDF xref entry generation".to_string())?;
            let flag_pos = skip_ws_and_comments(buf, after_gen);
            if !matches!(buf.get(flag_pos), Some(b'f' | b'n')) {
                return Err("malformed PDF xref entry flag".to_string());
            }
            i = flag_pos + 1;
        }
    }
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
/// a per-stream cap and a shared document-wide work budget. Fails closed on
/// mid-group `z` or `u32` group overflow so malformed ASCII85 trailers can
/// never hide a wrapped FlateDecode bomb.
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

/// Pre-parse guard: walk the exact `startxref` -> `/Prev` / `/XRefStm` chain
/// forward from known top-level byte offsets (mirroring `lopdf::Reader::read`)
/// BEFORE `Document::load_mem_with_options` can decompress any `/XRef` stream.
///
/// Returns the cumulative decompressed bytes already consumed by `/XRef`
/// streams so [`LoadBudgetGuard`] and [`validate_loaded_document`] enforce one
/// shared document-wide 32 MiB budget.
pub(crate) fn validate_xref_chain_before_load(bytes: &[u8]) -> Result<usize, String> {
    // Fail closed if `%PDF-` is missing or preceded by junk bytes.
    // `lopdf` 0.42 resolves `startxref`, `/Prev`, and `/XRefStm` from offset 0
    // even when `%PDF-` appears later in the file, so requiring `%PDF-` at
    // byte 0 guarantees byte-for-byte xref offset parity.
    if !bytes.starts_with(b"%PDF-") {
        return Err("PDF must start with a %PDF- header at byte offset 0".to_string());
    }
    let buf = bytes;

    let initial_xref = find_xref_start(buf)?;
    let mut queue = vec![initial_xref];
    let mut seen = HashSet::new();
    let mut total_budget_used = 0usize;

    while let Some(offset) = queue.pop() {
        if !seen.insert(offset) {
            continue;
        }
        if seen.len() > MAX_XREF_SECTIONS {
            return Err(format!(
                "PDF exceeds maximum xref section count ({MAX_XREF_SECTIONS})"
            ));
        }
        if offset > buf.len() {
            return Err("PDF xref offset exceeds file length".to_string());
        }

        let i = skip_ws_and_comments(buf, offset);
        if keyword_at(buf, i, b"xref") {
            let after_trailer = skip_plain_xref_table_to_trailer(buf, i + b"xref".len())?;
            let dict_start = skip_ws_and_comments(buf, after_trailer);
            let dict_end = scan_balanced_dict_end(buf, dict_start, buf.len())
                .ok_or_else(|| "malformed PDF trailer dictionary".to_string())?;
            let meta = parse_xref_dict_meta(&buf[dict_start..dict_end], false)?;
            if meta.has_encrypt {
                return Err("document is encrypted and requires a password".to_string());
            }
            if let Some(prev) = meta.prev {
                queue.push(prev);
            }
            if let Some(xref_stm) = meta.xref_stm {
                queue.push(xref_stm);
            }
        } else {
            // Cross-reference stream object: `<obj> <gen> obj << ... >> stream ...`.
            let (_, after_obj_num) = parse_usize_token(buf, i)
                .ok_or_else(|| "invalid PDF xref section or object header".to_string())?;
            let gen_start = skip_ws_and_comments(buf, after_obj_num);
            let (_, after_gen) = parse_usize_token(buf, gen_start)
                .ok_or_else(|| "invalid PDF xref object generation".to_string())?;
            let obj_kw = skip_ws_and_comments(buf, after_gen);
            if !keyword_at(buf, obj_kw, b"obj") {
                return Err("expected 'obj' in PDF xref stream header".to_string());
            }
            let dict_start = skip_ws_and_comments(buf, obj_kw + b"obj".len());
            let dict_end = scan_balanced_dict_end(buf, dict_start, buf.len())
                .ok_or_else(|| "malformed PDF xref stream dictionary".to_string())?;
            let meta = parse_xref_dict_meta(&buf[dict_start..dict_end], true)?;
            if meta.has_encrypt {
                return Err("document is encrypted and requires a password".to_string());
            }

            let stream_kw = skip_ws_and_comments(buf, dict_end);
            if !keyword_at(buf, stream_kw, b"stream") {
                return Err("expected 'stream' after PDF xref dictionary".to_string());
            }
            // Match `lopdf::parser::stream`: `tag("stream"), space0, eol`.
            let mut idx = stream_kw + b"stream".len();
            while idx < buf.len() && matches!(buf[idx], b' ' | b'\t') {
                idx += 1;
            }
            let data_start = if buf.get(idx..idx + 2) == Some(b"\r\n") {
                idx + 2
            } else if matches!(buf.get(idx), Some(b'\n' | b'\r')) {
                idx + 1
            } else {
                return Err("expected EOL after PDF xref stream keyword".to_string());
            };

            // Measure full remaining tail (never truncating at literal `endstream`)
            // so forged `endstream` bytes inside deflate stored blocks cannot hide a bomb.
            measure_allowed_filter(meta.filter, &buf[data_start..], &mut total_budget_used)?;

            if let Some(prev) = meta.prev {
                queue.push(prev);
            }
            if let Some(xref_stm) = meta.xref_stm {
                queue.push(xref_stm);
            }
        }
    }

    Ok(total_budget_used)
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

struct LoadBudgetState {
    total_budget_used: usize,
    stream_count: usize,
}

thread_local! {
    static LOAD_BUDGET: RefCell<LoadBudgetState> = const {
        RefCell::new(LoadBudgetState {
            total_budget_used: 0,
            stream_count: 0,
        })
    };
}

/// RAII scope tracking cumulative decompression budget across `/XRef` and
/// `/ObjStm` streams during `Document::load_mem_with_options`. Always resets
/// thread-local state on drop (including unwinds).
pub(crate) struct LoadBudgetGuard;

impl LoadBudgetGuard {
    pub(crate) fn enter(initial_budget_used: usize) -> Self {
        LOAD_BUDGET.with(|slot| {
            let mut state = slot.borrow_mut();
            state.total_budget_used = initial_budget_used;
            state.stream_count = 0;
        });
        Self
    }

    pub(crate) fn total_used(&self) -> usize {
        LOAD_BUDGET.with(|slot| slot.borrow().total_budget_used)
    }
}

impl Drop for LoadBudgetGuard {
    fn drop(&mut self) {
        LOAD_BUDGET.with(|slot| {
            let mut state = slot.borrow_mut();
            state.total_budget_used = 0;
            state.stream_count = 0;
        });
    }
}

/// `lopdf::FilterFunc` invoked during `Document::load_mem_with_options` on
/// every parsed object BEFORE `ObjectStream::new` decompresses `/ObjStm`
/// containers.
///
/// Validates every `/ObjStm` against the strict filter allowlist, per-stream
/// 8 MiB cap, and cumulative 32 MiB document budget. Rejected `/ObjStm` objects
/// are replaced in place with a marker dictionary so `ObjectStream::new` never
/// runs on them and [`validate_loaded_document`] surfaces the exact error.
pub(crate) fn validate_objstm_during_load(
    object_id: (u32, u16),
    object: &mut pdf_extract::Object,
) -> Option<((u32, u16), pdf_extract::Object)> {
    if let Ok(stream) = object.as_stream()
        && stream.dict.has_type(b"ObjStm")
    {
        let check_result = LOAD_BUDGET.with(|slot| {
            let mut state = slot.borrow_mut();
            state.stream_count += 1;
            if state.stream_count > MAX_PDF_STREAMS {
                return Err(format!(
                    "PDF exceeds maximum stream count ({MAX_PDF_STREAMS})"
                ));
            }
            validate_parsed_stream(stream, &mut state.total_budget_used)
        });
        if let Err(reason) = check_result {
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

fn is_image_xobject_stream(doc: &pdf_extract::Document, stream: &pdf_extract::Stream) -> bool {
    stream
        .dict
        .get(b"Subtype")
        .ok()
        .and_then(|obj| doc.dereference(obj).ok())
        .and_then(|(_, obj)| obj.as_name().ok())
        == Some(b"Image")
}

/// Post-load guard: inspect every parsed `Object::Stream` in `doc.objects`
/// (continuing from `budget_after_load`), check for any load-time `/ObjStm`
/// rejection markers, and neutralize `/Subtype /Image` stream payloads before
/// `output_doc_page` runs.
pub(crate) fn validate_loaded_document(
    doc: &mut pdf_extract::Document,
    budget_after_load: usize,
    deadline: Instant,
) -> Result<(), String> {
    let mut total_budget_used = budget_after_load;
    let mut stream_count = 0usize;
    let mut image_xobject_ids = Vec::new();

    for (&id, obj) in &doc.objects {
        if Instant::now() >= deadline {
            return Err("PDF text extraction timed out".to_string());
        }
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

        // `/ObjStm` streams were already validated and charged during load.
        if stream.dict.has_type(b"ObjStm") {
            continue;
        }

        validate_parsed_stream(stream, &mut total_budget_used)?;

        if is_image_xobject_stream(doc, stream) {
            image_xobject_ids.push(id);
        }
    }

    // Image XObjects (`/Subtype /Image`) hold raster pixel data, never PDF
    // text operators. `pdf_extract` 0.12 does not check `/Subtype` on `Do`,
    // so clearing image stream payloads here prevents both wasted decoding of
    // repeated images and spoofed `/Subtype /Image` streams smuggling `Do`
    // recursion into `output_doc_page`.
    for id in image_xobject_ids {
        if let Some(pdf_extract::Object::Stream(stream)) = doc.objects.get_mut(&id) {
            stream.content.clear();
            stream.dict.remove(b"Filter");
            stream.dict.set(b"Length", pdf_extract::Object::Integer(0));
        }
    }

    Ok(())
}

struct PageWorkBudget {
    xobject_calls: usize,
    content_ops: usize,
    expanded_bytes: usize,
    deadline: Instant,
}

fn decode_validated_stream(stream: &pdf_extract::Stream) -> Vec<u8> {
    if stream.filters().is_ok() {
        stream
            .decompressed_content()
            .unwrap_or_else(|_| stream.content.clone())
    } else {
        stream.content.clone()
    }
}

fn validate_content_stream_ops(
    doc: &pdf_extract::Document,
    content_bytes: &[u8],
    resources: &pdf_extract::Dictionary,
    depth: usize,
    active_xobjects: &mut HashSet<pdf_extract::ObjectId>,
    budget: &mut PageWorkBudget,
) -> Result<(), String> {
    if Instant::now() >= budget.deadline {
        return Err("PDF text extraction timed out".to_string());
    }

    let Ok(content) = pdf_extract::content::Content::decode(content_bytes) else {
        return Ok(());
    };

    budget.content_ops = budget.content_ops.saturating_add(content.operations.len());
    if budget.content_ops > MAX_PDF_CONTENT_OPS {
        return Err(format!(
            "PDF page content exceeds maximum operation count ({MAX_PDF_CONTENT_OPS})"
        ));
    }

    let xobjects_dict = resources
        .get(b"XObject")
        .ok()
        .and_then(|obj| doc.dereference(obj).ok())
        .and_then(|(_, obj)| obj.as_dict().ok());

    for op in &content.operations {
        if op.operator != "Do" {
            continue;
        }
        if Instant::now() >= budget.deadline {
            return Err("PDF text extraction timed out".to_string());
        }

        let Some(name) = op.operands.first().and_then(|o| o.as_name().ok()) else {
            continue;
        };
        let Some(xobjects) = xobjects_dict else {
            continue;
        };
        let Ok(entry) = xobjects.get(name) else {
            continue;
        };
        let Ok((maybe_id, target)) = doc.dereference(entry) else {
            continue;
        };
        let Ok(xf) = target.as_stream() else {
            continue;
        };

        // Image XObjects were already validated and neutralized in
        // `validate_loaded_document`, so repeated images neither trigger
        // Form-only limits nor recurse in `pdf_extract`.
        if maybe_id.is_some() && is_image_xobject_stream(doc, xf) {
            continue;
        }

        budget.xobject_calls += 1;
        if budget.xobject_calls > MAX_PDF_XOBJECT_CALLS {
            return Err(format!(
                "PDF page exceeds maximum Form XObject invocation count ({MAX_PDF_XOBJECT_CALLS})"
            ));
        }

        if let Some(xf_id) = maybe_id
            && active_xobjects.contains(&xf_id)
        {
            return Err(format!(
                "PDF Form XObject {} {} contains a recursive cycle",
                xf_id.0, xf_id.1
            ));
        }
        if depth >= MAX_PDF_XOBJECT_DEPTH {
            return Err(format!(
                "PDF Form XObject nesting depth exceeds maximum ({MAX_PDF_XOBJECT_DEPTH})"
            ));
        }

        // Mirror `pdf_extract::Processor::process_stream`: inherit parent
        // `/Resources` when the Form XObject dictionary has none of its own.
        let child_resources = xf
            .dict
            .get(b"Resources")
            .ok()
            .and_then(|obj| doc.dereference(obj).ok())
            .and_then(|(_, obj)| obj.as_dict().ok())
            .unwrap_or(resources);

        let xf_bytes = decode_validated_stream(xf);
        budget.expanded_bytes = budget.expanded_bytes.saturating_add(xf_bytes.len());
        if budget.expanded_bytes > MAX_PDF_PAGE_EXPANDED_CONTENT_BYTES {
            return Err(format!(
                "PDF page Form XObjects exceed maximum expanded size ({MAX_PDF_PAGE_EXPANDED_CONTENT_BYTES} bytes)"
            ));
        }

        if let Some(xf_id) = maybe_id {
            active_xobjects.insert(xf_id);
        }
        let res = validate_content_stream_ops(
            doc,
            &xf_bytes,
            child_resources,
            depth + 1,
            active_xobjects,
            budget,
        );
        if let Some(xf_id) = maybe_id {
            active_xobjects.remove(&xf_id);
        }
        res?;
    }

    Ok(())
}

/// Pre-extraction structural & work-budget guard for a single page.
///
/// Neutralizes unbounded recursion and hang vectors in `pdf_extract` before
/// `output_doc_page` runs:
/// 1. Detects cyclic or overly deep `/Parent` chains (which otherwise cause
///    infinite recursion in `pdf_extract::get_inherited`).
/// 2. Bounds `/Contents` stream count and cumulative decoded page content size
///    (blocking repeated-stream amplification in `lopdf::get_page_content`).
/// 3. Traces all Form XObject `Do` invocations to reject direct/indirect
///    cycles, excessive nesting depth, exponential DAG fan-out, and excessive
///    content-stream operation counts even when zero text is emitted.
pub(crate) fn validate_page_extraction_safety(
    doc: &pdf_extract::Document,
    page_id: pdf_extract::ObjectId,
    deadline: Instant,
) -> Result<(), String> {
    if Instant::now() >= deadline {
        return Err("PDF text extraction timed out".to_string());
    }

    let page_dict = doc
        .get_object(page_id)
        .and_then(pdf_extract::Object::as_dict)
        .map_err(|_| "PDF page object is missing or not a dictionary".to_string())?;

    // Walk the full `/Parent` chain to catch cycles and resolve inherited `/Resources`.
    let mut seen_parents = HashSet::from([page_id]);
    let mut inherited_resources: Option<&pdf_extract::Dictionary> = None;
    let mut cur_dict = page_dict;
    loop {
        if inherited_resources.is_none() {
            inherited_resources = cur_dict
                .get(b"Resources")
                .ok()
                .and_then(|obj| doc.dereference(obj).ok())
                .and_then(|(_, obj)| obj.as_dict().ok());
        }
        let Ok(parent_id) = cur_dict
            .get(b"Parent")
            .and_then(pdf_extract::Object::as_reference)
        else {
            break;
        };
        if !seen_parents.insert(parent_id) {
            return Err("PDF page tree contains a cyclic /Parent reference".to_string());
        }
        if seen_parents.len() > MAX_PDF_PARENT_DEPTH {
            return Err(format!(
                "PDF page /Parent chain exceeds maximum depth ({MAX_PDF_PARENT_DEPTH})"
            ));
        }
        let Ok(parent_dict) = doc.get_dictionary(parent_id) else {
            break;
        };
        cur_dict = parent_dict;
    }

    let content_ids = doc.get_page_contents(page_id);
    if content_ids.len() > MAX_PDF_PAGE_CONTENT_STREAMS {
        return Err(format!(
            "PDF page /Contents exceeds maximum stream count ({MAX_PDF_PAGE_CONTENT_STREAMS})"
        ));
    }

    let mut page_content = Vec::new();
    let mut expanded_bytes = 0usize;
    for content_id in content_ids {
        if Instant::now() >= deadline {
            return Err("PDF text extraction timed out".to_string());
        }
        if let Ok(stream) = doc
            .get_object(content_id)
            .and_then(pdf_extract::Object::as_stream)
        {
            let decoded = decode_validated_stream(stream);
            expanded_bytes = expanded_bytes
                .saturating_add(decoded.len())
                .saturating_add(1);
            if expanded_bytes > MAX_PDF_PAGE_EXPANDED_CONTENT_BYTES {
                return Err(format!(
                    "PDF page content exceeds maximum expanded size ({MAX_PDF_PAGE_EXPANDED_CONTENT_BYTES} bytes)"
                ));
            }
            page_content.extend_from_slice(&decoded);
            page_content.push(b'\n');
        }
    }

    let empty_resources = pdf_extract::Dictionary::new();
    let resources = inherited_resources.unwrap_or(&empty_resources);
    let mut active_xobjects = HashSet::new();
    let mut budget = PageWorkBudget {
        xobject_calls: 0,
        content_ops: 0,
        expanded_bytes,
        deadline,
    };

    validate_content_stream_ops(
        doc,
        &page_content,
        resources,
        0,
        &mut active_xobjects,
        &mut budget,
    )
}

/// Bounded `io::Write` sink used with `pdf_extract::PlainTextOutput` so text
/// amplification or slow page extraction aborts immediately once the per-page
/// byte budget or wall-clock deadline is exceeded.
pub(crate) struct BoundedTextWriter {
    pub(crate) buf: Vec<u8>,
    limit: usize,
    deadline: Instant,
    pub(crate) exceeded: bool,
    pub(crate) timed_out: bool,
}

impl BoundedTextWriter {
    pub(crate) fn new(limit: usize, deadline: Instant) -> Self {
        Self {
            buf: Vec::new(),
            limit,
            deadline,
            exceeded: false,
            timed_out: false,
        }
    }
}

impl io::Write for BoundedTextWriter {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        if Instant::now() >= self.deadline {
            self.timed_out = true;
            return Err(io::Error::other("PDF text extraction timed out"));
        }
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
