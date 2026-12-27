//! When a line being sung moves.
//!
//! Its layout, its timing and the theme fix the span of lyric time each animation on the line runs
//! over. Between those spans the line looks the same at any time, so what it drew last can stand,
//! and the frame that has to move it again is known in advance.

use super::*;

/// Taken past the end of every span, for an animation that still shows its last value there and for
/// the clocks rounding it differently.
const SETTLE_S: f32 = 0.002;
/// An animation handed over to the next one eases on the wall clock, which playback can outrun.
const FASTEST: f32 = 4.;

/// The span of lyric time between two motions, over all of which what moves in them stands still.
#[cfg(any(target_arch = "wasm32", test))]
pub(crate) type Gap = (f32, f32);

/// When a line moves, and when each of its timed parts does. `None` for a line that can move at any
/// time, as one animated by a formula over the playback time does.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Schedule(Option<Motions>);

#[derive(Clone, Debug, PartialEq)]
struct Motions {
    /// What moves all of the line.
    line: Spans,
    parts: Vec<Spans>,
    /// Whether a part can be painted without the rest: it moves nothing but its own letters.
    apart: bool,
}

#[cfg(any(target_arch = "wasm32", test))]
impl Schedule {
    /// Where `lyric` is among the motions of the line as a whole, `None` in one.
    pub fn line_gap(&self, lyric: f32) -> Option<Gap> {
        self.0.as_ref()?.line.gap(lyric)
    }

    /// And among those of each of its parts.
    pub fn part_gaps(&self, lyric: f32) -> impl Iterator<Item = Option<Gap>> + '_ {
        self.0.iter().flat_map(move |motions| motions.parts.iter().map(move |spans| spans.gap(lyric)))
    }

    pub fn apart(&self) -> bool {
        self.0.as_ref().is_some_and(|motions| motions.apart)
    }
}

/// Spans of lyric seconds, apart and in order.
#[derive(Clone, Debug, Default, PartialEq)]
struct Spans(Vec<(f32, f32)>);

impl Spans {
    /// `None` with a time that is not a number.
    fn new(mut spans: Vec<(f32, f32)>) -> Option<Self> {
        if spans.iter().any(|&(from, until)| from.is_nan() || until.is_nan()) {
            return None;
        }
        spans.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
        spans.dedup_by(|next, last| {
            let joined = next.0 <= last.1;
            if joined {
                last.1 = last.1.max(next.1);
            }
            joined
        });
        Some(Self(spans))
    }

    #[cfg(any(target_arch = "wasm32", test))]
    fn gap(&self, lyric: f32) -> Option<Gap> {
        let spans = &self.0;
        let next = spans.partition_point(|&(_, until)| until <= lyric);
        let from = if next == 0 { f32::NEG_INFINITY } else { spans[next - 1].1 };
        let until = spans.get(next).map_or(f32::INFINITY, |&(from, _)| from);
        (lyric < until).then_some((from, until))
    }
}

/// The gap a line at rest is in, which shows only whether the song has reached it and whether it is
/// over.
#[cfg(target_arch = "wasm32")]
pub(crate) fn resting_gap(line: &Line, lyric: f32) -> Gap {
    let (start, end) = (line.start_s, line.end_s());
    if lyric < start {
        (f32::NEG_INFINITY, start)
    } else if lyric < end {
        (start, end)
    } else {
        (end, f32::INFINITY)
    }
}

/// `Schedule` of a line painted live from `layout`.
pub(crate) fn schedule(line: &Line, layout: &LineLayout, theme: &Theme) -> Schedule {
    Schedule(motions(line, layout, theme))
}

