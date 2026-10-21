//! One speech-classification capability, independent of character auditing.
use super::{
    client::{CorrectorOutput, VoiceClient},
    context::{ReviewTurn, authority_for_turn_ids},
};
use crate::{
    Result,
    components::prompt::render_player_character,
    components::review::config::VoiceRecognitionConfig,
    domain::voice_monitor::{Assessment, Window},
    inference::{
        ContextKind, InputBinding, LogicalContext,
        types::{CallInput, ModelContent},
    },
};
pub(crate) struct VoiceRecognition<'a> {
    pub client: &'a dyn VoiceClient,
    pub prompt: &'a VoiceRecognitionConfig,
}
impl VoiceRecognition<'_> {
    pub async fn recognize(
        &self,
        scope: &ReviewTurn<'_>,
        window: &Window,
    ) -> Result<CorrectorOutput<Assessment>> {
        let selected_turn_ids = scope
            .context
            .transcript
            .iter()
            .filter(|t| {
                window
                    .history
                    .iter()
                    .any(|s| s.turn == t.turn.turn_sequence)
            })
            .map(|t| t.turn.id.clone())
            .collect();
        let authority = authority_for_turn_ids(
            scope.context,
            scope.attempt_id,
            scope.request_id,
            "voice_recognition",
            selected_turn_ids,
        );
        let context = LogicalContext {
            input_binding: InputBinding::Whole,
            authority: Some(authority),
            kind: ContextKind::Snapshot,
            fixed: vec![ModelContent::user_text(&scope.corrector_cache_prefix)],
            history: vec![],
            input: CallInput::Text(window.input()?),
        };
        self.client
            .recognize_voice(
                &render_player_character(
                    &self.prompt.instructions,
                    &scope.context.session.player_character,
                ),
                &render_player_character(
                    &self.prompt.question,
                    &scope.context.session.player_character,
                ),
                &context,
            )
            .await
    }
}
