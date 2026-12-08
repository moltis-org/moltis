//! Pre-extraction page structural safety and bounded text writer for PDFs.
//!
//! Guards `pdf_extract::output_doc_page` against:
//! - Cyclic or overly deep `/Parent` inheritance chains (`pdf_extract::get_inherited`).
//! - Repeated `/Contents` stream amplification (`lopdf::Document::get_page_content`).
//! - Large operator-count allocation spikes in `Content::decode` (enforced via
//!   a zero-allocation lexical operator pre-scan and 2 MiB expanded-content cap
//!   BEFORE `Content::decode` allocates `Vec<Operation>`).
//! - Direct/mutual Form XObject `Do` cycles, excessive nesting depth, and
//!   exponential DAG fan-out even when zero text is emitted.
//! - Text amplification and slow extraction via [`BoundedTextWriter`].

use {
    super::pdf_guard::{
        is_image_xobject_stream, is_pdf_delimiter_or_whitespace, is_pdf_whitespace,
        skip_hex_string, skip_literal_string,
    },
    std::{collections::HashSet, io, time::Instant},
};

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

/// Maximum cumulative decoded content-stream bytes across a page and all
/// expanded Form XObjects. Bounded tightly (2 MiB, matching the per-page text
/// cap) before `Content::decode` ever allocates `Vec<Operation>`.
pub(crate) const MAX_PDF_PAGE_EXPANDED_CONTENT_BYTES: usize = 2 * 1024 * 1024;

/// Maximum cumulative PDF content-stream operations permitted across a page
/// and all expanded Form XObjects (checked via a zero-allocation pre-scan
/// BEFORE calling `Content::decode`).
pub(crate) const MAX_PDF_CONTENT_OPS: usize = 200_000;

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

/// Zero-allocation single-pass lexical pre-scan counting PDF content-stream
/// operators BEFORE `pdf_extract::content::Content::decode` allocates
/// `Vec<Operation>`.
///
/// Aborts immediately once `ops > max_ops` or `deadline` expires, preventing
/// millions of tiny operators (e.g. `0 0 m` or `q Q`) from causing a transient
/// multi-hundred-MB allocation spike inside `Content::decode`.
fn count_content_stream_ops_bounded(
    buf: &[u8],
    max_ops: usize,
    deadline: Instant,
) -> Result<usize, String> {
    let mut i = 0usize;
    let mut ops = 0usize;
    let mut steps = 0usize;

    while i < buf.len() {
        steps += 1;
        if (steps & 0xfff) == 0 && Instant::now() >= deadline {
            return Err("PDF text extraction timed out".to_string());
        }

        let b = buf[i];
        if is_pdf_whitespace(b) {
            i += 1;
            continue;
        }
        match b {
            b'%' => {
                while i < buf.len() && !matches!(buf[i], b'\n' | b'\r') {
                    i += 1;
                }
            },
            b'(' => {
                let Some(next) = skip_literal_string(buf, i) else {
                    break;
                };
                i = next;
            },
            b'<' if buf.get(i + 1) == Some(&b'<') => {
                i += 2;
            },
            b'<' => {
                let Some(next) = skip_hex_string(buf, i) else {
                    break;
                };
                i = next;
            },
            b'>' if buf.get(i + 1) == Some(&b'>') => {
                i += 2;
            },
            b'>' | b'[' | b']' | b'{' | b'}' | b')' => {
                i += 1;
            },
            b'/' => {
                i += 1;
                while i < buf.len() && !is_pdf_delimiter_or_whitespace(buf[i]) {
                    i += 1;
                }
            },
            _ => {
                let start = i;
                while i < buf.len() && !is_pdf_delimiter_or_whitespace(buf[i]) {
                    i += 1;
                }
                let token = &buf[start..i];
                let is_numeric_or_keyword_operand =
                    matches!(token[0], b'0'..=b'9' | b'+' | b'-' | b'.')
                        || matches!(token, b"true" | b"false" | b"null");
                if !is_numeric_or_keyword_operand {
                    ops += 1;
                    if ops > max_ops {
                        return Err(format!(
                            "PDF page content exceeds maximum operation count ({MAX_PDF_CONTENT_OPS})"
                        ));
                    }
                }
            },
        }
    }

    Ok(ops)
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

    // Zero-allocation pre-scan BEFORE calling `Content::decode` so streams
    // packed with tiny operators fail closed without allocating `Vec<Operation>`.
    let remaining_ops = MAX_PDF_CONTENT_OPS.saturating_sub(budget.content_ops);
    let _prescan_ops =
        count_content_stream_ops_bounded(content_bytes, remaining_ops, budget.deadline)?;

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
/// Neutralizes unbounded recursion, allocation spikes, and hang vectors in
/// `pdf_extract` before `output_doc_page` runs.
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
