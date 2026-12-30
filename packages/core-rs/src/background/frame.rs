use super::blur;
#[derive(Clone, Copy, Default)]
pub(crate) struct Settings {
    pub(crate) opacity: f64,
    pub(crate) warp: f64,
    pub(crate) saturation: f64,
    pub(crate) dither: f64,
    pub(crate) brightness: f64,
    pub(crate) hdr_dither: f64,
    pub(crate) gain: f64,
    pub(crate) strength: f64,
    pub(crate) grid: f64,
    pub(crate) interval: f64,
    pub(crate) dim_ms: f64,
    pub(crate) response: f64,
    pub(crate) media_response: f64,
    pub(crate) media_period: f64,
    pub(crate) stability: f64,
    pub(crate) square_grid: bool,
    pub(crate) scene_cut: bool,
    pub(crate) transition: f64,
    pub(crate) period: f64,
    pub(crate) video_period: f64,
    pub(crate) speed: f64,
    pub(crate) beat_speed: f64,
    pub(crate) beat_zoom: f64,
    pub(crate) attack: f64,
    pub(crate) release: f64,
    pub(crate) passes: usize,
    pub(crate) width: f64,
    pub(crate) height: f64,
}

#[derive(Clone, Copy, Default)]
pub(crate) struct Motion {
    pub(crate) clock: f64,
    pub(crate) zoom: f64,
    pace: Option<f64>,
}

#[derive(Clone, Copy, Default)]
pub(crate) struct Beat {
    pub(crate) speed: f64,
    pub(crate) zoom: f64,
}

impl Motion {
    pub(crate) fn advance(&mut self, c: &Settings, dt: f64, animate: bool, reduced: bool, beat: Option<Beat>) -> f64 {
        let pulse = beat.filter(|_| animate).unwrap_or_default();
        let approach = |from: f64, to: f64, rate: f64| {
            let next = from + (to - from) * (1. - (1. - rate).powf(dt * 0.06));
            if (to - next).abs() < 0.002 {
                to
            } else {
                next
            }
        };
        let target = if animate { 1. } else { 0. };
        let pace =
            if reduced { 0. } else { approach(self.pace.unwrap_or(target), target, if animate { 0.05 } else { 0.03 }) };
        self.pace = Some(pace);
        let zoom = pulse.zoom.clamp(0., 1.);
        self.zoom =
            if reduced { 0. } else { approach(self.zoom, zoom, if zoom > self.zoom { c.attack } else { c.release }) };
        let speed = c.speed * pace * (1. + pulse.speed.clamp(0., 1.) * (c.beat_speed - 1.));
        self.clock += dt * speed / 1000.;
        speed
    }

    pub(crate) fn moving(&self, c: &Settings, animate: bool, speed: f64, reactive: bool) -> bool {
        ((animate && c.speed > 0. || speed > 0.) && (c.warp > 0. || c.dither > 0.))
            || (c.beat_zoom > 0. && (animate && reactive || self.zoom > 0.))
    }
}

// Keep the old look until the new source actually supplies a picture.
#[derive(Clone, Copy, Default)]
pub(crate) struct Look {
    pub(crate) warp: f64,
    pub(crate) saturation: f64,
    pub(crate) dither: f64,
    pub(crate) brightness: f64,
    pub(crate) opacity: f64,
    pub(crate) beat_zoom: f64,
    pub(crate) passes: usize,
}

impl Look {
    pub(crate) fn mix(self, c: &Settings, t: f64) -> Self {
        let mix = |a: f64, b: f64| if t == 1. { b } else { a + (b - a) * t };
        Self {
            warp: mix(self.warp, c.warp),
            saturation: mix(self.saturation, c.saturation),
            dither: mix(self.dither, c.dither),
            brightness: mix(self.brightness, c.brightness),
            opacity: mix(self.opacity, c.opacity),
            beat_zoom: mix(self.beat_zoom, c.beat_zoom),
            passes: mix(self.passes as f64, c.passes as f64).round() as usize,
        }
    }
}

#[derive(Clone, Copy, Default)]
pub(crate) struct Fade {
    before: Look,
    duration: f64,
    elapsed: Option<f64>,
    pub(crate) amount: f64,
}

impl Fade {
    #[allow(dead_code)]
    pub fn blending(&self) -> bool {
        self.duration > 0.
    }
    pub(crate) fn start(&mut self, look: Look, ms: f64) {
        let remaining = if self.amount < 1. { self.duration - self.elapsed.unwrap_or_default() } else { 0. };
        *self = Self { before: look, duration: ms.max(remaining), ..Default::default() };
    }
    #[allow(dead_code)]
    pub fn waiting(&self) -> bool {
        self.amount < 1. && self.elapsed.is_none()
    }
    pub(crate) fn advance(&mut self, dt: f64, blend: bool) {
        let time = self.elapsed.map_or(0., |t| t + dt);
        self.elapsed = Some(time);
        self.amount = if blend && self.duration > 0. { cosine(time / self.duration) } else { 1. };
    }
    pub(crate) fn look(&self, c: &Settings) -> Look {
        self.before.mix(c, self.amount)
    }
}

