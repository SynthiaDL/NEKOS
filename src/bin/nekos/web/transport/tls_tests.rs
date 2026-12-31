use super::*;

#[tokio::test]
async fn wifi_never_creates_a_root_or_replaces_a_non_file() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path().join("missing");
    assert!(for_wifi(&dir, Ipv4Addr::new(10, 0, 0, 1)).await.is_err());
    assert!(!dir.exists());
    assert!(certificate_file_exists(temp.path()).is_err());
}

#[test]
fn openssl_lookup_prefers_path_and_falls_back_to_git_for_windows() {
    let temp = tempfile::tempdir().unwrap();
    let program_files = std::path::absolute(temp.path()).unwrap();
    let git_openssl = program_files
        .join("Git")
        .join("usr")
        .join("bin")
        .join("openssl.exe");
    fs::create_dir_all(git_openssl.parent().unwrap()).unwrap();
    fs::write(&git_openssl, b"").unwrap();

    let path_openssl = program_files.join("custom-openssl.exe");
    let chosen = resolve_openssl_with_fallback(
        Ok(Command::new(&path_openssl)),
        Some(program_files.as_os_str()),
    )
    .unwrap();
    assert_eq!(chosen.as_std().get_program(), path_openssl.as_os_str());

    let fallback = resolve_openssl_with_fallback(
        Err(anyhow::anyhow!("missing on PATH")),
        Some(program_files.as_os_str()),
    )
    .unwrap();
    assert_eq!(fallback.as_std().get_program(), git_openssl.as_os_str());

    assert!(resolve_openssl_with_fallback(Err(anyhow::anyhow!("missing on PATH")), None).is_err());
    assert!(
        resolve_openssl_with_fallback(
            Err(anyhow::anyhow!("missing on PATH")),
            Some(std::ffi::OsStr::new("relative-program-files")),
        )
        .is_err()
    );

    fs::remove_file(&git_openssl).unwrap();
    fs::create_dir(&git_openssl).unwrap();
    assert!(
        resolve_openssl_with_fallback(
            Err(anyhow::anyhow!("missing on PATH")),
            Some(program_files.as_os_str()),
        )
        .is_err()
    );
}

#[test]
fn minimal_openssl_config_is_readable_and_cleaned_up_on_drop() {
    let config = write_minimal_openssl_config().unwrap();
    let path = config.path().to_path_buf();
    assert!(path.is_file());
    assert_eq!(
        fs::read_to_string(&path).unwrap(),
        "[req]\ndistinguished_name = dn\n\n[dn]\n"
    );
    drop(config);
    assert!(!path.exists());
}

#[tokio::test]
#[ignore = "requires OpenSSL 3 and the platform web-cert script"]
async fn wifi_renews_only_the_leaf_and_preserves_it_on_failure() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path().join("test tls");
    #[cfg(windows)]
    let status = Command::new("powershell.exe")
        .args(["-NoProfile", "-ExecutionPolicy", "RemoteSigned", "-File"])
        .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("scripts/web-cert.ps1"))
        .args(["-Address", "127.0.0.1", "-Directory"])
        .arg(&dir)
        .arg("-OpenSSL")
        .arg(openssl().unwrap().as_std().get_program())
        .status()
        .await
        .unwrap();
    #[cfg(unix)]
    let status = Command::new("bash")
        .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("scripts/web-cert.sh"))
        .arg("127.0.0.1")
        .arg(&dir)
        .status()
        .await
        .unwrap();
    assert!(status.success());
    let server = dir.join("server.pem");
    let root_key = dir.join("root-key.pem");
    let read = |name: &str| fs::read(dir.join(name)).unwrap();
    let unchanged = || ["root.crt", "root-key.pem", "server-key.pem"].map(read);
    let keys = unchanged();
    let before = read("server.pem");
    let first = Ipv4Addr::new(10, 0, 0, 253);
    let second = Ipv4Addr::new(192, 168, 1, 84);
    for_wifi(&dir, first).await.unwrap();
    assert!(matches_ip(&dir, &server, first).await.unwrap());
    assert!(
        !matches_ip(&dir, &server, Ipv4Addr::LOCALHOST)
            .await
            .unwrap()
    );
    let renewed = read("server.pem");
    assert_ne!(before, renewed);
    assert_eq!(unchanged(), keys);

    fs::remove_file(&root_key).unwrap();
    for_wifi(&dir, first).await.unwrap();
    assert_eq!(read("server.pem"), renewed);
    assert!(
        for_wifi(&dir, second)
            .await
            .err()
            .unwrap()
            .to_string()
            .contains("root-key.pem")
    );
    fs::write(&root_key, &keys[2]).unwrap();
    assert!(for_wifi(&dir, second).await.is_err());
    assert_eq!(read("server.pem"), renewed);

    fs::write(&root_key, &keys[1]).unwrap();
    fs::remove_file(&server).unwrap();
    for_wifi(&dir, second).await.unwrap();
    assert!(matches_ip(&dir, &server, second).await.unwrap());
    assert_eq!(unchanged(), keys);
}
