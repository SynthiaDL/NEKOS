// Historical regression scenarios retained from the former runtime migration module.
// Inputs extend frozen versioned JSON; conversion runs only through the offline tool.
use super::{PlanningState, historical_planning};
use nekos_storage_schema::rusqlite::{Connection, params};
use serde_json::{Value, json};

fn migrate_decode(source: &str) -> anyhow::Result<PlanningState> {
    migrate_decode_with_reset(source, false)
}

fn migrate_decode_with_reset(source: &str, reset: bool) -> anyhow::Result<PlanningState> {
    let value: Value = serde_json::from_str(source)?;
    let directory = tempfile::tempdir()?;
    let path = directory.path().join("historical.db");
    let db = Connection::open(&path)?;
    db.execute_batch(nekos_storage_schema::SQL)?;
    db.pragma_update(None, "user_version", nekos_storage_schema::VERSION)?;
    db.execute("INSERT INTO sessions(id,player_character,initial_time) VALUES('session','嘉祥','2026-10-01T12:00:00Z')", [])?;
    db.execute("INSERT INTO initial_documents(session_id,kind,version,payload_json) VALUES('session','nekos.planning',?1,?2)", params![value["version"].as_u64().unwrap(),source])?;
    drop(db);
    nekos_storage_migrate::apply_with_options(
        &path,
        &nekos_storage_migrate::MigrationOptions {
            reset_unverified_activities: reset,
            expression_renames: nekos_storage_migrate::ExpressionRenames::none(),
        },
    )?;
    let db = Connection::open(&path)?;
    let payload: String = db.query_row(
        "SELECT payload_json FROM initial_documents WHERE kind='nekos.planning'",
        [],
        |row| row.get(0),
    )?;
    Ok(PlanningState::decode(&payload)?.into_state())
}

#[test]
fn v39_migration_keeps_pending_payoff_identity_and_archives_only_rejected_cues() {
    let mut old = historical_planning::state(39);
    let creative = &mut old["drama"]["creative"];
    creative["hooks"] = json!([{
        "id": "h", "detail": "约好合奏", "status": "ready",
        "evidence": [{"turn": 2}], "earliest_time": null, "ready_since": 3,
        "payoff_miss_count": 1, "payoff_backoff_until_turn": 6,
        "created_turn": 2, "created_at": "2026-10-01T11:00:00Z"
    }]);
    creative["selected_payoff"] = json!("h");
    creative["payoff_opening"] = json!({
        "cue": "枫看见琴", "actors": ["枫"], "selection_actors": ["枫"]
    });
    creative["proposal_rejections"] = json!([{
        "turn": 3, "sources": ["verification"],
        "rejection": {"proposal_ref": "payoff:h:turn-3", "scope": "current_proposal",
                      "faulty_premise": "琴还没取出", "basis": "尚在箱内", "future_impact": null},
        "original": {"reference": "payoff:h:turn-3", "kind": "payoff", "owner_id": "h",
                     "content": {"cue": "桂已经在弹琴", "actors": ["桂"], "selection_actors": []}}
    }]);
    assert!(PlanningState::decode(&old.to_string()).is_err());
    let migrated = migrate_decode(&old.to_string()).unwrap();
    let mut expected = old;
    expected["version"] = json!(PlanningState::VERSION);
    let creative = &mut expected["drama"]["creative"];
    creative.as_object_mut().unwrap().remove("payoff_opening");
    creative
        .as_object_mut()
        .unwrap()
        .remove("pending_reactive_review");
    creative["comedy_permission"] = Value::Null;
    creative["gag_discovery_blocked"] = json!(false);
    creative["proposal_rejections"][0]["original"]["content"]["source"] = json!("archived");
    assert_eq!(serde_json::to_value(migrated).unwrap(), expected);
    expected["drama"]["creative"]["hooks"][0]["status"] = json!("established");
    assert!(PlanningState::decode(&expected.to_string()).is_err());
}

