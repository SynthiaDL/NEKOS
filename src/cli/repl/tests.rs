use super::{
    command::{Command, DramaAction, PlanningAction},
    files::{export_session, scan_scenes},
};
use nekos::components::context::persistence as context_storage;
use nekos::components::scenes::SceneFile;
use nekos::components::sessions;
use nekos_contracts::Usage;
use std::{collections::HashSet, path::Path, path::PathBuf};

#[test]
fn startup_banner_without_session_shows_scene_list_command() {
    let mut out = Vec::new();
    super::terminal::render_banner(&mut out, None).unwrap();
    assert!(String::from_utf8(out).unwrap().contains(":scene list"));
}

#[test]
fn command_parser_parses_core_repl_commands() {
    for (input, expected) in [
        (":quit", Command::Quit),
        (":continue", Command::Continue),
        (":retry", Command::Retry),
        (
            ":choose 2",
            Command::Choose {
                index: 2,
                edit: false,
            },
        ),
        (":session new", Command::SessionNew(None)),
        (
            ":session new bakery",
            Command::SessionNew(Some(super::command::SessionSceneSource::Id("bakery".into()))),
        ),
        (
            ":session new --file my-scene.toml",
            Command::SessionNew(Some(super::command::SessionSceneSource::File(
                "my-scene.toml".into(),
            ))),
        ),
        (":scene list", Command::SceneList),
        (":session list", Command::SessionList),
        (":session load abc", Command::SessionLoad("abc".into())),
        (":player", Command::PlayerShow),
        (
            ":fork turn-1",
            Command::Fork {
                turn: Some("turn-1".into()),
                before: None,
            },
        ),
        (
            ":fork --before turn-1",
            Command::Fork {
                turn: None,
                before: Some("turn-1".into()),
            },
        ),
        (
            ":fork",
            Command::Fork {
                turn: None,
                before: None,
            },
        ),
    ] {
        assert_eq!(Command::parse(input).unwrap(), expected, "{input}");
    }
}

#[test]
fn command_parser_parses_debug_commands() {
    for (input, expected) in [
        (":debug state", Command::DebugState),
        (":debug planning", Command::DebugPlanning(None)),
        (
            ":debug planning background",
            Command::DebugPlanning(Some(PlanningAction::Background)),
        ),
        (":debug context", Command::DebugContext),
        (":debug config", Command::DebugConfig),
        (":debug lanes", Command::DebugLanes),
        (
            ":debug history",
            Command::DebugHistory {
                all: false,
                limit: None,
                turn: None,
            },
        ),
        (
            ":debug attempts",
            Command::DebugAttempts {
                all: false,
                limit: None,
                kind: None,
                status: None,
            },
        ),
        (
            ":debug attempt",
            Command::DebugAttempt {
                selector: None,
                turn: None,
                kind: None,
                stage: None,
                input: false,
            },
        ),
        (
            ":debug attempt latest",
            Command::DebugAttempt {
                selector: Some("latest".into()),
                turn: None,
                kind: None,
                stage: None,
                input: false,
            },
        ),
        (
            ":debug attempt --input",
            Command::DebugAttempt {
                selector: None,
                turn: None,
                kind: None,
                stage: None,
                input: true,
            },
        ),
        (":debug drama   ", Command::DebugDrama(None)),
        (
            ":debug drama draw",
            Command::DebugDrama(Some(DramaAction::Draw)),
        ),
        (
            ":debug drama show d23",
            Command::DebugDrama(Some(DramaAction::Show("d23".into()))),
        ),
    ] {
        assert_eq!(Command::parse(input).unwrap(), expected, "{input}");
    }
}

#[test]
fn command_parser_parses_turns_and_escapes() {
    for (input, expected) in [
        ("嘉祥：*沉默*", "嘉祥：*沉默*"),
        ("嘉祥：你好。", "嘉祥：你好。"),
        (r"unclosed ' quote ", r"unclosed ' quote "),
        ("  ordinary text  ", "  ordinary text  "),
        ("1", "1"),
        ("2", "2"),
        ("::嘉祥：你好", ":嘉祥：你好"),
        (":::triple", "::triple"),
    ] {
        assert_eq!(
            Command::parse(input).unwrap(),
            Command::Turn(expected.into()),
            "{input}"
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
            Command::Export {
                force: false,
                path: "exports/my session.md".into(),
            }
        );
    }
    assert_eq!(
        Command::parse(":export --force target.md").unwrap(),
        Command::Export {
            force: true,
            path: "target.md".into(),
        }
    );
    assert_eq!(
        Command::parse(":player '山田 太郎'").unwrap(),
        Command::PlayerSet("山田 太郎".into())
    );
    assert_eq!(
        Command::parse(":session new --file 'my scene.toml'").unwrap(),
        Command::SessionNew(Some(super::command::SessionSceneSource::File(
            "my scene.toml".into()
        )))
    );
    assert_eq!(
        Command::parse(":session new -f 'my scene.toml'").unwrap(),
        Command::SessionNew(Some(super::command::SessionSceneSource::File(
            "my scene.toml".into()
        )))
    );
    assert_eq!(
        Command::parse(":export -- -notes.md").unwrap(),
        Command::Export {
            force: false,
            path: "-notes.md".into(),
        }
    );
    assert_eq!(
        Command::parse(r":export 'C:\notes\session.md'").unwrap(),
        Command::Export {
            force: false,
            path: r"C:\notes\session.md".into(),
        }
    );
    assert_eq!(
        Command::parse(":export '$HOME/*.md'").unwrap(),
        Command::Export {
            force: false,
            path: "$HOME/*.md".into(),
        }
    );
}

