use std::fmt::Write;

use crate::clock::Moment;
use crate::memory::{Line, Memory, State, View, spelled};

pub(super) const LINE: usize = 400;
const NOTE: usize = 250;
const MOST_PAST: usize = 12;

pub(super) fn flat(text: &str, most: usize) -> String {
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if text.chars().count() <= most {
        return text;
    }
    let mut short: String = text.chars().take(most.saturating_sub(1)).collect();
    short.push('…');
    short
}

pub(super) fn tokens(text: &str) -> usize {
    let ascii = text.chars().filter(char::is_ascii).count();
    let other = text.chars().count() - ascii;
    (ascii * 25 + other * 72).div_ceil(90)
}

pub(super) fn when(at: Moment) -> String {
    if Moment::now().since(at).as_hours() > 61 * 24 {
        at.month_and_year()
    } else {
        at.day_and_month()
    }
}

fn is_text(filename: &str) -> bool {
    let ending = filename
        .rsplit('.')
        .next()
        .unwrap_or_default()
        .to_lowercase();
    let known = [
        "csv", "html", "json", "log", "markdown", "md", "toml", "tsv", "txt", "xml", "yaml", "yml",
    ];
    known.contains(&ending.as_str())
}

fn because(why: &str, most: usize) -> String {
    let why = flat(why, most);
    let why = match why.get(..8) {
        Some(start) if start.eq_ignore_ascii_case("because ") => why.get(8..).unwrap_or(&why),
        _ => &why,
    };
    format!(" (because {})", why.strip_suffix('.').unwrap_or(why))
}

pub(super) struct Speaker<'a> {
    pub(super) memory: &'a Memory,
    pub(super) view: &'a View,
}

impl Speaker<'_> {
    pub(super) fn line(&self, line: &Line, most: usize) -> rusqlite::Result<String> {
        if line.is_note() {
            let text = flat(&self.memory.text(line)?, most.min(NOTE));
            let (id, subject) = (line.id, &line.subject);
            return Ok(format!(
                "#{id} note {subject} (from a file, {}): {text}",
                when(line.at)
            ));
        }
        Ok(format!(
            "#{} {} · {}",
            line.id,
            line.subject,
            self.rest(line, most)
        ))
    }

    pub(super) fn under_subject(&self, line: &Line, most: usize) -> String {
        format!("#{} {}", line.id, self.rest(line, most))
    }

    fn rest(&self, line: &Line, most: usize) -> String {
        let mut out = format!("{}: {}", line.label, flat(&line.text, most));
        if let Some(why) = &line.why {
            out += &because(why, 160);
        }
        if let Some(filename) = &line.filename {
            let _ = if is_text(filename) {
                write!(out, " (file {filename}: recall #{} to read it)", line.id)
            } else {
                write!(out, " (file {filename}, kept on the web page)")
            };
        }
        let mut source = Vec::new();
        if line.unfinished {
            source.push("unfinished".to_owned());
        }
        if line.person != self.view.person() {
            source.push(self.view.name_of(line.person).to_owned());
        }
        if line.unfinished {
            source.push(line.agent.to_string());
        }
        source.push(when(line.at));
        let _ = write!(out, " [{}]", source.join(", "));
        if let Some(other) = self.view.ended(line).find(|old| old.person != line.person) {
            let whose = if other.person == self.view.person() {
                "the user"
            } else {
                self.view.name_of(other.person)
            };
            let _ = write!(out, " ({whose} had: {})", flat(&other.text, 100));
        }
        out
    }

    pub(super) fn with_history(&self, line: &Line) -> rusqlite::Result<String> {
        let mut out = self.line(line, 2000)?;
        let past = self.view.history(line);
        for step in past.iter().take(MOST_PAST) {
            let (old, by) = (step.line, step.by);
            let fate = if old.state == State::Wrong {
                "saved wrong, corrected"
            } else {
                "old, until"
            };
            let _ = write!(out, "\n    {fate} {}: ", by.at.date());
            if spelled(&old.label) != spelled(&by.label) {
                let _ = write!(out, "{}: ", old.label);
            }
            out += &flat(&old.text, 200);
            if let Some(why) = &old.why {
                let _ = write!(out, " (because {})", flat(why, 120));
            }
            let _ = write!(out, " [said {}", when(old.at));
            if old.person != self.view.person() {
                let _ = write!(out, " by {}", self.view.name_of(old.person));
            }
            out.push(']');
        }
        if past.len() > MOST_PAST {
            let _ = write!(out, "\n    and {} older", past.len() - MOST_PAST);
        }
        Ok(out)
    }
}
