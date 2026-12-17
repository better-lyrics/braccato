//! Browser-independent line geometry, shaped glyphs and animation slots.
use crate::song::{Align, Line, RowKind, Song};
use crate::theme::{InstrumentalIcon, Motion, TextShadow, Theme};
#[cfg(target_arch = "wasm32")]
pub use crate::transcript::*;
use std::rc::Rc;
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
    /// The text-shadows of the runs, in their own colours, without the text: drawn under the text
    /// slot that follows it, which has the same owner and rect, in the line states it is set for.
    Shadow((), Rc<[TextShadow]>, ShadowStates),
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
    pub decoration_heights: [f32; 2],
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
}
#[cfg(test)]
mod tests {
    use super::*;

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
