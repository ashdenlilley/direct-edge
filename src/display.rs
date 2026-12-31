//! The Edge's own brightness, contrast and colour levels.
//!
//! These are hardware settings, so they change the panel itself rather than one
//! app's page. They travel over the display connection (DDC/CI), which is
//! separate from USB touch. They need no share, trial or Input Monitoring, and
//! they work whether or not an app holds touch.
//!
//! A read takes about 0.1 seconds and a change about 0.2, so call both from a
//! worker thread. Send a slider's value when the user lets go of it, not on
//! every movement. Threads and apps can call at the same time: they take turns.

#[cfg(any(target_os = "macos", test))]
mod ddc;
#[cfg(target_os = "macos")]
#[allow(unsafe_code)]
#[path = "display/macos.rs"]
mod system;
#[cfg(windows)]
#[allow(unsafe_code)]
#[path = "display/windows.rs"]
mod system;

use serde::{Deserialize, Serialize};
use std::{
    fs::{File, TryLockError},
    path::Path,
    thread::sleep,
    time::{Duration, Instant},
};

type Result<T> = std::result::Result<T, &'static str>;

pub const MISSING: &str = "XENEON EDGE display missing. Connect its display cable.";
const MULTIPLE: &str = "Multiple XENEON EDGE displays. Connect just one Edge.";
const BUSY: &str = "Another app is using the XENEON EDGE display's settings. Retry.";
const NO_ANSWER: &str = "The XENEON EDGE display didn't answer. Wake it and retry.";
const TOO_HIGH: &str = "The XENEON EDGE doesn't accept a value that high.";
const NOT_KEPT: &str = "The XENEON EDGE didn't keep the new value. Retry.";

/// A setting of the display. In JSON it is the lowercase name.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Control {
    Brightness = 0x10,
    Contrast = 0x12,
    Red = 0x16,
    Green = 0x18,
    Blue = 0x1A,
}

impl Control {
    pub const ALL: [Self; 5] = [
        Self::Brightness,
        Self::Contrast,
        Self::Red,
        Self::Green,
        Self::Blue,
    ];
}

/// The value of a control now, and the highest one the display accepts.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct Level {
    pub now: u16,
    pub max: u16,
}

/// The connected Edge, as a display. It stays on the thread that found it.
/// After an error, call `find` again in case the display was reconnected.
pub struct Display(system::Monitor);

impl Display {
    /// Finds the Edge by its display ID. Only that display is asked for its
    /// settings.
    pub fn find() -> Result<Self> {
        system::Monitor::find().map(Self)
    }

    pub fn read(&self, control: Control) -> Result<Level> {
        let _turn = turn()?;
        self.0.read(control)
    }

    /// Changes a control, then reads it back to confirm. The Edge takes colours
    /// in steps of 1%, so one can end up 1 away from `value`. A value above the
    /// display's maximum is refused before anything is sent.
    pub fn set(&self, control: Control, value: u16) -> Result<Level> {
        let _turn = turn()?;
        self.0.set(control, value)
    }
}

/// Waits until no other thread or app is talking to the display. The display
/// has one place for a reply, so two that ask at once lose each other's.
fn turn() -> Result<Option<File>> {
    turn_in(
        &std::env::temp_dir().join("direct-edge-display.lock"),
        Duration::from_secs(3),
    )
}

/// The turn ends when the file is dropped, or when its app quits.
fn turn_in(path: &Path, patience: Duration) -> Result<Option<File>> {
    let end = Instant::now() + patience;
    // Without a file, repeating lost messages has to be enough.
    let Ok(file) = File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(path)
    else {
        return Ok(None);
    };
    loop {
        match file.try_lock() {
            Ok(()) => return Ok(Some(file)),
            Err(TryLockError::Error(_)) => return Ok(None),
            Err(TryLockError::WouldBlock) if Instant::now() >= end => return Err(BUSY),
            Err(TryLockError::WouldBlock) => sleep(Duration::from_millis(10)),
        }
    }
}

/// A request can get lost, for example while the display wakes or another
/// display utility is asking it something.
const TRIES: usize = 3;

trait Link {
    /// Asks once. `None` if the reply is missing or damaged.
    fn ask(&self, code: u8) -> Option<Level>;
    /// Sends a change once. The display doesn't confirm it.
    fn send(&self, code: u8, percent: u16);

    fn read(&self, control: Control) -> Result<Level> {
        (0..TRIES)
            .find_map(|_| {
                self.ask(control as u8)
                    .filter(|level| level.max > 0 && level.now <= level.max)
            })
            .ok_or(NO_ANSWER)
    }

