//! Paired candidate-count experiment on archived opening inputs; no gameplay writes.
//! Usage: `opening_latency_probe <artifact-directory> <repeats> [concurrency=1]`
use clap::Parser;
#[derive(Parser)]
struct Args {
    directory: PathBuf,
    #[arg(default_value_t = 1)]
    repeats: usize,
    #[arg(default_value_t = 1, value_parser = clap::value_parser!(usize))]
    concurrency: usize,
    #[arg(long)]
    export_only: bool,
    #[arg(long, default_value = "gemini-3.8-flash-low")]
    model: String,
}
use futures::{StreamExt, stream};
use nekos::{
    domain::drama::events::Openings,
    inference::{backends::antigravity::AntigravityTransport, types::StructuredClient},
    prompt_config::PromptConfig,
};
use serde::Deserialize;
use std::{path::PathBuf, time::Instant};

#[derive(Clone, Deserialize)]
struct Case {
    key: String,
    input: serde_json::Value,
}

#[tokio::main]
async fn main() -> nekos::Result<()> {
    dotenvy::dotenv().ok();
    let args = Args::parse();
    let dir = args.directory;
    let repeats = args.repeats;
    let concurrency = args.concurrency;
    if concurrency == 0 {
        return Err(nekos::Error::InvalidPromptConfig(
            "concurrency must be positive".into(),
        ));
    }
    let cases: Vec<Case> =
        serde_json::from_str(&std::fs::read_to_string(dir.join("latency-cases.json"))?)?;
    let prompts = PromptConfig::load(std::path::Path::new("prompts.toml"))?;
    let config = prompts
        .drama_designer
        .ok_or_else(|| nekos::Error::InvalidPromptConfig("drama configuration required".into()))?
        .event_designer;
    std::fs::write(dir.join("latency-instructions.txt"), &config.instructions)?;
    if args.export_only {
        export_requests(&cases, &config, &dir)?;
        return Ok(());
    }
    let model = args.model.as_str();
    let client = AntigravityTransport::new(
        std::env::var("NEKOS_ANTIGRAVITY_BIN").unwrap_or_else(|_| "agy".into()),
        model.into(),
        "low".into(),
    )?;
    let mut jobs = Vec::new();
    for rep in 1..=repeats {
        for (index, case) in cases.iter().enumerate() {
            jobs.push((case.clone(), rep, (index + rep) % 2 == 0));
        }
    }
    // Each block runs its two counts sequentially; default to one block at a time.
    // Alternate AB/BA to balance ordering; wall time excludes waiting for a block slot.
    let results = stream::iter(jobs).map(|(case, rep, one_first)| {
        let (client, config, dir) = (&client, &config, &dir);
        async move {
            for count in if one_first { [1, 5] } else { [5, 1] } {
                let path = dir.join(format!("latency-{}-r{rep}-n{count}.json", case.key));
                if path.exists() { continue; }
                let mut run_config = config.clone();
                run_config.candidate_count = count;
                let request = nekos::components::planning::designer::designer_request(
                    nekos::components::planning::designer::DesignerPhase::Opening, &run_config, case.input.clone())?;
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
                        let constraints = nekos::components::planning::designer::OpeningConstraints::from_payload(
                            nekos::components::planning::designer::DesignerPhase::Opening, &case.input)?;
                        let validation = nekos::components::planning::designer::valid_opening_indices(
                            nekos::components::planning::designer::OpeningMode::Opening, &result.value, &constraints, count);
                        artifact["ok"] = true.into();
                        artifact["count_matches"] = (result.value.candidates.len() == count).into();
                        artifact["valid_indices"] = match validation {
                            Ok(valid) => serde_json::json!(valid),
                            Err(error) => { artifact["validation_error"] = error.to_string().into(); serde_json::json!([]) }
                        };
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

fn export_requests(
    cases: &[Case],
    config: &nekos::domain::drama::events::DesignerConfig,
    dir: &std::path::Path,
) -> nekos::Result<()> {
    for case in cases {
        for count in [1, 5] {
            let mut run_config = config.clone();
            run_config.candidate_count = count;
            let request = nekos::components::planning::designer::designer_request(
                nekos::components::planning::designer::DesignerPhase::Opening,
                &run_config,
                case.input.clone(),
            )?;
            std::fs::write(
                dir.join(format!("request-{}-n{count}.json", case.key)),
                serde_json::to_string_pretty(
                    &serde_json::json!({"name":request.name,"instructions":request.instructions,"input":serde_json::from_str::<serde_json::Value>(&request.input.text())?,"schema":request.schema,"options":request.options}),
                )?,
            )?;
        }
    }
    Ok(())
}
