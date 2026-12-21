//! Bounded line reading for agent CLI output.
//!
//! Login and install CLIs run for minutes and their output is untrusted: a
//! noisy or stuck process may write without ever emitting a newline. These
//! helpers keep draining the pipe (so the child never blocks on a full pipe)
//! while retaining at most [`MAX_LINE_BYTES`] per line.

use tokio::io::{AsyncBufReadExt, AsyncRead, BufReader};

/// Longest line retained from a CLI; the rest of an overlong line is drained
/// and discarded.
pub const MAX_LINE_BYTES: usize = 16 * 1024;

/// Reads `stream` to the end, calling `on_line` with each line (without its
/// trailing newline), truncated to `max_line` bytes. A final unterminated
/// line is delivered too. Read errors end the stream.
pub async fn for_each_bounded_line<R, F>(stream: R, max_line: usize, mut on_line: F)
where
    R: AsyncRead + Unpin,
    F: FnMut(&[u8]),
{
    let mut reader = BufReader::new(stream);
    let mut line = Vec::new();
    loop {
        let (consumed, complete) = {
            let chunk = match reader.fill_buf().await {
                Ok([]) | Err(_) => break,
                Ok(chunk) => chunk,
            };
            let (consumed, complete, data) = match chunk.iter().position(|&byte| byte == b'\n') {
                Some(index) => (index + 1, true, &chunk[..index]),
                None => (chunk.len(), false, chunk),
            };
            let room = max_line.saturating_sub(line.len());
            line.extend_from_slice(&data[..data.len().min(room)]);
            (consumed, complete)
        };
        reader.consume(consumed);
        if complete {
            on_line(&line);
            line.clear();
        }
    }
    if !line.is_empty() {
        on_line(&line);
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use tokio::io::AsyncWriteExt;

    use super::*;

    async fn collect(input: &'static [u8], max_line: usize) -> Vec<Vec<u8>> {
        let mut lines = Vec::new();
        for_each_bounded_line(input, max_line, |line| lines.push(line.to_vec())).await;
        lines
    }

    #[tokio::test]
    async fn splits_lines_and_keeps_unterminated_tail() {
        assert_eq!(collect(b"a\nbb\n\nccc", 64).await, vec![
            b"a".to_vec(),
            b"bb".to_vec(),
            Vec::new(),
            b"ccc".to_vec()
        ]);
    }

    #[tokio::test]
    async fn truncates_overlong_lines_and_resumes_after_newline() {
        assert_eq!(collect(b"abcdefgh\nxy\n", 3).await, vec![
            b"abc".to_vec(),
            b"xy".to_vec()
        ]);
    }

    #[tokio::test]
    async fn drains_endless_output_without_newline_in_bounded_memory() {
        let (mut writer, reader) = tokio::io::duplex(4096);
        let producer = tokio::spawn(async move {
            let block = vec![b'x'; 64 * 1024];
            for _ in 0..64 {
                writer.write_all(&block).await.unwrap();
            }
            writer.write_all(b"\nok\n").await.unwrap();
        });
        let mut lines = Vec::new();
        for_each_bounded_line(reader, MAX_LINE_BYTES, |line| lines.push(line.to_vec())).await;
        producer.await.unwrap();
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0].len(), MAX_LINE_BYTES);
        assert_eq!(lines[1], b"ok");
    }
}
