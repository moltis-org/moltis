//! Bounded download and hardened extraction helpers for ClawHub skill zip archives.

use std::{
    io::{Read, Write},
    path::{Component, Path},
};

use {
    cap_fs_ext::{DirExt, FollowSymlinks, OpenOptionsFollowExt},
    cap_std::fs::{Dir, OpenOptions},
};

use crate::error::{Error, Result};

/// Maximum compressed zip archive size accepted from ClawHub (50 MiB).
pub(crate) const MAX_ZIP_DOWNLOAD_BYTES: usize = 50 * 1024 * 1024;
/// Maximum number of entries allowed in a ClawHub skill zip archive.
pub(crate) const MAX_ZIP_ENTRIES: usize = 2_000;
/// Maximum uncompressed size of a single entry in a ClawHub skill zip archive (32 MiB).
pub(crate) const MAX_ZIP_ENTRY_BYTES: u64 = 32 * 1024 * 1024;
/// Maximum total uncompressed size across all entries in a ClawHub skill zip archive (100 MiB).
pub(crate) const MAX_ZIP_EXTRACTED_BYTES: u64 = 100 * 1024 * 1024;
/// Upper bound on upfront `Vec` pre-allocation from untrusted `Content-Length` headers (1 MiB).
const MAX_INITIAL_DOWNLOAD_CAPACITY: usize = 1024 * 1024;

/// Size and entry bounds enforced when extracting a ClawHub zip archive.
#[derive(Debug, Clone, Copy)]
pub(crate) struct ZipExtractionLimits {
    pub max_archive_bytes: usize,
    pub max_entries: usize,
    pub max_entry_bytes: u64,
    pub max_total_bytes: u64,
}

impl Default for ZipExtractionLimits {
    fn default() -> Self {
        Self {
            max_archive_bytes: MAX_ZIP_DOWNLOAD_BYTES,
            max_entries: MAX_ZIP_ENTRIES,
            max_entry_bytes: MAX_ZIP_ENTRY_BYTES,
            max_total_bytes: MAX_ZIP_EXTRACTED_BYTES,
        }
    }
}

/// Read an HTTP response body into memory while enforcing a hard byte limit.
///
/// Fails fast when `Content-Length` exceeds `max_bytes`, and checks every
/// streamed chunk before copying so chunked or misreported responses cannot
/// exhaust memory.
pub(crate) async fn read_bounded_response_bytes(
    mut resp: reqwest::Response,
    max_bytes: usize,
    context: &str,
) -> Result<Vec<u8>> {
    let max_bytes_u64 = u64::try_from(max_bytes).unwrap_or(u64::MAX);
    if let Some(content_length) = resp.content_length()
        && content_length > max_bytes_u64
    {
        return Err(Error::Install(format!(
            "{context} exceeds maximum allowed size of {max_bytes} bytes (Content-Length: {content_length})"
        )));
    }

    let initial_cap = resp
        .content_length()
        .and_then(|len| usize::try_from(len).ok())
        .map_or(0, |len| {
            len.min(max_bytes).min(MAX_INITIAL_DOWNLOAD_CAPACITY)
        });
    let mut bytes = Vec::with_capacity(initial_cap);

    while let Some(chunk) = resp.chunk().await? {
        if bytes.len().saturating_add(chunk.len()) > max_bytes {
            return Err(Error::Install(format!(
                "{context} exceeds maximum allowed size of {max_bytes} bytes"
            )));
        }
        bytes.extend_from_slice(&chunk);
    }

    Ok(bytes)
}

/// Extract a zip archive into a target directory with default security and size bounds.
pub(crate) fn extract_zip_into(zip_bytes: &[u8], target_dir: &Dir) -> Result<()> {
    extract_zip_into_with_limits(zip_bytes, target_dir, ZipExtractionLimits::default())
}

