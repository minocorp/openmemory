// The parts that pages are made of: one line of memory, and what can be done with it.
use maud::{Html, html};
use regex::{Regex, RegexBuilder};
use url::form_urlencoded::byte_serialize;

use crate::memory::{ChangeId, ENDED, IMPORT, Line, State, Turn, View, WEB};
use crate::told::{capitalized, date, title, told, value};

const LONG_TEXT: usize = 2000;
pub(super) const LONG_BRIEF: usize = 600;
const WAS: usize = 200;
const PROSE: usize = 120;

pub(super) fn encoded(text: &str) -> String {
    byte_serialize(text.as_bytes()).collect()
}

pub(super) fn link(subject: &str) -> String {
    format!("/s?name={}", encoded(subject))
}

pub(super) fn label_of(line: &Line) -> String {
    let mut label = capitalized(&line.label);
    if line.unfinished {
        label.push_str(", unfinished");
    }
    label
}

pub(crate) fn plural(count: usize, word: &str) -> String {
    let s = if count == 1 { "" } else { "s" };
    format!("{count} {word}{s}")
}

// The first characters of a text, and whether that left some out.
pub(super) fn cut(text: &str, most: usize) -> (&str, bool) {
    match text.char_indices().nth(most) {
        Some((end, _)) => (text.get(..end).unwrap_or(text), true),
        None => (text, false),
    }
}

// What a Markdown file says, without its marks and without the fields on top of it.
pub(super) fn plain(text: &str) -> String {
    let fields = text
        .strip_prefix("---\n")
        .and_then(|rest| rest.split_once("\n---\n"));
    let body = fields.map_or(text, |(_, body)| body);
    let bare: String = body.chars().filter(|c| !"*`[]".contains(*c)).collect();
    let words = bare.split_whitespace();
    words
        .filter(|word| word.contains(|c: char| !"#>-=|".contains(c)))
        .collect::<Vec<_>>()
        .join(" ")
}

pub(super) fn change_link(line: &Line, class: Option<&str>) -> Html {
    html! {
        @if !line.is_note() {
            a class=[class] href={ (link(&line.subject)) "&change=" (line.id) }
                aria-label={ "Change " (title(&line.subject)) " " (line.label) } { "Change" }
        }
    }
}

pub(super) fn file_link(line: &Line) -> Html {
    html! {
        @if let Some(filename) = &line.filename {
            div { a href={ "/file?id=" (line.id) } { (filename) } }
        }
    }
}

pub(super) fn undo_button(change: ChangeId, label: &str, about: &str) -> Html {
    turn_button(change, label, about, Turn::Undone)
}

pub(super) fn turn_button(change: ChangeId, label: &str, about: &str, to: Turn) -> Html {
    html! {
        form method="post" action="/undo" {
            input type="hidden" name="change" value=(change);
            @if to == Turn::Standing { input type="hidden" name="back" value="1"; }
            button aria-label={ (label) ": " (about) } { (label) }
        }
    }
}

pub(super) fn by(view: &View, line: &Line, actions: &Html) -> Html {
    html! { div.by { span { (told(view, line, "You")) } (actions) } }
}

#[derive(Default)]
pub(super) struct Marks(Option<Regex>);

impl Marks {
    pub(super) fn new(query: &str) -> Self {
        let terms: Vec<String> = query
            .split_whitespace()
            .filter(|term| term.chars().count() > 1)
            .take(20)
            .map(regex::escape)
            .collect();
        if terms.is_empty() {
            return Self::default();
        }
        Self(
            RegexBuilder::new(&terms.join("|"))
                .case_insensitive(true)
                .build()
                .ok(),
        )
    }

    // Where a word first stands in a text, however it is written.
    pub(super) fn first(word: &str, text: &str) -> Option<usize> {
        let word = RegexBuilder::new(&regex::escape(word))
            .case_insensitive(true)
            .build()
            .ok()?;
        word.find(text).map(|found| found.start())
    }

    pub(super) fn show(&self, text: &str) -> Html {
        let mut pieces = Vec::new();
        let mut end = 0;
        for found in self.0.iter().flat_map(|terms| terms.find_iter(text)) {
            pieces.push((text.get(end..found.start()).unwrap_or_default(), false));
            pieces.push((found.as_str(), true));
            end = found.end();
        }
        pieces.push((text.get(end..).unwrap_or_default(), false));
        html! {
            @for (piece, marked) in pieces {
                @if marked { mark { (piece) } } @else { (piece) }
            }
        }
    }
}

