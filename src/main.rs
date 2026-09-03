use std::{
    io::{self, Write},
    path::PathBuf,
};

use clap::Parser;
use nekos::{
    Error, Result, model_client::OpenAiClient, orchestrator::Orchestrator,
    prompt_config::PromptConfig, storage::Storage,
};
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
    let runtime = Orchestrator::new(
        storage,
        model,
        args.compaction_threshold.max(1),
        renderer_style,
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
            let initial_time = now_world_time()?;
            let session = runtime
                .storage()
                .create_session(&initial_time, initial_canon)
                .await?;
            println!(
                "Created session {} (in-world time {})",
                session.id, initial_time
            );
            current = Some(session.id);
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
                    "{}  time={}  last={}",
                    session.id,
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
        if let Some(turn) = input.strip_prefix(":fork ").map(str::trim) {
            let session = runtime.storage().fork_before(session_id, turn).await?;
            println!("Forked session {} before turn {turn}", session.id);
            current = Some(session.id);
            continue;
        }
        if input == ":debug state" {
            let context = runtime.storage().load_context(session_id).await?;
            println!(
                "session={} time={}",
                context.session.id, context.current_time
            );
            println!(
                "\n[character canon]\n{}",
                empty_label(&context.character_canon)
            );
            println!(
                "\n[compacted state through {}]\n{}",
                context
                    .compacted_through_turn_id
                    .as_deref()
                    .map_or("start", short_id),
                empty_label(&context.compacted_state)
            );
            println!("\n[timeline]");
            for entry in context.timeline {
                let value = match entry.entry {
                    nekos::runtime_types::TimelineEntry::Time { value } => format!("TIME {value}"),
                    nekos::runtime_types::TimelineEntry::Event { text } => format!("EVENT {text}"),
                };
                println!(
                    "{}:{}  {}",
                    short_id(&entry.turn_id),
                    entry.entry_index,
                    value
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
