mod hook;
mod item;
mod mcp;
mod overview;
mod recall;
mod saving;
mod say;
#[cfg(test)]
mod tests;
mod words;

use std::sync::Arc;

use rmcp::model::JsonObject;

use crate::memory::{Memory, Viewer};

pub(crate) use hook::HookEvent;
use hook::Sessions;
pub(crate) use mcp::service;
use say::Speaker;

#[derive(Debug, Clone)]
pub(crate) struct Agents {
    memory: Arc<Memory>,
    sessions: Arc<Sessions>,
}

#[derive(Debug, Clone)]
pub(crate) struct Caller {
    pub(crate) viewer: Viewer,
    pub(crate) agent: String,
}

impl Agents {
    pub(crate) fn new(memory: Arc<Memory>) -> Self {
        Self {
            memory,
            sessions: Arc::default(),
        }
    }

    pub(crate) fn hook(&self, caller: &Caller, event: &HookEvent) -> rusqlite::Result<String> {
        let view = self.memory.view(&caller.viewer)?;
        let speaker = Speaker {
            memory: &self.memory,
            view: &view,
        };
        hook::answer(&speaker, &self.sessions, event)
    }

    fn call(
        &self,
        caller: &Caller,
        tool: &str,
        arguments: &JsonObject,
    ) -> rusqlite::Result<Option<String>> {
        let write = |work: &dyn Fn(&mut crate::memory::Writing<'_>) -> rusqlite::Result<String>| {
            self.memory
                .write(&caller.viewer, &caller.agent, |writing| work(writing))
        };
        let answer = match tool {
            words::REMEMBER => write(&|writing| saving::remember(writing, arguments.get("lines")))?,
            words::FORGET => {
                write(&|writing| saving::forget(writing, &item::line_ids(arguments.get("ids"))))?
            }
            words::RECALL => {
                let view = self.memory.view(&caller.viewer)?;
                let speaker = Speaker {
                    memory: &self.memory,
                    view: &view,
                };
                let query = arguments.get("query").and_then(|query| query.as_str());
                recall::recall(&speaker, query.unwrap_or_default())?
            }
            _ => return Ok(None),
        };
        Ok(Some(answer))
    }
}
