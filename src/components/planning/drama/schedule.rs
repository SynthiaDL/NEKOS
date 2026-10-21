use super::{
    BTreeMap, BTreeSet, ConfigChecked, DeparturePermission, Digest, Direction, DirectionCore,
    DramaAdvanceContext, DramaConfig, DramaState, DramaTrace, Eligibility, Exclusion, Facet,
    InterventionAssessment, Result, Selection, Sha256, Status, pick,
};
use crate::components::planning::drama::topology::Adjustment;
use crate::components::planning::drama::topology::AdjustmentAction;
use crate::components::planning::drama::topology::Key;
use crate::components::planning::drama::topology::Kind;

impl DramaState {
    /// Minutes the activity started at `since` had run at the previous draw and now.
    pub(super) fn activity_minutes(
        &self,
        since: Option<&crate::components::planning::drama::topology::ActivityStart>,
        at: &str,
    ) -> (f64, f64) {
        let start = since.and_then(|s| s.at.as_deref());
        let elapsed = |to: &str| -> Option<f64> {
            crate::components::planning::drama::time::minutes_between(start?, to)
                .map(|m| m.max(0.0))
        };
        match (elapsed(at), self.decided_at.as_deref()) {
            (Some(now), Some(previous)) => (elapsed(previous).unwrap_or(0.0).min(now), now),
            (Some(now), None) => (0.0, now),
            // Unknown start: count only the interval since the previous draw.
            (None, Some(previous)) => (
                0.0,
                crate::components::planning::drama::time::minutes_between(previous, at)
                    .map_or(0.0, |m| m.max(0.0)),
            ),
            (None, None) => (0.0, 0.0),
        }
    }

    /// Others sharing a latest-turn dyad or group with `actor`, the player included.
    pub(super) fn activity_partners(&self, actor: &str) -> BTreeSet<String> {
        self.topology
            .current_activities()
            .filter(|s| s.participants.iter().any(|p| p == actor))
            .flat_map(|s| s.participants.iter().filter(|p| *p != actor).cloned())
            .collect()
    }

    /// What each NPC may do on her own initiative this beat: turn to someone else, judged on
    /// her most binding current dyad or group, and walk away from her scene, judged on the
    /// scene's own length. She must be able to act and be unprotected; an activity with the
    /// player holds her until it outlasts its longest plausible length; an unanswered request
    /// from a current partner holds her.
    pub(super) fn draw_departure_permissions(
        &self,
        config: &DramaConfig<ConfigChecked>,
        assessment: &InterventionAssessment,
        protected: &BTreeSet<String>,
        player: &str,
        seed: &str,
        current_time: &str,
    ) -> BTreeMap<String, DeparturePermission> {
        let time = &config.config.intervention.activity_time;
        let held = |reason: String| DeparturePermission {
            turn_away: false,
            leave_scene: false,
            reason,
        };
        assessment
            .eligibility
            .iter()
            .map(|e| {
                let actor = &e.actor;
                let roll = |label: &str, p: u32| {
                    pick(
                        seed,
                        &format!("{label}-{actor}"),
                        &[u64::from(1000 - p), u64::from(p)],
                    )
                    .0 == 1
                };
                let activities: Vec<_> = self
                    .topology
                    .current_activities()
                    .filter(|s| s.participants.iter().any(|p| p == actor))
                    .map(|s| {
                        let estimate = s.since().and_then(|x| x.estimate);
                        let (t1, t2) = self.activity_minutes(s.since(), current_time);
                        (s, estimate, t1, t2)
                    })
                    .collect();
                let partners = self.activity_partners(actor);
                let verdict = if !e.available {
                    held("cannot act on her own".into())
                } else if protected.contains(actor) {
                    held("protected".into())
                } else if let Some((_, _, _, minutes)) =
                    activities.iter().find(|(s, estimate, _, minutes)| {
                        s.participants.iter().any(|p| p == player)
                            && !time.overdue(*estimate, *minutes)
                    })
                {
                    held(format!(
                        "with the player for {minutes:.0} min, within its plausible length"
                    ))
                } else if let Some(r) = assessment
                    .pending_requests
                    .iter()
                    .find(|r| &r.to == actor && partners.contains(&r.from))
                {
                    held(format!("owes {} an answer: {}", r.from, r.request))
                } else {
                    let (turn_away, mut reason) = match activities
                        .iter()
                        .map(|(_, estimate, t1, t2)| {
                            (time.leave_permille(*estimate, *t1, *t2), *t2)
                        })
                        .min_by_key(|(p, _)| *p)
                    {
                        None => (true, "not in an activity".to_string()),
                        Some((p, minutes)) => (
                            roll("self-leave", p),
                            format!("activity running {minutes:.0} min, leave chance {p}‰"),
                        ),
                    };
                    let leave_scene = match self.topology.scene_of(actor) {
                        None => true,
                        Some(scene) => {
                            let (t1, t2) =
                                self.activity_minutes(scene.since.as_ref(), current_time);
                            let estimate = scene.since.as_ref().and_then(|x| x.estimate);
                            let p = time.leave_permille(estimate, t1, t2);
                            reason = format!(
                                "{reason}; scene \"{}\" running {t2:.0} min, leave chance {p}‰",
                                scene.matter
                            );
                            roll("scene-leave", p)
                        }
                    };
                    DeparturePermission {
                        turn_away,
                        leave_scene,
                        reason,
                    }
                };
                (actor.clone(), verdict)
            })
            .collect()
    }

