use super::*;
use std::io::ErrorKind;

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
