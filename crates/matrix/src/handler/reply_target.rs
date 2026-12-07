use moltis_channels::{ChannelReplyTarget, ChannelType};

/// Whether a Matrix room has proven 1:1 direct-chat topology.
///
/// Requires explicit `room.is_direct() == Ok(true)` evidence from the Matrix
/// client (`direct_flag`) AND no third active/joined participant in the room.
/// Group rooms, `is_direct()` lookup errors (`direct_flag == false`), and
/// former DMs that later gained a third invited or joined member all fail
/// closed as shared.
pub(super) fn is_proven_direct_chat(
    direct_flag: bool,
    active_members: u64,
    joined_members: u64,
) -> bool {
    direct_flag && active_members <= 2 && joined_members <= 2
}

/// Construct a Matrix [`ChannelReplyTarget`], forwarding whether the room is a
/// proven 1:1 direct chat so operator DMs can be classified as trusted while
/// group rooms stay fail-closed as shared.
pub(super) fn build_reply_target(
    account_id: &str,
    room_id: &str,
    message_id: Option<String>,
    direct_flag: bool,
    active_members: u64,
    joined_members: u64,
) -> ChannelReplyTarget {
    ChannelReplyTarget {
        direct_chat: is_proven_direct_chat(direct_flag, active_members, joined_members),
        ack_message_id: None,
        channel_type: ChannelType::Matrix,
        account_id: account_id.to_string(),
        chat_id: room_id.to_string(),
        thread_id: None,
        message_id,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn direct_dm_room_forwards_direct_chat() {
        let target = build_reply_target("bot", "!dm:example.org", Some("$evt1".into()), true, 2, 2);
        assert!(target.direct_chat);
        assert_eq!(target.channel_type, ChannelType::Matrix);
        assert_eq!(target.chat_id, "!dm:example.org");
        assert_eq!(target.message_id.as_deref(), Some("$evt1"));
        assert!(!target.is_shared_chat());
        assert_eq!(target.classify_chat().as_deref(), Some("direct"));
    }

    #[test]
    fn group_room_stays_shared() {
        let target = build_reply_target("bot", "!group:example.org", None, false, 4, 4);
        assert!(!target.direct_chat);
        assert!(target.is_shared_chat());
        assert!(target.classify_chat().is_none());
    }

    #[test]
    fn failed_is_direct_lookup_fails_closed_even_for_two_members() {
        // When `room.is_direct()` returns an error, `direct_flag` is `false`.
        // Even with 2 members, trust classification must fail closed as shared.
        let target = build_reply_target("bot", "!maybe-dm:example.org", None, false, 2, 2);
        assert!(!target.direct_chat);
        assert!(target.is_shared_chat());
        assert!(target.classify_chat().is_none());
    }

    #[test]
    fn direct_flagged_room_with_third_member_fails_closed_as_shared() {
        // A room still marked `m.direct` after a third user is invited or joins
        // is no longer a 1:1 DM and must stay shared.
        let invited_third = build_reply_target("bot", "!dm:example.org", None, true, 3, 2);
        assert!(!invited_third.direct_chat);
        assert!(invited_third.is_shared_chat());

        let joined_third = build_reply_target("bot", "!dm:example.org", None, true, 3, 3);
        assert!(!joined_third.direct_chat);
        assert!(joined_third.is_shared_chat());
    }
}
