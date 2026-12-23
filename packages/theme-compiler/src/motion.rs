use crate::{
    diagnostic::{error, unknown, Result},
    expression,
    parser::{Block, Field},
};
use std::collections::{BTreeMap, BTreeSet};

pub static FRAME: std::sync::LazyLock<Vec<&str>> = std::sync::LazyLock::new(|| {
    let mut fields = vec![
        "translate-x",
        "translate-y",
        "scale",
        "scale-x",
        "scale-y",
        "width",
        "letter-spacing",
        "glow-radius",
        "blur",
        "saturate",
        "brightness",
        "hue-rotate",
        "font-weight",
        "opacity",
        "glow",
        "hdr-gain",
        "transform",
        "easing",
    ];
    fields.extend_from_slice(crate::paint::EXTRA);
    fields.extend_from_slice(crate::paint::COLORS);
    fields
});
use expression::CUES;

use lyrics_values::valid_transform;
pub use lyrics_values::{number, parts, time};

#[derive(serde::Serialize, Default)]
pub struct Keyframe {
    pub offset: String,
    pub values: BTreeMap<String, String>,
}

pub fn combined<'a>(field: &Field, v: &'a str) -> Result<Option<&'a str>> {
    let inner = v
        .strip_prefix("combine(")
        .and_then(|s| s.strip_suffix(')'))
        .or_else(|| v.strip_prefix('+'));
    if inner.is_some()
        && (!FRAME.contains(&field.name.as_str()) || crate::paint::exclusive(&field.name))
    {
        return Err(field.invalid("Only numeric motion properties can use combine()."));
    }
    Ok(inner.map(str::trim))
}

fn frame<'a>(
    frames: &mut Vec<Keyframe>,
    offset: &str,
    fields: impl Iterator<Item = (&'a Field, &'a str)>,
) -> Result<String> {
    let mut values = BTreeMap::new();
    let mut out = String::new();
    let mut motion = Vec::new();
    let mut put = |key: &str, value: String| {
        out += &format!("{key}: {value}; ");
        values.insert(key.into(), value);
    };
    for (field, v) in fields {
        let name = field.name.as_str();
        if matches!(name, "font-size" | "line-height") {
            return Err(
                field.invalid("Keep font-size and line-height static. Animate scale instead.")
            );
        }
        if crate::paint::accepts(name) {
            let mut encoded = BTreeMap::new();
            crate::paint::encode(field, "letter", &mut encoded)?;
            for (k, v) in encoded {
                put(&k, v);
            }
            continue;
        }
        let combined = combined(field, v)?;
        let v = combined.unwrap_or(v);
        let function = match name {
            "width" | "letter-spacing" | "blur" | "glow-radius" | "brightness" | "saturate"
            | "hue-rotate" => {
                if lyrics_values::motion_value(name, v).is_none() {
                    return Err(field.invalid("Use px for radii, px or em for spacing, degrees for hue and a number otherwise."));
                }
                let value = if combined.is_some() {
                    format!("+{v}")
                } else {
                    v.into()
                };
                put(name, value);
                continue;
            }
            "translate-x" => "translateX",
            "translate-y" => "translateY",
            "scale-x" => "scaleX",
            "scale-y" => "scaleY",
            "scale" => "scale",
            "hdr-gain" => {
                if !number(v).is_some_and(|n| (1.0..=4.).contains(&n)) {
                    return Err(field.invalid("Use an HDR gain from 1 to 4."));
                }
                put(name, v.into());
                continue;
            }
            "opacity" | "font-weight" | "glow" => {
                if !number(v).is_some_and(|n| match name {
                    "font-weight" if combined.is_some() => n.abs() <= 1000.,
                    "font-weight" => (1.0..=1000.).contains(&n),
                    "opacity" => (0.0..=1.).contains(&n),
                    _ => (0.0..=4.).contains(&n),
                }) {
                    return Err(field.invalid("Use weight 1–1000, opacity 0–1 or glow 0–4."));
                }
                let key = if name == "glow" {
                    "--blyrics-glow-multiplier"
                } else {
                    name
                };
                let v = if combined.is_some() && name == "font-weight" {
                    format!("+{v}")
                } else {
                    v.to_owned()
                };
                put(key, v);
                continue;
            }
            "easing" => {
                field.check_easing(v)?;
                put("animation-timing-function", v.into());
                continue;
            }
            "transform" => {
                if let Some(bad) = parts(v, ' ').find(|s| !valid_transform(s)) {
                    if let Some(("translateX" | "translateY", arg)) =
                        bad.strip_suffix(')').and_then(|v| v.split_once('('))
                    {
                        return Err(field.failure(
                            "LY003",
                            lyrics_values::diagnostic::Failure::unit(
                                arg,
                                "a length in px, em or rem",
                                &["px", "em", "rem"],
                            ),
                        ));
                    }
                    return Err(field.failure(
                        "LY003",
                        lyrics_values::diagnostic::Failure::expected(
                            bad,
                            "translateX/Y in px, em or rem or a numeric scale",
                        ),
                    ));
                }
                motion.push(v.to_owned());
                continue;
            }
            _ => {
                return Err(unknown(
                    &field.span,
                    "keyframe property",
                    name,
                    FRAME.iter().copied(),
                ))
            }
        };
        let transform = format!("{function}({v})");
        if !valid_transform(&transform) {
            return Err(field.invalid("Use px, em or rem for translations and a number for scale."));
        }
        motion.push(transform);
    }
    if !motion.is_empty() {
        put("transform", motion.join(" "));
    }
    frames.push(Keyframe {
        offset: offset.into(),
        values,
    });
    Ok(format!("{{ {out}}}"))
}

