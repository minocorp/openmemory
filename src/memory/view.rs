use std::collections::{BTreeSet, HashMap, HashSet, VecDeque};
use std::sync::Arc;

use crate::memory::line::{Change, ChangeId, Line, LineId, ME, PersonId, State};
use crate::memory::snapshot::Snapshot;
use crate::memory::words::spelled;

#[derive(Debug, Clone)]
pub(crate) struct Viewer {
    pub(crate) person: PersonId,
    pub(crate) limits: Option<Vec<String>>,
}

impl Viewer {
    pub(crate) fn may_see(&self, subject: &str, person: PersonId) -> bool {
        match &self.limits {
            Some(subjects) => subject != ME && subjects.iter().any(|limit| covers(limit, subject)),
            None => subject != ME || person == self.person,
        }
    }
}

fn covers(limit: &str, subject: &str) -> bool {
    let (limit, subject) = (spelled(limit), spelled(subject));
    subject
        .strip_prefix(&limit)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

#[derive(Debug, Clone)]
pub(crate) struct View {
    pub(super) viewer: Viewer,
    pub(super) snapshot: Arc<Snapshot>,
}

#[derive(Debug)]
pub(crate) struct Past<'a> {
    pub(crate) line: &'a Line,
    pub(crate) by: &'a Line,
}

#[derive(Debug)]
pub(crate) struct Event<'a> {
    pub(crate) change: &'a Change,
    pub(crate) added: Vec<&'a Line>,
    pub(crate) forgot: Vec<&'a Line>,
}

impl View {
    pub(crate) fn person(&self) -> PersonId {
        self.viewer.person
    }

    pub(crate) fn name(&self) -> &str {
        self.name_of(self.viewer.person)
    }

    pub(crate) fn name_of(&self, person: PersonId) -> &str {
        self.snapshot.name_of(person)
    }

    pub(crate) fn limits(&self) -> Option<&[String]> {
        self.viewer.limits.as_deref()
    }

    pub(crate) fn may_write(&self, subject: &str) -> bool {
        self.viewer.may_see(subject, self.viewer.person)
    }

    pub(super) fn sees(&self, line: &Line) -> bool {
        self.viewer.may_see(&line.subject, line.person)
    }

    // Everything ever said that this viewer may see, what was undone or forgotten too.
    pub(crate) fn said(&self) -> impl DoubleEndedIterator<Item = &Line> {
        self.snapshot.lines().iter().filter(|line| self.sees(line))
    }

    pub(super) fn hides_lines(&self) -> bool {
        self.snapshot.lines().iter().any(|line| !self.sees(line))
    }

    pub(crate) fn lines(&self) -> impl DoubleEndedIterator<Item = &Line> {
        self.said().filter(|line| line.state != State::Removed)
    }

    pub(crate) fn holding(&self) -> impl DoubleEndedIterator<Item = &Line> {
        self.said().filter(|line| line.is_now())
    }

    // What a connection can be limited to.
    pub(crate) fn shared_subjects(&self) -> BTreeSet<String> {
        self.holding()
            .filter(|line| !line.is_private() && !line.is_note())
            .map(|line| line.subject.clone())
            .collect()
    }

    pub(crate) fn get(&self, id: LineId) -> Option<&Line> {
        self.snapshot.line(id).filter(|line| self.sees(line))
    }

    fn visible<'a>(&'a self, ids: &'a [LineId]) -> impl Iterator<Item = &'a Line> {
        ids.iter().filter_map(|&id| self.get(id))
    }

    pub(crate) fn ended<'a>(&'a self, line: &'a Line) -> impl Iterator<Item = &'a Line> {
        self.visible(&line.ended)
            .filter(|old| old.state != State::Removed)
    }

    // The line carries on from one other, and so is the same thing told anew.
    pub(crate) fn carries_on(&self, line: &Line) -> bool {
        self.ended(line).count() == 1
    }

    pub(crate) fn enders<'a>(&'a self, line: &'a Line) -> impl Iterator<Item = &'a Line> {
        self.visible(&line.enders)
            .filter(|by| by.state != State::Removed)
    }

    pub(crate) fn successors<'a>(&'a self, line: &'a Line) -> Vec<&'a Line> {
        let (mut out, mut seen, mut queue) = (Vec::new(), HashSet::new(), vec![line]);
        while let Some(next) = queue.pop() {
            if next.is_now() {
                out.push(next);
                continue;
            }
            let mut later: Vec<&Line> = self.enders(next).filter(|by| seen.insert(by.id)).collect();
            later.reverse();
            queue.append(&mut later);
        }
        out
    }

    pub(crate) fn history<'a>(&'a self, line: &'a Line) -> Vec<Past<'a>> {
        let (mut out, mut seen, mut queue) = (Vec::new(), HashSet::new(), VecDeque::from([line]));
        while let Some(by) = queue.pop_front() {
            for old in self.ended(by) {
                if seen.insert(old.id) {
                    out.push(Past { line: old, by });
                    queue.push_back(old);
                }
            }
        }
        out
    }

    pub(crate) fn whole<'a>(
        &'a self,
        line: &'a Line,
        take: impl Fn(&Line) -> bool,
    ) -> Vec<&'a Line> {
        let (mut out, mut seen, mut queue) =
            (vec![line], HashSet::from([line.id]), VecDeque::from([line]));
        while let Some(next) = queue.pop_front() {
            let undone = self
                .visible(&next.enders)
                .filter(|by| self.snapshot.is_undone(by.change));
            for other in self.visible(&next.ended).chain(undone) {
                if take(other) && seen.insert(other.id) {
                    out.push(other);
                    queue.push_back(other);
                }
            }
        }
        out
    }

    pub(crate) fn events(&self) -> Vec<Event<'_>> {
        let mut by: HashMap<ChangeId, (Vec<&Line>, Vec<&Line>)> = HashMap::new();
        for line in self.said() {
            by.entry(line.change).or_default().0.push(line);
            if let Some(change) = line.forgotten_by {
                by.entry(change).or_default().1.push(line);
            }
        }
        let mut events: Vec<Event<'_>> = by
            .into_iter()
            .filter_map(|(id, (added, forgot))| {
                Some(Event {
                    change: self.snapshot.change(id)?,
                    added,
                    forgot,
                })
            })
            .collect();
        events.sort_by_key(|event| std::cmp::Reverse(event.change.id));
        events
    }

    pub(crate) fn is_shared(&self) -> bool {
        self.snapshot
            .lines()
            .iter()
            .any(|line| !line.is_private() && line.person != self.viewer.person)
    }

    pub(crate) fn may_turn(&self, id: ChangeId) -> bool {
        self.snapshot.change(id).is_some_and(|change| {
            change.person == self.viewer.person
                || self
                    .snapshot
                    .lines()
                    .iter()
                    .filter(|line| line.change == id || line.forgotten_by == Some(id))
                    .all(|line| self.sees(line))
        })
    }
}
