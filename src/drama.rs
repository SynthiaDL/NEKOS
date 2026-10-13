//! Local dramatic casting and independent facet draws; models report facts, not plots.
use std::collections::{BTreeMap, BTreeSet};

use rand::{Rng, SeedableRng, rngs::StdRng};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::{Error, Result};

fn invalid(message: &str) -> Error {
    Error::InvalidModelOutput(format!("drama designer: {message}"))
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct InterventionConfig {
    pub activity_coupling: ActivityCouplingConfig,
    /// Actual appearance feedback for dramatic casting.
    pub diversity: DiversityConfig,
    pub window: usize,
    pub minimum_samples: usize,
    pub persona_pressure: f64,
    pub cooldown_turns: usize,
    /// Optional reproducible evaluation seed; normal play uses the session boundary.
    pub sampling_seed: Option<String>,
}

impl Default for InterventionConfig {
    fn default() -> Self {
        Self {
            activity_coupling: ActivityCouplingConfig::default(),
            diversity: DiversityConfig::default(),
            window: 8,
            minimum_samples: 3,
            persona_pressure: 2.0,
            cooldown_turns: 2,
            sampling_seed: None,
        }
    }
}

impl InterventionConfig {
    fn validate(&self) -> Result<()> {
        let d = &self.diversity;
        if d.appearance_window == 0
            || d.appearance_window > 1000
            || d.miss_bonus_step > 1000
            || d.miss_bonus_cap > 10000
            || d.appearance_penalty > 1000
        {
            return Err(invalid("invalid diversity configuration"));
        }
        if self.minimum_samples == 0
            || self.minimum_samples > self.window
            || self.window > 1000
            || [self.persona_pressure]
                .iter()
                .any(|p| !p.is_finite() || *p < 0.0)
        {
            return Err(invalid("invalid intervention configuration"));
        }
        Ok(())
    }
}

/// Experimental gate: judge current coordination before any local casting.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ActivityCouplingConfig {
    pub enabled: bool,
    pub instructions: String,
    pub verbal_facets: Vec<String>,
}
impl Default for ActivityCouplingConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            instructions: include_str!("../prompts/nekopara-activity-coupling.md").into(),
            verbal_facets: vec![],
        }
    }
}
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ActivityCoupling {
    pub current_step: String,
    pub strong_coupling: bool,
}
impl ActivityCoupling {
    pub fn validate(&self) -> Result<()> {
        if self.current_step.trim().is_empty() {
            return Err(invalid("activity coupling requires a current step"));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Repetition {
    MostlyRepeating,
    MostlyChanging,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Metrics {
    /// One assessment per NPC; repetition doubles actor weight without restricting eligibility.
    pub actors: Vec<ActorMetrics>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ActorMetrics {
    pub actor: String,
    pub persona_facets: Repetition,
    /// Committed-window turn references supporting the per-actor comparison.
    pub evidence: Vec<MetricEvidence>,
}
// Unknown fields are accepted when loading older persisted metrics with quote.
// Serialization and the model schema expose only the turn reference.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
pub struct MetricEvidence {
    pub turn: usize,
}

impl ActorMetrics {
    fn repeating(&self) -> bool {
        self.persona_facets == Repetition::MostlyRepeating
    }
}

/// Editorial constraint, independent of the current model assessment.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Impact {
    SingleOrMultiBeat,
    MultiBeatOnly,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct DiversityConfig {
    pub appearance_window: usize,
    pub miss_bonus_step: u64,
    pub miss_bonus_cap: u64,
    pub appearance_penalty: u64,
}
impl Default for DiversityConfig {
    fn default() -> Self {
        Self {
            appearance_window: 8,
            miss_bonus_step: 250,
            miss_bonus_cap: 2000,
            appearance_penalty: 2,
        }
    }
}
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Appearance {
    pub actor: String,
    pub facet_id: String,
    #[serde(default, skip_serializing)]
    #[schemars(skip)]
    pub quote: String,
}
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct AppearanceBatch {
    pub turn: usize,
    pub facets: Vec<Appearance>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct InterventionAssessment {
    pub metrics: Option<Metrics>,
    pub reviews: Vec<Review>,
    pub eligibility: Vec<Eligibility>,
    pub block_new_reason: Option<String>,
    pub facts: crate::drama_events::FactReview,
    pub topology_turns: Vec<crate::drama_topology::Turn>,
    pub required_actors: Vec<crate::drama_topology::RequiredActor>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Direction {
    pub episode: Episode,
    #[serde(default)]
    pub topology_allocation: bool,
    pub opening: Option<crate::drama_events::Opening>,
}
impl Direction {
    /// Creative consumers receive the chosen specification, never its sampling pool/weights.
    pub fn brief(&self) -> serde_json::Value {
        let mut value = serde_json::json!(self);
        for selection in value["episode"]["selections"].as_array_mut().unwrap() {
            selection["facet"]
                .as_object_mut()
                .unwrap()
                .remove("profiles");
        }
        value
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PendingAllocation {
    pub direction: Direction,
    pub eligibility: Vec<Eligibility>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ExitKind {
    Completed,
    Interrupted,
    Superseded,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RetiredDirection {
    pub direction: Direction,
    pub exit: ExitKind,
    pub turn: usize,
    pub reason: String,
}

/// Independent dramatic lifecycle, persisted with committed world state.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
pub struct InterventionState {
    /// Recomputed at each boundary; older saved worlds have no gate decision.
    #[serde(default)]
    pub activity_coupling: Option<ActivityCoupling>,
    pub topology: crate::drama_topology::State,
    pub creative: crate::drama_events::CreativeState,
    pub pending_allocation: Option<PendingAllocation>,
    #[serde(default)]
    pub appearances: Vec<AppearanceBatch>,
    #[serde(default)]
    pub appearances_through: usize,
    #[serde(default)]
    pub missed_facets: BTreeMap<String, BTreeMap<String, u64>>,
    pub pressure: f64,
    pub cooldown_remaining: usize,
    pub main: Option<Direction>,
    pub parallel: Option<Direction>,
    pub history: Vec<Vec<String>>,
    pub facet_history: BTreeMap<String, Vec<String>>,
    pub ended: Vec<RetiredDirection>,
    pub window_turns: Vec<usize>,
    pub metrics: Option<Metrics>,
    #[serde(default)]
    pub protected_actors: BTreeSet<String>,
    pub last_trace: Option<serde_json::Value>,
}

impl InterventionState {
    /// Only committed text is evidence; empty batches explicitly mean no recognizable facet.
    pub fn refresh_appearances(
        &mut self,
        config: &DramaConfig,
        batches: &[AppearanceBatch],
        committed: &[(usize, String)],
        player: &str,
    ) -> Result<()> {
        let d = &config.intervention.diversity;
        let pending: Vec<_> = committed
            .iter()
            .filter(|(n, _)| *n > self.appearances_through)
            .collect();
        if batches.len() != pending.len()
            || batches.iter().zip(&pending).any(|(b, (n, _))| b.turn != *n)
        {
            return Err(invalid(
                "appearance batches must cover each unobserved committed turn in order",
            ));
        }
        for batch in batches {
            let mut seen = BTreeSet::new();
            for item in &batch.facets {
                if item.actor == player
                    || !seen.insert((&item.actor, &item.facet_id))
                    || !config
                        .facets
                        .iter()
                        .any(|f| f.id == item.facet_id && f.characters.contains(&item.actor))
                {
                    return Err(invalid("appearance needs a unique compatible actor/facet"));
                }
            }
        }
        self.appearances.extend_from_slice(batches);
        if let Some(b) = batches.last() {
            self.appearances_through = b.turn;
        }
        let excess = self.appearances.len().saturating_sub(d.appearance_window);
        self.appearances.drain(..excess);
        Ok(())
    }

    pub fn strongly_coupled(&self) -> bool {
        self.activity_coupling
            .as_ref()
            .is_some_and(|c| c.strong_coupling)
    }

    fn draw_pool(
        &self,
        config: &DramaConfig,
        eligibility: &[Eligibility],
        characters: &[String],
        player: &str,
    ) -> Result<BTreeMap<String, Vec<Facet>>> {
        let mut pool = eligible_pool(config, eligibility, characters, player)?;
        if self.strongly_coupled() {
            let allowed = &config.intervention.activity_coupling.verbal_facets;
            for facets in pool.values_mut() {
                facets.retain(|f| allowed.contains(&f.id));
                for facet in facets.iter_mut() {
                    facet
                        .profiles
                        .retain(|p| p.scale == crate::drama_realization::Scale::SingleBeat);
                }
            }
            // Recheck with the real actor: required targets may vanish after scale filtering.
            pool.retain(|actor, facets| {
                facets.retain(|f| {
                    !crate::drama_realization::legal_profiles(f, actor, eligibility, player)
                        .is_empty()
                });
                !facets.is_empty()
            });
        }
        Ok(pool)
    }

    fn diversity_weights(
        &self,
        config: &DramaConfig,
        eligibility: &[Eligibility],
    ) -> BTreeMap<String, BTreeMap<String, u64>> {
        let d = &config.intervention.diversity;
        eligibility
            .iter()
            .map(|e| {
                let weights = config
                    .facets
                    .iter()
                    .filter(|f| f.characters.contains(&e.actor))
                    .map(|f| {
                        let count = self
                            .facet_history
                            .get(&e.actor)
                            .into_iter()
                            .flatten()
                            .rev()
                            .take(config.history_window)
                            .filter(|id| **id == f.id)
                            .count();
                        let misses = self
                            .missed_facets
                            .get(&e.actor)
                            .and_then(|h| h.get(&f.id))
                            .copied()
                            .unwrap_or(0);
                        let appeared = self
                            .appearances
                            .iter()
                            .rev()
                            .take(d.appearance_window)
                            .filter(|b| {
                                b.facets
                                    .iter()
                                    .any(|x| x.actor == e.actor && x.facet_id == f.id)
                            })
                            .count() as u64;
                        let bonus = 1000
                            + misses
                                .saturating_mul(d.miss_bonus_step)
                                .min(d.miss_bonus_cap);
                        (
                            f.id.clone(),
                            (repetition_weight(count) * bonus
                                / (1000 * (1 + appeared * d.appearance_penalty)))
                                .max(1),
                        )
                    })
                    .collect();
                (e.actor.clone(), weights)
            })
            .collect()
    }

    fn record_misses(
        &mut self,
        selections: &[Selection],
        eligibility: &[Eligibility],
        config: &DramaConfig,
    ) {
        for s in selections {
            let e = eligibility.iter().find(|e| e.actor == s.actor).unwrap();
            let h = self.missed_facets.entry(s.actor.clone()).or_default();
            for f in config.facets.iter().filter(|f| {
                f.characters.contains(&s.actor)
                    && !e.exclusions.iter().any(|x| x.facet_id == f.id)
                    && !crate::drama_realization::legal_profiles(f, &s.actor, eligibility, "")
                        .is_empty()
            }) {
                let n = h.entry(f.id.clone()).or_default();
                *n = if f.id == s.facet.id {
                    0
                } else {
                    n.saturating_add(1)
                };
            }
        }
    }
    pub fn directions(&self) -> impl Iterator<Item = &Direction> {
        self.main.iter().chain(self.parallel.iter())
    }

    fn retire(&mut self, direction: Direction, exit: ExitKind, turn: usize, reason: &str) {
        self.ended.push(RetiredDirection {
            direction,
            exit,
            turn,
            reason: reason.into(),
        });
    }

    fn protected(direction: &Direction) -> bool {
        direction.episode.selections.iter().any(|s| {
            !s.facet.planner_interruptible
                && s.realization.scale == crate::drama_realization::Scale::MultiBeat
        })
    }

    fn assign(&mut self, direction: Direction, turn: usize) {
        if self.main.is_none() {
            self.main = Some(direction);
        } else if self.parallel.is_none() {
            self.parallel = Some(direction);
        } else {
            let slot = if Self::protected(self.main.as_ref().unwrap()) {
                &mut self.parallel
            } else {
                &mut self.main
            };
            // Allocation is gated before drawing when both slots are protected.
            assert!(!Self::protected(slot.as_ref().unwrap()));
            let old = slot.replace(direction).unwrap();
            self.retire(
                old,
                ExitKind::Superseded,
                turn,
                "creative slot replaced; facts and commitments remain",
            );
        }
    }

    /// Single-beat emphasis expires after its committed Writer beat, even if unused.
    /// This never closes an actual event or invents a completion fact.
    pub fn expire_single_beat(&mut self, turn: usize) {
        for direction in [self.main.take(), self.parallel.take()]
            .into_iter()
            .flatten()
        {
            if direction.episode.created_turn < turn
                && direction
                    .episode
                    .selections
                    .iter()
                    .all(|s| s.realization.scale == crate::drama_realization::Scale::SingleBeat)
            {
                self.retire(
                    direction,
                    ExitKind::Superseded,
                    turn,
                    "single-beat emphasis expired",
                );
            } else if self.main.is_none() {
                self.main = Some(direction);
            } else {
                self.parallel = Some(direction);
            }
        }
    }

    pub fn writer_brief(&self, turn: usize) -> serde_json::Value {
        serde_json::json!({"main":self.main.as_ref().map(Direction::brief),"parallel":self.parallel.as_ref().map(Direction::brief),
            "actual_events":self.creative.events.iter().filter(|e| matches!(e.status, crate::drama_events::EventStatus::Active | crate::drama_events::EventStatus::Waiting)).collect::<Vec<_>>(),
            "optional_setups":self.creative.hooks.iter().filter(|h| h.status == crate::drama_events::HookStatus::Proposed && h.created_turn == turn).collect::<Vec<_>>(),
            "payoff":self.creative.selected_payoff.as_ref().and_then(|id| self.creative.hooks.iter().find(|h| &h.id == id)),
            "payoff_opening":self.creative.payoff_opening,
            "new_direction":self.directions().find(|d| d.episode.created_turn == turn).map(Direction::brief),
            "protected_actors":self.protected_actors,"topology_adjustments":self.topology.adjustments,"omitted_actors":self.topology.omitted(),
            "activity_coupling":self.activity_coupling,
            "contract":"先承接玩家。受保护人物可以自然回应，但新方向不得让她放弃当前驱动行动的意图。本轮新增方向至少让一个选中侧面产生可辨认的行动或互动，不只宣告意愿；不要求全员兑现或完成。single_beat 的行动和具体往返必须在本 beat 内收束，不得以该侧面开启新的跨 beat 待办、约定或事件。multi_beat 必须建立有具体后续事项的事件，遵守 opening；不用机械轮数规定结束。旧方向里的 single_beat 侧面不再承担创作要求。未选人物可以参与。旧方向不必重演，退出创作要求不撤销事实、愿望和承诺；真实冲突时事实、人设和玩家边界优先，不伪造落实。"})
    }

    #[allow(clippy::too_many_arguments)]
    pub fn advance(
        &mut self,
        config: &DramaConfig,
        assessment: &InterventionAssessment,
        characters: &[String],
        player: &str,
        seed: &str,
        turn: usize,
        at: &str,
        minutes: f64,
        window_turns: &[usize],
    ) -> Result<()> {
        config.validate(characters)?;
        crate::world::timestamp(at)?;
        if turn == 0 {
            return Err(invalid("turn numbers start at one"));
        }
        let mut next = self.clone();
        next.advance_inner(
            config,
            assessment,
            characters,
            player,
            seed,
            turn,
            at,
            minutes,
            window_turns,
        )?;
        *self = next;
        Ok(())
    }

    #[allow(clippy::too_many_arguments, clippy::too_many_lines)]
    fn advance_inner(
        &mut self,
        config: &DramaConfig,
        a: &InterventionAssessment,
        characters: &[String],
        player: &str,
        seed: &str,
        turn: usize,
        at: &str,
        minutes: f64,
        window_turns: &[usize],
    ) -> Result<()> {
        let v = &config.intervention;
        if !minutes.is_finite()
            || minutes < 0.0
            || !self.pressure.is_finite()
            || self.pressure < 0.0
            || window_turns.len() > v.window
            || window_turns.iter().any(|t| *t == 0 || *t >= turn)
            || window_turns.windows(2).any(|w| w[0] >= w[1])
            || (window_turns.len() >= v.minimum_samples) != a.metrics.is_some()
        {
            return Err(invalid("invalid metric window, readiness, or pressure"));
        }
        self.expire_single_beat(turn);
        if let Some(metrics) = &a.metrics {
            let expected: BTreeSet<_> =
                characters.iter().filter(|c| c.as_str() != player).collect();
            let actual: BTreeSet<_> = metrics.actors.iter().map(|m| &m.actor).collect();
            if expected != actual
                || actual.len() != metrics.actors.len()
                || metrics.actors.iter().any(|m| {
                    m.repeating()
                        && m.evidence
                            .iter()
                            .map(|e| e.turn)
                            .collect::<BTreeSet<_>>()
                            .len()
                            < 2
                })
                || metrics
                    .actors
                    .iter()
                    .flat_map(|m| &m.evidence)
                    .any(|e| !window_turns.contains(&e.turn))
            {
                return Err(invalid(
                    "metrics must cover every NPC once; repetition needs evidence from at least two window turns",
                ));
            }
        }
        if a.reviews.len() != self.directions().count()
            || self.directions().any(|d| {
                a.reviews
                    .iter()
                    .filter(|r| r.episode_id == d.episode.id)
                    .count()
                    != 1
            })
        {
            return Err(invalid(
                "reviews must cover both effective directions exactly once",
            ));
        }
        let _ = eligible_pool(config, &a.eligibility, characters, player)?;
        if a.block_new_reason
            .as_ref()
            .is_some_and(|r| r.trim().is_empty())
        {
            return Err(invalid("empty block reason"));
        }
        for slot in [self.main.take(), self.parallel.take()] {
            let Some(mut d) = slot else { continue };
            let review = a
                .reviews
                .iter()
                .find(|r| r.episode_id == d.episode.id)
                .unwrap();
            d.episode.apply_review(review, turn)?;
            if matches!(d.episode.status, Status::Completed | Status::Interrupted) {
                let exit = if d.episode.status == Status::Completed {
                    ExitKind::Completed
                } else {
                    ExitKind::Interrupted
                };
                self.retire(d, exit, turn, &review.reason);
            } else if self.main.is_none() {
                self.main = Some(d);
            } else {
                self.parallel = Some(d);
            }
        }
        self.window_turns = window_turns.to_vec();
        self.metrics.clone_from(&a.metrics);
        let repeating = |r| r == Repetition::MostlyRepeating;
        let persona_repeating = a
            .metrics
            .as_ref()
            .is_some_and(|m| m.actors.iter().any(|m| repeating(m.persona_facets)));
        let repeating_actors: BTreeSet<_> = a
            .metrics
            .iter()
            .flat_map(|m| &m.actors)
            .filter(|m| m.repeating())
            .map(|m| m.actor.clone())
            .collect();
        let mut protected_actors: BTreeSet<String> = BTreeSet::new();
        for e in &a.eligibility {
            let mut active_ids = BTreeSet::new();
            for active in &e.active_facets {
                let facet = config
                    .facets
                    .iter()
                    .find(|f| f.id == active.facet_id && f.characters.contains(&e.actor))
                    .ok_or_else(|| invalid("unknown active actor/facet pair"))?;
                if !active_ids.insert(&active.facet_id)
                    || active.evidence.is_empty()
                    || active
                        .evidence
                        .iter()
                        .any(|c| c.turn == 0 || c.turn >= turn)
                {
                    return Err(invalid(
                        "active facets need unique IDs and committed evidence",
                    ));
                }
                if !facet.planner_interruptible {
                    protected_actors.insert(e.actor.clone());
                }
            }
        }
        for s in self.directions().flat_map(|d| &d.episode.selections) {
            if !s.facet.planner_interruptible
                && s.realization.scale == crate::drama_realization::Scale::MultiBeat
            {
                protected_actors.insert(s.actor.clone());
            }
        }
        self.protected_actors.clone_from(&protected_actors);
        let increment = config.turn_pressure
            + minutes.min(config.minute_cap) / config.minutes_per_pressure
            + if persona_repeating {
                v.persona_pressure
            } else {
                0.0
            };
        let mut trace = serde_json::json!({"turn":turn,"window_turns":window_turns,"metrics":a.metrics,
            "assessment":a,"activity_coupling":self.activity_coupling,"pressure_before":self.pressure,"cooldown_before":self.cooldown_remaining,
            "increment":0.0,"repeating_actors":repeating_actors,"protected_actors":protected_actors,"probability":0.0,"roll":null});
        self.schedule_topology(config, a, characters, player, seed, turn, at)?;
        trace["topology_adjustments"] = serde_json::to_value(&self.topology.adjustments)?;
        if self
            .pending_allocation
            .as_ref()
            .is_some_and(|p| p.direction.topology_allocation)
            || self
                .directions()
                .any(|d| d.topology_allocation && d.episode.created_turn == turn)
        {
            trace["skip"] = "topology allocation takes priority".into();
        } else if !self.strongly_coupled()
            && self.creative.ready_hook().is_some()
            && a.block_new_reason.is_none()
        {
            trace["skip"] = "ready payoff takes priority".into();
        } else if self.cooldown_remaining > 0 {
            self.cooldown_remaining -= 1;
            trace["skip"] = "cooldown".into();
        } else if a.block_new_reason.is_some() {
            trace["skip"] = "explicit player rejection/prohibition".into();
        } else if self.main.as_ref().is_some_and(Self::protected)
            && self.parallel.as_ref().is_some_and(Self::protected)
        {
            trace["skip"] = "all creative slots protected".into();
        } else {
            self.pressure += increment;
            if !self.pressure.is_finite() {
                return Err(invalid("pressure overflow"));
            }
            trace["increment"] = increment.into();
            let probability = (self.pressure / config.probability_divisor).min(1.0);
            let mut rng = StdRng::from_seed(Sha256::digest(format!("{seed}\ntrigger")).into());
            let roll: f64 = rng.random();
            trace["probability"] = probability.into();
            trace["roll"] = roll.into();
            // Filter active actor/facet pairs without reweighting by other selected facets.
            let mut eligibility = a.eligibility.clone();
            for e in &mut eligibility {
                if protected_actors.contains(&e.actor) || self.topology.omitted().contains(&e.actor)
                {
                    e.available = false;
                }
                for s in self
                    .directions()
                    .flat_map(|d| {
                        d.episode.selections.iter().filter(move |s| {
                            d.episode.created_turn == turn
                                || s.realization.scale == crate::drama_realization::Scale::MultiBeat
                        })
                    })
                    .filter(|s| s.actor == e.actor)
                {
                    if !e.exclusions.iter().any(|x| x.facet_id == s.facet.id) {
                        e.exclusions.push(Exclusion {
                            facet_id: s.facet.id.clone(),
                            reason: "already in an effective direction".into(),
                        });
                    }
                }
            }
            trace["filtered_eligibility"] = serde_json::to_value(&eligibility)?;
            if roll < probability {
                let overrides = self.diversity_weights(config, &eligibility);
                trace["diversity_weights"] = serde_json::to_value(&overrides)?;
                let pool = self.draw_pool(config, &eligibility, characters, player)?;
                if let Some((mut episode, casting)) = sample_cast(
                    config,
                    pool,
                    &self.history,
                    &self.facet_history,
                    &overrides,
                    &repeating_actors,
                    seed,
                    turn,
                    at,
                ) {
                    trace["casting"] = casting;
                    for s in &mut episode.selections {
                        s.realization = crate::drama_realization::sample(
                            &s.facet,
                            &s.actor,
                            &eligibility,
                            player,
                            seed,
                        );
                    }
                    trace["realizations"] = serde_json::to_value(&episode.selections)?;
                    let direction = Direction {
                        episode,
                        topology_allocation: false,
                        opening: None,
                    };
                    if direction
                        .episode
                        .selections
                        .iter()
                        .any(|s| s.realization.scale == crate::drama_realization::Scale::MultiBeat)
                    {
                        self.pending_allocation = Some(PendingAllocation {
                            direction,
                            eligibility,
                        });
                    } else {
                        self.commit_allocation(direction, &eligibility, config, turn);
                    }
                }
            }
        }
        trace["pressure_after"] = self.pressure.into();
        trace["cooldown_after"] = self.cooldown_remaining.into();
        self.last_trace = Some(trace);
        Ok(())
    }

    #[allow(clippy::too_many_arguments, clippy::too_many_lines)]
    fn schedule_topology(
        &mut self,
        config: &DramaConfig,
        assessment: &InterventionAssessment,
        characters: &[String],
        player: &str,
        seed: &str,
        turn: usize,
        at: &str,
    ) -> Result<()> {
        use crate::drama_topology::{Action, Adjustment, Key, Kind};
        self.topology.adjustments.clear();
        let mut required = BTreeSet::new();
        for entry in &assessment.required_actors {
            if entry.actor == player
                || !characters.contains(&entry.actor)
                || !required.insert(entry.actor.clone())
                || entry.reason.trim().is_empty()
            {
                return Err(invalid(
                    "required actors need unique NPCs and concrete participation reasons",
                ));
            }
        }
        required.extend(self.protected_actors.iter().cloned());
        let repeated = self.topology.repeated();
        let slots_available = !(self.main.as_ref().is_some_and(Self::protected)
            && self.parallel.as_ref().is_some_and(Self::protected));
        let mut reserved = BTreeSet::new();
        let mut selections = Vec::new();
        let mut eligibility = assessment.eligibility.clone();
        for entry in &mut eligibility {
            if self.protected_actors.contains(&entry.actor) {
                entry.available = false;
            }
            for selection in self
                .directions()
                .flat_map(|d| {
                    d.episode.selections.iter().filter(move |s| {
                        d.episode.created_turn == turn
                            || s.realization.scale == crate::drama_realization::Scale::MultiBeat
                    })
                })
                .filter(|s| s.actor == entry.actor)
            {
                if !entry
                    .exclusions
                    .iter()
                    .any(|e| e.facet_id == selection.facet.id)
                {
                    entry.exclusions.push(Exclusion {
                        facet_id: selection.facet.id.clone(),
                        reason: "effective direction".into(),
                    });
                }
            }
        }
        for key in repeated.keys() {
            let label = serde_json::to_string(key)?;
            let already = self.topology.adjustments.iter().find_map(|adjustment| {
                if adjustment
                    .actor
                    .as_ref()
                    .is_some_and(|actor| key.participants.contains(actor))
                {
                    Some(adjustment.clone())
                } else if adjustment.action == Some(Action::Rewire)
                    && adjustment.counterpart.as_ref().is_some_and(|partner| {
                        partner != player
                            && !required.contains(partner)
                            && key.participants.contains(partner)
                    })
                {
                    let mut mirror = adjustment.clone();
                    mirror.actor.clone_from(&adjustment.counterpart);
                    mirror.counterpart.clone_from(&adjustment.actor);
                    Some(mirror)
                } else {
                    None
                }
            });
            if let Some(mut adjustment) = already {
                adjustment.structure = key.clone();
                adjustment.reason =
                    "same actor already scheduled; also leave this repeated structure".into();
                self.topology.adjustments.push(adjustment);
                continue;
            }
            let candidates: Vec<_> = key
                .participants
                .iter()
                .filter(|actor| {
                    actor.as_str() != player
                        && !required.contains(*actor)
                        && !reserved.contains(*actor)
                        && eligibility
                            .iter()
                            .any(|e| &e.actor == *actor && e.available)
                })
                .cloned()
                .collect();
            if assessment.block_new_reason.is_some() || candidates.is_empty() {
                self.topology.adjustments.push(Adjustment {
                    structure: key.clone(),
                    actor: None,
                    action: None,
                    counterpart: None,
                    target_initiators: vec![],
                    reason: if assessment.block_new_reason.is_some() {
                        "explicit player prohibition"
                    } else {
                        "all participants required, protected, unavailable or reserved"
                    }
                    .into(),
                });
                continue;
            }
            let (index, _) = pick(
                seed,
                &format!("topology-actor-{label}"),
                &vec![1; candidates.len()],
            );
            let actor = candidates[index].clone();
            let (action, _) = pick(seed, &format!("topology-action-{label}"), &[1, 1]);
            let mut adjustment = Adjustment {
                structure: key.clone(),
                actor: Some(actor.clone()),
                action: Some(Action::Omit),
                counterpart: None,
                target_initiators: vec![],
                reason: "equal-weight omit draw".into(),
            };
            if action == 1 && slots_available {
                // Sample a partner first, then retain facet diversity and independent scale weights.
                let pool = self.draw_pool(config, &eligibility, characters, player)?;
                let mut partners: BTreeMap<String, Vec<Facet>> = BTreeMap::new();
                for facet in pool.get(&actor).into_iter().flatten() {
                    for profile in crate::drama_realization::legal_profiles(
                        facet,
                        &actor,
                        &eligibility,
                        player,
                    ) {
                        for partner in profile.targets(&actor, &eligibility, player) {
                            let mut participants = vec![actor.clone(), partner.clone()];
                            participants.sort();
                            if reserved.contains(&partner)
                                || self.topology.omitted().contains(&partner)
                                || repeated.contains_key(&Key {
                                    kind: Kind::Dyadic,
                                    participants,
                                    initiators: vec![actor.clone()],
                                })
                            {
                                continue;
                            }
                            let mut constrained = profile.clone();
                            constrained.required = true;
                            constrained.target = if partner == player {
                                crate::drama_realization::Target::Player
                            } else {
                                crate::drama_realization::Target::Specific(partner.clone())
                            };
                            let facets = partners.entry(partner).or_default();
                            if let Some(existing) = facets.iter_mut().find(|f| f.id == facet.id) {
                                if !existing.profiles.contains(&constrained) {
                                    existing.profiles.push(constrained);
                                }
                            } else {
                                let mut variant = facet.clone();
                                variant.profiles = vec![constrained];
                                facets.push(variant);
                            }
                        }
                    }
                }
                if partners.is_empty() {
                    adjustment.reason =
                        "rewire draw has no legal new partner/profile; omit instead".into();
                } else {
                    let options: Vec<_> = partners.keys().cloned().collect();
                    let (index, _) = pick(
                        seed,
                        &format!("topology-partner-{label}"),
                        &crate::drama_realization::counterpart_weights(
                            &actor,
                            &options
                                .iter()
                                .map(|name| Some(name.as_str()))
                                .collect::<Vec<_>>(),
                        ),
                    );
                    let counterpart = options[index].clone();
                    let mut facets = partners.remove(&counterpart).unwrap();
                    facets.sort_by(|a, b| a.id.cmp(&b.id));
                    let weights = self.diversity_weights(config, &eligibility);
                    let (index, _) = pick(
                        seed,
                        &format!("topology-facet-{label}"),
                        &facets
                            .iter()
                            .map(|f| weights[&actor][&f.id])
                            .collect::<Vec<_>>(),
                    );
                    let constrained = &facets[index];
                    let realization = crate::drama_realization::sample(
                        constrained,
                        &actor,
                        &eligibility,
                        player,
                        &format!("{seed}\n{label}"),
                    );
                    let facet = config
                        .facets
                        .iter()
                        .find(|f| f.id == constrained.id)
                        .unwrap()
                        .clone();
                    selections.push(Selection {
                        actor: actor.clone(),
                        facet,
                        realization,
                    });
                    adjustment.action = Some(Action::Rewire);
                    adjustment.counterpart = Some(counterpart.clone());
                    adjustment.target_initiators = vec![actor.clone()];
                    adjustment.reason =
                        "equal-weight rewire draw; establish a different dyadic key with actor initiating".into();
                    reserved.insert(counterpart);
                }
            } else if action == 1 {
                adjustment.reason =
                    "rewire draw has no replaceable direction slot; omit instead".into();
            }
            reserved.insert(actor.clone());
            if adjustment.action == Some(Action::Omit) {
                eligibility
                    .iter_mut()
                    .find(|e| e.actor == actor)
                    .unwrap()
                    .available = false;
            }
            self.topology.adjustments.push(adjustment);
        }
        if !selections.is_empty() {
            let direction = Direction {
                episode: Episode {
                    id: format!("topology-{:x}", Sha256::digest(seed)),
                    selections,
                    created_turn: turn,
                    created_at: at.into(),
                    status: Status::Pending,
                    evidence: vec![],
                    established_interaction: String::new(),
                    reason: "mandatory topology adjustment".into(),
                },
                topology_allocation: true,
                opening: None,
            };
            if direction
                .episode
                .selections
                .iter()
                .any(|s| s.realization.scale == crate::drama_realization::Scale::MultiBeat)
            {
                self.pending_allocation = Some(PendingAllocation {
                    direction,
                    eligibility,
                });
            } else {
                self.commit_allocation(direction, &eligibility, config, turn);
            }
        }
        Ok(())
    }

    fn commit_allocation(
        &mut self,
        direction: Direction,
        eligibility: &[Eligibility],
        config: &DramaConfig,
        turn: usize,
    ) {
        let selections = &direction.episode.selections;
        self.record_misses(selections, eligibility, config);
        self.history
            .push(selections.iter().map(|s| s.actor.clone()).collect());
        self.history
            .drain(..self.history.len().saturating_sub(config.history_window));
        for s in selections {
            let history = self.facet_history.entry(s.actor.clone()).or_default();
            history.push(s.facet.id.clone());
            history.drain(..history.len().saturating_sub(config.history_window));
        }
        let topology_allocation = direction.topology_allocation;
        self.assign(direction, turn);
        if !topology_allocation {
            self.pressure = 0.0;
            self.cooldown_remaining = config.intervention.cooldown_turns;
        }
    }

    pub fn accept_opening(
        &mut self,
        opening: Option<crate::drama_events::Opening>,
        config: &DramaConfig,
        turn: usize,
    ) {
        if let Some(mut pending) = self.pending_allocation.take() {
            if let Some(opening) = opening {
                pending.direction.opening = Some(opening);
                self.commit_allocation(pending.direction, &pending.eligibility, config, turn);
            } else if pending.direction.topology_allocation {
                for adjustment in &mut self.topology.adjustments {
                    if adjustment.action == Some(crate::drama_topology::Action::Rewire) {
                        adjustment.action = Some(crate::drama_topology::Action::Omit);
                        adjustment.counterpart = None;
                        adjustment.reason = "no eligible event opening; omit instead".into();
                    }
                }
            }
        }
        if let Some(trace) = &mut self.last_trace {
            trace["topology_adjustments"] =
                serde_json::to_value(&self.topology.adjustments).unwrap();
            trace["pressure_after"] = self.pressure.into();
            trace["cooldown_after"] = self.cooldown_remaining.into();
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Facet {
    pub id: String,
    pub characters: Vec<String>,
    pub description: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub boundary: Option<String>,
    pub impact: Impact,
    pub planner_interruptible: bool,
    pub profiles: Vec<crate::drama_realization::Profile>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DramaConfig {
    #[serde(default)]
    pub event_designer: crate::drama_events::DesignerConfig,
    #[serde(default)]
    pub intervention: InterventionConfig,
    pub enabled: bool,
    pub facets: Vec<Facet>,
    pub turn_pressure: f64,
    pub minute_cap: f64,
    pub minutes_per_pressure: f64,
    pub probability_divisor: f64,
    pub history_window: usize,
    pub cast_weights: [u32; 3],
}

impl DramaConfig {
    pub fn validate(&self, characters: &[String]) -> Result<()> {
        if self.event_designer.candidate_count == 0
            || self.event_designer.candidate_count > 20
            || self.event_designer.recent_events == 0
            || self.event_designer.recent_events > 1000
            || self.event_designer.timeout_seconds == 0
            || self.event_designer.instructions.trim().is_empty()
        {
            return Err(invalid("invalid event designer configuration"));
        }
        self.intervention.validate()?;
        let gate = &self.intervention.activity_coupling;
        if gate.enabled {
            let unique: BTreeSet<_> = gate.verbal_facets.iter().collect();
            if gate.instructions.trim().is_empty()
                || unique.len() != gate.verbal_facets.len()
                || gate.verbal_facets.iter().any(|id| {
                    !self.facets.iter().any(|f| {
                        &f.id == id
                            && f.impact != Impact::MultiBeatOnly
                            && f.profiles
                                .iter()
                                .any(|p| p.scale == crate::drama_realization::Scale::SingleBeat)
                    })
                })
            {
                return Err(invalid(
                    "invalid activity coupling instructions or verbal facet subset",
                ));
            }
        }
        if !self.turn_pressure.is_finite()
            || self.turn_pressure < 0.0
            || !self.minute_cap.is_finite()
            || self.minute_cap < 0.0
            || !self.minutes_per_pressure.is_finite()
            || self.minutes_per_pressure <= 0.0
            || !self.probability_divisor.is_finite()
            || self.probability_divisor <= 0.0
            || self.history_window == 0
            || self.history_window > 1000
            || self.cast_weights.iter().map(|v| u64::from(*v)).sum::<u64>() == 0
        {
            return Err(invalid("invalid sampling configuration"));
        }
        let mut ids = BTreeSet::new();
        for f in &self.facets {
            let mut scales = BTreeMap::new();
            for p in &f.profiles {
                if (f.impact == Impact::MultiBeatOnly
                    && p.scale != crate::drama_realization::Scale::MultiBeat)
                    || p.scale_weight == 0
                    || p.relation_weight == 0
                    || scales
                        .insert(p.scale, p.scale_weight)
                        .is_some_and(|w| w != p.scale_weight)
                    || matches!(&p.target, crate::drama_realization::Target::Specific(name) if !characters.contains(name))
                {
                    return Err(invalid(
                        "invalid or inconsistent realization profile weights/target",
                    ));
                }
            }
            if f.id.trim().is_empty()
                || !ids.insert(&f.id)
                || f.characters.is_empty()
                || f.characters.iter().any(|c| !characters.contains(c))
                || f.profiles.is_empty()
                || f.description.trim().is_empty()
                || f.boundary.as_ref().is_some_and(|s| s.trim().is_empty())
            {
                return Err(invalid("invalid facet catalog or character"));
            }
        }
        if self.facets.is_empty() {
            return Err(invalid("empty facet catalog"));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Pending,
    Active,
    Waiting,
    Completed,
    Interrupted,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Evidence {
    pub actor: String,
    pub facet_id: String,
    pub realized: bool,
    /// Committed turn number, or null when reporting only the current explicit input.
    pub turn: Option<usize>,
    #[serde(default, skip_serializing)]
    #[schemars(skip)]
    pub observation: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Review {
    pub episode_id: String,
    pub status: Status,
    /// New evidence only; omitted actor/facet pairs retain their stored evidence.
    pub evidence: Vec<Evidence>,
    #[serde(default, skip_serializing)]
    #[schemars(skip)]
    pub established_interaction: String,
    #[serde(default, skip_serializing)]
    #[schemars(skip)]
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Exclusion {
    pub facet_id: String,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Eligibility {
    pub actor: String,
    pub available: bool,
    /// Only explicit incompatibilities; not a model-selected shortlist.
    pub exclusions: Vec<Exclusion>,
    /// Facets still driving the actor, not all facets ever observed.
    pub active_facets: Vec<ActiveFacet>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ActiveFacet {
    pub facet_id: String,
    pub evidence: Vec<crate::drama_events::Citation>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Selection {
    pub actor: String,
    pub facet: Facet,
    pub realization: crate::drama_realization::Realization,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Episode {
    pub id: String,
    pub selections: Vec<Selection>,
    pub created_turn: usize,
    pub created_at: String,
    pub status: Status,
    pub evidence: Vec<Evidence>,
    pub established_interaction: String,
    pub reason: String,
}

pub(crate) fn pick(seed: &str, label: &str, weights: &[u64]) -> (usize, u64) {
    let mut rng = StdRng::from_seed(Sha256::digest(format!("{seed}\n{label}")).into());
    let roll = rng.random_range(0..weights.iter().sum::<u64>());
    let mut rest = roll;
    for (i, weight) in weights.iter().enumerate() {
        if rest < *weight {
            return (i, roll);
        }
        rest -= weight;
    }
    unreachable!()
}

pub fn repetition_weight(count: usize) -> u64 {
    (1000 / (1 + count) as u64).max(1)
}

fn eligible_pool(
    config: &DramaConfig,
    eligibility: &[Eligibility],
    characters: &[String],
    player: &str,
) -> Result<BTreeMap<String, Vec<Facet>>> {
    let expected: BTreeSet<_> = characters.iter().filter(|c| c.as_str() != player).collect();
    let actual: BTreeSet<_> = eligibility.iter().map(|e| &e.actor).collect();
    if expected != actual || actual.len() != eligibility.len() {
        return Err(invalid(
            "eligibility must account for every NPC exactly once",
        ));
    }
    let mut pool = BTreeMap::new();
    for e in eligibility {
        let mut excluded = BTreeSet::new();
        for x in &e.exclusions {
            if x.reason.trim().is_empty()
                || !excluded.insert(&x.facet_id)
                || !config
                    .facets
                    .iter()
                    .any(|f| f.id == x.facet_id && f.characters.contains(&e.actor))
            {
                return Err(invalid("invalid facet exclusion"));
            }
        }
        let facets: Vec<_> = config
            .facets
            .iter()
            .filter(|f| {
                f.characters.contains(&e.actor)
                    && !excluded.contains(&f.id)
                    && !crate::drama_realization::legal_profiles(f, &e.actor, eligibility, player)
                        .is_empty()
            })
            .cloned()
            .collect();
        if e.available && !facets.is_empty() {
            pool.insert(e.actor.clone(), facets);
        }
    }
    Ok(pool)
}
impl Episode {
    fn apply_review(&mut self, r: &Review, turn: usize) -> Result<()> {
        let e = self;
        if e.id != r.episode_id {
            return Err(invalid("review must match the current episode"));
        }
        let mut pairs = BTreeSet::new();
        if r.evidence.iter().any(|x| {
            !pairs.insert((&x.actor, &x.facet_id))
                || !e
                    .selections
                    .iter()
                    .any(|s| s.actor == x.actor && s.facet.id == x.facet_id)
        }) {
            return Err(invalid(
                "review delta needs unique selected actor/facet pairs",
            ));
        }
        let mut evidence = e.evidence.clone();
        for item in &r.evidence {
            if !item.realized
                && evidence.iter().any(|old| {
                    old.actor == item.actor && old.facet_id == item.facet_id && old.realized
                })
            {
                return Err(invalid("committed realization cannot be reset"));
            }
            if !evidence.contains(item) {
                evidence.push(item.clone());
            }
        }
        if r.evidence.iter().any(|x| {
            x.turn.is_some_and(|t| t < e.created_turn || t >= turn)
                || (x.realized && x.turn.is_none())
        }) {
            return Err(invalid(
                "each realized review evidence item needs a valid committed turn",
            ));
        }
        if e.status != Status::Pending && r.status == Status::Pending {
            return Err(invalid("cannot reset a started episode to pending"));
        }
        if r.status == Status::Completed
            && e.status == Status::Pending
            && !evidence.iter().any(|x| x.realized)
        {
            return Err(invalid("unperformed pending episode cannot be completed"));
        }
        e.status = r.status.clone();
        e.evidence = evidence;
        e.established_interaction
            .clone_from(&r.established_interaction);
        e.reason.clone_from(&r.reason);
        Ok(())
    }
}
#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
fn sample_cast(
    config: &DramaConfig,
    mut pool: BTreeMap<String, Vec<Facet>>,
    history: &[Vec<String>],
    facet_history: &BTreeMap<String, Vec<String>>,
    overrides: &BTreeMap<String, BTreeMap<String, u64>>,
    repeating_actors: &BTreeSet<String>,
    seed: &str,
    turn: usize,
    at: &str,
) -> Option<(Episode, serde_json::Value)> {
    if pool.is_empty() {
        return None;
    }
    let (size, size_roll) = pick(seed, "cast_size", &config.cast_weights.map(u64::from));
    let size = (size + 1).min(pool.len());
    let mut selections = Vec::new();
    let mut draws = Vec::new();
    for slot in 0..size {
        let actors: Vec<_> = pool.keys().cloned().collect();
        let weights: Vec<_> = actors
            .iter()
            .map(|actor| {
                repetition_weight(
                    history
                        .iter()
                        .rev()
                        .take(config.history_window)
                        .filter(|h| h.contains(actor))
                        .count(),
                ) * if repeating_actors.contains(actor) {
                    2
                } else {
                    1
                }
            })
            .collect();
        let (index, actor_roll) = pick(seed, &format!("actor-{slot}"), &weights);
        let actor = actors[index].clone();
        let mut facets = pool.remove(&actor).unwrap();
        facets.sort_by(|a, b| a.id.cmp(&b.id));
        let weights_f: Vec<_> = facets
            .iter()
            .map(|f| {
                if let Some(w) = overrides.get(&actor).and_then(|m| m.get(&f.id)) {
                    return *w;
                }
                repetition_weight(
                    facet_history
                        .get(&actor)
                        .into_iter()
                        .flatten()
                        .rev()
                        .take(config.history_window)
                        .filter(|id| **id == f.id)
                        .count(),
                )
            })
            .collect();
        // The facet stream depends only on the actor, never on other selected facets.
        let (index, facet_roll) = pick(seed, &format!("facet-{actor}"), &weights_f);
        draws.push(serde_json::json!({"actors":actors,"actor_weights":weights,"actor_roll":actor_roll,"actor":actor,"facets":facets.iter().map(|f| &f.id).collect::<Vec<_>>(),"facet_weights":weights_f,"facet_roll":facet_roll}));
        selections.push(Selection {
            actor,
            facet: facets[index].clone(),
            realization: crate::drama_realization::Realization {
                scale: crate::drama_realization::Scale::SingleBeat,
                required: false,
                relation: None,
                counterpart: None,
                player_dependent: false,
            },
        });
    }
    let episode = Episode {
        id: format!("drama-{:x}", Sha256::digest(seed)),
        selections,
        created_turn: turn,
        created_at: at.into(),
        status: Status::Pending,
        evidence: vec![],
        established_interaction: String::new(),
        reason: String::new(),
    };
    Some((
        episode,
        serde_json::json!({"cast_size_roll":size_roll,"draws":draws}),
    ))
}

#[cfg(test)]
#[allow(clippy::float_cmp)]
mod tests {
    #[test]
    fn catalog_accepts_optional_boundaries_and_omits_absent_ones() {
        let facets: Vec<super::Facet> =
            serde_json::from_str(include_str!("../prompts/drama-facets.json")).unwrap();
        let actors = facets
            .iter()
            .flat_map(|f| f.characters.iter().cloned())
            .collect::<Vec<_>>();
        let (mut config, _, _) = fixture();
        config.facets = facets;
        config.validate(&actors).unwrap();
        let absent = config.facets.iter().find(|f| f.boundary.is_none()).unwrap();
        let serialized = serde_json::to_value(absent).unwrap();
        assert!(serialized.get("boundary").is_none());
        assert!(serialized.get("source").is_none());
        assert!(config.facets.iter().any(|f| f.boundary.is_some()));
        config.facets[0].boundary = Some("  ".into());
        assert!(config.validate(&actors).is_err());
    }

    use super::*;

    #[test]
    fn v10_appearance_evidence_is_committed_atomic_and_idempotent() {
        let (mut c, _, _) = intervention_fixture();
        c.intervention.diversity = DiversityConfig {
            appearance_window: 1,
            ..Default::default()
        };
        let mut s = InterventionState::default();
        let committed = vec![(1, "first final".into()), (2, "second final".into())];
        let mut batches = vec![
            AppearanceBatch {
                turn: 1,
                facets: vec![Appearance {
                    actor: "a".into(),
                    facet_id: "f0".into(),
                    quote: "first".into(),
                }],
            },
            AppearanceBatch {
                turn: 2,
                facets: vec![Appearance {
                    actor: "b".into(),
                    facet_id: "unknown".into(),
                    quote: String::new(),
                }],
            },
        ];
        assert!(
            s.refresh_appearances(&c, &batches, &committed, "player")
                .is_err()
        );
        assert_eq!(s.appearances_through, 0);
        assert!(s.appearances.is_empty());
        batches[1].facets[0].facet_id = "f1".into();
        s.refresh_appearances(&c, &batches, &committed, "player")
            .unwrap();
        assert_eq!(s.appearances_through, 2);
        assert_eq!(s.appearances.len(), 1);
        s.refresh_appearances(&c, &[], &committed, "player")
            .unwrap();
        assert!(
            s.refresh_appearances(&c, &batches, &committed, "player")
                .is_err()
        );
    }

    #[test]
    fn v10_missed_allocations_and_actual_performance_are_independent_weights() {
        let (mut c, a, _) = intervention_fixture();
        c.intervention.diversity = DiversityConfig::default();
        let mut s = InterventionState::default();
        s.missed_facets
            .entry("a".into())
            .or_default()
            .insert("f0".into(), 4);
        assert_eq!(s.diversity_weights(&c, &a.eligibility)["a"]["f0"], 2000);
        s.appearances.push(AppearanceBatch {
            turn: 1,
            facets: vec![Appearance {
                actor: "a".into(),
                facet_id: "f0".into(),
                quote: "actual, not assigned".into(),
            }],
        });
        assert_eq!(s.diversity_weights(&c, &a.eligibility)["a"]["f0"], 666);
        assert_eq!(s.diversity_weights(&c, &a.eligibility)["a"]["f1"], 1000);
        s.facet_history.insert("a".into(), vec!["f0".into()]);
        assert_eq!(s.diversity_weights(&c, &a.eligibility)["a"]["f0"], 333);
        let selection = Selection {
            actor: "a".into(),
            facet: c.facets[1].clone(),
            realization: crate::drama_realization::Realization {
                scale: crate::drama_realization::Scale::SingleBeat,
                required: false,
                relation: None,
                counterpart: None,
                player_dependent: false,
            },
        };
        s.record_misses(&[selection], &a.eligibility, &c);
        assert_eq!(s.missed_facets["a"]["f0"], 5);
        assert_eq!(s.missed_facets["a"]["f1"], 0);
        assert!(!s.missed_facets.contains_key("b"));
    }

    fn intervention_fixture() -> (DramaConfig, InterventionAssessment, Vec<String>) {
        let (mut c, a, actors) = fixture();
        c.intervention = InterventionConfig::default();
        c.probability_divisor = 12.0;
        c.turn_pressure = 1.0;
        (
            c,
            InterventionAssessment {
                facts: crate::drama_events::FactReview::default(),
                topology_turns: vec![],
                required_actors: vec![],
                metrics: None,
                reviews: vec![],
                eligibility: a.eligibility,
                block_new_reason: None,
            },
            actors,
        )
    }

    #[test]
    fn strongly_coupled_draws_use_subset_single_beats_and_allow_empty_pool() {
        let (mut config, mut assessment, actors) = intervention_fixture();
        config.turn_pressure = 100.0;
        config.intervention.activity_coupling.enabled = true;
        config.intervention.activity_coupling.verbal_facets = vec!["f0".into()];
        config.facets[0].profiles = crate::drama_realization::default_profiles();
        assessment.metrics = Some(all_repeating());
        let gate = ActivityCoupling {
            current_step: "共同操作".into(),
            strong_coupling: true,
        };
        let mut state = InterventionState {
            activity_coupling: Some(gate.clone()),
            ..Default::default()
        };
        advance_intervention(&mut state, &config, &assessment, &actors, 4, 0.0).unwrap();
        assert!(state.pending_allocation.is_none());
        assert!(!state.history.is_empty());
        assert!(
            state
                .directions()
                .flat_map(|d| &d.episode.selections)
                .all(|s| s.facet.id == "f0"
                    && s.realization.scale == crate::drama_realization::Scale::SingleBeat)
        );
        let weak = InterventionState::default()
            .draw_pool(&config, &assessment.eligibility, &actors, "player")
            .unwrap();
        assert!(weak.values().flatten().any(|f| f.id != "f0"));
        assert!(weak.values().flatten().any(|f| {
            f.profiles
                .iter()
                .any(|p| p.scale == crate::drama_realization::Scale::MultiBeat)
        }));
        config.intervention.activity_coupling.verbal_facets.clear();
        let mut empty = InterventionState {
            activity_coupling: Some(gate),
            ..Default::default()
        };
        advance_intervention(&mut empty, &config, &assessment, &actors, 4, 0.0).unwrap();
        assert!(empty.history.is_empty());
        assert!(empty.pending_allocation.is_none());
        assert!(empty.main.is_none());
        assert!(empty.pressure > 0.0);
    }

    fn review_intervention(s: &InterventionState, a: &mut InterventionAssessment) {
        a.reviews = s
            .directions()
            .map(|d| Review {
                episode_id: d.episode.id.clone(),
                status: d.episode.status.clone(),
                evidence: d
                    .episode
                    .selections
                    .iter()
                    .map(|s| Evidence {
                        actor: s.actor.clone(),
                        facet_id: s.facet.id.clone(),
                        realized: false,
                        turn: None,
                        observation: "not yet performed".into(),
                    })
                    .collect(),
                established_interaction: d.episode.established_interaction.clone(),
                reason: "still pending".into(),
            })
            .collect();
    }

    fn advance_intervention(
        s: &mut InterventionState,
        c: &DramaConfig,
        a: &InterventionAssessment,
        actors: &[String],
        turn: usize,
        minutes: f64,
    ) -> Result<()> {
        let window: Vec<_> = (turn.saturating_sub(8).max(1)..turn).collect();
        s.advance(
            c,
            a,
            actors,
            "player",
            &format!("seed-{turn}"),
            turn,
            "2026-09-06T08:00:00+09:00",
            minutes,
            &window,
        )
    }

    fn all_repeating() -> Metrics {
        Metrics {
            actors: ["a", "b", "c"]
                .into_iter()
                .map(|actor| ActorMetrics {
                    actor: actor.into(),
                    persona_facets: Repetition::MostlyRepeating,
                    evidence: vec![MetricEvidence { turn: 1 }, MetricEvidence { turn: 2 }],
                })
                .collect(),
        }
    }

    fn test_direction(config: &DramaConfig, actor: &str, id: &str) -> Direction {
        Direction {
            episode: Episode {
                id: id.into(),
                created_turn: 1,
                created_at: "2026-09-06T08:00:00+09:00".into(),
                status: Status::Pending,
                selections: vec![Selection {
                    actor: actor.into(),
                    facet: config.facets[0].clone(),
                    realization: crate::drama_realization::Realization {
                        scale: crate::drama_realization::Scale::MultiBeat,
                        required: false,
                        relation: None,
                        counterpart: None,
                        player_dependent: false,
                    },
                }],
                evidence: vec![],
                established_interaction: String::new(),
                reason: "test".into(),
            },
            topology_allocation: false,
            opening: None,
        }
    }

    #[test]
    fn persona_repetition_pressure_is_independent_of_topology() {
        let (c, mut a, actors) = intervention_fixture();
        a.metrics = Some(all_repeating());
        for e in &mut a.eligibility {
            e.available = false;
        }
        let mut s = InterventionState::default();
        advance_intervention(&mut s, &c, &a, &actors, 4, 45.0).unwrap();
        assert_eq!(s.pressure, 9.0);
        for m in &mut a.metrics.as_mut().unwrap().actors[1..] {
            m.persona_facets = Repetition::MostlyChanging;
        }
        let mut state = InterventionState::default();
        advance_intervention(&mut state, &c, &a, &actors, 4, 0.0).unwrap();
        assert_eq!(state.pressure, 3.0);
        assert_eq!(
            state.last_trace.unwrap()["repeating_actors"],
            serde_json::json!(["a"])
        );
    }

    #[test]
    fn ordinary_cast_includes_changing_actors_and_doubles_repeating_weight() {
        let (mut c, mut a, actors) = intervention_fixture();
        c.turn_pressure = 12.0;
        c.cast_weights = [1, 0, 0];
        a.metrics = Some(all_repeating());
        for m in &mut a.metrics.as_mut().unwrap().actors[1..] {
            m.persona_facets = Repetition::MostlyChanging;
        }
        let mut drawn = BTreeSet::new();
        for seed in 0..100 {
            let mut state = InterventionState::default();
            state
                .advance(
                    &c,
                    &a,
                    &actors,
                    "player",
                    &seed.to_string(),
                    4,
                    "2026-09-06T08:00:00+09:00",
                    0.0,
                    &[1, 2, 3],
                )
                .unwrap();
            drawn.insert(
                state.main.as_ref().unwrap().episode.selections[0]
                    .actor
                    .clone(),
            );
            let trace = state.last_trace.unwrap();
            assert_eq!(
                trace["casting"]["draws"][0]["actors"],
                serde_json::json!(["a", "b", "c"])
            );
            assert_eq!(
                trace["casting"]["draws"][0]["actor_weights"],
                serde_json::json!([2000, 1000, 1000])
            );
        }
        assert_eq!(drawn, actors.iter().cloned().collect());

        // Recent casting still discounts a repeating actor: 2 * 1000/(1+1).
        let mut state = InterventionState::default();
        state.history.push(vec!["a".into()]);
        advance_intervention(&mut state, &c, &a, &actors, 4, 0.0).unwrap();
        assert_eq!(
            state.last_trace.unwrap()["casting"]["draws"][0]["actor_weights"],
            serde_json::json!([1000, 1000, 1000])
        );
    }

    #[test]
    fn ordinary_cast_accumulates_base_pressure_without_repetition_or_metrics() {
        let (mut c, mut a, actors) = intervention_fixture();
        a.metrics = Some(all_repeating());
        for m in &mut a.metrics.as_mut().unwrap().actors {
            m.persona_facets = Repetition::MostlyChanging;
        }
        let mut state = InterventionState::default();
        // Keep the first roll below the trigger threshold so pressure remains visible.
        c.probability_divisor = 1e12;
        advance_intervention(&mut state, &c, &a, &actors, 4, 0.0).unwrap();
        assert_eq!(state.pressure, c.turn_pressure);
        assert!(state.last_trace.as_ref().unwrap().get("skip").is_none());

        c.turn_pressure = 12.0;
        c.probability_divisor = 12.0;
        let mut state = InterventionState::default();
        advance_intervention(&mut state, &c, &a, &actors, 4, 0.0).unwrap();
        assert!(state.main.is_some());
        assert_eq!(
            state.last_trace.unwrap()["casting"]["draws"][0]["actor_weights"],
            serde_json::json!([1000, 1000, 1000])
        );

        // Before the recognition window is ready, all legal actors retain base weight.
        a.metrics = None;
        let mut state = InterventionState::default();
        advance_intervention(&mut state, &c, &a, &actors, 1, 0.0).unwrap();
        assert!(state.main.is_some());
        assert_eq!(
            state.last_trace.unwrap()["casting"]["draws"][0]["actor_weights"],
            serde_json::json!([1000, 1000, 1000])
        );
    }

    #[test]
    fn organic_protected_facet_blocks_cast_and_counterpart_until_released() {
        let (mut c, mut a, actors) = intervention_fixture();
        c.turn_pressure = 12.0;
        c.facets[0].planner_interruptible = false;
        a.metrics = Some(all_repeating());
        a.eligibility[0].active_facets.push(ActiveFacet {
            facet_id: "f0".into(),
            evidence: vec![crate::drama_events::Citation {
                turn: 1,
                quote: "ongoing desire".into(),
            }],
        });
        for seed in 0..100 {
            let mut state = InterventionState::default();
            state
                .advance(
                    &c,
                    &a,
                    &actors,
                    "player",
                    &seed.to_string(),
                    4,
                    "2026-09-06T08:00:00+09:00",
                    0.0,
                    &[1, 2, 3],
                )
                .unwrap();
            for selected in &state.main.as_ref().unwrap().episode.selections {
                assert_ne!(selected.actor, "a");
                assert_ne!(selected.realization.counterpart.as_deref(), Some("a"));
            }
        }
        for e in &mut a.eligibility[1..] {
            e.available = false;
        }
        let mut state = InterventionState::default();
        advance_intervention(&mut state, &c, &a, &actors, 4, 0.0).unwrap();
        assert!(state.history.is_empty());
        a.eligibility[0].active_facets.clear();
        advance_intervention(&mut state, &c, &a, &actors, 5, 0.0).unwrap();
        assert_eq!(
            state.main.as_ref().unwrap().episode.selections[0].actor,
            "a"
        );
    }

    #[test]
    fn protected_direction_slots_survive_and_superseded_is_not_completion() {
        let (mut c, mut a, actors) = intervention_fixture();
        c.facets[0].planner_interruptible = false;
        let protected = test_direction(&c, "a", "protected");
        c.facets[0].planner_interruptible = true;
        let replaceable = test_direction(&c, "b", "replaceable");
        let new = test_direction(&c, "c", "new");
        let mut state = InterventionState::default();
        state.assign(protected.clone(), 1);
        state.assign(replaceable, 1);
        state.assign(new, 2);
        assert_eq!(state.main, Some(protected));
        assert_eq!(state.parallel.as_ref().unwrap().episode.id, "new");
        assert_eq!(state.ended[0].exit, ExitKind::Superseded);
        assert_eq!(state.ended[0].direction.episode.status, Status::Pending);
        review_intervention(&state, &mut a);
        a.reviews[0].status = Status::Interrupted;
        advance_intervention(&mut state, &c, &a, &actors, 2, 0.0).unwrap();
        assert_eq!(state.main.as_ref().unwrap().episode.id, "new");
    }

    #[test]
    fn protected_slots_block_allocation_and_local_members_do_not_extend_protection() {
        let (mut c, mut a, actors) = intervention_fixture();
        c.turn_pressure = 12.0;
        c.facets[0].planner_interruptible = false;
        let mut state = InterventionState::default();
        state.assign(test_direction(&c, "a", "one"), 1);
        state.assign(test_direction(&c, "b", "two"), 1);
        review_intervention(&state, &mut a);
        a.metrics = Some(all_repeating());
        advance_intervention(&mut state, &c, &a, &actors, 4, 0.0).unwrap();
        assert!(state.history.is_empty());
        assert_eq!(
            state.last_trace.as_ref().unwrap()["skip"],
            "all creative slots protected"
        );
        // A local protected member in a mixed direction loses its emphasis next beat.
        let mut mixed = test_direction(&c, "a", "mixed");
        mixed.episode.selections[0].realization.scale = crate::drama_realization::Scale::SingleBeat;
        c.facets[0].planner_interruptible = true;
        mixed.episode.selections.push(
            test_direction(&c, "b", "other")
                .episode
                .selections
                .remove(0),
        );
        assert!(!InterventionState::protected(&mixed));
        let mut state = InterventionState::default();
        state.assign(mixed, 1);
        a.block_new_reason = Some("no new allocation".into());
        review_intervention(&state, &mut a);
        advance_intervention(&mut state, &c, &a, &actors, 4, 0.0).unwrap();
        assert!(!state.protected_actors.contains("a"));
    }

    #[test]
    fn single_beat_expires_without_claiming_fact_completion_and_multi_beat_waits() {
        let (c, mut a, actors) = intervention_fixture();
        let mut state = InterventionState::default();
        let mut local = test_direction(&c, "a", "local");
        local.episode.selections[0].realization.scale = crate::drama_realization::Scale::SingleBeat;
        state.assign(local, 1);
        state.expire_single_beat(2);
        assert!(state.main.is_none());
        assert_eq!(state.ended[0].exit, ExitKind::Superseded);
        state.assign(test_direction(&c, "b", "long"), 1);
        review_intervention(&state, &mut a);
        a.reviews[0].status = Status::Waiting;
        a.reviews[0].established_interaction = "waiting for player's choice".into();
        a.reviews[0].evidence[0].realized = true;
        a.reviews[0].evidence[0].turn = Some(1);
        a.metrics = Some(all_repeating());
        // The long-lived direction has no arbitrary expiry; metrics use current window evidence.
        for m in &mut a.metrics.as_mut().unwrap().actors {
            m.evidence[0].turn = 92;
            m.evidence[1].turn = 93;
        }
        a.block_new_reason = Some("no new direction".into());
        advance_intervention(&mut state, &c, &a, &actors, 100, 10000.0).unwrap();
        assert_eq!(state.main.as_ref().unwrap().episode.status, Status::Waiting);
    }

    #[test]
    fn invalid_actor_metrics_and_active_facets_are_atomic() {
        let (c, mut a, actors) = intervention_fixture();
        a.metrics = Some(all_repeating());
        let mut state = InterventionState::default();
        a.metrics.as_mut().unwrap().actors.pop();
        assert!(advance_intervention(&mut state, &c, &a, &actors, 4, 0.0).is_err());
        assert_eq!(state, InterventionState::default());
        a.metrics = Some(all_repeating());
        a.metrics.as_mut().unwrap().actors[0].evidence.truncate(1);
        assert!(advance_intervention(&mut state, &c, &a, &actors, 4, 0.0).is_err());
        a.metrics = Some(all_repeating());
        a.eligibility[0].active_facets.push(ActiveFacet {
            facet_id: "unknown".into(),
            evidence: vec![],
        });
        assert!(advance_intervention(&mut state, &c, &a, &actors, 4, 0.0).is_err());
        assert_eq!(state, InterventionState::default());
    }

    #[test]
    fn hard_impact_rejects_local_profiles_and_cannot_be_bypassed_by_sampling() {
        let (mut c, a, actors) = intervention_fixture();
        c.facets[0].impact = Impact::MultiBeatOnly;
        assert!(c.validate(&actors).is_err());
        assert!(
            crate::drama_realization::legal_profiles(&c.facets[0], "a", &a.eligibility, "player")
                .is_empty()
        );
        c.facets[0].profiles = crate::drama_realization::default_profiles()
            .into_iter()
            .filter(|p| p.scale == crate::drama_realization::Scale::MultiBeat)
            .collect();
        c.validate(&actors).unwrap();
        for seed in 0..100 {
            assert_eq!(
                crate::drama_realization::sample(
                    &c.facets[0],
                    "a",
                    &a.eligibility,
                    "player",
                    &seed.to_string()
                )
                .scale,
                crate::drama_realization::Scale::MultiBeat
            );
        }
    }

    fn fixture() -> (DramaConfig, InterventionAssessment, Vec<String>) {
        let actors: Vec<String> = ["a", "b", "c"].into_iter().map(String::from).collect();
        let config = DramaConfig {
            event_designer: crate::drama_events::DesignerConfig::default(),
            intervention: InterventionConfig::default(),
            enabled: true,
            facets: (0..3)
                .map(|n| Facet {
                    id: format!("f{n}"),
                    characters: actors.clone(),
                    description: "a desire".into(),
                    boundary: Some("facts first".into()),
                    impact: Impact::SingleOrMultiBeat,
                    planner_interruptible: true,
                    profiles: crate::drama_realization::default_profiles()
                        .into_iter()
                        .take(1)
                        .collect(),
                })
                .collect(),
            turn_pressure: 1.0,
            minute_cap: 30.0,
            minutes_per_pressure: 5.0,
            probability_divisor: 10.0,
            history_window: 8,
            cast_weights: [1, 2, 1],
        };
        let assessment = InterventionAssessment {
            facts: crate::drama_events::FactReview::default(),
            topology_turns: vec![],
            required_actors: vec![],
            metrics: None,
            reviews: vec![],
            eligibility: actors
                .iter()
                .map(|a| Eligibility {
                    actor: a.clone(),
                    available: true,
                    exclusions: vec![],
                    active_facets: vec![],
                })
                .collect(),
            block_new_reason: None,
        };
        (config, assessment, actors)
    }
    #[test]
    fn review_deltas_preserve_old_realization_and_merge_without_duplicates() {
        let (config, _, _) = intervention_fixture();
        let mut episode = test_direction(&config, "a", "delta").episode;
        let mut review = Review {
            episode_id: "delta".into(),
            status: Status::Active,
            established_interaction: "ongoing".into(),
            reason: "new committed action".into(),
            evidence: vec![Evidence {
                actor: "a".into(),
                facet_id: "f0".into(),
                realized: true,
                turn: Some(1),
                observation: "first action".into(),
            }],
        };
        episode.apply_review(&review, 2).unwrap();
        review.evidence.clear();
        review.status = Status::Waiting;
        episode.apply_review(&review, 3).unwrap();
        assert_eq!(episode.evidence.len(), 1);
        assert!(episode.evidence[0].realized);
        review.evidence = vec![Evidence {
            actor: "a".into(),
            facet_id: "f0".into(),
            realized: true,
            turn: Some(3),
            observation: "later action".into(),
        }];
        episode.apply_review(&review, 4).unwrap();
        episode.apply_review(&review, 4).unwrap();
        assert_eq!(episode.evidence.len(), 2);
        review.evidence.clear();
        review.status = Status::Completed;
        episode.apply_review(&review, 4).unwrap();
        assert_eq!(episode.evidence[0].observation, "first action");
    }

    #[test]
    fn completed_review_requires_realization_but_not_an_interaction_summary() {
        let (config, _, _) = intervention_fixture();
        let mut episode = test_direction(&config, "a", "completed").episode;
        let mut review: Review = serde_json::from_value(serde_json::json!({
            "episode_id": "completed", "status": "completed", "evidence": []
        }))
        .unwrap();
        assert!(episode.apply_review(&review, 2).is_err());
        review.evidence.push(Evidence {
            actor: "a".into(),
            facet_id: "f0".into(),
            realized: true,
            turn: Some(1),
            observation: String::new(),
        });
        let original = episode.clone();
        review.evidence[0].turn = Some(2);
        assert!(episode.apply_review(&review, 2).is_err());
        assert_eq!(episode, original);
        review.evidence[0].turn = Some(1);
        episode.apply_review(&review, 2).unwrap();
        assert_eq!(episode.status, Status::Completed);
        assert!(episode.established_interaction.is_empty());
    }

    #[test]
    fn cumulative_reviews_preserve_committed_realization_and_reject_duplicate_evidence() {
        let (mut config, mut assessment, actors) = intervention_fixture();
        config.turn_pressure = 12.0;
        config.cast_weights = [1, 0, 0];
        let mut state = InterventionState::default();
        state.assign(test_direction(&config, "a", "cumulative"), 1);
        review_intervention(&state, &mut assessment);
        let mut duplicate = assessment.clone();
        let evidence = duplicate.reviews[0].evidence[0].clone();
        duplicate.reviews[0].evidence.push(evidence);
        let original = state.clone();
        assert!(advance_intervention(&mut state, &config, &duplicate, &actors, 2, 0.0).is_err());
        assert_eq!(state, original);
        let mut unperformed = assessment.clone();
        unperformed.reviews[0].status = Status::Completed;
        unperformed.reviews[0].established_interaction = "finished".into();
        assert!(advance_intervention(&mut state, &config, &unperformed, &actors, 2, 0.0).is_err());
        assessment.reviews[0].status = Status::Active;
        assessment.reviews[0].established_interaction = "committed interaction".into();
        assessment.reviews[0].evidence[0].realized = true;
        assessment.reviews[0].evidence[0].turn = Some(1);
        advance_intervention(&mut state, &config, &assessment, &actors, 2, 0.0).unwrap();
        review_intervention(&state, &mut assessment);
        let original = state.clone();
        assert!(advance_intervention(&mut state, &config, &assessment, &actors, 3, 0.0).is_err());
        assert_eq!(state, original);
    }
}
