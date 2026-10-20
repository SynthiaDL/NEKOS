mod cli;

#[tokio::main]
async fn main() -> nekos::Result<()> {
    cli::run().await
}
