//! Explicit single-candidate replay using production expression request/validation.
use clap::Parser;
use std::path::PathBuf;
#[derive(Parser)]
struct Args {
    #[arg(long)]
    context: PathBuf,
    #[arg(long)]
    narrative: PathBuf,
    #[arg(long)]
    input: String,
    #[arg(long)]
    task: String,
    #[arg(long)]
    world: Option<PathBuf>,
    #[arg(long)]
    output: PathBuf,
}
#[tokio::main]
async fn main() -> nekos::Result<()> {
    let args = Args::parse();
    let runtime = nekos_tools::runtime_configuration()?;
    nekos_tools::init_logging(&runtime)?;
    let task = runtime
        .review()
        .expression_tasks
        .iter()
        .find(|t| t.id == args.task && t.enabled)
        .ok_or_else(|| {
            nekos::config::Error::InvalidConfiguration(format!(
                "unknown or disabled expression task {}",
                args.task
            ))
        })?;
    let context: nekos::components::context::StoryContext =
        serde_json::from_str(&std::fs::read_to_string(args.context)?)?;
    let narrative = std::fs::read_to_string(args.narrative)?;
    let world = args
        .world
        .map(std::fs::read_to_string)
        .transpose()?
        .unwrap_or_default();
    let attempt = uuid::Uuid::now_v7().to_string();
    let turn =
        nekos::components::context::TurnContext::new(&context, &args.input, &attempt, &attempt);
    let request =
        nekos::components::expression_tasks::prepare_current(task, &turn, &narrative, &world)?;
    let storage = nekos_storage::Storage::open_in_memory().await?;
    let client = runtime
        .prepare_selected_client(nekos::config::StartupClient::ExpressionTask(args.task))?
        .build_structured(&storage)?;
    let output = nekos::components::expression_tasks::client::recognize(
        &client,
        &request.instructions,
        request.context.clone(),
    )
    .await?;
    let recognized = request.accept_raw(&output.value)?;
    std::fs::write(
        args.output,
        serde_json::to_string_pretty(
            &serde_json::json!({"labels":recognized.labels(),"usage":output.usage,"duration_ms":output.metrics.duration_ms,"response":output.value}),
        )?,
    )?;
    Ok(())
}
