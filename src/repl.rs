use std::{
    collections::HashSet,
    io::{self, IsTerminal, Write},
    path::{Path, PathBuf},
};

use nekos::{
    Error, Result,
    model_client::{CorrectorClient, GeminiWriterClient},
    orchestrator::Orchestrator,
    runtime_types::{
        AuditResult, GenerationStage, TurnDraft, Usage, VerificationResult, WriterCache,
    },
    scene_file::SceneFile,
};
use rustyline::{DefaultEditor, error::ReadlineError};
use time::{OffsetDateTime, format_description::well_known::Rfc3339};

#[derive(Debug, PartialEq, Eq)]
enum Command {
    Quit,
    New(Option<String>),
    SceneLoad(PathBuf),
    SceneList,
    SessionList,
    SessionLoad(String),
    PlayerShow,
    PlayerSet(String),
    Fork(String),
    DebugState,
    DebugContext,
    DebugHistory,
    DebugAttempts,
    DebugAttempt(Option<String>),
    DebugDirector,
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
            ":debug context" => Self::DebugContext,
            ":debug history" => Self::DebugHistory,
            ":debug attempts" => Self::DebugAttempts,
            ":debug attempt" => Self::DebugAttempt(None),
            ":debug director" => Self::DebugDirector,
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
        } else if let Some(value) = input.strip_prefix(":player ") {
            Self::PlayerSet(value.trim().to_owned())
        } else if let Some(value) = input.strip_prefix(":fork ") {
            Self::Fork(value.trim().to_owned())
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

struct Repl<'a, C> {
    runtime: &'a Orchestrator<GeminiWriterClient, C>,
    initial_canon: &'a str,
    configured_player_character: &'a str,
    current: Option<String>,
}

pub async fn run<C: CorrectorClient>(
    runtime: &Orchestrator<GeminiWriterClient, C>,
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
                eprintln!("command failed: {error}");
                eprintln!("Please correct the input and try again.");
            }
        }
    }
    Ok(())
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

