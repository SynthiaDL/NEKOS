//! Designer request contracts shared by creative planning and isolated experiments.
use crate::domain::Error as DomainError;
use crate::{
    Result,
    domain::drama::{
        events::{ActualEvent, CreativeState, DesignerConfig, HookProposals, Openings},
        realization::{Realization, Scale},
    },
    inference::types::{CallOptions, StructuredRequest},
    prompt_config::render_player_character,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeSet;

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DesignerPhase {
    Opening,
    Setups,
    Payoff,
}
impl DesignerPhase {
    pub fn settings(
        self,
        config: &DesignerConfig,
    ) -> &crate::domain::drama::events::CreativeFunction {
        match self {
            Self::Opening => &config.opening,
            Self::Setups => &config.setups,
            Self::Payoff => &config.payoff,
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Opening => "opening",
            Self::Setups => "setups",
            Self::Payoff => "payoff",
        }
    }
}
/// A generic wire envelope; callers retain typed inputs for semantic validation.
pub fn designer_request<T: Serialize>(
    phase: DesignerPhase,
    config: &DesignerConfig,
    player_character: &str,
    payload: &T,
) -> Result<StructuredRequest> {
    #[derive(Serialize)]
    struct Envelope<'a, T> {
        #[serde(flatten)]
        payload: &'a T,
        phase: &'static str,
        candidate_count: usize,
    }
    let config = phase.settings(config);
    Ok(StructuredRequest {
        logical_context: None,
        name: format!("drama_{}", phase.label()),
        instructions: render_player_character(&config.instructions, player_character),
        developer_instructions: String::new(),
        input: serde_json::to_string(&Envelope {
            payload,
            phase: phase.label(),
            candidate_count: config.candidate_count,
        })?
        .into(),
        schema: match phase {
            DesignerPhase::Setups => serde_json::to_value(schemars::schema_for!(HookProposals))?,
            _ => serde_json::to_value(schemars::schema_for!(Openings))?,
        },
        options: CallOptions::default(),
    })
}
/// Isolated tool input is decoded once, before requests are rendered. Additional reference
/// fields are passed through opaquely; they never select a task or acceptance condition.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DesignerInput {
    pub player_character: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub foreground: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub committed_turns: Option<Vec<DesignerTurn>>,
    pub task: DesignerTask,
    #[serde(rename = "phase", skip_serializing)]
    _phase: Option<String>,
    #[serde(rename = "candidate_count", skip_serializing)]
    _candidate_count: Option<usize>,
    #[serde(flatten)]
    reference: std::collections::BTreeMap<String, Value>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DesignerTurn {
    turn: usize,
    narrative: String,
    #[serde(flatten)]
    reference: std::collections::BTreeMap<String, Value>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(untagged)]
