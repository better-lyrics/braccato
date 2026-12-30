//! Shared line composition, atlas packing, mip selection and draw submission.
use crate::gpu::{BlurInput, BlurRegion, Gpu, Quad};
use crate::layout::Rect;
use crate::paint::Blur;
use std::ops::Range;
/// A blur narrower than this many device pixels is not worth blurring: drawn as it is.
const MIN_BLUR_PX: f32 = 1.0;

/// Something drawn blurred this frame: quads already placed on the line pages, the blur's standard
/// deviation in CSS pixels, and which canvas quad is its composite.
struct BlurJob {
    upload: u64,
    quads: Range<usize>,
    /// Apply the line glide to the composite so the cached source geometry stays stable.
    dy: f32,
    whole_line: bool,
    sigma: f32,
    composite: usize,
}

#[derive(Default)]
struct Jobs {
    jobs: Vec<BlurJob>,
    quads: Vec<Quad>,
}

impl Jobs {
    fn clear(&mut self) {
        self.jobs.clear();
        self.quads.clear();
    }
    fn iter(&self) -> impl Iterator<Item = (&BlurJob, &[Quad])> {
        self.jobs.iter().map(|job| (job, &self.quads[job.quads.clone()]))
    }
}

/// Keep at least one texel per sigma for compact glows and 1.5 for
/// general blurs, rounding down to a whole mip level.
fn coarseness(sigma_px: f32, compact: bool, extent_px: f32) -> f32 {
    let minimum = if compact { 1.0 } else { 1.5 };
    let step = 2f32.powi((sigma_px.max(0.5) / minimum).log2().floor().max(0.0) as i32);
    // A dot or accent can cover just two samples at the compact scale.
    // Keep the normal mip in that case to preserve its glow as it moves.
    if compact && step > 1. && extent_px < 3. * step && sigma_px < 1.5 * step {
        step * 0.5
    } else {
        step
    }
}

/// The Gaussian to apply at scale `ds`: averaging down and filtering back up already widen the blur
/// by about ds^2 / 4 in variance, which comes out of it.
fn blur_sigma(sigma_px: f32, ds: f32) -> f32 {
    if ds > 1.0 {
        (sigma_px * sigma_px - ds * ds / 4.0).max(sigma_px * sigma_px / 4.0).sqrt()
    } else {
        sigma_px
    }
}

// A line can get a fresh mask every frame as its weight animates. For a
// small box filter, reading the original masks costs less than encoding
// separate mip passes. The compact compute shader reads real mips, and HDR
// keeps the original rounding at every level.
fn filter_in_atlas(ds: f32, compact: bool, hdr: bool, source: &[Quad]) -> bool {
    matches!(ds, 2. | 4.) && !compact && !hdr && source.iter().all(Quad::plain_mask)
}

/// Moves quads down by `dy`.
fn shift(quads: &mut [Quad], dy: f32) {
    if dy != 0.0 {
        for quad in quads {
            quad.rect[1] += dy;
        }
    }
}

/// The blur atlas: every job's quads moved to where they are drawn in it, left to right in rows.
#[derive(Default)]
struct Atlas {
    quads: Vec<Quad>,
    regions: Vec<BlurInput>,
    /// One to two texels per sigma, for a frame with only small glows.
    compact: bool,
    shelf: Shelf,
    /// How far lines that stand still have filled it.
    still: (usize, usize, Shelf),
}

#[derive(Clone, Copy, Default)]
struct Shelf {
    x: f32,
    y: f32,
    height: f32,
    /// The widest row.
    width: f32,
}

impl Atlas {
    const ROW_WIDTH: f32 = 1024.0;

    /// Back to what holds from frame to frame.
    fn rewind(&mut self) {
        let (regions, quads, shelf) = self.still;
        self.regions.truncate(regions);
        self.quads.truncate(quads);
        self.shelf = shelf;
    }