#[test]
fn v40_pending_first_beat_keeps_its_identity_for_review_without_replaying_the_opening() {
    let mut old = historical_planning::state(40);
    let creative = &mut old["drama"]["creative"];
    let gag = json!({
        "id":"g1", "origin":"reactive_comedy", "premise":"香草想预订蛋糕的尾巴",
        "actors":["香草"], "current_beat":0, "prior_beats":[],
        "pending_beat_review":true, "pending_resolution":false, "status":"proposed",
        "end_reason":null, "source_turn":2
    });
    creative["running_gag"] = gag.clone();
    creative["selected_comedy_beat"] = json!({
        "id":"first", "kind":"reactive", "opening":{
            "mode":"volley", "buildup":"香草挑中图鉴上的沧龙", "punch":"尾巴归自己试吃",
            "aftershock":null, "actors":["香草"], "selection_actors":[],
            "unresolved":"等嘉祥答复", "gag_premise":"香草想预订蛋糕的尾巴"
        }
    });
    assert!(PlanningState::decode(&old.to_string()).is_err());
    let migrated = migrate_decode(&old.to_string()).unwrap();
    let creative = &migrated.drama.as_ref().unwrap().creative;
    assert!(creative.selected_comedy_beat.is_none());
    assert!(creative.comedy_permission.is_none());
    assert_eq!(serde_json::to_value(&creative.running_gag).unwrap(), gag);

    let mut invalid = serde_json::to_value(&migrated).unwrap();
    invalid["drama"]["creative"]["selected_comedy_beat"] =
        old["drama"]["creative"]["selected_comedy_beat"].clone();
    assert!(PlanningState::decode(&invalid.to_string()).is_err());

    old["drama"] = Value::Null;
    assert!(migrate_decode(&old.to_string()).unwrap().drama.is_none());
}

fn sample_v20_selection() -> Value {
    json!({
        "actor": "巧克力",
        "facet": {
            "id": "chocola_3",
            "characters": ["巧克力"],
            "description": "展示做好的成果",
            "impact": "single_or_multi_beat",
            "profiles": [{
                "scale": "single_beat",
                "scale_weight": 1,
                "relation_weight": 1,
                "required": true,
                "relation": "interaction",
                "target": "player"
            }]
        },
        "realization": {
            "scale": "single_beat",
            "required": true,
            "relation": "interaction",
            "counterpart": "嘉祥",
            "player_dependent": true
        },
        "characterization": {
            "id": "four_facets:h_proud_show",
            "characterization": "展示刚完成的成果"
        }
    })
}

fn sample_v20_world() -> Value {
    let mut old = historical_planning::state(20);
    let v20_selection = sample_v20_selection();
    let v20_direction = json!({
        "episode": {
            "id": "d1",
            "selections": [v20_selection.clone()],
            "created_turn": 2,
            "created_at": "2026-10-01T12:00:00Z",
            "status": "pending",
            "evidence": [],
            "reason": "test"
        },
        "opening": null
    });
    old["drama"]["directions"] = json!([v20_direction.clone()]);
    old["drama"]["pending_allocation"] = Value::Null;
    old["drama"]["ended"] = json!([{
        "direction": v20_direction,
        "exit": "completed",
        "turn": 2,
        "reason": "done"
    }]);
    old["drama"]["replaced"] = json!([{
        "actor": "巧克力",
        "episode_id": "d0",
        "role": "holder",
        "by": "d1"
    }]);
    old["drama"]["last_trace"] = json!({
        "turn": 2,
        "assessment": {
            "reviews": [{
                "episode_id": "d0",
                "status": "completed",
                "evidence": [{"actor": "巧克力", "facet_id": "chocola_3", "realized": true, "turn": 2}]
            }],
            "characterizations": ["four_facets:h_proud_show", "next_five:v_share"]
        },
        "realizations": [v20_selection],
        "characterizations": [{
            "actor": "巧克力",
            "facet_id": "chocola_3",
            "counterpart": "嘉祥",
            "candidates": ["four_facets:h_proud_show", "four_facets:h_useful_help"],
            "chosen": "four_facets:h_proud_show"
        }]
    });
    old["relationships"]["choice"] = json!({
        "turn": 2,
        "group_id": "chocola_vanilla_sharing",
        "actor": "巧克力",
        "counterpart": "香草",
        "candidate_id": "chocola:notice_family_interest",
        "characterization": "叫香草来看"
    });
    old["relationships"]["trace"] = json!({
        "turn": 2,
        "groups": [{
            "group_id": "coconut_azuki_company",
            "candidate_ids": ["azuki_coconut:shared_enjoyment:coconut", "four_facets:c_capability_display"],
            "missed_before": 1,
            "missed_after": 2,
            "probability": 0.4
        }],
        "selected_group": "chocola_vanilla_sharing",
        "group_roll": 0,
        "trigger_roll": 0.1,
        "candidate_roll": 0,
        "chosen_candidate": "chocola:notice_family_interest"
    });
    old
}

