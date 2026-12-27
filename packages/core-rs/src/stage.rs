//! The stage layout: only what is being sung, bottom-anchored, for subtitles over video.
//!
//! The current line sits on the floor of the stage. A line it overlaps stays visible above it until
//! it ends, and the next line rises from just below the floor when its turn comes.

use crate::easing::Easing;

const LEAD_S: f32 = 0.5;
const HANDOFF_S: f32 = 0.12;
const OVERLAP_S: f32 = 0.15;
/// The gap between stacked lines, in container font sizes.
pub const GAP_EM: f32 = 0.32;
pub const MOVE_MS: f64 = 380.0;
pub const MOVE_EASING: Easing = Easing::Bezier(0.2, 0.0, 0.0, 1.0);
pub const SHOW_MS: f64 = 300.0;
pub const SHOW_DELAY_MS: f64 = 70.0;
pub const HIDE_MS: f64 = 220.0;
/// A line sharpens as it takes the stage and blurs as it leaves.
pub const HANDOFF_BLUR_PX: f32 = 3.0;
/// The room beside a row's text, in container font sizes. A plate behind the row includes it.
pub const ROW_INSET_EM: f32 = 0.25;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Line,
    Instrumental,
    Blank,
    Credits,
}

#[derive(Clone, Copy, Debug)]
pub struct Item {
    pub kind: Kind,
    pub start: f32,
    pub end: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    Gone,
    Previous,
    Current,
    Queued,
}

fn overlaps_previous(items: &[Item], i: usize) -> bool {
    i > 0
        && items[i - 1].kind == Kind::Line
        && items[i].kind != Kind::Blank
        && items[i].start < items[i - 1].end - OVERLAP_S
}

/// When item `i` takes the stage.
fn enter(items: &[Item], i: usize) -> f32 {
    let item = items[i];
    let prev = i.checked_sub(1).map(|p| items[p]);
    match prev {
        Some(p) if item.kind == Kind::Credits && p.kind == Kind::Instrumental => (p.start + p.end) / 2.0,
        Some(p) if p.kind == Kind::Line && !overlaps_previous(items, i) => {
            (item.start - LEAD_S).max(p.end.min(item.start) - HANDOFF_S)
        }
        _ => item.start - LEAD_S,
    }
}

/// Every item's role at lyric time `t` and the interval over which the
/// cast stays the same. A later item can enter before an earlier one.
pub fn roles(items: &[Item], t: f32) -> (Vec<Role>, std::ops::Range<f32>) {
    let mut roles = vec![Role::Queued; items.len()];
    let mut until = f32::INFINITY;
    for current in (0..items.len()).rev() {
        let mut since = enter(items, current);
        if t < since {
            until = until.min(since);
            continue;
        }
        roles[..current].fill(Role::Gone);
        roles[current] = Role::Current;
        if overlaps_previous(items, current) {
            let end = items[current - 1].end;
            if t < end {
                roles[current - 1] = Role::Previous;
                until = until.min(end);
            } else {
                since = since.max(end);
            }
        }
        return (roles, since..until);
    }
    (roles, f32::NEG_INFINITY..until)
}

/// Where each item rests for its role: (y, visible).
pub fn targets(roles: &[Role], heights: &[f32], stage_height: f32, gap: f32, last_y: &[f32]) -> Vec<(f32, bool)> {
    let current = roles.iter().position(|r| *r == Role::Current);
    let current_y = current.map(|c| stage_height - heights[c]).unwrap_or(stage_height);
    roles
        .iter()
        .enumerate()
        .map(|(i, role)| match role {
            Role::Current => (current_y, true),
            Role::Previous => (current_y - gap - heights[i], true),
            Role::Queued => (stage_height - heights[i] + gap, false),
            Role::Gone => (last_y.get(i).copied().unwrap_or(current_y), false),
        })
        .collect()
}

/// A line's motion on the stage: an eased move between rests and a fade.
#[derive(Clone, Copy, Debug)]
pub struct Motion {
    pub from_y: f32,
    pub to_y: f32,
    pub moved_ms: f64,
    pub visible: bool,
    pub from_opacity: f32,
    pub faded_ms: f64,
    credits_fade_s: Option<f32>,
}

impl Motion {
    pub fn at_rest(y: f32, visible: bool) -> Motion {
        Motion {
            from_y: y,
            to_y: y,
            moved_ms: f64::NEG_INFINITY,
            visible,
            from_opacity: if visible { 1.0 } else { 0.0 },
            faded_ms: f64::NEG_INFINITY,
            credits_fade_s: None,
        }
    }

