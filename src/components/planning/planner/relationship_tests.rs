use super::*;
use crate::components::context::TranscriptTurn;
use crate::components::planning::PlanningTask;
use crate::components::planning::characterization::Candidate;
use crate::components::planning::config::{CheckedPlanningConfig, PlanningConfig};
use crate::components::planning::relationship::{Config as RelationshipConfig, Group};
use crate::components::planning::tasks::{
    RelationshipEvidence, RelationshipOpportunity, RelationshipRealization, RelationshipsResult,
};
use crate::components::planning::{
    Background, BackgroundChecked, EventsResult, InteractionResult, PersonaResult, Recognition,
    RecognitionResult,
};
use nekos_contracts::persistence::{ArchivedTurn, Session};
use strum::VariantArray;

const PRIMARY_GROUP: &str = "primary_relationship";
const OTHER_GROUP: &str = "other_relationship";
const PRIMARY_CANDIDATE: &str = "primary_candidate";

fn group<'a>(config: &'a CheckedPlanningConfig, id: &str) -> &'a Group {
    config
        .relationships
        .groups
        .iter()
        .find(|group| group.id == id)
        .unwrap()
}

fn config() -> CheckedPlanningConfig {
    let relationships = RelationshipConfig {
        enabled: true,
        base_probability: 1.0,
        missed_probability_step: 0.1,
        // Deliberately store the other group first: test semantics use IDs.
        groups: [
            (OTHER_GROUP, "other_candidate", "巧克力", "香草"),
            (PRIMARY_GROUP, PRIMARY_CANDIDATE, "香草", "巧克力"),
        ]
        .into_iter()
        .map(|(id, candidate, actor, counterpart)| Group {
            id: id.into(),
            actor: actor.into(),
            counterpart: counterpart.into(),
            definition: "主动表达与对方相伴的愿望".into(),
            candidate_ids: vec![candidate.into()],
        })
        .collect(),
        candidates: [
            ("other_candidate", "巧克力", "香草"),
            (PRIMARY_CANDIDATE, "香草", "巧克力"),
        ]
        .into_iter()
        .map(|(id, actor, counterpart)| Candidate {
            id: id.into(),
            actor: actor.into(),
            counterpart: counterpart.into(),
            facet_id: "fixture_facet".into(),
            characterization: "共同看图鉴".into(),
            activation: crate::components::planning::characterization::Activation::Evidence,
            prerequisite: "对方展示感兴趣的东西".into(),
            weight: 1,
        })
        .collect(),
        writer_contract: "fixture relationship writer contract".into(),
    };
    let compact = crate::components::context::HistoryPolicy::compact(65000, 8).unwrap();
    let config =
        PlanningConfig::from_data(crate::components::planning::config::PlanningConfigData {
            writer_policies: [(
                "fixture-writer".into(),
                crate::components::planning::config::WriterPolicy {
                    character_probability: 1.0,
                    plot_probability: 1.0,
                    motive_probability: 1.0,
                },
            )]
            .into(),
            characters: vec!["巧克力".into(), "香草".into(), "红豆".into(), "椰子".into()],
            protocol_correction: "fixture protocol correction".into(),
            background: crate::components::planning::config::BackgroundContextConfig {
                history: crate::components::context::HistoryPolicy::full(),
                prefix_scope: crate::components::context::PrefixScope::Private,
                contract: "fixture background contract".into(),
            },
            instructions: PlanningTask::VARIANTS
                .iter()
                .copied()
                .filter(|task| task.uses_planner_instructions())
                .map(|task| (task, format!("fixture {}", task.configuration_key())))
                .collect(),
            histories: crate::components::planning::config::PlannerHistoryConfig {
                foreground: compact,
                persona: compact,
                relationships: compact,
                characterizations: compact,
                interaction: compact,
                events: compact,
                turn_assessment: compact,
            },
            persona_metric_window: 1,
            relationships_opportunity_window: 1,
            characterizations_metric_window: 1,
            relationships,
        });
    CheckedPlanningConfig::new(config, None).unwrap()
}

fn planner<'a>(config: &'a CheckedPlanningConfig, session: &str) -> WorldPlanningSession<'a> {
    let mut state = PlanningState::default();
    state.background.foreground = config.characters.clone();
    state.relationships.through = 1;
    WorldPlanningSession::new(
        crate::components::planning::state::StoredPlanningState::new(state)
            .check()
            .unwrap(),
        config,
        StoryContext {
            session: Session {
                id: session.into(),
                player_character: "嘉祥".into(),
                scene_id: None,
                fork_origin: None,
                last_turn_id: Some("turn-3".into()),
                context_revision: 0,
            },
            current_time: "2026-10-20T12:00:00Z".into(),
            scene_context: "一起看蛋糕图鉴".into(),
            transcript: (1..=3)
                .map(|turn| TranscriptTurn {
                    turn: ArchivedTurn {
                        id: format!("turn-{turn}"),
                        session_id: session.into(),
                        parent_turn_id: (turn > 1).then(|| format!("turn-{}", turn - 1)),
                        request_id: format!("request-{turn}"),
                        turn_sequence: turn,
                        user_input: "继续看书".into(),
                        end_time: "2026-10-20T12:00:00Z".into(),
                    },
                    narrative: "巧克力指着蛋糕图鉴，香草靠近看。".into(),
                })
                .collect(),
        },
        "未提交的全新邀请不能作证据".into(),
        "relationship-test-root".into(),
        "fixture-writer",
    )
    .unwrap()
}

