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
    #[command(about = "Keep the memory on this machine and connect its agents")]
    Setup,
    #[command(about = "Connect this machine's agents to a memory on another one")]
    Connect { address: String, code: String },
    #[command(about = "Take the service and every agent's entry away; the memory stays")]
    Remove,
}

#[tokio::main(worker_threads = 2)]
async fn main() -> anyhow::Result<()> {
    let config = Config::load()?;
    match Cli::parse().command {
        Command::Serve => {
            let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into());
            tracing_subscriber::fmt().with_env_filter(filter).init();
            openmemory::serve(App::open(config)?).await
        }
        Command::Setup => openmemory::setup(config).await,
        Command::Connect { address, code } => openmemory::connect(config, &address, &code),
        Command::Remove => openmemory::remove(config),
    }
}
