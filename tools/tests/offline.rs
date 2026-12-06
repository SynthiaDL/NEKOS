//! Exercise export and decoding paths with missing provider binaries: these tests cannot call a model.
use nekos::components::planning::state::PlanningState;
use nekos_tools::designer::{DesignerPhase, designer_request, validate_designer_output};
use serde_json::{Value, json};
use std::{
    io::Write,
    path::Path,
    process::{Command, Stdio},
};
fn root() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap()
}
fn comedy_input() -> nekos_tools::designer::DesignerInput {
    serde_json::from_str(include_str!("../../tests/fixtures/drama-comedy-input.json")).unwrap()
}
fn isolate_bindings(value: &mut toml::Value) {
    match value {
        toml::Value::Table(fields) => {
            if let Some(backend) = fields.get_mut("backend") {
                *backend = "antigravity".into();
            }
            for (_, child) in fields.iter_mut() {
                isolate_bindings(child);
            }
        }
        toml::Value::Array(items) => {
            for child in items {
                isolate_bindings(child);
            }
        }
        _ => {}
    }
}

fn command(binary: &str, temp: &Path) -> Command {
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let mut command = Command::new(binary);
    command.current_dir(root());
    let path = temp.join(format!(
        "offline-runtime-{}.toml",
        NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    let mut runtime: toml::Table = toml::from_str(include_str!("../../runtime.toml")).unwrap();
    for field in [
        "planning_config",
        "writing_config",
        "review_config",
        "options_config",
    ] {
        let source = runtime[field].as_str().unwrap();
        runtime[field] = root().join(source).to_str().unwrap().into();
    }
    let mut merged_windows = toml::Table::new();
    for backend in runtime["llm_backends"].as_table().unwrap().values() {
        if let Some(windows) = backend
            .get("model_context_windows")
            .and_then(toml::Value::as_table)
        {
            for (model, limit) in windows {
                merged_windows.insert(model.clone(), limit.clone());
            }
        }
    }
    let backends = runtime["llm_backends"].as_table_mut().unwrap();
    for (name, backend) in backends {
        match name.as_str() {
            "claude_code" | "antigravity" | "codex_app_server" => {
                let mut controlled = toml::Table::new();
                controlled.insert("enabled".into(), true.into());
                controlled.insert(
                    "bin".into(),
                    temp.join(format!("missing-{name}{}", std::env::consts::EXE_SUFFIX))
                        .to_str()
                        .unwrap()
                        .into(),
                );
                controlled.insert(
                    "environment".into(),
                    toml::Value::Table(toml::Table::from_iter([
                        (
                            "profile_dir".into(),
                            temp.join(format!("profile-{name}"))
                                .to_str()
                                .unwrap()
                                .into(),
                        ),
                        (
                            "work_dir".into(),
                            temp.join(format!("work-{name}")).to_str().unwrap().into(),
                        ),
                        (
                            "execution_path".into(),
                            toml::Value::Array(vec!["/usr/bin".into(), "/bin".into()]),
                        ),
                        ("allowed_exceptions".into(), toml::Value::Array(vec![])),
                    ])),
                );
                controlled.insert("context_warn_ratio".into(), 0.80.into());
                controlled.insert("context_error_ratio".into(), 0.90.into());
                controlled.insert(
                    "model_context_windows".into(),
                    toml::Value::Table(merged_windows.clone()),
                );
                match name.as_str() {
                    "claude_code" => {
                        controlled.insert("turn_timeout_seconds".into(), 120.into());
                    }
                    "antigravity" => {
                        controlled.insert("max_acp_processes".into(), 8.into());
                        controlled.insert("idle_evict_seconds".into(), 1800.into());
                        controlled.insert("init_timeout_seconds".into(), 20.into());
                        controlled.insert("turn_timeout_seconds".into(), 90.into());
                    }
                    "codex_app_server" => {
                        controlled.insert("turn_timeout_seconds".into(), 60.into());
                    }
                    _ => {}
                }
                *backend = controlled.into();
            }
            other => panic!("uncontrolled backend in offline fixture: {other}"),
        }
    }
    // Every function uses the controlled missing CLI so offline tests never invoke real CLIs.
    let mut source = toml::Value::Table(runtime);
    isolate_bindings(&mut source);
    let source = toml::to_string(&source).unwrap();
    std::fs::write(&path, source).unwrap();
    command.env("NEKOS_CONFIG", path);
    command
}
#[test]
fn designer_export_and_candidate_count_pair_need_no_backend() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("input.json");
    let out = dir.path().join("request.json");
    std::fs::write(&input, serde_json::to_vec(&comedy_input()).unwrap()).unwrap();
    let result = command(env!("CARGO_BIN_EXE_drama_probe"), dir.path())
        .arg("--config")
        .arg(root().join("planning.toml"))
        .args(["--phase", "comedy", "--input"])
        .arg(&input)
        .arg("--output")
        .arg(&out)
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let artifact: Value = serde_json::from_slice(&std::fs::read(out).unwrap()).unwrap();
    assert_eq!(artifact["called"], false);
    assert_eq!(artifact["input"]["phase"], "comedy");
    std::fs::write(
        dir.path().join("latency-cases.json"),
        serde_json::to_vec(&json!([{"key":"beach","input":comedy_input()}])).unwrap(),
    )
    .unwrap();
    let result = command(env!("CARGO_BIN_EXE_comedy_latency_probe"), dir.path())
        .arg(dir.path())
        .args(["1", "1"])
        .arg("--export-only")
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let one: Value =
        serde_json::from_slice(&std::fs::read(dir.path().join("request-beach-n1.json")).unwrap())
            .unwrap();
    let five: Value =
        serde_json::from_slice(&std::fs::read(dir.path().join("request-beach-n5.json")).unwrap())
            .unwrap();
    let one_inst = one["instructions"].as_str().unwrap();
    let five_inst = five["instructions"].as_str().unwrap();
    assert!(one_inst.ends_with("## 候选数量上限（candidate_count）\n1"));
    assert!(five_inst.ends_with("## 候选数量上限（candidate_count）\n5"));
    assert_eq!(
        one_inst.strip_suffix("1"),
        five_inst.strip_suffix("5"),
        "shared base instructions must stay identical across candidate counts"
    );
    assert_eq!(one["schema"]["$defs"], five["schema"]["$defs"]);
    assert_eq!(one["schema"]["properties"]["candidates"]["maxItems"], 1);
    assert_eq!(five["schema"]["properties"]["candidates"]["maxItems"], 5);
    assert!(one["input"].get("candidate_count").is_none());
    assert!(five["input"].get("candidate_count").is_none());
    assert!(one["input"].get("player_character").is_none());
    assert!(five["input"].get("player_character").is_none());
}
#[test]
fn designer_semantics_reject_wrong_counts_and_filter_offscreen_actors() {
    let planning_path =
        std::path::Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../planning.toml"));
    let mut config = nekos::components::planning::config::file::load_drama_config(planning_path)
        .unwrap()
        .unwrap()
        .event_designer()
        .clone();
    config.comedy.candidate_count = 1;
    let request = designer_request(
        &config,
        &comedy_input().check(DesignerPhase::Comedy).unwrap(),
    )
    .unwrap();
    let mut candidate = json!({
        "mode":"closing",
        "setup":"巧克力邀请香草一起挖沙。",
        "foil_or_ally":"香草配合递上小桶但冷面吐槽工程进度",
        "key_line":"这是战略级防御沙堡。",
        "new_details":[],
        "actors":["巧克力","香草"],
        "selection_actors":["巧克力"],
        "unresolved":"香草是否一起挖沙",
        "gag_premise":null
    });
    assert_eq!(
        validate_designer_output(
            &comedy_input().check(DesignerPhase::Comedy).unwrap(),
            config.comedy.candidate_count,
            request
                .check_output(json!({"candidates":[candidate.clone()]}))
                .unwrap()
        )
        .unwrap()["valid_indices"],
        json!([0])
    );
    assert!(
        request
            .check_output(json!({"candidates":[candidate.clone(),candidate.clone()]}))
            .is_err()
    );
    candidate["actors"] = json!(["巧克力", "不在场的人"]);
    assert_eq!(
        validate_designer_output(
            &comedy_input().check(DesignerPhase::Comedy).unwrap(),
            config.comedy.candidate_count,
            request
                .check_output(json!({"candidates":[candidate]}))
                .unwrap()
        )
        .unwrap()["valid_indices"],
        json!([])
    );
}
#[test]
fn persona_export_is_a_persona_contract() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("persona.json");
    std::fs::write(
        &input,
        serde_json::to_vec(
            &json!({"scene":"红豆和椰子在客厅","foreground":["红豆","椰子"],"turns":[]}),
        )
        .unwrap(),
    )
    .unwrap();
    let result = command(env!("CARGO_BIN_EXE_persona_probe"), dir.path())
        .arg("--config")
        .arg(root().join("planning.toml"))
        .arg("--fixture")
        .arg(input)
        .arg("--output-dir")
        .arg(dir.path())
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let instructions =
        std::fs::read_to_string(dir.path().join("instructions.txt")).unwrap();
    let input: Value =
        serde_json::from_slice(&std::fs::read(dir.path().join("input.json")).unwrap()).unwrap();
    let schema: Value =
        serde_json::from_slice(&std::fs::read(dir.path().join("schema.json")).unwrap()).unwrap();
    assert!(input.get("phase").is_none());
    assert!(input["drama"].get("catalog").is_none());
    assert!(instructions.contains("## 侧面目录（catalog）"));
    assert!(schema["properties"].get("appearances").is_some());
    assert!(schema["properties"].get("characterizations").is_none());
}
fn dump(row: &Value) -> std::process::Output {
    let dir = tempfile::tempdir().unwrap();
    let mut child = command(env!("CARGO_BIN_EXE_brief_dump"), dir.path())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    writeln!(child.stdin.take().unwrap(), "{row}").unwrap();
    child.wait_with_output().unwrap()
}
#[test]
fn brief_dump_distinguishes_valid_empty_worlds_from_incompatible_snapshots() {
    let result = dump(&json!({"key":"empty","turn":1,"world":PlanningState::default()}));
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let value: Value = serde_json::from_slice(&result.stdout).unwrap();
    assert_eq!(value["directions"], json!([]));
    let result = dump(&json!({"key":"old","turn":1,"world":{"version":10}}));
    assert!(!result.status.success());
    assert!(result.stdout.is_empty());
    assert!(String::from_utf8_lossy(&result.stderr).contains("line 1"));
}

