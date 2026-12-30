//! Translates exclusive, normalized HID frames to one local tap stream.
//! Calibration, confirmation, and cross-layout releases never become actions.
use std::time::{Duration, Instant};

/// Contact ID, then x and y from 0 to 1.
pub type Point = (u32, f64, f64);
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Event {
    /// `down`, `move`, `up` or `cancel`.
    pub kind: &'static str,
    pub point: Point,
    /// Draw a preview contact, but never let it use a control.
    pub preview: bool,
}
#[derive(Debug, Clone, Copy)]
struct Contact {
    start: Point,
    last: Point,
    at: Instant,
    preview: bool,
    valid: bool,
}
/// Decides which contacts may act. The user taps both [`TARGETS`], keeps the
/// trial with a mouse, then taps once more. Only later taps are live.
#[derive(Default)]
pub struct Gate {
    held: Option<Contact>,
    blocked: bool,
    /// Targets tapped so far, in order.
    pub calibrated: usize,
    pub kept: bool,
    /// Whether a tap has arrived since [`Gate::keep`].
    pub active: bool,
    /// Complete taps since the trial or `keep`.
    pub count: u32,
}
/// Where to draw the two trial targets, as fractions of the Edge.
pub const TARGETS: [(f64, f64); 2] = [(0.09, 0.22), (0.91, 0.78)];

