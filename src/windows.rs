//! Edge Direct for Windows. The [Direct Edge driver](DRIVER_URL) hands the whole
//! touch controller to WinUSB, Microsoft's own USB driver, so Windows never
//! makes a mouse or a touchscreen out of it. [`Input`] then opens it for one app
//! at a time.
//!
//! Contacts only reach the app's controls after a timed test on the selected
//! display. Nothing here sends input to Windows.
mod controller;
mod edge;
mod mouse;
#[cfg(windows)]
#[allow(unsafe_code)]
mod winusb;

/// Only Windows has the driver. Everything else is tested on every platform.
#[cfg(not(windows))]
mod winusb {
    use super::{Checked, DRIVER_NEEDED, controller::Found, edge::Device};

    pub fn connected(_: &str) -> Vec<Found> {
        vec![]
    }
    pub fn interface(_: &str) -> Option<String> {
        None
    }
    pub fn open(_: &str) -> Checked<Box<dyn Device>> {
        Err(DRIVER_NEEDED)
    }
}

pub use controller::{Controller, DRIVER_NEEDED, DRIVER_URL, MISSING, find, others, verify};
#[cfg(windows)]
pub use mouse::has_mouse;
pub use mouse::independent_mouse;

use edge::Device;
use serde::Serialize;
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

const EXPIRED: &str = "The 30-second test ended.";
const STALLED: &str = "The app stopped responding, so the test ended.";
const TRIAL: Duration = Duration::from_secs(30);
const TIMEOUT: Duration = Duration::from_secs(3);
const MAX_AGE: Duration = Duration::from_millis(250);
const MAX_PENDING: usize = 64;
type Checked<T> = Result<T, &'static str>;
/// Receives an event name and its payload for the app's UI.
///
/// - `edge` is the session status: `enabled`, `testing`, `ready`, `signal`,
///   `bus` (the controller in use), `touches` (total since connecting), `down`,
///   `two` and `error`.
/// - `edge_preview` is a contact to draw while the diagnostics panel is open.
/// - `native_touch` is a live contact that may use controls.
/// - `notice` is a sentence to show the user.
///
/// Contacts hold `type` (`down`, `move`, `up` or `cancel`), `id`, and `x` and
/// `y` from 0 to 1. Deliver them with [`contact_script`](crate::contact_script).
pub type Emit<'a> = &'a mut dyn FnMut(&str, Value);
type Points = Vec<(u32, f64, f64)>;

enum Update {
    Connected,
    /// A kept session is waiting for the Edge to come back.
    Lost(&'static str),
    /// Every finger currently down.
    Frame(Instant, Points),
}

struct Session {
    /// When the trial ends. A kept session has none.
    deadline: Option<Instant>,
    heartbeat: Instant,
    /// Contacts from before this never act. None while the page is silent.
    live: Option<Instant>,
    /// Waiting contacts were dropped, so a held one can no longer finish.
    skipped: bool,
    /// Whether the Edge has ever been open in this session.
    connected: bool,
    /// The reason last given for waiting, or empty while the Edge is open.
    lost: &'static str,
    /// Why the session ended. Nothing queued may act after this is set.
    stopped: Option<&'static str>,
    pending: Vec<Update>,
}
impl Session {
    /// The first reason is the useful one. Later errors only follow from it.
    fn stop(&mut self, reason: &'static str) {
        self.stopped.get_or_insert(reason);
        self.pending.clear();
    }
    fn skip(&mut self) {
        self.skipped = true;
        self.pending.retain(|u| !matches!(u, Update::Frame(..)));
    }
}

/// What the USB thread and the app's UI thread share.
struct Lease(Mutex<Session>);
impl Lease {
    fn new(trial: bool) -> Self {
        let now = Instant::now();
        Self(Mutex::new(Session {
            deadline: trial.then_some(now + TRIAL),
            heartbeat: now,
            live: Some(now),
            skipped: false,
            connected: false,
            lost: "",
            stopped: None,
            pending: vec![],
        }))
    }

    /// Runs on the USB thread even when nobody touches the Edge, so a hung page
    /// is noticed. That ends a trial. A kept session only goes quiet, because
    /// the Edge has nowhere else to send its touches.
    fn check(&self) -> Checked<()> {
        let mut s = self.0.lock().unwrap();
        let now = Instant::now();
        if now.saturating_duration_since(s.heartbeat) >= TIMEOUT {
            if s.deadline.is_some() {
                s.stop(STALLED);
            } else if s.live.take().is_some() {
                s.skip();
            }
        } else if s.deadline.is_some_and(|end| now >= end) {
            s.stop(EXPIRED);
        }
        s.stopped.map_or(Ok(()), Err)
    }

