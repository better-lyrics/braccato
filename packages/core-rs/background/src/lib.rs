//! Shared frame state for the two browser graphics APIs. No dependency on the lyric
//! engine, so a standalone background can start before a lyric device exists.
use wasm_bindgen::prelude::*;

#[path = "../../src/background/blur.rs"]
mod blur;
#[path = "../../src/background/frame.rs"]
mod frame;
use frame::*;

#[wasm_bindgen]
extern "C" {
    pub type Driver;

    #[wasm_bindgen(method, structural, catch)]
    fn kernel(this: &Driver, cells: u32, size: u32, weights: &[f32]) -> Result<(), JsValue>;
}

// A draw returns all pass decisions in one word. wasm-bindgen generates
// the matching TypeScript constants for both adapters.
#[wasm_bindgen]
pub enum Pass {
    Again = 1,
    Capture = 2,
    Analyze = 4,
    MapOne = 8,
    Present = 16,
    Publish = 32,
    Reset = 64,
    Blur = 128,
    Upload = 256,
    DimOne = 512,
    Warp = 1024,
    Kernel = 2048,
    Fading = 4096,
}

impl Pass {
    fn when(self, enabled: bool) -> u32 {
        if enabled {
            self as u32
        } else {
            0
        }
    }
}

mod gl;
mod gpu;

// Source settings are already validated, clamped and flattened by the browser
// preset reader. Copy once on source changes, never look them up per frame.
impl Settings {
    fn read(obj: &JsValue) -> Self {
        let get = |name: &str| js_sys::Reflect::get(obj, &name.into()).unwrap();
        let n = |name| get(name).as_f64().unwrap();
        let period = |name| match n(name) {
            0. => 0.,
            rate => 1000. / rate,
        };
        Self {
            warp: n("warp"),
            opacity: n("opacity"),
            saturation: n("saturation"),
            dither: n("dither"),
            brightness: n("brightness"),
            hdr_dither: n("hdrDither"),
            gain: n("gain"),
            strength: n("strength"),
            grid: n("grid"),
            interval: n("interval"),
            dim_ms: n("dimMs"),
            response: n("response"),
            media_response: n("mediaResponse"),
            media_period: period("mediaRate"),
            stability: n("stability"),
            square_grid: get("squareGrid").is_truthy(),
            scene_cut: get("sceneCut").is_truthy(),
            transition: n("transition"),
            period: period("drawRate"),
            video_period: period("rate"),
            speed: n("speed"),
            beat_speed: n("beatSpeed"),
            beat_zoom: n("beatZoom"),
            attack: n("attack"),
            release: n("release"),
            passes: n("passes") as usize,
            width: n("width"),
            height: n("height"),
        }
    }

    fn configure(&self, driver: &Driver) -> Result<(), JsValue> {
        let (cells, size) = blur::dimensions(self.passes);
        driver.kernel(cells as u32, size as u32, &blur::kernel(self.passes))
    }
}

// Standalone helpers also use the same Rust routines as the two renderers.
#[wasm_bindgen]
pub struct BackgroundMotion(Motion);

#[wasm_bindgen]
impl BackgroundMotion {
    #[wasm_bindgen(constructor)]
    pub fn new() -> Self {
        Self(Motion::default())
    }
    #[wasm_bindgen(getter)]
    pub fn clock(&self) -> f64 {
        self.0.clock
    }
    #[wasm_bindgen(getter)]
    pub fn zoom(&self) -> f64 {
        self.0.zoom
    }

    #[allow(clippy::too_many_arguments)]
    pub fn advance(
        &mut self,
        speed: f64,
        beat_speed: f64,
        attack: f64,
        release: f64,
        dt: f64,
        animate: bool,
        reduced: bool,
        pace: f64,
        zoom: f64,
    ) -> f64 {
        self.0.advance(
            &Settings { speed, beat_speed, attack, release, ..Default::default() },
            dt,
            animate,
            reduced,
            Some(Beat { speed: pace, zoom }),
        )
    }
}

impl Default for BackgroundMotion {
    fn default() -> Self {
        Self::new()
    }
}

#[wasm_bindgen(js_name = blurKernel)]
pub fn kernel_data(passes: usize) -> Vec<f32> {
    blur::kernel(passes.min(40))
}

#[wasm_bindgen(js_name = blurSize)]
pub fn kernel_size(passes: usize) -> usize {
    blur::dimensions(passes.min(40)).1
}
