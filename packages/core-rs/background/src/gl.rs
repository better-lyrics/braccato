use super::*;

#[wasm_bindgen]
#[derive(Default)]
pub struct GlBackground {
    config: Settings,
    motion: Motion,
    video: bool,
    have_map: bool,
    dirty: bool,
    passes: Option<usize>,
    map: usize,
    dim: usize,
    last: Option<f64>,
    measured: Option<f64>,
    imported: f64,
    uploaded: f64,
    fade: Fade,
    look: Look,
    cut: bool,
    dims: bool,
    uniforms: [f32; 12],
}

#[wasm_bindgen]
impl GlBackground {
    #[wasm_bindgen(constructor)]
    pub fn new() -> Self {
        Self::default()
    }
    pub fn wake(&mut self, dirty: bool) {
        self.last = None;
        self.dirty |= dirty;
    }
    pub fn clear(&mut self) {
        self.have_map = false;
        self.measured = None;
        self.fade = Fade::default();
    }
    pub fn source(&mut self, config: &JsValue, video: bool) {
        self.config = Settings::read(config);
        self.video = video;
        self.fade(self.config.transition);
    }
    pub fn change(&mut self, config: &JsValue) {
        self.config = Settings::read(config);
        if self.have_map && !self.cut {
            self.look = self.fade.look(&self.config);
        }
        self.dirty = true;
    }
    pub fn fade(&mut self, ms: f64) {
        self.dirty = true;
        if !self.have_map {
            self.cut = true;
            self.fade = Fade::default();
            return;
        }
        // The other texture keeps the original cover until the fade is complete.
        let waiting = self.fade.waiting();
        self.fade.start(self.look, ms);
        if !self.fade.blending() {
            self.cut = true;
            return;
        }
        if !waiting {
            self.map ^= 1;
        }
    }
    pub fn catch_up(&mut self) {
        if self.fade.amount < 1. {
            self.dirty = true;
        } else {
            self.fade(self.config.response);
        }
    }
    pub fn configure(&mut self, driver: &Driver) -> Result<(), JsValue> {
        let passes = self.look.passes;
        Settings { passes, ..Default::default() }.configure(driver)?;
        self.passes = Some(passes);
        Ok(())
    }
    pub fn opacity(&self) -> f64 {
        self.look.opacity
    }
    pub fn uniforms(&self) -> *const f32 {
        self.uniforms.as_ptr()
    }
    pub fn due(&self, now: f64, unread: bool) -> bool {
        self.dirty && !unread || self.last.is_none_or(|last| now - last + 0.5 >= self.config.period)
    }
    #[allow(clippy::too_many_arguments)]
    pub fn draw(
        &mut self,
        now: f64,
        moving: bool,
        reduced: bool,
        ready: bool,
        poll: bool,
        beat: Option<f64>,
        zoom: Option<f64>,
        unread: bool,
    ) -> u32 {
        if unread && !self.have_map {
            return 0;
        }
        let c = &self.config;
        let dt = self.last.map_or(0., |t| (now - t).clamp(0., 100.));
        self.last = Some(now);
        let speed =
            self.motion.advance(c, dt, moving, reduced, beat.map(|speed| Beat { speed, zoom: zoom.unwrap_or(speed) }));
        let fresh =
            !unread && (self.dirty || self.video && moving && ready && now - self.uploaded + 0.5 >= c.video_period);
        let dimmed = |measured: Option<f64>| {
            if c.dim_ms == 0. {
                1.
            } else {
                measured.map_or(1., |t| ((now - t) / c.dim_ms).min(1.))
            }
        };
        let mut plan = Pass::Present as u32;
        if fresh || (self.fade.amount < 1. && !self.fade.waiting()) {
            if fresh {
                self.uploaded = now;
            }
            let dt = c.step(now - self.imported, self.video);
            let amount = if !self.cut && self.fade.amount < 1. {
                self.fade.advance(dt, true);
                self.fade.amount
            } else {
                self.map ^= 1;
                self.fade.advance(dt, false);
                if self.video && !self.cut {
                    response(dt, c.response)
                } else {
                    1.
                }
            };
            self.look = self.fade.look(c);
            self.cut = false;
            self.imported = now;
            self.have_map = true;
            self.dirty = false;
            plan |= Pass::Capture as u32 | Pass::Upload.when(fresh);
            self.uniforms[8] = amount as f32;
            if self.measured.is_none_or(|t| {
                (c.strength > 0. || self.dims)
                    && (now - t >= c.interval || (!self.video || !moving) && self.fade.amount == 1.)
            }) {
                self.dim ^= 1;
                plan |= Pass::Analyze as u32;
                self.uniforms[10] = dimmed(self.measured) as f32;
                self.uniforms[11] = self.measured.is_some() as u8 as f32;
                self.measured = Some(now);
                self.dims = c.strength > 0.;
            }
        }
        // A new blur setting can apply before a new video has a frame.
        // While waiting, the old picture lives in the other map.
        let kernel_changed = self.passes != Some(self.look.passes);
        let map = if self.fade.waiting() && !self.cut { self.map ^ 1 } else { self.map };
        let l = self.look;
        self.uniforms[9] = (128 / blur::dimensions(l.passes).0) as f32;
        let dim = dimmed(self.measured);
        self.uniforms[..8].copy_from_slice(
            &[
                self.motion.clock,
                l.warp,
                l.saturation,
                l.dither,
                dim,
                l.brightness,
                blur::scale(l.passes),
                1. + self.motion.zoom * l.beat_zoom,
            ]
            .map(|v| v as f32),
        );
        let again = (self.fade.amount < 1. && !self.fade.waiting())
            || dim < 1.
            || moving && self.video && ((ready && !fresh) || poll)
            || self.motion.moving(c, moving, speed, beat.is_some());
        plan | Pass::Again.when(again)
            | Pass::MapOne.when(map == 1)
            | Pass::DimOne.when(self.dim == 1)
            | Pass::Warp.when(l.warp > 0.)
            | Pass::Kernel.when(kernel_changed)
            | Pass::Fading.when(self.fade.amount < 1.)
    }
}
