use nekos::components::planning::drama::DramaState;
use nekos::components::planning::drama::events::*;
use nekos::components::planning::proposals::*;
use nekos::components::planning::state::PlanningState;
use serde_json::json;

fn render_inputs(
    inputs: Option<&nekos::components::planning::output::WorldInputs>,
    snapshot: Option<&PlanningState>,
    proposals: &[Proposal],
    records: &[RejectionRecord],
    turn: usize,
) -> nekos::Result<(String, String)> {
    let metadata = nekos::components::review::inputs::proposal_feedback_input(proposals, records);
    let writer = match inputs {
        Some(inputs) => nekos::components::writing::inputs::render_world_input(
            inputs.writing_view(snapshot, turn),
            inputs
                .timing()
                .map(|t| nekos::components::writing::inputs::TurnTiming {
                    previous_time: t.previous_time(),
                    narrative_start: t.narrative_start(),
                }),
        )?,
        None => String::new(),
    };
    let authority = nekos::components::review::inputs::render_world_input(
        inputs,
        snapshot.map(|state| state.review_view(turn)).as_ref(),
    )?;
    Ok((writer, authority + &metadata))
}

fn fixture() -> DramaState {
    let mut s = DramaState::default();
    s.creative.events.push(ActualEvent {
        id: "recipe".into(),
        source_direction: None,
        actors: vec!["红豆".into()],
        cause: "嘉祥旧配方的批注".into(),
        matter: "红豆不满当面认可私下批评".into(),
        changes: vec![],
        unresolved: vec![],
        player_dependency: None,
        status: EventStatus::Completed,
        evidence: vec![Citation { turn: 1 }],
    });
    s.creative.hooks.push(Hook {
        id: "approval".into(),
        event_id: "recipe".into(),
        proposal: HookCandidate {
            detail: "配方背面有红豆当年的批准记录".into(),
            existing_evidence: None,
            future_direction: "用批准记录揭穿红豆对嘉祥的抱怨".into(),
            earliest_time: None,
            required_conditions: vec!["翻到背面".into()],
            invalidating_conditions: vec![],
        },
        status: HookStatus::Ready,
        evidence: vec![Citation { turn: 2 }],
        ready_since: Some(3),
        created_turn: 2,
        reason: "记录已见".into(),
    });
    s.creative.selected_payoff = Some(nekos::components::planning::drama::events::SelectedPayoff {
        hook_id: "approval".into(),
        opening: Opening {
            beginning: "红豆自己批准过，大家揭穿她嘴硬".into(),
            new_details: vec![],
            actors: vec!["红豆".into()],
            selection_actors: vec!["红豆".into()],
            unresolved: "红豆如何认错".into(),
        },
    });
    s
}
fn rejection(scope: RejectionScope) -> ProposalRejection {
    ProposalRejection {
        proposal_ref: "payoff:approval:turn-3".into(),
        scope,
        faulty_premise: "红豆批准配方就不能抱怨嘉祥当面认可私下批评".into(),
        basis: "批准记录与她的抱怨并不矛盾".into(),
    }
}
#[test]
fn rejected_payoff_preserves_real_facts_and_another_recovery_opportunity() {
    let mut s = fixture();
    let before = s.clone();
    let proposals = catalog(&s, 3);
    let mut records = vec![];
    merge_rejections(
        &mut records,
        &proposals,
        &[rejection(RejectionScope::CurrentProposal)],
        "audit:stable_character",
        3,
    )
    .unwrap();
    apply(&mut s, &records);
    assert!(s.creative.selected_payoff.is_none());
    assert!(s.creative.selected_payoff.is_none());
    assert_eq!(s.creative.ready_hook().unwrap().id, "approval");
    assert_eq!(s.creative.events, before.creative.events);
    assert_eq!(s.creative.hooks, before.creative.hooks);
    apply(&mut s, &records);
    assert_eq!(s.creative.proposal_rejections.len(), 1);
}
#[test]
fn rejecting_future_plan_stops_recovery_without_erasing_established_detail() {
    let mut s = fixture();
    let before = s.clone();
    let mut records = vec![];
    merge_rejections(
        &mut records,
        &catalog(&s, 3),
        &[rejection(RejectionScope::FuturePlan {
            impact: "future impact".into(),
        })],
        "verification",
        3,
    )
    .unwrap();
    apply(&mut s, &records);
    assert!(s.creative.ready_hook().is_none());
    assert_eq!(s.creative.hooks, before.creative.hooks);
    assert_eq!(s.creative.events, before.creative.events);
    let world = PlanningState {
        drama: Some(s),
        ..Default::default()
    };
    let (writer, authority) = render_inputs(
        Some(
            &nekos::components::planning::output::WorldInputs::from_background(
                nekos::components::planning::background::BackgroundUpdate {
                    target_time: "clock".into(),
                    foreground: vec![],
                    updates: vec![],
                    visible: vec![],
                },
            )
            .with_timing("previous", "clock"),
        ),
        Some(&world),
        &catalog(&before, 3),
        &records,
        3,
    )
    .unwrap();
    let view: serde_json::Value = serde_json::from_str(
        authority
            .lines()
            .find(|line| line.starts_with('{'))
            .unwrap(),
    )
    .unwrap();
    assert!(view["drama"]["creative"]["hooks"][0]["proposal"]["future_direction"].is_null());
    assert!(!writer.contains("红豆如何认错"));
    assert!(writer.contains("clock"));
    assert!(authority.contains("配方背面有红豆当年的批准记录"));
    assert!(!authority.contains("\"original\""));
}
#[test]
fn setup_rejection_does_not_cancel_parent_event_and_is_hidden_from_writer() {
    let mut s = fixture();
    s.creative.hooks[0].status = HookStatus::Proposed;
    s.creative.selected_payoff = None;
    let mut r = rejection(RejectionScope::CurrentProposal);
    r.proposal_ref = "setup:approval:turn-2".into();
    let mut records = vec![];
    merge_rejections(&mut records, &catalog(&s, 2), &[r], "audit", 2).unwrap();
    apply(&mut s, &records);
    assert_eq!(s.creative.events.len(), 1);
    assert!(
        serde_json::to_value(s.writer_projection(2)).unwrap()["optional_setups"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    // A later independently established detail is allowed to survive.
    s.creative.hooks[0].status = HookStatus::Established;
    assert!(!s.creative.hook_plan_blocked("approval"));
}
#[test]
fn reject_invalid_or_contradictory_feedback_and_merge_duplicate_audits() {
    let s = fixture();
    let proposals = catalog(&s, 3);
    let r = rejection(RejectionScope::CurrentProposal);
    assert!(check_rejections(std::slice::from_ref(&r), &proposals, false).is_err());
    let mut invalid = r.clone();
    invalid.proposal_ref = "payoff:missing".into();
    assert!(check_rejections(&[invalid], &proposals, true).is_err());
    let mut invalid = rejection(RejectionScope::FuturePlan {
        impact: "future impact".into(),
    });
    invalid.scope = RejectionScope::FuturePlan {
        impact: String::new(),
    };
    assert!(check_rejections(&[invalid], &proposals, true).is_err());
    let mut records = vec![];
    merge_rejections(&mut records, &proposals, std::slice::from_ref(&r), "a", 3).unwrap();
    merge_rejections(&mut records, &proposals, &[r], "b", 3).unwrap();
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].sources, ["a", "b"]);
}
#[test]
fn old_saved_states_and_old_corrector_payloads_default_to_no_rejections() {
    let mut value = json!(PlanningState::default());
    value["version"] = json!(16);
    value["drama"]["creative"]
        .as_object_mut()
        .unwrap()
        .remove("proposal_rejections");
    let world = PlanningState::decode(&value.to_string()).unwrap();
    assert!(world.drama.unwrap().creative.proposal_rejections.is_empty());
    let audit: nekos::components::review::types::AuditResult =
        serde_json::from_value(json!({"requires_revision":false,"review":"通过"})).unwrap();
    let verification: nekos::components::review::types::VerificationResult =
        serde_json::from_value(json!({"passed":true,"review":"通过"})).unwrap();
    assert!(audit.proposal_rejections.is_empty() && verification.proposal_rejections.is_empty());
}

