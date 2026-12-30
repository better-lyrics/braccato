//! The view: owns the element's DOM, the canvas and every piece of state, and draws a frame.
//!
//! A frame reads the clock, moves each line through its phases, lets autoscroll decide whether to
//! scroll, rasterizes any line that has come into view, and draws. When nothing is playing or
//! moving, no frames are requested at all, so an idle view costs nothing.

mod transition;

use crate::clock::Clock;
use crate::dom::{self, element, set_style};
use crate::easing::Easing;
use crate::gpu::{Gpu, LineTexture, Quad};
use crate::hold::{self, Hold, Wake, PREPARE_S};
use crate::layout::{self, LayoutDom, LineDom, LineGeometry, LineLayout, Measured, Owner};
use crate::model::{Lyric, LyricPart, LyricsOptions, SyncType};
use crate::paint::{self, Moment, Phase, Placement};
use crate::profile::{self, Profile};
use crate::raster::Rasterizer;
use crate::scroll::{self, AutoScroll, Curve, Viewport};
use crate::song::{self, Decorations, Hung, Line, Song};
use crate::stage::{self, Role};
use crate::style;
use crate::theme::{CommentSettings, Theme};
use crate::theme::{LineDistance, LineLook};
use std::ops::Range;
use wasm_bindgen::{JsCast, JsValue};
use web_sys::{Document, Element, HtmlCanvasElement, HtmlElement, HtmlMediaElement, Window};

/// How often a bound media element's time is read while none of its events says it changed.
const MEDIA_READ_MS: f64 = 100.0;

/// A player this close to where the view's clock is needs no frame to catch up with it.
const CLOCK_SLACK_S: f64 = 0.02;

/// How often the element's place in the scroll element is read again (see `host_moved`).
const HOST_RECHECK_MS: f64 = 250.0;
/// Scrolls this soon after the lines were built or measured are the page settling (a scroll position
/// clamped to new content), not a reader.
const SETTLING_SCROLL_MS: f64 = 600.0;
/// And until this many frames have started since: a scroll event waits for the next frame, which a
/// hidden or covered window may not draw for seconds.
const SETTLING_SCROLL_FRAMES: u8 = 2;
/// A user scroll stops autoscroll for this long, synced and unsynced.
const USER_SCROLL_PAUSE_MS: f64 = 25_000.0;
const USER_SCROLL_PAUSE_UNSYNCED_MS: f64 = 5_000.0;
/// Lines this many viewports away are rasterized ahead, and dropped beyond the second number.
const PREFETCH_VIEWPORTS: f32 = 1.0;
const EVICT_VIEWPORTS: f32 = 3.0;
/// Leave room for input and compositing even on a 240 Hz display.
const IDLE_SLICE_MS: f64 = 2.0;

/// How long lines take to slide to where a swap or a new decoration moved them.
const SETTLE_MS: f64 = 350.0;

/// The clocks this frame.
#[derive(Clone, Copy)]
struct Tick {
    now_ms: f64,
    /// Lyric time, and the time autoscroll goes by.
    lyric: f32,
    scroll_time: f32,
    playing: bool,
    rate: f64,
    /// The lyric time moved further than playback could have carried it.
    jumped: bool,
    moment: Moment,
}

/// Recomputed after timing or layout edits and as the two clocks cross
/// boundaries. A scroll can also invalidate just the paint range.
#[derive(Default)]
struct Windows {
    phases: Option<PhaseWindow>,
    /// See `hold::events`.
    events: Option<Vec<f32>>,
    paint: Option<PaintWindow>,
    stage_time: Range<f32>,
    stage_near: Range<usize>,
    stage_moving_until: f64,
}

/// Between timing boundaries only a few lines can be live or exiting. Keep
/// both clocks in the window, including their lookahead. Timing edits and
/// overlapping singers mean neither starts nor ends need be in order.
struct PhaseWindow {
    past_end: f32,
    next_start: f32,
    lines: Range<usize>,
}

impl Windows {
    fn phase_lines(&mut self, song: &Song, states: &[LineState], earliest: f32, latest: f32) -> Range<usize> {
        if self.phases.as_ref().is_some_and(|w| earliest < w.past_end || latest >= w.next_start) {
            self.phases = None;
        }
        let window = self.phases.get_or_insert_with(|| {
            let mut past_end = f32::NEG_INFINITY;
            let mut next_start = f32::INFINITY;
            let (mut first, mut last) = (states.len(), 0);
            for (i, (line, state)) in song.lines.iter().zip(states).enumerate() {
                if state.phase == Phase::Idle {
                    if line.start_s > latest {
                        next_start = next_start.min(line.start_s);
                        continue;
                    }
                    let end = scroll::sung_until(song, i);
                    if end <= earliest {
                        past_end = past_end.max(end);
                        continue;
                    }
                }
                first = first.min(i);
                last = i + 1;
            }
            PhaseWindow { past_end, next_start, lines: first.min(last)..last }
        });
        window.lines.clone()
    }
}

/// Where everything is and how the view is being used, which every line is drawn by.
#[derive(Clone, Copy, PartialEq)]
struct Scene {
    canvas_top: f32,
    height: f32,
    /// How many viewports of lines above the view stay resident.
    keep_above: f32,
    /// The line under the pointer.
    pointed: Option<usize>,
    browsing: bool,
    animating: bool,
    preplay: bool,
    /// The lines the distance effects count from, and how strongly they apply, if they do.
    focus: (f32, f32),
    effects: Option<f32>,
}

impl Scene {
    /// Where a line that does not glide is drawn: on whole device pixels. Its glides start and end on
    /// such places, so it is never pulled to the grid while it moves.
    fn rest(&self, line: &LineGeometry, dpr: f32) -> f32 {
        let rest = line.top - self.canvas_top;
        rest + scroll::pixel_shift(rest, dpr)
    }

    /// Whether a line drawn at `y` shows.
    fn shows(&self, line: &LineGeometry, y: f32) -> bool {
        y + line.height + line.font_px > 0. && y - line.font_px < self.height
    }

    /// Whether a line at `y` is too far from the view to stay built.
    fn distant(&self, line: &LineGeometry, y: f32) -> bool {
        y + line.height < -self.height * self.keep_above || y > self.height * (1. + EVICT_VIEWPORTS)
    }
}

/// What the last frame drew, which the next one starts from.
struct PaintWindow {
    scene: Scene,
    /// With the scroll position unchanged, only these resident lines and lines still in motion can
    /// come into view. A new glide or layout starts with a full pass.
    lines: Range<usize>,
    /// What is drawn of the lines, in order, after `before` other quads.
    rows: Vec<Row>,
    before: usize,
    hold: Option<Hold>,
}

struct Row {
    // The last placement also lets a visible line finish its motion after a song change.
    placement: Placement,
    y: f32,
    blur: f32,
    moment: Moment,
    line: usize,
    quads: usize,
    /// Whether the song moves it now.
    moving: bool,
}

/// What drawing the lines found.
struct Pass {
    /// Something moves by the wall clock.
    moving: bool,
    /// So do the lines that were just sung as they leave, until the first of them is done.
    leaving_until_ms: f64,
    /// Autoscroll moved this frame.
    committed: bool,
    /// Every line in view could be drawn.
    complete: bool,
    lines: Range<usize>,
    last_line_offset: f32,
}

impl Pass {
    /// One over `lines` that has found nothing yet.
    fn over(lines: Range<usize>) -> Self {
        Self {
            moving: false,
            leaving_until_ms: f64::INFINITY,
            committed: false,
            complete: true,
            lines,
            last_line_offset: 0.,
        }
    }

    /// Has the next pass look at line `index` as well.
    fn keep(&mut self, index: usize) {
        self.lines = self.lines.start.min(index)..self.lines.end.max(index + 1);
    }
}

/// What a line carries from frame to frame.
#[derive(Default)]
struct LineState {
    phase: Phase,
    /// Scroll glides still running on the line, added together.
    curves: Vec<Curve>,
    texture: Option<LineTexture>,
    /// Keep the old ink with its texture until we can compare it to the new measurement.
    ink: Option<LineLayout>,
    needs_ink: bool,
    /// A complex line may have used this idle period just measuring its words.
    pending_ink: Option<Box<LineLayout>>,
    /// When a decoration changes the number of timed words, paint the previous song data
    /// with the previous texture until its replacement is ready.
    previous: Option<Box<song::Line>>,
    /// Each decoration enters independently. A later romanization must not hide the translation.
    translated_ms: f64,
    romanized_ms: f64,
    translation_curves: Vec<Curve>,
    /// How far the line has eased toward the theme's hover look, 0 to 1.
    shadow_hover: Tween,
    hover_plate: Tween,
    hover: Tween,
    /// How far the line has eased to the theme's browsing opacity, 0 to 1: toward 1 while the
    /// pointer is over the lyrics or a reader scrolls, unless the line is being sung.
    browse: Tween,
    browse_scale: Tween,
    browse_blur: Tween,
    held_pulse: Option<f32>,
    /// Nothing eased when it was last looked at, with no reader near the lyrics.
    settled: bool,
    /// Whether the line is being sung, which `brs-sung` on its layout line says (its cursor).
    sung: bool,
    media_epoch: Option<u32>,
    /// What the line drew last, which it draws again as long as nothing it is drawn from has changed.
    painted: paint::Painted,
    /// What `painted` is for. `None` where it can only be drawn once.
    painted_for: Option<PaintKey>,
}

/// What a line is painted from, at `placement` with its top at 0. As long as the song does not move it
/// a line looks the same, and moving it down only moves its quads; a line that snaps to whole pixels
/// keeps its top in `placement`.
#[derive(Clone, Copy, PartialEq)]
struct PaintKey {
    epoch: u32,
    spot: (u32, u32, u32, u32),
    placement: Placement,
    /// For the animations that follow it.
    distance: f32,
    live: bool,
    /// The span of the song the line as a whole stands still in.
    gap: paint::Gap,
}

impl PaintKey {
    /// Whether the two differ at most in where and how the line is placed, which its poses don't follow.
    fn same_poses(self, other: Self) -> bool {
        self == Self { spot: self.spot, placement: self.placement, ..other }
    }
}

/// A value easing from `from` to `to` since `since_ms`.
#[derive(Clone, Copy, Debug, Default)]
struct Tween {
    from: f32,
    to: f32,
    since_ms: f64,
}

impl LineState {
    fn update_entry(&mut self, old: &song::Line, line: &song::Line, now: f64) {
        if old.translation != line.translation {
            self.translated_ms = now;
        }
        if old.romanization != line.romanization || old.rows.len() != line.rows.len() {
            self.romanized_ms = now;
        }
    }

    /// When a romanization arrives above an existing translation, slide that translation
    /// down with the following lines. Its opacity continues from the original entry.
    fn slide_translation(&mut self, next: &LineLayout, now_ms: f64, theme: &Theme) {
        let top = |ink: &LineLayout| ink.slots.iter().find(|s| s.owner == Owner::Translation).map(|s| s.rect.y);
        let (Some(old), Some(new)) = (self.ink.as_ref().and_then(top), top(next)) else { return };
        if (old - new).abs() > 0.5 {
            if theme.decoration_flow {
                self.translation_curves.push(Curve::decoration(old - new, now_ms, (old - new).abs(), 0., theme));
                return;
            }
            self.translation_curves.push(Curve {
                reveal_ratio: 0.,
                from: old - new,
                start_ms: now_ms,
                duration_ms: SETTLE_MS,
                easing: DECORATION_EASE,
            });
        }
    }

    /// How far from its box the line is drawn, by the glides running on it.
    fn glide_offset(&self, now_ms: f64) -> f32 {
        self.curves.iter().map(|curve| curve.value(now_ms)).sum()
    }
}

impl Tween {
    fn at(&self, now_ms: f64, duration_s: f32, easing: crate::easing::Easing) -> f32 {
        if self.from == self.to {
            return self.to;
        }
        let t = ((now_ms - self.since_ms) / (duration_s.max(0.001) as f64 * 1000.0)).clamp(0.0, 1.0) as f32;
        // Settled once done, as a finished CSS transition is, whatever the curve's last value.
        if t >= 1.0 {
            return self.to;
        }
        self.from + (self.to - self.from) * easing.at(t)
    }

    fn moving(&self, now_ms: f64, duration_s: f32) -> bool {
        self.from != self.to && now_ms < self.since_ms + duration_s as f64 * 1000.0
    }

    /// Heads for `to` from wherever it is now.
    fn aim(&mut self, to: f32, now_ms: f64, duration_s: f32, easing: crate::easing::Easing) {
        if self.to == to {
            return;
        }
        let from = self.at(now_ms, duration_s, easing);
        *self = Tween { from, to, since_ms: now_ms };
    }
}

/// What the lines looked like before a rebuild, so the measurement after it can keep the textures
/// of lines that did not change and slide the ones that moved.
struct Prior {
    /// The layout each line had, by its new index; `None` for a line that is new.
    layouts: Vec<Option<LineGeometry>>,
    credits: Option<LineLayout>,
    /// The scroll position the layouts were seen at.
    scroll_top: f32,
    /// Whether lines that moved slide to their new places, holding the one being followed still.
    settle: bool,
}

impl Prior {
    fn capture(measured: &Measured, scroll_top: f32) -> Self {
        Self {
            layouts: measured.lines.iter().copied().map(Some).collect(),
            credits: measured.credits.clone(),
            scroll_top,
            settle: true,
        }
    }
}

/// An element of the host's that the renderer moves along with what it draws (see `find_riders`).
struct Rider {
    element: HtmlElement,
    /// Inside the credits, rather than after the lines.
    in_credits: bool,
    /// The offset and opacity it was last given.
    last: (f32, f32),
}

impl Rider {
    fn new(element: Element, in_credits: bool) -> Rider {
        Rider { element: element.unchecked_into(), in_credits, last: (f32::NAN, f32::NAN) }
    }
}

/// Where the lines being sung are, as a range of line indices that moves smoothly from one set to
/// the next, so a theme's distance effects follow the scroll rather than jump.
#[derive(Clone, Copy, Debug)]
struct Focus {
    from: (f32, f32),
    to: (f32, f32),
    start_ms: f64,
    duration_ms: f64,
    easing: crate::easing::Easing,
}

impl Default for Focus {
    fn default() -> Self {
        Focus {
            from: (0.0, 0.0),
            to: (0.0, 0.0),
            start_ms: 0.0,
            duration_ms: 0.0,
            easing: crate::easing::Easing::Linear,
        }
    }
}

impl Focus {
    fn at(&self, now_ms: f64) -> (f32, f32) {
        // Settled once done, as the scroll it follows is.
        if !self.moving(now_ms) {
            return self.to;
        }
        let t = self.easing.at((((now_ms - self.start_ms) / self.duration_ms) as f32).clamp(0.0, 1.0));
        (self.from.0 + (self.to.0 - self.from.0) * t, self.from.1 + (self.to.1 - self.from.1) * t)
    }

    fn moving(&self, now_ms: f64) -> bool {
        self.duration_ms > 0.0 && now_ms < self.start_ms + self.duration_ms
    }
}

/// How long the distance effects take to ease out while a reader scrolls, and back.
const EFFECTS_FADE_MS: f64 = 300.0;

/// A start time a host wrote onto a built line or part (`LineData.time`), which outlives a rebuild
/// of the same lyrics.
#[derive(Clone, Copy, Debug)]
struct TimeOverride {
    line: usize,
    part: Option<usize>,
    start_s: f32,
}

/// Offsets and options a host passes with the clock.
#[derive(Clone, Copy, Debug, Default)]
pub struct TickOptions {
    pub lyric_offset_s: f64,
    pub global_offset_s: f64,
    /// Subtracted for richsync and for line-synced lyrics respectively, on top of the two above.
    pub richsync_trim_s: f64,
    pub line_trim_s: f64,
    pub rate: f64,
    pub smooth_scroll: bool,
    /// Unsynced lyrics drift down the page while the song plays.
    pub passive_scroll: bool,
}

pub enum Event {
    GpuError(String),
    BackendChanged(&'static str),
    DynamicRange(bool),
    LyricsLoaded {
        line_count: usize,
        sync: SyncType,
    },
    LineClick {
        time_s: f64,
    },
    ScrollState {
        user_scrolling: bool,
    },
    /// The box around the sung lines on the stage, in container coordinates: x, y, width, height.
    StageLayout {
        area: Option<[f32; 4]>,
    },
}

/// Only the array the host prepares can consume this work. Never install a second
/// transcript or change the active view's clock while waiting for the next song.
struct Upcoming {
    input: js_sys::Array,
    language: Option<String>,
    settings: CommentSettings,
    decorations: Decorations,
    lyrics: Vec<Lyric>,
    langs: Vec<String>,
    sync: SyncType,
    lines: Vec<Line>,
}

pub struct View {
    transition: Option<transition::Transition>,
    upcoming: Option<Upcoming>,
    layout_width: f32,
    pub host: HtmlElement,
    /// The document and window the host is in, which need not be the ones this module loaded in.
    pub doc: Document,
    pub win: Window,
    /// `performance.now()` in that window.
    pub now: dom::Now,
    pub canvas: HtmlCanvasElement,
    pub container: HtmlElement,
    pub(crate) gpu: Gpu,
    raster: Rasterizer,
    pub typesetter: layout::native::Typesetter,
    program: crate::program::ThemeProgram,
    alternate: Option<crate::program::ThemeProgram>,
    hdr_scope: bool,
    reported_range: Option<bool>,
    environment: crate::program::Host,

    lyrics: Vec<Lyric>,
    /// Decorations hung on each line by the host, by line.
    hung: Vec<Hung>,
    time_overrides: Vec<TimeOverride>,
    options: LyricsOptions,
    settings: CommentSettings,
    /// The last stylesheet `set_theme` was given.
    theme_css: Option<String>,
    track_velocity: bool,
    pub decorations: Decorations,
    theme: Theme,

    song: Option<Song>,
    dom: Option<LayoutDom>,
    measured: Option<Measured>,
    lines: Vec<LineState>,
    windows: Windows,
    /// Replaced each frame. Refresh visible textures before preparing nearby lines.
    ink_queue: Vec<(usize, bool)>,
    credits_texture: Option<LineTexture>,
    media_paint: crate::media::Media,
    /// Counts changes to what lines are painted from (the theme, the song, its layout, the pixel
    /// ratio), so what a line painted before one is not used.
    paint_epoch: u32,
    /// How far the credits have brightened, from the theme's resting look to its focused look.
    credits_focus: Tween,
    /// The colour at the opposite end of the fade from the measured text.
    credits_color_from: layout::Rgba,
    /// Scroll glides running on the credits, which move with the lines.
    credits_curves: Vec<Curve>,
    /// The host elements the renderer moves with the credits, and where it last put them.
    riders: Vec<Rider>,
    /// How far down the stage's credits their riders belong, from where the page lays them out.
    credits_text_bottom: f32,
    /// Until when scroll events are taken for the page settling rather than a reader.
    settling_until: f64,
    /// Frames still to start before they stop being taken for it.
    settling_frames: u8,
    /// Whether the view watches its scroll element for readers itself. A host that reports scrolls
    /// (`noteUserScroll`) turns this off, as the DOM renderer left it to the host.
    pub own_scroll_detection: bool,
    prior: Option<Prior>,
    /// Image-highlight addresses already asked for, loaded or not.
    /// A rebuild of the lyrics on hand queued for the next frame, and whether it slides what moved.
    pending_refresh: Option<bool>,
    /// Bumped whenever the line elements change, so a host holding them knows to read them again.
    pub generation: u32,
    /// The roles the stage last marked on its elements.
    stage_roles: Vec<Role>,

