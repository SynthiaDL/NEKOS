use std::borrow::Cow;

use super::{
    BTreeMap, BTreeSet, Candidate, ConfigChecked, DeparturePermission, Direction, DirectionCore,
    DramaAdvanceContext, DramaConfig, DramaState, DramaTrace, Facet, Result, Selection, Status,
    invalid, pick, roll_f64,
    trace::{CastDraw, CastingTrace},
};

fn direction_id(seed: &str) -> String {
    format!("drama-{:016x}", xxhash_rust::xxh3::xxh3_64(seed.as_bytes()))
}

impl DramaState {
    pub(super) fn draw_pool(
        &self,
        config: &DramaConfig<ConfigChecked>,
        eligibility: &[Candidate],
        player: &str,
    ) -> BTreeMap<String, Vec<Facet>> {
        let mut pool = eligible_pool(config, eligibility, player);
        if self.strongly_coupled() {
            let allowed = &config
                .intervention()
                .activity_coupling
                .strong_coupling_allowed_facets;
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

    pub(super) fn recent_facet_appearances(
        &self,
        window: usize,
        facet: &Facet,
        actor: &str,
    ) -> u64 {
        let shared = facet.characters.len() > 1;
        u64::try_from(
            self.appearances
                .iter()
                .rev()
                .take(window)
                .filter(|b| {
                    b.facets
                        .iter()
                        .any(|x| x.facet_id == facet.id && (shared || x.actor == actor))
                })
                .count(),
        )
        .unwrap_or(u64::MAX)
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
                        let appeared = self.recent_facet_appearances(
                            d.appearance_window,
                            f,
                            &e.facts().actor,
                        );
                        (
                            f.id.clone(),
                            (1000 / 1u64.saturating_add(appeared.saturating_mul(d.appearance_penalty)))
                                .max(1),
                        )
                    })
                    .collect();
                (e.facts().actor.clone(), weights)
            })
            .collect()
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
        let excluded: BTreeSet<_> = e.exclusions().iter().collect();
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

pub(super) struct CastSlot {
    pub(super) actor: String,
    pub(super) facet: Facet,
}

