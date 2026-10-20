//! Committed v16 state. Older sessions are preserved but require a new session to run.
use crate::domain::{Error, Result};
mod migrate;

use serde::{Deserialize, Serialize};
use time::{OffsetDateTime, format_description::well_known::Rfc3339};
pub fn timestamp(value: &str) -> Result<OffsetDateTime> {
    OffsetDateTime::parse(value, &Rfc3339)
        .map_err(|_| Error::InvalidModelOutput("time must be an RFC3339 timestamp".into()))
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct WorldState {
    pub version: u32,
    pub through_time: Option<String>,
    pub observed_through_turn_id: Option<String>,
    pub background: crate::domain::background::BackgroundState,
    pub drama: Option<crate::domain::drama::InterventionState>,
}
impl Default for WorldState {
    fn default() -> Self {
        Self {
            version: 16,
            through_time: None,
            observed_through_turn_id: None,
            background: crate::domain::background::BackgroundState::default(),
            drama: Some(crate::domain::drama::InterventionState::default()),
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