pub enum DesignerTask {
    Opening(OpeningTask),
    Payoff(Box<crate::domain::drama::events::Hook>),
    Setups(Vec<ActualEvent>),
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OpeningTask {
    episode: OpeningEpisode,
    #[serde(flatten)]
    reference: std::collections::BTreeMap<String, Value>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
struct OpeningEpisode {
    selections: Vec<OpeningSelection>,
    #[serde(flatten)]
    reference: std::collections::BTreeMap<String, Value>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
struct OpeningSelection {
    actor: String,
    realization: Realization,
    #[serde(flatten)]
    reference: std::collections::BTreeMap<String, Value>,
}
#[derive(Debug)]
pub struct OpeningConstraints {
    pub foreground: Vec<String>,
    pub required: Vec<String>,
    pub counterparts: Vec<String>,
}
impl DesignerInput {
    pub fn validate_phase(&self, phase: DesignerPhase) -> Result<()> {
        if (matches!(phase, DesignerPhase::Setups) && self.committed_turns.is_none())
            || (!matches!(phase, DesignerPhase::Setups) && self.foreground.is_none())
        {
            return Err(DomainError::InvalidModelOutput(
                "designer task is missing its required history or foreground".into(),
            )
            .into());
        }
        if !matches!(
            (phase, &self.task),
            (DesignerPhase::Opening, DesignerTask::Opening(_))
                | (DesignerPhase::Payoff, DesignerTask::Payoff(_))
                | (DesignerPhase::Setups, DesignerTask::Setups(_))
        ) {
            return Err(DomainError::InvalidModelOutput(
                "designer phase does not match typed task".into(),
            )
            .into());
        }
        Ok(())
    }
    pub fn opening_constraints(&self, phase: DesignerPhase) -> Result<OpeningConstraints> {
        self.validate_phase(phase)?;
        let mut required = Vec::new();
        let mut counterparts = Vec::new();
        if let DesignerTask::Opening(task) = &self.task {
            for s in task
                .episode
                .selections
                .iter()
                .filter(|s| s.realization.scale == Scale::MultiBeat)
            {
                required.push(s.actor.clone());
                if s.realization.required
                    && let Some(actor) = &s.realization.counterpart
                {
                    counterparts.push(actor.clone());
                }
            }
        }
        Ok(OpeningConstraints {
            foreground: self.foreground.clone().ok_or_else(|| {
                DomainError::InvalidModelOutput("opening requires foreground".into())
            })?,
            required,
            counterparts,
        })
    }
}
#[derive(Clone, Copy)]
pub enum OpeningMode {
    Opening,
    Payoff,
}
pub fn valid_opening_indices(
    phase: OpeningMode,
    result: &Openings,
    constraints: &OpeningConstraints,
    count: usize,
) -> Result<Vec<usize>> {
    if !result.candidates.is_empty() && result.candidates.len() != count {
        return Err(DomainError::InvalidModelOutput(
            "return configured candidate count or an empty list".into(),
        )
        .into());
    }
    let mut beginnings = BTreeSet::new();
    Ok(result
        .candidates
        .iter()
        .enumerate()
        .filter(|(_, p)| {
            beginnings.insert(p.beginning.trim())
                && match phase {
                    OpeningMode::Opening => {
                        p.validate(&constraints.foreground, &constraints.required)
                    }
                    OpeningMode::Payoff => p.validate_payoff(&constraints.foreground),
                }
                && constraints
                    .counterparts
                    .iter()
                    .all(|a| p.actors.contains(a))
        })
        .map(|(i, _)| i)
        .collect())
}
/// Validate an isolated response without applying it to a gameplay world.
pub fn validate_designer_output(
    phase: DesignerPhase,
    input: &DesignerInput,
    candidate_count: usize,
    request: &StructuredRequest,
    raw: Value,
) -> Result<Value> {
    input.validate_phase(phase)?;
    jsonschema::validate(&request.schema, &raw)
        .map_err(|e| DomainError::InvalidModelOutput(e.to_string()))?;
    match phase {
        DesignerPhase::Opening | DesignerPhase::Payoff => {
            let result: Openings = serde_json::from_value(raw)?;
            let constraints = input.opening_constraints(phase)?;
            Ok(
                serde_json::json!({"valid_indices":valid_opening_indices(if matches!(phase, DesignerPhase::Opening) { OpeningMode::Opening } else { OpeningMode::Payoff }, &result, &constraints, candidate_count)?}),
            )
        }
        DesignerPhase::Setups => {
            let DesignerTask::Setups(events) = &input.task else {
                unreachable!("validated phase")
            };
            let committed: Vec<_> = input
                .committed_turns
                .as_ref()
                .expect("validated setup history")
                .iter()
                .map(|t| (t.turn, t.narrative.clone()))
                .collect();
            let turn = committed.iter().map(|(turn, _)| *turn).max().unwrap_or(0) + 1;
            let mut state = CreativeState {
                events: events.clone(),
                ..Default::default()
            };
            state.accept_hooks(
                &serde_json::from_value(raw)?,
                &committed,
                candidate_count,
                &serde_json::to_string(input)?,
                turn,
            )?;
            Ok(serde_json::json!({"setup_contract":true,"hooks":state.hooks}))
        }
    }
}
