//! Command effects and selected-session state; no terminal formatting or I/O.
use super::{
    command::Command,
    files,
    result::{Event, Execution, Failure, LatestTurnEcho, SessionEcho, SessionRow},
    selector,
};
use nekos::Result;
use nekos::components::context::StoryContext;
use nekos::components::persistence::Error as PersistenceError;
use nekos::components::planning::persistence as planning_storage;
use nekos::components::scenes::SceneFile;
use nekos::components::scenes::persistence as scene_storage;
use nekos::components::sessions;
use nekos::orchestrator::{ForegroundSession, Orchestrator, TurnProgress};
use nekos_contracts::persistence::{AttemptKind, Boundary};
use nekos_inference::types::StructuredClient;
use nekos_storage::Error as StorageError;
use std::path::{Path, PathBuf};
use time::{OffsetDateTime, format_description::well_known::Rfc3339};

#[derive(Clone)]
enum RetryableAction {
    Turn {
        boundary: Boundary,
        input: String,
        request_id: String,
    },
    Options {
        boundary: Boundary,
        hint: Option<String>,
        request_id: String,
    },
}

pub(super) struct Executor<'a, W, C, P> {
    runtime: &'a Orchestrator<W, C, P>,
    player_character: &'a str,
    pub(super) foreground: Option<ForegroundSession>,
    pub(super) initial_warning: Option<String>,
    scenes_dir: PathBuf,
    interactive: bool,
    last_retryable: Option<RetryableAction>,
}