    /// Lays out a job and returns its composite, or `None` with no room left.
    fn place(&mut self, job: &BlurJob, source: &[Quad], dpr: f32, gpu: &mut Gpu) -> Option<Quad> {
        let sigma_px = job.sigma * dpr;
        // What the job covers, and three sigma around it where the blur still shows.
        let bounds = source
            .iter()
            .map(|q| Rect { x: q.rect[0], y: q.rect[1], w: q.rect[2], h: q.rect[3] })
            .reduce(|a, b| a.union(&b))
            .unwrap_or_default();
        let mut ds = coarseness(sigma_px, self.compact, bounds.w.max(bounds.h) * dpr);
        // Keep the sampling grid anchored to the ink. Fractional padding slides the glyphs
        // across texel centres as the glow shrinks, making entire rows of samples blink.
        // An oversized job can take a coarser grid, so round the padding at the chosen scale.
        let (scale, pad, w, h) = loop {
            let scale = dpr / ds;
            let pad = (3.0 * sigma_px / ds).ceil();
            let border = 2.0 * (pad + 1.0);
            let w = (bounds.w * scale).ceil() + border;
            let h = (bounds.h * scale).ceil() + border;
            if w <= Self::ROW_WIDTH && h <= crate::gpu::MAX_ATLAS as f32 {
                break (scale, pad, w, h);
            }
            if ds >= 256.0 {
                return None;
            }
            ds *= 2.0;
        };
        let region = bounds.expand(pad / scale, pad / scale);
        let shelf = &mut self.shelf;
        if shelf.x + w > Self::ROW_WIDTH {
            (shelf.x, shelf.y, shelf.height) = (0.0, shelf.y + shelf.height, 0.0);
        }
        let (x, y) = (shelf.x, shelf.y);
        if y + h > crate::gpu::MAX_ATLAS as f32 {
            return None;
        }
        shelf.x += w;
        shelf.width = shelf.width.max(shelf.x);
        shelf.height = shelf.height.max(h);
        let mip = if ds == 1. {
            0.
        } else if filter_in_atlas(ds, self.compact, gpu.hdr(), source) {
            -ds
        } else {
            let level = ds.log2();
            gpu.require_mip(job.upload, level as u32);
            level
        };
        let first = self.quads.len();
        self.quads.extend(source.iter().map(|q| {
            let mut q = *q;
            q.rect = [
                (q.rect[0] - bounds.x) * scale + x + 1.0 + pad,
                (q.rect[1] - bounds.y) * scale + y + 1.0 + pad,
                q.rect[2] * scale,
                q.rect[3] * scale,
            ];
            if q.wave[2] == Quad::DOTS {
                // Antialias over one atlas texel, which spans ds device pixels.
                q.uv[2] *= ds;
                q.uv[3] *= ds;
            } else if q.wave[2] != Quad::RING {
                q.wave[3] = mip;
            }
            q
        }));
        self.regions.push(BlurInput {
            upload: job.upload,
            quads: first..self.quads.len(),
            region: BlurRegion { rect: [x, y, w, h], params: [blur_sigma(sigma_px, ds) / ds, 0.0, 0.0, 0.0] },
        });
        Some(Quad {
            rect: [region.x, region.y + job.dy, region.w, region.h],
            uv: [x + 1.0, y + 1.0, x + 1.0 + region.w * scale, y + 1.0 + region.h * scale],
            wave: [0.0, 0.0, Quad::BLURRED, 0.0],
            ..Default::default()
        })
    }
}

/// The scene, kept from frame to frame: a frame in which only a few lines move draws just those
/// again, over what they drew before, and submits the rest as it was.
#[derive(Default)]
pub(crate) struct Compositor {
    pub quads: Vec<Quad>,
    /// Blurs of lines that stand still. They come first in the atlas and keep their places there.
    still: Jobs,
    moving: Jobs,
    atlas: Atlas,
    /// The line being drawn.
    line: Vec<Quad>,
    /// The last frame had more blurs than room for them, and drew some sharp.
    pub crowded: bool,
}

impl Compositor {
    /// Translate the whole incoming window, including the composites of blurred words.
    #[cfg(target_arch = "wasm32")]
    pub(crate) fn translate(&mut self, dy: f32) {
        shift(&mut self.quads, dy);
        for job in self.still.jobs.iter_mut().chain(&mut self.moving.jobs) {
            job.dy += dy;
        }
    }

    pub fn clear(&mut self) {
        self.quads.clear();
        self.still.clear();
        self.moving.clear();
        self.atlas.still = Default::default();
    }

    /// Starts from the last frame, for the lines that moved to be drawn over.
    #[cfg(any(target_arch = "wasm32", test))]
    pub fn restart(&mut self) {
        self.moving.clear();
    }

