use super::{Theme, Typography, WordPulse};
use crate::program::Properties;
use crate::{
    formula::{Inputs, Program},
    paint::Moment,
    song::Line,
};

#[derive(Clone, Debug)]
pub(crate) struct Binding<T> {
    program: Program,
    set: fn(&mut T, f32),
}

impl<T> Binding<T> {
    pub fn fixed(&self) -> bool {
        self.program.fixed()
    }
    fn apply(&self, target: &mut T, inputs: &Inputs) {
        if let Some(value) = self.program.eval(inputs) {
            (self.set)(target, value)
        }
    }
}

/// The values a formula can override independently for each timed part.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Highlight {
    pub glow_opacity: f32,
    pub glow_duration_ratio: f32,
    pub glow_min_s: f32,
    pub glow_radius_px: f32,
    pub glow_to: f32,
    pub glow_progress: Option<f32>,
    pub swipe_lead_ratio: f32,
    pub swipe_duration_ratio: f32,
    pub swipe_start_from: f32,
    pub swipe_start_to: f32,
    pub swipe_end_from: f32,
    pub swipe_end_to: f32,
    pub swipe_progress: Option<f32>,
    pub wobble_progress: Option<f32>,
    pub wobble_duration_ratio: f32,
    pub wobble_s: f32,
    pub wobble_peak_offset: f32,
    pub wobble_settle_offset: f32,
    pub word_rise_extra_s: f32,
    pub active_opacity: f32,
    pub upcoming_opacity: f32,
}

impl Highlight {
    pub(crate) fn swipe_fade(&self) -> f32 {
        (self.swipe_end_to - self.swipe_start_to).max(1e-3)
    }
}

impl Theme {
    pub(crate) fn highlight(&self) -> Highlight {
        Highlight {
            glow_opacity: self.glow_opacity,
            glow_duration_ratio: self.glow_duration_ratio,
            glow_min_s: self.glow_min_s,
            glow_radius_px: self.glow_radius_px,
            glow_to: self.glow_to,
            glow_progress: self.glow_progress,
            swipe_lead_ratio: self.settings.swipe_lead_ratio,
            swipe_duration_ratio: self.settings.swipe_duration_ratio,
            swipe_start_from: self.swipe_start_from,
            swipe_start_to: self.swipe_start_to,
            swipe_end_from: self.swipe_end_from,
            swipe_end_to: self.swipe_end_to,
            swipe_progress: self.swipe_progress,
            wobble_progress: self.wobble_progress,
            wobble_duration_ratio: self.wobble_duration_ratio,
            wobble_s: self.wobble_s,
            wobble_peak_offset: self.wobble_peak_offset,
            wobble_settle_offset: self.wobble_settle_offset,
            word_rise_extra_s: self.word_rise_extra_s,
            active_opacity: self.typography.active_opacity,
            upcoming_opacity: self.typography.upcoming_opacity,
        }
    }
}