fn result(config: &CheckedPlanningConfig) -> RelationshipsResult {
    let group = group(config, PRIMARY_GROUP);
    RelationshipsResult {
        opportunities: vec![RelationshipOpportunity {
            group_id: group.id.clone(),
            candidates: vec![group.candidate_ids[0].clone()],
            evidence: vec![RelationshipEvidence { turn: 3 }],
        }],
        realizations: vec![
            RelationshipRealization {
                turn: 2,
                groups: vec![group.id.clone()],
            },
            RelationshipRealization {
                turn: 3,
                groups: vec![],
            },
        ],
    }
}

fn background(planner: &WorldPlanningSession) -> Background<BackgroundChecked> {
    planner
        .check_background(Background::new(
            crate::components::planning::background::BackgroundUpdate {
                target_time: planner.context.current_time.clone(),
                foreground: planner.characters.clone(),
                updates: vec![],
                visible: vec![],
                offscreen_exits: vec![],
            },
        ))
        .unwrap()
}

#[test]
fn request_separates_recent_opportunity_from_realization_backlog() {
    let config = config();
    let planner = planner(&config, "session");
    let mut tasks = planner.recognition_tasks().unwrap();
    assert_eq!(tasks.len(), 1, "relationships works without ordinary drama");
    assert_eq!(tasks[0].task, PlanningTask::Relationships);
    let input: serde_json::Value = serde_json::from_str(&tasks[0].request.input.text()).unwrap();
    assert!(input.get("scene").is_none());
    assert!(input.get("committed_turns").is_none());
    assert!(input.get("current_input").is_none());
    assert!(input.get("player_character").is_none());
    assert!(input.get("characters").is_none());
    assert!(input["drama"].get("relationship_groups").is_none());
    assert!(
        tasks[0]
            .request
            .instructions
            .contains("## 固定 NPC 名单（characters）\n")
    );
    assert!(
        tasks[0]
            .request
            .instructions
            .contains("## 有向关系动机组（relationship_groups）\n")
    );
    assert!(tasks[0].request.instructions.contains(PRIMARY_GROUP));
    assert!(tasks[0].request.instructions.contains(PRIMARY_CANDIDATE));
    assert_eq!(tasks[0].committed_turns, [2, 3]);
    assert_eq!(input["drama"]["opportunity_turns"], serde_json::json!([3]));
    assert_eq!(
        input["drama"]["realization_turns"],
        serde_json::json!([2, 3])
    );
    tasks[0].bind(planner.context(), "att", "req").unwrap();
    let logical = tasks[0].request.logical_context.as_ref().unwrap();
    assert_eq!(logical.required_from_entry_id.as_deref(), Some("turn-2"));
    assert_eq!(logical.history.len(), 3);
    assert!(planner.prepare_relationships(result(&config)).is_ok());
}

#[test]
fn rejects_wrong_group_candidate_stale_stimulus_and_incomplete_realizations() {
    let config = config();
    let planner = planner(&config, "session");
    let original = planner.state.clone();
    let mut wrong_candidate = result(&config);
    wrong_candidate.opportunities[0].candidates = group(&config, OTHER_GROUP).candidate_ids.clone();
    let mut stale_stimulus = result(&config);
    stale_stimulus.opportunities[0].evidence[0].turn = 2;
    let mut missing_turn = result(&config);
    missing_turn.realizations.pop();
    let mut old_realization = result(&config);
    old_realization.realizations[0].turn = 1;
    let mut duplicate = result(&config);
    duplicate
        .realizations
        .push(duplicate.realizations[0].clone());
    for invalid in [
        wrong_candidate,
        stale_stimulus,
        missing_turn,
        old_realization,
        duplicate,
    ] {
        assert!(planner.prepare_relationships(invalid).is_err());
        assert_eq!(planner.state, original);
    }
}

#[test]
fn checked_results_are_session_bound_and_finalize_is_once_and_required() {
    let config = config();
    let mut first = planner(&config, "first");
    let second = planner(&config, "second");
    let first_background = background(&first);
    let checked = first
        .check_recognition(
            Recognition::new(RecognitionResult::Relationships(result(&config))),
            &first_background,
        )
        .unwrap();
    let second_original = second.state.clone();
    let second_bg = background(&second);
    assert!(
        second
            .prepare_recognitions(second_bg, vec![checked])
            .is_err()
    );
    assert_eq!(second.state, second_original);
    let checked = first
        .check_recognition(
            Recognition::new(RecognitionResult::Relationships(result(&config))),
            &first_background,
        )
        .unwrap();
    first
        .prepare_recognitions(first_background, vec![checked])
        .unwrap()
        .apply(&mut first)
        .unwrap();
    assert!(first.state.relationships.choice.is_none());
    first.finalize_relationship_characterization().unwrap();
    assert!(first.state.relationships.choice.is_some());
    assert!(first.prepare_relationships(result(&config)).is_err());
    let finalized = first.state.clone();
    assert!(first.finalize_relationship_characterization().is_err());
    assert_eq!(first.state, finalized);
    assert!(first.into_plan().is_ok());
    let mut missing = planner(&config, "missing");
    let bg = background(&missing);
    assert!(missing.prepare_recognitions(bg, vec![]).is_err());
    assert!(missing.finalize_relationship_characterization().is_err());
    assert!(missing.into_plan().is_err());
}