#[test]
fn writer_export_keeps_fork_authority_and_strips_committed_thought_signatures() {
    use nekos::components::context::StoryContext;
    use nekos::components::context::TranscriptTurn;
    use nekos::components::planning::background::BackgroundUpdate;
    use nekos_contracts::persistence::ArchivedTurn;
    use nekos_contracts::persistence::Session;
    use nekos_inference::types::ModelContent;
    let dir = tempfile::tempdir().unwrap();
    let context = StoryContext {
        session: Session {
            id: "fork".into(),
            player_character: "嘉祥".into(),
            scene_id: None,
            fork_origin: Some(nekos_contracts::persistence::ForkOrigin {
                session_id: "root".into(),
                head: Some("turn-1".into()),
            }),
            last_turn_id: Some("turn-1".into()),
            context_revision: 1,
        },
        current_time: "2026-10-04T10:00:00Z".into(),
        scene_context: "两人在店里".into(),
        transcript: vec![TranscriptTurn {
            turn: ArchivedTurn {
                id: "turn-1".into(),
                session_id: "root".into(),
                parent_turn_id: None,
                request_id: "old".into(),
                turn_sequence: 1,
                user_input: "你好".into(),
                end_time: "2026-10-04T10:00:00Z".into(),
            },
            narrative: "巧克力：欢迎回来。".into(),
        }],
    };
    let mut fixture = serde_json::to_value(context).unwrap();
    fixture["current_input"] = "继续".into();
    fixture["world"] = serde_json::to_value(PlanningState::default()).unwrap();
    fixture["background"] = serde_json::to_value(BackgroundUpdate {
        target_time: "2026-10-04T10:00:00Z".into(),
        foreground: vec!["巧克力".into()],
        updates: vec![],
        visible: vec![],
        offscreen_exits: vec![],
    })
    .unwrap();
    std::fs::write(
        dir.path().join("fixture-fork.json"),
        serde_json::to_vec(&fixture).unwrap(),
    )
    .unwrap();
    let response = ModelContent {
        role: "model".into(),
        parts: vec![json!({"text":"巧克力：欢迎回来。","thoughtSignature":"old-signature-secret"})],
    };
    std::fs::write(
        dir.path().join("writer-history.json"),
        serde_json::to_vec(&json!({"turn-1":response})).unwrap(),
    )
    .unwrap();
    let result = command(env!("CARGO_BIN_EXE_writer_draft_probe"), dir.path())
        .arg(dir.path())
        .args(["A", "1", "fork", "--export-only"])
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let raw = std::fs::read_to_string(dir.path().join("request-A-fork-1.json")).unwrap();
    let request: Value = serde_json::from_str(&raw).unwrap();
    assert_eq!(request["authority"]["session_id"], "fork");
    assert_eq!(request["authority"]["parent_turn_id"], "turn-1");
    assert_eq!(request["authority"]["context_revision"], 1);
    assert_eq!(
        request["authority"]["committed_turn_ids"],
        json!(["turn-1"])
    );
    assert!(raw.contains("巧克力：欢迎回来。"));
    assert!(!raw.contains("old-signature-secret"));
    assert!(!dir.path().join("probe.sqlite3").exists());
}

