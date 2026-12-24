pub mod diagnostic;
pub mod easing;
pub mod formula;
pub mod gradient;
pub type Rgba = [f32; 4];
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
    pub fn parse(text: &str, root: f32) -> Motion {
        let mut motion = Motion::IDENTITY;
        let mut rest = text.trim();
        while let Some(open) = rest.find('(') {
            let name = rest[..open].trim();
            let Some(close) = rest[open..].find(')') else { break };
            let args: Vec<&str> = parts(&rest[open + 1..open + close], ',').collect();
            rest = &rest[open + close + 1..];
            let Some(step) = transform(name, &args, root, false) else { continue };
            motion = motion.then(step);
        }
        motion
    }
}

pub fn valid_transform(text: &str) -> bool {
    text.strip_suffix(')')
        .and_then(|s| s.split_once('('))
        .and_then(|(name, v)| transform(name, &[v], 1., true))
        .is_some()
}

fn transform(name: &str, args: &[&str], root: f32, strict: bool) -> Option<Motion> {
    let factor = |i: usize, default: f32| match args.get(i).and_then(|s| scalar(s)) {
        Some(x) => Some(x),
        None if !strict || i >= args.len() => Some(default),
        _ => None,
    };
    let mut motion = Motion::IDENTITY;
    let shift = |i: usize, em: &mut f32, px: &mut f32| {
        let value = args.get(i)?.trim();
        if strict && value != "0" && !value.ends_with("px") && !value.ends_with("em") {
            return None;
        }
        let n = length(value, Some(1.), root, None)?;
        if value.ends_with("em") && !value.ends_with("rem") {
            *em = n
        } else {
            *px = n
        }
        Some(())
    };
    match name {
        "translateX" => shift(0, &mut motion.tx_em, &mut motion.tx_px)?,
        "translateY" => shift(0, &mut motion.ty_em, &mut motion.ty_px)?,
        "translate" if !strict => {
            shift(0, &mut motion.tx_em, &mut motion.tx_px)?;
            if args.len() > 1 {
                shift(1, &mut motion.ty_em, &mut motion.ty_px)?;
            }
        }
        "scaleX" => motion.sx = factor(0, 1.)?,
        "scaleY" => motion.sy = factor(0, 1.)?,
        "scale" => {
            motion.sx = factor(0, 1.)?;
            motion.sy = factor(1, motion.sx)?;
        }
        _ => return None,
    }
    Some(motion)
}

pub fn dimension(text: &str) -> Option<(f64, &str)> {
    let i = text.trim_end_matches(|c: char| c.is_ascii_alphabetic() || c == '%').len();
    let (n, unit) = text.split_at(i);
    Some((number(n.trim_end())?, unit))
}

pub fn number(s: &str) -> Option<f64> {
    s.trim().parse::<f64>().ok().filter(|n| n.is_finite())
}

pub fn scalar(s: &str) -> Option<f32> {
    let n = number(s)? as f32;
    n.is_finite().then_some(n)
}

pub fn offset(s: &str) -> Option<f32> {
    match s {
        "from" => Some(0.),
        "to" => Some(1.),
        _ => ratio(s).filter(|t| s.ends_with('%') && (0.0..=1.).contains(t)),
    }
}

/// What one step of a list is.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum Step<T> {
    Formula(T),
    /// One line from the followed lines.
    #[default]
    Lines,
    /// This many seconds of song.
    Time(f32),
    Relative {
        ratio: f32,
        delay: f32,
    },
    /// Lines, or this many seconds of song where that puts the line nearer to being sung.
    Nearer(f32),
}

