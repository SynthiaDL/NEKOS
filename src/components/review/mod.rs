//! Review business inputs, model operations and acceptance rules.
//! No workflow, attempt persistence or gameplay commit dependencies.
mod audit_id;
pub use audit_id::AuditId;

pub(crate) mod auditing;
pub(crate) mod balance;
pub mod config;
pub(crate) mod context;
pub(crate) mod feedback;
pub(crate) mod protocol;
pub(crate) mod requirements;
pub(crate) mod verification;
pub(crate) mod voice;
mod writer_context;
pub(crate) mod writing;

pub mod client;
pub mod inputs;
pub mod types;
pub(crate) mod wire;

pub mod requests;
