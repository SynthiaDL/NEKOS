use super::{
    AppearanceBatch, BTreeSet, ConfigChecked, DramaConfig, DramaState, InterventionAssessment,
    Result, advance::DramaAdvanceContext, invalid,
};

/// Assessment acceptance is a one-way transition; only checked values can advance drama.
pub struct Assessment<'a, State = crate::contracts::state::Unchecked> {
    pub(crate) assessment: &'a InterventionAssessment,
    pub(crate) state: State,
}
pub struct AssessmentChecked<'a> {
    pub(crate) context: DramaAdvanceContext<'a>,
    pub(crate) snapshot: DramaState,
    pub(crate) checks: AdvanceChecks,
}
pub(crate) struct AdvanceChecks {
    pub(crate) protected_actors: BTreeSet<String>,
    pub(crate) required_actors: BTreeSet<String>,
    pub(crate) reviews: Vec<super::lifecycle::DirectionReview<super::lifecycle::ReviewChecked>>,
}
impl<'a> Assessment<'a> {
    pub fn new(assessment: &'a InterventionAssessment) -> Self {
        Self {
            assessment,
            state: crate::contracts::state::Unchecked,
        }
    }
    pub fn check(
        self,
        state: &DramaState,
        ctx: DramaAdvanceContext<'a>,
    ) -> Result<Assessment<'a, AssessmentChecked<'a>>> {
        let mut snapshot = state.clone();
        snapshot.expire_single_beat(ctx.turn);
        let state = &snapshot;
        let a = self.assessment;
        let protected_actors = validate_persona(ctx.config, &a.eligibility, ctx.player, ctx.turn)?;
        let required_actors =
            validate_required_actors(&a.required_actors, ctx.config.characters(), ctx.player)?;
        if let Some(metrics) = &a.metrics {
            metrics.validate(ctx.config, ctx.player, ctx.window_turns)?;
        }
        if a.reviews.len() != state.directions().count()
            || state.directions().any(|d| {
                a.reviews
                    .iter()
                    .filter(|r| r.episode_id == d.core.id)
                    .count()
                    != 1
            })
        {
            return Err(invalid(
                "reviews must cover every effective direction exactly once",
            ));
        }
        if a.block_new_reason
            .as_ref()
            .is_some_and(|r| r.trim().is_empty())
        {
            return Err(invalid("empty block reason"));
        }
        let reviews = state
            .directions()
            .map(|d| {
                let review = a
                    .reviews
                    .iter()
                    .find(|r| r.episode_id == d.core.id)
                    .expect("checked review coverage");
                super::DirectionReview::new(review.clone()).check(&d.core, ctx.turn)
            })
            .collect::<Result<_>>()?;
        Ok(Assessment {
            assessment: a,
            state: AssessmentChecked {
                context: ctx,
                snapshot,
                checks: AdvanceChecks {
                    protected_actors,
                    required_actors,
                    reviews,
                },
            },
        })
    }
}
/// Aggregate conditions depend on the complete batch and are checked once at advancement.
pub(super) fn check_boundary(
    state: &DramaState,
    a: &InterventionAssessment,
    ctx: &DramaAdvanceContext<'_>,
) -> Result<()> {
    let v = &ctx.config.config.intervention;
    if !ctx.minutes.is_finite()
        || ctx.minutes < 0.0
        || !state.pressure.is_finite()
        || state.pressure < 0.0
        || ctx.window_turns.len() > v.window
        || ctx.window_turns.iter().any(|t| *t == 0 || *t >= ctx.turn)
        || ctx.window_turns.windows(2).any(|w| w[0] >= w[1])
        || (ctx.window_turns.len() >= v.minimum_samples) != a.metrics.is_some()
    {
        return Err(invalid("invalid metric window, readiness, or pressure"));
    }
    Ok(())
}

impl DramaState {
    pub fn validate_appearances(
        &self,
        config: &DramaConfig<ConfigChecked>,
        batches: &[AppearanceBatch],
        committed: &[(usize, String)],
        player: &str,
    ) -> Result<()> {
        let pending: Vec<_> = committed
            .iter()
            .filter(|(n, _)| *n > self.appearances_through_turn)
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
                        .facets()
                        .iter()
                        .any(|f| f.id == item.facet_id && f.characters.contains(&item.actor))
                {
                    return Err(invalid("appearance needs a unique compatible actor/facet"));
                }
            }
        }
        Ok(())
    }
    /// Only committed text is evidence; empty batches explicitly mean no recognizable facet.
    pub fn refresh_appearances(
        &mut self,
        config: &DramaConfig<ConfigChecked>,
        batches: &[AppearanceBatch],
        committed: &[(usize, String)],
        player: &str,
    ) -> Result<()> {
        self.validate_appearances(config, batches, committed, player)?;
        let d = &config.config.intervention.diversity;
        self.appearances.extend_from_slice(batches);
        if let Some(b) = batches.last() {
            self.appearances_through_turn = b.turn;
        }
        let excess = self.appearances.len().saturating_sub(d.appearance_window);
        self.appearances.drain(..excess);
        Ok(())
    }
}

fn validate_eligibility(
    config: &DramaConfig<ConfigChecked>,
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
                    .facets()
                    .iter()
                    .any(|f| f.id == x.facet_id && f.characters.contains(&e.actor))
            {
                return Err(invalid("invalid facet exclusion"));
            }
        }
    }
    Ok(())
}

impl super::Metrics {
    pub fn validate(
        &self,
        config: &super::DramaConfig<super::ConfigChecked>,
        player: &str,
        window_turns: &[usize],
    ) -> Result<()> {
        let characters = config.characters();
        let metrics = self;
        {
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
        Ok(())
    }
}
pub fn validate_persona(
    config: &super::DramaConfig<super::ConfigChecked>,
    eligibility: &[super::Eligibility],
    player: &str,
    turn: usize,
) -> Result<BTreeSet<String>> {
    validate_eligibility(config, eligibility, config.characters(), player)?;
    let mut protected_actors: BTreeSet<String> = BTreeSet::new();
    for e in eligibility {
        let mut active_ids = BTreeSet::new();
        for active in &e.active_facets {
            let facet = config
                .facets()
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
    Ok(protected_actors)
}

pub fn validate_required_actors(
    entries: &[super::topology::RequiredActor],
    characters: &[String],
    player: &str,
) -> Result<BTreeSet<String>> {
    let mut required = BTreeSet::new();
    for entry in entries {
        if entry.actor == player
            || !characters.contains(&entry.actor)
            || !required.insert(entry.actor.clone())
            || entry.reason.trim().is_empty()
        {
            return Err(invalid(
                "required actors need unique NPCs and concrete participation reasons",
            ));
        }
    }
    Ok(required)
}
