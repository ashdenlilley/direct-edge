//! USB/IP 1.1.1 loopback peer. No hardware, service, binding or Windows input.
#[cfg(feature = "memory-peer")]
use super::memory_peer::{Listener as TcpListener, Stream as TcpStream};
use super::{Lease, Points, usbip};
use crate::hid::fixture_descriptor;
#[cfg(not(feature = "memory-peer"))]
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::{
    io::{ErrorKind, Read, Write},
    thread,
    time::{Duration, Instant},
};

const TIMEOUT: Duration = Duration::from_secs(3);
const EDGE: [u8; 4] = [0x27, 0xc0, 0x08, 0x59];
// 27c0:0859, bcdDevice 0150. Three HID interfaces, touch on interrupt IN 1.
const CONFIG: [u8; 91] = [
    9, 2, 91, 0, 3, 1, 0, 0x80, 100, 9, 4, 0, 0, 1, 3, 0, 0, 0, 9, 0x21, 0x10, 1, 0, 1, 0x22, 0xc0,
    2, 7, 5, 0x81, 3, 64, 0, 1, 9, 4, 1, 0, 2, 3, 0, 0, 0, 9, 0x21, 0x10, 1, 0x21, 1, 0x22, 38, 0,
    7, 5, 0x82, 3, 64, 0, 1, 7, 5, 2, 3, 64, 0, 1, 9, 4, 2, 0, 1, 3, 0, 0, 0, 9, 0x21, 0x10, 1, 0,
    1, 0x22, 80, 0, 7, 5, 0x83, 3, 64, 0, 1,
];

fn run(
    saved: Option<&str>,
    serve: impl FnOnce(TcpListener) + Send,
) -> (&'static str, Vec<String>, Vec<Points>) {
    #[cfg(not(feature = "memory-peer"))]
    let (listener, port) = {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        listener.set_nonblocking(true).unwrap();
        let port = listener.local_addr().unwrap().port();
        (listener, port)
    };
    #[cfg(feature = "memory-peer")]
    let (listener, port) = (TcpListener::new(), 3240);
    thread::scope(|scope| {
        scope.spawn(move || serve(listener));
        let mut ready = Vec::new();
        let mut frames = Vec::new();
        let error = usbip::run(
            &Lease::default(),
            port,
            saved,
            |bus| ready.push(bus),
            |points| frames.push(points),
        )
        .unwrap_err();
        (error, ready, frames)
    })
}

fn accept(listener: &TcpListener) -> TcpStream {
    let deadline = Instant::now() + TIMEOUT;
    loop {
        match listener.accept() {
            Ok((tcp, _)) => {
                tcp.set_nonblocking(false).unwrap();
                tcp.set_read_timeout(Some(TIMEOUT)).unwrap();
                tcp.set_write_timeout(Some(TIMEOUT)).unwrap();
                tcp.set_nodelay(true).unwrap();
                return tcp;
            }
            Err(e) if e.kind() == ErrorKind::WouldBlock && Instant::now() < deadline => {
                thread::sleep(Duration::from_millis(1));
            }
            Err(e) => panic!("waiting for USB/IP client: {e}"),
        }
    }
}

fn expect(tcp: &mut TcpStream, expected: &[u8]) {
    let mut bytes = vec![0; expected.len()];
    tcp.read_exact(&mut bytes).unwrap();
    assert_eq!(bytes, expected);
}

fn device(port: u8, ids: [u8; 4]) -> [u8; 312] {
    let mut bytes = [0; 312];
    bytes[256..259].copy_from_slice(&[b'2', b'-', b'0' + port]);
    bytes[291] = 2;
    bytes[295] = port;
    bytes[299] = 2;
    bytes[300..304].copy_from_slice(&ids);
    bytes[304..].copy_from_slice(&[1, 0x50, 0, 0, 0, 1, 1, 3]);
    bytes
}

fn list(listener: &TcpListener, devices: &[[u8; 312]]) {
    let mut tcp = accept(listener);
    expect(&mut tcp, &[1, 0x11, 0x80, 5, 0, 0, 0, 0]);
    tcp.write_all(&[1, 0x11, 0, 5, 0, 0, 0, 0]).unwrap();
    tcp.write_all(&(devices.len() as u32).to_be_bytes())
        .unwrap();
    for entry in devices {
        tcp.write_all(entry).unwrap();
        for _ in 0..entry[311] {
            tcp.write_all(&[3, 0, 0, 0]).unwrap();
        }
    }
}

fn import(listener: &TcpListener, entry: [u8; 312]) -> TcpStream {
    let mut tcp = accept(listener);
    expect(&mut tcp, &[1, 0x11, 0x80, 3, 0, 0, 0, 0]);
    expect(&mut tcp, &device(5, EDGE)[256..288]);
    tcp.write_all(&[1, 0x11, 0, 3, 0, 0, 0, 0]).unwrap();
    // usbipd-win ExportedDevice.Serialize omits the interface records on import.
    tcp.write_all(&entry).unwrap();
    tcp
}

fn submit(tcp: &mut TcpStream, seq: u32, setup: [u8; 8]) {
    let ep = u32::from(setup == [0; 8]);
    let length = if ep == 1 {
        64
    } else {
        u16::from_le_bytes([setup[6], setup[7]]) as u32
    };
    let direction = u32::from(ep == 1 || setup[0] & 0x80 != 0);
    for field in [
        1,
        seq,
        0x0002_0005,
        direction,
        ep,
        0,
        length,
        0,
        u32::MAX,
        ep,
    ] {
        expect(tcp, &field.to_be_bytes());
    }
    expect(tcp, &setup);
}

