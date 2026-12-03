//! Browser-based sharing for devices that don't have localshare installed
//! (typically phones). Serves a small web page over HTTP: the phone downloads
//! shared files and/or uploads files, using only its browser.
//!
//! Every route lives under a random token path (`/<token>/...`); anything
//! else is a 404, so other devices on the network can't guess the URL.

use std::ffi::OsString;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, UdpSocket};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use axum::Router;
use axum::body::Body;
use axum::extract::{ConnectInfo, DefaultBodyLimit, Path as UrlPath, Query, State};
use axum::http::{StatusCode, header};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::{get, put};
use futures_util::StreamExt;
use rand::Rng;
use rand::distr::Alphanumeric;
use serde::Deserialize;
use tokio::fs::{File, OpenOptions};
use tokio::io::{AsyncWriteExt, BufWriter};
use tokio::net::TcpListener;
use tokio::sync::mpsc::UnboundedSender;
use tokio_util::io::ReaderStream;

use crate::{CHUNK_SIZE, Error, Result};

/// Default HTTP port for share mode.
pub const DEFAULT_SHARE_PORT: u16 = 53318;
const TOKEN_LEN: usize = 8;

pub struct ShareOptions {
    /// Files offered for download.
    pub files: Vec<PathBuf>,
    /// If set, the page lets the browser upload files into this directory.
    pub receive_dir: Option<PathBuf>,
    /// Port to listen on (0 = any free port).
    pub port: u16,
}

/// Something that happened on the share server, for the frontend to display.
#[derive(Debug, Clone)]
pub enum ShareEvent {
    DownloadStarted {
        name: String,
        peer: SocketAddr,
    },
    Received {
        path: PathBuf,
        size: u64,
        peer: SocketAddr,
    },
    UploadFailed {
        name: String,
        peer: SocketAddr,
        error: String,
    },
}

#[derive(Debug, Clone)]
pub struct SharedFile {
    pub name: String,
    pub path: PathBuf,
    pub size: u64,
}

/// A bound, not-yet-running share server.
pub struct Share {
    listener: TcpListener,
    files: Vec<SharedFile>,
    receive_dir: Option<PathBuf>,
    token: String,
    /// URL to open on the other device.
    pub url: String,
}

impl Share {
    pub async fn bind(opts: ShareOptions) -> Result<Self> {
        if opts.files.is_empty() && opts.receive_dir.is_none() {
            return Err(Error::Protocol(
                "nothing to share and receiving is disabled".into(),
            ));
        }
        let mut files = Vec::with_capacity(opts.files.len());
        for path in opts.files {
            let meta = tokio::fs::metadata(&path).await?;
            if !meta.is_file() {
                return Err(Error::Protocol(format!(
                    "{} is not a regular file (directories are not supported yet)",
                    path.display()
                )));
            }
            let name = path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .ok_or_else(|| Error::Protocol(format!("{} has no file name", path.display())))?;
            files.push(SharedFile {
                name,
                path,
                size: meta.len(),
            });
        }

        let listener = TcpListener::bind((Ipv4Addr::UNSPECIFIED, opts.port)).await?;
        let port = listener.local_addr()?.port();
        let token: String = rand::rng()
            .sample_iter(Alphanumeric)
            .take(TOKEN_LEN)
            .map(char::from)
            .collect();
        let url = format!("http://{}:{port}/{token}", lan_ip());
        Ok(Self {
            listener,
            files,
            receive_dir: opts.receive_dir,
            token,
            url,
        })
    }

    pub fn token(&self) -> &str {
        &self.token
    }

    pub fn local_addr(&self) -> Result<SocketAddr> {
        Ok(self.listener.local_addr()?)
    }

    pub fn files(&self) -> &[SharedFile] {
        &self.files
    }

    /// Serve until the future is dropped or the listener fails.
    pub async fn run(self, events: UnboundedSender<ShareEvent>) -> Result<()> {
        let t = &self.token;
        let state = Arc::new(AppState {
            files: self.files,
            receive_dir: self.receive_dir,
            token: self.token.clone(),
            events,
        });
        let app = Router::new()
            .route(&format!("/{t}"), get(index))
            .route(&format!("/{t}/"), get(index))
            .route(&format!("/{t}/files/{{idx}}"), get(download))
            .route(
                &format!("/{t}/upload"),
                put(upload).layer(DefaultBodyLimit::disable()),
            )
            .with_state(state);
        axum::serve(
            self.listener,
            app.into_make_service_with_connect_info::<SocketAddr>(),
        )
        .await?;
        Ok(())
    }
}

