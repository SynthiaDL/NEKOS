use super::{
    BTreeMap, BTreeSet, ConfigChecked, Direction, DirectionCore, DramaConfig, DramaState,
    Eligibility, ExitKind, Replacement, Result, RetiredDirection, Review, Status, invalid,
};

impl DramaState {
    pub fn strongly_coupled(&self) -> bool {
        self.activity_coupling
            .as_ref()
            .is_some_and(|c| c.strong_coupling)
    }

    pub fn directions(&self) -> impl Iterator<Item = &Direction> {
        self.directions.iter()
    }

    /// Each NPC's live direction membership: selection actor or required counterpart.
    pub fn occupancy(&self, player: &str) -> BTreeMap<String, String> {
        let mut occupied = BTreeMap::new();
        for d in &self.directions {
            for s in &d.core.selections {
                occupied.insert(s.actor.clone(), d.core.id.clone());
                if s.realization.required()
                    && let Some(partner) = s.realization.counterpart()
                    && partner != player
                {
                    occupied.insert(partner.clone(), d.core.id.clone());
                }
            }
        }
        occupied
    }

    /// NPCs holding a direction as a selection actor.
    pub(super) fn holders(&self) -> BTreeSet<&String> {
        self.directions
            .iter()
            .flat_map(|d| &d.core.selections)
            .map(|s| &s.actor)
            .collect()
    }

