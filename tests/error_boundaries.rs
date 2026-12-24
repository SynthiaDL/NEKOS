use anyhow::Context as _;
use nekos::components::context::persistence::load_context;
use nekos::components::persistence::Error as PersistenceError;
use nekos::config::Error as ConfigError;
use nekos::config::RuntimeConfigFile;
use nekos_inference::Error as InferenceError;
use nekos_inference::types::CallOptions;
use nekos_storage::Error as StorageError;

#[test]
fn configuration_read_failure_preserves_path_and_io_cause_in_diagnostics() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("missing-runtime.toml");
    let failure = RuntimeConfigFile::load(&path).err().unwrap();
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
fn configuration_parse_failure_preserves_file_field_and_toml_cause() {
    let input = "[logging]\nfilter = 42\n";
    let error = RuntimeConfigFile::parse(input).err().unwrap();
    assert!(matches!(error, ConfigError::Toml(_)));
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("bad-runtime.toml");
    std::fs::write(&path, input).unwrap();
    let error = anyhow::Error::new(RuntimeConfigFile::load(&path).err().unwrap());
    let rendered = format!("{error:#}");
    assert!(rendered.contains(&path.display().to_string()));
    assert!(rendered.contains("filter"));
    assert!(error.root_cause().is::<toml::de::Error>());
}

#[test]
fn referenced_prompt_file_failure_preserves_both_paths_and_io_cause() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("runtime.toml");
    let base = std::path::Path::new("tests/fixtures/config")
        .canonicalize()
        .unwrap();
    let mut pack: toml::Value = toml::from_str(include_str!("fixtures/config/pack.toml")).unwrap();
    for key in ["scenes", "backgrounds", "portraits", "notice"] {
        pack[key] = base
            .join(pack[key].as_str().unwrap())
            .display()
            .to_string()
            .into();
    }
    std::fs::write(
        directory.path().join("pack.toml"),
        toml::to_string(&pack).unwrap(),
    )
    .unwrap();
    let mut config: toml::Value =
        toml::from_str(include_str!("fixtures/config/runtime.toml")).unwrap();
    for (name, backend) in config["llm_backends"].as_table_mut().unwrap() {
        if let Some(environment) = backend.get_mut("environment") {
            environment["work_dir"] = directory.path().join(name).to_str().unwrap().into();
        }
    }
    std::fs::write(&path, toml::to_string(&config).unwrap()).unwrap();
    let error = anyhow::Error::new(RuntimeConfigFile::load(&path).err().unwrap());
    let rendered = format!("{error:#}");
    assert!(rendered.contains(&path.display().to_string()));
    assert!(rendered.contains(&directory.path().join("planning.toml").display().to_string()));
    assert!(rendered.contains("planning_config"));
    assert!(error.root_cause().is::<std::io::Error>());
}

#[test]
fn invalid_call_options_are_typed_before_diagnostic_aggregation() {
    let options = CallOptions {
        reasoning_effort: Some("   ".into()),
    };
    let failure = options.check().unwrap_err();
    assert!(matches!(failure, InferenceError::InvalidCallOptions(_)));
    let diagnostic = nekos::Error::from(failure).context("preparing model request");
    assert!(diagnostic.is::<InferenceError>());
    assert!(format!("{diagnostic:#}").contains("reasoning_effort must not be empty"));
}

#[tokio::test]
async fn persistence_preserves_storage_classification_and_diagnostic_cause() {
    let directory = tempfile::tempdir().unwrap();
    let store = nekos_storage::Storage::open(directory.path().join("state.sqlite3"))
        .await
        .unwrap();
    let result = load_context(&store, "missing-session").await;
    assert!(matches!(
        &result,
        Err(PersistenceError::Storage(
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
