//! Actual events and provisional setups are not creative-direction slots or world facts.
use crate::components::error::Error;
use crate::components::error::Result;
use crate::components::planning::drama::pick;
use crate::components::turns::time::timestamp;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

fn invalid(s: &str) -> Error {
    Error::InvalidModelOutput(format!("drama events: {s}"))
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct CreativeTaskConfig {
    pub candidate_count: usize,
    pub recent_events: usize,
    pub history_window: usize,
    pub timeout_seconds: u64,
    pub instructions: String,
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct CreativePlanningConfig {
    pub opening_review_enabled: bool,
    pub opening: CreativeTaskConfig,
    pub setups: CreativeTaskConfig,
    pub payoff: CreativeTaskConfig,
    pub review: CreativeTaskConfig,
    pub revision: CreativeTaskConfig,
}
impl Default for CreativePlanningConfig {
    fn default() -> Self {
        let generation = CreativeTaskConfig {
            candidate_count: 5,
            recent_events: 8,
            history_window: 8,
            timeout_seconds: 180,
            instructions: include_str!(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/prompts/planning/opening.md"
            ))
            .into(),
        };
        Self {
            opening_review_enabled: false,
            opening: generation.clone(),
            setups: CreativeTaskConfig {
                instructions: include_str!(concat!(
                    env!("CARGO_MANIFEST_DIR"),
                    "/prompts/planning/setups.md"
                ))
                .into(),
                ..generation.clone()
            },
            payoff: CreativeTaskConfig {
                instructions: include_str!(concat!(
                    env!("CARGO_MANIFEST_DIR"),
                    "/prompts/planning/payoff.md"
                ))
                .into(),
                ..generation.clone()
            },
            review: CreativeTaskConfig {
                candidate_count: 1,
                instructions: include_str!(concat!(
                    env!("CARGO_MANIFEST_DIR"),
                    "/prompts/nekopara-event-opening-review.md"
                ))
                .into(),
                ..generation.clone()
            },
            revision: CreativeTaskConfig {
                candidate_count: 1,
                instructions: include_str!(concat!(
                    env!("CARGO_MANIFEST_DIR"),
                    "/prompts/nekopara-event-opening-revision.md"
                ))
                .into(),
                ..generation
            },
        }
    }
}
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Citation {
    pub turn: usize,
}
impl Citation {
    pub fn validate(&self, committed: &[(usize, &str)]) -> Result<()> {
        if !committed.iter().any(|(n, _)| *n == self.turn) {
            return Err(invalid("evidence needs a committed turn on this branch"));
        }
        Ok(())
    }
}
#[derive(
    strum::VariantArray, Debug, Clone, Copy, Serialize, Deserialize, JsonSchema, PartialEq, Eq,
)]
#[serde(rename_all = "snake_case")]
pub enum EventStatus {
    Active,
    Paused,
    Waiting,
    Completed,
    Interrupted,
}
impl EventStatus {
    pub fn is_open(self) -> bool {
        matches!(self, Self::Active | Self::Paused | Self::Waiting)
    }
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
    /// Concrete unanswered requests, intentions or commitments, not unfinished activity labels.
    /// An active or paused activity may have no outstanding request.
    pub unresolved: Vec<String>,
    pub player_dependency: Option<String>,
    pub status: EventStatus,
    pub evidence: Vec<Citation>,
}
#[derive(
    strum::VariantArray, Debug, Clone, Copy, Serialize, Deserialize, JsonSchema, PartialEq, Eq,
)]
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
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct EventUpdate {
    pub id: String,
    pub status: EventStatus,
    pub changes: Vec<String>,
    pub unresolved: Vec<String>,
    pub player_dependency: Option<String>,
    pub evidence: Vec<Citation>,
}
impl From<ActualEvent> for EventUpdate {
    fn from(e: ActualEvent) -> Self {
        Self {
            id: e.id,
            status: e.status,
            changes: e.changes,
            unresolved: e.unresolved,
            player_dependency: e.player_dependency,
            evidence: e.evidence,
        }
    }
}
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq, Default)]
#[serde(deny_unknown_fields)]
pub struct FactReview {
    /// Newly created actual events only.
    pub events: Vec<ActualEvent>,
    pub event_updates: Vec<EventUpdate>,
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
        self.validate_payoff(foreground)
            && self.selection_actors.iter().all(|a| required.contains(a))
            && required
                .iter()
                .all(|a| self.selection_actors.contains(a) && self.actors.contains(a))
    }

    /// A payoff has no newly drawn facets; selection actors identify its initiators.
    pub fn validate_payoff(&self, foreground: &[String]) -> bool {
        !self.beginning.trim().is_empty()
            && !self.unresolved.trim().is_empty()
            && !self.actors.is_empty()
            && self.actors.iter().all(|a| foreground.contains(a))
            && self
                .selection_actors
                .iter()
                .all(|a| self.actors.contains(a))
            && self.selection_actors.iter().collect::<BTreeSet<_>>().len()
                == self.selection_actors.len()
            && self.actors.iter().collect::<BTreeSet<_>>().len() == self.actors.len()
    }
}
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Openings {
    pub candidates: Vec<Opening>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct OpeningReviewIssue {
    pub actor: String,
    pub issue: String,
    pub required_change: String,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(try_from = "OpeningReviewWire")]
#[schemars(with = "OpeningReviewWire")]
pub struct OpeningReview {
    pub issues: Vec<OpeningReviewIssue>,
}
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(rename = "OpeningReview")]
struct OpeningReviewWire {
    requires_revision: bool,
    issues: Vec<OpeningReviewIssue>,
}
impl TryFrom<OpeningReviewWire> for OpeningReview {
    type Error = String;
    fn try_from(w: OpeningReviewWire) -> std::result::Result<Self, String> {
        if w.requires_revision == w.issues.is_empty() {
            return Err("opening review verdict contradicts issues".into());
        }
        let review = Self { issues: w.issues };
        review.validate().map_err(|e| e.to_string())?;
        Ok(review)
    }
}

