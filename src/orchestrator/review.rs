//! Writer drafts, concurrent specialist audits, revisions and final verification.
use crate::Error;
use crate::Result;
use crate::inference::{Authority, ContextKind, LogicalContext};
use crate::llm::{CallInput, InputPart};
use crate::llm::{ModelContent, ModelMetrics};
use crate::model_input::{
    anchored_transcript_input, audit_input, context_cache_prefix, corrector_candidate_input,
    corrector_context_input, corrector_shared_input, recent_transcript_input, repair_instructions,
    verification_input, verification_repair_instructions, writer_context_cache_prefix,
    writer_revision_input, writer_tail,
};
use crate::prompt_config::{PromptConfig, render_player_character};
use crate::role_client::{CorrectorClient, CorrectorOutput, WriterClient, WriterOutput};
use crate::runtime_types::{AuditResult, ContextDraft};
use crate::storage::Storage;
use std::fmt::Write;

use super::{PlannedWorld, elapsed_ms, trace::AttemptTrace, writer_context::WriterContext};

pub(super) struct ReviewPipeline<'a, W, C> {
    pub(super) storage: &'a Storage,
    pub(super) writer: &'a W,
    pub(super) corrector: &'a C,
    pub(super) prompts: &'a PromptConfig,
}
mod audit;
mod draft;
mod feedback;
mod revision;
mod verification;
use audit::Audited;
use draft::Drafted;
use feedback::ReviewFeedback;
use revision::{RepairRequirements, RevisionState};
use verification::RevisionCheck;

impl<W: WriterClient, C: CorrectorClient> ReviewPipeline<'_, W, C> {
    pub(super) async fn generate_reviewed(
        &self,
        context: &ContextDraft,
        input: &str,
        request_id: &str,
        plan: &PlannedWorld,
        trace: &mut AttemptTrace<'_>,
    ) -> Result<Reviewed> {
        let scope = self
            .prepare_turn(context, input, request_id, trace.attempt_id())
            .await?;
        let mut feedback = ReviewFeedback::new(plan, context.transcript.len() + 1)?;
        let draft = self.generate_draft(&scope, &feedback, trace).await?;
        let audit = self
            .audit_draft(&scope, &mut feedback, &draft, trace)
            .await?;
        self.revise_and_verify(&scope, &mut feedback, draft, audit, trace)
            .await
    }
}

struct ReviewTurn<'a> {
    context: &'a ContextDraft,
    input: &'a str,
    request_id: &'a str,
    attempt_id: &'a str,
    writer_instructions: String,
    corrector_instructions: String,
    verification_instructions: String,
    committed_boundary: usize,
    boundary: String,
    corrector_cache_prefix: String,
    corrector_committed_history: String,
    recent_history: String,
}
impl ReviewTurn<'_> {
    fn writer_context(&self, history: &[ModelContent], input: &str) -> LogicalContext {
        LogicalContext {
            input_binding: crate::inference::InputBinding::Whole,
            authority: Some(logical_authority(
                self.context,
                self.attempt_id,
                self.request_id,
                "writer",
                true,
                0,
            )),
            kind: ContextKind::History,
            fixed: vec![ModelContent::user_text(writer_context_cache_prefix(
                self.context,
            ))],
            history: history.to_vec(),
            input: input.into(),
        }
    }
    fn full_snapshot(&self, lane: &str, window_turns: usize, input: CallInput) -> LogicalContext {
        LogicalContext {
            input_binding: crate::inference::InputBinding::Whole,
            authority: Some(logical_authority(
                self.context,
                self.attempt_id,
                self.request_id,
                lane,
                true,
                window_turns,
            )),
            kind: ContextKind::Snapshot,
            fixed: vec![ModelContent::user_text(&self.corrector_cache_prefix)],
            history: vec![ModelContent::user_text(&self.corrector_committed_history)],
            input,
        }
    }
    fn recognizer(&self, window_turns: usize) -> crate::orchestrator::balance::Recognizer<'_> {
        crate::orchestrator::balance::Recognizer {
            context: self.context,
            instructions: &self.corrector_instructions,
            request_id: self.request_id,
            attempt_id: self.attempt_id,
            cache_prefix: &self.corrector_cache_prefix,
            recent_history: &self.recent_history,
            window_turns,
        }
    }
}
impl<W: WriterClient, C: CorrectorClient> ReviewPipeline<'_, W, C> {
    async fn prepare_turn<'a>(
        &self,
        context: &'a ContextDraft,
        input: &'a str,
        request_id: &'a str,
        attempt_id: &'a str,
    ) -> Result<ReviewTurn<'a>> {
        let player = &context.session.player_character;
        let boundary = format!(
            "{}:{}",
            self.storage.root_session_id(&context.session.id).await?,
            context.session.last_turn_id.as_deref().unwrap_or("initial")
        );
        let committed_boundary = context.transcript.len();
        Ok(ReviewTurn {
            context,
            input,
            request_id,
            attempt_id,
            committed_boundary,
            boundary,
            writer_instructions: render_player_character(&self.prompts.writer.instructions, player),
            corrector_instructions: render_player_character(
                &self.prompts.corrector.instructions,
                player,
            ),
            verification_instructions: render_player_character(
                &self.prompts.corrector.verification,
                player,
            ),
            corrector_cache_prefix: context_cache_prefix(context),
            corrector_committed_history: anchored_transcript_input(context, committed_boundary),
            recent_history: recent_transcript_input(
                context,
                self.prompts.corrector.sliding_window_turns,
            ),
        })
    }
}

