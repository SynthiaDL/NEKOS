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
