//! Committed v16 state. Older sessions are preserved but require a new session to run.
use crate::components::error::Error;
use crate::components::error::Result;
mod migrate;

use crate::components::turns::time::timestamp;
use serde::{Deserialize, Serialize};
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct WorldState {
    pub version: u32,
    pub through_time: Option<String>,
    pub observed_through_turn_id: Option<String>,
    pub background: crate::components::planning::background::BackgroundState,
    pub drama: Option<crate::components::planning::drama::DramaState>,
}
impl Default for WorldState {
    fn default() -> Self {
        Self {
            version: 16,
            through_time: None,
            observed_through_turn_id: None,
            background: crate::components::planning::background::BackgroundState::default(),
            drama: Some(crate::components::planning::drama::DramaState::default()),
        }
    }
}
impl WorldState {
    pub fn decode(raw: &str) -> Result<Self> {
        let value: serde_json::Value = serde_json::from_str(raw)?;
        if value["version"] != 16 || !value["background"].is_object() {
            return Err(Error::IncompatibleWorldState);
        }
        let state: Self = serde_json::from_value(migrate::normalize(value))?;
        if let Some(t) = &state.through_time {
            timestamp(t)?;
        }
        Ok(state)
    }
}
