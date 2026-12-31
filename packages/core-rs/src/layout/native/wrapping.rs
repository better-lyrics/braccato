//! Suppress soft breaks before shaping. Never edit the text: timed parts use
//! its UTF-8 offsets to find their glyphs.
use crate::text::is_hangul;
use icu_properties::props::{GeneralCategory as Category, TerminalPunctuation};
use icu_properties::CodePointSetData;
use parley::LineBreakContext;
use parley_data::Properties;
use smallvec::SmallVec;
use std::sync::atomic::{AtomicUsize, Ordering};

fn closing(c: char) -> bool {
    matches!(Properties::get(c).general_category(), Category::ClosePunctuation | Category::FinalPunctuation)
}

fn punctuation(c: char) -> bool {
    closing(c)
        || Properties::get(c).general_category() == Category::DashPunctuation
        || CodePointSetData::new::<TerminalPunctuation>().contains(c)
        || matches!(c, '…' | '"' | '\'')
}

pub(super) fn overrides(text: &str, lang: &str) -> Option<impl Fn(LineBreakContext) -> Option<bool>> {
    let lang = lang.split('-').next().unwrap_or_default();
    let trimmed = text.trim_end();
    let tail = trimmed.trim_end_matches(punctuation).len()..trimmed.len();
    let mut keep = SmallVec::<[bool; 128]>::new();
    let mut previous = None;
    // Parley visits adjacent pairs in order, skipping either side of mandatory
    // breaks. Decide at source positions so ligatures and bidi runs don't matter.
    for (i, c) in text.char_indices() {
        if Properties::get(c).is_mandatory_linebreak() {
            previous = None;
            continue;
        }
        let Some((start, prev)) = previous.replace((i, c)) else { continue };
        const MARKS: &str = "~～♥♡";
        keep.push(
            (tail.start > 0 && tail.contains(&i))
                || (prev == '–' && c.is_numeric() && text[..start].ends_with(char::is_numeric))
                || (is_hangul(prev) && (c.is_alphanumeric() || MARKS.contains(c)))
                || (is_hangul(c)
                    && (prev.is_alphanumeric() || closing(prev) || "%％°℃℉".contains(prev) || MARKS.contains(prev)))
                || (matches!(prev, ' ' | '/') && separator(lang, text, start, prev)),
        );
    }
    if !keep.contains(&true) {
        return None;
    }
    // The callback is Fn + Sync, scoped to a single layout build.
    let next = AtomicUsize::new(0);
    Some(move |_| keep.get(next.fetch_add(1, Ordering::Relaxed))?.then_some(false))
}

// CLDR 48 en short/narrow unit patterns. Select unambiguous symbols only:
// e.g. "in" must still wrap in "10 in the morning".
const UNITS: &[&str] = &[
    "%", "‰", "°", "°C", "°F", "mm", "cm", "m", "km", "m²", "m³", "km²", "ft", "mg", "g", "kg", "lb", "oz", "mL", "L",
    "ms", "s", "min", "h", "km/h", "m/s", "mph", "Hz", "kHz", "MHz", "GHz", "W", "kW", "V",
    // Common spellings and music notation outside those CLDR patterns.
    "℃", "℉", "ml", "l", "dB", "bpm", "BPM",
];

const SHORT_WORDS: &[(&str, &[u8])] = &[("cs", b"ksvzouai"), ("sk", b"ksvzouai"), ("pl", b"aiouwz")];

fn currency(c: char) -> bool {
    Properties::get(c).general_category() == Category::CurrencySymbol
}

fn separator(lang: &str, text: &str, i: usize, sep: char) -> bool {
    let boundary = |c: char| c.is_whitespace() || (sep == '/' && c == '/');
    let left = text[..i].rsplit(boundary).next().unwrap_or_default();
    let right = text[i + 1..].split(boundary).next().unwrap_or_default();
    if left.is_empty() || right.is_empty() {
        return false;
    }
    let unit = right.trim_end_matches(punctuation);
    if sep == '/' {
        let compound = &text[i - left.len()..i + 1 + unit.len()];
        return UNITS.contains(&compound);
    }
    if lang.eq_ignore_ascii_case("fr") && (left.ends_with('«') || right.starts_with(['»', ':', ';', '!', '?'])) {
        return true;
    }
    let word = left.trim_start_matches(|c| {
        matches!(Properties::get(c).general_category(), Category::OpenPunctuation | Category::InitialPunctuation)
            || matches!(c, '„' | '"')
    });
    if let [letter] = word.as_bytes() {
        let letter = letter.to_ascii_lowercase();
        if SHORT_WORDS.iter().any(|(code, set)| lang.eq_ignore_ascii_case(code) && set.contains(&letter)) {
            return true;
        }
    }
    let money = |s: &str| s.starts_with(currency) && s.chars().count() == 1;
    if matches!(word, "№" | "N°" | "n°" | "No.") || money(word) {
        return unit.starts_with(char::is_numeric);
    }
    let number = word.trim_start_matches(|c| matches!(c, '+' | '-' | '−') || currency(c));
    if !number.ends_with(char::is_numeric) || !number.chars().all(|c| c.is_numeric() || ".,/-–".contains(c)) {
        return false;
    }
    let thousands =
        number.len() <= 3 && unit.len() == 3 && number.bytes().chain(unit.bytes()).all(|b| b.is_ascii_digit());
    thousands || UNITS.contains(&unit) || money(unit) || (unit == "mi" && lang.eq_ignore_ascii_case("en"))
}
