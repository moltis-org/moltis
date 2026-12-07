//! Defense-in-depth PDF decompression and text-amplification guards.
//!
//! `lopdf` 0.42 decompresses `/XRef` and `/ObjStm` streams during
//! `Document::load_mem`, and `pdf_extract` decompresses content/font/XObject
//! streams during `output_doc_page`, using unbounded `flate2::read_to_end` /
//! `weezl` buffers. This module bounds every stage before and during loading:
//!
//! 1. Pre-parse raw stream validation matching `lopdf::parser::stream`
//!    (`stream`, `space0`, `eol` including lone `\r`), passing the full
//!    remaining buffer `&bytes[data_start..]` to self-delimiting zlib/deflate
//!    and ASCII85 decoders so forged literal `endstream` bytes inside stored
//!    blocks cannot hide a bomb.
//! 2. Load-time `lopdf::FilterFunc` validating `/ObjStm` streams using
//!    `lopdf`'s own `/Length`-parsed `Stream` BEFORE `ObjectStream::new` runs.
//! 3. Post-load `Document` stream sweep validating every parsed stream filter
//!    and decompressed size.
//! 4. Per-page `BoundedTextWriter` capping extracted text against Form XObject
//!    amplification bombs.

use {
    flate2::read::{DeflateDecoder, ZlibDecoder},
    std::io,
};

/// Maximum decompressed bytes permitted for any single PDF stream.
pub(crate) const MAX_PDF_DECOMPRESSED_STREAM_BYTES: usize = 8 * 1024 * 1024;

/// Maximum total decompressed bytes permitted across all streams in one PDF.
const MAX_PDF_TOTAL_DECOMPRESSED_BYTES: usize = 32 * 1024 * 1024;

/// Maximum number of stream objects permitted in one PDF.
const MAX_PDF_STREAMS: usize = 4_096;

/// Maximum nested decompression passes checked on a single stream payload.
const MAX_PDF_NESTED_FLATE_LAYERS: usize = 4;

/// Maximum extracted text bytes buffered for any single page (guards against
/// Form XObject / text-amplification bombs even in uncompressed PDFs).
pub(crate) const MAX_PDF_EXTRACTED_PAGE_BYTES: usize = 2 * 1024 * 1024;

/// Maximum extracted text bytes buffered across all requested pages.
pub(crate) const MAX_PDF_EXTRACTED_TOTAL_BYTES: usize = 4 * 1024 * 1024;

/// Internal dictionary key inserted by [`validate_objstm_during_load`] when a
/// stream fails load-time validation, avoiding thread-locals/globals even if
/// `lopdf` parses objects on a Rayon thread pool.
const REJECTED_STREAM_MARKER_KEY: &[u8] = b"__moltis_rejected_pdf_stream__";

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

fn rfind_obj_start(bytes: &[u8], stream_pos: usize, floor: usize) -> usize {
    let slice = &bytes[floor..stream_pos];
    let mut idx = slice.len();
    while idx >= 3 {
        if &slice[idx - 3..idx] == b"obj" {
            let abs = floor + idx - 3;
            let before_ok = abs == 0 || is_pdf_delimiter_or_whitespace(bytes[abs - 1]);
            let after_pos = abs + 3;
            let after_ok =
                after_pos >= stream_pos || is_pdf_delimiter_or_whitespace(bytes[after_pos]);
            if before_ok && after_ok {
                return after_pos;
            }
        }
        idx -= 1;
    }
    floor
}

