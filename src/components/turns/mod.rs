//! Business context and tentative/completed turn records.
use crate::components::writing::SuggestedOption;
use crate::components::writing::TurnDraft;
use crate::contracts::Usage;
use crate::inference::types::ModelContent;
#[derive(Debug, Clone)]
pub struct PendingTurn {
    pub content: PreparedTurn,
    pub turn_id: String,
    pub request_id: String,
    pub session_id: String,
    pub parent_turn_id: Option<String>,
    pub turn_sequence: u64,
    pub user_input: String,

    pub usage: Vec<Usage>,
    pub attempt_id: String,
    pub writer_model: String,
    pub writer_response: ModelContent,
    pub context_revision: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompletedTurn {
    pub turn_id: String,
    pub request_id: String,
    pub narrative: String,
    pub options: Vec<SuggestedOption>,
    pub end_time: String,
}

pub mod time;

/// Completed business content, checked before workflow chooses to commit it.
#[derive(Debug, Clone)]
pub struct PreparedTurn {
    world_snapshot: Option<crate::components::planning::PlanningCommit>,
    end_time: String,
    result: TurnDraft,
}
impl PreparedTurn {
    pub fn new(
        context: &crate::components::context::CommittedContext,
        result: TurnDraft,
        plan: Option<crate::components::planning::PlannedWorld>,
    ) -> crate::components::error::Result<Self> {
        use crate::components::error::Error;
        let world_snapshot = plan.map(crate::components::planning::PlannedWorld::into_commit);
        let narrative_start = world_snapshot
            .as_ref()
            .and_then(crate::components::planning::PlanningCommit::settled_time)
            .unwrap_or(&context.current_time);
        if time::timestamp(narrative_start)? < time::timestamp(&context.current_time)? {
            return Err(Error::InvalidModelOutput(
                "narrative start precedes committed time; nothing committed".into(),
            ));
        }
        let end_time = time::advance_time(narrative_start, result.elapsed_minutes)?;
        if let Some(at) = world_snapshot
            .as_ref()
            .and_then(crate::components::planning::PlanningCommit::settled_time)
            && time::timestamp(at)? > time::timestamp(&end_time)?
        {
            return Err(Error::InvalidModelOutput(
                "audited turn time precedes world timeline; nothing committed".into(),
            ));
        }
        Ok(Self {
            world_snapshot,
            end_time,
            result,
        })
    }

    /// The persistence adapter consumes already-checked component content.
    pub(crate) fn into_parts(
        self,
    ) -> (
        Option<crate::components::planning::PlanningCommit>,
        String,
        TurnDraft,
    ) {
        (self.world_snapshot, self.end_time, self.result)
    }
}
