use nekos::components::planning::drama::DramaConfig;
use nekos::components::planning::drama::Eligibility;
use nekos::components::planning::drama::events::Citation;

pub(super) fn catalog() -> DramaConfig {
    let runtime_fixture = crate::common::RuntimeFixture::new();
    crate::common::load_config(std::path::Path::new("runtime.toml"), &runtime_fixture)
        .unwrap()
        .drama_designer
        .unwrap()
        .into_unchecked()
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
