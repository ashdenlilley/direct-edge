//! Edge Direct for Windows. A local usbipd-win share takes the whole touch
//! controller away from Windows, and [`Input`] reads it over loopback.
//!
//! Contacts only reach the app's controls after a timed test on the selected
//! display. The transport never injects Windows mouse events.
#[cfg(all(test, feature = "memory-peer"))]
mod memory_peer;
mod mouse;
mod share;
mod usbip;
#[cfg(windows)]
mod verify;

#[cfg(windows)]
pub use mouse::has_mouse;
pub use mouse::independent_mouse;
pub use share::Share;
#[cfg(windows)]
pub use verify::{UNVERIFIED, verify};

use serde::Serialize;
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

const EXPIRED: &str = "Test ended. Touch returned to Windows.";
const STALLED: &str = "The app stopped responding. Windows may receive taps again.";
type Checked<T> = Result<T, &'static str>;
/// Receives an event name and its payload for the app's UI.
///
/// - `edge` is the session status: `enabled`, `testing`, `ready`, `signal`,
///   `bus`, `touches` (total since connecting), `down`, `two` and `error`.
/// - `edge_preview` is a contact to draw while the diagnostics panel is open.
/// - `native_touch` is a live contact that may use controls.
/// - `notice` is a sentence to show the user.
///
/// Contacts hold `type` (`down`, `move`, `up` or `cancel`), `id`, and `x` and
/// `y` from 0 to 1. Deliver them with [`contact_script`](crate::contact_script).
pub type Emit<'a> = &'a mut dyn FnMut(&str, Value);
type Points = Vec<(u32, f64, f64)>;

enum Update {
    Connected(String),
    Frame(Instant, Points),
}

#[derive(Default)]
struct Session {
    deadline: Option<Instant>,
    last_ui_tick: Option<Instant>,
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
}

#[derive(Default)]
struct Lease(Mutex<Session>);
impl Lease {
    fn check(&self) -> Checked<()> {
        let mut s = self.0.lock().unwrap();
        // This runs on the USB reader even when a contact report never
        // arrives. A hung WebView or native message pump must lose its lease.
        if s.last_ui_tick
            .is_some_and(|t| t.elapsed() >= Duration::from_secs(3))
        {
            s.stop(STALLED);
        } else if s.deadline.is_some_and(|d| Instant::now() >= d) {
            s.stop(EXPIRED);
        }
        s.stopped.map_or(Ok(()), Err)
    }
    fn push(&self, item: Update, wake: &impl Fn()) {
        let mut s = self.0.lock().unwrap();
        let notify = s.pending.is_empty();
        if s.pending.len() >= 64 {
            // A stalled WebView must never replay a backlog of commands.
            s.stop("Touch queue stalled. Release and retry.");
        } else {
            s.pending.push(item);
        }
        drop(s);
        if notify {
            wake()
        }
    }
}

