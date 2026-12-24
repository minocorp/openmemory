mod account;
mod consent;
mod signing;

use axum::Router;
use axum::extract::{FromRequest, RawForm, Request};
use axum::http::header::CONTENT_TYPE;
use axum::response::{Html, IntoResponse, Response};
use axum::routing::{get, post};
use maud::{Html as Markup, html};

use crate::app::App;
use crate::failure::Failure;
use crate::web::page::{Frame, page};

const SCRIPT: &str = include_str!("pages/access.js");

pub(crate) fn router() -> Router<App> {
    Router::new()
        .route("/access.js", get(script_file))
        .route(
            "/sign-in",
            get(signing::sign_in_page).post(signing::sign_in),
        )
        .route("/sign-in/start", post(signing::start_sign_in))
        .route("/sign-out", post(signing::sign_out))
        .route("/link/{token}", get(signing::link_page).post(signing::join))
        .route("/link/{token}/start", post(signing::start_join))
        .route(
            "/oauth/authorize",
            get(consent::consent_page).post(consent::decide),
        )
        .route("/access", get(account::account_page))
        .route("/access/name", post(account::rename_me))
        .route("/access/passkeys", post(account::add_passkey))
        .route("/access/passkeys/start", post(account::start_passkey))
        .route("/access/passkeys/remove", post(account::remove_passkey))
        .route("/access/machines", post(account::add_machine))
        .route("/access/connections/{id}", post(account::change_connection))
        .route(
            "/access/connections/{id}/disconnect",
            post(account::disconnect),
        )
        .route("/access/invitations", post(account::invite))
        .route(
            "/access/invitations/cancel",
            post(account::cancel_invitations),
        )
        .route("/access/people/{id}/link", post(account::new_link))
        .route("/access/people/{id}/remove", post(account::remove_person))
}

async fn script_file() -> impl IntoResponse {
    ([(CONTENT_TYPE, "text/javascript; charset=utf-8")], SCRIPT)
}

fn script() -> Markup {
    html! { script src="/access.js" defer {} }
}

// The pages somebody sees before there is anything of theirs to show: one thing to do.
fn alone(title: &str, content: Markup) -> Html<String> {
    let frame = Frame {
        title: Some(title),
        ..Frame::default()
    };
    page(frame, html! { div.first { (content) } (script()) })
}

fn copyable(id: &str, text: &str) -> Markup {
    html! {
        div.copy {
            code id=(id) { (text) }
            button type="button" data-copy=(id) { "Copy" }
        }
    }
}

// Lists of checkboxes repeat one name, which the form extractor cannot read.
struct Fields(Vec<(String, String)>);

impl Fields {
    fn get(&self, name: &str) -> Option<&str> {
        self.0
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    }

    fn all<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a str> {
        self.0
            .iter()
            .filter(move |(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    }
}

impl<S: Send + Sync> FromRequest<S> for Fields {
    type Rejection = Response;

    async fn from_request(request: Request, state: &S) -> Result<Self, Response> {
        let RawForm(bytes) = RawForm::from_request(request, state)
            .await
            .map_err(IntoResponse::into_response)?;
        Ok(Self(
            url::form_urlencoded::parse(&bytes).into_owned().collect(),
        ))
    }
}

// Which subjects a connection is to see; none means everything.
fn chosen_subjects(fields: &Fields) -> Result<Option<Vec<String>>, Failure> {
    if fields.get("see") != Some("only") {
        return Ok(None);
    }
    let subjects: Vec<String> = fields.all("subject").map(str::to_owned).collect();
    if subjects.is_empty() {
        return Err(Failure::Refused("tick at least one subject"));
    }
    Ok(Some(subjects))
}

fn subject_choice(subjects: &[String], chosen: Option<&[String]>) -> Markup {
    let ticked =
        |subject: &String| chosen.is_some_and(|chosen| chosen.iter().any(|one| one == subject));
    html! {
        fieldset.sees {
            legend { "It sees" }
            label { input type="radio" name="see" value="all" checked[chosen.is_none()]; "Everything you can see" }
            @if subjects.is_empty() {
                p.dim { "There are no subjects yet to limit it to." }
            } @else {
                label { input type="radio" name="see" value="only" checked[chosen.is_some()]; "Only these subjects, and never what is about you" }
                div.subjects {
                    @for subject in subjects {
                        label { input type="checkbox" name="subject" value=(subject) checked[ticked(subject)]; (subject) }
                    }
                }
            }
        }
    }
}
