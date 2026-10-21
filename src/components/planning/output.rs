use crate::components::planning::drama::AppearanceBatch;
use crate::components::planning::drama::InterventionAssessment;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
// Structured world-planning results and their model-facing projections.
/// Structured planning data, kept separate from prompt formatting throughout review.
#[derive(Debug, Clone)]
pub struct WorldInputs {
    background: crate::components::planning::background::BackgroundUpdate,
    timing: Option<TimingContract>,
}
#[derive(Debug, Clone)]
pub struct TimingContract {
    previous_time: String,
    narrative_start: String,
}
impl WorldInputs {
    pub fn from_background(
        background: crate::components::planning::background::BackgroundUpdate,
    ) -> Self {
        Self {
            background,
            timing: None,
        }
    }
    #[must_use]
    pub fn with_timing(mut self, previous_time: &str, narrative_start: &str) -> Self {
        self.timing = Some(TimingContract {
            previous_time: previous_time.to_owned(),
            narrative_start: narrative_start.to_owned(),
        });
        self
    }
    pub fn background(&self) -> &crate::components::planning::background::BackgroundUpdate {
        &self.background
    }
    pub fn timing(&self) -> Option<&TimingContract> {
        self.timing.as_ref()
    }
}
impl TimingContract {
    pub fn previous_time(&self) -> &str {
        &self.previous_time
    }
    pub fn narrative_start(&self) -> &str {
        &self.narrative_start
    }
}

/// Tentative planning product with a private world representation.
///
/// ```compile_fail
/// use nekos::components::planning::PlannedWorld;
/// fn mutate(plan: &mut PlannedWorld) {
///     plan.snapshot.drama = None;
/// }
/// ```
#[derive(Debug, Clone)]
pub struct PlannedWorld {
    pub(super) snapshot: crate::components::planning::world::WorldState,
    pub(super) inputs: WorldInputs,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
/// Merge of independent planning results, accepted atomically.
pub struct WorldPlanningUpdate {
    pub background: crate::components::planning::background::BackgroundUpdate,
    pub drama: Option<InterventionAssessment>,
    pub appearances: Vec<AppearanceBatch>,
}

/// Facts and dramatic opportunities intentionally made available to Writing.
#[derive(Serialize)]
pub struct WritingView<'a> {
    pub current_time: &'a str,
    pub foreground: &'a [String],
    pub visible_changes: &'a [super::background::Perceptible],
    pub drama_directions: Option<super::drama::brief::WriterBrief<'a>>,
}

/// Authoritative facts and provisional proposals intentionally made available to Review.
#[derive(Serialize)]
pub struct ReviewView<'a> {
    version: u32,
    through_time: &'a Option<String>,
    observed_through_turn_id: &'a Option<String>,
    background: &'a super::background::BackgroundState,
    drama: Option<super::drama::projection::StateView<'a>>,
}

impl WorldInputs {
    pub fn writing_view<'a>(
        &'a self,
        snapshot: Option<&'a super::world::WorldState>,
        turn: usize,
    ) -> WritingView<'a> {
        WritingView {
            current_time: &self.background.target_time,
            foreground: &self.background.foreground,
            visible_changes: &self.background.visible,
            drama_directions: snapshot
                .and_then(|s| s.drama.as_ref())
                .map(|s| s.writer_projection(turn)),
        }
    }
}
impl super::world::WorldState {
    pub fn review_view(&self) -> ReviewView<'_> {
        ReviewView {
            version: self.version,
            through_time: &self.through_time,
            observed_through_turn_id: &self.observed_through_turn_id,
            background: &self.background,
            drama: self.drama.as_ref().map(|s| s.model_view()),
        }
    }
}
impl PlannedWorld {
    /// Apply accepted review feedback to the tentative plan, preserving established facts.
    #[must_use]
    pub fn with_feedback(mut self, records: &[super::proposals::RejectionRecord]) -> Self {
        if let Some(state) = self.snapshot.drama.as_mut() {
            super::proposals::apply(state, records);
        }
        self
    }

    pub(in crate::components) fn into_commit(self) -> PlanningCommit {
        PlanningCommit {
            snapshot: self.snapshot,
        }
    }
}

