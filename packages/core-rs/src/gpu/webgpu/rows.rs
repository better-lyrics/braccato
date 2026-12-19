//! Find consecutive frames that change just a few rows of an otherwise still view.
//! Coordinates here are physical pixels, and the bottom edge is exclusive.

use super::{BlurInput, Quad};

/// Overshooting animations can put a quad's far edge above its origin.
pub(super) fn span(quad: &Quad) -> (f32, f32) {
    // Custom plate vertices are fractions of the line box and can extend
    // past any edge. Reprojecting a slanted edge onto a cropped viewport
    // can also change which pixels it covers as the plate animates.
    if quad.wave[2] == Quad::PLATE {
        return (f32::NEG_INFINITY, f32::INFINITY);
    }
    let y = quad.rect[1];
    let h = quad.rect[3];
    if h < 0. {
        (y + h, y)
    } else {
        (y, y + h)
    }
}

/// A WebGPU canvas clears every pixel, including the large transparent area above a stage.
/// Round the bitmap up in blocks of device pixels, leaving two rows clear above the highest
/// quad. Grow immediately for a taller line, but wait for more than a block of headroom to
/// shrink, so a line crossing a block boundary during its entrance cannot thrash the surface.
pub(super) fn stage_skip(height: u32, css_height: f32, first_y: f32, skip: u32) -> u32 {
    // Keep a single short line in the same two blocks through its entrance.
    // A wrap can then grow the bitmap by one block at a time.
    const BLOCK: u32 = 48;
    let top = (first_y * height as f32 / css_height).floor() as u32;
    let need = height.saturating_sub(top).saturating_add(2);
    let held = height - skip;
    if need > held || need.saturating_add(BLOCK + 32) < held {
        height.saturating_sub(need.max(2 * BLOCK).next_multiple_of(BLOCK))
    } else {
        skip
    }
}

/// A glyph edit or a whole line upload. Even a new line can have
/// identical geometry at the same page coordinates as its predecessor.
pub(super) struct Patch {
    pub layer: u32,
    pub rect: [u32; 4],
}

impl Patch {
    fn sampled_by(&self, quad: &Quad) -> bool {
        let [x, y, w, h] = self.rect;
        let [u0, v0, u1, v1] = quad.uv;
        // Leave a texel for filtering. Only the atlas reads coarser mips,
        // and its own comparison checks the upload id of each input.
        self.layer == (quad.wave[2] as u32) / 4
            && u0 < (x + w + 1) as f32
            && v0 < (y + h + 1) as f32
            && u1 + 1. > x as f32
            && v1 + 1. > y as f32
    }
}

/// Prefix and suffix counts let a run at the end keep its place when
/// the lyric in the middle grows or shrinks.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Ends {
    prefix: usize,
    suffix: usize,
}

