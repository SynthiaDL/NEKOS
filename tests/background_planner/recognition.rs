use super::support::{planner_with_drama, planner_with_history};
use nekos::{
    components::planning::PlanningTask, domain::background::BackgroundUpdate,
    prompt_config::PromptConfig,
};

#[test]
#[allow(clippy::too_many_lines)] // Shared fixture verifies each task scope and observation boundary.
fn recognition_shares_prose_without_losing_task_scopes_or_old_unprocessed_turns() {
    use nekos::{contracts::persistence::ArchivedTurn, domain::turns::TranscriptTurn};
    let transcript = (1..=12)
        .map(|turn| TranscriptTurn {
            turn: ArchivedTurn {
                id: format!("turn-{turn}"),
                session_id: "session".into(),
                parent_turn_id: None,
                request_id: format!("r-{turn}"),
                turn_sequence: turn,
                user_input: format!("用户输入-{turn}"),
                end_time: "2026-01-01T00:00:00Z".into(),
            },
            narrative: format!(
                "正文标记-{turn:02}。{}",
                "这是需要保持完整的已提交互动。".repeat(20)
            ),
        })
        .collect();
    let mut planner = planner_with_history(true, transcript);
    planner.state.drama.as_mut().unwrap().appearances_through = 11;
    let config = PromptConfig::load(std::path::Path::new("prompts.toml")).unwrap();
    let (_, recognition) = planner
        .parallel_requests(&config.planner.unwrap().instructions)
        .unwrap();
    let text = recognition.input.text();
    let input: serde_json::Value = serde_json::from_str(&text).unwrap();
    let prose = input["committed_turns"].as_array().unwrap();
    assert_eq!(prose.len(), 12); // topology backlog includes turns older than the 8-turn metric window
    for turn in 1..=12 {
        assert_eq!(text.matches(&format!("正文标记-{turn:02}。")).count(), 1);
        assert_eq!(
            prose[usize::try_from(turn - 1).unwrap()]["user_input"],
            format!("用户输入-{turn}")
        );
    }
    let scope = |field: &str| {
        input["drama"][field]
            .as_array()
            .unwrap()
            .iter()
            .map(|entry| {
                assert_eq!(entry.as_object().unwrap().len(), 1);
                entry["turn"].as_u64().unwrap()
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(scope("metric_window"), (5..=12).collect::<Vec<_>>());
    assert_eq!(scope("topology_turns"), (1..=12).collect::<Vec<_>>());
    assert_eq!(scope("appearance_turns"), vec![12]);

    planner.state.observed_through_turn_id = Some("turn-9".into());
    planner.state.background.foreground = vec!["巧克力".into()];
    planner.state.background.actors.insert(
        "枫".into(),
        nekos::domain::background::BackgroundAction {
            actor: "枫".into(),
            location: "后台地点标记".into(),
            action: "后台动作标记".into(),
        },
    );
    let config = PromptConfig::load(std::path::Path::new("prompts.toml")).unwrap();
    let tasks = planner
        .recognition_tasks(&config.planner.unwrap().instructions)
        .unwrap();
    for task in tasks {
        let text = task.request.input.text();
        let input: serde_json::Value = serde_json::from_str(&text).unwrap();
        let turns: Vec<_> = input["committed_turns"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["turn"].as_u64().unwrap())
            .collect();
        match task.task {
            PlanningTask::Persona | PlanningTask::Metrics => {
                assert_eq!(turns, (5..=12).collect::<Vec<_>>());
                assert!(input.get("current_input").is_none());
            }
            PlanningTask::Interaction => assert_eq!(turns, (1..=12).collect::<Vec<_>>()),
            PlanningTask::Events => {
                assert_eq!(turns, vec![10, 11, 12]);
                assert_eq!(
                    input["drama"]["event_turns"],
                    serde_json::json!([{"turn":10},{"turn":11},{"turn":12}])
                );
                assert!(input["drama"].get("metric_window").is_none());
            }
            _ => unreachable!(),
        }
        assert_eq!(input["foreground"], serde_json::json!(["巧克力"]));
        assert!(!text.contains("后台动作标记"));
        assert!(!text.contains("后台地点标记"));
        assert!(input.get("scene").is_some()); // User-established scene facts remain constraints.
        assert!(input.get("contract").is_none());
    }
    // Events must not lose an old backlog merely because the metric window or
    // the other recognition boundaries have advanced further.
    planner.state.observed_through_turn_id = Some("turn-1".into());
    planner.state.drama.as_mut().unwrap().topology.through = 12;
    let config = PromptConfig::load(std::path::Path::new("prompts.toml")).unwrap();
    let tasks = planner
        .recognition_tasks(&config.planner.unwrap().instructions)
        .unwrap();
    let events: serde_json::Value = serde_json::from_str(
        &tasks
            .iter()
            .find(|task| task.task == PlanningTask::Events)
            .unwrap()
            .request
            .input
            .text(),
    )
    .unwrap();
    assert_eq!(events["committed_turns"][0]["turn"], 2);
    assert_eq!(events["committed_turns"].as_array().unwrap().len(), 11);
    planner.state.observed_through_turn_id = Some("other-branch-turn".into());
    let config = PromptConfig::load(std::path::Path::new("prompts.toml")).unwrap();
    assert!(
        planner
            .recognition_tasks(&config.planner.unwrap().instructions)
            .is_err()
    );
}

#[test]
fn recognition_tasks_have_disjoint_contracts_and_scoped_context() {
    let planner = planner_with_drama(true);
    let config = PromptConfig::load(std::path::Path::new("prompts.toml")).unwrap();
    let tasks = planner
        .recognition_tasks(&config.planner.unwrap().instructions)
        .unwrap();
    assert_eq!(tasks.len(), 3);
    let expected = [
        (PlanningTask::Persona, vec!["appearances", "eligibility"]),
        (
            PlanningTask::Interaction,
            vec!["pending_requests", "required_actors", "topology_turns"],
        ),
        (
            PlanningTask::Events,
            vec!["block_new_reason", "facts", "reviews"],
        ),
    ];
    for (request, (kind, fields)) in tasks.iter().zip(expected) {
        assert_eq!(request.task, kind);
        assert_eq!(request.request.name, kind.label());
        assert_eq!(
            request.request.schema["properties"]
                .as_object()
                .unwrap()
                .keys()
                .map(String::as_str)
                .collect::<Vec<_>>(),
            fields
        );
        let input: serde_json::Value = serde_json::from_str(&request.request.input.text()).unwrap();
        assert_eq!(input["phase"], kind.label());
        assert_eq!(
            input["drama"].get("catalog").is_some(),
            kind == PlanningTask::Persona
        );
        assert_eq!(
            input["drama"].get("state").is_some(),
            kind != PlanningTask::Persona
        );
        assert_eq!(
            request.request.instructions.contains("### 方向反馈"),
            kind == PlanningTask::Events
        );
        assert_eq!(
            request.request.instructions.contains("### 逐轮互动结构"),
            kind == PlanningTask::Interaction
        );
        assert_eq!(
            request.request.instructions.contains("### 逐人物侧面重复"),
            kind == PlanningTask::Metrics
        );
        assert!(
            request.request.schema["$defs"]
                .get("InterventionAssessment")
                .is_none()
        );
    }
}

#[test]
fn recognition_filters_archives_without_deleting_history_or_designer_context() {
    use nekos::domain::drama::events::{ActualEvent, EventStatus, Hook, HookCandidate, HookStatus};
    let mut planner = planner_with_drama(true);
    let creative = &mut planner.state.drama.as_mut().unwrap().creative;
    for (id, status) in [
        ("active", EventStatus::Active),
        ("paused", EventStatus::Paused),
        ("waiting", EventStatus::Waiting),
        ("completed", EventStatus::Completed),
        ("interrupted", EventStatus::Interrupted),
    ] {
        creative.events.push(ActualEvent {
            id: id.into(),
            source_direction: None,
            actors: vec!["巧克力".into()],
            cause: "起因".into(),
            matter: "事项".into(),
            changes: vec![],
            unresolved: vec![],
            player_dependency: None,
            status,
            evidence: vec![],
        });
    }
    for (id, status) in [
        ("proposed", HookStatus::Proposed),
        ("established", HookStatus::Established),
        ("ready", HookStatus::Ready),
        ("recovered", HookStatus::Recovered),
        ("invalidated", HookStatus::Invalidated),
    ] {
        creative.hooks.push(Hook {
            id: id.into(),
            event_id: "completed".into(),
            proposal: HookCandidate {
                detail: "细节".into(),
                existing_evidence: None,
                future_direction: "方向".into(),
                earliest_time: None,
                required_conditions: vec!["条件".into()],
                invalidating_conditions: vec![],
            },
            status,
            evidence: vec![],
            ready_since: None,
            created_turn: 1,
            reason: "状态".into(),
        });
    }
    let before = planner.state.clone();
    let config = PromptConfig::load(std::path::Path::new("prompts.toml")).unwrap();
    let (_, recognition) = planner
        .parallel_requests(&config.planner.unwrap().instructions)
        .unwrap();
    let input: serde_json::Value = serde_json::from_str(&recognition.input.text()).unwrap();
    let creative = &input["drama"]["state"]["creative"];
    let ids = |field: &str| {
        creative[field]
            .as_array()
            .unwrap()
            .iter()
            .map(|entry| entry["id"].as_str().unwrap())
            .collect::<Vec<_>>()
    };
    assert_eq!(ids("events"), vec!["active", "paused", "waiting"]);
    assert_eq!(ids("hooks"), vec!["proposed", "established", "ready"]);
    assert_eq!(planner.state, before);
    assert_eq!(
        planner
            .state
            .drama
            .as_ref()
            .unwrap()
            .creative
            .recent(8)
            .len(),
        5
    );
}

#[test]
fn typed_recognition_assembly_is_order_independent_and_rejects_partial_or_duplicate_batches() {
    use nekos::components::planning::{PlanningTask, RecognitionResult};
    use serde_json::json;
    let config = PromptConfig::load(std::path::Path::new("prompts.toml")).unwrap();
    let characters = config.planner.unwrap().characters;
    let background = BackgroundUpdate {
        target_time: "2026-01-01T00:00:00Z".into(),
        foreground: characters.clone(),
        updates: vec![],
        visible: vec![],
    };
    let persona = json!({"appearances":[],"eligibility":characters.iter().map(|actor| json!({"actor":actor,"available":false,"exclusions":[],"active_facets":[]})).collect::<Vec<_>>()});
    let interaction = json!({"topology_turns":[],"required_actors":[],"pending_requests":[]});
    let events = json!({"reviews":[],"facts":{"events":[],"event_updates":[],"hooks":[]},"block_new_reason":"no new direction"});
    let parts = vec![
        RecognitionResult::decode(PlanningTask::Persona, persona.clone()).unwrap(),
        RecognitionResult::decode(PlanningTask::Interaction, interaction.clone()).unwrap(),
        RecognitionResult::decode(PlanningTask::Events, events.clone()).unwrap(),
    ];
    let mut expected = planner_with_drama(true);
    expected
        .accept(
            &serde_json::from_value(json!({"background":background,"appearances":[],"drama":{
                "metrics":null,"characterizations":[],"eligibility":persona["eligibility"],
                "topology_turns":[],"required_actors":[],"pending_requests":[],
                "reviews":[],"facts":events["facts"],"block_new_reason":events["block_new_reason"]
            }}))
            .unwrap(),
        )
        .unwrap();
    let mut actual = planner_with_drama(true);
    let mut reversed = parts.clone();
    reversed.reverse();
    actual
        .accept_recognitions(background.clone(), reversed)
        .unwrap();
    assert_eq!(
        serde_json::to_value(&actual.state).unwrap(),
        serde_json::to_value(expected.state).unwrap()
    );
    for invalid in [
        vec![parts[0].clone(), parts[1].clone()],
        vec![
            parts[0].clone(),
            parts[0].clone(),
            parts[1].clone(),
            parts[2].clone(),
        ],
    ] {
        let mut rejected = planner_with_drama(true);
        let before = serde_json::to_value(&rejected.state).unwrap();
        assert!(
            rejected
                .accept_recognitions(background.clone(), invalid)
                .is_err()
        );
        assert_eq!(serde_json::to_value(rejected.state).unwrap(), before);
    }
    assert!(RecognitionResult::decode(PlanningTask::Events, persona).is_err());
}
