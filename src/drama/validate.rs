use super::advance::AdvanceCtx;
use super::{
    AppearanceBatch, BTreeSet, DramaConfig, InterventionAssessment, InterventionState, Result,
    invalid,
};

/// This token is created only after checking the assessment against this boundary.
pub(super) struct ValidatedAssessment<'a> {
    pub(super) assessment: &'a InterventionAssessment,
    pub(super) protected_actors: BTreeSet<String>,
}
impl InterventionAssessment {
    pub(super) fn validate_against<'a>(
        &'a self,
        state: &InterventionState,
        ctx: &AdvanceCtx<'_>,
    ) -> Result<ValidatedAssessment<'a>> {
        let AdvanceCtx {
            config,
            player,
            turn,
            minutes,
            window_turns,
            ..
        } = *ctx;
        let characters = config.characters();
        let a = self;
        let v = &config.intervention;
        if !minutes.is_finite()
            || minutes < 0.0
            || !state.pressure.is_finite()
            || state.pressure < 0.0
            || window_turns.len() > v.window
            || window_turns.iter().any(|t| *t == 0 || *t >= turn)
            || window_turns.windows(2).any(|w| w[0] >= w[1])
            || (window_turns.len() >= v.minimum_samples) != a.metrics.is_some()
        {
            return Err(invalid("invalid metric window, readiness, or pressure"));
        }
        if let Some(metrics) = &a.metrics {
            let expected: BTreeSet<_> =
                characters.iter().filter(|c| c.as_str() != player).collect();
            let actual: BTreeSet<_> = metrics.actors.iter().map(|m| &m.actor).collect();
            if expected != actual
                || actual.len() != metrics.actors.len()
                || metrics.actors.iter().any(|m| {
                    m.repeating()
                        && m.evidence
                            .iter()
                            .map(|e| e.turn)
                            .collect::<BTreeSet<_>>()
                            .len()
                            < 2
                })
                || metrics
                    .actors
                    .iter()
                    .flat_map(|m| &m.evidence)
                    .any(|e| !window_turns.contains(&e.turn))
            {
                return Err(invalid(
                    "metrics must cover every NPC once; repetition needs evidence from at least two window turns",
                ));
            }
        }
        if a.reviews.len() != state.directions().count()
            || state.directions().any(|d| {
                a.reviews
                    .iter()
                    .filter(|r| r.episode_id == d.episode.id)
                    .count()
                    != 1
            })
        {
            return Err(invalid(
                "reviews must cover every effective direction exactly once",
            ));
        }
        validate_eligibility(config, &a.eligibility, characters, player)?;
        if a.block_new_reason
            .as_ref()
            .is_some_and(|r| r.trim().is_empty())
        {
            return Err(invalid("empty block reason"));
        }
        let mut protected_actors: BTreeSet<String> = BTreeSet::new();
        for e in &a.eligibility {
            let mut active_ids = BTreeSet::new();
            for active in &e.active_facets {
                let facet = config
                    .facets
                    .iter()
                    .find(|f| f.id == active.facet_id && f.characters.contains(&e.actor))
                    .ok_or_else(|| invalid("unknown active actor/facet pair"))?;
                if !active_ids.insert(&active.facet_id)
                    || active.evidence.is_empty()
                    || active
                        .evidence
                        .iter()
                        .any(|c| c.turn == 0 || c.turn >= turn)
                {
                    return Err(invalid(
                        "active facets need unique IDs and committed evidence",
                    ));
                }
                if !facet.planner_interruptible {
                    protected_actors.insert(e.actor.clone());
                }
            }
        }
        Ok(ValidatedAssessment {
            assessment: self,
            protected_actors,
        })
    }
}

impl InterventionState {
    /// Only committed text is evidence; empty batches explicitly mean no recognizable facet.
    pub fn refresh_appearances(
        &mut self,
        config: &DramaConfig,
        batches: &[AppearanceBatch],
        committed: &[(usize, String)],
        player: &str,
    ) -> Result<()> {
        let d = &config.intervention.diversity;
        let pending: Vec<_> = committed
            .iter()
            .filter(|(n, _)| *n > self.appearances_through)
            .collect();
        if batches.len() != pending.len()
            || batches.iter().zip(&pending).any(|(b, (n, _))| b.turn != *n)
        {
            return Err(invalid(
                "appearance batches must cover each unobserved committed turn in order",
            ));
        }
        for batch in batches {
            let mut seen = BTreeSet::new();
            for item in &batch.facets {
                if item.actor == player
                    || !seen.insert((&item.actor, &item.facet_id))
                    || !config
                        .facets
                        .iter()
                        .any(|f| f.id == item.facet_id && f.characters.contains(&item.actor))
                {
                    return Err(invalid("appearance needs a unique compatible actor/facet"));
                }
            }
        }
        self.appearances.extend_from_slice(batches);
        if let Some(b) = batches.last() {
            self.appearances_through = b.turn;
        }
        let excess = self.appearances.len().saturating_sub(d.appearance_window);
        self.appearances.drain(..excess);
        Ok(())
    }
}

fn validate_eligibility(
    config: &DramaConfig,
    eligibility: &[super::Eligibility],
    characters: &[String],
    player: &str,
) -> Result<()> {
    let expected: BTreeSet<_> = characters.iter().filter(|c| c.as_str() != player).collect();
    let actual: BTreeSet<_> = eligibility.iter().map(|e| &e.actor).collect();
    if expected != actual || actual.len() != eligibility.len() {
        return Err(invalid(
            "eligibility must account for every NPC exactly once",
        ));
    }
    for e in eligibility {
        let mut excluded = BTreeSet::new();
        for x in &e.exclusions {
            if x.reason.trim().is_empty()
                || !excluded.insert(&x.facet_id)
                || !config
                    .facets
                    .iter()
                    .any(|f| f.id == x.facet_id && f.characters.contains(&e.actor))
            {
                return Err(invalid("invalid facet exclusion"));
            }
        }
    }
    Ok(())
}