impl Gate {
    /// Starts from a setup the user kept earlier, which skips the two targets.
    /// It still takes one complete tap before contacts are live.
    pub fn resume() -> Self {
        Self {
            kept: true,
            calibrated: TARGETS.len(),
            ..Self::default()
        }
    }
    /// Whether a finger is down, including one that is being ignored.
    pub fn down(&self) -> bool {
        self.blocked || self.held.is_some()
    }
    /// Whether the app's window is still on top everywhere this frame touches.
    /// `hit` says whether the window is the front one at a position from 0 to 1.
    /// Check it before [`frame`](Self::frame), and [`rearm`](Self::rearm) if it
    /// fails. A lift has no position of its own, so this checks where the finger
    /// last was.
    pub fn visible(&self, points: &[Point], hit: impl Fn(f64, f64) -> bool) -> bool {
        if points.is_empty() {
            self.held.is_none_or(|held| hit(held.last.1, held.last.2))
        } else {
            points.iter().all(|&(_, x, y)| hit(x, y))
        }
    }
    pub fn can_keep(&self) -> bool {
        self.calibrated == 2 && !self.down() && !self.kept
    }
    pub fn keep(&mut self) -> bool {
        if !self.can_keep() {
            return false;
        }
        self.kept = true;
        self.count = 0;
        true
    }
    /// Drops the current contact without an event, for a frame that predates
    /// the current layout or arrives while the window is covered. `down` is
    /// whether that frame still had a finger.
    pub fn discard(&mut self, down: bool) {
        self.held = None;
        self.blocked = down;
    }
    /// Cancels the held contact and ignores that finger until it lifts. Call it
    /// before a page or layout change.
    pub fn interrupt(&mut self) -> Option<Event> {
        let held = self.held.take()?;
        self.blocked = true;
        Some(Event {
            kind: "cancel",
            point: held.last,
            preview: held.preview,
        })
    }
    /// Makes contacts previews again until the next complete tap. Returns the
    /// cancel to send if one was held.
    ///
    /// Call it for [`Update::Rearm`](super::Update::Rearm), when the reader
    /// waits for the lift itself. Call it too when something covers the app's
    /// window, then [`discard`](Self::discard) each frame until it is clear.
    pub fn rearm(&mut self) -> Option<Event> {
        let cancel = self.interrupt();
        self.blocked = false;
        self.active = false;
        self.count = 0;
        cancel
    }
    /// Feeds one [`Update::Frame`](super::Update::Frame). `preview_panel` is
    /// whether the diagnostics panel is open.
    pub fn frame(&mut self, points: &[Point], at: Instant, preview_panel: bool) -> Option<Event> {
        if self.blocked {
            if points.is_empty() {
                self.blocked = false;
            }
            return None;
        }
        if points.is_empty() {
            let c = self.held.take()?;
            let valid = c.valid
                && at
                    .checked_duration_since(c.at)
                    .is_some_and(|t| t <= Duration::from_millis(1600));
            if valid {
                if !self.kept {
                    if let Some(&(x, y)) = TARGETS.get(self.calibrated)
                        && (c.last.1 - x).abs() < 0.048
                        && (c.last.2 - y).abs() < 0.14
                    {
                        self.calibrated += 1;
                    }
                } else {
                    self.active = true;
                }
                self.count = self.count.saturating_add(1);
            }
            return Some(Event {
                kind: if valid { "up" } else { "cancel" },
                point: c.last,
                preview: c.preview,
            });
        }
        if points.len() != 1
            || !(0.0..=1.0).contains(&points[0].1)
            || !(0.0..=1.0).contains(&points[0].2)
        {
            self.blocked = true;
            return self.interrupt();
        }
        let point = points[0];
        if let Some(c) = &mut self.held {
            if c.start.0 != point.0 {
                return self.interrupt();
            }
            c.last = point;
            // Tolerate normal fingertip movement, but reject swipes and drift.
            c.valid &= (point.1 - c.start.1).abs() <= 0.022 && (point.2 - c.start.2).abs() <= 0.075;
            return Some(Event {
                kind: "move",
                point,
                preview: c.preview,
            });
        }
        let preview = preview_panel || !self.active;
        self.held = Some(Contact {
            start: point,
            last: point,
            at,
            preview,
            valid: true,
        });
        Some(Event {
            kind: "down",
            point,
            preview,
        })
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn tap(g: &mut Gate, x: f64, y: f64) -> Event {
        let t = Instant::now();
        g.frame(&[(7, x, y)], t, false).unwrap();
        g.frame(&[], t + Duration::from_millis(65), false).unwrap()
    }
    #[test]
    fn a_covered_control_cannot_act_and_needs_a_new_tap() {
        let mut g = Gate::resume();
        tap(&mut g, 0.2, 0.5);
        let at = Instant::now();
        let down = [(7, 0.4, 0.5)];
        assert!(g.visible(&down, |_, _| true));
        assert!(!g.visible(&down, |x, _| x > 0.5));
        assert_eq!(g.frame(&down, at, false).unwrap().kind, "down");
        g.frame(&[(7, 0.41, 0.51)], at, false);
        // The lift has no position, so the last contact decides.
        assert!(g.visible(&[], |_, _| true));
        assert!(!g.visible(&[], |x, y| (x, y) != (0.41, 0.51)));
        assert_eq!(g.rearm().unwrap().kind, "cancel");
        // The finger outlasts the cover. Its lift must not count as the new tap.
        g.discard(true);
        assert!(g.frame(&[], at, false).is_none());
        assert!(!g.active && tap(&mut g, 0.4, 0.5).preview);
        assert!(!tap(&mut g, 0.4, 0.5).preview);
        assert!(g.visible(&[], |_, _| false), "nothing is held");
    }
    #[test]
    fn rearming_a_trial_neither_keeps_it_nor_loses_its_targets() {
        let mut g = Gate::default();
        tap(&mut g, 0.09, 0.22);
        g.frame(&[(7, 0.91, 0.78)], Instant::now(), true);
        assert_eq!(g.rearm().unwrap().kind, "cancel");
        assert!(!g.kept && g.calibrated == 1);
        tap(&mut g, 0.91, 0.78);
        assert!(!g.active && g.keep());
    }
    #[test]
    fn corners_then_keep_then_new_lift() {
        let mut g = Gate::default();
        assert!(tap(&mut g, 0.91, 0.78).preview);
        assert!(!g.keep());
        tap(&mut g, 0.09, 0.22);
        g.frame(&[(7, 0.91, 0.78)], Instant::now(), true);
        assert!(!g.keep());
        g.frame(&[], Instant::now(), true);
        assert!(g.keep());
        assert!(tap(&mut g, 0.25, 0.2).preview);
        assert!(g.active);
        assert!(!tap(&mut g, 0.24, 0.5).preview);
    }
    #[test]
    fn saved_calibration_does_not_arm_until_one_complete_new_tap() {
        let mut g = Gate::resume();
        assert!(!g.active);
        assert!(g.kept);
        let now = Instant::now();
        assert!(g.frame(&[(7, 0.2, 0.5)], now, false).unwrap().preview);
        assert!(!g.active);
        g.interrupt();
        g.frame(&[], now, false);
        assert!(!g.active);
        assert!(tap(&mut g, 0.2, 0.5).preview);
        assert!(g.active);
        assert!(!tap(&mut g, 0.2, 0.5).preview);
    }
    #[test]
    fn isolation_on_layout_change_duplicate_or_bad_frame() {
        let mut g = Gate {
            active: true,
            kept: true,
            ..Default::default()
        };
        let t = Instant::now();
        for bad in [
            vec![(1, 0.2, 0.5), (2, 0.2, 0.5)],
            vec![(9, 0.2, 0.3)],
            vec![(1, f64::NAN, 0.3)],
            vec![],
        ] {
            g.frame(&[(1, 0.2, 0.3)], t, false);
            let event = if bad.is_empty() {
                g.interrupt()
            } else {
                g.frame(&bad, t, false)
            };
            assert_eq!(event.unwrap().kind, "cancel");
            assert!(g.frame(&[(1, 0.2, 0.3)], t, false).is_none());
            assert!(g.frame(&[], t, false).is_none());
        }
        assert_eq!(g.count, 0);
        g.frame(&[(1, 0.2, 0.3)], t, false);
        assert_eq!(
            g.frame(&[], t + Duration::from_secs(2), false)
                .unwrap()
                .kind,
            "cancel"
        );
        g.frame(&[(1, 0.2, 0.3)], t, false);
        g.frame(&[(1, 0.5, 0.3)], t, false);
        assert_eq!(g.frame(&[], t, false).unwrap().kind, "cancel");
    }
}
