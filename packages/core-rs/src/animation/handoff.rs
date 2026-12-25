use super::{time, Binding, Clips, Clock, Pose};
use std::{cell::RefCell, collections::BTreeMap};

#[derive(Clone, Debug)]
pub(super) struct Plan {
    masks: Vec<u32>,
    duration: f64,
}

impl Plan {
    pub(super) fn duration(&self) -> f64 {
        self.duration
    }
}

#[derive(Clone, Debug)]
struct Transition {
    winners: u16,
    from: Pose,
    last: Pose,
    start: f64,
    /// When the last handover is over.
    end: f64,
    time: f64,
}

type States = BTreeMap<(u8, usize, usize), Transition>;
#[derive(Clone, Debug, Default)]
pub(crate) struct History(RefCell<Option<Box<States>>>);

#[cfg(any(target_arch = "wasm32", test))]
impl History {
    /// What is being handed over at `now`, by the keys `resolve` was given.
    pub(crate) fn running(&self, now: f64, mut each: impl FnMut((u8, usize, usize))) {
        if let Some(states) = &*self.0.borrow() {
            states.iter().filter(|(_, state)| now < state.end).for_each(|(&key, _)| each(key));
        }
    }
}

impl Transition {
    fn update(&mut self, winners: u16, value: Pose, now: f64, duration: f64, weight: f32) -> Pose {
        if self.winners != winners {
            self.from = self.last;
            self.start = now;
            self.end = now + duration;
            self.winners = winners;
        }
        let t = ((now - self.start) / duration).clamp(0., 1.) as f32;
        self.last = if t >= 1. || now < self.time { value } else { Pose::lerp(self.from, value, t, weight) };
        self.time = now;
        self.last
    }
}

macro_rules! channels {
    ($($key:literal => $flag:ident = $index:literal),*) => {
        $(const $flag:u32=1<<$index;)*
        fn mask(names:&str)->u32{
            names.split('+').fold(0,|bits,name|bits|match name{
                $($key=>$flag,)*
                "scale"=>SCALE_X|SCALE_Y,
                "transform"=>TRANSFORM,
                _=>0,
            })
        }
    }
}
channels! {"font-weight"=>FONT_WEIGHT=0,
"width"=>WIDTH=1,
"letter-spacing"=>LETTER_SPACING=2,
"translate-x"=>TRANSLATE_X=3,
"translate-y"=>TRANSLATE_Y=4,
"scale-x"=>SCALE_X=5,
"scale-y"=>SCALE_Y=6,
"opacity"=>OPACITY=7,
"glow"=>GLOW=8,
"glow-radius"=>GLOW_RADIUS=9,
"blur"=>BLUR=10,
"brightness"=>BRIGHTNESS=11,
"saturate"=>SATURATE=12,
"hue-rotate"=>HUE_ROTATE=13}
const TRANSFORM: u32 = TRANSLATE_X | TRANSLATE_Y | SCALE_X | SCALE_Y;

impl Pose {
    fn reset(&mut self, bits: u32) {
        if bits & FONT_WEIGHT != 0 {
            self.weight = None;
            self.weight_delta = 0.;
            self.pulse_weight = 0.;
        }
        if bits & WIDTH != 0 {
            self.width = 0.;
            self.pulse_width = 0.;
        }
        if bits & LETTER_SPACING != 0 {
            self.spacing = [0.; 2];
        }
        if bits & TRANSLATE_X != 0 {
            self.motion.tx_px = 0.;
            self.motion.tx_em = 0.;
        }
        if bits & TRANSLATE_Y != 0 {
            self.motion.ty_px = 0.;
            self.motion.ty_em = 0.;
        }
        if bits & SCALE_X != 0 {
            self.motion.sx = 1.;
        }
        if bits & SCALE_Y != 0 {
            self.motion.sy = 1.;
        }
        if bits & OPACITY != 0 {
            self.alpha = 1.;
        }
        if bits & GLOW != 0 {
            self.glow = 1.;
            self.envelope = 0.;
        }
        if bits & GLOW_RADIUS != 0 {
            self.glow_radius = None;
            self.envelope = 0.;
            self.radius_delta = 0.;
        }
        if bits & BLUR != 0 {
            self.blur = 0.;
        }
        if bits & BRIGHTNESS != 0 {
            self.brightness = 1.;
        }
        if bits & SATURATE != 0 {
            self.saturation = 1.;
        }
        if bits & HUE_ROTATE != 0 {
            self.hue = 0.;
        }
    }
}

impl Clips {
    pub(super) fn paint_handoff(&self) -> Option<f64> {
        self.1.as_ref().map(|plan| plan.duration).filter(|duration| *duration > 0.)
    }
    pub(crate) fn controls_motion(&self) -> bool {
        self.1.as_ref().is_some_and(|plan| plan.masks.iter().any(|mask| mask & TRANSFORM != 0))
    }

    pub(super) fn plan(&mut self, names: &str, duration: &str) {
        if names.is_empty() {
            return;
        }
        let masks: Vec<_> = names.split_whitespace().map(mask).collect();
        if masks.len() == self.0.len() {
            self.1 = Some(Box::new(Plan { masks, duration: time(duration).unwrap_or(100.).clamp(0., 5000.) }));
        }
    }

