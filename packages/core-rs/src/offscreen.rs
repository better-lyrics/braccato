//! Headless rendering. A frame depends on playback time, not on the previous draw.
//! Keep the renderer alive across frames to retain shaped runs, masks and GPU pages.
use crate::{
    compositor::Compositor,
    formula::{FrameInputs, Inputs},
    gpu::{Gpu, LineTexture},
    layout::{native::Typesetter, LineGeometry, LineLayout, Measured},
    model::SyncType,
    paint::{self, Moment, Phase, Placement},
    program::{Host, ThemeProgram},
    raster::Rasterizer,
    scroll::{self, Side},
    song::Song,
    theme::{LineDistance, Theme},
};

/// Paint stays in the line's own coordinates, so a scroll only moves
/// the finished layers in the compositor. Drop them with their atlas slot.
#[derive(Default)]
struct Resident {
    texture: Option<LineTexture>,
    idle: Option<Placement>,
    painted: paint::Painted,
}

struct Scroll {
    lines: Vec<scroll::ScrollLine>,
    credits: Option<scroll::ScrollLine>,
    params: scroll::ScrollParams,
    view: scroll::Viewport,
    bounds: Option<(f32, f32)>,
}
impl Scroll {
    fn new(song: &Song, measured: &Measured, theme: &Theme, host: &Host, height: f32) -> Self {
        let (lines, credits, params) = scroll::metrics(song, measured, theme, 0.);
        let (inset_top, inset_bottom) = host.insets(height);
        Self {
            lines,
            credits,
            params,
            bounds: measured.lines.is_sorted_by(|a, b| a.top <= b.top).then(|| {
                measured
                    .lines
                    .iter()
                    .fold((0.0_f32, 0.0_f32), |(h, margin), g| (h.max(g.height), margin.max(g.font_px)))
            }),
            view: scroll::Viewport {
                height,
                inset_top,
                inset_bottom,
                max_scroll: (measured.content_height - height).max(0.),
            },
        }
    }

    /// All rows past the last timing entry on either side of the focus
    /// follow the same curve on that side. Search those two sorted tails
    /// using the largest line and margin. Keep the middle for per-row easing.
    fn visible(
        &self,
        lines: &[LineGeometry],
        offset: f32,
        focus: usize,
        moving: bool,
        glide: impl Fn(usize) -> f32,
    ) -> std::ops::Range<usize> {
        let n = lines.len();
        let Some((tallest, margin)) = self.bounds else { return 0..n };
        let left = if moving { focus.saturating_sub(scroll::TIMED_DISTANCE) } else { n };
        let right = if moving { (focus + scroll::TIMED_DISTANCE).min(n) } else { 0 };
        let top = glide(0);
        let bottom = glide(right);
        let start = lines[..left].partition_point(|g| g.top - offset + top + tallest + margin < 0.);
        let end = right + lines[right..].partition_point(|g| g.top - offset + bottom - margin <= self.view.height);
        start..end
    }

    fn target(&self, seconds: f32) -> f32 {
        scroll::AutoScroll::default()
            .tick(&self.lines, self.credits, seconds, &self.params, self.view, 0., true)
            .map_or(0., |plan| plan.to)
    }
}

pub struct Renderer {
    gpu: Gpu,
    raster: Rasterizer,
    compositor: Compositor,
    typesetter: Typesetter,
    song: Song,
    theme: Theme,
    scroll: Scroll,
    timeline: Option<crate::stage::Timeline>,
    visible: std::ops::Range<usize>,
    source: Option<(ThemeProgram, Host)>,
    hdr: bool,
    playing: bool,
    measured: Measured,
    layouts: Vec<Option<LineLayout>>,
    resident: Vec<Option<Box<Resident>>>,
    size: (u32, u32),
    root: f32,
}

impl Renderer {
    /// Request a private device and retain the program for future resizes.
    pub async fn from_program(
        song: Song,
        program: ThemeProgram,
        host: Host,
        fonts: Typesetter,
        size: (u32, u32),
        hdr: bool,
    ) -> Result<Self, String> {
        Self::from_program_on(Gpu::offscreen().await?, song, program, host, fonts, size, hdr)
    }