    pub fn y(&self, now_ms: f64) -> f32 {
        let t = ((now_ms - self.moved_ms) / MOVE_MS) as f32;
        self.from_y + (self.to_y - self.from_y) * MOVE_EASING.at(t)
    }

    fn entrance(&self) -> (f64, Easing) {
        if let Some(seconds) = self.credits_fade_s {
            (seconds as f64 * 1000.0, Easing::EASE_IN_OUT)
        } else {
            (SHOW_MS, Easing::EASE_OUT)
        }
    }

    pub fn opacity(&self, now_ms: f64) -> f32 {
        if self.visible {
            let (duration, easing) = self.entrance();
            if duration == 0.0 {
                return 1.0;
            }
            let t = ((now_ms - self.faded_ms - SHOW_DELAY_MS) / duration) as f32;
            self.from_opacity + (1.0 - self.from_opacity) * easing.at(t)
        } else {
            let t = ((now_ms - self.faded_ms) / HIDE_MS) as f32;
            self.from_opacity * (1.0 - Easing::EASE.at(t))
        }
    }

    pub fn moving_until(&self) -> f64 {
        let fade_ms = if self.visible { SHOW_DELAY_MS + self.entrance().0 } else { HIDE_MS };
        (self.moved_ms + MOVE_MS).max(self.faded_ms + fade_ms)
    }

    /// Rests at `y` at once, letting a fade run on.
    pub fn hold(&mut self, y: f32) {
        self.from_y = y;
        self.to_y = y;
        self.moved_ms = f64::NEG_INFINITY;
    }

    /// Heads for a new rest. A line coming into view rises from where it was queued; `instant`
    /// (a seek, reduced motion) skips the motion.
    pub fn retarget(&mut self, y: f32, visible: bool, now_ms: f64, instant: bool, credits_fade_s: Option<f32>) {
        if instant {
            *self = Motion::at_rest(y, visible);
            return;
        }
        if (y - self.to_y).abs() > 0.01 {
            self.from_y = self.y(now_ms);
            self.to_y = y;
            self.moved_ms = now_ms;
        }
        if visible != self.visible {
            self.from_opacity = self.opacity(now_ms);
            self.credits_fade_s = credits_fade_s;
            self.visible = visible;
            self.faded_ms = now_ms;
        }
    }
}

pub(crate) fn metrics(song: &crate::song::Song, measured: &crate::layout::Measured) -> (Vec<Item>, Vec<f32>, f32) {
    let mut items: Vec<Item> = song
        .lines
        .iter()
        .map(|line| Item {
            kind: if line.instrumental {
                Kind::Instrumental
            } else if line.blank {
                Kind::Blank
            } else {
                Kind::Line
            },
            start: line.start_s,
            end: line.end_s(),
        })
        .collect();
    let mut heights: Vec<f32> = measured.lines.iter().map(|l| l.height).collect();
    if let Some(credits) = &measured.credits {
        let last_end = song.lines.iter().map(|l| l.end_s()).fold(0.0, f32::max);
        items.push(Item { kind: Kind::Credits, start: last_end, end: f32::INFINITY });
        heights.push(credits.geometry.height);
    }
    (items, heights, GAP_EM * measured.lines.first().map(|l| l.font_px).unwrap_or(16.))
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) struct Timeline {
    tracks: Vec<Vec<(f32, Motion)>>,
    entrances: Vec<(f32, usize)>,
}

