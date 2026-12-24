//! Web presentation only. The compositor and native output always use full viewport coordinates.
use super::rows::{stage_skip, Columns, Ends};
use super::*;

// Both cropped surfaces use padding to position their bitmap inside the
// original CSS box. Leave the box alone if the host is using that space.
fn can_inset(style: &web_sys::CssStyleDeclaration) -> bool {
    [
        "padding-top",
        "padding-bottom",
        "padding-left",
        "padding-right",
        "border-top-width",
        "border-bottom-width",
        "border-left-width",
        "border-right-width",
    ]
    .iter()
    .all(|key| style.get_property_value(key).is_ok_and(|value| value == "0px"))
        && style.get_property_value("object-fit").is_ok_and(|value| value == "fill")
}

/// The full canvas and the pixel grid shared by its presentation surfaces.
#[derive(Clone, Copy)]
pub(super) struct Viewport<'a> {
    pub source: &'a HtmlCanvasElement,
    pub css: (f32, f32),
    pub fade: &'a Fade,
    pub step: u32,
}

/// One persistent strip of the lyric image. Its sticky
/// CSS box matches the first canvas, with only its own rows backed by
/// pixels. Keep the device resources across glides, but detach the canvas.
pub(super) struct Band {
    surface: wgpu::Surface<'static>,
    canvas: HtmlCanvasElement,
    pub(super) globals: Globals,
    area: Option<Rows>,
    columns: Option<Columns>,
}

impl Drop for Band {
    fn drop(&mut self) {
        self.canvas.remove();
    }
}

impl Band {
    fn new(ctx: &Context, source: &HtmlCanvasElement) -> Option<Self> {
        use wasm_bindgen::JsCast;
        let canvas: HtmlCanvasElement = source.owner_document()?.create_element("canvas").ok()?.unchecked_into();
        let surface = ctx._instance.create_surface(wgpu::SurfaceTarget::Canvas(canvas.clone())).ok()?;
        canvas.set_attribute("aria-hidden", "true").ok()?;
        Some(Self { surface, canvas, globals: Globals::new(&ctx.device, "moving rows"), area: None, columns: None })
    }

    fn detach(&mut self) {
        if self.area.take().is_some() {
            self.canvas.remove();
        }
    }

    fn configure(&self, context: &Context, view: Viewport<'_>, area: Rows, columns: Option<Columns>) -> Option<()> {
        use crate::dom::set_style;
        let Viewport { source, css, fade, .. } = view;
        let mut config = context.config.clone();
        let scale = css.1 / config.height as f32;
        let top = scale * area.top as f32;
        let bottom = scale * (config.height - area.bottom) as f32;
        config.height = area.bottom - area.top;
        self.canvas.style().set_css_text(&source.style().css_text());
        // The theme may paint artwork directly on the canvas (Sunset FM).
        // Draw that background exactly once, behind all strips.
        for property in ["background", "box-shadow", "backdrop-filter", "outline"] {
            self.canvas.style().set_property_with_priority(property, "none", "important").ok()?;
        }
        set_style(&self.canvas, "box-sizing", "border-box");
        set_style(&self.canvas, "padding-top", &format!("{top}px"));
        set_style(&self.canvas, "padding-bottom", &format!("{bottom}px"));
        let (mut left, mut w) = (0., css.0);
        if let Some(c) = columns {
            let unit = css.0 / config.width as f32;
            left = unit * c.start as f32;
            let right = unit * (config.width - c.end) as f32;
            config.width = c.end - c.start;
            w = unit * config.width as f32;
            set_style(&self.canvas, "padding-left", &format!("{left}px"));
            set_style(&self.canvas, "padding-right", &format!("{right}px"));
        }
        self.surface.configure(&context.device, &config);
        // Each strip must accept the same extended range as the base.
        if fade.hdr && !extended_canvas(&self.canvas) {
            return None;
        }
        self.globals.write_inset(&context.queue, (w, css.1), fade, top, config.height as f32 * scale, left);
        if self.area.is_none() {
            source.parent_node()?.insert_before(&self.canvas, source.next_sibling().as_ref()).ok()?;
        }
        Some(())
    }
}