    /// Draws a line `dy` further down in place of the quads `over`, which are empty at the end for a
    /// new one, and returns how many it takes. The blurs of a `still` line outlast `restart`.
    #[allow(clippy::too_many_arguments)]
    pub fn line(
        &mut self,
        over: Range<usize>,
        still: bool,
        upload: u64,
        dy: f32,
        line_blur: f32,
        dpr: f32,
        (under, quads, blurs): (&[Quad], &[Quad], &[Blur]),
    ) -> usize {
        let earlier = self.still.jobs.len();
        let jobs = if still { &mut self.still } else { &mut self.moving };
        let line = &mut self.line;
        line.clear();
        let mut blur = |line: &mut Vec<Quad>, sources: &mut dyn Iterator<Item = &[Quad]>, sigma, whole_line| {
            let first = jobs.quads.len();
            for source in sources {
                jobs.quads.extend_from_slice(source);
            }
            let composite = over.start + line.len();
            jobs.jobs.push(BlurJob { upload, quads: first..jobs.quads.len(), dy, whole_line, sigma, composite });
            line.push(Quad::default());
        };
        if line_blur * dpr >= MIN_BLUR_PX {
            let glows = blurs.iter().map(|blur| &blur.quads[..]);
            blur(line, &mut [under].into_iter().chain(glows).chain([quads]), line_blur, true);
        } else {
            line.extend_from_slice(under);
            for glow in blurs {
                if glow.sigma * dpr >= MIN_BLUR_PX {
                    blur(line, &mut [&glow.quads[..]].into_iter(), glow.sigma, false);
                } else {
                    line.extend_from_slice(&glow.quads);
                }
            }
            line.extend_from_slice(quads);
            shift(line, dy);
        }
        let len = line.len();
        if over.len() == len {
            self.quads[over].copy_from_slice(line);
        } else {
            // What is drawn after it moves along, and with it where the blurs there go.
            for job in self.still.jobs[..earlier].iter_mut().filter(|job| job.composite >= over.end) {
                job.composite = job.composite + len - over.len();
            }
            self.quads.splice(over, line.iter().copied());
        }
        len
    }

