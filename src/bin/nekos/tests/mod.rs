use crate::session::{
    command::{Command, DramaAction, PlanningAction},
    files::{export_session, scan_scenes},
};
use nekos::components::context::persistence as context_storage;
use nekos::components::scenes::SceneFile;
use nekos::components::sessions;
use nekos_contracts::Usage;
use std::{collections::HashSet, path::Path, path::PathBuf};

#[path = "../../../../tests/support/adv_images.rs"]
mod adv_images;
#[path = "../../../../tests/support/adv_portraits.rs"]
mod adv_portraits;

const SCENE_FIXTURES: &str = "tests/fixtures/scenes";
const CONFIG_FIXTURES: &str = "tests/fixtures/config";

#[test]
fn startup_banner_without_session_shows_scene_list_command() {
    let mut out = Vec::new();
    crate::session::render::render_banner(&mut out, None).unwrap();
    assert!(String::from_utf8(out).unwrap().contains(":scene list"));
}

#[test]
fn command_parser_parses_core_repl_commands() {
    for (input, expected) in [
        (":quit", Command::Quit),
        (":continue", Command::Continue),
        (":retry", Command::Retry),
        (":adv-retry 12", Command::AdvRetry(Some("12".into()))),
        (":adv-retry", Command::AdvRetry(None)),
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
            Command::SessionNew(Some(crate::session::command::SessionSceneSource::Id(
                "bakery".into(),
            ))),
        ),
        (
            ":session new --file my-scene.toml",
            Command::SessionNew(Some(crate::session::command::SessionSceneSource::File(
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
fn command_parser_treats_hash_as_argument_text_without_changing_shell_quoting() {
    for input in [
        ":adv-retry #1",
        ":adv-retry\t'#1'",
        r##":adv-retry "#1""##,
        r":adv-retry \#1",
    ] {
        assert_eq!(
            Command::parse(input).unwrap(),
            Command::AdvRetry(Some("#1".into()))
        );
    }
    assert_eq!(
        Command::parse(":fork --before #2").unwrap(),
        Command::Fork {
            turn: None,
            before: Some("#2".into())
        }
    );
    assert_eq!(
        Command::parse(":debug history --turn #3").unwrap(),
        Command::DebugHistory {
            all: false,
            limit: None,
            turn: Some("#3".into())
        }
    );
    assert_eq!(
        Command::parse(":debug attempt --turn #3 --input").unwrap(),
        Command::DebugAttempt {
            selector: None,
            turn: Some("#3".into()),
            kind: None,
            stage: None,
            input: true
        }
    );
    assert_eq!(
        Command::parse(r#":options #中文 '间隔  #2' "\#3" \#4 ÿ"#).unwrap(),
        Command::Options(Some(r"#中文 间隔  #2 \#3 #4 ÿ".into()))
    );
    assert_eq!(Command::parse("#1").unwrap(), Command::Turn("#1".into()));
    for input in [":adv-retry #1 #2", ":adv-retry #1'", ":fork #1 --before #2"] {
        assert!(Command::parse(input).is_err(), "{input}");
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
        Command::SessionNew(Some(crate::session::command::SessionSceneSource::File(
            "my scene.toml".into()
        )))
    );
    assert_eq!(
        Command::parse(":session new -f 'my scene.toml'").unwrap(),
        Command::SessionNew(Some(crate::session::command::SessionSceneSource::File(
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
        crate::session::render::render_parse_feedback(&error, &mut out, &mut err).unwrap();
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
        (":debug attempts --help", "duplicate"),
        (":debug drama --help", "draw"),
    ] {
        let help = Command::parse(input).unwrap_err();
        assert_eq!(help.kind(), clap::error::ErrorKind::DisplayHelp);
        let (mut out, mut err) = (Vec::new(), Vec::new());
        crate::session::render::render_parse_feedback(&help, &mut out, &mut err).unwrap();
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
async fn scene_discovery_returns_the_checked_files() {
    let directory = Path::new(SCENE_FIXTURES);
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
#[derive(Clone, Copy)]
pub(crate) struct OfflineClient;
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
    use nekos::{
        components::{
            options::config::file::OptionsConfigFile, review::config::file::load_review_config,
            writing::config::file::WritingConfigFile,
        },
        orchestrator::config::{WorkflowConfig, WorkflowConfigData},
    };
    let root = Path::new(CONFIG_FIXTURES);
    let writing = WritingConfigFile::load(&root.join("writing.toml")).unwrap();
    ReplComponentConfig {
        workflow: WorkflowConfig::new(WorkflowConfigData {
            max_revision_rounds: 3,
        })
        .check()
        .unwrap(),
        writer: writing.draft(root).unwrap(),
        revision_writer: writing.revision(root).unwrap(),
        review: load_review_config(&root.join("review.toml")).unwrap(),
        options: OptionsConfigFile::load_checked(&root.join("options.toml")).unwrap(),
    }
}

pub(crate) async fn offline_runtime(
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
    fixture_runtime(
        path,
        options_client,
        OfflineClient,
        crate::catalog_fixture::catalog(),
        None,
    )
    .await
}
async fn fixture_runtime<T: nekos_inference::types::StructuredClient + Clone + 'static>(
    path: &Path,
    options_client: Option<Box<dyn nekos_inference::types::StructuredClient>>,
    client: T,
    catalog: std::sync::Arc<nekos::components::adv::Catalog>,
    adv: Option<nekos::components::adv::Binding<Box<dyn nekos_inference::types::StructuredClient>>>,
) -> nekos::orchestrator::Orchestrator<T, T, nekos_inference::InferenceClient> {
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
        catalog,
        adv,
        draft: client.clone(),
        revision: client.clone(),
        audits: review
            .audits
            .iter()
            .map(|a| (a.id.clone(), client.clone()))
            .collect(),
        verification: client.clone(),
        revision_continuity: client.clone(),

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
    use crate::session::{
        execute::Executor,
        result::{Event, Failure},
    };
    let directory = tempfile::tempdir().unwrap();
    let runtime = offline_runtime(&directory.path().join("game.db")).await;
    let mut executor = Executor::new(&runtime, "嘉祥", PathBuf::from(SCENE_FIXTURES))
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
    use crate::session::{execute::Executor, render, result::Failure};
    let directory = tempfile::tempdir().unwrap();
    let runtime = offline_runtime(&directory.path().join("game.db")).await;
    let mut executor = Executor::new(&runtime, "嘉祥", PathBuf::from(SCENE_FIXTURES))
        .await
        .unwrap();
    let missing = executor.execute(Command::Turn(String::new())).await;
    assert!(matches!(&missing.failure, Some(Failure::Command(_))));
    let (mut out, mut err) = (Vec::new(), Vec::new());
    render::render(&missing, &mut out, &mut err).unwrap();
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
    render::render(&failed, &mut out, &mut err).unwrap();
    let error = String::from_utf8(err).unwrap();
    assert!(
        error.contains("回合执行失败（未提交任何变更）:")
            && error.contains("offline writer failure"),
        "{error}"
    );
    assert!(!error.contains("请修正输入后重试"));
    assert!(out.is_empty());
    assert_eq!(executor.current_session_id(), Some(selected.as_str()));
    let selected_boundary = runtime.storage().boundary(&selected).await.unwrap();
    assert!(
        context_storage::transcript(runtime.storage(), &selected_boundary)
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
    use crate::session::{
        render,
        result::{Event, Execution, Failure},
    };
    let execution = Execution {
        events: vec![Event::PlayerSet("嘉祥".into())],
        quit: false,
        failure: Some(Failure::Command(anyhow::anyhow!("create failed"))),
    };
    let (mut out, mut err) = (Vec::new(), Vec::new());
    render::render(&execution, &mut out, &mut err).unwrap();
    assert_eq!(String::from_utf8(out).unwrap(), "主控角色已设置为：嘉祥\n");
    assert_eq!(
        String::from_utf8(err).unwrap(),
        "命令执行失败: create failed\n请修正输入后重试。\n"
    );
}

#[tokio::test]
async fn retry_and_choose_guards_work_properly() {
    use crate::session::{execute::Executor, result::Failure};
    let directory = tempfile::tempdir().unwrap();
    let runtime = offline_runtime(&directory.path().join("game.db")).await;
    let mut executor = Executor::new(&runtime, "嘉祥", PathBuf::from(SCENE_FIXTURES))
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
async fn unchanged_session_and_player_preserve_the_failed_request() {
    use crate::session::execute::{Executor, RetryableAction};
    let directory = tempfile::tempdir().unwrap();
    let runtime = offline_runtime(&directory.path().join("game.db")).await;
    let mut executor = Executor::new(&runtime, "嘉祥", PathBuf::from(SCENE_FIXTURES))
        .await
        .unwrap();
    assert!(executor.player_choices().iter().any(|name| name == "嘉祥"));
    assert!(
        executor
            .execute(Command::SessionNew(None))
            .await
            .failure
            .is_none()
    );
    let selected = executor.current_session_id().unwrap().to_owned();
    assert!(
        executor
            .execute(Command::Turn("这句话需要重试。".into()))
            .await
            .failure
            .is_some()
    );
    for command in [
        Command::SessionLoad(selected),
        Command::PlayerSet("嘉祥".into()),
    ] {
        assert!(executor.execute(command).await.failure.is_none());
        assert!(
            matches!(executor.retryable(), Some(RetryableAction::Turn {input,..}) if input == "这句话需要重试。")
        );
    }
    assert!(
        executor
            .execute(Command::PlayerSet("香草".into()))
            .await
            .failure
            .is_none()
    );
    assert!(executor.retryable().is_none());
}

#[tokio::test]
async fn debug_config_and_lanes_return_structured_data() {
    use crate::session::{execute::Executor, result::Event};
    use nekos_contracts::backend::{Authority, BackendConversation, ConversationState};
    let directory = tempfile::tempdir().unwrap();
    let runtime = offline_runtime(&directory.path().join("game.db")).await;
    let mut executor = Executor::new(&runtime, "嘉祥", PathBuf::from(SCENE_FIXTURES))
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
    let [Event::Config(config_info)] = config_res.events.as_slice() else {
        panic!(
            "expected single Event::Config, got {} events",
            config_res.events.len()
        );
    };
    let mut rendered_config = Vec::new();
    crate::session::render::render_config(&mut rendered_config, config_info).unwrap();
    let rendered_config = String::from_utf8(rendered_config).unwrap();
    assert!(
        rendered_config.contains("turn_reminder=")
            && !rendered_config.contains("thinking_enabled=")
            && !rendered_config.contains("retain_attempt_thought_signatures="),
        "{rendered_config}"
    );
    assert!(
        rendered_config.contains("include_target_narrative=")
            && rendered_config.contains("scene=")
            && rendered_config.contains("world="),
        "{rendered_config}"
    );
    for secret_marker in ["API_KEY", "Bearer ", "sk-", "SECRET", "TOKEN="] {
        assert!(
            !rendered_config.contains(secret_marker),
            "credential marker {secret_marker} leaked into :debug config: {rendered_config}"
        );
    }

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
    use crate::cli::terminal::ReplHelper;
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
    use crate::session::execute::Executor;
    use tokio_rusqlite::rusqlite::{Connection, params};

    let mut executor = Executor::new(runtime, "嘉祥", PathBuf::from(SCENE_FIXTURES))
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
    use crate::session::execute::Executor;

    let directory = tempfile::tempdir().unwrap();
    let db_path = directory.path().join("game.db");
    let runtime = offline_runtime(&db_path).await;
    let original_id = populate_two_turn_session(&runtime, &db_path).await;
    let mut executor = Executor::new(&runtime, "嘉祥", PathBuf::from(SCENE_FIXTURES))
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
    use crate::session::{execute::Executor, result::Failure};

    let directory = tempfile::tempdir().unwrap();
    let db_path = directory.path().join("game.db");
    let runtime = offline_runtime(&db_path).await;
    let original_id = populate_two_turn_session(&runtime, &db_path).await;
    let mut executor = Executor::new(&runtime, "嘉祥", PathBuf::from(SCENE_FIXTURES))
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
    use crate::session::{execute::Executor, result::Event};
    use nekos_contracts::persistence::AttemptStatus;

    let directory = tempfile::tempdir().unwrap();
    let runtime = offline_runtime(&directory.path().join("game.db")).await;
    let mut executor = Executor::new(&runtime, "嘉祥", PathBuf::from(SCENE_FIXTURES))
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
    use crate::session::{
        execute::Executor,
        result::{Event, Failure},
    };

    let directory = tempfile::tempdir().unwrap();
    let runtime = offline_runtime(&directory.path().join("game.db")).await;
    let mut executor = Executor::new(&runtime, "嘉祥", PathBuf::from(SCENE_FIXTURES))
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
    use crate::session::render::{render_config, render_planning, render_state};
    use nekos::components::context::{HistoryPolicy, StoryContext};
    use nekos::components::planning::state::PlanningState;
    use nekos::orchestrator::{
        DebugAuditBinding, DebugBackendCacheStrategy, DebugConfigInfo,
        DebugDramaInterventionConfig, DebugExpressionTaskBinding, DebugModelBinding,
        DebugPlanningWindowsConfig, DebugRepetitionConfig, DebugTaskBinding, DebugWritingConfig,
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
    let mut config_out = Vec::new();
    let mut config = DebugConfigInfo {
        content_id: "fixture".into(),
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
        writer_history: HistoryPolicy::full(),
        writer_config: DebugWritingConfig {
            has_turn_reminder: true,
        },
        revision_writer_binding: DebugModelBinding {
            backend: "backend_rw".into(),
            model: "model_rw".into(),
        },
        revision_writer_history: HistoryPolicy::full(),
        revision_writer_config: DebugWritingConfig {
            has_turn_reminder: false,
        },
        verification_binding: DebugModelBinding {
            backend: "backend_v".into(),
            model: "model_v".into(),
        },
        verification_history: HistoryPolicy::full(),
        verification_prefix_scope: "review_full".into(),
        revision_continuity_binding: DebugModelBinding {
            backend: "backend_c".into(),
            model: "model_c".into(),
        },
        revision_continuity_history: HistoryPolicy::full(),
        revision_continuity_prefix_scope: "review_full".into(),
        audit_bindings: vec![DebugAuditBinding {
            id: "continuity".into(),
            world: nekos::components::review::config::AuditWorldMode::Review,
            history: HistoryPolicy::full(),
            prefix_scope: "review_full".into(),
            binding: DebugModelBinding {
                backend: "audit_backend".into(),
                model: "audit_model".into(),
            },
        }],
        repetition: DebugRepetitionConfig {
            enabled: true,
            history: HistoryPolicy::compact(55_000, 16).unwrap(),
            recent_window: 8,
            focus_window: 4,
            replay_window: 16,
        },
        repetition_binding: Some(DebugModelBinding {
            backend: "rep_backend".into(),
            model: "rep_model".into(),
        }),
        expression_tasks: vec![
            DebugExpressionTaskBinding {
                id: "expression".into(),
                enabled: true,
                history: HistoryPolicy::compact(55_000, 5).unwrap(),
                scene: true,
                recent_turns: 5,
                include_target_narrative: true,
                world: nekos::components::expression_tasks::config::WorldMode::Review,
                binding: DebugModelBinding {
                    backend: "expression_backend".into(),
                    model: "expression_model".into(),
                },
            },
            DebugExpressionTaskBinding {
                id: "expression_plain".into(),
                enabled: false,
                history: HistoryPolicy::full(),
                scene: false,
                recent_turns: 0,
                include_target_narrative: false,
                world: nekos::components::expression_tasks::config::WorldMode::None,
                binding: DebugModelBinding {
                    backend: "-".into(),
                    model: "-".into(),
                },
            },
        ],
        planner_enabled: true,
        writer_policy: None,
        background_context: Some(nekos::orchestrator::DebugBackgroundContextConfig {
            history: HistoryPolicy::full(),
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
            history: Some(HistoryPolicy::full()),
            binding: DebugModelBinding {
                backend: "planning_backend".into(),
                model: "planning_model".into(),
            },
        }],
        drama_enabled: true,
        drama_intervention: Some(DebugDramaInterventionConfig {
            proactive_candidates: 3,
            evidence_candidates: 4,
            cooldown_turns: 2,
            max_direction_actors: 4,
            sampling_seed: Some("eval-seed-42".into()),
            appearance_window: 8,
            appearance_penalty: 3,
        }),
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
        }),
        reactive_comedy: Some(nekos::orchestrator::DebugReactiveComedyConfig {
            enabled: true,
            probability: 1.0,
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
            history: HistoryPolicy::compact(65_000, 8).unwrap(),
        }),
        payoff: Some(nekos::orchestrator::DebugPayoffConfig {
            backoff_schedule_turns: vec![3, 6, 12],
        }),
        turn_assessment_history: Some(HistoryPolicy::compact(55_000, 8).unwrap()),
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
        adv: Some(nekos::orchestrator::DebugAdvConfig {
            direction: Some(nekos::orchestrator::DebugDirectionConfig {
                history_turns: 2,
                idle_actors: 8,
                binding: DebugModelBinding {
                    backend: "dir_backend".into(),
                    model: "dir_model".into(),
                },
                protocol_repair_attempts: 1,
            }),
            image_model: None,
            image_effort: None,
            policy: None,
            binding: DebugModelBinding {
                backend: "adv_backend".into(),
                model: "adv_model".into(),
            },
            protocol_repair_attempts: 2,
        }),
        options: nekos::orchestrator::DebugOptionsConfig {
            enabled: true,
            option_count: 3,
            history: HistoryPolicy::full(),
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
        "正文初稿模型: backend_w:model_w (history=full, turn_reminder=true)",
        "正文返修模型: backend_rw:model_rw (history=full, turn_reminder=false)",
        "终验模型: backend_v:model_v (history=full, prefix_scope=review_full)",
        "连续性检查模型: backend_c:model_c (history=full, prefix_scope=review_full)",
        "重复检查: 启用=true, history=compact(limit=55000, retain=16), recent_window=8, focus_window=4, replay_window=16, 绑定=rep_backend:rep_model",
        "  - continuity (world=review, history=full, prefix_scope=review_full): audit_backend:audit_model",
        "  - expression (启用=true, history=compact(limit=55000, retain=5), scene=true, recent_turns=5, include_target_narrative=true, world=review): expression_backend:expression_model",
        "  - expression_plain (启用=false, history=full, scene=false, recent_turns=0, include_target_narrative=false, world=none): -:-",
        "Drama 干预参数: cooldown_turns=2, max_direction_actors=4, sampling_seed=eval-seed-42, diversity.appearance_window=8, diversity.appearance_penalty=3",
        "背景更新上下文: history=full, prefix_scope=background_full",
        "规划逻辑窗口: persona.metric_window=8, relationships.opportunity_window=8, characterizations.metric_window=8",
        "  - background (启用=false, history=full): planning_backend:planning_model",
        "伏笔设定: 候选数=5, 活跃上限=30, 定时休眠上限=40, history=compact(limit=65000, retain=8)",
        "普通人物动机: 直接准入=3，需核验现场依据=4",
        "伏笔回收: 写手直接切入，退避阶梯=[3, 6, 12]",
        "ADV 背景判定已启用，绑定 adv_backend:adv_model，输出纠错上限 2 次，调用失败或纠错耗尽时中止本轮",
        "  本地动态待机可用 8 人",
        "  立绘分镜 dir_backend:dir_model，与判景并行，读取最近 2 轮原文，镜头、动作与表情合计最多纠错 1 次。仅表情出错时锁定镜头和动作，调用失败或纠错耗尽时中止本轮",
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
        config_str.contains(
            "建议选项: 启用=true, 数量=3, history=full, 纠错预算=1, 绑定=opt_backend:opt_model"
        ),
        "{config_str}"
    );
    assert!(
        config_str.contains(
            "本轮现场判断（基调、互动对象、环境与愿望）: 历史=compact(limit=55000, retain=8)"
        ),
        "{config_str}"
    );
    assert!(
        config_str.contains("侧面喜剧: 启用=true, 概率=0.25, 具备喜剧资格侧面=23/41"),
        "{config_str}"
    );
    assert!(
        config_str.contains(
            "环境多样性: 启用=true, 入场概率=0.5, 罕见概率=0.2, 轮次压力=1, 分钟上限=30, 分钟步长=10, 概率除数=16, 冷却轮数=2, 去重窗口=8"
        ),
        "{config_str}"
    );
    assert!(
        config_str.contains(
            "人物愿望: 启用=true, 目标池=2, 休眠上限=4, 最大留存=16, 未采纳上限=2, 生成冷却=2, 浮现冷却=2, 去重窗口=8, 轮次压力=1, 分钟上限=30, 分钟步长=10, 概率除数=16, 具备愿望资格侧面=18/41"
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
    assert!(config_str.contains("  独立出图已禁用"), "{config_str}");

    let adv = config.adv.as_mut().unwrap();
    adv.image_model = Some("img_model".into());
    adv.image_effort = Some("medium".into());
    adv.policy = Some(
        adv_images::policy()
            .try_into::<nekos::components::adv::Policy>()
            .unwrap()
            .check()
            .unwrap(),
    );
    let mut images_out = Vec::new();
    render_config(&mut images_out, &config).unwrap();
    let images_str = String::from_utf8(images_out).unwrap();
    assert!(
        images_str.contains("  独立出图 codex-app-server:img_model (medium)"),
        "{images_str}"
    );
    assert!(
        images_str.contains("  环境差分和同地点新机位会向出图模型发送对应底图"),
        "{images_str}"
    );
    assert!(!images_str.contains("独立出图已禁用"), "{images_str}");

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
    render_planning(
        &mut bg_out,
        &planning_state,
        Some(&PlanningAction::Background),
    )
    .unwrap();
    let bg_str = String::from_utf8(bg_out).unwrap();
    assert!(
        bg_str.contains("红豆@厨房（离屏自 2026-10-01T12:00:00Z"),
        "{bg_str}"
    );
}

#[test]
fn debug_drama_renders_comedy_permission_summary() {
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
        });
    drama.creative.comedy_permission = Some(
        nekos::components::planning::drama::events::ComedyPermission::Facet {
            actors: vec!["巧克力".into()],
            single_beat: true,
        },
    );
    drama.last_trace = Some(serde_json::json!({
        "turn": 1,
        "facet_comedy": {
            "enabled": true,
            "probability": 0.25,
            "requested": true,
            "facets": [{"actor": "巧克力", "facet_id": "chocola_1", "eligible": true, "roll": 0.1, "requested": true}]
        }
    }));
    let drama_summary = crate::session::drama_debug::format(Some(&drama), 1, None).unwrap();
    assert!(
        drama_summary.contains("正文喜剧许可：人物侧面 · 巧克力 · 当拍收束"),
        "{drama_summary}"
    );
    assert!(!drama_summary.contains("核心爆点："));
    let drama_draw =
        crate::session::drama_debug::format(Some(&drama), 1, Some(&crate::session::command::DramaAction::Draw))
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
    let summary = crate::session::drama_debug::format(Some(&drama), 2, None).unwrap();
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

    let summary = crate::session::drama_debug::format(Some(&drama), 3, None).unwrap();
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
        crate::session::drama_debug::format(Some(&drama), 3, Some(&crate::session::command::DramaAction::Draw))
            .unwrap();
    assert!(
        draw_text.contains("跳过常规抽选（环境变数优先）"),
        "{draw_text}"
    );
    assert!(draw_text.contains("外生环境抽选"), "{draw_text}");
    assert!(draw_text.contains("触发时机：入场定调"), "{draw_text}");
    assert!(draw_text.contains("偏离度档位：罕见反常"), "{draw_text}");

    let shown = crate::session::drama_debug::format(
        Some(&drama),
        3,
        Some(&crate::session::command::DramaAction::Show("env-debug-1".into())),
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
            stage: "drama_turn_assessment".into(),
            backend: "antigravity".into(),
            model: "gemini-4-argon-low".into(),
            input: Some("{}".into()),
            output: serde_json::json!({
                "tone_category":"routine_neutral", "interaction_targets":["甲"],
                "trigger_kind":"entry", "evaluations":[{"id":"wish-1","verdict":"mention_ahead"}]
            }).to_string(),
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
    crate::session::render::render_attempt(&mut attempt_out, &attempt, &stages, false).unwrap();
    let attempt_str = String::from_utf8(attempt_out).unwrap();
    for expected in [
        "[本轮现场判断]",
        "语境分类：日常平缓",
        "直接互动对象：甲",
        "触发时机：入场定调",
        "逐条愿望判定",
        "ID：wish-1",
        "判定结论：顺势提及",
    ] {
        assert!(
            attempt_str.contains(expected),
            "missing {expected}: {attempt_str}"
        );
    }
    assert!(
        attempt_str.contains("[旧版外生环境候选构思]"),
        "{attempt_str}"
    );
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
    crate::session::render::render_attempt(&mut with_input, &attempt, &stages, true).unwrap();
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
        (":debug adv", Command::DebugAdv { json: false }),
        (":debug adv json", Command::DebugAdv { json: true }),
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

    let helper = crate::cli::terminal::ReplHelper {
        file_completer: FilenameCompleter::new(),
        scene_ids: vec![],
        session_ids: vec![],
    };
    let history = DefaultHistory::new();
    let ctx = rustyline::Context::new(&history);

    for (prefix, expected_cmd) in [
        (":opt", ":options"),
        (":choose --", ":choose --edit"),
        (":adv-r", ":adv-retry"),
        (":debug adv j", ":debug adv json"),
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
    use crate::session::execute::Executor;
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
            crate::session::render::render(&failed, &mut out, &mut err).unwrap();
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
    use crate::session::result::{Event, Execution, Failure};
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
    crate::session::render::render(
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
    crate::session::render::render(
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
    crate::session::render::render(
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
    crate::session::render::render_attempt(&mut attempt_out, &attempt, &stages, false).unwrap();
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
    let mut executor =
        crate::session::execute::Executor::new(&runtime, "嘉祥", PathBuf::from(SCENE_FIXTURES))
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
    crate::session::render::render(&result, &mut out, &mut err).unwrap();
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
    use crate::session::{command::SessionSceneSource, execute::Executor, result::Event};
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
        executor
            .session_echo(&first_id)
            .await
            .unwrap()
            .scene_title
            .as_deref(),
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
    let fork_ctx =
        nekos::components::context::persistence::load_context(runtime.storage(), &fork_id)
            .await
            .unwrap();
    assert!(fork_ctx.scene_context.contains("第一版场景前情"));
    assert_eq!(fork_ctx.current_time, "2026-09-04T08:00:00+09:00");
    assert_eq!(
        executor
            .session_echo(&fork_id)
            .await
            .unwrap()
            .scene_title
            .as_deref(),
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
        executor
            .session_echo(&second_id)
            .await
            .unwrap()
            .scene_title
            .as_deref(),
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
        .execute(Command::SessionNew(Some(SessionSceneSource::File(
            external,
        ))))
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
        executor
            .session_echo(&third_id)
            .await
            .unwrap()
            .scene_title
            .as_deref(),
        Some("External Scene")
    );
}

#[tokio::test]
async fn zero_turn_scene_session_displays_scene_context_until_first_turn_commits() {
    use crate::session::{command::SessionSceneSource, execute::Executor, render};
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
    render::render(&created, &mut out, &mut err).unwrap();
    assert!(err.is_empty());
    let created_text = String::from_utf8(out).unwrap();
    assert!(created_text.contains("场景标题: La Soleil 的工作日早晨（新会话，尚未产生回合）"));
    assert!(created_text.contains(&format!("\n[场景前情]\n{scene_context}\n")));

    // 2. Creating a blank 0-turn session renders neither scene title nor scene context.
    let blank = executor.execute(Command::SessionNew(None)).await;
    assert!(blank.failure.is_none());
    let (mut out, mut err) = (Vec::new(), Vec::new());
    render::render(&blank, &mut out, &mut err).unwrap();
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
    render::render(&loaded, &mut out, &mut err).unwrap();
    assert!(err.is_empty());
    let loaded_text = String::from_utf8(out).unwrap();
    assert!(loaded_text.contains("场景标题: La Soleil 的工作日早晨（新会话，尚未产生回合）"));
    assert!(loaded_text.contains(&format!("\n[场景前情]\n{scene_context}\n")));

    // 4. Resuming a 0-turn scene session via startup banner also renders scene context.
    let mut banner_out = Vec::new();
    let initial_echo = executor.initial_echo().await;
    render::render_banner(&mut banner_out, initial_echo.as_ref()).unwrap();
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

    let mut resumed_executor = Executor::new(&runtime, "嘉祥", scenes_dir).await.unwrap();
    let reloaded = resumed_executor
        .execute(Command::SessionLoad(scene_session_id))
        .await;
    assert!(reloaded.failure.is_none());
    let (mut out, mut err) = (Vec::new(), Vec::new());
    render::render(&reloaded, &mut out, &mut err).unwrap();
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
    render::render(&forked_zero, &mut out, &mut err).unwrap();
    assert!(err.is_empty());
    let forked_text = String::from_utf8(out).unwrap();
    assert!(forked_text.contains("场景标题: La Soleil 的工作日早晨（新会话，尚未产生回合）"));
    assert!(forked_text.contains(&format!("\n[场景前情]\n{scene_context}\n")));
}

#[test]
fn web_cancel_arms_force_exit_only_when_delivered() {
    use crate::session::TurnInterrupt;
    let (tx, mut rx) = tokio::sync::oneshot::channel();
    let mut interrupt = TurnInterrupt::Ready(tx);
    assert!(interrupt.request_cancel());
    assert_eq!(rx.try_recv(), Ok(()));
    assert!(!interrupt.request_cancel());
    let mut notices = 0usize;
    assert!(!interrupt.ctrl_c(|| notices += 1));
    assert_eq!(notices, 1);
    assert!(interrupt.ctrl_c(|| panic!("second host ctrl_c should force exit directly")));

    let (tx, rx) = tokio::sync::oneshot::channel();
    drop(rx);
    let mut interrupt = TurnInterrupt::Ready(tx);
    assert!(!interrupt.request_cancel());
    assert!(!interrupt.ctrl_c(|| panic!("already committing")));
    assert!(!interrupt.ctrl_c(|| panic!("still committing")));
}

#[tokio::test]
async fn ctrl_c_gating_skips_notice_and_exit_after_cancel_receiver_drops() {
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };

    // 1. Local commit phase: cancel_rx was already dropped before Ctrl+C arrives.
    let (cancel_tx, cancel_rx) = tokio::sync::oneshot::channel();
    drop(cancel_rx);
    let waits = Arc::new(AtomicUsize::new(0));
    let notices = Arc::new(AtomicUsize::new(0));
    let waits_clone = Arc::clone(&waits);
    let notices_clone = Arc::clone(&notices);
    let should_exit = crate::session::handle_turn_ctrl_c(
        move || {
            waits_clone.fetch_add(1, Ordering::SeqCst);
            std::future::ready(Ok(()))
        },
        cancel_tx,
        move || {
            notices_clone.fetch_add(1, Ordering::SeqCst);
        },
    )
    .await;
    assert!(!should_exit, "commit-phase Ctrl+C must not force exit(130)");
    assert_eq!(notices.load(Ordering::SeqCst), 0);
    assert_eq!(waits.load(Ordering::SeqCst), 1);

    // 2. Generation phase with a single Ctrl+C (second signal fails/does not arrive):
    // sends cancel and prints notice, but does not force exit.
    let (cancel_tx, cancel_rx) = tokio::sync::oneshot::channel();
    let waits = Arc::new(AtomicUsize::new(0));
    let notices = Arc::new(AtomicUsize::new(0));
    let waits_clone = Arc::clone(&waits);
    let notices_clone = Arc::clone(&notices);
    let should_exit = crate::session::handle_turn_ctrl_c(
        move || {
            let n = waits_clone.fetch_add(1, Ordering::SeqCst);
            let res = if n == 0 {
                Ok(())
            } else {
                Err(std::io::Error::new(
                    std::io::ErrorKind::Interrupted,
                    "no second signal",
                ))
            };
            std::future::ready(res)
        },
        cancel_tx,
        move || {
            notices_clone.fetch_add(1, Ordering::SeqCst);
        },
    )
    .await;
    assert!(!should_exit);
    assert!(cancel_rx.await.is_ok());
    assert_eq!(notices.load(Ordering::SeqCst), 1);
    assert_eq!(waits.load(Ordering::SeqCst), 2);

    // 3. Generation phase with two Ctrl+C signals: prints notice and requests forced exit(130).
    let (cancel_tx, cancel_rx) = tokio::sync::oneshot::channel();
    let waits = Arc::new(AtomicUsize::new(0));
    let notices = Arc::new(AtomicUsize::new(0));
    let waits_clone = Arc::clone(&waits);
    let notices_clone = Arc::clone(&notices);
    let should_exit = crate::session::handle_turn_ctrl_c(
        move || {
            waits_clone.fetch_add(1, Ordering::SeqCst);
            std::future::ready(Ok(()))
        },
        cancel_tx,
        move || {
            notices_clone.fetch_add(1, Ordering::SeqCst);
        },
    )
    .await;
    assert!(should_exit);
    assert!(cancel_rx.await.is_ok());
    assert_eq!(notices.load(Ordering::SeqCst), 1);
    assert_eq!(waits.load(Ordering::SeqCst), 2);

    // 4. Signal listener failure before any Ctrl+C: does not cancel or notify.
    let (cancel_tx, cancel_rx) = tokio::sync::oneshot::channel();
    let notices = Arc::new(AtomicUsize::new(0));
    let notices_clone = Arc::clone(&notices);
    let should_exit = crate::session::handle_turn_ctrl_c(
        || std::future::ready(Err(std::io::Error::other("signal handler unavailable"))),
        cancel_tx,
        move || {
            notices_clone.fetch_add(1, Ordering::SeqCst);
        },
    )
    .await;
    assert!(!should_exit);
    assert!(cancel_rx.await.is_err());
    assert_eq!(notices.load(Ordering::SeqCst), 0);
}

#[test]
fn debug_attempt_renders_writer_and_options_stages_from_json_value() {
    use nekos_contracts::persistence::{
        AttemptKind, AttemptStatus, GenerationAttempt, GenerationAttemptData, GenerationStage,
    };

    let attempt = GenerationAttempt::new(GenerationAttemptData {
        id: "att-json-1".into(),
        session_id: "sess-1".into(),
        request_id: "req-1".into(),
        parent_turn_id: None,
        kind: AttemptKind::Turn,
        status: AttemptStatus::Completed,
        linked_turn_id: Some("turn-1".into()),
        created_at: 1000,
        finished_at: Some(1005),
    })
    .check()
    .unwrap();

    let stage = |stage_index: u32, name: &str, output: &str| GenerationStage {
        attempt_id: "att-json-1".into(),
        stage_index,
        stage: name.into(),
        backend: "fake".into(),
        model: "fake-model".into(),
        input: None,
        output: output.into(),
        usage: Usage::ZERO,
        duration_ms: 10,
        request_attempts: 1,
        retry_wait_ms: 0,
        cli_version: None,
        instructions_bytes: None,
        session_reused: None,
        cache_strategy: None,
        prefix_cache_key: None,
        compacted: None,
        physical_input_tokens: None,
        context_window: None,
    };

    let stages = vec![
        stage(
            0,
            "writer_draft",
            r#"{"elapsed_minutes":5,"narrative":"香草：早安。"}"#,
        ),
        stage(
            1,
            "writer_revision_1",
            r#"{"elapsed_minutes":3,"narrative":"巧克力：修好了。"}"#,
        ),
        stage(
            2,
            "writer_draft",
            r#"{"elapsed_minutes":5,"narrative":"带多余字段","unexpected":true}"#,
        ),
        stage(3, "writer_draft", "not-json-output"),
        stage(
            4,
            "options_generation",
            r#"{"options":[{"input":"嘉祥：先看看烤箱。","note":"确认温度。"},{"input":"嘉祥：问问香草。","note":null},{"input":"[走向吧台]"}]}"#,
        ),
        stage(
            5,
            "options_repair_1",
            r#"{"options":[{"input":"嘉祥：再试一次。","note":null}]}"#,
        ),
        stage(
            6,
            "options_generation",
            r#"{"options":[{"input":"嘉祥：带多余字段。","note":null,"label":"旧字段"}]}"#,
        ),
    ];

    let mut out = Vec::new();
    crate::session::render::render_attempt(&mut out, &attempt, &stages, false).unwrap();
    let rendered = String::from_utf8(out).unwrap();

    assert!(
        rendered.contains("elapsed_minutes: 5\n香草：早安。\n"),
        "{rendered}"
    );
    assert!(
        rendered.contains("elapsed_minutes: 3\n巧克力：修好了。\n"),
        "{rendered}"
    );
    assert!(rendered.contains("\"unexpected\": true"), "{rendered}");
    assert!(rendered.contains("not-json-output"), "{rendered}");
    assert!(
        rendered.contains(
            "options:\n  1. 嘉祥：先看看烤箱。\n     注：确认温度。\n  2. 嘉祥：问问香草。\n  3. [走向吧台]\n"
        ),
        "{rendered}"
    );
    assert!(
        rendered.contains("options:\n  1. 嘉祥：再试一次。\n"),
        "{rendered}"
    );
    assert!(rendered.contains("\"label\": \"旧字段\""), "{rendered}");
}

#[test]
fn every_local_diagnostic_stage_variant_renders_chinese_header_in_debug_attempt() {
    use nekos::orchestrator::LocalDiagnosticKind;
    use strum::VariantArray;

    let attempt = nekos_contracts::persistence::GenerationAttempt::new(
        nekos_contracts::persistence::GenerationAttemptData {
            id: "att-local-diag".into(),
            session_id: "sess-local-diag".into(),
            request_id: "req-local-diag".into(),
            parent_turn_id: None,
            kind: nekos_contracts::persistence::AttemptKind::Turn,
            status: nekos_contracts::persistence::AttemptStatus::Completed,
            linked_turn_id: Some("turn-1".into()),
            created_at: 1_700_000_000,
            finished_at: Some(1_700_000_001),
        },
    )
    .check()
    .unwrap();

    for (idx, kind) in LocalDiagnosticKind::VARIANTS.iter().copied().enumerate() {
        let name = kind.sample_stage_name();
        assert_eq!(LocalDiagnosticKind::parse(name), Some(kind));
        let output = match kind {
            LocalDiagnosticKind::RecognitionPrewarmTimeoutRetry => {
                r#"{"stage":"planning_relationships"}"#
            }
            _ => "{}",
        };
        let stage = nekos_contracts::persistence::GenerationStage {
            attempt_id: "att-local-diag".into(),
            stage_index: u32::try_from(idx).unwrap(),
            stage: name.into(),
            backend: "local".into(),
            model: "workflow".into(),
            input: None,
            output: output.into(),
            usage: nekos_contracts::Usage::ZERO,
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
        };
        let mut out = Vec::new();
        crate::session::render::render_attempt(&mut out, &attempt, &[stage], false).unwrap();
        let rendered = String::from_utf8(out).unwrap();
        assert!(
            rendered.contains('\n') && rendered.contains('['),
            "missing Chinese diagnostic header for {kind:?} ({name}):\n{rendered}"
        );
        if kind == LocalDiagnosticKind::RecognitionPrewarmTimeoutRetry {
            assert!(
                rendered.contains("[预热识别超时补跑]")
                    && rendered.contains("planning_relationships"),
                "{rendered}"
            );
        }
    }

    let replay_stage = nekos_contracts::persistence::GenerationStage {
        attempt_id: "att-local-diag".into(),
        stage_index: 99,
        stage: "drama_turn_tone_prewarm_replay".into(),
        backend: "local".into(),
        model: "prewarm".into(),
        input: None,
        output: r#"{"tone":"routine_neutral"}"#.into(),
        usage: nekos_contracts::Usage::ZERO,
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
    };
    let mut out = Vec::new();
    crate::session::render::render_attempt(&mut out, &attempt, &[replay_stage], false).unwrap();
    let rendered = String::from_utf8(out).unwrap();
    assert!(rendered.contains("[旧版回合基调与互动对象]"), "{rendered}");
}

#[test]
fn debug_config_renders_branch_sampling_seed_and_runtime_drama_intervention_without_credentials() {
    use nekos::components::context::HistoryPolicy;
    use nekos::orchestrator::{
        DebugConfigInfo, DebugDramaInterventionConfig, DebugModelBinding, DebugOptionsConfig,
        DebugRepetitionConfig, DebugWritingConfig,
    };

    let config = DebugConfigInfo {
        content_id: "fixture".into(),
        backend_environments: vec!["offline：直连".into()],
        backend_cache_strategies: vec![],
        context_limits: vec![],
        database_path: PathBuf::from("game.db"),
        max_revision_rounds: 2,
        writer_binding: DebugModelBinding {
            backend: "b".into(),
            model: "m".into(),
        },
        writer_history: HistoryPolicy::full(),
        writer_config: DebugWritingConfig {
            has_turn_reminder: false,
        },
        revision_writer_binding: DebugModelBinding {
            backend: "b".into(),
            model: "m".into(),
        },
        revision_writer_history: HistoryPolicy::full(),
        revision_writer_config: DebugWritingConfig {
            has_turn_reminder: true,
        },
        verification_binding: DebugModelBinding {
            backend: "b".into(),
            model: "m".into(),
        },
        verification_history: HistoryPolicy::full(),
        verification_prefix_scope: "review_full".into(),
        revision_continuity_binding: DebugModelBinding {
            backend: "b".into(),
            model: "m".into(),
        },
        revision_continuity_history: HistoryPolicy::full(),
        revision_continuity_prefix_scope: "review_full".into(),
        audit_bindings: vec![],
        repetition: DebugRepetitionConfig {
            enabled: false,
            history: HistoryPolicy::full(),
            recent_window: 4,
            focus_window: 2,
            replay_window: 4,
        },
        repetition_binding: None,
        expression_tasks: vec![],
        planner_enabled: true,
        writer_policy: None,
        background_context: None,
        planning_windows: None,
        planning_tasks: vec![],
        drama_enabled: true,
        drama_intervention: Some(DebugDramaInterventionConfig {
            proactive_candidates: 3,
            evidence_candidates: 4,
            cooldown_turns: 0,
            max_direction_actors: 3,
            sampling_seed: None,
            appearance_window: 10,
            appearance_penalty: 2,
        }),
        counterpart_selection: None,
        facet_comedy: None,
        reactive_comedy: None,
        comedy_escalation: None,
        setups: None,
        payoff: None,
        turn_assessment_history: None,
        environment: None,
        wish: None,
        adv: None,
        options: DebugOptionsConfig {
            enabled: false,
            option_count: 3,
            history: HistoryPolicy::full(),
            protocol_repair_attempts: 0,
            binding: None,
        },
    };
    let mut out = Vec::new();
    crate::session::render::render_config(&mut out, &config).unwrap();
    let rendered = String::from_utf8(out).unwrap();
    assert!(
        rendered.contains(
            "Drama 干预参数: cooldown_turns=0, max_direction_actors=3, sampling_seed=branch, diversity.appearance_window=10, diversity.appearance_penalty=2"
        ),
        "{rendered}"
    );
    assert!(
        rendered.contains("正文初稿模型: b:m (history=full, turn_reminder=false)"),
        "{rendered}"
    );
    assert!(
        rendered.contains("正文返修模型: b:m (history=full, turn_reminder=true)"),
        "{rendered}"
    );
    for secret_marker in ["API_KEY", "Bearer ", "sk-", "SECRET"] {
        assert!(!rendered.contains(secret_marker), "{rendered}");
    }
}

#[tokio::test]
async fn orchestrator_debug_config_populates_writing_expression_and_drama_intervention_fields() {
    use nekos::components::planning::PlanningTask;
    use std::collections::BTreeMap;
    use strum::VariantArray;

    let directory = tempfile::tempdir().unwrap();
    let storage = nekos_storage::Storage::open(&directory.path().join("game.db"))
        .await
        .unwrap();
    let root = Path::new(CONFIG_FIXTURES);
    let prompts = repl_component_config();
    let planner = nekos::components::planning::config::file::PlanningConfigFile::load(
        &root.join("planning.toml"),
    )
    .unwrap()
    .resolve_checked(root)
    .unwrap()
    .expect("fixture enables planner");
    let drama = planner.drama().expect("fixture enables drama_designer");
    let iv = drama.intervention();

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
    let checked_review = review.check().unwrap();
    let mut options = prompts.options.clone().into_unchecked();
    options.enabled = false;
    let checked_options = options.check().unwrap();

    let clients = nekos::orchestrator::Clients {
        catalog: crate::catalog_fixture::catalog(),
        adv: None,
        draft: OfflineClient,
        revision: OfflineClient,
        audits: checked_review
            .audits
            .iter()
            .map(|a| (a.id.clone(), OfflineClient))
            .collect(),
        verification: OfflineClient,
        revision_continuity: OfflineClient,
        repetition: None,
        options: None,
        expression_tasks: BTreeMap::new(),
        planning: PlanningTask::VARIANTS
            .iter()
            .copied()
            .filter(|&task| planner.enabled(task))
            .map(|task| (task, OfflineClient))
            .collect(),
    };

    let expected_writer_reminder = prompts.writer.turn_reminder.is_some();
    let expected_revision_reminder = prompts.revision_writer.turn_reminder.is_some();
    let expected_cooldown = iv.cooldown_turns;
    let expected_max_actors = iv.max_direction_actors;
    let expected_seed = iv.sampling_seed.clone();
    let expected_window = iv.diversity.appearance_window;
    let expected_penalty = iv.diversity.appearance_penalty;
    let expected_expr_contexts: Vec<_> = checked_review
        .expression_tasks
        .iter()
        .map(|t| {
            (
                t.id.clone(),
                t.context.scene,
                t.context.recent_turns,
                t.context.include_target_narrative,
                t.context.world,
            )
        })
        .collect();

    let runtime = nekos::orchestrator::Orchestrator::new(
        storage,
        clients,
        prompts.workflow.clone(),
        Some(planner),
        prompts.writer.clone(),
        prompts.revision_writer.clone(),
        checked_review,
        checked_options,
    )
    .unwrap();

    let dbg = runtime.debug_config();
    assert_eq!(
        dbg.writer_config.has_turn_reminder,
        expected_writer_reminder
    );
    assert_eq!(
        dbg.revision_writer_config.has_turn_reminder,
        expected_revision_reminder
    );

    let dbg_iv = dbg
        .drama_intervention
        .as_ref()
        .expect("drama_intervention populated when drama_designer enabled");
    assert_eq!(dbg_iv.cooldown_turns, expected_cooldown);
    assert_eq!(dbg_iv.max_direction_actors, expected_max_actors);
    assert_eq!(dbg_iv.sampling_seed, expected_seed);
    assert_eq!(dbg_iv.appearance_window, expected_window);
    assert_eq!(dbg_iv.appearance_penalty, expected_penalty);

    assert_eq!(dbg.expression_tasks.len(), expected_expr_contexts.len());
    for (actual, (id, scene, recent_turns, include_target_narrative, world)) in
        dbg.expression_tasks.iter().zip(expected_expr_contexts)
    {
        assert_eq!(actual.id, id);
        assert_eq!(actual.scene, scene);
        assert_eq!(actual.recent_turns, recent_turns);
        assert_eq!(actual.include_target_narrative, include_target_narrative);
        assert_eq!(actual.world, world);
    }

    let mut out = Vec::new();
    crate::session::render::render_config(&mut out, &dbg).unwrap();
    let rendered = String::from_utf8(out).unwrap();
    assert!(
        rendered.contains(&format!(
            "Drama 干预参数: cooldown_turns={expected_cooldown}, max_direction_actors={expected_max_actors}, sampling_seed={}, diversity.appearance_window={expected_window}, diversity.appearance_penalty={expected_penalty}",
            expected_seed.as_deref().unwrap_or("branch")
        )),
        "{rendered}"
    );
    for secret_marker in [
        "API_KEY",
        "Bearer ",
        "sk-",
        "SECRET",
        "prompts/writing/turn-reminder.md",
    ] {
        assert!(!rendered.contains(secret_marker), "{rendered}");
    }
}

#[test]
fn local_diagnostic_stages_render_chinese_summaries_and_fall_back_on_malformed_json() {
    use nekos::components::expression_tasks::policy::{Decision, Gate};
    use nekos::components::planning::RejectionRecord;
    use nekos::components::planning::drama::events::{ComedyBeatMode, ComedyOpening};
    use nekos::components::planning::proposals::{
        Proposal, ProposalContent, ProposalRejection, RejectionScope,
    };
    use nekos::components::planning::relationship::{GroupTrace, Trace as RelationshipTrace};
    use nekos_contracts::persistence::{
        AttemptKind, AttemptStatus, GenerationAttempt, GenerationAttemptData, GenerationStage,
    };

    let attempt = GenerationAttempt::new(GenerationAttemptData {
        id: "att-local-summaries".into(),
        session_id: "sess-local-summaries".into(),
        request_id: "req-local-summaries".into(),
        parent_turn_id: None,
        kind: AttemptKind::Turn,
        status: AttemptStatus::Completed,
        linked_turn_id: Some("turn-7".into()),
        created_at: 1_700_000_000,
        finished_at: Some(1_700_000_002),
    })
    .check()
    .unwrap();

    let make_stage = |idx: u32, name: &str, output: String| GenerationStage {
        attempt_id: "att-local-summaries".into(),
        stage_index: idx,
        stage: name.into(),
        backend: "local".into(),
        model: "workflow".into(),
        input: None,
        output,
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
    };

    let render_single = |name: &str, output: String| {
        let mut out = Vec::new();
        crate::session::render::render_attempt(&mut out, &attempt, &[make_stage(0, name, output)], false)
            .unwrap();
        String::from_utf8(out).unwrap()
    };

    // 1. DramaDraw: realistic DramaState wrapper (as emitted by planner.draw_diagnostic)
    let mut drama_state = nekos::components::planning::drama::DramaState::default();
    drama_state.pressure = 1.5;
    drama_state.last_trace = Some(serde_json::json!({
        "turn": 7,
        "skip": "reactive_comedy_priority",
        "pressure_before": 1.5,
        "increment": 1.0,
        "pressure_after": 2.5,
        "cooldown_before": 0,
        "cooldown_after": 0,
        "probability": 0.25,
        "roll": 0.12,
        "casting": {
            "cast_size_roll": 1,
            "draws": [{
                "actors": ["巧克力", "香草"],
                "actor_weights": [1000, 500],
                "actor_roll": 120,
                "actor": "巧克力",
                "facets": ["chocola_1"],
                "facet_weights": [1000],
                "facet_roll": 42
            }]
        },
        "reactive_comedy": {
            "turn_tone": { "tone_category": "riffable", "interaction_targets": [] },
            "probability": 0.6,
            "roll": 0.2,
            "triggered": true
        },
        "environment": {
            "gate": { "trigger_kind": "mid_scene" },
            "pressure_before": 2.0,
            "cooldown_before": 0,
            "increment": 1.0,
            "probability": 0.25,
            "roll": 0.1,
            "triggered": true,
            "departure_tier": "everyday",
            "pressure_after": 0.0
        },
        "wish": {
            "gate": {
                "evaluations": [{"id": "wish_7_1", "verdict": "act_now"}]
            },
            "pressure_before": 1.0,
            "cooldown_before": 0,
            "increment": 1.0,
            "probability": 0.125,
            "roll": 0.05,
            "triggered": true,
            "selected_wish_id": "wish_7_1",
            "surface_mode": "act_now",
            "pressure_after": 0.0,
            "cooldown_after": 2
        },
        "facet_comedy": {
            "enabled": true,
            "probability": 0.25,
            "requested": true,
            "facets": [{"actor": "巧克力", "facet_id": "chocola_1", "eligible": true, "roll": 0.1, "requested": true}]
        },
        "characterizations": [{
            "actor": "巧克力",
            "facet_id": "chocola_1",
            "counterpart": "香草",
            "candidates": ["chocola_vanilla:tease"],
            "weights": [10],
            "roll": 2,
            "chosen": "chocola_vanilla:tease"
        }],
        "counterpart_selection": {
            "mode": "core_partner_bias",
            "partner_pairs": [["巧克力", "香草"]],
            "include_player": true,
            "core_share": 0.25
        },
        "counterpart_weights": [{
            "actor": "巧克力",
            "targets": ["香草", null],
            "weight_sources": ["configured_partner", "solo"],
            "bias_applied": true,
            "base_weights": [500, 500],
            "busy_multipliers": [1000, 1000],
            "weights": [500, 500]
        }]
    }));
    let drama_rendered = render_single(
        "drama_draw",
        serde_json::to_string(&Some(&drama_state)).unwrap(),
    );
    for expected in [
        "[本地戏剧抽签诊断]",
        "轮次：第 7 轮",
        "结果：跳过常规抽选（反应式吐槽优先）",
        "压力（之前）：1.5",
        "压力增量：1.0",
        "触发概率：0.25",
        "触发骰点：0.12",
        "人物与侧面抽选：",
        "反应式吐槽抽选：",
        "语境分类：可吐槽接梗",
        "外生环境抽选：",
        "触发时机：中途推进",
        "偏离度档位：日常分化",
        "人物愿望：",
        "判定结论：立即实行",
        "选中愿望 ID：wish_7_1",
        "侧面喜剧抽签：",
        "具体表现抽选：",
        "chocola_vanilla:tease",
        "对象采样策略：",
        "对象抽签权重：",
    ] {
        assert!(
            drama_rendered.contains(expected),
            "missing {expected} in drama_draw:\n{drama_rendered}"
        );
    }
    assert!(
        !drama_rendered.contains("\"appearances_through\""),
        "drama_draw should render Chinese summary instead of dumping DramaState JSON:\n{drama_rendered}"
    );
    let drama_disabled = render_single("drama_draw", "null".into());
    assert!(drama_disabled.contains("Drama 未启用"), "{drama_disabled}");
    let drama_no_trace = render_single(
        "drama_draw",
        serde_json::to_string(&nekos::components::planning::drama::DramaState::default()).unwrap(),
    );
    assert!(
        drama_no_trace.contains("暂无本轮抽签轨迹"),
        "{drama_no_trace}"
    );
    let drama_fallback = render_single("drama_draw", r#"{"unexpected_field":123}"#.into());
    assert!(
        drama_fallback.contains("\"unexpected_field\": 123"),
        "{drama_fallback}"
    );

    // 2. RelationshipDraw: chosen, missed trigger, empty opportunities, malformed fallback
    let rel_chosen = RelationshipTrace {
        turn: 7,
        groups: vec![GroupTrace {
            group_id: "chocola_vanilla".into(),
            candidate_ids: vec!["vanilla_chocola:quiet_help".into()],
            missed_before: 2,
            missed_after: 3,
            probability: 0.45,
        }],
        selected_group: Some("chocola_vanilla".into()),
        group_roll: Some(0),
        trigger_roll: Some(0.1234),
        candidate_roll: Some(1),
        chosen_candidate: Some("vanilla_chocola:quiet_help".into()),
    };
    let rel_chosen_out = render_single(
        "relationship_draw",
        serde_json::to_string(&rel_chosen).unwrap(),
    );
    for expected in [
        "[本地关系机会抽签诊断]",
        "轮次: 第 7 轮",
        "结果: 已选中候选",
        "选中分组: chocola_vanilla（分组骰点=0）",
        "触发抽签: 骰点=0.1234 < 概率=0.4500",
        "选中候选: vanilla_chocola:quiet_help（候选骰点=1）",
        "可用机会分组（1）:",
        "chocola_vanilla：错失 2 -> 3 · 概率 0.4500 · 候选 [vanilla_chocola:quiet_help]",
    ] {
        assert!(
            rel_chosen_out.contains(expected),
            "missing {expected}:\n{rel_chosen_out}"
        );
    }
    assert!(
        !rel_chosen_out.contains("\"chosen_candidate\""),
        "{rel_chosen_out}"
    );

    let rel_missed = RelationshipTrace {
        turn: 8,
        groups: vec![GroupTrace {
            group_id: "azuki_coconut".into(),
            candidate_ids: vec!["azuki_coconut:bicker".into()],
            missed_before: 0,
            missed_after: 1,
            probability: 0.2,
        }],
        selected_group: Some("azuki_coconut".into()),
        group_roll: Some(0),
        trigger_roll: Some(0.85),
        candidate_roll: None,
        chosen_candidate: None,
    };
    let rel_missed_out = render_single(
        "relationship_draw",
        serde_json::to_string(&rel_missed).unwrap(),
    );
    assert!(
        rel_missed_out.contains("结果: 概率未触发")
            && rel_missed_out.contains("抽中分组: azuki_coconut")
            && rel_missed_out.contains("触发抽签: 骰点=0.8500 >= 概率=0.2000"),
        "{rel_missed_out}"
    );

    let rel_empty = RelationshipTrace {
        turn: 9,
        groups: vec![],
        selected_group: None,
        group_roll: None,
        trigger_roll: None,
        candidate_roll: None,
        chosen_candidate: None,
    };
    let rel_empty_out = render_single(
        "relationship_draw",
        serde_json::to_string(&rel_empty).unwrap(),
    );
    assert!(
        rel_empty_out.contains("结果: 跳过（本轮无可用关系机会）"),
        "{rel_empty_out}"
    );
    let rel_fallback = render_single("relationship_draw", r#"{"bad":true}"#.into());
    assert!(rel_fallback.contains("\"bad\": true"), "{rel_fallback}");

    // 3. ProposalRejections: CurrentProposal + FuturePlan + empty + malformed fallback
    let rejections = vec![
        RejectionRecord {
            turn: 7,
            sources: vec!["continuity".into(), "verification".into()],
            rejection: ProposalRejection {
                proposal_ref: "opening:d1:turn-7".into(),
                scope: RejectionScope::CurrentProposal,
                faulty_premise: "香草当前不在店面前台".into(),
                basis: "第 6 轮已确认香草去后厨拿面粉".into(),
            },
            original: Proposal {
                reference: "opening:d1:turn-7".into(),
                content: ProposalContent::Opening {
                    direction_id: "d1".into(),
                    opening: ComedyOpening {
                        mode: ComedyBeatMode::Closing,
                        buildup: "铺垫".into(),
                        punch: "爆点".into(),
                        aftershock: None,
                        actors: vec!["香草".into()],
                        selection_actors: vec!["香草".into()],
                        unresolved: None,
                        gag_premise: None,
                    },
                },
            },
        },
        RejectionRecord {
            turn: 7,
            sources: vec!["continuity".into()],
            rejection: ProposalRejection {
                proposal_ref: "payoff:h2:turn-7".into(),
                scope: RejectionScope::FuturePlan {
                    impact: "不能再假设今天有外送订单".into(),
                },
                faulty_premise: "今天门店暂停了外送服务".into(),
                basis: "场景前情明确说明今日仅堂食".into(),
            },
            original: Proposal {
                reference: "payoff:h2:turn-7".into(),
                content: ProposalContent::Payoff {
                    hook_id: "h2".into(),
                    source: nekos::components::planning::proposals::PayoffSource::Archived {
                        cue: "查看柜台后的外送单".into(),
                        actors: vec!["香草".into()],
                        selection_actors: vec!["香草".into()],
                    },
                },
            },
        },
    ];
    let proposal_out = render_single(
        "proposal_rejections",
        serde_json::to_string(&rejections).unwrap(),
    );
    for expected in [
        "[提案否决与反馈记录]",
        "共否决 2 条提案:",
        "1. 提案引用: opening:d1:turn-7（第 7 轮 · 类型=喜剧开场 · 归属=d1）",
        "范围: 仅当前提案",
        "来源: continuity、verification",
        "错误前提: 香草当前不在店面前台",
        "依据: 第 6 轮已确认香草去后厨拿面粉",
        "2. 提案引用: payoff:h2:turn-7（第 7 轮 · 类型=伏笔回收 · 归属=h2）",
        "范围: 影响后续规划",
        "未来影响: 不能再假设今天有外送订单",
    ] {
        assert!(
            proposal_out.contains(expected),
            "missing {expected}:\n{proposal_out}"
        );
    }
    assert!(
        !proposal_out.contains("\"faulty_premise\""),
        "{proposal_out}"
    );
    let proposal_empty = render_single("proposal_rejections", "[]".into());
    assert!(
        proposal_empty.contains("本轮无被否决提案"),
        "{proposal_empty}"
    );
    let proposal_fallback = render_single("proposal_rejections", r#"{"oops":1}"#.into());
    assert!(
        proposal_fallback.contains("\"oops\": 1"),
        "{proposal_fallback}"
    );

    // 4. DramaWishSeed: named partner, solo partner, malformed fallback
    let wish_seed_json = serde_json::json!({
        "seed": "wish-seed-abc",
        "owners": ["桂", "巧克力"],
        "owner_weights": [1100, 900],
        "owner_roll": 420,
        "owner": "桂",
        "facets": ["cinnamon_1", "cinnamon_2"],
        "facet_weights": [1000, 500],
        "facet_roll": 120,
        "facet_id": "cinnamon_1",
        "partners": ["巧克力", null],
        "partner_weights": [600, 400],
        "partner_roll": 80,
        "preferred_partner": "巧克力"
    })
    .to_string();
    let wish_out = render_single("drama_wish_seed", wish_seed_json);
    for expected in [
        "[人物愿望三元组抽签]",
        "抽签结果：归属角色=桂 · 切面=cinnamon_1 · 偏置对象=巧克力",
        "抽签种子：wish-seed-abc",
        "归属角色候选池：桂(1100)、巧克力(900)（骰点=420 -> 桂）",
        "切面候选池：cinnamon_1(1000)、cinnamon_2(500)（骰点=120 -> cinnamon_1）",
        "偏置对象候选池：巧克力(600)、独自(400)（骰点=80 -> 巧克力）",
    ] {
        assert!(
            wish_out.contains(expected),
            "missing {expected}:\n{wish_out}"
        );
    }
    assert!(!wish_out.contains("\"owner_weights\""), "{wish_out}");

    let wish_solo_json = serde_json::json!({
        "seed": "wish-seed-solo",
        "owners": ["枫"],
        "owner_weights": [1000],
        "owner_roll": 10,
        "owner": "枫",
        "facets": ["maple_1"],
        "facet_weights": [1000],
        "facet_roll": 5,
        "facet_id": "maple_1",
        "partners": [null],
        "partner_weights": [1000],
        "partner_roll": 1,
        "preferred_partner": null
    })
    .to_string();
    let wish_solo_out = render_single("drama_wish_seed", wish_solo_json);
    assert!(
        wish_solo_out.contains("偏置对象=独自")
            && wish_solo_out.contains("独自(1000)（骰点=1 -> 独自）"),
        "{wish_solo_out}"
    );
    let wish_fallback = render_single("drama_wish_seed", r#"{"seed":"incomplete"}"#.into());
    assert!(
        wish_fallback.contains("\"seed\": \"incomplete\""),
        "{wish_fallback}"
    );

    // 5. ExpressionTaskDecision: revision triggered, pass clean, malformed fallback
    let expr_revise = Decision {
        task_id: "nekopara_style".into(),
        gates: vec![
            Gate {
                rule_id: "verbal_tic".into(),
                actor: "巧克力".into(),
                probability: 0.75,
                roll: 0.2134,
                disallowed: true,
                requires_revision: true,
                evidence: "巧克力：喵呜，交给我吧！".into(),
            },
            Gate {
                rule_id: "verbal_tic".into(),
                actor: "香草".into(),
                probability: 0.5,
                roll: 0.1111,
                disallowed: true,
                requires_revision: false,
                evidence: String::new(),
            },
            Gate {
                rule_id: "tease_ratio".into(),
                actor: "红豆".into(),
                probability: 0.25,
                roll: 0.9123,
                disallowed: false,
                requires_revision: false,
                evidence: String::new(),
            },
        ],
        repair: "\n[nekopara_style / verbal_tic] 巧克力\n原句：巧克力：喵呜，交给我吧！\n请去掉多余口癖。\n".into(),
        preservation: "\n[nekopara_style / verbal_tic] 香草（本轮保持克制）：避免重复口癖\n".into(),
    };
    let expr_out = render_single(
        "expression_task:nekopara_style:decision",
        serde_json::to_string(&expr_revise).unwrap(),
    );
    for expected in [
        "[表达任务决策诊断]",
        "任务 ID: nekopara_style",
        "触发返修: 是（门控 3 条，禁令命中 2 条，需返修 1 条）",
        "verbal_tic / 巧克力：正文命中 · 禁令概率=0.750 · 骰点=0.2134 · 触发禁令 · 需返修",
        "证据: 巧克力：喵呜，交给我吧！",
        "verbal_tic / 香草：正文未命中 · 禁令概率=0.500 · 骰点=0.1111 · 触发禁令 · 放行",
        "tease_ratio / 红豆：正文未命中 · 禁令概率=0.250 · 骰点=0.9123 · 允许 · 放行",
        "返修护栏摘要:",
        "[返修要求]",
        "请去掉多余口癖。",
        "[保留禁令护栏]",
        "避免重复口癖",
    ] {
        assert!(
            expr_out.contains(expected),
            "missing {expected}:\n{expr_out}"
        );
    }
    assert!(!expr_out.contains("\"requires_revision\""), "{expr_out}");

    let expr_pass = Decision {
        task_id: "nekopara_style".into(),
        gates: vec![],
        repair: String::new(),
        preservation: String::new(),
    };
    let expr_pass_out = render_single(
        "expression_task:nekopara_style:decision",
        serde_json::to_string(&expr_pass).unwrap(),
    );
    assert!(
        expr_pass_out.contains("触发返修: 否") && expr_pass_out.contains("返修护栏摘要: 无"),
        "{expr_pass_out}"
    );

    let expr_fallback = render_single(
        "expression_task:nekopara_style:decision",
        r#"{"task_id":"broken"}"#.into(),
    );
    assert!(
        expr_fallback.contains("\"task_id\": \"broken\""),
        "{expr_fallback}"
    );

    // 6. AdvDecision + adv_expression_validation: normal, historical summaries, and fallback
    let adv_ok = render_single(
        "adv_decision",
        serde_json::json!({
            "summary": "共 2 页，起图 living-morning，换景 1 次，第 2 页 → shop-day。立绘入镜 1/2 页，近景 0 页，微动作 0 次，短语触发表情 1 次",
            "track": {"status": "selected"}
        })
        .to_string(),
    );
    assert!(
        adv_ok.contains("[ADV 演出]") && adv_ok.contains("短语触发表情 1 次"),
        "{adv_ok}"
    );
    assert!(!adv_ok.contains("\"track\""), "{adv_ok}");

    let discarded = render_single(
        "adv_discarded",
        serde_json::json!({
            "round": 1,
            "pending": 0,
            "summary": "第 1 版返修稿未通过，已放弃该版演出。"
        })
        .to_string(),
    );
    assert!(
        discarded.contains("[ADV 演出]")
            && discarded.contains("第 1 版返修稿未通过，已放弃该版演出。"),
        "{discarded}"
    );
    assert!(!discarded.contains("\"pending\""), "{discarded}");

    let discarded_pending = render_single(
        "adv_discarded",
        serde_json::json!({
            "round": 1,
            "pending": 1,
            "summary": "第 1 版返修稿未通过，已放弃该版演出，停止等待 1 个在途请求。"
        })
        .to_string(),
    );
    assert!(
        discarded_pending.contains("[ADV 演出]")
            && discarded_pending
                .contains("第 1 版返修稿未通过，已放弃该版演出，停止等待 1 个在途请求。"),
        "{discarded_pending}"
    );
    assert!(
        !discarded_pending.contains("\"pending\""),
        "{discarded_pending}"
    );

    let adv_degraded = render_single(
        "adv_decision",
        serde_json::json!({
            "summary": "共 1 页，起图 living-morning，换景 0 次。立绘入镜 1/1 页，近景 0 页，微动作 0 次，短语触发表情 0 次\n本轮表情指令未采用，保留分镜。第 1 页表情短语不存在或不唯一",
            "track": {"status": "selected"}
        })
        .to_string(),
    );
    assert!(
        adv_degraded.contains("[ADV 演出]")
            && adv_degraded.contains("本轮表情指令未采用，保留分镜。")
            && adv_degraded.contains("第 1 页表情短语不存在或不唯一"),
        "{adv_degraded}"
    );
    let adv_fallback = render_single("adv_decision", r#"{"unexpected":true}"#.into());
    assert!(
        adv_fallback.contains("[ADV 演出]") && adv_fallback.contains("\"unexpected\": true"),
        "{adv_fallback}"
    );

    let expr_validation = render_single(
        "adv_expression_validation",
        "第 1 页表情演员不在镜内".into(),
    );
    assert!(
        expr_validation.contains("adv_expression_validation")
            && expr_validation.contains("第 1 页表情演员不在镜内"),
        "{expr_validation}"
    );
}

#[tokio::test]
async fn debug_adv_and_attempt_render_expression_summaries_and_correction() {
    use nekos::components::adv::{Repair, Settings};
    use std::num::NonZeroUsize;
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };

    #[derive(Clone)]
    struct AdvExprClient(Arc<AtomicUsize>);
    impl nekos_inference::types::StructuredClient for AdvExprClient {
        fn model_name(&self) -> &'static str {
            "offline"
        }
        fn backend_name(&self) -> &'static str {
            "offline"
        }
        fn complete(
            &self,
            request: nekos_inference::types::StructuredRequest,
        ) -> nekos_inference::types::CacheFuture<
            '_,
            nekos_inference::types::ModelOutput<serde_json::Value>,
        > {
            Box::pin(async move {
                let props = &request.schema["properties"];
                let value = if request.name == "adv_direction" {
                    let call = self.0.fetch_add(1, Ordering::SeqCst);
                    if call == 0 {
                        serde_json::json!({
                            "actions":[],
                            "moves":[{"p": 1, "op": "enter_toward", "who": "香草", "to": "玩家", "side": "auto", "evidence": "欢迎回来"}],
                            "shots": [{"p": 1, "cast": ["香草", "巧克力"]}],
                            "expressions": [
                                {"p": 1, "who": "香草", "target": "smile", "eye": null, "phrase": null},
                                {"p": 1, "who": "巧克力", "target": "smile", "eye": null, "phrase": "欢迎回来"},
                                {"p": 1, "who": "巧克力", "target": "surprise", "eye": null, "phrase": "给巧克力的"}
                            ]
                        })
                    } else if call == 1 {
                        serde_json::json!({
                            "actions":[],
                            "moves":[{"p": 1, "op": "bow", "who": "香草", "to": "玩家", "side": "auto", "evidence": "点头"}],
                            "shots": [{"p": 1, "cast": ["香草"]}],
                            "expressions": [
                                {"p": 1, "who": "香草", "target": "sad", "eye": null, "phrase": "不存在的短语"}
                            ]
                        })
                    } else {
                        let data: serde_json::Value =
                            serde_json::from_str(&request.input.text()).unwrap();
                        let repair = &data["protocol_correction"];
                        assert_eq!(repair["scope"], "expressions");
                        assert_eq!(repair["locked_shots"][0]["cast"][0], "香草");
                        assert_eq!(
                            repair["locked_moves"],
                            serde_json::json!([{"p": 1, "op": "bow", "who": "香草", "to": "玩家", "side": "auto", "evidence": "点头"}])
                        );
                        assert_eq!(repair["instruction"], "fixture repair direction");
                        serde_json::json!({
                            "actions":[], "moves":[], "shots": [],
                            "expressions": [
                                {"p": 1, "who": "香草", "target": "sad", "eye": null, "phrase": "给巧克力的"}
                            ]
                        })
                    }
                } else if props.get("changes").is_some() {
                    let data: serde_json::Value =
                        serde_json::from_str(&request.input.text()).unwrap();
                    serde_json::json!({"changes": [
                        {"page": 1, "background": data["start"], "narrative": "skip"}
                    ]})
                } else if props.get("narrative").is_some() {
                    serde_json::json!({
                        "narrative": "香草：*点头*欢迎回来，这盒饼干是给巧克力的。"
                    })
                } else if props.get("elapsed_minutes").is_some() {
                    serde_json::json!({"review": "通过", "requires_revision": false, "elapsed_minutes": 1})
                } else {
                    serde_json::json!({"review": "通过", "requires_revision": false})
                };
                Ok(nekos_inference::types::ModelOutput {
                    value,
                    usage: Usage::ZERO,
                    metrics: nekos_inference::types::ModelMetrics::default(),
                    input: None,
                    context: (),
                })
            })
        }
    }

    let dir = tempfile::tempdir().unwrap();
    let catalog = crate::catalog_fixture::catalog();
    let client = AdvExprClient(Arc::new(AtomicUsize::new(0)));
    let binding = Settings::new(
        "fixture adv".into(),
        Repair::new(NonZeroUsize::MIN, "fixture repair selection".into())
            .check()
            .unwrap(),
    )
    .bind(Box::new(client.clone()) as Box<dyn nekos_inference::types::StructuredClient>)
    .unwrap()
    .with_direction(
        std::num::NonZeroUsize::new(2).unwrap(),
        Box::new(client.clone()),
        "fixture direction".into(),
        Repair::new(NonZeroUsize::MIN, "fixture repair direction".into())
            .check()
            .unwrap(),
        adv_portraits::install(&dir.path().join("cast"), &catalog),
    )
    .unwrap();
    let runtime =
        fixture_runtime(&dir.path().join("db"), None, client, catalog, Some(binding)).await;
    let scenes = dir.path().join("scenes");
    std::fs::create_dir(&scenes).unwrap();
    std::fs::write(
        scenes.join("opening.toml"),
        "version = 2\nid = \"la-soleil-friday\"\ntitle = \"演出调试回归\"\ninitial_time = \"2026-09-04T08:00:00+09:00\"\ncontext = \"[清晨的客厅。]\"\n",
    )
    .unwrap();
    let mut executor = crate::session::execute::Executor::new(&runtime, "嘉祥", scenes)
        .await
        .unwrap();

    let render_cmd = |exec: &crate::session::result::Execution| -> String {
        let mut out = Vec::new();
        let mut err = Vec::new();
        crate::session::render::render(exec, &mut out, &mut err).unwrap();
        assert!(
            exec.failure.is_none(),
            "unexpected failure: {}",
            String::from_utf8_lossy(&err)
        );
        String::from_utf8(out).unwrap()
    };

    render_cmd(
        &executor
            .execute(Command::parse(":session new la-soleil-friday").unwrap())
            .await,
    );
    let empty_adv = render_cmd(
        &executor
            .execute(Command::parse(":debug adv").unwrap())
            .await,
    );
    assert!(
        empty_adv.contains("[ADV 演出] 当前提交没有演出记录"),
        "{empty_adv}"
    );

    // Turn 1: valid camera + phrase-triggered expression
    render_cmd(&executor.execute(Command::parse(":continue").unwrap()).await);
    let adv_turn1 = render_cmd(
        &executor
            .execute(Command::parse(":debug adv").unwrap())
            .await,
    );
    assert!(
        adv_turn1.contains("[ADV 演出]")
            && adv_turn1.contains("跳时慢淡黑")
            && adv_turn1.contains(
                "立绘入镜 1/1 页，近景 0 页，走位与身体动作 1 次，微动作 0 次，短语触发表情 2 次"
            ),
        "{adv_turn1}"
    );
    let adv_turn1_json = render_cmd(
        &executor
            .execute(Command::parse(":debug adv json").unwrap())
            .await,
    );
    let parsed: serde_json::Value = serde_json::from_str(&adv_turn1_json).unwrap();
    assert_eq!(parsed["track"]["transitions"], serde_json::json!(["skip"]));
    assert_eq!(
        parsed["track"]["direction"]["frames"][0]["actors"][1]["expression"],
        serde_json::json!({"initial": "neutral", "initial_eye": null, "after": [
            {"phrase": "欢迎回来", "target": "smile", "eye": null},
            {"phrase": "给巧克力的", "target": "surprise", "eye": null}
        ]})
    );
    let attempt_turn1 = render_cmd(
        &executor
            .execute(Command::parse(":debug attempt").unwrap())
            .await,
    );
    assert!(
        attempt_turn1.contains("[ADV 演出]")
            && attempt_turn1.contains("跳时慢淡黑")
            && attempt_turn1.contains("短语触发表情 2 次"),
        "{attempt_turn1}"
    );
    assert!(
        !attempt_turn1.contains("adv_expression_validation"),
        "{attempt_turn1}"
    );

    // Turn 2 keeps the validated camera while correcting the expression cue.
    render_cmd(&executor.execute(Command::parse(":continue").unwrap()).await);
    let adv_turn2 = render_cmd(
        &executor
            .execute(Command::parse(":debug adv").unwrap())
            .await,
    );
    assert!(
        adv_turn2.contains("[ADV 演出]")
            && adv_turn2.contains(
                "立绘入镜 1/1 页，近景 0 页，走位与身体动作 1 次，微动作 0 次，短语触发表情 1 次"
            ),
        "{adv_turn2}"
    );
    let attempt_turn2 = render_cmd(
        &executor
            .execute(Command::parse(":debug attempt").unwrap())
            .await,
    );
    assert!(
        attempt_turn2.contains("local:adv_expression_validation")
            && attempt_turn2.contains("第 1 页表情短语不存在或不唯一（香草，第 1 项）")
            && attempt_turn2.contains("[ADV 演出]")
            && attempt_turn2.contains("短语触发表情 1 次"),
        "{attempt_turn2}"
    );
}

#[derive(Clone, Copy)]
struct WebModel;
impl nekos_inference::types::StructuredClient for WebModel {
    fn model_name(&self) -> &'static str {
        "offline"
    }
    fn backend_name(&self) -> &'static str {
        "offline"
    }
    fn complete(
        &self,
        request: nekos_inference::types::StructuredRequest,
    ) -> nekos_inference::types::CacheFuture<
        '_,
        nekos_inference::types::ModelOutput<serde_json::Value>,
    > {
        Box::pin(async move {
            let props = &request.schema["properties"];
            let value = if request.name == "adv_direction" {
                let data: serde_json::Value = serde_json::from_str(&request.input.text()).unwrap();
                let p = data["pages"].as_array().unwrap().len();
                serde_json::json!({
                    "actions":[{"p":p,"op":"lift","who":"巧克力"}],
                    "moves":[], "shots":[{"p":p,"cast":["香草","巧克力"]}],
                    "expressions":[
                        {"p":p,"who":"香草","target":"closed_smile","eye":null,"phrase":null},
                        {"p":p,"who":"巧克力","target":"smile","eye":null,"phrase":"欢迎回来"},
                        {"p":p,"who":"巧克力","target":"surprise","eye":"circle_eyes","phrase":"给巧克力的"}
                    ]
                })
            } else if props.get("changes").is_some() {
                let data: serde_json::Value = serde_json::from_str(&request.input.text()).unwrap();
                if data["start"] == "living-morning" {
                    serde_json::json!({"changes":[{"page":2,"background":"shop-day","narrative":"travel"}],"additions":[
                        {"id":"local-lane","title":"临街","mode":"new_place","reference":null,"space":"店面外的步道","condition":"白天"}
                    ],"predictions":["local-lane"]})
                } else if data["input_pages"] == 1 {
                    serde_json::json!({"changes":[
                        {"page":1,"background":"local-lane","narrative":"continuous"},
                        {"page":2,"background":"shop-day","narrative":"door"}
                    ],"additions":[],"predictions":[]})
                } else if data["locations"]
                    .as_array()
                    .is_some_and(|rows| rows.len() == 1)
                {
                    serde_json::json!({"changes":[
                        {"page":1,"background":"local-yard","narrative":"continuous"},
                        {"page":2,"background":"shop-day","narrative":"door"}],
                        "additions":[{"id":"local-yard","title":"小院","mode":"new_place","reference":null,"space":"门后的花园","condition":"晴天"}],"predictions":[]})
                } else {
                    serde_json::json!({"changes":[],"additions":[],"predictions":[]})
                }
            } else if props.get("options").is_some() {
                serde_json::json!({"options":[{"input":"嘉祥：看看茶具。","note":null}]})
            } else if props.get("narrative").is_some() {
                serde_json::json!({"narrative":"[门铃响了。]\n\n香草：*点头*欢迎回来。先别包最小的那盒，里面的饼干是给巧克力的。"})
            } else if props.get("elapsed_minutes").is_some() {
                serde_json::json!({"review":"通过","requires_revision":false,"elapsed_minutes":1})
            } else {
                serde_json::json!({"review":"通过","requires_revision":false})
            };
            Ok(nekos_inference::types::ModelOutput {
                value,
                usage: Usage::ZERO,
                metrics: nekos_inference::types::ModelMetrics::default(),
                input: None,
                context: (),
            })
        })
    }
}

#[tokio::test]
async fn adv_retry_explicit_turn_never_defaults_to_the_latest_turn() {
    use crate::session::{
        execute::Executor,
        result::{Event, Failure},
    };
    let dir = tempfile::tempdir().unwrap();
    let (_fake, binding) = adv_images::binding(
        dir.path(),
        b"fixture: no usable picture",
        WebModel,
        &nekos_test_fakes::ControlSpec::default(),
        adv_images::policy(),
    );
    let runtime = fixture_runtime(
        &dir.path().join("db"),
        None,
        WebModel,
        crate::catalog_fixture::catalog(),
        Some(binding),
    )
    .await;
    let scene = SceneFile::new(
        2,
        "la-soleil-friday".into(),
        "测试".into(),
        "2026-09-03T12:00:00+09:00".into(),
        "开场".into(),
    )
    .check()
    .unwrap();
    sessions::create_session_from_scene(runtime.storage(), &scene, "嘉祥")
        .await
        .unwrap();
    let mut executor = Executor::new(&runtime, "嘉祥", SCENE_FIXTURES.into())
        .await
        .unwrap();
    // The fixture only predicts the new location on turn 1. Turn 2 visits it.
    for input in ["出发", "到达"] {
        assert!(
            executor
                .execute(Command::parse(input).unwrap())
                .await
                .failure
                .is_none()
        );
    }
    for (selector, reason) in [
        ("0", "开场不需要出图"),
        ("#0", "开场不需要出图"),
        ("1", "没有已到达的自定义背景"),
        ("#1", "没有已到达的自定义背景"),
        ("#3", "回合序号超出范围"),
        ("#bad", "回合序号无效"),
        ("+0", "未找到匹配项"),
    ] {
        let input = format!(":adv-retry {selector}");
        let outcome = executor.execute(Command::parse(&input).unwrap()).await;
        assert!(
            matches!(outcome.failure, Some(Failure::Command(error)) if error.to_string().contains(reason)),
            "{input}"
        );
    }
    for input in [":adv-retry #2", ":adv-retry"] {
        let outcome = executor.execute(Command::parse(input).unwrap()).await;
        assert!(outcome.failure.is_none(), "{input}");
        assert!(matches!(outcome.events.as_slice(), [Event::AdvRetry]));
    }
    runtime.shutdown().await;
}

#[tokio::test]
async fn web_model_continuous_play() {
    let dir = tempfile::tempdir().unwrap();
    let runtime = fixture_runtime(
        &dir.path().join("db"),
        Some(Box::new(WebModel)),
        WebModel,
        crate::catalog_fixture::catalog(),
        None,
    )
    .await;
    let mut executor = crate::session::execute::Executor::new(&runtime, "嘉祥", SCENE_FIXTURES.into())
        .await
        .unwrap();
    for input in [
        ":session new",
        "早安",
        ":options",
        ":choose 1",
        ":fork 1",
        ":continue",
    ] {
        let result = executor.execute(Command::parse(input).unwrap()).await;
        let mut err = vec![];
        crate::session::render::render(&result, &mut vec![], &mut err).unwrap();
        assert!(
            result.failure.is_none(),
            "{input} {}",
            String::from_utf8_lossy(&err)
        );
    }
    assert_eq!(executor.context().await.unwrap().transcript.len(), 2);
}

#[tokio::test]
#[ignore = "Local HTTPS browser fixture, started by scripts/test-web.ts"]
async fn web_browser_fixture() {
    struct PauseTwoOptions(std::sync::atomic::AtomicUsize);
    impl nekos_inference::types::StructuredClient for PauseTwoOptions {
        fn model_name(&self) -> &'static str {
            "offline"
        }
        fn backend_name(&self) -> &'static str {
            "offline"
        }
        fn complete(
            &self,
            request: nekos_inference::types::StructuredRequest,
        ) -> nekos_inference::types::CacheFuture<
            '_,
            nekos_inference::types::ModelOutput<serde_json::Value>,
        > {
            if self.0.fetch_add(1, std::sync::atomic::Ordering::Relaxed) < 2 {
                Box::pin(std::future::pending())
            } else {
                WebModel.complete(request)
            }
        }
    }
    let dir = tempfile::tempdir().unwrap();
    let catalog = nekos::components::adv::Catalog::load(
        Path::new("content/nekopara/assets/backgrounds/manifest.json"),
        Path::new("content/nekopara/assets/characters/v1/manifest.json"),
        "nekopara",
        include_str!("../../../../content/nekopara/NOTICE.md"),
    )
    .unwrap();
    let mut controls = nekos_test_fakes::ControlSpec::default();
    if let Some(path) = std::env::var_os("NEKOS_TEST_IMAGE_GATES") {
        controls.turns = ["forecast", "arrival"]
            .map(|name| nekos_test_fakes::TurnControl {
                start_reply_gate: Some(Path::new(&path).join(name)),
                ..nekos_test_fakes::TurnControl::default()
            })
            .into();
    }
    let (_fake, binding) = adv_images::binding(
        dir.path(),
        include_bytes!("../../../../content/nekopara/assets/backgrounds/street-day.png"),
        WebModel,
        &controls,
        adv_images::policy(),
    );
    let binding = binding
        .with_direction(
            std::num::NonZeroUsize::new(2).unwrap(),
            Box::new(WebModel),
            "fixture direction".into(),
            nekos::components::adv::Repair::new(
                std::num::NonZeroUsize::MIN,
                "fixture repair direction".into(),
            )
            .check()
            .unwrap(),
            if std::env::var("NEKOS_TEST_EMOTE").as_deref() == Ok("1") {
                use nekos::components::adv::{Installation, Portraits};
                let portraits = std::sync::Arc::new(
                    Portraits::read(
                        &catalog,
                        Path::new("content/nekopara/assets/characters/v1"),
                        Installation::Required,
                    )
                    .unwrap()
                    .unwrap()
                    .with_idle(Path::new(".nekos/emote/nekopara"), Installation::Required)
                    .unwrap(),
                );
                assert_eq!(portraits.idle_actor_ids().count(), 8);
                portraits
            } else {
                adv_portraits::install(&dir.path().join("cast"), &catalog)
            },
        )
        .unwrap();
    let runtime = fixture_runtime(
        &dir.path().join("db"),
        Some(Box::new(PauseTwoOptions(0.into()))),
        WebModel,
        catalog,
        Some(binding),
    )
    .await;
    let scenes = dir.path().join("scenes");
    std::fs::create_dir(&scenes).unwrap();
    std::fs::write(
        scenes.join("opening.toml"),
        "version = 2\nid = \"la-soleil-friday\"\ntitle = \"浏览器测试\"\ninitial_time = \"2026-09-04T08:00:00+09:00\"\ncontext = \"[早晨的起居室。]\"\n",
    )
    .unwrap();
    let service = crate::web::Service::bind(
        "127.0.0.1:18443".parse().unwrap(),
        Path::new(&std::env::var_os("NEKOS_TEST_TLS").unwrap()),
    )
    .await
    .unwrap();
    tokio::time::timeout(
        std::time::Duration::from_secs(180),
        Box::pin(crate::startup::run_session(
            std::sync::Arc::new(runtime),
            "嘉祥",
            scenes,
            Some(service),
        )),
    )
    .await
    .unwrap()
    .unwrap();
}
