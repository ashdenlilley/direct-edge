//! A scripted Edge stands in for the USB device. No hardware, driver or Windows
//! input is involved.
use super::{
    edge::{LOST, PACKET},
    *,
};
use crate::hid::fixture_descriptor;
use std::{
    collections::VecDeque,
    sync::{
        atomic::{AtomicUsize, Ordering},
        mpsc,
    },
};

/// 27c0:0859, bcdDevice 0150. Three HID interfaces, touch on interrupt IN 1.
pub(super) const CONFIG: [u8; 91] = [
    9, 2, 91, 0, 3, 1, 0, 0x80, 100, 9, 4, 0, 0, 1, 3, 0, 0, 0, 9, 0x21, 0x10, 1, 0, 1, 0x22, 0xc0,
    2, 7, 5, 0x81, 3, 64, 0, 1, 9, 4, 1, 0, 2, 3, 0, 0, 0, 9, 0x21, 0x10, 1, 0x21, 1, 0x22, 38, 0,
    7, 5, 0x82, 3, 64, 0, 1, 7, 5, 2, 3, 64, 0, 1, 9, 4, 2, 0, 1, 3, 0, 0, 0, 9, 0x21, 0x10, 1, 0,
    1, 0x22, 80, 0, 7, 5, 0x83, 3, 64, 0, 1,
];
const EDGE: &str = r"USB\VID_27C0&PID_0859\AA";
pub(super) const FAR: Duration = Duration::from_secs(10);

/// What the Edge does next. Once the script runs out, its cable is pulled.
#[derive(Clone)]
enum Step {
    Quiet,
    Send(Vec<u8>),
    Do(Arc<dyn Fn() + Send + Sync>),
}
use Step::{Do, Quiet, Send as Report};

struct Fake {
    config: Vec<u8>,
    descriptor: Vec<u8>,
    maximum: Vec<u8>,
    script: VecDeque<Step>,
    written: Arc<Mutex<Vec<u8>>>,
    /// How many fakes are open, to prove that the Edge is closed in time.
    open: Arc<AtomicUsize>,
}
impl Fake {
    fn new(script: &[Step]) -> Self {
        Self {
            config: CONFIG.into(),
            descriptor: fixture_descriptor(),
            maximum: vec![10, 15],
            script: script.iter().cloned().collect(),
            written: Arc::default(),
            open: Arc::default(),
        }
    }
}
impl Drop for Fake {
    fn drop(&mut self) {
        self.open.fetch_sub(1, Ordering::SeqCst);
    }
}
impl Device for Fake {
    fn configuration(&mut self, out: &mut [u8]) -> Checked<usize> {
        let n = out.len().min(self.config.len());
        out[..n].copy_from_slice(&self.config[..n]);
        Ok(n)
    }
    fn control(&mut self, kind: u8, request: u8, value: u16, data: &mut [u8]) -> Checked<usize> {
        let reply = match (kind, request, value) {
            (0x81, 6, 0x2200) => &self.descriptor,
            (0xa1, 1, 0x030a) => &self.maximum,
            (0x21, 9, 0x0321) => {
                self.written.lock().unwrap().extend_from_slice(data);
                return Ok(data.len());
            }
            _ => panic!("unexpected request {kind:#x} {request} {value:#x}"),
        };
        let n = data.len().min(reply.len());
        data[..n].copy_from_slice(&reply[..n]);
        Ok(n)
    }
    fn read(&mut self, _: Duration) -> Checked<Option<([u8; PACKET], usize)>> {
        assert_eq!(*self.written.lock().unwrap(), [0x21, 2, 0]);
        loop {
            match self.script.pop_front().ok_or(LOST)? {
                Quiet => return Ok(None),
                Report(bytes) => {
                    let mut packet = [0; PACKET];
                    let n = bytes.len().min(PACKET);
                    packet[..n].copy_from_slice(&bytes[..n]);
                    return Ok(Some((packet, bytes.len())));
                }
                Do(action) => action(),
            }
        }
    }
}

