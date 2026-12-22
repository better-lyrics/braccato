//! What every line looks like at a given moment, as quads.
//!
//! Everything here is a pure function of the lyric time, the wall clock and a line's phase, so a
//! frame can be drawn for any moment without replaying what came before. That is also what makes a
//! seek land in the right pose with no catching up.
//!
//! A word is drawn as one quad per piece (a letter, or the whole word), which mixes its inactive and
//! lit colours across a ramp that is the sweep's edge. Under it, while the word is held, one quad
//! draws its glow: a drop shadow of the lit text whose radius shrinks to nothing, as the DOM renderer
//! drew it before the halos were split out.

mod effects;
pub(crate) use effects::PaintState;
pub(crate) mod flow;
use crate::animation::Property as Fx;

use crate::animation::{Clock, Pose, Timing};
use crate::easing::Easing;
use crate::formula::{Inputs, LetterInputs};
use crate::gpu::Quad;
use crate::layout::{Glyph, Ink, LineLayout, Owner, PartStyle, Rect, Rgba, Slot};
use crate::model::SyncType;
use crate::song::{Line, Part, RowKind};
use crate::theme::{Motion, Theme};

/// Where a line is in its life.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub enum Phase {
    /// Drawn in the inactive colour at rest.
    #[default]
    Idle,
    /// Being sung, or about to be: everything follows the lyric clock.
    Live,
    /// Its time is over: the lit words fade out and the line shrinks back, on the wall clock.
    Exiting { since_ms: f64, lyric_s: f32 },
}

/// The moment being drawn.
#[derive(Clone, Copy, Debug)]
pub struct Moment {
    pub empty_elapsed: Option<f32>,
    pub frame: crate::formula::FrameInputs,
    pub distance: f32,
    /// Lyric time, seconds.
    pub lyric: f32,
    /// Wall clock, milliseconds.
    pub now_ms: f64,
    pub sync: SyncType,
    /// Wall-clock fade of the travelling wave on pause and resume.
    pub ring_motion: f32,
}

/// Where a line sits on the canvas this frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placement {
    /// The line box's top-left on the canvas, CSS pixels, before scaling.
    pub x: f32,
    pub y: f32,
    pub dpr: f32,
    /// Opacity applied to the whole line.
    pub opacity: f32,
    /// How far the decorations' entry has run, 0 to 1.
    pub translation_entry: f32,
    pub romanization_entry: f32,
    /// Where an existing translation is sliding from within its line.
    pub translation_dy: f32,
    /// The scale the pointer draws the line toward, and how far, 0 to 1.
    pub hover_scale: (f32, f32),
    /// The inactive colour the pointer draws the line's words toward, and how far, 0 to 1.
    pub hover_color: Option<(Rgba, f32)>,
    /// How far the line has eased to its hover look, 0 to 1.
    pub plate_progress: f32,
    pub hovered: f32,
    pub shadow_hover: f32,
    pub hide_shadow: bool,
    pub browsing_sung: bool,
    pub held_pulse: Option<f32>,
    /// The line's `saturate()` and `brightness()`, 1 for none.
    pub tint: Option<Tint>,
    pub saturate: f32,
    pub brightness: f32,
    pub hdr: bool,
    /// The scale the line rests at when it is not being sung: the theme's `--blyrics-scale`, or what
    /// its `--blyrics-line-scale` lists give the line this frame.
    pub rest_scale: f32,
    pub scale_x: f32,
    /// Distance-driven font weight and how strongly to apply it.
    pub weight: Option<(f32, f32)>,
    /// Whether a line at its rest scale is rounded to whole device pixels here. Scrolled lines are
    /// not: the view keeps their rest positions on whole pixels and moves them from one to another,
    /// so they never jump to the grid as a glide starts or ends.
    pub snap: bool,
}

/// How long the exit takes, after which the line is idle again.
pub fn exit_ms(theme: &Theme) -> f64 {
    let fade = if theme.animate_fade { theme.fade_out_s } else { 0.001 };
    (fade.max(theme.scale_duration_s) * 1000.0) as f64
}

fn icon_share(line: &Line, phase: Phase, moment: Moment, theme: &Theme) -> f32 {
    if theme.reduced_motion {
        return f32::from(phase == Phase::Live && moment.lyric >= line.start_s);
    }
    let Some(duration) = theme.icon_fade else { return active_share(line, phase, moment, theme) };
    let enter = |t: f32| {
        theme.icon_ease.at(((t - line.start_s - theme.icon_enter_delay) / duration).clamp(0., 1.)).clamp(0., 1.)
    };
    match phase {
        Phase::Idle => 0.,
        Phase::Live => enter(moment.lyric),
        Phase::Exiting { since_ms, lyric_s } => {
            let t = ((moment.now_ms - since_ms) * 0.001) as f32 - theme.icon_exit_delay;
            enter(lyric_s) * (1. - theme.icon_ease.at((t / duration).clamp(0., 1.)).clamp(0., 1.))
        }
    }
}

pub fn line_exit_ms(theme: &Theme, line: &Line) -> f64 {
    let mut normal = exit_ms(theme);
    if !theme.reduced_motion
        && (!theme.typography.active_shadows.is_empty() || !theme.typography.hot_shadows.is_empty())
    {
        normal = normal.max(f64::from(theme.shadow_duration) * 1000.);
    }
    if (line.instrumental || line.blank) && !theme.reduced_motion {
        if let Some(duration) = theme.icon_fade {
            return normal.max(f64::from(duration + theme.icon_exit_delay) * 1000.);
        }
    }
    normal
}

fn premultiply(color: Rgba, alpha: f32) -> [f32; 4] {
    let a = color[3] * alpha;
    [color[0] * a, color[1] * a, color[2] * a, a]
}

fn mix(a: Rgba, b: Rgba, t: f32) -> Rgba {
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t, a[3] + (b[3] - a[3]) * t]
}

/// A uniform scale and translation about a point, applied to rects.
#[derive(Clone, Copy, Debug)]
struct Affine {
    sx: f32,
    sy: f32,
    tx: f32,
    ty: f32,
}

impl Affine {
    /// `motion` about `centre`, with em lengths resolved against `em`.
    fn about(centre: (f32, f32), motion: Motion, em: f32) -> Affine {
        let (dx, dy) = motion.offset_px(em);
        Affine {
            sx: motion.sx,
            sy: motion.sy,
            tx: centre.0 * (1.0 - motion.sx) + dx,
            ty: centre.1 * (1.0 - motion.sy) + dy,
        }
    }

    fn scale_about(centre: (f32, f32), scale: f32) -> Affine {
        Affine { sx: scale, sy: scale, tx: centre.0 * (1.0 - scale), ty: centre.1 * (1.0 - scale) }
    }

    /// `self` after `inner`.
    fn then(self, inner: Affine) -> Affine {
        Affine {
            sx: self.sx * inner.sx,
            sy: self.sy * inner.sy,
            tx: self.sx * inner.tx + self.tx,
            ty: self.sy * inner.ty + self.ty,
        }
    }

    fn rect(&self, r: Rect) -> Rect {
        Rect { x: r.x * self.sx + self.tx, y: r.y * self.sy + self.ty, w: r.w * self.sx, h: r.h * self.sy }
    }
}

fn centre(r: &Rect) -> (f32, f32) {
    (r.x + r.w / 2.0, r.y + r.h / 2.0)
}

/// The line's scale this moment, easing between `rest` and the active scale as it is sung.
pub fn line_scale(line: &Line, phase: Phase, moment: Moment, theme: &Theme, rest: f32) -> f32 {
    if !theme.animate_line_scale {
        return theme.rest_scale;
    }
    let duration = theme.scale_duration_s.max(0.001);
    match phase {
        Phase::Idle => rest,
        Phase::Live => {
            let t = (moment.lyric - line.start_s) / duration;
            if t < 0.0 {
                rest
            } else {
                rest + (theme.active_scale - rest) * theme.enter_easing.at(t)
            }
        }
        // At rest once the exit is done: the DOM renderer's exit did not hold its last value.
        Phase::Exiting { since_ms, .. } => {
            let t = ((moment.now_ms - since_ms) / 1000.0) as f32 / duration;
            if t >= 1.0 {
                return rest;
            }
            theme.active_scale + (rest - theme.active_scale) * theme.exit_easing.at(t)
        }
    }
}

/// How far the line has eased into being sung, 0 to 1, on its scale transition's timing.
fn active_share(line: &Line, phase: Phase, moment: Moment, theme: &Theme) -> f32 {
    let duration = theme.scale_duration_s.max(0.001);
    let share = match phase {
        Phase::Idle => 0.0,
        Phase::Live => {
            let t = (moment.lyric - line.start_s) / duration;
            if t < 0.0 {
                0.0
            } else {
                theme.enter_easing.at(t)
            }
        }
        Phase::Exiting { since_ms, .. } => {
            let t = ((moment.now_ms - since_ms) / 1000.0) as f32 / duration;
            if t >= 1.0 {
                return 0.0;
            }
            1.0 - theme.exit_easing.at(t)
        }
    };
    share.clamp(0.0, 1.0)
}

