use super::{
    command::Command,
    files::{export_session, scan_scenes},
};
use nekos::components::scenes::SceneFile;
use nekos::contracts::Usage;
use nekos::repository::Repository;
use std::{collections::HashSet, path::Path};

#[test]
fn command_parser_distinguishes_commands_and_turns() {
    assert_eq!(Command::parse(":quit"), Command::Quit);
    assert_eq!(Command::parse(":continue"), Command::Turn(String::new()));
    assert_eq!(
        Command::parse(":continue extra"),
        Command::Invalid(":continue extra".into())
    );
    assert_eq!(
        Command::parse("嘉祥：*沉默*"),
        Command::Turn("嘉祥：*沉默*".into())
    );
    assert_eq!(Command::parse(":new"), Command::New(None));
    assert_eq!(
        Command::parse(":new bakery"),
        Command::New(Some("bakery".into()))
    );
    assert_eq!(
        Command::parse(":debug attempt latest"),
        Command::DebugAttempt(Some("latest".into()))
    );
    assert_eq!(
        Command::parse("嘉祥：你好。"),
        Command::Turn("嘉祥：你好。".into())
    );
    assert_eq!(
        Command::parse(":unknown"),
        Command::Invalid(":unknown".into())
    );
}

#[test]
fn drama_commands_parse_views_and_leave_invalid_arguments_for_usage_feedback() {
    assert_eq!(Command::parse(":debug drama"), Command::DebugDrama(None));
    for value in ["draw", "history", "json", "d23", "draw extra", ""] {
        assert_eq!(
            Command::parse(&format!(":debug drama {value}")),
            Command::DebugDrama(Some(value.into()))
        );
    }
    assert_eq!(
        Command::parse(":debug dramas"),
        Command::Invalid(":debug dramas".into())
    );
}

#[test]
fn export_command_accepts_spaces_and_requires_a_path() {
    assert_eq!(
        Command::parse(":export exports/my session.md"),
        Command::Export("exports/my session.md".into())
    );
    for input in [":export", ":export   "] {
        assert_eq!(Command::parse(input), Command::Invalid(input.into()));
    }
}

