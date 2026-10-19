//! Atomic boundary advancement and ordinary casting orchestration.
use super::{
    BTreeSet, DramaConfig, DramaTrace, InterventionAssessment, InterventionState, Repetition,
    Result, invalid,
};

#[derive(Clone, Copy)]
pub struct AdvanceCtx<'a> {
    pub config: &'a DramaConfig,
    pub characters: &'a [String],
    pub player: &'a str,
    pub seed: &'a str,
    pub turn: usize,
    pub at: &'a str,
    pub minutes: f64,
    pub window_turns: &'a [usize],
}

impl InterventionState {
    /// Advance atomically from one committed boundary. Failed transitions leave `self` intact.
    pub fn advance_with(
        &mut self,
        ctx: AdvanceCtx<'_>,
        assessment: &InterventionAssessment,
    ) -> Result<()> {
        ctx.config.validate(ctx.characters)?;
        crate::world::timestamp(ctx.at)?;
        if ctx.turn == 0 {
            return Err(invalid("turn numbers start at one"));
        }
        let mut next = self.clone();
        next.expire_single_beat(ctx.turn);
        let checked = assessment.validate_against(&next, &ctx)?;
        next.advance_inner(&ctx, checked)?;
        *self = next;
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    pub fn advance(
        &mut self,
        config: &DramaConfig,
        assessment: &InterventionAssessment,
        characters: &[String],
        player: &str,
        seed: &str,
        turn: usize,
        at: &str,
        minutes: f64,
        window_turns: &[usize],
    ) -> Result<()> {
        self.advance_with(
            AdvanceCtx {
                config,
                characters,
                player,
                seed,
                turn,
                at,
                minutes,
                window_turns,
            },
            assessment,
        )
    }

    fn advance_inner(
        &mut self,
        ctx: &AdvanceCtx<'_>,
        checked: super::validate::ValidatedAssessment<'_>,
    ) -> Result<()> {
        let AdvanceCtx {
            config,
            player,
            seed,
            turn,
            at,
            minutes,
            window_turns,
            ..
        } = *ctx;
        let super::validate::ValidatedAssessment {
            assessment: a,
            mut protected_actors,
        } = checked;
        let v = &config.intervention;
        self.apply_reviews(&a.reviews, turn)?;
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
        for s in self.directions().flat_map(|d| &d.episode.selections) {
            if !s.facet.planner_interruptible
                && s.realization.scale == crate::drama_realization::Scale::MultiBeat
            {
                protected_actors.insert(s.actor.clone());
            }
        }
        self.protected_actors.clone_from(&protected_actors);
        let increment = config.turn_pressure
            + minutes.min(config.minute_cap) / config.minutes_per_pressure
            + if persona_repeating {
                v.persona_pressure
            } else {
                0.0
            };
        let mut trace = DramaTrace::new(ctx, a, self, repeating_actors, protected_actors.clone());
        self.replaced.clear();
        let leave = self.self_leave(config, a, &protected_actors, player, seed, at);
        trace.self_leave = leave.clone();
        self.schedule_topology(ctx, a, &leave, &mut trace)?;
        trace
            .topology_adjustments
            .clone_from(&self.topology.adjustments);
        if self
            .pending_allocation
            .as_ref()
            .is_some_and(|p| p.direction.topology_allocation)
            || self
                .directions()
                .any(|d| d.topology_allocation && d.episode.created_turn == turn)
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