/// The box behind the line, under everything else of it, when it has one this moment.
/// `active` is how far the line has eased into being sung.
#[allow(clippy::too_many_arguments)]
fn push_line_box(
    (paint, hover_ink): (Option<&crate::animation::Paint>, Option<&crate::animation::Paint>),
    under: &mut Vec<Quad>,
    layout: &LineLayout,
    affine: Affine,
    placement: &Placement,
    theme: &Theme,
    active: f32,
    line: &Line,
) {
    let mut line_box = layout.line_box;
    if let Some(p) = paint {
        if let Some(c) = p.color(Fx::Background) {
            line_box.fill = c;
            line_box.active_fill = None;
        }
        if let Some(c) = p.color(Fx::Border) {
            line_box.border = c;
            line_box.active_border = None;
        }
        line_box.border_px = p.number(Fx::BorderWidth, line_box.border_px).max(0.);
        line_box.radius = p.number(Fx::RadiusBox, line_box.radius).max(0.);
    }
    if let (true, Some(border)) = (placement.browsing_sung, theme.browsing_active_border) {
        line_box.border = border;
        line_box.active_border = None;
    }
    let mut hover = theme.line_hover;
    if let Some(p) = hover_ink {
        hover.bg = p.color(Fx::Background).or(hover.bg);
        hover.border = p.color(Fx::Border).or(hover.border);
        line_box.border_px = p.number(Fx::BorderWidth, line_box.border_px).max(0.);
        line_box.radius = p.number(Fx::RadiusBox, line_box.radius).max(0.);
    }
    let paint = hover_ink.or(paint);
    if line_box.fill[3] <= 0.0
        && line_box.border[3] <= 0.0
        && (placement.hovered <= 0.0 || (hover.bg, hover.border) == (None, None))
        && (active <= 0.0 || (line_box.active_fill, line_box.active_border) == (None, None))
    {
        return;
    }
    // The line's own box, eased to its sung look, and that to its hovered look.
    let toward = |from: Rgba, to: Option<Rgba>, share: f32| match to {
        Some(to) if share > 0.0 => {
            let to = premultiply(filtered(to, placement), 1.0);
            [0, 1, 2, 3].map(|i| from[i] + (to[i] - from[i]) * share)
        }
        _ => from,
    };
    let color = |own: Rgba, sung: Option<Rgba>, hover: Option<Rgba>| {
        let own = premultiply(filtered(own, placement), 1.0);
        toward(toward(own, sung, active), hover, placement.hovered)
    };
    let show_hover = !(theme.hover_plate_lyrics_only && line.instrumental);
    let fill = color(line_box.fill, line_box.active_fill, hover.bg.filter(|_| show_hover));
    let border = color(line_box.border, line_box.active_border, hover.border);
    if fill[3] <= 0.0 && border[3] <= 0.0 {
        return;
    }
    // The border over the fill, as CSS paints a border or an inset outline over a background, and
    // then the whole box faded with the line.
    let edge = [0, 1, 2, 3].map(|i| (border[i] + fill[i] * (1.0 - border[3])) * placement.opacity);
    let fill = fill.map(|c| c * placement.opacity);
    let rect = Rect { x: 0.0, y: 0.0, w: layout.geometry.width, h: layout.geometry.height };
    let border_px = if border[3] > 0.0 { line_box.border_px } else { 0.0 };
    let affine = if show_hover
        && (paint.is_some_and(|p| p.get(Fx::PlateX).is_some() || p.get(Fx::PlateY).is_some())
            || (placement.plate_progress != 1.
                && line_box.fill[3] == 0.
                && line_box.active_fill.is_none()
                && line_box.border[3] == 0.))
    {
        let pivot = theme
            .typography
            .singer(line.agent.as_deref())
            .and_then(|s| s.plate_origin)
            .or(theme.hover_origin)
            .unwrap_or(if theme.hover_clip.is_none() {
                0.5
            } else if line.rtl {
                1.
            } else {
                0.
            });
        let pivot = paint.map_or(pivot, |p| p.number(Fx::PlateOrigin, pivot));
        let t = placement.plate_progress;
        let lerp = |a: f32, b: f32, t: f32| a + (b - a) * t;
        let start = [theme.hover_plate_scale, theme.hover_plate_scale_y];
        let stop = paint
            .filter(|p| p.get(Fx::Stop(0)).is_some())
            .map(|p| p.series(Fx::Stop, [0.5, 1., 1.]))
            .or(theme.hover_keyframe);
        let [sx, sy] = if let Some([at, x, y]) = stop.filter(|v| v[0] > 0. && v[0] < 1.) {
            let ease = theme.hover_plate_easing;
            if t < at {
                let u = ease.at(t / at);
                [lerp(start[0], x, u), lerp(start[1], y, u)]
            } else {
                let u = ease.at((t - at) / (1. - at));
                [lerp(x, 1., u), lerp(y, 1., u)]
            }
        } else {
            start.map(|v| lerp(v, 1., t))
        };
        let (sx, sy) = paint.map_or((sx, sy), |p| (p.number(Fx::PlateX, sx), p.number(Fx::PlateY, sy)));
        affine.then(Affine::about((rect.w * pivot, rect.h / 2.), Motion { sx, sy, ..Motion::IDENTITY }, 0.))
    } else {
        affine
    };
    let clip = paint
        .filter(|p| p.get(Fx::Clip(0)).is_some())
        .map(|p| p.series(Fx::Clip, [0., 0., 1., 0., 1., 1., 0., 1.]))
        .or(theme.hover_clip);
    if let Some(clip) = clip.filter(|_| show_hover && placement.hovered > 0. && rect.w > 0.) {
        let alpha = placement.hovered * placement.opacity;
        let tint = |color| premultiply(filtered(color, placement), alpha);
        let bands = theme.hover_bands.unwrap_or([1., 0., 0., 0.]);
        let bands = paint.map_or(bands, |p| p.series(Fx::Band, bands));
        let slope = bands[1] * rect.h / rect.w;
        let em = layout.geometry.font_px / rect.w;
        let tail = paint.and_then(|p| p.color(Fx::Tail)).or(theme.hover_tail).map_or(fill, tint);
        let accent = paint.and_then(|p| p.color(Fx::Accent)).or(theme.hover_accent).map_or(fill, tint);
        let mut last = [0., 0.];
        let point = |a: usize, b: usize, t: f32| clip[a] + (clip[b] - clip[a]) * t;
        for (bound, delta, ink) in
            [(bands[2] * em, slope, accent), (bands[0], slope, fill), (1. - bands[3] * em, 0., tail), (1., 0., accent)]
        {
            let [a, b] = last;
            let c = (bound + delta * 0.5).clamp(a, 1.);
            let d = (bound - delta * 0.5).clamp(b, 1.);
            if c == a && d == b {
                continue;
            }
            under.push(Quad {
                rect: to_canvas(affine.rect(rect), placement),
                unlit: ink,
                lit: ink,
                ramp: [point(0, 2, a), point(1, 3, a), point(0, 2, c), point(1, 3, c)],
                uv: [point(6, 4, d), point(7, 5, d), point(6, 4, b), point(7, 5, b)],
                wave: [0., 0., Quad::PLATE, 0.],
            });
            last = [c, d];
        }
        return;
    }
    let mut quad = rounded_box(rect, affine, placement, fill, edge, line_box.radius, border_px);
    quad.wave[0] = if line_box.squircle { 1. } else { 0. };
    under.push(quad);
}

/// Draw backgrounds directly, keeping decorated native lines on the same
/// mask upload path as plain text. Colours are already premultiplied.
fn panel_quad(out: &mut Vec<Quad>, rect: Rect, affine: Affine, placement: &Placement, panel: crate::layout::LineBox) {
    if panel.fill[3] <= 0. && panel.border[3] <= 0. {
        return;
    }
    let base = premultiply(filtered(panel.fill, placement), 1.);
    let border = premultiply(filtered(panel.border, placement), 1.);
    let edge = [0, 1, 2, 3].map(|i| (border[i] + base[i] * (1. - border[3])) * placement.opacity);
    let fill = base.map(|v| v * placement.opacity);
    out.push(rounded_box(rect, affine, placement, fill, edge, panel.radius, panel.border_px));
}

fn rounded_box(
    rect: Rect,
    affine: Affine,
    placement: &Placement,
    fill: Rgba,
    edge: Rgba,
    radius: f32,
    border: f32,
) -> Quad {
    let dpr = placement.dpr;
    let (half_w, half_h) = (rect.w * dpr / 2.0, rect.h * dpr / 2.0);
    Quad {
        rect: to_canvas(affine.rect(rect), placement),
        uv: [0.0, 0.0, rect.w * dpr, rect.h * dpr],
        unlit: fill,
        lit: edge,
        ramp: [half_w, half_h, (radius * dpr).clamp(0.0, half_w.min(half_h)), border * dpr],
        wave: [0.0, 0.0, Quad::BOX, 0.0],
    }
}

/// How a word looks this moment, before geometry.
#[derive(Clone, Copy, Debug)]
struct WordLook {
    /// Opacity of the lit copy of the word.
    lit: f32,
    /// Where the sweep's start stop is, in word widths. Large when the word is wholly lit.
    edge: f32,
    /// Glow radius as a fraction of its full radius, and its strength; zero for none.
    glow: f32,
    glow_alpha: f32,
}

const ALL_LIT: f32 = 1e6;

fn swept(part: &Part) -> bool {
    !part.line_synced && part.duration_s > 0.
}

fn swipe_time(t: f32, d: f32, theme: &Theme) -> f32 {
    let lead = theme.settings.swipe_lead_ratio * d;
    let span = (theme.settings.swipe_duration_ratio * d).max(1e-4);
    (t + lead) / span
}

fn glow_span(part: &Part, theme: &Theme) -> f32 {
    if swept(part) {
        (part.duration_s * theme.glow_duration_ratio).max(theme.glow_min_s)
    } else {
        theme.glow_min_s
    }
}

fn rise_span(part: &Part, theme: &Theme) -> f32 {
    (part.duration_s + theme.word_rise_extra_s).max(1e-3)
}

fn wobble_span(duration: f32, theme: &Theme) -> f32 {
    theme.wobble_s + theme.wobble_duration_ratio * duration.max(0.)
}

fn word_look(part: &Part, phase: Phase, moment: Moment, theme: &Theme, glow_color: Rgba) -> WordLook {
    let none = WordLook { lit: 0.0, edge: ALL_LIT, glow: 0.0, glow_alpha: 0.0 };
    if moment.sync == SyncType::None {
        return none;
    }
    match phase {
        Phase::Idle => none,
        Phase::Exiting { since_ms, lyric_s } => {
            if part.start_s > lyric_s {
                return none;
            }
            let fade = if theme.animate_fade {
                theme.fade_out_easing.at(((moment.now_ms - since_ms) / 1000.0) as f32 / theme.fade_out_s)
            } else {
                1.0
            };
            WordLook { lit: 1.0 - fade, edge: ALL_LIT, glow: 0.0, glow_alpha: 0.0 }
        }
        Phase::Live => {
            let t = moment.lyric - part.start_s;
            if t < 0.0 {
                return none;
            }
            let swept = swept(part);
            let lit = if swept {
                1.0
            } else if theme.animate_fade {
                theme.fade_in_easing.at(t / theme.fade_in_s)
            } else {
                1.0
            };
            let edge = if swept && theme.animate_swipe {
                let progress = theme
                    .swipe_progress
                    .unwrap_or_else(|| theme.swipe_easing.at(swipe_time(t, part.duration_s, theme)));
                theme.swipe_start_from + (theme.swipe_start_to - theme.swipe_start_from) * progress
            } else {
                ALL_LIT
            };
            // The glow: one drop shadow on the lit word, shrinking from its full radius.
            let span = glow_span(part, theme);
            let (glow, glow_alpha) = if theme.animate_glow
                && glow_color[3] > 0.0
                && (t < span || theme.glow_progress.is_some() || theme.glow_to > 0. || !theme.glow_rests_invisible)
            {
                let shrink =
                    theme.glow_progress.unwrap_or_else(|| crate::animation::segment(0., span, t, theme.glow_easing));
                let end = theme.glow_to / theme.glow_radius_px.max(0.001);
                (1.0 - shrink + end * shrink, glow_color[3] * lit * theme.glow_opacity)
            } else {
                (0.0, 0.0)
            };
            WordLook { lit, edge, glow, glow_alpha }
        }
    }
}

/// A keyframed motion: (offset, value, easing to the next), offsets in eased progress.
fn keyframes(frames: &[(f32, Motion, Easing)], progress: f32) -> Motion {
    if progress <= frames[0].0 {
        return frames[0].1;
    }
    for pair in frames.windows(2) {
        let (from, to) = (&pair[0], &pair[1]);
        if progress <= to.0 {
            let span = (to.0 - from.0).max(1e-6);
            return Motion::lerp(from.1, to.1, crate::animation::segment(from.0, span, progress, from.2));
        }
    }
    frames[frames.len() - 1].1
}

/// The word wobble on a word or syllable sung from `start_s` for `duration_s`.
fn wobble(start_s: f32, duration_s: f32, group_long: bool, phase: Phase, moment: Moment, theme: &Theme) -> Motion {
    if !theme.animate_wobble || group_long || phase != Phase::Live || moment.sync == SyncType::None {
        return Motion::IDENTITY;
    }
    let t = moment.lyric - start_s;
    if t < 0.0 {
        return Motion::IDENTITY;
    }
    let length = wobble_span(duration_s, theme);
    let progress =
        theme.wobble_progress.unwrap_or_else(|| crate::animation::segment(0., length, t, theme.wobble_easing));
    let settle = theme.wobble_settle_offset.max(theme.wobble_peak_offset);
    keyframes(
        &[
            (0.0, theme.wobble_from, Easing::Linear),
            (theme.wobble_peak_offset, theme.wobble_peak, theme.wobble_peak_easing),
            (settle, theme.wobble_settle, Easing::Linear),
            (1.0, theme.wobble_to, Easing::Linear),
        ],
        progress,
    )
}

/// Nominal sweep window for a logical cluster, relative to the timed part in ms.
/// The two gradient edges cross opposite sides of the cluster.
fn highlight_window(theme: &Theme, d: f32, index: u16, count: u16) -> (f32, f32) {
    if d <= 0. {
        return (0., 0.);
    }
    let n = count.max(1) as f32;
    let i = index as f32;
    let swipe = theme.settings.swipe_duration_ratio * d;
    let lead = theme.settings.swipe_lead_ratio * d;
    let end_span = (theme.swipe_end_to - theme.swipe_end_from).max(1e-6);
    let start_span = (theme.swipe_start_to - theme.swipe_start_from).max(1e-6);
    let begin = (swipe * ((i / n) - theme.swipe_end_from) / end_span).clamp(0.0, swipe);
    let finish = (swipe * (((i + 1.0) / n) - theme.swipe_start_from) / start_span).clamp(0.0, swipe);
    (begin - lead, (finish - begin).max(1.))
}

/// Whether a part is timed word by word, which the rest pose and the past opacity need.
fn word_timed(part: &Part, moment: Moment) -> bool {
    moment.sync == SyncType::Richsync && swept(part)
}

/// How far a word has risen out of its rest pose at lyric time `lyric`, in its line being sung.
fn rise(part: &Part, lyric: f32, theme: &Theme) -> f32 {
    let t = lyric - part.start_s;
    if t < 0.0 {
        return 0.0;
    }
    theme.word_rise_easing.at(t / rise_span(part, theme))
}

/// The word's rest pose (`--blyrics-word-rest-transform`), as far as it holds this moment: whole
/// until the sung line reaches the word, gone once it has risen, and back as the line ends.
fn rest_pose(part: &Part, style: &PartStyle, phase: Phase, moment: Moment, theme: &Theme) -> Motion {
    if style.rest == Motion::IDENTITY || theme.reduced_motion || !word_timed(part, moment) {
        return Motion::IDENTITY;
    }
    let risen = match phase {
        Phase::Idle => 0.0,
        Phase::Live => rise(part, moment.lyric, theme),
        Phase::Exiting { since_ms, lyric_s } => rise(part, lyric_s, theme) * (1.0 - exit_fade(since_ms, moment, theme)),
    };
    Motion::lerp(style.rest, Motion::IDENTITY, risen)
}

