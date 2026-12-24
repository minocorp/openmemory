// The parts that pages are made of: one line of memory, and what can be done with it.
use maud::{Html, html};
use regex::{Regex, RegexBuilder};
use url::form_urlencoded::byte_serialize;

use crate::memory::{ChangeId, Line, State, View};
use crate::told::{capitalized, date, told, value};

const LONG_TEXT: usize = 2000;
pub(super) const LONG_BRIEF: usize = 600;
const BRIEF_START: usize = 100;
const BRIEF_MOST: usize = 200;

pub(super) fn link(subject: &str) -> String {
    let name: String = byte_serialize(subject.as_bytes()).collect();
    format!("/s?name={name}")
}

pub(super) fn label_of(line: &Line) -> String {
    let mut label = capitalized(&line.label);
    if line.unfinished {
        label.push_str(", unfinished");
    }
    label
}

pub(super) fn plural(count: usize, word: &str) -> String {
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

pub(super) fn change_link(line: &Line, class: Option<&str>) -> Html {
    html! {
        @if !line.is_note() {
            a class=[class] href={ (link(&line.subject)) "&change=" (line.id) }
                aria-label={ "Change " (line.label) } { "Change" }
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
    html! {
        form method="post" action="/undo" {
            input type="hidden" name="change" value=(change);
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

// One line of memory in full: its label and value, then who said it and what can be done.
pub(super) struct Row<'a> {
    pub(super) line: &'a Line,
    pub(super) lead: String,
    pub(super) text: &'a str,
    pub(super) marks: &'a Marks,
    pub(super) under: Html,
    pub(super) actions: Html,
}

impl<'a> Row<'a> {
    pub(super) fn of(line: &'a Line, marks: &'a Marks) -> Self {
        Self {
            line,
            lead: label_of(line),
            text: value(line),
            marks,
            under: Html::default(),
            actions: change_link(line, None),
        }
    }

    pub(super) fn show(self, view: &View) -> Html {
        let line = self.line;
        let over = line.state == State::Over;
        let until = over
            .then(|| view.enders(line).last())
            .flatten()
            .map(|by| date(by.at));
        let (start, long) = cut(self.text, LONG_TEXT);
        html! {
            li.row.past[over] id={ "l" (line.id) } {
                div {
                    p { b { (self.marks.show(&self.lead)) } " " (self.marks.show(start)) @if long { "…" } }
                    @if long {
                        details { summary { "Show all of it" } p { (self.text) } }
                    }
                    (file_link(line))
                    (self.under)
                }
                div.by {
                    span {
                        @if let Some(until) = until { "Until " (until) " · " }
                        (told(view, line, "You"))
                    }
                    (self.actions)
                }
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

// Where the first sentence of a long text ends.
fn first_stop(text: &str) -> Option<usize> {
    let mut before = ' ';
    let mut chars = text.char_indices().peekable();
    let mut count = 0;
    while let Some((at, c)) = chars.next() {
        count += 1;
        let spaced = chars.peek().is_some_and(|(_, next)| next.is_whitespace());
        let stop = matches!(c, '.' | '!' | '?' | ';') || (c == ':' && before != ' ');
        if count > 20 && spaced && stop {
            return Some(at + c.len_utf8());
        }
        before = c;
    }
    None
}

fn split_start(text: &str) -> (&str, &str) {
    let (short, long) = cut(text, BRIEF_START);
    if !long {
        return (short, "");
    }
    let end = first_stop(text).unwrap_or(text.len());
    let start = text.get(..end).unwrap_or(text);
    let (start, _) = cut(start, BRIEF_MOST);
    (start, text.get(start.len()..).unwrap_or_default())
}

// A long line up to its first stop; one tap opens the rest, the source and what can be done.
pub(super) fn brief(view: &View, line: &Line, lead: &str, text: &str, actions: &Html) -> Html {
    let (start, rest) = split_start(text);
    let (shown, long) = cut(rest, LONG_BRIEF);
    html! {
        details.brief {
            summary {
                span { b { (lead) } " " (start) @if !rest.is_empty() { i { "\u{a0}…" } } }
            }
            @if !rest.is_empty() {
                p { (shown) @if long { "… " a href={ (link(&line.subject)) "#l" (line.id) } { "Read all" } } }
            }
            (file_link(line))
            (by(view, line, &html! { (actions) (change_link(line, None)) }))
        }
    }
}
