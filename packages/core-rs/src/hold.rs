//! When a view can keep the frame it drew.
//!
//! Playback alone changes only two things: which phase each line is in, at times fixed by the song and
//! the theme (`events`), and the animations of the lines being sung (`paint::Schedule`). A frame in
//! which nothing else moved holds until the next event. Until then only the lines that move are drawn
//! again, and while none does the view asks for no frames at all.

use crate::scroll::sung_until;
use crate::song::Song;
use crate::theme::Theme;

/// Lines are built this far ahead of their time while playing.
pub const PREPARE_S: f32 = 2.0;
/// Taken around each event, for the clocks rounding it differently.
const SLACK_S: f32 = 0.002;
/// How long before the next motion a view with nothing to draw wakes, to be drawing at the display's
/// pace again by then even if the timer is late.
const WAKE_AHEAD_MS: f64 = 34.;

/// When the next frame is wanted.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Wake {
    /// On the next refresh: something moves.
    Next,
    /// At this time, in `performance.now()` milliseconds: nothing moves until just after it.
    At(f64),
    /// Nothing does until something is changed.
    #[cfg(target_arch = "wasm32")]
    Idle,
}

/// A stretch of playback in which nothing but the lines that follow it can change.
#[derive(Clone, Copy, Debug)]
pub struct Hold {
    /// Playback rate.
    pub rate: f64,
    /// Lyric seconds.
    pub from: f32,
    pub until: f32,
    /// When a reader's scroll stops holding autoscroll back, or a line is done leaving.
    pub until_ms: f64,
    /// Whether any line does move.
    pub moving: bool,
}

impl Hold {
    /// Whether playback that has got to `lyric` by `now_ms`, with no seek or pause, is still in it.
    pub fn covers(&self, lyric: f32, rate: f64, now_ms: f64) -> bool {
        rate == self.rate && (self.from..self.until).contains(&lyric) && now_ms < self.until_ms
    }

    /// When the next frame is wanted after one at `lyric`, and at `recheck_ms` at the latest.
    pub fn wake(&self, lyric: f32, now_ms: f64, recheck_ms: f64) -> Wake {
        if self.moving {
            return Wake::Next;
        }
        let moves_ms = (now_ms + f64::from(self.until - lyric) * 1000. / self.rate).min(self.until_ms);
        Wake::At((moves_ms - WAKE_AHEAD_MS).min(recheck_ms))
    }
}

/// The lyric times at which a line changes phase, or autoscroll starts or stops considering it, in order.
pub fn events(song: &Song, theme: &Theme) -> Vec<f32> {
    let settings = &theme.settings;
    let mut events = Vec::with_capacity(song.lines.len() * 9);
    for (index, line) in song.lines.iter().enumerate() {
        let (start, end, over) = (line.start_s, line.end_s(), sung_until(song, index));
        events.extend([start - PREPARE_S, start, end, over]);
        let scrolled =
            [start - settings.early_scroll_consider_s, start, end - settings.lyric_ending_threshold_s, end, over];
        events.extend(scrolled.map(|time| time - theme.scroll_offset_s));
    }
    events.retain(|time| time.is_finite());
    events.sort_unstable_by(f32::total_cmp);
    events
}

/// Until when none of `events` comes, or `None` around one.
pub fn uneventful(events: &[f32], lyric: f32) -> Option<f32> {
    let next = events.partition_point(|&time| time < lyric - SLACK_S);
    let until = events.get(next).map_or(f32::INFINITY, |time| time - SLACK_S);
    (lyric < until).then_some(until)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Lyric;
    use crate::program::ThemeProgram;

    fn song(times: &[(f64, f64)], theme: &Theme) -> Song {
        let lyrics: Vec<_> = times
            .iter()
            .map(|&(start, duration)| Lyric {
                words: "words".into(),
                start_time_ms: start * 1000.,
                duration_ms: duration * 1000.,
                ..Default::default()
            })
            .collect();
        crate::song::build_song(&lyrics, &[], &Default::default(), &theme.settings, Default::default())
    }

    #[test]
    fn nothing_changes_phase_between_events() {
        let mut source = ThemeProgram::default();
        source.values.insert("--blyrics-scroll-timing-offset".into(), "0.35s".into());
        let theme = source.theme(16.);
        assert!(theme.scroll_offset_s > 0.);
        // Overlapping singers, out of order, and a gap.
        let song = song(&[(0.5, 6.), (3., 2.), (2.4, 2.), (6.7, 1.), (14.3, 1.5)], &theme);
        let events = events(&song, &theme);
        let settings = &theme.settings;
        let state = |lyric: f32| -> Vec<bool> {
            let scroll = lyric + theme.scroll_offset_s;
            let of = |index: usize| {
                let line = &song.lines[index];
                let (start, end, over) = (line.start_s, line.end_s(), sung_until(&song, index));
                [
                    lyric + PREPARE_S >= start && lyric < over,
                    lyric >= start,
                    lyric >= end,
                    scroll >= start && scroll < over,
                    scroll >= start - settings.early_scroll_consider_s
                        && scroll < end
                        && scroll < end - settings.lyric_ending_threshold_s,
                ]
            };
            (0..song.lines.len()).flat_map(of).collect()
        };
        let (mut held, mut hold) = (0, None);
        for tick in 0..18_000 {
            let lyric = tick as f32 * 0.001;
            match hold {
                Some((from, until)) if lyric < until => {
                    assert_eq!(state(from), state(lyric), "between {from} and {lyric}");
                    held += 1;
                }
                _ => hold = uneventful(&events, lyric).map(|until| (lyric, until)),
            }
        }
        assert!(held > 17_000, "held {held}");
    }

    #[test]
    fn a_hold_wakes_for_whichever_clock_ends_it_first() {
        let hold = Hold { rate: 2., from: 10., until: 14., until_ms: 6000., moving: false };
        let late = f64::INFINITY;
        assert_eq!(hold.wake(11., 1000., late), Wake::At(2500. - WAKE_AHEAD_MS));
        assert_eq!(hold.wake(11., 5000., late), Wake::At(6000. - WAKE_AHEAD_MS));
        assert_eq!(hold.wake(11., 1000., 1250.), Wake::At(1250.));
        assert_eq!(Hold { moving: true, ..hold }.wake(11., 1000., 1250.), Wake::Next);
        assert_eq!(Hold { until: f32::INFINITY, ..hold }.wake(11., 1000., late), Wake::At(6000. - WAKE_AHEAD_MS));
        assert!(hold.covers(10., 2., 0.));
        // A step back, the end, another rate and a late look at the page.
        assert!(!hold.covers(9.99, 2., 0.) && !hold.covers(14., 2., 0.));
        assert!(!hold.covers(11., 1., 0.) && !hold.covers(11., 2., 6000.));
    }
}
