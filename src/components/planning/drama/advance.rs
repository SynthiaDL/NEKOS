//! Atomic boundary advancement and ordinary casting orchestration.
use super::{BTreeSet, DramaState, DramaTrace, Repetition, Result, invalid};

#[derive(Debug, Clone, Default)]
pub(crate) struct RoundDecision {
    pub setups: bool,
    pub target: Option<CreativeTarget>,
}
#[derive(Debug, Clone)]
pub(crate) enum CreativeTarget {
    Opening(String),
    Payoff(String),
}

#[derive(Clone, Copy)]
pub struct DramaAdvanceContext<'a> {
    pub config: &'a super::DramaConfig<super::ConfigChecked>,
    pub player: &'a str,
    pub seed: &'a str,
    pub turn: usize,
    pub at: &'a str,
    pub minutes: f64,
    pub window_turns: &'a [usize],
}

impl crate::components::planning::planner::PreparedAdvance<'_> {
    /// Consume the checked snapshot; no caller can substitute a different state or context.
    pub(in crate::components::planning) fn advance(self) -> Result<(DramaState, RoundDecision)> {
        let (assessment, foreground, ctx, mut snapshot, protected_actors, required_actors, reviews) =
            self.into_advance_parts();
        crate::components::turns::time::timestamp(ctx.at)?;
        if ctx.turn == 0 {
            return Err(invalid("turn numbers start at one"));
        }
        super::validate::check_boundary(&snapshot, assessment, &ctx)?;
        let candidates: Vec<_> = assessment
            .eligibility
            .iter()
            .map(|e| super::Candidate::at_boundary(e, foreground.contains(&e.actor)))
            .collect();
        let decision = snapshot.advance_inner(
            &ctx,
            assessment,
            &candidates,
            protected_actors,
            &required_actors,
            reviews,
        )?;
        Ok((snapshot, decision))
    }
}
impl DramaState {
    fn advance_inner(
        &mut self,
        ctx: &DramaAdvanceContext<'_>,
        a: &super::InterventionAssessment,
        candidates: &[super::Candidate],
        mut protected_actors: BTreeSet<String>,
        required_actors: &BTreeSet<String>,
        reviews: Vec<super::DirectionReview<super::ReviewChecked>>,
    ) -> Result<RoundDecision> {
        let DramaAdvanceContext {
            config,
            turn,
            at,
            minutes,
            window_turns,
            ..
        } = *ctx;
        let v = config.intervention();
        self.apply_reviews(reviews, turn);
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
        for s in self.directions().flat_map(|d| &d.core.selections) {
            if !s.facet.planner_interruptible
                && s.realization.scale
                    == crate::components::planning::drama::realization::Scale::MultiBeat
            {
                protected_actors.insert(s.actor.clone());
            }
        }
        self.protected_actors.clone_from(&protected_actors);
        let increment = *config.turn_pressure()
            + minutes.min(*config.minute_cap()) / *config.minutes_per_pressure()
            + if persona_repeating {
                v.persona_pressure
            } else {
                0.0
            };
        let mut trace = DramaTrace::new(ctx, a, self, repeating_actors, protected_actors.clone());
        trace.assessment.eligibility = candidates
            .iter()
            .map(super::Candidate::projection)
            .collect();
        self.replaced.clear();
        let leave = self.draw_departure_permissions(ctx, a, candidates, &protected_actors);
        trace.draw_departure_permissions = leave.clone();
        self.schedule_topology(ctx, a, candidates, required_actors, &leave)?;
        trace
            .topology_adjustments
            .clone_from(&self.topology.adjustments);
        let topology_priority = self
            .pending_allocation
            .as_ref()
            .is_some_and(|p| p.direction.topology_allocation)
            || self
                .directions()
                .any(|d| d.topology_allocation && d.core.created_turn == turn);
        let setups = !self.strongly_coupled();
        let payoff = (setups && !topology_priority && a.block_new_reason.is_none())
            .then(|| self.creative.ready_hook().map(|h| h.id.clone()))
            .flatten();
        if topology_priority {
            trace.skip = Some("topology allocation takes priority".into());
        } else if payoff.is_some() {
            trace.skip = Some("ready payoff takes priority".into());
        } else if self.cooldown_remaining > 0 {
            self.cooldown_remaining -= 1;
            trace.skip = Some("cooldown".into());
        } else if a.block_new_reason.is_some() {
            trace.skip = Some("explicit player rejection/prohibition".into());
        } else if self.allocation_budget(config).remaining() == 0 {
            trace.skip = Some("direction capacity full".into());
        } else {
            self.draw_ordinary(ctx, candidates, &leave, &mut trace, increment)?;
        }
        trace.pressure_after = self.pressure;
        trace.cooldown_after = self.cooldown_remaining;
        self.decided_at = Some(at.into());
        self.last_trace = Some(serde_json::to_value(trace)?);
        let target = if setups {
            payoff.map(CreativeTarget::Payoff).or_else(|| {
                self.pending_allocation
                    .as_ref()
                    .map(|p| CreativeTarget::Opening(p.direction.core.id.clone()))
            })
        } else {
            None
        };
        Ok(RoundDecision { setups, target })
    }
}