#[test]
fn v20_migrates_direction_keys_strips_facet_profiles_and_remaps_candidate_ids() {
    let old = sample_v20_world();
    let state = migrate_decode(&old.to_string()).unwrap();
    assert_eq!(state.version, PlanningState::VERSION);
    let drama = state.drama.as_ref().unwrap();
    assert_eq!(
        drama.directions[0].core.selections[0]
            .characterization
            .as_ref()
            .unwrap()
            .id,
        "chocola_kashou:proud_show"
    );
    assert_eq!(drama.replaced[0].direction_id, "d0");
    assert_eq!(
        state.relationships.choice.as_ref().unwrap().candidate_id,
        "chocola_vanilla:notice_family_interest"
    );
    assert_eq!(
        state
            .relationships
            .trace
            .as_ref()
            .unwrap()
            .chosen_candidate
            .as_deref(),
        Some("chocola_vanilla:notice_family_interest")
    );
    assert_eq!(
        state.relationships.trace.as_ref().unwrap().groups[0].candidate_ids,
        vec![
            "coconut_azuki:shared_enjoyment",
            "coconut_azuki:capability_display"
        ]
    );
    let saved = serde_json::to_value(&state).unwrap();
    assert!(saved["drama"]["directions"][0].get("episode").is_none());
    assert_eq!(saved["drama"]["directions"][0]["direction"]["id"], "d1");
    assert!(
        saved["drama"]["directions"][0]["direction"]["selections"][0]["facet"]
            .get("profiles")
            .is_none()
    );
    assert!(
        saved["drama"]["last_trace"]["realizations"][0]["facet"]
            .get("profiles")
            .is_none()
    );
    assert_eq!(
        saved["drama"]["last_trace"]["characterizations"][0]["chosen"],
        "chocola_kashou:proud_show"
    );
    assert!(
        saved["drama"]["last_trace"]["assessment"]["reviews"][0]
            .get("episode_id")
            .is_none()
    );
    assert_eq!(
        saved["drama"]["last_trace"]["assessment"]["reviews"][0]["direction_id"],
        "d0"
    );
    assert_eq!(
        saved["drama"]["last_trace"]["assessment"]["characterizations"],
        json!(["chocola_kashou:proud_show", "vanilla_kashou:share"])
    );
    // Conflicting direction_id inside a v20 trace review must be rejected.
    let mut conflicting_trace = old.clone();
    conflicting_trace["drama"]["last_trace"]["assessment"]["reviews"][0]["direction_id"] =
        json!("d1");
    assert!(migrate_decode(&conflicting_trace.to_string()).is_err());
    // Current v21 documents must reject legacy v20 keys directly.
    let mut legacy_marked_v21 = old;
    legacy_marked_v21["version"] = json!(21);
    assert!(migrate_decode(&legacy_marked_v21.to_string()).is_err());
}

