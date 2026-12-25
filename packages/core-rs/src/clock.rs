//! Turns a coarse, jittery playback position into one that advances smoothly every frame.
//!
//! Media elements report `currentTime` at the audio pipeline's pace, which on some engines is every
//! 10 to 20 ms and on others drifts against the display. Drawn at 240 Hz that jitter would make the
//! sweep shudder. The clock instead runs on the frame timestamps at the playback rate and is nudged
//! toward each new report, snapping only when they disagree by more than a seek would.

/// A disagreement larger than this is a seek, not drift.
const JUMP_S: f64 = 0.5;
/// How much of the remaining error each new report removes, and for how long a frame that is. A longer
/// one, as when the view slept through a rest, removes as much as the frames it stands for.
const CORRECTION: f64 = 0.15;
const CORRECTION_S: f64 = 1. / 60.;
/// A stale report is carried forward at most this far.
const MAX_CARRY_S: f64 = 0.25;

#[derive(Default)]
pub struct Clock {
    smoothed: f64,
    last_frame_ms: Option<f64>,
    last_report: f64,
    last_report_ms: f64,
    was_playing: bool,
    /// How far ahead the player still was after the last report was taken in.
    lag: f64,
}

pub struct Reading {
    pub time_s: f64,
    /// How much of the way from the last reading playback may have come, for one that found it paused.
    pub played_s: f64,
    /// The time moved further than playback could have carried it: a seek.
    pub jumped: bool,
}

impl Clock {
    /// Advances to frame time `now_ms` given the latest report.
    pub fn sample(&mut self, reported_s: f64, playing: bool, rate: f64, now_ms: f64) -> Reading {
        let rate = if rate.is_finite() && rate > 0.0 { rate } else { 1.0 };
        let primed = self.last_frame_ms.is_some();
        let elapsed_s = self.last_frame_ms.map(|last| ((now_ms - last) / 1000.0).max(0.0)).unwrap_or(0.0);
        self.last_frame_ms = Some(now_ms);

        let changed = reported_s != self.last_report;
        let mut jumped = false;
        let mut played_s = 0.;
        if !playing || !self.was_playing {
            // It played on since the last frame, which can be a while ago for a view with nothing to draw.
            if self.was_playing {
                played_s = elapsed_s.min(MAX_CARRY_S) * rate;
            }
            jumped = primed && !(-JUMP_S..=JUMP_S + played_s).contains(&(reported_s - self.smoothed));
            self.smoothed = reported_s;
            self.lag = 0.;
        } else {
            let predicted = self.smoothed + elapsed_s * rate;
            if changed {
                // Where the report would be now, had it been read this instant.
                let error = reported_s - predicted;
                if error.abs() > JUMP_S {
                    jumped = true;
                    self.smoothed = reported_s;
                } else {
                    let frames = (elapsed_s / CORRECTION_S).max(1.);
                    self.smoothed = predicted + error * (1. - (1. - CORRECTION).powf(frames));
                }
                self.lag = reported_s - self.smoothed;
            } else {
                // No new report: keep running, but not unboundedly past the last one.
                let limit =
                    self.last_report + ((now_ms - self.last_report_ms) / 1000.0).min(MAX_CARRY_S) * rate + MAX_CARRY_S;
                self.smoothed = predicted.min(limit);
            }
        }
        if changed {
            self.last_report = reported_s;
            self.last_report_ms = now_ms;
        }
        self.was_playing = playing;
        Reading { time_s: self.smoothed, played_s, jumped }
    }

    /// How far ahead the player still is, which the coming frames make up for.
    pub fn lag(&self) -> f64 {
        self.lag
    }

    /// How far ahead a player at `time_s` is at `now_ms` of where this plays on to by itself.
    pub fn lag_at(&self, time_s: f64, rate: f64, now_ms: f64) -> f64 {
        self.last_frame_ms.map_or(0., |last| time_s - self.smoothed - (now_ms - last).max(0.) * 0.001 * rate)
    }

    pub fn reset(&mut self) {
        *self = Clock::default();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn runs_smoothly_between_coarse_reports() {
        let mut clock = Clock::default();
        clock.sample(10.0, true, 1.0, 0.0);
        clock.sample(10.0, true, 1.0, 0.0);
        // Reports every 20ms, frames every ~4ms.
        let mut last = 10.0;
        for frame in 1..100 {
            let now = frame as f64 * 4.166;
            let report = 10.0 + ((now / 20.0).floor() * 20.0) / 1000.0;
            let reading = clock.sample(report, true, 1.0, now);
            assert!(reading.time_s >= last, "never runs backwards");
            assert!(!reading.jumped);
            last = reading.time_s;
        }
        assert!((last - (10.0 + 99.0 * 4.166 / 1000.0)).abs() < 0.03);
    }

    #[test]
    fn a_long_frame_corrects_as_much_as_the_frames_it_stands_for() {
        // A player 100 ms ahead of where the clock has got to.
        let left = |frames: &[f64]| {
            let mut clock = Clock::default();
            clock.sample(10., true, 1., 0.);
            let time = frames.iter().map(|now| clock.sample(10.1 + now / 1000., true, 1., *now).time_s);
            10.1 + frames.last().unwrap() / 1000. - time.last().unwrap()
        };
        let steady: Vec<f64> = (1..=15).map(|frame| f64::from(frame) * 1000. / 60.).collect();
        assert!((left(&steady) - left(&[250.])).abs() < 1e-9);
        assert!((left(&[4.]) - 0.085).abs() < 1e-9, "a short frame corrects as before");
    }

    #[test]
    fn a_pause_after_a_long_frame_is_no_seek() {
        let paused_at = |played_ms: f64, time_s: f64| {
            let mut clock = Clock::default();
            clock.sample(10., true, 3., 0.);
            clock.sample(10. + played_ms * 0.003, true, 3., played_ms);
            let reading = clock.sample(time_s, false, 3., played_ms + 240.);
            assert_eq!(reading.time_s, time_s);
            reading.jumped
        };
        assert!(!paused_at(16., 10.048 + 0.72));
        assert!(paused_at(16., 10.048 + 1.4) && paused_at(16., 10.048 - 0.6));
    }

    #[test]
    fn it_knows_how_far_the_player_is_ahead() {
        let mut clock = Clock::default();
        clock.sample(10., true, 1., 0.);
        clock.sample(10.316, true, 1., 16.);
        assert!((clock.lag() - 0.255).abs() < 1e-9);
        assert!((clock.lag_at(11.316, 1., 1016.) - 0.255).abs() < 1e-9);
        for frame in 2..40 {
            let now = f64::from(frame) * 16.;
            clock.sample(10.3 + now / 1000., true, 1., now);
        }
        assert!(clock.lag().abs() < 1e-3);
        clock.sample(20., false, 1., 700.);
        assert_eq!(clock.lag(), 0.);
    }

    #[test]
    fn a_seek_snaps() {
        let mut clock = Clock::default();
        clock.sample(10.0, true, 1.0, 0.0);
        clock.sample(10.0, true, 1.0, 16.0);
        let reading = clock.sample(40.0, true, 1.0, 32.0);
        assert!(reading.jumped);
        assert_eq!(reading.time_s, 40.0);
    }
}
