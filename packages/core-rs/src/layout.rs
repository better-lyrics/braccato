//! Produces `LineLayout` from either browser metrics or the native typesetter.
//! Native layout uses line shells for document semantics and styling. Glyph
//! positions, mirroring, wrap boundaries and hit geometry come from Rust.
//!
//! The DOM mirrors the DOM renderer's markup (minus its highlight copies), so wrapping, bidi
//! reordering, font fallback and per-language glyph choice are exactly what CSS produces. It stays in
//! the page with `opacity: 0`: it is what the scroll element scrolls, what a click lands on, and what
//! a screen reader reads. Nothing in it changes while the song plays, so the browser never lays it
//! out again until the size, fonts or lyrics change.
//!
//! What comes out is a `LineLayout` per line: drawable slots (one per piece of a word, so each can
//! glow on its own), the quads cut out of them, and how the sweep maps across each quad.

use crate::dom::{self, append, element, set_attr, text_node};
use crate::song::{Align, Line, RowKind, Song};
use crate::text;
use crate::theme::{self, InstrumentalIcon, Motion, RomanizationBackground, TextShadow, Theme};
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use wasm_bindgen::JsCast;
use web_sys::{CanvasRenderingContext2d, Document, DomRect, Element, HtmlCanvasElement, HtmlElement, Node, Range};

#[cfg(feature = "native-text")]
pub mod native;
pub type Rgba = [f32; 4];

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub fn right(&self) -> f32 {
        self.x + self.w
    }
    pub fn bottom(&self) -> f32 {
        self.y + self.h
    }
    pub fn union(&self, other: &Rect) -> Rect {
        let x = self.x.min(other.x);
        let y = self.y.min(other.y);
        Rect { x, y, w: self.right().max(other.right()) - x, h: self.bottom().max(other.bottom()) - y }
    }
    pub fn expand(&self, dx: f32, dy: f32) -> Rect {
        Rect { x: self.x - dx, y: self.y - dy, w: self.w + 2.0 * dx, h: self.h + 2.0 * dy }
    }
    fn relative(rect: &DomRect, origin: (f32, f32)) -> Rect {
        Rect {
            x: rect.left() as f32 - origin.0,
            y: rect.top() as f32 - origin.1,
            w: rect.width() as f32,
            h: rect.height() as f32,
        }
    }
}

/// One `fillText`: a string drawn with its left edge at `x` and its baseline at `baseline`, in line
/// coordinates. A run cut out of a longer word that must stay shaped together carries a clip.
#[derive(Clone, Debug, PartialEq)]
pub struct TextRun {
    pub text: String,
    pub font: Rc<str>,
    pub letter_spacing: Rc<str>,
    pub lang: Rc<str>,
    pub rtl: bool,
    pub x: f32,
    pub baseline: f32,
    pub clip: Option<Rect>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Ink {
    #[cfg(feature = "native-text")]
    Native(native::Shape, f32, f32),
    Text(Vec<TextRun>),
    /// A browser font with an animatable weight.
    WeightedText(Vec<TextRun>),
    /// Procedural progress ring. Only its layout bounds are needed.
    Ring,
    /// The instrumental note, drawn from its SVG path.
    Note,
    /// Text in the note's place (`--blyrics-instrumental-icon: "♫"`), centred in the square, in
    /// the CSS font given.
    NoteText(String, String),
    /// Three dots in the note's place (`--blyrics-instrumental-icon: dots`), filling the rect.
    Dots,
    /// The note filled with an image (image highlights), in the image's own colours.
    NoteImage(Rc<str>),
    /// The romanization's rounded background: a solid fill in the colour a theme set, or else
    /// the default's faint fill and border.
    Pill {
        radius: f32,
        solid: bool,
    },
    /// The text-shadows of the runs, in their own colours, without the text: drawn under the text
    /// slot that follows it, which has the same owner and rect, in the line states it is set for.
    Shadow(Vec<TextRun>, Rc<[TextShadow]>, ShadowStates),
}

/// The line states a shadow is drawn in, as bits: `REST` (neither sung nor hovered), `ACTIVE`
/// (sung), `HOVER` (hovered) and `ACTIVE_HOVER` (both). A line between states, easing from one to
/// another, draws each of its shadows at the share of the states it is set for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ShadowStates(pub u8);

impl ShadowStates {
    pub const REST: u8 = 1;
    pub const ACTIVE: u8 = 2;
    pub const HOVER: u8 = 4;
    pub const ACTIVE_HOVER: u8 = 8;
    pub const ALL: ShadowStates = ShadowStates(15);

