//! Story state, rules and projections shared by business capabilities.
pub mod background;
pub mod balance;
pub mod characterization;
pub mod drama;
pub mod expression;
pub mod narrative;
pub mod proposal_feedback;
pub mod scene;
pub mod turns;
pub mod voice_monitor;
pub mod world;

pub mod planning;

mod error;
pub use error::{Error, Result};

pub mod time;