    /// Draws the frame: the blur jobs into the atlas and blurred there, then the canvas, where each
    /// job is one quad of the atlas in the place its quads would have been. `kept` is how many quads
    /// at the start and the end are the last frame's.
    pub fn submit(&mut self, gpu: &mut Gpu, dpr: f32, kept: (usize, usize)) {
        let Self { quads, still, moving, atlas, .. } = self;
        // A compact glow pass keeps one to two texels per sigma. Preserve
        // the finer grid for whole lines, oversized radii and complex effects.
        let every = || still.iter().chain(moving.iter());
        let compact = every().all(|(job, _)| !job.whole_line && job.sigma * dpr < 32.)
            && gpu.compact_glows(every().map(|(_, source)| source));
        let regrid = compact != atlas.compact;
        if regrid {
            atlas.compact = compact;
            atlas.still = Default::default();
        }
        let mut place = |atlas: &mut Atlas, (job, source): (&BlurJob, &[Quad])| {
            let composite = atlas.place(job, source, dpr, gpu);
            composite.map(|composite| quads[job.composite] = composite).is_some()
        };
        atlas.rewind();
        let mut fits = still.iter().skip(atlas.still.0).all(|job| place(atlas, job));
        atlas.still = (atlas.regions.len(), atlas.quads.len(), atlas.shelf);
        // Pack whole lines before the glows that change width on every beat.
        for whole_line in [true, false] {
            fits = fits && moving.iter().filter(|(job, _)| job.whole_line == whole_line).all(|job| place(atlas, job));
        }
        self.crowded = !fits;
        if !fits {
            // Which ones find no room must not change as a line starts and stops moving.
            atlas.still = Default::default();
            atlas.rewind();
            let mut jobs: Vec<_> = still.iter().chain(moving.iter()).collect();
            jobs.sort_unstable_by_key(|(job, _)| (!job.whole_line, job.composite));
            jobs.retain(|job| !place(atlas, *job));
            // They are drawn sharp, in place of their composites, rather than not at all.
            jobs.sort_unstable_by_key(|(job, _)| std::cmp::Reverse(job.composite));
            for (job, source) in jobs {
                let mut source = source.to_vec();
                shift(&mut source, job.dy);
                quads.splice(job.composite..job.composite + 1, source);
            }
        }
        #[cfg(target_arch = "wasm32")]
        if !regrid && !self.crowded {
            gpu.kept_edges(kept.0, kept.1);
        }
        #[cfg(not(target_arch = "wasm32"))]
        let _ = (regrid, kept);
        let Atlas { quads: sources, regions, shelf, .. } = &self.atlas;
        let used = (shelf.width as u32, (shelf.y + shelf.height).ceil() as u32);
        gpu.draw(&self.quads, sources, regions, used, compact);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_drawn_over_itself_leaves_the_scene_a_full_pass_would() {
        let quad = |x: f32| Quad { rect: [x, 0., 1., 1.], ..Quad::default() };
        let glow = |x: f32| Blur { quads: vec![quad(x)], sigma: 4., part: None };
        let scene = |glows: &[Blur], sung: &[Quad]| {
            let mut scene = Compositor::default();
            let mut lines = vec![];
            for (still, blur, glows, quads) in [
                (true, 3., &[][..], &[quad(1.), quad(2.)][..]),
                (false, 0., glows, sung),
                (true, 0., &[glow(9.)], &[quad(3.)]),
                (true, 3., &[], &[quad(4.)]),
            ] {
                let end = scene.quads.len();
                lines.push(end..end + scene.line(end..end, still, 7, 5., blur, 1., (&[], quads, glows)));
            }
            (scene, lines)
        };
        let jobs = |jobs: &Jobs| -> Vec<_> {
            jobs.iter()
                .map(|(job, source)| (job.composite, job.whole_line, bytemuck::cast_slice::<_, u8>(source).to_vec()))
                .collect()
        };
        let (mut kept, lines) = scene(&[glow(5.)], &[quad(6.), quad(7.)]);
        assert_eq!((kept.quads.len(), lines[1].clone()), (7, 1..4));
        for (glows, sung) in
            [(vec![glow(5.), glow(6.)], vec![quad(6.5)]), (vec![], vec![quad(8.); 5]), (vec![], vec![])]
        {
            let (full, fresh) = scene(&glows, &sung);
            kept.restart();
            let over = lines[1].start..kept.quads.len() - 3;
            assert_eq!(kept.line(over, false, 7, 5., 0., 1., (&[], &sung, &glows)), fresh[1].len());
            assert_eq!(bytemuck::cast_slice::<_, u8>(&kept.quads), bytemuck::cast_slice::<_, u8>(&full.quads));
            assert_eq!(jobs(&kept.moving), jobs(&full.moving));
            assert_eq!(jobs(&kept.still), jobs(&full.still));
        }
    }

    #[test]
    fn small_highlights_keep_the_regular_filter_grid() {
        for sigma in [1., 2.5, 3., 8.875, 12., 17.] {
            let regular = coarseness(sigma, false, 1.);
            assert_eq!(coarseness(sigma, true, 1.), regular);
        }
        assert_eq!(coarseness(8.875, true, 18.), 4.);
        assert_eq!(coarseness(8.875, true, 24.), 8.);
    }

    #[test]
    fn only_small_sdr_atlas_filters_can_read_plain_masks_directly() {
        let mask = Quad { wave: [0., 0., 9., 0.], ..Quad::default() };
        for ds in [2., 4.] {
            assert!(filter_in_atlas(ds, false, false, &[mask]));
            assert!(!filter_in_atlas(ds, true, false, &[mask]));
            assert!(!filter_in_atlas(ds, false, true, &[mask]));
            for code in [10., Quad::BLURRED, Quad::BOX, Quad::RING] {
                let other = Quad { wave: [0., 0., code, 0.], ..mask };
                assert!(!filter_in_atlas(ds, false, false, &[mask, other]));
            }
            let blend = Quad { wave: [0.5, 0., 9., 0.], ..mask };
            assert!(!filter_in_atlas(ds, false, false, &[blend]));
            let wave = Quad { ramp: [0., 0., 0., 1.], ..mask };
            assert!(!filter_in_atlas(ds, false, false, &[wave]));
        }
        for ds in [1., 8., 16.] {
            assert!(!filter_in_atlas(ds, false, false, &[mask]));
        }
    }
}
