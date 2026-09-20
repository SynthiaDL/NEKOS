//! Isolated live Director experiment; input database must be a disposable backup.
use nekos::{
    codex_app_server::CodexAppServerClient,
    model_client::{CorrectorClient, CorrectorScope, ModelMetrics, ModelOutput},
    model_input::{anchored_transcript_input, context_cache_prefix, corrector_candidate_input},
    prompt_config::PromptConfig,
    runtime_types::{DirectorPlan, GenerationAttempt, SocialBeat, TurnDraft, Usage},
    storage::Storage,
};
use sha2::{Digest, Sha256};
use std::{collections::HashSet, env, path::Path};
use tokio_rusqlite::rusqlite::Connection;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let database = env::args()
        .nth(1)
        .expect("disposable database backup path required");
    assert!(
        !Path::new(&database)
            .canonicalize()?
            .ends_with(".nekos/nekos.sqlite3")
    );
    let prompts = PromptConfig::load(Path::new("prompts.toml"))?;
    let prompt_path = env::var("NEKOS_PROBE_PROMPT").unwrap_or_else(|_| {
        "prompts/archive/director/director-character-strategy-experiment.md".into()
    });
    let cases = env::var("NEKOS_PROBE_CASES").unwrap_or_else(|_| "27,28,42,36,48".into());
    let sequences = cases
        .split(',')
        .map(str::parse::<u64>)
        .collect::<Result<Vec<_>, _>>()?;
    let repeats = env::var("NEKOS_PROBE_REPEATS")
        .unwrap_or_else(|_| "1".into())
        .parse::<usize>()?;
    let label = env::var("NEKOS_PROBE_LABEL").unwrap_or_else(|_| "v5".into());
    let rate_candidates = env::var("NEKOS_PROBE_RATE").as_deref() == Ok("1");
    let foci: Option<serde_json::Value> = env::var("NEKOS_PROBE_FOCI")
        .ok()
        .map(|path| -> Result<_, Box<dyn std::error::Error>> {
            Ok(serde_json::from_str(&std::fs::read_to_string(path)?)?)
        })
        .transpose()?;
    let provider = env::var("NEKOS_PROBE_PROVIDER").unwrap_or_else(|_| "sol".into());
    assert!(provider == "sol" || provider == "gemini");
    let gemini_model = env::var("NEKOS_PROBE_MODEL").unwrap_or_else(|_| "gemini-3.8-flash".into());
    let mut api_key = String::new();
    if provider == "gemini" {
        eprintln!("Enter temporary Gemini key on stdin (disable terminal echo first):");
        std::io::stdin().read_line(&mut api_key)?;
        api_key = api_key.trim().to_owned();
        assert!(!api_key.is_empty());
    }
    let base_mode = env::var("NEKOS_PROBE_BASE").unwrap_or_else(|_| "production".into());
    let base_instructions = if base_mode == "shared_only" {
        format!(
            "{}\n\n{}",
            std::fs::read_to_string("prompts/nekopara-shared-guide-post-vol4-gpt-lite.md")?,
            std::fs::read_to_string(
                "prompts/archive/director/director-character-probe-contract.md"
            )?
        )
    } else {
        assert_eq!(base_mode, "production");
        prompts.director.instructions.clone()
    };
    let instructions = format!(
        "{}\n\n{}",
        base_instructions,
        std::fs::read_to_string(&prompt_path)?
    );
    let storage = Storage::open(&database).await?;
    let original = storage
        .load_context("01a0b313-52aa-7be0-bb5a-8907e2addc07")
        .await?;
    let db = Connection::open(&database)?;
    let client = CodexAppServerClient::new(
        storage.clone(),
        "codex".into(),
        "gpt-5.6-sol".into(),
        "medium".into(),
        prompts.corrector.instructions,
        instructions.clone(),
    )?;
    for (replicate, sequence) in (1..=repeats).flat_map(|r| sequences.iter().map(move |s| (r, *s)))
    {
        let entry = original
            .transcript
            .iter()
            .find(|e| e.turn.turn_sequence == sequence)
            .unwrap();
        let raw: String = db.query_row(
            "SELECT g.output FROM generation_stages g JOIN generation_attempts a ON a.id=g.attempt_id WHERE a.linked_turn_id=?1 AND g.stage='writer_draft' ORDER BY a.created_at DESC LIMIT 1",
            [&entry.turn.id], |r| r.get(0))?;
        let draft: TurnDraft = serde_json::from_str(&raw)?;
        let mut context = original.clone();
        context
            .transcript
            .retain(|e| e.turn.turn_sequence < sequence);
        let ids: HashSet<_> = context
            .transcript
            .iter()
            .map(|e| e.turn.id.clone())
            .collect();
        context.director_facts.retain(|f| ids.contains(&f.turn_id));
        context.current_time = context.transcript.last().unwrap().turn.end_time.clone();
        let session = storage
            .create_session(&context.current_time, "", "嘉祥")
            .await?;
        let attempt = uuid::Uuid::now_v7().to_string();
        storage
            .start_attempt(GenerationAttempt {
                id: attempt.clone(),
                session_id: session.id.clone(),
                request_id: attempt.clone(),
                parent_turn_id: None,
                status: "running".into(),
                error: None,
            })
            .await?;
        let scope = CorrectorScope {
            session_id: session.id,
            attempt_id: attempt.clone(),
            request_id: attempt.clone(),
            lane: "director:strategy_probe".into(),
            parent_turn_id: None,
            context_revision: 0,
            config_fingerprint: format!("strategy-probe-{label}"),
            full_context: true,
            authoritative_turn_ids: context
                .transcript
                .iter()
                .map(|e| e.turn.id.clone())
                .collect(),
            developer_instructions: "执行人物行动策略重选实验。".into(),
        };
        eprintln!(
            "Testing {label} replicate {replicate} turn {sequence} ({})",
            entry.turn.id
        );
        let fixed_focus = foci.as_ref().map(|f| {
            f[sequence.to_string()]
                .as_str()
                .expect("missing fixed focus for requested sequence")
        });
        let mut task = match fixed_focus {
            Some(focus) => format!(
                "只输出本实验的 social 评估；pending 上限每人 2。\n\n## 固定重选范围\n{focus}"
            ),
            None => "只输出本实验的 social 评估；pending 上限每人 2。".into(),
        };
        let (rating_pool, rating_sources) = if rate_candidates {
            let mut pools = Vec::new();
            for path in [
                "analysis/director-candidates-sol-v6.jsonl",
                "analysis/director-candidates-gemini-v6.jsonl",
            ] {
                let row = std::fs::read_to_string(path)?
                    .lines()
                    .map(serde_json::from_str::<serde_json::Value>)
                    .collect::<Result<Vec<_>, _>>()?
                    .into_iter()
                    .find(|r| {
                        r["sequence"].as_u64() == Some(sequence)
                            && r["replicate"].as_u64() == Some(1)
                    })
                    .expect("missing candidate source");
                pools.push(
                    serde_json::from_value::<DirectorPlan>(row["plan"].clone())?
                        .social
                        .candidates,
                );
            }
            let mut pool = Vec::new();
            let mut sources = Vec::new();
            // Same interleaving for both raters; author and self-justification never sent.
            for (source, index) in [(0, 1), (1, 2), (0, 0), (1, 1), (0, 3), (1, 3), (0, 2)] {
                let mut beat = pools[source][index].clone();
                let id = format!("c{}", pool.len() + 1);
                sources.push(serde_json::json!({"id":id,"provider":if source==0 {"sol"} else {"gemini"},"source_id":beat.id}));
                beat.id = id;
                beat.character_basis.clear();
                beat.novelty = nekos::runtime_types::SocialNovelty::Everyday;
                pool.push(beat);
            }
            let len = pool.len();
            pool.rotate_left(sequence as usize % len);
            task.push_str(&format!(
                "\n\n## 待分类候选（仅为提议，不是已提交事实）\n{}",
                serde_json::to_string(&pool)?
            ));
            (pool, sources)
        } else {
            (Vec::<SocialBeat>::new(), Vec::new())
        };
        let output = if provider == "gemini" {
            let body = format!(
                "[NEKOS_ATTEMPT request={} attempt={} lane={} parent=none revision=0]\nAuthoritative canonical turn ids: {}\n\n{}\n\n{}\n\n{}\n\n{}",
                scope.request_id,
                scope.attempt_id,
                scope.lane,
                scope.authoritative_turn_ids.join(", "),
                context_cache_prefix(&context),
                anchored_transcript_input(&context, context.transcript.len()),
                corrector_candidate_input(&context, &entry.turn.user_input, &draft),
                task
            );
            gemini_probe(
                &api_key,
                &gemini_model,
                &format!("{}\n\n{}", instructions, scope.developer_instructions),
                &body,
            )
            .await?
        } else {
            client
                .direct_scoped(
                    scope,
                    &context_cache_prefix(&context),
                    &anchored_transcript_input(&context, context.transcript.len()),
                    &corrector_candidate_input(&context, &entry.turn.user_input, &draft),
                    &task,
                    "probe",
                )
                .await?
        };
        let validation_error = output.value.validate(10, 3).err().map(|e| e.to_string());
        let mut rating_issues = Vec::new();
        let mut ratings = Vec::new();
        if rate_candidates {
            if output.value.social.candidates.len() != rating_pool.len() {
                rating_issues.push("candidate count changed".to_owned());
            }
            for expected in &rating_pool {
                let matches: Vec<_> = output
                    .value
                    .social
                    .candidates
                    .iter()
                    .filter(|b| b.id == expected.id)
                    .collect();
                if matches.len() != 1 {
                    rating_issues.push(format!("missing or duplicate {}", expected.id));
                    continue;
                }
                let beat = matches[0];
                let mut stripped = beat.clone();
                stripped.character_basis.clear();
                if &stripped != expected {
                    rating_issues.push(format!("candidate rewritten: {}", beat.id));
                }
                let tier = beat
                    .character_basis
                    .first()
                    .map(String::as_str)
                    .unwrap_or("");
                let weight = match tier {
                    "tier=very_low" => 1,
                    "tier=low" => 2,
                    "tier=medium" => 4,
                    "tier=high" => 8,
                    "tier=very_high" => 16,
                    "tier=reject" | "tier=duplicate" => 0,
                    _ => {
                        rating_issues.push(format!("invalid tier for {}: {}", beat.id, tier));
                        0
                    }
                };
                ratings.push(serde_json::json!({"id":beat.id,"tier":tier,"weight":weight}));
            }
            let total: u64 = ratings.iter().map(|r| r["weight"].as_u64().unwrap()).sum();
            for rating in &mut ratings {
                rating["normalized_probability"] = if total > 0 {
                    serde_json::json!(rating["weight"].as_u64().unwrap() as f64 / total as f64)
                } else {
                    serde_json::Value::Null
                };
            }
        }
        let known_threads: HashSet<_> = context
            .director_facts
            .iter()
            .filter_map(|f| f.social_metadata.as_ref())
            .filter_map(|m| m.selected_beat.as_ref())
            .map(|b| b.thread_id.as_str())
            .filter(|id| !id.is_empty())
            .collect();
        let reference_issues: Vec<_> = output
            .value
            .social
            .observed_beat
            .as_ref()
            .into_iter()
            .chain(&output.value.social.candidates)
            .filter(|b| !b.thread_id.is_empty() && !known_threads.contains(b.thread_id.as_str()))
            .map(|b| {
                format!(
                    "candidate {} references unknown historical thread {}",
                    b.id, b.thread_id
                )
            })
            .collect();
        println!(
            "{}",
            serde_json::json!({"label": label, "replicate": replicate, "prompt_path": prompt_path, "base_mode": base_mode,
            "provider": provider, "model": if provider == "gemini" { &gemini_model } else { "gpt-5.6-sol" },
            "fixed_focus": fixed_focus,
            "rating_sources": rating_sources, "ratings": ratings, "rating_issues": rating_issues,
            "instructions_sha256": format!("{:x}", Sha256::digest(instructions.as_bytes())),
            "reference_issues": reference_issues,
            "validation_error": validation_error,
            "sequence": sequence, "source_turn": entry.turn.id,
            "plan": output.value, "usage": output.usage, "duration_ms": output.metrics.duration_ms,
            "continuation": output.continuation})
        );
        storage
            .fail_attempt(&attempt, "isolated experiment; no gameplay committed")
            .await?;
    }
    Ok(())
}

