use axum::response::Html;
use maud::{Html as Markup, html};

use crate::access::browsers::Visitor;
use crate::access::connections::{self, Listed};
use crate::access::links;
use crate::access::pages::{copyable, subject_choice};
use crate::access::passkeys::{self, Stored};
use crate::access::people::{self, Person};
use crate::app::App;
use crate::failure::Failure;
use crate::memory::ENDED;
use crate::told::plural;
use crate::web::page::{Frame, page};

pub(super) enum Shown {
    Command(String),
    Invitation(String),
    SignIn { name: String, link: String },
}

struct Account {
    me: Person,
    people: Vec<Person>,
    connections: Vec<Listed>,
    passkeys: Vec<Stored>,
    subjects: Vec<String>,
    invitations: i64,
    // What somebody who joins would see: everything that is not about the owner.
    lines: usize,
    files: usize,
}

pub(super) async fn render(
    app: &App,
    visitor: Visitor,
    shown: Option<Shown>,
) -> Result<Html<String>, Failure> {
    let account = app.run(move |app| load(app, &visitor)).await?;
    let local = app.config().public_url.is_local();
    let address = app.config().public_url.join("/mcp");
    let frame = Frame {
        script: true,
        ..Frame::titled("Access")
    };
    Ok(page(
        frame,
        html! {
            div.access {
                h1 { "Access" }
                @if let Some(shown) = shown { (once(&shown)) }
                (agents(&account, local, &address))
                @if account.me.owner { (everybody(&account, local)) }
                (you(&account))
            }
        },
    ))
}

fn load(app: &App, visitor: &Visitor) -> Result<Account, Failure> {
    let view = app.memory().view(&visitor.viewer)?;
    let mut subjects = view.shared_subjects();
    let (notes, said): (Vec<_>, Vec<_>) = view
        .holding()
        .filter(|line| !line.is_private() && line.text != ENDED)
        .partition(|line| line.is_note());
    let attached = said.iter().filter(|line| line.filename.is_some()).count();
    let db = app.db().read();
    let id = visitor.viewer.person;
    let connections = connections::list(&db, id)?;
    // A limit stays visible after the last line of its subject is gone.
    subjects.extend(
        connections
            .iter()
            .filter_map(|connection| connection.limits.clone())
            .flatten(),
    );
    Ok(Account {
        me: people::get(&db, id)?.ok_or(Failure::NotFound)?,
        people: people::all(&db)?,
        connections,
        passkeys: passkeys::list(&db, id)?,
        subjects: Vec::from_iter(subjects),
        invitations: links::invitations(&db)?,
        lines: said.len(),
        files: notes.len() + attached,
    })
}

fn once(shown: &Shown) -> Markup {
    let (heading, text, after) = match shown {
        Shown::Command(command) => (
            "Paste this in a terminal on the other machine".to_owned(),
            command,
            "It sets up the agents it finds there. It works once, for 15 minutes.",
        ),
        Shown::Invitation(link) => (
            "Send this link to the person".to_owned(),
            link,
            "It works once, for 7 days, and is not shown again.",
        ),
        Shown::SignIn { name, link } => (
            format!("Send this link to {name}"),
            link,
            "It works once, for 24 hours, and is not shown again.",
        ),
    };
    html! {
        div.once role="status" {
            b { (heading) }
            (copyable("once", text))
            p.dim { (after) }
        }
    }
}

fn agents(account: &Account, local: bool, address: &str) -> Markup {
    html! {
        section {
            h2 { "Your agents and apps" }
            @if account.connections.is_empty() {
                p.empty { "None connected yet." }
            }
            ul {
                @for connection in &account.connections {
                    (agent(connection, &account.subjects))
                }
            }
            div.acts {
                details {
                    summary.button { "Add a machine" }
                    @if local {
                        p { "Another machine needs an address it can reach, and this memory answers only on this computer." }
                    } @else {
                        form method="post" action="/access/machines" {
                            p { "Makes one command to paste in a terminal there. It sets up the agents it finds." }
                            button.primary { "Make the command" }
                        }
                    }
                }
                details {
                    summary.button { "Add a chat app" }
                    @if local {
                        p { "A chat app such as claude.ai or ChatGPT needs an address it can reach, and this memory answers only on this computer." }
                    } @else {
                        p { "Add a connector in the chat app and give it this address. A page here then asks you to approve it." }
                        (copyable("address", address))
                    }
                }
            }
        }
    }
}

