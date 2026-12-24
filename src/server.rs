use std::net::SocketAddr;
use std::time::Duration;

use anyhow::Context;
use axum::body::Body;
use axum::extract::{Request, State};
use axum::http::StatusCode;
use axum::middleware::from_fn_with_state;
use axum::response::Response;
use axum::routing::{any, get, post};
use axum::{Json, Router};
use tokio::net::TcpListener;
use tokio::signal::unix::{SignalKind, signal};
use tower_http::compression::CompressionLayer;
use tower_http::timeout::TimeoutLayer;

use crate::access;
use crate::agent::{self, Caller, Event};
use crate::app::App;
use crate::failure::Failure;
use crate::web;

const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);

pub fn router(app: App) -> Router {
    let public_url = &app.config().public_url;
    let hosts = ["localhost", "127.0.0.1", "::1", public_url.host()]
        .map(str::to_owned)
        .to_vec();
    let mcp = agent::service(app.agents().clone(), hosts, public_url.origin().to_owned());
    let mcp = move |caller: Caller, mut request: Request| {
        let mcp = mcp.clone();
        async move {
            request.extensions_mut().insert(caller);
            mcp.handle(request).await.map(Body::new)
        }
    };
    let pages = web::router()
        .merge(access::pages())
        .layer(from_fn_with_state(
            app.clone(),
            access::browsers::keep_signed_in,
        ))
        .layer(from_fn_with_state(app.clone(), web::same_origin));
    Router::new()
        .merge(pages)
        .merge(access::endpoints())
        .route("/mcp", any(mcp))
        .route("/hook", post(hook))
        .route("/healthz", get(health))
        .layer(from_fn_with_state(app.clone(), access::limits::enforce))
        .layer(from_fn_with_state(app.clone(), access::headers::apply))
        .layer(CompressionLayer::new())
        .layer(TimeoutLayer::with_status_code(
            StatusCode::REQUEST_TIMEOUT,
            REQUEST_TIMEOUT,
        ))
        .with_state(app)
}

async fn hook(
    State(app): State<App>,
    caller: Caller,
    Json(event): Json<Event>,
) -> Result<String, Failure> {
    app.run(move |app| app.agents().hook(&caller, &event)).await
}

async fn health(State(app): State<App>) -> Result<Response, Failure> {
    app.run(|app| app.db().read().query_row("SELECT 1", [], |_| Ok(())))
        .await?;
    Ok(Response::new(Body::from("ok")))
}

pub async fn serve(app: App) -> anyhow::Result<()> {
    let listen = app.config().listen;
    let listener = TcpListener::bind(listen)
        .await
        .with_context(|| format!("listen on {listen}"))?;
    let mut stop = signal(SignalKind::terminate()).context("wait for the stop signal")?;
    tracing::info!(%listen, "serving");
    if let Some(link) = app
        .db()
        .write(|tx| access::first_link(app.config(), tx))
        .context("make the first link")?
    {
        tracing::info!("nobody uses this memory yet, open this link to start: {link}");
    }
    let service = router(app).into_make_service_with_connect_info::<SocketAddr>();
    axum::serve(listener, service)
        .with_graceful_shutdown(async move {
            tokio::select! {
                _ = stop.recv() => {}
                _ = tokio::signal::ctrl_c() => {}
            }
        })
        .await
        .context("serve")
}
