//! The song as the renderer thinks about it: lines made of rows, rows made of word groups, groups
//! made of timed parts. Built from the `Lyric` array with the same rules the DOM renderer used, and
//! free of any browser type so it can be tested natively.

use crate::model::{Lyric, LyricPart, LyricsOptions, SyncType};
use crate::text;
use crate::theme::CommentSettings;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Align {
    Left,
    Right,
    Center,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RowKind {
    Main,
    Background(u32),
    /// A timed romanization, drawn in the romanization pill and animated like the lyric.
    Romanization,
}

/// A timed word: one whitespace-free piece of a provider part.
#[derive(Clone, Debug, PartialEq)]
pub struct Part {
    pub structure: crate::formula::Structure,
    pub text: String,
    pub start_s: f32,
    pub duration_s: f32,
    pub row: usize,
    pub group: usize,
    pub background: bool,
    /// No duration of its own: it fades in rather than being swept.
    pub line_synced: bool,
    /// Held past `blyrics-long-word-threshold`, in a word of at most `blyrics-long-word-max-letters`
    /// letters.
    pub long_word: bool,
    /// Whether independent letter transforms preserve shaping and direction.
    pub can_split: bool,
    pub rtl: bool,
    pub explicit: bool,
    pub expression: Option<crate::animation::Expression>,
}

impl Part {
    pub fn end_s(&self) -> f32 {
        self.start_s + self.duration_s
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Group {
    pub joining: bool,
    pub row: usize,
    pub kind: RowKind,
    /// Indices into `Line::parts`, in order.
    pub parts: Vec<usize>,
    pub background: bool,
    /// Longer than twice the wrap threshold: flows inline and may break between letters.
    pub long: bool,
    /// Preceded by a space in its row.
    pub spaced: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub kind: RowKind,
    /// Groups in order, each preceded by a space when `spaced` says so.
    pub groups: Vec<usize>,
    pub spaced_before: Vec<bool>,
    pub text: String,
    pub rtl: bool,
    /// Holds a right-to-left character, so its words flow as ordinary bidi text.
    pub bidi_sensitive: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    pub start_s: f32,
    pub duration_s: f32,
    pub agent: Option<String>,
    pub rtl: bool,
    pub instrumental: bool,
    pub blank: bool,
    pub lang: String,
    pub rows: Vec<Row>,
    pub groups: Vec<Group>,
    pub parts: Vec<Part>,
    pub translation: Option<(String, String)>,
    /// An untimed romanization, shown as plain text in the pill.
    pub romanization: Option<String>,
    /// Text the theme puts above the no-lyrics message (`--blyrics-no-lyrics-icon`).
    pub icon: Option<String>,
}

impl Line {
    pub fn end_s(&self) -> f32 {
        self.start_s + self.duration_s
    }

    pub fn has_text(&self) -> bool {
        !self.instrumental && !self.blank
    }
}

#[derive(Clone, Debug)]
pub struct Song {
    pub sync: SyncType,
    pub lines: Vec<Line>,
    pub credits: Option<String>,
    pub no_lyrics: bool,
}

/// What decorations the view shows from the lyrics' own fields, decided by the host.
#[derive(Clone, Copy, Debug, Default)]
pub struct Decorations {
    pub translations: bool,
    pub romanizations: bool,
}

/// Decorations a host hung on one line after the lyrics were given (`injectTranslation`,
/// `injectRomanization`). They are shown whatever `Decorations` says, take the place of the line's
/// own, and belong to the line's lyric: a swap keeps them on a line that is the same lyric, even one
/// rebuilt for its timing, and drops them from a line whose words or own decorations changed
/// (`carry_hung`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Hung {
    /// Text and language.
    pub translation: Option<(String, String)>,
    /// Text, and the timed parts that sweep it, if it has any.
    pub romanization: Option<(String, Option<Vec<LyricPart>>)>,
}

pub fn build_song(
    lyrics: &[Lyric],
    hung: &[Hung],
    options: &LyricsOptions,
    settings: &CommentSettings,
    decorations: Decorations,
) -> Song {
    let rules = LineRules::from(settings);
    let sync = crate::model::detect_sync_type(lyrics, rules.disable_richsync);
    let langs = resolve_languages(lyrics, options.language.as_deref());
    let none = Hung::default();
    let mut lines: Vec<Line> = lyrics
        .iter()
        .enumerate()
        .map(|(index, lyric)| {
            build_line(lyric, hung.get(index).unwrap_or(&none), langs[index], sync, &rules, decorations)
        })
        .collect();
    inherit_instrumental_neighbours(lyrics, &mut lines);
    let credits = options
        .songwriters
        .as_ref()
        .filter(|names| !names.is_empty() && !options.no_lyrics && !settings.hide_credits)
        .map(|names| join_names(names));
    Song { sync, lines, credits, no_lyrics: options.no_lyrics }
}

fn join_names(names: &[String]) -> String {
    match names {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} & {}", rest.join(", "), last),
    }
}

/// Only these settings change the words, their timing or their grouping.
/// A viewport formula can change them between a build and a late decoration.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct LineRules {
    long_word_threshold_ms: f32,
    long_word_wrap_threshold: usize,
    long_word_max_letters: usize,
    line_synced_delay_ms: f32,
    disable_richsync: bool,
}

