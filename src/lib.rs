//! Narrative workflows, business capabilities and infrastructure.
pub mod components;
pub mod config;
pub mod contracts;
pub mod error;
pub mod inference;
pub mod orchestrator;
pub mod storage;

pub use error::{Error, Result};

#[cfg(test)]
extern crate self as nekos;
#[cfg(test)]
#[path = "../tests/support/planning.rs"]
mod planning_test_support;
