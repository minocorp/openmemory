use std::path::Path;

use anyhow::{Context, anyhow};
use jsonc_parser::ParseOptions;
use jsonc_parser::cst::{CstInputValue, CstNode, CstObject, CstRootNode};
use serde_json::Value;

use crate::setup::files::{self, Holds};

const STRICT: ParseOptions = ParseOptions {
    allow_comments: true,
    allow_trailing_commas: true,
    allow_loose_object_property_names: false,
    allow_missing_commas: false,
    allow_single_quoted_strings: false,
    allow_hexadecimal_numbers: false,
    allow_unary_plus_numbers: false,
    allow_bare_decimal_point_numbers: false,
    allow_non_finite_numbers: false,
    allow_extended_string_escapes: false,
};

// Puts `value` under `section.name`, keeping comments and every other entry.
pub(super) fn set(path: &Path, section: &str, name: &str, value: &Value) -> anyhow::Result<()> {
    let old = files::read(path)?;
    let text = old.as_deref().filter(|text| !text.trim().is_empty());
    let (root, object) = parse(path, text.unwrap_or("{}\n"))?;
    let entries = object
        .object_value_or_create(section)
        .ok_or_else(|| unexpected(path, section))?;
    match entries.get(name) {
        Some(found) if found.value().and_then(|v| v.to_serde_value()).as_ref() == Some(value) => {}
        Some(found) => found.set_value(input(value)),
        None => {
            entries.append(name, input(value));
        }
    }
    let new = root.to_string();
    files::rewrite(path, old.as_deref(), &new, Holds::Secret)
}

pub(super) fn remove(path: &Path, section: &str, name: &str) -> anyhow::Result<()> {
    let Some(old) = files::read(path)? else {
        return Ok(());
    };
    if old.trim().is_empty() {
        return Ok(());
    }
    let (root, object) = parse(path, &old)?;
    let Some(entries) = object.object_value(section) else {
        return Ok(());
    };
    let Some(found) = entries.get(name) else {
        return Ok(());
    };
    found.remove();
    if entries.properties().is_empty()
        && let Some(section) = object.get(section)
    {
        section.remove();
    }
    save(path, &old, &root, &object)
}

// A file in which nothing is left was only there for us.
fn save(path: &Path, old: &str, root: &CstRootNode, object: &CstObject) -> anyhow::Result<()> {
    let new = root.to_string();
    if object.properties().is_empty() && new.trim().trim_matches(['{', '}']).trim().is_empty() {
        return files::remove(path);
    }
    files::rewrite(path, Some(old), &new, Holds::Settings)
}

// Puts `group` into the list of one event, in the place of an older one of ours.
// Says whether that changed the file.
pub(super) fn set_hook(path: &Path, event: &str, group: &Value) -> anyhow::Result<bool> {
    let old = files::read(path)?;
    let text = old.as_deref().filter(|text| !text.trim().is_empty());
    let (root, object) = parse(path, text.unwrap_or("{}\n"))?;
    let groups = object
        .object_value_or_create("hooks")
        .ok_or_else(|| unexpected(path, "hooks"))?
        .array_value_or_create(event)
        .ok_or_else(|| unexpected(path, event))?;
    // Codex remembers its trust by position, so an entry that is right does not move.
    match groups.elements().into_iter().find(is_ours) {
        Some(found) if found.to_serde_value().as_ref() == Some(group) => {}
        Some(found) => {
            let found = found.as_object().ok_or_else(|| unexpected(path, event))?;
            found.replace_with(input(group));
        }
        None => {
            groups.append(input(group));
        }
    }
    let new = root.to_string();
    files::rewrite(path, old.as_deref(), &new, Holds::Settings)?;
    Ok(old.as_ref() != Some(&new))
}

