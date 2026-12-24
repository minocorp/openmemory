use std::fmt::Write;

use serde_json::{Number, Value};

use crate::agent::say::flat;
use crate::memory::{
    Line, LineId, ME, NewLine, State, View, Writing, composed, secret_in, spelled,
};

pub(super) const REFUSED: &str = "NOT SAVED";

struct Item {
    subject: String,
    label: String,
    text: String,
    why: String,
    unfinished: bool,
    replaces: Vec<LineId>,
}

fn field(item: &Value, name: &str) -> String {
    match item.get(name) {
        Some(Value::String(text)) => composed(text.trim()),
        Some(Value::Null) | None => String::new(),
        Some(other) => other.to_string(),
    }
}

// Some models write a whole number as 12.0.
fn whole(number: &Number) -> Option<LineId> {
    let text = number.to_string();
    text.strip_suffix(".0")
        .unwrap_or(&text)
        .parse()
        .ok()
        .map(LineId)
}

pub(super) fn numbers(value: Option<&Value>) -> Vec<LineId> {
    match value {
        Some(Value::Array(values)) => values
            .iter()
            .flat_map(|value| numbers(Some(value)))
            .collect(),
        Some(Value::Number(number)) => whole(number).into_iter().collect(),
        Some(Value::String(text)) => text
            .split(|c: char| !c.is_ascii_digit())
            .filter_map(|part| part.parse().ok())
            .map(LineId)
            .collect(),
        _ => Vec::new(),
    }
}

impl Item {
    fn read(item: &Value) -> Self {
        Self {
            subject: field(item, "subject").trim_matches('/').to_owned(),
            label: field(item, "label"),
            text: field(item, "text"),
            why: field(item, "why"),
            unfinished: matches!(item.get("unfinished"), Some(Value::Bool(true)))
                || field(item, "unfinished") == "true",
            replaces: numbers(item.get("replaces")),
        }
    }
}

// Some models send the list as a string that holds JSON.
fn items(lines: Option<&Value>) -> Vec<Value> {
    match lines {
        Some(Value::Array(items)) => items.clone(),
        Some(one @ Value::Object(_)) => vec![one.clone()],
        Some(Value::String(text)) => serde_json::from_str(text)
            .ok()
            .filter(|value: &Value| !value.is_string())
            .map_or_else(Vec::new, |value| items(Some(&value))),
        _ => Vec::new(),
    }
}

pub(super) fn remember(
    writing: &mut Writing<'_>,
    lines: Option<&Value>,
) -> rusqlite::Result<String> {
    let items = items(lines);
    if items.is_empty() {
        return Ok(format!(
            "{REFUSED}: send lines, each with subject, label and text."
        ));
    }
    let answers = items
        .iter()
        .map(|item| save(writing, &Item::read(item)))
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(answers.join("\n"))
}

