use super::*;
use axum::body::to_bytes;
use nekos::components::context::TranscriptTurn;
use nekos_contracts::persistence::{ArchivedTurn, Session};

impl Published {
    pub(in crate::cli::repl::web) fn set_retry(&mut self, input: &str, options: bool) {
        let boundary = self.story.as_ref().unwrap().session.boundary();
        let request_id = "not-sent".into();
        let action = if options {
            RetryableAction::Options {
                boundary,
                hint: Some(input.into()),
                request_id,
            }
        } else {
            RetryableAction::Turn {
                boundary,
                input: input.into(),
                request_id,
            }
        };
        self.retry = Some(Retry::new(&action, None));
    }

    pub(in crate::cli::repl::web) fn fixture() -> Self {
        let mut transcript = Vec::new();
        for seq in 1..=16u64 {
            transcript.push(TranscriptTurn {
                turn: ArchivedTurn {
                    id: format!("t-{seq}"),
                    session_id: "s-1".into(),
                    parent_turn_id: (seq > 1).then(|| format!("t-{}", seq - 1)),
                    request_id: format!("req-{seq}"),
                    turn_sequence: seq,
                    user_input: format!("in-{seq}"),
                    end_time: "2026-01-01T00:00:00Z".into(),
                },
                narrative: format!("body-{seq}"),
            });
        }
        Self {
            opening_time: Some("2025-12-31T23:00:00Z".into()),
            story: Some(Arc::new(StoryContext {
                session: Session {
                    id: "s-1".into(),
                    scene_id: Some("la-soleil-friday".into()),
                    player_character: "嘉祥".into(),
                    last_turn_id: Some("t-16".into()),
                    context_revision: 0,
                    fork_origin: None,
                },
                scene_context: "开场前情".into(),
                current_time: "2026-01-01T00:00:00Z".into(),
                transcript,
            })),
            ..Self::empty(crate::catalog_fixture::catalog())
        }
    }
}

fn empty_execution(events: Vec<Event>) -> Execution {
    Execution {
        events,
        quit: false,
        failure: None,
    }
}

#[test]
fn web_notices_are_not_overwritten_by_terminal_render() {
    let cancelled = output(&empty_execution(vec![Event::TurnCancelled])).unwrap();
    assert_eq!(cancelled["notice"], json!("已取消生成"));
    assert!(cancelled.get("text").is_none());

    let missing = output(&empty_execution(vec![Event::SceneMissing("ghost".into())])).unwrap();
    let notice = missing["notice"].as_str().unwrap();
    assert!(notice.contains("ghost"), "{notice}");
    assert!(!notice.contains("--file"), "{notice}");

    let player = output(&empty_execution(vec![Event::PlayerRequired])).unwrap();
    assert_eq!(player["notice"], json!("请在电脑上设置默认角色"));
}

#[test]
fn help_and_common_errors_use_player_actions_and_do_not_leak_host_paths() {
    let groups = json!(HELP);
    let help = groups.to_string();
    assert!(!help.contains(":quit") && !help.contains("--file") && !help.contains(":export"));
    assert!(help.contains("下载") && help.contains(":choose --edit"));
    for group in HELP {
        assert!(!group.title.is_empty() && !group.entries.is_empty());
        for item in group.entries {
            assert!(!item.description.trim().is_empty());
            assert!(Command::parse(item.command).is_ok(), "{}", item.command);
        }
    }
    let no_session = Failure::Command(crate::cli::error::Error::NoCurrentSession.into());
    let message = failure_notice(&no_session, failure_hint(&Command::Continue));
    assert!(message.contains("存档") && !message.contains(":session"));
    let bad_scene = Failure::Command(anyhow::anyhow!("private-path"));
    let message = failure_notice(&bad_scene, failure_hint(&Command::SceneList));
    assert!(message.contains("场景") && !message.contains("private-path"));
}

#[test]
fn success_messages_do_not_expose_storage_identifiers() {
    let mut session = Published::fixture().story.unwrap().session.clone();
    session.id = "not-a-display-name".into();
    let id = session.id.clone();
    for (event, hint) in [
        (
            Event::SessionCreated {
                session: session.clone(),
                scene: None,
                time: String::new(),
                echo: None,
            },
            "已创建",
        ),
        (
            Event::SessionLoaded {
                id: id.clone(),
                echo: None,
            },
            "已切换",
        ),
        (
            Event::Forked {
                session,
                target_description: String::new(),
                echo: None,
            },
            "新分支",
        ),
    ] {
        let answer = output(&empty_execution(vec![event])).unwrap();
        assert!(answer["notice"].as_str().unwrap().contains(hint));
        assert!(!answer.to_string().contains(short_id(&id)));
        assert!(answer.get("text").is_none());
    }
}