    pub(crate) fn resolve(
        &self,
        mut clock: Clock<'_>,
        history: &History,
        key: (u8, usize, usize),
        now: f64,
        pose: Pose,
    ) -> Pose {
        let Some(plan) = &self.1 else { return pose.compose(self.sample(clock)) };
        if self.uses_cues() && clock.expression.is_some() {
            clock.inputs.cues = super::Inputs::channels(clock.expression, clock.elapsed / clock.duration.max(0.001));
        }
        let samples = self.0.iter().map(|binding| match binding {
            Binding::Keyframes(c) => c.active_sample(&clock),
            Binding::Formula(p) if (0.0..=clock.duration).contains(&clock.elapsed) => {
                clock.value(p).map(|v| p.with_value(v))
            }
            _ => None,
        });
        plan.stack(samples, clock.weight, history, key, now, pose)
    }

    /// `resolve` for a letter with a prepared timing, or `None` without layers.
    pub(crate) fn resolve_prepared(
        &self,
        timing: super::Timing,
        elapsed_ms: f32,
        weight: f32,
        history: &History,
        key: (u8, usize, usize),
        now: f64,
    ) -> Option<Pose> {
        let plan = self.1.as_ref()?;
        let progress = timing.progress(elapsed_ms);
        let samples = self.0.iter().enumerate().map(|(i, binding)| match binding {
            Binding::Keyframes(clip) if timing.enabled & 1 << i != 0 => progress.map(|t| clip.at(t, weight)),
            _ => None,
        });
        Some(plan.stack(samples, weight, history, key, now, Pose::REST))
    }
}

impl Plan {
    /// Lays what each animation has now over `pose`, and hands over from the ones that had it before.
    fn stack(
        &self,
        samples: impl Iterator<Item = Option<Pose>>,
        weight: f32,
        history: &History,
        key: (u8, usize, usize),
        now: f64,
        mut pose: Pose,
    ) -> Pose {
        let mut active = 0u16;
        for (i, sample) in samples.enumerate() {
            if let Some(sample) = sample {
                active |= 1 << i;
                pose.reset(self.masks[i]);
                pose = pose.compose(sample);
            }
        }
        if self.duration == 0. {
            return pose;
        }
        let mut covered = 0;
        let mut winners = 0;
        for (i, &bits) in self.masks.iter().enumerate().rev() {
            if active & (1 << i) != 0 && (bits == 0 || bits & !covered != 0) {
                winners |= 1 << i;
                covered |= bits;
            }
        }
        history
            .0
            .borrow_mut()
            .get_or_insert_with(Default::default)
            .entry(key)
            .or_insert(Transition { winners, from: pose, last: pose, start: now - self.duration, end: now, time: now })
            .update(winners, pose, now, self.duration, weight)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        animation::Animations,
        program::{Keyframe, Keyframes},
    };
    #[test]
    fn live_guard_changes_are_continuous_even_when_reversed() {
        let mut frames = Keyframes::default();
        for (name, value) in [("first", "0.2"), ("last", "1")] {
            frames.insert(
                name.into(),
                ["from", "to"]
                    .map(|offset| Keyframe {
                        offset: offset.into(),
                        values: [("opacity".into(), value.into())].into_iter().collect(),
                    })
                    .to_vec(),
            );
        }
        let tracks = Animations::read(16., &frames, |key| match key {
            "--blyrics-letter-animation" => {
                "first, last formula(when number playback.rate 1 gt), formula(opacity number 0.5)".into()
            }
            "--blyrics-letter-layers" => "opacity opacity -".into(),
            "--blyrics-letter-handoff" => "100ms".into(),
            _ => String::new(),
        });
        let history = History::default();
        let mut last = 0.1_f32;
        for tick in 0..50 {
            let mut clock = Clock {
                weight: 400.,
                elapsed: 0.5,
                duration: 1.,
                index: 0,
                expression: None,
                inputs: Default::default(),
            };
            clock.inputs.frame.rate = if (2..17).contains(&tick) || (22..28).contains(&tick) { 2. } else { 1. };
            let pose = tracks.letter.resolve(clock, &history, (3, 0, 0), tick as f64 * 10., Pose::REST);
            assert!((pose.alpha - last).abs() < 0.041, "{tick} {}", pose.alpha);
            if tick == 15 {
                assert_eq!(pose.alpha, 0.5);
            }
            last = pose.alpha;
        }
        assert_eq!(last, 0.1);
    }
    #[test]
    fn plain_sets_replace_focus_and_pulse_before_relative_contributions() {
        let tracks = Animations::read(16., &Keyframes::default(), |key| match key {
            "--blyrics-line-animation" => "formula(font-weight number 700), formula(width number 0.1)".into(),
            "--blyrics-line-layers" => "font-weight width".into(),
            _ => String::new(),
        });
        let base = Pose { weight: Some(600.), width: 0.3, weight_delta: 40., ..Pose::REST };
        let pose = tracks.line.resolve(
            Clock { weight: 400., elapsed: 0.5, duration: 1., index: 0, expression: None, inputs: Default::default() },
            &History::default(),
            (0, 0, 0),
            0.,
            base,
        );
        assert_eq!(pose.weight, Some(700.));
        assert_eq!((pose.width, pose.weight_delta, pose.pulse_width, pose.pulse_weight), (0.1, 0., 0., 0.));
    }
}