    /// How much of the shadow shows, with the line `active` sung and `hovered` hovered, 0 to 1.
    pub fn share(self, active: f32, hovered: f32) -> f32 {
        let bit = |b: u8, w: f32| if self.0 & b != 0 { w } else { 0.0 };
        bit(Self::REST, (1.0 - active) * (1.0 - hovered))
            + bit(Self::ACTIVE, active * (1.0 - hovered))
            + bit(Self::HOVER, (1.0 - active) * hovered)
            + bit(Self::ACTIVE_HOVER, active * hovered)
    }
}

/// An element's shadows by state: `rest` always, `active` while sung and `hover` while hovered when
/// the theme sets them. Equal lists share one entry; empty ones are left out.
pub fn shadow_states(
    rest: Rc<[TextShadow]>,
    active: Option<Rc<[TextShadow]>>,
    hover: Option<Rc<[TextShadow]>>,
) -> Vec<(Rc<[TextShadow]>, ShadowStates)> {
    let active = active.unwrap_or_else(|| rest.clone());
    let by_state = [
        (ShadowStates::REST, &rest),
        (ShadowStates::ACTIVE, &active),
        (ShadowStates::HOVER, hover.as_ref().unwrap_or(&rest)),
        (ShadowStates::ACTIVE_HOVER, hover.as_ref().unwrap_or(&active)),
    ];
    let mut out: Vec<(Rc<[TextShadow]>, ShadowStates)> = Vec::new();
    for (bit, shadows) in by_state {
        if shadows.is_empty() {
            continue;
        }
        match out.iter_mut().find(|(seen, _)| seen == shadows) {
            Some((_, states)) => states.0 |= bit,
            None => out.push((shadows.clone(), ShadowStates(bit))),
        }
    }
    out
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Owner {
    /// A timed word, by index into `Line::parts`.
    Part(usize),
    Translation,
    Romanization,
    Pill,
    Credits,
    /// The theme's text above the no-lyrics message.
    Icon,
    Note,
    /// The note's image fill, drawn with the note.
    NoteImage,
}

/// How the sweep crosses a quad: the quad's left and right edges (line coordinates) map onto `a`
/// to `a + w` in word widths, read from the right for right-to-left words.
#[derive(Clone, Copy, Debug, Default)]
pub struct SweepMap {
    pub x0: f32,
    pub x1: f32,
    pub a: f32,
    pub w: f32,
    pub rtl: bool,
}

impl Glyph {
    pub fn visible_rect(&self, _slot: &Slot) -> Rect {
        #[cfg(feature = "native-text")]
        if let Some(crop) = _slot.placement.crop {
            // Preserve the caret boundary of a ligature split across timed parts.
            let left = crop.x.max(self.rect.x);
            let right = crop.right().min(self.rect.right());
            return Rect { x: left, w: (right - left).max(0.), ..crop };
        }
        self.rect
    }
}

impl SweepMap {
    /// The word-width position of line x.
    pub fn at(&self, x: f32) -> f32 {
        let width = (self.x1 - self.x0).max(1e-3);
        let along = if self.rtl { (self.x1 - x) / width } else { (x - self.x0) / width };
        self.a + self.w * along
    }
}

#[derive(Clone, Debug)]
pub struct Glyph {
    pub rect: Rect,
    /// Logical letter index within the timed part.
    pub letter: Option<u16>,
    pub sweep: SweepMap,
}

/// Where a slot's pixels live in its line's texture. Filled in by the rasterizer.
#[derive(Clone, Copy, Debug, Default)]
pub struct Placement {
    /// Texture pixel that holds the slot's origin (`origin` below).
    pub tex: (f32, f32),
    /// Vertical distance in atlas pixels between sampled weight triples.
    pub weight_stride: f32,
    #[cfg(feature = "native-text")]
    pub has_weight_axis: bool,
    /// The slot's origin in line device pixels, a whole number so texels land on device pixels.
    pub origin: (f32, f32),
    /// Tight native mask bounds. Glyph geometry stays intact for letter pivots and timing.
    #[cfg(feature = "native-text")]
    pub crop: Option<Rect>,
    /// Reserved mask cell and the exact weight currently rasterized in it.
    #[cfg(feature = "gpu-raster")]
    pub cell: (u32, u32),
    #[cfg(feature = "gpu-raster")]
    pub mask_weight: f32,
}

#[derive(Clone, Debug)]
pub struct Slot {
    pub ink: Ink,
    pub owner: Owner,
    /// The union of the slot's glyphs, in line coordinates.
    pub rect: Rect,
    /// Room kept around `rect` in the texture for overhanging glyphs and the glow.
    pub margin: f32,
    pub halo: bool,
    pub glyphs: Vec<Glyph>,
    pub placement: Placement,
    /// Drawn in its own colours (emoji), sampled as colour rather than as coverage to tint.
    pub color: bool,
}

#[derive(Clone, Copy, Debug)]
pub struct PartStyle {
    pub weight: f32,
    pub bounds: Option<Rect>,
    pub inactive: Rgba,
    pub active: Rgba,
    pub glow: Rgba,
    /// The word's font size, which the em lengths of the word and letter transforms resolve against.
    pub em: f32,
    pub letters: u16,
    pub timing_base: usize,
    pub cluster_start: u32,
    pub cluster_count: u32,
    /// Whether the word is its own box (swept as one) rather than flowing inline.
    pub atomic: bool,
    /// The opacity the word eases to once it has been sung (`--blyrics-word-past-opacity`).
    pub past_opacity: f32,
    /// The pose the word waits in until it is sung (`--blyrics-word-rest-transform`).
    pub rest: Motion,
}

/// Only these boxes are needed to scroll, settle a resize and decide what to draw.
#[derive(Clone, Copy, Debug)]
pub struct LineGeometry {
    /// Top and height of the line box in container coordinates.
    pub top: f32,
    pub height: f32,
    /// The height autoscroll centres the line by. The DOM renderer read it as the line's scroll
    /// height, which its sweep cells' 2rem clip margin stretched below the last row of words, and
    /// where lines settle depends on it, so it is kept.
    pub scroll_height: Option<f32>,
    pub left: f32,
    pub width: f32,
    /// The scale origin's x, in line coordinates.
    pub origin_x: f32,
    pub font_px: f32,
}

#[derive(Clone, Debug)]
pub struct LineLayout {
    pub(crate) stages: crate::weights::Stages,
    /// Last rendered weights in timed glyph order, only in exact mode.
    pub(crate) exact_weights: Vec<f32>,
    pub(crate) timings: Vec<crate::animation::Timing>,
    pub(crate) flow: Vec<crate::paint::flow::Cell>,
    pub geometry: LineGeometry,
    pub slots: Vec<Slot>,
    pub parts: Vec<PartStyle>,
    /// Each word group's box, which its wobble scales about.
    pub groups: Vec<Rect>,
    pub inactive: Rgba,
    pub active: Rgba,
    /// The colour of the line's untimed text: its translation, or the credits or the no-lyrics icon.
    pub static_color: Rgba,
    /// The colour of a plain romanization, which can differ from the translation's.
    pub romanization_color: Rgba,
    /// What the translation's and the romanization's colours ease to while the line is sung
    /// (`--blyrics-translated-active-color`, and `--blyrics-romanized-active-color`, which falls
    /// back to it), when the theme sets them.
    pub static_active: Option<Rgba>,
    pub romanization_active: Option<Rgba>,
    pub pill_color: Rgba,
    /// Font size of the line's decorations, which their entry slide is measured in.
    pub static_em: f32,
    /// The box drawn behind the line.
    pub line_box: LineBox,
    /// Whether any of the line's text has a shadow of its own for when the line is hovered.
    pub hover_shadows: bool,
    /// Whether any of the line's shadows is drawn in some of its states only.
    pub state_shadows: bool,
}

/// The box behind a line, over its whole border box: its fill (`--blyrics-line-bg-color`), a border
/// inside its edge (`--blyrics-line-border-color` and `-width`) and its corner radius (the line's
/// `border-radius`). Transparent when the theme sets none.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct LineBox {
    pub fill: Rgba,
    pub border: Rgba,
    /// What the fill and border ease to while the line is sung (`--blyrics-line-active-bg-color`
    /// and `--blyrics-line-active-border-color`), when the theme sets them.
    pub active_fill: Option<Rgba>,
    pub active_border: Option<Rgba>,
    pub border_px: f32,
    pub radius: f32,
}

/// The clear space around a slot that is drawn blurred (a glow, the note's fill), in CSS pixels: the
/// coarsest mip level the blur reads is 8 texels, at most 8 CSS pixels at a pixel ratio of 1.
const HALO_MARGIN: f32 = 8.0;

/// Handles on the elements a line is measured from.
pub struct LineDom {
    pub element: HtmlElement,
    pub words: Vec<HtmlElement>,
    pub letters: Vec<Vec<HtmlElement>>,
    pub groups: Vec<HtmlElement>,
    pub translation: Option<HtmlElement>,
    pub romanization: Option<HtmlElement>,
    pub romanization_text: Option<HtmlElement>,
    pub note: Option<HtmlElement>,
    pub icon: Option<HtmlElement>,
}

pub struct LayoutDom {
    /// Ranges are live. A separate range per letter makes every DOM removal update thousands
    /// of endpoints until the browser collects them. Measurements only need one at a time.
    pub range: Range,
    pub container: HtmlElement,
    pub lines: Vec<LineDom>,
    pub credits: Option<HtmlElement>,
}

// -- Building --------------------------------------------

/// Builds the lines and credits into `container`. Everything already in it goes, unless
/// `keep_host`: then what is left (the host's, once the caller took its own lines out) stays after
/// the new lines.
pub fn build_dom(doc: &Document, container: &HtmlElement, song: &Song, theme: &Theme, keep_host: bool) -> LayoutDom {
    if !keep_host {
        // Not `innerHTML`: a page that enforces Trusted Types refuses a plain string there.
        while let Some(child) = container.first_child() {
            let _ = container.remove_child(&child);
        }
    }
    let first_host = container.first_child();
    let place = |node: &HtmlElement| {
        let _ = container.insert_before(node, first_host.as_ref());
    };
    mark_container(container, song);
    let lines = song
        .lines
        .iter()
        .enumerate()
        .map(|(index, line)| {
            let dom = fill_line(doc, element(doc, "div", ""), line, index, theme);
            place(&dom.element);
            dom
        })
        .collect();
    let credits = build_credits(doc, container, song);
    if let Some(credits) = &credits {
        place(credits);
    }
    LayoutDom { container: container.clone(), lines, credits, range: doc.create_range().expect("range") }
}

/// What the host put in the credits, besides the renderer's own text.
pub fn host_children(credits: &HtmlElement) -> Vec<Element> {
    let children = credits.children();
    (0..children.length())
        .filter_map(|i| children.item(i))
        .filter(|el| !el.class_list().contains("blyrics-credits__text"))
        .collect()
}

/// The song-wide attributes on the container.
pub fn mark_container(container: &HtmlElement, song: &Song) {
    set_attr(container, "data-sync", song.sync.as_str());
    if song.no_lyrics {
        set_attr(container, "data-no-lyrics", "true");
    } else {
        let _ = container.remove_attribute("data-no-lyrics");
    }
}

/// The "Written by" paragraph after the last line, not yet placed in the container.
pub fn build_credits(doc: &Document, container: &HtmlElement, song: &Song) -> Option<HtmlElement> {
    song.credits.as_ref().map(|names| {
        let p = element(doc, "p", "blyrics-credits");
        let span = element(doc, "span", "blyrics-credits__text");
        let label = dom::computed_value(container, "--blyrics-credits-label");
        let label = label.trim().trim_matches('"').trim_matches('\'');
        let label = if label.is_empty() { "Written by" } else { label };
        let label_span = element(doc, "span", "brs-plain");
        text_node(doc, &label_span, &format!("{label} "));
        append(&span, &label_span);
        let names_span = element(doc, "span", "blyrics-credits__names");
        set_attr(&names_span, "dir", "auto");
        text_node(doc, &names_span, names);
        append(&span, &names_span);
        append(&p, &span);
        p
    })
}

/// The attributes `fill_line` sets, which it takes off again before filling a line anew.
const LINE_ATTRIBUTES: &[&str] =
    &["dir", "data-line-number", "lang", "data-agent", "data-direction", "data-instrumental", "data-blank"];

/// Builds `line` into `el`, an element of its own or one a previous build of the line left, which
/// is emptied first: a line rebuilt in place stays the same element, so a host holding it keeps
/// a line that is still on the screen. The caller places it in the container.
pub fn fill_line(doc: &Document, el: HtmlElement, line: &Line, index: usize, theme: &Theme) -> LineDom {
    while let Some(child) = el.first_child() {
        let _ = el.remove_child(&child);
    }
    for name in LINE_ATTRIBUTES {
        let _ = el.remove_attribute(name);
    }
    if el.has_attribute("data-native-text") {
        let _ = el.remove_attribute("data-native-text");
        let _ = el.style().remove_property("height");
    }
    el.set_class_name("blyrics--line");
    set_attr(&el, "dir", "auto");
    set_attr(&el, "data-line-number", &index.to_string());
    if !line.lang.is_empty() {
        set_attr(&el, "lang", &line.lang);
    }
    if let Some(agent) = &line.agent {
        set_attr(&el, "data-agent", agent);
    }
    if line.rtl {
        el.class_list().add_1("blyrics-rtl").ok();
        set_attr(&el, "data-direction", "rtl");
    }
    let mut dom = LineDom {
        element: el.clone(),
        words: Vec::new(),
        letters: Vec::new(),
        groups: Vec::new(),
        translation: None,
        romanization: None,
        romanization_text: None,
        note: None,
        icon: None,
    };
    if line.instrumental {
        el.class_list().add_1("blyrics--instrumental").ok();
        set_attr(&el, "data-instrumental", "true");
    }
    if theme.native_text {
        set_attr(&el, "data-native-text", "");
        semantic_text(&el, line);
        return dom;
    }
    if line.instrumental {
        // The DOM renderer's icon class, so a theme's rule sizes the note as it sized the icon.
        let note = element(doc, "span", "brs-note blyrics--instrumental-icon");
        append(&el, &note);
        dom.note = Some(note);
        return dom;
    }
    if line.blank {
        set_attr(&el, "data-blank", "true");
    }
    if let Some(text) = &line.icon {
        let icon = element(doc, "span", "blyrics-no-lyrics-icon");
        text_node(doc, &icon, text);
        append(&el, &icon);
        dom.icon = Some(icon);
    }

    append_rows(doc, &mut dom, line, theme, false);
    add_translation(doc, &mut dom, line);
    dom
}

/// Timed romanization is always appended after the other parts, groups and rows. A late one
/// can therefore build just that suffix, keeping all the original word handles.
fn append_rows(doc: &Document, dom: &mut LineDom, line: &Line, theme: &Theme, romanization_only: bool) {
    for part in &line.parts[dom.words.len()..] {
        let word = element(doc, "span", "blyrics--word blyrics-word-highlight");
        set_attr(&word, "dir", "auto");
        if part.rtl {
            word.class_list().add_1("blyrics-rtl").ok();
        }
        if part.long_word {
            set_attr(&word, "data-long-word", "true");
        }
        if part.explicit {
            word.class_list().add_1("blyrics-explicit").ok();
        }
        let mut letters = Vec::new();
        if (!theme.animations.letter.is_empty() && part.can_split)
            || (theme.pulse.letter && !line.groups[part.group].joining && !line.rows[part.row].bidi_sensitive)
        {
            word.class_list().add_1("blyrics-word--lettered").ok();
            for (start, end) in text::grapheme_ranges(&part.text) {
                let letter = element(doc, "span", "blyrics--letter");
                text_node(doc, &letter, &part.text[start..end]);
                append(&word, &letter);
                letters.push(letter);
            }
        } else {
            fill_with_breaks(
                doc,
                &word,
                &part.text,
                theme.settings.long_word_wrap_threshold,
                text::has_joining_script(&part.text),
            );
        }
        dom.words.push(word);
        dom.letters.push(letters);
    }
    for group in &line.groups[dom.groups.len()..] {
        let class = if group.long { "blyrics-word-group blyrics-word-group-long" } else { "blyrics-word-group" };
        let span = element(doc, "span", class);
        set_attr(&span, "dir", "auto");
        for &part in &group.parts {
            append(&span, &dom.words[part]);
        }
        dom.groups.push(span);
    }

    let mut romanization_row: Option<HtmlElement> = None;
    for row in &line.rows {
        if romanization_only && row.kind != RowKind::Romanization {
            continue;
        }
        let (row_class, background) = match row.kind {
            RowKind::Main => ("blyrics-line-main", false),
            RowKind::Background(_) => ("blyrics-background-line", true),
            RowKind::Romanization => ("blyrics-line-main", false),
        };
        let row_el = element(doc, "div", row_class);
        set_attr(&row_el, "dir", "auto");
        if row.bidi_sensitive {
            row_el.class_list().add_1("blyrics-bidi-sensitive").ok();
        }
        if row.rtl {
            row_el.class_list().add_1("blyrics-rtl").ok();
            set_attr(&row_el, "data-direction", "rtl");
        }
        let run = element(doc, "span", "blyrics-bidi-run");
        set_attr(&run, "dir", "auto");
        // The run needs the direction too: `dir=auto` alone skips the isolated words inside it and
        // would resolve to left-to-right.
        if row.rtl {
            run.class_list().add_1("blyrics-rtl").ok();
            set_attr(&run, "data-direction", "rtl");
        }
        for (i, &group) in row.groups.iter().enumerate() {
            if row.spaced_before[i] {
                if background {
                    let space = element(doc, "span", "blyrics-background-lyric blyrics-run-background");
                    text_node(doc, &space, " ");
                    append(&run, &space);
                } else {
                    text_node(doc, &run, " ");
                }
            }
            let group_el = &dom.groups[group];
            // Background vocals keep their class wherever they are, so a theme can colour them;
            // only in their own row are they also set smaller.
            if line.groups[group].background {
                group_el.class_list().add_1("blyrics-background-lyric").ok();
                for &part in &line.groups[group].parts {
                    dom.words[part].class_list().add_1("blyrics-background-lyric").ok();
                }
            }
            if background {
                group_el.class_list().add_1("blyrics-run-background").ok();
            }
            append(&run, group_el);
        }
        append(&row_el, &run);
        if row.kind == RowKind::Romanization {
            romanization_row = Some(row_el);
        } else {
            append(&dom.element, &row_el);
        }
    }

    if romanization_row.is_some() || line.romanization.is_some() {
        let pill = element(doc, "div", "blyrics--romanized blyrics-content-line");
        set_attr(&pill, "dir", "auto");
        let lang = line.lang.split('-').next().filter(|l| !l.is_empty()).unwrap_or("und");
        set_attr(&pill, "lang", &format!("{lang}-Latn"));
        if let Some(row) = &romanization_row {
            append(&pill, row);
        } else if let Some(text) = &line.romanization {
            let span = element(doc, "span", "brs-plain");
            text_node(doc, &span, text);
            append(&pill, &span);
            dom.romanization_text = Some(span);
        }
        let _ = dom.element.insert_before(&pill, dom.translation.as_ref().map(|el| el.as_ref()));
        dom.romanization = Some(pill);
    }
}

fn add_translation(doc: &Document, dom: &mut LineDom, line: &Line) {
    if let Some((text, lang)) = &line.translation {
        let div = element(doc, "div", "blyrics--translated blyrics-content-line");
        set_attr(&div, "dir", "auto");
        if !lang.is_empty() {
            set_attr(&div, "lang", lang);
        }
        // In a span of its own: an inline box to read the baseline off (see `baselines`).
        let span = element(doc, "span", "brs-plain");
        text_node(doc, &span, text);
        append(&div, &span);
        append(&dom.element, &div);
        dom.translation = Some(div);
    }
}

/// A refresh changes a line's language or decorations, never the original words.
fn semantic_text(el: &HtmlElement, line: &Line) {
    let mut text = line.rows.iter().map(|r| r.text.as_str()).collect::<Vec<_>>();
    if let Some(roman) = &line.romanization {
        text.push(roman)
    }
    if let Some((tr, _)) = &line.translation {
        text.push(tr)
    }
    el.set_text_content(Some(&text.join("\n")));
}

pub fn refresh_line(doc: &Document, dom: &mut LineDom, before: &Line, line: &Line, theme: &Theme) {
    if before.lang != line.lang {
        if line.lang.is_empty() {
            let _ = dom.element.remove_attribute("lang");
        } else {
            set_attr(&dom.element, "lang", &line.lang);
        }
    }
    if theme.native_text {
        semantic_text(&dom.element, line);
        dom.words.clear();
        return;
    }
    if before.translation != line.translation {
        if let Some(old) = dom.translation.take() {
            old.remove();
        }
        add_translation(doc, dom, line);
    }
    if before.romanization != line.romanization
        || before.parts != line.parts
        || before.rows.len() != line.rows.len()
        || before.lang != line.lang && dom.romanization.is_some()
    {
        if let Some(old) = dom.romanization.take() {
            old.remove();
        }
        dom.romanization_text = None;
        if let Some(row) = before.rows.iter().position(|row| row.kind == RowKind::Romanization) {
            let words = before.parts.partition_point(|part| part.row != row);
            dom.words.truncate(words);
            dom.letters.truncate(words);
            dom.groups.truncate(before.groups.partition_point(|group| group.row != row));
        }
        append_rows(doc, dom, line, theme, true);
    }
}

/// Long unsplit words get a break opportunity every `every` clusters, as the DOM renderer gave them.
fn fill_with_breaks(doc: &Document, word: &HtmlElement, text: &str, every: usize, joining: bool) {
    let clusters = text::grapheme_ranges(text);
    if joining || text.encode_utf16().count() <= every || clusters.len() <= every {
        text_node(doc, word, text);
        return;
    }
    for (index, chunk) in clusters.chunks(every).enumerate() {
        if index > 0 {
            append(word, &element(doc, "wbr", ""));
        }
        let (start, end) = (chunk[0].0, chunk[chunk.len() - 1].1);
        text_node(doc, word, &text[start..end]);
    }
}

// -- Measuring --------------------------------------------

/// Font metrics and colour parsing need a 2D context. One is kept per document, because a canvas
/// resolves fonts against the document that created it, and a view in another window (Picture in
/// Picture) has its own.
struct Metrics {
    document: Document,
    context: CanvasRenderingContext2d,
    extents: HashMap<Rc<str>, (f32, f32)>,
    colors: HashMap<String, Option<Rgba>>,
    fonts: HashMap<String, Rc<str>>,
}

thread_local! {
    static METRICS: RefCell<Vec<Metrics>> = const { RefCell::new(Vec::new()) };
}

fn with_metrics<R>(doc: &Document, f: impl FnOnce(&mut Metrics) -> R) -> R {
    METRICS.with(|cell| {
        let mut all = cell.borrow_mut();
        // A closed window's document has no view any more, and nothing will measure in it again.
        all.retain(|m| m.document.default_view().is_some());
        let index = match all.iter().position(|m| &m.document == doc) {
            Some(index) => index,
            None => {
                all.push(Metrics::new(doc));
                all.len() - 1
            }
        };
        f(&mut all[index])
    })
}

impl Metrics {
    fn new(doc: &Document) -> Metrics {
        {
            let canvas: HtmlCanvasElement = doc.create_element("canvas").unwrap().unchecked_into();
            canvas.set_width(1);
            canvas.set_height(1);
            let options = js_sys::Object::new();
            dom::set(&options, "willReadFrequently", &true.into());
            let context: CanvasRenderingContext2d =
                canvas.get_context_with_context_options("2d", &options).unwrap().unwrap().unchecked_into();
            Metrics {
                document: doc.clone(),
                context,
                extents: HashMap::new(),
                colors: HashMap::new(),
                fonts: HashMap::new(),
            }
        }
    }
}

/// The primary font's ascent and descent.
fn extent(doc: &Document, font: &Rc<str>) -> (f32, f32) {
    with_metrics(doc, |m| {
        if let Some(&e) = m.extents.get(font) {
            return e;
        }
        m.context.set_font(font);
        let metrics = m.context.measure_text("Hg").unwrap();
        let e = (metrics.font_bounding_box_ascent() as f32, metrics.font_bounding_box_descent() as f32);
        m.extents.insert(font.clone(), e);
        e
    })
}

/// The distance from the top of a text box to its baseline, which is the primary font's ascent.
fn ascent(doc: &Document, font: &Rc<str>) -> f32 {
    extent(doc, font).0
}

/// The baselines of `el`'s lines and of the inline elements in it, as (top, bottom, baseline), read
/// off boxes that both engines size by the element's own font: an inline element's fragments, and
/// an inline block's lines, a line-height each.
///
/// A text box is not one of those. Chrome sizes it by the element's font too, so its top plus that
/// font's ascent is the baseline; Firefox sizes a run that fell back to another font by that font,
/// which puts the same sum somewhere else. `baseline_for` uses these only to catch that.
fn baselines(el: &Element, origin: (f32, f32), root: &ElementStyle) -> Vec<(f32, f32, f32)> {
    let mut out = Vec::new();
    let inner = el.get_elements_by_tag_name("*");
    let elements = std::iter::once(el.clone()).chain((0..inner.length()).filter_map(|i| inner.item(i)));
    for element in elements {
        let style = dom::computed(&element);
        let display = style.get_property_value("display").unwrap_or_default();
        let inline_block = display == "inline-block";
        if display != "inline" && !inline_block {
            continue;
        }
        // The word's style is already known. For its children, read just the font,
        // without resolving every letter's colours, shadows and motion a second time.
        let font = if element == *el {
            root.font.clone()
        } else {
            let size = style.get_property_value("font-size").unwrap_or_default();
            computed_font(&root.doc, &style, &size)
        };
        let (a, d) = extent(&root.doc, &font);
        if inline_block {
            let rect = Rect::relative(&element.get_bounding_client_rect(), origin);
            let line_height = match style.get_property_value("line-height").unwrap_or_default().as_str() {
                "normal" => a + d,
                value => dom::px(value),
            };
            if line_height <= 0.0 {
                continue;
            }
            let lines = (rect.h / line_height).round().max(1.0) as usize;
            for k in 0..lines {
                let top = rect.y + k as f32 * line_height;
                out.push((top, top + line_height, top + (line_height - a - d) / 2.0 + a));
            }
        } else {
            let list = element.get_client_rects();
            for rect in (0..list.length()).filter_map(|i| list.get(i)).map(|r| Rect::relative(&r, origin)) {
                out.push((rect.y, rect.bottom(), rect.y + (rect.h - a - d) / 2.0 + a));
            }
        }
    }
    out
}

/// The baseline of text in `rect`: its top plus the font's ascent, unless the line it sits on puts
/// the baseline elsewhere (see `baselines`).
fn baseline_for(rect: &Rect, ascent: f32, lines: &[(f32, f32, f32)]) -> f32 {
    let estimate = rect.y + ascent;
    let centre = rect.y + rect.h / 2.0;
    lines
        .iter()
        .rev()
        .find(|(top, bottom, _)| centre >= *top && centre <= *bottom)
        .map(|(_, _, baseline)| *baseline)
        .filter(|baseline| (baseline - estimate).abs() > 1.5)
        .unwrap_or(estimate)
}

/// Any CSS colour as straight sRGB. The browser parses it, whatever syntax it is in (`oklch()`,
/// `color(display-p3 ...)`, `color-mix()`), by painting one pixel with it and reading it back.
pub fn parse_color(doc: &Document, css: &str) -> Rgba {
    read_color(doc, css).unwrap_or([0.0; 4])
}

/// `css` as a colour, `None` when it is not one (a typo, an empty value).
pub fn read_color(doc: &Document, css: &str) -> Option<Rgba> {
    with_metrics(doc, |m| {
        if let Some(c) = m.colors.get(css) {
            return *c;
        }
        let ctx = &m.context;
        // A value the canvas cannot read leaves the fill as it was, so two different fills before
        // it tell a colour from nonsense.
        let fill = |before: &str| {
            ctx.clear_rect(0.0, 0.0, 1.0, 1.0);
            ctx.set_fill_style_str(before);
            ctx.set_fill_style_str(css);
            ctx.fill_rect(0.0, 0.0, 1.0, 1.0);
            match ctx.get_image_data(0.0, 0.0, 1.0, 1.0) {
                Ok(image) => {
                    let data = image.data();
                    let channel = |i: usize| data[i] as f32 / 255.0;
                    [channel(0), channel(1), channel(2), channel(3)]
                }
                Err(_) => [1.0, 1.0, 1.0, 1.0],
            }
        };
        let color = fill("#0000");
        let color = (fill("#f00") == color).then_some(color);
        m.colors.insert(css.to_string(), color);
        color
    })
}

struct ElementStyle {
    weight: f32,
    doc: Document,
    font: Rc<str>,
    letter_spacing: Rc<str>,
    font_px: f32,
    color: Rgba,
    active: Rgba,
    glow: Rgba,
    rtl: bool,
    /// `--blyrics-text-shadow`, and the ones for the sung and hovered line, as written.
    text_shadow: String,
    active_text_shadow: String,
    hover_text_shadow: String,
    past_opacity: f32,
    rest: Motion,
}

impl ElementStyle {
    /// The element's shadows, by the line states they are drawn in.
    fn shadows(&self, root_px: f32) -> Vec<(Rc<[TextShadow]>, ShadowStates)> {
        // A shadow without a colour, or with `currentColor`, takes the text's own, as in CSS.
        let [r, g, b, a] = self.color;
        let current = format!("rgb({} {} {} / {a})", r * 255.0, g * 255.0, b * 255.0);
        let parse = |value: &str| -> Rc<[TextShadow]> {
            Rc::from(theme::parse_text_shadows(value, self.font_px, root_px, &current))
        };
        let set = |value: &str| (!value.is_empty()).then(|| parse(value));
        shadow_states(parse(&self.text_shadow), set(&self.active_text_shadow), set(&self.hover_text_shadow))
    }

