#[path = "support/planning.rs"]
mod planning_test_support;
use nekos::components::planning::WorldPlanningSession;
use nekos::components::planning::characterization::Chosen;
use nekos::components::planning::drama::Direction;
use nekos::components::planning::drama::DirectionCore;
use nekos::components::planning::drama::DramaState;
use nekos::components::planning::drama::Selection;
use nekos::components::planning::drama::Status;
use nekos::components::planning::drama::realization::Realization;
use nekos::components::planning::drama::realization::Scale;
use nekos::components::planning::state::PlanningState;
use planning_test_support::{drama_config as config, fixture};
use serde_json::{Value, json};

fn selection(actor: &str, facet: &str, partner: Option<&str>, scale: Scale) -> Selection {
    Selection {
        stays_in: None,
        actor: actor.into(),
        facet: config()
            .facets()
            .iter()
            .find(|f| f.id == facet)
            .unwrap()
            .into(),
        realization: Realization {
            scale,
            relationship: partner.map_or(
                nekos::components::planning::drama::realization::Relationship::Solo,
                |name| nekos::components::planning::drama::realization::Relationship::Required {
                    relation:
                        nekos::components::planning::drama::realization::Relation::Interaction,
                    counterpart: nekos::components::planning::drama::realization::Counterpart::Npc(
                        name.into(),
                    ),
                },
            ),
        },
        characterization: None,
    }
}
fn settings(enabled: bool) -> &'static nekos::components::planning::config::CheckedPlanningConfig {
    static ENABLED: std::sync::OnceLock<
        nekos::components::planning::config::CheckedPlanningConfig,
    > = std::sync::OnceLock::new();
    static DISABLED: std::sync::OnceLock<
        nekos::components::planning::config::CheckedPlanningConfig,
    > = std::sync::OnceLock::new();
    let owner = if enabled { &ENABLED } else { &DISABLED };
    owner.get_or_init(|| {
        let (planning, drama) = fixture::checked().into_unchecked();
        let mut drama = drama.unwrap().into_unchecked();
        drama.characterizations_mut().enabled = enabled;
        nekos::components::planning::config::CheckedPlanningConfig::new(
            planning.clone(),
            Some(drama.check(&planning.characters).unwrap()),
        )
        .unwrap()
    })
}
fn planner(enabled: bool) -> WorldPlanningSession<'static> {
    planner_with_turns(enabled, 0)
}
fn planner_with_turns(enabled: bool, turns: u64) -> WorldPlanningSession<'static> {
    let mut state = PlanningState::default();
    state.background.foreground = vec!["红豆".into(), "椰子".into()];
    let mut drama = DramaState::default();
    drama.appearances_through_turn = usize::try_from(turns).unwrap();
    state.drama = Some(drama);
    WorldPlanningSession::new(
        nekos::components::planning::state::StoredPlanningState::new(state)
            .check()
            .unwrap(),
        settings(enabled),
        crate::planning_test_support::story_context(crate::planning_test_support::StoryFixture {
            session_id: "test",
            player: "嘉祥",
            current_time: "2026-01-01T00:00:00Z",
            scene_context: "两人在客厅，桌上有点心。",
            turns,
            set_last_turn_id: false,
            request_prefix: "request",
            user_input: "旁观",
            narrative: |n| format!("第{n}轮：红豆和椰子闲聊。"),
        }),
        "椰子突然夸红豆".into(),
        "seed".into(),
        "fixture-writer",
    )
    .unwrap()
}
#[test]
fn actor_local_pool_matches_exact_partner_and_preserves_facet_and_other_streams() {
    let cfg = config();
    let cs = cfg.characterizations();
    assert!(!cs.candidates.is_empty());
    let offered = cs.offered(&["红豆".into(), "椰子".into()], "嘉祥");
    assert!(!offered.is_empty() && offered.len() < cs.candidates.len());
    let verdicts: Vec<_> = offered.iter().map(|c| c.id.clone()).collect();
    let mut ss = vec![selection(
        "红豆",
        "azuki_1",
        Some("椰子"),
        Scale::SingleBeat,
    )];
    let before = ss[0].clone();
    let full_facet = cfg
        .facets()
        .iter()
        .find(|f| f.id == "azuki_1")
        .unwrap()
        .clone();
    let eligible: Vec<_> = ["红豆", "椰子"]
        .into_iter()
        .map(|a| nekos::components::planning::drama::Eligibility {
            actor: a.into(),
            available: true,
            exclusions: vec![],
            active_facets: vec![],
            present: false,
        })
        .collect();
    let policy = fixture::checked()
        .drama()
        .unwrap()
        .counterpart_selection()
        .clone();
    let stream = nekos::components::planning::drama::realization::sample(
        &policy,
        &full_facet,
        &before.actor,
        &eligible
            .iter()
            .map(nekos::components::planning::drama::Candidate::from_projection)
            .collect::<Vec<_>>(),
        "嘉祥",
        "same",
    );
    // A fixed realization is already selected; characterization does not redraw it.
    cs.assign(&mut ss, &verdicts, "same");
    assert!(ss[0].characterization.is_some());
    assert_eq!(ss[0].facet, before.facet);
    assert_eq!(ss[0].realization, before.realization);
    assert_eq!(
        nekos::components::planning::drama::realization::sample(
            &policy,
            &full_facet,
            &before.actor,
            &eligible
                .iter()
                .map(nekos::components::planning::drama::Candidate::from_projection)
                .collect::<Vec<_>>(),
            "嘉祥",
            "same"
        ),
        stream
    );
    let one = ss[0].characterization.clone();
    cs.assign(&mut ss, &verdicts, "same");
    assert_eq!(ss[0].characterization, one);
    ss[0].realization.relationship =
        nekos::components::planning::drama::realization::Relationship::Required {
            relation: nekos::components::planning::drama::realization::Relation::Interaction,
            counterpart: nekos::components::planning::drama::realization::Counterpart::Npc(
                "枫".into(),
            ),
        };
    cs.assign(&mut ss, &verdicts, "same");
    assert!(ss[0].characterization.is_none());
    ss[0].realization.relationship =
        nekos::components::planning::drama::realization::Relationship::Solo;
    cs.assign(&mut ss, &verdicts, "same");
    assert!(ss[0].characterization.is_none());
}
#[test]
fn applicable_subset_and_zero_weights() {
    let mut cs = config().characterizations().clone();
    let fg = vec!["红豆".into(), "椰子".into()];
    let offered = cs.offered(&fg, "嘉祥");
    let vs: Vec<String> = vec![];
    let check_offered = |ids: Vec<String>| {
        nekos::components::planning::DrawVerdicts::new(
            nekos::components::planning::CharacterizationsResult {
                characterizations: ids,
            },
        )
        .check_offered(&offered)
    };
    assert!(check_offered(vs.clone()).is_ok());
    let subset = vec![offered[0].id.clone()];
    assert_eq!(
        check_offered(subset.clone()).unwrap().characterizations(),
        subset.as_slice()
    );
    assert!(check_offered(vec!["unknown".into()]).is_err());
    assert!(check_offered(vec![subset[0].clone(), subset[0].clone()]).is_err());
    let mut ss = vec![selection(
        "红豆",
        "azuki_1",
        Some("椰子"),
        Scale::SingleBeat,
    )];
    cs.assign(&mut ss, &vs, "seed");
    assert!(ss[0].characterization.is_none());
    for c in &mut cs.candidates {
        c.weight = 0;
    }
    assert!(cs.offered(&fg, "嘉祥").is_empty());
}