#[test]
fn proactive_classification_does_not_waive_relationship_evidence() {
    let (mut raw, drama) = config().into_unchecked();
    for c in &mut raw.relationships.candidates {
        c.activation = crate::components::planning::characterization::Activation::Proactive;
    }
    let settings = CheckedPlanningConfig::new(raw, drama).unwrap();
    let mut session = planner(&settings, "proactive");
    let tasks = session.recognition_tasks().unwrap();
    assert!(
        tasks[0]
            .request
            .instructions
            .contains("对方展示感兴趣的东西")
    );
    assert!(!tasks[0].request.instructions.contains("activation"));
    let mut observation = result(&settings);
    observation.opportunities[0].evidence.clear();
    assert!(session.prepare_relationships(observation.clone()).is_err());
    observation.opportunities.clear();
    let bg = background(&session);
    accept_relationships(&mut session, bg, observation);
    session.finalize_relationship_characterization().unwrap();
    assert!(session.state.relationships.choice.is_none());
    assert!(
        session
            .state
            .relationships
            .trace
            .as_ref()
            .unwrap()
            .groups
            .is_empty()
    );
}

#[test]
fn empty_or_newly_offscreen_opportunity_does_not_accumulate() {
    let config = config();
    let group = group(&config, PRIMARY_GROUP);
    for empty in [true, false] {
        let mut planner = planner(&config, "scene-change");
        planner.state.relationships.groups.insert(
            group.id.clone(),
            crate::components::planning::relationship::GroupState {
                missed_opportunities: 7,
                evidence_through: 1,
            },
        );
        let mut update = crate::components::planning::background::BackgroundUpdate {
            target_time: planner.context.current_time.clone(),
            foreground: planner.characters.clone(),
            updates: vec![],
            visible: vec![],
            offscreen_exits: vec![],
        };
        if !empty {
            update.foreground.retain(|actor| *actor != group.actor);
            update
                .updates
                .push(crate::components::planning::background::BackgroundAction {
                    actor: group.actor.clone(),
                    location: "卧室".into(),
                    action: "回房休息，已不在当前现场".into(),
                });
            update
                .offscreen_exits
                .push(crate::components::planning::background::OffscreenExit {
                    actor: group.actor.clone(),
                    reason:
                        crate::components::planning::background::OffscreenExitReason::PlayerLeft,
                    basis: "玩家已离开她所在的房间".into(),
                });
        }
        let background = planner.check_background(Background::new(update)).unwrap();
        let mut value = result(&config);
        if empty {
            value.opportunities.clear();
        }
        for realization in &mut value.realizations {
            realization.groups.clear();
        }
        let checked = planner
            .check_recognition(
                Recognition::new(RecognitionResult::Relationships(value)),
                &background,
            )
            .unwrap();
        planner
            .prepare_recognitions(background, vec![checked])
            .unwrap()
            .apply(&mut planner)
            .unwrap();
        planner.finalize_relationship_characterization().unwrap();
        assert!(planner.state.relationships.choice.is_none());
        assert_eq!(
            planner.state.relationships.groups[&group.id].missed_opportunities,
            7
        );
    }
}

#[test]
fn ordinary_dedup_checks_directed_pair_even_when_catalogs_reuse_an_id() {
    use crate::components::planning::characterization::Chosen;
    use crate::components::planning::drama::Selection;
    use crate::components::planning::drama::realization::{
        Counterpart, Realization, Relation, Relationship, Scale,
    };
    let config = config();
    let group = group(&config, PRIMARY_GROUP);
    let drama = ordinary_config().drama().unwrap().clone();
    let selection = |actor: &str, counterpart: &str| Selection {
        actor: actor.into(),
        facet: drama
            .facets()
            .iter()
            .find(|f| f.characters.iter().any(|a| a == actor))
            .unwrap()
            .into(),
        realization: Realization {
            scale: Scale::SingleBeat,
            relationship: Relationship::Required {
                relation: Relation::Interaction,
                counterpart: Counterpart::Npc(counterpart.into()),
            },
        },
        stays_in: None,
        characterization: Some(Chosen {
            id: group.candidate_ids[0].clone(),
            characterization: "另一份显式目录可复用同名ID".into(),
        }),
    };
    assert!(ordinary_relationship_group_is_assigned(
        group,
        &[&selection(&group.actor, &group.counterpart)]
    ));
    assert!(!ordinary_relationship_group_is_assigned(
        group,
        &[&selection("红豆", &group.counterpart)]
    ));
    assert!(!ordinary_relationship_group_is_assigned(
        group,
        &[&selection(&group.actor, "椰子")]
    ));
}

