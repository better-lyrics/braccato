//! Theme keyframes. Resolve CSS once on theme/layout changes, then sample from the
//! media clock. A track can be evaluated out of order, including after a seek.
use crate::formula::{Inputs, Program, Window};
use crate::program::{Keyframe, Keyframes};
use crate::{easing::Easing, theme::Motion};
use lyrics_values::formula::Property as FormulaProperty;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pose {
    pub motion: Motion,
    pub alpha: f32,
    pub glow: f32,
    pub glow_radius: Option<f32>,
    pub weight: Option<f32>,
    pub envelope: f32,
    pub pulse_weight: f32,
    pub pulse_width: f32,
    pub weight_delta: f32,
    pub width: f32,
    pub spacing: [f32; 2],
    pub radius_delta: f32,
    pub blur: f32,
    pub brightness: f32,
    pub saturation: f32,
    pub hue: f32,
}

impl Pose {
    pub const REST: Self = Self {
        motion: Motion::IDENTITY,
        alpha: 1.,
        glow: 1.,
        glow_radius: None,
        weight: None,
        envelope: 1.,
        pulse_weight: 1.,
        pulse_width: 1.,
        weight_delta: 0.,
        width: 0.,
        spacing: [0.; 2],
        radius_delta: 0.,
        blur: 0.,
        brightness: 1.,
        saturation: 1.,
        hue: 0.,
    };
    fn lerp(a: Self, b: Self, t: f32, weight: f32) -> Self {
        Pose {
            motion: Motion::lerp(a.motion, b.motion, t),
            alpha: mix(a.alpha, b.alpha, t),
            glow: mix(a.glow, b.glow, t),
            glow_radius: a
                .glow_radius
                .or(b.glow_radius)
                .map(|_| mix(a.glow_radius.unwrap_or(0.), b.glow_radius.unwrap_or(0.), t)),
            weight: a.weight.or(b.weight).map(|_| mix(a.weight.unwrap_or(weight), b.weight.unwrap_or(weight), t)),
            envelope: mix(a.envelope, b.envelope, t),
            pulse_weight: mix(a.pulse_weight, b.pulse_weight, t),
            pulse_width: mix(a.pulse_width, b.pulse_width, t),
            weight_delta: mix(a.weight_delta, b.weight_delta, t),
            width: mix(a.width, b.width, t),
            spacing: std::array::from_fn(|i| mix(a.spacing[i], b.spacing[i], t)),
            radius_delta: mix(a.radius_delta, b.radius_delta, t),
            blur: mix(a.blur, b.blur, t),
            brightness: mix(a.brightness, b.brightness, t),
            saturation: mix(a.saturation, b.saturation, t),
            hue: mix(a.hue, b.hue, t),
        }
    }
    pub fn compose(self, inner: Self) -> Self {
        Self {
            motion: self.motion.then(inner.motion),
            alpha: self.alpha * inner.alpha,
            glow: self.glow * inner.glow,
            glow_radius: inner.glow_radius.or(self.glow_radius),
            weight: inner.weight.or(self.weight),
            envelope: self.envelope * inner.envelope,
            pulse_weight: self.pulse_weight * inner.pulse_weight,
            pulse_width: self.pulse_width * inner.pulse_width,
            weight_delta: self.weight_delta + inner.weight_delta,
            width: self.width + inner.width,
            spacing: [self.spacing[0] + inner.spacing[0], self.spacing[1] + inner.spacing[1]],
            radius_delta: self.radius_delta + inner.radius_delta,
            blur: self.blur + inner.blur,
            brightness: self.brightness * inner.brightness,
            saturation: self.saturation * inner.saturation,
            hue: self.hue + inner.hue,
        }
    }
}

pub(crate) fn segment(start: f32, duration: f32, time: f32, easing: Easing) -> f32 {
    easing.at((time - start) / duration)
}

/// A word's added weight and horizontal expansion follow the same envelope.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WordPulse {
    pub letter: bool,
    pub weight: f32,
    pub width: f32,
    pub start: f32,
    pub attack_s: f32,
    pub attack_easing: Easing,
    pub hold_s: f32,
    pub settle_s: f32,
    pub settle_easing: Option<Easing>,
}

impl WordPulse {
    /// The cluster's share of its own timed span follows the sweep, even in
    /// a multi-syllable word. Each cluster releases on its own clock.
    pub fn cluster(self, elapsed: f32, duration: f32, offset: f32, width: f32) -> f32 {
        let span = duration * (1. - self.start);
        let local = elapsed - duration * self.start - span * offset;
        self.share_from(local, span * width, 0.)
    }

    pub fn share(self, elapsed: f32, duration: f32) -> f32 {
        self.share_from(elapsed, duration, duration * self.start)
    }

    fn share_from(self, elapsed: f32, duration: f32, start: f32) -> f32 {
        if elapsed < start || duration <= 0. {
            return 0.;
        }
        // Short clusters can pass the highlight in a single frame. Let their
        // attacks overlap, while retaining the cue-bound attack in word mode.
        let attack = if self.letter { self.attack_s } else { self.attack_s.min((duration - start).max(0.001)) };
        let peak = start + attack;
        if elapsed < peak {
            return segment(start, attack, elapsed, self.attack_easing).clamp(0., 1.);
        }
        let release = duration.max(peak) + self.hold_s;
        if elapsed <= release {
            return 1.;
        }
        let t = (elapsed - release) / self.settle_s;
        if t >= 1. {
            return 0.;
        }
        match self.settle_easing {
            Some(easing) => 1. - easing.at(t).clamp(0., 1.),
            None => (1. - t).powi(2),
        }
    }
}

#[derive(Clone, Debug)]
struct Stop<T> {
    at: f32,
    value: T,
    easing: Easing,
}

#[derive(Clone, Debug, Default)]
struct Track<T>(Vec<Stop<T>>);

impl<T: Copy> Track<T> {
    fn push(&mut self, at: f32, value: Option<T>, easing: Easing) {
        if let Some(value) = value {
            self.0.push(Stop { at, value, easing });
        }
    }

    fn finish(&mut self, rest: T) {
        if self.0.is_empty() {
            return;
        }
        self.0.sort_by(|a, b| a.at.total_cmp(&b.at));
        if self.0[0].at > 0. {
            self.0.insert(0, Stop { at: 0., value: rest, easing: Easing::Linear });
        }
        if self.0.last().unwrap().at < 1. {
            self.push(1., Some(rest), Easing::Linear);
        }
    }

