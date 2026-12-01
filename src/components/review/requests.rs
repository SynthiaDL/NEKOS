//! Independent audit request construction, also used by explicit component replay.
use super::{
    AuditId,
    client::{AuditTask, audit_schema},
    config::{
        AuditConfig, AuditWorldMode, CheckedReviewConfig, EphemeralBaseScope, SingleReviewConfig,
    },
    inputs::{review_candidate_input, review_shared_input},
};
use crate::Result;
use crate::components::context::HistorySelection;
use crate::components::context::StoryContext;
use crate::components::context::TurnContext;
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
pub fn audit_request(audit: &AuditConfig, input: AuditInput<'_>) -> AuditRequest {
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
    let mut shared = if audit.history == HistorySelection::Full {
        review_shared_input(
            input.context,
            input.context.transcript.len(),
            input.user_input,
            input.draft,
            &world,
        )
    } else {
        candidate_input(&turn, &world, input.draft)
    };
    append_task_instructions(
        &mut shared,
        &audit.task_instructions,
        &turn.context.session.player_character,
    );
    request_with_shared(
        audit.task,
        &audit.instructions,
        audit.history,
        &audit.ephemeral_base_scope,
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
        &config.ephemeral_base_scope,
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
    history: HistorySelection,
    base_scope: &EphemeralBaseScope,
    turn: &TurnContext<'_>,
    lane: &str,
    shared: String,
) -> AuditRequest {
    let input = CallInput::Parts(vec![InputPart::cached(shared)]);
    let context = match base_scope.as_option() {
        Some(scope) => turn.snapshot_with_base_scope(lane, history, scope, input),
        None => turn.snapshot(lane, history, input),
    };
    AuditRequest {
        task,
        instructions: render_player_character(instructions, &turn.context.session.player_character),
        context,
    }
}
fn candidate_input(turn: &TurnContext<'_>, world: &str, draft: &CheckedTurnDraft) -> String {
    let world = world.trim_start_matches('\n');
    let candidate = review_candidate_input(turn.context, turn.input, draft);
    if world.is_empty() {
        candidate
    } else {
        format!("{world}\n\n{candidate}")
    }
}

#[derive(Clone, PartialOrd, Ord, PartialEq, Eq)]
pub(crate) enum ReviewBaseClientRef {
    Audit(AuditId),
    Verification,
    RevisionContinuity,
}

pub(crate) struct ReviewBasePrewarmTarget {
    pub(crate) client: ReviewBaseClientRef,
    pub(crate) request: StructuredRequest,
    pub(crate) context: LogicalContext,
}

/// Build prewarm targets for every review stage configured with an `ephemeral_base_scope`,
/// sharing the exact `TurnContext::snapshot_with_base_scope`, instructions, and schema
/// construction used by live review calls.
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
                    history: HistorySelection,
                    base_scope: &EphemeralBaseScope|
     -> Result<()> {
        let Some(scope) = base_scope.as_option() else {
            return Ok(());
        };
        let rendered_instructions =
            render_player_character(instructions, &context.session.player_character);
        let logical =
            turn.snapshot_with_base_scope(lane, history, scope, CallInput::Text(String::new()));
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
            &audit.ephemeral_base_scope,
        )?;
    }
    push(
        ReviewBaseClientRef::Verification,
        "verification",
        AuditTask::General,
        &review.verification.instructions,
        review.verification.history,
        &review.verification.ephemeral_base_scope,
    )?;
    push(
        ReviewBaseClientRef::RevisionContinuity,
        "revision_continuity",
        AuditTask::Continuity,
        &review.revision_continuity.instructions,
        review.revision_continuity.history,
        &review.revision_continuity.ephemeral_base_scope,
    )?;
    Ok(targets)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::components::context::TranscriptTurn;
    use crate::components::review::AuditId;
    use nekos_contracts::persistence::ArchivedTurn;
    use nekos_contracts::persistence::Session;
    fn context() -> StoryContext {
        StoryContext {
            session: Session {
                id: "session".into(),
                player_character: "player".into(),
                scene_id: None,
                fork_origin: None,
                last_turn_id: Some("t2".into()),
                context_revision: 0,
            },
            current_time: "2026-10-20T00:00:00Z".into(),
            scene_context: "scene".into(),
            transcript: (1..=2)
                .map(|n| TranscriptTurn {
                    turn: ArchivedTurn {
                        id: format!("t{n}"),
                        session_id: "session".into(),
                        parent_turn_id: None,
                        request_id: format!("r{n}"),
                        turn_sequence: n,
                        user_input: format!("old-input-{n}"),
                        end_time: "2026-10-20T00:00:00Z".into(),
                    },
                    narrative: format!("old-narrative-{n}"),
                })
                .collect(),
        }
    }
    #[test]
    fn isolated_audit_selects_its_own_history_without_other_capability_configuration() {
        let context = context();
        let draft = crate::components::writing::TurnDraft::new(77, "candidate".into())
            .check("player")
            .unwrap();
        let config = AuditConfig {
            id: AuditId::new("arbitrary-name").unwrap(),
            task: AuditTask::Continuity,
            instructions: "for {{PLAYER_CHARACTER}}".into(),
            task_instructions: String::new(),
            history: HistorySelection::Recent { turns: 1 },
            world: AuditWorldMode::Review,
            ephemeral_base_scope: EphemeralBaseScope::None,
        };
        let request = audit_request(
            &config,
            AuditInput {
                context: &context,
                user_input: "new-input",
                draft: &draft,
                world_context_text: "world",
                continuity_timing_text: "\n\n## 本轮计时契约\ntiming-only",
                attempt_id: "a",
                request_id: "r",
            },
        );
        assert_eq!(request.task, AuditTask::Continuity);
        assert_eq!(request.instructions, "for player");
        assert_eq!(
            request.context.authority.unwrap().committed_turn_ids,
            ["t2"]
        );
        let history = request.context.history[0].parts[0]["text"]
            .as_str()
            .unwrap();
        assert!(history.contains("old-narrative-2"));
        assert!(!history.contains("old-narrative-1"));
        let input = request.context.input.text();
        assert!(input.contains("candidate"));
        assert!(input.contains("world"));
        assert!(input.contains("## 本轮计时契约"));
        assert!(!input.contains("elapsed_minutes"));

        let general = AuditConfig {
            task: AuditTask::General,
            ..config.clone()
        };
        let general_req = audit_request(
            &general,
            AuditInput {
                context: &context,
                user_input: "new-input",
                draft: &draft,
                world_context_text: "world",
                continuity_timing_text: "\n\n## 本轮计时契约\ntiming-only",
                attempt_id: "a",
                request_id: "r",
            },
        );
        let general_input = general_req.context.input.text();
        assert!(general_input.contains("world"));
        assert!(!general_input.contains("## 本轮计时契约"));

        let no_world = AuditConfig {
            world: AuditWorldMode::None,
            ..config
        };
        let stripped = audit_request(
            &no_world,
            AuditInput {
                context: &context,
                user_input: "new-input",
                draft: &draft,
                world_context_text: "world-only-payload",
                continuity_timing_text: "\n\n## 本轮计时契约\ntiming-only",
                attempt_id: "a",
                request_id: "r",
            },
        );
        let stripped_input = stripped.context.input.text();
        assert!(stripped_input.contains("candidate"));
        assert!(!stripped_input.contains("world-only-payload"));
        assert!(!stripped_input.contains("## 本轮计时契约"));
    }
    #[test]
    fn revision_continuity_keeps_world_and_timing_without_empty_anchor_header() {
        let context = context();
        let draft = crate::components::writing::TurnDraft::new(77, "candidate".into())
            .check("player")
            .unwrap();
        let config = SingleReviewConfig {
            instructions: "check".into(),
            task_instructions: String::new(),
            history: HistorySelection::Recent { turns: 1 },
            ephemeral_base_scope: EphemeralBaseScope::None,
        };
        let request = continuity_request(
            &config,
            AuditInput {
                context: &context,
                user_input: "new-input",
                draft: &draft,
                world_context_text: "world",
                continuity_timing_text: "\n\n## 本轮计时契约\ntiming-only",
                attempt_id: "a",
                request_id: "r",
            },
        );
        let text = request.context.input.text();
        assert!(!text.contains("## 缓存锚点后的对话记录"));
        assert!(text.starts_with("world"));
        assert!(text.contains("## 本轮计时契约"));
        assert_eq!(
            request.context.authority.unwrap().committed_turn_ids,
            ["t2"]
        );
    }
}
