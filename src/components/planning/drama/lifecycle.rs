use super::{
    BTreeMap, BTreeSet, ConfigChecked, Direction, DirectionCore, DramaConfig, DramaState,
    Eligibility, ExitKind, Replacement, Result, RetiredDirection, Review, ReviewStatus, Status,
    invalid,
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

    /// Selections allocated at `turn`.
    pub fn drawn_selections(&self, turn: usize) -> Vec<&super::Selection> {
        self.directions
            .iter()
            .filter(|d| d.core.created_turn == turn)
            .flat_map(|d| &d.core.selections)
            .collect()
    }

    /// Each NPC's live direction membership: selection actor or required counterpart.
    pub fn occupancy(&self, player: &str) -> BTreeMap<String, String> {
        let mut occupied = BTreeMap::new();
        for d in &self.directions {
            for s in &d.core.selections {
                occupied.insert(s.actor.clone(), d.core.id.clone());
                if let Some(partner) = s.required_counterpart()
                    && partner != player
                {
                    occupied.insert(partner.to_owned(), d.core.id.clone());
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
                } else if s.required_counterpart() == Some(actor) {
                    role.get_or_insert("required_counterpart");
                    false
                } else {
                    true
                }
            });
            if let Some(role) = role {
                self.replaced.push(Replacement {
                    actor: actor.into(),
                    direction_id: d.core.id.clone(),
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

    /// Add a direction, first releasing everyone it occupies from older directions.
    /// `npcs` names every NPC; the player is never released.
    fn assign(&mut self, direction: Direction, npcs: &[Eligibility], turn: usize) {
        let mut members = Vec::new();
        for s in &direction.core.selections {
            members.push(s.actor.clone());
            if let Some(partner) = s.required_counterpart()
                && npcs.iter().any(|e| e.actor == partner)
            {
                members.push(partner.to_owned());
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

    pub fn accept_comedy_opening(
        &mut self,
        direction_id: &str,
        opening: Option<crate::components::planning::drama::events::ComedyOpening>,
    ) -> Result<()> {
        if self.has_pending_ordinary_draw() {
            return Err(invalid(
                "pending ordinary draw must be resolved before accepting comedy opening",
            ));
        }
        let direction = self
            .directions
            .iter_mut()
            .find(|d| d.core.id == direction_id)
            .ok_or_else(|| invalid("comedy must match an installed direction"))?;
        direction.opening = opening;
        Ok(())
    }
}

impl DirectionCore {
    fn reviewed_evidence(&self, r: &Review, turn: usize) -> Result<Vec<super::Evidence>> {
        let e = self;
        if e.id != r.direction_id {
            return Err(invalid("review must match the current direction"));
        }
        let mut pairs = BTreeSet::new();
        if r.evidence.iter().any(|x| {
            !pairs.insert((&x.actor, &x.facet_id))
                || !e.selections.iter().any(|s| s.matches_evidence(x))
        }) {
            return Err(invalid(
                "review delta needs unique selected actor/facet pairs",
            ));
        }
        let mut evidence = e.evidence.clone();
        for item in &r.evidence {
            if !item.realized
                && evidence
                    .iter()
                    .any(|old| old.same_actor_facet(item) && old.realized)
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
        if e.status != Status::Pending && r.status == ReviewStatus::Pending {
            return Err(invalid("cannot reset a started direction to pending"));
        }
        if r.status == ReviewStatus::Completed && !evidence.iter().any(|x| x.turn.is_some()) {
            return Err(invalid(
                "unperformed proposal cannot be handed off as completed",
            ));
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
                status: if evidence.iter().any(|e| e.turn.is_some()) {
                    Status::Completed
                } else {
                    match review.status {
                        ReviewStatus::Pending => Status::Pending,
                        ReviewStatus::Completed => Status::Completed,
                        ReviewStatus::Interrupted => Status::Interrupted,
                    }
                },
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
                self.retire(
                    d,
                    exit,
                    turn,
                    "proposal handed off or ended; event facts and unfulfilled selections remain",
                );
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
        payoff_backoff_schedule: &[usize],
    ) {
        use crate::components::planning::drama::events::{RunningGagOrigin, RunningGagStatus};
        use crate::components::planning::proposals::ProposalKind;
        for r in records {
            r.clone().merge_into(&mut self.creative.proposal_rejections);
            match r.original.kind() {
                ProposalKind::Opening => {
                    for d in &mut self.directions {
                        if d.core.id == r.original.owner_id() {
                            d.opening = None;
                        }
                    }
                    if self.creative.running_gag.as_ref().is_some_and(|g| {
                        g.status == RunningGagStatus::Proposed
                            && g.origin == RunningGagOrigin::FacetComedy
                            && g.source_turn == r.turn
                    }) {
                        self.creative.running_gag = None;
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
                        if !r.rejection.scope.is_future() {
                            self.creative.record_payoff_bounce(
                                r.original.owner_id(),
                                r.turn,
                                payoff_backoff_schedule,
                            );
                        }
                    }
                }
                ProposalKind::ReactiveComedy => {
                    if self
                        .creative
                        .selected_comedy_beat
                        .as_ref()
                        .is_some_and(|b| b.id == r.original.owner_id())
                    {
                        self.creative.selected_comedy_beat = None;
                        self.creative.pending_reactive_review = false;
                    }
                    if self.creative.running_gag.as_ref().is_some_and(|g| {
                        g.status == RunningGagStatus::Proposed
                            && g.origin == RunningGagOrigin::ReactiveComedy
                            && g.source_turn == r.turn
                    }) {
                        self.creative.running_gag = None;
                    }
                }
                ProposalKind::ComedyEscalation => {
                    self.creative.selected_comedy_beat = None;
                    if let Some(gag) = self
                        .creative
                        .running_gag
                        .as_mut()
                        .filter(|g| g.id == r.original.owner_id())
                    {
                        gag.pending_beat_review = false;
                        gag.pending_resolution = false;
                    }
                    if r.rejection.scope.is_future()
                        && let Some(mut gag) = self
                            .creative
                            .running_gag
                            .take_if(|g| g.id == r.original.owner_id())
                    {
                        gag.status = RunningGagStatus::Dropped;
                        gag.end_reason = Some(r.rejection.faulty_premise.clone());
                        self.creative.ended_running_gags.push(gag);
                    }
                }
                ProposalKind::Environment => {
                    if self
                        .creative
                        .selected_environment
                        .as_ref()
                        .is_some_and(|e| e.id == r.original.owner_id())
                    {
                        self.creative.selected_environment = None;
                    }
                    if self
                        .creative
                        .pending_environment_review
                        .as_ref()
                        .is_some_and(|p| p.id == r.original.owner_id())
                    {
                        self.creative.pending_environment_review = None;
                    }
                }
                ProposalKind::Wish => {
                    let wish_id = r.original.owner_id();
                    if self
                        .creative
                        .selected_wish
                        .as_ref()
                        .is_some_and(|w| w.wish_id == wish_id)
                    {
                        self.creative.selected_wish = None;
                    }
                    if let Some(wish) = self.creative.wishes.iter_mut().find(|w| w.id == wish_id) {
                        wish.surfaced_turn = None;
                        if r.rejection.scope.is_future() {
                            wish.status =
                                crate::components::planning::drama::events::WishStatus::Expired;
                            wish.closed_reason = Some(r.rejection.faulty_premise.clone());
                        } else if wish.status
                            == crate::components::planning::drama::events::WishStatus::Surfaced
                        {
                            wish.status =
                                crate::components::planning::drama::events::WishStatus::Dormant;
                        }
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
        state.assign(direction, &eligibility, turn);
        state.pressure = 0.0;
        state.cooldown_remaining = config.intervention().cooldown_turns;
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
        self.prepare_allocation_from_eligibility(
            direction,
            candidates
                .iter()
                .map(super::Candidate::projection)
                .collect(),
            config,
            turn,
        )
    }

    pub(super) fn prepare_allocation_from_eligibility<'a>(
        &'a mut self,
        direction: Direction,
        eligibility: Vec<super::Eligibility>,
        config: &'a DramaConfig<ConfigChecked>,
        turn: usize,
    ) -> Result<PreparedAllocation<'a>> {
        if self.has_pending_ordinary_draw() {
            return Err(invalid(
                "pending ordinary draw must be resolved before allocating",
            ));
        }
        let actors: BTreeSet<_> = direction.core.selections.iter().map(|s| &s.actor).collect();
        if actors.is_empty()
            || actors.len() != direction.core.selections.len()
            || actors.len() > self.allocation_budget(config).remaining()
        {
            return Err(invalid("invalid allocation"));
        }
        Ok(PreparedAllocation {
            state: self,
            direction,
            eligibility,
            config,
            turn,
        })
    }
}
