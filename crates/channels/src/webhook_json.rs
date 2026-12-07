//! Bounded streaming top-level JSON string field extractor for webhook
//! deduplication.
//!
//! Webhook verifiers only need a single top-level string identifier (`id`,
//! `event_id`, `trigger_id`) for idempotency tracking before downstream route
//! handlers parse the full payload. Scanning for that field directly avoids
//! allocating an untyped JSON tree for untrusted webhook bodies while enforcing
//! strict body size, value length, and nesting depth bounds.

const MAX_JSON_DEPTH: usize = 64;

/// Compute a deterministic SHA-256 fallback deduplication key for oversized
/// webhook bodies that exceed the JSON field scan size cap, ensuring large
/// deliveries are still deduplicated rather than bypassing the dedup gate.
#[must_use]
pub fn webhook_body_digest_key(body: &[u8]) -> String {
    use sha2::{Digest, Sha256};

    let digest = Sha256::digest(body);
    let mut out = String::with_capacity(7 + digest.len() * 2);
    out.push_str("sha256:");
    const HEX: &[u8; 16] = b"0123456789abcdef";
    for byte in digest {
        out.push(HEX[(byte >> 4) as usize] as char);
        out.push(HEX[(byte & 0x0f) as usize] as char);
    }
    out
}

enum ParsedString {
    Ok(String),
    TooLong,
    Invalid,
}

