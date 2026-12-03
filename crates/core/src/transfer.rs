//! Sending and receiving single files over TCP.
//!
//! Progress is reported through a plain `FnMut(u64)` callback (bytes done so
//! far) so any frontend can render it without the core knowing about UIs.

use std::path::{Path, PathBuf};

use tokio::fs::File;
use tokio::io::{AsyncReadExt, AsyncWriteExt, BufWriter};
use tokio::net::{TcpListener, TcpStream, ToSocketAddrs};

use crate::protocol::{Header, STATUS_HASH_MISMATCH, STATUS_OK};
use crate::{CHUNK_SIZE, Error, Result};

/// Send one file to a receiver at `addr`.
pub async fn send_file(
    addr: impl ToSocketAddrs,
    path: &Path,
    mut on_progress: impl FnMut(u64),
) -> Result<()> {
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| Error::Protocol("path has no valid file name".into()))?
        .to_owned();

    let mut file = File::open(path).await?;
    let size = file.metadata().await?.len();

    let stream = TcpStream::connect(addr).await?;
    stream.set_nodelay(true)?;
    let mut stream = BufWriter::with_capacity(CHUNK_SIZE, stream);

    Header { name, size }.write(&mut stream).await?;

    let mut hasher = blake3::Hasher::new();
    let mut buf = vec![0u8; CHUNK_SIZE];
    let mut sent = 0u64;
    loop {
        let n = file.read(&mut buf).await?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        stream.write_all(&buf[..n]).await?;
        sent += n as u64;
        on_progress(sent);
    }
    if sent != size {
        return Err(Error::Protocol("file changed size while sending".into()));
    }
    stream.write_all(hasher.finalize().as_bytes()).await?;
    stream.flush().await?;

    match stream.get_mut().read_u8().await? {
        STATUS_OK => Ok(()),
        STATUS_HASH_MISMATCH => Err(Error::HashMismatch),
        _ => Err(Error::Rejected),
    }
}

/// Accept a single incoming transfer on `listener` and write it into `out_dir`.
///
/// `on_header` is called once the file name and size are known; `on_progress`
/// receives bytes written so far. Returns the path of the saved file.
pub async fn receive_one(
    listener: &TcpListener,
    out_dir: &Path,
    on_header: impl FnOnce(&Header),
    mut on_progress: impl FnMut(u64),
) -> Result<PathBuf> {
    let (mut stream, _peer) = listener.accept().await?;
    stream.set_nodelay(true)?;

    let header = Header::read(&mut stream).await?;
    on_header(&header);

    // Never trust the sender's name: keep only the final path component.
    let safe_name = Path::new(&header.name)
        .file_name()
        .ok_or_else(|| Error::Protocol("invalid file name".into()))?;
    let dest = out_dir.join(safe_name);
    let partial = out_dir.join(format!("{}.part", safe_name.to_string_lossy()));

    let mut out = BufWriter::with_capacity(CHUNK_SIZE, File::create(&partial).await?);
    let mut hasher = blake3::Hasher::new();
    let mut buf = vec![0u8; CHUNK_SIZE];
    let mut remaining = header.size;
    while remaining > 0 {
        let want = remaining.min(buf.len() as u64) as usize;
        let n = stream.read(&mut buf[..want]).await?;
        if n == 0 {
            return Err(Error::Protocol("connection closed mid-transfer".into()));
        }
        hasher.update(&buf[..n]);
        out.write_all(&buf[..n]).await?;
        remaining -= n as u64;
        on_progress(header.size - remaining);
    }
    out.flush().await?;
    drop(out);

    let mut expected = [0u8; 32];
    stream.read_exact(&mut expected).await?;
    if hasher.finalize().as_bytes() != &expected {
        stream.write_u8(STATUS_HASH_MISMATCH).await?;
        let _ = tokio::fs::remove_file(&partial).await;
        return Err(Error::HashMismatch);
    }

    tokio::fs::rename(&partial, &dest).await?;
    stream.write_u8(STATUS_OK).await?;
    Ok(dest)
}