/// Best-effort LAN IPv4 address of this machine. Connecting a UDP socket sends
/// no packets; it only makes the OS pick the outgoing interface.
pub fn lan_ip() -> IpAddr {
    UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0))
        .and_then(|s| {
            s.connect((Ipv4Addr::new(10, 254, 254, 254), 1))?;
            s.local_addr()
        })
        .map(|a| a.ip())
        .unwrap_or(IpAddr::V4(Ipv4Addr::LOCALHOST))
}

struct AppState {
    files: Vec<SharedFile>,
    receive_dir: Option<PathBuf>,
    token: String,
    events: UnboundedSender<ShareEvent>,
}

async fn index(State(st): State<Arc<AppState>>) -> Html<String> {
    Html(render_page(&st))
}

async fn download(
    State(st): State<Arc<AppState>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    UrlPath(idx): UrlPath<usize>,
) -> Response {
    let Some(f) = st.files.get(idx) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let file = match File::open(&f.path).await {
        Ok(file) => file,
        Err(e) => return (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    };
    let len = match file.metadata().await {
        Ok(m) => m.len(),
        Err(e) => return (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    };
    let _ = st.events.send(ShareEvent::DownloadStarted {
        name: f.name.clone(),
        peer,
    });
    Response::builder()
        .header(header::CONTENT_TYPE, "application/octet-stream")
        .header(header::CONTENT_LENGTH, len)
        .header(header::CONTENT_DISPOSITION, content_disposition(&f.name))
        .body(Body::from_stream(ReaderStream::with_capacity(
            file, CHUNK_SIZE,
        )))
        .expect("valid response")
}

#[derive(Deserialize)]
struct UploadQuery {
    name: String,
}

async fn upload(
    State(st): State<Arc<AppState>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    Query(q): Query<UploadQuery>,
    body: Body,
) -> Response {
    let Some(dir) = &st.receive_dir else {
        return (StatusCode::FORBIDDEN, "receiving is disabled").into_response();
    };
    let Some(name) = sanitize_name(&q.name) else {
        return (StatusCode::BAD_REQUEST, "invalid file name").into_response();
    };
    match save_upload(dir, &name, body).await {
        Ok((path, size)) => {
            let _ = st.events.send(ShareEvent::Received { path, size, peer });
            StatusCode::OK.into_response()
        }
        Err(e) => {
            let error = e.to_string();
            let _ = st.events.send(ShareEvent::UploadFailed {
                name,
                peer,
                error: error.clone(),
            });
            (StatusCode::INTERNAL_SERVER_ERROR, error).into_response()
        }
    }
}

/// Stream the body into `<dest>.part`, then rename. Never overwrites an
/// existing file: picks `name (1).ext`, `name (2).ext`, ... instead.
async fn save_upload(dir: &Path, name: &str, body: Body) -> Result<(PathBuf, u64)> {
    let dest = unique_path(dir, name);
    let partial = part_path(&dest);
    let file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&partial)
        .await?;
    let mut out = BufWriter::with_capacity(CHUNK_SIZE, file);
    let mut stream = body.into_data_stream();
    let mut size = 0u64;
    let result: Result<()> = async {
        while let Some(chunk) = stream.next().await {
            let chunk = chunk.map_err(|e| Error::Protocol(format!("upload interrupted: {e}")))?;
            out.write_all(&chunk).await?;
            size += chunk.len() as u64;
        }
        out.flush().await?;
        Ok(())
    }
    .await;
    drop(out);
    if let Err(e) = result {
        let _ = tokio::fs::remove_file(&partial).await;
        return Err(e);
    }
    tokio::fs::rename(&partial, &dest).await?;
    Ok((dest, size))
}

/// Keep only the final path component of a browser-supplied name, accepting
/// both `/` and `\` separators. Rejects empty, `.` and `..`.
fn sanitize_name(raw: &str) -> Option<String> {
    let name = raw.rsplit(['/', '\\']).next()?.trim();
    if name.is_empty() || name == "." || name == ".." || name.contains('\0') {
        return None;
    }
    Some(name.to_owned())
}

fn part_path(p: &Path) -> PathBuf {
    let mut s = OsString::from(p.as_os_str());
    s.push(".part");
    PathBuf::from(s)
}

fn unique_path(dir: &Path, name: &str) -> PathBuf {
    let free = |p: &Path| !p.exists() && !part_path(p).exists();
    let first = dir.join(name);
    if free(&first) {
        return first;
    }
    let (stem, ext) = match name.rfind('.') {
        Some(i) if i > 0 => name.split_at(i),
        _ => (name, ""),
    };
    (1..)
        .map(|n| dir.join(format!("{stem} ({n}){ext}")))
        .find(|p| free(p))
        .expect("unbounded search")
}

fn content_disposition(name: &str) -> String {
    let ascii: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_graphic() && c != '"' && c != '\\' || c == ' ' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let mut encoded = String::new();
    for b in name.bytes() {
        if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
            encoded.push(b as char);
        } else {
            encoded.push_str(&format!("%{b:02X}"));
        }
    }
    format!("attachment; filename=\"{ascii}\"; filename*=UTF-8''{encoded}")
}