    fn at(&self, t: f32, mix: impl Fn(T, T, f32) -> T) -> Option<T> {
        self.map_at(t, |v| v, mix)
    }
    fn map_at<U>(&self, t: f32, value: impl Fn(T) -> U, mix: impl Fn(U, U, f32) -> U) -> Option<U> {
        if t == 1. {
            return self.0.last().map(|stop| value(stop.value));
        }
        let end = self.0.partition_point(|k| k.at <= t);
        let a = self.0.get(end.saturating_sub(1))?;
        if end == 0 {
            return Some(value(a.value));
        }
        let Some(b) = self.0.get(end) else { return Some(value(a.value)) };
        let u = segment(a.at, b.at - a.at, t, a.easing);
        Some(mix(value(a.value), value(b.value), u))
    }
}

use lyrics_values::scalar as number;
use lyrics_values::{parts, seconds, time};

fn mix(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Channel {
    WeightDelta,
    Width,
    Spacing(bool),
    Radius(bool),
    Blur,
    Brightness,
    Saturation,
    Hue,
}
impl Channel {
    fn parse(name: &str, raw: &str) -> Option<(Self, f32)> {
        let relative = raw.starts_with('+');
        let value = raw.strip_prefix('+').unwrap_or(raw);
        let kind = match name {
            "font-weight" if relative => Self::WeightDelta,
            "width" => Self::Width,
            "letter-spacing" => Self::Spacing(value.ends_with("em")),
            "glow-radius" => Self::Radius(relative),
            "blur" => Self::Blur,
            "brightness" => Self::Brightness,
            "saturate" => Self::Saturation,
            "hue-rotate" => Self::Hue,
            _ => return None,
        };
        Some((kind, lyrics_values::motion_value(name, value)? as f32))
    }
    fn rest(self) -> f32 {
        if matches!(self, Self::Brightness | Self::Saturation) {
            1.
        } else {
            0.
        }
    }
    fn apply(self, pose: &mut Pose, value: f32) {
        match self {
            Self::WeightDelta => pose.weight_delta = value,
            Self::Width => pose.width = value,
            Self::Spacing(em) => pose.spacing[em as usize] = value,
            Self::Radius(false) => pose.glow_radius = Some(value),
            Self::Radius(true) => pose.radius_delta = value,
            Self::Blur => pose.blur = value,
            Self::Brightness => pose.brightness = value,
            Self::Saturation => pose.saturation = value,
            Self::Hue => pose.hue = value,
        }
    }
}

#[derive(Clone, Debug)]
struct FormulaTrack {
    name: String,
    stops: Track<Option<usize>>,
    values: Vec<Program>,
}

impl FormulaTrack {
    fn sample(&self, progress: f32, clock: &Clock<'_>) -> Pose {
        let read = |index: Option<usize>| {
            let program = index.map_or(&self.values[0], |i| &self.values[i]);
            let value = index.and_then(|_| clock.value(program)).unwrap_or_else(|| program.neutral(clock.weight));
            program.with_value(value)
        };
        self.stops.map_at(progress, read, |a, b, t| Pose::lerp(a, b, t, clock.weight)).unwrap_or(Pose::REST)
    }
}

#[derive(Clone, Debug)]
struct Clip {
    paint: Vec<paint_tracks::PaintTrack>,
    formulas: Vec<FormulaTrack>,
    timing: [Option<Program>; 3],
    motion: Track<Motion>,
    alpha: Track<f32>,
    glow: Track<f32>,
    weight: Track<Option<f32>>,
    channels: Vec<(Channel, Track<f32>)>,
    duration: Option<f32>,
    delay: f32,
    stagger: f32,
    repeat: u16,
    alternate: bool,
    channel: Option<String>,
    timeline: Option<Program>,
    condition: Option<Program>,
}

impl Clip {
    fn read<'a>(root: f32, rule: &[Keyframe], args: impl Iterator<Item = &'a str>) -> Option<Self> {
        let mut clip = Self {
            paint: Vec::new(),
            motion: Track(Vec::new()),
            alpha: Track::default(),
            glow: Track::default(),
            formulas: Vec::new(),
            timing: Default::default(),
            channels: Vec::new(),
            weight: Track::default(),
            duration: None,
            delay: 0.,
            stagger: 0.,
            repeat: 1,
            alternate: false,
            channel: None,
            timeline: None,
            condition: None,
        };
        let mut times = 0;
        for arg in args {
            if let Some(s) = arg.strip_prefix("stagger(").and_then(|s| s.strip_suffix(')')) {
                clip.stagger = seconds(time(s)?);
            } else if let Some(s) = arg.strip_prefix("expression(").and_then(|s| s.strip_suffix(')')) {
                clip.channel = Some(s.to_owned());
            } else if arg == "alternate" {
                clip.alternate = true;
            } else if times == 2 {
                clip.repeat = arg.parse::<u16>().ok()?.clamp(1, 256);
            } else if times == 0 {
                clip.duration = Some(seconds(time(arg)?).max(0.001));
                times += 1;
            } else {
                clip.delay = seconds(time(arg)?);
                times += 1;
            }
        }
        for key in rule.iter().take(256) {
            let get = |name: &str| key.values.get(name).cloned().unwrap_or_default();
            let ease = get("animation-timing-function");
            let easing = if ease.is_empty() { Easing::Linear } else { Easing::parse(&ease) };
            let transform = get("transform");
            for offset in parts(&key.offset, ',').take(64) {
                let at = lyrics_values::offset(offset)?;
                clip.motion.push(at, (!transform.is_empty()).then(|| Motion::parse(&transform, root)), easing);
                clip.alpha.push(at, number(&get("opacity")), easing);
                clip.glow.push(at, number(&get("--blyrics-glow-multiplier")), easing);
                if let Some(value) = key.values.get("font-weight").filter(|v| !v.starts_with('+')) {
                    clip.weight.push(at, number(value).map(Some), easing);
                }
                for (name, raw) in &key.values {
                    if paint_tracks::PaintTrack::add(&mut clip.paint, name, raw, at, easing).is_some() {
                        continue;
                    }
                    if let Some(p) = Program::parse(raw) {
                        let index = clip.formulas.iter().position(|f| f.name == *name).unwrap_or_else(|| {
                            clip.formulas.push(FormulaTrack {
                                name: name.clone(),
                                stops: Track::default(),
                                values: Vec::new(),
                            });
                            clip.formulas.len() - 1
                        });
                        let track = &mut clip.formulas[index];
                        track.stops.push(at, Some(Some(track.values.len())), easing);
                        track.values.push(p);
                        continue;
                    }
                    let Some((kind, value)) = Channel::parse(name, raw) else { continue };
                    let idx = clip.channels.iter().position(|(k, _)| *k == kind).unwrap_or_else(|| {
                        clip.channels.push((kind, Track::default()));
                        clip.channels.len() - 1
                    });
                    clip.channels[idx].1.push(at, Some(value), easing);
                }
            }
        }
        for track in &mut clip.paint {
            track.finish()
        }
        for track in &mut clip.formulas {
            track.stops.finish(None);
        }
        clip.motion.finish(Motion::IDENTITY);
        clip.alpha.finish(1.);
        clip.glow.finish(1.);
        clip.weight.finish(None);
        for (kind, track) in &mut clip.channels {
            track.finish(kind.rest());
        }
        Some(clip)
    }

    #[cfg(test)]
    fn sample(&self, clock: &Clock<'_>) -> Pose {
        self.active_sample(clock).unwrap_or(Pose::REST)
    }
    fn progress(&self, clock: &Clock<'_>) -> Option<f32> {
        if let Some(condition) = &self.condition {
            if condition.eval(&clock.inputs).unwrap_or(0.) == 0. {
                return None;
            }
        }
        let progress = if let Some(timeline) = &self.timeline {
            timeline.eval(&clock.inputs)?
        } else if let Some(name) = &self.channel {
            if !(0.0..=clock.duration).contains(&clock.elapsed) {
                return None;
            }
            let value = clock.expression?.value(name, clock.elapsed / clock.duration.max(0.001))?;
            value.clamp(0., 1.)
        } else {
            let (delay, duration) = self.interval(&clock.inputs, clock.duration, clock.index);
            let t = (clock.elapsed - delay) / duration;
            if !(0.0..=self.repeat as f32).contains(&t) {
                return None;
            }
            self.iteration_progress(t)
        };
        Some(progress)
    }
    fn active_sample(&self, clock: &Clock<'_>) -> Option<Pose> {
        let progress = self.progress(clock)?;
        Some(
            self.formulas
                .iter()
                .fold(self.at(progress, clock.weight), |pose, track| pose.compose(track.sample(progress, clock))),
        )
    }

    fn interval(&self, inputs: &Inputs, duration: f32, index: usize) -> (f32, f32) {
        let seconds = |i: usize, default: f32| {
            self.timing[i].as_ref().and_then(|p| p.eval(inputs)).map_or(default, |ms| ms * 0.001)
        };
        (
            seconds(1, self.delay) + seconds(2, self.stagger) * index as f32,
            seconds(0, self.duration.unwrap_or(duration)).max(0.001),
        )
    }

    fn iteration_progress(&self, t: f32) -> f32 {
        let iteration = (t.floor() as u16).min(self.repeat - 1);
        let pos = t - iteration as f32;
        if self.alternate && iteration % 2 == 1 {
            1. - pos
        } else {
            pos
        }
    }

    fn at(&self, progress: f32, weight: f32) -> Pose {
        // Most letters are waiting at the first stop or holding the last.
        // A repeated zero offset or linear() jump still needs normal sampling.
        let motion = match self.motion.0.as_slice() {
            [a, b, ..] if progress == 0. && b.at > 0. && !matches!(a.easing, Easing::Stops(_)) => a.value,
            _ => self.motion.at(progress, Motion::lerp).unwrap_or(Motion::IDENTITY),
        };
        if self.channels.is_empty() && self.alpha.0.is_empty() && self.glow.0.is_empty() && self.weight.0.is_empty() {
            return Pose { motion, ..Pose::REST };
        }
        let mut pose = Pose {
            motion,
            alpha: self.alpha.at(progress, mix).unwrap_or(1.).clamp(0., 1.),
            glow_radius: None,
            glow: self.glow.at(progress, mix).unwrap_or(1.).clamp(0., 4.),
            weight: self
                .weight
                .at(progress, |a, b, t| Some(mix(a.unwrap_or(weight), b.unwrap_or(weight), t)))
                .flatten(),
            ..Pose::REST
        };
        for (kind, track) in &self.channels {
            if let Some(v) = track.at(progress, mix) {
                kind.apply(&mut pose, v);
            }
        }
        pose
    }
}

