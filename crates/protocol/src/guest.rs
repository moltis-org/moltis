//! Shared virtual Mac policy for Watch and the isolated agent turn.
//! Only expose observations here. The gateway owns the input allowlist.
use {
    base64::{Engine, engine::general_purpose::STANDARD},
    moonkit_machine::{Done, Hello, Picture, Request, parse_value},
    serde_json::{Value, json},
};

#[must_use]
pub fn hello_request() -> Value {
    json!({"input": Request::Hello})
}

#[must_use]
pub fn screenshot_request() -> Value {
    json!({"input": Request::Screenshot})
}

/// Native Mac permissions must be explicit, even for a guest advertising
/// generic input capabilities. Never treat a refusal as authorization.
#[must_use]
pub fn ready(reply: Value) -> bool {
    parse_value::<Hello>(reply).is_ok_and(|hello| {
        hello.version == 1
            && hello.accessibility
            && hello.screen_recording
            && hello.width > 0
            && hello.height > 0
            && hello.scale > 0.0
    })
}

#[must_use]
pub fn acknowledged(reply: Value) -> bool {
    parse_value::<Done>(reply).is_ok()
}

#[derive(Debug, thiserror::Error)]
pub enum ScreenshotError {
    #[error("Guest screenshot unavailable")]
    Unavailable,
    #[error("Guest PNG exceeds image size limit")]
    TooLarge,
    #[error("Invalid guest PNG or mismatched dimensions")]
    Invalid,
}

/// Watch writes the decoded bytes to a private file. The model needs the
/// original base64, so keep it without another encode or string copy.
pub struct Screenshot {
    pub picture: Picture,
    pub bytes: Vec<u8>,
}

pub fn screenshot(reply: Value, encoded_limit: usize) -> Result<Screenshot, ScreenshotError> {
    let picture: Picture = parse_value(reply).map_err(|_| ScreenshotError::Unavailable)?;
    if picture.png.len() > encoded_limit
        || u64::from(picture.width) * u64::from(picture.height) > 16_777_216
    {
        return Err(ScreenshotError::TooLarge);
    }
    let bytes = STANDARD
        .decode(&picture.png)
        .map_err(|_| ScreenshotError::Invalid)?;
    picture
        .validate_png(&bytes)
        .map_err(|_| ScreenshotError::Invalid)?;
    Ok(Screenshot { picture, bytes })
}

/// The optional preview flag is independent of model input permissions.
/// Older agents continue to support only the original Watch path.
pub fn preview_supported(reply: Value) -> Result<bool, ScreenshotError> {
    let flag = reply
        .get("preview")
        .map(Value::as_bool)
        .unwrap_or(Some(false));
    let hello: Hello = parse_value(reply).map_err(|_| ScreenshotError::Unavailable)?;
    if hello.version != 1
        || !hello.screen_recording
        || hello.width == 0
        || hello.height == 0
        || hello.scale <= 0.0
    {
        return Err(ScreenshotError::Unavailable);
    }
    flag.ok_or(ScreenshotError::Invalid)
}

pub fn preview(reply: Value) -> Result<moonkit_machine::FrameReply, ScreenshotError> {
    parse_value(reply).map_err(|_| ScreenshotError::Unavailable)
}

#[cfg(test)]
mod tests {
    use {crate::guest, serde_json::json};

    #[test]
    fn legacy_frames_and_refusals_stay_separate_from_node_exec() -> Result<(), serde_json::Error> {
        use moonkit_machine::{FrameReply, Refusal, Request};
        let legacy = json!({"ok":true,"width":800,"height":600,"hash":"previous"});
        let frame = FrameReply {
            width: 800,
            height: 600,
            hash: "previous".into(),
            jpeg: None,
        };
        assert_eq!(guest::preview(legacy).ok(), Some(frame));
        let input: Request = serde_json::from_value(guest::screenshot_request()["input"].take())?;
        assert_eq!(input, Request::Screenshot);
        let node = json!({"program":"pwd","timeoutMs":500});
        assert!(serde_json::from_value::<Request>(node).is_err());
        for refusal in [
            Refusal::ScreenRecording,
            Refusal::Accessibility,
            Refusal::NotReady,
        ] {
            let denied = json!({"ok":false,"error":refusal,"version":1,"width":800,"height":600,"hash":"x","screen_recording":true,"accessibility":true,"scale":1});
            assert!(!guest::acknowledged(denied.clone()));
            assert!(!guest::ready(denied.clone()));
            assert!(guest::preview(denied.clone()).is_err());
            assert!(matches!(
                guest::screenshot(denied, usize::MAX),
                Err(guest::ScreenshotError::Unavailable)
            ));
        }
        Ok(())
    }

