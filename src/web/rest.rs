// Everything that holds and is not shown as news.
use std::collections::HashSet;

use maud::{Html as Markup, html};

use crate::memory::{Line, LineId, ME, TEAM};
use crate::told::{ENDED, capitalized, title, value};
use crate::web::Screen;
use crate::web::home::{brought, by_subject, group, name, undo_of};
use crate::web::long::some_then_more;
use crate::web::news::News;
use crate::web::pieces::{brief, fact, label_of, link, plural, said};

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

    pub(super) fn counted(&self) -> String {
        let things: HashSet<&str> = self
            .work
            .iter()
            .chain(&self.facts)
            .map(|line| line.subject.as_str())
            .collect();
        counted(self.total, things.len())
    }

    // What has not changed since the last visit, a tap away from all of it.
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
            (self.files())
        }
    }

    pub(super) fn in_full(&self, screen: &Screen<'_>, news: &News<'_>) -> Markup {
        let changed: HashSet<LineId> = news.changed.iter().map(|line| line.id).collect();
        let row = |line: &Line, place: Place| {
            let lead = match place {
                Place::Subject => html! { b { (label_of(line)) } },
                Place::Unfinished => {
                    html! { (name(&line.subject)) " " span.label { (capitalized(&line.label)) } }
                }
            };
            let was = changed.contains(&line.id);
            let undo = if was {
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
                (brought(screen, news))
                (self.files())
            }
        }
    }

    // How you want things done, what is unfinished, then everything by subject.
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
            (listed(own_heading("How you want things done", ME), &own, Place::Subject))
            (listed(own_heading("How the team works", TEAM), &shared, Place::Subject))
            (listed(html! { b { "Unfinished" } }, &self.work, Place::Unfinished))
            (some_then_more(&groups, SUBJECTS.0, SUBJECTS.1, known, subjects))
        }
    }

    // Files are read when something asks for them, so that thousands do not crowd out the rest.
    fn files(&self) -> Markup {
        html! {
            @if self.files > 0 {
                (group(&html! { b { "From files" } }, &html! {
                    a.dim href="/all?files=true" { (plural(self.files, "file")) ", found by search" }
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

pub(super) fn counted(facts: usize, things: usize) -> String {
    let facts = plural(facts, "fact");
    if things == 0 {
        facts
    } else {
        format!("{facts} about {}", plural(things, "thing"))
    }
}
