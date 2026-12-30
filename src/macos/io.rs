//! All IOKit handles and callbacks stay on a private run loop. The manager
//! enumerates independently so it cannot implicitly open another device.
use super::{
    MAX_PENDING, Result, Session, Update,
    protocol::{self, IDENTITY, Interface, Source},
};
use std::{
    cell::{Cell, RefCell, UnsafeCell},
    ffi::{CStr, c_char, c_void},
    ptr::{from_ref, null},
    sync::Mutex,
    time::{Duration, Instant},
};

type Ref = *const c_void;
type Context = *mut c_void;
type ReportFn = unsafe extern "C" fn(Context, i32, Ref, u32, u32, *mut u8, isize, u64);
type RemovalFn = unsafe extern "C" fn(Context, i32, Ref);
const SEIZE: u32 = 1;
const INDEPENDENT_DEVICES: u32 = 8;
const LISTEN: u32 = 1;
pub const PERMISSION: &str =
    "Enable this app in Privacy & Security → Input Monitoring, then reopen it.";
const BUSY: &str = "Edge touch is busy. Close other touch clients and retry.";
const UNAVAILABLE: &str = "Cannot open Edge touch. Check Input Monitoring and other touch clients.";
const DISCONNECTED: &str = "The Edge connection changed. Stop tapping and retry.";
pub(super) const REPORT_ERROR: &str =
    "Interrupted or invalid Edge input. Lift all fingers and retry.";

// IOKit/IOReturn.h. Only classify documented errors. An unexpected return
// must never be treated as permission to continue in non-exclusive mode.
fn opened(result: i32) -> Result<()> {
    match result as u32 {
        0 => Ok(()),
        0xe00002c1 | 0xe00002e2 => Err(PERMISSION), // not privileged / not permitted
        0xe00002c5 | 0xe00002d5 => Err(BUSY),       // exclusive access / busy
        0xe00002c0 => Err(DISCONNECTED),            // no device
        _ => Err(UNAVAILABLE),
    }
}

#[repr(C)]
#[derive(Default)]
struct Timebase {
    numer: u32,
    denom: u32,
}

#[link(name = "IOKit", kind = "framework")]
unsafe extern "C" {
    fn IOHIDCheckAccess(kind: u32) -> u32;
    fn IOHIDRequestAccess(kind: u32) -> bool;
    fn IOHIDManagerCreate(allocator: Ref, options: u32) -> Ref;
    fn IOHIDManagerSetDeviceMatching(manager: Ref, filter: Ref);
    fn IOHIDManagerScheduleWithRunLoop(manager: Ref, run: Ref, mode: Ref);
    fn IOHIDManagerUnscheduleFromRunLoop(manager: Ref, run: Ref, mode: Ref);
    fn IOHIDManagerOpen(manager: Ref, options: u32) -> i32;
    fn IOHIDManagerClose(manager: Ref, options: u32) -> i32;
    fn IOHIDManagerCopyDevices(manager: Ref) -> Ref;
    fn IOHIDDeviceGetProperty(device: Ref, key: Ref) -> Ref;
    fn IOHIDDeviceOpen(device: Ref, options: u32) -> i32;
    fn IOHIDDeviceClose(device: Ref, options: u32) -> i32;
    fn IOHIDDeviceRegisterRemovalCallback(device: Ref, callback: Option<RemovalFn>, ctx: Context);
    fn IOHIDDeviceRegisterInputReportWithTimeStampCallback(
        device: Ref,
        buf: *mut u8,
        len: isize,
        callback: Option<ReportFn>,
        ctx: Context,
    );
    fn IOHIDDeviceScheduleWithRunLoop(device: Ref, run: Ref, mode: Ref);
    fn IOHIDDeviceUnscheduleFromRunLoop(device: Ref, run: Ref, mode: Ref);
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    static kCFRunLoopDefaultMode: Ref;
    static kCFTypeDictionaryKeyCallBacks: c_void;
    static kCFTypeDictionaryValueCallBacks: c_void;
    fn CFRelease(value: Ref);
    fn CFGetTypeID(value: Ref) -> usize;
    fn CFEqual(a: Ref, b: Ref) -> u8;
    fn CFStringCreateWithCString(allocator: Ref, text: *const c_char, encoding: u32) -> Ref;
    fn CFDictionaryCreate(
        allocator: Ref,
        keys: *const Ref,
        values: *const Ref,
        count: isize,
        key_callbacks: Ref,
        value_callbacks: Ref,
    ) -> Ref;
    fn CFNumberCreate(allocator: Ref, kind: isize, value: Ref) -> Ref;
    fn CFNumberGetTypeID() -> usize;
    fn CFNumberGetValue(number: Ref, kind: isize, dest: Context) -> u8;
    fn CFDataGetTypeID() -> usize;
    fn CFDataGetLength(data: Ref) -> isize;
    fn CFDataGetBytePtr(data: Ref) -> *const u8;
    fn CFSetGetCount(set: Ref) -> isize;
    fn CFSetGetValues(set: Ref, values: *mut Ref);
    fn CFRunLoopGetCurrent() -> Ref;
    fn CFRunLoopRunInMode(mode: Ref, seconds: f64, return_after_source: u8) -> i32;
    fn mach_absolute_time() -> u64;
    fn mach_timebase_info(info: *mut Timebase) -> i32;
}