struct JsonScanner<'a> {
    src: &'a str,
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> JsonScanner<'a> {
    fn new(src: &'a str) -> Self {
        Self {
            src,
            bytes: src.as_bytes(),
            pos: 0,
        }
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    fn skip_ws(&mut self) {
        while let Some(b) = self.peek() {
            if matches!(b, b' ' | b'\t' | b'\n' | b'\r') {
                self.pos += 1;
            } else {
                break;
            }
        }
    }

    fn parse_hex4(&mut self) -> Option<u16> {
        let slice = self.src.get(self.pos..self.pos + 4)?;
        if !slice.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        self.pos += 4;
        u16::from_str_radix(slice, 16).ok()
    }

    fn parse_unicode_escape(&mut self) -> Option<char> {
        let first = self.parse_hex4()?;
        if (0xD800..=0xDBFF).contains(&first) {
            if self.bytes.get(self.pos..self.pos + 2) != Some(b"\\u") {
                return None;
            }
            self.pos += 2;
            let second = self.parse_hex4()?;
            if !(0xDC00..=0xDFFF).contains(&second) {
                return None;
            }
            let code_point =
                0x10000 + ((u32::from(first) - 0xD800) << 10) + (u32::from(second) - 0xDC00);
            char::from_u32(code_point)
        } else if (0xDC00..=0xDFFF).contains(&first) {
            None
        } else {
            char::from_u32(u32::from(first))
        }
    }

    fn parse_escape(&mut self) -> Option<char> {
        let escaped = self.peek()?;
        self.pos += 1;
        match escaped {
            b'"' => Some('"'),
            b'\\' => Some('\\'),
            b'/' => Some('/'),
            b'b' => Some('\u{0008}'),
            b'f' => Some('\u{000C}'),
            b'n' => Some('\n'),
            b'r' => Some('\r'),
            b't' => Some('\t'),
            b'u' => self.parse_unicode_escape(),
            _ => None,
        }
    }

    fn parse_string(&mut self, max_len: usize) -> ParsedString {
        if self.peek() != Some(b'"') {
            return ParsedString::Invalid;
        }
        self.pos += 1;
        let mut out = String::new();
        let mut too_long = false;

        while let Some(b) = self.peek() {
            match b {
                b'"' => {
                    self.pos += 1;
                    return if too_long {
                        ParsedString::TooLong
                    } else {
                        ParsedString::Ok(out)
                    };
                },
                b'\\' => {
                    self.pos += 1;
                    let Some(ch) = self.parse_escape() else {
                        return ParsedString::Invalid;
                    };
                    if !too_long {
                        if out.len() + ch.len_utf8() > max_len {
                            too_long = true;
                        } else {
                            out.push(ch);
                        }
                    }
                },
                0x00..=0x1F => return ParsedString::Invalid,
                _ => {
                    let Some(ch) = self.src.get(self.pos..).and_then(|s| s.chars().next()) else {
                        return ParsedString::Invalid;
                    };
                    self.pos += ch.len_utf8();
                    if !too_long {
                        if out.len() + ch.len_utf8() > max_len {
                            too_long = true;
                        } else {
                            out.push(ch);
                        }
                    }
                },
            }
        }

        ParsedString::Invalid
    }

    fn skip_string(&mut self) -> bool {
        if self.peek() != Some(b'"') {
            return false;
        }
        self.pos += 1;
        while let Some(b) = self.peek() {
            match b {
                b'"' => {
                    self.pos += 1;
                    return true;
                },
                b'\\' => {
                    self.pos += 1;
                    if self.parse_escape().is_none() {
                        return false;
                    }
                },
                0x00..=0x1F => return false,
                _ => {
                    let Some(ch) = self.src.get(self.pos..).and_then(|s| s.chars().next()) else {
                        return false;
                    };
                    self.pos += ch.len_utf8();
                },
            }
        }
        false
    }

    fn skip_literal(&mut self, lit: &[u8]) -> bool {
        if self.bytes.get(self.pos..self.pos + lit.len()) == Some(lit) {
            self.pos += lit.len();
            true
        } else {
            false
        }
    }

    fn skip_number(&mut self) -> bool {
        if self.peek() == Some(b'-') {
            self.pos += 1;
        }
        match self.peek() {
            Some(b'0') => self.pos += 1,
            Some(b'1'..=b'9') => {
                self.pos += 1;
                while matches!(self.peek(), Some(b'0'..=b'9')) {
                    self.pos += 1;
                }
            },
            _ => return false,
        }
        if self.peek() == Some(b'.') {
            self.pos += 1;
            if !matches!(self.peek(), Some(b'0'..=b'9')) {
                return false;
            }
            while matches!(self.peek(), Some(b'0'..=b'9')) {
                self.pos += 1;
            }
        }
        if matches!(self.peek(), Some(b'e' | b'E')) {
            self.pos += 1;
            if matches!(self.peek(), Some(b'+' | b'-')) {
                self.pos += 1;
            }
            if !matches!(self.peek(), Some(b'0'..=b'9')) {
                return false;
            }
            while matches!(self.peek(), Some(b'0'..=b'9')) {
                self.pos += 1;
            }
        }
        true
    }

    fn skip_object(&mut self, depth: usize) -> bool {
        if depth > MAX_JSON_DEPTH || self.peek() != Some(b'{') {
            return false;
        }
        self.pos += 1;
        self.skip_ws();
        if self.peek() == Some(b'}') {
            self.pos += 1;
            return true;
        }
        loop {
            self.skip_ws();
            if !self.skip_string() {
                return false;
            }
            self.skip_ws();
            if self.peek() != Some(b':') {
                return false;
            }
            self.pos += 1;
            if !self.skip_value(depth + 1) {
                return false;
            }
            self.skip_ws();
            match self.peek() {
                Some(b',') => self.pos += 1,
                Some(b'}') => {
                    self.pos += 1;
                    return true;
                },
                _ => return false,
            }
        }
    }

    fn skip_array(&mut self, depth: usize) -> bool {
        if depth > MAX_JSON_DEPTH || self.peek() != Some(b'[') {
            return false;
        }
        self.pos += 1;
        self.skip_ws();
        if self.peek() == Some(b']') {
            self.pos += 1;
            return true;
        }
        loop {
            if !self.skip_value(depth + 1) {
                return false;
            }
            self.skip_ws();
            match self.peek() {
                Some(b',') => self.pos += 1,
                Some(b']') => {
                    self.pos += 1;
                    return true;
                },
                _ => return false,
            }
        }
    }

    fn skip_value(&mut self, depth: usize) -> bool {
        self.skip_ws();
        match self.peek() {
            Some(b'"') => self.skip_string(),
            Some(b'{') => self.skip_object(depth),
            Some(b'[') => self.skip_array(depth),
            Some(b't') => self.skip_literal(b"true"),
            Some(b'f') => self.skip_literal(b"false"),
            Some(b'n') => self.skip_literal(b"null"),
            Some(b'-' | b'0'..=b'9') => self.skip_number(),
            _ => false,
        }
    }
}

