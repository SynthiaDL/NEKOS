//! Event-boundary orchestration. The model proposes state changes; Rust owns
//! scheduling, draw timing and persistence boundaries.
use std::collections::BTreeSet;

use rand::{Rng, SeedableRng, rngs::StdRng};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::{
    Error, Result,
    activities::{ActivityCatalog, ActivityDelta, ActivityState, Draw, FocusAllocation, timestamp},
    runtime_types::ContextDraft,
};

pub trait ActivityPlannerClient: Send + Sync {
    fn model_name(&self) -> &str;
    fn backend_name(&self) -> &'static str;
    fn plan<'a>(
        &'a self,
        instructions: &'a str,
        input: &'a str,
    ) -> std::pin::Pin<
        Box<
            dyn std::future::Future<
                    Output = Result<crate::model_client::ModelOutput<PlannerOutput>>,
                > + Send
                + 'a,
        >,
    >;
}

impl ActivityPlannerClient for crate::codex_app_server::CodexAppServerClient {
    fn model_name(&self) -> &str {
        crate::model_client::CorrectorClient::model_name(self)
    }
    fn backend_name(&self) -> &'static str {
        "codex-app-server"
    }
    fn plan<'a>(
        &'a self,
        instructions: &'a str,
        input: &'a str,
    ) -> std::pin::Pin<
        Box<
            dyn std::future::Future<
                    Output = Result<crate::model_client::ModelOutput<PlannerOutput>>,
                > + Send
                + 'a,
        >,
    > {
        Box::pin(async move { self.direct_structured(instructions, input).await })
    }
}

impl ActivityPlannerClient for crate::model_client::OpenAiCorrectorClient {
    fn model_name(&self) -> &str {
        crate::model_client::CorrectorClient::model_name(self)
    }
    fn backend_name(&self) -> &'static str {
        crate::model_client::CorrectorClient::backend_name(self)
    }
    fn plan<'a>(
        &'a self,
        instructions: &'a str,
        input: &'a str,
    ) -> std::pin::Pin<
        Box<
            dyn std::future::Future<
                    Output = Result<crate::model_client::ModelOutput<PlannerOutput>>,
                > + Send
                + 'a,
        >,
    > {
        Box::pin(async move {
            self.structured(
                instructions,
                "",
                "",
                "",
                "",
                input,
                "nekos-activity-planner-v1",
                "activity_planner",
            )
            .await
        })
    }
}

impl ActivityPlannerClient for crate::sequence::GeminiDirector {
    fn model_name(&self) -> &str {
        crate::model_client::WriterClient::model_name(&self.client)
    }
    fn backend_name(&self) -> &'static str {
        "gemini"
    }
    fn plan<'a>(
        &'a self,
        instructions: &'a str,
        input: &'a str,
    ) -> std::pin::Pin<
        Box<
            dyn std::future::Future<
                    Output = Result<crate::model_client::ModelOutput<PlannerOutput>>,
                > + Send
                + 'a,
        >,
    > {
        Box::pin(async move {
            self.client
                .generate(instructions, &[], input, None, self.thinking_enabled, None)
                .await
        })
    }
}

fn invalid(message: &str) -> Error {
    Error::InvalidModelOutput(format!("activity planner: {message}"))
}

/// Tighten the shared envelope for the requested phase before sending its schema.
/// Other model tasks keep their existing schemas unchanged.
#[allow(clippy::too_many_lines, clippy::items_after_statements)]
pub(crate) fn specialize_schema(schema: &mut serde_json::Value, input: &str) {
    use serde_json::json;
    if schema["title"] != "PlannerOutput" {
        return;
    }
    let Ok(request) = serde_json::from_str::<serde_json::Value>(input) else {
        return;
    };
    if request["protocol"] == "background-v10" {
        schema["properties"] = json!({"background_pipeline":{"$ref":"#/$defs/BackgroundOutput"}});
        schema["required"] = json!(["background_pipeline"]);
        schema["$defs"]["BackgroundOutput"]["properties"]["drama"] =
            if request["drama"]["enabled"] == true {
                json!({"$ref":"#/$defs/InterventionAssessment"})
            } else {
                json!({"type":"null"})
            };
        schema["$defs"]["InterventionAssessment"]["properties"]["metrics"] =
            if request["drama"]["metrics_ready"] == true {
                json!({"$ref":"#/$defs/Metrics"})
            } else {
                json!({"type":"null"})
            };
        // Do not send the unused legacy checkpoint/foreground schemas to the model.
        fn refs(value: &serde_json::Value, found: &mut std::collections::BTreeSet<String>) {
            match value {
                serde_json::Value::Object(o) => {
                    if let Some(name) = o
                        .get("$ref")
                        .and_then(|v| v.as_str())
                        .and_then(|s| s.strip_prefix("#/$defs/"))
                    {
                        found.insert(name.into());
                    }
                    for v in o.values() {
                        refs(v, found);
                    }
                }
                serde_json::Value::Array(a) => {
                    for v in a {
                        refs(v, found);
                    }
                }
                _ => {}
            }
        }
        let mut used = std::collections::BTreeSet::new();
        refs(&schema["properties"], &mut used);
        loop {
            let before = used.clone();
            for name in &before {
                refs(&schema["$defs"][name], &mut used);
            }
            if used == before {
                break;
            }
        }
        if let Some(defs) = schema["$defs"].as_object_mut() {
            defs.retain(|name, _| used.contains(name));
        }
        return;
    }
    schema["properties"]
        .as_object_mut()
        .unwrap()
        .remove("background_pipeline");
    if let Some(r) = schema["required"].as_array_mut() {
        r.retain(|v| v != "background_pipeline");
    }
    let Some(phase) = request["phase"].as_str() else {
        return;
    };
    let properties = &mut schema["properties"];
    properties["phase"] = json!({"type":"string", "enum":[phase]});
    properties["target_time"] = if matches!(phase, "reconcile" | "update") {
        json!({"type":"string", "description":"Required RFC3339 target time; use committed_time if no explicit time advance. Never null."})
    } else {
        json!({"type":"null"})
    };
    properties["delta"] = if phase == "view" {
        json!({"type":"null"})
    } else {
        json!({"$ref":"#/$defs/ActivityDelta"})
    };
    properties["view"] = if phase == "view" || phase == "settle" {
        json!({"$ref":"#/$defs/WriterView"})
    } else if phase == "update" || request["include_view"] == true {
        json!({"anyOf":[{"$ref":"#/$defs/WriterView"},{"type":"null"}]})
    } else {
        json!({"type":"null"})
    };
    schema["required"] = json!([
        "phase",
        "reason",
        "target_time",
        "delta",
        "eligibility",
        "view"
    ]);
    if request.get("drama_designer").is_some()
        && let Some(view) = schema.pointer_mut("/$defs/WriterView")
    {
        for field in ["foreground_candidates", "opportunities"] {
            view["properties"].as_object_mut().unwrap().remove(field);
            if let Some(required) = view["required"].as_array_mut() {
                required.retain(|v| v != field);
            }
        }
        if request["drama_designer"]["enabled"] == true {
            view["properties"]["drama"] = json!({"$ref":"#/$defs/Assessment"});
            view["required"]
                .as_array_mut()
                .unwrap()
                .push(json!("drama"));
        } else {
            view["properties"]["drama"] = json!({"type":"null"});
        }
    }
    let v9 = request["drama_designer"]["version"] == 9;
    if let Some(view) = schema.pointer_mut("/$defs/WriterView") {
        if v9 {
            view["properties"].as_object_mut().unwrap().remove("drama");
            view["required"]
                .as_array_mut()
                .unwrap()
                .retain(|v| v != "drama");
            view["properties"]["drama_v2"] = if request["drama_designer"]["enabled"] == true {
                json!({"$ref":"#/$defs/InterventionAssessment"})
            } else {
                json!({"type":"null"})
            };
            view["required"]
                .as_array_mut()
                .unwrap()
                .push(json!("drama_v2"));
        } else {
            view["properties"]
                .as_object_mut()
                .unwrap()
                .remove("drama_v2");
            view["required"]
                .as_array_mut()
                .unwrap()
                .retain(|v| v != "drama_v2");
        }
    }
    if v9 {
        schema["$defs"]["InterventionAssessment"]["properties"]["metrics"] =
            if request["drama_designer"]["metrics_ready"] == true {
                json!({"$ref":"#/$defs/Metrics"})
            } else {
                json!({"type":"null"})
            };
    }
}

