#![cfg(any(target_os = "linux", target_os = "windows"))]
#[cfg(unix)]
use std::os::unix::{fs::PermissionsExt, process::CommandExt};
use std::{path::Path, process::Command};
#[cfg(unix)]
#[path = "support/process.rs"]
mod process;

fn run(config: &Path, args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_nekos"))
        .args(["--config", config.to_str().unwrap(), "backend"])
        .args(args)
        .env("OPENAI_API_KEY", "ambient-secret")
        .stdin(std::process::Stdio::null())
        .output()
        .unwrap()
}

fn fixture(script: &str) -> (tempfile::TempDir, std::path::PathBuf) {
    let root = tempfile::tempdir().unwrap();
    #[cfg(unix)]
    let binary = {
        let binary = root.path().join("fake-auth");
        std::fs::write(&binary, script).unwrap();
        std::fs::set_permissions(&binary, std::fs::Permissions::from_mode(0o700)).unwrap();
        binary
    };
    #[cfg(windows)]
    let binary = {
        let binary = root.path().join("fake-auth.cmd");
        std::fs::write(&binary, script).unwrap();
        binary
    };
    let mut config: toml::Value = toml::from_str(include_str!("../runtime.toml")).unwrap();
    config["llm_backends"]["antigravity"] = toml::toml! { enabled = false }.into();
    let codex = &mut config["llm_backends"]["codex_app_server"];
    codex["bin"] = binary.to_str().unwrap().into();
    codex["environment"]["profile_dir"] = root.path().join("profile").to_str().unwrap().into();
    codex["environment"]["work_dir"] = root.path().join("work").to_str().unwrap().into();
    let path = root.path().join("runtime.toml");
    std::fs::write(&path, toml::to_string(&config).unwrap()).unwrap();
    (root, path)
}

fn read_auth_state(root: &Path) -> Option<(String, bool)> {
    let raw = std::fs::read_to_string(
        root.join("profile")
            .join("authentication")
            .join("state.json"),
    )
    .ok()?;
    let value: serde_json::Value = serde_json::from_str(&raw).ok()?;
    let identity = value.get("identity")?.as_str()?.to_owned();
    let pending = value.get("pending")?.as_bool()?;
    Some((identity, pending))
}

#[test]
fn management_uses_isolated_environment_without_business_startup() {
    #[cfg(unix)]
    let script = "#!/bin/sh\n[ -z \"$OPENAI_API_KEY\" ] || exit 80\ncase \"$*\" in\n  --version) echo fixture-version;;\n  *status) echo isolated-status;;\n  *logout) echo isolated-logout;;\n  *) exit 81;;\nesac\n";
    #[cfg(windows)]
    let script = "@echo off\r\nif defined OPENAI_API_KEY exit /b 80\r\nif \"%~1\"==\"--version\" (\r\n  echo fixture-version\r\n  exit /b 0\r\n)\r\nif \"%~3\"==\"login\" if \"%~4\"==\"status\" (\r\n  echo isolated-status\r\n  exit /b 0\r\n)\r\nif \"%~3\"==\"logout\" (\r\n  echo isolated-logout\r\n  exit /b 0\r\n)\r\nexit /b 81\r\n";
    let (root, path) = fixture(script);
    let inspect = run(&path, &["inspect", "codex-app-server"]);
    assert!(
        inspect.status.success(),
        "{}",
        String::from_utf8_lossy(&inspect.stderr)
    );
    assert!(String::from_utf8_lossy(&inspect.stdout).contains("fixture-version"));
    let state = || read_auth_state(root.path()).expect("authentication state.json must exist");
    let (original, pending) = state();
    assert!(!pending);
    let status = run(&path, &["auth", "codex-app-server", "status"]);
    assert!(status.status.success());
    assert_eq!(state(), (original.clone(), false));
    let login = run(&path, &["auth", "codex-app-server", "login"]);
    assert!(!login.status.success());
    assert!(String::from_utf8_lossy(&login.stderr).contains("登录需要交互式终端"));
    assert_eq!(state(), (original.clone(), false));
    let logout = run(&path, &["auth", "codex-app-server", "logout"]);
    assert!(logout.status.success());
    let (after_logout, pending_after) = state();
    assert_ne!(after_logout, original);
    assert!(!pending_after);
    assert!(!root.path().join(".nekos").exists());
}