fn ordinary_config() -> CheckedPlanningConfig {
    use crate::components::planning::drama::{
        ActivityCouplingConfig, CastSizeWeights, DiversityConfig, DramaConfig, Facet, Impact,
        InterventionConfig,
    };
    let (planning, _) = config().into_unchecked();
    let drama = DramaConfig::new(
        crate::components::planning::characterization::Config {
            enabled: true,
            characterization_preference_probability: 0.5,
            candidates: planning.relationships.candidates.clone(),
        },
        fixture_creative_config(),
        InterventionConfig {
            counterpart_selection:
                crate::components::planning::drama::CounterpartSelectionConfig::Uniform {},
            activity_coupling: ActivityCouplingConfig {
                enabled: false,
                history: crate::components::context::HistoryPolicy::compact(22000, 8).unwrap(),
                instructions: "fixture coupling".into(),
                strong_coupling_allowed_facets: vec![],
            },
            diversity: DiversityConfig {
                appearance_window: 8,
                appearance_penalty: 2,
            },
            cooldown_turns: 2,
            activity_time: test_time_config(),
            max_direction_actors: 4,
            sampling_seed: None,
        },
        true,
        vec![Facet {
            id: "fixture_facet".into(),
            characters: planning.characters.clone(),
            description: "共同体验".into(),
            boundary: None,
            impact: Impact::SingleOrMultiBeat,
            comedy_eligible: false,
            wish_eligible: false,
            profiles: test_profiles(),
        }],
        0.0,
        0.0,
        5.0,
        10.0,
        CastSizeWeights {
            single: 1,
            pair: 1,
            trio: 1,
        },
        crate::planning_test_support::drama_writer_contracts(),
    );
    let drama = drama.check(&planning.characters).unwrap();
    CheckedPlanningConfig::new(planning, Some(drama)).unwrap()
}

fn test_profiles() -> Vec<crate::components::planning::drama::realization::Profile> {
    use crate::components::planning::drama::realization::{Profile, Relation, Scale, Target};
    use strum::VariantArray;
    Scale::VARIANTS
        .iter()
        .copied()
        .map(|scale| Profile {
            scale,
            scale_weight: 1,
            relation_weight: 1,
            required: false,
            relation: Relation::Participation,
            target: Target::SceneNpc,
        })
        .collect()
}

fn test_time_config() -> crate::components::planning::drama::time::ActivityTimeConfig {
    use crate::components::planning::drama::activity::Span;
    use strum::VariantArray;
    let (shortest_minutes, longest_minutes) = Span::VARIANTS
        .iter()
        .map(|&span| {
            let (shortest, longest) = match span {
                Span::FewMinutes => (2.0, 5.0),
                Span::QuarterHour => (10.0, 20.0),
                Span::HalfHour => (20.0, 40.0),
                Span::Hour => (45.0, 90.0),
                Span::Hours => (120.0, 300.0),
            };
            ((span, shortest), (span, longest))
        })
        .unzip();
    crate::components::planning::drama::time::ActivityTimeConfig::new(
        150,
        1.0,
        0.5,
        shortest_minutes,
        longest_minutes,
    )
    .unwrap()
}

fn accept_with_ordinary_drama(
    planner: &mut WorldPlanningSession,
    relationships: RelationshipsResult,
) {
    let background = background(planner);
    let persona = PersonaResult {
        eligibility: planner
            .characters
            .iter()
            .map(|actor| crate::components::planning::drama::Eligibility {
                actor: actor.clone(),
                available: true,
                present: false,
                exclusions: vec![],
                active_facets: vec![],
            })
            .collect(),
        appearances: (1..=3)
            .map(|turn| crate::components::planning::drama::AppearanceBatch {
                turn,
                facets: vec![],
            })
            .collect(),
    };
    let interaction = InteractionResult {
        activity_turns: (1..=3)
            .map(|turn| crate::components::planning::drama::activity::Turn {
                turn,
                activities: vec![],
                scenes: vec![],
            })
            .collect(),
        pending_requests: vec![],
    };
    let events = EventsResult {
        reviews: vec![],
        facts: crate::components::planning::drama::events::FactReview::default(),
    };
    let checked = [
        RecognitionResult::Relationships(relationships),
        RecognitionResult::Persona(persona),
        RecognitionResult::Interaction(interaction),
        RecognitionResult::Events(events),
    ]
    .into_iter()
    .map(|value| {
        planner
            .check_recognition(Recognition::new(value), &background)
            .unwrap()
    })
    .collect();
    planner
        .prepare_recognitions(background, checked)
        .unwrap()
        .apply(planner)
        .unwrap();
}

fn install_drawn_selection(
    planner: &mut WorldPlanningSession,
    config: &CheckedPlanningConfig,
) -> String {
    use crate::components::planning::drama::realization::{
        Counterpart, PreparedSlot, Relation, Scale,
    };
    use crate::components::planning::drama::{PendingOrdinaryDraw, PendingOrdinarySlot};
    let candidate = config
        .relationships
        .candidates
        .iter()
        .find(|c| c.id == group(config, PRIMARY_GROUP).candidate_ids[0])
        .unwrap();
    let facet = config
        .drama()
        .unwrap()
        .facets()
        .iter()
        .find(|f| f.id == candidate.facet_id)
        .unwrap()
        .clone();
    planner.state.drama.as_mut().unwrap().pending_ordinary_draw = Some(PendingOrdinaryDraw {
        proactive_ids: Vec::new(),
        seed: "ordinary-draw-seed".into(),
        turn: 4,
        at: planner.context.current_time.clone(),
        allow_comedy: false,
        slots: vec![PendingOrdinarySlot {
            actor: candidate.actor.clone(),
            comedy_eligible: facet.comedy_eligible,
            facet: facet.into(),
            realization: PreparedSlot {
                scale: Scale::SingleBeat,
                required: true,
                relation: Relation::Interaction,
                target: crate::components::planning::drama::realization::Target::SceneParticipant,
                options: vec![Some(Counterpart::Npc(candidate.counterpart.clone()))],
                weights: vec![1],
            },
            stays_in: None,
        }],
        eligibility: vec![],
    });
    candidate.id.clone()
}