    clock: Clock,
    pub media: Option<HtmlMediaElement>,
    /// The bound media element's time, play state and rate as last read, and when. Between its
    /// events they are read only every `MEDIA_READ_MS`: the clock runs on between reports anyway.
    media_read: Option<(f64, bool, f64, f64)>,
    manual_time: f64,
    manual_playing: bool,
    ring_motion: Tween,
    /// When `manual_time` was read off the player, as `Date.now()`; negative when it was not.
    /// While playing, the time is carried forward from then.
    manual_event_ms: f64,
    pub tick_options: TickOptions,
    /// The host says nothing of the view is on the screen (another tab, an ad), so no frames.
    pub hidden: bool,
    /// Where the pointer is over the lines, in client coordinates. The line under it is found each
    /// frame (`pointed_line`): lines glide and scroll beneath a pointer that rests.
    pub(crate) keyboard_focus: Option<usize>,
    pointer: Option<(f32, f32)>,
    /// The time of the frame on the canvas, which a click is judged by.
    drawn_ms: f64,
    /// Whether any of the lines' container is on the page: false while the page hides the panel
    /// it is in (another tab of it showing, the player minimized), whatever the host says.
    pub on_page: bool,
    started: bool,
    last_lyric: f32,
    /// Another song was put up and has not been scrolled to yet: its first layout puts the scroll
    /// where it starts, at once, wherever the old song had it.
    fresh_song: bool,
    empty_since: Option<f64>,

    pub scroller: Option<Element>,
    /// The scroller's `scrollTop`, as last read. Reading it can make the browser lay the page out,
    /// so it is read again only after a scroll event, a write, or a change to the lines.
    scroll_cache: std::cell::Cell<Option<f32>>,
    autoscroll: AutoScroll,
    user_paused_until: f64,
    host_top_in_scroll: f32,
    /// When `host_top_in_scroll` was last read.
    host_checked_ms: f64,
    viewport: Viewport,
    canvas_size: (f32, f32),
    /// The height over which the sticky canvas can follow the lyrics.
    canvas_content_height: f32,
    bleed_left: f32,
    /// Seconds of playback the passive scroll has accumulated, and the frame it last advanced on.
    passive: (f64, Option<f64>),

    dpr: f32,
    /// The window's device pixel ratio may no longer be `dpr` (see `Shared::watch_pixel_ratio`).
    pub pixel_ratio_changed: bool,
    /// When the ratio was last read anyway, in case no event says it changed.
    pixel_ratio_checked_ms: f64,
    needs_build: bool,
    needs_layout: bool,
    /// ResizeObserver also reports the sizes our own layout just set.
    pub resized: bool,
    outer_sizes: [(f64, f64); 3],
    just_built: bool,
    compositor: crate::compositor::Compositor,
    pub events: Vec<Event>,
    pub stats: Stats,
    pub profile: Profile,

    /// The theme's distance effects: where the sung lines are, and how strongly the effects apply
    /// (1, easing to 0 while a reader scrolls): (from, to, since).
    focus: Option<Focus>,
    effects: (f32, f32, f64),

    /// The stage layout: only the lines being sung, at the bottom of the element.
    pub stage: bool,
    stage_motion: Vec<stage::Motion>,
    stage_area: Option<[f32; 4]>,
}

/// What a frame costs, for profiling.
#[derive(Clone, Copy, Debug, Default)]
pub struct Stats {
    pub frames: u64,
    pub layouts: u64,
    /// Exponential average of the milliseconds a frame spends in the renderer.
    pub cpu_ms: f64,
    /// The slowest frame since the stats were last read.
    pub max_cpu_ms: f64,
    pub max_idle_ms: f64,
    pub quads: usize,
    /// Lines whose texture is on the GPU, and the bytes the line pages take.
    pub resident: usize,
    pub texture_bytes: usize,
}

impl View {
    pub fn new(host: HtmlElement) -> Result<View, String> {
        let doc = dom::doc_of(&host);
        let win = dom::win_of(&host);
        install_stylesheet(&doc);
        host.class_list().add_1("brs-host").ok();
        let canvas: HtmlCanvasElement = element(&doc, "canvas", "brs-canvas").unchecked_into();
        set_style(&canvas, "height", "0px");
        let _ = canvas.set_attribute("aria-hidden", "true");
        let container = element(&doc, "div", "blyrics-container brs-layout");
        host.append_child(&canvas).map_err(|_| "append canvas")?;
        host.append_child(&container).map_err(|_| "append container")?;
        let gpu = Gpu::new(&canvas)?;
        let settings = CommentSettings::default();
        let theme = crate::program::ThemeProgram::default().theme(16.);
        Ok(View {
            host,
            raster: Rasterizer::default(),
            typesetter: layout::native::Typesetter::default(),
            program: Default::default(),
            alternate: None,
            hdr_scope: false,
            reported_range: None,
            environment: crate::program::Host { root: 16., ..Default::default() },
            doc,
            now: dom::Now::of(&win),
            win,
            canvas,
            container,
            gpu,
            transition: None,
            upcoming: None,
            layout_width: 0.,
            lyrics: Vec::new(),
            hung: Vec::new(),
            time_overrides: Vec::new(),
            options: LyricsOptions::default(),
            settings,
            theme_css: None,
            track_velocity: false,
            decorations: Decorations { translations: true, romanizations: true },
            theme,
            song: None,
            dom: None,
            measured: None,
            lines: Vec::new(),
            windows: Windows::default(),
            ink_queue: Vec::new(),
            credits_texture: None,
            media_paint: Default::default(),
            paint_epoch: 0,
            credits_focus: Tween::default(),
            credits_color_from: [0.0; 4],
            credits_curves: Vec::new(),
            riders: Vec::new(),
            credits_text_bottom: 0.0,
            settling_until: 0.0,
            settling_frames: 0,
            own_scroll_detection: true,
            prior: None,
            pending_refresh: None,
            generation: 0,
            stage_roles: Vec::new(),
            clock: Clock::default(),
            media: None,
            media_read: None,
            manual_time: 0.0,
            manual_playing: false,
            ring_motion: Tween::default(),
            manual_event_ms: -1.0,
            tick_options: TickOptions { rate: 1.0, smooth_scroll: true, ..Default::default() },
            hidden: false,
            keyboard_focus: None,
            pointer: None,
            drawn_ms: 0.0,
            on_page: true,
            started: false,
            last_lyric: 0.0,
            fresh_song: false,
            empty_since: None,
            scroller: None,
            scroll_cache: Default::default(),
            autoscroll: AutoScroll::default(),
            user_paused_until: 0.0,
            host_top_in_scroll: 0.0,
            host_checked_ms: 0.0,
            viewport: Viewport::default(),
            canvas_size: (0.0, 0.0),
            canvas_content_height: 0.0,
            bleed_left: 0.0,
            passive: (0.0, None),
            dpr: 1.0,
            pixel_ratio_changed: false,
            pixel_ratio_checked_ms: 0.0,
            needs_build: false,
            needs_layout: false,
            resized: false,
            outer_sizes: [(0.0, 0.0); 3],
            just_built: false,
            compositor: Default::default(),
            events: Vec::new(),
            stats: Stats::default(),
            profile: Profile::default(),
            focus: None,
            effects: (1.0, 1.0, 0.0),
            stage: false,
            stage_motion: Vec::new(),
            stage_area: None,
        })
    }

    // -- Inputs --------------------------------------------

    pub fn cancel_preparation(&mut self) {
        self.upcoming = None;
    }

    /// Give the current frame and its visible replacements priority. One decode or
    /// one line at a time so even a short idle deadline can be useful.
    pub fn prepare_lyrics(
        &mut self,
        input: js_sys::Array,
        language: Option<String>,
        deadline: &web_sys::IdleDeadline,
    ) -> Result<bool, JsValue> {
        if !self.on_page || self.hidden || self.layout_width <= 0. {
            return Ok(true);
        }
        if self.needs_build || self.needs_layout || self.ink_queue.last().is_some_and(|&(_, visible)| visible) {
            return Ok(false);
        }
        let start = self.now.ms();
        let next = self.upcoming.get_or_insert_with(|| Upcoming {
            input,
            language,
            settings: self.settings.clone(),
            decorations: self.decorations,
            lyrics: Vec::new(),
            langs: Vec::new(),
            sync: SyncType::None,
            lines: Vec::new(),
        });
        let count = next.input.length() as usize;
        while self.now.ms() - start < 0.75 && deadline.time_remaining() >= 1.5 {
            if next.lyrics.len() < count {
                let item = next.input.get(next.lyrics.len() as u32);
                next.lyrics.push(serde_wasm_bindgen::from_value(item)?);
            } else if next.langs.is_empty() && count > 0 {
                next.sync = crate::model::detect_sync_type(&next.lyrics, next.settings.disable_richsync);
                next.langs = song::resolve_languages(&next.lyrics, next.language.as_deref());
            } else if next.lines.len() < count {
                let i = next.lines.len();
                let line = song::build_line(
                    &next.lyrics[i],
                    &Hung::default(),
                    &next.langs[i],
                    next.sync,
                    &next.settings,
                    next.decorations,
                );
                if !self.stage {
                    self.typesetter.warm_line(self.layout_width, &line, &self.theme);
                }
                next.lines.push(line);
            } else {
                return Ok(true);
            }
        }
        Ok(false)
    }

    pub fn take_prepared(&mut self, input: &JsValue, options: &LyricsOptions) -> Option<(Vec<Lyric>, Option<Song>)> {
        let next = self.upcoming.take()?;
        if next.input.as_ref() as &JsValue != input || next.lyrics.len() != next.input.length() as usize {
            return None;
        }
        let ready = !options.no_lyrics
            && next.language == options.language
            && self.settings == next.settings
            && self.decorations == next.decorations
            && next.lines.len() == next.lyrics.len();
        let song = ready.then(|| song::finish_song(&next.lyrics, next.lines, next.sync, options, &self.settings));
        Some((next.lyrics, song))
    }

    /// A new song, built at once so its elements exist when this returns. Lyrics given with the
    /// `song_key` of the song on screen are swapped into it instead (see `swap`). Answers whether
    /// they are another song, so a caller whose last snapshot was the old song's can forget it
    /// (`reset_clock`). A time set by hand stays: `<braccato-lyrics>` sets it before its lyrics.
    pub fn set_lyrics(&mut self, lyrics: Vec<Lyric>, options: LyricsOptions, prepared: Option<Song>) -> bool {
        let same_song = options.song_key.is_some() && options.song_key == self.options.song_key;
        if same_song && self.song.is_some() && !options.no_lyrics && !self.options.no_lyrics {
            self.swap(lyrics, options);
            return false;
        }
        if self.transition.is_some() {
            self.finish_transition();
        } else if options.slide && !same_song && !options.no_lyrics {
            self.begin_transition();
        }
        if !same_song || self.options.no_lyrics != options.no_lyrics {
            self.empty_since = None;
        }
        if !same_song {
            self.last_lyric = 0.0;
            self.passive = (0.0, None);
            self.fresh_song = true;
        }
        self.hung = vec![Hung::default(); lyrics.len()];
        self.time_overrides.clear();
        self.lyrics = lyrics;
        self.options = options;
        self.autoscroll.reset();
        // The first scroll lands immediately. Its distance effects must not glide from the
        // previous song's line or fade back in from a reader's scroll there.
        self.focus = None;
        self.effects = (1.0, 1.0, 0.0);
        if self.user_paused_until > 0.0 {
            self.user_paused_until = 0.0;
            self.container.class_list().remove_1("blyrics-user-scrolling").ok();
            self.events.push(Event::ScrollState { user_scrolling: false });
        }
        self.started = false;
        self.clock.reset();
        self.build(false, prepared);
        !same_song
    }

    /// Lyrics for the song already on screen: lines the two share keep their elements, state and
    /// textures; a changed line is rebuilt in its old element and takes over its state; the line
    /// being followed, or the one a reader scrolled to, holds still while the rest slide to where
    /// they now are. A reader who scrolled away stays scrolled away.
    fn swap(&mut self, lyrics: Vec<Lyric>, options: LyricsOptions) {
        // A host can select a different theme for the incoming sync type just before
        // setLyrics. Consume it here: a second build on the next frame would discard
        // the rows we hand back and the scroll anchor we just measured.
        if self.needs_build {
            if self.alternate.is_some() {
                self.select_display();
            }
            self.read_theme();
            self.needs_build = false;
            if let Some(credits) = self.dom.as_ref().and_then(|dom| dom.credits.as_ref()) {
                if let Ok(Some(label)) = credits.query_selector(".blyrics-credits__text > .brs-plain") {
                    label.set_text_content(Some(&format!("{} ", self.theme.typography.credits_label)));
                }
            }
        }
        // Matched as given, without what the host hung on them: a translation is not part of what
        // makes two lines the same line.
        let bare = |lyrics: &[Lyric], options: &LyricsOptions| {
            song::build_song(lyrics, &[], options, &self.settings, self.decorations).lines
        };
        let origins = song::match_lines(&bare(&self.lyrics, &self.options), &bare(&lyrics, &options));
        self.hung = song::carry_hung(&self.lyrics, &self.hung, &lyrics, &origins);
        self.time_overrides.clear();
        self.lyrics = lyrics;
        self.options = options;
        let song = self.build_song();
        self.apply_song(song, &origins, true);
        self.layout(false);
    }

    /// Update the DOM and the corresponding part indices together. If the next update
    /// arrives before the last one has painted, keep the data of the line still on screen.
    fn replace_row(&mut self, index: usize, line: song::Line) {
        let (Some(song), Some(dom)) = (&mut self.song, &mut self.dom) else { return };
        self.windows = Windows::default();
        let old = std::mem::replace(&mut song.lines[index], line);
        let line = &song.lines[index];
        layout::refresh_line(&self.doc, &mut dom.lines[index], &old, line, &self.theme);
        let state = &mut self.lines[index];
        state.needs_ink = true;
        state.pending_ink = None;
        if state.texture.is_some() {
            state.previous.get_or_insert_with(|| Box::new(old));
        } else {
            state.update_entry(&old, line, self.now.ms());
        }
        self.generation = self.generation.wrapping_add(1);
    }

    /// A refresh never changes the line order. Rebuild just the changed decorations.
    fn refresh(&mut self, settle: bool) {
        self.paint_epoch = self.paint_epoch.wrapping_add(1);
        if self.song.is_none() {
            return;
        }
        let mut song = self.build_song();
        self.apply_time_overrides(&mut song);
        self.relayout(settle);
        for (i, line) in song.lines.into_iter().enumerate() {
            let old = &self.song.as_ref().unwrap().lines[i];
            if old == &line {
                continue;
            }
            self.replace_row(i, line);
        }
    }

    /// Puts `song` on screen in place of the one there, given where each new line came from.
    fn apply_song(&mut self, song: Song, origins: &[Option<usize>], settle: bool) {
        self.settle_scrolls();
        let now = self.now.ms();
        let (Some(old_song), Some(old_dom)) = (self.song.take(), self.dom.take()) else { return };
        let scroll_top = self.scroll_top();
        let old_measured = self.measured.take();
        let mut old_states: Vec<Option<LineState>> = std::mem::take(&mut self.lines).into_iter().map(Some).collect();
        let mut old_lines: Vec<Option<LineDom>> = old_dom.lines.into_iter().map(Some).collect();
        for line in old_lines.iter().flatten() {
            line.element.remove();
        }
        let container = old_dom.container;
        let first_foreign = {
            let mut node = container.first_child();
            while let Some(n) = &node {
                if old_dom.credits.as_ref().is_some_and(|c| c.is_same_node(Some(n))) {
                    node = n.next_sibling();
                } else {
                    break;
                }
            }
            node
        };

        let mut lines = Vec::with_capacity(song.lines.len());
        let mut states = Vec::with_capacity(song.lines.len());
        let mut prior = Vec::with_capacity(song.lines.len());
        for (index, (line, origin)) in song.lines.iter().zip(origins).enumerate() {
            let old = origin.and_then(|o| Some((o, old_lines.get_mut(o)?.take()?, old_states.get_mut(o)?.take()?)));
            let (line_dom, state, layout) = match old {
                Some((o, line_dom, mut state)) => {
                    let before = &old_song.lines[o];
                    let line_dom = if before == line {
                        line_dom
                    } else {
                        if state.texture.is_some() {
                            state.previous.get_or_insert_with(|| Box::new(before.clone()));
                        } else {
                            state.update_entry(before, line, now);
                        }
                        layout::fill_line(&self.doc, line_dom.element, line, index, &self.theme)
                    };
                    dom::set_attr(&line_dom.element, "data-line-number", &index.to_string());
                    (line_dom, state, old_measured.as_ref().and_then(|m| m.lines.get(o).copied()))
                }
                None => {
                    let fresh = layout::fill_line(&self.doc, element(&self.doc, "div", ""), line, index, &self.theme);
                    (fresh, LineState { translated_ms: now, romanized_ms: now, ..Default::default() }, None)
                }
            };
            let _ = container.insert_before(&line_dom.element, first_foreign.as_ref());
            lines.push(line_dom);
            states.push(state);
            prior.push(layout);
        }
        for state in old_states.into_iter().flatten() {
            if let Some(texture) = state.texture {
                self.gpu.release(texture);
            }
        }

        let same_credits = old_song.credits == song.credits;
        let credits = if same_credits {
            old_dom.credits
        } else {
            if let Some(old) = &old_dom.credits {
                old.remove();
            }
            if let Some(texture) = self.credits_texture.take() {
                self.gpu.release(texture);
            }
            layout::build_credits(&self.doc, &self.theme.typography.credits_label, &song)
        };
        if let Some(credits) = &credits {
            let _ = container.insert_before(credits, first_foreign.as_ref());
        }

        self.autoscroll.remap(|old| origins.iter().position(|o| *o == Some(old)));
        if !self.stage_motion.is_empty() {
            let mut motions: Vec<stage::Motion> = origins
                .iter()
                .map(|o| {
                    o.and_then(|o| self.stage_motion.get(o).copied()).unwrap_or(stage::Motion::at_rest(0.0, false))
                })
                .collect();
            if let Some(credits_motion) = self.stage_motion.last().copied().filter(|_| song.credits.is_some()) {
                motions.push(credits_motion);
            }
            self.stage_motion = motions;
            self.stage_roles.clear();
        }
        layout::mark_container(&container, &song);
        let dom_ = LayoutDom::new(container, lines, credits);
        self.mark_layout(&song, &dom_);
        self.prior = Some(Prior {
            layouts: prior,
            credits: old_measured.and_then(|m| m.credits).filter(|_| same_credits),
            scroll_top,
            settle,
        });
        self.windows = Windows::default();
        self.lines = states;
        self.song = Some(song);
        self.dom = Some(dom_);
        self.generation = self.generation.wrapping_add(1);
        self.needs_layout = true;
        self.just_built = true;
    }

    fn apply_time_overrides(&self, song: &mut Song) {
        for o in &self.time_overrides {
            let Some(line) = song.lines.get_mut(o.line) else { continue };
            match o.part {
                None => line.start_s = o.start_s,
                Some(part) => {
                    if let Some(part) = line.parts.get_mut(part) {
                        part.start_s = o.start_s;
                    }
                }
            }
        }
    }

    // -- What a host can do to the song on screen --------------------------------------------

    /// Hangs a translation on line `index`, or takes it off with `None`. Applied on the next frame,
    /// with every other decoration hung before it, sliding the lines it moves.
    pub fn hang_translation(&mut self, index: usize, translation: Option<(String, String)>) -> bool {
        let Some(hung) = self.hung.get_mut(index) else { return false };
        let had = hung.translation.is_some();
        if hung.translation != translation {
            hung.translation = translation;
            self.pending_refresh = Some(true);
        }
        had
    }

