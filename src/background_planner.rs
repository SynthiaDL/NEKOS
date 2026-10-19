//! Parallel v16 background authorship and committed narrative recognition.
use crate::{
    Error, Result,
    background::BackgroundOutput,
    drama::DramaConfig,
    llm::StructuredRequest,
    runtime_types::ContextDraft,
    world::{WorldState, timestamp},
};
fn invalid(message: &str) -> Error {
    Error::InvalidModelOutput(format!("background planner: {message}"))
}

fn validate_direction_events(
    status: &crate::drama::Status,
    events: &[&crate::drama_events::ActualEvent],
) -> Result<()> {
    use crate::{drama::Status, drama_events::EventStatus};
    // Activity state is independent of outstanding requests. Pausing releases
    // creative emphasis without closing the event or withdrawing its requests.
    let live = |event: &&crate::drama_events::ActualEvent| {
        matches!(event.status, EventStatus::Active | EventStatus::Waiting)
    };
    let valid = match status {
        Status::Active => events.iter().any(live),
        Status::Paused => {
            events
                .iter()
                .any(|event| event.status == EventStatus::Paused)
                && !events.iter().any(live)
        }
        Status::Waiting => events.iter().any(|event| {
            event.status == EventStatus::Waiting
                && !event.unresolved.is_empty()
                && event
                    .player_dependency
                    .as_ref()
                    .is_some_and(|s| !s.trim().is_empty())
        }),
        _ => true,
    };
    if !valid {
        return Err(invalid(
            "direction status must match related activity; paused cannot have live events, and waiting needs a player dependency",
        ));
    }
    Ok(())
}

#[derive(Clone)]
pub struct BackgroundPlanner {
    pub state: WorldState,
    config: DramaConfig,
    characters: Vec<String>,
    context: ContextDraft,
    input: String,
    seed_material: String,
    characterization_seed: Option<String>,
    drama_start_time: String,
    output: Option<BackgroundOutput>,
}
impl BackgroundPlanner {
    pub fn new(
        mut state: WorldState,
        characters: Vec<String>,
        config: DramaConfig,
        context: ContextDraft,
        input: String,
        seed_material: String,
    ) -> Result<Self> {
        config.validate(&characters)?;
        if state.version != 16
            || state
                .through_time
                .as_ref()
                .map(|t| timestamp(t))
                .transpose()?
                .is_some_and(|t| timestamp(&context.current_time).is_ok_and(|now| t > now))
        {
            return Err(Error::IncompatibleWorldState);
        }
        timestamp(&context.current_time)?;
        if config.enabled && state.drama.is_none() {
            return Err(Error::IncompatibleWorldState);
        }
        if let Some(drama) = &mut state.drama {
            drama.expire_single_beat(context.transcript.len() + 1);
            drama.activity_coupling = None;
        }
        let drama_start_time = state
            .through_time
            .clone()
            .unwrap_or_else(|| context.current_time.clone());
        Ok(Self {
            state,
            config,
            characters,
            context,
            input,
            seed_material,
            characterization_seed: None,
            drama_start_time,
            output: None,
        })
    }
    /// Only allocations made at this boundary may receive a new interpretation.
    pub fn drawn_characterization_selections(&self) -> Vec<&crate::drama::Selection> {
        let turn = self.context.transcript.len() + 1;
        self.state
            .drama
            .iter()
            .flat_map(|state| {
                state
                    .directions
                    .iter()
                    .chain(state.pending_allocation.iter().map(|p| &p.direction))
            })
            .filter(|d| d.episode.created_turn == turn)
            .flat_map(|d| &d.episode.selections)
            .collect()
    }

    pub fn apply_draw_characterizations(&mut self, verdicts: &[String]) -> Result<()> {
        let selections = self.drawn_characterization_selections();
        let offered: Vec<_> = self
            .config
            .characterizations
            .candidates
            .iter()
            .filter(|c| {
                self.config.characterizations.enabled
                    && c.weight > 0
                    && selections.iter().any(|s| {
                        s.actor == c.actor
                            && s.facet.id == c.facet_id
                            && s.realization.counterpart.as_deref() == Some(c.counterpart.as_str())
                    })
            })
            .collect();
        self.config
            .characterizations
            .validate_verdicts(&offered, verdicts)?;
        let turn = self.context.transcript.len() + 1;
        let seed = self
            .characterization_seed
            .as_deref()
            .ok_or_else(|| invalid("characterization assignment requires an accepted draw"))?;
        let state = self
            .state
            .drama
            .as_mut()
            .ok_or_else(|| invalid("missing drama state"))?;
        let mut traces = Vec::new();
        for direction in state
            .directions
            .iter_mut()
            .chain(
                state
                    .pending_allocation
                    .iter_mut()
                    .map(|p| &mut p.direction),
            )
            .filter(|d| d.episode.created_turn == turn)
        {
            let assigned = self.config.characterizations.assign(
                &mut direction.episode.selections,
                verdicts,
                seed,
            );
            traces.extend(assigned.as_array().unwrap().iter().cloned());
        }
        let realizations: Vec<_> = state
            .directions
            .iter()
            .chain(state.pending_allocation.iter().map(|p| &p.direction))
            .filter(|d| d.episode.created_turn == turn)
            .flat_map(|d| &d.episode.selections)
            .cloned()
            .collect();
        if let Some(trace) = &mut state.last_trace {
            trace["characterizations"] = serde_json::json!(traces);
            if trace.get("realizations").is_some() {
                trace["realizations"] = serde_json::json!(realizations);
            }
        }
        Ok(())
    }

