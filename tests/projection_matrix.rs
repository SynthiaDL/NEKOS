//! Cross-component visibility matrix contract test.
//!
//! Builds ONE rich `PlanningState` + `WorldInputs` fixture containing open/closed events,
//! open/closed hooks, offscreen `background.actors`, turn-local `visible_changes`,
//! relationship characterization, environment/wish/comedy proposals, and proposal rejections,
//! then verifies every downstream consumer's exact visibility boundary in one place.

use nekos::components::{
    context::{HistorySelection, StoryContext, TranscriptTurn},
    planning::{
        RepetitionView,
        background::{BackgroundAction, BackgroundState, BackgroundUpdate, Perceptible},
        characterization::Chosen,
        drama::{
            ActivityCoupling, Direction, DirectionCore, DramaState, ExitKind, RetiredDirection,
            Selection, Status, events::*,
            realization::{Realization, Relationship, Scale},
        },
        output::WorldInputs,
        proposals::{
            Proposal, ProposalContent, ProposalRejection, RejectionRecord, RejectionScope, catalog,
        },
        relationship::Choice as RelationshipChoice,
        state::PlanningState,
    },
    review::{
        AuditId,
        client::AuditTask,
        config::{AuditConfig, AuditWorldMode, EphemeralBaseScope},
        inputs::{proposal_feedback_input, render_world_input as render_review_world_input},
        requests::{AuditInput, audit_request},
    },
    writing::{
        CheckedTurnDraft, TurnDraft,
        inputs::{TurnTiming, render_world_input as render_writer_world_input},
    },
};
use nekos_contracts::persistence::{ArchivedTurn, Session};
use std::collections::BTreeMap;

