use super::*;

#[tokio::test]
async fn invalid_files_are_reported_without_hiding_valid_scenes() {
    let directory = tempfile::tempdir().unwrap();
    let source = Path::new("tests/fixtures/scenes/cafe.toml");
    let expected = SceneFile::load(source).unwrap();
    std::fs::copy(source, directory.path().join("a-valid.toml")).unwrap();
    std::fs::write(directory.path().join("z-broken.toml"), "invalid = [").unwrap();
    std::fs::write(directory.path().join("ignored.txt"), "not a scene").unwrap();
    let scan = scan_scenes(directory.path()).await.unwrap();
    assert_eq!(scan.files.len(), 1);
    assert_eq!(scan.files[0].1, expected);
    assert_eq!(scan.warnings.len(), 1);
    assert_eq!(
        scan.warnings[0].path,
        directory.path().join("z-broken.toml")
    );
    let error = scan_scenes(&directory.path().join("a-valid.toml"))
        .await
        .err()
        .unwrap();
    assert!(format!("{error:#}").contains("a-valid.toml"));
}

#[test]
fn failed_directory_entries_are_reported_and_scanning_continues() {
    let directory = Path::new("tests/fixtures/scenes");
    let source = directory.join("cafe.toml");
    let scan = scan_paths(
        directory,
        [
            Err(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                "unreadable entry",
            )),
            Ok(source),
        ]
        .into_iter(),
    );
    assert_eq!(scan.files.len(), 1);
    assert_eq!(scan.warnings.len(), 1);
    assert!(format!("{:#}", scan.warnings[0].error).contains("unreadable entry"));
}