/// One touch report. Each contact is an ID and whether that finger is down.
pub(super) fn report(contacts: &[(u8, bool)]) -> Vec<u8> {
    let mut bytes = vec![0; 54];
    bytes[0] = 0x0d;
    bytes[51..].copy_from_slice(&[1, 1, contacts.len() as u8]);
    for (i, (id, down)) in contacts.iter().enumerate() {
        bytes[1 + i * 5] = id << 4 | u8::from(*down);
    }
    bytes
}
fn scan(contacts: &[(u8, bool)]) -> Step {
    Report(report(contacts))
}

/// Runs scripted connections to the end. Returns why the session ended and what
/// it queued, with frames as finger IDs.
fn run(lease: &Lease, scripts: Vec<Fake>) -> (&'static str, Vec<String>) {
    let mut fakes = scripts.into_iter();
    let log = Mutex::new(vec![]);
    // Collect at every wake, as an app does.
    let collect = || {
        for update in std::mem::take(&mut lease.0.lock().unwrap().pending) {
            log.lock().unwrap().push(match update {
                Update::Connected => "connected".into(),
                Update::Lost(reason) => format!("lost: {reason}"),
                Update::Frame(_, points) => {
                    format!("{:?}", points.iter().map(|p| p.0).collect::<Vec<_>>())
                }
            });
        }
    };
    let open = || match fakes.next() {
        Some(fake) => {
            fake.open.fetch_add(1, Ordering::SeqCst);
            Ok(Box::new(fake) as Box<dyn Device>)
        }
        None => {
            lease.0.lock().unwrap().stop("script over");
            Err("script over")
        }
    };
    let reason = edge::run(lease, open, &collect);
    (reason, log.into_inner().unwrap())
}
fn kept() -> Lease {
    Lease::new(false)
}

#[test]
fn two_fingers_a_lift_and_an_unplugged_trial() {
    let script = [
        Quiet,
        scan(&[(2, true), (1, true)]),
        scan(&[(2, false), (1, true)]),
        scan(&[(2, false), (1, false)]),
    ];
    let (reason, log) = run(&Lease::new(true), vec![Fake::new(&script)]);
    assert_eq!(reason, LOST);
    assert_eq!(log, ["connected", "[2, 1]", "[1]", "[]"]);
}

#[test]
fn an_unknown_controller_is_never_written_to() {
    type Change = fn(&mut Fake);
    let changes: [Change; 9] = [
        |f| f.config[4] = 2,
        |f| f.config[16] = 1,
        |f| f.config[25] = 0xc1,
        |f| f.config[29] = 0x82,
        |f| f.config[38] = 1,
        |f| f.config[70] = 2,
        |f| f.config.truncate(90),
        |f| f.descriptor[3] ^= 1,
        |f| f.maximum = vec![10, 5],
    ];
    for change in changes {
        for lease in [Lease::new(true), kept()] {
            let mut fake = Fake::new(&[Quiet]);
            change(&mut fake);
            let written = fake.written.clone();
            let (reason, log) = run(&lease, vec![fake]);
            assert!(reason.contains("unknown revision"), "{reason}");
            assert!(log.is_empty() && written.lock().unwrap().is_empty());
        }
    }
}

#[test]
fn the_polling_interval_does_not_matter() {
    let mut fake = Fake::new(&[Quiet]);
    fake.config[33] = 4;
    let (_, log) = run(&Lease::new(true), vec![fake]);
    assert_eq!(log, ["connected"]);
}

#[test]
fn touches_from_before_the_connection_never_count() {
    let (down, up) = (scan(&[(1, true)]), scan(&[(1, false)]));
    // An old report, then a finger that was already resting on the panel.
    let script = [
        down.clone(),
        down.clone(),
        up.clone(),
        Quiet,
        down.clone(),
        up.clone(),
    ];
    let (_, log) = run(&Lease::new(true), vec![Fake::new(&script)]);
    assert_eq!(log, ["connected", "[1]", "[]"]);
}

