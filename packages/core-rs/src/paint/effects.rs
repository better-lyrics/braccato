use super::*;
use crate::animation::{Paint, Property::*};

#[derive(Clone, Debug, Default)]
pub(crate) struct PaintState {
    original: Vec<Vec<i16>>,
    blends: std::cell::RefCell<std::collections::HashMap<usize, crate::animation::PaintBlend>>,
}
impl PaintState {
    fn resolve(&self, id: usize, ink: &mut Paint, now: f64) {
        if ink.needs_blend() {
            self.blends.borrow_mut().entry(id).or_default().resolve(ink, now)
        }
    }
}

#[derive(Default)]
pub(super) struct Effects {
    pub line: Paint,
    slots: Vec<(Paint, Pose)>,
}

impl Effects {
    /// Empty slots mean all glyphs share the line's paint and have no row pose.
    pub(super) fn slot(&self, index: usize) -> (&Paint, Pose) {
        if self.slots.is_empty() {
            (&self.line, Pose::REST)
        } else {
            let (paint, pose) = &self.slots[index];
            (paint, *pose)
        }
    }
}

impl Frame<'_> {
    pub(super) fn effects(&self, layout: &LineLayout) -> Box<Effects> {
        let tracks = &self.theme.animations;
        let mut line = Paint::default();
        let m = self.moment;
        let clock = Clock {
            weight: self.weight,
            elapsed: m.lyric - self.line.start_s,
            duration: self.line.duration_s,
            index: 0,
            expression: None,
            inputs: Inputs::for_line(self.line, m.lyric, m.distance, true, m.frame),
        };
        let focus = Clock { elapsed: 0., ..clock };
        let bounds = Some(Rect { x: 0., y: 0., w: layout.geometry.width, h: layout.geometry.height });
        line.apply_at(&tracks.focus, focus, bounds);
        if m.distance != 0. {
            line.apply_at(if m.distance < 0. { &tracks.before } else { &tracks.after }, focus, bounds)
        }
        line.apply_at(&tracks.line, clock, bounds);
        // A hover plate is painted separately. When only the line has paint, every
        // slot can borrow it, unless each slot has its own handover in progress.
        let letters = tracks.letter.paints();
        let parts = m.sync != SyncType::None && (letters || tracks.word.paints() || tracks.syllable.paints());
        if !parts && !line.needs_blend() && tracks.rows.iter().all(|(target, _)| target == "line-hover") {
            return Box::new(Effects { line, slots: Vec::new() });
        }
        let mut slots = Vec::with_capacity(layout.slots.len());
        for slot in &layout.slots {
            let mut ink = line.clone();
            let mut pose = Pose::REST;
            let target = match slot.owner {
                Owner::Part(i) => match self.line.groups[self.line.parts[i].group].kind {
                    RowKind::Background(_) => "backing",
                    RowKind::Romanization => "romanization",
                    RowKind::Main => "",
                },
                Owner::Translation => "translation",
                Owner::Romanization | Owner::Pill => "romanization",
                Owner::Credits => "credits",
                Owner::Icon | Owner::Note => "instrumental",
            };
            if let Some((_, clips)) = tracks.rows.iter().find(|(name, _)| name == target) {
                ink.apply(clips, clock);
                pose = clips.resolve(clock, &layout.history, (4, slots.len(), 0), m.now_ms, Pose::REST);
            }
            if parts {
                if let Owner::Part(i) = slot.owner {
                    let part = &self.line.parts[i];
                    let mut local = part_clock(self.line, i, self.theme, m, self.weight);
                    ink.apply_at(
                        &tracks.word,
                        Clock {
                            elapsed: local.inputs.word_elapsed * 0.001,
                            duration: local.inputs.word_ms * 0.001,
                            index: part.group,
                            ..local
                        },
                        layout.groups.get(part.group).copied(),
                    );
                    ink.apply_at(&tracks.syllable, local, layout.parts[i].bounds);
                    if let Some(index) = slot.glyph.letter.filter(|_| letters) {
                        local.index = index as usize;
                        let group = layout.groups.get(part.group).copied().unwrap_or(slot.rect);
                        local.inputs.letter =
                            letter_inputs(&self.highlight, &local.inputs, &slot.glyph, &layout.parts[i], group);
                        ink.apply(&tracks.letter, local);
                    }
                }
            }
            if let Some(state) = &layout.paint_state {
                state.resolve(slots.len(), &mut ink, m.now_ms)
            }
            slots.push((ink, pose));
        }
        if let Some(state) = &layout.paint_state {
            state.resolve(slots.len(), &mut line, m.now_ms)
        }
        Box::new(Effects { line, slots })
    }
}

