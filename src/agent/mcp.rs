use std::sync::Arc;

use axum::http::request::Parts;
use rmcp::model::{
    CallToolRequestParams, CallToolResponse, CallToolResult, ContentBlock, Implementation,
    ListToolsResult, PaginatedRequestParams, ServerCapabilities, ServerConfig,
};
use rmcp::service::RequestContext;
use rmcp::transport::streamable_http_server::session::never::NeverSessionManager;
use rmcp::transport::streamable_http_server::{StreamableHttpServerConfig, StreamableHttpService};
use rmcp::{ErrorData, RoleServer, ServerHandler};

use crate::agent::saving::REFUSED;
use crate::agent::words::{INSTRUCTIONS, tools};
use crate::agent::{Agents, Caller};

#[derive(Clone)]
pub(crate) struct Endpoint(Agents);

pub(crate) type McpService = StreamableHttpService<Endpoint, NeverSessionManager>;

// Every request signs in again, so that removing a connection takes effect at once.
pub(crate) fn service(agents: Agents, hosts: Vec<String>, origin: String) -> McpService {
    StreamableHttpService::new(
        move || Ok(Endpoint(agents.clone())),
        Arc::new(NeverSessionManager::default()),
        StreamableHttpServerConfig::default()
            .with_legacy_session_mode(false)
            .with_json_response(true)
            .with_allowed_hosts(hosts)
            .with_allowed_origins([origin])
            .enforce_origin_validation(),
    )
}

impl ServerHandler for Endpoint {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::new("openmemory", env!("CARGO_PKG_VERSION")))
            .with_instructions(INSTRUCTIONS)
    }

    fn list_tools(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> impl Future<Output = Result<ListToolsResult, ErrorData>> {
        std::future::ready(Ok(ListToolsResult::with_all_items(tools())))
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, ErrorData> {
        let caller = context
            .extensions
            .get::<Parts>()
            .and_then(|parts| parts.extensions.get::<Caller>())
            .cloned()
            .ok_or_else(|| ErrorData::internal_error("the request is not signed in", None))?;
        let agents = self.0.clone();
        let name = request.name.to_string();
        let done = tokio::task::spawn_blocking(move || {
            agents.call(
                &caller,
                &request.name,
                &request.arguments.unwrap_or_default(),
            )
        })
        .await;
        let result = match done {
            Ok(Ok(Some(text))) if text.starts_with(REFUSED) => {
                CallToolResult::error(vec![ContentBlock::text(text)])
            }
            Ok(Ok(Some(text))) => CallToolResult::success(vec![ContentBlock::text(text)]),
            Ok(Ok(None)) => {
                let message = format!("there is no tool {name}");
                return Err(ErrorData::invalid_params(message, None));
            }
            Ok(Err(error)) => failed(&error),
            Err(error) => failed(&error),
        };
        Ok(CallToolResponse::Complete(result))
    }
}

fn failed(error: &dyn std::error::Error) -> CallToolResult {
    tracing::error!(%error, "tool call failed");
    CallToolResult::error(vec![ContentBlock::text(format!(
        "{REFUSED}: the memory failed ({error}). Tell the user."
    ))])
}
