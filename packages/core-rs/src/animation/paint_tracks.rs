use super::{mix, Binding, Clips, Clock, Easing, Program, Track};
use crate::{layout::Rgba, program::read_color};
use color::{AlphaColor, Oklab, Srgb};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum Property {
    Color,
    Unsung,
    Active,
    Past,
    Upcoming,
    Backing,
    GlowColor,
    LongColor,
    Background,
    Border,
    Backdrop,
    Accent,
    Tail,
    ShadowColor,
    ShadowX,
    ShadowY,
    ShadowBlur,
    Rotate,
    SkewX,
    SkewY,
    OriginX,
    OriginY,
    Sepia,
    GlowOpacity,
    Radius,
    Feather,
    Direction,
    PlateX,
    PlateY,
    PlateOrigin,
    Band(usize),
    Clip(usize),
    Stop(usize),
    BorderWidth,
    RadiusBox,
    Axis([u8; 4]),
}
use Property::*;

impl Property {
    fn parse(name: &str) -> Option<Self> {
        Some(match name {
            "color" => Color,
            "unsung-color" => Unsung,
            "active-color" => Active,
            "past-color" => Past,
            "upcoming-color" => Upcoming,
            "backing-color" => Backing,
            "glow-color" => GlowColor,
            "long-color" => LongColor,
            "background" => Background,
            "border-color" => Border,
            "backdrop" => Backdrop,
            "plate-accent-color" => Accent,
            "plate-tail-color" => Tail,
            "shadow-color" => ShadowColor,
            "shadow-x" => ShadowX,
            "shadow-y" => ShadowY,
            "shadow-blur" => ShadowBlur,
            "rotate" => Rotate,
            "skew-x" => SkewX,
            "skew-y" => SkewY,
            "origin-x" => OriginX,
            "origin-y" => OriginY,
            "sepia" => Sepia,
            "glow-opacity" => GlowOpacity,
            "radius-to" => Radius,
            "feather" => Feather,
            "direction" => Direction,
            "plate-scale" => PlateX,
            "plate-scale-y" => PlateY,
            "plate-origin" => PlateOrigin,
            _ if name.starts_with("plate-clip-") => Clip(name[11..].parse().ok()?),
            _ if name.starts_with("plate-bands-") => Band(name[12..].parse().ok()?),
            _ if name.starts_with("plate-keyframe-") => Stop(name[15..].parse().ok()?),
            "border-width" => BorderWidth,
            "border-radius" => RadiusBox,
            _ => Axis(name.strip_prefix("axis-")?.as_bytes().try_into().ok()?),
        })
    }
    fn neutral(self) -> f32 {
        match self {
            GlowOpacity | PlateX | PlateY => 1.,
            OriginX | OriginY | PlateOrigin => 0.5,
            _ => 0.,
        }
    }
}

fn lab(rgb: Rgba) -> Rgba {
    AlphaColor::<Srgb>::new(rgb).convert::<Oklab>().components
}
fn rgb(lab: Rgba) -> Rgba {
    let mut c = AlphaColor::<Oklab>::new(lab).convert::<Srgb>().components;
    for channel in &mut c[..3] {
        *channel = channel.clamp(0., lyrics_values::MAX_RGB);
    }
    c[3] = c[3].clamp(0., 1.);
    c
}
fn blend(a: Rgba, b: Rgba, t: f32) -> Rgba {
    [0, 1, 2, 3].map(|i| mix(a[i], b[i], t))
}

#[derive(Clone, Debug)]
enum Value {
    Constant(Rgba),
    Formula(Program),
    Gradient(Rgba, Rgba, Program),
}

impl Value {
    fn parse(s: &str) -> Option<Self> {
        if let Some((a, rest)) = s.split_once('|') {
            let (b, t) = rest.split_once('|')?;
            let (a, b) = (lab(read_color(a)?), lab(read_color(b)?));
            if let Ok(n) = t.parse::<f32>() {
                return Some(Self::Constant(blend(a, b, n.clamp(0., 1.))));
            }
            return Some(Self::Gradient(a, b, Program::parse(t)?));
        }
        if let Some(p) = Program::parse(s) {
            return Some(Self::Formula(p));
        }
        if let Ok(n) = s.parse::<f32>() {
            return n.is_finite().then_some(Self::Constant([n; 4]));
        }
        Some(Self::Constant(lab(read_color(s)?)))
    }
    fn at(&self, c: &Clock<'_>) -> Rgba {
        match self {
            Self::Constant(v) => *v,
            Self::Formula(p) => [c.value(p).unwrap_or(0.); 4],
            Self::Gradient(a, b, p) => blend(*a, *b, c.value(p).unwrap_or(0.).clamp(0., 1.)),
        }
    }
}