/// Only the visible calibration screen may request ListenEvent. Never
/// request Accessibility or post-event access.
pub fn input_monitoring(request: bool) -> bool {
    // SAFETY: kIOHIDRequestTypeListenEvent = 1, granted = 0, unknown = 2.
    unsafe {
        match IOHIDCheckAccess(LISTEN) {
            0 => true,
            2 if request => IOHIDRequestAccess(LISTEN) && IOHIDCheckAccess(LISTEN) == 0,
            _ => false,
        }
    }
}

// Only for Create/Copy-rule references. Borrowed Get results are not owned.
struct Owned(Ref);
impl Owned {
    fn new(value: Ref) -> Result<Self> {
        if value.is_null() {
            Err(IDENTITY)
        } else {
            Ok(Self(value))
        }
    }
    fn string(text: &CStr) -> Result<Self> {
        // SAFETY: valid nul-terminated UTF-8.
        Self::new(unsafe { CFStringCreateWithCString(null(), text.as_ptr(), 0x08000100) })
    }
    fn number(n: u32) -> Result<Self> {
        let n = i64::from(n);
        // SAFETY: kCFNumberSInt64Type copies exactly this i64.
        Self::new(unsafe { CFNumberCreate(null(), 4, (&raw const n).cast()) })
    }
}
impl Drop for Owned {
    fn drop(&mut self) {
        // SAFETY: this wrapper owns one reference.
        unsafe { CFRelease(self.0) }
    }
}

struct Manager {
    manager: Owned,
    run: Ref,
}
impl Manager {
    // Matching populates a metadata snapshot without opening the manager
    // or its devices. Keep discovery separate from exclusive capture.
    fn discover() -> Result<Owned> {
        let keys = [Owned::string(c"VendorID")?, Owned::string(c"ProductID")?];
        let values = [Owned::number(protocol::VID)?, Owned::number(protocol::PID)?];
        // SAFETY: the CF dictionary retains both pairs. All handles are
        // thread-local. Independent mode leaves device lifetime to Device.
        unsafe {
            let filter = Owned::new(CFDictionaryCreate(
                null(),
                [keys[0].0, keys[1].0].as_ptr(),
                [values[0].0, values[1].0].as_ptr(),
                2,
                &raw const kCFTypeDictionaryKeyCallBacks,
                &raw const kCFTypeDictionaryValueCallBacks,
            ))?;
            let manager = Owned::new(IOHIDManagerCreate(null(), INDEPENDENT_DEVICES))?;
            IOHIDManagerSetDeviceMatching(manager.0, filter.0);
            Ok(manager)
        }
    }
    fn start() -> Result<Self> {
        let manager = Self::discover()?;
        // SAFETY: created on the worker thread, unscheduled in Drop there.
        unsafe {
            let run = CFRunLoopGetCurrent();
            IOHIDManagerScheduleWithRunLoop(manager.0, run, kCFRunLoopDefaultMode);
            let m = Self { manager, run };
            opened(IOHIDManagerOpen(m.manager.0, 0))?;
            Ok(m)
        }
    }
    fn snapshot(manager: &Owned) -> Result<Owned> {
        // SAFETY: the manager is live. Copy returns a retained CFSet.
        Owned::new(unsafe { IOHIDManagerCopyDevices(manager.0) }).map_err(|_| protocol::MISSING)
    }
}
impl Drop for Manager {
    fn drop(&mut self) {
        // SAFETY: balance registration on the originating run loop before CFRelease.
        unsafe {
            IOHIDManagerUnscheduleFromRunLoop(self.manager.0, self.run, kCFRunLoopDefaultMode);
            IOHIDManagerClose(self.manager.0, 0);
        }
    }
}

