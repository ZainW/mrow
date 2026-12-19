//! Where the window was, so the next launch opens it there.
//!
//! Rune reports the window's placement as it moves (`App::on_placement`) and reopens a window at
//! one (`App::window_placement`), dropping a position no connected display shows any more. What's
//! kept here is the frame to come back to: the window's own, not the screen it filled while
//! maximized or full screen, so leaving either state after a relaunch returns to the size it had.
//!
//! Wayland doesn't tell a window where it is, so Rune reports nothing there and nothing is saved.

use rune::{Tx, WakeKey, WindowPlacement};
use serde::{Deserialize, Serialize};

use super::prefs;

/// How long the window has to sit still, in seconds, before its frame is written: a drag reports
/// a placement every turn, and the settings file is written whole.
const SETTLE: f64 = 0.5;

/// The timer a moving window keeps pushing back.
const SETTLED: WakeKey = WakeKey::new(0x6d72_6f77_6672_616d);

/// A frame outside these is a damaged file's, not a display's.
const SCALES: std::ops::RangeInclusive<f64> = 0.25..=16.0;
const LONGEST_SIDE: u32 = 32_768;

/// The window's frame in physical pixels, as `WindowPlacement` gives it.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WindowFrame {
    /// The frame's top-left on the desktop.
    pub position: (i32, i32),
    /// The content's size.
    pub size: (u32, u32),
    /// Pixels per point on the display it was on.
    pub scale: f64,
    #[serde(default)]
    pub maximized: bool,
    #[serde(default)]
    pub full_screen: bool,
}

impl WindowFrame {
    /// The frame to keep once the window reports `now`, given the one kept `before`.
    pub fn after(before: Option<WindowFrame>, now: &WindowPlacement) -> Option<WindowFrame> {
        if !SCALES.contains(&now.scale) {
            return before;
        }
        let filling = now.maximized || now.full_screen;
        let (position, size, scale) = match (now.restore, before) {
            // The system's own record of the frame behind a maximized or minimized window.
            (Some((position, size)), _) => (position, size, now.scale),
            // Minimized with no such record: wherever it was is still where it comes back to.
            (None, _) if now.minimized => return before,
            // Filling the screen: the frame it had before is the one to return to.
            (None, Some(before)) if filling => (before.position, before.size, before.scale),
            (None, _) => (now.position, now.content_size, now.scale),
        };
        if size.0 == 0 || size.1 == 0 {
            return before;
        }
        Some(WindowFrame { position, size, scale, maximized: now.maximized, full_screen: now.full_screen })
    }

    /// The placement to open at, no smaller than the window's least size of `min` points. None
    /// for a frame no display could have given, which opens the window as a first launch does.
    pub fn placement(&self, min: (f32, f32)) -> Option<WindowPlacement> {
        let (w, h) = self.size;
        if !SCALES.contains(&self.scale) || w == 0 || h == 0 || w > LONGEST_SIDE || h > LONGEST_SIDE {
            return None;
        }
        let least = |points: f32| (f64::from(points) * self.scale).ceil() as u32;
        Some(WindowPlacement {
            position: self.position,
            content_position: self.position,
            content_size: (w.max(least(min.0)), h.max(least(min.1))),
            scale: self.scale,
            maximized: self.maximized,
            full_screen: self.full_screen,
            ..Default::default()
        })
    }
}

/// Reads a saved frame, or none if it isn't one: a frame this version can't read is no reason to
/// lose the settings it's saved among.
pub fn lenient<'de, D: serde::Deserializer<'de>>(from: D) -> Result<Option<WindowFrame>, D::Error> {
    let value = serde_json::Value::deserialize(from)?;
    Ok(serde_json::from_value(value).ok())
}

/// The frame of a window that's moving, kept until it settles.
#[derive(Default)]
pub struct Moving {
    latest: Option<WindowFrame>,
    /// When it's written, on the frame clock.
    due: Option<f64>,
}

impl Moving {
    /// The window moved, resized or changed state: its frame is written once it sits still.
    pub fn moved(&mut self, now: &WindowPlacement, tx: &mut Tx) {
        let saved = prefs::read(|p| p.window_frame);
        let frame = WindowFrame::after(self.latest.or(saved), now);
        if frame == self.latest.or(saved) {
            return;
        }
        self.latest = frame;
        let due = tx.clock() + SETTLE;
        self.due = Some(due);
        tx.wake_at_key(SETTLED, due);
    }

    /// Writes the frame if the window has sat still long enough.
    pub fn settle(&mut self, clock: f64) {
        if self.due.is_some_and(|due| clock >= due) {
            self.save();
        }
    }

