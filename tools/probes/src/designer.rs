//! Offline export of the writer continuation for a committed joke.
use nekos::Result;
use nekos::components::error::Error as ComponentError;
use nekos::components::planning::designer::running_gag_brief;
use nekos::components::planning::drama::events::ComedyEscalationConfig;
use nekos::components::planning::drama::events::ContinuationMode;
use nekos_contracts::state::Unchecked;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::BTreeSet;

/// Only a checked fixture can expose the continuation to the writer.
///
/// ```compile_fail
/// use nekos_tools::designer::EscalationInput;
/// let input: EscalationInput = serde_json::from_str("{}").unwrap();
/// input.export();
/// ```
/// ```compile_fail
/// use nekos_tools::designer::{EscalationInput, Checked};
/// let input: EscalationInput<Checked> = serde_json::from_str("{}").unwrap();
/// ```
#[derive(Debug)]
pub struct EscalationInput<State = Unchecked> {
    scenario: Scenario,
    state: State,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Scenario {
    player_character: String,
    foreground: Vec<String>,
    scene: String,
    committed_turns: Vec<CommittedTurn>,
    current_time: String,
    current_input: String,
    task: Gag,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct CommittedTurn {
    turn: usize,
    user: String,
    narrative: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Gag {
    premise: String,
    actors: Vec<String>,
    prior_beats: Vec<String>,
}

#[derive(Debug)]
pub struct Checked {
    brief: serde_json::Value,
}

impl<'de> Deserialize<'de> for EscalationInput {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        Ok(Self {
            scenario: Scenario::deserialize(d)?,
            state: Unchecked,
        })
    }
}

fn distinct_names(names: &[String]) -> bool {
    let mut seen = BTreeSet::new();
    names
        .iter()
        .all(|name| !name.trim().is_empty() && seen.insert(name))
}

impl EscalationInput {
    pub fn check(self, config: &ComedyEscalationConfig) -> Result<EscalationInput<Checked>> {
        let s = self.scenario;
        let invalid = |reason: &str| ComponentError::InvalidModelOutput(reason.into());
        if !config.enabled {
            return Err(invalid("comedy escalation is disabled").into());
        }
        if !distinct_names(&s.foreground)
            || !s.foreground.contains(&s.player_character)
            || !distinct_names(&s.task.actors)
            || s.task.actors.contains(&s.player_character)
            || !s.task.actors.iter().any(|a| s.foreground.contains(a))
        {
            return Err(
                invalid("expected the player and at least one core NPC in foreground").into(),
            );
        }
        if s.task.premise.trim().is_empty()
            || s.task.prior_beats.is_empty()
            || s.task.prior_beats.iter().any(|b| b.trim().is_empty())
            || s.task.prior_beats.len() >= config.hard_max_beats
        {
            return Err(
                invalid("expected an active gag with completed beats below the limit").into(),
            );
        }
        if s.committed_turns.is_empty()
            || s.committed_turns
                .iter()
                .any(|t| t.turn == 0 || t.narrative.trim().is_empty())
            || s.committed_turns
                .windows(2)
                .any(|ts| ts[0].turn >= ts[1].turn)
        {
            return Err(invalid("expected committed turns in increasing order").into());
        }
        time::OffsetDateTime::parse(
            &s.current_time,
            &time::format_description::well_known::Rfc3339,
        )
        .map_err(|_| invalid("invalid current_time"))?;
        let next_beat = s.task.prior_beats.len() + 1;
        let mode = config.continuation_mode(next_beat, &s.current_input);
        let brief = serde_json::to_value(running_gag_brief(
            config,
            &s.task.premise,
            &s.task.actors,
            &s.task.prior_beats,
            mode == ContinuationMode::ClosingOnly,
        )?)?;
        Ok(EscalationInput {
            state: Checked { brief },
            scenario: s,
        })
    }
}

impl EscalationInput<Checked> {
    pub fn export(&self) -> serde_json::Value {
        let s = &self.scenario;
        let foreground: Vec<_> = s
            .foreground
            .iter()
            .filter(|a| **a != s.player_character)
            .collect();
        json!({
            "scene": s.scene,
            "committed_turns": s.committed_turns,
            "current_time": s.current_time,
            "current_input": s.current_input,
            "world": {"foreground": foreground, "running_gag": self.state.brief}
        })
    }
}

#[cfg(test)]
#[path = "designer_tests.rs"]
mod tests;
