//! Schedule creative generation and review; domain components own eligibility and selection.
use super::{AttemptTrace, PlanningPipeline, Result, WorldPlanningSession};
use crate::components::planning::creative::{CreativePlanning, decode_opening_review};
use crate::inference::Error as InferenceError;
impl<P: crate::inference::types::StructuredClient> PlanningPipeline<'_, P> {
    async fn execute_creative<T>(
        &self,
        task: &crate::components::planning::PlanningRequest,
        timeout_seconds: u64,
        events: &mut Vec<crate::components::planning::prepared::CallEvent>,
        decode: impl Fn(
            crate::inference::types::SchemaValue<crate::inference::types::SchemaChecked>,
        ) -> Result<T>,
    ) -> Result<T> {
        let call = self.call(task)?;
        tokio::time::timeout(
            std::time::Duration::from_secs(timeout_seconds),
            call.execute(task, events, decode),
        )
        .await
        .map_err(|_| {
            InferenceError::RequestTimeout(format!(
                "{} exceeded {timeout_seconds}s",
                task.request.name
            ))
        })?
    }

    pub(super) async fn design_creative(
        &self,
        planner: &mut WorldPlanningSession,
        config: &crate::components::planning::DramaConfig<
            crate::components::planning::ConfigChecked,
        >,
        input: &str,
        root: &str,
        trace: &mut AttemptTrace<'_>,
    ) -> Result<()> {
        let context = planner.context();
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
                    .execute_creative(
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
                    .execute_creative(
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
        {
            self.review_opening(&creative, selected, trace).await?;
        }
        let update = creative.finish(selection);
        planner.apply_creative_state(update);
        Ok(())
    }
    async fn review_opening(
        &self,
        creative: &CreativePlanning<'_>,
        selected: &mut crate::components::planning::creative::SelectedOpening,
        trace: &mut AttemptTrace<'_>,
    ) -> Result<()> {
        let Some(task) = selected.review_task(creative)? else {
            return Ok(());
        };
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
        if let Some(task) = selected.revision_task(creative, &result??)? {
            let mut events = Vec::new();
            let result = self
                .execute_creative(
                    &task,
                    creative.timeout_seconds(task.task),
                    &mut events,
                    |value| selected.prepare_revision(value),
                )
                .await;
            self.record_events(&task, events, trace).await?;
            selected.accept_revision(result?);
        }
        Ok(())
    }
}
