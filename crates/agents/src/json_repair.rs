//! Best-effort JSON repair for malformed model output.
//!
//! Small models sometimes produce JSON with trailing commas, unbalanced braces,
//! or `//` comments. This module tries to salvage the value without pulling in
//! a heavy dependency.

pub use moonkit_llm::repair_json;

#[allow(clippy::unwrap_used)]
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn valid_json_passes_through() {
        let input = r#"{"tool": "exec", "arguments": {"command": "ls"}}"#;
        let v = repair_json(input).unwrap();
        assert_eq!(v["tool"], "exec");
    }

    #[test]
    fn trailing_comma_object() {
        let input = r#"{"tool": "exec", "arguments": {"command": "ls",}}"#;
        let v = repair_json(input).unwrap();
        assert_eq!(v["tool"], "exec");
    }

    #[test]
    fn trailing_comma_array() {
        let input = r#"{"items": [1, 2, 3,]}"#;
        let v = repair_json(input).unwrap();
        assert_eq!(v["items"].as_array().unwrap().len(), 3);
    }

    #[test]
    fn line_comments_stripped() {
        let input = r#"{
            "tool": "exec", // this is the tool name
            "arguments": {"command": "pwd"}
        }"#;
        let v = repair_json(input).unwrap();
        assert_eq!(v["tool"], "exec");
    }

    #[test]
    fn unbalanced_braces() {
        let input = r#"{"tool": "exec", "arguments": {"command": "ls"}"#;
        let v = repair_json(input).unwrap();
        assert_eq!(v["tool"], "exec");
    }

    #[test]
    fn unbalanced_brackets() {
        // Missing `]` — we append it to balance.
        let input = r#"{"items": [1, 2, 3"#;
        let v = repair_json(input).unwrap();
        assert_eq!(v["items"].as_array().unwrap().len(), 3);
    }

    #[test]
    fn combined_issues() {
        let input = r#"{"tool": "calc", "arguments": {"expression": "2+2",} // compute"#;
        let v = repair_json(input).unwrap();
        assert_eq!(v["tool"], "calc");
    }

    #[test]
    fn irreparable_returns_none() {
        assert!(repair_json("not json at all").is_none());
        assert!(repair_json("").is_none());
    }

    #[test]
    fn comment_inside_string_preserved() {
        let input = r#"{"url": "http://example.com/path // not a comment"}"#;
        let v = repair_json(input).unwrap();
        assert_eq!(
            v["url"].as_str().unwrap(),
            "http://example.com/path // not a comment"
        );
    }

    #[test]
    fn comma_inside_string_preserved() {
        let input = r#"{"msg": "hello, world"}"#;
        let v = repair_json(input).unwrap();
        assert_eq!(v["msg"].as_str().unwrap(), "hello, world");
    }
}
