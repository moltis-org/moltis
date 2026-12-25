use serde::{Deserialize, Serialize};

/// Check if a peer is allowed to interact with the bot.
///
/// An empty allowlist means everyone is allowed (open policy).
/// Entries are matched case-insensitively against the peer ID.
/// Supports exact match and glob-style `*` wildcards.
pub fn is_allowed(peer_id: &str, allowlist: &[String]) -> bool {
    if allowlist.is_empty() {
        return true;
    }
    let peer_lower = peer_id.to_lowercase();
    allowlist.iter().any(|pattern| {
        let pat = pattern.to_lowercase();
        if pat.contains('*') {
            glob_match_lower(&pat, &peer_lower)
        } else {
            pat == peer_lower
        }
    })
}

/// Whether a message sender matches an allowlist, by identifier text.
///
/// Sits on top of [`is_allowed`] and additionally tries the user part of an
/// `@`-qualified id, because some channels report a fully qualified address
/// where the allowlist holds the bare user (WhatsApp JIDs are e.g.
/// `15551234567@s.whatsapp.net` against an allowlist of plain phone numbers).
///
/// This is the textual fallback. A channel whose identifiers have more than one
/// valid spelling should override
/// [`ChannelConfigView::sender_on_allowlist`](crate::config_view::ChannelConfigView::sender_on_allowlist)
/// and compare parsed identities instead.
pub fn sender_matches_allowlist(sender_id: &str, allowlist: &[String]) -> bool {
    is_allowed(sender_id, allowlist)
        || sender_id
            .split_once('@')
            .is_some_and(|(user, _)| is_allowed(user, allowlist))
}

/// Simple glob matching supporting `*` as a wildcard for any sequence of chars.
///
/// Both arguments must already be lowercased by the caller.
fn glob_match_lower(pattern: &str, text: &str) -> bool {
    let parts: Vec<&str> = pattern.split('*').collect();
    if parts.len() == 1 {
        return pattern == text;
    }

    let mut pos = 0;
    for (i, part) in parts.iter().enumerate() {
        if part.is_empty() {
            continue;
        }
        match text[pos..].find(part) {
            Some(idx) => {
                // First segment must match at start
                if i == 0 && idx != 0 {
                    return false;
                }
                pos += idx + part.len();
            },
            None => return false,
        }
    }
    // Last segment must match at end (unless pattern ends with *)
    if !parts.last().unwrap_or(&"").is_empty() {
        pos == text.len()
    } else {
        true
    }
}

/// Mention activation mode for group chats.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum MentionMode {
    /// Bot must be @mentioned to respond.
    #[default]
    Mention,
    /// Bot responds to all messages.
    Always,
    /// Bot does not respond in groups.
    None,
    /// Bot responds only when message text matches a configured trigger word.
    Word,
}

/// How `mention_word` is matched against inbound message text when
/// `mention_mode = "word"`.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum MentionMatch {
    /// Trigger word must appear at the start of the (trimmed) message.
    #[default]
    Start,
    /// Trigger word may appear anywhere in the message on word boundaries.
    Contains,
}

/// Check whether inbound `text` matches a configured `mention_word`
/// (case-insensitive).
///
/// Fails closed (returns `false`) when `mention_word` is `None` or empty/blank.
/// When `mention_word` ends with an alphanumeric character, a trailing
/// word boundary is required so `@Rio` matches `@Rio, hi` and `@Rio` but not
/// `@Riot`. In [`MentionMatch::Contains`] mode, a leading word boundary is also
/// required so `@Rio` does not match `user@rio.com` and `Rio` does not match
/// `Mario`.
#[must_use]
pub fn matches_mention_word(
    text: &str,
    mention_word: Option<&str>,
    match_mode: MentionMatch,
) -> bool {
    let Some(word) = mention_word.map(str::trim).filter(|w| !w.is_empty()) else {
        return false;
    };
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return false;
    }

    let haystack = trimmed.to_lowercase();
    let needle = word.to_lowercase();
    let word_ends_alnum = needle
        .chars()
        .next_back()
        .is_some_and(char::is_alphanumeric);

    match match_mode {
        MentionMatch::Start => haystack.strip_prefix(&needle).is_some_and(|rest| {
            !word_ends_alnum || rest.chars().next().is_none_or(|c| !c.is_alphanumeric())
        }),
        MentionMatch::Contains => {
            let mut start = 0;
            while let Some(offset) = haystack[start..].find(&needle) {
                let match_start = start + offset;
                let match_end = match_start + needle.len();
                let left_ok = haystack[..match_start]
                    .chars()
                    .next_back()
                    .is_none_or(|c| !c.is_alphanumeric());
                let right_ok = !word_ends_alnum
                    || haystack[match_end..]
                        .chars()
                        .next()
                        .is_none_or(|c| !c.is_alphanumeric());
                if left_ok && right_ok {
                    return true;
                }
                let Some(ch) = haystack[match_start..].chars().next() else {
                    break;
                };
                start = match_start + ch.len_utf8();
            }
            false
        },
    }
}

/// DM access policy.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum DmPolicy {
    /// Anyone can DM the bot.
    Open,
    /// Only users on the allowlist.
    #[default]
    Allowlist,
    /// DMs disabled.
    Disabled,
}