#[test]
fn disabled_characterization_suppresses_otherwise_eligible_candidates() {
    let mut cs = config().characterizations().clone();
    let foreground = vec!["红豆".into(), "椰子".into()];
    let verdicts: Vec<_> = cs
        .offered(&foreground, "嘉祥")
        .iter()
        .map(|c| c.id.clone())
        .collect();
    assert!(!verdicts.is_empty());
    let initial = vec![selection(
        "红豆",
        "azuki_1",
        Some("椰子"),
        Scale::SingleBeat,
    )];
    let mut enabled = initial.clone();
    assert!(!cs.assign(&mut enabled, &verdicts, "seed").is_empty());
    assert!(enabled[0].characterization.is_some());

    cs.enabled = false;
    assert!(cs.offered(&foreground, "嘉祥").is_empty());
    let mut disabled = initial;
    assert!(cs.assign(&mut disabled, &verdicts, "seed").is_empty());
    assert!(disabled[0].characterization.is_none());
}
#[test]
fn characterization_task_is_separate_from_recognition_and_has_its_own_contract() {
    let p = planner(true);
    for task in p.recognition_tasks().unwrap() {
        let input: Value = serde_json::from_str(&task.request.input.text()).unwrap();
        assert!(input["drama"].get("characterization_candidates").is_none());
        assert!(
            task.request.schema["properties"]
                .get("characterizations")
                .is_none()
        );
    }
    let task = p.characterization_task().unwrap().unwrap();
    let input: Value = serde_json::from_str(&task.request.input.text()).unwrap();
    assert!(input.get("current_input").is_none());
    let candidates = input["drama"]["characterization_candidates"]
        .as_array()
        .unwrap();
    assert!(!candidates.is_empty());
    assert!(
        candidates
            .iter()
            .all(|c| c.get("weight").is_none() && c.get("sources").is_none())
    );
    assert!(
        task.request
            .check_output(json!({"characterizations":[]}))
            .is_ok()
    );
    assert!(task.request.check_output(json!({})).is_err());
    assert!(
        nekos::components::planning::RecognitionResult::decode(
            nekos::components::planning::PlanningTask::Characterizations,
            json!({"characterizations":[]})
        )
        .is_err()
    );
    assert!(planner(false).characterization_task().unwrap().is_none());
}
#[test]
fn old_selection_and_mixed_direction_lifetime() {
    let mut single = selection("红豆", "azuki_1", Some("椰子"), Scale::SingleBeat);
    let raw = serde_json::to_value(&single).unwrap();
    assert!(raw.get("characterization").is_none());
    assert!(
        serde_json::from_value::<Selection>(raw)
            .unwrap()
            .characterization
            .is_none()
    );
    single.characterization = Some(Chosen {
        id: "red".into(),
        characterization: "想逗妹妹".into(),
    });
    let mut multi = selection("枫", "maple_4", Some("桂"), Scale::MultiBeat);
    multi.characterization = Some(Chosen {
        id: "maple".into(),
        characterization: "想相伴".into(),
    });
    let mut state = DramaState::default();
    state.directions.push(Direction {
        core: DirectionCore {
            id: "mixed".into(),
            selections: vec![single, multi],
            created_turn: 1,
            created_at: "2026-01-01T00:00:00Z".into(),
            status: Status::Pending,
            evidence: vec![],
            reason: String::new(),
        },

        opening: None,
    });
    let encoded = serde_json::to_string(&state).unwrap();
    let mut state: DramaState = serde_json::from_str(&encoded).unwrap();
    state.expire_single_beat(2);
    let ss = &state.directions[0].core.selections;
    assert!(ss[0].characterization.is_none());
    assert!(ss[1].characterization.is_some());
    let drama = config();
    let brief = serde_json::to_value(state.writer_projection(2, drama.writer_contracts()))
        .unwrap()
        .to_string();
    assert!(brief.contains("想相伴"));
    assert!(!brief.contains("想逗妹妹"));
    assert!(!brief.contains("prerequisite"));
    assert!(!brief.contains("weight"));
}
#[test]
fn configured_catalog_skips_validation_when_disabled_and_rejects_unknown_facet_or_duplicate_id_when_enabled()
 {
    let chars = fixture::checked().characters.clone();
    let mut c = config();
    assert!(c.clone().check(&chars).is_ok());
    c.characterizations_mut().enabled = false;
    c.characterizations_mut().candidates[0].facet_id = "missing".into();
    assert!(!c.clone().check(&chars).unwrap().characterizations().enabled);
    c.characterizations_mut().enabled = true;
    assert!(c.clone().check(&chars).is_err());
    let mut c = config();
    let duplicate = c.characterizations().candidates[0].clone();
    c.characterizations_mut().candidates.push(duplicate);
    assert!(c.clone().check(&chars).is_err());
}
#[test]
fn ordinary_allocations_wait_for_post_draw_characterizations() {
    let mut cfg = config();
    cfg.intervention_mut().counterpart_selection =
        nekos::components::planning::drama::CounterpartSelectionConfig::Uniform {};
    cfg.event_designer_mut().wish.partner_selection =
        nekos::components::planning::drama::WishPartnerSelectionConfig::Uniform {
            include_player: true,
            allow_solo: true,
        };
    cfg.intervention_mut().activity_coupling.enabled = false;
    cfg.facets_mut().retain(|f| f.id == "azuki_1");
    for f in cfg.facets_mut() {
        f.profiles.retain(|p| {
            p.scale == Scale::SingleBeat
                && p.required
                && p.relation
                    == nekos::components::planning::drama::realization::Relation::Interaction
        });
        // This fixture exercises sister-specific characterization attachment.
        for p in &mut f.profiles {
            p.target =
                nekos::components::planning::drama::realization::Target::Specific("椰子".into());
        }
    }
    cfg.characterizations_mut()
        .candidates
        .retain(|c| c.actor == "红豆" && c.facet_id == "azuki_1");
    *cfg.probability_divisor_mut() = 0.00001;
    *cfg.cast_size_weights_mut() = nekos::components::planning::CastSizeWeights {
        single: 1,
        pair: 0,
        trio: 0,
    };
    let chars = vec!["红豆".into(), "椰子".into()];
    let assessment: nekos::components::planning::drama::InterventionAssessment =
        serde_json::from_value(json!({
            "reviews": [],
            "eligibility": chars.iter().map(|a| json!({
                "actor": a, "available": true, "exclusions": [], "active_facets": []
            })).collect::<Vec<_>>(),
            "facts": {"amendments": [], "candidates": [], "hooks": []},
            "activity_turns": [],
            "pending_requests": []
        }))
        .unwrap();
    let mut ordinary = DramaState::default();
    {
        crate::planning_test_support::advance(
            &ordinary,
            &assessment,
            crate::planning_test_support::Boundary {
                config: &(cfg).clone().check(&chars).unwrap(),
                player: "嘉祥",
                seed_material: "ordinary",
                turn: 1,
                at: "2026-01-01T00:00:00Z",
                minutes: 0.0,
            },
        )
        .map(|next| ordinary = next)
    }
    .unwrap();
    let d = &ordinary.directions[0];
    assert_eq!(d.core.selections.len(), 1);
    assert_eq!(d.core.selections[0].actor, "红豆");
    assert!(d.core.selections[0].characterization.is_none());
    assert_eq!(
        d.core.selections[0]
            .realization
            .counterpart()
            .map(String::as_str),
        Some("椰子")
    );
    let baseline = ordinary.clone();
    let mut off = cfg.clone();
    off.characterizations_mut().enabled = false;
    let mut ordinary_off = DramaState::default();
    {
        crate::planning_test_support::advance(
            &ordinary_off,
            &assessment,
            crate::planning_test_support::Boundary {
                config: &(off).clone().check(&chars).unwrap(),
                player: "嘉祥",
                seed_material: "ordinary",
                turn: 1,
                at: "2026-01-01T00:00:00Z",
                minutes: 0.0,
            },
        )
        .map(|next| ordinary_off = next)
    }
    .unwrap();
    assert_eq!(baseline.directions, ordinary_off.directions);
}
#[test]
fn characterization_task_uses_recent_history_and_current_directions_instead_of_full_history() {
    let mut p = planner_with_turns(true, 30);
    let mut world = p.state().clone();
    world.drama.as_mut().unwrap().directions.push(Direction {
        core: DirectionCore {
            id: "continuing".into(),
            selections: vec![selection("红豆", "azuki_1", Some("椰子"), Scale::MultiBeat)],
            created_turn: 1,
            created_at: "2026-01-01T00:00:00Z".into(),
            status: Status::Pending,
            evidence: vec![],
            reason: String::new(),
        },

        opening: None,
    });
    p = WorldPlanningSession::new(
        nekos::components::planning::state::StoredPlanningState::new(world)
            .check()
            .unwrap(),
        settings(true),
        p.context().clone(),
        String::new(),
        "seed".into(),
        "fixture-writer",
    )
    .unwrap();
    let request = p.characterization_task().unwrap().unwrap();
    {
        let input: Value = serde_json::from_str(&request.request.input.text()).unwrap();
        assert_eq!(
            input["drama"].get("characterization_context").is_some(),
            request.task == nekos::components::planning::PlanningTask::Characterizations
        );
        if request.task == nekos::components::planning::PlanningTask::Characterizations {
            assert!(input.get("committed_turns").is_none());
            assert_eq!(request.committed_turns, (23..=30).collect::<Vec<_>>());
            let turns: Vec<_> = input["drama"]["metric_window"]
                .as_array()
                .unwrap()
                .iter()
                .map(|t| t.as_u64().unwrap())
                .collect();
            assert_eq!(turns, (23..=30).collect::<Vec<_>>());
            assert_eq!(
                input["drama"]["characterization_context"]["directions"][0]["id"],
                "continuing"
            );
            assert!(
                input["drama"]["characterization_context"]
                    .get("events")
                    .is_none()
            );
            assert_eq!(
                request.request.schema["properties"]["characterizations"]["items"]["type"],
                "string"
            );
        }
    }
}

