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
    pub(crate) async fn background<C: nekos_inference::types::StructuredClient + ?Sized>(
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
    pub(crate) async fn recognize<C: nekos_inference::types::StructuredClient + ?Sized>(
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
pub struct CharacterizationTemplate {
    offered: Vec<crate::components::planning::characterization::Candidate>,
    snapshot: super::planner::requests::CharacterizationSnapshot,
}
pub struct DrawCharacterizations {
    pub task: PlanningRequest,
    ids: Vec<String>,
    origin: PlanningBoundaryId,
}
/// Model-selected characterization IDs; must pass pool validation before consumption.
///
/// ```compile_fail
/// use nekos::components::planning::DrawVerdicts;
/// fn read_unchecked(verdicts: &DrawVerdicts) {
///     let _ = verdicts.characterizations();
/// }
/// ```
/// ```compile_fail
/// use nekos::components::planning::OfferedVerdictsChecked;
/// let _ = OfferedVerdictsChecked { _private: () };
/// ```
pub struct DrawVerdicts<State = nekos_contracts::state::Unchecked> {
    value: CharacterizationsResult,
    state: State,
}
pub struct DrawChecked {
    origin: PlanningBoundaryId,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OfferedVerdictsChecked {
    _private: (),
}
impl DrawVerdicts {
    pub fn new(value: CharacterizationsResult) -> Self {
        Self {
            value,
            state: nekos_contracts::state::Unchecked,
        }
    }
    pub fn check(self, task: &DrawCharacterizations) -> Result<DrawVerdicts<DrawChecked>> {
        crate::components::planning::characterization::validate_verdict_ids(
            task.ids.iter().map(String::as_str),
            &self.value.characterizations,
            "characterization verdicts must be unique IDs from the drawn candidate pool",
        )?;
        Ok(DrawVerdicts {
            value: self.value,
            state: DrawChecked {
                origin: task.origin,
            },
        })
    }
    pub fn check_offered(
        self,
        offered: &[&crate::components::planning::characterization::Candidate],
    ) -> Result<DrawVerdicts<OfferedVerdictsChecked>> {
        crate::components::planning::characterization::validate_verdict_ids(
            offered.iter().map(|c| c.id.as_str()),
            &self.value.characterizations,
            "applicable characterization IDs must be unique members of the offered pool",
        )?;
        Ok(DrawVerdicts {
            value: self.value,
            state: OfferedVerdictsChecked { _private: () },
        })
    }
}
impl DrawVerdicts<OfferedVerdictsChecked> {
    pub fn characterizations(&self) -> &[String] {
        &self.value.characterizations
    }
    pub fn into_result(self) -> CharacterizationsResult {
        self.value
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
    pub fn narrow(self, planner: &WorldPlanningSession) -> Result<Option<DrawCharacterizations>> {
        let pending = planner.pending_ordinary_slots();
        let selected: Vec<_> = self
            .offered
            .iter()
            .filter(|c| {
                c.weight > 0
                    && pending.iter().any(|slot| {
                        c.actor == slot.actor
                            && c.facet_id == slot.facet.id
                            && slot
                                .realization
                                .options
                                .iter()
                                .flatten()
                                .any(|cp| cp.name() == &c.counterpart)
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
    pub fn ids(&self) -> &[String] {
        &self.ids
    }
    pub fn check_output(
        &self,
        value: CharacterizationsResult,
    ) -> Result<DrawVerdicts<DrawChecked>> {
        DrawVerdicts::new(value).check(self)
    }
    pub(crate) async fn recognize<C: nekos_inference::types::StructuredClient + ?Sized>(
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