/// How far a word has faded to its past opacity at lyric time `lyric`, in its line being sung.
fn past(part: &Part, lyric: f32, theme: &Theme) -> f32 {
    let t = lyric - part.start_s - part.duration_s;
    if t <= 0.0 {
        return 0.0;
    }
    if theme.animate_fade {
        theme.fade_out_easing.at(t / theme.fade_out_s)
    } else {
        1.0
    }
}

/// Word-state opacity on the active line. Idle rows use their line opacity.
fn word_opacity(part: &Part, style: &PartStyle, phase: Phase, moment: Moment, theme: &Theme) -> f32 {
    let text = &theme.typography;
    if (style.past_opacity == 1. && text.upcoming_opacity == 1. && text.active_opacity == 1.)
        || !word_timed(part, moment)
    {
        return 1.;
    }
    if phase == Phase::Live && moment.lyric < part.start_s {
        return text.upcoming_opacity;
    }
    let faded = match phase {
        Phase::Idle => 0.0,
        Phase::Live => past(part, moment.lyric, theme),
        Phase::Exiting { since_ms, lyric_s } => past(part, lyric_s, theme) * (1.0 - exit_fade(since_ms, moment, theme)),
    };
    let active = if phase == Phase::Live { text.active_opacity } else { 1. };
    active + (style.past_opacity - active) * faded
}

/// How far a line's exit fade has run.
fn exit_fade(since_ms: f64, moment: Moment, theme: &Theme) -> f32 {
    if theme.animate_fade {
        theme.fade_out_easing.at(((moment.now_ms - since_ms) / 1000.0) as f32 / theme.fade_out_s)
    } else {
        1.0
    }
}

/// Trigonometry is shared across every run, glyph and shadow on the line.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tint {
    sepia: f32,
    sin: f32,
    cos: f32,
}
impl Tint {
    pub fn new(sepia: f32, degrees: f32) -> Option<Self> {
        if sepia == 0. && degrees == 0. {
            return None;
        }
        let (sin, cos) = degrees.to_radians().sin_cos();
        Some(Self { sepia, sin, cos })
    }
}

fn filtered(color: Rgba, placement: &Placement) -> Rgba {
    let (s, b) = (placement.saturate, placement.brightness);
    if s == 1.0 && b == 1.0 && placement.tint.is_none() {
        return color;
    }
    let [mut r, mut g, mut blue, a] = color;
    if let Some(t) = placement.tint {
        let tone = |old: f32, v: f32| (old + (v - old) * t.sepia).clamp(0., 1.);
        [r, g, blue] = [
            tone(r, 0.393 * r + 0.769 * g + 0.189 * blue),
            tone(g, 0.349 * r + 0.686 * g + 0.168 * blue),
            tone(blue, 0.272 * r + 0.534 * g + 0.131 * blue),
        ];
    }
    let luma = |r: f32, g: f32, b: f32| 0.213 * r + 0.715 * g + 0.072 * b;
    if s != 1. {
        let y = luma(r, g, blue);
        [r, g, blue] = [r, g, blue].map(|v| (y + (v - y) * s).clamp(0., 1.));
    }
    if let Some(t) = placement.tint {
        let y = luma(r, g, blue);
        let rotate = |v: f32, offset: f32| y + (v - y) * t.cos + offset * t.sin;
        [r, g, blue] = [rotate(r, blue - y), rotate(g, 0.143 * r + 0.140 * g - 0.283 * blue), rotate(blue, y - r)];
    }
    let [r, g, blue] = [r, g, blue].map(|v| (v * b).clamp(0., 1.));
    [r, g, blue, a]
}

/// Apply a linear-light multiplier to the straight colour before premultiplication.
/// WebGPU's extended sRGB canvas expects the encoded result, including above 1.
fn highlight(color: Rgba, placement: &Placement, gain: f32) -> Rgba {
    let mut color = filtered(color, placement);
    if placement.hdr && gain > 1. {
        for c in &mut color[..3] {
            let linear = if *c <= 0.04045 { *c / 12.92 } else { ((*c + 0.055) / 1.055).powf(2.4) };
            let value = linear * gain.min(4.);
            *c = if value <= 0.0031308 { value * 12.92 } else { 1.055 * value.powf(1. / 2.4) - 0.055 };
        }
    }
    color
}

fn reveal_rect(mut rect: Rect, bottom: f32) -> Option<Rect> {
    rect.h = rect.h.min(bottom - rect.y);
    (rect.h > 0.).then_some(rect)
}

fn uv_of(slot: &Slot, rect: Rect, dpr: f32) -> [f32; 4] {
    let p = slot.placement;
    [
        rect.x * dpr - p.origin.0 + p.tex.0,
        rect.y * dpr - p.origin.1 + p.tex.1,
        rect.right() * dpr - p.origin.0 + p.tex.0,
        rect.bottom() * dpr - p.origin.1 + p.tex.1,
    ]
}

fn to_canvas(rect: Rect, placement: &Placement) -> [f32; 4] {
    [rect.x + placement.x, rect.y + placement.y, rect.w, rect.h]
}

/// The sweep's ramp across one glyph: 1 behind the edge, 0 ahead of it, soft over the swipe's fade.
fn sweep_ramp(slot: &Slot, glyph: &Glyph, edge: f32, fade: f32, dpr: f32) -> [f32; 4] {
    if edge >= ALL_LIT {
        return [0.0, 0.0, 1.0, 0.0];
    }
    let u_of = |x: f32| x * dpr - slot.placement.origin.0 + slot.placement.tex.0;
    let (x0, x1) = (glyph.sweep.x0, glyph.sweep.x1.max(glyph.sweep.x0 + 1e-3));
    let value = |x: f32| (edge + fade - glyph.sweep.at(x)) / fade;
    let (u0, u1) = (u_of(x0), u_of(x1));
    let k = (value(x1) - value(x0)) / (u1 - u0);
    [k, 0.0, value(x0) - k * u0, 0.0]
}

/// Something drawn blurred: quads from the line's texture, and the blur's standard deviation in CSS
/// pixels. The renderer blurs them on the GPU and draws the result under the line.
#[derive(Clone)]
pub struct Blur {
    pub quads: Vec<Quad>,
    pub sigma: f32,
}

impl Blur {
    /// Some themes use nearly transparent glows on short words. Even if
    /// every letter overlaps, a sum below a quarter of one 8-bit step
    /// cannot light a pixel. A normalized blur only averages that source.
    /// Check the final premultiplied colours, including per-letter gains.
    fn visible(&self, hdr: bool) -> bool {
        if hdr {
            return true;
        }
        let mut budget = 1. / 1024.;
        for quad in &self.quads {
            if quad.lit[3] > budget || quad.wave[2] != Quad::TEXT || quad.unlit != [0.; 4] {
                return true;
            }
            let mut peak = 0f32;
            for value in quad.lit {
                if !(0.0..=budget).contains(&value) {
                    return true;
                }
                peak = peak.max(value);
            }
            budget -= peak;
        }
        false
    }
}

/// A lyric can hold its first or last pose for several seconds between phrases.
/// Check the same part and letter clocks as paint_line. An early letter
/// timeline can start moving while the line itself is still in lookahead.
#[cfg(target_arch = "wasm32")]
#[inline(never)]
pub(crate) fn held(line: &Line, layout: &LineLayout, theme: &Theme, lyric: f32, last_lyric: f32) -> bool {
    let tracks = &theme.animations;
    if line.instrumental
        || !tracks.rows.is_empty()
        || !theme.numeric.part.is_empty()
        || !theme.numeric.line.is_empty()
        || !layout.flow.is_empty()
        || !tracks.focus.is_empty()
        || !tracks.before.is_empty()
        || !tracks.after.is_empty()
        || !tracks.line.is_empty()
        || !tracks.word.is_empty()
        || !tracks.syllable.is_empty()
        || (!tracks.letter.is_empty() && layout.timings.is_empty())
        || theme.pulse.width != 0.
        || theme.pulse.weight != 0.
        || line.parts.len() != layout.parts.len()
    {
        return false;
    }
    let sung = lyric >= line.start_s;
    let text = &theme.typography;
    let fading_shadow = !theme.reduced_motion
        && (!text.active_shadows.is_empty() || !text.hot_shadows.is_empty())
        && lyric - line.start_s < theme.shadow_duration;
    if sung && (lyric - line.start_s < theme.scale_duration_s.max(0.001) || fading_shadow) {
        return false;
    }
    for (part, style) in line.parts.iter().zip(&layout.parts) {
        let t = lyric - part.start_s;
        let started = t >= 0.;
        if part.expression.is_some()
            || !part.duration_s.is_finite()
            || part.duration_s < 0.
            || !t.is_finite()
            || (started && !sung)
            // A seek or clock correction can cross an entire word between two gaps.
            || started != (last_lyric >= part.start_s)
        {
            return false;
        }
        if started {
            let d = part.duration_s;
            if t < d
                || (theme.animate_wobble && t < wobble_span(d, theme))
                || (theme.animate_glow && t < glow_span(part, theme))
            {
                return false;
            }
            if swept(part) {
                if (theme.animate_swipe && swipe_time(t, d, theme) < 1.)
                    || (style.rest != Motion::IDENTITY && t < rise_span(part, theme))
                    || (style.past_opacity != theme.typography.active_opacity
                        && (t <= d || (theme.animate_fade && t - d < theme.fade_out_s)))
                {
                    return false;
                }
            } else if theme.animate_fade && t < theme.fade_in_s {
                return false;
            }
        }
        if !tracks.letter.is_empty() {
            let Some(times) = layout.timings.get(style.timing_base..style.timing_base + style.letters as usize) else {
                return false;
            };
            if !times.iter().all(|clock| clock.held(t * 1000., started)) {
                return false;
            }
        }
    }
    // A joined word can wobble for longer than any of its parts.
    if sung && theme.animate_wobble && theme.wobble_duration_ratio != 0. {
        for group in &line.groups {
            if let (Some(&first), Some(&last)) = (group.parts.first(), group.parts.last()) {
                let start = line.parts[first].start_s;
                let duration = line.parts[last].end_s() - start;
                if lyric >= start && lyric - start < wobble_span(duration, theme) {
                    return false;
                }
            }
        }
    }
    true
}

/// Evaluate the motions once. Direct rendering resolves weights before
/// rasterization, since changing the outline can change its atlas bounds.
pub(crate) struct Frame<'a> {
    effects: Option<Box<effects::Effects>>,
    line: &'a Line,
    theme: &'a Theme,
    phase: Phase,
    moment: Moment,
    poses: Vec<(Pose, Pose, f32)>,
    part_themes: Vec<Theme>,
    release: f32,
    advance_only: bool,
    line_pose: Pose,
    changes: Vec<flow::Change>,
    letters: Vec<Pose>,
    live: bool,
    weight: f32,
}

impl<'a> Frame<'a> {
    pub fn new(line: &'a Line, layout: &LineLayout, phase: Phase, moment: Moment, theme: &'a Theme) -> Self {
        let live = moment.sync != SyncType::None && (phase == Phase::Live || layout.finishing(line, moment.lyric));
        let tracks = &theme.animations;
        let weight = layout.parts.first().map_or(400., |part| part.weight);
        let poses = if live
            && ((!theme.pulse.letter
                && theme.numeric.pulse.fields.is_empty()
                && theme.numeric.pulse.timeline.is_none()
                && theme.pulse.width != 0.)
                || !tracks.word.is_empty()
                || !tracks.syllable.is_empty()
                || line.parts.iter().any(|p| p.expression.is_some()))
        {
            part_poses(line, layout, theme, moment, weight, phase)
        } else {
            Vec::new()
        };
        let line_clock = if let Some(elapsed) = moment.empty_elapsed {
            Ok(tracks.empty.empty_pose(elapsed, weight))
        } else if phase == Phase::Live && live && !tracks.line.is_empty() {
            Err(Clock {
                gains: &layout.gains,
                weight,
                elapsed: moment.lyric - line.start_s,
                duration: line.duration_s,
                index: 0,
                expression: None,
                inputs: Inputs::for_line(
                    line,
                    moment.lyric,
                    moment.distance,
                    theme.expression_strength > 0. && tracks.line.uses_cues(),
                    moment.frame,
                ),
            })
        } else {
            Ok(Pose::REST)
        };
        let side = if moment.distance < 0. { &tracks.before } else { &tracks.after };
        let base = if tracks.focus.is_empty() && (moment.distance == 0. || side.is_empty()) {
            Pose::REST
        } else {
            let clock = Clock {
                gains: &layout.gains,
                weight,
                elapsed: 0.,
                duration: line.duration_s,
                index: 0,
                expression: None,
                inputs: Inputs::for_line(line, moment.lyric, moment.distance, true, moment.frame),
            };
            let side_pose = if moment.distance == 0. { Pose::REST } else { side.sample(clock) };
            tracks.focus.sample(clock).compose(side_pose)
        };
        let line_pose = match line_clock {
            Ok(p) => base.compose(p),
            Err(c) => tracks.line.resolve(c, &layout.history, (0, 0, 0), moment.now_ms, base),
        };
        let part_themes = if theme.numeric.part.iter().all(|field| field.fixed()) {
            Vec::new()
        } else {
            (0..line.parts.len())
                .map(|index| {
                    let clock = part_clock(line, index, theme, moment, weight);
                    let mut inputs = clock.inputs;
                    inputs.cues = Inputs::channels(clock.expression, inputs.part);
                    theme.numeric.for_part(layout.effects.get(index).unwrap_or(theme), &inputs, false)
                })
                .collect()
        };
        let mut frame = Self {
            effects: None,
            line,
            theme,
            phase,
            moment,
            poses,
            part_themes,
            release: if live && phase != Phase::Live {
                let span = (layout.motion_end_s - line.end_s()).max(0.001);
                Easing::EASE_IN_OUT.at(((moment.lyric - line.end_s()) / span).clamp(0., 1.))
            } else {
                0.
            },
            advance_only: false,
            line_pose,
            changes: Vec::new(),
            letters: Vec::new(),
            live,
            weight,
        };
        if !layout.flow.is_empty() && moment.sync != SyncType::None {
            let mut letters = Vec::new();
            let advance = if live && !layout.timings.is_empty() { tracks.letter.advance_track() } else { None };
            frame.advance_only = advance.is_some();
            frame.changes = flow::sample(&frame, layout, &mut letters, advance);
            frame.letters = letters;
        }
        if tracks.paint || !tracks.rows.is_empty() {
            frame.effects = Some(frame.effects(layout));
        }
        frame
    }

