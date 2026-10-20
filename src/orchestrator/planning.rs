//! Planning workflow: task dependencies, parallel execution, replay diagnostics and failure propagation.
use super::{PlannedWorld, trace::AttemptTrace};
use crate::{
    Error, Result,
    components::planning::{
        BackgroundPlanner, PlanningRequest, PlanningRole, PlanningTask,
        prepared::{CallEvent, OutputOrigin, PreparedCall},
        recognition::Recognizing,
    },
    domain::turns::ContextDraft,
    inference::types::{ModelMetrics, StructuredClient},
    prompt_config::render_player_character,
    storage::Storage,
};
mod creative;

pub(super) struct PlanningPrompts<'a> {
    pub(super) planner: Option<&'a crate::prompt_config::PlannerPrompt>,
    pub(super) drama_designer: Option<&'a crate::domain::drama::ValidatedDramaConfig>,
}
pub(super) struct PlanningPipeline<'a> {
    pub(super) storage: &'a Storage,
    pub(super) prompts: PlanningPrompts<'a>,
    pub(super) planner: Option<&'a dyn StructuredClient>,
    pub(super) background_planner: Option<&'a dyn StructuredClient>,
    pub(super) drama_assessment: Option<&'a dyn StructuredClient>,
    pub(super) persona: Option<&'a dyn StructuredClient>,
    pub(super) event_designer: Option<&'a dyn StructuredClient>,
}
struct RecognizedWorld {
    background: crate::domain::background::BackgroundUpdate,
    results: Vec<crate::components::planning::RecognitionResult>,
    deferred: Option<crate::components::planning::recognition::CharacterizationTemplate>,
}
impl PlanningPipeline<'_> {
    fn client(&self, task: &PlanningRequest) -> Result<&dyn StructuredClient> {
        let client = match task.task.role() {
            PlanningRole::Background => self.background_planner.or(self.planner),
            PlanningRole::Persona => self.persona.or(self.drama_assessment).or(self.planner),
            PlanningRole::Assessment => self.drama_assessment.or(self.planner),
            PlanningRole::Planner => self.planner,
            PlanningRole::Designer => self.event_designer,
        };
        client.ok_or_else(|| {
            Error::InvalidPromptConfig(match task.task {
                PlanningTask::Coupling => {
                    "activity coupling requires an event designer client".into()
                }
                _ if task.task.role() == PlanningRole::Designer => {
                    "event-level drama requires an independent event designer client".into()
                }
                _ => "planner is enabled but no client is configured".into(),
            })
        })
    }
    fn call(&self, task: &PlanningRequest) -> Result<PreparedCall<'_>> {
        Ok(PreparedCall {
            client: self.client(task)?,
            storage: self.storage,
        })
    }
    pub(super) async fn plan_world(
        &self,
        context: &ContextDraft,
        input: &str,
        trace: &mut AttemptTrace<'_>,
    ) -> Result<PlannedWorld> {
        let Some(prompt) = self.prompts.planner else {
            return Ok(PlannedWorld::default());
        };
        let config = self.prompts.drama_designer.ok_or_else(|| {
            Error::InvalidPromptConfig("planner requires drama configuration".into())
        })?;
        let root = self.storage.root_session_id(&context.session.id).await?;
        let instructions =
            render_player_character(&prompt.instructions, &context.session.player_character);
        let mut planner = BackgroundPlanner::new(
            crate::repository::Repository::new(self.storage)
                .world_state(&context.session)
                .await?,
            config.clone(),
            context.clone(),
            input.into(),
            format!(
                "{}:{}",
                root,
                context.session.last_turn_id.as_deref().unwrap_or("initial")
            ),
        )?;
        let attempt_id = trace.attempt_id().to_owned();
        let request_id = trace.request_id().to_owned();
        let RecognizedWorld {
            background,
            results,
            deferred,
        } = self
            .recognize_world(&planner, &instructions, config.enabled, context, trace)
            .await?;
        planner.accept_recognitions(background, results)?;
        if let Some(mut drawn) = deferred
            .map(|template| template.narrow(&planner))
            .transpose()?
            .flatten()
        {
            drawn.task.bind(context, &attempt_id, &request_id)?;
            let call = self.call(&drawn.task)?;
            let raw = call.start(&drawn.task).await?;
            let mut events = Vec::new();
            let result = drawn.recognize(&call, raw, &mut events).await;
            self.record_events(&drawn.task, events, trace).await?;
            planner.apply_draw_characterizations(&result?.characterizations)?;
        }
        self.design_creative(&mut planner, config, context, input, &root, trace)
            .await?;
        trace
            .record_stage(
                "drama_draw",
                "local",
                "recency_weighted_rng",
                &serde_json::to_string(&planner.state.drama)?,
                ModelMetrics::default(),
            )
            .await?;
        planner.into_plan()
    }
    async fn recognize_world(
        &self,
        planner: &BackgroundPlanner,
        instructions: &str,
        enabled: bool,
        context: &ContextDraft,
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
            .map(|index| planner.characterization_template(tasks.remove(index)));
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
                for (task, raw) in tasks.iter().zip(&raw) {
                    if let Ok(raw) = raw {
                        let client = self.client(task)?;
                        trace
                            .record_model_stage(
                                &format!("{}_unapplied", task.request.name),
                                client.backend_name(),
                                client.model_name(),
                                raw,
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

#[cfg(test)]
mod tests {
    use super::{
        Error, PlanningPipeline, PlanningPrompts, PlanningRequest, PlanningTask, Result, Storage,
        StructuredClient,
    };
    use crate::inference::types::{CallOptions, StructuredRequest};
    struct NamedClient(&'static str);
    impl StructuredClient for NamedClient {
        fn model_name(&self) -> &str {
            self.0
        }
        fn backend_name(&self) -> &'static str {
            "fixture"
        }
        fn complete<'a>(
            &'a self,
            _: &'a StructuredRequest,
        ) -> std::pin::Pin<
            Box<
                dyn std::future::Future<
                        Output = Result<crate::inference::types::ModelOutput<serde_json::Value>>,
                    > + Send
                    + 'a,
            >,
        > {
            Box::pin(std::future::ready(Err(Error::InvalidModelOutput(
                "routing test must not make model calls".into(),
            ))))
        }
    }
    #[tokio::test]
    async fn task_assignment_ignores_names_and_retains_explicit_fallbacks() {
        let directory = tempfile::tempdir().unwrap();
        let storage = Storage::open(directory.path().join("db")).await.unwrap();
        let planner = NamedClient("planner");
        let background = NamedClient("background");
        let persona = NamedClient("persona");
        let assessment = NamedClient("assessment");
        let designer = NamedClient("designer");
        let mut pipeline = PlanningPipeline {
            storage: &storage,
            prompts: PlanningPrompts {
                planner: None,
                drama_designer: None,
            },
            planner: Some(&planner),
            background_planner: Some(&background),
            persona: Some(&persona),
            drama_assessment: Some(&assessment),
            event_designer: Some(&designer),
        };
        for (task, expected) in [
            (PlanningTask::Background, "background"),
            (PlanningTask::Persona, "persona"),
            (PlanningTask::Metrics, "persona"),
            (PlanningTask::Characterizations, "persona"),
            (PlanningTask::Events, "assessment"),
            (PlanningTask::OpeningReview, "assessment"),
            (PlanningTask::Interaction, "planner"),
            (PlanningTask::Coupling, "designer"),
            (PlanningTask::Setups, "designer"),
            (PlanningTask::Opening, "designer"),
            (PlanningTask::Payoff, "designer"),
            (PlanningTask::OpeningRevision, "designer"),
        ] {
            let request = PlanningRequest {
                task,
                committed_turns: vec![],
                request: StructuredRequest {
                    logical_context: None,
                    name: "background_update_replay".into(),
                    instructions: String::new(),
                    developer_instructions: String::new(),
                    input: "{}".into(),
                    schema: serde_json::json!({}),
                    options: CallOptions::default(),
                },
            };
            assert_eq!(pipeline.client(&request).unwrap().model_name(), expected);
            if task == PlanningTask::Persona {
                pipeline.persona = None;
                assert_eq!(
                    pipeline.client(&request).unwrap().model_name(),
                    "assessment"
                );
                pipeline.drama_assessment = None;
                assert_eq!(pipeline.client(&request).unwrap().model_name(), "planner");
                pipeline.persona = Some(&persona);
                pipeline.drama_assessment = Some(&assessment);
            }
        }
        pipeline.event_designer = None;
        let request = PlanningRequest {
            task: PlanningTask::Coupling,
            committed_turns: vec![],
            request: StructuredRequest {
                logical_context: None,
                name: "background_update".into(),
                instructions: String::new(),
                developer_instructions: String::new(),
                input: "{}".into(),
                schema: serde_json::json!({}),
                options: CallOptions::default(),
            },
        };
        assert!(pipeline.client(&request).is_err());
    }
}
