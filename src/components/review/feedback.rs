use crate::{
    Result,
    domain::proposal_feedback::{Proposal, ProposalRejection, RejectionRecord},
};

/// Owns tentative proposal changes and their rendered views throughout this attempt.
pub(crate) struct ReviewFeedback<'a> {
    inputs: Option<&'a crate::components::planning::output::WorldInputs>,
    snapshot: Option<crate::domain::world::WorldState>,
    pub(crate) proposals: Vec<Proposal>,
    pub(crate) rejections: Vec<RejectionRecord>,
    previous_rejections: usize,
    turn: usize,
    pub(crate) writer: String,
    pub(crate) authority: String,
}
impl<'a> ReviewFeedback<'a> {
    pub(crate) fn new(
        inputs: Option<&'a crate::components::planning::output::WorldInputs>,
        snapshot: Option<&crate::domain::world::WorldState>,
        turn: usize,
    ) -> Result<Self> {
        let snapshot = snapshot.cloned();
        let proposals = snapshot
            .as_ref()
            .and_then(|s| s.drama.as_ref())
            .map(|s| crate::domain::proposal_feedback::catalog(s, turn))
            .unwrap_or_default();
        let rejections = snapshot
            .as_ref()
            .and_then(|s| s.drama.as_ref())
            .map(|s| s.creative.proposal_rejections.clone())
            .unwrap_or_default();
        let previous_rejections = rejections.len();
        let mut feedback = Self {
            inputs,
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
    pub(crate) fn merge(&mut self, source: &str, rejections: &[ProposalRejection]) -> Result<()> {
        Ok(crate::domain::proposal_feedback::merge(
            &mut self.rejections,
            &self.proposals,
            rejections,
            source,
            self.turn,
        )?)
    }
    pub(crate) fn refresh(&mut self) -> Result<()> {
        if let Some(state) = self.snapshot.as_mut().and_then(|s| s.drama.as_mut()) {
            crate::domain::proposal_feedback::apply(
                state,
                &self.rejections[self.previous_rejections..],
            );
        }
        (self.writer, self.authority) = crate::components::review::inputs::render_inputs(
            self.inputs,
            self.snapshot.as_ref(),
            &self.proposals,
            &self.rejections,
            self.turn,
        )?;
        Ok(())
    }
    pub(crate) fn new_rejections(&self) -> &[RejectionRecord] {
        &self.rejections[self.previous_rejections..]
    }
}