#[derive(Clone, Debug, Default)]
pub(crate) struct Numeric {
    pub line: Vec<Binding<Theme>>,
    pub part: Vec<Binding<Highlight>>,
    layout: Vec<Binding<Theme>>,
    typography: Option<std::sync::Arc<LayoutInputs>>,
    viewport: (f32, f32),
    pub pulse: Pulse,
    pub hover: bool,
    pub credits: bool,
    pub browsing: bool,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct Pulse {
    pub fields: Vec<Binding<WordPulse>>,
    pub timeline: Option<Program>,
    pub weighted: bool,
}

impl Pulse {
    pub fn prepared(&self, mut pulse: WordPulse, inputs: &Inputs) -> WordPulse {
        for field in &self.fields {
            if field.program.fixed() {
                field.apply(&mut pulse, inputs)
            }
        }
        pulse
    }
    pub fn live(&self) -> bool {
        self.fields.iter().any(|f| !f.program.fixed()) || self.timeline.as_ref().is_some_and(|p| p.window().is_none())
    }
    pub fn update(&self, mut pulse: WordPulse, inputs: &Inputs) -> WordPulse {
        for field in &self.fields {
            if !field.program.fixed() {
                field.apply(&mut pulse, inputs)
            }
        }
        pulse
    }
}

#[derive(Clone, Debug)]
struct LayoutInputs {
    root: f32,
    literals: Properties,
    formulas: Vec<(String, Program, String)>,
}

impl Numeric {
    pub(super) fn typography(&mut self, raw: impl Fn(&str) -> String, root: f32, viewport: (f32, f32)) -> Typography {
        self.viewport = viewport;
        let found = std::cell::Cell::new(false);
        let text = Typography::read(
            |key| {
                let value = raw(key);
                if value.starts_with("formula(value ") {
                    found.set(true);
                }
                value
            },
            root,
            viewport,
        );
        if found.get() {
            let values = std::cell::RefCell::new(Properties::new());
            Typography::read(
                |key| {
                    let value = raw(key);
                    if !value.is_empty() {
                        values.borrow_mut().insert(key.into(), value.clone());
                    }
                    value
                },
                root,
                viewport,
            );
            let mut literals = values.into_inner();
            let mut formulas = Vec::new();
            literals.retain(|key, value| {
                if let Some(program) = Program::parse(value) {
                    let unit = match value.split_whitespace().nth(1) {
                        Some("px") => "px",
                        Some("em") => "em",
                        _ => "",
                    };
                    formulas.push((key.clone(), program, unit.to_owned()));
                    false
                } else {
                    true
                }
            });
            self.typography = Some(std::sync::Arc::new(LayoutInputs { root, literals, formulas }));
        }
        text
    }

