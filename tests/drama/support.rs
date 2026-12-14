pub(super) use crate::planning_test_support::drama_config as catalog;
use nekos::components::planning::drama::Eligibility;
use nekos::components::planning::drama::events::Citation;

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
