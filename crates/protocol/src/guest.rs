//! Shared virtual Mac policy for Watch and the isolated agent turn.
//! Only expose observations here. The gateway owns the input allowlist.
use {
    serde_json::{Value, json},
    sheprd_machine_protocol::{Done, Hello, Picture, Request, parse_value},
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
    let bytes = picture.decode_png().map_err(|_| ScreenshotError::Invalid)?;
    Ok(Screenshot { picture, bytes })
}

#[cfg(test)]
mod tests {
    use {crate::guest, serde_json::json};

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
