//! Compare balance catalogs against a frozen `CommittedContext` JSON file. The gameplay database is never opened.
use clap::Parser;
use nekos::config::Error as ConfigError;
use std::path::PathBuf;
#[derive(Parser)]
struct Args {
    #[arg(long)]
    context: PathBuf,
    #[arg(long)]
    catalog: PathBuf,
    #[arg(long)]
    output: PathBuf,
    #[arg(long)]
    turns: Option<usize>,
}
use futures::{StreamExt, stream::FuturesUnordered};
use nekos::components::balance::client::BalanceClient;
use nekos::components::balance::config::BalanceSettings;
use nekos::components::balance::policy::Config;
use nekos::components::balance::policy::Request;
use nekos::components::context::CommittedContext;
use nekos::components::context::context_cache_prefix;
use nekos::components::prompt::render_player_character;
use nekos::inference::Authority;
use nekos::inference::ContextKind;
use nekos::inference::InputBinding;
use nekos::inference::LogicalContext;
use nekos::inference::types::CallInput;
use nekos::inference::types::InputPart;
use nekos::inference::types::ModelContent;

const BATCH: usize = 40;

#[tokio::main]
#[expect(
    clippy::too_many_lines,
    reason = "keep experiment setup, measurement, and artifact export as one explicit sequence"
)]
async fn main() -> nekos::Result<()> {
    let args = Args::parse();
    let limit = args.turns;
    let catalog = &args.catalog;
    let out = &args.output;
    let runtime = nekos_tools::runtime_configuration()?;
    nekos_tools::init_logging(&runtime)?;
    let prompts = runtime.review();
    let production = prompts.balance.policy.as_ref().ok_or_else(|| {
        ConfigError::InvalidConfiguration(
            "Balance probe requires its own enabled recognition configuration".into(),
        )
    })?;
    let config = nekos::components::balance::config::load_balance(
        std::path::Path::new("."),
        &BalanceSettings {
            catalog_file: catalog.clone(),
            enabled: true,
            window: production.speaker_speech_window,
            min_window: production.minimum_speech_samples,
            total_window: production.total_speech_window,
            rejection_step: production.rejection_step,
            horizon_turns: production.horizon_turns,
        },
    )?
    .unwrap();
    let context: CommittedContext = serde_json::from_str(&std::fs::read_to_string(args.context)?)?;
    let player = context.session.player_character.clone();
    let Corpus { request, sources } = speech_corpus(&context, &config, limit);
    let store = nekos::storage::Storage::open(out.with_extension("sqlite3")).await?;
    let client = runtime
        .clients()
        .balance
        .as_ref()
        .ok_or_else(|| ConfigError::InvalidConfiguration("Balance is disabled".into()))?
        .clone()
        .prepare()?
        .build_balance(&store)?;
    let instructions = render_player_character(&prompts.balance.instructions, &player);
    let question = config.catalog.recognition_question();
    let prefix = context_cache_prefix(&context);
    let batches: Vec<Request> = request
        .items
        .chunks(BATCH)
        .map(|c| Request { items: c.to_vec() })
        .collect();
    let mut pending = FuturesUnordered::new();
    for (index, batch) in batches.iter().enumerate() {
        let attempt = format!("balance-probe-{index}");
        let logical = LogicalContext {
            input_binding: InputBinding::Whole,
            kind: ContextKind::Snapshot,
            authority: Some(Authority {
                session_id: context.session.id.clone(),
                lane: "audit:balance".into(),
                context_revision: context.session.context_revision,
                parent_turn_id: context.session.last_turn_id.clone(),
                attempt_id: Some(attempt.clone()),
                request_id: attempt,
                committed_turn_ids: context
                    .transcript
                    .iter()
                    .filter(|turn| {
                        batch
                            .items
                            .iter()
                            .any(|(id, _)| id.as_ref() == Some(&turn.turn.id))
                    })
                    .map(|t| t.turn.id.clone())
                    .collect(),
            }),
            fixed: vec![ModelContent::user_text(prefix.clone())],
            history: vec![],
            input: CallInput::Parts(vec![
                InputPart::cached(""),
                InputPart::text(&batch.input()?),
            ]),
        };
        let (client, instructions, question) = (&client, &instructions, &question);
        pending.push(async move {
            let output = client
                .recognize_balance(instructions, question, &logical)
                .await;
            (index, output)
        });
    }
    let mut labels = vec![None; request.items.len()];
    while let Some((index, output)) = pending.next().await {
        let recognition = output?.value;
        let (turns, _) = batches[index].labels(&recognition, &config.catalog)?;
        for (offset, (turn, speech)) in batches[index].items.iter().enumerate() {
            let label = turns[turn.as_ref().unwrap()]
                .iter()
                .find(|l| l.index == speech.index)
                .cloned();
            labels[index * BATCH + offset] = label;
        }
        eprintln!("batch {index} done");
    }
    let rows: Vec<_> = sources
        .iter()
        .zip(&labels)
        .map(|(source, label)| {
            serde_json::json!({"turn": source.turn, "speaker": source.speaker, "line": source.text,
                "categories": label.as_ref().map(|l| l.categories.clone()),
                "relations": label.as_ref().map(|l| l.relations.clone())})
        })
        .collect();
    std::fs::write(out, serde_json::to_string_pretty(&rows)?)?;
    Ok(())
}

struct SpeechSource {
    turn: u64,
    speaker: String,
    text: String,
}
struct Corpus {
    request: Request,
    sources: Vec<SpeechSource>,
}
fn speech_corpus(context: &CommittedContext, config: &Config, limit: Option<usize>) -> Corpus {
    let player = &context.session.player_character;
    let start = limit.map_or(0, |n| context.transcript.len().saturating_sub(n));
    let mut request = Request::default();
    let mut sources = Vec::new();
    for turn in &context.transcript[start..] {
        for speech in config.catalog.speeches(&turn.narrative, player) {
            sources.push(SpeechSource {
                turn: turn.turn.turn_sequence,
                speaker: speech.speaker.clone(),
                text: speech.text.clone(),
            });
            request.items.push((Some(turn.turn.id.clone()), speech));
        }
    }
    Corpus { request, sources }
}