fn v22_legacy_opening_fixture() -> Value {
    let mut old = historical_planning::state(22);
    let live_core = json!({
        "id": "live-1",
        "selections": [],
        "created_turn": 2,
        "created_at": "2026-10-01T12:00:00Z",
        "status": "pending",
        "evidence": [{"actor": "a", "facet_id": "f0", "realized": false, "turn": null}],
        "reason": "cast"
    });
    let ended_core = json!({
        "id": "ended-1",
        "selections": [],
        "created_turn": 1,
        "created_at": "2026-10-01T11:00:00Z",
        "status": "completed",
        "evidence": [{"actor": "b", "facet_id": "f1", "realized": true, "turn": 1}],
        "reason": "done"
    });
    let legacy_opening = json!({
        "beginning": "legacy half opening",
        "new_details": [],
        "actors": ["a"],
        "selection_actors": ["a"],
        "unresolved": "wait"
    });
    old["drama"]["directions"] = json!([{"direction": live_core, "opening": legacy_opening}]);
    old["drama"]["ended"] = json!([{
        "direction": {"direction": ended_core, "opening": legacy_opening},
        "exit": "completed",
        "turn": 2,
        "reason": "done"
    }]);
    old["drama"]["creative"]["events"] = json!([{
        "id": "ev-1",
        "source_direction": "ended-1",
        "actors": ["b"],
        "cause": "c",
        "matter": "m",
        "changes": [],
        "unresolved": [],
        "player_dependency": null,
        "status": "active",
        "evidence": [{"turn": 1}]
    }]);
    old["drama"]["creative"]["proposal_rejections"] = json!([
        {
            "turn": 2,
            "sources": ["audit"],
            "rejection": {
                "proposal_ref": "opening:live-1:turn-2",
                "scope": "current_proposal",
                "faulty_premise": "bad opening",
                "basis": "fact",
                "future_impact": null
            },
            "original": {
                "reference": "opening:live-1:turn-2",
                "kind": "opening",
                "owner_id": "live-1",
                "content": legacy_opening
            }
        },
        {
            "turn": 2,
            "sources": ["verification"],
            "rejection": {
                "proposal_ref": "payoff:h1:turn-2",
                "scope": "current_proposal",
                "faulty_premise": "bad payoff",
                "basis": "fact",
                "future_impact": null
            },
            "original": {
                "reference": "payoff:h1:turn-2",
                "kind": "payoff",
                "owner_id": "h1",
                "content": {
                    "beginning": "香草提起之前的约定",
                    "new_details": [],
                    "actors": ["香草"],
                    "selection_actors": ["香草"],
                    "unresolved": null
                }
            }
        }
    ]);
    old
}

#[test]
fn v22_to_v23_clears_legacy_openings_and_opening_rejections_only() {
    let old = v22_legacy_opening_fixture();
    let decoded = migrate_decode(&old.to_string()).unwrap();
    assert_eq!(decoded.version, PlanningState::VERSION);
    let drama = decoded.drama.as_ref().unwrap();
    assert!(
        serde_json::to_value(&drama.directions[0])
            .unwrap()
            .get("opening")
            .is_none()
    );
    assert_eq!(drama.directions[0].core.id, "live-1");
    assert!(
        serde_json::to_value(&drama.ended[0].direction)
            .unwrap()
            .get("opening")
            .is_none()
    );
    assert_eq!(drama.ended[0].direction.core.id, "ended-1");
    assert!(drama.creative.last_setup_turn.is_none());
    assert_eq!(drama.creative.proposal_rejections.len(), 1);
    assert_eq!(
        drama.creative.proposal_rejections[0].original.reference,
        "payoff:h1:turn-2"
    );

    let mut malformed = old.clone();
    malformed["drama"]["ended"] = json!([{"direction": "not-an-object"}]);
    assert!(migrate_decode(&malformed.to_string()).is_err());

    let mut bad_rejection = old;
    bad_rejection["drama"]["creative"]["proposal_rejections"] =
        json!([{"original": {"kind": "unknown"}}]);
    assert!(migrate_decode(&bad_rejection.to_string()).is_err());
}

