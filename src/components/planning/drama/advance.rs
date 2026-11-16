//! Atomic boundary advancement and ordinary casting orchestration.
use super::{DramaState, DramaTrace, Result, invalid};

#[derive(Debug, Clone, Default)]
pub(crate) struct RoundDecision {
    pub allow_event_design: bool,
    pub target: Option<CreativeTarget>,
}
#[derive(Debug, Clone)]
pub(crate) enum CreativeTarget {
    Comedy {
        direction_id: String,
        facet_comedy: crate::components::planning::creative::FacetComedyDraws,
    },
    Payoff(String),
    ReactiveComedy {
        hook_summary: String,
    },
    ComedyEscalation {
        gag_id: String,
    },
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
        let (assessment, foreground, ctx, mut snapshot, reviews, reactive_gate) =
            self.into_advance_parts();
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
        let decision = snapshot.advance_inner(
            &ctx,
            assessment,
            foreground,
            &candidates,
            reviews,
            reactive_gate.as_ref(),
        )?;
        Ok((snapshot, decision))
    }
}
impl DramaState {
    pub(super) fn advance_inner(
        &mut self,
        ctx: &DramaAdvanceContext<'_>,
        a: &super::InterventionAssessment,
        foreground: &[String],
        candidates: &[super::Candidate],
        reviews: Vec<super::DirectionReview<super::ReviewChecked>>,
        reactive_gate: Option<&super::events::ReactiveGateVerdict>,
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
        if let Some(gag) = self.creative.running_gag.as_ref()
            && gag.status == super::events::RunningGagStatus::Active
        {
            let reason = if !allow_event_design {
                Some("强活动耦合打断了连续笑点")
            } else if a.block_new_reason.is_some() {
                Some("玩家本轮明确拒绝或禁止新创作安排")
            } else if payoff.is_some() {
                Some("就绪伏笔回收优先，结束当前连续笑点")
            } else if !gag.actors.iter().any(|actor| foreground.contains(actor)) {
                Some("连续笑点核心角色已全部离开现场")
            } else {
                None
            };
            if let Some(reason) = reason {
                let mut gag = self.creative.running_gag.take().expect("checked");
                gag.pending_beat_review = false;
                gag.pending_resolution = false;
                gag.status = super::events::RunningGagStatus::Dropped;
                gag.end_reason = Some(reason.into());
                self.creative.ended_running_gags.push(gag);
            }
        }
        let escalation = (allow_event_design
            && config.event_designer().comedy_escalation.enabled
            && payoff.is_none()
            && a.block_new_reason.is_none())
        .then(|| {
            self.creative
                .running_gag
                .as_ref()
                .filter(|g| {
                    g.status == super::events::RunningGagStatus::Active && !g.pending_beat_review
                })
                .map(|g| g.id.clone())
        })
        .flatten();
        let mut fast_comedy = None;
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
            fast_comedy = self.draw_ordinary(
                ctx,
                candidates,
                &leave,
                &mut trace,
                increment,
                allow_event_design && escalation.is_none(),
            )?;
        }
        let target = if allow_event_design {
            payoff
                .map(CreativeTarget::Payoff)
                .or_else(|| escalation.map(|gag_id| CreativeTarget::ComedyEscalation { gag_id }))
                .or_else(|| {
                    fast_comedy.and_then(|facet_comedy| {
                        self.directions
                            .iter()
                            .find(|d| d.core.created_turn == turn)
                            .map(|d| CreativeTarget::Comedy {
                                direction_id: d.core.id.clone(),
                                facet_comedy,
                            })
                    })
                })
                .or_else(|| {
                    use rand::{Rng, SeedableRng, rngs::StdRng};
                    use sha2::{Digest, Sha256};

                    let reactive_cfg = &ctx.config.event_designer().reactive_comedy;
                    if !reactive_cfg.enabled {
                        return None;
                    }
                    let new_direction = self.has_pending_ordinary_draw()
                        || self
                            .directions
                            .iter()
                            .any(|d| d.core.created_turn == ctx.turn);
                    let skip = if self.creative.running_gag.is_some() {
                        Some("active_running_gag")
                    } else if new_direction {
                        Some("new_direction_installed")
                    } else if a.block_new_reason.is_some() {
                        Some("explicit_player_block")
                    } else if self.creative.reactive_cooldown_remaining > 0 {
                        Some("reactive_cooldown")
                    } else if !foreground.iter().any(|actor| actor != ctx.player) {
                        Some("no_non_player_npc")
                    } else {
                        match reactive_gate {
                            None => Some("gate_not_run"),
                            Some(g) if !g.should_trigger => Some("gate_rejected"),
                            Some(_) => None,
                        }
                    };
                    if let Some(reason) = skip {
                        if reactive_gate.is_some() {
                            trace.reactive_comedy = Some(super::trace::ReactiveComedyTrace {
                                gate: reactive_gate.cloned(),
                                probability: reactive_cfg.probability,
                                roll: None,
                                triggered: false,
                                skip: Some(reason.into()),
                            });
                        }
                        return None;
                    }
                    let gate = reactive_gate.expect("checked");
                    let mut rng = StdRng::from_seed(
                        Sha256::digest(format!("{}\nreactive-comedy-v1", ctx.seed)).into(),
                    );
                    let roll: f64 = rng.random();
                    let triggered = roll < reactive_cfg.probability;
                    trace.reactive_comedy = Some(super::trace::ReactiveComedyTrace {
                        gate: Some(gate.clone()),
                        probability: reactive_cfg.probability,
                        roll: Some(roll),
                        triggered,
                        skip: (!triggered).then(|| "probability_roll".into()),
                    });
                    triggered.then(|| CreativeTarget::ReactiveComedy {
                        hook_summary: gate.hook_summary.clone().expect("checked"),
                    })
                })
        } else {
            None
        };
        trace.pressure_after = self.pressure;
        trace.cooldown_after = self.cooldown_remaining;
        self.decided_at = Some(at.into());
        self.last_trace = Some(serde_json::to_value(trace)?);
        Ok(RoundDecision {
            allow_event_design,
            target,
        })
    }
}
