use std::borrow::Cow;

use super::{
    BTreeMap, BTreeSet, Candidate, ConfigChecked, DeparturePermission, Digest, Direction,
    DirectionCore, DramaAdvanceContext, DramaConfig, DramaState, DramaTrace, Facet, Result, Rng,
    SeedableRng, Selection, Sha256, Status, StdRng, invalid, pick, repetition_weight,
    trace::{CastDraw, CastingTrace},
};

impl DramaState {
    pub(super) fn draw_pool(
        &self,
        config: &DramaConfig<ConfigChecked>,
        eligibility: &[Candidate],
        player: &str,
    ) -> BTreeMap<String, Vec<Facet>> {
        let mut pool = eligible_pool(config, eligibility, player);
        if self.strongly_coupled() {
            let allowed = &config.intervention().activity_coupling.verbal_facets;
            for facets in pool.values_mut() {
                facets.retain(|f| allowed.contains(&f.id));
                for facet in facets.iter_mut() {
                    facet.profiles.retain(|p| {
                        p.scale == crate::components::planning::drama::realization::Scale::SingleBeat
                    });
                }
            }
            // Recheck with the real actor: required targets may vanish after scale filtering.
            pool.retain(|actor, facets| {
                facets.retain(|f| {
                    !crate::components::planning::drama::realization::legal_profiles(
                        f,
                        actor,
                        eligibility,
                        player,
                    )
                    .is_empty()
                });
                !facets.is_empty()
            });
        }
        pool
    }

