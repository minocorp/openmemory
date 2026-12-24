use std::sync::Arc;

use anyhow::Context;

use crate::access::Access;
use crate::agent::Agents;
use crate::clock;
use crate::config::Config;
use crate::db::{self, Db};
use crate::failure::Failure;
use crate::memory::Memory;

#[derive(Debug, Clone)]
pub struct App(Arc<Parts>);

#[derive(Debug)]
struct Parts {
    config: Config,
    db: Arc<Db>,
    memory: Arc<Memory>,
    agents: Agents,
    access: Access,
}

impl App {
    pub fn open(config: Config) -> anyhow::Result<Self> {
        std::fs::create_dir_all(&config.data)
            .with_context(|| format!("create {}", config.data.display()))?;
        if let Some(name) = config.setting("TZ") {
            clock::use_zone(&name);
        }
        let path = config.database();
        let db = Arc::new(Db::open(&path).with_context(|| format!("open {}", path.display()))?);
        let watch = db::connect(&path).context("open the database again")?;
        let memory =
            Arc::new(Memory::new(Arc::clone(&db), watch).context("build the search index")?);
        Ok(Self(Arc::new(Parts {
            agents: Agents::new(Arc::clone(&memory)),
            access: Access::new(&config),
            config,
            db,
            memory,
        })))
    }

    pub(crate) fn config(&self) -> &Config {
        &self.0.config
    }

    pub(crate) fn db(&self) -> &Db {
        &self.0.db
    }

    pub(crate) fn memory(&self) -> &Memory {
        &self.0.memory
    }

    pub(crate) fn agents(&self) -> &Agents {
        &self.0.agents
    }

    pub(crate) fn access(&self) -> &Access {
        &self.0.access
    }

    // The database answers within milliseconds but blocks its thread meanwhile.
    pub(crate) async fn run<T: Send + 'static, E: Into<Failure> + Send + 'static>(
        &self,
        work: impl FnOnce(&Self) -> Result<T, E> + Send + 'static,
    ) -> Result<T, Failure> {
        let app = self.clone();
        tokio::task::spawn_blocking(move || work(&app))
            .await?
            .map_err(Into::into)
    }
}
