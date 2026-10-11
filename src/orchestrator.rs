use crate::role_client::CorrectorOutput;
use crate::role_client::WriterOutput;
use futures::{StreamExt, stream::FuturesUnordered};
use sha2::{Digest, Sha256};
use std::{collections::HashMap, sync::Arc, time::Instant};
use time::{Duration, OffsetDateTime, format_description::well_known::Rfc3339};
use tokio::sync::Mutex;
use uuid::Uuid;

use crate::{
    Error, Result,
    llm::ModelContent,
    llm::{ModelMetrics, ModelOutput},
    model_input::{
        anchored_transcript_input, audit_input, context_cache_prefix, corrector_candidate_input,
        corrector_context_input, corrector_shared_input, recent_transcript_input,
        repair_instructions, verification_input, verification_repair_instructions,
        writer_context_cache_prefix, writer_revision_input, writer_tail,
    },
    prompt_config::{PromptConfig, render_player_character},
    role_client::{CorrectorClient, CorrectorScope, WriterClient},
    runtime_types::{
        AuditResult, CompletedTurn, ContextDraft, GenerationAttempt, GenerationStage, PendingTurn,
        Usage, WriterCache,
    },
    storage::Storage,
};

const CACHE_TTL_SECONDS: u64 = 3600;
const CACHE_RENEW_BEFORE_MINUTES: i64 = 15;
const CACHE_TAIL_TOKEN_THRESHOLD: u64 = 8192;
const CACHE_ESTIMATE_CHECK_THRESHOLD: u64 = 6144;
const MAX_REVISION_ROUNDS: usize = 3;

#[allow(clippy::too_many_arguments)]
fn corrector_scope(
    context: &ContextDraft,
    attempt_id: &str,
    request_id: &str,
    lane: &str,
    full_context: bool,
    sliding_window_turns: usize,
    cache_key: &str,
    base_instructions: &str,
    lane_instructions: &str,
) -> CorrectorScope {
    let mut hasher = Sha256::new();
    hasher.update(cache_key.as_bytes());
    hasher.update(lane.as_bytes());
    hasher.update(lane_instructions.as_bytes());
    hasher.update([u8::from(full_context)]);
    hasher.update(sliding_window_turns.to_le_bytes());
    hasher.update(context.session.context_revision.to_le_bytes());
    let start = if full_context {
        0
    } else {
        context
            .transcript
            .len()
            .saturating_sub(sliding_window_turns)
    };
    CorrectorScope {
        session_id: context.session.id.clone(),
        attempt_id: attempt_id.to_owned(),
        request_id: request_id.to_owned(),
        lane: lane.to_owned(),
        parent_turn_id: context.session.last_turn_id.clone(),
        context_revision: context.session.context_revision,
        config_fingerprint: format!("{:x}", hasher.finalize()),
        full_context,
        base_instructions: base_instructions.to_owned(),
        authoritative_turn_ids: context.transcript[start..]
            .iter()
            .map(|entry| entry.turn.id.clone())
            .collect(),
        developer_instructions: lane_instructions.to_owned(),
    }
}

#[derive(Default)]
struct PlannedWorld {
    snapshot: Option<crate::world::WorldState>,
    writer_input: String,
    authoritative_input: String,
}

pub struct Orchestrator<W, C> {
    planner: Option<Arc<dyn crate::llm::StructuredClient>>,
    background_planner: Option<Arc<dyn crate::llm::StructuredClient>>,
    drama_assessment: Option<Arc<dyn crate::llm::StructuredClient>>,
    event_designer: Option<Arc<dyn crate::llm::StructuredClient>>,
    storage: Storage,
    writer: W,
    corrector: C,
    prompts: PromptConfig,
    session_locks: Mutex<HashMap<String, Arc<Mutex<()>>>>,
}

impl<W: WriterClient, C: CorrectorClient> Orchestrator<W, C> {
    pub fn new(storage: Storage, writer: W, corrector: C, prompts: PromptConfig) -> Self {
        Self {
            planner: None,
            background_planner: None,
            drama_assessment: None,
            event_designer: None,
            storage,
            writer,
            corrector,
            prompts,
            session_locks: Mutex::new(HashMap::new()),
        }
    }

    #[must_use]
    pub fn with_planner(mut self, planner: Arc<dyn crate::llm::StructuredClient>) -> Self {
        self.planner = Some(planner);
        self
    }
    /// Override background authorship while retaining the recognition client.
    #[must_use]
    pub fn with_background_planner(
        mut self,
        client: Arc<dyn crate::llm::StructuredClient>,
    ) -> Self {
        self.background_planner = Some(client);
        self
    }

    /// Override persona and event recognition, including their repairs and caches.
    #[must_use]
    pub fn with_drama_assessment(mut self, client: Arc<dyn crate::llm::StructuredClient>) -> Self {
        self.drama_assessment = Some(client);
        self
    }

    fn planner_component_client(
        &self,
        request: &crate::llm::StructuredRequest,
    ) -> &dyn crate::llm::StructuredClient {
        if request.name == "activity_coupling" {
            self.event_designer
                .as_deref()
                .expect("activity coupling requires event designer client")
        } else if request.name == "background_update" {
            self.background_planner
                .as_deref()
                .or(self.planner.as_deref())
                .unwrap()
        } else if matches!(request.name.as_str(), "drama_persona" | "drama_events") {
            self.drama_assessment
                .as_deref()
                .or(self.planner.as_deref())
                .unwrap()
        } else {
            self.planner.as_deref().unwrap()
        }
    }

    pub fn planner_enabled(&self) -> bool {
        self.prompts.planner.is_some()
    }
    #[must_use]
    pub fn with_event_designer(mut self, client: Arc<dyn crate::llm::StructuredClient>) -> Self {
        self.event_designer = Some(client);
        self
    }
    #[allow(clippy::too_many_lines)]
    pub async fn run_turn(
        &self,
        session_id: &str,
        input: &str,
        request_id: Option<&str>,
    ) -> Result<CompletedTurn> {
        let input = self.resolve_option(session_id, input).await?;
        let request_id = request_id.map_or_else(|| Uuid::now_v7().to_string(), str::to_owned);
        if let Some(existing) = self
            .storage
            .completed_by_request(session_id, &request_id)
            .await?
        {
            return Ok(existing);
        }
        let initial_context = self.storage.load_context(session_id).await?;
        if self.planner_enabled() {
            self.storage.world_state(&initial_context.session).await?;
            if self.planner.is_none() {
                return Err(Error::InvalidPromptConfig(
                    "planner is enabled but no client is configured".into(),
                ));
            }
        }
        let _session_guard = if self.corrector.serializes_session_attempts() {
            let lock = {
                let mut locks = self.session_locks.lock().await;
                Arc::clone(
                    locks
                        .entry(session_id.to_owned())
                        .or_insert_with(|| Arc::new(Mutex::new(()))),
                )
            };
            let guard = lock.lock_owned().await;
            if let Some(existing) = self
                .storage
                .completed_by_request(session_id, &request_id)
                .await?
            {
                return Ok(existing);
            }
            let current = self.storage.get_session(session_id).await?;
            if current.last_turn_id != initial_context.session.last_turn_id {
                return Err(Error::ConcurrentTurnConflict);
            }
            Some(guard)
        } else {
            None
        };
        let context = if self.corrector.serializes_session_attempts() {
            self.storage.load_context(session_id).await?
        } else {
            initial_context
        };
        if context.session.player_character.trim().is_empty() {
            return Err(Error::MissingPlayerCharacter);
        }
        let attempt_id = Uuid::now_v7().to_string();
        let started_at = Instant::now();
        self.storage
            .start_attempt(GenerationAttempt {
                id: attempt_id.clone(),
                session_id: session_id.to_owned(),
                request_id: request_id.clone(),
                parent_turn_id: context.session.last_turn_id.clone(),
                status: "running".into(),
                error: None,
            })
            .await?;
        tracing::info!(
            attempt_id = %attempt_id,
            session_id = %session_id,
            turn_sequence = context.transcript.len() + 1,
            "turn started"
        );
        // Keep world snapshots out of every caller's future.
        let result = Box::pin(self.run_attempt(&context, &input, &request_id, &attempt_id)).await;
        match &result {
            Ok(turn) => tracing::info!(
                attempt_id = %attempt_id,
                turn_id = %turn.turn_id,
                elapsed_ms = started_at.elapsed().as_millis(),
                "turn committed"
            ),
            Err(error) => {
                tracing::warn!(
                    attempt_id = %attempt_id,
                    elapsed_ms = started_at.elapsed().as_millis(),
                    error = %error,
                    "turn failed; gameplay state was not advanced"
                );
                if let Err(record_error) = self
                    .storage
                    .fail_attempt(&attempt_id, &error.to_string())
                    .await
                {
                    tracing::error!(%attempt_id, error = %record_error, "failed to persist generation failure");
                }
            }
        }
        result
    }