    fn heartbeat(&self) {
        // A late one must first find out that it is late.
        let _ = self.check();
        let mut s = self.0.lock().unwrap();
        let now = Instant::now();
        s.heartbeat = now;
        s.live.get_or_insert(now);
    }

    fn push(&self, update: Update, wake: &impl Fn()) {
        let mut s = self.0.lock().unwrap();
        if matches!(update, Update::Connected) {
            s.connected = true;
            s.lost = "";
        }
        if s.live.is_none() || s.pending.len() >= MAX_PENDING {
            // The app is behind. Keep what is down now, and replay nothing.
            s.skip();
            s.live = s.live.map(|_| Instant::now());
        }
        let notify = s.pending.is_empty();
        s.pending.push(update);
        drop(s);
        if notify {
            wake()
        }
    }

    /// Handles a failed connection. Returns the reason if that ends the session,
    /// or nothing if it should wait for the Edge to come back.
    fn lost(&self, reason: &'static str, wake: &impl Fn()) -> Checked<()> {
        let mut s = self.0.lock().unwrap();
        if s.deadline.is_some() || !s.connected {
            s.stop(reason);
        }
        if let Some(reason) = s.stopped {
            return Err(reason);
        }
        if s.pending.is_empty() && s.lost == reason {
            return Ok(());
        }
        s.lost = reason;
        s.pending.clear();
        s.pending.push(Update::Lost(reason));
        drop(s);
        wake();
        Ok(())
    }

    fn keep(&self) -> bool {
        let mut s = self.0.lock().unwrap();
        if s.stopped.is_some() || !s.deadline.is_some_and(|d| Instant::now() < d) {
            return false;
        }
        s.deadline = None;
        true
    }
}

struct Receiver {
    lease: Arc<Lease>,
    worker: Option<JoinHandle<()>>,
}
impl Receiver {
    fn start(
        trial: bool,
        open: impl FnMut() -> Checked<Box<dyn Device>> + Send + 'static,
        notify: impl Fn() + Send + 'static,
    ) -> Checked<Self> {
        let lease = Arc::new(Lease::new(trial));
        let shared = lease.clone();
        let worker = thread::Builder::new()
            .name("edge-direct".into())
            .spawn(move || {
                let reason = edge::run(&shared, open, &notify);
                shared.0.lock().unwrap().stop(reason);
                notify()
            })
            .map_err(|_| "Cannot start Edge Direct.")?;
        Ok(Self {
            lease,
            worker: Some(worker),
        })
    }
}
impl Drop for Receiver {
    fn drop(&mut self) {
        self.lease.0.lock().unwrap().stop(EXPIRED);
        // Wait until the Edge is closed, so the next session can open it.
        if let Some(worker) = self.worker.take() {
            worker.thread().unpark();
            let _ = worker.join();
        }
    }
}

#[derive(Default, Clone, PartialEq, Serialize)]
struct Status {
    enabled: bool,
    testing: bool,
    ready: bool,
    signal: bool,
    bus: String,
    touches: u32,
    down: u32,
    two: bool,
    error: &'static str,
}

/// One touch session. Keep it on the UI thread and pass its events to the page.
///
/// `notify` closures run on the USB thread. Use them to wake the UI thread,
/// which then calls [`drain`](Self::drain). They must not wait for it, because
/// ending a session waits for the USB thread.
pub struct Input {
    single: bool,
    panel: bool,
    state: Status,
    receiver: Option<Receiver>,
    changed: Instant,
    points: BTreeMap<u32, (f64, f64)>,
    active: u32,
    target: Option<usize>,
    display: String,
}

impl Default for Input {
    fn default() -> Self {
        Self {
            single: false,
            panel: false,
            state: Status::default(),
            receiver: None,
            changed: Instant::now(),
            points: BTreeMap::new(),
            active: 0,
            target: None,
            display: String::new(),
        }
    }
}

impl Input {
    /// A session for apps that only use taps. The default accepts up to 10
    /// fingers, for pinches and other gestures.
    ///
    /// Here a second finger cancels the first, and nothing starts again until
    /// every finger has lifted. The trial still needs two.
    pub fn single_touch() -> Self {
        Self {
            single: true,
            ..Self::default()
        }
    }
    fn send(&self, emit: Emit<'_>) {
        emit("edge", json!(self.state));
    }
    fn stop(&mut self, emit: Emit<'_>) {
        self.interrupt(emit);
        self.receiver = None;
        self.points.clear();
        self.state.testing = false;
        self.state.signal = false;
        self.state.touches = 0;
        self.state.down = 0;
        self.state.two = false;
        self.state.error = "";
        if !self.state.enabled {
            self.state.bus.clear()
        }
    }

