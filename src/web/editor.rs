// What can be done on the page of a subject.
use maud::{Html as Markup, html};

use crate::copies;
use crate::failure::Failure;
use crate::memory::{Line, ME, TEAM};
use crate::told::date;
use crate::web::Screen;
use crate::web::long::fold;
use crate::web::pieces::{cut, encoded, file_link, link};
use crate::web::record::Refused;

const NOTE_SHOWN: usize = 20_000;

pub(super) fn erase_link(screen: &Screen<'_>, line: &Line) -> Markup {
    html! {
        @if line.person == screen.view.person() {
            a href={ "/erase?id=" (line.id) } aria-label={ "Erase " (line.label) } { "Erase" }
        }
    }
}

pub(super) fn editor(screen: &Screen<'_>, line: &Line, refused: Option<&Refused<'_>>) -> Markup {
    let own = line.person == screen.view.person();
    let (text, why) = refused.map_or_else(
        || (&*line.text, line.why.as_deref().unwrap_or_default()),
        |refused| (refused.text, refused.why),
    );
    let gone = copies::last_one_gone();
    html! {
        div.editor id={ "l" (line.id) } {
                b { (crate::told::capitalized(&line.label)) }
                form method="post" action="/fix" {
                    input type="hidden" name="id" value=(line.id);
                    label { "What is true" textarea name="text" required autofocus { "\n" (text) } }
                    label { "Why" textarea name="why" { "\n" (why) } }
                    div.choice {
                        span { button.primary { "Save correction" } }
                        small { "It was saved wrong." }
                    }
                    div.choice {
                        span { button name="changed" value="1" { "Save change" } }
                        small { "It was right until now. The old value stays in the history." }
                    }
                }
                div.choice {
                    form method="post" action="/end" {
                        input type="hidden" name="id" value=(line.id);
                        button { "No longer true" }
                    }
                    small { "It was right until now, and nothing takes its place." }
                }
                @if own {
                    div.choice {
                        span { a.button.danger href={ "/erase?id=" (line.id) } { "Erase for good" } }
                        small { "It should never have been kept. The last backup holding it is gone on " (gone) "." }
                    }
                }
                div.choice { span { a.button href=(link(&line.subject)) { "Cancel" } } }
        }
    }
}

// Each file as it is now, and behind one tap the versions it had before.
pub(super) fn files(screen: &Screen<'_>, notes: &[&Line]) -> Result<Markup, Failure> {
    let (now, before): (Vec<&Line>, Vec<&Line>) =
        notes.iter().copied().partition(|line| line.is_now());
    let shown = if now.is_empty() { &before } else { &now };
    let mut out = Vec::new();
    for &line in shown {
        let text = screen.app.memory().text(line)?;
        let (start, long) = cut(&text, NOTE_SHOWN);
        out.push(html! {
            section {
                h2 { "From a file, brought in " (date(line.at)) }
                pre { "\n" (start) @if long { "…" } }
                div.line {
                    a.button href={ "/file?id=" (line.id) } download {
                        @if long { "Open the whole file" } @else { "Open the file" }
                    }
                    a.button.danger href={ "/erase?id=" (line.id) } { "Erase" }
                }
            }
        });
    }
    let older = if now.is_empty() { &[][..] } else { &before[..] };
    Ok(html! {
        @for section in &out { (section) }
        (fold(older.len(), if older.len() == 1 { "earlier version of the file" } else { "earlier versions of the file" }, false, &html! {
            ul {
                @for &line in older {
                    li.row {
                        div { p { a href={ "/file?id=" (line.id) } download { "Brought in " (date(line.at)) } } (file_link(line)) }
                        div.by { (erase_link(screen, line)) }
                    }
                }
            }
        }))
    })
}

pub(super) fn tools(
    screen: &Screen<'_>,
    subject: &str,
    said: &[&Line],
    noted: bool,
    holding: usize,
    refused: Option<&Refused<'_>>,
) -> Markup {
    let (label, text) = refused.map_or(("", ""), |refused| (refused.label, refused.text));
    let renames = !matches!(subject, ME | TEAM) && !noted && !said.is_empty();
    let own = screen
        .view
        .said()
        .any(|line| line.subject == subject && line.person == screen.view.person());
    html! {
        div.tools {
            details open[refused.is_some()] {
                summary { "Add a line or a file" }
                form.add method="post" action="/add" enctype="multipart/form-data" {
                    input type="hidden" name="subject" value=(subject);
                    label { "What it is about" input name="label" value=(label) placeholder="contract"; }
                    label { "What is true" textarea name="text" placeholder="Signed on 3 March, runs for a year" { "\n" (text) } }
                    label { "A file to keep with it" input type="file" name="file"; }
                    button.primary { "Add" }
                }
            }
            @if renames {
                details {
                    summary { "Rename" }
                    form.line method="post" action="/rename" {
                        input type="hidden" name="subject" value=(subject);
                        input name="to" value=(subject) aria-label="New name" required;
                        button { "Rename" }
                    }
                }
            }
            @if holding > 1 {
                details {
                    summary { "None of this is true any more" }
                    form.line method="post" action="/end" {
                        input type="hidden" name="subject" value=(subject);
                        button { "No longer true: all " (holding) " lines" }
                    }
                }
            }
            @if own {
                details {
                    summary.danger { "Erase everything here" }
                    div.line {
                        a.button.danger href={ "/erase?subject=" (encoded(subject)) } { "Erase…" }
                    }
                }
            }
        }
    }
}
