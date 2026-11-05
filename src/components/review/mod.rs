//! Review business inputs, model operations and acceptance rules.
//! No workflow, attempt persistence or gameplay commit dependencies.
mod audit_id;
pub use audit_id::AuditId;

pub(crate) mod auditing;
pub mod config;
pub(crate) mod feedback;
pub(crate) mod protocol;
pub(crate) mod requirements;
pub(crate) mod verification;

pub mod client;
pub mod inputs;
pub mod types;
pub(crate) mod wire;

pub mod requests;

pub mod repetition;
