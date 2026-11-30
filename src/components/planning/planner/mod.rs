use crate::components::planning::output::WorldPlanningUpdate;
// Parallel v16 background authorship and committed narrative recognition.
use crate::Error;
use crate::Result;
use crate::components::error::Error as ComponentError;
use crate::components::planning::tasks::EventsResult;
use crate::components::planning::tasks::InputConstraintsResult;
use crate::components::planning::tasks::InteractionResult;
use crate::components::planning::tasks::PersonaResult;
use crate::components::planning::tasks::PlanningRequest;
use crate::components::planning::tasks::PlanningTask;
use crate::components::planning::tasks::RecognitionResult;
use nekos_inference::types::StructuredRequest;
mod assembly;
mod products;
mod session;
pub use assembly::{
    Background, BackgroundChecked, Recognition, RecognitionChecked, RecognitionPending,
    UpdatePending, UpdateReady, WorldUpdate,
};
pub use products::{PlanReview, PlannedWorld, PlanningCommit};
pub use requests::{ReadySetup, SetupGenerationPlan};
pub use session::WorldPlanningSession;
pub(crate) mod requests;

fn invalid(message: &str) -> Error {
    ComponentError::InvalidModelOutput(format!("world planning: {message}")).into()
}

pub(in crate::components::planning) use assembly::PreparedAdvance;
