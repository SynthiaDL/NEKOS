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
mod tests {
    use super::*;
    use crate::components::context::TranscriptTurn;
    use crate::components::review::AuditId;
    use crate::components::review::config::AuditConfig;
    use nekos_contracts::persistence::ArchivedTurn;
    use nekos_contracts::persistence::Session;

    fn checked_with_audits(audits: Vec<AuditConfig>) -> CheckedReviewConfig {
        let mut raw = crate::components::review::config::file::ReviewConfigFile::parse(
            include_str!("../../../review.toml"),
        )
        .unwrap()
        .resolve(std::path::Path::new("."))
        .unwrap()
        .into_unchecked();
        raw.audits = audits;
        raw.check().unwrap()
    }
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
        let policy = HistoryPolicy::compact(55_000, 1).unwrap();
        let cont_id = AuditId::new("arbitrary-name").unwrap();
        let general_id = AuditId::new("general-name").unwrap();
        let no_world_id = AuditId::new("no-world-name").unwrap();
        let config = AuditConfig {
            id: cont_id.clone(),
            task: AuditTask::Continuity,
            instructions: "for {{PLAYER_CHARACTER}}".into(),
            task_instructions: String::new(),
            history: policy,
            world: AuditWorldMode::Review,
            prefix_scope: PrefixScope::Private,
        };
        let general = AuditConfig {
            id: general_id.clone(),
            task: AuditTask::General,
            ..config.clone()
        };
        let no_world = AuditConfig {
            id: no_world_id.clone(),
            task: AuditTask::General,
            world: AuditWorldMode::None,
            ..config.clone()
        };
        let checked = checked_with_audits(vec![config, general, no_world]);
        let request = audit_request(
            checked.audit(&cont_id).unwrap(),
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
            request.context.kind,
            nekos_inference::ContextKind::Snapshot {
                isolation: SnapshotIsolation::Strict
            }
        );
        assert_eq!(request.context.prefix_scope, PrefixScope::Private);
        assert_eq!(request.context.compaction, policy.compaction_policy());
        assert_eq!(request.context.required_from_entry_id, None);
        assert_eq!(
            request.context.authority.unwrap().committed_turn_ids,
            ["t1", "t2"]
        );
        assert_eq!(
            request
                .context
                .history
                .iter()
                .map(|entry| entry.id.as_str())
                .collect::<Vec<_>>(),
            ["t1", "t2"]
        );
        assert!(
            request.context.history[1].messages[0].parts[0]["text"]
                .as_str()
                .unwrap()
                .contains("old-narrative-2")
        );
        let input = request.context.input.text();
        assert!(input.contains("candidate"));
        assert!(input.contains("world"));
        assert!(input.contains("## 本轮计时契约"));
        assert!(!input.contains("elapsed_minutes"));

        let general_req = audit_request(
            checked.audit(&general_id).unwrap(),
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

        let stripped = audit_request(
            checked.audit(&no_world_id).unwrap(),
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
        let policy = HistoryPolicy::compact(55_000, 1).unwrap();
        let config = SingleReviewConfig {
            instructions: "check".into(),
            task_instructions: String::new(),
            history: policy,
            prefix_scope: PrefixScope::Private,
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
            request.context.kind,
            nekos_inference::ContextKind::Snapshot {
                isolation: SnapshotIsolation::Strict
            }
        );
        assert_eq!(request.context.compaction, policy.compaction_policy());
        assert_eq!(
            request.context.authority.unwrap().committed_turn_ids,
            ["t1", "t2"]
        );
    }

    #[test]
    fn prewarm_targets_cover_shared_review_scopes_repetition_and_expression_tasks() {
        let checked = crate::components::review::config::file::ReviewConfigFile::parse(
            include_str!("../../../review.toml"),
        )
        .unwrap()
        .resolve(std::path::Path::new("."))
        .unwrap();
        let targets = review_base_prewarm_targets(&checked, &context(), "req-1").unwrap();
        // review.toml: 3 review_full audits + verification + revision_continuity (5)
        // + 2 dedicated compact audits (review_self_reference + review_stable_character)
        // + 1 repetition = 8 (argon_expression is disabled in tracked review.toml).
        assert_eq!(targets.len(), 8);
        assert!(
            !targets
                .iter()
                .any(|t| t.client == ReviewBaseClientRef::ExpressionTask("argon_expression".into())),
            "disabled argon_expression must not be prewarmed"
        );
        let full_targets: Vec<_> = targets
            .iter()
            .filter(|t| t.context.prefix_scope == PrefixScope::Shared("review_full".into()))
            .collect();
        assert_eq!(full_targets.len(), 5);
        for target in &full_targets {
            assert_eq!(
                target.context.compaction,
                nekos_inference::CompactionPolicy::full()
            );
            assert_eq!(target.context.required_from_entry_id, None);
        }
        let self_ref_target = targets
            .iter()
            .find(|t| t.context.prefix_scope == PrefixScope::Shared("review_self_reference".into()))
            .expect("review_self_reference prewarm target");
        let stable_target = targets
            .iter()
            .find(|t| t.context.prefix_scope == PrefixScope::Shared("review_stable_character".into()))
            .expect("review_stable_character prewarm target");
        assert_ne!(
            self_ref_target.request.instructions,
            stable_target.request.instructions
        );
        assert_eq!(
            self_ref_target.context.compaction,
            stable_target.context.compaction
        );
        let rep = targets
            .iter()
            .find(|t| t.client == ReviewBaseClientRef::Repetition)
            .expect("repetition prewarm target");
        assert_eq!(rep.context.prefix_scope, PrefixScope::Private);
        assert_eq!(rep.context.required_from_entry_id.as_deref(), Some("t1"));
        let enabled_review_source =
            include_str!("../../../review.toml").replace("enabled = false", "enabled = true");
        let enabled_review =
            crate::components::review::config::file::ReviewConfigFile::parse(&enabled_review_source)
                .unwrap()
                .resolve(std::path::Path::new("."))
                .unwrap();
        let enabled_targets =
            review_base_prewarm_targets(&enabled_review, &context(), "req-1").unwrap();
        assert_eq!(enabled_targets.len(), 9);
        let expr = enabled_targets
            .iter()
            .find(|t| t.client == ReviewBaseClientRef::ExpressionTask("argon_expression".into()))
            .expect("argon_expression prewarm target");
        assert_eq!(expr.context.prefix_scope, PrefixScope::Private);
        assert_eq!(expr.context.required_from_entry_id.as_deref(), Some("t1"));
        assert!(
            expr.context.fixed.iter().all(|m| {
                !m.parts
                    .iter()
                    .any(|p| p["text"].as_str().unwrap_or("").contains("scene"))
            }),
            "argon_expression prewarm must preserve scene = false isolation"
        );
        for target in &enabled_targets {
            assert_eq!(
                target.context.kind,
                nekos_inference::ContextKind::Snapshot {
                    isolation: SnapshotIsolation::Strict
                }
            );
        }
    }
}
