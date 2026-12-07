use super::time;
use crate::components::writing::CheckedTurnDraft;

/// Completed business content, checked before workflow chooses to commit it.
#[derive(Debug, Clone)]
pub struct PreparedTurn {
    world_snapshot: Option<crate::components::planning::PlanningCommit>,
    end_time: String,
    result: CheckedTurnDraft,
}
impl PreparedTurn {
    pub fn new(
        context: &crate::components::context::StoryContext,
        result: CheckedTurnDraft,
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

    pub fn end_time(&self) -> &str {
        &self.end_time
    }

    pub fn draft(&self) -> &CheckedTurnDraft {
        &self.result
    }

    pub fn world_snapshot(&self) -> Option<&crate::components::planning::PlanningCommit> {
        self.world_snapshot.as_ref()
    }

    /// The persistence adapter consumes already-checked component content.
    pub(super) fn into_parts(self) -> PreparedTurnParts {
        PreparedTurnParts {
            world_snapshot: self.world_snapshot,
            end_time: self.end_time,
            result: self.result,
        }
    }
}

pub(super) struct PreparedTurnParts {
    pub(super) world_snapshot: Option<crate::components::planning::PlanningCommit>,
    pub(super) end_time: String,
    pub(super) result: CheckedTurnDraft,
}
