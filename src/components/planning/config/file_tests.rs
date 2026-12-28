use super::*;
use crate::planning_test_support::fixture;

fn sample() -> toml::Value {
    toml::from_str(fixture::SOURCE).unwrap()
}

fn parse(value: &toml::Value) -> Result<PlanningConfigFile> {
    PlanningConfigFile::parse(&toml::to_string(value).unwrap())
}

#[test]
fn planning_file_loads_explicit_policies_and_contracts() {
    let file = PlanningConfigFile::load(&fixture::base().join("planning.toml")).unwrap();
    let checked = file.resolve_checked(fixture::base()).unwrap().unwrap();
    assert_eq!(checked.background.history, HistoryPolicy::full());
    assert_eq!(
        checked.background_prefix_scope().as_option(),
        Some("background_full")
    );
    assert_eq!(
        checked.task_history(PlanningTask::TurnAssessment),
        Some(HistoryPolicy::compact(40000, 8).unwrap())
    );
    assert_eq!(checked.persona_metric_window(), 8);
    assert_eq!(checked.relationships_opportunity_window(), 8);
    assert_eq!(checked.characterizations_metric_window(), 8);
    let drama = checked.drama().unwrap();
    assert_eq!(drama.event_designer().setups.max_active_hooks, 30);
    assert_eq!(
        drama.intervention().activity_coupling.history,
        HistoryPolicy::compact(12000, 8).unwrap()
    );
    assert!(drama.event_designer().wish.enabled);
    assert!(drama.facets().iter().any(|f| f.wish_eligible));
    assert_eq!(checked.protocol_correction(), "FIXTURE_PROTOCOL_CORRECTION");
    assert_eq!(checked.background.contract, "FIXTURE_BACKGROUND_CONTRACT");
    let contracts = checked.writer_contracts();
    assert!(contracts.facet_comedy.is_some());
    assert!(contracts.reactive_comedy.is_some());
    assert!(contracts.drama.is_some());
    assert!(contracts.environment.is_some());
    assert!(contracts.wish.is_some());
    assert!(contracts.relationship.is_some());
}

#[test]
fn turn_assessment_is_loaded_for_each_consumer_and_skipped_without_one() {
    let consumers = ["facet_comedy", "reactive_comedy", "environment", "wish"];
    let mut disabled = sample();
    for name in consumers {
        disabled["drama_designer"]["event_designer"][name]["enabled"] = false.into();
    }
    let task = PlanningTask::TurnAssessment;
    for name in consumers {
        let mut one = disabled.clone();
        one["drama_designer"]["event_designer"][name]["enabled"] = true.into();
        let checked = parse(&one)
            .unwrap()
            .resolve_checked(fixture::base())
            .unwrap()
            .unwrap();
        assert!(checked.enabled(task), "sole consumer {name}");
        assert!(checked.planner().instructions.contains_key(&task));
        assert_eq!(
            checked.writer_contracts().facet_comedy.is_some(),
            name == "facet_comedy"
        );
        assert_eq!(
            checked.writer_contracts().reactive_comedy.is_some(),
            name == "reactive_comedy"
        );
        assert_eq!(
            checked.writer_contracts().environment.is_some(),
            name == "environment"
        );
        assert_eq!(
            checked.enabled(PlanningTask::WishGeneration),
            name == "wish"
        );
    }
    disabled["planner"]["instructions_files"]["turn_assessment"] =
        toml::Value::Array(vec!["missing-assessment.md".into()]);
    let checked = parse(&disabled)
        .unwrap()
        .resolve_checked(fixture::base())
        .unwrap()
        .unwrap();
    assert!(!checked.enabled(task));
    assert!(!checked.planner().instructions.contains_key(&task));
    assert!(!checked.all_task_histories().iter().any(|(t, _)| *t == task));
}

#[test]
fn rejects_previous_version_and_under_retained_logical_windows() {
    let mut obsolete = sample();
    obsolete["version"] = (PLANNING_CONFIG_VERSION - 1).into();
    assert!(
        matches!(parse(&obsolete), Err(Error::InvalidConfiguration(message))
        if message.contains("unsupported planning config version"))
    );

    let mut under_retained = sample();
    under_retained["planner"]["persona"]["history"]["retain_turns"] = 4.into();
    let err = parse(&under_retained)
        .unwrap()
        .resolve_checked(fixture::base())
        .unwrap_err();
    assert!(err.to_string().contains("planner.persona.metric_window"));
}