/// Inspect the stream dictionary region immediately preceding `stream` at
/// `stream_pos`, scanning forward from the nearest preceding `obj` marker so
/// PDF string literals `(...)`, hex strings `<...>`, and `%` comments are
/// skipped cleanly (so ordinary page text like `(See /LZWDecode)` is never
/// mistaken for a stream filter).
fn validate_preceding_stream_dictionary(bytes: &[u8], stream_pos: usize) -> Result<(), String> {
    const MAX_DICT_WINDOW: usize = 64 * 1024;
    let floor = stream_pos.saturating_sub(MAX_DICT_WINDOW);
    let scan_start = rfind_obj_start(bytes, stream_pos, floor);
    let region = &bytes[scan_start..stream_pos];

    let Some(first_dict) = find_subslice(region, b"<<", 0) else {
        return Ok(());
    };
    let dict = &region[first_dict..];

    let mut i = 0usize;
    let mut dict_depth = 0usize;
    let mut decoded = Vec::with_capacity(32);
    let mut is_xref_or_objstm = false;
    let mut has_indirect_filter = false;
    let mut prev_was_filter_key = false;

    while i < dict.len() {
        match dict[i] {
            b'%' => {
                while i < dict.len() && !matches!(dict[i], b'\n' | b'\r') {
                    i += 1;
                }
            },
            b'(' => {
                let mut paren_depth = 1usize;
                i += 1;
                while i < dict.len() && paren_depth > 0 {
                    match dict[i] {
                        b'\\' => i = (i + 2).min(dict.len()),
                        b'(' => {
                            paren_depth += 1;
                            i += 1;
                        },
                        b')' => {
                            paren_depth -= 1;
                            i += 1;
                        },
                        _ => i += 1,
                    }
                }
                prev_was_filter_key = false;
            },
            b'<' if dict.get(i + 1) == Some(&b'<') => {
                dict_depth += 1;
                prev_was_filter_key = false;
                i += 2;
            },
            b'>' if dict.get(i + 1) == Some(&b'>') => {
                dict_depth = dict_depth.saturating_sub(1);
                prev_was_filter_key = false;
                i += 2;
            },
            b'<' => {
                i += 1;
                while i < dict.len() && dict[i] != b'>' {
                    i += 1;
                }
                if i < dict.len() {
                    i += 1;
                }
                prev_was_filter_key = false;
            },
            b'/' if dict_depth > 0 => {
                i += 1;
                decoded.clear();
                while i < dict.len() && !is_pdf_delimiter_or_whitespace(dict[i]) {
                    if dict[i] == b'#'
                        && i + 2 < dict.len()
                        && let (Some(hi), Some(lo)) =
                            (hex_nibble(dict[i + 1]), hex_nibble(dict[i + 2]))
                    {
                        decoded.push((hi << 4) | lo);
                        i += 3;
                        continue;
                    }
                    decoded.push(dict[i]);
                    i += 1;
                }
                if decoded == b"LZWDecode" {
                    return Err("PDF uses unsupported LZWDecode compression".to_string());
                }
                if decoded == b"XRef" || decoded == b"ObjStm" {
                    is_xref_or_objstm = true;
                }
                prev_was_filter_key = decoded == b"Filter" || decoded == b"F";
            },
            b if b.is_ascii_digit() && prev_was_filter_key && dict_depth > 0 => {
                // Detect indirect `/Filter <obj> <gen> R`.
                let mut j = i;
                while j < dict.len() && dict[j].is_ascii_digit() {
                    j += 1;
                }
                let ws1 = j;
                while j < dict.len() && is_pdf_whitespace(dict[j]) {
                    j += 1;
                }
                let gen_start = j;
                while j < dict.len() && dict[j].is_ascii_digit() {
                    j += 1;
                }
                let ws2 = j;
                while j < dict.len() && is_pdf_whitespace(dict[j]) {
                    j += 1;
                }
                if ws1 < gen_start && ws2 < j && dict.get(j) == Some(&b'R') {
                    has_indirect_filter = true;
                }
                prev_was_filter_key = false;
                i += 1;
            },
            b if is_pdf_whitespace(b) => {
                i += 1;
            },
            _ => {
                prev_was_filter_key = false;
                i += 1;
            },
        }
    }

    if is_xref_or_objstm && has_indirect_filter {
        return Err(
            "PDF XRef/ObjStm stream uses an indirect Filter reference that cannot be validated safely"
                .to_string(),
        );
    }

    Ok(())
}

fn looks_like_zlib_header(data: &[u8]) -> bool {
    if data.len() < 2 {
        return false;
    }
    let cmf = data[0];
    let flg = data[1];
    (cmf & 0x0f) == 8 && (cmf >> 4) <= 7 && (((u16::from(cmf) << 8) | u16::from(flg)) % 31 == 0)
}

