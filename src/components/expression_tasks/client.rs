//! One protocol for configured task instances; the model only classifies.
//! Raw wire DTOs stay private inside this boundary module.
use super::policy::Label;
use crate::{Result, components::error::Error};
use nekos_inference::{
    LogicalContext,
    types::{CallOptions, ModelOutput, StructuredClient, StructuredRequest, execute_typed},
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

// Wire DTOs are private to this boundary module and omit `///` doc comments so
// internal notes never leak into the model-facing JSON Schema.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Detection {
    actor: String,
    turn: String,
    present: bool,
    evidence: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct RuleResult {
    rule_id: String,
    results: Vec<Detection>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Recognition {
    rules: Vec<RuleResult>,
}

/// Opaque raw model response from an expression recognition call.
///
/// Semantic acceptance must pass through `Request::execute` or `Request::accept_raw`.
///
/// ```compile_fail
/// use nekos::components::expression_tasks::client::RawRecognition;
/// fn deserialize_raw(raw: &str) -> RawRecognition {
///     serde_json::from_str(raw).unwrap()
/// }
/// ```
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(transparent)]
pub struct RawRecognition(Recognition);

impl RawRecognition {
    pub fn is_empty(&self) -> bool {
        self.0.rules.is_empty()
    }
}

pub fn recognition_schema() -> Result<serde_json::Value> {
    Ok(serde_json::to_value(schemars::schema_for!(Recognition))?)
}

pub async fn recognize(
    client: &dyn StructuredClient,
    instructions: &str,
    context: LogicalContext,
) -> Result<ModelOutput<RawRecognition>> {
    let request = StructuredRequest {
        name: "expression_task_recognition_v1".into(),
        instructions: instructions.into(),
        input: context.input.clone(),
        logical_context: Some(context),
        schema: recognition_schema()?,
        options: CallOptions::default(),
    };
    Ok(execute_typed::<Recognition>(client, request)
        .await?
        .into_completion()
        .map(RawRecognition))
}

pub(super) fn decode_raw(value: serde_json::Value) -> Result<RawRecognition> {
    Ok(RawRecognition(serde_json::from_value(value)?))
}

pub(super) fn check_recognition(
    expected: &BTreeMap<String, BTreeSet<String>>,
    speech: &BTreeMap<String, String>,
    raw: &RawRecognition,
) -> Result<Vec<Label>> {
    let invalid = || {
        Error::InvalidModelOutput(
            "expression task: require exact rule/actor/turn coverage and verbatim speech evidence"
                .into(),
        )
    };
    let mut seen_rules = BTreeSet::new();
    let mut seen_pairs = BTreeSet::new();
    let mut labels = vec![];
    for r in &raw.0.rules {
        if !expected.contains_key(&r.rule_id) || !seen_rules.insert(r.rule_id.as_str()) {
            return Err(invalid().into());
        }
        for d in &r.results {
            if d.turn != "current"
                || !expected[&r.rule_id].contains(&d.actor)
                || !seen_pairs.insert((r.rule_id.as_str(), d.actor.as_str()))
                || (d.present
                    && (d.evidence.trim().is_empty() || !speech[&d.actor].contains(&d.evidence)))
                || (!d.present && !d.evidence.is_empty())
            {
                return Err(invalid().into());
            }
            labels.push(Label::checked(
                r.rule_id.clone(),
                d.actor.clone(),
                d.present,
                d.evidence.clone(),
            )?);
        }
    }
    for (rule, actors) in expected {
        if !seen_rules.contains(rule.as_str())
            || actors
                .iter()
                .any(|a| !seen_pairs.contains(&(rule.as_str(), a.as_str())))
        {
            return Err(invalid().into());
        }
    }
    Ok(labels)
}
