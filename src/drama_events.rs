//! Actual events and provisional setups are not creative-direction slots or world facts.
use crate::{Error, Result, drama::pick, world::timestamp};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

fn invalid(s: &str) -> Error {
    Error::InvalidModelOutput(format!("drama events: {s}"))
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default, deny_unknown_fields)]
pub struct DesignerConfig {
    pub candidate_count: usize,
    pub recent_events: usize,
    pub timeout_seconds: u64,
    pub instructions: String,
}
impl Default for DesignerConfig {
    fn default() -> Self {
        Self {
            candidate_count: 5,
            recent_events: 8,
            timeout_seconds: 180,
            instructions: include_str!("../prompts/nekopara-event-designer.md").into(),
        }
    }
}
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Citation {
    pub turn: usize,
    pub quote: String,
}
impl Citation {
    pub fn validate(&self, committed: &[(usize, String)]) -> Result<()> {
        if self.quote.trim().is_empty()
            || !committed
                .iter()
                .any(|(n, text)| *n == self.turn && text.contains(&self.quote))
        {
            return Err(invalid(
                "evidence must quote exact committed text on this branch",
            ));
        }
        Ok(())
    }
}
#[derive(Debug, Clone, Copy, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum EventStatus {
    Active,
    Waiting,
    Completed,
    Interrupted,
}
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ActualEvent {
    pub id: String,
    pub source_direction: Option<String>,
    pub actors: Vec<String>,
    pub cause: String,
    pub matter: String,
    pub changes: Vec<String>,
    pub unresolved: Vec<String>,
    pub player_dependency: Option<String>,
    pub status: EventStatus,
    pub evidence: Vec<Citation>,
}
#[derive(Debug, Clone, Copy, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum HookStatus {
    Proposed,
    Established,
    Ready,
    Recovered,
    Invalidated,
}
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct HookReview {
    pub id: String,
    pub status: HookStatus,
    pub evidence: Vec<Citation>,
    pub reason: String,
}
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq, Default)]
#[serde(deny_unknown_fields)]
pub struct FactReview {
    pub events: Vec<ActualEvent>,
    pub hooks: Vec<HookReview>,
}
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Opening {
    pub beginning: String,
    pub new_details: Vec<String>,
    pub actors: Vec<String>,
    pub selection_actors: Vec<String>,
    pub unresolved: String,
}
impl Opening {
    pub fn validate(&self, foreground: &[String], required: &[String]) -> bool {
        !self.beginning.trim().is_empty()
            && !self.unresolved.trim().is_empty()
            && !self.actors.is_empty()
            && self.actors.iter().all(|a| foreground.contains(a))
            && self.selection_actors.iter().all(|a| required.contains(a))
            && required
                .iter()
                .all(|a| self.selection_actors.contains(a) && self.actors.contains(a))
            && self.actors.iter().collect::<BTreeSet<_>>().len() == self.actors.len()
    }
}
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Openings {
    pub candidates: Vec<Opening>,
}
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct HookCandidate {
    pub detail: String,
    pub existing_evidence: Option<Citation>,
    pub future_direction: String,
    pub earliest_time: Option<String>,
    pub required_conditions: Vec<String>,
    pub invalidating_conditions: Vec<String>,
}
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EventHooks {
    pub event_id: String,
    pub candidates: Vec<HookCandidate>,
}
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct HookProposals {
    pub events: Vec<EventHooks>,
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Hook {
    pub id: String,
    pub event_id: String,
    pub proposal: HookCandidate,
    pub status: HookStatus,
    pub evidence: Vec<Citation>,
    pub ready_since: Option<usize>,
    pub created_turn: usize,
    pub reason: String,
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct CreativeState {
    pub events: Vec<ActualEvent>,
    pub hooks: Vec<Hook>,
    pub setup_attempted: Vec<String>,
    pub selected_payoff: Option<String>,
    pub payoff_opening: Option<Opening>,
    pub opening_trace: Option<serde_json::Value>,
}
impl CreativeState {
    #[allow(clippy::too_many_lines)]
    pub fn reconcile(
        &mut self,
        review: &FactReview,
        committed: &[(usize, String)],
        characters: &[String],
        at: &str,
        turn: usize,
    ) -> Result<()> {
        let mut next = self.clone();
        let ids: BTreeSet<_> = review.events.iter().map(|e| &e.id).collect();
        if ids.len() != review.events.len()
            || next
                .events
                .iter()
                .filter(|e| matches!(e.status, EventStatus::Active | EventStatus::Waiting))
                .any(|e| !ids.contains(&e.id))
        {
            return Err(invalid("cover each ongoing actual event exactly once"));
        }
        for e in &review.events {
            if e.id.trim().is_empty()
                || e.cause.trim().is_empty()
                || e.matter.trim().is_empty()
                || e.evidence.is_empty()
                || e.actors.is_empty()
                || e.actors.iter().collect::<BTreeSet<_>>().len() != e.actors.len()
                || e.actors.iter().any(|a| !characters.contains(a))
                || (matches!(e.status, EventStatus::Active | EventStatus::Waiting)
                    && e.unresolved.is_empty())
                || (e.status == EventStatus::Waiting
                    && e.player_dependency
                        .as_ref()
                        .is_none_or(|s| s.trim().is_empty()))
            {
                return Err(invalid(
                    "actual event needs actors, cause, concrete matter, evidence and actual unresolved dependency",
                ));
            }
            for cite in &e.evidence {
                cite.validate(committed)?;
            }
            if let Some(old) = next.events.iter_mut().find(|old| old.id == e.id) {
                if matches!(
                    old.status,
                    EventStatus::Completed | EventStatus::Interrupted
                ) && old != e
                {
                    return Err(invalid("cannot reopen or rewrite a closed actual event"));
                }
                if old.evidence.iter().any(|c| !e.evidence.contains(c))
                    || old.source_direction != e.source_direction
                {
                    return Err(invalid(
                        "event provenance and established evidence cannot be erased",
                    ));
                }
                *old = e.clone();
            } else {
                next.events.push(e.clone());
            }
        }
        let expected: BTreeSet<_> = next
            .hooks
            .iter()
            .filter(|h| !matches!(h.status, HookStatus::Recovered | HookStatus::Invalidated))
            .map(|h| &h.id)
            .collect();
        let actual: BTreeSet<_> = review.hooks.iter().map(|h| &h.id).collect();
        if expected != actual || actual.len() != review.hooks.len() {
            return Err(invalid("review every unresolved hook exactly once"));
        }
        for r in &review.hooks {
            let h = next.hooks.iter_mut().find(|h| h.id == r.id).unwrap();
            if r.reason.trim().is_empty() {
                return Err(invalid("hook review needs qualification reason"));
            }
            for c in &r.evidence {
                c.validate(committed)?;
            }
            if h.evidence.iter().any(|c| !r.evidence.contains(c))
                || (h.status != HookStatus::Proposed && r.status == HookStatus::Proposed)
            {
                return Err(invalid("hook establishment evidence cannot be reset"));
            }
            if matches!(
                r.status,
                HookStatus::Established | HookStatus::Ready | HookStatus::Recovered
            ) && r.evidence.is_empty()
            {
                return Err(invalid(
                    "unperformed setup cannot be established or recovered",
                ));
            }
            if h.status == HookStatus::Proposed
                && r.evidence.iter().any(|c| c.turn < h.created_turn)
                && h.proposal.existing_evidence.is_none()
            {
                return Err(invalid(
                    "new setup detail cannot retroactively alter committed history",
                ));
            }
            if r.status == HookStatus::Recovered
                && !r.evidence.iter().any(|c| !h.evidence.contains(c))
            {
                return Err(invalid(
                    "payoff needs newly committed unfolding, not readiness alone",
                ));
            }
            if r.status == HookStatus::Ready
                && h.proposal.earliest_time.as_ref().is_some_and(|t| {
                    timestamp(t).is_ok_and(|t| timestamp(at).is_ok_and(|now| now < t))
                })
            {
                return Err(invalid("hook cannot be ready before its earliest time"));
            }
            h.status = r.status;
            h.evidence.clone_from(&r.evidence);
            h.reason.clone_from(&r.reason);
            if r.status == HookStatus::Ready {
                h.ready_since.get_or_insert(turn);
            }
        }
        next.selected_payoff = None;
        next.payoff_opening = None;
        *self = next;
        Ok(())
    }
    pub fn ready_hook(&self) -> Option<&Hook> {
        self.hooks
            .iter()
            .filter(|h| h.status == HookStatus::Ready)
            .min_by_key(|h| (h.ready_since, h.created_turn, &h.id))
    }
    pub fn closed_unattempted(&self) -> Vec<&ActualEvent> {
        self.events
            .iter()
            .filter(|e| {
                matches!(e.status, EventStatus::Completed | EventStatus::Interrupted)
                    && !self.setup_attempted.contains(&e.id)
            })
            .collect()
    }
    pub fn recent(&self, limit: usize) -> Vec<&ActualEvent> {
        let mut events: Vec<_> = self.events.iter().collect();
        events.sort_by_key(|e| e.evidence.iter().map(|c| c.turn).min());
        events.into_iter().rev().take(limit).collect()
    }
    pub fn accept_hooks(
        &mut self,
        proposals: &HookProposals,
        committed: &[(usize, String)],
        count: usize,
        seed: &str,
        turn: usize,
    ) -> Result<()> {
        let expected: BTreeSet<_> = self
            .closed_unattempted()
            .iter()
            .map(|e| e.id.clone())
            .collect();
        let actual: BTreeSet<_> = proposals
            .events
            .iter()
            .map(|e| e.event_id.clone())
            .collect();
        if actual != expected
            || actual.len() != proposals.events.len()
            || proposals.events.iter().any(|e| e.candidates.len() > count)
        {
            return Err(invalid(
                "setup proposals must cover exactly the newly closed events",
            ));
        }
        let mut next = self.clone();
        for p in &proposals.events {
            let mut details = BTreeSet::new();
            let valid: Vec<_> = p
                .candidates
                .iter()
                .filter(|c| {
                    details.insert(c.detail.trim())
                        && !c.detail.trim().is_empty()
                        && !c.future_direction.trim().is_empty()
                        && !c.required_conditions.is_empty()
                        && c.required_conditions.iter().all(|s| !s.trim().is_empty())
                        && c.earliest_time
                            .as_ref()
                            .is_none_or(|t| timestamp(t).is_ok())
                        && c.existing_evidence
                            .as_ref()
                            .is_none_or(|c| c.validate(committed).is_ok())
                })
                .collect();
            if !valid.is_empty() {
                let (index, _) = pick(
                    seed,
                    &format!("setup-{}", p.event_id),
                    &vec![1; valid.len()],
                );
                let proposal = valid[index].clone();
                let evidence: Vec<_> = proposal.existing_evidence.clone().into_iter().collect();
                next.hooks.push(Hook {
                    id: format!("hook-{}-{turn}", p.event_id),
                    event_id: p.event_id.clone(),
                    status: if evidence.is_empty() {
                        HookStatus::Proposed
                    } else {
                        HookStatus::Established
                    },
                    evidence,
                    proposal,
                    ready_since: None,
                    created_turn: turn,
                    reason: "optional authored setup, not future fact".into(),
                });
            }
            next.setup_attempted.push(p.event_id.clone());
        }
        *self = next;
        Ok(())
    }
}