    fn letter(&self, index: usize, glyph: &Glyph, style: &PartStyle, group: Rect, layout: &LineLayout) -> Pose {
        if self.advance_only {
            return Pose::REST;
        }
        let clips = &self.theme.animations.letter;
        let Some(i) = glyph.letter.filter(|_| self.live && !clips.is_empty()) else {
            return Pose::REST;
        };
        if let Some(timing) = layout.timings.get(style.timing_base + i as usize) {
            let elapsed = (self.moment.lyric - self.line.parts[index].start_s) * 1000.;
            return clips.sample_prepared(*timing, elapsed, self.weight, self.release);
        }
        let mut clock = part_clock(self.line, index, self.theme, self.moment, self.weight);
        clock.inputs.letter =
            letter_inputs(self.part_themes.get(index).unwrap_or(self.theme), &clock.inputs, glyph, style, group);
        let [line, part, letter] = &self.theme.animations.gains;
        if !letter.is_empty() {
            let offset =
                line.len() + part.len() * self.line.parts.len() + letter.len() * (style.timing_base + i as usize);
            clock.gains = &layout.gains[offset..];
        }
        clock.index = i as usize;
        clips.resolve(clock, &layout.history, (3, index, i as usize), self.moment.now_ms, Pose::REST)
    }

    fn pulse(&self, index: usize) -> f32 {
        if self.live && !self.theme.pulse.letter && self.theme.pulse.weight != 0. {
            let group = &self.line.groups[self.line.parts[index].group];
            word_pulse(self.line, group, self.moment.lyric, self.theme.pulse) * self.theme.pulse.weight
        } else {
            0.
        }
    }

    fn target(&self, index: usize, style: &PartStyle, placement: &Placement, custom: Pose, pulse: f32) -> f32 {
        let base = style.weight;
        let rest = placement.weight.map_or(base, |(w, s)| base + (w - base) * s);
        let part = self.poses.get(index).and_then(|(pose, word, _)| pose.weight.or(word.weight));
        let weight = custom.weight.or(part).or(self.line_pose.weight).unwrap_or(rest);
        let delta = self.poses.get(index).map_or(0., |(a, b, _)| a.weight_delta + b.weight_delta);
        let pulse =
            pulse * custom.pulse_weight * self.poses.get(index).map_or(1., |(a, b, _)| a.pulse_weight * b.pulse_weight);
        (weight + pulse + self.line_pose.weight_delta + delta + custom.weight_delta).clamp(100., 900.)
    }

    /// Keep the previous upload across pauses, seeks to the same pose and
    /// colour-only animation. Slots and graphemes stay in logical draw order.
    pub fn update_exact(&self, layout: &mut LineLayout, placement: &Placement) -> bool {
        let axes = self.theme.animations.axes && self.effects.as_ref().is_some_and(|e| effects::axes(layout, e));
        if layout.stages != crate::weights::Stages::Exact {
            return axes;
        }
        let letter_weight = self.live && self.theme.animations.letter.animates_weight();
        let mut changes = self.changes.iter();
        let mut letters = self.letters.iter();
        let mut dirty = axes;
        let mut i = 0;
        for slot in &layout.slots {
            let Owner::Part(index) = slot.owner else { continue };
            let style = &layout.parts[index];
            let glyph = &slot.glyph;
            let change = changes.next();
            let cached = letters.next();
            if !slot.weighted() {
                continue;
            }
            let pulse = change.map_or_else(|| self.pulse(index), |change| change.share);
            let custom = if let Some(pose) = cached {
                *pose
            } else if letter_weight {
                let group = layout.groups.get(self.line.parts[index].group).copied().unwrap_or(slot.rect);
                self.letter(index, glyph, style, group, layout)
            } else {
                Pose::REST
            };
            let target = self.target(index, style, placement, custom, pulse);
            if i == layout.exact_weights.len() {
                layout.exact_weights.push(style.weight);
            }
            dirty |= layout.exact_weights[i] != target;
            layout.exact_weights[i] = target;
            i += 1;
        }
        dirty
    }
}

fn shadow_weights(active: f32, hover: f32, has_hover: bool) -> [f32; 2] {
    let hover = if has_hover { hover } else { 0. };
    [active * (1. - hover), active * hover]
}

/// Draws one line into `out`, its background into `under` (drawn before its glows), and what of
/// it glows into `blurs`.
pub(crate) fn paint_line(
    out: &mut Vec<Quad>,
    under: &mut Vec<Quad>,
    blurs: &mut Vec<Blur>,
    layout: &LineLayout,
    placement: Placement,
    frame: Frame<'_>,
) {
    if frame.effects.is_some() {
        draw_line::<true>(out, under, blurs, layout, placement, frame)
    } else {
        draw_line::<false>(out, under, blurs, layout, placement, frame)
    }
}