    pub(super) fn read(raw: impl Fn(&str) -> String, reduced: bool) -> Self {
        let mut result = Self::default();
        #[inline(never)]
        fn bind<T>(raw: &dyn Fn(&str) -> String, key: &str, list: &mut Vec<Binding<T>>, set: fn(&mut T, f32)) -> bool {
            let Some(program) = Program::parse(&raw(key)) else {
                return false;
            };
            list.push(Binding { program, set });
            true
        }
        macro_rules! bind {
            ($list:expr, $($key:literal => $set:expr),* $(,)?) => { $(
                if bind(&raw, concat!("--blyrics-", $key), &mut $list, $set) {
                    result.credits |= $key.starts_with("credits-");
                    result.hover |= $key.starts_with("line-hover-");
                    result.browsing |= $key.contains("browsing");
                }
            )*};
        }
        bind!(result.layout,
            "instrumental-blank-line-height" => |t, v| t.blank_leading = v.clamp(0.5, 5.),
            "ring-margin-block" => |t, v| t.ring_margin = v.max(0.),
            "instrumental-dot-radius" => |t, v| t.dot_radius = v.clamp(0.1, 6.),
            "instrumental-dot-spacing" => |t, v| t.dot_spacing = v.clamp(0., 12.),
        );
        if reduced {
            return result;
        }
        bind!(result.pulse.fields,
            "word-pulse-attack" => |p, v| p.attack_s = (v * 0.001).max(0.001),
            "word-pulse-hold" => |p, v| p.hold_s = (v * 0.001).max(0.),
            "word-pulse-settle" => |p, v| p.settle_s = (v * 0.001).max(0.001),
            "word-pulse-start" => |p, v| p.start = v.clamp(0., 0.99),
            "word-pulse-weight" => |p, v| p.weight = v.clamp(-800., 800.),
            "word-pulse-width" => |p, v| p.width = v.clamp(-0.25, 0.25),
        );
        result.pulse.weighted = raw("--blyrics-word-pulse-weight").starts_with("formula(");
        result.pulse.timeline = Program::parse(&raw("--blyrics-word-pulse-timeline"));
        bind!(result.part,
            "highlight-glow-opacity" => |t, v| t.glow_opacity = v.clamp(0., 1.),
            "highlight-glow-duration-ratio" => |t, v| t.glow_duration_ratio = v.max(0.),
            "highlight-glow-min-duration" => |t, v| t.glow_min_s = (v * 0.001).max(0.001),
            "highlight-glow-radius-from" => |t, v| t.glow_radius_px = v.clamp(0., 128.),
            "highlight-glow-radius-to" => |t, v| t.glow_to = v.clamp(0., 128.),
            "highlight-glow-timeline" => |t, v| t.glow_progress = Some(v),
            "highlight-glow-easing" => |t, v| t.glow_progress = Some(v.clamp(0., 1.)),
            "swipe-lead-ratio" => |t, v| t.swipe_lead_ratio = v,
            "swipe-duration-ratio" => |t, v| t.swipe_duration_ratio = v.max(0.),
            "highlight-swipe-start-from" => |t, v| t.swipe_start_from = v,
            "highlight-swipe-start-to" => |t, v| t.swipe_start_to = v,
            "highlight-swipe-end-from" => |t, v| t.swipe_end_from = v,
            "highlight-swipe-end-to" => |t, v| t.swipe_end_to = v,
            "highlight-swipe-feather" => |t, v| t.swipe_end_to = t.swipe_start_to + v.clamp(0., 1.),
            "highlight-swipe-timeline" => |t, v| t.swipe_progress = Some(v),
            "highlight-swipe-easing" => |t, v| t.swipe_progress = Some(v.clamp(0., 1.)),
            "word-wobble-timeline" => |t, v| t.wobble_progress = Some(v),
            "word-wobble-easing" => |t, v| t.wobble_progress = Some(v.clamp(0., 1.)),
            "word-wobble-duration-ratio" => |t, v| t.wobble_duration_ratio = v.max(0.),
            "wobble-duration" => |t, v| t.wobble_s = (v * 0.001).max(0.001),
            "word-wobble-peak-offset" => |t, v| t.wobble_peak_offset = v.clamp(0., 1.),
            "word-wobble-settle-offset" => |t, v| t.wobble_settle_offset = v.clamp(0., 1.),
            "word-rise-extra-duration" => |t, v| t.word_rise_extra_s = (v * 0.001).max(0.),
            "word-active-opacity" => |t, v| t.active_opacity = v.clamp(0., 1.),
            "word-upcoming-opacity" => |t, v| t.upcoming_opacity = v.clamp(0., 1.),
        );
        bind!(result.line,
            "expression-strength" => |t, v| t.expression_strength = v.clamp(0., 2.),
            "instrumental-browsing-opacity" => |t, v| t.icon_browsing_opacity = Some(v.clamp(0., 1.)),
            "scale" => |t, v| t.rest_scale = v.clamp(0.01, 10.),
            "line-hover-duration" => |t, v| t.line_hover.duration_s = (v * 0.001).max(0.001),
            "decoration-duration" => |t, v| t.decoration_duration_s = (v * 0.001).max(0.001),
            "decoration-reveal" => |t, v| t.decoration_reveal = v.clamp(0., 10000.),
            "translation-delay" => |t, v| t.translation_delay_s = (v * 0.001).max(0.),
            "line-lead-opacity" => |t, v| t.lead_opacity = Some(v.clamp(0., 1.)),
            "line-lead-blur-duration" => |t, v| t.lead_blur_timing.0 = (v * 0.001).max(0.),
            "line-lead-blur" => |t, v| t.lead_blur = Some(v.clamp(0., 128.)),
            "line-hover-opacity" => |t, v| t.line_hover.opacity = Some(v.clamp(0., 1.)),
            "line-hover-scale" => |t, v| t.line_hover.scale = Some(v.clamp(0.01, 4.)),
            "line-hover-blur" => |t, v| t.line_hover.blur_px = Some(v.clamp(0., 128.)),
            "line-hover-plate-scale" => |t, v| t.hover_plate_scale = v.clamp(0., 4.),
            "line-hover-plate-scale-y" => |t, v| t.hover_plate_scale_y = v.clamp(0., 4.),
            "line-hover-plate-duration" => |t, v| t.hover_plate_duration = (v * 0.001).max(0.001),
            "line-opacity-browsing" => |t, v| t.line_opacity_browsing = Some(v.clamp(0., 1.)),
            "line-blur-browsing" => |t, v| t.line_blur_browsing = Some(v.clamp(0., 128.)),
            "line-browsing-scale" => |t, v| t.browsing_scale = Some(v.clamp(0.01, 4.)),
            "line-browsing-duration" => |t, v| t.browsing_timing.0 = (v * 0.001).max(0.001),
            "line-browsing-scale-duration" => |t, v| t.browsing_scale_timing.0 = (v * 0.001).max(0.001),
            "line-browsing-blur-duration" => |t, v| t.browsing_blur_timing.0 = (v * 0.001).max(0.001),
            "credits-hover-opacity" => |t, v| t.credits_hover_opacity = Some(v.clamp(0., 1.)),
            "credits-opacity" => |t, v| t.credits_opacity = v.clamp(0., 1.),
            "credits-focused-opacity" => |t, v| t.credits_focused_opacity = v.clamp(0., 1.),
            "credits-fade-duration" => |t, v| t.credits_fade_s = (v * 0.001).max(0.),
            "ring-wave-duration" => |t, v| t.ring_wave_s = (v * 0.001).max(0.001),
            "ring-wave-timeline" => |t, v| t.ring_progress = Some(v),
            "ring-delay" => |t, v| t.ring_delay = (v * 0.001).max(0.),
            "ring-trim" => |t, v| t.ring_trim = (v * 0.001).max(0.),
            "ring-duration-scale" => |t, v| t.ring_scale = v.clamp(0.01, 100.),
            "ring-lobes" => |t, v| t.ring_lobes = v.round().clamp(1., 12.),
            "ring-amplitude" => |t, v| t.ring_amplitude = v.clamp(0., 1.1),
            "ring-gap" => |t, v| t.ring_gap = v.clamp(0., 20.),
            "ring-stroke-width" => |t, v| t.ring_stroke = v.clamp(0.1, 2.5),
            "instrumental-dot-wave" => |t, v| t.dot_wave = v.clamp(0., 6.),
            "instrumental-dot-timeline" => |t, v| t.dot_progress = Some(v),
            "instrumental-dot-wavelength" => |t, v| t.dot_wavelength = v.clamp(1., 96.),
            "instrumental-dot-start" => |t, v| t.dot_start = v.clamp(-12., 36.),
            "instrumental-dot-end" => |t, v| t.dot_end = v.clamp(-12., 36.),
            "instrumental-dot-feather" => |t, v| t.dot_feather = v.clamp(0.001, 2.),
            "instrumental-wave-oscillation-duration" => |t, v| t.instrumental_oscillation_s = (v * 0.001).max(0.001),
            "instrumental-pulse-duration" => |t, v| t.instrumental_pulse_s = (v * 0.001).max(0.001),
            "instrumental-pulse-delay" => |t, v| t.pulse_delay = v * 0.001,
            "instrumental-pulse-scale" => |t, v| t.instrumental_pulse_scale = v.clamp(0.01, 4.),
            "instrumental-pulse-from-scale" => |t, v| t.pulse_from_scale = v.clamp(0.01, 4.),
            "instrumental-pulse-opacity" => |t, v| t.instrumental_pulse_opacity = v.clamp(0., 1.),
            "instrumental-pulse-from-opacity" => |t, v| t.instrumental_pulse_from = v.clamp(0., 1.),
            "instrumental-pulse-glow-radius" => |t, v| t.instrumental_pulse_radius = v.clamp(0., 128.),
            "instrumental-idle-opacity" => |t, v| t.instrumental_idle_opacity = v.clamp(0., 1.),
            "instrumental-icon-origin" => |t, v| t.icon_origin = v.clamp(-4., 4.),
            "instrumental-enter-delay" => |t, v| t.icon_enter_delay = v * 0.001,
            "instrumental-exit-delay" => |t, v| t.icon_exit_delay = v * 0.001,
            "instrumental-opacity-duration" => |t, v| t.icon_fade = Some((v * 0.001).max(0.001)),
            "instrumental-fill-fade-duration" => |t, v| t.instrumental_fill_fade_s = (v * 0.001).max(0.001),
            "scale-transition-duration" => |t, v| t.scale_duration_s = (v * 0.001).max(0.001),
            "active-scale" => |t, v| t.active_scale = v.clamp(0.01, 10.),
            "lyric-highlight-fade-in-duration" => |t, v| t.fade_in_s = (v * 0.001).max(0.001),
            "lyric-highlight-fade-out-duration" => |t, v| t.fade_out_s = (v * 0.001).max(0.001),
            "line-shadow-duration" => |t, v| t.shadow_duration = (v * 0.001).max(0.001),
            "backing-opacity" => |t, v| t.typography.backing_opacity = v.clamp(0., 1.),
        );
        result
    }