    /// Hangs a romanization on line `index`, timed if `parts` is given, or takes it off with `None`.
    pub fn hang_romanization(&mut self, index: usize, romanization: Option<(String, Option<Vec<LyricPart>>)>) -> bool {
        let Some(hung) = self.hung.get_mut(index) else { return false };
        let had = hung.romanization.is_some();
        if hung.romanization != romanization {
            hung.romanization = romanization;
            self.pending_refresh = Some(true);
        }
        had
    }

    /// A late-detected language for the lyrics, which only changes the lines it applies to.
    pub fn set_language(&mut self, language: Option<String>) {
        if self.options.language != language {
            self.options.language = language;
            self.pending_refresh = Some(self.pending_refresh.unwrap_or(false));
        }
    }

    /// Moves line `index`'s start, or with `part` one of its parts', in seconds.
    pub fn set_start(&mut self, index: usize, part: Option<usize>, start_s: f32) {
        let Some(line) = self.song.as_mut().and_then(|s| s.lines.get_mut(index)) else { return };
        match part {
            None => line.start_s = start_s,
            Some(p) => match line.parts.get_mut(p) {
                Some(part) => part.start_s = start_s,
                None => return,
            },
        }
        // Until a new one is ready, a line is drawn from the layout it has, and its old words.
        let state = &mut self.lines[index];
        let resolved = self.theme.numeric.for_layout(&self.theme, line);
        let drawn = state.ink.as_mut().filter(|_| state.previous.is_none());
        for ink in drawn.into_iter().chain(state.pending_ink.as_deref_mut()) {
            // Out of view it may still have that of words since replaced.
            if ink.parts.len() == line.parts.len() {
                ink.retime(line, resolved.as_deref().unwrap_or(&self.theme));
            }
        }
        state.painted_for = None;
        self.time_overrides.retain(|o| (o.line, o.part) != (index, part));
        self.windows = Windows::default();
        self.time_overrides.push(TimeOverride { line: index, part, start_s });
    }

    /// How far ahead of the player word-synced and line-synced lines light, in seconds: the theme's
    /// `--blyrics-richsync-timing-offset` and `--blyrics-timing-offset`, or their defaults, before
    /// any trim.
    pub fn timing_offsets(&self) -> (f32, f32) {
        (self.theme.richsync_offset_s, self.theme.line_offset_s)
    }

    /// Line `index`'s start and duration, or with `part` one of its parts', in seconds.
    pub fn timing(&self, index: usize, part: Option<usize>) -> Option<(f32, f32)> {
        let line = self.song.as_ref()?.lines.get(index)?;
        match part {
            None => Some((line.start_s, line.duration_s)),
            Some(p) => line.parts.get(p).map(|p| (p.start_s, p.duration_s)),
        }
    }

    pub fn line_elements(&self) -> impl Iterator<Item = (&HtmlElement, &Line)> {
        self.dom
            .iter()
            .flat_map(|d| &d.lines)
            .zip(self.song.iter().flat_map(|song| &song.lines))
            .map(|(shell, line)| (&shell.element, line))
    }

    pub fn line_index(&self, element: &Element) -> Option<usize> {
        self.dom.as_ref()?.line_index(element)
    }

    pub fn has_song(&self) -> bool {
        self.song.is_some()
    }

    pub fn sync_type(&self) -> Option<SyncType> {
        self.song.as_ref().map(|s| s.sync)
    }

    /// Takes the lines off the screen, keeping the container and what the host put in it. Answers
    /// whether there were any.
    pub fn clear_on_screen(&mut self) -> bool {
        self.settle_scrolls();
        let had = self.dom.as_ref().is_some_and(|d| !d.lines.is_empty() || d.credits.is_some());
        if let Some(dom_) = self.dom.take() {
            for line in &dom_.lines {
                line.element.remove();
            }
            if let Some(credits) = &dom_.credits {
                credits.remove();
            }
        }
        self.drop_song();
        had
    }

    /// Drops the song and the container, which `set_lyrics` builds again.
    pub fn clear(&mut self) {
        self.dom = None;
        self.drop_song();
        while let Some(child) = self.container.first_child() {
            let _ = self.container.remove_child(&child);
        }
        self.container.remove();
    }

    fn drop_song(&mut self) {
        self.finish_transition();
        self.typesetter.clear();
        self.release_textures();
        self.song = None;
        self.measured = None;
        self.prior = None;
        self.lines.clear();
        self.lyrics.clear();
        self.hung.clear();
        self.time_overrides.clear();
        self.riders.clear();
        self.stage_motion.clear();
        self.stage_roles.clear();
        self.options.song_key = None;
        self.generation = self.generation.wrapping_add(1);
        self.gpu.draw(&[], &[], &[], (0, 0), false);
    }

    /// Moves the view into `host`: the canvas and the container go with it.
    pub fn set_host(&mut self, host: HtmlElement) {
        if !self.host.is_same_node(Some(&host)) {
            self.host.class_list().remove_2("brs-host", "brs-stage").ok();
            host.class_list().add_1("brs-host").ok();
            host.class_list().toggle_with_force("brs-stage", self.stage).ok();
            self.host = host;
        }
        if !self.host.is_same_node(self.canvas.parent_node().as_ref()) {
            self.gpu.reset_presentation();
            let _ = self.host.append_child(&self.canvas);
        }
        if !self.host.is_same_node(self.container.parent_node().as_ref()) {
            let _ = self.host.append_child(&self.container);
        }
        self.needs_layout = true;
    }

    pub fn set_theme(&mut self, css: &str) {
        self.set_program(
            css,
            crate::program::ThemeProgram::from_stylesheet(css),
            crate::program::Host { root: 16., ..Default::default() },
            None,
        );
    }
    pub fn set_program(
        &mut self,
        css: &str,
        program: crate::program::ThemeProgram,
        environment: crate::program::Host,
        alternate: Option<crate::program::ThemeProgram>,
    ) {
        if alternate.is_none() {
            self.reported_range = None;
        }
        self.alternate = alternate;
        self.hdr_scope = false;
        let key = "--blyrics-empty-animation";
        if self.program.values.get(key) != program.values.get(key) {
            self.empty_since = None;
        }
        self.track_velocity = program.values.values().any(|v| v.contains("scroll.velocity"));
        if self.theme_css.as_deref() != Some(css) {
            self.theme_css = Some(css.to_string());
            let doc = self.doc.clone();
            let style_el = doc.get_element_by_id("blyrics-custom-style").unwrap_or_else(|| {
                let el = element(&doc, "style", "");
                el.set_id("blyrics-custom-style");
                if let Some(head) = doc.head() {
                    let _ = head.append_child(&el);
                }
                el.into()
            });
            style_el.set_text_content(Some(css));
        }
        self.settings = program.settings.clone();
        self.environment = environment;
        self.program = program;
        self.needs_build = true;
    }

    pub fn font_property(&self, key: &str) -> String {
        crate::program::resolve(&self.program.values, key)
    }

    pub fn set_time(&mut self, seconds: f64, playing: bool) {
        self.manual_time = seconds;
        self.manual_playing = playing;
        self.manual_event_ms = -1.0;
    }

    /// A player snapshot: the time it showed, whether it was playing, and when it was read, as
    /// `Date.now()`, so frames between snapshots carry it forward. Returns whether it can change what
    /// is drawn: a host ticks many times a second, and each frame asked for redraws the whole view.
    pub fn set_snapshot(&mut self, seconds: f64, playing: bool, event_ms: f64) -> bool {
        let flipped = playing != self.manual_playing;
        let wall_ms =
            (self.manual_playing && self.manual_event_ms >= 0. || playing && event_ms >= 0.).then(js_sys::Date::now);
        let expected = self.manual_now(wall_ms);
        self.manual_time = seconds;
        self.manual_playing = playing;
        self.manual_event_ms = event_ms;
        let time = self.manual_now(wall_ms);
        let moved = (time - expected).abs();
        let Some(song) = &self.song else { return false };
        if self.stage && !(playing && song.sync != SyncType::None) {
            return true;
        }
        if song.no_lyrics {
            // The message is drawn the same at any time.
            return false;
        }
        if song.sync == SyncType::None {
            // Only the passive drift follows the player, and only whether it plays.
            return flipped;
        }
        // Playing, the frames run on their own, and come when the last one said they would have to: a
        // snapshot is news only where it disagrees with that, or if it adds up to that with the ones
        // before it. Paused, only a move shows.
        if playing {
            let lag = || self.clock.lag_at(time, self.tick_options.rate, self.now.ms()).abs();
            flipped || moved > CLOCK_SLACK_S || self.on_page && !self.hidden && lag() > CLOCK_SLACK_S
        } else {
            flipped || moved > 0.
        }
    }

    /// The time of the player a host reports, carried on from the last report.
    fn manual_now(&self, wall_ms: Option<f64>) -> f64 {
        if !self.manual_playing || self.manual_event_ms < 0. {
            return self.manual_time;
        }
        let elapsed = (wall_ms.unwrap_or_else(js_sys::Date::now) - self.manual_event_ms) / 1000.;
        self.manual_time + elapsed.max(0.) * self.tick_options.rate.max(0.)
    }

    /// Forgets the player's time, as a new song should, as 1.x's `resetPlaybackClock` did. Returns
    /// whether it was playing, and so whether that shows.
    pub fn reset_clock(&mut self) -> bool {
        self.clock.reset();
        self.manual_time = 0.0;
        self.manual_event_ms = -1.0;
        std::mem::take(&mut self.manual_playing)
    }

    pub fn set_profiling(&mut self, on: bool) -> bool {
        self.profile.set(if on { self.win.performance() } else { None });
        self.gpu.set_profiling(on)
    }

    /// The frames profiled since the last call, and the GPU times of those timed.
    pub fn take_profile(&mut self) -> (Vec<f32>, Vec<f32>) {
        (self.profile.take(), self.gpu.take_gpu_samples())
    }

    pub fn gpu_ms(&self) -> Option<f64> {
        self.gpu.gpu_ms()
    }

    pub fn invalidate_layout(&mut self) {
        self.needs_layout = true;
    }

    /// The page showed or hid the lines' container. Shown again, the lines are measured and the
    /// scroll set from scratch, since anything may have changed meanwhile.
    pub fn set_on_page(&mut self, on_page: bool) {
        if on_page && !self.on_page {
            self.needs_layout = true;
            self.autoscroll.force = true;
        }
        self.on_page = on_page;
        if !on_page {
            self.keyboard_focus = None;
            self.pointer = None;
        }
    }

    /// The song from the lyrics on hand, with the theme's no-lyrics message and icon in place of
    /// the host's message.
    fn build_song(&self) -> Song {
        let message = self.theme.no_lyrics_text.as_ref().filter(|_| self.options.no_lyrics);
        let replaced: Vec<Lyric>;
        let lyrics = match message {
            Some(text) => {
                replaced = self
                    .lyrics
                    .iter()
                    .take(1)
                    .map(|l| Lyric { words: text.clone(), parts: None, ..l.clone() })
                    .collect();
                &replaced
            }
            None => &self.lyrics,
        };
        let mut song = song::build_song(lyrics, &self.hung, &self.options, &self.settings, self.decorations);
        if song.no_lyrics {
            if let Some(first) = song.lines.first_mut() {
                first.icon = self.theme.no_lyrics_icon.clone();
            }
        }
        song
    }

    fn high_range(&self) -> bool {
        self.win.match_media("(dynamic-range: high)").ok().flatten().is_some_and(|m| m.matches())
    }

    fn select_display(&mut self) {
        let high = self.high_range();
        if high {
            self.gpu.set_hdr(true);
        }
        let hdr = high && self.gpu.hdr();
        if self.reported_range != Some(hdr) {
            self.events.push(Event::DynamicRange(hdr));
            self.reported_range = Some(hdr);
        }
        if hdr != self.hdr_scope {
            std::mem::swap(&mut self.program, self.alternate.as_mut().unwrap());
            self.hdr_scope = hdr;
            self.settings = self.program.settings.clone();
            self.track_velocity = self.program.values.values().any(|v| v.contains("scroll.velocity"));
            self.needs_build = true;
        }
    }

    fn read_theme(&mut self) {
        self.paint_epoch = self.paint_epoch.wrapping_add(1);
        use crate::program::LayoutMode;
        let mut env = self.environment.clone();
        env.mode = match (matches!(env.mode, LayoutMode::Pip | LayoutMode::PipStage), self.stage) {
            (true, true) => LayoutMode::PipStage,
            (true, false) => LayoutMode::Pip,
            (false, true) => LayoutMode::Stage,
            _ => LayoutMode::Scroll,
        };
        self.environment.mode = env.mode;
        if env.page_width.is_none()
            && self.program.values.values().any(|v| v.contains("responsive(") || v.contains("vw"))
        {
            env.page_width = self.win.inner_width().ok().and_then(|n| n.as_f64()).map(|w| w as f32);
        }
        if matches!(env.mode, LayoutMode::Pip | LayoutMode::PipStage) {
            let side = |n: Result<JsValue, JsValue>| n.ok().and_then(|n| n.as_f64()).map(|n| n as f32);
            env.portrait =
                side(self.win.inner_width()).zip(side(self.win.inner_height())).map(crate::program::is_portrait);
        }
        env.reduced_motion |=
            self.win.match_media("(prefers-reduced-motion: reduce)").ok().flatten().is_some_and(|m| m.matches());
        self.theme =
            env.resolve(&self.program, (self.container.client_width().max(1) as f32, self.viewport.height.max(1.)));
        self.media_paint.bind(&self.program, &mut self.theme);
        #[cfg(not(feature = "webgl"))]
        self.gpu.set_video_transforms(&self.media_paint.transforms);
        self.gpu.set_affine(self.theme.animations.affine());
        self.settings = self.theme.settings.clone();
        // A later swatch can exceed reference white even if the current
        // cover fallback is dark. Keep the output format stable across cuts.
        self.theme.hdr_requested =
            self.high_range() && (!self.media_paint.transforms.is_empty() || self.theme.uses_hdr());
        self.gpu.set_fade(self.theme.fade_top, self.theme.fade_bottom, self.theme.mask, self.theme.edge_color);
    }

    /// Measures again on the next frame, and with `settle` slides the lines that moved from where
    /// they are now, holding the one in view still: for after something the host put in the
    /// container changed size.
    pub fn relayout(&mut self, settle: bool) {
        if settle && self.prior.is_none() {
            if let Some(measured) = &self.measured {
                self.prior = Some(Prior::capture(measured, self.scroll_top()));
            }
        }
        self.needs_layout = true;
    }

    pub fn fonts_changed(&mut self) {
        if !self.typesetter.has_fonts() {
            self.measured = None;
            self.prior = None;
            // No frame can be drawn, so what is on the strips stays.
            self.gpu.redraw();
        }
        self.relayout(true);
        self.release_textures();
    }

    pub fn observed_elements(&self) -> Vec<Element> {
        vec![self.container.clone().into()]
    }

    pub fn take_built(&mut self) -> bool {
        std::mem::take(&mut self.just_built)
    }

    pub fn rebuild(&mut self) {
        self.needs_build = true;
    }

    pub fn resume_autoscroll(&mut self) {
        if self.user_paused_until > 0.0 {
            self.user_paused_until = 0.0;
            self.autoscroll.force = true;
            self.container.class_list().remove_1("blyrics-user-scrolling").ok();
            self.events.push(Event::ScrollState { user_scrolling: false });
        }
    }

    fn scroll_top(&self) -> f32 {
        if let Some(top) = self.scroll_cache.get() {
            return top;
        }
        let top = match &self.scroller {
            Some(el) => dom::scroll_top(el),
            None => self.win.scroll_y().unwrap_or(0.0) as f32,
        };
        self.scroll_cache.set(Some(top));
        top
    }

    /// Where the canvas's top is in the lyrics, for a scroll position: it sticks to the view's top,
    /// within the lyrics.
    fn canvas_top_at(&self, scroll_top: f32) -> f32 {
        let content = self.canvas_content_height;
        (scroll_top - self.host_top_in_scroll).clamp(0.0, (content - self.canvas_size.1).max(0.0))
    }

    /// The bound media element played, paused, seeked or the like: the next frame reads it.
    pub fn media_changed(&mut self) {
        self.media_read = None;
    }

    /// The scroller scrolled, or may have: the next `scroll_top` reads it.
    pub fn scroll_changed(&self) {
        self.scroll_cache.set(None);
    }

    fn write_scroll_top(&mut self, value: f32) {
        if self.hidden || !self.on_page {
            return;
        }
        match &self.scroller {
            Some(el) => el.set_scroll_top(value.round() as i32),
            None => self.win.scroll_to_with_x_and_y(self.win.scroll_x().unwrap_or(0.0), value.round() as f64),
        }
        // Read back: the browser may have clamped it.
        self.scroll_changed();
        self.autoscroll.last_written = Some(self.scroll_top());
    }

    /// The page is about to move under the scroll element (lines built, measured, taken away), so
    /// scrolls for a moment are its doing.
    fn settle_scrolls(&mut self) {
        self.settling_until = self.now.ms() + SETTLING_SCROLL_MS;
        self.settling_frames = SETTLING_SCROLL_FRAMES;
    }

    /// A scroll event: if it is not the one autoscroll just caused, nor the page settling after the
    /// lines changed, a reader is scrolling.
    pub fn on_scroll(&mut self, now_ms: f64) {
        // A host's listener can run before the view's own, which is what marks the position stale.
        self.scroll_changed();
        let top = self.scroll_top();
        let ours = self.autoscroll.last_written.is_some_and(|w| (w - top).abs() <= 1.0);
        let settling = now_ms < self.settling_until || self.settling_frames > 0;
        if ours || settling || self.song.as_ref().is_none_or(|s| s.no_lyrics) {
            return;
        }
        let unsynced = self.song.as_ref().is_some_and(|s| s.sync == SyncType::None);
        let pause = if unsynced { USER_SCROLL_PAUSE_UNSYNCED_MS } else { USER_SCROLL_PAUSE_MS };
        self.user_paused_until = now_ms + pause;
        self.autoscroll.last_written = None;
        self.container.class_list().add_1("blyrics-user-scrolling").ok();
        // On every scroll, as the DOM renderer told it: a host may have hidden its resume button
        // since the pause began.
        self.events.push(Event::ScrollState { user_scrolling: true });
    }

    /// The pointer moved to `client`, or off the lines. Returns whether that changes the hovered
    /// line, and so wants a frame.
    pub fn set_pointer(&mut self, client: Option<(f32, f32)>) -> bool {
        let entered = self.pointer.is_some() != client.is_some();
        self.pointer = client;
        let Some(song) = &self.song else { return false };
        if self.hovers_credits() || self.theme.numeric.credits || entered && self.theme.tracks_browsing() {
            return true;
        }
        let previous = match &self.windows.paint {
            Some(window) => window.scene.pointed,
            None => self.lines.iter().position(|state| state.hover.to == 1.0),
        };
        self.pointed_line(song, self.now.ms()) != previous
    }

    /// Whether the line under the pointer matters: the theme has a hover look (a shadow of the
    /// hovered line's among them), or the browsing opacity leaves that line alone.
    fn tracks_hover(&self) -> bool {
        self.theme.tracks_hover()
    }

    fn hovers_credits(&self) -> bool {
        self.theme.credits_hover_color.is_some() || self.theme.credits_hover_opacity.is_some()
    }

    /// The line drawn under the pointer, if the theme has a hover look.
    fn pointed_line(&self, song: &Song, now_ms: f64) -> Option<usize> {
        if self.stage || song.no_lyrics || !self.tracks_hover() {
            return None;
        }
        self.keyboard_focus.or_else(|| self.line_at(self.pointer?, now_ms, self.windows.paint.as_ref()))
    }

