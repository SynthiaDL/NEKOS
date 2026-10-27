//! Model result interpretation and draw-scoped characterization applicability.
use super::identity::PlanningBoundaryId;
use super::{
    prepared::{CallEvent, PlanningCallExecutor, PreparedOutput},
    tasks::{CharacterizationsResult, PlanningRequest, RecognitionResult},
};
use crate::components::error::Error as ComponentError;
use crate::{Result, components::planning::WorldPlanningSession};

pub(crate) struct Recognizing<'a> {
    pub(crate) planner: &'a WorldPlanningSession<'a>,
}
impl Recognizing<'_> {
    pub(crate) async fn background<C: crate::inference::types::StructuredClient + ?Sized>(
        &self,
        call: &PlanningCallExecutor<'_, C>,
        task: &PlanningRequest,
        raw: PreparedOutput,
        events: &mut Vec<CallEvent>,
    ) -> Result<super::Background<super::BackgroundChecked>> {
        call.finish(task, raw, events, |raw| {
            let value = raw.decode()?;
            self.planner.check_background(super::Background::new(value))
        })
        .await
    }
    pub(crate) async fn recognize<C: crate::inference::types::StructuredClient + ?Sized>(
        &self,
        call: &PlanningCallExecutor<'_, C>,
        task: &PlanningRequest,
        raw: PreparedOutput,
        background: &super::Background<super::BackgroundChecked>,
        events: &mut Vec<CallEvent>,
    ) -> Result<super::Recognition<super::RecognitionChecked>> {
        call.finish(task, raw, events, |raw| {
            let value = raw.decode_with(|value| RecognitionResult::decode(task.task, value))?;
            self.planner
                .check_recognition(super::Recognition::new(value), background)
        })
        .await
    }
}
pub(crate) struct CharacterizationTemplate {
    offered: Vec<crate::components::planning::characterization::Candidate>,
    snapshot: super::planner::requests::CharacterizationSnapshot,
}
pub(crate) struct DrawCharacterizations {
    pub(crate) task: PlanningRequest,
    ids: Vec<String>,
    origin: PlanningBoundaryId,
}
pub(crate) struct DrawVerdicts<State = crate::contracts::state::Unchecked> {
    value: CharacterizationsResult,
    state: State,
}
pub(crate) struct DrawChecked {
    origin: PlanningBoundaryId,
}
impl DrawVerdicts {
    fn check(self, task: &DrawCharacterizations) -> Result<DrawVerdicts<DrawChecked>> {
        let mut seen = std::collections::BTreeSet::new();
        if self
            .value
            .characterizations
            .iter()
            .any(|id| !task.ids.contains(id) || !seen.insert(id))
        {
            return Err(ComponentError::InvalidModelOutput(
                "characterization verdicts must be unique IDs from the drawn candidate pool".into(),
            )
            .into());
        }
        Ok(DrawVerdicts {
            value: self.value,
            state: DrawChecked {
                origin: task.origin,
            },
        })
    }
}
impl DrawVerdicts<DrawChecked> {
    /// Consume the verdicts only at the draw boundary that checked their candidate IDs.
    pub(super) fn into_values_for(
        self,
        boundary: PlanningBoundaryId,
    ) -> Result<CharacterizationsResult> {
        if self.state.origin != boundary {
            return Err(ComponentError::InvalidModelOutput(
                "world planning: characterizations belong to a different planning boundary".into(),
            )
            .into());
        }
        Ok(self.value)
    }
}
impl CharacterizationTemplate {
    pub(crate) fn new(
        snapshot: super::planner::requests::CharacterizationSnapshot,
        offered: Vec<crate::components::planning::characterization::Candidate>,
    ) -> Self {
        Self { offered, snapshot }
    }
    pub(crate) fn narrow(
        self,
        planner: &WorldPlanningSession,
    ) -> Result<Option<DrawCharacterizations>> {
        let selections = planner.drawn_characterization_selections();
        let selected: Vec<_> = self
            .offered
            .iter()
            .filter(|c| {
                selections.iter().any(|s| {
                    s.actor == c.actor
                        && s.facet.id == c.facet_id
                        && s.realization.counterpart().map(String::as_str)
                            == Some(c.counterpart.as_str())
                })
            })
            .collect();
        if selected.is_empty() {
            return Ok(None);
        }
        let ids = selected.iter().map(|c| c.id.clone()).collect();
        Ok(Some(DrawCharacterizations {
            task: self.snapshot.request(&selected)?,
            ids,
            origin: planner.boundary_id(),
        }))
    }
}
impl DrawCharacterizations {
    pub(crate) fn check_output(
        &self,
        value: CharacterizationsResult,
    ) -> Result<DrawVerdicts<DrawChecked>> {
        DrawVerdicts {
            value,
            state: crate::contracts::state::Unchecked,
        }
        .check(self)
    }
    pub(crate) async fn recognize<C: crate::inference::types::StructuredClient + ?Sized>(
        &self,
        call: &PlanningCallExecutor<'_, C>,
        raw: PreparedOutput,
        events: &mut Vec<CallEvent>,
    ) -> Result<DrawVerdicts<DrawChecked>> {
        call.finish(&self.task, raw, events, |raw| {
            self.check_output(raw.decode()?)
        })
        .await
    }
}

#[cfg(test)]
mod tests {
    use super::PlanningBoundaryId;
    use super::{CharacterizationsResult, DrawChecked, DrawVerdicts};

    #[test]
    fn checked_verdicts_are_consumed_only_by_their_draw_boundary() {
        let origin = PlanningBoundaryId::new();
        let checked = |origin| DrawVerdicts {
            value: CharacterizationsResult {
                characterizations: vec!["drawn-candidate".into()],
            },
            state: DrawChecked { origin },
        };
        let verdicts = checked(origin).into_values_for(origin).unwrap();
        assert_eq!(verdicts.characterizations, ["drawn-candidate"]);
        assert!(
            checked(origin)
                .into_values_for(PlanningBoundaryId::new())
                .is_err()
        );
    }
}