#[test]
fn ordinary_checked_assignment_transfers_pending_then_deduplicates_only_its_group() {
    for same_group in [true, false] {
        let config = ordinary_config();
        let mut planner = planner(&config, "ordinary-assignment");
        let mut recognition = result(&config);
        let group = group(
            &config,
            if same_group {
                PRIMARY_GROUP
            } else {
                OTHER_GROUP
            },
        );
        recognition.opportunities[0].group_id = group.id.clone();
        recognition.opportunities[0].candidates = vec![group.candidate_ids[0].clone()];
        accept_with_ordinary_drama(&mut planner, recognition);
        let candidate_id = install_drawn_selection(&mut planner, &config);
        let task = planner
            .characterization_template()
            .unwrap()
            .unwrap()
            .narrow(&planner)
            .unwrap()
            .unwrap();
        if same_group {
            let origin = planner.relationship_pending.as_ref().unwrap().origin;
            planner.relationship_pending.as_mut().unwrap().origin = PlanningBoundaryId::new();
            let stale_checked = task
                .check_output(crate::components::planning::CharacterizationsResult {
                    characterizations: vec![candidate_id.clone()],
                })
                .unwrap();
            let unchanged = planner.state.clone();
            assert!(planner.apply_draw_characterizations(stale_checked).is_err());
            assert_eq!(planner.state, unchanged);
            planner.relationship_pending.as_mut().unwrap().origin = origin;
        }
        let late = task
            .check_output(crate::components::planning::CharacterizationsResult {
                characterizations: vec![candidate_id.clone()],
            })
            .unwrap();
        let checked = task
            .check_output(crate::components::planning::CharacterizationsResult {
                characterizations: vec![candidate_id.clone()],
            })
            .unwrap();
        let before = planner.boundary;
        planner.apply_draw_characterizations(checked).unwrap();
        assert_ne!(planner.boundary, before);
        assert_eq!(
            planner.relationship_pending.as_ref().unwrap().origin,
            planner.boundary
        );
        planner.finalize_relationship_characterization().unwrap();
        assert_eq!(planner.state.relationships.choice.is_none(), same_group);
        if same_group {
            assert_eq!(
                planner.state.relationships.groups[&group.id].missed_opportunities,
                0,
            );
        }
        assert!(
            planner
                .characterization_template()
                .unwrap()
                .unwrap()
                .narrow(&planner)
                .unwrap()
                .is_none()
        );
        let finalized = planner.state.clone();
        assert!(planner.apply_draw_characterizations(late).is_err());
        assert_eq!(planner.state, finalized);
        if !same_group {
            assert_eq!(
                planner
                    .state
                    .relationships
                    .choice
                    .as_ref()
                    .unwrap()
                    .group_id,
                group.id
            );
        }
    }
}

#[test]
fn pending_ordinary_draw_blocks_relationship_creative_and_plan_until_resolved() {
    let config = ordinary_config();
    let mut planner = planner(&config, "pending-guards");
    accept_with_ordinary_drama(&mut planner, result(&config));
    let candidate_id = install_drawn_selection(&mut planner, &config);
    assert!(planner.has_pending_ordinary_draw());
    assert!(planner.finalize_relationship_characterization().is_err());
    assert!(crate::components::planning::creative::CreativeUpdate::prepare(&planner).is_err());
    let task = planner
        .characterization_template()
        .unwrap()
        .unwrap()
        .narrow(&planner)
        .unwrap()
        .unwrap();
    let checked = task
        .check_output(crate::components::planning::CharacterizationsResult {
            characterizations: vec![candidate_id],
        })
        .unwrap();
    planner.apply_draw_characterizations(checked).unwrap();
    assert!(!planner.has_pending_ordinary_draw());
    planner.finalize_relationship_characterization().unwrap();
    let mut err_planner = self::planner(&config, "pending-into-plan");
    accept_with_ordinary_drama(&mut err_planner, result(&config));
    install_drawn_selection(&mut err_planner, &config);
    assert!(err_planner.into_plan().is_err());
}

fn accept_relationships(
    planner: &mut WorldPlanningSession,
    background: Background<BackgroundChecked>,
    value: RelationshipsResult,
) {
    let checked = planner
        .check_recognition(
            Recognition::new(RecognitionResult::Relationships(value)),
            &background,
        )
        .unwrap();
    planner
        .prepare_recognitions(background, vec![checked])
        .unwrap()
        .apply(planner)
        .unwrap();
}

