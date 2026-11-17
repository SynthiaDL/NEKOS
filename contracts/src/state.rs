//! Input state shared by contract-specific typestate transitions.
//!
//! A wire document must enter the unchecked state before its envelope can be trusted:
//! ```compile_fail
//! use nekos_contracts::persistence::Document;
//! let document: Document = serde_json::from_str(r#"{"kind":"world","version":1,"payload":null}"#).unwrap();
//! ```

/// External data has no validation guarantee until its owning contract checks it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Unchecked;
