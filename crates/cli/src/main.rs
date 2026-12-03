use std::net::SocketAddr;
use std::path::PathBuf;

use anyhow::{Context, Result};
use clap::{CommandFactory, Parser, Subcommand};
use indicatif::{ProgressBar, ProgressStyle};
use localshare_core::share::{DEFAULT_SHARE_PORT, Share, ShareEvent, ShareOptions, human_size};
use localshare_core::{DEFAULT_PORT, receive_one, send_file};
use qrcode::{Color, QrCode};
use tokio::net::TcpListener;
use tokio::sync::mpsc;

#[derive(Parser)]
#[command(
    name = "localshare",
    version,
    about = "Fast file sharing over your local network",
    after_help = "Scripts and AI agents: run `localshare guide` for a complete usage reference."
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Send a file to a device
    Send {
        /// File to send
        file: PathBuf,
        /// Receiver address, e.g. 192.168.1.20 or 192.168.1.20:53317
        #[arg(long)]
        to: String,
    },
    /// Wait for an incoming file
    Receive {
        /// Port to listen on
        #[arg(long, default_value_t = DEFAULT_PORT)]
        port: u16,
        /// Directory to save files into
        #[arg(long, short, default_value = ".")]
        out: PathBuf,
    },
    /// Share with a device that doesn't have localshare (e.g. a phone) via its browser
    Share {
        /// Files the other device can download
        files: Vec<PathBuf>,
        /// Also let the other device upload files to this computer
        #[arg(long, short)]
        receive: bool,
        /// Directory to save uploaded files into
        #[arg(long, short, default_value = ".")]
        out: PathBuf,
        /// Port to listen on
        #[arg(long, default_value_t = DEFAULT_SHARE_PORT)]
        port: u16,
        /// Don't print the QR code (useful when output is read by a program)
        #[arg(long)]
        no_qr: bool,
    },
    /// Print a complete usage guide for scripts and AI agents
    Guide,
}

const GUIDE: &str = include_str!("guide.md");

/// The hand-written guide followed by each subcommand's generated long help,
/// so the flag reference can never drift from the real CLI definition.
fn print_guide() {
    print!("{GUIDE}");
    let mut cli = Cli::command();
    cli.build(); // propagates "localshare" into each subcommand's usage line
    for sub in cli.get_subcommands_mut() {
        let name = sub.get_name().to_owned();
        if name == "guide" || name == "help" {
            continue;
        }
        let help = sub.render_long_help().to_string();
        println!(
            "\n### localshare {name}\n\n```text\n{}\n```",
            help.trim_end()
        );
    }
}

/// Render a QR code with explicit black-on-white ANSI colors so it scans
/// regardless of the terminal's theme. Two modules per character row.
fn print_qr(data: &str) -> Result<()> {
    let code = QrCode::new(data.as_bytes())?;
    let w = code.width();
    let colors = code.to_colors();
    let quiet = 2isize;
    let dark = |x: isize, y: isize| {
        x >= 0
            && y >= 0
            && (x as usize) < w
            && (y as usize) < w
            && colors[y as usize * w + x as usize] == Color::Dark
    };
    let mut y = -quiet;
    while y < w as isize + quiet {
        let mut line = String::from("\x1b[30;47m");
        for x in -quiet..w as isize + quiet {
            line.push(match (dark(x, y), dark(x, y + 1)) {
                (true, true) => '█',
                (true, false) => '▀',
                (false, true) => '▄',
                (false, false) => ' ',
            });
        }
        line.push_str("\x1b[0m");
        println!("{line}");
        y += 2;
    }
    Ok(())
}

fn progress_bar(len: u64) -> ProgressBar {
    let pb = ProgressBar::new(len);
    pb.set_style(
        ProgressStyle::with_template(
            "{msg} [{bar:40}] {bytes}/{total_bytes} {binary_bytes_per_sec} eta {eta}",
        )
        .unwrap()
        .progress_chars("=> "),
    );
    pb
}

fn parse_addr(to: &str) -> Result<SocketAddr> {
    if let Ok(addr) = to.parse::<SocketAddr>() {
        return Ok(addr);
    }
    let ip = to
        .parse()
        .with_context(|| format!("invalid address: {to}"))?;
    Ok(SocketAddr::new(ip, DEFAULT_PORT))
}

#[tokio::main]
async fn main() -> Result<()> {
    match Cli::parse().command {
        Command::Send { file, to } => {
            let addr = parse_addr(&to)?;
            let size = std::fs::metadata(&file)
                .with_context(|| format!("cannot read {}", file.display()))?
                .len();
            let pb = progress_bar(size);
            pb.set_message(
                file.file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned(),
            );
            send_file(addr, &file, |n| pb.set_position(n)).await?;
            pb.finish_with_message("sent");
        }
        Command::Receive { port, out } => {
            std::fs::create_dir_all(&out)?;
            let listener = TcpListener::bind(("0.0.0.0", port))
                .await
                .with_context(|| format!("cannot listen on port {port}"))?;
            println!("Waiting for a file on port {port}...");
            let pb = progress_bar(0);
            let saved = receive_one(
                &listener,
                &out,
                |h| {
                    pb.set_length(h.size);
                    pb.set_message(h.name.clone());
                },
                |n| pb.set_position(n),
            )
            .await?;
            pb.finish();
            println!("Saved {}", saved.display());
        }
        Command::Share {
            files,
            receive,
            out,
            port,
            no_qr,
        } => {
            if files.is_empty() && !receive {
                anyhow::bail!("give files to share, and/or --receive to accept uploads");
            }
            if receive {
                std::fs::create_dir_all(&out)?;
            }
            let share = Share::bind(ShareOptions {
                files,
                receive_dir: receive.then(|| out.clone()),
                port,
            })
            .await
            .with_context(|| format!("cannot start share server on port {port}"))?;

            for f in share.files() {
                println!("Sharing {} ({})", f.name, human_size(f.size));
            }
            if receive {
                println!("Uploads will be saved to {}", out.display());
            }
            println!("\nScan with your phone, or open: {}\n", share.url);
            if !no_qr {
                print_qr(&share.url)?;
                println!();
            }
            println!("Both devices must be on the same network. Press Ctrl+C to stop.");

            let (tx, mut rx) = mpsc::unbounded_channel();
            let server = tokio::spawn(share.run(tx));
            loop {
                tokio::select! {
                    ev = rx.recv() => match ev {
                        Some(ShareEvent::DownloadStarted { name, peer }) => {
                            println!("↓ {} is downloading {name}", peer.ip());
                        }
                        Some(ShareEvent::Received { path, size, peer }) => {
                            println!("↑ Received {} ({}) from {}", path.display(), human_size(size), peer.ip());
                        }
                        Some(ShareEvent::UploadFailed { name, peer, error }) => {
                            eprintln!("✗ Upload of {name} from {} failed: {error}", peer.ip());
                        }
                        None => break,
                    },
                    _ = tokio::signal::ctrl_c() => break,
                }
            }
            server.abort();
            println!("Stopped sharing.");
        }
        Command::Guide => print_guide(),
    }
    Ok(())
}
