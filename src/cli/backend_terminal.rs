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

/// A subprocess may leave descendants holding pipes or credentials open.
/// Always clean its entire group before releasing the authentication lock.
#[cfg(unix)]
struct ProcessGroup(u32);

#[cfg(windows)]
struct ProcessGroup(nekos_windows_isolation::JobObject);

impl ProcessGroup {
    #[cfg_attr(unix, allow(clippy::unnecessary_wraps))]
    fn attach(pid: u32) -> nekos::Result<Self> {
        #[cfg(unix)]
        {
            Ok(Self(pid))
        }
        #[cfg(windows)]
        {
            let job = nekos_windows_isolation::JobObject::new()?;
            job.assign_pid(pid)?;
            Ok(Self(job))
        }
    }

    fn terminate(&self) -> nekos::Result<()> {
        #[cfg(unix)]
        {
            let pid = i32::try_from(self.0)?;
            match nix::sys::signal::killpg(
                nix::unistd::Pid::from_raw(pid),
                nix::sys::signal::Signal::SIGKILL,
            ) {
                Ok(()) | Err(nix::errno::Errno::ESRCH) => (),
                Err(error) => return Err(error.into()),
            }
        }
        #[cfg(windows)]
        {
            self.0.terminate(1)?;
        }
        Ok(())
    }
}
impl Drop for ProcessGroup {
    fn drop(&mut self) {
        if let Err(error) = self.terminate() {
            tracing::error!(%error, "清理认证进程组失败");
        }
    }
}

pub(super) async fn output(
    command: &mut tokio::process::Command,
) -> nekos::Result<std::process::Output> {
    command
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .stdin(std::process::Stdio::null());
    let child = command.spawn()?;
    let pid = child
        .id()
        .ok_or_else(|| anyhow::anyhow!("后端进程已退出"))?;
    let _group = ProcessGroup::attach(pid)?;
    Ok(child.wait_with_output().await?)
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
    #[cfg(windows)]
    if interactive {
        command.creation_flags(0);
    }
    let mut child = command.spawn()?;
    let pid = child
        .id()
        .ok_or_else(|| anyhow::anyhow!("认证进程已退出"))?;
    let group = ProcessGroup::attach(pid)?;
    #[cfg(unix)]
    let _foreground = if std::io::stdin().is_terminal() {
        Some(Foreground::acquire(pid)?)
    } else {
        None
    };
    let result = tokio::select! {
        status = child.wait() => status.map_err(anyhow::Error::from),
        signal = tokio::signal::ctrl_c() => { signal?; Err(anyhow::anyhow!("认证已取消")) },
        () = tokio::time::sleep(timeout), if !interactive => Err(anyhow::anyhow!("认证状态查询或注销超过 30 秒期限")),
    };
    group.terminate()?;
    // Reap the direct child on timeout/cancellation as well as normal exit.
    child.wait().await?;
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
        let mut command = tokio::process::Command::new("cmd");
        command.args(["/C", "ping -n 60 127.0.0.1 > nul"]);
        command.creation_flags(
            nekos_windows_isolation::CREATE_NEW_PROCESS_GROUP
                | nekos_windows_isolation::CREATE_NO_WINDOW,
        );
        command.kill_on_drop(true);
        let result =
            authenticate_with_timeout(&mut command, false, std::time::Duration::from_secs(1)).await;
        assert!(result.is_err());
    }
}
