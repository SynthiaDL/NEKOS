//! Persistent Planning component state: background facts, recognition progress, and
//! dramatic proposals/control state. This is not a complete world-fact database.
//! Only the current persistent format is accepted; historical formats require offline migration.
use crate::components::error::Error;
use crate::components::error::Result;
use crate::components::turns::time::timestamp;
use nekos_contracts::state::Unchecked;
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;

/// Marker proving a `PlanningState` passed storage/entry boundary validation.
///
/// ```compile_fail
/// use nekos::components::planning::state::PlanningStateChecked;
/// let _ = PlanningStateChecked { _private: () };
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PlanningStateChecked {
    _private: (),
}

/// Persistent planning state with typestate tracking boundary validation.
///
/// ```compile_fail
/// use nekos::components::planning::state::CheckedPlanningState;
/// fn deserialize_checked(raw: &str) -> serde_json::Result<CheckedPlanningState> {
///     serde_json::from_str(raw)
/// }
/// ```
///
/// ```compile_fail
/// use nekos::components::planning::state::CheckedPlanningState;
/// fn mutate_checked(state: &mut CheckedPlanningState) {
///     state.version = 0;
/// }
/// ```
///
/// ```compile_fail
/// use nekos::components::planning::persistence::planning_document;
/// use nekos::components::planning::state::{PlanningState, StoredPlanningState};
/// let unchecked = StoredPlanningState::new(PlanningState::default());
/// let _ = planning_document(&unchecked);
/// ```
///
/// ```compile_fail
/// use nekos::components::context::StoryContext;
/// use nekos::components::planning::WorldPlanningSession;
/// use nekos::components::planning::config::CheckedPlanningConfig;
/// use nekos::components::planning::state::{PlanningState, StoredPlanningState};
/// fn open<'cfg>(settings: &'cfg CheckedPlanningConfig, context: StoryContext) {
///     let unchecked = StoredPlanningState::new(PlanningState::default());
///     let _ = WorldPlanningSession::new(unchecked, settings, context, String::new(), String::new());
/// }
/// ```
#[derive(Debug, Clone, PartialEq)]
pub struct StoredPlanningState<State = Unchecked> {
    state: PlanningState,
    state_tag: State,
}

pub type CheckedPlanningState = StoredPlanningState<PlanningStateChecked>;

impl StoredPlanningState {
    pub fn new(state: PlanningState) -> Self {
        Self {
            state,
            state_tag: Unchecked,
        }
    }

    pub fn decode(raw: &str) -> Result<CheckedPlanningState> {
        let value: serde_json::Value =
            serde_json::from_str(raw).map_err(Error::InvalidStoredPlanningState)?;
        if value["version"].as_u64() != Some(u64::from(PlanningState::VERSION))
            || !value["background"].is_object()
        {
            return Err(Error::IncompatiblePlanningState);
        }
        let state: PlanningState =
            serde_json::from_value(value).map_err(Error::InvalidStoredPlanningState)?;
        Self::new(state).check()
    }

    pub fn check(self) -> Result<CheckedPlanningState> {
        if self.state.version != PlanningState::VERSION {
            return Err(Error::IncompatiblePlanningState);
        }
        if let Some(t) = &self.state.through_time {
            timestamp(t)?;
        }
        crate::components::planning::background::check_decoded_actors(
            &self.state.background.actors,
        )?;
        Ok(StoredPlanningState {
            state: self.state,
            state_tag: PlanningStateChecked { _private: () },
        })
    }
}

impl StoredPlanningState<PlanningStateChecked> {
    pub fn initial() -> Self {
        Self {
            state: PlanningState::default(),
            state_tag: PlanningStateChecked { _private: () },
        }
    }

    pub fn as_state(&self) -> &PlanningState {
        &self.state
    }

    pub fn into_state(self) -> PlanningState {
        self.state
    }

    pub fn into_unchecked(self) -> StoredPlanningState<Unchecked> {
        StoredPlanningState::new(self.state)
    }

    pub(in crate::components::planning) fn through_time_utc(&self) -> Option<OffsetDateTime> {
        self.state.through_time.as_deref().map(|t| {
            timestamp(t).expect("CheckedPlanningState guarantees valid RFC3339 through_time")
        })
    }
}

impl std::ops::Deref for StoredPlanningState<PlanningStateChecked> {
    type Target = PlanningState;

    fn deref(&self) -> &Self::Target {
        &self.state
    }
}

impl Serialize for StoredPlanningState<PlanningStateChecked> {
    fn serialize<S: serde::Serializer>(
        &self,
        serializer: S,
    ) -> std::result::Result<S::Ok, S::Error> {
        self.state.serialize(serializer)
    }
}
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
    pub const VERSION: u32 = 39;

    pub fn decode(raw: &str) -> Result<CheckedPlanningState> {
        StoredPlanningState::decode(raw)
    }
}

#[cfg(test)]
mod tests {
    use super::{CheckedPlanningState, PlanningState, StoredPlanningState};

    #[test]
    fn current_state_roundtrips_and_historical_versions_require_explicit_migration() {
        let state = PlanningState::default();
        let mut value = serde_json::to_value(&state).unwrap();
        assert_eq!(
            PlanningState::decode(&value.to_string()).unwrap().as_state(),
            &state
        );
        assert_eq!(CheckedPlanningState::initial().as_state(), &state);
        assert_eq!(
            serde_json::to_value(CheckedPlanningState::initial()).unwrap(),
            value
        );
        for version in [16, 18, 26, 27, 28, 29, 30, 31, 32, 33, 34, 35, 36, 37, 38, 40] {
            value["version"] = serde_json::json!(version);
            let error = PlanningState::decode(&value.to_string()).unwrap_err();
            assert!(error.to_string().contains("nekos-storage-migrate"));
        }
        value["version"] = serde_json::json!(PlanningState::VERSION);
        value["drama"]["activities"]["recheck_required"] = serde_json::json!(false);
        assert!(PlanningState::decode(&value.to_string()).is_err());

        // Malformed offscreen timing or legacy actor format is rejected at decode/check boundary.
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
        let bad_actor_state: PlanningState = serde_json::from_value(bad_actors.clone()).unwrap();
        assert!(StoredPlanningState::new(bad_actor_state).check().is_err());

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

        let bad_version = PlanningState {
            version: PlanningState::VERSION - 1,
            ..PlanningState::default()
        };
        assert!(StoredPlanningState::new(bad_version).check().is_err());

        let bad_time = PlanningState {
            through_time: Some("not-rfc3339".into()),
            ..PlanningState::default()
        };
        assert!(StoredPlanningState::new(bad_time).check().is_err());

        let checked = CheckedPlanningState::initial();
        let rechecked = checked.clone().into_unchecked().check().unwrap();
        assert_eq!(rechecked, checked);
        assert_eq!(rechecked.into_state(), state);
    }
}
