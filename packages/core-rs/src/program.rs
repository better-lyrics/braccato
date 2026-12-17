//! Portable theme inputs. Hosts can feed resolved properties and tracks directly.
//! The stylesheet reader only consumes renderer rules emitted by the RICS compiler.
use crate::layout::{LineBox, Rgba};
use crate::song::Align;
use crate::theme::{fraction, split_top_level, CommentSettings, Motion, Theme};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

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
        Self::import(css, None)
    }

    pub fn from_stylesheet_for(css: &str, sync: crate::model::SyncType, playing: bool, fullscreen: bool) -> Self {
        Self::import(css, Some((sync.as_str(), playing, fullscreen)))
    }

    fn import(css: &str, state: Option<(&str, bool, bool)>) -> Self {
        let matches = |filter: &str| {
            state.is_some_and(|(sync, playing, full)| {
                filter.split_whitespace().all(|term| match term {
                    "playing" => playing,
                    "paused" => !playing,
                    "fullscreen" => full,
                    "windowed" => !full,
                    other => other == sync,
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
                let Some((token, next)) = [
                    (r#"[data-lyrics-source-sync="richsync"]"#, "richsync"),
                    (r#"[data-lyrics-source-sync="synced"]"#, "synced"),
                    (r#"[data-lyrics-source-sync="none"]"#, "none"),
                    ("[data-lyrics-playing]", "playing"),
                    (":not([data-lyrics-playing])", "paused"),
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
    eval(expression, 24, &|expr| {
        for (suffix, multiplier) in [
            ("rem", root),
            ("em", em),
            ("px", 1.),
            ("%", em * 0.01),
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
            "log" => Some(a.log(parts.next()??)),
            _ => None,
        };
    }
    literal(expr)
}

pub(crate) fn read_color(text: &str) -> Option<Rgba> {
    fn parse(text: &str, depth: u8) -> Option<Rgba> {
        let next = depth.checked_sub(1)?;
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
    parse(text.trim(), 12)
}

#[derive(Clone, Debug)]
pub struct Typography {
    pub family: String,
    pub size: f32,
    pub weight: f32,
    pub leading: f32,
    pub spacing: f32,
    pub align: Option<Align>,
    pub padding: f32,
    pub instrumental_size: f32,
    pub instrumental_leading: f32,
    pub active: Rgba,
    pub inactive: Rgba,
    pub glow: Rgba,
    pub past_opacity: f32,
    pub rest: Motion,
    pub line_box: LineBox,
    pub rtl_align: Option<Align>,
    pub rtl_spacing: f32,
    pub instrumental_padding: f32,
    pub instrumental_color: Option<Rgba>,
    pub credit_color: Rgba,
    pub secondary_size: f32,
    pub translation: DecorationStyle,
    pub romanization: DecorationStyle,
    pub translated: Rgba,
    pub romanized: Rgba,
    pub translated_active: Option<Rgba>,
    pub romanized_active: Option<Rgba>,
    pub pill: Rgba,
    pub pill_solid: bool,
    pub credit_size: f32,
    pub credits_label: String,
}
#[derive(Clone, Debug)]
pub struct DecorationStyle {
    pub size: f32,
    pub weight: f32,
    pub spacing: f32,
    pub align: Option<Align>,
    pub visible: bool,
    pub opacity: f32,
    pub margin: [f32; 4],
    pub padding: [f32; 4],
}
fn align(value: &str) -> Option<Align> {
    match value {
        "left" => Some(Align::Left),
        "right" => Some(Align::Right),
        "center" => Some(Align::Center),
        _ => None,
    }
}
impl Typography {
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
        let secondary_size = len("translated-font-size", size, 2. * root).clamp(1., 256.);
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
            DecorationStyle {
                size: em,
                weight: num(&field("font-weight"), 600.),
                spacing: len(&field("letter-spacing"), em, spacing),
                align: align(&prop(&field("text-align"))),
                visible: prop(&field("display")) != "none",
                opacity: fraction(&prop(&field("opacity"))).unwrap_or(1.).clamp(0., 1.),
                margin: edges("margin", [0., 0.2 * em, 0., 0.]),
                padding: edges(
                    "padding",
                    if roman { [0.75 * root, 0.25 * root, 0.75 * root, 0.25 * root] } else { [0.; 4] },
                ),
            }
        };
        Self {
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
            padding: len("padding", size, 2. * root).max(0.),
            instrumental_size,
            instrumental_leading: num("instrumental-line-height", leading),
            active,
            inactive: color("lyric-inactive-color").unwrap_or(inactive),
            glow: color("glow-color").or_else(|| color("highlight-color")).unwrap_or([1., 1., 1., 0.5]),
            past_opacity: fraction(&prop("word-past-opacity")).unwrap_or(1.),
            rest: Motion::parse(&prop("word-rest-transform")),
            line_box: LineBox {
                fill: color("line-bg-color").unwrap_or_default(),
                border: color("line-border-color").unwrap_or_default(),
                active_fill: color("line-active-bg-color"),
                active_border: color("line-active-border-color"),
                border_px: len("line-border-width", size, 0.),
                radius: len("line-border-radius", size, 0.),
            },
            secondary_size,
            translation: decoration("translated", false),
            romanization: decoration("romanized", true),
            translated,
            romanized: color("romanized-color").unwrap_or(translated),
            translated_active: color("translated-active-color"),
            romanized_active: color("romanized-active-color"),
            pill: pill.unwrap_or([1., 1., 1., 0.05]),
            pill_solid: pill.is_some(),
            credit_size: len("credits-font-size", size, (0.4 * size).max(12.)).max(12.),
            credits_label: if label.is_empty() { "Written by".into() } else { label.trim_matches(['"', '\'']).into() },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{model::SyncType, scroll::Side};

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