#[test]
fn time_jump_discards_old_opportunity_but_settles_prose_then_resumes() {
    let config = config();
    let group = group(&config, PRIMARY_GROUP);
    let mut planner = planner(&config, "jump");
    planner.state.relationships.groups.insert(
        group.id.clone(),
        crate::components::planning::relationship::GroupState {
            missed_opportunities: 7,
            evidence_through: 1,
        },
    );
    let jump = planner
        .check_background(Background::new(
            crate::components::planning::background::BackgroundUpdate {
                target_time: "2026-10-20T14:00:00Z".into(),
                foreground: planner.characters.clone(),
                updates: vec![],
                visible: vec![],
                offscreen_exits: vec![],
            },
        ))
        .unwrap();
    accept_relationships(&mut planner, jump, result(&config));
    assert_eq!(planner.context.current_time, "2026-10-20T12:00:00Z");
    planner.finalize_relationship_characterization().unwrap();
    assert!(planner.state.relationships.choice.is_none());
    assert_eq!(planner.state.relationships.through, 3);
    assert_eq!(
        planner.state.relationships.groups[&group.id].missed_opportunities,
        0
    );
    assert_eq!(
        planner.state.relationships.groups[&group.id].evidence_through,
        2
    );

    let mut context = planner.context().clone();
    let mut fresh = context.transcript.last().unwrap().clone();
    fresh.turn.id = "turn-4".into();
    fresh.turn.parent_turn_id = Some("turn-3".into());
    fresh.turn.request_id = "request-4".into();
    fresh.turn.turn_sequence = 4;
    fresh.turn.end_time = "2026-10-20T14:02:00Z".into();
    fresh.narrative = "下午，巧克力重新翻开图鉴，香草凑近看她指着的新蛋糕。".into();
    context.current_time.clone_from(&fresh.turn.end_time);
    context.session.last_turn_id = Some(fresh.turn.id.clone());
    context.transcript.push(fresh);
    let mut next = WorldPlanningSession::new(
        crate::components::planning::state::StoredPlanningState::new(planner.state.clone())
            .check()
            .unwrap(),
        &config,
        context,
        "继续翻看图鉴".into(),
        "relationship-test-root".into(),
        "fixture-writer",
    )
    .unwrap();
    let mut value = result(&config);
    value.opportunities[0].evidence[0].turn = 4;
    value.realizations = vec![RelationshipRealization {
        turn: 4,
        groups: vec![],
    }];
    let normal = background(&next);
    accept_relationships(&mut next, normal, value);
    next.finalize_relationship_characterization().unwrap();
    assert!(next.state.relationships.choice.is_some());
    assert_eq!(
        next.state.relationships.groups[&group.id].missed_opportunities,
        1
    );
}

fn fixture_creative_config() -> crate::components::planning::drama::events::CreativePlanningConfig {
    use crate::components::context::HistoryPolicy;
    use crate::components::planning::drama::events::{
        ComedyEscalationConfig, CreativePlanningConfig, EnvironmentConfig, FacetComedyConfig,
        PayoffConfig, ReactiveComedyConfig,
    };
    let history = HistoryPolicy::compact(65000, 8).unwrap();
    CreativePlanningConfig {
        facet_comedy: FacetComedyConfig {
            enabled: false,
            probability: 0.25,
            writer_contracts: Some(
                crate::components::planning::drama::events::FacetComedyWriterContracts {
                    single_beat: "facet single".into(),
                    multi_beat: "facet multi".into(),
                },
            ),
        },
        setups: crate::components::planning::drama::events::SetupsConfig {
            candidate_count: 5,
            max_active_hooks: 30,
            max_scheduled_hooks: 40,
        },
        payoff: PayoffConfig {
            backoff_schedule_turns: vec![3, 6, 12],
        },
        reactive_comedy: ReactiveComedyConfig {
            enabled: false,
            probability: 1.0,
            writer_contract: Some("reactive".into()),
        },
        comedy_escalation: ComedyEscalationConfig {
            enabled: false,
            soft_beats: 3,
            hard_max_beats: 5,
            writer_contracts: Some(
                crate::components::planning::drama::events::ComedyWriterContracts {
                    advance: "advance".into(),
                    soft_limit: "player led".into(),
                    closing_only: "close".into(),
                },
            ),
        },
        environment: EnvironmentConfig {
            enabled: false,
            entry_probability: 0.5,
            offbeat_probability: 0.2,
            turn_pressure: 1.0,
            minute_cap: 30.0,
            minutes_per_pressure: 10.0,
            probability_divisor: 16.0,
            cooldown_turns: 2,
            dedup_window: 8,
            writer_contracts: Some(
                crate::components::planning::drama::events::EnvironmentWriterContracts {
                    common: "environment fixture".into(),
                    everyday: "daily".into(),
                    offbeat: "unusual".into(),
                },
            ),
        },
        wish: crate::components::planning::drama::events::WishConfig {
            enabled: false,
            target_pool_size: 2,
            max_dormant_wishes: 4,
            max_dormant_turns: 16,
            max_unperformed_attempts: 2,
            generation_cooldown_turns: 2,
            surface_cooldown_turns: 2,
            dedup_window: 8,
            turn_pressure: 1.0,
            minute_cap: 30.0,
            minutes_per_pressure: 10.0,
            probability_divisor: 16.0,
            history,
            timeout_seconds: 180,
            instructions: "wish fixture".into(),
            writer_contracts: None,
            partner_selection: crate::components::planning::drama::WishPartnerSelectionConfig::Uniform {
                include_player: true,
                allow_solo: true,
            },
        },
    }
}

#[test]
fn writer_character_policy_controls_independent_relationships_without_losing_observations() {
    let config = config();
    let mut planner = planner(&config, "no-character-intervention");
    planner.policy.character_probability = 0.0;
    let bg = background(&planner);
    accept_relationships(&mut planner, bg, result(&config));
    planner.finalize_relationship_characterization().unwrap();
    let diagnostic = planner.relationship_diagnostic().unwrap();
    let gate = diagnostic.gate.unwrap();
    assert_eq!(gate.recognized_groups, 1);
    assert!(!gate.allowed && !gate.time_jump);
    assert!(gate.roll >= gate.probability);
    assert!(diagnostic.trace.groups.is_empty());
    assert!(planner.state.relationships.choice.is_none());
    assert_eq!(planner.state.relationships.through, 3);
    assert_eq!(
        planner.state.relationships.groups[PRIMARY_GROUP].missed_opportunities,
        0
    );
}