    /// The line drawn at `client`. Not the element there: while a glide runs the lines are drawn
    /// away from their boxes, which are already at its end.
    fn line_at(&self, client: (f32, f32), now_ms: f64, previous: Option<&PaintWindow>) -> Option<usize> {
        let measured = self.measured.as_ref()?;
        let origin = self.container.get_bounding_client_rect();
        let (x, y) = (client.0 - origin.left() as f32, client.1 - origin.top() as f32);
        // A paint window keeps every gliding line and several screens
        // of still lines. Only narrow the search inside that viewport.
        // Overlapping lines must still win in transcript order.
        let mut rows = previous
            .filter(|w| {
                let (top, height) = (w.scene.canvas_top, w.scene.height);
                height * self.dpr >= 1. && (top..top + height).contains(&y)
            })
            .map_or(0..measured.lines.len().min(self.lines.len()), |w| w.lines.clone());
        rows.find(|&index| {
            let layout = &measured.lines[index];
            let state = &self.lines[index];
            let top = layout.top + state.glide_offset(now_ms);
            (top..top + layout.height).contains(&y) && (layout.left..layout.left + layout.width).contains(&x)
        })
    }

    /// Whether lyrics may show in this area of the window, now or before a running glide ends. Also
    /// says so where that is not known: around a line that is not at rest, and below the last one.
    pub fn covers(&self, left: f32, top: f32, right: f32, bottom: f32) -> bool {
        let Some(measured) = &self.measured else { return true };
        if self.stage || !self.theme.typography.backdrop.is_empty() {
            return true;
        }
        let origin = self.container.get_bounding_client_rect();
        let (x, y) = (origin.left() as f32 - self.bleed_left, origin.top() as f32);
        let now = self.now.ms();
        // How far things are drawn above and below their places until a glide ends. Its easing may
        // take them past its end.
        let reach = |curves: &[Curve]| {
            curves.iter().filter(|curve| !curve.done(now)).fold((0f32, 0f32), |(up, down), curve| {
                let (glide, past) = (curve.value(now), curve.from / -4.);
                (up + glide.min(past).min(0.), down + glide.max(past).max(0.))
            })
        };
        let blur = 3. * self.theme.most_line_blur();
        let mut end = reach(&self.credits_curves).0;
        for (index, (line, state)) in measured.lines.iter().zip(&self.lines).enumerate() {
            let (up, down) = reach(&state.curves);
            let crosses = |a: f32, b: f32| y + line.top + up + a < bottom && y + line.top + down + b > top;
            let shows = |quad: &Quad, spread: f32| {
                let [qx, qy, w, h] = quad.rect;
                x + qx - spread < right && x + qx + w + spread > left && crosses(qy - spread, qy + h + spread)
            };
            let at_rest = |key: &PaintKey| key.epoch == self.paint_epoch && !key.live;
            let covered = if state.painted_for.as_ref().is_some_and(at_rest) && self.keyboard_focus != Some(index) {
                let (under, quads, blurs) = state.painted.layers();
                quads.iter().chain(under).any(|quad| shows(quad, blur))
                    || blurs.iter().any(|glow| glow.quads.iter().any(|quad| shows(quad, blur + 3. * glow.sigma)))
            } else {
                crosses(-blur, line.height + blur)
            };
            if covered {
                return true;
            }
            // Without credits, what follows the lines glides with the last one.
            if index + 1 == measured.lines.len() {
                end = y + line.top + line.height + end.min(up);
            }
        }
        end < bottom
    }

    /// The line a click meant: the one drawn where it landed, or its element's when it has no
    /// position (a keyboard, a script) or nothing glides.
    fn clicked_line(&self, target: &Element, client: Option<(f32, f32)>, drawn_ms: f64) -> Option<usize> {
        let of_target =
            || target.closest(".blyrics--line").ok().flatten()?.get_attribute("data-line-number")?.parse().ok();
        let gliding = !self.stage && self.lines.iter().any(|state| !state.curves.is_empty());
        let Some(client) = client.filter(|_| gliding) else { return of_target() };
        if target.closest(".blyrics--line").ok().flatten().is_none() {
            // A glide can draw a line over the container's padding or the credits' text. Anything
            // else there is the host's, and a drag that selected text across lines is no click.
            let ours = target.is_same_node(Some(&self.container))
                || target
                    .matches(".blyrics-credits, .blyrics-credits__text, .blyrics-credits__text *")
                    .unwrap_or(false);
            let selected = self.win.get_selection().ok().flatten().is_some_and(|selection| !selection.is_collapsed());
            if !ours || selected {
                return None;
            }
        }
        self.line_at(client, drawn_ms, None)
    }

    /// A click on a line: the player time it seeks to, if any.
    pub fn on_click(&mut self, target: &Element, alt: bool, client: Option<(f32, f32)>) -> Option<f64> {
        let song = self.song.as_ref()?;
        if song.sync == SyncType::None || song.no_lyrics {
            return None;
        }
        // What was clicked is what the last frame drew: the glides have moved on since.
        let drawn = self.drawn_ms;
        let index = self.clicked_line(target, client, drawn)?;
        let line = song.lines.get(index)?;
        let mut time = line.start_s as f64;
        if let (true, SyncType::Richsync, Some(client)) = (alt, song.sync, client) {
            let state = self.lines.get(index)?;
            let layout = state.ink.as_ref()?;
            let line = state.previous.as_deref().unwrap_or(line);
            let origin = self.container.get_bounding_client_rect();
            let top = self.measured.as_ref()?.lines.get(index)?.top + state.glide_offset(drawn);
            let (px, py) =
                (client.0 - origin.left() as f32 - layout.geometry.left, client.1 - origin.top() as f32 - top);
            let nearest = layout
                .slots
                .iter()
                .filter_map(|slot| match slot.owner {
                    Owner::Part(p) => {
                        let sweep = slot.glyph.sweep;
                        Some((p, layout::Rect { x: sweep.x0, w: sweep.x1 - sweep.x0, ..slot.rect }))
                    }
                    _ => None,
                })
                .min_by(|a, b| distance(a.1, px, py).total_cmp(&distance(b.1, px, py)));
            if let Some((part, _)) = nearest {
                time = line.parts.get(part)?.start_s as f64;
            }
        }
        let player_time = seek_time(time as f32, self.lyric_shift(song.sync));
        if let Some(media) = &self.media {
            media.set_current_time(player_time);
            self.media_read = None;
        } else {
            self.manual_time = player_time;
        }
        self.resume_autoscroll();
        self.autoscroll.force = true;
        self.events.push(Event::LineClick { time_s: player_time });
        Some(player_time)
    }

    fn lyric_shift(&self, sync: SyncType) -> f64 {
        let o = &self.tick_options;
        let base = if sync == SyncType::Richsync {
            self.theme.richsync_offset_s as f64 - o.richsync_trim_s
        } else {
            self.theme.line_offset_s as f64 - o.line_trim_s
        };
        base - o.global_offset_s - o.lyric_offset_s
    }

    // -- Building and layout --------------------------------------------

    /// Builds the lines from scratch. `keep_host` keeps what the host added to the container and to
    /// the credits; new lyrics clear it, as the DOM renderer does.
    fn build(&mut self, keep_host: bool, prepared: Option<Song>) {
        self.paint_epoch = self.paint_epoch.wrapping_add(1);
        if !keep_host {
            // Another song: its lines may be put where no `pointerleave` was sent from.
            self.keyboard_focus = None;
            self.pointer = None;
        }
        self.scroll_changed();
        self.needs_build = false;
        self.settle_scrolls();
        self.pending_refresh = None;
        if !self.host.is_same_node(self.container.parent_node().as_ref()) {
            let _ = self.host.append_child(&self.container);
        }
        self.hung.resize(self.lyrics.len(), Hung::default());
        // The theme is read with the container marked for this song (`data-sync`,
        // `data-no-lyrics`), so what a theme scopes by them applies. The no-lyrics message and icon
        // are part of the song, so a no-lyrics song is built again once they are read.
        let mut song = prepared.unwrap_or_else(|| self.build_song());
        layout::mark_container(&self.container, &song);
        self.read_theme();
        if song.no_lyrics {
            song = self.build_song();
        }
        self.apply_time_overrides(&mut song);
        self.release_textures();
        // A second sticky canvas can preserve a fractional scroll offset while
        // the transcript is empty. Measure with the main canvas alone so the
        // first frame of the next glide starts at the right device pixel.
        self.gpu.reset_presentation();
        let old_dom = self.dom.take().filter(|_| keep_host);
        let mut host_in_credits = Vec::new();
        if let Some(old) = &old_dom {
            for line in &old.lines {
                line.element.remove();
            }
            if let Some(credits) = &old.credits {
                host_in_credits = layout::host_children(credits);
                credits.remove();
            }
        }
        let dom_ = layout::build_dom(&self.doc, &self.container, &song, &self.theme, old_dom.is_some());
        if let Some(footer) = self.transition.as_ref().and_then(|old| old.footer.as_ref()) {
            dom::append(&self.container, footer);
        }
        if let Some(credits) = &dom_.credits {
            for node in host_in_credits {
                let _ = credits.append_child(&node);
            }
        }
        self.mark_layout(&song, &dom_);
        self.stage_motion.clear();
        self.stage_roles.clear();
        self.stage_area = None;
        let now = self.now.ms();
        // A rebuild of the same lyrics keeps how far each line has eased to its hover look and the
        // browsing opacity, so neither the line under the pointer nor a dimmed view flashes.
        let eased: Vec<(Tween, Tween)> =
            if keep_host { self.lines.iter().map(|state| (state.hover, state.browse)).collect() } else { Vec::new() };
        self.windows = Windows::default();
        self.lines = (0..song.lines.len())
            .map(|i| {
                let (hover, browse) = eased.get(i).copied().unwrap_or_default();
                LineState { translated_ms: now, romanized_ms: now, hover, browse, ..Default::default() }
            })
            .collect();
        self.events.push(Event::LyricsLoaded { line_count: song.lines.len(), sync: song.sync });
        self.song = Some(song);
        self.dom = Some(dom_);
        self.measured = None;
        self.prior = None;
        self.riders.clear();
        self.credits_focus = Tween::default();
        self.needs_layout = true;
        self.just_built = true;
        self.generation = self.generation.wrapping_add(1);
    }

    /// Identify the last lyric explicitly. Using :nth-last-child makes inserting and removing
    /// a theme probe invalidate the style of every line in the song.
    fn mark_layout(&self, song: &Song, dom_: &LayoutDom) {
        let seekable = !self.stage && !song.no_lyrics && song.sync != SyncType::None;
        for (shell, line) in dom_.lines.iter().zip(&song.lines) {
            if seekable && !line.blank && !line.instrumental {
                dom::set_attr(&shell.element, "role", "button");
                dom::set_attr(&shell.element, "tabindex", "0");
            } else {
                let _ = shell.element.remove_attribute("role");
                let _ = shell.element.remove_attribute("tabindex");
            }
        }
        let container = &self.container;
        self.host.class_list().toggle_with_force("brs-stage", self.stage).ok();
        if !self.stage {
            let _ = container.remove_attribute("data-layout");
            let _ = container.remove_attribute("data-stage-duet");
            return;
        }
        let _ = container.set_attribute("data-layout", "stage");
        let second = |agent: Option<&str>| matches!(agent, Some("v2") | Some("v3"));
        let sung: Vec<&song::Line> =
            song.lines.iter().filter(|l| l.has_text() && l.agent.as_deref() != Some("v1000")).collect();
        let duet = sung.iter().any(|l| second(l.agent.as_deref())) && sung.iter().any(|l| !second(l.agent.as_deref()));
        if duet {
            let _ = container.set_attribute("data-stage-duet", "true");
        } else {
            let _ = container.remove_attribute("data-stage-duet");
        }
        for (line, line_dom) in song.lines.iter().zip(&dom_.lines) {
            let side = match (duet, line.agent.as_deref()) {
                (false, _) | (_, Some("v1000")) => "center",
                (true, agent) => {
                    if second(agent) != line.rtl {
                        "right"
                    } else {
                        "left"
                    }
                }
            };
            let _ = line_dom.element.set_attribute("data-stage-side", side);
        }
    }

    fn release_textures(&mut self) {
        self.ink_queue.clear();
        for state in &mut self.lines {
            if let Some(texture) = state.texture.take() {
                self.gpu.release(texture);
            }
        }
        if let Some(texture) = self.credits_texture.take() {
            self.gpu.release(texture);
        }
    }

    fn outer_sizes(&self) -> [(f64, f64); 3] {
        let size = |element: &Element| {
            let rect = element.get_bounding_client_rect();
            (rect.width(), rect.height())
        };
        [size(&self.host), size(&self.container), self.scroller.as_ref().map(size).unwrap_or_default()]
    }

    fn reconcile_heights(&self) -> bool {
        self.outer_sizes() == self.outer_sizes
    }

    fn layout(&mut self, resize_only: bool) {
        if !self.typesetter.has_fonts() {
            return;
        }
        let _ = self.container.remove_attribute("data-waiting-for-fonts");
        self.layout_pass(resize_only, true);
    }

    fn layout_pass(&mut self, resize_only: bool, allow_reflow: bool) {
        self.stats.layouts += 1;
        self.ink_queue.clear();
        self.paint_epoch = self.paint_epoch.wrapping_add(1);
        self.scroll_changed();
        self.needs_layout = false;
        if self.song.is_none() || self.dom.is_none() {
            return;
        }
        // A hidden host has no viewport yet.
        if self.container.client_width() == 0 {
            self.needs_layout = true;
            return;
        }
        // A resize while reading must not restart the scroll grace period.
        if !resize_only {
            self.settle_scrolls();
        }
        let prior = self.prior.take().unwrap_or_else(|| Prior {
            layouts: Vec::new(),
            credits: self.measured.take().and_then(|m| m.credits),
            scroll_top: self.scroll_top(),
            settle: false,
        });
        self.measure_viewport();
        self.read_theme();
        let (Some(song), Some(dom_)) = (&self.song, &self.dom) else { return };
        let width = self.container.client_width();
        self.layout_width = width as f32;
        let Some(mut measured) = self.typesetter.measure(width.max(1) as f32, self.stage, song, &self.theme) else {
            return;
        };
        let sampled_masks = layout::native::sampled_masks(song, &self.theme);
        let mut cursor = 0.;
        for (shell, line) in dom_
            .lines
            .iter()
            .zip(&measured.lines)
            .map(|(shell, line)| (&shell.element, line))
            .chain(dom_.credits.iter().zip(&measured.credits).map(|(shell, credits)| (shell, &credits.geometry)))
        {
            let gap = (line.top - cursor).max(0.);
            set_style(shell, "--brs-row-gap", &format!("{gap}px"));
            set_style(shell, "height", &format!("{}px", line.height));
            cursor = line.top + line.height;
        }

        let vh = self.viewport.height;
        let riders = self.find_riders();
        if let (true, Some(shell), Some(credits)) = (self.stage, &dom_.credits, &mut measured.credits) {
            // The page lays the riders out below the credits' text, which takes no room there.
            let below_text = |element: &HtmlElement| element.offset_top() + element.offset_height();
            // Unchecked: another window's elements are not this window's HTMLElement.
            let text = shell.first_element_child().map_or(0, |e| below_text(e.unchecked_ref()));
            let bottoms = riders.iter().filter(|rider| rider.in_credits).map(|rider| below_text(&rider.element));
            let below = (bottoms.max().unwrap_or(text) - text).max(0) as f32;
            let padding = self.theme.typography.credit_stage_padding[1].max(0.);
            self.credits_text_bottom = credits.geometry.height - padding - text as f32;
            credits.geometry.height += below;
            if let Some([start, end]) = &mut credits.geometry.stage_span {
                let left = self.container.get_bounding_client_rect().left() as f32 + credits.geometry.left;
                for rider in self.riders_content(&riders) {
                    *start = start.min(rider.left() as f32 - left);
                    *end = end.max(rider.right() as f32 - left);
                }
            }
            set_style(shell, "height", &format!("{}px", credits.geometry.height));
        }
        let top = if song.no_lyrics && self.environment.mode == crate::program::LayoutMode::Pip {
            ((vh - measured.content_height) / 2.).max(0.)
        } else {
            self.environment.top(&measured, &self.theme, vh)
        };
        let bottom = if song.no_lyrics { 0. } else { self.environment.bottom(&measured, &self.theme, vh, top) };
        for (edge, value) in [("top", top), ("bottom", bottom), ("left", 0.), ("right", 0.)] {
            let px = format!("{value}px");
            let _ = self.container.style().set_property_with_priority(&format!("padding-{edge}"), &px, "important");
            set_style(&self.host, &format!("--blyrics-padding-{edge}"), &px);
        }
        for g in measured.lines.iter_mut().chain(measured.credits.iter_mut().map(|c| &mut c.geometry)) {
            g.top += top
        }
        measured.content_height += top + bottom;
        self.measure_viewport();

        // Publishing native line heights and scroll padding can introduce a
        // scrollbar. Break cached paragraphs once more at the final width,
        // before saving outer_sizes would hide the change from ResizeObserver.
        if allow_reflow && width != self.container.client_width() {
            self.prior = Some(prior);
            self.layout_pass(resize_only, false);
            return;
        }

        if self.gpu.set_sampled_masks(sampled_masks) {
            self.finish_transition();
            self.release_textures();
        }
        for state in &mut self.lines {
            state.needs_ink = true;
            state.pending_ink = None;
        }
        match (measured.credits.as_mut(), prior.credits.as_ref()) {
            (Some(layout), Some(old)) if layout.same_ink(old) && self.credits_texture.is_some() => {
                layout.adopt_placements(old)
            }
            _ => {
                if let Some(texture) = self.credits_texture.take() {
                    self.gpu.release(texture);
                }
            }
        }
        if prior.settle && !self.stage {
            self.settle(&prior, &measured);
            // A replacement can lose its timing or change the length of the transcript.
            // Start the drift at the anchor we just restored, even if playback is paused.
            if !self.fresh_song && self.song.as_ref().is_some_and(|s| s.sync == SyncType::None && !s.no_lyrics) {
                self.passive = (self.passive_time_at_scroll(measured.lines.len()), None);
            }
        }
        self.riders = riders;
        self.outer_sizes = self.outer_sizes();
        self.windows = Windows::default();
        self.measured = Some(measured);
        self.autoscroll.force = true;
    }