/// Extract a zip archive into a target directory while enforcing path safety,
/// header consistency, and zip-bomb resource bounds.
pub(crate) fn extract_zip_into_with_limits(
    zip_bytes: &[u8],
    target_dir: &Dir,
    limits: ZipExtractionLimits,
) -> Result<()> {
    if zip_bytes.len() > limits.max_archive_bytes {
        return Err(Error::Install(format!(
            "zip archive exceeds maximum allowed size of {} bytes",
            limits.max_archive_bytes
        )));
    }

    let reader = std::io::Cursor::new(zip_bytes);
    let mut archive = zip::ZipArchive::new(reader)
        .map_err(|e| Error::Install(format!("invalid zip archive: {e}")))?;

    if archive.len() > limits.max_entries {
        return Err(Error::Install(format!(
            "zip archive has {} entries, exceeding maximum allowed limit of {}",
            archive.len(),
            limits.max_entries
        )));
    }

    // Enforce local/central directory header consistency to block Zip Cloaking
    // (GHSA-m665-v7pm-7grj: dual-header mismatches, overlapping/unlisted headers,
    // and duplicate central directory entries).
    archive
        .validate_header_consistency()
        .map_err(|e| Error::Install(format!("invalid zip archive: {e}")))?;

    let mut total_extracted: u64 = 0;

    for i in 0..archive.len() {
        let mut file = archive
            .by_index(i)
            .map_err(|e| Error::Install(format!("zip entry error: {e}")))?;

        let raw_name = file
            .name()
            .map_err(|e| Error::Install(format!("zip entry has invalid name: {e}")))?
            .into_owned();
        if file.is_symlink() {
            return Err(Error::Install(format!(
                "zip archive contains unsupported symlink entry: {raw_name:?}"
            )));
        }
        validate_zip_unix_mode(&raw_name, file.is_dir(), file.unix_mode())?;

        let relative = file.enclosed_name().ok_or_else(|| {
            Error::Install(format!("zip archive contains unsafe path: {raw_name:?}"))
        })?;
        if relative.as_os_str().is_empty()
            || !relative
                .components()
                .all(|component| matches!(component, Component::Normal(_)))
        {
            return Err(Error::Install(format!(
                "zip archive contains non-normal path: {raw_name:?}"
            )));
        }

        if file.is_dir() {
            create_zip_directories(target_dir, &relative)?;
            continue;
        }

        let declared_size = file.size();
        if declared_size > limits.max_entry_bytes {
            return Err(Error::Install(format!(
                "zip entry {raw_name:?} exceeds maximum allowed uncompressed size of {} bytes (declared: {declared_size})",
                limits.max_entry_bytes
            )));
        }
        if total_extracted.saturating_add(declared_size) > limits.max_total_bytes {
            return Err(Error::Install(format!(
                "zip archive exceeds maximum allowed extracted size of {} bytes",
                limits.max_total_bytes
            )));
        }

        let parent =
            create_zip_directories(target_dir, relative.parent().unwrap_or(Path::new("")))?;
        let file_name = relative
            .file_name()
            .ok_or_else(|| Error::Install(format!("zip entry has no filename: {raw_name:?}")))?;
        let mut options = OpenOptions::new();
        options
            .write(true)
            .create_new(true)
            .follow(FollowSymlinks::No);
        let mut dest_file = parent.open_with(file_name, &options).map_err(|error| {
            Error::Install(format!(
                "cannot securely create zip destination {raw_name:?}: {error}"
            ))
        })?;

        let written = copy_bounded_entry(
            &mut file,
            &mut dest_file,
            &raw_name,
            total_extracted,
            limits,
        )?;
        total_extracted = total_extracted.saturating_add(written);
    }
    Ok(())
}

