use serde_json::{Number, Value};

use crate::agent::saving::REFUSED;
use crate::memory::{Line, LineId, NAME, composed, one_line, secret_in};

const TEXT: usize = 10_000;

pub(super) struct Item {
    pub(super) subject: String,
    pub(super) label: String,
    pub(super) text: String,
    pub(super) why: String,
    pub(super) unfinished: bool,
    pub(super) replaces: Vec<LineId>,
}

fn field(item: &Value, name: &str) -> String {
    match item.get(name) {
        Some(Value::String(text)) => composed(text.trim()),
        Some(Value::Null) | None => String::new(),
        Some(other) => other.to_string(),
    }
}

// Some models write a whole number as 12.0.
fn line_id(number: &Number) -> Option<LineId> {
    let text = number.to_string();
    text.strip_suffix(".0")
        .unwrap_or(&text)
        .parse()
        .ok()
        .map(LineId)
}

pub(super) fn line_ids(value: Option<&Value>) -> Vec<LineId> {
    match value {
        Some(Value::Array(values)) => values
            .iter()
            .flat_map(|value| line_ids(Some(value)))
            .collect(),
        Some(Value::Number(number)) => line_id(number).into_iter().collect(),
        Some(Value::String(text)) => text
            .split(|c: char| !c.is_ascii_digit())
            .filter_map(|part| part.parse().ok())
            .map(LineId)
            .collect(),
        _ => Vec::new(),
    }
}

impl Item {
    pub(super) fn read(item: &Value) -> Self {
        Self {
            subject: one_line(&field(item, "subject"))
                .trim_matches('/')
                .to_owned(),
            label: one_line(&field(item, "label")),
            text: field(item, "text"),
            why: field(item, "why"),
            unfinished: matches!(item.get("unfinished"), Some(Value::Bool(true)))
                || field(item, "unfinished") == "true",
            replaces: line_ids(item.get("replaces")),
        }
    }

    pub(super) fn refused(&self) -> Option<String> {
        if self.text.is_empty() || self.label.is_empty() || self.subject.is_empty() {
            return Some(format!("{REFUSED}: a line needs subject, label and text."));
        }
        let length = |text: &str| text.chars().count();
        if length(&self.subject) > NAME
            || length(&self.label) > NAME
            || length(&self.text) + length(&self.why) > TEXT
        {
            return Some(format!(
                "{REFUSED}: subject and label hold at most {NAME} characters, text and why {TEXT}. Say it shorter, or let the user keep the document as a file on the web page."
            ));
        }
        if let Some(secret) = secret_in(&format!("{}: {}\n{}", self.label, self.text, self.why)) {
            return Some(format!(
                "{REFUSED}: this looks like {secret}. Secrets are never kept; tell the user it was not stored."
            ));
        }
        None
    }

    // Whether this says more than the line that says the same already.
    pub(super) fn adds_to(&self, line: &Line, ending: &[&Line]) -> bool {
        let named = ending.iter().any(|old| old.id == line.id);
        let finishes = line.unfinished && !self.unfinished && named;
        let stops = self.unfinished && !line.unfinished;
        let explains = !self.why.is_empty() && line.why.as_ref() != Some(&self.why);
        let ends_others = ending.iter().any(|old| old.id != line.id);
        finishes || stops || explains || ends_others
    }
}
