use std::collections::BTreeMap;

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::http::header::CONTENT_TYPE;
use axum::response::{IntoResponse, Response};
use axum::routing::get;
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
const DEAD: &str = "#!/bin/sh\necho 'This command was used already or is older than 15 minutes. Make a new one on the page.' >&2\nexit 1\n";

#[derive(Debug, Deserialize)]
struct Connect {
    place: String,
    agents: Vec<String>,
}

pub(crate) fn router() -> Router<App> {
    Router::new().route("/connect/{code}", get(script).post(connect))
}

async fn script(State(app): State<App>, Path(code): Path<String>) -> Result<Response, Failure> {
    let script = app
        .run(move |app| {
            let found = links::find(&app.db().read(), &Secret::given(&code))?;
            let origin = app.config().public_url.origin();
            // Only a code made here reaches the script, so nothing else can get into it.
            Ok::<_, rusqlite::Error>(match found {
                Some(Purpose::Machine(_)) => setup::connect_script(origin, &code),
                _ => DEAD.to_owned(),
            })
        })
        .await?;
    Ok(([(CONTENT_TYPE, "text/plain; charset=utf-8")], script).into_response())
}

async fn connect(
    State(app): State<App>,
    Path(code): Path<String>,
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
                let Some(Purpose::Machine(person)) = links::take(tx, &Secret::given(&code))? else {
                    return Ok::<_, rusqlite::Error>(None);
                };
                let mut tokens = BTreeMap::new();
                for agent in &agents {
                    let new = NewConnection {
                        person,
                        agent,
                        place: &place,
                    };
                    let token = connections::renew(tx, &new)?;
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