fn motions(line: &Line, layout: &LineLayout, theme: &Theme) -> Option<Motions> {
    let tracks = &theme.animations;
    let text = &theme.typography;
    // The ring turns from before its line starts, and what these animate can follow anything.
    if (line.instrumental || line.blank) && theme.instrumental_icon == crate::theme::InstrumentalIcon::Ring
        || tracks.paint
        || !tracks.rows.is_empty()
        || tracks.follow_distance()
        || !theme.numeric.line.is_empty()
        || !theme.numeric.part.iter().all(|field| field.fixed())
        || theme.numeric.pulse.live()
        || line.parts.len() != layout.parts.len()
        || !line.duration_s.is_finite()
    {
        return None;
    }
    let span = |start: f32, from: f32, until: f32| (until >= from).then_some((start + from, start + until + SETTLE_S));
    let mut spans = Vec::with_capacity(8);
    let mut push = |start, from, until| spans.extend(span(start, from, until));
    let (start, end) = (line.start_s, line.end_s());
    if line.instrumental || line.blank {
        // Its icon keeps moving until it is over, from before the start where the theme leads it in.
        let lead = if theme.animate_instrumental { 0. } else { -2. };
        push(start, theme.icon_enter_delay.min(theme.pulse_delay).min(lead), f32::INFINITY);
    }
    // The words take other colours as the line starts and as it ends.
    push(start, 0., 0.);
    push(end, 0., 0.);
    push(start, 0., theme.scale_duration_s.max(0.001));
    if !theme.reduced_motion && !(text.active_shadows.is_empty() && text.hot_shadows.is_empty()) {
        push(start, 0., theme.shadow_duration);
    }
    let words = line.groups.len() as u32;
    let mut inputs = Inputs { line_ms: line.duration_s * 1000., words, ..Default::default() };
    if !tracks.line.is_empty() {
        let (from, until) = tracks.line.span(&inputs, line.duration_s, 0)?;
        push(start, from, until);
    }
    let whole = Spans::new(spans)?;
    let mut parts = vec![Vec::new(); line.parts.len()];
    let pulses = theme.pulse.weight != 0. || theme.pulse.width != 0. || !theme.numeric.pulse.fields.is_empty();
    let default = theme.highlight();
    let layered = [&tracks.word, &tracks.syllable].into_iter().any(crate::animation::Clips::controls_motion);
    for (index, (part, style)) in line.parts.iter().zip(&layout.parts).enumerate() {
        let shared = theme;
        let (theme, highlight) = layout.part_theme(index).unwrap_or((theme, &default));
        let group = &line.groups[part.group];
        let mut push = |start, from, until| parts[index].extend(span(start, from, until));
        let d = part.duration_s;
        if !d.is_finite() || d < 0. || !part.start_s.is_finite() {
            return None;
        }
        let (word, word_d) = part_durations(line, index, &mut inputs);
        let start = part.start_s;
        let run = if d > 0. { d } else { line.duration_s };
        push(start, 0., if swept(part) { sweep_span(theme, highlight, d) } else { theme.fade_in_s });
        if style.past_opacity != highlight.active_opacity {
            push(start, 0., d + theme.fade_out_s);
        }
        if style.rest != Motion::IDENTITY {
            push(start, 0., rise_span(part, highlight));
        }
        if theme.animate_glow && style.glow[3] > 0. {
            push(start, 0., glow_span(part, highlight));
        }
        if theme.animate_wobble && !group.long {
            push(start, 0., wobble_span(d, highlight));
            push(word, 0., wobble_span(word_d, highlight));
        }
        if layered && shared.animate_wobble && !group.long {
            push(start, 0., wobble_span(d, &default));
            push(word, 0., wobble_span(word_d, &default));
        }
        if part.expression.is_some() {
            push(start, 0., run);
        }
        if !tracks.word.is_empty() {
            let run = if word_d > 0. { word_d } else { line.duration_s };
            let (from, until) = tracks.word.span(&inputs, run, part.group)?;
            // One that goes by the syllable's clock starts again with each.
            push(word, from, until);
            push(start, from, until);
        }
        if !tracks.syllable.is_empty() {
            let (from, until) = tracks.syllable.span(&inputs, run, index - group.parts[0])?;
            push(start, from, until);
        }
        if pulses && layout.flow.is_empty() {
            push(word, 0., word_d + theme.pulse.hold_s + theme.pulse.settle_s);
        }
        if let Some(timings) = layout.timings.get(style.timing_base..style.timing_base + style.letters as usize) {
            for (from, until) in timings.iter().filter_map(|timing| timing.span()) {
                push(start, from, until + tracks.letter.handover_s());
            }
        }
    }
    if pulses {
        for cell in &layout.flow {
            let (part, (from, until)) = cell.pulse_span(line, theme);
            parts[part].extend(span(0., from, until));
        }
    }
    if layout.timings.is_empty() && !tracks.letter.is_empty() {
        for slot in &layout.slots {
            let (Owner::Part(i), Some(letter)) = (slot.owner, slot.glyph.letter) else { continue };
            let part = &line.parts[i];
            part_durations(line, i, &mut inputs);
            let group = layout.groups.get(part.group).copied().unwrap_or(slot.rect);
            inputs.letter = letter_inputs(&default, &inputs, &slot.glyph, &layout.parts[i], group);
            let run = if part.duration_s > 0. { part.duration_s } else { line.duration_s };
            let (from, until) = tracks.letter.span(&inputs, run, letter as usize)?;
            parts[i].extend(span(part.start_s, from, until));
        }
    }
    let owners = layout.slots.iter().filter_map(|slot| match slot.owner {
        Owner::Part(part) => Some(part),
        _ => None,
    });
    let apart = layout.flow.is_empty()
        && layout.stages != crate::weights::Stages::Exact
        && !(line.instrumental || line.blank)
        // These can widen a part, which moves the ones around it.
        && tracks.word.is_empty()
        && tracks.syllable.is_empty()
        && theme.pulse.width == 0.
        && line.parts.iter().all(|part| part.expression.is_none())
        // All of the line's letters share the blur of one shadow.
        && text.shadows.is_empty()
        && text.active_shadows.is_empty()
        && text.hot_shadows.is_empty()
        && owners.is_sorted();
    Some(Motions { line: whole, parts: parts.into_iter().map(Spans::new).collect::<Option<_>>()?, apart })
}