pub(super) fn hover(frame: &Frame<'_>, placement: &Placement) -> Option<Paint> {
    if placement.hovered <= 0. {
        return None;
    }
    let (_, clips) = frame.theme.animations.rows.iter().find(|(k, _)| k == "line-hover")?;
    let mut ink = Paint::default();
    let m = frame.moment;
    let mut inputs = Inputs::for_line(frame.line, m.lyric, m.distance, true, m.frame);
    inputs.line = placement.plate_progress;
    let clock = Clock {
        weight: frame.weight,
        elapsed: placement.plate_progress,
        duration: 1.,
        index: 0,
        expression: None,
        inputs,
    };
    ink.apply(clips, clock);
    Some(ink)
}

impl Paint {
    pub(super) fn transform(&self, q: &mut Quad, affine: Affine, placement: &Placement) {
        let angle = self.number(Rotate, 0.).rem_euclid(360.);
        let skew_x = self.number(SkewX, 0.).clamp(-80., 80.);
        let skew_y = self.number(SkewY, 0.).clamp(-80., 80.);
        if angle == 0. && skew_x == 0. && skew_y == 0. {
            return;
        }
        let r = (angle * 1024. / 360.).round() as u32 % 1024;
        let sx = (skew_x * 0.75).round() as i32;
        let sy = (skew_y * 0.75).round() as i32;
        let (sin, cos) = (r as f32 * std::f32::consts::TAU / 1024.).sin_cos();
        let bounds = self.pivot.map_or(q.rect, |r| to_canvas(affine.rect(r), placement));
        let x = bounds[0] + self.number(OriginX, 0.5) * bounds[2] - q.rect[0] - q.rect[2] * 0.5;
        let y = bounds[1] + self.number(OriginY, 0.5) * bounds[3] - q.rect[1] - q.rect[3] * 0.5;
        let u = x + (sx as f32 / 0.75).to_radians().tan() * y;
        let v = y + (sy as f32 / 0.75).to_radians().tan() * x;
        q.rect[0] += x - cos * u + sin * v;
        q.rect[1] += y - sin * u - cos * v;
        q.ramp[3] = -((r | ((sx + 64) as u32) << 10 | ((sy + 64) as u32) << 17) as f32);
    }

    pub(super) fn shadow(&self, q: Quad, opacity: f32, blurs: &mut Vec<Blur>) {
        let Some(color) = self.color(ShadowColor) else { return };
        let mut shadow = q;
        shadow.rect[0] += self.number(ShadowX, 0.);
        shadow.rect[1] += self.number(ShadowY, 0.);
        shadow.unlit = premultiply(color, opacity);
        shadow.lit = shadow.unlit;
        blurs.push(Blur { sigma: self.number(ShadowBlur, 0.).clamp(0., 128.) * 0.5, quads: vec![shadow], part: None });
    }
}