impl Settings {
    // Busy song changes must not skip the middle of a fade. Allow a full
    // frame interval even when the host explicitly requests a low frame rate.
    pub(crate) fn step(&self, elapsed: f64, video: bool) -> f64 {
        let period = if video { self.period.max(self.video_period) } else { self.period };
        elapsed.clamp(0., 50_f64.max(1.5 * period))
    }
}

pub(crate) fn cosine(t: f64) -> f64 {
    0.5 - 0.5 * (std::f64::consts::PI * t.clamp(0., 1.)).cos()
}

pub(crate) fn response(elapsed: f64, duration: f64) -> f64 {
    if duration == 0. {
        1.
    } else {
        1. - (-elapsed / duration).exp()
    }
}

#[test]
fn beat_easing_is_independent_of_refresh_rate() {
    let c = Settings { attack: 0.5, release: 0.12, beat_zoom: 0.1, ..Default::default() };
    let mut fast = Motion::default();
    let mut slow = Motion::default();
    for beat in [1., 0.] {
        for _ in 0..2 {
            fast.advance(&c, 1000. / 60., true, false, Some(Beat { speed: beat, zoom: beat }));
        }
        slow.advance(&c, 1000. / 30., true, false, Some(Beat { speed: beat, zoom: beat }));
        assert!((fast.zoom - slow.zoom).abs() < 1e-12);
    }
    assert!((fast.zoom - 0.75 * 0.88 * 0.88).abs() < 1e-12);
    fast.advance(&c, 16., false, true, None);
    assert_eq!(fast.zoom, 0.);
}
#[derive(Clone, Copy, Default)]
struct Schedule {
    dirty: bool,
    waited: bool,
    late: bool,
    pending: bool,
    have_map: bool,
    next_capture: f64,
    next_draw: f64,
    imported: f64,
    last_palette: f64,
    last_dim: f64,
    dim_until: f64,
}

struct Plan {
    capture: bool,
    publish: bool,
    present: bool,
    motion: bool,
}

impl Schedule {
    fn pending(&self) -> bool {
        self.dirty || self.late || self.pending || self.dim_until != 0.
    }

    #[allow(clippy::too_many_arguments)]
    fn plan(
        &mut self,
        c: &Settings,
        now: f64,
        dt: f64,
        unread: bool,
        motion: bool,
        drawing: bool,
        palette: bool,
        video: bool,
        output_ready: bool,
    ) -> Plan {
        let due = c.period == 0. || !self.have_map || now + 0.5 >= self.next_draw;
        // When refreshes are plentiful, split capture and presentation across
        // two ticks. Never defer the same capture twice.
        let wait = !self.waited && due && self.have_map && motion && dt > 0. && c.period > 1.5 * dt;
        self.waited = wait && self.dirty;
        let fresh = self.dirty && !wait && !unread;
        // A newer video frame can replace an early one. Otherwise take the
        // early frame after two periods, even if playback has since paused.
        let overdue = !unread && self.late && !self.dirty && now - self.imported >= 2. * c.period.max(c.video_period);
        let ready = now + (0.9 * dt).max(0.5) >= self.next_capture;
        let capture = (fresh || overdue) && if drawing { ready } else { palette && !video };
        let publish = palette
            && fresh
            && if video { c.media_period == 0. || now - self.last_palette >= c.media_period - 1. } else { capture };
        if video && (fresh || overdue) {
            self.late = drawing && !capture;
            self.dirty = false;
        }
        let present = drawing
            && due
            && output_ready
            && (capture || (self.have_map && (self.pending || motion || self.dim_until != 0.)));
        Plan { capture, publish, present, motion }
    }
}

#[derive(Clone, Copy, Default)]
pub(crate) struct State {
    pub(crate) config: Settings,
    schedule: Schedule,
    motion: Motion,
    pub(crate) palette: bool,
    pub(crate) full_map: bool,
    drawing: bool,
    video: bool,
    index: usize,
    turn: usize,
    last: Option<f64>,
    pub(crate) look: Look,
    pub(crate) fade: Fade,
    dimmed: bool,
    reset_light: bool,
}

