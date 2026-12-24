use axum::response::Html;
use maud::html;

use crate::access::connections;
use crate::failure::Failure;
use crate::web::Screen;
use crate::web::page::{Frame, page};

const TELL: &str = "Remember that I send invoices on the last Friday of the month.";
const ASK: &str = "When do I send invoices?";

pub(super) fn first(screen: &Screen<'_>) -> Result<Html<String>, Failure> {
    let agents = connections::agents_of(&screen.app.db().read(), screen.view.person())?;
    let one = agents.first().map_or("your agent", String::as_str);
    let two = agents.get(1).map_or_else(
        || {
            if agents.is_empty() {
                "another one".to_owned()
            } else {
                format!("{one} in a new session")
            }
        },
        String::clone,
    );
    let step = |heading: String, id: &str, sentence: &str| {
        html! {
            div.step {
                small { (heading) }
                div.say {
                    span id=(id) { (sentence) }
                    button type="button" data-copy=(id) { "Copy" }
                }
            }
        }
    };
    let content = html! {
        div.first {
            h1 { "Tell one agent." br; "The next one knows." }
            p { "One memory for all your agents, on your own machine. You can read and correct every line of it here." }
            (step(format!("1 · Say this to {one}"), "tell", TELL))
            (step(format!("2 · Then ask {two}"), "ask", ASK))
            p.dim {
                @if agents.is_empty() {
                    "No agent is connected yet. " a href="/access" { "Connect one" }
                } @else {
                    "Connected: " (agents.join(", "))
                }
            }
            p.dim { a href="/import" { "Bring notes you already have" } }
        }
    };
    let frame = Frame {
        script: true,
        ..Frame::default()
    };
    Ok(page(frame, content))
}