    fn metric_window(&self, limit: usize) -> Vec<serde_json::Value> {
        self.context.transcript.iter().skip(self.context.transcript.len().saturating_sub(limit))
            .map(|t| serde_json::json!({"turn":t.turn.turn_sequence,"user_input":t.turn.user_input,"narrative":t.narrative})).collect()
    }
    pub fn coupling_request(&self) -> Result<Option<StructuredRequest>> {
        let gate = &self.config.intervention.activity_coupling;
        if !self.config.enabled || !gate.enabled {
            return Ok(None);
        }
        Ok(Some(StructuredRequest { logical_context: None,
            name: "activity_coupling".into(),
            instructions: gate.instructions.clone(),
            developer_instructions: String::new(),
            options: crate::llm::CallOptions { thinking_enabled: Some(true), ..Default::default() },
            schema: serde_json::to_value(schemars::schema_for!(crate::drama::ActivityCoupling))?,
            input: serde_json::to_string(&serde_json::json!({
                "scene":self.context.scene_context,"player_character":self.context.session.player_character,
                "current_input":self.input,"committed_turns":self.metric_window(self.config.intervention.window)
            }))?.into(),
        }))
    }

    fn characterization_candidates(&self) -> Vec<&crate::characterization::Candidate> {
        if !self.config.enabled {
            return vec![];
        }
        self.config.characterizations.offered(
            &self.state.background.foreground,
            &self.context.session.player_character,
        )
    }

