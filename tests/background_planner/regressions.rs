use super::support::context_with_turns as context;
use nekos::components::planning::background::BackgroundUpdate;
use nekos::components::planning::config::{CheckedPlanningConfig, file::PlanningConfigFile};
use nekos::components::planning::drama::events::*;
use nekos::components::planning::drama::realization::*;
use nekos::components::planning::drama::*;
use nekos::components::planning::state::PlanningState;
use nekos::components::planning::{
    Background, Recognition, RecognitionResult, WorldPlanningSession,
};
use std::path::Path;

const NOW: &str = "2026-01-01T00:00:00Z";
fn settings() -> CheckedPlanningConfig {
    let (mut planning, drama) = PlanningConfigFile::load(Path::new("planning.toml"))
        .unwrap()
        .resolve(Path::new("."))
        .unwrap()
        .unwrap()
        .into_unchecked();
    planning.relationships.enabled = false;
    CheckedPlanningConfig::new(planning, drama).unwrap()
}
fn background(actors: &[String]) -> Background {
    Background::new(BackgroundUpdate {
        target_time: NOW.into(),
        foreground: actors.to_vec(),
        updates: vec![],
        visible: vec![],
        offscreen_exits: vec![],
    })
}

#[test]
fn future_rejection_clears_opening_while_keeping_direction_and_hooks_updatable() {
    use nekos::components::planning::proposals::*;
    let settings = settings();
    let actors = &settings.planner().characters;
    let facet = settings.drama().unwrap().facets()[0].clone();
    let actor = facet.characters[0].clone();
    let direction = Direction {
        core: DirectionCore {
            id: "direction".into(),
            selections: vec![Selection {
                actor: actor.clone(),
                facet: facet.into(),
                realization: Realization {
                    scale: Scale::MultiBeat,
                    relationship: Relationship::Solo,
                },
                characterization: None,
                stays_in: None,
            }],
            created_turn: 1,
            created_at: NOW.into(),
            status: Status::Pending,
            evidence: vec![],
            reason: String::new(),
        },
        opening: Some(nekos::components::planning::drama::events::ComedyOpening {
            mode: nekos::components::planning::drama::events::ComedyBeatMode::Closing,
            buildup: "start".into(),
            punch: "line".into(),
            aftershock: Some("after".into()),
            new_details: vec![],
            actors: vec![actor.clone()],
            selection_actors: vec![actor.clone()],
            unresolved: "next".into(),
            gag_premise: None,
        }),
    };
    let mut drama = DramaState::default();
    drama.directions = vec![direction];
    drama.creative.hooks.push(Hook {
        id: "hook-1".into(),
        proposal: HookCandidate {
            detail: "ongoing detail".into(),
            existing_evidence: Some(Citation { turn: 1 }),
            earliest_time: None,
        },
        status: HookStatus::Established,
        evidence: vec![Citation { turn: 1 }],
        ready_since: None,
        payoff_miss_count: 0,
        payoff_backoff_until_turn: None,
        created_turn: 1,
        created_at: NOW.into(),
    });
    let catalog = ProposalCatalog::new(catalog(&drama, 2));
    let rejected = Rejections::new(vec![ProposalRejection {
        proposal_ref: catalog[0].reference.clone(),
        scope: RejectionScope::FuturePlan {
            impact: "do not continue this direction".into(),
        },
        faulty_premise: "premise".into(),
        basis: "reason".into(),
    }])
    .check(&catalog, true)
    .unwrap();
    let mut records = vec![];
    rejected.merge_into(&mut records, "audit", 2);
    drama.reject_proposals(&records, &[3, 6, 12]);
    assert_eq!(drama.creative.hooks.len(), 1);
    assert_eq!(drama.directions.len(), 1);
    assert!(drama.directions[0].opening.is_none());
    let selection = &drama.directions[0].core.selections[0];
    let reviews = vec![Review {
        direction_id: "direction".into(),
        status: ReviewStatus::Pending,
        evidence: vec![Evidence {
            actor: selection.actor.clone(),
            facet_id: selection.facet.id.clone(),
            realized: false,
            turn: None,
        }],
    }];
    let stored = serde_json::to_string(&PlanningState {
        drama: Some(drama),
        ..Default::default()
    })
    .unwrap();
    let planner = WorldPlanningSession::new(
        PlanningState::decode(&stored).unwrap(),
        &settings,
        context(2),
        String::new(),
        "seed".into(),
    )
    .unwrap();
    let bg = planner.check_background(background(actors)).unwrap();
    let value = nekos::components::planning::EventsResult {
        reviews,
        facts: FactReview {
            hooks: vec![HookReview {
                id: "hook-1".into(),
                status: HookStatus::Ready,
                evidence: vec![Citation { turn: 2 }],
            }],
            ..Default::default()
        },
    };
    let result = planner.check_recognition(Recognition::new(RecognitionResult::Events(value)), &bg);
    assert!(
        result.is_ok(),
        "existing hook should remain updatable: {}",
        result.err().unwrap()
    );
}

