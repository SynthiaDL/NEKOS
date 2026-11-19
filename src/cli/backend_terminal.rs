//! Foreground ownership for interactive authentication subprocess groups.
#[cfg(unix)]
pub(super) struct Foreground(nix::unistd::Pid);

#[cfg(unix)]
fn set_group(group: nix::unistd::Pid) -> nix::Result<()> {
    use nix::sys::signal::{SigSet, SigmaskHow, Signal, pthread_sigmask};
    let mut block = SigSet::empty();
    block.add(Signal::SIGTTOU);
    let mut previous = SigSet::empty();
    pthread_sigmask(SigmaskHow::SIG_BLOCK, Some(&block), Some(&mut previous))?;
    let result = nix::unistd::tcsetpgrp(std::io::stdin(), group);
    // No await occurs while the calling thread's mask is changed.
    let restored = pthread_sigmask(SigmaskHow::SIG_SETMASK, Some(&previous), None);
    result.and(restored)
}

#[cfg(unix)]
impl Foreground {
    pub(super) fn acquire(pid: u32) -> nekos::Result<Self> {
        use nix::{
            sys::signal::{Signal, killpg},
            unistd::{Pid, tcgetpgrp},
        };
        let previous = tcgetpgrp(std::io::stdin())?;
        let group = Pid::from_raw(i32::try_from(pid)?);
        set_group(group)?;
        let guard = Self(previous);
        // A fast child may have attempted a read before foreground handoff.
        if let Err(error) = killpg(group, Signal::SIGCONT)
            && error != nix::errno::Errno::ESRCH
        {
            return Err(error.into());
        }
        Ok(guard)
    }
}

#[cfg(unix)]
impl Drop for Foreground {
    fn drop(&mut self) {
        if let Err(error) = set_group(self.0) {
            eprintln!("恢复终端前台进程组失败：{error}");
        }
    }
}

pub(super) async fn authenticate(
    mut command: tokio::process::Command,
    interactive: bool,
) -> nekos::Result<std::process::ExitStatus> {
    authenticate_with_timeout(
        &mut command,
        interactive,
        std::time::Duration::from_secs(30),
    )
    .await
}

async fn authenticate_with_timeout(
    command: &mut tokio::process::Command,
    interactive: bool,
    timeout: std::time::Duration,
) -> nekos::Result<std::process::ExitStatus> {
    #[cfg(unix)]
    use std::io::IsTerminal;
    let mut child =
        nekos_inference::backends::environment::spawn_backend_command(command, interactive)?;
    #[cfg(unix)]
    let _foreground = if std::io::stdin().is_terminal() {
        let pid = child
            .id()
            .ok_or_else(|| anyhow::anyhow!("认证进程已退出"))?;
        Some(Foreground::acquire(pid)?)
    } else {
        None
    };
    let result = tokio::select! {
        status = child.wait() => status.map_err(anyhow::Error::from),
        signal = tokio::signal::ctrl_c() => { signal?; Err(anyhow::anyhow!("认证已取消")) },
        () = tokio::time::sleep(timeout), if !interactive => Err(anyhow::anyhow!("认证状态查询或注销超过 {} 秒期限", timeout.as_secs())),
    };
    child.terminate_tree().await?;
    result
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    #[tokio::test]
    async fn authentication_timeout_kills_descendants() {
        let root = tempfile::tempdir().unwrap();
        let pidfile = root.path().join("pid");
        let mut command = tokio::process::Command::new("/bin/sh");
        command
            .args(["-c", "sleep 60 & echo $! > \"$1\"; wait", "fixture"])
            .arg(&pidfile);
        command.process_group(0).kill_on_drop(true);
        let result =
            authenticate_with_timeout(&mut command, false, std::time::Duration::from_secs(1)).await;
        assert!(result.is_err());
        let pid = std::fs::read_to_string(pidfile).unwrap();
        for _ in 0..100 {
            let stat = std::fs::read_to_string(format!("/proc/{}/stat", pid.trim()));
            if stat.is_err() || stat.unwrap().split_whitespace().nth(2) == Some("Z") {
                return;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        panic!("authentication descendant survived timeout");
    }
}

#[cfg(all(test, windows))]
mod windows_tests {
    use super::*;

    #[tokio::test]
    async fn authentication_timeout_kills_descendants() {
        let root = tempfile::tempdir().unwrap();
        let pid_file = root.path().join("descendant.pid");
        let script = root.path().join("slow-auth.cmd");
        std::fs::write(
            &script,
            "@echo off\r\n\"%SystemRoot%\\System32\\WindowsPowerShell\\v1.0\\powershell.exe\" -NoProfile -NonInteractive -Command \"[IO.File]::WriteAllText($env:NEKOS_TEST_PID_FILE, [string]$PID); Start-Sleep -Seconds 180\"\r\n",
        )
        .unwrap();
        let mut command = tokio::process::Command::new(&script);
        command
            .env("NEKOS_TEST_PID_FILE", &pid_file)
            .stdin(std::process::Stdio::null())
            .kill_on_drop(true);

        let timeout = std::time::Duration::from_secs(120);
        let auth = authenticate_with_timeout(&mut command, false, timeout);
        tokio::pin!(auth);
        let ready = async {
            loop {
                match std::fs::read_to_string(&pid_file) {
                    Ok(text) => {
                        if let Ok(pid) = text.trim().parse::<u32>() {
                            return pid;
                        }
                    }
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                    Err(error) => panic!("cannot read descendant PID: {error}"),
                }
                tokio::time::sleep(std::time::Duration::from_millis(25)).await;
            }
        };
        let descendant_pid = tokio::select! {
            result = &mut auth => panic!("authentication exited before descendant readiness: {result:?}"),
            result = tokio::time::timeout(std::time::Duration::from_secs(60), ready) =>
                result.expect("PowerShell descendant did not publish its PID within 60 seconds"),
        };
        assert!(nekos_windows_isolation::is_process_alive(descendant_pid).unwrap());

        // Advance only the authentication deadline. Job cleanup uses real time.
        tokio::time::pause();
        tokio::time::advance(timeout).await;
        tokio::time::resume();
        let err = auth.await.unwrap_err();
        assert!(
            err.to_string().contains("超过 120 秒期限"),
            "expected timeout error, got: {err}"
        );
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while nekos_windows_isolation::is_process_alive(descendant_pid).unwrap() {
            assert!(
                std::time::Instant::now() < deadline,
                "authentication descendant {descendant_pid} survived timeout"
            );
            tokio::time::sleep(std::time::Duration::from_millis(25)).await;
        }
    }
}