#[allow(clippy::too_many_arguments)]
pub(super) fn sample_cast(
    config: &DramaConfig<ConfigChecked>,
    mut pool: BTreeMap<String, Vec<Facet>>,
    overrides: &BTreeMap<String, BTreeMap<String, u64>>,
    seed: &str,
    remaining_slots: usize,
) -> Option<(Vec<CastSlot>, CastingTrace)> {
    if pool.is_empty() || remaining_slots == 0 {
        return None;
    }
    let (size, size_roll) = pick(
        seed,
        "cast_size",
        &config.cast_size_weights().as_array().map(u64::from),
    );
    let size = (size + 1).min(pool.len()).min(remaining_slots);
    let mut slots = Vec::new();
    let mut draws = Vec::new();
    for slot in 0..size {
        let actors: Vec<_> = pool.keys().cloned().collect();
        let weights = vec![1000; actors.len()];
        let (index, actor_roll) = pick(seed, &format!("actor-{slot}"), &weights);
        let actor = actors[index].clone();
        let mut facets = pool.remove(&actor).unwrap();
        facets.sort_by(|a, b| a.id.cmp(&b.id));
        let weights_f: Vec<_> = facets.iter().map(|f| overrides[&actor][&f.id]).collect();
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
        slots.push(CastSlot {
            actor,
            facet: facets.swap_remove(index),
        });
    }
    Some((
        slots,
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
        allow_comedy: bool,
    ) -> Result<Option<crate::components::planning::creative::FacetComedyDraws>> {
        let DramaAdvanceContext {
            config,
            committed_foreground,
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
        let roll = roll_f64(seed, "trigger");
        trace.probability = probability;
        trace.roll = Some(roll);
        // Filter active actor/facet pairs without reweighting by other selected facets.
        let mut eligibility = candidates.to_vec();
        for e in &mut eligibility {
            // Not ready to turn from what she is doing: others may still approach her.
            if !leave.get(&e.facts().actor).is_some_and(|l| l.turn_away) {
                e.restrict_initiation();
            }
        }
        self.exclude_effective_facets(&mut eligibility, turn);
        trace.filtered_eligibility = Some(eligibility.iter().map(Candidate::projection).collect());
        if roll < probability {
            let overrides = self.diversity_weights(config, &eligibility);
            trace.diversity_weights = Some(overrides);
            let pool = self.draw_pool(config, &eligibility, player);
            if let Some((slots, casting)) = sample_cast(
                config,
                pool,
                trace.diversity_weights.as_ref().unwrap(),
                seed,
                self.allocation_budget(config).remaining(),
            ) {
                trace.casting = Some(casting);
                trace.counterpart_selection =
                    Some(config.intervention().counterpart_selection.clone());
                let mut prepared_slots = Vec::new();
                let mut kept_in_scene = Vec::new();
                for s in slots {
                    // Not ready to walk away from her scene: only others in it.
                    let scene = self
                        .activities
                        .scene_of(&s.actor)
                        .filter(|_| !leave.get(&s.actor).is_some_and(|l| l.leave_scene));
                    let mut local = Cow::Borrowed(eligibility.as_slice());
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
                    let scene_participants = scene.map(|sc| sc.participants.as_slice());
                    let busy = self.partner_weights(config, &local, at, &s.actor, player);
                    let Some(realization) =
                        crate::components::planning::drama::realization::prepare_slot(
                            config.counterpart_selection(),
                            &s.facet,
                            &s.actor,
                            &local,
                            player,
                            seed,
                            &busy,
                            scene_participants,
                        )
                    else {
                        kept_in_scene.push(s.actor);
                        continue;
                    };
                    trace
                        .counterpart_weights
                        .push(super::realization::weights_trace(
                            config.counterpart_selection(),
                            &s.actor,
                            player,
                            &realization,
                            &busy,
                        ));
                    let comedy_eligible = s.facet.comedy_eligible;
                    prepared_slots.push(super::PendingOrdinarySlot {
                        actor: s.actor,
                        facet: s.facet.into(),
                        comedy_eligible,
                        realization,
                        stays_in: scene.map(|sc| sc.matter.clone()),
                    });
                }
                trace.kept_in_scene = Some(kept_in_scene);
                if prepared_slots.is_empty() {
                    trace.skip = Some("no cast actor has a legal counterpart in her scene".into());
                    return Ok(None);
                }
                let characterizations = config.characterizations();
                let has_candidates = characterizations
                    .offered(committed_foreground, player)
                    .into_iter()
                    .any(|c| {
                        prepared_slots.iter().any(|slot| {
                            c.actor == slot.actor
                                && c.facet_id == slot.facet.id
                                && slot
                                    .realization
                                    .options
                                    .iter()
                                    .flatten()
                                    .any(|cp| cp.name() == &c.counterpart)
                        })
                    });
                if has_candidates {
                    self.pending_ordinary_draw = Some(super::PendingOrdinaryDraw {
                        seed: seed.to_owned(),
                        turn,
                        at: at.into(),
                        allow_comedy,
                        slots: prepared_slots,
                        eligibility: eligibility.iter().map(Candidate::projection).collect(),
                    });
                } else {
                    let comedy = allow_comedy
                        .then(|| prepare_slot_comedy_draws(config, seed, &prepared_slots));
                    let selections: Vec<Selection> = prepared_slots
                        .into_iter()
                        .map(|slot| {
                            let realization = if comedy_unlocks_slot(
                                comedy.as_ref(),
                                &slot.actor,
                                &slot.facet.id,
                                &slot.realization.target,
                                false,
                            ) {
                                super::realization::Realization {
                                    scale: slot.realization.scale,
                                    relationship: super::realization::Relationship::Solo,
                                }
                            } else {
                                let (index, _) = pick(
                                    seed,
                                    &format!("counterpart-{}", slot.actor),
                                    &slot.realization.weights,
                                );
                                slot.realization.into_realization(index)
                            };
                            Selection {
                                characterization: None,
                                actor: slot.actor,
                                facet: slot.facet,
                                realization,
                                stays_in: slot.stays_in,
                            }
                        })
                        .collect();
                    trace.realizations = Some(selections.clone());
                    if characterizations.enabled {
                        trace.characterizations = Some(Vec::new());
                    }
                    let direction = Direction {
                        core: DirectionCore {
                            id: direction_id(seed),
                            selections,
                            created_turn: turn,
                            created_at: at.into(),
                            status: Status::Pending,
                            evidence: vec![],
                            reason: String::new(),
                        },
                        opening: None,
                    };
                    self.prepare_allocation(direction, &eligibility, config, turn)?
                        .install();
                    return Ok(comedy);
                }
            }
        }
        Ok(None)
    }
}

fn prepare_slot_comedy_draws(
    config: &DramaConfig<ConfigChecked>,
    seed: &str,
    slots: &[super::PendingOrdinarySlot],
) -> crate::components::planning::creative::FacetComedyDraws {
    let items: Vec<_> = slots
        .iter()
        .map(|s| (s.actor.as_str(), s.facet.id.as_str(), s.comedy_eligible))
        .collect();
    crate::components::planning::creative::FacetComedyDraws::prepare_eligible(
        &config.event_designer().facet_comedy,
        seed,
        &items,
    )
}

fn comedy_unlocks_slot(
    comedy: Option<&crate::components::planning::creative::FacetComedyDraws>,
    actor: &str,
    facet_id: &str,
    target: &super::realization::Target,
    has_characterization: bool,
) -> bool {
    !has_characterization
        && matches!(
            target,
            super::realization::Target::SceneParticipant | super::realization::Target::SceneNpc
        )
        && comedy.is_some_and(|c| c.includes_actor_facet(actor, facet_id))
}

impl DramaState {
    pub(crate) fn resolve_pending_ordinary_draw(
        &mut self,
        config: &DramaConfig<super::ConfigChecked>,
        verdicts: &[String],
    ) -> Result<(
        String,
        Option<crate::components::planning::creative::FacetComedyDraws>,
    )> {
        let pending = self
            .pending_ordinary_draw
            .take()
            .ok_or_else(|| invalid("no pending ordinary draw to resolve"))?;
        let comedy = pending
            .allow_comedy
            .then(|| prepare_slot_comedy_draws(config, &pending.seed, &pending.slots));
        let mut selections = Vec::with_capacity(pending.slots.len());
        let mut draw_traces = Vec::with_capacity(pending.slots.len());
        for slot in &pending.slots {
            let (chosen_index, chosen, draw_trace) = config.characterizations().resolve_slot(
                &slot.actor,
                &slot.facet.id,
                &slot.realization.options,
                &slot.realization.weights,
                verdicts,
                &pending.seed,
            );
            let realization = if comedy_unlocks_slot(
                comedy.as_ref(),
                &slot.actor,
                &slot.facet.id,
                &slot.realization.target,
                chosen.is_some(),
            ) {
                super::realization::Realization {
                    scale: slot.realization.scale,
                    relationship: super::realization::Relationship::Solo,
                }
            } else {
                slot.realization.clone().into_realization(chosen_index)
            };
            draw_traces.push(draw_trace);
            selections.push(Selection {
                characterization: chosen,
                actor: slot.actor.clone(),
                facet: slot.facet.clone(),
                realization,
                stays_in: slot.stays_in.clone(),
            });
        }
        let direction_id = direction_id(&pending.seed);
        let direction = Direction {
            core: DirectionCore {
                id: direction_id.clone(),
                selections: selections.clone(),
                created_turn: pending.turn,
                created_at: pending.at.clone(),
                status: Status::Pending,
                evidence: vec![],
                reason: String::new(),
            },
            opening: None,
        };
        let allocation = match self.prepare_allocation_from_eligibility(
            direction,
            pending.eligibility.clone(),
            config,
            pending.turn,
        ) {
            Ok(allocation) => allocation,
            Err(err) => {
                self.pending_ordinary_draw = Some(pending);
                return Err(err);
            }
        };
        allocation.install();
        if let Some(trace) = self.last_trace.as_mut() {
            if comedy.as_ref().is_some_and(|draws| draws.requested) {
                trace["plot"] = serde_json::to_value(super::advance::Plot::FacetComedy)?;
            }
            trace["characterizations"] = serde_json::to_value(&draw_traces)?;
            trace["realizations"] = serde_json::to_value(&selections)?;
            trace["pressure_after"] = serde_json::json!(self.pressure);
            trace["cooldown_after"] = serde_json::json!(self.cooldown_remaining);
        }
        Ok((direction_id, comedy))
    }
}