impl<'a, W: StructuredClient, C: StructuredClient, P: nekos_inference::types::StructuredClient>
    Executor<'a, W, C, P>
{
    pub async fn new(
        runtime: &'a Orchestrator<W, C, P>,
        player_character: &'a str,
        scenes_dir: PathBuf,
    ) -> Result<Self> {
        let current_session_id = runtime
            .storage()
            .list_sessions()
            .await?
            .into_iter()
            .next()
            .map(|s| s.id);
        let (foreground, initial_warning) = match current_session_id {
            Some(id) => match runtime.open_foreground(&id) {
                Ok(mut owner) => {
                    runtime.foreground_snapshot(&mut owner).await?;
                    (Some(owner), None)
                }
                Err(error)
                    if matches!(
                        error.downcast_ref::<StorageError>(),
                        Some(StorageError::SessionBusy(_))
                    ) =>
                {
                    (None, Some(error.to_string()))
                }
                Err(error) => return Err(error),
            },
            None => (None, None),
        };
        Ok(Self {
            runtime,
            player_character,
            foreground,
            initial_warning,
            scenes_dir,
            interactive: false,
            last_retryable: None,
        })
    }

    pub fn with_interactive(mut self, interactive: bool) -> Self {
        self.interactive = interactive;
        self
    }

    pub(super) fn foreground(&self) -> Option<&std::sync::Arc<nekos_storage::SessionOwner>> {
        self.foreground.as_ref().map(ForegroundSession::owner)
    }

    pub fn current_session_id(&self) -> Option<&str> {
        self.foreground.as_ref().map(ForegroundSession::session_id)
    }

    async fn select_session(
        &mut self,
        session: &nekos_contracts::persistence::Session,
        owner: std::sync::Arc<nekos_storage::SessionOwner>,
    ) -> Result<()> {
        debug_assert_eq!(session.id, owner.session_id());
        if self.current_session_id() != Some(owner.session_id()) {
            let mut target = ForegroundSession::claim(owner)?;
            self.runtime.foreground_snapshot(&mut target).await?;
            if let Some(old) = &mut self.foreground {
                old.transfer_wish(&mut target, self.runtime.storage())
                    .await?;
            }
            if let Some(old) = self.foreground.replace(target) {
                old.close().await;
            }
        }
        self.last_retryable = None;
        Ok(())
    }

    pub async fn initial_echo(&self) -> Option<SessionEcho> {
        if let Some(session_id) = self.current_session_id() {
            self.session_echo(session_id).await.ok()
        } else {
            None
        }
    }

    pub async fn available_scene_ids(&self) -> Vec<String> {
        let mut ids = std::collections::BTreeSet::new();
        if let Ok(imported) = self.runtime.storage().list_scenes().await {
            for scene in imported {
                ids.insert(scene.id);
            }
        }
        if let Ok(scan) = crate::cli::repl::files::scan_scenes(&self.scenes_dir).await {
            for (_, scene) in scan.files {
                ids.insert(scene.id().to_owned());
            }
        }
        ids.into_iter().collect()
    }

    pub async fn available_session_ids(&self) -> Vec<String> {
        let mut ids = Vec::new();
        if let Ok(sessions) = self.runtime.storage().list_sessions().await {
            for session in sessions {
                ids.push(crate::cli::repl::selector::short_id(&session.id).to_owned());
            }
        }
        ids
    }

    async fn snapshot(&self, id: &str) -> Result<nekos::orchestrator::SessionSnapshot> {
        if let Some(session) = self.foreground.as_ref().filter(|s| s.session_id() == id) {
            self.runtime.read_foreground_snapshot(session).await
        } else {
            self.runtime.session_snapshot(id).await
        }
    }
    pub async fn session_echo(&self, session_id: &str) -> Result<SessionEcho> {
        let snapshot = self.snapshot(session_id).await?;
        let context = snapshot.story;
        let session = &context.session;
        let scene_title = if let Some(scene_id) = &session.scene_id {
            self.runtime
                .storage()
                .list_scenes()
                .await?
                .into_iter()
                .find(|s| s.id == *scene_id)
                .map(|s| s.title)
        } else {
            None
        };
        let latest_turn = context.transcript.last().map(|last| {
            Box::new(LatestTurnEcho {
                turn_sequence: last.turn.turn_sequence,
                user_input: last.turn.user_input.clone(),
                narrative: last.narrative.clone(),
                end_time: last.turn.end_time.clone(),
            })
        });
        let options = snapshot.options;
        Ok(SessionEcho {
            session_id: session.id.clone(),
            scene_id: session.scene_id.clone(),
            player_character: session.player_character.clone(),
            turn_count: context.transcript.len(),
            world_time: context.current_time.clone(),
            fork_origin: session.fork_origin.clone(),
            scene_title,
            latest_turn,
            options,
        })
    }

    fn session_id(&self) -> Result<&str> {
        self.current_session_id()
            .ok_or_else(|| crate::cli::error::Error::NoCurrentSession.into())
    }

    async fn planning_state(
        &self,
        boundary: &Boundary,
    ) -> Result<nekos::components::planning::state::PlanningState> {
        let snapshot = self.snapshot(&boundary.session_id).await?;
        if let Some(state) = snapshot
            .planning
            .filter(|_| snapshot.story.session.boundary() == *boundary)
        {
            return Ok((*state).clone());
        }
        Ok(planning_storage::planning_state(self.runtime.storage(), boundary).await?)
    }

    async fn context(&self) -> Result<std::sync::Arc<StoryContext>> {
        Ok(self.snapshot(self.session_id()?).await?.story)
    }

    pub async fn execute_with(
        &mut self,
        command: Command,
        progress: &(dyn Fn(TurnProgress) + Send + Sync),
        cancel: Option<tokio::sync::oneshot::Receiver<()>>,
    ) -> Execution {
        let mut execution = Execution {
            events: vec![],
            quit: false,
            failure: None,
        };
        if command == Command::Quit {
            execution.quit = true;
            return execution;
        }
        if let Err(error) = Box::pin(self.apply(command, progress, cancel, &mut execution)).await {
            execution.failure = Some(Failure::Command(error));
        }
        execution
    }

    pub async fn execute(&mut self, command: Command) -> Execution {
        self.execute_with(command, &|_| {}, None).await
    }

    async fn apply(
        &mut self,
        command: Command,
        progress: &(dyn Fn(TurnProgress) + Send + Sync),
        cancel: Option<tokio::sync::oneshot::Receiver<()>>,
        execution: &mut Execution,
    ) -> Result<()> {
        let submitted_at = std::time::Instant::now();
        let events = &mut execution.events;
        match command {
            Command::Quit => unreachable!("quit is handled before applying commands"),
            Command::Continue => {
                self.execute_turn(
                    "",
                    uuid::Uuid::now_v7().to_string(),
                    progress,
                    cancel,
                    submitted_at,
                    execution,
                )
                .await?;
            }
            Command::Retry => {
                let Some(action) = self.last_retryable.clone() else {
                    anyhow::bail!("当前没有可重试的回合或建议选项请求");
                };
                let current_boundary = self.runtime.storage().boundary(self.session_id()?).await?;
                match action {
                    RetryableAction::Turn {
                        boundary,
                        input,
                        request_id,
                    } => {
                        if current_boundary != boundary {
                            anyhow::bail!("当前会话状态已改变，无法重试");
                        }
                        self.execute_turn(&input, request_id, progress, cancel, submitted_at, execution)
                            .await?;
                    }
                    RetryableAction::Options {
                        boundary,
                        hint,
                        request_id,
                    } => {
                        if current_boundary != boundary {
                            anyhow::bail!("当前会话状态已改变，无法重试");
                        }
                        self.execute_options(hint, request_id, progress, cancel, execution)
                            .await?;
                    }
                }
            }
            Command::Options(hint) => {
                self.execute_options(
                    hint,
                    uuid::Uuid::now_v7().to_string(),
                    progress,
                    cancel,
                    execution,
                )
                .await?;
            }
            Command::Choose { index, edit } => {
                let session_id = self.session_id()?.to_owned();
                let stored = self.snapshot(&session_id).await?.options;
                let Some(stored) = stored else {
                    anyhow::bail!("当前边界没有可供选择的建议选项（可使用 :options 生成）");
                };
                if index == 0 || index > stored.options.len() {
                    anyhow::bail!(
                        "选项编号无效: {index}（有效范围: 1..={}）",
                        stored.options.len()
                    );
                }
                let option = &stored.options[index - 1];
                if edit {
                    if !self.interactive {
                        anyhow::bail!("--edit 仅支持交互式终端");
                    }
                    events.push(Event::OptionPrefill {
                        index,
                        input: option.input.clone(),
                    });
                } else {
                    events.push(Event::OptionChosen {
                        index,
                        input: option.input.clone(),
                    });
                    self.execute_turn(
                        &option.input,
                        uuid::Uuid::now_v7().to_string(),
                        progress,
                        cancel,
                        submitted_at,
                        execution,
                    )
                    .await?;
                }
            }
            Command::SessionList => {
                let event = self.list_sessions().await?;
                events.push(event);
            }
            Command::SessionNew(scene) => {
                self.create_session(scene.as_deref(), events).await?;
            }
            Command::SessionLoad(selector) => {
                let event = self.load_session(selector).await?;
                events.push(event);
            }
            Command::SceneLoad(path) => {
                let event = Event::SceneLoaded(
                    scene_storage::import_scene(
                        self.runtime.storage(),
                        files::load_scene(path).await?,
                    )
                    .await?,
                );
                events.push(event);
            }
            Command::SceneList => {
                let event = self.list_scenes(events).await?;
                events.push(event);
            }
            Command::Export { force, path } => {
                let turns =
                    files::export_session(self.context().await?.as_ref(), &path, force).await?;
                events.push(Event::Exported { path, turns });
            }
            Command::PlayerShow => {
                let player = self.context().await?.session.player_character.clone();
                events.push(Event::Player(player));
            }
            Command::PlayerSet(player) => {
                self.last_retryable = None;
                self.runtime
                    .set_foreground_player(
                        self.foreground
                            .as_mut()
                            .ok_or(crate::cli::error::Error::NoCurrentSession)?,
                        &player,
                    )
                    .await?;
                events.push(Event::PlayerSet(player));
            }
            Command::Fork { turn, before } => {
                let event = self.fork(turn, before).await?;
                events.push(event);
            }
            Command::DebugState => {
                events.push(Event::State(self.context().await?));
            }
            Command::DebugContext => {
                let context = self.context().await?;
                events.push(Event::Context {
                    scene: context.scene_context.clone(),
                });
            }
            Command::DebugConfig => {
                events.push(Event::Config(Box::new(self.runtime.debug_config())));
            }
            Command::DebugLanes => {
                let boundary = self.runtime.storage().boundary(self.session_id()?).await?;
                let lanes = self
                    .runtime
                    .storage()
                    .backend_conversations_for_session(&boundary.session_id)
                    .await?;
                let lanes = lanes
                    .into_iter()
                    .filter(|lane| lane.authority.boundary() == boundary)
                    .collect();
                let context_windows = self.runtime.model_context_windows();
                events.push(Event::Lanes {
                    boundary,
                    lanes,
                    context_windows,
                });
            }
            Command::DebugOptions { json } => {
                let options = self.snapshot(self.session_id()?).await?.options;
                events.push(Event::DebugOptions { options, json });
            }
            Command::DebugPlanning(action) => {
                let boundary = self.runtime.storage().boundary(self.session_id()?).await?;
                let state = self.planning_state(&boundary).await?;
                events.push(Event::Planning {
                    state: Box::new(state),
                    action,
                });
            }
            Command::DebugDrama(view) => {
                let context = self.context().await?;
                let state = self.planning_state(&context.session.boundary()).await?;
                let turn = context
                    .transcript
                    .last()
                    .map(|t| t.turn.turn_number())
                    .transpose()?
                    .unwrap_or(0);
                events.push(Event::Drama {
                    state: state.drama.map(Box::new),
                    turn,
                    view,
                });
            }
            Command::DebugHistory { all, limit, turn } => {
                let event = self.history(all, limit, turn).await?;
                events.push(event);
            }
            Command::DebugAttempts {
                all,
                limit,
                kind,
                status,
            } => {
                let event = self.attempts(all, limit, kind, status).await?;
                events.push(event);
            }
            Command::DebugAttempt {
                selector,
                turn,
                kind,
                stage,
                input,
            } => {
                let event = self.attempt(selector, turn, kind, stage, input).await?;
                events.push(event);
            }
            Command::Turn(input) => {
                self.execute_turn(
                    &input,
                    uuid::Uuid::now_v7().to_string(),
                    progress,
                    cancel,
                    submitted_at,
                    execution,
                )
                .await?;
            }
        }
        Ok(())
    }

    async fn execute_turn(
        &mut self,
        input: &str,
        request_id: String,
        progress: &(dyn Fn(TurnProgress) + Send + Sync),
        cancel: Option<tokio::sync::oneshot::Receiver<()>>,
        submitted_at: std::time::Instant,
        execution: &mut Execution,
    ) -> Result<()> {
        let session_id = self.session_id()?.to_owned();
        let boundary = self.runtime.storage().boundary(&session_id).await?;

        let result = self
            .runtime
            .run_submitted_turn_in(
                self.foreground.as_mut().expect("selected session"),
                input,
                &request_id,
                progress,
                cancel,
                submitted_at,
            )
            .await;

        match result {
            Ok(outcome) => {
                self.last_retryable = None;
                execution.events.push(Event::Turn(outcome.turn));
                if !outcome.context_warnings.is_empty() {
                    execution
                        .events
                        .push(Event::ContextWarnings(outcome.context_warnings));
                }
            }
            Err(err)
                if err
                    .downcast_ref::<nekos::orchestrator::TurnCancelled>()
                    .is_some() =>
            {
                self.last_retryable = Some(RetryableAction::Turn {
                    boundary,
                    input: input.to_owned(),
                    request_id,
                });
                execution.events.push(Event::TurnCancelled);
            }
            Err(err) => {
                self.last_retryable = Some(RetryableAction::Turn {
                    boundary,
                    input: input.to_owned(),
                    request_id,
                });
                execution.failure = Some(Failure::Turn(err));
            }
        }
        Ok(())
    }

    async fn execute_options(
        &mut self,
        hint: Option<String>,
        request_id: String,
        progress: &(dyn Fn(TurnProgress) + Send + Sync),
        cancel: Option<tokio::sync::oneshot::Receiver<()>>,
        execution: &mut Execution,
    ) -> Result<()> {
        let session_id = self.session_id()?.to_owned();
        let boundary = self.runtime.storage().boundary(&session_id).await?;

        let result = self
            .runtime
            .run_options_in(
                self.foreground.as_mut().expect("selected session"),
                hint.as_deref(),
                &request_id,
                progress,
                cancel,
            )
            .await;

        match result {
            Ok(outcome) => {
                self.last_retryable = None;
                execution.events.push(Event::Options(outcome.options));
                if !outcome.context_warnings.is_empty() {
                    execution
                        .events
                        .push(Event::ContextWarnings(outcome.context_warnings));
                }
            }
            Err(err)
                if err
                    .downcast_ref::<nekos::orchestrator::TurnCancelled>()
                    .is_some() =>
            {
                self.last_retryable = Some(RetryableAction::Options {
                    boundary,
                    hint,
                    request_id,
                });
                execution.events.push(Event::TurnCancelled);
            }
            Err(err) => {
                self.last_retryable = Some(RetryableAction::Options {
                    boundary,
                    hint,
                    request_id,
                });
                execution.failure = Some(Failure::Turn(err));
            }
        }
        Ok(())
    }

    async fn list_scenes(&self, events: &mut Vec<Event>) -> Result<Event> {
        let imported = self.runtime.storage().list_scenes().await?;
        let files = discover_scenes(&self.scenes_dir, events).await?;
        Ok(Event::Scenes { imported, files })
    }

    async fn list_sessions(&self) -> Result<Event> {
        let mut rows = Vec::new();
        for session in self.runtime.storage().list_sessions().await? {
            let (time, turn_count) = if self.current_session_id() == Some(session.id.as_str()) {
                let view = self.context().await?;
                (view.current_time.clone(), view.transcript.len())
            } else if let Some(head) = &session.last_turn_id {
                let turn = self.runtime.storage().turn(head).await?;
                let count = turn.turn_number()?;
                (turn.end_time, count)
            } else {
                (
                    self.runtime
                        .storage()
                        .session_initial_time(&session.id)
                        .await?,
                    0,
                )
            };
            rows.push(SessionRow {
                session,
                time,
                turn_count,
            });
        }
        Ok(Event::Sessions(rows))
    }

    async fn load_session(&mut self, selector: String) -> Result<Event> {
        let sessions = self.runtime.storage().list_sessions().await?;
        let session = selector::resolve_identifier(&sessions, &selector, |s| &s.id)?;
        let owner = match self
            .foreground
            .as_ref()
            .filter(|s| s.session_id() == session.id)
        {
            Some(current) => current.owner().clone(),
            None => self.runtime.own_session(&session.id)?,
        };
        self.select_session(session, owner).await?;
        let echo = self.session_echo(&session.id).await.ok();
        Ok(Event::SessionLoaded {
            id: session.id.clone(),
            echo,
        })
    }

    async fn fork(&mut self, turn: Option<String>, before: Option<String>) -> Result<Event> {
        let session_id = self.session_id()?.to_owned();
        let story = self.context().await?;
        let history = &story.transcript;
        let (head, desc) = if let Some(before_sel) = before {
            match selector::resolve_turn(history, &before_sel, |t| &t.turn.id)? {
                selector::TurnSelection::Empty => anyhow::bail!("无法在第 0 轮之前分叉"),
                selector::TurnSelection::Turn(target) => (
                    target.turn.parent_turn_id.clone(),
                    format!("回合 #{} 之前", target.turn.turn_sequence),
                ),
            }
        } else if let Some(turn_sel) = turn {
            match selector::resolve_turn(history, &turn_sel, |t| &t.turn.id)? {
                selector::TurnSelection::Empty => {
                    (None, "第 0 轮（首轮之前的空白分支）".to_string())
                }
                selector::TurnSelection::Turn(target) => (
                    Some(target.turn.id.clone()),
                    format!("回合 #{}（含）", target.turn.turn_sequence),
                ),
            }
        } else {
            (
                history.last().map(|entry| entry.turn.id.clone()),
                format!("当前 HEAD（保留全部 {} 轮）", history.len()),
            )
        };
        let (new_session, owner) = sessions::fork_owned(
            self.runtime.storage(),
            &session_id,
            head.as_deref(),
            self.runtime.planner_enabled(),
        )
        .await?;
        self.select_session(&new_session, owner).await?;
        let echo = self.session_echo(&new_session.id).await.ok();
        Ok(Event::Forked {
            session: new_session,
            target_description: desc,
            echo,
        })
    }

    async fn history(
        &self,
        all: bool,
        limit: Option<usize>,
        turn: Option<String>,
    ) -> Result<Event> {
        let transcript = &self.context().await?.transcript;
        let entries = if let Some(turn_sel) = turn {
            match selector::resolve_turn(transcript, &turn_sel, |t| &t.turn.id)? {
                selector::TurnSelection::Empty => vec![],
                selector::TurnSelection::Turn(t) => vec![t.clone()],
            }
        } else {
            let count = if all {
                transcript.len()
            } else {
                limit.unwrap_or(10)
            };
            let start = transcript.len().saturating_sub(count);
            transcript[start..].to_vec()
        };
        let mut attempts = Vec::with_capacity(entries.len());
        for entry in &entries {
            let attempt = self
                .runtime
                .storage()
                .completed_attempt_for_turn(&entry.turn.id)
                .await?
                .map(|a| a.into_parts().id);
            attempts.push(attempt);
        }
        Ok(Event::History { entries, attempts })
    }

    async fn attempts(
        &self,
        all: bool,
        limit: Option<usize>,
        kind: Option<String>,
        status: Option<String>,
    ) -> Result<Event> {
        const VALID_STATUSES: &[&str] =
            &["running", "completed", "duplicate", "cancelled", "failed"];
        let kind_filter = parse_attempt_kind(kind.as_deref())?;
        if let Some(s) = &status
            && !VALID_STATUSES.contains(&s.as_str())
        {
            anyhow::bail!(
                "无效的状态过滤参数: {s}（有效取值: {}）",
                VALID_STATUSES.join(", ")
            );
        }
        let session_id = self.session_id()?;
        let limit_val = if all { None } else { Some(limit.unwrap_or(10)) };
        let attempts = self
            .runtime
            .storage()
            .attempts_filtered(session_id, kind_filter, status.as_deref(), limit_val)
            .await?;
        let total = self
            .runtime
            .storage()
            .attempts_filtered(session_id, kind_filter, status.as_deref(), None)
            .await?
            .len();
        let mut rows = Vec::with_capacity(attempts.len());
        for attempt in attempts {
            let stages = self.runtime.storage().stages(&attempt.id).await?;
            rows.push((attempt, stages));
        }
        rows.reverse();
        Ok(Event::Attempts { total, rows })
    }

    async fn attempt(
        &self,
        selector_str: Option<String>,
        turn: Option<String>,
        kind: Option<String>,
        stage_filter: Option<String>,
        input: bool,
    ) -> Result<Event> {
        let kind_filter = parse_attempt_kind(kind.as_deref())?;
        let session_id = self.session_id()?;
        let attempt = if let Some(turn_sel) = turn {
            if let Some(kind) = kind_filter
                && kind != AttemptKind::Turn
            {
                anyhow::bail!("--turn 与 --kind {kind} 不能同时使用");
            }
            let transcript = &self.context().await?.transcript;
            let target = match selector::resolve_turn(transcript, &turn_sel, |t| &t.turn.id)? {
                selector::TurnSelection::Empty => anyhow::bail!("第 0 轮没有关联的生成尝试"),
                selector::TurnSelection::Turn(t) => t,
            };
            self.runtime
                .storage()
                .completed_attempt_for_turn(&target.turn.id)
                .await?
                .ok_or_else(|| {
                    anyhow::anyhow!("未找到生成回合 #{} 的已完成尝试", target.turn.turn_sequence)
                })?
        } else if let Some(sel) = selector_str {
            let attempts = self
                .runtime
                .storage()
                .attempts_filtered(session_id, kind_filter, None, None)
                .await?;
            selector::resolve_identifier(&attempts, &sel, |a| &a.id)?.clone()
        } else {
            let target_kind = kind_filter.unwrap_or(AttemptKind::Turn);
            let attempts = self
                .runtime
                .storage()
                .attempts_filtered(session_id, Some(target_kind), None, Some(1))
                .await?;
            attempts
                .into_iter()
                .next()
                .ok_or_else(|| match target_kind {
                    AttemptKind::Turn => {
                        anyhow::anyhow!(
                            "当前会话暂无正文生成尝试（可使用 --kind options 查看选项尝试）"
                        )
                    }
                    AttemptKind::Prewarm => anyhow::anyhow!("当前会话暂无预热尝试"),
                    AttemptKind::Options => anyhow::anyhow!("当前会话暂无建议选项生成尝试"),
                })?
        };
        let mut stages = self.runtime.storage().stages(&attempt.id).await?;
        if let Some(filter) = stage_filter {
            stages.retain(|s| s.stage.contains(&filter));
        }
        Ok(Event::Attempt {
            attempt,
            stages,
            show_input: input,
        })
    }

    async fn create_session(&mut self, scene: Option<&str>, events: &mut Vec<Event>) -> Result<()> {
        if self.player_character.trim().is_empty() {
            events.push(Event::PlayerRequired);
            return Ok(());
        }
        let (session, owner, time) = if let Some(scene_id) = scene {
            let (session, owner) = match sessions::create_owned_session_from_scene(
                self.runtime.storage(),
                scene_id,
                self.player_character,
            )
            .await
            {
                Ok(session) => session,
                Err(PersistenceError::Storage(StorageError::SceneNotFound(_))) => {
                    let Some((path, scene)) = discover_scenes(&self.scenes_dir, events)
                        .await?
                        .into_iter()
                        .find(|(_, scene)| scene.id() == scene_id)
                    else {
                        events.push(Event::SceneMissing(scene_id.into()));
                        return Ok(());
                    };
                    let imported =
                        scene_storage::import_scene(self.runtime.storage(), scene).await?;
                    events.push(Event::SceneImported {
                        id: imported.id,
                        path,
                    });
                    sessions::create_owned_session_from_scene(
                        self.runtime.storage(),
                        scene_id,
                        self.player_character,
                    )
                    .await?
                }
                Err(error) => return Err(error.into()),
            };
            let time = self
                .runtime
                .storage()
                .session_initial_time(&session.id)
                .await?;
            (session, owner, time)
        } else {
            let time = OffsetDateTime::now_utc()
                .format(&Rfc3339)
                .map_err(|error| {
                    nekos::components::error::Error::InvalidWorldTime(error.to_string())
                })?;
            let (session, owner) = sessions::create_owned_session(
                self.runtime.storage(),
                &time,
                self.player_character,
            )
            .await?;
            (session, owner, time)
        };
        self.select_session(&session, owner).await?;
        let echo = self.session_echo(&session.id).await.ok();
        events.push(Event::SessionCreated {
            session,
            scene: scene.map(str::to_owned),
            time,
            echo,
        });
        Ok(())
    }
}

