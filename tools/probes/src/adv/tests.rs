use super::*;
use nekos::components::adv::{Installation, Policy, Repair, Settings};
use nekos::config::BackendKind;
use nekos_inference::types::ModelMetrics;
use serde_json::json;
use std::num::NonZeroUsize;

fn fixture_config_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/config")
}

fn test_catalog() -> Arc<Catalog> {
    let root = fixture_config_root();
    Catalog::load(
        &root.join("assets/backgrounds/manifest.json"),
        &root.join("assets/characters/v1-internal/manifest.json"),
        "fixture",
        "Offline fixture",
    )
    .unwrap()
}

fn synthetic_rgba_png(width: u32, height: u32) -> Vec<u8> {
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

fn install_test_portraits(dir: &Path, catalog: &Catalog) -> Arc<Portraits> {
    let layout = serde_json::to_value(catalog.portrait_layout()).unwrap();
    let width = u32::try_from(layout["canvas"]["width"].as_u64().unwrap()).unwrap();
    let height = u32::try_from(layout["canvas"]["height"].as_u64().unwrap()).unwrap();
    let png = synthetic_rgba_png(width, height);
    std::fs::create_dir_all(dir).unwrap();
    for actor in layout["actors"].as_array().unwrap() {
        let id = actor["id"].as_str().unwrap();
        std::fs::write(dir.join(format!("{id}.png")), &png).unwrap();
    }
    Arc::new(
        Portraits::read(catalog, dir, Installation::Required)
            .unwrap()
            .unwrap(),
    )
}

fn test_painting() -> Painting<AdvChecked> {
    let raw: toml::Value = toml::from_str(include_str!(
        "../../../../tests/fixtures/config/runtime.toml"
    ))
    .unwrap();
    let policy: Policy = raw["adv"]["images"]["policy"].clone().try_into().unwrap();
    Painting::new(
        "fixture-analysis".into(),
        "medium".into(),
        "paint empty scene".into(),
        policy.check().unwrap(),
    )
    .check()
    .unwrap()
}

fn test_binding(with_painting: bool, portraits: Option<Arc<Portraits>>) -> Binding<()> {
    let repair = Repair::new(NonZeroUsize::new(2).unwrap(), "fix selection".into())
        .check()
        .unwrap();
    let mut settings = Settings::new("select backgrounds".into(), repair);
    if with_painting {
        settings = settings.with_painting(test_painting());
    }
    let mut binding = settings.bind(()).unwrap();
    if let Some(portraits) = portraits {
        let dir_repair = Repair::new(NonZeroUsize::new(2).unwrap(), "fix direction".into())
            .check()
            .unwrap();
        binding = binding
            .with_direction(
                std::num::NonZeroUsize::new(2).unwrap(),
                (),
                "direct cast".into(),
                dir_repair,
                portraits,
            )
            .unwrap();
    }
    binding
}

fn valid_fixture_json() -> Value {
    json!({
        "title": "清晨客厅",
        "scene": "la-soleil-friday",
        "turns": [
            {
                "turn": 1,
                "input": "嘉祥：早安",
                "narrative": "[巧克力在客厅里转过身来。]\n巧克力：*摇尾巴*早安，主人！"
            }
        ]
    })
}

fn sample_usage(input: u64, output: u64) -> Usage {
    Usage {
        input_tokens: input,
        cached_input_tokens: 0,
        cache_write_input_tokens: 0,
        output_tokens: output,
        visible_output_tokens: output,
        reasoning_tokens: 0,
        total_tokens: input + output,
    }
}

#[test]
fn fixture_boundary_enforces_schema_catalog_turns_and_draft_rules() {
    let catalog = test_catalog();

    // Unknown top-level and turn fields are rejected by serde(deny_unknown_fields).
    let mut extra_top = valid_fixture_json();
    extra_top["extra"] = json!(true);
    assert!(serde_json::from_value::<AdvFixture>(extra_top).is_err());

    let mut extra_turn = valid_fixture_json();
    extra_turn["turns"][0]["extra"] = json!("nope");
    assert!(serde_json::from_value::<AdvFixture>(extra_turn).is_err());

    // Valid fixture defaults viewpoint to runtime player_character.
    let checked = serde_json::from_value::<AdvFixture>(valid_fixture_json())
        .unwrap()
        .check(&catalog, "嘉祥", true)
        .unwrap();
    assert_eq!(checked.title(), Some("清晨客厅"));
    assert_eq!(checked.scene(), "la-soleil-friday");
    assert_eq!(checked.viewpoint(), "嘉祥");
    assert_eq!(checked.turns().len(), 1);

    // Optional title may be omitted when require_title is false, but required when true.
    let mut no_title = valid_fixture_json();
    no_title.as_object_mut().unwrap().remove("title");
    assert!(
        serde_json::from_value::<AdvFixture>(no_title.clone())
            .unwrap()
            .check(&catalog, "嘉祥", false)
            .is_ok()
    );
    assert!(
        serde_json::from_value::<AdvFixture>(no_title)
            .unwrap()
            .check(&catalog, "嘉祥", true)
            .is_err()
    );

    // Validation failures for blank fields, unbound scenes, bad turn order, and player speech.
    for (case, mutate) in [
        (
            "blank title",
            Box::new(|v: &mut Value| v["title"] = json!("   ")) as Box<dyn Fn(&mut Value)>,
        ),
        (
            "blank scene",
            Box::new(|v: &mut Value| v["scene"] = json!(" ")),
        ),
        (
            "unbound scene",
            Box::new(|v: &mut Value| v["scene"] = json!("unknown-scene")),
        ),
        (
            "blank viewpoint",
            Box::new(|v: &mut Value| v["viewpoint"] = json!("  ")),
        ),
        (
            "empty turns",
            Box::new(|v: &mut Value| v["turns"] = json!([])),
        ),
        (
            "zero turn",
            Box::new(|v: &mut Value| v["turns"][0]["turn"] = json!(0)),
        ),
        (
            "non-increasing turns",
            Box::new(|v: &mut Value| {
                v["turns"] = json!([
                    {"turn": 2, "input": "", "narrative": "[第一段]"},
                    {"turn": 2, "input": "", "narrative": "[第二段]"}
                ]);
            }),
        ),
        (
            "blank narrative",
            Box::new(|v: &mut Value| v["turns"][0]["narrative"] = json!("  \n  ")),
        ),
        (
            "bom-only narrative",
            Box::new(|v: &mut Value| v["turns"][0]["narrative"] = json!("\u{feff}")),
        ),
        (
            "player dialogue in narrative",
            Box::new(|v: &mut Value| v["turns"][0]["narrative"] = json!("嘉祥：不应替主控说话。")),
        ),
    ] {
        let mut raw = valid_fixture_json();
        mutate(&mut raw);
        let parsed = serde_json::from_value::<AdvFixture>(raw).unwrap();
        assert!(parsed.check(&catalog, "嘉祥", false).is_err(), "{case}");
    }

    // Blank default viewpoint rejected when fixture omits viewpoint.
    assert!(
        serde_json::from_value::<AdvFixture>(valid_fixture_json())
            .unwrap()
            .check(&catalog, "  ", false)
            .is_err()
    );
}

#[test]
fn recorded_artifacts_enforce_strict_schema_and_round_trip() {
    let metrics = RecordedMetrics::from(&ModelMetrics::default());
    let output = RecordedOutput {
        value: json!({"changes": []}),
        usage: Some(sample_usage(12, 4)),
        metrics: Some(metrics.clone()),
        repairs: Some(vec![RepairRecord {
            round: 1,
            scope: RecordedScope::Expressions,
            error: "bad expression".into(),
            rejected_output: json!({"actions":[], "moves":[], "shots": [], "expressions": []}),
            usage: Some(sample_usage(5, 2)),
            metrics: Some(metrics),
        }]),
    };

    let serialized = serde_json::to_value(&output).unwrap();
    let decoded: RecordedOutput = serde_json::from_value(serialized.clone()).unwrap();
    assert_eq!(decoded, output);

    let mut extra_output = serialized.clone();
    extra_output["unexpected"] = json!(true);
    assert!(serde_json::from_value::<RecordedOutput>(extra_output).is_err());

    let mut extra_metrics = serialized.clone();
    extra_metrics["metrics"]["unexpected"] = json!(1);
    assert!(serde_json::from_value::<RecordedOutput>(extra_metrics).is_err());

    let mut extra_repair = serialized.clone();
    extra_repair["repairs"][0]["unexpected"] = json!("nope");
    assert!(serde_json::from_value::<RecordedOutput>(extra_repair).is_err());

    let mut bad_scope = serialized;
    bad_scope["repairs"][0]["scope"] = json!("unknown_scope");
    assert!(serde_json::from_value::<RecordedOutput>(bad_scope).is_err());

    let req = json!({
        "name": "adv_selection",
        "instructions": "select",
        "input": {},
        "schema": {},
        "unexpected": true
    });
    assert!(serde_json::from_value::<RequestArtifact>(req).is_err());
}

#[test]
fn client_override_requires_all_three_non_blank_arguments() {
    assert_eq!(ClientOverride::parse("", None, None, None).unwrap(), None);
    let ok = ClientOverride::parse(
        "",
        Some(BackendKind::Antigravity),
        Some("fixture-secondary".into()),
        Some("low".into()),
    )
    .unwrap()
    .unwrap();
    assert_eq!(ok.backend, BackendKind::Antigravity);
    assert_eq!(ok.model, "fixture-secondary");
    assert_eq!(ok.effort, "low");

    for (backend, model, effort) in [
        (Some(BackendKind::Antigravity), None, None),
        (Some(BackendKind::Antigravity), Some("m".into()), None),
        (Some(BackendKind::Antigravity), None, Some("low".into())),
        (None, Some("m".into()), Some("low".into())),
        (None, Some("m".into()), None),
        (None, None, Some("low".into())),
        (
            Some(BackendKind::Antigravity),
            Some(" ".into()),
            Some("low".into()),
        ),
        (
            Some(BackendKind::Antigravity),
            Some("m".into()),
            Some(String::new()),
        ),
    ] {
        assert!(ClientOverride::parse("direction-", backend, model, effort).is_err());
    }
}

#[tokio::test]
async fn drive_protocol_handles_repairs_no_repair_budget_and_locked_shots_replayability() {
    let catalog = test_catalog();
    let dir = tempfile::tempdir().unwrap();
    let portraits = install_test_portraits(dir.path(), &catalog);
    let binding = test_binding(false, Some(portraits));
    let fixture = serde_json::from_value::<AdvFixture>(valid_fixture_json())
        .unwrap()
        .check(&catalog, "嘉祥", true)
        .unwrap();
    let session = AdvSession::new(catalog.clone(), &fixture);
    let turn = &fixture.turns()[0];

    // 1. --no-repair fails immediately on round 0 without making a second call.
    let prepared = session
        .prepare_turn(turn, "req-1", "att-1", &binding)
        .unwrap();
    let protocol = Protocol::selection(
        prepared.selection,
        prepared.selection_request,
        binding.repair(),
    );
    let mut calls = 0usize;
    let err = drive_protocol(protocol, false, |_req| {
        calls += 1;
        async {
            Ok(ModelOutput {
                value: json!({"changes": [{"page": 99, "background": "shop-day", "narrative": "continuous"}]}),
                usage: sample_usage(10, 5),
                metrics: ModelMetrics::default(),
                input: None,
                context: (),
            })
        }
    })
    .await
    .err()
    .unwrap();
    assert_eq!(calls, 1);
    assert!(format!("{err:#}").contains("--no-repair"));

    // 2. Selection repair injects protocol_correction and sums usage.
    let prepared = session
        .prepare_turn(turn, "req-2", "att-2", &binding)
        .unwrap();
    let protocol = Protocol::selection(
        prepared.selection,
        prepared.selection_request,
        binding.repair(),
    );
    let mut round = 0usize;
    let outcome = drive_protocol(protocol, true, |req| {
        let current = round;
        round += 1;
        async move {
            let input: Value = serde_json::from_str(&req.input.text()).unwrap();
            if current == 0 {
                assert!(input.get("protocol_correction").is_none());
                Ok(ModelOutput {
                    value: json!({"changes": [{"page": 99, "background": "shop-day", "narrative": "continuous"}]}),
                    usage: sample_usage(100, 20),
                    metrics: ModelMetrics::default(),
                    input: None,
                    context: (),
                })
            } else {
                assert_eq!(input["protocol_correction"]["scope"], "selection");
                Ok(ModelOutput {
                    value: json!({"changes": [{"page": 2, "background": "shop-day", "narrative": "continuous"}]}),
                    usage: sample_usage(120, 15),
                    metrics: ModelMetrics::default(),
                    input: None,
                    context: (),
                })
            }
        }
    })
    .await
    .unwrap();
    assert_eq!(outcome.repairs.len(), 1);
    assert_eq!(outcome.total_usage, sample_usage(220, 35));
    assert_eq!(
        outcome.final_value,
        json!({"changes": [{"page": 2, "background": "shop-day", "narrative": "continuous"}]})
    );

    // 3. Direction expression repair preserves locked_shots in final_value so offline replay works.
    let prepared = session
        .prepare_turn(turn, "req-3", "att-3", &binding)
        .unwrap();
    let (direction, dir_request) = prepared.direction.unwrap();
    let protocol = Protocol::direction(
        direction,
        dir_request,
        binding.direction().unwrap().repair(),
    );
    let mut dir_round = 0usize;
    let dir_outcome = drive_protocol(protocol, true, |req| {
        let current = dir_round;
        dir_round += 1;
        async move {
            let input: Value = serde_json::from_str(&req.input.text()).unwrap();
            if current == 0 {
                Ok(ModelOutput {
                    value: json!({
                        "actions":[], "moves":[], "shots": [{"p": 2, "cast": ["巧克力"]}],
                        "expressions": [{"p": 3, "who": "巧克力", "target": "unknown_expr", "eye": null, "phrase": null}]
                    }),
                    usage: sample_usage(50, 10),
                    metrics: ModelMetrics::default(),
                    input: None,
                    context: (),
                })
            } else {
                assert_eq!(input["protocol_correction"]["scope"], "expressions");
                Ok(ModelOutput {
                    value: json!({
                        "actions":[], "moves":[], "shots": [],
                        "expressions": [{"p": 3, "who": "巧克力", "target": "smile", "eye": null, "phrase": "主人"}]
                    }),
                    usage: sample_usage(60, 12),
                    metrics: ModelMetrics::default(),
                    input: None,
                    context: (),
                })
            }
        }
    })
    .await
    .unwrap();
    assert_eq!(dir_outcome.repairs.len(), 1);
    assert_eq!(dir_outcome.repairs[0].scope, RecordedScope::Expressions);
    assert_eq!(
        dir_outcome.final_value["shots"],
        json!([{"p": 2, "cast": ["巧克力"]}])
    );

    // Recorded output round-trips cleanly through the strict boundary schema.
    let (_, recorded, _, repair_count) = dir_outcome.into_recorded_output();
    assert_eq!(repair_count, 1);
    let decoded: RecordedOutput =
        serde_json::from_value(serde_json::to_value(&recorded).unwrap()).unwrap();
    assert_eq!(decoded, recorded);

    // Replaying final_value through a fresh Protocol::direction succeeds cleanly.
    let fresh = session
        .prepare_turn(turn, "req-replay", "att-replay", &binding)
        .unwrap();
    let (fresh_dir, fresh_req) = fresh.direction.unwrap();
    let mut fresh_protocol =
        Protocol::direction(fresh_dir, fresh_req, binding.direction().unwrap().repair());
    assert!(fresh_protocol.accept(&recorded.value).is_ok());

    // 4. Exhausting budget fails with production context.
    let prepared = session
        .prepare_turn(turn, "req-4", "att-4", &binding)
        .unwrap();
    let protocol = Protocol::selection(
        prepared.selection,
        prepared.selection_request,
        binding.repair(),
    );
    let mut attempts = 0usize;
    let err = drive_protocol(protocol, true, |_req| {
        attempts += 1;
        async {
            Ok(ModelOutput {
                value: json!({"changes": [{"page": 99, "background": "shop-day", "narrative": "continuous"}]}),
                usage: sample_usage(10, 5),
                metrics: ModelMetrics::default(),
                input: None,
                context: (),
            })
        }
    })
    .await
    .err()
    .unwrap();
    assert_eq!(attempts, binding.repair().attempts() + 1);
    assert!(format!("{err:#}").contains("纠错"));
}

#[test]
fn build_story_emits_preview_compatible_pages_and_assets_for_builtin_custom_and_directed() {
    let catalog = test_catalog();
    let dir = tempfile::tempdir().unwrap();
    let portraits = install_test_portraits(dir.path(), &catalog);
    let binding = test_binding(true, Some(portraits.clone()));
    let fixture = serde_json::from_value::<AdvFixture>(valid_fixture_json())
        .unwrap()
        .check(&catalog, "嘉祥", true)
        .unwrap();
    let mut session = AdvSession::new(catalog.clone(), &fixture);
    let turn = &fixture.turns()[0];
    let prepared = session
        .prepare_turn(turn, "req-1", "att-1", &binding)
        .unwrap();

    // Page 1 keeps opening living-morning (built-in), page 2 moves to custom local-garden,
    // page 3 moves to unlisted.
    let sel_value = json!({
        "changes": [
            {"page": 2, "background": "local-garden", "narrative": "continuous"},
            {"page": 3, "background": "unlisted", "narrative": "continuous"}
        ],
        "additions": [{
            "id": "local-garden",
            "title": "庭院",
            "mode": "new_place",
            "reference": null,
            "space": "石板小径旁的花圃",
            "condition": "清晨"
        }],
        "predictions": []
    });
    let mut sel_protocol = Protocol::selection(
        prepared.selection,
        prepared.selection_request,
        binding.repair(),
    );
    let Decision::Background(mut track, _) = sel_protocol.accept(&sel_value).unwrap() else {
        panic!("expected background decision");
    };

    let (direction, dir_req) = prepared.direction.unwrap();
    let mut dir_protocol =
        Protocol::direction(direction, dir_req, binding.direction().unwrap().repair());
    let dir_value = json!({
        "moves":[{"p":2,"op":"enter_toward","who":"巧克力","side":"auto","to":"玩家","evidence":"转过身来"}],"shots":[{"p":2,"cast":["巧克力"]}
        ],"actions":[{"p": 3, "op": "lift", "who": "巧克力"}
        ],
        "expressions": [
            {"p": 3, "who": "巧克力", "target": "smile", "eye": "star_eyes", "phrase": "主人"}
        ]
    });
    let Decision::Foreground(directed) = dir_protocol.accept(&dir_value).unwrap() else {
        panic!("expected foreground decision");
    };
    directed.apply(&mut track);
    session.commit_turn(turn, track).unwrap();

    let bundle = build_story(&fixture, session.timeline(), &catalog, Some(&portraits)).unwrap();
    assert_eq!(
        bundle.story.pages[0].direction,
        Some(StoryDirection {
            camera: Camera::Empty,
            cue: Cue::Hold,
            action: None,
        })
    );
    assert_eq!(
        bundle.story.pages[1].direction,
        Some(StoryDirection {
            camera: Camera::Normal,
            cue: Cue::Enter,
            action: None,
        })
    );
    assert_eq!(
        bundle.story.pages[2].direction,
        Some(StoryDirection {
            camera: Camera::Normal,
            cue: Cue::Hold,
            action: Some(Action::Lift),
        })
    );

    let story_json = serde_json::to_value(&bundle.story).unwrap();
    assert_eq!(story_json["title"], "清晨客厅");
    let pages = story_json["pages"].as_array().unwrap();
    assert_eq!(pages.len(), 3);

    // Page 0: input line with speaker, built-in opening background, empty stage.
    assert_eq!(pages[0]["id"], "1-input-0");
    assert_eq!(pages[0]["turn"], 1);
    assert_eq!(pages[0]["player"], "");
    assert_eq!(pages[0]["origin"], "input");
    assert_eq!(pages[0]["speaker"], "嘉祥");
    assert_eq!(pages[0]["text"], "早安");
    assert_eq!(pages[0]["silent"], false);
    assert_eq!(pages[0]["background"], "./assets/living-morning.png");
    assert_eq!(pages[0]["camera"], "empty");
    assert_eq!(pages[0]["cue"], "hold");
    assert_eq!(pages[0]["motion"], "cut");
    assert_eq!(pages[0]["actors"], json!([]));
    assert_eq!(pages[0]["staging"]["lens"], 0);
    assert_eq!(pages[0]["staging"]["moves"], json!([]));

    // Page 1: ungenerated custom local-garden -> null background; enter_toward -> step motion + staging.
    assert_eq!(pages[1]["id"], "1-0");
    assert_eq!(pages[1]["origin"], "body");
    assert_eq!(pages[1]["speaker"], Value::Null);
    assert_eq!(pages[1]["background"], Value::Null);
    assert_eq!(pages[1]["cue"], "enter");
    assert_eq!(pages[1]["motion"], "step");
    assert_eq!(pages[1]["actors"][0]["id"], "chocola");
    assert_eq!(pages[1]["actors"][0]["src"], "./assets/actor-chocola.png");
    assert_eq!(
        pages[1]["staging"]["moves"],
        json!([{"p": 2, "op": "enter_toward", "who": "chocola", "to": "玩家", "side": "auto", "evidence": "转过身来"}])
    );
    assert_eq!(
        pages[1]["staging"]["state"]["nearPlayer"],
        json!(["chocola"])
    );
    assert_eq!(pages[1]["staging"]["lens"], 1);

    // Page 2: unlisted -> null background; lift cue -> step motion; expression reaction & staging kept.
    assert_eq!(pages[2]["id"], "1-1");
    assert_eq!(pages[2]["speaker"], "巧克力");
    assert_eq!(pages[2]["text"], "*摇尾巴*早安，主人！");
    assert_eq!(pages[2]["background"], Value::Null);
    assert_eq!(pages[2]["action"], "lift");
    assert_eq!(pages[2]["motion"], "step");
    assert_eq!(
        pages[2]["actors"][0]["expression"],
        json!({"initial": "neutral", "initial_eye": null, "after": [{"phrase": "主人", "target": "smile", "eye": "star_eyes"}]})
    );
    assert_eq!(
        pages[2]["staging"]["start"]["nearPlayer"],
        json!(["chocola"])
    );
    assert_eq!(
        pages[2]["staging"]["state"]["nearPlayer"],
        json!(["chocola"])
    );
    assert_eq!(pages[2]["staging"]["moves"], json!([]));
    assert_eq!(pages[2]["staging"]["lens"], 1);

    assert!(bundle.assets.contains_key("living-morning.png"));
    assert!(bundle.assets.contains_key("actor-chocola.png"));
    assert_eq!(bundle.assets.len(), 2);

    // Undirected story omits camera, cue and action fields entirely.
    let undirected_binding = test_binding(false, None);
    let mut undirected_session = AdvSession::new(catalog.clone(), &fixture);
    let undirected_prep = undirected_session
        .prepare_turn(turn, "req-u", "att-u", &undirected_binding)
        .unwrap();
    let mut undirected_proto = Protocol::selection(
        undirected_prep.selection,
        undirected_prep.selection_request,
        undirected_binding.repair(),
    );
    let Decision::Background(undirected_track, _) = undirected_proto
        .accept(&json!({"changes": [
            {"page": 2, "background": "living-dawn", "narrative": "continuous"},
            {"page": 3, "background": "living-dawn", "narrative": "skip"}
        ]}))
        .unwrap()
    else {
        panic!("expected background");
    };
    undirected_session
        .commit_turn(turn, undirected_track)
        .unwrap();
    let undirected_bundle =
        build_story(&fixture, undirected_session.timeline(), &catalog, None).unwrap();
    assert_eq!(undirected_bundle.story.pages[0].direction, None);
    let story = serde_json::to_value(&undirected_bundle.story).unwrap();
    assert_eq!(story["pages"][1]["transition"], "gradual");
    assert_eq!(story["pages"][2]["transition"], "skip");
    let undirected_page = &story["pages"][0];
    assert_eq!(undirected_page["transition"], Value::Null);
    assert!(undirected_page.get("camera").is_none());
    assert!(undirected_page.get("cue").is_none());
    assert!(undirected_page.get("action").is_none());
    assert!(undirected_page.get("staging").is_none());
    assert_eq!(undirected_page["motion"], "cut");
    assert_eq!(undirected_page["actors"], json!([]));
}