/// Copy an entry stream while enforcing both per-entry and cumulative total byte limits.
///
/// Uses `Read::take` rather than trusting declared zip header sizes so crafted
/// or data-descriptor entries cannot decompress unbounded output to disk.
fn copy_bounded_entry<R: Read, W: Write>(
    reader: &mut R,
    writer: &mut W,
    raw_name: &str,
    total_extracted: u64,
    limits: ZipExtractionLimits,
) -> Result<u64> {
    let remaining_total = limits.max_total_bytes.saturating_sub(total_extracted);
    let allowed_bytes = limits.max_entry_bytes.min(remaining_total);
    let mut limited = reader.take(allowed_bytes.saturating_add(1));
    let written = std::io::copy(&mut limited, writer)?;
    if written > allowed_bytes {
        return Err(if written > limits.max_entry_bytes {
            Error::Install(format!(
                "zip entry {raw_name:?} exceeds maximum allowed uncompressed size of {} bytes",
                limits.max_entry_bytes
            ))
        } else {
            Error::Install(format!(
                "zip archive exceeds maximum allowed extracted size of {} bytes",
                limits.max_total_bytes
            ))
        });
    }
    Ok(written)
}

fn validate_zip_unix_mode(
    raw_name: &str,
    is_directory: bool,
    unix_mode: Option<u32>,
) -> Result<()> {
    const FILE_TYPE_MASK: u32 = 0o170000;
    const REGULAR_FILE: u32 = 0o100000;
    const DIRECTORY: u32 = 0o040000;

    let Some(mode) = unix_mode else {
        return Ok(());
    };
    let file_type = mode & FILE_TYPE_MASK;
    let supported = if is_directory {
        matches!(file_type, 0 | DIRECTORY)
    } else {
        matches!(file_type, 0 | REGULAR_FILE)
    };
    if !supported {
        return Err(Error::Install(format!(
            "zip archive contains unsupported special entry: {raw_name:?} (Unix mode {mode:#o})"
        )));
    }

    Ok(())
}

fn create_zip_directories(target: &Dir, relative: &Path) -> Result<Dir> {
    let mut current = target.try_clone()?;
    for component in relative.components() {
        let Component::Normal(segment) = component else {
            return Err(Error::Install("zip entry contains non-normal path".into()));
        };

        match current.create_dir(segment) {
            Ok(()) => {},
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {},
            Err(error) => return Err(Error::Io(error)),
        }
        current = current.open_dir_nofollow(segment).map_err(|error| {
            Error::Install(format!("zip entry parent is not a real directory: {error}"))
        })?;
    }

    Ok(current)
}

#[allow(clippy::unwrap_used, clippy::expect_used)]
#[cfg(test)]
mod tests {
    use {
        super::*,
        crate::clawhub::ClawHubClient,
        std::io::Cursor,
        tokio::{
            io::{AsyncReadExt, AsyncWriteExt},
            net::TcpListener,
        },
        zip::{CompressionMethod, ZipWriter, write::SimpleFileOptions},
    };

    fn extract_zip(zip_bytes: &[u8], target: &Path) -> Result<()> {
        extract_zip_with_limits(zip_bytes, target, ZipExtractionLimits::default())
    }

    fn extract_zip_with_limits(
        zip_bytes: &[u8],
        target: &Path,
        limits: ZipExtractionLimits,
    ) -> Result<()> {
        let parent = target
            .parent()
            .ok_or_else(|| Error::Install("zip target has no parent directory".into()))?;
        let file_name = target
            .file_name()
            .ok_or_else(|| Error::Install("zip target has no directory name".into()))?;
        let parent_dir = Dir::open_ambient_dir(parent, cap_std::ambient_authority())?;
        let target_dir = parent_dir.open_dir_nofollow(file_name)?;
        extract_zip_into_with_limits(zip_bytes, &target_dir, limits)
    }

    fn build_zip(build: impl FnOnce(&mut ZipWriter<Cursor<Vec<u8>>>)) -> Vec<u8> {
        let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
        build(&mut writer);
        writer.finish().unwrap().into_inner()
    }