    pub(super) fn diversity_weights(
        &self,
        config: &DramaConfig<ConfigChecked>,
        eligibility: &[Candidate],
    ) -> BTreeMap<String, BTreeMap<String, u64>> {
        let d = &config.intervention().diversity;
        eligibility
            .iter()
            .map(|e| {
                let weights = config
                    .facets()
                    .iter()
                    .filter(|f| f.characters.contains(&e.facts().actor))
                    .map(|f| {
                        let count = self
                            .facet_history
                            .get(&e.facts().actor)
                            .into_iter()
                            .flatten()
                            .rev()
                            .take(*config.facet_history_window())
                            .filter(|id| **id == f.id)
                            .count();
                        let misses = self
                            .missed_facets
                            .get(&e.facts().actor)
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
                                    .any(|x| x.actor == e.facts().actor && x.facet_id == f.id)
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
                (e.facts().actor.clone(), weights)
            })
            .collect()
    }

    pub(super) fn record_misses(
        &mut self,
        selections: &[Selection],
        eligibility: &[Candidate],
        config: &DramaConfig<ConfigChecked>,
    ) {
        for s in selections {
            let e = eligibility
                .iter()
                .find(|e| e.facts().actor == s.actor)
                .unwrap();
            let h = self.missed_facets.entry(s.actor.clone()).or_default();
            for f in config.facets().iter().filter(|f| {
                f.characters.contains(&s.actor)
                    && !e.exclusions().iter().any(|x| x.facet_id == f.id)
                    && !crate::components::planning::drama::realization::legal_profiles(
                        f,
                        &s.actor,
                        eligibility,
                        "",
                    )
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
    config: &DramaConfig<ConfigChecked>,
    eligibility: &[Candidate],
    player: &str,
) -> BTreeMap<String, Vec<Facet>> {
    let mut pool = BTreeMap::new();
    for e in eligibility {
        if !e.can_initiate() {
            continue;
        }
        let excluded: BTreeSet<_> = e.exclusions().iter().map(|x| &x.facet_id).collect();
        let facets: Vec<_> = config
            .facets()
            .iter()
            .filter(|f| {
                f.characters.contains(&e.facts().actor)
                    && !excluded.contains(&f.id)
                    && !crate::components::planning::drama::realization::legal_profiles(
                        f,
                        &e.facts().actor,
                        eligibility,
                        player,
                    )
                    .is_empty()
            })
            .cloned()
            .collect();
        if !facets.is_empty() {
            pool.insert(e.facts().actor.clone(), facets);
        }
    }
    pool
}

#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
pub(super) fn sample_cast(
    config: &DramaConfig<ConfigChecked>,
    mut pool: BTreeMap<String, Vec<Facet>>,
    history: &[Vec<String>],
    facet_history: &BTreeMap<String, Vec<String>>,
    overrides: &BTreeMap<String, BTreeMap<String, u64>>,
    repeating_actors: &BTreeSet<String>,
    seed: &str,
    turn: usize,
    at: &str,
    remaining_slots: usize,
) -> Option<(DirectionCore, CastingTrace)> {
    if pool.is_empty() || remaining_slots == 0 {
        return None;
    }
    let (size, size_roll) = pick(
        seed,
        "cast_size",
        &config.cast_size_weights().map(u64::from),
    );
    let size = (size + 1).min(pool.len()).min(remaining_slots);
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
                        .take(*config.actor_history_window())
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
                        .take(*config.facet_history_window())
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
            facet: facets.swap_remove(index),
            realization: crate::components::planning::drama::realization::Realization {
                scale: crate::components::planning::drama::realization::Scale::SingleBeat,
                relationship: crate::components::planning::drama::realization::Relationship::Solo,
            },
        });
    }
    let episode = DirectionCore {
        id: format!("drama-{:x}", Sha256::digest(seed)),
        selections,
        created_turn: turn,
        created_at: at.into(),
        status: Status::Pending,
        evidence: vec![],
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

impl DramaState {
    pub(super) fn draw_ordinary(
        &mut self,
        ctx: &DramaAdvanceContext<'_>,
        candidates: &[Candidate],
        leave: &BTreeMap<String, DeparturePermission>,
        trace: &mut DramaTrace,
        increment: f64,
    ) -> Result<()> {
        let DramaAdvanceContext {
            config,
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
        let probability = (self.pressure / *config.probability_divisor()).min(1.0);
        let mut rng = StdRng::from_seed(Sha256::digest(format!("{seed}\ntrigger")).into());
        let roll: f64 = rng.random();
        trace.probability = probability;
        trace.roll = Some(roll);
        // Filter active actor/facet pairs without reweighting by other selected facets.
        let mut eligibility = candidates.to_vec();
        for e in &mut eligibility {
            if trace.protected_actors.contains(&e.facts().actor)
                || self.topology.omitted().contains(&e.facts().actor)
            {
                e.exclude();
            }
            // Not ready to turn from what she is doing: others may still approach her.
            if !leave.get(&e.facts().actor).is_some_and(|l| l.turn_away) {
                e.restrict_initiation();
            }
        }
        self.exclude_effective_facets(&mut eligibility, turn, "already in an effective direction");
        trace.filtered_eligibility = Some(eligibility.iter().map(Candidate::projection).collect());
        if roll < probability {
            let overrides = self.diversity_weights(config, &eligibility);
            trace.diversity_weights = Some(overrides);
            let pool = self.draw_pool(config, &eligibility, player);
            if let Some((mut episode, casting)) = sample_cast(
                config,
                pool,
                &self.cast_history,
                &self.facet_history,
                trace.diversity_weights.as_ref().unwrap(),
                &trace.repeating_actors,
                seed,
                turn,
                at,
                self.allocation_budget(config).remaining(),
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
                trace.realizations = Some(episode.selections.clone());
                let direction = Direction {
                    core: episode,
                    topology_allocation: false,
                    opening: None,
                };
                self.prepare_allocation(direction, &eligibility, config, turn)?
                    .install();
            }
        }
        Ok(())
    }
}

impl DramaState {
    fn realize_selections(
        &self,
        ctx: &DramaAdvanceContext<'_>,
        eligibility: &[Candidate],
        leave: &BTreeMap<String, DeparturePermission>,
        selections: &mut Vec<Selection>,
    ) -> Vec<String> {
        let DramaAdvanceContext {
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
            let mut local = Cow::Borrowed(eligibility);
            if let Some(scene) = scene {
                for (index, e) in eligibility.iter().enumerate() {
                    if !scene.participants.contains(&e.facts().actor)
                        && e.facts().actor != s.actor
                        && (e.can_initiate() || e.present())
                    {
                        let e = &mut local.to_mut()[index];
                        e.exclude();
                    }
                }
            }
            if crate::components::planning::drama::realization::legal_profiles(
                &s.facet, &s.actor, &local, player,
            )
            .is_empty()
            {
                kept_in_scene.push(s.actor.clone());
                return false;
            }
            let busy = self.partner_weights(config, &local, at, &s.actor);
            s.realization = crate::components::planning::drama::realization::sample_weighted(
                &s.facet, &s.actor, &local, player, seed, &busy,
            );
            if let Some(scene) = scene {
                // A player target outside her scene would also mean leaving it.
                if s.realization
                    .counterpart()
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
