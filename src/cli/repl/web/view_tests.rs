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
    let turn = &first_json["turns"][0];
    assert_eq!(turn.get("backgrounds"), Some(&Value::Null));
    assert_eq!(turn.get("transitions"), Some(&Value::Null));
}

#[tokio::test]
async fn paired_assets_include_unseen_actors_and_negotiate_gzip() {
    use nekos::components::scenes::SceneFile;
    use nekos_contracts::persistence::{CommitBatch, Document};
    use std::collections::BTreeMap;

    let dir = tempfile::tempdir().unwrap();
    let runtime = crate::cli::repl::tests::offline_runtime(&dir.path().join("view.db")).await;
    let scene = SceneFile::new(
        2,
        "la-soleil-friday".into(),
        "测试场景".into(),
        "2026-01-01T00:00:00Z".into(),
        "开场前情".into(),
    )
    .check()
    .unwrap();
    let session =
        nekos::components::sessions::create_session_from_scene(runtime.storage(), &scene, "嘉祥")
            .await
            .unwrap();

    for seq in 1..=16u64 {
        let boundary = runtime.storage().boundary(&session.id).await.unwrap();
        let narrative = Document::encode(
            "nekos.narrative",
            2,
            &json!({"elapsed_minutes": 1, "narrative": format!("body-{seq}")}),
        )
        .unwrap();
        let changes = match seq {
            1 => json!([{"page":2,"background":"living-dawn","narrative":"continuous"}]),
            2 => json!([
                {"page":1,"background":"living-morning","narrative":"light"},
                {"page":2,"background":"living-morning","narrative":"skip"}
            ]),
            _ => json!([]),
        };
        let background = Document::encode(
            "nekos.adv.backgrounds",
            2,
            &json!({
                "status": "selected",
                "start": if seq == 2 { "living-dawn" } else { "living-morning" },
                "input_pages": 1,
                "pages": 2,
                "changes": changes
            }),
        )
        .unwrap();
        let empty_state = json!({
            "playerNear": null,
            "nearPlayer": [],
            "facing": null,
            "pan": 0,
            "leaning": []
        });
        let first_frame = if seq == 1 {
            json!({
                "actors": [],
                "camera": "empty",
                "staging": {
                    "before": [],
                    "start": empty_state,
                    "state": empty_state,
                    "moves": [],
                    "lens": 0
                },
                "cue": "hold",
                "action": null
            })
        } else if seq == 2 {
            json!({
                "actors": [
                    {"id": "chocola", "x": 31, "focus": true, "expression":{"initial":"smile","initial_eye":"star_eyes","after":[]}},
                    {"id": "shigure", "x": 69, "focus": true, "expression":{"initial":"surprise","initial_eye":null,"after":[]}}
                ],
                "camera": "normal",
                "staging":null,"cue":"hold","action":null
            })
        } else {
            json!({"actors": [], "camera": "empty", "staging":null,"cue":"cut","action":null})
        };
        let second_frame = if seq == 1 {
            json!({
                "actors": [
                    {"id": "chocola", "x": 31, "focus": true, "expression":{
                        "initial":"neutral","initial_eye":null,"after":[{"phrase":"body","target":"surprise","eye":"circle_eyes"},{"phrase":"-1","target":"smile","eye":null}]
                    }},
                    {"id": "shigure", "x": 69, "focus": true, "expression":{"initial":"surprise","initial_eye":null,"after":[]}}
                ],
                "camera": "normal",
                "staging": {
                    "before": [],
                    "start": empty_state,
                    "state": {
                        "playerNear": null,
                        "nearPlayer": ["chocola"],
                        "facing": null,
                        "pan": 0,
                        "leaning": [{"id": "shigure", "dir": -1}]
                    },
                    "moves": [
                        {"p": 2, "op": "enter_toward", "who": "chocola", "to": "玩家", "side": "auto", "evidence": "body"},
                        {"p": 2, "op": "lean_hold", "who": "shigure", "to": "物件", "side": "auto", "evidence": "-1"}
                    ],
                    "lens": 2
                },
                "cue":"enter","action":null
            })
        } else if seq == 3 {
            json!({
                "actors": [{"id":"chocola","x":50,"focus":true,"expression":null}],
                "camera":"normal",
                "staging":null,"cue":"cut","action":null
            })
        } else {
            json!({"actors": [], "camera": "empty", "staging":null,"cue":"hold","action":null})
        };
        let direction = Document::encode(
            "nekos.adv.direction",
            6,
            &json!({
                "status": "directed",
                "viewpoint": "嘉祥",
                "input_pages": 1,
                "frames": [first_frame, second_frame]
            }),
        )
        .unwrap();
        runtime
            .storage()
            .commit_batch(CommitBatch {
                expected: boundary,
                turn_id: format!("t-{seq}"),
                request_id: format!("req-{seq}"),
                attempt_id: format!("att-{seq}"),
                turn_sequence: seq,
                user_input: format!("in-{seq}"),
                end_time: "2026-01-01T00:01:00Z".into(),
                usage: vec![],
                documents: vec![narrative, background, direction],
            })
            .await
            .unwrap();
    }

    let snapshot = runtime.session_snapshot(&session.id).await.unwrap();
    let chocola_frame_json = r#"{"eyeX":600.0,"eyeY":400.0,"scale":1.2,"timelines":{"main":"\u901a\u5e38","waiting":"\u5f85\u6a5f","lift":{"timeline":"\u8df3\u3076","fallbackHeight":6,"fallbackFrames":30}},"expressions":{"neutral":"\u901a\u5e38","smile":"\u7b11\u307f","surprise":"surprise_track","sad":"sad_track"},"eyes":{"circle_eyes":30,"star_eyes":34}}"#;
    let vanilla_frame_json = r#"{"eyeX":600.0,"eyeY":400.0,"scale":1.2,"timelines":{"main":"\u901a\u5e38","waiting":"\u5f85\u6a5f","lift":{"timeline":"\u8df3\u3076","fallbackHeight":6,"fallbackFrames":30}},"expressions":{"neutral":"\u901a\u5e38","smile":"\u7b11\u307f","surprise":"surprise_track","sad":"sad_track"},"eyes":{"circle_eyes":32}}"#;
    let model_bytes: Arc<[u8]> = Arc::from(b"fake-gzip-psb".as_slice());
    let driver_bytes: Arc<[u8]> = Arc::from(b"export const driver = 1;".as_slice());

    let mut published = Published {
        opening_time: snapshot.opening_time,
        story: Some(snapshot.story),
        adv: snapshot.adv,
        portraits: Some(PortraitAssets::Synthetic {
            static_actors: BTreeMap::from([
                ("chocola".into(), vec![1, 2, 3]),
                ("shigure".into(), vec![4, 5, 6]),
                ("vanilla".into(), vec![7, 8, 9]),
            ]),
            idle: BTreeMap::from([
                (
                    "chocola".into(),
                    IdlePayload {
                        frame_json: chocola_frame_json.into(),
                        model: Arc::clone(&model_bytes),
                        driver: Arc::clone(&driver_bytes),
                    },
                ),
                (
                    "vanilla".into(),
                    IdlePayload {
                        frame_json: vanilla_frame_json.into(),
                        model: Arc::clone(&model_bytes),
                        driver: Arc::clone(&driver_bytes),
                    },
                ),
            ]),
        }),
        ..Published::empty(crate::catalog_fixture::catalog())
    };

    // Vanilla never appeared in this branch.
    assert_eq!(published.portrait("vanilla"), Some([7, 8, 9].as_slice()));
    assert!(published.portrait("../vanilla").is_none());
    assert_eq!(
        published.idle_asset("vanilla", IdleAsset::Driver).status(),
        Code::OK
    );
    let archive = published.idle_asset("vanilla", IdleAsset::Archive);
    assert_eq!(archive.status(), Code::OK);
    assert_eq!(archive.headers()[header::CONTENT_TYPE], "application/gzip");
    assert!(!archive.headers().contains_key(header::CONTENT_ENCODING));
    let vanilla_frame: Value = serde_json::from_str(
        archive
            .headers()
            .get("x-nekos-idle-frame")
            .unwrap()
            .to_str()
            .unwrap(),
    )
    .unwrap();
    assert_eq!(vanilla_frame["eyes"], json!({"circle_eyes": 32}));
    assert_eq!(
        to_bytes(archive.into_body(), 65536).await.unwrap().as_ref(),
        model_bytes.as_ref()
    );
    assert_eq!(
        published.idle_asset("azuki", IdleAsset::Driver).status(),
        Code::NOT_FOUND
    );
    assert_eq!(
        published
            .idle_asset("azuki", IdleAsset::Model { accepts_gzip: true })
            .status(),
        Code::NOT_FOUND
    );

    // Installed actor with static portrait but no idle library returns 204.
    assert_eq!(
        published
            .idle_asset("shigure", IdleAsset::Model { accepts_gzip: true })
            .status(),
        Code::NO_CONTENT
    );
    assert_eq!(
        published.idle_asset("shigure", IdleAsset::Driver).status(),
        Code::NO_CONTENT
    );

    // Missing gzip negotiation returns 406 with Vary: accept-encoding.
    let not_acceptable = published.idle_asset(
        "chocola",
        IdleAsset::Model {
            accepts_gzip: false,
        },
    );
    assert_eq!(not_acceptable.status(), Code::NOT_ACCEPTABLE);
    assert_eq!(
        not_acceptable.headers().get(header::VARY).unwrap(),
        "accept-encoding"
    );

    // Valid gzip request returns 200 with headers and exact payload.
    let model_resp = published.idle_asset("chocola", IdleAsset::Model { accepts_gzip: true });
    assert_eq!(model_resp.status(), Code::OK);
    assert_eq!(
        model_resp.headers().get(header::CONTENT_TYPE).unwrap(),
        "application/octet-stream"
    );
    assert_eq!(
        model_resp.headers().get(header::CONTENT_ENCODING).unwrap(),
        "gzip"
    );
    assert_eq!(
        model_resp.headers().get(header::VARY).unwrap(),
        "accept-encoding"
    );
    let raw_header = model_resp
        .headers()
        .get("x-nekos-idle-frame")
        .unwrap()
        .to_str()
        .unwrap();
    assert!(raw_header.is_ascii());
    let parsed_frame: Value = serde_json::from_str(raw_header).unwrap();
    assert_eq!(
        parsed_frame["eyeX"].as_f64().unwrap().to_bits(),
        600.0_f64.to_bits()
    );
    assert_eq!(
        parsed_frame["eyeY"].as_f64().unwrap().to_bits(),
        400.0_f64.to_bits()
    );
    assert_eq!(
        parsed_frame["scale"].as_f64().unwrap().to_bits(),
        1.2_f64.to_bits()
    );
    assert_eq!(parsed_frame["timelines"]["main"], "通常");
    assert_eq!(parsed_frame["timelines"]["waiting"], "待機");
    assert_eq!(
        parsed_frame["timelines"]["lift"],
        json!({"timeline":"跳ぶ","fallbackHeight":6,"fallbackFrames":30})
    );
    assert_eq!(parsed_frame["expressions"]["smile"], "笑み");
    assert_eq!(
        parsed_frame["eyes"],
        json!({"circle_eyes": 30, "star_eyes": 34})
    );
    let body = to_bytes(model_resp.into_body(), 65_536).await.unwrap();
    assert_eq!(body.as_ref(), model_bytes.as_ref());

    // Driver returns 200 with JS content type.
    let driver_resp = published.idle_asset("chocola", IdleAsset::Driver);
    assert_eq!(driver_resp.status(), Code::OK);
    assert_eq!(
        driver_resp.headers().get(header::CONTENT_TYPE).unwrap(),
        "text/javascript; charset=utf-8"
    );
    let driver_body = to_bytes(driver_resp.into_body(), 65_536).await.unwrap();
    assert_eq!(driver_body.as_ref(), driver_bytes.as_ref());

    let first = published.page(1);
    let first_json: Value =
        serde_json::from_slice(&to_bytes(first.into_body(), 65_536).await.unwrap()).unwrap();
    assert_eq!(
        first_json["turns"][0]["backgrounds"],
        json!(["/adv/living-morning.png", "/adv/living-dawn.png"])
    );
    assert_eq!(
        first_json["turns"][0]["transitions"],
        json!([null, "gradual"])
    );
    let shot = &first_json["turns"][0]["direction"][1]["actors"];
    assert_eq!(
        shot[0]["expression"],
        json!({"initial":"neutral","initial_eye":null,"after":[{"phrase":"body","target":"surprise","eye":"circle_eyes"},{"phrase":"-1","target":"smile","eye":null}]})
    );
    assert_eq!(
        shot[1]["expression"],
        json!({"initial":"surprise","initial_eye":null,"after":[]})
    );
    assert_eq!(
        first_json["turns"][0]["direction"][1]["staging"],
        json!({
            "before": [],
            "start": {"playerNear": null, "nearPlayer": [], "facing": null, "pan": 0, "leaning": []},
            "state": {
                "playerNear": null,
                "nearPlayer": ["chocola"],
                "facing": null,
                "pan": 0,
                "leaning": [{"id": "shigure", "dir": -1}]
            },
            "moves": [
                {"p": 2, "op": "enter_toward", "who": "chocola", "to": "玩家", "side": "auto", "evidence": "body"},
                {"p": 2, "op": "lean_hold", "who": "shigure", "to": "物件", "side": "auto", "evidence": "-1"}
            ],
            "lens": 2
        })
    );
    assert!(!first_json.to_string().contains("笑み"));
    let latest = published.page(16);
    assert_eq!(latest.status(), Code::OK);
    let latest_json: Value =
        serde_json::from_slice(&to_bytes(latest.into_body(), 65_536).await.unwrap()).unwrap();
    assert_eq!(latest_json["before"], json!(1));
    assert_eq!(latest_json["turns"].as_array().unwrap().len(), 15);
    assert_eq!(latest_json["assets"]["portraits"], true);
    assert_eq!(
        latest_json["turns"][0]["transitions"],
        json!(["light", "skip"])
    );
    assert_eq!(latest_json["turns"][1]["transitions"], json!([null, null]));
    let actors = &latest_json["turns"][0]["direction"][0]["actors"];
    assert_eq!(
        actors[0]["expression"],
        json!({"initial":"smile","initial_eye":"star_eyes","after":[]})
    );
    assert_eq!(
        actors[1]["expression"],
        json!({"initial":"surprise","initial_eye":null,"after":[]})
    );
    let legacy = &latest_json["turns"][1]["direction"][1]["actors"][0];
    assert_eq!(legacy.get("expression"), Some(&Value::Null));
    assert!(
        latest_json["assets"]["backgrounds"]
            .as_array()
            .unwrap()
            .iter()
            .any(|url| url == "/adv/living-morning.png")
    );

    published.portraits = None;
    let body = to_bytes(published.page(16).into_body(), 65_536)
        .await
        .unwrap();
    let empty: Value = serde_json::from_slice(&body).unwrap();
    assert!(empty["turns"][0]["direction"].is_null());
    assert_eq!(empty["turns"][0]["transitions"], json!(["light", "skip"]));
}