    /// Writes the frame now: the window is closing, or the app is.
    pub fn save(&mut self) {
        self.due = None;
        if let Some(frame) = self.latest.take() {
            prefs::update(|p| p.window_frame = Some(frame));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MIN: (f32, f32) = (760.0, 460.0);

    fn at(position: (i32, i32), size: (u32, u32)) -> WindowPlacement {
        WindowPlacement { position, content_position: position, content_size: size, scale: 2.0, ..Default::default() }
    }

    #[test]
    fn a_frame_comes_back_as_the_placement_it_was_saved_from() {
        let now = at((-1800, 240), (2480, 1640));
        let frame = WindowFrame::after(None, &now).expect("a frame");
        let back: WindowFrame = serde_json::from_str(&serde_json::to_string(&frame).unwrap()).unwrap();
        assert_eq!(back, frame);
        // A second display to the left has negative coordinates, which are kept as they are.
        assert_eq!(back.placement(MIN), Some(now));
    }

    #[test]
    fn a_window_filling_the_screen_keeps_the_frame_it_returns_to() {
        let normal = WindowFrame::after(None, &at((200, 120), (2480, 1640)));
        let maximized = WindowPlacement { maximized: true, ..at((0, 50), (5120, 2780)) };
        let kept = WindowFrame::after(normal, &maximized).expect("a frame");
        assert_eq!((kept.position, kept.size), ((200, 120), (2480, 1640)));
        assert!(kept.maximized, "and opens maximized");
        let full = WindowPlacement { full_screen: true, ..at((0, 0), (5120, 2880)) };
        let kept = WindowFrame::after(Some(kept), &full).expect("a frame");
        assert_eq!((kept.size, kept.maximized, kept.full_screen), ((2480, 1640), false, true));
        // Back out of both, it's wherever the window now is.
        let moved = WindowFrame::after(Some(kept), &at((300, 160), (2000, 1400))).expect("a frame");
        assert_eq!((moved.position, moved.size, moved.full_screen), ((300, 160), (2000, 1400), false));
    }

    #[test]
    fn a_first_launch_maximized_keeps_what_it_has() {
        let kept = WindowFrame::after(None, &WindowPlacement { maximized: true, ..at((0, 50), (5120, 2780)) }).expect("a frame");
        assert_eq!((kept.size, kept.maximized), ((5120, 2780), true));
    }

    #[test]
    fn the_systems_own_record_of_the_frame_wins() {
        // Windows minimized: the window itself is parked far off the desktop.
        let parked = WindowPlacement { minimized: true, restore: Some(((90, 80), (1240, 820))), ..at((-32000, -32000), (160, 28)) };
        let kept = WindowFrame::after(None, &parked).expect("a frame");
        assert_eq!((kept.position, kept.size), ((90, 80), (1240, 820)));
    }

    #[test]
    fn a_minimized_or_senseless_report_changes_nothing() {
        let before = WindowFrame::after(None, &at((200, 120), (2480, 1640)));
        assert_eq!(WindowFrame::after(before, &WindowPlacement { minimized: true, ..at((0, 0), (10, 10)) }), before);
        assert_eq!(WindowFrame::after(before, &at((0, 0), (0, 900))), before, "no size");
        assert_eq!(WindowFrame::after(before, &WindowPlacement { scale: 0.0, ..at((0, 0), (900, 900)) }), before, "no scale");
        assert_eq!(WindowFrame::after(before, &WindowPlacement { scale: f64::NAN, ..at((0, 0), (900, 900)) }), before);
    }

    #[test]
    fn a_frame_too_small_opens_at_the_least_size_and_a_damaged_one_not_at_all() {
        let small = WindowFrame { position: (40, 40), size: (300, 200), scale: 2.0, maximized: false, full_screen: false };
        assert_eq!(small.placement(MIN).map(|p| p.content_size), Some((1520, 920)), "the least size, in that display's pixels");
        for damaged in [
            WindowFrame { size: (0, 800), ..small },
            WindowFrame { size: (1200, 4_000_000), ..small },
            WindowFrame { scale: 0.0, ..small },
            WindowFrame { scale: f64::INFINITY, ..small },
        ] {
            assert_eq!(damaged.placement(MIN), None, "{damaged:?}");
        }
    }

    #[test]
    fn a_moved_window_is_kept_once_it_settles_and_a_headless_run_writes_nothing() {
        use std::sync::atomic::Ordering;
        let _serial = crate::test_support::serial();
        crate::HEADLESS.store(true, Ordering::Relaxed);
        prefs::set_ephemeral(Some(prefs::Prefs::default()));
        let written = prefs::SAVES.load(Ordering::Relaxed);
        let mut rt = crate::window_app().headless_runtime((1240.0, 820.0), rune::Env::new(true, 1.0));
        let frames = |rt: &mut rune::Runtime<crate::app::App>, count: usize| {
            for _ in 0..count {
                rt.frame(1.0 / 60.0);
            }
        };
        let moved = |rt: &mut rune::Runtime<crate::app::App>, to: (i32, i32)| {
            rt.update(move |s, tx| {
                crate::window_moved(s, at(to, (2480, 1640)), tx);
            })
        };
        frames(&mut rt, 2);

        moved(&mut rt, (200, 120));
        frames(&mut rt, 20);
        assert_eq!(prefs::read(|p| p.window_frame), None, "a third of a second in, it may still be moving");
        moved(&mut rt, (260, 120));
        frames(&mut rt, 20);
        assert_eq!(prefs::read(|p| p.window_frame), None, "and each move puts the write off");
        frames(&mut rt, 20);
        assert_eq!(prefs::read(|p| p.window_frame).map(|f| f.position), Some((260, 120)), "kept once it sat still");

        // Reported again where it already is, as at the next launch: nothing to keep.
        moved(&mut rt, (260, 120));
        assert!(rt.state.window_frame.due.is_none() && rt.state.window_frame.latest.is_none());

        // Closed a moment after a move: kept at once.
        moved(&mut rt, (300, 160));
        rt.update(|s, _| s.window_frame.save());
        assert_eq!(prefs::read(|p| p.window_frame).map(|f| f.position), Some((300, 160)));
        assert_eq!(prefs::SAVES.load(Ordering::Relaxed), written, "settings that aren't the person's are never written");
    }

    #[test]
    fn a_frame_from_an_older_file_without_its_states_still_loads() {
        let frame: WindowFrame = serde_json::from_str(r#"{"position":[10,20],"size":[1240,820],"scale":1.0}"#).unwrap();
        assert!(!frame.maximized && !frame.full_screen);
    }
}
