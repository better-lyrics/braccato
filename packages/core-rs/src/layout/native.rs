//! Shaping has no knowledge of timing. The lookup from logical UTF-8 ranges to
//! visual clusters happens after wrapping and bidi resolution, including RTL digits.
#[cfg(target_arch = "wasm32")]
mod dictionaries;
mod wrapping;
use super::*;
use parley::{
    Alignment, FontContext, FontData, FontFamily, FontFamilyName, FontWeight, LayoutContext, LineHeight, OverflowWrap,
    TextStyle,
};
use std::{borrow::Cow, cell::Cell, collections::HashMap, rc::Rc, sync::Arc};

fn varies_weight(line: &Line) -> bool {
    line.parts.iter().any(|p| p.expression.as_ref().is_some_and(|e| e.0.contains_key("intensity")))
}

/// Native glyphs, notes and decorations are tinted by the compositor. Only
/// sampled weight interpolation reads more than one coverage channel. Decide
/// for the whole song, including lines we have not materialized yet.
pub(crate) fn sampled_masks(song: &Song, theme: &Theme) -> bool {
    theme.weight_stages != crate::weights::Stages::Exact
        && (theme.dynamic_weight() || song.lines.iter().any(varies_weight))
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum GlyphSource {
    Font(u16),
    #[cfg(target_arch = "wasm32")]
    System(char),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Shape {
    pub font: FontData,
    pub size: f32,
    pub coords: Vec<i16>,
    pub glyphs: Vec<(GlyphSource, f32, f32)>,
    pub weight: f32,
    pub dynamic_weight: bool,
}

#[derive(Default)]
pub struct Typesetter {
    #[cfg(target_arch = "wasm32")]
    pub(crate) dictionaries: dictionaries::Dictionaries,
    fonts: FontContext,
    pub(crate) prefer_catalog: bool,
    families: String,
    selected_family: Option<String>,
    font_names: Vec<FontFamilyName<'static>>,
    context: LayoutContext<()>,
    lines: Vec<Option<PendingLine>>,
    cache: HashMap<Rc<str>, Vec<Rc<CachedParagraph>>>,
    paragraphs: usize,
    text_bytes: usize,
    decorations: bool,
    no_lyrics: bool,
}

// A chorus can repeat at different times or with different word boundaries.
// Only the text and typography affect shaping. Each pending row holds a
// reference until its own timing and sweep geometry are materialized.
struct CachedParagraph {
    text: Rc<str>,
    lang: String,
    families: String,
    variations: String,
    metrics: [f32; 5],
    balance: bool,
    shift: f32,
    width: f32,
    align: Align,
    layout: parley::Layout<()>,
    clusters: Cell<Option<Rc<RowClusters>>>,
}

struct Paragraph<'a> {
    text: &'a str,
    lang: &'a str,
    width: f32,
    size: f32,
    weight: f32,
    leading: f32,
    word_spacing: f32,
    spacing: f32,
    align: Align,
    families: &'a str,
    balance: bool,
    variations: &'a str,
}

struct PendingLine {
    geometry: LineGeometry,
    slots: Vec<Slot>,
    rows: Vec<PendingRow>,
}

struct PendingRow {
    ink: RowInk,
    row: Option<usize>,
    owner: Owner,
    x: f32,
    y: f32,
    em: f32,
}

struct RowMetrics {
    shift: f32,
    height: f32,
    width: f32,
    baseline: f32,
}

enum RowInk {
    Cached(Rc<CachedParagraph>),
    Uncached(Rc<RowClusters>),
}

// Keep one glyph buffer and one set of font metadata per run. Most
// clusters are joined into words without ever needing their own buffers.
struct RowClusters {
    atoms: Vec<Cluster>,
    runs: Vec<Shape>,
}

struct Cluster {
    start: usize,
    // Logical offsets and advances of additional graphemes in a ligature.
    continuations: Vec<(usize, f32)>,
    advance: f32,
    x: f32,
    baseline: f32,
    rtl: bool,
    run: usize,
    glyphs: std::ops::Range<usize>,
}

pub fn decode_web_font(mut bytes: &[u8]) -> Option<Vec<u8>> {
    const LIMIT: usize = 16 * 1024 * 1024;
    if bytes.len() > LIMIT || bytes.len() < 48 || !bytes.starts_with(b"wOF2") {
        return None;
    }
    let size = u32::from_be_bytes(bytes[16..20].try_into().ok()?) as usize;
    if size == 0 || size > LIMIT {
        return None;
    }
    woff2_patched::convert_woff2_to_ttf(&mut bytes).ok().filter(|out| out.len() <= LIMIT)
}

#[cfg(any(not(target_arch = "wasm32"), test))]
fn bundled_font() -> Vec<u8> {
    thread_local! {static FONT:Vec<u8>=decode_web_font(include_bytes!("../../fonts/noto-sans-latin-wght-normal.woff2")).expect("bundled font");}
    FONT.with(Clone::clone)
}

impl Typesetter {
    pub fn font_count(&self) -> usize {
        self.families.split_terminator(',').count()
    }
    pub fn has_fonts(&self) -> bool {
        !self.families.is_empty()
    }

    #[cfg(any(not(target_arch = "wasm32"), test))]
    pub fn bundled() -> Self {
        Self::new(vec![bundled_font()]).expect("bundled font")
    }

    pub fn new(files: Vec<Vec<u8>>) -> Option<Self> {
        let mut engine = Self::default();
        let mut families = Vec::new();
        let mut names = std::collections::HashSet::new();
        for (index, bytes) in files.into_iter().enumerate() {
            let collection = &mut engine.fonts.collection;
            // Each unicode subset must remain a distinct fallback even if its
            // family, style and weight are identical to another file.
            let alias = format!("Braccato subset {index}");
            let font = swash::FontRef::from_index(&bytes, 0)?;
            let strings = font.localized_strings();
            let family = strings
                .find_by_id(swash::StringId::TypographicFamily, None)
                .or_else(|| strings.find_by_id(swash::StringId::Family, None))
                .map(|name| name.to_string());
            let duplicate = family.is_none_or(|name| !names.insert(name));
            let info = duplicate
                .then_some(parley::fontique::FontInfoOverride { family_name: Some(&alias), ..Default::default() });
            let registered = collection.register_fonts(parley::fontique::Blob::new(Arc::new(bytes)), info);
            if registered.is_empty() {
                return None;
            }
            for (id, _) in registered {
                let name = collection.family_name(id)?;
                families.push(format!("'{name}'"));
            }
        }
        if families.is_empty() {
            return None;
        }
        engine.families = families.join(",");
        Some(engine)
    }

    pub fn clear(&mut self) {
        self.lines.clear();
        self.cache.clear();
        self.paragraphs = 0;
        self.text_bytes = 0;
    }

    fn select_family(&mut self, family: &str) {
        // A CSS @font-face alias need not match the embedded family name.
        // For a selected theme face the host orders its subsets first,
        // ahead of any explicitly named packaged fallback.
        let family = if self.prefer_catalog { "" } else { family };
        if self.selected_family.as_deref() != Some(family) {
            self.cache.clear();
            self.selected_family = Some(family.into());
            let names = if family.is_empty() {
                Cow::Borrowed(self.families.as_str())
            } else {
                Cow::Owned(format!("{family},{}", self.families))
            };
            self.font_names =
                FontFamilyName::parse_css_list(&names).map_while(Result::ok).map(FontFamilyName::into_owned).collect();
        }
    }

    fn shape(&mut self, p: Paragraph<'_>) -> (RowInk, RowMetrics) {
        let metrics = [p.size, p.weight, p.leading, p.spacing, p.word_spacing];
        let family = if self.prefer_catalog { "" } else { p.families };
        let width = p.width.max(1.);
        let reflow = |layout: &mut parley::Layout<()>| {
            layout.set_alignment(
                match p.align {
                    Align::Left => Alignment::Left,
                    Align::Right => Alignment::Right,
                    Align::Center => Alignment::Center,
                },
                Default::default(),
            );
            layout.break_all_lines(Some(width));
            let mut shift = 0.;
            if p.balance && (2..=6).contains(&layout.len()) {
                let rows = layout.len();
                let (mut lo, mut hi) = (width / rows as f32, width);
                for _ in 0..10 {
                    if hi - lo <= 0.5 {
                        break;
                    }
                    let mid = (lo + hi) * 0.5;
                    layout.break_all_lines(Some(mid));
                    if layout.len() > rows {
                        lo = mid;
                    } else {
                        hi = mid;
                    }
                }
                layout.break_all_lines(Some(hi));
                shift = (width - hi)
                    * match p.align {
                        Align::Center => 0.5,
                        Align::Right => 1.,
                        Align::Left => 0.,
                    };
            }
            shift
        };
        let measure = |layout: &parley::Layout<()>, shift| RowMetrics {
            shift,
            height: layout.height(),
            width: layout.width(),
            baseline: layout.first_baseline().unwrap_or(0.),
        };

        // Count distinct layouts, not repeated rows, against the cache budget.
        let bytes = self.text_bytes.saturating_add(p.text.len());
        let cacheable = self.paragraphs < 512 && bytes <= 65536;
        let mut alternate = None;
        if let Some(variants) = self.cache.get_mut(p.text) {
            for entry in variants {
                if entry.metrics != metrics
                    || entry.lang != p.lang
                    || entry.families != family
                    || entry.variations != p.variations
                {
                    continue;
                }
                let changed = entry.width != width || entry.align != p.align || entry.balance != p.balance;
                if let Some(prev) = Rc::get_mut(entry) {
                    // No pending row references this layout, so we can rewrap it.
                    if !cacheable {
                        continue;
                    }
                    self.paragraphs += 1;
                    self.text_bytes = bytes;
                    if changed {
                        prev.clusters.take();
                        prev.shift = reflow(&mut prev.layout);
                        prev.balance = p.balance;
                        prev.width = width;
                        prev.align = p.align;
                    }
                } else if changed {
                    // A duet may use the same text on opposite sides at once.
                    // Reuse its shaping but leave the other row's alignment untouched.
                    alternate = Some(&entry.layout);
                    continue;
                }
                return (RowInk::Cached(entry.clone()), measure(&entry.layout, entry.shift));
            }
        }

        let mut layout = if let Some(layout) = alternate {
            layout.clone()
        } else {
            // Reuse the parsed main family list. Decorations may request an
            // independent stack and still fall back to the font catalog.
            let font_family = if self.selected_family.as_deref() == Some(family) {
                FontFamily::List(Cow::Borrowed(&self.font_names))
            } else if family.is_empty() {
                FontFamily::Source(self.families.as_str().into())
            } else {
                FontFamily::Source(format!("{family},{}", self.families).into())
            };
            let breaks = wrapping::overrides(p.text, p.lang);
            let mut b = self.context.style_run_builder(&mut self.fonts, 1., true);
            #[cfg(target_arch = "wasm32")]
            if self.dictionaries.covers(p.text) {
                b.set_dictionary_provider(Some(&self.dictionaries));
            }
            let style = b.push_style(
                TextStyle {
                    font_family,
                    font_variations: p.variations.into(),
                    font_size: p.size,
                    font_weight: FontWeight::new(p.weight),
                    line_height: if p.leading > 0. {
                        LineHeight::FontSizeRelative(p.leading)
                    } else {
                        LineHeight::NORMAL
                    },
                    letter_spacing: p.spacing,
                    word_spacing: p.word_spacing,
                    overflow_wrap: OverflowWrap::Anywhere,
                    locale: p.lang.parse().ok(),
                    ..Default::default()
                },
                None,
            );
            if let Some(ref overrides) = breaks {
                b.set_line_break_override(Some(overrides));
            }
            b.push_style_run(style, ..);
            b.build(p.text)
        };
        let shift = reflow(&mut layout);
        let row = measure(&layout, shift);
        let ink = if cacheable {
            self.paragraphs += 1;
            self.text_bytes = bytes;
            let text = Rc::<str>::from(p.text);
            let entry = Rc::new(CachedParagraph {
                text: text.clone(),
                lang: p.lang.into(),
                families: family.into(),
                variations: p.variations.into(),
                metrics,
                shift,
                balance: p.balance,
                width,
                align: p.align,
                layout,
                clusters: Cell::default(),
            });
            self.cache.entry(text).or_default().push(entry.clone());
            RowInk::Cached(entry)
        } else {
            RowInk::Uncached(Rc::new(Self::clusters(&layout, p.text, p.weight)))
        };
        (ink, row)
    }

    fn resolve(&self, ink: RowInk) -> Rc<RowClusters> {
        match ink {
            RowInk::Cached(entry) => {
                let clusters = entry
                    .clusters
                    .take()
                    .unwrap_or_else(|| Rc::new(Self::clusters(&entry.layout, &entry.text, entry.metrics[1])));
                // The cache and this row each hold one reference. Retain a
                // shared buffer only until the last repeated row consumes it.
                if Rc::strong_count(&entry) > 2 {
                    entry.clusters.set(Some(clusters.clone()));
                }
                clusters
            }
            RowInk::Uncached(clusters) => clusters,
        }
    }

    fn clusters(layout: &parley::Layout<()>, text: &str, weight: f32) -> RowClusters {
        let mut atoms: Vec<Cluster> = Vec::with_capacity(text.len().min(128));
        let mut runs = Vec::with_capacity(layout.len());
        for line in layout.lines() {
            let metrics = line.metrics();
            let mut x = metrics.inline_min_coord + metrics.offset;
            for run in line.runs() {
                // A ligature is one outline, even when multiple graphemes share it.
                // Gather its advance in logical order before placing it visually.
                let first = atoms.len();
                let mut glyphs = Vec::with_capacity(run.text_range().len());
                for c in run.clusters() {
                    if c.is_ligature_continuation() {
                        if let Some(prev) = atoms[first..].last_mut() {
                            prev.continuations.push((c.text_range().start, prev.advance));
                            prev.advance += c.advance();
                        }
                        continue;
                    }
                    let start = c.text_range().start;
                    let begin = glyphs.len();
                    if !text[start..].starts_with(char::is_whitespace) {
                        let mut pen = 0.;
                        for g in c.glyphs() {
                            let source = match g.id {
                                #[cfg(target_arch = "wasm32")]
                                0 => GlyphSource::System(text[start..].chars().next().unwrap_or_default()),
                                id => GlyphSource::Font(id as u16),
                            };
                            glyphs.push((source, pen + g.x, g.y));
                            pen += g.advance;
                        }
                    }
                    atoms.push(Cluster {
                        start,
                        continuations: Vec::new(),
                        advance: c.advance(),
                        x: 0.,
                        baseline: metrics.baseline,
                        rtl: c.is_rtl(),
                        run: runs.len(),
                        glyphs: begin..glyphs.len(),
                    });
                }
                runs.push(Shape {
                    font: run.font().clone(),
                    size: run.font_size(),
                    coords: run.normalized_coords().iter().map(|c| c.to_bits()).collect(),
                    glyphs,
                    weight,
                    dynamic_weight: false,
                });
                let row = &mut atoms[first..];
                if run.is_rtl() {
                    row.reverse();
                }
                for atom in row {
                    atom.x = x;
                    x += atom.advance;
                }
            }
        }
        // Advance through spaces above, but never allocate slots for them.
        atoms.retain(|c| !c.glyphs.is_empty());
        // Slot order is logical, so stagger, swipe progress and timestamps do
        // not reverse when the line is right-to-left or wraps.
        atoms.sort_by_key(|c| c.start);
        RowClusters { atoms, runs }
    }

    /// Populate only the bounded paragraph cache. Dropping the speculative row leaves the
    /// active song's pending ink, geometry and presentation intact. Normal measurement checks
    /// all typography keys and rewraps if the available width changes.
    #[cfg(target_arch = "wasm32")]
    pub(crate) fn warm_line(&mut self, width: f32, line: &Line, theme: &Theme) {
        if self.no_lyrics || !self.has_fonts() || self.paragraphs >= 512 || self.text_bytes >= 65536 {
            return;
        }
        let text = &theme.typography;
        let width = width - text.content_left.min(width * 0.45) - text.content_right.min(width * 0.45);
        let resolved = theme.numeric.for_layout(theme, line);
        let theme = resolved.as_deref().unwrap_or(theme);
        let margin = theme.typography.margin_inline.clamp(-width * 0.45, width * 0.45);
        let _ = self.line(line, None, 0., 0., width - 2. * margin, theme);
    }

    pub fn measure(&mut self, width: f32, stage: bool, song: &Song, theme: &Theme) -> Option<Measured> {
        let text = &theme.typography;
        let left = text.content_left.min(width * 0.45);
        let width = width - left - text.content_right.min(width * 0.45);
        let mut y = 0.;
        let mut lines = Vec::with_capacity(song.lines.len());
        self.lines.clear();
        self.select_family(&theme.typography.family);
        if self.cache.is_empty() {
            self.cache.reserve(song.lines.len().min(512));
        }
        self.paragraphs = 0;
        self.text_bytes = 0;
        self.no_lyrics = song.no_lyrics;
        self.decorations = song.lines.iter().any(|l| {
            l.romanization.is_some()
                || l.translation.is_some()
                || l.rows.iter().any(|r| r.kind == RowKind::Romanization)
        });
        let second = |line: &Line| matches!(line.agent.as_deref(), Some("v2" | "v3"));
        let singers = || song.lines.iter().filter(|l| l.has_text() && l.agent.as_deref() != Some("v1000"));
        let duet = stage && singers().any(second) && singers().any(|l| !second(l));
        for line in &song.lines {
            let resolved = theme.numeric.for_layout(theme, line);
            let theme = resolved.as_deref().unwrap_or(theme);
            let text = &theme.typography;
            let stage_align = stage.then(|| {
                if !duet || line.agent.as_deref() == Some("v1000") {
                    Align::Center
                } else if second(line) != line.rtl {
                    Align::Right
                } else {
                    Align::Left
                }
            });
            let margin = if stage { 0. } else { text.margin_inline.clamp(-width * 0.45, width * 0.45) };
            let gap = if stage { 0. } else { text.margin_block };
            y += if stage { 0. } else { text.margin_top.unwrap_or(gap) };
            let pending = self.line(line, stage_align, left + margin, y, width - 2. * margin, theme)?;
            y += gap;
            lines.push(pending.geometry);
            y += pending.geometry.height;
            self.lines.push(Some(pending));
        }
        let credits = if let Some(names) = &song.credits {
            let resolved = song.lines.last().and_then(|last| theme.numeric.for_layout(theme, last));
            let theme = resolved.as_deref().unwrap_or(theme);
            let style = &theme.typography;
            if !stage {
                y += style.credit_margin_top;
            }
            let line = Line {
                start_s: 0.,
                duration_s: 0.,
                agent: None,
                rtl: false,
                instrumental: false,
                blank: false,
                lang: String::new(),
                rows: vec![],
                groups: vec![],
                parts: vec![],
                translation: None,
                romanization: None,
                icon: Some(format!("{} {names}", style.credits_label)),
            };
            let mut small = theme.clone();
            small.typography.size = style.credit_size;
            small.typography.weight = style.credit_weight;
            small.typography.spacing = style.credit_spacing;
            let [pad_top, pad_bottom] =
                if stage { style.credit_stage_padding } else { [style.credit_padding[0], style.credit_padding[1]] };
            small.typography.padding = pad_top.max(0.);
            small.typography.leading = style.credit_leading;
            small.typography.balance = stage;
            small.typography.align =
                if stage { Some(Align::Center) } else { style.credit_align.or(small.typography.align) };
            if !style.credit_family.is_empty() {
                small.typography.family.clone_from(&style.credit_family);
            }
            let inset = style.credit_padding[2].max(0.).min(width * 0.45);
            let mut pending = self.line(&line, None, left + inset, y, width - 2. * inset, &small)?;
            pending.geometry.height = (pending.geometry.height + pad_bottom.max(0.) - small.typography.padding).max(1.);
            pending.geometry.scroll_height = Some(pending.geometry.height);
            y += pending.geometry.height;
            self.lines.push(Some(pending));
            Some((line, small))
        } else {
            None
        };
        // Keep only paragraphs used by this measurement. Rows not selected
        // this time (old lyrics, styles or alignments) have no pending ink.
        self.cache.retain(|_, variants| {
            variants.retain(|entry| Rc::strong_count(entry) > 1);
            !variants.is_empty()
        });
        let credits = if let Some((line, small)) = credits {
            let mut ink = self.take_line(lines.len(), &line, &small)?;
            for slot in &mut ink.slots {
                slot.owner = Owner::Credits;
            }
            ink.static_color = theme.typography.credit_color;
            Some(ink)
        } else {
            None
        };
        Some(Measured { lines, credits, content_height: y })
    }

    #[allow(clippy::too_many_arguments)]
    fn line(
        &mut self,
        line: &Line,
        stage: Option<Align>,
        left: f32,
        top: f32,
        width: f32,
        theme: &Theme,
    ) -> Option<PendingLine> {
        let style = &theme.typography;
        let size = if self.no_lyrics {
            style.message_size
        } else if line.instrumental {
            style.instrumental_size
        } else {
            style.size
        };
        let blank = theme.blank_icon.as_deref().filter(|_| line.blank && !self.no_lyrics);
        let leading = if blank.is_some() {
            theme.blank_leading
        } else if line.instrumental {
            style.instrumental_leading
        } else {
            style.leading
        };
        let weight = if self.no_lyrics { style.message_weight } else { style.weight };
        let families = &style.family;
        let mut y = if stage.is_some() {
            crate::program::stage_row_padding(size)
        } else if line.instrumental {
            style.instrumental_padding
                + style.icon_padding
                + style.icon_box.border_px
                + if theme.instrumental_icon == InstrumentalIcon::Ring { theme.ring_margin } else { 0. }
        } else {
            style.padding
        };
        let bottom = y;
        let inset = if self.no_lyrics || line.instrumental {
            size * 0.25 + if line.instrumental { style.icon_padding + style.icon_box.border_px } else { 0. }
        } else {
            style.inset.min(width * 0.45)
        };
        let align = stage
            .or(if line.instrumental { style.instrumental_align } else { None })
            .or(if self.no_lyrics { style.message_align } else { None })
            .or_else(|| style.singer(line.agent.as_deref()).and_then(|s| s.align))
            .or(if line.rtl { style.rtl_align.or(style.align) } else { style.align })
            .unwrap_or(match line.agent.as_deref() {
                Some("v1000") => Align::Center,
                Some("v2" | "v3") => Align::Right,
                _ if line.rtl => Align::Right,
                _ => Align::Left,
            });
        let mut geometry = LineGeometry {
            top,
            left,
            width,
            height: 0.,
            decoration_heights: [0.; 2],
            scroll_height: None,
            stage_span: None,
            font_px: size,
            origin_x: match align {
                Align::Left => 0.,
                Align::Center => width / 2.,
                Align::Right => width,
            },
        };
        let mut slots = Vec::new();
        let mut rows = Vec::new();
        if let Some(text) = blank {
            rows.push((text, line.lang.as_str(), Owner::Note, None, RowKind::Main));
        } else if let (true, InstrumentalIcon::Text(text)) = (line.instrumental, &theme.instrumental_icon) {
            rows.push((text.as_str(), line.lang.as_str(), Owner::Note, None, RowKind::Main));
        } else if line.instrumental {
            let margin = style.singer(line.agent.as_deref()).and_then(|s| s.icon_margin_right).unwrap_or(0.);
            let rect = Rect {
                x: match align {
                    Align::Left => inset - size / 6.,
                    Align::Right => width - size - inset + size / 6. - margin,
                    Align::Center => (width - size - margin) / 2.,
                },
                y,
                w: size,
                h: size,
            };
            slots.push(Slot {
                ink: match theme.instrumental_icon {
                    InstrumentalIcon::Ring => Ink::Ring,
                    InstrumentalIcon::Dots => Ink::Dots,
                    _ => Ink::Note,
                },
                owner: Owner::Note,
                rect,
                margin: HALO_MARGIN,
                halo: true,
                glyph: Glyph { rect, letter: None, grapheme: 0, sweep: Default::default() },
                placement: Default::default(),
            });
            y += size * leading.max(1.);
        }
        if let Some(icon) = &line.icon {
            rows.push((icon.as_str(), line.lang.as_str(), Owner::Icon, None, RowKind::Main));
        }
        for (index, row) in line.rows.iter().enumerate() {
            if blank.is_some() && row.text.trim().is_empty() {
                continue;
            }
            let lang = if row.kind == RowKind::Romanization { "und-Latn" } else { &line.lang };
            rows.push((row.text.as_str(), lang, Owner::Romanization, Some(index), row.kind));
        }
        if let Some(roman) = &line.romanization {
            rows.push((roman.as_str(), "und-Latn", Owner::Romanization, None, RowKind::Romanization));
        }
        if let Some((tr, lang)) = &line.translation {
            rows.push((tr.as_str(), lang.as_str(), Owner::Translation, None, RowKind::Main));
        }
        let mut pending = Vec::with_capacity(rows.len());
        let mut main_baseline = None;
        let spacing = if self.no_lyrics {
            style.message_spacing
        } else if line.rtl {
            style.rtl_spacing
        } else {
            style.spacing
        };
        let mut previous_margin = 0.0_f32;
        for (text, lang, owner, row, kind) in rows {
            let start_y = y;
            let background = matches!(kind, RowKind::Background(_));
            let decoration = match (kind, owner) {
                (RowKind::Romanization, _) => Some(&style.romanization),
                (_, Owner::Translation) => Some(&style.translation),
                _ => None,
            };
            let mut x = inset;
            let mut em = size;
            let mut paragraph = Paragraph {
                text,
                lang,
                size,
                weight,
                balance: style.balance
                    && kind == RowKind::Main
                    && (row.is_some() || owner == Owner::Icon && !self.no_lyrics),
                variations: &style.variations,
                width: width - inset * 2.,
                leading,
                word_spacing: if row.is_some() { style.word_spacing } else { 0. },
                spacing,
                align,
                families,
            };
            let mut bottom_inset = 0.;
            if self.no_lyrics && owner == Owner::Icon {
                em = style.icon_size;
                paragraph.size = em;
                paragraph.weight = style.icon_weight;
                paragraph.leading = style.icon_leading;
                paragraph.spacing = style.spacing;
                bottom_inset = style.icon_gap;
            } else if let Some(d) = decoration {
                let [l, t, r, b] = d.padding;
                if !d.visible {
                    continue;
                }
                if let Some(a) = d.align {
                    paragraph.align = a;
                }
                // Adjoining block margins share the larger gap.
                let top = d.margin[1];
                y += top + t - previous_margin.max(0.).min(top.max(0.)) - previous_margin.min(0.).max(top.min(0.));
                previous_margin = d.margin[3];
                x += l + d.margin[0];
                paragraph.width -= d.margin[0] + d.margin[2];
                bottom_inset = b + d.margin[3];
                em = if matches!(owner, Owner::Translation) && line.romanization.is_some() {
                    style.paired_size.unwrap_or(d.size)
                } else {
                    d.size
                };
                paragraph.size = em;
                paragraph.weight = d.weight;
                paragraph.width -= l + r;
                paragraph.leading = d.leading;
                paragraph.spacing = d.spacing;
                paragraph.families = &d.family;
                paragraph.variations = "";
            } else if background {
                // The smaller inline backing vocal sits on the parent line's baseline.
                y += style.backing_margin;
                em = style.backing_size;
                paragraph.size = em;
                paragraph.weight = style.backing_weight;
                paragraph.leading = style.backing_leading.unwrap_or(size * leading / em);
                paragraph.spacing = style.backing_spacing.unwrap_or(paragraph.spacing);
            }
            let axes;
            if style.optical {
                // First, so that a valid explicit `opsz` overrides it and an invalid list cannot drop it.
                axes = format!("'opsz' {}, {}", paragraph.size, paragraph.variations);
                paragraph.variations = &axes;
            }
            let available = paragraph.width;
            let row_align = paragraph.align;
            let (ink, metrics) = self.shape(paragraph);
            if metrics.width > 0. {
                let free = (available - metrics.width).max(0.);
                let start = x + match row_align {
                    Align::Left => 0.,
                    Align::Center => free * 0.5,
                    Align::Right => free,
                };
                let end = start + metrics.width;
                let [lo, hi] = geometry.stage_span.unwrap_or([start, end]);
                geometry.stage_span = Some([start.min(lo), end.max(hi)]);
            }
            if kind == RowKind::Romanization {
                let [l, t, r, b] = style.romanization.padding;
                let space = (available - metrics.width).max(0.);
                let offset = match align {
                    Align::Left => 0.,
                    Align::Right => space,
                    Align::Center => space / 2.,
                };
                let rect = Rect { x: inset + offset, y: y - t, w: metrics.width + l + r, h: metrics.height + t + b };
                if let Some([lo, hi]) = &mut geometry.stage_span {
                    (*lo, *hi) = (lo.min(rect.x), hi.max(rect.right()));
                }
                if style.pill[3] > 0. {
                    slots.push(Slot {
                        ink: Ink::Pill { radius: style.pill_radius, solid: style.pill_solid },
                        owner: Owner::Pill,
                        rect,
                        margin: 1.,
                        halo: false,
                        glyph: Glyph { rect, letter: None, grapheme: 0, sweep: SweepMap::default() },
                        placement: Placement::default(),
                    });
                }
            }
            let baseline_shift = if background {
                main_baseline.unwrap_or(metrics.baseline) - metrics.baseline
            } else {
                if row.is_some() && kind == RowKind::Main {
                    main_baseline = Some(metrics.baseline);
                }
                0.
            };
            pending.push(PendingRow { ink, row, owner, x: x + metrics.shift, y: y + baseline_shift, em });
            y += metrics.height + bottom_inset;
            if decoration.is_some() {
                geometry.decoration_heights[usize::from(owner == Owner::Translation)] += y - start_y;
            }
        }
        geometry.height = (y + bottom).max(size);
        geometry.scroll_height = Some(geometry.height);
        Some(PendingLine { geometry, slots, rows: pending })
    }

    /// Only materialize glyphs and sweep cells for the visible window and prefetch
    /// margin. The cached shaping pass already resolved every row's height.
    pub fn take_line(&mut self, index: usize, line: &Line, theme: &Theme) -> Option<LineLayout> {
        let resolved = theme.numeric.for_layout(theme, line);
        let theme = resolved.as_deref().unwrap_or(theme);
        let PendingLine { geometry, slots, rows } = self.lines.get_mut(index)?.take()?;
        let size = geometry.font_px;
        let style = &theme.typography;
        let singer = style.singer(line.agent.as_deref());
        let active = singer.and_then(|s| s.active).unwrap_or(style.active);
        let inactive = singer.and_then(|s| s.inactive).unwrap_or(style.inactive);
        let (active, inactive) = match style.message_color.filter(|_| self.no_lyrics) {
            Some(color) => (color, color),
            None => (active, inactive),
        };
        let glow = singer.and_then(|s| s.glow).unwrap_or(style.glow);
        let (past_opacity, rest) = (style.past_opacity, style.rest);
        let paired = line.romanization.is_some();
        let mut layout = LineLayout {
            paint_state: theme.animations.paint.then(Default::default),
            stages: if theme.animations.axes { crate::weights::Stages::Exact } else { theme.weight_stages },
            exact_weights: Vec::new(),
            motion_end_s: 0.,
            schedule: Default::default(),
            history: Default::default(),
            timings: Vec::new(),
            flow: Vec::new(),
            effects: Vec::new(),
            geometry,
            parts: vec![
                PartStyle {
                    weight: 400.,
                    bounds: None,
                    inactive,
                    active,
                    glow,
                    em: size,
                    letters: 0,
                    timing_base: 0,
                    past_opacity,
                    rest
                };
                line.parts.len()
            ],
            groups: vec![Rect::default(); line.groups.len()],
            slots,
            inactive: if line.instrumental { style.instrumental_color.unwrap_or(inactive) } else { inactive },
            active,
            static_color: if self.no_lyrics {
                style.icon_color.unwrap_or(active)
            } else if !self.decorations {
                active
            } else if paired {
                style.paired_color.unwrap_or(style.translation.color)
            } else {
                style.translation.color
            },
            romanization_color: if self.decorations { style.romanization.color } else { active },
            static_active: style.translation.active.filter(|_| self.decorations),
            romanization_active: style.romanization.active.filter(|_| self.decorations),
            pill_color: if self.decorations { style.pill } else { [0.; 4] },
            static_em: if !self.decorations {
                size
            } else if line.translation.is_none() {
                style.romanization.size
            } else if paired {
                style.paired_size.unwrap_or(style.translation.size)
            } else {
                style.translation.size
            },
            line_box: match style.stage_box {
                Some(_) if line.instrumental || line.blank => LineBox::default(),
                stage_box => stage_box.unwrap_or(style.line_box),
            },
        };

        if let Some(color) = style.long_glow {
            for (part, paint) in line.parts.iter().zip(&mut layout.parts) {
                if part.duration_s > style.long_threshold {
                    paint.glow = color;
                }
            }
        }
        let dynamic_weight = theme.animations.axes || theme.dynamic_weight() || varies_weight(line);
        for PendingRow { ink, row, owner, x: inset, y, em } in rows {
            let resolved = self.resolve(ink);
            let RowClusters { atoms: clusters, runs } = &*resolved;
            let mut starts = Vec::new();
            let mut ranges = Vec::with_capacity(if row.is_some() { line.parts.len() } else { 0 });
            if let Some(row) = row.map(|i| &line.rows[i]) {
                let mut start = 0;
                for &index in &row.groups {
                    start += line.groups[index].space_before.map_or(0, char::len_utf8);
                    for &i in &line.groups[index].parts {
                        let text = &line.parts[i].text;
                        if !text.is_ascii() {
                            starts.extend(crate::text::grapheme_ranges(text).into_iter().map(|(byte, _)| start + byte));
                        }
                        start += text.len();
                        ranges.push((start, (i, start - text.len())));
                    }
                }
            }
            // A ligature may cover several timed spans. Split its coverage at
            // caret advances, retaining a common glyph origin for every piece.
            layout.slots.reserve(ranges.len());
            let count = if ranges.is_empty() { 0 } else { line.parts.len() };
            let mut sweeps = vec![(0., 0.); count];
            let part_for = |offset| ranges.get(ranges.partition_point(|(end, _)| *end <= offset)).map(|p| p.1);
            let pieces = |start: usize,
                          advance: f32,
                          continuations: &[(usize, f32)],
                          visit: &mut dyn FnMut(Option<(usize, usize)>, f32, f32)| {
                let mut part = part_for(start);
                let mut from = 0.;
                for &(offset, at) in continuations {
                    let next = part_for(offset);
                    if next != part {
                        visit(part, from, at);
                        part = next;
                        from = at;
                    }
                }
                visit(part, from, advance);
            };
            if !ranges.is_empty() {
                for c in clusters {
                    pieces(c.start, c.advance, &c.continuations, &mut |part, from, to| {
                        if let Some((i, _)) = part {
                            sweeps[i].0 += to - from;
                        }
                    });
                }
            }
            for c in clusters {
                let x = c.x + inset;
                let baseline = c.baseline + y;
                let source = &runs[c.run];
                let glyphs = &source.glyphs[c.glyphs.clone()];
                let weight = source.weight;
                pieces(c.start, c.advance, &c.continuations, &mut |part, from, to| {
                    let (left, right) = if c.rtl { (c.advance - to, c.advance - from) } else { (from, to) };
                    let cell = Rect { x: x + left, y: baseline - em, w: right - left, h: em * 1.35 };
                    let mut sweep = SweepMap::default();
                    let mut letter = None;
                    let mut grapheme = 0;
                    let mut slot_owner = owner;
                    if let Some((i, start)) = part {
                        let part = &line.parts[i];
                        let ps = &mut layout.parts[i];
                        ps.em = em;
                        ps.weight = weight;
                        ps.bounds = Some(ps.bounds.map_or(cell, |b| b.union(&cell)));
                        if ((!theme.animations.letter.is_empty() || theme.animations.reflows()) && part.can_split)
                            || ((theme.pulse.letter || !theme.numeric.pulse.fields.is_empty())
                                && !line.groups[part.group].joining)
                        {
                            grapheme = if part.structure.syllable_letters as usize == part.text.len() {
                                c.start.saturating_sub(start) as u32
                            } else {
                                (starts
                                    .partition_point(|&b| b <= c.start)
                                    .saturating_sub(starts.partition_point(|&b| b < start) + 1))
                                    as u32
                            };
                            letter = Some(ps.letters);
                            ps.letters = ps.letters.saturating_add(1);
                        }
                        let (advance, progress) = &mut sweeps[i];
                        let total = advance.max(0.001);
                        sweep = SweepMap {
                            x0: cell.x,
                            x1: cell.right(),
                            a: *progress / total,
                            w: cell.w / total,
                            rtl: c.rtl,
                        };
                        *progress += cell.w;
                        let group = &mut layout.groups[part.group];
                        *group = if group.w == 0. { cell } else { group.union(&cell) };
                        slot_owner = Owner::Part(i);
                    }
                    let rect = Rect { x, y: cell.y, w: c.advance, h: cell.h }.expand(em * 0.35, em * 0.35);
                    let edge = if right == c.advance { rect.right() } else { cell.right() };
                    let start = if left == 0. { rect.x } else { cell.x };
                    let glyph_rect = if left == 0. && right == c.advance {
                        rect
                    } else {
                        Rect { x: start, w: edge - start, ..rect }
                    };
                    let piece = Piece {
                        source,
                        glyphs,
                        x,
                        baseline,
                        owner: slot_owner,
                        rect,
                        glyph: Glyph { rect: glyph_rect, letter, grapheme, sweep },
                    };
                    if letter.is_none() && layout.slots.last_mut().is_some_and(|prev| join(prev, &piece)) {
                        return;
                    }
                    let shape = Shape {
                        font: source.font.clone(),
                        size: source.size,
                        weight,
                        coords: source.coords.clone(),
                        glyphs: glyphs.to_vec(),
                        dynamic_weight: dynamic_weight && row.is_some(),
                    };
                    layout.slots.push(Slot {
                        ink: Ink::Native(shape, x, baseline),
                        owner: slot_owner,
                        rect,
                        margin: 1.,
                        halo: theme.animate_glow,
                        glyph: piece.glyph,
                        placement: Default::default(),
                    });
                });
            }
        }
        layout.retime(line, theme);
        Some(layout)
    }
}

struct Piece<'a> {
    source: &'a Shape,
    glyphs: &'a [(GlyphSource, f32, f32)],
    x: f32,
    baseline: f32,
    owner: Owner,
    rect: Rect,
    glyph: Glyph,
}

