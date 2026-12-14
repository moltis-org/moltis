//! A display projection only. The transcript always keeps the original Markdown.
mod bridge;
mod cards;
pub use cards::Cards;
use {
    reqwest::Url,
    serde::Serialize,
    sha2::{Digest, Sha256},
    sheprd_chat_protocol::{
        action_button::{MAX_BUTTONS, button_line},
        component,
        directive::{self, Directive, Interaction},
        next_step,
    },
    time::OffsetDateTime,
};

#[derive(Debug, Clone, Serialize)]
pub struct Reply {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub actions: Option<Box<ReplyActions>>,
    author: String,
    body: String,
    parts: Vec<Part>,
    suggestions: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum Part {
    Component {
        id: String,
        source: String,
    },
    Markdown {
        text: String,
    },
    Buttons {
        items: Vec<Button>,
    },
    Card {
        style: String,
        title: String,
        text: String,
        choices: Vec<String>,
        percent: Option<u8>,
    },
}

#[derive(Debug, Clone, Serialize)]
struct Button {
    label: String,
    url: String,
    expires: Option<i64>,
    expired: bool,
}

pub fn web_link(url: &str) -> bool {
    !url.chars()
        .any(|c| c.is_control() || c.is_whitespace() || c == '\\')
        && (url.starts_with("https://") || url.starts_with("http://"))
        && Url::parse(url)
            .is_ok_and(|u| u.has_host() && u.username().is_empty() && u.password().is_none())
}

fn button(line: &str) -> Option<Button> {
    let line = if line.starts_with(":::button[") {
        &line[1..]
    } else {
        line
    };
    let action = button_line(line)?;
    if !web_link(action.url) {
        return None;
    }
    let now = u64::try_from(OffsetDateTime::now_utc().unix_timestamp()).ok()?;
    Some(Button {
        label: action.label.into(),
        url: action.url.into(),
        expires: action.expires.and_then(|n| i64::try_from(n).ok()),
        expired: action.expired(now),
    })
}

fn unindent(line: &str) -> Option<&str> {
    let trimmed = line.trim_start_matches(' ');
    (line.len() - trimmed.len() < 4 && !trimmed.starts_with('\t')).then(|| trimmed.trim_end())
}

// The opening fence determines both the delimiter and the minimum closing length.
// Never interpret examples inside a longer fence, including an unfinished one.
fn fence(line: &str) -> Option<&str> {
    let mark = line.chars().next()?;
    if !matches!(mark, '`' | '~') {
        return None;
    }
    let count = line.len() - line.trim_start_matches(mark).len();
    (count >= 3).then(|| &line[..count])
}

fn card(style: &str, title: &str, lines: &[&str]) -> Part {
    let mut choices = Vec::new();
    let mut percent = None;
    let mut body = Vec::new();
    for &line in lines {
        if matches!(style, "modal" | "urgent")
            && let Some(options) = line.strip_prefix("choices:")
        {
            choices = options
                .split('|')
                .map(str::trim)
                .filter(|s| !s.is_empty() && s.chars().count() <= 80)
                .take(6)
                .map(str::to_owned)
                .collect();
        } else if style == "progress"
            && let Some(value) = line.strip_prefix("percent:")
            && let Ok(n @ 0..=100) = value.trim().parse()
        {
            percent = Some(n);
        } else if style == "progress" && line.starts_with("step:") {
            body.push(line[5..].trim());
        } else {
            body.push(line);
        }
    }
    Part::Card {
        style: style.into(),
        title: title.into(),
        text: body.join("\n"),
        choices,
        percent,
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct ReplyActions {
    pub id: String,
    pub session: String,
    pub generation: u64,
    pub epoch: u64,
    pub feedback: bool,
    pub voice: bool,
    pub player_error: Option<&'static str>,
    pub working: bool,
    pub target: ReplyTarget,
}

/// Server identifiers for a finalized answer. Display row numbers are never storage offsets.
#[derive(Debug, Clone, Default, PartialEq, Serialize, serde::Deserialize)]
pub struct ReplyTarget {
    pub run_id: Option<String>,
    pub index: Option<usize>,
    pub audio: Option<String>,
}

impl Reply {
    pub fn new(
        session: &str,
        item: u64,
        author: &str,
        body: &str,
        complete: bool,
        latest: bool,
    ) -> Self {
        let mut reply = Self {
            actions: None,
            author: author.into(),
            body: body.into(),
            parts: Vec::new(),
            suggestions: Vec::new(),
        };
        if !complete
            || body.len() > 128 * 1024
            || !(body.contains("::") || body.contains(component::FENCE))
        {
            return reply;
        }
        let lines: Vec<_> = body.lines().collect();
        let mut start = 0;
        let mut i = 0;
        let mut buttons = 0;
        let mut suggestions = Vec::new();
        while i < lines.len() && reply.parts.len() < 48 {
            let at = i;
            i += 1;
            let Some(line) = unindent(lines[at]) else {
                continue;
            };
            if let Some(mark) = fence(line) {
                let first = i;
                while i < lines.len() {
                    let close = unindent(lines[i])
                        .is_some_and(|s| s.starts_with(mark) && fence(s) == Some(s));
                    i += 1;
                    if close {
                        if line[mark.len()..].trim() == component::FENCE && i > first + 1 {
                            let source = lines[first..i - 1].join("\n");
                            if source.len() <= component::MAX_SOURCE {
                                reply.prose(&lines[start..at]);
                                let mut hash = Sha256::new();
                                hash.update(session);
                                hash.update(item.to_le_bytes());
                                hash.update(at.to_le_bytes());
                                hash.update(&source);
                                let id = format!("{:x}", hash.finalize());
                                reply.parts.push(Part::Component { id, source });
                                start = i;
                            }
                        }
                        break;
                    }
                }
                continue;
            }
            if let Some(action) = button(line).filter(|_| buttons < MAX_BUTTONS) {
                reply.prose(&lines[start..at]);
                buttons += 1;
                if let Some(Part::Buttons { items }) = reply.parts.last_mut() {
                    items.push(action);
                } else {
                    reply.parts.push(Part::Buttons {
                        items: vec![action],
                    });
                }
            } else if let Some(next) = next_step::next_line(line) {
                if latest && !next.starts_with("shortcut:") && !next.starts_with('/') {
                    suggestions.push(next);
                }
                reply.prose(&lines[start..at]);
            } else if let Some(directive) = directive::line(line) {
                let block = match directive {
                    Directive::Bubble(opening) => {
                        let mut body = vec![opening.text];
                        if !opening.closed {
                            let mut closed = false;
                            while i < lines.len() {
                                let line = lines[i];
                                i += 1;
                                if let Some(end) = directive::bubble_end(line) {
                                    body.push(end);
                                    closed = true;
                                    break;
                                }
                                body.push(line);
                            }
                            if !closed {
                                break;
                            }
                        }
                        card(opening.effect.name(), "", &body)
                    },
                    Directive::Interaction {
                        kind:
                            kind @ (Interaction::Progress
                            | Interaction::Modal
                            | Interaction::Urgent
                            | Interaction::Runbook
                            | Interaction::Diff
                            | Interaction::Spotlight),
                        title,
                    } => {
                        let Some(end) = lines[i..].iter().position(|line| directive::closes(line))
                        else {
                            break;
                        };
                        let part = card(kind.name(), title, &lines[i..i + end]);
                        i += end + 1;
                        part
                    },
                    _ => continue,
                };
                reply.prose(&lines[start..at]);
                reply.parts.push(block);
            } else {
                continue;
            }
            start = i;
        }
        reply.suggestions = next_step::collect(suggestions);
        if start > 0 {
            reply.prose(&lines[start..]);
        }
        reply
    }

    fn prose(&mut self, lines: &[&str]) {
        if lines.iter().any(|line| !line.trim().is_empty()) {
            self.parts.push(Part::Markdown {
                text: lines.join("\n"),
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::rich_reply::{Part, Reply, button, web_link};

    fn project(s: &str) -> Reply {
        Reply::new("main", 1, "Moltis", s, true, true)
    }

    #[test]
    fn rich_reply_groups_actions_and_limits_suggestions() {
        let body = "Start\n:::button[Open](https://example.org)\n\n::button[Docs](https://docs.moltis.org)\nEnd\n::next One\n::next Two\n::next Three\n::next Four";
        let reply = project(body);
        assert!(
            matches!(reply.parts.as_slice(),[Part::Markdown {..},Part::Buttons {items},Part::Markdown{..}] if items.len()==2)
        );
        assert_eq!(reply.suggestions, ["One", "Two", "Three"]);
        assert_eq!(reply.body, body);
        let older = Reply::new("main", 1, "Moltis", body, true, false);
        assert!(older.suggestions.is_empty());
        let partial = Reply::new("main", 1, "Moltis", body, false, true);
        assert!(partial.parts.is_empty() && partial.suggestions.is_empty());
    }

    #[test]
    fn rich_reply_preserves_incomplete_fences_and_code_examples() {
        for input in [
            "````md\n```sheprd-luau\n::button[Example](https://example.org)\n```\n::next example\n````",
            "~~~text\n::next example\n~~~",
            "```sheprd-luau\nreturn 'unfinished'\n::next hidden",
            "    ::button[Example](https://example.org)",
            ":::modal Unfinished\nchoices: One | Two",
            ":::secret Not a supported prompt\ndest: env-file:.env\n:::",
        ] {
            let r = project(input);
            assert!(r.parts.is_empty() && r.suggestions.is_empty(), "{input}");
            assert_eq!(r.body, input);
        }
        let large = format!("```sheprd-luau\n{}\n```", "a".repeat(32769));
        assert!(project(&large).parts.is_empty());
    }

    #[test]
    fn rich_reply_buttons_check_destinations_and_deadlines() {
        for url in [
            "file:///tmp/file",
            "javascript:alert(1)",
            "https://name@example.org",
            "https://a b",
            "http://",
            "https://example.org\n",
            "https://bad\\path",
        ] {
            assert!(!web_link(url));
        }
        assert!(
            button("::button[Old](https://example.org){expires=2000-01-01T00:00:00Z}")
                .is_some_and(|b| b.expired)
        );
        assert!(button("::button[Invalid](https://example.org){expires=unknown}").is_none());
    }

    #[test]
    fn rich_reply_cards_and_choices_keep_order() {
        let reply = project(
            ":::progress Release\npercent: 42\nstep: Building\n:::\n:::modal Where?\nchoices: Here | There\n:::",
        );
        assert!(matches!(reply.parts.as_slice(),[
            Part::Card{percent:Some(42), text,..},
            Part::Card{choices,..}
        ] if text=="Building" && choices==&["Here","There"]));
    }
}