    /// After a rebuild: scrolls by however far the line in view moved, so it holds still, and
    /// slides every other line from where it was to where it now is.
    fn settle(&mut self, prior: &Prior, measured: &Measured) {
        let now = self.now.ms();
        let following = self.user_paused_until <= now;
        let view_top = prior.scroll_top - self.host_top_in_scroll;
        let had = |i: usize| prior.layouts.get(i).and_then(Option::as_ref);
        let anchor = self
            .autoscroll
            .followed()
            .filter(|&i| following && had(i).is_some())
            .or_else(|| (0..measured.lines.len()).find(|&i| had(i).is_some_and(|l| l.top + l.height > view_top)));
        if let Some(anchor) = anchor {
            let moved = measured.lines[anchor].top - had(anchor).map(|l| l.top).unwrap_or(0.0);
            if moved.abs() >= 0.5 {
                self.write_scroll_top(prior.scroll_top + moved);
            }
        }
        if self.theme.reduced_motion || !self.theme.animate_decoration_entry {
            return;
        }
        let scroll_top = self.scroll_top();
        let slide = |old_top: f32, new_top: f32| -> Option<Curve> {
            let from = (old_top - prior.scroll_top) - (new_top - scroll_top);
            (from.abs() >= 0.5).then_some(Curve {
                reveal_ratio: 0.,
                from,
                start_ms: now,
                duration_ms: SETTLE_MS,
                easing: DECORATION_EASE,
            })
        };
        // Prefix sums keep simultaneous arrivals linear in the song length. Anchor both
        // independent rows to the same line as autoscroll, even for delayed translations.
        let mut delta = vec![];
        if self.theme.decoration_flow {
            let mut rows = [(0_f32, 0_u32); 2];
            for (index, layout) in measured.lines.iter().enumerate() {
                delta.push(rows);
                if let Some(old) = had(index) {
                    for (k, row) in rows.iter_mut().enumerate() {
                        let added = layout.decoration_heights[k] - old.decoration_heights[k];
                        if added > 0.5 {
                            row.0 += added;
                            row.1 += 1;
                        }
                    }
                }
            }
            delta.push(rows);
        }
        let apply = |curves: &mut Vec<Curve>, index: usize, mut curve: Curve| {
            if let Some(rows) = delta.get(index) {
                let fixed = anchor.map(|i| delta[i]).unwrap_or_default();
                for (k, &(total, count)) in rows.iter().enumerate() {
                    let from = fixed[k].0 - total;
                    let n = fixed[k].1.abs_diff(count);
                    if n == 0 {
                        continue;
                    }
                    let delay = if k == 1 { self.theme.translation_delay_s } else { 0. };
                    curves.push(Curve::decoration(from, now, from.abs() / n as f32, delay, &self.theme));
                    curve.from -= from;
                }
            }
            if curve.from.abs() >= 0.5 {
                curves.push(curve);
            }
        };
        for (index, layout) in measured.lines.iter().enumerate() {
            if let Some(curve) = had(index).and_then(|old| slide(old.top, layout.top)) {
                apply(&mut self.lines[index].curves, index, curve);
            }
        }
        if let (Some(new), Some(old)) = (&measured.credits, &prior.credits) {
            if let Some(curve) = slide(old.geometry.top, new.geometry.top) {
                apply(&mut self.credits_curves, measured.lines.len(), curve);
            }
        }
    }

    /// What the host put among the lines, which the renderer moves along with what it draws: things
    /// inside the credits (a source card) go with the credits, and things after the lines in the
    /// container (a footer) glide with the last of them, so they do not jump ahead when autoscroll
    /// does.
    fn find_riders(&self) -> Vec<Rider> {
        let Some(dom_) = &self.dom else { return Vec::new() };
        let mut riders = Vec::new();
        if let Some(credits) = &dom_.credits {
            let children = credits.children();
            riders.extend(
                (0..children.length())
                    .filter_map(|i| children.item(i))
                    .filter(|child| !child.class_list().contains("blyrics-credits__text"))
                    .map(|child| Rider::new(child, true)),
            );
        }
        if !self.stage {
            let outgoing = self.transition.as_ref().and_then(|old| old.footer.as_ref());
            let children = dom_.container.children();
            riders.extend(
                (0..children.length())
                    .filter_map(|i| children.item(i))
                    .filter(|child| {
                        !child.class_list().contains("blyrics--line")
                            && outgoing.is_none_or(|footer| !footer.is_same_node(Some(child)))
                            && dom_.credits.as_ref().is_none_or(|c| !c.is_same_node(Some(child)))
                    })
                    .map(|child| Rider::new(child, false)),
            );
        }
        riders
    }

    /// Where what the riders hold is on the page. A rider itself may span the whole row.
    fn riders_content(&self, riders: &[Rider]) -> Vec<web_sys::DomRect> {
        let Ok(range) = dom::doc_of(&self.host).create_range() else { return Vec::new() };
        let content = |rider: &Rider| {
            range.select_node_contents(&rider.element).ok()?;
            Some(range.get_bounding_client_rect()).filter(|rect| rect.width() > 0.)
        };
        riders.iter().filter(|rider| rider.in_credits).filter_map(content).collect()
    }

    /// Moves the riders in the credits by `credits_dy` from where the page laid them out, at
    /// `opacity`, and the ones after the lines by `tail_dy`.
    fn place_riders(&mut self, credits_dy: f32, opacity: f32, tail_dy: f32) {
        let mut changed = false;
        for rider in &mut self.riders {
            let (dy, opacity) = if rider.in_credits { (credits_dy, opacity) } else { (tail_dy, 1.0) };
            if (rider.last.0 - dy).abs() < 0.25 && (rider.last.1 - opacity).abs() < 0.002 {
                continue;
            }
            rider.last = (dy, opacity);
            changed |= rider.in_credits;
            if dy.abs() < 0.25 {
                let _ = rider.element.style().remove_property("translate");
            } else {
                set_style(&rider.element, "translate", &format!("0 {dy:.2}px"));
            }
            if self.stage && opacity < 1. {
                let blur = stage::HANDOFF_BLUR_PX * (1. - opacity);
                set_style(&rider.element, "filter", &format!("blur({blur:.2}px)"));
            } else {
                let _ = rider.element.style().remove_property("filter");
            }
        }
        // The opacity goes on the credits, as the DOM renderer's stage set it: its stylesheet hides
        // whatever the stage has not made visible, riders and all.
        let Some(credits) = self.dom.as_ref().and_then(|d| d.credits.as_ref()) else { return };
        if changed {
            set_style(credits, "--blyrics-stage-opacity", &format!("{opacity:.3}"));
            if opacity > 0.001 {
                dom::set_attr(credits, "data-stage-visible", "");
            } else {
                let _ = credits.remove_attribute("data-stage-visible");
            }
        }
    }

    /// Where the view is: the scroll element's size and the canvas that covers it.
    fn measure_viewport(&mut self) {
        let window = self.win.clone();
        let host_rect = self.host.get_bounding_client_rect();
        let (view_height, view_top, view_left, view_right, scroll_top) = match &self.scroller {
            Some(el) => {
                let rect = el.get_bounding_client_rect();
                let left = rect.left() as f32 + el.client_left() as f32;
                let top = rect.top() as f32 + el.client_top() as f32;
                (el.client_height() as f32, top, left, left + el.client_width() as f32, dom::scroll_top(el))
            }
            None => {
                let height = window.inner_height().ok().and_then(|v| v.as_f64()).unwrap_or(800.0) as f32;
                let left = (host_rect.left() as f32 - 64.0).max(0.0);
                let right = host_rect.right() as f32 + (host_rect.left() as f32 - left);
                (height, 0.0, left, right, window.scroll_y().unwrap_or(0.0) as f32)
            }
        };
        // An element that is its own scroller does not move with its scroll position.
        let self_scrolling = self.scrolls_itself();
        let moves = if self_scrolling { 0.0 } else { scroll_top };
        self.host_top_in_scroll = host_rect.top() as f32 - self.host_translation() - view_top + moves;
        let (inset_top, inset_bottom) = self.environment.insets(view_height);
        let bounds = self.container.get_bounding_client_rect();
        let content = bounds.height() as f32;
        // A self-scrolling host is only as tall as its viewport. Its container
        // spans the lyrics, including the padding above and below the lines.
        self.canvas_content_height = if self_scrolling { content } else { host_rect.height() as f32 };
        self.viewport = Viewport {
            height: view_height,
            inset_top,
            inset_bottom,
            max_scroll: match &self.scroller {
                Some(el) => (el.scroll_height() - el.client_height()) as f32,
                None => self
                    .doc
                    .document_element()
                    .map(|d| (d.scroll_height() as f32 - view_height).max(0.0))
                    .unwrap_or(0.0),
            },
        };
        if self.stage {
            // The stage is the element itself, and the canvas covers it.
            let (width, height) = (self.host.client_width() as f32, self.host.client_height() as f32);
            self.bleed_left = 0.0;
            self.canvas_size = (width, height);
            for (property, value) in [
                ("position", "absolute".to_string()),
                ("box-sizing", "border-box".into()),
                ("top", "0".into()),
                ("left", "0".into()),
                ("margin", "0".into()),
                ("width", format!("{width}px")),
                ("height", format!("{height}px")),
            ] {
                set_style(&self.canvas, property, &value);
            }
            self.set_pixel_ratio(window.device_pixel_ratio() as f32);
            self.gpu.resize(self.stage, width, height, self.dpr);
            return;
        }
        // Only clear stage styles when leaving the stage. Removing the margin on every
        // measurement invalidates layout just before the following geometry reads.
        if !self.canvas.style().get_property_value("position").unwrap_or_default().is_empty() {
            for property in ["position", "box-sizing", "top", "left", "margin"] {
                let _ = self.canvas.style().remove_property(property);
            }
        }
        // The canvas sits in the host's content box, so it bleeds out from that, not the border box.
        let content_left = bounds.left() as f32;
        let content_width = bounds.width() as f32;
        self.bleed_left = (content_left - view_left).max(0.0);
        let bleed_right = (view_right - content_left - content_width).max(0.0);
        let width = content_width + self.bleed_left + bleed_right;
        let height = view_height.min(content.max(1.0));
        self.canvas_size = (width, height);
        self.set_pixel_ratio(window.device_pixel_ratio() as f32);
        // Chrome puts both edges on device pixels, so the box has to be as tall as the bitmap's
        // rows, or a fractional scale can stretch them over one more or one less.
        let tall = crate::scroll::device_px((height * self.dpr).round().max(1.0), self.dpr);
        set_style(&self.canvas, "width", &format!("{width}px"));
        set_style(&self.canvas, "height", &format!("{tall}px"));
        set_style(&self.canvas, "margin-left", &format!("{}px", -self.bleed_left));
        set_style(&self.canvas, "margin-bottom", &format!("{}px", -tall));
        self.gpu.resize(self.stage, width, height, self.dpr);
    }

    /// Lines rasterized at another ratio would draw blurred or oversized: they are drawn again.
    fn set_pixel_ratio(&mut self, dpr: f32) {
        if (dpr - self.dpr).abs() > 1e-3 {
            self.windows = Windows::default();
            self.finish_transition();
            self.dpr = dpr;
            self.paint_epoch = self.paint_epoch.wrapping_add(1);
            self.release_textures();
        }
    }

    /// How far translations on the host and the elements between it and the scroll element move it.
    /// A page can slide the lyrics in that way (Better Lyrics does, as its loader leaves a new song),
    /// but neither the scroll position nor the canvas's sticky position moves with it: both work on
    /// the page's layout before transforms, so where the host is in the scroller is read without them.
    fn host_translation(&self) -> f32 {
        let mut shift = 0.0;
        let mut node: Option<web_sys::Element> = Some(self.host.clone().into());
        while let Some(element) = node {
            if self.scroller.as_ref().is_some_and(|s| s.is_same_node(Some(&element))) {
                break;
            }
            shift += dom::translated_y(&element);
            node = dom::parent_across_shadow(&element);
        }
        shift
    }

    /// Whether the element is the scroll element itself, as `overflow-y: auto` on it makes it.
    fn scrolls_itself(&self) -> bool {
        self.scroller.as_ref().is_some_and(|s| s.is_same_node(Some(&self.host)))
    }

    /// Where the element's top is in the scroll element's content.
    fn host_top_now(&self) -> f32 {
        let host = self.host.get_bounding_client_rect().top() as f32 - self.host_translation();
        match &self.scroller {
            Some(el) => {
                let rect = el.get_bounding_client_rect();
                let moves = if self.scrolls_itself() { 0.0 } else { dom::scroll_top(el) };
                host - (rect.top() as f32 + el.client_top() as f32) + moves
            }
            None => host + self.win.scroll_y().unwrap_or(0.0) as f32,
        }
    }

    // -- A frame --------------------------------------------

    /// Draws the frame at `now_ms`, `clock_only` if nothing but the time has changed since the last.
    /// Returns when another is wanted.
    pub fn frame(&mut self, now_ms: f64, clock_only: bool) -> Wake {
        self.frame_at(now_ms, clock_only, None)
    }

    pub(crate) fn frame_at(&mut self, now_ms: f64, clock_only: bool, wall_ms: Option<f64>) -> Wake {
        if let Some(paint) = self.windows.paint.as_mut().filter(|_| !clock_only) {
            paint.hold = None;
        }
        let ready = self.gpu.is_ready();
        if let Some(message) = self.gpu.poll() {
            self.events.push(Event::GpuError(message));
        } else if !ready {
            if let Some(backend) = self.gpu.backend() {
                self.events.push(Event::BackendChanged(backend));
            }
        }
        if !self.gpu.is_ready() {
            return Wake::Idle;
        }
        if let Some(enabled) = self.gpu.palette_change().or_else(|| (!ready).then_some(false)) {
            if let Some(changed) = self.media_paint.gpu_frame(enabled, &mut self.theme) {
                if changed {
                    self.gpu.set_fade(
                        self.theme.fade_top,
                        self.theme.fade_bottom,
                        self.theme.mask,
                        self.theme.edge_color,
                    );
                    self.paint_epoch = self.paint_epoch.wrapping_add(1);
                    self.gpu.redraw();
                } else {
                    self.gpu.redraw_palette();
                }
            }
        }
        // The scroll events this frame's rendering brought have been dispatched by now.
        self.settling_frames = self.settling_frames.saturating_sub(1);
        // A loader can hold the new song just outside the viewport until the next frame.
        // Prime its canvas once while translated, without touching the offscreen scroller.
        let entering =
            !self.on_page && self.fresh_song && !self.stage && self.measured.is_none() && self.host_translation() > 0.0;
        if self.hidden || (!self.on_page && !entering) {
            self.finish_transition();
            return Wake::Idle;
        }
        if self.alternate.is_some() && (self.needs_build || self.needs_layout || !ready) {
            self.select_display();
        }
        if self.needs_build {
            // The same lyrics again (a theme, a decoration setting): what the host put in the
            // container stays, as it does in the DOM renderer, which rebuilds nothing for a theme.
            self.build(true, None);
        }
        // Fold cached decorations into the first draw. For later batches, let the browser
        // lay out the new DOM between frames instead of forcing synchronous style and layout.
        if self.measured.is_none() {
            if let Some(settle) = self.pending_refresh.take() {
                self.refresh(settle);
            }
        }
        if !self.typesetter.has_fonts() {
            self.finish_transition();
            return Wake::Idle;
        }
        let resized = std::mem::take(&mut self.resized);
        let resize_only = !self.needs_layout && resized;
        if resized && (self.needs_layout || !self.reconcile_heights()) {
            self.relayout(true);
        }
        if self.needs_layout {
            self.layout(resize_only);
        }
        // Zoom and moving to another screen change the device pixel ratio. A media query reports
        // it; a few times a second it is read anyway, as not every change sends the event.
        let recheck = now_ms - self.pixel_ratio_checked_ms >= HOST_RECHECK_MS;
        if std::mem::take(&mut self.pixel_ratio_changed) || recheck {
            self.pixel_ratio_checked_ms = now_ms;
            if (self.win.device_pixel_ratio() as f32 - self.dpr).abs() > 1e-3 {
                self.measure_viewport();
                self.release_textures();
            }
        }
        // A line came out larger than the line pages hold: every line is drawn again into larger ones.
        if self.gpu.needs_page_reset() {
            self.finish_transition();
            self.release_textures();
            self.gpu.reset_pages();
        }
        self.profile.lap(profile::Phase::Prepare);
        let Some(song) = self.song.take() else { return Wake::Idle };
        self.gpu.set_hdr(self.theme.hdr_requested);
        let wake = self.frame_with(&song, now_ms, wall_ms);
        self.song = Some(song);
        if let Some(settle) = self.pending_refresh.take() {
            self.refresh(settle);
            return if self.on_page { Wake::Next } else { Wake::Idle };
        }
        match wake {
            _ if !self.on_page => Wake::Idle,
            // Settling is counted in frames, so it needs them: paused, nothing else asks for one.
            _ if self.settling_frames > 0 => Wake::Next,
            wake => wake,
        }
    }

    fn prepare_line(&mut self, song: &Song, index: usize, visible: bool, now_ms: f64, idle_end: Option<f64>) {
        let state = &mut self.lines[index];
        if state.needs_ink {
            let Some(measured) = &mut self.measured else {
                return;
            };
            let mut ink = match state.pending_ink.take() {
                Some(ink) => *ink,
                None => {
                    let Some(mut ink) = self.typesetter.take_line(index, &song.lines[index], &self.theme) else {
                        return;
                    };
                    ink.geometry = measured.lines[index];
                    // Leave the old line intact if drawing and uploading would run over.
                    // On the next slice consume the measurement before checking time again.
                    if idle_end.is_some_and(|end| self.now.ms() + 0.5 >= end) {
                        state.pending_ink = Some(Box::new(ink));
                        return;
                    }
                    ink
                }
            };
            if let Some(old) = state.previous.take() {
                state.update_entry(&old, &song.lines[index], now_ms);
            }
            if visible && state.texture.is_some() && self.theme.animate_decoration_entry && !self.theme.reduced_motion {
                state.slide_translation(&ink, now_ms, &self.theme);
            }
            if let Some(old) = state.ink.as_ref().filter(|old| ink.same_ink(old)) {
                ink.adopt_placements(old);
            } else if let Some(texture) = state.texture.take() {
                self.gpu.release(texture);
            }
            state.painted_for = None;
            state.media_epoch = None;
            state.ink = Some(ink);
            state.needs_ink = false;
        }
        if state.texture.is_none() {
            if let Some(canvas) = state.ink.as_mut().and_then(|ink| self.raster.draw_line(ink, self.dpr, &self.gpu)) {
                state.texture = self.gpu.upload_line(canvas);
            }
        }
    }

    pub fn has_idle_work(&self) -> bool {
        self.on_page && !self.hidden && !self.needs_layout && !self.needs_build && !self.ink_queue.is_empty()
    }

    /// Use idle time only for the most recent frame. Even on a busy page, finish one visible
    /// replacement when the deadline expires. Prefetch can wait.
    pub fn prepare_idle(&mut self, deadline: Option<&web_sys::IdleDeadline>) -> bool {
        if !self.has_idle_work() || self.pending_refresh.is_some() {
            return false;
        }
        let start = self.now.ms();
        let Some(song) = self.song.take() else { return false };
        let mut redraw = false;
        while let Some(&(index, visible)) = self.ink_queue.last() {
            // An offscreen line can afford another frame between measurement and upload.
            let budget = if visible { IDLE_SLICE_MS } else { IDLE_SLICE_MS / 2.0 };
            if self.gpu.needs_page_reset() || self.now.ms() - start >= budget {
                break;
            }
            // On high refresh displays even a steady stream of callbacks can have less
            // than 1 ms remaining. Keep making progress on the line the user can see.
            if deadline.is_some_and(|d| d.time_remaining() < 1.0 && (!visible || redraw)) {
                break;
            }
            self.ink_queue.pop();
            self.prepare_line(&song, index, visible, self.now.ms(), Some(start + budget));
            redraw |= visible;
            if deadline.is_none() || self.lines[index].pending_ink.is_some() {
                break;
            }
        }
        self.stats.max_idle_ms = self.stats.max_idle_ms.max(self.now.ms() - start);
        self.song = Some(song);
        redraw || self.gpu.needs_page_reset() || self.ink_queue.last().is_some_and(|&(_, visible)| visible)
    }

