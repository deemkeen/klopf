//! Framing: a 4-byte big-endian length N, then N bytes of UTF-8 JSON. N is at most 65,536.

use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

/// The largest frame body in bytes.
pub const MAX_FRAME: usize = 65_536;

#[derive(Debug, thiserror::Error)]
pub enum FrameError {
    #[error("frame of {0} bytes is larger than {MAX_FRAME}")]
    TooLarge(usize),
    #[error("the stream ended inside a frame")]
    Truncated,
    #[error("i/o error: {0}")]
    Io(std::io::Error),
}

impl From<std::io::Error> for FrameError {
    fn from(e: std::io::Error) -> Self {
        if e.kind() == std::io::ErrorKind::UnexpectedEof {
            FrameError::Truncated
        } else {
            FrameError::Io(e)
        }
    }
}

/// Reads one frame and returns its body. Does not check that the body is JSON.
pub async fn read_frame<R: AsyncRead + Unpin>(r: &mut R) -> Result<Vec<u8>, FrameError> {
    let mut len = [0u8; 4];
    r.read_exact(&mut len).await?;
    let n = u32::from_be_bytes(len) as usize;
    if n > MAX_FRAME {
        return Err(FrameError::TooLarge(n));
    }
    let mut body = vec![0u8; n];
    r.read_exact(&mut body).await?;
    Ok(body)
}

/// Writes one frame. Refuses bodies above [`MAX_FRAME`].
pub async fn write_frame<W: AsyncWrite + Unpin>(w: &mut W, body: &[u8]) -> Result<(), FrameError> {
    if body.len() > MAX_FRAME {
        return Err(FrameError::TooLarge(body.len()));
    }
    let mut buf = Vec::with_capacity(4 + body.len());
    buf.extend_from_slice(&(body.len() as u32).to_be_bytes());
    buf.extend_from_slice(body);
    w.write_all(&buf).await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn round_trip() {
        let (mut a, mut b) = tokio::io::duplex(1 << 20);
        let body = br#"{"v":1,"type":"hello"}"#;
        write_frame(&mut a, body).await.unwrap();
        write_frame(&mut a, b"").await.unwrap();
        assert_eq!(read_frame(&mut b).await.unwrap(), body);
        assert_eq!(read_frame(&mut b).await.unwrap(), b"");
    }

    #[tokio::test]
    async fn largest_frame_passes() {
        let (mut a, mut b) = tokio::io::duplex(1 << 20);
        let body = vec![b'x'; MAX_FRAME];
        write_frame(&mut a, &body).await.unwrap();
        assert_eq!(read_frame(&mut b).await.unwrap().len(), MAX_FRAME);
    }

    #[tokio::test]
    async fn oversized_frame_is_refused_on_write() {
        let (mut a, _b) = tokio::io::duplex(1 << 20);
        let body = vec![b'x'; MAX_FRAME + 1];
        assert!(matches!(write_frame(&mut a, &body).await, Err(FrameError::TooLarge(65_537))));
    }

    #[tokio::test]
    async fn oversized_frame_is_refused_on_read_before_the_body() {
        let (mut a, mut b) = tokio::io::duplex(64);
        // Only the header: the reader must decide without waiting for the body.
        a.write_all(&(MAX_FRAME as u32 + 1).to_be_bytes()).await.unwrap();
        assert!(matches!(read_frame(&mut b).await, Err(FrameError::TooLarge(65_537))));
    }

    #[tokio::test]
    async fn truncated_header() {
        let (mut a, mut b) = tokio::io::duplex(64);
        a.write_all(&[0, 0]).await.unwrap();
        drop(a);
        assert!(matches!(read_frame(&mut b).await, Err(FrameError::Truncated)));
    }

    #[tokio::test]
    async fn truncated_body() {
        let (mut a, mut b) = tokio::io::duplex(64);
        a.write_all(&10u32.to_be_bytes()).await.unwrap();
        a.write_all(b"abc").await.unwrap();
        drop(a);
        assert!(matches!(read_frame(&mut b).await, Err(FrameError::Truncated)));
    }

    #[tokio::test]
    async fn empty_stream_is_truncated() {
        let (a, mut b) = tokio::io::duplex(64);
        drop(a);
        assert!(matches!(read_frame(&mut b).await, Err(FrameError::Truncated)));
    }
}
