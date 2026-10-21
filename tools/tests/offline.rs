//! Exercise export and decoding paths with missing provider binaries: these tests cannot call a model.
use nekos::{
    components::planning::designer::{DesignerPhase, designer_request, validate_designer_output},
    domain::world::WorldState,
};
use serde_json::{Value, json};
use std::{
    io::Write,
    path::Path,
    process::{Command, Stdio},
};
fn root() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap()
}
fn opening_input() -> nekos::components::planning::designer::DesignerInput {
    serde_json::from_str(include_str!(
        "../../tests/fixtures/drama-opening-input.json"
    ))
    .unwrap()
}
fn command(binary: &str) -> Command {
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let mut command = Command::new(binary);
    command.current_dir(root());
    let directory = root().join("worklog/offline-tool-tests");
    std::fs::create_dir_all(&directory).unwrap();
    let path = directory.join(format!(
        "runtime-{}-{}.toml",
        std::process::id(),
        NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    let source = include_str!("../../runtime.toml")
        .replace(
            "prompt_config = \"prompts.toml\"",
            &format!(
                "prompt_config = {}",
                serde_json::to_string(root().join("prompts.toml").to_str().unwrap()).unwrap()
            ),
        )
        .replace("bin = \"agy\"", "bin = \"/nonexistent/nekos-offline-agy\"")
        .replace(
            "bin = \"codex\"",
            "bin = \"/nonexistent/nekos-offline-codex\"",
        )
        .replace(
            "bin = \"claude\"",
            "bin = \"/nonexistent/nekos-offline-claude\"",
        );
    std::fs::write(&path, source).unwrap();
    command.env("NEKOS_CONFIG", path);
    command.env("NEKOS_ANTIGRAVITY_BIN", "/nonexistent/nekos-offline-agy");
    command.env("NEKOS_CODEX_BIN", "/nonexistent/nekos-offline-codex");
    command
}
#[test]
fn designer_export_and_candidate_count_pair_need_no_backend() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("input.json");
    let out = dir.path().join("request.json");
    std::fs::write(&input, serde_json::to_vec(&opening_input()).unwrap()).unwrap();
    let result = command(env!("CARGO_BIN_EXE_drama_probe"))
        .arg("--config")
        .arg(root().join("prompts.toml"))
        .args(["--phase", "opening", "--input"])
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
    assert_eq!(artifact["input"]["phase"], "opening");
    std::fs::write(
        dir.path().join("latency-cases.json"),
        serde_json::to_vec(&json!([{"key":"beach","input":opening_input()}])).unwrap(),
    )
    .unwrap();
    let result = command(env!("CARGO_BIN_EXE_opening_latency_probe"))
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
    assert_eq!(one["instructions"], five["instructions"]);
    assert_eq!(one["schema"], five["schema"]);
    assert_eq!(one["input"]["candidate_count"], 1);
    assert_eq!(five["input"]["candidate_count"], 5);
}
#[test]
fn designer_semantics_reject_wrong_counts_and_filter_offscreen_actors() {
    let mut config = nekos::domain::drama::events::CreativePlanningConfig::default();
    config.opening.candidate_count = 1;
    let request =
        designer_request(DesignerPhase::Opening, &config, "嘉祥", &opening_input()).unwrap();
    let mut candidate = json!({"beginning":"巧克力邀请香草一起挖沙。","new_details":[],"actors":["巧克力","香草"],"selection_actors":["巧克力"],"unresolved":"香草是否一起挖沙"});
    assert_eq!(
        validate_designer_output(
            &opening_input().check(DesignerPhase::Opening).unwrap(),
            config.opening.candidate_count,
            request
                .check_output(json!({"candidates":[candidate.clone()]}))
                .unwrap()
        )
        .unwrap()["valid_indices"],
        json!([0])
    );
    assert!(
        validate_designer_output(
            &opening_input().check(DesignerPhase::Opening).unwrap(),
            config.opening.candidate_count,
            request
                .check_output(json!({"candidates":[candidate.clone(),candidate.clone()]}))
                .unwrap()
        )
        .is_err()
    );
    candidate["actors"] = json!(["巧克力", "不在场的人"]);
    assert_eq!(
        validate_designer_output(
            &opening_input().check(DesignerPhase::Opening).unwrap(),
            config.opening.candidate_count,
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
    let result = command(env!("CARGO_BIN_EXE_persona_probe"))
        .arg("--config")
        .arg(root().join("prompts.toml"))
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
    let input: Value =
        serde_json::from_slice(&std::fs::read(dir.path().join("input.json")).unwrap()).unwrap();
    let schema: Value =
        serde_json::from_slice(&std::fs::read(dir.path().join("schema.json")).unwrap()).unwrap();
    assert_eq!(input["phase"], "drama_persona");
    assert!(schema["properties"].get("appearances").is_some());
    assert!(schema["properties"].get("characterizations").is_none());
}
fn dump(row: &Value) -> std::process::Output {
    let mut child = command(env!("CARGO_BIN_EXE_brief_dump"))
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
    let result = dump(&json!({"key":"empty","turn":1,"world":WorldState::default()}));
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
fn writer_export_keeps_fork_root_and_strips_committed_thought_signatures() {
    use nekos::{
        contracts::persistence::{ArchivedTurn, Session},
        domain::{
            background::BackgroundUpdate,
            turns::{CommittedContext, TranscriptTurn},
        },
        inference::types::ModelContent,
    };
    let dir = tempfile::tempdir().unwrap();
    let context = CommittedContext {
        session: Session {
            id: "fork".into(),
            player_character: "嘉祥".into(),
            scene_id: None,
            parent_session_id: Some("root".into()),
            parent_session_last_turn_id: Some("turn-1".into()),
            last_turn_id: Some("turn-1".into()),
            context_revision: 1,
        },
        current_time: "2026-10-04T10:00:00Z".into(),
        scene_context: "两人在店里".into(),
        character_canon: String::new(),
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
    fixture["root_session_id"] = "root".into();
    fixture["current_input"] = "继续".into();
    fixture["world"] = serde_json::to_value(WorldState::default()).unwrap();
    fixture["background"] = serde_json::to_value(BackgroundUpdate {
        target_time: "2026-10-04T10:00:00Z".into(),
        foreground: vec!["巧克力".into()],
        updates: vec![],
        visible: vec![],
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
    let result = command(env!("CARGO_BIN_EXE_writer_draft_probe"))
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
    assert_eq!(request["boundary"], "root:turn-1");
    assert_eq!(
        request["authority"]["committed_turn_ids"],
        json!(["turn-1"])
    );
    assert!(raw.contains("巧克力：欢迎回来。"));
    assert!(!raw.contains("old-signature-secret"));
    assert!(!dir.path().join("probe.sqlite3").exists());
}
