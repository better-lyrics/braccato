use crate::*;
use hold::Wake;
use renderer::{TickOptions, View};
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};
use wasm_bindgen::prelude::*;
use web_sys::{Element, HtmlCanvasElement, HtmlElement, HtmlMediaElement};

/// Decode a size-checked web font once, before sharing the SFNT across views.
#[wasm_bindgen(js_name = decodeWebFont)]
pub fn decode_web_font(data: &[u8]) -> Result<Vec<u8>, JsValue> {
    layout::native::decode_web_font(data).ok_or_else(|| "Invalid or oversized WOFF2 font".into())
}

type IdleCallback = Closure<dyn FnMut(web_sys::IdleDeadline)>;
#[cfg(feature = "webgl")]
type FrameCallback = Closure<dyn FnMut(f64)>;

#[cfg(not(feature = "webgl"))]
#[wasm_bindgen(raw_module = "../js/commands.js")]
extern "C" {
    #[wasm_bindgen(js_name = frameCallback)]
    fn frame_callback(win: &web_sys::Window, run: &js_sys::Function) -> js_sys::Function;
}

#[cfg(not(feature = "webgl"))]
struct FrameCallback {
    callback: js_sys::Function,
    // The browser wrapper only borrows this closure.
    _run: Closure<dyn FnMut(f64, f64, f64)>,
}
type ResizeWatch = (web_sys::ResizeObserver, Closure<dyn FnMut()>);
type IntersectionWatch = (web_sys::IntersectionObserver, Closure<dyn FnMut(js_sys::Array)>);

struct Shared {
    /// The window the view is in. Its animation frames, not this module's window's, are the ones to
    /// draw on: a Picture-in-Picture window keeps getting frames while the tab behind it is hidden.
    win: web_sys::Window,
    /// `performance.now()` in that window.
    now: dom::Now,
    view: RefCell<View>,
    frame: RefCell<Option<FrameCallback>>,
    scheduled: Cell<Option<i32>>,
    /// Asks for the next frame when the last one said that nothing would move for a while.
    wake: RefCell<Option<Closure<dyn FnMut()>>>,
    waking: Cell<Option<i32>>,
    suspended: Cell<bool>,
    font_wait: Cell<u32>,
    release: RefCell<Option<Closure<dyn FnMut()>>>,
    release_id: Cell<Option<i32>>,
    /// A host or input change must paint even if a clock tick is already queued.
    dirty: Cell<bool>,
    idle: RefCell<Option<IdleCallback>>,
    idle_id: Cell<Option<u32>>,
    listeners: RefCell<Vec<Listener>>,
    media_listeners: RefCell<Vec<Listener>>,
    resize: RefCell<Option<ResizeWatch>>,
    on_page: RefCell<Option<IntersectionWatch>>,
    /// A `(resolution)` query for the device pixel ratio the view draws at, which reports when the
    /// ratio changes (zoom, another screen) so that frames need not read it.
    pixel_ratio: RefCell<Option<Listener>>,
    /// Set when that query fired: the next frame watches the new ratio. Not done in the listener,
    /// which would drop itself while running.
    rewatch_pixel_ratio: Cell<bool>,
}

/// An event listener kept alive for as long as it is attached.
struct Listener {
    target: web_sys::EventTarget,
    name: &'static str,
    closure: Closure<dyn FnMut(web_sys::Event)>,
}

impl Drop for Listener {
    fn drop(&mut self) {
        let _ = self.target.remove_event_listener_with_callback(self.name, self.closure.as_ref().unchecked_ref());
    }
}

fn listen(
    shared: &Rc<Shared>,
    target: &web_sys::EventTarget,
    name: &'static str,
    passive: bool,
    handler: impl Fn(&Rc<Shared>, web_sys::Event) + 'static,
) -> Listener {
    let weak: Weak<Shared> = Rc::downgrade(shared);
    let closure = Closure::<dyn FnMut(web_sys::Event)>::new(move |event: web_sys::Event| {
        if let Some(shared) = weak.upgrade() {
            handler(&shared, event);
        }
    });
    let options = web_sys::AddEventListenerOptions::new();
    options.set_passive(passive);
    let _ = target.add_event_listener_with_callback_and_add_event_listener_options(
        name,
        closure.as_ref().unchecked_ref(),
        &options,
    );
    Listener { target: target.clone(), name, closure }
}

impl Shared {
    // Reuse allocations across quick song changes. Keep at most one timer per
    // cleared view and cancel it even if the PiP window closes first.
    fn release_if_idle(self: &Rc<Self>) {
        if self.release_id.get().is_some() {
            return;
        }
        let mut release = self.release.borrow_mut();
        let callback = release.get_or_insert_with(|| {
            let weak = Rc::downgrade(self);
            Closure::new(move || {
                if let Some(shared) = weak.upgrade() {
                    shared.release_id.set(None);
                    let mut view = shared.view.borrow_mut();
                    if !view.has_song() {
                        view.gpu.release_idle_resources();
                        view.stats.texture_bytes = 0;
                        view.stats.resident = 0;
                    }
                }
            })
        });
        let id =
            self.win.set_timeout_with_callback_and_timeout_and_arguments_0(callback.as_ref().unchecked_ref(), 15_000);
        self.release_id.set(id.ok());
    }

    fn cancel_release(&self) {
        if let Some(id) = self.release_id.take() {
            self.win.clear_timeout_with_handle(id);
        }
    }

