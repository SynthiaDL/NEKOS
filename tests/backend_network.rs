use nekos_inference::backends::http::NetworkSettings;

#[test]
fn explicit_proxy_changes_identity_and_redacts_credentials() {
    let direct = NetworkSettings::new(None).unwrap();
    let proxy = NetworkSettings::new(Some("http://user:secret@localhost:8080")).unwrap();
    assert_ne!(direct.identity(), proxy.identity());
    assert!(!format!("{proxy:?} {}", proxy.summary()).contains("secret"));
    let error = NetworkSettings::new(Some("://user:secret")).unwrap_err();
    assert!(!error.to_string().contains("secret"));
}
