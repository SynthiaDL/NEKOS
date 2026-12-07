//! Cross-component visibility matrix contract test.
//!
//! Builds ONE rich `PlanningState` + `WorldInputs` fixture containing open/closed events,
//! open/closed hooks, offscreen `background.actors`, turn-local `visible_changes`,
//! relationship characterization, environment/wish/comedy proposals, and proposal rejections,
//! then verifies every downstream consumer's exact visibility boundary in one place.

use nekos::components::{
    context::{HistoryPolicy, PrefixScope, SnapshotIsolation, StoryContext, TranscriptTurn, TurnContext},
    planning::{
        RepetitionView,
        background::{
            BackgroundAction, BackgroundState, BackgroundUpdate, BackgroundUpdateRecord,
            OffscreenActorState, OffscreenExit,
            OffscreenExitReason, Perceptible,
        },
        characterization::Chosen,
        drama::{
            ActivityCoupling, Direction, DirectionCore, DramaState, ExitKind, RetiredDirection,
            Selection, Status, events::*,
            realization::{Realization, Relationship, Scale},
        },
        output::WorldInputs,
        proposals::{
            Proposal, ProposalContent, ProposalRejection, RejectionRecord, RejectionScope, catalog,
            review_feedback_view,
        },
        relationship::Choice as RelationshipChoice,
        state::PlanningState,
    },
    review::{
        AuditId,
        client::AuditTask,
        config::{AuditConfig, AuditWorldMode},
        inputs::{
            proposal_feedback_input, render_continuity_timing_input,
            render_world_input as render_review_world_input,
        },
        requests::{AuditInput, audit_request},
    },
    writing::{
        CheckedTurnDraft, TurnDraft,
        inputs::render_world_input as render_writer_world_input,
    },
};
use nekos_contracts::persistence::{ArchivedTurn, Session};
use std::collections::BTreeMap;