    fn wait_for_fonts(self: &Rc<Self>, failed: bool) {
        let ticket = self.font_wait.get().wrapping_add(1);
        self.font_wait.set(ticket);
        let view = self.view.borrow();
        if view.typesetter.has_fonts() || !view.has_song() {
            return;
        }
        if failed {
            dom::set_attr(&view.container, "data-waiting-for-fonts", "");
            return;
        }
        let _ = view.container.remove_attribute("data-waiting-for-fonts");
        let weak = Rc::downgrade(self);
        let reveal = Closure::once_into_js(move || {
            if let Some(shared) = weak.upgrade().filter(|s| s.font_wait.get() == ticket) {
                let view = shared.view.borrow();
                if view.has_song() && !view.typesetter.has_fonts() {
                    dom::set_attr(&view.container, "data-waiting-for-fonts", "");
                }
            }
        });
        let _ = self.win.set_timeout_with_callback_and_timeout_and_arguments_0(reveal.unchecked_ref(), 400);
    }

    fn request_frame(self: &Rc<Self>) {
        self.dirty.set(true);
        self.schedule();
    }

    fn cancel_work(&self) {
        if let Some(id) = self.scheduled.take() {
            let _ = self.win.cancel_animation_frame(id);
        }
        if let Some(id) = self.waking.take() {
            self.win.clear_timeout_with_handle(id);
        }
        if let Some(id) = self.idle_id.take() {
            self.win.cancel_idle_callback(id);
        }
    }

    fn schedule(self: &Rc<Self>) {
        if self.suspended.get() || self.scheduled.get().is_some() {
            return;
        }
        if let Some(id) = self.waking.take() {
            self.win.clear_timeout_with_handle(id);
        }
        let frame = self.frame.borrow();
        if let Some(closure) = frame.as_ref() {
            #[cfg(feature = "webgl")]
            let callback = closure.as_ref().unchecked_ref();
            #[cfg(not(feature = "webgl"))]
            let callback = &closure.callback;
            if let Ok(id) = self.win.request_animation_frame(callback) {
                self.scheduled.set(Some(id));
            }
        }
    }

    /// Has the next frame drawn after `at_ms`, or right away if that is too close to sleep until.
    fn sleep(self: &Rc<Self>, at_ms: f64) {
        let delay = at_ms - self.now.ms();
        if self.suspended.get() || self.scheduled.get().is_some() {
            return;
        }
        let id = self.wake.borrow().as_ref().filter(|_| delay >= 1.0).and_then(|wake| {
            let wake = wake.as_ref().unchecked_ref();
            self.win.set_timeout_with_callback_and_timeout_and_arguments_0(wake, delay as i32).ok()
        });
        match id {
            Some(id) => self.waking.set(Some(id)),
            None => self.schedule(),
        }
    }

    fn run_frame(self: &Rc<Self>, now_ms: f64, started: f64, wall_ms: Option<f64>) {
        self.scheduled.set(None);
        self.view.borrow_mut().profile.begin();
        let wake = self.view.borrow_mut().frame_at(now_ms, !self.dirty.take(), wall_ms);
        {
            let mut view = self.view.borrow_mut();
            let spent = self.now.ms() - started;
            view.stats.frames += 1;
            view.stats.cpu_ms = if view.stats.frames == 1 { spent } else { view.stats.cpu_ms * 0.95 + spent * 0.05 };
            view.stats.max_cpu_ms = view.stats.max_cpu_ms.max(spent);
        }
        if self.view.borrow_mut().take_built() {
            self.observe_layout();
        }
        self.flush_events();
        if self.rewatch_pixel_ratio.take() {
            self.watch_pixel_ratio();
        }
        self.view.borrow_mut().profile.end();
        if self.view.borrow().has_idle_work() && self.idle_id.get().is_none() {
            let idle = self.idle.borrow();
            if let Some(callback) = idle.as_ref() {
                let options = web_sys::IdleRequestOptions::new();
                options.set_timeout(16);
                match self.win.request_idle_callback_with_options(callback.as_ref().unchecked_ref(), &options) {
                    Ok(id) => self.idle_id.set(Some(id)),
                    // Without requestIdleCallback, finish at most one line per frame.
                    Err(_) => {
                        if self.view.borrow_mut().prepare_idle(None) {
                            self.request_frame();
                        }
                    }
                }
            }
        }
        match wake {
            Wake::Next => self.schedule(),
            Wake::At(ms) => self.sleep(ms),
            Wake::Idle => {}
        }
    }

    /// Watches the window's current device pixel ratio for a change.
    fn watch_pixel_ratio(self: &Rc<Self>) {
        let query = format!("(resolution: {}dppx)", self.win.device_pixel_ratio());
        let Ok(Some(list)) = self.win.match_media(&query) else { return };
        let listener = listen(self, &list.unchecked_into(), "change", true, |shared, _| {
            shared.view.borrow_mut().pixel_ratio_changed = true;
            shared.rewatch_pixel_ratio.set(true);
            shared.request_frame();
        });
        *self.pixel_ratio.borrow_mut() = Some(listener);
    }

    fn observe_layout(&self) {
        let resize = self.resize.borrow();
        let Some((observer, _)) = resize.as_ref() else { return };
        observer.disconnect();
        let view = self.view.borrow();
        observer.observe(&view.host);
        if let Some(scroller) = &view.scroller {
            observer.observe(scroller);
        }
        for element in view.observed_elements() {
            observer.observe(&element);
        }
    }

    /// Dispatched outside the view's borrow, so a listener may call back into the renderer.
    fn flush_events(&self) {
        let (host, events) = {
            let mut view = self.view.borrow_mut();
            (view.host.clone(), std::mem::take(&mut view.events))
        };
        for event in &events {
            let (name, detail) = renderer::event_detail(event);
            let init = web_sys::CustomEventInit::new();
            init.set_bubbles(true);
            init.set_composed(true);
            init.set_detail(&detail);
            if let Ok(custom) = web_sys::CustomEvent::new_with_event_init_dict(name, &init) {
                let _ = host.dispatch_event(&custom);
            }
        }
    }
}