/// Read from `reader` using a fixed 16 KiB scratch buffer, returning an error
/// as soon as decompressed output exceeds `limit`. Only buffers bytes if the
/// output starts with a zlib header (to detect nested FlateDecode chains).
fn bounded_measure_stream<R: io::Read>(
    mut reader: R,
    limit: usize,
    capture_nested_zlib: bool,
) -> Result<(usize, Option<Vec<u8>>), ()> {
    let mut scratch = [0u8; 16 * 1024];
    let mut total = 0usize;
    let mut captured: Option<Vec<u8>> = None;
    let mut header_checked = false;

    loop {
        match reader.read(&mut scratch) {
            Ok(0) => break,
            Ok(n) => {
                total = total.saturating_add(n);
                if total > limit {
                    return Err(());
                }
                if capture_nested_zlib && !header_checked {
                    header_checked = true;
                    if looks_like_zlib_header(&scratch[..n]) {
                        let mut buf = Vec::with_capacity(n);
                        buf.extend_from_slice(&scratch[..n]);
                        captured = Some(buf);
                    }
                } else if let Some(ref mut buf) = captured {
                    buf.extend_from_slice(&scratch[..n]);
                }
            },
            Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
            Err(_) => break,
        }
    }

    Ok((total, captured))
}

/// Bounded ASCII85 decoder matching `lopdf::Stream::decode_ascii85` with a
/// hard output byte cap. Stops cleanly at `~>` or any byte outside `'!'..='u'`
/// (just like `lopdf`) so it never needs to guess stream boundaries.
fn decode_ascii85_bounded(input: &[u8], limit: usize) -> Result<Vec<u8>, ()> {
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
                return Ok(Vec::new());
            }
            if output.len().saturating_add(4) > limit {
                return Err(());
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
        let Some(mul) = buffer.checked_mul(85) else {
            return Ok(Vec::new());
        };
        let Some(next) = mul.checked_add(u32::from(ch - b'!')) else {
            return Ok(Vec::new());
        };
        buffer = next;
        count += 1;
        if count == 5 {
            if output.len().saturating_add(4) > limit {
                return Err(());
            }
            output.extend_from_slice(&buffer.to_be_bytes());
            buffer = 0;
            count = 0;
        }
    }

    if count > 0 {
        for _ in count..5 {
            let Some(mul) = buffer.checked_mul(85) else {
                return Ok(Vec::new());
            };
            let Some(next) = mul.checked_add(84) else {
                return Ok(Vec::new());
            };
            buffer = next;
        }
        let bytes = buffer.to_be_bytes();
        let tail = count.saturating_sub(1);
        if output.len().saturating_add(tail) > limit {
            return Err(());
        }
        output.extend_from_slice(&bytes[..tail]);
    }

    Ok(output)
}

/// Measure bounded FlateDecode decompression (including `lopdf`'s raw-deflate
/// fallback and up to `MAX_PDF_NESTED_FLATE_LAYERS` nested zlib layers).
fn check_flate_stream_bounded(
    payload: &[u8],
    stream_limit: usize,
    total_decompressed: &mut usize,
    total_limit: usize,
) -> Result<(), String> {
    if payload.is_empty() {
        return Ok(());
    }

    let mut owned_layer: Option<Vec<u8>> = None;
    for layer in 0..MAX_PDF_NESTED_FLATE_LAYERS {
        let current = owned_layer.as_deref().unwrap_or(payload);
        let capture_nested = layer + 1 < MAX_PDF_NESTED_FLATE_LAYERS;

        let (mut decoded_len, mut nested) =
            bounded_measure_stream(ZlibDecoder::new(current), stream_limit, capture_nested)
                .map_err(|()| {
                    format!("PDF stream exceeds maximum decompressed size ({stream_limit} bytes)")
                })?;

        // Mirror `lopdf::Stream::decompress_zlib`: when zlib fails with empty
        // output (e.g. bad checksum), lopdf retries raw deflate at `&input[2..]`.
        if decoded_len == 0 && current.len() > 2 {
            let (raw_len, raw_nested) = bounded_measure_stream(
                DeflateDecoder::new(&current[2..]),
                stream_limit,
                capture_nested,
            )
            .map_err(|()| {
                format!("PDF stream exceeds maximum decompressed size ({stream_limit} bytes)")
            })?;
            decoded_len = raw_len;
            nested = raw_nested;
        }

        if decoded_len == 0 {
            break;
        }

        *total_decompressed = total_decompressed.saturating_add(decoded_len);
        if *total_decompressed > total_limit {
            return Err(format!(
                "PDF total decompressed stream size exceeds maximum ({total_limit} bytes)"
            ));
        }

        if let Some(next_bytes) = nested {
            if layer + 1 == MAX_PDF_NESTED_FLATE_LAYERS {
                return Err("PDF stream exceeds maximum nested compression depth".to_string());
            }
            owned_layer = Some(next_bytes);
        } else {
            break;
        }
    }

    Ok(())
}

