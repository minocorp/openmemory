// What holds in a memory, in the zip file that takes it to another one.
use std::collections::{HashMap, HashSet};
use std::io::{Read, Seek};

use serde::{Deserialize, Serialize};
use zip::ZipArchive;

use crate::bring::{Brought, IMPORT_BYTES, Reason};
use crate::clock::Moment;
use crate::memory::{
    IMPORT, Line, NAME, NewLine, Told, View, Writing, one_line, reserved, secret_in, shortened,
    spelled,
};

pub(crate) const FACTS: &str = "openmemory.json";

#[derive(Debug, Default, Serialize, Deserialize)]
pub(crate) struct Facts {
    // The files of the zip that say the same for people.
    pub(crate) pages: HashSet<String>,
    pub(crate) facts: Vec<Fact>,
}

#[derive(Debug, Serialize, Deserialize)]
pub(crate) struct Fact {
    subject: String,
    label: String,
    text: String,
    why: Option<String>,
    unfinished: bool,
    agent: String,
    at: String,
}

impl Fact {
    pub(crate) fn of(view: &View, line: &Line) -> Self {
        // In another memory whoever brings a line has said it, so its why names who did.
        let by = (line.person != view.person())
            .then(|| format!("said by {}", view.name_of(line.person)));
        let why: Vec<String> = line.why.clone().into_iter().chain(by).collect();
        Self {
            subject: line.subject.clone(),
            label: line.label.clone(),
            text: line.text.clone(),
            why: (!why.is_empty()).then(|| why.join(", ")),
            unfinished: line.unfinished,
            agent: line.agent.to_string(),
            at: line.at.to_string(),
        }
    }
}

impl Facts {
    // A zip of notes has none.
    pub(crate) fn within<R: Read + Seek>(archive: &mut ZipArchive<R>) -> Self {
        archive
            .by_name(FACTS)
            .ok()
            .and_then(|file| serde_json::from_reader(file.take(IMPORT_BYTES)).ok())
            .unwrap_or_default()
    }

    pub(super) fn bring(
        &self,
        writing: &mut Writing<'_>,
        view: &View,
        out: &mut Brought,
    ) -> rusqlite::Result<()> {
        let mut names: HashMap<String, &str> = HashMap::new();
        let mut held = HashSet::new();
        for line in view.holding().filter(|line| !line.is_note()) {
            names.entry(spelled(&line.subject)).or_insert(&line.subject);
            held.insert((spelled(&line.subject), spelled(&line.label), &*line.text));
        }
        let now = Moment::now();
        for fact in &self.facts {
            let (subject, label) = (spelled(&fact.subject), spelled(&fact.label));
            let empty = subject.is_empty() || label.is_empty() || fact.text.is_empty();
            if empty || fact.agent == IMPORT || !view.may_write(&fact.subject) {
                continue;
            }
            let why = fact.why.as_deref();
            let said = format!("{}: {}\n{}", fact.label, fact.text, why.unwrap_or_default());
            if secret_in(&said).is_some() {
                out.leave(format!("{} · {}", fact.subject, fact.label), Reason::Secret);
                continue;
            }
            if !held.insert((subject.clone(), label, &*fact.text)) {
                out.unchanged += 1;
                continue;
            }
            let known = names.get(&subject).copied().unwrap_or(&fact.subject);
            let line = NewLine {
                subject: reserved(&fact.subject).unwrap_or(known),
                label: &fact.label,
                text: &fact.text,
                why,
                unfinished: fact.unfinished,
                told: Some(Told {
                    agent: shortened(one_line(&fact.agent), NAME),
                    at: fact.at.parse().map_or(now, |at: Moment| at.min(now)),
                }),
                ..NewLine::default()
            };
            writing.add_without_refresh(&line, None)?;
            out.facts += 1;
        }
        Ok(())
    }
}
