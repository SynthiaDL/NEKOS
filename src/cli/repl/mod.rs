use nekos::domain::Error as DomainError;
use nekos::repository::Error as RepositoryError;
use nekos::repository::Repository;
use nekos::storage::Error as StorageError;
use std::{
    collections::HashSet,
    io::{self, IsTerminal, Write},
    path::{Path, PathBuf},
};

use nekos::{
    Result,
    components::review::{
        client::{CorrectorClient, WriterClient},
        types::{AuditResult, VerificationResult},
    },
    contracts::{Usage, persistence::GenerationStage},
    domain::{narrative::TurnDraft, scene::SceneFile},
    orchestrator::Orchestrator,
};
use rustyline::{DefaultEditor, error::ReadlineError};
use time::{OffsetDateTime, format_description::well_known::Rfc3339};

mod drama_debug;

#[derive(Debug, PartialEq, Eq)]
enum Command {
    Quit,
    New(Option<String>),
    SceneLoad(PathBuf),
    SceneList,
    SessionList,
    SessionLoad(String),
    Export(PathBuf),
    PlayerShow,
    PlayerSet(String),
    Fork(String),
    DebugState,
    DebugWorld,
    DebugDrama(Option<String>),
    DebugContext,
    DebugHistory,
    DebugAttempts,
    DebugAttempt(Option<String>),
    CanonShow,
    CanonLoad(PathBuf),
    CanonSet(String),
    Turn(String),
    Invalid(String),
}

impl Command {
    fn parse(input: &str) -> Self {
        match input {
            ":quit" => Self::Quit,
            ":continue" => Self::Turn(String::new()),
            ":new" => Self::New(None),
            ":scene list" => Self::SceneList,
            ":load" => Self::SessionList,
            ":player" => Self::PlayerShow,
            ":debug state" => Self::DebugState,
            ":debug world" => Self::DebugWorld,
            ":debug drama" => Self::DebugDrama(None),
            ":debug context" => Self::DebugContext,
            ":debug history" => Self::DebugHistory,
            ":debug attempts" => Self::DebugAttempts,
            ":debug attempt" => Self::DebugAttempt(None),
            ":canon" => Self::CanonShow,
            _ => Self::parse_with_argument(input),
        }
    }