    fn add_zip_file(writer: &mut ZipWriter<Cursor<Vec<u8>>>, name: &str, contents: &[u8]) {
        writer
            .start_file(name, SimpleFileOptions::default())
            .unwrap();
        writer.write_all(contents).unwrap();
    }

    fn add_deflated_zip_file(writer: &mut ZipWriter<Cursor<Vec<u8>>>, name: &str, contents: &[u8]) {
        let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
        writer.start_file(name, options).unwrap();
        writer.write_all(contents).unwrap();
    }

    async fn spawn_http_once(raw_response: Vec<u8>) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut req_buf = [0u8; 1024];
            let _ = stream.read(&mut req_buf).await;
            let _ = stream.write_all(&raw_response).await;
            let _ = stream.shutdown().await;
        });
        format!("http://{addr}")
    }

    #[test]
    fn extract_zip_writes_normal_nested_files() {
        let zip = build_zip(|writer| {
            writer
                .add_directory("scripts/", SimpleFileOptions::default())
                .unwrap();
            add_zip_file(writer, "scripts/run.sh", b"#!/bin/sh\n");
            add_zip_file(writer, "SKILL.md", b"# Test\n");
        });
        let temp_dir = tempfile::tempdir().unwrap();
        let target = temp_dir.path().join("target");
        std::fs::create_dir(&target).unwrap();

        extract_zip(&zip, &target).unwrap();

        assert_eq!(
            std::fs::read(target.join("scripts/run.sh")).unwrap(),
            b"#!/bin/sh\n"
        );
        assert_eq!(std::fs::read(target.join("SKILL.md")).unwrap(), b"# Test\n");
    }

    #[test]
    fn extract_zip_rejects_parent_traversal() {
        let zip = build_zip(|writer| add_zip_file(writer, "../outside.txt", b"escaped"));
        let temp_dir = tempfile::tempdir().unwrap();
        let target = temp_dir.path().join("target");
        std::fs::create_dir(&target).unwrap();

        assert!(extract_zip(&zip, &target).is_err());
        assert!(!temp_dir.path().join("outside.txt").exists());
    }

    #[test]
    fn extract_zip_rejects_symlink_entries() {
        let zip = build_zip(|writer| {
            writer
                .add_symlink("link", "../outside", SimpleFileOptions::default())
                .unwrap();
        });
        let temp_dir = tempfile::tempdir().unwrap();
        let target = temp_dir.path().join("target");
        std::fs::create_dir(&target).unwrap();

        let error = extract_zip(&zip, &target).unwrap_err();
        assert!(error.to_string().contains("unsupported symlink entry"));
        assert!(!target.join("link").exists());
    }

    #[test]
    fn zip_unix_mode_validation_rejects_special_file_types() {
        assert!(validate_zip_unix_mode("file", false, None).is_ok());
        assert!(validate_zip_unix_mode("file", false, Some(0o644)).is_ok());
        assert!(validate_zip_unix_mode("file", false, Some(0o100644)).is_ok());
        assert!(validate_zip_unix_mode("dir/", true, Some(0o040755)).is_ok());

        for mode in [0o010644, 0o020644, 0o060644, 0o120777, 0o140777] {
            assert!(
                validate_zip_unix_mode("special", false, Some(mode)).is_err(),
                "special Unix mode should be rejected: {mode:#o}"
            );
        }
    }

    #[test]
    fn extract_zip_rejects_symlink_then_nested_file_bypass() {
        let zip = build_zip(|writer| {
            writer
                .add_symlink("link", "../outside", SimpleFileOptions::default())
                .unwrap();
            add_zip_file(writer, "link/escaped.txt", b"escaped");
        });
        let temp_dir = tempfile::tempdir().unwrap();
        let target = temp_dir.path().join("target");
        let outside = temp_dir.path().join("outside");
        std::fs::create_dir(&target).unwrap();
        std::fs::create_dir(&outside).unwrap();

        assert!(extract_zip(&zip, &target).is_err());
        assert!(!outside.join("escaped.txt").exists());
        assert!(!target.join("link").exists());
    }

    #[cfg(unix)]
    #[test]
    fn extract_zip_rejects_preexisting_symlink_ancestry() {
        let zip = build_zip(|writer| add_zip_file(writer, "link/escaped.txt", b"escaped"));
        let temp_dir = tempfile::tempdir().unwrap();
        let target = temp_dir.path().join("target");
        let outside = temp_dir.path().join("outside");
        std::fs::create_dir(&target).unwrap();
        std::fs::create_dir(&outside).unwrap();
        std::os::unix::fs::symlink(&outside, target.join("link")).unwrap();

        let error = extract_zip(&zip, &target).unwrap_err();
        assert!(error.to_string().contains("not a real directory"));
        assert!(!outside.join("escaped.txt").exists());
    }

    #[cfg(unix)]
    #[test]
    fn extract_zip_rejects_preexisting_symlink_destination() {
        let zip = build_zip(|writer| add_zip_file(writer, "SKILL.md", b"replaced"));
        let temp_dir = tempfile::tempdir().unwrap();
        let target = temp_dir.path().join("target");
        let outside = temp_dir.path().join("outside.md");
        std::fs::create_dir(&target).unwrap();
        std::fs::write(&outside, b"outside").unwrap();
        std::os::unix::fs::symlink(&outside, target.join("SKILL.md")).unwrap();

        assert!(extract_zip(&zip, &target).is_err());
        assert_eq!(std::fs::read(&outside).unwrap(), b"outside");
    }

    #[test]
    fn extract_zip_rejects_preexisting_file_destination() {
        let zip = build_zip(|writer| add_zip_file(writer, "SKILL.md", b"replaced"));
        let temp_dir = tempfile::tempdir().unwrap();
        let target = temp_dir.path().join("target");
        std::fs::create_dir(&target).unwrap();
        std::fs::write(target.join("SKILL.md"), b"original").unwrap();

        assert!(extract_zip(&zip, &target).is_err());
        assert_eq!(std::fs::read(target.join("SKILL.md")).unwrap(), b"original");
    }

    #[test]
    fn extract_zip_rejects_local_central_filename_cloaking() {
        let mut zip = build_zip(|writer| add_zip_file(writer, "SKILL.md", b"# Test\n"));
        // Verify local file header starts at byte 0 with signature PK\x03\x04
        // and filename "SKILL.md" immediately after the 30-byte fixed header.
        assert_eq!(&zip[0..4], b"PK\x03\x04");
        assert_eq!(&zip[30..38], b"SKILL.md");
        // Mutate only the Local File Header filename (leaving the Central
        // Directory entry intact as "SKILL.md") to simulate Zip Cloaking
        // (GHSA-m665-v7pm-7grj).
        zip[30..38].copy_from_slice(b"EVIL!.md");

        let temp_dir = tempfile::tempdir().unwrap();
        let target = temp_dir.path().join("target");
        std::fs::create_dir(&target).unwrap();

        let error = extract_zip(&zip, &target).unwrap_err();
        assert!(
            error.to_string().contains("header inconsistency"),
            "expected header inconsistency error, got: {error}"
        );
        assert!(!target.join("SKILL.md").exists());
        assert!(!target.join("EVIL!.md").exists());
    }

    #[cfg(unix)]
    #[test]
    fn extract_zip_rejects_symlink_install_root() {
        let zip = build_zip(|writer| add_zip_file(writer, "SKILL.md", b"escaped"));
        let temp_dir = tempfile::tempdir().unwrap();
        let target = temp_dir.path().join("target");
        let outside = temp_dir.path().join("outside");
        std::fs::create_dir(&outside).unwrap();
        std::os::unix::fs::symlink(&outside, &target).unwrap();

        assert!(extract_zip(&zip, &target).is_err());
        assert!(!outside.join("SKILL.md").exists());
    }

    #[test]
    fn extract_zip_rejects_oversized_archive_bytes() {
        let zip = build_zip(|writer| add_zip_file(writer, "SKILL.md", b"# Skill\n"));
        let temp_dir = tempfile::tempdir().unwrap();
        let target = temp_dir.path().join("target");
        std::fs::create_dir(&target).unwrap();

        let limits = ZipExtractionLimits {
            max_archive_bytes: zip.len() - 1,
            ..ZipExtractionLimits::default()
        };
        let error = extract_zip_with_limits(&zip, &target, limits).unwrap_err();
        assert!(error.to_string().contains("exceeds maximum allowed size"));
        assert!(!target.join("SKILL.md").exists());
    }

    #[test]
    fn extract_zip_rejects_excessive_entry_count() {
        let zip = build_zip(|writer| {
            for i in 0..4 {
                add_zip_file(writer, &format!("file-{i}.txt"), b"x");
            }
        });
        let temp_dir = tempfile::tempdir().unwrap();
        let target = temp_dir.path().join("target");
        std::fs::create_dir(&target).unwrap();

        let limits = ZipExtractionLimits {
            max_entries: 3,
            ..ZipExtractionLimits::default()
        };
        let error = extract_zip_with_limits(&zip, &target, limits).unwrap_err();
        assert!(
            error
                .to_string()
                .contains("exceeding maximum allowed limit")
        );
        assert!(!target.join("file-0.txt").exists());
    }

    #[test]
    fn extract_zip_rejects_single_entry_decompression_bomb() {
        // 512 KiB of zeroes compresses to ~1 KiB with DEFLATE (high expansion ratio).
        let payload = vec![0u8; 512 * 1024];
        let zip = build_zip(|writer| add_deflated_zip_file(writer, "bomb.bin", &payload));
        assert!(
            zip.len() < 4096,
            "expected highly compressed archive, got {} bytes",
            zip.len()
        );

        let temp_dir = tempfile::tempdir().unwrap();
        let target = temp_dir.path().join("target");
        std::fs::create_dir(&target).unwrap();

        let limits = ZipExtractionLimits {
            max_archive_bytes: 64 * 1024,
            max_entries: 16,
            max_entry_bytes: 64 * 1024,
            max_total_bytes: 256 * 1024,
        };
        let error = extract_zip_with_limits(&zip, &target, limits).unwrap_err();
        assert!(
            error
                .to_string()
                .contains("exceeds maximum allowed uncompressed size"),
            "unexpected error: {error}"
        );
        assert!(!target.join("bomb.bin").exists());
    }

    #[test]
    fn extract_zip_rejects_cumulative_decompression_bomb() {
        // Each entry is 40 KiB (< 64 KiB single-entry limit), but 3 entries = 120 KiB
        // (> 100 KiB total extracted limit) while compressing to only a few KiB.
        let chunk = vec![b'A'; 40 * 1024];
        let zip = build_zip(|writer| {
            add_deflated_zip_file(writer, "a.bin", &chunk);
            add_deflated_zip_file(writer, "b.bin", &chunk);
            add_deflated_zip_file(writer, "c.bin", &chunk);
        });
        assert!(zip.len() < 4096);

        let temp_dir = tempfile::tempdir().unwrap();
        let target = temp_dir.path().join("target");
        std::fs::create_dir(&target).unwrap();

        let limits = ZipExtractionLimits {
            max_archive_bytes: 64 * 1024,
            max_entries: 16,
            max_entry_bytes: 64 * 1024,
            max_total_bytes: 100 * 1024,
        };
        let error = extract_zip_with_limits(&zip, &target, limits).unwrap_err();
        assert!(
            error
                .to_string()
                .contains("exceeds maximum allowed extracted size"),
            "unexpected error: {error}"
        );
        assert!(!target.join("c.bin").exists());
    }

    #[test]
    fn copy_bounded_entry_stops_streams_exceeding_limits_even_without_headers() {
        let limits = ZipExtractionLimits {
            max_archive_bytes: 1024,
            max_entries: 10,
            max_entry_bytes: 16,
            max_total_bytes: 24,
        };

        // Single-entry limit triggered mid-stream.
        let mut reader = Cursor::new(vec![b'z'; 64]);
        let mut out = Vec::new();
        let err = copy_bounded_entry(&mut reader, &mut out, "evil.bin", 0, limits).unwrap_err();
        assert!(
            err.to_string()
                .contains("exceeds maximum allowed uncompressed size")
        );
        assert_eq!(out.len(), 17);

        // Cumulative total limit triggered mid-stream (remaining budget = 10 < 16).
        let mut reader = Cursor::new(vec![b'z'; 64]);
        let mut out = Vec::new();
        let err = copy_bounded_entry(&mut reader, &mut out, "second.bin", 14, limits).unwrap_err();
        assert!(
            err.to_string()
                .contains("exceeds maximum allowed extracted size")
        );
        assert_eq!(out.len(), 11);
    }

    #[test]
    fn extract_zip_allows_exact_limit_boundaries() {
        let zip = build_zip(|writer| {
            add_deflated_zip_file(writer, "a.txt", b"12345");
            add_deflated_zip_file(writer, "b.txt", b"67890");
        });
        let temp_dir = tempfile::tempdir().unwrap();
        let target = temp_dir.path().join("target");
        std::fs::create_dir(&target).unwrap();

        let limits = ZipExtractionLimits {
            max_archive_bytes: zip.len(),
            max_entries: 2,
            max_entry_bytes: 5,
            max_total_bytes: 10,
        };
        extract_zip_with_limits(&zip, &target, limits).unwrap();
        assert_eq!(std::fs::read(target.join("a.txt")).unwrap(), b"12345");
        assert_eq!(std::fs::read(target.join("b.txt")).unwrap(), b"67890");
    }

    #[tokio::test]
    async fn download_zip_rejects_oversized_content_length() {
        let response = b"HTTP/1.1 200 OK\r\nContent-Length: 999999\r\nConnection: close\r\n\r\n";
        let base_url = spawn_http_once(response.to_vec()).await;
        let client = ClawHubClient::with_base_url(base_url);

        let err = client
            .download_zip_with_limit("test-skill", None, "1.0.0", 128)
            .await
            .unwrap_err();
        assert!(
            err.to_string()
                .contains("exceeds maximum allowed size of 128 bytes"),
            "unexpected error: {err}"
        );
    }

    #[tokio::test]
    async fn download_zip_rejects_oversized_chunked_stream() {
        // Chunked transfer encoding omits Content-Length; body is 256 bytes > 128 limit.
        let chunk_payload = "x".repeat(256);
        let response = format!(
            "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n100\r\n{chunk_payload}\r\n0\r\n\r\n"
        );
        let base_url = spawn_http_once(response.into_bytes()).await;
        let client = ClawHubClient::with_base_url(base_url);

        let err = client
            .download_zip_with_limit("test-skill", None, "1.0.0", 128)
            .await
            .unwrap_err();
        assert!(
            err.to_string()
                .contains("exceeds maximum allowed size of 128 bytes"),
            "unexpected error: {err}"
        );
    }

    #[tokio::test]
    async fn download_zip_accepts_body_within_limit() {
        let body = build_zip(|writer| add_zip_file(writer, "SKILL.md", b"# OK\n"));
        let mut response = format!(
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            body.len()
        )
        .into_bytes();
        response.extend_from_slice(&body);
        let base_url = spawn_http_once(response).await;
        let client = ClawHubClient::with_base_url(base_url);

        let downloaded = client
            .download_zip_with_limit("test-skill", None, "1.0.0", body.len())
            .await
            .unwrap();
        assert_eq!(downloaded, body);
    }
}
