use std::borrow::Cow;
use std::collections::HashSet;
use std::sync::LazyLock;

use unicode_normalization::UnicodeNormalization;

static STOP: LazyLock<HashSet<&str>> = LazyLock::new(|| {
    "a an and are as at be but by can could did do does for from had has have how i in is it its \
     me my of on or our should so that the their them then there these they this to us was we were \
     what when where which who why will with would you your about tell know please \
     것 수 그 이 저 우리 뭐 뭐야 어떻게 언제 어디 누구 왜 얼마 알려줘 있어 했지 했어 인가 인지"
        .split_whitespace()
        .collect()
});

pub(crate) fn composed(text: &str) -> String {
    text.nfc().collect()
}

// What names something stands on one line, so that nothing in it can pass for a line of its own.
pub(crate) fn one_line(text: &str) -> String {
    let text: String = text
        .nfc()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub(super) fn shortened(text: String, most: usize) -> String {
    if text.chars().count() <= most {
        return text;
    }
    text.chars().take(most).collect()
}

// Enough of a long message to know what it is about: how it starts and how it ends.
pub(crate) fn clipped(text: &str) -> Cow<'_, str> {
    const END: usize = 2000;
    let long = text.chars().count();
    if long <= 2 * END {
        return Cow::Borrowed(text);
    }
    let start = text.chars().take(END);
    let end = text.chars().skip(long - END);
    Cow::Owned(start.chain([' ']).chain(end).collect())
}

pub(crate) fn spelled(text: &str) -> String {
    text.nfc()
        .filter(|c| !c.is_whitespace())
        .flat_map(char::to_lowercase)
        .collect()
}

pub(crate) fn folder_name(subject: &str) -> String {
    let lower = subject.to_lowercase();
    let stem = lower.strip_suffix(".md").unwrap_or(&lower);
    spelled(stem.rsplit('/').next().unwrap_or(stem))
}

pub(super) fn is_stop(word: &str) -> bool {
    STOP.contains(word)
}

fn is_cjk_char(c: char) -> bool {
    matches!(
        c,
        '\u{1100}'..='\u{11ff}'
            | '\u{3040}'..='\u{30ff}'
            | '\u{3130}'..='\u{318f}'
            | '\u{3400}'..='\u{4dbf}'
            | '\u{4e00}'..='\u{9fff}'
            | '\u{ac00}'..='\u{d7a3}'
            | '\u{f900}'..='\u{faff}'
    )
}

pub(super) fn is_cjk(word: &str) -> bool {
    word.chars().next().is_some_and(is_cjk_char)
}

pub(super) fn words(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut word = String::new();
    let mut cjk = false;
    for c in text.nfc().flat_map(char::to_lowercase) {
        let part = c.is_alphanumeric();
        if !word.is_empty() && (!part || is_cjk_char(c) != cjk) {
            out.push(std::mem::take(&mut word));
        }
        if part {
            cjk = is_cjk_char(c);
            word.push(c);
        }
    }
    if !word.is_empty() {
        out.push(word);
    }
    out
}

// Korean is indexed as pairs of characters, so that particles do not hide a word.
pub(super) fn grams(word: &str) -> Vec<String> {
    let chars: Vec<char> = word.chars().collect();
    if is_cjk(word) && chars.len() > 1 {
        chars.windows(2).map(|pair| pair.iter().collect()).collect()
    } else {
        vec![word.to_owned()]
    }
}

pub(super) fn tokenized(text: &str) -> String {
    let grams: Vec<String> = words(text).iter().flat_map(|word| grams(word)).collect();
    grams.join(" ")
}

pub(super) fn near(one: &str, other: &str) -> bool {
    let (a, b): (Vec<char>, Vec<char>) = (one.chars().collect(), other.chars().collect());
    if a.len().abs_diff(b.len()) > 1 {
        return false;
    }
    let same = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    let (a, b) = (a.get(same..).unwrap_or(&[]), b.get(same..).unwrap_or(&[]));
    let (a1, b1) = (a.get(1..).unwrap_or(&[]), b.get(1..).unwrap_or(&[]));
    let swapped = matches!((a, b), ([first, second, rest_a @ ..], [third, fourth, rest_b @ ..]) if first == fourth && second == third && rest_a == rest_b);
    a1 == b1 || a == b1 || a1 == b || swapped
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn korean_and_latin_are_split_where_they_meet() {
        assert_eq!(words("Acme와 3월"), ["acme", "와", "3", "월"]);
        assert_eq!(tokenized("정산일은 Friday"), "정산 산일 일은 friday");
    }

    #[test]
    fn decomposed_korean_is_the_same_word() {
        assert_eq!(spelled("한빛"), spelled("한빛"));
    }

    #[test]
    fn a_word_one_letter_off_is_near() {
        assert!(near("invoice", "invocie"));
        assert!(near("invoice", "invoce"));
        assert!(near("invoice", "invoicee"));
        assert!(near("invoice", "inwoice"));
        assert!(!near("invoice", "invite"));
    }

    #[test]
    fn a_folder_name_is_the_last_part_without_its_ending() {
        assert_eq!(folder_name("clients/Cedar Clinic.md"), "cedarclinic");
    }
}