    fn parse_with_argument(input: &str) -> Self {
        if let Some(value) = input.strip_prefix(":scene load ") {
            Self::SceneLoad(PathBuf::from(value.trim()))
        } else if let Some(value) = input.strip_prefix(":new ") {
            Self::New(Some(value.trim().to_owned()))
        } else if let Some(value) = input.strip_prefix(":load ") {
            Self::SessionLoad(value.trim().to_owned())
        } else if let Some(value) = input.strip_prefix(":export ") {
            if value.trim().is_empty() {
                Self::Invalid(input.to_owned())
            } else {
                Self::Export(PathBuf::from(value.trim()))
            }
        } else if let Some(value) = input.strip_prefix(":player ") {
            Self::PlayerSet(value.trim().to_owned())
        } else if let Some(value) = input.strip_prefix(":fork ") {
            Self::Fork(value.trim().to_owned())
        } else if let Some(value) = input.strip_prefix(":debug drama ") {
            Self::DebugDrama(Some(value.trim().to_owned()))
        } else if let Some(value) = input.strip_prefix(":debug attempt ") {
            Self::DebugAttempt(Some(value.trim().to_owned()))
        } else if let Some(value) = input.strip_prefix(":canon load ") {
            Self::CanonLoad(PathBuf::from(value.trim()))
        } else if let Some(value) = input.strip_prefix(":canon ") {
            Self::CanonSet(value.trim().to_owned())
        } else if input.starts_with(':') {
            Self::Invalid(input.to_owned())
        } else {
            Self::Turn(input.to_owned())
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ReplAction {
    Continue,
    Quit,
}

struct Repl<'a, W, C> {
    runtime: &'a Orchestrator<W, C>,
    initial_canon: &'a str,
    configured_player_character: &'a str,
    current: Option<String>,
}

pub async fn run<W: WriterClient, C: CorrectorClient>(
    runtime: &Orchestrator<W, C>,
    initial_canon: &str,
    configured_player_character: &str,
) -> Result<()> {
    let mut repl = Repl {
        runtime,
        initial_canon,
        configured_player_character,
        current: runtime
            .storage()
            .list_sessions()
            .await?
            .first()
            .map(|session| session.id.clone()),
    };
    repl.print_banner();
    let mut editor = io::stdin()
        .is_terminal()
        .then(DefaultEditor::new)
        .transpose()?;

    loop {
        let Some(line) = read_line(&mut editor, repl.current.as_deref())? else {
            break;
        };
        let input = line.trim();
        if input.is_empty() {
            continue;
        }
        if let Some(editor) = &mut editor {
            editor.add_history_entry(input)?;
        }
        match repl.execute(Command::parse(input)).await {
            Ok(ReplAction::Continue) => {}
            Ok(ReplAction::Quit) => break,
            Err(error) => {
                eprintln!("command failed: {error:#}");
                eprintln!("Please correct the input and try again.");
            }
        }
    }
    Ok(())
}

/// Decode historical stage logs only; active caches use the inference contract.
#[derive(serde::Deserialize)]
struct HistoricalCacheDiagnostic {
    cache_name: String,
    cached_tokens: u64,
    expires_at: String,
    anchor_turn_id: Option<String>,
}

fn read_line(editor: &mut Option<DefaultEditor>, current: Option<&str>) -> Result<Option<String>> {
    let prompt = format!("{}> ", current.map_or("no-session", short_id));
    if let Some(editor) = editor {
        return match editor.readline(&prompt) {
            Ok(line) => Ok(Some(line)),
            Err(ReadlineError::Interrupted) => Ok(Some(String::new())),
            Err(ReadlineError::Eof) => Ok(None),
            Err(error) => Err(error.into()),
        };
    }
    print!("{prompt}");
    io::stdout().flush()?;
    let mut line = String::new();
    if io::stdin().read_line(&mut line)? == 0 {
        Ok(None)
    } else {
        Ok(Some(line))
    }
}

impl<W: WriterClient, C: CorrectorClient> Repl<'_, W, C> {
    fn print_banner(&self) {
        println!("NEKOS persistent RP runtime");
        match &self.current {
            Some(id) => println!("Loaded latest session {id}"),
            None => println!("No sessions yet. Use :new to create one."),
        }
        println!(
            "Commands: :continue (advance without new player input), :scene load <path>, :scene list, :new [scene], :load <session>, :export <path>, :player [character], :fork <turn>, :debug drama [draw|history|json|<id>], :debug world, :debug state, :debug context, :debug history, :debug attempts, :debug attempt [latest|id], :canon [text], :canon load <path>, :quit"
        );
    }

    async fn execute(&mut self, command: Command) -> Result<ReplAction> {
        match command {
            Command::Quit => return Ok(ReplAction::Quit),
            Command::New(scene) => self.create_session(scene.as_deref()).await?,
            Command::SceneLoad(path) => self.load_scene(&path).await?,
            Command::SceneList => self.list_scenes().await?,
            Command::SessionList => self.list_sessions().await?,
            Command::SessionLoad(id) => self.load_session(&id).await?,
            Command::Export(path) => {
                let count =
                    export_session(self.runtime.storage(), self.current_session_id()?, &path)
                        .await?;
                println!("Exported {count} turns to {}", path.display());
            }
            Command::PlayerShow => self.show_player().await?,
            Command::PlayerSet(player) => self.set_player(&player).await?,
            Command::Fork(turn) => self.fork(&turn).await?,
            Command::DebugState => self.debug_state().await?,
            Command::DebugWorld => {
                let session = self
                    .runtime
                    .storage()
                    .get_session(self.current_session_id()?)
                    .await?;
                let state = self.runtime.repository().world_state(&session).await?;
                println!("World state:\n{}", serde_json::to_string_pretty(&state)?);
            }
            Command::DebugDrama(view) => {
                let session = self
                    .runtime
                    .storage()
                    .get_session(self.current_session_id()?)
                    .await?;
                let state = self.runtime.repository().world_state(&session).await?;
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
                println!(
                    "{}",
                    drama_debug::format(state.drama.as_ref(), turn, view.as_deref())?
                );
            }
            Command::DebugContext => self.debug_context().await?,
            Command::DebugHistory => self.debug_history().await?,
            Command::DebugAttempts => self.debug_attempts().await?,
            Command::DebugAttempt(selector) => self.debug_attempt(selector.as_deref()).await?,
            Command::CanonShow => self.show_canon().await?,
            Command::CanonLoad(path) => self.load_canon(&path).await?,
            Command::CanonSet(canon) => self.set_canon(&canon).await?,
            Command::Turn(input) => self.run_turn(&input).await?,
            Command::Invalid(input) => {
                return Err(crate::cli::error::Error::InvalidCommand(input).into());
            }
        }
        Ok(ReplAction::Continue)
    }

    fn current_session_id(&self) -> Result<&str> {
        self.current
            .as_deref()
            .ok_or(crate::cli::error::Error::NoCurrentSession.into())
    }

    async fn create_session(&mut self, scene_id: Option<&str>) -> Result<()> {
        if self.configured_player_character.trim().is_empty() {
            eprintln!("cannot create session: set player_character in the runtime configuration");
            return Ok(());
        }
        let session = if let Some(scene_id) = scene_id {
            let Some(session) = self.create_session_from_scene(scene_id).await? else {
                return Ok(());
            };
            session
        } else {
            let initial_time = now_world_time()?;
            let session = self
                .runtime
                .repository()
                .create_session(
                    &initial_time,
                    self.initial_canon,
                    self.configured_player_character,
                )
                .await?;
            println!(
                "Created session {} (in-world time {})",
                session.id, initial_time
            );
            session
        };
        self.current = Some(session.id);
        Ok(())
    }

    async fn create_session_from_scene(
        &self,
        scene_id: &str,
    ) -> Result<Option<nekos::contracts::persistence::Session>> {
        let session = match self
            .runtime
            .repository()
            .create_session_from_scene(scene_id, self.configured_player_character)
            .await
        {
            Ok(session) => session,
            Err(RepositoryError::Storage(StorageError::SceneNotFound(_))) => {
                let Some((path, scene)) = find_scene_file(Path::new("scenes"), scene_id)? else {
                    eprintln!("command failed: scene not found: {scene_id}");
                    eprintln!("Use :scene list to inspect available files, or :scene load <path>.");
                    return Ok(None);
                };
                let imported = self.runtime.repository().import_scene(scene).await?;
                println!("Imported scene {} from {}", imported.id, path.display());
                self.runtime
                    .repository()
                    .create_session_from_scene(scene_id, self.configured_player_character)
                    .await?
            }
            Err(error) => return Err(error.into()),
        };
        let current_time = self
            .runtime
            .repository()
            .load_context(&session.id)
            .await?
            .current_time;
        println!(
            "Created session {} from scene {} (in-world time {})",
            session.id, scene_id, current_time
        );
        Ok(Some(session))
    }

    async fn load_scene(&self, path: &Path) -> Result<()> {
        let scene = self
            .runtime
            .repository()
            .import_scene(SceneFile::load(path)?)
            .await?;
        println!("Loaded scene {} ({})", scene.id, scene.title);
        Ok(())
    }

    async fn list_scenes(&self) -> Result<()> {
        let imported = self.runtime.storage().list_scenes().await?;
        let imported_ids: HashSet<_> = imported.iter().map(|scene| scene.id.as_str()).collect();
        println!("Imported scenes:");
        if imported.is_empty() {
            println!("  (none)");
        }
        for scene in &imported {
            println!("  {}  {}", scene.id, scene.title);
        }
        println!("Scene files:");
        let paths = scene_files(Path::new("scenes"))?;
        if paths.is_empty() {
            println!("  (none found under scenes/)");
        }
        for path in paths {
            match SceneFile::load(&path) {
                Ok(scene) => println!(
                    "  {}  {}  [{}]  {}",
                    scene.id,
                    scene.title,
                    if imported_ids.contains(scene.id.as_str()) {
                        "imported"
                    } else {
                        "available"
                    },
                    path.display()
                ),
                Err(error) => println!("  [invalid] {}  {error}", path.display()),
            }
        }
        Ok(())
    }

    async fn list_sessions(&self) -> Result<()> {
        for session in self.runtime.storage().list_sessions().await? {
            let current_time = self
                .runtime
                .repository()
                .load_context(&session.id)
                .await?
                .current_time;
            println!(
                "{}  player={}  time={}  last={}",
                session.id,
                if session.player_character.is_empty() {
                    "-"
                } else {
                    &session.player_character
                },
                current_time,
                session.last_turn_id.as_deref().map_or("-", short_id)
            );
        }
        Ok(())
    }

    async fn load_session(&mut self, id: &str) -> Result<()> {
        let session = self.runtime.storage().get_session(id).await?;
        if self.runtime.planner_enabled() {
            self.runtime.repository().world_state(&session).await?;
        }
        self.current = Some(session.id);
        println!("Loaded session {id}");
        Ok(())
    }

    async fn show_player(&self) -> Result<()> {
        let session = self
            .runtime
            .storage()
            .get_session(self.current_session_id()?)
            .await?;
        println!(
            "{}",
            if session.player_character.is_empty() {
                "(not set)"
            } else {
                &session.player_character
            }
        );
        Ok(())
    }

    async fn set_player(&self, player: &str) -> Result<()> {
        self.runtime
            .storage()
            .set_player_character(self.current_session_id()?, player)
            .await?;
        println!("Player-controlled character set to {player}.");
        Ok(())
    }

    async fn fork(&mut self, turn: &str) -> Result<()> {
        let session = if self.runtime.planner_enabled() {
            self.runtime
                .repository()
                .fork_before_with_world(self.current_session_id()?, turn)
                .await?
        } else {
            self.runtime
                .storage()
                .fork_before(self.current_session_id()?, turn)
                .await?
        };
        println!("Forked session {} before turn {turn}", session.id);
        self.current = Some(session.id);
        Ok(())
    }

    async fn debug_state(&self) -> Result<()> {
        let context = self.context().await?;
        println!(
            "session={} player={} scene={} time={} turns={} last={}",
            context.session.id,
            context.session.player_character,
            context.session.scene_id.as_deref().unwrap_or("-"),
            context.current_time,
            context.transcript.len(),
            context
                .session
                .last_turn_id
                .as_deref()
                .map_or("-", short_id)
        );
        println!(
            "context: canon={} chars, scene={} chars, transcript={} chars",
            context.character_canon.chars().count(),
            context.scene_context.chars().count(),
            context
                .transcript
                .iter()
                .map(|entry| entry.turn.user_input.chars().count() + entry.narrative.chars().count())
                .sum::<usize>()
        );
        Ok(())
    }

    async fn debug_context(&self) -> Result<()> {
        let context = self.context().await?;
        println!(
            "[character canon]\n{}",
            empty_label(&context.character_canon)
        );
        println!("\n[scene context]\n{}", empty_label(&context.scene_context));
        Ok(())
    }

    async fn debug_history(&self) -> Result<()> {
        for entry in self
            .runtime
            .repository()
            .transcript(self.current_session_id()?)
            .await?
        {
            println!(
                "\n[turn {} seq={} time={}]\nuser: {}\n{}",
                entry.turn.id,
                entry.turn.turn_sequence,
                entry.turn.end_time,
                entry.turn.user_input,
                entry.narrative
            );
        }
        Ok(())
    }

    async fn debug_attempts(&self) -> Result<()> {
        let attempts = self
            .runtime
            .storage()
            .attempts(self.current_session_id()?)
            .await?;
        let skipped = attempts.len().saturating_sub(10);
        if skipped > 0 {
            println!(
                "(showing latest 10 of {}; use :debug attempt <id> for details)",
                attempts.len()
            );
        }
        for attempt in attempts.into_iter().skip(skipped) {
            let stages = self.runtime.storage().stages(&attempt.id).await?;
            let usage = stages.iter().map(|stage| &stage.usage).sum::<Usage>();
            println!(
                "attempt={} status={} request={} parent={} stages={} tokens=in:{} cached:{} out:{} visible:{} reasoning:{} total:{}{}",
                short_id(&attempt.id),
                attempt.status,
                short_id(&attempt.request_id),
                attempt.parent_turn_id.as_deref().map_or("-", short_id),
                stages.len(),
                usage.input_tokens,
                usage.cached_input_tokens,
                usage.output_tokens,
                usage.visible_output_tokens,
                usage.reasoning_tokens,
                usage.total_tokens,
                attempt
                    .error
                    .as_deref()
                    .map_or(String::new(), |error| format!(" error={error}"))
            );
        }
        Ok(())
    }

    async fn debug_attempt(&self, selector: Option<&str>) -> Result<()> {
        let attempts = self
            .runtime
            .storage()
            .attempts(self.current_session_id()?)
            .await?;
        let selector = selector.unwrap_or("");
        let matches = if selector.is_empty() || selector == "latest" {
            attempts.last().into_iter().collect::<Vec<_>>()
        } else {
            attempts
                .iter()
                .filter(|attempt| attempt.id.starts_with(selector))
                .collect::<Vec<_>>()
        };
        if matches.is_empty() {
            eprintln!("command failed: no generation attempt matches {selector:?}");
            return Ok(());
        }
        if matches.len() > 1 {
            eprintln!("command failed: attempt prefix {selector:?} is ambiguous");
            return Ok(());
        }
        let attempt = matches[0];
        println!(
            "attempt={} status={} request={} parent={}",
            attempt.id,
            attempt.status,
            attempt.request_id,
            attempt.parent_turn_id.as_deref().unwrap_or("-")
        );
        if let Some(error) = &attempt.error {
            println!("error: {error}");
        }
        let stages = self.runtime.storage().stages(&attempt.id).await?;
        let usage = stages.iter().map(|stage| &stage.usage).sum::<Usage>();
        println!(
            "usage: input={} cached={} output={} visible={} reasoning={} total={}",
            usage.input_tokens,
            usage.cached_input_tokens,
            usage.output_tokens,
            usage.visible_output_tokens,
            usage.reasoning_tokens,
            usage.total_tokens
        );
        for stage in &stages {
            print_stage_detail(stage);
        }
        Ok(())
    }

    async fn show_canon(&self) -> Result<()> {
        let context = self.context().await?;
        println!("{}", empty_label(&context.character_canon));
        Ok(())
    }

    async fn load_canon(&self, path: &Path) -> Result<()> {
        let canon = std::fs::read_to_string(path)?;
        self.runtime
            .storage()
            .set_character_canon(self.current_session_id()?, &canon)
            .await?;
        println!("Character canon loaded from {}.", path.display());
        Ok(())
    }

    async fn set_canon(&self, canon: &str) -> Result<()> {
        self.runtime
            .storage()
            .set_character_canon(self.current_session_id()?, canon)
            .await?;
        println!("Character canon updated.");
        Ok(())
    }

    async fn run_turn(&self, input: &str) -> Result<()> {
        match self
            .runtime
            .run_turn(self.current_session_id()?, input, None)
            .await
        {
            Ok(turn) => {
                println!("\n{}", turn.narrative);
                for (index, option) in turn.options.iter().enumerate() {
                    println!("{}. {}", index + 1, option.label);
                }
                println!("\n[turn {} · {}]", turn.turn_id, turn.end_time);
            }
            Err(error) => eprintln!("turn failed (nothing committed): {error:#}"),
        }
        Ok(())
    }

    async fn context(&self) -> Result<nekos::domain::turns::ContextDraft> {
        self.runtime
            .repository()
            .load_context(self.current_session_id()?)
            .await
            .map_err(Into::into)
    }
}

async fn export_session(
    storage: &nekos::storage::Storage,
    session_id: &str,
    path: &Path,
) -> Result<usize> {
    let transcript = Repository::new(storage).transcript(session_id).await?;
    let mut markdown = Vec::new();
    writeln!(markdown, "# NEKOS session {session_id}\n")?;
    writeln!(markdown, "Turns: {}\n", transcript.len())?;
    for entry in &transcript {
        writeln!(markdown, "## Turn {}\n", entry.turn.turn_sequence)?;
        writeln!(markdown, "Time: {}\n", entry.turn.end_time)?;
        writeln!(markdown, "### Player input\n")?;
        if entry.turn.user_input.is_empty() {
            writeln!(markdown, "(continue)\n")?;
        } else {
            writeln!(markdown, "{}\n", entry.turn.user_input)?;
        }
        writeln!(markdown, "### Narrative\n\n{}\n", entry.narrative)?;
    }
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)?;
    file.write_all(&markdown)?;
    Ok(transcript.len())
}

