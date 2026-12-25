//! What a line drew last, kept so that only what has moved since is painted again.

use super::*;

/// A line's quads on its texture. Of a line being sung whose words move apart from each other, only
/// the ones that do are painted again.
#[derive(Default)]
pub(crate) struct Painted {
    pub quads: Vec<Quad>,
    pub under: Vec<Quad>,
    pub blurs: Vec<Blur>,
    /// The gap each part was in when it was painted, `None` while it moves.
    #[cfg(any(target_arch = "wasm32", test))]
    gaps: Vec<Option<Gap>>,
    /// The parts to paint again.
    stale: Vec<bool>,
    poses: Poses,
    fresh: (Vec<Quad>, Vec<Quad>, Vec<Blur>),
}

impl Painted {
    /// The quads that go under its glows, those over them, and the glows.
    pub fn layers(&self) -> (&[Quad], &[Quad], &[Blur]) {
        (&self.under, &self.quads, &self.blurs)
    }

    /// Looks up what each part does at `lyric`. Returns whether any must be painted again, and until
    /// when none has to be, unless one moves now.
    #[cfg(any(target_arch = "wasm32", test))]
    pub fn look(&mut self, schedule: &Schedule, lyric: f32) -> (bool, Option<f32>) {
        let Self { gaps, stale, .. } = self;
        let mut until = Some(f32::INFINITY);
        let mut count = 0;
        for gap in schedule.part_gaps(lyric) {
            if count == gaps.len() {
                gaps.push(None);
                stale.push(true);
            }
            stale[count] = gap.is_none() || gaps[count] != gap;
            gaps[count] = gap;
            until = until.zip(gap).map(|(until, gap)| until.min(gap.1));
            count += 1;
        }
        gaps.truncate(count);
        stale.truncate(count);
        (stale.contains(&true), until)
    }

    /// The line at `moment`. If it `fits` what was painted, only the parts `look` found to be stale are
    /// worked out again.
    pub fn frame<'a>(
        &mut self,
        fits: bool,
        line: &'a Line,
        layout: &LineLayout,
        phase: Phase,
        moment: Moment,
        theme: &'a Theme,
    ) -> Frame<'a> {
        let stale = fits.then_some(&self.stale[..]).filter(|stale| stale.len() == line.parts.len());
        Frame::after(std::mem::take(&mut self.poses), stale, line, layout, phase, moment, theme)
    }

    /// Paints the line, or with `parts` only those `look` found to need it.
    pub fn paint(
        &mut self,
        layout: &LineLayout,
        placement: Placement,
        frame: Frame<'_>,
        parts: bool,
        place: impl Fn(&mut [Quad]),
    ) {
        if !parts || !self.paint_parts(layout, placement, &frame, &place) {
            let Self { quads, under, blurs, .. } = self;
            quads.clear();
            under.clear();
            blurs.clear();
            paint_line(quads, under, blurs, layout, placement, &frame);
            place(quads);
            place(under);
            for blur in blurs {
                place(&mut blur.quads);
            }
        }
        self.poses = frame.poses;
    }

    /// Whether what is there now could be painted over.
    fn paint_parts(
        &mut self,
        layout: &LineLayout,
        placement: Placement,
        frame: &Frame<'_>,
        place: impl Fn(&mut [Quad]),
    ) -> bool {
        let Self { stale, fresh: (quads, under, blurs), .. } = self;
        quads.clear();
        under.clear();
        blurs.clear();
        draw_line::<false>(quads, under, blurs, layout, placement, frame, Some(stale));
        // Every slot with ink is one quad, in order, but for the pill, which goes under them.
        let owners = || {
            let inked = layout.slots.iter().filter(|slot| slot.placement.crop.is_none_or(|bounds| bounds.w != 0.));
            inked.map(|slot| slot.owner).filter(|owner| *owner != Owner::Pill)
        };
        let moved = |owner: Owner| matches!(owner, Owner::Part(part) if stale[part]);
        if owners().count() != self.quads.len() || owners().filter(|owner| moved(*owner)).count() != quads.len() {
            return false;
        }
        place(quads);
        let mut fresh = quads.iter();
        for (quad, owner) in self.quads.iter_mut().zip(owners()) {
            if moved(owner) {
                *quad = *fresh.next().unwrap();
            }
        }
        self.blurs.retain(|blur| !blur.part.is_some_and(|part| stale[part]));
        for mut blur in blurs.drain(..) {
            place(&mut blur.quads);
            let at = self.blurs.partition_point(|other| other.part <= blur.part);
            self.blurs.insert(at, blur);
        }
        true
    }
}
