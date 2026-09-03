use std::{
    io::{self, Write},
    path::PathBuf,
    time::{SystemTime, UNIX_EPOCH},
};

use clap::Parser;
use nekos::{Error, Result, model::OpenAiClient, orchestrator::Orchestrator, storage::Storage};
use tracing_subscriber::EnvFilter;

#[derive(Debug, Parser)]
#[command(version, about)]
struct Args {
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
    #[arg(long, env = "NEKOS_SIMULATOR_MODEL", default_value = "gpt-5.5")]
    simulator_model: String,
    #[arg(long, env = "NEKOS_RENDERER_MODEL", default_value = "gpt-5.5")]
    renderer_model: String,
    #[arg(long, env = "NEKOS_COMPACTION_THRESHOLD", default_value_t = 24_000)]
    compaction_threshold: usize,
    #[arg(long, env = "NEKOS_MAX_ATTEMPTS", default_value_t = 3)]
    max_attempts: u32,
    #[arg(long, env = "NEKOS_CHARACTER_CANON", default_value = "")]
    character_canon: String,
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
    if let Some(parent) = args
        .database
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
    {
        std::fs::create_dir_all(parent)?;
    }
    let storage = Storage::open(&args.database).await?;
    let model = OpenAiClient::new(
        args.api_key,
        &args.api_base,
        args.simulator_model,
        args.renderer_model,
        args.max_attempts,
    )?;
    let runtime = Orchestrator::new(
        storage,
        model,
        args.compaction_threshold.max(1),
        args.renderer_style,
    );
    repl(&runtime, &args.character_canon).await
}

#[allow(clippy::too_many_lines)]
async fn repl(runtime: &Orchestrator<OpenAiClient>, initial_canon: &str) -> Result<()> {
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
        "Commands: :new, :load <session>, :fork <turn>, :debug state, :debug history, :canon [text], :quit"
    );

    loop {
        print!("{}> ", current.as_deref().map_or("no-session", short_id));
        io::stdout().flush()?;
        let mut line = String::new();
        if io::stdin().read_line(&mut line)? == 0 {
            break;
        }
        let input = line.trim();
        if input.is_empty() {
            continue;
        }
        if input == ":quit" {
            break;
        }
        if input == ":new" {
            let session = runtime
                .storage()
                .create_session(&now_origin(), initial_canon)
                .await?;
            println!(
                "Created session {} (time origin {})",
                session.id, session.time_origin
            );
            current = Some(session.id);
            continue;
        }
        if input == ":load" {
            for session in runtime.storage().list_sessions().await? {
                println!(
                    "{}  tick={}  head={}",
                    session.id,
                    session.in_world_tick,
                    session.head_turn_id.as_deref().map_or("-", short_id)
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
        if let Some(turn) = input.strip_prefix(":fork ").map(str::trim) {
            let session = runtime.storage().fork_before(session_id, turn).await?;
            println!("Forked session {} before turn {turn}", session.id);
            current = Some(session.id);
            continue;
        }
        if input == ":debug state" {
            let context = runtime.storage().load_context(session_id).await?;
            println!(
                "session={} tick={} origin={}",
                context.session.id, context.session.in_world_tick, context.session.time_origin
            );
            println!(
                "\n[character canon]\n{}",
                empty_label(&context.character_canon)
            );
            println!(
                "\n[snapshot through {}]\n{}",
                context
                    .snapshot_through_turn_id
                    .as_deref()
                    .map_or("start", short_id),
                empty_label(&context.snapshot)
            );
            println!("\n[epoch events]");
            for event in context.events {
                println!(
                    "{}:{} @{}  {}",
                    short_id(&event.turn_id),
                    event.event_index,
                    event.in_world_tick,
                    event.text
                );
            }
            continue;
        }
        if input == ":debug history" {
            let turns = runtime.storage().history(session_id).await?;
            let narratives = runtime.storage().narratives(session_id).await?;
            for (turn, narrative) in turns.iter().zip(narratives) {
                println!(
                    "\n[turn {} seq={} tick={}]\nuser: {}\n{}",
                    turn.id,
                    turn.turn_sequence,
                    turn.in_world_tick,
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
                println!("\n[turn {} · tick {}]", turn.turn_id, turn.in_world_tick);
            }
            Err(error) => eprintln!("turn failed (nothing committed): {error}"),
        }
    }
    Ok(())
}

fn now_origin() -> String {
    let seconds = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    format!("unix:{seconds}")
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
