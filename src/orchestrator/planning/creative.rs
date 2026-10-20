//! Schedule creative generation and review; domain components own eligibility and selection.
use super::{AttemptTrace, BackgroundPlanner, ContextDraft, PlanningPipeline, Result};
use crate::components::planning::creative::{CreativePlanning, decode_opening_review};
use crate::inference::Error as InferenceError;
impl PlanningPipeline<'_> {
    pub(super) async fn design_creative(
        &self,
        planner: &mut BackgroundPlanner,
        config: &crate::domain::drama::ValidatedDramaConfig,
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
        let opening_task = creative
            .opening_plan()
            .cloned()
            .map(|plan| {
                let task = plan.task(&creative)?;
                Ok::<_, crate::Error>((plan, task))
            })
            .transpose()?;
        let mut setup_events = Vec::new();
        let mut opening_events = Vec::new();
        let setup = async {
            match &setup_task {
                Some(task) => self
                    .call(task)?
                    .creative(
                        task,
                        creative.timeout_seconds(task.task),
                        &mut setup_events,
                        |raw| creative.prepare_setups(raw),
                    )
                    .await
                    .map(Some),
                None => Ok(None),
            }
        };
        let opening = async {
            match &opening_task {
                Some((plan, task)) => self
                    .call(task)?
                    .creative(
                        task,
                        creative.timeout_seconds(task.task),
                        &mut opening_events,
                        |raw| creative.choose(plan, raw),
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
        if let Some((_, task)) = &opening_task {
            self.record_events(task, opening_events, trace).await?;
        }
        if let Some(setups) = setups? {
            creative.accept_setups(setups);
        }
        let mut selection = openings?;
        if let Some(selected) = selection
            .as_mut()
            .and_then(|selection| selection.selected_mut())
            && let Some(task) = selected.review_task(&creative)?
        {
            let mut events = Vec::new();
            let call = self.call(&task)?;
            let result = tokio::time::timeout(
                std::time::Duration::from_secs(creative.timeout_seconds(task.task)),
                async {
                    let raw = call.start(&task).await?;
                    call.finish(&task, raw, &mut events, decode_opening_review)
                        .await
                },
            )
            .await
            .map_err(|_| InferenceError::RequestTimeout("drama_opening_review timed out".into()));
            self.record_events(&task, events, trace).await?;
            if let Some(task) = selected.revision_task(&creative, &result??)? {
                let mut events = Vec::new();
                let result = self
                    .call(&task)?
                    .creative(
                        &task,
                        creative.timeout_seconds(task.task),
                        &mut events,
                        |value| selected.prepare_revision(value),
                    )
                    .await;
                self.record_events(&task, events, trace).await?;
                selected.accept_revision(result?);
            }
        }
        creative.finish(planner, selection);
        Ok(())
    }
}
