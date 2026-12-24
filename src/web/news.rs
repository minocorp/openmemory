use std::collections::HashMap;

use crate::clock::Moment;
use crate::memory::{Change, ChangeId, Line, State, View};

// What happened in the memory since a moment, as far as it still counts.
#[derive(Default)]
pub(super) struct News<'a> {
    pub(super) changed: Vec<&'a Line>,
    pub(super) fresh: Vec<&'a Line>,
    pub(super) brought: Vec<(&'a Change, usize)>,
    pub(super) forgotten: usize,
    // How many lines each save added, for the ones that can be undone here.
    undoable: HashMap<ChangeId, usize>,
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
            if view.may_toggle(event.change.id) {
                news.undoable.insert(event.change.id, said.len());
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

    pub(super) fn holds(&self, line: &Line) -> bool {
        self.changed
            .iter()
            .chain(&self.fresh)
            .any(|new| new.id == line.id)
    }

    // The label of the undo button, if this reader may undo the save.
    pub(super) fn undo(&self, change: ChangeId) -> Option<String> {
        self.undoable.get(&change).map(|&lines| {
            if lines > 1 {
                format!("Undo all {lines}")
            } else {
                "Undo".to_owned()
            }
        })
    }
}