    /// Share a native app's wgpu device and its queue. Both handles are cloned.
    /// Request at least [`wgpu::Limits::downlevel_defaults`] when creating the device.
    /// The app retains responsibility for device polling and recovery after device loss.
    ///
    /// ```no_run
    /// # use braccato_core_rs::{layout::native::Typesetter, offscreen::Renderer, program::ThemeProgram, song::Song};
    /// # async fn example(device: &wgpu::Device, queue: &wgpu::Queue, song: Song,
    /// #                  target: &wgpu::TextureView, format: wgpu::TextureFormat) -> Result<(), String> {
    /// let mut lyrics = Renderer::with_device(
    ///     (device, queue), song, ThemeProgram::default(), Default::default(),
    ///     Typesetter::bundled(), (640, 360), false,
    /// ).await?;
    /// let blit = wgpu::util::TextureBlitterBuilder::new(device, format)
    ///     .blend_state(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING)
    ///     .build();
    ///
    /// // Each frame, draw over the host's existing SDR image.
    /// let view = lyrics.render_texture(1.25)?.create_view(&Default::default());
    /// let mut encoder = device.create_command_encoder(&Default::default());
    /// blit.copy(device, &mut encoder, &view, target);
    /// queue.submit([encoder.finish()]);
    /// # Ok(())
    /// # }
    /// ```
    pub async fn with_device(
        (device, queue): (&wgpu::Device, &wgpu::Queue),
        song: Song,
        program: ThemeProgram,
        host: Host,
        fonts: Typesetter,
        size: (u32, u32),
        hdr: bool,
    ) -> Result<Self, String> {
        Self::from_program_on(Gpu::with_device(device, queue).await?, song, program, host, fonts, size, hdr)
    }

    fn from_program_on(
        gpu: Gpu,
        song: Song,
        program: ThemeProgram,
        host: Host,
        fonts: Typesetter,
        size: (u32, u32),
        hdr: bool,
    ) -> Result<Self, String> {
        let theme = host.resolve(&program, (size.0 as f32, size.1 as f32));
        let mut renderer = Self::new_with_host(gpu, song, theme, fonts, size, &host, hdr)?;
        renderer.source = Some((program, host));
        Ok(renderer)
    }
    pub async fn new(
        song: Song,
        theme: Theme,
        typesetter: Typesetter,
        size: (u32, u32),
        root: f32,
    ) -> Result<Self, String> {
        let host = Host { root, ..Default::default() };
        Self::new_with_host(Gpu::offscreen().await?, song, theme, typesetter, size, &host, false)
    }
    fn new_with_host(
        mut gpu: Gpu,
        song: Song,
        theme: Theme,
        mut typesetter: Typesetter,
        size: (u32, u32),
        host: &Host,
        hdr: bool,
    ) -> Result<Self, String> {
        let root = host.root;
        gpu.set_hdr(hdr)?;
        let measured = Self::layout(&mut gpu, &mut typesetter, &song, &theme, size, host)?;
        let timeline = host.mode.stage().then(|| crate::stage::Timeline::new(&song, &measured, size.1 as f32, &theme));
        let n = song.lines.len() + usize::from(measured.credits.is_some());
        Ok(Self {
            scroll: Scroll::new(&song, &measured, &theme, host, size.1 as f32),
            gpu,
            typesetter,
            song,
            theme,
            timeline,
            visible: 0..0,
            source: None,
            hdr,
            playing: host.playing,
            measured,
            size,
            root,
            raster: Rasterizer::default(),
            compositor: Compositor::default(),
            layouts: (0..n).map(|_| None).collect(),
            resident: (0..n).map(|_| None).collect(),
        })
    }
    fn layout(
        gpu: &mut Gpu,
        typesetter: &mut Typesetter,
        song: &Song,
        theme: &Theme,
        size: (u32, u32),
        host: &Host,
    ) -> Result<Measured, String> {
        let root = host.root;
        let (w, h) = size;
        let limit = gpu.device_queue().map_or(8192, |(device, _)| device.limits().max_texture_dimension_2d.min(8192));
        if w == 0 || h == 0 || w > limit || h > limit || !root.is_finite() || root <= 0. {
            return Err("Invalid dimensions".into());
        }
        gpu.resize(w as f32, h as f32, 1.);
        gpu.set_fade(theme.fade_top, theme.fade_bottom, theme.mask, theme.edge_color);
        let stage = host.mode.stage();
        let mut measured = typesetter.measure(w as f32, stage, song, theme).ok_or("Cannot shape lyrics")?;
        gpu.set_sampled_masks(crate::layout::native::sampled_masks(song, theme));
        gpu.set_affine(theme.animations.affine());
        let top = host.top(&measured, theme, h as f32);
        for g in measured.lines.iter_mut().chain(measured.credits.iter_mut().map(|c| &mut c.geometry)) {
            g.top += top
        }
        measured.content_height += top + host.bottom(&measured, theme, h as f32, top);
        Ok(measured)
    }
    pub fn resize(&mut self, size: (u32, u32)) -> Result<(), String> {
        if size == self.size {
            return Ok(());
        }
        self.relayout(size, None)
    }

    /// Replace the lyrics while keeping the fonts, theme, playback state and GPU resources.
    /// Build the new song with the same theme settings. Call [`Self::render`] to show it.
    pub fn set_song(&mut self, song: Song) -> Result<(), String> {
        self.relayout(self.size, Some(song))
    }