#[cfg(not(target_arch = "wasm32"))]
impl Timeline {
    // Retain only the changes to each line. Seeking samples the same motion
    // curves as continuous playback without replaying preceding frames.
    pub fn new(
        song: &crate::song::Song,
        measured: &crate::layout::Measured,
        height: f32,
        theme: &crate::theme::Theme,
    ) -> Self {
        let (items, heights, gap) = metrics(song, measured);
        let mut tracks = vec![Vec::new(); items.len()];
        let mut entrances = Vec::with_capacity(items.len());
        if song.sync == crate::model::SyncType::None {
            return Self { tracks, entrances };
        }
        let mut events = Vec::with_capacity(items.len() * 2);
        for i in 0..items.len() {
            events.push((enter(&items, i), i, true));
            if overlaps_previous(&items, i) {
                events.push((items[i - 1].end, i - 1, false));
            }
        }
        events.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut current = None;
        let mut previous = None;
        for (time, i, entering) in events {
            let mut change = |index: usize, visible: bool, y: Option<f32>| {
                let track: &mut Vec<(f32, Motion)> = &mut tracks[index];
                let mut m =
                    track.last().map(|t| t.1).unwrap_or_else(|| Motion::at_rest(height - heights[index] + gap, false));
                let fade = (items[index].kind == Kind::Credits).then_some(theme.credits_fade_s);
                m.retarget(y.unwrap_or(m.to_y), visible, time as f64 * 1000., theme.reduced_motion, fade);
                track.push((time, m));
            };
            if entering {
                if current.is_some_and(|c| i <= c) {
                    continue;
                }
                if let Some(old) = previous.take() {
                    change(old, false, None)
                }
                let y = height - heights[i];
                if let Some(old) = current {
                    if old + 1 == i && overlaps_previous(&items, i) && time < items[old].end {
                        change(old, true, Some(y - heights[old] - gap));
                        previous = Some(old);
                    } else {
                        change(old, false, None)
                    }
                }
                change(i, true, Some(y));
                entrances.push((time, i));
                current = Some(i);
            } else if previous == Some(i) {
                change(i, false, None);
                previous = None;
            }
        }
        Self { tracks, entrances }
    }
    /// The newest entrance and the preceding line can still be active.
    /// Look back by a whole exit fade to include lines they displaced,
    /// including several in quick succession.
    pub fn visible(&self, time: f32) -> std::ops::Range<usize> {
        let n = self.entrances.partition_point(|&(at, _)| at <= time);
        let past = &self.entrances[..n];
        let Some(&(_, last)) = past.last() else { return 0..0 };
        let now = time as f64 * 1000.;
        let settled = past.partition_point(|&(at, _)| now - at as f64 * 1000. >= HIDE_MS);
        let lead = past[settled.saturating_sub(1)].1;
        lead.saturating_sub(1)..last + 1
    }

    pub fn sample(&self, index: usize, time: f32) -> (f32, f32) {
        let track = &self.tracks[index];
        let Some(i) = track.partition_point(|t| t.0 <= time).checked_sub(1) else { return (0., 0.) };
        let m = &track[i].1;
        (m.y(time as f64 * 1000.), m.opacity(time as f64 * 1000.))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(start: f32, end: f32) -> Item {
        Item { kind: Kind::Line, start, end }
    }

    #[test]
    fn a_long_credits_fade_keeps_drawing_after_a_normal_line_has_settled() {
        let mut line = Motion::at_rest(0.0, false);
        let mut credits = line;
        line.retarget(0.0, true, 0.0, false, None);
        credits.retarget(0.0, true, 0.0, false, Some(1.2));
        assert_eq!(line.opacity(500.0), 1.0);
        assert!(credits.opacity(500.0) > 0.0 && credits.opacity(500.0) < 0.5);
        assert!(credits.moving_until() > 900.0);
        assert!(credits.opacity(900.0) > 0.5 && credits.opacity(900.0) < 1.0);
        assert_eq!(credits.opacity(1500.0), 1.0);
        assert!(credits.moving_until() <= 1500.0);
    }

    #[test]
    fn the_next_line_takes_over_half_a_second_early() {
        let items = [line(0.0, 2.0), line(2.0, 4.0)];
        assert_eq!(roles(&items, 1.0).0, [Role::Current, Role::Queued]);
        assert_eq!(roles(&items, 1.9).0, [Role::Gone, Role::Current]);
    }

    #[test]
    fn a_stage_interval_ends_at_every_handoff_even_when_times_are_edited() {
        let items = [
            line(1., 5.),
            line(3., 6.),
            line(9., 10.),
            line(7., 11.),
            Item { kind: Kind::Instrumental, start: 11., end: 19. },
            Item { kind: Kind::Credits, start: 19., end: f32::INFINITY },
        ];
        let mut interval = f32::NEG_INFINITY..f32::NEG_INFINITY;
        let mut cast = Vec::new();
        for t in (-5..=210).chain((-5..=210).rev()).map(|i| i as f32 / 10.) {
            let (actual, valid) = roles(&items, t);
            assert!(valid.contains(&t));
            if interval.contains(&t) {
                assert_eq!(cast, actual, "at {t}");
            } else {
                (cast, interval) = (actual, valid);
            }
        }
        assert_eq!(roles(&items, 2.5).1.end, 5.);
        assert_eq!(roles(&items, 5.).1.start, 5.);
        assert_eq!(roles(&items, 13.).1.end, 15.);
        assert_eq!(roles(&items, 15.).0.last(), Some(&Role::Current));
    }

    #[test]
    fn an_overlapped_line_stays_above_until_it_ends() {
        let items = [line(0.0, 3.0), line(2.0, 4.0)];
        assert_eq!(roles(&items, 2.5).0, [Role::Previous, Role::Current]);
        assert_eq!(roles(&items, 3.1).0, [Role::Gone, Role::Current]);
        let rests = targets(&roles(&items, 2.5).0, &[50.0, 40.0], 200.0, 10.0, &[]);
        assert_eq!(rests, [(100.0, true), (160.0, true)]);
    }
}
