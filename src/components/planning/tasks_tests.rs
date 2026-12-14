use super::{EventsResult, InputConstraintsResult, InteractionResult};
use serde_json::json;

#[test]
fn required_nullable_fields_reject_omission_and_accept_explicit_null() {
    let missing = json!({
        "required_actors": [],
        "rejected_hook_ids": []
    });
    assert!(serde_json::from_value::<InputConstraintsResult>(missing.clone()).is_err());
    let mut with_nulls = missing;
    with_nulls["events_block_new_reason"] = serde_json::Value::Null;
    with_nulls["relationships_block_new_reason"] = serde_json::Value::Null;
    assert!(serde_json::from_value::<InputConstraintsResult>(with_nulls).is_ok());

    let interaction = json!({
        "activity_turns": [], "pending_requests": []
    });
    assert!(serde_json::from_value::<InteractionResult>(interaction.clone()).is_ok());
    let mut legacy_interaction = interaction;
    legacy_interaction["activity_recheck"] = serde_json::Value::Null;
    assert!(serde_json::from_value::<InteractionResult>(legacy_interaction).is_err());
}

#[test]
fn events_schema_is_static_and_requires_nullable_comedy_review_fields() {
    let schema = EventsResult::schema().unwrap();
    let fact_props = &schema["$defs"]["FactReview"]["properties"];
    let fact_required = schema["$defs"]["FactReview"]["required"]
        .as_array()
        .unwrap();
    for field in [
        "running_gag",
        "reactive_performed",
        "environment_performed",
        "wish_performed",
    ] {
        assert!(fact_required.contains(&json!(field)));
    }
    for flag in ["reactive_performed", "environment_performed", "wish_performed"] {
        assert_eq!(fact_props[flag]["type"], json!(["boolean", "null"]));
    }
    assert!(
        fact_props["running_gag"]["anyOf"]
            .as_array()
            .is_some_and(|variants| {
                variants.contains(&json!({"$ref": "#/$defs/RunningGagReview"}))
                    && variants.contains(&json!({"type": "null"}))
            })
    );
    let gag_def = &schema["$defs"]["RunningGagReview"];
    assert!(gag_def["properties"]["id"].get("enum").is_none());
    let gag_required = gag_def["required"].as_array().unwrap();
    assert!(gag_required.contains(&json!("beat_summary")));
}

#[test]
fn bind_sets_per_turn_history_prefix_scope_isolation_and_required_from_entry_id() {
    use super::{PlanningRequest, PlanningTask};
    use crate::components::context::{
        CompactionPolicy, ContextKind, HistoryPolicy, PrefixScope, SnapshotIsolation,
        StoryContext, TranscriptTurn,
    };
    use nekos_contracts::persistence::{ArchivedTurn, Session};
    use nekos_inference::types::{CallInput, CallOptions, StructuredRequest};

    let context = StoryContext {
        session: Session {
            id: "s1".into(),
            player_character: "嘉祥".into(),
            scene_id: None,
            fork_origin: None,
            last_turn_id: Some("turn-3".into()),
            context_revision: 4,
        },
        current_time: "2026-10-20T12:00:00Z".into(),
        scene_context: "La Soleil 营业中".into(),
        transcript: (1..=3)
            .map(|turn| TranscriptTurn {
                turn: ArchivedTurn {
                    id: format!("turn-{turn}"),
                    session_id: "s1".into(),
                    parent_turn_id: (turn > 1).then(|| format!("turn-{}", turn - 1)),
                    request_id: format!("req-{turn}"),
                    turn_sequence: turn,
                    user_input: format!("u{turn}"),
                    end_time: format!("2026-10-20T12:0{turn}:00Z"),
                },
                narrative: format!("n{turn}"),
            })
            .collect(),
    };
    let make_req = |name: &str| StructuredRequest {
        logical_context: None,
        name: name.into(),
        instructions: "inst".into(),
        input: "{\"dynamic\":true}".into(),
        schema: json!({}),
        options: CallOptions::default(),
    };

    let mut bg = PlanningRequest::new(
        PlanningTask::Background,
        make_req("background_update"),
        vec![],
        HistoryPolicy::full(),
    )
    .with_prefix_scope(PrefixScope::Shared("background_full".into()));
    bg.bind(&context, "att", "req").unwrap();
    assert!(matches!(
        &bg.request.input,
        CallInput::Parts(parts) if parts.len() == 1 && parts[0].cache_boundary && parts[0].text == "{\"dynamic\":true}"
    ));
    let bg_ctx = bg.request.logical_context.as_ref().unwrap();
    assert_eq!(
        bg_ctx.kind,
        ContextKind::Snapshot {
            isolation: SnapshotIsolation::Strict
        }
    );
    assert_eq!(
        bg_ctx.prefix_scope,
        PrefixScope::Shared("background_full".into())
    );
    assert_eq!(bg_ctx.compaction, CompactionPolicy::full());
    assert_eq!(bg_ctx.required_from_entry_id, None);
    assert_eq!(bg_ctx.history.len(), 3);

    let mut events = PlanningRequest::new(
        PlanningTask::Events,
        make_req("drama_events"),
        vec![3, 2],
        HistoryPolicy::compact(60000, 4).unwrap(),
    );
    events.bind(&context, "att", "req").unwrap();
    let ev_ctx = events.request.logical_context.as_ref().unwrap();
    assert_eq!(
        ev_ctx.kind,
        ContextKind::Snapshot {
            isolation: SnapshotIsolation::Linear
        }
    );
    assert_eq!(ev_ctx.prefix_scope, PrefixScope::Private);
    assert_eq!(
        ev_ctx.compaction,
        CompactionPolicy::compact(60000, 4).unwrap()
    );
    assert_eq!(ev_ctx.required_from_entry_id.as_deref(), Some("turn-2"));
    assert_eq!(
        ev_ctx.authority.as_ref().unwrap().committed_turn_ids,
        vec!["turn-1", "turn-2", "turn-3"]
    );

    let mut review = PlanningRequest::new(
        PlanningTask::ComedyReview,
        make_req("drama_comedy_review"),
        vec![],
        HistoryPolicy::compact(60000, 8).unwrap(),
    );
    review.bind(&context, "att", "req").unwrap();
    assert_eq!(
        review.request.logical_context.as_ref().unwrap().kind,
        ContextKind::Snapshot {
            isolation: SnapshotIsolation::Strict
        }
    );

    events.committed_turns = vec![99];
    assert!(events.bind(&context, "att", "req").is_err());
    events.committed_turns = vec![2, 2];
    assert!(events.bind(&context, "att", "req").is_err());
}
