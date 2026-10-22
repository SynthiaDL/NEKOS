//! Paired candidate-count experiment on archived opening inputs; no gameplay writes.
//! Usage: `opening_latency_probe <artifact-directory> <repeats> [concurrency=1]`
use clap::Parser;
use nekos::config::Error as ConfigError;
#[derive(Parser)]
struct Args {
    directory: PathBuf,
    repeats: usize,
    #[arg(value_parser = clap::value_parser!(usize))]
    concurrency: usize,
    #[arg(long)]
    export_only: bool,
    #[arg(long)]
    model: Option<String>,
}
use futures::{StreamExt, stream};
use nekos::components::planning::drama::events::Openings;
use serde::Deserialize;
use std::{path::PathBuf, time::Instant};

#[derive(Clone, Deserialize)]
#[serde(bound(deserialize = "nekos_tools::designer::DesignerInput<State>: Deserialize<'de>"))]
struct Case<State = nekos_tools::designer::DesignerTask> {
    key: String,
    input: nekos_tools::designer::DesignerInput<State>,
}

fn load_cases(
    path: &std::path::Path,
) -> nekos::Result<Vec<Case<nekos_tools::designer::PhaseChecked>>> {
    let cases: Vec<Case> = serde_json::from_str(&std::fs::read_to_string(path)?)?;
    cases
        .into_iter()
        .map(|case| {
            Ok(Case {
                key: case.key,
                input: case
                    .input
                    .check(nekos_tools::designer::DesignerPhase::Opening)?,
            })
        })
        .collect()
}

#[tokio::main]
async fn main() -> nekos::Result<()> {
    let args = Args::parse();
    let dir = args.directory;
    let repeats = args.repeats;
    let concurrency = args.concurrency;
    if concurrency == 0 {
        return Err(
            ConfigError::InvalidConfiguration("concurrency must be positive".into()).into(),
        );
    }
    let cases = load_cases(&dir.join("latency-cases.json"))?;
    let runtime = nekos_tools::runtime_configuration()?;
    nekos_tools::init_logging(&runtime)?;
    let prompts = &runtime;
    let config = prompts
        .drama_designer()
        .as_ref()
        .ok_or_else(|| ConfigError::InvalidConfiguration("drama configuration required".into()))?
        .event_designer();
    std::fs::write(
        dir.join("latency-instructions.txt"),
        &config.opening.instructions,
    )?;
    if args.export_only {
        export_requests(&cases, config, &dir)?;
        return Ok(());
    }
    let task = nekos::components::planning::PlanningTask::Opening;
    let prepared = if let Some(model) = args.model {
        let mut config =
            runtime.planning().get(&task).cloned().ok_or_else(|| {
                ConfigError::InvalidConfiguration("missing opening client".into())
            })?;
        *config.model_mut() = model;
        nekos::config::prepare_client(config, runtime.llm_backends())?
    } else {
        runtime.prepare_selected_client(nekos::config::StartupClient::Planning(task))?
    };
    let model = prepared.model().clone();
    let client = prepared.build_structured(None)?;
    let mut jobs = Vec::new();
    for rep in 1..=repeats {
        for (index, case) in cases.iter().enumerate() {
            jobs.push((case, rep, (index + rep) % 2 == 0));
        }
    }
    // Each block runs its two counts sequentially; default to one block at a time.
    // Alternate AB/BA to expression_frequency ordering; wall time excludes waiting for a block slot.
    let results = stream::iter(jobs).map(|(case, rep, one_first)| {
        let (client, config, dir, model) = (&client, config, &dir, &model);
        async move {
            for count in if one_first { [1, 5] } else { [5, 1] } {
                let path = dir.join(format!("latency-{}-r{rep}-n{count}.json", case.key));
                if path.exists() { continue; }
                let mut run_config = config.clone();
                run_config.opening.candidate_count = count;
                let request = nekos_tools::designer::designer_request(
                    &run_config, &case.input)?;
                let started = Instant::now();
                let result = tokio::time::timeout(
                    std::time::Duration::from_secs(180), nekos::inference::types::execute_typed::<Openings>(client, request),
                ).await;
                let wall_ms = started.elapsed().as_millis();
                let decoded = match result {
                    Ok(Ok(result)) => Ok(result),
                    Ok(Err(e)) => Err(e.to_string()),
                    Err(e) => Err(e.to_string()),
                };
                let mut artifact = serde_json::json!({"key":case.key,"repeat":rep,
                    "count":count,"one_first":one_first,"wall_ms":wall_ms,"model":model});
                match decoded {
                    Ok(result) => {
                        let constraints = case.input.opening_constraints()?;
                        let validation = nekos::components::planning::designer::valid_opening_indices(
                            nekos::components::planning::designer::OpeningMode::Opening, &result.value, constraints, count);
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
    cases: &[Case<nekos_tools::designer::PhaseChecked>],
    config: &nekos::components::planning::drama::events::CreativePlanningConfig,
    dir: &std::path::Path,
) -> nekos::Result<()> {
    for case in cases {
        for count in [1, 5] {
            let mut run_config = config.clone();
            run_config.opening.candidate_count = count;
            let request = nekos_tools::designer::designer_request(&run_config, &case.input)?;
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
