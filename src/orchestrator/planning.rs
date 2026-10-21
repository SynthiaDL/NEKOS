//! Planning workflow: task dependencies, parallel execution, replay diagnostics and failure propagation.
use super::{PlannedWorld, trace::AttemptTrace};
use crate::Result;
use crate::components::context::CommittedContext;
use crate::components::planning::PlanningRequest;
use crate::components::planning::PlanningTask;
use crate::components::planning::WorldPlanningSession;
use crate::components::planning::prepared::CallEvent;
use crate::components::planning::prepared::OutputOrigin;
use crate::components::planning::prepared::PlanningCallExecutor;
use crate::components::planning::recognition::Recognizing;
use crate::components::prompt::render_player_character;
use crate::config::Error as ConfigError;
use crate::inference::types::ModelMetrics;
use crate::inference::types::StructuredClient;
use crate::storage::Storage;
mod creative;

pub(super) struct PlanningPrompts<'a> {
    pub(super) planner: Option<&'a crate::components::planning::config::PlanningConfig>,
    pub(super) drama_designer: Option<
        &'a crate::components::planning::DramaConfig<crate::components::planning::ConfigChecked>,
    >,
}
pub(super) struct PlanningPipeline<'a, P> {
    pub(super) storage: &'a Storage,
    pub(super) prompts: PlanningPrompts<'a>,
    pub(super) clients: &'a std::collections::BTreeMap<PlanningTask, P>,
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
    fn client(&self, task: &PlanningRequest) -> Result<&P> {
        Ok(self.clients.get(&task.task).ok_or_else(|| {
            ConfigError::InvalidConfiguration(format!("missing client for {:?}", task.task))
        })?)
    }

    fn call(&self, task: &PlanningRequest) -> Result<PlanningCallExecutor<'_, P>> {
        Ok(PlanningCallExecutor {
            client: self.client(task)?,
            storage: self.storage,
        })
    }
    pub(super) async fn plan_world(
        &self,
        context: CommittedContext,
        input: &str,
        trace: &mut AttemptTrace<'_>,
    ) -> Result<(CommittedContext, Option<PlannedWorld>)> {
        let Some(prompt) = self.prompts.planner else {
            return Ok((context, None));
        };
        let config = self.prompts.drama_designer;
        let root = self.storage.root_session_id(&context.session.id).await?;
        let instructions = prompt
            .instructions
            .iter()
            .map(|(task, text)| {
                (
                    *task,
                    render_player_character(text, &context.session.player_character),
                )
            })
            .collect();
        let seed_material = format!(
            "{}:{}",
            root,
            context.session.last_turn_id.as_deref().unwrap_or("initial")
        );
        let mut planner = WorldPlanningSession::new(
            crate::repository::Repository::new(self.storage)
                .world_state(&context.session)
                .await?,
            prompt,
            config.cloned(),
            context,
            input.into(),
            seed_material,
        )?;
        let attempt_id = trace.attempt_id().to_owned();
        let request_id = trace.request_id().to_owned();
        let RecognizedWorld {
            background,
            results,
            deferred,
        } = self
            .recognize_world(
                &planner,
                &instructions,
                config.is_some(),
                planner.context(),
                trace,
            )
            .await?;
        planner
            .prepare_recognitions(background, results)?
            .apply(&mut planner)?;
        if let Some(mut drawn) = deferred
            .map(|template| template.narrow(&planner))
            .transpose()?
            .flatten()
        {
            drawn
                .task
                .bind(planner.context(), &attempt_id, &request_id)?;
            let call = self.call(&drawn.task)?;
            let raw = call.start(&drawn.task).await?;
            let mut events = Vec::new();
            let result = drawn.recognize(&call, raw, &mut events).await;
            self.record_events(&drawn.task, events, trace).await?;
            planner.apply_draw_characterizations(result?)?;
        }
        if let Some(config) = config {
            self.design_creative(&mut planner, config, input, &root, trace)
                .await?;
        }
        trace
            .record_stage(
                "drama_draw",
                "local",
                "recency_weighted_rng",
                &planner.draw_diagnostic()?,
                ModelMetrics::default(),
            )
            .await?;
        planner
            .into_plan()
            .map(|(context, plan)| (context, Some(plan)))
    }
    async fn recognize_world(
        &self,
        planner: &WorldPlanningSession,
        instructions: &crate::components::planning::config::PlanningInstructions,
        enabled: bool,
        context: &CommittedContext,
        trace: &mut AttemptTrace<'_>,
    ) -> Result<RecognizedWorld> {
        let attempt_id = trace.attempt_id().to_owned();
        let request_id = trace.request_id().to_owned();
        let mut background_task = planner.background_task(instructions)?;
        background_task.bind(context, &attempt_id, &request_id)?;
        let mut tasks = if enabled {
            planner.recognition_tasks(instructions)?
        } else {
            vec![]
        };
        let deferred = tasks
            .iter()
            .position(|task| task.task == PlanningTask::Characterizations)
            .map(|index| planner.characterization_template(tasks.remove(index)))
            .transpose()?;
        if let Some(task) = planner.coupling_task()? {
            self.client(&task)?;
            tasks.push(task);
        }
        for task in &mut tasks {
            task.bind(context, &attempt_id, &request_id)?;
        }
        let recognizing = Recognizing { planner };
        let background = async {
            let call = self.call(&background_task)?;
            let raw = call.start(&background_task).await?;
            let mut events = Vec::new();
            let result = recognizing
                .background(&call, &background_task, raw, &mut events)
                .await;
            self.record_events(&background_task, events, trace).await?;
            result
        };
        let recognition = futures::future::join_all(
            tasks
                .iter()
                .map(|task| async { self.call(task)?.start(task).await }),
        );
        let (background, raw) = tokio::join!(background, recognition);
        let background = match background {
            Ok(value) => value,
            Err(error) => {
                for (task, raw) in tasks.iter().zip(raw) {
                    if let Ok(raw) = raw {
                        self.record_events(
                            task,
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
                        .recognize(&self.call(&task)?, &task, raw, &background, &mut events)
                        .await
                }
                Err(error) => Err(error),
            };
            self.record_events(&task, events, trace).await?;
            match result {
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
    async fn record_events(
        &self,
        task: &PlanningRequest,
        events: Vec<CallEvent>,
        trace: &mut AttemptTrace<'_>,
    ) -> Result<()> {
        let client = self.client(task)?;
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
                    };
                    trace
                        .record_model_stage(&label, backend, model, &output)
                        .await?;
                }
                CallEvent::Validation { label, error } => {
                    trace
                        .record_stage(
                            &label,
                            "local",
                            "validator",
                            &error,
                            ModelMetrics::default(),
                        )
                        .await?;
                }
            }
        }
        Ok(())
    }
}