fn metadata(device: Ref) -> Result<Interface> {
    // SAFETY: device is retained by the unchanged snapshot for this call.
    // Borrowed property values are read immediately with type/length checks.
    unsafe {
        let property = |name: &CStr| -> Result<Ref> {
            let key = Owned::string(name)?;
            let value = IOHIDDeviceGetProperty(device, key.0);
            if value.is_null() {
                Err(IDENTITY)
            } else {
                Ok(value)
            }
        };
        let number = |name: &CStr| -> Result<u32> {
            let value = property(name)?;
            let mut n = 0i64;
            if CFGetTypeID(value) != CFNumberGetTypeID()
                || CFNumberGetValue(value, 4, (&raw mut n).cast()) == 0
            {
                return Err(IDENTITY);
            }
            // USB location identifiers are opaque 32-bit values. CFNumber
            // may sign-extend a controller whose location has bit 31 set.
            if name == c"LocationID" && n < 0 {
                return i32::try_from(n).map(|v| v as u32).map_err(|_| IDENTITY);
            }
            u32::try_from(n).map_err(|_| IDENTITY)
        };
        let usage = (number(c"PrimaryUsagePage")?, number(c"PrimaryUsage")?);
        let descriptor = if usage == (0xff0a, 255) {
            vec![]
        } else {
            let raw = property(c"ReportDescriptor")?;
            if CFGetTypeID(raw) != CFDataGetTypeID() {
                return Err(IDENTITY);
            }
            let length = CFDataGetLength(raw);
            let bytes = CFDataGetBytePtr(raw);
            if !(1..=1024).contains(&length) || bytes.is_null() {
                return Err(IDENTITY);
            }
            std::slice::from_raw_parts(bytes, length as usize).to_vec()
        };
        Ok(Interface {
            vid: number(c"VendorID")?,
            pid: number(c"ProductID")?,
            location: number(c"LocationID")?,
            usb: CFEqual(property(c"Transport")?, Owned::string(c"USB")?.0) != 0,
            usage,
            descriptor,
        })
    }
}

// Retain one immutable snapshot for as long as any of its devices are in use.
struct Controller {
    snapshot: Owned,
    devices: Vec<Ref>,
    pair: protocol::Pair,
    location: u32,
}
fn controller(manager: &Owned) -> Result<Controller> {
    let snapshot = Manager::snapshot(manager)?;
    // SAFETY: the retained CFSet owns every handle copied below.
    let count = unsafe { CFSetGetCount(snapshot.0) };
    match count {
        0 => return Err(protocol::MISSING),
        1..=3 => {}
        _ => return Err(protocol::MULTIPLE),
    }
    let mut devices = vec![null(); count as usize];
    // SAFETY: the buffer has one slot per device in the immutable snapshot.
    unsafe { CFSetGetValues(snapshot.0, devices.as_mut_ptr()) };
    let interfaces = devices
        .iter()
        .copied()
        .map(metadata)
        .collect::<Result<Vec<_>>>()?;
    let pair = protocol::identify(&interfaces)?;
    Ok(Controller {
        snapshot,
        devices,
        pair,
        location: interfaces[0].location,
    })
}

/// Finds the Edge and returns its USB location, or the reason it can't be used.
///
/// Passive Settings diagnostic. Never requests Input Monitoring, schedules a
/// run loop, registers a callback or opens a device. A trial repeats all checks
/// against its own fresh snapshot before exclusive access.
pub fn usb_status() -> Result<u32> {
    controller(&Manager::discover()?).map(|device| device.location)
}

struct Packet {
    source: Source,
    id: u32,
    timestamp: u64,
    bytes: Vec<u8>,
}
#[derive(Default)]
struct Inbox {
    removed: Cell<bool>,
    invalid: Cell<bool>,
    pending: RefCell<Vec<Packet>>,
}
struct Channel<'a> {
    source: Source,
    inbox: &'a Inbox,
    buffer: UnsafeCell<[u8; 64]>,
}
impl<'a> Channel<'a> {
    fn new(source: Source, inbox: &'a Inbox) -> Self {
        Self {
            source,
            inbox,
            buffer: UnsafeCell::new([0; 64]),
        }
    }
    fn context(&self) -> Context {
        from_ref(self).cast_mut().cast()
    }
}
unsafe extern "C" fn removed(ctx: Context, _: i32, _: Ref) {
    // SAFETY: the borrowed channel outlives its callbacks on this private run loop.
    unsafe { (*ctx.cast::<Channel>()).inbox.removed.set(true) }
}
unsafe extern "C" fn report(
    ctx: Context,
    result: i32,
    _: Ref,
    kind: u32,
    id: u32,
    bytes: *mut u8,
    length: isize,
    timestamp: u64,
) {
    // SAFETY: the callback and buffer share the enclosing device registration
    // lifetime. Copy only validated bytes before the run loop returns.
    let channel = unsafe { &*ctx.cast::<Channel>() };
    let inbox = channel.inbox;
    let Ok(mut pending) = inbox.pending.try_borrow_mut() else {
        inbox.invalid.set(true);
        return;
    };
    if result != 0
        || kind != 0
        || bytes.is_null()
        || !(1..=64).contains(&length)
        || pending.len() >= MAX_PENDING
    {
        inbox.invalid.set(true);
        return;
    }
    let bytes = unsafe { std::slice::from_raw_parts(bytes, length as usize) }.to_vec();
    pending.push(Packet {
        source: channel.source,
        id,
        timestamp,
        bytes,
    });
}

