mod cli;
mod error;
mod session;
mod startup;
mod web;

fn main() -> nekos::Result<std::process::ExitCode> {
    if std::env::args_os()
        .nth(1)
        .is_some_and(|arg| arg == "mcp" || arg == "post-invocation")
    {
        return Ok(nekos_inference::acp_helper::main_exit_code());
    }
    run()
}

#[tokio::main]
async fn run() -> nekos::Result<std::process::ExitCode> {
    Box::pin(cli::run()).await
}

#[cfg(test)]
#[path = "../../../tests/support/catalog.rs"]
mod catalog_fixture;

#[cfg(test)]
mod tests;