#[test]
fn a_kept_edge_comes_back_after_a_bad_report_or_a_pulled_cable() {
    let (down, up) = (scan(&[(1, true)]), scan(&[(1, false)]));
    let short = Report(vec![0x0d; 20]);
    let long = Report(vec![0x0d; PACKET + 1]);
    let vanished = scan(&[(2, true)]);
    for bad in [Some(short), Some(long), Some(vanished), None] {
        let first: Vec<_> = [Quiet, down.clone()].into_iter().chain(bad).collect();
        let second = [down.clone(), Quiet, down.clone(), up.clone()];
        let scripts = vec![Fake::new(&first), Fake::new(&second)];
        let (reason, log) = run(&kept(), scripts);
        assert_eq!(reason, "script over");
        assert_eq!(log[..2], ["connected", "[1]"]);
        assert!(log[2].starts_with("lost: "), "{log:?}");
        assert_eq!(
            log[3..],
            ["connected", "[1]", "[]", &format!("lost: {LOST}")]
        );
        // A trial never reconnects.
        let (reason, log) = run(&Lease::new(true), vec![Fake::new(&first)]);
        assert!(reason != "script over" && !log.iter().any(|l| l.starts_with("lost")));
    }
}

#[test]
fn a_session_that_never_connected_says_why_at_once() {
    for lease in [Lease::new(true), kept()] {
        assert_eq!(edge::run(&lease, || Err("busy"), &|| {}), "busy");
        assert_eq!(lease.check(), Err("busy"));
    }
}

#[test]
fn waiting_for_the_edge_reports_each_reason_once() {
    let lease = kept();
    lease.push(Update::Connected, &|| {});
    let woken = AtomicUsize::new(0);
    let wake = || {
        woken.fetch_add(1, Ordering::SeqCst);
        lease.0.lock().unwrap().pending.clear();
    };
    for reason in ["gone", "gone", "gone", "busy", "busy", "gone"] {
        assert_eq!(lease.lost(reason, &wake), Ok(()));
    }
    assert_eq!(woken.into_inner(), 3);
}

/// An `Input` whose USB thread is driven by the test.
fn testing() -> (Input, Arc<Lease>) {
    trial(Input::default())
}
fn trial(mut input: Input) -> (Input, Arc<Lease>) {
    input.sync("D", None, true, Some(true), || {}, &mut |_, _| {});
    let lease = Arc::new(Lease::new(true));
    input.receiver = Some(Receiver {
        lease: lease.clone(),
        worker: None,
    });
    input.state.testing = true;
    input.state.bus = EDGE.into();
    lease.push(Update::Connected, &|| {});
    (input, lease)
}
fn frame(lease: &Lease, ids: &[u32]) {
    lease.push(
        Update::Frame(
            Instant::now(),
            ids.iter().map(|&k| (k, 0.25, 0.5)).collect(),
        ),
        &|| {},
    );
}
/// A kept session with the diagnostics panel closed.
fn live(input: Input) -> (Input, Arc<Lease>) {
    let (mut input, lease) = trial(input);
    frame(&lease, &[1, 2]);
    frame(&lease, &[]);
    input.drain(Some(5), &mut |_, _| {});
    input.select(true, |_| Ok(()), &mut |_, _| {});
    assert!(input.state.enabled && !input.testing());
    input.sync("D", Some(EDGE), true, Some(false), || {}, &mut |_, _| {});
    (input, lease)
}
fn native(events: &mut Vec<String>) -> impl FnMut(&str, Value) {
    |name, data| {
        if name == "native_touch" {
            events.push(data["type"].as_str().unwrap().to_owned());
        }
    }
}
/// Makes the page look silent for longer than the lease allows.
fn hang(lease: &Lease) {
    lease.0.lock().unwrap().heartbeat = Instant::now() - TIMEOUT;
}

