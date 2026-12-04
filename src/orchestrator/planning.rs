//! Planning workflow: task dependencies, parallel execution, replay diagnostics and failure propagation.
use super::{PlannedWorld, trace::AttemptTrace};
use crate::Result;
use crate::components::context::StoryContext;
use crate::components::planning::PlanningRequest;
use crate::components::planning::PlanningTask;
use crate::components::planning::WorldPlanningSession;
use crate::components::planning::prepared::{CallEvent, OutputOrigin, PlanningCallExecutor};
use crate::components::planning::recognition::Recognizing;
use crate::components::planning::state::PlanningState;
use nekos_inference::types::ModelMetrics;
use nekos_inference::types::StructuredClient;
use nekos_storage::Storage;
mod creative;

use super::prewarm::SubmittedRecognitions;

pub(super) struct PlanningPipeline<'a, P> {
    pub(super) storage: &'a Storage,
    pub(super) state: Option<&'a PlanningState>,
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
        prewarmed_setup: Option<super::prewarm::SetupReceiver>,
    ) -> Result<(std::sync::Arc<StoryContext>, Option<PlannedWorld>)> {
        let Some(planning_config) = self.config else {
            return Ok((context, None));
        };
        let drama_config = planning_config.drama();
        let seed_material = context.session.branch_sampling_key(root_session_id);
        let mut planner = WorldPlanningSession::new(
            self.state
                .expect("enabled planner has loaded state")
                .clone(),
            planning_config,
            context,
            input.into(),
            seed_material,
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
        } = self
            .recognize_world(&planner, planner.context(), trace, prewarmed)
            .await?;
        planner
            .prepare_recognitions(background, results)?
            .apply(&mut planner)?;
        if let Some(result) = prewarmed_setup {
            (self.progress)(super::TurnProgress::SetupAdoption);
            let setup = result.await.map_err(|_| {
                anyhow::anyhow!("setup prewarm stopped before delivering its result")
            })??;
            planner.merge_prewarmed_setup(setup)?;
        }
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
        if drama_config.is_some() {
            (self.progress)(super::TurnProgress::DramaCreation);
            self.design_creative(&mut planner, root_session_id, trace)
                .await?;
        }
        if let Some(diagnostic) = planner.relationship_diagnostic()? {
            trace
                .record_stage(
                    "relationship_draw",
                    "local",
                    "relationship_opportunity_rng",
                    serde_json::to_string(&diagnostic)?,
                    ModelMetrics::default(),
                )
                .await?;
        }
        trace
            .record_stage(
                "drama_draw",
                "local",
                "recency_weighted_rng",
                planner.draw_diagnostic()?,
                ModelMetrics::default(),
            )
            .await?;
        planner
            .into_plan()
            .map(|(context, plan)| (context, Some(plan)))
    }
    async fn recognize_world(
        &self,
        planner: &WorldPlanningSession<'_>,
        context: &StoryContext,
        trace: &mut AttemptTrace<'_>,
        mut prewarmed: SubmittedRecognitions,
    ) -> Result<RecognizedWorld> {
        let attempt_id = trace.attempt_id().to_owned();
        let request_id = trace.request_id().to_owned();
        let mut background_task = planner.background_task()?;
        background_task.bind(context, &attempt_id, &request_id)?;
        let mut tasks = planner.recognition_tasks()?;
        let deferred = planner.characterization_template()?;
        if let Some(task) = planner.coupling_task()? {
            tasks.push(task);
        }
        if let Some(task) = planner.turn_tone_task()? {
            tasks.push(task);
        }
        if let Some(task) = planner.environment_gate_task()? {
            tasks.push(task);
        }
        if let Some(task) = planner.wish_gate_task()? {
            tasks.push(task);
        }
        if let Some(task) = planner.input_constraints_task()? {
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
        let recognition = futures::future::join_all(tasks.iter().zip(&mut retry_stages).map(
            |(task, retry_stage)| {
                let cached = prewarmed
                    .outputs
                    .remove(&task.task)
                    .filter(|entry| entry.input == task.request.input.text());
                async move {
                    if let Some(entry) = cached {
                        if let Some(output) = entry.adopt(prewarmed.submitted_at).await? {
                            return Ok(output);
                        }
                        *retry_stage = Some(&task.request.name);
                    }
                    self.call(task).start(task).await
                }
            },
        ));
        let (background, raw) = tokio::join!(background, recognition);
        for name in retry_stages.into_iter().flatten() {
            trace
                .record_stage(
                    "recognition_prewarm_timeout_retry",
                    "local",
                    "workflow",
                    serde_json::json!({"stage": name}).to_string(),
                    ModelMetrics::default(),
                )
                .await?;
        }
        let background = match background {
            Ok(value) => value,
            Err(error) => {
                for (task, raw) in tasks.iter().zip(raw) {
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
                }
                return Err(error);
            }
        };
        let mut results = Vec::new();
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
                trace
                    .record_stage(&label, "local", "validator", error, ModelMetrics::default())
                    .await?;
            }
        }
    }
    Ok(())
}