    /// Per-mille counterpart weights for NPCs who are busy: unable to act (asleep) gets the
    /// floor; one in assessment dyad or group is approached as readily as her activity would have
    /// ended by now, and, by someone from outside her scene, as her scene would have.
    /// Free NPCs and the player are absent and keep full weight (1000).
    pub(super) fn partner_weights(
        &self,
        config: &DramaConfig<ConfigChecked>,
        eligibility: &[Eligibility],
        at: &str,
        approacher: &str,
    ) -> BTreeMap<String, u64> {
        let time = &config.config.intervention.activity_time;
        let approach =
            |since: Option<&crate::components::planning::drama::topology::ActivityStart>| {
                let (_, now) = self.activity_minutes(since, at);
                time.approach_permille(since.and_then(|x| x.estimate), now)
            };
        let approacher_scene = self.topology.scene_of(approacher);
        let mut busy = BTreeMap::new();
        for e in eligibility.iter().filter(|e| e.approachable()) {
            let weight = if e.available {
                let scene = self
                    .topology
                    .scene_of(&e.actor)
                    .filter(|s| approacher_scene != Some(*s))
                    .map(|s| approach(s.since.as_ref()));
                self.topology
                    .current_activities()
                    .filter(|s| s.participants.iter().any(|p| p == &e.actor))
                    .map(|s| approach(s.since()))
                    .chain(scene)
                    .min()
            } else {
                Some(time.approach_floor_permille())
            };
            if let Some(weight) = weight {
                busy.insert(e.actor.clone(), u64::from(weight.max(1)));
            }
        }
        busy
    }

