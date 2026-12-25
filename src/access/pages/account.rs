mod view;

use axum::Json;
use axum::extract::{Path, State};
use axum::http::HeaderMap;
use axum::response::{Html, IntoResponse, Redirect, Response};
use serde_json::{Value, json};
use webauthn_rs::prelude::RegisterPublicKeyCredential;

use crate::access::browsers::Visitor;
use crate::access::links::{self, Purpose};
use crate::access::pages::signing::Finish;
use crate::access::pages::{Fields, chosen_subjects};
use crate::access::passkeys::{self, Registrant};
use crate::access::people::BAD_NAME;
use crate::access::{browsers, connections, people};
use crate::app::App;
use crate::failure::Failure;
use crate::memory::PersonId;

use view::Shown;

const UNREACHABLE: Failure =
    Failure::Refused("this memory has no address that others can reach yet");

fn owner(visitor: &Visitor) -> Result<(), Failure> {
    visitor.owner.then_some(()).ok_or(Failure::NotFound)
}

fn reachable(app: &App) -> Result<(), Failure> {
    (!app.config().public_url.is_local())
        .then_some(())
        .ok_or(UNREACHABLE)
}

fn back() -> Response {
    Redirect::to("/access").into_response()
}

pub(super) async fn account_page(
    State(app): State<App>,
    visitor: Visitor,
) -> Result<Html<String>, Failure> {
    view::render(&app, visitor, None).await
}

async fn change<T: Send + 'static>(
    app: &App,
    work: impl FnOnce(&rusqlite::Transaction<'_>) -> Result<T, Failure> + Send + 'static,
) -> Result<T, Failure> {
    app.run(move |app| app.db().write(work)).await
}

pub(super) async fn rename_me(
    State(app): State<App>,
    visitor: Visitor,
    fields: Fields,
) -> Result<Response, Failure> {
    let name = fields
        .get("name")
        .and_then(people::clean_name)
        .ok_or(BAD_NAME)?;
    let me = visitor.viewer.person;
    change(&app, move |tx| Ok(people::rename(tx, me, &name)?)).await?;
    Ok(back())
}

pub(super) async fn start_passkey(
    State(app): State<App>,
    visitor: Visitor,
) -> Result<Json<Value>, Failure> {
    let me = visitor.viewer.person;
    app.run(move |app| {
        let db = app.db().read();
        let person = people::get(&db, me)?.ok_or(Failure::NotFound)?;
        let existing = passkeys::credential_ids(&db, me)?;
        app.access().passkeys.start_registration(
            &person.handle,
            &person.name,
            existing,
            Registrant::Add(me),
        )
    })
    .await
    .map(Json)
}

pub(super) async fn add_passkey(
    State(app): State<App>,
    visitor: Visitor,
    Json(finish): Json<Finish<RegisterPublicKeyCredential>>,
) -> Result<Json<Value>, Failure> {
    let me = visitor.viewer.person;
    app.run(move |app| {
        let (passkey, registrant) = app
            .access()
            .passkeys
            .finish_registration(&finish.ceremony, &finish.credential)?;
        if !matches!(registrant, Registrant::Add(person) if person == me) {
            return Err(Failure::NotFound);
        }
        app.db().write(|tx| passkeys::add(tx, me, &passkey))
    })
    .await?;
    Ok(Json(json!({ "next": "/access" })))
}

pub(super) async fn remove_passkey(
    State(app): State<App>,
    visitor: Visitor,
    headers: HeaderMap,
    fields: Fields,
) -> Result<Response, Failure> {
    let id = fields.get("id").unwrap_or_default().to_owned();
    let me = visitor.viewer.person;
    let known = app.clone();
    change(&app, move |tx| {
        browsers::sign_out_elsewhere(&known, tx, &headers, me)?;
        passkeys::remove(tx, me, &id)?
            .then_some(())
            .ok_or(Failure::NotFound)
    })
    .await?;
    Ok(back())
}

pub(super) async fn add_machine(
    State(app): State<App>,
    visitor: Visitor,
) -> Result<Html<String>, Failure> {
    reachable(&app)?;
    let me = visitor.viewer.person;
    let code = change(&app, move |tx| Ok(links::make(tx, Purpose::Machine(me))?)).await?;
    let origin = app.config().public_url.origin();
    let command = format!("curl -fsSL {origin}/connect/{} | sh", code.expose());
    view::render(&app, visitor, Some(Shown::Command(command))).await
}

pub(super) async fn change_connection(
    State(app): State<App>,
    visitor: Visitor,
    Path(id): Path<i64>,
    fields: Fields,
) -> Result<Response, Failure> {
    let name = fields
        .get("name")
        .and_then(people::clean_name)
        .ok_or(BAD_NAME)?;
    let limits = chosen_subjects(&fields)?;
    let me = visitor.viewer.person;
    change(&app, move |tx| {
        (connections::rename(tx, me, id, &name)?
            && connections::limit(tx, me, id, limits.as_deref())?)
        .then_some(())
        .ok_or(Failure::NotFound)
    })
    .await?;
    Ok(back())
}

pub(super) async fn disconnect(
    State(app): State<App>,
    visitor: Visitor,
    Path(id): Path<i64>,
) -> Result<Response, Failure> {
    let me = visitor.viewer.person;
    change(&app, move |tx| {
        connections::disconnect(tx, me, id)?
            .then_some(())
            .ok_or(Failure::NotFound)
    })
    .await?;
    Ok(back())
}

pub(super) async fn invite(
    State(app): State<App>,
    visitor: Visitor,
) -> Result<Html<String>, Failure> {
    owner(&visitor)?;
    reachable(&app)?;
    let token = change(&app, |tx| Ok(links::make(tx, Purpose::Invitation)?)).await?;
    let shown = Shown::Invitation(links::url(app.config(), &token));
    view::render(&app, visitor, Some(shown)).await
}

pub(super) async fn cancel_invitations(
    State(app): State<App>,
    visitor: Visitor,
) -> Result<Response, Failure> {
    owner(&visitor)?;
    change(&app, |tx| Ok(links::cancel_invitations(tx)?)).await?;
    Ok(back())
}

pub(super) async fn new_link(
    State(app): State<App>,
    visitor: Visitor,
    Path(id): Path<i64>,
) -> Result<Html<String>, Failure> {
    owner(&visitor)?;
    reachable(&app)?;
    let id = PersonId(id);
    let (token, name) = change(&app, move |tx| {
        let person = people::get(tx, id)?
            .filter(|person| !person.owner)
            .ok_or(Failure::NotFound)?;
        Ok((links::make(tx, Purpose::SignIn(id))?, person.name))
    })
    .await?;
    let shown = Shown::SignIn {
        name,
        link: links::url(app.config(), &token),
    };
    view::render(&app, visitor, Some(shown)).await
}

pub(super) async fn remove_person(
    State(app): State<App>,
    visitor: Visitor,
    Path(id): Path<i64>,
) -> Result<Response, Failure> {
    owner(&visitor)?;
    let id = PersonId(id);
    app.run(move |app| {
        app.db().write(|tx| {
            people::get(tx, id)?
                .filter(|person| !person.owner)
                .ok_or(Failure::NotFound)?;
            Ok::<_, Failure>(people::remove(tx, id)?)
        })?;
        // Erased means gone from the log as well.
        Ok::<_, Failure>(app.db().scrub()?)
    })
    .await?;
    Ok(back())
}