impl From<&CommentSettings> for LineRules {
    fn from(settings: &CommentSettings) -> Self {
        Self {
            long_word_threshold_ms: settings.long_word_threshold_ms,
            long_word_wrap_threshold: settings.long_word_wrap_threshold,
            long_word_max_letters: settings.long_word_max_letters,
            line_synced_delay_ms: settings.line_synced_delay_ms,
            disable_richsync: settings.disable_richsync,
        }
    }
}

#[cfg(any(target_arch = "wasm32", test))]
impl Song {
    /// Reuse the language and sync decisions made across the whole song.
    /// Instrumentals inherit their neighbours and ignore decorations.
    pub(crate) fn redecorate(
        &self,
        index: usize,
        lyrics: &[Lyric],
        hung: &[Hung],
        rules: &LineRules,
        decorations: Decorations,
    ) -> Option<Line> {
        let old = self.lines.get(index)?;
        if old.instrumental {
            return None;
        }
        let line = build_line(lyrics.get(index)?, hung.get(index)?, &old.lang, self.sync, rules, decorations);
        (line != *old).then_some(line)
    }
}

fn build_line(
    lyric: &Lyric,
    hung: &Hung,
    lang: &str,
    sync: SyncType,
    settings: &LineRules,
    decorations: Decorations,
) -> Line {
    let mut line = Line {
        start_s: (lyric.start_time_ms / 1000.0) as f32,
        duration_s: (lyric.duration_ms / 1000.0) as f32,
        agent: lyric.agent.clone().filter(|a| !a.is_empty()),
        rtl: text::first_strong_direction(&lyric.words) == Some(text::Direction::Rtl),
        instrumental: lyric.is_instrumental,
        blank: !lyric.is_instrumental && lyric.words.trim().is_empty(),
        lang: lang.to_string(),
        rows: Vec::new(),
        groups: Vec::new(),
        parts: Vec::new(),
        translation: None,
        romanization: None,
        icon: None,
    };
    if lyric.is_instrumental {
        return line;
    }

    if let Some(parts) = lyric.parts.as_ref().filter(|parts| !parts.is_empty() && sync == SyncType::Richsync) {
        settings.add_parts(&mut line, parts.iter().flat_map(tokens_of), false);
    } else {
        let source = LyricPart { start_time_ms: lyric.start_time_ms, ..Default::default() };
        let tokens = line_synced_parts(&lyric.words, &source, settings.line_synced_delay_ms);
        settings.add_parts(&mut line, tokens, false);
    }

    let (romanization, timed_romanization) = match &hung.romanization {
        Some((text, timed)) => (Some(text), timed.as_ref()),
        None if decorations.romanizations => (lyric.romanization.as_ref(), lyric.timed_romanization.as_ref()),
        None => (None, None),
    };
    let timed = timed_romanization.filter(|p| !p.is_empty() && sync == SyncType::Richsync);
    if let Some(parts) = timed {
        settings.add_parts(&mut line, parts.iter().flat_map(tokens_of), true);
    } else if let Some(roman) = romanization.filter(|r| !r.trim().is_empty() && !same_text(r, &lyric.words)) {
        line.romanization = Some(roman.clone());
    }
    settings.finish_rows(&mut line);
    let translation = match &hung.translation {
        Some(hung) => Some(hung.clone()),
        None if decorations.translations => {
            lyric.translation.as_ref().map(|t| (t.text.clone(), t.lang.clone())).or_else(|| {
                lyric
                    .translations
                    .as_ref()
                    .and_then(|map| map.iter().next().map(|(lang, text)| (text.clone(), lang.clone())))
            })
        }
        None => None,
    };
    line.translation = translation.filter(|(text, _)| !text.trim().is_empty() && !same_text(text, &lyric.words));
    line
}