#[cfg(test)]
mod schema_tests {
    use super::*;

    #[test]
    fn v10_schema_drops_entire_legacy_protocol() {
        for enabled in [true, false] {
            let mut schema = serde_json::to_value(schemars::schema_for!(PlannerOutput)).unwrap();
            specialize_schema(&mut schema,&serde_json::json!({"protocol":"background-v10","drama":{"enabled":enabled,"metrics_ready":true}}).to_string());
            assert_eq!(schema["properties"].as_object().unwrap().len(), 1);
            assert!(schema["$defs"].get("ActivityDelta").is_none());
            assert!(schema["$defs"].get("WriterView").is_none());
            assert_eq!(
                schema["$defs"].get("InterventionAssessment").is_some(),
                enabled
            );
        }
    }

    #[test]
    fn v9_schema_binary_metrics_and_readiness_without_legacy_fields() {
        for ready in [true, false] {
            let mut schema = serde_json::to_value(schemars::schema_for!(PlannerOutput)).unwrap();
            specialize_schema(&mut schema,&serde_json::json!({"phase":"update","drama_designer":{"version":9,"enabled":true,"metrics_ready":ready}}).to_string());
            let view = &schema["$defs"]["WriterView"];
            for old in ["drama", "foreground_candidates", "opportunities"] {
                assert!(view["properties"].get(old).is_none());
            }
            let metrics = &schema["$defs"]["InterventionAssessment"]["properties"]["metrics"];
            if ready {
                assert_eq!(metrics["$ref"], "#/$defs/Metrics");
            } else {
                assert_eq!(metrics["type"], "null");
            }
            assert_eq!(
                schema["$defs"]["Repetition"]["enum"],
                serde_json::json!(["mostly_repeating", "mostly_changing"])
            );
            assert_eq!(
                schema["$defs"]["Metrics"]["properties"]
                    .as_object()
                    .unwrap()
                    .len(),
                4
            );
        }
    }

    #[test]
    fn v8_wire_schema_removes_legacy_foreground_and_requires_assessment() {
        let mut schema = serde_json::to_value(schemars::schema_for!(PlannerOutput)).unwrap();
        specialize_schema(
            &mut schema,
            r#"{"phase":"update","drama_designer":{"enabled":true}}"#,
        );
        let view = &schema["$defs"]["WriterView"];
        assert!(view["properties"].get("foreground_candidates").is_none());
        assert!(view["properties"].get("opportunities").is_none());
        assert!(
            view["required"]
                .as_array()
                .unwrap()
                .iter()
                .any(|v| v == "drama")
        );
    }