#[wasm_bindgen]
pub struct Renderer {
    shared: Rc<Shared>,
}

#[wasm_bindgen]
impl Renderer {
    /// Builds the view inside `host`.
    #[wasm_bindgen(constructor)]
    pub fn new(host: HtmlElement) -> Result<Renderer, JsValue> {
        let view = View::new(host.clone()).map_err(|e| JsValue::from_str(&e))?;
        let win = view.win.clone();
        let document = host.owner_document().ok_or("Missing renderer document")?;
        let shared = Rc::new(Shared {
            win: win.clone(),
            now: dom::Now::of(&win),
            view: RefCell::new(view),
            frame: RefCell::new(None),
            scheduled: Cell::new(None),
            wake: RefCell::new(None),
            waking: Cell::new(None),
            suspended: Cell::new(document.hidden()),
            font_wait: Cell::new(0),
            release: RefCell::new(None),
            release_id: Cell::new(None),
            dirty: Cell::new(true),
            idle: RefCell::new(None),
            idle_id: Cell::new(None),
            listeners: RefCell::new(Vec::new()),
            media_listeners: RefCell::new(Vec::new()),
            resize: RefCell::new(None),
            on_page: RefCell::new(None),
            pixel_ratio: RefCell::new(None),
            rewatch_pixel_ratio: Cell::new(false),
        });
        let weak = Rc::downgrade(&shared);
        // The standalone WebGL fallback has no imports from the WebGPU command module.
        #[cfg(feature = "webgl")]
        let callback = Closure::new(move |now: f64| {
            if let Some(shared) = weak.upgrade() {
                shared.run_frame(now, shared.now.ms(), None);
            }
        });
        #[cfg(not(feature = "webgl"))]
        let callback = {
            let run = Closure::new(move |now: f64, started: f64, wall_ms: f64| {
                if let Some(shared) = weak.upgrade() {
                    shared.run_frame(now, started, Some(wall_ms));
                }
            });
            FrameCallback { callback: frame_callback(&win, run.as_ref().unchecked_ref()), _run: run }
        };
        *shared.frame.borrow_mut() = Some(callback);

        let weak = Rc::downgrade(&shared);
        *shared.wake.borrow_mut() = Some(Closure::new(move || {
            if let Some(shared) = weak.upgrade() {
                shared.waking.set(None);
                shared.schedule();
            }
        }));

        let weak = Rc::downgrade(&shared);
        *shared.idle.borrow_mut() = Some(Closure::new(move |deadline: web_sys::IdleDeadline| {
            if let Some(shared) = weak.upgrade() {
                shared.idle_id.set(None);
                if shared.view.borrow_mut().prepare_idle(Some(&deadline)) {
                    shared.request_frame();
                }
            }
        }));

        {
            let weak = Rc::downgrade(&shared);
            shared.view.borrow_mut().gpu.start(Rc::new(move || {
                if let Some(shared) = weak.upgrade() {
                    shared.request_frame();
                }
            }));
        }
        let container: web_sys::EventTarget = shared.view.borrow().container.clone().into();
        let mut listeners = vec![listen(&shared, &container, "click", false, |shared, event| {
            // Unchecked casts: the event may come from another window's realm.
            let mouse: &web_sys::MouseEvent = event.unchecked_ref();
            let Some(target) = event.target().map(|t| t.unchecked_into::<Element>()) else { return };
            if !js_sys::Reflect::has(&target, &"closest".into()).unwrap_or(false) {
                return;
            }
            // A click from a keyboard or a script counts no presses and has no position.
            let client = dom::get(&event, "detail")
                .as_f64()
                .filter(|presses| *presses > 0.0)
                .map(|_| (mouse.client_x() as f32, mouse.client_y() as f32));
            let seeked = shared.view.borrow_mut().on_click(&target, mouse.alt_key(), client);
            if seeked.is_some() {
                shared.flush_events();
                shared.request_frame();
            }
        })];
        // Host visibility and document visibility are independent. A visible
        // PiP document can keep rendering after the opener has gone to sleep.
        let target = document.clone().into();
        listeners.push(listen(&shared, &target, "visibilitychange", false, move |shared, _| {
            let hidden = document.hidden();
            shared.suspended.set(hidden);
            if hidden {
                shared.cancel_work();
            } else {
                shared.request_frame();
            }
        }));
        listeners.push(listen(&shared, &container, "keydown", false, |shared, event| {
            let Some(key) = dom::get(&event, "key").as_string() else {
                return;
            };
            if !matches!(key.as_str(), "Enter" | " ") {
                return;
            }
            let Some(target) = event.target().map(|el| el.unchecked_into::<Element>()) else {
                return;
            };
            if !target.class_list().contains("blyrics--line") || !target.has_attribute("tabindex") {
                return;
            }
            event.prevent_default();
            event.stop_propagation();
            if dom::get(&event, "repeat").as_bool() == Some(true) {
                return;
            }
            if shared.view.borrow_mut().on_click(&target, false, None).is_some() {
                shared.flush_events();
                shared.request_frame();
            }
        }));
        // Where the pointer is, for the theme's hover look. A touch has no hover: its move comes
        // with the tap and would leave the line looking hovered.
        listeners.push(listen(&shared, &container, "pointermove", false, |shared, event| {
            if dom::get(&event, "pointerType").as_string().as_deref() == Some("touch") {
                return;
            }
            let mouse: &web_sys::MouseEvent = event.unchecked_ref();
            let client = (mouse.client_x() as f32, mouse.client_y() as f32);
            if shared.view.borrow_mut().set_pointer(Some(client)) {
                shared.request_frame();
            }
        }));
        for name in ["focusin", "focusout"] {
            listeners.push(listen(&shared, &container, name, false, move |shared, event| {
                let index = event
                    .target()
                    .and_then(|t| t.dyn_into::<Element>().ok())
                    .filter(|el| name == "focusin" && el.matches(":focus-visible").unwrap_or(false))
                    .and_then(|el| el.closest("[data-line-number]").ok().flatten())
                    .and_then(|el| el.get_attribute("data-line-number")?.parse().ok());
                shared.view.borrow_mut().keyboard_focus = index;
                shared.request_frame();
            }));
        }
        listeners.push(listen(&shared, &container, "pointerleave", false, |shared, _| {
            if shared.view.borrow_mut().set_pointer(None) {
                shared.request_frame();
            }
        }));
        for query in ["(dynamic-range: high)", "(forced-colors: active)", "(prefers-reduced-motion: reduce)"] {
            if let Ok(Some(list)) = win.match_media(query) {
                listeners.push(listen(&shared, &list.unchecked_into(), "change", true, |shared, _| {
                    shared.view.borrow_mut().invalidate_layout();
                    shared.request_frame();
                }));
            }
        }
        listeners.push(listen(&shared, &win.clone().into(), "resize", true, |shared, _| {
            shared.view.borrow_mut().relayout(true);
            shared.request_frame();
        }));
        *shared.listeners.borrow_mut() = listeners;
        shared.watch_pixel_ratio();

        let weak = Rc::downgrade(&shared);
        let on_resize = Closure::<dyn FnMut()>::new(move || {
            if let Some(shared) = weak.upgrade() {
                shared.view.borrow_mut().resized = true;
                shared.request_frame();
            }
        });
        if let Ok(observer) = web_sys::ResizeObserver::new(on_resize.as_ref().unchecked_ref()) {
            observer.observe(&host);
            *shared.resize.borrow_mut() = Some((observer, on_resize));
        }

        // Whether the page shows the lines at all, reported on change rather than polled.
        let weak = Rc::downgrade(&shared);
        let on_page = Closure::<dyn FnMut(js_sys::Array)>::new(move |entries: js_sys::Array| {
            let Some(shared) = weak.upgrade() else { return };
            let Some(entry) = entries.iter().last() else { return };
            let visible = dom::get(&entry, "isIntersecting").as_bool().unwrap_or(true);
            shared.view.borrow_mut().set_on_page(visible);
            if visible {
                shared.request_frame();
            }
        });
        if let Ok(observer) = web_sys::IntersectionObserver::new(on_page.as_ref().unchecked_ref()) {
            observer.observe(&shared.view.borrow().container);
            *shared.on_page.borrow_mut() = Some((observer, on_page));
        }

        let renderer = Renderer { shared };
        renderer.set_scroll_element(None);
        Ok(renderer)
    }