    /// Remove `actor` from every live direction, together with selections that require her as
    /// counterpart; directions left empty retire as superseded. Facts and requests remain.
    pub(super) fn release(&mut self, actor: &str, by: &str, turn: usize) {
        let mut kept = Vec::new();
        for mut d in std::mem::take(&mut self.directions) {
            let before = d.core.selections.len();
            let mut role = None;
            d.core.selections.retain(|s| {
                if s.actor == actor {
                    role = Some("holder");
                    false
                } else if s.realization.required()
                    && s.realization.counterpart().map(String::as_str) == Some(actor)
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
                    episode_id: d.core.id.clone(),
                    role: role.into(),
                    replacement_direction_id: by.into(),
                });
            }
            if d.core.selections.is_empty() && before > 0 {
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
        direction.core.selections.iter().any(|s| {
            !s.facet.planner_interruptible
                && s.realization.scale
                    == crate::components::planning::drama::realization::Scale::MultiBeat
        })
    }

    /// Add a direction, first releasing everyone it occupies from older directions.
    /// `npcs` names every NPC; the player is never released.
    fn assign(&mut self, direction: Direction, npcs: &[Eligibility], turn: usize) {
        let mut members = Vec::new();
        for s in &direction.core.selections {
            members.push(s.actor.clone());
            if s.realization.required()
                && let Some(partner) = s.realization.counterpart()
                && npcs.iter().any(|e| &e.actor == partner)
            {
                members.push(partner.clone());
            }
        }
        for member in members {
            self.release(&member, &direction.core.id, turn);
        }
        self.directions.push(direction);
    }

    /// Single-beat emphasis expires after its committed Writer beat, even if unused.
    /// This never closes an actual event or invents a completion fact.
    pub fn expire_single_beat(&mut self, turn: usize) {
        for mut direction in std::mem::take(&mut self.directions) {
            if direction.core.created_turn < turn
                && direction.core.selections.iter().all(|s| {
                    s.realization.scale
                        == crate::components::planning::drama::realization::Scale::SingleBeat
                })
            {
                self.retire(
                    direction,
                    ExitKind::Superseded,
                    turn,
                    "single-beat emphasis expired",
                );
            } else {
                if direction.core.created_turn < turn {
                    for s in &mut direction.core.selections {
                        if s.realization.scale
                            == crate::components::planning::drama::realization::Scale::SingleBeat
                        {
                            s.characterization = None;
                        }
                    }
                }
                self.directions.push(direction);
            }
        }
    }

    fn apply_allocation(
        &mut self,
        direction: Direction,
        eligibility: &[Eligibility],
        config: &DramaConfig<ConfigChecked>,
        turn: usize,
    ) {
        let selections = &direction.core.selections;
        self.record_misses(
            selections,
            &eligibility
                .iter()
                .map(super::Candidate::from_projection)
                .collect::<Vec<_>>(),
            config,
        );
        self.cast_history
            .push(selections.iter().map(|s| s.actor.clone()).collect());
        self.cast_history.drain(
            ..self
                .cast_history
                .len()
                .saturating_sub(*config.actor_history_window()),
        );
        for s in selections {
            let history = self.facet_history.entry(s.actor.clone()).or_default();
            history.push(s.facet.id.clone());
            history.drain(..history.len().saturating_sub(*config.facet_history_window()));
        }
        let topology_allocation = direction.topology_allocation;
        self.assign(direction, eligibility, turn);
        if !topology_allocation {
            self.pressure = 0.0;
            self.cooldown_remaining = config.intervention().cooldown_turns;
        }
    }

    pub fn accept_opening(
        &mut self,
        direction_id: &str,
        opening: Option<crate::components::planning::drama::events::Opening>,
        config: &DramaConfig<ConfigChecked>,
        turn: usize,
    ) -> Result<()> {
        if self
            .pending_allocation
            .as_ref()
            .is_none_or(|p| p.direction.core.id != direction_id)
        {
            return Err(invalid("opening must match its pending allocation"));
        }
        if let Some(mut pending) = self.pending_allocation.take() {
            if let Some(opening) = opening {
                pending.direction.opening = Some(opening);
                self.apply_allocation(pending.direction, &pending.eligibility, config, turn);
            } else if pending.direction.topology_allocation {
                for adjustment in &mut self.topology.adjustments {
                    if let crate::components::planning::drama::topology::AdjustmentAction::Rewire {
                        actor, ..
                    } = &adjustment.action
                    {
                        adjustment.action =
                            crate::components::planning::drama::topology::AdjustmentAction::Omit {
                                actor: actor.clone(),
                            };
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
        Ok(())
    }
}

impl DirectionCore {
    fn reviewed_evidence(&self, r: &Review, turn: usize) -> Result<Vec<super::Evidence>> {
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
        Ok(evidence)
    }
}
pub struct DirectionReview<State = ReviewPending> {
    state: State,
}
pub struct ReviewPending {
    review: Review,
}
impl DirectionReview {
    pub fn new(review: Review) -> Self {
        Self {
            state: ReviewPending { review },
        }
    }
    pub fn check(
        self,
        core: &DirectionCore,
        turn: usize,
    ) -> Result<DirectionReview<ReviewChecked>> {
        let review = self.state.review;
        let evidence = core.reviewed_evidence(&review, turn)?;
        Ok(DirectionReview {
            state: ReviewChecked {
                id: core.id.clone(),
                status: review.status,
                evidence,
            },
        })
    }
}

pub struct ReviewChecked {
    id: String,
    status: Status,
    evidence: Vec<super::Evidence>,
}

impl DirectionReview<ReviewChecked> {
    pub(super) fn apply(self, core: &mut DirectionCore) {
        assert_eq!(core.id, self.state.id, "checked direction identity");
        core.status = self.state.status;
        core.evidence = self.state.evidence;
    }
}

impl DramaState {
    pub(super) fn apply_reviews(
        &mut self,
        reviews: Vec<DirectionReview<ReviewChecked>>,
        turn: usize,
    ) {
        let mut reviews = reviews
            .into_iter()
            .map(|r| (r.state.id.clone(), r.state))
            .collect::<BTreeMap<_, _>>();
        for mut d in std::mem::take(&mut self.directions) {
            let review = reviews
                .remove(&d.core.id)
                .expect("checked direction review");
            DirectionReview { state: review }.apply(&mut d.core);
            if matches!(
                d.core.status,
                Status::Completed | Status::Interrupted | Status::Paused
            ) {
                let exit = match d.core.status {
                    Status::Completed => ExitKind::Completed,
                    Status::Paused => ExitKind::Paused,
                    _ => ExitKind::Interrupted,
                };
                self.retire(d, exit, turn, "direction lifecycle review");
            } else {
                self.directions.push(d);
            }
        }
    }
}

impl DramaState {
    /// Reject creative execution while preserving established events, hook facts and evidence.
    pub(crate) fn reject_proposals(
        &mut self,
        records: &[crate::components::planning::proposals::RejectionRecord],
    ) {
        use crate::components::planning::proposals::ProposalKind;
        for r in records {
            r.clone().merge_into(&mut self.creative.proposal_rejections);
            match r.original.kind() {
                ProposalKind::Opening => {
                    if r.rejection.scope.is_future() {
                        if let Some(index) = self
                            .directions
                            .iter()
                            .position(|d| d.core.id == r.original.owner_id())
                        {
                            let mut direction = self.directions.remove(index);
                            direction.opening = None;
                            self.retire(
                                direction,
                                ExitKind::Superseded,
                                r.turn,
                                "future creative plan rejected; event source and evidence retained",
                            );
                        }
                    } else {
                        for d in &mut self.directions {
                            if d.core.id == r.original.owner_id() {
                                d.opening = None;
                            }
                        }
                    }
                }
                ProposalKind::Setup | ProposalKind::Payoff => {
                    if self
                        .creative
                        .selected_payoff
                        .as_ref()
                        .map(|p| p.hook_id.as_str())
                        == Some(r.original.owner_id())
                    {
                        self.creative.selected_payoff = None;
                    }
                }
            }
        }
    }
}

/// A budget counts initiating actors only; required counterparts reserve membership,
/// never additional capacity. Existing over-capacity allocations are retained.
pub(super) struct AllocationBudget {
    remaining: usize,
}
impl AllocationBudget {
    pub(super) fn remaining(&self) -> usize {
        self.remaining
    }
    pub(super) fn reserve(&mut self) -> Result<()> {
        if self.remaining == 0 {
            return Err(invalid("direction capacity full"));
        }
        self.remaining -= 1;
        Ok(())
    }
}
/// The mutable borrow binds preparation to exactly the state it will install into.
/// No caller can substitute a state or direction after preparation.
pub(super) struct PreparedAllocation<'a> {
    state: &'a mut DramaState,
    direction: Direction,
    eligibility: Vec<Eligibility>,
    config: &'a DramaConfig<ConfigChecked>,
    turn: usize,
}
impl PreparedAllocation<'_> {
    pub(super) fn install(self) {
        let Self {
            state,
            direction,
            eligibility,
            config,
            turn,
        } = self;
        if direction
            .core
            .selections
            .iter()
            .any(|s| s.realization.scale == super::realization::Scale::MultiBeat)
        {
            state.pending_allocation = Some(super::PendingAllocation {
                direction,
                eligibility,
            });
        } else {
            state.apply_allocation(direction, &eligibility, config, turn);
        }
    }
}
impl DramaState {
    pub(super) fn allocation_budget(
        &self,
        config: &DramaConfig<ConfigChecked>,
    ) -> AllocationBudget {
        AllocationBudget {
            remaining: config
                .intervention()
                .max_direction_actors
                .saturating_sub(self.holders().len()),
        }
    }
    pub(super) fn prepare_allocation<'a>(
        &'a mut self,
        direction: Direction,
        candidates: &[super::Candidate],
        config: &'a DramaConfig<ConfigChecked>,
        turn: usize,
    ) -> Result<PreparedAllocation<'a>> {
        let actors: BTreeSet<_> = direction.core.selections.iter().map(|s| &s.actor).collect();
        if actors.is_empty()
            || actors.len() != direction.core.selections.len()
            || actors.len() > self.allocation_budget(config).remaining()
            || self.pending_allocation.is_some()
        {
            return Err(invalid("invalid allocation or occupied pending allocation"));
        }
        Ok(PreparedAllocation {
            state: self,
            direction,
            eligibility: candidates
                .iter()
                .map(super::Candidate::projection)
                .collect(),
            config,
            turn,
        })
    }
}
