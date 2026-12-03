//! End-to-end tests for share mode using raw HTTP/1.1 over TCP.

use std::path::PathBuf;

use localshare_core::share::{Share, ShareEvent, ShareOptions};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::sync::mpsc;

fn tmp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("ls-share-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// Send a raw request, return (status code, body).
async fn http(port: u16, head: &str, body: &[u8]) -> (u16, Vec<u8>) {
    let mut s = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
    s.write_all(head.as_bytes()).await.unwrap();
    s.write_all(body).await.unwrap();
    let mut resp = Vec::new();
    s.read_to_end(&mut resp).await.unwrap();
    let split = resp.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
    let status = std::str::from_utf8(&resp[9..12]).unwrap().parse().unwrap();
    (status, resp[split + 4..].to_vec())
}

#[tokio::test]
async fn download_upload_and_token_guard() {
    let src = tmp("src");
    let inbox = tmp("inbox");
    let data: Vec<u8> = (0..2 * 1024 * 1024 + 7).map(|i| (i % 253) as u8).collect();
    std::fs::write(src.join("clip.mp4"), &data).unwrap();

    let share = Share::bind(ShareOptions {
        files: vec![src.join("clip.mp4")],
        receive_dir: Some(inbox.clone()),
        port: 0,
    })
    .await
    .unwrap();
    let port = share.local_addr().unwrap().port();
    let token = share.token().to_owned();
    let (tx, mut rx) = mpsc::unbounded_channel();
    tokio::spawn(share.run(tx));

    // Page lists the file.
    let (st, page) = http(
        port,
        &format!("GET /{token} HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n"),
        b"",
    )
    .await;
    assert_eq!(st, 200);
    assert!(String::from_utf8_lossy(&page).contains("clip.mp4"));

    // Wrong token is a 404.
    let (st, _) = http(
        port,
        "GET /wrongtok HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n",
        b"",
    )
    .await;
    assert_eq!(st, 404);

    // Download returns exact bytes.
    let (st, body) = http(
        port,
        &format!("GET /{token}/files/0 HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n"),
        b"",
    )
    .await;
    assert_eq!(st, 200);
    assert_eq!(body, data);
    assert!(matches!(
        rx.recv().await,
        Some(ShareEvent::DownloadStarted { .. })
    ));

    // Upload with a path-traversal name lands safely in the inbox, twice -> no overwrite.
    for _ in 0..2 {
        let head = format!(
            "PUT /{token}/upload?name=..%2F..%2Fevil.bin HTTP/1.1\r\nHost: x\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            data.len()
        );
        let (st, _) = http(port, &head, &data).await;
        assert_eq!(st, 200);
        assert!(matches!(rx.recv().await, Some(ShareEvent::Received { .. })));
    }
    assert_eq!(std::fs::read(inbox.join("evil.bin")).unwrap(), data);
    assert_eq!(std::fs::read(inbox.join("evil (1).bin")).unwrap(), data);
    assert!(!inbox.parent().unwrap().join("evil.bin").exists());

    std::fs::remove_dir_all(&src).ok();
    std::fs::remove_dir_all(&inbox).ok();
}
