//! Schedule creative generation and review; domain components own eligibility and selection.
use super::{AttemptTrace, BackgroundPlanner, ContextDraft, Error, PlanningPipeline, Result};
use crate::{
    components::planning::creative::CreativePlanning,
    drama_events::{HookProposals, OpeningReview, Openings},
};
impl PlanningPipeline<'_> {
    pub(super) async fn design_creative(
        &self,
        planner: &mut BackgroundPlanner,
        config: &crate::drama::DramaConfig,
        context: &ContextDraft,
        input: &str,
        root: &str,
        trace: &mut AttemptTrace<'_>,
    ) -> Result<()> {
        let attempt_id = trace.attempt_id().to_owned();
        let request_id = trace.request_id().to_owned();
        let Some(mut creative) = CreativePlanning::new(
            planner,
            config,
            context,
            input,
            root,
            &attempt_id,
            &request_id,
        )?
        else {
            return Ok(());
        };
        let setup_task = creative.setup_task()?;
        let opening_task = creative.opening_task()?;
        let mut setup_events = Vec::new();
        let mut opening_events = Vec::new();
        let setup = async {
            match &setup_task {
                Some(task) => self
                    .call(task)?
                    .creative::<HookProposals>(
                        task,
                        creative.timeout_seconds(),
                        &mut setup_events,
                        |value| creative.validate_setups(value),
                    )
                    .await
                    .map(Some),
                None => Ok(None),
            }
        };
        let opening = async {
            match &opening_task {
                Some(task) => self
                    .call(task)?
                    .creative::<Openings>(
                        task,
                        creative.timeout_seconds(),
                        &mut opening_events,
                        |value| creative.validate_openings(value),
                    )
                    .await
                    .map(Some),
                None => Ok(None),
            }
        };
        let (setups, openings) = tokio::join!(setup, opening);
        if let Some(task) = &setup_task {
            self.record_events(task, setup_events, trace).await?;
        }
        if let Some(task) = &opening_task {
            self.record_events(task, opening_events, trace).await?;
        }
        if let Some(setups) = setups? {
            creative.accept_setups(&setups)?;
        }
        if let Some(openings) = openings? {
            creative.choose(&openings)?;
        }
        if let Some(task) = creative.review_task()? {
            let mut events = Vec::new();
            let call = self.call(&task)?;
            let result = tokio::time::timeout(
                std::time::Duration::from_secs(creative.timeout_seconds()),
                async {
                    let raw = call.start(&task).await?;
                    call.finish::<OpeningReview>(&task, raw, &mut events, OpeningReview::validate)
                        .await
                },
            )
            .await
            .map_err(|_| Error::RequestTimeout("drama_opening_review timed out".into()));
            self.record_events(&task, events, trace).await?;
            if let Some(task) = creative.revision_task(&result??)? {
                let mut events = Vec::new();
                let result = self
                    .call(&task)?
                    .creative::<Openings>(&task, creative.timeout_seconds(), &mut events, |value| {
                        creative.validate_revision(value)
                    })
                    .await;
                self.record_events(&task, events, trace).await?;
                creative.accept_revision(result?)?;
            }
        }
        creative.finish(planner);
        Ok(())
    }
}
