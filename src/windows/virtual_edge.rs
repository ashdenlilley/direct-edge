//! Runs the real installer with a virtual Edge, which usbip-win2 connects to
//! Windows like any USB device. Without hardware, only this proves the driver.
//!
//! It adds and removes drivers, so it only runs when asked to, on a PC that can be
//! thrown away. See the `installer` job in `.github/workflows/test.yml`.
use super::{
    edge::LOST,
    tests::{CONFIG, FAR, report},
    winusb::{BUSY, connected},
    *,
};
use crate::hid::fixture_descriptor;
use std::{
    collections::VecDeque,
    io::{Read, Result as Io, Write},
    net::{TcpListener, TcpStream},
    os::windows::process::CommandExt,
    process::Command,
    sync::{Condvar, mpsc},
};

const TOUCH: &str = "1-1";
const CORSAIR: &str = "1-2";
/// Without a driver, Windows can only list this one. That is all it needs.
const CORSAIR_CONFIG: [u8; 18] = [9, 2, 18, 0, 1, 1, 0, 0x80, 50, 9, 4, 0, 0, 0, 0xff, 0, 0, 0];
/// Interface 1. Its real descriptor is unknown, but it has this size.
const VENDOR: [u8; 38] = [
    0x06, 0x00, 0xff, 0x09, 0x01, 0xa1, 0x01, 0x15, 0x00, 0x26, 0xff, 0x00, 0x35, 0x00, 0x45, 0x00,
    0x75, 0x08, 0x95, 0x40, 0x09, 0x02, 0x81, 0x02, 0x15, 0x00, 0x26, 0xff, 0x00, 0x95, 0x40, 0x09,
    0x03, 0x91, 0x02, 0x75, 0x08, 0xc0,
];
/// Interface 2, the mouse that takes the cursor to the Edge.
const MOUSE: [u8; 80] = [
    0x05, 0x01, 0x09, 0x02, 0xa1, 0x01, 0x85, 0x07, 0x09, 0x01, 0xa1, 0x00, 0x05, 0x09, 0x19, 0x01,
    0x29, 0x03, 0x15, 0x00, 0x25, 0x01, 0x75, 0x01, 0x95, 0x03, 0x81, 0x02, 0x75, 0x01, 0x95, 0x05,
    0x81, 0x03, 0x05, 0x01, 0x09, 0x30, 0x75, 0x10, 0x95, 0x01, 0x55, 0x0e, 0x65, 0x11, 0x35, 0x00,
    0x46, 0x79, 0x08, 0x26, 0xff, 0x3f, 0x81, 0x02, 0x09, 0x31, 0x46, 0x8a, 0x03, 0x26, 0x7f, 0x25,
    0x81, 0x02, 0x09, 0x38, 0x15, 0x81, 0x25, 0x7f, 0x75, 0x08, 0x95, 0x01, 0x81, 0x06, 0xc0, 0xc0,
];

/// The touch controller, as the test sees it.
#[derive(Default)]
struct Panel {
    stream: Option<TcpStream>,
    /// Requests for the next touch report, oldest first.
    waiting: VecDeque<[u8; 48]>,
    multi_touch: bool,
}

/// A USB/IP server with both of the Edge's USB devices.
#[derive(Clone, Default)]
struct Edge(Arc<(Mutex<Panel>, Condvar)>);
impl Edge {
    fn new() -> Self {
        let edge = Self::default();
        let listener = TcpListener::bind("127.0.0.1:3240").unwrap();
        let server = edge.clone();
        thread::spawn(move || {
            for stream in listener.incoming() {
                let edge = server.clone();
                // It ends with an error when the device is unplugged.
                thread::spawn(move || edge.serve(stream.unwrap()));
            }
        });
        edge
    }

    /// Sends a report once Windows asks for one. Returns when it was sent.
    fn touch(&self, contacts: &[(u8, bool)]) -> Instant {
        let (panel, asked) = &*self.0;
        let (mut panel, _) = asked
            .wait_timeout_while(panel.lock().unwrap(), FAR, |p| p.waiting.is_empty())
            .unwrap();
        assert!(panel.multi_touch, "the controller is in mouse mode");
        let request = panel.waiting.pop_front().expect("nobody is reading");
        let report = report(contacts);
        let sent = Instant::now();
        let stream = panel.stream.as_mut().unwrap();
        answer(stream, &request, Ok((report.len(), &report))).unwrap();
        sent
    }

