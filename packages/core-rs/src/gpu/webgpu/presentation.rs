//! Web presentation only. The compositor and native output always use full viewport coordinates.
use super::rows::{stage_skip, Columns, Ends, Split, Step};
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

/// Whether the page shows every row of the base canvas on one row of device pixels. It does not
/// while an ancestor scales it, and Chrome could round the strip's edges apart from the base's.
fn one_to_one(source: &HtmlCanvasElement, rows: u32) -> bool {
    let dpr = crate::dom::win_of(source).device_pixel_ratio();
    (source.get_bounding_client_rect().height() * dpr).round() == rows as f64
}

/// The full canvas and the pixel grid shared by its presentation surfaces.
#[derive(Clone, Copy)]
pub(super) struct Viewport<'a> {
    pub source: &'a HtmlCanvasElement,
    pub css: (f32, f32),
    pub fade: &'a Fade,
    pub step: u32,
}

/// Some rows of the lyric image, on a canvas over the base one. Its sticky
/// CSS box matches the base canvas, with only its own rows backed by
/// pixels. Keep the device resources across glides, but detach the canvas.
pub(super) struct Strip {
    surface: wgpu::Surface<'static>,
    canvas: HtmlCanvasElement,
    pub(super) globals: Globals,
    /// The configuration the surface has: a move within the same size keeps its textures.
    config: Option<wgpu::SurfaceConfiguration>,
    columns: Option<Columns>,
    attached: bool,
}

impl Drop for Strip {
    fn drop(&mut self) {
        self.canvas.remove();
    }
}

impl Strip {
    fn new(ctx: &Context, source: &HtmlCanvasElement, class: &str) -> Option<Self> {
        use wasm_bindgen::JsCast;
        let canvas: HtmlCanvasElement = source.owner_document()?.create_element("canvas").ok()?.unchecked_into();
        let surface = ctx._instance.create_surface(wgpu::SurfaceTarget::Canvas(canvas.clone())).ok()?;
        canvas.set_attribute("aria-hidden", "true").ok()?;
        canvas.set_class_name(class);
        let globals = Globals::new(&ctx.device, "moving rows");
        Some(Self { surface, canvas, globals, config: None, columns: None, attached: false })
    }

    fn detach(&mut self) {
        if std::mem::take(&mut self.attached) {
            self.canvas.remove();
        }
    }