fn draw_line<const EFFECTS: bool>(
    out: &mut Vec<Quad>,
    under: &mut Vec<Quad>,
    blurs: &mut Vec<Blur>,
    layout: &LineLayout,
    placement: Placement,
    frame: Frame<'_>,
) {
    let Frame { line, theme, phase, moment, ref poses, line_pose, ref changes, .. } = frame;
    let scale = line_scale(line, phase, moment, theme, placement.rest_scale);
    let (hover_to, hovered) = placement.hover_scale;
    let scale = scale + (hover_to - scale) * hovered;
    let pivot = (layout.geometry.origin_x, layout.geometry.height / 2.0);
    let line_affine =
        Affine::scale_about(pivot, scale).then(Affine::about(pivot, line_pose.motion, layout.geometry.font_px));
    let dpr = placement.dpr;
    // Lines at rest are drawn on whole device pixels, so their texels land one to one.
    let mut placement = placement;
    placement.opacity *= line_pose.alpha;
    let gains = if placement.hdr { layout.line_gains.at(theme, line, moment) } else { layout.line_gains };
    if placement.snap && (scale - 1.0).abs() < 1e-4 {
        placement.x = (placement.x * dpr).round() / dpr;
        placement.y = (placement.y * dpr).round() / dpr;
    }

    let line_box = layout.line_box;
    let sung_looks = !theme.typography.active_backdrop.is_empty()
        || line_box.active_fill.is_some()
        || line_box.active_border.is_some()
        || layout.static_active.is_some()
        || layout.romanization_active.is_some();
    let active = if sung_looks { active_share(line, phase, moment, theme) } else { 0.0 };
    let singing = phase == Phase::Live && moment.lyric >= line.start_s && moment.lyric < line.end_s();
    let keep_sweep = singing && moment.sync == SyncType::Richsync && theme.word_unsung.is_some();
    let word_color = if moment.sync != SyncType::Richsync {
        None
    } else if moment.lyric < line.start_s {
        theme.word_upcoming
    } else if moment.lyric >= line.end_s() {
        theme.word_past
    } else if phase == Phase::Live {
        theme.word_unsung
    } else {
        theme.word_upcoming
    };
    let hover = if EFFECTS { effects::hover(&frame, layout, &placement) } else { None };
    let line_paint = if EFFECTS { frame.effects.as_ref().map(|e| &e.line) } else { None };
    if let Some(c) = hover.as_ref().or(line_paint).and_then(|p| p.color(Fx::Backdrop)) {
        let rect = Rect { x: 0., y: 0., w: layout.geometry.width, h: layout.geometry.height };
        panel_quad(under, rect, line_affine, &placement, crate::layout::LineBox { fill: c, ..Default::default() });
    }
    push_line_box((line_paint, hover.as_ref()), under, layout, line_affine, &placement, theme, active, line);
    if active > 0. && !theme.typography.active_backdrop.is_empty() {
        let rect = Rect { x: 0., y: 0., w: layout.geometry.width, h: layout.geometry.height };
        crate::backdrop::paint(
            under,
            &theme.typography.active_backdrop,
            to_canvas(line_affine.rect(rect), &placement),
            placement.opacity * active * theme.typography.backdrop_opacity,
        );
    }
    // Keep the background and pointer hit box stable as the lettering narrows.
    let line_affine =
        line_affine.then(Affine { sx: placement.scale_x, sy: 1., tx: pivot.0 * (1. - placement.scale_x), ty: 0. });
    // What goes under the line's text but over its box.
    let floor = under.len();

    let entry_slide = |entry: f32| {
        let from = theme.decoration_offset;
        let (x, y) = from.offset_px(layout.static_em);
        let k = 1. - entry;
        Affine { sx: 1. + (from.sx - 1.) * k, sy: 1. + (from.sy - 1.) * k, tx: x * k, ty: y * k }
    };
    let mut tops = [f32::INFINITY; 2];
    if (theme.decoration_top || theme.decoration_reveal > 0.)
        && (placement.romanization_entry < 1. || placement.translation_entry < 1.)
    {
        for slot in &layout.slots {
            let index = match slot.owner {
                Owner::Romanization | Owner::Pill => 0,
                Owner::Translation => 1,
                _ => continue,
            };
            tops[index] = tops[index].min(slot.rect.y);
        }
    }
    let romanization = theme.decoration_easing.at(placement.romanization_entry);
    // Native clusters in a timed part share the same word transform, sweep
    // and colours. Keep one entry on the stack, including for its shadows.
    let mut changes = changes.iter();
    let mut letters = frame.letters.iter();
    let typ = &theme.typography;
    let shadow_mix = if placement.hide_shadow || (typ.active_shadows.is_empty() && typ.hot_shadows.is_empty()) {
        0.
    } else if theme.reduced_motion {
        f32::from(phase == Phase::Live)
    } else {
        let progress = match phase {
            Phase::Idle => 0.,
            Phase::Live => theme.shadow_ease.at(((moment.lyric - line.start_s) / theme.shadow_duration).clamp(0., 1.)),
            Phase::Exiting { since_ms, .. } => {
                1. - theme
                    .shadow_ease
                    .at((((moment.now_ms - since_ms) as f32 * 0.001) / theme.shadow_duration).clamp(0., 1.))
            }
        };
        progress.clamp(0., 1.)
    };
    let [active_alpha, hover_alpha] = shadow_weights(shadow_mix, placement.shadow_hover, !typ.hot_shadows.is_empty());
    let accent_layers = [(&typ.active_shadows, active_alpha), (&typ.hot_shadows, hover_alpha)];
    let accent_start = blurs.len();
    if shadow_mix > 0. {
        for (layers, alpha) in accent_layers {
            if alpha > 0. {
                for &(_, _, _, sigma) in layers.iter().rev() {
                    blurs.push(Blur { quads: Vec::new(), sigma });
                }
            }
        }
    }
    let shadow_start = blurs.len();
    let shadows = &theme.typography.shadows;
    for &(_, _, _, sigma) in shadows.iter().rev() {
        blurs.push(Blur { quads: Vec::new(), sigma });
    }
    let mut glow_part = None;
    let mut previous = None;
    for (idx, slot) in layout.slots.iter().enumerate() {
        let effect = if EFFECTS { frame.effects.as_ref().map(|e| &e.slots[idx]) } else { None };
        let ink = effect.map(|e| &e.0);
        let row = effect.map_or(Pose::REST, |e| e.1);
        if slot.placement.crop.is_some_and(|bounds| bounds.w == 0.) {
            if matches!(slot.owner, Owner::Part(_)) {
                changes.next();
                letters.next();
            }
            continue;
        }
        match slot.owner {
            Owner::Part(index) => {
                let part = &line.parts[index];
                let style = &layout.parts[index];
                let group = &line.groups[part.group];
                let group_rect = layout.groups.get(part.group).copied().unwrap_or(slot.rect);
                let bounds = style.bounds.as_ref().unwrap_or(&slot.rect);
                let (pose, word, shift) = poses.get(index).copied().unwrap_or((Pose::REST, Pose::REST, 0.));
                let theme = frame.part_themes.get(index).or_else(|| layout.effects.get(index)).unwrap_or(theme);
                let (word_affine, opacity, look, unlit, lit, glow_color, pulse) = match previous {
                    Some((i, result)) if i == index && style.bounds.is_some() && part.group < layout.groups.len() => {
                        result
                    }
                    _ => {
                        let per_part = theme.wobble_per_syllable && !group.joining;
                        let motion = if per_part { &theme.animations.syllable } else { &theme.animations.word };
                        let (wobble, wobble_centre) = if motion.controls_motion() {
                            (Motion::IDENTITY, centre(bounds))
                        } else if per_part {
                            (wobble(part.start_s, part.duration_s, group.long, phase, moment, theme), centre(bounds))
                        } else {
                            let first = &line.parts[group.parts[0]];
                            let last = &line.parts[group.parts[group.parts.len() - 1]];
                            let duration = last.end_s() - first.start_s;
                            (wobble(first.start_s, duration, group.long, phase, moment, theme), centre(&group_rect))
                        };
                        let rest = rest_pose(part, style, phase, moment, theme);
                        // The timed words enter with their pill, including their shadows and glows.
                        let (line_affine, alpha) = if group.kind == RowKind::Romanization && romanization < 1.0 {
                            (line_affine.then(entry_slide(romanization)), placement.opacity * romanization)
                        } else {
                            (line_affine, placement.opacity)
                        };
                        let word_affine = line_affine
                            .then(Affine { sx: 1., sy: 1., tx: shift, ty: 0. })
                            .then(Affine::about(centre(&group_rect), word.motion, style.em))
                            .then(Affine::about(centre(bounds), pose.motion, style.em))
                            .then(Affine::about(wobble_centre, wobble, style.em))
                            .then(Affine::about(centre(&group_rect), rest, style.em));
                        let opacity = alpha
                            * word.alpha
                            * pose.alpha
                            * word_opacity(part, style, phase, moment, theme)
                            * if part.background { theme.typography.backing_opacity } else { 1. };
                        let mut look = word_look(part, phase, moment, theme, style.glow);
                        if theme.animate_glow && word.envelope < 1. {
                            let mix = |a: f32, b: f32, t: f32| a + (b - a) * t;
                            look.glow = mix(1., look.glow, word.envelope);
                            look.glow_alpha =
                                mix(style.glow[3] * look.lit * theme.glow_opacity, look.glow_alpha, word.envelope);
                        }

                        let pulse = frame.pulse(index);
                        let backing = theme.backing_color.filter(|_| part.background);
                        let resting = backing.map_or(style.inactive, |mut color| {
                            color[3] *= style.inactive[3];
                            color
                        });
                        let (resting, sung) = if part.background {
                            (
                                theme.backing_inactive.unwrap_or(resting),
                                theme.backing_active.or(backing).unwrap_or(style.active),
                            )
                        } else {
                            let base =
                                if group.kind == RowKind::Main { word_color.unwrap_or(resting) } else { resting };
                            (base, style.active)
                        };
                        let inactive = match placement.hover_color {
                            Some((color, share))
                                if share > 0.0
                                    && !(keep_sweep && group.kind == RowKind::Main && word_timed(part, moment)) =>
                            {
                                mix(resting, color, share)
                            }
                            _ => resting,
                        };
                        let (inactive, active) =
                            (filtered(inactive, &placement), highlight(sung, &placement, gains.active_gain));
                        let unlit = premultiply(inactive, opacity);
                        let lit = premultiply(mix(inactive, active, look.lit), opacity);
                        let glow_color = premultiply(
                            highlight(style.glow, &placement, theme.glow_gain),
                            look.glow_alpha / style.glow[3].max(1e-6) * opacity,
                        );
                        let result = (word_affine, opacity, look, unlit, lit, glow_color, pulse);
                        previous = Some((index, result));
                        result
                    }
                };
                // The glow: one drop shadow of the lit part of the word, which is the word's own
                // letters, where they are, in the glow colour behind the sweep, blurred.
                let custom = letters
                    .next()
                    .copied()
                    .unwrap_or_else(|| frame.letter(index, &slot.glyph, style, group_rect, layout));
                let mut custom = custom;
                let mut unlit = unlit;
                let mut lit = lit;
                let mut glow_color = glow_color;
                let mut look = look;
                if let Some(p) = ink {
                    custom = custom.compose(row);
                    let base = p.color(Fx::Color);
                    let state = if moment.lyric < line.start_s {
                        Fx::Upcoming
                    } else if moment.lyric >= line.end_s() {
                        Fx::Past
                    } else {
                        Fx::Unsung
                    };
                    let backing = part.background.then(|| p.color(Fx::Backing)).flatten();
                    if let Some(c) = backing.or(p.color(state)).or(base) {
                        unlit = premultiply(filtered(c, &placement), opacity)
                    }
                    if let Some(c) = backing.or(p.color(Fx::Active)).or(base) {
                        lit = mix(unlit, premultiply(highlight(c, &placement, gains.active_gain), opacity), look.lit);
                    }
                    if let Some(c) = group.long.then(|| p.color(Fx::LongColor)).flatten().or(p.color(Fx::GlowColor)) {
                        glow_color = premultiply(
                            highlight(c, &placement, theme.glow_gain),
                            opacity * look.glow_alpha / style.glow[3].max(1e-6),
                        );
                    }
                    glow_color = glow_color.map(|c| c * p.number(Fx::GlowOpacity, 1.).clamp(0., 1.));
                    if let Some(r) = p.get(Fx::Radius) {
                        custom.glow_radius = Some(theme.glow_radius_px * look.glow + r * (1. - look.glow));
                        look.glow = 1.;
                    }
                }
                let glowing = slot.halo && look.glow_alpha > 0.0 && look.glow > 0.0;
                // Cluster slots in one timed span share a blur pass.
                if glowing && (glow_part != Some(index) || custom.glow_radius.is_some() || custom.radius_delta != 0.) {
                    glow_part =
                        if custom.glow_radius.is_some() || custom.radius_delta != 0. { None } else { Some(index) };
                    blurs.push(Blur {
                        quads: Vec::new(),
                        sigma: (custom
                            .glow_radius
                            .or(pose.glow_radius)
                            .or(word.glow_radius)
                            .or(line_pose.glow_radius)
                            .unwrap_or(theme.glow_radius_px)
                            + line_pose.radius_delta
                            + word.radius_delta
                            + pose.radius_delta
                            + custom.radius_delta)
                            .clamp(0., 128.)
                            * look.glow
                            * pose.glow
                            * word.glow
                            * line_pose.glow,
                    });
                }
                let glyph = &slot.glyph;

                let (affine, pulse) = if let Some(change) = changes.next() {
                    (word_affine.then(change.transform()), change.share)
                } else {
                    (word_affine, pulse)
                };
                let affine = affine.then(Affine::about(centre(&glyph.rect), custom.motion, style.em));
                let fade_letter =
                    |color: [f32; 4]| if custom.alpha == 1. { color } else { color.map(|v| v * custom.alpha) };
                let (strip, weight) = if slot.weighted() && layout.stages != crate::weights::Stages::Exact {
                    let target = frame.target(index, style, &placement, custom, pulse);
                    layout.stages.select(style.weight.clamp(100., 900.), target)
                } else {
                    (0, 0.)
                };
                let rect = glyph.visible_rect(slot);
                let mut uv = uv_of(slot, rect, dpr);
                let offset = strip as f32 * slot.placement.weight_stride;
                uv[1] += offset;
                uv[3] += offset;
                let color = |c| {
                    let saturation = line_pose.saturation * word.saturation * pose.saturation * custom.saturation;
                    let brightness = line_pose.brightness * word.brightness * pose.brightness * custom.brightness;
                    let hue = line_pose.hue + word.hue + pose.hue + custom.hue;
                    let sepia = ink.map_or(0., |p| p.number(Fx::Sepia, 0.).clamp(0., 1.));
                    if saturation == 1. && brightness == 1. && hue == 0. && sepia == 0. {
                        return c;
                    }
                    filtered(
                        c,
                        &Placement { saturate: saturation, brightness, tint: Tint::new(sepia, hue), ..placement },
                    )
                };
                let gain = if placement.hdr {
                    let row = match group.kind {
                        RowKind::Main => 1.,
                        RowKind::Background(_) => gains.backing_gain,
                        RowKind::Romanization => gains.romanization_gain,
                    };
                    (row * line_pose.gain * word.gain * pose.gain * custom.gain).clamp(1., 4.)
                } else {
                    1.
                };
                let mut quad = Quad {
                    rect: to_canvas(affine.rect(rect), &placement),
                    uv,
                    unlit: fade_letter(color(unlit)),
                    lit: fade_letter(color(lit)),
                    ramp: sweep_ramp(slot, glyph, look.edge, theme.swipe_fade(), dpr),
                    wave: [weight, 0.0, Quad::TEXT, 0.0],
                };
                if let Some(p) = ink {
                    if let Some(f) = p.get(Fx::Feather) {
                        quad.ramp = sweep_ramp(slot, glyph, look.edge, f.max(0.001), dpr)
                    }
                    if let Some(angle) = p.get(Fx::Direction) {
                        let (sin, cos) = angle.to_radians().sin_cos();
                        let k = quad.ramp[0];
                        quad.ramp[0] = k * cos;
                        quad.ramp[1] = k * sin;
                        quad.ramp[2] += k * ((1. - cos) * (uv[0] + uv[2]) - sin * (uv[1] + uv[3])) * 0.5;
                    }
                    p.transform(&mut quad, affine, &placement);
                }
                if shadow_mix > 0. && group.kind == RowKind::Main {
                    let mut i = accent_start;
                    for (layers, alpha) in accent_layers {
                        if alpha <= 0. {
                            continue;
                        }
                        for &(color, x, y, _) in layers.iter().rev() {
                            let mut rect = quad.rect;
                            rect[0] += x;
                            rect[1] += y;
                            let shadow = fade_letter(premultiply(color, opacity * alpha));
                            blurs[i].quads.push(Quad { rect, unlit: shadow, lit: shadow, ..quad });
                            i += 1;
                        }
                    }
                }
                if !shadows.is_empty() {
                    for (i, &(color, x, y, _)) in shadows.iter().rev().enumerate() {
                        let mut rect = quad.rect;
                        rect[0] += x;
                        rect[1] += y;
                        let shadow = fade_letter(premultiply(color, opacity));
                        blurs[shadow_start + i].quads.push(Quad { rect, unlit: shadow, lit: shadow, ..quad });
                    }
                }
                if gain > 1. {
                    quad.wave[1] = gain.min(4. / gains.active_gain);
                }
                if glowing {
                    let lit = fade_letter(glow_color.map(|c| c * custom.glow));
                    let mut halo = Quad { unlit: [0.0; 4], lit, ..quad };
                    if gain > 1. {
                        halo.wave[1] = gain.min(4. / theme.glow_gain);
                    }
                    blurs.last_mut().unwrap().quads.push(halo);
                }
                if let Some(p) = ink.filter(|p| p.get(Fx::ShadowColor).is_some()) {
                    p.shadow(quad, opacity * custom.alpha, blurs);
                    glow_part = None;
                }
                let blur = (line_pose.blur + word.blur + pose.blur + custom.blur).clamp(0., 128.);
                if blur > 0. {
                    blurs.push(Blur { sigma: blur, quads: vec![quad] });
                    glow_part = None;
                } else {
                    out.push(quad);
                }
            }
            Owner::Note => {
                let swell =
                    swell(line, phase, Moment { lyric: placement.held_pulse.unwrap_or(moment.lyric), ..moment }, theme);
                let mut pivot = centre(&slot.rect);
                if line.instrumental {
                    let x = theme
                        .typography
                        .singer(line.agent.as_deref())
                        .and_then(|s| s.icon_origin)
                        .unwrap_or(theme.icon_origin);
                    pivot.0 = slot.rect.x + x * slot.rect.w;
                }
                if theme.instrumental_pulse_bottom {
                    pivot.1 = slot.rect.y + slot.rect.h;
                }
                let start_scale = if phase == Phase::Live
                    && !theme.reduced_motion
                    && theme.animate_instrumental
                    && moment.lyric >= line.start_s + theme.pulse_delay
                {
                    theme.pulse_from_scale
                } else {
                    1.
                };
                let pulse =
                    Affine::scale_about(pivot, start_scale + (theme.instrumental_pulse_scale - start_scale) * swell);
                let affine = line_affine.then(pulse).then(Affine::about(pivot, row.motion, layout.static_em));
                let mark = out.len();
                let idle = theme.instrumental_idle_opacity;
                let shown = if placement.held_pulse.is_some() && theme.icon_browsing_opacity.is_some() {
                    theme.icon_browsing_opacity.unwrap_or(idle)
                } else if idle < 1. {
                    idle + (1. - idle) * icon_share(line, phase, moment, theme)
                } else {
                    1.
                };
                let from = if phase == Phase::Live
                    && !theme.reduced_motion
                    && theme.animate_instrumental
                    && moment.lyric >= line.start_s + theme.pulse_delay
                {
                    theme.instrumental_pulse_from
                } else {
                    1.
                };
                let placement = Placement {
                    opacity: placement.opacity
                        * row.alpha
                        * shown
                        * (from + (theme.instrumental_pulse_opacity - from) * swell),
                    ..placement
                };
                if line.instrumental {
                    let pad = typ.icon_padding + typ.icon_box.border_px;
                    panel_quad(under, slot.rect.expand(pad, pad), affine, &placement, typ.icon_box);
                }
                if matches!(slot.ink, Ink::Native(..)) && theme.instrumental_pulse_glow.is_some() {
                    let share = active_share(line, phase, moment, theme);
                    let c = mix(layout.inactive, layout.active, share);
                    let ink = premultiply(filtered(c, &placement), placement.opacity);
                    let q = Quad {
                        rect: to_canvas(affine.rect(slot.rect), &placement),
                        uv: uv_of(slot, slot.rect, dpr),
                        unlit: ink,
                        lit: ink,
                        wave: [0., 0., Quad::TEXT, 0.],
                        ..Default::default()
                    };
                    if let Some(color) =
                        theme.instrumental_pulse_glow.filter(|_| swell > 0. && theme.instrumental_pulse_radius > 0.)
                    {
                        let glow = premultiply(filtered(color, &placement), placement.opacity * swell);
                        blurs.push(Blur {
                            quads: vec![Quad { unlit: glow, lit: glow, ..q }],
                            sigma: theme.instrumental_pulse_radius * 0.5,
                        });
                    }
                    out.push(q);
                } else if slot.ink == Ink::Ring {
                    push_ring(out, affine.rect(slot.rect), layout, line, phase, moment, &placement, theme, gains);
                } else if matches!(slot.ink, Ink::Dots { .. }) {
                    push_dots(out, slot, layout, line, phase, moment, affine, &placement, theme, gains);
                } else {
                    push_note(out, blurs, slot, layout, line, phase, moment, affine, &placement, theme, gains);
                }
                if let Some(c) = ink.and_then(|p| p.color(Fx::Color)) {
                    for q in &mut out[mark..] {
                        q.lit = premultiply(c, q.lit[3]);
                        q.unlit = premultiply(c, q.unlit[3]);
                    }
                }
            }
            Owner::Pill | Owner::Translation | Owner::Romanization | Owner::Credits | Owner::Icon => {
                let sung = |rest: Rgba, to: Option<Rgba>| match to {
                    Some(to) if active > 0.0 => mix(rest, to, active),
                    _ => rest,
                };
                let color = match slot.owner {
                    Owner::Pill => layout.pill_color,
                    Owner::Romanization => sung(layout.romanization_color, layout.romanization_active),
                    Owner::Translation => sung(layout.static_color, layout.static_active),
                    _ => layout.static_color,
                };
                // Decorations fade in and settle from 0.4em above when they first appear.
                let entry = match slot.owner {
                    Owner::Translation => theme.decoration_easing.at(placement.translation_entry),
                    Owner::Pill | Owner::Romanization => romanization,
                    _ => 1.0,
                };
                let mut slide = entry_slide(entry);
                let top = tops[usize::from(slot.owner == Owner::Translation)];
                let entering = entry < 1. && top.is_finite();
                if entering && theme.decoration_top {
                    slide.ty += top * (1. - slide.sy);
                }
                if slot.owner == Owner::Translation {
                    slide.ty += placement.translation_dy;
                }
                let color = ink.map_or(color, |p| sung(p.color(Fx::Color).unwrap_or(color), p.color(Fx::Active)));
                let flat = premultiply(filtered(color, &placement), placement.opacity * entry);
                if let Ink::Pill { radius, solid } = slot.ink {
                    // The default 5% white fill has a 10% border over it (14.5% total).
                    let fill = if solid { flat } else { flat.map(|v| v * (0.05 / 0.145)) };
                    let border = if solid { 0. } else { 1. };
                    under.insert(
                        floor,
                        rounded_box(slot.rect, line_affine.then(slide), &placement, fill, flat, radius, border),
                    );
                    continue;
                }
                let glyph = &slot.glyph;
                let mut rect = glyph.visible_rect(slot);
                if entering && theme.decoration_reveal > 0. {
                    let Some(crop) = reveal_rect(rect, top + theme.decoration_reveal * entry) else { continue };
                    rect = crop;
                }
                let mut quad = Quad {
                    rect: to_canvas(
                        line_affine
                            .then(slide)
                            .then(Affine::about(centre(&slot.rect), row.motion, layout.static_em))
                            .rect(rect),
                        &placement,
                    ),
                    uv: uv_of(slot, rect, dpr),
                    unlit: flat,
                    lit: flat,
                    ramp: [0.0, 0.0, 1.0, 0.0],
                    wave: [
                        0.0,
                        if placement.hdr {
                            match slot.owner {
                                Owner::Translation => gains.translation_gain,
                                Owner::Romanization => gains.romanization_gain,
                                _ => 0.,
                            }
                        } else {
                            0.
                        },
                        Quad::TEXT,
                        0.0,
                    ],
                };
                if let Some(p) = ink {
                    p.transform(&mut quad, line_affine.then(slide), &placement);
                    let tint = Tint::new(p.number(Fx::Sepia, 0.).clamp(0., 1.), row.hue);
                    quad.unlit = filtered(
                        quad.unlit,
                        &Placement { saturate: row.saturation, brightness: row.brightness, tint, ..placement },
                    )
                    .map(|v| v * row.alpha);
                    quad.lit = quad.unlit;
                    if placement.hdr && row.gain > 1. {
                        quad.wave[1] = (quad.wave[1].max(1.) * row.gain).min(4.);
                    }
                    p.shadow(quad, quad.lit[3], blurs);
                }
                if row.blur > 0. {
                    blurs.push(Blur { sigma: row.blur, quads: vec![quad] })
                } else {
                    out.push(quad);
                }
            }
        }
    }
    blurs.retain(|blur| blur.visible(placement.hdr));
}

