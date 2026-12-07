//! Tentative planning capabilities. Workflows own scheduling and diagnostic persistence.
pub mod config;
pub(crate) mod creative;
mod identity;
pub mod output;
pub mod persistence;
mod planner;
pub(crate) mod prepared;
pub mod recognition;
mod tasks;
pub use output::{OptionsWorldView, RepetitionView, ReviewView, WriterContracts, WritingView};
pub use planner::{
    Background, BackgroundChecked, PlanReview, PlannedWorld, PlanningCommit, ReadySetup,
    Recognition, RecognitionChecked, RecognitionPending, SetupGenerationPlan, UpdatePending,
    UpdateReady, WorldPlanningSession, WorldUpdate,
};
pub use recognition::{
    CharacterizationTemplate, DrawCharacterizations, DrawChecked, DrawVerdicts,
    OfferedVerdictsChecked,
};
pub use tasks::{
    CharacterizationsResult, EventsResult, InputConstraintsResult, InteractionResult,
    PersonaResult, PlanningRequest, PlanningTask, RecognitionResult, RelationshipEvidence,
    RelationshipOpportunity, RelationshipRealization, RelationshipsResult,
};

pub mod designer;

pub mod background;
pub mod characterization;
pub mod drama;
pub mod proposals;
pub mod relationship;
pub mod state;
mod task;

pub use drama::{CastSizeWeights, ConfigChecked, DramaConfig};
pub use proposals::RejectionRecord;
