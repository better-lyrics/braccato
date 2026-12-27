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

    /// Finds the animations still being handed over to the next at `now_ms`, which goes by the wall
    /// clock: one that starts where the song leaves the line at rest, as after a seek, is in no span of
    /// its schedule. The parts at rest it moves are painted again until it is over. Returns whether there
    /// are any, and whether the line as a whole is, after painting `all` of it or what was stale.
    #[cfg(any(target_arch = "wasm32", test))]
    pub fn handing_over(&mut self, all: bool, line: &Line, layout: &LineLayout, now_ms: f64) -> (bool, bool) {
        let Self { gaps, stale, .. } = self;
        let (mut some, mut whole) = (false, false);
        if all || gaps.iter().zip(&*stale).any(|(gap, stale)| gap.is_some() && *stale) {
            layout.history.running(now_ms, |(kind, index, _)| {
                whole |= kind == 0;
                for (part, gap) in gaps.iter_mut().enumerate() {
                    let moved = if kind == 1 { line.parts[part].group } else { part };
                    if kind != 0 && moved == index && gap.is_some() {
                        *gap = None;
                        some = true;
                    }
                }
            });
        }
        (some || whole, whole)
    }

    /// The line at `moment`. With `kept`, the last poses hold but for the parts `look` found to be stale.
    pub fn frame<'a>(
        &mut self,
        kept: bool,
        line: &'a Line,
        layout: &LineLayout,
        phase: Phase,
        moment: Moment,
        theme: &'a Theme,
    ) -> Frame<'a> {
        let stale = kept.then_some(&self.stale[..]).filter(|stale| stale.len() == line.parts.len());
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
            let Self { quads, under, blurs, fresh: (_, _, previous), .. } = self;
            quads.clear();
            under.clear();
            std::mem::swap(previous, blurs);
            blurs.clear();
            let repaint = Repaint { parts: None, previous };
            if frame.effects.is_some() {
                draw_line::<true>(quads, under, blurs, layout, placement, &frame, repaint);
            } else {
                draw_line::<false>(quads, under, blurs, layout, placement, &frame, repaint);
            }
            previous.clear();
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
        let repaint = Repaint { parts: Some(stale), previous: &mut self.blurs };
        draw_line::<false>(quads, under, blurs, layout, placement, frame, repaint);
        // Every slot with ink is one quad, in order, but for the pill, which goes under them.
        let mut owners = layout
            .slots
            .iter()
            .filter(|slot| slot.owner != Owner::Pill && slot.placement.crop.is_none_or(|bounds| bounds.w != 0.));
        place(quads);
        let mut fresh = quads.iter();
        // A changed quad count falls back to painting the whole line, replacing any writes here.
        for quad in &mut self.quads {
            let Some(slot) = owners.next() else { return false };
            if matches!(slot.owner, Owner::Part(part) if stale[part]) {
                let Some(new) = fresh.next() else { return false };
                *quad = *new;
            }
        }
        if owners.next().is_some() || fresh.next().is_some() {
            return false;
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