    fn serve(&self, mut stream: TcpStream) -> Io<()> {
        stream.set_nodelay(true)?;
        let mut import = [0; 40];
        stream.read_exact(&mut import)?;
        assert_eq!(import[..4], [1, 0x11, 0x80, 3]);
        let touch = import[8..].starts_with(TOUCH.as_bytes());
        let device = device(touch);
        let mut record = [0; 8 + 312];
        record[..4].copy_from_slice(&[1, 0x11, 0, 3]);
        record[8 + 256..8 + 288].copy_from_slice(&import[8..]);
        // Bus 1, its port, and full speed.
        record[8 + 291] = 1;
        record[8 + 295] = if touch { 1 } else { 2 };
        record[8 + 299] = 2;
        // The vendor, product and version, which are big-endian here.
        for i in 0..3 {
            record[8 + 300 + i * 2] = device[9 + i * 2];
            record[8 + 301 + i * 2] = device[8 + i * 2];
        }
        record[8 + 310] = 1;
        record[8 + 311] = if touch { 3 } else { 1 };
        if touch {
            // A controller that just got power starts as a mouse.
            *self.0.0.lock().unwrap() = Panel {
                stream: Some(stream.try_clone()?),
                ..Default::default()
            };
        }
        stream.write_all(&record)?;

        let mut header = [0; 48];
        loop {
            stream.read_exact(&mut header)?;
            let number = |at: usize| u32::from_be_bytes(header[at..at + 4].try_into().unwrap());
            let (command, input, endpoint) = (number(0), number(12) == 1, number(16));
            let length = number(24) as usize;
            match (command, endpoint) {
                (1, 0) => {
                    let mut data = vec![0; if input { 0 } else { length }];
                    stream.read_exact(&mut data)?;
                    let reply = self.control(touch, &header[40..], &data);
                    let _writing = self.0.0.lock().unwrap();
                    let reply = reply.as_deref().ok_or(-32);
                    let reply = reply.map(|r| {
                        let r = &r[..r.len().min(length)];
                        (if input { r.len() } else { length }, r)
                    });
                    answer(&mut stream, &header, reply)?;
                }
                (1, 1) => {
                    self.0.0.lock().unwrap().waiting.push_back(header);
                    self.0.1.notify_all();
                }
                // The other endpoints never have anything to say.
                (1, _) => {}
                (2, _) => {
                    let mut panel = self.0.0.lock().unwrap();
                    if touch {
                        panel.waiting.retain(|r| r[4..8] != header[20..24]);
                    }
                    let mut reply = [0; 48];
                    reply[3] = 4;
                    reply[4..8].copy_from_slice(&header[4..8]);
                    reply[20..24].copy_from_slice(&(-104i32).to_be_bytes());
                    stream.write_all(&reply)?;
                }
                _ => panic!("unknown USB/IP command {command}"),
            }
        }
    }

    /// Answers a control request. Refuses the ones that a real one refuses.
    fn control(&self, touch: bool, setup: &[u8], data: &[u8]) -> Option<Vec<u8>> {
        Some(match (setup[0], setup[1], setup[3], setup[2], setup[4]) {
            (0x80, 0, ..) => vec![0, 0],
            (0x80, 6, 1, ..) => device(touch).into(),
            (0x80, 6, 2, 0, _) if touch => CONFIG.into(),
            (0x80, 6, 2, 0, _) => CORSAIR_CONFIG.into(),
            (0x80, 6, 3, 0, _) => vec![4, 3, 9, 4],
            (0x80, 6, 3, n @ 1..=3, _) => {
                let texts = match touch {
                    true => ["wch.cn", "TouchScreen", "VIRTUAL1"],
                    false => ["Corsair", "XENEON EDGE", "VIRTUAL2"],
                };
                let text = texts[n as usize - 1].encode_utf16();
                let mut bytes: Vec<_> = text.flat_map(u16::to_le_bytes).collect();
                bytes.splice(..0, [bytes.len() as u8 + 2, 3]);
                bytes
            }
            (0x81, 6, 0x22, _, 0) if touch => fixture_descriptor(),
            (0x81, 6, 0x22, _, 1) if touch => VENDOR.into(),
            (0x81, 6, 0x22, _, 2) if touch => MOUSE.into(),
            (0xa1, 1, 3, 10, 0) if touch => vec![10, 15],
            (0x21, 9, 3, 0x21, 0) if touch => {
                self.0.0.lock().unwrap().multi_touch = data == [0x21, 2, 0];
                vec![]
            }
            (kind, ..) if kind & 0x80 == 0 => vec![],
            _ => return None,
        })
    }
}

