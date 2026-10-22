//! Atomic boundary advancement and ordinary casting orchestration.
use super::{BTreeSet, DramaState, DramaTrace, Result, invalid};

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
        let (assessment, foreground, ctx, mut snapshot, protected_actors, reviews) =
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
        let decision =
            snapshot.advance_inner(&ctx, assessment, &candidates, protected_actors, reviews)?;
        Ok((snapshot, decision))
    }
}
impl DramaState {
    /// Consume evidence only when ordinary casting actually adds pressure. The enclosing
    /// prepared snapshot makes errors, cancellation and rejected commits atomic.
    fn consume_persona_evidence(&mut self, assessment: &super::InterventionAssessment) -> bool {
        let mut fresh = false;
        for actor in assessment
            .metrics
            .iter()
            .flat_map(|metrics| &metrics.actors)
            .filter(|actor| actor.repeating())
        {
            if let Some(latest) = actor.evidence.iter().map(|evidence| evidence.turn).max() {
                let watermark = self
                    .persona_evidence_watermarks
                    .entry(actor.actor.clone())
                    .or_insert(self.persona_evidence_floor);
                if latest > *watermark {
                    *watermark = latest;
                    fresh = true;
                }
            }
        }
        fresh
    }

    fn advance_inner(
        &mut self,
        ctx: &DramaAdvanceContext<'_>,
        a: &super::InterventionAssessment,
        candidates: &[super::Candidate],
        mut protected_actors: BTreeSet<String>,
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
        self.apply_reviews(reviews, turn);
        self.window_turns = window_turns.to_vec();
        self.metrics.clone_from(&a.metrics);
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
        let mut trace = DramaTrace::new(ctx, a, self, repeating_actors, protected_actors.clone());
        trace.assessment.eligibility = candidates
            .iter()
            .map(super::Candidate::projection)
            .collect();
        self.replaced.clear();
        let leave = self.draw_departure_permissions(ctx, a, candidates, &protected_actors);
        trace.draw_departure_permissions = leave.clone();
        let setups = !self.strongly_coupled();
        let payoff = (setups && a.block_new_reason.is_none())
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
            let fresh_repetition = self.consume_persona_evidence(a);
            trace.repetition_pressure_increment = if fresh_repetition {
                config.intervention().persona_pressure
            } else {
                0.0
            };
            let increment = *config.turn_pressure()
                + minutes.min(*config.minute_cap()) / *config.minutes_per_pressure()
                + trace.repetition_pressure_increment;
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

#[cfg(test)]
mod evidence_tests {
    use super::*;
    use crate::components::planning::drama::{ActorMetrics, MetricEvidence, Metrics, Repetition};

    fn repetition(
        assessment: &mut super::super::InterventionAssessment,
        actor: &str,
        turns: &[usize],
    ) {
        let metrics = assessment
            .metrics
            .get_or_insert_with(|| Metrics { actors: vec![] });
        metrics.actors.retain(|entry| entry.actor != actor);
        metrics.actors.push(ActorMetrics {
            actor: actor.into(),
            persona_facets: Repetition::MostlyRepeating,
            evidence: turns
                .iter()
                .map(|turn| MetricEvidence { turn: *turn })
                .collect(),
        });
    }

    #[test]
    fn old_evidence_cannot_be_recharged_by_reordering_subsets_or_label_reappearance() {
        let (_, mut assessment, _) = super::super::tests::intervention_fixture();
        let mut state = DramaState::default();
        repetition(&mut assessment, "a", &[1, 3, 2]);
        assert!(state.consume_persona_evidence(&assessment));
        for turns in [&[3, 2, 1][..], &[1, 3], &[1, 2]] {
            repetition(&mut assessment, "a", turns);
            assert!(!state.consume_persona_evidence(&assessment));
        }
        assessment.metrics = None;
        assert!(!state.consume_persona_evidence(&assessment));
        repetition(&mut assessment, "a", &[1, 3]);
        assert!(!state.consume_persona_evidence(&assessment));
        state.pressure = 0.0;
        repetition(&mut assessment, "a", &[3, 4]);
        assert!(state.consume_persona_evidence(&assessment));
        assert_eq!(state.persona_evidence_watermarks["a"], 4);
    }

    #[test]
    fn each_actor_consumes_fresh_evidence_and_migration_floor_blocks_old_evidence() {
        let (_, mut assessment, _) = super::super::tests::intervention_fixture();
        let mut state = DramaState {
            persona_evidence_floor: 10,
            ..Default::default()
        };
        repetition(&mut assessment, "a", &[8, 10]);
        assert!(!state.consume_persona_evidence(&assessment));
        repetition(&mut assessment, "a", &[10, 11]);
        repetition(&mut assessment, "b", &[10, 12]);
        assert!(state.consume_persona_evidence(&assessment));
        assert_eq!(state.persona_evidence_watermarks["a"], 11);
        assert_eq!(state.persona_evidence_watermarks["b"], 12);
        assert!(!state.consume_persona_evidence(&assessment));
        let mut branch = state.clone();
        repetition(&mut assessment, "b", &[12, 13]);
        assert!(branch.consume_persona_evidence(&assessment));
        assert_eq!(state.persona_evidence_watermarks["b"], 12);
    }
}