#[test]
fn invalid_commands_return_diagnostics_without_exiting() {
    for input in [
        ":",
        ":unknown",
        ":new",
        ":load",
        ":canon facts",
        ":continue extra",
        ":quit extra",
        ":retry extra",
        ":choose",
        ":choose not_a_number",
        ":scene",
        ":scene load my.toml",
        ":scene list extra",
        ":session new bakery --file my.toml",
        ":session new --file",
        ":export",
        ":export   ",
        ":export my session.md",
        ":player 山田 太郎",
        ":fork 1 --before 2",
        ":debug",
        ":debug dramas",
        ":debug drama draw extra",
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
        (":scene --help", "list"),
        (":session new --help", "--file"),
        (":debug --help", "attempts"),
        (":debug drama --help", "draw"),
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
async fn export_includes_branch_ancestors_and_supports_force() {
    use nekos_storage::Storage;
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
                 VALUES (?1, ?2, ?3, ?1, ?4, ?5, '2026-10-01T09:01:00Z', '[]')",
            params![id, session, previous, sequence, input],
        )
        .unwrap();
        db.execute(
            "INSERT INTO commit_documents VALUES (?1, 'nekos.narrative', 2, json_object('elapsed_minutes', 0, 'narrative', ?2))",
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
    let nested_output = directory.path().join("subdir/nested/猫娘 session.md");
    // Auto-create parent directory and succeed
    assert_eq!(
        export_session(
            &context_storage::load_context(&storage, &branch.id)
                .await
                .unwrap(),
            &nested_output,
            false
        )
        .await
        .unwrap(),
        2
    );
    let text = std::fs::read_to_string(&nested_output).unwrap();
    assert!(text.contains(&branch.id));
    assert!(text.contains("嘉祥：早安。\n*伸懒腰*"));
    assert!(text.contains("香草：早安。\n\n巧克力：喵！"));
    assert!(text.contains("### Player input\n\n(continue)"));
    assert!(text.find("## Turn 1").unwrap() < text.find("## Turn 2").unwrap());
    assert!(!text.contains("SIBLING MUST NOT APPEAR"));

    // Overwrite without force fails
    assert!(
        export_session(
            &context_storage::load_context(&storage, &branch.id)
                .await
                .unwrap(),
            &nested_output,
            false
        )
        .await
        .is_err()
    );
    // Overwrite with force succeeds
    assert_eq!(
        export_session(
            &context_storage::load_context(&storage, &branch.id)
                .await
                .unwrap(),
            &nested_output,
            true
        )
        .await
        .unwrap(),
        2
    );
}

#[tokio::test]
async fn export_handles_empty_session_and_missing_session() {
    use nekos_storage::Storage;

    let directory = tempfile::tempdir().unwrap();
    let database = directory.path().join("game.sqlite3");
    let storage = Storage::open(&database).await.unwrap();

    let empty = sessions::create_session(&storage, "2026-10-01T09:00:00Z", "嘉祥")
        .await
        .unwrap();
    let empty_output = directory.path().join("empty.md");
    assert_eq!(
        export_session(
            &context_storage::load_context(&storage, &empty.id)
                .await
                .unwrap(),
            &empty_output,
            false
        )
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
        context_storage::load_context(&storage, "missing")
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
fn usage_summaries_include_cached_and_write_tokens() {
    let usages = [
        Usage {
            input_tokens: 10,
            cached_input_tokens: 6,
            cache_write_input_tokens: 2,
            output_tokens: 3,
            visible_output_tokens: 2,
            reasoning_tokens: 1,
            total_tokens: 13,
        },
        Usage {
            input_tokens: 20,
            cached_input_tokens: 15,
            cache_write_input_tokens: 5,
            output_tokens: 4,
            visible_output_tokens: 1,
            reasoning_tokens: 3,
            total_tokens: 24,
        },
    ];
    let total: Usage = usages.iter().sum();
    assert_eq!(total.input_tokens, 30);
    assert_eq!(total.cached_input_tokens, 21);
    assert_eq!(total.cache_write_input_tokens, 7);
    assert_eq!(total.output_tokens, 7);
    assert_eq!(total.visible_output_tokens, 3);
    assert_eq!(total.reasoning_tokens, 4);
    assert_eq!(total.total_tokens, 37);
}

// These tests execute commands without a terminal. Unexpected model calls fail locally.
struct OfflineClient;
impl nekos_inference::types::StructuredClient for OfflineClient {
    fn model_name(&self) -> &'static str {
        "offline"
    }
    fn backend_name(&self) -> &'static str {
        "offline"
    }
    fn complete(
        &self,
        _: nekos_inference::types::StructuredRequest,
    ) -> nekos_inference::types::CacheFuture<
        '_,
        nekos_inference::types::ModelOutput<serde_json::Value>,
    > {
        Box::pin(std::future::ready(Err(
            nekos_inference::Error::InvalidModelOutput("offline writer failure".into()),
        )))
    }
}
/// Load the component files used by offline REPL fixtures without resolving
/// credentials, provider binaries, or backend work directories.
struct ReplComponentConfig {
    workflow: nekos::orchestrator::config::CheckedWorkflowConfig,
    writer: nekos::components::writing::config::CheckedWritingConfig,
    revision_writer: nekos::components::writing::config::CheckedWritingConfig,
    review: nekos::components::review::config::CheckedReviewConfig,
    options: nekos::components::options::CheckedOptionsConfig,
}
fn repl_component_config() -> ReplComponentConfig {
    #[derive(serde::Deserialize)]
    struct ComponentFiles {
        workflow: nekos::orchestrator::config::WorkflowConfig,
        writing_config: PathBuf,
        review_config: PathBuf,
        options_config: PathBuf,
    }
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let files: ComponentFiles = toml::from_str(include_str!("../../../runtime.toml")).unwrap();
    let writing_path = root.join(files.writing_config);
    let writing_base = writing_path.parent().unwrap();
    let writing =
        nekos::components::writing::config::file::WritingConfigFile::load(&writing_path).unwrap();
    let review_path = root.join(files.review_config);
    let options_path = root.join(files.options_config);
    ReplComponentConfig {
        workflow: files.workflow.check().unwrap(),
        writer: writing.draft(writing_base).unwrap(),
        revision_writer: writing.revision(writing_base).unwrap(),
        review: nekos::components::review::config::file::ReviewConfigFile::load(&review_path)
            .unwrap()
            .resolve(review_path.parent().unwrap())
            .unwrap(),
        options: nekos::components::options::config::file::OptionsConfigFile::load_checked(
            &options_path,
        )
        .unwrap(),
    }
}

async fn offline_runtime(
    path: &Path,
) -> nekos::orchestrator::Orchestrator<OfflineClient, OfflineClient, nekos_inference::InferenceClient>
{
    offline_runtime_with_options(path, None).await
}
async fn offline_runtime_with_options(
    path: &Path,
    options_client: Option<Box<dyn nekos_inference::types::StructuredClient>>,
) -> nekos::orchestrator::Orchestrator<OfflineClient, OfflineClient, nekos_inference::InferenceClient>
{
    use std::collections::BTreeMap;
    let storage = nekos_storage::Storage::open(path).await.unwrap();
    let prompts = repl_component_config();
    let mut review = prompts.review.clone().into_unchecked();
    review.expression_tasks = std::mem::take(&mut review.expression_tasks)
        .into_iter()
        .map(|task| {
            let mut task = task.into_unchecked();
            task.enabled = false;
            task.writer_model = "offline".into();
            task.check().unwrap()
        })
        .collect();
    review.repetition.enabled = false;
    let mut options = prompts.options.clone().into_unchecked();
    options.enabled = options_client.is_some();
    options.option_count = 1;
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
        options: options_client,
        expression_tasks: std::collections::BTreeMap::new(),
        planning: BTreeMap::new(),
    };
    nekos::orchestrator::Orchestrator::new(
        storage,
        clients,
        prompts.workflow.clone(),
        None,
        prompts.writer.clone(),
        prompts.revision_writer.clone(),
        review.check().unwrap(),
        options.check().unwrap(),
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
    let mut executor = Executor::new(&runtime, "嘉祥", PathBuf::from("scenes"))
        .await
        .unwrap();
    assert_eq!(executor.current_session_id(), None);
    let missing = executor.execute(Command::DebugContext).await;
    assert!(matches!(missing.failure, Some(Failure::Command(_))));
    let created = executor.execute(Command::SessionNew(None)).await;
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
    let mut executor = Executor::new(&runtime, "嘉祥", PathBuf::from("scenes"))
        .await
        .unwrap();
    let missing = executor.execute(Command::Turn(String::new())).await;
    assert!(matches!(&missing.failure, Some(Failure::Command(_))));
    let (mut out, mut err) = (Vec::new(), Vec::new());
    terminal::render(&missing, &mut out, &mut err).unwrap();
    assert!(out.is_empty());
    assert!(String::from_utf8(err).unwrap().contains("请修正输入后重试"));
    assert!(
        executor
            .execute(Command::SessionNew(None))
            .await
            .failure
            .is_none()
    );
    let selected = executor.current_session_id().unwrap().to_owned();
    let failed = executor.execute(Command::Turn(String::new())).await;
    assert!(matches!(&failed.failure, Some(Failure::Turn(_))));
    let (mut out, mut err) = (Vec::new(), Vec::new());
    terminal::render(&failed, &mut out, &mut err).unwrap();
    let error = String::from_utf8(err).unwrap();
    assert!(
        error.contains("回合执行失败（未提交任何变更）:")
            && error.contains("offline writer failure"),
        "{error}"
    );
    assert!(!error.contains("请修正输入后重试"));
    assert!(out.is_empty());
    assert_eq!(executor.current_session_id(), Some(selected.as_str()));
    assert!(
        context_storage::transcript(runtime.storage(), &selected)
            .await
            .unwrap()
            .is_empty()
    );
    let attempts = executor
        .execute(Command::DebugAttempts {
            all: false,
            limit: None,
            kind: None,
            status: None,
        })
        .await;
    assert!(attempts.failure.is_none());
}

#[test]
fn presentation_preserves_completed_effects_before_a_later_failure() {
    use super::{
        result::{Event, Execution, Failure},
        terminal,
    };
    let execution = Execution {
        events: vec![Event::PlayerSet("嘉祥".into())],
        quit: false,
        failure: Some(Failure::Command(anyhow::anyhow!("create failed"))),
    };
    let (mut out, mut err) = (Vec::new(), Vec::new());
    terminal::render(&execution, &mut out, &mut err).unwrap();
    assert_eq!(
        String::from_utf8(out).unwrap(),
        "主控角色已设置为：嘉祥\n"
    );
    assert_eq!(
        String::from_utf8(err).unwrap(),
        "命令执行失败: create failed\n请修正输入后重试。\n"
    );
}

#[tokio::test]
async fn retry_and_choose_guards_work_properly() {
    use super::{execute::Executor, result::Failure};
    let directory = tempfile::tempdir().unwrap();
    let runtime = offline_runtime(&directory.path().join("game.db")).await;
    let mut executor = Executor::new(&runtime, "嘉祥", PathBuf::from("scenes"))
        .await
        .unwrap();
    assert!(
        executor
            .execute(Command::SessionNew(None))
            .await
            .failure
            .is_none()
    );

    // Retry when nothing has failed yet
    let retry = executor.execute(Command::Retry).await;
    assert!(
        matches!(&retry.failure, Some(Failure::Command(err)) if err.to_string().contains("没有可重试"))
    );

    // Choose when there are no options
    let choose = executor
        .execute(Command::Choose {
            index: 1,
            edit: false,
        })
        .await;
    assert!(
        matches!(&choose.failure, Some(Failure::Command(err)) if err.to_string().contains("没有可供选择"))
    );
}

#[tokio::test]
async fn debug_config_and_lanes_return_structured_data() {
    use super::{execute::Executor, result::Event};
    use nekos_contracts::backend::{Authority, BackendConversation, ConversationState};
    let directory = tempfile::tempdir().unwrap();
    let runtime = offline_runtime(&directory.path().join("game.db")).await;
    let mut executor = Executor::new(&runtime, "嘉祥", PathBuf::from("scenes"))
        .await
        .unwrap();
    assert!(
        executor
            .execute(Command::SessionNew(None))
            .await
            .failure
            .is_none()
    );

    let config_res = executor.execute(Command::DebugConfig).await;
    assert!(config_res.failure.is_none());
    assert!(matches!(config_res.events.as_slice(), [Event::Config(_)]));

    let session_id = executor.current_session_id().unwrap().to_owned();
    let lane = BackendConversation {
        key: "old".into(),
        owner_id: "runtime".into(),
        invocation_id: "old".into(),
        backend: "fixture".into(),
        model: "tester".into(),
        fingerprint: "fp".into(),
        backend_identity: "backend".into(),
        handle: Some("handle".into()),
        state: ConversationState::Clean,
        anchor_entry_id: None,
        synced_entry_ids: vec![],
        history_count: 0,
        history_digest: String::new(),
        calls: 1,
        compaction_generation: 0,
        last_input_tokens: None,
        last_used_at: None,
        authority: Authority {
            session_id: session_id.clone(),
            lane: "writer".into(),
            context_revision: 0,
            parent_turn_id: None,
            attempt_id: None,
            request_id: "request".into(),
            committed_turn_ids: vec![],
        },
    };
    runtime
        .storage()
        .save_backend_conversation(lane.clone())
        .await
        .unwrap();
    runtime
        .storage()
        .set_player_character(&session_id, "时雨")
        .await
        .unwrap();
    let mut current = lane;
    current.key = "current".into();
    current.authority.context_revision = 1;
    runtime
        .storage()
        .save_backend_conversation(current.clone())
        .await
        .unwrap();
    current.key = "different-head".into();
    current.authority.parent_turn_id = Some("other".into());
    runtime
        .storage()
        .save_backend_conversation(current)
        .await
        .unwrap();
    let lanes_res = executor.execute(Command::DebugLanes).await;
    assert!(
        matches!(lanes_res.events.as_slice(), [Event::Lanes { boundary, lanes, .. }] if
        boundary.context_revision == 1 && boundary.head.is_none() && lanes.len() == 1 && lanes[0].key == "current")
    );
}

#[test]
fn tab_completion_completes_commands_scenes_and_sessions() {
    use super::terminal::ReplHelper;
    use rustyline::completion::Completer;

    let history = rustyline::history::DefaultHistory::new();
    let ctx = rustyline::Context::new(&history);
    let helper = ReplHelper {
        file_completer: rustyline::completion::FilenameCompleter::new(),
        scene_ids: vec!["bakery".into(), "beach".into(), "cafe".into()],
        session_ids: vec!["11223344".into(), "55667788".into()],
    };

    // Command prefix completion
    let (start, matches) = helper.complete(":sess", 5, &ctx).unwrap();
    assert_eq!(start, 0);
    let displays: Vec<_> = matches.iter().map(|m| m.display.as_str()).collect();
    assert_eq!(
        displays,
        vec![
            ":session",
            ":session list",
            ":session new",
            ":session new --file",
            ":session load",
        ]
    );

    // Subcommand completion
    let (start, matches) = helper.complete(":debug dr", 9, &ctx).unwrap();
    assert_eq!(start, 0);
    let displays: Vec<_> = matches.iter().map(|m| m.display.as_str()).collect();
    assert_eq!(
        displays,
        vec![
            ":debug drama",
            ":debug drama draw",
            ":debug drama history",
            ":debug drama json",
            ":debug drama show"
        ]
    );

    // Scene ID completion for :session new
    let (start, matches) = helper.complete(":session new b", 14, &ctx).unwrap();
    assert_eq!(start, 13);
    let displays: Vec<_> = matches.iter().map(|m| m.display.as_str()).collect();
    assert_eq!(displays, vec!["bakery", "beach"]);

    // Session short ID completion for :session load
    let (start, matches) = helper.complete(":session load 5", 15, &ctx).unwrap();
    assert_eq!(start, 14);
    let displays: Vec<_> = matches.iter().map(|m| m.display.as_str()).collect();
    assert_eq!(displays, vec!["55667788"]);

    // Extra spaces in :session load and :session new
    let (start, matches) = helper.complete(":session load   5", 17, &ctx).unwrap();
    assert_eq!(start, 16);
    let displays: Vec<_> = matches.iter().map(|m| m.display.as_str()).collect();
    assert_eq!(displays, vec!["55667788"]);

    let (start, matches) = helper.complete(":session new   b", 16, &ctx).unwrap();
    assert_eq!(start, 15);
    let displays: Vec<_> = matches.iter().map(|m| m.display.as_str()).collect();
    assert_eq!(displays, vec!["bakery", "beach"]);

    // Command option completion for :session new --file and :export --force
    let (start, matches) = helper.complete(":session new --f", 16, &ctx).unwrap();
    assert_eq!(start, 0);
    let displays: Vec<_> = matches.iter().map(|m| m.display.as_str()).collect();
    assert_eq!(displays, vec![":session new --file"]);

    let (start, matches) = helper.complete(":export --f", 11, &ctx).unwrap();
    assert_eq!(start, 0);
    let displays: Vec<_> = matches.iter().map(|m| m.display.as_str()).collect();
    assert_eq!(displays, vec![":export --force"]);

    // File completion for :export, :export --force, :export -f, and :session new --file/-f
    assert!(helper.complete(":export ", 8, &ctx).is_ok());
    assert!(helper.complete(":export --force ", 16, &ctx).is_ok());
    assert!(helper.complete(":export -f ", 11, &ctx).is_ok());
    assert!(helper.complete(":session new --file ", 20, &ctx).is_ok());
    assert!(helper.complete(":session new -f ", 16, &ctx).is_ok());
}

async fn populate_two_turn_session<
    W: nekos_inference::types::StructuredClient,
    C: nekos_inference::types::StructuredClient,
    P: nekos_inference::types::StructuredClient,
>(
    runtime: &nekos::orchestrator::Orchestrator<W, C, P>,
    db_path: &Path,
) -> String {
    use super::execute::Executor;
    use tokio_rusqlite::rusqlite::{Connection, params};

    let mut executor = Executor::new(runtime, "嘉祥", PathBuf::from("scenes"))
        .await
        .unwrap();
    assert!(
        executor
            .execute(Command::SessionNew(None))
            .await
            .failure
            .is_none()
    );
    let original_id = executor.current_session_id().unwrap().to_owned();

    let db = Connection::open(db_path).unwrap();
    db.execute(
        "INSERT INTO turns(id, session_id, parent_turn_id, request_id,
             turn_sequence, user_input, end_time, usage_json)
         VALUES ('turn-1', ?1, NULL, 'req-1', 1, '早安', '2026-10-01T09:00:00Z', '[]'),
                ('turn-2', ?1, 'turn-1', 'req-2', 2, '散步', '2026-10-01T09:05:00Z', '[]')",
        params![original_id],
    )
    .unwrap();
    db.execute(
        "INSERT INTO commit_documents VALUES
         ('turn-1', 'nekos.narrative', 2, json_object('elapsed_minutes', 0, 'narrative', '香草：早安。')),
         ('turn-2', 'nekos.narrative', 2, json_object('elapsed_minutes', 0, 'narrative', '香草：去公园。'))",
        [],
    )
    .unwrap();
    db.execute(
        "UPDATE session_last_turns SET last_turn_id='turn-2' WHERE session_id=?1",
        [&original_id],
    )
    .unwrap();
    original_id
}

#[tokio::test]
async fn fork_command_execution_covers_head_and_sequence_selectors() {
    use super::execute::Executor;

    let directory = tempfile::tempdir().unwrap();
    let db_path = directory.path().join("game.db");
    let runtime = offline_runtime(&db_path).await;
    let original_id = populate_two_turn_session(&runtime, &db_path).await;
    let mut executor = Executor::new(&runtime, "嘉祥", PathBuf::from("scenes"))
        .await
        .unwrap();
    assert!(
        executor
            .execute(Command::SessionLoad(original_id.clone()))
            .await
            .failure
            .is_none()
    );

    // 1. Parameterless :fork forks at current HEAD (keeps both turns)
    let fork_head = executor
        .execute(Command::Fork {
            turn: None,
            before: None,
        })
        .await;
    assert!(fork_head.failure.is_none());
    let head_fork_id = executor.current_session_id().unwrap().to_owned();
    assert_ne!(head_fork_id, original_id);
    let head_history = runtime.storage().history(&head_fork_id).await.unwrap();
    assert_eq!(head_history.len(), 2);

    // Switch back to original
    assert!(
        executor
            .execute(Command::SessionLoad(original_id.clone()))
            .await
            .failure
            .is_none()
    );

    // 2. :fork 1 (keeps turn 1 only)
    let fork_turn_1 = executor
        .execute(Command::Fork {
            turn: Some("1".into()),
            before: None,
        })
        .await;
    assert!(fork_turn_1.failure.is_none());
    let fork_1_id = executor.current_session_id().unwrap().to_owned();
    let history_1 = runtime.storage().history(&fork_1_id).await.unwrap();
    assert_eq!(history_1.len(), 1);
    assert_eq!(history_1[0].id, "turn-1");

    // Switch back to original
    assert!(
        executor
            .execute(Command::SessionLoad(original_id.clone()))
            .await
            .failure
            .is_none()
    );

    // 3. :fork 0 (empty fork before turn 1)
    let fork_zero = executor
        .execute(Command::Fork {
            turn: Some("0".into()),
            before: None,
        })
        .await;
    assert!(fork_zero.failure.is_none());
    let fork_0_id = executor.current_session_id().unwrap().to_owned();
    let history_0 = runtime.storage().history(&fork_0_id).await.unwrap();
    assert_eq!(history_0.len(), 0);
}

#[tokio::test]
async fn fork_command_execution_covers_before_and_error_cases() {
    use super::{execute::Executor, result::Failure};

    let directory = tempfile::tempdir().unwrap();
    let db_path = directory.path().join("game.db");
    let runtime = offline_runtime(&db_path).await;
    let original_id = populate_two_turn_session(&runtime, &db_path).await;
    let mut executor = Executor::new(&runtime, "嘉祥", PathBuf::from("scenes"))
        .await
        .unwrap();
    assert!(
        executor
            .execute(Command::SessionLoad(original_id.clone()))
            .await
            .failure
            .is_none()
    );

    // 4. :fork --before 2 (forks before turn 2, keeps turn 1)
    let fork_before_2 = executor
        .execute(Command::Fork {
            turn: None,
            before: Some("2".into()),
        })
        .await;
    assert!(fork_before_2.failure.is_none());
    let before_2_id = executor.current_session_id().unwrap().to_owned();
    let history_before_2 = runtime.storage().history(&before_2_id).await.unwrap();
    assert_eq!(history_before_2.len(), 1);
    assert_eq!(history_before_2[0].id, "turn-1");

    // 5. :fork --before 0 errors
    let err_before_0 = executor
        .execute(Command::Fork {
            turn: None,
            before: Some("0".into()),
        })
        .await;
    assert!(
        matches!(&err_before_0.failure, Some(Failure::Command(err)) if err.to_string().contains("无法在第 0 轮之前分叉"))
    );

    // 6. Out of range sequence errors
    let err_out_of_range = executor
        .execute(Command::Fork {
            turn: Some("99".into()),
            before: None,
        })
        .await;
    assert!(
        matches!(&err_out_of_range.failure, Some(Failure::Command(err)) if err.to_string().contains("超出范围"))
    );
}

#[tokio::test]
async fn turn_cancellation_persists_attempt_and_supports_retry() {
    use super::{execute::Executor, result::Event};
    use nekos_contracts::persistence::AttemptStatus;

    let directory = tempfile::tempdir().unwrap();
    let runtime = offline_runtime(&directory.path().join("game.db")).await;
    let mut executor = Executor::new(&runtime, "嘉祥", PathBuf::from("scenes"))
        .await
        .unwrap();
    assert!(
        executor
            .execute(Command::SessionNew(None))
            .await
            .failure
            .is_none()
    );
    let session_id = executor.current_session_id().unwrap().to_owned();

    // Trigger turn with pre-cancelled channel
    let (cancel_tx, cancel_rx) = tokio::sync::oneshot::channel();
    cancel_tx.send(()).unwrap();

    let execution = executor
        .execute_with(Command::Turn("你好".into()), &|_| {}, Some(cancel_rx))
        .await;
    assert!(execution.failure.is_none());
    assert!(
        execution
            .events
            .iter()
            .any(|e| matches!(e, Event::TurnCancelled)),
        "cancellation event must be present"
    );

    // Storage attempt status should be Cancelled
    let attempts = runtime.storage().attempts(&session_id).await.unwrap();
    assert_eq!(attempts.len(), 1);
    assert_eq!(attempts[0].status, AttemptStatus::Cancelled);

    // Cancelled turn is retryable via :retry
    let retry_exec = executor.execute(Command::Retry).await;
    assert!(retry_exec.failure.is_some());
    let attempts_after_retry = runtime.storage().attempts(&session_id).await.unwrap();
    assert_eq!(attempts_after_retry.len(), 2);
}

#[tokio::test]
async fn debug_attempts_status_filter_validation_and_total_count() {
    use super::{
        execute::Executor,
        result::{Event, Failure},
    };

    let directory = tempfile::tempdir().unwrap();
    let runtime = offline_runtime(&directory.path().join("game.db")).await;
    let mut executor = Executor::new(&runtime, "嘉祥", PathBuf::from("scenes"))
        .await
        .unwrap();
    assert!(
        executor
            .execute(Command::SessionNew(None))
            .await
            .failure
            .is_none()
    );

    // 1. Invalid status returns clear error
    let invalid = executor
        .execute(Command::DebugAttempts {
            all: false,
            limit: None,
            kind: None,
            status: Some("canceled".into()),
        })
        .await;
    assert!(
        matches!(&invalid.failure, Some(Failure::Command(err)) if err.to_string().contains("无效的状态过滤参数: canceled"))
    );

    // 2. Cancel a turn so we have 1 cancelled attempt
    let (cancel_tx, cancel_rx) = tokio::sync::oneshot::channel();
    cancel_tx.send(()).unwrap();
    executor
        .execute_with(Command::Turn("你好".into()), &|_| {}, Some(cancel_rx))
        .await;

    // Fail a turn so we have 1 failed attempt
    executor.execute(Command::Turn("再见".into())).await;

    // Filter by cancelled: total should be 1, not 2
    let cancelled_res = executor
        .execute(Command::DebugAttempts {
            all: false,
            limit: None,
            kind: None,
            status: Some("cancelled".into()),
        })
        .await;
    assert!(cancelled_res.failure.is_none());
    let [Event::Attempts { total, rows }] = cancelled_res.events.as_slice() else {
        panic!("expected Event::Attempts");
    };
    assert_eq!(*total, 1);
    assert_eq!(rows.len(), 1);

    // Filter by failed: total should be 1
    let failed_res = executor
        .execute(Command::DebugAttempts {
            all: false,
            limit: None,
            kind: None,
            status: Some("failed".into()),
        })
        .await;
    assert!(failed_res.failure.is_none());
    let [Event::Attempts { total, rows }] = failed_res.events.as_slice() else {
        panic!("expected Event::Attempts");
    };
    assert_eq!(*total, 1);
    assert_eq!(rows.len(), 1);

    // Filter by running: total should be 0
    let running_res = executor
        .execute(Command::DebugAttempts {
            all: false,
            limit: None,
            kind: None,
            status: Some("running".into()),
        })
        .await;
    let [Event::Attempts { total, rows }] = running_res.events.as_slice() else {
        panic!("expected Event::Attempts");
    };
    assert_eq!(*total, 0);
    assert_eq!(rows.len(), 0);
}

#[test]
fn debug_state_and_config_and_planning_render_details() {
    use super::terminal::{render_config, render_planning, render_state};
    use nekos::components::context::StoryContext;
    use nekos::components::planning::state::PlanningState;
    use nekos::orchestrator::{
        DebugAuditBinding, DebugConfigInfo, DebugModelBinding, DebugRepetitionConfig,
        DebugTaskBinding,
    };
    use nekos_contracts::persistence::Session;

    // 1. render_state includes revision={}
    let mut state_out = Vec::new();
    let context = StoryContext {
        session: Session {
            id: "01932345-aaaa-bbbb-cccc-111122223333".into(),
            scene_id: Some("bakery".into()),
            player_character: "嘉祥".into(),
            last_turn_id: None,
            context_revision: 42,
            fork_origin: None,
        },
        scene_context: "scene context".into(),
        current_time: "2026-01-01T00:00:00Z".into(),
        transcript: vec![],
    };
    render_state(&mut state_out, &context).unwrap();
    let state_str = String::from_utf8(state_out).unwrap();
    assert!(state_str.contains("revision=42"), "{state_str}");

    // 2. render_config includes backend cache strategies, history policies, prefix scopes, and windows
    use nekos::components::context::HistoryPolicy;
    use nekos::orchestrator::{
        DebugBackendCacheStrategy, DebugExpressionTaskBinding, DebugPlanningWindowsConfig,
    };
    let mut config_out = Vec::new();
    let config = DebugConfigInfo {
        backend_environments: vec!["test：直连；内置根证书".into()],
        backend_cache_strategies: vec![
            DebugBackendCacheStrategy {
                backend: "antigravity".into(),
                cache_strategy: nekos_contracts::backend::CacheStrategyKind::ExplicitCrossSession,
            },
            DebugBackendCacheStrategy {
                backend: "codex-app-server".into(),
                cache_strategy: nekos_contracts::backend::CacheStrategyKind::ExplicitCrossSession,
            },
        ],
        context_limits: vec![nekos::orchestrator::DebugContextLimit {
            backend: "backend_w".into(),
            model: "model_w".into(),
            context_window: 512_000,
            warn_ratio: 0.80,
            error_ratio: 0.90,
            warn_tokens: 409_600,
            error_tokens: 460_800,
        }],
        database_path: std::path::PathBuf::from("game.db"),
        max_revision_rounds: 3,
        writer_binding: DebugModelBinding {
            backend: "backend_w".into(),
            model: "model_w".into(),
        },
        writer_history: HistoryPolicy::Full,
        revision_writer_binding: DebugModelBinding {
            backend: "backend_rw".into(),
            model: "model_rw".into(),
        },
        revision_writer_history: HistoryPolicy::Full,
        verification_binding: DebugModelBinding {
            backend: "backend_v".into(),
            model: "model_v".into(),
        },
        verification_history: HistoryPolicy::Full,
        verification_prefix_scope: "review_full".into(),
        revision_continuity_binding: DebugModelBinding {
            backend: "backend_c".into(),
            model: "model_c".into(),
        },
        revision_continuity_history: HistoryPolicy::Full,
        revision_continuity_prefix_scope: "review_full".into(),
        audit_bindings: vec![DebugAuditBinding {
            id: "continuity".into(),
            world: nekos::components::review::config::AuditWorldMode::Review,
            history: HistoryPolicy::Full,
            prefix_scope: "review_full".into(),
            binding: DebugModelBinding {
                backend: "audit_backend".into(),
                model: "audit_model".into(),
            },
        }],
        repetition: DebugRepetitionConfig {
            enabled: true,
            history: HistoryPolicy::Compact {
                compaction_limit: 55_000,
                retain_turns: 16,
            },
            recent_window: 8,
            focus_window: 4,
            replay_window: 16,
        },
        repetition_binding: Some(DebugModelBinding {
            backend: "rep_backend".into(),
            model: "rep_model".into(),
        }),
        expression_tasks: vec![DebugExpressionTaskBinding {
            id: "expression".into(),
            enabled: true,
            history: HistoryPolicy::Compact {
                compaction_limit: 55_000,
                retain_turns: 5,
            },
            recent_turns: 5,
            binding: DebugModelBinding {
                backend: "expression_backend".into(),
                model: "expression_model".into(),
            },
        }],
        planner_enabled: true,
        background_context: Some(nekos::orchestrator::DebugBackgroundContextConfig {
            history: HistoryPolicy::Full,
            prefix_scope: "background_full".into(),
        }),
        planning_windows: Some(DebugPlanningWindowsConfig {
            persona_metric_window: 8,
            relationships_opportunity_window: 8,
            characterizations_metric_window: 8,
        }),
        planning_tasks: vec![DebugTaskBinding {
            id: "background".into(),
            enabled: false,
            history: Some(HistoryPolicy::Full),
            binding: DebugModelBinding {
                backend: "planning_backend".into(),
                model: "planning_model".into(),
            },
        }],
        drama_enabled: true,
        counterpart_selection: Some(
            nekos::components::planning::drama::CounterpartSelectionConfig::CorePartnerBias {
                partner_pairs: vec![["甲".into(), "乙".into()]],
                include_player: true,
                core_share: 0.25,
            },
        ),
        facet_comedy: Some(nekos::orchestrator::DebugFacetComedyConfig {
            enabled: true,
            probability: 0.25,
            eligible_facets: 23,
            total_facets: 41,
            candidate_count: 3,
            comedy_review_enabled: false,
        }),
        reactive_comedy: Some(nekos::orchestrator::DebugReactiveComedyConfig {
            enabled: true,
            probability: 1.0,
            candidate_count: 3,
        }),
        comedy_escalation: Some(nekos::orchestrator::DebugComedyEscalationConfig {
            enabled: true,
            soft_beats: 3,
            hard_max_beats: 5,
        }),
        setups: Some(nekos::orchestrator::DebugSetupsConfig {
            candidate_count: 5,
            max_active_hooks: 30,
            max_scheduled_hooks: 40,
            history: HistoryPolicy::Compact {
                compaction_limit: 65_000,
                retain_turns: 8,
            },
        }),
        payoff: Some(nekos::orchestrator::DebugPayoffConfig {
            candidate_count: 5,
            backoff_schedule_turns: vec![3, 6, 12],
            player_reject_backoff_turns: vec![6, 12],
            ordinary_priority_pressure: 6.0,
        }),
        turn_tone_history: Some(HistoryPolicy::Compact {
            compaction_limit: 55_000,
            retain_turns: 4,
        }),
        environment: Some(nekos::orchestrator::DebugEnvironmentConfig {
            enabled: true,
            entry_probability: 0.5,
            offbeat_probability: 0.2,
            turn_pressure: 1.0,
            minute_cap: 30.0,
            minutes_per_pressure: 10.0,
            probability_divisor: 16.0,
            cooldown_turns: 2,
            dedup_window: 8,
            candidate_count: 4,
        }),
        environment_gate_history: Some(HistoryPolicy::Compact {
            compaction_limit: 55_000,
            retain_turns: 8,
        }),
        wish: Some(nekos::orchestrator::DebugWishConfig {
            enabled: true,
            target_pool_size: 2,
            max_dormant_wishes: 4,
            max_dormant_turns: 16,
            max_unperformed_attempts: 2,
            generation_cooldown_turns: 2,
            surface_cooldown_turns: 2,
            dedup_window: 8,
            turn_pressure: 1.0,
            minute_cap: 30.0,
            minutes_per_pressure: 10.0,
            probability_divisor: 16.0,
            eligible_facets: 18,
            total_facets: 41,
            partner_selection:
                nekos::components::planning::drama::WishPartnerSelectionConfig::CorePartnerBias {
                    partner_pairs: vec![["甲".into(), "乙".into()]],
                    include_player: true,
                    core_share: 0.25,
                    allow_solo: true,
                },
        }),
        wish_gate_history: Some(HistoryPolicy::Compact {
            compaction_limit: 55_000,
            retain_turns: 6,
        }),
        options: nekos::orchestrator::DebugOptionsConfig {
            enabled: true,
            option_count: 3,
            history: HistoryPolicy::Full,
            thinking_enabled: true,
            protocol_repair_attempts: 1,
            binding: Some(DebugModelBinding {
                backend: "opt_backend".into(),
                model: "opt_model".into(),
            }),
        },
    };
    render_config(&mut config_out, &config).unwrap();
    let config_str = String::from_utf8(config_out).unwrap();
    for expected in [
        "后端缓存策略:",
        "  - antigravity: explicit_cross_session",
        "  - codex-app-server: explicit_cross_session",
        "模型上下文策略:",
        "backend_w:model_w: 上限 512000 tokens（告警 80.0% / 409600，错误 90.0% / 460800）",
        "对象采样: core_partner_bias，每个核心对象占命名权重=0.25，包含当前玩家=true",
        "采样搭档: 甲↔乙",
        "正文初稿模型: backend_w:model_w (history=full)",
        "正文返修模型: backend_rw:model_rw (history=full)",
        "终验模型: backend_v:model_v (history=full, prefix_scope=review_full)",
        "连续性检查模型: backend_c:model_c (history=full, prefix_scope=review_full)",
        "重复检查: 启用=true, history=compact(limit=55000, retain=16), recent_window=8, focus_window=4, replay_window=16, 绑定=rep_backend:rep_model",
        "  - continuity (world=review, history=full, prefix_scope=review_full): audit_backend:audit_model",
        "  - expression (启用=true, history=compact(limit=55000, retain=5), recent_turns=5): expression_backend:expression_model",
        "背景更新上下文: history=full, prefix_scope=background_full",
        "规划逻辑窗口: persona.metric_window=8, relationships.opportunity_window=8, characterizations.metric_window=8",
        "  - background (启用=false, history=full): planning_backend:planning_model",
        "伏笔设定: 候选数=5, 活跃上限=30, 定时休眠上限=40, history=compact(limit=65000, retain=8)",
        "伏笔回收: 候选数=5, 退避阶梯=[3, 6, 12], 玩家拒退避=[6, 12], 高压普通优先阈值=6",
    ] {
        assert!(
            config_str.contains(expected),
            "missing {expected}: {config_str}"
        );
    }
    assert!(config_str.contains("test：直连；内置根证书"));
    assert!(
        config_str.contains("绑定=rep_backend:rep_model"),
        "{config_str}"
    );
    assert!(
        config_str.contains("建议选项: 启用=true, 数量=3, history=full, thinking=true, 纠错预算=1, 绑定=opt_backend:opt_model"),
        "{config_str}"
    );
    assert!(
        config_str.contains("回合基调: 历史=compact(limit=55000, retain=4)"),
        "{config_str}"
    );
    assert!(
        config_str.contains(
            "侧面喜剧: 启用=true, 概率=0.25, 具备喜剧资格侧面=23/41, 候选数=3, 前置审校=false"
        ),
        "{config_str}"
    );
    assert!(
        config_str.contains(
            "环境多样性: 启用=true, 入场概率=0.5, 罕见概率=0.2, 轮次压力=1, 分钟上限=30, 分钟步长=10, 概率除数=16, 冷却轮数=2, 去重窗口=8, 候选数=4, 门控历史=compact(limit=55000, retain=8)"
        ),
        "{config_str}"
    );
    assert!(
        config_str.contains(
            "人物愿望: 启用=true, 目标池=2, 休眠上限=4, 最大留存=16, 未采纳上限=2, 生成冷却=2, 浮现冷却=2, 去重窗口=8, 轮次压力=1, 分钟上限=30, 分钟步长=10, 概率除数=16, 具备愿望资格侧面=18/41, 门控历史=compact(limit=55000, retain=6)"
        ),
        "{config_str}"
    );
    assert!(
        config_str.contains(
            "愿望搭档采样: core_partner_bias，每个核心对象占命名权重=0.25，包含当前玩家=true，允许独自=true"
        ),
        "{config_str}"
    );
    assert!(config_str.contains("愿望搭档配对: 甲↔乙"), "{config_str}");

    // 3. render_planning summary & drama_debug ComedyOpening summary
    let mut plan_out = Vec::new();
    let mut planning_state = PlanningState::default();
    planning_state.background.actors.insert(
        "红豆".into(),
        nekos::components::planning::background::OffscreenActorState::new(
            "厨房",
            "做蛋糕",
            "2026-10-01T12:00:00Z",
        ),
    );
    render_planning(&mut plan_out, &planning_state, None).unwrap();
    let plan_str = String::from_utf8(plan_out).unwrap();
    assert!(plan_str.contains("红豆@厨房"), "{plan_str}");
    assert!(plan_str.contains("背景人物数: 1"), "{plan_str}");
    let mut bg_out = Vec::new();
    render_planning(&mut bg_out, &planning_state, Some(&PlanningAction::Background)).unwrap();
    let bg_str = String::from_utf8(bg_out).unwrap();
    assert!(bg_str.contains("红豆@厨房（离屏自 2026-10-01T12:00:00Z"), "{bg_str}");
}

#[test]
fn debug_drama_renders_comedy_opening_summary() {
    let mut drama = nekos::components::planning::drama::DramaState::default();
    drama
        .directions
        .push(nekos::components::planning::drama::Direction {
            core: nekos::components::planning::drama::DirectionCore {
                id: "dir-1".into(),
                selections: vec![],
                created_turn: 1,
                created_at: "2026-10-01T12:00:00Z".into(),
                status: nekos::components::planning::drama::Status::Pending,
                evidence: vec![],
                reason: String::new(),
            },
            opening: Some(nekos::components::planning::drama::events::ComedyOpening {
                mode: nekos::components::planning::drama::events::ComedyBeatMode::Closing,
                buildup: "把点心盒当成机密档案".into(),
                punch: "巧克力郑重宣告这是绝密文件".into(),
                aftershock: Some("香草冷面拆穿里面只是草莓蛋糕".into()),
                new_details: vec![],
                actors: vec!["巧克力".into(), "香草".into()],
                selection_actors: vec!["巧克力".into()],
                unresolved: "香草是否拆穿".into(),
                gag_premise: None,
            }),
        });
    drama.last_trace = Some(serde_json::json!({
        "turn": 1,
        "facet_comedy": {
            "enabled": true,
            "probability": 0.25,
            "requested": true,
            "facets": [{"actor": "巧克力", "facet_id": "chocola_1", "eligible": true, "roll": 0.1, "requested": true}]
        }
    }));
    let drama_summary = super::drama_debug::format(Some(&drama), 1, None).unwrap();
    assert!(drama_summary.contains("喜剧包袱核："), "{drama_summary}");
    assert!(
        drama_summary.contains("模式：收束包袱 (closing)"),
        "{drama_summary}"
    );
    assert!(
        drama_summary.contains("蓄势铺垫：把点心盒当成机密档案"),
        "{drama_summary}"
    );
    assert!(
        drama_summary.contains("核心爆点：巧克力郑重宣告这是绝密文件"),
        "{drama_summary}"
    );
    assert!(
        drama_summary.contains("爆点反响：香草冷面拆穿里面只是草莓蛋糕"),
        "{drama_summary}"
    );
    let drama_draw =
        super::drama_debug::format(Some(&drama), 1, Some(&super::command::DramaAction::Draw))
            .unwrap();
    assert!(drama_draw.contains("具备喜剧资格：是"), "{drama_draw}");
}

#[test]
fn debug_drama_renders_running_gag() {
    use nekos::components::planning::drama::events::{
        RunningGag, RunningGagOrigin, RunningGagStatus,
    };

    let mut drama = nekos::components::planning::drama::DramaState::default();
    drama.creative.running_gag = Some(RunningGag {
        id: "gag-debug-1".into(),
        origin: RunningGagOrigin::ReactiveComedy,
        premise: "把菜单当暗号".into(),
        actors: vec!["巧克力".into(), "香草".into()],
        current_beat: 2,
        prior_beats: vec!["第一拍".into()],
        pending_beat_review: true,
        pending_resolution: false,
        status: RunningGagStatus::Active,
        end_reason: None,
        source_turn: 1,
    });
    let summary = super::drama_debug::format(Some(&drama), 2, None).unwrap();
    assert!(!summary.contains("反应式冷却剩余"), "{summary}");
    assert!(summary.contains("gag-debug-1"), "{summary}");
    assert!(summary.contains("把菜单当暗号"), "{summary}");
}

#[test]
fn debug_drama_and_attempt_render_environment_diversity_summaries() {
    use nekos::components::planning::drama::events::{
        EnvironmentTier, EnvironmentTriggerKind, PendingEnvironmentReview, RealizedEnvironment,
        SelectedEnvironmentProposal,
    };

    let mut drama = nekos::components::planning::drama::DramaState::default();
    drama.creative.environment_pressure = 3.5;
    drama.creative.environment_cooldown_remaining = 2;
    drama.creative.selected_environment = Some(SelectedEnvironmentProposal {
        id: "env-debug-1".into(),
        trigger_kind: EnvironmentTriggerKind::Entry,
        departure_tier: EnvironmentTier::Offbeat,
        condition: "港湾晨雾漫进街口，雾笛隔几十秒响一次。".into(),
        sensory_details: vec![
            "玻璃门外沿凝着一层细水汽。".into(),
            "远处货船汽笛声低沉发闷。".into(),
        ],
        source_turn: 3,
    });
    drama.creative.pending_environment_review = Some(PendingEnvironmentReview {
        id: "env-debug-0".into(),
        trigger_kind: EnvironmentTriggerKind::MidScene,
        departure_tier: EnvironmentTier::Everyday,
        condition: "午后日光正盛，街对面店门前排起短队。".into(),
        turn: 2,
    });
    drama
        .creative
        .recent_realized_environments
        .push(RealizedEnvironment {
            turn: 1,
            trigger_kind: EnvironmentTriggerKind::Entry,
            departure_tier: EnvironmentTier::Everyday,
            condition: "清晨微风干爽，路边槐花落了一地。".into(),
        });
    drama.last_trace = Some(serde_json::json!({
        "turn": 3,
        "skip": "environment intervention takes priority",
        "environment": {
            "gate": {
                "trigger_kind": "entry"
            },
            "triggered": true,
            "departure_tier": "offbeat"
        }
    }));

    let summary = super::drama_debug::format(Some(&drama), 3, None).unwrap();
    for expected in [
        "外生环境多样性",
        "环境压力：3.50",
        "环境冷却剩余：2 轮",
        "env-debug-1 (入场定调 · 罕见反常)",
        "港湾晨雾漫进街口，雾笛隔几十秒响一次。",
        "玻璃门外沿凝着一层细水汽。",
        "env-debug-0 (第 2 轮 · 中途推进 · 日常分化)",
        "第 1 轮 · 入场定调 · 日常分化 · 清晨微风干爽，路边槐花落了一地。",
    ] {
        assert!(summary.contains(expected), "missing {expected}: {summary}");
    }

    let draw_text =
        super::drama_debug::format(Some(&drama), 3, Some(&super::command::DramaAction::Draw))
            .unwrap();
    assert!(
        draw_text.contains("跳过常规抽选（环境变数优先）"),
        "{draw_text}"
    );
    assert!(draw_text.contains("外生环境抽选"), "{draw_text}");
    assert!(draw_text.contains("触发时机：入场定调"), "{draw_text}");
    assert!(draw_text.contains("偏离度档位：罕见反常"), "{draw_text}");

    let shown = super::drama_debug::format(
        Some(&drama),
        3,
        Some(&super::command::DramaAction::Show("env-debug-1".into())),
    )
    .unwrap();
    assert!(shown.contains("触发时机：入场定调"), "{shown}");

    let attempt = nekos_contracts::persistence::GenerationAttempt::new(
        nekos_contracts::persistence::GenerationAttemptData {
            id: "att-env-1".into(),
            session_id: "sess-1".into(),
            request_id: "req-1".into(),
            parent_turn_id: None,
            kind: nekos_contracts::persistence::AttemptKind::Turn,
            status: nekos_contracts::persistence::AttemptStatus::Completed,
            linked_turn_id: Some("turn-3".into()),
            created_at: 1000,
            finished_at: Some(1005),
        },
    )
    .check()
    .unwrap();
    let stages = vec![
        nekos_contracts::persistence::GenerationStage {
            attempt_id: "att-env-1".into(),
            stage_index: 0,
            stage: "drama_environment_gate".into(),
            backend: "antigravity".into(),
            model: "gemini-4-argon-low".into(),
            input: Some("{}".into()),
            output: r#"{"trigger_kind":"entry"}"#.into(),
            usage: Usage::ZERO,
            duration_ms: 10,
            request_attempts: 1,
            retry_wait_ms: 0,
            cli_version: Some("1.5.12".into()),
            instructions_bytes: Some(256),
            session_reused: Some(false),
            cache_strategy: None,
            prefix_cache_key: None,
            compacted: None,
            physical_input_tokens: Some(120_000),
            context_window: Some(512_000),
        },
        nekos_contracts::persistence::GenerationStage {
            attempt_id: "att-env-1".into(),
            stage_index: 1,
            stage: "drama_environment_design".into(),
            backend: "antigravity".into(),
            model: "gemini-4-argon-low".into(),
            input: Some("{}".into()),
            output: r#"{"candidates":[{"condition":"港湾晨雾漫进街口。","sensory_details":["门边凝水汽。"]}]}"#.into(),
            usage: Usage::ZERO,
            duration_ms: 20,
            request_attempts: 1,
            retry_wait_ms: 0,
            cli_version: Some("1.5.12".into()),
            instructions_bytes: Some(512),
            session_reused: Some(true),
            cache_strategy: None,
            prefix_cache_key: None,
            compacted: None,
            physical_input_tokens: None,
            context_window: None,
        },
        nekos_contracts::persistence::GenerationStage {
            attempt_id: "att-env-1".into(), stage_index: 2, stage: "drama_draw".into(),
            backend: "local".into(), model: "local".into(),
            input: Some("counterpart-input-marker".into()),
            output: serde_json::json!({
                "counterpart_selection": {"mode":"core_partner_bias", "partner_pairs":[["甲","乙"]], "include_player":true, "core_share":0.25},
                "counterpart_weights":[{"actor":"甲", "targets":["乙","会话玩家",null], "weight_sources":["configured_partner","current_player","solo"], "bias_applied":false,"base_weights":[1,1,1],"busy_multipliers":[200,1000,1000],"weights":[200,1000,1000]}]
            }).to_string(),
            usage: Usage::ZERO, duration_ms: 0, request_attempts: 0, retry_wait_ms: 0,
            cli_version: None, instructions_bytes: None, session_reused: None,
            cache_strategy: None, prefix_cache_key: None, compacted: None,
            physical_input_tokens: None, context_window: None,
        },
    ];
    let mut attempt_out = Vec::new();
    super::terminal::render_attempt(&mut attempt_out, &attempt, &stages, false).unwrap();
    let attempt_str = String::from_utf8(attempt_out).unwrap();
    assert!(attempt_str.contains("[外生环境门控]"), "{attempt_str}");
    assert!(attempt_str.contains("[外生环境候选构思]"), "{attempt_str}");
    assert!(
        attempt_str.contains(
            "元数据: CLI 版本=1.5.12 · 指令字节数=256 · 复用会话=否 · 上下文占用=120000/512000 (23.4%)"
        ),
        "{attempt_str}"
    );
    assert!(
        attempt_str.contains("元数据: CLI 版本=1.5.12 · 指令字节数=512 · 复用会话=是"),
        "{attempt_str}"
    );
    assert_eq!(attempt_str.matches("元数据:").count(), 2, "{attempt_str}");
    for expected in [
        "对象采样策略",
        "对象抽签权重",
        "配置搭档",
        "当前会话玩家",
        "忙碌折算前权重",
        "忙碌倍率（千分比）",
    ] {
        assert!(
            attempt_str.contains(expected),
            "missing {expected}: {attempt_str}"
        );
    }
    assert!(!attempt_str.contains("counterpart-input-marker"));
    let mut with_input = Vec::new();
    super::terminal::render_attempt(&mut with_input, &attempt, &stages, true).unwrap();
    assert!(
        String::from_utf8(with_input)
            .unwrap()
            .contains("counterpart-input-marker")
    );
}

#[test]
fn command_parser_and_completions_cover_options_commands() {
    use rustyline::completion::{Completer, FilenameCompleter};
    use rustyline::history::DefaultHistory;

    for (input, expected) in [
        (":options", Command::Options(None)),
        (":options   ", Command::Options(None)),
        (
            ":options 从糕点师角度 解释 蛋白霜",
            Command::Options(Some("从糕点师角度 解释 蛋白霜".into())),
        ),
        (
            ":choose 1",
            Command::Choose {
                index: 1,
                edit: false,
            },
        ),
        (
            ":choose --edit 2",
            Command::Choose {
                index: 2,
                edit: true,
            },
        ),
        (
            ":choose -e 3",
            Command::Choose {
                index: 3,
                edit: true,
            },
        ),
        (":debug options", Command::DebugOptions { json: false }),
        (":debug options json", Command::DebugOptions { json: true }),
        (
            ":debug attempts --kind options",
            Command::DebugAttempts {
                all: false,
                limit: None,
                kind: Some("options".into()),
                status: None,
            },
        ),
        (
            ":debug attempt --kind options --input",
            Command::DebugAttempt {
                selector: None,
                turn: None,
                kind: Some("options".into()),
                stage: None,
                input: true,
            },
        ),
    ] {
        assert_eq!(Command::parse(input).unwrap(), expected, "{input}");
    }

    let helper = super::terminal::ReplHelper {
        file_completer: FilenameCompleter::new(),
        scene_ids: vec![],
        session_ids: vec![],
    };
    let history = DefaultHistory::new();
    let ctx = rustyline::Context::new(&history);

    for (prefix, expected_cmd) in [
        (":opt", ":options"),
        (":choose --", ":choose --edit"),
        (":debug opt", ":debug options"),
        (":debug options j", ":debug options json"),
        (":debug attempts --k", ":debug attempts --kind"),
        (":debug attempt --k", ":debug attempt --kind"),
    ] {
        let (_, pairs) = helper.complete(prefix, prefix.len(), &ctx).unwrap();
        assert!(
            pairs.iter().any(|p| p.replacement == expected_cmd),
            "prefix {prefix:?} did not complete {expected_cmd:?}: {:?}",
            pairs.iter().map(|p| &p.replacement).collect::<Vec<_>>()
        );
    }
}

mod options;

#[tokio::test]
async fn foreground_selection_across_processes() {
    use super::execute::Executor;
    use std::io::Write;
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt};

    const DATABASE: &str = "NEKOS_TEST_FOREGROUND_DATABASE";
    if let Some(path) = std::env::var_os(DATABASE) {
        let runtime = offline_runtime(Path::new(&path)).await;
        let executor = Executor::new(&runtime, "嘉祥", PathBuf::new())
            .await
            .unwrap();
        println!("selected {}", executor.current_session_id().unwrap());
        std::io::stdout().flush().unwrap();
        std::io::stdin().read_line(&mut String::new()).unwrap();
        return;
    }

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("game.sqlite");
    let runtime = offline_runtime(&path).await;
    let first = sessions::create_session(runtime.storage(), "2026-01-01T00:00:00Z", "嘉祥")
        .await
        .unwrap();
    let second = sessions::create_session(runtime.storage(), "2026-01-01T00:00:00Z", "嘉祥")
        .await
        .unwrap();
    for crash in [false, true] {
        let mut child = tokio::process::Command::new(std::env::current_exe().unwrap())
            .args(["foreground_selection_across_processes", "--nocapture"])
            .env(DATABASE, &path)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .unwrap();
        tokio::time::timeout(std::time::Duration::from_secs(15), async {
            let mut lines = tokio::io::BufReader::new(child.stdout.take().unwrap()).lines();
            let busy = loop {
                let line = lines
                    .next_line()
                    .await
                    .unwrap()
                    .expect("child must select session");
                if let Some((_, id)) = line.split_once("selected ") {
                    break id.to_owned();
                }
            };
            let other = if busy == first.id {
                &second.id
            } else {
                &first.id
            };
            let mut executor = Executor::new(&runtime, "嘉祥", dir.path().into())
                .await
                .unwrap();
            assert!(executor.initial_warning.as_ref().unwrap().contains(&busy));
            assert_eq!(executor.current_session_id(), None);
            let conflict = runtime
                .run_turn(&busy, "hello", "conflicting-request")
                .await
                .unwrap_err();
            assert!(matches!(
                conflict.downcast_ref::<nekos_storage::Error>(),
                Some(nekos_storage::Error::SessionBusy(_))
            ));
            assert!(runtime.storage().attempts(&busy).await.unwrap().is_empty());
            assert!(
                executor
                    .execute(Command::SessionLoad(other.clone()))
                    .await
                    .failure
                    .is_none()
            );
            let failed = executor.execute(Command::SessionLoad(busy.clone())).await;
            let mut out = Vec::new();
            let mut err = Vec::new();
            super::terminal::render(&failed, &mut out, &mut err).unwrap();
            assert!(out.is_empty());
            assert_eq!(String::from_utf8(err).unwrap().lines().count(), 1);
            assert_eq!(executor.current_session_id(), Some(other.as_str()));
            if crash {
                child.kill().await.unwrap();
            } else {
                child
                    .stdin
                    .take()
                    .unwrap()
                    .write_all(b"quit\n")
                    .await
                    .unwrap();
                assert!(child.wait().await.unwrap().success());
            }
            assert!(
                executor
                    .execute(Command::SessionLoad(busy.clone()))
                    .await
                    .failure
                    .is_none()
            );
            assert_eq!(executor.current_session_id(), Some(busy.as_str()));
        })
        .await
        .unwrap();
    }
}

