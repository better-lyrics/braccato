//! Browser-independent line geometry, shaped glyphs and animation slots.
use crate::song::{Align, Line, RowKind, Song};
use crate::theme::{Highlight, InstrumentalIcon, Motion, Theme};
#[cfg(target_arch = "wasm32")]
pub use crate::transcript::*;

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
}

#[derive(Clone, Debug, PartialEq)]
pub enum Ink {
    Native(native::Shape, f32, f32),
    /// Procedural progress ring. Only its layout bounds are needed.
    Ring,
    /// The instrumental note, drawn from its SVG path.
    Note,
    /// Three dots in the note's place (`--blyrics-instrumental-icon: dots`), filling the rect.
    Dots {
        radius: f32,
        spacing: f32,
    },
    /// The romanization's rounded background: a solid fill in the colour a theme set, or else
    /// the default's faint fill and border.
    Pill {
        radius: f32,
        solid: bool,
    },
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
    pub grapheme: u32,
    pub sweep: SweepMap,
}

/// Where a slot's pixels live in its line's texture. Filled in by the rasterizer.
#[derive(Clone, Copy, Debug, Default)]
pub struct Placement {
    /// Texture pixel that holds the slot's origin (`origin` below).
    pub tex: (f32, f32),
    /// Vertical distance in atlas pixels between sampled weight triples.
    pub weight_stride: f32,
    pub has_weight_axis: bool,
    /// The slot's origin in line device pixels, a whole number so texels land on device pixels.
    pub origin: (f32, f32),
    /// Tight native mask bounds. Glyph geometry stays intact for letter pivots and timing.
    pub crop: Option<Rect>,
    /// Reserved mask cell and the exact weight currently rasterized in it.
    pub cell: (u32, u32),
    pub mask_weight: f32,
    /// Normalized weight actually used for this mask, after the font's axis mapping.
    pub mask_coord: Option<i16>,
    /// Single exact outline and quarter-pixel phase currently in this cell.
    pub mask_stamp: u64,
}

#[derive(Clone, Debug)]
pub struct Slot {
    pub ink: Ink,
    pub owner: Owner,
    /// The slot's raster bounds in line coordinates. The painted region can be narrower for split ligatures.
    pub rect: Rect,
    /// Room kept around `rect` in the texture for overhanging glyphs and the glow.
    pub margin: f32,
    pub halo: bool,
    /// One painted region, even when shaping produced several font glyphs.
    pub glyph: Glyph,
    pub placement: Placement,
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
    pub decoration_heights: [f32; 2],
    pub scroll_height: Option<f32>,
    pub stage_span: Option<[f32; 2]>,
    pub left: f32,
    pub width: f32,
    /// The scale origin's x, in line coordinates.
    pub origin_x: f32,
    pub font_px: f32,
}

#[derive(Clone, Debug)]
pub struct LineLayout {
    pub(crate) paint_state: Option<Box<crate::paint::PaintState>>,
    pub(crate) stages: crate::weights::Stages,
    /// Last rendered weights in timed glyph order, only in exact mode.
    pub(crate) exact_weights: Vec<f32>,
    pub(crate) motion_end_s: f32,
    /// When the line moves while it is sung.
    pub(crate) schedule: crate::paint::Schedule,
    pub(crate) history: crate::animation::History,
    pub(crate) timings: Vec<crate::animation::Timing>,
    /// Fixed part values share the theme they were evaluated against.
    pub(crate) effects: Vec<(std::sync::Arc<Theme>, Highlight)>,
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
    pub squircle: bool,
    pub border_px: f32,
    pub radius: f32,
}

/// The clear space around a slot that is drawn blurred (a glow, the note's fill), in CSS pixels: the
/// coarsest mip level the blur reads is 8 texels, at most 8 CSS pixels at a pixel ratio of 1.
const HALO_MARGIN: f32 = 8.0;

impl Slot {
    pub(crate) fn weighted(&self) -> bool {
        match &self.ink {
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
    }
}

impl LineLayout {
    /// Prepares what goes by the words' lengths, which change with where one starts. `theme` is the
    /// line's own.
    pub(crate) fn retime(&mut self, line: &Line, theme: &Theme) {
        if theme.numeric.part.iter().any(|field| field.fixed()) {
            let base = std::sync::Arc::new(theme.clone());
            let defaults = theme.highlight();
            self.effects = (0..line.parts.len())
                .map(|i| {
                    let mut inputs = crate::formula::Inputs { line_ms: line.duration_s * 1000., ..Default::default() };
                    crate::paint::part_durations(line, i, &mut inputs);
                    (base.clone(), theme.numeric.for_part(defaults, &inputs, true))
                })
                .collect();
        }
        self.timings = crate::paint::prepare_timings(line, self, theme).unwrap_or_default();
        self.flow = crate::paint::flow::cells(line, self, theme);
        self.time_motions(line, theme);
    }

    /// Keep any fixed values and their base together, even if the line has live overrides.
    pub(crate) fn part_theme(&self, index: usize) -> Option<(&Theme, &Highlight)> {
        self.effects.get(index).map(|(base, value)| (base.as_ref(), value))
    }

    pub(crate) fn highlight<'a>(&'a self, index: usize, default: &'a Highlight) -> &'a Highlight {
        self.part_theme(index).map_or(default, |(_, value)| value)
    }

    /// Works out when the line moves, from where `line` now has its words.
    pub(crate) fn time_motions(&mut self, line: &Line, theme: &Theme) {
        self.motion_end_s = crate::paint::motion_end(line, self, theme);
        self.schedule = crate::paint::schedule(line, self, theme);
    }

    pub(crate) fn finishing(&self, line: &Line, lyric: f32) -> bool {
        lyric < self.motion_end_s && lyric >= line.end_s()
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
}