#[test]
fn characterization_toggle_preserves_other_recognition_inputs_at_first_and_later_turns() {
    use nekos::components::planning::PlanningTask;
    for turns in [0, 4] {
        let inputs = |enabled| {
            planner_with_turns(enabled, turns)
                .recognition_tasks()
                .unwrap()
                .into_iter()
                .filter(|task| task.task != PlanningTask::Characterizations)
                .map(|task| {
                    let input: Value = serde_json::from_str(&task.request.input.text()).unwrap();
                    if matches!(task.task, PlanningTask::Persona) {
                        assert!(input.get("current_input").is_none());
                    }
                    (task.task, input)
                })
                .collect::<std::collections::BTreeMap<_, _>>()
        };
        let enabled = inputs(true);
        let disabled = inputs(false);
        assert_eq!(enabled, disabled);
        assert!(enabled.contains_key(&PlanningTask::Persona));
    }
}

fn two_phase_session<'cfg>(
    settings: &'cfg nekos::components::planning::config::CheckedPlanningConfig,
    mut drama: DramaState,
    committed_foreground: Vec<String>,
    committed_turns: u64,
    seed_material: &str,
) -> WorldPlanningSession<'cfg> {
    let previous = "2025-12-31T23:55:00Z".to_string();
    drama.appearances_through_turn = usize::try_from(committed_turns).unwrap();
    let mut state = PlanningState {
        drama: Some(drama),
        through_time: Some(previous.clone()),
        ..Default::default()
    };
    state.background.foreground = committed_foreground;
    WorldPlanningSession::new(
        nekos::components::planning::state::StoredPlanningState::new(state)
            .check()
            .unwrap(),
        settings,
        crate::planning_test_support::story_context(crate::planning_test_support::StoryFixture {
            session_id: "two-phase-fixture",
            player: "嘉祥",
            current_time: &previous,
            scene_context: "大家在客厅。",
            turns: committed_turns,
            set_last_turn_id: true,
            request_prefix: "req",
            user_input: "继续",
            narrative: |_| "大家在客厅相处。".into(),
        }),
        String::new(),
        seed_material.into(),
        "fixture-writer",
    )
    .unwrap()
}

