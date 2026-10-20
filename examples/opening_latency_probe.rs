//! Paired candidate-count experiment on archived opening inputs; no gameplay writes.
//! Usage: opening_latency_probe <artifact-directory> <repeats> [concurrency=1]
use futures::{StreamExt, stream};
use nekos::{
    domain::drama::events::Openings,
    inference::{
        backends::antigravity::AntigravityTransport,
        types::{StructuredClient, StructuredRequest},
    },
    prompt_config::PromptConfig,
};
use serde::Deserialize;
use std::{path::PathBuf, time::Instant};

#[derive(Clone, Deserialize)]
struct Case {
    key: String,
    input: serde_json::Value,
    required: Vec<String>,
    counterparts: Vec<String>,
}

#[tokio::main]
async fn main() -> nekos::Result<()> {
    dotenvy::dotenv().ok();
    let mut args = std::env::args().skip(1);
    let dir = PathBuf::from(args.next().expect("artifact directory"));
    let repeats: usize = args.next().expect("repeats").parse().unwrap();
    let concurrency: usize = args.next().map(|s| s.parse().unwrap()).unwrap_or(1);
    assert!(concurrency > 0);
    let cases: Vec<Case> =
        serde_json::from_str(&std::fs::read_to_string(dir.join("latency-cases.json"))?)?;
    let prompts = PromptConfig::load(std::path::Path::new("prompts.toml"))?;
    let mut instructions = prompts.drama_designer.unwrap().event_designer.instructions;
    let old = "通常五个简短事件开头；可以没有可行候选，此时为空。";
    assert!(instructions.contains(old));
    instructions = instructions.replace(
        old,
        "简短事件开头的数量按输入 candidate_count 指定；可以没有可行候选，此时为空。",
    );
    std::fs::write(dir.join("latency-instructions.txt"), &instructions)?;
    let model = "gemini-3.8-flash-low";
    let client = AntigravityTransport::new(
        std::env::var("NEKOS_ANTIGRAVITY_BIN").unwrap_or_else(|_| "agy".into()),
        model.into(),
        "low".into(),
    )?;
    let schema = serde_json::to_value(schemars::schema_for!(Openings))?;
    let mut jobs = Vec::new();
    for rep in 1..=repeats {
        for (index, case) in cases.iter().enumerate() {
            jobs.push((case.clone(), rep, (index + rep) % 2 == 0));
        }
    }
    // Each block runs its two counts sequentially; default to one block at a time.
    // Alternate AB/BA to balance ordering; wall time excludes waiting for a block slot.
    let results = stream::iter(jobs).map(|(case, rep, one_first)| {
        let (client, instructions, schema, dir) = (&client, &instructions, &schema, &dir);
        async move {
            for count in if one_first { [1, 5] } else { [5, 1] } {
                let path = dir.join(format!("latency-{}-r{rep}-n{count}.json", case.key));
                if path.exists() { continue; }
                let mut input = case.input.clone();
                input["candidate_count"] = count.into();
                let request = StructuredRequest {
                    logical_context: None,
                    name: "drama_opening".into(),
                    instructions: instructions.clone(),
                    developer_instructions: String::new(),
                    input: serde_json::to_string(&input)?.into(),
                    schema: schema.clone(),
                    options: nekos::inference::types::CallOptions {
                        thinking_enabled: Some(true),
                        ..Default::default()
                    },
                };
                let started = Instant::now();
                let result = tokio::time::timeout(
                    std::time::Duration::from_secs(180), client.complete(&request),
                ).await;
                let wall_ms = started.elapsed().as_millis() as u64;
                let decoded = match result {
                    Ok(Ok(result)) => request.decode::<Openings>(result).map_err(|e| e.to_string()),
                    Ok(Err(e)) => Err(e.to_string()),
                    Err(e) => Err(e.to_string()),
                };
                let mut artifact = serde_json::json!({"key":case.key,"repeat":rep,
                    "count":count,"one_first":one_first,"wall_ms":wall_ms,"model":model});
                match decoded {
                    Ok(result) => {
                        let foreground: Vec<String> = input["foreground"].as_array().unwrap()
                            .iter().map(|x| x.as_str().unwrap().into()).collect();
                        let mut seen = std::collections::BTreeSet::new();
                        let valid: Vec<_> = result.value.candidates.iter().enumerate()
                            .filter(|(_, c)| seen.insert(c.beginning.trim())
                                && c.validate(&foreground, &case.required)
                                && case.counterparts.iter().all(|a| c.actors.contains(a)))
                            .map(|(i, _)| i).collect();
                        artifact["ok"] = true.into();
                        artifact["count_matches"] = (result.value.candidates.len() == count).into();
                        artifact["valid_indices"] = serde_json::json!(valid);
                        artifact["value"] = serde_json::to_value(result.value)?;
                        artifact["usage"] = serde_json::to_value(result.usage)?;
                        artifact["metrics"] = serde_json::json!({"duration_ms":result.metrics.duration_ms,
                            "request_attempts":result.metrics.request_attempts,"retry_wait_ms":result.metrics.retry_wait_ms});
                    }
                    Err(e) => { artifact["ok"] = false.into(); artifact["error"] = e.into(); }
                }
                std::fs::write(&path, serde_json::to_string_pretty(&artifact)?)?;
                println!("{} n={count} rep={rep} wall_ms={wall_ms} ok={}",case.key,artifact["ok"]);
            }
            Ok::<_, nekos::Error>(())
        }
    }).buffer_unordered(concurrency).collect::<Vec<_>>().await;
    for result in results {
        result?;
    }
    Ok(())
}