impl Ends {
    #[cfg(target_arch = "wasm32")]
    pub(super) fn new(prefix: usize, suffix: usize) -> Self {
        Self { prefix, suffix }
    }
    #[cfg(target_arch = "wasm32")]
    pub(super) fn include(&mut self, other: Self) {
        self.prefix += other.prefix;
        self.suffix += other.suffix;
    }
    pub fn retain(&mut self, matched: Self) {
        self.prefix = self.prefix.min(matched.prefix);
        self.suffix = self.suffix.min(matched.suffix);
    }
    #[cfg(target_arch = "wasm32")]
    pub fn middle_mut(self, quads: &mut [Quad]) -> &mut [Quad] {
        let end = quads.len() - self.suffix;
        &mut quads[self.prefix..end]
    }
    pub fn middle(self, quads: &[Quad]) -> &[Quad] {
        &quads[self.prefix..quads.len() - self.suffix]
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Rows {
    pub top: u32,
    pub bottom: u32,
}

impl Rows {
    /// Paint order groups the text by lyric. Keep a contiguous slice so
    /// the common case needs neither an allocation nor a second upload.
    pub fn hidden(self, canvas: &[Quad], height: u32, css_height: f32) -> Ends {
        let scale = css_height / height as f32;
        let top = (self.top as f32 - 1.) * scale;
        let bottom = (self.bottom as f32 + 1.) * scale;
        let visible = |q: &Quad| {
            let (start, end) = span(q);
            start < bottom && end > top
        };
        let Some(first) = canvas.iter().position(visible) else {
            return Ends { prefix: canvas.len(), suffix: 0 };
        };
        let end = canvas.iter().rposition(visible).unwrap() + 1;
        Ends { prefix: first, suffix: canvas.len() - end }
    }

    /// Preserve drawing order. Only matching runs at the two ends of the
    /// lists can be ignored, including when a quad was inserted or removed.
    pub fn changed(
        before: &[Quad],
        after: &[Quad],
        height: u32,
        css_height: f32,
        patches: &[Patch],
        regions: &[BlurInput],
        dirty: &[usize],
    ) -> (Option<Self>, Ends) {
        let unchanged = |(a, b): &(&Quad, &Quad)| {
            if a.rect[1].to_bits() != b.rect[1].to_bits() || bytemuck::bytes_of(*a) != bytemuck::bytes_of(*b) {
                return false;
            }
            if a.wave[2] == Quad::BLURRED {
                // Each blurred quad reads the matching region one texel in.
                !dirty.iter().any(|&i| {
                    let [x, y, ..] = regions[i].region.rect;
                    a.uv[0] == x + 1. && a.uv[1] == y + 1.
                })
            } else {
                a.wave[2] <= 0. || !patches.iter().any(|patch| patch.sampled_by(a))
            }
        };
        let start = before.iter().zip(after).take_while(unchanged).count();
        let (old, new) = (&before[start..], &after[start..]);
        let end = old.iter().rev().zip(new.iter().rev()).take_while(unchanged).count();
        let old = &old[..old.len() - end];
        let new = &new[..new.len() - end];
        // A glide can move hundreds of glyphs. If the two ends alone
        // exceed the largest strip, there is no reason to visit the middle.
        let wide = |quads: &[Quad]| {
            if quads.len() < 8 {
                return false;
            }
            let a = quads[0].rect[1];
            let b = quads[quads.len() - 1].rect[1];
            a.max(b).min(css_height) - a.min(b).max(0.) > css_height * 0.5
        };
        if wide(old) || wide(new) {
            return (Some(Self { top: 0, bottom: height }), Ends::default());
        }
        let mut first = css_height;
        let mut last = 0f32;
        for q in old.iter().chain(new) {
            let (top, bottom) = span(q);
            if top < first {
                first = top;
            }
            if bottom > last {
                last = bottom;
            }
        }
        let scale = height as f32 / css_height;
        let top = (first * scale - 1.).floor() as u32;
        let bottom = ((last * scale + 1.).ceil() as u32).min(height);
        ((top < bottom).then_some(Self { top, bottom }), Ends { prefix: start, suffix: end })
    }
}

/// Wait for several small updates in the same part of the view. A glide,
/// seek or a large animation goes straight back to one full-size draw.
#[derive(Default)]
pub(super) struct Candidate {
    pending: Option<Rows>,
    frames: u32,
}

impl Candidate {
    pub fn next(&mut self, active: Option<Rows>, changed: Option<Rows>, height: u32) -> Option<Rows> {
        // Allow small movements without detaching and rebuilding the surface.
        let margin = (height / 32).clamp(12, 24);
        let padded = |rows: Rows| rows.bottom - rows.top + 2 * margin;
        if let (None, Some(mut rows)) = (active, changed) {
            // On the last frames of a glide, several lines can change before
            // only one word moves. Let that smaller region start a fresh run.
            if padded(rows) <= height / 4 && self.pending.is_some_and(|last| padded(last) > height / 4) {
                *self = Self::default();
            }
            if let Some(last) = self.pending {
                rows.top = rows.top.min(last.top);
                rows.bottom = rows.bottom.max(last.bottom);
            }
            let span = padded(rows);
            if span <= height / 2 {
                self.pending = Some(rows);
                self.frames += 1;
                let wait = if span <= height / 4 { 2 } else { 4 };
                if self.frames < wait {
                    return None;
                }
                *self = Self::default();
                return Some(Rows { top: rows.top.saturating_sub(margin), bottom: (rows.bottom + margin).min(height) });
            }
        }
        *self = Self::default();
        active.filter(|area| changed.is_some_and(|rows| area.top <= rows.top && area.bottom >= rows.bottom))
    }
}

/// The overlay only needs the columns touched by the visible slice.
/// The main canvas still owns every row outside it.
#[derive(Clone, Copy, Debug)]
pub(super) struct Columns {
    pub start: u32,
    pub end: u32,
    left: f32,
    right: f32,
}

impl Columns {
    /// Keep both insets on integral CSS and bitmap pixels. When rounding
    /// the original width affected the scale, retain the full width.
    pub fn step(width: u32, css: f32, dpr: f32) -> u32 {
        if css.fract() != 0. || css * dpr != width as f32 {
            return width;
        }
        let (mut a, mut b) = (width, css as u32);
        while b != 0 {
            (a, b) = (b, a % b);
        }
        width / a
    }

    pub fn fit(quads: &[Quad], width: u32, css: f32, step: u32) -> Option<Self> {
        // Allow room for a lift or scale before reverting to the complete canvas.
        const MARGIN: f32 = 50.;
        let (mut first, mut last) = (css, 0f32);
        for q in quads {
            if q.wave[2] == Quad::PLATE {
                return None;
            }
            let [x, _, w, _] = q.rect;
            first = first.min(x.min(x + w));
            last = last.max(x.max(x + w));
        }
        if last <= first {
            return None;
        }
        let scale = width as f32 / css;
        let start = ((first * scale - MARGIN) as u32).min(width) / step * step;
        let end = ((last * scale + MARGIN).ceil() as u32).min(width).next_multiple_of(step);
        // Only change the width if at least a third of it would be empty.
        // Leave two texels clear before a quad reaches a cropped edge.
        (end > start && end - start < width * 2 / 3).then_some(Self {
            start,
            end,
            left: if start == 0 { f32::NEG_INFINITY } else { (start + 2) as f32 / scale },
            right: if end == width { f32::INFINITY } else { end.saturating_sub(2) as f32 / scale },
        })
    }

    pub fn fits(self, quads: &[Quad]) -> bool {
        quads.iter().all(|q| {
            let [x, _, w, _] = q.rect;
            if w < 0. {
                x + w >= self.left && x <= self.right
            } else {
                x >= self.left && x + w <= self.right
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gpu::BlurRegion;

    #[test]
    fn cropped_columns_follow_the_css_grid_and_grow_before_clipping() {
        let quad = |x, w| Quad { rect: [x, 1., w, 9.], ..Quad::default() };
        let step = Columns::step(960, 720., 4. / 3.);
        assert_eq!(step, 4);
        assert_eq!(Columns::step(960, 720., 1.333), 960);
        assert_eq!(Columns::step(960, 720.25, 4. / 3.), 960);
        let glyphs = [quad(295., -34.), quad(300., 15.)];
        let cols = Columns::fit(&glyphs, 960, 720., step).unwrap();
        assert_eq!((cols.start % step, cols.end % step), (0, 0));
        assert!(cols.fits(&glyphs));
        assert!(cols.fits(&[quad(288., 38.)]));
        assert!(!cols.fits(&[quad(291., -80.)]));
        assert!(!cols.fits(&[quad(320., 50.)]));
        assert!(Columns::fit(&[], 960, 720., step).is_none());
        assert!(Columns::fit(&[quad(550., -466.)], 960, 720., step).is_none());
        assert!(Columns::fit(&[quad(-30., 60.)], 960, 720., step).unwrap().fits(&[quad(-55., 50.)]));
    }

    #[test]
    fn unchanged_ends_stay_hidden_across_insertions_and_removals() {
        let band = Rows { top: 40, bottom: 80 };
        let before = [line(1.), line(48.), line(120.), line(150.)];
        let after = [before[0], line(51.), line(60.), before[2], before[3]];
        let mut hidden = band.hidden(&before, 200, 200.);
        let matches = |a: &[Quad], b: &[Quad]| Rows::changed(a, b, 200, 200., &[], &[], &[]).1;
        hidden.retain(matches(&before, &after));
        assert_eq!(hidden.middle(&after).len(), 2);
        hidden.retain(matches(&after, &before));
        assert_eq!(hidden.middle(&before).len(), 1);
        let entering = [before[0], before[1], line(62.), before[3]];
        hidden.retain(matches(&before, &entering));
        assert_eq!(hidden.middle(&entering).len(), 2);
    }

    #[test]
    fn an_animated_plate_can_reach_beyond_the_line_box() {
        let mut plate = line(50.);
        plate.wave[2] = Quad::PLATE;
        plate.rect = [40., 50., 30., 8.];
        plate.ramp = [-0.5, -2., 1.5, -1.];
        plate.uv = [1.4, 3., -0.6, 2.];
        let glyph = line(50.);
        let full = Rows { top: 0, bottom: 200 };
        let damage = |a: &[Quad], b: &[Quad]| Rows::changed(a, b, 200, 100., &[], &[], &[]).0;
        assert_eq!(damage(&[glyph], &[plate, glyph]), Some(full));
        assert_eq!(damage(&[plate, glyph], &[glyph]), Some(full));
        let strip = Rows { top: 68, bottom: 82 };
        let quads = [plate, glyph];
        let visible = strip.hidden(&quads, 200, 100.).middle(&quads);
        assert_eq!(visible.len(), 1);
        assert!(Columns::fit(visible, 960, 720., 4).is_none());
    }

    #[test]
    fn a_glide_too_tall_for_any_band_marks_the_whole_surface() {
        let mut glyphs = [Quad::default(); 9];
        glyphs[0].rect = [1., 95., 20., -6.];
        glyphs[8].rect = [4., 20., 18., 10.];
        let change = |quads: &[Quad]| Rows::changed(&[], quads, 200, 100., &[], &[], &[]).0;
        assert_eq!(change(&glyphs), Some(Rows { top: 0, bottom: 200 }));
        for (i, glyph) in glyphs.iter_mut().enumerate() {
            glyph.rect = [i as f32, 53., 6., -7.];
        }
        assert_eq!(change(&glyphs), Some(Rows { top: 91, bottom: 107 }));
    }

    #[test]
    fn stage_surface_grows_before_ink_would_clip_and_holds_near_a_boundary() {
        let skip = stage_skip(900, 600., 540., 0);
        assert_eq!(skip, 804);
        assert_eq!(stage_skip(900, 600., 590., 0), skip);
        assert_eq!(stage_skip(900, 600., 500., 0), 708);
        assert_eq!(stage_skip(80, 80., 60., 0), 0);
        assert_eq!(stage_skip(900, 600., 537., skip), 756);
        assert_eq!(stage_skip(900, 600., 540., 756), 756);
        assert_eq!(stage_skip(900, 600., 570., 756), skip);
        assert_eq!(stage_skip(900, 600., -10., skip), 0);
        assert_eq!(stage_skip(1, 1., 0., 0), 0);
    }

    fn line(y: f32) -> Quad {
        Quad { rect: [0., y, 50., 10.], ..Default::default() }
    }

    #[test]
    fn empty_rows_clear_and_crossing_quads_stay_in_draw_order() {
        let quads = [line(20.), line(95.), line(0.), line(108.), line(115.)];
        let band = Rows { top: 200, bottom: 220 };
        let visible = band.hidden(&quads, 800, 400.).middle(&quads);
        assert_eq!(visible.len(), 3);
        assert_eq!(visible[0].rect, quads[1].rect);
        assert_eq!(visible[2].rect, quads[3].rect);
        assert!(band.hidden(&quads[..1], 800, 400.).middle(&quads[..1]).is_empty());
    }

    #[test]
    fn damage_includes_old_and_new_pixels_and_preserves_the_matching_suffix() {
        let damage = |a: &[Quad], b: &[Quad]| Rows::changed(a, b, 800, 400., &[], &[], &[]).0;
        let still = [line(10.), line(320.)];
        let longer = [still[0], line(100.2), still[1]];
        let moved = [still[0], line(140.), still[1]];
        assert_eq!(damage(&still, &still), None);
        assert_eq!(damage(&still, &longer), Some(Rows { top: 199, bottom: 222 }));
        assert_eq!(damage(&longer, &still), damage(&still, &longer));
        assert_eq!(damage(&longer, &moved), Some(Rows { top: 199, bottom: 301 }));
        assert_eq!(damage(&still, &[still[1], still[0]]), Some(Rows { top: 19, bottom: 661 }));
        assert_eq!(damage(&[line(-3.)], &[line(395.)]), Some(Rows { top: 0, bottom: 800 }));
    }

    #[test]
    fn changing_ink_or_a_blur_counts_even_when_the_instances_match() {
        let glyph = Quad { wave: [0., 0., 5., 0.], uv: [20., 30., 40., 50.], ..line(50.) };
        let blur = Quad { wave: [0., 0., Quad::BLURRED, 0.], uv: [101., 1., 120., 30.], ..line(300.) };
        let quads = [glyph, blur];
        let regions = [BlurInput {
            upload: 1,
            region: BlurRegion { rect: [100., 0., 80., 30.], ..Default::default() },
            quads: 0..1,
        }];
        let damage =
            |patches: &[Patch], dirty: &[usize]| Rows::changed(&quads, &quads, 400, 400., patches, &regions, dirty).0;
        let patch = |layer, x| Patch { layer, rect: [x, 30, 20, 10] };
        assert_eq!(damage(&[patch(0, 25), patch(1, 60)], &[]), None);
        assert_eq!(damage(&[patch(1, 25)], &[]), Some(Rows { top: 49, bottom: 61 }));
        assert_eq!(damage(&[], &[0]), Some(Rows { top: 299, bottom: 311 }));
        assert_eq!(damage(&[patch(1, 25)], &[0]), Some(Rows { top: 49, bottom: 311 }));
    }

    #[test]
    fn reusing_a_shelf_redraws_its_filtered_edge_but_keeps_unrelated_rows() {
        let glyph = |y, u| Quad { wave: [0., 0., 5., 0.], uv: [u, 30., u + 16., 46.], ..line(y) };
        let quads = [glyph(10., 0.), glyph(45., 47.5), glyph(80., 96.), glyph(115., 128.), glyph(170., 129.)];
        let shelf = Patch { layer: 1, rect: [64, 16, 64, 48] };
        let (damage, matched) = Rows::changed(&quads, &quads, 400, 400., &[shelf], &[], &[]);
        assert_eq!(damage, Some(Rows { top: 44, bottom: 126 }));
        assert_eq!(matched, Ends { prefix: 1, suffix: 1 });
    }

    #[test]
    fn transformed_quads_contribute_both_ends_to_the_damage() {
        let inverted = Quad { rect: [0., 80., 40., -20.], ..line(80.) };
        let quads = [line(20.), inverted, line(120.)];
        let band = Rows { top: 61, bottom: 66 };
        assert_eq!(span(&inverted), (60., 80.));
        assert_eq!(band.hidden(&quads, 200, 200.).middle(&quads).len(), 1);
        assert_eq!(Rows::changed(&[], &[inverted], 200, 200., &[], &[], &[]).0, Some(Rows { top: 59, bottom: 81 }));
    }

    #[test]
    fn a_settling_glide_gives_way_to_the_smaller_word_region() {
        let mut c = Candidate::default();
        let glide = Some(Rows { top: 100, bottom: 410 });
        let word = Some(Rows { top: 135, bottom: 205 });
        for _ in 0..3 {
            assert_eq!(c.next(None, glide, 800), None);
        }
        assert_eq!(c.next(None, word, 800), None);
        let area = c.next(None, word, 800);
        assert_eq!(area, Some(Rows { top: 111, bottom: 229 }));
        assert_eq!(c.next(area, glide, 800), None);
        for _ in 0..3 {
            assert_eq!(c.next(None, glide, 800), None);
        }
        assert_eq!(c.next(None, glide, 800), Some(Rows { top: 76, bottom: 434 }));
    }

    #[test]
    fn wait_for_local_changes_and_abandon_the_strip_before_drawing_outside_it() {
        let mut c = Candidate::default();
        let one = Some(Rows { top: 120, bottom: 150 });
        let two = Some(Rows { top: 140, bottom: 180 });
        let far = Some(Rows { top: 560, bottom: 580 });
        for rows in [one, far, two] {
            assert_eq!(c.next(None, rows, 800), None);
        }
        let area = c.next(None, one, 800);
        assert_eq!(area, Some(Rows { top: 96, bottom: 204 }));
        assert_eq!(c.next(area, two, 800), area);
        assert_eq!(c.next(area, far, 800), None);
        assert_eq!(c.next(None, far, 800), None);
        assert_eq!(c.next(None, None, 800), None);
    }
}