    /// Whether the element has a shadow of its own for the hovered line.
    fn hover_shadow(&self) -> bool {
        !self.hover_text_shadow.is_empty()
    }
}

fn computed_font(doc: &Document, style: &web_sys::CssStyleDeclaration, size: &str) -> Rc<str> {
    let get = |name: &str| style.get_property_value(name).unwrap_or_default();
    let key = format!("{} {} {} {}", get("font-style"), get("font-weight"), size, get("font-family"));
    with_metrics(doc, |m| m.fonts.entry(key.clone()).or_insert_with(|| Rc::from(key.as_str())).clone())
}

fn element_style(el: &Element) -> ElementStyle {
    let style = dom::computed(el);
    let get = |name: &str| style.get_property_value(name).unwrap_or_default();
    let font_size = get("font-size");
    let doc = dom::doc_of(el);
    let font = computed_font(&doc, &style, &font_size);
    let spacing = get("letter-spacing");
    let letter_spacing: Rc<str> = Rc::from(if spacing == "normal" { "0px" } else { spacing.as_str() });
    ElementStyle {
        weight: get("font-weight").parse().unwrap_or(400.),
        font,
        letter_spacing,
        font_px: dom::px(&font_size),
        color: parse_color(&doc, &get("color")),
        active: parse_color(&doc, &get("text-decoration-color")),
        glow: parse_color(&doc, &get("caret-color")),
        rtl: get("direction") == "rtl",
        text_shadow: get("--blyrics-text-shadow").trim().to_string(),
        active_text_shadow: get("--blyrics-active-text-shadow").trim().to_string(),
        hover_text_shadow: get("--blyrics-line-hover-text-shadow").trim().to_string(),
        past_opacity: theme::fraction(&get("--blyrics-word-past-opacity")).unwrap_or(1.0),
        rest: Motion::parse(&get("--blyrics-word-rest-transform")),
        doc,
    }
}

/// A glow colour a theme set on the word's `::after`, where the DOM renderer drew the glow, as
/// `.blyrics--word[data-long-word]::after { --blyrics-glow-color: … }`. None when the pseudo-element
/// only inherits the word's own.
fn after_glow(word: &Element) -> Option<Rgba> {
    let after = dom::win_of(word).get_computed_style_with_pseudo_elt(word, "::after").ok().flatten()?;
    let value = after.get_property_value("--blyrics-glow-color").unwrap_or_default();
    let own = dom::computed_value(word, "--blyrics-glow-color");
    let value = value.trim();
    if value.is_empty() || value == own {
        return None;
    }
    read_color(&dom::doc_of(word), value)
}

/// The element's own `opacity`, which the renderer draws for the text it holds.
pub fn own_opacity(el: &Element) -> f32 {
    dom::computed_value(el, "opacity").parse::<f32>().ok().filter(|v| v.is_finite()).unwrap_or(1.0).clamp(0.0, 1.0)
}

/// Which way the line's `text-align` puts its text, which its scale and the instrumental dots follow:
/// `start` and `justify` are the left unless the line reads right to left (`rtl`), and `end` the other side.
fn computed_align(el: &Element, rtl: bool) -> Align {
    let style = dom::computed(el);
    let rtl = rtl || style.get_property_value("direction").unwrap_or_default() == "rtl";
    let (start, end) = if rtl { (Align::Right, Align::Left) } else { (Align::Left, Align::Right) };
    match style.get_property_value("text-align").unwrap_or_default().trim() {
        "center" | "-webkit-center" => Align::Center,
        "right" | "-webkit-right" => Align::Right,
        "left" | "-webkit-left" => Align::Left,
        "end" => end,
        _ => start,
    }
}

fn content_rects(r: &Range, node: &Node, origin: (f32, f32)) -> Vec<Rect> {
    let _ = r.select_node_contents(node);
    let Some(list) = r.get_client_rects() else { return Vec::new() };
    (0..list.length())
        .filter_map(|i| list.get(i))
        .map(|rect| Rect::relative(&rect, origin))
        .filter(|rect| rect.w > 0.01 && rect.h > 0.01)
        .collect()
}

fn content_rect(r: &Range, node: &Node, origin: (f32, f32)) -> Rect {
    let _ = r.select_node_contents(node);
    Rect::relative(&r.get_bounding_client_rect(), origin)
}

/// The text of an element cut into visually contiguous pieces, each with its box. One piece when
/// the text sits in one box; otherwise grapheme by grapheme, regrouped by where they landed.
fn text_pieces(r: &Range, el: &Element, origin: (f32, f32)) -> Vec<(Rect, String)> {
    let rects = content_rects(r, el, origin);
    if rects.len() <= 1 {
        let mut full = el.text_content().unwrap_or_default();
        // The page draws a run of spaces as one, and none at either end of the box. Drawn as they
        // are, a romanization written with two spaces between words overran its pill.
        if matches!(dom::computed_value(el, "white-space-collapse").as_str(), "" | "collapse" | "preserve-breaks") {
            full = collapse_spaces(&full);
        }
        return rects.into_iter().map(|rect| (rect, full.clone())).collect();
    }
    let mut graphemes: Vec<(Rect, String)> = Vec::new();
    let walker = dom::doc_of(el).create_tree_walker_with_what_to_show(el, 4).expect("walker");
    while let Ok(Some(node)) = walker.next_node() {
        let text = node.text_content().unwrap_or_default();
        for (start, end) in text::grapheme_ranges(&text) {
            let _ = r.set_start(&node, text::utf16_offset(&text, start));
            let _ = r.set_end(&node, text::utf16_offset(&text, end));
            let rect = Rect::relative(&r.get_bounding_client_rect(), origin);
            if rect.w > 0.01 || !text[start..end].trim().is_empty() {
                graphemes.push((rect, text[start..end].to_string()));
            }
        }
    }
    let mut pieces: Vec<(Rect, String)> = Vec::new();
    for (rect, grapheme) in graphemes {
        if let Some((last, text)) = pieces.last_mut() {
            let same_row = (last.y - rect.y).abs() < 1.0;
            let touches = rect.x <= last.right() + 1.0 && rect.right() >= last.x - 1.0;
            if same_row && touches {
                *last = last.union(&rect);
                text.push_str(&grapheme);
                continue;
            }
        }
        pieces.push((rect, grapheme));
    }
    pieces.retain(|(rect, text)| rect.w > 0.01 && !text.trim().is_empty());
    pieces
}

/// `text` with each run of collapsible white space (spaces, tabs, line breaks) made one space, and
/// none at either end, as `white-space: normal` lays it out on one row.
fn collapse_spaces(text: &str) -> String {
    text.split([' ', '\t', '\n', '\r', '\x0c']).filter(|word| !word.is_empty()).collect::<Vec<_>>().join(" ")
}

impl Slot {
    pub(crate) fn weighted(&self) -> bool {
        match &self.ink {
            Ink::WeightedText(_) => true,
            #[cfg(feature = "native-text")]
            Ink::Native(..) => self.placement.has_weight_axis,
            _ => false,
        }
    }