fn scene_files(directory: &Path) -> Result<Vec<PathBuf>> {
    if !directory.exists() {
        return Ok(Vec::new());
    }
    let mut paths = std::fs::read_dir(directory)?
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .filter(|path| {
            path.extension()
                .is_some_and(|extension| extension == "toml")
        })
        .collect::<Vec<_>>();
    paths.sort();
    Ok(paths)
}

fn find_scene_file(directory: &Path, scene_id: &str) -> Result<Option<(PathBuf, SceneFile)>> {
    for path in scene_files(directory)? {
        if let Ok(scene) = SceneFile::load(&path)
            && scene.id == scene_id
        {
            return Ok(Some((path, scene)));
        }
    }
    Ok(None)
}

fn now_world_time() -> Result<String> {
    Ok(OffsetDateTime::now_utc()
        .format(&Rfc3339)
        .map_err(|error| DomainError::InvalidWorldTime(error.to_string()))?)
}

fn short_id(id: &str) -> &str {
    id.get(..8).unwrap_or(id)
}

fn empty_label(value: &str) -> &str {
    if value.trim().is_empty() {
        "(empty)"
    } else {
        value
    }
}

fn print_stage_detail(stage: &GenerationStage) {
    println!(
        "\n[{} {}:{} model={}]\ntiming: duration_ms={} requests={} retry_wait_ms={}\nusage: input={} cached={} output={} visible={} reasoning={} total={}",
        stage.stage_index,
        stage.provider,
        stage.stage,
        stage.model,
        stage.duration_ms,
        stage.request_attempts,
        stage.retry_wait_ms,
        stage.usage.input_tokens,
        stage.usage.cached_input_tokens,
        stage.usage.output_tokens,
        stage.usage.visible_output_tokens,
        stage.usage.reasoning_tokens,
        stage.usage.total_tokens
    );
    if stage.stage == "writer_draft" || stage.stage.starts_with("writer_revision") {
        if let Ok(draft) = serde_json::from_str::<TurnDraft>(&stage.output) {
            println!(
                "elapsed_minutes: {}\n{}",
                draft.elapsed_minutes, draft.narrative
            );
            if !draft.options.is_empty() {
                println!("options:");
                for option in draft.options {
                    println!("  - {} => {}", option.label, option.input);
                }
            }
            return;
        }
    } else if stage.stage.starts_with("audit_") {
        if let Ok(audit) = serde_json::from_str::<AuditResult>(&stage.output) {
            println!(
                "outcome: {}\nelapsed_minutes: {}\n{}",
                if audit.requires_revision {
                    "revise"
                } else {
                    "pass"
                },
                audit
                    .elapsed_minutes
                    .map_or_else(|| "null".to_owned(), |minutes| minutes.to_string()),
                audit.review
            );
            return;
        }
    } else if stage.stage.starts_with("verification") {
        if let Ok(verification) = serde_json::from_str::<VerificationResult>(&stage.output) {
            println!(
                "outcome: {}\n{}",
                if verification.passed {
                    "pass"
                } else {
                    "revise"
                },
                verification.review
            );
            return;
        }
    } else if (stage.stage == "cache_create" || stage.stage == "cache_renew")
        && let Ok(cache) = serde_json::from_str::<HistoricalCacheDiagnostic>(&stage.output)
    {
        println!(
            "cache: {} tokens={} expires={} anchor={}",
            cache.cache_name,
            cache.cached_tokens,
            cache.expires_at,
            cache.anchor_turn_id.as_deref().map_or("-", short_id)
        );
        return;
    }
    println!("{}", stage.output);
}

