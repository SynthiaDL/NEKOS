//! Tentative planning capabilities. Workflows own scheduling and diagnostic persistence.
pub(crate) mod creative;
pub(crate) mod prepared;
pub(crate) mod recognition;
pub mod tasks;
#[derive(Default)]
pub(crate) struct PlannedWorld {
    pub(crate) snapshot: Option<crate::world::WorldState>,
    pub(crate) inputs: Option<crate::model_input::WorldInputs>,
}
