//! Writer-facing continuation of a joke established in committed prose.
use super::drama::events::ComedyEscalationConfig;
use crate::components::error::{Error, Result};
use serde::Serialize;
use std::borrow::Cow;

#[derive(Serialize)]
pub struct RunningGagBrief<'a> {
    premise: &'a str,
    actors: &'a [String],
    prior_beats: &'a [String],
    next_beat: usize,
    contract: Cow<'a, str>,
}

pub fn running_gag_brief<'a>(
    config: &'a ComedyEscalationConfig,
    premise: &'a str,
    actors: &'a [String],
    prior_beats: &'a [String],
    closing_only: bool,
) -> Result<RunningGagBrief<'a>> {
    let rules = config
        .writer_contracts
        .as_ref()
        .filter(|_| config.enabled)
        .ok_or_else(|| Error::InvalidModelOutput("missing running gag writer contracts".into()))?;
    let next_beat = prior_beats.len() + 1;
    let contract = if closing_only || next_beat >= config.hard_max_beats {
        Cow::Borrowed(rules.closing_only.as_str())
    } else if next_beat >= config.soft_beats {
        Cow::Owned(format!("{}\n{}", rules.advance, rules.soft_limit))
    } else {
        Cow::Borrowed(rules.advance.as_str())
    };
    Ok(RunningGagBrief {
        premise,
        actors,
        prior_beats,
        next_beat,
        contract,
    })
}

#[cfg(test)]
#[path = "designer_tests.rs"]
mod tests;