#[test]
fn v25_to_v26_migrates_dual_mode_comedy_openings_beats_and_rejections() {
    use nekos::components::planning::drama::events::ComedyBeatMode;
    use nekos::components::planning::proposals::ProposalContent;

    let mut v25 = historical_planning::state(25);
    let legacy_opening = |line: &str, premise: Value| {
        json!({
            "setup": "起手",
            "comic_mechanism": "一本正经",
            "foil_or_ally": "香草吐槽",
            "sample_line": line,
            "new_details": [],
            "actors": ["巧克力", "香草"],
            "selection_actors": ["巧克力"],
            "unresolved": "香草接招",
            "gag_premise": premise
        })
    };
    let mut legacy_beat_opening = legacy_opening("香草：历史前缀台词", Value::Null);
    legacy_beat_opening["selection_actors"] = json!([]);
    let drama = v25["drama"].as_object_mut().unwrap();
    drama.insert(
        "directions".into(),
        json!([{
            "direction": {
                "id": "d1",
                "selections": [],
                "created_turn": 1,
                "created_at": "2026-01-01T00:00:00Z",
                "status": "pending",
                "evidence": [],
                "reason": "r"
            },
            "opening": legacy_opening("单发收束句", Value::Null)
        }]),
    );
    drama.insert(
        "ended".into(),
        json!([{
            "direction": {
                "direction": {
                    "id": "d0",
                    "selections": [],
                    "created_turn": 0,
                    "created_at": "2026-01-01T00:00:00Z",
                    "status": "completed",
                    "evidence": [],
                    "reason": "r"
                },
                "opening": legacy_opening("连续梗起手", json!("传球前提"))
            },
            "exit": "completed",
            "turn": 1,
            "reason": "done"
        }]),
    );
    let creative = drama["creative"].as_object_mut().unwrap();
    creative.insert("reactive_cooldown_remaining".into(), json!(2));
    creative.insert(
        "selected_comedy_beat".into(),
        json!({
            "id": "reactive-turn-5",
            "kind": "reactive",
            "closing_beat": false,
            "opening": legacy_beat_opening
        }),
    );
    let mut esc_rejection_opening = legacy_opening("加码台词", Value::Null);
    esc_rejection_opening["selection_actors"] = json!([]);
    creative.insert(
        "proposal_rejections".into(),
        json!([{
            "turn": 4,
            "sources": ["audit"],
            "rejection": {
                "proposal_ref": "escalation:g1:turn-4",
                "scope": "current_proposal",
                "faulty_premise": "bad",
                "basis": "obs",
                "future_impact": null
            },
            "original": {
                "reference": "escalation:g1:turn-4",
                "kind": "comedy_escalation",
                "owner_id": "g1",
                "content": esc_rejection_opening
            }
        }]),
    );

    let decoded = migrate_decode(&v25.to_string()).unwrap();
    assert_eq!(decoded.version, PlanningState::VERSION);
    let drama = decoded.drama.as_ref().unwrap();
    let migrated = serde_json::to_value(&decoded).unwrap();
    assert!(migrated["drama"]["directions"][0].get("opening").is_none());
    assert!(
        migrated["drama"]["ended"][0]["direction"]
            .get("opening")
            .is_none()
    );
    assert!(drama.creative.selected_comedy_beat.is_none());
    assert!(drama.creative.comedy_permission.is_none());
    match &drama.creative.proposal_rejections[0].original.content {
        ProposalContent::ComedyEscalation { opening, .. } => {
            assert_eq!(opening.mode, ComedyBeatMode::Closing);
            assert_eq!(opening.punch, "加码台词");
        }
        other => panic!("unexpected rejection content: {other:?}"),
    }

    // Fake v26 carrying legacy fields must be rejected.
    let mut fake_v26 = serde_json::to_value(&decoded).unwrap();
    fake_v26["drama"]["creative"]["reactive_cooldown_remaining"] = json!(1);
    assert!(PlanningState::decode(&fake_v26.to_string()).is_err());

    // Malformed v25 missing closing_beat must be rejected.
    let mut malformed_v25 = v25;
    malformed_v25["drama"]["creative"]["selected_comedy_beat"]
        .as_object_mut()
        .unwrap()
        .remove("closing_beat");
    assert!(migrate_decode(&malformed_v25.to_string()).is_err());
}