fn run_two_phase_round_with_committed(
    settings: &nekos::components::planning::config::CheckedPlanningConfig,
    drama: DramaState,
    foregrounds: (&[String], &[String]),
    committed_turns: u64,
    activity_turns: Vec<nekos::components::planning::drama::activity::Turn>,
    seed_material: &str,
    choose_verdicts: impl FnOnce(&[String]) -> Vec<String>,
) -> (Option<Vec<String>>, DramaState) {
    use nekos::components::planning::background::{BackgroundAction, BackgroundUpdate};
    use nekos::components::planning::{
        CharacterizationsResult, EventsResult, InteractionResult, PersonaResult, Recognition,
        RecognitionResult,
    };
    let (committed_foreground, chars) = foregrounds;
    let mut planner = two_phase_session(
        settings,
        drama,
        committed_foreground.to_vec(),
        committed_turns,
        seed_material,
    );
    let background = BackgroundUpdate {
        target_time: "2026-01-01T00:00:00Z".into(),
        foreground: chars.to_vec(),
        visible: vec![],
        updates: Vec::<BackgroundAction>::new(),
        offscreen_exits: vec![],
    };
    let bg = planner
        .check_background(nekos::components::planning::Background::new(background))
        .unwrap();
    let eligibility = chars
        .iter()
        .map(|actor| nekos::components::planning::drama::Eligibility {
            actor: actor.clone(),
            available: true,
            exclusions: vec![],
            active_facets: vec![],
            present: true,
        })
        .collect();
    let checked = vec![
        RecognitionResult::Persona(PersonaResult {
            eligibility,
            appearances: vec![],
        }),
        RecognitionResult::Interaction(InteractionResult {
            activity_turns,
            pending_requests: vec![],
        }),
        RecognitionResult::Events(EventsResult {
            reviews: vec![],
            facts: nekos::components::planning::drama::events::FactReview::default(),
        }),
    ]
    .into_iter()
    .map(|value| planner.check_recognition(Recognition::new(value), &bg))
    .collect::<nekos::Result<Vec<_>>>()
    .unwrap();
    let deferred = planner.characterization_template().unwrap();
    planner
        .prepare_recognitions(bg, checked)
        .unwrap()
        .apply(&mut planner)
        .unwrap();
    let offered_ids = if let Some(drawn) = deferred
        .map(|template| template.narrow(&planner))
        .transpose()
        .unwrap()
        .flatten()
    {
        assert!(planner.has_pending_ordinary_draw());
        let ids = drawn.ids().to_vec();
        if let Some(proactive) = settings
            .drama()
            .unwrap()
            .characterizations()
            .candidates
            .iter()
            .find(|c| {
                c.activation == nekos::components::planning::characterization::Activation::Proactive
            })
        {
            assert!(!drawn.task.request.input.text().contains(&proactive.id));
            assert!(
                drawn
                    .check_output(CharacterizationsResult {
                        characterizations: vec![proactive.id.clone()]
                    })
                    .is_err()
            );
        }
        let selected = choose_verdicts(&ids);
        let checked = drawn
            .check_output(CharacterizationsResult {
                characterizations: selected,
            })
            .unwrap();
        planner.apply_draw_characterizations(checked).unwrap();
        assert!(!planner.has_pending_ordinary_draw());
        Some(ids)
    } else {
        assert!(!planner.has_pending_ordinary_draw());
        None
    };
    (offered_ids, planner.state().drama.as_ref().unwrap().clone())
}

