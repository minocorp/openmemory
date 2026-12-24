pub(crate) mod page;

use axum::Router;
use axum::extract::{Request, State};
use axum::http::Method;
use axum::http::header::ORIGIN;
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};

use crate::app::App;
use crate::failure::Failure;

pub(crate) fn router() -> Router<App> {
    Router::new()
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
