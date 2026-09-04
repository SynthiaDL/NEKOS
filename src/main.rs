use std::{
    io::{self, IsTerminal, Write},
    path::PathBuf,
};

use clap::Parser;
use nekos::{
    Error, Result, model_client::OpenAiClient, orchestrator::Orchestrator,
    prompt_config::PromptConfig, scene_file::SceneFile, storage::Storage,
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
        env = "OPENAI_API_KEY",
        hide_env_values = true,
        default_value = ""
    )]
    api_key: String,
    #[arg(
        long,
        env = "NEKOS_API_BASE",
        default_value = "https://api.openai.com/v1"
    )]
    api_base: String,
    #[arg(long, env = "NEKOS_SIMULATOR_MODEL", default_value = "gpt-5.6-sol")]
    simulator_model: String,
    #[arg(long, env = "NEKOS_RENDERER_MODEL", default_value = "gpt-5.6-luna")]
    renderer_model: String,
    #[arg(long, env = "NEKOS_RENDERER_ENABLED", default_value_t = false)]
    renderer_enabled: bool,
    #[arg(long, env = "NEKOS_MAX_ATTEMPTS", default_value_t = 3)]
    max_attempts: u32,
    #[arg(long, env = "NEKOS_CHARACTER_CANON", default_value = "")]
    character_canon: String,
    #[arg(long, env = "NEKOS_PLAYER_CHARACTER", default_value = "")]
    player_character: String,
    #[arg(long, env = "NEKOS_RENDERER_STYLE")]
    renderer_style: Option<String>,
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
    if let Some(parent) = args
        .database
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
    {
        std::fs::create_dir_all(parent)?;
    }
    let storage = Storage::open(&args.database).await?;
    let renderer_style = args
        .renderer_style
        .filter(|style| !style.trim().is_empty())
        .unwrap_or_else(|| prompts.renderer.default_style.clone());
    let model = OpenAiClient::new(
        args.api_key,
        &args.api_base,
        args.simulator_model,
        args.renderer_model,
        args.max_attempts,
        prompts,
    )?;
    let runtime = Orchestrator::new(storage, model, renderer_style)
        .with_renderer_enabled(args.renderer_enabled);
    repl(&runtime, &args.character_canon, &args.player_character).await
}

#[allow(clippy::too_many_lines)]
async fn repl(
    runtime: &Orchestrator<OpenAiClient>,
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
        "Commands: :scene load <path>, :scene list, :new [scene], :load <session>, :player [character], :fork <turn>, :debug state, :debug history, :canon [text], :canon load <path>, :quit"
    );
    let mut line_editor = io::stdin()
        .is_terminal()
        .then(DefaultEditor::new)
        .transpose()?;

    loop {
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
            let initial_time = now_world_time()?;
            let session = runtime
                .storage()
                .create_session(&initial_time, initial_canon, configured_player_character)
                .await?;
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
            let session = runtime
                .storage()
                .create_session_from_scene(scene_id, configured_player_character)
                .await?;
            let current_time = runtime
                .storage()
                .load_context(&session.id)
                .await?
                .current_time;
            println!(
                "Created session {} from scene {} (in-world time {})",
                session.id, scene_id, current_time
            );
            current = Some(session.id);
            continue;
        }
        if let Some(path) = input.strip_prefix(":scene load ").map(str::trim) {
            let scene = runtime
                .storage()
                .import_scene(SceneFile::load(PathBuf::from(path).as_path())?)
                .await?;
            println!("Loaded scene {} ({})", scene.id, scene.title);
            continue;
        }
        if input == ":scene list" {
            for scene in runtime.storage().list_scenes().await? {
                println!("{}  {}", scene.id, scene.title);
            }
            continue;
        }
        if input == ":load" {
            for session in runtime.storage().list_sessions().await? {
                let current_time = runtime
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
            continue;
        }
        if let Some(id) = input.strip_prefix(":load ").map(str::trim) {
            current = Some(runtime.storage().get_session(id).await?.id);
            println!("Loaded session {id}");
            continue;
        }
        let session_id = current.as_deref().ok_or(Error::NoCurrentSession)?;
        if input == ":player" {
            let session = runtime.storage().get_session(session_id).await?;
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
            runtime
                .storage()
                .set_player_character(session_id, player_character)
                .await?;
            println!("Player-controlled character set to {player_character}.");
            continue;
        }
        if let Some(turn) = input.strip_prefix(":fork ").map(str::trim) {
            let session = runtime.storage().fork_before(session_id, turn).await?;
            println!("Forked session {} before turn {turn}", session.id);
            current = Some(session.id);
            continue;
        }
        if input == ":debug state" {
            let context = runtime.storage().load_context(session_id).await?;
            println!(
                "session={} player={} time={}",
                context.session.id, context.session.player_character, context.current_time
            );
            println!(
                "\n[character canon]\n{}",
                empty_label(&context.character_canon)
            );
            println!("\n[scene context]\n{}", empty_label(&context.scene_context));
            println!("\n[transcript]");
            for entry in context.transcript {
                println!(
                    "\n[{} · {}]\nuser: {}\nsimulator: {}",
                    short_id(&entry.turn.id),
                    entry.turn.end_time,
                    entry.turn.user_input,
                    entry.narrative
                );
            }
            continue;
        }
        if input == ":debug history" {
            let turns = runtime.storage().history(session_id).await?;
            let narratives = runtime.storage().narratives(session_id).await?;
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
        if input == ":canon" {
            println!(
                "{}",
                empty_label(
                    &runtime
                        .storage()
                        .load_context(session_id)
                        .await?
                        .character_canon
                )
            );
            continue;
        }
        if let Some(path) = input.strip_prefix(":canon load ").map(str::trim) {
            let canon = std::fs::read_to_string(path)?;
            runtime
                .storage()
                .set_character_canon(session_id, &canon)
                .await?;
            println!("Character canon loaded from {path}.");
            continue;
        }
        if let Some(canon) = input.strip_prefix(":canon ") {
            runtime
                .storage()
                .set_character_canon(session_id, canon.trim())
                .await?;
            println!("Character canon updated.");
            continue;
        }
        if input.starts_with(':') {
            return Err(Error::InvalidCommand(input.to_owned()));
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
