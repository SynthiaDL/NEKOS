//! Isolated designer artifacts and request envelopes; production validation stays in NEKOS.
use nekos::Result;
use nekos::components::error::Error as ComponentError;
use nekos::components::planning::designer::OpeningConstraints;
use nekos::components::planning::drama::events::ComedyOpenings;
use nekos::components::planning::drama::events::CreativePlanningConfig;
use nekos::components::planning::drama::events::CreativeState;
use nekos::components::planning::drama::events::HookProposals;
use nekos::components::planning::drama::events::Openings;
use nekos::components::planning::drama::realization::Realization;
use nekos::components::prompt::render_player_character;
use nekos_inference::types::CallOptions;
use nekos_inference::types::StructuredRequest;
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DesignerPhase {
    Comedy,
    Setups,
    Payoff,
}
pub struct DesignerTaskSettings<'a> {
    pub candidate_count: usize,
    pub timeout_seconds: u64,
    pub instructions: &'a str,
}

impl DesignerPhase {
    pub fn settings(self, config: &CreativePlanningConfig) -> DesignerTaskSettings<'_> {
        match self {
            Self::Comedy => DesignerTaskSettings {
                candidate_count: config.comedy.candidate_count,
                timeout_seconds: config.comedy.timeout_seconds,
                instructions: &config.comedy.instructions,
            },
            Self::Setups => DesignerTaskSettings {
                candidate_count: config.setups.candidate_count,
                timeout_seconds: config.setups.timeout_seconds,
                instructions: &config.setups.instructions,
            },
            Self::Payoff => DesignerTaskSettings {
                candidate_count: config.payoff.candidate_count,
                timeout_seconds: config.payoff.timeout_seconds,
                instructions: &config.payoff.instructions,
            },
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Comedy => "comedy",
            Self::Setups => "setups",
            Self::Payoff => "payoff",
        }
    }
}
/// A generic wire envelope; callers retain typed inputs for semantic validation.
pub fn designer_request(
    config: &CreativePlanningConfig,
    payload: &DesignerInput<PhaseChecked>,
) -> Result<StructuredRequest> {
    let phase = payload.phase();
    let config = phase.settings(config);
    let mut wire = serde_json::to_value(payload)?;
    let object = wire
        .as_object_mut()
        .expect("designer payload serializes as a JSON object");
    object.remove("player_character");
    object.insert("phase".into(), Value::String(phase.label().into()));
    let instructions = format!(
        "{}\n\n## 候选数量上限（candidate_count）\n{}",
        render_player_character(config.instructions, payload.player_character()),
        config.candidate_count
    );
    Ok(StructuredRequest {
        logical_context: None,
        name: format!("drama_{}", phase.label()),
        instructions,
        input: serde_json::to_string(&wire)?.into(),
        schema: match &payload.state {
            PhaseChecked::Setups { .. } => HookProposals::schema(config.candidate_count)?,
            PhaseChecked::Comedy { .. } => ComedyOpenings::schema(config.candidate_count)?,
            PhaseChecked::Payoff { .. } => Openings::schema(config.candidate_count)?,
        },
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
#[derive(Debug, Clone, accessory::Accessors)]
#[access(get, bounds(State: CheckedDesignerState))]
pub struct DesignerInput<State = DesignerTask> {
    player_character: String,
    foreground: Option<Vec<String>>,
    committed_turns: Option<Vec<DesignerTurn>>,
    #[access(skip)]
    reference: std::collections::BTreeMap<String, Value>,
    #[access(skip)]
    state: State,
}
mod checked_state {
    pub trait Sealed {}
    impl Sealed for super::PhaseChecked {}
}
pub trait CheckedDesignerState: checked_state::Sealed {}
impl CheckedDesignerState for PhaseChecked {}
#[derive(Debug, Clone)]
pub enum PhaseChecked {
    Comedy {
        task: ComedyTask,
        constraints: OpeningConstraints,
    },
    Payoff {
        hook: Box<nekos::components::planning::drama::events::Hook>,
        constraints: OpeningConstraints,
    },
    Setups {
        target_turns: Vec<usize>,
    },
}
pub trait DesignerPayload {
    fn task_value(&self) -> Result<Value>;
}
impl DesignerPayload for DesignerTask {
    fn task_value(&self) -> Result<Value> {
        Ok(serde_json::to_value(self)?)
    }
}
impl DesignerPayload for PhaseChecked {
    fn task_value(&self) -> Result<Value> {
        Ok(match self {
            Self::Comedy { task, .. } => serde_json::to_value(task)?,
            Self::Payoff { hook, .. } => serde_json::to_value(hook)?,
            Self::Setups { target_turns } => serde_json::to_value(target_turns)?,
        })
    }
}
impl<State: DesignerPayload> Serialize for DesignerInput<State> {
    fn serialize<S: serde::Serializer>(
        &self,
        serializer: S,
    ) -> std::result::Result<S::Ok, S::Error> {
        #[derive(Serialize)]
        struct Wire<'a> {
            player_character: &'a str,
            #[serde(skip_serializing_if = "Option::is_none")]
            foreground: &'a Option<Vec<String>>,
            #[serde(skip_serializing_if = "Option::is_none")]
            committed_turns: &'a Option<Vec<DesignerTurn>>,
            #[serde(flatten)]
            reference: &'a std::collections::BTreeMap<String, Value>,
            task: Value,
        }
        Wire {
            player_character: &self.player_character,
            foreground: &self.foreground,
            committed_turns: &self.committed_turns,
            reference: &self.reference,
            task: self.state.task_value().map_err(serde::ser::Error::custom)?,
        }
        .serialize(serializer)
    }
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
            task: DesignerTask,
            #[serde(flatten)]
            reference: std::collections::BTreeMap<String, Value>,
        }
        let w = Wire::deserialize(deserializer)?;
        Ok(Self {
            player_character: w.player_character,
            foreground: w.foreground,
            committed_turns: w.committed_turns,
            reference: w.reference,
            state: w.task,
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
#[serde(untagged)]
pub enum DesignerTask {
    Comedy(ComedyTask),
    Payoff(Box<nekos::components::planning::drama::events::Hook>),
    Setups(Vec<usize>),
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
    pub fn check(self, phase: DesignerPhase) -> Result<DesignerInput<PhaseChecked>> {
        if (matches!(phase, DesignerPhase::Setups) && self.committed_turns.is_none())
            || (!matches!(phase, DesignerPhase::Setups) && self.foreground.is_none())
        {
            return Err(ComponentError::InvalidModelOutput(
                "designer task is missing its required history or foreground".into(),
            )
            .into());
        }
        if !matches!(
            (phase, &self.state),
            (DesignerPhase::Comedy, DesignerTask::Comedy(_))
                | (DesignerPhase::Payoff, DesignerTask::Payoff(_))
                | (DesignerPhase::Setups, DesignerTask::Setups(_))
        ) {
            return Err(ComponentError::InvalidModelOutput(
                "designer phase does not match typed task".into(),
            )
            .into());
        }
        let constraints = if matches!(phase, DesignerPhase::Setups) {
            None
        } else {
            Some(self.constraints()?)
        };
        let state = match self.state {
            DesignerTask::Comedy(task) => PhaseChecked::Comedy {
                task,
                constraints: constraints.ok_or_else(|| {
                    ComponentError::InvalidModelOutput("missing opening constraints".into())
                })?,
            },
            DesignerTask::Payoff(hook) => PhaseChecked::Payoff {
                hook,
                constraints: constraints.ok_or_else(|| {
                    ComponentError::InvalidModelOutput("missing payoff constraints".into())
                })?,
            },
            DesignerTask::Setups(target_turns) => PhaseChecked::Setups { target_turns },
        };
        Ok(DesignerInput {
            player_character: self.player_character,
            foreground: self.foreground,
            committed_turns: self.committed_turns,
            reference: self.reference,
            state,
        })
    }
    fn constraints(&self) -> Result<OpeningConstraints> {
        let mut required = Vec::new();
        let mut counterparts = Vec::new();
        if let DesignerTask::Comedy(task) = &self.state {
            for s in &task.selections {
                required.push(s.actor.clone());
                if let Some(actor) = s.realization.required_counterpart() {
                    counterparts.push(actor.to_owned());
                }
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
    pub fn phase(&self) -> DesignerPhase {
        match self.state {
            PhaseChecked::Comedy { .. } => DesignerPhase::Comedy,
            PhaseChecked::Payoff { .. } => DesignerPhase::Payoff,
            PhaseChecked::Setups { .. } => DesignerPhase::Setups,
        }
    }
    pub fn opening_constraints(&self) -> Result<&OpeningConstraints> {
        match &self.state {
            PhaseChecked::Comedy { constraints, .. } | PhaseChecked::Payoff { constraints, .. } => {
                Ok(constraints)
            }
            PhaseChecked::Setups { .. } => Err(ComponentError::InvalidModelOutput(
                "setups have no opening constraints".into(),
            )
            .into()),
        }
    }
}
/// Validate an isolated response without applying it to a gameplay world.
pub fn validate_designer_output(
    input: &DesignerInput<PhaseChecked>,
    candidate_count: usize,
    raw: nekos_inference::types::SchemaValue<nekos_inference::types::SchemaChecked>,
) -> Result<Value> {
    match &input.state {
        PhaseChecked::Comedy { constraints, .. } => {
            let checked = raw.decode::<ComedyOpenings>()?.check_comedy(
                constraints,
                candidate_count,
                true,
                &input.player_character,
            )?;
            Ok(serde_json::json!({"valid_indices": checked.indices()}))
        }
        PhaseChecked::Payoff { constraints, .. } => {
            let checked = raw
                .decode::<Openings>()?
                .check_payoff(constraints, candidate_count)?;
            Ok(serde_json::json!({"valid_indices": checked.indices()}))
        }
        PhaseChecked::Setups { target_turns } => {
            let committed = input
                .committed_turns
                .as_ref()
                .ok_or_else(|| ComponentError::InvalidModelOutput("missing setup history".into()))?
                .iter()
                .map(|t| (t.turn, t.narrative.as_str()))
                .collect::<Vec<_>>();
            let turn = committed.iter().map(|(turn, _)| *turn).max().unwrap_or(0) + 1;
            let scanned_turn = target_turns.iter().copied().max().unwrap_or(turn);
            let at = input
                .reference
                .get("committed_time")
                .and_then(|v| v.as_str())
                .filter(|s| nekos::components::turns::time::timestamp(s).is_ok())
                .unwrap_or("1970-01-01T00:00:00Z");
            let proposals = raw.decode::<HookProposals>()?.check(
                target_turns,
                committed.iter().map(|(turn, _)| *turn),
                candidate_count,
            )?;
            let mut state = CreativeState::default();
            state.accept_hooks(
                &proposals,
                scanned_turn,
                &serde_json::to_string(input)?,
                turn,
                at,
            )?;
            Ok(serde_json::json!({"setup_contract":true,"hooks":state.hooks}))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn setup_request_schema_is_turn_invariant_and_validation_rejects_backward_mining() {
        let input: DesignerInput = serde_json::from_value(json!({
            "player_character":"嘉祥",
            "committed_turns":[
                {"turn":1, "narrative":"一楼桌角留着一只瓷杯。"},
                {"turn":2, "narrative":"香草顺手把草莓贴纸塞进口袋。"}
            ],
            "task":[2]
        }))
        .unwrap();
        let checked = input.check(DesignerPhase::Setups).unwrap();
        let planning_path =
            std::path::Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../planning.toml"));
        let config = nekos::components::planning::config::file::load_drama_config(planning_path)
            .unwrap()
            .unwrap();
        let request = designer_request(config.event_designer(), &checked).unwrap();
        assert!(
            request.schema["$defs"]["Citation"]["properties"]["turn"]
                .get("enum")
                .is_none()
        );
        let valid_existing = request
            .check_output(json!({"candidates":[{
                "detail":"香草口袋里的草莓贴纸",
                "existing_evidence":{"turn":2},
                "earliest_time":null
            }]}))
            .unwrap();
        assert!(
            validate_designer_output(
                &checked,
                config.event_designer().setups.candidate_count,
                valid_existing,
            )
            .is_ok()
        );
        let valid_new = request
            .check_output(json!({"candidates":[{
                "detail":"桌上刚放好的点心袋",
                "existing_evidence":null,
                "earliest_time":null
            }]}))
            .unwrap();
        assert!(
            validate_designer_output(
                &checked,
                config.event_designer().setups.candidate_count,
                valid_new,
            )
            .is_ok()
        );
        let backward_mining = request
            .check_output(json!({"candidates":[{
                "detail":"旧回合的一楼瓷杯",
                "existing_evidence":{"turn":1},
                "earliest_time":null
            }]}))
            .unwrap();
        assert!(
            validate_designer_output(
                &checked,
                config.event_designer().setups.candidate_count,
                backward_mining,
            )
            .is_err()
        );
        assert!(request.check_output(json!({"candidates":[]})).is_ok());
    }

    #[test]
    fn payoff_export_and_validation_share_the_configured_upper_bound() {
        let input: DesignerInput = serde_json::from_value(json!({
            "player_character":"嘉祥", "foreground":["香草"],
            "committed_turns":[{"turn":1,"narrative":"桌上留着一盒红茶糖。"}],
            "task":{
                "id":"tea-hook", "created_turn":1, "created_at":"2026-10-19T10:00:00Z",
                "status":"ready", "evidence":[{"turn":1}], "ready_since":1,
                "payoff_backoff_until_turn":null, "payoff_miss_count":0,
                "proposal":{
                    "detail":"桌上的红茶糖", "existing_evidence":{"turn":1},
                    "earliest_time":null
                }
            }
        }))
        .unwrap();
        let checked = input.check(DesignerPhase::Payoff).unwrap();
        let config = nekos::components::planning::config::file::load_drama_config(
            std::path::Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../planning.toml")),
        )
        .unwrap()
        .unwrap();
        let count = config.event_designer().payoff.candidate_count;
        let request = designer_request(config.event_designer(), &checked).unwrap();
        let opening = json!({
            "beginning":"香草拿起红茶糖准备品尝。", "new_details":[],
            "actors":["香草"], "selection_actors":["香草"], "unresolved":"糖的味道尚待品尝"
        });
        let raw = request
            .check_output(json!({"candidates":[opening.clone()]}))
            .unwrap();
        assert_eq!(
            validate_designer_output(&checked, count, raw).unwrap()["valid_indices"],
            json!([0])
        );
        assert!(request.check_output(json!({"candidates":[]})).is_ok());
        assert!(
            request
                .check_output(json!({"candidates":vec![opening; count + 1]}))
                .is_err()
        );
    }

    #[test]
    fn checked_input_preserves_reference_fields_and_removes_envelope_metadata() {
        let mut wire: Value =
            serde_json::from_str(include_str!("../../tests/fixtures/drama-comedy-input.json"))
                .unwrap();
        wire["phase"] = json!("opaque metadata");
        wire["candidate_count"] = json!(99);
        wire["extra_reference"] = json!({"facts": ["one"]});
        let input: DesignerInput = serde_json::from_value(wire.clone()).unwrap();
        let checked = input.check(DesignerPhase::Comedy).unwrap();
        let encoded = serde_json::to_value(&checked).unwrap();
        assert_eq!(
            encoded["player_character"],
            json!(checked.player_character())
        );
        wire.as_object_mut().unwrap().remove("phase");
        wire.as_object_mut().unwrap().remove("candidate_count");
        assert_eq!(encoded, wire);
        assert!(checked.opening_constraints().is_ok());
    }
}
