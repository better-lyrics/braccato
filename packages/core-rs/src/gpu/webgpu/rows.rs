//! Find consecutive frames that change just a few rows of an otherwise still view.
//! Coordinates here are physical pixels, and the bottom edge is exclusive.

use super::{BlurInput, Quad};

/// How far a quad turned or skewed about its centre reaches from there, across and down. It is
/// packed as in vs_affine.
fn turned(quad: &Quad) -> Option<(f32, f32)> {
    if quad.ramp[3] > -524288. || quad.wave[2] <= 0. {
        return None;
    }
    let packed = -quad.ramp[3] as u32;
    let (sin, cos) = ((packed & 1023) as f32 * std::f32::consts::TAU / 1024.).sin_cos();
    let skew = |bits: u32| (((bits & 127) as f32 - 64.) / 0.75).to_radians().tan().abs();
    let (w, h) = (quad.rect[2].abs() / 2., quad.rect[3].abs() / 2.);
    let (across, down) = (w + h * skew(packed >> 10), h + w * skew(packed >> 17));
    Some((cos.abs() * across + sin.abs() * down, sin.abs() * across + cos.abs() * down))
}

/// The columns of a quad that is not a plate.
fn sides(quad: &Quad) -> (f32, f32) {
    let [x, _, w, _] = quad.rect;
    match turned(quad) {
        Some((reach, _)) => (x + w / 2. - reach, x + w / 2. + reach),
        None => (x.min(x + w), x.max(x + w)),
    }
}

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
    if let Some((_, reach)) = turned(quad) {
        return (y + h / 2. - reach, y + h / 2. + reach);
    }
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
        (height, css_height): (u32, f32),
        palette_dirty: bool,
        patches: &[Patch],
        regions: &[BlurInput],
        dirty: &[usize],
    ) -> (Option<Self>, Ends) {
        let unchanged = |(a, b): &(&Quad, &Quad)| {
            if a.rect[1].to_bits() != b.rect[1].to_bits() || bytemuck::bytes_of(*a) != bytemuck::bytes_of(*b) {
                return false;
            }
            // Negative red encodes live ink. A sweep can additionally
            // read a palette edge even with two fixed ink colors.
            if palette_dirty && (a.lit[0] < 0. || a.unlit[0] < 0. || a.wave[1] > 0.) {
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
        // exceed the split threshold, there is no reason to visit the middle.
        let wide = |quads: &[Quad]| {
            if quads.len() < 8 {
                return false;
            }
            let a = quads[0].rect[1];
            let b = quads[quads.len() - 1].rect[1];
            a.max(b).min(css_height) - a.min(b).max(0.) >= css_height * 0.75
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

impl Rows {
    fn contains(self, other: Self) -> bool {
        self.top <= other.top && other.bottom <= self.bottom
    }

    fn union(self, other: Self) -> Self {
        Self { top: self.top.min(other.top), bottom: self.bottom.max(other.bottom) }
    }

    pub fn len(self) -> u32 {
        self.bottom - self.top
    }

    /// These rows, those above them and those below them, which can be none.
    #[cfg(target_arch = "wasm32")]
    pub fn split(self, height: u32) -> [Self; 3] {
        [self, Self { top: 0, bottom: self.top }, Self { top: self.bottom, bottom: height }]
    }
}

/// What a frame presents.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Step {
    /// The base canvas, with everything on it.
    Whole,
    /// The strip in a new place, and the rows above and below it on canvases of their own.
    Place(Rows),
    /// The strip alone, where it is.
    Strip,
}

/// Every canvas Chrome presents costs it about as much as the lyrics' own frame logic, and it
/// blends every pixel of the ones that changed. So what changes is kept on one strip, only as tall
/// as the lines that are moving. Moving it draws the rows around it too, so it goes where the
/// changes have settled, and less readily once a move turns out not to last.
#[derive(Default)]
pub(super) struct Split {
    at: Option<Rows>,
    /// Localized updates in a row on a whole canvas.
    frames: u32,
    /// Frames to stay on a whole canvas first.
    wait: u32,
    /// Frames in a row that changed the whole view.
    run: u32,
    /// Frames since the view was split, and since the strip last moved.
    age: u32,
    since: u32,
    /// What changed since the strip was last as short as it could be, and for how many frames.
    seen: Option<Rows>,
    loose: u32,
    /// The rows the strip was placed for.
    held: Option<Rows>,
    /// Whether the last move made the strip shorter, and how often it then had to grow right back.
    shrank: bool,
    regrown: u32,
}

impl Split {
    /// Rows kept on each side of a change, for the next words and their glow.
    const PAD: u32 = 8;
    /// A strip this much taller than it has to be, for this many frames, shrinks.
    const SLACK: u32 = 64;
    const PATIENCE: u32 = 6;
    /// Heights come in steps, so most moves keep the canvas's size and with it its textures.
    const STEP: u32 = 16;
    /// A split that ends within this many frames was not worth its cost.
    const BRIEF: u32 = 10;
    /// Changes this many frames apart can belong to one animation, such as the words of a duet.
    const PAUSE: u32 = 60;
    /// A view that changes for this many frames in a row is on its way elsewhere.
    const GLIDE: u32 = 4;

    /// The page's styles or position do not allow a strip. They seldom change, so do not look
    /// at them again on every other frame.
    #[cfg(target_arch = "wasm32")]
    pub fn refused() -> Self {
        Self { wait: 2 * Self::PAUSE, ..Self::default() }
    }

    pub fn active(&self) -> bool {
        self.at.is_some()
    }

    pub fn next(&mut self, changed: Option<Rows>, height: u32) -> Step {
        self.age = self.age.saturating_add(1);
        self.since = self.since.saturating_add(1);
        let whole = |rows: Rows| height < 144 || rows.len() * 4 >= height * 3;
        let Some(rows) = changed.filter(|&rows| !whole(rows)) else {
            return self.join(changed.is_some());
        };
        self.run = 0;
        let Some(at) = self.at else {
            if self.wait > 0 {
                self.wait -= 1;
                return Step::Whole;
            }
            if rows.len() > height / 2 {
                self.frames = 0;
                return Step::Whole;
            }
            // Wait for localized updates before paying to split a stationary view.
            self.frames += 1;
            if self.frames < if rows.len() <= height / 4 { 2 } else { 4 } {
                return Step::Whole;
            }
            *self = Self::default();
            return self.place(rows, height);
        };
        if !at.contains(rows) {
            // Growing keeps the rows that were changing; a line elsewhere starts over, unless
            // the two take turns.
            let near = (rows.top < at.bottom && at.top < rows.bottom) || self.since < Self::BRIEF;
            let again = self.since < Self::PAUSE;
            let keep = if again { self.held } else { self.seen }.filter(|_| near);
            let to = keep.map_or(rows, |keep| keep.union(rows));
            if whole(to) {
                return self.join(true);
            }
            // Rows that change once in a while, with a video's colors for example, would
            // have it shrink and grow for as long as they do.
            if !again {
                self.regrown = 0;
            } else if near && self.shrank {
                self.regrown = (self.regrown + 1).min(4);
            }
            return self.place(to, height);
        }
        let seen = self.seen.map_or(rows, |seen| seen.union(rows));
        if at.len() > seen.len() + 2 * Self::PAD + Self::STEP + Self::SLACK {
            self.loose += 1;
            if self.loose >= Self::PATIENCE << self.regrown {
                let step = self.place(seen, height);
                self.shrank = true;
                return step;
            }
            self.seen = Some(seen);
        } else {
            self.loose = 0;
            self.seen = Some(rows);
        }
        Step::Strip
    }

    fn join(&mut self, whole: bool) -> Step {
        let brief = self.at.is_some() && self.age < Self::BRIEF;
        let run = if whole { self.run + 1 } else { 0 };
        // The pause is for changes that flicker. After a glide it would only last until the next one,
        // in a song with evenly timed lines.
        let wait = match (run < Self::GLIDE, brief) {
            (false, _) => 0,
            (true, true) => Self::PAUSE,
            (true, false) => self.wait.saturating_sub(1),
        };
        *self = Self { wait, run, ..Self::default() };
        Step::Whole
    }

    fn place(&mut self, rows: Rows, height: u32) -> Step {
        let tall = (rows.len() + 2 * Self::PAD).next_multiple_of(Self::STEP).min(height);
        let top = rows.top.saturating_sub((tall - rows.len()) / 2).min(height - tall);
        let at = Rows { top, bottom: top + tall };
        *self = Self {
            at: Some(at),
            seen: Some(rows),
            held: Some(rows),
            age: self.age,
            regrown: self.regrown,
            ..Self::default()
        };
        Step::Place(at)
    }
}

/// Each strip only needs the columns touched by the visible slice.
/// Pad both edges so small animations do not resize the backing texture.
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
            let (left, right) = sides(q);
            first = first.min(left);
            last = last.max(right);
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
            let (left, right) = sides(q);
            left >= self.left && right <= self.right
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
    fn palette_refresh_keeps_static_rows_and_repaints_live_ink() {
        let mut scene = [line(1.), line(60.), line(120.)];
        scene[1].lit[0] = -4.;
        let (damage, matched) = Rows::changed(&scene, &scene, (400, 200.), true, &[], &[], &[]);
        assert!(damage.is_some());
        assert_eq!(matched.middle(&scene).len(), 1);
        scene[1].lit[0] = 0.;
        scene[1].wave[1] = 1.;
        assert!(Rows::changed(&scene, &scene, (400, 200.), true, &[], &[], &[]).0.is_some());
    }

    #[test]
    fn unchanged_ends_stay_hidden_across_insertions_and_removals() {
        let band = Rows { top: 40, bottom: 80 };
        let before = [line(1.), line(48.), line(120.), line(150.)];
        let after = [before[0], line(51.), line(60.), before[2], before[3]];
        let mut hidden = band.hidden(&before, 200, 200.);
        let matches = |a: &[Quad], b: &[Quad]| Rows::changed(a, b, (200, 200.), false, &[], &[], &[]).1;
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
        let damage = |a: &[Quad], b: &[Quad]| Rows::changed(a, b, (200, 100.), false, &[], &[], &[]).0;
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
        let change = |quads: &[Quad]| Rows::changed(&[], quads, (200, 100.), false, &[], &[], &[]).0;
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
        let damage = |a: &[Quad], b: &[Quad]| Rows::changed(a, b, (800, 400.), false, &[], &[], &[]).0;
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
        let damage = |patches: &[Patch], dirty: &[usize]| {
            Rows::changed(&quads, &quads, (400, 400.), false, patches, &regions, dirty).0
        };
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
        let (damage, matched) = Rows::changed(&quads, &quads, (400, 400.), false, &[shelf], &[], &[]);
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
        assert_eq!(
            Rows::changed(&[], &[inverted], (200, 200.), false, &[], &[], &[]).0,
            Some(Rows { top: 59, bottom: 81 })
        );
    }

    #[test]
    fn the_strip_stays_for_changes_inside_it_and_follows_the_ones_outside() {
        let rows = |top, bottom| Some(Rows { top, bottom });
        let mut split = Split::default();
        assert_eq!(split.next(rows(300, 380), 800), Step::Whole);
        let Step::Place(first) = split.next(rows(300, 380), 800) else { panic!("two local frames split the view") };
        assert_eq!(first, Rows { top: 292, bottom: 388 });
        for _ in 0..100 {
            assert_eq!(split.next(rows(310, 385), 800), Step::Strip);
        }
        // A second row joins in: one move covers both.
        let Step::Place(both) = split.next(rows(380, 460), 800) else { panic!("grows") };
        assert!(both.contains(Rows { top: 310, bottom: 460 }));
        for _ in 0..20 {
            assert_eq!(split.next(rows(320, 450), 800), Step::Strip);
        }
        // A line elsewhere takes the strip with it, and the last rows end it at the edge.
        let Step::Place(last) = split.next(rows(760, 800), 800) else { panic!("moves") };
        assert_eq!((last.bottom, last.len()), (800, 64));
        // A glide has the whole view move.
        assert_eq!(split.next(rows(0, 800), 800), Step::Whole);
        assert!(!split.active());
        assert_eq!(split.next(rows(300, 380), 800), Step::Whole);
        assert_eq!(split.next(None, 800), Step::Whole);
        assert_eq!(split.next(rows(300, 380), 800), Step::Whole);
    }

    #[test]
    fn a_strip_left_tall_by_a_transition_shrinks_to_what_still_changes() {
        let mut split = Split::default();
        let tall = Some(Rows { top: 100, bottom: 480 });
        let steps: Vec<_> = (0..4).map(|_| split.next(tall, 800)).collect();
        assert!(matches!(steps[..], [Step::Whole, Step::Whole, Step::Whole, Step::Place(_)]));
        let line = Some(Rows { top: 200, bottom: 280 });
        // The transition's own rows count for one more frame.
        let moved = (0..20).map(|_| split.next(line, 800)).position(|step| step != Step::Strip);
        assert!(moved.is_some_and(|frame| frame <= Split::PATIENCE as usize + 1), "{moved:?}");
        assert!(split.at.unwrap().len() <= 160);
        for _ in 0..50 {
            assert_eq!(split.next(line, 800), Step::Strip);
        }
    }

    #[test]
    fn changes_that_keep_coming_back_stop_moving_the_strip() {
        let rows = |top, bottom| Some(Rows { top, bottom });
        let moves = |changed: &dyn Fn(usize) -> Option<Rows>| {
            let mut split = Split::default();
            (0..1200).filter(|&i| matches!(split.next(changed(i), 800), Step::Place(_))).count()
        };
        // A sung row in a video's color, over the one being sung, on a fast display.
        assert!(moves(&|i| if i % 8 == 0 { rows(400, 620) } else { rows(515, 620) }) <= 6);
        // Every line in such a color: the view is whole again before a strip can pay for itself.
        assert!(moves(&|i| if i % 4 == 0 { None } else { rows(300, 380) }) <= 20);
        // Two lines that take turns.
        assert!(moves(&|i| if i % 2 == 0 { rows(100, 180) } else { rows(420, 500) }) <= 2);
        // Each word's glow grows for `up` frames and fades before the next one.
        let glow = |i: usize, up: u32| match i as u32 % 42 {
            i if i < up => 58 * (i + 1) / up,
            i => 58 * (42 - i) / (42 - up),
        };
        for up in [1, 3, 6, 12] {
            assert!(moves(&|i| rows(300 - glow(i, up), 380 + glow(i, up))) <= 12);
        }
        // Two voices whose words start a little or half a word apart.
        for apart in [5, 21] {
            assert!(moves(&|i| rows(300 - glow(i, 1), 480 + glow(i + apart, 1))) <= 12);
        }
    }

    #[test]
    fn the_strip_returns_after_every_glide_of_evenly_timed_lines() {
        for glide in [6, 18, 32] {
            for apart in glide + 14..=90 {
                for start in 0..apart {
                    let mut split = Split::default();
                    let mut whole = 0;
                    for i in 0..apart * 12 {
                        let gliding = (i + start) % apart < glide;
                        let rows = if gliding { Rows { top: 0, bottom: 800 } } else { Rows { top: 300, bottom: 380 } };
                        let step = split.next(Some(rows), 800);
                        whole += usize::from(i >= apart * 2 && !gliding && step == Step::Whole);
                    }
                    assert!(whole <= 20, "{whole} whole frames, {glide} of {apart} gliding from {start}");
                }
            }
        }
    }

    #[test]
    fn a_turned_word_reaches_past_its_box() {
        let word = Quad { rect: [0., 100., 200., 40.], wave: [0., 0., 5., 0.], ..Default::default() };
        let packed =
            |turn: u32, x: u32, y: u32| Quad { ramp: [0., 0., 0., -((turn | x << 10 | y << 17) as f32)], ..word };
        let close = |quad: &Quad, top: f32, bottom: f32| {
            let (a, b) = span(quad);
            assert!((a - top).abs() < 0.1 && (b - bottom).abs() < 0.1, "{a} {b}");
        };
        close(&packed(0, 64, 64), 100., 140.);
        close(&packed(256, 64, 64), 20., 220.);
        // An eighth of a turn, either way.
        close(&packed(128, 64, 64), 120. - 84.85, 120. + 84.85);
        close(&packed(896, 64, 64), 120. - 84.85, 120. + 84.85);
        // The sides stay upright while the top and bottom edges slope by 20 degrees.
        close(&packed(0, 64, 79), 120. - 56.4, 120. + 56.4);
        let (left, right) = sides(&packed(0, 109, 64));
        assert!((left + 34.64).abs() < 0.1 && (right - 234.64).abs() < 0.1, "{left} {right}");
        assert_eq!(sides(&Quad { rect: [50., 0., -20., 9.], ..word }), (30., 50.));
    }
}
