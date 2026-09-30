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
                if r.reason.trim().is_empty()
                    || r.evidence.len() != e.selections.len()
                    || e.selections.iter().any(|s| {
                        r.evidence
                            .iter()
                            .filter(|x| x.actor == s.actor && x.facet_id == s.facet.id)
                            .count()
                            != 1
                    })
                    || r.evidence.iter().any(|x| {
                        x.observation.trim().is_empty()
                            || x.turn.is_some_and(|t| t < e.created_turn || t >= turn)
                            || (x.realized && x.turn.is_none())
                    })
                {
                    return Err(invalid(
                        "review needs per-facet evidence from committed turns",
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
    fn fixture() -> (DramaConfig, Assessment, Vec<String>) {
        let actors: Vec<String> = ["a", "b", "c"].into_iter().map(String::from).collect();
        let config = DramaConfig {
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