    fn relayout(&mut self, size: (u32, u32), song: Option<Song>) -> Result<(), String> {
        let default_host = Host { root: self.root, ..Default::default() };
        let host = self.source.as_ref().map_or(&default_host, |(_, host)| host);
        let resolved = self
            .source
            .as_ref()
            .filter(|_| size != self.size)
            .map(|(program, host)| host.resolve(program, (size.0 as f32, size.1 as f32)));
        if song.is_some() {
            self.typesetter.clear();
        }
        self.measured = Self::layout(
            &mut self.gpu,
            &mut self.typesetter,
            song.as_ref().unwrap_or(&self.song),
            resolved.as_ref().unwrap_or(&self.theme),
            size,
            host,
        )?;
        if let Some(song) = song {
            self.song = song;
        }
        if let Some(theme) = resolved {
            self.theme = theme;
        }
        self.scroll = Scroll::new(&self.song, &self.measured, &self.theme, host, size.1 as f32);
        self.timeline = host
            .mode
            .stage()
            .then(|| crate::stage::Timeline::new(&self.song, &self.measured, size.1 as f32, &self.theme));
        self.size = size;
        self.visible = 0..0;
        for texture in self.resident.drain(..).filter_map(|line| line?.texture) {
            self.gpu.release(texture);
        }
        let n = self.song.lines.len() + usize::from(self.measured.credits.is_some());
        self.layouts.clear();
        self.layouts.resize_with(n, || None);
        self.resident.resize_with(n, || None);
        Ok(())
    }
    pub fn geometry(&self) -> &Measured {
        &self.measured
    }
    /// Use the same device for downstream GPU processing of the output texture.
    pub fn device_queue(&self) -> Option<(&wgpu::Device, &wgpu::Queue)> {
        self.gpu.device_queue()
    }
    /// The last rendered target. Resizing or changing HDR can replace it on the next draw.
    pub fn texture(&self) -> Option<&wgpu::Texture> {
        self.gpu.output()
    }
    /// Submit a frame at the given playback time in seconds. Sample or copy the returned
    /// texture on the same queue before the next draw, which can overwrite it. No CPU readback
    /// or GPU wait is needed. Pixels are premultiplied sRGB (`Rgba8Unorm`) or extended sRGB
    /// (`Rgba16Float` in HDR). Treat the texture as read-only, since unchanged frames reuse it.
    pub fn render_texture(&mut self, seconds: f32) -> Result<&wgpu::Texture, String> {
        self.render(seconds)?;
        self.texture().ok_or_else(|| "No output texture".into())
    }

    pub fn set_playing(&mut self, playing: bool) {
        self.playing = playing;
    }
    pub fn set_hdr(&mut self, hdr: bool) -> Result<(), String> {
        self.gpu.set_hdr(hdr)?;
        self.hdr = hdr;
        Ok(())
    }
    /// Tightly packed, premultiplied RGBA8 or extended-sRGB RGBA16F in HDR mode.
    pub fn readback(&self) -> Result<Vec<u8>, String> {
        self.gpu.readback()
    }

