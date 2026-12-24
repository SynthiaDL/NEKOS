//! Narrative workflows, business capabilities and configuration.
pub mod components;
pub mod config;
pub mod error;
pub mod orchestrator;

pub use error::{Error, Result};

#[cfg(test)]
extern crate self as nekos;
#[cfg(test)]
#[path = "../tests/support/planning.rs"]
mod planning_test_support;

#[cfg(test)]
#[path = "../tests/support/catalog.rs"]
mod catalog_fixture;
