//! Post-planning world products, review feedback boundary and commit encoding.
use crate::components::planning::output::{ReviewView, WorldInputs, WriterContracts, WritingView};
use crate::components::planning::state::{
    CheckedPlanningState, PlanningState, StoredPlanningState,
};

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
    snapshot: CheckedPlanningState,
    inputs: WorldInputs,
    writer_contracts: WriterContracts,
    payoff_backoff_schedule: Vec<usize>,
}

impl PlannedWorld {
    pub(crate) fn state(&self) -> &CheckedPlanningState {
        &self.snapshot
    }

    pub(super) fn new(
        snapshot: CheckedPlanningState,
        inputs: WorldInputs,
        writer_contracts: WriterContracts,
        payoff_backoff_schedule: Vec<usize>,
    ) -> Self {
        Self {
            snapshot,
            inputs,
            writer_contracts,
            payoff_backoff_schedule,
        }
    }

    pub(in crate::components) fn into_commit(self) -> PlanningCommit {
        PlanningCommit {
            snapshot: self.snapshot,
        }
    }
}

/// The tentative plan owned by review. Only Planning can inspect or mutate its world representation.
pub struct PlanReview {
    plan: Option<PlannedWorld>,
    proposals: crate::components::planning::proposals::ProposalCatalog,
    rejections: Vec<crate::components::planning::proposals::RejectionRecord>,
    previous_rejections: usize,
    turn: usize,
}

impl PlanReview {
    pub fn new(plan: Option<PlannedWorld>, turn: usize) -> Self {
        let drama = plan.as_ref().and_then(|p| p.snapshot.drama.as_ref());
        let proposals = crate::components::planning::proposals::ProposalCatalog::new(
            drama
                .map(|s| crate::components::planning::proposals::catalog(s, turn))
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

    pub fn into_parts(
        mut self,
    ) -> (
        Option<PlannedWorld>,
        Vec<crate::components::planning::proposals::RejectionRecord>,
    ) {
        self.refresh();
        self.rejections.drain(..self.previous_rejections);
        (self.plan, self.rejections)
    }

    pub fn proposals(&self) -> &crate::components::planning::proposals::ProposalCatalog {
        &self.proposals
    }

    pub fn rejections(&self) -> &[crate::components::planning::proposals::RejectionRecord] {
        &self.rejections
    }

    pub fn new_rejections(&self) -> &[crate::components::planning::proposals::RejectionRecord] {
        &self.rejections[self.previous_rejections..]
    }

    pub fn merge_feedback(
        &mut self,
        source: &str,
        rejections: &crate::components::planning::proposals::Rejections<
            crate::components::planning::proposals::RejectionsChecked,
        >,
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
        if let Some(plan) = self.plan.as_mut()
            && plan.snapshot.drama.is_some()
        {
            let mut state =
                std::mem::replace(&mut plan.snapshot, CheckedPlanningState::initial()).into_state();
            if let Some(drama) = state.drama.as_mut() {
                drama.reject_proposals(
                    &self.rejections[self.previous_rejections..],
                    &plan.payoff_backoff_schedule,
                );
            }
            plan.snapshot = StoredPlanningState::new(state)
                .check()
                .expect("rejecting drama proposals preserves checked PlanningState invariants");
        }
    }

    pub fn inputs(&self) -> Option<&WorldInputs> {
        self.plan.as_ref().map(|p| &p.inputs)
    }

    pub fn writing_view(&self) -> crate::Result<Option<WritingView<'_>>> {
        self.plan
            .as_ref()
            .map(|p| {
                p.inputs
                    .writing_view(Some(&p.snapshot), self.turn, &p.writer_contracts)
            })
            .transpose()
    }

    pub fn repetition_view(&self) -> Option<crate::components::planning::RepetitionView<'_>> {
        Self::repetition_view_for(
            self.plan.as_ref().map(|p| p.snapshot.as_state()),
            &self.proposals,
            self.turn,
        )
    }

    pub fn repetition_view_for<'a>(
        state: Option<&'a PlanningState>,
        proposals: &'a [crate::components::planning::proposals::Proposal],
        turn: usize,
    ) -> Option<crate::components::planning::RepetitionView<'a>> {
        let active_running_gag = state
            .and_then(|s| s.drama.as_ref())
            .and_then(|d| d.creative.running_gag.as_ref())
            .filter(|g| g.pending_beat_review)
            .map(
                |g| crate::components::planning::output::RunningGagRepetitionView {
                    id: &g.id,
                    premise: &g.premise,
                    actors: &g.actors,
                    next_beat: g.current_beat + 1,
                    closing_beat: g.pending_resolution,
                    prior_beats: &g.prior_beats,
                },
            );
        let view = crate::components::planning::RepetitionView {
            writing: state.and_then(|s| s.repetition_writing_view(turn)),
            proposals: proposals
                .iter()
                .map(crate::components::planning::proposals::Proposal::reference_view)
                .collect(),
            active_running_gag,
        };
        (!view.is_empty()).then_some(view)
    }

    pub fn proposal_feedback_view(
        &self,
    ) -> crate::components::planning::proposals::ProposalFeedbackView<'_> {
        crate::components::planning::proposals::review_feedback_view(
            &self.proposals,
            &self.rejections,
            self.plan.as_ref().map(|p| p.snapshot.as_state()),
            self.turn,
        )
    }

    pub fn review_view(&self) -> Option<ReviewView<'_>> {
        self.plan.as_ref().map(|p| {
            p.snapshot
                .review_view(self.turn, &p.inputs.background().visible)
        })
    }
}

/// Planning's prepared persistence payload; consumers use its timeline contract and codec.
#[derive(Debug, Clone)]
pub struct PlanningCommit {
    snapshot: CheckedPlanningState,
}

impl PlanningCommit {
    pub fn settled_time(&self) -> Option<&str> {
        self.snapshot.through_time.as_deref()
    }

    pub(crate) fn into_document(
        self,
    ) -> crate::components::persistence::Result<nekos_contracts::persistence::Document> {
        crate::components::planning::persistence::planning_document(&self.snapshot)
    }
}

#[cfg(test)]
#[path = "products_tests.rs"]
mod tests;
