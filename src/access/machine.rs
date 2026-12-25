use std::collections::BTreeMap;

use axum::extract::{Path, State};
use axum::http::header::CONTENT_TYPE;
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::json;

use crate::access::connections::{self, NewConnection};
use crate::access::links::{self, Purpose};
use crate::access::people::clean_name;
use crate::access::secret::Secret;
use crate::app::App;
use crate::failure::Failure;
use crate::setup;

const MOST_AGENTS: usize = 16;
const SPENT: &str = "#!/bin/sh\necho 'This command was used already or is older than 15 minutes. Make a new one on the page.' >&2\nexit 1\n";

#[derive(Debug, Deserialize)]
struct Connect {
    code: String,
    place: String,
    agents: Vec<String>,
}

pub(crate) fn router() -> Router<App> {
    Router::new()
        .route("/connect", post(connect).delete(disconnect))
        .route("/connect/{code}", get(script))
}

// The pasted code stood on a command line, so the download uses it up and the script gets another.
async fn script(State(app): State<App>, Path(code): Path<String>) -> Result<Response, Failure> {
    let script = app
        .run(move |app| {
            let origin = app.config().public_url.origin();
            app.db().write(|tx| {
                let code = Secret::given(&code);
                let Some(Purpose::Machine(person)) = links::find(tx, &code)? else {
                    return Ok::<_, rusqlite::Error>(SPENT.to_owned());
                };
                links::take(tx, &code)?;
                let next = links::make(tx, Purpose::Machine(person))?;
                Ok(setup::connect_script(origin, next.expose()))
            })
        })
        .await?;
    Ok(([(CONTENT_TYPE, "text/plain; charset=utf-8")], script).into_response())
}

async fn connect(
    State(app): State<App>,
    Json(request): Json<Connect>,
) -> Result<Response, Failure> {
    let place = clean_name(&request.place).ok_or(Failure::Refused(
        "the machine needs a name of 1 to 40 characters",
    ))?;
    let agents: Vec<String> = request
        .agents
        .iter()
        .map(|agent| clean_name(agent))
        .collect::<Option<_>>()
        .filter(|agents: &Vec<String>| !agents.is_empty() && agents.len() <= MOST_AGENTS)
        .ok_or(Failure::Refused("name the agents found on the machine"))?;
    let tokens = app
        .run(move |app| {
            app.db().write(|tx| {
                let code = Secret::given(&request.code);
                let Some(Purpose::Machine(person)) = links::take(tx, &code)? else {
                    return Ok::<_, rusqlite::Error>(None);
                };
                let mut tokens = BTreeMap::new();
                for agent in &agents {
                    let new = NewConnection {
                        person,
                        agent,
                        place: &place,
                    };
                    let token = connections::issue_fixed_token(tx, &new)?;
                    tokens.insert(agent.clone(), token.expose().to_owned());
                }
                Ok(Some(tokens))
            })
        })
        .await?;
    Ok(match tokens {
        Some(tokens) => Json(json!({ "tokens": tokens })).into_response(),
        None => (
            StatusCode::NOT_FOUND,
            "this code was used already or is too old",
        )
            .into_response(),
    })
}

// The same answer whether or not there was anything to take away.
async fn disconnect(State(app): State<App>, headers: HeaderMap) -> Result<StatusCode, Failure> {
    if let Some(token) = connections::bearer(&headers) {
        app.run(move |app| {
            app.db()
                .write(|tx| connections::disconnect_holder(tx, &token))
        })
        .await?;
    }
    Ok(StatusCode::NO_CONTENT)
}
