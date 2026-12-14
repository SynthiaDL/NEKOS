use super::*;

fn dummy_binary(root: &Path) -> String {
    let bin_dir = root.join("bin");
    std::fs::create_dir_all(&bin_dir).unwrap();
    let path = bin_dir.join("dummy-cli.exe");
    std::fs::write(&path, "dummy").unwrap();
    path.to_str().unwrap().to_string()
}

fn settings(root: &Path) -> CliEnvironment {
    CliEnvironment::new(root.join("profile"), root.join("work"), vec![])
}

fn resolve_and_prepare(
    env: CliEnvironment,
    binary: &str,
    backend: &str,
) -> Result<PreparedEnvironment> {
    env.resolve(Path::new("."), backend)?
        .prepare(binary, backend)
}

#[test]
fn startup_path_filters_relative_entries_and_preserves_program_precedence() {
    let first = tempfile::tempdir().unwrap();
    let second = tempfile::tempdir().unwrap();
    let filename = format!("nekos-test-cli{}", std::env::consts::EXE_SUFFIX);
    for directory in [first.path(), second.path()] {
        let dest = directory.join(&filename);
        std::fs::write(&dest, "stub").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(dest, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
    }
    for (a, b) in [(first.path(), second.path()), (second.path(), first.path())] {
        let raw = std::env::join_paths([Path::new(""), a, Path::new("relative"), b]).unwrap();
        let path = backend_path(&raw).unwrap();
        assert_eq!(std::env::split_paths(&path).collect::<Vec<_>>(), [a, b]);
        assert_eq!(
            resolve_binary("nekos-test-cli", &path).unwrap(),
            a.join(&filename)
        );
        let error = resolve_binary("missing-cli", &path).unwrap_err();
        assert!(error.to_string().contains("NEKOS startup PATH"));
    }
}

#[test]
fn profile_identity_persists_and_environments_are_separate() {
    let root = tempfile::tempdir().unwrap();
    let binary = dummy_binary(root.path());
    let config = settings(root.path())
        .resolve(Path::new("."), "claude-code")
        .unwrap();
    let first = config.prepare(&binary, "claude-code").unwrap();
    let second = config.prepare(&binary, "claude-code").unwrap();
    assert_eq!(first.identity(), second.identity());
    let other = tempfile::tempdir().unwrap();
    let other_binary = dummy_binary(other.path());
    assert_ne!(
        first.identity(),
        resolve_and_prepare(settings(other.path()), &other_binary, "claude-code")
            .unwrap()
            .identity()
    );
    let command = first.command().unwrap();
    let environment: std::collections::BTreeMap<_, _> = command.as_std().get_envs().collect();
    assert_eq!(
        environment[std::ffi::OsStr::new("HOME")].unwrap(),
        root.path().join("profile/home")
    );
    assert!(!environment.contains_key(std::ffi::OsStr::new("OPENAI_API_KEY")));
    assert_eq!(command.as_std().get_current_dir(), Some(first.work_dir()));
}

#[test]
fn rejects_project_ancestors_and_overlapping_directories() {
    let root = tempfile::tempdir().unwrap();
    let binary = dummy_binary(root.path());

    // Non-VCS personal directories (.claude/.codex/.gemini) and plain
    // instruction files without a VCS root are allowed under $HOME-like roots.
    std::fs::create_dir_all(root.path().join(".claude")).unwrap();
    std::fs::write(root.path().join(".claude/settings.json"), "{}").unwrap();
    std::fs::create_dir_all(root.path().join(".codex")).unwrap();
    std::fs::write(root.path().join(".codex/config.toml"), "").unwrap();
    std::fs::create_dir_all(root.path().join(".gemini")).unwrap();
    std::fs::write(root.path().join(".gemini/settings.json"), "{}").unwrap();
    std::fs::write(root.path().join("AGENTS.md"), "home note").unwrap();
    std::fs::write(root.path().join("CLAUDE.md"), "home note").unwrap();
    for backend in ["codex-app-server", "antigravity", "claude-code"] {
        assert!(
            resolve_and_prepare(settings(root.path()), &binary, backend).is_ok(),
            "{backend} should allow non-VCS home-style markers"
        );
    }

    // .claude/skills is conservatively rejected for claude-code, allowed for others.
    std::fs::create_dir_all(root.path().join(".claude/skills")).unwrap();
    assert!(resolve_and_prepare(settings(root.path()), &binary, "claude-code").is_err());
    assert!(resolve_and_prepare(settings(root.path()), &binary, "antigravity").is_ok());
    assert!(resolve_and_prepare(settings(root.path()), &binary, "codex-app-server").is_ok());
    std::fs::remove_dir_all(root.path().join(".claude/skills")).unwrap();

    // Antigravity-specific unbounded config / VCS markers.
    for marker in [".codeium.yaml", ".hg", ".jj"] {
        let marker_path = root.path().join(marker);
        std::fs::write(&marker_path, "canary").unwrap();
        assert!(
            resolve_and_prepare(settings(root.path()), &binary, "antigravity").is_err(),
            "antigravity must reject ancestor {marker}"
        );
        assert!(
            resolve_and_prepare(settings(root.path()), &binary, "codex-app-server").is_ok(),
            "codex-app-server should ignore antigravity marker {marker}"
        );
        std::fs::remove_file(&marker_path).unwrap();
    }

    // .git is rejected for every CLI backend.
    std::fs::create_dir_all(root.path().join(".git")).unwrap();
    for backend in ["codex-app-server", "antigravity", "claude-code"] {
        assert!(
            resolve_and_prepare(settings(root.path()), &binary, backend).is_err(),
            "{backend} must reject ancestor .git"
        );
    }
    std::fs::remove_dir_all(root.path().join(".git")).unwrap();

    let config = CliEnvironment::new(
        root.path().join("profile"),
        root.path().join("profile/work"),
        vec![],
    );
    assert!(config.resolve(Path::new("."), "claude-code").is_err());
}

#[cfg(unix)]
#[test]
fn rejects_symlinked_profiles() {
    let root = tempfile::tempdir().unwrap();
    let binary = dummy_binary(root.path());
    let outside = tempfile::tempdir().unwrap();
    std::os::unix::fs::symlink(outside.path(), root.path().join("profile")).unwrap();
    assert!(resolve_and_prepare(settings(root.path()), &binary, "claude-code").is_err());
}

#[cfg(unix)]
#[test]
fn rejects_symlinked_intermediate_directories_and_creates_private_ancestors() {
    use std::os::unix::fs::PermissionsExt;

    let root = tempfile::tempdir().unwrap();
    let binary = dummy_binary(root.path());
    let outside = tempfile::tempdir().unwrap();

    // 1. Symlinked intermediate directory inside profile_dir must be rejected before creating children.
    let profile = root.path().join("profile");
    let work = root.path().join("work");
    private_directory_root(&profile).unwrap();
    std::os::unix::fs::symlink(outside.path(), profile.join("home")).unwrap();
    assert!(private_directory_under(&profile, "home/.codex").is_err());
    assert!(!outside.path().join(".codex").exists());
    let env = CliEnvironment::new(profile, work, vec![])
        .resolve(root.path(), "codex-app-server")
        .unwrap();
    assert!(env.prepare(&binary, "codex-app-server").is_err());
    assert!(!outside.path().join(".codex").exists());

    // 2. Symlinked intermediate directory inside managed work_dir must be rejected.
    let clean = tempfile::tempdir().unwrap();
    let clean_bin = dummy_binary(clean.path());
    let prepared = resolve_and_prepare(settings(clean.path()), &clean_bin, "claude-code")
        .unwrap();
    let mid_link = prepared.work_dir().join("mid");
    std::os::unix::fs::symlink(outside.path(), &mid_link).unwrap();
    assert!(
        prepared
            .ensure_managed_subdir(&mid_link.join("leaf"))
            .is_err()
    );
    assert!(!outside.path().join("leaf").exists());

    // 3. Newly created nested root components must all be private (0o700).
    let nested_root = clean.path().join("nested_a/nested_b/profile_leaf");
    private_directory_root(&nested_root).unwrap();
    for dir in [
        clean.path().join("nested_a"),
        clean.path().join("nested_a/nested_b"),
        nested_root,
    ] {
        let mode = std::fs::symlink_metadata(&dir).unwrap().permissions().mode();
        assert_eq!(mode & 0o077, 0, "{} must be private", dir.display());
    }
}

#[cfg(unix)]
#[tokio::test]
async fn child_receives_only_explicit_environment() {
    let root = tempfile::tempdir().unwrap();
    let prepared = resolve_and_prepare(settings(root.path()), "/usr/bin/env", "claude-code")
        .unwrap();
    let output = prepared.command().unwrap().output().await.unwrap();
    assert!(output.status.success());
    let text = String::from_utf8(output.stdout).unwrap();
    let keys: std::collections::BTreeSet<_> = text
        .lines()
        .map(|line| line.split_once('=').unwrap().0)
        .collect();
    let expected = [
        "HOME",
        "XDG_CONFIG_HOME",
        "XDG_CACHE_HOME",
        "XDG_DATA_HOME",
        "XDG_STATE_HOME",
        "TMPDIR",
        "PATH",
        "CLAUDE_CONFIG_DIR",
    ]
    .into_iter()
    .collect();
    assert_eq!(keys, expected);
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn cancelling_output_collection_kills_descendant_holding_pipe() {
    let root = tempfile::tempdir().unwrap();
    let pid_file = root.path().join("pid");
    let prepared = resolve_and_prepare(settings(root.path()), "/bin/sh", "claude-code")
        .unwrap();
    let child = prepared
        .spawn(|command| {
            command
                .args(["-c", "/bin/sleep 60 & echo $! > \"$1\"; wait", "sh"])
                .arg(&pid_file)
                .stdout(std::process::Stdio::piped());
            Ok(())
        })
        .unwrap();
    let task = tokio::spawn(child.wait_with_output());
    let pause = std::time::Duration::from_millis(10);
    let deadline = std::time::Duration::from_secs(5);
    let pid = tokio::time::timeout(deadline, async {
        loop {
            if let Ok(text) = std::fs::read_to_string(&pid_file)
                && let Ok(pid) = text.trim().parse::<u32>()
            {
                break pid;
            }
            tokio::time::sleep(pause).await;
        }
    })
    .await
    .unwrap();
    task.abort();
    assert!(task.await.unwrap_err().is_cancelled());
    tokio::time::timeout(deadline, async {
        while let Ok(stat) = std::fs::read_to_string(format!("/proc/{pid}/stat")) {
            if stat.split_whitespace().nth(2) == Some("Z") {
                break;
            }
            tokio::time::sleep(pause).await;
        }
    })
    .await
    .expect("backend descendant survived cancellation");
}

#[cfg(windows)]
#[tokio::test]
async fn windows_child_receives_isolated_profile_and_minimal_system_env() {
    let root = tempfile::tempdir().unwrap();
    let bin_dir = root.path().join("bin");
    std::fs::create_dir_all(&bin_dir).unwrap();
    std::fs::write(bin_dir.join("claude"), "#!/bin/sh\necho wrong\n").unwrap();
    std::fs::write(
        bin_dir.join("claude.cmd"),
        "@echo off\r\nif defined OPENAI_API_KEY exit /b 80\r\necho USERPROFILE=%USERPROFILE%\r\necho APPDATA=%APPDATA%\r\necho LOCALAPPDATA=%LOCALAPPDATA%\r\necho CLAUDE_CONFIG_DIR=%CLAUDE_CONFIG_DIR%\r\n",
    )
    .unwrap();
    let prepared = resolve_and_prepare(
        settings(root.path()),
        bin_dir.join("claude").to_str().unwrap(),
        "claude-code",
    )
    .unwrap();
    assert_eq!(
        prepared.binary.file_name().unwrap(),
        std::ffi::OsStr::new("claude.cmd")
    );
    let output = prepared
        .spawn(|command| {
            command
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::piped())
                .stderr(std::process::Stdio::piped());
            Ok(())
        })
        .unwrap()
        .wait_with_output()
        .await
        .unwrap();
    assert!(output.status.success());
    let text = String::from_utf8_lossy(&output.stdout);
    assert!(text.contains(&format!(
        "USERPROFILE={}",
        root.path().join("profile").join("home").display()
    )));
    assert!(text.contains(&format!(
        "APPDATA={}",
        root.path().join("profile").join("config").display()
    )));
    assert!(text.contains(&format!(
        "LOCALAPPDATA={}",
        root.path().join("profile").join("data").display()
    )));
    assert!(text.contains(&format!(
        "CLAUDE_CONFIG_DIR={}",
        root.path()
            .join("profile")
            .join("home")
            .join(".claude")
            .display()
    )));
}

#[cfg(windows)]
#[test]
fn windows_absolute_path_rejects_extensionless_posix_shim_without_windows_binary() {
    let root = tempfile::tempdir().unwrap();
    let bin_dir = root.path().join("bin");
    std::fs::create_dir_all(&bin_dir).unwrap();
    let shim = bin_dir.join("claude");
    std::fs::write(&shim, "#!/bin/sh\necho posix\n").unwrap();
    let err = resolve_binary(shim.to_str().unwrap(), bin_dir.as_os_str()).unwrap_err();
    assert!(err.to_string().contains("Windows executable"), "{err}");

    let cmd = bin_dir.join("claude.cmd");
    std::fs::write(&cmd, "@echo off\r\n").unwrap();
    let resolved = resolve_binary(shim.to_str().unwrap(), bin_dir.as_os_str()).unwrap();
    assert_eq!(resolved, cmd);
}

#[cfg(windows)]
#[tokio::test]
async fn windows_managed_child_drop_reaps_descendant_tree() {
    let root = tempfile::tempdir().unwrap();
    let bin_dir = root.path().join("bin");
    std::fs::create_dir_all(&bin_dir).unwrap();
    let launcher = bin_dir.join("spawn-tree.cmd");
    std::fs::write(
        &launcher,
        "@echo off\r\n\"%SystemRoot%\\System32\\WindowsPowerShell\\v1.0\\powershell.exe\" -NoProfile -NonInteractive -Command \"[Console]::WriteLine($PID); [Threading.Thread]::Sleep(120000)\"\r\n",
    )
    .unwrap();
    let prepared = resolve_and_prepare(
        settings(root.path()),
        launcher.to_str().unwrap(),
        "claude-code",
    )
    .unwrap();
    let mut child = prepared
        .spawn(|command| {
            command
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::piped())
                .stderr(std::process::Stdio::inherit());
            Ok(())
        })
        .unwrap();
    use tokio::io::{AsyncBufReadExt, BufReader};
    let mut output = BufReader::new(child.stdout.take().unwrap()).lines();
    let descendant_pid: u32 =
        tokio::time::timeout(std::time::Duration::from_secs(60), output.next_line())
            .await
            .expect("PowerShell did not publish its PID within 60 seconds")
            .expect("failed to read launcher stdout")
            .expect("launcher closed stdout before publishing a descendant PID; see stderr")
            .trim()
            .parse()
            .expect("expected a numeric PowerShell PID");
    assert_ne!(
        Some(descendant_pid),
        child.id(),
        "expected a descendant of the batch launcher"
    );
    assert!(nekos_windows_isolation::is_process_alive(descendant_pid).unwrap());
    drop(child);
    let exit_deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while nekos_windows_isolation::is_process_alive(descendant_pid).unwrap() {
        assert!(
            std::time::Instant::now() < exit_deadline,
            "descendant process {descendant_pid} survived ManagedChild drop"
        );
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
}

#[test]
fn rejects_parent_dir_before_absolute_normalization() {
    let root = tempfile::tempdir().unwrap();
    let config = CliEnvironment::new(
        root.path().join("profile"),
        PathBuf::from("../escaped-work"),
        vec![],
    );
    assert!(config.resolve(root.path(), "claude-code").is_err());
}

#[cfg(unix)]
#[test]
fn rejects_symlink_aliased_overlap_and_project_ancestors() {
    let root = tempfile::tempdir().unwrap();
    let real = root.path().join("real");
    std::fs::create_dir_all(&real).unwrap();
    let alias = root.path().join("alias");
    std::os::unix::fs::symlink(&real, &alias).unwrap();

    assert!(paths_overlap(&real.join("profile"), &alias.join("profile")).unwrap());

    std::fs::create_dir_all(real.join(".git")).unwrap();
    assert!(reject_project_ancestors(&alias.join("work"), "claude-code").is_err());
}

#[cfg(unix)]
#[test]
fn managed_subdir_and_file_target_reject_symlinks() {
    let root = tempfile::tempdir().unwrap();
    let binary = dummy_binary(root.path());
    let prepared = resolve_and_prepare(settings(root.path()), &binary, "claude-code").unwrap();
    let outside = tempfile::tempdir().unwrap();
    let escaped_dir = prepared.work_dir().join("inference-link");
    std::os::unix::fs::symlink(outside.path(), &escaped_dir).unwrap();
    assert!(prepared.ensure_managed_subdir(&escaped_dir).is_err());

    let valid_dir = prepared.work_dir().join("inference-valid");
    prepared.ensure_managed_subdir(&valid_dir).unwrap();
    let escaped_file = valid_dir.join("system.txt");
    std::os::unix::fs::symlink(outside.path().join("target.txt"), &escaped_file).unwrap();
    assert!(
        prepared
            .write_managed_file(&escaped_file, b"must be refused")
            .is_err()
    );
}

#[cfg(windows)]
#[test]
fn lightweight_binary_revision_tracks_size_change_without_hashing() {
    let root = tempfile::tempdir().unwrap();
    let binary = root.path().join("binary.exe");
    std::fs::write(&binary, "aaaa").unwrap();
    let first = binary_revision(&binary).unwrap();
    std::fs::write(&binary, "aaaaaa").unwrap();
    let second = binary_revision(&binary).unwrap();
    assert_ne!(first, second);
}

#[cfg(windows)]
#[tokio::test]
async fn batch_limit_counts_percent_expansion_before_execution() {
    let root = tempfile::tempdir().unwrap();
    let script = root.path().join("length.cmd");
    std::fs::write(&script, "@exit /b 0").unwrap();
    let prepared = resolve_and_prepare(
        settings(root.path()),
        script.to_str().unwrap(),
        "claude-code",
    )
    .unwrap();
    let launch = |arg: &str| {
        prepared.spawn(|command| {
            command.arg(arg);
            Ok(())
        })
    };
    assert!(
        launch(&"a".repeat(7000))
            .unwrap()
            .wait()
            .await
            .unwrap()
            .success()
    );
    let error = launch(&"%".repeat(1200)).err().unwrap();
    assert!(error.to_string().contains("8191"), "{error}");
}

#[test]
fn claude_windows_file_managed_settings_distinguishes_policy_files_from_empty_dirs() {
    let root = tempfile::tempdir().unwrap();
    let program_files = root.path().join("Program Files");
    let claude_dir = program_files.join("ClaudeCode");
    let drop_in = claude_dir.join("managed-settings.d");
    std::fs::create_dir_all(&drop_in).unwrap();

    // Empty ClaudeCode and managed-settings.d directories must not trigger.
    assert!(!claude_windows_file_managed_settings_exists(&program_files).unwrap());

    // Non-json files in managed-settings.d must not trigger.
    std::fs::write(drop_in.join("README.txt"), "note").unwrap();
    assert!(!claude_windows_file_managed_settings_exists(&program_files).unwrap());

    // A .json drop-in file must trigger.
    let drop_in_policy = drop_in.join("10-org.json");
    std::fs::write(&drop_in_policy, "{}").unwrap();
    assert!(claude_windows_file_managed_settings_exists(&program_files).unwrap());
    std::fs::remove_file(&drop_in_policy).unwrap();

    // managed-settings.json must trigger.
    let main_policy = claude_dir.join("managed-settings.json");
    std::fs::write(&main_policy, "{}").unwrap();
    assert!(claude_windows_file_managed_settings_exists(&program_files).unwrap());
    std::fs::remove_file(&main_policy).unwrap();

    // managed-mcp.json must trigger.
    let mcp_policy = claude_dir.join("managed-mcp.json");
    std::fs::write(&mcp_policy, "{}").unwrap();
    assert!(claude_windows_file_managed_settings_exists(&program_files).unwrap());
}

#[test]
fn concurrent_preparation_uses_one_profile_identity() {
    let root = tempfile::tempdir().unwrap();
    let binary = dummy_binary(root.path());
    let config = settings(root.path())
        .resolve(Path::new("."), "codex-app-server")
        .unwrap();
    let threads: Vec<_> = (0..8)
        .map(|_| {
            let config = config.clone();
            let binary = binary.clone();
            std::thread::spawn(move || {
                config
                    .prepare(&binary, "codex-app-server")
                    .unwrap()
                    .identity()
                    .to_owned()
            })
        })
        .collect();
    let identities: std::collections::BTreeSet<_> =
        threads.into_iter().map(|t| t.join().unwrap()).collect();
    assert_eq!(identities.len(), 1);
}

#[test]
fn authentication_change_invalidates_existing_preparations() {
    let directory = tempfile::tempdir().unwrap();
    let binary = dummy_binary(directory.path());
    let config = settings(directory.path())
        .resolve(Path::new("."), "claude-code")
        .unwrap();
    let first = config.prepare(&binary, "claude-code").unwrap();
    let other = config.prepare(&binary, "claude-code").unwrap();
    let credential = config.profile_dir().join("home/.claude/test-credential");
    std::fs::write(&credential, "test-only").unwrap();
    let change = first.begin_authentication_change().unwrap();
    assert!(first.command().is_err());
    assert!(other.check_identity().is_err());
    assert!(config.prepare(&binary, "claude-code").is_err());
    assert!(other.begin_authentication_change().is_err());
    change.finish().unwrap();
    let next = config.prepare(&binary, "claude-code").unwrap();
    assert_ne!(first.identity(), next.identity());
    assert_eq!(std::fs::read_to_string(credential).unwrap(), "test-only");
    assert!(next.command().is_ok());
}

#[test]
fn interrupted_authentication_requires_explicit_recovery() {
    let root = tempfile::tempdir().unwrap();
    let binary = dummy_binary(root.path());
    let config = settings(root.path())
        .resolve(Path::new("."), "claude-code")
        .unwrap();
    let first = config.prepare(&binary, "claude-code").unwrap();
    drop(first.begin_authentication_change().unwrap());
    assert!(config.prepare(&binary, "claude-code").is_err());
    let recovery = config
        .prepare_for_authentication(&binary, "claude-code")
        .unwrap();
    assert!(recovery.command().is_err());
    let status_guard = recovery.authentication_status_lock().unwrap();
    assert!(recovery.command_for_authentication(&status_guard).is_ok());
    drop(status_guard);
    let change = recovery.begin_authentication_change().unwrap();
    assert!(recovery.command_for_authentication(&change).is_ok());
    change.finish().unwrap();
    assert!(config.prepare(&binary, "claude-code").is_ok());
}

#[test]
fn failed_authentication_finalization_keeps_profile_blocked() {
    let root = tempfile::tempdir().unwrap();
    let binary = dummy_binary(root.path());
    let config = settings(root.path())
        .resolve(Path::new("."), "claude-code")
        .unwrap();
    let first = config.prepare(&binary, "claude-code").unwrap();
    let change = first.begin_authentication_change().unwrap();
    drop(change);
    let state = read_state(&config.profile_dir().join("authentication")).unwrap();
    assert!(state.pending);
    assert!(config.prepare(&binary, "claude-code").is_err());
}

#[cfg(unix)]
#[test]
fn ancestor_symlink_above_profile_root_is_allowed() {
    let root = tempfile::tempdir().unwrap();
    let real = root.path().join("real");
    std::fs::create_dir(&real).unwrap();
    let link = root.path().join("link");
    std::os::unix::fs::symlink(&real, &link).unwrap();
    let binary = dummy_binary(&link);
    let config = settings(&link)
        .resolve(Path::new("."), "antigravity")
        .unwrap();
    assert!(config.prepare(&binary, "antigravity").is_ok());
    assert!(!link.join("profile/home/.codex").exists());
    assert!(!link.join("profile/home/.claude").exists());
}

#[test]
fn binary_replacement_refreshes_observation_without_invalidating_client() {
    let root = tempfile::tempdir().unwrap();
    let binary = root.path().join("binary.exe");
    std::fs::write(&binary, "first").unwrap();
    let config = settings(root.path())
        .resolve(Path::new("."), "claude-code")
        .unwrap();
    let first = config
        .prepare(binary.to_str().unwrap(), "claude-code")
        .unwrap();
    let initial_rev = first.observe_binary_revision().unwrap();

    #[cfg(unix)]
    {
        // Mutating st_ctime via hard-link/unlink must not look like a binary update.
        let hard_link = root.path().join("binary-hardlink.exe");
        std::fs::hard_link(&binary, &hard_link).unwrap();
        std::fs::remove_file(&hard_link).unwrap();
        assert_eq!(first.observe_binary_revision().unwrap(), initial_rev);
    }

    std::fs::write(&binary, "replacement-longer").unwrap();
    assert!(first.check_identity().is_ok());
    assert_ne!(first.observe_binary_revision().unwrap(), initial_rev);
    let next = config
        .prepare(binary.to_str().unwrap(), "claude-code")
        .unwrap();
    assert_eq!(first.identity(), next.identity());
}

#[test]
fn codex_command_sets_codex_home_and_git_ceiling_directories() {
    let root = tempfile::tempdir().unwrap();
    let binary = dummy_binary(root.path());
    let config = settings(root.path())
        .resolve(Path::new("."), "codex-app-server")
        .unwrap();
    let prepared = config.prepare(&binary, "codex-app-server").unwrap();
    let command = prepared.command().unwrap();
    let env: std::collections::BTreeMap<_, _> = command.as_std().get_envs().collect();
    assert_eq!(
        env[std::ffi::OsStr::new("CODEX_HOME")].unwrap(),
        root.path().join("profile/home/.codex")
    );
    assert_eq!(
        env[std::ffi::OsStr::new("GIT_CEILING_DIRECTORIES")].unwrap(),
        root.path().join("work")
    );
}

#[test]
fn check_identity_tolerates_transient_ancestor_git_while_spawn_rejects() {
    let root = tempfile::tempdir().unwrap();
    let binary = dummy_binary(root.path());
    let prepared = resolve_and_prepare(settings(root.path()), &binary, "codex-app-server")
        .unwrap();
    std::fs::create_dir_all(root.path().join(".git")).unwrap();
    assert!(prepared.check_identity().is_ok());
    assert!(prepared.command().is_err());
    assert!(prepared.spawn(|_| Ok(())).is_err());
}

#[test]
fn exceptions_are_explicit_and_backend_scoped() {
    let directory = tempfile::tempdir().unwrap();
    let binary = dummy_binary(directory.path());
    let shared_keyring = CliEnvironment::new(
        directory.path().join("profile"),
        directory.path().join("work"),
        vec![IsolationException::SharedKeyring],
    );
    assert!(
        shared_keyring
            .clone()
            .resolve(Path::new("."), "codex-app-server")
            .is_err()
    );
    assert!(
        shared_keyring
            .clone()
            .resolve(Path::new("."), "claude-code")
            .is_err()
    );
    let agy_checked = shared_keyring
        .resolve(Path::new("."), "antigravity")
        .unwrap();
    // Resolved environment cannot be prepared for a different backend.
    assert!(agy_checked.prepare(&binary, "claude-code").is_err());
    let agy = agy_checked.prepare(&binary, "antigravity").unwrap();
    assert!(agy.summary().contains("部分隔离"));

    let managed = CliEnvironment::new(
        directory.path().join("profile"),
        directory.path().join("work"),
        vec![IsolationException::ManagedSettings],
    );
    assert!(
        managed
            .clone()
            .resolve(Path::new("."), "antigravity")
            .is_err()
    );
    assert!(
        managed
            .resolve(Path::new("."), "claude-code")
            .unwrap()
            .prepare(&binary, "claude-code")
            .unwrap()
            .summary()
            .contains("部分隔离")
    );
}

#[test]
fn profile_state_rejects_unknown_fields() {
    let valid_id = uuid::Uuid::now_v7().to_string();
    let ok: ProfileState = serde_json::from_value(serde_json::json!({
        "identity": valid_id,
        "pending": false,
    }))
    .unwrap();
    assert!(!ok.pending);

    assert!(
        serde_json::from_value::<ProfileState>(serde_json::json!({
            "identity": valid_id,
            "pending": false,
            "extra_field": "unexpected",
        }))
        .is_err()
    );

    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("state.json"),
        serde_json::to_vec(&serde_json::json!({
            "identity": valid_id,
            "pending": false,
            "extra_field": 123,
        }))
        .unwrap(),
    )
    .unwrap();
    assert!(matches!(
        read_state(dir.path()),
        Err(Error::InvalidConfiguration(_))
    ));
}