#[derive(Default)]
pub struct Motion {
    pub definitions: BTreeMap<String, crate::conflict::Source>,
    pub sources: BTreeMap<String, Vec<crate::conflict::Source>>,
    pub rules: String,
    pub keyframes: BTreeMap<String, Vec<Keyframe>>,
    pub clips: BTreeMap<String, Vec<String>>,
    pub names: BTreeMap<String, usize>,
    pub index: usize,
}

impl Motion {
    pub fn define(&mut self, block: &Block) -> Result<()> {
        let name = block
            .name
            .strip_prefix("@keyframes")
            .unwrap_or_default()
            .trim();
        if name.is_empty()
            || name.len() > 128
            || !block.name.starts_with("@keyframes ")
            || !name.bytes().enumerate().all(|(i, c)| {
                c.is_ascii_alphabetic() || c == b'_' || (i > 0 && (c.is_ascii_digit() || c == b'-'))
            })
        {
            return Err(error(
                &block.span,
                "LY007",
                "Expected @keyframes followed by a name",
            ));
        }
        if self.names.len() >= 256 {
            return Err(error(&block.span, "LY005", "Too many named animations"));
        }
        if self.names.insert(name.into(), self.index) == Some(self.index) {
            return Err(error(&block.span, "LY004", "Duplicate keyframe name"));
        }
        if !block.fields.is_empty() || !(1..=256).contains(&block.children.len()) {
            return Err(error(
                &block.span,
                "LY007",
                "Use 1 to 256 stops inside @keyframes",
            ));
        }
        let dynamic = block
            .children
            .iter()
            .flat_map(|stop| &stop.fields)
            .filter(|f| {
                FRAME.contains(&f.name.as_str())
                    && !crate::paint::accepts(&f.name)
                    && !matches!(f.name.as_str(), "easing" | "transform")
                    && {
                        let value = combined(f, &f.value).ok().flatten().unwrap_or(&f.value);
                        !matches!(
                            lyrics_values::dimension(value),
                            Some((_, "" | "px" | "em" | "rem" | "deg"))
                        ) || value.contains(char::is_whitespace)
                    }
            })
            .map(|f| f.name.as_str())
            .collect::<BTreeSet<_>>();
        let key = format!("bl-{}-{name}", self.index);
        let mut rules = format!("@keyframes {key} {{\n");
        let frames = self.keyframes.entry(key).or_default();
        for stop in &block.children {
            if !stop.children.is_empty()
                || stop.fields.is_empty()
                || parts(&stop.name, ',')
                    .enumerate()
                    .any(|(i, s)| i >= 64 || lyrics_values::offset(s).is_none())
            {
                return Err(error(&stop.span, "LY007", "Invalid keyframe stop")
                    .help("Use from, to or 0% through 100% and at least one property."));
            }
            let css = frame(
                frames,
                &stop.name,
                stop.fields
                    .iter()
                    .filter(|f| !dynamic.contains(f.name.as_str()))
                    .map(|f| (f, f.value.as_str())),
            )?;
            for field in stop
                .fields
                .iter()
                .filter(|f| dynamic.contains(f.name.as_str()))
            {
                let combined = combined(field, &field.value)?;
                let program = field.motion_program("letter", combined)?;
                frames
                    .last_mut()
                    .unwrap()
                    .values
                    .insert(field.name.clone(), program);
            }
            rules += &format!("{} {css}\n", stop.name);
        }
        self.definitions.insert(
            name.to_string(),
            crate::conflict::Source {
                fields: block
                    .children
                    .iter()
                    .flat_map(|b| b.fields.iter().cloned())
                    .collect(),
                ..Default::default()
            },
        );
        self.rules += &rules;
        self.rules += "}\n";
        Ok(())
    }