fn parse_attempt_kind(raw: Option<&str>) -> Result<Option<AttemptKind>> {
    raw.map(|value| {
        value.parse().map_err(|_| {
            anyhow::anyhow!("无效的类型过滤参数: {value}（有效取值: turn, options, prewarm）")
        })
    })
    .transpose()
}

async fn discover_scenes(
    directory: &Path,
    events: &mut Vec<Event>,
) -> Result<Vec<(std::path::PathBuf, SceneFile)>> {
    let scan = files::scan_scenes(directory).await?;
    events.extend(scan.warnings.into_iter().map(Event::SceneWarning));
    Ok(scan.files)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn discovery_preserves_valid_scenes_and_renders_warnings_even_on_later_failure() {
        let directory = tempfile::tempdir().unwrap();
        let bundled = files::scan_scenes(Path::new("scenes")).await.unwrap();
        let (source, expected) = &bundled.files[0];
        std::fs::copy(source, directory.path().join("a-valid.toml")).unwrap();
        let broken = directory.path().join("z-broken.toml");
        std::fs::write(&broken, "invalid = [").unwrap();
        let mut execution = Execution {
            events: vec![],
            quit: false,
            failure: None,
        };
        let scenes = discover_scenes(directory.path(), &mut execution.events)
            .await
            .unwrap();
        assert_eq!(scenes[0].1.id(), expected.id());
        execution.events.push(Event::Scenes {
            imported: vec![],
            files: scenes,
        });
        let (mut out, mut err) = (Vec::new(), Vec::new());
        crate::cli::repl::terminal::render(&execution, &mut out, &mut err).unwrap();
        assert!(String::from_utf8(out).unwrap().contains(expected.id()));
        assert!(
            String::from_utf8(err)
                .unwrap()
                .contains(broken.to_str().unwrap())
        );
        execution.failure = Some(Failure::Command(anyhow::anyhow!("later failure")));
        let (mut out, mut err) = (Vec::new(), Vec::new());
        crate::cli::repl::terminal::render(&execution, &mut out, &mut err).unwrap();
        let errors = String::from_utf8(err).unwrap();
        assert!(errors.contains(broken.to_str().unwrap()));
        assert!(errors.contains("later failure"));
    }
}