fn rich_fixture() -> (PlanningState, WorldInputs, StoryContext, CheckedTurnDraft) {
    let facets: Vec<nekos::components::planning::drama::Facet> =
        serde_json::from_str(include_str!("../prompts/drama-facets.json")).unwrap();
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
        proposal: HookCandidate {
            detail: "OPEN_HOOK_DETAIL".into(),
            existing_evidence: None,
            earliest_time: None,
        },
        status: HookStatus::Ready,
        evidence: vec![Citation { turn: 2 }],
        ready_since: Some(3),
        payoff_miss_count: 0,
        payoff_backoff_until_turn: None,
        created_turn: 2,
        created_at: "2026-09-03T12:00:00+09:00".into(),
    });
    drama.creative.hooks.push(Hook {
        id: "hk-proposed".into(),
        proposal: HookCandidate {
            detail: "PROPOSED_SETUP_DETAIL".into(),
            existing_evidence: None,
            earliest_time: None,
        },
        status: HookStatus::Proposed,
        evidence: vec![],
        ready_since: None,
        payoff_miss_count: 0,
        payoff_backoff_until_turn: None,
        created_turn: 3,
        created_at: "2026-09-03T12:05:00+09:00".into(),
    });
    drama.creative.hooks.push(Hook {
        id: "hk-payoff".into(),
        proposal: HookCandidate {
            detail: "SELECTED_PAYOFF_DETAIL".into(),
            existing_evidence: Some(Citation { turn: 2 }),
            earliest_time: None,
        },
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
        proposal: HookCandidate {
            detail: "CLOSED_HOOK_DETAIL".into(),
            existing_evidence: None,
            earliest_time: None,
        },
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
            buildup: "COMEDY_BEAT_BUILDUP".into(),
            punch: "COMEDY_BEAT_PUNCH".into(),
            aftershock: Some("COMEDY_BEAT_AFTERSHOCK".into()),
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
            reason: OffscreenExitReason::LeftInPriorTurn,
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
fn cross_component_visibility_matrix_enforces_exact_boundaries() {
    let (state, inputs, story, draft) = rich_fixture();
    let turn = 3;
    let planning_cfg = nekos::components::planning::config::file::PlanningConfigFile::load(
        std::path::Path::new("planning.toml"),
    )
    .unwrap()
    .resolve_checked(std::path::Path::new("."))
    .unwrap()
    .unwrap();
    let writer_contracts = planning_cfg.writer_contracts();
    let writer_cfg = nekos::components::writing::config::file::WritingConfigFile::load(
        std::path::Path::new("writing.toml"),
    )
    .unwrap()
    .draft(std::path::Path::new("."))
    .unwrap();
    let review_cfg = nekos::components::review::config::file::load_review_config(
        std::path::Path::new("review.toml"),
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

    let audit_continuity = audit_request(
        &AuditConfig {
            id: AuditId::new("continuity_reality").unwrap(),
            task: AuditTask::Continuity,
            instructions: "check".into(),
            task_instructions: String::new(),
            history: HistoryPolicy::Full,
            world: AuditWorldMode::Review,
            prefix_scope: PrefixScope::Shared("review_full".into()),
        },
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
    .into_owned();

    let audit_general_with_world = audit_request(
        &AuditConfig {
            id: AuditId::new("provenance_authority").unwrap(),
            task: AuditTask::General,
            instructions: "check".into(),
            task_instructions: String::new(),
            history: HistoryPolicy::Full,
            world: AuditWorldMode::Review,
            prefix_scope: PrefixScope::Shared("review_full".into()),
        },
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
    .into_owned();

    let audit_without_world = audit_request(
        &AuditConfig {
            id: AuditId::new("self_reference").unwrap(),
            task: AuditTask::General,
            instructions: "check".into(),
            task_instructions: String::new(),
            history: HistoryPolicy::Compact {
                compaction_limit: 45_000,
                retain_turns: 5,
            },
            world: AuditWorldMode::None,
            prefix_scope: PrefixScope::Private,
        },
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
    .into_owned();

    let repetition = serde_json::to_string(&RepetitionView {
        writing: state.repetition_writing_view(turn),
        proposals: proposals.iter().map(Proposal::reference_view).collect(),
        active_running_gag: None,
    })
    .unwrap();

    let options = serde_json::to_string(&state.options_view()).unwrap();

    // 1. Event ledger summaries, closed/unselected hooks, activities, retired directions, and internal planner secrets must NOT leak anywhere.
    for (name, payload) in [
        ("writer", &writer),
        ("review", &review_world),
        ("audit(continuity)", &audit_continuity),
        ("audit(general,world=review)", &audit_general_with_world),
        ("audit(world=none)", &audit_without_world),
        ("repetition", &repetition),
        ("options", &options),
    ] {
        for forbidden in [
            "CLOSED_EVENT_MATTER",
            "CLOSED_HOOK_DETAIL",
            "OPEN_HOOK_DETAIL",
            "retired-open-dir",
            "retired-closed-dir",
            "retired_direction_references",
            "actual_events",
            "paused_events",
            "SECRET_REL_GROUP",
            "SECRET_REL_CANDIDATE",
            "SECRET_GAG_PREMISE",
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
            "SECRET_LIVE_DIR_ID",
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
    assert!(!writer.contains("SECRET_GAG_ID"));
    assert!(!options.contains("SECRET_GAG_ID"));
    assert!(!audit_without_world.contains("SECRET_GAG_ID"));

    // Writer prose contracts stay in Writer's WritingView and are stripped from Review and Repetition.
    for contract_snippet in [
        "本轮环境提案是外部客观现场素材",
        "wish非台词稿：",
        "本轮独立关系角色化是创作取向",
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
    assert!(!audit_general_with_world.contains("## 本轮计时契约"));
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
        review_json["drama"]["selected_payoff"]["evidence"],
        serde_json::json!([2])
    );
    assert!(audit_continuity.contains("<draft>\n红豆：CANDIDATE_NARRATIVE\n</draft>"));
    assert!(audit_without_world.contains("<draft>\n红豆：CANDIDATE_NARRATIVE\n</draft>"));
    assert!(!audit_continuity.contains("\"narrative\":"));
    assert!(!audit_without_world.contains("\"narrative\":"));
    assert!(!audit_continuity.contains("## 缓存锚点后的对话记录"));
    assert!(!audit_general_with_world.contains("## 缓存锚点后的对话记录"));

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
        // Event ledger summaries: excluded from all downstream model projections.
        ("OPEN_EVENT_MATTER", [false, false, false, false, false]),
        ("PAUSED_EVENT_MATTER", [false, false, false, false, false]),
        // Unselected open hook excluded everywhere; proposal catalog is Review only.
        ("OPEN_HOOK_DETAIL", [false, false, false, false, false]),
        ("proposal_catalog", [false, true, false, false, false]),
        // Proposed setup & selected payoff expose detail/opening to Writer/Repetition/Review.
        ("PROPOSED_SETUP_DETAIL", [true, true, false, true, false]),
        ("SELECTED_PAYOFF_DETAIL", [true, true, false, true, false]),
        ("PAYOFF_OPENING_BEGINNING", [true, true, false, true, false]),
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
            preservation_note: include_str!("../prompts/review/expression-preservation-note.md")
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
        HistoryPolicy::Compact {
            compaction_limit: 45_000,
            retain_turns: 5,
        },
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
    let full_task = make_task(HistoryPolicy::Full, false, WorldMode::None);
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
    let subscribed = make_task(HistoryPolicy::Full, true, WorldMode::Review);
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
            config::file::ReviewConfigFile,
            repetition::{self, RepetitionInput},
        },
    };
    use nekos_inference::ContextKind;
    use std::path::Path;

    let planning_source = std::fs::read_to_string("planning.toml").unwrap().replacen(
        "[drama_designer.intervention.activity_coupling]\nenabled = false",
        "[drama_designer.intervention.activity_coupling]\nenabled = true",
        1,
    );
    let checked_planning = PlanningConfigFile::parse(&planning_source)
        .unwrap()
        .resolve_checked(Path::new("."))
        .unwrap()
        .unwrap();
    let checked_review = ReviewConfigFile::parse(include_str!("../review.toml"))
        .unwrap()
        .resolve(Path::new("."))
        .unwrap();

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
        state,
        &checked_planning,
        story.clone(),
        "嘉祥：继续。".into(),
        "matrix-seed".into(),
    )
    .unwrap();

    let mut planning_requests = vec![session.background_task().unwrap()];
    planning_requests.extend(session.recognition_tasks().unwrap());
    planning_requests.push(session.input_constraints_task().unwrap().unwrap());
    planning_requests.push(session.coupling_task().unwrap().unwrap());
    planning_requests.push(session.turn_tone_task().unwrap().unwrap());
    planning_requests.push(session.environment_gate_task().unwrap().unwrap());
    planning_requests.push(session.wish_gate_task().unwrap().unwrap());
    planning_requests.push(session.setup_generation_plan().unwrap().unwrap().request);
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
            assert_eq!(logical.compaction, nekos_inference::CompactionPolicy::Full);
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
    for audit in &checked_review.audits {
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
        &checked_review.repetition,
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
