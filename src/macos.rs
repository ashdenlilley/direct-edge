//! Exclusive, read-only XENEON EDGE input for macOS, one finger at a time.
//! [`Reader`] owns the controller and [`Gate`] decides which contacts may act.
//!
//! The app checks the display, recovery shortcut, saved setup and UI context for
//! every connection. No OS input events, control reports, feature writes or
//! saved permission.
mod gate;
#[allow(unsafe_code)]
mod io;
mod protocol;

use std::{
    sync::{Arc, Mutex},
    thread::{self, JoinHandle},
    time::{Duration, Instant, SystemTime},
};

pub use gate::{Event, Gate, Point, TARGETS};
pub use io::usb_status;
/// The [`usb_status`] reason when no Edge is connected over USB. At login the
/// picture can come up first, so an app may wait and check again.
pub use protocol::MISSING;

type Result<T> = std::result::Result<T, &'static str>;
type Points = Vec<Point>;
const STALL: &str = "The app stopped responding. Touch returned to macOS.";
const EXPIRED: &str = "The 30-second trial ended. Touch returned to macOS.";
const STALE: &str = "Stale touch data. Lift all fingers and repeat the test.";
const MAX_AGE: Duration = Duration::from_millis(250);
const TIMEOUT: Duration = Duration::from_secs(3);
const TRIAL: Duration = Duration::from_secs(30);
const MAX_PENDING: usize = 64;

/// Checks the result of [`usb_status`] and Input Monitoring, then returns the
/// Edge's USB location for [`Reader::start`]. With `request`, macOS asks for the
/// permission if it hasn't before, so pass `true` only from a visible test
/// screen. The picture and USB touch are separate connections, so a missing
/// cable or an unsupported controller returns its reason without ever asking.
pub fn prepare(usb: Result<u32>, request: bool) -> Result<u32> {
    preflight(usb, || io::input_monitoring(request))
}

fn preflight(usb: Result<u32>, request_access: impl FnOnce() -> bool) -> Result<u32> {
    let location = usb?;
    if request_access() {
        Ok(location)
    } else {
        Err(io::PERMISSION)
    }
}

#[derive(Debug)]
pub enum Update {
    /// The Edge now belongs to this app.
    Connected,
    /// Sent every 500 ms. Ask the page for a reply, and call
    /// [`Reader::heartbeat`] only when it answers. WebKit can slow the page's
    /// own timer while another app has focus, and a frozen page can't reply.
    Ping(Instant),
    /// A kept session dropped its contacts after a stall or a bad report. The
    /// Edge still belongs to this app. Call [`Gate::rearm`], then ask for one
    /// complete tap. A finger that is still down sends no frames until it lifts.
    Rearm,
    /// Every finger currently down. Empty after a lift.
    Frame { at: Instant, contacts: Points },
    /// The trial failed or the Edge was unplugged. Touch is back with macOS.
    /// Drop the reader and show the reason.
    Lost(&'static str),
}

struct Session {
    tick: Instant,
    wall: SystemTime,
    deadline: Option<Instant>,
    boundary: Instant,
    held: Option<Instant>,
    lifted: bool,
    /// Holding the Edge without delivering contacts, until the page replies.
    paused: bool,
    /// A finger is down from before a rearm or during a pause. Ignored until
    /// it lifts.
    blocked: bool,
    stopped: bool,
    pending: Vec<Update>,
}

impl Session {
    fn new(now: Instant, resume: bool) -> Self {
        Self {
            tick: now,
            wall: SystemTime::now(),
            deadline: (!resume).then_some(now + TRIAL),
            boundary: now,
            held: None,
            lifted: false,
            paused: false,
            blocked: false,
            stopped: false,
            pending: vec![],
        }
    }

