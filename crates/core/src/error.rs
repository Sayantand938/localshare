use thiserror::Error;

#[derive(Debug, Error)]
pub enum Error {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("protocol error: {0}")]
    Protocol(String),

    #[error("integrity check failed: file hash mismatch")]
    HashMismatch,

    #[error("receiver rejected the transfer")]
    Rejected,
}

pub type Result<T> = std::result::Result<T, Error>;
