//! What moves in the window: the opening, and the block shown during a wait.

use super::*;

/// A shorter wait shows nothing; what is shown stays for a moment.
const PATIENCE: Duration = Duration::from_millis(300);

const LEAST: Duration = Duration::from_millis(400);

/// Work with a known share that took longer ends with a word.
const LONG: Duration = Duration::from_secs(1);

/// Something the user waits for.
pub(super) struct Wait {
    pub(super) since: Instant,
    pub(super) shown: Option<Instant>,
    pub(super) done: Option<Instant>,
    /// Runs after the true share, so that the block grows evenly.
    pub(super) share: Option<f32>,
    /// Goes at once instead of opening.
    pub(super) still: bool,
}

impl Wait {
    pub(super) fn new(now: Instant, still: bool) -> Self {
        Self {
            still,
            since: now,
            shown: None,
            done: None,
            share: None,
        }
    }

    /// `share` is None once nothing is waited for any more, and holds None if
    /// it is not known. False when the block has to go.
    pub(super) fn step(&mut self, now: Instant, share: Option<Option<f32>>) -> bool {
        match share {
            Some(to) => {
                if self.done.take().is_some() {
                    self.since = now;
                }
                if self.shown.is_none() && now - self.since >= PATIENCE {
                    self.shown = Some(now);
                }
                self.share = to.map(|to| match self.share {
                    // Done: catch up quickly, nothing may look open at 100 %.
                    Some(at) if to >= 1.0 && at < 0.9 => at + (to - at) * 0.6,
                    _ if to >= 1.0 => to,
                    // The last bit in one step, so that it arrives.
                    Some(at) if to - at > 0.01 => at + (to - at) * 0.3,
                    _ => to,
                });
                true
            }
            None => {
                if self.shown.is_none() {
                    return false;
                }
                self.done.get_or_insert(now);
                let most = if self.still { 0.0 } else { 1.0 };
                self.leaving(now).is_none_or(|p| p < most)
            }
        }
    }

    /// Whether the end shows the word.
    pub(super) fn worded(&self) -> bool {
        self.share.is_some() && self.done.is_some_and(|d| d - self.since >= LONG)
    }

    /// How far the full block has opened, from 0 to 1. None before that.
    pub(super) fn leaving(&self, now: Instant) -> Option<f32> {
        let word = if self.worded() { tiles::WORD } else { 0.0 };
        let full = self.done? + Duration::from_secs_f32(tiles::FULL_BLOCK + word);
        let from = full.max(self.shown? + LEAST);
        (now >= from).then(|| (now - from).as_secs_f32() / tiles::LEAVE)
    }
}

/// The place of the logo at the top of the window, in real pixels.
pub(super) fn logo_spot(scale: f32) -> Place {
    Place {
        x: (32.0 * scale).round(),
        y: (18.0 * scale).round(),
        cell: (2.0 * scale).round(),
    }
}

/// The opening while it plays.
pub(super) struct Curtain {
    pub(super) brief: bool,
    pub(super) since: Option<Instant>,
    pub(super) opening: Option<Opening>,
}

/// What moves in the window. The timer runs only while something does.
pub(super) struct Motion {
    pub(super) timer: slint::Timer,
    /// Reduced, see `stands`.
    pub(super) still: bool,
    pub(super) curtain: Option<Curtain>,
    pub(super) wait: Option<Wait>,
}

impl App {
    /// What is waited for and how much is done, if that is known.
    pub(super) fn waiting(&self) -> Option<(String, Option<f32>)> {
        if let Some(work) = &self.apply {
            let state = work.state.lock().map(|s| s.clone()).unwrap_or_default();
            Some((state.1, Some(state.0).filter(|s| *s >= 0.0)))
        } else if self.waits() {
            Some(("Reading the file".into(), None))
        } else {
            None
        }
    }

    /// Starts the timer if something has to move.
    pub(super) fn wake(&mut self) {
        let m = &self.motion;
        let needed =
            m.curtain.is_some() || m.wait.is_some() || self.apply.is_some() || self.waits();
        if needed && !m.timer.running() {
            m.timer
                .start(slint::TimerMode::Repeated, BEAT, || with(App::tick));
        } else if !needed {
            m.timer.stop();
            if let Some(ui) = self.ui.upgrade() {
                ui.set_waiting(false);
            }
        }
    }

    /// The next picture of what moves.
    pub(super) fn tick(&mut self) {
        let Some(ui) = self.ui.upgrade() else { return };
        let now = Instant::now();
        let waiting = self.waiting();
        if waiting.is_some() && self.motion.wait.is_none() {
            self.motion.wait = Some(Wait::new(now, self.motion.still));
        }
        let share = waiting.as_ref().map(|w| w.1);
        if self
            .motion
            .wait
            .as_mut()
            .is_some_and(|w| !w.step(now, share))
        {
            self.motion.wait = None;
        }
        // Nobody sees it.
        if !ui.window().is_minimized() {
            self.draw_curtain(&ui, now);
            if let Some((words, share)) = waiting {
                ui.set_wait_text(words.as_str().into());
                ui.set_wait_percent(share.map_or(-1, |s| (s * 100.0) as i32));
            } else if let Some(wait) = &self.motion.wait
                && wait.worded()
                && wait
                    .done
                    .is_some_and(|d| (now - d).as_secs_f32() >= tiles::FULL_BLOCK)
            {
                ui.set_wait_text("It is on your desktop".into());
                ui.set_wait_percent(-1);
            }
            self.draw_block(&ui, now);
        }
        self.wake();
    }

