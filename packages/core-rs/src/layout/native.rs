//! Shaping has no knowledge of timing. The lookup from logical UTF-8 ranges to
//! visual clusters happens after wrapping and bidi resolution, including RTL digits.
use super::*;
use parley::{
    Alignment, FontContext, FontData, FontFamily, FontWeight, LayoutContext, LineHeight, OverflowWrap, StyleProperty,
};
use std::sync::Arc;

#[cfg(not(feature = "full-dictionaries"))]
mod dictionary;

#[derive(Clone, Debug, PartialEq)]
pub struct Shape {
    pub font: FontData,
    pub size: f32,
    pub coords: Vec<i16>,
    pub glyphs: Vec<(u16, f32, f32)>,
    pub weight: f32,
    pub dynamic_weight: bool,
}

#[derive(Default)]
pub struct Typesetter {
    fonts: FontContext,
    pub(crate) prefer_catalog: bool,
    families: String,
    context: LayoutContext<()>,
    lines: Vec<Option<PendingLine>>,
    cache: Vec<CachedParagraph>,
    cursor: usize,
    text_bytes: usize,
    decorations: Option<Decorations>,
}

// Keep only the current song's first 512 paragraphs (up to 64 KiB of
// source). A viewport change only needs to break and align the runs again.
struct CachedParagraph {
    text: String,
    lang: String,
    families: String,
    metrics: [f32; 4],
    layout: parley::Layout<()>,
}

struct Paragraph<'a> {
    text: &'a str,
    lang: &'a str,
    width: f32,
    size: f32,
    weight: f32,
    leading: f32,
    spacing: f32,
    align: Align,
    families: &'a str,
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

// Read CSS once for a decorated song. The empty probes never contain lyrics
// or participate in line breaking. Parley computes all the text geometry.
struct Decorations {
    translation: Decoration,
    romanization: Decoration,
    fill: Rgba,
    solid: bool,
    radius: f32,
}

struct Decoration {
    size: f32,
    weight: f32,
    spacing: f32,
    leading: f32,
    families: String,
    color: Rgba,
    active: Option<Rgba>,
    margin: f32,
    inset: [f32; 4],
}

impl Decorations {
    fn read(container: &HtmlElement, theme: &Theme) -> Self {
        let doc = dom::doc_of(container);
        let line = element(&doc, "div", "blyrics--line brs-probe");
        dom::set_style(&line, "position", "absolute");
        dom::set_style(&line, "visibility", "hidden");
        let pill = element(&doc, "div", "blyrics--romanized blyrics-content-line");
        let translation = element(&doc, "div", "blyrics--translated blyrics-content-line");
        append(&line, &pill);
        append(&line, &translation);
        append(container, &line);
        let read = |el: &HtmlElement, roman: bool| {
            let css = dom::computed(el);
            let get = |name: &str| css.get_property_value(name).unwrap_or_default();
            let px = |name: &str| dom::px(&get(name));
            let size = px("font-size").clamp(1., 256.);
            let opacity = own_opacity(el);
            let fade = |[r, g, b, a]: Rgba| [r, g, b, a * opacity];
            let color = |name: &str| read_color(&doc, &get(name)).map(fade);
            Decoration {
                size,
                weight: get("font-weight").parse().unwrap_or(600.),
                spacing: px("letter-spacing"),
                leading: px("line-height") / size,
                families: get("font-family"),
                color: fade(parse_color(&doc, &get("color"))),
                active: if roman { color("--blyrics-romanized-active-color") } else { None }
                    .or_else(|| color("--blyrics-translated-active-color")),
                margin: px("margin-top"),
                inset: ["left", "top", "right", "bottom"]
                    .map(|edge| px(&format!("padding-{edge}")) + px(&format!("border-{edge}-width"))),
            }
        };
        let (fill, solid) = romanization_fill(&pill, theme);
        let styles = Self {
            translation: read(&translation, false),
            romanization: read(&pill, true),
            fill,
            solid,
            radius: dom::px(&dom::computed_value(&pill, "border-top-left-radius")),
        };
        line.remove();
        styles
    }
}

struct RowMetrics {
    height: f32,
    width: f32,
    baseline: f32,
}