fn rich_fixture() -> (PlanningState, WorldInputs, StoryContext, CheckedTurnDraft) {
    let facets: Vec<nekos::components::planning::drama::Facet> =
        serde_json::from_str(include_str!("../prompts/drama-facets.json")).unwrap();
    let facet = &facets[0];

    let mut drama = DramaState::default();

    // Open, paused, and closed events.
    drama.creative.events.push(ActualEvent {
        id: "ev-open".into(),
        source_direction: Some("retired-open-dir".into()),
        actors: vec!["红豆".into()],
        cause: "open cause".into(),
        matter: "OPEN_EVENT_MATTER".into(),
        changes: vec!["open change".into()],
        unresolved: vec!["open unresolved".into()],
        player_dependency: None,
        status: EventStatus::Active,
        evidence: vec![Citation { turn: 2 }],
    });
    drama.creative.events.push(ActualEvent {
        id: "ev-paused".into(),
        source_direction: None,
        actors: vec!["椰子".into()],
        cause: "paused cause".into(),
        matter: "PAUSED_EVENT_MATTER".into(),
        changes: vec![],
        unresolved: vec![],
        player_dependency: None,
        status: EventStatus::Paused,
        evidence: vec![Citation { turn: 2 }],
    });
    drama.creative.events.push(ActualEvent {
        id: "ev-closed".into(),
        source_direction: Some("retired-closed-dir".into()),
        actors: vec!["巧克力".into()],
        cause: "closed cause".into(),
        matter: "CLOSED_EVENT_MATTER".into(),
        changes: vec!["closed change".into()],
        unresolved: vec![],
        player_dependency: None,
        status: EventStatus::Completed,
        evidence: vec![Citation { turn: 1 }],
    });

    // Retired directions: one referenced by an open event, one only by a closed event.
    for (id, turn) in [("retired-open-dir", 2), ("retired-closed-dir", 1)] {
        drama.ended.push(RetiredDirection {
            direction: Direction {
                core: DirectionCore {
                    id: id.into(),
                    selections: vec![Selection {
                        actor: "红豆".into(),
                        facet: facet.into(),
                        characterization: None,
                        stays_in: None,
                        realization: Realization {
                            scale: Scale::SingleBeat,
                            relationship: Relationship::Solo,
                        },
                    }],
                    created_turn: turn,
                    created_at: "2026-09-03T12:00:00+09:00".into(),
                    status: Status::Completed,
                    evidence: vec![],
                    reason: "archival".into(),
                },
                opening: None,
            },
            exit: ExitKind::Completed,
            turn,
            reason: "done".into(),
        });
    }

    // Active live direction (with characterization) & paused direction, plus weak activity coupling.
    drama.activity_coupling = Some(ActivityCoupling {
        current_step: "SECRET_WEAK_COUPLING_STEP".into(),
        strong_coupling: false,
    });
    drama.directions.push(Direction {
        core: DirectionCore {
            id: "SECRET_LIVE_DIR_ID".into(),
            selections: vec![Selection {
                actor: "红豆".into(),
                facet: facet.into(),
                characterization: Some(Chosen {
                    id: "SECRET_CHAR_ID".into(),
                    characterization: "CHAR_INTENT_TEXT".into(),
                }),
                stays_in: None,
                realization: Realization {
                    scale: Scale::SingleBeat,
                    relationship: Relationship::Solo,
                },
            }],
            created_turn: 3,
            created_at: "2026-09-03T12:05:00+09:00".into(),
            status: Status::Pending,
            evidence: vec![],
            reason: "drawn".into(),
        },
        opening: None,
    });
    drama.directions.push(Direction {
        core: DirectionCore {
            id: "SECRET_PAUSED_DIR_ID".into(),
            selections: vec![Selection {
                actor: "椰子".into(),
                facet: facet.into(),
                characterization: None,
                stays_in: None,
                realization: Realization {
                    scale: Scale::SingleBeat,
                    relationship: Relationship::Solo,
                },
            }],
            created_turn: 2,
            created_at: "2026-09-03T12:00:00+09:00".into(),
            status: Status::Paused,
            evidence: vec![],
            reason: "paused".into(),
        },
        opening: None,
    });

    // Open hook (unselected), proposed turn-3 setup, selected payoff hook, and closed (recovered) hook.
    drama.creative.hooks.push(Hook {
        id: "hk-open".into(),
        event_id: "ev-open".into(),
        proposal: HookCandidate {
            detail: "OPEN_HOOK_DETAIL".into(),
            existing_evidence: None,
            future_direction: "OPEN_HOOK_FUTURE".into(),
            earliest_time: None,
            required_conditions: vec![],
            invalidating_conditions: vec![],
        },
        status: HookStatus::Ready,
        evidence: vec![Citation { turn: 2 }],
        ready_since: Some(3),
        payoff_backoff_until_turn: None,
        created_turn: 2,
    });
    drama.creative.hooks.push(Hook {
        id: "hk-proposed".into(),
        event_id: "ev-closed".into(),
        proposal: HookCandidate {
            detail: "PROPOSED_SETUP_DETAIL".into(),
            existing_evidence: None,
            future_direction: "SECRET_SETUP_FUTURE".into(),
            earliest_time: None,
            required_conditions: vec!["SECRET_SETUP_REQ".into()],
            invalidating_conditions: vec!["SECRET_SETUP_INV".into()],
        },
        status: HookStatus::Proposed,
        evidence: vec![],
        ready_since: None,
        payoff_backoff_until_turn: None,
        created_turn: 3,
    });
    drama.creative.hooks.push(Hook {
        id: "hk-payoff".into(),
        event_id: "ev-open".into(),
        proposal: HookCandidate {
            detail: "SELECTED_PAYOFF_DETAIL".into(),
            existing_evidence: Some(Citation { turn: 2 }),
            future_direction: "SECRET_PAYOFF_FUTURE".into(),
            earliest_time: None,
            required_conditions: vec!["SECRET_PAYOFF_REQ".into()],
            invalidating_conditions: vec!["SECRET_PAYOFF_INV".into()],
        },
        status: HookStatus::Ready,
        evidence: vec![Citation { turn: 2 }],
        ready_since: Some(3),
        payoff_backoff_until_turn: Some(2),
        created_turn: 2,
    });
    drama.creative.selected_payoff = Some(SelectedPayoff {
        hook_id: "hk-payoff".into(),
        opening: Opening {
            beginning: "PAYOFF_OPENING_BEGINNING".into(),
            new_details: vec![],
            actors: vec!["红豆".into()],
            selection_actors: vec!["红豆".into()],
            unresolved: "PAYOFF_OPENING_UNRESOLVED".into(),
        },
    });
    drama.creative.hooks.push(Hook {
        id: "hk-closed".into(),
        event_id: "ev-closed".into(),
        proposal: HookCandidate {
            detail: "CLOSED_HOOK_DETAIL".into(),
            existing_evidence: None,
            future_direction: "CLOSED_HOOK_FUTURE".into(),
            earliest_time: None,
            required_conditions: vec![],
            invalidating_conditions: vec![],
        },
        status: HookStatus::Recovered,
        evidence: vec![Citation { turn: 1 }],
        ready_since: Some(2),
        payoff_backoff_until_turn: None,
        created_turn: 1,
    });
    drama.creative.proposal_rejections = vec![
        RejectionRecord {
            turn: 1,
            sources: vec!["audit:stale".into()],
            rejection: ProposalRejection {
                proposal_ref: "payoff:hk-closed:turn-1".into(),
                scope: RejectionScope::CurrentProposal,
                faulty_premise: "STALE_REJECTION_PREMISE".into(),
                basis: "STALE_REJECTION_BASIS".into(),
            },
            original: Proposal {
                reference: "payoff:hk-closed:turn-1".into(),
                content: ProposalContent::Payoff {
                    hook_id: "hk-closed".into(),
                    opening: Opening {
                        beginning: "old".into(),
                        new_details: vec![],
                        actors: vec!["巧克力".into()],
                        selection_actors: vec!["巧克力".into()],
                        unresolved: "old".into(),
                    },
                },
            },
        },
        RejectionRecord {
            turn: 3,
            sources: vec!["SECRET_REJECTION_SOURCE".into()],
            rejection: ProposalRejection {
                proposal_ref: "payoff:hk-payoff:turn-3".into(),
                scope: RejectionScope::CurrentProposal,
                faulty_premise: "ACTIVE_REJECTION_PREMISE".into(),
                basis: "ACTIVE_REJECTION_BASIS".into(),
            },
            original: Proposal {
                reference: "payoff:hk-payoff:turn-3".into(),
                content: ProposalContent::Payoff {
                    hook_id: "hk-payoff".into(),
                    opening: Opening {
                        beginning: "old".into(),
                        new_details: vec![],
                        actors: vec!["红豆".into()],
                        selection_actors: vec!["红豆".into()],
                        unresolved: "old".into(),
                    },
                },
            },
        },
    ];

    // Proposals (comedy beat, environment, wish).
    drama.creative.selected_comedy_beat = Some(SelectedComedyBeat {
        id: "beat-1".into(),
        kind: StandaloneComedyKind::Escalation {
            gag_id: "SECRET_GAG_ID".into(),
        },
        opening: ComedyOpening {
            mode: ComedyBeatMode::Closing,
            setup: "COMEDY_BEAT_SETUP".into(),
            foil_or_ally: Some("椰子".into()),
            key_line: "COMEDY_KEY_LINE".into(),
            new_details: vec![],
            actors: vec!["红豆".into()],
            selection_actors: vec![],
            unresolved: "COMEDY_UNRESOLVED".into(),
            gag_premise: Some("SECRET_GAG_PREMISE".into()),
        },
    });
    drama.creative.selected_environment = Some(SelectedEnvironmentProposal {
        id: "env-1".into(),
        trigger_kind: EnvironmentTriggerKind::Entry,
        departure_tier: EnvironmentTier::Offbeat,
        condition: "ENV_PROPOSAL_COND".into(),
        sensory_details: vec!["ENV_SENSORY_DETAIL".into()],
        source_turn: 3,
    });
    drama.creative.wishes.push(CharacterWish {
        id: "wish-1".into(),
        owner: "椰子".into(),
        preferred_partner: Some("红豆".into()),
        facet_id: facet.id.clone(),
        wish: "WISH_PROPOSAL_TEXT".into(),
        origin_turn: 3,
        status: WishStatus::Dormant,
        surfaced_turn: None,
        unperformed_attempts: 0,
        closed_reason: None,
    });
    drama.creative.selected_wish = Some(SelectedWish {
        wish_id: "wish-1".into(),
        surface_mode: WishSurfaceMode::ActNow,
    });

    // Offscreen background state + foreground.
    let mut actors = BTreeMap::new();
    actors.insert(
        "巧克力".into(),
        BackgroundAction {
            actor: "巧克力".into(),
            location: "一楼浴室".into(),
            action: "OFFSCREEN_PRIVATE_ACTION".into(),
        },
    );
    let background = BackgroundState {
        actors,
        foreground: vec!["红豆".into(), "椰子".into()],
    };

    let mut state = PlanningState {
        through_time: Some("2026-09-03T12:05:00+09:00".into()),
        background,
        drama: Some(drama),
        ..PlanningState::default()
    };
    state.relationships.choice = Some(RelationshipChoice {
        turn: 3,
        group_id: "SECRET_REL_GROUP".into(),
        actor: "红豆".into(),
        counterpart: "椰子".into(),
        candidate_id: "SECRET_REL_CANDIDATE".into(),
        characterization: "REL_CHAR_TEXT".into(),
    });

    let inputs = WorldInputs::from_background(BackgroundUpdate {
        target_time: "2026-09-03T12:05:00+09:00".into(),
        foreground: vec!["红豆".into(), "椰子".into()],
        updates: vec![BackgroundAction {
            actor: "巧克力".into(),
            location: "一楼浴室".into(),
            action: "OFFSCREEN_PRIVATE_ACTION".into(),
        }],
        visible: vec![Perceptible {
            actor: "巧克力".into(),
            observation: "VISIBLE_DEPARTURE_OBS".into(),
            perception_basis: "SECRET_PERCEPTION_BASIS".into(),
        }],
    })
    .with_timing("2026-09-03T12:00:00+09:00", "2026-09-03T12:05:00+09:00");

    let story = StoryContext {
        session: Session {
            id: "sess-matrix".into(),
            player_character: "嘉祥".into(),
            scene_id: None,
            fork_origin: None,
            last_turn_id: Some("turn-2".into()),
            context_revision: 0,
        },
        current_time: "2026-09-03T12:05:00+09:00".into(),
        scene_context: "客厅场景".into(),
        transcript: vec![TranscriptTurn {
            turn: ArchivedTurn {
                id: "turn-2".into(),
                session_id: "sess-matrix".into(),
                parent_turn_id: None,
                request_id: "req-2".into(),
                turn_sequence: 2,
                user_input: "嘉祥：晚安。".into(),
                end_time: "2026-09-03T12:00:00+09:00".into(),
            },
            narrative: "红豆：晚安。".into(),
        }],
    };
    let draft = TurnDraft::new(2, "红豆：CANDIDATE_NARRATIVE".into())
        .check("嘉祥")
        .unwrap();

    (state, inputs, story, draft)
}