/// Where each line of a new song came from in the one it replaces: the old line's index, or `None`
/// for a line with no counterpart.
///
/// Lines equal in both, in the same order, are found first (a longest common subsequence); between
/// two of those, the lines that changed are paired off in order, so a line edited in place keeps
/// its place, and only what is left over is new or gone. This is the DOM renderer's swap: lines the
/// two share stay as they were, and a rebuilt line takes over the one it replaces.
pub fn match_lines<T: PartialEq>(old: &[T], new: &[T]) -> Vec<Option<usize>> {
    // The walk always takes a matching first pair. Keep that prefix out
    // of the quadratic table, including when the whole song is unchanged.
    let prefix = old.iter().zip(new).take_while(|(a, b)| a == b).count();
    let mut origins: Vec<_> = (0..new.len()).map(|i| (i < prefix).then_some(i)).collect();
    let (old, new) = (&old[prefix..], &new[prefix..]);
    let (n, m) = (old.len(), new.len());
    if n == 0 || m == 0 {
        return origins;
    }
    // common[i][j]: the longest common subsequence of old[i..] and new[j..].
    let mut common = vec![vec![0u32; m + 1]; n + 1];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            common[i][j] =
                if old[i] == new[j] { common[i + 1][j + 1] + 1 } else { common[i + 1][j].max(common[i][j + 1]) };
        }
    }
    let (mut i, mut j) = (0, 0);
    // Unmatched runs since the last shared line, paired off when the next one is reached.
    let (mut old_run, mut new_run): (Vec<usize>, Vec<usize>) = (Vec::new(), Vec::new());
    let pair = |old_run: &mut Vec<usize>, new_run: &mut Vec<usize>, origins: &mut Vec<Option<usize>>| {
        for (&o, &n) in old_run.iter().zip(new_run.iter()) {
            origins[prefix + n] = Some(prefix + o);
        }
        old_run.clear();
        new_run.clear();
    };
    while i < n && j < m {
        if old[i] == new[j] {
            pair(&mut old_run, &mut new_run, &mut origins);
            origins[prefix + j] = Some(prefix + i);
            i += 1;
            j += 1;
        } else if common[i + 1][j] >= common[i][j + 1] {
            old_run.push(i);
            i += 1;
        } else {
            new_run.push(j);
            j += 1;
        }
    }
    old_run.extend(i..n);
    new_run.extend(j..m);
    pair(&mut old_run, &mut new_run, &mut origins);
    origins
}

/// What the host hung on each line of a swap, given where each line came from (`match_lines`). A
/// line keeps what was hung on the one it came from only when it is the same lyric, its words and its
/// own decorations, as the DOM renderer does: one rebuilt for its timing keeps them, while an edited
/// line, or another lyric paired into its place, would show decorations made for other text.
pub fn carry_hung(old: &[Lyric], hung: &[Hung], new: &[Lyric], origins: &[Option<usize>]) -> Vec<Hung> {
    let same_lyric = |a: &Lyric, b: &Lyric| {
        a.words == b.words
            && a.translation == b.translation
            && a.translations == b.translations
            && a.romanization == b.romanization
            && a.timed_romanization == b.timed_romanization
    };
    new.iter()
        .zip(origins)
        .map(|(lyric, origin)| {
            origin
                .filter(|&o| old.get(o).is_some_and(|before| same_lyric(before, lyric)))
                .and_then(|o| hung.get(o).cloned())
                .unwrap_or_default()
        })
        .collect()
}

/// Decorations equal to the lyric (ignoring case, punctuation and edges) are not shown.
fn same_text(a: &str, b: &str) -> bool {
    let normal = |s: &str| {
        let mut lower = s.to_lowercase();
        lower.retain(|c| !c.is_ascii_punctuation() && !is_unicode_punctuation(c));
        lower
    };
    a == b || normal(a).trim() == normal(b).trim()
}