fn acquire(surface: &wgpu::Surface<'_>) -> Option<wgpu::SurfaceTexture> {
    match surface.get_current_texture() {
        wgpu::CurrentSurfaceTexture::Success(texture) | wgpu::CurrentSurfaceTexture::Suboptimal(texture) => {
            Some(texture)
        }
        _ => None,
    }
}

impl Gpu {
    pub fn reset_presentation(&mut self) {
        if let Some(context) = self.context.as_mut() {
            context.detach_bands();
        }
        self.redraw();
    }

    /// Restore the complete image before lending the canvas to the host.
    pub fn single_canvas(&mut self) -> bool {
        self.single_canvas = true;
        if self.skip != 0 {
            self.set_skip(0);
            return true;
        }
        if self.context.as_ref().is_some_and(Context::split) {
            self.redraw();
            return true;
        }
        false
    }

    pub fn resize(&mut self, stage: bool, css_width: f32, css_height: f32, dpr: f32) {
        let width = (css_width * dpr).round().max(1.0) as u32;
        let height = (css_height * dpr).round().max(1.0) as u32;
        if self.canvas.width() != width {
            self.canvas.set_width(width);
        }
        let step = Columns::step(width, css_width, dpr);
        let css = (css_width.max(1.0), css_height.max(1.0));
        if (width, height) == self.canvas_px
            && css == self.canvas_css
            && stage == self.stage
            && self.column_step == step
            && self.canvas.height() == height - self.skip
        {
            // An unchanged size can still have a new left margin.
            if self.context.as_ref().is_some_and(Context::split) {
                self.redraw();
            }
            return;
        }
        self.canvas_px = (width, height);
        self.canvas_css = css;
        self.stage = stage;
        self.column_step = step;
        self.set_skip(0);
    }

    fn set_skip(&mut self, skip: u32) {
        let height = self.canvas_px.1 - skip;
        if self.canvas.height() != height {
            self.canvas.set_height(height);
        }
        if self.skip != skip {
            self.skip = skip;
            // Keep the stage's CSS box and its bottom edge fixed while the bitmap shrinks.
            let padding = if skip == 0 { String::new() } else { format!("{}px", self.skipped_css()) };
            crate::dom::set_style(&self.canvas, "padding-top", &padding);
        }
        self.update_canvas_globals();
    }

    pub fn skipped_rows(&self) -> u32 {
        self.skip
    }

    pub(super) fn fit_stage(&mut self, canvas: &[Quad]) {
        let height = self.canvas_px.1;
        if self.stage && !self.single_canvas && !canvas.is_empty() {
            let first = canvas.iter().fold(self.canvas_css.1, |y, q| y.min(rows::span(q).0));
            let skip = stage_skip(height, self.canvas_css.1, first, self.skip);
            if skip != self.skip {
                if self.skip == 0 && !can_inset(&crate::dom::computed(&self.canvas)) {
                    self.single_canvas = true;
                    return;
                }
                self.set_skip(skip);
            }
        }
    }
}

// A split view keeps the original canvas for its CSS background and
// clears its old ink once. Undamaged strips keep their last presentation.
#[derive(Default)]
pub(super) struct Surfaces {
    pub base: Option<wgpu::SurfaceTexture>,
    pub bands: smallvec::SmallVec<[(usize, wgpu::SurfaceTexture); rows::MAX_BANDS]>,
    pub hidden: Ends,
}

fn can_split(style: &web_sys::CssStyleDeclaration) -> bool {
    // Filters and transforms must operate on a single image.
    ["transform", "filter", "translate", "rotate", "scale", "animation-name", "mask-image"]
        .iter()
        .all(|key| style.get_property_value(key).is_ok_and(|s| s == "none"))
        && style.get_property_value("opacity").is_ok_and(|s| s == "1")
        && style.get_property_value("mix-blend-mode").is_ok_and(|s| s == "normal")
        && can_inset(style)
}

impl Context {
    fn split(&self) -> bool {
        self.bands.first().is_some_and(|band| band.area.is_some())
    }

    fn detach_bands(&mut self) {
        self.window = None;
        self.candidate = Candidate::default();
        for band in &mut self.bands {
            band.detach();
        }
    }

