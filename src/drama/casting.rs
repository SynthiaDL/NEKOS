use super::trace::{CastDraw, CastingTrace};
use super::{
    AdvanceCtx, BTreeMap, BTreeSet, Digest, Direction, DramaConfig, DramaTrace, Eligibility,
    Episode, Exclusion, Facet, InterventionAssessment, InterventionState, Leave, Result, Rng,
    SeedableRng, Selection, Sha256, Status, StdRng, invalid, pick, repetition_weight,
};

impl InterventionState {
    pub(super) fn draw_pool(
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

    pub(super) fn diversity_weights(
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

    pub(super) fn record_misses(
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
}

pub(super) fn eligible_pool(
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

#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
pub(super) fn sample_cast(
    config: &DramaConfig,
    mut pool: BTreeMap<String, Vec<Facet>>,
    history: &[Vec<String>],
    facet_history: &BTreeMap<String, Vec<String>>,
    overrides: &BTreeMap<String, BTreeMap<String, u64>>,
    repeating_actors: &BTreeSet<String>,
    seed: &str,
    turn: usize,
    at: &str,
) -> Option<(Episode, CastingTrace)> {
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
        draws.push(CastDraw {
            actors,
            actor_weights: weights,
            actor_roll,
            actor: actor.clone(),
            facets: facets.iter().map(|f| f.id.clone()).collect(),
            facet_weights: weights_f,
            facet_roll,
        });
        selections.push(Selection {
            characterization: None,
            stays_in: None,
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
        CastingTrace {
            cast_size_roll: size_roll,
            draws,
        },
    ))
}

impl InterventionState {
    pub(super) fn draw_ordinary(
        &mut self,
        ctx: &AdvanceCtx<'_>,
        a: &InterventionAssessment,
        leave: &BTreeMap<String, Leave>,
        trace: &mut DramaTrace,
        increment: f64,
    ) -> Result<()> {
        let AdvanceCtx {
            config,
            characters,
            player,
            seed,
            turn,
            at,
            ..
        } = *ctx;
        self.pressure += increment;
        if !self.pressure.is_finite() {
            return Err(invalid("pressure overflow"));
        }
        trace.increment = increment;
        let probability = (self.pressure / config.probability_divisor).min(1.0);
        let mut rng = StdRng::from_seed(Sha256::digest(format!("{seed}\ntrigger")).into());
        let roll: f64 = rng.random();
        trace.probability = probability;
        trace.roll = Some(roll);
        // Filter active actor/facet pairs without reweighting by other selected facets.
        let mut eligibility = a.eligibility.clone();
        for e in &mut eligibility {
            if trace.protected_actors.contains(&e.actor)
                || self.topology.omitted().contains(&e.actor)
            {
                e.available = false;
                e.present = false;
            }
            // Not ready to turn from what she is doing: others may still approach her.
            if !leave.get(&e.actor).is_some_and(|l| l.turn_away) {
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
        trace.filtered_eligibility = Some(eligibility.clone());
        if roll < probability {
            let overrides = self.diversity_weights(config, &eligibility);
            trace.diversity_weights = Some(overrides.clone());
            let pool = self.draw_pool(config, &eligibility, characters, player)?;
            if let Some((mut episode, casting)) = sample_cast(
                config,
                pool,
                &self.history,
                &self.facet_history,
                &overrides,
                &trace.repeating_actors,
                seed,
                turn,
                at,
            ) {
                trace.casting = Some(casting);
                trace.kept_in_scene = Some(self.realize_selections(
                    ctx,
                    &eligibility,
                    leave,
                    &mut episode.selections,
                ));
                if episode.selections.is_empty() {
                    trace.skip = Some("no cast actor has a legal counterpart in her scene".into());
                    return Ok(());
                }
                trace.characterizations = Some(config.characterizations.assign_traced(
                    &mut episode.selections,
                    &a.characterizations,
                    seed,
                ));
                trace.realizations = Some(episode.selections.clone());
                let direction = Direction {
                    episode,
                    topology_allocation: false,
                    opening: None,
                };
                self.stage_allocation(direction, eligibility, config, turn);
            }
        }
        Ok(())
    }
}

impl InterventionState {
    fn realize_selections(
        &self,
        ctx: &AdvanceCtx<'_>,
        eligibility: &[Eligibility],
        leave: &BTreeMap<String, Leave>,
        selections: &mut Vec<Selection>,
    ) -> Vec<String> {
        let AdvanceCtx {
            config,
            player,
            seed,
            at,
            ..
        } = *ctx;
        let mut kept_in_scene = Vec::new();
        selections.retain_mut(|s| {
            // Not ready to walk away from her scene: only others in it.
            let scene = self
                .topology
                .scene_of(&s.actor)
                .filter(|_| !leave.get(&s.actor).is_some_and(|l| l.leave_scene));
            let local: Vec<_> = eligibility
                .iter()
                .cloned()
                .map(|mut e| {
                    if let Some(scene) = scene
                        && !scene.participants.contains(&e.actor)
                        && e.actor != s.actor
                    {
                        e.available = false;
                        e.present = false;
                    }
                    e
                })
                .collect();
            if crate::drama_realization::legal_profiles(&s.facet, &s.actor, &local, player)
                .is_empty()
            {
                kept_in_scene.push(s.actor.clone());
                return false;
            }
            let busy = self.partner_weights(config, &local, at, &s.actor);
            s.realization = crate::drama_realization::sample_weighted(
                &s.facet, &s.actor, &local, player, seed, &busy,
            );
            if let Some(scene) = scene {
                // A player target outside her scene would also mean leaving it.
                if s.realization
                    .counterpart
                    .as_ref()
                    .is_some_and(|c| !scene.participants.contains(c))
                {
                    kept_in_scene.push(s.actor.clone());
                    return false;
                }
                s.stays_in = Some(scene.matter.clone());
            }
            true
        });
        kept_in_scene
    }
}