#[derive(Clone, Copy)]
pub struct Clock<'a> {
    pub weight: f32,
    pub elapsed: f32,
    pub duration: f32,
    pub index: usize,
    pub expression: Option<&'a Expression>,
    pub inputs: Inputs,
}

impl Clock<'_> {
    fn value(&self, p: &Program) -> Option<f32> {
        p.eval(&self.inputs)
    }
}

#[derive(Clone, Debug, Default)]
pub struct Clips(Vec<Binding>, Option<Box<handoff::Plan>>);
mod handoff;
mod paint_tracks;
pub(crate) use handoff::History;
pub(crate) use paint_tracks::{Paint, PaintBlend, Property};

#[derive(Clone, Debug)]
enum Binding {
    Keyframes(Box<Clip>),
    Formula { program: Program, persistent: bool },
}

impl Binding {
    fn active_sample(&self, clock: &Clock<'_>) -> Option<Pose> {
        match self {
            Self::Keyframes(clip) => clip.active_sample(clock),
            Self::Formula { program, persistent } => {
                if !persistent && !(0.0..=clock.duration).contains(&clock.elapsed) {
                    return None;
                }
                clock.value(program).map(|v| program.with_value(v))
            }
        }
    }

    fn uses_cues(&self) -> bool {
        match self {
            Self::Formula { program, .. } => program.code.uses_cues,
            Self::Keyframes(clip) => clip
                .timeline
                .iter()
                .chain(&clip.condition)
                .chain(clip.timing.iter().flatten())
                .chain(clip.formulas.iter().flat_map(|f| &f.values))
                .any(|p| p.code.uses_cues),
        }
    }
}

/// Per-cluster data for clips that share a timeline. A bit per binding keeps
/// each condition independent and preserves the theme's composition order.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Timing {
    start: f32,
    duration: f32,
    enabled: u16,
    highlight: bool,
}

impl Timing {
    pub(crate) fn end_s(self) -> f32 {
        if self.enabled == 0 {
            0.
        } else {
            (self.start + self.duration) * 0.001
        }
    }

    fn progress(self, elapsed_ms: f32) -> Option<f32> {
        let local = elapsed_ms - self.start;
        let progress = if self.duration == 0. {
            // An untimed highlight is a step at the word onset.
            u8::from(local >= 0.) as f32
        } else {
            let t = local / self.duration;
            if !self.highlight && (!t.is_finite() || t.abs() > 1e6) {
                return None;
            }
            t.clamp(0., 1.)
        };
        Some(progress)
    }

