//! Cross-component visibility matrix contract test.
//!
//! Builds ONE rich `PlanningState` + `WorldInputs` fixture containing open/closed events,
//! open/closed hooks, offscreen `background.actors`, turn-local `visible_changes`,
//! relationship characterization, environment/wish/comedy proposals, and proposal rejections,
//! then verifies every downstream consumer's exact visibility boundary in one place.

#[path = "support/planning_config.rs"]
mod planning_config;

#[path = "support/adv_portraits.rs"]
mod adv_portraits;
#[path = "support/catalog.rs"]
mod catalog_fixture;
use nekos::components::{
    context::{HistoryPolicy, PrefixScope, SnapshotIsolation, StoryContext, TranscriptTurn, TurnContext},
    planning::{
        PlanReview, PlanningTask, WorldPlanningSession,
        background::{
            BackgroundAction, BackgroundState, BackgroundUpdate, BackgroundUpdateRecord,
            OffscreenActorState, OffscreenExit,
            OffscreenExitReason, Perceptible,
        },
        characterization::Chosen,
        drama::{
            ActivityCoupling, Appearance, AppearanceBatch, Direction, DirectionCore, DramaState,
            ExitKind, RetiredDirection, Selection, Status,
            activity::{
                Activity, ActivityScene, DurationBasis, Span, State as ActivityState,
                Turn as ActivityTurn,
            },
            events::*,
            realization::{Realization, Relationship, Scale},
        },
        output::WorldInputs,
        proposals::{
            Proposal, ProposalCatalog, ProposalContent, ProposalRejection, RejectionRecord,
            RejectionScope, Rejections, catalog, review_feedback_view,
        },
        relationship::Choice as RelationshipChoice,
        state::PlanningState,
    },
    review::{
        AuditId,
        client::AuditTask,
        config::{AuditConfig, AuditWorldMode},
        inputs::{
            VerificationCallInput, proposal_feedback_input, render_continuity_timing_input,
            render_world_input as render_review_world_input, verification_call_input,
            verification_rejection_requirements, verification_repair_instructions,
            writer_rejection_requirements,
        },
        repetition::{self, RepetitionInput},
        requests::{AuditInput, audit_request},
    },
    writing::{
        CheckedTurnDraft, TurnDraft,
        inputs::{TurnTiming, render_world_input as render_writer_world_input},
        requests::{writer_revision_continuation_input, writer_revision_turn_input},
    },
};
use nekos_contracts::persistence::{ArchivedTurn, Session};
use std::collections::BTreeMap;