/// Group access policy.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum GroupPolicy {
    /// Bot responds in all groups.
    #[default]
    Open,
    /// Only in groups on the allowlist.
    Allowlist,
    /// Groups disabled.
    Disabled,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_allowlist_allows_everyone() {
        assert!(is_allowed("anyone", &[]));
    }

    #[test]
    fn exact_match() {
        let list = vec!["alice".into(), "bob".into()];
        assert!(is_allowed("alice", &list));
        assert!(is_allowed("Alice", &list));
        assert!(!is_allowed("charlie", &list));
    }

    #[test]
    fn glob_wildcard() {
        let list = vec!["admin_*".into()];
        assert!(is_allowed("admin_alice", &list));
        assert!(!is_allowed("user_bob", &list));
    }

    #[test]
    fn glob_suffix() {
        let list = vec!["*@example.com".into()];
        assert!(is_allowed("user@example.com", &list));
        assert!(!is_allowed("user@other.com", &list));
    }

    #[test]
    fn glob_middle() {
        let list = vec!["user_*_admin".into()];
        assert!(is_allowed("user_123_admin", &list));
        assert!(!is_allowed("user_123_mod", &list));
    }

    /// WhatsApp reports the sender as a JID; allowlists hold the bare number.
    #[test]
    fn sender_match_falls_back_to_the_user_part_of_a_jid() {
        let list = vec!["15551234567".to_string()];
        assert!(sender_matches_allowlist(
            "15551234567@s.whatsapp.net",
            &list
        ));
        assert!(!sender_matches_allowlist(
            "15559999999@s.whatsapp.net",
            &list
        ));
    }

    #[test]
    fn sender_match_accepts_the_full_id_too() {
        let list = vec!["user@example.com".to_string()];
        assert!(sender_matches_allowlist("user@example.com", &list));
    }

    #[test]
    fn mention_word_start_mode() {
        let word = Some("@Rio");
        assert!(matches_mention_word("@Rio", word, MentionMatch::Start));
        assert!(matches_mention_word(
            "@Rio hello there",
            word,
            MentionMatch::Start
        ));
        assert!(matches_mention_word(
            "  @rio, what's up?",
            word,
            MentionMatch::Start
        ));
        assert!(matches_mention_word(
            "@RIO: check status",
            word,
            MentionMatch::Start
        ));
        assert!(!matches_mention_word(
            "@Riot games",
            word,
            MentionMatch::Start
        ));
        assert!(!matches_mention_word("hey @Rio", word, MentionMatch::Start));
        assert!(!matches_mention_word("", word, MentionMatch::Start));
    }

    #[test]
    fn mention_word_contains_mode() {
        let word = Some("@Rio");
        assert!(matches_mention_word(
            "@Rio hello",
            word,
            MentionMatch::Contains
        ));
        assert!(matches_mention_word(
            "hey @Rio, can you check?",
            word,
            MentionMatch::Contains
        ));
        assert!(matches_mention_word(
            "ask @rio!",
            word,
            MentionMatch::Contains
        ));
        assert!(matches_mention_word(
            "ignore @Riot, ask @Rio instead",
            word,
            MentionMatch::Contains
        ));
        assert!(!matches_mention_word(
            "email user@rio.com",
            word,
            MentionMatch::Contains
        ));
        assert!(!matches_mention_word(
            "hey @Riot",
            word,
            MentionMatch::Contains
        ));
        assert!(!matches_mention_word(
            "Mario said hi",
            Some("Rio"),
            MentionMatch::Contains
        ));
        assert!(matches_mention_word(
            "Ask Rio about it",
            Some("Rio"),
            MentionMatch::Contains
        ));
    }

    #[test]
    fn mention_word_fails_closed_when_missing_or_blank() {
        assert!(!matches_mention_word("@Rio hi", None, MentionMatch::Start));
        assert!(!matches_mention_word(
            "@Rio hi",
            Some(""),
            MentionMatch::Start
        ));
        assert!(!matches_mention_word(
            "@Rio hi",
            Some("   "),
            MentionMatch::Contains
        ));
    }

    #[test]
    fn mention_word_punctuation_trigger_allows_adjacent_text() {
        assert!(matches_mention_word(
            "!help",
            Some("!"),
            MentionMatch::Start
        ));
        assert!(matches_mention_word(
            "rio:status",
            Some("rio:"),
            MentionMatch::Start
        ));
    }

    #[test]
    fn mention_mode_and_match_serde_roundtrip() {
        let mode: MentionMode = serde_json::from_str("\"word\"").unwrap_or_default();
        assert_eq!(mode, MentionMode::Word);
        assert_eq!(
            serde_json::to_string(&MentionMode::Word).unwrap_or_default(),
            "\"word\""
        );

        let m_start: MentionMatch = serde_json::from_str("\"start\"").unwrap_or_default();
        let m_contains: MentionMatch = serde_json::from_str("\"contains\"").unwrap_or_default();
        assert_eq!(m_start, MentionMatch::Start);
        assert_eq!(m_contains, MentionMatch::Contains);
        assert_eq!(MentionMatch::default(), MentionMatch::Start);
    }
}
