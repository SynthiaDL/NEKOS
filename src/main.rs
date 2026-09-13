use std::{
    collections::HashSet,
    io::{self, IsTerminal, Write},
    net::IpAddr,
    path::{Path, PathBuf},
};

use clap::Parser;
use nekos::{
    Error, Result,
    model_client::{GeminiWriterClient, OpenAiCorrectorClient},
    orchestrator::Orchestrator,
    prompt_config::PromptConfig,
    runtime_types::{
        AuditResult, GenerationStage, TurnDraft, Usage, VerificationResult, WriterCache,
    },
    scene_file::SceneFile,
    storage::Storage,
};
use rustyline::{DefaultEditor, error::ReadlineError};
use tracing_subscriber::EnvFilter;

#[derive(Debug, Parser)]
#[command(version, about)]
struct Args {
    #[arg(long, env = "NEKOS_PROMPT_CONFIG", default_value = "prompts.toml")]
    prompt_config: PathBuf,
    #[arg(long, env = "NEKOS_DATABASE", default_value = ".nekos/nekos.sqlite3")]
    database: PathBuf,
    #[arg(
        long,
        env = "GEMINI_API_KEY",
        hide_env_values = true,
        default_value = ""
    )]
    gemini_api_key: String,
    #[arg(
        long,
        env = "OPENAI_API_KEY",
        hide_env_values = true,
        default_value = ""
    )]
    openai_api_key: String,
    #[arg(
        long,
        env = "NEKOS_GEMINI_API_BASE",
        default_value = "https://generativelanguage.googleapis.com/v1beta"
    )]
    gemini_api_base: String,
    #[arg(long, env = "NEKOS_GEMINI_PROXY", hide_env_values = true)]
    gemini_proxy: Option<String>,
    #[arg(long, env = "NEKOS_GEMINI_BIND_ADDRESS")]
    gemini_bind_address: Option<IpAddr>,
    #[arg(
        long,
        env = "NEKOS_OPENAI_API_BASE",
        default_value = "https://api.openai.com/v1"
    )]
    openai_api_base: String,
    #[arg(long, env = "NEKOS_WRITER_MODEL", default_value = "")]
    writer_model: String,
    #[arg(long, env = "NEKOS_CORRECTOR_MODEL", default_value = "")]
    corrector_model: String,
    #[arg(
        long,
        env = "NEKOS_CORRECTOR_REASONING_EFFORT",
        default_value = "medium"
    )]
    corrector_reasoning_effort: String,
    #[arg(long, env = "NEKOS_MAX_ATTEMPTS", default_value_t = 3)]
    max_attempts: u32,
    #[arg(long, env = "NEKOS_CHARACTER_CANON", default_value = "")]
    character_canon: String,
    #[arg(long, env = "NEKOS_PLAYER_CHARACTER", default_value = "")]
    player_character: String,
}

#[tokio::main]
async fn main() -> Result<()> {
    dotenvy::dotenv().ok();
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("nekos=info")),
        )
        .with_target(false)
        .init();
    let args = Args::parse();
    let prompts = PromptConfig::load(&args.prompt_config)?;
    require_runtime_setting("GEMINI_API_KEY", &args.gemini_api_key)?;
    require_runtime_setting("OPENAI_API_KEY", &args.openai_api_key)?;
    require_runtime_setting("NEKOS_WRITER_MODEL", &args.writer_model)?;
    require_runtime_setting("NEKOS_CORRECTOR_MODEL", &args.corrector_model)?;
    if let Some(parent) = args
        .database
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
    {
        std::fs::create_dir_all(parent)?;
    }
    let storage = Storage::open(&args.database).await?;
    let writer = GeminiWriterClient::new_with_network(
        args.gemini_api_key,
        &args.gemini_api_base,
        &args.writer_model,
        args.max_attempts,
        args.gemini_proxy.as_deref(),
        args.gemini_bind_address,
    )?;
    let corrector = OpenAiCorrectorClient::new(
        args.openai_api_key,
        &args.openai_api_base,
        args.corrector_model,
        args.max_attempts,
        prompts.corrector.instructions.clone(),
        args.corrector_reasoning_effort,
    )?;
    let runtime = Orchestrator::new(storage, writer, corrector, prompts);
    repl(&runtime, &args.character_canon, &args.player_character).await
}

