//! Gradient layers shared by scrollable content and the line being sung.
//! Stops are resolved once per theme. Each interval uses the existing instance
//! buffer, with no intermediate texture or full-screen postprocessing pass.
use crate::{gpu::Quad, layout::Rgba};
#[cfg(test)]
use lyrics_values::gradient::parse;
pub(crate) use lyrics_values::gradient::{layers, mask, Axis, Gradient};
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