#[cfg(test)]
mod tests {
    use super::{Command, export_session, find_scene_file, scene_files};
    use nekos::{contracts::Usage, domain::scene::SceneFile, repository::Repository};
    use std::{collections::HashSet, path::Path};

    #[test]
    fn command_parser_distinguishes_commands_and_turns() {
        assert_eq!(Command::parse(":quit"), Command::Quit);
        assert_eq!(Command::parse(":continue"), Command::Turn(String::new()));
        assert_eq!(
            Command::parse(":continue extra"),
            Command::Invalid(":continue extra".into())
        );
        assert_eq!(
            Command::parse("嘉祥：*沉默*"),
            Command::Turn("嘉祥：*沉默*".into())
        );
        assert_eq!(Command::parse(":new"), Command::New(None));
        assert_eq!(
            Command::parse(":new bakery"),
            Command::New(Some("bakery".into()))
        );
        assert_eq!(
            Command::parse(":debug attempt latest"),
            Command::DebugAttempt(Some("latest".into()))
        );
        assert_eq!(
            Command::parse("嘉祥：你好。"),
            Command::Turn("嘉祥：你好。".into())
        );
        assert_eq!(
            Command::parse(":unknown"),
            Command::Invalid(":unknown".into())
        );
    }

    #[test]
    fn drama_commands_parse_views_and_leave_invalid_arguments_for_usage_feedback() {
        assert_eq!(Command::parse(":debug drama"), Command::DebugDrama(None));
        for value in ["draw", "history", "json", "d23", "draw extra", ""] {
            assert_eq!(
                Command::parse(&format!(":debug drama {value}")),
                Command::DebugDrama(Some(value.into()))
            );
        }
        assert_eq!(
            Command::parse(":debug dramas"),
            Command::Invalid(":debug dramas".into())
        );
    }

