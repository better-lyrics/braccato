//! GPU paint subscriptions. Only a palette revision and availability cross into Rust.
use crate::{
    layout::{LineLayout, Rgba},
    program::ThemeProgram,
    song::Line,
    theme::Theme,
};

#[derive(Default)]
pub struct Media {
    colors: [Option<(usize, Rgba)>; 4],
    opacity: bool,
    gpu: bool,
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

    #[cfg(any(target_arch = "wasm32", test))]
    pub fn gpu_frame(&mut self, enabled: bool, theme: &mut Theme) -> Option<bool> {
        let changed = self.gpu != enabled;
        self.gpu = enabled;
        if !self.opacity && self.colors.iter().all(Option::is_none) {
            return None;
        }
        if changed {
            self.apply(theme);
        }
        Some(changed)
    }

    fn apply(&self, theme: &mut Theme) {
        theme.video_glow = self.gpu && self.opacity;
        let text = &mut theme.typography;
        let mut long = text.long_glow.unwrap_or(text.glow);
        for (binding, dst) in self.colors.iter().zip([&mut text.active, &mut text.inactive, &mut text.glow, &mut long])
        {
            if let Some(&(slot, fallback)) = binding.as_ref() {
                // Negative red tags a swatch for ink.wgsl. The actual color stays on the device.
                *dst = if self.gpu { [-((slot + 1) as f32), 0., 0., 1.] } else { fallback };
            }
        }
        if self.colors[3].is_some() {
            text.long_glow = Some(long);
        }
        if self.opacity {
            theme.glow_opacity = 1.;
        }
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
    fn only_switching_palette_availability_changes_the_paint_bindings() {
        let mut p = ThemeProgram::default();
        p.values.insert("--blyrics-lyric-active-color".into(), "var(--blyrics-video-secondary, red)".into());
        p.values.insert("--blyrics-highlight-glow-opacity".into(), "var(--blyrics-video-brightness, 1)".into());
        let mut theme = p.theme(16.);
        let mut media = Media::default();
        assert_eq!(media.gpu_frame(true, &mut theme), None);
        media.bind(&p, &mut theme);
        assert_eq!(theme.typography.active, [-2., 0., 0., 1.]);
        assert!(theme.video_glow);
        assert_eq!(media.gpu_frame(true, &mut theme), Some(false));
        assert_eq!(media.gpu_frame(false, &mut theme), Some(true));
        assert_eq!(theme.typography.active, [1., 0., 0., 1.]);
        assert_eq!(theme.glow_opacity, 1.);
        assert!(!theme.video_glow);
    }
}
