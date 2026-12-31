//! The conversation with the Edge's touch controller, whatever carries it.
//! In an app that is WinUSB. The tests use a script, so they need no hardware.
use super::{Checked, Lease, Update};
use crate::hid::Digitizer;
use std::{
    thread,
    time::{Duration, Instant},
};

/// The longest wait for a touch. It paces the lease checks and bounds how long
/// closing a session can take.
const TICK: Duration = Duration::from_millis(80);
/// Longest packet on the touch endpoint. Reports are shorter.
pub(super) const PACKET: usize = 64;
const RETRY: Duration = Duration::from_millis(500);
/// Reads never pause this long unless the PC slept.
const SLEPT: Duration = Duration::from_secs(2);
const DEVICE: &str = "This Edge has an unknown revision. Direct Edge can't read it yet.";
pub(super) const LOST: &str = "Edge disconnected. Check its USB cable.";

pub(super) trait Device {
    /// The descriptor of the active USB configuration.
    fn configuration(&mut self, out: &mut [u8]) -> Checked<usize>;
    /// One control request on endpoint 0: request type, request and value.
    /// `data` is sent or filled in, depending on the type.
    fn control(&mut self, kind: u8, request: u8, value: u16, data: &mut [u8]) -> Checked<usize>;
    /// Returns the next touch packet and its length as soon as it arrives, or
    /// `None` if nothing did within `wait`.
    fn read(&mut self, wait: Duration) -> Checked<Option<([u8; PACKET], usize)>>;
}

/// Checks that this is the one controller we know, then turns on multi-touch.
fn attach(device: &mut dyn Device) -> Checked<Digitizer> {
    let mut config = [0; 91];
    // Recognise this panel's three HID interfaces before writing anything. How
    // often to poll says nothing about that, and usbip-win2 changes it in the
    // test with a virtual Edge.
    if device.configuration(&mut config)? != config.len()
        || config[..6] != [9, 2, 91, 0, 3, 1]
        || config[9..17] != [9, 4, 0, 0, 1, 3, 0, 0]
        || config[18..20] != [9, 0x21]
        || config[23..27] != [1, 0x22, 0xc0, 2]
        || config[27..33] != [7, 5, 0x81, 3, 64, 0]
        || config[34..42] != [9, 4, 1, 0, 2, 3, 0, 0]
        || config[66..74] != [9, 4, 2, 0, 1, 3, 0, 0]
    {
        return Err(DEVICE);
    }
    let mut descriptor = [0; 704];
    if device.control(0x81, 6, 0x2200, &mut descriptor)? != descriptor.len() {
        return Err(DEVICE);
    }
    let digitizer = Digitizer::parse(&descriptor).map_err(|_| DEVICE)?;
    let mut maximum = [0; 2];
    if device.control(0xa1, 1, 0x030a, &mut maximum)? != 2 || maximum != [10, 15] {
        return Err(DEVICE);
    }
    // HID Device Configuration, absolute multi-touch mode, identifier 0.
    device.control(0x21, 9, 0x0321, &mut [0x21, 2, 0])?;
    Ok(digitizer)
}

/// Reads one connection until it fails or the session ends.
fn read(device: &mut dyn Device, lease: &Lease, wake: &impl Fn()) -> Checked<()> {
    let mut digitizer = attach(device)?;
    lease.check()?;
    lease.push(Update::Connected, wake);
    // The controller can hold a report from before this connection, and a finger
    // may already rest on the panel. Neither is a new touch, so nothing counts
    // until the panel has been quiet for one tick.
    let mut quiet = false;
    let mut awake = Instant::now();
    loop {
        let packet = device.read(TICK)?;
        lease.check()?;
        // The controller forgets multi-touch mode when it loses power, and
        // Windows can keep the connection open across that. Start again. On
        // Windows, `Instant` also counts the time asleep.
        if awake.elapsed() >= SLEPT {
            return Err(LOST);
        }
        awake = Instant::now();
        match packet {
            None => quiet = true,
            Some((packet, length)) if quiet => {
                let at = Instant::now();
                let report = packet.get(..length).ok_or(LOST)?;
                if let Some(points) = digitizer.report(report)? {
                    lease.push(Update::Frame(at, points), wake);
                }
            }
            Some(_) => {}
        }
    }
}

/// Runs a whole session on the calling thread and returns why it ended.
///
/// A trial ends with its connection. A kept session waits for the same Edge to
/// come back, because Windows can't use its touch in the meantime.
pub(super) fn run(
    lease: &Lease,
    mut open: impl FnMut() -> Checked<Box<dyn Device>>,
    wake: &impl Fn(),
) -> &'static str {
    loop {
        // The device closes at the end of this statement, before anything waits.
        let result = open().and_then(|mut device| read(&mut *device, lease, wake));
        let reason = result.err().unwrap_or(LOST);
        if let Err(reason) = lease.lost(reason, wake) {
            return reason;
        }
        // Dropping the session unparks this thread.
        thread::park_timeout(RETRY);
        if let Err(reason) = lease.check() {
            return reason;
        }
    }
}
