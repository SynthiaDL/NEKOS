//! Planning workflow: task dependencies, parallel execution, replay diagnostics and failure propagation.
use super::{PlannedWorld, trace::AttemptTrace};
use crate::Result;
use crate::components::context::StoryContext;
use crate::components::planning::PlanningRequest;
use crate::components::planning::PlanningTask;
use crate::components::planning::WorldPlanningSession;
use crate::components::planning::prepared::{
    CallEvent, OutputOrigin, PlanningCallExecutor, PreparedOutput,
};
use crate::components::planning::recognition::Recognizing;
use crate::components::planning::state::CheckedPlanningState;
use nekos_inference::types::StructuredClient;
use nekos_storage::Storage;

use super::prewarm::SubmittedRecognitions;

pub(super) struct PlanningPipeline<'a, P> {
    pub(super) draft_model: &'a str,
    pub(super) storage: &'a Storage,
    pub(super) state: Option<&'a CheckedPlanningState>,
    pub(super) config: Option<&'a crate::components::planning::config::CheckedPlanningConfig>,
    pub(super) clients: &'a std::collections::BTreeMap<PlanningTask, P>,
    pub(super) background_group: Option<&'a nekos_inference::PrefixGroup>,
    pub(super) progress: &'a (dyn Fn(super::TurnProgress) + Send + Sync),
}
struct RecognizedWorld {
    background:
        crate::components::planning::Background<crate::components::planning::BackgroundChecked>,
    results: Vec<
        crate::components::planning::Recognition<crate::components::planning::RecognitionChecked>,
    >,
    deferred: Option<crate::components::planning::recognition::CharacterizationTemplate>,
}
impl<P: StructuredClient> PlanningPipeline<'_, P> {
    fn client(&self, task: &PlanningRequest) -> &P {
        &self.clients[&task.task]
    }

    fn call(&self, task: &PlanningRequest) -> PlanningCallExecutor<'_, P> {
        PlanningCallExecutor {
            client: self.client(task),
            storage: self.storage,
            protocol_correction: self
                .config
                .expect("planning pipeline requires checked planning config")
                .protocol_correction(),
        }
    }
    #[allow(clippy::too_many_arguments)]
    pub(super) async fn plan_world(
        &self,
        context: std::sync::Arc<StoryContext>,
        input: &str,
        root_session_id: &str,
        trace: &mut AttemptTrace<'_>,
        prewarmed: SubmittedRecognitions,
        prewarmed_wish: Option<crate::components::planning::drama::wish::ReadyWish>,
    ) -> Result<(std::sync::Arc<StoryContext>, Option<PlannedWorld>)> {
        let Some(planning_config) = self.config else {
            return Ok((context, None));
        };
        let seed_material = context.session.branch_sampling_key(root_session_id);
        let mut planner = WorldPlanningSession::new(
            self.state
                .expect("enabled planner has loaded state")
                .clone(),
            planning_config,
            context,
            input.into(),
            seed_material,
            self.draft_model,
        )?;
        if let Some(ready) = prewarmed_wish {
            planner.merge_prewarmed_wish(ready.wish, Some(ready.seed_trace))?;
        }
        let attempt_id = trace.attempt_id().to_owned();
        let request_id = trace.request_id().to_owned();
        (self.progress)(super::TurnProgress::WorldRecognition);
        let RecognizedWorld {
            background,
            results,
            deferred,
        } = self.recognize_world(&mut planner, trace, prewarmed).await?;
        planner
            .prepare_recognitions(background, results)?
            .apply(&mut planner)?;
        if let Some(mut drawn) = deferred
            .map(|template| template.narrow(&planner))
            .transpose()?
            .flatten()
        {
            (self.progress)(super::TurnProgress::CastingAndCharacterization);
            drawn
                .task
                .bind(planner.context(), &attempt_id, &request_id)?;
            let call = self.call(&drawn.task);
            let raw = call.start(&drawn.task).await?;
            let mut events = Vec::new();
            let result = drawn.recognize(&call, raw, &mut events).await;
            record_events(self.client(&drawn.task), events, trace).await?;
            planner.apply_draw_characterizations(result?)?;
        }
        planner.finalize_relationship_characterization()?;
        if let Some(update) =
            crate::components::planning::creative::CreativeUpdate::prepare(&planner)?
        {
            planner.apply_creative_state(update)?;
        }
        if let Some(diagnostic) = planner.relationship_diagnostic() {
            trace
                .record_local_stage(
                    super::trace::LocalDiagnosticStage::RelationshipDraw,
                    "relationship_opportunity_rng",
                    serde_json::to_string(&diagnostic)?,
                )
                .await?;
        }
        trace
            .record_local_stage(
                super::trace::LocalDiagnosticStage::DramaDraw,
                "recency_weighted_rng",
                planner.draw_diagnostic()?,
            )
            .await?;
        planner
            .into_plan()
            .map(|(context, plan)| (context, Some(plan)))
    }
    async fn start_tasks<'t>(
        &self,
        tasks: &'t [PlanningRequest],
        retry_stages: &mut [Option<&'t String>],
        prewarmed: &mut SubmittedRecognitions,
    ) -> Vec<Result<PreparedOutput>> {
        let submitted_at = prewarmed.submitted_at;
        futures::future::join_all(tasks.iter().zip(retry_stages.iter_mut()).map(
            |(task, retry_stage)| {
                let cached = prewarmed
                    .outputs
                    .remove(&task.task)
                    .filter(|entry| entry.input == task.request.input.text());
                async move {
                    if let Some(entry) = cached {
                        if let Some(output) = entry.adopt(submitted_at).await? {
                            return Ok(output);
                        }
                        *retry_stage = Some(&task.request.name);
                    }
                    self.call(task).start(task).await
                }
            },
        ))
        .await
    }
    async fn record_retries(
        trace: &mut AttemptTrace<'_>,
        retry_stages: Vec<Option<&String>>,
    ) -> Result<()> {
        for name in retry_stages.into_iter().flatten() {
            trace
                .record_local_stage(
                    super::trace::LocalDiagnosticStage::RecognitionPrewarmTimeoutRetry,
                    "workflow",
                    serde_json::json!({"stage": name}).to_string(),
                )
                .await?;
        }
        Ok(())
    }
    async fn record_unapplied(
        &self,
        task: &PlanningRequest,
        raw: Result<PreparedOutput>,
        trace: &mut AttemptTrace<'_>,
    ) -> Result<()> {
        if let Ok(raw) = trace.capture(&task.request.name, raw).await {
            record_events(
                self.client(task),
                vec![CallEvent::Output {
                    label: format!("{}_unapplied", task.request.name),
                    origin: raw.origin,
                    output: raw.output,
                }],
                trace,
            )
            .await?;
        }
        Ok(())
    }

    async fn settle(
        &self,
        planner: &mut WorldPlanningSession<'_>,
        mut tasks: Vec<PlanningRequest>,
        trace: &mut AttemptTrace<'_>,
        prewarmed: &mut SubmittedRecognitions,
        results: &mut Vec<
            crate::components::planning::Recognition<
                crate::components::planning::RecognitionChecked,
            >,
        >,
    ) -> Result<()> {
        use crate::components::planning::Settlement;
        PlanningRequest::bind_recognitions(
            &mut tasks,
            planner.context(),
            trace.attempt_id(),
            trace.request_id(),
            &self.clients[&PlanningTask::Foreground],
        )?;
        let mut retries = vec![None; tasks.len()];
        let raw = self.start_tasks(&tasks, &mut retries, prewarmed).await;
        Self::record_retries(trace, retries).await?;
        let mut first = None;
        for (task, raw) in tasks.iter().zip(raw) {
            if first.is_some() {
                // Events cannot be checked or cached against an unsettled scene.
                self.record_unapplied(task, raw, trace).await?;
                continue;
            }
            let mut events = Vec::new();
            let result = match raw {
                Ok(output) => {
                    self.call(task)
                        .finish(task, output, &mut events, |raw| {
                            Settlement::new(planner, task.task, raw).check(planner)
                        })
                        .await
                }
                Err(e) => Err(e),
            };
            record_events(self.client(task), events, trace).await?;
            let result = result.and_then(|value| value.apply(planner));
            match trace.capture(&task.request.name, result).await {
                Ok(value) => results.extend(value),
                Err(error) => {
                    first.get_or_insert(error);
                }
            }
        }
        first.map_or(Ok(()), Err)
    }
    async fn recognize_world(
        &self,
        planner: &mut WorldPlanningSession<'_>,
        trace: &mut AttemptTrace<'_>,
        mut prewarmed: SubmittedRecognitions,
    ) -> Result<RecognizedWorld> {
        let attempt_id = trace.attempt_id().to_owned();
        let request_id = trace.request_id().to_owned();
        let mut results = Vec::new();
        let mut tasks = if let Some(foreground) = planner.foreground_task()? {
            (self.progress)(super::TurnProgress::WorldSettlement);
            // Both requests run in parallel. Settle entrances/exits first so Events
            // validates new gag actors against the end of the committed scene.
            let mut early = vec![foreground];
            early.extend(planner.events_task()?);
            self.settle(planner, early, trace, &mut prewarmed, &mut results)
                .await?;
            planner.scene_recognition_tasks()?
        } else {
            planner.recognition_tasks()?
        };
        (self.progress)(super::TurnProgress::WorldUpdate);
        let context = planner.context();
        let mut background_task = planner.background_task()?;
        background_task.bind(context, &attempt_id, &request_id)?;
        let deferred = planner.characterization_template()?;
        if let Some(task) = planner.coupling_task()? {
            tasks.push(task);
        }
        if let Some(task) = planner.turn_assessment_task()? {
            tasks.push(task);
        }
        for task in &mut tasks {
            task.bind(context, &attempt_id, &request_id)?;
        }
        let recognizing = Recognizing { planner };
        let background_client =
            super::clients::PrefixClient(self.client(&background_task), self.background_group);
        let background = async {
            let call = PlanningCallExecutor {
                client: &background_client,
                storage: self.storage,
                protocol_correction: self
                    .config
                    .expect("planning pipeline requires checked planning config")
                    .protocol_correction(),
            };
            let raw = call.start(&background_task).await?;
            let mut events = Vec::new();
            let result = recognizing
                .background(&call, &background_task, raw, &mut events)
                .await;
            record_events(self.client(&background_task), events, trace).await?;
            result
        };
        let mut retry_stages = vec![None; tasks.len()];
        let recognition = self.start_tasks(&tasks, &mut retry_stages, &mut prewarmed);
        let (background, raw) = tokio::join!(background, recognition);
        Self::record_retries(trace, retry_stages).await?;
        let background = match background {
            Ok(value) => value,
            Err(error) => {
                for (task, raw) in tasks.iter().zip(raw) {
                    self.record_unapplied(task, raw, trace).await?;
                }
                return Err(error);
            }
        };
        let mut first_error = None;
        for (task, raw) in tasks.into_iter().zip(raw) {
            let mut events = Vec::new();
            let result = match raw {
                Ok(raw) => {
                    recognizing
                        .recognize(&self.call(&task), &task, raw, &background, &mut events)
                        .await
                }
                Err(error) => Err(error),
            };
            record_events(self.client(&task), events, trace).await?;
            match trace.capture(&task.request.name, result).await {
                Ok(value) => results.push(value),
                Err(error) => {
                    if first_error.is_none() {
                        first_error = Some(error);
                    }
                }
            }
        }
        if let Some(error) = first_error {
            return Err(error);
        }
        Ok(RecognizedWorld {
            background,
            results,
            deferred,
        })
    }
}
pub(super) async fn record_events(
    client: &impl StructuredClient,
    events: Vec<CallEvent>,
    trace: &mut AttemptTrace<'_>,
) -> Result<()> {
    for event in events {
        match event {
            CallEvent::Output {
                label,
                origin,
                output,
            } => {
                let (backend, model) = match origin {
                    OutputOrigin::Model => (client.backend_name(), client.model_name()),
                    OutputOrigin::PreparedReplay => ("local", "prepared_cache"),
                    OutputOrigin::PrewarmReplay => {
                        trace
                            .record_prewarmed_stage(
                                &label,
                                client.backend_name(),
                                client.model_name(),
                                output,
                            )
                            .await?;
                        continue;
                    }
                };
                trace
                    .record_model_stage(&label, backend, model, &output)
                    .await?;
            }
            CallEvent::Validation { label, error } => {
                trace.record_validation_stage(&label, error).await?;
            }
        }
    }
    Ok(())
}