pub(super) fn remove_hook(path: &Path, event: &str) -> anyhow::Result<()> {
    let Some(old) = files::read(path)? else {
        return Ok(());
    };
    let (root, object) = parse(path, &old)?;
    let Some(hooks) = object.object_value("hooks") else {
        return Ok(());
    };
    let Some(groups) = hooks.array_value(event) else {
        return Ok(());
    };
    for group in groups.elements().into_iter().filter(is_ours) {
        group.remove();
    }
    if groups.elements().is_empty()
        && let Some(event) = hooks.get(event)
    {
        event.remove();
    }
    if hooks.properties().is_empty()
        && let Some(hooks) = object.get("hooks")
    {
        hooks.remove();
    }
    save(path, &old, &root, &object)
}

fn is_ours(group: &CstNode) -> bool {
    let text = group.to_string();
    text.contains("/hook || echo") && text.contains("Memory cannot be reached")
}

fn parse(path: &Path, text: &str) -> anyhow::Result<(CstRootNode, CstObject)> {
    let root = CstRootNode::parse(text, &STRICT)
        .with_context(|| format!("{} is not valid JSON and was left alone", path.display()))?;
    let object = root
        .object_value_or_create()
        .ok_or_else(|| unexpected(path, "its root"))?;
    Ok((root, object))
}

fn unexpected(path: &Path, what: &str) -> anyhow::Error {
    anyhow!(
        "{what} in {} is not an object, so the file was left alone",
        path.display()
    )
}

fn input(value: &Value) -> CstInputValue {
    match value {
        Value::Null => CstInputValue::Null,
        Value::Bool(value) => CstInputValue::Bool(*value),
        Value::Number(value) => CstInputValue::Number(value.to_string()),
        Value::String(value) => CstInputValue::String(value.clone()),
        Value::Array(values) => CstInputValue::Array(values.iter().map(input).collect()),
        Value::Object(values) => CstInputValue::Object(
            values
                .iter()
                .map(|(name, value)| (name.clone(), input(value)))
                .collect(),
        ),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    const MINE: &str = "{\n  // my servers\n  \"mcpServers\": {\n    \"other\": { \"url\": \"https://other.example\" } // keep\n  },\n  \"theme\": \"dark\"\n}\n";

    fn entry() -> Value {
        json!({"url": "http://127.0.0.1:6366/mcp", "headers": {"Authorization": "Bearer t"}})
    }

    fn file(text: &str) -> (tempfile::TempDir, std::path::PathBuf) {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("mcp.json");
        std::fs::write(&path, text).unwrap();
        (folder, path)
    }

    fn text(path: &Path) -> String {
        std::fs::read_to_string(path).unwrap()
    }

    #[test]
    fn comments_and_other_entries_stay_through_set_repeat_and_remove() {
        let (_folder, path) = file(MINE);
        set(&path, "mcpServers", "openmemory", &entry()).unwrap();
        let once = text(&path);
        assert!(once.contains("// my servers") && once.contains("// keep"));
        assert!(once.contains("127.0.0.1:6366"));
        set(&path, "mcpServers", "openmemory", &entry()).unwrap();
        assert_eq!(text(&path), once);
        remove(&path, "mcpServers", "openmemory").unwrap();
        assert!(!text(&path).contains("openmemory"));
        assert!(text(&path).contains("// keep") && text(&path).contains("\"theme\": \"dark\""));
    }

    #[test]
    fn an_empty_or_missing_file_is_filled() {
        let (folder, path) = file("");
        set(&path, "mcpServers", "openmemory", &entry()).unwrap();
        let missing = folder.path().join("new/mcp.json");
        set(&missing, "mcpServers", "openmemory", &entry()).unwrap();
        assert_eq!(text(&path), text(&missing));
        let read: Value = serde_json::from_str(&text(&missing)).unwrap();
        assert_eq!(read["mcpServers"]["openmemory"], entry());
        remove(&missing, "mcpServers", "openmemory").unwrap();
        assert!(!missing.exists());
    }

    #[test]
    fn a_broken_file_is_left_alone() {
        for broken in [
            "{\"mcpServers\": {",
            "[1]",
            "{\"mcpServers\": 3}",
            "nonsense",
        ] {
            let (_folder, path) = file(broken);
            assert!(
                set(&path, "mcpServers", "openmemory", &entry()).is_err(),
                "{broken}"
            );
            assert_eq!(text(&path), broken);
        }
    }
}
