use super::time::ReleaseScope;
use super::{
    BTreeMap, BTreeSet, Candidate, ConfigChecked, DeparturePermission, DramaAdvanceContext,
    DramaConfig, DramaState, InterventionAssessment, pick,
};
impl DramaState {
    /// Minutes the activity started at `since` had run at the previous draw and now.
    pub(super) fn activity_minutes(
        &self,
        since: Option<&crate::components::planning::drama::activity::ActivityStart>,
        at: &str,
    ) -> (f64, f64) {
        let start = since.and_then(|s| s.at.as_deref().or(s.observed_at.as_deref()));
        let elapsed = |to: &str| -> Option<f64> {
            crate::components::planning::drama::time::minutes_between(start?, to)
                .map(|m| m.max(0.0))
        };
        match (elapsed(at), self.decided_at.as_deref()) {
            (Some(now), Some(previous)) => (elapsed(previous).unwrap_or(0.0).min(now), now),
            (Some(now), None) => (0.0, now),
            // Unknown start: count only the interval since the previous draw.
            (None, Some(previous)) => (
                0.0,
                crate::components::planning::drama::time::minutes_between(previous, at)
                    .map_or(0.0, |m| m.max(0.0)),
            ),
            (None, None) => (0.0, 0.0),
        }
    }

    /// Others sharing a latest-turn concrete activity with `actor`, the player included.
    pub(super) fn activity_partners(&self, actor: &str) -> BTreeSet<&String> {
        self.activities
            .current_activities()
            .filter(|s| s.participants.iter().any(|p| p == actor))
            .flat_map(|s| s.participants.iter().filter(|p| *p != actor))
            .collect()
    }

    /// What each NPC may do on her own initiative this beat: turn to someone else, judged on
    /// her most binding current activity, and walk away from her scene, judged on the
    /// scene's own length. Concrete activities use independently configured release rates;
    /// an unanswered request from a current partner still holds her.
    pub(super) fn draw_departure_permissions(
        &self,
        ctx: &DramaAdvanceContext<'_>,
        assessment: &InterventionAssessment,
        candidates: &[Candidate],
    ) -> BTreeMap<String, DeparturePermission> {
        let DramaAdvanceContext {
            config,
            player,
            seed,
            at: current_time,
            ..
        } = *ctx;
        let time = &config.intervention().activity_time;
        let held = |reason: String| DeparturePermission {
            turn_away: false,
            leave_scene: false,
            reason,
        };
        candidates
            .iter()
            .map(|e| {
                let actor = &e.facts().actor;
                let roll = |label: &str, p: u32| {
                    pick(
                        seed,
                        &format!("{label}-{actor}"),
                        &[u64::from(1000 - p), u64::from(p)],
                    )
                    .0 == 1
                };
                let activities: Vec<_> = self
                    .activities
                    .current_activities()
                    .filter(|s| s.participants.iter().any(|p| p == actor))
                    .map(|s| {
                        let estimate = s.since().map_or_else(|| s.estimate(), |x| x.estimate);
                        let (t1, t2) = self.activity_minutes(s.since(), current_time);
                        (s, estimate, t1, t2)
                    })
                    .collect();
                let partners = self.activity_partners(actor);
                let verdict = if !e.can_initiate() {
                    held("cannot act on her own".into())
                } else if let Some(r) = assessment
                    .pending_requests
                    .iter()
                    .find(|r| &r.to == actor && partners.contains(&r.from))
                {
                    held(format!("owes {} an answer: {}", r.from, r.request))
                } else {
                    let (turn_away, mut reason) = match activities
                        .iter()
                        .map(|(activity, estimate, t1, t2)| {
                            (
                                time.leave_permille(
                                    *estimate,
                                    *t1,
                                    *t2,
                                    ReleaseScope::activity(&activity.participants, player),
                                ),
                                *t2,
                            )
                        })
                        .min_by_key(|(p, _)| *p)
                    {
                        None => (true, "not in an activity".to_string()),
                        Some((p, minutes)) => (
                            roll("self-leave", p),
                            format!("activity running {minutes:.0} min, leave chance {p}‰"),
                        ),
                    };
                    let leave_scene = match self.activities.scene_of(actor) {
                        None => true,
                        Some(scene) => {
                            let (t1, t2) = self.activity_minutes(scene.since(), current_time);
                            let estimate =
                                scene.since().map_or_else(|| scene.estimate(), |x| x.estimate);
                            let p = time.leave_permille(estimate, t1, t2, ReleaseScope::Scene);
                            reason = format!(
                                "{reason}; scene \"{}\" running {t2:.0} min, leave chance {p}‰",
                                scene.matter
                            );
                            roll("scene-leave", p)
                        }
                    };
                    DeparturePermission {
                        turn_away,
                        leave_scene,
                        reason,
                    }
                };
                (actor.clone(), verdict)
            })
            .collect()
    }

    /// Per-mille counterpart weights for NPCs who are busy: unable to act (asleep) gets the
    /// floor; one in a recognized activity is approached as readily as her activity would have
    /// ended by now, and, by someone from outside her scene, as her scene would have.
    /// Free NPCs and the player are absent and keep full weight (1000).
    pub(super) fn partner_weights(
        &self,
        config: &DramaConfig<ConfigChecked>,
        eligibility: &[Candidate],
        at: &str,
        approacher: &str,
        player: &str,
    ) -> BTreeMap<String, u64> {
        let time = &config.intervention().activity_time;
        let approach =
            |since: Option<&crate::components::planning::drama::activity::ActivityStart>,
             fallback: crate::components::planning::drama::activity::Estimate,
             scope| {
                let (_, now) = self.activity_minutes(since, at);
                let estimate = since.map_or(fallback, |x| x.estimate);
                time.approach_permille(estimate, now, scope)
            };
        let approacher_scene = self.activities.scene_of(approacher);
        let mut busy = BTreeMap::new();
        for e in eligibility.iter().filter(|e| e.approachable()) {
            let weight = if e.can_initiate() {
                let scene = self
                    .activities
                    .scene_of(&e.facts().actor)
                    .filter(|s| approacher_scene != Some(*s))
                    .map(|s| approach(s.since(), s.estimate(), ReleaseScope::Scene));
                self.activities
                    .current_activities()
                    .filter(|s| s.participants.iter().any(|p| p == &e.facts().actor))
                    .map(|s| {
                        approach(
                            s.since(),
                            s.estimate(),
                            ReleaseScope::activity(&s.participants, player),
                        )
                    })
                    .chain(scene)
                    .min()
            } else {
                Some(time.approach_floor_permille())
            };
            if let Some(weight) = weight {
                busy.insert(e.facts().actor.clone(), u64::from(weight.max(1)));
            }
        }
        busy
    }
}
impl DramaState {
    pub(super) fn exclude_effective_facets(
        &self,
        eligibility: &mut [Candidate],
        turn: usize,
    ) {
        for entry in eligibility {
            let actor = entry.facts().actor.clone();
            for selection in self
                .directions()
                .flat_map(|d| {
                    d.core.selections.iter().filter(move |s| {
                        d.core.created_turn == turn
                            || s.realization.scale == super::realization::Scale::MultiBeat
                    })
                })
                .filter(|s| s.actor == actor)
            {
                if !entry.exclusions().contains(&selection.facet.id) {
                    entry.exclude_facet(selection.facet.id.clone());
                }
            }
        }
    }
}
