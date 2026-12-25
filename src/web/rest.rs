// Everything that holds and is not shown as news.
use std::collections::HashSet;

use maud::{Html as Markup, html};

use crate::memory::{ENDED, Line, LineId, ME, TEAM};
use crate::told::{capitalized, date, plural, title, value};
use crate::web::Screen;
use crate::web::home::{by_subject, group, name, undo_of};
use crate::web::long::some_then_more;
use crate::web::news::News;
use crate::web::pieces::{brief, fact, label_of, link, said, undo_button};

const RULES: (usize, usize) = (5, 25);
// Fewer on a first visit, so that the subjects are not far down.
const FIRST_RULES: usize = 3;
const SUBJECTS: (usize, usize) = (10, 40);
const IN_GROUP: usize = 3;
pub(super) struct Rest<'a> {
    rules: Vec<&'a Line>,
    work: Vec<&'a Line>,
    facts: Vec<&'a Line>,
    files: usize,
    pub(super) total: usize,
}

impl<'a> Rest<'a> {
    pub(super) fn of(screen: &'a Screen<'_>, above: &[&Line]) -> Self {
        let mut rest = Self {
            rules: Vec::new(),
            work: Vec::new(),
            facts: Vec::new(),
            files: 0,
            total: 0,
        };
        let above: HashSet<_> = above.iter().map(|line| line.id).collect();
        for line in screen.view.holding().rev() {
            if line.text == ENDED || above.contains(&line.id) {
                continue;
            }
            if line.is_note() {
                rest.files += 1;
                continue;
            }
            rest.total += 1;
            if matches!(line.subject.as_str(), ME | TEAM) {
                rest.rules.push(line);
            } else if line.unfinished {
                rest.work.push(line);
            } else {
                rest.facts.push(line);
            }
        }
        rest
    }

    // What has not changed since the last visit, a tap away from all of it.
    pub(super) fn counted(&self) -> String {
        counted(
            self.rules
                .iter()
                .chain(&self.work)
                .chain(&self.facts)
                .copied(),
        )
    }

    pub(super) fn show(&self, screen: &Screen<'_>, news: &News<'_>) -> Markup {
        let row = |line: &Line, place: Place| {
            let lead = match place {
                Place::Subject => label_of(line),
                Place::Unfinished => format!("{} · {}", title(&line.subject), line.label),
            };
            brief(&screen.view, line, &lead, value(line), &undo_of(news, line))
        };
        html! {
            @if self.total > 0 { h2 id="rest" { (self.total) " unchanged" } }
            (self.sections(RULES.0, row))
            @if news.brought.is_empty() { (self.files(screen, news)) }
        }
    }

    pub(super) fn in_full(&self, screen: &Screen<'_>, news: &News<'_>) -> Markup {
        let changed: HashSet<LineId> = news.changed.iter().map(|line| line.id).collect();
        let last_save = news
            .changed
            .iter()
            .chain(&news.fresh)
            .map(|line| line.change)
            .max();
        let row = |line: &Line, place: Place| {
            let lead = match place {
                Place::Subject => html! { b { (label_of(line)) } },
                Place::Unfinished => {
                    html! { (name(&line.subject)) " " span.label { (capitalized(&line.label)) } }
                }
            };
            let was = changed.contains(&line.id);
            let undo = if was || Some(line.change) == last_save {
                undo_of(news, line)
            } else {
                Markup::default()
            };
            let source = said(&screen.view, line);
            fact(&screen.view, line, &lead, &source, was, &undo)
        };
        html! {
            div.known {
                (self.sections(FIRST_RULES, row))
                (self.files(screen, news))
            }
        }
    }

    // What is about you, what is unfinished, then everything by subject.
    fn sections(&self, rules: usize, row: impl Fn(&Line, Place) -> Markup) -> Markup {
        let all = |more: usize| html! { p { a href="/all" { "Everything (" (more) " more)" } } };
        let listed = |heading: Markup, lines: &[&Line], place: Place| {
            let draw = |lines: &[&Line]| {
                html! { @for &line in lines { (row(line, place)) } }
            };
            html! {
                @if !lines.is_empty() {
                    (group(&heading, &some_then_more(lines, rules, RULES.1, draw, all)))
                }
            }
        };
        let (own, shared): (Vec<&Line>, Vec<&Line>) =
            self.rules.iter().partition(|line| line.subject == ME);
        let own_heading = |heading: &str, subject: &str| {
            html! { a.name href=(link(subject)) { (heading) } }
        };
        let known = |groups: &[(&str, Vec<&Line>)]| {
            html! {
                @for (subject, lines) in groups {
                    (group(&name(subject), &html! {
                        @for &line in lines.iter().take(IN_GROUP) {
                            (row(line, Place::Subject))
                        }
                        @if lines.len() > IN_GROUP {
                            a.dim href=(link(subject)) { (lines.len() - IN_GROUP) " more" }
                        }
                    }))
                }
            }
        };
        let groups = by_subject(&self.facts);
        let subjects = |more: usize| {
            html! { p { a href="/all" { "Everything (" (plural(more, "more subject")) ")" } } }
        };
        html! {
            (listed(own_heading("About you", ME), &own, Place::Subject))
            (listed(own_heading("How the team works", TEAM), &shared, Place::Subject))
            (listed(html! { b { "Unfinished" } }, &self.work, Place::Unfinished))
            (some_then_more(&groups, SUBJECTS.0, SUBJECTS.1, known, subjects))
        }
    }

    // Everything from files in one place: the latest imports, and a way to the rest.
    // Their text is read when something asks for it, so that thousands do not crowd out the rest.
    pub(super) fn files(&self, screen: &Screen<'_>, news: &News<'_>) -> Markup {
        let brought: usize = news.brought.iter().map(|(_, files)| files).sum();
        let all = "/all?files=true";
        html! {
            @if self.files > 0 || brought > 0 {
                (group(&html! { b { "From files" } }, &html! {
                    @for &(change, files) in news.brought.iter().take(5) {
                        div.brought {
                            a href=(all) { (plural(files, "file")) " brought in" }
                            div.by {
                                span { (date(change.at)) }
                                @if screen.view.may_turn(change.id) {
                                    (undo_button(change.id, "Undo", "the files brought in"))
                                }
                            }
                        }
                    }
                    @if brought == 0 {
                        a.dim href=(all) { (plural(self.files, "file")) ", found by search" }
                    } @else if self.files > brought {
                        a.dim href=(all) { (self.files) " files in all" }
                    }
                }))
            }
        }
    }
}

#[derive(Clone, Copy)]
enum Place {
    Subject,
    Unfinished,
}

// How much there is, by the names that stand on the page.
pub(super) fn counted<'a>(lines: impl Iterator<Item = &'a Line>) -> String {
    let subjects: Vec<&str> = lines.map(|line| line.subject.as_str()).collect();
    let things: HashSet<&&str> = subjects.iter().collect();
    format!(
        "{} about {}",
        plural(subjects.len(), "fact"),
        plural(things.len(), "thing")
    )
}
