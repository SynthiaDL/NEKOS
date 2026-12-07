use super::config::ReviewPrompts;
use crate::Result;
use crate::components::planning::proposals::ProposalCatalog;
use crate::components::planning::proposals::RejectionRecord;
use crate::components::planning::proposals::Rejections;
use crate::components::planning::proposals::RejectionsChecked;

/// Owns tentative proposal changes and rendered world inputs throughout this attempt.
pub(crate) struct ReviewWorldContext {
    plan: crate::components::planning::PlanReview,
    draft_world_boundary: String,
    revision_world_boundary: String,
    review_prompts: ReviewPrompts,
    pub(crate) writer_world_input: String,
    pub(crate) revision_world_input: String,
    pub(crate) review_world_input: String,
    pub(crate) continuity_timing_input: String,
    pub(crate) expression_world_input: String,
}
impl ReviewWorldContext {
    pub(crate) fn new(
        plan: Option<crate::components::planning::PlannedWorld>,
        turn: usize,
        draft_world_boundary: String,
        revision_world_boundary: String,
        review_prompts: ReviewPrompts,
    ) -> Result<Self> {
        let plan = crate::components::planning::PlanReview::new(plan, turn);
        let mut world_context = Self {
            plan,
            draft_world_boundary,
            revision_world_boundary,
            review_prompts,
            writer_world_input: String::new(),
            revision_world_input: String::new(),
            review_world_input: String::new(),
            continuity_timing_input: String::new(),
            expression_world_input: String::new(),
        };
        world_context.refresh()?;
        Ok(world_context)
    }
    pub(crate) fn writer_timing(
        &self,
    ) -> Option<crate::components::writing::inputs::TurnTiming<'_>> {
        self.plan.inputs().and_then(|i| i.timing()).map(|t| {
            crate::components::writing::inputs::TurnTiming {
                previous_time: t.previous_time(),
                narrative_start: t.narrative_start(),
            }
        })
    }
    pub(crate) fn merge(
        &mut self,
        source: &str,
        rejections: &Rejections<RejectionsChecked>,
    ) -> Result<()> {
        self.plan.merge_feedback(source, rejections)?;
        Ok(())
    }
    pub(crate) fn repetition_view(
        &self,
    ) -> Option<crate::components::planning::RepetitionView<'_>> {
        self.plan.repetition_view()
    }
    pub(crate) fn proposals(&self) -> &ProposalCatalog {
        self.plan.proposals()
    }
    pub(crate) fn rejections(&self) -> &[RejectionRecord] {
        self.plan.rejections()
    }
    pub(crate) fn refresh(&mut self) -> Result<()> {
        self.plan.refresh();
        let metadata = super::inputs::proposal_feedback_input(
            &self.plan.proposal_feedback_view(),
            &self.review_prompts,
        );
        self.writer_world_input = match self.plan.writing_view()? {
            Some(view) => crate::components::writing::inputs::render_world_input(
                view,
                &self.draft_world_boundary,
            )?,
            None => String::new(),
        };
        self.revision_world_input = match self.plan.writing_view()? {
            Some(view) => crate::components::writing::inputs::render_world_input(
                view,
                &self.revision_world_boundary,
            )?,
            None => String::new(),
        };
        let review_view = self.plan.review_view();
        self.expression_world_input = review_view
            .as_ref()
            .map(serde_json::to_string)
            .transpose()?
            .unwrap_or_default();
        self.continuity_timing_input = super::inputs::render_continuity_timing_input(
            self.plan.inputs().and_then(|i| i.timing()),
            &self.review_prompts,
        );
        self.review_world_input =
            super::inputs::render_world_input(review_view.as_ref(), &self.review_prompts)?
                + &metadata;
        Ok(())
    }
    pub(crate) fn new_rejections(&self) -> &[RejectionRecord] {
        self.plan.new_rejections()
    }
    pub(crate) fn into_parts(
        self,
    ) -> (
        Option<crate::components::planning::PlannedWorld>,
        Vec<RejectionRecord>,
    ) {
        self.plan.into_parts()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn context() -> ReviewWorldContext {
        let prompts = super::super::config::file::ReviewConfigFile::parse(include_str!(
            "../../../review.toml"
        ))
        .unwrap()
        .resolve(std::path::Path::new("."))
        .unwrap()
        .prompts
        .clone();
        ReviewWorldContext::new(
            None,
            1,
            "draft-boundary".into(),
            "revision-boundary".into(),
            prompts,
        )
        .unwrap()
    }
    #[test]
    fn checked_feedback_cannot_cross_catalogs_even_when_their_contents_match() {
        let mut first = context();
        let mut second = context();
        let checked = Rejections::new(vec![])
            .check(first.proposals(), false)
            .unwrap();
        first.merge("audit", &checked).unwrap();
        assert!(second.merge("audit", &checked).is_err());
        assert!(second.rejections().is_empty());
    }

    #[test]
    fn empty_proposal_feedback_section_is_omitted_for_both_writer_and_review() {
        let ctx = context();
        assert!(
            !ctx.writer_world_input
                .contains("## 创作提案审查引用与否决反馈")
        );
        assert!(!ctx.writer_world_input.contains("proposal_catalog"));
        assert!(
            !ctx.revision_world_input
                .contains("## 创作提案审查引用与否决反馈")
        );
        assert!(!ctx.revision_world_input.contains("proposal_catalog"));
        assert!(
            !ctx.review_world_input
                .contains("## 创作提案审查引用与否决反馈")
        );
        assert!(!ctx.review_world_input.contains("proposal_catalog"));
    }
}