    #[wasm_bindgen(js_name = prepareLyrics)]
    pub fn prepare_lyrics(
        &self,
        input: js_sys::Array,
        language: Option<String>,
        deadline: &web_sys::IdleDeadline,
    ) -> Result<bool, JsValue> {
        self.shared.view.borrow_mut().prepare_lyrics(input, language, deadline)
    }

    #[wasm_bindgen(js_name = cancelPreparation)]
    pub fn cancel_preparation(&self) {
        self.shared.view.borrow_mut().cancel_preparation();
    }

    /// The song. `lyrics` is a `Lyric[]`, `options` a `{ noLyrics?, language?, songwriters?, songKey?, slide? }`.
    /// Returns whether it is another song rather than lyrics swapped into the one on screen, so a
    /// caller whose last snapshot was the old song's can forget it with `resetClock`.
    #[wasm_bindgen(js_name = setLyrics)]
    pub fn set_lyrics(&self, lyrics: JsValue, options: JsValue) -> Result<bool, JsValue> {
        let options: model::LyricsOptions = if options.is_null() || options.is_undefined() {
            Default::default()
        } else {
            serde_wasm_bindgen::from_value(options)?
        };
        let prepared = self.shared.view.borrow_mut().take_prepared(&lyrics, &options);
        let (lyrics, song) = match prepared {
            Some(ready) => ready,
            None if lyrics.is_null() || lyrics.is_undefined() => (Vec::new(), None),
            None => (serde_wasm_bindgen::from_value(lyrics)?, None),
        };
        self.shared.cancel_release();
        let other_song = self.shared.view.borrow_mut().set_lyrics(lyrics, options, song);
        self.shared.wait_for_fonts(false);
        self.observe_after_change();
        Ok(other_song)
    }

    #[wasm_bindgen(getter,js_name=fontCount)]
    pub fn font_count(&self) -> usize {
        self.shared.view.borrow().typesetter.font_count()
    }

    #[wasm_bindgen(js_name=missingDictionaries)]
    pub fn missing_dictionaries(&self, text: &str) -> Vec<String> {
        self.shared.view.borrow().typesetter.dictionaries.missing(text)
    }

    #[wasm_bindgen(js_name=addDictionary)]
    pub fn add_dictionary(&self, name: &str, bytes: Box<[u8]>) -> Result<(), JsValue> {
        let mut view = self.shared.view.borrow_mut();
        view.typesetter.dictionaries.insert(name, bytes)?;
        view.typesetter.clear();
        view.fonts_changed();
        drop(view);
        self.shared.request_frame();
        Ok(())
    }

