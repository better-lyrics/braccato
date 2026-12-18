//! Theme keyframes. Resolve CSS once on theme/layout changes, then sample from the
//! media clock. A track can be evaluated out of order, including after a seek.
use crate::formula::{Inputs, Program, Window};
use crate::program::{Keyframe, Keyframes};
use crate::{easing::Easing, theme::Motion};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pose {
    pub motion: Motion,
    pub alpha: f32,
    pub glow: f32,
    pub glow_radius: Option<f32>,
    pub weight: Option<f32>,
}

impl Pose {
    pub const REST: Self = Self { motion: Motion::IDENTITY, alpha: 1., glow: 1., glow_radius: None, weight: None };
    pub fn compose(self, inner: Self) -> Self {
        Self {
            motion: self.motion.then(inner.motion),
            alpha: self.alpha * inner.alpha,
            glow: self.glow * inner.glow,
            glow_radius: inner.glow_radius.or(self.glow_radius),
            weight: inner.weight.or(self.weight),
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
        if t == 1. {
            return self.0.last().map(|stop| stop.value);
        }
        let end = self.0.partition_point(|k| k.at <= t);
        let a = self.0.get(end.saturating_sub(1))?;
        if end == 0 {
            return Some(a.value);
        }
        let Some(b) = self.0.get(end) else { return Some(a.value) };
        let u = a.easing.at((t - a.at) / (b.at - a.at));
        Some(mix(a.value, b.value, u))
    }
}

fn number(s: &str) -> Option<f32> {
    s.trim().parse::<f32>().ok().filter(|x| x.is_finite())
}

fn time(s: &str) -> Option<f32> {
    if let Some(ms) = s.strip_suffix("ms") {
        return number(ms).map(|v| v / 1000.);
    }
    number(s.strip_suffix('s')?)
}

fn mix(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

#[derive(Clone, Debug)]
struct Clip {
    motion: Track<Motion>,
    alpha: Track<f32>,
    glow: Track<f32>,
    weight: Track<Option<f32>>,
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
    fn read(rule: &[Keyframe], mut args: std::str::SplitWhitespace<'_>) -> Option<Self> {
        let mut clip = Self {
            motion: Track(Vec::new()),
            alpha: Track::default(),
            glow: Track::default(),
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
        for arg in args.by_ref() {
            if let Some(s) = arg.strip_prefix("stagger(").and_then(|s| s.strip_suffix(')')) {
                clip.stagger = time(s)?;
            } else if let Some(s) = arg.strip_prefix("expression(").and_then(|s| s.strip_suffix(')')) {
                clip.channel = Some(s.to_owned());
            } else if arg == "alternate" {
                clip.alternate = true;
            } else if let Ok(n) = arg.parse::<u16>() {
                clip.repeat = n.clamp(1, 256);
            } else if times == 0 {
                clip.duration = Some(time(arg)?.max(0.001));
                times += 1;
            } else if times == 1 {
                clip.delay = time(arg)?;
                times += 1;
            } else {
                return None;
            }
        }
        for key in rule.iter().take(256) {
            let get = |name: &str| key.values.get(name).cloned().unwrap_or_default();
            let ease = get("animation-timing-function");
            let easing = if ease.is_empty() { Easing::Linear } else { Easing::parse(&ease) };
            let transform = get("transform");
            for offset in key.offset.split(',').take(64) {
                let at = match offset.trim() {
                    "from" => 0.,
                    "to" => 1.,
                    value => number(value.strip_suffix('%')?)? / 100.,
                };
                clip.motion.push(at, (!transform.is_empty()).then(|| Motion::parse(&transform)), easing);
                clip.alpha.push(at, number(&get("opacity")), easing);
                clip.glow.push(at, number(&get("--blyrics-glow-multiplier")), easing);
                clip.weight.push(at, number(&get("font-weight")).map(Some), easing);
            }
        }
        clip.motion.finish(Motion::IDENTITY);
        clip.alpha.finish(1.);
        clip.glow.finish(1.);
        clip.weight.finish(None);
        Some(clip)
    }

    fn sample(&self, clock: &Clock<'_>) -> Pose {
        if let Some(condition) = &self.condition {
            if condition.eval(&clock.inputs).unwrap_or(0.) == 0. {
                return Pose::REST;
            }
        }
        let progress = if let Some(timeline) = &self.timeline {
            let Some(t) = timeline.eval(&clock.inputs) else {
                return Pose::REST;
            };
            t
        } else if let Some(name) = &self.channel {
            if !(0.0..=clock.duration).contains(&clock.elapsed) {
                return Pose::REST;
            }
            let Some(value) = clock.expression.and_then(|e| e.value(name, clock.elapsed / clock.duration.max(0.001)))
            else {
                return Pose::REST;
            };
            value.clamp(0., 1.)
        } else {
            let t = (clock.elapsed - self.delay - self.stagger * clock.index as f32)
                / self.duration.unwrap_or(clock.duration).max(0.001);
            if !(0.0..=self.repeat as f32).contains(&t) {
                return Pose::REST;
            }
            self.iteration_progress(t)
        };
        self.at(progress, clock.weight)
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
        if self.alpha.0.is_empty() && self.glow.0.is_empty() && self.weight.0.is_empty() {
            return Pose { motion, ..Pose::REST };
        }
        Pose {
            motion,
            alpha: self.alpha.at(progress, mix).unwrap_or(1.).clamp(0., 1.),
            glow_radius: None,
            glow: self.glow.at(progress, mix).unwrap_or(1.).clamp(0., 4.),
            weight: self
                .weight
                .at(progress, |a, b, t| Some(mix(a.unwrap_or(weight), b.unwrap_or(weight), t)))
                .flatten(),
        }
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

#[derive(Clone, Debug, Default)]
pub struct Clips(Vec<Binding>);

#[derive(Clone, Debug)]
enum Binding {
    Keyframes(Box<Clip>),
    Formula(Program),
}

impl Binding {
    fn uses_cues(&self) -> bool {
        match self {
            Self::Formula(p) => p.uses_cues,
            Self::Keyframes(clip) => clip.timeline.iter().chain(&clip.condition).any(|p| p.uses_cues),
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

    #[cfg(any(test, target_arch = "wasm32"))]
    pub(crate) fn held(self, elapsed_ms: f32, sung: bool) -> bool {
        self.enabled == 0 || self.progress(elapsed_ms) == Some(u8::from(sung) as f32)
    }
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

impl Clips {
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

    pub(crate) fn schedule(&self) -> Option<Schedule<'_>> {
        let Binding::Keyframes(first) = self.0.first()? else {
            return None;
        };
        let window = first.timeline.as_ref()?.window()?;
        for binding in &self.0 {
            let Binding::Keyframes(clip) = binding else {
                return None;
            };
            if clip.timeline != first.timeline || clip.condition.as_ref().is_some_and(|p| !p.fixed()) {
                return None;
            }
        }
        Some(Schedule { bindings: &self.0, window })
    }

    pub(crate) fn sample_prepared(&self, timing: Timing, elapsed_ms: f32, weight: f32) -> Pose {
        let mut enabled = timing.enabled;
        if enabled == 0 {
            return Pose::REST;
        }
        let Some(progress) = timing.progress(elapsed_ms) else {
            return Pose::REST;
        };
        if enabled == 1 {
            let Binding::Keyframes(clip) = &self.0[0] else { unreachable!() };
            return clip.at(progress, weight);
        }
        let sample = |mask: u16| {
            let index = mask.trailing_zeros() as usize;
            let Binding::Keyframes(clip) = &self.0[index] else { unreachable!() };
            clip.at(progress, weight)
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
            let sample = match binding {
                Binding::Keyframes(clip) => clip.sample(&clock),
                Binding::Formula(program) => {
                    if !(0.0..=clock.duration).contains(&clock.elapsed) {
                        return pose;
                    }
                    program.pose(&clock.inputs)
                }
            };
            pose.compose(sample)
        })
    }
    pub fn uses_cues(&self) -> bool {
        self.0.iter().any(Binding::uses_cues)
    }

    pub fn animates_weight(&self) -> bool {
        self.0.iter().any(|binding| match binding {
            Binding::Keyframes(clip) => !clip.weight.0.is_empty(),
            Binding::Formula(program) => program.animates_weight(),
        })
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

#[derive(Clone, Debug, Default)]
pub struct Animations {
    pub empty: Clips,
    pub line: Clips,
    pub word: Clips,
    pub syllable: Clips,
    pub letter: Clips,
}

impl Animations {
    pub fn animates_weight(&self) -> bool {
        [&self.line, &self.word, &self.syllable, &self.letter].into_iter().any(Clips::animates_weight)
    }

    pub fn read(rules: &Keyframes, raw: impl Fn(&str) -> String) -> Self {
        let names =
            ["empty", "line", "word", "syllable", "letter"].map(|target| raw(&format!("--blyrics-{target}-animation")));
        if names.iter().all(String::is_empty) {
            return Self::default();
        }
        let [empty, line, word, syllable, letter] = names.map(|names| {
            Clips(
                names
                    .split(',')
                    .take(16)
                    .filter_map(|spec| {
                        if spec.trim_start().starts_with("formula(") {
                            return Program::parse(spec).map(Binding::Formula);
                        }
                        let mut parts = spec.split("formula(");
                        let mut args = parts.next()?.split_whitespace();
                        let mut clip = Clip::read(rules.get(args.next()?)?, args)?;
                        for part in parts {
                            let p = Program::parse(&format!("formula({part}"))?;
                            if p.timeline() && clip.timeline.is_none() {
                                clip.timeline = Some(p);
                            } else if p.condition() && clip.condition.is_none() {
                                clip.condition = Some(p);
                            } else {
                                return None;
                            }
                        }
                        Some(Binding::Keyframes(Box::new(clip)))
                    })
                    .collect(),
            )
        });
        Self { empty, line, word, syllable, letter }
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
    fn formulas_mix_independent_clocks_and_cues_on_seek() {
        let program = Program::parse("formula(translate-y em 1 neg line.progress mul word.progress mul syllable.progress mul expression.intensity mul expression.stretch add)").unwrap();
        let clips = Clips(vec![Binding::Formula(program)]);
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
            motion: Track(Vec::new()),
            alpha,
            glow: Track::default(),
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
        let clips = Clips(vec![Binding::Keyframes(Box::new(clip))]);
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
    fn held_letters_follow_clamped_progress_including_steps_and_delays() {
        let delay = Timing { start: -200., duration: 400., enabled: 1, highlight: false };
        assert!(delay.held(-201., false));
        assert!(!delay.held(-199., false));
        assert!(!delay.held(199., true));
        assert!(delay.held(200., true));
        assert!(!delay.held(f32::MAX, true));
        let step = Timing { duration: 0., ..delay };
        assert!(step.held(-201., false));
        assert!(!step.held(-200., false));
        assert!(step.held(-200., true));
        assert!(Timing { enabled: 0, ..delay }.held(0., false));
    }

    #[test]
    fn prepared_letter_clocks_match_live_sampling_in_either_seek_direction() {
        let timeline = |code: &str| Program::parse(&format!("formula(animation-timeline number {code})")).unwrap();
        let mut motion = Track(Vec::new());
        motion.push(0., Some(Motion::IDENTITY), Easing::EASE_IN_OUT);
        motion.push(0.35, Some(Motion { ty_em: -0.2, ..Motion::IDENTITY }), Easing::EASE_OUT);
        motion.finish(Motion::IDENTITY);
        let mut first = Clip {
            motion,
            alpha: Track::default(),
            glow: Track::default(),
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
            let clips = Clips(vec![Binding::Keyframes(Box::new(first.clone())), Binding::Keyframes(Box::new(second))]);
            let schedule = clips.schedule().unwrap();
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
                    let expected = clips.sample(Clock {
                        inputs,
                        weight: 420.,
                        index: 0,
                        duration: length / 1000.,
                        elapsed: ms / 1000.,
                        expression: None,
                    });
                    assert_eq!(clips.sample_prepared(timing, ms, 420.), expected, "{code} at {ms} / {length}");
                }
            }
        }
        first.condition = Some(Program::parse("formula(when number expression.intensity 0 gt)").unwrap());
        assert!(Clips(vec![Binding::Keyframes(Box::new(first))]).schedule().is_none());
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
            motion: Track(Vec::new()),
            alpha: Track::default(),
            glow: Track::default(),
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
        let empty = Clips(vec![Binding::Keyframes(Box::new(clip.clone()))]);
        assert_eq!(empty.empty_duration(), 2.25);
        assert_eq!(empty.empty_pose(0., 400.).alpha, 0.);
        assert_eq!(empty.empty_pose(1.25, 400.).alpha, 1.);
        assert_eq!(empty.empty_pose(4., 400.).alpha, 0.);
        assert_eq!(empty.empty_pose(0.75, 400.).alpha, 0.5);
        clip.weight.push(0.5, Some(Some(900.)), Easing::Linear);
        clip.weight.finish(None);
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
