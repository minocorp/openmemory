use std::collections::{HashMap, HashSet};
use std::sync::{Mutex, PoisonError};

use serde::Deserialize;

use crate::agent::overview::{IN_FRONT, overview};
use crate::agent::recall::hits;
use crate::agent::say::{LINE, Speaker};
use crate::agent::words::{DISCONNECTED, REMINDER};
use crate::memory::{Line, LineId, clipped, shortened};

const MOST_SESSIONS: usize = 500;
const SESSION_ID: usize = 100;
const MOST_LINES: usize = 5;
// By name only: a large folder of notes must not crowd out what somebody said.
const MOST_NOTES: usize = 3;

#[derive(Debug, Deserialize)]
pub(crate) struct HookEvent {
    #[serde(default, rename = "hook_event_name")]
    name: String,
    #[serde(default)]
    session_id: String,
    #[serde(default)]
    cwd: String,
    #[serde(default)]
    prompt: String,
}

#[derive(Debug, Default)]
struct Session {
    since: Option<LineId>,
    shown: HashSet<LineId>,
    touched: u64,
}

#[derive(Debug, Default)]
pub(crate) struct Sessions(Mutex<(u64, HashMap<String, Session>)>);

impl Sessions {
    fn with<T>(&self, id: &str, last: Option<LineId>, work: impl FnOnce(&mut Session) -> T) -> T {
        let id = &*shortened(id.to_owned(), SESSION_ID);
        let mut held = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let (clock, sessions) = &mut *held;
        *clock += 1;
        if sessions.len() >= MOST_SESSIONS
            && !sessions.contains_key(id)
            && let Some(oldest) = sessions
                .iter()
                .min_by_key(|(_, session)| session.touched)
                .map(|(id, _)| id.clone())
        {
            sessions.remove(&oldest);
        }
        let session = sessions.entry(id.to_owned()).or_insert_with(|| Session {
            since: last,
            ..Session::default()
        });
        session.touched = *clock;
        work(session)
    }
}

impl HookEvent {
    // What an agent hears that was disconnected on the web page.
    pub(crate) fn when_disconnected(&self) -> &'static str {
        if self.name == "SessionStart" {
            DISCONNECTED
        } else {
            ""
        }
    }
}

pub(super) fn answer(
    speaker: &Speaker<'_>,
    sessions: &Sessions,
    event: &HookEvent,
) -> rusqlite::Result<String> {
    let last = speaker.view.lines().next_back().map(|line| line.id);
    if event.name == "SessionStart" {
        let front = overview(speaker, &event.cwd, IN_FRONT)?;
        sessions.with(&event.session_id, last, |session| {
            session.since = last;
            session.shown = front.shown;
        });
        return Ok(front.text);
    }
    let prompt = clipped(&event.prompt);
    let found = hits(speaker, &prompt, usize::MAX)?;
    let (news, matching, notes) = sessions.with(&event.session_id, last, |session| {
        let mut news: Vec<&Line> = speaker
            .view
            .holding()
            .rev()
            .filter(|line| Some(line.id) > session.since && !line.is_note() && !line.only_ends())
            .filter(|line| !session.shown.contains(&line.id))
            .take(MOST_LINES)
            .collect();
        news.reverse();
        session.shown.extend(news.iter().map(|line| line.id));
        let matching: Vec<&Line> = found
            .iter()
            .filter(|hit| !hit.line.is_note() && !hit.line.only_ends())
            .take(2 * MOST_LINES)
            .filter(|hit| hit.cover > 0.2 && !session.shown.contains(&hit.line.id))
            .take(MOST_LINES)
            .map(|hit| hit.line)
            .collect();
        let notes: Vec<&Line> = found
            .iter()
            .filter(|hit| hit.line.is_note() && hit.cover >= 0.5)
            .filter(|hit| !session.shown.contains(&hit.line.id))
            .take(MOST_NOTES)
            .map(|hit| hit.line)
            .collect();
        let shown = matching.iter().chain(&notes);
        session.shown.extend(shown.map(|line| line.id));
        (news, matching, notes)
    });
    let mut out = Vec::new();
    if !news.is_empty() {
        out.push("Saved since this session began:".to_owned());
        for line in news {
            out.push(speaker.line(line, LINE)?);
        }
    }
    if !matching.is_empty() {
        out.push("Saved lines that match this message (if it says otherwise, it is right: replace the line):".to_owned());
        for line in matching {
            out.push(speaker.line(line, LINE)?);
        }
    }
    if !notes.is_empty() {
        out.push("Notes in memory that may answer this message (call recall with the #number to read one):".to_owned());
        for note in notes {
            out.push(format!("#{} {}", note.id, note.subject));
        }
    }
    out.push(REMINDER.to_owned());
    Ok(out.join("\n"))
}
