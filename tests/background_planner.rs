//! Background planning and structured recognition contracts.
#[path = "background_planner/authority.rs"]
mod authority;
#[path = "background_planner/contracts.rs"]
mod contracts;
#[path = "support/planning_config.rs"]
mod fixture;
#[path = "background_planner/lifecycle.rs"]
mod lifecycle;
#[path = "background_planner/recognition.rs"]
mod recognition;
#[path = "background_planner/regressions.rs"]
mod regressions;
#[path = "background_planner/support.rs"]
mod support;

#[path = "support/typestate.rs"]
mod typestate;
