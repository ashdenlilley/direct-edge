//! Prints touches from a connected Edge for up to 30 seconds, without an app.
//!
//!     cargo run --example monitor
//!
//! While it runs, tapping the Edge must not move the cursor or change focus.
//! On Windows, install the driver first. Stop early with Ctrl+C.
use std::{sync::mpsc, time::Duration};

const TICK: Duration = Duration::from_millis(250);

#[cfg(windows)]
pub fn main() -> Result<(), &'static str> {
    use direct_edge::windows::{Input, verify};

    let edge = verify()?;
    println!("Edge found: {}", edge.instance);
    println!("Tap it, also with several fingers. The cursor must stay still.");
    let (wake, woken) = mpsc::channel();
    let mut print = |name: &str, data: serde_json::Value| {
        if name == "edge_preview" {
            let percent = |axis: &str| data[axis].as_f64().unwrap_or_default() * 100.;
            println!(
                "Finger {} {} at {:.1}% across, {:.1}% down",
                data["id"],
                data["type"].as_str().unwrap_or_default(),
                percent("x"),
                percent("y")
            );
        }
    };
    let mut input = Input::default();
    input.sync("monitor", None, true, Some(true), || {}, &mut print);
    let notify = move || {
        let _ = wake.send(());
    };
    input.test(&edge.instance, notify, &mut print);
    while input.running() {
        let _ = woken.recv_timeout(TICK);
        input.heartbeat();
        input.drain(Some(1), &mut print);
    }
    println!("{}", input.status()["error"].as_str().unwrap_or_default());
    Ok(())
}

#[cfg(target_os = "macos")]
fn main() -> Result<(), &'static str> {
    use direct_edge::macos::{Reader, Update, prepare, usb_status};

    let found = usb_status()?;
    println!("Edge found. Your terminal needs Input Monitoring to read it.");
    let location = prepare(Ok(found), true)?;
    let (wake, woken) = mpsc::channel();
    let reader = Reader::start(location, false, move || {
        let _ = wake.send(());
    })?;
    loop {
        let _ = woken.recv_timeout(TICK);
        reader.heartbeat();
        for update in reader.drain() {
            match update {
                Update::Connected => println!("Connected. Tap the Edge."),
                // This trial is never kept, so it can't rearm.
                Update::Ping(_) | Update::Rearm => {}
                Update::Frame { contacts, .. } => println!("{contacts:?}"),
                Update::Lost(reason) => return Err(reason),
            }
        }
    }
}

#[cfg(not(any(windows, target_os = "macos")))]
fn main() {
    println!("Direct Edge supports Windows and macOS.");
}
