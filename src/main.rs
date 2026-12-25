use std::io::Write;
use std::path::PathBuf;

use clap::{Parser, Subcommand};
use openmemory::{App, Config};
use rustix::fs::Mode;
use rustix::process::umask;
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
    #[command(about = "Bring in the Markdown and text files of a folder or a zip file")]
    Import { path: PathBuf },
    #[command(about = "Write everything into one zip file")]
    Export { file: PathBuf },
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
    // Whatever this program makes holds somebody's memory: only its owner gets to read it.
    umask(Mode::RWXG | Mode::RWXO);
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
        Command::Setup => openmemory::setup(config).await,
        Command::Connect { address, code } => openmemory::connect(config, &address, &code),
        Command::Remove => openmemory::remove(config),
        Command::Import { path } => openmemory::import(&App::open(config)?, &path),
        Command::Export { file } => openmemory::export(&App::open(config)?, &file),
        Command::Open { print: false } => openmemory::open_page(&App::open(config)?),
        Command::Open { print: true } => {
            let link = openmemory::sign_in_link(&App::open(config)?)?;
            writeln!(std::io::stdout(), "{link}")?;
            Ok(())
        }
    }
}
