use maud::{DOCTYPE, Html, html};

use crate::web::assets;

// The content security policy allows this sheet by its hash.
pub(crate) const STYLE: &str = include_str!("style.css");

#[derive(Debug, Default)]
pub(crate) struct Frame<'a> {
    pub(crate) title: Option<&'a str>,
    // The search field stands in the header unless there is nothing to search yet.
    pub(crate) query: Option<&'a str>,
    pub(crate) footer: Option<Html>,
    pub(crate) script: bool,
    // One question at a time, which people also see before they are signed in.
    pub(crate) alone: bool,
}

impl<'a> Frame<'a> {
    pub(crate) fn titled(title: &'a str) -> Self {
        Self {
            title: Some(title),
            query: Some(""),
            ..Self::default()
        }
    }
}

pub(crate) fn page(frame: Frame<'_>, content: Html) -> axum::response::Html<String> {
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
                    @if !frame.alone {
                        a.to-access href="/access" title="Agents, people and you" { "Access" }
                    }
                }
            }
            main { (content) }
            @if let Some(footer) = frame.footer { footer { (footer) } }
            @if frame.script { script src=(assets::script_address()) defer {} }
        }
    };
    axum::response::Html(markup.into_string())
}