#[derive(Clone, Debug)]
pub(super) struct PaintTrack {
    key: Property,
    pub(super) extended: bool,
    relative: bool,
    stops: Track<Option<usize>>,
    values: Vec<Value>,
}
impl PaintTrack {
    pub(super) fn add(tracks: &mut Vec<Self>, name: &str, raw: &str, at: f32, easing: Easing) -> Option<()> {
        let key = Property::parse(name.strip_prefix("--paint-")?)?;
        let relative = raw.starts_with('+');
        let value = Value::parse(raw.strip_prefix('+').unwrap_or(raw))?;
        let i = tracks.iter().position(|t| t.key == key).unwrap_or_else(|| {
            tracks.push(Self { key, relative, extended: false, stops: Track::default(), values: Vec::new() });
            tracks.len() - 1
        });
        let track = &mut tracks[i];
        track.stops.push(at, Some(Some(track.values.len())), easing);
        if matches!(
            key,
            Color
                | Unsung
                | Active
                | Past
                | Upcoming
                | Backing
                | GlowColor
                | LongColor
                | Background
                | Border
                | Backdrop
                | Accent
                | Tail
                | ShadowColor
        ) {
            let high = |v| crate::theme::extended(rgb(v));
            track.extended |= match &value {
                Value::Constant(v) => high(*v),
                Value::Gradient(a, b, _) => high(*a) || high(*b),
                Value::Formula(_) => false,
            };
        }
        track.values.push(value);
        Some(())
    }
    pub(super) fn finish(&mut self) {
        self.stops.finish(None)
    }
}