    #[allow(clippy::too_many_lines)]
    pub(super) fn schedule_topology(
        &mut self,
        ctx: &DramaAdvanceContext<'_>,
        assessment: &InterventionAssessment,
        required_actors: &BTreeSet<String>,
        leave: &BTreeMap<String, DeparturePermission>,
        trace: &mut DramaTrace,
    ) -> Result<()> {
        let DramaAdvanceContext {
            config,
            player,
            seed,
            turn,
            at,
            ..
        } = *ctx;
        self.topology.adjustments.clear();
        let mut required = required_actors.clone();
        required.extend(self.protected_actors.iter().cloned());
        let runs = self.topology.runs();
        // NPCs currently interacting with the player may be sought out, but never leave on
        // their own initiative.
        let with_player: BTreeSet<String> = runs
            .keys()
            .filter(|k| k.participants.iter().any(|p| p == player))
            .flat_map(|k| k.participants.iter().filter(|p| *p != player).cloned())
            .collect();
        let slots_available =
            self.holders().len() < config.config.intervention.max_direction_actors;
        let mut reserved = BTreeSet::new();
        let mut selections = Vec::new();
        let mut eligibility = assessment.eligibility.clone();
        for entry in &mut eligibility {
            if self.protected_actors.contains(&entry.actor) {
                entry.available = false;
                entry.present = false;
            }
        }
        self.exclude_effective_facets(&mut eligibility, turn, "effective direction");
        for (key, _) in runs.iter().filter(|(_, run)| **run >= 2) {
            let label = serde_json::to_string(key)?;
            let already = self.topology.adjustments.iter().find_map(|adjustment| {
                if adjustment
                    .actor()
                    .is_some_and(|actor| key.participants.contains(actor))
                {
                    Some(adjustment.clone())
                } else if matches!(adjustment.action, AdjustmentAction::Rewire { .. })
                    && adjustment.counterpart().is_some_and(|partner| {
                        partner != player
                            && !required.contains(partner)
                            && !with_player.contains(partner)
                            && key.participants.contains(partner)
                    })
                {
                    let mut mirror = adjustment.clone();
                    if let AdjustmentAction::Rewire {
                        actor, counterpart, ..
                    } = &mut mirror.action
                    {
                        std::mem::swap(actor, counterpart);
                    }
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
                        && !with_player.contains(*actor)
                        && !reserved.contains(*actor)
                        && leave.get(*actor).is_some_and(|l| l.turn_away)
                        && eligibility
                            .iter()
                            .any(|e| &e.actor == *actor && e.available)
                })
                .cloned()
                .collect();
            if assessment.block_new_reason.is_some() || candidates.is_empty() {
                self.topology.adjustments.push(Adjustment {
                    structure: key.clone(),
                    action: AdjustmentAction::Unchanged,
                    reason: if assessment.block_new_reason.is_some() {
                        "explicit player prohibition"
                    } else {
                        "no participant may leave yet: required, protected, with the player, unavailable, reserved, owing an answer or too early in the activity"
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
                action: AdjustmentAction::Omit {
                    actor: actor.clone(),
                },
                reason: "equal-weight omit draw".into(),
            };
            if action == 1 && slots_available {
                let scene = self
                    .topology
                    .scene_of(&actor)
                    .filter(|_| !leave.get(&actor).is_some_and(|l| l.leave_scene));
                // Sample a partner first, then retain facet diversity and independent scale weights.
                let mut partners = self.rewire_candidates(RewireContext {
                    config,
                    eligibility: &eligibility,
                    player,
                    actor: &actor,
                    scene,
                    runs: &runs,
                    reserved: &reserved,
                });
                if partners.is_empty() {
                    adjustment.reason =
                        "rewire draw has no legal new partner/profile; omit instead".into();
                } else {
                    let (selection, counterpart) =
                        self.draw_rewire(ctx, &actor, &label, &eligibility, scene, &mut partners);
                    selections.push(selection);
                    adjustment.action = AdjustmentAction::Rewire {
                        actor: actor.clone(),
                        counterpart: counterpart.clone(),
                        target_initiators: vec![actor.clone()],
                    };
                    adjustment.reason =
                        "equal-weight rewire draw; establish a different dyadic key with actor initiating".into();
                    reserved.insert(counterpart);
                }
            } else if action == 1 {
                adjustment.reason = "direction capacity full; omit instead".into();
            }
            reserved.insert(actor.clone());
            if matches!(adjustment.action, AdjustmentAction::Omit { .. }) {
                eligibility
                    .iter_mut()
                    .find(|e| e.actor == actor)
                    .unwrap()
                    .available = false;
            }
            self.topology.adjustments.push(adjustment);
        }
        self.schedule_pair(config, player, seed, &required, &with_player, &reserved);
        if !selections.is_empty() {
            trace.characterizations = Some(config.config.characterizations.assign(
                &mut selections,
                &assessment.characterizations,
                seed,
            ));
            let direction = Direction {
                core: DirectionCore {
                    id: format!("topology-{:x}", Sha256::digest(seed)),
                    selections,
                    created_turn: turn,
                    created_at: at.into(),
                    status: Status::Pending,
                    evidence: vec![],
                    reason: "mandatory topology adjustment".into(),
                },
                topology_allocation: true,
                opening: None,
            };
            self.stage_allocation(direction, eligibility, config, turn);
        }
        Ok(())
    }

    /// Co-commentary is an interaction structure, not a persona trait: when the latest turn
    /// left a bystander commenting alone beside another commenting or idle bystander of the
    /// same scene, invite the two to trade remarks about the same matter. Uses only recognized
    /// structures; never reserves a direction slot and never makes either of them speak.
    pub(super) fn schedule_pair(
        &mut self,
        config: &DramaConfig<ConfigChecked>,
        player: &str,
        seed: &str,
        required: &BTreeSet<String>,
        with_player: &BTreeSet<String>,
        reserved: &BTreeSet<String>,
    ) {
        let permille = config.config.intervention.co_observe_permille;
        let Some(last) = self.topology.turns.last() else {
            return;
        };
        if permille == 0 {
            return;
        }
        let adjusted: BTreeSet<_> = self
            .topology
            .adjustments
            .iter()
            .flat_map(|a| a.actor().into_iter().chain(a.counterpart()))
            .cloned()
            .collect();
        let free = |actor: &String| {
            actor != player
                && !required.contains(actor)
                && !with_player.contains(actor)
                && !reserved.contains(actor)
                && !adjusted.contains(actor)
        };
        let engaged: BTreeSet<_> = last
            .structures
            .iter()
            .filter(|s| {
                s.kind() != Kind::ObserverComment && s.kind() != Kind::IndependentEnvironment
            })
            .flat_map(|s| s.participants.iter().cloned())
            .collect();
        let commenters: Vec<_> = last
            .structures
            .iter()
            .filter(|s| s.kind() == Kind::ObserverComment && free(&s.participants[0]))
            .collect();
        let runs = self.topology.runs();
        let mut pairs = Vec::new();
        for comment in &commenters {
            let actor = &comment.participants[0];
            let Some(scene) = self.topology.scene_of(actor) else {
                continue;
            };
            for partner in &scene.participants {
                let commenting = commenters.iter().any(|c| &c.participants[0] == partner);
                // Each commenter pair is listed once; an idle partner is listed per commenter.
                if partner == actor
                    || !free(partner)
                    || (commenting && partner < actor)
                    || (!commenting && engaged.contains(partner))
                {
                    continue;
                }
                let mut participants = vec![actor.clone(), partner.clone()];
                participants.sort();
                if runs.iter().any(|(k, run)| {
                    k.kind == Kind::CoObserve && k.participants == participants && *run >= 2
                }) {
                    continue;
                }
                pairs.push((
                    commenting,
                    comment.key(),
                    actor.clone(),
                    partner.clone(),
                    comment.matter.clone(),
                ));
            }
        }
        // Two lone commenters are the clearer case; an idle partner is used only otherwise.
        if pairs.iter().any(|p| p.0) {
            pairs.retain(|p| p.0);
        }
        if pairs.is_empty() {
            return;
        }
        let (fire, _) = pick(
            seed,
            "topology-pair-fire",
            &[permille, 1000 - permille.min(1000)],
        );
        if fire != 0 {
            return;
        }
        let (index, _) = pick(seed, "topology-pair", &vec![1; pairs.len()]);
        let (_, structure, actor, counterpart, matter): (bool, Key, _, _, _) =
            pairs.swap_remove(index);
        self.topology.adjustments.push(Adjustment {
            reason: format!(
                "如果{actor}和{counterpart}本轮开口，可以就“{matter}”互相接话，像一伙的那样一起起哄、吐槽或感叹。这段往返要让人听得出她们是一伙的；不是各自朝主线点评、提醒，也不打断主线；其他旁观者照常可以安静，不因此各自点评。"
            ),
            structure,
            action: AdjustmentAction::Pair { actor, counterpart, matter },
        });
    }
}

#[derive(Clone, Copy)]
struct RewireContext<'a> {
    config: &'a super::DramaConfig<super::ConfigChecked>,
    eligibility: &'a [Eligibility],
    player: &'a str,
    actor: &'a String,
    scene: Option<&'a super::topology::ActivityScene>,
    runs: &'a BTreeMap<Key, usize>,
    reserved: &'a BTreeSet<String>,
}

impl DramaState {
    fn rewire_candidates(&self, context: RewireContext<'_>) -> BTreeMap<String, Vec<Facet>> {
        let RewireContext {
            config,
            eligibility,
            player,
            actor,
            scene,
            runs,
            reserved,
        } = context;
        let pool = self.draw_pool(config, eligibility, player);
        let mut partners: BTreeMap<String, Vec<Facet>> = BTreeMap::new();
        for facet in pool.get(actor).into_iter().flatten() {
            for profile in crate::components::planning::drama::realization::legal_profiles(
                facet,
                actor,
                eligibility,
                player,
            ) {
                for partner in profile.targets(actor, eligibility, player) {
                    let mut participants = vec![actor.clone(), partner.clone()];
                    participants.sort();
                    if reserved.contains(&partner)
                        || self.topology.omitted().contains(&partner)
                        || scene.is_some_and(|s| !s.participants.contains(&partner))
                        || runs
                            .get(&Key {
                                kind: Kind::Dyadic,
                                participants,
                                initiators: vec![actor.clone()],
                            })
                            .is_some_and(|run| *run >= 2)
                    {
                        continue;
                    }
                    let mut constrained = profile.clone();
                    constrained.required = true;
                    constrained.target = if partner == player {
                        crate::components::planning::drama::realization::Target::Player
                    } else {
                        crate::components::planning::drama::realization::Target::Specific(
                            partner.clone(),
                        )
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
        partners
    }
    fn draw_rewire(
        &self,
        ctx: &DramaAdvanceContext<'_>,
        actor: &String,
        label: &str,
        eligibility: &[Eligibility],
        scene: Option<&super::topology::ActivityScene>,
        partners: &mut BTreeMap<String, Vec<Facet>>,
    ) -> (Selection, String) {
        let DramaAdvanceContext {
            config,
            player,
            seed,
            at,
            ..
        } = *ctx;
        let options: Vec<_> = partners.keys().cloned().collect();
        let targets: Vec<_> = options.iter().map(|name| Some(name.as_str())).collect();
        let weights = crate::components::planning::drama::realization::busy_weights(
            &targets,
            crate::components::planning::drama::realization::counterpart_weights(actor, &targets),
            &self.partner_weights(config, eligibility, at, actor),
        );
        let (index, _) = pick(seed, &format!("topology-partner-{label}"), &weights);
        let counterpart = options[index].clone();
        let mut facets = partners.remove(&counterpart).unwrap();
        facets.sort_by(|a, b| a.id.cmp(&b.id));
        let weights = self.diversity_weights(config, eligibility);
        let (index, _) = pick(
            seed,
            &format!("topology-facet-{label}"),
            &facets
                .iter()
                .map(|f| weights[actor][&f.id])
                .collect::<Vec<_>>(),
        );
        let constrained = &facets[index];
        let realization = crate::components::planning::drama::realization::sample(
            constrained,
            actor,
            eligibility,
            player,
            &format!("{seed}\n{label}"),
        );
        let facet = config
            .facets()
            .iter()
            .find(|f| f.id == constrained.id)
            .unwrap()
            .clone();
        let selection = Selection {
            characterization: None,
            actor: actor.clone(),
            facet,
            realization,
            stays_in: scene.map(|s| s.matter.clone()),
        };
        (selection, counterpart)
    }
    pub(super) fn exclude_effective_facets(
        &self,
        eligibility: &mut [Eligibility],
        turn: usize,
        reason: &str,
    ) {
        for entry in eligibility {
            for selection in self
                .directions()
                .flat_map(|d| {
                    d.core.selections.iter().filter(move |s| {
                        d.core.created_turn == turn
                            || s.realization.scale == super::realization::Scale::MultiBeat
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
                        reason: reason.into(),
                    });
                }
            }
        }
    }
}
