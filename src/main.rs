mod cli;

#[tokio::main]
async fn main() -> nekos::Result<std::process::ExitCode> {
    Box::pin(cli::run()).await
}