impl<T> Step<T> {
    pub fn parse(text: &str) -> Option<Self> {
        let positive = |v| time(v).map(seconds).filter(|t| *t > 0.);
        Some(match parts(text, ' ').collect::<Vec<_>>().as_slice() {
            ["duration", ratio, delay] => Self::Relative {
                ratio: scalar(ratio).filter(|r| *r > 0.)?,
                delay: time(delay).map(seconds).filter(|t| *t >= 0.)?,
            },
            ["none" | "lines"] => Self::Lines,
            [one] => Self::Time(positive(one)?),
            ["lines", other] => Self::Nearer(positive(other)?),
            _ => return None,
        })
    }
}

pub fn milliseconds(n: f64, unit: &str) -> Option<f64> {
    match unit {
        "ms" | "" => Some(n),
        "s" => Some(n * 1000.),
        _ => None,
    }
}

pub fn time(text: &str) -> Option<f64> {
    eval(text, &|token| {
        let (n, unit) = dimension(token)?;
        milliseconds(n, unit)
    })
    .filter(|ms| (*ms / 1000.).abs() <= f32::MAX as f64)
}

pub fn seconds(ms: f64) -> f32 {
    (ms / 1000.) as f32
}

/// A number or a percentage, as an opacity: `0.5` or `50%`, clamped to 0 to 1. `None` when unset or
/// unreadable.
pub fn fraction(value: &str) -> Option<f32> {
    ratio(value).map(|v| v.clamp(0., 1.))
}