    fn check(&self, now: Instant) -> Result<()> {
        // Instant may pause over sleep on macOS. A wall-clock jump in either
        // direction also invalidates the lease rather than replaying a gesture.
        if !self.paused
            && (now.saturating_duration_since(self.tick) >= TIMEOUT
                || !self.wall.elapsed().is_ok_and(|age| age < TIMEOUT))
        {
            return Err(STALL);
        }
        if self.deadline.is_some_and(|end| now >= end) {
            return Err(EXPIRED);
        }
        let stale = self.pending.iter().any(|m| {
            matches!(m, Update::Frame { at, .. } if now.saturating_duration_since(*at) >= MAX_AGE)
        });
        if stale
            || self
                .held
                .is_some_and(|at| now.saturating_duration_since(at) >= TIMEOUT)
        {
            return Err(STALE);
        }
        Ok(())
    }

    /// Hold the session lock for a complete batch. A malformed report in a
    /// later slot must discard even a valid release queued earlier in the batch.
    fn publish(&mut self, batch: impl FnOnce(&mut Self) -> Result<()>) -> Result<bool> {
        let was_empty = self.pending.is_empty();
        if let Err(reason) = self.check(Instant::now()).and_then(|_| batch(self)) {
            let announced = self.pending.iter().any(|u| matches!(u, Update::Rearm));
            if self.rearm(reason) {
                return Ok(!announced);
            }
            self.fail(reason);
            return Err(reason);
        }
        Ok(was_empty && !self.pending.is_empty())
    }

    fn frame(&mut self, at: Instant, points: Points, now: Instant) -> Result<()> {
        self.check(now)?;
        if self.paused || self.blocked {
            self.blocked = !points.is_empty();
            return Ok(());
        }
        if at < self.boundary
            || now.saturating_duration_since(at) >= MAX_AGE
            || self.pending.len() >= MAX_PENDING
        {
            return Err(STALE);
        }
        if points.is_empty() {
            if self.held.take().is_none() {
                return Ok(());
            }
            self.lifted = true;
        } else {
            self.held = Some(at);
        }
        self.pending.push(Update::Frame {
            at,
            contacts: points,
        });
        Ok(())
    }

    fn keep(&mut self, now: Instant) -> bool {
        if self.stopped
            || self.deadline.is_none()
            || !self.lifted
            || self.held.is_some()
            // A ping carries no contact, so one still waiting can't affect the tap.
            || self.pending.iter().any(|u| !matches!(u, Update::Ping(_)))
            || self.check(now).is_err()
        {
            return false;
        }
        self.deadline = None;
        self.boundary = now;
        true
    }

    /// After Keep, a stall or a bad report must not turn the Edge back into a
    /// mouse in the middle of a game. Holds both interfaces, drops every waiting
    /// contact and returns true. A trial, an unplugged Edge or any other error
    /// still ends the session.
    fn rearm(&mut self, reason: &str) -> bool {
        if self.deadline.is_some()
            || self.stopped
            || !matches!(
                reason,
                STALE | STALL | protocol::AMBIGUOUS | protocol::INVALID | io::REPORT_ERROR
            )
        {
            return false;
        }
        self.paused |= reason == STALL;
        self.blocked |= self.held.take().is_some();
        self.lifted = false;
        self.boundary = Instant::now();
        // The app may not have seen Connected yet, and still has to answer a ping.
        self.pending
            .retain(|u| matches!(u, Update::Connected | Update::Ping(_)));
        self.pending.push(Update::Rearm);
        true
    }

    /// Keeps at most one ping waiting, however long the app is stuck.
    fn ping(&mut self, now: Instant) {
        self.pending.retain(|u| !matches!(u, Update::Ping(_)));
        self.pending.push(Update::Ping(now));
    }

    fn heartbeat(&mut self, now: Instant) {
        if !self.stopped && self.check(now).is_ok() {
            if self.paused {
                self.boundary = now;
                self.paused = false;
            }
            self.tick = now;
            self.wall = SystemTime::now();
        }
    }