#[test]
fn resolving_characterization_keeps_the_already_selected_plot() {
    use crate::components::planning::drama::CreativeTarget;
    let config = ordinary_config();
    let mut planner = planner(&config, "deferred-plot");
    accept_with_ordinary_drama(&mut planner, result(&config));
    let candidate = install_drawn_selection(&mut planner, &config);
    planner.decision.target = Some(CreativeTarget::Payoff("prior-choice".into()));
    let task = planner
        .characterization_template()
        .unwrap()
        .unwrap()
        .narrow(&planner)
        .unwrap()
        .unwrap();
    let checked = task
        .check_output(crate::components::planning::CharacterizationsResult {
            characterizations: vec![candidate],
        })
        .unwrap();
    planner.apply_draw_characterizations(checked).unwrap();
    assert!(
        matches!(&planner.creative_decision().target,Some(CreativeTarget::Payoff(id)) if id=="prior-choice")
    );
    assert!(!planner.drawn_characterization_selections().is_empty());
}

fn comedy_config() -> CheckedPlanningConfig {
    let (planning, drama) = ordinary_config().into_unchecked();
    let mut drama = drama.unwrap().into_unchecked();
    drama.event_designer_mut().comedy_escalation.enabled = true;
    drama.event_designer_mut().facet_comedy.enabled = true;
    let drama = drama.check(&planning.characters).unwrap();
    CheckedPlanningConfig::new(planning, Some(drama)).unwrap()
}

#[test]
fn foreground_settlement_checks_deltas_before_the_online_gates_and_does_not_repeat_them() {
    use crate::components::planning::{Settlement, background::OffscreenActorState};
    use serde_json::json;
    let cfg = comedy_config();
    let mut session = planner(&cfg, "foreground");
    session.state.through_time = Some(session.context.current_time.clone());
    session.state.observed_through_turn_id = Some("turn-2".into());
    session.state.background.foreground.retain(|a| a != "香草");
    session.state.background.actors.insert(
        "香草".into(),
        OffscreenActorState::new("厨房", "洗杯子", "2026-10-20T11:55:00Z"),
    );
    let req = session.foreground_task().unwrap().unwrap();
    assert_eq!(req.committed_turns, [3]);
    let input = req.request.input.text();
    assert!(!input.contains("洗杯子") && !input.contains("未提交"));
    let delta = json!({
        "entered":[{"actor":"香草","turn":3,"basis":"推门进来"}],
        "exited":[{"actor":"红豆","turn":3,"basis":"已经走出房门","location":"走廊","action":"走出房门"}]
    });
    let check = |raw| {
        Settlement::new(&session, req.task, req.request.check_output(raw).unwrap()).check(&session)
    };
    for (field, value) in [
        ("actor", json!("香草")),
        ("basis", json!(" ")),
        ("turn", json!(2)),
        ("turn", json!(4)),
    ] {
        let mut bad = delta.clone();
        bad["exited"][0][field] = value;
        assert!(check(bad).is_err());
    }
    let ok = check(delta).unwrap();
    assert!(ok.apply(&mut session).unwrap().is_none());
    assert_eq!(
        session.state.background.actors["红豆"].offscreen_since,
        session.context.current_time
    );
    let bg = session.background_task().unwrap();
    let value: serde_json::Value = serde_json::from_str(&bg.request.input.text()).unwrap();
    assert_eq!(value["background"]["actors"]["红豆"]["location"], "走廊");
    assert!(value["background"]["actors"].get("香草").is_none());
    let task = session.turn_assessment_task().unwrap().unwrap();
    let v: serde_json::Value = serde_json::from_str(&task.request.input.text()).unwrap();
    assert_eq!(v["foreground"], json!(session.state.background.foreground));
    assert!(v["dormant_wishes"].as_array().unwrap().is_empty());
    assert!(!v.to_string().contains("走出房门"));
}