fn run_two_phase_round(
    settings: &nekos::components::planning::config::CheckedPlanningConfig,
    drama: DramaState,
    chars: &[String],
    committed_turns: u64,
    activity_turns: Vec<nekos::components::planning::drama::activity::Turn>,
    seed_material: &str,
    choose_verdicts: impl FnOnce(&[String]) -> Vec<String>,
) -> (Option<Vec<String>>, DramaState) {
    run_two_phase_round_with_committed(
        settings,
        drama,
        (chars, chars),
        committed_turns,
        activity_turns,
        seed_material,
        choose_verdicts,
    )
}

fn two_phase_settings(
    mut drama: nekos::components::planning::drama::DramaConfig,
    chars: &[String],
) -> nekos::components::planning::config::CheckedPlanningConfig {
    let mut planning = fixture::checked().into_unchecked().0;
    planning.characters = chars.to_vec();
    // These reduced-roster fixtures exercise characterizations with equal small-pool weights.
    drama.intervention_mut().counterpart_selection =
        nekos::components::planning::drama::CounterpartSelectionConfig::Uniform {};
    drama.event_designer_mut().wish.partner_selection =
        nekos::components::planning::drama::WishPartnerSelectionConfig::Uniform {
            include_player: true,
            allow_solo: true,
        };
    planning.relationships.enabled = false;
    planning.relationships.groups.clear();
    planning.relationships.candidates.clear();
    nekos::components::planning::config::CheckedPlanningConfig::new(
        planning,
        Some(drama.check(chars).unwrap()),
    )
    .unwrap()
}

#[test]
fn two_phase_narrowing_offers_all_legal_counterparts_filters_stays_in_and_skips_empty_pools() {
    use nekos::components::planning::characterization::Candidate;
    use nekos::components::planning::drama::realization::{Profile, Relation, Target};

    let chars = vec!["巧克力".into(), "香草".into(), "红豆".into(), "椰子".into()];
    let mut drama = config();
    drama.intervention_mut().activity_coupling.enabled = false;
    drama.facets_mut().retain(|f| f.id == "chocola_1");
    drama.facets_mut()[0].profiles = vec![Profile {
        scale: Scale::SingleBeat,
        scale_weight: 1,
        relation_weight: 1,
        required: true,
        relation: Relation::Interaction,
        target: Target::SceneParticipant,
    }];
    *drama.probability_divisor_mut() = 0.00001;
    *drama.cast_size_weights_mut() = nekos::components::planning::CastSizeWeights {
        single: 1,
        pair: 0,
        trio: 0,
    };
    drama.characterizations_mut().enabled = true;
    drama.characterizations_mut().candidates = vec![
        Candidate {
            id: "choc:vanilla".into(),
            actor: "巧克力".into(),
            facet_id: "chocola_1".into(),
            counterpart: "香草".into(),
            characterization: "想逗香草".into(),
            activation: nekos::components::planning::characterization::Activation::Evidence,
            prerequisite: "香草在场".into(),
            weight: 1,
        },
        Candidate {
            id: "choc:azuki".into(),
            actor: "巧克力".into(),
            facet_id: "chocola_1".into(),
            counterpart: "红豆".into(),
            characterization: "想和红豆斗嘴".into(),
            activation: nekos::components::planning::characterization::Activation::Evidence,
            prerequisite: "红豆在场".into(),
            weight: 1,
        },
        Candidate {
            id: "choc:kashou".into(),
            actor: "巧克力".into(),
            facet_id: "chocola_1".into(),
            counterpart: "嘉祥".into(),
            characterization: "想黏着嘉祥".into(),
            activation: nekos::components::planning::characterization::Activation::Evidence,
            prerequisite: "嘉祥在场".into(),
            weight: 1,
        },
    ];
    let settings_multi = two_phase_settings(drama.clone(), &chars);

    // Multi-counterpart narrowing offers all legal counterparts in deterministic catalog order,
    // and stays_in keeps out-of-scene player out of T (so choc:kashou is not offered).
    let scene_without_kashou: Vec<nekos::components::planning::drama::activity::Turn> =
        serde_json::from_value(json!([{
            "turn": 1,
            "scenes": [{
                "continues": null,
                "matter": "姐妹准备点心",
                "participants": ["巧克力", "香草", "红豆", "椰子"],
                "shortest": "quarter_hour",
                "longest": "hour",
                "duration_basis": "common_sense"
            }],
            "activities": []
        }]))
        .unwrap();
    let initial_scene = DramaState::default();
    let (offered, resolved) = run_two_phase_round(
        &settings_multi,
        initial_scene,
        &chars,
        1,
        scene_without_kashou,
        "multi-seed",
        |_| vec![],
    );
    assert_eq!(
        offered.as_deref(),
        Some(&["choc:vanilla".to_string(), "choc:azuki".to_string()][..])
    );
    let trace = resolved.last_trace.as_ref().unwrap();
    assert!(trace["realizations"].is_array());
    assert!(trace["characterizations"].is_array());

    // Empty verdicts produce the exact same direction as characterizations.enabled = false.
    let mut off = drama.clone();
    off.characterizations_mut().enabled = false;
    let settings_off = two_phase_settings(off, &chars);
    for seed_idx in 0..12 {
        let seed = format!("equiv-{seed_idx}");
        let (_, with_empty_verdicts) = run_two_phase_round(
            &settings_multi,
            DramaState::default(),
            &chars,
            0,
            vec![],
            &seed,
            |_| vec![],
        );
        let (offered_off, with_disabled) = run_two_phase_round(
            &settings_off,
            DramaState::default(),
            &chars,
            0,
            vec![],
            &seed,
            |_| unreachable!(),
        );
        assert!(offered_off.is_none());
        assert_eq!(with_empty_verdicts.directions, with_disabled.directions);
    }

    // Fast path: enabled = true but zero candidates match any slot in T -> 0 LLM calls, no pending state.
    let mut no_match = drama.clone();
    no_match
        .characterizations_mut()
        .candidates
        .retain(|c| c.actor == "香草");
    let settings_fast = two_phase_settings(no_match, &chars);
    let (offered_fast, fast_state) = run_two_phase_round(
        &settings_fast,
        DramaState::default(),
        &chars,
        0,
        vec![],
        "fast",
        |_| unreachable!("fast path must not call Characterizations"),
    );
    assert!(offered_fast.is_none());
    assert_eq!(
        fast_state.last_trace.as_ref().unwrap()["characterizations"],
        json!([])
    );
    assert_eq!(fast_state.directions.len(), 1);

    // Newly arriving character in BackgroundUpdate.foreground (absent from committed foreground)
    // is excluded from narrow and fast-paths cleanly without leaving a pending ordinary draw.
    let mut arriving_only = drama.clone();
    arriving_only
        .characterizations_mut()
        .candidates
        .retain(|c| c.counterpart == "红豆");
    let settings_arriving = two_phase_settings(arriving_only, &chars);
    let committed_without_azuki = vec!["巧克力".into(), "香草".into(), "椰子".into()];
    let (offered_arriving, arriving_state) = run_two_phase_round_with_committed(
        &settings_arriving,
        DramaState::default(),
        (&committed_without_azuki, &chars),
        0,
        vec![],
        "arriving",
        |_| {
            unreachable!(
                "newly arriving counterpart must not enter Characterizations before commit"
            )
        },
    );
    assert!(offered_arriving.is_none());
    assert!(!arriving_state.has_pending_ordinary_draw());
    assert_eq!(
        arriving_state.last_trace.as_ref().unwrap()["characterizations"],
        json!([])
    );
    assert_eq!(arriving_state.directions.len(), 1);
}