    /// Install ordered SFNT fonts. An empty array pauses layout until fonts arrive.
    #[wasm_bindgen(js_name=setFonts)]
    pub fn set_fonts(
        &self,
        files: js_sys::Array,
        prefer_catalog: Option<bool>,
        failed: Option<bool>,
    ) -> Result<(), JsValue> {
        let mut fonts = if files.length() == 0 {
            layout::native::Typesetter::default()
        } else {
            let mut bytes = vec![];
            let mut total = 0u64;
            for file in files.iter() {
                let data = file
                    .dyn_into::<js_sys::Uint8Array>()
                    .map_err(|_| JsValue::from_str("Expected Uint8Array fonts"))?;
                total += data.length() as u64;
                if total > 64 * 1024 * 1024 {
                    return Err("Font budget exceeded".into());
                }
                bytes.push(data.to_vec());
            }
            let mut fonts = layout::native::Typesetter::new(bytes).ok_or("Invalid font (expected TTF/OTF)")?;
            fonts.prefer_catalog = prefer_catalog.unwrap_or_default();
            fonts
        };
        let mut view = self.shared.view.borrow_mut();
        if !fonts.has_fonts() {
            // Nothing can be drawn from here on, so put the whole image back on its canvas first.
            view.gpu.redraw();
            view.frame(self.shared.now.ms(), false);
        }
        fonts.dictionaries = std::mem::take(&mut view.typesetter.dictionaries);
        view.typesetter = fonts;
        view.fonts_changed();
        drop(view);
        self.shared.wait_for_fonts(failed.unwrap_or_default());
        self.shared.request_frame();
        Ok(())
    }

    /// A theme stylesheet: `--blyrics-*` custom properties, and `blyrics-key = value;` settings in its comments.
    #[wasm_bindgen(js_name = setTheme)]
    pub fn set_theme(&self, css: &str) {
        self.shared.view.borrow_mut().set_theme(css);
        self.shared.request_frame();
    }

    #[wasm_bindgen(js_name=setProgram)]
    pub fn set_program(&self, css: &str, input: JsValue) -> Result<(), JsValue> {
        #[derive(serde::Deserialize)]
        struct Input {
            rules: Vec<crate::program::Rule>,
            #[serde(default)]
            viewport: Vec<String>,
            host: crate::program::Host,
            sync: String,
            playing: bool,
            #[serde(default)]
            values: crate::program::Properties,
        }
        let input: Input = serde_wasm_bindgen::from_value(input)?;
        let sync = match input.sync.as_str() {
            "richsync" => crate::model::SyncType::Richsync,
            "synced" => crate::model::SyncType::Synced,
            _ => crate::model::SyncType::None,
        };
        let source = crate::program::ThemeSource { rules: input.rules, ..Default::default() };
        let select = |hdr| {
            let mut program = source.select_matching(sync, input.playing, input.host.fullscreen, hdr, |term| {
                input.viewport.iter().any(|v| v == term)
            });
            program.values.extend(input.values.clone());
            program
        };
        let alternate = source
            .rules
            .iter()
            .any(|rule| rule.conditions.iter().any(|s| matches!(s.as_str(), "hdr" | "sdr")))
            .then(|| select(true));
        self.shared.view.borrow_mut().set_program(css, select(false), input.host, alternate);
        self.shared.request_frame();
        Ok(())
    }

    #[wasm_bindgen(getter,js_name=fontFamily)]
    pub fn font_family(&self) -> String {
        self.shared.view.borrow().font_property("--blyrics-font-family")
    }

    #[wasm_bindgen(getter,js_name=fontWeight)]
    pub fn font_weight(&self) -> String {
        self.shared.view.borrow().font_property("--blyrics-font-weight")
    }

    /// Drives the clock by hand, when no media element is bound.
    #[wasm_bindgen(js_name = setTime)]
    pub fn set_time(&self, seconds: f64, playing: bool) {
        self.shared.view.borrow_mut().set_time(seconds, playing);
        self.shared.request_frame();
    }

    /// Binds a media element as the clock, or unbinds with `null`.
    #[wasm_bindgen(js_name = setMedia)]
    pub fn set_media(&self, media: Option<HtmlMediaElement>) {
        self.shared.media_listeners.borrow_mut().clear();
        if let Some(media) = &media {
            let target: web_sys::EventTarget = media.clone().into();
            let listeners =
                ["play", "pause", "ended", "seeking", "seeked", "ratechange", "timeupdate", "loadedmetadata"]
                    .into_iter()
                    .map(|name| {
                        listen(&self.shared, &target, name, true, move |shared, _| {
                            let mut view = shared.view.borrow_mut();
                            view.media_changed();
                            if name == "play" {
                                view.resume_autoscroll();
                            }
                            drop(view);
                            shared.request_frame();
                        })
                    })
                    .collect();
            *self.shared.media_listeners.borrow_mut() = listeners;
        }
        let mut view = self.shared.view.borrow_mut();
        view.media = media;
        view.media_changed();
        drop(view);
        self.shared.request_frame();
    }

    /// The element autoscroll moves. `null` finds the nearest scrolling ancestor.
    #[wasm_bindgen(js_name = setScrollElement)]
    pub fn set_scroll_element(&self, element: Option<Element>) {
        let host = self.shared.view.borrow().host.clone();
        let scroller = element.or_else(|| nearest_scroller(&host));
        let target: web_sys::EventTarget = match &scroller {
            Some(el) => el.clone().into(),
            None => self.shared.win.clone().into(),
        };
        let listener = listen(&self.shared, &target, "scroll", true, |shared, _| {
            // What is drawn is placed by the scroll position, so any scroll is drawn again.
            shared.view.borrow().scroll_changed();
            if !shared.view.borrow().own_scroll_detection {
                shared.request_frame();
                return;
            }
            let now = shared.now.ms();
            shared.view.borrow_mut().on_scroll(now);
            shared.flush_events();
            shared.request_frame();
        });
        {
            let mut listeners = self.shared.listeners.borrow_mut();
            listeners.retain(|l| l.name != "scroll");
            listeners.push(listener);
        }
        if let (Some(el), Some((observer, _))) = (&scroller, self.shared.resize.borrow().as_ref()) {
            observer.observe(el);
        }
        let mut view = self.shared.view.borrow_mut();
        view.scroller = scroller;
        view.scroll_changed();
        view.invalidate_layout();
        drop(view);
        self.shared.request_frame();
    }