#[test]
fn cross_component_visibility_matrix_enforces_exact_boundaries() {
    let (state, inputs, story, draft) = rich_fixture();
    let turn = 3;
    let drama = state.drama.as_ref().unwrap();
    let proposals = catalog(drama, turn);
    let metadata = proposal_feedback_input(&proposals, &drama.creative.proposal_rejections);

    let writer = render_writer_world_input(
        inputs.writing_view(Some(&state), turn),
        inputs.timing().map(|t| TurnTiming {
            previous_time: t.previous_time(),
            narrative_start: t.narrative_start(),
        }),
    )
    .unwrap();

    let review_view = state.review_view(turn, &inputs.background().visible);
    let review_world =
        render_review_world_input(Some(&inputs), Some(&review_view)).unwrap() + &metadata;

    let audit_with_world = audit_request(
        &AuditConfig {
            id: AuditId::new("continuity_reality").unwrap(),
            task: AuditTask::Continuity,
            instructions: "check".into(),
            task_instructions: String::new(),
            history: HistorySelection::Full,
            world: AuditWorldMode::Review,
            ephemeral_base_scope: EphemeralBaseScope::Shared("review_full".into()),
        },
        AuditInput {
            context: &story,
            user_input: "嘉祥：好。",
            draft: &draft,
            world_context_text: &review_world,
            attempt_id: "att-1",
            request_id: "req-3",
        },
    )
    .context
    .input
    .text()
    .into_owned();

    let audit_without_world = audit_request(
        &AuditConfig {
            id: AuditId::new("self_reference").unwrap(),
            task: AuditTask::General,
            instructions: "check".into(),
            task_instructions: String::new(),
            history: HistorySelection::Recent { turns: 5 },
            world: AuditWorldMode::None,
            ephemeral_base_scope: EphemeralBaseScope::None,
        },
        AuditInput {
            context: &story,
            user_input: "嘉祥：好。",
            draft: &draft,
            world_context_text: &review_world,
            attempt_id: "att-1",
            request_id: "req-3",
        },
    )
    .context
    .input
    .text()
    .into_owned();

    let repetition = serde_json::to_string(&RepetitionView {
        writing: inputs.writing_view(Some(&state), turn),
        proposals: proposals.iter().map(Proposal::reference_view).collect(),
        active_running_gag: None,
    })
    .unwrap();

    let options = serde_json::to_string(&state.options_view(8)).unwrap();

    // 1. Closed historical events/hooks and internal planner secrets must NOT leak anywhere.
    for (name, payload) in [
        ("writer", &writer),
        ("review", &review_world),
        ("audit(world=review)", &audit_with_world),
        ("audit(world=none)", &audit_without_world),
        ("repetition", &repetition),
        ("options", &options),
    ] {
        for forbidden in [
            "CLOSED_EVENT_MATTER",
            "CLOSED_HOOK_DETAIL",
            "retired-closed-dir",
            "SECRET_REL_GROUP",
            "SECRET_REL_CANDIDATE",
        ] {
            assert!(
                !payload.contains(forbidden),
                "{name} unexpectedly contains {forbidden}"
            );
        }
    }
    // Internal proposal & planner metadata stay out of Writer, Repetition, Options, and world=none
    // (Review's world view and `proposal_catalog` intentionally carry full facts/premises for audits).
    for (name, payload) in [
        ("writer", &writer),
        ("audit(world=none)", &audit_without_world),
        ("repetition", &repetition),
        ("options", &options),
    ] {
        for forbidden in [
            "SECRET_GAG_PREMISE",
            "departure_tier",
            "SECRET_PERCEPTION_BASIS",
            "perception_basis",
            "SECRET_SETUP_FUTURE",
            "SECRET_SETUP_REQ",
            "SECRET_SETUP_INV",
            "SECRET_PAYOFF_FUTURE",
            "SECRET_PAYOFF_REQ",
            "SECRET_PAYOFF_INV",
            "SECRET_CHAR_ID",
            "SECRET_LIVE_DIR_ID",
            "SECRET_PAUSED_DIR_ID",
            "SECRET_WEAK_COUPLING_STEP",
            "STALE_REJECTION_PREMISE",
            "SECRET_REJECTION_SOURCE",
            "payoff_backoff_until_turn",
            "ready_since",
            "invalidating_conditions",
            "required_conditions",
            "future_direction",
            "selection_actors",
            "source_direction",
            "direction_id",
            "proposal_ref",
        ] {
            assert!(
                !payload.contains(forbidden),
                "{name} unexpectedly contains {forbidden}"
            );
        }
    }
    assert!(!writer.contains("SECRET_GAG_ID"));
    assert!(!options.contains("SECRET_GAG_ID"));
    assert!(!audit_without_world.contains("SECRET_GAG_ID"));

    // 2. Visibility matrix: (token, expected in [writer, audit(review), audit(none), repetition, options]).
    let matrix: &[(&str, [bool; 5])] = &[
        // Offscreen private state & perception basis: Review only.
        ("OFFSCREEN_PRIVATE_ACTION", [false, true, false, false, false]),
        ("SECRET_PERCEPTION_BASIS", [false, true, false, false, false]),
        // Turn-local visible departure observation: aligned across Writer, Review, and Repetition.
        ("VISIBLE_DEPARTURE_OBS", [true, true, false, true, false]),
        // Open & paused events: Writer, Review, Repetition, Options (not world=none).
        ("OPEN_EVENT_MATTER", [true, true, false, true, true]),
        ("PAUSED_EVENT_MATTER", [true, true, false, true, true]),
        // Unselected open hook & full proposal catalog: Review only.
        ("OPEN_HOOK_DETAIL", [false, true, false, false, false]),
        ("proposal_catalog", [false, true, false, false, false]),
        // Proposed setup & selected payoff expose detail/opening to Writer/Repetition,
        // while future_direction / conditions stay Review-only.
        ("PROPOSED_SETUP_DETAIL", [true, true, false, true, false]),
        ("SECRET_SETUP_FUTURE", [false, true, false, false, false]),
        ("SECRET_SETUP_INV", [false, true, false, false, false]),
        ("SELECTED_PAYOFF_DETAIL", [true, true, false, true, false]),
        ("PAYOFF_OPENING_BEGINNING", [true, true, false, true, false]),
        ("SECRET_PAYOFF_FUTURE", [false, true, false, false, false]),
        // Direction characterization text is visible, while internal IDs & weak coupling stay Review-only.
        ("CHAR_INTENT_TEXT", [true, true, false, true, false]),
        ("SECRET_CHAR_ID", [false, true, false, false, false]),
        ("SECRET_WEAK_COUPLING_STEP", [false, true, false, false, false]),
        // Rejection scoping: active/same-turn premise reaches Writer; stale turn-1 rejection stays Review-only.
        ("ACTIVE_REJECTION_PREMISE", [true, true, false, true, false]),
        ("STALE_REJECTION_PREMISE", [false, true, false, false, false]),
        // Active turn proposals: Writer, Review, Repetition (never Options or world=none).
        ("ENV_PROPOSAL_COND", [true, true, false, true, false]),
        ("WISH_PROPOSAL_TEXT", [true, true, false, true, false]),
        ("REL_CHAR_TEXT", [true, true, false, true, false]),
        // Candidate narrative: only in audit requests.
        ("CANDIDATE_NARRATIVE", [false, true, true, false, false]),
    ];

    let views = [
        ("writer", &writer),
        ("audit(world=review)", &audit_with_world),
        ("audit(world=none)", &audit_without_world),
        ("repetition", &repetition),
        ("options", &options),
    ];

    for (token, expected) in matrix {
        for ((view_name, payload), &should_see) in views.iter().zip(expected.iter()) {
            assert_eq!(
                payload.contains(token),
                should_see,
                "visibility mismatch for `{token}` in `{view_name}` (expected present={should_see})"
            );
        }
    }

    // 3. Retired direction referenced by an open event is preserved in ReviewView.
    assert!(review_world.contains("retired-open-dir"));
}