    fn fail(&mut self, message: &'static str) {
        self.stopped = true;
        self.pending.clear();
        self.pending.push(Update::Lost(message));
    }
}

/// Exclusive access to the Edge until it is dropped, the trial ends or the Edge
/// is unplugged. A kept session also survives the app not responding.
pub struct Reader {
    session: Arc<Mutex<Session>>,
    worker: Option<JoinHandle<()>>,
}

impl Reader {
    /// Takes touch from macOS. `location` comes from [`prepare`], and the
    /// session fails if the Edge has moved to another port since.
    ///
    /// Pass `false` for `resume` to start a 30-second trial. Pass `true` only for
    /// a setup the user kept earlier, on the same display and location, and use it
    /// with [`Gate::resume`]. Starting never asks for permission.
    ///
    /// The worker sends Connected only after both exclusive opens succeed.
    /// `wake` runs on that worker. Use it to make the UI thread call `drain`.
    pub fn start(location: u32, resume: bool, wake: impl Fn() + Send + 'static) -> Result<Self> {
        if !io::input_monitoring(false) {
            return Err(io::PERMISSION);
        }
        let session = Arc::new(Mutex::new(Session::new(Instant::now(), resume)));
        let shared = session.clone();
        let worker = thread::Builder::new()
            .name("edge-direct".into())
            .spawn(move || {
                // io::read drops its RAII device handles before waking the host.
                if let Err(message) = io::read(&shared, location, &wake) {
                    let mut state = shared.lock().unwrap();
                    if !state.stopped {
                        state.fail(message);
                    }
                    drop(state);
                    wake();
                }
            })
            .map_err(|_| "Could not start the touch reader.")?;
        Ok(Self {
            session,
            worker: Some(worker),
        })
    }

    /// Renews the session. Call it from the page's own timer, about every
    /// 500 ms. After 3 seconds without one, a trial returns touch to macOS. A
    /// kept session ignores touch until the next heartbeat instead.
    pub fn heartbeat(&self) {
        self.session.lock().unwrap().heartbeat(Instant::now());
    }

    /// Takes everything received since the last call.
    pub fn drain(&self) -> Vec<Update> {
        let mut s = self.session.lock().unwrap();
        if !s.stopped
            && let Err(message) = s.check(Instant::now())
            && !s.rearm(message)
        {
            s.fail(message);
        }
        std::mem::take(&mut s.pending)
    }

