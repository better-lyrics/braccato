//! Portable theme inputs. Hosts can feed resolved properties and tracks directly.
//! The stylesheet reader only consumes renderer rules emitted by the RICS compiler.
use crate::layout::{LineBox, Rgba};
use crate::song::Align;
use crate::theme::{fraction, split_top_level, CommentSettings, Motion, Theme};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum LayoutMode {
    #[default]
    Scroll,
    Stage,
    Pip,
    PipStage,
}
impl LayoutMode {
    pub fn stage(self) -> bool {
        matches!(self, Self::Stage | Self::PipStage)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Host {
    pub mode: LayoutMode,
    pub root: f32,
    pub page_width: Option<f32>,
    pub fullscreen: bool,
    pub reduced_motion: bool,
    pub stage_scale: f32,
    pub stylized: bool,
    pub playing: bool,
}
impl Default for Host {
    fn default() -> Self {
        Self {
            mode: LayoutMode::Scroll,
            root: 10.,
            page_width: None,
            fullscreen: false,
            reduced_motion: false,
            stylized: true,
            playing: true,
            stage_scale: 1.,
        }
    }
}
impl Host {
    pub(crate) fn insets(&self, height: f32) -> (f32, f32) {
        if self.mode == LayoutMode::Pip {
            (height * 0.12, height * 0.16)
        } else {
            (0., 0.)
        }
    }
    pub fn bottom(&self, measured: &crate::layout::Measured, theme: &Theme, vh: f32, top: f32) -> f32 {
        if self.mode.stage() {
            return 0.;
        }
        if let Some(px) = theme.typography.content_bottom {
            return px;
        }
        let last = measured.credits.as_ref().map(|c| &c.geometry).filter(|c| c.height > 0.).or(measured.lines.last());
        let below = vh * (1. - theme.target_scroll_ratio);
        last.map_or(0., |line| (below - line.height * 0.5).max(vh - measured.content_height - top).max(0.).ceil())
    }
    pub fn top(&self, measured: &crate::layout::Measured, theme: &Theme, height: f32) -> f32 {
        if self.mode.stage() {
            return 0.;
        }
        if let Some(px) = theme.typography.content_top {
            return px;
        }
        let target =
            (height * theme.target_scroll_ratio - measured.lines.first().map_or(0., |g| g.height * 0.5)).max(0.);
        if self.mode == LayoutMode::Pip {
            target.max(self.root * 0.5)
        } else if self.fullscreen {
            target
        } else {
            2. * self.root
        }
    }
    pub fn resolve(&self, program: &ThemeProgram, viewport: (f32, f32)) -> Theme {
        let root = self.root.clamp(1., 256.);
        let page = (self.page_width.filter(|w| w.is_finite() && *w > 0.).unwrap_or(viewport.0), viewport.1);
        let size =
            |key: &str, default: f32| distance(&resolve(&program.values, key), root, root, page).unwrap_or(default);
        let mut theme =
            Theme::resolve(program.settings.clone(), root, page, self.reduced_motion, &program.keyframes, |key| {
                if self.mode != LayoutMode::Scroll
                    && matches!(
                        key,
                        "--blyrics-line-inset"
                            | "--blyrics-line-border-radius"
                            | "--blyrics-line-blur"
                            | "--blyrics-font-size"
                            | "--blyrics-translated-font-size"
                            | "--blyrics-font-weight"
                            | "--blyrics-letter-spacing"
                            | "--blyrics-padding"
                            | "--blyrics-scroll-timing-offset"
                            | "--blyrics-credits-padding-inline"
                            | "--blyrics-credits-color"
                            | "--blyrics-credits-font-size"
                            | "--blyrics-credits-opacity"
                            | "--blyrics-credits-focused-opacity"
                            | "--blyrics-animate-decoration-entry"
                    )
                {
                    let suffix = if key == "--blyrics-credits-focused-opacity" {
                        "credits-opacity"
                    } else {
                        &key["--blyrics-".len()..]
                    };
                    let modes: &[&str] = match self.mode {
                        LayoutMode::PipStage => &["pip", "stage"],
                        LayoutMode::Stage => &["stage"],
                        _ => &["pip"],
                    };
                    for mode in modes {
                        let name = format!("--blyrics-{mode}-{suffix}");
                        if program.values.contains_key(&name) {
                            let v = resolve(&program.values, &name);
                            if suffix == "animate-decoration-entry" {
                                return if v == "false" { "0".into() } else { "1".into() };
                            }
                            if self.mode != LayoutMode::Stage
                                && matches!(suffix, "font-size" | "translated-font-size" | "padding")
                            {
                                if let Some(n) = distance(&v, root, root, viewport) {
                                    let scale = if self.mode.stage() && suffix != "padding" {
                                        self.stage_scale.clamp(0.1, 4.)
                                    } else {
                                        1.
                                    };
                                    return format!("{}px", n * scale);
                                }
                            }
                            return v;
                        }
                    }
                }
                let value = match (self.mode, key) {
                    (LayoutMode::Pip, "--blyrics-font-size") => (viewport.0 * 0.05).clamp(root, root * 2.4),
                    (LayoutMode::Pip, "--blyrics-translated-font-size") => {
                        (viewport.0 * 0.025).clamp(root * 0.675, root * 1.5)
                    }
                    (LayoutMode::Pip, "--blyrics-padding") => (viewport.0 * 0.02).clamp(root * 0.25, root * 0.5),
                    (LayoutMode::PipStage, "--blyrics-font-size") => {
                        size(key, 3. * root) * self.stage_scale.clamp(0.1, 4.)
                    }
                    (LayoutMode::PipStage, "--blyrics-translated-font-size") => {
                        size(key, 2. * root) * self.stage_scale.clamp(0.1, 4.)
                    }
                    (_, "--blyrics-letter-animation") if !self.stylized => return "initial".into(),
                    (_, "--blyrics-animate-highlight-glow" | "--blyrics-animate-word-wobble") if !self.stylized => {
                        return "0".into()
                    }
                    (_, "--blyrics-scale" | "--blyrics-active-scale") if self.mode.stage() => return "1".into(),
                    _ => return resolve(&program.values, key),
                };
                format!("{value}px")
            });
        let scalar = |value: String| {
            let Some(p) = crate::formula::Program::parse(&value) else { return value };
            let inputs = crate::formula::Inputs {
                frame: crate::formula::FrameInputs { viewport, rate: 1., ..Default::default() },
                ..Default::default()
            };
            p.eval(&inputs).map_or(value, |n| n.to_string())
        };
        for key in program.values.keys() {
            let Some((id, field)) = key.strip_prefix("--blyrics-singer-").and_then(|k| k.split_once('-')) else {
                continue;
            };
            let value = scalar(resolve(&program.values, key));
            let singer = theme.typography.singers.entry(id.to_owned()).or_default();
            match field {
                "plate-origin" => singer.plate_origin = crate::theme::plate_origin(&value),
                "icon-origin" => singer.icon_origin = value.parse::<f32>().ok().filter(|n| (-4.0..=4.).contains(n)),
                "icon-margin-right" => {
                    singer.icon_margin_right = distance(&value, theme.typography.instrumental_size, root, viewport)
                        .map(|x| x.clamp(-4096., 4096.))
                }
                "align" => singer.align = align(&value),
                "active-color" => singer.active = read_color(&value),
                "color" => singer.inactive = read_color(&value),
                "glow-color" => singer.glow = read_color(&value),
                _ => {}
            }
        }
        if self.mode == LayoutMode::Pip {
            if let Some(ratio) = fraction(&scalar(resolve(&program.values, "--blyrics-pip-target-scroll-pos-ratio"))) {
                theme.target_scroll_ratio = ratio.clamp(0., 1.);
            }
        }
        if let Some(defaults) = theme.typography.singers.get("secondary").cloned() {
            for (id, s) in &mut theme.typography.singers {
                if id != "v1" {
                    s.align = s.align.or(defaults.align);
                    s.active = s.active.or(defaults.active);
                    s.inactive = s.inactive.or(defaults.inactive);
                    s.plate_origin = s.plate_origin.or(defaults.plate_origin);
                    s.icon_origin = s.icon_origin.or(defaults.icon_origin);
                    s.icon_margin_right = s.icon_margin_right.or(defaults.icon_margin_right);
                    s.glow = s.glow.or(defaults.glow);
                }
            }
        }
        if !self.mode.stage() {
            theme.typography.stage_box = None;
        } else if self.mode == LayoutMode::PipStage
            && viewport.0 <= viewport.1 * 0.8
            && resolve(&program.values, "--blyrics-line-stage-hide-portrait") == "true"
        {
            theme.typography.stage_box = Some(LineBox::default());
        }
        if self.mode.stage() {
            theme.mask = None;
            theme.fade_top = (0., 0.);
            theme.fade_bottom = (0., 0.);
        }
        theme
    }
}

#[derive(Default, Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Rule {
    pub conditions: Vec<String>,
    pub values: Properties,
    pub settings: Properties,
    pub keyframes: Keyframes,
}
#[derive(Default, Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct ThemeSource {
    #[serde(flatten)]
    pub base: ThemeProgram,
    pub rules: Vec<Rule>,
}
impl ThemeSource {
    pub fn select(&self, sync: crate::model::SyncType, playing: bool, fullscreen: bool) -> ThemeProgram {
        self.select_matching(sync, playing, fullscreen, false, |_| false)
    }
    pub fn select_at(
        &self,
        sync: crate::model::SyncType,
        playing: bool,
        fullscreen: bool,
        size: (f32, f32),
    ) -> ThemeProgram {
        self.select_matching(sync, playing, fullscreen, false, |term| viewport_matches(term, size))
    }
    pub(crate) fn select_matching(
        &self,
        sync: crate::model::SyncType,
        playing: bool,
        fullscreen: bool,
        hdr: bool,
        matches: impl Fn(&str) -> bool,
    ) -> ThemeProgram {
        let mut program = self.base.clone();
        let state = [
            sync.as_str(),
            if playing { "playing" } else { "paused" },
            if fullscreen { "fullscreen" } else { "windowed" },
            if hdr { "hdr" } else { "sdr" },
        ];
        for rule in &self.rules {
            if rule.conditions.iter().all(|term| state.contains(&term.as_str()) || matches(term)) {
                program.values.extend(rule.values.clone());
                program.keyframes.extend(rule.keyframes.clone());
                for (k, v) in &rule.settings {
                    program.settings.apply(k, v)
                }
            }
        }
        program
    }
}