    #[test]
    fn phase_contracts_require_time_and_state_only_where_applicable() {
        for phase in ["reconcile", "tick", "arrive", "plan", "view"] {
            let mut schema = serde_json::to_value(schemars::schema_for!(PlannerOutput)).unwrap();
            specialize_schema(&mut schema, &format!(r#"{{"phase":"{phase}"}}"#));
            assert_eq!(schema["properties"]["phase"]["enum"][0], phase);
            assert_eq!(
                schema["properties"]["target_time"]["type"],
                if phase == "reconcile" {
                    "string"
                } else {
                    "null"
                }
            );
            let object = if phase == "view" { "view" } else { "delta" };
            let reference = schema["properties"][object]["$ref"].as_str().unwrap();
            assert!(
                schema
                    .pointer(reference.strip_prefix('#').unwrap())
                    .is_some()
            );
            assert!(
                schema["required"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|v| v == "target_time")
            );
        }
        let mut unrelated = serde_json::json!({"title":"Other", "type":"object"});
        let original = unrelated.clone();
        specialize_schema(&mut unrelated, r#"{"phase":"reconcile"}"#);
        assert_eq!(unrelated, original);
    }

    #[test]
    fn bounded_phase_schemas_expose_combined_views() {
        for phase in ["update", "arrive", "plan", "settle"] {
            let mut schema = serde_json::to_value(schemars::schema_for!(PlannerOutput)).unwrap();
            specialize_schema(
                &mut schema,
                &format!(r#"{{"phase":"{phase}","include_view":true}}"#),
            );
            assert_eq!(
                schema["properties"]["target_time"]["type"],
                if phase == "update" { "string" } else { "null" }
            );
            assert!(
                schema["properties"]["view"].get("$ref").is_some()
                    || schema["properties"]["view"].get("anyOf").is_some()
            );
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    #[default]
    Update,
    Settle,
    Reconcile,
    Tick,
    Arrive,
    Plan,
    View,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Eligibility {
    pub actor: String,
    pub motive_ids: Vec<String>,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct VisibleActivity {
    pub activity_id: String,
    pub observation: String,
    pub perception_basis: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct WriterView {
    #[serde(default)]
    pub drama_v2: Option<crate::drama::InterventionAssessment>,
    #[serde(default)]
    pub drama: Option<crate::drama::Assessment>,
    pub current_time: String,
    pub visible_activities: Vec<VisibleActivity>,
    pub visible_event_ids: Vec<String>,
    #[serde(default)]
    pub opportunities: Vec<String>,
    pub player_boundary: String,
    /// Direct replies are never subject to initiative rotation.
    pub response_obligations: Vec<String>,
    /// One concrete, scene-compatible initiative per eligible actor; empty is valid.
    #[serde(default)]
    pub foreground_candidates: Vec<ForegroundCandidate>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ForegroundCandidate {
    pub actor: String,
    pub targets: Vec<String>,
    pub activity_id: Option<String>,
    pub intent: String,
    pub appraisal: String,
    pub action: String,
    pub topology_change: String,
    pub perception_basis: String,
}

/// Soft repetition penalty on allocated initiative, never on lines or replies.
pub fn focus_weight(history: &[FocusAllocation], candidate: &ForegroundCandidate) -> u32 {
    let penalty: u32 = history
        .iter()
        .rev()
        .take(6)
        .enumerate()
        .map(|(i, old)| {
            if old.actor != candidate.actor {
                return 0;
            }
            let same_targets = old.targets.iter().collect::<BTreeSet<_>>()
                == candidate.targets.iter().collect::<BTreeSet<_>>();
            (6 - i as u32) * if same_targets { 2 } else { 1 }
        })
        .sum();
    (120 / (1 + penalty)).max(1)
}

/// The same strict wire envelope is used for all phases, but only the requested
/// phase's fields are accepted. This allows all three structured-output backends.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct PlannerOutput {
    #[serde(default)]
    pub background_pipeline: Option<crate::background::BackgroundOutput>,
    #[serde(default)]
    pub observed_activities: Vec<ObservedActivity>,
    #[serde(default)]
    pub phase: Phase,
    #[serde(default)]
    pub reason: String,
    pub target_time: Option<String>,
    pub delta: Option<ActivityDelta>,
    #[serde(default)]
    pub eligibility: Vec<Eligibility>,
    pub view: Option<WriterView>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ObservedActivity {
    pub activity_id: String,
    pub turn: u64,
    pub quote: String,
}

#[derive(Clone)]
pub struct PlannerMachine {
    background_done: Option<crate::background::BackgroundOutput>,
    pub state: ActivityState,
    pub view: Option<WriterView>,
    catalog: ActivityCatalog,
    context: ContextDraft,
    input: String,
    phase: Phase,
    at: String,
    target: Option<String>,
    /// A plan call returns here, so it never skips due events or the arrival input.
    after_plan: Phase,
    calls: usize,
    seed_material: String,
    catching_up: bool,
    bounded: bool,
    initial_draws: usize,
    selected_foreground: Option<ForegroundCandidate>,
    drama_config: Option<crate::drama::DramaConfig>,
    drama_start_time: String,
}

pub const MAX_JUMP_ACTIONS_PER_ACTOR: usize = 2;
pub const MAX_DETAILED_CALLS: usize = 8;

impl PlannerMachine {
    pub fn new(
        state: ActivityState,
        catalog: ActivityCatalog,
        context: ContextDraft,
        input: String,
        seed_material: String,
    ) -> Result<Self> {
        catalog.validate()?;
        state.validate(&catalog, &context.session.player_character)?;
        let now = timestamp(&context.current_time)?;
        if state
            .through_time
            .as_ref()
            .map(|t| timestamp(t))
            .transpose()?
            .is_some_and(|t| t > now)
        {
            return Err(invalid("saved state is ahead of committed world time"));
        }
        let due_at = state
            .due(&context.current_time)?
            .first()
            .map(|a| a.next_check_at.clone());
        let catching_up = due_at.is_some();
        let at = due_at.unwrap_or_else(|| context.current_time.clone());
        let target = catching_up.then(|| context.current_time.clone());
        let initial_draws = state.draws.len();
        let drama_start_time = state
            .through_time
            .clone()
            .unwrap_or_else(|| context.current_time.clone());
        Ok(Self {
            background_done: None,
            state,
            view: None,
            catalog,
            context,
            input,
            phase: if catching_up {
                Phase::Tick
            } else {
                Phase::Reconcile
            },
            at,
            target,
            after_plan: Phase::Tick,
            calls: 0,
            seed_material,
            catching_up,
            bounded: false,
            initial_draws,
            selected_foreground: None,
            drama_config: None,
            drama_start_time,
        })
    }

    /// Default runtime: combine normal-turn maintenance and bound jump simulation.
    pub fn new_bounded(
        state: ActivityState,
        catalog: ActivityCatalog,
        context: ContextDraft,
        input: String,
        seed_material: String,
    ) -> Result<Self> {
        let mut machine = Self::new(state, catalog, context, input, seed_material)?;
        machine.bounded = true;
        machine.catching_up = false;
        machine.phase = Phase::Update;
        machine.at.clone_from(&machine.context.current_time);
        machine.target = None;
        Ok(machine)
    }

    fn jump(&self) -> bool {
        self.target
            .as_ref()
            .is_some_and(|t| timestamp(t).ok() != timestamp(&self.context.current_time).ok())
    }

    fn exhausted_actor(&self, actor: &str) -> bool {
        self.bounded
            && self.jump()
            && self.state.draws[self.initial_draws..]
                .iter()
                .filter(|d| d.actor == actor)
                .count()
                >= MAX_JUMP_ACTIONS_PER_ACTOR
    }

    fn settle(&mut self) {
        self.phase = Phase::Settle;
        self.at = self
            .target
            .clone()
            .unwrap_or_else(|| self.context.current_time.clone());
    }

    #[allow(clippy::too_many_lines)]
    fn finish_view(&mut self, output: &PlannerOutput) -> Result<()> {
        self.state.background = None;
        let view = output
            .view
            .as_ref()
            .ok_or_else(|| invalid("final update requires view"))?;
        self.validate_view(view)?;
        if self
            .drama_config
            .as_ref()
            .is_some_and(|c| c.intervention.is_some())
        {
            return self.finish_intervention_view(view);
        }
        self.state.drama_v2 = None;
        if let Some(config) = &self.drama_config {
            if !view.foreground_candidates.is_empty() || !view.opportunities.is_empty() {
                return Err(invalid(
                    "v8 does not accept foreground candidates or plot opportunities",
                ));
            }
            if config.enabled {
                let assessment = view
                    .drama
                    .as_ref()
                    .ok_or_else(|| invalid("v8 final view requires drama assessment"))?;
                if assessment.review.as_ref().is_some_and(|r| {
                    r.evidence.iter().any(|e| {
                        e.turn.is_some_and(|n| {
                            !self
                                .context
                                .transcript
                                .iter()
                                .any(|t| t.turn.turn_sequence == n as u64)
                        })
                    })
                }) {
                    return Err(invalid(
                        "drama evidence references a turn outside the committed branch",
                    ));
                }
                let state = self
                    .state
                    .drama
                    .as_mut()
                    .ok_or_else(|| invalid("missing drama state; create a new session"))?;
                let minutes = (timestamp(&self.at)? - timestamp(&self.drama_start_time)?)
                    .as_seconds_f64()
                    / 60.0;
                let seed = format!(
                    "{}\n{}\n{}\n{}",
                    self.seed_material,
                    self.input,
                    self.context.session.context_revision,
                    serde_json::to_string(config)?
                );
                state.advance(
                    config,
                    assessment,
                    &self.catalog.characters,
                    &self.context.session.player_character,
                    &seed,
                    self.context.transcript.len() + 1,
                    &self.at,
                    minutes,
                )?;
            } else {
                self.state.drama = None;
            }
            self.view = Some(view.clone());
            self.state
                .observed_through_turn_id
                .clone_from(&self.context.session.last_turn_id);
            return Ok(());
        }
        // Continuing under a legacy configuration does not create v8 history.
        self.state.drama = None;
        let weights: Vec<_> = view
            .foreground_candidates
            .iter()
            .map(|c| focus_weight(&self.state.focus_history, c))
            .collect();
        let total: u32 = weights.iter().sum();
        if total > 0 {
            let digest = Sha256::digest(format!(
                "{}\nforeground\n{}",
                self.seed_material, self.context.current_time
            ));
            let mut rng = StdRng::from_seed(digest.into());
            let mut roll = rng.random_range(0..total);
            for (candidate, weight) in view.foreground_candidates.iter().zip(weights) {
                if roll < weight {
                    self.selected_foreground = Some(candidate.clone());
                    self.state.focus_history.push(FocusAllocation {
                        actor: candidate.actor.clone(),
                        targets: candidate.targets.clone(),
                    });
                    let excess = self.state.focus_history.len().saturating_sub(6);
                    self.state.focus_history.drain(..excess);
                    break;
                }
                roll -= weight;
            }
        }
        self.view = Some(view.clone());
        self.state
            .observed_through_turn_id
            .clone_from(&self.context.session.last_turn_id);
        Ok(())
    }

    pub fn phase(&self) -> &Phase {
        &self.phase
    }

    fn metric_window(&self, limit: usize) -> Vec<serde_json::Value> {
        self.context
            .transcript
            .iter()
            .skip(self.context.transcript.len().saturating_sub(limit))
            .map(|t| serde_json::json!({"turn":t.turn.turn_sequence,"user_input":t.turn.user_input,"narrative":t.narrative}))
            .collect()
    }

    fn finish_intervention_view(&mut self, view: &WriterView) -> Result<()> {
        let config = self.drama_config.as_ref().unwrap();
        if !view.foreground_candidates.is_empty()
            || !view.opportunities.is_empty()
            || view.drama.is_some()
        {
            return Err(invalid(
                "v9 forbids legacy foreground proposals and assessments",
            ));
        }
        self.state.drama = None;
        if config.enabled {
            let assessment = view
                .drama_v2
                .as_ref()
                .ok_or_else(|| invalid("v9 requires drama_v2 assessment"))?;
            if assessment
                .reviews
                .iter()
                .flat_map(|r| &r.evidence)
                .any(|e| {
                    e.turn.is_some_and(|n| {
                        !self
                            .context
                            .transcript
                            .iter()
                            .any(|t| t.turn.turn_sequence == n as u64)
                    })
                })
            {
                return Err(invalid(
                    "drama evidence references a turn outside the committed branch",
                ));
            }
            let window = self.metric_window(config.intervention.as_ref().unwrap().window);
            let turns: Vec<_> = window
                .iter()
                .map(|t| t["turn"].as_u64().unwrap() as usize)
                .collect();
            let seed = format!(
                "{}\n{}\n{}\n{}\n{}\n{}",
                config
                    .intervention
                    .as_ref()
                    .unwrap()
                    .sampling_seed
                    .as_deref()
                    .unwrap_or(&self.seed_material),
                self.input,
                self.context.session.context_revision,
                serde_json::to_string(config)?,
                serde_json::to_string(&window)?,
                serde_json::to_string(&self.state.drama_v2)?
            );
            let minutes =
                (timestamp(&self.at)? - timestamp(&self.drama_start_time)?).as_seconds_f64() / 60.0;
            self.state
                .drama_v2
                .as_mut()
                .ok_or_else(|| invalid("missing v9 state; use :new"))?
                .advance(
                    config,
                    assessment,
                    &self.catalog.characters,
                    &self.context.session.player_character,
                    &seed,
                    self.context.transcript.len() + 1,
                    &self.at,
                    minutes,
                    &turns,
                )?;
        } else {
            self.state.drama_v2 = None;
        }
        self.view = Some(view.clone());
        self.state
            .observed_through_turn_id
            .clone_from(&self.context.session.last_turn_id);
        Ok(())
    }

    pub fn selected_foreground(&self) -> Option<&ForegroundCandidate> {
        self.selected_foreground.as_ref()
    }

    pub fn configure_drama(&mut self, config: crate::drama::DramaConfig) -> Result<()> {
        config.validate(&self.catalog.characters)?;
        if config
            .intervention
            .as_ref()
            .is_some_and(|v| v.diversity.is_some())
            && self.state.background.is_none()
        {
            return Err(invalid("session has no v10 background state; use :new"));
        }
        if config.enabled
            && (if config.intervention.is_some() {
                self.state.drama_v2.is_none()
            } else {
                self.state.drama.is_none()
            })
        {
            return Err(invalid("session has no drama state; use :new"));
        }
        self.drama_config = Some(config);
        Ok(())
    }

    pub fn is_background(&self) -> bool {
        self.drama_config
            .as_ref()
            .and_then(|c| c.intervention.as_ref())
            .is_some_and(|v| v.diversity.is_some())
    }

    fn background_request(&self) -> Result<String> {
        let c = self.drama_config.as_ref().unwrap();
        let v = c.intervention.as_ref().unwrap();
        let window = self.metric_window(v.window);
        let through = self
            .state
            .drama_v2
            .as_ref()
            .map_or(0, |s| s.appearances_through);
        Ok(serde_json::to_string(&serde_json::json!({
            "protocol":"background-v10","phase":"update","committed_time":self.context.current_time,
            "previously_settled_at":self.state.through_time,"scene":self.context.scene_context,
            "session_canon":self.context.character_canon,"player_character":self.context.session.player_character,
            "characters":self.catalog.characters,"background":self.state.background,
            "current_input":self.input,
            "committed_turns":self.context.transcript.iter().map(|t|serde_json::json!({"turn":t.turn.turn_sequence,"user_input":t.turn.user_input,"narrative":t.narrative})).collect::<Vec<_>>(),
            "drama":{"enabled":c.enabled,"config":c,"state":self.state.drama_v2,
                "metric_window":window,"metrics_ready":window.len()>=v.minimum_samples,
                "appearance_turns":self.context.transcript.iter().filter(|t|t.turn.turn_sequence>through as u64).map(|t|serde_json::json!({"turn":t.turn.turn_sequence,"narrative":t.narrative})).collect::<Vec<_>>()},
            "contract":"Independent components share transport: background authors offscreen changes/jump endpoint, never a foreground ledger. Drama owns facet recognition and local creative lifecycle. No checkpoints, intermediate jump simulation or activity draws. Committed facts constrain invention but are not its only source."
        }))?)
    }

    #[allow(clippy::too_many_lines)]
    fn accept_background(&mut self, output: &PlannerOutput) -> Result<()> {
        if self.background_done.is_some()
            || output.delta.is_some()
            || output.view.is_some()
            || !output.eligibility.is_empty()
            || !output.observed_activities.is_empty()
            || output.target_time.is_some()
        {
            return Err(invalid("v10 accepts only background_pipeline"));
        }
        let value = output
            .background_pipeline
            .as_ref()
            .ok_or_else(|| invalid("missing background_pipeline"))?;
        let c = self.drama_config.as_ref().unwrap();
        let v = c.intervention.as_ref().unwrap();
        let next = self
            .state
            .background
            .as_ref()
            .ok_or_else(|| invalid("missing v10 state"))?
            .apply(
                &value.background,
                &self.catalog.characters,
                &self.context.session.player_character,
                &self.context.current_time,
            )?;
        if c.enabled {
            let a = value
                .drama
                .as_ref()
                .ok_or_else(|| invalid("missing independent drama assessment"))?;
            if a.eligibility
                .iter()
                .any(|e| e.available && !value.background.foreground.contains(&e.actor))
            {
                return Err(invalid("drama cannot cast an offscreen character"));
            }
            if a.reviews.iter().flat_map(|r| &r.evidence).any(|e| {
                e.turn.is_some_and(|n| {
                    !self
                        .context
                        .transcript
                        .iter()
                        .any(|t| t.turn.turn_sequence == n as u64)
                })
            }) {
                return Err(invalid("drama evidence outside committed branch"));
            }
            let window = self.metric_window(v.window);
            let turns: Vec<_> = window
                .iter()
                .map(|t| t["turn"].as_u64().unwrap() as usize)
                .collect();
            let committed: Vec<_> = self
                .context
                .transcript
                .iter()
                .map(|t| (t.turn.turn_sequence as usize, t.narrative.clone()))
                .collect();
            let seed = format!(
                "{}\n{}\n{}",
                v.sampling_seed.as_deref().unwrap_or(&self.seed_material),
                self.background_request()?,
                serde_json::to_string(c)?
            );
            let state = self
                .state
                .drama_v2
                .as_mut()
                .ok_or_else(|| invalid("missing drama state; use :new"))?;
            state.refresh_appearances(
                c,
                &value.appearances,
                &committed,
                &self.context.session.player_character,
            )?;
            let minutes = (timestamp(&value.background.target_time)?
                - timestamp(&self.drama_start_time)?)
            .as_seconds_f64()
                / 60.0;
            state.advance(
                c,
                a,
                &self.catalog.characters,
                &self.context.session.player_character,
                &seed,
                self.context.transcript.len() + 1,
                &value.background.target_time,
                minutes,
                &turns,
            )?;
        } else {
            if value.drama.is_some() || !value.appearances.is_empty() {
                return Err(invalid("disabled drama must not return assessments"));
            }
            self.state.drama_v2 = None;
        }
        self.state.background = Some(next);
        self.state.drama = None;
        self.state.activities.clear();
        self.state.events.clear();
        self.state.draws.clear();
        self.state.focus_history.clear();
        self.state.through_time = Some(value.background.target_time.clone());
        self.state
            .observed_through_turn_id
            .clone_from(&self.context.session.last_turn_id);
        self.at.clone_from(&value.background.target_time);
        self.calls += 1;
        self.background_done = Some(value.clone());
        Ok(())
    }

    pub fn request(&self) -> Result<Option<String>> {
        if self.background_done.is_some() {
            return Ok(None);
        }
        if self.is_background() {
            return self.background_request().map(Some);
        }
        if self.view.is_some() {
            return Ok(None);
        }
        if self.calls >= 128 {
            return Err(invalid(
                "too many event boundaries; no partial world state was committed",
            ));
        }
        let pending: Vec<_> = self
            .state
            .draws
            .iter()
            .filter(|d| {
                !self.state.activities.iter().any(|a| {
                    a.participants
                        .iter()
                        .any(|p| p.draw_id.as_ref() == Some(&d.id))
                })
            })
            .collect();
        let eligible_actors: Vec<_> = self
            .state
            .free_characters(&self.catalog, &self.context.session.player_character)
            .into_iter()
            .filter(|c| !pending.iter().any(|d| &d.actor == c))
            .collect();
        let now = timestamp(&self.at)?;
        let previous = self
            .state
            .through_time
            .as_deref()
            .map(timestamp)
            .transpose()?;
        let ongoing: Vec<_> = self.state.activities.iter().filter(|a| a.status.ongoing())
            .map(|a| -> Result<_> {
                Ok(serde_json::json!({
                    "activity_id":a.id,
                    "seconds_since_activity_started":(now - timestamp(&a.started_at)?).whole_seconds(),
                    "seconds_until_checkpoint":(timestamp(&a.next_check_at)? - now).whole_seconds(),
                    "checkpoint_due":timestamp(&a.next_check_at)? <= now
                }))
            }).collect::<Result<Vec<_>>>()?;
        let mut request = serde_json::json!({
            "phase": self.phase, "at": self.at, "target_time": self.target,
            "player_character": self.context.session.player_character,
            "scene": self.context.scene_context, "session_canon": self.context.character_canon,
            "committed_time": self.context.current_time,
            "committed_turns": self.context.transcript.iter().map(|t| serde_json::json!({"turn":t.turn,"narrative":t.narrative})).collect::<Vec<_>>(),
            "current_input": if self.phase == Phase::Tick || (self.phase == Phase::Plan && self.after_plan != Phase::View) { "" } else { &self.input },
            "state": self.state, "catalog": self.catalog,
            "pending_draws": pending, "eligible_actors": eligible_actors,
            "phase_progress": {
                "previously_settled_at":self.state.through_time,
                "settle_through":self.at,
                "elapsed_seconds_since_settlement":previous.map(|t| (now - t).whole_seconds()),
                "ongoing_activities":ongoing,
                "rule":"In update, review EVERY ongoing activity against elapsed game time, including offscreen activities whose checkpoint is still in the future. next_check_at schedules the next meaningful phase review; it is not a not-before gate or the whole activity duration. Activity age is not current-phase age; use committed narrative and prior state. Advance feasible autonomous steps within the same id/draw, respect actual prerequisites and player choices, and expose newly perceptible arrivals in view. Do not advance beyond settle_through or require new draws for phase changes."
            },
            "focus_policy": {"recent_allocations": self.state.focus_history,
                "penalties": self.catalog.characters.iter().map(|actor| {
                    let count = self.state.focus_history.iter().filter(|f| &f.actor == actor).count();
                    serde_json::json!({"actor":actor,"recent_allocations":count})
                }).collect::<Vec<_>>(),
                "rule":"Return scene-compatible initiatives for multiple eligible actors, at most one per actor. Rust selects one with a recency penalty. Direct replies are exempt; no obligatory second focus. Empty candidates are valid when the current exchange must continue."},
            "initializing": self.state.through_time.is_none(),
            "bounded": self.bounded,
            "include_view": self.bounded && (matches!(self.phase, Phase::Update | Phase::Settle | Phase::Arrive) || (self.phase == Phase::Plan && self.after_plan == Phase::View)),
            "jump_budget": {"max_new_actions_per_actor":MAX_JUMP_ACTIONS_PER_ACTOR,"max_detailed_calls":MAX_DETAILED_CALLS,"calls_used":self.calls,"draws_this_turn":&self.state.draws[self.initial_draws..]},
            "instructions": "Existing completed narrative is authoritative. Plans are not performed dialogue. Do not manufacture player choices."
        });
        if let Some(config) = &self.drama_config {
            request.as_object_mut().unwrap().remove("focus_policy");
            request["drama_designer"] = serde_json::json!({"enabled":config.enabled,"catalog":config.facets,"state":self.state.drama,
                "rule":"v8: no foreground_candidates or opportunities. Only final view returns drama assessment. Eligibility covers every NPC including unavailable ones with perception_basis; exclusions name only explicit incompatibilities. Do not rank creativity or design events. Review current episode against committed narrative and explicit current input; review.evidence MUST contain exactly one cumulative item for each selected actor/facet pair, not one item per supporting turn. If multiple committed turns support one facet, summarize them in its single evidence item and use the latest supporting committed turn number. There is no forced completion or timeout. block_new_reason is only for explicit rejection or a genuine prohibition, not ordinary direct interaction."});
            if let Some(v) = &config.intervention {
                let window = self.metric_window(v.window);
                request["drama_designer"] = serde_json::json!({"version":9,"enabled":config.enabled,"config":config,
                    "catalog":config.facets,"state":self.state.drama_v2,
                    "metric_window":window,"metrics_ready":window.len() >= v.minimum_samples,
                    "rule":"Return drama_v2 only in the final view. Four binary metrics use ONLY metric_window committed narratives, never current_input or planned activities. Review both directions against committed narrative (current explicit refusal may interrupt). Eligibility covers all NPCs. All four modes need availability; exclusions only for facts, player boundaries or actual constraints, never dramatic taste. No foreground plot proposals. pending/waiting never automatically expire and do not prohibit another roll. superseded is local creative retirement, not an actual interaction completion. block_new_reason only for explicit player rejection/prohibition of new intervention, not ordinary directed interaction."});
            }
        }
        Ok(Some(serde_json::to_string(&request)?))
    }

    pub fn accept(&mut self, output: &PlannerOutput) -> Result<Vec<Draw>> {
        let mut candidate = self.clone();
        let draws = candidate.accept_inner(output)?;
        *self = candidate;
        Ok(draws)
    }

    #[allow(clippy::too_many_lines)]
    fn accept_inner(&mut self, output: &PlannerOutput) -> Result<Vec<Draw>> {
        if self.is_background() {
            self.accept_background(output)?;
            return Ok(vec![]);
        }
        if output.background_pipeline.is_some() {
            return Err(invalid("background output requires v10"));
        }
        if output.phase != self.phase || output.reason.trim().is_empty() || self.view.is_some() {
            return Err(invalid("wrong phase or missing reasoning"));
        }
        self.calls += 1;
        if self.bounded
            && output.view.is_some()
            && !(matches!(self.phase, Phase::Update | Phase::Settle | Phase::Arrive)
                || (self.phase == Phase::Plan && self.after_plan == Phase::View))
        {
            return Err(invalid("this phase cannot expose a writer view"));
        }
        if self.phase == Phase::View {
            if output.delta.is_some()
                || output.target_time.is_some()
                || !output.eligibility.is_empty()
                || !output.observed_activities.is_empty()
            {
                return Err(invalid("view phase cannot change world state"));
            }
            self.finish_view(output)?;
            return Ok(vec![]);
        }
        if output.view.is_some() && !self.bounded {
            return Err(invalid("only view phase may expose writer content"));
        }
        if matches!(self.phase, Phase::Reconcile | Phase::Update) {
            let target = output
                .target_time
                .as_ref()
                .ok_or_else(|| invalid("reconcile must determine target time"))?;
            if timestamp(target)? < timestamp(&self.context.current_time)? {
                return Err(invalid("input cannot move time backwards"));
            }
            self.target = Some(target.clone());
        } else if output.target_time.is_some() {
            return Err(invalid("only reconcile may determine target time"));
        }
        let delta = output
            .delta
            .as_ref()
            .ok_or_else(|| invalid("state phase needs delta, even if empty"))?;
        if timestamp(&delta.at)? != timestamp(&self.at)? {
            return Err(invalid("delta time must match scheduled boundary"));
        }
        let initializing = self.state.through_time.is_none();
        let mut observed = BTreeSet::new();
        for evidence in &output.observed_activities {
            if self.drama_config.is_none()
                || !matches!(self.phase, Phase::Update | Phase::Reconcile | Phase::Arrive)
                || evidence.quote.trim().is_empty()
                || !observed.insert(&evidence.activity_id)
                || !self.context.transcript.iter().any(|t| {
                    t.turn.turn_sequence == evidence.turn && t.narrative.contains(&evidence.quote)
                })
                || !delta.changes.iter().any(|c| {
                    c.activity.id == evidence.activity_id
                        && c.activity.participants.iter().all(|p| p.draw_id.is_none())
                })
                || self
                    .state
                    .activities
                    .iter()
                    .any(|a| a.id == evidence.activity_id)
            {
                return Err(invalid(
                    "observed activity requires a new undrawn activity and exact committed narrative evidence",
                ));
            }
        }
        if self.phase == Phase::Plan {
            if !output.eligibility.is_empty()
                || !delta.events.is_empty()
                || delta
                    .changes
                    .iter()
                    .any(|c| c.activity.started_at != delta.at)
                || delta
                    .changes
                    .iter()
                    .any(|c| self.state.activities.iter().any(|a| a.id == c.activity.id))
            {
                return Err(invalid(
                    "plan only creates activities from pending draws, not outcomes or edits",
                ));
            }
        } else if !initializing
            && self.phase != Phase::Settle
            && delta.changes.iter().any(|c| {
                !self.state.activities.iter().any(|a| a.id == c.activity.id)
                    && !observed.contains(&c.activity.id)
            })
        {
            return Err(invalid("new activities belong in plan after sampling"));
        }
        if matches!(self.phase, Phase::Tick | Phase::Settle)
            && delta.changes.iter().any(|c| {
                c.activity.status == crate::activities::ActivityStatus::Completed
                    && self
                        .state
                        .activities
                        .iter()
                        .any(|a| a.id == c.activity.id && a.player_dependency.is_some())
            })
        {
            return Err(invalid(
                "time alone cannot complete a player-dependent activity; reconcile or arrive must establish player participation",
            ));
        }
        let next = self.state.apply_delta(
            delta,
            &self.catalog,
            &self.context.session.player_character,
            initializing || self.phase == Phase::Settle || !observed.is_empty(),
        )?;
        if matches!(self.phase, Phase::Tick | Phase::Update | Phase::Settle)
            && !next.due(&self.at)?.is_empty()
        {
            return Err(invalid(
                "tick must resolve or reschedule every due activity",
            ));
        }
        self.state = next;
        if self.phase == Phase::Settle {
            if !output.eligibility.is_empty()
                || !self
                    .state
                    .free_characters(&self.catalog, &self.context.session.player_character)
                    .is_empty()
            {
                return Err(invalid(
                    "settle must establish every NPC's current background state without new draws",
                ));
            }
            self.finish_view(output)?;
            return Ok(vec![]);
        }
        if self.phase == Phase::Plan {
            if self.state.draws.iter().any(|d| {
                !self.state.activities.iter().any(|a| {
                    a.participants
                        .iter()
                        .any(|p| p.draw_id.as_ref() == Some(&d.id))
                })
            }) {
                return Err(invalid("plan must consume every pending draw"));
            }
            if self.bounded && self.after_plan == Phase::View {
                self.finish_view(output)?;
                return Ok(vec![]);
            }
            self.phase = self.after_plan.clone();
            self.schedule()?;
            return Ok(vec![]);
        }
        if self.bounded
            && self.jump()
            && (self.calls >= MAX_DETAILED_CALLS
                || self
                    .state
                    .free_characters(&self.catalog, &self.context.session.player_character)
                    .iter()
                    .any(|a| self.exhausted_actor(a)))
        {
            self.settle();
            return Ok(vec![]);
        }
        let draws = self.sample(&output.eligibility)?;
        let next_phase =
            if self.phase == Phase::Arrive || (self.phase == Phase::Update && !self.jump()) {
                Phase::View
            } else {
                Phase::Tick
            };
        if draws.is_empty() {
            if self.bounded && next_phase == Phase::View {
                self.finish_view(output)?;
                return Ok(draws);
            }
            self.phase = next_phase;
            self.schedule()?;
        } else {
            self.after_plan = next_phase;
            self.phase = Phase::Plan;
        }
        Ok(draws)
    }

    fn sample(&mut self, eligible: &[Eligibility]) -> Result<Vec<Draw>> {
        let free: BTreeSet<_> = self
            .state
            .free_characters(&self.catalog, &self.context.session.player_character)
            .into_iter()
            .collect();
        let actors: BTreeSet<_> = eligible.iter().map(|e| e.actor.clone()).collect();
        if free != actors
            || actors.len() != eligible.len()
            || eligible.iter().any(|e| e.reason.trim().is_empty())
        {
            return Err(invalid(
                "eligibility must cover exactly the currently unoccupied NPCs",
            ));
        }
        let mut result = vec![];
        for e in eligible {
            let generation = self
                .state
                .draws
                .iter()
                .filter(|d| d.actor == e.actor)
                .count();
            let digest = Sha256::digest(
                format!("{}\n{}\n{}", self.seed_material, e.actor, generation).as_bytes(),
            );
            let mut seed = [0u8; 32];
            seed.copy_from_slice(&digest);
            let id = format!("draw-{digest:x}");
            let draw =
                self.catalog
                    .draw(&e.actor, &e.motive_ids, id, &mut StdRng::from_seed(seed))?;
            self.state.record_draw(draw.clone())?;
            result.push(draw);
        }
        Ok(result)
    }

    fn schedule(&mut self) -> Result<()> {
        if self.phase != Phase::Tick {
            return Ok(());
        }
        if self.bounded && self.calls >= MAX_DETAILED_CALLS {
            self.settle();
            return Ok(());
        }
        let target = self
            .target
            .as_ref()
            .ok_or_else(|| invalid("missing time target"))?;
        if let Some(a) = self.state.due(target)?.first() {
            self.at.clone_from(&a.next_check_at);
        } else {
            self.at.clone_from(target);
            if self.catching_up {
                self.catching_up = false;
                self.target = None;
                self.phase = Phase::Reconcile;
            } else {
                self.phase = Phase::Arrive;
            }
        }
        Ok(())
    }

    fn validate_view(&self, view: &WriterView) -> Result<()> {
        if timestamp(&view.current_time)? != timestamp(&self.at)?
            || view.player_boundary.trim().is_empty()
        {
            return Err(invalid("view requires boundary time and player constraint"));
        }
        let mut actors = BTreeSet::new();
        for c in &view.foreground_candidates {
            if !self.catalog.characters.contains(&c.actor)
                || c.actor == self.context.session.player_character
                || !actors.insert(&c.actor)
                || [
                    &c.intent,
                    &c.appraisal,
                    &c.action,
                    &c.topology_change,
                    &c.perception_basis,
                ]
                .iter()
                .any(|s| s.trim().is_empty())
                || c.targets.iter().collect::<BTreeSet<_>>().len() != c.targets.len()
                || c.targets.iter().any(|t| {
                    t == &c.actor
                        || (!self.catalog.characters.contains(t)
                            && t != &self.context.session.player_character)
                })
            {
                return Err(invalid(
                    "foreground requires unique NPC actors, valid targets and concrete initiative",
                ));
            }
            if let Some(id) = &c.activity_id
                && !self.state.activities.iter().any(|a| {
                    &a.id == id
                        && a.status.ongoing()
                        && a.participants
                            .iter()
                            .any(|p| p.actor == c.actor && p.released_at.is_none())
                })
            {
                return Err(invalid(
                    "foreground activity must belong to its active participant",
                ));
            }
        }
        let mut ids = BTreeSet::new();
        for a in &view.visible_activities {
            if !ids.insert(&a.activity_id)
                || a.observation.trim().is_empty()
                || a.perception_basis.trim().is_empty()
                || !self.state.activities.iter().any(|s| s.id == a.activity_id)
            {
                return Err(invalid(
                    "visible activity requires a real id and perception basis",
                ));
            }
        }
        ids.clear();
        for id in &view.visible_event_ids {
            let event = self
                .state
                .events
                .iter()
                .find(|e| &e.id == id)
                .ok_or_else(|| invalid("unknown visible event"))?;
            if !ids.insert(id)
                || !event
                    .known_by
                    .contains(&self.context.session.player_character)
            {
                return Err(invalid(
                    "writer cannot learn player-unknown events as facts",
                ));
            }
        }
        Ok(())
    }

    pub fn writer_input(&self) -> Result<String> {
        if let Some(v) = &self.background_done {
            return Ok(format!(
                "\n\n## 后台已发生的可感知变化与独立 Drama 方向\n{}",
                serde_json::to_string(&serde_json::json!({
                    "current_time":v.background.target_time,"foreground":v.background.foreground,"visible_changes":v.background.visible,
                    "drama_directions":self.state.drama_v2.as_ref().map(|s|s.writer_brief(self.context.transcript.len()+1)),
                    "boundary":"未选人物仍可参与。后台变化已发生，仅可感知部分能进入正文；不重新表演离屏经过。先承接玩家，不代替玩家决定。没有背景更新不表示人物冻结。创作方向结束不取消事实与承诺。"
                }))?
            ));
        }
        let view = self
            .view
            .as_ref()
            .ok_or_else(|| invalid("planner has not finished"))?;
        let events: Vec<_> = self
            .state
            .events
            .iter()
            .filter(|e| view.visible_event_ids.contains(&e.id))
            .collect();
        // Author knowledge is separate from player knowledge. Only expose intentions
        // of visible activities or the selected initiative, not everybody's schedule.
        let author_activities: Vec<_> = self
            .state
            .activities
            .iter()
            .filter(|a| {
                a.status.ongoing()
                    && (view
                        .visible_activities
                        .iter()
                        .any(|v| v.activity_id == a.id)
                        || self
                            .selected_foreground
                            .as_ref()
                            .and_then(|c| c.activity_id.as_ref())
                            == Some(&a.id))
            })
            .map(|a| {
                let motives: Vec<_> = a
                    .participants
                    .iter()
                    .filter(|p| p.released_at.is_none())
                    .filter_map(|p| {
                        let draw = self
                            .state
                            .draws
                            .iter()
                            .find(|d| Some(&d.id) == p.draw_id.as_ref())?;
                        let motive = self
                            .catalog
                            .motives
                            .iter()
                            .find(|m| m.id == draw.selected)?;
                        Some(serde_json::json!({"actor":p.actor,"motive":motive.description}))
                    })
                    .collect();
            serde_json::json!({"activity_id":a.id,"participants":a.participants.iter().filter(|p| p.released_at.is_none()).map(|p| &p.actor).collect::<Vec<_>>(),"goal":a.goal,"phase":a.phase,
                "continuation":a.continuation,"completion_condition":a.completion_condition,
                "player_dependency":a.player_dependency,"motives":motives})
            })
            .collect();
        let mut visible_view = serde_json::to_value(view)?;
        visible_view
            .as_object_mut()
            .unwrap()
            .remove("foreground_candidates");
        visible_view.as_object_mut().unwrap().remove("drama");
        visible_view.as_object_mut().unwrap().remove("drama_v2");
        if self.drama_config.is_some() {
            visible_view
                .as_object_mut()
                .unwrap()
                .remove("opportunities");
            let intentions: Vec<_> = author_activities
                .into_iter()
                .map(|mut a| {
                    a.as_object_mut().unwrap().remove("continuation");
                    a.as_object_mut().unwrap().remove("motives");
                    a
                })
                .collect();
            return Ok(format!(
                "\n\n## 持续行动现场与 Drama Designer\n{}",
                serde_json::to_string(&serde_json::json!({
                    "view":visible_view,"observed_events":events,"author_only_intentions":intentions,
                    "drama_combination":self.state.drama.as_ref().and_then(|s| s.current.as_ref()),
                    "drama_directions":self.state.drama_v2.as_ref().map(|s| s.writer_brief(self.context.transcript.len() + 1)),
                    "author_boundary":"只传递现有活动与事实。组合是跨轮创作方向，不是事实、台词或行动剧本；先承接玩家，具体事件由 Writer 创造，未选人物仍可参与。条件不成立不得强迫误解或失真，未变化侧面不必重演。"
                }))?
            ));
        }
        Ok(format!(
            "\n\n## 持续行动现场（动机要落实为行动；未变化的行动无需重演）\n{}",
            serde_json::to_string(
                &serde_json::json!({"view":visible_view,"observed_events":events,
                "selected_foreground":self.selected_foreground,"author_only_intentions":author_activities,
                "author_boundary":"创作后台意图，不是玩家或其他人物已知事实；未来联合行动是计划，不是历史。承接直接回应后落实选中的主动行动，不强加第二焦点，不代写玩家。"})
            )?
        ))
    }

    pub fn authoritative_input(&self) -> Result<String> {
        Ok(format!(
            "\n\n## 持续行动世界状态（含离屏事实；不得因此让玩家或角色全知）\n{}",
            serde_json::to_string(&self.state)?
        ))
    }
}