    pub fn for_layout(&self, theme: &Theme, line: &Line) -> Option<Box<Theme>> {
        if self.layout.is_empty() && self.typography.is_none() {
            return None;
        }
        let mut out = Box::new(theme.clone());
        let mut inputs = Inputs::for_line(line, line.start_s, 0., false, Default::default());
        inputs.frame.viewport = self.viewport;
        inputs.frame.rate = 1.;
        if let Some(data) = &self.typography {
            out.typography = Typography::read(
                |key| {
                    if let Some((_, program, unit)) = data.formulas.iter().find(|(name, _, _)| name == key) {
                        return program.eval(&inputs).map(|v| format!("{v}{unit}")).unwrap_or_default();
                    }
                    data.literals.get(key).cloned().unwrap_or_default()
                },
                data.root,
                self.viewport,
            );
        }
        for field in &self.layout {
            field.apply(&mut out, &inputs)
        }
        Some(out)
    }
    pub fn for_line(&self, theme: &Theme, line: &Line, moment: Moment) -> Option<Box<Theme>> {
        if self.line.is_empty() {
            return None;
        }
        let mut out = Box::new(theme.clone());
        let inputs = Inputs::for_line(line, moment.lyric, moment.distance, true, moment.frame);
        for field in &self.line {
            field.apply(&mut out, &inputs)
        }
        Some(out)
    }
    pub fn for_part(&self, mut out: Highlight, inputs: &Inputs, fixed: bool) -> Highlight {
        for field in self.part.iter().filter(|f| f.fixed() == fixed) {
            field.apply(&mut out, inputs)
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{formula::Structure, program::ThemeProgram};
    #[test]
    fn prepare_the_attack_once_and_follow_playback_rate_live() {
        let mut source = ThemeProgram::default();
        for (name, value) in [
            ("word-pulse-attack", "formula(value number letter.duration 2 mul)"),
            ("word-pulse-weight", "formula(value number 120 playback.rate mul)"),
            ("highlight-glow-min-duration", "formula(value number word.duration 2 div)"),
            ("highlight-swipe-start-from", "formula(value number 0.2 word.progress mul)"),
            ("highlight-swipe-start-to", "formula(value number word.duration 1000 div)"),
            ("highlight-swipe-feather", "formula(value number word.progress 0.5 mul)"),
            ("word-active-opacity", "formula(value number 1 word.progress sub)"),
            ("swipe-lead-ratio", "formula(value number word.progress 0.1 mul)"),
            ("ring-wave-duration", "formula(value number line.duration 2 div)"),
        ] {
            source.values.insert(format!("--blyrics-{name}"), value.into());
        }
        let theme = source.theme(10.);
        let mut inputs = Inputs {
            line_ms: 6000.,
            word_ms: 1200.,
            part_ms: 900.,
            structure: Structure { letter_ms: 180., ..Default::default() },
            ..Default::default()
        };
        let pulse = &theme.numeric.pulse;
        let prepared = pulse.prepared(theme.pulse, &inputs);
        assert!((prepared.attack_s - 0.36).abs() < 0.0001);
        inputs.part_ms = 100.;
        inputs.frame.rate = 1.5;
        inputs.word = 0.5;
        let live = pulse.update(prepared, &inputs);
        assert_eq!(live.attack_s, prepared.attack_s);
        assert_eq!(live.weight, 180.);
        let fixed = theme.numeric.for_part(theme.highlight(), &inputs, true);
        let updated = theme.numeric.for_part(fixed, &inputs, false);
        let mut line = theme.clone();
        for field in &theme.numeric.line {
            field.apply(&mut line, &inputs);
        }
        assert_eq!(updated.swipe_start_from, 0.1);
        assert_eq!(updated.swipe_end_to, fixed.swipe_start_to + 0.25);
        assert_eq!(updated.active_opacity, 0.5);
        assert_eq!(updated.swipe_lead_ratio, 0.05);
        inputs.word = 0.;
        let sought = theme.numeric.for_part(fixed, &inputs, false);
        assert_eq!(sought.swipe_end_to, fixed.swipe_start_to);
        assert_eq!(sought.active_opacity, 1.);
        assert!((updated.glow_min_s - 0.6).abs() < 0.0001);
        assert!((line.ring_wave_s - 3.).abs() < 0.0001);
    }
}
