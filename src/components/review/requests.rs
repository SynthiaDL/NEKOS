//! Independent audit request construction, also used by explicit component replay.
use super::{
    AuditId,
    client::{AuditTask, audit_schema},
    config::{
        AuditWorldMode, CheckedAuditConfig, CheckedReviewConfig, HistoryPolicy, PrefixScope,
        SingleReviewConfig,
    },
    inputs::review_shared_input,
};
use crate::Result;
use crate::components::context::{SnapshotIsolation, StoryContext, TurnContext};
use crate::components::prompt::render_player_character;
use crate::components::writing::CheckedTurnDraft;
use nekos_inference::LogicalContext;
use nekos_inference::types::{CallInput, CallOptions, InputPart, StructuredRequest};
#[derive(Clone, Copy)]
pub struct AuditInput<'a> {
    pub context: &'a StoryContext,
    pub user_input: &'a str,
    pub draft: &'a CheckedTurnDraft,
    pub world_context_text: &'a str,
    pub continuity_timing_text: &'a str,
    pub attempt_id: &'a str,
    pub request_id: &'a str,
}
impl<'a> AuditInput<'a> {
    pub fn from_turn(
        turn: &TurnContext<'a>,
        draft: &'a CheckedTurnDraft,
        world_context_text: &'a str,
        continuity_timing_text: &'a str,
    ) -> Self {
        Self {
            context: turn.context,
            user_input: turn.input,
            draft,
            world_context_text,
            continuity_timing_text,
            attempt_id: turn.attempt_id,
            request_id: turn.request_id,
        }
    }

    fn turn(&self) -> TurnContext<'a> {
        TurnContext::new(
            self.context,
            self.user_input,
            self.request_id,
            self.attempt_id,
        )
    }
}
pub struct AuditRequest {
    pub task: AuditTask,
    pub instructions: String,
    pub context: LogicalContext,
}
pub fn audit_request(audit: CheckedAuditConfig<'_>, input: AuditInput<'_>) -> AuditRequest {
    let turn = input.turn();
    let world = match audit.world {
        AuditWorldMode::Review => {
            if audit.task == AuditTask::Continuity && !input.continuity_timing_text.is_empty() {
                std::borrow::Cow::Owned(format!(
                    "{}{}",
                    input.world_context_text, input.continuity_timing_text
                ))
            } else {
                std::borrow::Cow::Borrowed(input.world_context_text)
            }
        }
        AuditWorldMode::None => std::borrow::Cow::Borrowed(""),
    };
    let mut shared = review_shared_input(
        input.context,
        input.context.transcript.len(),
        input.user_input,
        input.draft,
        &world,
    );
    append_task_instructions(
        &mut shared,
        &audit.task_instructions,
        &turn.context.session.player_character,
    );
    request_with_shared(
        audit.task,
        &audit.instructions,
        audit.history,
        &audit.prefix_scope,
        &turn,
        &format!("audit:{}", audit.id),
        shared,
    )
}
pub(crate) fn continuity_request(
    config: &SingleReviewConfig,
    input: AuditInput<'_>,
) -> AuditRequest {
    let turn = input.turn();
    let world = if input.continuity_timing_text.is_empty() {
        std::borrow::Cow::Borrowed(input.world_context_text)
    } else {
        std::borrow::Cow::Owned(format!(
            "{}{}",
            input.world_context_text, input.continuity_timing_text
        ))
    };
    let mut shared = review_shared_input(
        input.context,
        input.context.transcript.len(),
        input.user_input,
        input.draft,
        &world,
    );
    append_task_instructions(
        &mut shared,
        &config.task_instructions,
        &turn.context.session.player_character,
    );
    request_with_shared(
        AuditTask::Continuity,
        &config.instructions,
        config.history,
        &config.prefix_scope,
        &turn,
        "revision_continuity",
        shared,
    )
}
fn append_task_instructions(shared: &mut String, task_instructions: &str, player: &str) {
    if !task_instructions.trim().is_empty() {
        shared.push_str("\n\n");
        shared.push_str(&render_player_character(task_instructions, player));
    }
}
fn request_with_shared(
    task: AuditTask,
    instructions: &str,
    history: HistoryPolicy,
    prefix_scope: &PrefixScope,
    turn: &TurnContext<'_>,
    lane: &str,
    shared: String,
) -> AuditRequest {
    let input = CallInput::Parts(vec![InputPart::cached(shared)]);
    let context = turn.snapshot_with_prefix_scope(
        lane,
        history,
        prefix_scope.clone(),
        SnapshotIsolation::Strict,
        None,
        input,
    );
    AuditRequest {
        task,
        instructions: render_player_character(instructions, &turn.context.session.player_character),
        context,
    }
}

