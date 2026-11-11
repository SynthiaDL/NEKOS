use super::{
    command::Command,
    files::{export_session, scan_scenes},
};
use nekos::components::context::persistence as context_storage;
use nekos::components::scenes::SceneFile;
use nekos::components::sessions;
use nekos::contracts::Usage;
use std::{collections::HashSet, path::Path};

#[test]
fn command_parser_distinguishes_commands_and_turns() {
    for (input, expected) in [
        (":quit", Command::Quit),
        (":continue", Command::Turn(String::new())),
        (":new", Command::New(None)),
        (":new bakery", Command::New(Some("bakery".into()))),
        (":scene list", Command::SceneList),
        (":load", Command::SessionList),
        (":load abc", Command::SessionLoad("abc".into())),
        (":player", Command::PlayerShow),
        (":fork turn-1", Command::Fork("turn-1".into())),
        (":debug state", Command::DebugState),
        (":debug planning", Command::DebugPlanning),
        (":debug context", Command::DebugContext),
        (":debug history", Command::DebugHistory),
        (":debug attempts", Command::DebugAttempts),
        (":debug attempt", Command::DebugAttempt(None)),
        (
            ":debug attempt latest",
            Command::DebugAttempt(Some("latest".into())),
        ),
        (":debug drama   ", Command::DebugDrama(None)),
    ] {
        assert_eq!(Command::parse(input).unwrap(), expected, "{input}");
    }
    for input in [
        "嘉祥：*沉默*",
        "嘉祥：你好。",
        r"unclosed ' quote ",
        "  ordinary text  ",
    ] {
        assert_eq!(Command::parse(input).unwrap(), Command::Turn(input.into()));
    }
    for value in ["draw", "history", "json", "d23"] {
        assert_eq!(
            Command::parse(&format!(":debug drama {value}")).unwrap(),
            Command::DebugDrama(Some(value.into()))
        );
    }
}

#[test]
fn command_arguments_use_shell_quoting_and_escaping() {
    for input in [
        r#":export "exports/my session.md""#,
        ":export 'exports/my session.md'",
        r":export exports/my\ session.md",
    ] {
        assert_eq!(
            Command::parse(input).unwrap(),
            Command::Export("exports/my session.md".into())
        );
    }
    assert_eq!(
        Command::parse(":player '山田 太郎'").unwrap(),
        Command::PlayerSet("山田 太郎".into())
    );
    assert_eq!(
        Command::parse(":scene load 'my scene.toml'").unwrap(),
        Command::SceneLoad("my scene.toml".into())
    );
    assert_eq!(
        Command::parse(":export -- -notes.md").unwrap(),
        Command::Export("-notes.md".into())
    );
    assert_eq!(
        Command::parse(r":export 'C:\notes\session.md'").unwrap(),
        Command::Export(r"C:\notes\session.md".into())
    );
    assert_eq!(
        Command::parse(":export '$HOME/*.md'").unwrap(),
        Command::Export("$HOME/*.md".into())
    );
}

#[test]
fn invalid_commands_return_diagnostics_without_exiting() {
    for input in [
        ":",
        ":unknown",
        ":canon facts",
        ":continue extra",
        ":quit extra",
        ":scene",
        ":scene load",
        ":scene list extra",
        ":export",
        ":export   ",
        ":export my session.md",
        ":player 山田 太郎",
        ":fork",
        ":debug",
        ":debug dramas",
        ":debug drama draw extra",
        ":load a b",
        ":new a b",
        ":export 'unfinished",
        ":player \\",
        ":export --unknown",
    ] {
        let error = Command::parse(input).unwrap_err();
        assert!(error.use_stderr(), "{input}: {error}");
        let (mut out, mut err) = (Vec::new(), Vec::new());
        super::terminal::render_parse_feedback(&error, &mut out, &mut err).unwrap();
        assert!(out.is_empty());
        assert!(!err.is_empty(), "{input}");
        assert_eq!(String::from_utf8(err).unwrap(), error.to_string());
    }
    assert_eq!(Command::parse(":quit").unwrap(), Command::Quit);
}

