//! Tentative background recognition, creative preparations and their replay.
//! This pipeline has no Writer/Corrector dependency and never commits gameplay.
use crate::Error;
use crate::Result;
use crate::llm::{ModelMetrics, ModelOutput, StructuredClient};
use crate::prompt_config::render_player_character;
use crate::runtime_types::{ContextDraft, Usage};
use crate::storage::Storage;
use std::time::Instant;

use super::{PlannedWorld, trace::AttemptTrace};

pub(super) struct PlanningPrompts<'a> {
    pub(super) planner: Option<&'a crate::prompt_config::PlannerPrompt>,
    pub(super) drama_designer: Option<&'a crate::drama::DramaConfig>,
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
impl PlanningPipeline<'_> {
    fn planner_component_client(
        &self,
        request: &crate::llm::StructuredRequest,
    ) -> &dyn crate::llm::StructuredClient {
        if request.name == "activity_coupling" {
            self.event_designer
                .expect("activity coupling requires event designer client")
        } else if request.name == "background_update" {
            self.background_planner.or(self.planner).unwrap()
        } else if matches!(
            request.name.as_str(),
            "drama_persona" | "drama_metrics" | "drama_characterizations"
        ) {
            self.persona
                .or(self.drama_assessment)
                .or(self.planner)
                .unwrap()
        } else if matches!(
            request.name.as_str(),
            "drama_events" | "drama_opening_review"
        ) {
            self.drama_assessment.or(self.planner).unwrap()
        } else {
            self.planner.unwrap()
        }
    }

    #[allow(clippy::too_many_lines)]
    pub(super) async fn plan_world(
        &self,
        context: &ContextDraft,
        input: &str,
        trace: &mut AttemptTrace<'_>,
    ) -> Result<PlannedWorld> {
        let Some(prompt) = &self.prompts.planner else {
            return Ok(PlannedWorld::default());
        };
        let instructions =
            render_player_character(&prompt.instructions, &context.session.player_character);
        let state = self.storage.world_state(&context.session).await?;
        let config = self.prompts.drama_designer.cloned().ok_or_else(|| {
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
        let logical_attempt_id = trace.attempt_id().to_owned();
        let logical_request_id = trace.request_id().to_owned();
        let (mut background_request, _) = planner.parallel_requests(&instructions)?;
        attach_logical_context(
            &mut background_request,
            context,
            trace.attempt_id(),
            trace.request_id(),
        );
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
                trace,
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
        // Keep the committed-context template, but defer applicability until the
        // actual actor/facet/counterpart draw is known.
        let characterization_request = recognition_requests
            .iter()
            .position(|r| r.name == "drama_characterizations")
            .map(|i| recognition_requests.remove(i));
        if let Some(request) = planner.coupling_request()? {
            if self.event_designer.is_none() {
                return Err(Error::InvalidPromptConfig(
                    "activity coupling requires an event designer client".into(),
                ));
            }
            recognition_requests.push(request);
        }
        for request in &mut recognition_requests {
            attach_logical_context(request, context, &logical_attempt_id, &logical_request_id);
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
                        trace
                            .record_model_stage(
                                &format!("{}_unapplied", request.name),
                                self.planner_component_client(request).backend_name(),
                                self.planner_component_client(request).model_name(),
                                raw,
                            )
                            .await?;
                    }
                }
                return Err(error);
            }
        };
        // No metric call is needed before the comparison window is ready.
        let mut merged = serde_json::json!({"metrics":null});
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
                        trace,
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
        if let Some(mut request) = characterization_request {
            let mut payload: serde_json::Value = serde_json::from_str(&request.input.text())?;
            let selections = planner.drawn_characterization_selections();
            payload["drama"]["characterization_candidates"]
                .as_array_mut()
                .unwrap()
                .retain(|c| {
                    selections.iter().any(|s| {
                        c["actor"] == s.actor
                            && c["facet_id"] == s.facet.id
                            && c["counterpart"].as_str() == s.realization.counterpart.as_deref()
                    })
                });
            let ids: Vec<String> = payload["drama"]["characterization_candidates"]
                .as_array()
                .unwrap()
                .iter()
                .map(|c| c["id"].as_str().unwrap().to_owned())
                .collect();
            if !ids.is_empty() {
                request.input = serde_json::to_string(&payload)?.into();
                attach_logical_context(
                    &mut request,
                    context,
                    &logical_attempt_id,
                    &logical_request_id,
                );
                let raw = self.start_planner_component(&request).await?;
                let result: serde_json::Value = self.finish_planner_component(request, raw, trace, |value: &serde_json::Value| {
                    let verdicts: Vec<String> = serde_json::from_value(value["characterizations"].clone())?;
                    let mut seen = std::collections::BTreeSet::new();
                    if verdicts.iter().any(|id| !ids.contains(id) || !seen.insert(id)) {
                        return Err(Error::InvalidModelOutput("characterization verdicts must be unique IDs from the drawn candidate pool".into()));
                    }
                    Ok(())
                }).await?;
                planner.apply_draw_characterizations(&serde_json::from_value::<Vec<String>>(
                    result["characterizations"].clone(),
                )?)?;
            }
        }
        self.design_creative(&mut planner, context, input, trace)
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

    async fn start_planner_component(
        &self,
        request: &crate::llm::StructuredRequest,
    ) -> Result<ModelOutput<serde_json::Value>> {
        let key = request.preparation_key(self.planner_component_client(request))?;
        if let Some(key) = &key
            && let Some(value) = self
                .storage
                .prepared_step(key, &request.input.text(), None)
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

    async fn finish_planner_component<T: serde::de::DeserializeOwned>(
        &self,
        request: crate::llm::StructuredRequest,
        mut raw: ModelOutput<serde_json::Value>,
        trace: &mut AttemptTrace<'_>,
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
            trace
                .record_model_stage(&stage, client.backend_name(), client.model_name(), &raw)
                .await?;

            match decoded {
                Ok(value) => {
                    if let Some(key) = request.preparation_key(client)? {
                        self.storage
                            .prepared_step(&key, &original, Some(&raw.value))
                            .await?;
                    }
                    return Ok(value);
                }
                Err(error) => {
                    trace
                        .record_stage(
                            &format!("{}_validation_error", request.name),
                            "local",
                            "validator",
                            &error.to_string(),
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
        let client = self.event_designer.ok_or_else(|| {
            Error::InvalidPromptConfig(
                "event-level drama requires an independent event designer client".into(),
            )
        })?;
        let original_input = request.input.text();
        let key = request.preparation_key(client)?;
        if let Some(key) = &key
            && let Some(value) = self
                .storage
                .prepared_step(key, &original_input, None)
                .await?
        {
            let value: T = serde_json::from_value(value)?;
            validate(&value)?;
            trace.push((
                format!("{}_replay", request.name),
                ModelOutput {
                    value: serde_json::Value::String(key.clone()),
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
                    Ok(output) => {
                        if let Some(key) = &key {
                            let value = self
                                .storage
                                .prepared_step(key, &original_input, Some(&raw.value))
                                .await?
                                .ok_or_else(|| {
                                    Error::InvalidModelOutput("preparation was not saved".into())
                                })?;
                            let value: T = serde_json::from_value(value)?;
                            validate(&value)?;
                            return Ok(value);
                        }
                        return Ok(output.value);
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
        outputs: Vec<(String, ModelOutput<serde_json::Value>)>,
        trace: &mut AttemptTrace<'_>,
    ) -> Result<()> {
        if outputs.is_empty() {
            return Ok(());
        }
        let client = self.event_designer.unwrap();
        for (stage, raw) in outputs {
            trace
                .record_model_stage(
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
        }
        Ok(())
    }

    #[allow(clippy::too_many_lines)]
    async fn design_creative(
        &self,
        planner: &mut crate::background_planner::BackgroundPlanner,
        context: &ContextDraft,
        input: &str,
        trace: &mut AttemptTrace<'_>,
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
            "proposal_rejections":crate::proposal_feedback::feedback_input(&state.creative.proposal_rejections),
            "candidate_count":dc.candidate_count,"protected_actors":state.protected_actors,"topology_adjustments":state.topology.adjustments,"omitted_actors":state.topology.omitted()});
        let make_request = |phase: &str,
                            extra: serde_json::Value,
                            schema: serde_json::Value|
         -> Result<crate::llm::StructuredRequest> {
            let mut value = base.clone();
            value["phase"] = phase.into();
            value["task"] = extra;
            let mut request = crate::llm::StructuredRequest {
                logical_context: None,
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
            };
            attach_logical_context(
                &mut request,
                context,
                trace.attempt_id(),
                trace.request_id(),
            );
            Ok(request)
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
            self.record_creative_trace(setup_trace, trace).await?;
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
        let opening_task = self.creative_call::<Openings>(
            request.clone(),
            dc.timeout_seconds,
            &mut opening_trace,
            |p| {
                if !p.candidates.is_empty() && p.candidates.len() != dc.candidate_count {
                    return Err(Error::InvalidModelOutput(
                        "return configured candidate count or an empty list".into(),
                    ));
                }
                Ok(())
            },
        );
        let (setups, openings) = tokio::join!(setup_task, opening_task);
        self.record_creative_trace(setup_trace, trace).await?;
        self.record_creative_trace(opening_trace, trace).await?;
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
        let mut chosen = if valid.is_empty() {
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
        if phase == "opening"
            && dc.opening_review_enabled
            && let Some(opening) = chosen.take()
        {
            chosen = Some(
                self.review_opening(
                    request,
                    opening,
                    dc,
                    context,
                    trace,
                    &opening_foreground,
                    &required,
                    &counterparts,
                )
                .await?,
            );
        }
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

    #[allow(clippy::too_many_arguments)]
    async fn review_opening(
        &self,
        opening_request: crate::llm::StructuredRequest,
        opening: crate::drama_events::Opening,
        config: &crate::drama_events::DesignerConfig,
        context: &ContextDraft,
        trace: &mut AttemptTrace<'_>,
        foreground: &[String],
        required: &[String],
        counterparts: &[String],
    ) -> Result<crate::drama_events::Opening> {
        use crate::drama_events::{OpeningReview, Openings};
        let mut input: serde_json::Value = serde_json::from_str(&opening_request.input.text())?;
        input["selected_opening"] = serde_json::to_value(&opening)?;
        let mut request = opening_request.clone();
        request.name = "drama_opening_review".into();
        request.instructions = render_player_character(
            &config.opening_review_instructions,
            &context.session.player_character,
        );
        request.schema = serde_json::to_value(schemars::schema_for!(OpeningReview))?;
        request.input = serde_json::to_string(&input)?.into();
        attach_logical_context(
            &mut request,
            context,
            trace.attempt_id(),
            trace.request_id(),
        );
        let diagnosis = tokio::time::timeout(
            std::time::Duration::from_secs(config.timeout_seconds),
            async {
                let raw = self.start_planner_component(&request).await?;
                self.finish_planner_component::<OpeningReview>(
                    request,
                    raw,
                    trace,
                    OpeningReview::validate,
                )
                .await
            },
        )
        .await
        .map_err(|_| Error::RequestTimeout("drama_opening_review timed out".into()))??;
        if !diagnosis.requires_revision {
            return Ok(opening);
        }
        input["diagnosis"] = serde_json::to_value(&diagnosis)?;
        input["phase"] = "revision".into();
        input["candidate_count"] = 1.into();
        let mut revision = opening_request;
        revision.name = "drama_opening_revision".into();
        revision.instructions.push_str("\n\n");
        revision.instructions.push_str(&render_player_character(
            &config.opening_revision_instructions,
            &context.session.player_character,
        ));
        revision.input = serde_json::to_string(&input)?.into();
        attach_logical_context(
            &mut revision,
            context,
            trace.attempt_id(),
            trace.request_id(),
        );
        let mut outputs = Vec::new();
        let revised = self
            .creative_call::<Openings>(revision, config.timeout_seconds, &mut outputs, |p| {
                let Some(candidate) = p.candidates.first().filter(|_| p.candidates.len() == 1)
                else {
                    return Err(Error::InvalidModelOutput(
                        "opening revision must return exactly one candidate".into(),
                    ));
                };
                let same_members = |a: &[String], b: &[String]| {
                    a.iter().collect::<std::collections::BTreeSet<_>>()
                        == b.iter().collect::<std::collections::BTreeSet<_>>()
                };
                if !candidate.validate(foreground, required)
                    || !counterparts.iter().all(|a| candidate.actors.contains(a))
                    || !same_members(&candidate.actors, &opening.actors)
                    || !same_members(&candidate.selection_actors, &opening.selection_actors)
                {
                    return Err(Error::InvalidModelOutput(
                        "opening revision must preserve selected casting and eligibility".into(),
                    ));
                }
                Ok(())
            })
            .await;
        self.record_creative_trace(outputs, trace).await?;
        Ok(revised?.candidates.remove(0))
    }
}

fn attach_logical_context(
    request: &mut crate::llm::StructuredRequest,
    context: &ContextDraft,
    attempt: &str,
    request_id: &str,
) {
    let input: serde_json::Value = serde_json::from_str(&request.input.text()).unwrap_or_default();
    let turns: std::collections::BTreeSet<_> = input["committed_turns"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|t| t["turn"].as_u64())
        .collect();
    let authority = crate::inference::Authority {
        session_id: context.session.id.clone(),
        lane: request.name.clone(),
        context_revision: context.session.context_revision,
        parent_turn_id: context.session.last_turn_id.clone(),
        attempt_id: Some(attempt.into()),
        request_id: request_id.into(),
        committed_turn_ids: context
            .transcript
            .iter()
            .filter(|t| turns.contains(&t.turn.turn_sequence))
            .map(|t| t.turn.id.clone())
            .collect(),
    };
    request.logical_context = Some(
        crate::inference::LogicalContext::json_snapshot(
            request.input.clone(),
            Some(authority),
            &[
                "protocol",
                "phase",
                "characters",
                "player_character",
                "scene",
                "session_canon",
                "drama.catalog",
                "drama.characterization_candidates",
            ],
            &["committed_turns"],
        )
        .expect("planner requests contain valid JSON"),
    );
}