    fn set(&self, control: Control, value: u16) -> Result<Level> {
        let mut level = self.read(control)?;
        if value > level.max {
            return Err(TOO_HIGH);
        }
        let percent = closest_percent(value, level.max);
        let closest = kept(percent, level.max);
        for _ in 0..TRIES {
            if level.now == value || level.now == closest {
                return Ok(level);
            }
            self.send(control as u8, percent);
            level = self.read(control)?;
        }
        if level.now == closest {
            Ok(level)
        } else {
            Err(NOT_KEPT)
        }
    }
}

/// The value the Edge shows after it is sent a percentage. It takes every
/// setting that way, even the colours that it reports from 0 to 255, and rounds
/// down. Anything above 100 counts as 100, so sending a colour's own value would
/// turn it up to the maximum.
fn kept(percent: u16, max: u16) -> u16 {
    (u32::from(percent) * u32::from(max) / 100) as u16
}

fn closest_percent(value: u16, max: u16) -> u16 {
    (0..=100)
        .min_by_key(|percent| kept(*percent, max).abs_diff(value))
        .unwrap_or(100)
}

/// Whether a Windows display path belongs to the Edge. Windows builds the name
/// from the same ID that `ddc::is_edge` checks.
#[cfg(any(windows, test))]
fn is_edge_path(path: &str) -> bool {
    path.to_ascii_uppercase().contains("DISPLAY#CRXED00#")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::cell::{Cell, RefCell};

    /// Behaves like the real Edge that was measured on 31 December 2026.
    struct Fake {
        level: Cell<Level>,
        lost_replies: Cell<usize>,
        lost_changes: Cell<usize>,
        sent: RefCell<Vec<(u8, u16)>>,
    }
    impl Fake {
        fn new(now: u16, max: u16) -> Self {
            Self {
                level: Cell::new(Level { now, max }),
                lost_replies: Cell::new(0),
                lost_changes: Cell::new(0),
                sent: RefCell::default(),
            }
        }
    }
    fn lost(count: &Cell<usize>) -> bool {
        let left = count.get();
        count.set(left.saturating_sub(1));
        left > 0
    }
    impl Link for Fake {
        fn ask(&self, _: u8) -> Option<Level> {
            (!lost(&self.lost_replies)).then(|| self.level.get())
        }
        fn send(&self, code: u8, percent: u16) {
            self.sent.borrow_mut().push((code, percent));
            if !lost(&self.lost_changes) {
                let max = self.level.get().max;
                let now = percent.min(100) * max / 100;
                self.level.set(Level { now, max });
            }
        }
    }

    #[test]
    fn a_change_is_sent_once_and_read_back() {
        let edge = Fake::new(50, 100);
        assert_eq!(
            edge.set(Control::Brightness, 60),
            Ok(Level { now: 60, max: 100 })
        );
        assert_eq!(*edge.sent.borrow(), [(0x10, 60)]);
        // The display already has this value, so nothing is sent.
        assert!(edge.set(Control::Brightness, 60).is_ok());
        assert_eq!(edge.sent.borrow().len(), 1);
    }

    #[test]
    fn colours_are_sent_as_percentages() {
        // What a real Edge showed after each percentage.
        for (percent, shown) in [(50, 127), (58, 147), (59, 150), (60, 153), (61, 155)] {
            assert_eq!(kept(percent, 255), shown);
        }
        let edge = Fake::new(151, 255);
        // Already right, although no percentage gives exactly 151.
        assert_eq!(edge.set(Control::Red, 151).map(|level| level.now), Ok(151));
        assert!(edge.sent.borrow().is_empty());
        assert_eq!(edge.set(Control::Red, 236).map(|level| level.now), Ok(237));
        assert_eq!(edge.set(Control::Red, 151).map(|level| level.now), Ok(150));
        assert_eq!(edge.set(Control::Red, 151).map(|level| level.now), Ok(150));
        assert_eq!(*edge.sent.borrow(), [(0x16, 93), (0x16, 59)]);
    }

    #[test]
    fn every_value_ends_up_exact_or_1_away() {
        for (control, max, furthest) in [(Control::Brightness, 100, 0), (Control::Green, 255, 1)] {
            for value in 0..=max {
                for start in [0, max] {
                    let now = Fake::new(start, max).set(control, value).unwrap().now;
                    assert!(now.abs_diff(value) <= furthest, "{value} became {now}");
                }
            }
        }
    }

    #[test]
    fn a_value_above_the_maximum_is_never_sent() {
        let edge = Fake::new(151, 255);
        assert_eq!(edge.set(Control::Red, 256), Err(TOO_HIGH));
        assert!(edge.sent.borrow().is_empty());
        assert!(edge.set(Control::Red, 255).is_ok());
        assert!(edge.set(Control::Red, 0).is_ok());
    }

    #[test]
    fn lost_messages_are_repeated_but_not_forever() {
        let edge = Fake::new(50, 100);
        edge.lost_replies.set(TRIES - 1);
        assert_eq!(
            edge.read(Control::Contrast),
            Ok(Level { now: 50, max: 100 })
        );
        edge.lost_replies.set(TRIES);
        assert_eq!(edge.read(Control::Contrast), Err(NO_ANSWER));

        edge.lost_changes.set(TRIES - 1);
        assert!(edge.set(Control::Contrast, 60).is_ok());
        assert_eq!(edge.sent.take().len(), TRIES);
        edge.lost_changes.set(TRIES);
        assert_eq!(edge.set(Control::Contrast, 70), Err(NOT_KEPT));
        assert_eq!(edge.sent.take().len(), TRIES);
    }

    #[test]
    fn an_impossible_level_counts_as_no_answer() {
        for (now, max) in [(0, 0), (101, 100)] {
            let edge = Fake::new(now, max);
            assert_eq!(edge.read(Control::Blue), Err(NO_ANSWER));
            assert_eq!(edge.set(Control::Blue, 0), Err(NO_ANSWER));
            assert!(edge.sent.borrow().is_empty());
        }
    }

    #[test]
    fn only_one_caller_at_a_time_gets_a_turn() {
        let name = format!("direct-edge-turn-test-{}.lock", std::process::id());
        let path = std::env::temp_dir().join(name);
        let first = turn_in(&path, Duration::ZERO).unwrap();
        assert!(first.is_some());
        let short = turn_in(&path, Duration::from_millis(30));
        assert_eq!(short.err(), Some(BUSY));

        let other = path.clone();
        let next = std::thread::spawn(move || turn_in(&other, Duration::from_secs(5)));
        sleep(Duration::from_millis(50));
        assert!(!next.is_finished());
        drop(first);
        assert!(next.join().unwrap().unwrap().is_some());

        // The settings still work where the file can't be made.
        let nowhere = path.join("missing");
        assert!(turn_in(&nowhere, Duration::ZERO).unwrap().is_none());
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn controls_and_levels_keep_their_names_and_codes() {
        assert_eq!(
            Control::ALL.map(|control| control as u8),
            [0x10, 0x12, 0x16, 0x18, 0x1A]
        );
        assert_eq!(
            json!(Control::ALL),
            json!(["brightness", "contrast", "red", "green", "blue"])
        );
        for control in Control::ALL {
            assert_eq!(serde_json::from_value(json!(control)).ok(), Some(control));
        }
        assert!(serde_json::from_value::<Control>(json!("backlight")).is_err());
        assert_eq!(
            json!(Level { now: 50, max: 100 }),
            json!({"now":50,"max":100})
        );
    }

    #[test]
    fn only_the_edges_display_path_matches() {
        assert!(is_edge_path(
            r"\\?\DISPLAY#CRXED00#5&1a2b3c4d&0&UID4353#{e6f07b5f-ee97-4a90-b076-33f57bf4eaa7}"
        ));
        assert!(is_edge_path(r"\\?\display#crxed00#5&1&0&uid1#{e6f07b5f}"));
        for path in [
            r"\\?\DISPLAY#CRX3201#5&1&0&UID4353#{e6f07b5f-ee97-4a90-b076-33f57bf4eaa7}",
            r"\\?\DISPLAY#SAM78B6#5&1&0&UID4352#{e6f07b5f-ee97-4a90-b076-33f57bf4eaa7}",
            r"\\?\DISPLAY#CRXED001#5&1&0&UID4353#{e6f07b5f-ee97-4a90-b076-33f57bf4eaa7}",
            r"\\?\HID#CRXED00#1",
            "",
        ] {
            assert!(!is_edge_path(path), "{path}");
        }
    }

    /// The tests above replace the system calls. This one makes them, up to the
    /// point where a request would be sent. GitHub's computers have no Edge.
    #[test]
    fn looking_for_an_edge_is_safe_without_one() {
        let found = Display::find();
        if std::env::var_os("GITHUB_ACTIONS").is_some() {
            assert_eq!(found.err(), Some(MISSING));
        }
    }

    #[test]
    #[ignore = "Requires one attached XENEON EDGE. Changes each setting for a second, then puts it back. A colour can end up 1 away."]
    fn a_real_edge_takes_every_change() {
        let edge = Display::find().unwrap();
        for control in Control::ALL {
            let before = edge.read(control).unwrap();
            // A third of the range is enough to see.
            let step = before.max / 3;
            let other = if before.now + step <= before.max {
                before.now + step
            } else {
                before.now - step
            };
            let changed = edge.set(control, other);
            sleep(Duration::from_secs(1));
            // Put it back before checking anything. A failed check stops the
            // test, so the settings after it stay as they are.
            let restored = edge.set(control, before.now);
            println!("{control:?} was {before:?}, changed {changed:?}, restored {restored:?}");
            let furthest = u16::from(before.max > 100);
            assert!(changed.unwrap().now.abs_diff(other) <= furthest);
            assert!(restored.unwrap().now.abs_diff(before.now) <= furthest);
        }
    }
}