/// How long a sweep moves for, its trail with it.
fn sweep_span(theme: &Theme, highlight: &Highlight, d: f32) -> f32 {
    let end = ((highlight.swipe_duration_ratio - highlight.swipe_lead_ratio) * d).max(0.);
    if theme.edge_color.is_some() {
        end + 12. * theme.edge_half_life_s
    } else {
        end
    }
}

/// The wall-clock seconds of a handover, in lyric time at any playback rate.
pub(crate) fn handover_s(duration_ms: f64) -> f32 {
    duration_ms as f32 * 0.001 * FASTEST
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::native::Typesetter;
    use crate::model::{Lyric, LyricPart};
    use crate::program::ThemeProgram;

    #[test]
    fn a_line_stands_between_its_spans_and_not_across_one() {
        let spans = Spans::new(vec![(6., 7.), (1., 2.), (1.5, 3.), (5., 5.)]).unwrap();
        assert_eq!(spans.0, [(1., 3.), (5., 5.), (6., 7.)]);
        let (start, end) = (f32::NEG_INFINITY, f32::INFINITY);
        assert_eq!(spans.gap(0.5), Some((start, 1.)));
        assert_eq!(spans.gap(1.), None);
        assert_eq!(spans.gap(3.), Some((3., 5.)));
        // A change that takes no time still has to be painted.
        assert_eq!(spans.gap(5.), Some((5., 6.)));
        assert_eq!(spans.gap(9.), Some((7., end)));
        assert_eq!(Spans::default().gap(0.), Some((start, end)));
        assert_eq!(Spans::new(vec![(0., f32::NAN)]), None);
        assert_eq!(Schedule(None).line_gap(0.), None);
    }

    #[test]
    fn a_word_moved_later_is_timed_as_one_measured_there() {
        let mut source = ThemeProgram::default();
        for (name, value) in
            [("animate-word-wobble", "1"), ("wobble-duration", "formula(value number word.duration 2 mul)")]
        {
            source.values.insert(format!("--blyrics-{name}"), value.into());
        }
        let theme = source.theme(10.);
        let part = |words: &str, start_time_ms| LyricPart {
            words: words.into(),
            start_time_ms,
            duration_ms: 400.,
            ..Default::default()
        };
        let lyric = Lyric {
            words: "over it".into(),
            duration_ms: 14000.,
            parts: Some(vec![part("ov", 1000.), part("er ", 1300.), part("it", 6000.)]),
            ..Default::default()
        };
        let mut song = crate::song::build_song(&[lyric], &[], &Default::default(), &theme.settings, Default::default());
        let mut engine = Typesetter::bundled();
        let measure = |engine: &mut Typesetter, song: &crate::song::Song| {
            engine.measure(640., false, song, &theme).unwrap();
            engine.take_line(0, &song.lines[0], &theme).unwrap()
        };
        let mut moved = measure(&mut engine, &song);
        let before = moved.schedule.clone();
        song.lines[0].parts[1].start_s = 1.9;
        moved.retime(&song.lines[0], &theme);
        let fresh = measure(&mut engine, &song);
        assert_ne!(moved.schedule, before);
        assert_eq!(moved.schedule, fresh.schedule);
        let wobbles =
            |layout: &LineLayout| layout.effects.iter().map(|(_, highlight)| highlight.wobble_s).collect::<Vec<_>>();
        assert_eq!(wobbles(&moved), wobbles(&fresh));
    }

    /// Paints a line all through its life, dimmed now and then, and after seeks into and out of its
    /// motions, and checks that leaving what the schedule lets stand, and working out only the parts it
    /// says have moved, gives the very same quads as painting it all. Returns how many frames stood, and
    /// how many were painted in parts.
    fn holds(values: &[(&str, &str)], frames: &str, synced: bool) -> (usize, usize) {
        holds_with(values, frames, synced, |_| {})
    }

    fn holds_with(
        values: &[(&str, &str)],
        frames: &str,
        synced: bool,
        prepare: impl FnOnce(&mut LineLayout),
    ) -> (usize, usize) {
        let mut source = ThemeProgram::from_stylesheet(frames);
        for (name, value) in values {
            source.values.insert(format!("--blyrics-{name}"), (*value).into());
        }
        let theme = source.theme(10.);
        let part = |words: &str, start_time_ms, duration_ms| LyricPart {
            words: words.into(),
            start_time_ms,
            duration_ms,
            ..Default::default()
        };
        let parts = vec![
            part("Held ", 2000., 1800.),
            part("then ", 3800., 200.),
            part("ov", 9000., 0.),
            part("er ", 9300., 400.),
            // Joined letters, which pulse together.
            part("\u{633}\u{644}\u{627}\u{645}", 12000., 150.),
        ];
        let lyric = Lyric {
            words: "Held then over \u{633}\u{644}\u{627}\u{645}".into(),
            start_time_ms: 2000.,
            duration_ms: 14000.,
            parts: (!synced).then_some(parts),
            ..Default::default()
        };
        let song = crate::song::build_song(&[lyric], &[], &Default::default(), &theme.settings, Default::default());
        let line = &song.lines[0];
        let mut engine = Typesetter::bundled();
        engine.measure(640., false, &song, &theme).unwrap();
        let mut layout = engine.take_line(0, line, &theme).unwrap();
        prepare(&mut layout);
        // With its own memory of which animation had each letter last.
        let afresh = layout.clone();
        let (mut painted, mut at) = (Painted::default(), None);
        let (mut kept, mut apart) = (0, 0);
        let seeks = [(2.9, 20), (6.5, 60), (9.35, 10), (5., 60), (12.1, 5), (8., 60), (2.1, 30), (11., 30)];
        let sought = seeks.iter().flat_map(|&(from, ticks)| (0..ticks).map(move |tick| from + tick as f32 * 0.01));
        for (tick, lyric) in (0..1700).map(|tick| tick as f32 * 0.01).chain(sought).enumerate() {
            let moment = Moment {
                empty_elapsed: None,
                frame: crate::formula::FrameInputs { time: lyric, rate: 1., viewport: (640., 480.), velocity: 0. },
                distance: 0.,
                lyric,
                now_ms: 1e5 + tick as f64 * 10.,
                sync: song.sync,
                ring_motion: 0.,
            };
            let dimmed = if tick / 32 % 8 == 7 { (tick % 32) as f32 * 0.02 } else { 0. };
            let placement = Placement { opacity: 1. - dimmed, ..super::super::tests::placement(1., 1.) };
            let mut fresh = Painted::default();
            let frame = Frame::new(line, &afresh, Phase::Live, moment, &theme);
            fresh.paint(&afresh, placement, frame, false, |_| {});
            let mut gap = layout.schedule.line_gap(lyric);
            let (stale, until) = if gap.is_some() { painted.look(&layout.schedule, lyric) } else { (true, None) };
            // As the renderer does.
            let posed = gap.is_some_and(|gap| at.is_some_and(|(last, _)| last == gap));
            let fits = posed && at.is_some_and(|(_, last)| last == placement);
            if !fits || stale {
                let parts = fits && layout.schedule.apart();
                apart += usize::from(parts);
                let frame = painted.frame(posed, line, &layout, Phase::Live, moment, &theme);
                painted.paint(&layout, placement, frame, parts, |_| {});
                if gap.is_some() && painted.handing_over(!fits, line, &layout, moment.now_ms).1 {
                    gap = None;
                }
            } else {
                assert!(until.is_some());
                kept += 1;
            }
            at = gap.map(|gap| (gap, placement));
            assert!(same(&fresh, &painted), "{values:?} moved in {gap:?}, by {lyric}");
        }
        (kept, apart)
    }

    fn same(a: &Painted, b: &Painted) -> bool {
        fn bytes(quads: &[Quad]) -> &[u8] {
            bytemuck::cast_slice(quads)
        }
        bytes(&a.quads) == bytes(&b.quads)
            && bytes(&a.under) == bytes(&b.under)
            && a.blurs.len() == b.blurs.len()
            && a.blurs
                .iter()
                .zip(&b.blurs)
                .all(|(a, b)| a.part == b.part && a.sigma == b.sigma && bytes(&a.quads) == bytes(&b.quads))
    }

    #[test]
    fn what_a_schedule_lets_stand_is_what_would_be_painted() {
        let lift = "@keyframes lift { from { transform: translateY(0) } 40% { transform: translateY(-0.2em) } to { transform: scale(1.1) } }";
        let off = [("animate-word-wobble", "0"), ("animate-highlight-glow", "0")];
        let cases: [&[(&str, &str)]; 16] = [
            &[],
            &[("animate-word-wobble", "1"), ("animate-highlight-glow", "1"), ("glow-color", "red")],
            &[(
                "letter-animation",
                "lift formula(animation-timeline number syllable.elapsed highlight.start 125 sub sub 900 div)",
            )],
            &[
                ("letter-animation", "lift 700ms ease 100ms"),
                ("letter-layers", "transform"),
                ("letter-handoff", "80ms"),
            ],
            &[
                ("syllable-animation", "formula(translate-y em 0.1 syllable.progress mul)"),
                ("word-animation", "lift 2s"),
            ],
            &[("line-animation", "lift 3s"), ("edge-color", "red"), ("edge-trail-half-life", "200ms")],
            &[off[0], off[1], ("line-animation", "lift formula(duration number line.words 700 mul)")],
            &[("word-pulse-weight", "300"), ("word-pulse-width", "0.1"), ("word-pulse-scope", "letter")],
            &[("word-pulse-weight", "300"), ("word-pulse-width", "0.1"), ("word-past-opacity", "0.4")],
            &[
                ("word-rest-transform", "translateY(0.2em)"),
                ("scale", "0.9"),
                ("line-active-shadow", "1px 1px 4px red"),
            ],
            &[off[0], off[1], ("swipe-duration-ratio", "formula(value number 0)")],
            &[
                off[0],
                off[1],
                ("word-pulse-weight", "300"),
                ("word-pulse-scope", "letter"),
                ("word-pulse-attack", "400ms"),
                ("word-pulse-settle", "600ms"),
            ],
            &[off[0], off[1], ("word-animation", "lift formula(animation-timeline number syllable.elapsed 900 div)")],
            &[
                off[0],
                off[1],
                ("letter-animation", "lift formula(animation-timeline number highlight.progress)"),
                ("letter-layers", "transform"),
                ("swipe-duration-ratio", "formula(value number 1)"),
            ],
            &[
                off[0],
                off[1],
                ("word-active-opacity", "formula(value number 1 word.index 0.1 mul sub)"),
                ("lyric-highlight-fade-out-duration", "2s"),
            ],
            &[
                ("word-animation", "lift 2s"),
                ("word-layers", "transform"),
                ("wobble-duration", "formula(value number word.duration)"),
            ],
        ];
        let mut partly = 0;
        for case in cases {
            for synced in [false, true] {
                // From 2 s to 16 s, the words move for a second or two at a time.
                let (kept, apart) = holds(case, lift, synced);
                assert!(kept > 250, "{case:?} stood for only {kept} frames");
                partly += usize::from(apart > 100);
            }
        }
        assert!(partly >= 4, "only {partly} cases were painted in parts");
    }

    #[test]
    fn a_partial_paint_keeps_cropped_and_blurred_letters_in_order() {
        // While a letter is blurred its quad lives in a blur layer, so a partial
        // replacement must fall back to the whole line when the count changes.
        let frames = "@keyframes veil { from { blur: 2px; glow-radius: +4px } to { blur: 0px; glow-radius: +0px } }";
        let values = [("letter-animation", "veil 600ms"), ("glow-color", "red")];
        let (_, apart) = holds_with(&values, frames, false, |layout| {
            let slot = &mut layout.slots[1];
            slot.placement.crop = Some(Rect { w: 0., ..slot.rect });
        });
        assert!(apart > 100);
    }

    #[test]
    fn a_line_that_follows_the_playback_time_never_stands() {
        let lift = "@keyframes lift { to { transform: translateY(-1em) } }";
        assert_eq!(
            holds(&[("letter-animation", "lift formula(animation-timeline number time sin)")], lift, false).0,
            0
        );
        assert_eq!(
            holds(&[("line-animation", "lift formula(duration number 500 playback.rate mul)")], lift, false).0,
            0
        );
        assert_eq!(holds(&[("scale", "formula(value number 1 line.progress 0.1 mul sub)")], "", false).0, 0);
    }
}
