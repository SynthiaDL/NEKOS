//! Committed deltas are consumed before planning actions based on current input.
use super::{
    CheckedRecognition, PlanningBoundaryId, Recognition, RecognitionChecked, Result,
    WorldPlanningSession, invalid,
};
use crate::components::planning::{
    PlanningTask,
    background::{BackgroundState, OffscreenActorState},
    drama,
};
use nekos_inference::types::{SchemaChecked, SchemaValue};
use schemars::JsonSchema;
use serde::Deserialize;
use std::collections::BTreeSet;

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct Entrance {
    actor: String,
    turn: usize,
    basis: String,
}
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct Exit {
    actor: String,
    turn: usize,
    basis: String,
    location: String,
    action: String,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(in crate::components::planning::planner) struct ForegroundDelta {
    entered: Vec<Entrance>,
    exited: Vec<Exit>,
}

impl ForegroundDelta {
    fn settle(self, session: &WorldPlanningSession<'_>) -> Result<BackgroundState> {
        let mut next = session.state.background.clone();
        let turns = session.unobserved()?;
        let evidence = |n: usize| -> Result<&str> {
            let n = u64::try_from(n).map_err(|_| invalid("foreground evidence out of range"))?;
            let idx = turns
                .binary_search_by_key(&n, |t| t.turn.turn_sequence)
                .map_err(|_| invalid("foreground change must cite newly committed turns"))?;
            Ok(&turns[idx].turn.end_time)
        };
        let mut actors = BTreeSet::new();
        for entry in self.entered {
            evidence(entry.turn)?;
            if entry.basis.trim().is_empty()
                || !actors.insert(entry.actor.clone())
                || next.actors.remove(&entry.actor).is_none()
            {
                return Err(invalid(
                    "entry requires a unique offscreen actor and committed basis",
                ));
            }
            next.foreground.push(entry.actor);
        }
        for exit in self.exited {
            let at = evidence(exit.turn)?;
            if exit.basis.trim().is_empty()
                || exit.location.trim().is_empty()
                || exit.action.trim().is_empty()
                || !actors.insert(exit.actor.clone())
                || !next.foreground.contains(&exit.actor)
            {
                return Err(invalid(
                    "exit requires a unique foreground actor, location, action and committed basis",
                ));
            }
            next.foreground.retain(|a| a != &exit.actor);
            next.actors.insert(
                exit.actor,
                OffscreenActorState::new(exit.location, exit.action, at),
            );
        }
        Ok(next)
    }
}

pub(crate) struct PendingSettlement {
    task: PlanningTask,
    value: SchemaValue<SchemaChecked>,
}
pub(crate) struct Settlement<State = PendingSettlement> {
    origin: PlanningBoundaryId,
    state: State,
}
pub(crate) struct Settled(Outcome);
enum Outcome {
    Scene(BackgroundState),
    Recognition(Box<CheckedRecognition>),
}
impl Settlement {
    pub(crate) fn new(
        session: &WorldPlanningSession<'_>,
        task: PlanningTask,
        value: SchemaValue<SchemaChecked>,
    ) -> Self {
        Self {
            origin: session.boundary,
            state: PendingSettlement { task, value },
        }
    }
    pub(crate) fn check(self, session: &WorldPlanningSession<'_>) -> Result<Settlement<Settled>> {
        if self.origin != session.boundary || session.output.is_some() {
            return Err(invalid("obsolete settlement boundary"));
        }
        let PendingSettlement { task, value: raw } = self.state;
        let state = match task {
            PlanningTask::Foreground => {
                Outcome::Scene(raw.decode::<ForegroundDelta>()?.settle(session)?)
            }
            PlanningTask::Events => {
                Outcome::Recognition(Box::new(session.prepare_events(raw.decode()?)?))
            }
            _ => return Err(invalid("unexpected settlement task")),
        };
        Ok(Settlement {
            origin: session.boundary,
            state: Settled(state),
        })
    }
}

impl Settlement<Settled> {
    pub(crate) fn apply(
        self,
        session: &mut WorldPlanningSession<'_>,
    ) -> Result<Option<Recognition<RecognitionChecked>>> {
        if session.boundary != self.origin || session.output.is_some() {
            return Err(invalid("obsolete settlement boundary"));
        }
        match self.state.0 {
            Outcome::Scene(scene) => {
                session.state.background = scene;
                Ok(None)
            }
            Outcome::Recognition(prepared) => {
                let CheckedRecognition::Events { creative, .. } = &*prepared else {
                    return Err(invalid("expected committed events"));
                };
                let state = session
                    .state
                    .drama
                    .as_mut()
                    .ok_or_else(|| invalid("missing drama state"))?;
                state.creative.clone_from(creative);
                session.motive_draw = Some(session.sample_motive()?);
                Ok(Some(Recognition {
                    state: RecognitionChecked {
                        origin: self.origin,
                        background: None,
                        prepared: *prepared,
                    },
                }))
            }
        }
    }
}
impl WorldPlanningSession<'_> {
    fn sample_motive(&self) -> Result<drama::MotiveDraw> {
        let creative = &self
            .state
            .drama
            .as_ref()
            .ok_or_else(|| invalid("missing drama state"))?
            .creative;
        let seed = self.selection_seed()?;
        let roll = drama::roll_f64(&seed, "background-motive");
        if roll >= self.policy.motive_probability {
            return Ok(drama::MotiveDraw::ProbabilityMiss { roll });
        }
        let turn = self.context.next_turn_number();
        let eligible = creative
            .hooks
            .iter()
            .filter(|h| {
                h.status == drama::events::HookStatus::Established
                    && h.created_turn < turn
                    && !h.is_time_dormant(&self.context.current_time)
                    && !creative.hook_plan_blocked(&h.id)
                    && h.payoff_backoff_until_turn
                        .is_none_or(|until| turn >= until)
            })
            .collect::<Vec<_>>();
        if eligible.is_empty() {
            return Ok(drama::MotiveDraw::NoCandidates { roll });
        }
        let (i, pick_roll) =
            drama::pick(&seed, "background-motive-choice", &vec![1; eligible.len()]);
        Ok(drama::MotiveDraw::Selected {
            roll,
            pick_roll,
            candidate_count: eligible.len(),
            hook_id: eligible[i].id.clone(),
        })
    }
}