fn single_candidate_setup() -> (Vec<String>, nekos::components::planning::drama::DramaConfig) {
    use nekos::components::planning::characterization::Candidate;
    use nekos::components::planning::drama::realization::{Profile, Relation, Target};

    let chars = vec![
        "巧克力".into(),
        "香草".into(),
        "红豆".into(),
        "椰子".into(),
        "枫".into(),
    ];
    let mut drama = config();
    drama.intervention_mut().activity_coupling.enabled = false;
    drama.facets_mut().retain(|f| f.id == "chocola_1");
    drama.facets_mut()[0].profiles = vec![Profile {
        scale: Scale::SingleBeat,
        scale_weight: 1,
        relation_weight: 1,
        required: true,
        relation: Relation::Interaction,
        target: Target::SceneParticipant,
    }];
    *drama.probability_divisor_mut() = 0.00001;
    *drama.cast_size_weights_mut() = nekos::components::planning::CastSizeWeights {
        single: 1,
        pair: 0,
        trio: 0,
    };
    drama.characterizations_mut().enabled = true;
    drama.characterizations_mut().candidates = vec![Candidate {
        id: "choc:azuki".into(),
        actor: "巧克力".into(),
        facet_id: "chocola_1".into(),
        counterpart: "红豆".into(),
        characterization: "主动找红豆".into(),
        activation: nekos::components::planning::characterization::Activation::Evidence,
        prerequisite: "红豆在场".into(),
        weight: 1,
    }];

    (chars, drama)
}

#[test]
fn proactive_candidates_skip_recognition_and_mix_with_only_checked_evidence() {
    use nekos::components::planning::characterization::Activation;
    let (chars, mut drama) = single_candidate_setup();
    *drama.characterization_preference_probability_mut() = 1.0;
    drama.characterizations_mut().candidates[0].activation = Activation::Proactive;
    let local = two_phase_settings(drama.clone(), &chars);
    let (offered, selected) = run_two_phase_round(
        &local,
        DramaState::default(),
        &chars,
        0,
        vec![],
        "active",
        |_| panic!("active candidate reached the model"),
    );
    assert!(offered.is_none());
    assert_eq!(selected.directions.len(), 1);
    assert_eq!(
        selected.directions[0].core.selections[0]
            .characterization
            .as_ref()
            .unwrap()
            .id,
        "choc:azuki"
    );
    assert_eq!(
        selected.last_trace.as_ref().unwrap()["proactive_ids"],
        json!(["choc:azuki"])
    );
    let (_, arriving) = run_two_phase_round_with_committed(
        &local,
        DramaState::default(),
        (&chars[..2], &chars),
        0,
        vec![],
        "active",
        |_| unreachable!(),
    );
    assert!(
        arriving.directions[0].core.selections[0]
            .characterization
            .is_none()
    );
    assert!(
        arriving
            .last_trace
            .as_ref()
            .unwrap()
            .get("proactive_ids")
            .is_none()
    );
    let mut other = drama.characterizations().candidates[0].clone();
    other.id = "choc:reply".into();
    other.activation = Activation::Evidence;
    other.prerequisite = "收到邀请".into();
    drama.characterizations_mut().candidates.push(other);
    let mixed = two_phase_settings(drama, &chars);
    let (offered, filtered) = run_two_phase_round(
        &mixed,
        DramaState::default(),
        &chars,
        0,
        vec![],
        "active",
        |_| vec![],
    );
    assert_eq!(offered.unwrap(), ["choc:reply"]);
    assert_eq!(filtered.directions, selected.directions);
    let (_, both) = run_two_phase_round(
        &mixed,
        DramaState::default(),
        &chars,
        0,
        vec![],
        "active",
        <[String]>::to_vec,
    );
    assert_eq!(
        both.last_trace.as_ref().unwrap()["characterizations"][0]["candidates"],
        json!(["choc:azuki", "choc:reply"])
    );
    assert_eq!(both.directions.len(), 1);
}