    #[test]
    fn export_command_accepts_spaces_and_requires_a_path() {
        assert_eq!(
            Command::parse(":export exports/my session.md"),
            Command::Export("exports/my session.md".into())
        );
        for input in [":export", ":export   "] {
            assert_eq!(Command::parse(input), Command::Invalid(input.into()));
        }
    }

    #[tokio::test]
    async fn export_includes_branch_ancestors_and_preserves_existing_files() {
        use nekos::storage::Storage;
        use tokio_rusqlite::rusqlite::{Connection, params};

        let directory = tempfile::tempdir().unwrap();
        let database = directory.path().join("game.sqlite3");
        let storage = Storage::open(&database).await.unwrap();
        let parent = Repository::new(&storage)
            .create_session("2026-10-01T09:00:00Z", "canon", "嘉祥")
            .await
            .unwrap();
        let branch = Repository::new(&storage)
            .create_session("2026-10-01T09:00:00Z", "canon", "嘉祥")
            .await
            .unwrap();
        let db = Connection::open(&database).unwrap();
        for (id, session, previous, sequence, input, narrative) in [
            (
                "ancestor",
                &parent.id,
                None,
                1,
                "嘉祥：早安。\n*伸懒腰*",
                "香草：早安。\n\n巧克力：喵！",
            ),
            (
                "sibling",
                &parent.id,
                Some("ancestor"),
                2,
                "unused",
                "SIBLING MUST NOT APPEAR",
            ),
            (
                "child",
                &branch.id,
                Some("ancestor"),
                2,
                "",
                "香草：再睡一下。",
            ),
        ] {
            db.execute(
                "INSERT INTO turns(id, session_id, parent_turn_id, request_id,
                 turn_sequence, user_input, end_time, usage_json)
                 VALUES (?1, ?2, ?3, ?1, ?4, ?5, '2026-10-01T09:01:00Z', '{}')",
                params![id, session, previous, sequence, input],
            )
            .unwrap();
            db.execute(
                "INSERT INTO commit_documents VALUES (?1, 'nekos.narrative', 1, json_object('narrative', ?2, 'options', json('[]')))",
                params![id, narrative],
            )
            .unwrap();
        }
        db.execute(
            "UPDATE session_last_turns SET last_turn_id='child' WHERE session_id=?1",
            [&branch.id],
        )
        .unwrap();
        db.execute(
            "UPDATE session_last_turns SET last_turn_id='sibling' WHERE session_id=?1",
            [&parent.id],
        )
        .unwrap();
        let output = directory.path().join("猫娘 session.md");
        assert_eq!(
            export_session(&storage, &branch.id, &output).await.unwrap(),
            2
        );
        let text = std::fs::read_to_string(&output).unwrap();
        assert!(text.contains(&branch.id));
        assert!(text.contains("嘉祥：早安。\n*伸懒腰*"));
        assert!(text.contains("香草：早安。\n\n巧克力：喵！"));
        assert!(text.contains("### Player input\n\n(continue)"));
        assert!(text.find("## Turn 1").unwrap() < text.find("## Turn 2").unwrap());
        assert!(!text.contains("SIBLING MUST NOT APPEAR"));
        assert!(export_session(&storage, &branch.id, &output).await.is_err());
        assert_eq!(std::fs::read_to_string(&output).unwrap(), text);