    pub fn bind(&mut self, target: &str, block: &Block) -> Result<()> {
        let timeline = block.field("animation-timeline");
        let animation = block.field("animation");
        let mut suffix = String::new();
        if let Some(f) = timeline {
            if animation.is_none() {
                return Err(f.invalid("Add animation in the same section."));
            }
            if target != "line" && CUES.contains(&f.value.as_str()) {
                suffix = format!(" expression({})", &f.value["expression.".len()..]);
            } else if f.value != target {
                suffix = format!(" {}", expression::program(f, target)?);
            }
        }
        let Some(f) = animation else { return Ok(()) };
        let clips = self.clips.entry(target.into()).or_default();
        if f.value == "none" {
            self.sources.remove(target);
            clips.clear();
            return Ok(());
        }
        // A guard can contain functions with commas. Only outer commas start clips.

        for spec in lyrics_values::parts(&f.value, ',') {
            if clips.len() >= 16 {
                return Err(f.invalid("Use at most 16 animations on this target."));
            }
            let spec_start = f.at.start + (spec.as_ptr() as usize - f.value.as_ptr() as usize);
            let mut clip = spec.trim();
            let mut guard = String::new();
            if let Some((head, condition)) = clip.split_once("when(") {
                if !head.ends_with(char::is_whitespace) {
                    return Err(f.invalid("Separate the animation name and when(…) with a space."));
                }
                let value = condition
                    .strip_suffix(')')
                    .ok_or_else(|| f.invalid("Place when(…) last in the animation."))?;
                let start = spec_start + spec.trim_end().len() - 1 - value.len();
                let field = Field {
                    name: "when".into(),
                    span: f.span.clone(),
                    value: value.into(),
                    at: start..start + value.len(),
                    substituted: f.substituted,
                };
                guard = format!(" {}", expression::program(&field, target)?);
                clip = head.trim();
            }
            let mut args = parts(clip, ' ');
            let name = args
                .next()
                .ok_or_else(|| f.invalid("Expected a keyframe name."))?;
            let Some(index) = self.names.get(name) else {
                let start = spec_start + spec.len() - spec.trim_start().len();
                return Err(unknown(
                    &(start..start + name.len()),
                    "keyframes",
                    name,
                    self.names.keys().map(String::as_str),
                )
                .help("Declare @keyframes in the same @lyrics block."));
            };
            if let Some(stops) = self.keyframes.get(&format!("bl-{index}-{name}")) {
                for value in stops
                    .iter()
                    .flat_map(|s| s.values.values())
                    .filter(|v| v.contains("formula("))
                {
                    if let Some(input) =
                        value
                            .trim_end_matches(')')
                            .split_whitespace()
                            .find(|token| {
                                expression::inputs("letter").any(|i| i == *token)
                                    && !expression::inputs(target).any(|i| i == *token)
                            })
                    {
                        return Err(f.invalid(format!("{input} is unavailable on {target}.")));
                    }
                }
            }
            let mut normalized = name.to_owned();
            let mut programs = String::new();
            let mut times = 0;
            let mut seen = BTreeSet::new();
            for arg in args {
                if !suffix.is_empty() {
                    return Err(f.invalid("A cue or formula supplies its own timing."));
                }
                let stagger = arg
                    .strip_prefix("stagger(")
                    .and_then(|s| s.strip_suffix(')'));
                let value = stagger.unwrap_or(arg);
                if target != "empty"
                    && (value.starts_with("calc(")
                        || expression::needs_program(value, "") && time(value).is_none())
                {
                    let key = if stagger.is_some() {
                        if !seen.insert("stagger") {
                            return Err(f.invalid("Duplicate stagger."));
                        }
                        "stagger"
                    } else {
                        times += 1;
                        if times > 2 {
                            return Err(f.invalid("Use a duration and optional delay."));
                        }
                        normalized.push_str(" 1ms");
                        if times == 1 {
                            "duration"
                        } else {
                            "delay"
                        }
                    };
                    programs.push(' ');
                    programs += &f.program(key, value, target)?;
                    continue;
                }
                normalized.push(' ');
                normalized += arg;
                let kind = if times == 2 && arg.parse::<u16>().is_ok_and(|v| (1..=256).contains(&v))
                {
                    "repeat"
                } else if let Some(t) = time(arg) {
                    times += 1;
                    if times > 2 || (times == 1 && t <= 0.) {
                        return Err(f.invalid("Use a positive duration and optional delay."));
                    }
                    continue;
                } else if arg == "alternate" {
                    "alternate"
                } else if arg
                    .strip_prefix("stagger(")
                    .and_then(|s| s.strip_suffix(')'))
                    .and_then(time)
                    .is_some()
                {
                    "stagger"
                } else {
                    if lyrics_values::dimension(value).is_some() {
                        return Err(f.bad_time(value));
                    }
                    return Err(f.failure(
                        "LY003",
                        lyrics_values::diagnostic::Failure::expected(
                            arg,
                            "a duration, delay, repeat count, alternate or stagger",
                        ),
                    ));
                };
                if !seen.insert(kind) {
                    return Err(f.invalid(format!("Duplicate {kind}.")));
                }
            }
            if target == "empty" && (times == 0 || !guard.is_empty() || seen.contains("stagger")) {
                return Err(f.invalid("Give the empty message a duration and optional delay, without guards or stagger."));
            }
            self.sources.entry(target.into()).or_default().push(
                self.definitions
                    .get(name)
                    .cloned()
                    .unwrap_or_default()
                    .bound(
                        spec.trim(),
                        timeline.is_some() || !programs.is_empty() || seen.contains("stagger"),
                    ),
            );
            clips.push(format!("bl-{index}-{normalized}{suffix}{guard}{programs}"));
        }
        Ok(())
    }

