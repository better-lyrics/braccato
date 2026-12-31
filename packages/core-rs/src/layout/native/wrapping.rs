//! Tailor soft breaks only. ICU still handles punctuation, complex scripts and
//! dictionary boundaries. Never insert characters into the shaped text: timed
//! parts use its UTF-8 offsets to find their glyphs.
use crate::text::is_hangul;
use parley::{StyleProperty, StyleRunBuilder, TextWrapMode};
use unicode_segmentation::UnicodeSegmentation;

pub(super) fn apply(builder: &mut StyleRunBuilder<'_, ()>, style: u16, text: &str, lang: &str) {
    if text.chars().any(|c| is_hangul(c) || c == '–') {
        builder.set_line_break_override(Some(&|pair| {
            if pair.before == '–' && pair.before_before.is_some_and(char::is_numeric) && pair.after.is_numeric() {
                return Some(false);
            }
            // Keep trailing lyric marks with the syllable and particles with the preceding word.
            const MARKS: &str = "~～♥♡";
            ((is_hangul(pair.before) && (pair.after.is_alphanumeric() || MARKS.contains(pair.after)))
                || (is_hangul(pair.after)
                    && (pair.before.is_alphanumeric()
                        || "%％°℃℉)]}）】」』’”".contains(pair.before)
                        || MARKS.contains(pair.before))))
            .then_some(false)
        }));
    }

    let tail = trailing_cluster(text);
    let language = lang.split('-').next().unwrap_or_default();
    let separators = text.match_indices([' ', '/']).filter_map(|(i, separator)| {
        if tail.is_some_and(|(start, _)| i >= start) {
            return None;
        }
        // Stop at the next slash too when scanning a slash-delimited token.
        let boundary = |c: char| c.is_whitespace() || (separator == "/" && c == '/');
        let left = text[..i].rsplit(boundary).next().unwrap_or_default();
        let right = text[i + 1..].split(boundary).next().unwrap_or_default();
        let unit = right.trim_end_matches([',', '.', '!', '?', ';', ':', ')', ']', '»', '”']);
        let keep = if separator == "/" {
            matches!((left, unit), ("km", "h") | ("m", "s"))
        } else {
            !left.is_empty() && !right.is_empty() && keep_together(language, left, right, unit)
        };
        keep.then_some((i, separator))
    });

    // Parley uses the preceding cluster's wrap mode at each boundary. Mark only
    // that cluster, so a word wider than the line still has emergency breaks.
    let mut start = 0;
    let mut protected = None;
    for (i, cluster) in separators.chain(tail) {
        let nowrap = *protected.get_or_insert_with(|| {
            builder.push_modified_style(style, None, [StyleProperty::TextWrapMode(TextWrapMode::NoWrap)])
        });
        builder.push_style_run(style, start..i);
        builder.push_style_run(nowrap, i..i + cluster.len());
        start = i + cluster.len();
    }
    builder.push_style_run(style, start..);
}

// Protect the boundary before final punctuation, leaving mid-line dashes to ICU.
fn trailing_cluster(text: &str) -> Option<(usize, &str)> {
    let text = text.trim_end();
    let prefix = text.trim_end_matches(|c: char| "-–—….,!?;:’”»›)]}」』】。！？、\"'".contains(c));
    if prefix.len() == text.len() {
        return None;
    }
    // A ligature takes its first letter's wrap mode. Cover the common endings
    // in Satoshi and Noto Sans without breaking the ligature to style it.
    for ending in ["ffi", "ffl", "ff", "fi", "fl", "ft"] {
        if prefix.ends_with(ending) {
            return Some((prefix.len() - ending.len(), ending));
        }
    }
    prefix.grapheme_indices(true).next_back()
}

fn keep_together(lang: &str, left: &str, right: &str, unit: &str) -> bool {
    let word = left.trim_start_matches(['(', '[', '«', '„', '“', '"']);
    if lang.eq_ignore_ascii_case("fr") && (left.ends_with('«') || right.starts_with(['»', ':', ';', '!', '?'])) {
        return true;
    }
    if word.len() == 1 {
        let letter = word.as_bytes()[0].to_ascii_lowercase();
        if (lang.eq_ignore_ascii_case("cs") || lang.eq_ignore_ascii_case("sk")) && b"ksvzouai".contains(&letter)
            || lang.eq_ignore_ascii_case("pl") && b"aiouwz".contains(&letter)
        {
            return true;
        }
    }

    const UNITS: &[&str] = &[
        "%", "‰", "°", "°C", "°F", "℃", "℉", "€", "$", "£", "¥", "mm", "cm", "m", "km", "m²", "m³", "km²", "ft", "mg",
        "g", "kg", "lb", "oz", "ml", "mL", "L", "l", "ms", "s", "min", "h", "km/h", "m/s", "mph", "Hz", "kHz", "MHz",
        "GHz", "W", "kW", "V", "dB", "bpm", "BPM",
    ];
    if matches!(word, "№" | "N°" | "n°" | "No." | "$" | "€" | "£" | "¥") {
        return unit.starts_with(char::is_numeric);
    }
    // Exact symbols only. For instance, "10 in the morning" is ordinary prose.
    let number = word.trim_start_matches(['+', '-', '−', '€', '$', '£', '¥']);
    let thousands = (1..=3).contains(&number.len())
        && number.bytes().all(|b| b.is_ascii_digit())
        && unit.len() == 3
        && unit.bytes().all(|b| b.is_ascii_digit());
    thousands
        || (number.ends_with(char::is_numeric)
            && number.chars().all(|c| c.is_numeric() || matches!(c, '.' | ',' | '/' | '-' | '–'))
            && (UNITS.contains(&unit) || (unit == "mi" && lang.eq_ignore_ascii_case("en"))))
}
