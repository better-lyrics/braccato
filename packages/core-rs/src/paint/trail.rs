//! Only the edge tint changes. The fill, letter clocks, shadows and glow all
//! keep using the normal sweep, including its lead and its soft front.
use super::{Easing, Glyph, Part, Theme};

pub(super) fn parameter(theme: &Theme, part: &Part, edge: f32, lyric: f32, feather: f32, glyph: &Glyph) -> f32 {
    let span = theme.swipe_start_to - theme.swipe_start_from;
    let duration = theme.settings.swipe_duration_ratio * part.duration_s;
    let elapsed = lyric - part.start_s + theme.settings.swipe_lead_ratio * part.duration_s;
    let half_life = theme.edge_half_life_s;
    if span <= 0.
        || duration <= 0.
        || elapsed - duration > 12. * half_life
        || theme.swipe_progress.is_some_and(|p| p >= 1.)
    {
        return 0.;
    }
    // Invert the sweep to obtain the age at each texel, including after
    // the sweep clock clamps. No frame history is needed on seeks.
    let (rate, at_edge) = if theme.swipe_easing == Easing::Linear || theme.swipe_progress.is_some() {
        let rate = duration / span;
        (rate, (edge - theme.swipe_start_from) * rate)
    } else {
        let map = &glyph.sweep;
        let time = |x| duration * inverse(theme.swipe_easing, (x - theme.swipe_start_from) / span);
        let first = time(map.a);
        let rate = (time(map.a + map.w) - first) / map.w.max(1e-6);
        (rate, first + (edge - map.a) * rate)
    };
    encode(feather * rate / half_life, (elapsed - at_edge) / half_life)
}

// Approximate a monotone easing's inverse once at each end of the glyph.
// The normal linear sweep uses the exact inverse with no search.
fn inverse(easing: Easing, value: f32) -> f32 {
    let (mut lo, mut hi) = (0., 1.);
    for _ in 0..14 {
        let mid = (lo + hi) * 0.5;
        if easing.at(mid) < value {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    (lo + hi) * 0.5
}

// Store slope and intercept (age in half-lives) in one exact f32 integer.
// Zero is reserved for no tint. See edge_band in quad.wgsl.
fn encode(scale: f32, offset: f32) -> f32 {
    let slope = (scale.max(0.).sqrt() * 256.).round().min(4095.);
    let bias = (offset.abs().sqrt().copysign(offset) * 256.).round().clamp(-1024., 1023.) + 1024.;
    1. + bias * 4096. + slope
}

#[cfg(target_arch = "wasm32")]
pub(super) fn moving(theme: &Theme, elapsed: f32, duration: f32) -> bool {
    let end = (theme.settings.swipe_duration_ratio - theme.settings.swipe_lead_ratio) * duration;
    theme.edge_color.is_some() && elapsed < end + 12. * theme.edge_half_life_s
}