    pub(super) fn draw_block(&self, ui: &Main, now: Instant) {
        let Some((wait, shown)) = self.motion.wait.as_ref().and_then(|w| Some((w, w.shown?)))
        else {
            return ui.set_waiting(false);
        };
        let scale = ui.window().scale_factor();
        let most = (ui.get_space_w() * 0.9 / tiles::BLOCK.0 as f32)
            .min(ui.get_picture_h() * 0.55 / tiles::BLOCK.1 as f32)
            .clamp(2.0, 36.0);
        let size = (most * scale) as i32;
        let seconds = |from: Instant| (now - from).as_secs_f32();
        let done = wait.done.map(seconds);
        let still = self.motion.still;
        let (ink, word) = (&self.paper, wait.worded());
        let high = (tiles::BLOCK.1 * size) as f32 / scale;
        let leaving = wait.leaving(now).filter(|_| !still);
        ui.set_block(if let Some(p) = leaving {
            // The space above the block and for the words, see window.slint.
            let band = [ui.get_space_w(), high + 44.0].map(|v| (v * scale) as i32);
            tiles::leave(p, (band[0], band[1]), (8.0 * scale) as i32, word, size, ink)
        } else {
            tiles::block(seconds(shown), wait.share, done, word, size, ink, still)
        });
        ui.set_leaving(leaving.is_some());
        ui.set_block_w((tiles::BLOCK.0 * size) as f32 / scale);
        ui.set_block_h(high);
        ui.set_waiting(true);
    }

    pub(super) fn draw_curtain(&mut self, ui: &Main, now: Instant) {
        let ink = &self.paper;
        let Some(curtain) = &mut self.motion.curtain else {
            return;
        };
        let t = (now - *curtain.since.get_or_insert(now)).as_secs_f32();
        let end = if curtain.brief {
            tiles::BRIEF
        } else {
            tiles::FULL
        };
        let size = ui.window().size();
        let size = (size.width as i32, size.height as i32);
        let scale = ui.window().scale_factor();
        let home = logo_spot(scale);
        let fits = |o: &Opening| o.size == size && o.home == home;
        if !curtain.opening.as_ref().is_some_and(fits) {
            curtain.opening = Opening::new(size, scale, home).ok();
        }
        match &mut curtain.opening {
            Some(opening) if t < end => {
                ui.set_opens(Opening::opens(t, curtain.brief));
                ui.set_curtain(opening.draw(t, curtain.brief, ink));
            }
            _ => {
                self.motion.curtain = None;
                ui.set_covered(false);
            }
        }
    }

    /// Ends the opening at once, and the end of the block for waiting. False if
    /// there is no opening.
    pub(super) fn lift(&mut self) -> bool {
        let ending = self.motion.wait.as_ref().is_some_and(|w| w.done.is_some());
        if let Some(ui) = self.ui.upgrade() {
            ui.set_covered(false);
            if ending {
                self.motion.wait = None;
                ui.set_waiting(false);
            }
        }
        self.motion.curtain.take().is_some()
    }
}

/// Whether movement is reduced: 0 as "Animation effects" in Windows says, 1 no, 2 yes.
/// Tests say so with `LETTERMURAL_STILL`.
pub(super) fn stands(motion: usize) -> bool {
    if std::env::var_os("LETTERMURAL_STILL").is_some() || motion != 0 {
        return motion != 1;
    }
    let mut on = BOOL(1);
    let asked = unsafe {
        SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            Some((&raw mut on).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    };
    asked.is_ok() && !on.as_bool()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_waits_show_nothing_and_long_ones_do_not_flicker() {
        let start = Instant::now();
        let at = |ms: u64| start + Duration::from_millis(ms);
        let mut quick = Wait::new(start, false);
        assert!(quick.step(at(290), Some(None)) && quick.shown.is_none());
        assert!(!quick.step(at(299), None));
        let mut slow = Wait::new(start, false);
        assert!(slow.step(at(310), Some(Some(0.5))) && slow.shown.is_some());
        assert_eq!(slow.share, Some(0.5));
        // Follows, but never says more than is true.
        assert!(slow.step(at(320), Some(Some(0.8))));
        assert!(slow.share.is_some_and(|s| s > 0.5 && s < 0.8));
        for ms in 0..30 {
            slow.step(at(330 + ms), Some(Some(1.0)));
        }
        assert_eq!(slow.share, Some(1.0));
        assert!(slow.step(at(360), None) && slow.leaving(at(700)).is_none());
        assert!(slow.leaving(at(720)).is_some() && slow.step(at(1000), None));
        assert!(!slow.step(at(1011), None));
        slow.still = true;
        assert!(slow.step(at(700), None) && !slow.step(at(711), None));
        // The word: only after long work whose share was known.
        for (share, end) in [(None, 5500), (Some(1.0), 7300)] {
            let mut long = Wait::new(start, false);
            long.step(at(400), Some(share));
            assert!(long.step(at(5000), None));
            assert_eq!(long.worded(), share.is_some());
            assert!(long.step(at(end - 10), None) && !long.step(at(end + 10), None));
        }
    }
}
