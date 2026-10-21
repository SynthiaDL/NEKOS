//! Tentative planning capabilities. Workflows own scheduling and diagnostic persistence.
pub mod config;
pub(crate) mod creative;
pub mod output;
mod planner;
pub(crate) mod prepared;
pub(crate) mod recognition;
mod tasks;
pub(crate) use output::PlannedWorld;
pub use planner::{
    Background, BackgroundChecked, Recognition, RecognitionChecked, RecognitionPending,
    UpdatePending, UpdateReady, WorldPlanningSession, WorldUpdate,
};
pub use tasks::{
    CharacterizationsResult, EventsResult, InteractionResult, MetricsResult, PersonaResult,
    PlanningRequest, PlanningTask, RecognitionResult,
};

pub mod designer;