    /// `{ lyricOffset?, globalLyricOffset?, playbackRate?, smoothScroll?, passiveScrollEnabled? }`,
    /// offsets in seconds.
    #[wasm_bindgen(js_name = setTickOptions)]
    pub fn set_tick_options(&self, options: JsValue) {
        let number = |key: &str, fallback: f64| dom::get(&options, key).as_f64().unwrap_or(fallback);
        let smooth = dom::get(&options, "smoothScroll").as_bool().unwrap_or(true);
        let passive = dom::get(&options, "passiveScrollEnabled").as_bool().unwrap_or(false);
        self.shared.view.borrow_mut().tick_options = TickOptions {
            lyric_offset_s: number("lyricOffset", 0.0),
            global_offset_s: number("globalLyricOffset", 0.0),
            richsync_trim_s: number("richsyncOffsetTrim", 0.0),
            line_trim_s: number("lineOffsetTrim", 0.0),
            rate: number("playbackRate", 1.0),
            smooth_scroll: smooth,
            passive_scroll: passive,
        };
        self.shared.request_frame();
    }

    /// `"stage"` shows only the lines being sung, at the bottom of the element; anything else scrolls.
    #[wasm_bindgen(js_name = setLayout)]
    pub fn set_layout(&self, layout: &str) {
        let mut view = self.shared.view.borrow_mut();
        let stage = layout == "stage";
        if view.stage != stage {
            view.stage = stage;
            view.rebuild();
        }
        drop(view);
        self.shared.request_frame();
    }

    /// Which decorations to show from the lyrics' own fields.
    #[wasm_bindgen(js_name = setDecorations)]
    pub fn set_decorations(&self, translations: bool, romanizations: bool) {
        let mut view = self.shared.view.borrow_mut();
        view.decorations = song::Decorations { translations, romanizations };
        view.rebuild();
        drop(view);
        self.shared.request_frame();
    }

    #[wasm_bindgen(js_name = resumeAutoscroll)]
    pub fn resume_autoscroll(&self) {
        self.shared.view.borrow_mut().resume_autoscroll();
        self.shared.flush_events();
        self.shared.request_frame();
    }

    /// Starts or stops profiling: GPU time, and each frame's CPU time by phase for `takeProfile()`.
    /// Returns whether the browser can time the GPU.
    #[wasm_bindgen(js_name = setProfiling)]
    pub fn set_profiling(&self, on: bool) -> bool {
        self.shared.view.borrow_mut().set_profiling(on)
    }

    /// The frames profiled since profiling started or this was last called, which it forgets:
    /// `{ fields, frames, gpu }`. `frames` holds one row of `fields.length` milliseconds per frame,
    /// the frame's total and then its phases. `gpu` holds the GPU milliseconds of the frames timed so
    /// far, which lag a few frames behind and are empty where the browser cannot time the GPU.
    #[wasm_bindgen(js_name = takeProfile)]
    pub fn take_profile(&self) -> JsValue {
        let mut view = self.shared.view.borrow_mut();
        let (frames, gpu) = view.take_profile();
        let fields = js_sys::Array::new();
        fields.push(&"total".into());
        for phase in profile::PHASES {
            fields.push(&phase.into());
        }
        let out = js_sys::Object::new();
        dom::set(&out, "fields", &fields);
        dom::set(&out, "frames", &js_sys::Float32Array::from(&frames[..]));
        dom::set(&out, "layouts", &JsValue::from(view.stats.layouts as f64));
        dom::set(&out, "gpu", &js_sys::Float32Array::from(&gpu[..]));
        out.into()
    }

    #[wasm_bindgen(getter, unchecked_return_type = "'webgpu' | 'webgl2' | null")]
    pub fn backend(&self) -> JsValue {
        self.shared.view.borrow().gpu.backend().map(JsValue::from_str).unwrap_or(JsValue::NULL)
    }

    /// `{ frames, cpuMs, maxCpuMs, maxIdleMs, gpuMs, quads, residentLines, textureBytes }`: averages over recent frames, and
    /// the slowest frame and idle slice since the last call.
    pub fn stats(&self) -> JsValue {
        let mut view = self.shared.view.borrow_mut();
        let max_cpu_ms = std::mem::take(&mut view.stats.max_cpu_ms);
        let out = js_sys::Object::new();
        dom::set(&out, "frames", &JsValue::from(view.stats.frames as f64));
        dom::set(&out, "layouts", &JsValue::from(view.stats.layouts as f64));
        dom::set(&out, "cpuMs", &JsValue::from(view.stats.cpu_ms));
        dom::set(&out, "backend", &view.gpu.backend().map(JsValue::from_str).unwrap_or(JsValue::NULL));
        dom::set(&out, "lineUploads", &JsValue::from(view.gpu.uploads as f64));
        dom::set(&out, "gpuGlyphs", &JsValue::from(view.gpu.glyph_instances as f64));
        dom::set(&out, "hdr", &JsValue::from(view.gpu.hdr()));
        dom::set(&out, "drawnFrames", &JsValue::from(view.gpu.drawn as f64));
        dom::set(&out, "maxCpuMs", &JsValue::from(max_cpu_ms));
        dom::set(&out, "maxIdleMs", &JsValue::from(std::mem::take(&mut view.stats.max_idle_ms)));
        dom::set(&out, "gpuMs", &view.gpu_ms().map(JsValue::from).unwrap_or(JsValue::NULL));
        dom::set(&out, "quads", &JsValue::from(view.stats.quads as u32));
        dom::set(&out, "residentLines", &JsValue::from(view.stats.resident as u32));
        dom::set(&out, "textureBytes", &JsValue::from(view.stats.texture_bytes as f64));
        out.into()
    }

