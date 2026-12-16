//! Everything a theme can change, read once per theme from the page's CSS.
//!
//! A theme is two things, as it was for the DOM renderer: `blyrics-key = value;` settings in the
//! comments of a stylesheet, and `--blyrics-*` custom properties the stylesheet sets. The custom
//! properties are read from the computed style of the layout container, so they cascade the usual
//! way. Colours are not read here: they are resolved per element during layout (see `layout.rs`), so
//! a selector that colours one word differently still works.

use crate::dom;
use crate::easing::Easing;
use crate::formula::{Inputs, Program};
use crate::layout::{read_color, Rgba};
use crate::scroll::{LineScrollTimings, Side, TIMED_DISTANCE};
use web_sys::Element;

/// A 2D transform made of translations and scales only, which is all the word and letter keyframes
/// use. Translations are kept in both em and px so they can be resolved against each word's size.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Motion {
    pub tx_em: f32,
    pub ty_em: f32,
    pub tx_px: f32,
    pub ty_px: f32,
    pub sx: f32,
    pub sy: f32,
}

impl Motion {
    pub const IDENTITY: Motion = Motion { tx_em: 0.0, ty_em: 0.0, tx_px: 0.0, ty_px: 0.0, sx: 1.0, sy: 1.0 };

    pub fn lerp(a: Motion, b: Motion, t: f32) -> Motion {
        let mix = |x: f32, y: f32| x + (y - x) * t;
        Motion {
            tx_em: mix(a.tx_em, b.tx_em),
            ty_em: mix(a.ty_em, b.ty_em),
            tx_px: mix(a.tx_px, b.tx_px),
            ty_px: mix(a.ty_px, b.ty_px),
            sx: mix(a.sx, b.sx),
            sy: mix(a.sy, b.sy),
        }
    }

    /// Composes `self` after `inner` (both about the same origin).
    pub fn then(self, inner: Motion) -> Motion {
        Motion {
            tx_em: self.tx_em + inner.tx_em * self.sx,
            ty_em: self.ty_em + inner.ty_em * self.sy,
            tx_px: self.tx_px + inner.tx_px * self.sx,
            ty_px: self.ty_px + inner.ty_px * self.sy,
            sx: self.sx * inner.sx,
            sy: self.sy * inner.sy,
        }
    }

    pub fn offset_px(&self, em: f32) -> (f32, f32) {
        (self.tx_em * em + self.tx_px, self.ty_em * em + self.ty_px)
    }

    /// Reads a CSS transform list of translate and scale functions, the way it composes: each
    /// function applies inside the ones before it. Anything else (rotations, matrices) is ignored.
    pub fn parse(text: &str) -> Motion {
        let mut motion = Motion::IDENTITY;
        let mut rest = text.trim();
        while let Some(open) = rest.find('(') {
            let name = rest[..open].trim();
            let Some(close) = rest[open..].find(')') else { break };
            let args: Vec<&str> = rest[open + 1..open + close].split(',').map(str::trim).collect();
            rest = &rest[open + close + 1..];
            let step = match name {
                "translateX" => translation(args.first(), None),
                "translateY" => translation(None, args.first()),
                "translate" => translation(args.first(), args.get(1)),
                "scaleX" => scale(number(args.first(), 1.0), 1.0),
                "scaleY" => scale(1.0, number(args.first(), 1.0)),
                "scale" => {
                    let x = number(args.first(), 1.0);
                    scale(x, number(args.get(1), x))
                }
                _ => Motion::IDENTITY,
            };
            motion = motion.then(step);
        }
        motion
    }
}

fn number(arg: Option<&&str>, fallback: f32) -> f32 {
    arg.and_then(|a| a.trim().parse().ok()).unwrap_or(fallback)
}

fn scale(sx: f32, sy: f32) -> Motion {
    Motion { sx, sy, ..Motion::IDENTITY }
}

fn translation(x: Option<&&str>, y: Option<&&str>) -> Motion {
    let mut motion = Motion::IDENTITY;
    if let Some(x) = x {
        let (em, px) = length(x);
        motion.tx_em = em;
        motion.tx_px = px;
    }
    if let Some(y) = y {
        let (em, px) = length(y);
        motion.ty_em = em;
        motion.ty_px = px;
    }
    motion
}

/// A length as (em, px). Rem is folded into px at 16px, which only themes that use rem in a
/// transform would notice.
fn length(text: &str) -> (f32, f32) {
    let text = text.trim();
    if let Some(value) = text.strip_suffix("rem") {
        return (0.0, value.parse::<f32>().unwrap_or(0.0) * 16.0);
    }
    if let Some(value) = text.strip_suffix("em") {
        return (value.parse().unwrap_or(0.0), 0.0);
    }
    if let Some(value) = text.strip_suffix("px") {
        return (0.0, value.parse().unwrap_or(0.0));
    }
    (0.0, text.parse().unwrap_or(0.0))
}

/// A length in px, em and rem lengths resolved against `em_px` and `root_px`.
pub fn length_px(text: &str, em_px: f32, root_px: f32) -> f32 {
    match text.trim().strip_suffix("rem") {
        Some(rem) => rem.trim().parse::<f32>().unwrap_or(0.0) * root_px,
        None => {
            let (em, px) = length(text);
            em * em_px + px
        }
    }
}

/// Seconds from a CSS time ("0.166s", "750ms").
/// The address in a single CSS `url()`, as the DOM renderer accepted it: not gradients or lists.
pub fn css_url(value: &str) -> Option<String> {
    let inner =
        value.trim().strip_prefix("url(").or_else(|| value.trim().strip_prefix("URL("))?.strip_suffix(')')?.trim();
    let unquoted = match inner.as_bytes().first() {
        Some(b'"') => inner.strip_prefix('"')?.strip_suffix('"')?,
        Some(b'\'') => inner.strip_prefix('\'')?.strip_suffix('\'')?,
        _ if inner.contains(|c: char| c.is_whitespace() || "'\"()".contains(c)) => return None,
        _ => inner,
    };
    (!unquoted.is_empty()).then(|| unquoted.to_string())
}

pub fn parse_seconds(text: &str) -> Option<f32> {
    let text = text.trim();
    if let Some(ms) = text.strip_suffix("ms") {
        return ms.trim().parse::<f32>().ok().map(|v| v / 1000.0);
    }
    if let Some(s) = text.strip_suffix('s') {
        return s.trim().parse().ok();
    }
    None
}

/// Which words split into letters for the letter wave (`blyrics-letter-wave = true;`, `false` or
/// `long`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum LetterWave {
    Off,
    All,
    /// Only held words, sung past `blyrics-long-word-threshold`.
    Long,
}

/// The `blyrics-key = value;` settings in a theme's comments.
#[derive(Clone, Debug)]
pub struct CommentSettings {
    pub target_scroll_ratio: f32,
    pub early_scroll_consider_s: f32,
    pub lyric_ending_threshold_s: f32,
    pub long_word_threshold_ms: f32,
    pub long_word_wrap_threshold: usize,
    /// Words longer than this many letters are never held words; 0 for no limit.
    pub long_word_max_letters: usize,
    pub letter_wave: LetterWave,
    pub disable_richsync: bool,
    pub line_synced_delay_ms: f32,
    pub hide_credits: bool,
    /// The instrumental note fills with the theme's `--blyrics-highlight-image`.
    pub image_highlights: bool,
    pub swipe_lead_ratio: f32,
    pub swipe_duration_ratio: f32,
    pub passive_scroll_enabled: bool,
    pub passive_seconds_per_line: f32,
    pub passive_bottom_pause_s: f32,
    pub passive_reset_s: f32,
    pub passive_top_pause_s: f32,
    /// The `blyrics-line-scroll-*` settings the theme sets, as written (see [`LINE_SCROLL_SETTINGS`]).
    pub line_scroll: Vec<(String, String)>,
}

impl Default for CommentSettings {
    fn default() -> Self {
        CommentSettings {
            target_scroll_ratio: 0.37,
            early_scroll_consider_s: 0.54,
            lyric_ending_threshold_s: 0.5,
            long_word_threshold_ms: 1500.0,
            long_word_wrap_threshold: 10,
            long_word_max_letters: 0,
            letter_wave: LetterWave::All,
            disable_richsync: false,
            line_synced_delay_ms: 50.0,
            hide_credits: false,
            image_highlights: false,
            swipe_lead_ratio: 0.1,
            swipe_duration_ratio: 1.6,
            passive_scroll_enabled: true,
            passive_seconds_per_line: 3.5,
            passive_bottom_pause_s: 1.5,
            passive_reset_s: 0.6,
            passive_top_pause_s: 0.8,
            line_scroll: Vec::new(),
        }
    }
}

impl CommentSettings {
    pub fn parse(css: &str) -> CommentSettings {
        let mut settings = CommentSettings::default();
        let mut rest = css;
        while let Some(start) = rest.find("/*") {
            let Some(end) = rest[start..].find("*/") else { break };
            let comment = &rest[start + 2..start + end];
            rest = &rest[start + end + 2..];
            for statement in comment.split(';') {
                let Some((key, value)) = statement.split_once('=') else { continue };
                settings.apply(key.trim(), value.trim());
            }
        }
        settings
    }