#[test]
fn characterization_preference_probability_routes_at_zero_default_and_one() {
    let (chars, mut drama) = single_candidate_setup();
    // p = 1.0 always picks T_app ("红豆") and attaches characterization.
    *drama.characterization_preference_probability_mut() = 1.0;
    let settings_one = two_phase_settings(drama.clone(), &chars);
    for i in 0..20 {
        let (_, state) = run_two_phase_round(
            &settings_one,
            DramaState::default(),
            &chars,
            0,
            vec![],
            &format!("pref-one-{i}"),
            |_| vec!["choc:azuki".into()],
        );
        let sel = &state.directions[0].core.selections[0];
        assert_eq!(
            sel.realization.counterpart().map(String::as_str),
            Some("红豆")
        );
        assert_eq!(
            sel.characterization.as_ref().map(|c| c.id.as_str()),
            Some("choc:azuki")
        );
    }

    // p = 0.0 never boosts T_app (can pick other counterparts), but still attaches characterization when roll lands on "红豆".
    *drama.characterization_preference_probability_mut() = 0.0;
    let settings_zero = two_phase_settings(drama.clone(), &chars);
    let mut zero_azuki = 0usize;
    let mut zero_other = 0usize;
    for i in 0..48 {
        let (_, state) = run_two_phase_round(
            &settings_zero,
            DramaState::default(),
            &chars,
            0,
            vec![],
            &format!("pref-zero-{i}"),
            |_| vec!["choc:azuki".into()],
        );
        let sel = &state.directions[0].core.selections[0];
        if sel.realization.counterpart().map(String::as_str) == Some("红豆") {
            zero_azuki += 1;
            assert_eq!(
                sel.characterization.as_ref().map(|c| c.id.as_str()),
                Some("choc:azuki")
            );
        } else {
            zero_other += 1;
            assert!(sel.characterization.is_none());
        }
    }
    assert!(
        zero_azuki > 0 && zero_other > 0,
        "z_a={zero_azuki} z_o={zero_other}"
    );

    // p = 0.65 boosts T_app above p = 0.0 while still leaving non-T_app outcomes reachable.
    *drama.characterization_preference_probability_mut() = 0.65;
    let settings_mid = two_phase_settings(drama, &chars);
    let mut mid_azuki = 0usize;
    let mut mid_other = 0usize;
    for i in 0..48 {
        let (_, state) = run_two_phase_round(
            &settings_mid,
            DramaState::default(),
            &chars,
            0,
            vec![],
            &format!("pref-zero-{i}"),
            |_| vec!["choc:azuki".into()],
        );
        let sel = &state.directions[0].core.selections[0];
        if sel.realization.counterpart().map(String::as_str) == Some("红豆") {
            mid_azuki += 1;
            assert_eq!(
                sel.characterization.as_ref().map(|c| c.id.as_str()),
                Some("choc:azuki")
            );
        } else {
            mid_other += 1;
            assert!(sel.characterization.is_none());
        }
    }
    assert!(
        mid_azuki > zero_azuki && mid_other > 0,
        "mid_a={mid_azuki} zero_a={zero_azuki} mid_o={mid_other}"
    );
}

