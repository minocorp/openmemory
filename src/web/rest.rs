// Everything that holds and is not news.
use maud::{Html as Markup, html};

use crate::memory::{Line, ME, TEAM};
use crate::told::{ENDED, value};
use crate::web::Screen;
use crate::web::home::{GROUPS, by_subject, group, name};
use crate::web::long::some_then_more;
use crate::web::news::News;
use crate::web::pieces::{brief, label_of, link, plural};

const RULES: (usize, usize) = (5, 25);
const IN_GROUP: usize = 3;
pub(super) struct Rest<'a> {
    rules: Vec<&'a Line>,
    work: Vec<&'a Line>,
    facts: Vec<&'a Line>,
    files: usize,
    pub(super) total: usize,
}

impl<'a> Rest<'a> {
    pub(super) fn of(screen: &'a Screen<'_>, news: &News<'a>) -> Self {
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
            .chain(&news.fresh)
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

    pub(super) fn show(&self, screen: &Screen<'_>) -> Markup {
        let all = |more: usize| html! { p { a href="/all" { "Everything (" (more) " more)" } } };
        let short = |heading: &str, lines: &[&Line], with_subject: bool| {
            let draw = |lines: &[&Line]| {
                html! {
                    @for &line in lines {
                        @let lead = if with_subject {
                            format!("{} · {}", line.subject, line.label)
                        } else {
                            crate::told::capitalized(&line.label)
                        };
                        (brief(&screen.view, line, &lead, value(line), &Markup::default()))
                    }
                }
            };
            html! {
                @if !lines.is_empty() {
                    (group(
                        &html! { b { (heading) } " " span.dim { (lines.len()) } },
                        &some_then_more(lines, RULES.0, RULES.1, draw, all),
                    ))
                }
            }
        };
        let known = |groups: &[(&str, Vec<&Line>)]| {
            html! {
                @for (subject, lines) in groups {
                    (group(&name(subject), &html! {
                        @for &line in lines.iter().take(IN_GROUP) {
                            (brief(&screen.view, line, &label_of(line), value(line), &Markup::default()))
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
                h2 id="rest" { (self.total) " unchanged" }
                (short("How you want things done", &self.rules, false))
                (short("Unfinished", &self.work, true))
                (some_then_more(&groups, GROUPS.0, GROUPS.1, known, subjects))
                (files)
            }
        }
    }
}