#[test]
fn preview_needs_a_complete_gesture_then_reuses_the_connection() {
    let (mut input, lease) = testing();
    let mut events = vec![];
    let mut emit = |event: &str, d: Value| events.push((event.to_owned(), d));
    input.drain(Some(5), &mut emit);
    input.select(true, |_| panic!(), &mut emit);
    frame(&lease, &[1, 5]);
    input.drain(Some(5), &mut emit);
    input.select(true, |_| panic!(), &mut emit);
    frame(&lease, &[]);
    input.drain(Some(5), &mut emit);
    input.select(
        true,
        |edge| {
            assert_eq!(edge.as_deref(), Some(EDGE));
            Ok(())
        },
        &mut emit,
    );
    assert!(input.state.enabled);
    assert_eq!(
        input.state.touches, 0,
        "preview touches must not confirm live input"
    );
    assert!(lease.0.lock().unwrap().deadline.is_none());
    assert_eq!(events.iter().filter(|e| e.0 == "edge_preview").count(), 4);
    assert!(events.iter().all(|e| e.0 != "native_touch"));
    input.sync("D", Some(EDGE), true, Some(false), || {}, &mut |_, _| {});
    let mut actions = Vec::new();
    let mut confirmations = Vec::new();
    let mut emit = |name: &str, d: Value| {
        if name == "native_touch" {
            actions.push(d["type"].as_str().unwrap().to_owned())
        } else if name == "edge" {
            confirmations.push((
                d["signal"].as_bool().unwrap(),
                d["touches"].as_u64().unwrap(),
            ))
        }
    };
    for (target, ids) in [
        (None, vec![4]),
        (None, vec![]),
        (Some(1), vec![1]),
        (Some(2), vec![1]),
        (Some(2), vec![]),
        (Some(2), vec![5]),
        (Some(2), vec![]),
        (Some(2), vec![6]),
    ] {
        frame(&lease, &ids);
        input.drain(target, &mut emit);
    }
    assert_eq!(input.state.touches, 3);
    lease.0.lock().unwrap().stop("Ended");
    input.drain(None, &mut emit);
    assert_eq!(actions, ["down", "cancel", "down", "up", "down", "cancel"]);
    assert_eq!(confirmations, [(true, 1), (false, 0)]);
    assert!(!input.state.signal && input.state.enabled);
    assert_eq!(input.state.touches, 0);
    assert_eq!(input.state.error, "Ended");
    assert!(lease.check().is_err());
}

#[test]
fn trial_stops_on_panel_close_park_pin_change_cancel_or_timeout() {
    for test in 0..5 {
        let (mut input, lease) = testing();
        let emit = &mut |_: &str, _: Value| {};
        match test {
            0 => input.sync("D", None, true, Some(false), || {}, emit),
            1 => input.sync("D", None, false, None, || {}, emit),
            2 => input.sync("B", None, true, None, || {}, emit),
            3 => input.select(
                false,
                |edge| {
                    assert!(edge.is_none());
                    Ok(())
                },
                emit,
            ),
            _ => {
                lease.0.lock().unwrap().deadline = Some(Instant::now());
                assert!(!lease.keep());
            }
        }
        assert_eq!(lease.check(), Err(EXPIRED));
        assert!(test == 4 || input.state.bus.is_empty());
    }
}

#[test]
fn a_failed_save_ends_the_session() {
    let (mut input, lease) = testing();
    frame(&lease, &[0, 1]);
    frame(&lease, &[]);
    input.drain(Some(1), &mut |_, _| {});
    input.select(true, |_| Err("read only".into()), &mut |_, _| {});
    assert!(lease.check().is_err());
    assert!(!input.state.enabled && !input.running());
}

#[test]
fn test_cannot_start_without_panel_and_pin() {
    let mut input = Input::default();
    input.test(EDGE, || {}, &mut |_, _| {});
    assert!(input.receiver.is_none());
    input.sync("", None, false, Some(true), || {}, &mut |_, _| {});
    input.test(EDGE, || {}, &mut |_, _| {});
    assert!(input.receiver.is_none());
    input.sync("D", None, true, None, || {}, &mut |_, _| {});
    input.test("", || {}, &mut |_, _| {});
    assert!(input.receiver.is_none());
}

#[test]
fn a_trial_ends_when_the_page_hangs() {
    let (input, lease) = testing();
    input.heartbeat();
    assert!(lease.check().is_ok());
    hang(&lease);
    // Even if the page wakes up before the USB thread notices.
    input.heartbeat();
    assert_eq!(lease.check(), Err(STALLED));
}

