//! Keep only the visible rows and their atlas slots. The new song owns the
//! transcript, scroll position and player clock from the very first frame.
use super::*;

pub(super) struct Transition {
    started: Option<f64>,
    theme: Theme,
    rows: Vec<Outgoing>,
    credits: Option<(LineTexture, Vec<Quad>)>,
}

struct Outgoing {
    row: Row,
    line: Line,
    phase: Phase,
    ink: LineLayout,
    texture: LineTexture,
    painted: paint::Painted,
}

impl View {
    pub(super) fn begin_transition(&mut self) {
        let (Some(window), Some(song)) = (self.windows.paint.take(), &self.song) else { return };
        if self.stage
            || self.hidden
            || !self.on_page
            || song.no_lyrics
            || self.theme.song_switch.0 == 0.
            || self.container.has_attribute("data-waiting-for-fonts")
        {
            return;
        }
        let end = window.before + window.rows.iter().map(|r| r.quads).sum::<usize>();
        let credits = self.credits_texture.take().map(|texture| (texture, self.compositor.quads.split_off(end)));
        let mut rows = Vec::new();
        for row in window.rows {
            let state = &mut self.lines[row.line];
            let Some(ink) = state.ink.take() else { continue };
            let Some(texture) = state.texture.take() else { continue };
            let line = state.previous.take().map_or_else(|| song.lines[row.line].clone(), |line| *line);
            rows.push(Outgoing {
                row,
                line,
                ink,
                phase: state.phase,
                texture,
                painted: std::mem::take(&mut state.painted),
            });
        }
        if rows.is_empty() && credits.is_none() {
            return;
        }
        dom::set_attr(&self.container, "data-song-transition", "");
        self.transition = Some(Transition { started: None, theme: self.theme.clone(), rows, credits });
    }

    pub(super) fn finish_transition(&mut self) {
        if let Some(old) = self.transition.take() {
            for row in old.rows {
                self.gpu.release(row.texture);
            }
            if let Some((texture, _)) = old.credits {
                self.gpu.release(texture);
            }
            let _ = self.container.remove_attribute("data-song-transition");
        }
    }

    pub(super) fn slide(&mut self, now: f64) -> Option<f32> {
        let old = self.transition.as_mut()?;
        let (duration, easing) = self.theme.song_switch;
        let waiting = old.started.is_none() && self.container.has_attribute("data-fonts-pending");
        let start = if waiting { now } else { *old.started.get_or_insert(now) };
        if now - start >= duration {
            self.finish_transition();
            return None;
        }
        let height = self.canvas_size.1;
        let dy = -height * easing.at(((now - start) / duration) as f32).clamp(0., 1.);
        self.compositor.translate(height + dy);
        for outgoing in &mut old.rows {
            let Outgoing { row, line, phase, ink, texture, painted } = outgoing;
            let y = row.y + dy;
            if y + ink.geometry.height + ink.geometry.font_px <= 0. {
                continue;
            }
            // A live line can be between two words at the switch. Keep its
            // clock moving even while fonts hold the incoming song in place.
            if row.moving || *phase == Phase::Live {
                let mut moment = row.moment;
                let elapsed = ((now - moment.now_ms).max(0.) * 0.001) as f32 * moment.frame.rate;
                moment.now_ms = now;
                moment.lyric += elapsed;
                moment.frame.time += elapsed;
                let resolved = old.theme.numeric.for_line(&old.theme, line, moment);
                let frame = painted.frame(false, line, ink, *phase, moment, resolved.as_deref().unwrap_or(&old.theme));
                painted.paint(ink, row.placement, frame, false, |quads| texture.place(quads));
            }
            let end = self.compositor.quads.len();
            self.compositor.line(end..end, false, texture.upload, y, row.blur, self.dpr, painted.layers());
        }
        if let Some((_, quads)) = &old.credits {
            self.compositor.quads.extend(quads.iter().map(|q| {
                let mut q = *q;
                q.rect[1] += dy;
                q
            }));
        }
        Some(height + dy)
    }
}