#[test]
fn opening_rejection_removes_only_creative_plan_and_preserves_actual_event() {
    use nekos::components::planning::drama::Direction;
    use nekos::components::planning::drama::DirectionCore;
    use nekos::components::planning::drama::Status;
    for scope in [
        RejectionScope::CurrentProposal,
        RejectionScope::FuturePlan {
            impact: "future impact".into(),
        },
    ] {
        let mut s = fixture();
        s.directions.push(Direction {
            opening: Some(nekos::components::planning::drama::events::ComedyOpening {
                mode: ComedyBeatMode::Closing,
                setup: "setup".into(),
                comic_mechanism: "mechanism".into(),
                foil_or_ally: Some("foil".into()),
                key_line: "line".into(),
                new_details: vec![],
                actors: vec!["a".into()],
                selection_actors: vec!["a".into()],
                unresolved: "next".into(),
                gag_premise: None,
            }),
            core: DirectionCore {
                id: "recipe-direction".into(),
                selections: vec![],
                created_turn: 3,
                created_at: "2026-09-03T12:00:00+09:00".into(),
                status: Status::Pending,
                evidence: vec![],
                reason: String::new(),
            },
        });
        s.creative.events[0].source_direction = Some("recipe-direction".into());
        let before = s.creative.events.clone();
        let mut r = rejection(scope.clone());
        r.proposal_ref = "opening:recipe-direction:turn-3".into();
        let mut records = vec![];
        merge_rejections(&mut records, &catalog(&s, 3), &[r], "audit", 3).unwrap();
        apply(&mut s, &records);
        assert_eq!(s.creative.events, before);
        assert!(s.directions.iter().all(|d| d.opening.is_none()));
        assert_eq!(s.directions.len(), 1);
        assert!(s.ended.is_empty());
        apply(&mut s, &records);
        assert_eq!(s.directions.len(), 1);
        assert!(s.ended.is_empty());
    }
}
#[test]
fn later_payoff_has_a_fresh_reference_and_carries_rejection_to_designer() {
    let mut s = fixture();
    let original = catalog(&s, 3);
    let mut records = vec![];
    merge_rejections(
        &mut records,
        &original,
        &[rejection(RejectionScope::CurrentProposal)],
        "audit",
        3,
    )
    .unwrap();
    apply(&mut s, &records);
    s.creative.selected_payoff = Some(nekos::components::planning::drama::events::SelectedPayoff {
        hook_id: "approval".into(),
        opening: Opening {
            beginning: "看见自己的试吃记录，红豆想起当年的口味".into(),
            new_details: vec![],
            actors: vec!["红豆".into()],
            selection_actors: vec!["红豆".into()],
            unresolved: "现在想怎么改配方".into(),
        },
    });
    let next = catalog(&s, 4);
    assert_ne!(next[0].reference, original[0].reference);
    let world = PlanningState {
        drama: Some(s),
        ..Default::default()
    };
    let inputs = nekos::components::planning::output::WorldInputs::from_background(
        nekos::components::planning::background::BackgroundUpdate {
            target_time: "clock".into(),
            foreground: vec![],
            updates: vec![],
            visible: vec![],
        },
    );
    let (writer, _) = render_inputs(Some(&inputs), Some(&world), &next, &records, 4).unwrap();
    assert!(writer.contains("现在想怎么改配方"));
    assert!(writer.contains("批准记录与她的抱怨并不矛盾"));
    assert!(!writer.contains("\"rejected\":true"));
}

