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
/// Build from an explicit business payload. Scheduling and world changes remain with the caller.
pub fn designer_request(
    phase: DesignerPhase,
    config: &DesignerConfig,
    mut payload: Value,
) -> Result<StructuredRequest> {
    #[derive(Deserialize)]
    struct Player {
        player_character: String,
    }
    let config = phase.settings(config);
    let player: Player = serde_json::from_value(payload.clone())?;
    payload["phase"] = phase.label().into();
    payload["candidate_count"] = config.candidate_count.into();
    Ok(StructuredRequest {
        logical_context: None,
        name: format!("drama_{}", phase.label()),
        instructions: render_player_character(&config.instructions, &player.player_character),
        developer_instructions: String::new(),
        input: serde_json::to_string(&payload)?.into(),
        schema: match phase {
            DesignerPhase::Setups => serde_json::to_value(schemars::schema_for!(HookProposals))?,
            _ => serde_json::to_value(schemars::schema_for!(Openings))?,
        },
        options: CallOptions {
            ..Default::default()
        },
    })
}
#[derive(Debug, Deserialize)]
pub struct OpeningConstraints {
    pub foreground: Vec<String>,
    pub required: Vec<String>,
    pub counterparts: Vec<String>,
}
impl OpeningConstraints {
    pub fn from_payload(phase: DesignerPhase, payload: &Value) -> Result<Self> {
        #[derive(Deserialize)]
        struct Input {
            foreground: Vec<String>,
        }
        #[derive(Deserialize)]
        struct Task {
            episode: Episode,
        }
        #[derive(Deserialize)]
        struct Episode {
            selections: Vec<Selection>,
        }
        #[derive(Deserialize)]
        struct Selection {
            actor: String,
            realization: Realization,
        }
        let input: Input = serde_json::from_value(payload.clone())?;
        let mut required = vec![];
        let mut counterparts = vec![];
        if matches!(phase, DesignerPhase::Opening) {
            let task: Task = serde_json::from_value(payload["task"].clone())?;
            for selection in task
                .episode
                .selections
                .into_iter()
                .filter(|s| s.realization.scale == Scale::MultiBeat)
            {
                required.push(selection.actor);
                if selection.realization.required
                    && let Some(actor) = selection.realization.counterpart
                {
                    counterparts.push(actor);
                }
            }
        }
        Ok(Self {
            foreground: input.foreground,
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
    request: &StructuredRequest,
    raw: Value,
) -> Result<Value> {
    #[derive(Deserialize)]
    struct Count {
        candidate_count: usize,
    }
    jsonschema::validate(&request.schema, &raw)
        .map_err(|e| DomainError::InvalidModelOutput(e.to_string()))?;
    let payload: Value = serde_json::from_str(&request.input.text())?;
    let count: Count = serde_json::from_value(payload.clone())?;
    match phase {
        DesignerPhase::Opening | DesignerPhase::Payoff => {
            let result: Openings = serde_json::from_value(raw)?;
            let constraints = OpeningConstraints::from_payload(phase, &payload)?;
            Ok(
                serde_json::json!({"valid_indices":valid_opening_indices(if matches!(phase, DesignerPhase::Opening) { OpeningMode::Opening } else { OpeningMode::Payoff }, &result, &constraints, count.candidate_count)?}),
            )
        }
        DesignerPhase::Setups => {
            #[derive(Deserialize)]
            struct Committed {
                turn: usize,
                narrative: String,
            }
            #[derive(Deserialize)]
            struct Input {
                task: Vec<ActualEvent>,
                committed_turns: Vec<Committed>,
            }
            let input: Input = serde_json::from_value(payload)?;
            let committed: Vec<_> = input
                .committed_turns
                .into_iter()
                .map(|t| (t.turn, t.narrative))
                .collect();
            let turn = committed.iter().map(|(turn, _)| *turn).max().unwrap_or(0) + 1;
            let mut state = CreativeState {
                events: input.task,
                ..Default::default()
            };
            state.accept_hooks(
                &serde_json::from_value(raw)?,
                &committed,
                count.candidate_count,
                &request.input.text(),
                turn,
            )?;
            Ok(serde_json::json!({"setup_contract":true,"hooks":state.hooks}))
        }
    }
}