struct Receiver(Arc<Lease>);
impl Drop for Receiver {
    fn drop(&mut self) {
        self.0.0.lock().unwrap().stop(EXPIRED)
    }
}
impl Receiver {
    fn start(
        bus: Option<String>,
        preview: bool,
        notify: impl Fn() + Send + 'static,
    ) -> Checked<Self> {
        let lease = Arc::new(Lease::default());
        lease.0.lock().unwrap().last_ui_tick = Some(Instant::now());
        if preview {
            lease.0.lock().unwrap().deadline = Some(Instant::now() + Duration::from_secs(30));
        }
        let worker = lease.clone();
        std::thread::Builder::new()
            .name("edge-direct".into())
            .spawn(move || {
                let result = usbip::run(
                    &worker,
                    3240,
                    bus.as_deref(),
                    |id| worker.push(Update::Connected(id), &notify),
                    |points| worker.push(Update::Frame(Instant::now(), points), &notify),
                );
                let reason = result.err().unwrap_or("Edge disconnected.");
                worker.0.lock().unwrap().stop(reason);
                notify()
            })
            .map_err(|_| "Cannot start Edge Direct.")?;
        Ok(Self(lease))
    }
    fn keep(&self) -> bool {
        let mut s = self.0.0.lock().unwrap();
        if s.stopped.is_some() || !s.deadline.is_some_and(|d| Instant::now() < d) {
            return false;
        }
        s.deadline = None;
        true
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
/// which then calls [`drain`](Self::drain).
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
    /// - `bus` is the bus ID the user chose to keep, or `None` for Windows touch.
    ///   Connecting starts here, so verify the share first.
    /// - `ready` means the app's window covers the Edge.
    /// - `panel` reports the diagnostics panel opening or closing. Closing it
    ///   ends a trial.
    pub fn sync(
        &mut self,
        display: &str,
        bus: Option<&str>,
        ready: bool,
        panel: Option<bool>,
        notify: impl Fn() + Send + 'static,
        emit: Emit<'_>,
    ) {
        let old = self.state.clone();
        let changed = self.display != display
            || old.ready != ready
            || old.enabled != bus.is_some()
            || bus.is_some_and(|id| id != old.bus);
        if changed || (old.testing && panel == Some(false)) {
            self.stop(emit);
            self.display = display.to_owned();
            self.state.ready = ready;
            self.state.enabled = bus.is_some();
            self.state.bus = bus.unwrap_or_default().to_owned();
        }
        if let Some(open) = panel {
            self.interrupt(emit);
            self.panel = open;
        }
        if ready && self.state.enabled && self.receiver.is_none() && changed {
            self.start(None, notify);
        }
        if self.state != old || panel.is_some() {
            self.send(emit)
        }
    }

    fn start(&mut self, expected: Option<String>, notify: impl Fn() + Send + 'static) {
        let bus = self
            .state
            .enabled
            .then(|| self.state.bus.clone())
            .or(expected);
        match Receiver::start(bus, !self.state.enabled, notify) {
            Ok(receiver) => {
                self.receiver = Some(receiver);
                self.state.testing = !self.state.enabled;
            }
            Err(e) => self.state.error = e,
        }
    }

    /// Starts the 30-second trial on a bus ID that `verify()` just returned.
    /// Its contacts only appear as `edge_preview`.
    pub fn test(&mut self, verified_bus: &str, notify: impl Fn() + Send + 'static, emit: Emit<'_>) {
        if self.panel
            && self.state.ready
            && self.receiver.is_none()
            && !self.state.enabled
            && !verified_bus.is_empty()
        {
            self.stop(emit);
            self.start(Some(verified_bus.to_owned()), notify);
        }
        self.send(emit)
    }

    /// Renews the session. Call it from the page's own timer, about every
    /// 500 ms. After 3 seconds without one, touch returns to Windows.
    pub fn heartbeat(&self) {
        if let Some(receiver) = &self.receiver {
            receiver.0.0.lock().unwrap().last_ui_tick = Some(Instant::now());
        }
    }

    /// Whether a trial is running.
    pub fn testing(&self) -> bool {
        self.state.testing
    }
    /// Whether this session holds, or is opening, the controller.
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

    /// Keeps a passed trial, or returns touch to Windows.
    ///
    /// Keeping needs two fingers seen together and then lifted. The app must
    /// also check that a separate mouse clicked Keep. `save` stores the bus ID,
    /// or `None` on release. If it fails while keeping, touch is released.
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
                && !self.state.bus.is_empty()
                && self.receiver.as_ref().is_some_and(Receiver::keep))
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
                    self.state.error = "Released for this session. Could not save settings.";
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
        // Read both under one lock, so a tap queued just before the connection
        // ended can't act afterwards.
        let (updates, stopped) = {
            let mut session = receiver.0.0.lock().unwrap();
            (std::mem::take(&mut session.pending), session.stopped)
        };
        if let Some(reason) = stopped {
            self.stop(emit);
            self.state.error = reason;
        } else {
            for update in updates {
                match update {
                    Update::Connected(bus) => {
                        self.state.bus = bus;
                        self.state.signal = true;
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
                            && at.elapsed() < Duration::from_millis(250)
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
#[cfg(test)]
mod transport_tests;