#[test]
fn context_limit_warnings_errors_and_debug_views_render_clearly() {
    use super::result::{Event, Execution, Failure};
    use nekos::orchestrator::ContextWarningNotice;
    use nekos_contracts::{
        Usage,
        backend::{Authority, BackendConversation, ConversationState},
        persistence::{AttemptKind, Boundary, CheckedGenerationAttempt, GenerationStage},
    };
    use nekos_inference::{ContextLimitError, ContextLimitPolicy, Error as InferenceError};
    use std::collections::BTreeMap;

    // 1. ContextWarnings render exclusively to stderr in Chinese.
    let warning = ContextWarningNotice {
        stage: "writer_draft".into(),
        backend: "antigravity".into(),
        model: "gemini-4-argon-low".into(),
        physical_input_tokens: 420_000,
        context_window: 512_000,
        warn_tokens: 409_600,
        error_tokens: 460_800,
    };
    let mut out = Vec::new();
    let mut err = Vec::new();
    super::terminal::render(
        &Execution {
            events: vec![Event::ContextWarnings(vec![warning])],
            quit: false,
            failure: None,
        },
        &mut out,
        &mut err,
    )
    .unwrap();
    assert!(out.is_empty());
    let err_str = String::from_utf8(err).unwrap();
    assert!(
        err_str.contains("[上下文告警] 本次执行有 1 个阶段接近模型上下文上限"),
        "{err_str}"
    );
    assert!(
        err_str.contains(
            "writer_draft (antigravity:gemini-4-argon-low): 420000 / 512000 tokens (82.0%"
        ),
        "{err_str}"
    );

    // 2. ContextLimit turn failures render an actionable Chinese hint to stderr.
    let policy = ContextLimitPolicy::new(450_000, 0.80, 0.90).unwrap();
    let ctx_err = anyhow::Error::new(InferenceError::ContextLimit(Box::new(
        ContextLimitError::policy_threshold(
            "codex-app-server",
            "gpt-6.1-sol",
            Some("audit_continuity_reality".into()),
            410_000,
            policy,
            None,
        ),
    )));
    let mut out = Vec::new();
    let mut err = Vec::new();
    super::terminal::render(
        &Execution {
            events: vec![],
            quit: false,
            failure: Some(Failure::Turn(ctx_err)),
        },
        &mut out,
        &mut err,
    )
    .unwrap();
    assert!(out.is_empty());
    let err_str = String::from_utf8(err).unwrap();
    assert!(
        err_str.contains("回合执行失败（未提交任何变更）"),
        "{err_str}"
    );
    assert!(
        err_str.contains("提示：模型上下文已达配置上限或被后端拒绝"),
        "{err_str}"
    );
    assert!(err_str.contains(":debug lanes"), "{err_str}");

    // 3. :debug lanes shows last_input_tokens against configured context window.
    let lane = BackendConversation {
        owner_id: "runtime".into(),
        key: "k1".into(),
        backend: "codex-app-server".into(),
        model: "gpt-6.1-sol".into(),
        authority: Authority {
            session_id: "sess-1".into(),
            lane: "audit_base".into(),
            context_revision: 1,
            parent_turn_id: Some("turn-1".into()),
            attempt_id: Some("att-1".into()),
            request_id: "req-1".into(),
            committed_turn_ids: vec![],
        },
        invocation_id: "inv-1".into(),
        fingerprint: "fp".into(),
        backend_identity: "id".into(),
        handle: Some("thread-1".into()),
        state: ConversationState::Clean,
        anchor_entry_id: Some("turn-1".into()),
        synced_entry_ids: vec!["turn-1".into()],
        history_count: 10,
        history_digest: "d".into(),
        calls: 2,
        compaction_generation: 1,
        last_input_tokens: Some(360_000),
        last_used_at: Some(time::OffsetDateTime::now_utc().unix_timestamp() - 125),
    };
    let agy_lane = BackendConversation {
        owner_id: "runtime".into(),
        key: "k2".into(),
        backend: "antigravity".into(),
        model: "gemini-4-neon-low".into(),
        authority: Authority {
            session_id: "sess-1".into(),
            lane: "writer".into(),
            context_revision: 1,
            parent_turn_id: Some("turn-1".into()),
            attempt_id: None,
            request_id: "req-2".into(),
            committed_turn_ids: vec![],
        },
        invocation_id: "inv-2".into(),
        fingerprint: "fp2".into(),
        backend_identity: "id2".into(),
        handle: Some("conv-1".into()),
        state: ConversationState::Clean,
        anchor_entry_id: Some("turn-1".into()),
        synced_entry_ids: vec!["turn-1".into()],
        history_count: 140,
        history_digest: "d2".into(),
        calls: 3,
        compaction_generation: 0,
        last_input_tokens: Some(64_000),
        last_used_at: None,
    };
    let mut context_windows = BTreeMap::new();
    context_windows.insert(("codex-app-server".into(), "gpt-6.1-sol".into()), 450_000);
    context_windows.insert(("antigravity".into(), "gemini-4-neon-low".into()), 512_000);
    let mut out = Vec::new();
    let mut err = Vec::new();
    super::terminal::render(
        &Execution {
            events: vec![Event::Lanes {
                boundary: Boundary {
                    session_id: "sess-1".into(),
                    head: Some("turn-1".into()),
                    context_revision: 1,
                },
                lanes: vec![lane, agy_lane],
                context_windows,
            }],
            quit: false,
            failure: None,
        },
        &mut out,
        &mut err,
    )
    .unwrap();
    assert!(err.is_empty());
    let lanes_str = String::from_utf8(out).unwrap();
    assert!(
        lanes_str.contains("last_input_tokens=360000/450000 (80.0%)"),
        "{lanes_str}"
    );
    assert!(lanes_str.contains("compaction_gen=1"), "{lanes_str}");
    assert!(lanes_str.contains("synced_turns=1"), "{lanes_str}");
    assert!(lanes_str.contains("idle=2m"), "{lanes_str}");
    assert!(
        !lanes_str.contains("sealed_prefix="),
        "lanes view must no longer render removed sealed_prefix field: {lanes_str}"
    );

    // 4. :debug attempt renders context occupancy, cache strategy, prefix key, and compaction.
    let attempt = CheckedGenerationAttempt::running(
        "att-ctx".into(),
        "sess-1".into(),
        "req-1".into(),
        None,
        AttemptKind::Prewarm,
    );
    let stages = vec![
        GenerationStage {
            attempt_id: "att-ctx".into(),
            stage_index: 0,
            stage: "ephemeral_base_sync".into(),
            backend: "codex-app-server".into(),
            model: "gpt-6.1-sol".into(),
            input: None,
            output: "{}".into(),
            usage: Usage::ZERO,
            duration_ms: 10,
            request_attempts: 1,
            retry_wait_ms: 0,
            cli_version: None,
            instructions_bytes: None,
            session_reused: Some(true),
            cache_strategy: Some(nekos_contracts::backend::CacheStrategyKind::ExplicitCrossSession),
            prefix_cache_key: Some("base-key".into()),
            compacted: Some(true),
            physical_input_tokens: Some(380_000),
            context_window: Some(450_000),
        },
        GenerationStage {
            attempt_id: "att-ctx".into(),
            stage_index: 1,
            stage: "context_warning".into(),
            backend: "local".into(),
            model: "context_guard".into(),
            input: None,
            output: r#"{"stage":"ephemeral_base_sync"}"#.into(),
            usage: Usage::ZERO,
            duration_ms: 0,
            request_attempts: 0,
            retry_wait_ms: 0,
            cli_version: None,
            instructions_bytes: None,
            session_reused: None,
            cache_strategy: None,
            prefix_cache_key: None,
            compacted: None,
            physical_input_tokens: None,
            context_window: None,
        },
        GenerationStage {
            attempt_id: "att-ctx".into(),
            stage_index: 2,
            stage: "context_limit_exceeded".into(),
            backend: "local".into(),
            model: "context_guard".into(),
            input: None,
            output: r#"{"source":"policy_threshold"}"#.into(),
            usage: Usage::ZERO,
            duration_ms: 0,
            request_attempts: 0,
            retry_wait_ms: 0,
            cli_version: None,
            instructions_bytes: None,
            session_reused: None,
            cache_strategy: None,
            prefix_cache_key: None,
            compacted: None,
            physical_input_tokens: None,
            context_window: None,
        },
    ];
    let mut attempt_out = Vec::new();
    super::terminal::render_attempt(&mut attempt_out, &attempt, &stages, false).unwrap();
    let attempt_str = String::from_utf8(attempt_out).unwrap();
    assert!(
        attempt_str.contains("上下文占用=380000/450000 (84.4%)"),
        "{attempt_str}"
    );
    assert!(
        attempt_str.contains("缓存策略=explicit_cross_session"),
        "{attempt_str}"
    );
    assert!(attempt_str.contains("前缀缓存键=base-key"), "{attempt_str}");
    assert!(attempt_str.contains("触发压缩=是"), "{attempt_str}");
    assert!(attempt_str.contains("[模型上下文告警]"), "{attempt_str}");
    assert!(
        attempt_str.contains("[模型上下文超限拦截]"),
        "{attempt_str}"
    );
}

