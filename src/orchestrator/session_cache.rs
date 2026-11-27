//! The foreground session's committed view. A write takes its snapshot out of the
//! slot before awaiting SQLite, so cancellation between commit and publication
//! forces the next reader to recover from storage.
use super::*;
use crate::components::{
    context::TranscriptTurn, planning::state::PlanningState, writing::native_history,
};
use nekos_contracts::persistence::Boundary;
use nekos_inference::types::ModelContent;
use std::sync::Arc;
use tokio::sync::Mutex;

#[derive(Clone)]
pub struct SessionSnapshot {
    pub story: Arc<StoryContext>,
    pub planning: Option<Arc<PlanningState>>,
    pub options: Option<CheckedStoredOptions>,
    owner: std::sync::Weak<nekos_storage::SessionOwner>,
    pub(super) writer_history: Arc<Vec<ModelContent>>,
}

#[derive(Default)]
pub(super) struct SessionStorageCache {
    current: Mutex<Option<SessionSnapshot>>,
}

impl<W: StructuredClient, R: StructuredClient, P: StructuredClient> Orchestrator<W, R, P> {
    pub async fn session_snapshot(&self, session: &str) -> Result<SessionSnapshot> {
        let mut slot = self.session_cache.current.lock().await;
        let owner = self.own_session(session)?;
        let boundary = self.storage.boundary(session).await?;
        if let Some(view) = slot
            .as_mut()
            .filter(|s| s.story.session.boundary() == boundary)
        {
            // A different frontend may have replaced options at the same boundary
            // while this runtime was between leases.
            if !view.owner.ptr_eq(&Arc::downgrade(&owner)) {
                view.options = options_storage::load_options(
                    &self.storage,
                    &boundary,
                    &view.story.session.player_character,
                )
                .await?;
                view.owner = Arc::downgrade(&owner);
            }
            return Ok(view.clone());
        }
        let story = context_storage::load_context(&self.storage, session).await?;
        let boundary = story.session.boundary();
        let planning = if self.planner_enabled() {
            Some(Arc::new(
                planning_storage::planning_state(&self.storage, &boundary).await?,
            ))
        } else {
            None
        };
        let options = options_storage::load_options(
            &self.storage,
            &boundary,
            &story.session.player_character,
        )
        .await?;
        let writer_history =
            native_history::load_committed_history(&self.storage, &self.clients.draft, &story)
                .await?;
        if self.storage.boundary(session).await? != boundary {
            return Err(StorageError::ConcurrentTurnConflict.into());
        }
        tracing::debug!(
            session_id = session,
            turns = story.transcript.len(),
            "loaded committed session snapshot"
        );
        let view = SessionSnapshot {
            owner: Arc::downgrade(&owner),
            story: Arc::new(story),
            planning,
            options,
            writer_history: Arc::new(writer_history),
        };
        *slot = Some(view.clone());
        Ok(view)
    }

    pub async fn set_player_character(&self, session: &str, player: &str) -> Result<()> {
        self.set_foreground_player(&mut self.open_foreground(session)?, player)
            .await
    }

    pub async fn set_foreground_player(
        &self,
        foreground: &mut super::ForegroundSession,
        player: &str,
    ) -> Result<()> {
        let session = foreground.session_id();
        foreground.checked_owner(&self.storage)?;
        if self.storage.get_session(session).await?.player_character != player {
            foreground.drain_prewarm().await;
        }
        let session = foreground.session_id();
        let mut slot = self.session_cache.current.lock().await;
        let cached = slot.take_if(|view| view.story.session.id == session);
        self.storage.set_player_character(session, player).await?;
        if let Some(mut view) = cached {
            let updated = self.storage.get_session(session).await?;
            if updated.last_turn_id == view.story.session.last_turn_id {
                if updated.boundary() != view.story.session.boundary() {
                    view.options = options_storage::load_options(
                        &self.storage,
                        &updated.boundary(),
                        &updated.player_character,
                    )
                    .await?;
                    Arc::make_mut(&mut view.story).session = updated;
                }
                *slot = Some(view);
            }
        }
        Ok(())
    }
}

impl SessionStorageCache {
    pub(super) async fn save_options(
        &self,
        storage: &Storage,
        boundary: &Boundary,
        options: &CheckedStoredOptions,
    ) -> Result<()> {
        let mut slot = self.current.lock().await;
        let cached = slot.take_if(|view| view.story.session.boundary() == *boundary);
        options_storage::save_options(storage, boundary, options).await?;
        if let Some(mut view) = cached {
            view.options = Some(options.clone());
            *slot = Some(view);
        }
        Ok(())
    }

    pub(super) async fn commit(
        &self,
        storage: &Storage,
        pending: PendingTurn,
        planning: Option<PlanningState>,
        draft_model: &str,
    ) -> Result<CompletedTurn> {
        let mut slot = self.current.lock().await;
        let cached = slot.take_if(|view| view.story.session.boundary() == pending.expected);
        let native = (pending.writer_model == draft_model).then(|| pending.writer_response.clone());
        let (completed, inserted) = turn_storage::persist_turn(storage, pending, vec![]).await?;
        if let Some(mut view) = cached {
            if let Some(turn) = inserted {
                let story = Arc::make_mut(&mut view.story);
                let history = Arc::make_mut(&mut view.writer_history);
                history.push(native_history::committed_user_message(
                    &turn.user_input,
                    &completed.end_time,
                ));
                history.push(
                    native.unwrap_or_else(|| ModelContent::model_text(completed.narrative.clone())),
                );
                story.session.last_turn_id = Some(turn.id.clone());
                story.transcript.push(TranscriptTurn {
                    turn,
                    narrative: completed.narrative.clone(),
                });
                story.current_time.clone_from(&completed.end_time);
                if let Some(state) = planning {
                    view.planning = Some(Arc::new(state));
                }
                view.options = None;
            }
            *slot = Some(view);
        }
        Ok(completed)
    }
}