/// Adjacent clusters with a common animation and a continuous sweep can
/// share one texture slot, one quad and one glow. Never join across a wrap,
/// bidi boundary, font change or the clipped pieces of a timed ligature.
fn join(prev: &mut Slot, next: &Piece<'_>) -> bool {
    if prev.owner != next.owner {
        return false;
    }
    let Ink::Native(a, x, y) = &mut prev.ink else { return false };
    let b = next.source;
    if *y != next.baseline || a.font != b.font || a.coords != b.coords || a.size != b.size || a.weight != b.weight {
        return false;
    }
    let glyph = &mut prev.glyph;
    let other = &next.glyph;
    if glyph.letter.is_some() || glyph.rect != prev.rect || other.rect != next.rect {
        return false;
    }
    let left = &mut glyph.sweep;
    let right = other.sweep;
    if matches!(prev.owner, Owner::Part(_)) {
        let distance = if left.rtl { left.x0 - right.x1 } else { right.x0 - left.x1 };
        if left.rtl != right.rtl || distance.abs() > 0.001 || (left.a + left.w - right.a).abs() > 0.001 {
            return false;
        }
    }
    a.glyphs.extend(next.glyphs.iter().map(|&(id, dx, dy)| (id, (next.x - *x) + dx, dy)));
    left.x0 = left.x0.min(right.x0);
    left.x1 = left.x1.max(right.x1);
    left.w += right.w;
    prev.rect = prev.rect.union(&next.rect);
    glyph.rect = prev.rect;
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_empty_and_invalid_fonts() {
        assert!(Typesetter::new(vec![]).is_none());
        assert!(Typesetter::new(vec![b"not a font".to_vec()]).is_none());
    }

    #[test]
    fn choose_coverage_channels_before_taking_visible_lines() {
        let mut theme = crate::program::ThemeProgram::default().theme(10.);
        let lyric = |start_time_ms| crate::model::Lyric {
            words: "weight".into(),
            start_time_ms,
            duration_ms: 1000.,
            ..Default::default()
        };
        let mut song = crate::song::build_song(
            &[lyric(0.), lyric(5000.)],
            &[],
            &Default::default(),
            &theme.settings,
            Default::default(),
        );
        theme.weight_stages = crate::weights::Stages::Sampled(3);
        assert!(!sampled_masks(&song, &theme));
        theme.pulse.weight = 120.;
        assert!(sampled_masks(&song, &theme));
        theme.pulse.weight = 0.;
        song.lines.last_mut().unwrap().parts[0].expression =
            Some(crate::animation::Expression([("intensity".into(), vec![[0., 0.], [1., 1.]])].into()));
        assert!(sampled_masks(&song, &theme));
        theme.weight_stages = crate::weights::Stages::Exact;
        assert!(!sampled_masks(&song, &theme));
    }

    #[test]
    fn credits_gap_survives_wrapping_and_stage_uses_the_text_span() {
        let mut p = crate::program::ThemeProgram::default();
        p.values.insert("--blyrics-credits-margin-top".into(), "32px".into());
        let theme = p.theme(10.);
        let mut song = crate::song::build_song(
            &[crate::model::Lyric { words: "Hello".into(), duration_ms: 1000., ..Default::default() }],
            &[],
            &Default::default(),
            &theme.settings,
            Default::default(),
        );
        song.credits = Some("A songwriter and another songwriter".into());
        let mut engine = Typesetter::bundled();
        for width in [180., 960.] {
            let measured = engine.measure(width, false, &song, &theme).unwrap();
            let line = &measured.lines[0];
            let top = measured.credits.unwrap().geometry.top;
            assert!((top - line.top - line.height - 32.).abs() < 0.01);
        }
        let stage = engine.measure(960., true, &song, &theme).unwrap();
        let [start, end] = stage.lines[0].stage_span.unwrap();
        assert!(end > start && end - start < 480.);
    }

    #[test]
    fn credits_sit_with_the_lyrics_in_scroll_and_centre_tightly_in_stage() {
        let theme = crate::program::ThemeProgram::default().theme(16.);
        let mut song = crate::song::build_song(
            &[crate::model::Lyric { words: "Hello there".into(), duration_ms: 1000., ..Default::default() }],
            &[],
            &Default::default(),
            &theme.settings,
            Default::default(),
        );
        song.credits = Some("A songwriter".into());
        let mut engine = Typesetter::bundled();
        let pen = |line: &LineLayout, edge: fn(&Rect) -> f32| {
            let em = line.geometry.font_px;
            line.slots.iter().map(|s| edge(&s.glyph.rect.expand(-em * 0.35, -em * 0.35))).fold(f32::INFINITY, f32::min)
        };
        let start = |line: &LineLayout| line.geometry.left + pen(line, |r| r.x);
        let top = |line: &LineLayout| pen(line, |r| r.y);

        let scroll = engine.measure(960., false, &song, &theme).unwrap();
        let lyric = engine.take_line(0, &song.lines[0], &theme).unwrap();
        let credits = scroll.credits.unwrap();
        assert!((start(&credits) - start(&lyric)).abs() < 2., "credits start with the lyrics");
        assert!(top(&credits) >= theme.typography.padding - 1., "credits take the row padding");

        let stage = engine.measure(960., true, &song, &theme).unwrap().credits.unwrap();
        assert_eq!(stage.geometry.origin_x, stage.geometry.width / 2., "stage credits centre");
        assert!(top(&stage) < theme.typography.padding / 2., "stage credits pad by 0.1em");
    }

    #[test]
    fn regression_stage_plates_skip_notes_and_credits_ignore_the_panels_side() {
        let mut p = crate::program::ThemeProgram::default();
        for (k, v) in [
            ("line-bg-color", "#fff"),
            ("line-stage-background", "#000"),
            ("credits-align", "left"),
            ("credits-font-size", "20px"),
        ] {
            p.values.insert(format!("--blyrics-{k}"), v.into());
        }
        let host = crate::program::Host { mode: crate::program::LayoutMode::Stage, ..Default::default() };
        let theme = host.resolve(&p, (960., 540.));
        let sung = crate::model::Lyric { words: "Hello".into(), duration_ms: 1000., ..Default::default() };
        let note = crate::model::Lyric {
            is_instrumental: true,
            words: String::new(),
            start_time_ms: 1000.,
            duration_ms: 9000.,
            ..Default::default()
        };
        let mut song =
            crate::song::build_song(&[sung, note], &[], &Default::default(), &theme.settings, Default::default());
        song.credits = Some("A songwriter".into());
        let mut engine = Typesetter::bundled();
        let credits = engine.measure(960., true, &song, &theme).unwrap().credits.unwrap().geometry;
        let note = song.lines.iter().position(|line| line.instrumental).unwrap();
        let plate =
            |engine: &mut Typesetter, i: usize| engine.take_line(i, &song.lines[i], &theme).unwrap().line_box.fill[3];
        assert_eq!((plate(&mut engine, 0), plate(&mut engine, note)), (1., 0.));

        let [start, end] = credits.stage_span.unwrap();
        assert!((start + end - credits.width).abs() < 1., "centred: {start}..{end} of {}", credits.width);
        assert!(end - start < 480., "the span is the text's, not the stage's");
    }

    #[test]
    fn repeated_words_share_shaping_but_keep_duet_alignment_and_part_ownership() {
        use crate::model::{Lyric, LyricPart};
        let theme = crate::program::ThemeProgram::from_stylesheet("").theme(10.);
        let lyric = |agent: &str, words: &[&str]| Lyric {
            words: "office".into(),
            agent: Some(agent.to_owned()),
            duration_ms: 1000.,
            parts: Some(
                words
                    .iter()
                    .map(|w| LyricPart { words: (*w).into(), duration_ms: 200., ..Default::default() })
                    .collect(),
            ),
            ..Default::default()
        };
        let mut song = crate::song::build_song(
            &[lyric("v1", &["office"]), lyric("v2", &["office"]), lyric("v1", &["of", "fice"])],
            &[],
            &Default::default(),
            &theme.settings,
            Default::default(),
        );
        let mut engine = Typesetter::bundled();
        engine.measure(640., true, &song, &theme).unwrap();
        assert_eq!(engine.paragraphs, 2);
        assert_eq!(engine.text_bytes, 2 * "office".len());
        let split = engine.take_line(2, &song.lines[2], &theme).unwrap();
        let right = engine.take_line(1, &song.lines[1], &theme).unwrap();
        let left = engine.take_line(0, &song.lines[0], &theme).unwrap();
        assert!(right.slots[0].rect.x > left.slots[0].rect.x);
        assert!(split.slots.iter().any(|s| s.owner == Owner::Part(1)));
        assert!(left.slots.iter().all(|s| s.owner == Owner::Part(0)));

        song.lines.rotate_right(1);
        engine.measure(640., true, &song, &theme).unwrap();
        assert!(engine.take_line(0, &song.lines[0], &theme).unwrap().same_ink(&split));

        // Only one occurrence was consumed. The remaining shared glyphs
        // must not retain the previous alignment when the view changes.
        for line in &mut song.lines {
            line.agent = None;
        }
        engine.measure(640., true, &song, &theme).unwrap();
        let centered = engine.take_line(1, &song.lines[1], &theme).unwrap();
        assert!(centered.slots[0].rect.x > left.slots[0].rect.x);
        assert!(centered.slots[0].rect.x < right.slots[0].rect.x);
        assert_eq!(engine.cache["office"].len(), 1);
    }

    #[test]
    fn wrap_at_natural_boundaries_without_balancing() {
        let mut engine = Typesetter::bundled();
        engine.select_family("sans-serif");
        let paragraph = |text, lang, width| Paragraph {
            text,
            families: "sans-serif",
            variations: "",
            lang,
            width,
            size: 28.,
            weight: 400.,
            leading: 1.2,
            spacing: 0.,
            word_spacing: 0.,
            balance: false,
            align: Align::Left,
        };
        // Give each row exactly enough space to break at the suspect boundary.
        let mut first_line = |lang, text: &'static str, prefix| {
            let width = engine.shape(paragraph(prefix, lang, 1000.)).1.width + 0.5;
            let (RowInk::Cached(row), _) = engine.shape(paragraph(text, lang, width)) else { unreachable!() };
            let range = row.layout.lines().next().unwrap().text_range();
            text[range].trim_end()
        };
        assert_eq!(first_line("en", "A girl like—", "A girl like"), "A girl");
        assert_eq!(first_line("en", "Taking off—", "Taking off"), "Taking");
        assert_eq!(first_line("en", "A girl like?—", "A girl like?"), "A girl");
        assert_eq!(first_line("en", "A girl like ؟", "A girl like"), "A girl");
        assert_eq!(first_line("en", "A girl like—wait like—", "A girl like"), "A girl like");
        assert_eq!(first_line("en", "A girl like —", "A girl like"), "A girl");
        assert_eq!(first_line("en", "A girl like …", "A girl like"), "A girl");
        assert_eq!(first_line("en", "A girl like ”", "A girl like"), "A girl");
        assert_eq!(first_line("en", "A girl like—wait", "A girl like"), "A girl like");
        assert_eq!(first_line("en", "Celebrate it, 초를 불어", "Celebrate it, 초"), "Celebrate it,");
        assert_eq!(first_line("ko", "Celebrate it, 3초를 불어", "Celebrate it, 3"), "Celebrate it,");
        assert_eq!(first_line("ko", "Celebrate it, 100%를", "Celebrate it, 100%"), "Celebrate it,");
        assert_eq!(first_line("ko", "Celebrate it, 30°를", "Celebrate it, 30°"), "Celebrate it,");
        assert_eq!(first_line("ko", "Celebrate it, 사랑해~", "Celebrate it, 사랑해"), "Celebrate it,");
        assert_eq!(first_line("ko", "초를", "초"), "초"); // Emergency break
        assert_eq!(first_line("cs-CZ", "Jednou v Praze", "Jednou v"), "Jednou");
        assert_eq!(first_line("sk", "Jednou v noci", "Jednou v"), "Jednou");
        assert_eq!(first_line("pl", "Jestem w domu", "Jestem w"), "Jestem");
        assert_eq!(first_line("en", "Jestem w domu", "Jestem w"), "Jestem w");
        assert_eq!(first_line("en", "Another 10 ₹ today", "Another 10"), "Another");
        assert_eq!(first_line("en", "Another 10 km", "Another 10"), "Another");
        assert_eq!(first_line("en", "Another 10 km/h", "Another 10 km/"), "Another");
        assert_eq!(first_line("en", "Another 10–20 km", "Another 10–20"), "Another");
        assert_eq!(first_line("en", "Another 10 in the morning", "Another 10"), "Another 10");
        assert_eq!(first_line("fr", "Encore « ici »", "Encore «"), "Encore");
        assert_eq!(first_line("ja", "あいうーえ", "あいう"), "あい");
        assert_eq!(first_line("zh", "一二三四", "一二"), "一二");
    }

    #[test]
    fn nonbreaking_spaces_preserve_timed_glyph_offsets() {
        use crate::model::{Lyric, LyricPart};
        let theme = crate::program::ThemeProgram::default().theme(10.);
        let parts = ["A\u{a0}", "B\u{202f}", "C", "D"];
        let lyric = Lyric {
            words: parts.concat(),
            parts: Some(
                parts
                    .iter()
                    .map(|s| LyricPart { words: s.to_string(), duration_ms: 100., ..Default::default() })
                    .collect(),
            ),
            ..Default::default()
        };
        let song = crate::song::build_song(&[lyric], &[], &Default::default(), &theme.settings, Default::default());
        let line = &song.lines[0];
        assert_eq!(line.rows[0].text, parts.concat());
        let mut engine = Typesetter::bundled();
        engine.measure(640., false, &song, &theme).unwrap();
        let layout = engine.take_line(0, line, &theme).unwrap();
        let owners: Vec<_> = layout.slots.iter().map(|s| s.owner).collect();
        assert_eq!(owners, [Owner::Part(0), Owner::Part(1), Owner::Part(2), Owner::Part(3)]);
    }

    #[test]
    fn cached_rows_respect_style_language_and_source_limits() {
        let mut engine = Typesetter::bundled();
        engine.select_family("sans-serif");
        let paragraph = |weight, lang| Paragraph {
            text: "hello",
            families: "sans-serif",
            variations: "",
            lang,
            width: 320.,
            size: 28.,
            weight,
            leading: 1.2,
            spacing: 0.,
            word_spacing: 0.,
            balance: false,
            align: Align::Left,
        };
        let (first, _) = engine.shape(paragraph(400., "en"));
        let (bold, _) = engine.shape(paragraph(700., "en"));
        let (other, _) = engine.shape(paragraph(400., "fr"));
        assert_eq!(engine.paragraphs, 3);
        let alternate = Paragraph { families: "custom", ..paragraph(400., "en") };
        let axes = Paragraph { variations: "'wght' 650", ..paragraph(400., "en") };
        let (_custom, _) = engine.shape(alternate);
        let (_axes, _) = engine.shape(axes);
        let spaced = Paragraph { word_spacing: 7., ..paragraph(400., "en") };
        let (_spaced, _) = engine.shape(spaced);
        assert_eq!(engine.cache["hello"].len(), 6);

        let balanced = |balance| Paragraph {
            text: "one two three four five six seven eight",
            balance,
            align: Align::Center,
            width: 250.,
            ..paragraph(400., "en")
        };
        let (balanced_ink, metrics) = engine.shape(balanced(true));
        assert!(metrics.shift > 0.);
        let (plain, other_metrics) = engine.shape(balanced(false));
        assert_eq!(other_metrics.shift, 0.);
        assert_eq!(engine.shape(balanced(true)).1.shift, metrics.shift);
        drop((balanced_ink, plain));
        assert_eq!(engine.shape(balanced(false)).1.shift, 0.);
        assert_eq!(engine.shape(balanced(true)).1.shift, metrics.shift);
        engine.text_bytes = 65536;
        let (repeated, _) = engine.shape(paragraph(400., "en"));
        let (overflow, _) = engine.shape(paragraph(400., "de"));
        assert!(matches!(repeated, RowInk::Cached(_)));
        assert!(matches!(overflow, RowInk::Uncached(_)));
        assert_eq!(engine.resolve(first).runs[0].weight, 400.);
        assert_eq!(engine.resolve(bold).runs[0].weight, 700.);
        assert_eq!(engine.resolve(other).atoms.len(), engine.resolve(overflow).atoms.len());
        engine.select_family("serif");
        assert!(engine.cache.is_empty());
    }

    /// The bundled variable face with its only axis relabelled as optical size, 10 to 90.
    fn optical_font() -> Vec<u8> {
        let mut font = bundled_font();
        let record = font.windows(4).position(|tag| tag == b"fvar").unwrap();
        let table = u32::from_be_bytes(font[record + 8..record + 12].try_into().unwrap()) as usize;
        let axis = table + usize::from(u16::from_be_bytes([font[table + 4], font[table + 5]]));
        assert_eq!(&font[axis..axis + 4], b"wght");
        font[axis..axis + 4].copy_from_slice(b"opsz");
        for (at, value) in [(4, 10_i32), (8, 40), (12, 90)] {
            font[axis + at..axis + at + 4].copy_from_slice(&(value << 16).to_be_bytes());
        }
        font
    }

    fn axis_by_size(font: Vec<u8>, stage: bool, theme: &Theme) -> Vec<(f32, i16)> {
        use crate::model::{Lyric, LyricPart};
        let part = |words: &str, is_background| LyricPart {
            words: words.into(),
            duration_ms: 400.,
            is_background,
            ..Default::default()
        };
        let song = crate::song::build_song(
            &[Lyric {
                words: "Paper lanterns (drifting)".into(),
                duration_ms: 1000.,
                parts: Some(vec![part("Paper lanterns ", false), part("(drifting)", true)]),
                ..Default::default()
            }],
            &[crate::song::Hung {
                translation: Some(("Farolillos de papel".into(), "es".into())),
                romanization: Some(("peipeo raenteon".into(), None)),
            }],
            &crate::model::LyricsOptions { songwriters: Some(vec!["A Writer".into()]), ..Default::default() },
            &theme.settings,
            crate::song::Decorations { translations: true, romanizations: true },
        );
        let mut engine = Typesetter::new(vec![font]).unwrap();
        let credits = engine.measure(960., stage, &song, theme).unwrap().credits.unwrap();
        let line = engine.take_line(0, &song.lines[0], theme).unwrap();
        let mut runs = Vec::new();
        for slot in line.slots.iter().chain(&credits.slots) {
            let Ink::Native(shape, ..) = &slot.ink else { continue };
            let run = (shape.size, shape.coords.first().copied().unwrap_or(0));
            if !runs.contains(&run) {
                runs.push(run);
            }
        }
        runs
    }

    fn sized_program() -> crate::program::ThemeProgram {
        let mut p = crate::program::ThemeProgram::default();
        for (key, value) in [
            ("font-size", "100px"),
            ("backing-font-size", "60px"),
            ("translated-font-size", "50px"),
            ("romanized-font-size", "30px"),
            ("credits-font-size", "20px"),
            ("pip-font-size", "70px"),
            ("pip-translated-font-size", "45px"),
        ] {
            p.values.insert(format!("--blyrics-{key}"), value.into());
        }
        p
    }

    #[test]
    fn regression_optical_size_defaults_to_each_rows_css_px() {
        use crate::program::{Host, LayoutMode};
        let font = optical_font();
        let axis = swash::FontRef::from_index(&font, 0).unwrap().variations().next().unwrap();
        let program = sized_program();
        for mode in [LayoutMode::Scroll, LayoutMode::Stage, LayoutMode::Pip, LayoutMode::PipStage] {
            let theme = Host { mode, ..Default::default() }.resolve(&program, (960., 540.));
            let runs = axis_by_size(font.clone(), mode.stage(), &theme);
            for size in [theme.typography.size, 60., theme.typography.translation.size, 30., 20.] {
                assert!(runs.iter().any(|run| run.0 == size), "{mode:?} has no {size}px run in {runs:?}");
            }
            for (size, coord) in runs {
                assert_eq!(coord, axis.normalize(size), "{mode:?} row at {size}px");
            }
        }
    }

    #[test]
    fn optical_size_yields_to_the_theme_and_to_fonts_without_the_axis() {
        let font = optical_font();
        let axis = swash::FontRef::from_index(&font, 0).unwrap().variations().next().unwrap();
        let theme = |key: &str, value: &str| {
            let mut p = sized_program();
            p.values.insert(format!("--blyrics-{key}"), value.into());
            p.theme(10.)
        };
        let off = theme("font-optical-sizing", "none");
        assert!(axis_by_size(font.clone(), false, &off).iter().all(|run| run.1 == 0));
        let main = |theme: &Theme| axis_by_size(font.clone(), false, theme)[0];
        assert_eq!(main(&theme("font-variation-settings", "\"opsz\" 25")), (100., axis.normalize(25.)));
        for unusable in ["normal", "\"opsz\" large"] {
            assert_eq!(main(&theme("font-variation-settings", unusable)), (100., axis.normalize(100.)));
        }

        let plain = bundled_font();
        let auto = theme("font-optical-sizing", "auto");
        assert_eq!(axis_by_size(plain.clone(), false, &auto), axis_by_size(plain, false, &off));
    }

    // Exercise real font tables without shipping or depending on system fonts in CI.
    #[test]
    #[ignore = "set BRACCATO_TEST_FONTS to a path list of Latin and Arabic SFNT fonts"]
    fn mixed_runs_wrap_and_keep_logical_indices() {
        let paths = std::env::var_os("BRACCATO_TEST_FONTS").unwrap();
        let files = std::env::split_paths(&paths)
            .map(|p| {
                let data = std::fs::read(p).unwrap();
                if data.starts_with(b"wOF2") {
                    decode_web_font(&data).unwrap()
                } else {
                    data
                }
            })
            .collect();
        let mut engine = Typesetter::new(files).unwrap();
        engine.select_family("sans-serif");
        let shape = |width| Paragraph {
            text: "abc سنة 2024 hello",
            lang: "ar",
            width,
            size: 32.,
            weight: 500.,
            leading: 1.3,
            balance: false,
            word_spacing: 0.,
            spacing: 0.,
            align: Align::Left,
            families: "sans-serif",
            variations: "",
        };
        let (ink, height) = engine.shape(shape(700.));
        let resolved = engine.resolve(ink);
        let clusters = &resolved.atoms;
        assert!(clusters.windows(2).all(|p| p[0].start < p[1].start));
        assert!(clusters.windows(2).any(|p| p[0].rtl && p[1].rtl && p[0].x > p[1].x));
        let digits: Vec<_> = clusters
            .iter()
            .filter(|c| shape(700.).text[c.start..].starts_with(|ch: char| ch.is_ascii_digit()))
            .collect();
        assert_eq!(digits.len(), 4);
        assert!(digits.windows(2).all(|p| p[0].x < p[1].x));
        engine.paragraphs = 0;
        let (_, wrapped) = engine.shape(shape(100.));
        assert_eq!(engine.cache.len(), 1);
        assert!(wrapped.height > height.height);
    }
}
