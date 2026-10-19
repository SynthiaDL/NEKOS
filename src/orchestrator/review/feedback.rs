use super::{PlannedWorld, Result};
use crate::proposal_feedback::{Proposal, ProposalRejection, RejectionRecord};

/// Owns tentative proposal changes and their rendered views throughout this attempt.
pub(super) struct ReviewFeedback<'a> {
    plan: &'a PlannedWorld,
    snapshot: Option<crate::world::WorldState>,
    pub(super) proposals: Vec<Proposal>,
    pub(super) rejections: Vec<RejectionRecord>,
    previous_rejections: usize,
    turn: usize,
    pub(super) writer: String,
    pub(super) authority: String,
}
impl<'a> ReviewFeedback<'a> {
    pub(super) fn new(plan: &'a PlannedWorld, turn: usize) -> Result<Self> {
        let snapshot = plan.snapshot.clone();
        let proposals = snapshot
            .as_ref()
            .and_then(|s| s.drama.as_ref())
            .map(|s| crate::proposal_feedback::catalog(s, turn))
            .unwrap_or_default();
        let rejections = snapshot
            .as_ref()
            .and_then(|s| s.drama.as_ref())
            .map(|s| s.creative.proposal_rejections.clone())
            .unwrap_or_default();
        let previous_rejections = rejections.len();
        let mut feedback = Self {
            plan,
            snapshot,
            proposals,
            rejections,
            previous_rejections,
            turn,
            writer: String::new(),
            authority: String::new(),
        };
        feedback.refresh()?;
        Ok(feedback)
    }
    pub(super) fn merge(&mut self, source: &str, rejections: &[ProposalRejection]) -> Result<()> {
        crate::proposal_feedback::merge(
            &mut self.rejections,
            &self.proposals,
            rejections,
            source,
            self.turn,
        )
    }
    pub(super) fn refresh(&mut self) -> Result<()> {
        if let Some(state) = self.snapshot.as_mut().and_then(|s| s.drama.as_mut()) {
            crate::proposal_feedback::apply(state, &self.rejections[self.previous_rejections..]);
        }
        (self.writer, self.authority) = crate::proposal_feedback::render_inputs(
            self.plan.inputs.as_ref(),
            self.snapshot.as_ref(),
            &self.proposals,
            &self.rejections,
            self.turn,
        )?;
        Ok(())
    }
    pub(super) fn new_rejections(&self) -> &[RejectionRecord] {
        &self.rejections[self.previous_rejections..]
    }
}