fn device(touch: bool) -> [u8; 18] {
    let [a, b, c, d] = match touch {
        true => [0xc0, 0x27, 0x59, 0x08],
        false => [0x1c, 0x1b, 0x0d, 0x1d],
    };
    [18, 1, 0x10, 1, 0, 0, 0, 64, a, b, c, d, 0x50, 1, 1, 2, 3, 1]
}

/// Completes one USB request with its length and data, or with an error.
fn answer(stream: &mut TcpStream, request: &[u8], reply: Result<(usize, &[u8]), i32>) -> Io<()> {
    let (length, data) = reply.unwrap_or_default();
    let mut bytes = vec![0; 48];
    bytes[3] = 3;
    bytes[4..8].copy_from_slice(&request[4..8]);
    bytes[20..24].copy_from_slice(&reply.err().unwrap_or_default().to_be_bytes());
    bytes[24..28].copy_from_slice(&(length as u32).to_be_bytes());
    bytes[32..36].copy_from_slice(&request[32..36]);
    bytes.extend(data);
    stream.write_all(&bytes)
}

/// Runs a command that must succeed, and returns what it printed.
fn run(program: &str, arguments: &str) -> String {
    let output = Command::new(program).raw_arg(arguments).output().unwrap();
    let text = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    let error = String::from_utf8_lossy(&output.stderr);
    let status = output.status;
    assert!(
        status.success(),
        "{program} {arguments}: {status} {text} {error}"
    );
    text
}
fn usbip(arguments: &str) -> String {
    run(r"C:\Program Files\USBip\usbip.exe", arguments)
}
/// Plugs in a virtual device and returns its port.
fn plug(device: &str) -> String {
    usbip(&format!(
        "attach --remote 127.0.0.1 --bus-id {device} --terse"
    ))
}

/// What Windows itself makes of the touch controller.
fn windows_touch() -> Vec<String> {
    let ours = r"HID\VID_27C0&PID_0859";
    let devices = connected("HID").into_iter().map(|d| d.instance);
    devices.filter(|d| d.starts_with(ours)).collect()
}
/// Whether Windows made a touchscreen and a mouse out of it.
fn is_mouse() -> bool {
    let devices = windows_touch();
    ["MI_00", "MI_02"]
        .iter()
        .all(|part| devices.iter().any(|d| d.contains(part)))
}
/// How many of our driver packages and certificates Windows has.
fn installed() -> String {
    run(
        "powershell",
        r#"-NoProfile -Command "
            $drivers = @(Get-ChildItem C:\Windows\INF\oem*.inf | Select-String direct-edge.cat -List)
            $trusted = @(Get-ChildItem Cert:\LocalMachine\Root, Cert:\LocalMachine\TrustedPublisher |
                Where-Object Subject -eq 'CN=Direct Edge touch driver')
            '{0} {1}' -f $drivers.Count, $trusted.Count""#,
    )
}

fn until(what: &str, done: impl Fn() -> bool) {
    let end = Instant::now() + Duration::from_secs(60);
    while !done() {
        assert!(Instant::now() < end, "{what} {:?}", windows_touch());
        thread::sleep(Duration::from_millis(50));
    }
}

