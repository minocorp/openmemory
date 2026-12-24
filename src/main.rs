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
    #[command(about = "Bring the memory back from its newest copy")]
    Restore {
        #[arg(long, help = "Bring back the copy of this day, like 2026-12-20")]
        day: Option<jiff::civil::Date>,
    },
    #[command(hide = true)]
    Health,
}

#[tokio::main(worker_threads = 2)]
async fn main() -> anyhow::Result<()> {
    let config = Config::load()?;
    match Cli::parse().command {
        Command::Restore { day } => {
            println!("{}", openmemory::restore(&config, day).await?);
            Ok(())
        }
        Command::Health => openmemory::healthy(&config),
        Command::Serve => {
            let filter = EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "info,object_store=warn".into());
            tracing_subscriber::fmt().with_env_filter(filter).init();
            openmemory::serve(App::open(config)?).await
        }
    }
}
