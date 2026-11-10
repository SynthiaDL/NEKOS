//! Persistent Planning component state: background facts, recognition progress, and
//! dramatic proposals/control state. This is not a complete world-fact database.
//! v20 is current; v16/v17/v18/v19 migrate only at this stored-document boundary.
use crate::components::error::Error;
use crate::components::error::Result;
mod migrate;

use crate::components::turns::time::timestamp;
use serde::{Deserialize, Serialize};
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct PlanningState {
    pub version: u32,
    pub through_time: Option<String>,
    pub observed_through_turn_id: Option<String>,
    pub background: crate::components::planning::background::BackgroundState,
    pub drama: Option<crate::components::planning::drama::DramaState>,
    pub relationships: crate::components::planning::relationship::State,
}
impl Default for PlanningState {
    fn default() -> Self {
        Self {
            version: 20,
            through_time: None,
            observed_through_turn_id: None,
            background: crate::components::planning::background::BackgroundState::default(),
            drama: Some(crate::components::planning::drama::DramaState::default()),
            relationships: crate::components::planning::relationship::State::default(),
        }
    }
}
impl PlanningState {
    pub fn decode(raw: &str) -> Result<Self> {
        Self::decode_at(raw, None)
    }

    pub(crate) fn decode_at(raw: &str, committed_turn: Option<usize>) -> Result<Self> {
        let value: serde_json::Value = serde_json::from_str(raw)?;
        if !matches!(value["version"].as_u64(), Some(16..=20)) || !value["background"].is_object() {
            return Err(Error::IncompatiblePlanningState);
        }
        let value = if value["version"] == 16 {
            migrate::to_current(value, committed_turn)?
        } else {
            value
        };
        let value = if value["version"] == 17 {
            migrate::relationships_to_current(value, committed_turn)?
        } else {
            value
        };
        let value = if value["version"] == 18 {
            migrate::activity_protection_to_current(value, committed_turn)?
        } else {
            value
        };
        let value = if value["version"] == 19 {
            migrate::remove_metrics(value)
        } else {
            value
        };
        let state: Self = serde_json::from_value(value)?;
        if let Some(t) = &state.through_time {
            timestamp(t)?;
        }
        Ok(state)
    }
}
