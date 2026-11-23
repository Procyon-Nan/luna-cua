//! 传输层：u32 LE 长度前缀 + JSON。
//!
//! 帧格式与理由见 `doc/03-protocol/lunacua-protocol.md`：
//!
//! - 前缀是 payload 的 UTF-8 字节数，不含自身 4 字节
//! - host 的请求上限为 8 MiB，helper 的响应上限为 64 MiB
//! - 半帧留在缓冲等待更多数据
//!
//! 这一层只管字节。消息语义在 `protocol` 模块。

use std::io::{Read, Write};

use lunacua_native::error::Error;

/// Match the host transport: capture responses can be larger than input requests.
pub const MAX_WRITE_FRAME: usize = 64 * 1024 * 1024;
pub const MAX_READ_FRAME: usize = 8 * 1024 * 1024;

/// 从字节流读一帧。
///
/// 返回 `Ok(None)` 表示流正常结束（EOF 在帧边界上）。EOF 落在半帧里是错误：
/// 调用方已经发了半条消息，连接状态不可信。
pub fn read_frame<R: Read>(reader: &mut R) -> Result<Option<Vec<u8>>, Error> {
    let mut prefix = [0u8; 4];
    if !read_exact_or_eof(reader, &mut prefix)? {
        return Ok(None);
    }
    let len = u32::from_le_bytes(prefix) as usize;
    if len > MAX_READ_FRAME {
        return Err(Error::Protocol {
            detail: format!("frame length {len} exceeds the {MAX_READ_FRAME} byte read limit"),
        });
    }
    let mut payload = vec![0u8; len];
    match read_exact_or_eof(reader, &mut payload)? {
        true => Ok(Some(payload)),
        false => Err(Error::Protocol {
            detail: format!("stream ended after {len} bytes were announced as a frame"),
        }),
    }
}

/// 写一帧。
pub fn write_frame<W: Write>(writer: &mut W, payload: &[u8]) -> Result<(), Error> {
    if payload.len() > MAX_WRITE_FRAME {
        return Err(Error::Protocol {
            detail: format!(
                "frame length {} exceeds the {MAX_WRITE_FRAME} byte write limit",
                payload.len()
            ),
        });
    }
    writer
        .write_all(&(payload.len() as u32).to_le_bytes())
        .and_then(|()| writer.write_all(payload))
        .and_then(|()| writer.flush())
        .map_err(|e| Error::Protocol {
            detail: format!("write failed: {e}"),
        })
}

/// 读满缓冲区；在零字节处返回 `Ok(false)`，在部分读取后遇到 EOF 返回错误。
fn read_exact_or_eof<R: Read>(reader: &mut R, buffer: &mut [u8]) -> Result<bool, Error> {
    let mut filled = 0;
    while filled < buffer.len() {
        match reader.read(&mut buffer[filled..]) {
            Ok(0) if filled == 0 => return Ok(false),
            Ok(0) => {
                return Err(Error::Protocol {
                    detail: "stream ended in the middle of a frame".into(),
                })
            }
            Ok(n) => filled += n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => {
                return Err(Error::Protocol {
                    detail: format!("read failed: {e}"),
                })
            }
        }
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip() {
        let mut buffer = Vec::new();
        write_frame(&mut buffer, b"hello").unwrap();
        assert_eq!(&buffer[..4], &5u32.to_le_bytes());
        let mut cursor = std::io::Cursor::new(buffer);
        assert_eq!(read_frame(&mut cursor).unwrap().unwrap(), b"hello");
        assert!(read_frame(&mut cursor).unwrap().is_none());
    }

    #[test]
    fn eof_mid_frame_is_an_error() {
        let mut cursor = std::io::Cursor::new(vec![9u8, 0, 0, 0, b'a']);
        assert!(read_frame(&mut cursor).is_err());
    }

    #[test]
    fn oversized_frame_is_rejected_before_allocating() {
        let mut cursor = std::io::Cursor::new(((MAX_READ_FRAME + 1) as u32).to_le_bytes().to_vec());
        assert!(read_frame(&mut cursor).is_err());
    }
}