    pub(super) fn acquire_surfaces(
        &mut self,
        view: Viewport<'_>,
        canvas: &[Quad],
        regions: &[BlurInput],
        comparable: bool,
        kept: Ends,
    ) -> Option<Surfaces> {
        let (damage, matched) = if comparable && !canvas.is_empty() && self.pages.is_some() {
            let known = if self.patches.is_empty() && !self.palette_dirty { kept } else { Ends::default() };
            let (damage, mut matched) = Rows::changed(
                known.middle(&self.shown),
                known.middle(canvas),
                (self.config.height, view.css.1),
                self.palette_dirty,
                &self.patches,
                regions,
                &self.blur_cache.dirty,
            );
            matched.include(known);
            (damage, matched)
        } else {
            (None, Ends::default())
        };
        let active = self.split();
        if self.candidate.split(active, damage, self.config.height) {
            if let Some(frame) = self.acquire_bands(view, canvas, damage?, matched, active) {
                return Some(frame);
            }
            // A failed configuration or acquisition must never leave a mix
            // of new and stale strips over the complete fallback image.
            self.detach_bands();
        }
        let base = acquire(&self.surface);
        if base.is_none() {
            self.configured = false;
            return None;
        }
        Some(Surfaces { base, ..Default::default() })
    }

    pub(super) fn present_surfaces(&mut self, frame: Surfaces) {
        if let Some(texture) = frame.base {
            self.queue.present(texture);
        }
        if frame.bands.is_empty() && self.split() {
            self.detach_bands();
        }
        for (_, texture) in frame.bands {
            self.queue.present(texture);
        }
        self.patches.clear();
    }

    fn acquire_bands(
        &mut self,
        view: Viewport<'_>,
        canvas: &[Quad],
        damage: Rows,
        matched: Ends,
        active: bool,
    ) -> Option<Surfaces> {
        let (width, height) = (self.config.width, self.config.height);
        let mut frame = Surfaces::default();
        if !active {
            let style = crate::dom::computed(view.source);
            if !can_split(&style) {
                return None;
            }
            // A transparent WebGPU layer still costs a full-screen blend.
            // Leave it in the compositor only if the host paints on it.
            let plain = style.get_property_value("background-color").is_ok_and(|s| s == "rgba(0, 0, 0, 0)")
                && ["background-image", "box-shadow", "outline-style", "backdrop-filter"]
                    .iter()
                    .all(|key| style.get_property_value(key).is_ok_and(|s| s == "none"));
            for (index, area) in Rows::partition(height).enumerate() {
                if index == self.bands.len() {
                    self.bands.push(Band::new(self, view.source)?);
                }
                let visible = area.hidden(canvas, height, view.css.1).middle(canvas);
                let columns =
                    (view.step < width).then(|| Columns::fit(visible, width, view.css.0, view.step)).flatten();
                // The last strip inserted sits directly after the base. Removing
                // it also restores the base on a failed split, resize or reset.
                self.bands[index].canvas.set_class_name(if plain && area.bottom == height {
                    "brs-canvas brs-replaces-base"
                } else {
                    "brs-canvas"
                });
                self.bands[index].configure(self, view, area, columns)?;
                self.bands[index].area = Some(area);
                self.bands[index].columns = columns;
            }
        }
        let mut range = damage;
        for index in 0..self.bands.len() {
            let band = &self.bands[index];
            let Some(area) = band.area else { break };
            if active && !area.intersects(damage) {
                continue;
            }
            if active && band.columns.is_some_and(|c| !c.fits(matched.middle(canvas))) {
                let visible = area.hidden(canvas, height, view.css.1).middle(canvas);
                if band.columns.is_some_and(|c| !c.fits(visible)) {
                    // Grow just this strip. A duet can introduce text on the opposite side.
                    let columns = Columns::fit(visible, width, view.css.0, view.step);
                    band.configure(self, view, area, columns)?;
                    self.bands[index].columns = columns;
                }
            }
            range.top = range.top.min(area.top);
            range.bottom = range.bottom.max(area.bottom);
            frame.bands.push((index, acquire(&self.bands[index].surface)?));
        }
        if !active {
            frame.base = Some(acquire(&self.surface)?);
        } else {
            // A word often stays in the same strips for hundreds of frames.
            // Skip only still-matching ends, including across glyph insertions.
            frame.hidden = match self.window {
                Some((last, mut hidden)) if last == range => {
                    hidden.retain(matched);
                    hidden
                }
                _ => range.hidden(canvas, height, view.css.1),
            };
            self.window = Some((range, frame.hidden));
        }
        Some(frame)
    }
}
