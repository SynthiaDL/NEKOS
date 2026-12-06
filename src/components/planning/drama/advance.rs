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
        required_actors: Vec<String>,
        pending_requests: Vec<super::activity::PendingRequest>,
    },
    ComedyEscalation {
        gag_id: String,
    },
    Environment {
        trigger_kind: super::events::EnvironmentTriggerKind,
        departure_tier: super::events::EnvironmentTier,
    },
    WishSurface {
        wish_id: String,
        surface_mode: super::events::WishSurfaceMode,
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
        let (
            assessment,
            foreground,
            ctx,
            mut snapshot,
            reviews,
            turn_tone,
            environment_gate,
            wish_gate,
            wish_seed_trace,
            scene_transition,
        ) = self.into_advance_parts();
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
        let decision = snapshot.advance_round_state(
            &ctx,
            assessment,
            foreground,
            &candidates,
            reviews,
            AdvanceGates {
                turn_tone: turn_tone.as_ref(),
                environment: environment_gate.as_ref(),
                wish: wish_gate.as_ref(),
                wish_seed_trace,
                scene_transition,
            },
        )?;
        Ok((snapshot, decision))
    }
}

pub(super) struct AdvanceGates<'a> {
    pub turn_tone: Option<&'a super::events::TurnToneVerdict>,
    pub environment: Option<&'a super::events::EnvironmentGateVerdict>,
    pub wish: Option<&'a super::events::WishGateVerdict>,
    pub wish_seed_trace: Option<super::wish::WishSeedTrace>,
    pub scene_transition: bool,
}

