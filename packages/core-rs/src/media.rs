//! Compiled paint subscriptions. A sample never changes the program, clock or layout.
use crate::{
    layout::{LineLayout, Rgba},
    program::ThemeProgram,
    song::Line,
    theme::Theme,
};

#[derive(Default, Clone, Copy, serde::Deserialize)]
pub struct Sample {
    pub sequence: u32,
    pub timestamp: f64,
    pub palette: [u32; 3],
    pub brightness: f32,
    pub available: u8,
}

impl Sample {
    fn color(self, slot: usize, fallback: Rgba) -> Rgba {
        if self.available & (1 << slot) == 0 {
            return fallback;
        }
        let rgb = self.palette[slot];
        let component = |shift: u32| ((rgb >> shift) & 255) as f32 / 255.;
        [component(16), component(8), component(0), 1.]
    }
}

#[derive(Default)]
pub struct Media {
    sample: Option<Sample>,
    colors: [Option<(usize, Rgba)>; 4],
    opacity: bool,
}

impl Media {
    pub fn bind(&mut self, program: &ThemeProgram, theme: &mut Theme) {
        let text = &theme.typography;
        self.colors = [
            ("--blyrics-lyric-active-color", text.active),
            ("--blyrics-lyric-inactive-color", text.inactive),
            ("--blyrics-glow-color", text.glow),
            ("--blyrics-long-glow-color", text.long_glow.unwrap_or(text.glow)),
        ]
        .map(|(key, fallback)| {
            let name = program.values.get(key)?.strip_prefix("var(--blyrics-video-")?.split_once(',')?.0;
            let slot = ["primary", "secondary", "dominant"].iter().position(|&s| s == name)?;
            Some((slot, fallback))
        });
        self.opacity = program
            .values
            .get("--blyrics-highlight-glow-opacity")
            .is_some_and(|v| v.starts_with("var(--blyrics-video-brightness,"));
        self.apply(theme);
    }

    pub fn update(&mut self, sample: Sample, theme: &mut Theme) -> bool {
        if !sample.timestamp.is_finite()
            || sample.timestamp < 0.
            || sample.available > 15
            || sample.palette.iter().any(|&rgb| rgb > 0xffffff)
            || !(0. ..=1.).contains(&sample.brightness)
            || self.sample.is_some_and(|last| sample.sequence <= last.sequence || sample.timestamp < last.timestamp)
        {
            return false;
        }
        self.sample = Some(sample);
        self.apply(theme)
    }

    fn apply(&self, theme: &mut Theme) -> bool {
        let Some(sample) = self.sample else { return false };
        let mut changed = false;
        let text = &mut theme.typography;
        let mut long = text.long_glow.unwrap_or(text.glow);
        for (binding, dst) in self.colors.iter().zip([&mut text.active, &mut text.inactive, &mut text.glow, &mut long])
        {
            if let Some(&(slot, fallback)) = binding.as_ref() {
                let next = sample.color(slot, fallback);
                changed |= next != *dst;
                *dst = next;
            }
        }
        if self.colors[3].is_some() {
            text.long_glow = Some(long);
        }
        if self.opacity {
            let next = if sample.available & 8 != 0 { sample.brightness } else { 1. };
            changed |= next != theme.glow_opacity;
            theme.glow_opacity = next;
        }
        changed
    }

    // Reuse the existing coverage masks, including for lines materialized while
    // off screen. Explicit singer, message and instrumental overrides still win.
    pub fn paint(&self, layout: &mut LineLayout, line: &Line, theme: &Theme, empty: bool) {
        if self.colors.iter().all(Option::is_none) || empty {
            return;
        }
        let style = &theme.typography;
        let singer = style.singer(line.agent.as_deref());
        let active = self.colors[0].is_some() && singer.and_then(|s| s.active).is_none();
        let inactive = self.colors[1].is_some() && singer.and_then(|s| s.inactive).is_none();
        if active {
            layout.active = style.active;
        }
        if inactive && !(line.instrumental && style.instrumental_color.is_some()) {
            layout.inactive = style.inactive;
        }
        for (part, paint) in line.parts.iter().zip(&mut layout.parts) {
            if active {
                paint.active = style.active;
            }
            if inactive {
                paint.inactive = style.inactive;
            }
            if self.colors[2].is_some() || self.colors[3].is_some() {
                paint.glow = style
                    .long_glow
                    .filter(|_| part.duration_s > style.long_threshold)
                    .or_else(|| singer.and_then(|s| s.glow))
                    .unwrap_or(style.glow);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_subscribed_changes_wake_paint() {
        let mut p = ThemeProgram::default();
        p.values.insert("--blyrics-lyric-active-color".into(), "var(--blyrics-video-secondary, red)".into());
        p.values.insert("--blyrics-highlight-glow-opacity".into(), "var(--blyrics-video-brightness, 1)".into());
        let mut theme = p.theme(16.);
        let mut media = Media::default();
        let mut s = Sample { sequence: 1, timestamp: 1., available: 15, palette: [0, 255, 0], brightness: 0.4 };
        assert!(!media.update(s, &mut theme));
        media.bind(&p, &mut theme);
        assert_eq!(theme.typography.active, [0., 0., 1., 1.]);
        assert_eq!(theme.glow_opacity, 0.4);
        s.palette[0] = 123;
        s.sequence = 2;
        assert!(!media.update(s, &mut theme));
        s.available = 0;
        assert!(!media.update(s, &mut theme));
        s.sequence = 3;
        assert!(media.update(s, &mut theme));
        assert_eq!(theme.typography.active, [1., 0., 0., 1.]);
        assert_eq!(theme.glow_opacity, 1.);
    }
}