/// A single procedural quad follows the actual instrumental interval, even
/// when motion is disabled or the listener seeks into the middle of a break.
#[allow(clippy::too_many_arguments)]
fn push_ring(
    out: &mut Vec<Quad>,
    rect: Rect,
    layout: &LineLayout,
    line: &Line,
    phase: Phase,
    moment: Moment,
    placement: &Placement,
    theme: &Theme,
    gains: crate::theme::LineGains,
) {
    let duration =
        (line.duration_s * theme.ring_scale - theme.ring_trim).max(if theme.ring_trim > 0. { 0.2 } else { 0.001 });
    let progress = match phase {
        Phase::Idle => 0.,
        Phase::Live => ((moment.lyric - line.start_s - theme.ring_delay) / duration).clamp(0., 1.),
        Phase::Exiting { .. } => 1.,
    };
    let remaining = (1. - progress) * duration;
    let settle = Easing::EASE_IN_OUT.at(remaining / (0.4 * duration).clamp(0.001, 0.8));
    let amplitude = theme.ring_amplitude * settle * moment.ring_motion;
    let angle =
        theme.ring_progress.unwrap_or_else(|| ((moment.lyric - line.start_s) / theme.ring_wave_s).rem_euclid(1.))
            * std::f32::consts::TAU;
    let rect = to_canvas(rect, placement);
    if placement.opacity > 0. && rect[2] > 0. {
        out.push(Quad {
            rect,
            uv: [-12., -12., 12., 12.],
            unlit: premultiply(
                filtered(theme.ring_track_color.unwrap_or(layout.inactive), placement),
                placement.opacity,
            ),
            lit: premultiply(
                highlight(
                    theme.ring_arc_color.unwrap_or(layout.active),
                    placement,
                    gains.active_gain * gains.instrumental_gain * gains.ring_gain,
                ),
                placement.opacity,
            ),
            ramp: [progress, if theme.ring_reverse { -angle } else { angle }, amplitude, theme.ring_lobes],
            wave: [24. / (rect[2] * placement.dpr), theme.ring_gap, Quad::RING, theme.ring_stroke * 0.5],
        });
    }
}

/// The instrumental note: the inactive note, and over it the note filling up from the bottom behind
/// a rippling surface that flattens as it rises.
#[allow(clippy::too_many_arguments)]
fn push_note(
    out: &mut Vec<Quad>,
    blurs: &mut Vec<Blur>,
    slot: &Slot,
    layout: &LineLayout,
    line: &Line,
    phase: Phase,
    moment: Moment,
    affine: Affine,
    placement: &Placement,
    theme: &Theme,
    gains: crate::theme::LineGains,
) {
    let dpr = placement.dpr;
    let rect = slot.glyph.rect;
    let uv = uv_of(slot, rect, dpr);
    let canvas_rect = to_canvas(affine.rect(rect), placement);
    let base = premultiply(filtered(layout.inactive, placement), placement.opacity);
    out.push(Quad {
        rect: canvas_rect,
        uv,
        unlit: base,
        lit: base,
        ramp: [0.0, 0.0, 1.0, 0.0],
        wave: [0.0, 0.0, Quad::TEXT, 0.0],
    });

    // The fill's pose, in view-box units (the note spans y 3 to 21 of 24).
    let span = line.duration_s.max(0.001);
    let t = moment.lyric - line.start_s;
    let (opacity, rise, flat, toward_low) = match phase {
        Phase::Idle => return,
        Phase::Exiting { since_ms, .. } => {
            let fade = if theme.animate_fade && theme.animate_instrumental {
                theme.fade_out_easing.at(((moment.now_ms - since_ms) / 1000.0) as f32 / theme.fade_out_s)
            } else {
                1.0
            };
            (1.0 - fade, 0.0, 1.2, 0.0)
        }
        // Lines go live a little before they start, to be ready; the note fills only from its start.
        Phase::Live if theme.animate_instrumental && t < 0.0 => return,
        Phase::Live if theme.animate_instrumental => {
            let progress = (t / span).clamp(0.0, 1.0);
            let rise = 18.72 + (-0.96 - 18.72) * progress;
            let flat = 1.2 + (0.0001 - 1.2) * Easing::EASE_IN.at(progress);
            let cycle = (t / theme.instrumental_oscillation_s).rem_euclid(1.0);
            let toward_low = 1.0 - (2.0 * Easing::EASE_IN_OUT.at(cycle) - 1.0).abs();
            // The fill fades in as it starts (`--blyrics-instrumental-fill-fade-duration`).
            let shown = theme.instrumental_fill_fade_easing.at(t / theme.instrumental_fill_fade_s);
            (shown, rise, flat, toward_low)
        }
        Phase::Live => {
            let progress = ((t + 2.0) / span).clamp(0.0, 1.0);
            (1.0, -0.96 * progress, 1.2 * (1.0 - Easing::EASE_IN.at(progress)), 0.0)
        }
    };
    if opacity <= 0.0 {
        return;
    }
    // The surface: y = 4 + (wave(x) - 4) * flat + rise, with wave(x) = 3 - a * sin(pi (x + 4) / 8.5).
    let unit = rect.h / 24.0;
    let texels_per_unit = unit * dpr;
    let level = 4.0 - flat + rise;
    let amplitude = 0.5 * (1.0 - 2.0 * toward_low) * flat;
    let freq = std::f32::consts::PI / (8.5 * texels_per_unit);
    // How lit a texel of `slot` is: `slope` per view-box unit below the surface, plus `bias`.
    let surface_ramp = |slot: &Slot, slope: f32, bias: f32| -> ([f32; 4], [f32; 4]) {
        let p = slot.placement;
        // View-box x and y of texel (u, v).
        let ux0 = (-p.tex.0 + p.origin.0) / texels_per_unit - rect.x / unit;
        let vy0 = (-p.tex.1 + p.origin.1) / texels_per_unit - rect.y / unit;
        let phase_shift = std::f32::consts::PI * (ux0 + 4.0) / 8.5;
        ([0.0, slope / texels_per_unit, slope * (vy0 - level) + bias, slope * amplitude], [freq, phase_shift, 0.0, 0.0])
    };
    // The fill's surface is antialiased over one device pixel.
    let (ramp, wave) = surface_ramp(slot, texels_per_unit, 0.0);

    let lit = premultiply(
        highlight(layout.active, placement, gains.active_gain * gains.instrumental_gain),
        opacity * placement.opacity,
    );
    let fill = Quad { rect: canvas_rect, uv, unlit: [0.0; 4], lit, ramp, wave: [wave[0], wave[1], Quad::TEXT, 0.0] };
    // Its glow is the filled part blurred by 5 units, as the DOM renderer's SVG blur was. Until the
    // surface has reached the note there is nothing filled, and nothing glows.
    let lowest_surface = level - amplitude.abs();
    if lowest_surface < NOTE_BOTTOM_UNITS {
        let glow = premultiply(
            highlight(layout.active, placement, theme.glow_gain * gains.instrumental_gain),
            0.6 * opacity * placement.opacity,
        );
        blurs.push(Blur { quads: vec![Quad { lit: glow, ..fill }], sigma: NOTE_GLOW_UNITS * unit });
    }
    out.push(fill);
}