    fn frame_with(&mut self, song: &Song, now_ms: f64, wall_ms: Option<f64>) -> Wake {
        let tick = self.read_clock(song, now_ms, wall_ms);
        // The page can move the lines under a resting pointer without an event for it.
        let hovering = self.pointer.is_some() && self.tracks_hover();
        let pointed = |view: &Self| view.windows.paint.as_ref().and_then(|window| window.scene.pointed);
        let moved = self.host_moved(now_ms) || hovering && self.pointed_line(song, now_ms) != pointed(self);
        let mut window = self.windows.paint.take();
        if let Some(window) = &mut window {
            let steady = tick.playing && !tick.jumped && !moved && self.gpu.can_hold();
            let hold = window.hold.take().filter(|hold| steady && hold.covers(tick.lyric, tick.rate, now_ms));
            window.hold = match hold {
                Some(hold) if hold.moving => self.follow(song, &tick, window, hold),
                hold => hold,
            };
        }
        let held = window.as_ref().and_then(|w| w.hold);
        self.windows.paint = window;
        let (hold, moving) = held.map_or_else(
            || {
                let (scene, pass) = self.update(song, &tick);
                self.profile.lap(profile::Phase::Update);
                self.redraw(song, &tick, scene, pass)
            },
            |hold| (Some(hold), false),
        );
        match hold {
            // The clock still has to catch up with the player, which brings what comes next closer.
            Some(_) if hovering || self.clock.lag().abs() > CLOCK_SLACK_S => Wake::Next,
            Some(hold) => {
                let checked = if self.stage { f64::INFINITY } else { self.host_checked_ms };
                hold.wake(tick.lyric, now_ms, checked.min(self.pixel_ratio_checked_ms) + HOST_RECHECK_MS)
            }
            None if moving || tick.playing && self.animates(song) || self.gpu.needs_page_reset() => Wake::Next,
            None => Wake::Idle,
        }
    }

    /// Whether lines light with the song, once it has started.
    fn animates(&self, song: &Song) -> bool {
        self.started && !song.no_lyrics && song.sync != SyncType::None
    }

    /// Something above the element in the scroller can appear or go (a loader, the page's own
    /// panel content) and move it without resizing it, which no observer reports, so where it
    /// sits is read again a few times a second. Returns whether it has moved.
    fn host_moved(&mut self, now_ms: f64) -> bool {
        if self.stage || now_ms - self.host_checked_ms < HOST_RECHECK_MS {
            return false;
        }
        self.host_checked_ms = now_ms;
        let top = self.host_top_now();
        let moved = (top - self.host_top_in_scroll).abs() >= 0.5;
        if moved {
            self.host_top_in_scroll = top;
            self.autoscroll.force = true;
        }
        moved
    }

    fn read_clock(&mut self, song: &Song, now_ms: f64, wall_ms: Option<f64>) -> Tick {
        let (reported, playing, rate) = match &self.media {
            Some(media) => match self.media_read {
                Some((time, playing, rate, read_ms)) if now_ms - read_ms < MEDIA_READ_MS && now_ms >= read_ms => {
                    (time, playing, rate)
                }
                _ => {
                    let read = (media.current_time(), !media.paused() && !media.ended(), media.playback_rate());
                    self.media_read = Some((read.0, read.1, read.2, now_ms));
                    read
                }
            },
            None => (self.manual_now(wall_ms), self.manual_playing, self.tick_options.rate),
        };
        let reading = self.clock.sample(reported, playing, rate, now_ms);
        if playing || reported != 0.0 {
            self.started = true;
        }
        let lyric = (reading.time_s + self.lyric_shift(song.sync)) as f32;
        let scroll_time = lyric + self.theme.scroll_offset_s;
        let moved = f64::from(lyric - self.last_lyric);
        let jumped = reading.jumped || !playing && !(-0.5..=0.5 + reading.played_s).contains(&moved);
        self.last_lyric = lyric;
        let wave = playing && self.theme.animate_instrumental && !self.theme.reduced_motion;
        self.ring_motion.aim(if wave { 1. } else { 0. }, now_ms, 0.4, Easing::EASE_OUT);
        let empty = &self.theme.animations.empty;
        let empty_elapsed = (song.no_lyrics && !self.theme.reduced_motion && !empty.is_empty())
            .then(|| ((now_ms - *self.empty_since.get_or_insert(now_ms)) * 0.001) as f32);
        let moment = Moment {
            empty_elapsed,
            frame: crate::formula::FrameInputs {
                time: reading.time_s as f32,
                rate: rate as f32,
                viewport: self.canvas_size,
                velocity: 0.,
            },
            distance: 0.,
            lyric,
            now_ms,
            sync: song.sync,
            ring_motion: self.ring_motion.at(now_ms, 0.4, Easing::EASE_OUT),
        };
        // As the clock takes it.
        let rate = if rate.is_finite() && rate > 0. { rate } else { 1. };
        Tick { now_ms, lyric, scroll_time, playing, rate, jumped, moment }
    }

    /// Moves everything but the lines' own animations on: which lines are sung, the scroll position,
    /// the focus and the stage. Returns what to draw the lines by, and what of it moves.
    fn update(&mut self, song: &Song, tick: &Tick) -> (Scene, Pass) {
        let &Tick { now_ms, lyric, scroll_time, playing, jumped, moment, .. } = tick;
        let animating = self.animates(song);

        // Phases.
        let prepare = if playing { PREPARE_S } else { 0.0 };

        let mut moving = moment.empty_elapsed.is_some_and(|t| t < self.theme.animations.empty.empty_duration());
        let mut leaving_until_ms = f64::INFINITY;
        let mut reached_new = false;
        let phases =
            self.windows.phase_lines(song, &self.lines, lyric.min(scroll_time), (lyric + prepare).max(scroll_time));
        let first_possible = phases.start;
        for index in phases {
            let line = &song.lines[index];
            let end = scroll::sung_until(song, index);
            // This window includes every started line eligible for scrolling. Its
            // extra 50 ms only makes us recheck a just-ended line in tick.
            if scroll_time >= line.start_s && scroll_time < end && !self.autoscroll.follows(index) {
                reached_new = true;
            }
            let in_window = animating && lyric + prepare >= line.start_s && lyric < end;
            let stale = lyric > end + self.theme.fade_out_s + 0.05 && lyric >= line.start_s;
            let exit_ms = || {
                let theme = self.theme.numeric.for_line(&self.theme, line, moment);
                paint::line_exit_ms(theme.as_deref().unwrap_or(&self.theme), line)
            };
            let state = &mut self.lines[index];
            let previous = state.phase;
            state.phase = match previous {
                _ if in_window => Phase::Live,
                Phase::Live if stale && jumped => Phase::Idle,
                Phase::Live => Phase::Exiting { since_ms: now_ms, lyric_s: lyric },
                Phase::Exiting { since_ms, .. } if now_ms - since_ms >= exit_ms() => Phase::Idle,
                other => other,
            };
            if let Phase::Exiting { since_ms, .. } = state.phase {
                leaving_until_ms = leaving_until_ms.min(since_ms + exit_ms());
            } else if previous != Phase::Idle && state.phase == Phase::Idle {
                // Drop finished exits, including those left far behind by a seek.
                self.windows.phases = None;
            }
            let sung = state.phase == Phase::Live && lyric >= line.start_s;
            if jumped || !sung {
                state.held_pulse = None;
            }
            if sung && line.instrumental && self.theme.instrumental_icon == crate::theme::InstrumentalIcon::Ring {
                moving |= self.ring_motion.moving(now_ms, 0.4);
            }
            if sung != state.sung {
                // Browsing dims even offscreen lines unless they are being sung.
                if self.windows.paint.as_ref().is_some_and(|w| w.scene.browsing) {
                    self.windows.paint = None;
                }
                state.sung = sung;
                if let Some(line_dom) = self.dom.as_ref().and_then(|d| d.lines.get(index)) {
                    let _ = line_dom.element.class_list().toggle_with_force("brs-sung", sung);
                }
            }
        }

        // Credits take the focus once the last line is over.
        let last_end = song.lines.iter().rev().find(|l| !l.instrumental).map(|l| l.end_s()).unwrap_or(f32::INFINITY);
        let focused = song.sync == SyncType::None || (self.started && scroll_time >= last_end);
        let target = if focused { 1.0 } else { 0.0 };
        let credits_duration = self.credits_theme(song, moment).as_deref().unwrap_or(&self.theme).credits_fade_s;
        if target != self.credits_focus.to {
            if focused {
                let _ = self.container.set_attribute("data-credits-focused", "true");
            } else {
                let _ = self.container.remove_attribute("data-credits-focused");
            }
            // A theme can colour the credits by the focus, as it does their opacity.

            let credits = self.measured.as_mut().and_then(|m| m.credits.as_mut());
            if self.theme.reduced_motion || credits_duration == 0.0 || song.sync == SyncType::None || credits.is_none()
            {
                self.credits_focus = Tween { from: target, to: target, since_ms: now_ms };
            } else {
                self.credits_focus.aim(target, now_ms, credits_duration, Easing::EASE_IN_OUT);
            }
            if let Some(credits) = credits {
                self.credits_color_from = credits.static_color;
            }
        }

        // Autoscroll.
        let scroll_top = self.scroll_top();
        if self.user_paused_until > 0.0 && now_ms >= self.user_paused_until {
            self.resume_autoscroll();
        }
        let following = self.user_paused_until <= now_ms;
        // Another song starts where its first scroll would put it, before it plays: left where the old
        // song was, it would glide there from the old song's place once it did.
        let fresh = self.on_page && self.fresh_song && self.measured.is_some() && !self.stage;
        if fresh {
            self.fresh_song = false;
            if song.no_lyrics || song.sync == SyncType::None {
                // Unsynced lyrics drift from the top, and a message stands at it.
                let start = self.host_top_in_scroll.max(0.0);
                if scroll_top > start + 0.5 {
                    self.write_scroll_top(start);
                }
            }
        }
        let synced = !song.no_lyrics && song.sync != SyncType::None;
        let first = fresh && synced;
        // Whether autoscroll moved this frame, which has the glide's start to draw.
        let mut committed = false;
        let credits_due = scroll_time >= last_end
            && self.measured.as_ref().and_then(|m| m.credits.as_ref()).is_some_and(|c| c.geometry.height > 0.);
        if self.on_page
            && (animating || first)
            && following
            && !self.stage
            && (self.started || self.autoscroll.force || first)
            && self.autoscroll.needs_plan(jumped || first, reached_new, credits_due, |i| {
                song.lines.get(i).is_some_and(|line| {
                    // Before both cutoffs tick() must keep this line, even if
                    // it no longer leads a duet. Read the live timing after edits.
                    let settings = &self.theme.settings;
                    let end = line.end_s();
                    scroll_time >= line.start_s - settings.early_scroll_consider_s
                        && scroll_time < end
                        && scroll_time < end - settings.lyric_ending_threshold_s
                })
            })
        {
            if let Some(measured) = &self.measured {
                let (lines, credits, params) = scroll::metrics(song, measured, &self.theme, self.host_top_in_scroll);
                if let Some(plan) = self.autoscroll.tick(
                    &lines,
                    credits,
                    scroll_time,
                    &params,
                    self.viewport,
                    scroll_top,
                    jumped || first,
                ) {
                    // Written first, so the glide starts from where the scroll landed: the browser
                    // rounds it, and may clamp it.
                    self.write_scroll_top(plan.to);
                    let landed = self.scroll_top();
                    let plan = scroll::Plan { to: landed, ..plan };
                    committed = true;
                    self.windows.paint = None;
                    if !first && self.tick_options.smooth_scroll && self.theme.animate_scroll {
                        let (before, after) = (self.canvas_top_at(scroll_top), self.canvas_top_at(landed));
                        let dpr = self.dpr;
                        let tops = lines.iter().chain(credits.iter()).map(|l| (l.top, l.height));
                        for (index, mut curve) in scroll::glides(
                            tops,
                            &plan,
                            scroll_top,
                            self.viewport.height,
                            now_ms,
                            |index, side, distance| {
                                self.theme.line_scroll.resolve(side, distance, |d| {
                                    song.lines.get(index).map_or_else(
                                        || crate::formula::Inputs {
                                            frame: moment.frame,
                                            distance: d,
                                            ..Default::default()
                                        },
                                        |line| crate::formula::Inputs::for_line(line, lyric, d, true, moment.frame),
                                    )
                                })
                            },
                        ) {
                            if let Some(line) = lines.get(index) {
                                let top = line.top - self.host_top_in_scroll;
                                curve.from +=
                                    scroll::pixel_shift(top - before, dpr) - scroll::pixel_shift(top - after, dpr);
                                self.lines[index].curves.push(curve);
                            } else {
                                self.credits_curves.push(curve);
                            }
                        }
                    }
                }
            }
        }

        // The distance effects follow the lines being sung, and give way while a reader scrolls.
        if let Some(followed) = self.autoscroll.followed_range() {
            // Earlier lines cannot be sung and are outside the followed range.
            let time = |index: usize| {
                if self.lines[index].sung {
                    LineTime::Sung
                } else if lyric < song.lines[index].start_s {
                    LineTime::Before
                } else {
                    LineTime::Over
                }
            };
            let (first, last) = if animating { effects_range(followed, first_possible, time) } else { followed };
            let to = (first as f32, last as f32);
            let focus = self.focus.get_or_insert_with(|| Focus { from: to, to, ..Focus::default() });
            if to != focus.to {
                let from = focus.at(now_ms);
                // They follow the sung lines to their next place as the sung line's glide does.
                let (duration_ms, easing) = self.theme.line_scroll.resolve(scroll::Side::Active, 0, |d| {
                    song.lines.get(first).map_or_else(Default::default, |line| {
                        crate::formula::Inputs::for_line(line, lyric, d, true, moment.frame)
                    })
                });
                *focus = Focus { from, to, start_ms: now_ms, duration_ms, easing };
            }
        }
        let wanted = if following { 1.0 } else { 0.0 };
        if wanted != self.effects.1 {
            let now = self.effect_strength(now_ms);
            self.effects = (now, wanted, now_ms);
        }
        let preplay = !self.started && self.theme.preplay_upcoming && !song.no_lyrics && song.sync != SyncType::None;
        let effects_on = !self.stage && (animating || preplay) && !self.theme.line_effects.is_empty();
        let focus = self.focus.unwrap_or_default();
        moving |= (effects_on || self.theme.animations.follow_distance()) && focus.moving(now_ms);
        moving |= effects_on && now_ms < self.effects.2 + EFFECTS_FADE_MS;
        // Lines other than the sung and hovered ones ease to the browsing opacity while the pointer
        // is over the lyrics or a reader scrolls.
        let has_browsing = !self.stage && !song.no_lyrics && self.theme.tracks_browsing();
        let browsing = has_browsing && (self.pointer.is_some() || !following);
        // Unsynced lyrics have nothing to follow, so they drift instead.
        if self.on_page
            && song.sync == SyncType::None
            && !song.no_lyrics
            && !self.stage
            && self.tick_options.passive_scroll
            && self.settings.passive_scroll_enabled
        {
            moving |= self.passive_scroll(song, playing, now_ms);
        }

        // The stage.
        if self.stage {
            moving |= self.place_stage(song, lyric, now_ms, jumped, animating);
        }

        // When playback is taking us forward, keep less behind us. Leaving three
        // screens of already sung lines resident can double (and copy) the whole
        // texture array in the middle of a glide just to prefetch the next line.
        let keep_above = if following && !self.stage && playing { PREFETCH_VIEWPORTS + 0.25 } else { EVICT_VIEWPORTS };
        let scene = Scene {
            canvas_top: if self.stage { 0.0 } else { self.canvas_top_at(self.scroll_top()) },
            height: self.canvas_size.1,
            keep_above,
            pointed: self.pointed_line(song, now_ms),
            browsing,
            animating,
            preplay,
            focus: focus.at(now_ms),
            effects: effects_on.then(|| if preplay { 1. } else { self.effect_strength(now_ms) }),
        };
        (scene, Pass { moving, leaving_until_ms, committed, ..Pass::over(self.lines.len()..0) })
    }

    fn credits_theme(&self, song: &Song, moment: Moment) -> Option<Box<Theme>> {
        let line = song.lines.last().filter(|_| self.theme.numeric.credits)?;
        self.theme.numeric.for_line(&self.theme, line, moment)
    }

    /// Draws every line in view, and returns until when it can be left to `follow` or alone, and
    /// whether something moves by the wall clock.
    fn redraw(&mut self, song: &Song, tick: &Tick, scene: Scene, mut pass: Pass) -> (Option<Hold>, bool) {
        // Retarget both hover transitions in the same pass if the
        // previous and new hit are still inside its line range.
        let visit = self.windows.paint.take().filter(|w| {
            scene.browsing == w.scene.browsing
                && scene.canvas_top == w.scene.canvas_top
                && scene.height == w.scene.height
                && scene.keep_above == w.scene.keep_above
                && (scene.pointed == w.scene.pointed
                    || [w.scene.pointed, scene.pointed].into_iter().flatten().all(|i| w.lines.contains(&i)))
        });
        let (visit, mut rows) = visit.map_or((0..self.lines.len(), Vec::new()), |w| (w.lines, w.rows));
        rows.clear();
        self.compositor.clear();
        if let Some(measured) = &self.measured {
            if let Some(mask) = self.theme.mask {
                self.gpu.set_mask_region(mask, scene.canvas_top, measured.content_height);
            }
            crate::backdrop::paint(
                &mut self.compositor.quads,
                &self.theme.typography.backdrop,
                [0., -scene.canvas_top, self.canvas_size.0, measured.content_height],
                1.,
            );
        }
        let before = self.compositor.quads.len();
        self.ink_queue.clear();
        let mut until = f32::INFINITY;
        for index in visit {
            let end = self.compositor.quads.len();
            if let Some((row, still_until)) = self.draw_line(song, tick, &scene, index, end..end, &mut pass) {
                until = until.min(still_until);
                rows.push(row);
            }
        }
        let rider_motion = self.draw_credits(song, tick, &scene, &mut pass);
        let entering = self.slide(tick.now_ms, scene.canvas_top);
        pass.moving |= entering.is_some();
        self.profile.lap(profile::Phase::Paint);
        if !self.riders.is_empty() {
            let ((credits_dy, opacity), tail_dy) = rider_motion;
            let dy = entering.unwrap_or_default();
            self.place_riders(credits_dy + dy, opacity, tail_dy + dy);
        }
        self.profile.lap(profile::Phase::Riders);

        // Pop the most important job first, even when scrolling backwards.
        self.ink_queue.sort_unstable_by_key(|&(i, visible)| (visible, self.lines[i].sung, std::cmp::Reverse(i)));
        self.submit(tick, (0, 0));
        let lines = pass.lines.start.min(pass.lines.end)..pass.lines.end;
        self.stats.resident = self.lines[lines.clone()].iter().filter(|l| l.texture.is_some()).count();
        let hold = self.hold(song, tick, &scene, &pass, until, rows.iter().any(|row| row.moving));
        self.windows.paint = Some(PaintWindow { scene, lines, rows, before, hold });
        (hold, pass.moving || pass.leaving_until_ms < f64::INFINITY)
    }

    /// Draws just the lines the song moves over the last frame, and returns what is left of `hold`, or
    /// `None` for a frame that has to be drawn in full instead.
    fn follow(&mut self, song: &Song, tick: &Tick, window: &mut PaintWindow, hold: Hold) -> Option<Hold> {
        self.profile.lap(profile::Phase::Update);
        self.compositor.restart();
        let mut pass = Pass::over(window.lines.clone());
        // Only a sung line's formulas can follow this while the theme has no effects by distance.
        window.scene.focus = self.focus.unwrap_or_default().at(tick.now_ms);
        let mut until = hold.until;
        let (mut at, mut first, mut end) = (window.before, None, 0);
        for row in &mut window.rows {
            if row.moving {
                first.get_or_insert(at);
                let over = at..at + row.quads;
                let drawn = self.draw_line(song, tick, &window.scene, row.line, over.clone(), &mut pass);
                if let Some((drawn, still_until)) = drawn {
                    until = until.min(still_until);
                    *row = drawn;
                } else {
                    pass.complete = false;
                }
                end = at + row.quads;
            }
            at += row.quads;
        }
        self.profile.lap(profile::Phase::Paint);
        if !pass.complete {
            return None;
        }
        self.submit(tick, (first.unwrap_or(end), self.compositor.quads.len() - end));
        let steady = !pass.moving && !self.compositor.crowded && self.gpu.can_hold();
        let moving = !steady || window.rows.iter().any(|row| row.moving);
        // Not from before this frame: a line may have come to rest in it.
        Some(Hold { from: tick.lyric, until: if steady { until } else { tick.lyric }, moving, ..hold })
    }