impl DramaState {
    pub(super) fn advance_round_state(
        &mut self,
        ctx: &DramaAdvanceContext<'_>,
        a: &super::InterventionAssessment,
        foreground: &[String],
        candidates: &[super::Candidate],
        reviews: Vec<super::DirectionReview<super::ReviewChecked>>,
        gates: AdvanceGates<'_>,
    ) -> Result<RoundDecision> {
        let turn_tone = gates.turn_tone;
        let environment_gate = gates.environment;
        let wish_gate = gates.wish;
        let wish_seed_trace = gates.wish_seed_trace;
        let scene_transition = gates.scene_transition;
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
        trace.turn_tone = turn_tone.cloned();
        trace.assessment.eligibility = candidates
            .iter()
            .map(super::Candidate::projection)
            .collect();
        self.replaced.clear();
        let leave = self.draw_departure_permissions(ctx, a, candidates);
        trace.draw_departure_permissions = leave.clone();
        let allow_event_design = !self.strongly_coupled();
        if let Some(gag) = self.creative.running_gag.as_ref()
            && gag.status == super::events::RunningGagStatus::Active
        {
            let reason = if !allow_event_design {
                Some("强活动耦合打断了连续笑点")
            } else if a.block_new_reason.is_some() {
                Some("玩家本轮明确拒绝或禁止新创作安排")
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
        let reactive_target = (allow_event_design
            && escalation.is_none()
            && a.block_new_reason.is_none())
        .then(|| {
            self.draw_reactive_comedy(
                ctx,
                a,
                foreground,
                turn_tone,
                scene_transition,
                &mut trace,
            )
        })
        .flatten();
        let payoff = (allow_event_design
            && escalation.is_none()
            && reactive_target.is_none()
            && a.block_new_reason.is_none()
            && foreground.iter().any(|actor| actor != ctx.player))
        .then(|| self.creative.ready_hook(turn).map(|h| h.id.clone()))
        .flatten();
        let increment = *config.turn_pressure()
            + minutes.min(*config.minute_cap()) / *config.minutes_per_pressure();
        let can_draw_ordinary = self.cooldown_remaining == 0
            && a.block_new_reason.is_none()
            && self.allocation_budget(config).remaining() > 0;
        let high_pressure_ordinary = payoff.is_some()
            && can_draw_ordinary
            && self.pressure + increment
                >= config.event_designer().payoff.ordinary_priority_pressure;
        let mut environment_target = None;
        if allow_event_design
            && escalation.is_none()
            && reactive_target.is_none()
            && payoff.is_none()
            && a.block_new_reason.is_none()
            && config.event_designer().environment.enabled
        {
            environment_target =
                self.draw_environment(ctx, turn_tone, environment_gate, &mut trace);
        }
        let wish_target = if config.event_designer().wish.enabled {
            let wish_blocked_reason = if !allow_event_design {
                Some("strong_activity_coupling")
            } else if escalation.is_some() {
                Some("comedy_escalation_priority")
            } else if reactive_target.is_some() {
                Some("reactive_comedy_priority")
            } else if high_pressure_ordinary {
                Some("high_pressure_ordinary_priority")
            } else if payoff.is_some() {
                Some("ready_payoff_priority")
            } else if environment_target.is_some() {
                Some("environment_priority")
            } else if a.block_new_reason.is_some() {
                Some("explicit_player_block")
            } else if turn_tone.is_some_and(|t| t.tone_category.blocks_wish()) {
                Some("turn_tone_blocked")
            } else {
                None
            };
            self.draw_wish(
                ctx,
                foreground,
                wish_gate,
                wish_seed_trace,
                wish_blocked_reason,
                &mut trace,
            )
        } else {
            None
        };
        let allow_facet_comedy = allow_event_design
            && escalation.is_none()
            && turn_tone.is_none_or(|t| t.tone_category.allows_facet_comedy());
        let mut fast_comedy = None;
        let mut high_pressure_installed = false;
        if reactive_target.is_some() {
            trace.skip = Some("reactive comedy takes priority".into());
        } else if high_pressure_ordinary {
            fast_comedy = self.draw_ordinary(
                ctx,
                candidates,
                &leave,
                &mut trace,
                increment,
                allow_facet_comedy,
            )?;
            high_pressure_installed = self.has_pending_ordinary_draw()
                || self.directions.iter().any(|d| d.core.created_turn == turn);
        } else if payoff.is_some() {
            if can_draw_ordinary {
                self.pressure += increment;
                if !self.pressure.is_finite() {
                    return Err(invalid("pressure overflow"));
                }
                trace.increment = increment;
            }
            trace.skip = Some("ready payoff takes priority".into());
        } else if environment_target.is_some() {
            trace.skip = Some("environment intervention takes priority".into());
        } else if wish_target.is_some() {
            trace.skip = Some("character wish takes priority".into());
        } else if self.cooldown_remaining > 0 {
            self.cooldown_remaining -= 1;
            trace.skip = Some("cooldown".into());
        } else if a.block_new_reason.is_some() {
            trace.skip = Some("explicit player rejection/prohibition".into());
        } else if self.allocation_budget(config).remaining() == 0 {
            trace.skip = Some("direction capacity full".into());
        } else {
            fast_comedy = self.draw_ordinary(
                ctx,
                candidates,
                &leave,
                &mut trace,
                increment,
                allow_facet_comedy,
            )?;
        }
        let target = if !allow_event_design {
            None
        } else if let Some(gag_id) = escalation {
            Some(CreativeTarget::ComedyEscalation { gag_id })
        } else if let Some(reactive) = reactive_target {
            Some(reactive)
        } else if high_pressure_installed {
            if let Some(facet_comedy) = fast_comedy
                && let Some(direction) = self.directions.iter().find(|d| d.core.created_turn == turn)
            {
                Some(CreativeTarget::Comedy {
                    direction_id: direction.core.id.clone(),
                    facet_comedy,
                })
            } else {
                None
            }
        } else if let Some(hook_id) = payoff {
            Some(CreativeTarget::Payoff(hook_id))
        } else if let Some(environment) = environment_target {
            Some(environment)
        } else if let Some(wish) = wish_target {
            Some(wish)
        } else if let Some(facet_comedy) = fast_comedy
            && let Some(direction) = self.directions.iter().find(|d| d.core.created_turn == turn)
        {
            Some(CreativeTarget::Comedy {
                direction_id: direction.core.id.clone(),
                facet_comedy,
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

    fn draw_reactive_comedy(
        &self,
        ctx: &DramaAdvanceContext<'_>,
        assessment: &super::InterventionAssessment,
        foreground: &[String],
        turn_tone: Option<&super::events::TurnToneVerdict>,
        scene_transition: bool,
        trace: &mut DramaTrace,
    ) -> Option<CreativeTarget> {
        let reactive_cfg = &ctx.config.event_designer().reactive_comedy;
        if !reactive_cfg.enabled {
            return None;
        }
        let skip = if self.creative.running_gag.is_some() {
            Some("active_running_gag")
        } else if assessment.block_new_reason.is_some() {
            Some("explicit_player_block")
        } else if !foreground.iter().any(|actor| actor != ctx.player) {
            Some("no_non_player_npc")
        } else {
            match turn_tone {
                None => Some("turn_tone_not_run"),
                Some(t) if !t.tone_category.allows_reactive_comedy() => Some("turn_tone_blocked"),
                Some(_)
                    if assessment
                        .required_actors
                        .iter()
                        .any(|actor| !foreground.contains(actor)) =>
                {
                    Some("required_actor_offscreen")
                }
                Some(_) if assessment.required_actors.is_empty() && scene_transition => {
                    Some("scene_transition")
                }
                Some(_) => None,
            }
        };
        if let Some(reason) = skip {
            if turn_tone.is_some() {
                trace.reactive_comedy = Some(super::trace::ReactiveComedyTrace {
                    turn_tone: turn_tone.cloned(),
                    probability: reactive_cfg.probability,
                    roll: None,
                    triggered: false,
                    skip: Some(reason.into()),
                });
            }
            return None;
        }
        let tone = turn_tone.expect("checked");
        let roll = super::roll_f64(ctx.seed, "reactive-comedy-v1");
        let triggered = roll < reactive_cfg.probability;
        trace.reactive_comedy = Some(super::trace::ReactiveComedyTrace {
            turn_tone: Some(tone.clone()),
            probability: reactive_cfg.probability,
            roll: Some(roll),
            triggered,
            skip: (!triggered).then(|| "probability_roll".into()),
        });
        triggered.then(|| CreativeTarget::ReactiveComedy {
            required_actors: assessment.required_actors.clone(),
            pending_requests: assessment
                .pending_requests
                .iter()
                .filter(|request| {
                    foreground.contains(&request.from) && foreground.contains(&request.to)
                })
                .cloned()
                .collect(),
        })
    }

    fn draw_environment(
        &mut self,
        ctx: &DramaAdvanceContext<'_>,
        turn_tone: Option<&super::events::TurnToneVerdict>,
        environment_gate: Option<&super::events::EnvironmentGateVerdict>,
        trace: &mut DramaTrace,
    ) -> Option<CreativeTarget> {
        let env_cfg = &ctx.config.event_designer().environment;
        let pressure_before = self.creative.environment_pressure;
        let cooldown_before = self.creative.environment_cooldown_remaining;

        if turn_tone.is_some_and(|t| t.tone_category.blocks_environment()) {
            trace.environment = Some(super::trace::EnvironmentDrawTrace {
                gate: environment_gate.cloned(),
                pressure_before,
                cooldown_before,
                increment: 0.0,
                probability: 0.0,
                roll: None,
                triggered: false,
                tier_probability: None,
                tier_roll: None,
                departure_tier: None,
                skip: Some("turn_tone_blocked".into()),
                pressure_after: pressure_before,
            });
            return None;
        }

        let Some(gate) = environment_gate else {
            trace.environment = Some(super::trace::EnvironmentDrawTrace {
                gate: None,
                pressure_before,
                cooldown_before,
                increment: 0.0,
                probability: 0.0,
                roll: None,
                triggered: false,
                tier_probability: None,
                tier_roll: None,
                departure_tier: None,
                skip: Some("gate_not_run".into()),
                pressure_after: pressure_before,
            });
            return None;
        };

        let (increment, probability, label) = match gate.trigger_kind {
            super::events::EnvironmentTriggerKind::None => {
                trace.environment = Some(super::trace::EnvironmentDrawTrace {
                    gate: Some(gate.clone()),
                    pressure_before,
                    cooldown_before,
                    increment: 0.0,
                    probability: 0.0,
                    roll: None,
                    triggered: false,
                    tier_probability: None,
                    tier_roll: None,
                    departure_tier: None,
                    skip: Some("gate_rejected".into()),
                    pressure_after: pressure_before,
                });
                return None;
            }
            super::events::EnvironmentTriggerKind::Entry => {
                (0.0, env_cfg.entry_probability, "environment-entry-v1")
            }
            super::events::EnvironmentTriggerKind::MidScene => {
                if cooldown_before > 0 {
                    trace.environment = Some(super::trace::EnvironmentDrawTrace {
                        gate: Some(gate.clone()),
                        pressure_before,
                        cooldown_before,
                        increment: 0.0,
                        probability: 0.0,
                        roll: None,
                        triggered: false,
                        tier_probability: None,
                        tier_roll: None,
                        departure_tier: None,
                        skip: Some("environment_cooldown".into()),
                        pressure_after: pressure_before,
                    });
                    return None;
                }
                let inc = env_cfg.turn_pressure
                    + ctx.minutes.min(env_cfg.minute_cap) / env_cfg.minutes_per_pressure;
                self.creative.environment_pressure += inc;
                let prob =
                    (self.creative.environment_pressure / env_cfg.probability_divisor).min(1.0);
                (inc, prob, "environment-mid-v1")
            }
        };

        let roll = super::roll_f64(ctx.seed, label);
        let triggered = roll < probability;
        if !triggered {
            trace.environment = Some(super::trace::EnvironmentDrawTrace {
                gate: Some(gate.clone()),
                pressure_before,
                cooldown_before,
                increment,
                probability,
                roll: Some(roll),
                triggered: false,
                tier_probability: None,
                tier_roll: None,
                departure_tier: None,
                skip: Some("probability_roll".into()),
                pressure_after: self.creative.environment_pressure,
            });
            return None;
        }

        let tier_roll = super::roll_f64(ctx.seed, "environment-tier-v1");
        let departure_tier = if tier_roll < env_cfg.offbeat_probability {
            super::events::EnvironmentTier::Offbeat
        } else {
            super::events::EnvironmentTier::Everyday
        };
        trace.environment = Some(super::trace::EnvironmentDrawTrace {
            gate: Some(gate.clone()),
            pressure_before,
            cooldown_before,
            increment,
            probability,
            roll: Some(roll),
            triggered: true,
            tier_probability: Some(env_cfg.offbeat_probability),
            tier_roll: Some(tier_roll),
            departure_tier: Some(departure_tier),
            skip: None,
            pressure_after: self.creative.environment_pressure,
        });
        Some(CreativeTarget::Environment {
            trigger_kind: gate.trigger_kind,
            departure_tier,
        })
    }

    fn draw_wish(
        &mut self,
        ctx: &DramaAdvanceContext<'_>,
        foreground: &[String],
        wish_gate: Option<&super::events::WishGateVerdict>,
        seed_trace: Option<super::wish::WishSeedTrace>,
        blocked_reason: Option<&'static str>,
        trace: &mut DramaTrace,
    ) -> Option<CreativeTarget> {
        use super::events::{SelectedWish, WishStatus, WishSurfaceMode};

        let wish_cfg = &ctx.config.event_designer().wish;
        let mut aged_expired_ids = Vec::new();
        for w in &mut self.creative.wishes {
            if w.status == WishStatus::Dormant
                && ctx.turn.saturating_sub(w.origin_turn) >= wish_cfg.max_dormant_turns
            {
                w.status = WishStatus::Expired;
                w.closed_reason = Some("长期未找到合适浮现时机，自动过期".into());
                aged_expired_ids.push(w.id.clone());
            }
        }
        let mut gate_expired_ids = Vec::new();
        if let Some(gate) = wish_gate {
            for id in gate.expired_wish_ids() {
                if let Some(w) = self
                    .creative
                    .wishes
                    .iter_mut()
                    .find(|w| w.id == id && w.status == WishStatus::Dormant)
                {
                    w.status = WishStatus::Expired;
                    w.closed_reason = Some("正文已自然涉及或前提不再成立，自动过期".into());
                    gate_expired_ids.push(id.to_owned());
                }
            }
        }

        let pressure_before = self.creative.wish_pressure;
        let cooldown_before = self.creative.wish_cooldown_remaining;
        let mut record_skip = |reason: &str,
                               increment: f64,
                               probability: f64,
                               roll: Option<f64>,
                               filtered_out_ids: Vec<String>,
                               pressure_after: f64,
                               cooldown_after: usize| {
            trace.wish = Some(super::trace::WishDrawTrace {
                seed: seed_trace.clone(),
                gate: wish_gate.cloned(),
                aged_expired_ids: aged_expired_ids.clone(),
                gate_expired_ids: gate_expired_ids.clone(),
                filtered_out_ids,
                pressure_before,
                cooldown_before,
                increment,
                probability,
                roll,
                triggered: false,
                pick_roll: None,
                selected_wish_id: None,
                surface_mode: None,
                skip: Some(reason.into()),
                pressure_after,
                cooldown_after,
            });
        };

        if self.creative.wish_cooldown_remaining > 0 {
            self.creative.wish_cooldown_remaining -= 1;
            record_skip(
                "wish_cooldown",
                0.0,
                0.0,
                None,
                Vec::new(),
                pressure_before,
                self.creative.wish_cooldown_remaining,
            );
            return None;
        }
        if let Some(reason) = blocked_reason {
            if seed_trace.is_some()
                || wish_gate.is_some()
                || !aged_expired_ids.is_empty()
                || !gate_expired_ids.is_empty()
            {
                record_skip(
                    reason,
                    0.0,
                    0.0,
                    None,
                    Vec::new(),
                    pressure_before,
                    cooldown_before,
                );
            }
            return None;
        }
        let Some(gate) = wish_gate else {
            if seed_trace.is_some() || !aged_expired_ids.is_empty() || !gate_expired_ids.is_empty()
            {
                record_skip(
                    "gate_not_run",
                    0.0,
                    0.0,
                    None,
                    Vec::new(),
                    pressure_before,
                    cooldown_before,
                );
            }
            return None;
        };

        let gate_eligible = gate.eligible_wishes();
        let mut eligible = Vec::new();
        let mut filtered_out_ids = Vec::new();
        for item in &gate_eligible {
            let Some(wish) = self
                .creative
                .wishes
                .iter()
                .find(|w| w.id == item.id && w.status == WishStatus::Dormant)
            else {
                filtered_out_ids.push(item.id.clone());
                continue;
            };
            let owner_ok = foreground.contains(&wish.owner);
            let partner_ok = match (item.surface_mode, wish.preferred_partner.as_deref()) {
                (WishSurfaceMode::ActNow, Some(partner)) => {
                    crate::components::planning::background::pair_in_scene(
                        foreground,
                        ctx.player,
                        &wish.owner,
                        partner,
                    )
                }
                _ => owner_ok,
            };
            if owner_ok && partner_ok {
                eligible.push(item);
            } else {
                filtered_out_ids.push(item.id.clone());
            }
        }
        if eligible.is_empty() {
            let reason = if gate_eligible.is_empty() {
                "gate_rejected"
            } else {
                "filtered_out_by_foreground"
            };
            record_skip(
                reason,
                0.0,
                0.0,
                None,
                filtered_out_ids,
                pressure_before,
                cooldown_before,
            );
            return None;
        }

        let increment = wish_cfg.turn_pressure
            + ctx.minutes.min(wish_cfg.minute_cap) / wish_cfg.minutes_per_pressure;
        self.creative.wish_pressure += increment;
        let probability = (self.creative.wish_pressure / wish_cfg.probability_divisor).min(1.0);
        let roll = super::roll_f64(ctx.seed, "wish-surface-v1");
        if roll >= probability {
            record_skip(
                "probability_roll",
                increment,
                probability,
                Some(roll),
                filtered_out_ids,
                self.creative.wish_pressure,
                cooldown_before,
            );
            return None;
        }

        let weights = vec![1u64; eligible.len()];
        let (idx, pick_roll) = super::pick(ctx.seed, "wish-surface-pick-v1", &weights);
        let chosen = eligible[idx];
        let wish = self
            .creative
            .wishes
            .iter_mut()
            .find(|w| w.id == chosen.id)
            .expect("eligible wish checked");
        wish.status = WishStatus::Surfaced;
        wish.surfaced_turn = Some(ctx.turn);
        self.creative.selected_wish = Some(SelectedWish {
            wish_id: chosen.id.clone(),
            surface_mode: chosen.surface_mode,
        });
        trace.wish = Some(super::trace::WishDrawTrace {
            seed: seed_trace,
            gate: Some(gate.clone()),
            aged_expired_ids,
            gate_expired_ids,
            filtered_out_ids,
            pressure_before,
            cooldown_before,
            increment,
            probability,
            roll: Some(roll),
            triggered: true,
            pick_roll: Some(pick_roll),
            selected_wish_id: Some(chosen.id.clone()),
            surface_mode: Some(chosen.surface_mode),
            skip: None,
            pressure_after: self.creative.wish_pressure,
            cooldown_after: cooldown_before,
        });
        Some(CreativeTarget::WishSurface {
            wish_id: chosen.id.clone(),
            surface_mode: chosen.surface_mode,
        })
    }
}
