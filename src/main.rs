mod cli;

#[tokio::main]
async fn main() -> nekos::Result<()> {
    Box::pin(cli::run()).await
}
