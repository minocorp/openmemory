use std::io::{Read, Write};
use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr, TcpStream};
use std::time::Duration;

use anyhow::Context;
use axum::body::Body;
use axum::extract::{Request, State};
use axum::http::header::AUTHORIZATION;
use axum::http::{HeaderMap, StatusCode};
use axum::middleware::from_fn_with_state;
use axum::response::{IntoResponse, Response};
use axum::routing::{any, get, post};
use axum::{Json, Router};
use tokio::net::TcpListener;
use tokio::signal::unix::{SignalKind, signal};
use tokio::sync::oneshot;
use tower_http::compression::CompressionLayer;
use tower_http::compression::predicate::{DefaultPredicate, NotForContentType, Predicate};
use tower_http::timeout::TimeoutLayer;

use crate::access;
use crate::agent::{self, Caller, Event};
use crate::app::App;
use crate::config::Config;
use crate::copies;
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
    let signed_in = from_fn_with_state(app.clone(), access::browsers::keep_signed_in);
    let pages = web::router()
        .merge(access::pages())
        .layer(signed_in.clone())
        .layer(same_origin.clone());
    let uploads = web::uploads().layer(signed_in).layer(same_origin);
    let compression = CompressionLayer::new().compress_when(
        DefaultPredicate::new().and(NotForContentType::const_new("application/zip")),
    );
    Router::new()
        .merge(pages)
        .merge(access::endpoints())
        .route("/mcp", any(mcp))
        .route("/hook", post(hook))
        .route("/healthz", get(health))
        .layer(TimeoutLayer::with_status_code(
            StatusCode::REQUEST_TIMEOUT,
            REQUEST_TIMEOUT,
        ))
        // A large upload over a slow line takes longer than any other request may.
        .merge(uploads)
        .layer(from_fn_with_state(app.clone(), access::limits::enforce))
        .layer(from_fn_with_state(app.clone(), access::headers::apply))
        .layer(compression)
        .with_state(app)
}

async fn hook(
    State(app): State<App>,
    headers: HeaderMap,
    caller: Result<Caller, Response>,
    Json(event): Json<Event>,
) -> Result<Response, Failure> {
    let caller = match caller {
        Ok(caller) => caller,
        // The hook can only tell its agent what comes with a success.
        Err(refused)
            if refused.status() == StatusCode::UNAUTHORIZED
                && headers.contains_key(AUTHORIZATION) =>
        {
            return Ok(event.refused().into_response());
        }
        Err(refused) => return Ok(refused),
    };
    let answer = app
        .run(move |app| app.agents().hook(&caller, &event))
        .await?;
    Ok(answer.into_response())
}

async fn health(State(app): State<App>) -> Result<Response, Failure> {
    app.run(|app| app.db().read().query_row("SELECT 1", [], |_| Ok(())))
        .await?;
    // Failing copies are told, but they are no reason to restart the server.
    let body = match copies::warning(app.config()) {
        Some(warning) => format!("ok\n{warning}"),
        None => "ok".to_owned(),
    };
    Ok(Response::new(Body::from(body)))
}

// The image has no shell, so the program asks itself.
pub fn healthy(config: &Config) -> anyhow::Result<()> {
    let address = local(config.listen);
    let well = answers(address, Duration::from_secs(3))
        .with_context(|| format!("nothing answers on {address}"))?;
    anyhow::ensure!(well, "it does not answer well");
    Ok(())
}

// Where this machine reaches what listens on `listen`.
pub(crate) fn local(mut listen: SocketAddr) -> SocketAddr {
    if listen.ip().is_unspecified() {
        listen.set_ip(if listen.is_ipv4() {
            Ipv4Addr::LOCALHOST.into()
        } else {
            Ipv6Addr::LOCALHOST.into()
        });
    }
    listen
}

pub(crate) fn answers(address: SocketAddr, limit: Duration) -> std::io::Result<bool> {
    let mut server = TcpStream::connect_timeout(&address, limit)?;
    server.set_read_timeout(Some(limit))?;
    server.write_all(b"GET /healthz HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")?;
    let mut answer = String::new();
    server.read_to_string(&mut answer)?;
    // The second line of the answer, if any, is a warning and not ill health.
    Ok(answer.starts_with("HTTP/1.1 200") && answer.contains("\r\n\r\nok"))
}

pub async fn serve(app: App) -> anyhow::Result<()> {
    let listen = app.config().listen;
    let listener = TcpListener::bind(listen)
        .await
        .with_context(|| format!("listen on {listen}"))?;
    let mut stop = signal(SignalKind::terminate()).context("wait for the stop signal")?;
    let place = copies::Place::configured(app.config())?;
    let (stopping, stopped) = oneshot::channel();
    let copies = tokio::spawn(copies::run(app.clone(), place, stopped));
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
        .context("serve")?;
    let _ = stopping.send(());
    copies.await.context("finish the copies")
}