    /// The seconds after its part starts that it moves over.
    pub(crate) fn span(self) -> Option<(f32, f32)> {
        (self.enabled != 0).then(|| ordered(self.start, self.duration))
    }
}

/// Milliseconds from a start over a length, which a formula can make negative, as seconds in order.
fn ordered(start: f32, length: f32) -> (f32, f32) {
    let end = start + length;
    (start.min(end) * 0.001, start.max(end) * 0.001)
}

pub(crate) struct Schedule<'a> {
    bindings: &'a [Binding],
    window: Window<'a>,
}

impl Schedule<'_> {
    pub fn prepare(&self, inputs: &Inputs) -> Option<Timing> {
        let (start, duration) = self.window.resolve(inputs)?;
        let mut enabled = 0;
        for (i, binding) in self.bindings.iter().enumerate() {
            let Binding::Keyframes(clip) = binding else {
                return None;
            };
            if clip.condition.as_ref().is_none_or(|p| p.eval(inputs).unwrap_or(0.) != 0.) {
                enabled |= 1 << i;
            }
        }
        Some(Timing { start, duration, enabled, highlight: self.window.highlight() })
    }
}

pub(crate) struct AdvanceTrack<'a> {
    weight: &'a Track<f32>,
    width: &'a Track<f32>,
}

impl AdvanceTrack<'_> {
    pub fn sample(&self, timing: Timing, elapsed: f32) -> [f32; 2] {
        if timing.enabled == 0 {
            return [0.; 2];
        }
        let Some(t) = timing.progress(elapsed) else { return [0.; 2] };
        let index = self.width.0.partition_point(|s| s.at <= t).saturating_sub(1);
        let start = &self.width.0[index];
        let weight = self.weight.0[index].value;
        let Some(end) = self.width.0.get(index + 1) else { return [weight, start.value] };
        let u = segment(start.at, end.at - start.at, t, start.easing);
        [mix(weight, self.weight.0[index + 1].value, u), mix(start.value, end.value, u)]
    }
}

impl Clips {
    pub(crate) fn advance_track(&self) -> Option<AdvanceTrack<'_>> {
        if self.1.is_some() {
            return None;
        }
        let [Binding::Keyframes(clip)] = self.0.as_slice() else { return None };
        if !clip.formulas.is_empty()
            || !clip.motion.0.is_empty()
            || !clip.weight.0.is_empty()
            || !clip.glow.0.is_empty()
            || !clip.alpha.0.is_empty()
        {
            return None;
        }
        let [(Channel::WeightDelta, weight), (Channel::Width, width)] = clip.channels.as_slice() else { return None };
        if weight.0.last()?.value != 0.
            || width.0.last()?.value != 0.
            || weight.0.len() != width.0.len()
            || !weight.0.iter().zip(&width.0).all(|(a, b)| a.at == b.at && a.easing == b.easing)
        {
            return None;
        }
        Some(AdvanceTrack { weight, width })
    }

    #[cfg(any(target_arch = "wasm32", test))]
    pub(crate) fn empty_duration(&self) -> f32 {
        self.0.iter().fold(0., |end, binding| match binding {
            Binding::Keyframes(c) => end.max(c.delay + c.duration.unwrap_or(0.) * c.repeat as f32),
            _ => end,
        })
    }

    pub(crate) fn empty_pose(&self, elapsed: f32, weight: f32) -> Pose {
        self.0.iter().fold(Pose::REST, |pose, binding| {
            let Binding::Keyframes(c) = binding else { return pose };
            let Some(duration) = c.duration else { return pose };
            let t = ((elapsed - c.delay) / duration.max(0.001)).clamp(0., c.repeat as f32);
            pose.compose(c.at(c.iteration_progress(t), weight))
        })
    }

    pub(crate) fn end_s(&self, inputs: &Inputs, duration: f32, index: usize) -> f32 {
        self.0.iter().fold(0., |end, binding| {
            let Binding::Keyframes(clip) = binding else { return end };
            if clip.channel.is_some()
                || clip.condition.as_ref().is_some_and(|p| p.fixed() && p.eval(inputs).unwrap_or(0.) == 0.)
            {
                return end;
            }
            if let Some(timeline) = &clip.timeline {
                return timeline
                    .window()
                    .and_then(|w| w.resolve(inputs))
                    .map_or(end, |(start, span)| end.max((start + span) * 0.001));
            }
            let (delay, span) = clip.interval(inputs, duration, index);
            end.max(delay + span * clip.repeat as f32)
        })
    }

    /// The seconds the clips move over, from the start of what they are on, which lasts `duration`. Outside
    /// them they hold still. `None` where one can follow something other than that clock.
    pub(crate) fn span(&self, inputs: &Inputs, duration: f32, index: usize) -> Option<(f32, f32)> {
        let mut span = (f32::INFINITY, f32::NEG_INFINITY);
        for binding in &self.0 {
            let (from, until) = match binding {
                Binding::Formula { .. } => (0., duration),
                Binding::Keyframes(clip) => {
                    if clip.timing.iter().chain([&clip.condition]).flatten().any(|p| !p.fixed()) {
                        return None;
                    }
                    if let Some(timeline) = &clip.timeline {
                        if clip.formulas.iter().any(|track| !track.values.iter().all(Program::fixed)) {
                            return None;
                        }
                        let (start, span) = timeline.window()?.resolve(inputs)?;
                        ordered(start, span)
                    } else if clip.channel.is_some() {
                        (0., duration)
                    } else {
                        let (delay, once) = clip.interval(inputs, duration, index);
                        (delay, delay + once * clip.repeat as f32)
                    }
                }
            };
            span = (span.0.min(from), span.1.max(until));
        }
        span.1 += self.handover_s();
        Some(span)
    }

    /// How much longer than its span an animation can last, in seconds, for being handed over at its end.
    pub(crate) fn handover_s(&self) -> f32 {
        self.1.as_ref().map_or(0., |plan| crate::paint::handover_s(plan.duration()))
    }

    pub(crate) fn schedule(&self) -> Option<Schedule<'_>> {
        let Binding::Keyframes(first) = self.0.first()? else {
            return None;
        };
        let window = first.timeline.as_ref()?.window()?;
        for binding in &self.0 {
            let Binding::Keyframes(clip) = binding else {
                return None;
            };
            if !clip.formulas.is_empty()
                || clip.timeline != first.timeline
                || clip.condition.as_ref().is_some_and(|p| !p.fixed())
            {
                return None;
            }
        }
        Some(Schedule { bindings: &self.0, window })
    }

    pub(crate) fn sample_prepared(&self, timing: Timing, elapsed_ms: f32, weight: f32, release: f32) -> Pose {
        let mut enabled = timing.enabled;
        if enabled == 0 {
            return Pose::REST;
        }
        let Some(progress) = timing.progress(elapsed_ms) else {
            return Pose::REST;
        };
        let sample = |mask: u16| {
            let index = mask.trailing_zeros() as usize;
            let Binding::Keyframes(clip) = &self.0[index] else { unreachable!() };
            let pose = clip.at(progress, weight);
            if release > 0. && clip.at(1., weight) != Pose::REST {
                Pose::lerp(pose, Pose::REST, release, weight)
            } else {
                pose
            }
        };
        let mut pose = sample(enabled);
        enabled &= enabled - 1;
        while enabled != 0 {
            pose = pose.compose(sample(enabled));
            enabled &= enabled - 1;
        }
        pose
    }

    pub fn sample(&self, mut clock: Clock<'_>) -> Pose {
        let mut expression = clock.expression;
        self.0.iter().fold(Pose::REST, |pose, binding| {
            if expression.is_some() && binding.uses_cues() {
                clock.inputs.cues = Inputs::channels(expression.take(), clock.elapsed / clock.duration.max(0.001));
            }
            binding.active_sample(&clock).map_or(pose, |sample| pose.compose(sample))
        })
    }
    pub fn uses_cues(&self) -> bool {
        self.0.iter().any(Binding::uses_cues)
    }

    #[cfg(target_arch = "wasm32")]
    fn timed(&self) -> bool {
        self.0.iter().any(|binding| match binding {
            Binding::Formula { program, .. } => program.timed(),
            Binding::Keyframes(clip) => {
                let clocks = clip.timing.iter().chain([&clip.condition, &clip.timeline]).flatten();
                clocks.chain(clip.formulas.iter().flat_map(|track| &track.values)).any(Program::timed)
            }
        })
    }

    pub fn animates_weight(&self) -> bool {
        self.0.iter().any(|binding| match binding {
            Binding::Keyframes(clip) => {
                clip.formulas.iter().any(|f| f.name == "font-weight")
                    || !clip.weight.0.is_empty()
                    || clip.channels.iter().any(|(k, _)| *k == Channel::WeightDelta)
            }
            Binding::Formula { program, .. } => program.code.property == FormulaProperty::Weight,
        })
    }

    pub fn reflows(&self) -> bool {
        self.0.iter().any(|b| match b {
            Binding::Keyframes(clip) => {
                clip.formulas.iter().any(|f| matches!(f.name.as_str(), "width" | "letter-spacing"))
                    || clip.channels.iter().any(|(k, _)| matches!(k, Channel::Width | Channel::Spacing(_)))
            }
            Binding::Formula { program, .. } => {
                matches!(program.code.property, FormulaProperty::Advance | FormulaProperty::Spacing(_))
            }
        })
    }
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