#[test]
fn v17_and_v18_archive_deployed_directions_without_fabricating_evidence() {
    for version in [17, 18] {
        let mut old = historical_planning::state(version);
        let direction = |id, status| {
            json!({"episode":{"id":id,"selections":[],"created_turn":1,
                "created_at":"2026-10-01T12:00:00Z","status":status,"reason":"source",
                "evidence":[{"actor":"a","facet_id":"f","realized":false,"turn":3}]},"opening":null})
        };
        old["drama"]["directions"] = json!([
            direction("pending", "pending"),
            direction("mixed", "waiting"),
            direction("active", "active")
        ]);
        old["drama"]["protected_actors"] = json!(["a"]);
        old["drama"]["activities"] = json!({"through":3,"turns":[{"turn":3,"activities":[{
                "matter":"an invitation is not proof of execution", "participants":["a","player"],
                "shortest":"few_minutes","longest":"hour","duration_basis":"common_sense","continues":null,
                "since":{"turn":2,"at":"2026-10-01T12:00:00Z","estimate":{"shortest":"few_minutes","longest":"hour"}}
            }],"scenes":[]}]});
        let creative = old["drama"]["creative"].clone();
        assert!(migrate_decode(&old.to_string()).is_err());
        let decoded = migrate_decode_with_reset(&old.to_string(), true).unwrap();
        let drama = decoded.drama.as_ref().unwrap();
        assert_eq!(drama.directions.len(), 1);
        assert_eq!(drama.directions[0].core.id, "pending");
        assert_eq!(drama.ended.len(), 2);
        assert!(!drama.ended[0].direction.core.evidence[0].realized);
        assert_eq!(drama.ended[0].direction.core.evidence[0].turn, Some(3));
        assert_eq!(drama.activities.recognized_through_turn, 3);
        assert!(drama.activities.turns.is_empty());
        let saved = serde_json::to_value(&decoded).unwrap();
        // Later versions add explicit creative state and remove actual-event ledgers;
        // surviving historical fields are preserved.
        for (key, value) in creative.as_object().unwrap() {
            if matches!(key.as_str(), "events" | "setup_attempted") {
                assert!(saved["drama"]["creative"].get(key).is_none());
            } else {
                assert_eq!(&saved["drama"]["creative"][key], value);
            }
        }
        assert!(saved["drama"].get("protected_actors").is_none());
        assert_eq!(
            PlanningState::decode(&saved.to_string())
                .unwrap()
                .as_state(),
            &decoded
        );
    }
}