    #[allow(clippy::too_many_lines)]
    async fn plan_world(
        &self,
        context: &ContextDraft,
        input: &str,
        attempt_id: &str,
        stage_index: &mut u32,
        usage: &mut Vec<Usage>,
    ) -> Result<PlannedWorld> {
        let Some(prompt) = &self.prompts.planner else {
            return Ok(PlannedWorld::default());
        };
        let instructions =
            render_player_character(&prompt.instructions, &context.session.player_character);
        let state = self.storage.world_state(&context.session).await?;
        let config = self.prompts.drama_designer.clone().ok_or_else(|| {
            Error::InvalidPromptConfig("planner requires drama configuration".into())
        })?;
        let seed = format!(
            "{}:{}",
            self.storage.root_session_id(&context.session.id).await?,
            context.session.last_turn_id.as_deref().unwrap_or("initial")
        );
        let mut planner = crate::background_planner::BackgroundPlanner::new(
            state,
            prompt.characters.clone(),
            config,
            context.clone(),
            input.into(),
            seed,
        )?;
        let (background_request, _) = planner.parallel_requests(&instructions)?;
        let drama_enabled = self
            .prompts
            .drama_designer
            .as_ref()
            .is_some_and(|c| c.enabled);
        // Background validation/repair proceeds while recognition is in flight.
        // Both lanes read one committed boundary; neither commits world effects.
        let background_task = async {
            let raw = self.start_planner_component(&background_request).await?;
            self.finish_planner_component::<crate::background::BackgroundUpdate>(
                background_request,
                raw,
                attempt_id,
                stage_index,
                usage,
                |value| {
                    planner.state.background.apply(
                        value,
                        &prompt.characters,
                        &context.session.player_character,
                        &context.current_time,
                    )?;
                    Ok(())
                },
            )
            .await
        };
        let mut recognition_requests = if drama_enabled {
            planner.recognition_requests(&instructions)?
        } else {
            vec![]
        };
        if let Some(request) = planner.coupling_request()? {
            if self.event_designer.is_none() {
                return Err(Error::InvalidPromptConfig(
                    "activity coupling requires an event designer client".into(),
                ));
            }
            recognition_requests.push(request);
        }
        let recognition_task = futures::future::join_all(
            recognition_requests
                .iter()
                .map(|request| self.start_planner_component(request)),
        );
        let (background, recognition_raw) = tokio::join!(background_task, recognition_task);
        let background = match background {
            Ok(value) => value,
            Err(error) => {
                for (request, raw) in recognition_requests.iter().zip(&recognition_raw) {
                    if let Ok(raw) = raw {
                        self.record_model_stage(
                            attempt_id,
                            stage_index,
                            &format!("{}_unapplied", request.name),
                            self.planner_component_client(request).backend_name(),
                            self.planner_component_client(request).model_name(),
                            raw,
                        )
                        .await?;
                        usage.push(raw.usage.clone());
                    }
                }
                return Err(error);
            }
        };
        let mut merged = serde_json::json!({});
        let mut first_error = None;
        // Record every successful sibling even if another task fails. Each
        // correction request contains only the rejected component's contract.
        for (request, raw) in recognition_requests.into_iter().zip(recognition_raw) {
            let coupling = request.name == "activity_coupling";
            let result = match raw {
                Ok(raw) => {
                    let name = request.name.clone();
                    self.finish_planner_component::<serde_json::Value>(
                        request,
                        raw,
                        attempt_id,
                        stage_index,
                        usage,
                        |value| planner.validate_recognition_component(&name, value, &background),
                    )
                    .await
                }
                Err(error) => Err(error),
            };
            match result {
                Ok(value) if coupling => {
                    planner.state.drama.as_mut().unwrap().activity_coupling =
                        Some(serde_json::from_value(value)?);
                }
                Ok(value) => merged
                    .as_object_mut()
                    .unwrap()
                    .extend(value.as_object().unwrap().clone()),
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
        let (drama, appearances) = if drama_enabled {
            let appearances = serde_json::from_value(
                merged
                    .as_object_mut()
                    .unwrap()
                    .remove("appearances")
                    .unwrap(),
            )?;
            (Some(serde_json::from_value(merged)?), appearances)
        } else {
            (None, vec![])
        };
        planner.accept(&crate::background::BackgroundOutput {
            background,
            drama,
            appearances,
        })?;
        self.design_creative(&mut planner, context, input, attempt_id, stage_index, usage)
            .await?;
        self.record_stage(
            attempt_id,
            stage_index,
            "drama_draw",
            "local",
            "recency_weighted_rng",
            &serde_json::to_string(&planner.state.drama)?,
            Usage::ZERO,
            ModelMetrics::default(),
        )
        .await?;
        let mut writer = planner.writer_input()?;
        let mut authority = planner.authoritative_input()?;
        let start = planner
            .state
            .through_time
            .as_deref()
            .ok_or_else(|| Error::InvalidModelOutput("planner omitted settled time".into()))?;
        let clock = format!(
            "\n\n## 本轮计时契约\n上一提交时间：{}。Planner 已结算至：{}。正文计时起点（narrative_start_time）：{}。此前的跳时及活动已结算，不重复计入 elapsed_minutes。连续性审校仅返回正文新增过程的分钟数，修订也使用同一起点。",
            context.current_time, start, start
        );
        writer.push_str(&clock);
        authority.push_str(&clock);
        Ok(PlannedWorld {
            snapshot: Some(planner.state),
            writer_input: writer,
            authoritative_input: authority,
        })
    }

    /// Cache accepted creative preparations separately from committed gameplay.
    fn planner_component_key(&self, request: &crate::llm::StructuredRequest) -> Result<String> {
        let client = self.planner_component_client(request);
        Ok(format!(
            "{:x}",
            Sha256::digest(format!(
                "planner-v16\n{}\n{}\n{}\n{}\n{}\n{}",
                client.backend_name(),
                client.model_name(),
                request.instructions,
                serde_json::to_string(&request.schema)?,
                request.input.text(),
                serde_json::to_string(&self.prompts.drama_designer)?
            ))
        ))
    }

    async fn start_planner_component(
        &self,
        request: &crate::llm::StructuredRequest,
    ) -> Result<ModelOutput<serde_json::Value>> {
        let key = self.planner_component_key(request)?;
        if let Some(value) = self
            .storage
            .prepared_step(&key, &request.input.text(), None)
            .await?
        {
            tracing::info!(component = %request.name, "planner component reused");
            return Ok(ModelOutput {
                value,
                usage: Usage::ZERO,
                metrics: ModelMetrics::default(),
                context: (),
            });
        }
        let client = self.planner_component_client(request);
        tracing::info!(component = %request.name, model = %client.model_name(), "planner component started");
        let started = Instant::now();
        let result = client.complete(request).await;
        tracing::info!(component = %request.name, elapsed_ms = started.elapsed().as_millis() as u64,
            succeeded = result.is_ok(), "planner component returned");
        result
    }

    #[allow(clippy::too_many_arguments)]
    async fn finish_planner_component<T: serde::de::DeserializeOwned>(
        &self,
        request: crate::llm::StructuredRequest,
        mut raw: ModelOutput<serde_json::Value>,
        attempt_id: &str,
        stage_index: &mut u32,
        usage: &mut Vec<Usage>,
        validate: impl Fn(&T) -> Result<()>,
    ) -> Result<T> {
        let client = self.planner_component_client(&request);
        let original = request.input.text();
        for round in 0..=2 {
            let decoded = request.decode::<T>(raw.clone()).and_then(|output| {
                validate(&output.value)?;
                Ok(output.value)
            });
            let stage = if decoded.is_ok() {
                request.name.clone()
            } else {
                format!("{}_invalid", request.name)
            };
            self.record_model_stage(
                attempt_id,
                stage_index,
                &stage,
                client.backend_name(),
                client.model_name(),
                &raw,
            )
            .await?;
            usage.push(raw.usage.clone());
            match decoded {
                Ok(value) => {
                    let key = self.planner_component_key(&request)?;
                    self.storage
                        .prepared_step(&key, &original, Some(&raw.value))
                        .await?;
                    return Ok(value);
                }
                Err(error) => {
                    self.record_stage(
                        attempt_id,
                        stage_index,
                        &format!("{}_validation_error", request.name),
                        "local",
                        "validator",
                        &error.to_string(),
                        Usage::ZERO,
                        ModelMetrics::default(),
                    )
                    .await?;
                    if round == 2 {
                        return Err(error);
                    }
                    let mut input: serde_json::Value = serde_json::from_str(&original)?;
                    input["protocol_correction"] = serde_json::json!({
                        "error":error.to_string(),"rejected_output":raw.value,
                        "instruction":"Repair only this component. Nothing was committed. Preserve valid decisions."});
                    let mut repair = request.clone();
                    repair.input = serde_json::to_string(&input)?.into();
                    raw = client.complete(&repair).await?;
                }
            }
        }
        unreachable!()
    }

    async fn creative_call<T: serde::de::DeserializeOwned>(
        &self,
        request: crate::llm::StructuredRequest,
        timeout_seconds: u64,
        trace: &mut Vec<(String, ModelOutput<serde_json::Value>)>,
        validate: impl Fn(&T) -> Result<()>,
    ) -> Result<T> {
        let client = self.event_designer.as_ref().ok_or_else(|| {
            Error::InvalidPromptConfig(
                "event-level drama requires an independent event designer client".into(),
            )
        })?;
        let original_input = request.input.text();
        let key = format!(
            "{:x}",
            Sha256::digest(format!(
                "creative-v16\n{}\n{}\n{}\n{}\n{}",
                client.backend_name(),
                client.model_name(),
                request.instructions,
                serde_json::to_string(&request.schema)?,
                original_input
            ))
        );
        if let Some(value) = self
            .storage
            .prepared_step(&key, &original_input, None)
            .await?
        {
            let value: T = serde_json::from_value(value)?;
            validate(&value)?;
            trace.push((
                format!("{}_replay", request.name),
                ModelOutput {
                    value: serde_json::Value::String(key),
                    usage: Usage::ZERO,
                    metrics: ModelMetrics::default(),
                    context: (),
                },
            ));
            return Ok(value);
        }
        let task = async {
            let mut repair = request.clone();
            for round in 0..=2 {
                let raw = client.complete(&repair).await?;
                trace.push((request.name.clone(), raw.clone()));
                let decoded = request.decode::<T>(raw.clone()).and_then(|out| {
                    validate(&out.value)?;
                    Ok(out)
                });
                match decoded {
                    Ok(_) => {
                        let value = self
                            .storage
                            .prepared_step(&key, &original_input, Some(&raw.value))
                            .await?
                            .unwrap();
                        return Ok(serde_json::from_value(value)?);
                    }
                    Err(error) if round < 2 => {
                        let mut value: serde_json::Value = serde_json::from_str(&original_input)?;
                        value["protocol_correction"] = serde_json::json!({"error":error.to_string(), "rejected_output":raw.value});
                        repair.input = serde_json::to_string(&value)?.into();
                    }
                    Err(error) => return Err(error),
                }
            }
            unreachable!()
        };
        tokio::time::timeout(std::time::Duration::from_secs(timeout_seconds), task)
            .await
            .map_err(|_| {
                Error::RequestTimeout(format!("{} exceeded {timeout_seconds}s", request.name))
            })?
    }

    async fn record_creative_trace(
        &self,
        trace: Vec<(String, ModelOutput<serde_json::Value>)>,
        attempt_id: &str,
        stage_index: &mut u32,
        usage: &mut Vec<Usage>,
    ) -> Result<()> {
        if trace.is_empty() {
            return Ok(());
        }
        let client = self.event_designer.as_ref().unwrap();
        for (stage, raw) in trace {
            self.record_model_stage(
                attempt_id,
                stage_index,
                &stage,
                if stage.ends_with("_replay") {
                    "local"
                } else {
                    client.backend_name()
                },
                if stage.ends_with("_replay") {
                    "prepared_cache"
                } else {
                    client.model_name()
                },
                &raw,
            )
            .await?;
            usage.push(raw.usage);
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments, clippy::too_many_lines)]
    async fn design_creative(
        &self,
        planner: &mut crate::background_planner::BackgroundPlanner,
        context: &ContextDraft,
        input: &str,
        attempt_id: &str,
        stage_index: &mut u32,
        usage: &mut Vec<Usage>,
    ) -> Result<()> {
        use crate::drama_events::{HookProposals, Openings};
        let Some(config) = self.prompts.drama_designer.as_ref().filter(|c| c.enabled) else {
            return Ok(());
        };
        let visible_changes = planner.visible_changes();
        let Some(state) = planner.state.drama.as_mut() else {
            return Ok(());
        };
        // Keep existing events/hooks intact; defer all creative calls while coordination is active.
        if state.strongly_coupled() {
            return Ok(());
        }
        let turn = context.transcript.len() + 1;
        let committed: Vec<_> = context
            .transcript
            .iter()
            .map(|t| (t.turn.turn_sequence as usize, t.narrative.clone()))
            .collect();
        let mut foreground = planner.state.background.foreground.clone();
        foreground.retain(|a| !state.topology.omitted().contains(a));
        foreground.push(context.session.player_character.clone());
        let dc = &config.event_designer;
        let seed = serde_json::to_string(
            &serde_json::json!({"boundary":context.session.last_turn_id,"input":input,"state":state,"config":config,"root":self.storage.root_session_id(&context.session.id).await?}),
        )?;
        let base = serde_json::json!({"scene":context.scene_context,"canon":context.character_canon,
            "current_time":planner.state.through_time,"foreground":foreground,"visible_changes":visible_changes,
            "player_character":context.session.player_character,"current_input":input,
            "committed_turns":context.transcript.iter().skip(context.transcript.len().saturating_sub(config.intervention.window)).map(|t| serde_json::json!({"turn":t.turn.turn_sequence,"user_input":t.turn.user_input,"narrative":t.narrative})).collect::<Vec<_>>(),"recent_events":state.creative.recent(dc.recent_events),
            "candidate_count":dc.candidate_count,"protected_actors":state.protected_actors,"topology_adjustments":state.topology.adjustments,"omitted_actors":state.topology.omitted()});
        let make_request = |phase: &str,
                            extra: serde_json::Value,
                            schema: serde_json::Value|
         -> Result<crate::llm::StructuredRequest> {
            let mut value = base.clone();
            value["phase"] = phase.into();
            value["task"] = extra;
            Ok(crate::llm::StructuredRequest {
                name: format!("drama_{phase}"),
                instructions: render_player_character(
                    &dc.instructions,
                    &context.session.player_character,
                ),
                developer_instructions: String::new(),
                options: crate::llm::CallOptions {
                    thinking_enabled: Some(true),
                    ..Default::default()
                },
                input: serde_json::to_string(&value)?.into(),
                schema,
            })
        };
        let setup_request = if state.creative.closed_unattempted().is_empty() {
            None
        } else {
            Some(make_request(
                "setups",
                serde_json::to_value(state.creative.closed_unattempted())?,
                serde_json::to_value(schemars::schema_for!(HookProposals))?,
            )?)
        };
        let mut setup_trace = Vec::new();
        // New hooks can only be proposed/established, never ready in this call.
        // Existing ready hooks and pending openings therefore do not depend on setups.
        let setup_task = async {
            if let Some(request) = setup_request {
                self.creative_call::<HookProposals>(
                    request,
                    dc.timeout_seconds,
                    &mut setup_trace,
                    |p| {
                        state.creative.clone().accept_hooks(
                            p,
                            &committed,
                            dc.candidate_count,
                            &seed,
                            turn,
                        )
                    },
                )
                .await
                .map(Some)
            } else {
                Ok(None)
            }
        };
        let blocked = state
            .last_trace
            .as_ref()
            .and_then(|t| t["assessment"]["block_new_reason"].as_str())
            .is_some();
        let topology_priority = state
            .pending_allocation
            .as_ref()
            .is_some_and(|p| p.direction.topology_allocation)
            || state
                .directions()
                .any(|d| d.topology_allocation && d.episode.created_turn == turn);
        let ready = (!blocked && !topology_priority)
            .then(|| state.creative.ready_hook().cloned())
            .flatten();
        let pending = state.pending_allocation.clone();
        let (phase, extra, required, counterparts) = if let Some(hook) = &ready {
            ("payoff", serde_json::to_value(hook)?, vec![], vec![])
        } else if let Some(p) = &pending {
            let event_selections: Vec<_> = p
                .direction
                .episode
                .selections
                .iter()
                .filter(|s| s.realization.scale == crate::drama_realization::Scale::MultiBeat)
                .collect();
            let required: Vec<_> = event_selections.iter().map(|s| s.actor.clone()).collect();
            let counterparts: Vec<_> = event_selections
                .iter()
                .filter(|s| s.realization.required)
                .filter_map(|s| s.realization.counterpart.clone())
                .collect();
            ("opening", p.direction.brief(), required, counterparts)
        } else {
            let setups = setup_task.await;
            self.record_creative_trace(setup_trace, attempt_id, stage_index, usage)
                .await?;
            if let Some(setups) = setups? {
                state.creative.accept_hooks(
                    &setups,
                    &committed,
                    dc.candidate_count,
                    &seed,
                    turn,
                )?;
            }
            return Ok(());
        };
        let opening_foreground: Vec<_> = foreground
            .iter()
            .filter(|a| phase != "opening" || !state.protected_actors.contains(*a))
            .cloned()
            .collect();
        let mut request = make_request(
            phase,
            extra,
            serde_json::to_value(schemars::schema_for!(Openings))?,
        )?;
        if phase == "opening" {
            let mut value: serde_json::Value = serde_json::from_str(&request.input.text())?;
            value["foreground"] = serde_json::to_value(&opening_foreground)?;
            request.input = serde_json::to_string(&value)?.into();
        }
        let mut opening_trace = Vec::new();
        let opening_task =
            self.creative_call::<Openings>(request, dc.timeout_seconds, &mut opening_trace, |p| {
                if !p.candidates.is_empty() && p.candidates.len() != dc.candidate_count {
                    return Err(Error::InvalidModelOutput(
                        "return configured candidate count or an empty list".into(),
                    ));
                }
                Ok(())
            });
        let (setups, openings) = tokio::join!(setup_task, opening_task);
        self.record_creative_trace(setup_trace, attempt_id, stage_index, usage)
            .await?;
        self.record_creative_trace(opening_trace, attempt_id, stage_index, usage)
            .await?;
        if let Some(setups) = setups? {
            state
                .creative
                .accept_hooks(&setups, &committed, dc.candidate_count, &seed, turn)?;
        }
        let result = openings?;
        let mut beginnings = std::collections::BTreeSet::new();
        let valid: Vec<_> = result
            .candidates
            .iter()
            .enumerate()
            .filter(|(_, p)| {
                beginnings.insert(p.beginning.trim())
                    && if phase == "payoff" {
                        p.validate_payoff(&opening_foreground)
                    } else {
                        p.validate(&opening_foreground, &required)
                    }
                    && counterparts.iter().all(|a| p.actors.contains(a))
            })
            .collect();
        let chosen = if valid.is_empty() {
            state.creative.opening_trace = Some(
                serde_json::json!({"phase":phase,"valid_indices":[],"selected_index":null,"reason":"no eligible candidate; allocation not consumed"}),
            );
            None
        } else {
            let (i, point) = crate::drama::pick(&seed, phase, &vec![1; valid.len()]);
            state.creative.opening_trace = Some(
                serde_json::json!({"phase":phase,"valid_indices":valid.iter().map(|(i,_)| i).collect::<Vec<_>>(),"point":point,"selected_index":valid[i].0}),
            );
            Some(valid[i].1.clone())
        };
        if let Some(hook) = ready {
            if chosen.is_some() {
                state.creative.selected_payoff = Some(hook.id);
                state.creative.payoff_opening = chosen;
            }
        } else {
            state.accept_opening(chosen, config, turn);
        }
        Ok(())
    }

    #[allow(clippy::too_many_lines)]
    async fn run_attempt(
        &self,
        context: &ContextDraft,
        input: &str,
        request_id: &str,
        attempt_id: &str,
    ) -> Result<CompletedTurn> {
        let mut stage_index = 0;
        let mut usage = Vec::new();
        let plan = self
            .plan_world(context, input, attempt_id, &mut stage_index, &mut usage)
            .await?;
        let (final_result, final_writer_response) = self
            .generate_reviewed(
                context,
                input,
                request_id,
                attempt_id,
                &plan,
                &mut stage_index,
                &mut usage,
            )
            .await?;
        let world_snapshot = plan.snapshot;
        let pending_turn_id = Uuid::now_v7().to_string();
        let parent_turn_id = context.session.last_turn_id.clone();
        let turn_sequence = context
            .transcript
            .last()
            .map_or(1, |entry| entry.turn.turn_sequence + 1);
        let narrative_start = world_snapshot
            .as_ref()
            .and_then(|s| s.through_time.as_deref())
            .unwrap_or(&context.current_time);
        if crate::world::timestamp(narrative_start)?
            < crate::world::timestamp(&context.current_time)?
        {
            return Err(Error::InvalidModelOutput(
                "narrative start precedes committed time; nothing committed".into(),
            ));
        }
        let end_time = advance_time(narrative_start, final_result.elapsed_minutes)?;
        if let Some(at) = world_snapshot
            .as_ref()
            .and_then(|s| s.through_time.as_ref())
            && crate::world::timestamp(at)? > crate::world::timestamp(&end_time)?
        {
            return Err(Error::InvalidModelOutput(
                "audited turn time precedes world timeline; nothing committed".into(),
            ));
        }
        let completed = self
            .storage
            .commit_turn(PendingTurn {
                world_snapshot,
                turn_id: pending_turn_id,
                request_id: request_id.to_owned(),
                session_id: context.session.id.clone(),
                parent_turn_id,
                turn_sequence,
                user_input: input.to_owned(),
                end_time,
                result: final_result,
                usage,
                attempt_id: attempt_id.to_owned(),
                writer_model: self.writer.model_name().to_owned(),
                // Persist visible model history, but not opaque reasoning state. Subsequent turns
                // already receive the committed narrative and should reason afresh from it.
                writer_response: final_writer_response.without_thought_signatures(),
                context_revision: context.session.context_revision,
            })
            .await?;
        if let Err(error) = self.corrector.sync_committed_attempt(attempt_id).await {
            tracing::warn!(%attempt_id, %error, "deferred Codex canonical marker sync");
        }
        Ok(completed)
    }

    #[allow(clippy::too_many_arguments, clippy::too_many_lines)]
    async fn generate_reviewed(
        &self,
        context: &ContextDraft,
        input: &str,
        request_id: &str,
        attempt_id: &str,
        plan: &PlannedWorld,
        stage_index: &mut u32,
        usage: &mut Vec<Usage>,
    ) -> Result<(crate::runtime_types::TurnDraft, ModelContent)> {
        let world_writer = &plan.writer_input;
        let world_authority = &plan.authoritative_input;
        let writer_instructions = render_player_character(
            &self.prompts.writer.instructions,
            &context.session.player_character,
        );
        let corrector_instructions = render_player_character(
            &self.prompts.corrector.instructions,
            &context.session.player_character,
        );
        let verification_instructions = render_player_character(
            &self.prompts.corrector.verification,
            &context.session.player_character,
        );
        let cache_started_at = Instant::now();
        let (cache, anchor_index, cache_event, cache_detail) = self
            .ensure_writer_cache(context, &writer_instructions)
            .await?;
        let cache_duration_ms = elapsed_ms(cache_started_at);
        if let Some(event) = cache_event {
            self.record_stage(
                attempt_id,
                stage_index,
                &event,
                self.writer.backend_name(),
                self.writer.model_name(),
                &cache_detail,
                Usage::ZERO,
                ModelMetrics {
                    duration_ms: cache_duration_ms,
                    request_attempts: 0,
                    retry_wait_ms: 0,
                },
            )
            .await?;
            tracing::info!(
                attempt_id = %attempt_id,
                event = %event,
                cached_tokens = cache.as_ref().map_or(0, |cache| cache.cached_tokens),
                duration_ms = cache_duration_ms,
                anchor_turn = cache
                    .as_ref()
                    .and_then(|cache| cache.anchor_turn_id.as_deref())
                    .unwrap_or("none"),
                "writer cache strategy selected"
            );
        }
        let cache_name = cache.as_ref().map(|cache| cache.cache_name.as_str());
        let mut writer_history = self.writer_history(context, anchor_index).await?;
        if cache_name.is_none() {
            writer_history =
                writer_cache_contents(writer_context_cache_prefix(context), writer_history);
        }
        let mut draft_input = writer_tail(
            context,
            anchor_index,
            input,
            self.prompts.writer.options_enabled,
        );
        draft_input.push_str(world_writer);
        if let Some(styles) = &self.prompts.writer.expression_styles {
            let boundary = format!(
                "{}:{}",
                self.storage.root_session_id(&context.session.id).await?,
                context.session.last_turn_id.as_deref().unwrap_or("initial")
            );
            let draws = styles.draw(&boundary, &context.session.player_character);
            let draws_json = serde_json::to_string(&draws)?;
            self.record_stage(
                attempt_id,
                stage_index,
                "expression_draw",
                "local",
                "equal_weight_rng",
                &draws_json,
                Usage::ZERO,
                ModelMetrics::default(),
            )
            .await?;
            draft_input.push_str("\n\n## 本轮独立表达签\n");
            draft_input.push_str(&draws_json);
            draft_input.push_str("\n表达签只用于人物本轮实际发生的表达，不要求人物出场、发言或使用。不需要先抽中人设侧面；先依完整人设、当前情境与已有方向形成反应，再在相容落点局部采用。没有落点或与当前状态冲突时可不用。不得为了兑现签新增情绪、欲望、疑问、事件或互动对象；保留实际需要的回应、感谢与赞美。omit 与玩家控制边界优先，不借表达签恢复被省略人物的独立对白、动作或静默姿态。自然表达不另加手法，不默认每轮重演旧的表达套路。签是创作提示，不是世界事实或必须兑现的审校要求。");
        }
        let draft_output = self
            .writer
            .write(
                &writer_instructions,
                &writer_history,
                &draft_input,
                cache_name,
                self.prompts.writer.options_enabled,
                self.prompts.writer.thinking_enabled,
            )
            .await?;
        // Keep the provider-native response only inside this attempt. It lets a revision resume
        // the draft's reasoning without carrying opaque thought state into future story turns.
        let draft_response = writer_response(
            &draft_output,
            self.prompts.writer.revision_thought_signatures,
        )?;
        draft_output.value.validate(
            self.prompts.writer.options_enabled,
            &context.session.player_character,
        )?;
        self.record_model_stage(
            attempt_id,
            stage_index,
            "writer_draft",
            self.writer.backend_name(),
            self.writer.model_name(),
            &draft_output,
        )
        .await?;
        tracing::info!(
            attempt_id = %attempt_id,
            duration_ms = draft_output.metrics.duration_ms,
            request_attempts = draft_output.metrics.request_attempts,
            retry_wait_ms = draft_output.metrics.retry_wait_ms,
            input_tokens = draft_output.usage.input_tokens,
            cached_input_tokens = draft_output.usage.cached_input_tokens,
            cache_write_input_tokens = draft_output.usage.cache_write_input_tokens,
            output_tokens = draft_output.usage.output_tokens,
            visible_output_tokens = draft_output.usage.visible_output_tokens,
            reasoning_tokens = draft_output.usage.reasoning_tokens,
            "writer draft completed"
        );
        writer_history.push(ModelContent::user_text(draft_input.clone()));
        writer_history.push(draft_response.clone());
        usage.push(draft_output.usage.clone());
        let corrector_cache_prefix = context_cache_prefix(context);
        let corrector_anchored_history = anchored_transcript_input(context, anchor_index);
        let root_session_id = self.storage.root_session_id(&context.session.id).await?;
        let cache_key = corrector_cache_key(
            &root_session_id,
            self.corrector.model_name(),
            &corrector_instructions,
            context,
        );
        let full_shared = corrector_shared_input(context, anchor_index, input, &draft_output.value)
            + world_authority;
        let recent_shared =
            corrector_candidate_input(context, input, &draft_output.value) + world_authority;
        let recent_history =
            recent_transcript_input(context, self.prompts.corrector.sliding_window_turns);
        let voice_window = self.prompts.corrector.voice_monitor.as_ref().and_then(|c| {
            crate::voice_monitor::Window::new(context, &draft_output.value.narrative, c)
        });
        let (audit_outputs, parallel_wall_ms) = self
            .run_audits(
                context,
                &corrector_instructions,
                attempt_id,
                request_id,
                &cache_key,
                &corrector_cache_prefix,
                &corrector_anchored_history,
                &recent_history,
                &full_shared,
                &recent_shared,
                voice_window.as_ref(),
                stage_index,
                usage,
            )
            .await?;
        let voice_decision = if let Some(window) = &voice_window {
            let assessment = self
                .prompts
                .corrector
                .audits
                .iter()
                .zip(&audit_outputs)
                .find(|(p, _)| p.name == "stable_character")
                .and_then(|(_, o)| o.value.voice_style.clone())
                .ok_or_else(|| {
                    Error::InvalidModelOutput(
                        "stable_character did not return required voice_style assessment".into(),
                    )
                })?;
            let boundary = format!(
                "{}:{}",
                root_session_id,
                context.session.last_turn_id.as_deref().unwrap_or("initial")
            );
            let decision = window.decide(
                assessment,
                self.prompts.corrector.voice_monitor.as_ref().unwrap(),
                &boundary,
            )?;
            self.record_stage(
                attempt_id,
                stage_index,
                "voice_style_decision",
                "local",
                "recency_probability_rng",
                &serde_json::to_string(&decision)?,
                Usage::ZERO,
                ModelMetrics::default(),
            )
            .await?;
            Some(decision)
        } else {
            None
        };
        let voice_audit = voice_decision.as_ref().map(|d| AuditResult {
            requires_revision: d.requires_revision,
            review: d.repair(),
            elapsed_minutes: None,
            voice_style: None,
        });
        let mut audits = self
            .prompts
            .corrector
            .audits
            .iter()
            .zip(&audit_outputs)
            .map(|(prompt, output)| (prompt.name.as_str(), &output.value))
            .collect::<Vec<_>>();
        if let Some(audit) = &voice_audit {
            audits.push(("voice_style_frequency", audit));
        }
        let audited_elapsed_minutes = audits
            .first()
            .and_then(|(_, audit)| audit.elapsed_minutes)
            .ok_or_else(|| {
                Error::InvalidModelOutput(
                    "continuity_reality audit did not return elapsed_minutes".into(),
                )
            })?;
        let needs_revision = audits.iter().any(|(_, audit)| audit.requires_revision);
        let revision_names = audits
            .iter()
            .filter_map(|(name, audit)| audit.requires_revision.then_some(*name))
            .collect::<Vec<_>>();
        tracing::info!(
            attempt_id = %attempt_id,
            parallel_wall_ms,
            audited_elapsed_minutes,
            needs_revision,
            revisions = ?revision_names,
            "corrector audits completed"
        );
        let (final_result, final_writer_response) = if needs_revision {
            let mut original_repair = repair_instructions(&audits);
            if let Some(decision) = &voice_decision
                && decision.disallowed
                && !decision.requires_revision
            {
                original_repair.push_str("\n本轮 runtime 声线抽签已禁止香草技术腔。候选原本没有此风格；修复其他问题时也不得新引入该风格，不重新抽签。\n");
            }
            let mut active_repair = original_repair.clone();
            let mut candidate = draft_output.value.clone();
            let mut accepted = None;
            for round in 1..=MAX_REVISION_ROUNDS {
                let mut revision_input = writer_revision_input(
                    context,
                    anchor_index,
                    input,
                    &candidate,
                    &active_repair,
                    self.prompts.writer.options_enabled,
                );

                revision_input.push_str(world_writer);
                let revised = self
                    .writer
                    .write(
                        &writer_instructions,
                        &writer_history,
                        &revision_input,
                        cache_name,
                        self.prompts.writer.options_enabled,
                        self.prompts.writer.thinking_enabled,
                    )
                    .await?;
                let revised_response =
                    writer_response(&revised, self.prompts.writer.revision_thought_signatures)?;
                writer_history.push(ModelContent::user_text(revision_input));
                writer_history.push(revised_response.clone());
                revised.value.validate(
                    self.prompts.writer.options_enabled,
                    &context.session.player_character,
                )?;
                let revision_stage = if round == 1 {
                    "writer_revision".to_owned()
                } else {
                    format!("writer_revision_{round}")
                };
                self.record_model_stage(
                    attempt_id,
                    stage_index,
                    &revision_stage,
                    self.writer.backend_name(),
                    self.writer.model_name(),
                    &revised,
                )
                .await?;
                usage.push(revised.usage.clone());
                tracing::info!(
                    attempt_id = %attempt_id,
                    revision_round = round,
                    duration_ms = revised.metrics.duration_ms,
                    request_attempts = revised.metrics.request_attempts,
                    retry_wait_ms = revised.metrics.retry_wait_ms,
                    input_tokens = revised.usage.input_tokens,
                    cached_input_tokens = revised.usage.cached_input_tokens,
                    cache_write_input_tokens = revised.usage.cache_write_input_tokens,
                    output_tokens = revised.usage.output_tokens,
                    visible_output_tokens = revised.usage.visible_output_tokens,
                    reasoning_tokens = revised.usage.reasoning_tokens,
                    "writer revision completed"
                );

                let verification_shared =
                    corrector_context_input(context, anchor_index, input) + world_authority;
                let verification = self
                    .corrector
                    .verify_scoped(
                        corrector_scope(
                            context,
                            attempt_id,
                            request_id,
                            "verification",
                            true,
                            self.prompts.corrector.sliding_window_turns,
                            &cache_key,
                            &corrector_instructions,
                            &verification_instructions,
                        ),
                        &corrector_cache_prefix,
                        &corrector_anchored_history,
                        &verification_shared,
                        &verification_input(
                            &active_repair,
                            &draft_output.value,
                            &candidate,
                            &revised.value,
                        ),
                        &cache_key,
                    )
                    .await?;
                let verification_stage = if round == 1 {
                    "verification".to_owned()
                } else {
                    format!("verification_{round}")
                };
                self.record_model_stage(
                    attempt_id,
                    stage_index,
                    &verification_stage,
                    self.corrector.backend_name(),
                    self.corrector.model_name(),
                    &verification,
                )
                .await?;
                usage.push(verification.usage.clone());
                tracing::debug!(
                    attempt_id = %attempt_id,
                    revision_round = round,
                    passed = verification.value.passed,
                    review = %verification.value.review,
                    "corrector verification result"
                );
                if verification.value.passed {
                    let continuity_prompt = &self.prompts.corrector.audits[0];
                    let continuity_question = render_player_character(
                        &continuity_prompt.question,
                        &context.session.player_character,
                    );
                    let revised_shared =
                        corrector_shared_input(context, anchor_index, input, &revised.value)
                            + world_authority;
                    let continuity = self
                        .corrector
                        .audit_scoped(
                            corrector_scope(
                                context,
                                attempt_id,
                                request_id,
                                "audit:continuity_reality",
                                true,
                                self.prompts.corrector.sliding_window_turns,
                                &cache_key,
                                &corrector_instructions,
                                &continuity_question,
                            ),
                            &corrector_cache_prefix,
                            &corrector_anchored_history,
                            &revised_shared,
                            audit_input(),
                            &cache_key,
                        )
                        .await?;
                    let continuity_stage = format!("revision_continuity_{round}");
                    self.record_model_stage(
                        attempt_id,
                        stage_index,
                        &continuity_stage,
                        self.corrector.backend_name(),
                        self.corrector.model_name(),
                        &continuity,
                    )
                    .await?;
                    usage.push(continuity.usage.clone());
                    if !continuity.value.requires_revision {
                        let mut revised = revised.value;
                        revised.elapsed_minutes =
                            continuity.value.elapsed_minutes.ok_or_else(|| {
                                Error::InvalidModelOutput(
                                    "revised continuity audit did not return elapsed_minutes"
                                        .into(),
                                )
                            })?;
                        accepted = Some((revised, revised_response));
                        break;
                    }
                    if round == MAX_REVISION_ROUNDS {
                        return Err(Error::InvalidModelOutput(format!(
                            "revised continuity audit failed after {MAX_REVISION_ROUNDS} revision rounds: {}",
                            continuity.value.review
                        )));
                    }
                    active_repair = verification_repair_instructions(
                        &original_repair,
                        &continuity.value.review,
                    );
                    candidate = revised.value;
                    continue;
                }
                if round == MAX_REVISION_ROUNDS {
                    return Err(Error::InvalidModelOutput(format!(
                        "corrector verification failed after {MAX_REVISION_ROUNDS} revision rounds: {}",
                        verification.value.review
                    )));
                }
                active_repair =
                    verification_repair_instructions(&original_repair, &verification.value.review);
                candidate = revised.value;
            }
            accepted.expect("a passing verification sets the accepted revision")
        } else {
            let mut draft = draft_output.value;
            draft.elapsed_minutes = audited_elapsed_minutes;
            (draft, draft_response)
        };

        Ok((final_result, final_writer_response))
    }

    #[allow(clippy::too_many_arguments, clippy::too_many_lines)]
    async fn run_audits(
        &self,
        context: &ContextDraft,
        corrector_instructions: &str,
        attempt_id: &str,
        request_id: &str,
        cache_key: &str,

        cache_prefix: &str,
        anchored_history: &str,
        recent_history: &str,
        full_shared: &str,
        recent_shared: &str,
        voice_window: Option<&crate::voice_monitor::Window>,
        stage_index: &mut u32,
        usage: &mut Vec<Usage>,
    ) -> Result<(Vec<CorrectorOutput<AuditResult>>, u64)> {
        let started_at = Instant::now();
        let voice_input = voice_window
            .map(crate::voice_monitor::Window::input)
            .transpose()?;
        let requests = self
            .prompts
            .corrector
            .audits
            .iter()
            .enumerate()
            .map(|(index, prompt)| {
                let mut question =
                    render_player_character(&prompt.question, &context.session.player_character);
                if prompt.name == "stable_character" {
                    if self.prompts.corrector.voice_monitor.is_some() {
                        question.push_str(crate::voice_monitor::INSTRUCTIONS);
                    } else {
                        question.push_str("\n没有 runtime 声线识别任务时 voice_style 返回 null。");
                    }
                }
                let history = if prompt.full_context {
                    anchored_history
                } else {
                    recent_history
                };
                let shared = if prompt.full_context {
                    full_shared
                } else {
                    recent_shared
                };
                let shared = if prompt.name == "stable_character" {
                    format!("{shared}{}", voice_input.as_deref().unwrap_or(""))
                } else {
                    shared.to_owned()
                };
                let input = audit_input();
                async move {
                    tracing::info!(attempt_id, audit=%prompt.name,"corrector audit started");
                    let result = self
                        .corrector
                        .audit_scoped(
                            corrector_scope(
                                context,
                                attempt_id,
                                request_id,
                                &format!("audit:{}", prompt.name),
                                prompt.full_context,
                                self.prompts.corrector.sliding_window_turns,
                                cache_key,
                                corrector_instructions,
                                &question,
                            ),
                            cache_prefix,
                            history,
                            &shared,
                            input,
                            cache_key,
                        )
                        .await;
                    (index, result)
                }
            });
        let mut results: FuturesUnordered<_> = requests.collect();
        let mut outputs = Vec::with_capacity(self.prompts.corrector.audits.len());
        let mut first_error = None;
        while let Some((index, result)) = results.next().await {
            match result {
                Ok(audit) => {
                    let name = &self.prompts.corrector.audits[index].name;
                    self.record_model_stage(
                        attempt_id,
                        stage_index,
                        &format!("audit_{name}"),
                        self.corrector.backend_name(),
                        self.corrector.model_name(),
                        &audit,
                    )
                    .await?;
                    usage.push(audit.usage.clone());
                    tracing::info!(attempt_id = %attempt_id, audit = %name,
                        duration_ms = audit.metrics.duration_ms,
                        requires_revision = audit.value.requires_revision,
                        "corrector audit completed");
                    outputs.push((index, audit));
                }
                Err(error) => {
                    let name = &self.prompts.corrector.audits[index].name;
                    tracing::error!(attempt_id,audit=%name,%error,"corrector audit failed");
                    self.record_stage(
                        attempt_id,
                        stage_index,
                        &format!("audit_{name}_error"),
                        self.corrector.backend_name(),
                        self.corrector.model_name(),
                        &error.to_string(),
                        Usage::ZERO,
                        ModelMetrics::default(),
                    )
                    .await?;
                    if first_error.is_none() {
                        first_error = Some(error);
                    }
                }
            }
        }
        if let Some(error) = first_error {
            return Err(error);
        }
        outputs.sort_by_key(|(index, _)| *index);
        Ok((
            outputs.into_iter().map(|(_, audit)| audit).collect(),
            elapsed_ms(started_at),
        ))
    }

    #[allow(clippy::too_many_lines)]
    async fn ensure_writer_cache(
        &self,
        context: &ContextDraft,
        writer_instructions: &str,
    ) -> Result<(Option<WriterCache>, usize, Option<String>, String)> {
        let Some(cache_client) = self.writer.explicit_cache() else {
            return Ok((
                None,
                0,
                Some("cache_inline".into()),
                serde_json::to_string_pretty(&serde_json::json!({
                    "mode": "inline",
                    "backend": self.writer.backend_name(),
                    "reason": "backend does not use an explicit application-managed cache"
                }))?,
            ));
        };
        let fingerprint = cache_fingerprint(context, writer_instructions);
        let root_session_id = self.storage.root_session_id(&context.session.id).await?;
        let existing = self
            .storage
            .latest_compatible_writer_cache(
                &root_session_id,
                context.session.last_turn_id.as_deref(),
                self.writer.model_name(),
                &fingerprint,
            )
            .await?;
        if let Some(mut cache) = existing {
            let anchor_index = match &cache.anchor_turn_id {
                None => Some(0),
                Some(anchor) => context
                    .transcript
                    .iter()
                    .position(|entry| &entry.turn.id == anchor)
                    .map(|index| index + 1),
            };
            if let Some(anchor_index) = anchor_index
                && !cache_expired(&cache.expires_at)?
            {
                let tail = self.writer_history(context, anchor_index).await?;
                let serialized_tail = serde_json::to_string(&tail)?;
                let estimate = estimate_tokens(&serialized_tail);
                let tail_fits = if estimate < CACHE_ESTIMATE_CHECK_THRESHOLD {
                    true
                } else {
                    match cache_client.count_tokens(&tail).await {
                        Ok(tokens) => tokens < CACHE_TAIL_TOKEN_THRESHOLD,
                        Err(error) => {
                            tracing::warn!(
                                error = %error,
                                "Gemini token count unavailable; attempting a fresh cache"
                            );
                            false
                        }
                    }
                };
                if tail_fits {
                    if cache_needs_renewal(&cache.expires_at)? {
                        match cache_client
                            .renew_cache(&cache.cache_name, CACHE_TTL_SECONDS)
                            .await
                        {
                            Ok(renewed) => {
                                cache.expires_at = renewed.expires_at;
                                cache.cached_tokens = renewed.cached_tokens;
                                self.storage.update_writer_cache(cache.clone()).await?;
                                return Ok((
                                    Some(cache.clone()),
                                    anchor_index,
                                    Some("cache_renew".into()),
                                    serde_json::to_string_pretty(&cache)?,
                                ));
                            }
                            Err(error) => {
                                tracing::warn!(
                                    error = %error,
                                    cache_name = %cache.cache_name,
                                    "Gemini cache renewal unavailable; using the current unexpired cache"
                                );
                                let detail = serde_json::to_string_pretty(&serde_json::json!({
                                    "mode": "explicit",
                                    "cache_name": cache.cache_name,
                                    "reason": error.to_string(),
                                }))?;
                                return Ok((
                                    Some(cache),
                                    anchor_index,
                                    Some("cache_renew_failed".into()),
                                    detail,
                                ));
                            }
                        }
                    }
                    return Ok((Some(cache), anchor_index, None, String::new()));
                }
            }
        }
        match self
            .create_writer_cache(context, writer_instructions, &fingerprint)
            .await
        {
            Ok((cache, anchor_index, event)) => Ok((
                Some(cache.clone()),
                anchor_index,
                event,
                serde_json::to_string_pretty(&cache)?,
            )),
            Err(error) if cache_provider_failure(&error) => {
                let anchor_index = 0;
                tracing::warn!(
                    error = %error,
                    anchor_index,
                    "Gemini explicit cache unavailable; using inline Writer context"
                );
                Ok((
                    None,
                    anchor_index,
                    Some("cache_fallback".into()),
                    serde_json::to_string_pretty(&serde_json::json!({
                        "mode": "inline",
                        "reason": error.to_string(),
                    }))?,
                ))
            }
            Err(error) => Err(error),
        }
    }

    async fn create_writer_cache(
        &self,
        context: &ContextDraft,
        writer_instructions: &str,
        fingerprint: &str,
    ) -> Result<(WriterCache, usize, Option<String>)> {
        let anchor_index = context.transcript.len();
        let contents = writer_cache_contents(
            writer_context_cache_prefix(context),
            self.writer_history(context, 0).await?,
        );
        let cache_client = self.writer.explicit_cache().ok_or_else(|| {
            Error::InvalidPromptConfig("explicit cache capability missing".into())
        })?;
        let created = cache_client
            .create_cache(
                writer_instructions,
                &contents,
                &format!("nekos-{}", context.session.id),
                CACHE_TTL_SECONDS,
            )
            .await?;
        let cache = WriterCache {
            session_id: context.session.id.clone(),
            model: self.writer.model_name().to_owned(),
            fingerprint: fingerprint.to_owned(),
            anchor_turn_id: context.transcript.last().map(|entry| entry.turn.id.clone()),
            cache_name: created.name,
            expires_at: created.expires_at,
            cached_tokens: created.cached_tokens,
        };
        self.storage.save_writer_cache(cache.clone()).await?;
        Ok((cache, anchor_index, Some("cache_create".into())))
    }

    async fn writer_history(
        &self,
        context: &ContextDraft,
        after: usize,
    ) -> Result<Vec<ModelContent>> {
        let mut history = Vec::with_capacity(
            context
                .transcript
                .len()
                .saturating_sub(after)
                .saturating_mul(2),
        );
        for entry in &context.transcript[after..] {
            history.push(ModelContent::user_text(format!(
                "## 已提交回合\n\n### 用户输入\n\n{}\n\n### 回合结束时间\n\n{}",
                entry.turn.user_input, entry.turn.end_time
            )));
            let response = self
                .storage
                .writer_response(&entry.turn.id, self.writer.model_name())
                .await?
                .unwrap_or_else(|| ModelContent::model_text(entry.narrative.clone()));
            // Thought signatures are scoped to draft/revision calls in the current attempt. Old
            // rows may still contain them, so strip defensively while rebuilding history/cache.
            history.push(response.without_thought_signatures());
        }
        Ok(history)
    }

    async fn record_model_stage<T: serde::Serialize, M>(
        &self,
        attempt_id: &str,
        stage_index: &mut u32,
        stage: &str,
        provider: &str,
        model: &str,
        output: &ModelOutput<T, M>,
    ) -> Result<()> {
        self.record_stage(
            attempt_id,
            stage_index,
            stage,
            provider,
            model,
            &serde_json::to_string_pretty(&output.value)?,
            output.usage.clone(),
            output.metrics,
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    async fn record_stage(
        &self,
        attempt_id: &str,
        stage_index: &mut u32,
        stage: &str,
        provider: &str,
        model: &str,
        output: &str,
        usage: Usage,
        metrics: ModelMetrics,
    ) -> Result<()> {
        self.storage
            .record_stage(GenerationStage {
                attempt_id: attempt_id.to_owned(),
                stage_index: *stage_index,
                stage: stage.to_owned(),
                provider: provider.to_owned(),
                model: model.to_owned(),
                output: output.to_owned(),
                usage: usage.clone(),
                duration_ms: metrics.duration_ms,
                request_attempts: metrics.request_attempts,
                retry_wait_ms: metrics.retry_wait_ms,
            })
            .await?;
        tracing::debug!(
            attempt_id = %attempt_id,
            stage_index = *stage_index,
            stage,
            provider,
            model,
            input_tokens = usage.input_tokens,
            cached_input_tokens = usage.cached_input_tokens,
            output_tokens = usage.output_tokens,
            visible_output_tokens = usage.visible_output_tokens,
            reasoning_tokens = usage.reasoning_tokens,
            total_tokens = usage.total_tokens,
            duration_ms = metrics.duration_ms,
            request_attempts = metrics.request_attempts,
            retry_wait_ms = metrics.retry_wait_ms,
            "generation stage persisted"
        );
        *stage_index += 1;
        Ok(())
    }

    async fn resolve_option(&self, session_id: &str, input: &str) -> Result<String> {
        let trimmed = input.trim();
        let Ok(number) = trimmed.parse::<usize>() else {
            return Ok(input.to_owned());
        };
        if number == 0 {
            return Ok(input.to_owned());
        }
        let options = self.storage.last_options(session_id).await?;
        Ok(options
            .get(number - 1)
            .map_or_else(|| input.to_owned(), |option| option.input.clone()))
    }

    pub fn storage(&self) -> &Storage {
        &self.storage
    }
}

fn writer_response<T: serde::Serialize>(
    output: &WriterOutput<T>,
    preserve_revision_thought_signature: bool,
) -> Result<ModelContent> {
    let response = match &output.context {
        Some(response) => response.clone(),
        None => ModelContent::model_text(serde_json::to_string(&output.value)?),
    };
    Ok(if preserve_revision_thought_signature {
        response
    } else {
        response.without_thought_signatures()
    })
}

fn cache_fingerprint(context: &ContextDraft, instructions: &str) -> String {
    let mut hash = Sha256::new();
    // Bump whenever cached-content role/layout semantics change so an unexpired cache created by
    // an older binary cannot be reused under the new interpretation.
    hash.update(b"writer-cache-format-v3-no-cross-turn-thought-signatures\0");
    for value in [
        instructions,
        &context.session.player_character,
        &context.character_canon,
        &context.scene_context,
    ] {
        hash.update(value.as_bytes());
        hash.update([0]);
    }
    format!("{:x}", hash.finalize())
}

fn writer_cache_contents(
    context_prefix: String,
    mut history: Vec<ModelContent>,
) -> Vec<ModelContent> {
    if let Some(first) = history.first_mut()
        && first.role == "user"
        && let Some(text) = first
            .parts
            .first_mut()
            .and_then(|part| part.get_mut("text"))
        && let Some(turn_text) = text.as_str()
    {
        *text = serde_json::Value::String(format!("{context_prefix}\n\n{turn_text}"));
    } else {
        history.insert(0, ModelContent::user_text(context_prefix));
    }
    history
}

fn corrector_cache_key(
    root_session_id: &str,
    model: &str,
    instructions: &str,
    context: &ContextDraft,
) -> String {
    let mut hash = Sha256::new();
    for value in [
        "nekos-corrector-cache-v1",
        root_session_id,
        model,
        instructions,
        &context.session.player_character,
        &context.character_canon,
        &context.scene_context,
    ] {
        hash.update(value.as_bytes());
        hash.update([0]);
    }
    format!("{:x}", hash.finalize())
}

fn estimate_tokens(text: &str) -> u64 {
    let mut cjk = 0_u64;
    let mut other = 0_u64;
    for character in text.chars() {
        let code = u32::from(character);
        if (0x3400..=0x9fff).contains(&code)
            || (0x3040..=0x30ff).contains(&code)
            || (0xac00..=0xd7af).contains(&code)
        {
            cjk += 1;
        } else {
            other += 1;
        }
    }
    cjk + other.div_ceil(4)
}

fn cache_provider_failure(error: &Error) -> bool {
    matches!(
        error,
        Error::Http(_)
            | Error::Json(_)
            | Error::Refusal(_)
            | Error::Incomplete(_)
            | Error::OutputLimit(_)
            | Error::InvalidModelOutput(_)
            | Error::Api { .. }
    )
}

fn elapsed_ms(started_at: Instant) -> u64 {
    u64::try_from(started_at.elapsed().as_millis()).unwrap_or(u64::MAX)
}

fn cache_expired(expires_at: &str) -> Result<bool> {
    let expiry = OffsetDateTime::parse(expires_at, &Rfc3339)
        .map_err(|error| Error::InvalidModelOutput(format!("invalid cache expiry: {error}")))?;
    Ok(expiry <= OffsetDateTime::now_utc())
}

fn cache_needs_renewal(expires_at: &str) -> Result<bool> {
    let expiry = OffsetDateTime::parse(expires_at, &Rfc3339)
        .map_err(|error| Error::InvalidModelOutput(format!("invalid cache expiry: {error}")))?;
    Ok(expiry <= OffsetDateTime::now_utc() + Duration::minutes(CACHE_RENEW_BEFORE_MINUTES))
}

fn advance_time(current: &str, elapsed_minutes: u32) -> Result<String> {
    let current = OffsetDateTime::parse(current, &Rfc3339)
        .map_err(|error| Error::InvalidWorldTime(error.to_string()))?;
    current
        .checked_add(Duration::minutes(i64::from(elapsed_minutes)))
        .ok_or_else(|| Error::InvalidWorldTime("elapsed time overflows RFC 3339 range".into()))?
        .format(&Rfc3339)
        .map_err(|error| Error::InvalidWorldTime(error.to_string()))
}

#[cfg(test)]
mod tests {
    use super::{advance_time, estimate_tokens, writer_cache_contents};
    use crate::llm::ModelContent;

    #[test]
    fn elapsed_minutes_advance_mechanically() {
        assert_eq!(
            advance_time("2026-09-03T12:59:00+09:00", 2).unwrap(),
            "2026-09-03T13:01:00+09:00"
        );
    }

    #[test]
    fn token_estimate_counts_cjk_more_densely_than_ascii() {
        assert_eq!(estimate_tokens("猫娘"), 2);
        assert_eq!(estimate_tokens("abcdefgh"), 2);
    }

    #[test]
    fn writer_cache_preserves_committed_roles() {
        let contents = writer_cache_contents(
            "固定背景".into(),
            vec![
                ModelContent::user_text("第一轮用户输入"),
                ModelContent::model_text("第一轮模型正文"),
            ],
        );
        assert_eq!(contents.len(), 2);
        assert_eq!(contents[0].role, "user");
        assert_eq!(contents[1].role, "model");
    }
}