#[derive(Clone, Debug, Default)]
pub(crate) struct Paint {
    pub pivot: Option<crate::layout::Rect>,
    values: std::collections::BTreeMap<Property, Rgba>,
    winners: std::collections::BTreeMap<Property, (usize, f64)>,
}
#[derive(Clone, Debug, Default)]
pub(crate) struct PaintBlend {
    current: std::collections::BTreeMap<Property, (usize, Rgba, Rgba, f64)>,
}
impl PaintBlend {
    pub fn resolve(&mut self, paint: &mut Paint, now: f64) {
        for (&key, &(winner, duration)) in &paint.winners {
            let target = paint.values.get(&key).copied().unwrap_or([key.neutral(); 4]);
            let (last, from, shown, start) =
                self.current.entry(key).or_insert((winner, target, target, now - duration));
            if winner != *last {
                *last = winner;
                *from = *shown;
                *start = now;
            }
            let t = ((now - *start) / duration).clamp(0., 1.) as f32;
            *shown = if t >= 1. { target } else { blend(*from, target, t) };
            if t < 1. {
                paint.values.insert(key, *shown);
            }
        }
    }
}
impl Paint {
    pub(crate) fn series<const N: usize>(&self, key: fn(usize) -> Property, base: [f32; N]) -> [f32; N] {
        std::array::from_fn(|i| self.number(key(i), base[i]))
    }
    pub fn needs_blend(&self) -> bool {
        !self.winners.is_empty()
    }
    pub fn get(&self, key: Property) -> Option<f32> {
        self.values.get(&key).map(|v| v[0])
    }
    pub fn number(&self, key: Property, base: f32) -> f32 {
        self.get(key).unwrap_or(base)
    }
    pub fn color(&self, key: Property) -> Option<Rgba> {
        self.values.get(&key).copied().map(rgb)
    }
    pub fn axes(&self) -> impl Iterator<Item = ([u8; 4], f32)> + '_ {
        self.values.iter().filter_map(|(k, v)| match k {
            Axis(tag) => Some((*tag, v[0])),
            _ => None,
        })
    }
    pub fn apply(&mut self, clips: &Clips, clock: Clock<'_>) {
        self.apply_at(clips, clock, None);
    }
    pub fn apply_at(&mut self, clips: &Clips, mut clock: Clock<'_>, bounds: Option<crate::layout::Rect>) {
        if let Some(expression) = clock.expression {
            clock.inputs.cues = super::Inputs::channels(Some(expression), clock.elapsed / clock.duration.max(0.001));
        }
        for (index, binding) in clips.0.iter().enumerate() {
            let Binding::Keyframes(c) = binding else { continue };
            if c.paint.is_empty() {
                continue;
            }
            let progress = c.progress(&clock);
            for track in &c.paint {
                let key = track.key;
                if let Some(duration) = clips.paint_handoff().filter(|_| !track.relative) {
                    let winner = self.winners.entry(key).or_insert((0, duration));
                    if progress.is_some() {
                        *winner = (index + 1, duration)
                    }
                }
                let Some(t) = progress else { continue };
                if matches!(key, Rotate | SkewX | SkewY) {
                    self.pivot = bounds;
                }
                let base = self.values.get(&key).copied().unwrap_or([key.neutral(); 4]);
                let read = |i: Option<usize>| {
                    i.map_or(if track.relative { [key.neutral(); 4] } else { base }, |i| track.values[i].at(&clock))
                };
                if let Some(mut v) = track.stops.map_at(t, read, blend) {
                    if track.relative {
                        v = if matches!(key, GlowOpacity | PlateX | PlateY) {
                            [base[0] * v[0]; 4]
                        } else {
                            [base[0] + v[0]; 4]
                        };
                    }
                    self.values.insert(key, v);
                }
            }
        }
    }
}
impl Clips {
    pub(crate) fn paints(&self) -> bool {
        self.paint_keys().next().is_some()
    }
    pub(super) fn paint_keys(&self) -> impl Iterator<Item = Property> + '_ {
        self.0
            .iter()
            .filter_map(|b| match b {
                Binding::Keyframes(c) => Some(&c.paint),
                _ => None,
            })
            .flatten()
            .map(|t| t.key)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        animation::Animations,
        program::{Keyframe, Keyframes},
    };

    fn stop(offset: &str, values: &[(&str, &str)]) -> Keyframe {
        Keyframe {
            offset: offset.into(),
            values: values.iter().map(|(k, v)| (format!("--paint-{k}"), (*v).into())).collect(),
        }
    }
    fn clock() -> Clock<'static> {
        Clock { weight: 400., elapsed: 0.5, duration: 1., index: 0, expression: None, inputs: Default::default() }
    }
    #[test]
    fn ordinary_motion_keeps_the_text_pipeline() {
        let a = Animations::read(16., &Keyframes::default(), |key| {
            if key == "--blyrics-line-animation" {
                "formula(opacity number 0.5)".into()
            } else {
                String::new()
            }
        });
        assert!(!a.paint && !a.axes && !a.affine() && a.rows.is_empty());
        assert_eq!(std::mem::size_of::<crate::gpu::Quad>(), 96);
    }
    #[test]
    fn interpolate_letters_and_formulas_in_oklab() {
        let rules = Keyframes::from([(
            "ink".into(),
            vec![
                stop("from", &[("active-color", "#f00")]),
                stop("to", &[("active-color", "#00f")]),
                stop("from, to", &[("shadow-color", "#f00|#00f|formula(value number 0.5)")]),
            ],
        )]);
        let a = Animations::read(16., &rules, |key| {
            if key == "--blyrics-letter-animation" {
                "ink".into()
            } else {
                String::new()
            }
        });
        assert!(a.paint && !a.axes && !a.affine());
        let mut p = Paint::default();
        p.apply(&a.letter, clock());
        for k in [Active, ShadowColor] {
            let [r, g, b, a] = p.color(k).unwrap();
            assert!(
                (r - 0.5504).abs() < 0.002 && (g - 0.3256).abs() < 0.002 && (b - 0.6365).abs() < 0.002 && a == 1.,
                "{r} {g} {b} {a}"
            );
        }
    }
    #[test]
    fn secondary_tracks_add_angles_and_multiply_glow() {
        let rules = Keyframes::from([(
            "a".into(),
            vec![stop("from, to", &[("rotate", "+20"), ("glow-opacity", "+0.5"), ("axis-ROND", "80")])],
        )]);
        let a = Animations::read(16., &rules, |key| {
            if key == "--blyrics-translation-animation" {
                "a, a".into()
            } else {
                String::new()
            }
        });
        assert!(a.affine() && a.axes);
        let mut p = Paint::default();
        p.apply(&a.rows[0].1, clock());
        assert_eq!(p.get(Rotate), Some(40.));
        assert_eq!(p.get(GlowOpacity), Some(0.25));
        assert_eq!(p.axes().next(), Some((*b"ROND", 80.)));
    }
    #[test]
    fn a_new_color_winner_starts_from_the_last_displayed_color() {
        let mut state = PaintBlend::default();
        let mut sample = |id, value, now| {
            let mut p = Paint::default();
            p.values.insert(Color, [value, 0., 0., 1.]);
            p.winners.insert(Color, (id, 100.));
            state.resolve(&mut p, now);
            p.get(Color).unwrap()
        };
        assert_eq!(sample(1, 0., 0.), 0.);
        assert_eq!(sample(2, 1., 10.), 0.);
        assert_eq!(sample(2, 1., 60.), 0.5);
        assert_eq!(sample(1, 0., 61.), 0.5);
        assert_eq!(sample(1, 0., 161.), 0.);
    }
}