#[test]
fn help_is_generated_from_commands_and_written_to_stdout() {
    for (input, expected) in [
        (":help", "export"),
        (":--help", "continue"),
        (":help export", "<PATH>"),
        (":export --help", "<PATH>"),
        (":scene --help", "load"),
        (":debug --help", "attempts"),
        (":debug drama --help", "draw|history|json|id"),
    ] {
        let help = Command::parse(input).unwrap_err();
        assert_eq!(help.kind(), clap::error::ErrorKind::DisplayHelp);
        let (mut out, mut err) = (Vec::new(), Vec::new());
        super::terminal::render_parse_feedback(&help, &mut out, &mut err).unwrap();
        assert!(err.is_empty());
        assert!(String::from_utf8(out).unwrap().contains(expected));
    }
    assert_eq!(Command::parse(":quit").unwrap(), Command::Quit);
}

#[tokio::test]
async fn export_includes_branch_ancestors_and_preserves_existing_files() {
    use nekos::storage::Storage;
    use tokio_rusqlite::rusqlite::{Connection, params};

    let directory = tempfile::tempdir().unwrap();
    let database = directory.path().join("game.sqlite3");
    let storage = Storage::open(&database).await.unwrap();
    let parent = sessions::create_session(&storage, "2026-10-01T09:00:00Z", "嘉祥")
        .await
        .unwrap();
    let branch = sessions::create_session(&storage, "2026-10-01T09:00:00Z", "嘉祥")
        .await
        .unwrap();
    let db = Connection::open(&database).unwrap();
    for (id, session, previous, sequence, input, narrative) in [
        (
            "ancestor",
            &parent.id,
            None,
            1,
            "嘉祥：早安。\n*伸懒腰*",
            "香草：早安。\n\n巧克力：喵！",
        ),
        (
            "sibling",
            &parent.id,
            Some("ancestor"),
            2,
            "unused",
            "SIBLING MUST NOT APPEAR",
        ),
        (
            "child",
            &branch.id,
            Some("ancestor"),
            2,
            "",
            "香草：再睡一下。",
        ),
    ] {
        db.execute(
            "INSERT INTO turns(id, session_id, parent_turn_id, request_id,
                 turn_sequence, user_input, end_time, usage_json)
                 VALUES (?1, ?2, ?3, ?1, ?4, ?5, '2026-10-01T09:01:00Z', '{}')",
            params![id, session, previous, sequence, input],
        )
        .unwrap();
        db.execute(
                "INSERT INTO commit_documents VALUES (?1, 'nekos.narrative', 1, json_object('narrative', ?2, 'options', json('[]')))",
                params![id, narrative],
            )
            .unwrap();
    }
    db.execute(
        "UPDATE session_last_turns SET last_turn_id='child' WHERE session_id=?1",
        [&branch.id],
    )
    .unwrap();
    db.execute(
        "UPDATE session_last_turns SET last_turn_id='sibling' WHERE session_id=?1",
        [&parent.id],
    )
    .unwrap();
    let output = directory.path().join("猫娘 session.md");
    assert_eq!(
        export_session(&storage, &branch.id, &output).await.unwrap(),
        2
    );
    let text = std::fs::read_to_string(&output).unwrap();
    assert!(text.contains(&branch.id));
    assert!(text.contains("嘉祥：早安。\n*伸懒腰*"));
    assert!(text.contains("香草：早安。\n\n巧克力：喵！"));
    assert!(text.contains("### Player input\n\n(continue)"));
    assert!(text.find("## Turn 1").unwrap() < text.find("## Turn 2").unwrap());
    assert!(!text.contains("SIBLING MUST NOT APPEAR"));
    assert!(export_session(&storage, &branch.id, &output).await.is_err());
    assert_eq!(std::fs::read_to_string(&output).unwrap(), text);

    let empty = sessions::create_session(&storage, "2026-10-01T09:00:00Z", "嘉祥")
        .await
        .unwrap();
    let empty_output = directory.path().join("empty.md");
    assert_eq!(
        export_session(&storage, &empty.id, &empty_output)
            .await
            .unwrap(),
        0
    );
    assert!(
        std::fs::read_to_string(empty_output)
            .unwrap()
            .contains("Turns: 0")
    );
    let missing_output = directory.path().join("missing.md");
    assert!(
        export_session(&storage, "missing", &missing_output)
            .await
            .is_err()
    );
    assert!(!missing_output.exists());
}