#[derive(Clone, PartialOrd, Ord, PartialEq, Eq)]
pub(crate) enum ReviewBaseClientRef {
    Audit(AuditId),
    Verification,
    RevisionContinuity,
    Repetition,
    ExpressionTask(String),
}

pub(crate) struct ReviewBasePrewarmTarget {
    pub(crate) client: ReviewBaseClientRef,
    pub(crate) request: StructuredRequest,
    pub(crate) context: LogicalContext,
}

/// Build prewarm targets for every review stage configured with a shared `prefix_scope`,
/// plus private strict bases for enabled `repetition` and `expression_tasks` (when `recent_turns > 0`),
/// sharing the exact `LogicalContext`, instructions, and schema construction used by live review calls.
pub(crate) fn review_base_prewarm_targets(
    review: &CheckedReviewConfig,
    context: &StoryContext,
    request_id: &str,
) -> Result<Vec<ReviewBasePrewarmTarget>> {
    let turn = TurnContext::new(context, "", request_id, request_id);
    let mut targets = Vec::new();
    let mut push = |client: ReviewBaseClientRef,
                    lane: &str,
                    task: AuditTask,
                    instructions: &str,
                    history: HistoryPolicy,
                    prefix_scope: &PrefixScope|
     -> Result<()> {
        if prefix_scope.as_option().is_none() {
            return Ok(());
        }
        let rendered_instructions =
            render_player_character(instructions, &context.session.player_character);
        let logical = turn.snapshot_with_prefix_scope(
            lane,
            history,
            prefix_scope.clone(),
            SnapshotIsolation::Strict,
            None,
            CallInput::Text(String::new()),
        );
        let request = StructuredRequest {
            logical_context: Some(logical.clone()),
            name: lane.into(),
            instructions: rendered_instructions,
            input: CallInput::Text(String::new()),
            schema: audit_schema(task)?,
            options: CallOptions::default(),
        };
        targets.push(ReviewBasePrewarmTarget {
            client,
            request,
            context: logical,
        });
        Ok(())
    };
    for audit in &review.audits {
        push(
            ReviewBaseClientRef::Audit(audit.id.clone()),
            &format!("audit:{}", audit.id),
            audit.task,
            &audit.instructions,
            audit.history,
            &audit.prefix_scope,
        )?;
    }
    push(
        ReviewBaseClientRef::Verification,
        "verification",
        AuditTask::General,
        &review.verification.instructions,
        review.verification.history,
        &review.verification.prefix_scope,
    )?;
    push(
        ReviewBaseClientRef::RevisionContinuity,
        "revision_continuity",
        AuditTask::Continuity,
        &review.revision_continuity.instructions,
        review.revision_continuity.history,
        &review.revision_continuity.prefix_scope,
    )?;
    if let Some((request, logical)) =
        super::repetition::prewarm_target(review.repetition(), context, request_id)?
    {
        targets.push(ReviewBasePrewarmTarget {
            client: ReviewBaseClientRef::Repetition,
            request,
            context: logical,
        });
    }
    for task in &review.expression_tasks {
        if let Some((request, logical)) =
            crate::components::expression_tasks::prewarm_target(task, context, request_id)?
        {
            targets.push(ReviewBasePrewarmTarget {
                client: ReviewBaseClientRef::ExpressionTask(task.id.clone()),
                request,
                context: logical,
            });
        }
    }
    Ok(targets)
}

#[cfg(test)]
#[path = "requests_tests.rs"]
mod tests;