#[derive(Clone, Debug, Default)]
pub struct Animations {
    pub(crate) paint: bool,
    pub(crate) axes: bool,
    pub(crate) rows: Vec<(String, Clips)>,
    pub focus: Clips,
    pub before: Clips,
    pub after: Clips,
    pub empty: Clips,
    pub line: Clips,
    pub word: Clips,
    pub syllable: Clips,
    pub letter: Clips,
}

impl Animations {
    /// Whether how far a line is from the ones being sung poses it.
    pub(crate) fn follow_distance(&self) -> bool {
        !(self.focus.is_empty() && self.before.is_empty() && self.after.is_empty())
    }

    /// Whether those poses follow the song's clock too.
    #[cfg(target_arch = "wasm32")]
    pub(crate) fn timed(&self) -> bool {
        [&self.focus, &self.before, &self.after].into_iter().any(Clips::timed)
    }

    pub(crate) fn affine(&self) -> bool {
        self.paint
            && self
                .targets()
                .into_iter()
                .chain(self.rows.iter().map(|(_, c)| c))
                .flat_map(Clips::paint_keys)
                .any(|v| matches!(v, Property::Rotate | Property::SkewX | Property::SkewY))
    }
    pub fn hdr(&self) -> bool {
        self.targets().into_iter().chain(self.rows.iter().map(|(_, c)| c)).chain([&self.empty]).any(|clips| {
            clips.0.iter().any(
                |binding| matches!(binding, Binding::Keyframes(clip) if clip.paint.iter().any(|track|track.extended)),
            )
        })
    }

    pub fn animates_weight(&self) -> bool {
        self.targets().into_iter().any(Clips::animates_weight)
    }
    pub fn targets(&self) -> [&Clips; 7] {
        [&self.focus, &self.before, &self.after, &self.line, &self.word, &self.syllable, &self.letter]
    }
    pub fn reflows(&self) -> bool {
        self.targets().into_iter().any(Clips::reflows)
    }

    pub fn read(root: f32, rules: &Keyframes, raw: impl Fn(&str) -> String) -> Self {
        let keys = [
            "focus",
            "focus-before",
            "focus-after",
            "empty",
            "line",
            "word",
            "syllable",
            "letter",
            "backing",
            "romanization",
            "translation",
            "credits",
            "instrumental",
            "line-hover",
        ];
        let names = keys.map(|target| (target, raw(&format!("--blyrics-{target}-animation"))));
        if names.iter().all(|(_, name)| name.is_empty()) {
            return Self::default();
        }
        let mut targets = names.map(|(target, names)| {
            Clips(
                parts(&names, ',')
                    .take(16)
                    .filter_map(|spec| {
                        if spec.trim_start().starts_with("formula(") {
                            // RICS emits even a plain `scale: 2` as a formula. It sizes the
                            // icon at rest too, underneath any pulse or timed animation.
                            let program = Program::parse(spec)?;
                            let persistent = target == "instrumental"
                                && matches!(
                                    program.code.property,
                                    FormulaProperty::Scale | FormulaProperty::ScaleX | FormulaProperty::ScaleY
                                )
                                && program.fixed();
                            return Some(Binding::Formula { program, persistent });
                        }
                        let mut parts = spec.split("formula(");
                        let mut args = lyrics_values::parts(parts.next()?, ' ');
                        let mut clip = Clip::read(root, rules.get(args.next()?)?, args)?;
                        for part in parts {
                            let p = Program::parse(&format!("formula({part}"))?;
                            match p.code.property {
                                FormulaProperty::Timing(i) => clip.timing[i] = Some(p),
                                FormulaProperty::Timeline if clip.timeline.is_none() => clip.timeline = Some(p),
                                FormulaProperty::Condition if clip.condition.is_none() => clip.condition = Some(p),
                                _ => return None,
                            }
                        }
                        Some(Binding::Keyframes(Box::new(clip)))
                    })
                    .collect(),
                None,
            )
        });
        for (target, clips) in keys.into_iter().zip(&mut targets) {
            if !clips.is_empty() {
                clips.plan(&raw(&format!("--blyrics-{target}-layers")), &raw(&format!("--blyrics-{target}-handoff")));
            }
        }
        let paint = targets.iter().any(|t| t.paint_keys().next().is_some());
        let axes = targets.iter().flat_map(Clips::paint_keys).any(|p| matches!(p, Property::Axis(_)));
        let [focus, before, after, empty, line, word, syllable, letter, backing, romanization, translation, credits, instrumental, hover] =
            targets;
        let rows = keys[8..]
            .iter()
            .zip([backing, romanization, translation, credits, instrumental, hover])
            .filter(|(_, v)| !v.is_empty())
            .map(|(k, v)| (k.to_string(), v))
            .collect();
        Self { paint, axes, rows, focus, before, after, empty, line, word, syllable, letter }
    }
}

