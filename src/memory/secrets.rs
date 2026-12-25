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
    ]
});
static RESIDENT: LazyLock<Option<Regex>> = LazyLock::new(|| {
    regex(r"\b\d{2}(?:0[1-9]|1[0-2])(?:0[1-9]|[12]\d|3[01])(?P<gap>[- ]?)[1-8]\d{6}\b")
});
static KEY: LazyLock<Option<Regex>> = LazyLock::new(|| {
    regex(concat!(
        r"(?i)(?:(?:api|access|secret|private|client)[ _-]?(?:key|token|secret|키)|token|secret|토큰|시크릿)",
        r#"\s*(?:is\b|=|:|은|는)\s*["'`]?(?P<word>[A-Za-z0-9_-]{16,})"#,
    ))
});
// "postgres://name:password@host"
static ADDRESS: LazyLock<Option<Regex>> =
    LazyLock::new(|| regex(r"[a-z][a-z0-9+.-]*://[^\s/:@]*:(?P<word>[^\s/@]{4,})@"));
static CARD: LazyLock<Option<Regex>> =
    LazyLock::new(|| regex(r"\b(?:\d{4}[- ]){3}\d{1,4}\b|\b[3-6]\d{14,15}\b"));
static PASSWORD: LazyLock<Option<Regex>> = LazyLock::new(|| {
    regex(
        r"(?i)(?:password|passwd|passcode|passphrase|\b(?:pw|pwd|pin)\b|(?:door|gate|alarm|entry|safe|recovery|backup) codes?\b|비밀번호|비번|암호)",
    )
});
static WHOSE: LazyLock<Option<Regex>> =
    LazyLock::new(|| regex(r"(?i)^\s+(?:for|to|of)\s+[\w .'-]{1,30}?(?P<then>\s*(?:\bis\b|=|:))"));
static STATED: LazyLock<Option<Regex>> =
    LazyLock::new(|| regex(r"(?i)^\s*(?:is\b|=|:|은|는|이|가)"));
// "현관 비번 4821", but not "비밀번호 2024년".
static DOOR_CODE: LazyLock<Option<Regex>> =
    LazyLock::new(|| regex(r"^\s*\d{4,}[*#]?(?:$|[^\p{L}\d])"));
static VALUE: LazyLock<Option<Regex>> = LazyLock::new(|| regex(r#"^\s*["'`]?(?P<word>[!-~]{4,})"#));

const SAID_OF_PASSWORDS: [&str; 12] = [
    "changeme",
    "different",
    "forgotten",
    "identical",
    "mandatory",
    "necessary",
    "optional",
    "password",
    "personal",
    "plaintext",
    "postgres",
    "temporary",
];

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
    if holds_resident_number(text) {
        return Some("a resident registration number");
    }
    let words = |shape: &'static LazyLock<Option<Regex>>| {
        shape
            .iter()
            .flat_map(|shape| shape.captures_iter(text))
            .filter_map(|found| found.name("word"))
            .map(|word| word.as_str())
    };
    if words(&KEY).any(looks_drawn_by_lot) {
        return Some("an API key or token");
    }
    let in_an_address = words(&ADDRESS).any(|word| looks_like_password(word, true));
    (in_an_address || states_password(text)).then_some("a password")
}

// Thirteen digits in a row are more often a barcode, so there the check digit decides.
fn holds_resident_number(text: &str) -> bool {
    RESIDENT.as_ref().is_some_and(|shape| {
        shape.captures_iter(text).any(|found| {
            found.name("gap").is_some_and(|gap| !gap.is_empty())
                || text.contains("주민")
                || found.get(0).is_some_and(|number| {
                    let weights = [2, 3, 4, 5, 6, 7, 8, 9, 2, 3, 4, 5];
                    checks(number.as_str(), &weights, |sum| (11 - sum % 11) % 10)
                        && !checks(number.as_str(), &[1, 3].repeat(6), |sum| {
                            (10 - sum % 10) % 10
                        })
                })
        })
    })
}

// Whether the last digit is what the weighted sum of the others asks for.
fn checks(number: &str, weights: &[u32], last: impl Fn(u32) -> u32) -> bool {
    let digits: Vec<u32> = number.chars().filter_map(|c| c.to_digit(10)).collect();
    let sum = digits
        .iter()
        .zip(weights)
        .map(|(digit, weight)| digit * weight);
    digits.last() == Some(&last(sum.sum()))
}