#[test]
fn a_kept_session_pauses_while_the_page_hangs_and_one_tap_is_enough_after() {
    type Interrupt = fn(&mut Input, &Lease, &mut Vec<String>);
    let cases: [(&str, Interrupt); 5] = [
        ("nothing touching", |_, _, _| {}),
        ("finger still down", |_, lease, _| frame(lease, &[1])),
        ("lifted unseen", |_, lease, _| {
            for _ in 0..200 {
                frame(lease, &[1]);
                frame(lease, &[]);
            }
            assert!(lease.0.lock().unwrap().pending.len() <= 1);
        }),
        ("still drawing", |input, lease, events| {
            frame(lease, &[1]);
            input.drain(Some(5), &mut native(events));
            frame(lease, &[]);
            input.drain(Some(5), &mut native(events));
        }),
        ("tapped again", |input, lease, events| {
            for ids in [&[][..], &[1], &[], &[2]] {
                frame(lease, ids);
                input.drain(Some(5), &mut native(events));
            }
        }),
    ];
    for (name, during) in cases {
        for held in [true, false] {
            let (mut input, lease) = live(Input::default());
            let mut events = vec![];
            if held {
                frame(&lease, &[1]);
                input.drain(Some(5), &mut native(&mut events));
            }
            hang(&lease);
            assert_eq!(lease.check(), Ok(()));
            during(&mut input, &lease, &mut events);
            input.heartbeat();
            for ids in [&[][..], &[3], &[]] {
                frame(&lease, ids);
                input.drain(Some(5), &mut native(&mut events));
            }
            let expected = ["down", "cancel", "down", "up"];
            assert_eq!(events, expected[if held { 0 } else { 2 }..], "{name}");
            assert!(input.confirmed());
        }
    }
}

#[test]
fn a_backlog_is_dropped_without_ending_the_session() {
    let (mut input, lease) = live(Input::default());
    let mut events = vec![];
    for _ in 0..500 {
        frame(&lease, &[1]);
        frame(&lease, &[]);
    }
    frame(&lease, &[1]);
    assert!(lease.0.lock().unwrap().pending.len() <= MAX_PENDING);
    lease.0.lock().unwrap().skip();
    frame(&lease, &[1]);
    input.drain(Some(5), &mut native(&mut events));
    frame(&lease, &[]);
    input.drain(Some(5), &mut native(&mut events));
    for ids in [&[1][..], &[]] {
        frame(&lease, ids);
        input.drain(Some(5), &mut native(&mut events));
    }
    assert!(input.running());
    assert_eq!(
        events,
        ["down", "up"],
        "only the tap after the backlog acts"
    );
}

#[test]
fn an_unplugged_edge_cancels_a_held_control_and_comes_back() {
    let (mut input, lease) = live(Input::default());
    let mut events = vec![];
    frame(&lease, &[1]);
    input.drain(Some(5), &mut native(&mut events));
    assert!(input.confirmed());
    frame(&lease, &[]);
    lease.lost(LOST, &|| {}).unwrap();
    input.drain(Some(5), &mut native(&mut events));
    assert_eq!(events, ["down", "cancel"]);
    assert!(input.running() && !input.confirmed() && !input.state.signal);
    assert_eq!(input.state.error, LOST);
    lease.push(Update::Connected, &|| {});
    frame(&lease, &[1]);
    frame(&lease, &[]);
    input.drain(Some(5), &mut native(&mut events));
    assert_eq!(events[2..], ["down", "up"]);
    assert!(input.confirmed() && input.state.error.is_empty());
}

#[test]
fn ending_a_session_closes_the_edge_first_and_never_waits_out_a_retry() {
    let open = Arc::new(AtomicUsize::new(0));
    for script in [vec![Quiet; 1_000_000], vec![Quiet]] {
        let (wake, woken) = mpsc::channel();
        let count = open.clone();
        let start = move || {
            assert_eq!(count.fetch_add(1, Ordering::SeqCst), 0, "opened twice");
            let mut fake = Fake::new(&script);
            fake.open = count.clone();
            Ok(Box::new(fake) as Box<dyn Device>)
        };
        let notify = move || {
            let _ = wake.send(());
        };
        let receiver = Receiver::start(false, start, notify).unwrap();
        // Connected, and for the short script also waiting for the Edge.
        woken.recv_timeout(FAR).unwrap();
        thread::sleep(Duration::from_millis(20));
        let started = Instant::now();
        drop(receiver);
        assert_eq!(open.load(Ordering::SeqCst), 0);
        assert!(started.elapsed() < Duration::from_millis(400));
    }
}

