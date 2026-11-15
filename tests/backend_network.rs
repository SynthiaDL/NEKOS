use nekos::inference::backends::http::{NetworkSettings, OpenAiClient};
use nekos::inference::types::{CallOptions, StructuredClient, StructuredRequest};
use std::{
    io::{Read, Write},
    sync::Arc,
    time::Duration,
};

fn server() -> (u16, std::thread::JoinHandle<()>) {
    let cert = rustls::pki_types::CertificateDer::from(
        include_bytes!("fixtures/backend-tls/server.der").to_vec(),
    );
    let key = rustls::pki_types::PrivatePkcs8KeyDer::from(
        include_bytes!("fixtures/backend-tls/server-key.der").to_vec(),
    );
    let config = rustls::ServerConfig::builder_with_provider(Arc::new(
        rustls::crypto::ring::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .unwrap()
    .with_no_client_auth()
    .with_single_cert(vec![cert], key.into())
    .unwrap();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    listener.set_nonblocking(true).unwrap();
    let worker = std::thread::spawn(move || {
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        let mut socket = loop {
            match listener.accept() {
                Ok((socket, _)) => break socket,
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                    assert!(std::time::Instant::now() < deadline);
                    std::thread::sleep(Duration::from_millis(10));
                }
                Err(error) => panic!("{error}"),
            }
        };
        socket
            .set_read_timeout(Some(Duration::from_secs(3)))
            .unwrap();
        socket
            .set_write_timeout(Some(Duration::from_secs(3)))
            .unwrap();
        let mut connection = rustls::ServerConnection::new(Arc::new(config)).unwrap();
        let mut stream = rustls::Stream::new(&mut connection, &mut socket);
        let mut buf = [0; 16384];
        if stream.read(&mut buf).is_err() {
            return;
        } // Expected for rejected certificates.
        let body = r#"{"status":"completed","output":[{"type":"message","content":[{"type":"output_text","text":"{\"ok\":true}"}]}],"usage":{"input_tokens":1,"output_tokens":1,"total_tokens":2}}"#;
        let _ = write!(
            stream,
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            body.len(),
            body
        );
        let _ = stream.flush();
    });
    (port, worker)
}

#[tokio::test]
async fn explicit_ca_trust_does_not_disable_hostname_validation() {
    let ca = std::path::Path::new("tests/fixtures/backend-tls/ca.pem");
    for (custom, host, success) in [
        (false, "localhost", false),
        (true, "localhost", true),
        (true, "127.0.0.1", false),
    ] {
        let (port, worker) = server();
        let client = OpenAiClient::new(
            "test-key".into(),
            &format!("https://{host}:{port}"),
            "model".into(),
            1,
            "none".into(),
            NetworkSettings::new(None, custom.then_some(ca)).unwrap(),
        )
        .unwrap();
        let result=client.complete(StructuredRequest { name:"tls-test".into(), instructions:"test".into(), developer_instructions:String::new(), input:"test".into(), logical_context:None, schema:serde_json::json!({"type":"object","properties":{"ok":{"type":"boolean"}},"required":["ok"],"additionalProperties":false}), options:CallOptions::default() }).await;
        worker.join().unwrap();
        assert_eq!(
            result.is_ok(),
            success,
            "{host}, custom={custom}: {result:?}"
        );
    }
}

#[test]
fn network_identity_tracks_ca_contents_and_diagnostics_redact_proxy_credentials() {
    let plain = NetworkSettings::new(None, None).unwrap();
    let custom = NetworkSettings::new(
        None,
        Some(std::path::Path::new("tests/fixtures/backend-tls/ca.pem")),
    )
    .unwrap();
    assert_ne!(plain.identity(), custom.identity());
    let proxy = NetworkSettings::new(Some("http://user:secret@localhost:8080"), None).unwrap();
    assert!(!format!("{proxy:?} {}", proxy.summary()).contains("secret"));
    assert!(NetworkSettings::new(Some("://user:secret"), None).is_err());
}

#[test]
fn ca_file_content_changes_identity_even_at_the_same_path() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("ca.pem");
    let pem = include_bytes!("fixtures/backend-tls/ca.pem");
    std::fs::write(&path, pem).unwrap();
    let first = NetworkSettings::new(None, Some(&path)).unwrap();
    std::fs::write(&path, [pem.as_slice(), b"\n"].concat()).unwrap();
    let second = NetworkSettings::new(None, Some(&path)).unwrap();
    assert_ne!(first.identity(), second.identity());
    std::fs::write(&path, "not a certificate").unwrap();
    assert!(NetworkSettings::new(None, Some(&path)).is_err());
}