fn looks_drawn_by_lot(word: &str) -> bool {
    word.split(['-', '_']).any(|part| {
        part.len() >= 8
            && part.contains(|c: char| c.is_ascii_digit())
            && part.contains(|c: char| c.is_ascii_alphabetic())
    })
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

const NEAR: usize = 300;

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
        let rest = text.get(name.end()..).unwrap_or_default();
        // What belongs to a name stands near it, and a text may be full of names.
        let near = rest
            .char_indices()
            .nth(NEAR)
            .map_or(rest.len(), |(end, _)| end);
        let mut rest = rest.get(..near).unwrap_or_default();
        if let Some(then) = whose.captures(rest).and_then(|found| found.name("then")) {
            rest = rest.get(then.start()..).unwrap_or_default();
        }
        let verb = stated.find(rest);
        // The name in "$DB_PASSWORD@host" says nothing about what follows it.
        if verb.is_none() && name.as_str().is_ascii() && !rest.starts_with(char::is_whitespace) {
            return false;
        }
        let after = verb.map_or(rest, |verb| rest.get(verb.end()..).unwrap_or_default());
        if !name.as_str().is_ascii() && DOOR_CODE.as_ref().is_some_and(|code| code.is_match(rest)) {
            return true;
        }
        value
            .captures(after)
            .and_then(|found| found.name("word"))
            .is_some_and(|word| {
                looks_like_password(word.as_str(), verb.is_some())
                    || (verb.is_some() && is_all_that_is_said(word.as_str(), after))
            })
    })
}

// "The bank password is Sunflower", but not "... is required" or "... is in the safe".
fn is_all_that_is_said(raw: &str, after: &str) -> bool {
    let word = trimmed(raw);
    let rest = after.split_once(raw).map_or("", |(_, rest)| rest);
    word.len() >= 8
        && word.chars().all(|c| c.is_ascii_alphabetic())
        && (word.len() < raw.len() || rest.trim().is_empty() || rest.starts_with('\n'))
        && !word.ends_with("ed")
        && !SAID_OF_PASSWORDS.contains(&word.to_lowercase().as_str())
}

fn trimmed(word: &str) -> &str {
    word.trim_end_matches(['"', '\'', '`', '.', ',', ';', ')'])
}

// "${DB_PASSWORD}", "$DB_PASSWORD", "<password>" and "****" stand for a password.
fn is_placeholder(word: &str) -> bool {
    let name = word.strip_prefix('$').unwrap_or_default();
    word.starts_with("${")
        || word.starts_with('<')
        || word.chars().all(|c| "*xX.".contains(c))
        || (!name.is_empty() && name.chars().all(|c| c.is_ascii_uppercase() || c == '_'))
}

fn looks_like_password(raw: &str, stated: bool) -> bool {
    let word = trimmed(raw);
    if word.len() < 4 || word.eq_ignore_ascii_case("1password") || is_placeholder(word) {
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
            "900101 1234567",
            "주민번호 9001011234567",
            "9001011234568",
            "pw: hunter2-Blue!",
            "The PIN is 4821",
            "postgres://admin:Sup3rS3cret@db/app",
            "API_KEY=0f8fad5bd9cb469fa16570867728950e",
            "The API key is 7c9e6679-7425-40de-944b-e07fc1f90ae7",
            "The wifi password is bluemountain",
            "The bank password is Sunflower",
            "Door code is 4821",
            "GitHub recovery code a1b2c-d3e4f",
            "password for the Wi-Fi: bluemountain",
            "와이파이 비밀번호는 bluemountain.",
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
            "barcode 8801062628476",
            "The wifi password is required",
            "The admin password is optional.",
            "The local database password is postgres",
            "The door code changes every month",
            "The wifi password is printed on the router",
            "password: string",
            "password: ${DB_PASSWORD}",
            "DATABASE_URL=postgres://postgres:postgres@localhost:5432/app",
            "postgres://app:$DB_PASSWORD@db/app",
            "Token: design-tokens-2026-v2-final",
            "pin 13 drives the light",
            "The secret is to start early",
        ] {
            assert_eq!(secret_in(text), None, "{text}");
        }
    }
}