    /// Whether the two would draw the same pixels into a line texture, wherever it was packed.
    fn same_ink(&self, other: &Slot) -> bool {
        self.ink == other.ink
            && self.owner == other.owner
            && self.rect == other.rect
            && self.margin == other.margin
            && self.halo == other.halo
            && self.color == other.color
    }
}

impl LineLayout {
    // Count shaped clusters in logical order once, even for words made of several timed parts.
    fn finish_parts(&mut self, line: &Line, theme: &Theme) {
        if !theme.animations.letter.is_empty() {
            for group in &line.groups {
                let mut total = 0;
                for &i in &group.parts {
                    self.parts[i].cluster_start = total;
                    total += u32::from(self.parts[i].letters);
                }
                for &i in &group.parts {
                    self.parts[i].cluster_count = total;
                }
            }
        }
        self.timings = crate::paint::prepare_timings(line, self, theme).unwrap_or_default();
        self.flow = crate::paint::flow::cells(line, self, theme);
    }

    /// Whether a texture drawn for `other` is a texture of this line too, so a re-measure that
    /// moved a line but did not change it keeps the texture rather than drawing it again.
    pub fn same_ink(&self, other: &LineLayout) -> bool {
        self.stages == other.stages
            && self.pill_color == other.pill_color
            && self.slots.len() == other.slots.len()
            && self.slots.iter().zip(&other.slots).all(|(a, b)| a.same_ink(b))
    }