#[test]
fn disabled_optional_features_require_declared_file_keys_but_skip_reading_them() {
    let base = fixture::base();
    let mut value = sample();
    let events = &mut value["drama_designer"]["event_designer"];
    events["facet_comedy"]["enabled"] = false.into();
    events["reactive_comedy"]["enabled"] = false.into();
    events["environment"]["enabled"] = false.into();
    events["wish"]["enabled"] = false.into();
    let wish = events["wish"].as_table_mut().unwrap();
    wish.remove("writer_contracts_file").unwrap();
    let error = parse(&value).err().unwrap();
    assert!(error.to_string().contains("writer_contracts_file"));

    let events = &mut value["drama_designer"]["event_designer"];
    events["wish"]
        .as_table_mut()
        .unwrap()
        .insert("writer_contracts_file".into(), "missing-wish.json".into());
    events["facet_comedy"]["writer_contracts_file"] = "missing-facet-comedy.json".into();
    events["reactive_comedy"]["writer_contract_file"] = "missing-reactive-comedy.md".into();
    events["environment"]["writer_contracts_file"] = "missing-env.md".into();
    value["relationship_characterizations"]["enabled"] = false.into();
    value["relationship_characterizations"]["writer_contract_file"] = "missing-rel.md".into();
    let checked = parse(&value)
        .unwrap()
        .resolve_checked(base)
        .unwrap()
        .unwrap();
    let contracts = checked.writer_contracts();
    assert!(contracts.drama.is_some());
    assert!(contracts.facet_comedy.is_none());
    assert!(contracts.reactive_comedy.is_none());
    assert!(contracts.environment.is_none());
    assert!(contracts.wish.is_none());
    assert!(contracts.relationship.is_none());

    let mut drama = sample();
    drama["drama_designer"]["writer_contracts_file"] = "missing-drama.json".into();
    assert!(parse(&drama).unwrap().resolve_checked(base).is_err());
    drama["drama_designer"]["enabled"] = false.into();
    let checked = parse(&drama)
        .unwrap()
        .resolve_checked(base)
        .unwrap()
        .unwrap();
    assert!(checked.writer_contracts().drama.is_none());
}

#[test]
fn disabled_planner_skips_external_files_and_roster_but_validates_static_ranges() {
    let base = fixture::base();
    let mut disabled = sample();
    let planner = &mut disabled["planner"];
    planner["enabled"] = false.into();
    planner["characters"] = toml::Value::Array(vec!["".into(), "dup".into(), "dup".into()]);
    planner["protocol_correction_file"] = "missing-protocol.md".into();
    planner["background"]["contract_file"] = "missing-bg-contract.md".into();
    planner["instructions_files"]["background"] =
        toml::Value::Array(vec!["missing-background.md".into()]);
    disabled["drama_designer"]["enabled"] = false.into();
    disabled["drama_designer"]["facet_catalog_file"] = "missing-facets.json".into();
    disabled["relationship_characterizations"]["group_catalog_file"] =
        "missing-groups.json".into();
    let file = parse(&disabled).unwrap();
    assert!(file.clone().resolve_checked(base).unwrap().is_none());
    assert!(file.planner(base).unwrap().is_none());

    for (label, mutate) in [
        (
            "persona.metric_window = 0",
            Box::new(|v: &mut toml::Value| {
                v["planner"]["persona"]["metric_window"] = 0.into();
            }) as Box<dyn Fn(&mut toml::Value)>,
        ),
        (
            "relationships.opportunity_window = 0",
            Box::new(|v: &mut toml::Value| {
                v["planner"]["relationships"]["opportunity_window"] = 0.into();
            }),
        ),
        (
            "characterizations.metric_window = 0",
            Box::new(|v: &mut toml::Value| {
                v["planner"]["characterizations"]["metric_window"] = 0.into();
            }),
        ),
        (
            "persona retain_turns < metric_window",
            Box::new(|v: &mut toml::Value| {
                v["planner"]["persona"]["history"]["retain_turns"] = 4.into();
            }),
        ),
        (
            "relationships retain_turns < opportunity_window",
            Box::new(|v: &mut toml::Value| {
                v["planner"]["relationships"]["history"]["retain_turns"] = 4.into();
            }),
        ),
        (
            "characterizations retain_turns < metric_window",
            Box::new(|v: &mut toml::Value| {
                v["planner"]["characterizations"]["history"]["retain_turns"] = 4.into();
            }),
        ),
        (
            "relationship base_probability > 1",
            Box::new(|v: &mut toml::Value| {
                v["relationship_characterizations"]["base_probability"] = 1.1.into();
            }),
        ),
        (
            "relationship missed_probability_step < 0",
            Box::new(|v: &mut toml::Value| {
                v["relationship_characterizations"]["missed_probability_step"] = (-0.01).into();
            }),
        ),
        (
            "relationship missed_probability_step > 1",
            Box::new(|v: &mut toml::Value| {
                v["relationship_characterizations"]["missed_probability_step"] = 1.1.into();
            }),
        ),
        (
            "disabled drama turn_pressure < 0 when planner disabled",
            Box::new(|v: &mut toml::Value| {
                v["drama_designer"]["turn_pressure"] = (-1.0).into();
            }),
        ),
    ] {
        let mut value = disabled.clone();
        mutate(&mut value);
        let parsed = parse(&value).unwrap();
        assert!(
            parsed.clone().resolve_checked(base).is_err(),
            "{label} must fail resolve_checked when planner is disabled"
        );
        assert!(
            parsed.planner(base).is_err(),
            "{label} must fail planner() when planner is disabled"
        );
    }

    // Invalid background.prefix_scope is rejected during TOML parsing even when planner is disabled.
    let mut bad_scope = disabled.clone();
    bad_scope["planner"]["background"]["prefix_scope"] = "   ".into();
    assert!(parse(&bad_scope).is_err());
}

