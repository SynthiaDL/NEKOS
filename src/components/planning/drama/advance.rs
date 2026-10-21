//! Atomic boundary advancement and ordinary casting orchestration.
use super::{BTreeSet, DramaState, DramaTrace, Repetition, Result, invalid};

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

impl super::validate::Assessment<'_, super::validate::AssessmentChecked<'_>> {
    /// Consume the checked snapshot; no caller can substitute a different state or context.
    pub fn advance(self) -> Result<DramaState> {
        let super::validate::Assessment { assessment, state } = self;
        let super::validate::AssessmentChecked {
            context: ctx,
            mut snapshot,
            checks,
        } = state;
        crate::components::turns::time::timestamp(ctx.at)?;
        if ctx.turn == 0 {
            return Err(invalid("turn numbers start at one"));
        }
        super::validate::check_boundary(&snapshot, assessment, &ctx)?;
        snapshot.advance_inner(&ctx, assessment, checks)?;
        Ok(snapshot)
    }
}
impl DramaState {
    fn advance_inner(
        &mut self,
        ctx: &DramaAdvanceContext<'_>,
        a: &super::InterventionAssessment,
        checks: super::validate::AdvanceChecks,
    ) -> Result<()> {
        let DramaAdvanceContext {
            config,
            player,
            seed,
            turn,
            at,
            minutes,
            window_turns,
            ..
        } = *ctx;
        let super::validate::AdvanceChecks {
            mut protected_actors,
            required_actors,
            reviews,
        } = checks;
        let v = &config.config.intervention;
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
        let increment = config.config.turn_pressure
            + minutes.min(config.config.minute_cap) / config.config.minutes_per_pressure
            + if persona_repeating {
                v.persona_pressure
            } else {
                0.0
            };
        let mut trace = DramaTrace::new(ctx, a, self, repeating_actors, protected_actors.clone());
        self.replaced.clear();
        let leave = self.draw_departure_permissions(config, a, &protected_actors, player, seed, at);
        trace.draw_departure_permissions = leave.clone();
        self.schedule_topology(ctx, a, &required_actors, &leave, &mut trace)?;
        trace
            .topology_adjustments
            .clone_from(&self.topology.adjustments);
        if self
            .pending_allocation
            .as_ref()
            .is_some_and(|p| p.direction.topology_allocation)
            || self
                .directions()
                .any(|d| d.topology_allocation && d.core.created_turn == turn)
        {
            trace.skip = Some("topology allocation takes priority".into());
        } else if !self.strongly_coupled()
            && self.creative.ready_hook().is_some()
            && a.block_new_reason.is_none()
        {
            trace.skip = Some("ready payoff takes priority".into());
        } else if self.cooldown_remaining > 0 {
            self.cooldown_remaining -= 1;
            trace.skip = Some("cooldown".into());
        } else if a.block_new_reason.is_some() {
            trace.skip = Some("explicit player rejection/prohibition".into());
        } else if self.holders().len() >= v.max_direction_actors {
            trace.skip = Some("direction capacity full".into());
        } else {
            self.draw_ordinary(ctx, a, &leave, &mut trace, increment)?;
        }
        trace.pressure_after = self.pressure;
        trace.cooldown_after = self.cooldown_remaining;
        self.decided_at = Some(at.into());
        self.last_trace = Some(serde_json::to_value(trace)?);
        Ok(())
    }
}
