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
    /// v10: separate dramatic feedback from endpoint/background simulation.
    pub diversity: Option<DiversityConfig>,
    pub window: usize,
    pub minimum_samples: usize,
    pub persona_pressure: f64,
    pub topology_pressure: f64,
    pub focus_pressure: f64,
    pub cooldown_turns: usize,
    /// branch, insert, interrupt, `natural_transition`
    pub mode_weights: [u32; 4],
    /// Optional reproducible evaluation seed; normal play uses the session boundary.
    pub sampling_seed: Option<String>,
}

impl Default for InterventionConfig {
    fn default() -> Self {
        Self {
            diversity: None,
            window: 8,
            minimum_samples: 3,
            persona_pressure: 2.0,
            topology_pressure: 1.0,
            focus_pressure: 0.5,
            cooldown_turns: 2,
            mode_weights: [4, 3, 1, 2],
            sampling_seed: None,
        }
    }
}

impl InterventionConfig {
    fn validate(&self) -> Result<()> {
        if let Some(d) = &self.diversity
            && (d.appearance_window == 0
                || d.appearance_window > 1000
                || d.miss_bonus_step > 1000
                || d.miss_bonus_cap > 10000
                || d.appearance_penalty > 1000)
        {
            return Err(invalid("invalid diversity configuration"));
        }
        if self.minimum_samples == 0
            || self.minimum_samples > self.window
            || self.window > 1000
            || self.mode_weights.iter().all(|w| *w == 0)
            || [
                self.persona_pressure,
                self.topology_pressure,
                self.focus_pressure,
            ]
            .iter()
            .any(|p| !p.is_finite() || *p < 0.0)
        {
            return Err(invalid("invalid intervention configuration"));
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
    pub expression: Repetition,
    pub persona_facets: Repetition,
    pub interaction_topology: Repetition,
    pub scene_focus: Repetition,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    Branch,
    Insert,
    Interrupt,
    NaturalTransition,
}

const MODES: [Mode; 4] = [
    Mode::Branch,
    Mode::Insert,
    Mode::Interrupt,
    Mode::NaturalTransition,
];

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
pub struct ModeEligibility {
    pub mode: Mode,
    pub available: bool,
    pub exclusion_reason: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct InterventionAssessment {
    pub metrics: Option<Metrics>,
    pub reviews: Vec<Review>,
    pub eligibility: Vec<Eligibility>,
    pub modes: Vec<ModeEligibility>,
    pub block_new_reason: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Direction {
    pub episode: Episode,
    pub mode: Mode,
    pub emphasis_suspended: bool,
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

/// Separate snapshot marker: a v8 snapshot never implicitly acquires v9 history.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
pub struct InterventionState {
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
        let d = config
            .intervention
            .as_ref()
            .and_then(|v| v.diversity.as_ref())
            .ok_or_else(|| invalid("diversity config missing"))?;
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
        for (batch, (_, text)) in batches.iter().zip(&pending) {
            let mut seen = BTreeSet::new();
            for item in &batch.facets {
                if item.actor == player
                    || item.quote.trim().is_empty()
                    || !text.contains(&item.quote)
                    || !seen.insert((&item.actor, &item.facet_id))
                    || !config
                        .facets
                        .iter()
                        .any(|f| f.id == item.facet_id && f.characters.contains(&item.actor))
                {
                    return Err(invalid(
                        "appearance needs a unique compatible actor/facet and exact committed quote",
                    ));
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

    fn diversity_weights(
        &self,
        config: &DramaConfig,
        eligibility: &[Eligibility],
    ) -> BTreeMap<String, BTreeMap<String, u64>> {
        let Some(d) = config
            .intervention
            .as_ref()
            .and_then(|v| v.diversity.as_ref())
        else {
            return BTreeMap::new();
        };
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
        if config
            .intervention
            .as_ref()
            .and_then(|v| v.diversity.as_ref())
            .is_none()
        {
            return;
        }
        for s in selections {
            let e = eligibility.iter().find(|e| e.actor == s.actor).unwrap();
            let h = self.missed_facets.entry(s.actor.clone()).or_default();
            for f in config.facets.iter().filter(|f| {
                f.characters.contains(&s.actor) && !e.exclusions.iter().any(|x| x.facet_id == f.id)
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

    fn assign(&mut self, direction: Direction, turn: usize) {
        let mode = direction.mode;
        if self.main.is_none() {
            self.main = Some(direction);
            return;
        }
        if let Some(old) = self.parallel.take() {
            self.retire(
                old,
                ExitKind::Superseded,
                turn,
                "creative slot replaced; facts and commitments remain",
            );
        }
        match mode {
            Mode::Branch => self.parallel = Some(direction),
            Mode::Insert | Mode::Interrupt => {
                let mut old = self.main.replace(direction).unwrap();
                old.emphasis_suspended = mode == Mode::Interrupt;
                self.parallel = Some(old);
            }
            Mode::NaturalTransition => {
                let old = self.main.replace(direction).unwrap();
                self.retire(
                    old,
                    ExitKind::Superseded,
                    turn,
                    "natural transition retires creative requirement, not world facts",
                );
            }
        }
    }

    pub fn writer_brief(&self, turn: usize) -> serde_json::Value {
        serde_json::json!({"main":self.main,"parallel":self.parallel,
            "new_direction":self.directions().find(|d| d.episode.created_turn == turn),
            "contract":"先承接玩家。本轮新增方向至少让一个选中侧面产生可辨认的行动或互动，不只宣告意愿；不要求全员兑现或完成。介入方式只是许可，不是剧本。未选人物可以参与。旧方向不必重演，退出创作要求不撤销事实、愿望和承诺；真实冲突时事实、人设和玩家边界优先，不伪造落实。"})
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
        let v = config
            .intervention
            .as_ref()
            .ok_or_else(|| invalid("v9 configuration required"))?;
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
        if a.modes.len() != 4
            || MODES
                .iter()
                .any(|m| a.modes.iter().filter(|e| e.mode == *m).count() != 1)
            || a.modes.iter().any(|e| {
                if e.available {
                    e.exclusion_reason.is_some()
                } else {
                    e.exclusion_reason
                        .as_ref()
                        .is_none_or(|s| s.trim().is_empty())
                }
            })
            || a.block_new_reason
                .as_ref()
                .is_some_and(|s| s.trim().is_empty())
        {
            return Err(invalid(
                "each intervention mode needs availability and an explicit exclusion reason when unavailable",
            ));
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
        // Reuse the v8 evidence/eligibility validator, with all sampling disabled.
        let mut validation_config = config.clone();
        validation_config.turn_pressure = 0.0;
        validation_config.max_probability = 0.0;
        let base = Assessment {
            review: None,
            eligibility: a.eligibility.clone(),
            block_new_reason: None,
        };
        DramaState::default().advance(
            &validation_config,
            &base,
            characters,
            player,
            seed,
            turn,
            at,
            0.0,
        )?;
        for slot in [self.main.take(), self.parallel.take()] {
            let Some(mut d) = slot else { continue };
            let review = a
                .reviews
                .iter()
                .find(|r| r.episode_id == d.episode.id)
                .unwrap();
            let mut state = DramaState {
                current: Some(d.episode.clone()),
                ..DramaState::default()
            };
            let check = Assessment {
                review: Some(review.clone()),
                ..base.clone()
            };
            state.advance(
                &validation_config,
                &check,
                characters,
                player,
                seed,
                turn,
                at,
                0.0,
            )?;
            if let Some(episode) = state.current {
                d.episode = episode;
                if self.main.is_none() {
                    d.emphasis_suspended = false;
                    self.main = Some(d);
                } else {
                    self.parallel = Some(d);
                }
            } else {
                d.episode = state.ended.pop().unwrap();
                let exit = if d.episode.status == Status::Completed {
                    ExitKind::Completed
                } else {
                    ExitKind::Interrupted
                };
                self.retire(d, exit, turn, &review.reason);
            }
        }
        self.window_turns = window_turns.to_vec();
        self.metrics.clone_from(&a.metrics);
        let repeating = |r| r == Repetition::MostlyRepeating;
        let flags = a.metrics.as_ref().map_or([false; 3], |m| {
            [
                repeating(m.persona_facets),
                repeating(m.interaction_topology),
                repeating(m.scene_focus),
            ]
        });
        let multipliers = [
            if flags[1] { 2 } else { 1 },
            if flags[0] { 2 } else { 1 },
            if flags[2] { 2 } else { 1 },
            if flags[2] { 2 } else { 1 },
        ];
        let weights: Vec<u64> = MODES
            .iter()
            .enumerate()
            .map(|(i, m)| {
                if a.modes.iter().any(|e| e.mode == *m && e.available) {
                    u64::from(v.mode_weights[i]) * multipliers[i]
                } else {
                    0
                }
            })
            .collect();
        let bonuses = [v.persona_pressure, v.topology_pressure, v.focus_pressure];
        let increment = config.turn_pressure
            + minutes.min(config.minute_cap) / config.minutes_per_pressure
            + flags
                .iter()
                .zip(bonuses)
                .filter_map(|(on, p)| on.then_some(p))
                .sum::<f64>();
        let mut trace = serde_json::json!({"turn":turn,"window_turns":window_turns,"metrics":a.metrics,
            "assessment":a,"pressure_before":self.pressure,"cooldown_before":self.cooldown_remaining,
            "increment":0.0,"mode_order":MODES,"base_weights":v.mode_weights,"multipliers":multipliers,
            "effective_weights":weights,"probability":0.0,"roll":null});
        if self.cooldown_remaining > 0 {
            self.cooldown_remaining -= 1;
            trace["skip"] = "cooldown".into();
        } else if a.block_new_reason.is_some() {
            trace["skip"] = "explicit player rejection/prohibition".into();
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
                for s in self
                    .directions()
                    .flat_map(|d| &d.episode.selections)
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
            if weights.iter().sum::<u64>() > 0 && roll < probability {
                let (index, dice) = pick(seed, "intervention_mode", &weights);
                let mode = MODES[index];
                trace["mode_roll"] = dice.into();
                trace["mode"] = serde_json::to_value(mode)?;
                let mut sampler = DramaState {
                    facet_weight_overrides: self.diversity_weights(config, &eligibility),
                    history: self.history.clone(),
                    facet_history: self.facet_history.clone(),
                    ..DramaState::default()
                };
                let mut guaranteed = config.clone();
                trace["diversity_weights"] = serde_json::to_value(&sampler.facet_weight_overrides)?;
                let eligible_for_misses = eligibility.clone();
                guaranteed.turn_pressure = config.probability_divisor;
                guaranteed.max_probability = 1.0;
                sampler.advance(
                    &guaranteed,
                    &Assessment {
                        eligibility,
                        ..base
                    },
                    characters,
                    player,
                    seed,
                    turn,
                    at,
                    0.0,
                )?;
                trace["casting"] = serde_json::to_value(&sampler.last_trace)?;
                if let Some(episode) = sampler.current {
                    self.record_misses(&episode.selections, &eligible_for_misses, config);
                    self.history = sampler.history;
                    self.facet_history = sampler.facet_history;
                    self.assign(
                        Direction {
                            episode,
                            mode,
                            emphasis_suspended: false,
                        },
                        turn,
                    );
                    self.pressure = 0.0;
                    self.cooldown_remaining = v.cooldown_turns;
                }
            }
        }
        trace["pressure_after"] = self.pressure.into();
        trace["cooldown_after"] = self.cooldown_remaining.into();
        self.last_trace = Some(trace);
        Ok(())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Facet {
    pub id: String,
    pub characters: Vec<String>,
    pub description: String,
    pub source: String,
    pub boundary: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DramaConfig {
    #[serde(default)]
    pub intervention: Option<InterventionConfig>,
    pub enabled: bool,
    pub facets: Vec<Facet>,
    pub turn_pressure: f64,
    pub minute_cap: f64,
    pub minutes_per_pressure: f64,
    pub probability_divisor: f64,
    pub max_probability: f64,
    pub history_window: usize,
    pub cast_weights: [u32; 3],
}

impl DramaConfig {
    pub fn validate(&self, characters: &[String]) -> Result<()> {
        if let Some(v) = &self.intervention {
            v.validate()?;
        }
        if !self.turn_pressure.is_finite()
            || self.turn_pressure < 0.0
            || !self.minute_cap.is_finite()
            || self.minute_cap < 0.0
            || !self.minutes_per_pressure.is_finite()
            || self.minutes_per_pressure <= 0.0
            || !self.probability_divisor.is_finite()
            || self.probability_divisor <= 0.0
            || !self.max_probability.is_finite()
            || !(0.0..=1.0).contains(&self.max_probability)
            || self.history_window == 0
            || self.history_window > 1000
            || self.cast_weights.iter().map(|v| u64::from(*v)).sum::<u64>() == 0
        {
            return Err(invalid("invalid sampling configuration"));
        }
        let mut ids = BTreeSet::new();
        for f in &self.facets {
            if f.id.trim().is_empty()
                || !ids.insert(&f.id)
                || f.characters.is_empty()
                || f.characters.iter().any(|c| !characters.contains(c))
                || [&f.description, &f.source, &f.boundary]
                    .iter()
                    .any(|s| s.trim().is_empty())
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
    pub observation: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Review {
    pub episode_id: String,
    pub status: Status,
    /// Exactly one cumulative item per selected actor/facet pair. When several
    /// committed turns support a facet, summarize them in that one item.
    pub evidence: Vec<Evidence>,
    pub established_interaction: String,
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
    pub perception_basis: String,
    /// Only explicit incompatibilities; not a model-selected shortlist.
    pub exclusions: Vec<Exclusion>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Assessment {
    pub review: Option<Review>,
    pub eligibility: Vec<Eligibility>,
    pub block_new_reason: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Selection {
    pub actor: String,
    pub facet: Facet,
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

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
pub struct DramaState {
    #[serde(skip)]
    pub facet_weight_overrides: BTreeMap<String, BTreeMap<String, u64>>,
    pub pressure: f64,
    pub current: Option<Episode>,
    pub history: Vec<Vec<String>>,
    pub facet_history: BTreeMap<String, Vec<String>>,
    pub ended: Vec<Episode>,
    pub last_trace: Option<serde_json::Value>,
}

fn pick(seed: &str, label: &str, weights: &[u64]) -> (usize, u64) {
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

impl DramaState {
    #[allow(clippy::too_many_arguments)]
    pub fn advance(
        &mut self,
        config: &DramaConfig,
        assessment: &Assessment,
        characters: &[String],
        player: &str,
        seed: &str,
        turn: usize,
        at: &str,
        minutes: f64,
    ) -> Result<()> {
        config.validate(characters)?;
        crate::activities::timestamp(at)?;
        if turn == 0 {
            return Err(invalid("turn numbers start at one"));
        }
        let mut next = self.clone();
        next.advance_inner(
            config, assessment, characters, player, seed, turn, at, minutes,
        )?;
        *self = next;
        Ok(())
    }

    #[allow(clippy::too_many_arguments, clippy::too_many_lines)]
    fn advance_inner(
        &mut self,
        config: &DramaConfig,
        assessment: &Assessment,
        characters: &[String],
        player: &str,
        seed: &str,
        turn: usize,
        at: &str,
        minutes: f64,
    ) -> Result<()> {
        if !self.pressure.is_finite()
            || self.pressure < 0.0
            || !minutes.is_finite()
            || minutes < 0.0
        {
            return Err(invalid("invalid pressure or elapsed time"));
        }
        let expected: BTreeSet<_> = characters.iter().filter(|c| c.as_str() != player).collect();
        let actual: BTreeSet<_> = assessment.eligibility.iter().map(|e| &e.actor).collect();
        if expected != actual || actual.len() != assessment.eligibility.len() {
            return Err(invalid(
                "eligibility must account for every NPC exactly once",
            ));
        }
        let mut pool = BTreeMap::new();
        for e in &assessment.eligibility {
            if e.perception_basis.trim().is_empty() {
                return Err(invalid("missing participation evidence"));
            }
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
                .filter(|f| f.characters.contains(&e.actor) && !excluded.contains(&f.id))
                .cloned()
                .collect();
            if e.available && !facets.is_empty() {
                pool.insert(e.actor.clone(), facets);
            }
        }
        let mut ended = false;
        match (&mut self.current, &assessment.review) {
            (None, None) => {}
            (Some(e), Some(r)) if e.id == r.episode_id => {
                if r.reason.trim().is_empty() {
                    return Err(invalid("review needs a non-empty reason"));
                }
                if r.evidence.len() != e.selections.len()
                    || e.selections.iter().any(|s| {
                        r.evidence
                            .iter()
                            .filter(|x| x.actor == s.actor && x.facet_id == s.facet.id)
                            .count()
                            != 1
                    })
                {
                    return Err(invalid(
                        "review evidence must contain exactly one cumulative item per current selected actor/facet pair; summarize multiple committed turns in that one item, rather than returning one item per turn",
                    ));
                }
                if r.evidence.iter().any(|x| {
                    x.observation.trim().is_empty()
                        || x.turn.is_some_and(|t| t < e.created_turn || t >= turn)
                        || (x.realized && x.turn.is_none())
                }) {
                    return Err(invalid(
                        "each review evidence item needs an observation and a valid committed turn when realized",
                    ));
                }
                if e.status != Status::Pending && r.status == Status::Pending {
                    return Err(invalid("cannot reset a started episode to pending"));
                }
                if e.evidence.iter().filter(|x| x.realized).any(|old| {
                    !r.evidence.iter().any(|new| {
                        new.actor == old.actor && new.facet_id == old.facet_id && new.realized
                    })
                }) {
                    return Err(invalid(
                        "committed realization cannot be erased because a facet was not repeated",
                    ));
                }
                if r.status == Status::Completed
                    && e.status == Status::Pending
                    && !r.evidence.iter().any(|x| x.realized)
                {
                    return Err(invalid("unperformed pending episode cannot be completed"));
                }
                if matches!(
                    r.status,
                    Status::Active | Status::Waiting | Status::Completed
                ) && r.established_interaction.trim().is_empty()
                {
                    return Err(invalid(
                        "started episodes require an established interaction",
                    ));
                }
                e.status = r.status.clone();
                e.evidence.clone_from(&r.evidence);
                e.established_interaction
                    .clone_from(&r.established_interaction);
                e.reason.clone_from(&r.reason);
                if matches!(e.status, Status::Completed | Status::Interrupted) {
                    self.ended.push(self.current.take().unwrap());
                    ended = true;
                }
            }
            _ => return Err(invalid("review must match the current episode")),
        }
        let mut trace = serde_json::json!({"assessment":assessment,"ended_this_turn":ended,"turn":turn,"probability":0.0,"roll":null});
        if self.current.is_some() || ended || assessment.block_new_reason.is_some() {
            if assessment
                .block_new_reason
                .as_ref()
                .is_some_and(|r| r.trim().is_empty())
            {
                return Err(invalid("empty block reason"));
            }
            self.last_trace = Some(trace);
            return Ok(());
        }
        self.pressure +=
            config.turn_pressure + minutes.min(config.minute_cap) / config.minutes_per_pressure;
        if !self.pressure.is_finite() {
            return Err(invalid("pressure overflow"));
        }
        let probability = (self.pressure / config.probability_divisor).min(config.max_probability);
        let mut rng = StdRng::from_seed(Sha256::digest(format!("{seed}\ntrigger")).into());
        let roll: f64 = rng.random();
        trace["pressure"] = self.pressure.into();
        trace["probability"] = probability.into();
        trace["roll"] = roll.into();
        if pool.is_empty() || roll >= probability {
            self.last_trace = Some(trace);
            return Ok(());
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
                        self.history
                            .iter()
                            .rev()
                            .take(config.history_window)
                            .filter(|h| h.contains(actor))
                            .count(),
                    )
                })
                .collect();
            let (index, actor_roll) = pick(seed, &format!("actor-{slot}"), &weights);
            let actor = actors[index].clone();
            let mut facets = pool.remove(&actor).unwrap();
            facets.sort_by(|a, b| a.id.cmp(&b.id));
            let weights_f: Vec<_> = facets
                .iter()
                .map(|f| {
                    if let Some(w) = self
                        .facet_weight_overrides
                        .get(&actor)
                        .and_then(|m| m.get(&f.id))
                    {
                        return *w;
                    }
                    repetition_weight(
                        self.facet_history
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
            });
        }
        self.history
            .push(selections.iter().map(|s| s.actor.clone()).collect());
        let excess = self.history.len().saturating_sub(config.history_window);
        self.history.drain(..excess);
        for s in &selections {
            let h = self.facet_history.entry(s.actor.clone()).or_default();
            h.push(s.facet.id.clone());
            let excess = h.len().saturating_sub(config.history_window);
            h.drain(..excess);
        }
        self.current = Some(Episode {
            id: format!("drama-{:x}", Sha256::digest(seed)),
            selections,
            created_turn: turn,
            created_at: at.into(),
            status: Status::Pending,
            evidence: vec![],
            established_interaction: String::new(),
            reason: String::new(),
        });
        self.pressure = 0.0;
        trace["cast_size_roll"] = size_roll.into();
        trace["draws"] = draws.into();
        self.last_trace = Some(trace);
        Ok(())
    }
}

#[cfg(test)]
#[allow(clippy::float_cmp)]
mod tests {
    use super::*;

    #[test]
    fn v10_appearance_evidence_is_committed_atomic_and_idempotent() {
        let (mut c, _, _) = v9_fixture();
        c.intervention.as_mut().unwrap().diversity = Some(DiversityConfig {
            appearance_window: 1,
            ..Default::default()
        });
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
                    facet_id: "f1".into(),
                    quote: "DRAFT ONLY".into(),
                }],
            },
        ];
        assert!(
            s.refresh_appearances(&c, &batches, &committed, "player")
                .is_err()
        );
        assert_eq!(s.appearances_through, 0);
        assert!(s.appearances.is_empty());
        batches[1].facets[0].quote = "second".into();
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
        let (mut c, a, _) = v9_fixture();
        c.intervention.as_mut().unwrap().diversity = Some(DiversityConfig::default());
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
        };
        s.record_misses(&[selection], &a.eligibility, &c);
        assert_eq!(s.missed_facets["a"]["f0"], 5);
        assert_eq!(s.missed_facets["a"]["f1"], 0);
        assert!(!s.missed_facets.contains_key("b"));
    }

    fn v9_fixture() -> (DramaConfig, InterventionAssessment, Vec<String>) {
        let (mut c, a, actors) = fixture();
        c.intervention = Some(InterventionConfig::default());
        c.probability_divisor = 12.0;
        c.turn_pressure = 1.0;
        (
            c,
            InterventionAssessment {
                metrics: None,
                reviews: vec![],
                eligibility: a.eligibility,
                modes: MODES
                    .iter()
                    .map(|mode| ModeEligibility {
                        mode: *mode,
                        available: true,
                        exclusion_reason: None,
                    })
                    .collect(),
                block_new_reason: None,
            },
            actors,
        )
    }

    fn review_v9(s: &InterventionState, a: &mut InterventionAssessment) {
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

    fn advance_v9(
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
            expression: Repetition::MostlyRepeating,
            persona_facets: Repetition::MostlyRepeating,
            interaction_topology: Repetition::MostlyRepeating,
            scene_focus: Repetition::MostlyRepeating,
        }
    }

    #[test]
    fn v9_metrics_pressure_and_weights_are_exact_and_expression_is_ignored() {
        let (c, mut a, actors) = v9_fixture();
        a.metrics = Some(all_repeating());
        for e in &mut a.eligibility {
            e.available = false;
        }
        let mut s = InterventionState::default();
        advance_v9(&mut s, &c, &a, &actors, 4, 45.0).unwrap();
        assert_eq!(s.pressure, 10.5);
        assert_eq!(
            s.last_trace.as_ref().unwrap()["effective_weights"],
            serde_json::json!([8, 6, 2, 4])
        );
        a.metrics.as_mut().unwrap().expression = Repetition::MostlyChanging;
        let mut other = InterventionState::default();
        advance_v9(&mut other, &c, &a, &actors, 4, 45.0).unwrap();
        assert_eq!(s.pressure, other.pressure);
        assert_eq!(
            s.last_trace.as_ref().unwrap()["effective_weights"],
            other.last_trace.as_ref().unwrap()["effective_weights"]
        );
        for (dimension, bonus, weights) in [
            (0, 2.0, [4, 6, 1, 2]),
            (1, 1.0, [8, 3, 1, 2]),
            (2, 0.5, [4, 3, 2, 4]),
        ] {
            let mut m = Metrics {
                expression: Repetition::MostlyChanging,
                persona_facets: Repetition::MostlyChanging,
                interaction_topology: Repetition::MostlyChanging,
                scene_focus: Repetition::MostlyChanging,
            };
            match dimension {
                0 => m.persona_facets = Repetition::MostlyRepeating,
                1 => m.interaction_topology = Repetition::MostlyRepeating,
                _ => m.scene_focus = Repetition::MostlyRepeating,
            }
            a.metrics = Some(m);
            let mut s = InterventionState::default();
            advance_v9(&mut s, &c, &a, &actors, 4, 0.0).unwrap();
            assert_eq!(s.pressure, 1.0 + bonus);
            assert_eq!(
                s.last_trace.unwrap()["effective_weights"],
                serde_json::json!(weights)
            );
        }
    }

    #[test]
    fn v9_cooldown_active_accumulation_guarantee_and_rejection() {
        let (mut c, mut a, actors) = v9_fixture();
        c.turn_pressure = 12.0;
        c.cast_weights = [1, 0, 0];
        let mut s = InterventionState::default();
        advance_v9(&mut s, &c, &a, &actors, 1, 0.0).unwrap();
        assert_eq!(s.cooldown_remaining, 2);
        let first = s.main.clone();
        for turn in 2..=3 {
            review_v9(&s, &mut a);
            advance_v9(&mut s, &c, &a, &actors, turn, 0.0).unwrap();
            assert_eq!(s.history.len(), 1);
            assert_eq!(s.pressure, 0.0);
        }
        review_v9(&s, &mut a);
        a.metrics = Some(all_repeating());
        a.block_new_reason = Some("player rejects new intervention".into());
        advance_v9(&mut s, &c, &a, &actors, 4, 0.0).unwrap();
        assert_eq!(s.history.len(), 1);
        a.block_new_reason = None;
        advance_v9(&mut s, &c, &a, &actors, 5, 0.0).unwrap();
        assert_eq!(s.history.len(), 2);
        assert!(s.main.is_some());
        assert_ne!(s.main, first);
        assert_eq!(s.last_trace.as_ref().unwrap()["probability"], 1.0);
        assert_eq!(s.pressure, 0.0);
    }

    #[test]
    fn v9_all_four_slot_transitions_and_superseded_are_not_completion() {
        let (mut c, mut a, actors) = v9_fixture();
        c.turn_pressure = 12.0;
        let mut initial = InterventionState::default();
        advance_v9(&mut initial, &c, &a, &actors, 1, 0.0).unwrap();
        let base = initial.main.clone().unwrap();
        for mode in MODES {
            let mut s = initial.clone();
            let mut old_parallel = base.clone();
            old_parallel.episode.id = "older-parallel".into();
            s.parallel = Some(old_parallel);
            let mut new = base.clone();
            new.episode.id = "new".into();
            new.mode = mode;
            s.assign(new, 2);
            assert!(
                s.ended.iter().all(|d| d.exit == ExitKind::Superseded
                    && d.direction.episode.status == Status::Pending)
            );
            match mode {
                Mode::Branch => {
                    assert_eq!(s.main, Some(base.clone()));
                    assert_eq!(s.parallel.as_ref().unwrap().episode.id, "new");
                }
                Mode::Insert | Mode::Interrupt => {
                    assert_eq!(s.main.as_ref().unwrap().episode.id, "new");
                    assert_eq!(s.parallel.as_ref().unwrap().episode.id, base.episode.id);
                    assert_eq!(
                        s.parallel.as_ref().unwrap().emphasis_suspended,
                        mode == Mode::Interrupt
                    );
                }
                Mode::NaturalTransition => {
                    assert_eq!(s.main.as_ref().unwrap().episode.id, "new");
                    assert!(s.parallel.is_none());
                    assert_eq!(s.ended.len(), 2);
                }
            }
        }
        // Ending main promotes the surviving parallel without changing its facts.
        let mut second = base.clone();
        second.episode.id = "parallel".into();
        second.mode = Mode::Branch;
        initial.assign(second, 2);
        review_v9(&initial, &mut a);
        a.reviews[0].status = Status::Interrupted;
        advance_v9(&mut initial, &c, &a, &actors, 2, 0.0).unwrap();
        assert_eq!(initial.main.as_ref().unwrap().episode.id, "parallel");
        assert_eq!(initial.ended[0].exit, ExitKind::Interrupted);
    }

    #[test]
    fn v9_active_pair_filter_no_candidates_preserve_pressure_atomic_retry() {
        let (mut c, mut a, actors) = v9_fixture();
        c.turn_pressure = 12.0;
        c.cast_weights = [0, 0, 1];
        c.facets.truncate(1);
        c.intervention.as_mut().unwrap().cooldown_turns = 0;
        let mut s = InterventionState::default();
        advance_v9(&mut s, &c, &a, &actors, 1, 0.0).unwrap();
        review_v9(&s, &mut a);
        let before = s.clone();
        advance_v9(&mut s, &c, &a, &actors, 2, 0.0).unwrap();
        assert_eq!(s.history.len(), 1);
        assert_eq!(s.pressure, 12.0);
        let mut retry = before.clone();
        advance_v9(&mut retry, &c, &a, &actors, 2, 0.0).unwrap();
        assert_eq!(retry, s);
        a.reviews[0].status = Status::Completed;
        assert!(advance_v9(&mut s, &c, &a, &actors, 3, 0.0).is_err());
        assert_eq!(s, retry);
        a.reviews[0].status = Status::Pending;
        for mode in &mut a.modes {
            mode.available = false;
            mode.exclusion_reason = Some("actual boundary".into());
        }
        advance_v9(&mut s, &c, &a, &actors, 3, 0.0).unwrap();
        assert_eq!(s.pressure, 24.0);
    }

    #[test]
    fn v9_metrics_schema_readiness_and_long_waiting_do_not_expire() {
        assert!(serde_json::from_value::<Metrics>(serde_json::json!({"expression":"mixed","persona_facets":"mostly_repeating","interaction_topology":"mostly_repeating","scene_focus":"mostly_repeating"})).is_err());
        let (mut c, mut a, actors) = v9_fixture();
        c.turn_pressure = 12.0;
        let mut s = InterventionState::default();
        advance_v9(&mut s, &c, &a, &actors, 1, 0.0).unwrap();
        review_v9(&s, &mut a);
        a.reviews[0].status = Status::Waiting;
        a.reviews[0].established_interaction = "waiting for player's choice".into();
        a.reviews[0].evidence[0].realized = true;
        a.reviews[0].evidence[0].turn = Some(1);
        a.metrics = Some(all_repeating());
        a.block_new_reason = Some("do not add another interaction".into());
        advance_v9(&mut s, &c, &a, &actors, 100, 10000.0).unwrap();
        assert_eq!(s.main.as_ref().unwrap().episode.status, Status::Waiting);
        let before = s.clone();
        a.metrics = None;
        assert!(advance_v9(&mut s, &c, &a, &actors, 101, 0.0).is_err());
        assert_eq!(s, before);
    }
    fn fixture() -> (DramaConfig, Assessment, Vec<String>) {
        let actors: Vec<String> = ["a", "b", "c"].into_iter().map(String::from).collect();
        let config = DramaConfig {
            intervention: None,
            enabled: true,
            facets: (0..3)
                .map(|n| Facet {
                    id: format!("f{n}"),
                    characters: actors.clone(),
                    description: "a desire".into(),
                    source: "guide".into(),
                    boundary: "facts first".into(),
                })
                .collect(),
            turn_pressure: 1.0,
            minute_cap: 30.0,
            minutes_per_pressure: 5.0,
            probability_divisor: 10.0,
            max_probability: 1.0,
            history_window: 8,
            cast_weights: [1, 2, 1],
        };
        let assessment = Assessment {
            review: None,
            eligibility: actors
                .iter()
                .map(|a| Eligibility {
                    actor: a.clone(),
                    available: true,
                    perception_basis: "present".into(),
                    exclusions: vec![],
                })
                .collect(),
            block_new_reason: None,
        };
        (config, assessment, actors)
    }
    fn run(
        s: &mut DramaState,
        c: &DramaConfig,
        a: &Assessment,
        actors: &[String],
        seed: &str,
        turn: usize,
        minutes: f64,
    ) -> Result<()> {
        s.advance(
            c,
            a,
            actors,
            "player",
            seed,
            turn,
            "2026-09-06T08:00:00+09:00",
            minutes,
        )
    }
    #[test]
    fn deterministic_draws_unique_actors_and_independent_facets() {
        let (mut c, a, actors) = fixture();
        c.turn_pressure = 10.0;
        let mut counts = [0; 3];
        for n in 0..400 {
            let seed = n.to_string();
            let mut s = DramaState::default();
            run(&mut s, &c, &a, &actors, &seed, 1, 0.0).unwrap();
            let mut retry = DramaState::default();
            run(&mut retry, &c, &a, &actors, &seed, 1, 0.0).unwrap();
            assert_eq!(s, retry);
            let picks = &s.current.as_ref().unwrap().selections;
            counts[picks.len() - 1] += 1;
            assert_eq!(
                picks.len(),
                picks
                    .iter()
                    .map(|p| &p.actor)
                    .collect::<BTreeSet<_>>()
                    .len()
            );
            for pick in picks {
                let mut single = a.clone();
                for e in &mut single.eligibility {
                    e.available = e.actor == pick.actor;
                }
                let mut one = DramaState::default();
                run(&mut one, &c, &single, &actors, &seed, 1, 0.0).unwrap();
                assert_eq!(one.current.unwrap().selections[0].facet.id, pick.facet.id);
            }
        }
        assert!(counts[1] > counts[0] && counts[1] > counts[2]);
        assert!(counts.iter().all(|n| *n > 50));
    }
    #[test]
    fn pressure_accumulates_without_candidates_and_caps_time() {
        let (c, mut a, actors) = fixture();
        for e in &mut a.eligibility {
            e.available = false;
        }
        let mut s = DramaState::default();
        run(&mut s, &c, &a, &actors, "s", 1, 1440.0).unwrap();
        assert_eq!(s.pressure, 7.0);
        assert!(s.current.is_none());
        run(&mut s, &c, &a, &actors, "s2", 2, 0.0).unwrap();
        assert_eq!(s.pressure, 8.0);
    }
    #[test]
    fn exclusions_and_unknown_characters_are_validated_atomically() {
        let (mut c, mut a, actors) = fixture();
        c.turn_pressure = 10.0;
        a.eligibility[0].exclusions.push(Exclusion {
            facet_id: "not-real".into(),
            reason: "no".into(),
        });
        let mut s = DramaState::default();
        assert!(run(&mut s, &c, &a, &actors, "s", 1, 0.0).is_err());
        assert_eq!(s, DramaState::default());
        a.eligibility[0].exclusions.clear();
        for e in &mut a.eligibility {
            e.exclusions = vec![Exclusion {
                facet_id: "f0".into(),
                reason: "explicit incompatibility".into(),
            }];
        }
        run(&mut s, &c, &a, &actors, "s", 1, 0.0).unwrap();
        assert!(
            s.current
                .unwrap()
                .selections
                .iter()
                .all(|p| p.facet.id != "f0")
        );
    }
    fn review(s: &DramaState, status: Status, realized: bool) -> Review {
        let e = s.current.as_ref().unwrap();
        Review {
            episode_id: e.id.clone(),
            status,
            evidence: e
                .selections
                .iter()
                .map(|p| Evidence {
                    actor: p.actor.clone(),
                    facet_id: p.facet.id.clone(),
                    realized,
                    turn: realized.then_some(1),
                    observation: "committed result or unused".into(),
                })
                .collect(),
            established_interaction: "waiting for the player".into(),
            reason: "actual evidence".into(),
        }
    }
    #[test]
    fn waiting_has_no_timeout_and_terminal_turn_cannot_redraw() {
        let (mut c, mut a, actors) = fixture();
        c.turn_pressure = 10.0;
        let mut s = DramaState::default();
        run(&mut s, &c, &a, &actors, "s", 1, 0.0).unwrap();
        a.review = Some(review(&s, Status::Waiting, true));
        run(&mut s, &c, &a, &actors, "s2", 2, 100_000.0).unwrap();
        let id = s.current.as_ref().unwrap().id.clone();
        run(&mut s, &c, &a, &actors, "s100", 100, 100_000.0).unwrap();
        assert_eq!(s.current.as_ref().unwrap().id, id);
        assert_eq!(s.pressure, 0.0);
        a.review = Some(review(&s, Status::Interrupted, true));
        run(&mut s, &c, &a, &actors, "s101", 101, 100_000.0).unwrap();
        assert!(s.current.is_none());
        assert_eq!(s.ended.len(), 1);
        assert_eq!(s.history.len(), 1);
    }
    #[test]
    fn pending_cannot_complete_without_performance() {
        let (mut c, mut a, actors) = fixture();
        c.turn_pressure = 10.0;
        let mut s = DramaState::default();
        run(&mut s, &c, &a, &actors, "s", 1, 0.0).unwrap();
        a.review = Some(review(&s, Status::Completed, false));
        let before = s.clone();
        assert!(run(&mut s, &c, &a, &actors, "s2", 2, 0.0).is_err());
        assert_eq!(s, before);
        a.review = Some(review(&s, Status::Completed, true));
        run(&mut s, &c, &a, &actors, "s2", 2, 0.0).unwrap();
        assert!(s.current.is_none());
    }
    #[test]
    fn duplicate_per_turn_evidence_gets_actionable_error() {
        let (mut c, mut a, actors) = fixture();
        c.turn_pressure = 10.0;
        let mut s = DramaState::default();
        run(&mut s, &c, &a, &actors, "s", 1, 0.0).unwrap();
        let mut duplicated = review(&s, Status::Active, true);
        duplicated.evidence.push(duplicated.evidence[0].clone());
        a.review = Some(duplicated);

        let error = run(&mut s, &c, &a, &actors, "s2", 2, 0.0).unwrap_err();
        assert!(
            error
                .to_string()
                .contains("exactly one cumulative item per current selected actor/facet pair")
        );
    }
    #[test]
    fn explicit_block_and_repeat_weights() {
        assert_eq!(repetition_weight(0), 1000);
        assert_eq!(repetition_weight(1), 500);
        assert_eq!(repetition_weight(8), 111);
        let (mut c, mut a, actors) = fixture();
        c.turn_pressure = 10.0;
        a.block_new_reason = Some("explicit refusal".into());
        let mut s = DramaState::default();
        run(&mut s, &c, &a, &actors, "s", 1, 0.0).unwrap();
        assert!(s.current.is_none());
        assert_eq!(s.pressure, 0.0);
    }
    #[test]
    fn catalog_and_legacy_state() {
        let prompts =
            crate::prompt_config::PromptConfig::load(std::path::Path::new("prompts.toml")).unwrap();
        let c = prompts.drama_designer.unwrap();
        assert_eq!(c.facets.len(), 31);
        let mut raw = serde_json::to_value(crate::activities::ActivityState::default()).unwrap();
        raw.as_object_mut().unwrap().remove("drama");
        let state: crate::activities::ActivityState = serde_json::from_value(raw).unwrap();
        assert!(state.drama.is_none());
    }
}
