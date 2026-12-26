use super::*;
use std::io::ErrorKind;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

const H2_PREFACE_AND_SETTINGS: &[u8] =
    b"PRI * HTTP/2.0\r\n\r\nSM\r\n\r\n\x00\x00\x00\x04\x00\x00\x00\x00\x00";
const H2_SETTINGS_ACK: &[u8] = b"\x00\x00\x00\x04\x01\x00\x00\x00\x00";
// Stream 1 HEADERS (END_STREAM | END_HEADERS): GET https://localhost/
const H2_GET_ROOT_HEADERS: &[u8] =
    b"\x00\x00\x0e\x01\x05\x00\x00\x00\x01\x82\x87\x84\x01\x09localhost";

async fn read_h2_stream_body(client: &mut tokio::io::DuplexStream) -> Vec<u8> {
    let mut body = Vec::new();
    loop {
        let mut header = [0u8; 9];
        client.read_exact(&mut header).await.unwrap();
        let len = ((header[0] as usize) << 16) | ((header[1] as usize) << 8) | header[2] as usize;
        let frame_type = header[3];
        let flags = header[4];
        let mut payload = vec![0u8; len];
        client.read_exact(&mut payload).await.unwrap();
        match frame_type {
            0x04 if (flags & 0x01) == 0 => {
                client.write_all(H2_SETTINGS_ACK).await.unwrap();
            }
            0x00 => {
                body.extend_from_slice(&payload);
                if (flags & 0x01) != 0 {
                    return body;
                }
            }
            _ => {}
        }
    }
}

#[test]
fn transient_accept_errors_are_classified() {
    assert!(is_transient_accept_error(ErrorKind::ConnectionReset));
    assert!(is_transient_accept_error(ErrorKind::ConnectionAborted));
    assert!(is_transient_accept_error(ErrorKind::Interrupted));
    assert!(!is_transient_accept_error(ErrorKind::PermissionDenied));
}

#[tokio::test]
async fn bind_rejects_public_ip_zero_port_and_missing_certs() {
    let dir = tempfile::tempdir().unwrap();
    assert!(
        Service::bind("8.8.8.8:8443".parse().unwrap(), dir.path())
            .await
            .is_err()
    );
    assert!(
        Service::bind("127.0.0.1:0".parse().unwrap(), dir.path())
            .await
            .is_err()
    );
    assert!(
        Service::bind("127.0.0.1:18444".parse().unwrap(), dir.path())
            .await
            .is_err()
    );
}

#[tokio::test(start_paused = true)]
async fn http2_closes_stalled_connection_when_first_headers_never_arrive() {
    for payload in [&[][..], H2_PREFACE_AND_SETTINGS] {
        let (mut client, server) = tokio::io::duplex(4096);
        let task = tokio::spawn(serve_http2(
            server,
            TowerToHyperService::new(Router::new()),
            Duration::from_secs(10),
        ));
        if !payload.is_empty() {
            client.write_all(payload).await.unwrap();
        }
        tokio::time::advance(Duration::from_secs(9)).await;
        tokio::task::yield_now().await;
        assert!(!task.is_finished());

        tokio::time::advance(Duration::from_secs(2)).await;
        assert!(task.await.unwrap().is_ok());

        let mut remaining = Vec::new();
        client.read_to_end(&mut remaining).await.unwrap();
    }
}

#[tokio::test(start_paused = true)]
async fn http2_keeps_connection_alive_past_header_timeout_after_first_request() {
    let started = Arc::new(Notify::new());
    let release = Arc::new(Notify::new());
    let router = Router::new().route(
        "/",
        axum::routing::get({
            let started = started.clone();
            let release = release.clone();
            move || async move {
                started.notify_one();
                release.notified().await;
                "ok"
            }
        }),
    );
    let (mut client, server) = tokio::io::duplex(4096);
    let task = tokio::spawn(serve_http2(
        server,
        TowerToHyperService::new(router),
        Duration::from_secs(10),
    ));

    client.write_all(H2_PREFACE_AND_SETTINGS).await.unwrap();
    client.write_all(H2_GET_ROOT_HEADERS).await.unwrap();
    started.notified().await;

    // Exceed header_timeout (10s) without hitting keep_alive_interval (30s).
    tokio::time::advance(Duration::from_secs(15)).await;
    tokio::task::yield_now().await;
    assert!(!task.is_finished());

    release.notify_one();
    assert_eq!(read_h2_stream_body(&mut client).await, b"ok");
    drop(client);
    assert!(task.await.unwrap().is_ok());
}

#[tokio::test(start_paused = true)]
async fn http1_serves_request_and_closes_stalled_headers() {
    let router = Router::new().route("/", axum::routing::get(|| async { "ok" }));
    let (mut client, server) = tokio::io::duplex(4096);
    let task = tokio::spawn(serve_http1(
        server,
        TowerToHyperService::new(router.clone()),
        Duration::from_secs(10),
    ));
    client
        .write_all(b"GET / HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")
        .await
        .unwrap();
    let mut response = String::new();
    client.read_to_string(&mut response).await.unwrap();
    assert!(response.starts_with("HTTP/1.1 200 OK\r\n"));
    assert!(response.ends_with("\r\n\r\nok"));
    assert!(task.await.unwrap().is_ok());

    let (mut client, server) = tokio::io::duplex(4096);
    let task = tokio::spawn(serve_http1(
        server,
        TowerToHyperService::new(router),
        Duration::from_secs(10),
    ));
    client.write_all(b"GET / HTTP/1.1\r\n").await.unwrap();
    tokio::time::advance(Duration::from_secs(9)).await;
    tokio::task::yield_now().await;
    assert!(!task.is_finished());

    tokio::time::advance(Duration::from_secs(2)).await;
    assert!(task.await.unwrap().is_err());
    let mut remaining = Vec::new();
    client.read_to_end(&mut remaining).await.unwrap();
}
