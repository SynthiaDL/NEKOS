use std::{
    collections::{BTreeMap, HashSet},
    env,
    fs::{self, OpenOptions},
    io::{BufRead, BufReader, Write},
    path::Path,
};

use futures::{StreamExt, stream};
use nekos::{
    model_client::{CorrectorClient, OpenAiCorrectorClient},
    model_input::{
        audit_input, context_cache_prefix, corrector_candidate_input, corrector_shared_input,
        director_repair_instructions, recent_transcript_input,
    },
    prompt_config::PromptConfig,
    runtime_types::{
        ArchivedTurn, ContextDraft, DirectorDecision, DirectorFact, DirectorResult, Session,
        TranscriptTurn, TurnDraft,
    },
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use tokio_rusqlite::rusqlite::{self, OptionalExtension};

#[derive(Debug)]
struct EvalCase {
    attempt_id: String,
    context: ContextDraft,
    user_input: String,
    draft: TurnDraft,
    sol: BTreeMap<String, bool>,
    director_decision: Option<DirectorDecision>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct EvalRecord {
    attempt_id: String,
    audit: String,
    sol_requires_revision: bool,
    terra_requires_revision: bool,
    terra_review: String,
    input_tokens: u64,
    cached_input_tokens: u64,
    output_tokens: u64,
    reasoning_tokens: u64,
    duration_ms: u64,
}

const FULL_CONTEXT_AUDITS: [&str; 4] = [
    "world_state",
    "process_reality",
    "provenance_authority",
    "interaction_topology",
];

#[derive(Debug, Clone, Serialize, Deserialize)]
struct BundledAuditResult {
    world_state: BundledAuditField,
    process_reality: BundledAuditField,
    provenance_authority: BundledAuditField,
    interaction_topology: BundledAuditField,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct BundledAuditField {
    outcome: String,
    content: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct BundleEvalRecord {
    attempt_id: String,
    stored: BTreeMap<String, bool>,
    bundled: BundledAuditResult,
    input_tokens: u64,
    cached_input_tokens: u64,
    output_tokens: u64,
    reasoning_tokens: u64,
    duration_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct PairEvalRecord {
    attempt_id: String,
    stored: BTreeMap<String, bool>,
    paired: BTreeMap<String, BundledAuditField>,
    calls: Vec<PairCallUsage>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct PairCallUsage {
    audits: Vec<String>,
    input_tokens: u64,
    cached_input_tokens: u64,
    output_tokens: u64,
    reasoning_tokens: u64,
    duration_ms: u64,
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let database = env::var("NEKOS_DATABASE").unwrap_or_else(|_| ".nekos/nekos.sqlite3".to_owned());
    let prompt_path = env::var("NEKOS_PROMPT_CONFIG").unwrap_or_else(|_| "prompts.toml".into());
    let model = env::var("NEKOS_EVAL_MODEL").unwrap_or_else(|_| "gpt-5.6-terra".into());
    let effort = env::var("NEKOS_EVAL_REASONING_EFFORT").unwrap_or_else(|_| "medium".into());
    let api_base =
        env::var("NEKOS_EVAL_API_BASE").unwrap_or_else(|_| "https://api.openai.com/v1".into());
    let api_style = env::var("NEKOS_EVAL_API_STYLE").unwrap_or_else(|_| "responses".into());
    let case_limit = env::var("NEKOS_EVAL_CASE_LIMIT")
        .ok()
        .map(|value| value.parse::<usize>())
        .transpose()?;
    let concurrency = env::var("NEKOS_EVAL_CONCURRENCY")
        .ok()
        .map(|value| value.parse::<usize>())
        .transpose()?
        .unwrap_or(7)
        .max(1);
    let output_path = env::var("NEKOS_EVAL_OUTPUT")
        .unwrap_or_else(|_| "analysis/terra-sol-corrector-agreement.jsonl".into());
    let api_key = env::var("OPENAI_API_KEY")?;

    let prompts = PromptConfig::load(Path::new(&prompt_path))?;
    if env::var("NEKOS_EVAL_PAIRED_FULL_CONTEXT").as_deref() == Ok("1") {
        return run_paired_full_context(
            &database,
            &prompts,
            &api_key,
            &api_base,
            &model,
            &effort,
            case_limit,
            concurrency,
            &output_path,
        )
        .await;
    }
    if env::var("NEKOS_EVAL_COMBINED_FULL_CONTEXT").as_deref() == Ok("1") {
        return run_combined_full_context(
            &database,
            &prompts,
            &api_key,
            &api_base,
            &model,
            &effort,
            case_limit,
            concurrency,
            &output_path,
        )
        .await;
    }
    let mut cases = load_cases(&database, &prompts)?;
    if let Some(limit) = case_limit {
        cases.truncate(limit);
    }
    let mut client = OpenAiCorrectorClient::new(
        api_key,
        &api_base,
        model,
        3,
        prompts.corrector.instructions.clone(),
        effort,
    )?;
    match api_style.as_str() {
        "responses" => {}
        "chat_completions" => client = client.with_chat_completions(),
        value => return Err(format!("unsupported NEKOS_EVAL_API_STYLE: {value}").into()),
    }

    let completed = completed_keys(&output_path)?;
    if let Some(parent) = Path::new(&output_path).parent() {
        fs::create_dir_all(parent)?;
    }
    let mut output = OpenOptions::new()
        .create(true)
        .append(true)
        .open(&output_path)?;

    for (case_index, case) in cases.iter().enumerate() {
        let cache_prefix = context_cache_prefix(&case.context);
        let full_history = nekos::model_input::anchored_transcript_input(
            &case.context,
            case.context.transcript.len(),
        );
        let recent_history =
            recent_transcript_input(&case.context, prompts.corrector.sliding_window_turns);
        let mut full_shared = corrector_shared_input(
            &case.context,
            case.context.transcript.len(),
            &case.user_input,
            &case.draft,
        );
        let mut recent_shared =
            corrector_candidate_input(&case.context, &case.user_input, &case.draft);
        if let Some(decision) = &case.director_decision {
            let constraint = director_repair_instructions(decision);
            if !constraint.is_empty() {
                full_shared.push_str("\n\n");
                full_shared.push_str(&constraint);
                recent_shared.push_str("\n\n");
                recent_shared.push_str(&constraint);
            }
        }

        let requests = prompts
            .corrector
            .audits
            .iter()
            .filter(|audit| !completed.contains(&(case.attempt_id.clone(), audit.name.clone())))
            .map(|audit| {
                let history = if audit.full_context {
                    full_history.as_str()
                } else {
                    recent_history.as_str()
                };
                let shared = if audit.full_context {
                    full_shared.as_str()
                } else {
                    recent_shared.as_str()
                };
                async {
                    let result = client
                        .audit(
                            &cache_prefix,
                            history,
                            shared,
                            &audit_input(&audit.question),
                            &format!("nekos-agreement:{}", case.attempt_id),
                        )
                        .await;
                    (&audit.name, result)
                }
            });

        let results = stream::iter(requests)
            .buffer_unordered(concurrency)
            .collect::<Vec<_>>()
            .await;
        for (audit_name, result) in results {
            let result = result?;
            let record = EvalRecord {
                attempt_id: case.attempt_id.clone(),
                audit: audit_name.clone(),
                sol_requires_revision: *case.sol.get(audit_name).ok_or_else(|| {
                    format!(
                        "missing stored SOL label for {} {audit_name}",
                        case.attempt_id
                    )
                })?,
                terra_requires_revision: result.value.requires_revision,
                terra_review: result.value.review,
                input_tokens: result.usage.input_tokens,
                cached_input_tokens: result.usage.cached_input_tokens,
                output_tokens: result.usage.output_tokens,
                reasoning_tokens: result.usage.reasoning_tokens,
                duration_ms: result.metrics.duration_ms,
            };
            serde_json::to_writer(&mut output, &record)?;
            output.write_all(b"\n")?;
        }
        output.flush()?;
        eprintln!(
            "completed {}/{}: {}",
            case_index + 1,
            cases.len(),
            case.attempt_id
        );
    }

    summarize(&output_path)?;
    Ok(())
}

#[allow(clippy::too_many_arguments)]
async fn run_paired_full_context(
    database: &str,
    prompts: &PromptConfig,
    api_key: &str,
    api_base: &str,
    model: &str,
    effort: &str,
    case_limit: Option<usize>,
    concurrency: usize,
    output_path: &str,
) -> Result<(), Box<dyn std::error::Error>> {
    let mut cases = load_full_context_cases(database)?;
    if let Some(limit) = case_limit {
        cases.truncate(limit);
    }
    let completed = completed_pair_attempts(output_path)?;
    let client = reqwest::Client::builder()
        .connect_timeout(std::time::Duration::from_secs(10))
        .timeout(std::time::Duration::from_secs(180))
        .build()?;
    let requests =
        cases
            .into_iter()
            .filter(|case| !completed.contains(&case.attempt_id))
            .map(|case| {
                let client = client.clone();
                async move {
                    run_pair_case(&client, api_key, api_base, model, effort, prompts, case).await
                }
            });
    let results = stream::iter(requests)
        .buffer_unordered(concurrency)
        .collect::<Vec<_>>()
        .await;
    let mut output = OpenOptions::new()
        .create(true)
        .append(true)
        .open(output_path)?;
    for result in results {
        let record = result?;
        serde_json::to_writer(&mut output, &record)?;
        output.write_all(b"\n")?;
        output.flush()?;
        eprintln!("completed pairs: {}", record.attempt_id);
    }
    summarize_pairs(output_path)?;
    Ok(())
}

fn completed_pair_attempts(path: &str) -> Result<HashSet<String>, Box<dyn std::error::Error>> {
    let mut keys = HashSet::new();
    let Ok(file) = fs::File::open(path) else {
        return Ok(keys);
    };
    for line in BufReader::new(file).lines() {
        let record: PairEvalRecord = serde_json::from_str(&line?)?;
        keys.insert(record.attempt_id);
    }
    Ok(keys)
}

async fn run_pair_case(
    client: &reqwest::Client,
    api_key: &str,
    api_base: &str,
    model: &str,
    effort: &str,
    prompts: &PromptConfig,
    case: EvalCase,
) -> Result<PairEvalRecord, Box<dyn std::error::Error>> {
    let cache_prefix = context_cache_prefix(&case.context);
    let full_history =
        nekos::model_input::anchored_transcript_input(&case.context, case.context.transcript.len());
    let mut full_shared = corrector_shared_input(
        &case.context,
        case.context.transcript.len(),
        &case.user_input,
        &case.draft,
    );
    if let Some(decision) = &case.director_decision {
        let constraint = director_repair_instructions(decision);
        if !constraint.is_empty() {
            full_shared.push_str("\n\n");
            full_shared.push_str(&constraint);
        }
    }
    let first = ["world_state", "process_reality"];
    let second = ["provenance_authority", "interaction_topology"];
    let call_a = run_pair_call(
        client,
        api_key,
        api_base,
        model,
        effort,
        prompts,
        &case.attempt_id,
        &cache_prefix,
        &full_history,
        &full_shared,
        &first,
    );
    let call_b = run_pair_call(
        client,
        api_key,
        api_base,
        model,
        effort,
        prompts,
        &case.attempt_id,
        &cache_prefix,
        &full_history,
        &full_shared,
        &second,
    );
    let (a, b) = tokio::join!(call_a, call_b);
    let (a_fields, a_usage) = a?;
    let (b_fields, b_usage) = b?;
    let mut paired = a_fields;
    paired.extend(b_fields);
    Ok(PairEvalRecord {
        attempt_id: case.attempt_id,
        stored: case.sol,
        paired,
        calls: vec![a_usage, b_usage],
    })
}

#[allow(clippy::too_many_arguments)]
async fn run_pair_call(
    client: &reqwest::Client,
    api_key: &str,
    api_base: &str,
    model: &str,
    effort: &str,
    prompts: &PromptConfig,
    attempt_id: &str,
    cache_prefix: &str,
    full_history: &str,
    full_shared: &str,
    audit_names: &[&str],
) -> Result<(BTreeMap<String, BundledAuditField>, PairCallUsage), Box<dyn std::error::Error>> {
    let questions = audit_names
        .iter()
        .map(|name| {
            let audit = prompts
                .corrector
                .audits
                .iter()
                .find(|audit| audit.name == *name)
                .ok_or_else(|| format!("missing audit prompt: {name}"))?;
            Ok(format!("## [{}]\n\n{}", name, audit.question.trim()))
        })
        .collect::<Result<Vec<_>, String>>()?;
    let input = format!(
        "## 本次审查任务\n\n分别执行下面两项专项审查。每项必须独立判断，只把该专项发现的问题写入对应字段；即使另一字段已经要求修订，也必须完成本字段。不要在字段之间合并或转移结论。\n\n{}",
        questions.join("\n\n")
    );
    let field_schema = json!({
        "type": "object",
        "additionalProperties": false,
        "properties": {
            "outcome": {"type": "string", "enum": ["pass", "revise"]},
            "content": {"type": "string"}
        },
        "required": ["outcome", "content"]
    });
    let mut properties = serde_json::Map::new();
    for name in audit_names {
        properties.insert((*name).to_owned(), field_schema.clone());
    }
    let schema = json!({
        "type": "object",
        "additionalProperties": false,
        "properties": properties,
        "required": audit_names
    });
    let pair_name = audit_names.join("_");
    let body = json!({
        "model": model,
        "instructions": prompts.corrector.instructions,
        "input": [{
            "role": "user",
            "content": [
                {"type": "input_text", "text": cache_prefix, "prompt_cache_breakpoint": {"mode": "explicit"}},
                {"type": "input_text", "text": full_history, "prompt_cache_breakpoint": {"mode": "explicit"}},
                {"type": "input_text", "text": full_shared, "prompt_cache_breakpoint": {"mode": "explicit"}},
                {"type": "input_text", "text": input}
            ]
        }],
        "store": false,
        "prompt_cache_key": format!("nekos-paired:{attempt_id}"),
        "prompt_cache_options": {"mode": "explicit"},
        "reasoning": {"effort": effort},
        "text": {"format": {"type": "json_schema", "name": pair_name, "strict": true, "schema": schema}}
    });
    let started = std::time::Instant::now();
    let response = client
        .post(format!("{}/responses", api_base.trim_end_matches('/')))
        .bearer_auth(api_key)
        .json(&body)
        .send()
        .await?;
    let status = response.status();
    let envelope: serde_json::Value = response.json().await?;
    if !status.is_success() {
        return Err(format!("OpenAI API {status}: {}", envelope["error"]["message"]).into());
    }
    let text = envelope["output"]
        .as_array()
        .and_then(|items| {
            items.iter().find_map(|item| {
                item["content"].as_array().and_then(|content| {
                    content.iter().find_map(|part| {
                        (part["type"] == "output_text")
                            .then(|| part["text"].as_str())
                            .flatten()
                    })
                })
            })
        })
        .ok_or("response contained no output_text")?;
    let fields: BTreeMap<String, BundledAuditField> = serde_json::from_str(text)?;
    let usage = &envelope["usage"];
    Ok((
        fields,
        PairCallUsage {
            audits: audit_names.iter().map(|name| (*name).to_owned()).collect(),
            input_tokens: usage["input_tokens"].as_u64().unwrap_or(0),
            cached_input_tokens: usage["input_tokens_details"]["cached_tokens"]
                .as_u64()
                .unwrap_or(0),
            output_tokens: usage["output_tokens"].as_u64().unwrap_or(0),
            reasoning_tokens: usage["output_tokens_details"]["reasoning_tokens"]
                .as_u64()
                .unwrap_or(0),
            duration_ms: started.elapsed().as_millis() as u64,
        },
    ))
}

fn summarize_pairs(path: &str) -> Result<(), Box<dyn std::error::Error>> {
    let records = BufReader::new(fs::File::open(path)?)
        .lines()
        .map(|line| Ok(serde_json::from_str::<PairEvalRecord>(&line?)?))
        .collect::<Result<Vec<_>, Box<dyn std::error::Error>>>()?;
    let mut overall = Counts::default();
    let mut by_audit = BTreeMap::<String, Counts>::new();
    let mut usage = [0_u64; 5];
    let mut wall_ms = 0_u64;
    for record in &records {
        for name in FULL_CONTEXT_AUDITS {
            let stored = record.stored[name];
            let paired = record.paired[name].outcome == "revise";
            overall.add(stored, paired);
            by_audit.entry(name.into()).or_default().add(stored, paired);
        }
        wall_ms += record
            .calls
            .iter()
            .map(|call| call.duration_ms)
            .max()
            .unwrap_or(0);
        for call in &record.calls {
            usage[0] += call.input_tokens;
            usage[1] += call.cached_input_tokens;
            usage[2] += call.output_tokens;
            usage[3] += call.reasoning_tokens;
            usage[4] += call.duration_ms;
        }
    }
    println!("overall\t{}", overall.display());
    for (audit, counts) in by_audit {
        println!("{audit}\t{}", counts.display());
    }
    println!(
        "usage\tinput={} cached={} output={} reasoning={} serial_ms={} parallel_wall_ms={}",
        usage[0], usage[1], usage[2], usage[3], usage[4], wall_ms
    );
    Ok(())
}

#[allow(clippy::too_many_arguments)]
async fn run_combined_full_context(
    database: &str,
    prompts: &PromptConfig,
    api_key: &str,
    api_base: &str,
    model: &str,
    effort: &str,
    case_limit: Option<usize>,
    concurrency: usize,
    output_path: &str,
) -> Result<(), Box<dyn std::error::Error>> {
    let mut cases = load_full_context_cases(database)?;
    if let Some(limit) = case_limit {
        cases.truncate(limit);
    }
    let completed = completed_bundle_attempts(output_path)?;
    let client = reqwest::Client::builder()
        .connect_timeout(std::time::Duration::from_secs(10))
        .timeout(std::time::Duration::from_secs(180))
        .build()?;
    let requests = cases
        .into_iter()
        .filter(|case| !completed.contains(&case.attempt_id))
        .map(|case| {
            let client = client.clone();
            async move {
                let record =
                    run_bundle_case(&client, api_key, api_base, model, effort, prompts, case).await;
                record
            }
        });
    let mut results = stream::iter(requests)
        .buffer_unordered(concurrency)
        .collect::<Vec<_>>()
        .await;
    let mut output = OpenOptions::new()
        .create(true)
        .append(true)
        .open(output_path)?;
    for result in results.drain(..) {
        let record = result?;
        serde_json::to_writer(&mut output, &record)?;
        output.write_all(b"\n")?;
        output.flush()?;
        eprintln!("completed bundle: {}", record.attempt_id);
    }
    summarize_bundles(output_path)?;
    Ok(())
}

fn completed_bundle_attempts(path: &str) -> Result<HashSet<String>, Box<dyn std::error::Error>> {
    let mut keys = HashSet::new();
    let Ok(file) = fs::File::open(path) else {
        return Ok(keys);
    };
    for line in BufReader::new(file).lines() {
        let record: BundleEvalRecord = serde_json::from_str(&line?)?;
        keys.insert(record.attempt_id);
    }
    Ok(keys)
}

async fn run_bundle_case(
    client: &reqwest::Client,
    api_key: &str,
    api_base: &str,
    model: &str,
    effort: &str,
    prompts: &PromptConfig,
    case: EvalCase,
) -> Result<BundleEvalRecord, Box<dyn std::error::Error>> {
    let cache_prefix = context_cache_prefix(&case.context);
    let full_history =
        nekos::model_input::anchored_transcript_input(&case.context, case.context.transcript.len());
    let mut full_shared = corrector_shared_input(
        &case.context,
        case.context.transcript.len(),
        &case.user_input,
        &case.draft,
    );
    if let Some(decision) = &case.director_decision {
        let constraint = director_repair_instructions(decision);
        if !constraint.is_empty() {
            full_shared.push_str("\n\n");
            full_shared.push_str(&constraint);
        }
    }
    let questions = prompts
        .corrector
        .audits
        .iter()
        .filter(|audit| FULL_CONTEXT_AUDITS.contains(&audit.name.as_str()))
        .map(|audit| format!("## [{}]\n\n{}", audit.name, audit.question.trim()))
        .collect::<Vec<_>>();
    if questions.len() != FULL_CONTEXT_AUDITS.len() {
        return Err("missing a required full-context audit prompt".into());
    }
    let input = format!(
        "## 本次审查任务\n\n分别执行下面四项专项审查。每项必须独立判断，只把该专项发现的问题写入对应字段；即使其他字段已经要求修订，也必须完成本字段。不要在字段之间合并结论。\n\n{}",
        questions.join("\n\n")
    );
    let field_schema = json!({
        "type": "object",
        "additionalProperties": false,
        "properties": {
            "outcome": {"type": "string", "enum": ["pass", "revise"]},
            "content": {"type": "string"}
        },
        "required": ["outcome", "content"]
    });
    let schema = json!({
        "type": "object",
        "additionalProperties": false,
        "properties": {
            "world_state": field_schema.clone(),
            "process_reality": field_schema.clone(),
            "provenance_authority": field_schema.clone(),
            "interaction_topology": field_schema
        },
        "required": FULL_CONTEXT_AUDITS
    });
    let body = json!({
        "model": model,
        "instructions": prompts.corrector.instructions,
        "input": [{
            "role": "user",
            "content": [
                {"type": "input_text", "text": cache_prefix, "prompt_cache_breakpoint": {"mode": "explicit"}},
                {"type": "input_text", "text": full_history, "prompt_cache_breakpoint": {"mode": "explicit"}},
                {"type": "input_text", "text": full_shared, "prompt_cache_breakpoint": {"mode": "explicit"}},
                {"type": "input_text", "text": input}
            ]
        }],
        "store": false,
        "prompt_cache_key": format!("nekos-full-context-bundle:{}", case.attempt_id),
        "prompt_cache_options": {"mode": "explicit"},
        "reasoning": {"effort": effort},
        "text": {"format": {"type": "json_schema", "name": "full_context_audits", "strict": true, "schema": schema}}
    });
    let started = std::time::Instant::now();
    let response = client
        .post(format!("{}/responses", api_base.trim_end_matches('/')))
        .bearer_auth(api_key)
        .json(&body)
        .send()
        .await?;
    let status = response.status();
    let envelope: serde_json::Value = response.json().await?;
    if !status.is_success() {
        return Err(format!("OpenAI API {status}: {}", envelope["error"]["message"]).into());
    }
    let text = envelope["output"]
        .as_array()
        .and_then(|items| {
            items.iter().find_map(|item| {
                item["content"].as_array().and_then(|content| {
                    content.iter().find_map(|part| {
                        (part["type"] == "output_text")
                            .then(|| part["text"].as_str())
                            .flatten()
                    })
                })
            })
        })
        .ok_or("response contained no output_text")?;
    let bundled: BundledAuditResult = serde_json::from_str(text)?;
    let usage = &envelope["usage"];
    Ok(BundleEvalRecord {
        attempt_id: case.attempt_id,
        stored: case.sol,
        bundled,
        input_tokens: usage["input_tokens"].as_u64().unwrap_or(0),
        cached_input_tokens: usage["input_tokens_details"]["cached_tokens"]
            .as_u64()
            .unwrap_or(0),
        output_tokens: usage["output_tokens"].as_u64().unwrap_or(0),
        reasoning_tokens: usage["output_tokens_details"]["reasoning_tokens"]
            .as_u64()
            .unwrap_or(0),
        duration_ms: started.elapsed().as_millis() as u64,
    })
}

fn load_full_context_cases(path: &str) -> Result<Vec<EvalCase>, Box<dyn std::error::Error>> {
    let db =
        rusqlite::Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let mut statement = db.prepare(
        "SELECT ga.id, ga.session_id, ga.request_id, ga.parent_turn_id
         FROM generation_attempts ga
         WHERE (SELECT count(*) FROM generation_stages gs
                WHERE gs.attempt_id = ga.id
                  AND gs.stage IN ('audit_world_state','audit_process_reality',
                    'audit_provenance_authority','audit_stable_character',
                    'audit_behavioral_mode_drift','audit_conditional_performance',
                    'audit_interaction_topology')) = 7
         ORDER BY ga.created_at, ga.id",
    )?;
    let raw_cases = statement
        .query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, Option<String>>(3)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut cases = Vec::with_capacity(raw_cases.len());
    for (attempt_id, session_id, request_id, parent_turn_id) in raw_cases {
        let context = load_context_at(&db, &session_id, parent_turn_id)?;
        let user_input = db.query_row(
            "SELECT user_input FROM turns WHERE session_id = ?1 AND request_id = ?2",
            rusqlite::params![session_id, request_id],
            |row| row.get(0),
        )?;
        let draft_json: String = db.query_row(
            "SELECT output FROM generation_stages
             WHERE attempt_id = ?1 AND stage = 'writer_draft' LIMIT 1",
            [&attempt_id],
            |row| row.get(0),
        )?;
        let draft = serde_json::from_str(&draft_json)?;
        let mut stored = BTreeMap::new();
        let mut audits = db.prepare(
            "SELECT stage, output FROM generation_stages
             WHERE attempt_id = ?1
               AND stage IN ('audit_world_state','audit_process_reality',
                 'audit_provenance_authority','audit_interaction_topology')",
        )?;
        for row in audits.query_map([&attempt_id], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })? {
            let (stage, output) = row?;
            let value: serde_json::Value = serde_json::from_str(&output)?;
            stored.insert(
                stage.trim_start_matches("audit_").to_owned(),
                value["requires_revision"]
                    .as_bool()
                    .ok_or("invalid stored audit label")?,
            );
        }
        let director_decision = load_director_decision(&db, &attempt_id)?;
        cases.push(EvalCase {
            attempt_id,
            context,
            user_input,
            draft,
            sol: stored,
            director_decision,
        });
    }
    Ok(cases)
}

fn summarize_bundles(path: &str) -> Result<(), Box<dyn std::error::Error>> {
    let records = BufReader::new(fs::File::open(path)?)
        .lines()
        .map(|line| Ok(serde_json::from_str::<BundleEvalRecord>(&line?)?))
        .collect::<Result<Vec<_>, Box<dyn std::error::Error>>>()?;
    let mut overall = Counts::default();
    let mut by_audit = BTreeMap::<String, Counts>::new();
    let mut usage = [0_u64; 5];
    for record in &records {
        let fields = [
            ("world_state", &record.bundled.world_state),
            ("process_reality", &record.bundled.process_reality),
            ("provenance_authority", &record.bundled.provenance_authority),
            ("interaction_topology", &record.bundled.interaction_topology),
        ];
        for (name, field) in fields {
            let stored = record.stored[name];
            let bundled = field.outcome == "revise";
            overall.add(stored, bundled);
            by_audit
                .entry(name.into())
                .or_default()
                .add(stored, bundled);
        }
        usage[0] += record.input_tokens;
        usage[1] += record.cached_input_tokens;
        usage[2] += record.output_tokens;
        usage[3] += record.reasoning_tokens;
        usage[4] += record.duration_ms;
    }
    println!("overall\t{}", overall.display());
    for (audit, counts) in by_audit {
        println!("{audit}\t{}", counts.display());
    }
    println!(
        "usage\tinput={} cached={} output={} reasoning={} serial_ms={}",
        usage[0], usage[1], usage[2], usage[3], usage[4]
    );
    Ok(())
}

fn completed_keys(path: &str) -> Result<HashSet<(String, String)>, Box<dyn std::error::Error>> {
    let mut keys = HashSet::new();
    let Ok(file) = fs::File::open(path) else {
        return Ok(keys);
    };
    for line in BufReader::new(file).lines() {
        let record: EvalRecord = serde_json::from_str(&line?)?;
        keys.insert((record.attempt_id, record.audit));
    }
    Ok(keys)
}

fn load_cases(
    path: &str,
    prompts: &PromptConfig,
) -> Result<Vec<EvalCase>, Box<dyn std::error::Error>> {
    let db =
        rusqlite::Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let audit_names = prompts
        .corrector
        .audits
        .iter()
        .map(|audit| format!("audit_{}", audit.name))
        .collect::<Vec<_>>();
    let mut statement = db.prepare(
        "SELECT DISTINCT ga.id, ga.session_id, ga.request_id, ga.parent_turn_id
         FROM generation_attempts ga
         JOIN generation_stages marker ON marker.attempt_id = ga.id
         JOIN generation_stages revision ON revision.attempt_id = ga.id
         WHERE marker.stage = 'audit_world_state'
           AND revision.stage = 'writer_revision'
         ORDER BY ga.created_at, ga.id",
    )?;
    let raw_cases = statement
        .query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, Option<String>>(3)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;

    let mut cases = Vec::with_capacity(raw_cases.len());
    for (attempt_id, session_id, request_id, parent_turn_id) in raw_cases {
        let context = load_context_at(&db, &session_id, parent_turn_id)?;
        let user_input = db.query_row(
            "SELECT user_input FROM turns WHERE session_id = ?1 AND request_id = ?2",
            rusqlite::params![session_id, request_id],
            |row| row.get(0),
        )?;
        let draft_json: String = db.query_row(
            "SELECT output FROM generation_stages
             WHERE attempt_id = ?1 AND stage = 'writer_draft' LIMIT 1",
            [&attempt_id],
            |row| row.get(0),
        )?;
        let draft = serde_json::from_str(&draft_json)?;
        let mut sol = BTreeMap::new();
        let mut audit_statement = db.prepare(
            "SELECT stage, output FROM generation_stages
             WHERE attempt_id = ?1 AND stage LIKE 'audit_%'",
        )?;
        for row in audit_statement.query_map([&attempt_id], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })? {
            let (stage, output) = row?;
            if audit_names.contains(&stage) {
                let value: serde_json::Value = serde_json::from_str(&output)?;
                sol.insert(
                    stage.trim_start_matches("audit_").to_owned(),
                    value["requires_revision"]
                        .as_bool()
                        .ok_or("invalid SOL audit label")?,
                );
            }
        }
        if sol.len() != prompts.corrector.audits.len() {
            return Err(format!(
                "{} has {} current audit labels, expected {}",
                attempt_id,
                sol.len(),
                prompts.corrector.audits.len()
            )
            .into());
        }
        let director_decision = load_director_decision(&db, &attempt_id)?;
        cases.push(EvalCase {
            attempt_id,
            context,
            user_input,
            draft,
            sol,
            director_decision,
        });
    }
    Ok(cases)
}

fn load_context_at(
    db: &rusqlite::Connection,
    session_id: &str,
    last_turn_id: Option<String>,
) -> Result<ContextDraft, Box<dyn std::error::Error>> {
    let session = db.query_row(
        "SELECT id, player_character, scene_id, parent_session_id,
                parent_session_last_turn_id
         FROM sessions WHERE id = ?1",
        [session_id],
        |row| {
            Ok(Session {
                id: row.get(0)?,
                player_character: row.get(1)?,
                scene_id: row.get(2)?,
                parent_session_id: row.get(3)?,
                parent_session_last_turn_id: row.get(4)?,
                last_turn_id: last_turn_id.clone(),
                context_revision: 0,
            })
        },
    )?;
    let transcript = if let Some(last_turn_id) = &last_turn_id {
        let mut statement = db.prepare(
            "WITH RECURSIVE chain(
                 id, session_id, parent_turn_id, request_id, turn_sequence,
                 user_input, end_time
             ) AS (
                 SELECT id, session_id, parent_turn_id, request_id, turn_sequence,
                        user_input, end_time FROM turns WHERE id = ?1
                 UNION ALL
                 SELECT t.id, t.session_id, t.parent_turn_id, t.request_id,
                        t.turn_sequence, t.user_input, t.end_time
                 FROM turns t JOIN chain c ON c.parent_turn_id = t.id
             )
             SELECT c.id, c.session_id, c.parent_turn_id, c.request_id,
                    c.turn_sequence, c.user_input, c.end_time,
                    n.natural_language_text
             FROM chain c JOIN narrative_outputs n ON n.turn_id = c.id
             ORDER BY c.turn_sequence",
        )?;
        statement
            .query_map([last_turn_id], |row| {
                Ok(TranscriptTurn {
                    turn: ArchivedTurn {
                        id: row.get(0)?,
                        session_id: row.get(1)?,
                        parent_turn_id: row.get(2)?,
                        request_id: row.get(3)?,
                        turn_sequence: row.get::<_, i64>(4)? as u64,
                        user_input: row.get(5)?,
                        end_time: row.get(6)?,
                    },
                    narrative: row.get(7)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?
    } else {
        Vec::new()
    };
    let character_canon = db.query_row(
        "SELECT natural_language_text FROM character_canon WHERE session_id = ?1",
        [session_id],
        |row| row.get(0),
    )?;
    let scene_context = session.scene_id.as_ref().map_or_else(
        || Ok(String::new()),
        |scene_id| {
            db.query_row(
                "SELECT context FROM scenes WHERE id = ?1",
                [scene_id],
                |row| row.get(0),
            )
        },
    )?;
    let current_time = transcript.last().map_or_else(
        || {
            db.query_row(
                "SELECT initial_time FROM sessions WHERE id = ?1",
                [session_id],
                |row| row.get(0),
            )
        },
        |entry| Ok(entry.turn.end_time.clone()),
    )?;
    let director_facts = load_director_facts(db, last_turn_id.as_deref())?;
    Ok(ContextDraft {
        session,
        current_time,
        scene_context,
        transcript,
        character_canon,
        director_facts,
    })
}

fn load_director_facts(
    db: &rusqlite::Connection,
    last_turn_id: Option<&str>,
) -> Result<Vec<DirectorFact>, Box<dyn std::error::Error>> {
    let Some(last_turn_id) = last_turn_id else {
        return Ok(Vec::new());
    };
    let mut statement = db.prepare(
        "WITH RECURSIVE chain(id, parent_turn_id, turn_sequence) AS (
             SELECT id, parent_turn_id, turn_sequence FROM turns WHERE id = ?1
             UNION ALL
             SELECT t.id, t.parent_turn_id, t.turn_sequence
             FROM turns t JOIN chain c ON c.parent_turn_id = t.id
         )
         SELECT d.id, d.linked_turn_id, d.result_json, d.selected_fact
         FROM chain c JOIN director_decisions d ON d.linked_turn_id = c.id
         WHERE d.selected_fact IS NOT NULL
           AND d.selected_option_id <> 'no_material_change'
         ORDER BY c.turn_sequence",
    )?;
    let rows = statement
        .query_map([last_turn_id], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    rows.into_iter()
        .map(|(decision_id, turn_id, json, fact)| {
            let result: DirectorResult = serde_json::from_str(&json)?;
            Ok(DirectorFact {
                decision_id,
                turn_id,
                kind: result.kind,
                question: result.question,
                fact,
                visibility: result.visibility,
                known_by: result.known_by,
                reveal_condition: result.reveal_condition,
                social_metadata: result.social_metadata,
            })
        })
        .collect()
}

fn load_director_decision(
    db: &rusqlite::Connection,
    attempt_id: &str,
) -> Result<Option<DirectorDecision>, Box<dyn std::error::Error>> {
    let raw = db
        .query_row(
            "SELECT id, session_id, request_id, attempt_id, linked_turn_id,
                    result_json, raw_roll, selected_option_id, selected_fact
             FROM director_decisions WHERE attempt_id = ?1",
            [attempt_id],
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, Option<String>>(4)?,
                    row.get::<_, String>(5)?,
                    row.get::<_, Option<i64>>(6)?,
                    row.get::<_, Option<String>>(7)?,
                    row.get::<_, Option<String>>(8)?,
                ))
            },
        )
        .optional()?;
    raw.map(|row| {
        Ok(DirectorDecision {
            id: row.0,
            session_id: row.1,
            request_id: row.2,
            attempt_id: row.3,
            linked_turn_id: row.4,
            result: serde_json::from_str(&row.5)?,
            raw_roll: row.6.map(|value| value as u32),
            selected_option_id: row.7,
            selected_fact: row.8,
        })
    })
    .transpose()
}

fn summarize(path: &str) -> Result<(), Box<dyn std::error::Error>> {
    let file = fs::File::open(path)?;
    let records = BufReader::new(file)
        .lines()
        .map(|line| Ok(serde_json::from_str::<EvalRecord>(&line?)?))
        .collect::<Result<Vec<_>, Box<dyn std::error::Error>>>()?;
    let mut overall = Counts::default();
    let mut by_audit = BTreeMap::<String, Counts>::new();
    for record in &records {
        overall.add(record.sol_requires_revision, record.terra_requires_revision);
        by_audit
            .entry(record.audit.clone())
            .or_default()
            .add(record.sol_requires_revision, record.terra_requires_revision);
    }
    println!("overall\t{}", overall.display());
    for (audit, counts) in by_audit {
        println!("{audit}\t{}", counts.display());
    }
    Ok(())
}

#[derive(Debug, Clone, Copy, Default)]
struct Counts {
    both_revise: usize,
    sol_only: usize,
    terra_only: usize,
    both_pass: usize,
}

impl Counts {
    fn add(&mut self, sol: bool, terra: bool) {
        match (sol, terra) {
            (true, true) => self.both_revise += 1,
            (true, false) => self.sol_only += 1,
            (false, true) => self.terra_only += 1,
            (false, false) => self.both_pass += 1,
        }
    }

    fn display(self) -> String {
        let n = self.both_revise + self.sol_only + self.terra_only + self.both_pass;
        let agreement = (self.both_revise + self.both_pass) as f64 / n as f64;
        let sol_positive = (self.both_revise + self.sol_only) as f64 / n as f64;
        let terra_positive = (self.both_revise + self.terra_only) as f64 / n as f64;
        let expected =
            sol_positive * terra_positive + (1.0 - sol_positive) * (1.0 - terra_positive);
        let kappa = if expected == 1.0 {
            1.0
        } else {
            (agreement - expected) / (1.0 - expected)
        };
        format!(
            "n={n} agree={agreement:.4} kappa={kappa:.4} both_revise={} sol_only={} terra_only={} both_pass={}",
            self.both_revise, self.sol_only, self.terra_only, self.both_pass
        )
    }
}