/// An app with its event loop.
struct App {
    input: Input,
    woken: mpsc::Receiver<()>,
    events: Vec<(String, Instant)>,
}
impl App {
    fn test(edge: &str) -> Self {
        let (wake, woken) = mpsc::channel();
        let mut app = Self {
            input: Input::default(),
            woken,
            events: vec![],
        };
        let quiet = &mut |_: &str, _| {};
        app.input.sync("D", None, true, Some(true), || {}, quiet);
        let notify = move || {
            let _ = wake.send(());
        };
        app.input.test(edge, notify, quiet);
        app
    }
    /// Runs the event loop until `key` in the session's status has this value.
    fn until(&mut self, key: &str, value: impl Into<Value>) {
        let (end, value) = (Instant::now() + Duration::from_secs(30), value.into());
        while self.input.status()[key] != value {
            assert!(Instant::now() < end, "{key} {}", self.input.status());
            self.turn();
        }
    }
    fn turn(&mut self) {
        let _ = self.woken.recv_timeout(Duration::from_millis(100));
        self.input.heartbeat();
        let events = &mut self.events;
        self.input.drain(Some(1), &mut |name, data| {
            if name == "native_touch" {
                events.push((data["type"].as_str().unwrap().into(), Instant::now()));
            }
        });
    }
    /// Taps the Edge and returns how long each touch and lift took to arrive.
    fn tap(&mut self, edge: &Edge) -> [Duration; 2] {
        [("down", true), ("up", false)].map(|(kind, down)| {
            self.events.clear();
            let sent = edge.touch(&[(1, down)]);
            while self.events.is_empty() {
                assert!(sent.elapsed() < FAR, "{kind} {}", self.input.status());
                self.turn();
            }
            assert_eq!(self.events[0].0, kind);
            self.events[0].1 - sent
        })
    }
}

#[test]
#[ignore = "adds and removes drivers"]
fn the_installer_with_a_virtual_edge() {
    let setups = std::env::var("DIRECT_EDGE_SETUPS").expect("an older and a newer installer");
    let (older, newer) = setups.split_once(';').unwrap();
    // The controller ignores touches until it has been quiet for one tick.
    let settle = || thread::sleep(Duration::from_millis(250));

    let edge = Edge::new();
    let port = plug(TOUCH);
    plug(CORSAIR);
    until("Windows didn't make a mouse", is_mouse);
    let found = find().unwrap();
    assert_eq!(verify(), Err(DRIVER_NEEDED));
    println!("Without the driver: {:?}", windows_touch());

    run(older, "/S");
    assert_eq!(verify().as_ref(), Ok(&found));
    assert_eq!(windows_touch(), [""; 0], "Windows still uses the touch");
    assert_eq!(installed(), "1 2");

    let mut app = App::test(&found.instance);
    app.until("signal", true);
    settle();
    edge.touch(&[(1, true), (2, true)]);
    app.until("two", true);
    edge.touch(&[(1, false), (2, false)]);
    app.until("down", 0);
    let quiet = &mut |_: &str, _| {};
    app.input.select(true, |_| Ok(()), quiet);
    let kept = Some(&*found.instance);
    app.input.sync("D", kept, true, Some(false), || {}, quiet);
    assert!(app.input.running() && !app.input.testing());

    let mut second = App::test(&found.instance);
    second.until("error", BUSY);
    drop(second);

    let mut waits: Vec<_> = (0..250).flat_map(|_| app.tap(&edge)).collect();
    waits.sort();
    println!(
        "From the USB cable to the app: {:?} typical, {:?} for the slowest 1%, {:?} at worst",
        waits[250], waits[495], waits[499]
    );

    usbip(&format!("detach --port {port}"));
    app.until("error", LOST);
    assert!(app.input.running());
    plug(TOUCH);
    app.until("signal", true);
    settle();
    app.tap(&edge);
    drop(app);
    assert_eq!(windows_touch(), [""; 0], "Windows took the touch back");

    run(newer, "/S");
    assert_eq!(verify().as_ref(), Ok(&found));
    assert_eq!(installed(), "1 2", "the older driver is still there");
    let mut app = App::test(&found.instance);
    app.until("signal", true);
    drop(app);

    let folder = r"C:\Program Files\Direct Edge";
    // The last part makes it wait. Without it, a copy does the work later.
    run(
        &format!(r"{folder}\Uninstall.exe"),
        &format!("/S _?={folder}"),
    );
    assert_eq!(installed(), "0 0");
    assert_eq!(verify(), Err(DRIVER_NEEDED));
    until("Windows didn't get its touch back", is_mouse);
}