    pub fn request(&self, instructions: &str) -> Result<StructuredRequest> {
        let mut schema = serde_json::to_value(schemars::schema_for!(BackgroundOutput))?;
        schema["properties"]["drama"] = if self.config.enabled {
            serde_json::json!({"$ref":"#/$defs/InterventionAssessment"})
        } else {
            serde_json::json!({"type":"null"})
        };
        let v = &self.config.intervention;
        schema["$defs"]["InterventionAssessment"]["properties"]["metrics"] =
            if self.metric_window(v.window).len() >= v.minimum_samples {
                serde_json::json!({"$ref":"#/$defs/Metrics"})
            } else {
                serde_json::json!({"type":"null"})
            };
        let definition = &mut schema["$defs"]["InterventionAssessment"];
        if self.config.enabled && self.config.characterizations.enabled {
            definition["required"]
                .as_array_mut()
                .unwrap()
                .push("characterizations".into());
        } else {
            definition["properties"]
                .as_object_mut()
                .unwrap()
                .remove("characterizations");
        }
        Ok(StructuredRequest {
            logical_context: None,
            options: crate::llm::CallOptions::default(),
            developer_instructions: String::new(),
            name: "background_update".into(),
            instructions: instructions.into(),
            input: self.input()?.into(),
            schema,
        })
    }
    pub fn parallel_requests(
        &self,
        instructions: &str,
    ) -> Result<(StructuredRequest, StructuredRequest)> {
        let full = self.request(instructions)?;
        let input: serde_json::Value = serde_json::from_str(&full.input.text())?;
        let background_end = instructions.find("## 终稿侧面").ok_or_else(|| {
            invalid("planner prompt needs separate background and recognition sections")
        })?;
        let mut input = input;
        // Latest facts and the explicit unprocessed batches suffice; avoid sending
        // the entire session again on both parallel lanes.
        let recent = input["committed_turns"].as_array().unwrap();
        input["committed_turns"] = serde_json::to_value(
            recent
                .iter()
                .skip(recent.len().saturating_sub(self.config.intervention.window))
                .cloned()
                .collect::<Vec<_>>(),
        )?;
        if let Some(state) = input["drama"]["state"].as_object_mut() {
            state.remove("topology");
        }
        let mut background_input = input.clone();
        // Background authorship needs current constraints, not recognition windows/catalog.
        let state = &input["drama"]["state"];
        let active_events: Vec<_> = state["creative"]["events"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|e| e["status"] == "active" || e["status"] == "waiting")
            .cloned()
            .collect();
        background_input["drama"] = serde_json::json!({"state":{
            "protected_actors":state["protected_actors"], "directions":state["directions"],
            "actual_events":active_events,
            "paused_events":state["creative"]["events"].as_array().into_iter().flatten().filter(|e| e["status"] == "paused").collect::<Vec<_>>()
        }});
        let background = StructuredRequest {
            logical_context: None,
            name: "background_update".into(),
            instructions: format!(
                "只返回后台现场对象 target_time/foreground/updates/visible。\n{}",
                &instructions[instructions.find("## 后台行动").unwrap_or(0)..background_end]
            ),
            input: serde_json::to_string(&background_input)?.into(),
            schema: serde_json::to_value(schemars::schema_for!(
                crate::background::BackgroundUpdate
            ))?,
            ..full.clone()
        };
        let mut drama_schema = full.schema.clone();
        drama_schema["properties"]
            .as_object_mut()
            .unwrap()
            .remove("background");
        drama_schema["required"] = serde_json::json!(["drama", "appearances"]);
        drama_schema["title"] = "DramaOutput".into();
        if let Some(defs) = drama_schema["$defs"].as_object_mut() {
            for name in ["BackgroundUpdate", "BackgroundAction", "Perceptible"] {
                defs.remove(name);
            }
        }
        let mut recognition_input = input;
        // Send each committed turn once; each recognition task keeps its own
        // explicit scope, including unprocessed turns older than the metric window.
        let mut referenced_turns = std::collections::BTreeSet::new();
        for field in ["metric_window", "topology_turns", "appearance_turns"] {
            let entries = recognition_input["drama"][field].as_array_mut().unwrap();
            for entry in entries {
                let turn = entry["turn"].as_u64().unwrap();
                referenced_turns.insert(turn);
                *entry = serde_json::json!({"turn": turn});
            }
        }
        recognition_input["committed_turns"] = serde_json::to_value(
            self.context
                .transcript
                .iter()
                .filter(|t| referenced_turns.contains(&t.turn.turn_sequence))
                .map(|t| {
                    serde_json::json!({"turn": t.turn.turn_sequence,
                    "user_input": t.turn.user_input, "narrative": t.narrative})
                })
                .collect::<Vec<_>>(),
        )?;
        recognition_input["phase"] = "recognition".into();
        let recognition = StructuredRequest {
            logical_context: None,
            name: "drama_assessment".into(),
            instructions: format!(
                "只返回 {{drama,appearances}}。仅识别已提交事实；available 按已提交现场判断，后台更新后的可用人物由程序收紧。不可预测另一并行调用的结果。committed_turns 按轮次提供唯一的正文与用户输入；drama.metric_window、topology_turns、appearance_turns 仅用 {{turn}} 引用它，分别限定各项识别范围，不因共享正文扩大处理范围。\n{}",
                &instructions[background_end..]
            ),
            input: serde_json::to_string(&recognition_input)?.into(),
            schema: drama_schema,
            ..full
        };
        Ok((background, recognition))
    }

    /// Recognition templates over one committed boundary. Characterization is
    /// narrowed and executed only after casting by the planning pipeline.
    pub fn recognition_requests(&self, instructions: &str) -> Result<Vec<StructuredRequest>> {
        let (_, full) = self.parallel_requests(instructions)?;
        let section = |start: &str, end: Option<&str>| -> Result<&str> {
            let begin = instructions
                .find(start)
                .ok_or_else(|| invalid("missing recognition prompt section"))?;
            let rest = &instructions[begin..];
            Ok(&rest[..end.and_then(|s| rest.find(s)).unwrap_or(rest.len())])
        };
        let specifications = [
            (
                "drama_persona",
                vec!["appearances", "eligibility"],
                vec!["metric_window", "appearance_turns", "catalog"],
                format!(
                    "{}\n{}",
                    section("## 终稿侧面", Some("## Drama 输出"))?,
                    section("### 当前侧面与合法候选", Some("### 单人取向兼容判定"))?
                ),
            ),
            (
                "drama_interaction",
                vec!["topology_turns", "required_actors", "pending_requests"],
                vec!["topology_turns", "previous_scenes", "state"],
                section("### 逐轮互动结构", Some("### 逐人物侧面重复"))?.into(),
            ),
            (
                "drama_events",
                vec!["reviews", "facts", "block_new_reason"],
                vec!["state"],
                section("### 方向反馈", None)?.into(),
            ),
            (
                "drama_metrics",
                vec!["metrics"],
                vec!["metric_window", "metrics_ready"],
                section("### 逐人物侧面重复", Some("### 当前侧面与合法候选"))?.into(),
            ),
            (
                "drama_characterizations",
                vec!["characterizations"],
                vec![
                    "metric_window",
                    "characterization_candidates",
                    "characterization_context",
                ],
                section("### 单人取向兼容判定", Some("### 方向反馈"))?.into(),
            ),
        ];
        let mut requests = Vec::new();
        // The world observation boundary is independent of topology/appearance
        // recognition. Never use the metric window as the event backlog.
        let event_start = match &self.state.observed_through_turn_id {
            Some(id) => {
                self.context
                    .transcript
                    .iter()
                    .position(|t| &t.turn.id == id)
                    .ok_or_else(|| invalid("event observation boundary outside committed branch"))?
                    + 1
            }
            None => 0,
        };
        for (name, fields, input_fields, rules) in specifications {
            let full_input: serde_json::Value = serde_json::from_str(&full.input.text())?;
            if (name == "drama_metrics" && full_input["drama"]["metrics_ready"] != true)
                || (name == "drama_characterizations" && !self.config.characterizations.enabled)
            {
                continue;
            }
            let input =
                self.recognition_input(&full.input.text(), name, &input_fields, event_start)?;
            let schema = recognition_schema(&full.schema, &fields);
            requests.push(StructuredRequest { logical_context: None,
                name: name.into(), schema,
                instructions: format!("只返回本任务 schema 的顶层字段，不包裹 drama，不输出其他任务的字段。各任务仅读取同一已提交边界，不预测其他调用结果。committed_turns 仅含本任务所需正文，drama 内各窗口的 {{turn}} 引用它并限定处理范围。foreground 是已提交现场。事件任务只识别 event_turns 中的新增已提交事实；较早事实沿用事件、方向与伏笔账本，不因省略旧正文重建、撤销或遗忘。current_input 尚未提交，不作已发生事实的证据。\n{rules}"),
                input: serde_json::to_string(&input)?.into(), ..full.clone()
            });
        }
        Ok(requests)
    }

