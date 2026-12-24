use std::collections::{HashMap, HashSet};
use std::sync::{Mutex, PoisonError};

use serde::Deserialize;

use crate::agent::overview::{IN_FRONT, overview};
use crate::agent::recall::{excerpt, hits, note};
use crate::agent::say::{LINE, Speaker};
use crate::agent::words::REMINDER;
use crate::memory::{Line, LineId};

const MOST_SESSIONS: usize = 500;
const MOST_LINES: usize = 5;

#[derive(Debug, Deserialize)]
pub(crate) struct Event {
    #[serde(default)]
    hook_event_name: String,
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

pub(super) fn answer(
    speaker: &Speaker<'_>,
    sessions: &Sessions,
    event: &Event,
) -> rusqlite::Result<String> {
    let last = speaker.view.lines().next_back().map(|line| line.id);
    if event.hook_event_name == "SessionStart" {
        let front = overview(speaker, &event.cwd, IN_FRONT)?;
        sessions.with(&event.session_id, last, |session| {
            session.since = last;
            session.shown = front.shown;
        });
        return Ok(front.text);
    }
    let found = hits(speaker, &event.prompt, 2 * MOST_LINES)?;
    let (news, matching) = sessions.with(&event.session_id, last, |session| {
        let mut news: Vec<&Line> = speaker
            .view
            .holding()
            .rev()
            .filter(|line| Some(line.id) > session.since && !line.is_note())
            .filter(|line| !session.shown.contains(&line.id))
            .take(MOST_LINES)
            .collect();
        news.reverse();
        session.shown.extend(news.iter().map(|line| line.id));
        let matching: Vec<&Line> = found
            .iter()
            .filter(|hit| hit.cover > 0.2 && !session.shown.contains(&hit.line.id))
            .take(MOST_LINES)
            .map(|hit| hit.line)
            .collect();
        session.shown.extend(matching.iter().map(|line| line.id));
        (news, matching)
    });
    let mut out = Vec::new();
    if !news.is_empty() {
        out.push("Saved since this session began:".to_owned());
        for line in news {
            out.push(speaker.line(line, LINE)?);
        }
    }
    if !matching.is_empty() {
        out.push("Saved lines that match this message:".to_owned());
        for line in matching {
            out.push(if line.is_note() {
                let text = speaker.memory.text(line)?;
                note(line, &excerpt(&text, &event.prompt, 300))
            } else {
                speaker.line(line, LINE)?
            });
        }
    }
    out.push(REMINDER.to_owned());
    Ok(out.join("\n"))
}