    /// Takes over where `other`'s slots were packed in its texture, which `same_ink` said is this one's.
    pub fn adopt_placements(&mut self, other: &LineLayout) {
        self.exact_weights.clone_from(&other.exact_weights);
        for (slot, old) in self.slots.iter_mut().zip(&other.slots) {
            slot.placement = old.placement;
        }
    }
}

pub struct Measured {
    pub lines: Vec<LineGeometry>,
    pub credits: Option<LineLayout>,
    pub content_height: f32,
    /// Whether a measured line has a shadow for when it is hovered, which makes hover matter.
    pub hover_shadows: bool,
    pub root_px: f32,
    color: Rgba,
}

pub fn measure(dom_: &LayoutDom, song: &Song, root_px: f32) -> Measured {
    let container_rect = dom_.container.get_bounding_client_rect();
    let container_origin = (container_rect.left() as f32, container_rect.top() as f32);
    let color = parse_color(&dom::doc_of(&dom_.container), &dom::computed_value(&dom_.container, "color"));
    let lines =
        song.lines.iter().zip(&dom_.lines).map(|(line, dom)| measure_geometry(line, dom, container_origin)).collect();
    let credits = dom_.credits.as_ref().map(|p| measure_credits(&dom_.range, p, container_origin, root_px));
    Measured { lines, credits, content_height: container_rect.height() as f32, hover_shadows: false, root_px, color }
}

fn line_box(el: &HtmlElement, container_origin: (f32, f32)) -> Rect {
    Rect::relative(&el.get_bounding_client_rect(), container_origin)
}

/// The box a theme draws behind `line`.
fn line_box_style(line: &HtmlElement, em_px: f32, root_px: f32) -> LineBox {
    let style = dom::computed(line);
    let get = |name: &str| style.get_property_value(name).unwrap_or_default();
    let doc = dom::doc_of(line);
    let width = get("--blyrics-line-border-width");
    LineBox {
        fill: read_color(&doc, &get("--blyrics-line-bg-color")).unwrap_or_default(),
        border: read_color(&doc, &get("--blyrics-line-border-color")).unwrap_or_default(),
        active_fill: read_color(&doc, &get("--blyrics-line-active-bg-color")),
        active_border: read_color(&doc, &get("--blyrics-line-active-border-color")),
        border_px: if width.trim().is_empty() { 1.0 } else { theme::length_px(&width, em_px, root_px).max(0.0) },
        radius: dom::px(&get("border-top-left-radius")),
    }
}

fn measure_geometry(line: &Line, dom_: &LineDom, container_origin: (f32, f32)) -> LineGeometry {
    let bounds = line_box(&dom_.element, container_origin);
    LineGeometry {
        top: bounds.y,
        height: bounds.h,
        left: bounds.x,
        width: bounds.w,
        scroll_height: None,
        font_px: dom::px(&dom::computed_value(&dom_.element, "font-size")),
        origin_x: match computed_align(&dom_.element, line.rtl) {
            Align::Left => 0.0,
            Align::Right => bounds.w,
            Align::Center => bounds.w / 2.0,
        },
    }
}

/// A descendant read forces the browser to lay out even a skipped line. Only the lines the
/// scroll follows need the sweep margin, and only once per layout.
pub fn scroll_height(line: &Line, dom_: &LineDom, height: f32, root_px: f32) -> f32 {
    let origin = (0.0, dom_.element.get_bounding_client_rect().top() as f32);
    // The DOM renderer built a sweep cell for a word that is its own box, and one per letter of a
    // lettered word; only those existed when it measured. A flowing word got its cells once its line
    // started, too late to count.
    let words_bottom = dom_
        .words
        .iter()
        .zip(&dom_.letters)
        .zip(&line.parts)
        .filter(|((_, letters), part)| {
            !letters.is_empty() || (!line.rows[part.row].bidi_sensitive && !line.groups[part.group].long)
        })
        .map(|((w, _), _)| Rect::relative(&w.get_bounding_client_rect(), origin).bottom())
        .fold(f32::NEG_INFINITY, f32::max);

    height.max(words_bottom + 2.0 * root_px)
}

/// Read the expensive ranges, computed word styles and baselines only for lines we will rasterize.
/// The host may have scrolled or moved since measure(), so use the line's current screen origin.
pub fn measure_ink(measured: &Measured, index: usize, dom: &LayoutDom, song: &Song, theme: &Theme) -> LineLayout {
    let dom_ = &dom.lines[index];
    let r = &dom.range;
    let line = &song.lines[index];
    let root_px = measured.root_px;
    let bounds = dom_.element.get_bounding_client_rect();
    let origin = (bounds.left() as f32, bounds.top() as f32);
    let line_style = element_style(&dom_.element);
    let mut layout = LineLayout {
        stages: theme.weight_stages,
        exact_weights: Vec::new(),
        timings: Vec::new(),
        flow: Vec::new(),
        geometry: measured.lines[index],
        slots: Vec::new(),
        parts: Vec::new(),
        groups: Vec::new(),
        inactive: line_style.color,
        active: line_style.active,
        static_color: measured.color,
        romanization_color: measured.color,
        static_active: None,
        romanization_active: None,
        pill_color: [1.0, 1.0, 1.0, 0.145],
        static_em: line_style.font_px,
        line_box: line_box_style(&dom_.element, line_style.font_px, root_px),
        hover_shadows: false,
        state_shadows: false,
    };

    if let Some(note) = &dom_.note {
        let rect = Rect::relative(&note.get_bounding_client_rect(), origin);
        // The 24-unit view box is fitted to the box's height and centred across its width.
        let side = rect.h;
        let square = Rect { x: rect.x + (rect.w - side) / 2.0, y: rect.y, w: side, h: side };
        let (ink, rect) = match &theme.instrumental_icon {
            InstrumentalIcon::Ring => (Ink::Ring, square),
            InstrumentalIcon::Note => (Ink::Note, square),
            InstrumentalIcon::Text(text) => {
                let style = dom::computed(note);
                let get = |name: &str| style.get_property_value(name).unwrap_or_default();
                let font = format!("{} {} {}px {}", get("font-style"), get("font-weight"), side, get("font-family"));
                (Ink::NoteText(text.clone(), font), square)
            }
            InstrumentalIcon::Dots => {
                // Apple Music's dots: 0.36em across, 0.32em apart, starting where the text would.
                let (dot, gap) = (0.36 * side, 0.32 * side);
                let width = 3.0 * dot + 2.0 * gap;
                let text_start = rect.x + side / 3.0;
                let x = match computed_align(&dom_.element, line.rtl) {
                    Align::Left => text_start,
                    Align::Right => rect.right() - side / 3.0 - width,
                    Align::Center => square.x + (side - width) / 2.0,
                };
                (Ink::Dots, Rect { x, y: square.y + (side - dot) / 2.0, w: width, h: dot })
            }
        };
        let plain_note = ink == Ink::Note;
        layout.slots.push(Slot {
            ink,
            owner: Owner::Note,
            rect,
            margin: HALO_MARGIN,
            halo: true,
            glyphs: vec![Glyph { rect, letter: None, sweep: SweepMap::default() }],
            placement: Placement::default(),
            color: false,
        });
        if let (Some(url), true, true) = (&theme.highlight_image, theme.highlight_image_ready, plain_note) {
            layout.slots.push(Slot {
                ink: Ink::NoteImage(Rc::from(url.as_str())),
                owner: Owner::NoteImage,
                rect: square,
                margin: HALO_MARGIN,
                halo: false,
                glyphs: vec![Glyph { rect: square, letter: None, sweep: SweepMap::default() }],
                placement: Placement::default(),
                color: true,
            });
        }
        return layout;
    }

    let dynamic_weight = theme.dynamic_weight()
        || line.parts.iter().any(|p| p.expression.as_ref().is_some_and(|e| e.0.contains_key("intensity")));
    let glows = theme.animate_glow && song.sync != crate::model::SyncType::None;
    // Glows are blurred on the GPU from a mip level up to 8 texels coarse (see `gpu.rs`), so a halo
    // slot keeps that much clear around it, and no neighbour's ink averages into its edge.
    let halo_margin = HALO_MARGIN;
    let group_rects: Vec<Rect> = dom_.groups.iter().map(|g| content_rect(r, g, origin)).collect();

    for (index, part) in line.parts.iter().enumerate() {
        let word = &dom_.words[index];
        let style = element_style(word);
        let group = &line.groups[part.group];
        let row = &line.rows[part.row];
        let atomic = !row.bidi_sensitive && !group.long;
        let letters = &dom_.letters[index];
        let glow = after_glow(word).unwrap_or(style.glow);
        let halo = glows && glow[3] >= 0.5 / 255.0;
        layout.parts.push(PartStyle {
            weight: style.weight,
            bounds: None,
            inactive: style.color,
            active: style.active,
            glow,
            em: style.font_px,
            letters: letters.len().max(1) as u16,
            timing_base: 0,
            cluster_start: 0,
            cluster_count: 0,
            atomic,
            past_opacity: style.past_opacity,
            rest: style.rest,
        });
        let shadows = style.shadows(root_px);
        let shadow_reach = reach(&shadows);
        layout.hover_shadows |= style.hover_shadow();

        // The pieces of the word as drawn: its letters, or its text cut where it wraps or reorders.
        let pieces: Vec<(Rect, String, Option<u16>)> = if !letters.is_empty() {
            letters
                .iter()
                .enumerate()
                .map(|(i, letter)| {
                    (content_rect(r, letter, origin), letter.text_content().unwrap_or_default(), Some(i as u16))
                })
                .collect()
        } else {
            text_pieces(r, word, origin).into_iter().map(|(rect, text)| (rect, text, None)).collect()
        };
        if pieces.is_empty() {
            continue;
        }

        // The sweep: across the whole word when it is its own box, letter by letter when its
        // letters flow, otherwise piece by piece in proportion to their widths.
        let whole = pieces.iter().skip(1).fold(pieces[0].0, |acc, (rect, _, _)| acc.union(rect));
        let total_width: f32 = pieces.iter().map(|(rect, _, _)| rect.w).sum::<f32>().max(1e-3);
        let count = pieces.len() as f32;
        let mut before = 0.0;
        let maps: Vec<SweepMap> = pieces
            .iter()
            .enumerate()
            .map(|(i, (rect, _, letter))| {
                let map = if theme.pulse.letter {
                    SweepMap {
                        x0: rect.x,
                        x1: rect.right(),
                        a: before / total_width,
                        w: rect.w / total_width,
                        rtl: part.rtl,
                    }
                } else if atomic {
                    SweepMap { x0: whole.x, x1: whole.right(), a: 0.0, w: 1.0, rtl: part.rtl }
                } else if letter.is_some() {
                    SweepMap { x0: rect.x, x1: rect.right(), a: i as f32 / count, w: 1.0 / count, rtl: part.rtl }
                } else {
                    SweepMap {
                        x0: rect.x,
                        x1: rect.right(),
                        a: before / total_width,
                        w: rect.w / total_width,
                        rtl: part.rtl,
                    }
                };
                before += rect.w;
                map
            })
            .collect();

        // Words in a joining script keep their whole group shaped together, clipped to this word.
        let joined = text::has_joining_script(&part.text) && group.parts.len() > 1;
        let group_rect = group_rects[part.group];
        let group_text: String = group.parts.iter().map(|&p| line.parts[p].text.as_str()).collect();
        let base_ascent = ascent(&style.doc, &style.font);
        let lines = baselines(word, origin, &style);
        let run_for = |rect: &Rect, text: &str| -> TextRun {
            let one_row = (group_rect.h - rect.h).abs() < rect.h * 0.5;
            if joined && one_row {
                TextRun {
                    text: group_text.clone(),
                    font: style.font.clone(),
                    letter_spacing: style.letter_spacing.clone(),
                    lang: Rc::from(line.lang.as_str()),
                    rtl: style.rtl || part.rtl,
                    x: group_rect.x,
                    baseline: baseline_for(rect, base_ascent, &lines),
                    clip: Some(*rect),
                }
            } else {
                TextRun {
                    text: text.to_string(),
                    font: style.font.clone(),
                    letter_spacing: style.letter_spacing.clone(),
                    lang: Rc::from(line.lang.as_str()),
                    rtl: style.rtl || part.rtl,
                    x: rect.x,
                    baseline: baseline_for(rect, base_ascent, &lines),
                    clip: None,
                }
            }
        };

        // One slot per row the word occupies, so each piece can be lifted, scaled and glow alone.
        let overhang = style.font_px * 0.3;
        let mut row_start = 0;
        while row_start < pieces.len() {
            let mut row_end = row_start + 1;
            while row_end < pieces.len() && (pieces[row_end].0.y - pieces[row_start].0.y).abs() < 1.0 {
                row_end += 1;
            }
            let row_pieces = &pieces[row_start..row_end];
            let rect = row_pieces.iter().skip(1).fold(row_pieces[0].0, |acc, (r, _, _)| acc.union(r));
            let left_most = row_pieces.iter().map(|(r, _, _)| r.x).fold(f32::INFINITY, f32::min);
            let right_most = row_pieces.iter().map(|(r, _, _)| r.right()).fold(f32::NEG_INFINITY, f32::max);
            let glyphs = row_pieces
                .iter()
                .zip(&maps[row_start..row_end])
                .map(|((r, _, letter), map)| {
                    // Room above and below for tall glyphs, and at the outer ends for overhangs.
                    let mut g = r.expand(0.0, overhang);
                    if (r.x - left_most).abs() < 0.5 {
                        g.x -= overhang * 0.5;
                        g.w += overhang * 0.5;
                    }
                    if (r.right() - right_most).abs() < 0.5 {
                        g.w += overhang * 0.5;
                    }
                    Glyph { rect: g, letter: *letter, sweep: *map }
                })
                .collect();
            let runs: Vec<TextRun> = row_pieces.iter().map(|(r, text, _)| run_for(r, text)).collect();
            let color = runs.iter().any(|run| text::has_color_glyphs(&run.text));
            for set in &shadows {
                layout.state_shadows |= set.1 != ShadowStates::ALL;
                layout.slots.push(shadow_slot(&runs, set, Owner::Part(index), rect, overhang + shadow_reach));
            }
            layout.slots.push(Slot {
                ink: if !color && dynamic_weight { Ink::WeightedText(runs) } else { Ink::Text(runs) },
                owner: Owner::Part(index),
                rect,
                margin: if halo && !color { halo_margin.max(overhang) } else { overhang },
                halo: halo && !color,
                glyphs,
                placement: Placement::default(),
                color,
            });
            row_start = row_end;
        }
    }
    layout.groups = group_rects;
    let pill_color = dom_.romanization.as_ref().map(|pill| romanization_fill(pill, theme));
    // A transparent pill (`--blyrics-romanized-bg-color: transparent`) is not drawn at all.
    if let (Some(pill), Some((color, solid))) = (&dom_.romanization, pill_color.filter(|(color, _)| color[3] > 0.0)) {
        let rect = Rect::relative(&pill.get_bounding_client_rect(), origin);
        layout.pill_color = color;
        layout.slots.push(Slot {
            ink: Ink::Pill { radius: dom::px(&dom::computed_value(pill, "border-top-left-radius")), solid },
            owner: Owner::Pill,
            rect,
            margin: 1.0,
            halo: false,
            glyphs: vec![Glyph { rect, letter: None, sweep: SweepMap::default() }],
            placement: Placement::default(),
            color: false,
        });
    }
    if let (Some(_), Some(text_el)) = (&dom_.romanization, &dom_.romanization_text) {
        push_static_text(r, &mut layout, text_el, origin, Owner::Romanization, root_px);
    }
    if let Some(translation) = &dom_.translation {
        push_static_text(r, &mut layout, translation, origin, Owner::Translation, root_px);
    }
    if let Some(icon) = &dom_.icon {
        push_static_text(r, &mut layout, icon, origin, Owner::Icon, root_px);
    }
    layout.finish_parts(line, theme);
    layout
}

/// Both layout paths use the same theme overrides, opacity and default translucent border.
fn romanization_fill(pill: &HtmlElement, theme: &Theme) -> (Rgba, bool) {
    let doc = dom::doc_of(pill);
    let (color, solid) = match read_color(&doc, &dom::computed_value(pill, "--blyrics-romanized-bg-color")) {
        Some(color) => (color, true),
        None => match &theme.romanization_background {
            RomanizationBackground::Default => (parse_color(&doc, "rgb(255 255 255 / 0.145)"), false),
            RomanizationBackground::None => ([0.0; 4], true),
            RomanizationBackground::Color(css) => (parse_color(&doc, css), true),
        },
    };
    // The box fades with the romanization, as the DOM's background did with its element.
    ([color[0], color[1], color[2], color[3] * own_opacity(pill)], solid)
}

/// How far past the text the furthest of these shadows reaches, CSS pixels.
fn reach(shadows: &[(Rc<[TextShadow]>, ShadowStates)]) -> f32 {
    shadows.iter().flat_map(|(set, _)| set.iter()).map(TextShadow::reach).fold(0.0, f32::max)
}

/// The slot `Ink::Shadow` draws into: the text's rect, with room for the shadows to spread.
fn shadow_slot(
    runs: &[TextRun],
    (shadows, states): &(Rc<[TextShadow]>, ShadowStates),
    owner: Owner,
    rect: Rect,
    margin: f32,
) -> Slot {
    Slot {
        ink: Ink::Shadow(runs.to_vec(), shadows.clone(), *states),
        owner,
        rect,
        margin,
        halo: false,
        glyphs: Vec::new(),
        placement: Placement::default(),
        color: true,
    }
}

/// Untimed text (translations, plain romanizations, credits): one slot per visual piece.
fn push_static_text(
    r: &Range,
    layout: &mut LineLayout,
    el: &HtmlElement,
    origin: (f32, f32),
    owner: Owner,
    root_px: f32,
) {
    let style = element_style(el);
    // The credits are drawn flat (`paint_static`), without shadows.
    let shadows = if owner == Owner::Credits { Vec::new() } else { style.shadows(root_px) };
    let shadow_reach = reach(&shadows);
    layout.hover_shadows |= owner != Owner::Credits && style.hover_shadow();
    let opacity = own_opacity(el);
    let faded = |[r, g, b, a]: Rgba| [r, g, b, a * opacity];
    let color = faded(style.color);
    let active = |name: &str| read_color(&style.doc, &dom::computed_value(el, name)).map(faded);
    match owner {
        Owner::Romanization => {
            layout.romanization_color = color;
            layout.romanization_active =
                active("--blyrics-romanized-active-color").or_else(|| active("--blyrics-translated-active-color"));
        }
        Owner::Translation => {
            layout.static_color = color;
            layout.static_active = active("--blyrics-translated-active-color");
        }
        _ => layout.static_color = color,
    }
    layout.static_em = style.font_px;
    let base_ascent = ascent(&style.doc, &style.font);
    let lines = baselines(el, origin, &style);
    let overhang = style.font_px * 0.3;
    for (rect, text) in text_pieces(r, el, origin) {
        let run = TextRun {
            text,
            font: style.font.clone(),
            letter_spacing: style.letter_spacing.clone(),
            lang: Rc::from(
                el.closest("[lang]").ok().flatten().and_then(|e| e.get_attribute("lang")).unwrap_or_default().as_str(),
            ),
            rtl: style.rtl,
            x: rect.x,
            baseline: baseline_for(&rect, base_ascent, &lines),
            clip: None,
        };
        let glyph_rect = rect.expand(overhang * 0.5, overhang);
        let color = text::has_color_glyphs(&run.text);
        for set in &shadows {
            layout.state_shadows |= set.1 != ShadowStates::ALL;
            layout.slots.push(shadow_slot(std::slice::from_ref(&run), set, owner, rect, overhang + shadow_reach));
        }
        layout.slots.push(Slot {
            ink: Ink::Text(vec![run]),
            owner,
            rect,
            margin: overhang,
            halo: false,
            glyphs: vec![Glyph { rect: glyph_rect, letter: None, sweep: SweepMap::default() }],
            placement: Placement::default(),
            color,
        });
    }
}

fn measure_credits(r: &Range, p: &HtmlElement, container_origin: (f32, f32), root_px: f32) -> LineLayout {
    let bounds = line_box(p, container_origin);
    let origin = (container_origin.0 + bounds.x, container_origin.1 + bounds.y);
    let style = element_style(p);
    let mut layout = LineLayout {
        flow: Vec::new(),
        stages: crate::weights::Stages::Sampled(3),
        exact_weights: Vec::new(),
        timings: Vec::new(),
        geometry: LineGeometry {
            top: bounds.y,
            height: bounds.h,
            scroll_height: None,
            left: bounds.x,
            width: bounds.w,
            origin_x: 0.0,
            font_px: style.font_px,
        },
        slots: Vec::new(),
        parts: Vec::new(),
        groups: Vec::new(),
        inactive: style.color,
        active: style.color,
        static_color: style.color,
        romanization_color: style.color,
        static_active: None,
        romanization_active: None,
        pill_color: [0.0; 4],
        static_em: style.font_px,
        line_box: LineBox::default(),
        hover_shadows: false,
        state_shadows: false,
    };
    if let Some(text) = p.first_element_child() {
        push_static_text(r, &mut layout, text.unchecked_ref(), origin, Owner::Credits, root_px);
    }
    layout
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spaces_collapse_as_the_page_lays_them_out() {
        assert_eq!(collapse_spaces(" keo jin  sim jang\t\nso ril "), "keo jin sim jang so ril");
        // A no-break space is not collapsible.
        assert_eq!(collapse_spaces("a\u{a0}\u{a0}b"), "a\u{a0}\u{a0}b");
    }

    fn shadow(blur: f32) -> Rc<[TextShadow]> {
        Rc::from([TextShadow { color: "black".into(), x: 0.0, y: 0.0, blur }])
    }

    #[test]
    fn shadows_are_kept_once_per_look_and_shared_out_by_state() {
        // Nothing set for the sung or hovered line: one shadow, drawn in every state.
        assert_eq!(shadow_states(shadow(2.0), None, None), vec![(shadow(2.0), ShadowStates::ALL)]);
        // A sung-line shadow, and none at rest: hovering keeps each state's own.
        let states = shadow_states(Rc::from([]), Some(shadow(4.0)), None);
        assert_eq!(states, vec![(shadow(4.0), ShadowStates(ShadowStates::ACTIVE | ShadowStates::ACTIVE_HOVER))]);
        // A hover shadow wins over the sung one, which is drawn only while not hovered.
        let states = shadow_states(shadow(2.0), Some(shadow(4.0)), Some(shadow(8.0)));
        assert_eq!(states.len(), 3);
        let share = |i: usize, active: f32, hovered: f32| states[i].1.share(active, hovered);
        assert_eq!((share(0, 0.0, 0.0), share(1, 0.0, 0.0), share(2, 0.0, 0.0)), (1.0, 0.0, 0.0));
        assert_eq!((share(0, 1.0, 1.0), share(1, 1.0, 1.0), share(2, 1.0, 1.0)), (0.0, 0.0, 1.0));
        // Halfway into being sung, the two cross-fade.
        assert_eq!((share(0, 0.5, 0.0), share(1, 0.5, 0.0)), (0.5, 0.5));
    }
}