fn agent(connection: &Listed, subjects: &[String]) -> Markup {
    let place = match (connection.chat_app, connection.place.as_str()) {
        (true, "") => "signed in from an app".to_owned(),
        (true, host) => format!("signed in from {host}"),
        (false, place) => format!("on {place}"),
    };
    let sees = connection.limits.as_ref().map_or_else(
        || "Sees everything you can".to_owned(),
        |limits| format!("Sees only {}", limits.join(", ")),
    );
    let used = connection.used_at.map_or_else(
        || "never used".to_owned(),
        |at| format!("last used {}", at.day_and_month()),
    );
    let action = format!("/access/connections/{}", connection.id);
    html! {
        li.entry {
            p { b { (connection.agent) } " " span.dim { (place) } }
            p.dim { (sees) " · " (used) }
            div.acts {
                details {
                    summary aria-label={ "Change " (connection.agent) " on " (place) } { "Change" }
                    form method="post" action=(action) {
                        label { "Name, as shown with what it saves from now on" input name="name" value=(connection.agent) required maxlength="40"; }
                        (subject_choice(subjects, connection.limits.as_deref()))
                        button.primary { "Save" }
                    }
                }
                details {
                    summary aria-label={ "Disconnect " (connection.agent) " on " (place) } { "Disconnect" }
                    form method="post" action={ (action) "/disconnect" } {
                        p { (connection.agent) " stops reading and saving at once. What it saved stays." }
                        button.danger { "Disconnect " (connection.agent) }
                    }
                }
            }
        }
    }
}

fn everybody(account: &Account, local: bool) -> Markup {
    html! {
        section {
            h2 { "People" }
            ul {
                @for person in &account.people {
                    li.entry {
                        p {
                            b { (person.name) } " "
                            span.dim {
                                @if person.id == account.me.id { "you, the owner" }
                                @else if person.owner { "owner" }
                            }
                        }
                        @if !person.owner { (member(person, local)) }
                    }
                }
            }
            @if local {
                p.note-line { "Somebody else can join once this memory has an address they can reach." }
            } @else {
                form.invite method="post" action="/access/invitations" {
                    button { "Invite somebody" }
                    span.dim {
                        "Makes a link to send them. They will see and may change everything that is not about you: today "
                        (plural(account.lines, "line")) " and " (plural(account.files, "file")) "."
                    }
                }
                @if account.invitations > 0 {
                    form.invite method="post" action="/access/invitations/cancel" {
                        button { "Cancel unused invitations" }
                        span.dim { (account.invitations) " not used yet. Their links stop working." }
                    }
                }
            }
        }
    }
}

fn member(person: &Person, local: bool) -> Markup {
    let name = &person.name;
    let base = format!("/access/people/{}", person.id);
    html! {
        div.acts {
            @if !local {
                details {
                    summary aria-label={ "New link for " (name) } { "New link" }
                    form method="post" action={ (base) "/link" } {
                        p { "For when " (name) " has lost their passkey. The link signs them in, and they add a new one on this page." }
                        button.primary { "Make a link" }
                    }
                }
            }
            details {
                summary aria-label={ "Remove " (name) } { "Remove" }
                form method="post" action={ (base) "/remove" } {
                    p { (name) " is signed out and their agents are cut off at once. What they saved about themselves is erased. What they shared stays, under their name. This cannot be undone." }
                    button.danger { "Remove " (name) }
                }
            }
        }
    }
}

fn you(account: &Account) -> Markup {
    html! {
        section {
            h2 { "You" }
            form.inline method="post" action="/access/name" {
                label { "Your name" input name="name" value=(account.me.name) required maxlength="40"; }
                button { "Save" }
            }
            h3 { "Passkeys" }
            @if account.passkeys.is_empty() {
                p.empty { "None yet." }
            }
            ul {
                @for passkey in &account.passkeys {
                    li.entry {
                        p {
                            "Passkey of " (passkey.made_at.full_date()) " "
                            @if let Some(used) = passkey.used_at { span.dim { "last used " (used.day_and_month()) } }
                        }
                        div.acts {
                            details {
                                summary aria-label={ "Remove the passkey of " (passkey.made_at.full_date()) } { "Remove" }
                                form method="post" action="/access/passkeys/remove" {
                                    input type="hidden" name="id" value=(passkey.id);
                                    p {
                                        "It no longer signs you in here, and all your other browsers are signed out."
                                        @if account.passkeys.len() == 1 { " It is your only one: after that you need a new link." }
                                    }
                                    button.danger { "Remove this passkey" }
                                }
                            }
                        }
                    }
                }
            }
            form.invite method="post" action="/access/passkeys" data-passkey="create" data-start="/access/passkeys/start" data-next="/access" {
                button { "Add a passkey" }
                span.dim { "Lets this device sign you in." }
                p.failure role="alert" {}
            }
            form.invite method="post" action="/sign-out" {
                button { "Sign out" }
                span.dim { "Signs out this browser only." }
            }
        }
    }
}
