//! The foreground session's committed view. A write takes its snapshot out of the
//! slot before awaiting SQLite, so cancellation between commit and publication
//! forces the next reader to recover from storage.
use super::{
    CheckedStoredOptions, CompletedTurn, ForegroundSession, Orchestrator, PendingTurn, Result,
    Storage, StorageError, StoryContext, StructuredClient, context_storage, options_storage,
    planning_storage, turn_storage,
};
use crate::components::{
    context::TranscriptTurn, planning::state::CheckedPlanningState, writing::native_history,
};
use nekos_contracts::persistence::Boundary;
use nekos_inference::types::ModelContent;
use std::sync::Arc;

#[derive(Clone)]
pub struct SessionSnapshot {
    pub adv: Arc<crate::components::adv::Timeline>,
    pub opening_time: Option<String>,
    pub story: Arc<StoryContext>,
    pub planning: Option<Arc<CheckedPlanningState>>,
    pub options: Option<CheckedStoredOptions>,
    pub(super) writer_history: Arc<Vec<ModelContent>>,
}

#[derive(Default)]
pub(super) struct SessionStorageCache {
    bindings: Option<Arc<()>>,
    current: Option<SessionSnapshot>,
}

impl<W: StructuredClient, R: StructuredClient, P: StructuredClient> Orchestrator<W, R, P> {
    pub async fn foreground_snapshot(
        &self,
        session: &mut ForegroundSession,
    ) -> Result<SessionSnapshot> {
        session.checked_owner(&self.storage)?;
        if session
            .cache
            .bindings
            .as_ref()
            .is_some_and(|id| !Arc::ptr_eq(id, &self.bindings_identity))
        {
            // A library caller can hand its active session to a different set of
            // model bindings. Both prepared calls and native replay depend on them.
            session.drain_prewarm().await;
            session.lanes.reset().await;
            session.cache.current.take();
        }
        session.cache.bindings = Some(self.bindings_identity.clone());
        let view = self.read_foreground_snapshot(session).await?;
        session.cache.current = Some(view.clone());
        Ok(view)
    }

    pub async fn read_foreground_snapshot(
        &self,
        session: &ForegroundSession,
    ) -> Result<SessionSnapshot> {
        session.checked_owner(&self.storage)?;
        if let Some(view) = &session.cache.current
            && session
                .cache
                .bindings
                .as_ref()
                .is_some_and(|id| Arc::ptr_eq(id, &self.bindings_identity))
            && view.story.session.boundary() == self.storage.boundary(session.session_id()).await?
        {
            return Ok(view.clone());
        }
        self.session_snapshot(session.session_id()).await
    }

    pub async fn session_snapshot(&self, session: &str) -> Result<SessionSnapshot> {
        let story = context_storage::load_context(&self.storage, session).await?;
        let opening_time = context_storage::opening_time(&self.storage, &story).await?;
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
        let adv =
            crate::components::adv::Timeline::load(&self.clients.catalog, &self.storage, &story)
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
            story: Arc::new(story),
            opening_time,
            adv: Arc::new(adv),
            planning,
            options,
            writer_history: Arc::new(writer_history),
        };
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
            self.release_images(session).await;
            foreground.drain_prewarm().await;
            foreground.lanes.reset().await;
        }
        let owner = foreground.checked_owner(&self.storage)?;
        let session = owner.session_id();
        let slot = &mut foreground.cache.current;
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
        &mut self,
        storage: &Storage,
        boundary: &Boundary,
        options: &CheckedStoredOptions,
    ) -> Result<()> {
        let slot = &mut self.current;
        let cached = slot.take_if(|view| view.story.session.boundary() == *boundary);
        options_storage::save_options(storage, boundary, options).await?;
        if let Some(mut view) = cached {
            view.options = Some(options.clone());
            *slot = Some(view);
        }
        Ok(())
    }

    pub(super) async fn commit(
        &mut self,
        storage: &Storage,
        pending: PendingTurn,
        adv: Option<crate::components::adv::CheckedTrack>,
        planning: Option<CheckedPlanningState>,
        draft_model: &str,
    ) -> Result<CompletedTurn> {
        let slot = &mut self.current;
        let cached = slot.take_if(|view| view.story.session.boundary() == pending.expected);
        let committed_writer = cached.is_some().then(|| {
            (
                pending.writer_model.clone(),
                pending.writer_response.clone(),
            )
        });
        let documents = adv
            .as_ref()
            .map(crate::components::adv::CheckedTrack::documents)
            .transpose()?
            .unwrap_or_default();
        let (completed, inserted) = turn_storage::persist_turn(storage, pending, documents).await?;
        if let Some(mut view) = cached {
            if let Some(turn) = inserted {
                let (writer_model, writer_response) =
                    committed_writer.expect("captured when cached view is present");
                let story = Arc::make_mut(&mut view.story);
                let history = Arc::make_mut(&mut view.writer_history);
                native_history::append_committed_turn_for_model(
                    history,
                    draft_model,
                    &turn.user_input,
                    &completed.end_time,
                    &completed.narrative,
                    &writer_model,
                    writer_response,
                );
                if let Some(track) = adv {
                    Arc::make_mut(&mut view.adv).insert(turn.id.clone(), track);
                }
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