    fn apply(&mut self, key: &str, value: &str) {
        let float = |fallback: f32| value.parse::<f32>().ok().filter(|v| v.is_finite()).unwrap_or(fallback);
        let flag = value.eq_ignore_ascii_case("true");
        match key {
            "blyrics-target-scroll-pos-ratio" => self.target_scroll_ratio = float(0.37).clamp(0.0, 1.0),
            "blyrics-early-scroll-consider-s" => self.early_scroll_consider_s = float(0.54),
            "blyrics-lyric-ending-threshold-s" => self.lyric_ending_threshold_s = float(0.5),
            "blyrics-long-word-threshold" => self.long_word_threshold_ms = float(1500.0),
            "blyrics-long-word-wrap-threshold" => self.long_word_wrap_threshold = float(10.0).max(1.0) as usize,
            "blyrics-long-word-max-letters" => self.long_word_max_letters = float(0.0).max(0.0) as usize,
            "blyrics-letter-wave" => {
                self.letter_wave = if value.eq_ignore_ascii_case("long") {
                    LetterWave::Long
                } else if flag {
                    LetterWave::All
                } else {
                    LetterWave::Off
                }
            }
            "blyrics-disable-richsync" => self.disable_richsync = flag,
            "blyrics-line-synced-animation-delay" => self.line_synced_delay_ms = float(50.0),
            "blyrics-hide-credits" => self.hide_credits = flag,
            "blyrics-image-highlights" => self.image_highlights = flag,
            "blyrics-swipe-lead-ratio" => self.swipe_lead_ratio = float(0.1),
            "blyrics-swipe-duration-ratio" => self.swipe_duration_ratio = float(1.6),
            "blyrics-passive-scroll-enabled" => self.passive_scroll_enabled = flag,
            "blyrics-passive-scroll-seconds-per-line" => self.passive_seconds_per_line = float(3.5),
            "blyrics-passive-scroll-bottom-pause-s" => self.passive_bottom_pause_s = float(1.5),
            "blyrics-passive-scroll-reset-duration-s" => self.passive_reset_s = float(0.6),
            "blyrics-passive-scroll-top-pause-s" => self.passive_top_pause_s = float(0.8),
            _ if LINE_SCROLL_SETTINGS.iter().any(|(name, _)| *name == key) => {
                self.line_scroll.retain(|(name, _)| name != key);
                self.line_scroll.push((key.to_string(), value.to_string()));
            }
            _ => {}
        }
    }
}

/// What a theme's stylesheet does to the romanization's box, when it sets no
/// `--blyrics-romanized-bg-color`.
#[derive(Clone, Debug, PartialEq)]
pub enum RomanizationBackground {
    /// Leaves the DOM renderer's faint box alone.
    Default,
    /// Takes it away (`background: none`).
    None,
    /// Fills it with a colour, as CSS writes it.
    Color(String),
}

/// The DOM renderer's romanization background, which `style.rs` gives the probe too, so an
/// untouched one reads as the default whether or not the page loads that stylesheet.
pub const DEFAULT_ROMANIZATION_BACKGROUND: &str = "rgba(255, 255, 255, 0.05)";

/// What the theme's stylesheet paints behind romanizations. The renderer's own boxes paint nothing,
/// so this reads a probe line in the container that keeps the page's paint, and takes it out again.
fn read_romanization_background(container: &Element) -> RomanizationBackground {
    let doc = dom::doc_of(container);
    let line = dom::element(&doc, "div", "blyrics--line brs-probe");
    dom::set_style(&line, "position", "absolute");
    dom::set_style(&line, "visibility", "hidden");
    let pill = dom::element(&doc, "span", "blyrics--romanized");
    dom::append(&line, &pill);
    dom::append(container, &line);
    let style = dom::computed(&pill);
    let get = |name: &str| style.get_property_value(name).unwrap_or_default().trim().to_string();
    let (color, image) = (get("background-color"), get("background-image"));
    line.remove();
    let clear = read_color(&doc, &color).is_none_or(|c| c[3] <= 0.0);
    if color == DEFAULT_ROMANIZATION_BACKGROUND || (clear && image != "none" && !image.is_empty()) {
        RomanizationBackground::Default
    } else if clear {
        RomanizationBackground::None
    } else {
        RomanizationBackground::Color(color)
    }
}

/// The animation knobs, read from custom properties on the layout container.
#[derive(Clone, Debug)]
pub struct Theme {
    pub native_text: bool,
    pub animations: crate::animation::Animations,
    pub expression_strength: f32,
    /// The image the instrumental note fills with, when the theme has image highlights on and the
    /// page is not in forced colours, and whether it has loaded (set by the view, which loads it).
    pub highlight_image: Option<String>,
    pub highlight_image_ready: bool,
    pub settings: CommentSettings,
    /// Per-view override of the target scroll ratio.
    pub target_scroll_ratio: f32,

    pub animate_line_scale: bool,
    pub animate_wobble: bool,
    pub animate_swipe: bool,
    pub animate_glow: bool,
    pub animate_fade: bool,
    pub animate_scroll: bool,
    pub animate_instrumental: bool,
    pub animate_decoration_entry: bool,
    pub reduced_motion: bool,

    pub rest_scale: f32,
    pub active_scale: f32,
    pub scale_duration_s: f32,
    pub enter_easing: Easing,
    pub exit_easing: Easing,

    pub fade_in_s: f32,
    pub fade_in_easing: Easing,
    pub fade_out_s: f32,
    pub fade_out_easing: Easing,

    pub swipe_start_from: f32,
    pub swipe_start_to: f32,
    pub swipe_end_from: f32,
    pub swipe_end_to: f32,
    pub swipe_easing: Easing,

    /// Glow radius at the start of a word, in CSS px.
    pub glow_radius_px: f32,
    /// Whether the glow is gone once it has shrunk (`--blyrics-highlight-glow-radius-to` is 0).
    pub glow_rests_invisible: bool,
    pub glow_duration_ratio: f32,
    pub glow_min_s: f32,
    pub glow_easing: Easing,

    pub wobble_s: f32,
    pub wobble_from: Motion,
    pub wobble_peak: Motion,
    pub wobble_settle: Motion,
    pub wobble_to: Motion,
    pub wobble_peak_offset: f32,
    pub wobble_settle_offset: f32,
    pub wobble_easing: Easing,
    pub wobble_peak_easing: Easing,
    /// Each syllable wobbles on its own (`--blyrics-word-wobble-scope: syllable`) rather than the
    /// whole word once.
    pub wobble_per_syllable: bool,
    /// How many times the syllable's (or word's) own duration the wobble lasts longer
    /// (`--blyrics-word-wobble-duration-ratio`).
    pub wobble_duration_ratio: f32,

    pub wave_crest: Motion,
    pub wave_settle: Motion,
    pub wave_emphasis_scale: f32,
    pub wave_s: f32,
    pub wave_rise_easing: Easing,
    pub wave_fall_easing: Easing,
    /// How far a held word's outermost letters move out from its centre at their crest
    /// (`--blyrics-letter-wave-spread`).
    pub wave_spread: Motion,
    /// How much brighter a held word's letter glows at its crest (`--blyrics-letter-wave-glow`).
    pub wave_glow: f32,

    pub instrumental_fill_fade_s: f32,
    pub instrumental_fill_fade_easing: Easing,
    pub instrumental_oscillation_s: f32,

    pub richsync_offset_s: f32,
    pub line_offset_s: f32,
    pub scroll_offset_s: f32,
    pub scroll_easing: Easing,
    /// How long each line's autoscroll glide takes, and its easing.
    pub line_scroll: LineScrollTimings,
    /// What the stylesheet paints behind romanizations.
    pub romanization_background: RomanizationBackground,

    pub credits_opacity: f32,
    pub credits_focused_opacity: f32,
    pub credits_fade_s: f32,

    /// How lines look by their distance from the lines being sung, before them (sung already) and
    /// after them (still to come): an opacity, a blur (standard deviation, CSS pixels) and so on for
    /// each step away, starting at 0. A step is a whole line, a stretch of song time when the theme
    /// sets one, or whichever of the two puts a line nearer. Between whole steps the values are
    /// interpolated; past the last, the last holds. Empty when the theme sets none.
    pub line_effects: LineEffects,

    /// What the line under the pointer eases to.
    pub line_hover: LineHover,
    /// The opacity lines other than the sung and hovered ones ease to while the pointer is over the
    /// lyrics or a reader scrolls (`--blyrics-line-opacity-browsing`), over the hover's duration.
    pub line_opacity_browsing: Option<f32>,
    /// How far in from the view's top and bottom edges the lyrics fade in (`--blyrics-fade-top`,
    /// `--blyrics-fade-bottom`, or `--blyrics-fade` for both), as px plus a fraction of the view's
    /// height. The renderer draws the fade itself, which costs far less than a CSS mask over the view.
    pub fade_top: (f32, f32),
    pub fade_bottom: (f32, f32),

    /// How much longer than its own duration a word takes to rise from its rest pose
    /// (`--blyrics-word-rest-transform`, read per word), and the rise's easing.
    pub word_rise_extra_s: f32,
    pub word_rise_easing: Easing,