#[test]
fn disabled_drama_skips_external_files_and_roster_but_validates_static_ranges() {
    let base = fixture::base();
    let mut disabled = sample();
    disabled["relationship_characterizations"]["enabled"] = false.into();
    disabled["planner"]["characters"] = toml::Value::Array(vec!["甲".into(), "乙".into()]);
    let drama = &mut disabled["drama_designer"];
    drama["enabled"] = false.into();
    drama["facet_catalog_file"] = "missing-facets.json".into();
    drama["characterization_catalog_file"] = "missing-char.json".into();
    drama["writer_contracts_file"] = "missing-drama-contracts.json".into();
    drama["event_designer"]["wish"]["writer_contracts_file"] = "missing-wish-contracts.json".into();

    let checked = parse(&disabled)
        .unwrap()
        .resolve_checked(base)
        .unwrap()
        .unwrap();
    assert!(checked.drama().is_none());

    for (label, mutate) in [
        (
            "characterization_preference_probability > 1",
            Box::new(|v: &mut toml::Value| {
                v["drama_designer"]["characterization_preference_probability"] = 1.5.into();
            }) as Box<dyn Fn(&mut toml::Value)>,
        ),
        (
            "turn_pressure < 0",
            Box::new(|v: &mut toml::Value| {
                v["drama_designer"]["turn_pressure"] = (-0.5).into();
            }),
        ),
        (
            "minute_cap < 0",
            Box::new(|v: &mut toml::Value| {
                v["drama_designer"]["minute_cap"] = (-1.0).into();
            }),
        ),
        (
            "minutes_per_pressure <= 0",
            Box::new(|v: &mut toml::Value| {
                v["drama_designer"]["minutes_per_pressure"] = 0.0.into();
            }),
        ),
        (
            "probability_divisor <= 0",
            Box::new(|v: &mut toml::Value| {
                v["drama_designer"]["probability_divisor"] = 0.0.into();
            }),
        ),
        (
            "cast_size_weights sum == 0",
            Box::new(|v: &mut toml::Value| {
                v["drama_designer"]["cast_size_weights"]["single"] = 0.into();
                v["drama_designer"]["cast_size_weights"]["pair"] = 0.into();
                v["drama_designer"]["cast_size_weights"]["trio"] = 0.into();
            }),
        ),
        (
            "intervention.max_direction_actors == 0",
            Box::new(|v: &mut toml::Value| {
                v["drama_designer"]["intervention"]["max_direction_actors"] = 0.into();
            }),
        ),
        (
            "intervention.sampling_seed blank",
            Box::new(|v: &mut toml::Value| {
                v["drama_designer"]["intervention"]["sampling_seed"] = "   ".into();
            }),
        ),
        (
            "intervention.diversity.appearance_window == 0",
            Box::new(|v: &mut toml::Value| {
                v["drama_designer"]["intervention"]["diversity"]["appearance_window"] =
                    0.into();
            }),
        ),
        (
            "intervention.diversity.appearance_penalty > 1000",
            Box::new(|v: &mut toml::Value| {
                v["drama_designer"]["intervention"]["diversity"]["appearance_penalty"] =
                    1001.into();
            }),
        ),
        (
            "intervention.counterpart_selection.core_share == 0.0",
            Box::new(|v: &mut toml::Value| {
                v["drama_designer"]["intervention"]["counterpart_selection"]["core_share"] =
                    0.0.into();
            }),
        ),
        (
            "facet_comedy.probability > 1",
            Box::new(|v: &mut toml::Value| {
                v["drama_designer"]["event_designer"]["facet_comedy"]["probability"] =
                    1.1.into();
            }),
        ),
        (
            "setups.max_active_hooks == 0",
            Box::new(|v: &mut toml::Value| {
                v["drama_designer"]["event_designer"]["setups"]["max_active_hooks"] = 0.into();
            }),
        ),
        (
            "payoff.backoff_schedule_turns empty",
            Box::new(|v: &mut toml::Value| {
                v["drama_designer"]["event_designer"]["payoff"]["backoff_schedule_turns"] =
                    toml::Value::Array(vec![]);
            }),
        ),
        (
            "reactive_comedy.probability > 1",
            Box::new(|v: &mut toml::Value| {
                v["drama_designer"]["event_designer"]["reactive_comedy"]["probability"] =
                    1.2.into();
            }),
        ),
        (
            "comedy_escalation.soft_beats < 2",
            Box::new(|v: &mut toml::Value| {
                v["drama_designer"]["event_designer"]["comedy_escalation"]["soft_beats"] =
                    1.into();
            }),
        ),
        (
            "environment.probability_divisor <= 0",
            Box::new(|v: &mut toml::Value| {
                v["drama_designer"]["event_designer"]["environment"]["probability_divisor"] =
                    0.0.into();
            }),
        ),
        (
            "wish.max_dormant_wishes == 0",
            Box::new(|v: &mut toml::Value| {
                v["drama_designer"]["event_designer"]["wish"]["max_dormant_wishes"] = 0.into();
            }),
        ),
        (
            "wish.partner_selection.core_share >= 0.5",
            Box::new(|v: &mut toml::Value| {
                v["drama_designer"]["event_designer"]["wish"]["partner_selection"]
                    ["core_share"] = 0.5.into();
            }),
        ),
    ] {
        let mut value = disabled.clone();
        mutate(&mut value);
        let result = parse(&value).and_then(|f| f.resolve_checked(base));
        assert!(
            result.is_err(),
            "{label} must fail validation when drama_designer is disabled"
        );
    }

    // Invalid activity_time or history policy fails TOML parsing even when disabled.
    let mut bad_time = disabled.clone();
    bad_time["drama_designer"]["intervention"]["activity_time"]["approach_floor_permille"] =
        1001.into();
    assert!(parse(&bad_time).is_err());

    let mut bad_history = disabled.clone();
    bad_history["drama_designer"]["event_designer"]["wish"]["history"]["retain_turns"] = 0.into();
    assert!(parse(&bad_history).is_err());
}

