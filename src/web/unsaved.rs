use axum::response::Html;
use maud::html;

use crate::web::page::{Frame, page};

// What somebody wrote comes back with the reason why it could not be saved.
pub(super) fn unsaved(why: &str, written: &[&str], onward: (&str, &str)) -> Html<String> {
    let written: Vec<&str> = written
        .iter()
        .copied()
        .filter(|text| !text.is_empty())
        .collect();
    let content = html! {
        div.first {
            h1 { "Not saved" }
            p role="alert" { (why) }
            @if !written.is_empty() {
                label { "What you wrote" textarea readonly rows="8" { "\n" (written.join("\n\n")) } }
            }
            div.line { a.button href=(onward.0) { (onward.1) } }
        }
    };
    page(Frame::titled("Not saved"), content)
}

pub(super) fn signed_out(written: &[&str]) -> Html<String> {
    unsaved(
        "You were signed out in the meantime.",
        written,
        ("/sign-in", "Sign in"),
    )
}