fn save(writing: &mut Writing<'_>, item: &Item) -> rusqlite::Result<String> {
    if item.text.is_empty() || item.label.is_empty() || item.subject.is_empty() {
        return Ok(format!("{REFUSED}: a line needs subject, label and text."));
    }
    if let Some(secret) = secret_in(&format!("{}: {}\n{}", item.label, item.text, item.why)) {
        return Ok(format!(
            "{REFUSED}: this looks like {secret}. Secrets are never kept; tell the user it was not stored."
        ));
    }
    let view = writing.view().clone();
    let ending = match named(&view, &item.replaces) {
        Ok(ending) => ending,
        Err(missing) => {
            return Ok(format!(
                "{REFUSED} ({}): there is no line #{missing} to replace.",
                item.label
            ));
        }
    };
    // What ends a private line stays private, and leaves shared ones alone.
    let (private, shared): (Vec<&Line>, Vec<&Line>) =
        ending.into_iter().partition(|line| line.is_private());
    let (ending, kept) = if private.is_empty() && spelled(&item.subject) != ME {
        (shared, private)
    } else {
        (private, shared)
    };
    let subject = subject(&view, &item.subject, &ending);
    if !view.may_write(&subject) {
        return Ok(format!(
            "{REFUSED}: this connection may only save about {}.",
            view.limits().unwrap_or_default().join(", ")
        ));
    }
    let same = view.holding().find(|line| {
        line.person == view.person()
            && line.subject == subject
            && spelled(&line.label) == spelled(&item.label)
            && line.text == item.text
    });
    let named = |line: &Line| ending.iter().any(|old| old.id == line.id);
    let known = same.filter(|line| {
        let finishes = line.unfinished && !item.unfinished && named(line);
        let stops = item.unfinished && !line.unfinished;
        let explains = !item.why.is_empty() && line.why.as_ref() != Some(&item.why);
        let ends_others = ending.iter().any(|old| old.id != line.id);
        !(finishes || stops || explains || ends_others)
    });
    let mut ending = ending.clone();
    if let Some(line) = same.filter(|line| known.is_none() && !named(line)) {
        ending.push(line);
    }
    let (done, id) = if let Some(line) = known {
        ending.clear();
        ("Saved already as", line.id)
    } else {
        let line = NewLine {
            subject: &subject,
            label: &item.label,
            text: &item.text,
            why: Some(&item.why),
            unfinished: item.unfinished,
            file: None,
        };
        let olds: Vec<LineId> = ending.iter().map(|line| line.id).collect();
        ("Saved", writing.add(&line, &olds)?)
    };
    let mut out = format!(
        "{done} #{id} {subject} · {}: {}",
        item.label,
        flat(&item.text, 120)
    );
    if !ending.is_empty() {
        let _ = write!(out, " (ended {})", quoted(&ending));
    }
    if !kept.is_empty() {
        let _ = write!(
            out,
            "\n {} is shared and still holds; a line on me cannot end it.",
            listed(kept.iter().map(|line| line.id))
        );
    }
    let same = writing.view().holding().filter(|line| {
        line.id != id && line.subject == subject && spelled(&line.label) == spelled(&item.label)
    });
    for line in same {
        let _ = write!(
            out,
            "\n #{0} has the same subject and label and still holds: \"{1}\". If this changes it, send this line again with replaces: [{0}].",
            line.id,
            flat(&writing.text(line)?, 100)
        );
    }
    Ok(out)
}

fn quoted(lines: &[&Line]) -> String {
    let lines: Vec<String> = lines
        .iter()
        .map(|line| format!("#{}: {}", line.id, flat(&line.text, 60)))
        .collect();
    lines.join("; ")
}

fn listed(ids: impl Iterator<Item = LineId>) -> String {
    let ids: Vec<String> = ids.map(|id| format!("#{id}")).collect();
    ids.join(", ")
}

// A line that was replaced since means what took its place. A file stays as it was brought in.
fn named<'a>(view: &'a View, replaces: &[LineId]) -> Result<Vec<&'a Line>, LineId> {
    let mut out: Vec<&Line> = Vec::new();
    for &id in replaces {
        let old = view
            .get(id)
            .filter(|line| line.state != State::Removed)
            .ok_or(id)?;
        let later = if old.is_now() {
            vec![old]
        } else {
            let mut later = view.successors(old);
            later.retain(|line| view.carries_on(line));
            later
        };
        for line in later {
            if !line.is_note() && out.iter().all(|known| known.id != line.id) {
                out.push(line);
            }
        }
    }
    Ok(out)
}

fn subject(view: &View, written: &str, ending: &[&Line]) -> String {
    if let Some(first) = ending.first()
        && ending.iter().all(|line| line.subject == first.subject)
    {
        return first.subject.clone();
    }
    let asked = spelled(written);
    if asked == ME {
        return ME.to_owned();
    }
    view.lines()
        .find(|line| !line.is_note() && spelled(&line.subject) == asked)
        .map_or_else(|| written.to_owned(), |line| line.subject.clone())
}

pub(super) fn forget(writing: &mut Writing<'_>, ids: &[LineId]) -> rusqlite::Result<String> {
    let mut out = Vec::new();
    for &id in ids {
        let view = writing.view().clone();
        let found = view.get(id).filter(|line| line.state != State::Removed);
        let Some(line) = found else {
            out.push(format!("There is no line #{id}."));
            continue;
        };
        let line = match view.successors(line).as_slice() {
            [later] if view.carries_on(later) => *later,
            _ => line,
        };
        let all: Vec<LineId> = view
            .whole(line, |_| true)
            .iter()
            .map(|line| line.id)
            .collect();
        writing.forget(&all)?;
        out.push(format!(
            "Forgotten: {}. Do not mention or save it again. The user can bring it back on the web.",
            listed(all.into_iter())
        ));
    }
    if out.is_empty() {
        out.push("Nothing forgotten: send ids, the #numbers of the lines.".to_owned());
    }
    Ok(out.join("\n"))
}
