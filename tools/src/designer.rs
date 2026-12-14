//! Isolated escalation replay. The scenario supplies facts, never the allowed decisions.
use nekos::Result;
use nekos::components::error::Error as ComponentError;
use nekos::components::planning::PlanningTask;
use nekos::components::planning::designer::{
    ComedyEscalationOutput, EscalationDecision, allowed_escalation_decisions,
};
use nekos::components::planning::drama::events::ComedyEscalationConfig;
use nekos::components::prompt::render_player_character;
use nekos_contracts::state::Unchecked;
use nekos_inference::types::{CallOptions, SchemaChecked, SchemaValue, StructuredRequest};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::BTreeSet;

/// Only the checked fixture can produce a model request or interpret its answer.
///
/// ```compile_fail
/// use nekos_tools::designer::EscalationInput;
/// let input: EscalationInput = serde_json::from_str("{}").unwrap();
/// input.request();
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
    instructions: String,
    next_beat: usize,
    past_soft_horizon: bool,
    allowed_decisions: Vec<EscalationDecision>,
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
        let (allowed_decisions, past_soft_horizon) = allowed_escalation_decisions(
            next_beat,
            config.soft_beats,
            config.hard_max_beats,
            &s.current_input,
        );
        Ok(EscalationInput {
            state: Checked {
                instructions: render_player_character(&config.instructions, &s.player_character),
                next_beat,
                past_soft_horizon,
                allowed_decisions,
            },
            scenario: s,
        })
    }
}

impl EscalationInput<Checked> {
    pub fn request(&self) -> Result<StructuredRequest> {
        let s = &self.scenario;
        let input = json!({
            "scene": s.scene,
            "committed_turns": s.committed_turns,
            "foreground": s.foreground,
            "current_time": s.current_time,
            "current_input": s.current_input,
            "task": {
                "premise": s.task.premise,
                "actors": s.task.actors,
                "prior_beats": s.task.prior_beats,
                "next_beat": self.state.next_beat,
                "allowed_decisions": self.state.allowed_decisions,
                "past_soft_horizon": self.state.past_soft_horizon,
            }
        });
        Ok(StructuredRequest {
            logical_context: None,
            name: PlanningTask::ComedyEscalation.label().into(),
            instructions: self.state.instructions.clone(),
            input: serde_json::to_string(&input)?.into(),
            schema: ComedyEscalationOutput::schema()?,
            options: CallOptions::default(),
        })
    }

    pub fn check_output(&self, raw: SchemaValue<SchemaChecked>) -> Result<EscalationDecision> {
        let checked = raw.decode::<ComedyEscalationOutput>()?.check(
            &self.state.allowed_decisions,
            &self.scenario.foreground,
            &self.scenario.player_character,
        )?;
        Ok(checked.decision())
    }
}

#[cfg(test)]
#[path = "designer_tests.rs"]
mod tests;