#[test]
fn v21_pending_allocation_preserves_cast_and_rejects_conflicts_or_empty_allocations() {
    let mut source = historical_planning::state(21);
    let direction = json!({
        "direction": {
            "id":"pending", "created_turn":2, "created_at":"2026-10-01T12:00:00Z",
            "status":"pending", "evidence":[], "reason":"historical allocation",
            "selections":[{
                "actor":"巧克力",
                "facet":{"id":"chocola_3","characters":["巧克力"],"description":"展示成果","impact":"single_or_multi_beat"},
                "realization":{"scale":"single_beat","required":true,"relation":"interaction","counterpart":"嘉祥","player_dependent":true},
                "characterization":{"id":"chocola_kashou:proud_show","characterization":"展示成果"}
            }]
        },
        "opening":null
    });
    source["drama"]["directions"] = json!([direction.clone()]);
    source["drama"]["pending_allocation"] = json!({"direction":direction,"eligibility":[]});
    // Duplicate identity and actor occupancy must both refuse the migration.
    assert!(migrate_decode(&source.to_string()).is_err());
    source["drama"]["pending_allocation"]["direction"]["direction"]["id"] = json!("different-id");
    assert!(migrate_decode(&source.to_string()).is_err());
    source["drama"]["directions"] = json!([]);
    let migrated = migrate_decode(&source.to_string()).unwrap();
    let drama = migrated.drama.unwrap();
    assert_eq!(drama.directions.len(), 1);
    assert_eq!(drama.directions[0].core.id, "different-id");
    assert_eq!(drama.directions[0].core.selections.len(), 1);
    assert!(
        serde_json::to_value(&drama.directions[0])
            .unwrap()
            .get("opening")
            .is_none()
    );
    source["drama"]["pending_allocation"]["direction"]["direction"]["selections"] = json!([]);
    assert!(migrate_decode(&source.to_string()).is_err());
}

#[test]
fn v16_historical_feedback_sources_are_normalized_only_by_explicit_tool() {
    let mut source = historical_planning::state(16);
    let mut rejection =
        v22_legacy_opening_fixture()["drama"]["creative"]["proposal_rejections"][1].clone();
    rejection.as_object_mut().unwrap().remove("sources");
    rejection["source"] = json!("audit,verification");
    source["drama"]["creative"]["proposal_rejections"] = json!([rejection]);
    assert!(PlanningState::decode(&source.to_string()).is_err());
    let migrated = migrate_decode(&source.to_string()).unwrap();
    assert_eq!(
        migrated.drama.unwrap().creative.proposal_rejections[0].sources,
        ["audit", "verification"]
    );
}

#[test]
fn v23_to_v24_migrates_creative_state_and_rejects_invalid_v24() {
    let mut v23 = v22_legacy_opening_fixture();
    v23["version"] = json!(23);
    v23["drama"]["directions"][0]["opening"] = json!({
        "setup": "begin",
        "comic_mechanism": "mech",
        "foil_or_ally": "foil",
        "sample_line": "line",
        "new_details": [],
        "actors": ["a"],
        "selection_actors": ["a"],
        "unresolved": "next"
    });
    v23["drama"]["ended"] = json!([]);
    v23["drama"]["creative"]["proposal_rejections"] = json!([]);

    let decoded = migrate_decode(&v23.to_string()).unwrap();
    assert_eq!(decoded.version, PlanningState::VERSION);
    let drama = decoded.drama.as_ref().unwrap();
    assert!(drama.creative.selected_comedy_beat.is_none());
    assert!(drama.creative.comedy_permission.is_none());
    assert!(drama.creative.running_gag.is_none());
    assert!(drama.creative.ended_running_gags.is_empty());
    assert!(
        serde_json::to_value(&drama.directions[0])
            .unwrap()
            .get("opening")
            .is_none()
    );

    let mut invalid_v24 = serde_json::to_value(&decoded).unwrap();
    invalid_v24["drama"]["creative"]["running_gag"] = json!({
        "id": "g1",
        "origin": "reactive_comedy",
        "premise": "p",
        "actors": [],
        "current_beat": 0,
        "prior_beats": [],
        "pending_beat_review": false,
        "pending_resolution": false,
        "status": "active",
        "end_reason": null,
        "source_turn": 1
    });
    assert!(PlanningState::decode(&invalid_v24.to_string()).is_err());
}

#[test]
fn v16_missing_proposal_feedback_is_initialized_by_explicit_migration() {
    let mut source = historical_planning::state(16);
    source["drama"]["creative"]
        .as_object_mut()
        .unwrap()
        .remove("proposal_rejections");
    let migrated = migrate_decode(&source.to_string()).unwrap();
    assert!(
        migrated
            .drama
            .unwrap()
            .creative
            .proposal_rejections
            .is_empty()
    );
}

#[path = "adv_direction.rs"]
mod adv_direction;