enum RowInk {
    Cached(usize),
    Uncached(Vec<Cluster>),
}

struct Cluster {
    start: usize,
    // Logical offsets and advances of additional graphemes in a ligature.
    continuations: Vec<(usize, f32)>,
    advance: f32,
    x: f32,
    baseline: f32,
    rtl: bool,
    shape: Shape,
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

impl Typesetter {
    pub fn new(files: Vec<Vec<u8>>) -> Option<Self> {
        let mut engine = Self::default();
        let mut families = Vec::new();
        for bytes in files {
            let collection = &mut engine.fonts.collection;
            let registered = collection.register_fonts(parley::fontique::Blob::new(Arc::new(bytes)), None);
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
        self.cursor = 0;
        self.text_bytes = 0;
    }

    fn shape(&mut self, p: Paragraph<'_>) -> Option<(RowInk, RowMetrics)> {
        let metrics = [p.size, p.weight, p.leading, p.spacing];
        let index = self.cursor;
        self.text_bytes = self.text_bytes.saturating_add(p.text.len());
        let cacheable = index < 512 && self.text_bytes <= 65536;
        let hit = cacheable
            && self.cache.get(index).is_some_and(|entry| {
                entry.metrics == metrics && entry.text == p.text && entry.lang == p.lang && entry.families == p.families
            });
        let mut fresh;
        let layout = if hit {
            &mut self.cache[index].layout
        } else {
            fresh = {
                // A CSS @font-face alias need not match the embedded family
                // name. For a selected theme face the host orders its subsets
                // first, ahead of any explicitly named packaged fallback.
                let families = if self.prefer_catalog {
                    self.families.clone()
                } else {
                    format!("{},{}", p.families, self.families)
                };
                let mut b = self.context.ranged_builder(&mut self.fonts, p.text, 1., true);
                #[cfg(not(feature = "full-dictionaries"))]
                if p.text.chars().any(|c| matches!(c, 'ก'..='๛')) {
                    b.set_dictionary_provider(Some(&dictionary::Thai));
                }
                b.push_default(FontFamily::Source(families.into()));
                b.push_default(StyleProperty::FontSize(p.size));
                b.push_default(StyleProperty::FontWeight(FontWeight::new(p.weight)));
                b.push_default(StyleProperty::LineHeight(if p.leading > 0. {
                    LineHeight::FontSizeRelative(p.leading)
                } else {
                    LineHeight::NORMAL
                }));
                b.push_default(StyleProperty::LetterSpacing(p.spacing));
                b.push_default(StyleProperty::OverflowWrap(OverflowWrap::Anywhere));
                b.push_default(StyleProperty::Locale(p.lang.parse().ok()));
                b.build(p.text)
            };
            if cacheable {
                let entry = CachedParagraph {
                    text: p.text.into(),
                    lang: p.lang.into(),
                    families: p.families.into(),
                    metrics,
                    layout: fresh,
                };
                if index == self.cache.len() {
                    self.cache.push(entry);
                } else {
                    self.cache[index] = entry;
                }
                &mut self.cache[index].layout
            } else {
                &mut fresh
            }
        };
        self.cursor += usize::from(cacheable);
        layout.set_alignment(
            match p.align {
                Align::Left => Alignment::Left,
                Align::Right => Alignment::Right,
                Align::Center => Alignment::Center,
            },
            Default::default(),
        );
        layout.break_all_lines(Some(p.width.max(1.)));
        if !hit && !p.text.trim().is_empty() {
            let mut covered = false;
            for line in layout.lines() {
                for run in line.runs() {
                    for cluster in run.clusters() {
                        for glyph in cluster.glyphs() {
                            if glyph.id == 0 && !p.text[cluster.text_range()].trim().is_empty() {
                                return None;
                            }
                            covered |= glyph.id != 0;
                        }
                    }
                }
            }
            if !covered {
                return None;
            }
        }
        let ink =
            if cacheable { RowInk::Cached(index) } else { RowInk::Uncached(Self::clusters(layout, p.text, p.weight)) };
        Some((
            ink,
            RowMetrics {
                height: layout.height(),
                width: layout.width(),
                baseline: layout.first_baseline().unwrap_or(0.),
            },
        ))
    }

    fn resolve(&self, ink: RowInk) -> Vec<Cluster> {
        match ink {
            RowInk::Cached(index) => {
                let entry = &self.cache[index];
                Self::clusters(&entry.layout, &entry.text, entry.metrics[1])
            }
            RowInk::Uncached(clusters) => clusters,
        }
    }

    fn clusters(layout: &parley::Layout<()>, text: &str, weight: f32) -> Vec<Cluster> {
        let mut result = Vec::new();
        for line in layout.lines() {
            let metrics = line.metrics();
            let mut x = metrics.inline_min_coord + metrics.offset;
            for run in line.runs() {
                let coords = run.normalized_coords().iter().map(|c| c.to_bits()).collect::<Vec<_>>();
                // A ligature is one outline, even when multiple graphemes share it.
                // Gather its advance in logical order before placing it visually.
                let mut atoms: Vec<Cluster> = Vec::new();
                for c in run.clusters() {
                    if c.is_ligature_continuation() {
                        if let Some(prev) = atoms.last_mut() {
                            prev.continuations.push((c.text_range().start, prev.advance));
                            prev.advance += c.advance();
                        }
                        continue;
                    }
                    let mut pen = 0.;
                    let mut glyphs = Vec::new();
                    for g in c.glyphs() {
                        glyphs.push((g.id as u16, pen + g.x, g.y));
                        pen += g.advance;
                    }
                    atoms.push(Cluster {
                        start: c.text_range().start,
                        continuations: Vec::new(),
                        advance: c.advance(),
                        x: 0.,
                        baseline: metrics.baseline,
                        rtl: c.is_rtl(),
                        shape: Shape {
                            font: run.font().clone(),
                            size: run.font_size(),
                            coords: coords.clone(),
                            glyphs,
                            weight,
                            dynamic_weight: false,
                        },
                    });
                }
                if run.is_rtl() {
                    atoms.reverse();
                }
                for mut atom in atoms {
                    atom.x = x;
                    x += atom.advance;
                    if !atom.shape.glyphs.is_empty() && !text[atom.start..].starts_with(char::is_whitespace) {
                        result.push(atom);
                    }
                }
            }
        }
        // Slot order is logical, so stagger, swipe progress and timestamps do
        // not reverse when the line is right-to-left or wraps.
        result.sort_by_key(|c| c.start);
        result
    }

    pub fn measure(&mut self, dom: &LayoutDom, song: &Song, theme: &Theme, root_px: f32) -> Option<Measured> {
        let container = &dom.container;
        let css = crate::dom::computed(container);
        let px = |name| crate::dom::px(&css.get_property_value(name).unwrap_or_default());
        let left = px("padding-left");
        let width = (container.client_width() as f32 - left - px("padding-right")).max(1.);
        let mut y = px("padding-top");
        let mut lines = Vec::with_capacity(song.lines.len());
        self.lines.clear();
        self.cursor = 0;
        self.text_bytes = 0;
        let decorations = song
            .lines
            .iter()
            .any(|l| {
                l.romanization.is_some()
                    || l.translation.is_some()
                    || l.rows.iter().any(|r| r.kind == RowKind::Romanization)
            })
            .then(|| Decorations::read(container, theme));
        for (i, line) in song.lines.iter().enumerate() {
            let el = &dom.lines[i].element;
            let pending = self.line(line, el, left, y, width, root_px, theme, decorations.as_ref())?;
            lines.push(pending.geometry);
            y += pending.geometry.height;
            self.lines.push(Some(pending));
        }
        self.decorations = decorations;
        self.cache.truncate(self.cursor);
        // A line shell exposes text and a click target. Its geometry is an output
        // only. Batch the writes after reading all style inputs.
        for (shell, geom) in dom.lines.iter().zip(&lines) {
            let _ =
                shell.element.style().set_property_with_priority("height", &format!("{}px", geom.height), "important");
        }
        let origin = container.get_bounding_client_rect();
        let credits = dom
            .credits
            .as_ref()
            .map(|p| measure_credits(&dom.range, p, (origin.left() as f32, origin.top() as f32), root_px));
        Some(Measured {
            lines,
            credits,
            content_height: origin.height() as f32,
            root_px,
            hover_shadows: false,
            color: [1.; 4],
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn line(
        &mut self,
        line: &Line,
        el: &HtmlElement,
        left: f32,
        top: f32,
        width: f32,
        root: f32,
        theme: &Theme,
        decorations: Option<&Decorations>,
    ) -> Option<PendingLine> {
        let css = dom::computed(el);
        let get = |name| css.get_property_value(name).unwrap_or_default();
        let size = dom::px(&get("font-size")).clamp(1., 256.);
        let leading = dom::px(&get("line-height")) / size;
        let leading = if leading > 0. { leading } else { 1.33 };
        let weight = get("font-weight").parse().unwrap_or(700.);
        let families = get("font-family");
        let pad = theme::length_px(get("--blyrics-padding").trim(), size, root).max(0.);
        let mut y = if pad == 0. && get("--blyrics-padding").is_empty() { root * 2. } else { pad };
        let bottom = y;
        let inset = size * 0.25;
        let align = computed_align(el, line.rtl);
        let mut geometry = LineGeometry {
            top,
            left,
            width,
            height: 0.,
            scroll_height: None,
            font_px: size,
            origin_x: match align {
                Align::Left => 0.,
                Align::Center => width / 2.,
                Align::Right => width,
            },
        };
        let mut slots = Vec::new();
        if line.instrumental {
            let rect = Rect {
                x: match align {
                    Align::Left => inset - size / 6.,
                    Align::Right => width - size - inset + size / 6.,
                    Align::Center => (width - size) / 2.,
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
                glyphs: vec![Glyph { rect, letter: None, sweep: Default::default() }],
                placement: Default::default(),
                color: false,
            });
            y += size * leading.max(1.);
        }
        let mut rows = Vec::new();
        if let Some(icon) = &line.icon {
            rows.push((icon.as_str(), line.lang.as_str(), Owner::Icon, None, RowKind::Main));
        }
        for (index, row) in line.rows.iter().enumerate() {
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
        let spacing = dom::px(&get("letter-spacing"));
        for (text, lang, owner, row, kind) in rows {
            let background = matches!(kind, RowKind::Background(_));
            let decoration = match (kind, owner) {
                (RowKind::Romanization, _) => Some(&decorations?.romanization),
                (_, Owner::Translation) => Some(&decorations?.translation),
                _ => None,
            };
            let mut x = inset;
            let mut em = size;
            let mut paragraph = Paragraph {
                text,
                lang,
                size,
                weight,
                width: width - inset * 2.,
                leading,
                spacing,
                align,
                families: &families,
            };
            let mut bottom_inset = 0.;
            if let Some(d) = decoration {
                let [l, t, r, b] = d.inset;
                y += d.margin + t;
                x += l;
                bottom_inset = b;
                em = d.size;
                paragraph.size = em;
                paragraph.weight = d.weight;
                paragraph.width -= l + r;
                paragraph.leading = d.leading;
                paragraph.spacing = d.spacing;
                paragraph.families = &d.families;
            } else if background {
                // The smaller inline backing vocal sits on the parent line's baseline.
                y += size * 0.1;
                em = size * 0.75;
                paragraph.size = em;
                paragraph.weight = 500.;
                paragraph.leading = size * leading / em;
            }
            let available = paragraph.width;
            let (ink, metrics) = self.shape(paragraph)?;
            if kind == RowKind::Romanization {
                let d = decorations?;
                let [l, t, r, b] = d.romanization.inset;
                let space = (available - metrics.width).max(0.);
                let offset = match align {
                    Align::Left => 0.,
                    Align::Right => space,
                    Align::Center => space / 2.,
                };
                let rect = Rect { x: inset + offset, y: y - t, w: metrics.width + l + r, h: metrics.height + t + b };
                if d.fill[3] > 0. {
                    slots.push(Slot {
                        ink: Ink::Pill { radius: d.radius, solid: d.solid },
                        owner: Owner::Pill,
                        rect,
                        margin: 1.,
                        halo: false,
                        glyphs: vec![Glyph { rect, letter: None, sweep: SweepMap::default() }],
                        placement: Placement::default(),
                        color: false,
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
            pending.push(PendingRow { ink, row, owner, x, y: y + baseline_shift, em });
            y += metrics.height + bottom_inset;
        }
        geometry.height = (y + bottom).max(size);
        geometry.scroll_height = Some(geometry.height);
        Some(PendingLine { geometry, slots, rows: pending })
    }

    /// Only materialize glyphs and sweep cells for the visible window and prefetch
    /// margin. The cached shaping pass already resolved every row's height.
    pub fn take_line(
        &mut self,
        index: usize,
        line: &Line,
        theme: &Theme,
        el: &HtmlElement,
        root: f32,
    ) -> Option<LineLayout> {
        let PendingLine { geometry, slots, rows } = self.lines.get_mut(index)?.take()?;
        // CSS colours and effects do not affect line breaks or scroll height.
        // Read them only as a line enters the render window.
        let size = geometry.font_px;
        let css = dom::computed(el);
        let get = |name| css.get_property_value(name).unwrap_or_default();
        let doc = dom::doc_of(el);
        let active = parse_color(&doc, &get("text-decoration-color"));
        let inactive = parse_color(&doc, &get("color"));
        let glow = parse_color(&doc, &get("caret-color"));
        let past_opacity = theme::fraction(&get("--blyrics-word-past-opacity")).unwrap_or(1.);
        let rest = Motion::parse(&get("--blyrics-word-rest-transform"));
        let dec = self.decorations.as_ref();
        let mut layout = LineLayout {
            stages: theme.weight_stages,
            exact_weights: Vec::new(),
            timings: Vec::new(),
            flow: Vec::new(),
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
                    cluster_start: 0,
                    cluster_count: 0,
                    atomic: false,
                    past_opacity,
                    rest
                };
                line.parts.len()
            ],
            groups: vec![Rect::default(); line.groups.len()],
            slots,
            inactive,
            active,
            static_color: dec.map_or(active, |d| d.translation.color),
            romanization_color: dec.map_or(active, |d| d.romanization.color),
            static_active: dec.and_then(|d| d.translation.active),
            romanization_active: dec.and_then(|d| d.romanization.active),
            pill_color: dec.map_or([0.; 4], |d| d.fill),
            static_em: dec.map_or(size, |d| {
                if line.translation.is_some() {
                    d.translation.size
                } else {
                    d.romanization.size
                }
            }),
            line_box: line_box_style(el, size, root),
            hover_shadows: false,
            state_shadows: false,
        };

        let dynamic_weight = theme.dynamic_weight()
            || line.parts.iter().any(|p| p.expression.as_ref().is_some_and(|e| e.0.contains_key("intensity")));
        for PendingRow { ink, row, owner, x: inset, y, em } in rows {
            let clusters = self.resolve(ink);
            let mut ranges = vec![];
            if let Some(row) = row.map(|i| &line.rows[i]) {
                let mut start = 0;
                for (g, &index) in row.groups.iter().enumerate() {
                    start += usize::from(row.spaced_before[g]);
                    for &i in &line.groups[index].parts {
                        start += line.parts[i].text.len();
                        ranges.push((start, i));
                    }
                }
            }
            // A ligature may cover several timed spans. Split its coverage at
            // caret advances, retaining a common glyph origin for every piece.
            let mut advances = vec![0.; line.parts.len()];
            let mut progress = vec![0.; line.parts.len()];
            let part_for = |offset| ranges.get(ranges.partition_point(|(end, _)| *end <= offset)).map(|p| p.1);
            let pieces = |start: usize,
                          advance: f32,
                          continuations: &[(usize, f32)],
                          visit: &mut dyn FnMut(Option<usize>, f32, f32, bool)| {
                let mut part = part_for(start);
                let mut from = 0.;
                for &(offset, at) in continuations {
                    let next = part_for(offset);
                    if next != part {
                        visit(part, from, at, false);
                        part = next;
                        from = at;
                    }
                }
                visit(part, from, advance, true);
            };
            for c in &clusters {
                pieces(c.start, c.advance, &c.continuations, &mut |part, from, to, _| {
                    if let Some(i) = part {
                        advances[i] += to - from;
                    }
                });
            }
            for c in clusters {
                let x = c.x + inset;
                let baseline = c.baseline + y;
                let mut source = c.shape;
                source.dynamic_weight = dynamic_weight && row.is_some();
                let weight = source.weight;
                let mut shape = Some(source);
                pieces(c.start, c.advance, &c.continuations, &mut |part, from, to, last| {
                    let (left, right) = if c.rtl { (c.advance - to, c.advance - from) } else { (from, to) };
                    let cell = Rect { x: x + left, y: baseline - em, w: right - left, h: em * 1.35 };
                    let mut sweep = SweepMap::default();
                    let mut letter = None;
                    let mut slot_owner = owner;
                    if let Some(i) = part {
                        let part = &line.parts[i];
                        let ps = &mut layout.parts[i];
                        ps.em = em;
                        ps.weight = weight;
                        ps.bounds = Some(ps.bounds.map_or(cell, |b| b.union(&cell)));
                        if (!theme.animations.letter.is_empty() && part.can_split)
                            || (theme.pulse.letter && !line.groups[part.group].joining)
                        {
                            letter = Some(ps.letters);
                            ps.letters = ps.letters.saturating_add(1);
                        }
                        let total = advances[i].max(0.001);
                        sweep = SweepMap {
                            x0: cell.x,
                            x1: cell.right(),
                            a: progress[i] / total,
                            w: cell.w / total,
                            rtl: c.rtl,
                        };
                        progress[i] += cell.w;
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
                    let mut slot = Slot {
                        ink: Ink::Native(
                            if last { shape.take().unwrap() } else { shape.as_ref().unwrap().clone() },
                            x,
                            baseline,
                        ),
                        owner: slot_owner,
                        rect,
                        margin: 1.,
                        halo: theme.animate_glow,
                        glyphs: vec![Glyph { rect: glyph_rect, letter, sweep }],
                        placement: Default::default(),
                        color: false,
                    };
                    if letter.is_some() || !layout.slots.last_mut().is_some_and(|prev| join(prev, &mut slot)) {
                        layout.slots.push(slot);
                    }
                });
            }
        }
        layout.finish_parts(line, theme);
        Some(layout)
    }
}

/// Adjacent clusters with a common animation and a continuous sweep can
/// share one texture slot, one quad and one glow. Never join across a wrap,
/// bidi boundary, font change or the clipped pieces of a timed ligature.
fn join(prev: &mut Slot, next: &mut Slot) -> bool {
    if prev.owner != next.owner {
        return false;
    }
    let (Ink::Native(a, x, y), Ink::Native(b, bx, by)) = (&mut prev.ink, &mut next.ink) else { return false };
    if y != by || a.font != b.font || a.coords != b.coords || a.size != b.size || a.weight != b.weight {
        return false;
    }
    let glyph = &mut prev.glyphs[0];
    let other = &next.glyphs[0];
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
    a.glyphs.extend(b.glyphs.drain(..).map(|(id, dx, dy)| (id, (*bx - *x) + dx, dy)));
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
        let shape = |width| Paragraph {
            text: "abc سنة 2024 hello",
            lang: "ar",
            width,
            size: 32.,
            weight: 500.,
            leading: 1.3,
            spacing: 0.,
            align: Align::Left,
            families: "sans-serif",
        };
        let (ink, height) = engine.shape(shape(700.)).unwrap();
        let clusters = engine.resolve(ink);
        assert!(clusters.windows(2).all(|p| p[0].start < p[1].start));
        assert!(clusters.windows(2).any(|p| p[0].rtl && p[1].rtl && p[0].x > p[1].x));
        let digits: Vec<_> = clusters
            .iter()
            .filter(|c| shape(700.).text[c.start..].starts_with(|ch: char| ch.is_ascii_digit()))
            .collect();
        assert_eq!(digits.len(), 4);
        assert!(digits.windows(2).all(|p| p[0].x < p[1].x));
        engine.cursor = 0;
        let (_, wrapped) = engine.shape(shape(100.)).unwrap();
        assert_eq!(engine.cache.len(), 1);
        assert!(wrapped.height > height.height);
    }
}