#[test]
fn deferred_install_never_prematurely_releases_live_required_counterpart() {
    use nekos::components::planning::background::{BackgroundAction, BackgroundUpdate};
    use nekos::components::planning::characterization::Candidate;
    use nekos::components::planning::drama::realization::{
        Counterpart, Profile, Relation, Relationship, Target,
    };
    use nekos::components::planning::{
        CharacterizationsResult, EventsResult, InteractionResult, PersonaResult, Recognition,
        RecognitionResult,
    };

    let chars = vec!["巧克力".into(), "香草".into(), "红豆".into(), "椰子".into()];
    let mut drama = config();
    drama.intervention_mut().counterpart_selection =
        nekos::components::planning::drama::CounterpartSelectionConfig::Uniform {};
    drama.event_designer_mut().wish.partner_selection =
        nekos::components::planning::drama::WishPartnerSelectionConfig::Uniform {
            include_player: true,
            allow_solo: true,
        };
    drama.intervention_mut().activity_coupling.enabled = false;
    drama.facets_mut().retain(|f| f.id == "chocola_1");
    drama.facets_mut()[0].profiles = vec![Profile {
        scale: Scale::SingleBeat,
        scale_weight: 1,
        relation_weight: 1,
        required: true,
        relation: Relation::Interaction,
        target: Target::SceneNpc,
    }];
    *drama.probability_divisor_mut() = 0.00001;
    *drama.cast_size_weights_mut() = nekos::components::planning::CastSizeWeights {
        single: 1,
        pair: 0,
        trio: 0,
    };
    drama.characterizations_mut().enabled = true;
    *drama.characterization_preference_probability_mut() = 1.0;
    drama.characterizations_mut().candidates = vec![
        Candidate {
            id: "choc:coconut".into(),
            actor: "巧克力".into(),
            facet_id: "chocola_1".into(),
            counterpart: "椰子".into(),
            characterization: "找椰子".into(),
            activation: nekos::components::planning::characterization::Activation::Evidence,
            prerequisite: "椰子在场".into(),
            weight: 1,
        },
        Candidate {
            id: "choc:vanilla".into(),
            actor: "巧克力".into(),
            facet_id: "chocola_1".into(),
            counterpart: "香草".into(),
            characterization: "找香草".into(),
            activation: nekos::components::planning::characterization::Activation::Evidence,
            prerequisite: "香草在场".into(),
            weight: 1,
        },
    ];
    let mut rel_cfg = fixture::checked().into_unchecked().0;
    rel_cfg.characters = chars.clone();
    rel_cfg.relationships.enabled = true;
    rel_cfg.relationships.base_probability = 0.0;
    rel_cfg
        .relationships
        .groups
        .retain(|g| chars.contains(&g.actor) && chars.contains(&g.counterpart));
    let kept_ids: std::collections::BTreeSet<String> = rel_cfg
        .relationships
        .groups
        .iter()
        .flat_map(|g| g.candidate_ids.iter().cloned())
        .collect();
    rel_cfg
        .relationships
        .candidates
        .retain(|c| kept_ids.contains(&c.id));
    let checked_cfg = nekos::components::planning::config::CheckedPlanningConfig::new(
        rel_cfg,
        Some(drama.check(&chars).unwrap()),
    )
    .unwrap();

    // Existing live multi-beat direction has actor "红豆" with required counterpart "椰子".
    let live_direction = Direction {
        core: DirectionCore {
            id: "live-azuki".into(),
            selections: vec![selection(
                "红豆",
                "chocola_1",
                Some("椰子"),
                Scale::MultiBeat,
            )],
            created_turn: 1,
            created_at: "2025-12-31T23:50:00Z".into(),
            status: Status::Pending,
            evidence: vec![],
            reason: String::new(),
        },
        opening: None,
    };
    let mut initial_drama = DramaState::default();
    initial_drama.directions.push(live_direction);
    initial_drama.cooldown_remaining = 0;

    let mut planner = two_phase_session(
        &checked_cfg,
        initial_drama,
        chars.clone(),
        0,
        "protect-coconut",
    );
    let bg = planner
        .check_background(nekos::components::planning::Background::new(
            BackgroundUpdate {
                target_time: "2026-01-01T00:00:00Z".into(),
                foreground: chars.clone(),
                visible: vec![],
                updates: Vec::<BackgroundAction>::new(),
                offscreen_exits: vec![],
            },
        ))
        .unwrap();
    let eligibility = vec![
        nekos::components::planning::drama::Eligibility {
            actor: "巧克力".into(),
            available: true,
            exclusions: vec![],
            active_facets: vec![],
            present: true,
        },
        nekos::components::planning::drama::Eligibility {
            actor: "香草".into(),
            available: true,
            exclusions: vec![],
            active_facets: vec![],
            present: true,
        },
        nekos::components::planning::drama::Eligibility {
            actor: "椰子".into(),
            available: true,
            exclusions: vec![],
            active_facets: vec![],
            present: true,
        },
        nekos::components::planning::drama::Eligibility {
            actor: "红豆".into(),
            available: false,
            exclusions: vec![],
            active_facets: vec![],
            present: true,
        },
    ];
    let checked = vec![
        RecognitionResult::Persona(PersonaResult {
            eligibility,
            appearances: vec![],
        }),
        RecognitionResult::Interaction(InteractionResult {
            activity_turns: vec![],
            pending_requests: vec![],
        }),
        RecognitionResult::Events(EventsResult {
            reviews: serde_json::from_value(json!([{
                "direction_id": "live-azuki",
                "status": "pending",
                "evidence": []
            }]))
            .unwrap(),
            facts: nekos::components::planning::drama::events::FactReview::default(),
        }),
        RecognitionResult::Relationships(nekos::components::planning::RelationshipsResult {
            opportunities: vec![],
            realizations: vec![],
        }),
    ]
    .into_iter()
    .map(|value| planner.check_recognition(Recognition::new(value), &bg))
    .collect::<nekos::Result<Vec<_>>>()
    .unwrap();
    let deferred = planner.characterization_template().unwrap().unwrap();
    planner
        .prepare_recognitions(bg, checked)
        .unwrap()
        .apply(&mut planner)
        .unwrap();

    assert!(planner.has_pending_ordinary_draw());
    assert!(planner.finalize_relationship_characterization().is_err());
    assert!(
        planner
            .state()
            .drama
            .as_ref()
            .unwrap()
            .clone()
            .accept_comedy_opening("live-azuki", None)
            .is_err()
    );
    let before_resolve = planner.state().drama.as_ref().unwrap();
    assert_eq!(before_resolve.directions.len(), 1);
    assert_eq!(before_resolve.directions[0].core.id, "live-azuki");
    assert_eq!(before_resolve.directions[0].core.status, Status::Pending);
    assert!(before_resolve.pressure > 0.0);

    // Resolving with choc:vanilla picks "香草" and leaves live-azuki ("椰子") intact.
    let drawn = deferred.narrow(&planner).unwrap().unwrap();
    assert_eq!(drawn.ids(), &["choc:coconut", "choc:vanilla"]);
    let checked_verdicts = drawn
        .check_output(CharacterizationsResult {
            characterizations: vec!["choc:vanilla".into()],
        })
        .unwrap();
    planner
        .apply_draw_characterizations(checked_verdicts)
        .unwrap();
    assert!(!planner.has_pending_ordinary_draw());
    planner.finalize_relationship_characterization().unwrap();

    let resolved = planner.state().drama.as_ref().unwrap();
    assert!(resolved.pressure.abs() < f64::EPSILON);
    assert_eq!(resolved.directions.len(), 2);
    assert_eq!(resolved.directions[0].core.id, "live-azuki");
    assert_eq!(resolved.directions[0].core.status, Status::Pending);
    assert!(resolved.ended.is_empty());
    assert!(resolved.replaced.is_empty());
    assert_eq!(
        resolved.directions[1].core.selections[0]
            .realization
            .relationship,
        Relationship::Required {
            relation: Relation::Interaction,
            counterpart: Counterpart::Npc("香草".into()),
        }
    );
}
