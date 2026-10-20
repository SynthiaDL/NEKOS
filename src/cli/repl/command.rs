//! Decode terminal input once, without runtime or presentation dependencies.
use std::path::PathBuf;

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Command {
    Quit,
    New(Option<String>),
    SceneLoad(PathBuf),
    SceneList,
    SessionList,
    SessionLoad(String),
    Export(PathBuf),
    PlayerShow,
    PlayerSet(String),
    Fork(String),
    DebugState,
    DebugWorld,
    DebugDrama(Option<String>),
    DebugContext,
    DebugHistory,
    DebugAttempts,
    DebugAttempt(Option<String>),
    CanonShow,
    CanonLoad(PathBuf),
    CanonSet(String),
    Turn(String),
    Invalid(String),
}

impl Command {
    pub(super) fn parse(input: &str) -> Self {
        match input {
            ":quit" => Self::Quit,
            ":continue" => Self::Turn(String::new()),
            ":new" => Self::New(None),
            ":scene list" => Self::SceneList,
            ":load" => Self::SessionList,
            ":player" => Self::PlayerShow,
            ":debug state" => Self::DebugState,
            ":debug world" => Self::DebugWorld,
            ":debug drama" => Self::DebugDrama(None),
            ":debug context" => Self::DebugContext,
            ":debug history" => Self::DebugHistory,
            ":debug attempts" => Self::DebugAttempts,
            ":debug attempt" => Self::DebugAttempt(None),
            ":canon" => Self::CanonShow,
            _ => Self::parse_with_argument(input),
        }
    }

    fn parse_with_argument(input: &str) -> Self {
        if let Some(value) = input.strip_prefix(":scene load ") {
            Self::SceneLoad(PathBuf::from(value.trim()))
        } else if let Some(value) = input.strip_prefix(":new ") {
            Self::New(Some(value.trim().to_owned()))
        } else if let Some(value) = input.strip_prefix(":load ") {
            Self::SessionLoad(value.trim().to_owned())
        } else if let Some(value) = input.strip_prefix(":export ") {
            if value.trim().is_empty() {
                Self::Invalid(input.to_owned())
            } else {
                Self::Export(PathBuf::from(value.trim()))
            }
        } else if let Some(value) = input.strip_prefix(":player ") {
            Self::PlayerSet(value.trim().to_owned())
        } else if let Some(value) = input.strip_prefix(":fork ") {
            Self::Fork(value.trim().to_owned())
        } else if let Some(value) = input.strip_prefix(":debug drama ") {
            Self::DebugDrama(Some(value.trim().to_owned()))
        } else if let Some(value) = input.strip_prefix(":debug attempt ") {
            Self::DebugAttempt(Some(value.trim().to_owned()))
        } else if let Some(value) = input.strip_prefix(":canon load ") {
            Self::CanonLoad(PathBuf::from(value.trim()))
        } else if let Some(value) = input.strip_prefix(":canon ") {
            Self::CanonSet(value.trim().to_owned())
        } else if input.starts_with(':') {
            Self::Invalid(input.to_owned())
        } else {
            Self::Turn(input.to_owned())
        }
    }
}
