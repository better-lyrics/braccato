//! Theme keyframes. Resolve CSS once on theme/layout changes, then sample from the
//! media clock. A track can be evaluated out of order, including after a seek.
use crate::formula::{Inputs, Program};
use crate::{dom, easing::Easing, theme::Motion};
use wasm_bindgen::JsCast;
use web_sys::{CssKeyframeRule, CssKeyframesRule, CssStyleSheet, Element, HtmlStyleElement};

#[derive(Clone, Copy, Debug)]
pub struct Pose {
    pub motion: Motion,
    pub alpha: f32,
    pub glow: f32,
    pub weight: Option<f32>,
}

impl Pose {
    pub const REST: Self = Self { motion: Motion::IDENTITY, alpha: 1., glow: 1., weight: None };
    pub fn compose(self, inner: Self) -> Self {
        Self {
            motion: self.motion.then(inner.motion),
            alpha: self.alpha * inner.alpha,
            glow: self.glow * inner.glow,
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
}

impl Clip {
    fn read(rule: &CssKeyframesRule, mut args: std::str::SplitWhitespace<'_>) -> Option<Self> {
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
        let keys = rule.css_rules();
        for i in 0..keys.length().min(256) {
            let key = keys.item(i)?.unchecked_into::<CssKeyframeRule>();
            let style = key.style();
            let get = |name| style.get_property_value(name).unwrap_or_default();
            let ease = get("animation-timing-function");
            let easing = if ease.is_empty() { Easing::Linear } else { Easing::parse(&ease) };
            let transform = get("transform");
            for offset in key.key_text().split(',').take(64) {
                let at = number(offset.trim().strip_suffix('%')?)? / 100.;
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

    fn sample(&self, clock: Clock<'_>) -> Pose {
        let progress = if let Some(name) = &self.channel {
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
            let iteration = (t.floor() as u16).min(self.repeat - 1);
            let pos = t - iteration as f32;
            if self.alternate && iteration % 2 == 1 {
                1. - pos
            } else {
                pos
            }
        };
        Pose {
            motion: self.motion.at(progress, Motion::lerp).unwrap_or(Motion::IDENTITY),
            alpha: self.alpha.at(progress, mix).unwrap_or(1.).clamp(0., 1.),
            glow: self.glow.at(progress, mix).unwrap_or(1.).clamp(0., 4.),
            weight: self
                .weight
                .at(progress, |a, b, t| Some(mix(a.unwrap_or(clock.weight), b.unwrap_or(clock.weight), t)))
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

impl Clips {
    pub fn sample(&self, clock: Clock<'_>) -> Pose {
        let mut inputs = clock.inputs;
        let mut expression = clock.expression;
        self.0.iter().fold(Pose::REST, |pose, binding| {
            let sample = match binding {
                Binding::Keyframes(clip) => clip.sample(clock),
                Binding::Formula(program) => {
                    if !(0.0..=clock.duration).contains(&clock.elapsed) {
                        return pose;
                    }
                    if program.uses_cues && expression.is_some() {
                        inputs.cues = Inputs::channels(expression.take(), clock.elapsed / clock.duration.max(0.001));
                    }
                    program.pose(inputs)
                }
            };
            pose.compose(sample)
        })
    }
    pub fn uses_cues(&self) -> bool {
        self.0.iter().any(|binding| matches!(binding, Binding::Formula(p) if p.uses_cues))
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

#[derive(Clone, Debug, Default)]
pub struct Animations {
    pub line: Clips,
    pub word: Clips,
    pub syllable: Clips,
    pub letter: Clips,
}

impl Animations {
    pub fn animates_weight(&self) -> bool {
        [&self.line, &self.word, &self.syllable, &self.letter].iter().any(|clips| {
            clips.0.iter().any(|binding| match binding {
                Binding::Keyframes(clip) => !clip.weight.0.is_empty(),
                Binding::Formula(program) => program.animates_weight(),
            })
        })
    }

    pub fn read(container: &Element, raw: impl Fn(&str) -> String) -> Self {
        let names = ["line", "word", "syllable", "letter"].map(|target| raw(&format!("--blyrics-{target}-animation")));
        if names.iter().all(String::is_empty) {
            return Self::default();
        }
        let sheet = dom::doc_of(container)
            .get_element_by_id("blyrics-custom-style")
            .and_then(|el| el.dyn_into::<HtmlStyleElement>().ok())
            .and_then(|el| el.sheet())
            .and_then(|s| s.unchecked_into::<CssStyleSheet>().css_rules().ok());
        let mut rules = std::collections::HashMap::new();
        if let Some(sheet) = sheet {
            for i in 0..sheet.length() {
                if let Some(rule) = sheet.item(i).and_then(|r| r.dyn_into::<CssKeyframesRule>().ok()) {
                    rules.insert(rule.name(), rule);
                }
            }
        }
        let [line, word, syllable, letter] = names.map(|names| {
            Clips(
                names
                    .split(',')
                    .take(16)
                    .filter_map(|spec| {
                        if spec.trim_start().starts_with("formula(") {
                            return Program::parse(spec).map(Binding::Formula);
                        }
                        let mut args = spec.split_whitespace();
                        Clip::read(rules.get(args.next()?)?, args).map(|c| Binding::Keyframes(Box::new(c)))
                    })
                    .collect(),
            )
        });
        Self { line, word, syllable, letter }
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
        };
        clip.alpha.push(0., Some(0.), Easing::Linear);
        clip.alpha.finish(1.);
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
        assert_eq!(clip.sample(clock(2.25)).alpha, 0.25);
        assert_eq!(clip.sample(clock(0.75)).weight, Some(800.));
        assert_eq!(clip.sample(clock(0.25)).alpha, 1.);
        clip.channel = Some("intensity".into());
        assert_eq!(clip.sample(clock(1.5)).alpha, 0.5);
        assert_eq!(clip.sample(clock(0.25)).alpha, 0.25);
        assert_eq!(clip.sample(clock(2.5)).alpha, 1.);
    }
}
