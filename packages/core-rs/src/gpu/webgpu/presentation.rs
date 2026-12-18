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

/// A second presentation surface for a run of small updates. Its sticky
/// CSS box matches the first canvas, with only the changing rows backed by
/// pixels. Keep the device resources across glides, but detach the canvas.
pub(super) struct Band {
    surface: wgpu::Surface<'static>,
    canvas: HtmlCanvasElement,
    pub(super) globals: Globals,
    area: Option<Rows>,
    // Quads wholly outside the strip on the frame that attached it,
    // retained only while the matching runs still cover them.
    hidden: Ends,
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
        canvas.set_class_name("brs-canvas");
        canvas.set_attribute("aria-hidden", "true").ok()?;
        Some(Self {
            surface,
            canvas,
            globals: Globals::new(&ctx.device, "moving rows"),
            area: None,
            hidden: Default::default(),
            columns: None,
        })
    }

    fn detach(&mut self) {
        if self.area.take().is_some() {
            self.canvas.remove();
        }
    }

    fn attach(&self, context: &Context, view: Viewport<'_>, area: Rows, columns: Option<Columns>) -> Option<()> {
        use crate::dom::{computed, set_style};
        // A page can style the canvas itself. Filters and transforms need
        // to operate on one image, including across the edge of the strip.
        let Viewport { source, css, fade, .. } = view;
        let style = computed(source);
        for property in ["transform", "filter", "translate", "rotate", "scale", "animation-name", "mask-image"] {
            if style.get_property_value(property).ok()? != "none" {
                return None;
            }
        }
        if style.get_property_value("opacity").ok()? != "1"
            || style.get_property_value("mix-blend-mode").ok()? != "normal"
            || !can_inset(&style)
        {
            return None;
        }
        let mut config = context.config.clone();
        let scale = css.1 / config.height as f32;
        let top = scale * area.top as f32;
        let bottom = scale * (config.height - area.bottom) as f32;
        config.height = area.bottom - area.top;
        self.canvas.style().set_css_text(&source.style().css_text());
        // The theme may paint artwork directly on the canvas (Sunset FM).
        // Draw that background exactly once, behind both sets of lyrics.
        self.canvas.style().set_property_with_priority("background", "none", "important").ok()?;
        self.canvas.style().set_property_with_priority("box-shadow", "none", "important").ok()?;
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
        self.globals.write_inset(&context.queue, (w, css.1), fade, top, config.height as f32 * scale, left);
        source.parent_node()?.insert_before(&self.canvas, source.next_sibling().as_ref()).ok()?;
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
        if let Some(band) = self.context.as_mut().and_then(|c| c.band.as_mut()) {
            band.detach();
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
        if self.context.as_ref().and_then(|c| c.band.as_ref()).is_some_and(|b| b.area.is_some()) {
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
            if self.context.as_ref().and_then(|c| c.band.as_ref()).is_some_and(|b| b.area.is_some()) {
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

type Surfaces = (Option<wgpu::SurfaceTexture>, Option<wgpu::SurfaceTexture>, Option<(Rows, Ends)>);

impl Context {
    pub(super) fn acquire_surfaces(
        &mut self,
        view: Viewport<'_>,
        canvas: &[Quad],
        regions: &[BlurInput],
        comparable: bool,
        kept: Ends,
    ) -> Option<Surfaces> {
        let (damage, matched) =
            if comparable && !canvas.is_empty() && self.pages.is_some() && self.config.format == self.sdr_format {
                let known = if self.patches.is_empty() { kept } else { Ends::default() };
                let (damage, mut matched) = Rows::changed(
                    known.middle(&self.shown),
                    known.middle(canvas),
                    self.config.height,
                    view.css.1,
                    &self.patches,
                    regions,
                    &self.blur_cache.dirty,
                );
                matched.include(known);
                (damage, matched)
            } else {
                (None, Ends::default())
            };
        let active = self.band.as_ref().and_then(|b| b.area);
        let overlay = self.moving_rows(view, damage, matched, canvas);
        let area = overlay.as_ref().and_then(|_| {
            let band = self.band.as_ref()?;
            Some((band.area?, band.hidden))
        });
        let texture = if overlay.is_none() || active.is_none() {
            let Some(texture) = acquire(&self.surface) else {
                if active.is_none() {
                    if let Some(band) = self.band.as_mut() {
                        band.detach();
                    }
                }
                self.configured = false;
                return None;
            };
            Some(texture)
        } else {
            None
        };
        Some((texture, overlay, area))
    }

    pub(super) fn present_surfaces(
        &mut self,
        texture: Option<wgpu::SurfaceTexture>,
        overlay: Option<wgpu::SurfaceTexture>,
    ) {
        if let Some(texture) = texture {
            self.queue.present(texture);
        }
        if let Some(texture) = overlay {
            self.queue.present(texture);
        } else if let Some(band) = self.band.as_mut() {
            band.detach();
        }
        self.patches.clear();
    }

    fn moving_rows(
        &mut self,
        view: Viewport<'_>,
        damage: Option<Rows>,
        matched: Ends,
        canvas: &[Quad],
    ) -> Option<wgpu::SurfaceTexture> {
        let active = self.band.as_ref().and_then(|b| b.area);
        let rows = self.candidate.next(active, damage, self.config.height)?;
        if self.band.is_none() {
            self.band = Band::new(self, view.source);
        }
        if active.is_none() {
            let hidden = rows.hidden(canvas, self.config.height, view.css.1);
            let columns = if view.step >= self.config.width {
                None
            } else {
                Columns::fit(hidden.middle(canvas), self.config.width, view.css.0, view.step)
            };
            self.band.as_ref()?.attach(self, view, rows, columns)?;
            let band = self.band.as_mut()?;
            band.area = Some(rows);
            band.hidden = hidden;
            band.columns = columns;
        } else {
            // Skip only quads already outside the band that still match,
            // counting from each end so inserted and removed glyphs work.
            let band = self.band.as_mut()?;
            if let Some(columns) = band.columns {
                if !columns.fits(matched.middle(canvas)) {
                    return None;
                }
            }
            band.hidden.retain(matched);
        }
        acquire(&self.band.as_ref()?.surface)
    }
}