#[test]
fn feedback_preserves_distinct_grounds_and_literal_source_labels() {
    let mut state = fixture();
    let proposals = catalog(&state, 3);
    let first = rejection(RejectionScope::CurrentProposal);
    let mut shorter = first.clone();
    shorter.basis = first.basis.chars().take(2).collect();
    let mut records = Vec::new();
    merge_rejections(
        &mut records,
        &proposals,
        std::slice::from_ref(&first),
        "audit,a",
        3,
    )
    .unwrap();
    merge_rejections(
        &mut records,
        &proposals,
        std::slice::from_ref(&first),
        "audit,a",
        3,
    )
    .unwrap();
    merge_rejections(&mut records, &proposals, &[first, shorter], "audit", 3).unwrap();
    assert_eq!(records.len(), 2);
    assert_eq!(records[0].sources, ["audit,a", "audit"]);
    assert_eq!(records[1].sources, ["audit"]);
    apply(&mut state, &records);
    apply(&mut state, &records);
    assert_eq!(state.creative.proposal_rejections, records);
}

#[test]
fn future_impacts_and_sources_survive_incremental_state_application() {
    let mut state = fixture();
    let proposals = catalog(&state, 3);
    let first = rejection(RejectionScope::FuturePlan {
        impact: "first consequence".into(),
    });
    let mut second = first.clone();
    second.scope = RejectionScope::FuturePlan {
        impact: "different consequence".into(),
    };
    for (value, source) in [(first.clone(), "a"), (second, "b"), (first, "c")] {
        let mut records = vec![];
        merge_rejections(&mut records, &proposals, &[value], source, 3).unwrap();
        apply(&mut state, &records);
    }
    assert_eq!(state.creative.proposal_rejections.len(), 2);
    assert_eq!(state.creative.proposal_rejections[0].sources, ["a", "c"]);
    assert_eq!(state.creative.proposal_rejections[1].sources, ["b"]);
}