    /// Applies the app's current state. Call it whenever one of these changes.
    ///
    /// - `display` identifies the pinned Edge. A different value ends the session.
    /// - `edge` is the [`Controller::instance`] the user chose to keep, or `None`
    ///   while direct touch is off. Connecting starts here, so call `verify()`
    ///   first.
    /// - `ready` means the app's window covers the Edge.
    /// - `panel` reports the diagnostics panel opening or closing. Closing it
    ///   ends a trial.
    pub fn sync(
        &mut self,
        display: &str,
        edge: Option<&str>,
        ready: bool,
        panel: Option<bool>,
        notify: impl Fn() + Send + 'static,
        emit: Emit<'_>,
    ) {
        let old = self.state.clone();
        let changed = self.display != display
            || old.ready != ready
            || old.enabled != edge.is_some()
            || edge.is_some_and(|id| id != old.bus);
        if changed || (old.testing && panel == Some(false)) {
            self.stop(emit);
            self.display = display.to_owned();
            self.state.ready = ready;
            self.state.enabled = edge.is_some();
            self.state.bus = edge.unwrap_or_default().to_owned();
        }
        if let Some(open) = panel {
            self.interrupt(emit);
            self.panel = open;
        }
        if ready && self.state.enabled && self.receiver.is_none() && changed {
            self.start(notify);
        }
        if self.state != old || panel.is_some() {
            self.send(emit)
        }
    }

    fn start(&mut self, notify: impl Fn() + Send + 'static) {
        let edge = self.state.bus.clone();
        let open = move || winusb::open(&edge);
        match Receiver::start(!self.state.enabled, open, notify) {
            Ok(receiver) => {
                self.receiver = Some(receiver);
                self.state.testing = !self.state.enabled;
            }
            Err(e) => self.state.error = e,
        }
    }

    /// Starts the 30-second trial on the [`Controller::instance`] that `verify()`
    /// just returned. Its contacts only appear as `edge_preview`.
    pub fn test(&mut self, edge: &str, notify: impl Fn() + Send + 'static, emit: Emit<'_>) {
        if self.panel
            && self.state.ready
            && self.receiver.is_none()
            && !self.state.enabled
            && !edge.is_empty()
        {
            self.stop(emit);
            self.state.bus = edge.to_owned();
            self.start(notify);
        }
        self.send(emit)
    }

    /// Renews the session. Call it from the page's own timer, about every
    /// 500 ms. After 3 seconds without one, a trial ends. A kept session ignores
    /// touch until the next heartbeat instead.
    pub fn heartbeat(&self) {
        if let Some(receiver) = &self.receiver {
            receiver.lease.heartbeat();
        }
    }

    /// Whether a trial is running.
    pub fn testing(&self) -> bool {
        self.state.testing
    }
    /// Whether this session holds the Edge, is opening it, or is waiting for it
    /// to come back. After Keep, an unplugged Edge or a sleeping PC doesn't end
    /// the session. `signal` is false and `error` says why until touch is back.
    pub fn running(&self) -> bool {
        self.receiver.is_some()
    }
    /// Whether a live contact has arrived since connecting. Only this proves
    /// that direct touch works.
    pub fn confirmed(&self) -> bool {
        self.state.enabled && self.state.signal && self.state.touches > 0
    }
    /// The current `edge` payload.
    pub fn status(&self) -> Value {
        json!(self.state)
    }

    /// Keeps a passed trial, or turns direct touch off.
    ///
    /// Keeping needs two fingers seen together and then lifted. The app must
    /// also check that a separate mouse clicked Keep. `save` stores the
    /// [`Controller::instance`], or `None` when turning it off. If it fails while
    /// keeping, the session ends.
    pub fn select(
        &mut self,
        enabled: bool,
        save: impl FnOnce(Option<String>) -> Result<(), String>,
        emit: Emit<'_>,
    ) {
        if enabled {
            if !(self.panel
                && self.state.ready
                && self.state.testing
                && self.state.signal
                && self.state.touches > 0
                && self.state.two
                && self.active == 0
                && self.points.is_empty()
                && self.receiver.as_ref().is_some_and(|r| r.lease.keep()))
            {
                emit(
                    "notice",
                    json!(
                        "Test with two fingers together, then lift all fingers before keeping it."
                    ),
                );
                return;
            }
            self.interrupt(emit);
            match save(Some(self.state.bus.clone())) {
                Ok(()) => {
                    self.state.enabled = true;
                    self.state.testing = false;
                    // Preview contacts never qualify as a live control gesture.
                    self.state.touches = 0;
                    self.state.two = false;
                }
                Err(e) => {
                    self.stop(emit);
                    emit("notice", json!(e))
                }
            }
        } else {
            self.stop(emit);
            match save(None) {
                Ok(()) => {
                    self.state.enabled = false;
                    self.state.bus.clear();
                }
                Err(e) => {
                    self.state.error = "Off for this session. Could not save settings.";
                    emit("notice", json!(e))
                }
            }
        }
        self.send(emit)
    }