    /// Measures the lines again on the next frame. With `settle`, lines the new measurement moves
    /// slide there, and the line in view holds still.
    pub fn relayout(&self, settle: Option<bool>) {
        self.shared.view.borrow_mut().relayout(settle.unwrap_or(false));
        self.shared.request_frame();
    }

    // -- For the `createLyricsRenderer` adapter in js/renderer.js --------------------------------

    /// A player snapshot: the time it showed, whether it was playing, and when it was read, as
    /// `Date.now()` (negative when it was not read off a player).
    #[wasm_bindgen(js_name = setSnapshot)]
    pub fn set_snapshot(&self, seconds: f64, playing: bool, event_ms: f64) {
        if self.shared.view.borrow_mut().set_snapshot(seconds, playing, event_ms) {
            self.shared.schedule();
        }
    }

    #[wasm_bindgen(js_name = resetClock)]
    pub fn reset_clock(&self) {
        if self.shared.view.borrow_mut().reset_clock() {
            self.shared.request_frame();
        }
    }

    /// Whether the host has the view off the screen. A hidden view draws nothing until shown.
    #[wasm_bindgen(js_name = setHidden)]
    pub fn set_hidden(&self, hidden: bool) {
        let was = std::mem::replace(&mut self.shared.view.borrow_mut().hidden, hidden);
        if was && !hidden {
            self.shared.request_frame();
        }
    }

    /// Moves the view into another element of the same document.
    #[wasm_bindgen(js_name = setHost)]
    pub fn set_host(&self, host: HtmlElement) {
        self.shared.view.borrow_mut().set_host(host);
        self.observe_after_change();
    }

    /// Hangs a translation on line `index`, or takes it off with `null`. Returns whether the line
    /// had one before.
    #[wasm_bindgen(js_name = hangTranslation)]
    pub fn hang_translation(&self, index: usize, text: Option<String>, language: Option<String>) -> bool {
        let value = text.map(|t| (t, language.unwrap_or_default()));
        let had = self.shared.view.borrow_mut().hang_translation(index, value);
        self.shared.request_frame();
        had
    }

    /// Hangs a romanization on line `index`, swept by `timed` (a `LyricPart[]`) if given, or takes
    /// it off with `null`. Returns whether the line had one before.
    #[wasm_bindgen(js_name = hangRomanization)]
    pub fn hang_romanization(&self, index: usize, text: Option<String>, timed: JsValue) -> Result<bool, JsValue> {
        let timed: Option<Vec<model::LyricPart>> =
            if timed.is_null() || timed.is_undefined() { None } else { Some(serde_wasm_bindgen::from_value(timed)?) };
        let value = text.map(|t| (t, timed));
        let had = self.shared.view.borrow_mut().hang_romanization(index, value);
        self.shared.request_frame();
        Ok(had)
    }

    #[wasm_bindgen(js_name = setLanguage)]
    pub fn set_language(&self, language: Option<String>) {
        self.shared.view.borrow_mut().set_language(language.filter(|l| !l.is_empty()));
        self.shared.request_frame();
    }

    /// Moves line `index`'s start, or with `part` one of its parts', to `start` seconds.
    #[wasm_bindgen(js_name = setStart)]
    pub fn set_start(&self, index: usize, part: Option<usize>, start: f32) {
        self.shared.view.borrow_mut().set_start(index, part, start);
        self.shared.request_frame();
    }

    /// `[start, duration]` in seconds of line `index`, or with `part` one of its parts, to the
    /// microsecond.
    pub fn timing(&self, index: usize, part: Option<usize>) -> Option<Vec<f64>> {
        let micro = |s: f32| (s as f64 * 1e6).round() / 1e6;
        self.shared.view.borrow().timing(index, part).map(|(start, duration)| vec![micro(start), micro(duration)])
    }

    /// `{ richsync, line }`: how far ahead of the player word-synced and line-synced lines light, in
    /// seconds. They are the theme's `--blyrics-richsync-timing-offset` and `--blyrics-timing-offset`
    /// as the lines resolve them, or the defaults (0.15 and 0.115) where it sets none, before the
    /// tick options' trims. Read once the lyrics are built.
    #[wasm_bindgen(js_name = timingOffsets, unchecked_return_type = "{ richsync: number; line: number }")]
    pub fn timing_offsets(&self) -> JsValue {
        let (richsync, line) = self.shared.view.borrow().timing_offsets();
        let micro = |s: f32| JsValue::from((s as f64 * 1e6).round() / 1e6);
        let out = js_sys::Object::new();
        dom::set(&out, "richsync", &micro(richsync));
        dom::set(&out, "line", &micro(line));
        out.into()
    }

    /// `[{ element, parts: string[] }]`, one per line, in order.
    #[wasm_bindgen(js_name = lineElements)]
    pub fn line_elements(&self) -> js_sys::Array {
        let out = js_sys::Array::new();
        for (element, line) in self.shared.view.borrow().line_elements() {
            let record = js_sys::Object::new();
            dom::set(&record, "element", element);
            let list = js_sys::Array::new();
            for part in &line.parts {
                list.push(&JsValue::from_str(&part.text));
            }
            dom::set(&record, "parts", &list);
            out.push(&record);
        }
        out
    }

    /// The index of the line `element` is, or -1.
    #[wasm_bindgen(js_name = lineIndex)]
    pub fn line_index(&self, element: &Element) -> i32 {
        self.shared.view.borrow().line_index(element).map(|i| i as i32).unwrap_or(-1)
    }

