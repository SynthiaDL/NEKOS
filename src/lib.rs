//! Narrative workflows, business capabilities and infrastructure.
pub mod components;
pub mod config;
pub mod contracts;
pub mod domain;
pub mod error;
pub mod inference;
pub mod orchestrator;
pub mod prompt_config;
pub mod repository;
pub mod storage;

pub use error::{Error, Result};