#[test]
fn scene_list_includes_summary_and_safe_partial_failure() {
    use nekos::components::scenes::SceneFile;
    let context = format!("### 时间：2026-09-03T12:00:00Z\n\n[{}]", "花".repeat(93));
    let scene = SceneFile::new(
        2,
        "start".into(),
        "花园".into(),
        "2026-09-03T12:00:00Z".into(),
        context,
    )
    .check()
    .unwrap();
    let answer = output(&empty_execution(vec![
        Event::SceneWarning(files::SceneWarning {
            path: "private-path".into(),
            error: anyhow::anyhow!("private-error"),
        }),
        Event::Scenes(vec![("loaded.toml".into(), scene)]),
    ]))
    .unwrap();
    assert_eq!(answer["scenes"][0]["title"], "花园");
    assert_eq!(
        answer["scenes"][0]["summary"],
        format!("{}…", "花".repeat(72))
    );
    assert!(answer["notice"].as_str().unwrap().contains("部分场景"));
    assert!(!answer.to_string().contains("private-"));
}

#[test]
fn accepted_reply_uses_the_resolved_player_input_only() {
    use nekos::components::options::{StoredOptions, StoredOptionsData, SuggestedOption};

    let mut published = Published::fixture();
    published.choices = Some(
        StoredOptions::new(StoredOptionsData {
            player_character: "嘉祥".into(),
            player_hint: None,
            attempt_id: "suggestions".into(),
            options: vec![SuggestedOption {
                input: "嘉祥：试试看。".into(),
                note: Some("不要混入台词".into()),
            }],
        })
        .check()
        .unwrap(),
    );
    for (raw, expected) in [
        ("早安", Some("早安")),
        ("::help", Some(":help")),
        (":choose 1", Some("嘉祥：试试看。")),
        (":choose --edit 1", None),
        (":choose 2", None),
        (":options", None),
        (":continue", None),
        (":retry", None),
    ] {
        let command = Command::parse(raw).unwrap();
        assert_eq!(published.player_input(&command), expected, "{raw}");
    }
    published.set_retry("[递杯子]", false);
    assert_eq!(published.player_input(&Command::Retry), Some("[递杯子]"));
}

#[test]
fn retry_preview_distinguishes_options_and_blank_turns() {
    let boundary = nekos_contracts::persistence::Boundary {
        session_id: "session".into(),
        head: None,
        context_revision: 0,
    };
    let mut published = Published::empty(crate::catalog_fixture::catalog());
    assert!(!published.requests_options(&Command::Retry));
    let first = Uuid::now_v7();
    let action = RetryableAction::Options {
        boundary: boundary.clone(),
        hint: Some("一起散步".into()),
        request_id: "not-sent".into(),
    };
    published.retry = Some(Retry::new(&action, Some((&published, first))));
    assert!(published.requests_options(&Command::Retry));
    assert_eq!(published.player_input(&Command::Retry), None);
    assert_eq!(
        json!(published.retry),
        json!({"kind":"options", "input":"一起散步", "origin":first})
    );
    assert_eq!(
        published.retry_origin(&Command::AdvRetry(Some("0".into()))),
        None
    );
    published.retry = Some(Retry::new(&action, Some((&published, Uuid::now_v7()))));
    assert_eq!(published.retry_origin(&Command::Retry), Some(first));
    let second = Uuid::now_v7();
    let turn = RetryableAction::Turn {
        boundary,
        input: String::new(),
        request_id: "other-request".into(),
    };
    published.retry = Some(Retry::new(&turn, Some((&published, second))));
    assert!(!published.requests_options(&Command::Retry));
    assert_eq!(published.player_input(&Command::Retry), None);
    assert_eq!(
        json!(published.retry),
        json!({"kind":"turn", "input":"", "origin":second})
    );
    assert_eq!(published.retry_origin(&Command::Retry), Some(second));
}

#[tokio::test]
async fn published_page_handles_bounds_and_opening() {
    let published = Published::fixture();
    let story = published.story.as_ref().unwrap();
    let debug = output(&empty_execution(vec![Event::State(story.clone())])).unwrap();
    let text = debug["text"].as_str().unwrap();
    assert!(text.starts_with("当前主控 · 嘉祥\n最近提交 · t-16"));
    assert!(text.contains("turns=16") && !text.contains("body-16"));

    assert_eq!(published.page(17).status(), Code::CONFLICT);

    let latest = published.page(16);
    assert_eq!(latest.status(), Code::OK);
    let latest_json: Value =
        serde_json::from_slice(&to_bytes(latest.into_body(), 65536).await.unwrap()).unwrap();
    assert_eq!(latest_json["before"], json!(1));
    assert!(latest_json["opening"].is_null());
    assert!(latest_json["openingTime"].is_null());
    assert!(latest_json["openingBackground"].is_null());
    assert_eq!(latest_json["turns"].as_array().unwrap().len(), 15);

    let first = published.page(1);
    assert_eq!(first.status(), Code::OK);
    let first_json: Value =
        serde_json::from_slice(&to_bytes(first.into_body(), 65536).await.unwrap()).unwrap();
    assert_eq!(first_json["before"], json!(0));
    assert_eq!(first_json["opening"], json!("开场前情"));
    assert_eq!(first_json["openingTime"], "2025-12-31T23:00:00Z");
    assert_eq!(first_json["openingBackground"], "/adv/living-morning.png");
    assert_eq!(first_json["turns"].as_array().unwrap().len(), 1);
}