    /// What the instrumental lines show (`--blyrics-instrumental-icon`), and the pulse it beats with
    /// while the instrumental plays: the scale it swells to (1 for none) and its period.
    pub instrumental_icon: InstrumentalIcon,
    pub ring_wave_s: f32,
    pub ring_lobes: f32,
    pub ring_amplitude: f32,
    pub pulse: WordPulse,
    pub(crate) weight_stages: crate::weights::Stages,
    pub backing_color: Option<Rgba>,
    pub instrumental_pulse_scale: f32,
    /// The note's opacity at the pulse's swell (`--blyrics-instrumental-pulse-opacity`), 1 for none.
    pub instrumental_pulse_opacity: f32,
    pub instrumental_pulse_s: f32,
    /// The note's opacity while its break is not playing (`--blyrics-instrumental-idle-opacity`),
    /// easing to 1 as it starts on the line scale's timing.
    pub instrumental_idle_opacity: f32,

    /// The message shown when there are no lyrics, in place of the host's
    /// (`--blyrics-no-lyrics-text`), and text drawn above it (`--blyrics-no-lyrics-icon`).
    pub no_lyrics_text: Option<String>,
    pub no_lyrics_icon: Option<String>,
}

impl Theme {
    pub fn dynamic_weight(&self) -> bool {
        self.pulse.weight != 0. || !self.line_effects.weight.is_empty() || self.animations.animates_weight()
    }

    /// Whether the line under the pointer matters: it has a hover look, or it is the line the
    /// browsing opacity leaves alone.
    pub fn tracks_hover(&self) -> bool {
        self.line_hover.is_set() || self.line_opacity_browsing.is_some()
    }
}

/// A word's added weight and horizontal expansion follow the same envelope.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WordPulse {
    pub letter: bool,
    pub weight: f32,
    pub width: f32,
    pub start: f32,
    pub attack_s: f32,
    pub attack_easing: Easing,
    pub hold_s: f32,
    pub settle_s: f32,
    pub settle_easing: Option<Easing>,
}

impl WordPulse {
    /// The cluster's share of its own timed span follows the sweep, even in
    /// a multi-syllable word. Each cluster releases on its own clock.
    pub fn cluster(self, elapsed: f32, duration: f32, offset: f32, width: f32) -> f32 {
        let span = duration * (1. - self.start);
        let local = elapsed - duration * self.start - span * offset;
        self.share_from(local, span * width, 0.)
    }

    pub fn share(self, elapsed: f32, duration: f32) -> f32 {
        self.share_from(elapsed, duration, duration * self.start)
    }

    fn share_from(self, elapsed: f32, duration: f32, start: f32) -> f32 {
        if elapsed < start || duration <= 0. {
            return 0.;
        }
        // Short clusters can pass the highlight in a single frame. Let their
        // attacks overlap, while retaining the cue-bound attack in word mode.
        let attack = if self.letter { self.attack_s } else { self.attack_s.min((duration - start).max(0.001)) };
        let peak = start + attack;
        if elapsed < peak {
            return self.attack_easing.at((elapsed - start) / attack).clamp(0., 1.);
        }
        let release = duration.max(peak) + self.hold_s;
        if elapsed <= release {
            return 1.;
        }
        let t = (elapsed - release) / self.settle_s;
        if t >= 1. {
            return 0.;
        }
        match self.settle_easing {
            Some(easing) => 1. - easing.at(t).clamp(0., 1.),
            None => (1. - t).powi(2),
        }
    }
}

/// What an instrumental line shows.
#[derive(Clone, Debug, PartialEq)]
pub enum InstrumentalIcon {
    /// The music note, filling from the bottom.
    Note,
    /// Three dots, lighting one after another in reading order.
    Dots,
    /// A clockwise progress arc with a moving wave.
    Ring,
    /// Text, such as "♫", filling from the bottom like the note.
    Text(String),
}

impl InstrumentalIcon {
    pub fn parse(value: &str) -> InstrumentalIcon {
        match css_string(value) {
            Some(text) if !text.trim().is_empty() => InstrumentalIcon::Text(text),
            Some(_) => InstrumentalIcon::Note,
            None if value.trim() == "ring" => InstrumentalIcon::Ring,
            None if value.trim() == "dots" => InstrumentalIcon::Dots,
            None => InstrumentalIcon::Note,
        }
    }
}

/// The text of a quoted CSS string (`"♫"`, `'No lyrics'`), with `\"`-style escapes undone. `None`
/// when the value is not a string.
pub fn css_string(value: &str) -> Option<String> {
    let value = value.trim();
    let quote = value.chars().next().filter(|c| *c == '"' || *c == '\'')?;
    let inner = value.strip_prefix(quote)?.strip_suffix(quote)?;
    let mut out = String::with_capacity(inner.len());
    let mut chars = inner.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        // A hex escape (`\266B`) or an escaped character.
        let mut hex = String::new();
        let mut rest = chars.clone();
        while hex.len() < 6 {
            match rest.clone().next() {
                Some(h) if h.is_ascii_hexdigit() => {
                    hex.push(h);
                    rest.next();
                }
                _ => break,
            }
        }
        if hex.is_empty() {
            if let Some(next) = chars.next() {
                out.push(next);
            }
            continue;
        }
        chars = rest;
        if chars.clone().next() == Some(' ') {
            chars.next();
        }
        if let Some(c) = u32::from_str_radix(&hex, 16).ok().and_then(char::from_u32) {
            out.push(c);
        }
    }
    Some(out)
}

/// What a theme makes the line under the pointer look like: each value it sets replaces the line's
/// own (its distance opacity and blur, its scale) while the pointer is over it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LineHover {
    pub opacity: Option<f32>,
    /// Blur standard deviation, CSS pixels.
    pub blur_px: Option<f32>,
    pub scale: Option<f32>,
    /// The inactive colour the line's words ease to (`--blyrics-line-hover-color`).
    pub color: Option<Rgba>,
    /// The fill and border colours the line's box eases to (`--blyrics-line-hover-bg-color`,
    /// `--blyrics-line-hover-border-color`).
    pub bg: Option<Rgba>,
    pub border: Option<Rgba>,
    pub duration_s: f32,
    pub easing: Easing,
}

impl LineHover {
    pub fn is_set(&self) -> bool {
        self.opacity.is_some()
            || self.blur_px.is_some()
            || self.scale.is_some()
            || self.color.is_some()
            || self.bg.is_some()
            || self.border.is_some()
    }

    /// Reads the hover variables from their raw values. A blur may be written as `blur(4px)`.
    pub fn parse(opacity: &str, blur: &str, scale: &str, duration_s: f32, easing: Easing, root_font_px: f32) -> Self {
        let number = |value: &str| {
            let value = value.trim();
            let parsed = match value.strip_suffix('%') {
                Some(percent) => percent.trim().parse::<f32>().map(|v| v / 100.0),
                None => value.parse::<f32>(),
            };
            parsed.ok().filter(|v| v.is_finite())
        };
        let blur = blur.trim();
        let blur = blur.strip_prefix("blur(").and_then(|b| b.strip_suffix(')')).unwrap_or(blur);
        let blur_px = if blur == "none" { Some(0.0) } else { parse_list(blur, root_font_px).first().copied() };
        LineHover {
            opacity: number(opacity).map(|v| v.clamp(0.0, 1.0)),
            blur_px: blur_px.map(|v| v.max(0.0)),
            scale: number(scale).filter(|v| *v > 0.0),
            color: None,
            bg: None,
            border: None,
            duration_s,
            easing,
        }
    }
}

/// A theme's distance curves (see `Theme::line_effects`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LineEffects {
    pub opacity: Effect,
    /// Standard deviation, CSS pixels.
    pub blur: Effect,
    pub saturate: Effect,
    pub brightness: Effect,
    /// The line's scale where it is not being sung, in place of `--blyrics-scale`.
    pub scale: Effect,
    pub scale_x: Effect,
    pub weight: Effect,
}

/// One effect's lists: for lines already sung, and for lines still to come.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Effect {
    pub before: EffectList,
    pub after: EffectList,
}

/// One list: a value for each step away, starting at 0, what a step is, and how one value goes
/// to the next.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct EffectList {
    pub program: Option<Program>,
    pub values: Vec<f32>,
    pub step: Step,
    /// From each value to the next in the order the song reaches them: toward the sung line on the
    /// after side, away from it on the before side.
    pub easing: Easing,
}

/// What one step of a list is.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Step {
    /// One line from the followed lines.
    #[default]
    Lines,
    /// This many seconds of song.
    Time(f32),
    /// Lines, or this many seconds of song where that puts the line nearer to being sung.
    Nearer(f32),
}

/// Where a line is from being sung, in both measures a list can count in.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct LineDistance {
    pub inputs: Inputs,
    /// Lines from the ones autoscroll follows: negative before them, positive after.
    pub lines: f32,
    /// Seconds until the line starts (positive), since it stopped being sung (negative), or 0 while
    /// it is sung.
    pub seconds: f32,
}

impl LineDistance {
    /// A line `lines` from the followed ones, sung from `start_s` until `end_s`, at lyric time `lyric`.
    pub fn new(lines: f32, start_s: f32, end_s: f32, lyric: f32) -> LineDistance {
        let seconds = if lyric < start_s {
            start_s - lyric
        } else if lyric < end_s {
            0.0
        } else {
            end_s - lyric
        };
        LineDistance { lines, seconds, inputs: Inputs::default() }
    }
}

