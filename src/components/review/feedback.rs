use crate::{
    Result,
    domain::proposal_feedback::{ProposalCatalog, RejectionRecord, Rejections, RejectionsChecked},
};

/// Owns tentative proposal changes and their rendered views throughout this attempt.
pub(crate) struct ReviewFeedback<'a> {
    inputs: Option<&'a crate::components::planning::output::WorldInputs>,
    snapshot: Option<crate::domain::world::WorldState>,
    pub(crate) proposals: ProposalCatalog,
    pub(crate) rejections: Vec<RejectionRecord>,
    previous_rejections: usize,
    turn: usize,
    pub(crate) writer_world_input: String,
    pub(crate) review_world_input: String,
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
            proposals: ProposalCatalog::new(proposals),
            rejections,
            previous_rejections,
            turn,
            writer_world_input: String::new(),
            review_world_input: String::new(),
        };
        feedback.refresh()?;
        Ok(feedback)
    }
    pub(crate) fn merge(
        &mut self,
        source: &str,
        rejections: &Rejections<RejectionsChecked>,
    ) -> Result<()> {
        if !rejections.belongs_to(&self.proposals) {
            return Err(crate::domain::Error::InvalidModelOutput(
                "feedback belongs to a different proposal catalog".into(),
            )
            .into());
        }
        rejections.merge_into(&mut self.rejections, source, self.turn);
        Ok(())
    }
    pub(crate) fn refresh(&mut self) -> Result<()> {
        if let Some(state) = self.snapshot.as_mut().and_then(|s| s.drama.as_mut()) {
            crate::domain::proposal_feedback::apply(
                state,
                &self.rejections[self.previous_rejections..],
            );
        }
        (self.writer_world_input, self.review_world_input) =
            crate::components::review::inputs::render_inputs(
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

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn checked_feedback_cannot_cross_catalogs_even_when_their_contents_match() {
        let mut first = ReviewFeedback::new(None, None, 1).unwrap();
        let mut second = ReviewFeedback::new(None, None, 1).unwrap();
        let checked = Rejections::new(vec![])
            .check(&first.proposals, false)
            .unwrap();
        first.merge("audit", &checked).unwrap();
        assert!(second.merge("audit", &checked).is_err());
        assert!(second.rejections.is_empty());
    }
}