pub(super) fn logical_authority(
    context: &ContextDraft,
    attempt_id: &str,
    request_id: &str,
    lane: &str,
    full_context: bool,
    sliding_window_turns: usize,
) -> Authority {
    let start = if full_context {
        0
    } else {
        context
            .transcript
            .len()
            .saturating_sub(sliding_window_turns)
    };
    Authority {
        session_id: context.session.id.clone(),
        attempt_id: Some(attempt_id.into()),
        request_id: request_id.into(),
        lane: lane.into(),
        parent_turn_id: context.session.last_turn_id.clone(),
        context_revision: context.session.context_revision,
        committed_turn_ids: context.transcript[start..]
            .iter()
            .map(|e| e.turn.id.clone())
            .collect(),
    }
}

fn writer_response<T: serde::Serialize>(
    output: &WriterOutput<T>,
    preserve_revision_thought_signature: bool,
) -> Result<ModelContent> {
    let response = match &output.context {
        Some(response) => response.clone(),
        None => ModelContent::model_text(serde_json::to_string(&output.value)?),
    };
    Ok(if preserve_revision_thought_signature {
        response
    } else {
        response.without_thought_signatures()
    })
}

const MAX_REVISION_ROUNDS: usize = 3;

/// Turn-local writing rules go last in every Writer input: placed in the system instructions
/// they were not followed (line-density rule: median line 42 vs 33 when appended per turn).
fn push_turn_reminder(input: &mut String, writer: &crate::prompt_config::WriterPrompt) {
    if let Some(reminder) = &writer.turn_reminder {
        input.push_str("\n\n");
        input.push_str(reminder.trim_end());
    }
}

/// Committed-turn result of the review pipeline.
pub(super) struct Reviewed {
    pub(super) proposal_rejections: Vec<crate::proposal_feedback::RejectionRecord>,
    pub(super) draft: crate::runtime_types::TurnDraft,
    pub(super) response: ModelContent,
    /// Balance labels of `draft`, when they were recognized on exactly this text.
    pub(super) balance_labels: Option<Vec<crate::balance::Label>>,
}

const BALANCE_AUDIT: &str = "balance_frequency";
/// Effect-class runtime suppressions; final verification does not check their completion.
const SOFT_AUDITS: [&str; 2] = ["voice_style_frequency", BALANCE_AUDIT];