/// A tentative review copy. Only Planning can inspect or mutate its world representation.
pub struct PlanReview {
    plan: Option<PlannedWorld>,
    proposals: super::proposals::ProposalCatalog,
    rejections: Vec<super::proposals::RejectionRecord>,
    previous_rejections: usize,
    turn: usize,
}
impl PlanReview {
    pub fn new(plan: Option<&PlannedWorld>, turn: usize) -> Self {
        let plan = plan.cloned();
        let drama = plan.as_ref().and_then(|p| p.snapshot.drama.as_ref());
        let proposals = super::proposals::ProposalCatalog::new(
            drama
                .map(|s| super::proposals::catalog(s, turn))
                .unwrap_or_default(),
        );
        let rejections = drama
            .map(|s| s.creative.proposal_rejections.clone())
            .unwrap_or_default();
        let previous_rejections = rejections.len();
        Self {
            plan,
            proposals,
            rejections,
            previous_rejections,
            turn,
        }
    }
    pub fn proposals(&self) -> &super::proposals::ProposalCatalog {
        &self.proposals
    }
    pub fn rejections(&self) -> &[super::proposals::RejectionRecord] {
        &self.rejections
    }
    pub fn new_rejections(&self) -> &[super::proposals::RejectionRecord] {
        &self.rejections[self.previous_rejections..]
    }
    pub fn merge_feedback(
        &mut self,
        source: &str,
        rejections: &super::proposals::Rejections<super::proposals::RejectionsChecked>,
    ) -> crate::components::error::Result<()> {
        if !rejections.belongs_to(&self.proposals) {
            return Err(crate::components::error::Error::InvalidModelOutput(
                "feedback belongs to a different proposal catalog".into(),
            ));
        }
        rejections.merge_into(&mut self.rejections, source, self.turn);
        Ok(())
    }
    pub fn refresh(&mut self) {
        if let Some(state) = self.plan.as_mut().and_then(|p| p.snapshot.drama.as_mut()) {
            super::proposals::apply(state, &self.rejections[self.previous_rejections..]);
        }
    }
    pub fn inputs(&self) -> Option<&WorldInputs> {
        self.plan.as_ref().map(|p| &p.inputs)
    }
    pub fn writing_view(&self) -> Option<WritingView<'_>> {
        self.plan
            .as_ref()
            .map(|p| p.inputs.writing_view(Some(&p.snapshot), self.turn))
    }
    pub fn review_view(&self) -> Option<ReviewView<'_>> {
        self.plan.as_ref().map(|p| p.snapshot.review_view())
    }
}