    pub fn render(&mut self, time: f32) -> Result<(), String> {
        if !time.is_finite() {
            return Err("Invalid time".into());
        }
        for _ in 0..4 {
            if self.gpu.needs_page_reset() {
                self.resident.fill_with(|| None);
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
        let start = song.lines.get(focus).map_or(0., |l| l.start_s);
        let elapsed = ((clock - start) * 1000.).max(0.);
        let (offset, delta) = if self.timeline.is_some() {
            (0., 0.)
        } else if sync == SyncType::None {
            let down = song.lines.len() as f64 * theme.settings.passive_seconds_per_line as f64;
            let y = if theme.settings.passive_scroll_enabled {
                scroll::passive(&theme.settings, time.max(0.) as f64, down, self.scroll.view.max_scroll as f64)
            } else {
                0.
            };
            (y as f32, 0.)
        } else {
            let y = self.scroll.target(clock);
            let previous = if focus == 0 { y } else { self.scroll.target(song.lines[focus - 1].start_s) };
            (y, y - previous)
        };
        if let Some(mask) = theme.mask {
            self.gpu.set_mask_region(mask, offset, self.measured.content_height);
        }
        crate::backdrop::paint(
            &mut self.compositor.quads,
            &theme.typography.backdrop,
            [0., -offset, width, self.measured.content_height],
            1.,
        );
        let timing = |i: usize| {
            theme.line_scroll.resolve(Side::of(i, focus, delta), i.abs_diff(focus), |distance| {
                let frame = FrameInputs { time, rate: 1., viewport: (width, height), velocity: 0. };
                song.lines.get(i).map_or_else(
                    || Inputs { distance, frame, ..Default::default() },
                    |line| Inputs::for_line(line, lyric, distance, true, frame),
                )
            })
        };
        let velocity = if delta == 0. || theme.reduced_motion {
            0.
        } else {
            let (ms, ease) = timing(focus);
            let progress = |t: f32| ease.at((t / ms.max(1.) as f32).clamp(0., 1.));
            (progress(elapsed + 0.5) - progress(elapsed - 0.5)) * delta * 1000.
        };
        let frame = FrameInputs { time, rate: 1., viewport: (width, height), velocity };
        let moving = delta != 0. && !theme.reduced_motion;
        let glide = |i: usize| {
            if !moving {
                return 0.;
            }
            let (duration, ease) = timing(i);
            delta * (1. - ease.at((elapsed / duration.max(1.) as f32).clamp(0., 1.)))
        };
        let next = match &self.timeline {
            Some(timeline) => timeline.visible(lyric),
            None => self.scroll.visible(&self.measured.lines, offset, focus, moving, glide),
        };
        let credits = (self.timeline.is_none() && self.measured.credits.is_some()).then_some(song.lines.len());
        // Visit the previous window too, so lines that just left release
        // their texture in the same order as a full traversal.
        let prior = std::mem::replace(&mut self.visible, next.clone());
        let before = prior.start..prior.end.min(next.start);
        let after = prior.start.max(next.end)..prior.end;
        for i in before.chain(next).chain(after).chain(credits) {
            let credits = i == song.lines.len();
            let g = if credits { self.measured.credits.as_ref().unwrap().geometry } else { self.measured.lines[i] };
            let (y, visibility) = match &self.timeline {
                Some(timeline) => timeline.sample(i, lyric),
                None => (g.top - offset + glide(i), 1.),
            };
            if visibility <= 0.001 || y + g.height + g.font_px < 0. || y - g.font_px > height {
                if let Some(texture) = self.resident[i].take().and_then(|line| line.texture) {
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
            let until = if credits { 0. } else { scroll::sung_until(song, i) };
            let timed = !credits && sync != SyncType::None;
            let live = timed && lyric >= line.start_s && lyric < until;
            let phase = if timed && lyric + if self.playing { 2. } else { 0. } >= line.start_s && lyric < until {
                Phase::Live
            } else if timed && lyric >= until && ((lyric - until) as f64) * 1000. < paint::line_exit_ms(theme, line) {
                Phase::Exiting { since_ms: until as f64 * 1000., lyric_s: until }
            } else {
                Phase::Idle
            };
            let plain = self.timeline.is_some() || sync == SyncType::None;
            let distance = if !plain && theme.preplay_upcoming && !self.playing && time == 0. {
                i as f32 + 1.
            } else if live || plain {
                0.
            } else {
                i as f32 - focus as f32
            };
            let moment = Moment {
                empty_elapsed: (song.no_lyrics && !theme.reduced_motion && !theme.animations.empty.is_empty())
                    .then_some(time),
                frame,
                distance,
                lyric,
                now_ms: time as f64 * 1000.,
                sync,
                ring_motion: if self.playing { 1. } else { 0. },
            };
            let resolved = theme.numeric.for_line(theme, line, moment);
            let theme = resolved.as_deref().unwrap_or(theme);
            let mut d = LineDistance::new(distance, line.start_s, end, lyric);
            let effects = &theme.line_effects;
            d.inputs = Inputs::for_line(line, lyric, distance, effects.uses_cues(), frame);
            let mut look = if plain {
                crate::theme::LineLook::PLAIN
            } else if lyric < line.start_s && (phase == Phase::Live || self.playing && theme.lead_blur_timing.0 > 0.) {
                theme.lead_in(effects.at(d), line.start_s - lyric, phase == Phase::Live)
            } else {
                effects.at(d)
            };
            if self.timeline.is_some() {
                look.blur += crate::stage::HANDOFF_BLUR_PX * (1. - visibility);
            }
            let placement = Placement {
                x: g.left,
                y: 0.,
                dpr: 1.,
                opacity: visibility
                    * if credits {
                        if self.timeline.is_some() {
                            theme.credits_focused_opacity
                        } else {
                            theme.credits_opacity
                        }
                    } else {
                        look.opacity
                    },
                translation_dy: 0.,
                translation_entry: 1.,
                romanization_entry: 1.,
                hover_scale: (1., 0.),
                hover_color: None,
                held_pulse: None,
                shadow_hover: 0.,
                hide_shadow: false,
                browsing_sung: false,
                plate_progress: 1.,
                hovered: 0.,
                tint: paint::Tint::new(look.sepia, look.hue),
                saturate: look.saturate,
                brightness: look.brightness,
                hdr: self.hdr,
                rest_scale: if plain { theme.rest_scale } else { effects.scale_at(d).unwrap_or(theme.rest_scale) },
                scale_x: if plain || line.instrumental {
                    1.
                } else {
                    effects.scale_x.at(d).unwrap_or(1.).clamp(0.25, 2.)
                },
                weight: if plain || line.instrumental {
                    None
                } else {
                    effects.weight.at(d).map(|w| (w.clamp(100., 900.), 1.))
                },
                snap: false,
            };
            let Resident { texture, idle, painted } = self.resident[i].get_or_insert_with(Box::default).as_mut();
            // The first raster determines which slots have a variable weight
            // axis. Give update_exact a chance to use that information first.
            let reusable = resolved.is_none()
                && phase == Phase::Idle
                && !layout.finishing(line, lyric)
                && !credits
                && !song.no_lyrics
                && !line.instrumental
                && !line.blank
                && texture.is_some();
            if reusable && *idle == Some(placement) {
                if let Some(tex) = texture.as_ref() {
                    let end = self.compositor.quads.len();
                    self.compositor.line(end..end, true, tex.upload, y, look.blur, 1., painted.layers());
                    continue;
                }
            }
            *idle = None;
            let pose = (!credits).then(|| painted.frame(false, line, layout, phase, moment, theme));
            let changed = pose.as_ref().is_some_and(|p| p.update_exact(layout, &placement));
            if texture.is_none() {
                let pixels = self.raster.draw_line(layout, 1., &self.gpu).ok_or("Could not rasterize line")?;
                *texture = self.gpu.upload_line(pixels);
            } else if changed {
                let old = texture.take().unwrap();
                *texture = self.raster.refresh_line(layout, 1., &mut self.gpu, old);
            }
            if self.gpu.needs_page_reset() {
                return Ok(());
            }
            let texture = texture.as_ref().ok_or("Could not upload line")?;
            if let Some(pose) = pose {
                painted.paint(layout, placement, pose, false, |quads| texture.place(quads));
            } else {
                let (color, typography) = (layout.static_color, &theme.typography);
                *painted = Default::default();
                paint::paint_static(&mut painted.quads, layout, color, placement, theme.rest_scale, typography);
                texture.place(&mut painted.quads);
            }
            *idle = reusable.then_some(placement);
            let end = self.compositor.quads.len();
            let still = *idle == Some(placement);
            self.compositor.line(end..end, still, texture.upload, y, look.blur, 1., painted.layers());
        }
        self.compositor.submit(&mut self.gpu, 1., (0, 0));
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
    fn scroll_window_includes_both_tails_during_a_glide() {
        let theme = ThemeProgram::default().theme(10.);
        let lyrics: Vec<_> = (0..128)
            .map(|i| Lyric {
                words: "Cue".into(),
                start_time_ms: f64::from(i) * 1000.,
                duration_ms: 900.,
                ..Default::default()
            })
            .collect();
        let song = build_song(&lyrics, &[], &Default::default(), &theme.settings, Default::default());
        let mut measured = Typesetter::bundled().measure(480., false, &song, &theme).unwrap();
        let height = 250.;
        let scroll = Scroll::new(&song, &measured, &theme, &Default::default(), height);
        let lines = &measured.lines;
        let focus = lines.len() / 2;
        let offset = lines[focus].top;
        let glide = |i: usize| {
            if i < focus {
                offset - lines[8].top
            } else {
                offset - lines[lines.len() - 8].top
            }
        };
        let window = scroll.visible(lines, offset, focus, true, glide);
        assert!(window.contains(&8));
        assert!(window.contains(&(lines.len() - 8)));
        assert!(scroll.visible(lines, offset, focus, false, |_| 0.).len() < focus);
        measured.lines.swap(1, 2);
        let scroll = Scroll::new(&song, &measured, &theme, &Default::default(), height);
        assert_eq!(scroll.visible(&measured.lines, offset, focus, true, |_| 0.), 0..measured.lines.len());
    }

    #[test]
    #[ignore = "requires a native wgpu adapter"]
    fn idle_layers_follow_the_texture_across_seeks_and_resizes() {
        let lyrics: Vec<_> = (0..96)
            .map(|i| Lyric {
                words: format!("Line {i}"),
                start_time_ms: f64::from(i) * 4000.,
                duration_ms: 3200.,
                ..Default::default()
            })
            .collect();
        let mut theme = ThemeProgram::default().theme(10.);
        theme.weight_stages = crate::weights::Stages::Exact;
        theme.pulse.weight = 120.;
        let song = build_song(&lyrics, &[], &Default::default(), &theme.settings, Default::default());
        let mut r = pollster::block_on(Renderer::new(song, theme, Typesetter::bundled(), (375, 340), 10.)).unwrap();
        r.render(0.5).unwrap();
        assert!(r.resident.iter().flatten().all(|line| line.idle.is_none()));
        r.render(0.5).unwrap();
        let start = r.readback().unwrap();
        let idle = r.resident.iter().position(|line| line.as_ref().is_some_and(|r| r.idle.is_some())).unwrap();
        r.render(0.5).unwrap();
        assert!(r.readback().unwrap() == start);
        r.render(350.).unwrap();
        assert!(r.resident[idle].is_none());
        r.render(0.5).unwrap();
        r.render(0.5).unwrap();
        assert!(r.readback().unwrap() == start);
        r.set_hdr(true).unwrap();
        r.render(0.5).unwrap();
        assert!(r.resident[idle].as_ref().unwrap().idle.unwrap().hdr);
        r.resize((400, 300)).unwrap();
        assert!(r.resident.iter().all(Option::is_none));
    }

    #[test]
    fn stage_window_covers_overlaps_and_unfinished_exits_on_seeks() {
        let theme = ThemeProgram::default().theme(10.);
        let lyrics = [
            (1000., 3000.),
            (3100., 900.),
            (3160., 2500.),
            (3220., 2400.),
            (3280., 1300.),
            (7600., 1500.),
            (7450., 1500.),
        ]
        .map(|(start_time_ms, duration_ms)| Lyric {
            start_time_ms,
            duration_ms,
            words: "Cue".into(),
            ..Default::default()
        });
        let song = build_song(&lyrics, &[], &Default::default(), &theme.settings, Decorations::default());
        let measured = Typesetter::bundled().measure(480., true, &song, &theme).unwrap();
        let timeline = crate::stage::Timeline::new(&song, &measured, 300., &theme);
        assert!(timeline.visible(0.).is_empty());
        let mut peak = 0;
        for tick in (0..1000).rev() {
            let time = tick as f32 * 0.01;
            let visible = timeline.visible(time);
            let mut active = 0;
            for i in 0..song.lines.len() {
                if timeline.sample(i, time).1 > 0.001 {
                    assert!(visible.contains(&i), "missing cue {i} at {time}s");
                    active += 1;
                }
            }
            peak = peak.max(active);
        }
        assert!(peak > 2);
        assert!(timeline.visible(10.).start > 0);
    }

    #[test]
    #[ignore = "requires a native wgpu adapter"]
    fn empty_message_fills_both_ends_and_seeks() {
        let program: ThemeProgram = serde_json::from_str(
            r#"{
          "values":{"--blyrics-empty-animation":"fade 2s"},
          "keyframes":{"fade":[
            {"offset":"0%","values":{"opacity":"0"}},
            {"offset":"50%","values":{"opacity":"1"}},
            {"offset":"100%","values":{"opacity":"0"}}
          ]}
        }"#,
        )
        .unwrap();
        let theme = program.theme(10.);
        let song = build_song(
            &[Lyric { words: "Empty".into(), ..Default::default() }],
            &[],
            &crate::model::LyricsOptions { no_lyrics: true, ..Default::default() },
            &theme.settings,
            Decorations::default(),
        );
        let mut r = pollster::block_on(Renderer::new(song, theme, Typesetter::bundled(), (256, 192), 10.)).unwrap();
        let mut visible = |time| {
            r.render(time).unwrap();
            r.readback().unwrap().as_chunks::<4>().0.iter().any(|p| p[3] > 0)
        };
        assert!(!visible(0.));
        assert!(visible(1.));
        assert!(!visible(3.));
        assert!(visible(1.));
    }

    #[test]
    #[ignore = "requires a native wgpu adapter"]
    fn ring_timing_and_text_pulses_seek_without_history() {
        let mut horizontal = None;
        for (icon, direction) in [("ring", "inline"), ("dots", "inline"), ("dots", "up"), (r#""A""#, "inline")] {
            let mut program = ThemeProgram::default();
            for (name, value) in [
                ("instrumental-icon", icon),
                ("timing-offset", "0ms"),
                ("richsync-timing-offset", "0ms"),
                ("instrumental-idle-opacity", "0"),
                ("instrumental-enter-delay", "100ms"),
                ("instrumental-opacity-duration", "100ms"),
                ("instrumental-dot-wave", "0.4"),
                ("instrumental-dot-direction", direction),
                ("instrumental-dot-spacing", "6"),
                ("instrumental-dot-radius", "2"),
                ("instrumental-dot-feather", "0.6"),
                ("ring-delay", "1s"),
                ("ring-trim", "0.8s"),
                ("ring-arc-color", "#ffaaaa"),
                ("ring-track-color", "#aa1111"),
                ("instrumental-pulse-duration", "1.5s"),
                ("instrumental-pulse-from-opacity", "0.6"),
                ("instrumental-pulse-glow-radius", "8px"),
                ("instrumental-pulse-glow-color", "white"),
            ] {
                if icon == "ring" && name.starts_with("instrumental-pulse") {
                    continue;
                }
                program.values.insert(format!("--blyrics-{name}"), value.into());
            }
            let theme = program.theme(10.);
            let lyrics = [Lyric { start_time_ms: 1., is_instrumental: true, duration_ms: 5000., ..Default::default() }];
            let song = build_song(
                &lyrics,
                &[],
                &Default::default(),
                &theme.settings,
                Decorations { translations: false, romanizations: false },
            );
            let mut r = pollster::block_on(Renderer::new(song, theme, Typesetter::bundled(), (256, 192), 10.)).unwrap();
            let mut frame = |time| {
                r.render(time).unwrap();
                r.readback().unwrap()
            };
            assert!(frame(0.05).iter().all(|&x| x == 0));
            let start = frame(0.25);
            assert!(start.iter().any(|&x| x != 0));
            if icon == "ring" {
                assert!(start == frame(0.75));
            }
            let midway = frame(2.25);
            assert!(start != midway);
            if icon == "dots" {
                if direction == "up" {
                    assert!(horizontal.as_ref() != Some(&midway));
                } else {
                    horizontal = Some(midway);
                }
            }
            assert!(start == frame(0.25));
        }
    }

    #[test]
    #[ignore = "requires a native wgpu adapter"]
    fn host_composites_lyrics_across_song_changes() {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
        let adapter = pollster::block_on(instance.request_adapter(&Default::default())).unwrap();
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            required_limits: wgpu::Limits::downlevel_defaults(),
            ..Default::default()
        }))
        .unwrap();
        let song = |lines: &[&str]| {
            let lyrics: Vec<_> = lines
                .iter()
                .enumerate()
                .map(|(i, words)| Lyric {
                    words: (*words).into(),
                    start_time_ms: i as f64 * 2000.,
                    duration_ms: 2000.,
                    ..Default::default()
                })
                .collect();
            build_song(&lyrics, &[], &Default::default(), &Default::default(), Default::default())
        };
        let mut renderer = pollster::block_on(Renderer::with_device(
            (&device, &queue),
            song(&["First light"]),
            ThemeProgram::default(),
            Host::default(),
            Typesetter::bundled(),
            (320, 180),
            false,
        ))
        .unwrap();
        assert_eq!(renderer.device_queue(), Some((&device, &queue)));
        let frame = renderer.render_texture(0.5).unwrap().clone();
        assert_eq!(frame.format(), wgpu::TextureFormat::Rgba8Unorm);

        // A real host render pass samples the lyrics on the app's queue without mapping any pixels.
        let target = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("host compositor"),
            size: frame.size(),
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Bgra8Unorm,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        let blit = wgpu::util::TextureBlitterBuilder::new(&device, target.format())
            .blend_state(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING)
            .build();
        let mut encoder = device.create_command_encoder(&Default::default());
        blit.copy(
            &device,
            &mut encoder,
            &frame.create_view(&Default::default()),
            &target.create_view(&Default::default()),
        );
        queue.submit([encoder.finish()]);

        renderer.set_playing(false);
        renderer.set_song(song(&["A new song", "Another cue"])).unwrap();
        assert_eq!(renderer.geometry().lines.len(), 2);
        assert_eq!(renderer.render_texture(2.5).unwrap(), &frame);
        renderer.set_song(song(&["Last cue"])).unwrap();
        assert_eq!(renderer.render_texture(0.25).unwrap(), &frame);
        assert!(renderer.resize((device.limits().max_texture_dimension_2d + 1, 180)).is_err());
        renderer.resize((360, 200)).unwrap();
        assert_eq!(renderer.render_texture(0.25).unwrap().width(), 360);
        device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
    }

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
        // The same frame time and texture must show the new song, including after switching back.
        let original = renderer.song.clone();
        let replacement = [Lyric { words: "Different words".into(), duration_ms: 1500., ..Default::default() }];
        renderer
            .set_song(build_song(&replacement, &[], &Default::default(), &renderer.theme.settings, Default::default()))
            .unwrap();
        renderer.render(0.25).unwrap();
        let other = renderer.readback().unwrap();
        assert!(other != first && other.iter().any(|&b| b != 0));
        renderer.set_song(original).unwrap();
        renderer.render(0.25).unwrap();
        assert!(renderer.readback().unwrap() == first);
        renderer.theme.animate_line_scale = false;
        renderer.theme.rest_scale = 0.55;
        renderer.render(0.25).unwrap();
        let shrunk = renderer.readback().unwrap();
        let ink = |frame: &[u8]| frame.as_chunks::<4>().0.iter().map(|px| u64::from(px[3])).sum::<u64>();
        assert!(ink(&shrunk) > 0 && ink(&shrunk) < ink(&first));
        let mask =
            crate::backdrop::mask("linear-gradient(to bottom, transparent 0%, transparent 50%, transparent 100%)")
                .unwrap();
        renderer.gpu.set_fade((0., 0.), (0., 0.), Some(mask), None);
        renderer.render(0.25).unwrap();
        assert_eq!(ink(&renderer.readback().unwrap()), 0);
        let edge =
            crate::backdrop::mask("linear-gradient(to bottom, transparent 0%, transparent 50%, black 50%, black 100%)")
                .unwrap();
        renderer.gpu.set_mask_region(edge, 0., 438.);
        renderer.render(0.25).unwrap();
        assert_eq!(ink(&renderer.readback().unwrap()), 0);
        renderer.gpu.set_mask_region(edge, 219., 438.);
        renderer.render(0.25).unwrap();
        assert_eq!(ink(&renderer.readback().unwrap()), ink(&shrunk));
        renderer.gpu.set_fade((0., 0.), (0., 0.), None, None);
        renderer.resize((517, 335)).unwrap();
        renderer.render(0.5).unwrap();
        assert_eq!(renderer.readback().unwrap().len(), 517 * 335 * 4);
    }

    #[test]
    #[ignore = "requires a native wgpu adapter"]
    fn switching_mask_formats_rebuilds_resident_lines() {
        let lyrics: Vec<Lyric> =
            serde_json::from_str(r#"[{"words":"a little light","startTimeMs":0,"durationMs":2300}]"#).unwrap();
        let mut theme = ThemeProgram::default().theme(10.);
        theme.pulse.weight = 120.;
        theme.weight_stages = crate::weights::Stages::Sampled(3);
        let song = build_song(&lyrics, &[], &Default::default(), &theme.settings, Default::default());
        let mut r = pollster::block_on(Renderer::new(song, theme, Typesetter::bundled(), (341, 219), 10.)).unwrap();
        r.render(0.5).unwrap();
        let first = r.readback().unwrap();
        assert!(first.iter().any(|&b| b != 0));
        let sampled = r.gpu.page_bytes();
        assert!(sampled > 0);
        r.theme.weight_stages = crate::weights::Stages::Exact;
        r.resize((341, 220)).unwrap();
        r.render(0.5).unwrap();
        assert_eq!(r.gpu.page_bytes(), sampled / 4);
        assert!(r.readback().unwrap().iter().any(|&b| b != 0));
        r.theme.weight_stages = crate::weights::Stages::Sampled(3);
        r.resize((341, 219)).unwrap();
        r.render(0.5).unwrap();
        assert_eq!(r.gpu.page_bytes(), sampled);
        assert_eq!(r.readback().unwrap(), first);
    }

    #[test]
    #[ignore = "requires a native wgpu adapter supporting RGBA16F"]
    fn seeks_in_each_layout_and_switches_output_format() {
        use crate::program::{Host, LayoutMode::*, ThemeSource};
        let lyrics:Vec<Lyric>=serde_json::from_str(r#"[{"words":"First light","startTimeMs":0,"durationMs":2300},{"words":"Second line","startTimeMs":1700,"durationMs":2000},{"words":"Finish","startTimeMs":4000,"durationMs":1000}]"#).unwrap();
        let source:ThemeSource=serde_json::from_str(r#"{"rules":[{"conditions":["playing","synced"],"values":{"--blyrics-lyric-active-color":"color(srgb-linear 4 4 4)"}}]}"#).unwrap();
        for mode in [Scroll, Stage, Pip, PipStage] {
            let program = source.select(SyncType::Synced, true, false);
            let song = build_song(
                &lyrics,
                &[],
                &Default::default(),
                &program.settings,
                Decorations { translations: true, romanizations: true },
            );
            let host = Host { mode, ..Default::default() };
            let mut r = pollster::block_on(Renderer::from_program(
                song,
                program,
                host,
                Typesetter::bundled(),
                (375, 251),
                false,
            ))
            .unwrap();
            let mut frame = |time, hdr| {
                r.set_hdr(hdr).unwrap();
                r.render(time).unwrap();
                let data = r.readback().unwrap();
                assert_eq!(data.len(), 375 * 251 * if hdr { 8 } else { 4 });
                assert!(data.iter().any(|&b| b != 0));
                data
            };
            let first = frame(0.7, false);
            let high = frame(0.7, true);
            assert!(
                high.as_chunks::<8>().0.iter().any(|px| u16::from_le_bytes([px[0], px[1]]) > 0x3c00),
                "{mode:?} clipped HDR"
            );
            assert!(frame(1.85, true) != high);
            assert!(frame(0.7, true) == high);
            assert!(frame(0.7, false) == first);
            assert!(frame(4.1, false) != first);
        }
    }
}
