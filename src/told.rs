use crate::clock::{Moment, today};
use crate::memory::{ENDED, IMPORT, Line, ME, TEAM, View, WEB};

pub(crate) fn capitalized(text: &str) -> String {
    let mut chars = text.chars();
    chars.next().map_or_else(String::new, |first| {
        first.to_uppercase().chain(chars).collect()
    })
}

pub(crate) fn plural(count: usize, word: &str) -> String {
    let s = if count == 1 { "" } else { "s" };
    format!("{count} {word}{s}")
}

pub(crate) fn title(subject: &str) -> &str {
    match subject {
        ME => "About you",
        TEAM => "Team",
        other => other,
    }
}

pub(crate) fn date(at: Moment) -> String {
    if at.date().year() == today().year() {
        at.day_and_month()
    } else {
        format!("{} {}", at.day_and_month(), at.date().year())
    }
}

pub(crate) fn value(line: &Line) -> &str {
    if line.text == ENDED {
        "No longer true."
    } else {
        &line.text
    }
}

// Who said it, to what, and when. `you` is what the reader is called.
pub(crate) fn told(view: &View, line: &Line, you: &str) -> String {
    let who = if line.person == view.person() {
        you.to_owned()
    } else {
        capitalized(view.name_of(line.person))
    };
    let at = date(line.at);
    match &*line.agent {
        IMPORT => format!("From a file, {at}"),
        WEB => format!("{who}, on this page, {at}"),
        agent => format!("{who} told {agent}, {at}"),
    }
}
