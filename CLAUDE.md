# CLAUDE.md

This file provides guidance to Claude Code (claude.ai/code) when working with code in this repository.

## Project

localshare is a fast CLI for sending files between devices on the same Wi-Fi/LAN (phone ↔ laptop ↔ PC). It is written in Rust so the engine can later be reused by a Tauri desktop/mobile app.

## Commands

```bash
cargo build                                  # debug build
cargo build --release                        # optimized binary at target/release/localshare
cargo test                                   # all tests in the workspace
cargo test -p localshare-core header_roundtrip   # a single test by name
cargo clippy --all-targets                   # lint (keep it warning-free)
cargo fmt

# Manual end-to-end check (two terminals)
cargo run -- receive --port 53317 -o /tmp/in
cargo run -- send ./somefile --to 127.0.0.1

# Share mode (browser on the other device; prints URL + QR code)
cargo run -- share ./file.mp4 --receive -o /tmp/in
```

## Architecture

Cargo workspace with a strict core/frontend split:

- `crates/core` (`localshare-core`, library) — **all** networking, protocol and transfer logic. Must stay UI-agnostic: no printing, no CLI deps. Progress is reported via plain callbacks (`FnMut(u64)` bytes-so-far, `FnOnce(&Header)` on metadata) so any frontend can render it.
- `crates/cli` (`localshare` binary) — thin `clap` + `indicatif` wrapper over core. Only argument parsing and display belong here.
  - `localshare guide` is the usage reference for scripts/AI agents: hand-written `crates/cli/src/guide.md` (behaviour, output line formats, exit codes, ports) followed by clap-generated help for every subcommand. Flags document themselves; **when you change behaviour or any printed line an agent might parse, update `guide.md` too.**
- A future `app/` Tauri crate will depend on `localshare-core` the same way. Anything a GUI would also need goes in core, not the CLI.

Errors: `thiserror` enum (`core::Error`) in the library, `anyhow` in the binary.

### Wire protocol (`crates/core/src/protocol.rs`)

Direct TCP, one file per connection, default port `53317`:
header (`b"LSHR"` magic, version u8, u16 BE name length, UTF-8 file name, u64 BE size) → raw file bytes → 32-byte BLAKE3 hash of the data → receiver replies with a 1-byte status (0 = OK, 1 = hash mismatch). Changing the format requires bumping `protocol::VERSION`.

### Transfer invariants (`crates/core/src/transfer.rs`)

- Receiver keeps only the final path component of the sender-supplied name (path-traversal guard) — preserve this when adding directory transfers.
- Data is written to `<name>.part` and renamed only after the hash verifies; the partial file is deleted on mismatch.
- I/O uses 1 MiB chunks (`CHUNK_SIZE`) with `BufWriter`s; hashing is done inline while streaming. Wi-Fi is the bottleneck, so avoid adding per-chunk overhead (e.g. compression on by default).

### Share mode (`crates/core/src/share.rs`)

For devices without localshare installed (phones): an `axum` HTTP server on port `53318` serving one embedded HTML page (no build step, no external assets). `Share::bind` validates files and binds; `Share::run` serves and reports `ShareEvent`s over an mpsc channel (the CLI prints them; a GUI would render them).

- All routes are under a random 8-char token (`/<token>`, `/<token>/files/<idx>`, `PUT /<token>/upload?name=`); anything else 404s. The token is the only access control.
- Uploads are raw `PUT` bodies (not multipart) streamed straight to disk, sent by XHR from the page for progress. `DefaultBodyLimit` is disabled on that route — keep it that way or large files break.
- Upload names go through `sanitize_name` (last component, `/` and `\` separators) and `unique_path` (never overwrites: `name (1).ext`). Same `.part` → rename pattern as TCP transfers.
- The CLI renders the QR code itself with explicit black-on-white ANSI so it scans on any terminal theme.

Tests in `crates/core/tests/` drive the servers over raw TCP/HTTP (no HTTP client dependency).

## Planned (not yet implemented)

Device discovery via mDNS (`mdns-sd`), directory and multi-file TCP transfers, resume, and an optional pairing PIN / encryption.
