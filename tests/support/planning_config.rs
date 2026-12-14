//! One independent planning scene shared by component and planning integration tests.
use nekos::components::planning::config::{CheckedPlanningConfig, file::PlanningConfigFile};
use std::path::Path;

pub const SOURCE: &str = include_str!("../fixtures/config/planning.toml");

pub fn base() -> &'static Path {
    Path::new(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/config"
    ))
}

pub fn checked() -> CheckedPlanningConfig {
    static CONFIG: std::sync::OnceLock<CheckedPlanningConfig> = std::sync::OnceLock::new();
    CONFIG
        .get_or_init(|| {
            PlanningConfigFile::parse(SOURCE)
                .unwrap()
                .resolve_checked(base())
                .unwrap()
                .expect("fixture enables planning")
        })
        .clone()
}
