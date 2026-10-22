//! Components own business models, rules, configuration and execution behind explicit contracts.
//! Workflows compose their operations and retain scheduling and gameplay commit boundaries.
pub mod context;
pub mod error;
pub mod expression_frequency;
pub mod expression_style;
pub mod persistence;
pub mod planning;
pub mod prompt;
pub mod review;
pub mod scenes;
pub mod sessions;
pub mod turns;
pub mod writing;
