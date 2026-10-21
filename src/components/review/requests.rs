//! Request construction shared by workflows and explicit component replay.
use super::{auditing::CandidateReviewInputs, client::AuditTask, context::ReviewTurn};
use crate::{
    Result,
    components::review::config::AuditConfig,
    components::review::config::ReviewConfig,
    components::review::config::WritingConfig,
    domain::{narrative::TurnDraft, turns::CommittedContext},
    inference::LogicalContext,
};

#[derive(Clone, Copy)]
pub struct AuditInput<'a> {
    pub context: &'a CommittedContext,
    pub user_input: &'a str,
    pub draft: &'a TurnDraft,
    pub world_context_text: &'a str,
    pub attempt_id: &'a str,
    pub request_id: &'a str,
}
pub struct AuditRequest {
    pub task: AuditTask,
    pub instructions: String,
    pub question: String,
    pub context: LogicalContext,
}
pub fn audit_request(
    review: &ReviewConfig,
    audit: &AuditConfig,
    input: AuditInput<'_>,
) -> AuditRequest {
    let scope = ReviewTurn::new(
        input.context,
        input.user_input,
        input.request_id,
        input.attempt_id,
        &input.context.session.id,
        review.balance.history_window,
    );
    let candidate =
        CandidateReviewInputs::new(review, &scope, input.world_context_text, input.draft);
    candidate.request(&scope, input.world_context_text, input.draft, audit)
}
pub struct WriterInput {
    pub text: String,
    pub expression_draws: Option<Vec<crate::domain::expression::Draw>>,
}
pub fn writer_draft_input(
    context: &CommittedContext,
    user_input: &str,
    world: &str,
    prompt: &WritingConfig,
    boundary: &str,
) -> Result<WriterInput> {
    let mut text = crate::components::review::inputs::render_writer_turn_input(context, user_input);
    text.push_str(world);
    let expression_draws = prompt
        .expression_styles
        .as_ref()
        .map(|styles| styles.draw(boundary, &context.session.player_character));
    if let Some(draws) = &expression_draws {
        let draws_json = serde_json::to_string(draws)?;
        text.push_str("\n\n## 本轮独立表达签\n");
        text.push_str(&draws_json);
        text.push_str("\n表达签只用于人物本轮实际发生的表达，不要求人物出场、发言或使用。不需要先抽中人设侧面；先依完整人设、当前情境与已有方向形成反应，再在相容落点局部采用。没有落点或与当前状态冲突时可不用。不得为了兑现签新增情绪、欲望、疑问、事件或互动对象；保留实际需要的回应、感谢与赞美。omit 与玩家控制边界优先，不借表达签恢复被省略人物的独立对白、动作或静默姿态。自然表达不另加手法，不默认每轮重演旧的表达套路。签是创作提示，不是世界事实或必须兑现的审校要求。");
    }
    append_turn_reminder(&mut text, prompt);

    Ok(WriterInput {
        text,
        expression_draws,
    })
}
pub fn append_turn_reminder(input: &mut String, writer: &WritingConfig) {
    if let Some(reminder) = &writer.turn_reminder {
        input.push_str("\n\n");
        input.push_str(reminder.trim_end());
    }
}

pub use super::writer_context::committed_writer_history;