    #[test]
    fn preview_requires_explicit_support_but_no_keyboard_access()
    -> Result<(), guest::ScreenshotError> {
        let mut hello = json!({"ok":true,"version":1,"width":1920,"height":1080,"scale":2,"screen_recording":true});
        assert!(!guest::preview_supported(hello.clone())?);
        hello["preview"] = json!(true);
        assert!(guest::preview_supported(hello.clone())?);
        assert!(!guest::ready(hello.clone()));
        hello["preview"] = json!("yes");
        assert!(guest::preview_supported(hello.clone()).is_err());
        hello["screen_recording"] = json!(false);
        hello["preview"] = json!(true);
        assert!(guest::preview_supported(hello).is_err());
        assert!(guest::preview(json!({"ok":false, "width":1,"height":1,"hash":"x"})).is_err());
        Ok(())
    }

    #[test]
    fn observations_match_supervisor_requests() {
        assert_eq!(guest::hello_request(), json!({"input":{"op":"hello"}}));
        assert_eq!(
            guest::screenshot_request(),
            json!({"input":{"op":"screenshot"}})
        );
        assert!(guest::acknowledged(json!({"ok":true})));
        for invalid in [
            json!({"ok":false}),
            json!([true]),
            json!({"requestError":"expired"}),
        ] {
            assert!(!guest::acknowledged(invalid));
        }
    }

    #[test]
    fn virtual_mac_requires_native_permissions_and_display() {
        let hello = json!({"ok":true,"version":1,"width":2048,"height":1280,"scale":2,
            "accessibility":true,"screen_recording":true,
            "capabilities":{"desktop_ready":true,"keyboard":true,"pointer":true,
                            "text":true,"screenshot":true,"exec":true}});
        assert!(guest::ready(hello.clone()));
        assert!(!guest::ready(json!([true, 1, true, true])));
        for field in [
            "width",
            "height",
            "scale",
            "version",
            "accessibility",
            "screen_recording",
            "ok",
        ] {
            let mut invalid = hello.clone();
            if let serde_json::Value::Object(fields) = &mut invalid {
                fields.remove(field);
            }
            assert!(!guest::ready(invalid.clone()));
            for value in [json!(null), json!(false), json!("true"), json!(0)] {
                invalid[field] = value;
                assert!(!guest::ready(invalid.clone()));
            }
        }
        let mut unknown = hello;
        unknown["version"] = json!(2);
        assert!(!guest::ready(unknown));
    }

    #[test]
    fn screenshot_requires_matching_dimensions_and_bounded_payload()
    -> Result<(), guest::ScreenshotError> {
        let png = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=";
        let image = json!({"ok":true,"width":1,"height":1,"png":png});
        let frame = guest::screenshot(image.clone(), png.len())?;
        assert_eq!(frame.picture.png, png);
        assert!(frame.bytes.starts_with(b"\x89PNG\r\n\x1a\n"));
        assert!(matches!(
            guest::screenshot(image.clone(), png.len() - 1),
            Err(guest::ScreenshotError::TooLarge)
        ));
        // The header still matches if a permissive decoder ignores bad padding.
        for malformed in [
            png.trim_end_matches('=').to_owned(),
            format!("{png}\n"),
            png.replace("II=", "IJ="),
        ] {
            let mut invalid = image.clone();
            invalid["png"] = json!(malformed);
            assert!(matches!(
                guest::screenshot(invalid, usize::MAX),
                Err(guest::ScreenshotError::Invalid)
            ));
        }
        let huge = json!({"ok":true,"width":4097,"height":4096,"png":"!"});
        assert!(matches!(
            guest::screenshot(huge, usize::MAX),
            Err(guest::ScreenshotError::TooLarge)
        ));
        for (field, value) in [
            ("width", json!(2)),
            ("height", json!(2)),
            ("ok", json!(false)),
            ("png", json!("aGVsbG8=")),
        ] {
            let mut invalid = image.clone();
            invalid[field] = value;
            assert!(guest::screenshot(invalid, png.len()).is_err());
        }
        Ok(())
    }
}
