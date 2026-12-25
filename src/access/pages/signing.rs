use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::header::SET_COOKIE;
use axum::http::{HeaderMap, Method, StatusCode};
use axum::response::{IntoResponse, Redirect, Response};
use maud::{Html as Markup, html};
use serde::Deserialize;
use serde_json::{Value, json};
use webauthn_rs::prelude::{PublicKeyCredential, RegisterPublicKeyCredential};

use crate::access::browsers::{self, Visitor};
use crate::access::links::{self, Purpose};
use crate::access::pages::alone;
use crate::access::passkeys::{self, Registrant};
use crate::access::people;
use crate::access::secret::Secret;
use crate::app::App;
use crate::failure::Failure;

const USED: Failure = Failure::Refused("this link was used already or has expired");

#[derive(Debug, Deserialize)]
pub(super) struct Next {
    next: Option<String>,
}

#[derive(Debug, Deserialize)]
pub(super) struct Name {
    #[serde(default)]
    name: String,
}

#[derive(Debug, Deserialize)]
pub(super) struct Finish<T> {
    pub(super) ceremony: String,
    pub(super) credential: T,
}

// Only a path on this server, never an address elsewhere.
fn onward(next: Option<&str>) -> &str {
    next.filter(|next| {
        next.starts_with('/')
            && !next.starts_with("//")
            && !next.chars().any(|c| c == '\\' || c.is_control())
    })
    .unwrap_or("/")
}

fn passkey_form(
    kind: &str,
    start: &str,
    action: &str,
    next: &str,
    button: &str,
    fields: Markup,
) -> Markup {
    html! {
        form method="post" action=(action) data-passkey=(kind) data-start=(start) data-next=(next) {
            (fields)
            button.primary { (button) }
            noscript { p { "Passkeys need JavaScript, and this browser has it switched off." } }
            p.failure role="alert" {}
        }
    }
}

pub(super) async fn sign_in_page(
    State(app): State<App>,
    visitor: Option<Visitor>,
    Query(Next { next }): Query<Next>,
) -> Result<Response, Failure> {
    let next = onward(next.as_deref()).to_owned();
    if visitor.is_some() {
        return Ok(Redirect::to(&next).into_response());
    }
    let anybody = app.run(|app| people::any(&app.db().read())).await?;
    let local = app.config().public_url.is_local();
    Ok(alone(
        "Sign in",
        html! {
            h1 { "Sign in" }
            @if anybody {
                p { "Your device asks you to confirm that it is you." }
                (passkey_form("get", "/sign-in/start", "/sign-in", &next, "Use your passkey", html! {}))
                @if local {
                    p.dim { "No passkey? " code { "openmemory open" } " in a terminal signs you in." }
                } @else {
                    p.dim { "Lost your passkey? Ask the owner for a new link. The owner runs " code { "openmemory open" } " on the machine that keeps the memory." }
                }
            } @else {
                p { "Nobody uses this memory yet." }
                p.dim { "Run " code { "openmemory open" } " on the machine that keeps it, or open the link in its log." }
            }
        },
    )
    .into_response())
}

pub(super) async fn start_sign_in(State(app): State<App>) -> Result<Json<Value>, Failure> {
    app.access().passkeys.start_sign_in().map(Json)
}

pub(super) async fn sign_in(
    State(app): State<App>,
    Json(finish): Json<Finish<PublicKeyCredential>>,
) -> Result<Response, Failure> {
    let token = app
        .run(move |app| {
            app.db().write(|tx| {
                let person = app.access().passkeys.finish_sign_in(
                    tx,
                    &finish.ceremony,
                    &finish.credential,
                )?;
                Ok::<_, Failure>(browsers::sign_in(tx, person)?)
            })
        })
        .await?;
    Ok(signed_in(&app, &token))
}

fn signed_in(app: &App, token: &Secret) -> Response {
    let cookie = browsers::cookie(app, token);
    ([(SET_COOKIE, cookie)], Json(json!({ "next": "/" }))).into_response()
}

pub(super) async fn sign_out(
    State(app): State<App>,
    headers: HeaderMap,
) -> Result<Response, Failure> {
    app.run(move |app| app.db().write(|tx| browsers::sign_out(app, tx, &headers)))
        .await?;
    let cookie = browsers::no_cookie(&app);
    Ok(([(SET_COOKIE, cookie)], Redirect::to("/sign-in")).into_response())
}

pub(super) async fn link_page(
    State(app): State<App>,
    method: Method,
    visitor: Option<Visitor>,
    Path(token): Path<String>,
) -> Result<Response, Failure> {
    let token = Secret::given(&token);
    let local = app.config().public_url.is_local();
    // Here the link is the whole sign-in. Elsewhere only the form uses it up, so a preview cannot.
    if local && method == Method::GET {
        let token = token.clone();
        let session = app
            .run(move |app| app.db().write(|tx| sign_in_at_once(tx, &token)))
            .await?;
        if let Some(session) = session {
            let cookie = browsers::cookie(&app, &session);
            return Ok(([(SET_COOKIE, cookie)], Redirect::to("/")).into_response());
        }
    }
    let found = app
        .run(move |app| {
            let db = app.db().read();
            let purpose = links::find(&db, &token)?;
            let name = match purpose {
                Some(Purpose::SignIn(person)) => {
                    people::get(&db, person)?.map(|person| person.name)
                }
                Some(Purpose::Owner) if people::owner(&db)?.is_some() => return Ok(None),
                _ => None,
            };
            Ok::<_, rusqlite::Error>(Some((purpose, name, token)))
        })
        .await?;
    match found {
        Some((Some(Purpose::SignIn(_)), name, token)) if !local => {
            Ok(again_page(name.as_deref(), &token).into_response())
        }
        Some((Some(purpose @ (Purpose::Owner | Purpose::Invitation)), _, token)) if !local => {
            Ok(join_page(purpose, &token).into_response())
        }
        _ if visitor.is_some() => Ok(Redirect::to("/").into_response()),
        _ => Ok((StatusCode::GONE, dead_link(local)).into_response()),
    }
}