struct Device<'a> {
    device: Ref,
    run: Ref,
    channel: &'a Channel<'a>,
    _snapshot: &'a Owned,
}
impl<'a> Device<'a> {
    fn seize(device: Ref, channel: &'a Channel<'a>, run: Ref, snapshot: &'a Owned) -> Result<Self> {
        // SAFETY: snapshot retains this device. Both the pointer and the
        // preallocated buffer are stable until Drop unregisters the callbacks.
        unsafe {
            opened(IOHIDDeviceOpen(device, SEIZE))?;
            let ctx = channel.context();
            IOHIDDeviceRegisterRemovalCallback(device, Some(removed), ctx);
            IOHIDDeviceRegisterInputReportWithTimeStampCallback(
                device,
                channel.buffer.get().cast(),
                64,
                Some(report),
                ctx,
            );
            IOHIDDeviceScheduleWithRunLoop(device, run, kCFRunLoopDefaultMode);
        }
        Ok(Self {
            device,
            run,
            channel,
            _snapshot: snapshot,
        })
    }
}
impl Drop for Device<'_> {
    fn drop(&mut self) {
        // SAFETY: these calls all run on the same thread, outside any callback.
        unsafe {
            IOHIDDeviceUnscheduleFromRunLoop(self.device, self.run, kCFRunLoopDefaultMode);
            // IOKit identifies registrations by their original context.
            let ctx = self.channel.context();
            IOHIDDeviceRegisterRemovalCallback(self.device, None, ctx);
            IOHIDDeviceRegisterInputReportWithTimeStampCallback(
                self.device,
                self.channel.buffer.get().cast(),
                64,
                None,
                ctx,
            );
            IOHIDDeviceClose(self.device, SEIZE);
        }
    }
}

fn time_of(timestamp: u64, base: &Timebase) -> Result<Instant> {
    let now = Instant::now();
    // SAFETY: Mach's monotonic timestamp uses the same units as IOHID reports.
    let ticks = unsafe { mach_absolute_time() }
        .checked_sub(timestamp)
        .ok_or(REPORT_ERROR)?;
    let ns = ticks
        .checked_mul(u64::from(base.numer))
        .ok_or(REPORT_ERROR)?
        / u64::from(base.denom);
    now.checked_sub(Duration::from_nanos(ns))
        .ok_or(REPORT_ERROR)
}