/// Normalized sparse control points. Keeping the input separate from the visual
/// properties lets a theme assign the same vocal cue to different effects.
#[derive(Clone, Debug, PartialEq, Default, serde::Deserialize)]
#[serde(transparent)]
pub struct Expression(pub std::collections::BTreeMap<String, Vec<[f32; 2]>>);
impl Expression {
    pub fn value(&self, name: &str, t: f32) -> Option<f32> {
        let points = self.0.get(name)?;
        let end = points.partition_point(|p| p[0] <= t);
        let &[a, x] = points.get(end.saturating_sub(1))?;
        let Some(&[b, y]) = points.get(end) else { return Some(x) };
        Some(mix(x, y, ((t - a) / (b - a).max(0.00001)).clamp(0., 1.)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exit_releases_a_held_lift_without_damping_a_returning_swell() {
        let transform = |offset: &str, value: &str| Keyframe {
            offset: offset.into(),
            values: [("transform".into(), value.into())].into(),
        };
        let rules = Keyframes::from([
            ("lift".into(), vec![transform("to", "translateY(-0.2em)")]),
            ("swell".into(), vec![transform("50%", "scale(1.2)")]),
        ]);
        let tracks = Animations::read(16., &rules, |key| {
            match key {
            "--blyrics-letter-animation" => "lift formula(animation-timeline number syllable.elapsed 2000 div), swell formula(animation-timeline number syllable.elapsed 2000 div)".into(),
            "--blyrics-word-animation" => "swell 1s 250ms stagger(125ms) 2".into(),
            _ => String::new()
        }
        });
        assert_eq!(tracks.word.end_s(&Inputs::default(), 1., 2), 2.5);
        let timing = tracks.letter.schedule().unwrap().prepare(&Inputs::default()).unwrap();
        let sample = |t, r| tracks.letter.sample_prepared(timing, t, 400., r).motion;
        let during = sample(1500., 0.);
        assert!(during.ty_em < 0. && during.sx > 1.);
        assert_eq!(sample(1500., 0.5).ty_em, during.ty_em * 0.5);
        assert_eq!(sample(1500., 0.5).sx, during.sx);
        assert_eq!(sample(2000., 1.), Motion::IDENTITY);
    }

    #[test]
    fn paired_weight_and_width_match_independent_sampling_on_seek() {
        let frame = |offset: &str, weight: &str, width: &str| Keyframe {
            offset: offset.into(),
            values: [
                ("font-weight".into(), weight.into()),
                ("width".into(), width.into()),
                ("animation-timing-function".into(), "ease-in-out".into()),
            ]
            .into(),
        };
        let keys = Keyframes::from([(
            "expand".into(),
            vec![
                frame("from", "+0", "+0"),
                frame("40%", "+400", "+0.125"),
                frame("54%", "+400", "+0.125"),
                frame("to", "+0", "+0"),
            ],
        )]);
        let animations = Animations::read(16., &keys, |key| {
            if key == "--blyrics-letter-animation" {
                "expand formula(animation-timeline number highlight.progress)".into()
            } else {
                String::new()
            }
        });
        let clips = &animations.letter;
        let track = clips.advance_track().unwrap();
        let timing = clips
            .schedule()
            .unwrap()
            .prepare(&Inputs {
                letter: crate::formula::LetterInputs { start: 200., duration: 1400., ..Default::default() },
                ..Default::default()
            })
            .unwrap();
        for t in [2000., 900., 0., 450., 1290., 760., 1600.] {
            let pose = clips.sample_prepared(timing, t, 450., 0.);
            assert_eq!(track.sample(timing, t), [pose.weight_delta, pose.width]);
        }
    }

    #[test]
    fn clip_time_slots_and_root_match_theme_units() {
        let frame =
            Keyframe { offset: "to".into(), values: [("transform".into(), "translateY(1.5rem)".into())].into() };
        for t in ["125", "125ms", "0.125s"] {
            let spec = format!("{t} {t} stagger({t}) 2");
            let clip = Clip::read(20., std::slice::from_ref(&frame), parts(&spec, ' ')).unwrap();
            assert_eq!((clip.duration, clip.delay, clip.stagger, clip.repeat), (Some(0.125), 0.125, 0.125, 2));
            assert_eq!(clip.motion.0.last().unwrap().value.ty_px, 30.);
        }
    }

    #[test]
    fn formula_stops_keep_their_own_length_unit() {
        let stop = |offset: &str, text: &str| Keyframe {
            offset: offset.into(),
            values: [("translate-y".into(), text.into())].into_iter().collect(),
        };
        let clip = Clip::read(
            16.,
            &[stop("from", "formula(translate-y px 0)"), stop("to", "formula(translate-y em -1 playback.rate mul)")],
            "".split_whitespace(),
        )
        .unwrap();
        let mut clock =
            Clock { weight: 400., elapsed: 0.5, duration: 1., index: 0, expression: None, inputs: Default::default() };
        clock.inputs.frame.rate = 2.;
        let motion = clip.sample(&clock).motion;
        assert_eq!((motion.ty_em, motion.ty_px), (-1., 0.));
    }

    #[test]
    fn compose_focus_active_and_two_keyframes() {
        let stop = |weight: &str| Keyframe {
            offset: "to".into(),
            values: [
                ("font-weight", weight),
                ("width", "+0.125"),
                ("letter-spacing", "+1px"),
                ("blur", "+2px"),
                ("brightness", "1.5"),
                ("saturate", "0.5"),
                ("hue-rotate", "+30deg"),
                ("glow-radius", "+3px"),
                ("--blyrics-glow-multiplier", "1.5"),
                ("opacity", "0.5"),
                ("transform", "scaleX(1.25)"),
            ]
            .into_iter()
            .map(|(k, v)| (k.into(), v.into()))
            .collect(),
        };
        let keys = Keyframes::from([
            ("a".into(), vec![stop("+100")]),
            ("b".into(), vec![stop("formula(+font-weight number 200 playback.rate mul)")]),
        ]);
        let animations = Animations::read(16., &keys, |key| match key {
            "--blyrics-focus-animation" => "formula(+font-weight number 50), formula(+width number 0.1)".into(),
            "--blyrics-line-animation" => "formula(font-weight number 450)".into(),
            "--blyrics-letter-animation" => "a, b formula(duration number 500 playback.rate mul)".into(),
            _ => String::new(),
        });
        let mut clock =
            Clock { weight: 300., elapsed: 1., duration: 1., index: 0, expression: None, inputs: Default::default() };
        clock.inputs.frame.rate = 2.;
        let pose = animations
            .focus
            .sample(clock)
            .compose(animations.line.sample(clock))
            .compose(animations.letter.sample(clock));
        assert_eq!(pose.weight, Some(450.));
        assert_eq!(pose.weight_delta, 550.);
        assert!((pose.width - 0.35).abs() < 0.0001);
        assert_eq!(pose.spacing, [2., 0.]);
        assert_eq!((pose.radius_delta, pose.blur, pose.hue), (6., 4., 60.));
        assert_eq!((pose.saturation, pose.brightness, pose.alpha, pose.glow), (0.25, 2.25, 0.25, 2.25));
        assert_eq!(pose.motion.sx, 1.5625);
        assert!(animations.reflows() && animations.animates_weight());
    }

    #[test]
    fn instrumental_scale_holds_outside_the_break_while_timed_motion_ends() {
        for layers in ["", "scale-x+scale-y scale-x"] {
            let animations = Animations::read(16., &Keyframes::default(), |key| match key {
                "--blyrics-instrumental-animation" => {
                    "formula(scale number 2), formula(scale-x number 1 line.progress add)".into()
                }
                "--blyrics-instrumental-layers" => layers.into(),
                "--blyrics-instrumental-handoff" => "0ms".into(),
                _ => String::new(),
            });
            let clips = &animations.rows[0].1;
            let history = History::default();
            let at = |elapsed: f32| {
                let clock = Clock {
                    weight: 400.,
                    elapsed,
                    duration: 1.,
                    index: 0,
                    expression: None,
                    inputs: Inputs { line: elapsed.clamp(0., 1.), ..Default::default() },
                };
                let pose = clips.resolve(clock, &history, (4, 0, 0), 0., Pose::REST);
                (pose.motion.sx, pose.motion.sy)
            };
            assert_eq!(at(-1.), (2., 2.));
            assert_eq!(at(0.5), (if layers.is_empty() { 3. } else { 1.5 }, 2.));
            assert_eq!(at(2.), (2., 2.));
        }
    }

    #[test]
    fn formulas_mix_independent_clocks_and_cues_on_seek() {
        let program = Program::parse("formula(translate-y em 1 neg line.progress mul word.progress mul syllable.progress mul expression.intensity mul expression.stretch add)").unwrap();
        let clips = Clips(vec![Binding::Formula { program, persistent: false }], None);
        let curve = Expression([("intensity".into(), vec![[0., 0.], [1., 1.]])].into());
        let at = |elapsed| {
            clips
                .sample(Clock {
                    weight: 400.,
                    index: 0,
                    duration: 1.,
                    elapsed,
                    expression: Some(&curve),
                    inputs: Inputs { line: 0.25, word: 0.75, part: elapsed, ..Default::default() },
                })
                .motion
                .ty_em
        };
        assert_eq!(at(0.5), -0.046875);
        assert_eq!(at(1.25), 0.);
        assert_eq!(at(0.5), -0.046875);
    }

    #[test]
    fn formula_timeline_seeks_outside_the_part_and_guards_are_per_clip() {
        let mut alpha = Track::default();
        alpha.push(0., Some(0.2), Easing::Linear);
        alpha.push(1., Some(0.8), Easing::Linear);
        let clip = Clip {
            paint: Vec::new(),
            motion: Track(Vec::new()),
            alpha,
            glow: Track::default(),
            formulas: Vec::new(),
            timing: Default::default(),
            channels: Vec::new(),
            weight: Track::default(),
            duration: None,
            delay: 0.,
            stagger: 0.,
            repeat: 1,
            alternate: false,
            channel: None,
            timeline: Some(
                Program::parse("formula(animation-timeline number highlight.elapsed 100 add 200 div)").unwrap(),
            ),
            condition: Some(Program::parse("formula(when number syllable.duration 500 gt)").unwrap()),
        };
        let clips = Clips(vec![Binding::Keyframes(Box::new(clip))], None);
        let at = |ms, length| {
            let inputs = Inputs { part_ms: length, part_elapsed: ms, ..Default::default() };
            clips
                .sample(Clock {
                    inputs,
                    weight: 400.,
                    index: 0,
                    duration: length / 1000.,
                    elapsed: ms / 1000.,
                    expression: None,
                })
                .alpha
        };
        assert_eq!(at(0., 500.), 1.);
        assert_eq!(at(-200., 501.), 0.2);
        assert_eq!(at(0., 501.), 0.5);
        assert_eq!(at(950., 501.), 0.8);
        assert_eq!(at(0., 501.), 0.5);
    }

    #[test]
    fn a_letter_holds_still_outside_its_span_including_steps_and_delays() {
        let delay = Timing { start: -200., duration: 400., enabled: 1, highlight: false };
        assert_eq!(delay.span(), Some((-0.2, 0.2)));
        assert_eq!((delay.progress(-200.), delay.progress(200.)), (Some(0.), Some(1.)));
        assert_eq!(Timing { duration: -400., ..delay }.span(), Some((-0.6, -0.2)));
        let step = Timing { duration: 0., ..delay };
        assert_eq!(step.span(), Some((-0.2, -0.2)));
        assert_eq!((step.progress(-200.1), step.progress(-200.)), (Some(0.), Some(1.)));
        assert_eq!(Timing { enabled: 0, ..delay }.span(), None);
    }

    #[test]
    fn prepared_letter_clocks_match_live_sampling_in_either_seek_direction() {
        let timeline = |code: &str| Program::parse(&format!("formula(animation-timeline number {code})")).unwrap();
        let mut motion = Track(Vec::new());
        motion.push(0., Some(Motion::IDENTITY), Easing::EASE_IN_OUT);
        motion.push(0.35, Some(Motion { ty_em: -0.2, ..Motion::IDENTITY }), Easing::EASE_OUT);
        motion.finish(Motion::IDENTITY);
        let mut first = Clip {
            paint: Vec::new(),
            motion,
            alpha: Track::default(),
            glow: Track::default(),
            formulas: Vec::new(),
            timing: Default::default(),
            channels: Vec::new(),
            weight: Track::default(),
            duration: None,
            delay: 0.,
            stagger: 0.,
            repeat: 1,
            alternate: false,
            channel: None,
            timeline: None,
            condition: None,
        };
        for code in [
            "syllable.elapsed highlight.start highlight.end 80 sub min sub 100 highlight.duration 0.5 div max div",
            "syllable.elapsed 30 add word.duration div",
            "highlight.elapsed 100 div",
            "highlight.progress",
        ] {
            first.timeline = Some(timeline(code));
            let mut second = first.clone();
            second.condition = Some(Program::parse("formula(when number syllable.duration 500 gt)").unwrap());
            second.alpha.push(0., Some(0.5), Easing::Linear);
            second.alpha.finish(1.);
            second.weight.push(0.5, Some(Some(820.)), Easing::Linear);
            second.weight.finish(None);
            let clips =
                Clips(vec![Binding::Keyframes(Box::new(first.clone())), Binding::Keyframes(Box::new(second))], None);
            let schedule = clips.schedule().unwrap();
            let mut layered = clips.clone();
            layered.plan("opacity+scale transform+font-weight", "70ms");
            let histories = [History::default(), History::default()];
            let mut now = 0.;
            for length in [0., 500., 501.] {
                let mut inputs = Inputs { part_ms: length, word_ms: 900., ..Default::default() };
                inputs.letter.start = 25.;
                inputs.letter.duration = length / 10.;
                let timing = schedule.prepare(&inputs).unwrap();
                for ms in [-300., 25., 60., 1050., 100_000_000., 35., -10.] {
                    inputs.part_elapsed = ms;
                    inputs.letter.progress = if length == 0. {
                        u8::from(ms >= 25.) as f32
                    } else {
                        ((ms - 25.) / inputs.letter.duration).clamp(0., 1.)
                    };
                    let clock = Clock {
                        inputs,
                        weight: 420.,
                        index: 0,
                        duration: length / 1000.,
                        elapsed: ms / 1000.,
                        expression: None,
                    };
                    let expected = clips.sample(clock);
                    assert_eq!(clips.sample_prepared(timing, ms, 420., 0.), expected, "{code} at {ms} / {length}");
                    now += 30.;
                    let expected = layered.resolve(clock, &histories[0], (3, 0, 0), now, Pose::REST);
                    let pose = layered.resolve_prepared(timing, ms, 420., &histories[1], (3, 0, 0), now);
                    assert_eq!(pose, Some(expected), "{code} at {ms} / {length}, in layers");
                }
            }
        }
        first.condition = Some(Program::parse("formula(when number expression.intensity 0 gt)").unwrap());
        assert!(Clips(vec![Binding::Keyframes(Box::new(first))], None).schedule().is_none());
        assert!(timeline("syllable.elapsed playback.rate div").window().is_none());
        assert!(timeline("syllable.elapsed 0 div").window().unwrap().resolve(&Inputs::default()).is_none());
    }

    #[test]
    fn sparse_tracks_seek_backwards_and_last_stop_wins() {
        let mut track = Track::default();
        for (offset, value) in [(0.7, 0.5), (0.2, 0.1), (0.2, 0.25)] {
            track.push(offset, Some(value), Easing::Linear);
        }
        track.finish(1.);
        assert_eq!(track.at(1., mix), Some(1.));
        assert_eq!(track.at(0.2, mix), Some(0.25));
        assert!((track.at(0.45, mix).unwrap() - 0.375_f32).abs() < 1e-5);
        assert_eq!(track.at(0., mix), Some(1.));
    }

    #[test]
    fn clocks_seek_repeat_and_sample_expression_without_history() {
        let mut clip = Clip {
            paint: Vec::new(),
            motion: Track(Vec::new()),
            alpha: Track::default(),
            glow: Track::default(),
            formulas: Vec::new(),
            timing: Default::default(),
            channels: Vec::new(),
            weight: Track::default(),
            duration: Some(1.),
            delay: 0.25,
            stagger: 0.25,
            repeat: 2,
            alternate: true,
            channel: None,
            timeline: None,
            condition: None,
        };
        clip.alpha.push(0., Some(0.), Easing::Linear);
        clip.alpha.finish(1.);
        let empty = Clips(vec![Binding::Keyframes(Box::new(clip.clone()))], None);
        assert_eq!(empty.empty_duration(), 2.25);
        assert_eq!(empty.empty_pose(0., 400.).alpha, 0.);
        assert_eq!(empty.empty_pose(1.25, 400.).alpha, 1.);
        assert_eq!(empty.empty_pose(4., 400.).alpha, 0.);
        assert_eq!(empty.empty_pose(0.75, 400.).alpha, 0.5);
        clip.weight.push(0.5, Some(Some(900.)), Easing::Linear);
        clip.weight.finish(None);
        for (kind, track) in &mut clip.channels {
            track.finish(kind.rest());
        }
        let curve = Expression([("intensity".into(), vec![[0., 0.], [0.5, 1.], [1., 0.]])].into());
        let clock = |elapsed| Clock {
            inputs: Inputs::default(),
            weight: 700.,
            index: 1,
            duration: 2.,
            elapsed,
            expression: Some(&curve),
        };
        assert_eq!(clip.sample(&clock(2.25)).alpha, 0.25);
        assert_eq!(clip.sample(&clock(0.75)).weight, Some(800.));
        assert_eq!(clip.sample(&clock(0.25)).alpha, 1.);
        clip.channel = Some("intensity".into());
        assert_eq!(clip.sample(&clock(1.5)).alpha, 0.5);
        assert_eq!(clip.sample(&clock(0.25)).alpha, 0.25);
        assert_eq!(clip.sample(&clock(2.5)).alpha, 1.);
    }
}
