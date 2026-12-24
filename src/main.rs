use std::path::PathBuf;

use clap::{Parser, Subcommand};
use openmemory::{App, Config};
use tracing_subscriber::EnvFilter;

#[derive(Debug, Parser)]
#[command(
    name = "openmemory",
    version,
    about = "What you tell one AI agent, the next one knows"
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    #[command(about = "Run the memory in this terminal")]
    Serve,
    #[command(about = "Bring in the Markdown and text files of a folder or a zip file")]
    Import { path: PathBuf },
    #[command(about = "Write everything into one zip file")]
    Export { file: PathBuf },
}

#[tokio::main(worker_threads = 2)]
async fn main() -> anyhow::Result<()> {
    let config = Config::load()?;
    match Cli::parse().command {
        Command::Serve => {
            let filter =
                EnvFilter::try_from_default_env().unwrap_or_else(|_| "warn,openmemory=info".into());
            tracing_subscriber::fmt().with_env_filter(filter).init();
            openmemory::serve(App::open(config)?).await
        }
        Command::Import { path } => openmemory::import(&App::open(config)?, &path),
        Command::Export { file } => openmemory::export(&App::open(config)?, &file),
    }
}