pub(super) fn read(session: &Mutex<Session>, expected: u32, wake: &impl Fn()) -> Result<()> {
    let mut base = Timebase::default();
    // SAFETY: the timebase structure consists of two writable u32s.
    if unsafe { mach_timebase_info(&mut base) } != 0 || base.numer == 0 || base.denom == 0 {
        return Err(REPORT_ERROR);
    }
    // Keep the callback contexts and report buffers alive through final CFRelease.
    let inbox = Inbox::default();
    let mouse = Channel::new(Source::Mouse, &inbox);
    let touch = Channel::new(Source::Touch, &inbox);
    let manager = Manager::start()?;
    let Controller {
        snapshot,
        devices,
        mut pair,
        location,
    } = controller(&manager.manager)?;
    if location != expected {
        return Err(DISCONNECTED);
    }
    {
        let state = session.lock().unwrap();
        if state.stopped {
            return Ok(());
        }
        state.check(Instant::now())?;
    }
    let _mouse = Device::seize(devices[pair.mouse], &mouse, manager.run, &snapshot)?;
    let _touch = Device::seize(devices[pair.touch], &touch, manager.run, &snapshot)?;
    {
        let mut state = session.lock().unwrap();
        if state.stopped {
            return Ok(());
        }
        state.check(Instant::now())?;
        state.pending.push(Update::Connected);
    }
    wake();
    let mut probe = Instant::now();
    let mut ping = Instant::now();
    loop {
        // A report or a removal ends this wait at once. The timeout only paces
        // the checks below, so an idle Edge wakes the CPU 12 times a second.
        // SAFETY: only this worker services the registered CF run loop.
        let result = unsafe { CFRunLoopRunInMode(kCFRunLoopDefaultMode, 0.080, 1) };
        let packets = inbox.pending.take();
        let mut unchanged = true;
        if !packets.is_empty() || probe.elapsed() >= Duration::from_millis(250) {
            // SAFETY: both objects are live CFSet snapshots. A second matching
            // controller is grounds to cancel, never to seize it automatically.
            unchanged = Manager::snapshot(&manager.manager)
                .is_ok_and(|s| unsafe { CFEqual(snapshot.0, s.0) != 0 });
            probe = Instant::now();
        }
        let mut state = session.lock().unwrap();
        if state.stopped {
            return Ok(());
        }
        let notify = state.publish(|state| {
            if inbox.removed.get() || matches!(result, 1 | 2) || !unchanged {
                return Err(DISCONNECTED);
            }
            if inbox.invalid.replace(false) {
                return Err(REPORT_ERROR);
            }
            // WKWebView can throttle setInterval while another app has focus.
            // Drive a real JS round trip from the HID run loop. This tick alone
            // must never renew the lease on behalf of a stuck renderer.
            if ping.elapsed() >= Duration::from_millis(500) {
                ping = Instant::now();
                state.ping(ping);
            }
            for p in packets {
                if let Some(points) = pair.decoder.decode(p.source, p.id, &p.bytes)? {
                    state.frame(time_of(p.timestamp, &base)?, points, Instant::now())?;
                }
            }
            Ok(())
        })?;
        drop(state);
        if notify {
            wake();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn open_errors_distinguish_permission_contention_and_removal() {
        assert_eq!(opened(0), Ok(()));
        for code in [0xe00002c1_u32, 0xe00002e2] {
            assert_eq!(opened(code as i32), Err(PERMISSION));
        }
        for code in [0xe00002c5_u32, 0xe00002d5] {
            assert_eq!(opened(code as i32), Err(BUSY));
        }
        assert_eq!(opened(0xe00002c0_u32 as i32), Err(DISCONNECTED));
        assert_eq!(opened(-1), Err(UNAVAILABLE));
    }

    #[test]
    #[ignore = "Requires one attached XENEON EDGE. Reads HID descriptors only."]
    fn read_only_edge_descriptors() {
        usb_status().expect("Unsupported or missing USB touch");
        let manager = Manager::discover().unwrap();
        let controller = controller(&manager).unwrap();
        let mouse = metadata(controller.devices[controller.pair.mouse]).unwrap();
        let touch = metadata(controller.devices[controller.pair.touch]).unwrap();
        assert_eq!(mouse.location, touch.location);
        assert_eq!(mouse.usage, (1, 2));
        assert_eq!(touch.usage, (13, 4));
        println!(
            "Matched USB {:04x}:{:04x} at one location. Mouse descriptor {} bytes, digitizer {} bytes. No device opened.",
            mouse.vid,
            mouse.pid,
            mouse.descriptor.len(),
            touch.descriptor.len()
        );
    }

    #[test]
    fn callbacks_copy_reports_and_reject_truncation_without_a_device() {
        let inbox = Inbox::default();
        let channel = Channel::new(Source::Mouse, &inbox);
        let ctx = channel.context();
        let mut bytes = [7, 1, 10, 0, 20, 0, 0];
        // SAFETY: simulate same-thread callbacks on a live local channel.
        // Length 65 exceeds the registered buffer and must never be read.
        unsafe {
            report(ctx, 0, null(), 0, 7, bytes.as_mut_ptr(), 7, 123);
            bytes[1] = 0;
            report(ctx, 0, null(), 0, 7, bytes.as_mut_ptr(), 65, 124);
            removed(ctx, 0, null());
        }
        let pending = inbox.pending.take();
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0].source, Source::Mouse);
        assert_eq!(pending[0].id, 7);
        assert_eq!(pending[0].timestamp, 123);
        assert_eq!(pending[0].bytes, [7, 1, 10, 0, 20, 0, 0]);
        assert!(inbox.invalid.get() && inbox.removed.get());
    }
}