#[tokio::test]
async fn options_warning_reaches_stderr_through_executor_and_renderer() {
    use nekos_inference::types::{
        CacheFuture, ModelMetrics, ModelOutput, StructuredClient, StructuredRequest,
    };
    struct WarningOptions;
    impl StructuredClient for WarningOptions {
        fn model_name(&self) -> &'static str {
            "fixture"
        }
        fn backend_name(&self) -> &'static str {
            "offline"
        }
        fn complete(
            &self,
            _: StructuredRequest,
        ) -> CacheFuture<'_, ModelOutput<serde_json::Value>> {
            Box::pin(async {
                Ok(ModelOutput {
                    value: serde_json::json!({"options":[{"input":"嘉祥：看看茶具。", "note":null}]}),
                    usage: Usage {
                        input_tokens: 85,
                        total_tokens: 85,
                        ..Usage::ZERO
                    },
                    metrics: ModelMetrics {
                        physical_input_tokens: Some(85),
                        context_window: Some(100),
                        context_warning: Some(Box::new(nekos_inference::ContextWarning {
                            physical_input_tokens: 85,
                            context_window: 100,
                            warn_tokens: 80,
                            error_tokens: 90,
                        })),
                        ..ModelMetrics::default()
                    },
                    input: None,
                    context: (),
                })
            })
        }
    }
    let dir = tempfile::tempdir().unwrap();
    let runtime =
        offline_runtime_with_options(&dir.path().join("db"), Some(Box::new(WarningOptions))).await;
    let mut executor = super::execute::Executor::new(&runtime, "嘉祥", PathBuf::from("scenes"))
        .await
        .unwrap();
    assert!(
        executor
            .execute(Command::SessionNew(None))
            .await
            .failure
            .is_none()
    );
    let result = executor.execute(Command::Options(None)).await;
    let (mut out, mut err) = (Vec::new(), Vec::new());
    super::terminal::render(&result, &mut out, &mut err).unwrap();
    let stdout = String::from_utf8(out).unwrap();
    let stderr = String::from_utf8(err).unwrap();
    assert!(stdout.contains("看看茶具"), "{stdout} {stderr}");
    assert!(!stdout.contains("上下文告警"));
    assert!(
        stderr.contains("options_generation") && stderr.contains("85 / 100"),
        "{stderr}"
    );
}