#[tokio::test]
async fn export_includes_branch_ancestors_and_preserves_existing_files() {
    use nekos::storage::Storage;
    use tokio_rusqlite::rusqlite::{Connection, params};

    let directory = tempfile::tempdir().unwrap();
    let database = directory.path().join("game.sqlite3");
    let storage = Storage::open(&database).await.unwrap();
    let parent = Repository::new(&storage)
        .create_session("2026-10-01T09:00:00Z", "canon", "嘉祥")
        .await
        .unwrap();
    let branch = Repository::new(&storage)
        .create_session("2026-10-01T09:00:00Z", "canon", "嘉祥")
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

    let empty = Repository::new(&storage)
        .create_session("2026-10-01T09:00:00Z", "canon", "嘉祥")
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
            ids.insert(scene.id.clone()),
            "duplicate scene id {}",
            scene.id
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
impl nekos::components::writing::client::WriterClient for OfflineClient {
    fn model_name(&self) -> &'static str {
        "offline"
    }
    fn write_context(
        &self,
        _: &str,
        _: &nekos::inference::LogicalContext,
        _: nekos::components::writing::client::WriterOptions,
    ) -> impl std::future::Future<
        Output = nekos::Result<
            nekos::components::writing::client::WriterOutput<nekos::components::writing::TurnDraft>,
        >,
    > {
        std::future::ready(Err(anyhow::anyhow!("offline writer failure")))
    }
}
impl nekos::components::review::client::CorrectorClient for OfflineClient {
    fn model_name(&self) -> &'static str {
        "offline"
    }
    fn audit_task(
        &self,
        _: nekos::components::review::client::AuditTask,
        _: &str,
        _: &str,
        _: &nekos::inference::LogicalContext,
    ) -> impl std::future::Future<
        Output = nekos::Result<
            nekos::components::review::client::CorrectorOutput<
                nekos::components::review::types::AuditResult,
            >,
        >,
    > {
        std::future::ready(Err(anyhow::anyhow!("unexpected audit call")))
    }
    fn verify_context(
        &self,
        _: &str,
        _: &str,
        _: &nekos::inference::LogicalContext,
    ) -> impl std::future::Future<
        Output = nekos::Result<
            nekos::components::review::client::CorrectorOutput<
                nekos::components::review::types::VerificationResult,
            >,
        >,
    > {
        std::future::ready(Err(anyhow::anyhow!("unexpected verification call")))
    }
}
async fn offline_runtime(
    path: &Path,
) -> nekos::orchestrator::Orchestrator<OfflineClient, OfflineClient> {
    use std::{collections::BTreeMap, sync::Arc};
    let storage = nekos::storage::Storage::open(path).await.unwrap();
    let mut prompts = nekos::config::RuntimeConfigFile::load(std::path::Path::new("runtime.toml"))
        .map(nekos::config::StartupConfig::into_data)
        .unwrap();
    prompts.planner = None;
    prompts.drama_designer = None;
    prompts.review.balance.policy = None;
    prompts.review.voice.monitoring = None;
    let client = Arc::new(OfflineClient);
    let clients = nekos::orchestrator::Clients {
        draft: client.clone(),
        revision: client.clone(),
        audits: prompts
            .review
            .audits
            .iter()
            .map(|a| (a.id.clone(), client.clone()))
            .collect(),
        verification: client.clone(),
        revision_continuity: client,
        voice: None,
        balance: None,
        planning: BTreeMap::new(),
    };
    nekos::orchestrator::Orchestrator::new(
        storage,
        clients,
        prompts.workflow,
        prompts.planner,
        prompts.drama_designer,
        prompts.writer,
        prompts.revision_writer,
        prompts.review,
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
    let mut executor = Executor::new(&runtime, "facts", "嘉祥").await.unwrap();
    assert_eq!(executor.current(), None);
    let missing = executor.execute(Command::CanonShow).await;
    assert!(matches!(missing.failure, Some(Failure::Command(_))));
    let created = executor.execute(Command::New(None)).await;
    assert!(created.failure.is_none());
    let [Event::SessionCreated { session, .. }] = created.events.as_slice() else {
        panic!("expected session data")
    };
    let selected = session.id.clone();
    assert_eq!(executor.current(), Some(selected.as_str()));
    let failed = executor
        .execute(Command::SessionLoad("missing-session".into()))
        .await;
    assert!(matches!(failed.failure, Some(Failure::Command(_))));
    assert_eq!(executor.current(), Some(selected.as_str()));
    assert!(
        executor
            .execute(Command::PlayerSet("香草".into()))
            .await
            .failure
            .is_none()
    );
    assert!(
        executor
            .execute(Command::CanonSet("new facts".into()))
            .await
            .failure
            .is_none()
    );
    let state = executor.execute(Command::DebugState).await;
    let [Event::State(context)] = state.events.as_slice() else {
        panic!("expected structured state")
    };
    assert_eq!(context.character_canon, "new facts");
    assert_eq!(context.session.player_character, "香草");
    let quit = executor.execute(Command::Quit).await;
    assert!(quit.quit);
    assert!(quit.events.is_empty() && quit.failure.is_none());
    assert_eq!(executor.current(), Some(selected.as_str()));
}

#[tokio::test]
async fn executor_keeps_generation_failure_separate_from_command_failure() {
    use super::{execute::Executor, output, result::Failure};
    let directory = tempfile::tempdir().unwrap();
    let runtime = offline_runtime(&directory.path().join("game.db")).await;
    let mut executor = Executor::new(&runtime, "facts", "嘉祥").await.unwrap();
    let missing = executor.execute(Command::Turn(String::new())).await;
    assert!(matches!(&missing.failure, Some(Failure::Command(_))));
    let (mut out, mut err) = (Vec::new(), Vec::new());
    output::render(&missing, &mut out, &mut err).unwrap();
    assert!(out.is_empty());
    assert!(
        String::from_utf8(err)
            .unwrap()
            .contains("Please correct the input")
    );
    assert!(executor.execute(Command::New(None)).await.failure.is_none());
    let selected = executor.current().unwrap().to_owned();
    let failed = executor.execute(Command::Turn(String::new())).await;
    assert!(matches!(&failed.failure, Some(Failure::Turn(_))));
    let (mut out, mut err) = (Vec::new(), Vec::new());
    output::render(&failed, &mut out, &mut err).unwrap();
    let error = String::from_utf8(err).unwrap();
    assert!(
        error.contains("turn failed (nothing committed): offline writer failure"),
        "{error}"
    );
    assert!(!error.contains("Please correct"));
    assert!(out.is_empty());
    assert_eq!(executor.current(), Some(selected.as_str()));
    assert!(
        runtime
            .repository()
            .transcript(&selected)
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
        output,
        result::{Event, Execution, Failure},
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
    output::render(&execution, &mut out, &mut err).unwrap();
    assert_eq!(
        String::from_utf8(out).unwrap(),
        "Imported scene scene from scenes/example.toml\n"
    );
    assert_eq!(
        String::from_utf8(err).unwrap(),
        "command failed: create failed\nPlease correct the input and try again.\n"
    );
}