impl EffectList {
    /// How many steps from being sung `distance` is, by this list's step: negative before.
    fn steps(&self, distance: LineDistance) -> f32 {
        match self.step {
            Step::Lines => distance.lines,
            Step::Time(step) => distance.seconds / step,
            // The nearer of the two, and 0 (sung) where they disagree on the side: a line is before
            // or after only once both say so.
            Step::Nearer(step) => {
                let (lines, time) = (distance.lines, distance.seconds / step);
                if lines * time <= 0.0 {
                    0.0
                } else if lines.abs() < time.abs() {
                    lines
                } else {
                    time
                }
            }
        }
    }
}

impl Effect {
    pub fn is_empty(&self) -> bool {
        [&self.before, &self.after].iter().all(|list| list.values.is_empty() && list.program.is_none())
    }

    /// The value at `distance`, or `None` where the list that applies is empty. The before list
    /// applies to a line that is before by its own count, and the after list to every other line, by
    /// its own count from 0, so the two lists may count differently.
    pub fn at(&self, distance: LineDistance) -> Option<f32> {
        let before = self.before.steps(distance);
        let (list, steps, toward_sung) = if before < 0.0 {
            (&self.before, -before, false)
        } else {
            (&self.after, self.after.steps(distance).max(0.0), true)
        };
        if let Some(program) = &list.program {
            // Keep focus stops and per-segment easing consistent with static
            // distance curves. Only the two neighbouring stops are needed.
            let sign = if toward_sung { 1. } else { -1. };
            let d = steps.min(32.);
            let eval = |x| program.eval(Inputs { distance: x * sign, ..distance.inputs });
            let a = eval(d.floor())?;
            if d.fract() == 0. {
                return Some(a);
            }
            return Some(sample(&[a, eval(d.ceil())?], d.fract(), list.easing, toward_sung));
        }
        (!list.values.is_empty()).then(|| sample(&list.values, steps, list.easing, toward_sung))
    }
}

/// What the distance curves give one line.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LineLook {
    pub opacity: f32,
    /// Blur standard deviation, CSS pixels.
    pub blur: f32,
    pub saturate: f32,
    pub brightness: f32,
}

impl LineLook {
    pub const PLAIN: LineLook = LineLook { opacity: 1.0, blur: 0.0, saturate: 1.0, brightness: 1.0 };

    /// `self` eased toward plain by `1 - strength`.
    pub fn scaled(self, strength: f32) -> LineLook {
        let toward = |plain: f32, v: f32| plain + (v - plain) * strength;
        LineLook {
            opacity: toward(1.0, self.opacity),
            blur: toward(0.0, self.blur),
            saturate: toward(1.0, self.saturate),
            brightness: toward(1.0, self.brightness),
        }
    }
}

impl LineEffects {
    pub fn uses_cues(&self) -> bool {
        [&self.opacity, &self.blur, &self.saturate, &self.brightness, &self.scale, &self.scale_x, &self.weight]
            .iter()
            .any(|effect| {
                [&effect.before, &effect.after].iter().any(|list| list.program.as_ref().is_some_and(|p| p.uses_cues))
            })
    }

    pub fn is_empty(&self) -> bool {
        [&self.opacity, &self.blur, &self.saturate, &self.brightness, &self.scale, &self.scale_x, &self.weight]
            .iter()
            .all(|e| e.is_empty())
    }

    /// The look at `distance`.
    pub fn at(&self, distance: LineDistance) -> LineLook {
        LineLook {
            opacity: self.opacity.at(distance).unwrap_or(1.0),
            blur: self.blur.at(distance).unwrap_or(0.0),
            saturate: self.saturate.at(distance).unwrap_or(1.0),
            brightness: self.brightness.at(distance).unwrap_or(1.0),
        }
    }

    /// The resting scale at `distance`, or `None` where no scale list applies and the line keeps the
    /// theme's `--blyrics-scale`.
    pub fn scale_at(&self, distance: LineDistance) -> Option<f32> {
        self.scale.at(distance).map(|scale| scale.max(0.0))
    }
}

/// `values` at `d`, the last value past the end. Between whole indices `easing` runs from one value
/// to the next as the song plays: from the higher index down when `toward_sung`, else up. Not empty.
fn sample(values: &[f32], d: f32, easing: Easing, toward_sung: bool) -> f32 {
    let last = values[values.len() - 1];
    let i = d.floor() as usize;
    if i + 1 >= values.len() {
        return last;
    }
    let t = d - i as f32;
    let (from, to, progress) =
        if toward_sung { (values[i + 1], values[i], 1.0 - t) } else { (values[i], values[i + 1], t) };
    from + (to - from) * easing.at(progress)
}

/// A number or a percentage, as an opacity: `0.5` or `50%`, clamped to 0 to 1. `None` when unset or
/// unreadable.
pub fn fraction(value: &str) -> Option<f32> {
    let value = value.trim();
    let parsed = match value.strip_suffix('%') {
        Some(percent) => percent.trim().parse::<f32>().map(|v| v / 100.0),
        None => value.parse::<f32>(),
    };
    parsed.ok().filter(|v| v.is_finite()).map(|v| v.clamp(0.0, 1.0))
}

/// One shadow of a `text-shadow` list, lengths in CSS pixels.
#[derive(Clone, Debug, PartialEq)]
pub struct TextShadow {
    /// As the theme wrote it, for the canvas to parse; black when it gave none.
    pub color: String,
    pub x: f32,
    pub y: f32,
    pub blur: f32,
}

impl TextShadow {
    /// How far past the text the shadow can reach, CSS pixels.
    pub fn reach(&self) -> f32 {
        self.x.abs().max(self.y.abs()) + 1.5 * self.blur
    }
}

/// A `text-shadow` value: comma-separated shadows of an optional colour and two or three lengths in
/// px, em or rem. A shadow the renderer cannot read is left out. `none` and the empty value give none.
pub fn parse_text_shadows(value: &str, em_px: f32, root_font_px: f32, current_color: &str) -> Vec<TextShadow> {
    let value = value.trim();
    if value.is_empty() || value == "none" {
        return Vec::new();
    }
    let length = |token: &str| -> Option<f32> {
        let parsed = if let Some(rem) = token.strip_suffix("rem") {
            rem.parse::<f32>().ok().map(|v| v * root_font_px)
        } else if let Some(em) = token.strip_suffix("em") {
            em.parse::<f32>().ok().map(|v| v * em_px)
        } else if let Some(px) = token.strip_suffix("px") {
            px.parse::<f32>().ok()
        } else {
            token.parse::<f32>().ok().filter(|v| *v == 0.0)
        };
        parsed.filter(|v| v.is_finite())
    };
    split_top_level(value, ',')
        .into_iter()
        .filter_map(|shadow| {
            let mut lengths = Vec::new();
            let mut color = None;
            for token in split_top_level(shadow, ' ') {
                match length(token) {
                    Some(v) => lengths.push(v),
                    None if color.is_none() && token.eq_ignore_ascii_case("currentcolor") => {
                        color = Some(current_color.to_string())
                    }
                    None if color.is_none() => color = Some(token.to_string()),
                    None => return None,
                }
            }
            if !(2..=3).contains(&lengths.len()) {
                return None;
            }
            Some(TextShadow {
                color: color.unwrap_or_else(|| current_color.to_string()),
                x: lengths[0],
                y: lengths[1],
                blur: lengths.get(2).copied().unwrap_or(0.0).max(0.0),
            })
        })
        .collect()
}

/// `text` cut at `separator` (or any whitespace, for a space) outside parentheses, pieces trimmed
/// and empty ones dropped.
fn split_top_level(text: &str, separator: char) -> Vec<&str> {
    let mut pieces = Vec::new();
    let (mut depth, mut start) = (0i32, 0usize);
    for (i, c) in text.char_indices() {
        match c {
            '(' => depth += 1,
            ')' => depth -= 1,
            c if depth == 0 && (c == separator || (separator == ' ' && c.is_whitespace())) => {
                pieces.push(&text[start..i]);
                start = i + c.len_utf8();
            }
            _ => {}
        }
    }
    pieces.push(&text[start..]);
    pieces.into_iter().map(str::trim).filter(|p| !p.is_empty()).collect()
}

/// A list of numbers or lengths, as `1 0.88 0.72` or `0 1.125px 2.5px`, separated by spaces or
/// commas. Lengths are px or rem; anything else ends the list where it is.
pub fn parse_list(value: &str, root_font_px: f32) -> Vec<f32> {
    let mut out = Vec::new();
    for token in value.split(|c: char| c.is_whitespace() || c == ',').filter(|t| !t.is_empty()) {
        let parsed = if let Some(rem) = token.strip_suffix("rem") {
            rem.parse::<f32>().map(|v| v * root_font_px)
        } else if let Some(px) = token.strip_suffix("px") {
            px.parse::<f32>()
        } else {
            token.parse::<f32>()
        };
        match parsed {
            Ok(v) if v.is_finite() => out.push(v),
            _ => break,
        }
    }
    out
}

/// A list's step from its settings, most specific first: the first readable one decides, and unset
/// or unreadable ones are passed over. `none` or `lines` counts lines, a positive time counts that
/// much song time, and `lines` with a time counts whichever of the two puts a line nearer.
pub fn resolve_step(settings: &[&str]) -> Step {
    let time = |text: &str| parse_seconds(text).filter(|s| s.is_finite() && *s > 0.0);
    for setting in settings {
        let words: Vec<&str> = setting.split_whitespace().collect();
        match words.as_slice() {
            ["none" | "lines"] => return Step::Lines,
            [one] => {
                if let Some(step) = time(one) {
                    return Step::Time(step);
                }
            }
            ["lines", other] => {
                if let Some(step) = time(other) {
                    return Step::Nearer(step);
                }
            }
            _ => {}
        }
    }
    Step::Lines
}

