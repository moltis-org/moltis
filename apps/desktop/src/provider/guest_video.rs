//! Only the current local Watch panel owns a writer. Decode off the UI thread,
//! then commit pixels after checking the connection and control generation.
use {
    anyhow::{Context, Result, ensure},
    base64::{Engine, engine::general_purpose::STANDARD},
    image::{ImageFormat, ImageReader, Limits, RgbaImage},
    moonframe_frames::{Format, Pattern, Writer},
    serde_json::Value,
    sheprd_machine_screen as screen,
    std::io::Cursor,
};

const EDGE: u32 = 960;
const BYTES: usize = (EDGE * EDGE * 4) as usize;
const SLOTS: u32 = 2;

pub(super) struct Video {
    name: String,
    writer: Writer,
}

impl Video {
    pub(super) fn new() -> Result<Self> {
        // 128 bits, URL safe, within the macOS 30-character name limit.
        let name = format!(
            "vm-{}",
            base64::engine::general_purpose::URL_SAFE_NO_PAD
                .encode(uuid::Uuid::new_v4().as_bytes())
        );
        let writer = Writer::create(&name, SLOTS, BYTES)?;
        Ok(Self { name, writer })
    }

    pub(super) fn name(&self) -> &str {
        &self.name
    }

    pub(super) fn publish(&mut self, image: &RgbaImage) -> Result<()> {
        self.writer.write(
            image.width(),
            image.height(),
            Format::Rgba8,
            Pattern::default(),
            u64::try_from(time::OffsetDateTime::now_utc().unix_timestamp_nanos())?,
            image.as_raw(),
        )?;
        Ok(())
    }
}

impl Drop for Video {
    fn drop(&mut self) {
        // Unlink alone leaves prior readers mapped. Overwrite all slots.
        const BLANK: &[u8] = &[0; BYTES];
        for _ in 0..SLOTS {
            let _ = self
                .writer
                .write(EDGE, EDGE, Format::Rgba8, Pattern::default(), 0, BLANK);
        }
    }
}

pub(super) fn decode(value: Value) -> Result<RgbaImage> {
    let frame = moltis_protocol::guest::preview(value)?;
    let jpeg = frame.jpeg.context("Missing guest preview")?;
    ensure!(
        jpeg.len() <= screen::MAX_STREAM_JPEG_BYTES.div_ceil(3) * 4,
        "Oversized preview"
    );
    decode_jpeg(&STANDARD.decode(jpeg)?, (frame.width, frame.height))
}

fn decode_jpeg(bytes: &[u8], display: (u32, u32)) -> Result<RgbaImage> {
    ensure!(
        bytes.len() <= screen::MAX_STREAM_JPEG_BYTES
            && display.0.max(display.1) <= screen::MAX_SCREEN_DIMENSION,
        "Invalid preview bounds"
    );
    let size =
        screen::validate_jpeg_dimensions(bytes, display).context("Invalid JPEG dimensions")?;
    ensure!(
        size.0.max(size.1) <= EDGE,
        "Preview exceeds negotiated size"
    );
    let mut limits = Limits::default();
    limits.max_image_width = Some(EDGE);
    limits.max_image_height = Some(EDGE);
    limits.max_alloc = Some(16 << 20);
    let mut reader = ImageReader::with_format(Cursor::new(bytes), ImageFormat::Jpeg);
    reader.limits(limits);
    let image = reader.decode()?.into_rgba8();
    ensure!(image.dimensions() == size, "Preview geometry changed");
    Ok(image)
}

#[cfg(test)]
mod tests {
    use {
        super::*,
        image::{RgbImage, codecs::jpeg::JpegEncoder},
        moonframe_frames::Reader,
        serde_json::json,
    };

    #[test]
    fn guest_video_sheprd_playback_and_revocation() -> Result<()> {
        let mut video = Video::new()?;
        let reader = Reader::open(video.name())?;
        let name = video.name().to_owned();
        for (index, (width, height)) in [(48, 32), (16, 40)].into_iter().enumerate() {
            let mut jpeg = Vec::new();
            let pattern = RgbImage::from_fn(width, height, |x, y| {
                image::Rgb([x as u8 * 4, y as u8 * 4, 99])
            });
            JpegEncoder::new(&mut jpeg).encode_image(&pattern)?;
            let header = screen::FrameHeader {
                screen_w: width * 2,
                screen_h: height * 2,
                hash: index as u64,
                flags: 0,
                jpeg_len: jpeg.len(),
            };
            let wire = screen::encode_header(header);
            let parsed = screen::decode_header(&wire)?;
            let picture = decode(
                json!({"ok":true,"jpeg":STANDARD.encode(&jpeg),"hash":"sample",
                "width":parsed.screen_w,"height":parsed.screen_h}),
            )?;
            assert_eq!(picture.dimensions(), (width, height));
            video.publish(&picture)?;
            assert_eq!(
                reader.read(reader.latest(), |info, _, _| (info.width, info.height)),
                Some((width, height))
            );
            assert!(decode_jpeg(&jpeg, (width - 1, height)).is_err());
            assert!(decode_jpeg(&jpeg, (u32::MAX, height)).is_err());
            assert!(decode_jpeg(&jpeg[..10], (width, height)).is_err());
        }
        let latest = reader.latest();
        drop(video);
        assert!(Reader::open(&name).is_err());
        assert!(reader.read(latest, |_, _, _| ()).is_none());
        assert_eq!(reader.latest(), latest + u64::from(SLOTS));
        Ok(())
    }

    #[test]
    fn guest_video_refuses_unbounded_or_incomplete_payloads() {
        for jpeg in [Value::Null, json!("bad"), json!("A".repeat(6 << 20))] {
            assert!(
                decode(json!({"ok":true,"width":1,"height":1,"hash":"sample","jpeg":jpeg}))
                    .is_err()
            );
        }
    }
}
