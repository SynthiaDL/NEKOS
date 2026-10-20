//! Writing owns prompts, history, output validation and native continuation.
use super::{
    context::{ReviewTurn, writer_response},
    feedback::ReviewFeedback,
    requirements::RevisionState,
    writer_context::WriterContext,
};
use crate::{
    Result,
    components::review::client::{WriterClient, WriterOutput},
    domain::narrative::TurnDraft,
    inference::types::ModelContent,
    prompt_config::WriterPrompt,
    storage::Storage,
};
pub(crate) struct Writing<'a, W> {
    pub(crate) client: &'a W,
    pub(crate) prompt: &'a WriterPrompt,
    pub(crate) storage: &'a Storage,
}
pub(crate) struct WritingSession {
    pub(crate) history: Vec<ModelContent>,
    pub(crate) draft_input: String,
    pub(crate) expression_draws: Option<Vec<crate::domain::expression::Draw>>,
}
pub(crate) struct Written {
    pub(crate) output: WriterOutput<TurnDraft>,
    pub(crate) response: ModelContent,
}
impl<W: WriterClient> Writing<'_, W> {
    pub(crate) async fn prepare(
        &self,
        scope: &ReviewTurn<'_>,
        feedback: &ReviewFeedback<'_>,
    ) -> Result<WritingSession> {
        let history = WriterContext {
            storage: self.storage,
            writer: self.client,
        }
        .writer_history(scope.context, 0)
        .await?;
        let mut text = crate::components::review::inputs::writer_tail(
            scope.context,
            scope.committed_boundary,
            scope.input,
            self.prompt.options_enabled,
        );
        text.push_str(&feedback.writer);
        let expression_draws =
            self.prompt.expression_styles.as_ref().map(|styles| {
                styles.draw(&scope.boundary, &scope.context.session.player_character)
            });
        if let Some(draws) = &expression_draws {
            let draws_json = serde_json::to_string(draws)?;
            text.push_str("\n\n## 本轮独立表达签\n");
            text.push_str(&draws_json);
            text.push_str("\n表达签只用于人物本轮实际发生的表达，不要求人物出场、发言或使用。不需要先抽中人设侧面；先依完整人设、当前情境与已有方向形成反应，再在相容落点局部采用。没有落点或与当前状态冲突时可不用。不得为了兑现签新增情绪、欲望、疑问、事件或互动对象；保留实际需要的回应、感谢与赞美。omit 与玩家控制边界优先，不借表达签恢复被省略人物的独立对白、动作或静默姿态。自然表达不另加手法，不默认每轮重演旧的表达套路。签是创作提示，不是世界事实或必须兑现的审校要求。");
        }
        push_turn_reminder(&mut text, self.prompt);
        Ok(WritingSession {
            history,
            draft_input: text,
            expression_draws,
        })
    }
    pub(crate) async fn draft(
        &self,
        scope: &ReviewTurn<'_>,
        session: &WritingSession,
    ) -> Result<WriterOutput<TurnDraft>> {
        self.client
            .write_context(
                &scope.writer_instructions,
                &scope.writer_context(&session.history, &session.draft_input),
                self.prompt.options_enabled,
                self.prompt.thinking_enabled,
            )
            .await
    }
    pub(crate) fn accept_draft(
        &self,
        scope: &ReviewTurn<'_>,
        session: &mut WritingSession,
        output: WriterOutput<TurnDraft>,
    ) -> Result<Written> {
        self.accept(
            scope,
            &mut session.history,
            session.draft_input.clone(),
            output,
        )
    }
    fn accept(
        &self,
        scope: &ReviewTurn<'_>,
        history: &mut Vec<ModelContent>,
        input: String,
        output: WriterOutput<TurnDraft>,
    ) -> Result<Written> {
        output.value.validate(
            self.prompt.options_enabled,
            &scope.context.session.player_character,
        )?;
        let response = writer_response(&output, self.prompt.revision_thought_signatures)?;
        history.push(ModelContent::user_text(input));
        history.push(response.clone());
        Ok(Written { output, response })
    }
    pub(crate) async fn revise(
        &self,
        scope: &ReviewTurn<'_>,
        feedback: &ReviewFeedback<'_>,
        state: &RevisionState,
        history: &mut Vec<ModelContent>,
    ) -> Result<Written> {
        let mut input = crate::components::review::inputs::writer_revision_input(
            scope.context,
            scope.committed_boundary,
            scope.input,
            &state.candidate,
            &state.repair(),
            self.prompt.options_enabled,
        );
        input.push_str(&feedback.writer);
        push_turn_reminder(&mut input, self.prompt);
        let output = self
            .client
            .write_context(
                &scope.writer_instructions,
                &scope.writer_context(history, &input),
                self.prompt.options_enabled,
                self.prompt.thinking_enabled,
            )
            .await?;
        self.accept(scope, history, input, output)
    }
}
fn push_turn_reminder(input: &mut String, writer: &WriterPrompt) {
    if let Some(reminder) = &writer.turn_reminder {
        input.push_str("\n\n");
        input.push_str(reminder.trim_end());
    }
}
