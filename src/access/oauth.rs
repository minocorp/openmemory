mod clients;
mod fetch;
mod grant;
mod issue;
pub(crate) mod redirect;

use axum::extract::State;
use axum::http::StatusCode;
use axum::http::header::PRAGMA;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde_json::{Value, json};

use crate::app::App;
use crate::failure::Failure;

pub(crate) use clients::{Client, registered, resolve};
pub(crate) use fetch::Fetcher;
pub(crate) use issue::issue_code;

pub(super) fn remove_expired(db: &rusqlite::Connection) -> rusqlite::Result<()> {
    issue::remove_expired(db)?;
    clients::remove_unused(db)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Code {
    InvalidRequest,
    InvalidClient,
    InvalidGrant,
    UnsupportedGrantType,
    InvalidTarget,
    InvalidRedirectUri,
    InvalidClientMetadata,
    AccessDenied,
    TemporarilyUnavailable,
    ServerError,
}

impl Code {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::InvalidRequest => "invalid_request",
            Self::InvalidClient => "invalid_client",
            Self::InvalidGrant => "invalid_grant",
            Self::UnsupportedGrantType => "unsupported_grant_type",
            Self::InvalidTarget => "invalid_target",
            Self::InvalidRedirectUri => "invalid_redirect_uri",
            Self::InvalidClientMetadata => "invalid_client_metadata",
            Self::AccessDenied => "access_denied",
            Self::TemporarilyUnavailable => "temporarily_unavailable",
            Self::ServerError => "server_error",
        }
    }

    fn status(self) -> StatusCode {
        match self {
            Self::InvalidClient => StatusCode::UNAUTHORIZED,
            Self::TemporarilyUnavailable => StatusCode::SERVICE_UNAVAILABLE,
            Self::ServerError => StatusCode::INTERNAL_SERVER_ERROR,
            _ => StatusCode::BAD_REQUEST,
        }
    }
}

impl IntoResponse for Code {
    fn into_response(self) -> Response {
        let body = Json(json!({ "error": self.as_str() }));
        (self.status(), [(PRAGMA, "no-cache")], body).into_response()
    }
}

impl From<Failure> for Code {
    fn from(failure: Failure) -> Self {
        tracing::error!(%failure, "sign-in failed");
        Self::ServerError
    }
}

impl From<rusqlite::Error> for Code {
    fn from(error: rusqlite::Error) -> Self {
        Failure::Database(error).into()
    }
}

pub(crate) fn resource(app: &App) -> String {
    app.config().public_url.join("/mcp")
}

pub(crate) fn router() -> Router<App> {
    Router::new()
        .route(
            "/.well-known/oauth-protected-resource/mcp",
            get(protected_resource),
        )
        .route(
            "/.well-known/oauth-authorization-server",
            get(authorization_server),
        )
        .route("/oauth/register", post(clients::register))
        .route("/oauth/token", post(grant::token))
        .route("/oauth/revoke", post(grant::revoke))
}

async fn protected_resource(State(app): State<App>) -> Json<Value> {
    Json(json!({
        "resource": resource(&app),
        "authorization_servers": [app.config().public_url.origin()],
        "bearer_methods_supported": ["header"],
    }))
}

async fn authorization_server(State(app): State<App>) -> Json<Value> {
    let url = &app.config().public_url;
    Json(json!({
        "issuer": url.origin(),
        "authorization_endpoint": url.join("/oauth/authorize"),
        "token_endpoint": url.join("/oauth/token"),
        "registration_endpoint": url.join("/oauth/register"),
        "revocation_endpoint": url.join("/oauth/revoke"),
        "response_types_supported": ["code"],
        "grant_types_supported": ["authorization_code", "refresh_token"],
        "code_challenge_methods_supported": ["S256"],
        "token_endpoint_auth_methods_supported": ["none"],
        "revocation_endpoint_auth_methods_supported": ["none"],
        "client_id_metadata_document_supported": true,
        "authorization_response_iss_parameter_supported": true,
    }))
}