fn viewport_matches(term: &str, (width, height): (f32, f32)) -> bool {
    let Some((kind, limit)) = term.strip_suffix("px)").and_then(|s| s.split_once('(')) else { return false };
    let Ok(limit) = limit.parse::<f32>() else { return false };
    match kind {
        "min-width" => width >= limit,
        "min-height" => height >= limit,
        "max-width" => width <= limit,
        "max-height" => height <= limit,
        _ => false,
    }
}
pub type Properties = BTreeMap<String, String>;
pub type Keyframes = BTreeMap<String, Vec<Keyframe>>;
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Keyframe {
    pub offset: String,
    pub values: Properties,
}
#[derive(Default, Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct ThemeProgram {
    pub values: Properties,
    pub keyframes: Keyframes,
    pub settings: CommentSettings,
}

fn blocks(mut css: &str) -> impl Iterator<Item = (&str, &str)> {
    std::iter::from_fn(move || {
        let mut quote = None;
        let mut start = None;
        let mut depth = 0usize;
        let mut escaped = false;
        for (i, c) in css.char_indices() {
            if escaped {
                escaped = false;
                continue;
            }
            if c == '\\' {
                escaped = true;
                continue;
            }
            if let Some(q) = quote {
                if c == q {
                    quote = None;
                }
                continue;
            }
            if c == '\'' || c == '"' {
                quote = Some(c);
                continue;
            }
            if c == '{' {
                start.get_or_insert(i);
                depth += 1;
            }
            if c == '}' {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    let k = start?;
                    let entry = (css[..k].trim(), &css[k + 1..i]);
                    css = &css[i + 1..];
                    return Some(entry);
                }
            }
        }
        None
    })
}

