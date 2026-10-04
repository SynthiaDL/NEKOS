//! One v11 endpoint update; background, creative directions and actual events are independent.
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
#[derive(Clone)]
pub struct BackgroundPlanner {
    pub state: WorldState,
    config: DramaConfig,
    characters: Vec<String>,
    context: ContextDraft,
    input: String,
    seed_material: String,
    drama_start_time: String,
    output: Option<BackgroundOutput>,
}
impl BackgroundPlanner {
    pub fn new(
        state: WorldState,
        characters: Vec<String>,
        config: DramaConfig,
        context: ContextDraft,
        input: String,
        seed_material: String,
    ) -> Result<Self> {
        config.validate(&characters)?;
        if state.version != 11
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
            drama_start_time,
            output: None,
        })
    }
    fn metric_window(&self, limit: usize) -> Vec<serde_json::Value> {
        self.context.transcript.iter().skip(self.context.transcript.len().saturating_sub(limit))
            .map(|t| serde_json::json!({"turn":t.turn.turn_sequence,"user_input":t.turn.user_input,"narrative":t.narrative})).collect()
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
        Ok(StructuredRequest {
            options: crate::llm::CallOptions::default(),
            developer_instructions: String::new(),
            name: "background_update".into(),
            instructions: instructions.into(),
            input: self.input()?.into(),
            schema,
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
            "id":f.id,"characters":f.characters,"description":f.description,"boundary":f.boundary
        })).collect();
        let state_view = self.state.drama.as_ref().map(|s| {
            serde_json::json!({
                "main":s.main.as_ref().map(crate::drama::Direction::brief),
                "parallel":s.parallel.as_ref().map(crate::drama::Direction::brief),
                "creative": {
                    "events":s.creative.events,
                    "hooks":s.creative.hooks,
                    "selected_payoff":s.creative.selected_payoff,
                    "payoff_opening":s.creative.payoff_opening
                }
            })
        });
        Ok(serde_json::to_string(&serde_json::json!({
            "protocol":"background-v11","phase":"update","committed_time":self.context.current_time,
            "previously_settled_at":self.state.through_time,"scene":self.context.scene_context,
            "session_canon":self.context.character_canon,"player_character":self.context.session.player_character,
            "characters":self.characters,"background":self.state.background,
            "current_input":self.input,
            "committed_turns":self.context.transcript.iter().map(|t|serde_json::json!({"turn":t.turn.turn_sequence,"user_input":t.turn.user_input,"narrative":t.narrative})).collect::<Vec<_>>(),
            "drama":{"enabled":c.enabled,"catalog":if c.enabled {catalog} else {vec![]},"state":if c.enabled {state_view} else {None},
                "metric_window":window,"metrics_ready":window.len()>=v.minimum_samples,
                "appearance_turns":self.context.transcript.iter().filter(|t|t.turn.turn_sequence>through as u64).map(|t|serde_json::json!({"turn":t.turn.turn_sequence,"narrative":t.narrative})).collect::<Vec<_>>()},
            "contract":"Independent components share transport: background authors offscreen changes/jump endpoint, never a foreground ledger. Drama owns facet recognition and local creative lifecycle. No checkpoints, intermediate jump simulation or activity draws. Committed facts constrain invention but are not its only source."
        }))?)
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
            if a.eligibility
                .iter()
                .any(|e| e.available && !value.background.foreground.contains(&e.actor))
            {
                return Err(invalid("drama cannot cast an offscreen character"));
            }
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
            let seed = format!(
                "{}\n{}\n{}",
                v.sampling_seed.as_deref().unwrap_or(&self.seed_material),
                self.input()?,
                serde_json::to_string(c)?
            );
            let state = self
                .state
                .drama
                .as_mut()
                .ok_or_else(|| invalid("missing drama state; use :new"))?;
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
            for event in &a.facts.events {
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