    /// Ends the 30-second limit after a complete, drained tap. Call it only
    /// when [`Gate::can_keep`] is true, then call [`Gate::keep`].
    pub fn keep(&self) -> bool {
        self.session.lock().unwrap().keep(Instant::now())
    }
}

impl Drop for Reader {
    fn drop(&mut self) {
        self.session.lock().unwrap().stopped = true;
        // A private worker run-loop turn is bounded to 80 ms. Do not race a
        // second trial against an in-progress close of the first one.
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn video_only_connection_never_requests_input_permission() {
        for reason in [
            protocol::MISSING,
            protocol::INCOMPLETE,
            protocol::IDENTITY,
            protocol::MULTIPLE,
        ] {
            assert_eq!(
                preflight(Err(reason), || panic!("unexpected permission request")),
                Err(reason)
            );
        }
        assert_eq!(preflight(Ok(42), || false), Err(io::PERMISSION));
        assert_eq!(preflight(Ok(42), || true), Ok(42));
    }

    #[test]
    fn native_ping_does_not_extend_a_saved_sessions_lease() {
        let now = Instant::now();
        let mut s = Session::new(now, true);
        assert!(s.deadline.is_none());
        s.pending.push(Update::Ping(now));
        assert_eq!(s.check(now + TIMEOUT), Err(STALL));
        assert!(!s.keep(now));
    }

    #[test]
    fn keep_requires_completed_delivered_tap_and_cannot_repeat() {
        let now = Instant::now();
        let mut s = Session::new(now, false);
        assert!(!s.keep(now));
        s.frame(now, vec![(0, 0.2, 0.5)], now).unwrap();
        s.pending.clear();
        assert!(!s.keep(now));
        s.frame(now, vec![], now).unwrap();
        assert!(!s.keep(now));
        s.pending.clear();
        assert!(s.keep(now + Duration::from_millis(5)));
        assert!(!s.keep(now));
        assert!(s.frame(now, vec![(0, 0.2, 0.5)], now).is_err());
    }

    #[test]
    fn a_waiting_ping_does_not_block_keep_but_a_waiting_contact_does() {
        let now = Instant::now();
        let mut s = Session::new(now, false);
        s.frame(now, vec![(0, 0.2, 0.5)], now).unwrap();
        s.frame(now, vec![], now).unwrap();
        s.pending.push(Update::Ping(now));
        assert!(!s.keep(now));
        s.pending.retain(|u| matches!(u, Update::Ping(_)));
        assert!(s.keep(now));
    }

    #[test]
    fn an_early_rearm_keeps_connected_and_the_ping() {
        let mut s = Session::new(Instant::now(), true);
        s.pending.push(Update::Connected);
        s.pending.push(Update::Ping(Instant::now()));
        for _ in 0..3 {
            assert!(s.rearm(protocol::AMBIGUOUS));
        }
        assert!(matches!(
            &s.pending[..],
            [Update::Connected, Update::Ping(_), Update::Rearm]
        ));
    }

    #[test]
    fn a_kept_edge_drops_a_bad_batch_without_going_back_to_macos() {
        for cause in [
            STALE,
            protocol::AMBIGUOUS,
            protocol::INVALID,
            io::REPORT_ERROR,
        ] {
            let mut s = Session::new(Instant::now(), true);
            let tick = s.tick;
            let t = Instant::now();
            let result = s.publish(|s| {
                s.frame(t, vec![(1, 0.5, 0.4)], t)?;
                s.frame(t, vec![], t)?;
                Err(cause)
            });
            assert_eq!(result, Ok(true));
            assert!(matches!(&s.pending[..], [Update::Rearm]));
            assert!(!s.stopped && !s.lifted && s.held.is_none());
            assert_eq!(s.tick, tick, "an error must not renew the lease");
            assert!(!s.rearm("removed"));
            assert!(!Session::new(t, false).rearm(cause), "a trial still ends");
        }
    }

    #[test]
    fn a_stalled_page_pauses_a_kept_edge_without_replay_or_queue_growth() {
        let start = Instant::now();
        let mut s = Session::new(start, true);
        s.frame(start, vec![(1, 0.5, 0.4)], start).unwrap();
        s.tick = start - TIMEOUT;
        assert_eq!(s.publish(|_| Ok(())), Ok(true));
        assert!(s.paused && !s.stopped && s.held.is_none());
        for i in 0..300 {
            let t = start + Duration::from_secs(i);
            s.ping(t);
            s.frame(t, vec![(1, 0.5, 0.4)], t).unwrap();
            s.frame(t, vec![], t).unwrap();
        }
        assert!(matches!(&s.pending[..], [Update::Rearm, Update::Ping(_)]));
        let resume = start + Duration::from_secs(301);
        s.heartbeat(resume);
        assert!(!s.paused);
        let before = resume - Duration::from_millis(1);
        assert_eq!(s.frame(before, vec![], resume), Err(STALE));
        assert!(s.frame(resume, vec![], resume).is_ok());
        assert_eq!(s.pending.len(), 2);
        assert!(!Session::new(start, false).rearm(STALL));
    }

    #[test]
    fn unplugging_ends_a_paused_session() {
        let mut s = Session::new(Instant::now(), true);
        assert!(s.rearm(STALL));
        assert!(s.publish(|_| Err("removed")).is_err());
        assert!(s.stopped);
        assert!(matches!(&s.pending[..], [Update::Lost("removed")]));
    }

    /// The reader and the gate together, as an app drives them.
    struct App(Session, Gate);
    impl App {
        fn live() -> Self {
            let mut app = Self(Session::new(Instant::now(), true), Gate::resume());
            assert_eq!([app.tap(), app.tap()], [0, 1]);
            app
        }
        fn queue(&mut self, down: bool) {
            let t = Instant::now();
            let points = if down { vec![(1, 0.5, 0.4)] } else { vec![] };
            self.0.publish(|s| s.frame(t, points, t)).unwrap();
        }
        fn fail(&mut self, cause: &'static str) {
            self.0.publish(|_| Err(cause)).unwrap();
        }
        /// Returns how many taps used a control.
        fn drain(&mut self) -> usize {
            let mut used = 0;
            for update in std::mem::take(&mut self.0.pending) {
                match update {
                    Update::Rearm => {
                        self.1.rearm();
                    }
                    Update::Frame { at, contacts } => {
                        let event = self.1.frame(&contacts, at, false);
                        used += usize::from(event.is_some_and(|e| e.kind == "up" && !e.preview));
                    }
                    _ => {}
                }
            }
            used
        }
        fn scan(&mut self, down: bool) -> usize {
            self.queue(down);
            self.drain()
        }
        fn tap(&mut self) -> usize {
            self.scan(true) + self.scan(false)
        }
    }

    #[test]
    fn one_tap_is_enough_after_any_rearm() {
        type Case = (&'static str, fn(&mut App) -> usize);
        let cases: [Case; 5] = [
            ("finger still down", |app| {
                app.scan(true);
                app.fail(protocol::AMBIGUOUS);
                app.drain() + app.scan(true) + app.scan(false)
            }),
            ("lift dropped from the queue", |app| {
                app.scan(true);
                app.queue(false);
                app.fail(STALE);
                app.drain()
            }),
            ("lift during a pause", |app| {
                app.scan(true);
                app.fail(STALL);
                let used = app.drain() + app.scan(false);
                app.0.heartbeat(Instant::now());
                used
            }),
            ("finger down before the page came back", |app| {
                app.fail(STALL);
                let used = app.drain() + app.scan(true);
                app.0.heartbeat(Instant::now());
                used + app.scan(true) + app.scan(false)
            }),
            ("nothing touching", |app| {
                app.fail(protocol::INVALID);
                app.drain()
            }),
        ];
        for (name, interrupt) in cases {
            let mut app = App::live();
            assert_eq!(interrupt(&mut app), 0, "{name}: acted while interrupted");
            assert_eq!([app.tap(), app.tap()], [0, 1], "{name}");
        }
    }

    #[test]
    fn terminal_failures_discard_even_a_queued_lift() {
        let now = Instant::now();
        let mut s = Session::new(now, false);
        let result = s.publish(|s| {
            s.frame(now, vec![(0, 1., 1.)], now)?;
            s.frame(now, vec![], now)?;
            Err("removed")
        });
        assert_eq!(result, Err("removed"));
        assert!(matches!(&s.pending[..], [Update::Lost("removed")]));
        assert!(!s.keep(now));
    }

    #[test]
    fn watchdog_and_native_trial_have_independent_deadlines() {
        let now = Instant::now();
        let mut s = Session::new(now, false);
        assert_eq!(s.check(now + TIMEOUT), Err(STALL));
        s.tick = now + TRIAL;
        assert_eq!(s.check(now + TRIAL), Err(EXPIRED));
        let mut s = Session::new(now, false);
        s.frame(now, vec![(0, 0., 0.)], now).unwrap();
        assert_eq!(s.check(now + MAX_AGE), Err(STALE));
        s.pending.clear();
        s.tick = now + TIMEOUT;
        assert_eq!(s.check(now + TIMEOUT), Err(STALE));
    }
}
