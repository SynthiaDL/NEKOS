#[path = "../../../tests/support/runtime.rs"]
mod runtime_fixture;

#[tokio::test]
async fn transport_preparation_failure_does_not_create_database_directory() {
    let directory = tempfile::tempdir().unwrap();
    let runtime_fixture = runtime_fixture::RuntimeFixture::new();
    let runtime_path = std::path::Path::new("tests/fixtures/config/runtime.toml");
    let database = directory.path().join("not-created/game.sqlite3");
    let mut file: toml::Value =
        toml::from_str(include_str!("../../../tests/fixtures/config/runtime.toml")).unwrap();
    file["databases"]["fixture"] = database.to_str().unwrap().into();
    // Binding validation succeeds, but transport preparation rejects a missing binary.
    file["llm_backends"]["codex_app_server"]["bin"] = directory
        .path()
        .join(format!("missing-codex{}", std::env::consts::EXE_SUFFIX))
        .to_str()
        .unwrap()
        .into();
    let config = runtime_fixture
        .parse(&toml::to_string(&file).unwrap())
        .unwrap()
        .resolve(runtime_path)
        .unwrap();
    let error = super::run(config, None).await.unwrap_err();
    assert!(
        format!("{error:#}").contains("CLI binary is not a file"),
        "{error:#}"
    );
    assert!(!database.parent().unwrap().exists());
}
