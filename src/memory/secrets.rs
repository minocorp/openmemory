use std::sync::LazyLock;

use regex::Regex;

fn regex(pattern: &str) -> Option<Regex> {
    Regex::new(pattern).ok()
}

static SHAPES: LazyLock<Vec<(&str, Option<Regex>)>> = LazyLock::new(|| {
    vec![
        ("a private key", regex(r"-----BEGIN [A-Z ]*PRIVATE KEY")),
        (
            "an API key or token",
            regex(concat!(
                r"\b(sk-[\w-]{16,}|[sr]k_(live|test)_\w{10,}|gh[pousr]_\w{20,}|github_pat_\w{20,}",
                r"|AKIA[0-9A-Z]{16}|AIza[\w-]{30,}|xox[abprs]-[\w-]{10,}|eyJ[\w-]{10,}\.[\w-]{10,}\.)",
            )),
        ),
        (
            "a resident registration number",
            regex(r"\b\d{2}(0[1-9]|1[0-2])(0[1-9]|[12]\d|3[01])-[1-8]\d{6}\b"),
        ),
    ]
});
static CARD: LazyLock<Option<Regex>> =
    LazyLock::new(|| regex(r"\b(?:\d{4}[- ]){3}\d{1,4}\b|\b[3-6]\d{14,15}\b"));
static PASSWORD: LazyLock<Option<Regex>> =
    LazyLock::new(|| regex(r"(?i)(?:password|passwd|passcode|비밀번호|비번|암호)"));
static WHOSE: LazyLock<Option<Regex>> =
    LazyLock::new(|| regex(r"(?i)^\s+(?:for|to|of)\s+[\w .'-]{1,30}?(?P<then>\s*(?:\bis\b|=|:))"));
static STATED: LazyLock<Option<Regex>> =
    LazyLock::new(|| regex(r"(?i)^\s*(?:is\b|=|:|은|는|이|가)"));
// "현관 비번 4821", but not "비밀번호 2024년".
static DOOR_CODE: LazyLock<Option<Regex>> =
    LazyLock::new(|| regex(r"^\s*\d{4,}[*#]?(?:$|[^\p{L}\d])"));
static VALUE: LazyLock<Option<Regex>> = LazyLock::new(|| regex(r#"^\s*["'`]?(?P<word>[!-~]{4,})"#));

pub(crate) fn secret_in(text: &str) -> Option<&'static str> {
    let shape = SHAPES
        .iter()
        .find(|(_, shape)| shape.as_ref().is_some_and(|shape| shape.is_match(text)));
    if let Some((name, _)) = shape {
        return Some(name);
    }
    if CARD.as_ref().is_some_and(|card| {
        card.find_iter(text)
            .any(|found| passes_luhn(found.as_str()))
    }) {
        return Some("a card number");
    }
    states_password(text).then_some("a password")
}

fn passes_luhn(number: &str) -> bool {
    let sum: u32 = number
        .chars()
        .filter_map(|c| c.to_digit(10))
        .rev()
        .enumerate()
        .map(|(place, digit)| match (place % 2, digit * 2) {
            (0, _) => digit,
            (_, doubled) if doubled > 9 => doubled - 9,
            (_, doubled) => doubled,
        })
        .sum();
    sum.is_multiple_of(10)
}

fn states_password(text: &str) -> bool {
    let (Some(password), Some(whose), Some(stated), Some(value)) = (
        PASSWORD.as_ref(),
        WHOSE.as_ref(),
        STATED.as_ref(),
        VALUE.as_ref(),
    ) else {
        return false;
    };
    password.find_iter(text).any(|name| {
        let mut rest = text.get(name.end()..).unwrap_or_default();
        if let Some(then) = whose.captures(rest).and_then(|found| found.name("then")) {
            rest = rest.get(then.start()..).unwrap_or_default();
        }
        let verb = stated.find(rest);
        let after = verb.map_or(rest, |verb| rest.get(verb.end()..).unwrap_or_default());
        if !name.as_str().is_ascii() && DOOR_CODE.as_ref().is_some_and(|code| code.is_match(rest)) {
            return true;
        }
        value
            .captures(after)
            .and_then(|found| found.name("word"))
            .is_some_and(|word| looks_like_password(word.as_str(), verb.is_some()))
    })
}

fn looks_like_password(raw: &str, stated: bool) -> bool {
    let word = raw.trim_end_matches(['"', '\'', '`', '.', ',', ';', ')']);
    if word.len() < 4 || word.eq_ignore_ascii_case("1password") {
        return false;
    }
    let signs = word.contains(['!', '@', '#', '$', '%', '^', '&', '*', '+', '?', '~']);
    let digits = word.contains(|c: char| c.is_ascii_digit());
    let letters = word.contains(|c: char| c.is_ascii_alphabetic());
    if stated {
        signs || digits
    } else {
        word.len() >= 6 && letters && (digits || signs)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secrets_are_recognized() {
        for text in [
            "-----BEGIN RSA PRIVATE KEY-----",
            "key sk-abcdefghijklmnopqrstuv",
            "ghp_abcdefghijklmnopqrstuvwx",
            "AKIAIOSFODNN7EXAMPLE",
            "900101-1234567",
            "4242 4242 4242 4242",
            "The admin password is hunter2!",
            "password for the staging box: tr0ub4dor",
            "비밀번호는 abcd1234",
            "와이파이 비번 qwer1234!",
            "현관 비번 4821#",
            "현관 비번 4821",
        ] {
            assert!(secret_in(text).is_some(), "{text}");
        }
    }

    #[test]
    fn ordinary_sentences_pass() {
        for text in [
            "The password is in 1Password",
            "password: 1Password",
            "ISBN 978-3-16-148410-0",
            "tracking number 6123 4567 8901 2345",
            "Reset the password every 90 days",
            "비밀번호는 매달 바꾼다",
            "비밀번호 2024년 정책",
            "450,000 KRW",
        ] {
            assert_eq!(secret_in(text), None, "{text}");
        }
    }
}