impl<C: CorrectorClient> Repl<'_, C> {
    fn print_banner(&self) {
        println!("NEKOS persistent RP runtime");
        match &self.current {
            Some(id) => println!("Loaded latest session {id}"),
            None => println!("No sessions yet. Use :new to create one."),
        }
        println!(
            "Commands: :continue (advance without new player input), :scene load <path>, :scene list, :new [scene], :load <session>, :player [character], :fork <turn>, :debug state, :debug context, :debug history, :debug attempts, :debug attempt [latest|id], :debug director, :canon [text], :canon load <path>, :quit"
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
            Command::PlayerShow => self.show_player().await?,
            Command::PlayerSet(player) => self.set_player(&player).await?,
            Command::Fork(turn) => self.fork(&turn).await?,
            Command::DebugState => self.debug_state().await?,
            Command::DebugContext => self.debug_context().await?,
            Command::DebugHistory => self.debug_history().await?,
            Command::DebugAttempts => self.debug_attempts().await?,
            Command::DebugAttempt(selector) => self.debug_attempt(selector.as_deref()).await?,
            Command::DebugDirector => self.debug_director().await?,
            Command::CanonShow => self.show_canon().await?,
            Command::CanonLoad(path) => self.load_canon(&path).await?,
            Command::CanonSet(canon) => self.set_canon(&canon).await?,
            Command::Turn(input) => self.run_turn(&input).await?,
            Command::Invalid(input) => return Err(Error::InvalidCommand(input)),
        }
        Ok(ReplAction::Continue)
    }

    fn current_session_id(&self) -> Result<&str> {
        self.current.as_deref().ok_or(Error::NoCurrentSession)
    }

    async fn create_session(&mut self, scene_id: Option<&str>) -> Result<()> {
        if self.configured_player_character.trim().is_empty() {
            eprintln!(
                "cannot create session: start NEKOS with --player-character <character> or set NEKOS_PLAYER_CHARACTER"
            );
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
                .storage()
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
    ) -> Result<Option<nekos::runtime_types::Session>> {
        let session = match self
            .runtime
            .storage()
            .create_session_from_scene(scene_id, self.configured_player_character)
            .await
        {
            Ok(session) => session,
            Err(Error::SceneNotFound(_)) => {
                let Some((path, scene)) = find_scene_file(Path::new("scenes"), scene_id)? else {
                    eprintln!("command failed: scene not found: {scene_id}");
                    eprintln!("Use :scene list to inspect available files, or :scene load <path>.");
                    return Ok(None);
                };
                let imported = self.runtime.storage().import_scene(scene).await?;
                println!("Imported scene {} from {}", imported.id, path.display());
                self.runtime
                    .storage()
                    .create_session_from_scene(scene_id, self.configured_player_character)
                    .await?
            }
            Err(error) => return Err(error),
        };
        let current_time = self
            .runtime
            .storage()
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
            .storage()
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
                .storage()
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
        self.current = Some(self.runtime.storage().get_session(id).await?.id);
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
        let session = self
            .runtime
            .storage()
            .fork_before(self.current_session_id()?, turn)
            .await?;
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
            "context: canon={} chars, scene={} chars, transcript={} chars, director_facts={}",
            context.character_canon.chars().count(),
            context.scene_context.chars().count(),
            context
                .transcript
                .iter()
                .map(|entry| entry.turn.user_input.chars().count() + entry.narrative.chars().count())
                .sum::<usize>(),
            context.director_facts.len()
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
        println!("\n[director facts]");
        if context.director_facts.is_empty() {
            println!("(none)");
        }
        for fact in &context.director_facts {
            println!(
                "{} kind={:?} visibility={:?} question={} fact={} reveal={}",
                fact.decision_id,
                fact.kind,
                fact.visibility,
                fact.question,
                fact.fact,
                empty_label(&fact.reveal_condition)
            );
        }
        println!("\n[transcript]");
        for entry in context.transcript {
            println!(
                "\n[{} · {}]\nuser: {}\nscene: {}",
                short_id(&entry.turn.id),
                entry.turn.end_time,
                entry.turn.user_input,
                entry.narrative
            );
        }
        Ok(())
    }

    async fn debug_history(&self) -> Result<()> {
        for entry in self
            .runtime
            .storage()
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
            let usage = sum_usage(stages.iter().map(|stage| &stage.usage));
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
        let usage = sum_usage(stages.iter().map(|stage| &stage.usage));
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

    #[allow(clippy::too_many_lines)]
    async fn debug_director(&self) -> Result<()> {
        let session_id = self.current_session_id()?;
        let observed = self
            .runtime
            .storage()
            .latest_facet_observations(session_id)
            .await?;
        println!("observed_directions={observed:?}");
        let decisions = self
            .runtime
            .storage()
            .latest_director_decisions(session_id)
            .await?;
        if decisions.is_empty() {
            println!("(no director decisions)");
            return Ok(());
        }
        println!(
            "linked_turn={} decisions={}",
            decisions[0].linked_turn_id.as_deref().unwrap_or("-"),
            decisions.len()
        );
        for (index, decision) in decisions.iter().enumerate() {
            println!(
                "\n[{}] decision={} lane={} outcome={:?} resolution={:?}",
                index + 1,
                decision.id,
                if decision.result.social_metadata.is_some() {
                    "social"
                } else {
                    "contingency"
                },
                decision.result.outcome,
                decision.result.resolution
            );
            println!(
                "kind={:?}\nquestion={}\nreason={}\nvisibility={:?}\nknown_by={}\nreveal_condition={}",
                decision.result.kind,
                empty_label(&decision.result.question),
                empty_label(&decision.result.reason),
                decision.result.visibility,
                if decision.result.known_by.is_empty() {
                    "-".to_owned()
                } else {
                    decision.result.known_by.join(",")
                },
                empty_label(&decision.result.reveal_condition)
            );
            for option in &decision.result.options {
                let selected = decision.selected_option_id.as_deref() == Some(option.id.as_str());
                println!(
                    "{}option={} weight={} family={:?} fact={}",
                    if selected { "* " } else { "  " },
                    option.id,
                    option.weight,
                    option.family,
                    option.fact
                );
            }
            for item in &decision.result.permutation_items {
                let selected = decision
                    .selected_option_id
                    .as_deref()
                    .is_some_and(|ids| ids.split(',').any(|id| id == item.id));
                println!(
                    "{}item={} fact={}",
                    if selected { "* " } else { "  " },
                    item.id,
                    item.fact
                );
            }
            println!(
                "selection raw_roll={} selected={} fact={}",
                decision
                    .raw_roll
                    .map_or_else(|| "-".to_owned(), |roll| roll.to_string()),
                decision.selected_option_id.as_deref().unwrap_or("-"),
                decision.selected_fact.as_deref().unwrap_or("-")
            );
            if let Some(metadata) = &decision.result.social_metadata {
                if let Some(facet) = &metadata.facet {
                    if let Some(route) = &facet.interaction {
                        println!(
                            "interaction mode={:?} focus={} kind={:?} targets={:?}\nresponse_anchor={}\nbasis={}\nkind_roll={:?} available_kinds={:?} target_roll={:?} available_options={:?}",
                            route.plan.mode,
                            route.plan.focus_character,
                            route.selected.kind,
                            route.selected.targets,
                            route.plan.response_anchor,
                            route.selected.basis,
                            route.kind_roll,
                            route.available_kinds,
                            route.target_roll,
                            route.available_option_indices
                        );
                    }
                    println!(
                        "facet_adoption={}",
                        if facet.performed_directions.contains(&facet.selected.id) {
                            "performed"
                        } else {
                            "not_observed"
                        }
                    );
                    println!(
                        "facet focus={} selected={} goal={} action={} raw={}/{} performed={:?}",
                        facet.plan.focus_character,
                        facet.selected.id,
                        facet.selected.goal,
                        facet.selected.action,
                        facet.raw_roll,
                        facet.total_weight,
                        facet.performed_directions
                    );
                    for weight in &facet.weights {
                        println!(
                            "  {} rating={} base={} misses={}→{} weight={}",
                            weight.id,
                            weight.rating,
                            weight.base_weight,
                            weight.misses_before,
                            facet
                                .misses_after
                                .get(&weight.id)
                                .copied()
                                .unwrap_or(weight.misses_before),
                            weight.effective_weight
                        );
                    }
                    continue;
                }
                println!(
                    "social_status={:?} hazard={}→{} selected_beat={}",
                    metadata.proposal_status,
                    metadata.hazard_before,
                    metadata.hazard_after,
                    metadata
                        .selected_beat
                        .as_ref()
                        .map_or("-", |beat| beat.id.as_str())
                );
                for step in &metadata.roll_trace {
                    println!(
                        "  roll stage={} available={:?} weights={:?} raw={} selected={}",
                        step.stage, step.available, step.weights, step.raw_roll, step.selected
                    );
                }
            }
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
            Err(error) => eprintln!("turn failed (nothing committed): {error}"),
        }
        Ok(())
    }

    async fn context(&self) -> Result<nekos::runtime_types::ContextDraft> {
        self.runtime
            .storage()
            .load_context(self.current_session_id()?)
            .await
    }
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
    OffsetDateTime::now_utc()
        .format(&Rfc3339)
        .map_err(|error| Error::InvalidWorldTime(error.to_string()))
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

fn sum_usage<'a>(usages: impl Iterator<Item = &'a Usage>) -> Usage {
    usages.fold(Usage::ZERO, |mut total, usage| {
        total.input_tokens += usage.input_tokens;
        total.cached_input_tokens += usage.cached_input_tokens;
        total.cache_write_input_tokens += usage.cache_write_input_tokens;
        total.output_tokens += usage.output_tokens;
        total.visible_output_tokens += usage.visible_output_tokens;
        total.reasoning_tokens += usage.reasoning_tokens;
        total.total_tokens += usage.total_tokens;
        total
    })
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
                "outcome: {}\nelapsed_minutes: {}\n{}",
                if verification.passed {
                    "pass"
                } else {
                    "revise"
                },
                verification.elapsed_minutes,
                verification.review
            );
            return;
        }
    } else if (stage.stage == "cache_create" || stage.stage == "cache_renew")
        && let Ok(cache) = serde_json::from_str::<WriterCache>(&stage.output)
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
    use super::{Command, find_scene_file, scene_files, sum_usage};
    use nekos::{runtime_types::Usage, scene_file::SceneFile};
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
        let total = sum_usage(usages.iter());
        assert_eq!(total.input_tokens, 30);
        assert_eq!(total.cached_input_tokens, 21);
        assert_eq!(total.output_tokens, 7);
        assert_eq!(total.visible_output_tokens, 3);
        assert_eq!(total.reasoning_tokens, 4);
        assert_eq!(total.total_tokens, 37);
    }
}
