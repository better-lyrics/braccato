use crate::{parts, read_color, Rgba};

#[derive(Clone, Debug)]
pub struct Gradient {
    pub axis: Axis,
    pub stops: Vec<(f32, Rgba)>,
}

#[derive(Clone, Debug)]
pub enum Axis {
    Horizontal,
    Vertical,
    Ellipse([f32; 2], [f32; 2]),
}

fn percent(s: &str) -> Option<f32> {
    let x = crate::ratio(s).filter(|_| s.ends_with('%'))?;
    (0.0..=1.).contains(&x).then_some(x)
}

fn pair(s: &str) -> Option<[f32; 2]> {
    let [x, y]: [&str; 2] = parts(s, ' ').collect::<Vec<_>>().try_into().ok()?;
    Some([percent(x)?, percent(y)?])
}

pub fn parse(s: &str) -> Option<Gradient> {
    let (kind, args) = s.strip_suffix(')')?.split_once('(')?;
    let args = parts(args, ',').collect::<Vec<_>>();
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
pub fn mask(s: &str) -> Option<[f32; 20]> {
    let gradient = parse(s)?;
    if !matches!(gradient.axis, Axis::Vertical) {
        return None;
    }
    let mut result = [0.; 20];
    let last = *gradient.stops.last()?;
    for (i, pair) in result.as_chunks_mut::<2>().0.iter_mut().enumerate() {
        let (position, color) = gradient.stops.get(i).copied().unwrap_or(last);
        *pair = [position, color[3]];
    }
    Some(result)
}

pub fn layers(s: &str) -> Vec<Gradient> {
    let parts = parts(s, ',').collect::<Vec<_>>();
    if parts.len() > 4 {
        return vec![];
    }
    parts.into_iter().rev().map(parse).collect::<Option<_>>().unwrap_or_default()
}
