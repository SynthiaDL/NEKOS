//! Input state shared by contract-specific typestate transitions.
//!
//! Checked configurations are immutable, and cannot repeat the unchecked transition:
//! ```compile_fail
//! use nekos::components::planning::drama::{DramaConfig, ConfigChecked};
//! fn change(mut config: DramaConfig<ConfigChecked>) { config.enabled = false; }
//! ```
//! ```compile_fail
//! use nekos::components::planning::drama::{DramaConfig, ConfigChecked};
//! fn recheck(config: DramaConfig<ConfigChecked>) { config.check(&[]); }
//! ```
//! A wire document must enter the unchecked state before its envelope can be trusted:
//! ```compile_fail
//! use nekos::contracts::persistence::Document;
//! let document: Document = serde_json::from_str(r#"{"kind":"world","version":1,"payload":null}"#).unwrap();
//! ```
//! Application and transport construction require their respective ready states:
//! ```compile_fail
//! use nekos::components::planning::{WorldUpdate, WorldPlanningSession};
//! fn apply(raw: WorldUpdate, planner: &mut WorldPlanningSession) { raw.apply(planner); }
//! ```
//! ```compile_fail
//! use nekos::config::ClientConfig;
//! fn build(raw: ClientConfig) { raw.build_structured(None); }
//! ```

/// External data has no validation guarantee until its owning contract checks it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Unchecked;
