//! Command effects and selected-session state; no terminal formatting or I/O.
use super::{
    command::Command,
    files,
    result::{Event, Execution, Failure},
};
use anyhow::Context as _;
use nekos::Result;
use nekos::components::context::CommittedContext;
use nekos::components::review::client::CorrectorClient;
use nekos::components::scenes::SceneFile;
use nekos::components::writing::client::WriterClient;
use nekos::orchestrator::Orchestrator;
use nekos::repository::Error as RepositoryError;
use nekos::storage::Error as StorageError;
use std::path::Path;
use time::{OffsetDateTime, format_description::well_known::Rfc3339};

enum WorldView {
    World,
    Drama(Option<String>),
}

const RECENT_ATTEMPTS: usize = 10;

pub(super) struct Executor<'a, W, C, P> {
    runtime: &'a Orchestrator<W, C, P>,
    initial_canon: &'a str,
    player_character: &'a str,
    current: Option<String>,
}

impl<'a, W: WriterClient, C: CorrectorClient, P: nekos::inference::types::StructuredClient>
    Executor<'a, W, C, P>
{
    pub async fn new(
        runtime: &'a Orchestrator<W, C, P>,
        initial_canon: &'a str,
        player_character: &'a str,
    ) -> Result<Self> {
        let current = runtime
            .storage()
            .list_sessions()
            .await?
            .into_iter()
            .next()
            .map(|s| s.id);
        Ok(Self {
            runtime,
            initial_canon,
            player_character,
            current,
        })
    }
    pub fn current(&self) -> Option<&str> {
        self.current.as_deref()
    }
    fn session_id(&self) -> Result<&str> {
        self.current()
            .ok_or_else(|| crate::cli::error::Error::NoCurrentSession.into())
    }
    async fn context(&self) -> Result<CommittedContext> {
        Ok(self
            .runtime
            .repository()
            .load_context(self.session_id()?)
            .await?)
    }
    pub async fn execute(&mut self, command: Command) -> Execution {
        let mut execution = Execution {
            events: vec![],
            quit: false,
            failure: None,
        };
        if command == Command::Quit {
            execution.quit = true;
            return execution;
        }
        if let Err(error) = self.apply(command, &mut execution).await {
            execution.failure = Some(Failure::Command(error));
        }
        execution
    }
    async fn apply(&mut self, command: Command, execution: &mut Execution) -> Result<()> {
        let events = &mut execution.events;
        let event = match command {
            Command::Quit => unreachable!("quit is handled before applying commands"),
            Command::Invalid(input) => {
                return Err(crate::cli::error::Error::InvalidCommand(input).into());
            }
            Command::New(scene) => {
                self.create_session(scene.as_deref(), events).await?;
                return Ok(());
            }
            Command::SceneLoad(path) => Event::SceneLoaded(
                self.runtime
                    .repository()
                    .import_scene(files::load_scene(path).await?)
                    .await?,
            ),
            Command::SceneList => self.list_scenes(events).await?,
            Command::SessionList => self.list_sessions().await?,
            Command::SessionLoad(id) => self.load_session(id).await?,
            Command::Export(path) => {
                let turns =
                    files::export_session(self.runtime.storage(), self.session_id()?, &path)
                        .await?;
                Event::Exported { path, turns }
            }
            Command::PlayerShow => Event::Player(
                self.runtime
                    .storage()
                    .get_session(self.session_id()?)
                    .await?
                    .player_character,
            ),
            Command::PlayerSet(player) => {
                self.runtime
                    .storage()
                    .set_player_character(self.session_id()?, &player)
                    .await?;
                Event::PlayerSet(player)
            }
            Command::Fork(turn) => self.fork(turn).await?,
            Command::DebugState => Event::State(Box::new(self.context().await?)),
            Command::DebugContext => {
                let context = self.context().await?;
                Event::Context {
                    canon: context.character_canon,
                    scene: context.scene_context,
                }
            }
            Command::DebugWorld => self.world(WorldView::World).await?,
            Command::DebugDrama(view) => self.world(WorldView::Drama(view)).await?,
            Command::DebugHistory => Event::History(
                self.runtime
                    .repository()
                    .transcript(self.session_id()?)
                    .await?,
            ),
            Command::DebugAttempts => self.attempts().await?,
            Command::DebugAttempt(selector) => self.attempt(selector).await?,
            Command::CanonShow => Event::Canon(self.context().await?.character_canon),
            Command::CanonLoad(path) => {
                let read_path = path.clone();
                let canon = tokio::task::spawn_blocking(move || std::fs::read_to_string(read_path))
                    .await?
                    .with_context(|| format!("loading canon {}", path.display()))?;
                self.runtime
                    .storage()
                    .set_character_canon(self.session_id()?, &canon)
                    .await?;
                Event::CanonLoaded(path)
            }
            Command::CanonSet(canon) => {
                self.runtime
                    .storage()
                    .set_character_canon(self.session_id()?, &canon)
                    .await?;
                Event::CanonSet
            }
            Command::Turn(input) => {
                // Resolve selection first: missing selection is a command error, not a generation failure.
                let id = self.session_id()?;
                match self.runtime.run_turn(id, &input, None).await {
                    Ok(turn) => Event::Turn(turn),
                    Err(error) => {
                        execution.failure = Some(Failure::Turn(error));
                        return Ok(());
                    }
                }
            }
        };
        events.push(event);
        Ok(())
    }
    async fn list_scenes(&self, events: &mut Vec<Event>) -> Result<Event> {
        let imported = self.runtime.storage().list_scenes().await?;
        let files = discover_scenes(Path::new("scenes"), events).await?;
        Ok(Event::Scenes { imported, files })
    }
    async fn list_sessions(&self) -> Result<Event> {
        let mut sessions = Vec::new();
        for session in self.runtime.storage().list_sessions().await? {
            let time = self
                .runtime
                .repository()
                .load_context(&session.id)
                .await?
                .current_time;
            sessions.push((session, time));
        }
        Ok(Event::Sessions(sessions))
    }
    async fn load_session(&mut self, id: String) -> Result<Event> {
        let session = self.runtime.storage().get_session(&id).await?;
        if self.runtime.planner_enabled() {
            self.runtime.repository().world_state(&session).await?;
        }
        self.current = Some(session.id);
        Ok(Event::SessionLoaded(id))
    }
    async fn fork(&mut self, turn: String) -> Result<Event> {
        let session = if self.runtime.planner_enabled() {
            self.runtime
                .repository()
                .fork_before_validating_world(self.session_id()?, &turn)
                .await?
        } else {
            self.runtime
                .storage()
                .fork_before(self.session_id()?, &turn)
                .await?
        };
        self.current = Some(session.id.clone());
        Ok(Event::Forked { session, turn })
    }
    async fn attempts(&self) -> Result<Event> {
        let attempts = self.runtime.storage().attempts(self.session_id()?).await?;
        // The command lists recent attempts; load stage payloads only for those rows.
        let total = attempts.len();
        let mut rows = Vec::new();
        for attempt in attempts
            .into_iter()
            .skip(total.saturating_sub(RECENT_ATTEMPTS))
        {
            let stages = self.runtime.storage().stages(&attempt.id).await?;
            rows.push((attempt, stages));
        }
        Ok(Event::Attempts { total, rows })
    }
    async fn attempt(&self, selector: Option<String>) -> Result<Event> {
        let attempts = self.runtime.storage().attempts(self.session_id()?).await?;
        let selector = selector.unwrap_or_default();
        let matches = if selector.is_empty() || selector == "latest" {
            attempts.into_iter().last().into_iter().collect::<Vec<_>>()
        } else {
            attempts
                .into_iter()
                .filter(|a| a.id.starts_with(&selector))
                .collect::<Vec<_>>()
        };
        let mut matches = matches.into_iter();
        Ok(match (matches.next(), matches.next()) {
            (None, _) => Event::AttemptMissing(selector),
            (Some(attempt), None) => {
                let stages = self.runtime.storage().stages(&attempt.id).await?;
                Event::Attempt { attempt, stages }
            }
            _ => Event::AttemptAmbiguous(selector),
        })
    }

    async fn world(&self, view: WorldView) -> Result<Event> {
        let session = self
            .runtime
            .storage()
            .get_session(self.session_id()?)
            .await?;
        let state = self.runtime.repository().world_state(&session).await?;
        Ok(if let WorldView::Drama(view) = view {
            let context = self.runtime.repository().load_context(&session.id).await?;
            let turn = context
                .transcript
                .last()
                .map(|t| usize::try_from(t.turn.turn_sequence))
                .transpose()
                .map_err(|_| {
                    StorageError::InvalidStoredDocument(
                        "turn sequence exceeds platform index range".into(),
                    )
                })?
                .unwrap_or(0);
            Event::Drama {
                state: state.drama.map(Box::new),
                turn,
                view,
            }
        } else {
            Event::World(Box::new(state))
        })
    }
    async fn create_session(&mut self, scene: Option<&str>, events: &mut Vec<Event>) -> Result<()> {
        if self.player_character.trim().is_empty() {
            events.push(Event::PlayerRequired);
            return Ok(());
        }
        let (session, time) = if let Some(scene_id) = scene {
            let session = match self
                .runtime
                .repository()
                .create_session_from_scene(scene_id, self.player_character)
                .await
            {
                Ok(session) => session,
                Err(RepositoryError::Storage(StorageError::SceneNotFound(_))) => {
                    let Some((path, scene)) = discover_scenes(Path::new("scenes"), events)
                        .await?
                        .into_iter()
                        .find(|(_, scene)| scene.id() == scene_id)
                    else {
                        events.push(Event::SceneMissing(scene_id.into()));
                        return Ok(());
                    };
                    let imported = self.runtime.repository().import_scene(scene).await?;
                    events.push(Event::SceneImported {
                        id: imported.id,
                        path,
                    });
                    self.runtime
                        .repository()
                        .create_session_from_scene(scene_id, self.player_character)
                        .await?
                }
                Err(error) => return Err(error.into()),
            };
            let time = self
                .runtime
                .repository()
                .load_context(&session.id)
                .await?
                .current_time;
            (session, time)
        } else {
            let time = OffsetDateTime::now_utc()
                .format(&Rfc3339)
                .map_err(|error| {
                    nekos::components::error::Error::InvalidWorldTime(error.to_string())
                })?;
            let session = self
                .runtime
                .repository()
                .create_session(&time, self.initial_canon, self.player_character)
                .await?;
            (session, time)
        };
        self.current = Some(session.id.clone());
        events.push(Event::SessionCreated {
            session,
            scene: scene.map(str::to_owned),
            time,
        });
        Ok(())
    }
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
        crate::cli::repl::output::render(&execution, &mut out, &mut err).unwrap();
        assert!(String::from_utf8(out).unwrap().contains(expected.id()));
        assert!(
            String::from_utf8(err)
                .unwrap()
                .contains(broken.to_str().unwrap())
        );
        execution.failure = Some(Failure::Command(anyhow::anyhow!("later failure")));
        let (mut out, mut err) = (Vec::new(), Vec::new());
        crate::cli::repl::output::render(&execution, &mut out, &mut err).unwrap();
        let errors = String::from_utf8(err).unwrap();
        assert!(errors.contains(broken.to_str().unwrap()));
        assert!(errors.contains("later failure"));
    }
}
