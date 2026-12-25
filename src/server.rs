use std::io::{ErrorKind, Read, Write};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, TcpStream};
use std::time::Duration;

use anyhow::Context;
use axum::body::Body;
use axum::extract::{Request, State};
use axum::http::header::{ACCEPT, AUTHORIZATION};
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::middleware::{from_fn, from_fn_with_state};
use axum::response::{IntoResponse, Response};
use axum::routing::{any, get, post};
use axum::{Json, Router};
use tokio::net::TcpListener;
use tokio::signal::unix::{SignalKind, signal};
use tokio::sync::{oneshot, watch};
use tokio::task::JoinSet;
use tower_http::compression::CompressionLayer;
use tower_http::compression::predicate::{DefaultPredicate, NotForContentType, Predicate};
use tower_http::timeout::TimeoutLayer;

use crate::access;
use crate::agent::{self, Caller, HookEvent};
use crate::app::App;
use crate::config::Config;
use crate::copies;
use crate::failure::Failure;
use crate::web;

const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);
const ANY_ANSWER: HeaderValue = HeaderValue::from_static("application/json, text/event-stream");

pub fn router(app: App) -> Router {
    let public_url = &app.config().public_url;
    let hosts = ["localhost", "127.0.0.1", "::1", public_url.host()]
        .map(str::to_owned)
        .to_vec();
    let mcp = agent::service(app.agents().clone(), hosts, public_url.origin_with_port());
    let mcp = move |caller: Caller, mut request: Request| {
        let mcp = mcp.clone();
        async move {
            request.extensions_mut().insert(caller);
            // The answer is always JSON, so nobody is turned away for not asking for a stream as well.
            request.headers_mut().insert(ACCEPT, ANY_ANSWER);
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
        .fallback(|| async { Failure::NotFound })
        .layer(from_fn(web::refusals))
        .layer(from_fn_with_state(app.clone(), access::limits::enforce))
        .layer(from_fn_with_state(app.clone(), access::headers::apply))
        .layer(compression)
        .with_state(app)
}

pub async fn serve(app: App) -> anyhow::Result<()> {
    let listen = app.config().listen;
    let listeners = listeners(listen).await?;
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
    let (ending, ended) = watch::channel(());
    let mut servers = JoinSet::new();
    for listener in listeners {
        let mut ended = ended.clone();
        let server = axum::serve(listener, service.clone()).with_graceful_shutdown(async move {
            let _ = ended.changed().await;
        });
        servers.spawn(server.into_future());
    }
    tokio::select! {
        _ = stop.recv() => {}
        _ = tokio::signal::ctrl_c() => {}
    }
    let _ = ending.send(());
    while let Some(served) = servers.join_next().await {
        served.context("serve")?.context("serve")?;
    }
    let _ = stopping.send(());
    copies.await.context("finish the copies")
}

async fn hook(
    State(app): State<App>,
    headers: HeaderMap,
    caller: Result<Caller, Response>,
    Json(event): Json<HookEvent>,
) -> Result<Response, Failure> {
    let caller = match caller {
        Ok(caller) => caller,
        // The hook can only tell its agent what comes with a success.
        Err(refused)
            if refused.status() == StatusCode::UNAUTHORIZED
                && headers.contains_key(AUTHORIZATION) =>
        {
            return Ok(event.when_disconnected().into_response());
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
    let address = reachable_here(config.listen);
    let well = answers(address, Duration::from_secs(3))
        .with_context(|| format!("nothing answers on {address}"))?;
    anyhow::ensure!(well, "it does not answer well");
    Ok(())
}

// Where this machine reaches what listens on `listen`.
pub(crate) fn reachable_here(mut listen: SocketAddr) -> SocketAddr {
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

// A browser may ask for localhost on either loopback address, so both have to be ours:
// whoever held the other one would be handed this memory's sign-in links and cookie.
async fn listeners(listen: SocketAddr) -> anyhow::Result<Vec<TcpListener>> {
    let first = bind(listen).await?;
    let other: IpAddr = match listen.ip() {
        IpAddr::V4(Ipv4Addr::LOCALHOST) => Ipv6Addr::LOCALHOST.into(),
        IpAddr::V6(Ipv6Addr::LOCALHOST) => Ipv4Addr::LOCALHOST.into(),
        _ => return Ok(vec![first]),
    };
    let port = first.local_addr().context("ask for the port")?.port();
    Ok(match bind(SocketAddr::new(other, port)).await {
        Ok(second) => vec![first, second],
        Err(error) if taken(&error) => return Err(error),
        // A machine may be without IPv6 or without IPv4.
        Err(_) => vec![first],
    })
}

async fn bind(address: SocketAddr) -> anyhow::Result<TcpListener> {
    TcpListener::bind(address).await.map_err(|error| {
        let what = if error.kind() == ErrorKind::AddrInUse {
            format!(
                "{address} is taken by another program: stop that one, or set OPENMEMORY_LISTEN to another port"
            )
        } else {
            format!("listen on {address}")
        };
        anyhow::Error::new(error).context(what)
    })
}

fn taken(error: &anyhow::Error) -> bool {
    error
        .downcast_ref::<std::io::Error>()
        .is_some_and(|error| error.kind() == ErrorKind::AddrInUse)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_local_address_means_both_loopback_addresses_or_neither() {
        let ours = listeners("127.0.0.1:0".parse().unwrap()).await.unwrap();
        let port = ours[0].local_addr().unwrap().port();
        for address in [format!("127.0.0.1:{port}"), format!("[::1]:{port}")] {
            assert!(TcpStream::connect(address).is_ok());
        }
        let theirs = std::net::TcpListener::bind("[::1]:0").unwrap();
        let port = theirs.local_addr().unwrap().port();
        let refused = listeners(SocketAddr::new(Ipv4Addr::LOCALHOST.into(), port))
            .await
            .unwrap_err();
        assert!(
            refused.to_string().contains("taken by another program"),
            "{refused}"
        );
    }
}