fn is_unicode_punctuation(c: char) -> bool {
    matches!(c as u32, 0x2010..=0x2027 | 0x3000..=0x303F | 0xFF01..=0xFF0F | 0x00A1 | 0x00BF | 0x060C | 0x061F)
}

/// Alternating runs of whitespace and non-whitespace, borrowed from the source.
fn runs(text: &str) -> impl Iterator<Item = (&str, bool)> {
    let mut chars = text.char_indices().map(|(i, c)| (i, c.is_whitespace())).peekable();
    std::iter::from_fn(move || {
        let (start, space) = chars.next()?;
        while chars.next_if(|&(_, next)| next == space).is_some() {}
        let end = chars.peek().map_or(text.len(), |&(i, _)| i);
        Some((&text[start..end], space))
    })
}

pub fn split_whitespace_tokens(text: &str) -> Vec<&str> {
    runs(text).map(|(text, _)| text).collect()
}

/// A whitespace-free piece of a part, or the space between pieces.
struct Token<'a> {
    source: &'a LyricPart,
    text: &'a str,
    space: bool,
    start_ms: f64,
    duration_ms: f64,
}

/// A lyric with no timed parts becomes one zero-duration part per word, a fixed delay apart.
fn line_synced_parts<'a>(text: &'a str, source: &'a LyricPart, delay_ms: f32) -> impl Iterator<Item = Token<'a>> {
    let mut word = 0usize;
    runs(text).map(move |(text, space)| {
        let start_ms = source.start_time_ms + word as f64 * delay_ms as f64;
        word += usize::from(!space);
        Token { source, text, space, start_ms, duration_ms: 0. }
    })
}

fn tokens_of(source: &LyricPart) -> impl Iterator<Item = Token<'_>> {
    // Timed pieces divide the part by UTF-16 length, excluding spaces.
    let length = source.words.chars().filter(|c| !c.is_whitespace()).map(char::len_utf16).sum::<usize>().max(1) as f64;
    let mut cursor = 0.;
    runs(&source.words).map(move |(text, space)| {
        let (start_ms, duration_ms) = if space {
            (source.start_time_ms, 0.)
        } else {
            let start = (source.duration_ms * cursor / length).round();
            cursor += text.encode_utf16().count() as f64;
            let end = (source.duration_ms * cursor / length).round();
            (source.start_time_ms + start, end - start)
        };
        Token { source, text, space, start_ms, duration_ms }
    })
}

impl LineRules {
    fn row_for(line: &mut Line, kind: RowKind) -> usize {
        if let Some(index) = line.rows.iter().position(|row| row.kind == kind) {
            return index;
        }
        line.rows.push(Row {
            kind,
            groups: Vec::new(),
            spaced_before: Vec::new(),
            text: String::new(),
            rtl: false,
            bidi_sensitive: false,
        });
        line.rows.len() - 1
    }