// Since when a line no longer holds, for one that does not.
pub(super) fn fate(view: &View, line: &Line) -> Option<String> {
    match line.state {
        State::Over => view
            .enders(line)
            .last()
            .map(|by| format!("Until {}", date(by.at))),
        State::Wrong => Some("Saved wrong".to_owned()),
        State::Now | State::Removed => None,
    }
}

// One entry of a subject: its label, what it says, who said it and what can be done.
pub(super) struct Row<'a> {
    pub(super) line: &'a Line,
    pub(super) lead: String,
    pub(super) text: &'a str,
    pub(super) marks: &'a Marks,
    pub(super) under: Html,
    pub(super) source: String,
    pub(super) history: Html,
    pub(super) actions: Html,
}

impl<'a> Row<'a> {
    pub(super) fn of(view: &View, line: &'a Line, marks: &'a Marks) -> Self {
        let told = told(view, line, "You");
        let source = match fate(view, line) {
            Some(fate) => format!("{fate} · {told}"),
            None => told,
        };
        Self {
            line,
            lead: label_of(line),
            text: value(line),
            marks,
            under: Html::default(),
            source,
            history: Html::default(),
            actions: change_link(line, None),
        }
    }

    pub(super) fn show(self) -> Html {
        let line = self.line;
        let (start, long) = cut(self.text, LONG_TEXT);
        let dim = line.is_past() || line.text == ENDED;
        // A value of a few words is read at a glance; a paragraph is set as text.
        let prose = self.text.chars().nth(PROSE).is_some();
        html! {
            div.item.past[dim].prose[prose] id={ "l" (line.id) } {
                dt { (self.marks.show(&self.lead)) }
                dd.what {
                    p.value { (self.marks.show(start)) @if long { "…" } }
                    @if long {
                        details { summary { "Show all of it" } p.value { (self.text) } }
                    }
                    (file_link(line))
                    (self.under)
                    p.source { (self.source) }
                    (self.history)
                }
                dd.act { (self.actions) }
            }
        }
    }
}

// Agents often give a reason that the line already says.
fn repeats(why: &str, text: &str) -> bool {
    let words = |text: &str| -> Vec<String> {
        text.to_lowercase()
            .split(|c: char| !c.is_alphanumeric())
            .filter(|word| !word.is_empty())
            .map(str::to_owned)
            .collect()
    };
    let said: std::collections::HashSet<String> = words(text).into_iter().collect();
    let reason = words(why);
    reason.iter().filter(|word| !said.contains(*word)).count() * 3 < reason.len()
}

pub(super) fn reason(line: &Line) -> Html {
    html! {
        @if let Some(why) = &line.why && !repeats(why, &line.text) {
            p.dim { "Why: " (why) }
        }
    }
}

// Who said it, to what, and when, in the few words that fit beside a line.
pub(super) fn said(view: &View, line: &Line) -> String {
    let agent = match &*line.agent {
        IMPORT => "File",
        WEB => "This page",
        agent => agent,
    };
    let at = date(line.at);
    if line.person == view.person() || &*line.agent == IMPORT {
        format!("{agent}, {at}")
    } else {
        format!("{}, {agent}, {at}", capitalized(view.name_of(line.person)))
    }
}

// A line in full beside its source; `was` adds what it replaced.
pub(super) fn fact(
    view: &View,
    line: &Line,
    lead: &Html,
    source: &str,
    was: bool,
    actions: &Html,
) -> Html {
    let (shown, long) = cut(value(line), LONG_BRIEF);
    html! {
        div.fact {
            div.head {
                div.lead { (lead) }
                div.by { span { (source) } (actions) (change_link(line, None)) }
            }
            div.body {
                p { (shown) @if long { "… " a href={ (link(&line.subject)) "#l" (line.id) } { "Read all" } } }
                @if was {
                    @for old in view.ended(line).filter(|old| old.state == State::Over && old.text != line.text) {
                        @let (start, long) = cut(&old.text, WAS);
                        p.was { "Was: " (start) @if long { "…" } }
                    }
                }
                (file_link(line))
            }
        }
    }
}

// A line with its source in view, cut by the height it takes; one tap shows all of it and what can be done.
pub(super) fn brief(view: &View, line: &Line, lead: &str, text: &str, actions: &Html) -> Html {
    let (shown, long) = cut(text, LONG_BRIEF);
    html! {
        details.brief {
            summary {
                b { (lead) }
                span.text { (shown) @if long { "…" } }
                span.said { (said(view, line)) }
            }
            @if long { a href={ (link(&line.subject)) "#l" (line.id) } { "Read all" } }
            (reason(line))
            (file_link(line))
            (by(view, line, &html! { (actions) (change_link(line, None)) }))
        }
    }
}
