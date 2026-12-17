//! Headless rendering. A frame depends on playback time, not on the previous draw.
//! Keep the renderer alive across frames to retain shaped runs, masks and GPU pages.
use crate::{
    compositor::Compositor,
    formula::{FrameInputs, Inputs},
    gpu::{Gpu, LineTexture},
    layout::{
        native::{Typesetter, Viewport},
        LineLayout, Measured,
    },
    model::SyncType,
    paint::{self, Frame, Moment, Phase, Placement},
    raster::Rasterizer,
    scroll::Side,
    song::Song,
    theme::{LineDistance, Theme},
};

pub struct Renderer {
    gpu: Gpu,
    raster: Rasterizer,
    compositor: Compositor,
    typesetter: Typesetter,
    song: Song,
    theme: Theme,
    measured: Measured,
    layouts: Vec<Option<LineLayout>>,
    textures: Vec<Option<LineTexture>>,
    size: (u32, u32),
    root: f32,
}

impl Renderer {
    pub async fn new(
        song: Song,
        theme: Theme,
        mut typesetter: Typesetter,
        size: (u32, u32),
        root: f32,
    ) -> Result<Self, String> {
        let mut gpu = Gpu::offscreen().await?;
        let measured = Self::layout(&mut gpu, &mut typesetter, &song, &theme, size, root)?;
        let n = song.lines.len() + usize::from(measured.credits.is_some());
        Ok(Self {
            gpu,
            typesetter,
            song,
            theme,
            measured,
            size,
            root,
            raster: Rasterizer::default(),
            compositor: Compositor::default(),
            layouts: (0..n).map(|_| None).collect(),
            textures: (0..n).map(|_| None).collect(),
        })
    }
    fn layout(
        gpu: &mut Gpu,
        typesetter: &mut Typesetter,
        song: &Song,
        theme: &Theme,
        size: (u32, u32),
        root: f32,
    ) -> Result<Measured, String> {
        let (w, h) = size;
        if w == 0 || h == 0 || w > 8192 || h > 8192 || !root.is_finite() || root <= 0. {
            return Err("Invalid dimensions".into());
        }
        gpu.resize(w as f32, h as f32, 1.);
        gpu.set_fade(theme.fade_top, theme.fade_bottom);
        typesetter
            .measure(Viewport { width: w as f32, left: 0., top: 2. * root, stage: false }, song, theme, root)
            .ok_or_else(|| "Cannot shape lyrics".into())
    }
    pub fn resize(&mut self, size: (u32, u32)) -> Result<(), String> {
        if size == self.size {
            return Ok(());
        }
        self.measured = Self::layout(&mut self.gpu, &mut self.typesetter, &self.song, &self.theme, size, self.root)?;
        self.size = size;
        self.layouts.fill_with(|| None);
        for texture in self.textures.iter_mut().filter_map(Option::take) {
            self.gpu.release(texture);
        }
        Ok(())
    }
    pub fn geometry(&self) -> &Measured {
        &self.measured
    }
    /// Use the same device for downstream GPU processing of the output texture.
    pub fn device_queue(&self) -> Option<(&wgpu::Device, &wgpu::Queue)> {
        self.gpu.device_queue()
    }
    pub fn texture(&self) -> Option<&wgpu::Texture> {
        self.gpu.output()
    }
    /// Tightly packed, premultiplied sRGB RGBA8. Blocks only when CPU pixels are requested.
    pub fn readback(&self) -> Result<Vec<u8>, String> {
        self.gpu.readback()
    }

    pub fn render(&mut self, time: f32) -> Result<(), String> {
        if !time.is_finite() {
            return Err("Invalid time".into());
        }
        for _ in 0..4 {
            if self.gpu.needs_page_reset() {
                self.textures.fill_with(|| None);
                self.gpu.reset_pages();
            }
            self.draw(time)?;
            if !self.gpu.needs_page_reset() {
                return Ok(());
            }
        }
        Err("Frame exceeds device atlas capacity".into())
    }

