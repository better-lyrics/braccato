//! Gradient layers shared by scrollable content and the line being sung.
//! Stops are resolved once per theme. Each interval uses the existing instance
//! buffer, with no intermediate texture or full-screen postprocessing pass.
use crate::{gpu::Quad, layout::Rgba, program::read_color, theme::split_top_level};

#[derive(Clone, Debug)]
pub(crate) struct Gradient {
    axis: Axis,
    stops: Vec<(f32, Rgba)>,
}

#[derive(Clone, Debug)]
enum Axis {
    Horizontal,
    Vertical,
    Ellipse([f32; 2], [f32; 2]),
}

fn percent(s: &str) -> Option<f32> {
    let x = s.strip_suffix('%')?.parse::<f32>().ok()? / 100.;
    (0.0..=1.).contains(&x).then_some(x)
}

fn pair(s: &str) -> Option<[f32; 2]> {
    let (x, y) = s.split_once(' ')?;
    Some([percent(x)?, percent(y)?])
}

fn parse(s: &str) -> Option<Gradient> {
    let (kind, args) = s.strip_suffix(')')?.split_once('(')?;
    let args = split_top_level(args, ',');
    let (prefix, colors) = args.split_first()?;
    let axis = match (kind, *prefix) {
        ("linear-gradient", "90deg" | "to right") => Axis::Horizontal,
        ("linear-gradient", "180deg" | "to bottom") => Axis::Vertical,
        ("radial-gradient", spec) => {
            let (shape, at) = spec.split_once(" at ")?;
            let center = pair(at)?;
            let radii = if shape == "ellipse" {
                center.map(|c| c.max(1. - c) * std::f32::consts::SQRT_2)
            } else {
                pair(shape.strip_prefix("ellipse ")?)?
            };
            if radii.iter().any(|r| *r < 0.0001) {
                return None;
            }
            Axis::Ellipse(center, radii)
        }
        _ => return None,
    };
    if !(2..=8).contains(&colors.len()) {
        return None;
    }
    let mut stops = Vec::new();
    let mut last = 0.;
    for (i, s) in colors.iter().enumerate() {
        let (color, t) = match s.rsplit_once(' ') {
            Some((c, t)) if t.ends_with('%') => (c, percent(t)?),
            _ if i == 0 => (*s, 0.),
            _ if i + 1 == colors.len() => (*s, 1.),
            _ => return None,
        };
        if t < last {
            return None;
        }
        let rgba = read_color(color)?;
        if i == 0 && t > 0. {
            stops.push((0., rgba));
        }
        stops.push((t, rgba));
        last = t;
    }
    if last < 1. || matches!(axis, Axis::Ellipse(..)) {
        stops.push((if matches!(axis, Axis::Ellipse(..)) { f32::MAX } else { 1. }, stops.last()?.1));
    }
    Some(Gradient { axis, stops })
}

/// At most eight authored stops plus two constant extensions at the edges.
pub(crate) fn mask(s: &str) -> Option<[f32; 20]> {
    let gradient = parse(s)?;
    if !matches!(gradient.axis, Axis::Vertical) {
        return None;
    }
    let mut result = [0.; 20];
    let mut stops = gradient.stops.iter();
    let mut last = (0., [0.; 4]);
    for pair in result.as_chunks_mut::<2>().0 {
        if let Some(&next) = stops.next() {
            last = next;
        }
        pair.copy_from_slice(&[last.0, last.1[3]]);
    }
    Some(result)
}

pub(crate) fn layers(s: &str) -> Vec<Gradient> {
    if s.is_empty() || s == "none" {
        return vec![];
    }
    let parts = split_top_level(s, ',');
    if parts.len() > 4 {
        return vec![];
    }
    parts.into_iter().rev().map(parse).collect::<Option<_>>().unwrap_or_default()
}

pub(crate) fn paint(out: &mut Vec<Quad>, layers: &[Gradient], rect: [f32; 4], alpha: f32) {
    let rgba = |c: Rgba| {
        let a = c[3] * alpha;
        [c[0] * a, c[1] * a, c[2] * a, a]
    };
    for layer in layers {
        for segment in layer.stops.windows(2) {
            let (a, from) = segment[0];
            let (b, to) = segment[1];
            if a >= b || (from[3] == 0. && to[3] == 0.) {
                continue;
            }
            let mut q = Quad { rect, unlit: rgba(from), lit: rgba(to), ..Default::default() };
            match layer.axis {
                Axis::Horizontal | Axis::Vertical => {
                    let i = usize::from(matches!(layer.axis, Axis::Vertical));
                    q.rect[i] += a * rect[i + 2];
                    q.rect[i + 2] *= b - a;
                    q.uv = [0., 0., 1., 1.];
                    q.ramp[i] = 1.;
                    q.wave[2] = Quad::GRADIENT;
                }
                Axis::Ellipse([x, y], [rx, ry]) => {
                    q.uv = [-x / rx, -y / ry, (1. - x) / rx, (1. - y) / ry];
                    q.ramp = [a, b, 1. / (b - a).max(1e-6), 0.];
                    q.wave[2] = Quad::RADIAL;
                }
            }
            out.push(q);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn gradients_draw_back_to_front_and_interpolate_premultiplied_stops() {
        let layers=layers("radial-gradient(ellipse at 50% 50%, white, transparent 80%), linear-gradient(90deg, rgba(255,0,0,0.5), #000 25%, transparent)");
        let mut q = vec![];
        paint(&mut q, &layers, [0., 0., 100., 100.], 0.5);
        assert_eq!(q.len(), 3);
        assert_eq!(q[0].unlit, [0.25, 0., 0., 0.25]);
        assert_eq!(q[1].rect, [25., 0., 75., 100.]);
        assert_eq!(q[2].wave[2], Quad::RADIAL);
        assert!(parse("linear-gradient(90deg, red 80%, blue 20%)").is_none());
    }
}
