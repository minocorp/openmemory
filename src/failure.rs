use axum::Extension;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};

// Goes with the reply, for the pages to say it in their own way.
#[derive(Debug, Clone)]
pub(crate) struct Refusal(pub(crate) String);

#[derive(Debug, thiserror::Error)]
pub(crate) enum Failure {
    #[error("there is nothing here")]
    NotFound,
    #[error("{0}")]
    Refused(&'static str),
    #[error("the database failed")]
    Database(#[from] rusqlite::Error),
    #[error("a file failed")]
    File(#[from] std::io::Error),
    #[error("a task failed")]
    Task(#[from] tokio::task::JoinError),
}

impl IntoResponse for Failure {
    fn into_response(self) -> Response {
        let status = match &self {
            Self::NotFound => StatusCode::NOT_FOUND,
            Self::Refused(_) => StatusCode::BAD_REQUEST,
            Self::Database(error) => {
                tracing::error!(%error, "database failed");
                StatusCode::INTERNAL_SERVER_ERROR
            }
            Self::File(error) => {
                tracing::error!(%error, "file failed");
                StatusCode::INTERNAL_SERVER_ERROR
            }
            Self::Task(error) => {
                tracing::error!(%error, "task failed");
                StatusCode::INTERNAL_SERVER_ERROR
            }
        };
        let text = self.to_string();
        (status, Extension(Refusal(text.clone())), text).into_response()
    }
}