/// A list's easing from its settings, most specific first: the first that is set, else `linear`.
pub fn resolve_easing(settings: &[&str]) -> Easing {
    settings.iter().map(|s| s.trim()).find(|s| !s.is_empty()).map(Easing::parse).unwrap_or(Easing::Linear)
}

/// What the DOM renderer's lines took a glide's duration and easing from, with the value each
/// holds when the theme's comments leave it out. The defaults are formulas over the line's
/// distance from the lead line, so the browser works them out. An empty one is left to the
/// stylesheet, where a custom property of that name can set it.
pub const LINE_SCROLL_SETTINGS: [(&str, &str); 9] = [
    ("blyrics-line-scroll-duration", TRAILING_DURATION),
    (
        "blyrics-line-scroll-above-duration",
        "calc(750ms + min(var(--blyrics-line-scroll-abs-relative-index), 6) * 20ms)",
    ),
    ("blyrics-line-scroll-active-duration", ""),
    ("blyrics-line-scroll-below-duration", TRAILING_DURATION),
    ("blyrics-line-scroll-timing-function", "var(--blyrics-lyric-scroll-timing-function)"),
    ("blyrics-line-scroll-start-easing", "var(--blyrics-line-scroll-timing-function)"),
    ("blyrics-line-scroll-above-start-easing", ""),
    ("blyrics-line-scroll-active-start-easing", ""),
    ("blyrics-line-scroll-below-start-easing", ""),
];

const TRAILING_DURATION: &str = "calc(750ms + log(var(--blyrics-line-scroll-abs-relative-index) + 2, 2.71828) * 80ms + (var(--blyrics-line-scroll-abs-relative-index) + 1) * 20ms)";

/// Each side's glide timings, resolved the way the DOM renderer resolved them: on an element in
/// the container that carries the settings and the line's side and distance as custom properties,
/// read back as its computed `transition-duration` and `transition-timing-function`. A side's own
/// setting wins over the shared one only with `differential` (no reduced motion).
fn read_line_scroll(
    container: &Element,
    settings: &CommentSettings,
    differential: bool,
    lyric_easing: &str,
    fallback: Easing,
) -> LineScrollTimings {
    let doc = dom::doc_of(container);
    let probes = dom::element(&doc, "div", "brs-scroll-probe");
    dom::set_style(&probes, "display", "none");
    let mut cells = Vec::new();
    for side in Side::ALL {
        let distances = if side == Side::Active { 0..=0 } else { 1..=TIMED_DISTANCE };
        for distance in distances {
            let cell = dom::element(&doc, "div", "");
            for (name, default) in LINE_SCROLL_SETTINGS {
                let set = settings.line_scroll.iter().find(|(key, _)| key == name).map(|(_, value)| value.as_str());
                let value = set.unwrap_or(default);
                if !value.is_empty() {
                    dom::set_style(&cell, &format!("--{name}"), value);
                }
            }
            let signed = if side == Side::Above { -(distance as i64) } else { distance as i64 };
            dom::set_style(&cell, "--blyrics-line-scroll-side", side.name());
            dom::set_style(&cell, "--blyrics-line-scroll-relative-index", &signed.to_string());
            dom::set_style(&cell, "--blyrics-line-scroll-abs-relative-index", &distance.to_string());
            let own = |what: &str, shared: String| {
                if differential {
                    format!("var(--blyrics-line-scroll-{}-{what}, {shared})", side.name())
                } else {
                    shared
                }
            };
            let duration = own("duration", "var(--blyrics-line-scroll-duration, 750ms)".into());
            let easing = own(
                "start-easing",
                format!("var(--blyrics-line-scroll-start-easing, var(--blyrics-line-scroll-timing-function, {lyric_easing}))"),
            );
            dom::set_style(&cell, "transition-duration", &duration);
            dom::set_style(&cell, "transition-timing-function", &easing);
            dom::append(&probes, &cell);
            cells.push(((side, distance), cell));
        }
    }
    dom::append(container, &probes);
    let read: Vec<((Side, usize), (f64, Easing))> = cells
        .iter()
        .map(|(key, cell)| {
            let style = dom::computed(cell);
            let first = |property: &str| {
                let value = style.get_property_value(property).unwrap_or_default();
                split_top_level(&value, ',').first().map(|v| v.to_string()).unwrap_or_default()
            };
            // As the DOM renderer did: a missing, invalid or nonpositive duration is 750ms.
            let ms = parse_seconds(&first("transition-duration")).map(|s| s as f64 * 1000.0).filter(|ms| *ms > 0.0);
            let easing = first("transition-timing-function");
            (*key, (ms.unwrap_or(750.0), if easing.is_empty() { fallback } else { Easing::parse(&easing) }))
        })
        .collect();
    probes.remove();
    LineScrollTimings::from_fn(|side, distance| {
        read.iter().find(|(key, _)| *key == (side, distance)).map(|(_, timing)| *timing).unwrap_or((750.0, fallback))
    })
}

