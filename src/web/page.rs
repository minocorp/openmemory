use maud::{DOCTYPE, Html, html};

use crate::web::assets;

// The content security policy allows this sheet by its hash.
const STYLE: &str = include_str!("style.css");

#[derive(Debug, Default)]
pub(super) struct Frame<'a> {
    pub(super) title: Option<&'a str>,
    // The search field stands in the header unless there is nothing to search yet.
    pub(super) query: Option<&'a str>,
    pub(super) footer: Option<Html>,
    pub(super) script: bool,
}

pub(super) fn page(frame: Frame<'_>, content: Html) -> axum::response::Html<String> {
    let markup = html! {
        (DOCTYPE)
        html lang="en" {
            meta charset="utf-8";
            meta name="viewport" content="width=device-width,initial-scale=1";
            meta name="color-scheme" content="light dark";
            title { @if let Some(title) = frame.title { (title) " · " } "openmemory" }
            link rel="icon" href="data:,";
            style { (Html::from_already_escaped_const(STYLE)) }
            header {
                div {
                    a.home-link href="/" { "openmemory" }
                    @if let Some(query) = frame.query {
                        form action="/" role="search" {
                            input name="q" type="search" placeholder="Search everything"
                                aria-label="Search everything" value=(query);
                        }
                    }
                    a.access href="/access" title="People and connections" { "Access" }
                }
            }
            main { (content) }
            @if let Some(footer) = frame.footer { footer { (footer) } }
            @if frame.script { script src=(assets::script_address()) defer {} }
        }
    };
    axum::response::Html(markup.into_string())
}