/// Pre-parse guard: scan raw PDF streams BEFORE `lopdf::Document::load_mem`
/// can decompress `/XRef` or `/ObjStm` streams into unbounded memory.
///
/// Matches `lopdf::parser::stream` (`stream`, `space0`, `eol` including lone
/// `\r`) and passes the full remaining buffer `&bytes[data_start..]` to
/// self-delimiting zlib/deflate and ASCII85 decoders — never truncating at a
/// literal `endstream` token that could be forged inside a deflate stored
/// block.
pub(crate) fn validate_raw_pdf_streams(bytes: &[u8]) -> Result<(), String> {
    let mut total_decompressed = 0usize;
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

        stream_count += 1;
        if stream_count > MAX_PDF_STREAMS {
            return Err(format!(
                "PDF exceeds maximum stream count ({MAX_PDF_STREAMS})"
            ));
        }

        validate_preceding_stream_dictionary(bytes, pos)?;

        // Measure against the full remaining tail (not bounded by a literal
        // `endstream` search) because zlib/deflate is self-delimiting and
        // `lopdf` resolves stream extent from `/Length`, not `endstream`.
        let tail = &bytes[data_start..];
        check_flate_stream_bounded(
            tail,
            MAX_PDF_DECOMPRESSED_STREAM_BYTES,
            &mut total_decompressed,
            MAX_PDF_TOTAL_DECOMPRESSED_BYTES,
        )?;

        // Mirror `lopdf::Stream::decode_ascii85` unconditionally (no prefix
        // heuristic) to catch `/Filter [/ASCII85Decode /FlateDecode]` bombs.
        let ascii85_decoded =
            decode_ascii85_bounded(tail, MAX_PDF_DECOMPRESSED_STREAM_BYTES).map_err(|()| {
                format!(
                    "PDF ASCII85 stream exceeds maximum decoded size ({MAX_PDF_DECOMPRESSED_STREAM_BYTES} bytes)"
                )
            })?;
        if !ascii85_decoded.is_empty() {
            check_flate_stream_bounded(
                &ascii85_decoded,
                MAX_PDF_DECOMPRESSED_STREAM_BYTES,
                &mut total_decompressed,
                MAX_PDF_TOTAL_DECOMPRESSED_BYTES,
            )?;
        }

        cursor = data_start;
    }

    Ok(())
}

/// Validate a single parsed `lopdf::Stream` object against filter and
/// decompressed-size limits.
fn validate_parsed_stream(
    stream: &pdf_extract::Stream,
    total_decompressed: &mut usize,
) -> Result<(), String> {
    let Ok(filters) = stream.filters() else {
        return Ok(());
    };

    let mut decompressing_filters = 0usize;
    for &filter in &filters {
        if filter == b"LZWDecode" {
            return Err("PDF uses unsupported LZWDecode compression".to_string());
        }
        if filter == b"FlateDecode" {
            decompressing_filters += 1;
        }
    }
    if filters.len() > 2 || decompressing_filters > 1 {
        return Err("PDF stream uses unsupported chained compression filters".to_string());
    }

    if decompressing_filters == 1 {
        let flate_input = if filters.first().copied() == Some(b"ASCII85Decode") {
            decode_ascii85_bounded(&stream.content, MAX_PDF_DECOMPRESSED_STREAM_BYTES).map_err(
                |()| {
                    format!(
                        "PDF ASCII85 stream exceeds maximum decoded size ({MAX_PDF_DECOMPRESSED_STREAM_BYTES} bytes)"
                    )
                },
            )?
        } else {
            Vec::new()
        };
        let slice = if filters.first().copied() == Some(b"ASCII85Decode") {
            flate_input.as_slice()
        } else {
            stream.content.as_slice()
        };
        check_flate_stream_bounded(
            slice,
            MAX_PDF_DECOMPRESSED_STREAM_BYTES,
            total_decompressed,
            MAX_PDF_TOTAL_DECOMPRESSED_BYTES,
        )?;
    }

    Ok(())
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
    let mut total_decompressed = 0usize;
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

        validate_parsed_stream(stream, &mut total_decompressed)?;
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