    pub fn record(&mut self, target: &str, f: &Field) {
        self.sources
            .entry(target.into())
            .or_default()
            .push(crate::conflict::Source {
                fields: [f.clone()].into(),
                ..Default::default()
            });
    }

    pub fn formula(&mut self, target: &str, f: &Field) -> Result<()> {
        self.record(target, f);
        let scope = if target.starts_with("focus") {
            "line"
        } else {
            target
        };
        let combined = combined(f, &f.value)?;
        if f.name == "hdr-gain" {
            let value = combined.unwrap_or(&f.value);
            if number(value).is_some_and(|n| !(1.0..=4.).contains(&n)) {
                return Err(f.invalid("Use an HDR gain from 1 to 4."));
            }
        }
        let progress = format!("{scope}.progress");
        let axis = if f.value.contains(&progress) {
            Some(progress.as_str())
        } else {
            CUES.iter()
                .copied()
                .find(|c| target != "line" && f.value.contains(c))
        };
        let clips = self.clips.entry(target.into()).or_default();
        if clips.len() >= 16 {
            return Err(f.invalid("Use at most 16 animations on this target."));
        }
        let sampled = combined.is_none()
            && !(target.starts_with("focus")
                || matches!(
                    f.name.as_str(),
                    "glow-radius"
                        | "hdr-gain"
                        | "width"
                        | "letter-spacing"
                        | "blur"
                        | "brightness"
                        | "saturate"
                        | "hue-rotate"
                )
                || f.value.starts_with("calc("));
        let Some(input) = axis.filter(|a| sampled && !expression::needs_program(&f.value, a))
        else {
            clips.push(f.motion_program(scope, combined)?);
            return Ok(());
        };
        let samples: Vec<_> = (0..=32).map(|i| i as f64 / 32.).collect();
        let values = expression::sample(f, input, &samples)?;
        let name = format!("bl-curve-{}-{target}-{}", self.index, clips.len());
        let mut rules = format!("@keyframes {name} {{\n");
        for (x, v) in samples.iter().zip(values) {
            let css = frame(
                self.keyframes.entry(name.clone()).or_default(),
                &format!("{}%", x * 100.),
                std::iter::once((f, v.as_str())),
            )?;
            rules += &format!("{}% {css}\n", x * 100.);
        }
        self.rules += &rules;
        self.rules += "}\n";
        clips.push(if let Some(channel) = input.strip_prefix("expression.") {
            format!("{name} expression({channel})")
        } else {
            name
        });
        Ok(())
    }
}