    /// Changes whenever the line elements do.
    #[wasm_bindgen(getter)]
    pub fn generation(&self) -> u32 {
        self.shared.view.borrow().generation
    }

    /// `"richsync"`, `"synced"` or `"none"`, and `"none"` with no song.
    #[wasm_bindgen(js_name = syncType)]
    pub fn sync_type(&self) -> String {
        self.shared.view.borrow().sync_type().map(|s| s.as_str()).unwrap_or("none").to_string()
    }

    #[wasm_bindgen(js_name = hasSong)]
    pub fn has_song(&self) -> bool {
        self.shared.view.borrow().has_song()
    }

    /// The container the lines are built in, which the host may add its own things to.
    #[wasm_bindgen(getter)]
    pub fn container(&self) -> HtmlElement {
        self.shared.view.borrow().container.clone()
    }

    /// Takes the lines off the screen and keeps the container. Returns whether there were any.
    #[wasm_bindgen(js_name = clearOnScreen)]
    pub fn clear_on_screen(&self) -> bool {
        let had = self.shared.view.borrow_mut().clear_on_screen();
        self.shared.release_if_idle();
        had
    }

    /// Drops the song and takes the container out of the page; `setLyrics` puts both back.
    pub fn clear(&self) {
        self.shared.view.borrow_mut().clear();
        self.shared.release_if_idle();
    }

    /// The host saw the reader scroll. Scrolls the renderer made itself are told apart and ignored.
    #[wasm_bindgen(js_name = noteScroll)]
    pub fn note_scroll(&self) {
        let now = self.shared.now.ms();
        self.shared.view.borrow_mut().on_scroll(now);
        self.shared.flush_events();
        self.shared.request_frame();
    }

    /// Whether lyrics may show in this area of the window, now or before a running scroll ends.
    pub fn covers(&self, left: f32, top: f32, right: f32, bottom: f32) -> bool {
        self.shared.view.borrow().covers(left, top, right, bottom)
    }

    /// The canvas the view draws on.
    #[wasm_bindgen(getter)]
    pub fn canvas(&self) -> HtmlCanvasElement {
        let mut view = self.shared.view.borrow_mut();
        if view.gpu.single_canvas() {
            view.frame(self.shared.now.ms(), false);
        }
        view.canvas.clone()
    }

    /// Match a snapshot request without handing out other views' live canvases.
    #[wasm_bindgen(js_name = ownsCanvas)]
    pub fn owns_canvas(&self, canvas: &HtmlCanvasElement) -> bool {
        self.shared.view.borrow().canvas.is_same_node(Some(canvas))
    }

    /// A copy of what the view shows now, on a 2D canvas the same size, styled like the view's: for
    /// a host that clones the page to animate it away, where a WebGPU canvas clones blank. The frame
    /// is drawn and copied in one go, while the drawing buffer still holds it.
    pub fn snapshot(&self) -> Option<HtmlCanvasElement> {
        let now = self.shared.now.ms();
        self.shared.view.borrow_mut().gpu.redraw();
        self.shared.view.borrow_mut().frame(now, false);
        let view = self.shared.view.borrow();
        let source = &view.canvas;
        let copy: HtmlCanvasElement = view.doc.create_element("canvas").ok()?.unchecked_into();
        copy.set_width(source.width());
        let skip = view.gpu.skipped_rows();
        copy.set_height(source.height() + skip);
        let _ = copy.set_attribute("style", &source.get_attribute("style").unwrap_or_default());
        copy.set_class_name(&source.class_name());
        // The page may have been cloned with the strips, whose rule in style.rs hides what they replace.
        let _ = copy.style().set_property_with_priority("content-visibility", "visible", "important");
        if skip != 0 {
            let _ = copy.style().remove_property("padding-top");
        }
        let context: web_sys::CanvasRenderingContext2d = copy.get_context("2d").ok()??.unchecked_into();
        context.draw_image_with_html_canvas_element(source, 0.0, skip as f64).ok()?;
        Some(copy)
    }

    /// Whether the view watches its scroll element for a reader scrolling (the default), or leaves
    /// it to the host to report scrolls through `noteScroll`.
    #[wasm_bindgen(js_name = setScrollDetection)]
    pub fn set_scroll_detection(&self, own: bool) {
        self.shared.view.borrow_mut().own_scroll_detection = own;
    }

    /// Sends any events waiting on the next frame now.
    #[wasm_bindgen(js_name = flushEvents)]
    pub fn flush_events(&self) {
        self.shared.flush_events();
    }

    fn observe_after_change(&self) {
        self.shared.observe_layout();
        self.shared.request_frame();
    }

    /// Detaches everything. The renderer is unusable afterwards.
    pub fn destroy(&self) {
        self.shared.cancel_release();
        self.shared.cancel_work();
        self.shared.idle.borrow_mut().take();
        self.shared.listeners.borrow_mut().clear();
        self.shared.media_listeners.borrow_mut().clear();
        if let Some((observer, _)) = self.shared.resize.borrow_mut().take() {
            observer.disconnect();
        }
        if let Some((observer, _)) = self.shared.on_page.borrow_mut().take() {
            observer.disconnect();
        }
        self.shared.frame.borrow_mut().take();
        self.shared.wake.borrow_mut().take();
    }
}

fn nearest_scroller(host: &HtmlElement) -> Option<Element> {
    let mut node: Option<Element> = Some(host.clone().into());
    while let Some(el) = node {
        let overflow = dom::computed_value(&el, "overflow-y");
        if overflow == "auto" || overflow == "scroll" {
            return Some(el);
        }
        node = el.parent_element();
    }
    None
}