fn escape_html(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

pub fn human_size(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut v = bytes as f64;
    let mut u = 0;
    while v >= 1024.0 && u < UNITS.len() - 1 {
        v /= 1024.0;
        u += 1;
    }
    if u == 0 {
        format!("{bytes} B")
    } else {
        format!("{v:.1} {}", UNITS[u])
    }
}

fn render_page(st: &AppState) -> String {
    let t = &st.token;
    let mut files_html = String::new();
    if !st.files.is_empty() {
        files_html.push_str("<h2>Download</h2><ul class=files>");
        for (i, f) in st.files.iter().enumerate() {
            files_html.push_str(&format!(
                "<li><a href=\"/{t}/files/{i}\" download=\"{n}\">{n}</a><span>{s}</span></li>",
                n = escape_html(&f.name),
                s = human_size(f.size),
            ));
        }
        files_html.push_str("</ul>");
    }
    let upload_html = if st.receive_dir.is_some() {
        format!(
            r#"<h2>Send to this computer</h2>
<label class=pick>Choose files<input id=pick type=file multiple hidden></label>
<ul id=uploads class=files></ul>
<script>
const up = "/{t}/upload";
const list = document.getElementById('uploads');
document.getElementById('pick').addEventListener('change', async (e) => {{
  for (const f of e.target.files) await send(f);
  e.target.value = '';
}});
function send(f) {{
  return new Promise((done) => {{
    const li = document.createElement('li');
    const label = document.createElement('div');
    label.textContent = f.name;
    const bar = document.createElement('progress');
    bar.max = f.size || 1; bar.value = 0;
    const st = document.createElement('span');
    li.append(label, bar, st); list.prepend(li);
    const x = new XMLHttpRequest();
    x.open('PUT', up + '?name=' + encodeURIComponent(f.name));
    x.upload.onprogress = (ev) => {{ bar.value = ev.loaded; st.textContent = Math.round(100 * ev.loaded / (f.size || 1)) + '%'; }};
    x.onload = () => {{ st.textContent = x.status === 200 ? 'Sent ✓' : 'Failed: ' + x.responseText; bar.value = bar.max; done(); }};
    x.onerror = () => {{ st.textContent = 'Failed: connection lost'; done(); }};
    x.send(f);
  }});
}}
</script>"#
        )
    } else {
        String::new()
    };
    format!(
        r#"<!DOCTYPE html>
<html lang=en><head><meta charset=utf-8>
<meta name=viewport content="width=device-width, initial-scale=1">
<title>localshare</title>
<style>
:root {{ color-scheme: light dark; font-family: system-ui, sans-serif; }}
body {{ max-width: 40rem; margin: 0 auto; padding: 1.25rem; }}
h1 {{ font-size: 1.4rem; }} h2 {{ font-size: 1.1rem; margin-top: 2rem; }}
.files {{ list-style: none; padding: 0; }}
.files li {{ display: flex; flex-wrap: wrap; gap: .5rem; align-items: center; justify-content: space-between;
  padding: .9rem; border: 1px solid #8884; border-radius: .6rem; margin-bottom: .6rem; word-break: break-all; }}
.files a {{ font-weight: 600; font-size: 1.05rem; }}
.files span {{ opacity: .7; white-space: nowrap; }}
.files progress {{ width: 100%; }}
.pick {{ display: block; text-align: center; padding: 1.1rem; border-radius: .6rem;
  background: #2563eb; color: white; font-weight: 600; cursor: pointer; }}
</style></head>
<body><h1>localshare</h1>{files_html}{upload_html}</body></html>"#
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitizes_names() {
        assert_eq!(sanitize_name("photo.jpg").as_deref(), Some("photo.jpg"));
        assert_eq!(sanitize_name("../../etc/passwd").as_deref(), Some("passwd"));
        assert_eq!(
            sanitize_name("C:\\Users\\x\\a.txt").as_deref(),
            Some("a.txt")
        );
        assert_eq!(sanitize_name(".."), None);
        assert_eq!(sanitize_name("dir/"), None);
        assert_eq!(sanitize_name(""), None);
    }

    #[test]
    fn disposition_is_header_safe() {
        let d = content_disposition("my \"file\" é.txt");
        assert!(d.is_ascii());
        assert!(d.contains("filename*=UTF-8''my%20%22file%22%20%C3%A9.txt"));
    }

    #[test]
    fn sizes() {
        assert_eq!(human_size(512), "512 B");
        assert_eq!(human_size(1536), "1.5 KB");
    }
}
