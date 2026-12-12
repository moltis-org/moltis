//! A Telegram Start receipt proves only that this polling account received a
//! particular private message. It never authenticates a user or grants access.

use std::time::{Duration, Instant};

use teloxide::types::Message;

const LIFETIME: Duration = Duration::from_secs(300);

#[derive(Default)]
pub(crate) struct StartCheck {
    pending: Option<(String, Instant)>,
    received: Option<(String, Instant)>,
}

impl StartCheck {
    pub(crate) fn status(&mut self, now: Instant) -> serde_json::Value {
        if self
            .pending
            .as_ref()
            .is_none_or(|(_, expiry)| now >= *expiry)
        {
            let parameter = format!("moltis_{:032x}", rand::random::<u128>());
            self.pending = Some((parameter, now + LIFETIME));
        }
        let received = self.received.as_ref().filter(|(_, expiry)| now < *expiry);
        serde_json::json!({
            "start_parameter": self.pending.as_ref().map(|(parameter, _)| parameter),
            "received_start": received.map(|(parameter, _)| parameter),
        })
    }

    pub(crate) fn receive(&mut self, message: &Message, now: Instant) {
        let Some((parameter, expiry)) = &self.pending else {
            return;
        };
        if now >= *expiry
            || !message.chat.is_private()
            || message.forward_origin().is_some()
            || message.from.as_ref().is_none_or(|sender| {
                sender.is_bot || i64::try_from(sender.id.0).ok() != Some(message.chat.id.0)
            })
            || message.text().and_then(|text| text.strip_prefix("/start "))
                != Some(parameter.as_str())
        {
            return;
        }
        self.received = self
            .pending
            .take()
            .map(|(parameter, _)| (parameter, now + LIFETIME));
    }
}

#[cfg(test)]
mod tests {
    use {
        crate::start_check::{LIFETIME, StartCheck},
        serde_json::json,
        std::time::Instant,
        teloxide::types::Message,
    };

    fn start(parameter: &str) -> serde_json::Result<Message> {
        serde_json::from_value(json!({
            "message_id": 10, "date": 1,
            "chat": {"id": 42, "type": "private", "first_name": "Fixture"},
            "from": {"id": 42, "is_bot": false, "first_name": "Fixture"},
            "text": format!("/start {parameter}"),
        }))
    }

    #[test]
    fn start_only_confirms_the_issuing_runtime_once() -> Result<(), Box<dyn std::error::Error>> {
        let now = Instant::now();
        let mut local = StartCheck::default();
        let mut remote = StartCheck::default();
        let initial = remote.status(now);
        let first = initial["start_parameter"]
            .as_str()
            .ok_or("missing remote Start parameter")?;
        let message = start(first)?;
        assert_ne!(local.status(now)["start_parameter"], first);
        local.receive(&message, now);
        assert!(local.status(now)["received_start"].is_null());
        remote.receive(&message, now);
        let status = remote.status(now);
        assert_eq!(status["received_start"], first);
        assert_ne!(status["start_parameter"], first);
        remote.receive(&message, now + LIFETIME / 2);
        assert!(remote.status(now + LIFETIME)["received_start"].is_null());
        Ok(())
    }

    #[test]
    fn start_rejects_expired_mismatched_or_nonprivate_messages()
    -> Result<(), Box<dyn std::error::Error>> {
        let now = Instant::now();
        let mut check = StartCheck::default();
        let initial = check.status(now);
        let parameter = initial["start_parameter"]
            .as_str()
            .ok_or("missing Start parameter")?;
        let message = start(parameter)?;
        let mut other = message.clone();
        other.chat.id.0 = 43;
        check.receive(&other, now);
        let mut bot = message.clone();
        bot.from.as_mut().ok_or("missing fixture sender")?.is_bot = true;
        check.receive(&bot, now);
        let mut group = serde_json::to_value(&message)?;
        group["chat"] = json!({"id": 42, "type": "group", "title": "Fixture"});
        check.receive(&serde_json::from_value(group)?, now);
        let mut forwarded = serde_json::to_value(&message)?;
        forwarded["forward_origin"] =
            json!({"type":"hidden_user", "date":1, "sender_user_name":"Fixture"});
        check.receive(&serde_json::from_value(forwarded)?, now);
        check.receive(&start("wrong")?, now);
        assert!(check.status(now)["received_start"].is_null());
        check.receive(&message, now + LIFETIME);
        assert!(check.status(now + LIFETIME)["received_start"].is_null());
        Ok(())
    }
}
