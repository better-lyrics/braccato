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
    pub slots: Vec<(Paint, Pose)>,
}

impl Frame<'_> {
    pub(super) fn effects(&self, layout: &LineLayout) -> Box<Effects> {
        let tracks = &self.theme.animations;
        let mut line = Paint::default();
        let m = self.moment;
        let clock = Clock {
            weight: self.weight,
            gains: &[],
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
            if m.sync != SyncType::None {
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
                    if let Some(index) = slot.glyph.letter {
                        local.index = index as usize;
                        let group = layout.groups.get(part.group).copied().unwrap_or(slot.rect);
                        local.inputs.letter =
                            letter_inputs(self.theme, &local.inputs, &slot.glyph, &layout.parts[i], group);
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

pub(super) fn hover(frame: &Frame<'_>, layout: &LineLayout, placement: &Placement) -> Option<Paint> {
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
        gains: &layout.gains,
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
        blurs.push(Blur { sigma: self.number(ShadowBlur, 0.).clamp(0., 128.) * 0.5, quads: vec![shadow] });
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
    for ((slot, (paint, _)), base) in layout.slots.iter_mut().zip(&effects.slots).zip(&state.original) {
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
