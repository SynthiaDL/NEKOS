use super::{
    BTreeMap, BTreeSet, Direction, DramaConfig, Eligibility, Episode, ExitKind, InterventionState,
    Replacement, Result, RetiredDirection, Review, Status, invalid,
};

impl InterventionState {
    pub fn strongly_coupled(&self) -> bool {
        self.activity_coupling
            .as_ref()
            .is_some_and(|c| c.strong_coupling)
    }

    pub fn directions(&self) -> impl Iterator<Item = &Direction> {
        self.directions.iter()
    }

    /// Fold two-slot snapshots into the direction list.
    pub fn normalize_legacy(&mut self) {
        let legacy: Vec<_> = [self.legacy_main.take(), self.legacy_parallel.take()]
            .into_iter()
            .flatten()
            .collect();
        if !legacy.is_empty() {
            self.directions.splice(0..0, legacy);
        }
    }

    /// Each NPC's live direction membership: selection actor or required counterpart.
    pub fn occupancy(&self, player: &str) -> BTreeMap<String, String> {
        let mut occupied = BTreeMap::new();
        for d in &self.directions {
            for s in &d.episode.selections {
                occupied.insert(s.actor.clone(), d.episode.id.clone());
                if s.realization.required
                    && let Some(partner) = s.realization.counterpart.as_ref()
                    && partner != player
                {
                    occupied.insert(partner.clone(), d.episode.id.clone());
                }
            }
        }
        occupied
    }

    /// NPCs holding a direction as a selection actor.
    pub(super) fn holders(&self) -> BTreeSet<&String> {
        self.directions
            .iter()
            .flat_map(|d| &d.episode.selections)
            .map(|s| &s.actor)
            .collect()
    }

    /// Remove `actor` from every live direction, together with selections that require her as
    /// counterpart; directions left empty retire as superseded. Facts and requests remain.
    pub(super) fn release(&mut self, actor: &str, by: &str, turn: usize) {
        let mut kept = Vec::new();
        for mut d in std::mem::take(&mut self.directions) {
            let before = d.episode.selections.len();
            let mut role = None;
            d.episode.selections.retain(|s| {
                if s.actor == actor {
                    role = Some("holder");
                    false
                } else if s.realization.required
                    && s.realization.counterpart.as_deref() == Some(actor)
                {
                    role.get_or_insert("required_counterpart");
                    false
                } else {
                    true
                }
            });
            if let Some(role) = role {
                self.replaced.push(Replacement {
                    actor: actor.into(),
                    episode_id: d.episode.id.clone(),
                    role: role.into(),
                    by: by.into(),
                });
            }
            if d.episode.selections.is_empty() && before > 0 {
                self.retire(
                    d,
                    ExitKind::Superseded,
                    turn,
                    "every selection was replaced; facts and requests remain",
                );
            } else {
                kept.push(d);
            }
        }
        self.directions = kept;
    }

    pub(super) fn retire(
        &mut self,
        direction: Direction,
        exit: ExitKind,
        turn: usize,
        reason: &str,
    ) {
        self.ended.push(RetiredDirection {
            direction,
            exit,
            turn,
            reason: reason.into(),
        });
    }

    pub(super) fn protected(direction: &Direction) -> bool {
        direction.episode.selections.iter().any(|s| {
            !s.facet.planner_interruptible
                && s.realization.scale == crate::drama_realization::Scale::MultiBeat
        })
    }

    /// Add a direction, first releasing everyone it occupies from older directions.
    /// `npcs` names every NPC; the player is never released.
    pub(super) fn assign(&mut self, direction: Direction, npcs: &[Eligibility], turn: usize) {
        let mut members = Vec::new();
        for s in &direction.episode.selections {
            members.push(s.actor.clone());
            if s.realization.required
                && let Some(partner) = &s.realization.counterpart
                && npcs.iter().any(|e| &e.actor == partner)
            {
                members.push(partner.clone());
            }
        }
        for member in members {
            self.release(&member, &direction.episode.id, turn);
        }
        self.directions.push(direction);
    }

    /// Single-beat emphasis expires after its committed Writer beat, even if unused.
    /// This never closes an actual event or invents a completion fact.
    pub fn expire_single_beat(&mut self, turn: usize) {
        self.normalize_legacy();
        for mut direction in std::mem::take(&mut self.directions) {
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
            } else {
                if direction.episode.created_turn < turn {
                    for s in &mut direction.episode.selections {
                        if s.realization.scale == crate::drama_realization::Scale::SingleBeat {
                            s.characterization = None;
                        }
                    }
                }
                self.directions.push(direction);
            }
        }
    }

    pub(super) fn commit_allocation(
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
        self.assign(direction, eligibility, turn);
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

impl Episode {
    pub(super) fn apply_review(&mut self, r: &Review, turn: usize) -> Result<()> {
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

impl InterventionState {
    pub(super) fn apply_reviews(&mut self, reviews: &[Review], turn: usize) -> Result<()> {
        for mut d in std::mem::take(&mut self.directions) {
            let review = reviews
                .iter()
                .find(|r| r.episode_id == d.episode.id)
                .unwrap();
            d.episode.apply_review(review, turn)?;
            if matches!(
                d.episode.status,
                Status::Completed | Status::Interrupted | Status::Paused
            ) {
                let exit = match d.episode.status {
                    Status::Completed => ExitKind::Completed,
                    Status::Paused => ExitKind::Paused,
                    _ => ExitKind::Interrupted,
                };
                self.retire(d, exit, turn, &review.reason);
            } else {
                self.directions.push(d);
            }
        }
        Ok(())
    }
}

impl InterventionState {
    /// Reject creative execution while preserving established events, hook facts and evidence.
    pub(crate) fn reject_proposals(
        &mut self,
        records: &[crate::proposal_feedback::RejectionRecord],
    ) {
        use crate::proposal_feedback::{ProposalKind, RejectionScope};
        for r in records {
            if let Some(old) = self.creative.proposal_rejections.iter_mut().find(|old| {
                old.turn == r.turn
                    && old.rejection.proposal_ref == r.rejection.proposal_ref
                    && old.rejection.scope == r.rejection.scope
                    && old.rejection.faulty_premise == r.rejection.faulty_premise
            }) {
                *old = r.clone();
            } else {
                self.creative.proposal_rejections.push(r.clone());
            }
            match r.original.kind {
                ProposalKind::Opening => {
                    if r.rejection.scope == RejectionScope::FuturePlan {
                        self.directions
                            .retain(|d| d.episode.id != r.original.owner_id);
                    } else {
                        for d in &mut self.directions {
                            if d.episode.id == r.original.owner_id {
                                d.opening = None;
                            }
                        }
                    }
                }
                ProposalKind::Setup | ProposalKind::Payoff => {
                    if self.creative.selected_payoff.as_deref() == Some(&r.original.owner_id) {
                        self.creative.selected_payoff = None;
                        self.creative.payoff_opening = None;
                    }
                }
            }
        }
    }
}

impl InterventionState {
    pub(super) fn stage_allocation(
        &mut self,
        direction: Direction,
        eligibility: Vec<Eligibility>,
        config: &DramaConfig,
        turn: usize,
    ) {
        if direction
            .episode
            .selections
            .iter()
            .any(|s| s.realization.scale == crate::drama_realization::Scale::MultiBeat)
        {
            self.pending_allocation = Some(super::PendingAllocation {
                direction,
                eligibility,
            });
        } else {
            self.commit_allocation(direction, &eligibility, config, turn);
        }
    }
}
