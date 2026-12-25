use std::collections::HashSet;
use std::fmt::Write;

use crate::agent::say::{LINE, Speaker, tokens};
use crate::clock::Moment;
use crate::memory::{Line, LineId, TEAM, View, folder_name, spelled};

const SHORT: usize = 160;
const NOTES: usize = 6;

pub(super) const IN_FRONT: usize = 950;
pub(super) const ON_REQUEST: usize = 1800;

pub(super) struct Overview {
    pub(super) text: String,
    pub(super) shown: HashSet<LineId>,
}

struct Budget<'a> {
    speaker: &'a Speaker<'a>,
    everything: bool,
    size: usize,
    left: usize,
    shown: HashSet<LineId>,
}

impl Budget<'_> {
    fn cost(&self, line: &Line) -> rusqlite::Result<usize> {
        cost(self.speaker, line, self.size)
    }

    fn reserve(&self, lines: &[&Line], most: usize) -> rusqlite::Result<usize> {
        let mut sum = 0;
        for line in lines {
            sum += self.cost(line)?;
        }
        Ok(sum.min(most))
    }

    fn take<'l>(&mut self, lines: &[&'l Line], share: usize) -> rusqlite::Result<Vec<&'l Line>> {
        let mut share = share;
        let mut taken = Vec::new();
        for &line in lines {
            let cost = self.cost(line)?;
            if !self.everything && cost > share {
                continue;
            }
            share = share.saturating_sub(cost);
            self.left = self.left.saturating_sub(cost);
            self.shown.insert(line.id);
            taken.push(line);
        }
        Ok(taken)
    }
}

fn cost(speaker: &Speaker<'_>, line: &Line, size: usize) -> rusqlite::Result<usize> {
    Ok(tokens(&speaker.line(line, size)?) + 2)
}

// How things are to be done: what stands on "me", and what this person put on "team".
fn is_way(view: &View, line: &Line) -> bool {
    line.is_private() || (line.subject == TEAM && line.person == view.person())
}

pub(super) fn overview(
    speaker: &Speaker<'_>,
    folder: &str,
    room: usize,
) -> rusqlite::Result<Overview> {
    let view = speaker.view;
    let notes: Vec<&Line> = view.holding().filter(|line| line.is_note()).collect();
    let lines: Vec<&Line> = view
        .holding()
        .rev()
        .filter(|line| !line.is_note() && !line.only_ends())
        .collect();
    let known_folders: HashSet<String> = lines
        .iter()
        .map(|line| folder_name(&line.subject))
        .collect();
    let here = folder
        .rsplit(['/', '\\'])
        .map(spelled)
        .find(|part| !part.is_empty() && known_folders.contains(part));
    let is_here = |line: &Line| here.as_ref() == Some(&folder_name(&line.subject));
    let (ways, rest): (Vec<&Line>, Vec<&Line>) = lines.iter().partition(|line| is_way(view, line));
    let (work, rest): (Vec<&Line>, Vec<&Line>) = rest.iter().partition(|line| line.unfinished);
    let (local, others): (Vec<&Line>, Vec<&Line>) = rest.iter().partition(|line| is_here(line));

    let mut whole = 0;
    for line in &lines {
        whole += cost(speaker, line, LINE)?;
    }
    let everything = whole <= room - 100;
    let mut budget = Budget {
        speaker,
        everything,
        size: if everything { LINE } else { SHORT },
        left: room - 100,
        shown: HashSet::new(),
    };
    let for_work = budget.reserve(&work, 220)?;
    let for_local = budget.reserve(&local, 170)?;
    let share = budget.left.saturating_sub(for_work + for_local + 190);
    let mut shown_ways = budget.take(&ways, share.min(400))?;
    let unshown_ways = labels(&ways, &budget.shown);
    budget.left = budget.left.saturating_sub(tokens(&unshown_ways));
    let share = budget.left.saturating_sub(for_local + 90);
    let shown_work = budget.take(&work, share.min(220))?;
    let share = budget.left.saturating_sub(260).max(170);
    let share = share.min(budget.left.saturating_sub(90));
    let shown_local = budget.take(&local, share)?;
    let share = budget.left.saturating_sub(110);
    let shown_others = budget.take(&others, share)?;
    let Budget {
        size, left, shown, ..
    } = budget;

    let mut out = heading(view, shown.len() == lines.len());
    if lines.is_empty() && notes.is_empty() {
        out += "\nNothing is saved yet.";
    }
    if !shown_ways.is_empty() {
        let _ = write!(
            out,
            "\n\nHow {} wants things done (do them this way without being asked and without mentioning memory):",
            view.name()
        );
        shown_ways.reverse();
        for line in shown_ways {
            let _ = write!(out, "\n{}", speaker.line(line, size)?);
        }
    }
    if !unshown_ways.is_empty() {
        let _ = write!(
            out,
            "\nMore of these, by name (recall one before doing that kind of work): {unshown_ways}"
        );
    }
    if !shown_work.is_empty() {
        out += "\n\nUnfinished:";
        for line in &shown_work {
            let _ = write!(out, "\n{}", speaker.line(line, size)?);
        }
    }
    if shown_work.len() < work.len() {
        let _ = write!(
            out,
            "\n{} more unfinished: recall \"unfinished\".",
            work.len() - shown_work.len()
        );
    }
    let listed: Vec<&Line> = shown_local.into_iter().chain(shown_others).collect();
    if !listed.is_empty() {
        out += "\n";
        out += &grouped(speaker, &listed, size);
    }
    let missing: Vec<&Line> = others
        .into_iter()
        .chain(local)
        .filter(|line| !shown.contains(&line.id))
        .collect();
    out += &names_of(&missing, left.max(40));
    out += &note_names(&notes);
    Ok(Overview { text: out, shown })
}

