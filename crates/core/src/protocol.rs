//! Wire format for direct TCP transfers.
//!
//! ```text
//! sender -> receiver:
//!   magic      [u8; 4]  = b"LSHR"
//!   version    u8
//!   name_len   u16 (BE)
//!   name       [u8; name_len]  (UTF-8, file name only, no path)
//!   size       u64 (BE)
//!   data       [u8; size]
//!   hash       [u8; 32]        (BLAKE3 of data)
//! receiver -> sender:
//!   status     u8  (STATUS_OK | STATUS_HASH_MISMATCH)
//! ```

use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

use crate::{Error, Result};

pub const MAGIC: &[u8; 4] = b"LSHR";
pub const VERSION: u8 = 1;
pub const MAX_NAME_LEN: usize = 4096;

pub const STATUS_OK: u8 = 0;
pub const STATUS_HASH_MISMATCH: u8 = 1;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Header {
    pub name: String,
    pub size: u64,
}

impl Header {
    pub async fn write<W: AsyncWrite + Unpin>(&self, w: &mut W) -> Result<()> {
        let name = self.name.as_bytes();
        if name.len() > MAX_NAME_LEN {
            return Err(Error::Protocol("file name too long".into()));
        }
        let mut buf = Vec::with_capacity(4 + 1 + 2 + name.len() + 8);
        buf.extend_from_slice(MAGIC);
        buf.push(VERSION);
        buf.extend_from_slice(&(name.len() as u16).to_be_bytes());
        buf.extend_from_slice(name);
        buf.extend_from_slice(&self.size.to_be_bytes());
        w.write_all(&buf).await?;
        Ok(())
    }

    pub async fn read<R: AsyncRead + Unpin>(r: &mut R) -> Result<Self> {
        let mut magic = [0u8; 4];
        r.read_exact(&mut magic).await?;
        if &magic != MAGIC {
            return Err(Error::Protocol("bad magic".into()));
        }
        let version = r.read_u8().await?;
        if version != VERSION {
            return Err(Error::Protocol(format!("unsupported version {version}")));
        }
        let name_len = r.read_u16().await? as usize;
        if name_len > MAX_NAME_LEN {
            return Err(Error::Protocol("file name too long".into()));
        }
        let mut name = vec![0u8; name_len];
        r.read_exact(&mut name).await?;
        let name =
            String::from_utf8(name).map_err(|_| Error::Protocol("name is not UTF-8".into()))?;
        let size = r.read_u64().await?;
        Ok(Self { name, size })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn header_roundtrip() {
        let h = Header {
            name: "photo.jpg".into(),
            size: 123_456_789,
        };
        let mut buf = Vec::new();
        h.write(&mut buf).await.unwrap();
        let parsed = Header::read(&mut buf.as_slice()).await.unwrap();
        assert_eq!(h, parsed);
    }

    #[tokio::test]
    async fn rejects_bad_magic() {
        let buf = b"NOPE\x01\x00\x00".to_vec();
        assert!(matches!(
            Header::read(&mut buf.as_slice()).await,
            Err(Error::Protocol(_))
        ));
    }
}
