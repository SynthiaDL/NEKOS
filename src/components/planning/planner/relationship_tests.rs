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
            prerequisite: "对方展示感兴趣的东西".into(),
            weight: 1,
        })
        .collect(),
        writer_contract: "fixture relationship writer contract".into(),
    };
    let compact = crate::components::context::HistoryPolicy::compact(65000, 8).unwrap();
    let config = PlanningConfig::from_data(crate::components::planning::config::PlanningConfigData {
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
            persona: compact,
            relationships: compact,
            characterizations: compact,
            interaction: compact,
            events: compact,
            turn_tone: compact,
            environment_gate: compact,
            wish_gate: compact,
            input_constraints: compact,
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
    )
    .unwrap()
}

fn checked_constraints(
    planner: &WorldPlanningSession,
    bg: &Background<BackgroundChecked>,
) -> Recognition<crate::components::planning::RecognitionChecked> {
    planner
        .check_recognition(
            Recognition::new(RecognitionResult::InputConstraints(
                crate::components::planning::InputConstraintsResult {
                    required_actors: vec![],
                    rejected_hook_ids: vec![],
                    events_block_new_reason: None,
                    relationships_block_new_reason: None,
                },
            )),
            bg,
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
fn prohibition_field_is_required_on_schema_and_direct_decode_boundaries() {
    let config = config();
    let planner = planner(&config, "required-prohibition");
    let task = planner.input_constraints_task().unwrap().unwrap();
    let missing = serde_json::json!({"required_actors":[],"rejected_hook_ids":[]});
    assert!(task.request.check_output(missing.clone()).is_err());
    assert!(RecognitionResult::decode(PlanningTask::InputConstraints, missing.clone()).is_err());
    let mut explicit = missing;
    explicit["events_block_new_reason"] = serde_json::Value::Null;
    explicit["relationships_block_new_reason"] = serde_json::Value::Null;
    assert!(task.request.check_output(explicit.clone()).is_ok());
    assert!(RecognitionResult::decode(PlanningTask::InputConstraints, explicit).is_ok());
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
    let constraints = checked_constraints(&second, &second_bg);
    assert!(
        second
            .prepare_recognitions(second_bg, vec![checked, constraints])
            .is_err()
    );
    assert_eq!(second.state, second_original);
    let checked = first
        .check_recognition(
            Recognition::new(RecognitionResult::Relationships(result(&config))),
            &first_background,
        )
        .unwrap();
    let error = first
        .prepare_recognitions(first_background, vec![checked])
        .err()
        .expect("relationships-only planning requires an explicit constraints result");
    assert!(
        error
            .to_string()
            .contains("missing input constraints result")
    );
    let first_background = background(&first);
    let checked = first
        .check_recognition(
            Recognition::new(RecognitionResult::Relationships(result(&config))),
            &first_background,
        )
        .unwrap();
    let constraints = checked_constraints(&first, &first_background);
    first
        .prepare_recognitions(first_background, vec![checked, constraints])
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
            update.offscreen_exits.push(
                crate::components::planning::background::OffscreenExit {
                    actor: group.actor.clone(),
                    reason:
                        crate::components::planning::background::OffscreenExitReason::LeftInPriorTurn,
                    basis: "回房休息，已不在当前现场".into(),
                },
            );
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
        let constraints = checked_constraints(&planner, &background);
        planner
            .prepare_recognitions(background, vec![checked, constraints])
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
        crate::components::planning::config::file::PlanningConfigFile::parse(include_str!(
            concat!(env!("CARGO_MANIFEST_DIR"), "/planning.toml")
        ))
        .unwrap()
        .resolve(std::path::Path::new(env!("CARGO_MANIFEST_DIR")))
        .unwrap()
        .unwrap()
        .writer_contracts()
        .drama
        .expect("tracked planning.toml declares drama writer contracts"),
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
        RecognitionResult::InputConstraints(crate::components::planning::InputConstraintsResult {
            required_actors: vec![],
            events_block_new_reason: None,
            relationships_block_new_reason: None,
            rejected_hook_ids: vec![],
        }),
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
    assert!(
        crate::components::planning::creative::CreativePlanning::new(
            &planner,
            "root",
            "attempt-1",
            "request-1",
        )
        .is_err()
    );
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
    let constraints = checked_constraints(planner, &background);
    planner
        .prepare_recognitions(background, vec![checked, constraints])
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
        ComedyEscalationConfig, ComedyStepConfig, CreativePlanningConfig, CreativeTaskConfig,
        EnvironmentConfig, FacetComedyConfig, PayoffConfig, ReactiveComedyConfig,
    };
    let history = HistoryPolicy::compact(65000, 8).unwrap();
    let step = ComedyStepConfig {
        history,
        timeout_seconds: 180,
        instructions: "fixture step instructions".into(),
    };
    let task = CreativeTaskConfig {
        candidate_count: 5,
        history,
        timeout_seconds: 180,
        instructions: "fixture creative instructions".into(),
    };
    CreativePlanningConfig {
        comedy_review_enabled: false,
        facet_comedy: FacetComedyConfig {
            enabled: false,
            probability: 0.25,
        },
        comedy: task,
        setups: crate::components::planning::drama::events::SetupsConfig {
            candidate_count: 5,
            max_active_hooks: 30,
            max_scheduled_hooks: 40,
            history,
            timeout_seconds: 180,
            instructions: "fixture setups instructions".into(),
        },
        payoff: PayoffConfig {
            candidate_count: 5,
            history,
            timeout_seconds: 180,
            backoff_schedule_turns: vec![3, 6, 12],
            player_reject_backoff_turns: vec![6, 12],
            ordinary_priority_pressure: 6.0,
            instructions: "fixture creative instructions".into(),
        },
        comedy_review: step.clone(),
        comedy_revision: step,
        reactive_comedy: ReactiveComedyConfig {
            enabled: false,
            probability: 1.0,
            candidate_count: 3,
            history,
            timeout_seconds: 180,
            instructions: "reactive fixture".into(),
        },
        comedy_escalation: ComedyEscalationConfig {
            enabled: false,
            soft_beats: 3,
            hard_max_beats: 5,
            history,
            timeout_seconds: 180,
            instructions: "escalation fixture".into(),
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
            candidate_count: 4,
            history,
            timeout_seconds: 180,
            instructions: "environment fixture".into(),
            writer_contract: String::new(),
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
