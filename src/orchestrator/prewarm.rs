//! Speculative recognition calls, their durable diagnostics and handoff to a turn.
use super::{Orchestrator, trace::AttemptTrace};
use crate::Result;
use crate::components::planning::prepared::{OutputOrigin, PlanningCallExecutor, PreparedOutput};
use crate::components::planning::{
    PlanningRequest, PlanningTask, WorldPlanningSession, persistence as planning_storage,
};
use futures::{StreamExt, stream::FuturesUnordered};
use nekos_contracts::persistence::{AttemptKind, AttemptStatus, GenerationAttempt};
use nekos_inference::types::StructuredClient;
use std::sync::{Arc, Weak};
use tokio::sync::{OwnedMutexGuard, oneshot};

pub(super) struct PrewarmedRecognitions {
    pub(super) boundary: nekos_contracts::persistence::Boundary,
    pub(super) outputs: PrewarmOutputs,
    pub(super) lease: Option<Weak<OwnedMutexGuard<()>>>,
    pub(super) lifecycle: PrewarmLifecycle,
}

pub(super) type PrewarmOutputs = std::collections::BTreeMap<PlanningTask, PrewarmReceiver>;

pub(super) struct PrewarmLifecycle {
    conclusion: oneshot::Sender<Option<String>>,
    finished: oneshot::Receiver<()>,
}
impl PrewarmLifecycle {
    pub(super) async fn finish(self, turn: Option<&str>) {
        let _ = self.conclusion.send(turn.map(str::to_owned));
        let _ = self.finished.await;
    }
}

pub(super) struct PrewarmReceiver {
    pub(super) input: String,
    pub(super) result: oneshot::Receiver<Result<PreparedOutput>>,
}

impl<W: StructuredClient + 'static, R: StructuredClient + 'static, P: StructuredClient + 'static>
    Orchestrator<W, R, P>
{
    /// Register every in-flight result before returning control to the input loop.
    pub async fn prewarm_world_recognition(
        self: &Arc<Self>,
        session_id: &str,
    ) -> Result<Option<tokio::task::JoinHandle<Result<()>>>> {
        let Some(config) = &self.planner else {
            return Ok(None);
        };
        let context =
            crate::components::context::persistence::load_context(&self.storage, session_id)
                .await?;
        let boundary = context.session.boundary();
        {
            let mut cache = self.prewarm.lock().expect("prewarm mutex poisoned");
            if cache
                .as_ref()
                .is_some_and(|entry| entry.boundary == boundary)
            {
                return Ok(None);
            }
            cache.take();
        }
        if context.require_player().is_err() {
            return Ok(None);
        }
        let root = self.storage.root_session_id(session_id).await?;
        let seed = context.session.branch_sampling_key(&root);
        let planner = WorldPlanningSession::new(
            planning_storage::planning_state(&self.storage, &boundary).await?,
            config,
            context,
            String::new(),
            seed,
        )?;
        let tasks = planner.recognition_tasks()?;
        if tasks.is_empty() {
            return Ok(None);
        }
        let id = uuid::Uuid::now_v7().to_string();
        let mut outputs = std::collections::BTreeMap::new();
        let mut jobs = Vec::new();
        for mut task in tasks {
            task.bind(planner.context(), &id, &id)?;
            let (sender, result) = oneshot::channel();
            outputs.insert(
                task.task,
                PrewarmReceiver {
                    input: task.request.input.text().into_owned(),
                    result,
                },
            );
            jobs.push((task, sender));
        }
        let lease = nekos_inference::lock_session_reuse(&self.inference_runtimes(), session_id)
            .await
            .map(Arc::new);
        let (conclusion, adopted) = oneshot::channel::<Option<String>>();
        let (finished, settled) = oneshot::channel();
        if self.storage.boundary(session_id).await? != boundary {
            return Ok(None);
        }
        {
            let mut cache = self.prewarm.lock().expect("prewarm mutex poisoned");
            if cache
                .as_ref()
                .is_some_and(|entry| entry.boundary == boundary)
            {
                return Ok(None);
            }
            *cache = Some(PrewarmedRecognitions {
                boundary: boundary.clone(),
                outputs,
                lease: lease.as_ref().map(Arc::downgrade),
                lifecycle: PrewarmLifecycle {
                    conclusion,
                    finished: settled,
                },
            });
        }
        let runtime = self.clone();
        Ok(Some(tokio::spawn(async move {
            runtime
                .storage
                .start_attempt(GenerationAttempt {
                    id: id.clone(),
                    request_id: id.clone(),
                    session_id: boundary.session_id,
                    parent_turn_id: boundary.head,
                    kind: AttemptKind::Prewarm,
                    status: AttemptStatus::Running,
                    linked_turn_id: None,
                    created_at: 0,
                    finished_at: None,
                })
                .await?;
            let cleanup = nekos_inference::SessionReuseCleanupGuard::new(
                runtime.inference_runtimes().into_iter().cloned().collect(),
                id.clone(),
            );
            let (cancelled, failure) = runtime.run_prewarm_calls(jobs, &id).await;
            // An adopter can share this lease while recognition is in flight. An idle
            // REPL must also allow independent options requests after prewarm finishes.
            let storage = runtime.storage.clone();
            drop(runtime);
            drop(lease);
            let committed = if failure.is_none() && !cancelled {
                adopted.await.ok().flatten()
            } else {
                None
            };
            cleanup
                .finish(committed.as_deref().map_or(
                    nekos_inference::AttemptCompletion::Aborted,
                    nekos_inference::AttemptCompletion::TurnCommitted,
                ))
                .await;
            if let Some(error) = failure {
                storage.fail_attempt(&id, &error).await?;
            } else if committed.is_none() {
                storage.cancel_attempt(&id).await?;
            } else {
                storage.complete_read_only_attempt(&id).await?;
            }
            let _ = finished.send(());
            Ok(())
        })))
    }
    async fn run_prewarm_calls(
        &self,
        jobs: Vec<(PlanningRequest, oneshot::Sender<Result<PreparedOutput>>)>,
        id: &str,
    ) -> (bool, Option<String>) {
        let mut trace = AttemptTrace::new(&self.storage, id, id);
        let mut pending: FuturesUnordered<_> = jobs
            .into_iter()
            .map(|(task, mut sender)| {
                let client = &self.clients.planning[&task.task];
                let call = PlanningCallExecutor {
                    client,
                    storage: &self.storage,
                };
                async move {
                    let result = tokio::select! {
                        biased;
                        value = call.start(&task) => Some(value),
                        _ = sender.closed() => None,
                    };
                    (task, client, sender, result)
                }
            })
            .collect();
        let mut cancelled = false;
        let mut failure = None;
        while let Some((task, client, sender, result)) = pending.next().await {
            let Some(result) = result else {
                cancelled = true;
                continue;
            };
            let result = async {
                let mut raw = result?;
                if matches!(raw.origin, OutputOrigin::Model) {
                    trace
                        .record_model_stage(
                            &task.request.name,
                            client.backend_name(),
                            client.model_name(),
                            &raw.output,
                        )
                        .await?;
                    raw.origin = OutputOrigin::PrewarmReplay;
                }
                Ok(raw)
            }
            .await;
            if let Err(error) = &result {
                failure = Some(format!("{error:#}"));
            }
            cancelled |= sender.send(result).is_err();
        }
        (cancelled, failure)
    }
}
