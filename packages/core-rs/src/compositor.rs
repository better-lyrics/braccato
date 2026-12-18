//! Shared line composition, atlas packing, mip selection and draw submission.
use crate::gpu::{BlurInput, BlurRegion, Gpu, Quad};
use crate::layout::Rect;
use crate::paint::Blur;
/// A blur narrower than this many device pixels is not worth blurring: drawn as it is.
const MIN_BLUR_PX: f32 = 1.0;

/// Something drawn blurred this frame: quads already placed on the line pages, the blur's standard
/// deviation in CSS pixels, and which canvas quad is its composite.
struct BlurJob {
    upload: u64,
    quads: std::ops::Range<usize>,
    /// Apply the line glide to the composite so the cached source geometry stays stable.
    dy: f32,
    whole_line: bool,
    sigma: f32,
    composite: usize,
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

#[derive(Default)]
pub(crate) struct Compositor {
    pub quads: Vec<Quad>,
    blur_jobs: Vec<BlurJob>,
    blur_quads: Vec<Quad>,
    blur_regions: Vec<BlurInput>,
}
impl Compositor {
    pub fn clear(&mut self) {
        self.restart(0);
    }
    pub fn restart(&mut self, retained: usize) {
        self.quads.truncate(retained);
        self.blur_jobs.clear();
        self.blur_quads.clear();
    }
    pub fn line(&mut self, upload: u64, dy: f32, line_blur: f32, dpr: f32, layers: (&[Quad], &[Quad], &[Blur])) {
        let (under, quads, blurs) = layers;
        let mut queue_blur = |canvas: &mut Vec<Quad>, first, end, sigma, whole_line| {
            self.blur_jobs.push(BlurJob { upload, quads: first..end, dy, whole_line, sigma, composite: canvas.len() });
            canvas.push(Quad::default());
        };
        // All jobs share one allocation. Pack whole lines before the glows that
        // change width on every beat, while preserving canvas stacking order.
        if line_blur * dpr >= MIN_BLUR_PX {
            let first = self.blur_quads.len();
            self.blur_quads.extend_from_slice(under);
            for blur in blurs {
                self.blur_quads.extend_from_slice(&blur.quads);
            }
            self.blur_quads.extend_from_slice(quads);
            queue_blur(&mut self.quads, first, self.blur_quads.len(), line_blur, true);
            return;
        }
        let start = self.quads.len();
        self.quads.extend_from_slice(under);
        for blur in blurs {
            if blur.sigma * dpr >= MIN_BLUR_PX {
                let first = self.blur_quads.len();
                self.blur_quads.extend_from_slice(&blur.quads);
                queue_blur(&mut self.quads, first, self.blur_quads.len(), blur.sigma, false);
            } else {
                self.quads.extend_from_slice(&blur.quads);
            }
        }
        self.quads.extend_from_slice(quads);
        shift(&mut self.quads[start..], dy);
    }
    /// Draws the frame: the blur jobs into the atlas and blurred there, then the canvas, where each
    /// job is one quad of the atlas in the place its quads would have been.
    pub fn submit(&mut self, gpu: &mut Gpu, dpr: f32) {
        // A compact glow pass keeps one to two texels per sigma. Preserve
        // the finer grid for whole lines, oversized radii and complex effects.
        let compact = self.blur_jobs.iter().all(|j| !j.whole_line && j.sigma * dpr < 32.)
            && gpu.compact_glows(self.blur_jobs.iter().map(|j| &self.blur_quads[j.quads.clone()]));
        const ROW_WIDTH: f32 = 1024.0;
        let mut used_width = 0f32;
        let (mut x, mut y, mut row_h) = (0.0f32, 0.0f32, 0.0f32);
        self.blur_regions.clear();
        let mut unplaced = Vec::new();
        let jobs = self.blur_jobs.iter().enumerate();
        let lines = jobs.clone().filter(|(_, job)| job.whole_line);
        let glows = jobs.filter(|(_, job)| !job.whole_line);
        for (job_index, job) in lines.chain(glows) {
            let source = &mut self.blur_quads[job.quads.clone()];
            let sigma_px = job.sigma * dpr;
            // What the job covers, and three sigma around it where the blur still shows.
            let mut region = source
                .iter()
                .map(|q| Rect { x: q.rect[0], y: q.rect[1], w: q.rect[2], h: q.rect[3] })
                .reduce(|a, b| a.union(&b))
                .unwrap_or_default();
            let mut ds = coarseness(sigma_px, compact, region.w.max(region.h) * dpr);
            region = region.expand(3.0 * job.sigma, 3.0 * job.sigma);
            // A job wider than a row (a long line blurred at a high pixel ratio) is drawn coarser
            // until it fits; its blur hides the difference.
            let size = |ds: f32| ((region.w * dpr / ds).ceil() + 2.0, (region.h * dpr / ds).ceil() + 2.0);
            while (size(ds).0 > ROW_WIDTH || size(ds).1 > crate::gpu::MAX_ATLAS as f32) && ds < 256.0 {
                ds *= 2.0;
            }
            let scale = dpr / ds;
            let (w, h) = size(ds);
            if x + w > ROW_WIDTH {
                (x, y, row_h) = (0.0, y + row_h, 0.0);
            }
            if w > ROW_WIDTH || y + h > crate::gpu::MAX_ATLAS as f32 {
                unplaced.push(job_index);
                continue;
            }
            let mip = if ds == 1. {
                0.
            } else if filter_in_atlas(ds, compact, gpu.hdr(), source) {
                -ds
            } else {
                let level = ds.log2();
                gpu.require_mip(job.upload, level as u32);
                level
            };
            for q in source {
                q.rect = [
                    (q.rect[0] - region.x) * scale + x + 1.0,
                    (q.rect[1] - region.y) * scale + y + 1.0,
                    q.rect[2] * scale,
                    q.rect[3] * scale,
                ];
                if q.wave[2] != Quad::RING {
                    q.wave[3] = mip;
                }
            }
            self.blur_regions.push(BlurInput {
                upload: job.upload,
                quads: job.quads.clone(),
                region: BlurRegion { rect: [x, y, w, h], params: [blur_sigma(sigma_px, ds) / ds, 0.0, 0.0, 0.0] },
            });
            self.quads[job.composite] = Quad {
                rect: [region.x, region.y + job.dy, region.w, region.h],
                uv: [x + 1.0, y + 1.0, x + 1.0 + region.w * scale, y + 1.0 + region.h * scale],
                wave: [0.0, 0.0, Quad::BLURRED, 0.0],
                ..Default::default()
            };
            x += w;
            used_width = used_width.max(x);
            row_h = row_h.max(h);
        }
        let used = (used_width as u32, (y + row_h).ceil() as u32);
        // With the atlas full, what is left is drawn sharp, in place of its composite, rather than
        // not at all.
        if !unplaced.is_empty() {
            unplaced.sort_unstable();
            let mut quads = Vec::with_capacity(self.quads.len());
            let mut next = unplaced.iter().map(|&i| &self.blur_jobs[i]).peekable();
            for (index, quad) in self.quads.iter().enumerate() {
                match next.peek() {
                    Some(job) if job.composite == index => {
                        let start = quads.len();
                        quads.extend_from_slice(&self.blur_quads[job.quads.clone()]);
                        shift(&mut quads[start..], job.dy);
                        next.next();
                    }
                    _ => quads.push(*quad),
                }
            }
            self.quads = quads;
        }

        gpu.draw(&self.quads, &self.blur_quads, &self.blur_regions, used, compact);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