#[test]
fn backend_comparison_requires_its_own_review_config_path() {
    let dir = tempfile::tempdir().unwrap();
    let output = command(env!("CARGO_BIN_EXE_corrector_backend_probe"), dir.path())
        .env_remove("NEKOS_REVIEW_CONFIG")
        .arg(dir.path())
        .args(["codex", "model", "low", "missing-config", "1"])
        .output()
        .unwrap();
    assert!(!output.status.success());
    let error = String::from_utf8_lossy(&output.stderr);
    assert!(error.contains("NEKOS_REVIEW_CONFIG must name"), "{error}");
    assert!(!dir.path().join("runs").exists());
}

#[test]
fn comedy_count_does_not_change_setup_or_payoff_requests() {
    let mut config =
        nekos::components::planning::config::file::load_drama_config(&root().join("planning.toml"))
            .unwrap()
            .unwrap()
            .event_designer()
            .clone();
    config.comedy.candidate_count = 1;
    for (phase, count) in [
        (DesignerPhase::Comedy, 1),
        (DesignerPhase::Setups, 5),
        (DesignerPhase::Payoff, 5),
    ] {
        let mut wire = serde_json::to_value(comedy_input()).unwrap();
        match phase {
            DesignerPhase::Comedy => {}
            DesignerPhase::Setups => {
                wire["task"] = json!([1]);
                wire["committed_turns"] = json!([{"turn": 1, "narrative": "叙事"}]);
            }
            DesignerPhase::Payoff => {
                wire["task"] = json!({"id":"hook","proposal":{"detail":"detail","existing_evidence":null,"earliest_time":null},"status":"ready","evidence":[],"ready_since":1,"payoff_backoff_until_turn":null,"payoff_miss_count":0,"created_turn":1,"created_at":"2026-10-19T10:00:00Z"});
            }
        }
        let input: nekos_tools::designer::DesignerInput = serde_json::from_value(wire).unwrap();
        let request = designer_request(&config, &input.check(phase).unwrap()).unwrap();
        let payload: serde_json::Value = serde_json::from_str(&request.input.text()).unwrap();
        assert!(payload.get("candidate_count").is_none());
        assert!(payload.get("player_character").is_none());
        assert!(
            request
                .instructions
                .ends_with(&format!("## 候选数量上限（candidate_count）\n{count}"))
        );
    }
}

