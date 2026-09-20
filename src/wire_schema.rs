//! Provider-facing contracts; persisted runtime records retain their legacy shape.
use crate::runtime_types::{ContingencyNode, DirectorPlan};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ContingencyPlanWire {
    pub contingencies: Vec<ContingencyNode>,
}

impl From<ContingencyPlanWire> for DirectorPlan {
    fn from(wire: ContingencyPlanWire) -> Self {
        let mut plan = Self::no_roll("social belongs to the facet scheduler");
        plan.contingencies = wire.contingencies;
        plan
    }
}

pub fn specialize_audit(schema: &mut Value, lane: &str) {
    let name = lane
        .strip_prefix("audit:")
        .and_then(|s| s.split(':').next())
        .or_else(|| lane.strip_prefix("audit_"));
    let Some(name) = name else {
        return;
    };
    if ![
        "continuity_reality",
        "provenance_authority",
        "stable_character",
        "response_selection_drift",
        "conditional_performance",
        "interaction_continuity",
        "director_fulfillment",
    ]
    .contains(&name)
    {
        return;
    }
    let mut omit = Vec::new();
    if name != "continuity_reality" {
        omit.push("elapsed_minutes");
    }
    if name != "director_fulfillment" {
        omit.push("performed_directions");
    }
    if name == "response_selection_drift" {
        omit.push("director_rejections");
    }
    if let Some(props) = schema.get_mut("properties").and_then(Value::as_object_mut) {
        for field in &omit {
            props.remove(*field);
        }
    }
    if let Some(required) = schema.get_mut("required").and_then(Value::as_array_mut) {
        required.retain(|v| !omit.contains(&v.as_str().unwrap_or("")));
    }
    // Once drift loses its veto field it no longer needs the rejection definitions.
    if name == "response_selection_drift"
        && let Some(defs) = schema.get_mut("$defs").and_then(Value::as_object_mut)
    {
        defs.remove("DirectorRejection");
        defs.remove("DirectorLane");
    }
}
