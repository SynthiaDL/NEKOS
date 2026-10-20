//! Model result interpretation and draw-scoped characterization applicability.
use super::{
    prepared::{CallEvent, PreparedCall},
    tasks::{CharacterizationsResult, PlanningRequest, RecognitionResult},
};
use crate::domain::Error as DomainError;
use crate::{
    Result, components::planning::BackgroundPlanner, domain::background::BackgroundUpdate,
    inference::types::ModelOutput,
};
use serde_json::Value;

pub(crate) struct Recognizing<'a> {
    pub(crate) planner: &'a BackgroundPlanner,
}
impl Recognizing<'_> {
    pub(crate) async fn background(
        &self,
        call: &PreparedCall<'_>,
        task: &PlanningRequest,
        raw: ModelOutput<Value>,
        events: &mut Vec<CallEvent>,
    ) -> Result<BackgroundUpdate> {
        call.finish(task, raw, events, |raw| {
            let value = serde_json::from_value(raw)?;
            self.planner.validate_background(&value)?;
            Ok(value)
        })
        .await
    }
    pub(crate) async fn recognize(
        &self,
        call: &PreparedCall<'_>,
        task: &PlanningRequest,
        raw: ModelOutput<Value>,
        background: &BackgroundUpdate,
        events: &mut Vec<CallEvent>,
    ) -> Result<RecognitionResult> {
        call.finish(task, raw, events, |raw| {
            let value = RecognitionResult::decode(task.task, raw)?;
            self.planner.validate_recognition(&value, background)?;
            Ok(value)
        })
        .await
    }
}
pub(crate) struct CharacterizationTemplate {
    task: PlanningRequest,
    offered: Vec<crate::domain::characterization::Candidate>,
    snapshot: BackgroundPlanner,
}
pub(crate) struct DrawCharacterizations {
    pub(crate) task: PlanningRequest,
    ids: Vec<String>,
}
impl CharacterizationTemplate {
    pub(crate) fn new(
        task: PlanningRequest,
        snapshot: BackgroundPlanner,
        offered: Vec<crate::domain::characterization::Candidate>,
    ) -> Self {
        Self {
            task,
            offered,
            snapshot,
        }
    }
    pub(crate) fn narrow(
        mut self,
        planner: &BackgroundPlanner,
    ) -> Result<Option<DrawCharacterizations>> {
        let selections = planner.drawn_characterization_selections();
        let selected: Vec<_> = self
            .offered
            .iter()
            .filter(|c| {
                selections.iter().any(|s| {
                    s.actor == c.actor
                        && s.facet.id == c.facet_id
                        && s.realization.counterpart.as_deref() == Some(c.counterpart.as_str())
                })
            })
            .collect();
        if selected.is_empty() {
            return Ok(None);
        }
        let ids = selected.iter().map(|c| c.id.clone()).collect();
        let name = self.task.request.name.clone();
        self.task.request = self
            .snapshot
            .characterization_request(&self.task.request.instructions, &selected)?
            .request;
        self.task.request.name = name;
        Ok(Some(DrawCharacterizations {
            task: self.task,
            ids,
        }))
    }
}
impl DrawCharacterizations {
    pub(crate) async fn recognize(
        &self,
        call: &PreparedCall<'_>,
        raw: ModelOutput<Value>,
        events: &mut Vec<CallEvent>,
    ) -> Result<CharacterizationsResult> {
        call.finish(&self.task, raw, events, |raw| {
            let value: CharacterizationsResult = serde_json::from_value(raw)?;
            let mut seen = std::collections::BTreeSet::new();
            if value
                .characterizations
                .iter()
                .any(|id| !self.ids.contains(id) || !seen.insert(id))
            {
                return Err(DomainError::InvalidModelOutput(
                    "characterization verdicts must be unique IDs from the drawn candidate pool"
                        .into(),
                )
                .into());
            }
            Ok(value)
        })
        .await
    }
}