#[test]
fn review_probes_support_offline_help_and_enforce_missing_backend_binaries() {
    for binary in [
        env!("CARGO_BIN_EXE_corrector_backend_probe"),
        env!("CARGO_BIN_EXE_corrector_latency_probe"),
        env!("CARGO_BIN_EXE_stable_character_probe"),
    ] {
        let help = Command::new(binary)
            .current_dir(root())
            .env_remove("NEKOS_CONFIG")
            .arg("--help")
            .output()
            .unwrap();
        assert!(
            help.status.success(),
            "{binary} --help failed: {}",
            String::from_utf8_lossy(&help.stderr)
        );
    }

    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("input.json");
    let out = dir.path().join("request.json");
    std::fs::write(&input, serde_json::to_vec(&comedy_input()).unwrap()).unwrap();
    let call_attempt = command(env!("CARGO_BIN_EXE_drama_probe"), dir.path())
        .arg("--config")
        .arg(root().join("planning.toml"))
        .args(["--phase", "comedy", "--call", "--input"])
        .arg(&input)
        .arg("--output")
        .arg(&out)
        .output()
        .unwrap();
    assert!(
        !call_attempt.status.success(),
        "offline runtime must block real provider binary execution"
    );
    let error = String::from_utf8_lossy(&call_attempt.stderr);
    assert!(error.contains("CLI binary is not a file"), "{error}");
}

