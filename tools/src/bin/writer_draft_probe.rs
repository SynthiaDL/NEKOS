//! Replay Writer drafts using production input projections and frozen native history.
//! Usage: `writer_draft_probe <dir> <variant> <repeat> <fixture-name>...`
//! Variant files: .instructions.txt overrides the full prompt, .world.json overrides typed world
//! state, .history.json overrides native committed history, .append.txt appends explicit controls.
//! `.revise.json {draft_variant, repair}` requires the earlier artifact's native context.
//! .no-reminder disables the Writer turn reminder; .per-run requires per-run append files.
//! No gameplay database is opened; calls use the experiment's own backend-session database.
use clap::Parser;
use futures::{StreamExt, stream::FuturesUnordered};
use nekos::components::context::context_cache_prefix;
use nekos::components::error::Error as ComponentError;
use nekos::components::planning::background::BackgroundUpdate;
use nekos::components::planning::state::PlanningState;
use nekos::components::prompt::render_player_character;
use nekos::components::writing::requests::writer_revision_turn_input;
use nekos_contracts::persistence::Session;
use nekos_inference::Authority;
use nekos_inference::ContextKind;
use nekos_inference::InputBinding;
use nekos_inference::LogicalContext;
use nekos_inference::types::ModelContent;
use nekos_inference::types::StructuredClient;
use serde::Deserialize;
use std::{collections::BTreeMap, path::PathBuf};
#[derive(Parser)]
struct Args {
    directory: PathBuf,
    variant: String,
    repeat: usize,
    #[arg(required = true, num_args = 1..)]
    fixtures: Vec<String>,
    #[arg(long)]
    export_only: bool,
}
#[derive(Deserialize)]
struct Fixture {
    session: Session,
    transcript: Vec<nekos_tools::ReplayTurn>,
    current_time: String,
    scene_context: String,
    current_input: String,
    world: serde_json::Value,
    background: BackgroundUpdate,
}
#[tokio::main]
async fn main() -> nekos::Result<()> {
    let args = Args::parse();
    let dir = args.directory;
    let variant = args.variant;
    let repeat = args.repeat;
    let fixtures = args.fixtures;
    let runtime = nekos_tools::runtime_configuration()?;
    nekos_tools::init_logging(&runtime)?;
    let prompts = &runtime;
    let is_revision = dir.join(format!("variant-{variant}.revise.json")).exists();
    let writer_prompt = if is_revision {
        prompts.revision_writer()
    } else {
        prompts.writer()
    };
    let base_instructions =
        match std::fs::read_to_string(dir.join(format!("variant-{variant}.instructions.txt"))) {
            Ok(value) => value,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                writer_prompt.instructions.clone()
            }
            Err(error) => return Err(error.into()),
        };
    let writer = if args.export_only {
        None
    } else {
        let store = nekos_storage::Storage::open(dir.join("probe.sqlite3")).await?;
        Some(
            runtime
                .prepare_selected_client(if is_revision {
                    nekos::config::StartupClient::Revision
                } else {
                    nekos::config::StartupClient::Draft
                })?
                .build_structured(&store)?,
        )
    };
    let history_file = dir.join(format!("variant-{variant}.history.json"));
    let history_file = if history_file.exists() {
        history_file
    } else {
        dir.join("writer-history.json")
    };
    let responses: BTreeMap<String, ModelContent> =
        serde_json::from_str(&std::fs::read_to_string(history_file)?)?;
    let revise: Option<serde_json::Value> =
        std::fs::read_to_string(dir.join(format!("variant-{variant}.revise.json")))
            .ok()
            .map(|s| serde_json::from_str(&s).unwrap());
    // `<dir>/variant-<variant>.no-reminder` disables the production turn reminder for controls.
    let turn_reminder = if dir.join(format!("variant-{variant}.no-reminder")).exists() {
        None
    } else {
        writer_prompt.turn_reminder.clone()
    };
    let thinking = writer_prompt.thinking_enabled;
    let mut fixture_settings = Vec::new();
    let mut pending_inputs = Vec::new();
    for name in &fixtures {
        let fixture: Fixture = serde_json::from_str(&std::fs::read_to_string(
            dir.join(format!("fixture-{name}.json")),
        )?)?;
        let override_path = dir.join(format!("variant-{variant}.world.json"));
        let snapshot = if override_path.exists() {
            PlanningState::decode(&std::fs::read_to_string(override_path)?)?
        } else {
            PlanningState::decode(&fixture.world.to_string())?
        };
        let context = nekos_tools::story_context(
            fixture.session,
            fixture.transcript,
            fixture.current_time,
            fixture.scene_context,
        );
        let instructions =
            render_player_character(&base_instructions, &context.session.player_character);
        let history = nekos::components::writing::requests::committed_writer_history(
            &context.transcript,
            responses.clone(),
        );
        let world_prompts = nekos_tools::WorldInputPrompts::with_overrides(
            &runtime,
            &writer_prompt.world_boundary,
            &runtime.review().prompts,
        );
        let worlds = nekos_tools::world_inputs(
            &context,
            &snapshot,
            Some(&fixture.background),
            &world_prompts,
        )?;
        let mut world = worlds.writer.clone();
        if let Ok(extra) =
            std::fs::read_to_string(dir.join(format!("variant-{variant}-{name}.append.txt")))
                .or_else(|_| {
                    std::fs::read_to_string(dir.join(format!("variant-{variant}.append.txt")))
                })
        {
            world.push_str("\n\n");
            world.push_str(extra.trim_end());
        }
        let mut writer_prompt = writer_prompt.clone().into_unchecked();
        writer_prompt.turn_reminder.clone_from(&turn_reminder);
        let writer_prompt = writer_prompt.check()?;
        let input = if revise.is_none() {
            let input = nekos::components::writing::requests::writer_draft_input(
                &context,
                &fixture.current_input,
                &world,
                worlds.writer_timing(),
                &writer_prompt,
            )?;
            std::fs::write(dir.join(format!("input-{variant}-{name}.txt")), &input)?;
            Some(input)
        } else {
            None
        };
        std::fs::write(
            dir.join(format!("instructions-{variant}.txt")),
            &instructions,
        )?;
        for run in 1..=repeat {
            let out = dir.join(format!("run-{variant}-{name}-{run}.json"));
            if out.exists() && writer.is_some() {
                continue;
            }
            // Revision mode: replay production's revision call on an earlier variant's draft.
            let (history, input) = if let Some(revise) = &revise {
                let draft_variant = revise["draft_variant"].as_str().unwrap();
                let record: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(
                    dir.join(format!("run-{draft_variant}-{name}-{run}.json")),
                )?)?;
                if record["ok"] != true {
                    continue;
                }
                let draft = serde::Deserialize::deserialize(&record["value"])
                    .map_err(nekos::Error::from)
                    .and_then(|d: nekos::components::writing::TurnDraft| {
                        Ok(d.check(&context.session.player_character)?)
                    })?;
                let draft_input =
                    std::fs::read_to_string(dir.join(format!("input-{draft_variant}-{name}.txt")))?;
                let mut history = history.clone();
                history.push(ModelContent::user_text(draft_input));
                let response: ModelContent =
                    serde::Deserialize::deserialize(record.get("context").ok_or_else(|| {
                        ComponentError::InvalidModelOutput(
                            "revision artifact must contain the original model context".into(),
                        )
                    })?)?;
                history.push(if writer_prompt.retain_attempt_thought_signatures {
                    response
                } else {
                    response.without_thought_signatures()
                });
                let revision = writer_revision_turn_input(
                    &context,
                    &fixture.current_input,
                    &draft,
                    revise["repair"].as_str().unwrap(),
                    &world,
                    worlds.writer_timing(),
                    &writer_prompt,
                )?;
                (history, revision)
            } else {
                // Per-run extra input: `variant-<v>-<fixture>-<run>.append.txt` goes before the turn
                // reminder; with `variant-<v>.per-run`, runs without such a file are skipped.
                let per_run = dir.join(format!("variant-{variant}-{name}-{run}.append.txt"));
                match std::fs::read_to_string(&per_run) {
                    Ok(extra) => {
                        let run_world = format!("{world}\n\n{}", extra.trim_end());
                        let run_input = nekos::components::writing::requests::writer_draft_input(
                            &context,
                            &fixture.current_input,
                            &run_world,
                            worlds.writer_timing(),
                            &writer_prompt,
                        )?;
                        (history.clone(), run_input)
                    }
                    Err(_) if dir.join(format!("variant-{variant}.per-run")).exists() => continue,
                    Err(_) => (
                        history.clone(),
                        input
                            .as_ref()
                            .expect("draft mode always renders base input")
                            .clone(),
                    ),
                }
            };
            let attempt = format!("draft-{variant}-{name}-{run}");
            let committed_len = context.transcript.len();
            let history_entries: Vec<nekos_inference::HistoryEntry> = history
                .chunks(2)
                .enumerate()
                .map(|(pair_idx, pair)| {
                    let id = if let Some(turn) = context.transcript.get(pair_idx) {
                        turn.turn.id.clone()
                    } else {
                        format!("revision:{attempt}:{}", pair_idx - committed_len)
                    };
                    nekos_inference::HistoryEntry::new(id, pair.to_vec())
                })
                .collect();
            let logical = LogicalContext {
                input_binding: InputBinding::Whole,
                kind: ContextKind::History,
                prefix_scope: nekos_inference::PrefixScope::Private,
                compaction: writer_prompt.history.compaction_policy(),
                required_from_entry_id: None,
                authority: Some(Authority {
                    session_id: context.session.id.clone(),
                    lane: format!("writer:{variant}{name}{run}"),
                    context_revision: context.session.context_revision,
                    parent_turn_id: context.session.last_turn_id.clone(),
                    attempt_id: Some(attempt.clone()),
                    request_id: attempt,
                    committed_turn_ids: context
                        .transcript
                        .iter()
                        .map(|t| t.turn.id.clone())
                        .collect(),
                }),
                fixed: vec![ModelContent::user_text(context_cache_prefix(&context))],
                history: history_entries,
                input: input.into(),
            };
            if writer.is_none() {
                std::fs::write(
                    dir.join(format!("request-{variant}-{name}-{run}.json")),
                    serde_json::to_string_pretty(
                        &serde_json::json!({"instructions":instructions,"fixed":logical.fixed,
                        "history":logical.history,"input":logical.input.text(),"authority":logical.authority,
                        "thinking_enabled":thinking}),
                    )?,
                )?;
                continue;
            }
            pending_inputs.push((out, logical, fixture_settings.len()));
        }
        fixture_settings.push((instructions, context.session.player_character));
    }
    let mut sessions = nekos_tools::ReplaySessions::default();
    let mut pending = FuturesUnordered::new();
    for (out, logical, fixture_index) in pending_inputs {
        let (instructions, player) = &fixture_settings[fixture_index];
        let writer = writer
            .as_ref()
            .expect("calls are queued only with a writer");
        let id = &logical
            .authority
            .as_ref()
            .expect("writer authority")
            .session_id;
        let writer = sessions.bind(writer, id)?;
        pending.push(async move {
                let result = tokio::time::timeout(
                    std::time::Duration::from_secs(300),
                    nekos::components::writing::client::write_context(&writer, instructions,
&logical,
nekos::components::writing::client::WriterOptions { thinking_enabled: thinking }),
                )
                .await;
                let record = match result {
                    Ok(Ok(o)) => {
                        let raw_value = o.value.clone();
                        let validation = o.value.check(player);
                        serde_json::json!({"ok":validation.is_ok(),"error":validation.err().map(|e|e.to_string()),
                            "value":raw_value,"usage":o.usage,"duration_ms":o.metrics.duration_ms,
                            "context":o.context,"model":writer.model_name(),"backend":writer.backend_name()})
                    },
                    Ok(Err(e)) => serde_json::json!({"ok":false,"error":e.to_string()}),
                    Err(e) => serde_json::json!({"ok":false,"error":e.to_string()}),
                };
                (out, record)
            });
    }
    while let Some((out, record)) = pending.next().await {
        println!("{} ok={}", out.display(), record["ok"]);
        std::fs::write(&out, serde_json::to_string_pretty(&record)?)?;
    }
    sessions.close().await;
    Ok(())
}