/// Extract a top-level JSON string field (`target_key`) from `body` without
/// building a full JSON DOM tree.
///
/// Returns `None` if `body` exceeds `max_body_bytes`, is not valid UTF-8/JSON,
/// does not have a JSON object root, omits `target_key`, or if the field's
/// value is not a string or exceeds `max_value_len` bytes.
#[must_use]
pub fn extract_top_level_json_string_field(
    body: &[u8],
    target_key: &str,
    max_body_bytes: usize,
    max_value_len: usize,
) -> Option<String> {
    if body.len() > max_body_bytes {
        return None;
    }
    let text = std::str::from_utf8(body).ok()?;
    let mut scanner = JsonScanner::new(text);
    scanner.skip_ws();
    if scanner.peek() != Some(b'{') {
        return None;
    }
    scanner.pos += 1;
    scanner.skip_ws();
    if scanner.peek() == Some(b'}') {
        return None;
    }

    loop {
        scanner.skip_ws();
        let key_matches = match scanner.parse_string(target_key.len()) {
            ParsedString::Ok(key) => key == target_key,
            ParsedString::TooLong => false,
            ParsedString::Invalid => return None,
        };
        scanner.skip_ws();
        if scanner.peek() != Some(b':') {
            return None;
        }
        scanner.pos += 1;
        scanner.skip_ws();

        if key_matches {
            let value = match scanner.parse_string(max_value_len) {
                ParsedString::Ok(value) => value,
                ParsedString::TooLong | ParsedString::Invalid => return None,
            };
            scanner.skip_ws();
            return matches!(scanner.peek(), Some(b',' | b'}')).then_some(value);
        }

        if !scanner.skip_value(1) {
            return None;
        }
        scanner.skip_ws();
        match scanner.peek() {
            Some(b',') => scanner.pos += 1,
            Some(b'}') => return None,
            _ => return None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_top_level_string_ignoring_nested_keys() {
        let body = br#"{
            "nested": {"event_id": "nested-wrong", "arr": [1, -2.5e+3, true, false, null, {"event_id": "deep"}]},
            "escaped": "quote \" } [ ] \\",
            "event_id": "Ev123"
        }"#;
        assert_eq!(
            extract_top_level_json_string_field(body, "event_id", 4096, 256).as_deref(),
            Some("Ev123")
        );
    }

    #[test]
    fn decodes_escapes_and_surrogate_pairs() {
        let body = br#"{"id": "a\u002Db-\uD83D\uDE00-\"ok\""}"#;
        assert_eq!(
            extract_top_level_json_string_field(body, "id", 4096, 256).as_deref(),
            Some("a-b-\u{1F600}-\"ok\"")
        );
    }

    #[test]
    fn skips_oversized_unrelated_values_and_enforces_target_bounds() {
        let huge_other = "x".repeat(512);
        let body = format!(r#"{{"other": "{huge_other}", "id": "ok-1"}}"#);
        assert_eq!(
            extract_top_level_json_string_field(body.as_bytes(), "id", 4096, 64).as_deref(),
            Some("ok-1")
        );

        let long_id = "e".repeat(65);
        let over = format!(r#"{{"id": "{long_id}"}}"#);
        assert!(extract_top_level_json_string_field(over.as_bytes(), "id", 4096, 64).is_none());
        assert!(extract_top_level_json_string_field(body.as_bytes(), "id", 10, 64).is_none());
    }

    #[test]
    fn rejects_non_string_invalid_json_and_excessive_depth() {
        assert!(extract_top_level_json_string_field(br#"{"id": 123}"#, "id", 4096, 256).is_none());
        assert!(extract_top_level_json_string_field(br#"{"id": null}"#, "id", 4096, 256).is_none());
        assert!(extract_top_level_json_string_field(br#"["id"]"#, "id", 4096, 256).is_none());
        assert!(extract_top_level_json_string_field(b"not-json", "id", 4096, 256).is_none());

        let deep = format!(
            "{{\"a\":{}1{},\"id\":\"after\"}}",
            "[".repeat(MAX_JSON_DEPTH + 5),
            "]".repeat(MAX_JSON_DEPTH + 5)
        );
        assert!(extract_top_level_json_string_field(deep.as_bytes(), "id", 4096, 256).is_none());
    }

    #[test]
    fn webhook_body_digest_key_is_deterministic_and_distinct() {
        let a1 = webhook_body_digest_key(b"payload-a");
        let a2 = webhook_body_digest_key(b"payload-a");
        let b = webhook_body_digest_key(b"payload-b");
        assert!(a1.starts_with("sha256:"));
        assert_eq!(a1.len(), 7 + 64);
        assert_eq!(a1, a2);
        assert_ne!(a1, b);
    }
}