impl ThemeProgram {
    pub fn from_stylesheet(css: &str) -> Self {
        Self::import(css, None, None)
    }

    pub fn from_stylesheet_for(css: &str, sync: crate::model::SyncType, playing: bool, fullscreen: bool) -> Self {
        Self::import(css, Some((sync.as_str(), playing, fullscreen)), None)
    }

    pub fn from_stylesheet_at(
        css: &str,
        sync: crate::model::SyncType,
        playing: bool,
        fullscreen: bool,
        size: (f32, f32),
    ) -> Self {
        Self::import(css, Some((sync.as_str(), playing, fullscreen)), Some(size))
    }
    fn import(css: &str, state: Option<(&str, bool, bool)>, size: Option<(f32, f32)>) -> Self {
        let matches = |filter: &str| {
            state.is_some_and(|(sync, playing, full)| {
                filter.split_whitespace().all(|term| match term {
                    "playing" => playing,
                    "paused" => !playing,
                    "fullscreen" => full,
                    "windowed" => !full,
                    "sdr" => true,
                    other => other == sync || size.is_some_and(|s| viewport_matches(other, s)),
                })
            })
        };
        let scoped = |selector: &str| {
            let Some(mut scope) =
                selector.strip_prefix(":where(.brs-host").and_then(|v| v.strip_suffix(") > .blyrics-container"))
            else {
                return false;
            };
            while !scope.is_empty() {
                if let Some((term, next)) =
                    scope.strip_prefix(r#"[data-lyrics-viewport~=""#).and_then(|s| s.split_once(r#""]"#))
                {
                    if !matches(term) {
                        return false;
                    }
                    scope = next;
                    continue;
                }
                let Some((token, next)) = [
                    (r#"[data-lyrics-source-sync="richsync"]"#, "richsync"),
                    (r#"[data-lyrics-source-sync="synced"]"#, "synced"),
                    (r#"[data-lyrics-source-sync="none"]"#, "none"),
                    ("[data-lyrics-playing]", "playing"),
                    (":not([data-lyrics-playing])", "paused"),
                    ("[data-lyrics-hdr]", "hdr"),
                    (":not([data-lyrics-hdr])", "sdr"),
                    ("[data-lyrics-fullscreen]", "fullscreen"),
                    (":not([data-lyrics-fullscreen])", "windowed"),
                ]
                .into_iter()
                .find_map(|(prefix, term)| scope.strip_prefix(prefix).map(|rest| (term, rest))) else {
                    return false;
                };
                if !matches(token) {
                    return false;
                }
                scope = next;
            }
            true
        };
        let mut program = Self::default();
        let mut rest = css;
        let mut rules = String::new();
        while let Some((before, after)) = rest.split_once("/*") {
            rules.push_str(before);
            let Some((comment, tail)) = after.split_once("*/") else { break };
            let mut statements = comment.trim().split(';').peekable();
            let enabled = if let Some(scope) = statements.peek().and_then(|s| s.strip_prefix("@lyrics-if ")) {
                let enabled = matches(scope);
                statements.next();
                enabled
            } else {
                true
            };
            if enabled {
                for item in statements {
                    if let Some((key, value)) = item.split_once('=') {
                        program.settings.apply(key.trim(), value.trim())
                    }
                }
            }
            rest = tail;
        }
        rules.push_str(rest);
        let declarations = |body: &str| {
            body.split(';')
                .filter_map(|d| {
                    let (key, value) = d.split_once(':')?;
                    Some((key.trim().to_owned(), value.trim().trim_end_matches("!important").trim().to_owned()))
                })
                .collect::<Properties>()
        };
        for (selector, body) in blocks(&rules) {
            let selector = selector.rsplit_once(';').map_or(selector, |(_, tail)| tail.trim());
            if let Some(name) = selector.strip_prefix("@keyframes ") {
                program.keyframes.insert(
                    name.trim().into(),
                    blocks(body).map(|(k, v)| Keyframe { offset: k.into(), values: declarations(v) }).collect(),
                );
            } else if matches!(selector, ".blyrics-container" | ":root") || scoped(selector) {
                program.values.extend(declarations(body));
            }
        }
        program
    }
    pub fn theme(&self, root: f32) -> Theme {
        self.for_viewport(root, (1280., 720.))
    }
    pub fn for_viewport(&self, root: f32, viewport: (f32, f32)) -> Theme {
        Theme::resolve(self.settings.clone(), root, viewport, false, &self.keyframes, |key| resolve(&self.values, key))
    }
}

pub(crate) fn resolve(values: &Properties, key: &str) -> String {
    fn expand(mut value: &str, props: &Properties, budget: &mut usize) -> Option<String> {
        let mut out = String::new();
        while let Some((prefix, after)) = value.split_once("var(") {
            *budget = budget.checked_sub(1)?;
            out.push_str(prefix);
            let mut depth = 0;
            let i = after.find(|c| {
                match c {
                    '(' => depth += 1,
                    ')' if depth == 0 => return true,
                    ')' => depth -= 1,
                    _ => {}
                }
                false
            })?;
            let (key, fallback) = after[..i].split_once(',').unwrap_or((&after[..i], ""));
            out.push_str(&expand(props.get(key.trim()).map_or(fallback.trim(), String::as_str), props, budget)?);
            value = &after[i + 1..];
        }
        out.push_str(value);
        Some(out)
    }
    values.get(key).and_then(|v| expand(v, values, &mut 32)).unwrap_or_default()
}

pub(crate) fn duration_ms(expression: &str) -> Option<f64> {
    eval(expression, 24, &|expr| {
        if let Some(ms) = expr.strip_suffix("ms") {
            ms.parse().ok()
        } else if let Some(s) = expr.strip_suffix('s') {
            Some(s.parse::<f64>().ok()? * 1000.)
        } else {
            expr.parse().ok()
        }
    })
}
fn distance(expression: &str, em: f32, root: f32, viewport: (f32, f32)) -> Option<f32> {
    let mut expression = expression;
    if let Some(args) = expression.strip_prefix("responsive(").and_then(|v| v.strip_suffix(')')) {
        let parts = split_top_level(args, ',');
        expression = parts.first()?;
        for pair in &parts[1..] {
            let (limit, value) = pair.split_once(' ')?;
            let maximum = limit.starts_with("<=");
            let limit = limit.trim_start_matches("<=").strip_suffix("px")?.parse::<f32>().ok()?;
            if if maximum { viewport.0 <= limit } else { viewport.0 >= limit } {
                expression = value.trim();
            }
        }
    }
    eval(expression, 24, &|expr| {
        for (suffix, multiplier) in [
            ("rem", root),
            ("em", em),
            ("px", 1.),
            ("%", em * 0.01),
            ("cqw", viewport.0 * 0.01),
            ("vw", viewport.0 * 0.01),
            ("vh", viewport.1 * 0.01),
        ] {
            if let Some(n) = expr.strip_suffix(suffix) {
                return Some(n.parse::<f64>().ok()? * multiplier as f64);
            }
        }
        expr.parse().ok()
    })
    .map(|v| v as f32)
    .filter(|v| v.is_finite())
}
fn eval(expr: &str, depth: u8, literal: &impl Fn(&str) -> Option<f64>) -> Option<f64> {
    let next = depth.checked_sub(1)?;
    let expr = expr.trim();
    for operators in ["+-", "*/"] {
        let mut n = 0;
        for (i, c) in expr.char_indices().rev() {
            if c == ')' {
                n += 1;
            } else if c == '(' {
                n -= 1;
            } else if n == 0 && i > 0 && operators.contains(c) {
                let a = eval(&expr[..i], next, literal)?;
                let b = eval(&expr[i + 1..], next, literal)?;
                return Some(match c {
                    '+' => a + b,
                    '-' => a - b,
                    '*' => a * b,
                    _ => a / b,
                });
            }
        }
    }
    if let Some((func, args)) = expr.strip_suffix(')').and_then(|s| s.split_once('(')) {
        let mut parts = split_top_level(args, ',').into_iter().map(|s| eval(s, next, literal));
        let a = parts.next()??;
        return match func {
            "" | "calc" => Some(a),
            "min" => Some(a.min(parts.next()??)),
            "max" => Some(a.max(parts.next()??)),
            "clamp" => Some(parts.next()??.min(parts.next()??).max(a)),
            "hypot" => Some(a.hypot(parts.next()??)),
            "log" => Some(a.log(parts.next()??)),
            _ => None,
        };
    }
    literal(expr)
}

pub(crate) fn read_color(text: &str) -> Option<Rgba> {
    fn parse(text: &str, depth: u8) -> Option<Rgba> {
        let next = depth.checked_sub(1)?;
        if let Some(inner) = text.strip_prefix("light-dark(").and_then(|v| v.strip_suffix(')')) {
            let parts = split_top_level(inner, ',');
            if parts.len() != 2 {
                return None;
            }
            return parse(parts[1], next);
        }
        if text.starts_with("oklab(from ") || text.starts_with("oklch(from ") {
            let lab = text.starts_with("oklab(");
            let inner = text[11..].strip_suffix(')')?;
            let pieces = split_top_level(inner, '/');
            let args = split_top_level(pieces.first()?, ' ');
            if args.len() != 4 || pieces.len() > 2 {
                return None;
            }
            let base = color::AlphaColor::<color::Srgb>::new(parse(args[0], next)?);
            let [l, a, b, alpha] =
                if lab { base.convert::<color::Oklab>().components } else { base.convert::<color::Oklch>().components };
            let channel = |expr: &str| {
                let n = eval(expr, 32, &|key| match key {
                    "l" => Some(l as f64),
                    "a" if lab => Some(a as f64),
                    "b" if lab => Some(b as f64),
                    "c" if !lab => Some(a as f64),
                    "h" if !lab => Some(b as f64),
                    "alpha" => Some(alpha as f64),
                    n => n.parse().ok(),
                })? as f32;
                n.is_finite().then_some(n)
            };
            let rgba = [
                channel(args[1])?,
                channel(args[2])?,
                channel(args[3])?,
                channel(pieces.get(1).copied().unwrap_or("alpha"))?,
            ];
            return Some(if lab {
                color::AlphaColor::<color::Oklab>::new(rgba).convert::<color::Srgb>().components
            } else {
                color::AlphaColor::<color::Oklch>::new(rgba).convert::<color::Srgb>().components
            });
        }
        if let Some(inner) = text.strip_prefix("color-mix(").and_then(|v| v.strip_suffix(')')) {
            let parts = split_top_level(inner, ',');
            let color = |v: &str| {
                let (c, w) = v
                    .rsplit_once(' ')
                    .and_then(|(c, w)| Some((c, Some(w.strip_suffix('%')?.parse::<f32>().ok()? / 100.))))
                    .unwrap_or((v, None));
                Some((parse(c, next)?, w))
            };
            let (a, x) = color(parts.get(1)?)?;
            let (b, y) = color(parts.get(2)?)?;
            let x = x.unwrap_or(1. - y.unwrap_or(0.5));
            let y = y.unwrap_or(1. - x);
            let alpha = a[3] * x + b[3] * y;
            let mut rgba = [0.; 4];
            if alpha > 0. {
                for i in 0..3 {
                    rgba[i] = (a[i] * a[3] * x + b[i] * b[3] * y) / alpha;
                }
            }
            rgba[3] = alpha / (x + y).max(1.);
            return Some(rgba);
        }
        if let Some(rest) = text.strip_prefix("color(from ").and_then(|v| v.strip_suffix(')')) {
            let (c, alpha) = rest.rsplit_once('/')?;
            let mut value = parse(split_top_level(c, ' ').first()?, next)?;
            value[3] = fraction(alpha.trim())?;
            return Some(value);
        }
        Some(color::parse_color(text).ok()?.to_alpha_color::<color::Srgb>().components.map(|v| v.clamp(0., 1.)))
    }
    let value = parse(text.trim(), 12)?;
    value.iter().all(|n| n.is_finite()).then(|| value.map(|n| n.clamp(0., 1.)))
}

#[derive(Clone, Debug, Default)]
pub struct Singer {
    pub align: Option<Align>,
    pub active: Option<Rgba>,
    pub inactive: Option<Rgba>,
    pub plate_origin: Option<f32>,
    pub icon_origin: Option<f32>,
    pub icon_margin_right: Option<f32>,
    pub glow: Option<Rgba>,
}

#[derive(Clone, Debug)]
pub struct Typography {
    pub singers: BTreeMap<String, Singer>,
    pub active_shadows: Vec<(Rgba, f32, f32, f32)>,
    pub hot_shadows: Vec<(Rgba, f32, f32, f32)>,
    pub shadows: Vec<(Rgba, f32, f32, f32)>,
    pub backing_margin: f32,
    pub backing_weight: f32,
    pub balance: bool,
    pub word_spacing: f32,
    pub optical: bool,
    pub backing_opacity: f32,
    pub backing_leading: Option<f32>,
    pub backing_spacing: Option<f32>,
    pub paired_color: Option<Rgba>,
    pub credit_align: Option<Align>,
    pub credit_family: String,
    pub credit_leading: f32,
    pub credit_margin_top: f32,
    pub credit_padding: [f32; 3],
    pub backing_size: f32,
    pub paired_size: Option<f32>,
    pub long_glow: Option<Rgba>,
    pub long_threshold: f32,
    pub family: String,
    pub size: f32,
    pub weight: f32,
    pub leading: f32,
    pub spacing: f32,
    pub align: Option<Align>,
    pub padding: f32,
    pub inset: f32,
    pub content_top: Option<f32>,
    pub content_bottom: Option<f32>,
    pub content_left: f32,
    pub content_right: f32,
    pub instrumental_align: Option<Align>,
    pub instrumental_size: f32,
    pub instrumental_leading: f32,
    pub active: Rgba,
    pub inactive: Rgba,
    pub glow: Rgba,
    pub past_opacity: f32,
    pub upcoming_opacity: f32,
    pub active_opacity: f32,
    pub variations: String,
    pub rest: Motion,
    pub(crate) backdrop: Vec<crate::backdrop::Gradient>,
    pub(crate) active_backdrop: Vec<crate::backdrop::Gradient>,
    pub(crate) backdrop_opacity: f32,
    pub(crate) margin_inline: f32,
    pub(crate) margin_block: f32,
    pub(crate) margin_top: Option<f32>,
    pub icon_box: LineBox,
    pub icon_padding: f32,
    pub credit_box: LineBox,
    pub credit_fit: bool,
    pub line_box: LineBox,
    pub stage_box: Option<LineBox>,
    pub rtl_align: Option<Align>,
    pub rtl_spacing: f32,
    pub instrumental_padding: f32,
    pub instrumental_color: Option<Rgba>,
    pub credit_color: Rgba,
    pub translation: DecorationStyle,
    pub romanization: DecorationStyle,
    pub pill: Rgba,
    pub pill_solid: bool,
    pub message_size: f32,
    pub message_weight: f32,
    pub message_spacing: f32,
    pub message_color: Option<Rgba>,
    pub message_align: Option<Align>,
    pub icon_size: f32,
    pub icon_weight: f32,
    pub icon_color: Option<Rgba>,
    pub icon_leading: f32,
    pub icon_gap: f32,
    pub credit_size: f32,
    pub credit_weight: f32,
    pub credit_spacing: f32,
    pub pill_radius: f32,
    pub credits_label: String,
}
#[derive(Clone, Debug)]
pub struct DecorationStyle {
    pub family: String,
    pub leading: f32,
    pub size: f32,
    pub weight: f32,
    pub spacing: f32,
    pub align: Option<Align>,
    pub visible: bool,
    pub color: Rgba,
    pub active: Option<Rgba>,
    pub margin: [f32; 4],
    pub padding: [f32; 4],
}
fn align(value: &str) -> Option<Align> {
    match value {
        "start" | "left" => Some(Align::Left),
        "end" | "right" => Some(Align::Right),
        "center" => Some(Align::Center),
        _ => None,
    }
}
impl Typography {
    pub(crate) fn singer(&self, id: Option<&str>) -> Option<&Singer> {
        let id = id?;
        self.singers.get(id).or_else(|| if id == "v1" { None } else { self.singers.get("secondary") })
    }

    pub(crate) fn read(raw: impl Fn(&str) -> String, root: f32, viewport: (f32, f32)) -> Self {
        let prop = |name: &str| raw(&format!("--blyrics-{name}"));
        let num =
            |name: &str, default: f32| prop(name).parse::<f32>().ok().filter(|n| n.is_finite()).unwrap_or(default);
        let len = |name: &str, em: f32, default: f32| {
            let s = prop(name);
            if s.is_empty() {
                default
            } else {
                distance(&s, em, root, viewport).unwrap_or(default)
            }
        };
        let size = len("font-size", root, 3. * root).clamp(1., 256.);
        let color = |name: &str| read_color(&prop(name));
        let active = color("lyric-active-color").or_else(|| color("text-color")).unwrap_or([1.; 4]);
        let mut inactive = color("text-color").unwrap_or([1.; 4]);
        inactive[3] = num("inactive-opacity", 0.3);
        let translated = color("translated-color").unwrap_or([1., 1., 1., 0.6]);
        let pill = color("romanized-bg-color");
        let leading = num("line-height", 1.333);
        let label = prop("credits-label");
        let spacing = len("letter-spacing", size, 0.);
        let message_size = len("message-size", size, size).clamp(1., 256.);
        let icon_size = len("icon-size", size, size).clamp(1., 256.);
        let secondary_size = len("translated-font-size", size, 2. * root).clamp(1., 256.);
        let credit_size = len("credits-font-size", size, (0.4 * size).max(12.)).max(12.);
        let backing_size = len("backing-font-size", size, 0.75 * size).clamp(1., 256.);
        let instrumental_size = len("instrumental-font-size", size, size).clamp(1., 256.);
        let decoration = |name: &str, roman: bool| {
            let field = |key: &str| format!("{name}-{key}");
            let em = if roman {
                len("romanized-font-size", size, secondary_size * 0.8).clamp(1., 256.)
            } else {
                secondary_size
            };
            let edges = |key: &str, default: [f32; 4]| {
                let value = prop(&field(key));
                let sizes = split_top_level(&value, ' ')
                    .iter()
                    .filter_map(|s| distance(s, em, root, viewport))
                    .collect::<Vec<_>>();
                match sizes.as_slice() {
                    [x] => [*x; 4],
                    [v, h] => [*h, *v, *h, *v],
                    [t, h, b] => [*h, *t, *h, *b],
                    [t, r, b, l] => [*l, *t, *r, *b],
                    _ => default,
                }
            };
            let mut family = prop(&field("font-family"));
            if family.is_empty() && roman {
                family = prop("translated-font-family");
            }
            if family.is_empty() || family == "inherit" {
                family = prop("font-family");
            }
            let opacity = fraction(&prop(&field("opacity"))).unwrap_or(1.).clamp(0., 1.);
            let fade = |mut c: Rgba| {
                c[3] *= opacity;
                c
            };
            DecorationStyle {
                family,
                leading: num(&field("line-height"), 1.3).clamp(0.5, 5.),
                size: em,
                weight: num(&field("font-weight"), 600.),
                spacing: len(&field("letter-spacing"), em, spacing),
                align: align(&prop(&field("text-align"))),
                visible: prop(&field("display")) != "none",
                color: fade(if roman { color("romanized-color").unwrap_or(translated) } else { translated }),
                active: color(&field("active-color")).or_else(|| color("translated-active-color")).map(fade),
                margin: edges("margin", [0., 0.2 * em, 0., 0.]),
                padding: edges(
                    "padding",
                    if roman { [0.75 * root, 0.25 * root, 0.75 * root, 0.25 * root] } else { [0.; 4] },
                ),
            }
        };
        let panel = |name: &str, em: f32| LineBox {
            fill: color(&format!("{name}-background")).unwrap_or_default(),
            border: color(&format!("{name}-border-color")).unwrap_or_default(),
            border_px: len(&format!("{name}-border-width"), em, 0.).clamp(0., 128.),
            radius: len(&format!("{name}-border-radius"), em, 0.).max(0.),
            ..LineBox::default()
        };
        let shadows = |name: &str| {
            crate::theme::parse_text_shadows(&prop(name), size, root, "black")
                .into_iter()
                .take(4)
                .filter_map(|s| {
                    Some((
                        read_color(&s.color)?,
                        s.x.clamp(-256., 256.),
                        s.y.clamp(-256., 256.),
                        s.blur.min(128.) * 0.5,
                    ))
                })
                .collect()
        };
        Self {
            singers: BTreeMap::new(),
            paired_size: distance(&prop("paired-font-size"), size, root, viewport).map(|v| v.clamp(1., 256.)),
            shadows: shadows("word-text-shadow"),
            active_shadows: shadows("line-active-shadow"),
            hot_shadows: shadows("line-hover-active-shadow"),
            backing_margin: len("backing-margin-top", size, 0.1 * size),
            backing_weight: num("backing-font-weight", 500.).clamp(1., 1000.),
            backing_size,
            balance: prop("text-wrap") == "balance",
            word_spacing: len("word-spacing", size, 0.).clamp(-size, size * 4.),
            optical: prop("font-optical-sizing") == "auto",
            backing_opacity: num("backing-opacity", 1.).clamp(0., 1.),
            backing_leading: prop("backing-line-height").parse::<f32>().ok().filter(|n| (0.1..=10.).contains(n)),
            backing_spacing: distance(&prop("backing-letter-spacing"), backing_size, root, viewport),
            paired_color: color("paired-color"),
            credit_align: align(&prop("credits-align")),
            credit_family: prop("credits-font-family"),
            credit_leading: num("credits-line-height", leading),
            credit_margin_top: len("credits-margin-top", credit_size, 0.).max(0.),
            credit_padding: [
                len("credits-padding-top", credit_size, root),
                len("credits-padding-bottom", credit_size, root),
                len("credits-padding-inline", credit_size, 0.0),
            ],

            long_glow: color("long-glow-color"),
            long_threshold: num("long-glow-threshold", 1500.) * 0.001,
            family: prop("font-family"),
            size,
            weight: num("font-weight", 700.),
            leading,
            spacing,
            align: align(&prop("text-align")),
            rtl_align: align(&prop("rtl-text-align")),
            rtl_spacing: len("rtl-letter-spacing", size, spacing),
            instrumental_padding: len(
                "instrumental-padding",
                instrumental_size,
                len("padding", instrumental_size, 2. * root),
            )
            .max(0.),
            instrumental_color: color("instrumental-lyric-inactive-color"),
            credit_color: color("credits-color").unwrap_or(active),
            inset: len("line-inset", size, size * 0.25).max(0.),
            content_top: distance(&prop("content-top"), size, root, viewport).map(|v| v.max(0.)),
            content_bottom: distance(&prop("content-bottom"), size, root, viewport).map(|v| v.max(0.)),
            content_left: len("content-left", size, 0.).max(0.),
            content_right: len("content-right", size, 0.).max(0.),
            padding: len("padding", size, 2. * root).max(0.),
            instrumental_align: align(&raw("--blyrics-instrumental-align")),
            instrumental_size,
            instrumental_leading: num("instrumental-line-height", leading),
            active,
            inactive: color("lyric-inactive-color").unwrap_or(inactive),
            glow: color("glow-color").or_else(|| color("highlight-color")).unwrap_or([1., 1., 1., 0.5]),
            variations: prop("font-variation-settings"),
            upcoming_opacity: fraction(&prop("word-upcoming-opacity")).unwrap_or(1.).clamp(0., 1.),
            active_opacity: fraction(&prop("word-active-opacity")).unwrap_or(1.).clamp(0., 1.),
            past_opacity: fraction(&prop("word-past-opacity")).unwrap_or(1.),
            rest: Motion::parse(&prop("word-rest-transform")),
            backdrop: crate::backdrop::layers(&prop("backdrop")),
            active_backdrop: crate::backdrop::layers(&prop("line-active-backdrop")),
            backdrop_opacity: num("line-active-backdrop-opacity", 1.).clamp(0., 1.),
            margin_inline: len("line-margin-inline", size, 0.),
            margin_top: distance(&prop("line-margin-top"), size, root, viewport).map(|v| v.max(0.)),
            margin_block: len("line-margin-block", size, 0.).max(0.),
            stage_box: {
                let fill = color("line-stage-background");
                let border = color("line-stage-border-color");
                (fill.is_some() || border.is_some()).then(|| LineBox {
                    fill: fill.unwrap_or_default(),
                    border: border.unwrap_or_default(),
                    radius: len("line-stage-radius", size, 0.).max(0.),
                    border_px: len("line-stage-border-width", size, 0.).max(0.),
                    squircle: prop("line-stage-corners") == "squircle",
                    ..LineBox::default()
                })
            },
            icon_box: panel("instrumental", instrumental_size),
            icon_padding: len("instrumental-icon-padding", instrumental_size, 0.).clamp(0., 512.),
            credit_box: panel("credits", credit_size),
            credit_fit: prop("credits-fit-content") == "true",
            line_box: LineBox {
                squircle: false,
                fill: color("line-bg-color").unwrap_or_default(),
                border: color("line-border-color").unwrap_or_default(),
                active_fill: color("line-active-bg-color"),
                active_border: color("line-active-border-color"),
                border_px: len("line-border-width", size, 0.),
                radius: len("line-border-radius", size, 0.),
            },
            translation: decoration("translated", false),
            romanization: decoration("romanized", true),
            pill: pill.unwrap_or([1., 1., 1., 0.05]),
            pill_solid: pill.is_some(),
            message_size,
            message_weight: num("message-weight", num("font-weight", 700.)).clamp(1., 1000.),
            message_spacing: len("message-spacing", message_size, spacing),
            message_color: color("message-color"),
            message_align: align(&prop("message-align")),
            icon_size,
            icon_weight: num("icon-weight", num("font-weight", 700.)).clamp(1., 1000.),
            icon_color: color("icon-color"),
            icon_leading: num("icon-line-height", leading).clamp(0.1, 10.),
            icon_gap: len("icon-gap", icon_size, 0.),
            credit_weight: num("credits-font-weight", 400.).clamp(1., 1000.),
            credit_spacing: len("credits-letter-spacing", size, spacing),
            pill_radius: len("romanized-border-radius", secondary_size, secondary_size * 0.35).max(0.),
            credit_size,
            credits_label: if label.is_empty() { "Written by".into() } else { label.trim_matches(['"', '\'']).into() },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{model::SyncType, scroll::Side};

    #[test]
    fn viewport_rules_match_on_both_axes_in_native_and_web_programs() {
        let source = ThemeSource {
            rules: vec![Rule {
                conditions: vec!["richsync".into(), "min-width(900px)".into(), "max-height(550px)".into()],
                values: [("--blyrics-word-unsung-color".into(), "red".into())].into(),
                ..Default::default()
            }],
            ..Default::default()
        };
        let select = |size| source.select_at(SyncType::Richsync, true, false, size);
        assert!(select((899., 550.)).values.is_empty());
        assert!(select((900., 551.)).values.is_empty());
        let selected = select((900., 550.));
        let theme = Host::default().resolve(&selected, (400., 500.));
        assert_eq!(theme.word_unsung, Some([1., 0., 0., 1.]));
        let css = r#":where(.brs-host[data-lyrics-source-sync="richsync"][data-lyrics-viewport~="min-width(900px)"][data-lyrics-viewport~="max-height(550px)"]) > .blyrics-container {--blyrics-word-unsung-color:red;}"#;
        assert_eq!(
            ThemeProgram::from_stylesheet_at(css, SyncType::Richsync, true, false, (900., 550.)).values,
            selected.values
        );
        assert!(ThemeProgram::from_stylesheet_at(css, SyncType::Richsync, true, false, (900., 551.)).values.is_empty());
    }
    #[test]
    fn relative_palette_uses_unclipped_channels_and_host_seed() {
        let mut values = Properties::default();
        values.insert(
            "surface".into(),
            "light-dark(white, oklch(from var(--blyrics-album-primary, #b69df8) .8 clamp(.07, c, .16) h))".into(),
        );
        let color = |v: &Properties| read_color(&resolve(v, "surface")).unwrap();
        let a = color(&values);
        assert!(a[2] > a[1]);
        values.insert("--blyrics-album-primary".into(), "#ff4400".into());
        assert!(color(&values)[0] > a[0]);
        let c=read_color("oklab(from oklab(from #c3352e l calc(a/ max(hypot(a,b),.00001)) calc(b/ max(hypot(a,b),.00001)) / hypot(a,b)) l calc(a*alpha) calc(b*alpha) / 1)").unwrap();
        for (x, y) in c.into_iter().zip(read_color("#c3352e").unwrap()) {
            assert!((x - y).abs() < 0.0001);
        }
        assert!(read_color("oklab(from #fff l calc(a/0) b)").is_none());
    }

    #[test]
    fn stage_and_pip_use_independent_dimensions() {
        let mut p = ThemeProgram::default();
        for (k, v) in [
            ("font-size", "27px"),
            ("stage-font-size", "3.5rem"),
            ("stage-letter-spacing", "-0.2px"),
            ("pip-font-size", "5cqw"),
            ("stage-animate-decoration-entry", "false"),
        ] {
            p.values.insert(format!("--blyrics-{k}"), v.into());
        }
        let resolve = |mode| Host { mode, page_width: Some(1280.), ..Default::default() }.resolve(&p, (400., 300.));
        assert_eq!(resolve(LayoutMode::Scroll).typography.size, 27.);
        assert_eq!(resolve(LayoutMode::Stage).typography.size, 35.);
        assert!(!resolve(LayoutMode::Stage).animate_decoration_entry);
        assert_eq!(resolve(LayoutMode::Pip).typography.size, 20.);
        assert_eq!(resolve(LayoutMode::PipStage).typography.spacing, -0.2);
    }

    #[test]
    fn active_and_hover_shadows_use_independent_layers() {
        let mut p = ThemeProgram::default();
        for (k, v) in [
            ("line-active-shadow", "0 2px 6px red"),
            ("line-hover-active-shadow", "0 0 10px #fff, 0 0 20px #abc"),
            ("line-shadow-duration", "300ms"),
            ("line-browsing-scale-duration", "250ms"),
            ("instrumental-border-width", "2px"),
            ("credits-background", "#00ff00"),
        ] {
            p.values.insert(format!("--blyrics-{k}"), v.into());
        }
        let t = p.theme(10.);
        assert!(t.tracks_hover());
        assert!(t.typography.shadows.is_empty());
        assert_eq!(t.typography.active_shadows[0].3, 3.);
        assert_eq!(t.typography.hot_shadows.len(), 2);
        assert_eq!(t.shadow_duration, 0.3);
        assert_eq!(t.browsing_scale_timing.0, 0.25);
        assert_eq!(t.typography.icon_box.border_px, 2.);
        assert_eq!(t.typography.credit_box.fill, [0., 1., 0., 1.]);
    }

    #[test]
    fn browsing_and_hover_have_separate_timing() {
        let mut p = ThemeProgram::default();
        p.values.insert("--blyrics-line-hover-duration".into(), "100ms".into());
        assert_eq!(p.theme(10.).browsing_timing.0, 0.1);
        p.values.insert("--blyrics-line-browsing-duration".into(), "300ms".into());
        p.values.insert("--blyrics-line-browsing-active-border-color".into(), "white".into());
        let theme = p.theme(10.);
        assert_eq!((theme.line_hover.duration_s, theme.browsing_timing.0), (0.1, 0.3));
        assert!(theme.tracks_browsing());
    }

    #[test]
    fn stage_plates_follow_layout_and_pip_aspect() {
        let mut p = ThemeProgram::default();
        for (k, v) in [
            ("background", "oklch(15% 0 0 / 0.8)"),
            ("border-color", "white"),
            ("border-width", "1px"),
            ("radius", "0.5em"),
            ("corners", "squircle"),
            ("hide-portrait", "true"),
        ] {
            p.values.insert(format!("--blyrics-line-stage-{k}"), v.into());
        }
        let resolve = |mode, w| Host { mode, ..Default::default() }.resolve(&p, (w, 500.)).typography.stage_box;
        assert!(resolve(LayoutMode::Scroll, 500.).is_none());
        assert!(resolve(LayoutMode::Pip, 400.).is_none());
        let plate = resolve(LayoutMode::Stage, 300.).unwrap();
        assert!(plate.squircle);
        assert_eq!((plate.fill[3], plate.border_px, plate.radius), (0.8, 1., 15.));
        assert_eq!(resolve(LayoutMode::PipStage, 400.), Some(LineBox::default()));
        assert_eq!(resolve(LayoutMode::PipStage, 401.).unwrap().fill[3], 0.8);
    }

    #[test]
    fn responsive_size_and_singer_overrides() {
        assert_eq!(distance("responsive(1rem, <=900px 2rem)", 16., 10., (900., 700.)), Some(20.));
        let mut p = ThemeProgram::default();
        for (k, v) in [
            ("font-size", "responsive(3rem, 1200px 4rem, 1600px 5rem)"),
            ("message-size", "2rem"),
            ("message-spacing", "-0.05em"),
            ("icon-size", "3rem"),
            ("icon-gap", "0.5em"),
            ("singer-v2-align", "right"),
            ("singer-v2-active-color", "red"),
            ("backing-font-size", "0.9em"),
        ] {
            p.values.insert(format!("--blyrics-{k}"), v.into());
        }
        for (width, px) in [(1199., 30.), (1200., 40.), (1700., 50.)] {
            let host = Host { page_width: Some(width), ..Default::default() };
            let t = host.resolve(&p, (560., 640.)).typography;
            assert_eq!(t.size, px);
            assert_eq!((t.message_size, t.message_spacing, t.icon_size, t.icon_gap), (20., -1., 30., 15.));
            assert_eq!(t.backing_size, px * 0.9);
            assert!(t.singer(Some("v1")).is_none());
            let second = t.singer(Some("v2")).unwrap();
            assert!(matches!(second.align, Some(Align::Right)));
            assert_eq!(second.active, Some([1., 0., 0., 1.]));
        }
    }

    #[test]
    fn compiled_theme_resolves_without_a_document() {
        let source = r#"
            /* blyrics-line-scroll-below-duration = calc(1020ms + min(var(--blyrics-line-scroll-abs-relative-index), 4) * 55ms); */
            /* @lyrics-if richsync paused fullscreen; blyrics-hide-credits = true; */
            .blyrics-container { --blyrics-font-size: clamp(16px,5vw,52px); --test: red; }
            :where(.brs-host[data-lyrics-source-sync="richsync"]:not([data-lyrics-playing])[data-lyrics-fullscreen]) > .blyrics-container {--test: blue;}
            @keyframes beat { 0% {opacity: 0;} to {opacity:1;} }
        "#;
        let p = ThemeProgram::from_stylesheet_for(source, SyncType::Richsync, false, true);
        assert_eq!(p.values["--test"], "blue");
        assert!(p.settings.hide_credits);
        assert_eq!(p.keyframes["beat"].len(), 2);
        let json = serde_json::to_string(&p).unwrap();
        let p: ThemeProgram = serde_json::from_str(&json).unwrap();
        let t = p.for_viewport(10., (800., 600.));
        assert_eq!(t.line_scroll.at(Side::Below, 3).0, 1185.);
        assert_eq!(distance(&p.values["--blyrics-font-size"], 16., 10., (800., 600.)), Some(40.));
        let p = ThemeProgram::from_stylesheet_for(source, SyncType::Richsync, true, true);
        assert_eq!(p.values["--test"], "red");
        assert!(!p.settings.hide_credits);
    }
}
