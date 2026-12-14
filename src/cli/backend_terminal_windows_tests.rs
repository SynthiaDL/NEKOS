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