#[test]
fn a_slept_pc_reconnects() {
    // Reads normally return within one tick. This one takes as long as a nap.
    let nap = Do(Arc::new(|| thread::sleep(Duration::from_millis(2100))));
    let scripts = vec![
        Fake::new(&[Quiet, nap, Quiet, scan(&[(1, true)])]),
        Fake::new(&[Quiet, scan(&[(1, true)])]),
    ];
    let (_, log) = run(&kept(), scripts);
    let lost = format!("lost: {LOST}");
    assert_eq!(log, ["connected", &lost, "connected", "[1]", &lost]);
}

#[test]
fn one_finger_or_a_cancelled_hold_cannot_authorize_direct_input() {
    let (mut input, lease) = testing();
    frame(&lease, &[1]);
    frame(&lease, &[]);
    input.drain(Some(1), &mut |_, _| {});
    input.select(true, |_| panic!(), &mut |_, _| {});
    assert!(input.testing());
    frame(&lease, &[1, 2]);
    input.drain(Some(1), &mut |_, _| {});
    input.interrupt(&mut |_, _| {});
    input.select(true, |_| panic!(), &mut |_, _| {});
    assert!(input.testing());
}

#[test]
fn two_live_fingers_work_by_default() {
    let (mut input, lease) = live(Input::default());
    let mut events = vec![];
    // A pinch, then a new finger while a cancelled one is still resting.
    for ids in [&[1][..], &[1, 2], &[2], &[]] {
        frame(&lease, ids);
        input.drain(Some(5), &mut native(&mut events));
    }
    assert_eq!(events, ["down", "down", "up", "up"]);
    events.clear();
    frame(&lease, &[1]);
    input.drain(Some(5), &mut native(&mut events));
    input.interrupt(&mut native(&mut events));
    for ids in [&[1, 2][..], &[1], &[]] {
        frame(&lease, ids);
        input.drain(Some(5), &mut native(&mut events));
    }
    assert_eq!(events, ["down", "cancel", "down", "up"]);
}

#[test]
fn single_touch_needs_a_full_lift_after_a_second_finger_or_a_cancel() {
    for (interrupt, next) in [
        (true, &[2][..]),
        (true, &[1, 2]),
        (false, &[1, 2]),
        (false, &[2]),
    ] {
        let (mut input, lease) = live(Input::single_touch());
        let mut events = vec![];
        frame(&lease, &[1]);
        input.drain(Some(5), &mut native(&mut events));
        if interrupt {
            input.interrupt(&mut native(&mut events));
        }
        // The first lift must not act. Swapping fingers while the screen is
        // still touched must not start another tap.
        for ids in [next, &[2], &[3], &[], &[4], &[]] {
            frame(&lease, ids);
            input.drain(Some(5), &mut native(&mut events));
        }
        assert_eq!(events, ["down", "cancel", "down", "up"]);
        assert!(input.running() && lease.check().is_ok());
    }
}

#[test]
fn a_lift_still_queued_when_the_session_ends_never_acts() {
    let (mut input, lease) = live(Input::default());
    let mut events = vec![];
    frame(&lease, &[1]);
    input.drain(Some(5), &mut native(&mut events));
    frame(&lease, &[]);
    // The USB thread stops first. The UI can read the queue before that thread
    // has closed the Edge, and must already know why.
    lease.0.lock().unwrap().stop("Ended");
    assert_eq!(lease.check(), Err("Ended"));
    frame(&lease, &[2]);
    lease.0.lock().unwrap().stop("A later error");
    input.drain(Some(5), &mut native(&mut events));
    assert_eq!(events, ["down", "cancel"]);
    assert_eq!(input.state.error, "Ended");
    assert!(!input.running() && !input.confirmed());
}