        let empty = Repository::new(&storage)
            .create_session("2026-10-01T09:00:00Z", "canon", "嘉祥")
            .await
            .unwrap();
        let empty_output = directory.path().join("empty.md");
        assert_eq!(
            export_session(&storage, &empty.id, &empty_output)
                .await
                .unwrap(),
            0
        );
        assert!(
            std::fs::read_to_string(empty_output)
                .unwrap()
                .contains("Turns: 0")
        );
        let missing_output = directory.path().join("missing.md");
        assert!(
            export_session(&storage, "missing", &missing_output)
                .await
                .is_err()
        );
        assert!(!missing_output.exists());
    }

    #[test]
    fn bundled_scenes_are_valid_unique_and_discoverable() {
        let directory = Path::new("scenes");
        let paths = scene_files(directory).unwrap();
        assert!(!paths.is_empty());

        let mut ids = HashSet::new();
        for path in paths {
            let scene = SceneFile::load(&path).unwrap();
            assert!(
                ids.insert(scene.id.clone()),
                "duplicate scene id {}",
                scene.id
            );
            let (_, discovered) = find_scene_file(directory, &scene.id).unwrap().unwrap();
            assert_eq!(discovered, scene);
        }
    }

    #[test]
    fn usage_summaries_include_cached_tokens() {
        let usages = [
            Usage {
                input_tokens: 10,
                cached_input_tokens: 6,
                cache_write_input_tokens: 0,
                output_tokens: 3,
                visible_output_tokens: 2,
                reasoning_tokens: 1,
                total_tokens: 13,
            },
            Usage {
                input_tokens: 20,
                cached_input_tokens: 15,
                cache_write_input_tokens: 0,
                output_tokens: 4,
                visible_output_tokens: 1,
                reasoning_tokens: 3,
                total_tokens: 24,
            },
        ];
        let total: Usage = usages.iter().sum();
        assert_eq!(total.input_tokens, 30);
        assert_eq!(total.cached_input_tokens, 21);
        assert_eq!(total.output_tokens, 7);
        assert_eq!(total.visible_output_tokens, 3);
        assert_eq!(total.reasoning_tokens, 4);
        assert_eq!(total.total_tokens, 37);
    }
}