pub fn ratio(value: &str) -> Option<f32> {
    let (n, unit) = dimension(value.trim())?;
    let v = match unit {
        "%" => n as f32 / 100.,
        "" => n as f32,
        _ => return None,
    };
    v.is_finite().then_some(v)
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

/// A `text-shadow` value: comma-separated shadows of an optional colour and two or three lengths in
/// px, em or rem. A shadow the renderer cannot read is left out. `none` and the empty value give none.
pub fn parse_text_shadows(value: &str, em_px: f32, root_font_px: f32, current_color: &str) -> Vec<TextShadow> {
    parts(value, ',')
        .filter_map(|shadow| {
            let [x, y, blur, color] = shadow_parts(shadow, false)?;
            let resolve = |value: &str| length(value, Some(em_px), root_font_px, None);
            Some(TextShadow {
                color: if color.eq_ignore_ascii_case("currentcolor") { current_color } else { color }.into(),
                x: resolve(x)?,
                y: resolve(y)?,
                blur: resolve(blur)?.max(0.),
            })
        })
        .collect()
}

pub fn shadow_parts(value: &str, animated: bool) -> Option<[&str; 4]> {
    let mut lengths = ["0"; 3];
    let mut slots = lengths.iter_mut();
    let mut color = None;
    for arg in parts(value, ' ') {
        let length = if animated {
            !slots.as_slice().is_empty()
        } else {
            matches!(dimension(arg), Some((_, "px" | "em" | "rem") | (0., "")))
        };
        if length {
            *slots.next()? = arg;
        } else if color.replace(arg).is_some() {
            return None;
        }
    }
    if slots.len() > 1 || animated && (!slots.as_slice().is_empty() || color.is_none()) {
        return None;
    }
    let [x, y, blur] = lengths;
    Some([x, y, blur, color.unwrap_or("currentcolor")])
}

pub fn parts(text: &str, separator: char) -> impl Iterator<Item = &str> {
    let mut depth = 0usize;
    text.split(move |c: char| match c {
        '(' => {
            depth += 1;
            false
        }
        ')' => {
            depth = depth.saturating_sub(1);
            false
        }
        _ => depth == 0 && (c == separator || separator == ' ' && c.is_whitespace()),
    })
    .map(str::trim)
    .filter(move |s| separator != ' ' || !s.is_empty())
}

/// A list of numbers or lengths, as `1 0.88 0.72` or `0 1.125px 2.5px`, separated by spaces or
/// commas. Lengths are px or rem; anything else ends the list where it is.
pub fn parse_list(value: &str, root_font_px: f32) -> Vec<f32> {
    parts(value, ',').flat_map(|v| parts(v, ' ')).map_while(|s| length(s, None, root_font_px, None)).collect()
}

pub fn length(text: &str, em: Option<f32>, root: f32, viewport: Option<(f32, f32)>) -> Option<f32> {
    let text = text.trim();
    let expression = if text.starts_with("responsive(") { responsive(text, viewport?.0)? } else { text };
    let resolve = |expr: &str| {
        let (n, unit) = dimension(expr)?;
        let scale = match unit {
            "rem" => root,
            "em" => em?,
            "px" | "" => 1.,
            "%" if viewport.is_some() => em? * 0.01,
            "cqw" | "vw" => viewport?.0 * 0.01,
            "vh" => viewport?.1 * 0.01,
            _ => return None,
        };
        Some(n * scale as f64)
    };
    let v = if viewport.is_some() { eval(expression, &resolve)? } else { resolve(expression)? } as f32;
    v.is_finite().then_some(v)
}
pub mod math;
pub mod relative;
use math::eval;
pub fn read_color(text: &str) -> Option<Rgba> {
    fn parse(text: &str, depth: u8) -> Option<Rgba> {
        let next = depth.checked_sub(1)?;
        if let Some(inner) = text.strip_prefix("light-dark(").and_then(|v| v.strip_suffix(')')) {
            let [_, dark]: [&str; 2] = parts(inner, ',').collect::<Vec<_>>().try_into().ok()?;
            return parse(dark, next);
        }
        if text.starts_with("oklab(from ") || text.starts_with("oklch(from ") {
            let lab = text.starts_with("oklab(");
            let inner = text[11..].strip_suffix(')')?;
            let pieces = parts(inner, '/').collect::<Vec<_>>();
            let [base, x, y, z]: [&str; 4] = parts(pieces.first()?, ' ').collect::<Vec<_>>().try_into().ok()?;
            if pieces.len() > 2 {
                return None;
            }
            let base = color::AlphaColor::<color::Srgb>::new(parse(base, next)?);
            let [l, a, b, alpha] =
                if lab { base.convert::<color::Oklab>().components } else { base.convert::<color::Oklch>().components };
            let channel = |expr: &str| {
                let n = eval(expr, &|key| match key {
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
            let rgba = [channel(x)?, channel(y)?, channel(z)?, channel(pieces.get(1).copied().unwrap_or("alpha"))?];
            return Some(if lab {
                color::AlphaColor::<color::Oklab>::new(rgba).convert::<color::Srgb>().components
            } else {
                color::AlphaColor::<color::Oklch>::new(rgba).convert::<color::Srgb>().components
            });
        }
        if let Some(inner) = text.strip_prefix("color-mix(").and_then(|v| v.strip_suffix(')')) {
            let parts = parts(inner, ',').collect::<Vec<_>>();
            let color = |v: &str| {
                let (c, w) = v
                    .rsplit_once(' ')
                    .and_then(|(c, w)| Some((c, Some(ratio(w).filter(|_| w.ends_with('%'))?))))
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
            let pieces = parts(rest, '/').collect::<Vec<_>>();
            if pieces.len() > 2 {
                return None;
            }
            let [base, space, x, y, z]: [&str; 5] = parts(pieces.first()?, ' ').collect::<Vec<_>>().try_into().ok()?;
            let base = color::AlphaColor::<color::Srgb>::new(parse(base, next)?);
            let [r, g, b, alpha] = match space {
                "srgb-linear" => base.convert::<color::LinearSrgb>().components,
                "srgb" => base.components,
                _ => return None,
            };
            let channel = |expr: &str| {
                let n = eval(expr, &|key| match key {
                    "r" => Some(r as f64),
                    "g" => Some(g as f64),
                    "b" => Some(b as f64),
                    "alpha" => Some(alpha as f64),
                    n => ratio(n).map(f64::from),
                })? as f32;
                n.is_finite().then_some(n)
            };
            let rgba = [channel(x)?, channel(y)?, channel(z)?, channel(pieces.get(1).copied().unwrap_or("alpha"))?];
            return Some(if space == "srgb-linear" {
                color::AlphaColor::<color::LinearSrgb>::new(rgba).convert::<color::Srgb>().components
            } else {
                rgba
            });
        }
        Some(color::parse_color(text).ok()?.to_alpha_color::<color::Srgb>().components)
    }
    let mut rgba = parse(text.trim(), 12)?;
    if !rgba.iter().all(|n| n.is_finite()) {
        return None;
    }
    rgba[3] = rgba[3].clamp(0., 1.);
    // Preserve intermediate channels in nested colors. A wide-gamut SDR
    // conversion can overshoot sRGB without asking for brighter output.
    let ceiling = if text.contains("color(srgb ")
        || text.contains("color(srgb-linear ")
        || text.contains("color(from ")
        || text.contains("oklch(from ")
        || text.contains("oklab(from ")
    {
        MAX_RGB
    } else {
        1.
    };
    for c in &mut rgba[..3] {
        *c = c.clamp(0., ceiling);
    }
    Some(rgba)
}

/// Four times reference white encoded in extended sRGB.
pub const MAX_RGB: f32 = 1.8247963;

#[test]
fn relative_rgb_preserves_extended_light_and_alpha() {
    let c = read_color("color(from rgb(255 0 0 / 0.4) srgb-linear calc(r * 1.5) g b / calc(alpha * 2))").unwrap();
    assert!((c[0] - 1.1941764).abs() < 0.00001);
    assert_eq!(&c[1..], &[0., 0., 0.8]);
    assert_eq!(read_color("color(from red srgb r g b / 50%)"), Some([1., 0., 0., 0.5]));
    assert!(read_color("color(from red srgb-linear calc(r / 0) g b)").is_none());
}

pub fn focus_value(v: &str, blur: bool) -> bool {
    match dimension(v) {
        Some((_, "")) => true,
        Some((_, "px" | "rem")) => blur,
        _ => false,
    }
}

pub fn responsive(expression: &str, width: f32) -> Option<&str> {
    checked_responsive(expression, width).ok()
}

pub fn checked_responsive(expression: &str, width: f32) -> Result<&str, diagnostic::Failure<'_>> {
    use diagnostic::Failure;
    let args = expression
        .strip_prefix("responsive(")
        .and_then(|s| s.strip_suffix(')'))
        .ok_or_else(|| Failure::expected(expression, "responsive(default, breakpoint size)"))?;
    let mut pairs = parts(args, ',');
    let mut selected =
        pairs.next().filter(|v| !v.is_empty()).ok_or_else(|| Failure::expected(args, "a default size"))?;
    let mut count = 0;
    for pair in pairs {
        count += 1;
        let (limit, value) =
            pair.split_once(char::is_whitespace).ok_or_else(|| Failure::expected(pair, "a breakpoint and size"))?;
        let maximum = limit.starts_with("<=");
        let raw = limit.strip_prefix("<=").unwrap_or(limit);
        let Some((n, "px")) = dimension(raw) else { return Err(Failure::unit(raw, "a breakpoint in px", &["px"])) };
        if n < 0. || value.trim().is_empty() {
            return Err(Failure::expected(pair, "a nonnegative breakpoint and size"));
        }
        if if maximum { width <= n as f32 } else { width >= n as f32 } {
            selected = value.trim()
        }
    }
    (count > 0).then_some(selected).ok_or_else(|| Failure::expected(args, "a default and at least one breakpoint"))
}

pub fn motion_value(name: &str, value: &str) -> Option<f64> {
    let (n, unit) = dimension(value)?;
    let valid = match name {
        "blur" | "glow-radius" => unit == "px",
        "letter-spacing" => matches!(unit, "px" | "em"),
        "hue-rotate" => matches!(unit, "deg" | ""),
        _ => unit.is_empty(),
    };
    (valid || value == "0").then_some(n)
}
