//! Persistent Planning component state: background facts, recognition progress, and
//! dramatic proposals/control state. This is not a complete world-fact database.
//! v26 is current; v16 through v25 migrate only at this stored-document boundary.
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
            version: Self::VERSION,
            through_time: None,
            observed_through_turn_id: None,
            background: crate::components::planning::background::BackgroundState::default(),
            drama: Some(crate::components::planning::drama::DramaState::default()),
            relationships: crate::components::planning::relationship::State::default(),
        }
    }
}
impl PlanningState {
    pub const VERSION: u32 = 26;
    pub const MIN_COMPATIBLE_VERSION: u32 = 16;

    pub fn decode(raw: &str) -> Result<Self> {
        Self::decode_at(raw, None)
    }

    pub(crate) fn decode_at(raw: &str, committed_turn: Option<usize>) -> Result<Self> {
        let value: serde_json::Value = serde_json::from_str(raw)?;
        let supported = u64::from(Self::MIN_COMPATIBLE_VERSION)..=u64::from(Self::VERSION);
        if !value["version"]
            .as_u64()
            .is_some_and(|v| supported.contains(&v))
            || !value["background"].is_object()
        {
            return Err(Error::IncompatiblePlanningState);
        }
        let value = if value["version"] == 16 {
            migrate::migrate_v16_to_v17(value, committed_turn)?
        } else {
            value
        };
        let value = if value["version"] == 17 {
            migrate::migrate_v17_to_v18(value, committed_turn)?
        } else {
            value
        };
        let value = if value["version"] == 18 {
            migrate::migrate_v18_to_v19(value, committed_turn)?
        } else {
            value
        };
        let value = if value["version"] == 19 {
            migrate::migrate_v19_to_v20(value)
        } else {
            value
        };
        let value = if value["version"] == 20 {
            migrate::migrate_v20_to_v21(value)?
        } else {
            value
        };
        let value = if value["version"] == 21 {
            migrate::migrate_v21_to_v22(value)?
        } else {
            value
        };
        let value = if value["version"] == 22 {
            migrate::migrate_v22_to_v23(value)?
        } else {
            value
        };
        let value = if value["version"] == 23 {
            migrate::migrate_v23_to_v24(value)?
        } else {
            value
        };
        let value = if value["version"] == 24 {
            migrate::migrate_v24_to_v25(value)?
        } else {
            value
        };
        let value = if value["version"] == 25 {
            migrate::migrate_v25_to_v26(value)?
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