pub(super) fn axes(layout: &mut LineLayout, effects: &Effects) -> bool {
    let Some(state) = layout.paint_state.as_mut() else { return false };
    if state.original.is_empty() {
        state.original = layout
            .slots
            .iter()
            .map(|slot| match &slot.ink {
                Ink::Native(shape, ..) => shape.coords.clone(),
                _ => Vec::new(),
            })
            .collect();
    }
    let mut dirty = false;
    for (index, (slot, base)) in layout.slots.iter_mut().zip(&state.original).enumerate() {
        let (paint, _) = effects.slot(index);
        let Ink::Native(shape, ..) = &mut slot.ink else { continue };
        let mut next = base.clone();
        let Some(font) = swash::FontRef::from_index(shape.font.data.as_ref(), shape.font.index as usize) else {
            continue;
        };
        for (tag, value) in paint.axes().take(4) {
            let Some(axis) = font.variations().find(|a| a.tag() == swash::tag_from_bytes(&tag)) else {
                #[cfg(target_arch = "wasm32")]
                warn_missing(tag, shape.font.data.id());
                continue;
            };
            let range = axis.max_value() - axis.min_value();
            if range <= 0. {
                continue;
            }
            let stage = ((value - axis.min_value()) / range).clamp(0., 1.);
            let coord = axis.normalize(axis.min_value() + range * (stage * 16.).round() / 16.);
            if next.len() <= axis.index() {
                next.resize(axis.index() + 1, 0)
            }
            next[axis.index()] = coord;
        }
        if shape.coords != next {
            shape.coords = next;
            slot.placement.mask_weight = f32::NAN;
            slot.placement.mask_coord = None;
            dirty = true;
        }
    }
    dirty
}

#[cfg(target_arch = "wasm32")]
fn warn_missing(tag: [u8; 4], font: u64) {
    thread_local! {static MISSING:std::cell::RefCell<std::collections::BTreeSet<(u64,[u8;4])>>=Default::default();}
    MISSING.with_borrow_mut(|seen| {
        if seen.len() < 256 && seen.insert((font, tag)) {
            web_sys::console::warn_1(&format!("[braccato] Font has no {} axis", String::from_utf8_lossy(&tag)).into());
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{layout::native::Typesetter, model::Lyric, program::ThemeProgram};

    #[test]
    fn line_paint_is_shared_unless_a_part_changes_it_or_needs_a_handover() {
        let lyric = Lyric { words: "alpha beta".into(), duration_ms: 5000., ..Default::default() };
        let song = crate::song::build_song(&[lyric], &[], &Default::default(), &Default::default(), Default::default());
        let line = &song.lines[0];
        let moment = Moment {
            lyric: 0.3,
            now_ms: 300.,
            distance: 0.,
            empty_elapsed: None,
            frame: Default::default(),
            sync: SyncType::Richsync,
            ring_motion: 0.,
        };
        let mut source = ThemeProgram::from_stylesheet(
            "@keyframes turn { from, to { --paint-rotate: 10 } } @keyframes add { from, to { --paint-rotate: +5 } }",
        );
        source.values.insert("--blyrics-line-animation".into(), "turn 1s".into());
        let mut engine = Typesetter::bundled();
        let mut sample = |source: &ThemeProgram, shared, angle| {
            let theme = source.theme(10.);
            engine.measure(640., false, &song, &theme).unwrap();
            let layout = engine.take_line(0, line, &theme).unwrap();
            let effects = Frame::new(line, &layout, Phase::Live, moment, &theme).effects.unwrap();
            assert_eq!(effects.slots.is_empty(), shared);
            let index = layout.slots.iter().position(|s| matches!(s.owner, Owner::Part(_))).unwrap();
            assert_eq!(effects.slot(index).0.get(Rotate), Some(angle));
        };
        sample(&source, true, 10.);
        source.values.insert("--blyrics-line-layers".into(), "transform".into());
        sample(&source, false, 10.);
        source.values.remove("--blyrics-line-layers");
        source.values.insert("--blyrics-word-animation".into(), "add 1s".into());
        sample(&source, false, 15.);
    }
}
