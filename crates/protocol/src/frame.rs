use std::io::{self, ErrorKind};

use serde::Serialize;
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncReadExt, AsyncWrite, AsyncWriteExt};

/// Maximum UTF-8 payload bytes excluding the required LF.
pub const MAX_FRAME: usize = 64 * 1024;

/// Read exactly one frame. Drop the connection on an error or timeout.
/// A clean EOF between frames is distinct from an interrupted write.
pub async fn read_frame(reader: &mut (impl AsyncBufRead + Unpin)) -> io::Result<Option<Vec<u8>>> {
    let mut frame = Vec::new();
    let read = reader
        .take((MAX_FRAME + 1) as u64)
        .read_until(b'\n', &mut frame)
        .await?;
    if read == 0 {
        return Ok(None);
    }
    if frame.pop() != Some(b'\n') {
        return Err(if read > MAX_FRAME {
            io::Error::new(ErrorKind::InvalidData, "frame too large")
        } else {
            io::Error::new(ErrorKind::UnexpectedEof, "interrupted frame")
        });
    }
    str::from_utf8(&frame).map_err(|_| io::Error::new(ErrorKind::InvalidData, "invalid UTF-8"))?;
    Ok(Some(frame))
}

/// Emit only complete, compact frames. Callers apply their own write deadline.
pub async fn write_frame(
    writer: &mut (impl AsyncWrite + Unpin),
    value: &impl Serialize,
) -> io::Result<()> {
    let mut bytes = serde_json::to_vec(value).map_err(io::Error::other)?;
    if bytes.len() > MAX_FRAME {
        return Err(io::Error::new(ErrorKind::InvalidData, "response too large"));
    }
    bytes.push(b'\n');
    writer.write_all(&bytes).await?;
    writer.flush().await
}