    fn draw(&mut self, time: f32) -> Result<(), String> {
        self.compositor.clear();
        let theme = &self.theme;
        let song = &self.song;
        let sync = song.sync;
        let (width, height) = (self.size.0 as f32, self.size.1 as f32);
        let lyric = time
            + match sync {
                SyncType::Richsync => theme.richsync_offset_s,
                SyncType::Synced => theme.line_offset_s,
                SyncType::None => 0.,
            };
        let clock = lyric + theme.scroll_offset_s;
        let focus = if sync == SyncType::None {
            0
        } else {
            song.lines.partition_point(|line| line.start_s <= clock).saturating_sub(1)
        };
        let target = |i: usize| {
            self.measured
                .lines
                .get(i)
                .map_or(0., |g| (g.top + g.height * 0.5 - height * theme.target_scroll_ratio).max(0.))
        };
        let start = song.lines.get(focus).map_or(0., |l| l.start_s);
        let elapsed = ((clock - start) * 1000.).max(0.);
        let offset = target(focus);
        let delta = offset - target(focus.saturating_sub(1));
        let frame = FrameInputs { time, rate: 1., viewport: (width, height), velocity: 0. };
        let (mut under, mut quads, mut blurs) = (vec![], vec![], vec![]);
        for i in 0..self.layouts.len() {
            let credits = i == song.lines.len();
            let g = if credits { self.measured.credits.as_ref().unwrap().geometry } else { self.measured.lines[i] };
            let (duration, ease) = theme.line_scroll.at(Side::of(i, focus, delta), i.abs_diff(focus));
            let progress = if theme.reduced_motion || delta == 0. {
                1.
            } else {
                ease.at((elapsed / duration.max(1.) as f32).clamp(0., 1.))
            };
            let y = g.top - offset + delta * (1. - progress);
            if y + g.height + g.font_px < 0. || y - g.font_px > height {
                if let Some(texture) = self.textures[i].take() {
                    self.gpu.release(texture);
                }
                continue;
            }
            let Some(line) = song.lines.get(i).or_else(|| song.lines.last()) else {
                continue;
            };
            if self.layouts[i].is_none() {
                self.layouts[i] =
                    if credits { self.measured.credits.clone() } else { self.typesetter.take_line(i, line, theme) };
            }
            let layout = self.layouts[i].as_mut().ok_or("Missing shaped line")?;
            if layout.slots.is_empty() {
                continue;
            }
            let end = song.lines.get(i + 1).map_or(line.end_s() + 0.05, |next| next.start_s.max(line.end_s() + 0.05));
            let live = !credits && sync != SyncType::None && lyric >= line.start_s && lyric < end;
            let phase = if live { Phase::Live } else { Phase::Idle };
            let distance = if live || sync == SyncType::None { 0. } else { i as f32 - focus as f32 };
            let moment = Moment { frame, distance, lyric, now_ms: time as f64 * 1000., sync, ring_motion: 1. };
            let mut d = LineDistance::new(distance, line.start_s, end, lyric);
            let effects = &theme.line_effects;
            d.inputs = Inputs::for_line(line, lyric, distance, effects.uses_cues(), frame);
            let look = effects.at(d);
            let placement = Placement {
                x: g.left,
                y: 0.,
                dpr: 1.,
                opacity: if credits { theme.credits_opacity } else { look.opacity },
                translation_dy: 0.,
                translation_entry: 1.,
                romanization_entry: 1.,
                hover_scale: (1., 1.),
                hover_color: None,
                hovered: 0.,
                saturate: look.saturate,
                brightness: look.brightness,
                hdr: false,
                rest_scale: effects.scale_at(d).unwrap_or(theme.rest_scale),
                scale_x: effects.scale_x.at(d).unwrap_or(1.).clamp(0.25, 2.),
                weight: effects.weight.at(d).map(|w| (w.clamp(100., 900.), 1.)),
                snap: false,
            };
            let pose = (!credits).then(|| Frame::new(line, layout, phase, moment, theme));
            if pose.as_ref().is_some_and(|p| p.update_exact(layout, &placement)) {
                if let Some(texture) = &mut self.textures[i] {
                    if !self.raster.patch_line(layout, 1., &mut self.gpu, texture) {
                        self.gpu.release(self.textures[i].take().unwrap());
                    }
                }
            }
            if self.textures[i].is_none() {
                let pixels = self.raster.draw_line(layout, 1., &self.gpu).ok_or("Could not rasterize line")?;
                self.textures[i] = self.gpu.upload_line(pixels);
            }
            if self.gpu.needs_page_reset() {
                return Ok(());
            }
            let texture = self.textures[i].as_ref().ok_or("Could not upload line")?;
            quads.clear();
            under.clear();
            blurs.clear();
            if let Some(pose) = pose {
                paint::paint_line(&mut quads, &mut under, &mut blurs, layout, placement, pose);
            } else {
                paint::paint_static(&mut quads, layout, layout.static_color, placement, theme.rest_scale);
            }
            texture.place(&mut quads);
            texture.place(&mut under);
            for blur in &mut blurs {
                texture.place(&mut blur.quads);
            }
            self.compositor.line(texture.upload, y, look.blur, 1., (&under, &quads, &blurs));
        }
        self.compositor.submit(&mut self.gpu, 1.);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        model::Lyric,
        program::ThemeProgram,
        song::{build_song, Decorations},
    };

    #[test]
    #[ignore = "requires a native wgpu adapter"]
    fn renders_without_a_window() {
        let lyrics: Vec<Lyric>=serde_json::from_str(r#"[{"words":"First light","startTimeMs":0,"durationMs":1500,"parts":[{"words":"First ","startTimeMs":0,"durationMs":750},{"words":"light","startTimeMs":750,"durationMs":750}]}]"#).unwrap();
        let theme = ThemeProgram::default().theme(10.);
        let song = build_song(
            &lyrics,
            &[],
            &Default::default(),
            &theme.settings,
            Decorations { translations: true, romanizations: true },
        );
        let mut renderer =
            pollster::block_on(Renderer::new(song, theme, Typesetter::bundled(), (341, 219), 10.)).unwrap();
        let mut frame = |time| {
            renderer.render(time).unwrap();
            renderer.readback().unwrap()
        };
        let first = frame(0.25);
        assert_eq!(first.len(), 341 * 219 * 4);
        assert!(first.iter().any(|&b| b != 0));
        assert!(frame(1.25) != first);
        assert!(frame(0.25) == first);
        renderer.resize((517, 335)).unwrap();
        renderer.render(0.5).unwrap();
        assert_eq!(renderer.readback().unwrap().len(), 517 * 335 * 4);
    }
}