// AttachedEndpoint replies with zeroed device, direction and endpoint, and
// copies the submitted non-isochronous packet count (-1) into the response.
fn reply(tcp: &mut TcpStream, seq: u32, status: i32, actual: u32) {
    let mut header = [0; 48];
    header[3] = 3;
    header[4..8].copy_from_slice(&seq.to_be_bytes());
    header[20..24].copy_from_slice(&status.to_be_bytes());
    header[24..28].copy_from_slice(&actual.to_be_bytes());
    header[32..36].fill(0xff);
    tcp.write_all(&header).unwrap();
}

fn attach(listener: &TcpListener) -> TcpStream {
    list(listener, &[device(4, [0, 1, 0, 2]), device(5, EDGE)]);
    let mut tcp = import(listener, device(5, EDGE));
    let descriptor = fixture_descriptor();
    for (seq, setup, data) in [
        (1, [0x80, 6, 0, 2, 0, 0, 9, 0], &CONFIG[..9]),
        (2, [0x80, 6, 0, 2, 0, 0, 91, 0], &CONFIG[..]),
        (3, [0, 9, 1, 0, 0, 0, 0, 0], &[]),
        (4, [0x81, 6, 0, 0x22, 0, 0, 0xc0, 2], descriptor.as_slice()),
        (5, [0xa1, 1, 10, 3, 0, 0, 2, 0], &[10, 15]),
        (6, [0x21, 9, 0x21, 3, 0, 0, 3, 0], &[0x21, 2, 0]),
    ] {
        submit(&mut tcp, seq, setup);
        if setup[0] & 0x80 == 0 {
            expect(&mut tcp, data);
            reply(&mut tcp, seq, 0, data.len() as u32);
        } else {
            reply(&mut tcp, seq, 0, data.len() as u32);
            tcp.write_all(data).unwrap();
        }
    }
    tcp
}

#[test]
fn handoff_two_contacts_lift_and_unplug() {
    let (error, ready, frames) = run(Some("2-5"), |listener| {
        let mut tcp = attach(&listener);
        let mut report = [0; 54];
        report[0] = 0x0d;
        report[1..11].copy_from_slice(&[0x21, 0xff, 0x3f, 0, 0, 0x11, 0, 0, 0x7f, 0x25]);
        report[51..].copy_from_slice(&[1, 1, 2]);
        for (seq, first, second) in [(7, 0x21, 0x11), (8, 0x20, 0x11), (9, 0x20, 0x10)] {
            report[1] = first;
            report[6] = second;
            submit(&mut tcp, seq, [0; 8]);
            reply(&mut tcp, seq, 0, 54);
            tcp.write_all(&report[..6]).unwrap();
            tcp.write_all(&report[6..]).unwrap();
        }
        submit(&mut tcp, 10, [0; 8]); // drop while polling
    });
    assert!(error.contains("lost"), "{error}");
    assert_eq!(ready, ["2-5"]);
    assert_eq!(
        frames,
        [vec![(2, 1., 0.), (1, 0., 1.)], vec![(1, 0., 1.)], vec![]]
    );
}

#[test]
fn discovery_rejects_wrong_ids_ambiguous_and_moved_devices() {
    for (devices, saved, reason) in [
        (vec![device(5, [0, 0, 8, 0x59])], None, "not shared"),
        (vec![device(5, [0x27, 0xc0, 8, 0x58])], None, "not shared"),
        (
            vec![device(5, EDGE), device(6, EDGE)],
            Some("2-5"),
            "Multiple",
        ),
        (vec![device(6, EDGE)], Some("2-5"), "port changed"),
    ] {
        let (error, ready, frames) = run(saved, |listener| list(&listener, &devices));
        assert!(error.contains(reason), "{error}");
        assert!(ready.is_empty() && frames.is_empty());
    }
}

#[test]
fn swapped_device_is_rejected_before_any_usb_command() {
    for entry in [device(5, [0x27, 0xc0, 8, 0x58]), device(6, EDGE)] {
        let (error, ready, frames) = run(None, |listener| {
            list(&listener, &[device(5, EDGE)]);
            let mut tcp = import(&listener, entry);
            assert_eq!(tcp.read(&mut [0; 1]).unwrap(), 0);
        });
        assert!(error.contains("Unsupported"), "{error}");
        assert!(ready.is_empty() && frames.is_empty());
    }
}

#[test]
fn bad_interrupt_reply_cancels_without_fabricating_a_lift() {
    for (seq, status, length, reason) in [
        (9, 0, 54, "Invalid response"),
        (8, 0, 65, "Invalid response"),
        (8, -32, 0, "Could not start"),
        (8, 0, 54, "lost"), // truncated payload
    ] {
        let (error, ready, frames) = run(None, |listener| {
            let mut tcp = attach(&listener);
            submit(&mut tcp, 7, [0; 8]);
            reply(&mut tcp, 7, 0, 54);
            let mut report = [0; 54];
            report[0] = 0x0d;
            report[1] = 0x11;
            report[53] = 1;
            tcp.write_all(&report).unwrap();
            submit(&mut tcp, 8, [0; 8]);
            reply(&mut tcp, seq, status, length);
        });
        assert!(error.contains(reason), "{error}");
        assert_eq!(ready, ["2-5"]);
        assert_eq!(frames, [vec![(1, 0., 0.)]]);
    }
}