fn verification_scope(audits: &[(&str, &AuditResult)]) -> String {
    let hard: Vec<_> = audits
        .iter()
        .filter(|(name, _)| !SOFT_AUDITS.contains(name))
        .copied()
        .collect();
    let mut text = if hard.iter().any(|(_, a)| a.requires_revision) {
        repair_instructions(&hard)
    } else {
        "本轮没有一致性修复要求。\n".to_owned()
    };
    let soft: Vec<_> = audits
        .iter()
        .filter(|(name, a)| SOFT_AUDITS.contains(name) && a.requires_revision)
        .copied()
        .collect();
    if !soft.is_empty() {
        text.push_str("\n## 已授权的软调整（不作落实检查）\n\n以下目标已授权相关台词、态度、笑点及互动方式的局部改变或删除。这些变化不属于无关改写，不得要求恢复原本被调整的表现。软约束残留不判失败；仍检查无关事实改写、玩家控制权及新引入的实质错误。\n");
        for (name, audit) in soft {
            let _ = write!(text, "\n### [{name}]\n\n{}\n", audit.review.trim());
        }
    }
    text
}

fn rejection_requirements(records: &[crate::proposal_feedback::RejectionRecord]) -> String {
    if records.is_empty() {
        return String::new();
    }
    format!(
        "\n必须消除以下被否决提案的错误前提，保留既定事实与相容内容，不按原提案恢复。终验检查实际消除错误，不要求逐字落实建议：\n{}",
        crate::proposal_feedback::feedback_input(records)
    )
}

// Match the planner's bounded protocol-correction allowance. Normal successful
// audits still use one call; retries never become gameplay state or a new draw.
macro_rules! checked_feedback {
    ($name:ident, $method:ident, $ty:ty, $flag:ident, $revision_value:expr) => {
        async fn $name<C: CorrectorClient>(
            client: &C,
            proposals: &[crate::proposal_feedback::Proposal],
            instructions: &str,
            question: &str,
            context: &LogicalContext,
        ) -> crate::Result<CorrectorOutput<$ty>> {
            let mut repair = context.clone();
            let mut usage = crate::runtime_types::Usage::ZERO;
            let mut duration_ms = 0;
            let mut request_attempts = 0;
            let mut retry_wait_ms = 0;
            let instructions = if instructions.contains(crate::proposal_feedback::INSTRUCTIONS) { instructions.to_owned() } else { format!("{instructions}{}", crate::proposal_feedback::INSTRUCTIONS) };
            for round in 0..=2 {
                let result = client.$method(&instructions, question, &repair).await;
                let (error, rejected) = match result {
                    Ok(mut output) => {
                        usage += &output.usage;
                        duration_ms += output.metrics.duration_ms;
                        request_attempts += output.metrics.request_attempts;
                        retry_wait_ms += output.metrics.retry_wait_ms;
                        match crate::proposal_feedback::validate(&output.value.proposal_rejections, proposals, output.value.$flag == $revision_value) {
                            Ok(()) => {
                                output.usage = usage;
                                output.metrics = ModelMetrics { duration_ms, request_attempts, retry_wait_ms };
                                return Ok(output);
                            }
                            Err(error) => (error, serde_json::to_value(&output.value)?),
                        }
                    }
                    Err(error) => return Err(error),
                };
                if round == 2 { return Err(error); }
                tracing::warn!(%error, %rejected, round, "corrector proposal feedback protocol correction");
                repair.input = CallInput::Parts(vec![
                    InputPart::text(context.input.text()),
                    InputPart::text(format!("\nprotocol_correction: {}", serde_json::json!({"error":error.to_string(),"rejected_output":rejected}))),
                ]);
            }
            unreachable!()
        }
    }
}
checked_feedback!(
    checked_audit,
    audit_context,
    AuditResult,
    requires_revision,
    true
);
checked_feedback!(
    checked_verification,
    verify_context,
    crate::runtime_types::VerificationResult,
    passed,
    false
);

fn log_writer_completion(
    stage: &str,
    attempt_id: &str,
    revision_round: Option<usize>,
    output: &WriterOutput<crate::runtime_types::TurnDraft>,
) {
    tracing::info!(
        attempt_id,
        stage,
        revision_round,
        duration_ms = output.metrics.duration_ms,
        request_attempts = output.metrics.request_attempts,
        retry_wait_ms = output.metrics.retry_wait_ms,
        input_tokens = output.usage.input_tokens,
        cached_input_tokens = output.usage.cached_input_tokens,
        cache_write_input_tokens = output.usage.cache_write_input_tokens,
        output_tokens = output.usage.output_tokens,
        visible_output_tokens = output.usage.visible_output_tokens,
        reasoning_tokens = output.usage.reasoning_tokens,
        "writer completed"
    );
}