    fn add_parts<'a>(&self, line: &mut Line, tokens: impl Iterator<Item = Token<'a>>, romanized: bool) {
        Self::row_for(line, if romanized { RowKind::Romanization } else { RowKind::Main });
        // A space ends the open group in every row. Only a row with a group
        // before this boundary gets a space before its next group.
        let mut after_space = 0;
        let mut open_group: Option<(usize, RowKind, bool, u32)> = None;
        for token in tokens {
            if token.space {
                open_group = None;
                after_space = line.groups.len();
                continue;
            }
            let part = token.source;
            let background_group = part.background_group.unwrap_or(0);
            let kind = if romanized {
                RowKind::Romanization
            } else if part.is_background {
                RowKind::Background(background_group)
            } else {
                RowKind::Main
            };
            let row = Self::row_for(line, kind);
            let continues = open_group.is_some_and(|(_, k, bg, bg_group)| {
                k == kind && bg == part.is_background && bg_group == background_group
            });
            let group = if continues {
                open_group.unwrap().0
            } else {
                let spaced = line.rows[row].groups.last().is_some_and(|&previous| previous < after_space);
                line.groups.push(Group {
                    joining: false,
                    row,
                    kind,
                    parts: Vec::new(),
                    background: part.is_background,
                    long: false,
                    spaced,
                });
                let group = line.groups.len() - 1;
                line.rows[row].groups.push(group);
                line.rows[row].spaced_before.push(spaced);
                open_group = Some((group, kind, part.is_background, background_group));
                group
            };
            let start_s = (token.start_ms / 1000.0) as f32;
            let duration_s = (token.duration_ms / 1000.0) as f32;
            line.parts.push(Part {
                structure: Default::default(),
                text: token.text.to_string(),
                start_s,
                duration_s,
                row,
                group,
                background: part.is_background,
                line_synced: part.duration_ms == 0.0,
                long_word: token.duration_ms > self.long_word_threshold_ms as f64,
                can_split: false,
                explicit: part.explicit,
                expression: part.expression.clone(),
                rtl: !token.text.is_ascii()
                    && token.text.chars().any(|c| text::char_direction(c) == Some(text::Direction::Rtl)),
            });
            line.groups[group].parts.push(line.parts.len() - 1);
        }
    }

    /// Settles what depends on whole rows and groups: direction, bidi sensitivity, long groups and
    /// which parts split into letters.
    fn finish_rows(&self, line: &mut Line) {
        // Row group indices and spaces move with the row. Only group and
        // part back-references need to follow a sorted backing vocal.
        line.rows.sort_by_key(|row| match row.kind {
            RowKind::Main => 0,
            RowKind::Background(group) => 1 + group as u64,
            RowKind::Romanization => u64::MAX,
        });
        for (index, row) in line.rows.iter_mut().enumerate() {
            for (i, &word) in row.groups.iter().enumerate() {
                if row.spaced_before[i] {
                    row.text.push(' ');
                }
                let start = row.text.len();
                let group = &mut line.groups[word];
                group.row = index;
                for &p in &group.parts {
                    let part = &mut line.parts[p];
                    part.row = index;
                    row.bidi_sensitive |= part.rtl;
                    row.text.push_str(&part.text);
                }
                self.finish_group(word, group, &mut line.parts, &row.text[start..]);
            }
            row.rtl = text::first_strong_direction(&row.text) == Some(text::Direction::Rtl);
        }
    }

    fn finish_group(&self, word: usize, group: &mut Group, parts: &mut [Part], text: &str) {
        let limit = 2 * self.long_word_wrap_threshold.max(1);
        let max_letters = self.long_word_max_letters;
        // Bytes bound both thresholds. Count graphemes across syllable
        // boundaries only when that could change one of these decisions.
        let count = if text.len() > limit || (max_letters > 0 && text.len() > max_letters) {
            text::letter_count(text) as usize
        } else {
            text.len()
        };
        group.long = count > limit;
        let capped = max_letters > 0 && count > max_letters;
        let ascii = text.is_ascii();
        group.joining = !ascii && text::has_joining_script(text);
        let can_split = ascii || (!group.joining && !text::is_mixed_direction(text));
        let mut offset = 0;
        for (syllable, &p) in group.parts.iter().enumerate() {
            let part = &mut parts[p];
            let letters = text::letter_count(&part.text);
            part.structure = crate::formula::Structure {
                word: word as u32,
                syllables: group.parts.len() as u32,
                syllable: syllable as u32,
                offset,
                syllable_letters: letters,
                letter_ms: if part.line_synced { 0. } else { part.duration_s * 1000. / letters.max(1) as f32 },
                ..Default::default()
            };
            offset += letters;
            part.long_word &= !capped;
            part.can_split = can_split;
        }
        for &p in &group.parts {
            parts[p].structure.word_letters = offset;
        }
    }
}

/// Instrumental lines take the agent and direction of the nearest sung line, looking forward first.
fn inherit_instrumental_neighbours(lyrics: &[Lyric], lines: &mut [Line]) {
    for (index, line) in lines.iter_mut().enumerate() {
        if !line.instrumental {
            continue;
        }
        let nearest = |want: &dyn Fn(usize) -> bool| -> Option<usize> {
            (index + 1..lyrics.len()).find(|&i| want(i)).or_else(|| (0..index).rev().find(|&i| want(i)))
        };
        let agent_source =
            nearest(&|i| !lyrics[i].is_instrumental && lyrics[i].agent.as_deref().is_some_and(|a| !a.is_empty()));
        let text_source = nearest(&|i| !lyrics[i].is_instrumental && !lyrics[i].words.trim().is_empty());
        line.agent = agent_source.and_then(|i| lyrics[i].agent.clone());
        line.rtl =
            text_source.is_some_and(|i| text::first_strong_direction(&lyrics[i].words) == Some(text::Direction::Rtl));
    }
}