// Experimental adapter: no cache, tools, gameplay commits, or automatic retries.
async fn gemini_probe(
    key: &str,
    model: &str,
    instructions: &str,
    input: &str,
) -> Result<ModelOutput<DirectorPlan>, Box<dyn std::error::Error>> {
    use serde_json::{Value, json};
    fn normalize(value: &mut Value) {
        match value {
            Value::Object(o) => {
                o.remove("$schema");
                if let Some(v) = o.remove("oneOf") {
                    o.insert("anyOf".into(), v);
                }
                for child in o.values_mut() {
                    normalize(child);
                }
                if o.get("type").and_then(Value::as_str) == Some("object") {
                    o.insert("additionalProperties".into(), json!(false));
                    if let Some(p) = o.get("properties").and_then(Value::as_object) {
                        let required = p.keys().cloned().collect::<Vec<_>>();
                        o.insert("required".into(), json!(required));
                    }
                }
            }
            Value::Array(a) => {
                for child in a {
                    normalize(child);
                }
            }
            _ => {}
        }
    }
    let mut schema = serde_json::to_value(schemars::schema_for!(DirectorPlan))?;
    normalize(&mut schema);
    let body = json!({
        "systemInstruction": {"parts": [{"text": instructions}]},
        "contents": [{"role": "user", "parts": [{"text": input}]}],
        "generationConfig": {"responseMimeType": "application/json", "responseJsonSchema": schema,
            "thinkingConfig": {"includeThoughts": false}}
    });
    let start = std::time::Instant::now();
    let mut builder = reqwest::Client::builder().timeout(std::time::Duration::from_secs(180));
    if let Ok(bind) = env::var("NEKOS_GEMINI_BIND_ADDRESS") {
        if !bind.trim().is_empty() {
            builder = builder.local_address(bind.trim().parse::<std::net::IpAddr>()?);
        }
    }
    let response = builder
        .build()?
        .post(format!(
            "https://generativelanguage.googleapis.com/v1beta/models/{model}:generateContent"
        ))
        .header("x-goog-api-key", key)
        .json(&body)
        .send()
        .await?;
    let status = response.status();
    let raw: Value = response.json().await?;
    if !status.is_success() {
        return Err(format!(
            "Gemini HTTP {status}: {}",
            raw.to_string().replace(key, "[REDACTED]")
        )
        .into());
    }
    let candidate = &raw["candidates"][0];
    if candidate["finishReason"].as_str() != Some("STOP") {
        return Err(format!(
            "Gemini non-STOP response: {}",
            raw.to_string().replace(key, "[REDACTED]")
        )
        .into());
    }
    let text = candidate["content"]["parts"]
        .as_array()
        .ok_or("missing content")?
        .iter()
        .filter(|p| p["thought"].as_bool() != Some(true))
        .filter_map(|p| p["text"].as_str())
        .collect::<Vec<_>>()
        .join("");
    let u = &raw["usageMetadata"];
    let n = |field: &str| u[field].as_u64().unwrap_or(0);
    Ok(ModelOutput {
        value: serde_json::from_str(&text)?,
        usage: Usage {
            input_tokens: n("promptTokenCount"),
            cached_input_tokens: n("cachedContentTokenCount"),
            cache_write_input_tokens: 0,
            visible_output_tokens: n("candidatesTokenCount"),
            reasoning_tokens: n("thoughtsTokenCount"),
            output_tokens: n("candidatesTokenCount") + n("thoughtsTokenCount"),
            total_tokens: n("totalTokenCount"),
        },
        metrics: ModelMetrics {
            duration_ms: start.elapsed().as_millis() as u64,
            request_attempts: 1,
            retry_wait_ms: 0,
        },
        response: None,
        continuation: None,
    })
}