#[tokio::test]
async fn bundled_scenes_are_valid_unique_and_discoverable() {
    let directory = Path::new("scenes");
    let scan = scan_scenes(directory).await.unwrap();
    assert!(!scan.files.is_empty());
    assert!(scan.warnings.is_empty());

    let mut ids = HashSet::new();
    for (path, scene) in scan.files {
        assert!(
            ids.insert(scene.id().clone()),
            "duplicate scene id {}",
            scene.id()
        );
        assert_eq!(SceneFile::load(&path).unwrap(), scene);
    }
}

#[test]
fn usage_summaries_include_cached_tokens() {
    let usages = [
        Usage {
            input_tokens: 10,
            cached_input_tokens: 6,
            cache_write_input_tokens: 0,
            output_tokens: 3,
            visible_output_tokens: 2,
            reasoning_tokens: 1,
            total_tokens: 13,
        },
        Usage {
            input_tokens: 20,
            cached_input_tokens: 15,
            cache_write_input_tokens: 0,
            output_tokens: 4,
            visible_output_tokens: 1,
            reasoning_tokens: 3,
            total_tokens: 24,
        },
    ];
    let total: Usage = usages.iter().sum();
    assert_eq!(total.input_tokens, 30);
    assert_eq!(total.cached_input_tokens, 21);
    assert_eq!(total.output_tokens, 7);
    assert_eq!(total.visible_output_tokens, 3);
    assert_eq!(total.reasoning_tokens, 4);
    assert_eq!(total.total_tokens, 37);
}

// These tests execute commands without a terminal. Unexpected model calls fail locally.
struct OfflineClient;
impl nekos::inference::types::StructuredClient for OfflineClient {
    fn model_name(&self) -> &'static str {
        "offline"
    }
    fn backend_name(&self) -> &'static str {
        "offline"
    }
    fn complete(
        &self,
        _: nekos::inference::types::StructuredRequest,
    ) -> nekos::inference::types::CacheFuture<
        '_,
        nekos::inference::types::ModelOutput<serde_json::Value>,
    > {
        Box::pin(std::future::ready(Err(
            nekos::inference::Error::InvalidModelOutput("offline writer failure".into()),
        )))
    }
}
async fn offline_runtime(
    path: &Path,
) -> nekos::orchestrator::Orchestrator<
    OfflineClient,
    OfflineClient,
    nekos::inference::InferenceClient,
> {
    use std::collections::BTreeMap;
    let storage = nekos::storage::Storage::open(path).await.unwrap();
    let prompts =
        nekos::config::RuntimeConfigFile::load(std::path::Path::new("runtime.toml")).unwrap();
    let mut review = prompts.review().clone().into_unchecked();
    for task in &mut review.expression_tasks {
        task.enabled = false;
        task.writer_model = "offline".into();
    }
    review.repetition.enabled = false;
    let clients = nekos::orchestrator::Clients {
        draft: OfflineClient,
        revision: OfflineClient,
        audits: review
            .audits
            .iter()
            .map(|a| (a.id.clone(), OfflineClient))
            .collect(),
        verification: OfflineClient,
        revision_continuity: OfflineClient,

        repetition: None,
        expression_tasks: std::collections::BTreeMap::new(),
        planning: BTreeMap::new(),
    };
    nekos::orchestrator::Orchestrator::new(
        storage,
        clients,
        prompts.workflow().clone(),
        None,
        prompts.writer().clone(),
        prompts.revision_writer().clone(),
        review.check().unwrap(),
    )
    .unwrap()
}

