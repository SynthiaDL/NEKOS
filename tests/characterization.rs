use nekos::{
    components::planning::BackgroundPlanner,
    contracts::persistence::Session,
    domain::{
        characterization::{Chosen, Config},
        drama::{
            Direction, Episode, InterventionState, Selection, Status,
            realization::{Realization, Scale},
        },
        turns::ContextDraft,
        world::WorldState,
    },
    prompt_config::PromptConfig,
};
use serde_json::{Value, json};
fn config() -> nekos::domain::drama::DramaConfig {
    PromptConfig::load(std::path::Path::new("prompts.toml"))
        .unwrap()
        .drama_designer
        .unwrap()
}
fn selection(actor: &str, facet: &str, partner: Option<&str>, scale: Scale) -> Selection {
    Selection {
        stays_in: None,
        actor: actor.into(),
        facet: config().facets.into_iter().find(|f| f.id == facet).unwrap(),
        realization: Realization {
            scale,
            required: true,
            relation: Some(nekos::domain::drama::realization::Relation::Interaction),
            counterpart: partner.map(str::to_owned),
            player_dependent: false,
        },
        characterization: None,
    }
}
fn planner(enabled: bool) -> BackgroundPlanner {
    planner_with_turns(enabled, 0)
}
fn planner_with_turns(enabled: bool, turns: u64) -> BackgroundPlanner {
    let mut cfg = PromptConfig::load(std::path::Path::new("prompts.toml")).unwrap();
    let mut drama = cfg.drama_designer.take().unwrap();
    drama.characterizations.enabled = enabled;
    let mut state = WorldState::default();
    state.background.foreground = vec!["红豆".into(), "椰子".into()];
    state.drama = Some(InterventionState {
        appearances_through: usize::try_from(turns).unwrap(),
        ..Default::default()
    });
    BackgroundPlanner::new(
        state,
        (drama)
            .into_validated(&(cfg.planner.unwrap().characters))
            .unwrap(),
        ContextDraft {
            session: Session {
                id: "test".into(),
                player_character: "嘉祥".into(),
                last_turn_id: None,
                context_revision: 0,
                scene_id: None,
                parent_session_id: None,
                parent_session_last_turn_id: None,
            },
            current_time: "2026-01-01T00:00:00Z".into(),
            scene_context: "两人在客厅，桌上有点心。".into(),
            character_canon: String::new(),
            transcript: (1..=turns)
                .map(|n| nekos::domain::turns::TranscriptTurn {
                    turn: nekos::contracts::persistence::ArchivedTurn {
                        id: format!("turn-{n}"),
                        session_id: "test".into(),
                        parent_turn_id: None,
                        request_id: format!("request-{n}"),
                        turn_sequence: n,
                        user_input: "旁观".into(),
                        end_time: "2026-01-01T00:00:00Z".into(),
                    },
                    narrative: format!("第{n}轮：红豆和椰子闲聊。"),
                })
                .collect(),
        },
        "椰子突然夸红豆".into(),
        "seed".into(),
    )
    .unwrap()
}
#[test]
fn actor_local_pool_matches_exact_partner_and_preserves_facet_and_other_streams() {
    let cfg = config();
    let cs = &cfg.characterizations;
    assert_eq!(cs.candidates.len(), 52);
    let offered = cs.offered(&["红豆".into(), "椰子".into()], "嘉祥");
    let verdicts: Vec<_> = offered.iter().map(|c| c.id.clone()).collect();
    let mut ss = vec![selection(
        "红豆",
        "azuki_1",
        Some("椰子"),
        Scale::SingleBeat,
    )];
    let before = ss[0].clone();
    let eligible: Vec<_> = ["红豆", "椰子"]
        .into_iter()
        .map(|a| nekos::domain::drama::Eligibility {
            actor: a.into(),
            available: true,
            exclusions: vec![],
            active_facets: vec![],
            present: false,
        })
        .collect();
    let stream = nekos::domain::drama::realization::sample(
        &before.facet,
        &before.actor,
        &eligible,
        "嘉祥",
        "same",
    );
    // A fixed realization is already selected; characterization does not redraw it.
    cs.assign(&mut ss, &verdicts, "same");
    assert!(ss[0].characterization.is_some());
    assert_eq!(ss[0].facet, before.facet);
    assert_eq!(ss[0].realization, before.realization);
    assert_eq!(
        nekos::domain::drama::realization::sample(
            &before.facet,
            &before.actor,
            &eligible,
            "嘉祥",
            "same"
        ),
        stream
    );
    let one = ss[0].characterization.clone();
    cs.assign(&mut ss, &verdicts, "same");
    assert_eq!(ss[0].characterization, one);
    ss[0].realization.counterpart = Some("枫".into());
    cs.assign(&mut ss, &verdicts, "same");
    assert!(ss[0].characterization.is_none());
    ss[0].realization.counterpart = None;
    cs.assign(&mut ss, &verdicts, "same");
    assert!(ss[0].characterization.is_none());
}
#[test]
fn applicable_subset_zero_weights_and_disabled_feature() {
    let mut cs = config().characterizations;
    let fg = vec!["红豆".into(), "椰子".into()];
    let offered = cs.offered(&fg, "嘉祥");
    let vs: Vec<String> = vec![];
    assert!(cs.validate_verdicts(&offered, &vs).is_ok());
    let subset = vec![offered[0].id.clone()];
    assert!(cs.validate_verdicts(&offered, &subset).is_ok());
    assert!(cs.validate_verdicts(&offered, &["unknown".into()]).is_err());
    assert!(
        cs.validate_verdicts(&offered, &[subset[0].clone(), subset[0].clone()])
            .is_err()
    );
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
    cs.enabled = false;
    assert!(cs.offered(&fg, "嘉祥").is_empty());
    assert_eq!(cs.assign(&mut ss, &[], "seed"), json!([]));
}
#[test]
fn characterization_task_alone_receives_candidates_and_validates_complete_verdicts() {
    let cfg = PromptConfig::load(std::path::Path::new("prompts.toml")).unwrap();
    let p = planner(true);
    let tasks = p
        .recognition_tasks(&cfg.planner.unwrap().instructions)
        .unwrap();
    for task in &tasks {
        let input: Value = serde_json::from_str(&task.request.input.text()).unwrap();
        assert_eq!(
            input["drama"].get("characterization_candidates").is_some(),
            task.task == nekos::components::planning::PlanningTask::Characterizations
        );
        assert_eq!(
            task.request.schema["properties"]
                .get("characterizations")
                .is_some(),
            task.task == nekos::components::planning::PlanningTask::Characterizations
        );
        if task.task == nekos::components::planning::PlanningTask::Characterizations {
            assert!(input.get("current_input").is_none());
            let cs = input["drama"]["characterization_candidates"]
                .as_array()
                .unwrap();
            assert!(!cs.is_empty());
            assert!(cs.iter().all(|c| c.get("weight").is_none()
                && c.get("research").is_none()
                && c.get("sources").is_none()));
            let fields = json!({"characterizations":[]});
            let bg = nekos::domain::background::BackgroundUpdate {
                target_time: "2026-01-01T00:00:00Z".into(),
                foreground: vec!["红豆".into(), "椰子".into()],
                updates: input["characters"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .filter_map(|a| {
                        let a = a.as_str().unwrap();
                        (!["红豆", "椰子"].contains(&a)).then(|| {
                            nekos::domain::background::BackgroundAction {
                                actor: a.into(),
                                location: "后台".into(),
                                action: "休息".into(),
                            }
                        })
                    })
                    .collect(),
                visible: vec![],
            };
            nekos::components::planning::RecognitionResult::decode(
                nekos::components::planning::PlanningTask::Characterizations,
                fields.clone(),
            )
            .and_then(|value| p.validate_recognition(&value, &bg))
            .unwrap();
            let mut missing = fields.clone();
            missing.as_object_mut().unwrap().remove("characterizations");
            assert!(
                nekos::components::planning::RecognitionResult::decode(
                    nekos::components::planning::PlanningTask::Characterizations,
                    missing
                )
                .and_then(|value| p.validate_recognition(&value, &bg))
                .is_err()
            );
        }
    }
    let cfg = PromptConfig::load(std::path::Path::new("prompts.toml")).unwrap();
    let task = planner(false)
        .recognition_tasks(&cfg.planner.unwrap().instructions)
        .unwrap()
        .into_iter()
        .find(|task| task.task == nekos::components::planning::PlanningTask::Persona)
        .unwrap();
    let input: Value = serde_json::from_str(&task.request.input.text()).unwrap();
    assert!(input["drama"].get("characterization_candidates").is_none());
    assert!(
        task.request.schema["properties"]
            .get("characterizations")
            .is_none()
    );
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
    let mut state = InterventionState::default();
    state.directions.push(Direction {
        episode: Episode {
            id: "mixed".into(),
            selections: vec![single, multi],
            created_turn: 1,
            created_at: "2026-01-01T00:00:00Z".into(),
            status: Status::Pending,
            evidence: vec![],
            reason: String::new(),
        },
        topology_allocation: false,
        opening: None,
    });
    let encoded = serde_json::to_string(&state).unwrap();
    let mut state: InterventionState = serde_json::from_str(&encoded).unwrap();
    state.expire_single_beat(2);
    let ss = &state.directions[0].episode.selections;
    assert!(ss[0].characterization.is_none());
    assert!(ss[1].characterization.is_some());
    let brief = serde_json::to_value(state.writer_projection(2))
        .unwrap()
        .to_string();
    assert!(brief.contains("想相伴"));
    assert!(!brief.contains("想逗妹妹"));
    assert!(!brief.contains("prerequisite"));
    assert!(!brief.contains("weight"));
}
#[test]
fn default_catalog_validates_and_rejects_unknown_facet_or_duplicate_id() {
    let cfg = PromptConfig::load(std::path::Path::new("prompts.toml")).unwrap();
    let chars = cfg.planner.unwrap().characters;
    let mut c = cfg.drama_designer.unwrap();
    assert!(c.validate(&chars).is_ok());
    c.characterizations.candidates[0].facet_id = "missing".into();
    assert!(c.validate(&chars).is_err());
    let mut c = config();
    c.characterizations
        .candidates
        .push(c.characterizations.candidates[0].clone());
    assert!(c.validate(&chars).is_err());
    let disabled: Config = Default::default();
    assert!(!disabled.enabled);
}
#[test]
#[allow(clippy::too_many_lines)]
fn ordinary_and_rewire_allocations_attach_only_selected_actors_meaning() {
    let mut cfg = config();
    cfg.intervention.activity_coupling.enabled = false;
    cfg.facets.retain(|f| f.id == "azuki_1");
    for f in &mut cfg.facets {
        f.profiles.retain(|p| {
            p.scale == Scale::SingleBeat
                && p.required
                && p.relation == nekos::domain::drama::realization::Relation::Interaction
        });
        // This fixture exercises sister-specific characterization attachment.
        for p in &mut f.profiles {
            p.target = nekos::domain::drama::realization::Target::Specific("椰子".into());
        }
    }
    cfg.characterizations
        .candidates
        .retain(|c| c.actor == "红豆" && c.facet_id == "azuki_1");
    cfg.probability_divisor = 0.00001;
    cfg.cast_weights = [1, 0, 0];
    let chars = vec!["红豆".into(), "椰子".into()];
    let assessment:nekos::domain::drama::InterventionAssessment=serde_json::from_value(json!({"metrics":null,"reviews":[],"eligibility":chars.iter().map(|a|json!({"actor":a,"available":true,"exclusions":[],"active_facets":[]})).collect::<Vec<_>>(),"block_new_reason":null,"facts":{"events":[],"event_updates":[],"hooks":[]},"topology_turns":[],"required_actors":[],"characterizations":cfg.characterizations.candidates.iter().map(|c|c.id.clone()).collect::<Vec<_>>()})).unwrap();
    let mut ordinary = InterventionState::default();
    ordinary
        .advance_with(
            nekos::domain::drama::AdvanceCtx {
                config: &(cfg).clone().into_validated(&chars).unwrap(),
                player: "嘉祥",
                seed: "ordinary",
                turn: 1,
                at: "2026-01-01T00:00:00Z",
                minutes: 0.0,
                window_turns: &[],
            },
            &assessment,
        )
        .unwrap();
    let d = &ordinary.directions[0];
    assert_eq!(d.episode.selections.len(), 1);
    assert_eq!(d.episode.selections[0].actor, "红豆");
    assert!(d.episode.selections[0].characterization.is_some());
    assert_eq!(
        d.episode.selections[0].realization.counterpart.as_deref(),
        Some("椰子")
    );
    let baseline = ordinary.clone();
    let mut off = cfg.clone();
    off.characterizations.enabled = false;
    let mut ordinary_off = InterventionState::default();
    ordinary_off
        .advance_with(
            nekos::domain::drama::AdvanceCtx {
                config: &(off).clone().into_validated(&chars).unwrap(),
                player: "嘉祥",
                seed: "ordinary",
                turn: 1,
                at: "2026-01-01T00:00:00Z",
                minutes: 0.0,
                window_turns: &[],
            },
            &assessment,
        )
        .unwrap();
    let mut with = baseline.directions[0].clone();
    with.episode.selections[0].characterization = None;
    assert_eq!(with, ordinary_off.directions[0].clone());
    let mut rewired = false;
    for n in 0..80 {
        let mut state = InterventionState::default();
        state.topology.turns = vec![1, 2]
            .into_iter()
            .map(|turn| nekos::domain::drama::topology::Turn {
                turn,
                scenes: vec![],
                structures: vec![nekos::domain::drama::topology::Structure {
                    kind: nekos::domain::drama::topology::Kind::IndependentEnvironment,
                    participants: vec!["红豆".into()],
                    initiators: vec!["红豆".into()],
                    matter: "红豆独自评论点心".into(),
                    shortest: None,
                    longest: None,
                    duration_basis: None,
                    since: None,
                }],
            })
            .collect();
        state.topology.through = 2;
        state
            .advance_with(
                nekos::domain::drama::AdvanceCtx {
                    config: &(cfg).clone().into_validated(&chars).unwrap(),
                    player: "嘉祥",
                    seed: &n.to_string(),
                    turn: 3,
                    at: "2026-01-01T00:00:00Z",
                    minutes: 0.0,
                    window_turns: &[],
                },
                &assessment,
            )
            .unwrap();
        if let Some(d) = state.directions.iter().find(|d| d.topology_allocation) {
            assert!(d.episode.selections[0].characterization.is_some());
            assert!(state.last_trace.as_ref().unwrap()["characterizations"].is_array());
            rewired = true;
            break;
        }
    }
    assert!(rewired);
}
#[test]
fn characterization_task_uses_recent_history_and_current_directions_instead_of_full_history() {
    let mut p = planner_with_turns(true, 30);
    p.state.drama.as_mut().unwrap().directions.push(Direction {
        episode: Episode {
            id: "continuing".into(),
            selections: vec![selection("红豆", "azuki_1", Some("椰子"), Scale::MultiBeat)],
            created_turn: 1,
            created_at: "2026-01-01T00:00:00Z".into(),
            status: Status::Pending,
            evidence: vec![],
            reason: String::new(),
        },
        topology_allocation: false,
        opening: None,
    });
    let cfg = PromptConfig::load(std::path::Path::new("prompts.toml")).unwrap();
    let requests = p
        .recognition_tasks(&cfg.planner.unwrap().instructions)
        .unwrap();
    for request in requests {
        let input: Value = serde_json::from_str(&request.request.input.text()).unwrap();
        assert_eq!(
            input["drama"].get("characterization_context").is_some(),
            request.task == nekos::components::planning::PlanningTask::Characterizations
        );
        if request.task == nekos::components::planning::PlanningTask::Characterizations {
            let turns: Vec<_> = input["committed_turns"]
                .as_array()
                .unwrap()
                .iter()
                .map(|t| t["turn"].as_u64().unwrap())
                .collect();
            assert_eq!(turns, (23..=30).collect::<Vec<_>>());
            assert_eq!(
                input["drama"]["characterization_context"]["directions"][0]["episode"]["id"],
                "continuing"
            );
            assert!(input["drama"]["characterization_context"]["events"].is_array());
            assert_eq!(
                request.request.schema["properties"]["characterizations"]["items"]["type"],
                "string"
            );
        }
    }
}
