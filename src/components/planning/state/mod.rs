//! Persistent Planning component state: background facts, recognition progress, and
//! dramatic proposals/control state. This is not a complete world-fact database.
//! Only the current persistent format is accepted; historical formats require offline migration.
use crate::components::error::Error;
use crate::components::error::Result;

use crate::components::turns::time::timestamp;
use serde::{Deserialize, Serialize};
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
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
    pub const VERSION: u32 = 36;

    pub fn decode(raw: &str) -> Result<Self> {
        let value: serde_json::Value =
            serde_json::from_str(raw).map_err(Error::InvalidStoredPlanningState)?;
        if value["version"].as_u64() != Some(u64::from(Self::VERSION))
            || !value["background"].is_object()
        {
            return Err(Error::IncompatiblePlanningState);
        }
        let state: Self =
            serde_json::from_value(value).map_err(Error::InvalidStoredPlanningState)?;
        if let Some(t) = &state.through_time {
            timestamp(t)?;
        }
        crate::components::planning::background::check_decoded_actors(&state.background.actors)?;
        Ok(state)
    }
}

#[cfg(test)]
mod tests {
    use super::PlanningState;

    #[test]
    fn current_state_roundtrips_and_historical_versions_require_explicit_migration() {
        let state = PlanningState::default();
        let mut value = serde_json::to_value(&state).unwrap();
        assert_eq!(PlanningState::decode(&value.to_string()).unwrap(), state);
        for version in [16, 18, 26, 27, 28, 29, 30, 31, 32, 33, 34, 35, 37] {
            value["version"] = serde_json::json!(version);
            let error = PlanningState::decode(&value.to_string()).unwrap_err();
            assert!(error.to_string().contains("nekos-storage-migrate"));
        }
        value["version"] = serde_json::json!(PlanningState::VERSION);
        value["drama"]["activities"]["recheck_required"] = serde_json::json!(false);
        assert!(PlanningState::decode(&value.to_string()).is_err());

        // Malformed offscreen timing or legacy actor format is rejected at decode boundary.
        let mut bad_actors = serde_json::to_value(&state).unwrap();
        bad_actors["background"]["actors"] = serde_json::json!({
            "b": {
                "location": "卧室",
                "action": "睡觉",
                "offscreen_since": "2026-10-01T08:10:00Z",
                "updated_at": "2026-10-01T08:05:00Z",
                "prior_updates": []
            }
        });
        assert!(PlanningState::decode(&bad_actors.to_string()).is_err());

        bad_actors["background"]["actors"] = serde_json::json!({
            "b": {
                "location": "卧室",
                "action": "睡觉",
                "offscreen_since": "2026-10-01T08:00:00Z",
                "updated_at": "2026-10-01T08:10:00Z",
                "prior_updates": [{"at": "2026-10-01T08:15:00Z", "location": "客厅", "action": "喝茶"}]
            }
        });
        assert!(PlanningState::decode(&bad_actors.to_string()).is_err());

        bad_actors["background"]["actors"] = serde_json::json!({
            "b": {
                "actor": "b",
                "location": "卧室",
                "action": "睡觉"
            }
        });
        assert!(PlanningState::decode(&bad_actors.to_string()).is_err());
    }
}
