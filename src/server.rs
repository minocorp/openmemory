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
use tower_http::compression::predicate::{DefaultPredicate, NotForContentType, Predicate};
use tower_http::timeout::TimeoutLayer;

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
    let same_origin = from_fn_with_state(app.clone(), web::same_origin);
    let pages = web::router().layer(same_origin.clone());
    let compression = CompressionLayer::new().compress_when(
        DefaultPredicate::new().and(NotForContentType::const_new("application/zip")),
    );
    Router::new()
        .merge(pages)
        .route("/mcp", any(mcp))
        .route("/hook", post(hook))
        .route("/healthz", get(health))
        .layer(TimeoutLayer::with_status_code(
            StatusCode::REQUEST_TIMEOUT,
            REQUEST_TIMEOUT,
        ))
        // A large upload over a slow line takes longer than any other request may.
        .merge(web::uploads().layer(same_origin))
        .layer(compression)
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
    axum::serve(listener, router(app))
        .with_graceful_shutdown(async move {
            tokio::select! {
                _ = stop.recv() => {}
                _ = tokio::signal::ctrl_c() => {}
            }
        })
        .await
        .context("serve")
}
