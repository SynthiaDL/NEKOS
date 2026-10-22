use crate::components::planning::output::WorldPlanningUpdate;
// Parallel v16 background authorship and committed narrative recognition.
use crate::Error;
use crate::Result;
use crate::components::error::Error as ComponentError;
use crate::components::planning::tasks::EventsResult;
use crate::components::planning::tasks::InteractionResult;
use crate::components::planning::tasks::MetricsResult;
use crate::components::planning::tasks::PersonaResult;
use crate::components::planning::tasks::PlanningRequest;
use crate::components::planning::tasks::PlanningTask;
use crate::components::planning::tasks::RecognitionResult;
use crate::inference::types::StructuredRequest;
mod assembly;
pub use assembly::{
    Background, BackgroundChecked, PlanReview, PlannedWorld, PlanningCommit, Recognition,
    RecognitionChecked, RecognitionPending, UpdatePending, UpdateReady, WorldPlanningSession,
    WorldUpdate,
};
pub(crate) mod requests;

fn invalid(message: &str) -> Error {
    ComponentError::InvalidModelOutput(format!("world planning: {message}")).into()
}

pub(in crate::components::planning) use assembly::PreparedAdvance;