#[cfg(unix)]
#[test]
fn authentication_excludes_other_management_processes() {
    let (root, path) = fixture(
        "#!/bin/sh\necho $$ > \"$HOME/worker-pid\"\nwhile [ ! -f \"$HOME/release\" ]; do sleep 0.05; done\n",
    );
    let child = Command::new(env!("CARGO_BIN_EXE_nekos"))
        .args([
            "--config",
            path.to_str().unwrap(),
            "backend",
            "auth",
            "codex-app-server",
            "logout",
        ])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .process_group(0)
        .spawn()
        .unwrap();
    let mut child = process::ProcessTree::new(child, root.path().join("profile/home/worker-pid"));
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while !read_auth_state(root.path()).is_some_and(|(_, pending)| pending) {
        assert!(std::time::Instant::now() < deadline);
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    for action in [
        vec!["auth", "codex-app-server", "logout"],
        vec!["auth", "codex-app-server", "status"],
        vec!["inspect", "codex-app-server"],
    ] {
        let output = run(&path, &action);
        assert!(!output.status.success());
        assert!(String::from_utf8_lossy(&output.stderr).contains("认证操作正在进行"));
    }
    std::fs::write(root.path().join("profile/home/release"), "").unwrap();
    assert!(child.wait().success());
    assert!(read_auth_state(root.path()).is_some_and(|(_, pending)| !pending));
}

#[cfg(windows)]
#[test]
fn authentication_excludes_other_management_processes() {
    struct ChildGuard(Option<std::process::Child>);
    impl Drop for ChildGuard {
        fn drop(&mut self) {
            if let Some(mut child) = self.0.take() {
                let _ = child.kill();
                let _ = child.wait();
            }
        }
    }

    let (root, path) = fixture("");
    let release = root.path().join("profile").join("home").join("release");
    std::fs::write(
        root.path().join("fake-auth.cmd"),
        format!(
            "@echo off\r\n:loop\r\nif exist \"{}\" exit /b 0\r\n\"%SystemRoot%\\System32\\ping.exe\" -n 2 127.0.0.1 >nul\r\ngoto loop\r\n",
            release.display()
        ),
    )
    .unwrap();
    let child = Command::new(env!("CARGO_BIN_EXE_nekos"))
        .args([
            "--config",
            path.to_str().unwrap(),
            "backend",
            "auth",
            "codex-app-server",
            "logout",
        ])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap();
    let mut guard = ChildGuard(Some(child));
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while !read_auth_state(root.path()).is_some_and(|(_, pending)| pending) {
        assert!(std::time::Instant::now() < deadline);
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    for action in [
        vec!["auth", "codex-app-server", "logout"],
        vec!["auth", "codex-app-server", "status"],
        vec!["inspect", "codex-app-server"],
    ] {
        let output = run(&path, &action);
        assert!(!output.status.success());
        assert!(String::from_utf8_lossy(&output.stderr).contains("认证操作正在进行"));
    }
    std::fs::write(&release, "").unwrap();
    let status = guard.0.take().unwrap().wait().unwrap();
    assert!(status.success());
    assert!(read_auth_state(root.path()).is_some_and(|(_, pending)| !pending));
}

#[cfg(unix)]
#[test]
fn killed_authentication_parent_leaves_recoverable_block() {
    let (root, path) = fixture(
        "#!/bin/sh\nif [ ! -f \"$HOME/once\" ]; then touch \"$HOME/once\"; kill -KILL $PPID; fi\n",
    );
    assert!(
        !run(&path, &["auth", "codex-app-server", "logout"])
            .status
            .success()
    );
    assert!(read_auth_state(root.path()).is_some_and(|(_, pending)| pending));
    let inspect = run(&path, &["inspect", "codex-app-server"]);
    assert!(!inspect.status.success());
    assert!(String::from_utf8_lossy(&inspect.stderr).contains("上次后端认证未完成"));
    assert!(
        run(&path, &["auth", "codex-app-server", "logout"])
            .status
            .success()
    );
    assert!(read_auth_state(root.path()).is_some_and(|(_, pending)| !pending));
}

#[cfg(unix)]
#[test]
fn authentication_process_guard_reaps_peer_during_unwind() {
    let (root, path) = fixture(
        "#!/bin/sh\necho $$ > \"$HOME/worker-pid\"\nwhile [ ! -f \"$HOME/release\" ]; do sleep 0.05; done\n",
    );
    let worker_pid = root.path().join("profile/home/worker-pid");
    let mut observed_pid = None;
    let unwind = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let child = Command::new(env!("CARGO_BIN_EXE_nekos"))
            .args([
                "--config",
                path.to_str().unwrap(),
                "backend",
                "auth",
                "codex-app-server",
                "logout",
            ])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .process_group(0)
            .spawn()
            .unwrap();
        let _guard = process::ProcessTree::new(child, worker_pid.clone());
        let deadline = std::time::Instant::now() + process::DEADLINE;
        loop {
            observed_pid = std::fs::read_to_string(&worker_pid)
                .ok()
                .and_then(|value| value.trim().parse::<i32>().ok());
            if observed_pid.is_some() {
                break;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "authentication peer did not become ready"
            );
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        panic!("simulate a failed assertion while the authentication peer is blocked");
    }));
    assert!(unwind.is_err());
    let pid = observed_pid.expect("must reach the intentional panic after peer readiness");
    assert_eq!(
        nix::sys::signal::kill(nix::unistd::Pid::from_raw(pid), None),
        Err(nix::errno::Errno::ESRCH),
        "unwinding must terminate and reap the authentication peer",
    );
}