/// Planning's prepared persistence payload; consumers use its timeline contract and codec.
#[derive(Debug, Clone)]
pub struct PlanningCommit {
    snapshot: super::world::WorldState,
}
impl PlanningCommit {
    pub fn settled_time(&self) -> Option<&str> {
        self.snapshot.through_time.as_deref()
    }
    pub(crate) fn into_document(
        self,
    ) -> Result<crate::contracts::persistence::Document, crate::contracts::persistence::DocumentError>
    {
        crate::contracts::persistence::Document::encode(
            crate::repository::WORLD,
            self.snapshot.version,
            &self.snapshot,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::components::context::CommittedContext;
    use crate::components::planning::proposals::{ProposalRejection, RejectionScope, Rejections};
    use crate::components::planning::{
        background::BackgroundUpdate, drama::events::*, world::WorldState,
    };
    use crate::components::turns::PreparedTurn;
    use crate::components::writing::TurnDraft;
    use crate::contracts::persistence::Session;

    const NOW: &str = "2026-10-20T12:00:00Z";

    fn plan(at: &str) -> PlannedWorld {
        PlannedWorld {
            snapshot: WorldState {
                through_time: Some(at.into()),
                ..WorldState::default()
            },
            inputs: WorldInputs::from_background(BackgroundUpdate {
                target_time: at.into(),
                foreground: vec!["a".into()],
                updates: vec![],
                visible: vec![],
            })
            .with_timing(NOW, at),
        }
    }

    #[test]
    fn feedback_updates_views_and_commit_without_modifying_original_plan_or_facts() {
        let mut plan = plan(NOW);
        let drama = plan.snapshot.drama.as_mut().unwrap();
        drama.creative.events.push(ActualEvent {
            id: "event".into(),
            source_direction: None,
            actors: vec!["a".into()],
            cause: "established cause".into(),
            matter: "established fact".into(),
            changes: vec![],
            unresolved: vec![],
            player_dependency: None,
            status: EventStatus::Completed,
            evidence: vec![Citation { turn: 1 }],
        });
        drama.creative.hooks.push(Hook {
            id: "hook".into(),
            event_id: "event".into(),
            proposal: HookCandidate {
                detail: "established detail".into(),
                existing_evidence: None,
                future_direction: "future opportunity".into(),
                earliest_time: None,
                required_conditions: vec![],
                invalidating_conditions: vec![],
            },
            status: HookStatus::Ready,
            evidence: vec![Citation { turn: 2 }],
            ready_since: Some(3),
            created_turn: 2,
            reason: "ready".into(),
        });
        drama.creative.selected_payoff = Some(SelectedPayoff {
            hook_id: "hook".into(),
            opening: Opening {
                beginning: "rejected opening".into(),
                new_details: vec![],
                actors: vec!["a".into()],
                selection_actors: vec!["a".into()],
                unresolved: "next".into(),
            },
        });
        let original = plan.snapshot.clone();
        let mut review = PlanReview::new(Some(&plan), 3);
        let mut another_review = PlanReview::new(Some(&plan), 3);
        let checked = Rejections::new(vec![ProposalRejection {
            proposal_ref: "payoff:hook:turn-3".into(),
            scope: RejectionScope::CurrentProposal,
            faulty_premise: "incorrect premise".into(),
            basis: "established evidence".into(),
        }])
        .check(review.proposals(), true)
        .unwrap();
        assert!(another_review.merge_feedback("audit", &checked).is_err());
        assert!(another_review.rejections().is_empty());
        review.merge_feedback("audit", &checked).unwrap();
        review.refresh();
        review.refresh();
        for view in [
            serde_json::to_string(&review.writing_view()).unwrap(),
            serde_json::to_string(&review.review_view()).unwrap(),
        ] {
            assert!(!view.contains("rejected opening"));
        }
        assert_eq!(plan.snapshot, original);
        let document = plan
            .with_feedback(review.new_rejections())
            .into_commit()
            .into_document()
            .unwrap();
        let committed: WorldState = document.decode(16).unwrap();
        let creative = &committed.drama.unwrap().creative;
        let before = &original.drama.unwrap().creative;
        assert_eq!(creative.events, before.events);
        assert_eq!(creative.hooks, before.hooks);
        assert!(creative.selected_payoff.is_none());
        assert_eq!(creative.proposal_rejections.len(), 1);
    }

    #[test]
    fn turn_completion_checks_timeline_and_preserves_planning_document() {
        let context = CommittedContext {
            session: Session {
                id: "session".into(),
                player_character: "player".into(),
                scene_id: None,
                fork_origin: None,
                last_turn_id: None,
                context_revision: 0,
            },
            current_time: NOW.into(),
            scene_context: String::new(),
            transcript: vec![],
            character_canon: String::new(),
        };
        let draft = TurnDraft {
            elapsed_minutes: 2,
            narrative: "a: hello".into(),
            options: vec![],
        };
        for at in ["2026-10-20T11:59:00Z", "invalid"] {
            assert!(PreparedTurn::new(&context, draft.clone(), Some(plan(at))).is_err());
        }
        for (planned, expected_end) in [
            (None, "2026-10-20T12:02:00Z"),
            (Some(plan(NOW)), "2026-10-20T12:02:00Z"),
            (Some(plan("2026-10-20T12:10:00Z")), "2026-10-20T12:12:00Z"),
        ] {
            let original = planned.as_ref().map(|p| p.snapshot.clone());
            let (world, end, result) = PreparedTurn::new(&context, draft.clone(), planned)
                .unwrap()
                .into_parts();
            assert_eq!(end, expected_end);
            assert_eq!(result, draft);
            let decoded =
                world.map(|p| p.into_document().unwrap().decode::<WorldState>(16).unwrap());
            assert_eq!(decoded, original);
        }
    }
}
