//! Isolated designer artifacts and request envelopes; production validation stays in NEKOS.
use nekos::Result;
use nekos::components::error::Error as ComponentError;
use nekos::components::planning::designer::OpeningConstraints;
use nekos::components::planning::drama::events::ComedyOpenings;
use nekos::components::planning::drama::events::CreativePlanningConfig;
use nekos::components::planning::drama::realization::Realization;
use nekos::components::prompt::render_player_character;
use nekos_contracts::state::Unchecked;
use nekos_inference::types::CallOptions;
use nekos_inference::types::StructuredRequest;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// A generic wire envelope; callers retain typed inputs for semantic validation.
pub fn designer_request(
    config: &CreativePlanningConfig,
    payload: &DesignerInput<PhaseChecked>,
) -> Result<StructuredRequest> {
    let config = &config.comedy;
    let mut wire = serde_json::to_value(payload)?;
    let object = wire
        .as_object_mut()
        .expect("designer payload serializes as a JSON object");
    object.remove("player_character");
    object.insert("phase".into(), Value::String("comedy".into()));
    let instructions = format!(
        "{}\n\n## 候选数量上限（candidate_count）\n{}",
        render_player_character(&config.instructions, payload.player_character()),
        config.candidate_count
    );
    Ok(StructuredRequest {
        logical_context: None,
        name: nekos::components::planning::PlanningTask::Comedy
            .label()
            .into(),
        instructions,
        input: serde_json::to_string(&wire)?.into(),
        schema: ComedyOpenings::schema(config.candidate_count)?,
        options: CallOptions::default(),
    })
}
/// Isolated tool input is decoded once, before requests are rendered. Additional reference
/// fields are passed through opaquely; they never select a task or acceptance condition.
/// Only phase-checked inputs expose their validated fields.
///
/// ```compile_fail
/// use nekos_tools::designer::DesignerInput;
/// let input: DesignerInput = serde_json::from_str("{}").unwrap();
/// input.player_character();
/// ```
/// ```compile_fail
/// use nekos_tools::designer::{DesignerInput, PhaseChecked};
/// let input: DesignerInput<PhaseChecked> = serde_json::from_str("{}").unwrap();
/// ```
#[derive(Debug, Clone, Serialize, accessory::Accessors)]
#[access(get, bounds(State: CheckedDesignerState))]
pub struct DesignerInput<State = Unchecked> {
    player_character: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    foreground: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    committed_turns: Option<Vec<DesignerTurn>>,
    #[access(skip)]
    task: ComedyTask,
    #[access(skip)]
    #[serde(flatten)]
    reference: std::collections::BTreeMap<String, Value>,
    #[access(skip)]
    #[serde(skip)]
    state: State,
}
mod checked_state {
    pub trait Sealed {}
    impl Sealed for super::PhaseChecked {}
}
pub trait CheckedDesignerState: checked_state::Sealed {}
impl CheckedDesignerState for PhaseChecked {}
#[derive(Debug, Clone)]
pub struct PhaseChecked {
    constraints: OpeningConstraints,
}
impl<'de> Deserialize<'de> for DesignerInput {
    fn deserialize<D: serde::Deserializer<'de>>(
        deserializer: D,
    ) -> std::result::Result<Self, D::Error> {
        #[derive(Deserialize)]
        struct Wire {
            player_character: String,
            foreground: Option<Vec<String>>,
            committed_turns: Option<Vec<DesignerTurn>>,
            #[serde(rename = "phase")]
            _phase: Option<String>,
            #[serde(rename = "candidate_count")]
            _candidate_count: Option<usize>,
            task: ComedyTask,
            #[serde(flatten)]
            reference: std::collections::BTreeMap<String, Value>,
        }
        let w = Wire::deserialize(deserializer)?;
        Ok(Self {
            player_character: w.player_character,
            foreground: w.foreground,
            committed_turns: w.committed_turns,
            reference: w.reference,
            task: w.task,
            state: Unchecked,
        })
    }
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DesignerTurn {
    turn: usize,
    narrative: String,
    #[serde(flatten)]
    reference: std::collections::BTreeMap<String, Value>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ComedyTask {
    direction_id: String,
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
impl DesignerInput {
    pub fn check(self) -> Result<DesignerInput<PhaseChecked>> {
        let constraints = self.constraints()?;
        Ok(DesignerInput {
            player_character: self.player_character,
            foreground: self.foreground,
            committed_turns: self.committed_turns,
            reference: self.reference,
            task: self.task,
            state: PhaseChecked { constraints },
        })
    }
    fn constraints(&self) -> Result<OpeningConstraints> {
        let mut required = Vec::new();
        let mut counterparts = Vec::new();
        for s in &self.task.selections {
            required.push(s.actor.clone());
            if let Some(actor) = s.realization.required_counterpart() {
                counterparts.push(actor.to_owned());
            }
        }
        Ok(OpeningConstraints {
            foreground: self.foreground.clone().ok_or_else(|| {
                ComponentError::InvalidModelOutput("opening requires foreground".into())
            })?,
            required,
            counterparts,
        })
    }
}
impl DesignerInput<PhaseChecked> {
    pub fn opening_constraints(&self) -> &OpeningConstraints {
        &self.state.constraints
    }
}
/// Validate an isolated response without applying it to a gameplay world.
pub fn validate_designer_output(
    input: &DesignerInput<PhaseChecked>,
    candidate_count: usize,
    raw: nekos_inference::types::SchemaValue<nekos_inference::types::SchemaChecked>,
) -> Result<Value> {
    let checked = raw.decode::<ComedyOpenings>()?.check_comedy(
        input.opening_constraints(),
        candidate_count,
        true,
        &input.player_character,
    )?;
    Ok(serde_json::json!({"valid_indices": checked.indices()}))
}

#[cfg(test)]
#[path = "designer_tests.rs"]
mod tests;