#[test]
fn capacity_limits_new_batch() {
    let (planning, drama) = settings().into_unchecked();
    let mut drama = drama.unwrap().into_unchecked();
    drama.characterizations_mut().enabled = false;
    drama.characterizations_mut().candidates.clear();
    drama.intervention_mut().activity_coupling.enabled = false;
    *drama.turn_pressure_mut() = 12.0;
    *drama.probability_divisor_mut() = 1.0;
    *drama.cast_size_weights_mut() = nekos::components::planning::CastSizeWeights {
        single: 0,
        pair: 0,
        trio: 1,
    };
    let actors = planning.characters.clone();
    *drama.facets_mut() = vec![Facet {
        id: "simple".into(),
        characters: actors.clone(),
        description: "simple".into(),
        boundary: None,
        impact: Impact::SingleOrMultiBeat,
        comedy_eligible: true,
        wish_eligible: true,
        profiles: vec![Profile {
            scale: Scale::SingleBeat,
            scale_weight: 1,
            relation_weight: 1,
            required: false,
            relation: Relation::Participation,
            target: Target::Player,
        }],
    }];
    for (capacity, existing) in [(1, false), (2, true)] {
        let mut config = drama.clone();
        config.intervention_mut().max_direction_actors = capacity;
        let mut initial = PlanningState::default();
        if existing {
            initial.drama.as_mut().unwrap().directions.push(Direction {
                core: DirectionCore {
                    id: "existing".into(),
                    created_turn: 1,
                    created_at: NOW.into(),
                    status: Status::Pending,
                    evidence: vec![],
                    reason: "existing emphasis".into(),
                    selections: vec![Selection {
                        actor: actors[0].clone(),
                        facet: (&config.facets()[0]).into(),
                        realization: Realization {
                            scale: Scale::MultiBeat,
                            relationship: Relationship::Solo,
                        },
                        characterization: None,
                        stays_in: None,
                    }],
                },

                opening: None,
            });
        }
        let settings =
            CheckedPlanningConfig::new(planning.clone(), Some(config.check(&actors).unwrap()))
                .unwrap();
        let mut planner = WorldPlanningSession::new(
            nekos::components::planning::state::StoredPlanningState::new(initial)
                .check()
                .unwrap(),
            &settings,
            context(usize::from(existing)),
            String::new(),
            "seed".into(),
        )
        .unwrap();
        let bg = planner.check_background(background(&actors)).unwrap();
        let raw = [
            RecognitionResult::Persona(nekos::components::planning::PersonaResult {
                eligibility: actors
                    .iter()
                    .map(|actor| Eligibility {
                        actor: actor.clone(),
                        available: !existing || *actor != actors[0],
                        present: true,
                        exclusions: vec![],
                        active_facets: vec![],
                    })
                    .collect(),
                appearances: if existing {
                    vec![AppearanceBatch {
                        turn: 1,
                        facets: vec![],
                    }]
                } else {
                    vec![]
                },
            }),
            RecognitionResult::Interaction(nekos::components::planning::InteractionResult {
                activity_turns: if existing {
                    vec![nekos::components::planning::drama::activity::Turn {
                        turn: 1,
                        scenes: vec![],
                        activities: vec![],
                    }]
                } else {
                    vec![]
                },
                pending_requests: vec![],
            }),
            RecognitionResult::Events(nekos::components::planning::EventsResult {
                reviews: if existing {
                    vec![Review {
                        direction_id: "existing".into(),
                        status: nekos::components::planning::drama::ReviewStatus::Pending,
                        evidence: vec![],
                    }]
                } else {
                    vec![]
                },
                facts: FactReview::default(),
            }),
            RecognitionResult::InputConstraints(
                nekos::components::planning::InputConstraintsResult {
                    required_actors: vec![],
                    events_block_new_reason: None,
                    relationships_block_new_reason: None,
                    rejected_hook_ids: vec![],
                },
            ),
        ];
        let values = raw
            .into_iter()
            .map(|v| planner.check_recognition(Recognition::new(v), &bg).unwrap())
            .collect();
        planner
            .prepare_recognitions(bg, values)
            .unwrap()
            .apply(&mut planner)
            .unwrap();
        let count: usize = planner
            .state()
            .drama
            .as_ref()
            .unwrap()
            .directions
            .iter()
            .map(|d| d.core.selections.len())
            .sum();
        assert_eq!(count, capacity, "batch should use only the remaining slot");
    }
}
