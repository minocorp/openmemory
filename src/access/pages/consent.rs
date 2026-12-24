use axum::extract::{RawQuery, State};
use axum::http::header::CONTENT_SECURITY_POLICY;
use axum::response::{IntoResponse, Redirect, Response};
use maud::{Html as Markup, html};
use url::Url;

use crate::access::browsers::Visitor;
use crate::access::connections::{self, NewConnection};
use crate::access::headers::content_policy;
use crate::access::oauth::{self, Client, Code, redirect};
use crate::access::pages::{Fields, alone, chosen_subjects, subject_choice};
use crate::access::people;
use crate::access::secret::Secret;
use crate::app::App;
use crate::failure::Failure;
use crate::memory::ME;

const LONGEST_STATE: usize = 1024;
const CHALLENGE_LENGTH: usize = 43;
const PARAMETERS: [&str; 7] = [
    "response_type",
    "client_id",
    "redirect_uri",
    "code_challenge",
    "code_challenge_method",
    "state",
    "resource",
];

#[derive(Debug)]
struct Asked {
    client: Client,
    redirect_uri: String,
    challenge: String,
    state: Option<String>,
}

enum Refused {
    // The return address cannot be trusted, so the browser stays here.
    Here,
    There(Box<Response>),
}

async fn asked(app: &App, fields: &Fields) -> Result<Asked, Refused> {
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

fn target(app: &App, redirect_uri: &str, state: Option<&str>, answer: (&str, &str)) -> String {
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
    fn into_response(self) -> Response {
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

pub(super) async fn consent_page(
    State(app): State<App>,
    visitor: Option<Visitor>,
    RawQuery(query): RawQuery,
) -> Result<Response, Failure> {
    let query = query.unwrap_or_default();
    let fields = Fields(
        url::form_urlencoded::parse(query.as_bytes())
            .into_owned()
            .collect(),
    );
    let asked = match asked(&app, &fields).await {
        Ok(asked) => asked,
        Err(refused) => return Ok(refused.into_response()),
    };
    let Some(visitor) = visitor else {
        return Ok(sign_in_first(&app, &query));
    };
    let (name, subjects) = app
        .run(move |app| {
            let view = app.memory().view(&visitor.viewer)?;
            let mut subjects: Vec<String> = view
                .holding()
                .filter(|line| line.subject != ME)
                .map(|line| line.subject.clone())
                .collect();
            subjects.sort();
            subjects.dedup();
            let person = people::get(&app.db().read(), visitor.viewer.person)?;
            Ok::<_, rusqlite::Error>((
                person.map_or_else(String::new, |person| person.name),
                subjects,
            ))
        })
        .await?;
    let policy = content_policy(Some(&form_target(&asked.redirect_uri)));
    let page = alone("Connect", consent(&asked, &fields, &name, &subjects));
    Ok(([(CONTENT_SECURITY_POLICY, policy)], page).into_response())
}

fn sign_in_first(app: &App, query: &str) -> Response {
    let here = format!("/oauth/authorize?{query}");
    if app.config().public_url.is_local() {
        return alone(
            "Sign in first",
            html! {
                h1 { "Sign in first" }
                p { "Run " code { "openmemory open" } " in a terminal, then reload this page." }
            },
        )
        .into_response();
    }
    let next: String = url::form_urlencoded::byte_serialize(here.as_bytes()).collect();
    Redirect::to(&format!("/sign-in?next={next}")).into_response()
}

// A browser holds the redirect after a form to the page's policy as well.
fn form_target(redirect_uri: &str) -> String {
    Url::parse(redirect_uri).map_or_else(
        |_| String::new(),
        |url| {
            // A policy cannot name an IPv6 address.
            if url.host_str().is_some_and(|host| host.starts_with('[')) {
                format!("{}:", url.scheme())
            } else {
                url.origin().ascii_serialization()
            }
        },
    )
}

fn consent(asked: &Asked, fields: &Fields, person: &str, subjects: &[String]) -> Markup {
    let url = Url::parse(&asked.redirect_uri).ok();
    let elsewhere = url
        .as_ref()
        .filter(|url| !redirect::is_loopback(url))
        .and_then(Url::host_str);
    let name: String = asked.client.name.chars().take(40).collect();
    html! {
        h1 { "Let " (name) " use your memory?" }
        p { "It will be able to read, save and forget what you can, " (person) "." }
        @if let Some(host) = elsewhere && !is_named_after(&asked.client.name, host) {
            p.warning { "It calls itself " b { (name) } ", but your answer goes to " b { (host) } ". Approve only if you know that address." }
        }
        form method="post" action="/oauth/authorize" {
            @for parameter in PARAMETERS {
                @if let Some(value) = fields.get(parameter) {
                    input type="hidden" name=(parameter) value=(value);
                }
            }
            label { "Call it" input name="name" value=(name) required maxlength="40"; }
            details.limit {
                summary { "Show it only some subjects" }
                (subject_choice(subjects, None))
            }
            p.dim {
                "Approving sends you back to "
                @if let Some(host) = elsewhere { b { (host) } } @else { "an app on this computer" }
                ". Approve only if you just started this there. You can disconnect it at any time."
            }
            div.buttons {
                button.primary name="answer" value="approve" { "Approve" }
                button name="answer" value="cancel" formnovalidate { "Cancel" }
            }
        }
    }
}

// Whether the name an app gives itself fits the address it returns to.
fn is_named_after(name: &str, host: &str) -> bool {
    const SECOND_LEVEL: [&str; 8] = ["co", "com", "org", "net", "gov", "edu", "ac", "or"];
    let letters = |text: &str| {
        text.chars()
            .filter(|c| c.is_alphanumeric())
            .flat_map(char::to_lowercase)
            .collect::<String>()
    };
    let mut labels: Vec<&str> = host.split('.').collect();
    labels.pop();
    if labels.len() > 1
        && labels
            .last()
            .is_some_and(|label| SECOND_LEVEL.contains(label))
    {
        labels.pop();
    }
    labels.last().is_some_and(|label| {
        let label = letters(label);
        label.chars().count() >= 3 && letters(name).contains(&label)
    })
}

pub(super) async fn decide(
    State(app): State<App>,
    visitor: Visitor,
    fields: Fields,
) -> Result<Response, Failure> {
    let asked = match asked(&app, &fields).await {
        Ok(asked) => asked,
        Err(refused) => return Ok(refused.into_response()),
    };
    let answer = if fields.get("answer") == Some("approve") {
        let name = fields
            .get("name")
            .and_then(people::clean_name)
            .ok_or(Failure::Refused("a name is 1 to 40 characters"))?;
        let limits = chosen_subjects(&fields)?;
        let code = approve(&app, &visitor, &asked, name, limits).await?;
        ("code", code.expose().to_owned())
    } else {
        ("error", Code::AccessDenied.as_str().to_owned())
    };
    let target = target(
        &app,
        &asked.redirect_uri,
        asked.state.as_deref(),
        (answer.0, &answer.1),
    );
    Ok(Redirect::to(&target).into_response())
}

async fn approve(
    app: &App,
    visitor: &Visitor,
    asked: &Asked,
    name: String,
    limits: Option<Vec<String>>,
) -> Result<Secret, Failure> {
    let person = visitor.viewer.person;
    let client = asked.client.id.clone();
    let redirect_uri = asked.redirect_uri.clone();
    let challenge = asked.challenge.clone();
    app.run(move |app| {
        let place = Url::parse(&redirect_uri)
            .ok()
            .filter(|url| !redirect::is_loopback(url))
            .and_then(|url| url.host_str().map(str::to_owned))
            .unwrap_or_default();
        app.db().write(|tx| {
            connections::forget_unfinished(tx)?;
            let new = NewConnection {
                person,
                agent: &name,
                place: &place,
            };
            let id = connections::authorize(tx, &new, &client)?;
            connections::limit(tx, person, id, limits.as_deref())?;
            oauth::issue_code(tx, id, &redirect_uri, &challenge)
        })
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_fits_the_domain_it_is_named_after() {
        for (name, host) in [
            ("Claude", "claude.ai"),
            ("Cursor", "www.cursor.com"),
            ("ChatGPT Connector", "chatgpt.com"),
            ("Acme", "acme.co.uk"),
        ] {
            assert!(is_named_after(name, host), "{name}");
        }
        for (name, host) in [
            ("Claude", "evil.example"),
            ("Claude", "claude.attacker.io"),
            ("Claude", "ai.example"),
            ("\u{1F642}", "claude.ai"),
        ] {
            assert!(!is_named_after(name, host), "{name} {host}");
        }
    }
}
