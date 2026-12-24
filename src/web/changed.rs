// What an owner has to check after a save: the value before, and the one agents act on now.
use maud::{Html, html};

use crate::memory::{Line, View};
use crate::told::value;
use crate::web::pieces::{LONG_BRIEF, by, change_link, cut, file_link, label_of, link};

fn same_start(old: &[&str], new: &[&str]) -> usize {
    old.iter()
        .zip(new)
        .take_while(|(old, new)| old == new)
        .count()
}

fn clipped(words: &[&str]) -> String {
    let text = words.join(" ");
    let (start, long) = cut(&text, LONG_BRIEF);
    if long {
        format!("{start}…")
    } else {
        start.to_owned()
    }
}

pub(super) fn changed(view: &View, line: &Line, actions: &Html) -> Html {
    let new: Vec<&str> = value(line).split_whitespace().collect();
    let olds: Vec<Vec<&str>> = view
        .ended(line)
        .filter(|old| old.text != line.text)
        .map(|old| old.text.split_whitespace().collect())
        .collect();
    let mut same = olds.first().map_or(0, |old| same_start(old, &new));
    if same >= new.len() {
        same = 0;
    }
    // A long unchanged beginning is left out, so that the change itself is in view.
    let skipped = if same > 40 { same - 8 } else { 0 };
    let (start, end) = new.split_at_checked(same).unwrap_or((&[], &new));
    let start = start.get(skipped..).unwrap_or_default();
    html! {
        li.change {
            div {
                a.name href=(link(&line.subject)) { (crate::told::title(&line.subject)) }
                div.dim { (label_of(line)) }
            }
            p.old {
                span.sr { "Before: " }
                @for (place, old) in olds.iter().enumerate() {
                    @let common = same_start(old, &new);
                    @if place > 0 { br; }
                    @if common > 3 && common < old.len() {
                        "… " (clipped(old.get(common - 1..).unwrap_or_default()))
                    } @else {
                        (clipped(old))
                    }
                }
            }
            div.now {
                p {
                    span.sr { "Now: " }
                    @if skipped > 0 { "… " }
                    @if !start.is_empty() { (start.join(" ")) " " }
                    b { (clipped(end)) }
                }
                (file_link(line))
                (by(view, line, &html! { (actions) (change_link(line, None)) }))
            }
        }
    }
}