pub(crate) struct Frame {
    pub(crate) capture: bool,
    pub(crate) publish: bool,
    pub(crate) present: bool,
    pub(crate) analyze: bool,
    pub(crate) reset: bool,
    pub(crate) blur: bool,
    pub(crate) index: usize,
    pub(crate) params: [f32; 36],
}

impl State {
    pub(crate) fn new(config: Settings, palette: bool, full_map: bool) -> Self {
        Self { look: Look::default().mix(&config, 1.), config, palette, full_map, ..Default::default() }
    }
    pub(crate) fn source(&mut self, video: bool, active: bool, drawing: bool) {
        self.video = video;
        self.drawing = drawing;
        self.reset(active && drawing && self.schedule.have_map);
        self.fade.start(self.look, self.config.transition);
        self.last = None;
    }
    pub(crate) fn invalidate(&mut self) {
        self.reset(false);
        self.fade = Fade::default();
    }

    #[allow(dead_code)]
    pub fn restart(&mut self, ms: f64) {
        self.reset(self.schedule.have_map);
        self.fade.start(self.look, ms);
    }
    #[allow(dead_code)]
    pub fn change(&mut self, mut c: Settings) {
        c.width = self.config.width;
        c.height = self.config.height;
        self.config = c;
        let look = self.fade.look(&c);
        if self.look.passes != look.passes {
            self.resize();
        }
        self.look = look;
        self.schedule.last_dim = f64::NEG_INFINITY;
        self.schedule.next_draw = 0.;
        self.schedule.next_capture = 0.;
        self.mark();
    }
    pub(crate) fn has_map(&self) -> bool {
        self.schedule.have_map
    }
    pub(crate) fn mark(&mut self) {
        self.schedule.dirty = true;
    }
    pub(crate) fn resize(&mut self) {
        self.schedule.pending = self.drawing && self.schedule.have_map;
        self.schedule.next_draw = 0.;
    }
    pub(crate) fn wake(&mut self) -> bool {
        self.last = None;
        self.schedule.next_draw = 0.;
        self.schedule.pending()
    }
    pub(crate) fn drawn(&self, now: f64) -> bool {
        self.last.is_some_and(|last| now <= last)
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn draw(
        &mut self,
        cached: bool,
        now: f64,
        still: bool,
        reduced: bool,
        beat: Option<Beat>,
        unread: bool,
        output_ready: bool,
        extended: bool,
        looping: bool,
        published: bool,
        width: f64,
        height: f64,
    ) -> (Option<Frame>, bool) {
        if unread && !self.has_map() {
            return (None, false);
        }
        let c = &self.config;
        let s = &mut self.schedule;
        let dt = self.last.map_or(0., |t| (now - t).clamp(0., 100.));
        self.last = Some(now);
        let animate = self.drawing && !still;
        let speed = self.motion.advance(c, dt, animate, reduced, beat);
        let motion = self.drawing && self.motion.moving(c, animate, speed, beat.is_some());
        let video = self.video;
        let Plan { capture, publish, present, motion } =
            s.plan(c, now, dt, unread, motion, self.drawing, self.palette, video, output_ready);
        if video && (s.late || publish) && !unread && self.fade.amount < 1. {
            s.dirty = true;
        }
        let pending = |s: &Schedule| if unread { s.pending || s.dim_until != 0. } else { s.pending() };
        if !capture && !publish && !present {
            return (None, pending(s) || motion);
        }
        let importing = video && (capture || publish) && !cached;
        let reset = self.reset_light;
        self.reset_light = false;
        let had_map = s.have_map;
        let mut amount = 1.;
        if capture {
            let elapsed = c.step(now - s.imported, video);
            if self.fade.amount < 1. {
                let old = self.fade.amount;
                self.fade.advance(elapsed, self.drawing && had_map);
                // WebGPU blends into the previous result, so apply only the remaining fraction.
                amount = (self.fade.amount - old) / (1. - old);
            } else if video && had_map {
                amount = response(elapsed, c.response);
            }
            s.dirty = self.fade.amount < 1.;
        }
        let look = self.fade.look(c);
        if self.drawing && look.passes != self.look.passes {
            s.pending = had_map;
        }
        self.look = look;
        let dim = self.drawing
            && capture
            && (c.strength > 0. || self.dimmed)
            && (now - s.last_dim >= c.interval - 1. || ((!video || still) && !s.dirty));
        let duration = c.dim_ms;
        if capture {
            self.index ^= 1;
            s.have_map = true;
            s.imported = now;
            let period = if video { c.period.max(c.video_period) } else { c.period };
            s.next_capture = (s.next_capture + period).max(now);
            s.pending = self.drawing;
        }
        let blend = if !video || !published { 1. } else { response(now - s.last_palette, c.media_response) };
        if publish {
            s.last_palette = now;
        }
        if dim {
            self.dimmed = c.strength > 0.;
            s.last_dim = now;
            s.dim_until = if duration > 0. { now + duration } else { 0. };
        }
        let (grid_w, grid_h) = if video && self.palette && !c.square_grid {
            if self.full_map {
                (c.width, c.height)
            } else {
                (64., 36.)
            }
        } else {
            (c.grid, c.grid)
        };
        let samples = grid_w * grid_h;
        // Paint the midpoint of the display period. Little blur or short
        // temporal memory would make single samples flicker.
        let ahead = if dt > 0. { (c.period - dt).max(0.) * speed / 2000. } else { 0. };
        let whole = looping || c.passes < 8 || amount > 0.2;
        let jitter = |n| if self.turn.is_multiple_of(n) { 0.25 } else { -0.25 };
        let b = |v: bool| if v { 1. } else { 0. };
        // Matches Params in background.wgsl, nine 16-byte lanes.
        let scale = blur::scale(look.passes);
        let params = [
            self.motion.clock + ahead,
            look.warp,
            look.saturation,
            look.dither * if extended { c.hdr_dither } else { 1. },
            amount,
            b(video),
            if extended { c.gain } else { 1. },
            b(extended),
            grid_w,
            samples,
            (samples * 0.9).floor(),
            1. / grid_w,
            1. / c.width,
            1. / c.height,
            1. / width,
            1. / height,
            now,
            duration,
            if dim { c.strength } else { -1. },
            if publish { blend } else { -1. },
            1. / grid_h,
            if video && published { c.stability } else { 0. },
            b(video && published && c.scene_cut),
            if video { 1. + 3. * b(self.palette) + 4. * b(looping) } else { -1. },
            look.brightness,
            b(whole),
            jitter(2) / c.width,
            jitter(3) / c.height,
            scale,
            0.5 * (1. - scale),
            39. / 40.,
            0.5 / 40.,
            1. + self.motion.zoom * look.beat_zoom,
            b(!had_map),
            0.,
            0.,
        ]
        .map(|x| x as f32);
        let blur = s.pending && present;
        if importing && (capture || !self.drawing) {
            self.turn = (self.turn + 1) % 4;
        }
        if present {
            s.pending = false;
            if now >= s.dim_until {
                s.dim_until = 0.;
            }
            // Preserve fractional periods but discard missed frames.
            s.next_draw = if now - s.next_draw >= c.period { now } else { s.next_draw } + c.period;
        }
        (
            Some(Frame { capture, publish, present, analyze: dim || publish, reset, blur, index: self.index, params }),
            pending(s) || motion,
        )
    }
}

impl State {
    fn reset(&mut self, have_map: bool) {
        self.schedule = Schedule {
            have_map,
            dirty: true,
            imported: f64::NEG_INFINITY,
            last_palette: f64::NEG_INFINITY,
            last_dim: f64::NEG_INFINITY,
            ..Default::default()
        };
        if !have_map {
            self.reset_light = true;
            self.dimmed = false;
        }
    }
}

#[test]
fn capture_can_run_between_presentations() {
    let config = Settings { period: 1000. / 30., ..Default::default() };
    let mut s = Schedule { dirty: true, have_map: true, ..Default::default() };
    let p = s.plan(&config, 100., 16., false, true, true, true, true, true);
    assert!(p.present && !p.capture && s.dirty);
    s.next_draw = 133.;
    let p = s.plan(&config, 116., 16., false, true, true, true, true, true);
    assert!(!p.present && p.capture && p.publish && !s.dirty);
}

#[test]
fn delayed_frame_does_not_skip_a_fade() {
    let mut fade = Fade::default();
    let c = Settings { transition: 500., ..Default::default() };
    fade.start(Look::default(), c.transition);
    assert!(fade.waiting());
    fade.advance(c.step(500., true), true);
    assert_eq!(fade.amount, 0.);
    fade.advance(c.step(500., true), true);
    assert!(fade.amount > 0. && fade.amount < 0.1);
}

#[test]
fn speed_and_zoom_are_independent_and_coast_to_rest() {
    let mut motion = Motion::default();
    let c = Settings { speed: 1., beat_speed: 4., attack: 0.5, release: 0.12, ..Default::default() };
    for _ in 0..5 {
        assert_eq!(motion.advance(&c, 16., true, false, Some(Beat { speed: 0., zoom: 1. })), 1.);
    }
    assert!(motion.zoom > 0.9);
    let mut prev = 1.;
    for _ in 0..400 {
        let next = motion.advance(&c, 16., false, false, None);
        assert!(next <= prev && prev - next < 0.05);
        prev = next;
    }
    assert_eq!((motion.zoom, prev), (0., 0.));
}
