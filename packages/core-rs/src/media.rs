//! GPU paint subscriptions. Only a palette revision and availability cross into Rust.
use crate::{
    layout::{LineLayout, Rgba},
    program::ThemeProgram,
    song::Line,
    theme::Theme,
};

#[derive(Default)]
pub struct Media {
    colors: [Option<(usize, Rgba)>; 6],
    pub(crate) transforms: String,
    romanized: Option<f32>,
    opacity: bool,
    gpu: bool,
}

impl Media {
    pub fn bind(&mut self, program: &ThemeProgram, theme: &mut Theme) {
        let text = &theme.typography;
        self.transforms.clear();
        let slots = [
            ("--blyrics-lyric-active-color", text.active),
            ("--blyrics-lyric-inactive-color", text.inactive),
            ("--blyrics-glow-color", text.glow),
            ("--blyrics-long-glow-color", text.long_glow.unwrap_or(text.glow)),
            ("--blyrics-word-active-color", theme.word_active.unwrap_or([1.; 4])),
            ("--blyrics-edge-color", theme.edge_color.unwrap_or([1.; 4])),
        ];
        self.colors = std::array::from_fn(|index| {
            let (key, fallback) = slots[index];
            let value = program.values.get(key)?;
            if !value.contains("var(--blyrics-video-") {
                return None;
            }
            let relative = lyrics_values::relative::video_color(value);
            let base = relative.as_ref().map_or(value.as_str(), |c| c.base);
            let name = base.strip_prefix("var(--blyrics-video-")?.split_once(',')?.0;
            let slot = ["primary", "secondary", "dominant"].iter().position(|&s| s == name)?;
            if let Some(c) = relative {
                use std::fmt::Write;
                let tag = index + 4;
                writeln!(self.transforms, "if slot == {tag}u {{ let rgb = palette[{slot}].rgb; {} }}", c.expression)
                    .unwrap();
                Some((tag - 1, fallback))
            } else {
                Some((slot, fallback))
            }
        });
        self.romanized = (self.colors[4].is_some()
            && !program.values.contains_key("--blyrics-romanized-active-color")
            && !program.values.contains_key("--blyrics-translated-active-color"))
        .then(|| {
            lyrics_values::fraction(&crate::program::resolve(&program.values, "--blyrics-romanized-opacity"))
                .unwrap_or(1.)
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
        let mut word = theme.word_active.unwrap_or_default();
        let mut edge = theme.edge_color.unwrap_or_default();
        for (binding, dst) in self.colors.iter().zip([
            &mut text.active,
            &mut text.inactive,
            &mut text.glow,
            &mut long,
            &mut word,
            &mut edge,
        ]) {
            if let Some(&(slot, fallback)) = binding.as_ref() {
                // Negative red tags a swatch for ink.wgsl. The actual color stays on the device.
                *dst = if self.gpu { [-((slot + 1) as f32), 0., 0., 1.] } else { fallback };
            }
        }
        if self.colors[3].is_some() {
            text.long_glow = Some(long);
        }
        if self.colors[4].is_some() {
            theme.word_active = Some(word);
            if let Some(opacity) = self.romanized {
                word[3] *= opacity;
                text.romanization.active = Some(word);
            }
        }
        if self.colors[5].is_some() {
            theme.edge_color = Some(edge);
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
        if self.romanized.is_some() && layout.romanization_active.is_some() {
            layout.romanization_active = style.romanization.active;
        }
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
    fn same_swatch_can_have_distinct_transforms_and_restore_album_ink() {
        let mut p = ThemeProgram::default();
        let base = "var(--blyrics-video-primary, red)";
        p.values.insert("--blyrics-word-active-color".into(), format!("color(from {base} srgb-linear 2 g b)"));
        p.values.insert("--blyrics-edge-color".into(), format!("oklch(from {base} l c h / 0.5)"));
        let mut theme = p.theme(16.);
        let mut media = Media::default();
        media.bind(&p, &mut theme);
        assert_eq!(media.transforms.matches("palette[0]").count(), 2);
        assert!(theme.word_active.unwrap()[0] > 1.);
        assert_eq!(theme.edge_color.unwrap()[3], 0.5);
        media.gpu_frame(true, &mut theme);
        assert_eq!(theme.word_active.unwrap()[0], -8.);
        assert_eq!(theme.edge_color.unwrap()[0], -9.);
        media.gpu_frame(false, &mut theme);
        assert!(theme.word_active.unwrap()[0] > 1.);
        p.values.clear();
        media.bind(&p, &mut theme);
        assert!(media.transforms.is_empty());
    }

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
