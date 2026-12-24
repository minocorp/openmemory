// Everything that holds and is not news.
use maud::{Html as Markup, html};

use crate::memory::{Line, ME, TEAM};
use crate::told::{ENDED, title, value};
use crate::web::Screen;
use crate::web::home::{by_subject, group, name, undo_of};
use crate::web::long::some_then_more;
use crate::web::news::News;
use crate::web::pieces::{brief, label_of, link, plural};

const RULES: (usize, usize) = (5, 25);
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
    pub(super) fn of(screen: &'a Screen<'_>, news: &News<'a>, added: &[&Line]) -> Self {
        let mut rest = Self {
            rules: Vec::new(),
            work: Vec::new(),
            facts: Vec::new(),
            files: 0,
            total: 0,
        };
        let fresh: std::collections::HashSet<_> = news
            .changed
            .iter()
            .chain(added)
            .map(|line| line.id)
            .collect();
        for line in screen.view.holding().rev() {
            if line.text == ENDED || fresh.contains(&line.id) {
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

    pub(super) fn show(
        &self,
        screen: &Screen<'_>,
        news: &News<'_>,
        visited: bool,
        headed: bool,
    ) -> Markup {
        let row = |line: &Line, lead: &str| {
            brief(&screen.view, line, lead, value(line), &undo_of(news, line))
        };
        let all = |more: usize| html! { p { a href="/all" { "Everything (" (more) " more)" } } };
        let listed = |heading: Markup, lines: &[&Line], with_subject: bool| {
            let draw = |lines: &[&Line]| {
                html! {
                    @for &line in lines {
                        @if with_subject {
                            (row(line, &format!("{} · {}", title(&line.subject), line.label)))
                        } @else {
                            (row(line, &label_of(line)))
                        }
                    }
                }
            };
            html! {
                @if !lines.is_empty() {
                    (group(&heading, &some_then_more(lines, RULES.0, RULES.1, draw, all)))
                }
            }
        };
        let (own, shared): (Vec<&Line>, Vec<&Line>) =
            self.rules.iter().partition(|line| line.subject == ME);
        let rules = |heading: &str, subject: &str| {
            html! { a.name href=(link(subject)) { (heading) } }
        };
        let known = |groups: &[(&str, Vec<&Line>)]| {
            html! {
                @for (subject, lines) in groups {
                    (group(&name(subject), &html! {
                        @for &line in lines.iter().take(IN_GROUP) {
                            (row(line, &label_of(line)))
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
        // Files are read when something asks for them, so that thousands do not crowd out the rest.
        let files = html! {
            @if self.files > 0 {
                (group(&html! { b { "From files" } }, &html! {
                    a.dim href="/all?files=true" { (plural(self.files, "file")) ", found by search" }
                }))
            }
        };
        html! {
            @if self.total == 0 { (files) }
            @else {
                @if visited { h2 id="rest" { (self.total) " unchanged" } }
                @else if !headed { h2 id="rest" { "What your agents know" } }
                (listed(rules("How you want things done", ME), &own, false))
                (listed(rules("How the team works", TEAM), &shared, false))
                (listed(html! { b { "Unfinished" } }, &self.work, true))
                (some_then_more(&groups, SUBJECTS.0, SUBJECTS.1, known, subjects))
                (files)
            }
        }
    }
}
