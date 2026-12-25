use super::*;

#[test]
fn parse_cli_version_extracts_first_semver_from_real_outputs() {
    assert_eq!(
        parse_cli_version("2.1.303 (Claude Code)"),
        Some(SemVer::new(2, 1, 303))
    );
    assert_eq!(parse_cli_version("1.5.12"), Some(SemVer::new(1, 5, 12)));
    assert_eq!(
        parse_cli_version("codex-cli 0.171.0"),
        Some(SemVer::new(0, 171, 0))
    );
    assert_eq!(
        parse_cli_version("agy v1.5.14-beta.1+abc (extra 9.9.9)"),
        Some(SemVer::new(1, 5, 14))
    );
    assert_eq!(parse_cli_version(""), None);
    assert_eq!(parse_cli_version("no version here"), None);
    assert_eq!(parse_cli_version("1.2"), None);
    assert_eq!(parse_cli_version("1.2.3.4"), None);
    assert_eq!(parse_cli_version("1.two.3"), None);
}

#[test]
fn identifies_cli_backends_and_parses_factual_version_status() {
    assert!(is_cli_backend("claude-code"));
    assert!(is_cli_backend("antigravity"));
    assert!(is_cli_backend("codex-app-server"));
    assert!(!is_cli_backend("gemini"));
    assert!(!is_cli_backend("openai"));

    let detected = CliVersionStatus::from_raw("2.1.303 (Claude Code)\n");
    assert!(detected.is_detected());
    assert_eq!(detected.version_string().as_deref(), Some("2.1.303"));
    assert_eq!(detected.summary(), "CLI 版本=2.1.303");

    let unparseable = CliVersionStatus::from_raw("codex dev build");
    assert!(!unparseable.is_detected());
    assert_eq!(unparseable.version_string(), None);
    assert_eq!(unparseable.summary(), "CLI 版本=无法解析");
    let failed = CliVersionStatus::ProbeFailed {
        error: "private stderr".into(),
    };
    assert_eq!(failed.summary(), "CLI 版本=探测失败");
}

#[cfg(unix)]
#[tokio::test]
async fn version_probe_cache_refreshes_when_binary_changes_on_disk() {
    use std::os::unix::fs::PermissionsExt;

    let root = tempfile::tempdir().unwrap();
    let bin_dir = root.path().join("bin");
    std::fs::create_dir_all(&bin_dir).unwrap();
    let cli = bin_dir.join("agy-stub");
    std::fs::write(&cli, "#!/bin/sh\necho run >> \"$0.count\"\necho 1.5.16\n").unwrap();
    std::fs::set_permissions(&cli, std::fs::Permissions::from_mode(0o755)).unwrap();

    let prepared = super::super::environment::CliEnvironment::new(
        root.path().join("profile"),
        root.path().join("work"),
        vec![],
    )
    .resolve(root.path(), "antigravity")
    .unwrap()
    .prepare(cli.to_str().unwrap(), "antigravity")
    .unwrap();

    let cache = &prepared.version;
    assert!(cache.cached_status().is_none());

    let (first, also_first) = tokio::join!(
        cache.probe_or_refresh(&prepared),
        prepared.version.probe_or_refresh(&prepared)
    );
    assert_eq!(also_first, first);
    assert_eq!(
        std::fs::read_to_string(bin_dir.join("agy-stub.count"))
            .unwrap()
            .lines()
            .count(),
        1
    );
    assert_eq!(first.version_string().as_deref(), Some("1.5.16"));
    assert_eq!(
        cache.cached_status().and_then(|s| s.version_string()),
        Some("1.5.16".into())
    );

    // Atomically replace binary with a new version (different inode/size).
    let updated = root.path().join("bin/agy-stub.new");
    std::fs::write(&updated, "#!/bin/sh\n# upgraded\necho 1.5.18\n").unwrap();
    std::fs::set_permissions(&updated, std::fs::Permissions::from_mode(0o755)).unwrap();
    std::fs::rename(&updated, &cli).unwrap();

    let second = cache.probe_or_refresh(&prepared).await;
    assert_eq!(second.version_string().as_deref(), Some("1.5.18"));
    assert_eq!(
        cache.cached_status().and_then(|s| s.version_string()),
        Some("1.5.18".into())
    );
}
