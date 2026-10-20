use super::{NARRATIVE, WORLD, WRITER_RESPONSE, world_document};
use crate::{
    Error, Result,
    contracts::persistence::{ArchivedTurn, Boundary, CommitBatch, Document},
    llm::ModelContent,
    runtime_types::{
        CompletedTurn, ContextDraft, PendingTurn, Session, SuggestedOption, TranscriptTurn,
        TurnDraft,
    },
    storage::Storage,
    world::WorldState,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
#[derive(Serialize, Deserialize)]
struct NativeReceipt {
    model: String,
    message: ModelContent,
}
impl Storage {
    pub async fn world_state(&self, session: &Session) -> Result<WorldState> {
        let document = self
            .document_at(&Boundary::from(session), WORLD)
            .await?
            .ok_or(Error::IncompatibleWorldState)?;
        if document.version != 16 {
            return Err(Error::IncompatibleWorldState);
        }
        WorldState::decode(&serde_json::to_string(
            &document.payload.ok_or(Error::IncompatibleWorldState)?,
        )?)
    }
    pub async fn commit_turn(&self, pending: PendingTurn) -> Result<CompletedTurn> {
        self.commit_turn_with_documents(pending, vec![]).await
    }
    /// Workflows add arbitrary component state to the same atomic gameplay commit.
    pub async fn commit_turn_with_documents(
        &self,
        pending: PendingTurn,
        mut documents: Vec<Document>,
    ) -> Result<CompletedTurn> {
        documents.push(Document::encode(NARRATIVE, 1, &pending.result)?);
        documents.push(Document::encode(
            WRITER_RESPONSE,
            1,
            &NativeReceipt {
                model: pending.writer_model,
                message: pending.writer_response,
            },
        )?);
        if let Some(world) = pending.world_snapshot {
            documents.push(world_document(&world)?);
        }
        let receipt = self
            .commit_batch(CommitBatch {
                expected: Boundary {
                    session_id: pending.session_id,
                    head: pending.parent_turn_id,
                    context_revision: pending.context_revision,
                },
                turn_id: pending.turn_id,
                request_id: pending.request_id,
                turn_sequence: pending.turn_sequence,
                user_input: pending.user_input,
                end_time: pending.end_time,
                usage: pending.usage,
                attempt_id: pending.attempt_id,
                documents,
            })
            .await?;
        self.completed_turn(receipt.turn).await
    }
    async fn completed_turn(&self, turn: ArchivedTurn) -> Result<CompletedTurn> {
        let draft = self
            .narratives(std::slice::from_ref(&turn.id))
            .await?
            .remove(&turn.id)
            .ok_or_else(|| Error::InvalidStoredDocument("committed narrative is missing".into()))?;
        Ok(CompletedTurn {
            turn_id: turn.id,
            request_id: turn.request_id,
            narrative: draft.narrative,
            options: draft.options,
            end_time: turn.end_time,
        })
    }
    pub async fn completed_by_request(
        &self,
        session_id: &str,
        request_id: &str,
    ) -> Result<Option<CompletedTurn>> {
        match self.turn_by_request(session_id, request_id).await? {
            Some(turn) => Ok(Some(self.completed_turn(turn).await?)),
            None => Ok(None),
        }
    }
    async fn narratives(&self, ids: &[String]) -> Result<BTreeMap<String, TurnDraft>> {
        self.documents_at_turns(ids, NARRATIVE)
            .await?
            .into_iter()
            .map(|(id, doc)| Ok((id, doc.decode(1)?)))
            .collect()
    }
    pub async fn transcript(&self, session_id: &str) -> Result<Vec<TranscriptTurn>> {
        let turns = self.history(session_id).await?;
        let ids = turns.iter().map(|t| t.id.clone()).collect::<Vec<_>>();
        let mut texts = self.narratives(&ids).await?;
        turns
            .into_iter()
            .map(|turn| {
                let narrative = texts
                    .remove(&turn.id)
                    .ok_or_else(|| {
                        Error::InvalidStoredDocument(format!("missing narrative for {}", turn.id))
                    })?
                    .narrative;
                Ok(TranscriptTurn { turn, narrative })
            })
            .collect()
    }
    pub async fn load_context(&self, session_id: &str) -> Result<ContextDraft> {
        let session = self.get_session(session_id).await?;
        // Pin history to the head captured above, even if a different request commits concurrently.
        let transcript = self.transcript_at(&session).await?;
        let initial_time = self.session_initial_time(session_id).await?;
        let current_time = transcript
            .last()
            .map_or(initial_time, |t| t.turn.end_time.clone());
        let scene_context = match &session.scene_id {
            Some(id) => self.scene_context(id).await?,
            None => String::new(),
        };
        Ok(ContextDraft {
            character_canon: self.character_canon(session_id).await?,
            session,
            current_time,
            scene_context,
            transcript,
        })
    }
    async fn transcript_at(&self, session: &Session) -> Result<Vec<TranscriptTurn>> {
        let turns = self
            .history_from_head(session.last_turn_id.clone(), None)
            .await?;
        let mut texts = self
            .narratives(&turns.iter().map(|t| t.id.clone()).collect::<Vec<_>>())
            .await?;
        turns
            .into_iter()
            .map(|turn| {
                let narrative = texts
                    .remove(&turn.id)
                    .ok_or_else(|| {
                        Error::InvalidStoredDocument("missing committed narrative".into())
                    })?
                    .narrative;
                Ok(TranscriptTurn { turn, narrative })
            })
            .collect()
    }
    pub async fn search_history(
        &self,
        session_id: &str,
        query: &str,
    ) -> Result<Vec<TranscriptTurn>> {
        if query.is_empty() {
            return Ok(vec![]);
        }
        Ok(self
            .transcript(session_id)
            .await?
            .into_iter()
            .filter(|t| t.turn.user_input.contains(query) || t.narrative.contains(query))
            .take(20)
            .collect())
    }
    pub async fn last_options(&self, session_id: &str) -> Result<Vec<SuggestedOption>> {
        let session = self.get_session(session_id).await?;
        let Some(id) = session.last_turn_id else {
            return Ok(vec![]);
        };
        Ok(self
            .narratives(std::slice::from_ref(&id))
            .await?
            .remove(&id)
            .map_or_else(Vec::new, |d| d.options))
    }
    pub async fn writer_response(
        &self,
        turn_id: &str,
        model: &str,
    ) -> Result<Option<ModelContent>> {
        Ok(self
            .writer_responses(vec![turn_id.into()], model)
            .await?
            .remove(turn_id))
    }
    pub(crate) async fn writer_responses(
        &self,
        turn_ids: Vec<String>,
        model: &str,
    ) -> Result<BTreeMap<String, ModelContent>> {
        let mut responses = BTreeMap::new();
        for (id, doc) in self.documents_at_turns(&turn_ids, WRITER_RESPONSE).await? {
            let receipt: NativeReceipt = doc.decode(1)?;
            if receipt.model == model {
                responses.insert(id, receipt.message);
            }
        }
        Ok(responses)
    }
    pub async fn planner_step(
        &self,
        key: &str,
        request: &str,
        candidate: Option<&crate::background::BackgroundOutput>,
    ) -> Result<Option<crate::background::BackgroundOutput>> {
        let value = candidate.map(serde_json::to_value).transpose()?;
        self.prepared_step(key, request, value.as_ref())
            .await?
            .map(serde_json::from_value)
            .transpose()
            .map_err(Into::into)
    }
    pub async fn canonical_turn_marker(&self, turn_id: &str) -> Result<String> {
        let turn = self.turn(turn_id).await?;
        let narrative = self
            .narratives(std::slice::from_ref(&turn.id))
            .await?
            .remove(&turn.id)
            .ok_or_else(|| Error::InvalidStoredDocument("missing committed narrative".into()))?
            .narrative;
        Ok(canonical_marker(
            &turn.id,
            &turn.user_input,
            &narrative,
            &turn.end_time,
        ))
    }
    pub async fn canonical_markers_after(
        &self,
        session_id: &str,
        after: Option<&str>,
    ) -> Result<Vec<(String, String)>> {
        let session = self.get_session(session_id).await?;
        let turns = self
            .history_from_head(session.last_turn_id, after.map(str::to_owned))
            .await?;
        let mut texts = self
            .narratives(&turns.iter().map(|t| t.id.clone()).collect::<Vec<_>>())
            .await?;
        turns
            .into_iter()
            .map(|turn| {
                let text = texts.remove(&turn.id).ok_or_else(|| {
                    Error::InvalidStoredDocument("missing committed narrative".into())
                })?;
                let marker =
                    canonical_marker(&turn.id, &turn.user_input, &text.narrative, &turn.end_time);
                Ok((turn.id, marker))
            })
            .collect()
    }
}
fn canonical_marker(id: &str, input: &str, narrative: &str, end_time: &str) -> String {
    format!(
        "[NEKOS_CANONICAL_TURN id={id}] Repeated markers with this id denote the same canonical turn and must not be counted twice. Earlier candidates and audit reviews for this turn are revision-process records only. FINAL replaces those candidates; issues resolved in FINAL must not be treated as defects in later turns. Only FINAL is canonical.\nUSER:\n{input}\nFINAL:\n{narrative}\nEND_TIME:{end_time}"
    )
}