    /// Puts the scene on the screen, of which `kept` quads at either end are the last frame's.
    fn submit(&mut self, tick: &Tick, kept: (usize, usize)) {
        self.compositor.submit(&mut self.gpu, self.dpr, kept);
        self.drawn_ms = tick.now_ms;
        self.stats.quads = self.compositor.quads.len();
        self.stats.texture_bytes = self.gpu.page_bytes();
        self.profile.lap(profile::Phase::Submit);
    }

    /// How long only the lines that are `moving` need drawing after a full pass, if at all.
    fn hold(
        &mut self,
        song: &Song,
        tick: &Tick,
        scene: &Scene,
        pass: &Pass,
        still_until: f32,
        moving: bool,
    ) -> Option<Hold> {
        let theme = &self.theme;
        let steady = scene.animating
            && tick.playing
            && pass.complete
            && !pass.moving
            && !pass.committed
            && !self.compositor.crowded
            && self.gpu.can_hold()
            && self.settling_frames == 0
            && self.ink_queue.is_empty()
            // A formula can bring the song's time into any of these.
            && theme.numeric.line.is_empty()
            && !theme.numeric.credits
            && !(self.pointer.is_some() && self.hovers_credits())
            && (theme.lead_blur.is_none() || theme.lead_blur_timing.0 <= 0.)
            && !(scene.effects.is_some() && theme.line_effects.timed());
        if !steady {
            return None;
        }
        let events = self.windows.events.get_or_insert_with(|| hold::events(song, theme));
        let mut until = hold::uneventful(events, tick.lyric)?.min(still_until);
        if self.stage {
            until = until.min(self.windows.stage_time.end);
        }
        let paused_ms = if self.user_paused_until > 0. { self.user_paused_until } else { f64::INFINITY };
        let until_ms = pass.leaving_until_ms.min(paused_ms);
        Some(Hold { rate: tick.rate, from: tick.lyric, until, until_ms, moving })
    }

    /// Draws line `index` in place of the quads `over`. Returns what it drew, and until when that
    /// stands, or `None` for a line out of view.
    fn draw_line(
        &mut self,
        song: &Song,
        tick: &Tick,
        scene: &Scene,
        index: usize,
        over: Range<usize>,
        pass: &mut Pass,
    ) -> Option<(Row, f32)> {
        let &Tick { now_ms, lyric, playing, mut moment, .. } = tick;
        let &Scene { height: view_h, browsing, animating, .. } = scene;
        let has_browsing = !self.stage && !song.no_lyrics && self.theme.tracks_browsing();
        let tracks_hover = self.tracks_hover();
        let line = &song.lines[index];
        let Some(measured) = &self.measured else { return None };
        let layout = &measured.lines[index];
        let state = &mut self.lines[index];
        if state.settled
            && !self.stage
            && state.curves.is_empty()
            && state.phase == Phase::Idle
            && state.texture.is_some()
            && !state.needs_ink
            && !browsing
            && scene.pointed != Some(index)
            && index + 1 < song.lines.len()
        {
            // Most lines rest out of view, where all they have to do is stay built.
            let y = scene.rest(layout, self.dpr);
            if !scene.shows(layout, y) && !scene.distant(layout, y) {
                pass.keep(index);
                return None;
            }
        }
        let offset = scroll::offset(&mut state.curves, now_ms);
        if self.track_velocity && !self.stage && !state.curves.is_empty() {
            // Sample the same glide one millisecond ahead. A seek needs no prior frame.
            moment.frame.velocity = (offset - state.glide_offset(now_ms + 1.)) * 1000.;
        }
        let gliding = !state.curves.is_empty();
        pass.moving |= gliding;
        if index + 1 == song.lines.len() {
            pass.last_line_offset = offset;
        }
        let (y, mut opacity) = match self.stage_motion.get(index) {
            Some(motion) if self.stage => (motion.y(now_ms), motion.opacity(now_ms)),
            _ if self.stage => (0.0, 0.0),
            _ => (scene.rest(layout, self.dpr) + offset, 1.0),
        };
        let stage_opacity = opacity;
        let at = index as f32;
        let focus_lines = if self.stage {
            0.
        } else if scene.preplay {
            at + 1.
        } else if at < scene.focus.0 {
            at - scene.focus.0
        } else if at > scene.focus.1 {
            at - scene.focus.1
        } else {
            0.
        };
        moment.distance = focus_lines;
        let resolved = self.theme.numeric.for_line(&self.theme, line, moment);
        let theme = resolved.as_deref().unwrap_or(&self.theme);
        let scale_timing = theme.browsing_scale_timing;
        let browse_timing = theme.browsing_timing;
        let blur_timing = theme.browsing_blur_timing;
        let browsing_opacity = theme.line_opacity_browsing.filter(|_| !self.stage && !song.no_lyrics);
        let browsing_blur = theme.line_blur_browsing.filter(|_| !self.stage && !song.no_lyrics);
        // The line under the pointer eases to the theme's hover look.
        let hover = theme.line_hover;
        let target = if scene.pointed == Some(index) { 1.0 } else { 0.0 };
        state.hover.aim(target, now_ms, hover.duration_s, hover.easing);
        let hovered = if self.stage || song.no_lyrics || !tracks_hover {
            0.0
        } else {
            if state.hover.moving(now_ms, hover.duration_s) {
                pass.moving = true;
            }
            state.hover.at(now_ms, hover.duration_s, hover.easing)
        };
        let shadow_hover = if !theme.typography.hot_shadows.is_empty() && !self.stage && !theme.reduced_motion {
            let (duration, easing) = (theme.shadow_duration, theme.shadow_ease);
            state.shadow_hover.aim(target, now_ms, duration, easing);
            pass.moving |= state.shadow_hover.moving(now_ms, duration);
            state.shadow_hover.at(now_ms, duration, easing).clamp(0., 1.)
        } else {
            hovered.clamp(0., 1.)
        };
        let plate_progress = if tracks_hover
            && !theme.reduced_motion
            && (theme.hover_plate_scale != 1. || theme.hover_plate_scale_y != 1. || theme.hover_keyframe.is_some())
            && !self.stage
            && !song.no_lyrics
        {
            let (duration, easing) = (
                theme.hover_plate_duration,
                if theme.hover_keyframe.is_some() { crate::easing::Easing::Linear } else { theme.hover_plate_easing },
            );
            state.hover_plate.aim(target, now_ms, duration, easing);
            pass.moving |= state.hover_plate.moving(now_ms, duration);
            state.hover_plate.at(now_ms, duration, easing)
        } else {
            1.
        };
        if has_browsing {
            // The lines being sung now, not the ones autoscroll last followed, which stand
            // still while a reader has paused it. A line is live a little before it starts,
            // to prepare its animation; it is sung from its start.
            let target = if browsing && !state.sung { 1.0 } else { 0.0 };
            if theme.browsing_scale.is_some() && scale_timing.0 > 0.001 && !theme.reduced_motion {
                state.browse_scale.aim(f32::from(browsing), now_ms, scale_timing.0, scale_timing.1);
                pass.moving |= state.browse_scale.moving(now_ms, scale_timing.0);
            }
            state.browse.aim(target, now_ms, browse_timing.0, browse_timing.1);
            if browsing_blur.is_some() {
                state.browse_blur.aim(target, now_ms, blur_timing.0, blur_timing.1);
                pass.moving |= state.browse_blur.moving(now_ms, blur_timing.0);
            }
            if state.browse.moving(now_ms, browse_timing.0) {
                pass.moving = true;
            }
        }
        // Stage lines share the same floor, so screen distance alone
        // would prefetch the whole song. Keep outgoing fades to their end.
        let distant = if self.stage {
            !self.windows.stage_near.contains(&index) && opacity <= 0.
        } else {
            scene.distant(layout, y)
        };
        let easing = gliding
            || state.hover.moving(now_ms, hover.duration_s)
            || state.shadow_hover.moving(now_ms, theme.shadow_duration)
            || state.hover_plate.moving(now_ms, theme.hover_plate_duration)
            || state.browse_scale.moving(now_ms, scale_timing.0)
            || state.browse.moving(now_ms, browse_timing.0)
            || (browsing_blur.is_some() && state.browse_blur.moving(now_ms, blur_timing.0));
        state.settled = !easing && !browsing && target == 0.;
        if !distant || easing {
            pass.keep(index);
        }
        if distant {
            // A layout still to be drawn stays: a line is only measured once.
            state.previous = None;
            state.painted = Default::default();
            state.painted_for = None;
            if let Some(texture) = state.texture.take() {
                self.gpu.release(texture);
            }
            return None;
        }
        let mut look = LineLook::PLAIN;
        let mut rest_scale = theme.rest_scale;
        let mut scale_x = 1.;
        let mut weight = None;
        // Focus formulas only affect paint. Skip their evaluation for
        // offscreen lines, using the same visibility margin as drawing.
        let line_cues = theme.expression_strength > 0. && theme.line_effects.uses_cues();
        let in_view = y + layout.height + layout.font_px > 0. && y - layout.font_px < view_h;
        if let Some(strength) = scene.effects.filter(|_| in_view) {
            let effects = &theme.line_effects;
            // The last line has no next one to hand over to, so by time it is over when its words end.
            let until =
                if index + 1 < song.lines.len() { scroll::sung_until(song, index) } else { line.end_s() + 0.05 };
            let mut distance = LineDistance::new(focus_lines, line.start_s, until, lyric);
            distance.inputs = crate::formula::Inputs::for_line(line, lyric, focus_lines, line_cues, moment.frame);
            look = effects.at(distance).scaled(strength);
            if !line.instrumental {
                if let Some(width) = effects.scale_x.at(distance) {
                    scale_x += (width.clamp(0.25, 2.) - 1.) * strength;
                }
                weight = effects.weight.at(distance).map(|w| (w.clamp(100., 900.), strength));
            }
            if let Some(scale) = effects.scale_at(distance) {
                rest_scale += (scale - rest_scale) * strength;
            }
        }
        if !self.stage
            && lyric < line.start_s
            && (state.phase == Phase::Live || (playing && animating && theme.lead_blur_timing.0 > 0.))
        {
            look = theme.lead_in(look, line.start_s - lyric, state.phase == Phase::Live);
        }
        opacity *= look.opacity;
        let mut line_blur = look.blur;
        if self.stage {
            line_blur += stage::HANDOFF_BLUR_PX * (1. - stage_opacity);
        }
        if has_browsing {
            let share = state.browse.at(now_ms, browse_timing.0, browse_timing.1) * (1.0 - hovered);
            if share > 0.0 {
                if let Some(to) = browsing_opacity {
                    opacity += (to - opacity) * share;
                }
            }
            if let Some(to) = browsing_blur {
                let blur = state.browse_blur.at(now_ms, blur_timing.0, blur_timing.1) * (1. - hovered);
                line_blur += (to - line_blur) * blur;
            }
        }
        if hovered > 0.0 {
            if let Some(to) = hover.opacity {
                opacity += (to - opacity) * hovered;
            }
            if let Some(to) = hover.blur_px {
                line_blur += (to - line_blur) * hovered;
            }
        }
        let hover_scale = if let Some(scale) = theme.browsing_scale.filter(|_| has_browsing) {
            let share = if scale_timing.0 > 0.001 && !theme.reduced_motion {
                state.browse_scale.at(now_ms, scale_timing.0, scale_timing.1).clamp(0., 1.)
            } else {
                f32::from(browsing)
            };
            let pointer = if hover.scale.is_some() { hovered.clamp(0., 1.) } else { 0. };
            let base = share * (1. - pointer);
            let amount = base + pointer;
            if amount > 0. {
                ((base * scale + pointer * hover.scale.unwrap_or(scale)) / amount, amount)
            } else {
                (1., 0.)
            }
        } else {
            hover.scale.map(|to| (to, hovered)).unwrap_or((1., 0.))
        };
        let visible = opacity > 0.001 && scene.shows(layout, y);
        let near = y + layout.height > -view_h * PREFETCH_VIEWPORTS && y < view_h * (1.0 + PREFETCH_VIEWPORTS);
        if state.needs_ink || state.texture.is_none() && state.ink.as_ref().is_some_and(|i| !i.slots.is_empty()) {
            if !visible {
                if near && !pass.committed && self.settling_frames == 0 {
                    self.ink_queue.push((index, false));
                }
                return None;
            }
            if state.texture.is_some() && !self.stage {
                self.ink_queue.push((index, true));
            } else {
                // Never wait for an idle callback with nothing to show after a seek.
                self.profile.lap(profile::Phase::Paint);
                self.prepare_line(song, index, true, now_ms, None);
                self.profile.lap(profile::Phase::Raster);
            }
        }
        let state = &mut self.lines[index];
        // Faded out by a cue, a line comes back by one too.
        pass.complete &= visible || !(line_cues && in_view && scene.effects.is_some() && state.phase == Phase::Live);
        if !visible || state.texture.is_none() {
            pass.complete &= !visible || (!state.needs_ink && state.ink.as_ref().is_some_and(|l| l.slots.is_empty()));
            return None;
        }
        let theme = resolved.as_deref().unwrap_or(&self.theme);
        let line = state.previous.as_deref().unwrap_or(line);
        let Some(layout) = &mut state.ink else { return None };
        if state.media_epoch != Some(self.paint_epoch) {
            let glows = |layout: &LineLayout| layout.parts.iter().filter(|part| part.glow[3] > 0.).count();
            let before = glows(layout);
            self.media_paint.paint(layout, line, theme, song.no_lyrics);
            if glows(layout) != before {
                layout.time_motions(line, theme);
            }
            state.media_epoch = Some(self.paint_epoch);
        }
        let translation_dy = scroll::offset(&mut state.translation_curves, now_ms);
        pass.moving |= !state.translation_curves.is_empty();
        let translation_entry =
            decoration_entry(state.translated_ms + 1000. * theme.translation_delay_s as f64, now_ms, theme);
        let romanization_entry = decoration_entry(state.romanized_ms, now_ms, theme);
        if (translation_entry < 1.0 && line.translation.is_some())
            || (romanization_entry < 1.0 && (line.romanization.is_some() || line.rows.len() > 1))
        {
            pass.moving = true;
        }
        let x = self.bleed_left + layout.geometry.left;
        let placement = Placement {
            x: if self.stage { x } else { x + scroll::pixel_shift(x, self.dpr) },
            y,
            dpr: self.dpr,
            opacity,
            translation_dy,
            translation_entry,
            romanization_entry,
            hover_scale,
            hover_color: hover.color.map(|color| (color, hovered)),
            // An easing that overshoots moves the line, but no colour or shadow past its own.
            held_pulse: if browsing && state.sung && theme.pause_pulse_browsing && (line.instrumental || line.blank) {
                Some(*state.held_pulse.get_or_insert(lyric))
            } else {
                state.held_pulse = None;
                None
            },
            shadow_hover,
            hide_shadow: browsing && theme.hide_shadow_browsing,
            browsing_sung: browsing && state.sung,
            plate_progress,
            hovered: hovered.clamp(0.0, 1.0),
            tint: paint::Tint::new(look.sepia * (1. - hovered), look.hue * (1. - hovered)),
            saturate: if look.sepia != 0. || look.hue != 0. {
                look.saturate + (1. - look.saturate) * hovered
            } else {
                look.saturate
            },
            brightness: look.brightness,
            hdr: self.gpu.hdr(),
            rest_scale,
            scale_x,
            weight,
            snap: self.stage,
        };
        // Keep scrolling out of the atlas coordinates. Adding and then subtracting
        // a fractional glide would spoil byte-for-byte blur cache hits.
        let (dy, at) = if !placement.snap { (y, Placement { y: 0.0, ..placement }) } else { (0.0, placement) };
        let tracks = &theme.animations;
        let gap = match state.phase {
            _ if resolved.is_some() || moment.empty_elapsed.is_some() => None,
            Phase::Idle if tracks.follow_distance() && tracks.timed() => None,
            Phase::Idle if moment.sync != SyncType::None && layout.finishing(line, lyric) => None,
            Phase::Idle => Some(paint::resting_gap(line, lyric)),
            Phase::Live => layout.schedule.line_gap(lyric),
            Phase::Exiting { .. } => None,
        };
        let key = gap.map(|gap| PaintKey {
            epoch: self.paint_epoch,
            spot: state.texture.as_ref().unwrap().spot(),
            placement: at,
            distance: if tracks.follow_distance() { moment.distance } else { 0. },
            live: state.phase == Phase::Live,
            gap,
        });
        let painted = &mut state.painted;
        // The words of a line being sung each move in their own time.
        let (stale, mut until) = match gap {
            Some(_) if state.phase == Phase::Live => painted.look(&layout.schedule, lyric),
            _ => (false, Some(f32::INFINITY)),
        };
        let fits = key.is_some() && state.painted_for == key;
        if !fits || stale {
            let last = state.painted_for.take();
            let posed = state.phase == Phase::Live && last.zip(key).is_some_and(|(last, key)| key.same_poses(last));
            let frame = painted.frame(posed, line, layout, state.phase, moment, theme);
            if frame.update_exact(layout, &at) {
                self.profile.lap(profile::Phase::Paint);
                let texture = state.texture.take().unwrap();
                state.texture = self.raster.refresh_line(layout, self.dpr, &mut self.gpu, texture);
                self.profile.lap(profile::Phase::Raster);
            }
            let Some(texture) = &state.texture else {
                pass.complete = false;
                return None;
            };
            painted.paint(layout, at, frame, fits && layout.schedule.apart(), |quads| texture.place(quads));
            state.painted_for = key.map(|key| PaintKey { spot: texture.spot(), ..key });
            if gap.is_some() && state.phase == Phase::Live {
                let (some, whole) = painted.handing_over(!fits, line, layout, now_ms);
                until = until.filter(|_| !some);
                state.painted_for = state.painted_for.filter(|_| !whole);
            }
        }
        // Until when all of it stands.
        let still = gap.zip(until).map(|(gap, until)| gap.1.min(until));
        let upload = state.texture.as_ref().unwrap().upload;
        let quads = self.compositor.line(over, still.is_some(), upload, dy, line_blur, self.dpr, painted.layers());
        Some((
            Row { line: index, quads, moving: still.is_none(), placement: at, y: dy, blur: line_blur, moment },
            still.unwrap_or(f32::INFINITY),
        ))
    }