#[tokio::test]
async fn scene_file_edits_apply_to_new_sessions_without_mutating_existing_snapshots() {
    use super::{command::SessionSceneSource, execute::Executor, result::Event};
    let dir = tempfile::tempdir().unwrap();
    let scenes_dir = dir.path().join("scenes");
    std::fs::create_dir_all(&scenes_dir).unwrap();
    let scene_path = scenes_dir.join("cafe.toml");
    std::fs::write(
        &scene_path,
        r#"version = 2
id = "cafe"
title = "Morning v1"
initial_time = "2026-09-04T08:00:00+09:00"
context = """
### 时间：2026-09-04T08:00:00+09:00

[第一版场景前情]
"""
"#,
    )
    .unwrap();

    let runtime = offline_runtime(&dir.path().join("game.db")).await;
    let mut executor = Executor::new(&runtime, "嘉祥", scenes_dir.clone())
        .await
        .unwrap();

    let first = executor
        .execute(Command::SessionNew(Some(SessionSceneSource::Id(
            "cafe".into(),
        ))))
        .await;
    assert!(first.failure.is_none());
    let first_id = executor.current_session_id().unwrap().to_owned();
    assert_eq!(
        executor.session_echo(&first_id).await.unwrap().scene_title.as_deref(),
        Some("Morning v1")
    );

    // Edit the TOML file in place without restarting the executor.
    std::fs::write(
        &scene_path,
        r#"version = 2
id = "cafe"
title = "Morning v2"
initial_time = "2026-09-04T08:30:00+09:00"
context = """
### 时间：2026-09-04T08:30:00+09:00

[第二版场景前情]
"""
"#,
    )
    .unwrap();

    // Forking the first session preserves the original v1 snapshot.
    let forked = executor
        .execute(Command::Fork {
            turn: None,
            before: None,
        })
        .await;
    assert!(forked.failure.is_none());
    let fork_id = executor.current_session_id().unwrap().to_owned();
    let fork_ctx = nekos::components::context::persistence::load_context(runtime.storage(), &fork_id)
        .await
        .unwrap();
    assert!(fork_ctx.scene_context.contains("第一版场景前情"));
    assert_eq!(fork_ctx.current_time, "2026-09-04T08:00:00+09:00");
    assert_eq!(
        executor.session_echo(&fork_id).await.unwrap().scene_title.as_deref(),
        Some("Morning v1")
    );

    // Creating a new session with the same scene ID picks up v2 immediately.
    let second = executor
        .execute(Command::SessionNew(Some(SessionSceneSource::Id(
            "cafe".into(),
        ))))
        .await;
    assert!(second.failure.is_none());
    let second_id = executor.current_session_id().unwrap().to_owned();
    let second_ctx =
        nekos::components::context::persistence::load_context(runtime.storage(), &second_id)
            .await
            .unwrap();
    assert!(second_ctx.scene_context.contains("第二版场景前情"));
    assert_eq!(second_ctx.current_time, "2026-09-04T08:30:00+09:00");
    assert_eq!(
        executor.session_echo(&second_id).await.unwrap().scene_title.as_deref(),
        Some("Morning v2")
    );

    // Existing first session remains untouched on v1.
    let first_ctx =
        nekos::components::context::persistence::load_context(runtime.storage(), &first_id)
            .await
            .unwrap();
    assert!(first_ctx.scene_context.contains("第一版场景前情"));

    // Creating a session directly from an external file path also snapshots fresh content.
    let external = dir.path().join("outside.toml");
    std::fs::write(
        &external,
        r#"version = 2
id = "outside"
title = "External Scene"
initial_time = "2026-09-05T10:00:00+09:00"
context = "[外部路径场景]"
"#,
    )
    .unwrap();
    let third = executor
        .execute(Command::SessionNew(Some(SessionSceneSource::File(external))))
        .await;
    assert!(third.failure.is_none());
    assert!(third.events.iter().any(|e| matches!(
        e,
        Event::SessionCreated {
            scene: Some(id),
            ..
        } if id == "outside"
    )));
    let third_id = executor.current_session_id().unwrap().to_owned();
    let third_ctx =
        nekos::components::context::persistence::load_context(runtime.storage(), &third_id)
            .await
            .unwrap();
    assert!(third_ctx.scene_context.contains("外部路径场景"));
    assert_eq!(
        executor.session_echo(&third_id).await.unwrap().scene_title.as_deref(),
        Some("External Scene")
    );
}

