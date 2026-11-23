//! Schedule creative generation and review; domain components own eligibility and selection.
use super::{AttemptTrace, PlanningPipeline, Result, WorldPlanningSession};
use crate::components::planning::creative::{CreativePlanning, decode_comedy_review};
use nekos_inference::Error as InferenceError;
impl<P: nekos_inference::types::StructuredClient> PlanningPipeline<'_, P> {
    async fn execute_creative<T>(
        &self,
        task: &crate::components::planning::PlanningRequest,
        timeout_seconds: u64,
        events: &mut Vec<crate::components::planning::prepared::CallEvent>,
        decode: impl Fn(
            nekos_inference::types::SchemaValue<nekos_inference::types::SchemaChecked>,
        ) -> Result<T>,
    ) -> Result<T> {
        let call = self.call(task);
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
        planner: &mut WorldPlanningSession<'_>,
        root: &str,
        trace: &mut AttemptTrace<'_>,
    ) -> Result<()> {
        let attempt_id = trace.attempt_id().to_owned();
        let request_id = trace.request_id().to_owned();
        let Some(mut creative) = CreativePlanning::new(planner, root, &attempt_id, &request_id)?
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
                Some(task) => self
                    .execute_creative(
                        task,
                        creative.timeout_seconds(task.task),
                        &mut opening_events,
                        |raw| creative.choose(raw),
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
        let setups = match &setup_task {
            Some(task) => trace.capture(&task.request.name, setups).await,
            None => setups,
        };
        let openings = match &opening_task {
            Some(task) => trace.capture(&task.request.name, openings).await,
            None => openings,
        };
        if let Some(setups) = setups? {
            creative.accept_setups(setups)?;
        }
        let mut selection = openings?;
        if let Some(selected) = selection
            .as_mut()
            .and_then(|selection| selection.selected_mut())
        {
            self.review_comedy(&creative, selected, trace).await?;
        }
        let update = creative.finish(selection)?;
        planner.apply_creative_state(update)?;
        Ok(())
    }
    async fn review_comedy(
        &self,
        creative: &CreativePlanning<'_>,
        selected: &mut crate::components::planning::creative::SelectedOpening,
        trace: &mut AttemptTrace<'_>,
    ) -> Result<()> {
        let Some(task) = selected.review_task(creative)? else {
            return Ok(());
        };
        let mut events = Vec::new();
        let result = self
            .execute_creative(
                &task,
                creative.timeout_seconds(task.task),
                &mut events,
                decode_comedy_review,
            )
            .await;
        self.record_events(&task, events, trace).await?;
        if let Some(task) = selected.revision_task(creative, &result?)? {
            let mut events = Vec::new();
            let result = self
                .execute_creative(
                    &task,
                    creative.timeout_seconds(task.task),
                    &mut events,
                    |value| selected.prepare_revision(value, creative.player()),
                )
                .await;
            self.record_events(&task, events, trace).await?;
            selected.accept_revision(result?)?;
        }
        Ok(())
    }
}
