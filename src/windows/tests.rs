use super::*;

fn testing() -> (Input, Arc<Lease>) {
    trial(Input::default())
}
fn trial(mut input: Input) -> (Input, Arc<Lease>) {
    input.sync("D", None, true, Some(true), || {}, &mut |_, _| {});
    let lease = Arc::new(Lease::default());
    lease.0.lock().unwrap().deadline = Some(Instant::now() + Duration::from_secs(30));
    input.receiver = Some(Receiver(lease.clone()));
    input.state.testing = true;
    lease.push(Update::Connected("2-4".into()), &|| {});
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
    input.sync("D", Some("2-4"), true, Some(false), || {}, &mut |_, _| {});
    (input, lease)
}
fn native(events: &mut Vec<String>) -> impl FnMut(&str, Value) {
    |name, data| {
        if name == "native_touch" {
            events.push(data["type"].as_str().unwrap().to_owned());
        }
    }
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
        |b| {
            assert_eq!(b.as_deref(), Some("2-4"));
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
    input.sync("D", Some("2-4"), true, Some(false), || {}, &mut |_, _| {});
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
    lease.0.lock().unwrap().stop("Cable removed");
    input.drain(None, &mut emit);
    assert_eq!(actions, ["down", "cancel", "down", "up", "down", "cancel"]);
    assert_eq!(confirmations, [(true, 1), (false, 0)]);
    assert!(!input.state.signal && input.state.enabled);
    assert_eq!(input.state.touches, 0);
    assert_eq!(input.state.error, "Cable removed");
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
                |bus| {
                    assert!(bus.is_none());
                    Ok(())
                },
                emit,
            ),
            _ => {
                lease.0.lock().unwrap().deadline = Some(Instant::now());
                assert!(!input.receiver.as_ref().unwrap().keep());
            }
        }
        assert_eq!(lease.check(), Err(EXPIRED));
    }
}

#[test]
fn a_stall_or_failed_save_releases_the_screen() {
    let (mut input, lease) = testing();
    for _ in 0..70 {
        frame(&lease, &[1])
    }
    // The connection closes because of the stall. Its own error comes second.
    lease.0.lock().unwrap().stop("Edge disconnected.");
    input.drain(Some(1), &mut |_, _| {});
    assert!(input.receiver.is_none());
    assert_eq!(input.state.error, "Touch queue stalled. Release and retry.");
    let (mut input, lease) = testing();
    frame(&lease, &[0, 1]);
    frame(&lease, &[]);
    input.drain(Some(1), &mut |_, _| {});
    input.select(true, |_| Err("read only".into()), &mut |_, _| {});
    assert!(lease.check().is_err());
    assert!(!input.state.enabled);
}

#[test]
fn test_cannot_start_without_panel_and_pin() {
    let mut input = Input::default();
    input.test("2-4", || {}, &mut |_, _| {});
    assert!(input.receiver.is_none());
    input.sync("", None, false, Some(true), || {}, &mut |_, _| {});
    input.test("2-4", || {}, &mut |_, _| {});
    assert!(input.receiver.is_none());
}

#[test]
fn a_silent_screen_is_released_when_the_ui_stalls() {
    let (input, lease) = testing();
    input.heartbeat();
    assert!(lease.check().is_ok());
    lease.0.lock().unwrap().last_ui_tick = Some(Instant::now() - Duration::from_secs(4));
    assert!(lease.check().is_err());
    input.heartbeat();
    assert!(
        lease.check().is_err(),
        "a late tick must not revive the lease"
    );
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
    type End = fn(&mut Session);
    let ended: [(&str, End); 3] = [
        ("Cable removed", |s| s.stop("Cable removed")),
        (EXPIRED, |s| s.deadline = Some(Instant::now())),
        (STALLED, |s| {
            s.last_ui_tick = Some(Instant::now() - Duration::from_secs(4))
        }),
    ];
    for (reason, end) in ended {
        let (mut input, lease) = live(Input::default());
        let mut events = vec![];
        frame(&lease, &[1]);
        input.drain(Some(5), &mut native(&mut events));
        frame(&lease, &[]);
        end(&mut lease.0.lock().unwrap());
        // The USB thread notices first. The UI can read the queue before that
        // thread has closed the connection, and must already know why.
        assert_eq!(lease.check(), Err(reason));
        frame(&lease, &[2]);
        input.drain(Some(5), &mut native(&mut events));
        assert_eq!(events, ["down", "cancel"]);
        assert_eq!(input.state.error, reason);
        assert!(!input.running() && !input.confirmed());
    }
}
