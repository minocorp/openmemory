mod actions;
mod add;
mod assets;
mod changed;
mod editor;
mod erase;
mod first;
mod forgotten;
mod home;
mod import;
mod leaving;
mod lists;
mod long;
mod news;
pub(crate) mod page;
mod pieces;
mod record;
mod rest;
mod search;
mod unsaved;
mod upload;

use axum::Router;
use axum::extract::{Request, State};
use axum::http::Method;
use axum::http::header::{ACCEPT, ORIGIN};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use maud::html;

use crate::access::browsers::Visitor;
use crate::app::App;
use crate::failure::{Failure, Refusal};
use crate::memory::{View, Viewer};
use crate::told::capitalized;
use crate::web::page::{Frame, page};

pub(crate) fn router() -> Router<App> {
    Router::new()
        .route("/", get(home::front))
        .route("/all", get(lists::all))
        .route("/changes", get(lists::changes))
        .route("/s", get(record::show))
        .route("/forgotten", get(forgotten::show))
        .route("/erase", get(erase::ask).post(erase::erase))
        .route("/undo", post(actions::undo))
        .route("/fix", post(actions::fix))
        .route("/end", post(actions::end))
        .route("/rename", post(actions::rename))
        .route("/export", get(leaving::everything))
        .route("/file", get(leaving::file))
        .route("/app.js", get(assets::script))
}

// Apart from the others, because no time limit holds for them.
pub(crate) fn uploads() -> Router<App> {
    Router::new()
        .route("/add", add::add_route())
        .route("/import", import::route())
}

// A browser that is refused gets a page with a way back, a script the sentence alone.
pub(crate) async fn refusals(request: Request, next: Next) -> Response {
    let browser = request
        .headers()
        .get(ACCEPT)
        .and_then(|accept| accept.to_str().ok())
        .is_some_and(|accept| accept.contains("text/html"));
    let reply = next.run(request).await;
    match reply.extensions().get::<Refusal>() {
        Some(Refusal(text)) if browser => {
            let frame = Frame {
                title: Some("Not done"),
                ..Frame::default()
            };
            let content = html! {
                div.first {
                    h1 { (capitalized(text)) }
                    div.line { a.button href="/" { "Open the memory" } }
                }
            };
            (reply.status(), page(frame, content)).into_response()
        }
        _ => reply,
    }
}

// Only the pages served here may change anything.
pub(crate) async fn same_origin(State(app): State<App>, request: Request, next: Next) -> Response {
    let reads = matches!(*request.method(), Method::GET | Method::HEAD);
    let ours = request
        .headers()
        .get(ORIGIN)
        .is_some_and(|origin| origin.as_bytes() == app.config().public_url.origin().as_bytes());
    if reads || ours {
        next.run(request).await
    } else {
        Failure::Refused("this form was sent from another site").into_response()
    }
}

// What one signed-in person is looking at.
struct Screen<'a> {
    app: &'a App,
    viewer: Viewer,
    view: View,
}

async fn screen<T: Send + 'static>(
    app: App,
    visitor: Visitor,
    work: impl FnOnce(Screen<'_>) -> Result<T, Failure> + Send + 'static,
) -> Result<T, Failure> {
    app.run(move |app| {
        let view = app.memory().view(&visitor.viewer)?;
        work(Screen {
            app,
            viewer: visitor.viewer,
            view,
        })
    })
    .await
}