impl Theme {
    /// Reads every knob off `container`'s computed style.
    pub fn read(container: &Element, settings: CommentSettings, root_font_px: f32) -> Theme {
        let style = dom::computed(container);
        let raw = |name: &str| style.get_property_value(name).unwrap_or_default().trim().to_string();
        let flag = |name: &str| {
            let value = raw(name);
            match value.as_str() {
                "" => true,
                "0" | "false" | "off" | "none" => false,
                other => other.parse::<f32>().map(|n| n > 0.0).unwrap_or(true),
            }
        };
        let num =
            |name: &str, fallback: f32| raw(name).parse::<f32>().ok().filter(|v| v.is_finite()).unwrap_or(fallback);
        let secs = |name: &str, fallback: f32| parse_seconds(&raw(name)).map(|s| s.max(0.001)).unwrap_or(fallback);
        let ease = |name: &str, fallback: Easing| {
            let value = raw(name);
            if value.is_empty() {
                fallback
            } else {
                Easing::parse(&value)
            }
        };
        let motion = |name: &str, fallback: &str| {
            let value = raw(name);
            Motion::parse(if value.is_empty() { fallback } else { &value })
        };
        let length_px = |name: &str, fallback: f32| {
            let value = raw(name);
            if let Some(rem) = value.strip_suffix("rem") {
                return rem.parse::<f32>().map(|v| v * root_font_px).unwrap_or(fallback);
            }
            if let Some(px) = value.strip_suffix("px") {
                return px.parse().unwrap_or(fallback);
            }
            value.parse().unwrap_or(fallback)
        };

        // A length or a percentage of the view's height, as (px, fraction), never below 0.
        let fade = |name: &str| {
            let value = raw(name);
            let value = if value.is_empty() { raw("--blyrics-fade") } else { value };
            match value.trim().strip_suffix('%') {
                Some(percent) => (0.0, (percent.trim().parse::<f32>().unwrap_or(0.0) / 100.0).max(0.0)),
                None => (self::length_px(&value, root_font_px, root_font_px).max(0.0), 0.0),
            }
        };

        let reduced_motion = dom::win_of(container)
            .match_media("(prefers-reduced-motion: reduce)")
            .ok()
            .flatten()
            .map(|query| query.matches())
            .unwrap_or(false);

        let scroll_easing = ease("--blyrics-lyric-scroll-timing-function", Easing::Bezier(0.86, 0.0, 0.2, 1.0));
        let target_override = raw("--blyrics-target-scroll-pos-ratio").parse::<f32>().ok().filter(|v| v.is_finite());
        let glow_to = raw("--blyrics-highlight-glow-radius-to");
        let glow_rests_invisible = glow_to.is_empty() || length_px("--blyrics-highlight-glow-radius-to", 0.0) == 0.0;

        let forced_colors = dom::win_of(container)
            .match_media("(forced-colors: active)")
            .ok()
            .flatten()
            .is_some_and(|query| query.matches());
        let highlight_image =
            if settings.image_highlights && !forced_colors { css_url(&raw("--blyrics-highlight-image")) } else { None };

        Theme {
            native_text: false,
            animations: if reduced_motion {
                Default::default()
            } else {
                crate::animation::Animations::read(container, raw)
            },
            expression_strength: if reduced_motion {
                0.
            } else {
                num("--blyrics-expression-strength", 1.).clamp(0., 2.)
            },
            highlight_image,
            highlight_image_ready: false,
            target_scroll_ratio: target_override.map(|v| v.clamp(0.0, 1.0)).unwrap_or(settings.target_scroll_ratio),
            animate_line_scale: flag("--blyrics-animate-line-scale"),
            animate_wobble: flag("--blyrics-animate-word-wobble"),
            animate_swipe: flag("--blyrics-animate-highlight-swipe"),
            animate_glow: flag("--blyrics-animate-highlight-glow"),
            animate_fade: flag("--blyrics-animate-highlight-fade"),
            animate_scroll: flag("--blyrics-animate-scroll"),
            animate_instrumental: flag("--blyrics-animate-instrumental"),
            animate_decoration_entry: raw("--blyrics-animate-decoration-entry") != "0",
            reduced_motion,

            rest_scale: num("--blyrics-scale", 0.95),
            active_scale: num("--blyrics-active-scale", 1.0),
            scale_duration_s: secs("--blyrics-scale-transition-duration", 0.166),
            enter_easing: ease("--blyrics-line-enter-easing", Easing::EASE),
            exit_easing: ease("--blyrics-line-exit-easing", Easing::EASE),

            fade_in_s: secs("--blyrics-lyric-highlight-fade-in-duration", 0.33),
            fade_in_easing: ease("--blyrics-lyric-highlight-fade-in-easing", Easing::EASE),
            fade_out_s: secs("--blyrics-lyric-highlight-fade-out-duration", 0.5),
            fade_out_easing: ease("--blyrics-lyric-highlight-fade-out-easing", Easing::EASE),

            swipe_start_from: num("--blyrics-highlight-swipe-start-from", -0.2),
            swipe_start_to: num("--blyrics-highlight-swipe-start-to", 1.4),
            swipe_end_from: num("--blyrics-highlight-swipe-end-from", -0.1),
            swipe_end_to: num("--blyrics-highlight-swipe-end-to", 1.5),
            swipe_easing: ease("--blyrics-highlight-swipe-easing", Easing::Linear),

            glow_radius_px: length_px("--blyrics-highlight-glow-radius-from", 0.8 * root_font_px),
            glow_rests_invisible,
            glow_duration_ratio: num("--blyrics-highlight-glow-duration-ratio", 1.2),
            glow_min_s: secs("--blyrics-highlight-glow-min-duration", 1.2),
            glow_easing: ease("--blyrics-highlight-glow-easing", Easing::EASE),

            wobble_s: secs("--blyrics-wobble-duration", 1.0),
            wobble_from: motion("--blyrics-word-wobble-transform-from", "scaleX(1)"),
            wobble_peak: motion("--blyrics-word-wobble-transform-peak", "translateX(0.05em) scaleX(1.025)"),
            wobble_settle: motion("--blyrics-word-wobble-transform-settle", "translateX(0) scaleX(1)"),
            wobble_to: motion("--blyrics-word-wobble-transform-to", "scaleX(1)"),
            wobble_peak_offset: num("--blyrics-word-wobble-peak-offset", 0.125).clamp(0.0, 1.0),
            wobble_settle_offset: num("--blyrics-word-wobble-settle-offset", 0.75).clamp(0.0, 1.0),
            wobble_easing: ease("--blyrics-word-wobble-easing", Easing::EASE),
            wobble_peak_easing: ease("--blyrics-word-wobble-peak-easing", Easing::EASE_IN_OUT),
            wobble_per_syllable: raw("--blyrics-word-wobble-scope") == "syllable",
            wobble_duration_ratio: num("--blyrics-word-wobble-duration-ratio", 0.0).max(0.0),

            wave_crest: motion("--blyrics-letter-wave-transform", "translateY(-0.05em)"),
            wave_settle: motion("--blyrics-letter-wave-settle", "translateY(-0.02em)"),
            wave_emphasis_scale: num("--blyrics-letter-wave-emphasis-scale", 1.11),
            wave_s: secs("--blyrics-letter-wave-duration", 0.9),
            wave_rise_easing: ease("--blyrics-letter-wave-rise-easing", Easing::EASE_IN_OUT),
            wave_fall_easing: ease("--blyrics-letter-wave-fall-easing", Easing::EASE_OUT),
            wave_spread: {
                let spread = raw("--blyrics-letter-wave-spread");
                Motion::parse(&format!("translateX({})", if spread.is_empty() { "0" } else { &spread }))
            },
            wave_glow: num("--blyrics-letter-wave-glow", 0.0).max(0.0),

            instrumental_fill_fade_s: secs("--blyrics-instrumental-fill-fade-duration", 0.15),
            instrumental_fill_fade_easing: ease("--blyrics-instrumental-fill-fade-easing", Easing::EASE),
            instrumental_oscillation_s: secs("--blyrics-instrumental-wave-oscillation-duration", 1.25),

            richsync_offset_s: parse_seconds(&raw("--blyrics-richsync-timing-offset")).unwrap_or(0.150),
            line_offset_s: parse_seconds(&raw("--blyrics-timing-offset")).unwrap_or(0.115),
            scroll_offset_s: parse_seconds(&raw("--blyrics-scroll-timing-offset")).unwrap_or(0.5),
            scroll_easing,
            line_scroll: if settings.line_scroll.is_empty()
                && LINE_SCROLL_SETTINGS
                    .iter()
                    .all(|(name, default)| !default.is_empty() || raw(&format!("--{name}")).is_empty())
            {
                LineScrollTimings::defaults(scroll_easing, !reduced_motion)
            } else {
                let lyric_easing = raw("--blyrics-lyric-scroll-timing-function");
                let lyric_easing =
                    if lyric_easing.is_empty() { "cubic-bezier(0.86, 0, 0.2, 1)" } else { &lyric_easing };
                read_line_scroll(container, &settings, !reduced_motion, lyric_easing, scroll_easing)
            },
            romanization_background: read_romanization_background(container),

            credits_opacity: num("--blyrics-credits-opacity", 0.2),
            credits_focused_opacity: num("--blyrics-credits-focused-opacity", 0.85),
            credits_fade_s: parse_seconds(&raw("--blyrics-credits-fade-duration"))
                .filter(|s| s.is_finite() && *s >= 0.0)
                .unwrap_or(0.3),
            line_effects: {
                // `--blyrics-line-blur` (and `-opacity`, `-saturate`, `-brightness`, `-scale`) holds
                // for both sides; a `-before` or `-after` variant replaces one side. A list's step
                // comes from its own `-step`, then its effect's, then `--blyrics-line-effects-step`, and
                // its `-easing` the same way.
                let list = |effect: &str, side: &str| {
                    let read = |text: String| {
                        if text.starts_with("formula(") {
                            (Vec::new(), Program::parse(&text).filter(|_| !reduced_motion))
                        } else {
                            (parse_list(&text, root_font_px), None)
                        }
                    };
                    let mut binding = read(raw(&format!("--blyrics-line-{effect}-{side}")));
                    if binding.0.is_empty() && binding.1.is_none() {
                        binding = read(raw(&format!("--blyrics-line-{effect}")));
                    }
                    EffectList {
                        values: binding.0,
                        program: binding.1,
                        step: resolve_step(&[
                            &raw(&format!("--blyrics-line-{effect}-{side}-step")),
                            &raw(&format!("--blyrics-line-{effect}-step")),
                            &raw("--blyrics-line-effects-step"),
                        ]),
                        easing: resolve_easing(&[
                            &raw(&format!("--blyrics-line-{effect}-{side}-easing")),
                            &raw(&format!("--blyrics-line-{effect}-easing")),
                            &raw("--blyrics-line-effects-easing"),
                        ]),
                    }
                };
                let effect = |name: &str| Effect { before: list(name, "before"), after: list(name, "after") };
                LineEffects {
                    opacity: effect("opacity"),
                    blur: effect("blur"),
                    saturate: effect("saturate"),
                    brightness: effect("brightness"),
                    scale: effect("scale"),
                    scale_x: if reduced_motion { Effect::default() } else { effect("scale-x") },
                    weight: if reduced_motion { Effect::default() } else { effect("weight") },
                }
            },
            line_hover: LineHover {
                color: read_color(&dom::doc_of(container), &raw("--blyrics-line-hover-color")),
                bg: read_color(&dom::doc_of(container), &raw("--blyrics-line-hover-bg-color")),
                border: read_color(&dom::doc_of(container), &raw("--blyrics-line-hover-border-color")),
                ..LineHover::parse(
                    &raw("--blyrics-line-hover-opacity"),
                    &raw("--blyrics-line-hover-blur"),
                    &raw("--blyrics-line-hover-scale"),
                    secs("--blyrics-line-hover-duration", 0.2),
                    ease("--blyrics-line-hover-easing", Easing::EASE),
                    root_font_px,
                )
            },
            line_opacity_browsing: fraction(&raw("--blyrics-line-opacity-browsing")),
            fade_top: fade("--blyrics-fade-top"),
            fade_bottom: fade("--blyrics-fade-bottom"),
            word_rise_extra_s: parse_seconds(&raw("--blyrics-word-rise-extra-duration")).unwrap_or(0.2).max(0.0),
            word_rise_easing: ease("--blyrics-word-rise-easing", Easing::EASE),
            weight_stages: crate::weights::Stages::parse(&raw("--blyrics-font-weight-stages")),
            pulse: WordPulse {
                letter: !reduced_motion && raw("--blyrics-word-pulse-scope") == "letter",
                weight: if reduced_motion { 0. } else { num("--blyrics-word-pulse-weight", 0.).clamp(-800., 800.) },
                width: if reduced_motion { 0. } else { num("--blyrics-word-pulse-width", 0.).clamp(-0.25, 0.25) },
                start: fraction(&raw("--blyrics-word-pulse-start")).unwrap_or(0.).min(0.99),
                attack_s: secs("--blyrics-word-pulse-attack", 0.085),
                attack_easing: ease("--blyrics-word-pulse-attack-easing", Easing::EASE_OUT),
                hold_s: parse_seconds(&raw("--blyrics-word-pulse-hold")).unwrap_or_default().max(0.),
                settle_s: secs("--blyrics-word-pulse-settle", 0.6),
                settle_easing: match raw("--blyrics-word-pulse-settle-easing").as_str() {
                    "" => None,
                    value => Some(Easing::parse(value)),
                },
            },
            backing_color: read_color(&dom::doc_of(container), &raw("--blyrics-backing-color")),
            ring_wave_s: secs("--blyrics-ring-wave-duration", 0.7),
            ring_lobes: num("--blyrics-ring-lobes", 9.).round().clamp(1., 12.),
            ring_amplitude: num("--blyrics-ring-amplitude", 0.8).clamp(0., 1.1),
            instrumental_icon: InstrumentalIcon::parse(&raw("--blyrics-instrumental-icon")),
            instrumental_pulse_scale: num("--blyrics-instrumental-pulse-scale", 1.0).max(0.0),
            instrumental_pulse_opacity: num("--blyrics-instrumental-pulse-opacity", 1.0).clamp(0.0, 1.0),
            instrumental_pulse_s: secs("--blyrics-instrumental-pulse-duration", 1.5),
            instrumental_idle_opacity: num("--blyrics-instrumental-idle-opacity", 1.0).clamp(0.0, 1.0),
            no_lyrics_text: css_string(&raw("--blyrics-no-lyrics-text")),
            no_lyrics_icon: css_string(&raw("--blyrics-no-lyrics-icon")).filter(|t| !t.trim().is_empty()),
            settings,
        }
    }

