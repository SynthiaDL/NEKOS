//! Draft generation and committed-label backfill.
use super::{
    AttemptTrace, CorrectorClient, ModelContent, ModelMetrics, Result, ReviewFeedback,
    ReviewPipeline, ReviewTurn, WriterClient, WriterContext, WriterOutput, log_writer_completion,
    push_turn_reminder, writer_response, writer_tail,
};
pub(super) struct Drafted {
    pub(super) output: WriterOutput<crate::runtime_types::TurnDraft>,
    pub(super) response: ModelContent,
    pub(super) history: Vec<ModelContent>,
    pub(super) balance_history: Option<crate::orchestrator::balance::History>,
}
impl<W: WriterClient, C: CorrectorClient> ReviewPipeline<'_, W, C> {
    pub(super) async fn generate_draft(
        &self,
        scope: &ReviewTurn<'_>,
        feedback: &ReviewFeedback<'_>,
        trace: &mut AttemptTrace<'_>,
    ) -> Result<Drafted> {
        let context = scope.context;
        let input = scope.input;
        let attempt_id = scope.attempt_id;
        let committed_boundary = scope.committed_boundary;
        let writer_instructions = &scope.writer_instructions;
        let writer_context = WriterContext {
            storage: self.storage,
            writer: self.writer,
        };
        let mut writer_history = writer_context.writer_history(context, 0).await?;
        let mut draft_input = writer_tail(
            context,
            committed_boundary,
            input,
            self.prompts.writer.options_enabled,
        );
        draft_input.push_str(&feedback.writer);
        self.append_expression_styles(scope, &mut draft_input, trace)
            .await?;
        let recognizer = scope.recognizer(self.prompts.corrector.sliding_window_turns);
        let balance = self.prompts.corrector.balance.as_ref();
        let mut balance_history = match balance {
            Some(config) => Some(self.balance_history(context, config).await?),
            None => None,
        };
        push_turn_reminder(&mut draft_input, &self.prompts.writer);
        // Labels of committed turns not yet recognized are filled in while the Writer drafts.
        let backfill = async {
            match (balance, &balance_history) {
                (Some(config), Some(history)) if !history.missing.is_empty() => self
                    .recognize(&recognizer, config, "", &history.missing)
                    .await
                    .map(Some),
                _ => Ok(None),
            }
        };
        let first_context = scope.writer_context(&writer_history, &draft_input);
        let (draft_output, backfill) = futures::join!(
            self.writer.write_context(
                writer_instructions,
                &first_context,
                self.prompts.writer.options_enabled,
                self.prompts.writer.thinking_enabled,
            ),
            backfill
        );
        if let Ok(output) = &draft_output {
            trace
                .record_model_stage(
                    "writer_draft",
                    self.writer.backend_name(),
                    self.writer.model_name(),
                    output,
                )
                .await?;
        }
        if let Ok(Some((output, _, _))) = &backfill {
            trace
                .record_model_stage(
                    "balance_recognition_history",
                    self.corrector.backend_name(),
                    self.corrector.model_name(),
                    output,
                )
                .await?;
        }
        let draft_output = draft_output?;
        draft_output.value.validate(
            self.prompts.writer.options_enabled,
            &context.session.player_character,
        )?;
        if let (Some(config), Some(history), Some((_, labels, _))) =
            (balance, balance_history.as_mut(), backfill?)
        {
            let labels = history.complete(labels);
            self.storage
                .save_balance_labels(&config.version, &labels)
                .await?;
        }
        // Missing a positive relation expression is not a violation. Keep the first draft;
        // concrete character issues and frequency drift still go through audits and revision.
        // Keep the provider-native response only inside this attempt. It lets a revision resume
        // the draft's reasoning without carrying opaque thought state into future story turns.
        let draft_response = writer_response(
            &draft_output,
            self.prompts.writer.revision_thought_signatures,
        )?;
        log_writer_completion("draft", attempt_id, None, &draft_output);
        writer_history.push(ModelContent::user_text(draft_input.clone()));
        writer_history.push(draft_response.clone());

        Ok(Drafted {
            output: draft_output,
            response: draft_response,
            history: writer_history,
            balance_history,
        })
    }
}

impl<W: WriterClient, C: CorrectorClient> ReviewPipeline<'_, W, C> {
    async fn append_expression_styles(
        &self,
        scope: &ReviewTurn<'_>,
        input: &mut String,
        trace: &mut AttemptTrace<'_>,
    ) -> Result<()> {
        let context = scope.context;
        if let Some(styles) = &self.prompts.writer.expression_styles {
            let draws = styles.draw(&scope.boundary, &context.session.player_character);
            let draws_json = serde_json::to_string(&draws)?;
            trace
                .record_stage(
                    "expression_draw",
                    "local",
                    "equal_weight_rng",
                    &draws_json,
                    ModelMetrics::default(),
                )
                .await?;
            input.push_str("\n\n## 本轮独立表达签\n");
            input.push_str(&draws_json);
            input.push_str("\n表达签只用于人物本轮实际发生的表达，不要求人物出场、发言或使用。不需要先抽中人设侧面；先依完整人设、当前情境与已有方向形成反应，再在相容落点局部采用。没有落点或与当前状态冲突时可不用。不得为了兑现签新增情绪、欲望、疑问、事件或互动对象；保留实际需要的回应、感谢与赞美。omit 与玩家控制边界优先，不借表达签恢复被省略人物的独立对白、动作或静默姿态。自然表达不另加手法，不默认每轮重演旧的表达套路。签是创作提示，不是世界事实或必须兑现的审校要求。");
        }
        Ok(())
    }
}