fn rich_fixture() -> (PlanningState, WorldInputs, StoryContext, CheckedTurnDraft) {
    let facets: Vec<nekos::components::planning::drama::Facet> =
        serde_json::from_str(include_str!("fixtures/config/prompts/drama-facets.json")).unwrap();
    let facet = &facets[0];

    let mut drama = DramaState::default();

    // Retired directions.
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
            },
            exit: ExitKind::Completed,
            turn,
            reason: "done".into(),
        });
    }

    // Non-empty scheduler counters, appearances, and committed activities/scenes (must stay out of downstream views).
    drama.pressure = 7.5;
    drama.cooldown_remaining = 2;
    drama.appearances_through_turn = 2;
    drama.appearances.push(AppearanceBatch {
        turn: 2,
        facets: vec![Appearance {
            actor: "红豆".into(),
            facet_id: facet.id.clone(),
        }],
    });
    drama.activities = ActivityState {
        recognized_through_turn: 2,
        turns: vec![ActivityTurn {
            turn: 2,
            activities: vec![Activity {
                matter: "SECRET_ACTIVITY_MATTER".into(),
                participants: vec!["红豆".into(), "椰子".into()],
                shortest: Span::FewMinutes,
                longest: Span::QuarterHour,
                duration_basis: DurationBasis::CommonSense,
                continues: None,
                since: None,
            }],
            scenes: vec![ActivityScene {
                matter: "SECRET_SCENE_OCCASION".into(),
                participants: vec!["红豆".into(), "椰子".into()],
                shortest: Span::QuarterHour,
                longest: Span::Hour,
                duration_basis: DurationBasis::CommonSense,
                continues: None,
                since: None,
            }],
        }],
    };
    drama.creative.environment_pressure = 4.25;
    drama.creative.environment_cooldown_remaining = 1;
    drama.creative.wish_pressure = 3.5;
    drama.creative.wish_cooldown_remaining = 2;

    // Active and paused directions, plus weak activity coupling.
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
    });

    // Open hook (unselected), selected payoff hook, scheduled dormant hook, and closed (recovered) hook.
    drama.creative.hooks.push(Hook {
        id: "hk-open".into(),
        detail: "OPEN_HOOK_DETAIL".into(),
        earliest_time: None,
        status: HookStatus::Ready,
        evidence: vec![Citation { turn: 2 }],
        ready_since: Some(3),
        payoff_miss_count: 0,
        payoff_backoff_until_turn: None,
        created_turn: 2,
        created_at: "2026-09-03T12:00:00+09:00".into(),
    });
    drama.creative.hooks.push(Hook {
        id: "hk-payoff".into(),
        detail: "SELECTED_PAYOFF_DETAIL".into(),
        earliest_time: None,
        status: HookStatus::Ready,
        evidence: vec![Citation { turn: 2 }],
        ready_since: Some(3),
        payoff_miss_count: 1,
        payoff_backoff_until_turn: Some(2),
        created_turn: 2,
        created_at: "2026-09-03T12:00:00+09:00".into(),
    });
    drama.creative.selected_payoff = Some(SelectedPayoff {
        hook_id: "hk-payoff".into(),
    });
    drama.creative.hooks.push(Hook {
        id: "hk-scheduled".into(),
        detail: "SCHEDULED_DORMANT_HOOK_DETAIL".into(),
        earliest_time: Some("2026-09-03T18:00:00+09:00".into()),
        status: HookStatus::Established,
        evidence: vec![Citation { turn: 2 }],
        ready_since: None,
        payoff_miss_count: 0,
        payoff_backoff_until_turn: None,
        created_turn: 2,
        created_at: "2026-09-03T12:00:00+09:00".into(),
    });
    drama.creative.hooks.push(Hook {
        id: "hk-closed".into(),
        detail: "CLOSED_HOOK_DETAIL".into(),
        earliest_time: None,
        status: HookStatus::Recovered,
        evidence: vec![Citation { turn: 1 }],
        ready_since: Some(2),
        payoff_miss_count: 0,
        payoff_backoff_until_turn: None,
        created_turn: 1,
        created_at: "2026-09-03T11:55:00+09:00".into(),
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
                    source: nekos::components::planning::proposals::PayoffSource::Archived {
                        cue: "PAYOFF_OPENING_CUE".into(),
                        actors: vec!["巧克力".into()],
                        selection_actors: vec!["巧克力".into()],
                    },
                },
            },
        },
        RejectionRecord {
            turn: 2,
            sources: vec!["SECRET_REJECTION_SOURCE".into()],
            rejection: ProposalRejection {
                proposal_ref: "payoff:hk-payoff:turn-2".into(),
                scope: RejectionScope::CurrentProposal,
                faulty_premise: "ACTIVE_REJECTION_PREMISE".into(),
                basis: "ACTIVE_REJECTION_BASIS".into(),
            },
            original: Proposal {
                reference: "payoff:hk-payoff:turn-2".into(),
                content: ProposalContent::Payoff {
                    hook_id: "hk-payoff".into(),
                    source: nekos::components::planning::proposals::PayoffSource::Archived {
                        cue: "PAYOFF_OPENING_CUE".into(),
                        actors: vec!["红豆".into()],
                        selection_actors: vec!["红豆".into()],
                    },
                },
            },
        },
    ];

    // Proposals (comedy beat, environment, wish).
    drama.creative.selected_comedy_beat = Some({
        let opening = ComedyOpening {
            mode: ComedyBeatMode::Closing,
            buildup: "COMEDY_BEAT_BUILDUP".into(),
            punch: "COMEDY_BEAT_PUNCH".into(),
            aftershock: Some("COMEDY_BEAT_AFTERSHOCK".into()),
            actors: vec!["红豆".into()],
            selection_actors: vec![],
            unresolved: None,
            gag_premise: Some("SECRET_GAG_PREMISE".into()),
        };
        serde_json::from_value::<SelectedComedyBeat>(serde_json::json!({
            "id": "beat-1", "kind": "escalation", "gag_id": "SECRET_GAG_ID", "opening": opening
        }))
        .unwrap()
    });
    drama.creative.selected_environment = Some(SelectedEnvironmentProposal {
        id: "env-1".into(),
        trigger_kind: EnvironmentTriggerKind::Entry,
        departure_tier: EnvironmentTier::Offbeat,
        condition: "ENV_PROPOSAL_COND".into(),
        sensory_details: vec!["ENV_SENSORY_DETAIL".into()],
        source_turn: 3,
    });
    // Active running gag (pending beat review) and ended running gag archive.
    drama.creative.running_gag = Some(RunningGag {
        id: "ACTIVE_RUNNING_GAG_ID".into(),
        origin: RunningGagOrigin::ReactiveComedy,
        premise: "ACTIVE_RUNNING_GAG_PREMISE".into(),
        actors: vec!["红豆".into(), "椰子".into()],
        current_beat: 1,
        prior_beats: vec!["ACTIVE_GAG_PRIOR_BEAT_1".into()],
        pending_beat_review: true,
        pending_resolution: true,
        status: RunningGagStatus::Active,
        end_reason: None,
        source_turn: 2,
    });
    drama.creative.ended_running_gags.push(RunningGag {
        id: "ENDED_RUNNING_GAG_ID".into(),
        origin: RunningGagOrigin::FacetComedy,
        premise: "ENDED_RUNNING_GAG_PREMISE".into(),
        actors: vec!["红豆".into()],
        current_beat: 2,
        prior_beats: vec!["ENDED_GAG_BEAT_1".into(), "ENDED_GAG_BEAT_2".into()],
        pending_beat_review: false,
        pending_resolution: false,
        status: RunningGagStatus::Resolved,
        end_reason: Some("ENDED_GAG_REASON".into()),
        source_turn: 1,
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
    drama.creative.wishes.push(CharacterWish {
        id: "wish-dormant-unselected".into(),
        owner: "红豆".into(),
        preferred_partner: Some("椰子".into()),
        facet_id: facet.id.clone(),
        wish: "UNSELECTED_DORMANT_WISH_TEXT".into(),
        origin_turn: 2,
        status: WishStatus::Dormant,
        surfaced_turn: None,
        unperformed_attempts: 1,
        closed_reason: None,
    });
    drama.creative.wishes.push(CharacterWish {
        id: "wish-expired".into(),
        owner: "红豆".into(),
        preferred_partner: None,
        facet_id: facet.id.clone(),
        wish: "EXPIRED_WISH_TEXT".into(),
        origin_turn: 1,
        status: WishStatus::Expired,
        surfaced_turn: Some(1),
        unperformed_attempts: 2,
        closed_reason: Some("SECRET_WISH_CLOSED_REASON".into()),
    });
    drama.creative.selected_wish = Some(SelectedWish {
        wish_id: "wish-1".into(),
        surface_mode: WishSurfaceMode::ActNow,
    });

    // Offscreen background state + foreground.
    let mut actors = BTreeMap::new();
    actors.insert(
        "巧克力".into(),
        OffscreenActorState {
            location: "一楼浴室".into(),
            action: "OFFSCREEN_PRIVATE_ACTION".into(),
            offscreen_since: "2026-09-03T11:40:00+09:00".into(),
            updated_at: "2026-09-03T12:00:00+09:00".into(),
            prior_updates: vec![BackgroundUpdateRecord {
                at: "2026-09-03T11:40:00+09:00".into(),
                location: "走廊".into(),
                action: "SECRET_PRIOR_BACKGROUND_ACTION".into(),
            }],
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
        offscreen_exits: vec![OffscreenExit {
            actor: "香草".into(),
            reason: OffscreenExitReason::PlayerLeft,
            basis: "SECRET_OFFSCREEN_EXIT_BASIS".into(),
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
fn environment_opportunity_limits_history_to_writer_and_has_no_proposal_reference() {
    let (mut state, inputs, _, _) = rich_fixture();
    let drama = state.drama.as_mut().unwrap();
    let creative = &mut drama.creative;
    creative.selected_environment = None;
    creative.selected_comedy_beat = None;
    creative.running_gag = None;
    creative.selected_payoff = None;
    creative.selected_wish = None;
    creative.pending_environment_review = Some(PendingEnvironmentReview {
        id: "HIDDEN_ENV_ID".into(),
        turn: 3,
        trigger_kind: EnvironmentTriggerKind::MidScene,
        departure_tier: EnvironmentTier::Everyday,
    });
    creative.recent_realized_environments = (1..=2)
        .map(|turn| RealizedEnvironment {
            turn,
            condition: format!("USED_SCENE_{turn}"),
            trigger_kind: EnvironmentTriggerKind::Entry,
            departure_tier: EnvironmentTier::Offbeat,
        })
        .collect();
    let catalog = catalog(drama, 3);
    assert!(
        !catalog
            .iter()
            .any(|p| matches!(p.content, ProposalContent::Environment { .. }))
    );
    let mut contracts = planning_config::checked().writer_contracts();
    contracts.environment.as_mut().unwrap().dedup_window = 1;
    let writer =
        serde_json::to_value(inputs.writing_view(Some(&state), 3, &contracts).unwrap()).unwrap();
    assert!(writer.get("environment_proposal").is_none());
    assert_eq!(
        writer["environment_opportunity"],
        serde_json::json!({
            "trigger_kind":"mid_scene","creative_goal":"FIXTURE_DAILY_CONDITION",
            "contract":"FIXTURE_ENVIRONMENT_WRITER_CONTRACT","recent_conditions":["USED_SCENE_2"]
        })
    );
    let wrong_turn = inputs.writing_view(Some(&state), 4, &contracts).unwrap();
    assert!(wrong_turn.environment_opportunity.is_none());
    for value in [
        serde_json::to_value(state.review_view(3, &inputs.background().visible)).unwrap(),
        serde_json::to_value(PlanReview::repetition_view_for(Some(&state), &catalog, 3)).unwrap(),
        serde_json::to_value(state.options_view()).unwrap(),
    ] {
        for secret in [
            "HIDDEN_ENV_ID",
            "USED_SCENE_",
            "FIXTURE_DAILY_CONDITION",
            "FIXTURE_ENVIRONMENT_WRITER_CONTRACT",
            "environment_opportunity",
        ] {
            assert!(!value.to_string().contains(secret), "{secret}");
        }
    }
}

#[test]
fn writer_continuation_uses_committed_beats_without_a_proposal_or_shared_contract() {
    let (mut state, inputs, _, _) = rich_fixture();
    let drama = state.drama.as_mut().unwrap();
    drama.creative.selected_comedy_beat = None;
    let proposals = catalog(drama, 3);
    assert!(
        proposals
            .iter()
            .all(|p| !matches!(p.content, ProposalContent::ComedyEscalation { .. }))
    );
    let contracts = planning_config::checked().writer_contracts();
    let writer =
        serde_json::to_value(inputs.writing_view(Some(&state), 3, &contracts).unwrap()).unwrap();
    assert_eq!(
        writer["running_gag"],
        serde_json::json!({
            "premise": "ACTIVE_RUNNING_GAG_PREMISE",
            "actors": ["红豆","椰子"],
            "prior_beats": ["ACTIVE_GAG_PRIOR_BEAT_1"],
            "next_beat": 2,
            "contract": "FIXTURE_GAG_CLOSE"
        })
    );
    assert!(!writer.to_string().contains("ACTIVE_RUNNING_GAG_ID"));
    assert!(writer["drama_directions"].get("comedy_beat").is_none());
    let repetition =
        serde_json::to_value(PlanReview::repetition_view_for(Some(&state), &proposals, 3)).unwrap();
    assert_eq!(repetition["active_running_gag"]["closing_beat"], true);
    for value in [
        repetition,
        serde_json::to_value(state.review_view(3, &inputs.background().visible)).unwrap(),
        serde_json::to_value(state.options_view()).unwrap(),
    ] {
        assert!(!value.to_string().contains("FIXTURE_GAG_CLOSE"));
    }
    state
        .drama
        .as_mut()
        .unwrap()
        .creative
        .running_gag
        .as_mut()
        .unwrap()
        .pending_beat_review = false;
    assert!(
        inputs
            .writing_view(Some(&state), 3, &contracts)
            .unwrap()
            .running_gag
            .is_none()
    );
}

#[test]
fn cross_component_visibility_matrix_enforces_exact_boundaries() {
    let (state, inputs, story, draft) = rich_fixture();
    let turn = 3;
    let planning_cfg = planning_config::checked();
    let writer_contracts = planning_cfg.writer_contracts();
    let writer_cfg = nekos::components::writing::config::file::WritingConfigFile::load(
        &planning_config::base().join("writing.toml"),
    )
    .unwrap()
    .draft(planning_config::base())
    .unwrap();
    let review_cfg = nekos::components::review::config::file::load_review_config(
        &planning_config::base().join("review.toml"),
    )
    .unwrap();
    let drama = state.drama.as_ref().unwrap();
    let proposals = catalog(drama, turn);
    let metadata = proposal_feedback_input(
        &review_feedback_view(
            &proposals,
            &drama.creative.proposal_rejections,
            Some(&state),
            turn,
        ),
        &review_cfg.prompts,
    );

    let writer = render_writer_world_input(
        inputs
            .writing_view(Some(&state), turn, &writer_contracts)
            .unwrap(),
        &writer_cfg.world_boundary,
    )
    .unwrap();

    let review_view = state.review_view(turn, &inputs.background().visible);
    let review_world =
        render_review_world_input(Some(&review_view), &review_cfg.prompts).unwrap() + &metadata;
    let continuity_timing =
        render_continuity_timing_input(inputs.timing(), &review_cfg.prompts);

    let mut matrix_review = review_cfg.clone().into_unchecked();
    matrix_review.audits = vec![
        AuditConfig {
            id: AuditId::new("continuity_reality").unwrap(),
            task: AuditTask::Continuity,
            instructions: "check".into(),
            task_instructions: "TASK_CONTINUITY".into(),
            history: HistoryPolicy::full(),
            world: AuditWorldMode::Review,
            prefix_scope: PrefixScope::Shared("review_full".into()),
        },
        AuditConfig {
            id: AuditId::new("provenance_authority").unwrap(),
            task: AuditTask::General,
            instructions: "check".into(),
            task_instructions: "TASK_PROVENANCE".into(),
            history: HistoryPolicy::full(),
            world: AuditWorldMode::Review,
            prefix_scope: PrefixScope::Shared("review_full".into()),
        },
        AuditConfig {
            id: AuditId::new("interaction_continuity").unwrap(),
            task: AuditTask::General,
            instructions: "check".into(),
            task_instructions: "TASK_INTERACTION".into(),
            history: HistoryPolicy::full(),
            world: AuditWorldMode::Review,
            prefix_scope: PrefixScope::Shared("review_full".into()),
        },
        AuditConfig {
            id: AuditId::new("self_reference").unwrap(),
            task: AuditTask::General,
            instructions: "check".into(),
            task_instructions: "TASK_SELF_REF".into(),
            history: HistoryPolicy::compact(45_000, 5).unwrap(),
            world: AuditWorldMode::None,
            prefix_scope: PrefixScope::Private,
        },
    ];
    let matrix_review = matrix_review.check().unwrap();

    let audit_input = |id: &str| {
        audit_request(
            matrix_review.audit(&AuditId::new(id).unwrap()).unwrap(),
            AuditInput {
                context: &story,
                user_input: "嘉祥：好。",
                draft: &draft,
                world_context_text: &review_world,
                continuity_timing_text: &continuity_timing,
                attempt_id: "att-1",
                request_id: "req-3",
            },
        )
        .context
        .input
        .text()
        .into_owned()
    };
    let audit_continuity = audit_input("continuity_reality");
    let audit_provenance = audit_input("provenance_authority");
    let audit_interaction = audit_input("interaction_continuity");
    let audit_without_world = audit_input("self_reference");

    let rep_view = PlanReview::repetition_view_for(Some(&state), &proposals, turn)
        .expect("populated repetition view");
    let rep_json = serde_json::to_value(&rep_view).unwrap();
    assert_eq!(rep_json["active_running_gag"]["id"], "ACTIVE_RUNNING_GAG_ID");
    assert_eq!(
        rep_json["active_running_gag"]["premise"],
        "ACTIVE_RUNNING_GAG_PREMISE"
    );
    assert_eq!(
        rep_json["active_running_gag"]["actors"],
        serde_json::json!(["红豆", "椰子"])
    );
    assert_eq!(rep_json["active_running_gag"]["next_beat"], 2);
    assert_eq!(rep_json["active_running_gag"]["closing_beat"], true);
    assert_eq!(
        rep_json["active_running_gag"]["prior_beats"],
        serde_json::json!(["ACTIVE_GAG_PRIOR_BEAT_1"])
    );
    for hidden_gag_field in [
        "origin",
        "source_turn",
        "status",
        "end_reason",
        "pending_beat_review",
        "current_beat",
    ] {
        assert!(
            rep_json["active_running_gag"].get(hidden_gag_field).is_none(),
            "active_running_gag unexpectedly exposes `{hidden_gag_field}`"
        );
    }
    let mut inactive_gag_state = state.clone();
    inactive_gag_state
        .drama
        .as_mut()
        .unwrap()
        .creative
        .running_gag
        .as_mut()
        .unwrap()
        .pending_beat_review = false;
    let inactive_rep = PlanReview::repetition_view_for(Some(&inactive_gag_state), &proposals, turn)
        .expect("repetition view without pending gag review");
    assert!(
        serde_json::to_value(&inactive_rep)
            .unwrap()
            .get("active_running_gag")
            .is_none()
    );
    let repetition = serde_json::to_string(&rep_view).unwrap();

    let options = serde_json::to_string(&state.options_view()).unwrap();

    // 1. Closed/unselected/scheduled hooks, activities/scenes, appearances, counters, dormant/expired wishes,
    //    ended running gags, retired directions, paused openings, and internal planner secrets must NOT leak anywhere.
    for (name, payload) in [
        ("writer", &writer),
        ("review", &review_world),
        ("audit(continuity)", &audit_continuity),
        ("audit(provenance)", &audit_provenance),
        ("audit(interaction)", &audit_interaction),
        ("audit(world=none)", &audit_without_world),
        ("repetition", &repetition),
        ("options", &options),
    ] {
        for forbidden in [
            "CLOSED_HOOK_DETAIL",
            "OPEN_HOOK_DETAIL",
            "SCHEDULED_DORMANT_HOOK_DETAIL",
            "SECRET_ACTIVITY_MATTER",
            "SECRET_SCENE_OCCASION",
            "PAUSED_DIR_PUNCH_SECRET",
            "UNSELECTED_DORMANT_WISH_TEXT",
            "EXPIRED_WISH_TEXT",
            "SECRET_WISH_CLOSED_REASON",
            "ENDED_RUNNING_GAG_ID",
            "ENDED_RUNNING_GAG_PREMISE",
            "ENDED_GAG_BEAT_1",
            "ENDED_GAG_REASON",
            "ended_running_gags",
            "retired-open-dir",
            "retired-closed-dir",
            "retired_direction_references",
            "actual_events",
            "paused_events",
            "SECRET_REL_GROUP",
            "SECRET_REL_CANDIDATE",
            "SECRET_GAG_PREMISE",
            "SECRET_DIR_GAG_PREMISE",
            "departure_tier",
            "SECRET_CHAR_ID",
            "STALE_REJECTION_PREMISE",
            "SECRET_REJECTION_SOURCE",
            "payoff_miss_count",
            "payoff_backoff_until_turn",
            "ready_since",
            "selection_actors",
            "observed_through_turn_id",
            "\"activities\"",
            "\"appearances\"",
            "\"appearances_through\"",
            "\"pressure\"",
            "\"cooldown_remaining\"",
            "\"environment_pressure\"",
            "\"wish_pressure\"",
            "\"origin\"",
            "\"source_turn\"",
            "unperformed_attempts",
            "closed_reason",
            "foil_or_ally",
            "key_line",
            "offscreen_since",
            "updated_at",
            "prior_updates",
            "SECRET_PRIOR_BACKGROUND_ACTION",
        ] {
            assert!(
                !payload.contains(forbidden),
                "{name} unexpectedly contains {forbidden}"
            );
        }
    }
    // Internal proposal & planner metadata stay out of Writer, Repetition, Options, and world=none.
    for (name, payload) in [
        ("writer", &writer),
        ("audit(world=none)", &audit_without_world),
        ("repetition", &repetition),
        ("options", &options),
    ] {
        for forbidden in [
            "SECRET_PERCEPTION_BASIS",
            "perception_basis",
            "SECRET_PAUSED_DIR_ID",
            "SECRET_WEAK_COUPLING_STEP",
            "trigger_window",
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
    // Pending direction/gag owner IDs appear in Repetition's proposals[] references only, never in Writer/Options/world=none or Repetition.writing.
    for (name, payload) in [
        ("writer", &writer),
        ("audit(world=none)", &audit_without_world),
        ("options", &options),
    ] {
        for forbidden in ["SECRET_LIVE_DIR_ID", "SECRET_GAG_ID"] {
            assert!(
                !payload.contains(forbidden),
                "{name} unexpectedly contains {forbidden}"
            );
        }
    }
    let rep_writing_text = rep_json["writing"].to_string();
    assert!(!rep_writing_text.contains("SECRET_LIVE_DIR_ID"));
    assert!(!rep_writing_text.contains("SECRET_GAG_ID"));

    // Writer prose contracts stay in Writer's WritingView and are stripped from Review and Repetition.
    for contract_snippet in [
        "FIXTURE_ENVIRONMENT_WRITER_CONTRACT",
        "FIXTURE_ACT_NOW",
        "FIXTURE_RELATIONSHIP_WRITER_CONTRACT",
    ] {
        assert!(writer.contains(contract_snippet), "Writer must keep {contract_snippet}");
        assert!(!review_world.contains(contract_snippet), "Review must strip {contract_snippet}");
        assert!(!repetition.contains(contract_snippet), "Repetition must strip {contract_snippet}");
    }
    assert!(!writer.contains("## 本轮计时契约"));
    assert!(!writer.contains("\"current_time\""));
    assert!(!repetition.contains("\"contract\""));
    assert!(!repetition.contains("\"current_time\""));
    assert!(!repetition.contains("\"visible_changes\""));
    assert!(!repetition.contains("\"foreground\""));

    // Timing contract is scoped strictly to Continuity audits, never General audits or Writer.
    assert!(audit_continuity.contains("## 本轮计时契约"));
    assert!(audit_continuity.contains("TASK_CONTINUITY"));
    for other_task in ["TASK_PROVENANCE", "TASK_INTERACTION", "TASK_SELF_REF"] {
        assert!(!audit_continuity.contains(other_task));
    }
    for (input, expected_task, other_task) in [
        (&audit_provenance, "TASK_PROVENANCE", "TASK_INTERACTION"),
        (&audit_interaction, "TASK_INTERACTION", "TASK_PROVENANCE"),
    ] {
        assert!(input.starts_with(review_world.trim_start()));
        assert!(input.contains("<draft>\n红豆：CANDIDATE_NARRATIVE\n</draft>"));
        assert!(input.contains(expected_task));
        assert!(!input.contains(other_task));
        assert!(!input.contains("TASK_CONTINUITY"));
        assert!(!input.contains("## 本轮计时契约"));
        assert!(!input.contains("## 缓存锚点后的对话记录"));
        assert!(!input.contains("\"narrative\":"));
    }
    assert!(audit_without_world.contains("TASK_SELF_REF"));
    assert!(!audit_without_world.contains("TASK_CONTINUITY"));
    assert!(!audit_without_world.contains("## 本轮计时契约"));

    // Review deduplicates BackgroundState.actors (actor name only as map key) and omits empty anchor header.
    let review_json: serde_json::Value = serde_json::from_str(
        review_world
            .lines()
            .find(|l| l.starts_with('{'))
            .expect("review JSON"),
    )
    .unwrap();
    assert!(review_json.get("version").is_none());
    assert!(review_json.get("through_time").is_none());
    assert!(review_json.get("environment_proposal").is_none());
    assert!(review_json.get("wish_proposal").is_none());
    assert!(review_json["background"]["actors"]["巧克力"].get("actor").is_none());
    assert!(
        review_json["background"]["actors"]["巧克力"]
            .get("offscreen_since")
            .is_none()
    );
    assert!(
        review_json["background"]["actors"]["巧克力"]
            .get("updated_at")
            .is_none()
    );
    assert!(
        review_json["background"]["actors"]["巧克力"]
            .get("prior_updates")
            .is_none()
    );
    assert_eq!(
        review_json["background"]["actors"]["巧克力"]["action"],
        "OFFSCREEN_PRIVATE_ACTION"
    );
    // Planner-only background_update projection retains offscreen timing and stint trajectory.
    let planning_bg_json = serde_json::to_value(state.background.planning_view()).unwrap();
    assert_eq!(
        planning_bg_json["actors"]["巧克力"]["offscreen_since"],
        "2026-09-03T11:40:00+09:00"
    );
    assert_eq!(
        planning_bg_json["actors"]["巧克力"]["updated_at"],
        "2026-09-03T12:00:00+09:00"
    );
    assert_eq!(
        planning_bg_json["actors"]["巧克力"]["prior_updates"][0]["action"],
        "SECRET_PRIOR_BACKGROUND_ACTION"
    );
    assert_eq!(
        audit_continuity.matches("SELECTED_PAYOFF_DETAIL").count(),
        1
    );
    assert_eq!(
        review_json["drama"]["selected_payoff"]["evidence"],
        serde_json::json!([2])
    );
    assert!(audit_continuity.contains("<draft>\n红豆：CANDIDATE_NARRATIVE\n</draft>"));
    assert!(audit_without_world.contains("<draft>\n红豆：CANDIDATE_NARRATIVE\n</draft>"));
    assert!(!audit_continuity.contains("\"narrative\":"));
    assert!(!audit_without_world.contains("\"narrative\":"));
    assert!(!audit_continuity.contains("## 缓存锚点后的对话记录"));

    // 2. Visibility matrix: (token, expected in [writer, audit(continuity), audit(none), repetition, options]).
    let matrix: &[(&str, [bool; 5])] = &[
        // Offscreen private state & perception basis: Review only.
        ("OFFSCREEN_PRIVATE_ACTION", [false, true, false, false, false]),
        ("SECRET_PERCEPTION_BASIS", [false, true, false, false, false]),
        // Validation-only non-visible offscreen exits: excluded from all downstream projections.
        ("SECRET_OFFSCREEN_EXIT_BASIS", [false, false, false, false, false]),
        ("offscreen_exits", [false, false, false, false, false]),
        // Turn-local visible departure observation: Writer & Review (stripped from Repetition).
        ("VISIBLE_DEPARTURE_OBS", [true, true, false, false, false]),
        // Activities, scenes, dormant wishes, scheduled hooks, and ended running gags: excluded from all downstream model projections.
        ("SECRET_ACTIVITY_MATTER", [false, false, false, false, false]),
        ("SECRET_SCENE_OCCASION", [false, false, false, false, false]),
        (
            "UNSELECTED_DORMANT_WISH_TEXT",
            [false, false, false, false, false],
        ),
        (
            "SCHEDULED_DORMANT_HOOK_DETAIL",
            [false, false, false, false, false],
        ),
        (
            "ENDED_RUNNING_GAG_PREMISE",
            [false, false, false, false, false],
        ),
        // Active running gag context: Repetition only.
        (
            "ACTIVE_RUNNING_GAG_PREMISE",
            [false, false, false, true, false],
        ),
        (
            "ACTIVE_GAG_PRIOR_BEAT_1",
            [false, false, false, true, false],
        ),
        ("direction_openings", [false, false, false, false, false]),
        // Unselected open hook excluded everywhere; proposal catalog is Review only.
        ("OPEN_HOOK_DETAIL", [false, false, false, false, false]),
        ("proposal_catalog", [false, true, false, false, false]),
        // Selected fact is visible, archived opening never becomes a new proposal.
        ("SELECTED_PAYOFF_DETAIL", [true, true, false, true, false]),
        ("PAYOFF_OPENING_CUE", [false, false, false, false, false]),
        // Direction characterization text is visible; weak coupling stays Review-only; char ID excluded everywhere.
        ("CHAR_INTENT_TEXT", [true, true, false, true, false]),
        ("SECRET_WEAK_COUPLING_STEP", [false, true, false, false, false]),
        // Rejection scoping: active/same-turn premise reaches Writer/Review/Repetition; stale turn-1 rejection excluded everywhere.
        ("ACTIVE_REJECTION_PREMISE", [true, true, false, true, false]),
        ("STALE_REJECTION_PREMISE", [false, false, false, false, false]),
        // Active turn proposals: Writer, Review (via proposal_catalog), Repetition (never Options or world=none).
        ("COMEDY_BEAT_BUILDUP", [true, true, false, true, false]),
        ("COMEDY_BEAT_PUNCH", [true, true, false, true, false]),
        ("COMEDY_BEAT_AFTERSHOCK", [true, true, false, true, false]),
        ("ENV_PROPOSAL_COND", [true, true, false, true, false]),
        ("WISH_PROPOSAL_TEXT", [true, true, false, true, false]),
        ("REL_CHAR_TEXT", [true, true, false, true, false]),
        // Candidate narrative: only in audit requests.
        ("CANDIDATE_NARRATIVE", [false, true, true, false, false]),
    ];

    let views = [
        ("writer", &writer),
        ("audit(continuity)", &audit_continuity),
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
        for (view_name, payload) in [
            ("audit(provenance)", &audit_provenance),
            ("audit(interaction)", &audit_interaction),
        ] {
            assert_eq!(
                payload.contains(token),
                expected[1],
                "visibility mismatch for `{token}` in `{view_name}` (expected present={})",
                expected[1]
            );
        }
    }

    // 3. ReviewView no longer projects event ledger summaries or retired direction references.
    assert!(!review_world.contains("retired-open-dir"));
    assert!(!review_world.contains("retired_direction_references"));
}

#[test]
fn expression_tasks_source_fingerprint_is_compaction_invariant_and_isolates_scene_and_world() {
    use nekos::components::expression_tasks::{
        config::{ContextConfig, DecisionConfig, Rule, RuleSet, TaskConfig, TaskConfigData, WorldMode},
        prepare_current,
    };

    let make_story = |scene: &str, old_narrative: &str, recent_narrative: &str| StoryContext {
        session: Session {
            id: "sess-expr".into(),
            player_character: "嘉祥".into(),
            scene_id: None,
            fork_origin: None,
            last_turn_id: Some("turn-7".into()),
            context_revision: 0,
        },
        current_time: "2026-09-03T12:15:00+09:00".into(),
        scene_context: scene.into(),
        transcript: (1..=7)
            .map(|seq| TranscriptTurn {
                turn: ArchivedTurn {
                    id: format!("turn-{seq}"),
                    session_id: "sess-expr".into(),
                    parent_turn_id: (seq > 1).then(|| format!("turn-{}", seq - 1)),
                    request_id: format!("req-{seq}"),
                    turn_sequence: seq,
                    user_input: format!("用户输入-{seq}"),
                    end_time: format!("2026-09-03T12:0{seq}:00+09:00"),
                },
                narrative: if seq == 1 {
                    old_narrative.into()
                } else if seq == 7 {
                    recent_narrative.into()
                } else {
                    format!("红豆：第{seq}轮普通对话。")
                },
            })
            .collect(),
    };

    let make_task = |history: HistoryPolicy, scene: bool, world: WorldMode| {
        TaskConfig::new(TaskConfigData {
            id: "expr_test".into(),
            enabled: true,
            writer_model: "gemini-4-neon-low".into(),
            history,
            instructions: "expression rules".into(),
            preservation_note: include_str!("fixtures/config/prompts/review/expression-preservation-note.md")
                .trim()
                .into(),
            context: ContextConfig {
                scene,
                recent_turns: 2,
                include_target_narrative: true,
                world,
            },
            ruleset: RuleSet {
                version: 2,
                speakers: vec!["红豆".into()],
                aliases: BTreeMap::new(),
                rules: vec![Rule {
                    id: "rule_a".into(),
                    enabled: true,
                    actors: vec!["红豆".into()],
                    definition: "check".into(),
                    repair: "fix".into(),
                    decision: DecisionConfig::Always,
                }],
            },
        })
        .check()
        .unwrap()
    };

    let story_base = make_story("SECRET_SCENE_TEXT", "红豆：很久以前的对话。", "红豆：最近一句。");
    let turn_base = TurnContext::new(&story_base, "嘉祥：继续。", "req-8", "att-8");
    let compact_task = make_task(
        HistoryPolicy::compact(45_000, 5).unwrap(),
        false,
        WorldMode::None,
    );
    let base = prepare_current(&compact_task, &turn_base, "红豆：本轮台词。", "SECRET_REVIEW_WORLD")
        .unwrap();

    // 1. scene=false & world=none strictly isolate scene and world out of fixed, metadata, and input.
    assert_eq!(base.context.fixed.len(), 1);
    let fixed_text = base.context.fixed[0].parts[0]["text"].as_str().unwrap();
    assert_eq!(fixed_text, "## history\n");
    assert!(!fixed_text.contains("SECRET_SCENE_TEXT"));
    let input_text = base.context.input.text();
    assert!(!input_text.contains("SECRET_SCENE_TEXT"));
    assert!(!input_text.contains("SECRET_REVIEW_WORLD"));
    assert!(!input_text.contains("## history"));
    let meta_line = input_text
        .strip_prefix("## task\n")
        .unwrap()
        .lines()
        .next()
        .unwrap();
    let meta: serde_json::Value = serde_json::from_str(meta_line).unwrap();
    assert!(meta.get("scene").is_none());
    assert!(meta.get("world").is_none());

    // 2. Per-turn HistoryEntry + required_from_entry_id pin for recent_turns=2 -> turn-6.
    assert_eq!(base.context.history.len(), 7);
    assert_eq!(base.context.required_from_entry_id.as_deref(), Some("turn-6"));
    for (idx, entry) in base.context.history.iter().enumerate() {
        let seq = idx + 1;
        assert_eq!(entry.id, format!("turn-{seq}"));
        let text = entry.messages[0].parts[0]["text"].as_str().unwrap();
        assert!(text.contains(&format!("### Turn {seq} | 时间：")));
    }

    // 3. SourceFingerprint is invariant across physical HistoryPolicy changes, turns older than recent_turns,
    //    and unsubscribed scene/world edits.
    let full_task = make_task(HistoryPolicy::full(), false, WorldMode::None);
    let with_full =
        prepare_current(&full_task, &turn_base, "红豆：本轮台词。", "SECRET_REVIEW_WORLD").unwrap();
    assert_eq!(base.source, with_full.source);

    let story_old_edit =
        make_story("DIFFERENT_SCENE", "红豆：远古回合改写。", "红豆：最近一句。");
    let turn_old_edit = TurnContext::new(&story_old_edit, "嘉祥：继续。", "req-8", "att-8");
    let with_old_edit = prepare_current(
        &compact_task,
        &turn_old_edit,
        "红豆：本轮台词。",
        "DIFFERENT_WORLD",
    )
    .unwrap();
    assert_eq!(base.source, with_old_edit.source);

    // 4. Changes within recent_turns or candidate narrative DO change SourceFingerprint.
    let story_recent_edit =
        make_story("SECRET_SCENE_TEXT", "红豆：很久以前的对话。", "红豆：最近一句改了。");
    let turn_recent_edit = TurnContext::new(&story_recent_edit, "嘉祥：继续。", "req-8", "att-8");
    let with_recent_edit = prepare_current(
        &compact_task,
        &turn_recent_edit,
        "红豆：本轮台词。",
        "SECRET_REVIEW_WORLD",
    )
    .unwrap();
    assert_ne!(base.source, with_recent_edit.source);

    let with_diff_candidate =
        prepare_current(&compact_task, &turn_base, "红豆：另一句台词。", "SECRET_REVIEW_WORLD")
            .unwrap();
    assert_ne!(base.source, with_diff_candidate.source);

    // 5. Subscribing to scene=true and world=review includes both and binds them into SourceFingerprint.
    let subscribed = make_task(HistoryPolicy::full(), true, WorldMode::Review);
    let sub_a =
        prepare_current(&subscribed, &turn_base, "红豆：本轮台词。", "WORLD_A").unwrap();
    let sub_b =
        prepare_current(&subscribed, &turn_base, "红豆：本轮台词。", "WORLD_B").unwrap();
    let sub_scene =
        prepare_current(&subscribed, &turn_old_edit, "红豆：本轮台词。", "WORLD_A").unwrap();
    assert_eq!(
        sub_a.context.fixed[0].parts[0]["text"].as_str().unwrap(),
        "## scene\n\nSECRET_SCENE_TEXT\n\n## history\n"
    );
    assert!(sub_a.context.input.text().contains("WORLD_A"));
    assert_ne!(sub_a.source, sub_b.source);
    assert_ne!(sub_a.source, sub_scene.source);
}

#[test]
fn per_turn_history_entry_projection_matrix_invariants_across_planning_and_review() {
    use nekos::components::{
        expression_tasks::prepare_current,
        planning::{
            PlanningTask, WorldPlanningSession, config::file::PlanningConfigFile,
        },
        review::{
            config::file::load_review_config,
            repetition::{self, RepetitionInput},
        },
    };
    use nekos_inference::ContextKind;

    let mut planning: toml::Value = toml::from_str(planning_config::SOURCE).unwrap();
    planning["drama_designer"]["intervention"]["activity_coupling"]["enabled"] = true.into();
    let checked_planning = PlanningConfigFile::parse(&toml::to_string(&planning).unwrap())
        .unwrap()
        .resolve_checked(planning_config::base())
        .unwrap()
        .unwrap();
    let checked_review = load_review_config(&planning_config::base().join("review.toml")).unwrap();

    let story = StoryContext {
        session: Session {
            id: "sess-history-matrix".into(),
            player_character: "嘉祥".into(),
            scene_id: None,
            fork_origin: None,
            last_turn_id: Some("turn-10".into()),
            context_revision: 3,
        },
        current_time: "2026-09-03T12:20:00+09:00".into(),
        scene_context: "La Soleil 午后客厅".into(),
        transcript: (1..=10)
            .map(|seq| TranscriptTurn {
                turn: ArchivedTurn {
                    id: format!("turn-{seq}"),
                    session_id: "sess-history-matrix".into(),
                    parent_turn_id: (seq > 1).then(|| format!("turn-{}", seq - 1)),
                    request_id: format!("req-{seq}"),
                    turn_sequence: seq,
                    user_input: format!("嘉祥：第{seq}轮输入。"),
                    end_time: format!("2026-09-03T12:{seq:02}:00+09:00"),
                },
                narrative: format!("红豆：第{seq}轮正文。"),
            })
            .collect(),
    };
    let draft = TurnDraft::new(10, "红豆：本轮候选正文。".into())
        .check("嘉祥")
        .unwrap();

    let assert_per_turn_entries = |label: &str, entries: &[nekos_inference::HistoryEntry]| {
        assert_eq!(entries.len(), 10, "{label}: expected 10 per-turn HistoryEntry items");
        for (idx, entry) in entries.iter().enumerate() {
            let seq = idx + 1;
            assert_eq!(entry.id, format!("turn-{seq}"), "{label}: entry id mismatch");
            assert_eq!(entry.messages.len(), 1, "{label}: expected single message per turn");
            let text = entry.messages[0].parts[0]["text"].as_str().unwrap();
            assert!(
                text.contains(&format!("### Turn {seq} | 时间：2026-09-03T12:{seq:02}:00+09:00")),
                "{label}: missing turn header in entry {seq}: {text}"
            );
            assert!(text.contains(&format!("嘉祥：第{seq}轮输入。")), "{label}");
            assert!(text.contains(&format!("红豆：第{seq}轮正文。")), "{label}");
        }
    };

    // 1. Planning tasks: background + recognitions + gates + creative planners.
    let mut state = PlanningState::default();
    state.background.foreground = vec!["红豆".into(), "椰子".into()];
    state.drama.as_mut().unwrap().creative.wishes.push(CharacterWish {
        id: "wish-1".into(),
        owner: "红豆".into(),
        facet_id: "azuki_1".into(),
        preferred_partner: Some("椰子".into()),
        wish: "一起试喝新茶".into(),
        origin_turn: 1,
        status: WishStatus::Dormant,
        surfaced_turn: None,
        unperformed_attempts: 0,
        closed_reason: None,
    });
    let session = WorldPlanningSession::new(
        nekos::components::planning::state::StoredPlanningState::new(state)
            .check()
            .unwrap(),
        &checked_planning,
        story.clone(),
        "嘉祥：继续。".into(),
        "matrix-seed".into(),
        "fixture-writer",
    )
    .unwrap();

    let mut planning_requests = vec![session.background_task().unwrap()];
    planning_requests.extend(session.recognition_tasks().unwrap());
    planning_requests.push(session.coupling_task().unwrap().unwrap());
    planning_requests.push(session.turn_assessment_task().unwrap().unwrap());
    planning_requests.extend(session.foreground_task().unwrap());
    planning_requests.push(session.wish_generation_plan().unwrap().unwrap().request);
    planning_requests.push(session.characterization_task().unwrap().unwrap());

    for mut task in planning_requests {
        let label = task.task.label();
        let dynamic: serde_json::Value = serde_json::from_str(&task.request.input.text()).unwrap();
        assert!(dynamic.get("scene").is_none(), "{label} must not embed scene in dynamic JSON");
        assert!(
            dynamic.get("committed_turns").is_none(),
            "{label} must not embed committed_turns in dynamic JSON"
        );
        task.bind(session.context(), "att-matrix", "req-matrix").unwrap();
        let logical = task.request.logical_context.as_ref().unwrap();
        assert_eq!(
            logical.kind,
            ContextKind::Snapshot {
                isolation: task.task.snapshot_isolation()
            },
            "{label}"
        );
        if task.task == PlanningTask::Background {
            assert_eq!(logical.prefix_scope, PrefixScope::Shared("background_full".into()));
            assert_eq!(logical.compaction, nekos_inference::CompactionPolicy::full());
        } else {
            assert_eq!(logical.prefix_scope, PrefixScope::Private, "{label}");
        }
        assert_eq!(logical.fixed.len(), 1, "{label}");
        let fixed = logical.fixed[0].parts[0]["text"].as_str().unwrap();
        assert!(fixed.contains("## 主控人物\n\n嘉祥"), "{label}");
        assert!(fixed.contains("## 场景前情\n\nLa Soleil 午后客厅"), "{label}");
        assert!(fixed.contains("## 已提交对话记录"), "{label}");
        assert_per_turn_entries(label, &logical.history);
        let expected_required = task
            .committed_turns
            .iter()
            .copied()
            .min()
            .map(|seq| format!("turn-{seq}"));
        assert_eq!(logical.required_from_entry_id, expected_required, "{label}");
    }

    // 2. Review tasks: audits, repetition, and expression_tasks.
    for audit in checked_review.audits() {
        let req = audit_request(
            audit,
            AuditInput {
                context: &story,
                user_input: "嘉祥：继续。",
                draft: &draft,
                world_context_text: "",
                continuity_timing_text: "",
                attempt_id: "att-matrix",
                request_id: "req-matrix",
            },
        );
        let label = format!("audit:{}", audit.id);
        assert_eq!(
            req.context.kind,
            ContextKind::Snapshot {
                isolation: SnapshotIsolation::Strict
            },
            "{label}"
        );
        assert_eq!(req.context.prefix_scope, audit.prefix_scope, "{label}");
        assert_eq!(req.context.compaction, audit.history.compaction_policy(), "{label}");
        assert!(!req.context.input.text().contains("### Turn 1 | 时间："), "{label}");
        assert_per_turn_entries(&label, &req.context.history);
    }

    let rep = repetition::prepare(
        checked_review.repetition(),
        &RepetitionInput {
            context: &story,
            user_input: "嘉祥：继续。",
            draft: &draft,
            planner_context: None,
            attempt_id: "att-matrix",
            request_id: "req-matrix",
        },
    )
    .unwrap();
    assert_eq!(
        rep.context.kind,
        ContextKind::Snapshot {
            isolation: SnapshotIsolation::Strict
        }
    );
    assert_eq!(rep.context.prefix_scope, PrefixScope::Private);
    assert_eq!(rep.context.required_from_entry_id.as_deref(), Some("turn-1"));
    assert!(!rep.context.input.text().contains("## history"));
    assert!(rep.context.input.text().contains("\"replay_from_turn\":1"));
    assert!(rep.context.input.text().contains("\"recent_from_turn\":3"));
    assert_per_turn_entries("repetition", &rep.context.history);

    let turn_ctx = TurnContext::new(&story, "嘉祥：继续。", "req-matrix", "att-matrix");
    for expr_task in &checked_review.expression_tasks {
        let req = prepare_current(expr_task, &turn_ctx, &draft.narrative, "").unwrap();
        let label = format!("expression_task:{}", expr_task.id);
        assert_eq!(
            req.context.kind,
            ContextKind::Snapshot {
                isolation: SnapshotIsolation::Strict
            },
            "{label}"
        );
        assert_eq!(req.context.prefix_scope, PrefixScope::Private, "{label}");
        assert_eq!(
            req.context.required_from_entry_id.as_deref(),
            Some("turn-6"),
            "{label}"
        );
        assert!(!req.context.input.text().contains("## history"), "{label}");
        assert_per_turn_entries(&label, &req.context.history);
    }
}

#[test]
fn revision_verification_and_revision_continuity_enforce_rejection_isolation_and_timing() {
    let (mut state, inputs, story, draft) = rich_fixture();
    let turn = 3;
    let planning_cfg = planning_config::checked();
    let writer_contracts = planning_cfg.writer_contracts();
    let revision_cfg = nekos::components::writing::config::file::WritingConfigFile::load(
        &planning_config::base().join("writing.toml"),
    )
    .unwrap()
    .revision(planning_config::base())
    .unwrap();
    let review_cfg = nekos::components::review::config::file::load_review_config(
        &planning_config::base().join("review.toml"),
    )
    .unwrap();

    let proposals = catalog(state.drama.as_ref().unwrap(), turn);
    let proposal_catalog = ProposalCatalog::new(proposals.clone());
    let checked = Rejections::new(vec![
        ProposalRejection {
            proposal_ref: "payoff:hk-payoff:turn-3".into(),
            scope: RejectionScope::CurrentProposal,
            faulty_premise: "REVISION_FAULTY_PREMISE_PAYOFF".into(),
            basis: "REVISION_BASIS_PAYOFF".into(),
        },
        ProposalRejection {
            proposal_ref: "comedy_escalation:SECRET_GAG_ID:turn-3".into(),
            scope: RejectionScope::FuturePlan {
                impact: "REVISION_FUTURE_IMPACT_ESCALATION".into(),
            },
            faulty_premise: "REVISION_FAULTY_PREMISE_ESCALATION".into(),
            basis: "REVISION_BASIS_ESCALATION".into(),
        },
    ])
    .check(&proposal_catalog, true)
    .unwrap();
    let mut new_rejections = Vec::new();
    checked.merge_into(&mut new_rejections, "SECRET_AUDIT_SOURCE_TAG", turn);
    state
        .drama
        .as_mut()
        .unwrap()
        .reject_proposals(&new_rejections, &[3, 6, 12]);

    // 1. Writer revision turn & continuation inputs after proposal rejection.
    let revision_world = render_writer_world_input(
        inputs
            .writing_view(Some(&state), turn, &writer_contracts)
            .unwrap(),
        &revision_cfg.world_boundary,
    )
    .unwrap();
    let writer_repair = format!(
        "{}\n\n## [provenance_authority]\n\n修复错误前提。\n{}",
        review_cfg.prompts.findings_intro,
        writer_rejection_requirements(&new_rejections, &review_cfg.prompts)
    );
    let followup_repair =
        verification_repair_instructions(&writer_repair, "仍有残留错误前提。", &review_cfg.prompts);
    let timing = inputs.timing().map(|t| TurnTiming {
        previous_time: t.previous_time(),
        narrative_start: t.narrative_start(),
    });
    let rev_turn = writer_revision_turn_input(
        &story,
        "嘉祥：好。",
        &draft,
        &writer_repair,
        &revision_world,
        timing,
        &revision_cfg,
    )
    .unwrap();
    let rev_cont =
        writer_revision_continuation_input(&writer_repair, Some(&revision_world), &revision_cfg)
            .unwrap();
    let rev_followup =
        writer_revision_continuation_input(&followup_repair, Some(&revision_world), &revision_cfg)
            .unwrap();

    for (label, payload) in [
        ("writer_revision_turn_input", &rev_turn),
        ("writer_revision_continuation_input", &rev_cont),
        ("writer_revision_followup_input", &rev_followup),
    ] {
        assert!(
            payload.contains(&review_cfg.prompts.writer_rejection_requirements_intro),
            "{label} missing writer_rejection_requirements_intro"
        );
        for required in [
            "REVISION_FAULTY_PREMISE_PAYOFF",
            "REVISION_BASIS_PAYOFF",
            "REVISION_FAULTY_PREMISE_ESCALATION",
            "REVISION_BASIS_ESCALATION",
            "REVISION_FUTURE_IMPACT_ESCALATION",
        ] {
            assert!(payload.contains(required), "{label} missing `{required}`");
        }
        for forbidden in [
            "proposal_ref",
            "payoff:hk-payoff:turn-3",
            "comedy_escalation:SECRET_GAG_ID:turn-3",
            "SECRET_AUDIT_SOURCE_TAG",
            "\"sources\"",
            "\"original\"",
            "终验检查",
            "PAYOFF_OPENING_CUE",
            "## 本轮计时契约",
        ] {
            assert!(
                !payload.contains(forbidden),
                "{label} unexpectedly leaked `{forbidden}`"
            );
        }
    }

    // 2. Post-rejection active_catalog strips rejected proposal content while keeping non-rejected proposals.
    let all_rejections = &state.drama.as_ref().unwrap().creative.proposal_rejections;
    let post_feedback = review_feedback_view(&proposals, all_rejections, Some(&state), turn);
    let post_feedback_json = serde_json::to_value(&post_feedback).unwrap();
    let catalog_items = post_feedback_json["proposal_catalog"].as_array().unwrap();
    for rejected_ref in [
        "payoff:hk-payoff:turn-3",
        "comedy_escalation:SECRET_GAG_ID:turn-3",
    ] {
        let item = catalog_items
            .iter()
            .find(|p| p["reference"] == rejected_ref)
            .unwrap_or_else(|| panic!("missing {rejected_ref} in active_catalog"));
        assert_eq!(item["rejected"], true);
        assert!(item.get("content").is_none());
    }
    let env_item = catalog_items
        .iter()
        .find(|p| p["reference"] == "environment:env-1:turn-3")
        .expect("non-rejected environment proposal");
    assert!(env_item.get("rejected").is_none());
    assert_eq!(env_item["content"]["condition"], "ENV_PROPOSAL_COND");

    // 3. Verification excludes timing contract, retains proposal_ref + verification wording, and strips rejected proposal text.
    let post_review_view = state.review_view(turn, &inputs.background().visible);
    let post_review_world =
        render_review_world_input(Some(&post_review_view), &review_cfg.prompts).unwrap()
            + &proposal_feedback_input(&post_feedback, &review_cfg.prompts);
    let continuity_timing =
        render_continuity_timing_input(inputs.timing(), &review_cfg.prompts);
    let verification_reqs = format!(
        "{}\n\n## [provenance_authority]\n\n修复错误前提。\n{}",
        review_cfg.prompts.findings_intro,
        verification_rejection_requirements(&new_rejections, &review_cfg.prompts)
    );
    let revised_draft = TurnDraft::new(2, "红豆：修订后正文。".into())
        .check("嘉祥")
        .unwrap();
    let verification_text = verification_call_input(
        &review_cfg.verification,
        VerificationCallInput {
            context: &story,
            user_input: "嘉祥：好。",
            world_context_text: &post_review_world,
            repair_instructions: &verification_reqs,
            original: &draft,
            previous: &draft,
            revised: &revised_draft,
        },
    )
    .text()
    .into_owned();
    assert!(!verification_text.contains("## 本轮计时契约"));
    assert!(verification_text.contains("终验检查"));
    assert!(verification_text.contains("\"proposal_ref\""));
    assert!(verification_text.contains("payoff:hk-payoff:turn-3"));
    assert!(verification_text.contains("comedy_escalation:SECRET_GAG_ID:turn-3"));
    assert!(verification_text.contains("REVISION_FAULTY_PREMISE_PAYOFF"));
    assert!(verification_text.contains("REVISION_FUTURE_IMPACT_ESCALATION"));
    assert!(verification_text.contains("\"rejected\":true"));
    for forbidden in [
        "PAYOFF_OPENING_CUE",
        "SECRET_AUDIT_SOURCE_TAG",
        "\"sources\"",
        "\"original\"",
    ] {
        assert!(
            !verification_text.contains(forbidden),
            "Verification unexpectedly leaked `{forbidden}`"
        );
    }

    // 4. RevisionContinuity includes timing contract and strips rejected proposal text from active_catalog.
    let mut rev_cont_review = review_cfg.clone().into_unchecked();
    rev_cont_review.audits = vec![AuditConfig {
        id: AuditId::new("revision_continuity_matrix").unwrap(),
        task: AuditTask::Continuity,
        instructions: review_cfg.revision_continuity.instructions.clone(),
        task_instructions: review_cfg.revision_continuity.task_instructions.clone(),
        history: review_cfg.revision_continuity.history,
        world: AuditWorldMode::Review,
        prefix_scope: review_cfg.revision_continuity.prefix_scope.clone(),
    }];
    let rev_cont_review = rev_cont_review.check().unwrap();
    let revision_continuity_text = audit_request(
        rev_cont_review.continuity(),
        AuditInput {
            context: &story,
            user_input: "嘉祥：好。",
            draft: &revised_draft,
            world_context_text: &post_review_world,
            continuity_timing_text: &continuity_timing,
            attempt_id: "att-1",
            request_id: "req-3",
        },
    )
    .context
    .input
    .text()
    .into_owned();
    assert!(revision_continuity_text.contains("## 本轮计时契约"));
    assert!(revision_continuity_text.contains("\"rejected\":true"));
    assert!(revision_continuity_text.contains("payoff:hk-payoff:turn-3"));
    for forbidden in ["PAYOFF_OPENING_CUE", "终验检查", "SECRET_AUDIT_SOURCE_TAG"] {
        assert!(
            !revision_continuity_text.contains(forbidden),
            "RevisionContinuity unexpectedly leaked `{forbidden}`"
        );
    }
}

#[tokio::test]
async fn component_request_projections_guard_recognizers_turn_assessment_options_expression_and_repetition()
 {
    use nekos::components::{
        expression_tasks::{
            config::{
                ContextConfig, DecisionConfig, Rule, RuleSet, TaskConfig, TaskConfigData,
                WorldMode,
            },
            prepare_current,
        },
        options::{config::file::OptionsConfigFile, generate_options},
    };
    use nekos_contracts::Usage;
    use nekos_inference::types::{
        CacheFuture, ModelMetrics, ModelOutput, NativeOutput, StructuredClient, StructuredRequest,
    };
    use std::{
        collections::BTreeSet,
        sync::{Arc, Mutex},
    };
    const UNCOMMITTED_SENTINEL: &str = "UNCOMMITTED_PLAYER_INPUT_SENTINEL";
    struct RecordingOptionsClient {
        requests: Arc<Mutex<Vec<StructuredRequest>>>,
    }
    impl StructuredClient for RecordingOptionsClient {
        fn model_name(&self) -> &'static str {
            "mock-options"
        }
        fn backend_name(&self) -> &'static str {
            "fixture"
        }
        fn complete(
            &self,
            request: StructuredRequest,
        ) -> CacheFuture<'_, ModelOutput<serde_json::Value>> {
            self.requests.lock().unwrap().push(request);
            Box::pin(async move {
                Ok(ModelOutput {
                    value: serde_json::json!({
                        "options": [
                            {"input": "嘉祥：先泡一壶红茶吧。", "note": null},
                            {"input": "嘉祥：红豆和椰子要不要一起试吃？", "note": null},
                            {"input": "[走向吧台检查点心]", "note": null}
                        ]
                    }),
                    usage: Usage::ZERO,
                    metrics: ModelMetrics::default(),
                    input: None,
                    context: (),
                })
            })
        }
        fn complete_native(
            &self,
            request: StructuredRequest,
        ) -> CacheFuture<'_, NativeOutput<serde_json::Value>> {
            Box::pin(async move { Ok(self.complete(request).await?.with_context(None)) })
        }
    }

    let (state, inputs, story, draft) = rich_fixture();
    let turn = 3;
    let planning_cfg = planning_config::checked();
    let review_cfg = nekos::components::review::config::file::load_review_config(
        &planning_config::base().join("review.toml"),
    )
    .unwrap();
    let options_cfg =
        OptionsConfigFile::load_checked(&planning_config::base().join("options.toml")).unwrap();

    // A pending background motive can be due without being ready for payoff.
    let mut recognition_state = state.clone();
    let drama = recognition_state.drama.as_mut().unwrap();
    drama.creative.running_gag = None;
    // Both offers are dormant at this boundary, with no pending performance.
    drama.creative.selected_wish = None;
    drama.creative.wish_cooldown_remaining = 0;
    let hooks = &mut drama.creative.hooks;
    let mut established = hooks
        .iter()
        .find(|h| h.id == "hk-scheduled")
        .unwrap()
        .clone();
    established.id = "hk-established".into();
    established.detail = "UNRESOLVED_MOTIVE".into();
    established.earliest_time = None;
    hooks.push(established);

    // 1. Posterior recognizers exclude uncommitted current_input; Events rechecks time-dormant hooks and excludes closed hooks.
    let session = WorldPlanningSession::new(
        nekos::components::planning::state::StoredPlanningState::new(recognition_state)
            .check()
            .unwrap(),
        &planning_cfg,
        story.clone(),
        UNCOMMITTED_SENTINEL.into(),
        "matrix-seed".into(),
        "fixture-writer",
    )
    .unwrap();
    let mut posterior = session.recognition_tasks().unwrap();
    posterior.push(
        session
            .characterization_task()
            .unwrap()
            .expect("characterization task"),
    );
    let posterior_kinds: BTreeSet<PlanningTask> = posterior.iter().map(|t| t.task).collect();
    for expected in [
        PlanningTask::Persona,
        PlanningTask::Interaction,
        PlanningTask::Events,
        PlanningTask::Relationships,
        PlanningTask::Characterizations,
    ] {
        assert!(
            posterior_kinds.contains(&expected),
            "missing posterior task {expected:?}"
        );
    }
    for req in &posterior {
        let text = req.request.input.text();
        let json: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert!(
            json.get("current_input").is_none(),
            "{} must omit current_input",
            req.task.label()
        );
        assert!(
            !text.contains(UNCOMMITTED_SENTINEL),
            "{} input leaked uncommitted player input",
            req.task.label()
        );
        assert!(
            !req.request.instructions.contains(UNCOMMITTED_SENTINEL),
            "{} instructions leaked uncommitted player input",
            req.task.label()
        );
        assert_eq!(
            json["foreground"],
            serde_json::json!(["红豆", "椰子"]),
            "{:?}",
            req.task
        );
        for internal in ["motive_draw", "character_roll", "recognized_groups"] {
            assert!(
                !text.contains(internal),
                "{:?} exposed {internal}",
                req.task
            );
        }
        if req.task == PlanningTask::Events {
            assert!(text.contains("SCHEDULED_DORMANT_HOOK_DETAIL"));
            assert!(text.contains("UNRESOLVED_MOTIVE"));
            assert!(!text.contains("CLOSED_HOOK_DETAIL"));
            assert!(text.contains("OPEN_HOOK_DETAIL"));
            assert!(text.contains("SELECTED_PAYOFF_DETAIL"));
        }
    }
    // Forward-looking tasks DO receive current_input.
    let bg_req = session.background_task().unwrap();
    assert!(bg_req.request.input.text().contains(UNCOMMITTED_SENTINEL));

    // The joint assessment sees the current input and only the offered dormant wishes.
    let assessment = session.turn_assessment_task().unwrap().unwrap();
    assert_eq!(assessment.task, PlanningTask::TurnAssessment);
    let text = assessment.request.input.text();
    let input: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!(input["current_input"], UNCOMMITTED_SENTINEL);
    assert_eq!(input["foreground"], serde_json::json!(["红豆", "椰子"]));
    assert_eq!(
        input["dormant_wishes"],
        serde_json::json!([
            {"id":"wish-1", "owner":"椰子", "preferred_partner":"红豆", "wish":"WISH_PROPOSAL_TEXT"},
            {"id":"wish-dormant-unselected", "owner":"红豆", "preferred_partner":"椰子", "wish":"UNSELECTED_DORMANT_WISH_TEXT"}
        ])
    );
    assert!(
        assessment
            .request
            .instructions
            .contains("固定 NPC 名单（characters）")
    );
    for marker in [
        "EXPIRED_WISH_TEXT",
        "SECRET_WISH_CLOSED_REASON",
        "wish_pressure",
        "UNRESOLVED_MOTIVE",
        "OPEN_HOOK_DETAIL",
        "SELECTED_PAYOFF_DETAIL",
        "OFFSCREEN_PRIVATE_ACTION",
        "SCHEDULED_DORMANT_HOOK_DETAIL",
    ] {
        assert!(!text.contains(marker), "{marker}");
    }

    // Foreground reconciliation only sees the previous roster and committed history.
    if let Some(task) = session.foreground_task().unwrap() {
        let text = task.request.input.text();
        for marker in [
            UNCOMMITTED_SENTINEL,
            "SCHEDULED_DORMANT_HOOK_DETAIL",
            "OFFSCREEN_PRIVATE_ACTION",
            "OPEN_HOOK_DETAIL",
        ] {
            assert!(!text.contains(marker), "{marker}");
        }
    }

    // 4. Options request path only exposes foreground via OptionsWorldView.
    let options_requests = Arc::new(Mutex::new(Vec::new()));
    let options_client = RecordingOptionsClient {
        requests: Arc::clone(&options_requests),
    };
    let turn_ctx = TurnContext::new(&story, "嘉祥：好。", "req-3", "att-1");
    let options_world = state.options_view();
    generate_options(
        &options_client,
        &options_cfg,
        &turn_ctx,
        Some(&options_world),
        None,
    )
    .await
    .unwrap();
    let captured_options = options_requests.lock().unwrap();
    assert_eq!(captured_options.len(), 1);
    let options_input_text = captured_options[0].input.text();
    let options_input_json: serde_json::Value = serde_json::from_str(&options_input_text).unwrap();
    assert_eq!(
        options_input_json["world"],
        serde_json::json!({"foreground": ["红豆", "椰子"]})
    );
    for forbidden in [
        "OFFSCREEN_PRIVATE_ACTION",
        "VISIBLE_DEPARTURE_OBS",
        "SELECTED_PAYOFF_DETAIL",
        "COMEDY_BEAT_BUILDUP",
        "ENV_PROPOSAL_COND",
        "WISH_PROPOSAL_TEXT",
        "REL_CHAR_TEXT",
        "ACTIVE_RUNNING_GAG_PREMISE",
        "ENDED_RUNNING_GAG_PREMISE",
        "SECRET_ACTIVITY_MATTER",
        "ACTIVE_REJECTION_PREMISE",
        "SCHEDULED_DORMANT_HOOK_DETAIL",
    ] {
        assert!(
            !options_input_text.contains(forbidden),
            "Options request leaked `{forbidden}`"
        );
    }

    // 5. ExpressionTasks with world=Review receives ReviewView JSON without timing or proposal catalog leaks.
    let review_view = state.review_view(turn, &inputs.background().visible);
    let expression_world = serde_json::to_string(&review_view).unwrap();
    let expr_task = TaskConfig::new(TaskConfigData {
        id: "expr_world_matrix".into(),
        enabled: true,
        writer_model: "gemini-4-neon-low".into(),
        history: HistoryPolicy::full(),
        instructions: "expression rules".into(),
        preservation_note: include_str!("fixtures/config/prompts/review/expression-preservation-note.md")
            .trim()
            .into(),
        context: ContextConfig {
            scene: false,
            recent_turns: 1,
            include_target_narrative: true,
            world: WorldMode::Review,
        },
        ruleset: RuleSet {
            version: 2,
            speakers: vec!["红豆".into()],
            aliases: BTreeMap::new(),
            rules: vec![Rule {
                id: "rule_a".into(),
                enabled: true,
                actors: vec!["红豆".into()],
                definition: "check".into(),
                repair: "fix".into(),
                decision: DecisionConfig::Always,
            }],
        },
    })
    .check()
    .unwrap();
    let expr_req =
        prepare_current(&expr_task, &turn_ctx, &draft.narrative, &expression_world).unwrap();
    let expr_text = expr_req.context.input.text();
    for expected in [
        "OFFSCREEN_PRIVATE_ACTION",
        "VISIBLE_DEPARTURE_OBS",
        "CHAR_INTENT_TEXT",
        "SELECTED_PAYOFF_DETAIL",
        "REL_CHAR_TEXT",
    ] {
        assert!(
            expr_text.contains(expected),
            "ExpressionTasks(world=Review) missing `{expected}`"
        );
    }
    for forbidden in [
        "## 本轮计时契约",
        "proposal_catalog",
        "proposal_rejections",
        "ACTIVE_REJECTION_PREMISE",
        "PAYOFF_OPENING_CUE",
        "COMEDY_BEAT_BUILDUP",
        "ENV_PROPOSAL_COND",
        "WISH_PROPOSAL_TEXT",
        "ACTIVE_RUNNING_GAG_PREMISE",
        "ENDED_RUNNING_GAG_PREMISE",
        "SECRET_ACTIVITY_MATTER",
        "SECRET_SCENE_OCCASION",
        "OPEN_HOOK_DETAIL",
        "CLOSED_HOOK_DETAIL",
        "SCHEDULED_DORMANT_HOOK_DETAIL",
        "UNSELECTED_DORMANT_WISH_TEXT",
        "SECRET_REL_GROUP",
        "SECRET_CHAR_ID",
        "SECRET_GAG_PREMISE",
    ] {
        assert!(
            !expr_text.contains(forbidden),
            "ExpressionTasks(world=Review) leaked `{forbidden}`"
        );
    }

    // 6. Repetition::prepare end-to-end with PlanReview::repetition_view_for and populated active_running_gag.
    let proposals = catalog(state.drama.as_ref().unwrap(), turn);
    let rep_view = PlanReview::repetition_view_for(Some(&state), &proposals, turn)
        .expect("populated repetition view");
    let rep_req = repetition::prepare(
        review_cfg.repetition(),
        &RepetitionInput {
            context: &story,
            user_input: "嘉祥：好。",
            draft: &draft,
            planner_context: Some(rep_view),
            attempt_id: "att-1",
            request_id: "req-3",
        },
    )
    .unwrap();
    assert!(!rep_req.instructions.contains("\"嘉祥\""));
    let rep_input_text = rep_req.context.input.text();
    let meta_json_line = rep_input_text
        .strip_prefix("## metadata\n")
        .expect("repetition metadata header")
        .lines()
        .next()
        .unwrap();
    let rep_meta: serde_json::Value = serde_json::from_str(meta_json_line).unwrap();
    assert_eq!(
        rep_meta["planner_context"]["active_running_gag"]["id"],
        "ACTIVE_RUNNING_GAG_ID"
    );
    assert_eq!(
        rep_meta["planner_context"]["active_running_gag"]["premise"],
        "ACTIVE_RUNNING_GAG_PREMISE"
    );
    assert_eq!(
        rep_meta["planner_context"]["active_running_gag"]["next_beat"],
        2
    );
    assert_eq!(
        rep_meta["planner_context"]["active_running_gag"]["closing_beat"],
        true
    );
    for item in rep_meta["planner_context"]["proposals"].as_array().unwrap() {
        assert!(item["reference"].is_string());
        assert!(item.get("content").is_none());
    }
    for expected in [
        "CANDIDATE_NARRATIVE",
        "ACTIVE_RUNNING_GAG_PREMISE",
        "ACTIVE_GAG_PRIOR_BEAT_1",
        "SELECTED_PAYOFF_DETAIL",
        "COMEDY_BEAT_BUILDUP",
        "ENV_PROPOSAL_COND",
        "WISH_PROPOSAL_TEXT",
        "REL_CHAR_TEXT",
        "ACTIVE_REJECTION_PREMISE",
    ] {
        assert!(
            rep_input_text.contains(expected),
            "Repetition::prepare missing `{expected}`"
        );
    }
    for forbidden in [
        "OFFSCREEN_PRIVATE_ACTION",
        "SECRET_PERCEPTION_BASIS",
        "VISIBLE_DEPARTURE_OBS",
        "## 本轮计时契约",
        "proposal_catalog",
        "SECRET_GAG_PREMISE",
        "SECRET_DIR_GAG_PREMISE",
        "ENDED_RUNNING_GAG_PREMISE",
        "ENDED_GAG_REASON",
        "\"origin\"",
        "\"source_turn\"",
        "SECRET_ACTIVITY_MATTER",
        "SECRET_SCENE_OCCASION",
        "OPEN_HOOK_DETAIL",
        "CLOSED_HOOK_DETAIL",
        "SCHEDULED_DORMANT_HOOK_DETAIL",
        "UNSELECTED_DORMANT_WISH_TEXT",
        "STALE_REJECTION_PREMISE",
        "SECRET_REJECTION_SOURCE",
        "FIXTURE_ENVIRONMENT_WRITER_CONTRACT",
        "FIXTURE_ACT_NOW",
        "FIXTURE_RELATIONSHIP_WRITER_CONTRACT",
    ] {
        assert!(
            !rep_input_text.contains(forbidden),
            "Repetition::prepare leaked `{forbidden}`"
        );
    }
}

#[test]
fn dropping_payoff_keeps_the_concurrent_character_direction_in_writer_and_review() {
    let (mut state, inputs, _, _) = rich_fixture();
    let cfg = planning_config::checked().writer_contracts();
    let project = |s: &PlanningState| {
        let w = serde_json::to_string(&inputs.writing_view(Some(s), 3, &cfg).unwrap()).unwrap();
        let mut r = serde_json::to_string(&s.review_view(3, &inputs.background().visible)).unwrap();
        let drama = s.drama.as_ref().unwrap();
        let proposals = catalog(drama, 3);
        r.push_str(&serde_json::to_string(&proposals).unwrap());
        [w, r]
    };
    for text in project(&state) {
        assert!(text.contains("CHAR_INTENT_TEXT") && text.contains("SELECTED_PAYOFF_DETAIL"));
    }
    let d = state.drama.as_mut().unwrap();
    let proposals = ProposalCatalog::new(catalog(d, 3));
    let checked = Rejections::new(vec![ProposalRejection {
        proposal_ref: "payoff:hk-payoff:turn-3".into(),
        scope: RejectionScope::CurrentProposal,
        faulty_premise: "stale plan".into(),
        basis: "replaced".into(),
    }])
    .check(&proposals, true)
    .unwrap();
    let mut rows = vec![];
    checked.merge_into(&mut rows, "audit", 3);
    d.reject_proposals(&rows, &[3, 6, 12]);
    for text in project(&state) {
        assert!(text.contains("CHAR_INTENT_TEXT"));
        assert!(!text.contains("SELECTED_PAYOFF_DETAIL"));
    }
}

#[test]
fn first_comedy_opportunity_only_reaches_writer_not_review_or_repetition() {
    let (mut state, inputs, _, _) = rich_fixture();
    let cfg = planning_config::checked();
    let contracts = cfg.writer_contracts();
    for (permission, expected, secret) in [
        (
            ComedyPermission::Reactive {
                interaction_targets: vec!["红豆".into()],
            },
            serde_json::json!({
                "kind": "reactive",
                "interaction_targets": ["红豆"],
                "contract": "FIXTURE_REACTIVE_COMEDY_CONTRACT"
            }),
            "FIXTURE_REACTIVE_COMEDY_CONTRACT",
        ),
        (
            ComedyPermission::Facet {
                actors: vec!["红豆".into()],
                single_beat: true,
            },
            serde_json::json!({
                "kind": "facet",
                "actors": ["红豆"],
                "single_beat": true,
                "contract": "FIXTURE_FACET_COMEDY_SINGLE"
            }),
            "FIXTURE_FACET_COMEDY_SINGLE",
        ),
        (
            ComedyPermission::Facet {
                actors: vec!["红豆".into()],
                single_beat: false,
            },
            serde_json::json!({
                "kind": "facet",
                "actors": ["红豆"],
                "single_beat": false,
                "contract": "FIXTURE_FACET_COMEDY_MULTI"
            }),
            "FIXTURE_FACET_COMEDY_MULTI",
        ),
    ] {
        let mut drama = DramaState::default();
        drama.creative.comedy_permission = Some(permission);
        state.drama = Some(drama);
        let writer = serde_json::to_value(
            inputs.writing_view(Some(&state), 3, &contracts).unwrap(),
        )
        .unwrap();
        assert_eq!(writer["comedy_opportunity"], expected);
        assert!(writer.get("drama_directions").is_none());
        assert!(!writer.to_string().contains("comedy_permission"));
        assert!(!writer.to_string().contains("gag_discovery_blocked"));
        assert!(!writer.to_string().contains("punch"));
        let proposals = catalog(state.drama.as_ref().unwrap(), 3);
        assert!(proposals.is_empty());
        let review =
            serde_json::to_value(state.review_view(3, &inputs.background().visible)).unwrap();
        let repetition = serde_json::to_value(
            PlanReview::repetition_view_for(Some(&state), &proposals, 3).unwrap(),
        )
        .unwrap();
        let options = serde_json::to_value(state.options_view()).unwrap();
        for view in [review, repetition, options] {
            assert!(!view.to_string().contains("comedy_opportunity"));
            assert!(!view.to_string().contains("comedy_permission"));
            assert!(!view.to_string().contains("interaction_targets"));
            assert!(!view.to_string().contains(secret));
        }
    }
}

#[test]
fn adv_projects_only_current_pages_viewpoint_start_and_space_catalog() {
    use nekos::components::adv::{Repair, Selection, Settings, Timeline};
    let (_, _, mut story, draft) = rich_fixture();
    let dir = tempfile::tempdir().unwrap();
    let catalog = catalog_fixture::catalog();
    let portraits = adv_portraits::install(dir.path(), &catalog);
    let binding = Settings::new(
        "test selection".into(),
        Repair::new(std::num::NonZeroUsize::new(2).unwrap(), "repair".into())
            .check()
            .unwrap(),
    )
    .bind(())
    .unwrap()
    .with_direction(
        std::num::NonZeroUsize::new(2).unwrap(),
        (),
        "PRIVATE_DIRECTION".into(),
        Repair::new(std::num::NonZeroUsize::new(2).unwrap(), "repair".into())
            .check()
            .unwrap(),
        portraits,
    )
    .unwrap();
    let timeline = Timeline::new(catalog);
    let request = |story: &StoryContext, input: &str| {
        let turn = TurnContext::new(story, input, "request", "attempt");
        Selection::prepare(&timeline, &turn, &draft, &binding)
            .unwrap()
            .map(|(_, request)| request)
    };
    assert!(request(&story, "").is_none());
    story.session.scene_id = Some("la-soleil-sunday".into());
    let req = request(&story, "玩家原话").unwrap();
    assert_eq!(req.instructions, "test selection");
    for field in ["expressions", "previous_expressions", "speakers", "expressionTracks", "eyes"] {
        assert!(!req.schema.to_string().contains(field));
        assert!(!req.input.text().contains(field));
    }
    let ctx = req.logical_context.as_ref().unwrap();
    assert!(ctx.fixed.is_empty() && ctx.history.is_empty());
    assert_eq!(ctx.input.text(), req.input.text());
    assert_eq!(
        ctx.kind,
        nekos_inference::ContextKind::Snapshot {
            isolation: SnapshotIsolation::Strict
        }
    );
    let mut input: serde_json::Value = serde_json::from_str(&req.input.text()).unwrap();
    let catalog = input.as_object_mut().unwrap().remove("catalog").unwrap();
    let images = catalog.as_array().unwrap();
    assert!(!images.is_empty());
    for image in images {
        assert_eq!(image.as_object().unwrap().len(), 6);
        for key in ["id", "title", "condition", "space", "site", "base"] {
            assert!(image[key].is_string());
        }
    }
    let dawn = images
        .iter()
        .find(|image| image["id"] == "living-dawn")
        .unwrap();
    assert_eq!(dawn["site"], "living");
    assert_eq!(dawn["base"], "living-morning");
    assert!(dawn.get("view").is_none());
    assert!(!req.schema.to_string().contains("living-morning"));
    assert_eq!(
        input,
        serde_json::json!({"start":"unlisted","viewpoint":"嘉祥","input_pages":1,"pages":["玩家原话","红豆：CANDIDATE_NARRATIVE"]})
    );
    // No prior direction documents exist. Only the director sees the recent committed text.
    let direction = |story: &StoryContext| {
        let turn = TurnContext::new(story, "玩家原话", "request", "attempt");
        nekos::components::adv::Direction::prepare(
            &timeline,
            &turn,
            &draft,
            binding.direction().unwrap(),
        )
        .1
    };
    let mut past = story.transcript[0].clone();
    past.turn.id = "turn-1".into();
    past.turn.user_input.clear();
    past.narrative = "[枫和桂收碗。]".into();
    story.transcript[0].turn.parent_turn_id = Some(past.turn.id.clone());
    story.transcript.insert(0, past.clone());
    past.turn.id = "older".into();
    past.narrative = "EXCLUDED_OLDER".into();
    story.transcript[0].turn.parent_turn_id = Some(past.turn.id.clone());
    story.transcript.insert(0, past);
    let dir = direction(&story);
    let logical = dir.logical_context.as_ref().unwrap();
    assert_eq!(
        logical.authority.as_ref().unwrap().committed_turn_ids,
        ["turn-1", "turn-2"]
    );
    assert!(logical.fixed.is_empty() && logical.history.is_empty());
    assert_eq!(logical.input.text(), dir.input.text());
    let payload: serde_json::Value = serde_json::from_str(&dir.input.text()).unwrap();
    assert_eq!(
        payload["history"],
        serde_json::json!([
            {"input_pages":0,"pages":["[枫和桂收碗。]"]},
            {"input_pages":1,"pages":["嘉祥：晚安。","红豆：晚安。"]}
        ])
    );
    assert_eq!(payload["previous"], serde_json::json!([]));
    assert_eq!(
        payload["state"],
        serde_json::json!({"playerNear":null,"nearPlayer":[],"facing":null,"leaning":[]})
    );
    assert!(dir.schema["properties"]["moves"].is_object());
    assert!(dir.schema["properties"]["shots"].is_object());
    assert!(req.schema["properties"].get("moves").is_none());
    assert!(!req.input.text().contains("playerNear"));
    for field in ["catalog", "transitions", "narrative"] {
        assert!(payload.get(field).is_none(), "{field}");
        assert!(dir.schema["properties"].get(field).is_none(), "{field}");
    }
    assert_eq!(
        payload["expressions"]["eyes"],
        serde_json::json!({
            "labels": {"circle_eyes": "空心圆眼", "star_eyes": "星眼"},
            "actors": {"巧克力": ["circle_eyes", "star_eyes"], "香草": ["circle_eyes"]},
            "overrides": {"香草": {"circle_eyes": "冷面空心圆眼"}}
        })
    );
    for forbidden in [
        "EXCLUDED_OLDER",
        "expressionTracks",
        "face_eye_open",
        "chocola-test",
        "通常_待機",
        "笑み",
    ] {
        assert!(!dir.input.text().contains(forbidden), "{forbidden}");
        assert!(!dir.schema.to_string().contains(forbidden), "{forbidden}");
    }
    let mut chocola_view = story.clone();
    chocola_view.session.player_character = "巧克力".into();
    let chocola_dir = direction(&chocola_view);
    assert_eq!(chocola_dir.schema, dir.schema);
    let chocola_payload: serde_json::Value = serde_json::from_str(&chocola_dir.input.text()).unwrap();
    assert_eq!(
        chocola_payload["expressions"]["eyes"],
        serde_json::json!({
            "labels": {"circle_eyes": "空心圆眼"},
            "actors": {"香草": ["circle_eyes"]},
            "overrides": {"香草": {"circle_eyes": "冷面空心圆眼"}}
        })
    );
    assert_eq!(
        request(&story, "玩家原话").unwrap().input.text(),
        req.input.text()
    );
    story.transcript.clear();
    story.session.last_turn_id = None;
    let empty = direction(&story);
    assert_eq!(dir.instructions, empty.instructions);
    assert_eq!(dir.schema, empty.schema);
    assert!(
        empty
            .logical_context
            .unwrap()
            .authority
            .unwrap()
            .committed_turn_ids
            .is_empty()
    );
    let first = request(&story, "").unwrap();
    assert_eq!(first.instructions, req.instructions);
    assert_eq!(first.schema, req.schema);
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&first.input.text()).unwrap()["start"],
        "living-dawn"
    );
}

#[test]
fn location_discovery_excludes_art_prompts_and_story_history() {
    use nekos::components::adv::{Painting, Policy, Repair, Selection, Settings, Timeline};
    let (_, _, mut story, draft) = rich_fixture();
    story.session.scene_id = Some("la-soleil-friday".into());
    let config: toml::Value = toml::from_str(include_str!("fixtures/config/runtime.toml")).unwrap();
    let mut policy = config["adv"]["images"]["policy"].clone();
    let turn = TurnContext::new(&story, "本轮原话", "req", "att");
    let timeline = Timeline::new(catalog_fixture::catalog());
    for predict in [false, true] {
        policy["predict"] = predict.into();
        let paint = Painting::new(
            "image".into(),
            "low".into(),
            "PRIVATE_STYLE".into(),
            policy
                .clone()
                .try_into::<Policy>()
                .unwrap()
                .check()
                .unwrap(),
        )
        .check()
        .unwrap();
        let binding = Settings::new(
            "discover".into(),
            Repair::new(std::num::NonZeroUsize::new(2).unwrap(), "repair".into())
                .check()
                .unwrap(),
        )
        .with_painting(paint)
        .bind(())
        .unwrap();
        let (_, request) = Selection::prepare(&timeline, &turn, &draft, &binding)
            .unwrap()
            .unwrap();
        let input: serde_json::Value = serde_json::from_str(&request.input.text()).unwrap();
        assert_eq!(input["predict"], predict);
        assert_eq!(input["locations"], serde_json::json!([]));
        let dawn = input["catalog"]
            .as_array()
            .unwrap()
            .iter()
            .find(|image| image["id"] == "living-dawn")
            .unwrap();
        assert_eq!(dawn["base"], "living-morning");
        assert_eq!(dawn["site"], "living");
        assert_eq!(dawn["view"], "facing the table");
        // Only the runtime may populate drawing references from the checked
        // catalog and the branch's previously committed camera descriptions.
        let visual = &request.schema["$defs"]["Visual"];
        assert_eq!(visual["additionalProperties"], false);
        for field in ["reference_view", "original_view"] {
            assert!(visual["properties"].get(field).is_none());
            assert!(!request.input.text().contains(field));
        }
        assert!(!request.schema.to_string().contains("living-morning"));
        assert!(request.logical_context.as_ref().unwrap().history.is_empty());
        assert_eq!(request.instructions, "discover");
        for forbidden in [
            "晚安",
            "客厅场景",
            "PRIVATE_STYLE",
            "generated_images",
            "/api/adv/",
            "data:image/",
            ".png",
        ] {
            assert!(!request.input.text().contains(forbidden));
        }
    }
}