    /// The soft edge of the sweep, in word widths.
    pub fn swipe_fade(&self) -> f32 {
        (self.swipe_end_to - self.swipe_start_to).max(1e-3)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pulse_uses_the_whole_word_and_settles_in_media_time() {
        let p = WordPulse {
            letter: false,
            weight: 500.,
            width: 0.,
            start: 0.25,
            attack_s: 0.1,
            attack_easing: Easing::EASE_OUT,
            hold_s: 0.,
            settle_s: 2.,
            settle_easing: None,
        };
        assert_eq!(p.share(0.2, 1.), 0.);
        assert_eq!(p.share(0.5, 1.), 1.);
        assert_eq!(p.share(2., 1.), 0.25);
        let held = WordPulse { hold_s: 0.3, ..p };
        assert_eq!(held.share(1.25, 1.), 1.);
        assert_eq!(p.share(3., 1.), 0.);
        assert_eq!(p.share(1., 1.), 1.);
        assert_eq!(p.share(1., 0.), 0.);
        assert_eq!(p.cluster(0.5, 1., 0., 0.5), 1.);
        assert_eq!(p.cluster(0.5, 1., 0.5, 0.5), 0.);
        assert!(p.cluster(1., 1., 0., 0.5) < p.cluster(1., 1., 0.5, 0.5));
    }

    #[test]
    fn short_letters_overlap_without_rushing_the_attack_or_cutting_off_the_hold() {
        let pulse = WordPulse {
            letter: true,
            weight: 400.,
            width: 0.125,
            start: 0.,
            attack_s: 0.18,
            attack_easing: Easing::EASE_IN_OUT,
            hold_s: 0.14,
            settle_s: 0.68,
            settle_easing: Some(Easing::EASE_IN_OUT),
        };
        // Each cluster has only 20ms of lyric time.
        let sample = |t| pulse.cluster(t, 0.2, 0., 0.1);
        assert!(sample(0.02) > 0. && sample(0.02) < 0.05);
        assert!((sample(0.09) - 0.5).abs() < 0.001);
        assert!(pulse.cluster(0.09, 0.2, 0.1, 0.1) < sample(0.09));
        assert_eq!(sample(0.18), 1.);
        assert_eq!(sample(0.31), 1.);
        assert!(sample(0.34) > 0.99);
        assert!((sample(0.66) - 0.5).abs() < 0.001);
        assert_eq!(sample(1.01), 0.);
        // A sustained letter holds until its own cue ends.
        assert_eq!(pulse.cluster(1.1, 1., 0., 1.), 1.);
    }

    #[test]
    fn distance_curves_interpolate_and_hold_their_last_value() {
        assert_eq!(parse_list("1 0.88, 0.72 0.52", 16.0), vec![1.0, 0.88, 0.72, 0.52]);
        assert_eq!(parse_list("0 1.125px 0.25rem", 16.0), vec![0.0, 1.125, 4.0]);
        assert!(parse_list("", 16.0).is_empty());
        let effects = LineEffects {
            opacity: after(lines(&[1.0, 0.5, 0.0])),
            blur: after(lines(&[0.0, 2.0])),
            ..Default::default()
        };
        let pair = |look: LineLook| (look.opacity, look.blur);
        assert_eq!(pair(effects.at(away(0.0))), (1.0, 0.0));
        assert_eq!(pair(effects.at(away(0.5))), (0.75, 1.0));
        assert_eq!(pair(effects.at(away(5.0))), (0.0, 2.0));
        // Nothing set for lines before: untouched.
        assert_eq!(effects.at(away(-3.0)), LineLook::PLAIN);
        let filters = LineEffects {
            saturate: Effect { before: lines(&[1.0, 0.8]), ..Default::default() },
            brightness: after(lines(&[1.0, 1.2])),
            ..Default::default()
        };
        assert_eq!(filters.at(away(-2.0)).saturate, 0.8);
        assert_eq!(filters.at(away(2.0)).saturate, 1.0);
        assert!((filters.at(away(0.5)).brightness - 1.1).abs() < 1e-6);
        // A reader scrolling eases every value back to plain.
        assert_eq!(effects.at(away(5.0)).scaled(0.0), LineLook::PLAIN);
    }

    fn lines(values: &[f32]) -> EffectList {
        EffectList { program: None, values: values.to_vec(), step: Step::Lines, easing: Easing::Linear }
    }

    fn timed(values: &[f32], step_s: f32) -> EffectList {
        EffectList { program: None, values: values.to_vec(), step: Step::Time(step_s), easing: Easing::Linear }
    }

    fn after(list: EffectList) -> Effect {
        Effect { after: list, ..Default::default() }
    }

    /// `lines` from the followed lines, and as many seconds.
    fn away(lines: f32) -> LineDistance {
        LineDistance { inputs: Inputs::default(), lines, seconds: lines }
    }

    #[test]
    fn a_line_is_measured_in_lines_and_in_its_own_time() {
        // A line sung from 10s until 12s.
        assert_eq!(
            LineDistance::new(3.0, 10.0, 12.0, 9.0),
            LineDistance { inputs: Inputs::default(), lines: 3.0, seconds: 1.0 }
        );
        assert_eq!(LineDistance::new(3.0, 10.0, 12.0, 11.0).seconds, 0.0, "0 while sung, wherever the scroll is");
        assert_eq!(LineDistance::new(-1.0, 10.0, 12.0, 13.5).seconds, -1.5);
        let blur = after(timed(&[0.0, 2.0], 0.5));
        assert_eq!(
            blur.at(LineDistance { inputs: Inputs::default(), lines: 0.0, seconds: 0.25 }),
            Some(1.0),
            "half a step to go"
        );
        assert_eq!(
            blur.at(LineDistance { inputs: Inputs::default(), lines: 9.0, seconds: 0.0 }),
            Some(0.0),
            "sung, the scroll far away"
        );
    }

    #[test]
    fn each_list_counts_in_its_own_steps() {
        // Blur fades in by time ahead and out by lines behind; opacity counts lines on both sides.
        let effects = LineEffects {
            blur: Effect { before: lines(&[0.0, 4.0]), after: timed(&[0.0, 8.0], 2.0) },
            opacity: Effect { before: lines(&[1.0, 0.5]), after: lines(&[1.0, 0.5]) },
            ..Default::default()
        };
        // Next in line by the scroll, but 1s from its start.
        let next = LineDistance { inputs: Inputs::default(), lines: 1.0, seconds: 1.0 };
        assert_eq!((effects.at(next).blur, effects.at(next).opacity), (4.0, 0.5));
        // Followed by the scroll already, still 1s away: blurred by time, at full opacity by lines.
        let reached = LineDistance { inputs: Inputs::default(), lines: 0.0, seconds: 1.0 };
        assert_eq!((effects.at(reached).blur, effects.at(reached).opacity), (4.0, 1.0));
        // Over, and the scroll has moved on a line: the before lists, in lines.
        let over = LineDistance { inputs: Inputs::default(), lines: -1.0, seconds: -3.0 };
        assert_eq!((effects.at(over).blur, effects.at(over).opacity), (4.0, 0.5));
        // A before list in time and an after list in lines: a line still sung that the scroll has
        // left behind is not before by time, so it takes the after list's first value.
        let mixed = Effect { before: timed(&[0.0, 3.0], 1.0), after: lines(&[0.0, 6.0]) };
        assert_eq!(mixed.at(LineDistance { inputs: Inputs::default(), lines: -1.0, seconds: 0.0 }), Some(0.0));
        assert_eq!(mixed.at(LineDistance { inputs: Inputs::default(), lines: 0.0, seconds: -0.5 }), Some(1.5));
        assert_eq!(mixed.at(LineDistance { inputs: Inputs::default(), lines: 2.0, seconds: 5.0 }), Some(6.0));
    }

    #[test]
    fn a_list_takes_the_most_specific_step_set() {
        assert_eq!(resolve_step(&["", "1s", "none"]), Step::Time(1.0), "the effect's step over the shared one");
        assert_eq!(resolve_step(&["none", "2s", "1s"]), Step::Lines, "none counts lines whatever is shared");
        assert_eq!(resolve_step(&["lines", "2s"]), Step::Lines);
        assert_eq!(resolve_step(&["", "bogus", "500ms"]), Step::Time(0.5), "unreadable ones are passed over");
        assert_eq!(resolve_step(&["0s", "", "1s"]), Step::Time(1.0), "a step must be longer than nothing");
        assert_eq!(resolve_step(&["", "", ""]), Step::Lines);
        assert_eq!(resolve_step(&["lines 1s", "2s"]), Step::Nearer(1.0));
        assert_eq!(resolve_step(&["  lines  800ms "]), Step::Nearer(0.8));
        assert_eq!(resolve_step(&["lines 0s", "lines bogus", "2s"]), Step::Time(2.0));
    }

    #[test]
    fn a_nearer_step_counts_lines_until_time_is_nearer() {
        let blur = Effect {
            before: EffectList { step: Step::Nearer(1.0), ..lines(&[0.0, 4.0]) },
            after: EffectList { step: Step::Nearer(1.0), ..lines(&[0.0, 8.0]) },
        };
        let at =
            |lines: f32, seconds: f32| blur.at(LineDistance { inputs: Inputs::default(), lines, seconds }).unwrap();
        // The next line, 3s off: a line away. Under a second off, by time, down to sharp at its start.
        assert_eq!(at(1.0, 3.0), 8.0);
        assert_eq!(at(1.0, 1.0), 8.0, "the two meet at a second");
        assert_eq!(at(1.0, 0.25), 2.0);
        assert_eq!(at(1.0, 0.0), 0.0, "sung");
        // Two lines and 5s off stays two lines (the last value), however far in time.
        assert_eq!(at(2.0, 5.0), 8.0);
        // Reached by the scroll early, a line is as near as the lines say.
        assert_eq!(at(0.0, 0.6), 0.0);
        // Just sung and left by the scroll: faded by time over its first second, then by lines.
        assert_eq!(at(-1.0, -0.5), 2.0);
        assert_eq!(at(-1.0, -4.0), 4.0);
        // Still followed by the scroll after its words end: not before yet.
        assert_eq!(at(0.0, -0.5), 0.0);
    }

    #[test]
    fn easing_runs_from_value_to_value_as_the_song_plays() {
        let ease_in = Easing::EASE_IN;
        // After: a line 1.5 steps away moves from 8 toward 4 as its start nears, so ease-in has
        // barely left 8 at the start of that step and changes fastest as it lands on 4.
        let blur = after(EffectList { easing: ease_in, ..timed(&[0.0, 4.0, 8.0], 1.0) });
        let early = blur.at(away(1.9)).unwrap();
        let late = blur.at(away(1.1)).unwrap();
        assert!(early > 7.9 && (late - 4.0) > 0.0, "{early} {late}");
        assert!((8.0 - early) < (late - 4.0), "slow out of 8, fast into 4");
        assert_eq!(blur.at(away(1.0)), Some(4.0), "whole steps land on their values");
        // Before: the same curve runs away from the sung line.
        let fade = Effect { before: EffectList { easing: ease_in, ..lines(&[1.0, 0.0]) }, ..Default::default() };
        assert!(fade.at(away(-0.2)).unwrap() > 0.9, "ease-in leaves the sung value slower than linear (0.8)");
        assert_eq!(fade.at(away(-1.0)), Some(0.0));
        // Unset is linear, and the most specific easing set wins.
        assert_eq!(resolve_easing(&["", "", ""]), Easing::Linear);
        assert_eq!(resolve_easing(&["", "ease-out", "ease-in"]), Easing::EASE_OUT);
        assert_eq!(resolve_easing(&["linear", "", "ease-in"]), Easing::Linear);
    }

    #[test]
    fn scale_lists_replace_the_resting_scale_on_their_side() {
        let effects = LineEffects { scale: after(lines(&[1.0, 0.9, 0.8])), ..Default::default() };
        assert_eq!(effects.scale_at(away(1.5)), Some(0.85));
        assert_eq!(effects.scale_at(away(9.0)), Some(0.8));
        assert_eq!(effects.scale_at(away(-1.0)), None, "no list before: the theme's resting scale");
        assert!(!effects.is_empty());
    }

    #[test]
    fn strings_and_icons() {
        assert_eq!(css_string("\"No lyrics found\""), Some("No lyrics found".into()));
        assert_eq!(css_string("'it\\'s'"), Some("it's".into()));
        assert_eq!(css_string("\"\\266B\""), Some("♫".into()));
        assert_eq!(css_string("\"\\266B  x\""), Some("♫ x".into()));
        assert_eq!(css_string("none"), None);
        assert_eq!(InstrumentalIcon::parse("\"♫\""), InstrumentalIcon::Text("♫".into()));
        assert_eq!(InstrumentalIcon::parse("ring"), InstrumentalIcon::Ring);
        assert_eq!(InstrumentalIcon::parse("dots"), InstrumentalIcon::Dots);
        assert_eq!(InstrumentalIcon::parse(""), InstrumentalIcon::Note);
        assert_eq!(InstrumentalIcon::parse("note"), InstrumentalIcon::Note);
    }

    #[test]
    fn text_shadows_read_like_css() {
        let shadows =
            parse_text_shadows("0 .3rem .5rem rgba(0, 0, 0, .15), hsl(0, 0%, 0%, .5) 1px 2px", 20.0, 16.0, "black");
        assert_eq!(
            shadows,
            vec![
                TextShadow { color: "rgba(0, 0, 0, .15)".into(), x: 0.0, y: 4.8, blur: 8.0 },
                TextShadow { color: "hsl(0, 0%, 0%, .5)".into(), x: 1.0, y: 2.0, blur: 0.0 },
            ]
        );
        // No colour, or currentColor, is the text's own.
        assert_eq!(
            parse_text_shadows("0 0 0.5em, currentColor 1px 1px", 20.0, 16.0, "white"),
            vec![
                TextShadow { color: "white".into(), x: 0.0, y: 0.0, blur: 10.0 },
                TextShadow { color: "white".into(), x: 1.0, y: 1.0, blur: 0.0 },
            ]
        );
        // What it cannot read is left out, and the rest kept.
        assert_eq!(parse_text_shadows("0 0 2vw red, 0 1px red", 20.0, 16.0, "black").len(), 1);
        assert!(parse_text_shadows("none", 20.0, 16.0, "black").is_empty());
        assert!(parse_text_shadows("", 20.0, 16.0, "black").is_empty());
    }

    #[test]
    fn hover_reads_what_the_theme_sets_and_nothing_else() {
        let hover = LineHover::parse("1", "blur(0)", "1.04", 0.2, Easing::EASE, 16.0);
        assert_eq!((hover.opacity, hover.blur_px, hover.scale), (Some(1.0), Some(0.0), Some(1.04)));
        let hover = LineHover::parse("80%", "0.25rem", "", 0.2, Easing::EASE, 16.0);
        assert_eq!((hover.opacity, hover.blur_px, hover.scale), (Some(0.8), Some(4.0), None));
        assert!(!LineHover::parse("", "", "", 0.2, Easing::EASE, 16.0).is_set());
        assert_eq!(LineHover::parse("", "none", "", 0.2, Easing::EASE, 16.0).blur_px, Some(0.0));
    }

    #[test]
    fn transforms_compose_in_order() {
        let m = Motion::parse("translateX(0.05em) scaleX(1.025)");
        assert!((m.tx_em - 0.05).abs() < 1e-6);
        assert!((m.sx - 1.025).abs() < 1e-6);
        let lift = Motion::parse("translateY(-0.0375em)");
        assert!((lift.ty_em + 0.0375).abs() < 1e-6);
    }

    #[test]
    fn comment_settings() {
        let s = CommentSettings::parse(
            "/* blyrics-target-scroll-pos-ratio = 0.42; */ .x{} /* blyrics-letter-wave = false; */",
        );
        assert!((s.target_scroll_ratio - 0.42).abs() < 1e-6);
        assert_eq!(s.letter_wave, LetterWave::Off);
        let s = CommentSettings::parse("/* blyrics-letter-wave = long; blyrics-long-word-max-letters = 8; */");
        assert_eq!((s.letter_wave, s.long_word_max_letters), (LetterWave::Long, 8));
        let s = CommentSettings::parse(
            "/* blyrics-line-scroll-duration = 600ms; blyrics-line-scroll-duration = 700ms;
                blyrics-line-scroll-above-start-easing = linear; blyrics-line-scroll-translate-y-end = 4px; */",
        );
        let set = |key: &str| s.line_scroll.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str());
        assert_eq!(set("blyrics-line-scroll-duration"), Some("700ms"), "the last one wins");
        assert_eq!(set("blyrics-line-scroll-above-start-easing"), Some("linear"));
        assert_eq!(s.line_scroll.len(), 2, "translates are not read");
    }

    #[test]
    fn seconds() {
        assert_eq!(parse_seconds("750ms"), Some(0.75));
        assert_eq!(parse_seconds("0.166s"), Some(0.166));
    }
}
