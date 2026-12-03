use localshare_core::{receive_one, send_file};
use tokio::net::TcpListener;

#[tokio::test]
async fn send_and_receive_file() {
    let src_dir = std::env::temp_dir().join(format!("ls-src-{}", std::process::id()));
    let dst_dir = std::env::temp_dir().join(format!("ls-dst-{}", std::process::id()));
    std::fs::create_dir_all(&src_dir).unwrap();
    std::fs::create_dir_all(&dst_dir).unwrap();

    // Spans several chunks plus a partial one.
    let data: Vec<u8> = (0..3 * 1024 * 1024 + 123)
        .map(|i| (i % 251) as u8)
        .collect();
    let src = src_dir.join("data.bin");
    std::fs::write(&src, &data).unwrap();

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();

    let dst = dst_dir.clone();
    let recv = tokio::spawn(async move { receive_one(&listener, &dst, |_| {}, |_| {}).await });
    send_file(addr, &src, |_| {}).await.unwrap();
    let saved = recv.await.unwrap().unwrap();

    assert_eq!(std::fs::read(saved).unwrap(), data);
    std::fs::remove_dir_all(&src_dir).ok();
    std::fs::remove_dir_all(&dst_dir).ok();
}