impl OpeningReview {
    pub fn requires_revision(&self) -> bool {
        !self.issues.is_empty()
    }
    pub fn validate(&self) -> Result<()> {
        if self.issues.iter().any(|i| {
            i.actor.trim().is_empty()
                || i.issue.trim().is_empty()
                || i.required_change.trim().is_empty()
        }) {
            return Err(invalid("opening review needs substantive issues"));
        }
        Ok(())
    }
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
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SelectedPayoff {
    pub hook_id: String,
    pub opening: Opening,
}
#[derive(Debug, Clone, Deserialize, PartialEq, Eq, Default)]
#[serde(try_from = "CreativeStateWire")]
pub struct CreativeState {
    pub proposal_rejections: Vec<crate::components::planning::proposals::RejectionRecord>,
    pub events: Vec<ActualEvent>,
    pub hooks: Vec<Hook>,
    pub setup_attempted_event_ids: Vec<String>,
    pub selected_payoff: Option<SelectedPayoff>,
    pub opening_trace: Option<serde_json::Value>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
struct CreativeStateWire {
    proposal_rejections: Vec<crate::components::planning::proposals::RejectionRecord>,
    events: Vec<ActualEvent>,
    hooks: Vec<Hook>,
    #[serde(rename = "setup_attempted")]
    setup_attempted_event_ids: Vec<String>,
    selected_payoff: Option<String>,
    payoff_opening: Option<Opening>,
    opening_trace: Option<serde_json::Value>,
}
impl TryFrom<CreativeStateWire> for CreativeState {
    type Error = String;
    fn try_from(w: CreativeStateWire) -> std::result::Result<Self, String> {
        let selected_payoff = match (w.selected_payoff, w.payoff_opening) {
            (None, None) => None,
            (Some(hook_id), Some(opening)) => Some(SelectedPayoff { hook_id, opening }),
            _ => return Err("selected payoff requires both hook id and opening".into()),
        };
        Ok(Self {
            proposal_rejections: w.proposal_rejections,
            events: w.events,
            hooks: w.hooks,
            setup_attempted_event_ids: w.setup_attempted_event_ids,
            selected_payoff,
            opening_trace: w.opening_trace,
        })
    }
}

impl CreativeState {
    #[allow(clippy::too_many_lines)]
    pub fn reconcile(
        &mut self,
        review: &FactReview,
        committed: &[(usize, &str)],
        characters: &[String],
        at: &str,
        turn: usize,
    ) -> Result<()> {
        *self = self
            .clone()
            .reconciled(review, committed, characters, at, turn)?;
        Ok(())
    }
    pub(crate) fn reconciled(
        mut self,
        review: &FactReview,
        committed: &[(usize, &str)],
        characters: &[String],
        at: &str,
        turn: usize,
    ) -> Result<Self> {
        self.update_event_ledger(review, committed, characters)?;
        self.update_hooks(review, committed, at, turn)?;
        self.clear_turn_selection();
        Ok(self)
    }
    fn update_event_ledger(
        &mut self,
        review: &FactReview,
        committed: &[(usize, &str)],
        characters: &[String],
    ) -> Result<()> {
        let ids: BTreeSet<_> = review
            .events
            .iter()
            .map(|e| &e.id)
            .chain(review.event_updates.iter().map(|e| &e.id))
            .collect();
        if ids.len() != review.events.len() + review.event_updates.len() {
            return Err(invalid("duplicate actual event creation/update"));
        }
        for e in &review.events {
            if e.id.trim().is_empty()
                || e.cause.trim().is_empty()
                || e.matter.trim().is_empty()
                || e.evidence.is_empty()
                || e.actors.is_empty()
                || e.actors.iter().collect::<BTreeSet<_>>().len() != e.actors.len()
                || e.actors.iter().any(|a| !characters.contains(a))
                || (e.status == EventStatus::Waiting && e.unresolved.is_empty())
                || (e.status == EventStatus::Waiting
                    && e.player_dependency
                        .as_ref()
                        .is_none_or(|s| s.trim().is_empty()))
            {
                return Err(invalid(
                    "actual event needs actors, cause, concrete matter and evidence; waiting needs a concrete player dependency",
                ));
            }
            for cite in &e.evidence {
                cite.validate(committed)?;
            }
            if self.events.iter().any(|old| old.id == e.id) {
                return Err(invalid("existing actual event needs an incremental update"));
            }
            self.events.push(e.clone());
        }
        for update in &review.event_updates {
            let old = self
                .events
                .iter_mut()
                .find(|e| e.id == update.id)
                .ok_or_else(|| invalid("update references unknown actual event"))?;
            let mut merged = old.clone();
            merged.status = update.status;
            merged.unresolved.clone_from(&update.unresolved);
            merged
                .player_dependency
                .clone_from(&update.player_dependency);
            for change in &update.changes {
                if change.trim().is_empty() {
                    return Err(invalid("empty event change"));
                }
                if !merged.changes.contains(change) {
                    merged.changes.push(change.clone());
                }
            }
            for citation in &update.evidence {
                citation.validate(committed)?;
                if !merged.evidence.contains(citation) {
                    merged.evidence.push(citation.clone());
                }
            }
            if matches!(
                old.status,
                EventStatus::Completed | EventStatus::Interrupted
            ) && old != &merged
            {
                return Err(invalid("cannot reopen or rewrite a closed actual event"));
            }
            if old != &merged && update.evidence.is_empty() {
                return Err(invalid("changed actual event needs committed evidence"));
            }
            if merged.status == EventStatus::Waiting
                && (merged.unresolved.is_empty()
                    || merged
                        .player_dependency
                        .as_ref()
                        .is_none_or(|s| s.trim().is_empty()))
            {
                return Err(invalid(
                    "waiting event needs a concrete unresolved player dependency",
                ));
            }
            *old = merged;
        }
        Ok(())
    }
    fn update_hooks(
        &mut self,
        review: &FactReview,
        committed: &[(usize, &str)],
        at: &str,
        turn: usize,
    ) -> Result<()> {
        let hook_ids: BTreeSet<_> = review.hooks.iter().map(|r| &r.id).collect();
        if hook_ids.len() != review.hooks.len() {
            return Err(invalid("duplicate hook update"));
        }
        for r in &review.hooks {
            let h = self
                .hooks
                .iter_mut()
                .find(|h| h.id == r.id)
                .ok_or_else(|| invalid("update references unknown hook"))?;
            if matches!(h.status, HookStatus::Recovered | HookStatus::Invalidated) {
                return Err(invalid("closed hook cannot be reviewed again"));
            }
            if r.reason.trim().is_empty() {
                return Err(invalid("hook review needs qualification reason"));
            }
            if r.status == HookStatus::Invalidated && r.evidence.is_empty() {
                return Err(invalid("hook invalidation needs committed evidence"));
            }
            for c in &r.evidence {
                c.validate(committed)?;
            }
            if h.status != HookStatus::Proposed && r.status == HookStatus::Proposed {
                return Err(invalid("hook establishment evidence cannot be reset"));
            }
            if matches!(
                r.status,
                HookStatus::Established | HookStatus::Ready | HookStatus::Recovered
            ) && h.evidence.is_empty()
                && r.evidence.is_empty()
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
            for citation in &r.evidence {
                if !h.evidence.contains(citation) {
                    h.evidence.push(citation.clone());
                }
            }
            h.reason.clone_from(&r.reason);
            if r.status == HookStatus::Ready {
                h.ready_since.get_or_insert(turn);
            }
        }
        Ok(())
    }
    fn clear_turn_selection(&mut self) {
        self.selected_payoff = None;
    }
    pub fn ready_hook(&self) -> Option<&Hook> {
        self.hooks
            .iter()
            .filter(|h| h.status == HookStatus::Ready && !self.hook_plan_blocked(&h.id))
            .min_by_key(|h| (h.ready_since, h.created_turn, &h.id))
    }
    pub fn closed_unattempted(&self) -> Vec<&ActualEvent> {
        self.events
            .iter()
            .filter(|e| {
                matches!(e.status, EventStatus::Completed | EventStatus::Interrupted)
                    && !self.setup_attempted_event_ids.contains(&e.id)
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
        committed: &[(usize, &str)],
        count: usize,
        seed: &str,
        turn: usize,
    ) -> Result<()> {
        let expected: BTreeSet<_> = self
            .closed_unattempted()
            .iter()
            .map(|e| e.id.as_str())
            .collect();
        let actual: BTreeSet<_> = proposals
            .events
            .iter()
            .map(|e| e.event_id.as_str())
            .collect();
        if actual != expected
            || actual.len() != proposals.events.len()
            || proposals.events.iter().any(|e| e.candidates.len() > count)
        {
            return Err(invalid(
                "setup proposals must cover exactly the newly closed events",
            ));
        }
        for p in &proposals.events {
            let mut details = BTreeSet::new();
            let valid: Vec<_> = p
                .candidates
                .iter()
                .filter(|c| {
                    details.insert(c.detail.trim())
                        && !c.detail.trim().is_empty()
                        && !c.future_direction.trim().is_empty()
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
                self.hooks.push(Hook {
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
            self.setup_attempted_event_ids.push(p.event_id.clone());
        }
        Ok(())
    }
}

pub fn validate_direction_events(
    status: &crate::components::planning::drama::Status,
    events: &[&crate::components::planning::drama::events::ActualEvent],
) -> Result<()> {
    use crate::components::planning::drama::Status;
    use crate::components::planning::drama::events::EventStatus;
    // Activity state is independent of outstanding requests. Pausing releases
    // creative emphasis without closing the event or withdrawing its requests.
    let live = |event: &&crate::components::planning::drama::events::ActualEvent| {
        matches!(event.status, EventStatus::Active | EventStatus::Waiting)
    };
    let valid = match status {
        Status::Active => events.iter().any(live),
        Status::Paused => {
            events
                .iter()
                .any(|event| event.status == EventStatus::Paused)
                && !events.iter().any(live)
        }
        Status::Waiting => events.iter().any(|event| {
            event.status == EventStatus::Waiting
                && !event.unresolved.is_empty()
                && event
                    .player_dependency
                    .as_ref()
                    .is_some_and(|s| !s.trim().is_empty())
        }),
        _ => true,
    };
    if !valid {
        return Err(invalid(
            "direction status must match related activity; paused cannot have live events, and waiting needs a player dependency",
        ));
    }
    Ok(())
}

impl Serialize for OpeningReview {
    fn serialize<S: serde::Serializer>(
        &self,
        serializer: S,
    ) -> std::result::Result<S::Ok, S::Error> {
        use serde::ser::SerializeStruct;
        let mut state = serializer.serialize_struct("OpeningReviewWire", 2)?;
        state.serialize_field("requires_revision", &self.requires_revision())?;
        state.serialize_field("issues", &self.issues)?;
        state.end()
    }
}

impl Serialize for CreativeState {
    fn serialize<S: serde::Serializer>(
        &self,
        serializer: S,
    ) -> std::result::Result<S::Ok, S::Error> {
        use serde::ser::SerializeStruct;
        let mut state = serializer.serialize_struct("CreativeStateWire", 7)?;
        state.serialize_field("proposal_rejections", &self.proposal_rejections)?;
        state.serialize_field("events", &self.events)?;
        state.serialize_field("hooks", &self.hooks)?;
        state.serialize_field("setup_attempted", &self.setup_attempted_event_ids)?;
        state.serialize_field(
            "selected_payoff",
            &self.selected_payoff.as_ref().map(|p| &p.hook_id),
        )?;
        state.serialize_field(
            "payoff_opening",
            &self.selected_payoff.as_ref().map(|p| &p.opening),
        )?;
        state.serialize_field("opening_trace", &self.opening_trace)?;
        state.end()
    }
}

#[cfg(test)]
mod direction_event_tests {
    use super::*;
    use crate::components::planning::drama::Status;
    use crate::components::planning::drama::events::ActualEvent;
    use crate::components::planning::drama::events::EventStatus;

    #[test]
    fn direction_status_tracks_activity_and_waiting_needs_player_choice() {
        assert!(validate_direction_events(&Status::Completed, &[]).is_ok());
        assert!(validate_direction_events(&Status::Active, &[]).is_err());
        assert!(validate_direction_events(&Status::Waiting, &[]).is_err());
        let mut event = ActualEvent {
            id: "event".into(),
            source_direction: Some("direction".into()),
            actors: vec!["香草".into()],
            cause: "询问床位".into(),
            matter: "比较住宿安排".into(),
            changes: vec![],
            unresolved: vec!["等待回答".into()],
            player_dependency: None,
            status: EventStatus::Active,
            evidence: vec![],
        };
        assert!(validate_direction_events(&Status::Active, &[&event]).is_ok());
        assert!(validate_direction_events(&Status::Waiting, &[&event]).is_err());
        event.status = EventStatus::Waiting;
        assert!(validate_direction_events(&Status::Waiting, &[&event]).is_err());
        event.player_dependency = Some("嘉祥选择床型".into());
        assert!(validate_direction_events(&Status::Waiting, &[&event]).is_ok());
        // Ending creative emphasis does not cancel the outstanding event.
        assert!(validate_direction_events(&Status::Completed, &[&event]).is_ok());
        event.unresolved.clear();
        assert!(validate_direction_events(&Status::Waiting, &[&event]).is_err());
        event.status = EventStatus::Active;
        assert!(validate_direction_events(&Status::Active, &[&event]).is_ok());
        event.status = EventStatus::Paused;
        assert!(validate_direction_events(&Status::Paused, &[&event]).is_ok());
        assert!(validate_direction_events(&Status::Active, &[&event]).is_err());
        event.status = EventStatus::Completed;
        assert!(validate_direction_events(&Status::Waiting, &[&event]).is_err());
    }
}

#[cfg(test)]
mod wire_tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn opening_review_checks_wire_verdict_before_deriving_it_from_issues() {
        let accepted = json!({"requires_revision":false,"issues":[]});
        let review: OpeningReview = serde_json::from_value(accepted.clone()).unwrap();
        assert!(!review.requires_revision());
        assert_eq!(serde_json::to_value(review).unwrap(), accepted);
        assert!(
            serde_json::from_value::<OpeningReview>(json!({"requires_revision":true,"issues":[]}))
                .is_err()
        );
        let revised = json!({"requires_revision":true,"issues":[{"actor":"a","issue":"contradiction","required_change":"repair"}]});
        let review: OpeningReview = serde_json::from_value(revised.clone()).unwrap();
        assert!(review.requires_revision());
        assert_eq!(serde_json::to_value(review).unwrap(), revised);
    }

    #[test]
    fn payoff_wire_preserves_pair_and_rejects_partial_selection() {
        let mut wire = serde_json::to_value(CreativeState::default()).unwrap();
        wire["selected_payoff"] = json!("hook");
        assert!(serde_json::from_value::<CreativeState>(wire.clone()).is_err());
        wire["payoff_opening"] = json!({"beginning":"begin","new_details":[],"actors":["a"],"selection_actors":["a"],"unresolved":"next"});
        let state: CreativeState = serde_json::from_value(wire.clone()).unwrap();
        assert_eq!(state.selected_payoff.as_ref().unwrap().hook_id, "hook");
        assert_eq!(serde_json::to_value(state).unwrap(), wire);
        wire["selected_payoff"] = json!(null);
        assert!(serde_json::from_value::<CreativeState>(wire).is_err());
    }
}
