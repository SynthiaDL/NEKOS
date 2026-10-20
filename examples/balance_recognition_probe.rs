//! Recognize every cat-girl speech block of a session with a balance catalog, as production's
//! `audit:balance` lane does, to compare category definitions. Point it at a database copy:
//! opening runs migrations. No gameplay writes.
//!
//! Usage: balance_recognition_probe <database> <session-id> <catalog.json> <out.json> [turns]
//! `turns` limits recognition to the last N committed turns.
use futures::{StreamExt, stream::FuturesUnordered};
use nekos::{
    components::review::{
        client::{CodexAppServerClient, CorrectorClient},
        inputs::context_cache_prefix,
    },
    domain::balance::{Config, RawConfig, Request},
    inference::{
        Authority, ContextKind, InputBinding, LogicalContext,
        types::{CallInput, InputPart, ModelContent},
    },
    prompt_config::{PromptConfig, render_player_character},
    repository::Repository,
};

const BATCH: usize = 40;

#[tokio::main]
async fn main() -> nekos::Result<()> {
    dotenvy::dotenv().ok();
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [database, session, catalog, out] = &args[..4] else {
        panic!("usage: <database> <session-id> <catalog.json> <out.json> [turns]");
    };
    let limit: Option<usize> = args.get(4).map(|n| n.parse().unwrap());
    let prompts = PromptConfig::load(std::path::Path::new("prompts.toml"))?;
    let config = Config::load(
        std::path::Path::new("."),
        &RawConfig {
            catalog_file: catalog.into(),
            ..RawConfig::default()
        },
    )?
    .unwrap();
    let storage = nekos::storage::Storage::open(database).await?;
    let context = Repository::new(&storage).load_context(session).await?;
    let player = context.session.player_character.clone();
    let start = limit.map_or(0, |n| context.transcript.len().saturating_sub(n));
    let mut request = Request::default();
    let mut sources = Vec::new();
    for turn in &context.transcript[start..] {
        for speech in config.catalog.speeches(&turn.narrative, &player) {
            sources.push((
                turn.turn.turn_sequence,
                speech.speaker.clone(),
                speech.text.clone(),
            ));
            request.items.push((Some(turn.turn.id.clone()), speech));
        }
    }
    let client = CodexAppServerClient::new(
        nekos::storage::Storage::open(format!("{out}.sqlite3")).await?,
        std::env::var("NEKOS_CODEX_BIN").unwrap_or_else(|_| "codex".into()),
        std::env::var("NEKOS_CORRECTOR_MODEL").unwrap_or_else(|_| "gpt-6.1-sol".into()),
        std::env::var("NEKOS_CORRECTOR_REASONING_EFFORT").unwrap_or_else(|_| "medium".into()),
    )?;
    let instructions = render_player_character(&prompts.corrector.instructions, &player);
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
                committed_turn_ids: vec![],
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
        .map(|((turn, speaker, text), label)| {
            serde_json::json!({"turn": turn, "speaker": speaker, "line": text,
                "categories": label.as_ref().map(|l| l.categories.clone()),
                "relations": label.as_ref().map(|l| l.relations.clone())})
        })
        .collect();
    std::fs::write(out, serde_json::to_string_pretty(&rows)?)?;
    Ok(())
}
