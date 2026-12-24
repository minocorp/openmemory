use maud::{DOCTYPE, Html, html};

pub(crate) const STYLE: &str = concat!(include_str!("style.css"), include_str!("access.css"));

#[derive(Debug, Default)]
pub(crate) struct Frame<'a> {
    pub(crate) title: Option<&'a str>,
    // The search field stands in the header unless there is nothing to search yet.
    pub(crate) query: Option<&'a str>,
    pub(crate) footer: Option<Html>,
}

pub(crate) fn page(frame: Frame<'_>, content: Html) -> axum::response::Html<String> {
    let markup = html! {
        (DOCTYPE)
        html lang="en" {
            meta charset="utf-8";
            meta name="viewport" content="width=device-width,initial-scale=1";
            meta name="color-scheme" content="light dark";
            title { @if let Some(title) = frame.title { (title) " · " } "openmemory" }
            style { (Html::from_already_escaped(STYLE.to_owned())) }
            header {
                div {
                    a href="/" { "openmemory" }
                    @if let Some(query) = frame.query {
                        form action="/" role="search" {
                            input name="q" type="search" placeholder="Search everything" value=(query);
                        }
                    }
                }
            }
            main { (content) }
            @if let Some(footer) = frame.footer { footer { (footer) } }
        }
    };
    axum::response::Html(markup.into_string())
}