#[test]
fn world_inputs_excludes_proposal_feedback_from_writer_while_preserving_review() {
    let context = nekos::components::context::StoryContext {
        session: nekos_contracts::persistence::Session {
            id: "test".into(),
            player_character: "嘉祥".into(),
            scene_id: None,
            fork_origin: None,
            last_turn_id: None,
            context_revision: 0,
        },
        transcript: vec![],
        current_time: "2026-10-20T12:00:00Z".into(),
        scene_context: String::new(),
    };
    let mut state = nekos::components::planning::state::PlanningState {
        through_time: Some("2026-10-20T12:00:00Z".into()),
        ..Default::default()
    };
    let planning = nekos::components::planning::config::file::PlanningConfigFile::load(
        &root().join("planning.toml"),
    )
    .unwrap()
    .resolve_checked(root())
    .unwrap()
    .unwrap();
    let writing = nekos::components::writing::config::file::WritingConfigFile::load(
        &root().join("writing.toml"),
    )
    .unwrap()
    .draft(root())
    .unwrap();
    let review = nekos::components::review::config::file::load_review_config(
        &root().join("review.toml"),
    )
    .unwrap();
    let world_prompts = nekos_tools::WorldInputPrompts {
        writer_contracts: planning.writer_contracts(),
        writer_world_boundary: &writing.world_boundary,
        review_prompts: &review.prompts,
    };
    let empty_worlds =
        nekos_tools::world_inputs(&context, &state, None, &world_prompts).unwrap();
    assert!(!empty_worlds.writer.contains("## 创作提案审查引用与否决反馈"));
    assert!(!empty_worlds.writer.contains("proposal_catalog"));
    assert!(!empty_worlds.review.contains("## 创作提案审查引用与否决反馈"));
    assert!(!empty_worlds.review.contains("proposal_catalog"));
    assert!(empty_worlds.continuity_timing.contains("## 本轮计时契约"));
    assert!(!empty_worlds.review.contains("## 本轮计时契约"));

    state
        .drama
        .as_mut()
        .unwrap()
        .creative
        .selected_environment = Some(
        nekos::components::planning::drama::events::SelectedEnvironmentProposal {
            id: "env-1".into(),
            trigger_kind:
                nekos::components::planning::drama::events::EnvironmentTriggerKind::Entry,
            departure_tier:
                nekos::components::planning::drama::events::EnvironmentTier::Everyday,
            condition: "微风吹过窗台".into(),
            sensory_details: vec!["风铃轻响".into()],
            source_turn: 1,
        },
    );
    let active_worlds =
        nekos_tools::world_inputs(&context, &state, None, &world_prompts).unwrap();
    assert!(!active_worlds.writer.contains("## 创作提案审查引用与否决反馈"));
    assert!(!active_worlds.writer.contains("proposal_catalog"));
    assert!(active_worlds.review.contains("## 创作提案审查引用与否决反馈"));
    assert!(active_worlds.review.contains("proposal_catalog"));
}
