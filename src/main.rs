use std::io::Write;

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
    #[command(about = "Sign in to the memory in your browser")]
    Open {
        #[arg(long, help = "Only print the link")]
        print: bool,
    },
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
            writeln!(
                std::io::stdout(),
                "{}",
                openmemory::restore(&config, day).await?
            )?;
            Ok(())
        }
        Command::Health => openmemory::healthy(&config),
        Command::Serve => {
            let filter =
                EnvFilter::try_from_default_env().unwrap_or_else(|_| "warn,openmemory=info".into());
            tracing_subscriber::fmt().with_env_filter(filter).init();
            openmemory::serve(App::open(config)?).await
        }
        Command::Open { print: false } => openmemory::open_page(&App::open(config)?),
        Command::Open { print: true } => {
            let link = openmemory::sign_in_link(&App::open(config)?)?;
            writeln!(std::io::stdout(), "{link}")?;
            Ok(())
        }
    }
}