#[test]
fn writer_policy_is_explicit_per_writer_with_independent_probabilities() {
    let mut value = sample();
    let profiles = value["planner"]["writer_policies"].as_table_mut().unwrap();
    let profile = profiles.get_mut("fixture-writer").unwrap();
    profile["plot_probability"] = 0.0.into();
    let resolved = parse(&value)
        .unwrap()
        .resolve_checked(fixture::base())
        .unwrap()
        .unwrap();
    let policy = resolved.writer_policy("fixture-writer").unwrap();
    assert!(policy.plot_probability.abs() < f64::EPSILON);
    assert!((policy.character_probability - 1.0).abs() < f64::EPSILON);
    assert!(resolved.writer_policy("unconfigured-writer").is_err());
    value["planner"]["writer_policies"]["fixture-writer"]["motive_probability"] = 1.1.into();
    let error = parse(&value)
        .unwrap()
        .resolve_checked(fixture::base())
        .unwrap_err();
    assert!(error.to_string().contains("writer_policies"));
}

#[test]
fn payoff_rejects_retired_model_settings_and_candidates_must_declare_activation() {
    use crate::components::planning::characterization::{Activation, Candidate};
    for (key, value) in [
        ("candidate_count", toml::Value::Integer(4)),
        ("history", "full".into()),
        ("timeout_seconds", toml::Value::Integer(60)),
        (
            "instructions_files",
            toml::Value::Array(vec!["old.md".into()]),
        ),
    ] {
        let mut v = sample();
        assert!(
            v["drama_designer"]["event_designer"]["payoff"]
                .as_table_mut()
                .unwrap()
                .insert(key.into(), value)
                .is_none()
        );
        assert!(parse(&v).err().unwrap().to_string().contains(key));
    }
    let settings = fixture::checked();
    let mut c =
        serde_json::to_value(&settings.drama().unwrap().characterizations().candidates[0]).unwrap();
    c.as_object_mut().unwrap().remove("activation").unwrap();
    assert!(
        serde_json::from_value::<Candidate>(c.clone())
            .unwrap_err()
            .to_string()
            .contains("activation")
    );
    c["activation"] = serde_json::json!("maybe");
    assert!(
        serde_json::from_value::<Candidate>(c.clone())
            .unwrap_err()
            .to_string()
            .contains("maybe")
    );
    c["activation"] = serde_json::json!("proactive");
    assert_eq!(
        serde_json::from_value::<Candidate>(c).unwrap().activation,
        Activation::Proactive
    );
}
