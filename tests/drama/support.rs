use nekos::domain::drama::{
    DramaConfig, Eligibility,
    events::{ActualEvent, Citation, EventStatus},
};

pub(super) fn catalog() -> DramaConfig {
    nekos::prompt_config::BehaviorConfig::load(std::path::Path::new("prompts.toml"))
        .unwrap()
        .drama_designer
        .unwrap()
        .into_data()
        .into()
}

pub(super) fn eligible(name: &str, available: bool) -> Eligibility {
    Eligibility {
        actor: name.into(),
        available,
        exclusions: vec![],
        active_facets: vec![],
        present: false,
    }
}

pub(super) fn citation(turn: usize) -> Citation {
    Citation { turn }
}

pub(super) fn event(status: EventStatus) -> ActualEvent {
    ActualEvent {
        id: "actual-1".into(),
        source_direction: None,
        actors: vec!["a".into()],
        cause: "found a ball".into(),
        matter: "retrieve the ball".into(),
        changes: vec![],
        unresolved: if status == EventStatus::Active {
            vec!["retrieve".into()]
        } else {
            vec![]
        },
        player_dependency: None,
        status,
        evidence: vec![citation(1)],
    }
}
