//! Relative video colors. The compiler and renderer validate the same channel
//! expressions. Only known operations, fixed identifiers and parsed finite
//! numbers can reach WGSL, never source text from the theme.
use crate::{math, parts, ratio, scalar};

pub struct VideoColor<'a> {
    pub base: &'a str,
    pub expression: String,
}

pub fn video_color(text: &str) -> Option<VideoColor<'_>> {
    let (space, body) = if let Some(body) = text.strip_prefix("color(from ") {
        ("", body)
    } else if let Some(body) = text.strip_prefix("oklab(from ") {
        ("oklab", body)
    } else {
        ("oklch", text.strip_prefix("oklch(from ")?)
    };
    let mut pieces = parts(body.strip_suffix(')')?, '/');
    let mut args = parts(pieces.next()?, ' ');
    let base = args.next()?;
    let space = if space.is_empty() { args.next()? } else { space };
    let mut channels = Channels(match space {
        "srgb" | "srgb-linear" => ["r", "g", "b"],
        "oklab" => ["l", "a", "b"],
        "oklch" => ["l", "c", "h"],
        _ => return None,
    });
    let mut expr = |s: &str| math::parse(s, &mut channels).ok().map(Value::code);
    let x = expr(args.next()?)?;
    let y = expr(args.next()?)?;
    let z = expr(args.next()?)?;
    let alpha = expr(pieces.next().unwrap_or("alpha"))?;
    if args.next().is_some() || pieces.next().is_some() {
        return None;
    }
    let triple = format!("vec3f({x}, {y}, {z})");
    let (input, output) = match space {
        "srgb" => ("rgb", triple),
        "srgb-linear" => ("decode(rgb)", format!("encode({triple})")),
        "oklab" => ("lab(decode(rgb))", format!("fromLab({triple})")),
        _ => ("polar(lab(decode(rgb)))", format!("fromLab(cartesian({triple}))")),
    };
    Some(VideoColor {
        base,
        expression: format!(
            "let v = {input}; return vec4f(clamp({output}, vec3f(0.), vec3f({})), saturate({alpha}));",
            crate::MAX_RGB
        ),
    })
}

struct Channels([&'static str; 3]);

enum Value {
    Number(f32),
    Code(String),
}

impl Value {
    fn code(self) -> String {
        match self {
            Self::Number(n) => format!("{n:?}f"),
            Self::Code(s) => s,
        }
    }
}

impl math::Evaluate for Channels {
    type Error = ();
    type Value = Value;
    fn host(&self) -> bool {
        true
    }
    fn error(&self, _: &str, _: &str) {}
    fn atom(&mut self, token: &str, _: &str) -> Result<Value, ()> {
        if let Some(i) = self.0.iter().position(|&name| name == token) {
            return Ok(Value::Code(format!("v[{i}]")));
        }
        let n = if token == "alpha" {
            Some(1.)
        } else if self.0[0] == "r" {
            ratio(token)
        } else {
            scalar(token)
        };
        n.map(Value::Number).ok_or(())
    }
    fn apply(&mut self, op: &str, a: Value, b: Option<Value>, _: &str) -> Result<Value, ()> {
        use Value::*;
        let b = b.unwrap_or(Number(0.));
        if matches!((op, &b), ("div", Number(0.))) {
            return Err(());
        }
        if let (Number(x), Number(y)) = (&a, &b) {
            let n = math::calculate(op, *x as f64, *y as f64) as f32;
            return n.is_finite().then_some(Number(n)).ok_or(());
        }
        let (x, y) = (a.code(), b.code());
        Ok(Code(match op {
            "neg" => format!("(-{x})"),
            "abs" | "sin" | "cos" => format!("{op}({x})"),
            "min" | "max" => format!("{op}({x},{y})"),
            "hypot" => format!("length(vec2f({x},{y}))"),
            "log" => format!("(log({x}) / log({y}))"),
            "add" => format!("({x} + {y})"),
            "sub" => format!("({x} - {y})"),
            "mul" => format!("({x} * {y})"),
            "div" => format!("({x} / {y})"),
            _ => {
                let comparison = match op {
                    "eq" => "==",
                    "ne" => "!=",
                    "le" => "<=",
                    "ge" => ">=",
                    "lt" => "<",
                    "gt" => ">",
                    _ => return Err(()),
                };
                format!("select(0.f, 1.f, {x} {comparison} {y})")
            }
        }))
    }
}