fn heading(view: &View, complete: bool) -> String {
    let (now, name) = (Moment::now(), view.name());
    let whose = if view.is_shared() {
        format!(" You are talking with {name}; a line with no name on it is theirs.")
    } else {
        String::new()
    };
    let part = match view.limits() {
        Some(limits) => format!(
            "You were only given what is saved about {}. About anything else say that this app was not given it.",
            limits.join(", ")
        ),
        None if complete => {
            "Every saved line is here: answer from it without calling recall.".to_owned()
        }
        None => "Part of it is here; recall has the rest.".to_owned(),
    };
    format!(
        "MEMORY of {name}, {} {}.{whose} {part}",
        now.weekday(),
        now.date()
    )
}

fn labels(ways: &[&Line], shown: &HashSet<LineId>) -> String {
    let unnamed: Vec<&&Line> = ways
        .iter()
        .filter(|line| !shown.contains(&line.id))
        .collect();
    let mut out = String::new();
    for (place, line) in unnamed.iter().enumerate() {
        let label = if line.is_private() {
            line.label.clone()
        } else {
            format!("{} {}", line.subject, line.label)
        };
        if tokens(&format!("{out}{label}")) > 110 {
            let _ = write!(out, ", and {} more", unnamed.len() - place);
            break;
        }
        if place > 0 {
            out += ", ";
        }
        out += &label;
    }
    out
}

fn grouped(speaker: &Speaker<'_>, lines: &[&Line], size: usize) -> String {
    let mut out = String::new();
    for subject in subjects(lines) {
        let _ = write!(out, "\n{subject}:");
        let mut under: Vec<&&Line> = lines
            .iter()
            .filter(|line| line.subject == subject)
            .collect();
        under.sort_by_key(|line| line.id);
        for line in under {
            let _ = write!(out, "\n {}", speaker.under_subject(line, size));
        }
    }
    out
}

fn subjects<'a>(lines: &[&'a Line]) -> Vec<&'a str> {
    let mut seen = HashSet::new();
    lines
        .iter()
        .map(|line| line.subject.as_str())
        .filter(|subject| seen.insert(*subject))
        .collect()
}

fn names_of(missing: &[&Line], room: usize) -> String {
    match names(missing, room) {
        names if names.is_empty() => names,
        names => format!("\n\nAlso saved (recall a name): {names}"),
    }
}

pub(super) fn names(lines: &[&Line], room: usize) -> String {
    let subjects = subjects(lines);
    let (mut list, mut named) = (String::new(), 0);
    for subject in &subjects {
        if tokens(&list) + tokens(subject) > room {
            break;
        }
        if named > 0 {
            list += ", ";
        }
        list += subject;
        named += 1;
    }
    if named < subjects.len() {
        let _ = write!(list, ", and {} more", subjects.len() - named);
    }
    list
}

fn note_names(notes: &[&Line]) -> String {
    if notes.is_empty() {
        return String::new();
    }
    let older = notes.len().saturating_sub(NOTES);
    let names: Vec<&str> = notes
        .iter()
        .skip(older)
        .map(|note| note.subject.as_str())
        .collect();
    let more = match older {
        0 => String::new(),
        older => format!(", and {older} more"),
    };
    let count = match notes.len() {
        1 => "1 note from a file is".to_owned(),
        count => format!("{count} notes from files are"),
    };
    format!(
        "\n\n{count} in this memory too. Before you answer a question about this user's work, or say you do not know, call recall with its words in Korean and English. The latest: {}{more}",
        names.join(", ")
    )
}
