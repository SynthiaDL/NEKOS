use anyhow::Context as _;
use nekos::config::Error as ConfigError;
use nekos::inference::Error as InferenceError;
use nekos::repository::Error as RepositoryError;
use nekos::storage::Error as StorageError;
use nekos::{config::RuntimeFile, inference::types::CallOptions};

#[test]
fn configuration_read_failure_preserves_path_and_io_cause_in_diagnostics() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("missing-runtime.toml");
    let failure = RuntimeFile::load(&path).err().unwrap();
    assert!(matches!(
        &failure,
        ConfigError::ReadFile { path: failed_path, source }
            if failed_path == &path && source.kind() == std::io::ErrorKind::NotFound
    ));

    let result: nekos::config::Result<()> = Err(failure);
    let diagnostic = result.context("starting runtime").unwrap_err();
    let rendered = format!("{diagnostic:#}");
    assert!(rendered.contains("starting runtime"));
    assert!(rendered.contains("missing-runtime.toml"));
    assert!(diagnostic.root_cause().is::<std::io::Error>());
    assert!(diagnostic.is::<ConfigError>());
}

#[test]
fn invalid_call_options_are_typed_before_diagnostic_aggregation() {
    let options = CallOptions {
        max_output_tokens: Some(0),
        ..CallOptions::default()
    };
    let failure = options.validate().unwrap_err();
    assert!(matches!(failure, InferenceError::InvalidCallOptions(_)));
    let diagnostic = nekos::Error::from(failure).context("preparing model request");
    assert!(diagnostic.is::<InferenceError>());
    assert!(format!("{diagnostic:#}").contains("max_output_tokens must be positive"));
}

#[tokio::test]
async fn repository_preserves_storage_classification_and_diagnostic_cause() {
    let directory = tempfile::tempdir().unwrap();
    let store = nekos::storage::Storage::open(directory.path().join("state.sqlite3"))
        .await
        .unwrap();
    let result = nekos::repository::Repository::new(&store)
        .load_context("missing-session")
        .await;
    assert!(matches!(
        &result,
        Err(RepositoryError::Storage(
            StorageError::SessionNotFound(id)
        )) if id == "missing-session"
    ));
    let diagnostic = result.context("loading gameplay context").unwrap_err();
    assert!(matches!(
        diagnostic.chain().find_map(|cause| cause.downcast_ref::<StorageError>()),
        Some(StorageError::SessionNotFound(id)) if id == "missing-session"
    ));
    assert!(format!("{diagnostic:#}").contains("session not found: missing-session"));
}