fn sign_in_at_once(db: &rusqlite::Connection, token: &Secret) -> rusqlite::Result<Option<Secret>> {
    let person = match links::find(db, token)? {
        Some(Purpose::Owner) => people::first_owner(db, &people::account_name())?,
        Some(Purpose::SignIn(person)) => person,
        _ => return Ok(None),
    };
    links::take(db, token)?;
    browsers::sign_in(db, person).map(Some)
}

fn join_page(purpose: Purpose, token: &Secret) -> axum::response::Html<String> {
    let address = format!("/link/{}", token.expose());
    let (title, intro) = if purpose == Purpose::Owner {
        (
            "Start your memory",
            "What you tell one AI agent, the next one knows. You read and correct it here.",
        )
    } else {
        (
            "Join this memory",
            "What you tell your agents about yourself stays yours. Everything else they save is shared with the others here, under your name.",
        )
    };
    let fields = html! {
        label { "Your name" input name="name" required maxlength="40" autocomplete="nickname" autofocus; }
        p.dim { "A passkey is your fingerprint, face or screen lock. There is no password." }
    };
    alone(
        title,
        html! {
            h1 { (title) }
            p { (intro) }
            (passkey_form("create", &format!("{address}/start"), &address, "/", "Create passkey", fields))
        },
    )
}

// Somebody who is here already needs no new passkey to get in.
fn again_page(name: Option<&str>, token: &Secret) -> axum::response::Html<String> {
    let title = format!("Hello again, {}", name.unwrap_or_default());
    alone(
        &title,
        html! {
            h1 { (title) }
            p { "If this device has no passkey of yours yet, add one on the Access page." }
            form method="post" action={ "/link/" (token.expose()) "/sign-in" } {
                button.primary { "Sign in" }
            }
        },
    )
}

pub(super) async fn sign_in_again(
    State(app): State<App>,
    Path(token): Path<String>,
) -> Result<Response, Failure> {
    let token = Secret::given(&token);
    let session = app
        .run(move |app| {
            app.db().write(|tx| {
                let Some(Purpose::SignIn(person)) = links::take(tx, &token)? else {
                    return Err(USED);
                };
                Ok::<_, Failure>(browsers::sign_in(tx, person)?)
            })
        })
        .await?;
    let cookie = browsers::cookie(&app, &session);
    Ok(([(SET_COOKIE, cookie)], Redirect::to("/")).into_response())
}

fn dead_link(local: bool) -> axum::response::Html<String> {
    alone(
        "Link not valid",
        html! {
            h1 { "This link does not work any more" }
            p { "It was used already, or it has expired." }
            @if local {
                p.dim { code { "openmemory open" } " in a terminal makes a new one." }
            } @else {
                p.dim { "Ask for a new one. The owner makes their own with " code { "openmemory open" } " on the machine that keeps the memory." }
                p { a.button href="/sign-in" { "Sign in" } }
            }
        },
    )
}

pub(super) async fn start_join(
    State(app): State<App>,
    Path(token): Path<String>,
    Json(Name { name }): Json<Name>,
) -> Result<Json<Value>, Failure> {
    app.run(move |app| {
        let link = Secret::given(&token);
        let db = app.db().read();
        let passkeys = &app.access().passkeys;
        match links::find(&db, &link)? {
            Some(Purpose::Owner | Purpose::Invitation) => {
                let name = people::clean_name(&name).ok_or(people::BAD_NAME)?;
                let handle = people::new_handle();
                let registrant = Registrant::Join {
                    link,
                    name: name.clone(),
                    handle: handle.clone(),
                };
                passkeys.start_registration(&handle, &name, Vec::new(), registrant)
            }
            _ => Err(USED),
        }
    })
    .await
    .map(Json)
}

pub(super) async fn join(
    State(app): State<App>,
    Json(finish): Json<Finish<RegisterPublicKeyCredential>>,
) -> Result<Response, Failure> {
    let token = app
        .run(move |app| {
            let (passkey, registrant) = app
                .access()
                .passkeys
                .finish_registration(&finish.ceremony, &finish.credential)?;
            app.db().write(|tx| {
                let person = match registrant {
                    Registrant::Join { link, name, handle } => {
                        let owner = match links::take(tx, &link)? {
                            Some(Purpose::Owner) if people::owner(tx)?.is_none() => true,
                            Some(Purpose::Invitation) => false,
                            _ => return Err(USED),
                        };
                        people::add_with_handle(tx, &name, owner, &handle)?
                    }
                    Registrant::Add(_) => return Err(USED),
                };
                passkeys::add(tx, person, &passkey)?;
                Ok(browsers::sign_in(tx, person)?)
            })
        })
        .await?;
    Ok(signed_in(&app, &token))
}
