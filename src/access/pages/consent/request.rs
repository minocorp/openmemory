use axum::response::{IntoResponse, Redirect, Response};
use maud::html;
use url::Url;

use crate::access::oauth::{self, Client, Code, redirect};
use crate::access::pages::{Fields, alone};
use crate::app::App;

const LONGEST_STATE: usize = 1024;
const CHALLENGE_LENGTH: usize = 43;
#[derive(Debug)]
pub(super) struct Asked {
    pub(super) client: Client,
    pub(super) redirect_uri: String,
    pub(super) challenge: String,
    pub(super) state: Option<String>,
}

pub(super) enum Refused {
    // The return address cannot be trusted, so the browser stays here.
    Here,
    There(Box<Response>),
}

pub(super) async fn asked(app: &App, fields: &Fields) -> Result<Asked, Refused> {
    let id = fields.get("client_id").ok_or(Refused::Here)?;
    let client = oauth::resolve(app, id).await.map_err(|_| Refused::Here)?;
    let redirect_uri = fields
        .get("redirect_uri")
        .filter(|uri| redirect::matches(&client.redirect_uris, uri))
        .ok_or(Refused::Here)?
        .to_owned();
    let state = fields.get("state").map(str::to_owned);
    let back = |code: Code| {
        let target = target(
            app,
            &redirect_uri,
            state.as_deref(),
            ("error", code.as_str()),
        );
        Refused::There(Box::new(Redirect::to(&target).into_response()))
    };
    if state
        .as_ref()
        .is_some_and(|state| state.len() > LONGEST_STATE)
        || fields.get("response_type") != Some("code")
    {
        return Err(back(Code::InvalidRequest));
    }
    let challenge = fields
        .get("code_challenge")
        .filter(|challenge| {
            challenge.len() == CHALLENGE_LENGTH
                && challenge
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        })
        .filter(|_| fields.get("code_challenge_method") == Some("S256"))
        .ok_or_else(|| back(Code::InvalidRequest))?
        .to_owned();
    if fields
        .get("resource")
        .is_some_and(|asked| asked != oauth::resource(app))
    {
        return Err(back(Code::InvalidTarget));
    }
    Ok(Asked {
        client,
        redirect_uri,
        challenge,
        state,
    })
}

pub(super) fn target(
    app: &App,
    redirect_uri: &str,
    state: Option<&str>,
    answer: (&str, &str),
) -> String {
    let Ok(mut url) = Url::parse(redirect_uri) else {
        return redirect_uri.to_owned();
    };
    {
        let mut query = url.query_pairs_mut();
        query.append_pair(answer.0, answer.1);
        if let Some(state) = state {
            query.append_pair("state", state);
        }
        query.append_pair("iss", app.config().public_url.origin());
    }
    url.into()
}

impl Refused {
    pub(super) fn into_response(self) -> Response {
        match self {
            Self::There(response) => *response,
            Self::Here => (
                axum::http::StatusCode::BAD_REQUEST,
                alone(
                    "Cannot connect",
                    html! {
                        h1 { "This app cannot be connected" }
                        p { "It asked in a way openmemory does not accept, so nothing was connected." }
                        p.dim { "Remove the connector in the app and add it again." }
                    },
                ),
            )
                .into_response(),
        }
    }
}
