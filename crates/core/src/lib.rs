//! Core transfer engine for localshare.
//!
//! Everything a frontend (the CLI today, a Tauri app later) needs lives here.
//! Frontends must stay thin: argument parsing and progress display only.

pub mod error;
pub mod protocol;
pub mod share;
pub mod transfer;

pub use error::{Error, Result};
pub use transfer::{receive_one, send_file};

/// Default TCP port for direct device-to-device transfers.
pub const DEFAULT_PORT: u16 = 53317;

/// Chunk size for streaming file data. Large chunks keep syscall overhead
/// negligible relative to Wi-Fi throughput.
pub const CHUNK_SIZE: usize = 1024 * 1024;
