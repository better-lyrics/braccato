use super::*;

#[wasm_bindgen]
pub struct GpuBackground {
    state: State,
    previous: State,
    uniforms: [f32; 36],
    passes: Option<usize>,
}

#[wasm_bindgen]
impl GpuBackground {
    #[wasm_bindgen(constructor)]
    pub fn new(
        driver: &Driver,
        options: &JsValue,
        render: bool,
        palette: bool,
        full_map: bool,
    ) -> Result<Self, JsValue> {
        let config = Settings::read(options);
        if render {
            config.configure(driver)?;
        }
        Ok(Self {
            uniforms: [0.; 36],
            passes: render.then_some(config.passes),
            previous: State::default(),
            state: State::new(config, palette, full_map),
        })
    }

    pub fn source(&mut self, config: &JsValue, video: bool, active: bool, drawing: bool) {
        let mut c = Settings::read(config);
        c.width = self.state.config.width;
        c.height = self.state.config.height;
        self.state.config = c;
        self.state.source(video, active, drawing);
    }
    pub fn change(&mut self, config: &JsValue) {
        self.state.change(Settings::read(config));
    }
    pub fn configure(&mut self, driver: &Driver) -> Result<(), JsValue> {
        let passes = self.state.look.passes;
        Settings { passes, ..Default::default() }.configure(driver)?;
        self.passes = Some(passes);
        Ok(())
    }
    pub fn opacity(&self) -> f64 {
        self.state.look.opacity
    }
    pub fn restart(&mut self, ms: f64) {
        self.state.restart(ms);
    }
    pub fn catch_up(&mut self) {
        self.state.mark();
        if self.state.fade.amount == 1. {
            self.state.fade.start(self.state.look, self.state.config.response);
        }
    }
    // A rejected batch did not write either the history map or its analysis.
    pub fn reject(&mut self) {
        self.state = self.previous;
        self.state.mark();
        self.state.resize();
    }
    pub fn invalidate(&mut self) {
        self.state.invalidate();
    }
    pub fn mark(&mut self) {
        self.state.mark();
    }
    pub fn resize(&mut self) {
        self.state.resize();
    }
    pub fn wake(&mut self) -> bool {
        self.state.wake()
    }
    pub fn drawn(&self, now: f64) -> bool {
        self.state.drawn(now)
    }
    // The boxed instance stays at a fixed linear-memory offset until free().
    pub fn uniforms(&self) -> *const f32 {
        self.uniforms.as_ptr()
    }

    #[allow(clippy::too_many_arguments)]
    pub fn draw(
        &mut self,
        now: f64,
        still: bool,
        reduced: bool,
        beat: Option<f64>,
        zoom: Option<f64>,
        unread: bool,
        output_ready: bool,
        extended: bool,
        looping: bool,
        published: bool,
        width: f64,
        height: f64,
        cached: bool,
    ) -> u32 {
        self.previous = self.state;
        let (frame, again) = self.state.draw(
            cached,
            now,
            still,
            reduced,
            beat.map(|speed| Beat { speed, zoom: zoom.unwrap_or(speed) }),
            unread,
            output_ready,
            extended,
            looping,
            published,
            width,
            height,
        );
        let next = Pass::Again.when(again);
        let Some(f) = frame else { return next };
        self.uniforms = f.params;
        next | Pass::Kernel.when(self.passes.is_some_and(|p| p != self.state.look.passes))
            | Pass::Fading.when(self.state.fade.amount < 1.)
            | Pass::MapOne.when(f.index == 1)
            | Pass::Capture.when(f.capture)
            | Pass::Present.when(f.present)
            | Pass::Publish.when(f.publish)
            | Pass::Analyze.when(f.analyze)
            | Pass::Reset.when(f.reset)
            | Pass::Blur.when(f.blur)
    }
}