/// The `lang` of every line: the source language, unless a line's own script says otherwise.
fn resolve_languages<'a>(lyrics: &[Lyric], source: Option<&'a str>) -> Vec<&'a str> {
    let language = match source.map(str::trim) {
        None | Some("") | Some("auto") | Some("und") => "",
        Some(lang) => lang,
    };
    let hint = |lyric: &Lyric| {
        let (mut kana, mut hangul, mut han) = (false, false, false);
        if !lyric.is_instrumental && !lyric.words.is_ascii() {
            for c in lyric.words.chars() {
                match c as u32 {
                    0x3040..=0x30FF | 0x31F0..=0x31FF => kana = true,
                    0xAC00..=0xD7AF | 0x1100..=0x11FF | 0x3130..=0x318F => hangul = true,
                    0x4E00..=0x9FFF | 0x3400..=0x4DBF => han = true,
                    _ => {}
                }
            }
        }
        let lang = if kana {
            Some("ja")
        } else if hangul {
            Some("ko")
        } else {
            None
        };
        (lang, han)
    };
    let hints: Vec<_> = lyrics.iter().map(hint).collect();
    let mut languages = hints.iter().filter_map(|&(hint, _)| hint);
    let song_hint = languages.next().filter(|&first| languages.all(|lang| lang == first));
    let is_cjk = |lang: &str| {
        let primary = lang.split('-').next().unwrap_or("");
        matches!(primary, "ja" | "ko" | "zh" | "yue") || lang.contains("-Hans") || lang.contains("-Hant")
    };
    let fallback = if is_cjk(language) { language } else { song_hint.unwrap_or(language) };
    let primary = fallback.split('-').next();
    let cjk = is_cjk(fallback);
    lyrics
        .iter()
        .zip(hints)
        .map(|(lyric, (hint, has_han))| {
            if lyric.is_instrumental {
                ""
            } else if let Some(h) = hint.filter(|h| primary != Some(*h)) {
                h
            } else if has_han && !cjk {
                ""
            } else {
                fallback
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn part(start: f64, words: &str, duration: f64) -> LyricPart {
        LyricPart { start_time_ms: start, words: words.into(), duration_ms: duration, ..Default::default() }
    }

    fn lyric(parts: Vec<LyricPart>) -> Lyric {
        let words = parts.iter().map(|p| p.words.as_str()).collect::<String>();
        Lyric {
            start_time_ms: parts[0].start_time_ms,
            words,
            duration_ms: 2000.0,
            parts: Some(parts),
            ..Default::default()
        }
    }

    #[test]
    fn syllables_join_into_one_group_and_spaces_split_groups() {
        let lyrics = vec![lyric(vec![
            part(0.0, "The ", 300.0),
            part(300.0, "ket", 200.0),
            part(500.0, "tle ", 300.0),
            part(800.0, "starts", 400.0),
        ])];
        let song =
            build_song(&lyrics, &[], &LyricsOptions::default(), &CommentSettings::default(), Decorations::default());
        let line = &song.lines[0];
        assert_eq!(song.sync, SyncType::Richsync);
        assert_eq!(line.parts.iter().map(|p| p.text.as_str()).collect::<Vec<_>>(), ["The", "ket", "tle", "starts"]);
        assert_eq!(line.groups.len(), 3);
        assert_eq!(line.groups[1].parts, vec![1, 2]);
        assert_eq!(line.rows[0].spaced_before, vec![false, true, true]);
    }

    #[test]
    fn background_parts_get_their_own_row() {
        let mut bg = part(1000.0, "(let it land)", 900.0);
        bg.is_background = true;
        let lyrics = vec![lyric(vec![part(0.0, "land ", 500.0), bg])];
        let song =
            build_song(&lyrics, &[], &LyricsOptions::default(), &CommentSettings::default(), Decorations::default());
        let line = &song.lines[0];
        assert_eq!(line.rows.len(), 2);
        assert_eq!(line.rows[1].kind, RowKind::Background(0));
        let bg_parts: Vec<_> = line.parts.iter().filter(|p| p.background).map(|p| (p.text.as_str(), p.row)).collect();
        assert_eq!(bg_parts, [("(let", 1), ("it", 1), ("land)", 1)]);
        // Pro-rated by characters: "(let" is 4 of 11 non-space characters.
        let first = line.parts.iter().find(|p| p.text == "(let").unwrap();
        assert!((first.duration_s - 0.327).abs() < 0.002);
    }

    #[test]
    fn spaces_follow_their_backing_rows_through_sorting() {
        let backing =
            |group, text| LyricPart { is_background: true, background_group: Some(group), ..part(0., text, 500.) };
        let lyrics = [lyric(vec![
            part(0., "main", 500.),
            backing(8, "eight"),
            backing(2, "two\u{2003}"),
            backing(8, "next"),
            part(500., "tail", 500.),
            backing(2, "more"),
            backing(8, "again"),
        ])];
        let song = build_song(&lyrics, &[], &Default::default(), &Default::default(), Default::default());
        let line = &song.lines[0];
        assert_eq!(
            line.rows.iter().map(|row| row.text.as_str()).collect::<Vec<_>>(),
            ["main tail", "two more", "eight nextagain",]
        );
        assert_eq!(line.parts.iter().map(|part| part.row).collect::<Vec<_>>(), [0, 2, 1, 2, 0, 1, 2]);
        for (word, group) in line.groups.iter().enumerate() {
            assert_eq!(line.rows[group.row].kind, group.kind);
            for &i in &group.parts {
                assert_eq!(line.parts[i].structure.word, word as u32);
            }
        }
    }

    #[test]
    fn timed_words_divide_the_duration_by_utf16_length_without_spaces() {
        let lyrics = [lyric(vec![part(0., "a 😀\tnoon", 700.)])];
        let song = build_song(&lyrics, &[], &Default::default(), &Default::default(), Default::default());
        let durations: Vec<_> = song.lines[0].parts.iter().map(|p| p.duration_s).collect();
        assert_eq!(durations, [0.1, 0.2, 0.4]);
    }

    #[test]
    fn updating_one_decoration_matches_rebuilding_the_whole_song() {
        let mut first = lyric(vec![part(0., "かな", 1200.)]);
        first.agent = Some("v2".into());
        let words = Lyric {
            words: "漢字".into(),
            start_time_ms: 2000.,
            duration_ms: 1200.,
            translation: Some(crate::model::OldTranslation { text: "Original".into(), lang: "en".into() }),
            ..Default::default()
        };
        let lyrics = [first, Lyric { is_instrumental: true, ..Default::default() }, words];
        let options = LyricsOptions { language: Some("en".into()), ..Default::default() };
        let show = Decorations { translations: true, romanizations: true };
        let settings = CommentSettings::default();
        let rules = LineRules::from(&settings);
        let build = |hung: &[Hung]| build_song(&lyrics, hung, &options, &settings, show);
        let mut song = build(&[]);
        let mut hung = vec![Hung::default(); 3];
        hung[1].translation = Some(("Ignored".into(), "en".into()));
        assert!(song.redecorate(1, &lyrics, &hung, &rules, show).is_none());
        let timed = [part(2000., "kan ", 500.), part(2500., "ji", 700.)];
        for value in [
            Hung {
                translation: Some(("New".into(), "en".into())),
                romanization: Some(("kan ji".into(), Some(timed.into()))),
            },
            Hung { translation: None, romanization: Some(("kan ji".into(), None)) },
            Hung::default(),
        ] {
            hung[2] = value;
            song.lines[2] = song.redecorate(2, &lyrics, &hung, &rules, show).unwrap();
            assert_eq!(song.lines[2].lang, "ja");
            assert_eq!(song.lines, build(&hung).lines);
            assert!(song.redecorate(2, &lyrics, &hung, &rules, show).is_none());
        }
    }

    #[test]
    fn line_synced_words_are_staggered() {
        let lyrics =
            vec![Lyric { start_time_ms: 1000.0, words: "a b  c".into(), duration_ms: 2000.0, ..Default::default() }];
        let song =
            build_song(&lyrics, &[], &LyricsOptions::default(), &CommentSettings::default(), Decorations::default());
        let starts: Vec<f32> = song.lines[0].parts.iter().map(|p| p.start_s).collect();
        assert_eq!(starts, [1.0, 1.05, 1.1]);
        assert!(song.lines[0].parts.iter().all(|p| p.line_synced));
        assert_eq!(song.sync, SyncType::Synced);
    }

    #[test]
    fn credits_join_names() {
        assert_eq!(join_names(&["A".into(), "B".into(), "C".into()]), "A, B & C");
        assert_eq!(join_names(&["A".into(), "B".into()]), "A & B");
    }

    #[test]
    fn held_length_cap_is_independent_of_letter_transforms() {
        let lyrics =
            vec![lyric(vec![part(0.0, "ooh ", 2000.0), part(2000.0, "everybody ", 2000.0), part(4000.0, "hi", 500.0)])];
        let settings = CommentSettings::parse("/* blyrics-long-word-max-letters = 8; */");
        let song = build_song(&lyrics, &[], &LyricsOptions::default(), &settings, Decorations::default());
        let held: Vec<(bool, bool)> = song.lines[0].parts.iter().map(|p| (p.long_word, p.can_split)).collect();
        assert_eq!(held, [(true, true), (false, true), (false, true)]);
    }

    #[test]
    fn rtl_rows_are_bidi_sensitive_and_arabic_stays_joined() {
        let lyrics = vec![lyric(vec![part(0.0, "مرحبا ", 500.0), part(500.0, "world", 500.0)])];
        let song =
            build_song(&lyrics, &[], &LyricsOptions::default(), &CommentSettings::default(), Decorations::default());
        let line = &song.lines[0];
        assert!(line.rtl);
        assert!(line.rows[0].bidi_sensitive);
        assert!(!line.parts[0].can_split);
        assert!(line.parts[1].can_split);
    }

    #[test]
    fn a_swap_keeps_shared_lines_and_pairs_edited_ones_in_place() {
        // b was edited to B; x was inserted; d was dropped.
        let old = ["a", "b", "c", "d", "e"];
        let new = ["a", "B", "c", "x", "e"];
        assert_eq!(match_lines(&old, &new), vec![Some(0), Some(1), Some(2), Some(3), Some(4)]);

        let new = ["a", "x", "b", "c", "e"];
        assert_eq!(match_lines(&old, &new), vec![Some(0), None, Some(1), Some(2), Some(4)]);

        let new = ["c", "d", "e"];
        assert_eq!(match_lines(&old, &new), vec![Some(2), Some(3), Some(4)]);

        let new: [&str; 0] = [];
        assert!(match_lines(&old, &new).is_empty());
        assert_eq!(match_lines(&[] as &[&str], &["a"]), vec![None]);
    }

    #[test]
    fn a_swap_carries_hung_decorations_only_onto_the_same_lyric() {
        let at = |start: f64, words: &str| Lyric { start_time_ms: start, words: words.into(), ..Default::default() };
        let hung = vec![Hung {
            translation: Some(("It's because the moon rises quickly".into(), "en".into())),
            romanization: Some(("dal-i ppalli tteoseo geulae".into(), None)),
        }];
        let old = [at(1000.0, "달이 빨리 떠서 그래")];
        // Retimed, the line is the same lyric and keeps what was hung on it.
        assert_eq!(carry_hung(&old, &hung, &[at(1200.0, "달이 빨리 떠서 그래")], &[Some(0)]), hung);
        // Another lyric paired into its place in the swap takes none of it.
        let new = [at(900.0, "Lately, I've been thinking a lot that"), at(1200.0, "달이 빨리 떠서 그래")];
        assert_eq!(carry_hung(&old, &hung, &new, &[Some(0), None]), vec![Hung::default(); 2]);
    }

    #[test]
    fn hung_decorations_show_whatever_the_fields_say() {
        let lyrics =
            vec![Lyric { start_time_ms: 1000.0, words: "hola".into(), duration_ms: 1000.0, ..Default::default() }];
        let hung = vec![Hung { translation: Some(("hello".into(), "en".into())), romanization: None }];
        let song =
            build_song(&lyrics, &hung, &LyricsOptions::default(), &CommentSettings::default(), Decorations::default());
        assert_eq!(song.lines[0].translation, Some(("hello".into(), "en".into())));
        // A translation that only repeats the line is not shown.
        let hung = vec![Hung { translation: Some(("Hola!".into(), "en".into())), romanization: None }];
        let song =
            build_song(&lyrics, &hung, &LyricsOptions::default(), &CommentSettings::default(), Decorations::default());
        assert_eq!(song.lines[0].translation, None);
    }
}