/// How far the instrumental icon's beat has swelled, 0 to 1: it swells and settles once a period
/// (`--blyrics-instrumental-pulse-duration`) while the instrumental plays, and back to 0 as it ends.
/// The icon's scale goes toward `--blyrics-instrumental-pulse-scale` and its opacity toward
/// `--blyrics-instrumental-pulse-opacity` with it.
fn swell(line: &Line, phase: Phase, moment: Moment, theme: &Theme) -> f32 {
    let still = theme.instrumental_pulse_glow.is_none()
        && theme.pulse_from_scale == 1.
        && theme.instrumental_pulse_from == 1.
        && theme.instrumental_pulse_scale == 1.0
        && theme.instrumental_pulse_opacity == 1.0;
    if still || theme.reduced_motion || !theme.animate_instrumental {
        return 0.0;
    }
    let at = |lyric: f32| {
        let t = lyric - line.start_s - theme.pulse_delay;
        if t < 0.0 {
            return 0.0;
        }
        0.5 - 0.5 * (std::f32::consts::TAU * t / theme.instrumental_pulse_s).cos()
    };
    match phase {
        Phase::Idle => 0.0,
        Phase::Live => at(moment.lyric),
        Phase::Exiting { since_ms, lyric_s } => at(lyric_s) * (1.0 - exit_fade(since_ms, moment, theme)),
    }
}

/// The instrumental as three dots: inactive, and over them the lit colour sweeping across in
/// reading order over the instrumental, a dot's width soft.
#[allow(clippy::too_many_arguments)]
fn push_dots(
    out: &mut Vec<Quad>,
    slot: &Slot,
    layout: &LineLayout,
    line: &Line,
    phase: Phase,
    moment: Moment,
    affine: Affine,
    placement: &Placement,
    theme: &Theme,
    gains: crate::theme::LineGains,
) {
    let dpr = placement.dpr;
    let rect = slot.rect;
    let uv = uv_of(slot, rect, dpr);
    let canvas_rect = to_canvas(affine.rect(rect), placement);
    let base = premultiply(filtered(layout.inactive, placement), placement.opacity);
    let quad = Quad {
        rect: canvas_rect,
        uv,
        unlit: base,
        lit: base,
        ramp: [0.0, 0.0, 1.0, 0.0],
        wave: [0.0, 0.0, Quad::TEXT, 0.0],
    };
    out.push(quad);
    let (opacity, progress) = match phase {
        Phase::Idle => return,
        Phase::Exiting { since_ms, .. } => (1.0 - exit_fade(since_ms, moment, theme), 1.0),
        Phase::Live => {
            let t = moment.lyric - line.start_s;
            if t < 0.0 {
                return;
            }
            let progress =
                if theme.animate_instrumental { (t / line.duration_s.max(0.001)).clamp(0.0, 1.0) } else { 1.0 };
            (1.0, progress)
        }
    };
    if opacity <= 0.0 || progress <= 0.0 {
        return;
    }
    // How lit a texel is, as a ramp in the line's texels: 1 behind the edge, 0 a dot past it.
    let unit = rect.w * dpr / 24.;
    let soft = (rect.w * dpr * theme.dot_feather).max(1.);
    let edge = (theme.dot_start + (theme.dot_end - theme.dot_start) * progress) * unit + soft * progress;
    let range = if theme.dot_up {
        [uv[3], uv[1]]
    } else if line.rtl {
        [uv[2], uv[0]]
    } else {
        [uv[0], uv[2]]
    };
    let sign = (range[1] - range[0]).signum();
    let slope = -sign / soft;
    let mut ramp = [0., 0., (edge + sign * range[0]) / soft, 0.];
    ramp[usize::from(theme.dot_up)] = slope;
    let mut wave = [0., 0., Quad::TEXT, 0.];
    if theme.dot_wave > 0. && !theme.reduced_motion {
        let cycle = theme
            .dot_progress
            .unwrap_or_else(|| ((moment.lyric - line.start_s) / theme.instrumental_oscillation_s).rem_euclid(1.));
        let swing = 2. * (2. * Easing::EASE_IN_OUT.at(cycle) - 1.).abs() - 1.;
        ramp[3] = theme.dot_wave * unit * swing / soft;
        if ramp[3] != 0. {
            wave[0] = std::f32::consts::TAU / (theme.dot_wavelength * unit);
            wave[1] = (if theme.dot_up { 4. * unit - uv[0] } else { 10. * unit - uv[1] }) * wave[0];
        }
    }
    let lit = premultiply(
        highlight(layout.active, placement, gains.active_gain * gains.instrumental_gain),
        opacity * placement.opacity,
    );
    out.push(Quad { unlit: [0.0; 4], lit, ramp, wave, ..quad });
}

/// The note's lowest point in its 24-unit view box, which the fill rises from.
const NOTE_BOTTOM_UNITS: f32 = 21.0;
/// The fill's glow in the DOM renderer was an SVG blur with a standard deviation of 5 view-box units.
const NOTE_GLOW_UNITS: f32 = 5.0;

fn word_pulse(line: &Line, group: &crate::song::Group, lyric: f32, pulse: crate::theme::WordPulse) -> f32 {
    let first = &line.parts[group.parts[0]];
    let last = &line.parts[*group.parts.last().unwrap()];
    pulse.share(lyric - first.start_s, last.end_s() - first.start_s)
}

fn letter_inputs(theme: &Theme, inputs: &Inputs, glyph: &Glyph, style: &PartStyle, group: Rect) -> LetterInputs {
    let index = glyph.letter.unwrap_or(0);
    let rect = glyph.rect;
    let count = style.letters;
    let reach = ((group.w - rect.w) / 2.).max(1e-3);
    let position = ((centre(&rect).0 - centre(&group).0) / reach).clamp(-1., 1.);
    let (start, duration) = highlight_window(theme, inputs.part_ms, index, count);
    let elapsed = inputs.part_elapsed - start;
    let progress = if duration > 0. { (elapsed / duration).clamp(0., 1.) } else { u8::from(elapsed >= 0.) as f32 };
    LetterInputs { grapheme: glyph.grapheme, position, start, duration, progress }
}

pub(crate) fn motion_end(line: &Line, layout: &LineLayout, theme: &Theme) -> f32 {
    if theme.reduced_motion {
        return 0.;
    }
    let tracks = &theme.animations;
    let mut end = 0_f32;
    if theme.pulse.weight != 0. || theme.pulse.width != 0. || !theme.numeric.pulse.fields.is_empty() {
        if layout.flow.is_empty() {
            end = line.parts.iter().map(|p| p.end_s()).fold(0., f32::max) + theme.pulse.hold_s + theme.pulse.settle_s;
        } else {
            for cell in &layout.flow {
                end = end.max(cell.pulse_end(line, theme));
            }
        }
    }
    if tracks.letter.is_empty() && tracks.syllable.is_empty() && tracks.word.is_empty() {
        return end.max(row_end(line, theme));
    }
    let mut inputs = Inputs { line_ms: line.duration_s * 1000., ..Default::default() };
    if !tracks.word.is_empty() || !tracks.syllable.is_empty() {
        for (i, part) in line.parts.iter().enumerate() {
            let (start, span) = part_durations(line, i, &mut inputs);
            let first = line.groups[part.group].parts[0];
            if i == first {
                end = end.max(start + tracks.word.end_s(&inputs, span, part.group));
            }
            end = end.max(part.start_s + tracks.syllable.end_s(&inputs, part.duration_s, i - first));
        }
    }
    if !layout.timings.is_empty() {
        for (part, style) in line.parts.iter().zip(&layout.parts) {
            for timing in &layout.timings[style.timing_base..style.timing_base + style.letters as usize] {
                end = end.max(part.start_s + timing.end_s());
            }
        }
    } else if !tracks.letter.is_empty() {
        for slot in &layout.slots {
            let (Owner::Part(i), Some(j)) = (slot.owner, slot.glyph.letter) else { continue };
            let part = &line.parts[i];
            part_durations(line, i, &mut inputs);
            let group = layout.groups.get(part.group).copied().unwrap_or(slot.rect);
            inputs.letter =
                letter_inputs(layout.effects.get(i).unwrap_or(theme), &inputs, &slot.glyph, &layout.parts[i], group);
            end = end.max(part.start_s + tracks.letter.end_s(&inputs, part.duration_s, j as usize));
        }
    }
    end.max(row_end(line, theme))
}

fn row_end(line: &Line, theme: &Theme) -> f32 {
    if theme.animations.rows.is_empty() {
        return 0.;
    }
    let inputs = Inputs::for_line(line, line.start_s, 0., false, Default::default());
    theme
        .animations
        .rows
        .iter()
        .map(|(_, clips)| line.start_s + clips.end_s(&inputs, line.duration_s, 0))
        .fold(0., f32::max)
}

/// Shaping fixes cluster indices, positions and sweep windows. Keep their timing
/// with the layout, independent of texture eviction and the order of seeks.
pub(crate) fn prepare_timings(line: &Line, layout: &mut LineLayout, theme: &Theme) -> Option<Vec<Timing>> {
    let [base, parts, letters] = &theme.animations.gains;
    let mut inputs = Inputs::for_line(line, line.start_s, 0., false, Default::default());
    layout.gains.clear();
    layout.gains.extend(base.iter().map(|p| p.eval(&inputs).unwrap_or(1.)));
    if !parts.is_empty() {
        for i in 0..line.parts.len() {
            part_durations(line, i, &mut inputs);
            layout.gains.extend(parts.iter().map(|p| p.eval(&inputs).unwrap_or(1.)));
        }
    }
    let schedule = theme.animations.letter.schedule().filter(|_| theme.numeric.part.iter().all(|f| f.fixed()));
    if schedule.is_none() && letters.is_empty() {
        return None;
    }
    let mut len = 0;
    for style in &mut layout.parts {
        style.timing_base = len;
        len += style.letters as usize;
    }
    let offset = layout.gains.len();
    layout.gains.resize(offset + len * letters.len(), 1.);
    let mut timings = schedule.as_ref().map(|_| vec![Timing::default(); len]);
    for slot in &layout.slots {
        let Owner::Part(index) = slot.owner else {
            continue;
        };
        let style = &layout.parts[index];
        let group = layout.groups.get(line.parts[index].group).copied().unwrap_or(slot.rect);
        let mut inputs = Inputs { line_ms: line.duration_s * 1000., ..Default::default() };
        part_durations(line, index, &mut inputs);
        let glyph = &slot.glyph;
        let Some(i) = glyph.letter else {
            continue;
        };
        if i >= style.letters {
            return None;
        }
        inputs.letter = letter_inputs(layout.effects.get(index).unwrap_or(theme), &inputs, glyph, style, group);
        let index = style.timing_base + i as usize;
        for (j, p) in letters.iter().enumerate() {
            layout.gains[offset + index * letters.len() + j] = p.eval(&inputs).unwrap_or(1.);
        }
        if let Some(schedule) = &schedule {
            if let Some(t) = schedule.prepare(&inputs) {
                if let Some(times) = &mut timings {
                    times[index] = t;
                }
            } else {
                timings = None;
            }
        }
    }
    timings
}