#[tokio::test]
async fn zero_turn_scene_session_displays_scene_context_until_first_turn_commits() {
    use super::{command::SessionSceneSource, execute::Executor, terminal};
    use nekos::components::writing::persistence::{NARRATIVE, NARRATIVE_VERSION};
    use nekos_contracts::persistence::{CommitBatch, Document};

    let dir = tempfile::tempdir().unwrap();
    let scenes_dir = dir.path().join("scenes");
    std::fs::create_dir_all(&scenes_dir).unwrap();
    let scene_context = "### 时间：2026-09-04T08:00:00+09:00\n\n[周五早晨，一楼店面还没有客人。]";
    std::fs::write(
        scenes_dir.join("cafe.toml"),
        format!(
            "version = 2\nid = \"cafe\"\ntitle = \"La Soleil 的工作日早晨\"\ninitial_time = \"2026-09-04T08:00:00+09:00\"\ncontext = \"\"\"\n{scene_context}\n\"\"\"\n"
        ),
    )
    .unwrap();

    let runtime = offline_runtime(&dir.path().join("game.db")).await;
    let mut executor = Executor::new(&runtime, "嘉祥", scenes_dir.clone())
        .await
        .unwrap();

    // 1. Creating a 0-turn scene session renders scene title and scene context.
    let created = executor
        .execute(Command::SessionNew(Some(SessionSceneSource::Id(
            "cafe".into(),
        ))))
        .await;
    assert!(created.failure.is_none());
    let scene_session_id = executor.current_session_id().unwrap().to_owned();
    let (mut out, mut err) = (Vec::new(), Vec::new());
    terminal::render(&created, &mut out, &mut err).unwrap();
    assert!(err.is_empty());
    let created_text = String::from_utf8(out).unwrap();
    assert!(created_text.contains("场景标题: La Soleil 的工作日早晨（新会话，尚未产生回合）"));
    assert!(created_text.contains(&format!("\n[场景前情]\n{scene_context}\n")));

    // 2. Creating a blank 0-turn session renders neither scene title nor scene context.
    let blank = executor.execute(Command::SessionNew(None)).await;
    assert!(blank.failure.is_none());
    let (mut out, mut err) = (Vec::new(), Vec::new());
    terminal::render(&blank, &mut out, &mut err).unwrap();
    assert!(err.is_empty());
    let blank_text = String::from_utf8(out).unwrap();
    assert!(!blank_text.contains("场景标题:"));
    assert!(!blank_text.contains("[场景前情]"));

    // 3. Loading a 0-turn scene session renders its scene context.
    let loaded = executor
        .execute(Command::SessionLoad(scene_session_id.clone()))
        .await;
    assert!(loaded.failure.is_none());
    let (mut out, mut err) = (Vec::new(), Vec::new());
    terminal::render(&loaded, &mut out, &mut err).unwrap();
    assert!(err.is_empty());
    let loaded_text = String::from_utf8(out).unwrap();
    assert!(loaded_text.contains("场景标题: La Soleil 的工作日早晨（新会话，尚未产生回合）"));
    assert!(loaded_text.contains(&format!("\n[场景前情]\n{scene_context}\n")));

    // 4. Resuming a 0-turn scene session via startup banner also renders scene context.
    let mut banner_out = Vec::new();
    let initial_echo = executor.initial_echo().await;
    terminal::render_banner(&mut banner_out, initial_echo.as_ref()).unwrap();
    let banner_text = String::from_utf8(banner_out).unwrap();
    assert!(banner_text.contains("NEKOS 持久化 RP 运行时"));
    assert!(banner_text.contains("场景标题: La Soleil 的工作日早晨（新会话，尚未产生回合）"));
    assert!(banner_text.contains(&format!("\n[场景前情]\n{scene_context}\n")));

    // 5. Once a turn is committed, resuming shows the latest turn instead of scene context.
    let expected = runtime.storage().boundary(&scene_session_id).await.unwrap();
    if let Some(session) = executor.foreground.take() {
        session.close().await;
    }
    runtime
        .storage()
        .commit_batch(CommitBatch {
            expected,
            turn_id: "turn-1".into(),
            request_id: "req-1".into(),
            turn_sequence: 1,
            user_input: "嘉祥：早安。".into(),
            end_time: "2026-09-04T08:05:00+09:00".into(),
            usage: vec![],
            attempt_id: "attempt-1".into(),
            documents: vec![
                Document::encode(
                    NARRATIVE,
                    NARRATIVE_VERSION,
                    &serde_json::json!({
                        "elapsed_minutes": 5,
                        "narrative": "巧克力：早安，主人！",
                    }),
                )
                .unwrap(),
            ],
        })
        .await
        .unwrap();

    let mut resumed_executor = Executor::new(&runtime, "嘉祥", scenes_dir)
        .await
        .unwrap();
    let reloaded = resumed_executor
        .execute(Command::SessionLoad(scene_session_id))
        .await;
    assert!(reloaded.failure.is_none());
    let (mut out, mut err) = (Vec::new(), Vec::new());
    terminal::render(&reloaded, &mut out, &mut err).unwrap();
    assert!(err.is_empty());
    let reloaded_text = String::from_utf8(out).unwrap();
    assert!(reloaded_text.contains("巧克力：早安，主人！"));
    assert!(!reloaded_text.contains("场景标题:"));
    assert!(!reloaded_text.contains("[场景前情]"));

    // 6. Forking back to turn 0 displays the scene context again.
    let forked_zero = resumed_executor
        .execute(Command::Fork {
            turn: Some("0".into()),
            before: None,
        })
        .await;
    assert!(forked_zero.failure.is_none());
    let (mut out, mut err) = (Vec::new(), Vec::new());
    terminal::render(&forked_zero, &mut out, &mut err).unwrap();
    assert!(err.is_empty());
    let forked_text = String::from_utf8(out).unwrap();
    assert!(forked_text.contains("场景标题: La Soleil 的工作日早晨（新会话，尚未产生回合）"));
    assert!(forked_text.contains(&format!("\n[场景前情]\n{scene_context}\n")));
}
