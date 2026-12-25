use std::collections::HashMap;
use std::fmt::Write;

use crate::clock::Moment;
use crate::memory::{Change, ChangeId, Line, State, View};
use crate::told::{capitalized, title};
use crate::web::pieces::cut;

// What happened in the memory since a moment, as far as it still counts.
#[derive(Default)]
pub(super) struct News<'a> {
    pub(super) changed: Vec<&'a Line>,
    pub(super) fresh: Vec<&'a Line>,
    pub(super) brought: Vec<(&'a Change, usize)>,
    pub(super) forgotten: usize,
    // What each save added, for the ones that can be undone here.
    undoable: HashMap<ChangeId, Vec<&'a Line>>,
    pub(super) events: bool,
}

impl<'a> News<'a> {
    pub(super) fn since(view: &'a View, from: Moment) -> Self {
        let mut news = Self::default();
        for event in view.events() {
            news.events = true;
            if event.change.undone || event.change.at <= from {
                continue;
            }
            news.forgotten += event
                .forgot
                .iter()
                .filter(|line| line.state == State::Removed)
                .count();
            let added = event
                .added
                .iter()
                .filter(|line| line.state != State::Removed);
            let (notes, said): (Vec<&&Line>, Vec<&&Line>) = added.partition(|line| line.is_note());
            if view.may_turn(event.change.id) {
                let said = said.iter().map(|line| **line).collect();
                news.undoable.insert(event.change.id, said);
            }
            if !notes.is_empty() {
                news.brought.push((event.change, notes.len()));
            }
            for &line in said.into_iter().filter(|line| line.is_now()) {
                if view.ended(line).any(|old| old.text != line.text) {
                    news.changed.push(line);
                } else {
                    news.fresh.push(line);
                }
            }
        }
        news
    }

    // The label of the undo button on a line, which says what else it takes along.
    pub(super) fn undo(&self, line: &Line) -> Option<String> {
        let mut others = self
            .undoable
            .get(&line.change)?
            .iter()
            .filter(|other| other.id != line.id);
        let Some(first) = others.next() else {
            return Some("Undo".to_owned());
        };
        let named = if first.subject == line.subject {
            capitalized(&first.label)
        } else if first.label == line.label {
            title(&first.subject).to_owned()
        } else {
            format!("{} · {}", title(&first.subject), first.label)
        };
        let (start, long) = cut(&named, 32);
        let mut label = format!("Undo, also {start}{}", if long { "…" } else { "" });
        match others.count() {
            0 => {}
            more => {
                write!(label, " and {more} more").ok();
            }
        }
        Some(label)
    }
}
