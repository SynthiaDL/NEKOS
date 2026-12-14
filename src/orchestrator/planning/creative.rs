//! Schedule creative generation; domain components own eligibility and selection.
use super::{AttemptTrace, PlanningPipeline, Result, WorldPlanningSession};
use crate::components::planning::creative::CreativePlanning;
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
        let Some(creative) = CreativePlanning::new(planner, root, &attempt_id, &request_id)? else {
            return Ok(());
        };
        let opening_task = creative.opening_task()?;
        let mut opening_events = Vec::new();
        let openings = match &opening_task {
            Some(task) => {
                (self.progress)(super::super::TurnProgress::DramaCreation);
                self.execute_creative(
                    task,
                    creative.timeout_seconds(task.task),
                    &mut opening_events,
                    |raw| creative.choose(raw),
                )
                .await
                .map(Some)
            }
            None => Ok(None),
        };
        if let Some(task) = &opening_task {
            super::record_events(self.client(task), opening_events, trace).await?;
        }
        let openings = match &opening_task {
            Some(task) => trace.capture(&task.request.name, openings).await,
            None => openings,
        };
        let update = creative.finish(openings?)?;
        planner.apply_creative_state(update)?;
        Ok(())
    }
}