#[test]
fn only_background_receives_a_sampled_established_motive() {
    use crate::components::planning::{
        Settlement,
        drama::events::{Citation, Hook, HookStatus},
    };
    use serde_json::json;
    let cfg = ordinary_config();
    for (motive_probability, input, expected) in [
        (0.0, "继续", false),
        (1.0, "[嘉祥心想，今晚不看星星了。]", true),
        (1.0, "嘉祥：今晚我不去看星星了。", true),
        (1.0, "[直到晚饭结束，客厅里都没有人来。]", true),
    ] {
        let mut session = planner(&cfg, "old-motive");
        session.input = input.into();
        session.policy.motive_probability = motive_probability;
        session.state.observed_through_turn_id = Some("turn-2".into());
        session
            .state
            .drama
            .as_mut()
            .unwrap()
            .creative
            .hooks
            .push(Hook {
                id: "star".into(),
                detail: "今晚有空再看星星".into(),
                status: HookStatus::Established,
                created_at: session.context.current_time.clone(),
                created_turn: 2,
                evidence: vec![Citation { turn: 1 }],
                earliest_time: None,
                ready_since: None,
                payoff_miss_count: 0,
                payoff_backoff_until_turn: None,
            });
        let req = session
            .recognition_tasks()
            .unwrap()
            .into_iter()
            .find(|r| r.task == PlanningTask::Events)
            .unwrap();
        let mut raw = json!({"reviews":[],"facts":{"candidates":[],"amendments":[],"hooks":[],"running_gag":null,"new_gag":null,"environment_review":null,"wish_performed":null}});
        for t in [1, 2, 4] {
            raw["facts"]["candidates"] =
                json!([{"detail":"wrong","evidence":{"turn":t},"earliest_time":null}]);
            let check = Settlement::new(
                &session,
                req.task,
                req.request.check_output(raw.clone()).unwrap(),
            )
            .check(&session);
            assert!(check.is_err());
        }
        raw["facts"]["candidates"] =
            json!([{"detail":"new","evidence":{"turn":3},"earliest_time":null}]);
        Settlement::new(&session, req.task, req.request.check_output(raw).unwrap())
            .check(&session)
            .unwrap()
            .apply(&mut session)
            .unwrap();
        let bg = session.background_task().unwrap();
        let text = bg.request.input.text();
        // Both the committed motive and the current input reach the world update.
        // The input alone cannot settle what an offscreen actor knows.
        let payload: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(payload["current_input"], input);
        assert_eq!(payload.get("motive").is_some(), expected);
        let draw = serde_json::to_value(&session.motive_draw).unwrap();
        assert!(draw["roll"].is_number());
        if expected {
            assert_eq!(payload["motive"]["detail"], "今晚有空再看星星");
            assert_eq!(draw["outcome"], "selected");
            assert_eq!(draw["hook_id"], "star");
            assert_eq!(draw["candidate_count"], 1);
            assert_eq!(draw["pick_roll"], 0);
        } else {
            assert_eq!(draw["outcome"], "probability_miss");
        }
        assert!(!text.contains("motive_draw") && !text.contains("pick_roll"));
        assert!(!text.contains("new") && !text.contains("payoff_miss_count"));
        assert!(
            session
                .state
                .drama
                .as_ref()
                .unwrap()
                .creative
                .hooks
                .iter()
                .all(|h| h.status == HookStatus::Established && h.payoff_miss_count == 0)
        );
    }
}

#[test]
fn gag_discovery_uses_latest_prose_and_the_corrected_scene_before_gates() {
    use crate::components::planning::{
        Settlement,
        background::OffscreenActorState,
        drama::events::{RunningGagOrigin, RunningGagStatus},
    };
    use serde_json::json;
    let cfg = comedy_config();
    let mut session = planner(&cfg, "new-comedy");
    session.state.through_time = Some(session.context.current_time.clone());
    session.state.observed_through_turn_id = Some("turn-2".into());
    session.state.background.foreground.retain(|a| a != "香草");
    session.state.background.actors.insert(
        "香草".into(),
        OffscreenActorState::new("厨房", "洗杯子", "2026-10-20T11:55:00Z"),
    );
    let req = session
        .recognition_tasks()
        .unwrap()
        .into_iter()
        .find(|r| r.task == PlanningTask::Events)
        .unwrap();
    let input: serde_json::Value = serde_json::from_str(&req.request.input.text()).unwrap();
    assert_eq!(input["drama"]["state"]["creative"]["gag_discovery_turn"], 3);
    assert!(!req.request.input.text().contains("未提交"));
    let foreground = session.foreground_task().unwrap().unwrap();
    let delta = json!({"entered":[{"actor":"香草","turn":3,"basis":"推门进来"}],
        "exited":[{"actor":"红豆","turn":3,"basis":"走出房门","location":"走廊","action":"离开"}]});
    Settlement::new(
        &session,
        foreground.task,
        foreground.request.check_output(delta).unwrap(),
    )
    .check(&session)
    .unwrap()
    .apply(&mut session)
    .unwrap();
    let raw = json!({"reviews":[],"facts":{"candidates":[],"amendments":[],"hooks":[],"running_gag":null,
        "new_gag":{"actors":["香草"],"premise":"蛋糕能做多大","beat_summary":"香草要一只与图鉴等大的蛋糕","evidence":{"turn":3}},
        "environment_review":null,"wish_performed":null}});
    let check = |raw| {
        Settlement::new(&session, req.task, req.request.check_output(raw).unwrap()).check(&session)
    };
    for (key, value) in [
        ("actors", json!([])),
        ("actors", json!(["香草", "香草"])),
        ("actors", json!(["嘉祥"])),
        ("actors", json!(["红豆"])),
        ("actors", json!(["陌生人"])),
        ("premise", json!(" ")),
        ("beat_summary", json!(" ")),
        ("evidence", json!({"turn":2})),
        ("evidence", json!({"turn":4})),
    ] {
        let mut invalid = raw.clone();
        invalid["facts"]["new_gag"][key] = value;
        assert!(check(invalid).is_err(), "{key}");
    }
    let ok = check(raw).unwrap();
    assert!(session.turn_assessment_task().unwrap().is_some());
    ok.apply(&mut session).unwrap();
    assert!(session.turn_assessment_task().unwrap().is_none());
    let gag = session
        .state
        .drama
        .as_ref()
        .unwrap()
        .creative
        .running_gag
        .as_ref()
        .unwrap();
    assert_eq!(gag.status, RunningGagStatus::Active);
    assert_eq!(gag.origin, RunningGagOrigin::Narrative);
    assert_eq!(gag.current_beat, 1);
    assert_eq!(gag.source_turn, 3);
    assert_eq!(gag.actors, ["香草"]);
    assert_eq!(gag.prior_beats, ["香草要一只与图鉴等大的蛋糕"]);
}
