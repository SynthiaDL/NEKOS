//! Atomic boundary advancement and ordinary casting orchestration.
use super::{DramaState, DramaTrace, Result, invalid};

#[derive(Debug, Clone, Default)]
pub(crate) struct RoundDecision {
    pub allow_event_design: bool,
    pub target: Option<CreativeTarget>,
}
#[derive(Debug, Clone)]
pub(crate) enum CreativeTarget {
    Comedy(String),
    Payoff(String),
}

#[derive(Clone, Copy)]
pub struct DramaAdvanceContext<'a> {
    pub config: &'a super::DramaConfig<super::ConfigChecked>,
    pub committed_foreground: &'a [String],
    pub player: &'a str,
    pub seed: &'a str,
    pub turn: usize,
    pub at: &'a str,
    pub minutes: f64,
}

impl crate::components::planning::planner::PreparedAdvance<'_> {
    /// Consume the checked snapshot; no caller can substitute a different state or context.
    pub(in crate::components::planning) fn advance(self) -> Result<(DramaState, RoundDecision)> {
        let (assessment, foreground, ctx, mut snapshot, reviews) = self.into_advance_parts();
        crate::components::turns::time::timestamp(ctx.at)?;
        if ctx.turn == 0 {
            return Err(invalid("turn numbers start at one"));
        }
        super::validate::check_boundary(&snapshot, &ctx)?;
        let candidates: Vec<_> = assessment
            .eligibility
            .iter()
            .map(|e| super::Candidate::at_boundary(e, foreground.contains(&e.actor)))
            .collect();
        let decision = snapshot.advance_inner(&ctx, assessment, &candidates, reviews)?;
        Ok((snapshot, decision))
    }
}
impl DramaState {
    fn advance_inner(
        &mut self,
        ctx: &DramaAdvanceContext<'_>,
        a: &super::InterventionAssessment,
        candidates: &[super::Candidate],
        reviews: Vec<super::DirectionReview<super::ReviewChecked>>,
    ) -> Result<RoundDecision> {
        let DramaAdvanceContext {
            config,
            turn,
            at,
            minutes,
            ..
        } = *ctx;
        if self.has_pending_ordinary_draw() {
            return Err(invalid(
                "pending ordinary draw must be resolved before advancing",
            ));
        }
        self.apply_reviews(reviews, turn);
        let mut trace = DramaTrace::new(ctx, a, self);
        trace.assessment.eligibility = candidates
            .iter()
            .map(super::Candidate::projection)
            .collect();
        self.replaced.clear();
        let leave = self.draw_departure_permissions(ctx, a, candidates);
        trace.draw_departure_permissions = leave.clone();
        let allow_event_design = !self.strongly_coupled();
        let payoff = (allow_event_design && a.block_new_reason.is_none())
            .then(|| self.creative.ready_hook().map(|h| h.id.clone()))
            .flatten();
        if payoff.is_some() {
            trace.skip = Some("ready payoff takes priority".into());
        } else if self.cooldown_remaining > 0 {
            self.cooldown_remaining -= 1;
            trace.skip = Some("cooldown".into());
        } else if a.block_new_reason.is_some() {
            trace.skip = Some("explicit player rejection/prohibition".into());
        } else if self.allocation_budget(config).remaining() == 0 {
            trace.skip = Some("direction capacity full".into());
        } else {
            let increment = *config.turn_pressure()
                + minutes.min(*config.minute_cap()) / *config.minutes_per_pressure();
            self.draw_ordinary(ctx, candidates, &leave, &mut trace, increment)?;
        }
        trace.pressure_after = self.pressure;
        trace.cooldown_after = self.cooldown_remaining;
        self.decided_at = Some(at.into());
        self.last_trace = Some(serde_json::to_value(trace)?);
        let target = if allow_event_design {
            payoff.map(CreativeTarget::Payoff).or_else(|| {
                self.directions
                    .iter()
                    .find(|d| d.core.created_turn == turn)
                    .map(|d| CreativeTarget::Comedy(d.core.id.clone()))
            })
        } else {
            None
        };
        Ok(RoundDecision {
            allow_event_design,
            target,
        })
    }
}