#[test]
fn historical_feedback_sources_are_migrated_only_when_loading_worlds() {
    let mut state = fixture();
    let r = rejection(RejectionScope::CurrentProposal);
    let proposals = catalog(&state, 3);
    merge_rejections(
        &mut state.creative.proposal_rejections,
        &proposals,
        &[r],
        "audit",
        3,
    )
    .unwrap();
    let world = PlanningState {
        drama: Some(state),
        ..PlanningState::default()
    };
    let mut raw = json!(world);
    raw["version"] = json!(16);
    let record = raw["drama"]["creative"]["proposal_rejections"][0]
        .as_object_mut()
        .unwrap();
    record.remove("sources");
    record.insert("source".into(), json!("audit,verification"));
    assert!(serde_json::from_value::<PlanningState>(raw.clone()).is_err());
    let loaded = PlanningState::decode(&raw.to_string()).unwrap();
    assert_eq!(
        loaded.drama.unwrap().creative.proposal_rejections[0].sources,
        ["audit", "verification"]
    );
}

fn check_rejections(
    rejections: &[ProposalRejection],
    proposals: &[Proposal],
    revision: bool,
) -> nekos::components::error::Result<Rejections<RejectionsChecked>> {
    Rejections::new(rejections.to_vec()).check(&ProposalCatalog::new(proposals.to_vec()), revision)
}
fn merge_rejections(
    records: &mut Vec<RejectionRecord>,
    proposals: &[Proposal],
    rejections: &[ProposalRejection],
    source: &str,
    turn: usize,
) -> nekos::components::error::Result<()> {
    check_rejections(rejections, proposals, true)?.merge_into(records, source, turn);
    Ok(())
}