#[tokio::test]
async fn executor_changes_selection_only_after_success_and_returns_data() {
    use super::{
        execute::Executor,
        result::{Event, Failure},
    };
    let directory = tempfile::tempdir().unwrap();
    let runtime = offline_runtime(&directory.path().join("game.db")).await;
    let mut executor = Executor::new(&runtime, "嘉祥").await.unwrap();
    assert_eq!(executor.current_session_id(), None);
    let missing = executor.execute(Command::DebugContext).await;
    assert!(matches!(missing.failure, Some(Failure::Command(_))));
    let created = executor.execute(Command::New(None)).await;
    assert!(created.failure.is_none());
    let [Event::SessionCreated { session, .. }] = created.events.as_slice() else {
        panic!("expected session data")
    };
    let selected = session.id.clone();
    assert_eq!(executor.current_session_id(), Some(selected.as_str()));
    let failed = executor
        .execute(Command::SessionLoad("missing-session".into()))
        .await;
    assert!(matches!(failed.failure, Some(Failure::Command(_))));
    assert_eq!(executor.current_session_id(), Some(selected.as_str()));
    assert!(
        executor
            .execute(Command::PlayerSet("香草".into()))
            .await
            .failure
            .is_none()
    );
    let state = executor.execute(Command::DebugState).await;
    let [Event::State(context)] = state.events.as_slice() else {
        panic!("expected structured state")
    };
    assert_eq!(context.session.player_character, "香草");
    let quit = executor.execute(Command::Quit).await;
    assert!(quit.quit);
    assert!(quit.events.is_empty() && quit.failure.is_none());
    assert_eq!(executor.current_session_id(), Some(selected.as_str()));
}

#[tokio::test]
async fn executor_keeps_generation_failure_separate_from_command_failure() {
    use super::{execute::Executor, result::Failure, terminal};
    let directory = tempfile::tempdir().unwrap();
    let runtime = offline_runtime(&directory.path().join("game.db")).await;
    let mut executor = Executor::new(&runtime, "嘉祥").await.unwrap();
    let missing = executor.execute(Command::Turn(String::new())).await;
    assert!(matches!(&missing.failure, Some(Failure::Command(_))));
    let (mut out, mut err) = (Vec::new(), Vec::new());
    terminal::render(&missing, &mut out, &mut err).unwrap();
    assert!(out.is_empty());
    assert!(
        String::from_utf8(err)
            .unwrap()
            .contains("Please correct the input")
    );
    assert!(executor.execute(Command::New(None)).await.failure.is_none());
    let selected = executor.current_session_id().unwrap().to_owned();
    let failed = executor.execute(Command::Turn(String::new())).await;
    assert!(matches!(&failed.failure, Some(Failure::Turn(_))));
    let (mut out, mut err) = (Vec::new(), Vec::new());
    terminal::render(&failed, &mut out, &mut err).unwrap();
    let error = String::from_utf8(err).unwrap();
    assert!(
        error.contains("turn failed (nothing committed):")
            && error.contains("offline writer failure"),
        "{error}"
    );
    assert!(!error.contains("Please correct"));
    assert!(out.is_empty());
    assert_eq!(executor.current_session_id(), Some(selected.as_str()));
    assert!(
        context_storage::transcript(runtime.storage(), &selected)
            .await
            .unwrap()
            .is_empty()
    );
    let attempts = executor.execute(Command::DebugAttempts).await;
    assert!(attempts.failure.is_none());
}

#[test]
fn presentation_preserves_completed_effects_before_a_later_failure() {
    use super::{
        result::{Event, Execution, Failure},
        terminal,
    };
    let execution = Execution {
        events: vec![Event::SceneImported {
            id: "scene".into(),
            path: "scenes/example.toml".into(),
        }],
        quit: false,
        failure: Some(Failure::Command(anyhow::anyhow!("create failed"))),
    };
    let (mut out, mut err) = (Vec::new(), Vec::new());
    terminal::render(&execution, &mut out, &mut err).unwrap();
    assert_eq!(
        String::from_utf8(out).unwrap(),
        "Imported scene scene from scenes/example.toml\n"
    );
    assert_eq!(
        String::from_utf8(err).unwrap(),
        "command failed: create failed\nPlease correct the input and try again.\n"
    );
}