    fn place(
        &mut self,
        (device, queue): (&wgpu::Device, &wgpu::Queue),
        mut config: wgpu::SurfaceConfiguration,
        view: Viewport<'_>,
        after: &HtmlCanvasElement,
        area: Rows,
        columns: Option<Columns>,
    ) -> Option<()> {
        use crate::dom::set_style;
        let Viewport { source, css, fade, .. } = view;
        let scale = css.1 / config.height as f32;
        let dpr = crate::dom::win_of(source).device_pixel_ratio() as f32;
        let css_rows = |rows: u32| if rows == 0 { 0. } else { crate::scroll::device_px(rows as f32, dpr) };
        let (tall, above, below) = (css_rows(config.height), css_rows(area.top), css_rows(config.height - area.bottom));
        config.height = area.bottom - area.top;
        // A canvas that is put in anew has nothing to ease from, so a page's transition does not move it.
        self.detach();
        self.canvas.style().set_css_text(&source.style().css_text());
        // The theme may paint artwork directly on the canvas (Sunset FM).
        // Draw that background exactly once, behind the strips.
        for property in ["background", "box-shadow", "backdrop-filter", "outline"] {
            self.canvas.style().set_property_with_priority(property, "none", "important").ok()?;
        }
        set_style(&self.canvas, "box-sizing", "border-box");
        // Chrome copies numbers with six digits, which can take a row off a tall box.
        set_style(&self.canvas, "height", &format!("{tall}px"));
        set_style(&self.canvas, "margin-bottom", &format!("{}px", -tall));
        set_style(&self.canvas, "padding-top", &format!("{above}px"));
        set_style(&self.canvas, "padding-bottom", &format!("{below}px"));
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
        self.globals.write_inset(queue, (w, css.1), fade, scale * area.top as f32, config.height as f32 * scale, left);
        self.columns = columns;
        if self.config.as_ref() != Some(&config) {
            self.config = None;
            self.surface.configure(device, &config);
            // The strip must accept the same extended range as the base.
            if fade.hdr && !extended_canvas(&self.canvas) {
                return None;
            }
            self.config = Some(config);
        }
        if !self.attached {
            source.parent_node()?.insert_before(&self.canvas, after.next_sibling().as_ref()).ok()?;
            self.attached = true;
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
            context.detach_strips();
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

/// The canvases a frame presents: the base one with everything on it, or strips. The first strip
/// has the changing rows. The other two have the rows above and below it, and keep their last
/// presentation until it moves.
#[derive(Default)]
pub(super) struct Surfaces {
    pub base: Option<wgpu::SurfaceTexture>,
    pub strips: [Option<wgpu::SurfaceTexture>; 3],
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

/// A canvas put in now would not join a fade that has begun.
fn still(source: &HtmlCanvasElement) -> bool {
    use wasm_bindgen::JsCast;
    js_sys::Reflect::get(source, &"getAnimations".into())
        .ok()
        .and_then(|f| f.dyn_into::<js_sys::Function>().ok()?.call0(source).ok())
        .is_none_or(|list| js_sys::Array::from(&list).length() == 0)
}

impl Context {
    fn split(&self) -> bool {
        self.split.active()
    }

    fn detach_strips(&mut self) {
        self.split = Split::default();
        self.show_base();
    }

    /// Without the strips the base canvas shows its image again (see `.brs-strip` in style.rs).
    /// The policy keeps counting towards the next split.
    fn show_base(&mut self) {
        self.window = None;
        for strip in &mut self.strips {
            strip.detach();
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
        let fresh = !self.split.active();
        let step = self.split.next(damage, self.config.height);
        if step != Step::Whole {
            if let Some(frame) = self.acquire_strips(view, canvas, step, matched, fresh) {
                return Some(frame);
            }
            // A failed configuration or acquisition must never leave a mix
            // of new and stale strips over the complete fallback image.
            self.detach_strips();
            self.split = Split::refused();
            for strip in &mut self.strips {
                strip.config = None;
            }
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
            self.show_base();
        }
        for texture in frame.strips.into_iter().flatten() {
            self.queue.present(texture);
        }
        self.patches.clear();
    }

    fn acquire_strips(
        &mut self,
        view: Viewport<'_>,
        canvas: &[Quad],
        step: Step,
        matched: Ends,
        fresh: bool,
    ) -> Option<Surfaces> {
        let (width, height) = (self.config.width, self.config.height);
        let columns = |hidden: Ends| {
            (view.step < width).then(|| Columns::fit(hidden.middle(canvas), width, view.css.0, view.step)).flatten()
        };
        let mut frame = Surfaces::default();
        self.window = Some(match step {
            Step::Whole => return None,
            Step::Place(area) => {
                if !one_to_one(view.source, height)
                    || !still(view.source)
                    || (fresh && !can_split(&crate::dom::computed(view.source)))
                {
                    return None;
                }
                if self.strips.is_empty() {
                    let classes = ["brs-canvas brs-strip", "brs-canvas", "brs-canvas"];
                    let strips = classes.into_iter().map(|class| Strip::new(self, view.source, class));
                    self.strips = strips.collect::<Option<_>>()?;
                }
                let strip = area.hidden(canvas, height, view.css.1);
                let mut after = view.source.clone();
                for (index, rows) in area.split(height).into_iter().enumerate() {
                    let moving = index == 0;
                    let part = &mut self.strips[index];
                    let blank = |rows: Rows| rows.hidden(canvas, height, view.css.1).middle(canvas).is_empty();
                    if !moving && (rows.len() == 0 || blank(rows)) {
                        part.detach();
                        continue;
                    }
                    let columns = if moving { columns(strip) } else { None };
                    part.place((&self.device, &self.queue), self.config.clone(), view, &after, rows, columns)?;
                    frame.strips[index] = Some(acquire(&part.surface)?);
                    if moving {
                        after = part.canvas.clone();
                    }
                }
                (area, strip)
            }
            Step::Strip => {
                // A word often stays in the same rows for hundreds of frames.
                // Skip only still-matching ends, including across glyph insertions.
                let (area, last) = self.window?;
                let mut hidden = last;
                hidden.retain(matched);
                if hidden != last {
                    hidden = area.hidden(canvas, height, view.css.1);
                }
                let strip = self.strips.first_mut()?;
                if strip.columns.is_some_and(|c| !c.fits(matched.middle(canvas)) && !c.fits(hidden.middle(canvas))) {
                    // A duet can introduce text on the opposite side.
                    if !still(view.source) {
                        return None;
                    }
                    let to = columns(hidden);
                    strip.place((&self.device, &self.queue), self.config.clone(), view, view.source, area, to)?;
                }
                frame.strips[0] = Some(acquire(&strip.surface)?);
                frame.hidden = hidden;
                (area, hidden)
            }
        });
        Some(frame)
    }
}