#[allow(clippy::too_many_lines)]
async fn repl(
    runtime: &Orchestrator<GeminiWriterClient, OpenAiCorrectorClient>,
    initial_canon: &str,
    configured_player_character: &str,
) -> Result<()> {
    let mut current = runtime
        .storage()
        .list_sessions()
        .await?
        .first()
        .map(|session| session.id.clone());
    println!("NEKOS persistent RP runtime");
    match &current {
        Some(id) => println!("Loaded latest session {id}"),
        None => println!("No sessions yet. Use :new to create one."),
    }
    println!(
        "Commands: :scene load <path>, :scene list, :new [scene], :load <session>, :player [character], :fork <turn>, :debug state, :debug context, :debug history, :debug attempts, :debug attempt [latest|id], :canon [text], :canon load <path>, :quit"
    );
    let mut line_editor = io::stdin()
        .is_terminal()
        .then(DefaultEditor::new)
        .transpose()?;

    loop {
        macro_rules! command_try {
            ($expression:expr) => {
                match $expression {
                    Ok(value) => value,
                    Err(error) => {
                        eprintln!("command failed: {error}");
                        eprintln!("Please correct the input and try again.");
                        continue;
                    }
                }
            };
        }

        let prompt = format!("{}> ", current.as_deref().map_or("no-session", short_id));
        let line = if let Some(editor) = &mut line_editor {
            match editor.readline(&prompt) {
                Ok(line) => line,
                Err(ReadlineError::Interrupted) => continue,
                Err(ReadlineError::Eof) => break,
                Err(error) => return Err(error.into()),
            }
        } else {
            print!("{prompt}");
            io::stdout().flush()?;
            let mut line = String::new();
            if io::stdin().read_line(&mut line)? == 0 {
                break;
            }
            line
        };
        let input = line.trim();
        if input.is_empty() {
            continue;
        }
        if let Some(editor) = &mut line_editor {
            editor.add_history_entry(input)?;
        }
        if input == ":quit" {
            break;
        }
        if input == ":new" {
            if configured_player_character.trim().is_empty() {
                eprintln!(
                    "cannot create session: start NEKOS with --player-character <character> or set NEKOS_PLAYER_CHARACTER"
                );
                continue;
            }
            let initial_time = command_try!(now_world_time());
            let session = command_try!(
                runtime
                    .storage()
                    .create_session(&initial_time, initial_canon, configured_player_character)
                    .await
            );
            println!(
                "Created session {} (in-world time {})",
                session.id, initial_time
            );
            current = Some(session.id);
            continue;
        }
        if let Some(scene_id) = input.strip_prefix(":new ").map(str::trim) {
            if configured_player_character.trim().is_empty() {
                eprintln!(
                    "cannot create session: start NEKOS with --player-character <character> or set NEKOS_PLAYER_CHARACTER"
                );
                continue;
            }
            let session = match runtime
                .storage()
                .create_session_from_scene(scene_id, configured_player_character)
                .await
            {
                Ok(session) => session,
                Err(Error::SceneNotFound(_)) => {
                    let discovered = command_try!(find_scene_file(Path::new("scenes"), scene_id));
                    let Some((path, scene)) = discovered else {
                        eprintln!("command failed: scene not found: {scene_id}");
                        eprintln!(
                            "Use :scene list to inspect available files, or :scene load <path>."
                        );
                        continue;
                    };
                    let imported = command_try!(runtime.storage().import_scene(scene).await);
                    println!("Imported scene {} from {}", imported.id, path.display());
                    command_try!(
                        runtime
                            .storage()
                            .create_session_from_scene(scene_id, configured_player_character)
                            .await
                    )
                }
                Err(error) => {
                    eprintln!("command failed: {error}");
                    eprintln!("Please correct the input and try again.");
                    continue;
                }
            };
            let current_time =
                command_try!(runtime.storage().load_context(&session.id).await).current_time;
            println!(
                "Created session {} from scene {} (in-world time {})",
                session.id, scene_id, current_time
            );
            current = Some(session.id);
            continue;
        }
        if let Some(path) = input.strip_prefix(":scene load ").map(str::trim) {
            let scene_file = command_try!(SceneFile::load(Path::new(path)));
            let scene = command_try!(runtime.storage().import_scene(scene_file).await);
            println!("Loaded scene {} ({})", scene.id, scene.title);
            continue;
        }
        if input == ":scene list" {
            let imported = command_try!(runtime.storage().list_scenes().await);
            let imported_ids: HashSet<_> = imported.iter().map(|scene| scene.id.as_str()).collect();
            println!("Imported scenes:");
            if imported.is_empty() {
                println!("  (none)");
            }
            for scene in &imported {
                println!("  {}  {}", scene.id, scene.title);
            }
            println!("Scene files:");
            let paths = command_try!(scene_files(Path::new("scenes")));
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
            continue;
        }
        if input == ":load" {
            let sessions = command_try!(runtime.storage().list_sessions().await);
            for session in sessions {
                let current_time =
                    command_try!(runtime.storage().load_context(&session.id).await).current_time;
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
            continue;
        }
        if let Some(id) = input.strip_prefix(":load ").map(str::trim) {
            current = Some(command_try!(runtime.storage().get_session(id).await).id);
            println!("Loaded session {id}");
            continue;
        }
        let Some(session_id) = current.as_deref() else {
            eprintln!("command failed: {}", Error::NoCurrentSession);
            eprintln!("Please create or load a session and try again.");
            continue;
        };
        if input == ":player" {
            let session = command_try!(runtime.storage().get_session(session_id).await);
            println!(
                "{}",
                if session.player_character.is_empty() {
                    "(not set)"
                } else {
                    &session.player_character
                }
            );
            continue;
        }
        if let Some(player_character) = input.strip_prefix(":player ").map(str::trim) {
            command_try!(
                runtime
                    .storage()
                    .set_player_character(session_id, player_character)
                    .await
            );
            println!("Player-controlled character set to {player_character}.");
            continue;
        }
        if let Some(turn) = input.strip_prefix(":fork ").map(str::trim) {
            let session = command_try!(runtime.storage().fork_before(session_id, turn).await);
            println!("Forked session {} before turn {turn}", session.id);
            current = Some(session.id);
            continue;
        }
        if input == ":debug state" {
            let context = command_try!(runtime.storage().load_context(session_id).await);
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
                    .map(|entry| entry.turn.user_input.chars().count()
                        + entry.narrative.chars().count())
                    .sum::<usize>()
            );
            continue;
        }
        if input == ":debug context" {
            let context = command_try!(runtime.storage().load_context(session_id).await);
            println!(
                "[character canon]\n{}",
                empty_label(&context.character_canon)
            );
            println!("\n[scene context]\n{}", empty_label(&context.scene_context));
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
            continue;
        }
        if input == ":debug history" {
            let turns = command_try!(runtime.storage().history(session_id).await);
            let narratives = command_try!(runtime.storage().narratives(session_id).await);
            for (turn, narrative) in turns.iter().zip(narratives) {
                println!(
                    "\n[turn {} seq={} time={}]\nuser: {}\n{}",
                    turn.id,
                    turn.turn_sequence,
                    turn.end_time,
                    turn.user_input,
                    narrative.narrative
                );
            }
            continue;
        }
        if input == ":debug attempts" {
            let attempts = command_try!(runtime.storage().attempts(session_id).await);
            let skipped = attempts.len().saturating_sub(10);
            if skipped > 0 {
                println!(
                    "(showing latest 10 of {}; use :debug attempt <id> for details)",
                    attempts.len()
                );
            }
            for attempt in attempts.into_iter().skip(skipped) {
                let stages = command_try!(runtime.storage().stages(&attempt.id).await);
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
            continue;
        }
        if input == ":debug attempt" || input.starts_with(":debug attempt ") {
            let selector = input
                .strip_prefix(":debug attempt")
                .expect("prefix checked")
                .trim();
            let attempts = command_try!(runtime.storage().attempts(session_id).await);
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
                continue;
            }
            if matches.len() > 1 {
                eprintln!("command failed: attempt prefix {selector:?} is ambiguous");
                continue;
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
            let stages = command_try!(runtime.storage().stages(&attempt.id).await);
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
            continue;
        }
        if input == ":canon" {
            let context = command_try!(runtime.storage().load_context(session_id).await);
            println!("{}", empty_label(&context.character_canon));
            continue;
        }
        if let Some(path) = input.strip_prefix(":canon load ").map(str::trim) {
            let canon = command_try!(std::fs::read_to_string(path));
            command_try!(
                runtime
                    .storage()
                    .set_character_canon(session_id, &canon)
                    .await
            );
            println!("Character canon loaded from {path}.");
            continue;
        }
        if let Some(canon) = input.strip_prefix(":canon ") {
            command_try!(
                runtime
                    .storage()
                    .set_character_canon(session_id, canon.trim())
                    .await
            );
            println!("Character canon updated.");
            continue;
        }
        if input.starts_with(':') {
            eprintln!(
                "command failed: {}",
                Error::InvalidCommand(input.to_owned())
            );
            eprintln!("Please correct the command and try again.");
            continue;
        }

        match runtime.run_turn(session_id, input, None).await {
            Ok(turn) => {
                println!("\n{}", turn.narrative);
                for (index, option) in turn.options.iter().enumerate() {
                    println!("{}. {}", index + 1, option.label);
                }
                println!("\n[turn {} · {}]", turn.turn_id, turn.end_time);
            }
            Err(error) => eprintln!("turn failed (nothing committed): {error}"),
        }
    }
    Ok(())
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

fn require_runtime_setting(name: &str, value: &str) -> Result<()> {
    if value.trim().is_empty() {
        Err(Error::InvalidPromptConfig(format!("{name} must be set")))
    } else {
        Ok(())
    }
}

fn now_world_time() -> Result<String> {
    use time::{OffsetDateTime, format_description::well_known::Rfc3339};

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
                "outcome: {}\n{}",
                if audit.requires_revision {
                    "revise"
                } else {
                    "pass"
                },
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
    use super::{find_scene_file, scene_files, sum_usage};
    use nekos::runtime_types::Usage;
    use nekos::scene_file::SceneFile;
    use std::{collections::HashSet, path::Path};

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
                output_tokens: 3,
                visible_output_tokens: 2,
                reasoning_tokens: 1,
                total_tokens: 13,
            },
            Usage {
                input_tokens: 20,
                cached_input_tokens: 15,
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