#[test]
fn projection_dedup_and_internal_field_isolation_across_writer_review_and_repetition() {
    use nekos::components::planning::{
        RepetitionView,
        background::BackgroundUpdate,
        drama::{Direction, DirectionCore, Status},
        output::WorldInputs,
    };

    let mut s = fixture();
    s.directions.push(Direction {
        core: DirectionCore {
            id: "dir-1".into(),
            selections: vec![],
            created_turn: 3,
            created_at: "2026-09-03T12:00:00+09:00".into(),
            status: Status::Pending,
            evidence: vec![],
            reason: String::new(),
        },
        opening: Some(ComedyOpening {
            mode: ComedyBeatMode::Volley,
            setup: "把点心盒当成机密".into(),
            comic_mechanism: "SECRET_COMIC_MECHANISM".into(),
            foil_or_ally: Some("香草冷面拆穿".into()),
            key_line: "这是机密点心！".into(),
            new_details: vec![],
            actors: vec!["红豆".into()],
            selection_actors: vec!["红豆".into()],
            unresolved: "香草是否接招".into(),
            gag_premise: Some("SECRET_GAG_PREMISE".into()),
        }),
    });
    s.creative.selected_comedy_beat = Some(SelectedComedyBeat {
        id: "beat-1".into(),
        kind: StandaloneComedyKind::Escalation {
            gag_id: "SECRET_GAG_ID".into(),
        },
        opening: ComedyOpening {
            mode: ComedyBeatMode::Closing,
            setup: "加码收尾".into(),
            comic_mechanism: "SECRET_BEAT_MECHANISM".into(),
            foil_or_ally: None,
            key_line: "直接封箱！".into(),
            new_details: vec![],
            actors: vec!["红豆".into()],
            selection_actors: vec![],
            unresolved: "收束".into(),
            gag_premise: None,
        },
    });
    s.creative.selected_environment = Some(SelectedEnvironmentProposal {
        id: "env-1".into(),
        trigger_kind: EnvironmentTriggerKind::Entry,
        departure_tier: EnvironmentTier::Offbeat,
        condition: "海风吹进窗台".into(),
        sensory_details: vec!["窗帘轻轻鼓起".into()],
        source_turn: 3,
    });
    let proposals = catalog(&s, 3);
    let mut records = vec![];
    merge_rejections(
        &mut records,
        &proposals,
        &[rejection(RejectionScope::CurrentProposal)],
        "audit",
        3,
    )
    .unwrap();
    apply(&mut s, &records);

    let world = PlanningState {
        drama: Some(s),
        ..Default::default()
    };
    let inputs = WorldInputs::from_background(BackgroundUpdate {
        target_time: "2026-09-03T12:05:00+09:00".into(),
        foreground: vec!["红豆".into()],
        updates: vec![],
        visible: vec![],
    })
    .with_timing("2026-09-03T12:00:00+09:00", "2026-09-03T12:05:00+09:00");

    let next_proposals = catalog(world.drama.as_ref().unwrap(), 3);
    let (writer, review) = render_inputs(
        Some(&inputs),
        Some(&world),
        &next_proposals,
        &world.drama.as_ref().unwrap().creative.proposal_rejections,
        3,
    )
    .unwrap();

    // 1. writer_world_input must NOT contain proposal_catalog, hidden internal fields, or duplicate proposal_rejections.
    assert!(!writer.contains("## 创作提案审查引用与否决反馈"));
    assert!(!writer.contains("proposal_catalog"));
    assert!(!writer.contains("SECRET_COMIC_MECHANISM"));
    assert!(!writer.contains("SECRET_BEAT_MECHANISM"));
    assert!(!writer.contains("SECRET_GAG_PREMISE"));
    assert!(!writer.contains("SECRET_GAG_ID"));
    assert!(!writer.contains("departure_tier"));
    assert_eq!(writer.matches("\"proposal_rejections\"").count(), 1);

    // 2. review_world_input contains proposal_rejections only once (under metadata, not duplicated in creative).
    assert!(review.contains("## 创作提案审查引用与否决反馈"));
    assert_eq!(review.matches("\"proposal_rejections\"").count(), 1);

    // 3. RepetitionView JSON contains proposals[].reference without duplicating proposal content.
    let rep_view = RepetitionView {
        writing: inputs.writing_view(Some(&world), 3),
        proposals: next_proposals
            .iter()
            .map(Proposal::reference_view)
            .collect(),
        active_running_gag: None,
    };
    let rep_json: serde_json::Value = serde_json::to_value(&rep_view).unwrap();
    let rep_text = rep_json.to_string();
    assert!(!rep_text.contains("SECRET_COMIC_MECHANISM"));
    assert!(!rep_text.contains("SECRET_GAG_PREMISE"));
    let rep_proposals = rep_json["proposals"].as_array().unwrap();
    assert!(!rep_proposals.is_empty());
    for item in rep_proposals {
        assert!(item["reference"].is_string());
        assert!(item.get("content").is_none());
    }
}