    /// Draws the credits after the lines. Returns how far they are from where the page has them and
    /// their opacity, and how far what follows the lines is.
    fn draw_credits(&mut self, song: &Song, tick: &Tick, scene: &Scene, pass: &mut Pass) -> ((f32, f32), f32) {
        let &Tick { now_ms, moment, .. } = tick;
        let &Scene { canvas_top, height: view_h, .. } = scene;
        let credits_theme = self.credits_theme(song, moment);
        let mut credits_motion = (0.0, 1.0);
        let mut tail_dy = pass.last_line_offset;
        if let Some(credits) = self.measured.as_mut().and_then(|m| m.credits.as_mut()) {
            let credits_index = song.lines.len();
            let (y, stage_opacity) = match self.stage_motion.get(credits_index) {
                Some(motion) if self.stage => (motion.y(now_ms), motion.opacity(now_ms)),
                _ if self.stage => (0.0, 0.0),
                _ => {
                    tail_dy = scroll::offset(&mut self.credits_curves, now_ms);
                    (credits.geometry.top + tail_dy - canvas_top, 1.0)
                }
            };
            if !self.credits_curves.is_empty() {
                pass.moving = true;
            }
            // The page stacks every row of the stage at its top.
            let laid_out = if self.stage { -self.credits_text_bottom } else { credits.geometry.top };
            credits_motion = (y + canvas_top - laid_out, if self.stage { stage_opacity } else { 1.0 });
            if stage_opacity > 0.001 && y + credits.geometry.height > 0.0 && y < view_h {
                if self.credits_texture.is_none() {
                    self.profile.lap(profile::Phase::Paint);
                    if let Some(canvas) = self.raster.draw_line(credits, self.dpr, &self.gpu) {
                        self.credits_texture = self.gpu.upload_line(canvas);
                    }
                    pass.complete &= self.credits_texture.is_some() || credits.slots.is_empty();
                    self.profile.lap(profile::Phase::Raster);
                }
                let appearance = credits_theme.as_deref().unwrap_or(&self.theme);
                let credits_duration = appearance.credits_fade_s;
                let eased = self.credits_focus.at(now_ms, credits_duration, Easing::EASE_IN_OUT);
                let hovered = !self.stage
                    && (appearance.credits_hover_color.is_some() || appearance.credits_hover_opacity.is_some())
                    && self.pointer.is_some_and(|(px, py)| {
                        let origin = self.container.get_bounding_client_rect();
                        let left = origin.left() as f32 + credits.geometry.left;
                        let top = origin.top() as f32 + canvas_top + y;
                        (left..left + credits.geometry.width).contains(&px)
                            && (top..top + credits.geometry.height).contains(&py)
                    });
                let (from, to) = (appearance.credits_opacity, appearance.credits_focused_opacity);
                let mut opacity = from + (to - from) * eased;
                let (a, b) = (self.credits_color_from, credits.static_color);
                let progress = if self.credits_focus.to == 1.0 { eased } else { 1.0 - eased };
                let mut color = std::array::from_fn(|i| a[i] + (b[i] - a[i]) * progress);
                if hovered {
                    opacity = appearance.credits_hover_opacity.unwrap_or(opacity);
                    color = appearance.credits_hover_color.unwrap_or(color);
                }
                pass.moving |= self.credits_focus.moving(now_ms, credits_duration);
                if let Some(texture) = &self.credits_texture {
                    let first = self.compositor.quads.len();
                    let opacity = if self.stage { stage_opacity * appearance.credits_focused_opacity } else { opacity };
                    let placement = Placement {
                        x: self.bleed_left + credits.geometry.left,
                        y,
                        dpr: self.dpr,
                        opacity,
                        translation_entry: 1.0,
                        romanization_entry: 1.0,
                        translation_dy: 0.0,
                        hover_scale: (1.0, 0.0),
                        hover_color: None,
                        held_pulse: None,
                        shadow_hover: 0.,
                        hide_shadow: false,
                        browsing_sung: false,
                        plate_progress: 1.,
                        hovered: 0.0,
                        tint: None,
                        saturate: 1.0,
                        brightness: 1.0,
                        hdr: false,
                        rest_scale: self.theme.rest_scale,
                        weight: None,
                        scale_x: 1.,
                        snap: false,
                    };
                    paint::paint_static(
                        &mut self.compositor.quads,
                        credits,
                        color,
                        placement,
                        self.theme.rest_scale,
                        &self.theme.typography,
                    );
                    let mut quads = self.compositor.quads.split_off(first);
                    texture.place(&mut quads);
                    let blur = if self.stage { stage::HANDOFF_BLUR_PX * (1. - stage_opacity) } else { 0. };
                    self.compositor.line(first..first, false, texture.upload, 0., blur, self.dpr, (&[], &quads, &[]));
                }
            }
        }
        (credits_motion, tail_dy)
    }
}

/// Where the audio is against a line: not reached yet, being sung, or past its live window.
#[derive(Clone, Copy, PartialEq, Debug)]
enum LineTime {
    Before,
    Sung,
    Over,
}

/// The lines the distance effects hold at distance 0: the ones autoscroll follows, minus those already
/// over, and before them any still being sung, since the scroll runs `--blyrics-scroll-timing-offset`
/// ahead of the audio.
fn effects_range(followed: (usize, usize), first_possible: usize, time: impl Fn(usize) -> LineTime) -> (usize, usize) {
    let first = (first_possible.min(followed.0)..followed.1)
        .find(|&i| match time(i) {
            LineTime::Sung => true,
            LineTime::Before => i >= followed.0,
            LineTime::Over => false,
        })
        .unwrap_or(followed.1);
    (first, followed.1)
}

/// How strongly the distance effects apply at `now_ms`: easing between `effects.0` and `effects.1`
/// since `effects.2`.
fn effect_strength(effects: (f32, f32, f64), now_ms: f64) -> f32 {
    let t = (((now_ms - effects.2) / EFFECTS_FADE_MS) as f32).clamp(0.0, 1.0);
    effects.0 + (effects.1 - effects.0) * crate::easing::Easing::EASE.at(t)
}

impl View {
    fn effect_strength(&self, now_ms: f64) -> f32 {
        effect_strength(self.effects, now_ms)
    }

    fn passive_time_at_scroll(&self, line_count: usize) -> f64 {
        let max = self.viewport.max_scroll;
        if max <= 0.0 {
            return 0.0;
        }
        let down = line_count as f64 * self.settings.passive_seconds_per_line as f64;
        (self.scroll_top() as f64 / max as f64).clamp(0., 1.) * down
    }

    /// Down the lyrics at a fixed pace per line, a pause at the bottom, a quick return to the top, a
    /// pause there, and again. Only playback time counts, and a reader's scroll is picked up from.
    fn passive_scroll(&mut self, song: &Song, playing: bool, now_ms: f64) -> bool {
        let settings = &self.settings;
        let max = self.viewport.max_scroll as f64;
        let down = song.lines.len() as f64 * settings.passive_seconds_per_line as f64;
        let last = self.passive.1.replace(now_ms);
        if !playing || max <= 0.0 || down <= 0.0 {
            self.passive.1 = None;
            return false;
        }
        if self.user_paused_until > now_ms {
            // Carry on from wherever the reader leaves it.
            self.passive.0 = self.passive_time_at_scroll(song.lines.len());
            return true;
        }
        self.passive.0 += last.map(|l| ((now_ms - l) / 1000.0).min(0.5)).unwrap_or(0.0);
        let target = scroll::passive(settings, self.passive.0, down, max);
        if (target as f32 - self.scroll_top()).abs() >= 0.5 {
            self.write_scroll_top(target as f32);
        }
        true
    }

    /// Moves each line toward where its role puts it, and reports the box around what is sung.
    /// Returns whether anything is still moving.
    fn place_stage(&mut self, song: &Song, lyric: f32, now_ms: f64, jumped: bool, animating: bool) -> bool {
        let Some(measured) = &self.measured else { return false };
        if animating && !jumped && self.windows.stage_time.contains(&lyric) {
            return now_ms < self.windows.stage_moving_until;
        }
        let (items, heights, gap) = stage::metrics(song, measured);
        // Unsynced lyrics have nothing to follow, so the stage stays empty.
        let (roles, interval) =
            if animating { stage::roles(&items, lyric) } else { (vec![Role::Queued; items.len()], 0.0..0.0) };
        self.windows.stage_time = interval;
        // Keep the next two entrances ready and the last two for a short rewind.
        let current = roles.iter().position(|r| *r == Role::Current).unwrap_or(0);
        self.windows.stage_near = current.saturating_sub(2)..current + 3;
        self.windows.paint = None;
        let remeasured = roles == self.stage_roles;
        if !remeasured {
            // As the DOM renderer marked them, for a host that styles or sizes around the sung line.
            if let Some(dom_) = &self.dom {
                let elements = dom_.lines.iter().map(|l| &l.element).chain(dom_.credits.iter());
                for (i, element) in elements.enumerate() {
                    if self.stage_roles.get(i) != roles.get(i) {
                        let name = match roles.get(i) {
                            Some(Role::Current) => "current",
                            Some(Role::Previous) => "previous",
                            Some(Role::Gone) => "gone",
                            _ => "queued",
                        };
                        dom::set_attr(element, "data-stage-role", name);
                    }
                }
            }
            self.stage_roles = roles.clone();
        }
        let last_y: Vec<f32> = self.stage_motion.iter().map(|m| m.to_y).collect();
        let rests = stage::targets(&roles, &heights, self.canvas_size.1, gap, &last_y);
        let instant = jumped || self.theme.reduced_motion || self.stage_motion.len() != items.len();
        if self.stage_motion.len() != items.len() {
            self.stage_motion = rests.iter().map(|&(y, _)| stage::Motion::at_rest(y, false)).collect();
        }
        let mut moving_until = f64::NEG_INFINITY;
        for ((motion, item), &(y, visible)) in self.stage_motion.iter_mut().zip(&items).zip(&rests) {
            // A line coming into view rises from just below the floor.
            if visible && !motion.visible && !instant {
                motion.from_y = y + gap;
                motion.to_y = y + gap;
            }
            // Nobody took or left the stage, so only a new layout can have moved a row: it holds still.
            if remeasured {
                motion.hold(y);
            }
            let credits_fade = (item.kind == stage::Kind::Credits).then_some(self.theme.credits_fade_s);
            motion.retarget(y, visible, now_ms, instant, credits_fade);
            moving_until = moving_until.max(motion.moving_until());
        }
        self.windows.stage_moving_until = moving_until;

        // The box around the sung lines, as the host draws a plate behind them.
        let scale = self.theme.active_scale;
        let inset = stage::ROW_INSET_EM * self.theme.typography.size;
        let area = roles
            .iter()
            .enumerate()
            .filter(|(i, role)| {
                matches!(role, Role::Current | Role::Previous)
                    && matches!(items[*i].kind, stage::Kind::Line | stage::Kind::Credits)
            })
            .filter_map(|(i, _)| {
                let layout = measured.lines.get(i).or(measured.credits.as_ref().map(|c| &c.geometry))?;
                let y = rests[i].0;
                let [start, end] = layout.stage_span.map_or([0., layout.width], |[a, b]| {
                    [(a - inset).max(-layout.left), (b + inset).min(layout.width + layout.left)]
                });
                let (w, h) = ((end - start) * scale, layout.height * scale);
                Some([
                    layout.left + layout.origin_x * (1.0 - scale) + start * scale,
                    y + layout.height * (1.0 - scale) / 2.0,
                    w,
                    h,
                ])
            })
            .reduce(|a, b| {
                let (x, y) = (a[0].min(b[0]), a[1].min(b[1]));
                [x, y, (a[0] + a[2]).max(b[0] + b[2]) - x, (a[1] + a[3]).max(b[1] + b[3]) - y]
            });
        if area != self.stage_area {
            self.stage_area = area;
            self.events.push(Event::StageLayout { area });
        }
        now_ms < moving_until
    }
}

const DECORATION_EASE: crate::easing::Easing = crate::easing::Easing::Bezier(0.25, 1.0, 0.5, 1.0);

fn decoration_entry(decorated_ms: f64, now_ms: f64, theme: &Theme) -> f32 {
    if theme.reduced_motion || !theme.animate_decoration_entry {
        return 1.0;
    }
    (((now_ms - decorated_ms) / (theme.decoration_duration_s as f64 * 1000.)) as f32).clamp(0.0, 1.0)
}

fn distance(rect: layout::Rect, x: f32, y: f32) -> f32 {
    // Joined runs may have very different widths. Measure to the nearest
    // advance on the baseline, excluding the rasterizer's extra ink margin.
    let dx = (rect.x - x).max(x - rect.right()).max(0.);
    let dy = rect.y + rect.h * 0.5 - y;
    dx * dx + dy * dy
}

fn install_stylesheet(doc: &web_sys::Document) {
    let Some(head) = doc.head() else { return };
    // A page can hold another build of this package, whose rules may differ.
    let sheets = head.children();
    let ours = |el: Element| el.id() == style::STYLE_ID && el.text_content().as_deref() == Some(style::CSS);
    if (0..sheets.length()).filter_map(|i| sheets.item(i)).any(ours) {
        return;
    }
    let el = element(doc, "style", "");
    el.set_id(style::STYLE_ID);
    el.set_text_content(Some(style::CSS));
    // First in the head, so every page stylesheet comes after it in the cascade.
    let _ = head.insert_before(&el, head.first_child().as_ref());
}

impl Drop for View {
    fn drop(&mut self) {
        self.release_textures();
        self.canvas.remove();
        self.container.remove();
        self.host.class_list().remove_2("brs-host", "brs-stage").ok();
    }
}

/// The player time that lights what starts at `start`, the lyrics lit `shift` seconds ahead of the
/// player: to the microsecond, off the f32 times underneath, and never so early that the player
/// reaches it a few nanoseconds before `start`.
fn seek_time(start: f32, shift: f64) -> f64 {
    let exact = start as f64 - shift;
    let nearest = (exact * 1e6).round() / 1e6;
    let time = if (nearest + shift) as f32 >= start { nearest } else { (exact * 1e6).ceil() / 1e6 };
    time.max(0.0)
}

pub fn event_detail(event: &Event) -> (&'static str, JsValue) {
    let detail = js_sys::Object::new();
    let name = match event {
        Event::DynamicRange(hdr) => {
            dom::set(&detail, "hdr", &JsValue::from_bool(*hdr));
            "braccato:dynamic-range"
        }
        Event::BackendChanged(backend) => {
            dom::set(&detail, "backend", &JsValue::from_str(backend));
            "braccato:backend"
        }
        Event::GpuError(message) => {
            dom::set(&detail, "phase", &"gpu".into());
            dom::set(&detail, "error", &JsValue::from_str(message));
            "braccato:error"
        }
        Event::LyricsLoaded { line_count, sync } => {
            dom::set(&detail, "lineCount", &JsValue::from(*line_count as u32));
            dom::set(&detail, "syncType", &JsValue::from_str(sync.as_str()));
            "braccato:lyrics-loaded"
        }
        Event::LineClick { time_s } => {
            dom::set(&detail, "timeS", &JsValue::from(*time_s));
            "braccato:line-click"
        }
        Event::ScrollState { user_scrolling } => {
            dom::set(&detail, "userScrolling", &JsValue::from(*user_scrolling));
            "braccato:scroll-state"
        }
        Event::StageLayout { area } => {
            let value = match area {
                Some([x, y, width, height]) => {
                    let rect = js_sys::Object::new();
                    for (key, v) in [("x", x), ("y", y), ("width", width), ("height", height)] {
                        dom::set(&rect, key, &JsValue::from(*v));
                    }
                    rect.into()
                }
                None => JsValue::NULL,
            };
            dom::set(&detail, "box", &value);
            "braccato:stage-layout"
        }
    };
    (name, detail.into())
}

#[cfg(test)]
mod tests {
    use super::{effects_range, seek_time, Tween};
    use crate::easing::Easing;

    #[test]
    fn phase_windows_cover_both_clocks_out_of_order_and_after_seeks() {
        use super::{song, LineState, Lyric, Phase, Windows};
        let lyrics = [(0., 12.), (5., 2.), (4., 2.), (9., 3.), (16., 3.)].map(|(start, duration)| Lyric {
            words: "words".into(),
            start_time_ms: start * 1000.,
            duration_ms: duration * 1000.,
            ..Lyric::default()
        });
        let song = song::build_song(&lyrics, &[], &Default::default(), &Default::default(), Default::default());
        let mut states: Vec<_> = lyrics.iter().map(|_| LineState::default()).collect();
        let mut windows = Windows::default();
        assert_eq!(windows.phase_lines(&song, &states, -4., -2.), 0..0);
        assert_eq!(windows.phase_lines(&song, &states, 0., 2.), 0..1);
        // A later line starts before its neighbour, exactly at the lookahead boundary.
        assert_eq!(windows.phase_lines(&song, &states, 2., 4.), 0..3);
        assert_eq!(windows.phase_lines(&song, &states, 9., 11.), 0..4);
        states[0].phase = Phase::Exiting { since_ms: 0., lyric_s: 13. };
        assert_eq!(windows.phase_lines(&song, &states, 18., 20.), 0..5);
        states[0].phase = Phase::Idle;
        windows.phases = None;
        assert_eq!(windows.phase_lines(&song, &states, 18., 20.), 4..5);
        let rewound = windows.phase_lines(&song, &states, 11., 13.);
        assert!(rewound.contains(&0) && rewound.contains(&3));
    }

    #[test]
    fn regression_a_line_still_sung_after_the_scroll_moves_on_stays_at_distance_0() {
        use super::LineTime::{Before, Over, Sung};
        // The scroll runs ahead of the audio, so it follows line 4 while line 3 is still sung.
        assert_eq!(effects_range((4, 4), 0, |i| [Over, Over, Over, Sung, Before, Before][i]), (3, 4));
        assert_eq!(effects_range((4, 4), 0, |i| [Over, Over, Over, Over, Sung, Before][i]), (4, 4));
    }

    #[test]
    fn regression_a_followed_line_lets_go_once_it_ends() {
        use super::LineTime::{Before, Over, Sung};
        // Line 3's background vocals end after line 4 starts, so the scroll followed both.
        assert_eq!(effects_range((3, 4), 0, |i| [Over, Over, Over, Sung, Sung, Before][i]), (3, 4));
        assert_eq!(effects_range((3, 4), 0, |i| [Over, Over, Over, Over, Sung, Before][i]), (4, 4));
        assert_eq!(effects_range((3, 4), 0, |i| [Over, Over, Over, Over, Over, Before][i]), (4, 4));
        // A followed line that has not started yet stays, even with nothing sung.
        assert_eq!(effects_range((3, 4), 0, |i| [Over, Over, Over, Over, Before, Before][i]), (4, 4));
        assert_eq!(effects_range((3, 5), 0, |i| [Over, Over, Over, Over, Before, Before][i]), (4, 5));
    }

    #[test]
    fn a_hover_reversed_midway_eases_back_from_where_it_was() {
        let mut hover = Tween::default();
        hover.aim(1.0, 0.0, 0.2, Easing::Linear);
        assert!((hover.at(100.0, 0.2, Easing::Linear) - 0.5).abs() < 1e-6);
        assert!(hover.moving(100.0, 0.2));
        hover.aim(0.0, 100.0, 0.2, Easing::Linear);
        assert!((hover.at(100.0, 0.2, Easing::Linear) - 0.5).abs() < 1e-6);
        assert!((hover.at(200.0, 0.2, Easing::Linear) - 0.25).abs() < 1e-6);
        assert_eq!(hover.at(400.0, 0.2, Easing::Linear), 0.0);
        assert!(!hover.moving(400.0, 0.2));
    }

    #[test]
    fn a_seek_time_is_the_round_time_that_lights_the_line() {
        let lead = 0.15_f32 as f64;
        // The lead trimmed off, as a host that shows the playhead as it is does, and left on.
        for (start, shift, expected) in [(2.0, lead - 0.15, 2.0), (1.85, lead - 0.15, 1.85), (2.0, lead, 1.85)] {
            let time = seek_time(start, shift);
            assert_eq!(time, expected);
            assert!((time + shift) as f32 >= start);
        }
        // Where the nearest microsecond is early, the next one.
        let (start, shift) = (312.47_f32, 0.115_f32 as f64 - 0.0287);
        let time = seek_time(start, shift);
        assert!((time + shift) as f32 >= start && time - (start as f64 - shift) < 1e-6);
    }
}