    fn recognition_input(
        &self,
        full_input: &str,
        name: &str,
        input_fields: &[&str],
        event_start: usize,
    ) -> Result<serde_json::Value> {
        let mut input: serde_json::Value = serde_json::from_str(full_input)?;
        input["phase"] = name.into();
        input["drama"]
            .as_object_mut()
            .unwrap()
            .retain(|key, _| input_fields.contains(&key.as_str()) || key == "enabled");
        let mut turns = std::collections::BTreeSet::new();
        if matches!(
            name,
            "drama_persona" | "drama_metrics" | "drama_characterizations"
        ) {
            let fields: &[&str] = if name == "drama_persona" {
                &["metric_window", "appearance_turns"]
            } else {
                &["metric_window"]
            };
            for field in fields {
                turns.extend(
                    input["drama"][field]
                        .as_array()
                        .unwrap()
                        .iter()
                        .filter_map(|t| t["turn"].as_u64()),
                );
            }
        }
        if name == "drama_interaction" {
            input["drama"]["state"] = serde_json::json!({"creative": {
                "events": input["drama"]["state"]["creative"]["events"]
            }});
            turns.extend(
                input["drama"]["topology_turns"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .filter_map(|t| t["turn"].as_u64())
                    .collect::<Vec<_>>(),
            );
            // Current required responders still need the latest scene when
            // topology has already caught up.
            if let Some(last) = self.context.transcript.last() {
                turns.insert(last.turn.turn_sequence);
            }
        }
        if name == "drama_events" {
            turns.extend(
                self.context.transcript[event_start..]
                    .iter()
                    .map(|t| t.turn.turn_sequence),
            );
            input["drama"]["event_turns"] = serde_json::json!(
                turns
                    .iter()
                    .map(|turn| serde_json::json!({"turn":turn}))
                    .collect::<Vec<_>>()
            );
            input["drama"]["state"]
                .as_object_mut()
                .unwrap()
                .retain(|key, _| ["directions", "creative"].contains(&key.as_str()));
            input["drama"]["state"]["creative"]
                .as_object_mut()
                .unwrap()
                .retain(|key, _| ["events", "hooks"].contains(&key.as_str()));
        }
        input["committed_turns"] = serde_json::json!(self.context.transcript.iter()
                .filter(|t| turns.contains(&t.turn.turn_sequence))
                .map(|t|serde_json::json!({"turn":t.turn.turn_sequence,"user_input":t.turn.user_input,"narrative":t.narrative}))
                .collect::<Vec<_>>());
        // Recognition tasks use committed foreground, not offscreen action
        // details or the parallel background author's future endpoint.
        input["foreground"] = serde_json::json!(self.state.background.foreground);
        input.as_object_mut().unwrap().retain(|key, _| {
            [
                "protocol",
                "phase",
                "committed_time",
                "scene",
                "session_canon",
                "player_character",
                "characters",
                "current_input",
                "committed_turns",
                "drama",
                "foreground",
            ]
            .contains(&key.as_str())
        });
        if (self.config.characterizations.enabled || !self.context.transcript.is_empty())
            && matches!(
                name,
                "drama_persona" | "drama_metrics" | "drama_characterizations"
            )
        {
            input.as_object_mut().unwrap().remove("current_input");
        }
        Ok(input)
    }

    /// Reuse all production semantic checks on a disposable preview. Other tasks
    /// contribute neutral placeholders, never invented facts or committed effects.
    pub fn validate_recognition_component(
        &self,
        name: &str,
        value: &serde_json::Value,
        background: &crate::background::BackgroundUpdate,
    ) -> Result<()> {
        if name == "activity_coupling" {
            return serde_json::from_value::<crate::drama::ActivityCoupling>(value.clone())?
                .validate();
        }
        if name == "drama_characterizations" && self.config.characterizations.enabled {
            let verdicts: Vec<String> = serde_json::from_value(
                value
                    .get("characterizations")
                    .cloned()
                    .ok_or_else(|| invalid("missing characterization verdicts"))?,
            )?;
            self.config
                .characterizations
                .validate_verdicts(&self.characterization_candidates(), &verdicts)?;
        }
        let mut preview = self.clone();
        if name != "drama_events" {
            let state = preview
                .state
                .drama
                .as_mut()
                .ok_or_else(|| invalid("missing drama state"))?;
            state.directions.clear();
        }
        let input: serde_json::Value = serde_json::from_str(&self.input()?)?;
        let metrics = if input["drama"]["metrics_ready"] == true {
            serde_json::json!({"actors":self.characters.iter().filter(|a| *a != &self.context.session.player_character)
                .map(|actor|serde_json::json!({"actor":actor,"persona_facets":"mostly_changing","evidence":[]})).collect::<Vec<_>>()})
        } else {
            serde_json::Value::Null
        };
        let mut assessment = serde_json::json!({"metrics":metrics,"reviews":[],
            "characterizations": [],
            "eligibility":self.characters.iter().filter(|a| *a != &self.context.session.player_character)
                .map(|actor|serde_json::json!({"actor":actor,"available":false,"exclusions":[],"active_facets":[]})).collect::<Vec<_>>(),
            "block_new_reason":null,"facts":{"events":[],"event_updates":[],"hooks":[]},
            "topology_turns":input["drama"]["topology_turns"].as_array().unwrap().iter().map(|t|serde_json::json!({"turn":t["turn"],"structures":[],"scenes":[]})).collect::<Vec<_>>(),
            "required_actors":[]});
        let appearances = value.get("appearances").cloned().unwrap_or_else(|| {
            serde_json::json!(
                input["drama"]["appearance_turns"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|t| serde_json::json!({"turn":t["turn"],"facets":[]}))
                    .collect::<Vec<_>>()
            )
        });
        for (key, field) in value
            .as_object()
            .ok_or_else(|| invalid("recognition component must be an object"))?
        {
            if key != "appearances" {
                assessment[key] = field.clone();
            }
        }
        preview.accept(&crate::background::BackgroundOutput {
            background: background.clone(),
            drama: Some(serde_json::from_value(assessment)?),
            appearances: serde_json::from_value(appearances)?,
        })
    }

    fn input(&self) -> Result<String> {
        let c = &self.config;
        let v = &c.intervention;
        let window = self.metric_window(v.window);
        let through = self
            .state
            .drama
            .as_ref()
            .map_or(0, |s| s.appearances_through);
        // Assessment needs facet semantics, not local sampling weights or history.
        let catalog: Vec<_> = c.facets.iter().map(|f| serde_json::json!({
            "id":f.id,"characters":f.characters,"description":f.description,"boundary":f.boundary,
            "impact":f.impact,"planner_interruptible":f.planner_interruptible
        })).collect();
        let state_view = self.state.drama.as_ref().map(|s| {
            serde_json::json!({
                "directions":s.directions.iter().map(crate::drama::Direction::brief).collect::<Vec<_>>(),
                "protected_actors":s.protected_actors,"topology":s.topology,
                "creative": {
                    "events":s.creative.events.iter().filter(|event| event.status.is_open()).collect::<Vec<_>>(),
                    "hooks":s.creative.hooks.iter().filter(|hook| !matches!(hook.status,
                        crate::drama_events::HookStatus::Recovered | crate::drama_events::HookStatus::Invalidated))
                        .map(|hook| crate::proposal_feedback::hook_projection(hook, s.creative.hook_plan_blocked(&hook.id))).collect::<Vec<_>>(),
                    "proposal_rejections":crate::proposal_feedback::feedback_input(&s.creative.proposal_rejections),
                    "selected_payoff":s.creative.selected_payoff,
                    "payoff_opening":s.creative.payoff_opening
                }
            })
        });
        let mut input = serde_json::json!({
            "protocol":"background-v16","phase":"update","committed_time":self.context.current_time,
            "previously_settled_at":self.state.through_time,"scene":self.context.scene_context,
            "session_canon":self.context.character_canon,"player_character":self.context.session.player_character,
            "characters":self.characters,"background":self.state.background,
            "current_input":self.input,
            "committed_turns":self.context.transcript.iter().map(|t|serde_json::json!({"turn":t.turn.turn_sequence,"user_input":t.turn.user_input,"narrative":t.narrative})).collect::<Vec<_>>(),
            "drama":{"enabled":c.enabled,"catalog":if c.enabled {catalog} else {vec![]},"state":if c.enabled {state_view} else {None},
                "metric_window":window,"metrics_ready":window.len()>=v.minimum_samples,
                "topology_turns":self.context.transcript.iter().filter(|t|t.turn.turn_sequence > self.state.drama.as_ref().map_or(0, |s|s.topology.through) as u64).map(|t|serde_json::json!({"turn":t.turn.turn_sequence,"narrative":t.narrative})).collect::<Vec<_>>(),
                "previous_scenes":self.state.drama.as_ref().and_then(|s| s.topology.turns.last()).map(|t| serde_json::json!({
                    "turn":t.turn,"scenes":t.scenes.iter().enumerate().map(|(index, scene)| serde_json::json!({
                        "index":index,"matter":scene.matter,"participants":scene.participants})).collect::<Vec<_>>()})),
                "appearance_turns":self.context.transcript.iter().filter(|t|t.turn.turn_sequence>through as u64).map(|t|serde_json::json!({"turn":t.turn.turn_sequence,"narrative":t.narrative})).collect::<Vec<_>>()},
            "contract":"Independent components run concurrently: background authors offscreen changes/jump endpoint, never a foreground ledger. Drama recognizes committed narrative and local creative lifecycle. No checkpoints, intermediate jump simulation or activity draws. Committed facts constrain invention but are not its only source."
        });
        if c.enabled && c.characterizations.enabled {
            input["drama"]["characterization_context"] = serde_json::json!({
                "directions": input["drama"]["state"]["directions"],
                "events": input["drama"]["state"]["creative"]["events"]
            });
            input["drama"]["characterization_candidates"] = serde_json::json!(
                self.characterization_candidates()
                    .iter()
                    .map(|c| serde_json::json!({
                        "id":c.id,"actor":c.actor,"facet_id":c.facet_id,"counterpart":c.counterpart,
                        "characterization":c.characterization,"prerequisite":c.prerequisite
                    }))
                    .collect::<Vec<_>>()
            );
        }
        Ok(serde_json::to_string(&input)?)
    }

    pub fn accept(&mut self, value: &BackgroundOutput) -> Result<()> {
        if self.output.is_some() {
            return Err(invalid("endpoint already accepted"));
        }
        let mut next = self.clone();
        next.apply(value)?;
        *self = next;
        Ok(())
    }
    #[allow(clippy::too_many_lines)]
    fn apply(&mut self, value: &BackgroundOutput) -> Result<()> {
        let c = &self.config;
        let v = &c.intervention;
        let next = self.state.background.apply(
            &value.background,
            &self.characters,
            &self.context.session.player_character,
            &self.context.current_time,
        )?;
        if c.enabled {
            let a = value
                .drama
                .as_ref()
                .ok_or_else(|| invalid("missing independent drama assessment"))?;
            c.characterizations
                .validate_verdicts(&self.characterization_candidates(), &a.characterizations)?;
            // Recognition ran concurrently against committed facts. Final endpoint
            // membership is enforced locally, never inferred from the other call.
            let mut assessment = a.clone();
            for e in &mut assessment.eligibility {
                e.present = value.background.foreground.contains(&e.actor);
                e.available &= e.present;
            }
            let a = &mut assessment;
            if a.reviews.iter().flat_map(|r| &r.evidence).any(|e| {
                e.turn.is_some_and(|n| {
                    !self
                        .context
                        .transcript
                        .iter()
                        .any(|t| t.turn.turn_sequence == n as u64)
                })
            }) {
                return Err(invalid("drama evidence outside committed branch"));
            }
            let window = self.metric_window(v.window);
            let turns: Vec<_> = window
                .iter()
                .map(|t| t["turn"].as_u64().unwrap() as usize)
                .collect();
            let committed: Vec<_> = self
                .context
                .transcript
                .iter()
                .map(|t| (t.turn.turn_sequence as usize, t.narrative.clone()))
                .collect();
            let validate_citation = |citation: &crate::drama_events::Citation| {
                if !committed.iter().any(|(turn, _)| *turn == citation.turn) {
                    return Err(invalid("active facet evidence needs a committed turn"));
                }
                Ok(())
            };
            if let Some(metrics) = &a.metrics {
                for citation in metrics.actors.iter().flat_map(|m| &m.evidence) {
                    if !turns.contains(&citation.turn) {
                        return Err(invalid(
                            "metric evidence must reference a committed turn in metric_window",
                        ));
                    }
                }
            }
            for citation in a
                .eligibility
                .iter()
                .flat_map(|e| &e.active_facets)
                .flat_map(|f| &f.evidence)
            {
                validate_citation(citation)?;
            }
            let mut seed_input: serde_json::Value = serde_json::from_str(&self.input()?)?;
            seed_input["drama"]
                .as_object_mut()
                .unwrap()
                .remove("characterization_candidates");
            seed_input["drama"]
                .as_object_mut()
                .unwrap()
                .remove("characterization_context");
            let mut seed_config = c.clone();
            seed_config.characterizations = Default::default();
            let seed = format!(
                "{}\n{}\n{}",
                v.sampling_seed.as_deref().unwrap_or(&self.seed_material),
                serde_json::to_string(&seed_input)?,
                serde_json::to_string(&seed_config)?
            );
            self.characterization_seed = Some(seed.clone());
            let state = self
                .state
                .drama
                .as_mut()
                .ok_or_else(|| invalid("missing drama state; use :new"))?;
            let mut topology_characters = self.characters.clone();
            topology_characters.push(self.context.session.player_character.clone());
            state
                .topology
                .refresh(&a.topology_turns, &committed, &topology_characters)?;
            // A turn begins when the previous one ended; the first turn's start is unknown.
            let transcript = &self.context.transcript;
            state.topology.stamp(&|turn| {
                transcript
                    .iter()
                    .find(|t| t.turn.turn_sequence as usize + 1 == turn)
                    .map(|t| t.turn.end_time.clone())
            });
            let latest = committed.last().map_or(0, |(turn, _)| *turn);
            for request in &a.pending_requests {
                request.validate(&self.characters, latest)?;
            }
            state.refresh_appearances(
                c,
                &value.appearances,
                &committed,
                &self.context.session.player_character,
            )?;
            let mut all_characters = self.characters.clone();
            all_characters.push(self.context.session.player_character.clone());
            state.creative.reconcile(
                &a.facts,
                &committed,
                &all_characters,
                &value.background.target_time,
                self.context.transcript.len() + 1,
            )?;
            for event in state.creative.events.iter().filter(|e| {
                a.facts.events.iter().any(|n| n.id == e.id)
                    || a.facts.event_updates.iter().any(|n| n.id == e.id)
            }) {
                if let Some(id) = &event.source_direction {
                    let source = state
                        .directions()
                        .map(|d| &d.episode)
                        .chain(state.ended.iter().map(|d| &d.direction.episode))
                        .find(|e| &e.id == id)
                        .ok_or_else(|| invalid("event cites an unknown creative direction"))?;
                    if event.evidence.iter().any(|e| e.turn < source.created_turn) {
                        return Err(invalid("event predates its claimed creative direction"));
                    }
                }
            }
            let minutes = (timestamp(&value.background.target_time)?
                - timestamp(&self.drama_start_time)?)
            .as_seconds_f64()
                / 60.0;
            // The event ledger already describes what is happening; do not ask
            // the model to repeat it in each direction review.
            for review in &mut a.reviews {
                let related: Vec<_> = state
                    .creative
                    .events
                    .iter()
                    .filter(|event| {
                        event.source_direction.as_deref() == Some(review.episode_id.as_str())
                    })
                    .collect();
                let outstanding: Vec<_> = related
                    .iter()
                    .flat_map(|event| &event.unresolved)
                    .cloned()
                    .collect();
                validate_direction_events(&review.status, &related)?;
                review.established_interaction = if matches!(
                    review.status,
                    crate::drama::Status::Active
                        | crate::drama::Status::Paused
                        | crate::drama::Status::Waiting
                ) {
                    outstanding.join("；")
                } else {
                    related
                        .iter()
                        .map(|event| event.matter.as_str())
                        .collect::<Vec<_>>()
                        .join("；")
                };
            }
            state.advance(
                c,
                a,
                &self.characters,
                &self.context.session.player_character,
                &seed,
                self.context.transcript.len() + 1,
                &value.background.target_time,
                minutes,
                &turns,
            )?;
        } else {
            if value.drama.is_some() || !value.appearances.is_empty() {
                return Err(invalid("disabled drama must not return assessments"));
            }
            self.state.drama = None;
        }
        self.state.background = next;
        self.state.through_time = Some(value.background.target_time.clone());
        self.state
            .observed_through_turn_id
            .clone_from(&self.context.session.last_turn_id);
        self.output = Some(value.clone());
        Ok(())
    }
    pub fn writer_input(&self) -> Result<String> {
        let v = self
            .output
            .as_ref()
            .ok_or_else(|| invalid("planner has not finished"))?;
        Ok(format!(
            "\n\n## 后台已发生的可感知变化与独立 Drama 方向\n{}",
            serde_json::to_string(&serde_json::json!({
                "current_time":v.background.target_time,"foreground":v.background.foreground,"visible_changes":v.background.visible,
                "drama_directions":self.state.drama.as_ref().map(|s| s.writer_brief(self.context.transcript.len()+1)),
                "boundary":"未选人物仍可参与。后台变化已发生，仅可感知部分能进入正文；不重新表演离屏经过。先承接玩家，不代替玩家决定。没有背景更新不表示人物冻结。创作方向结束不取消事实与承诺。"
            }))?
        ))
    }
    pub fn visible_changes(&self) -> serde_json::Value {
        self.output.as_ref().map_or(serde_json::Value::Null, |o| {
            serde_json::json!(o.background.visible)
        })
    }
    pub fn authoritative_input(&self) -> Result<String> {
        Ok(format!(
            "\n\n## 世界状态（background 是已结算事实；drama 中方向、opening、proposed 伏笔及未来回收方向不是事实或玩家承诺；仅 actual events/终稿证据已成立。离屏事实不得因此让玩家或角色全知）\n{}",
            serde_json::to_string(&self.state)?
        ))
    }
}

fn recognition_schema(full_schema: &serde_json::Value, fields: &[&str]) -> serde_json::Value {
    let mut properties = serde_json::Map::new();
    for field in fields {
        let schema = if *field == "appearances" {
            &full_schema["properties"][*field]
        } else {
            &full_schema["$defs"]["InterventionAssessment"]["properties"][*field]
        };
        properties.insert((*field).into(), schema.clone());
    }
    let mut schema = serde_json::json!({"type":"object", "additionalProperties":false,
                "properties":properties,"required":fields,"$defs":full_schema["$defs"]});
    // Exclude unrelated definitions from provider input as well as properties.
    let mut pending = vec![schema["properties"].clone()];
    let mut used = std::collections::BTreeSet::new();
    while let Some(value) = pending.pop() {
        match value {
            serde_json::Value::Object(object) => {
                if let Some(reference) = object
                    .get("$ref")
                    .and_then(|r| r.as_str())
                    .and_then(|r| r.strip_prefix("#/$defs/"))
                    && used.insert(reference.to_owned())
                {
                    pending.push(schema["$defs"][reference].clone());
                }
                pending.extend(object.into_values());
            }
            serde_json::Value::Array(array) => pending.extend(array),
            _ => {}
        }
    }
    schema["$defs"]
        .as_object_mut()
        .unwrap()
        .retain(|key, _| used.contains(key));
    schema
}

#[cfg(test)]
mod direction_event_tests {
    use super::*;
    use crate::{
        drama::Status,
        drama_events::{ActualEvent, EventStatus},
    };