    /// Cancels held contacts. Call it before a page or layout change, so a
    /// touch that began on one control can't finish on another.
    pub fn interrupt(&mut self, emit: Emit<'_>) {
        self.changed = Instant::now();
        self.target = None;
        for &id in self.points.keys() {
            if self.active & (1 << id) != 0 {
                self.contact("cancel", id, 0., 0., emit)
            }
        }
        self.active = 0;
    }

    /// Emits the contacts received since the last call. `target` identifies
    /// what they act on, such as a window handle. Contacts are dropped while it
    /// is `None` and cancelled when it changes mid-gesture.
    pub fn drain(&mut self, target: Option<usize>, emit: Emit<'_>) {
        let Some(receiver) = &self.receiver else {
            return;
        };
        let old = self.state.clone();
        // Read these under one lock, so a tap queued just before the session ended
        // or paused can't act afterwards.
        let (updates, skipped, live, stopped) = {
            let mut s = receiver.lease.0.lock().unwrap();
            let updates = std::mem::take(&mut s.pending);
            (updates, std::mem::take(&mut s.skipped), s.live, s.stopped)
        };
        if let Some(reason) = stopped {
            self.stop(emit);
            self.state.error = reason;
        } else {
            if skipped {
                self.interrupt(emit);
            }
            for update in updates {
                match update {
                    Update::Connected => {
                        self.state.signal = true;
                        self.state.touches = 0;
                        self.state.error = "";
                    }
                    Update::Lost(reason) => {
                        self.interrupt(emit);
                        self.points.clear();
                        self.state.signal = false;
                        self.state.touches = 0;
                        self.state.down = 0;
                        self.state.error = reason;
                    }
                    Update::Frame(at, next) => {
                        // Two single_touch rules. A finger that lands as another
                        // lifts, in one scan, still counts as a second finger.
                        // A cancelled finger blocks new ones while it stays down.
                        let mixed = self.single
                            && self.state.enabled
                            && (next.len() > 1
                                || self.active != 0
                                    && next.iter().any(|(id, ..)| !self.points.contains_key(id)));
                        let blocked = self.single && self.active == 0 && !self.points.is_empty();
                        let valid = !mixed
                            && at >= self.changed
                            && live.is_some_and(|since| at >= since)
                            && at.elapsed() < MAX_AGE
                            && target.is_some()
                            && (self.target.is_none() || self.target == target);
                        if !valid {
                            self.interrupt(emit)
                        }
                        let points: BTreeMap<_, _> =
                            next.into_iter().map(|(id, x, y)| (id, (x, y))).collect();
                        for (&id, &(x, y)) in &self.points {
                            if !points.contains_key(&id) && self.active & (1 << id) != 0 {
                                self.contact("up", id, x, y, emit);
                                self.active &= !(1 << id);
                            }
                        }
                        if valid && !blocked {
                            for (&id, &(x, y)) in &points {
                                if !self.points.contains_key(&id) {
                                    self.active |= 1 << id;
                                    self.state.touches = self.state.touches.saturating_add(1);
                                    self.contact("down", id, x, y, emit);
                                } else if self.active & (1 << id) != 0 && self.points[&id] != (x, y)
                                {
                                    self.contact("move", id, x, y, emit);
                                }
                            }
                        }
                        self.points = points;
                        self.state.down = self.points.len() as u32;
                        if self.state.testing && self.active.count_ones() >= 2 {
                            self.state.two = true;
                        }
                        self.target = if self.active == 0 { None } else { target };
                    }
                }
            }
        }
        // Outside the diagnostics panel only the first valid contact changes
        // the live indicator. Reopening the panel sends the current total.
        let mut previous = old;
        if !self.panel {
            previous.down = self.state.down;
        }
        if !self.panel && previous.touches > 0 {
            previous.touches = self.state.touches;
        }
        if previous != self.state {
            self.send(emit)
        }
    }

    fn contact(&self, kind: &str, id: u32, x: f64, y: f64, emit: Emit<'_>) {
        let data = json!({"type":kind,"id":65537+id,"x":x.min(0.999999),"y":y.min(0.999999)});
        if self.panel {
            emit("edge_preview", data.clone())
        }
        if self.state.enabled && self.state.ready {
            emit("native_touch", data)
        }
    }
}

/// Text up to the terminator of a fixed Win32 buffer.
#[cfg(windows)]
fn utf16(data: &[u16]) -> String {
    String::from_utf16_lossy(&data[..data.iter().position(|c| *c == 0).unwrap_or(data.len())])
}

#[cfg(test)]
mod tests;
#[cfg(all(test, windows))]
mod virtual_edge;
