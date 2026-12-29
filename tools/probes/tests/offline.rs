//! Exercise export and decoding paths with missing provider binaries: these tests cannot call a model.
use nekos::components::planning::state::PlanningState;
use nekos_tools::designer::EscalationInput;
use serde_json::{Value, json};
use std::{
    io::Write,
    path::Path,
    process::{Command, Stdio},
};
fn fixture_root() -> &'static Path {
    Path::new(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../tests/fixtures/config"
    ))
}
fn escalation_input() -> Value {
    serde_json::from_str(include_str!(
        "../../../tests/fixtures/drama-comedy-input.json"
    ))
    .unwrap()
}

fn escalation_config() -> nekos::components::planning::drama::events::ComedyEscalationConfig {
    nekos::components::planning::config::file::load_drama_config(
        &fixture_root().join("planning.toml"),
    )
    .unwrap()
    .unwrap()
    .event_designer()
    .comedy_escalation
    .clone()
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
    command.current_dir(fixture_root());
    let path = temp.join(format!(
        "offline-runtime-{}.toml",
        NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    let mut runtime: toml::Table =
        toml::from_str(include_str!("../../../tests/fixtures/config/runtime.toml")).unwrap();
    runtime["content"] = fixture_root().join("pack.toml").to_str().unwrap().into();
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
fn escalation_export_needs_no_backend() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("input.json");
    let out = dir.path().join("request.json");
    std::fs::write(&input, serde_json::to_vec(&escalation_input()).unwrap()).unwrap();
    let result = command(env!("CARGO_BIN_EXE_drama_probe"), dir.path())
        .arg("--config")
        .arg(fixture_root().join("planning.toml"))
        .args(["--input"])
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
    let gag = &artifact["world"]["running_gag"];
    assert_eq!(gag["next_beat"], 2);
    assert_eq!(gag["contract"], "FIXTURE_GAG_ADVANCE");
    assert_eq!(
        gag["prior_beats"],
        escalation_input()["task"]["prior_beats"]
    );
    assert!(artifact.get("schema").is_none());
    assert!(gag.get("id").is_none());
    assert!(gag.get("allowed_decisions").is_none());
    assert!(
        !artifact["world"]["foreground"]
            .as_array()
            .unwrap()
            .contains(&escalation_input()["player_character"])
    );
}

#[test]
fn escalation_enforces_last_beat_and_offscreen_actor_boundaries() {
    let mut config = escalation_config();
    config.hard_max_beats = 2;
    config.soft_beats = 2;
    let build = |value| {
        serde_json::from_value::<EscalationInput>(value)
            .unwrap()
            .check(&config)
    };
    let last = build(escalation_input()).unwrap().export();
    assert_eq!(
        last["world"]["running_gag"]["contract"],
        "FIXTURE_GAG_CLOSE"
    );
    let mut missing = escalation_input();
    missing["task"]["actors"] = json!(["not here"]);
    assert!(build(missing).is_err());
    let mut finished = escalation_input();
    finished["task"]["prior_beats"] = json!(["one", "two"]);
    assert!(build(finished).is_err());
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
        .args(["--writer-model", "fixture-writer"])
        .arg("--config")
        .arg(fixture_root().join("planning.toml"))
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
    let instructions = std::fs::read_to_string(dir.path().join("instructions.txt")).unwrap();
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
fn escalation_soft_limit_changes_only_the_writer_contract() {
    let mut config = escalation_config();
    config.soft_beats = 2;
    let build = |v| {
        serde_json::from_value::<EscalationInput>(v)
            .unwrap()
            .check(&config)
            .unwrap()
            .export()
    };
    let nonempty = build(escalation_input());
    let mut blank = escalation_input();
    blank["current_input"] = json!(" ");
    let empty = build(blank);
    assert_eq!(
        empty["world"]["running_gag"]["contract"],
        "FIXTURE_GAG_CLOSE"
    );
    assert_eq!(
        nonempty["world"]["running_gag"]["contract"],
        "FIXTURE_GAG_ADVANCE\nFIXTURE_GAG_SOFT"
    );
    assert_eq!(
        empty["world"]["running_gag"]["prior_beats"],
        nonempty["world"]["running_gag"]["prior_beats"]
    );
}

#[test]
fn review_probes_support_offline_help_and_drama_probe_rejects_calls() {
    for binary in [
        env!("CARGO_BIN_EXE_corrector_backend_probe"),
        env!("CARGO_BIN_EXE_corrector_latency_probe"),
        env!("CARGO_BIN_EXE_stable_character_probe"),
    ] {
        let help = Command::new(binary)
            .current_dir(fixture_root())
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
    std::fs::write(&input, serde_json::to_vec(&escalation_input()).unwrap()).unwrap();
    let call_attempt = command(env!("CARGO_BIN_EXE_drama_probe"), dir.path())
        .arg("--config")
        .arg(fixture_root().join("planning.toml"))
        .args(["--call", "--input"])
        .arg(&input)
        .arg("--output")
        .arg(&out)
        .output()
        .unwrap();
    assert!(!call_attempt.status.success());
    assert!(String::from_utf8_lossy(&call_attempt.stderr).contains("--call"));
    assert!(!out.exists());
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
        &fixture_root().join("planning.toml"),
    )
    .unwrap()
    .resolve_checked(fixture_root())
    .unwrap()
    .unwrap();
    let writing = nekos::components::writing::config::file::WritingConfigFile::load(
        &fixture_root().join("writing.toml"),
    )
    .unwrap()
    .draft(fixture_root())
    .unwrap();
    let review = nekos::components::review::config::file::load_review_config(
        &fixture_root().join("review.toml"),
    )
    .unwrap();
    let world_prompts = nekos_tools::WorldInputPrompts {
        writer_contracts: planning.writer_contracts(),
        writer_world_boundary: &writing.world_boundary,
        review_prompts: &review.prompts,
    };
    let empty_worlds = nekos_tools::world_inputs(&context, &state, None, &world_prompts).unwrap();
    assert!(
        !empty_worlds
            .writer
            .contains("## 创作提案审查引用与否决反馈")
    );
    assert!(!empty_worlds.writer.contains("proposal_catalog"));
    assert!(
        !empty_worlds
            .review
            .contains("## 创作提案审查引用与否决反馈")
    );
    assert!(!empty_worlds.review.contains("proposal_catalog"));
    assert!(empty_worlds.continuity_timing.contains("## 本轮计时契约"));
    assert!(!empty_worlds.review.contains("## 本轮计时契约"));

    state.drama.as_mut().unwrap().creative.selected_environment = Some(
        nekos::components::planning::drama::events::SelectedEnvironmentProposal {
            id: "env-1".into(),
            trigger_kind: nekos::components::planning::drama::events::EnvironmentTriggerKind::Entry,
            departure_tier: nekos::components::planning::drama::events::EnvironmentTier::Everyday,
            condition: "微风吹过窗台".into(),
            sensory_details: vec!["风铃轻响".into()],
            source_turn: 1,
        },
    );
    let active_worlds = nekos_tools::world_inputs(&context, &state, None, &world_prompts).unwrap();
    assert!(
        !active_worlds
            .writer
            .contains("## 创作提案审查引用与否决反馈")
    );
    assert!(!active_worlds.writer.contains("proposal_catalog"));
    assert!(
        active_worlds
            .review
            .contains("## 创作提案审查引用与否决反馈")
    );
    assert!(active_worlds.review.contains("proposal_catalog"));
}

fn synthetic_portrait_png(width: u32, height: u32) -> Vec<u8> {
    let w = usize::try_from(width).unwrap();
    let h = usize::try_from(height).unwrap();
    let mut data = vec![0_u8; w * h * 4];
    for y in h / 8..h - h / 40 {
        for x in w * 3 / 8..w * 5 / 8 {
            let i = (y * w + x) * 4;
            data[i..i + 4].copy_from_slice(&[90, 136, 169, 255]);
        }
    }
    let mut buffer = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut buffer, width, height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.set_compression(png::Compression::Fast);
        encoder
            .write_header()
            .unwrap()
            .write_image_data(&data)
            .unwrap();
    }
    buffer
}

fn install_fixture_portraits(dir: &Path) {
    let manifest: Value = serde_json::from_str(include_str!(
        "../../../tests/fixtures/config/assets/characters/v1-internal/manifest.json"
    ))
    .unwrap();
    let width = u32::try_from(manifest["canvas"]["width"].as_u64().unwrap()).unwrap();
    let height = u32::try_from(manifest["canvas"]["height"].as_u64().unwrap()).unwrap();
    let png = synthetic_portrait_png(width, height);
    std::fs::create_dir_all(dir).unwrap();
    for actor in manifest["actors"].as_array().unwrap() {
        let id = actor["id"].as_str().unwrap();
        std::fs::write(dir.join(format!("{id}.png")), &png).unwrap();
    }
}

fn adv_command(
    temp: &Path,
    adv_enabled: bool,
    images_enabled: bool,
    predict: bool,
    direction_mode: &str,
) -> Command {
    static NEXT_ADV: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let seq = NEXT_ADV.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let cmd = command(env!("CARGO_BIN_EXE_adv_probe"), temp);
    let runtime_path = Path::new(
        cmd.get_envs()
            .find_map(|(k, v)| (k == "NEKOS_CONFIG").then_some(v?))
            .unwrap(),
    )
    .to_path_buf();
    let mut runtime: toml::Value =
        toml::from_str(&std::fs::read_to_string(&runtime_path).unwrap()).unwrap();

    // Resolve relative prompt paths in [adv] against fixture_root() since runtime lives in temp.
    let resolve_rel = |slot: &mut toml::Value| {
        let rel = slot.as_str().unwrap().to_owned();
        *slot = fixture_root().join(rel).to_str().unwrap().into();
    };
    resolve_rel(&mut runtime["adv"]["instructions_file"]);
    resolve_rel(&mut runtime["adv"]["protocol_correction_file"]);
    resolve_rel(&mut runtime["adv"]["direction"]["protocol_correction_file"]);
    resolve_rel(&mut runtime["adv"]["images"]["selection_file"]);
    resolve_rel(&mut runtime["adv"]["images"]["instructions_file"]);

    if direction_mode != "disabled" {
        let sprite_dir = temp.join(format!("sprites-{seq}"));
        install_fixture_portraits(&sprite_dir);
        let mut pack: toml::Table =
            toml::from_str(include_str!("../../../tests/fixtures/config/pack.toml")).unwrap();
        // Resolve every relative path against fixture_root() so pack.toml works from temp.
        for key in [
            "notice",
            "scenes",
            "planning_config",
            "writing_config",
            "review_config",
            "options_config",
            "backgrounds",
            "portraits",
            "direction_file",
            "style_file",
            "composition_file",
        ] {
            let rel = pack[key].as_str().unwrap().to_owned();
            pack[key] = fixture_root().join(rel).to_str().unwrap().into();
        }
        pack["portrait_directory"] = sprite_dir.to_str().unwrap().into();
        let pack_path = temp.join(format!("adv-pack-{seq}.toml"));
        std::fs::write(&pack_path, toml::to_string(&pack).unwrap()).unwrap();
        runtime["content"] = pack_path.to_str().unwrap().into();
    }

    // Mutate ADV settings strictly by field path on the isolated offline runtime TOML.
    runtime["adv"]["enabled"] = adv_enabled.into();
    runtime["adv"]["images"]["enabled"] = images_enabled.into();
    runtime["adv"]["images"]["policy"]["predict"] = predict.into();
    runtime["adv"]["direction"]["mode"] = direction_mode.into();
    // Keep image generation bound to codex_app_server's model_context_windows (already merged).
    std::fs::write(&runtime_path, toml::to_string(&runtime).unwrap()).unwrap();
    cmd
}

#[test]
fn adv_probe_help_needs_no_nekos_config() {
    let output = Command::new(env!("CARGO_BIN_EXE_adv_probe"))
        .current_dir(fixture_root())
        .env_remove("NEKOS_CONFIG")
        .arg("--help")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "adv_probe --help failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("--fixture"), "{stdout}");
    assert!(stdout.contains("--output-dir"), "{stdout}");
    assert!(stdout.contains("--export-only"), "{stdout}");
    assert!(stdout.contains("--results"), "{stdout}");
    assert!(stdout.contains("--emit-story"), "{stdout}");
}

#[test]
fn adv_probe_export_only_supports_builtin_open_catalog_direction_and_overrides() {
    let dir = tempfile::tempdir().unwrap();
    let single_fixture = dir.path().join("single.json");
    std::fs::write(
        &single_fixture,
        serde_json::to_vec(&json!({
            "scene": "la-soleil-friday",
            "turns": [{
                "turn": 1,
                "input": "嘉祥：早安",
                "narrative": "[巧克力在客厅里挥手。]\n巧克力：*摇尾巴*早安，主人！"
            }]
        }))
        .unwrap(),
    )
    .unwrap();

    // 1. Built-in selection only (adv.images.enabled = false, direction disabled).
    let out_builtin = dir.path().join("nested/builtin-export");
    let res = adv_command(dir.path(), true, false, false, "disabled")
        .args(["--fixture"])
        .arg(&single_fixture)
        .args(["--output-dir"])
        .arg(&out_builtin)
        .arg("--export-only")
        .output()
        .unwrap();
    assert!(
        res.status.success(),
        "{}",
        String::from_utf8_lossy(&res.stderr)
    );
    assert!(!out_builtin.join("probe.sqlite3").exists());
    assert!(
        out_builtin
            .join("records/1.selection.request.json")
            .is_file()
    );
    assert!(out_builtin.join("records/1.selection.input.json").is_file());
    assert!(
        !out_builtin
            .join("records/1.direction.request.json")
            .exists()
    );
    let sel_req: Value = serde_json::from_slice(
        &std::fs::read(out_builtin.join("records/1.selection.request.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(sel_req["name"], "adv_selection");
    assert_eq!(sel_req["input"]["start"], "living-morning");
    assert!(sel_req["input"].get("locations").is_none());
    assert!(sel_req["schema"]["properties"].get("additions").is_none());

    // 2. Open-catalog + direction required, plus custom --instructions & --direction-instructions.
    let custom_sel = dir.path().join("custom-sel.txt");
    let custom_dir = dir.path().join("custom-dir.txt");
    std::fs::write(&custom_sel, "CUSTOM SELECTION PROMPT").unwrap();
    std::fs::write(&custom_dir, "CUSTOM DIRECTION PROMPT").unwrap();
    let out_full = dir.path().join("full-export");
    let res = adv_command(dir.path(), true, true, true, "required")
        .args(["--fixture"])
        .arg(&single_fixture)
        .args(["--output-dir"])
        .arg(&out_full)
        .arg("--export-only")
        .arg("--instructions")
        .arg(&custom_sel)
        .arg("--direction-instructions")
        .arg(&custom_dir)
        .output()
        .unwrap();
    assert!(
        res.status.success(),
        "{}",
        String::from_utf8_lossy(&res.stderr)
    );
    assert!(!out_full.join("probe.sqlite3").exists());
    let full_sel: Value = serde_json::from_slice(
        &std::fs::read(out_full.join("records/1.selection.request.json")).unwrap(),
    )
    .unwrap();
    let full_dir: Value = serde_json::from_slice(
        &std::fs::read(out_full.join("records/1.direction.request.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(full_sel["instructions"], "CUSTOM SELECTION PROMPT");
    assert_eq!(full_sel["input"]["predict"], true);
    assert!(full_sel["input"].get("locations").is_some());
    assert!(full_sel["schema"]["properties"].get("additions").is_some());
    assert_eq!(full_dir["name"], "adv_direction");
    assert_eq!(full_dir["instructions"], "CUSTOM DIRECTION PROMPT");
    assert!(out_full.join("records/1.direction.input.json").is_file());

    // 3. --no-direction suppresses direction even when mode = "required".
    let out_nodir = dir.path().join("nodir-export");
    let res = adv_command(dir.path(), true, true, false, "required")
        .args(["--fixture"])
        .arg(&single_fixture)
        .args(["--output-dir"])
        .arg(&out_nodir)
        .args(["--export-only", "--no-direction"])
        .output()
        .unwrap();
    assert!(
        res.status.success(),
        "{}",
        String::from_utf8_lossy(&res.stderr)
    );
    assert!(out_nodir.join("records/1.selection.request.json").is_file());
    assert!(!out_nodir.join("records/1.direction.request.json").exists());

    // 4. --direction-instructions fails when direction is disabled via --no-direction.
    let out_bad_dir = dir.path().join("bad-dir-instr");
    let res = adv_command(dir.path(), true, false, false, "required")
        .args(["--fixture"])
        .arg(&single_fixture)
        .args(["--output-dir"])
        .arg(&out_bad_dir)
        .args(["--export-only", "--no-direction"])
        .arg("--direction-instructions")
        .arg(&custom_dir)
        .output()
        .unwrap();
    assert!(!res.status.success());
    assert!(!out_bad_dir.exists());

    // 5. Rejects multi-turn fixture in --export-only without creating output dir.
    let multi_fixture = dir.path().join("multi.json");
    std::fs::write(
        &multi_fixture,
        serde_json::to_vec(&json!({
            "scene": "la-soleil-friday",
            "turns": [
                {"turn": 1, "input": "", "narrative": "[第一轮。]"},
                {"turn": 2, "input": "", "narrative": "[第二轮。]"}
            ]
        }))
        .unwrap(),
    )
    .unwrap();
    let out_multi = dir.path().join("multi-export");
    let res = adv_command(dir.path(), true, false, false, "disabled")
        .args(["--fixture"])
        .arg(&multi_fixture)
        .args(["--output-dir"])
        .arg(&out_multi)
        .arg("--export-only")
        .output()
        .unwrap();
    assert!(!res.status.success());
    assert!(String::from_utf8_lossy(&res.stderr).contains("Timeline"));
    assert!(!out_multi.exists());
}

#[test]
fn adv_probe_results_offline_multiturn_replay_jobs_story_and_drift_rejection() {
    let dir = tempfile::tempdir().unwrap();
    let catalog = nekos::components::adv::Catalog::load(
        &fixture_root().join("assets/backgrounds/manifest.json"),
        &fixture_root().join("assets/characters/v1-internal/manifest.json"),
        "fixture",
        "Offline fixture",
    )
    .unwrap();
    let multi_fixture_value = json!({
        "title": "La Soleil 离线回放",
        "scene": "la-soleil-friday",
        "turns": [
            {
                "turn": 1,
                "input": "嘉祥：早安",
                "narrative": "[巧克力从门口探头看进来。]\n巧克力：*摇尾巴*早安，主人！"
            },
            {
                "turn": 2,
                "input": "嘉祥：去店里看看吧",
                "narrative": "[两人走到点心店柜台前。]\n巧克力：*点头*今天也要加油！"
            }
        ]
    });
    let fixture_path = dir.path().join("multi-story.json");
    std::fs::write(
        &fixture_path,
        serde_json::to_vec_pretty(&multi_fixture_value).unwrap(),
    )
    .unwrap();
    let checked_fixture =
        serde_json::from_value::<nekos_tools::adv::AdvFixture>(multi_fixture_value.clone())
            .unwrap()
            .check(&catalog, "嘉祥", true)
            .unwrap();

    // Helper: construct exact production recorded inputs + outputs for a 2-turn sequence.
    let build_records = |records_dir: &Path,
                         with_painting: bool,
                         with_direction: bool,
                         t1_sel: Value,
                         t2_sel: Value,
                         t1_dir: Option<Value>,
                         t2_dir: Option<Value>| {
        std::fs::create_dir_all(records_dir).unwrap();
        let repair = nekos::components::adv::Repair::new(
            std::num::NonZeroUsize::new(1).unwrap(),
            "fix".into(),
        )
        .check()
        .unwrap();
        let mut settings = nekos::components::adv::Settings::new("select".into(), repair);
        if with_painting {
            let mut raw: toml::Value =
                toml::from_str(include_str!("../../../tests/fixtures/config/runtime.toml"))
                    .unwrap();
            *raw["adv"]["images"]["policy"].get_mut("predict").unwrap() = true.into();
            let policy: nekos::components::adv::Policy =
                raw["adv"]["images"]["policy"].clone().try_into().unwrap();
            let painting = nekos::components::adv::Painting::new(
                "fixture-analysis".into(),
                "medium".into(),
                "paint".into(),
                policy.check().unwrap(),
            )
            .check()
            .unwrap();
            settings = settings.with_painting(painting);
        }
        let mut binding = settings.bind(()).unwrap();
        if with_direction {
            let sp = tempfile::tempdir().unwrap();
            install_fixture_portraits(sp.path());
            let portraits = std::sync::Arc::new(
                nekos::components::adv::Portraits::read(
                    &catalog,
                    sp.path(),
                    nekos::components::adv::Installation::Required,
                )
                .unwrap()
                .unwrap(),
            );
            let dir_repair = nekos::components::adv::Repair::new(
                std::num::NonZeroUsize::new(1).unwrap(),
                "fix".into(),
            )
            .check()
            .unwrap();
            binding = binding
                .with_direction(
                    std::num::NonZeroUsize::new(2).unwrap(),
                    (),
                    "direct".into(),
                    dir_repair,
                    portraits,
                )
                .unwrap();
        }
        let mut session = nekos_tools::adv::AdvSession::new(catalog.clone(), &checked_fixture);
        let outputs = [(t1_sel, t1_dir), (t2_sel, t2_dir)];
        for (turn, (sel_val, dir_val)) in checked_fixture.turns().iter().zip(outputs) {
            let req_id = format!("r-{}", turn.turn());
            let att_id = format!("a-{}", turn.turn());
            let prepared = session
                .prepare_turn(turn, &req_id, &att_id, &binding)
                .unwrap();
            let (_, sel_input) =
                nekos_tools::adv::RequestArtifact::from_request(&prepared.selection_request)
                    .unwrap();
            std::fs::write(
                records_dir.join(format!("{}.selection.input.json", turn.turn())),
                serde_json::to_vec_pretty(&sel_input).unwrap(),
            )
            .unwrap();
            std::fs::write(
                records_dir.join(format!("{}.selection.output.json", turn.turn())),
                serde_json::to_vec_pretty(&json!({"value": sel_val})).unwrap(),
            )
            .unwrap();
            let mut sel_proto = nekos::components::adv::Protocol::selection(
                prepared.selection,
                prepared.selection_request,
                binding.repair(),
            );
            let nekos::components::adv::Decision::Background(mut track, _) =
                sel_proto.accept(&sel_val).unwrap()
            else {
                panic!();
            };
            if let (Some((direction, dir_req)), Some(dir_val)) = (prepared.direction, dir_val) {
                let (_, dir_input) =
                    nekos_tools::adv::RequestArtifact::from_request(&dir_req).unwrap();
                std::fs::write(
                    records_dir.join(format!("{}.direction.input.json", turn.turn())),
                    serde_json::to_vec_pretty(&dir_input).unwrap(),
                )
                .unwrap();
                std::fs::write(
                    records_dir.join(format!("{}.direction.output.json", turn.turn())),
                    serde_json::to_vec_pretty(&json!({"value": dir_val})).unwrap(),
                )
                .unwrap();
                let mut dir_proto = nekos::components::adv::Protocol::direction(
                    direction,
                    dir_req,
                    binding.direction().unwrap().repair(),
                );
                let nekos::components::adv::Decision::Foreground(directed) =
                    dir_proto.accept(&dir_val).unwrap()
                else {
                    panic!();
                };
                directed.apply(&mut track);
            }
            session.commit_turn(turn, track).unwrap();
        }
    };

    // 1. Built-in multi-turn offline replay (no painting, no direction).
    let builtin_src = dir.path().join("src-builtin/records");
    build_records(
        &builtin_src,
        false,
        false,
        json!({"changes": [{"page": 2, "background": "living-dawn", "narrative": "continuous"}]}),
        json!({"changes": [{"page": 2, "background": "shop-day", "narrative": "travel"}]}),
        None,
        None,
    );
    let builtin_out = dir.path().join("out-builtin");
    let res = adv_command(dir.path(), true, false, false, "disabled")
        .arg("--fixture")
        .arg(&fixture_path)
        .arg("--output-dir")
        .arg(&builtin_out)
        .arg("--results")
        .arg(&builtin_src)
        .output()
        .unwrap();
    assert!(
        res.status.success(),
        "{}",
        String::from_utf8_lossy(&res.stderr)
    );
    assert!(!builtin_out.join("probe.sqlite3").exists());
    assert!(!builtin_out.join("jobs.json").exists());
    let summary: Value =
        serde_json::from_slice(&std::fs::read(builtin_out.join("summary.json")).unwrap()).unwrap();
    assert_eq!(summary.as_array().unwrap().len(), 2);
    assert_eq!(summary[0]["turn"], 1);
    assert_eq!(summary[1]["turn"], 2);
    assert_eq!(summary[1]["track"]["start"], "living-dawn");
    assert_eq!(summary[0]["track"]["transitions"][1], "gradual");
    assert_eq!(summary[1]["track"]["transitions"][1], "travel");

    // 2. Open-catalog scenery + portrait direction + expressions + --emit-story (passing run root).
    let full_run_root = dir.path().join("src-full");
    build_records(
        &full_run_root.join("records"),
        true,
        true,
        json!({
            "changes": [{"page": 2, "background": "local-porch", "narrative": "continuous"}],
            "additions": [
                {
                    "id": "local-porch",
                    "title": "玄关",
                    "mode": "new_place",
                    "reference": null,
                    "space": "铺着浅色木板的玄关过道",
                    "condition": "清晨"
                },
                {
                    "id": "local-street",
                    "title": "石板路",
                    "mode": "new_place",
                    "reference": null,
                    "space": "店门口安静的石板小街",
                    "condition": "早晨"
                }
            ],
            "predictions": ["local-street"]
        }),
        json!({
            "changes": [{"page": 2, "background": "shop-day", "narrative": "continuous"}],
            "additions": [],
            "predictions": []
        }),
        Some(json!({
            "actions":[], "moves":[{"p":2,"op":"enter","who":"巧克力","side":"auto","to":null,"evidence":"巧克力"}],"shots":[{"p":2,"cast":["巧克力"]}],
            "expressions": [{"p": 3, "who": "巧克力", "target": "smile", "eye": null, "phrase": "主人"}]
        })),
        Some(json!({
            "moves":[], "shots": [],"actions":[{"p": 3, "op": "lift", "who": "巧克力"}],
            "expressions": [{"p": 3, "who": "巧克力", "target": "surprise", "eye": "circle_eyes", "phrase": "加油"}]
        })),
    );
    let full_out = dir.path().join("out-full");
    let res = adv_command(dir.path(), true, true, true, "required")
        .arg("--fixture")
        .arg(&fixture_path)
        .arg("--output-dir")
        .arg(&full_out)
        .arg("--results")
        .arg(&full_run_root)
        .arg("--emit-story")
        .output()
        .unwrap();
    assert!(
        res.status.success(),
        "{}",
        String::from_utf8_lossy(&res.stderr)
    );
    assert!(!full_out.join("probe.sqlite3").exists());
    let jobs: Value =
        serde_json::from_slice(&std::fs::read(full_out.join("jobs.json")).unwrap()).unwrap();
    let jobs_arr = jobs.as_array().unwrap();
    // Turn 1 emits local-porch (arrived) + local-street (predicted); turn 2 page 1 stays on
    // local-porch before switching to shop-day on page 2, reusing the same asset UUID.
    assert_eq!(jobs_arr.len(), 3);
    let t1_porch = jobs_arr
        .iter()
        .find(|j| j["turn"] == 1 && j["title"] == "玄关" && j["predicted"] == false)
        .unwrap();
    let t2_porch = jobs_arr
        .iter()
        .find(|j| j["turn"] == 2 && j["title"] == "玄关" && j["predicted"] == false)
        .unwrap();
    assert_eq!(t1_porch["id"], t2_porch["id"]);
    assert!(
        jobs_arr
            .iter()
            .any(|j| j["turn"] == 1 && j["title"] == "石板路" && j["predicted"] == true)
    );
    assert!(
        jobs_arr[0]["prompt"]
            .as_str()
            .unwrap()
            .contains("new_place")
    );
    assert!(
        jobs_arr[0]["image_url"]
            .as_str()
            .unwrap()
            .starts_with("/api/adv/")
    );

    let story: Value =
        serde_json::from_slice(&std::fs::read(full_out.join("story.json")).unwrap()).unwrap();
    assert_eq!(story["title"], "La Soleil 离线回放");
    let pages = story["pages"].as_array().unwrap();
    assert_eq!(pages.len(), 6);
    assert_eq!(pages[0]["background"], "./assets/living-morning.png");
    assert_eq!(pages[1]["background"], Value::Null); // ungenerated custom local-porch
    assert_eq!(pages[1]["transition"], Value::Null);
    assert_eq!(pages[4]["transition"], Value::Null); // no source image in this export
    assert_eq!(pages[4]["background"], "./assets/shop-day.png");
    assert_eq!(pages[2]["actors"][0]["src"], "./assets/actor-chocola.png");
    assert_eq!(
        pages[5]["actors"][0]["expression"],
        json!({"initial": "smile", "initial_eye": null, "after": [{"phrase": "加油", "target": "surprise", "eye": "circle_eyes"}]})
    );
    assert!(full_out.join("assets/living-morning.png").is_file());
    assert!(full_out.join("assets/shop-day.png").is_file());
    assert!(full_out.join("assets/actor-chocola.png").is_file());

    // 3. Input drift rejection (mutating recorded selection input fails without creating output).
    let drifted = dir.path().join("src-drifted/records");
    std::fs::create_dir_all(&drifted).unwrap();
    for entry in std::fs::read_dir(&builtin_src).unwrap() {
        let entry = entry.unwrap();
        std::fs::copy(entry.path(), drifted.join(entry.file_name())).unwrap();
    }
    let mut bad_input: Value =
        serde_json::from_slice(&std::fs::read(drifted.join("1.selection.input.json")).unwrap())
            .unwrap();
    bad_input["start"] = json!("shop-day");
    std::fs::write(
        drifted.join("1.selection.input.json"),
        serde_json::to_vec(&bad_input).unwrap(),
    )
    .unwrap();
    let drift_out = dir.path().join("out-drift");
    let res = adv_command(dir.path(), true, false, false, "disabled")
        .arg("--fixture")
        .arg(&fixture_path)
        .arg("--output-dir")
        .arg(&drift_out)
        .arg("--results")
        .arg(&drifted)
        .output()
        .unwrap();
    assert!(!res.status.success());
    assert!(String::from_utf8_lossy(&res.stderr).contains("drift"));
    assert!(!drift_out.exists());

    // 4. Invalid background in recorded selection output fails explicitly.
    let bad_bg_dir = dir.path().join("src-bad-bg/records");
    std::fs::create_dir_all(&bad_bg_dir).unwrap();
    for entry in std::fs::read_dir(&builtin_src).unwrap() {
        let entry = entry.unwrap();
        std::fs::copy(entry.path(), bad_bg_dir.join(entry.file_name())).unwrap();
    }
    std::fs::write(
        bad_bg_dir.join("1.selection.output.json"),
        serde_json::to_vec(
            &json!({"value": {"changes": [{"page": 2, "background": "nonexistent-bg", "narrative": "continuous"}]}}),
        )
        .unwrap(),
    )
    .unwrap();
    let bad_bg_out = dir.path().join("out-bad-bg");
    let res = adv_command(dir.path(), true, false, false, "disabled")
        .arg("--fixture")
        .arg(&fixture_path)
        .arg("--output-dir")
        .arg(&bad_bg_out)
        .arg("--results")
        .arg(&bad_bg_dir)
        .output()
        .unwrap();
    assert!(!res.status.success());
    assert!(!bad_bg_out.exists());

    // 5. Invalid expression in recorded direction output fails explicitly.
    let bad_expr_dir = dir.path().join("src-bad-expr/records");
    std::fs::create_dir_all(&bad_expr_dir).unwrap();
    for entry in std::fs::read_dir(full_run_root.join("records")).unwrap() {
        let entry = entry.unwrap();
        std::fs::copy(entry.path(), bad_expr_dir.join(entry.file_name())).unwrap();
    }
    std::fs::write(
        bad_expr_dir.join("1.direction.output.json"),
        serde_json::to_vec(&json!({
            "value": {
                "actions":[], "moves":[{"p":2,"op":"enter","who":"巧克力","side":"auto","to":null,"evidence":"巧克力"}],"shots":[{"p":2,"cast":["巧克力"]}],
                "expressions": [{"p": 3, "who": "巧克力", "target": "not_an_expression", "eye": null, "phrase": null}]
            }
        }))
        .unwrap(),
    )
    .unwrap();
    let bad_expr_out = dir.path().join("out-bad-expr");
    let res = adv_command(dir.path(), true, true, true, "required")
        .arg("--fixture")
        .arg(&fixture_path)
        .arg("--output-dir")
        .arg(&bad_expr_out)
        .arg("--results")
        .arg(&bad_expr_dir)
        .output()
        .unwrap();
    assert!(!res.status.success());
    assert!(!bad_expr_out.exists());
}

#[test]
fn adv_probe_rejects_existing_output_dir_partial_overrides_and_disabled_adv() {
    let dir = tempfile::tempdir().unwrap();
    let fixture_path = dir.path().join("fixture.json");
    std::fs::write(
        &fixture_path,
        serde_json::to_vec(&json!({
            "scene": "la-soleil-friday",
            "turns": [{"turn": 1, "input": "", "narrative": "[清晨的客厅。]"}]
        }))
        .unwrap(),
    )
    .unwrap();

    // 1. Existing --output-dir is rejected without modifying its sentinel file.
    let existing = dir.path().join("already-exists");
    std::fs::create_dir_all(&existing).unwrap();
    let sentinel = existing.join("keep.txt");
    std::fs::write(&sentinel, "precious").unwrap();
    let res = adv_command(dir.path(), true, false, false, "disabled")
        .arg("--fixture")
        .arg(&fixture_path)
        .arg("--output-dir")
        .arg(&existing)
        .arg("--export-only")
        .output()
        .unwrap();
    assert!(!res.status.success());
    assert!(String::from_utf8_lossy(&res.stderr).contains("already exists"));
    assert_eq!(std::fs::read_to_string(&sentinel).unwrap(), "precious");

    // 2. Partial client overrides, offline-incompatible flags, and direction overrides when disabled.
    let dummy_results = dir.path().join("dummy-results");
    std::fs::create_dir_all(&dummy_results).unwrap();
    let dummy_results_arg = dummy_results.to_str().unwrap().to_owned();
    let dummy_prompt = dir.path().join("dummy-prompt.txt");
    std::fs::write(&dummy_prompt, "OVERRIDE PROMPT").unwrap();
    let dummy_prompt_arg = dummy_prompt.to_str().unwrap().to_owned();
    for (idx, extra_args) in [
        vec!["--backend", "antigravity"],
        vec!["--backend", "antigravity", "--model", "fixture-secondary"],
        vec![
            "--direction-backend",
            "codex-app-server",
            "--direction-effort",
            "low",
        ],
        vec![
            "--export-only",
            "--backend",
            "antigravity",
            "--model",
            "fixture-secondary",
            "--effort",
            "low",
        ],
        vec![
            "--results",
            dummy_results_arg.as_str(),
            "--backend",
            "antigravity",
            "--model",
            "fixture-secondary",
            "--effort",
            "low",
        ],
        vec![
            "--direction-backend",
            "antigravity",
            "--direction-model",
            "fixture-secondary",
            "--direction-effort",
            "low",
        ],
        vec!["--export-only", "--no-repair"],
        vec!["--results", dummy_results_arg.as_str(), "--no-repair"],
        vec![
            "--results",
            dummy_results_arg.as_str(),
            "--instructions",
            dummy_prompt_arg.as_str(),
        ],
        vec![
            "--results",
            dummy_results_arg.as_str(),
            "--direction-instructions",
            dummy_prompt_arg.as_str(),
        ],
    ]
    .into_iter()
    .enumerate()
    {
        let out = dir.path().join(format!("partial-{idx}"));
        let res = adv_command(dir.path(), true, false, false, "disabled")
            .arg("--fixture")
            .arg(&fixture_path)
            .arg("--output-dir")
            .arg(&out)
            .args(&extra_args)
            .output()
            .unwrap();
        assert!(!res.status.success(), "expected failure for {extra_args:?}");
        assert!(!out.exists());
    }

    // 3. --emit-story requires non-blank fixture title.
    let no_title_out = dir.path().join("no-title-story");
    let res = adv_command(dir.path(), true, false, false, "disabled")
        .arg("--fixture")
        .arg(&fixture_path)
        .arg("--output-dir")
        .arg(&no_title_out)
        .arg("--results")
        .arg(&dummy_results)
        .arg("--emit-story")
        .output()
        .unwrap();
    assert!(!res.status.success());
    assert!(String::from_utf8_lossy(&res.stderr).contains("title"));
    assert!(!no_title_out.exists());

    // 4. Disabled [adv] in NEKOS_CONFIG is rejected explicitly.
    let disabled_out = dir.path().join("disabled-adv-out");
    let res = adv_command(dir.path(), false, false, false, "disabled")
        .arg("--fixture")
        .arg(&fixture_path)
        .arg("--output-dir")
        .arg(&disabled_out)
        .arg("--export-only")
        .output()
        .unwrap();
    assert!(!res.status.success());
    assert!(String::from_utf8_lossy(&res.stderr).contains("ADV is disabled"));
    assert!(!disabled_out.exists());
}