    #[test]
    fn direction_status_tracks_activity_and_waiting_needs_player_choice() {
        assert!(validate_direction_events(&Status::Completed, &[]).is_ok());
        assert!(validate_direction_events(&Status::Active, &[]).is_err());
        assert!(validate_direction_events(&Status::Waiting, &[]).is_err());
        let mut event = ActualEvent {
            id: "event".into(),
            source_direction: Some("direction".into()),
            actors: vec!["香草".into()],
            cause: "询问床位".into(),
            matter: "比较住宿安排".into(),
            changes: vec![],
            unresolved: vec!["等待回答".into()],
            player_dependency: None,
            status: EventStatus::Active,
            evidence: vec![],
        };
        assert!(validate_direction_events(&Status::Active, &[&event]).is_ok());
        assert!(validate_direction_events(&Status::Waiting, &[&event]).is_err());
        event.status = EventStatus::Waiting;
        assert!(validate_direction_events(&Status::Waiting, &[&event]).is_err());
        event.player_dependency = Some("嘉祥选择床型".into());
        assert!(validate_direction_events(&Status::Waiting, &[&event]).is_ok());
        // Ending creative emphasis does not cancel the outstanding event.
        assert!(validate_direction_events(&Status::Completed, &[&event]).is_ok());
        event.unresolved.clear();
        assert!(validate_direction_events(&Status::Waiting, &[&event]).is_err());
        event.status = EventStatus::Active;
        assert!(validate_direction_events(&Status::Active, &[&event]).is_ok());
        event.status = EventStatus::Paused;
        assert!(validate_direction_events(&Status::Paused, &[&event]).is_ok());
        assert!(validate_direction_events(&Status::Active, &[&event]).is_err());
        event.status = EventStatus::Completed;
        assert!(validate_direction_events(&Status::Waiting, &[&event]).is_err());
    }
}