pub(crate) fn part_durations(line: &Line, index: usize, inputs: &mut Inputs) -> (f32, f32) {
    let part = &line.parts[index];
    let group = &line.groups[part.group];
    let first = &line.parts[group.parts[0]];
    let last = &line.parts[*group.parts.last().unwrap()];
    let span = last.end_s() - first.start_s;
    inputs.words = line.groups.len() as u32;
    inputs.structure = part.structure;
    inputs.part_ms = if part.line_synced { 0. } else { part.duration_s * 1000. };
    inputs.word_ms = span.max(0.) * 1000.;
    (first.start_s, span)
}

fn part_clock<'a>(line: &'a Line, index: usize, theme: &Theme, moment: Moment, weight: f32) -> Clock<'a> {
    let lyric = moment.lyric;
    let part = &line.parts[index];
    let group = &line.groups[part.group];
    let duration = if part.duration_s > 0. { part.duration_s } else { line.duration_s };
    let mut inputs = Inputs::for_line(line, lyric, moment.distance, false, moment.frame);
    let (start, span) = part_durations(line, index, &mut inputs);
    let word_duration = if span > 0. { span } else { line.duration_s };
    inputs.part_elapsed = (lyric - part.start_s) * 1000.;
    inputs.word_elapsed = (lyric - start) * 1000.;
    inputs.part = ((lyric - part.start_s) / duration.max(0.001)).clamp(0., 1.);
    inputs.word = ((lyric - start) / word_duration.max(0.001)).clamp(0., 1.);
    Clock {
        gains: &[],
        weight,
        inputs,
        elapsed: lyric - part.start_s,
        duration,
        index: index - group.parts[0],
        expression: part.expression.as_ref().filter(|_| theme.expression_strength > 0.),
    }
}

/// Evaluate once per timed part, independent of the number of glyphs, masks
/// and shadows it owns. Width changes propagate in visual order on each row.
fn part_poses(
    line: &Line,
    layout: &LineLayout,
    theme: &Theme,
    moment: Moment,
    weight: f32,
    phase: Phase,
) -> Vec<(Pose, Pose, f32)> {
    let lyric = moment.lyric;
    let mut poses = Vec::with_capacity(line.parts.len());
    for (index, part) in line.parts.iter().enumerate() {
        let group = &line.groups[part.group];
        let mut clock = part_clock(line, index, theme, moment, weight);
        let [base, parts, _] = &theme.animations.gains;
        if !parts.is_empty() {
            clock.gains = &layout.gains[base.len() + index * parts.len()..];
        }
        let mut pose;
        let mut word = Pose::REST;
        let tracks = &theme.animations;
        {
            if !tracks.word.is_empty() {
                let first = &line.parts[group.parts[0]];
                let last = &line.parts[*group.parts.last().unwrap()];
                let duration = last.end_s() - first.start_s;
                let mut base = Pose::REST;
                if tracks.word.controls_motion() && (!theme.wobble_per_syllable || group.joining) {
                    base.motion = wobble(first.start_s, duration, group.long, phase, moment, theme);
                }
                word = tracks.word.resolve(
                    Clock {
                        elapsed: lyric - first.start_s,
                        duration: if duration > 0. { duration } else { line.duration_s },
                        index: part.group,
                        ..clock
                    },
                    &layout.history,
                    (1, part.group, 0),
                    moment.now_ms,
                    base,
                );
            }
            let mut base = Pose::REST;
            if tracks.syllable.controls_motion() && theme.wobble_per_syllable && !group.joining {
                base.motion = wobble(part.start_s, part.duration_s, group.long, phase, moment, theme);
            }
            pose = tracks.syllable.resolve(clock, &layout.history, (2, index, 0), moment.now_ms, base);
            // Preserve cursive connections across timed spans. A joined
            // word moves as one, while colour still follows each cue.
            if group.joining {
                pose.motion = Motion::IDENTITY;
            }
            if let Some(e) = clock.expression {
                let t = clock.elapsed / clock.duration.max(0.001);
                if (0.0..=1.0).contains(&t) {
                    let value = |key| e.value(key, t).unwrap_or(0.).clamp(0., 1.) * theme.expression_strength;
                    let strength = value("intensity");
                    if !group.joining {
                        pose.motion.sx *= 1. + value("stretch") * 0.25;
                        pose.motion.ty_em -= value("emphasis") * 0.1
                            + e.value("pitch", t).unwrap_or(0.).clamp(-24., 24.) * 0.0125 * theme.expression_strength;
                    }
                    pose.glow *= 1. + strength;
                    if pose.weight.is_none() && strength > 0. {
                        pose.weight = Some(clock.weight + (900. - clock.weight) * strength.min(1.));
                    }
                }
            }
        }

        if !theme.pulse.letter
            && theme.numeric.pulse.fields.is_empty()
            && theme.numeric.pulse.timeline.is_none()
            && theme.pulse.width != 0.
            && !group.joining
        {
            pose.motion.sx *= 1.
                + word.pulse_width * pose.pulse_width * theme.pulse.width * word_pulse(line, group, lyric, theme.pulse);
        }
        poses.push((pose, word, 0.));
    }
    // A letter, shadow and glow inherit the same offset. Never change line breaks
    // during playback or displace the next row when a word wraps.
    for i in 0..poses.len() {
        let Some(rect) = layout.parts[i].bounds else { continue };
        let extra = rect.w * (poses[i].0.motion.sx - 1.);
        if extra.abs() < 0.001 || rect.h > layout.parts[i].em * 1.6 {
            continue;
        }
        let origin = if layout.geometry.origin_x == 0. {
            0.
        } else if layout.geometry.origin_x == layout.geometry.width {
            1.
        } else {
            0.5
        };
        for (j, (_, _, shift)) in poses.iter_mut().enumerate() {
            let Some(other) = layout.parts[j].bounds else { continue };
            if line.parts[i].row != line.parts[j].row || (other.y - rect.y).abs() > 0.5 {
                continue;
            }
            let side = if i == j {
                0.5
            } else if other.x < rect.x {
                0.
            } else {
                1.
            };
            *shift += (side - origin) * extra;
        }
    }
    poses
}

/// Credits: static text at the resting line scale.
pub(crate) fn paint_static(
    out: &mut Vec<Quad>,
    layout: &LineLayout,
    color: crate::layout::Rgba,
    placement: Placement,
    scale: f32,
    typography: &crate::program::Typography,
) {
    let alpha = color[3] * placement.opacity;
    let flat = [color[0] * alpha, color[1] * alpha, color[2] * alpha, alpha];
    let panel = typography.credit_box;
    if panel.fill[3] > 0. || panel.border[3] > 0. {
        let mut rect = Rect { x: 0., y: 0., w: layout.geometry.width, h: layout.geometry.height };
        let pad = typography.credit_padding[2].max(0.).min(rect.w * 4.5);
        if typography.credit_fit {
            let mut left = rect.w;
            let mut right = 0_f32;
            for slot in &layout.slots {
                left = left.min(slot.rect.x);
                right = right.max(slot.rect.right());
            }
            if right > left {
                rect.x = left;
                rect.w = right - left;
            }
        }
        let affine = Affine::scale_about((0., rect.h / 2.), scale);
        panel_quad(out, rect.expand(pad, 0.), affine, &placement, panel);
    }
    let cy = layout.geometry.height / 2.0;
    for slot in &layout.slots {
        let r = slot.glyph.visible_rect(slot);
        let x = r.x * scale;
        let y = cy + (r.y - cy) * scale;
        out.push(Quad {
            rect: [x + placement.x, y + placement.y, r.w * scale, r.h * scale],
            uv: uv_of(slot, r, placement.dpr),
            unlit: flat,
            lit: flat,
            ramp: [0.0, 0.0, 1.0, 0.0],
            wave: [0.0, 0.0, Quad::TEXT, 0.0],
        });
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hover_replaces_active_shadows_only_when_configured() {
        assert_eq!(shadow_weights(0., 1., true), [0., 0.]);
        assert_eq!(shadow_weights(1., 1., false), [1., 0.]);
        assert_eq!(shadow_weights(1., 1., true), [0., 1.]);
        assert_eq!(shadow_weights(0.5, 0., true), [0.5, 0.]);
        assert_eq!(shadow_weights(1., 0.5, true), [0.5, 0.5]);
    }

    #[test]
    fn only_skip_text_glows_that_stay_below_an_sdr_step_even_in_overlap() {
        let faint = Quad { lit: [0.0001; 4], wave: [0., 0., Quad::TEXT, 0.], ..Default::default() };
        let mut glow = Blur { quads: vec![faint; 8], sigma: 4. };
        assert!(!glow.visible(false));
        assert!(glow.visible(true));
        glow.quads.extend([faint; 2]);
        assert!(glow.visible(false));
        glow.quads.truncate(1);
        glow.quads[0].lit[1] = 0.01;
        assert!(glow.visible(false));
        glow.quads[0] = Quad { unlit: [1.; 4], ..faint };
        assert!(glow.visible(false));
        glow.quads[0] = Quad { wave: [0., 0., Quad::RING, 0.], ..faint };
        assert!(glow.visible(false));
    }

    fn placement(saturate: f32, brightness: f32) -> Placement {
        Placement {
            x: 0.0,
            y: 0.0,
            dpr: 1.0,
            opacity: 1.0,
            translation_entry: 1.0,
            romanization_entry: 1.0,
            translation_dy: 0.0,
            hover_scale: (1.0, 0.0),
            hover_color: None,
            held_pulse: None,
            shadow_hover: 0.,
            hide_shadow: false,
            browsing_sung: false,
            plate_progress: 1.,
            hovered: 0.0,
            tint: None,
            saturate,
            brightness,
            hdr: false,
            rest_scale: 1.0,
            scale_x: 1.,
            weight: None,
            snap: true,
        }
    }

    #[test]
    fn credits_sample_only_their_packed_mask() {
        let theme = crate::program::ThemeProgram::default().theme(10.);
        let song = crate::song::Song {
            sync: SyncType::None,
            lines: vec![],
            credits: Some("A songwriter".into()),
            no_lyrics: false,
        };
        let mut engine = crate::layout::native::Typesetter::bundled();
        let mut credits = engine.measure(640., false, &song, &theme).unwrap().credits.unwrap();
        let slot = &mut credits.slots[0];
        let crop = Rect { x: slot.glyph.rect.x.ceil() + 2., y: 8., w: 80., h: 12. };
        slot.placement.crop = Some(crop);
        slot.placement.origin = (crop.x, crop.y);
        let mut quads = Vec::new();
        paint_static(&mut quads, &credits, [1.; 4], placement(1., 1.), 1., &theme.typography);
        assert_eq!(quads[0].uv, [0., 0., crop.w, crop.h]);
    }

    #[test]
    fn secondary_reveal_clips_glyphs_at_the_moving_edge() {
        let rect = Rect { x: 4., y: 12., w: 10., h: 8. };
        assert!(reveal_rect(rect, 11.).is_none());
        assert_eq!(reveal_rect(rect, 16.).unwrap().h, 4.);
        assert_eq!(reveal_rect(rect, 21.).unwrap().h, 8.);
    }

    #[test]
    fn gain_is_linear_light_and_only_affects_hdr_rgb() {
        let mut at = placement(1., 1.);
        let color = [1., 0.5, 0.01, 0.25];
        assert_eq!(highlight(color, &at, 2.), color);
        at.hdr = true;
        assert_eq!(highlight(color, &at, 1.), color);
        let boosted = highlight(color, &at, 2.);
        for (actual, expected) in boosted.into_iter().zip([1.353256, 0.685836, 0.02, 0.25]) {
            assert!((actual - expected).abs() < 0.00001);
        }
    }

    #[test]
    fn tint_respects_filter_order_and_alpha() {
        let mut p = placement(1., 1.);
        assert_eq!(Tint::new(0., 0.), None);
        p.tint = Tint::new(1., 0.);
        assert_eq!(filtered([1., 0., 0., 0.4], &p), [0.393, 0.349, 0.272, 0.4]);
        p.tint = Tint::new(0., 90.);
        let rotated = filtered([1., 0., 0., 0.4], &p);
        assert!((rotated[1] - 0.356).abs() < 1e-5);
        assert_eq!(rotated[3], 0.4);
    }

    #[test]
    fn line_filters_work_as_css_filters() {
        let red = [1.0, 0.0, 0.0, 0.5];
        assert_eq!(filtered(red, &placement(1.0, 1.0)), red);
        // saturate(0) leaves the luminance, as grey; the alpha is untouched.
        let grey = filtered(red, &placement(0.0, 1.0));
        assert!(grey[..3].iter().all(|c| (c - 0.213).abs() < 1e-6));
        assert_eq!(grey[3], 0.5);
        // brightness() scales the channels, clamped.
        assert_eq!(filtered([0.4, 0.8, 0.2, 1.0], &placement(1.0, 1.5)), [0.6, 1.0, 0.3, 1.0]);
    }
}
