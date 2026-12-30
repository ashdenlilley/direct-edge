//! A single outstanding USB/IP request on loopback. Dropping the connection
//! ends the import. No local listener, shell execution or system input events.
#[cfg(all(test, feature = "memory-peer"))]
use super::memory_peer::Stream as TcpStream;
use super::{Checked, Lease};
use crate::hid::Digitizer;
#[cfg(not(all(test, feature = "memory-peer")))]
use std::net::TcpStream;
use std::{
    io::{ErrorKind, Read, Write},
    net::{Ipv4Addr, SocketAddr},
    time::{Duration, Instant},
};

const UNAVAILABLE: &str = "Cannot reach usbipd-win. Check the service and run Edge-Direct.ps1.";
const INVALID: &str = "Invalid response from the local USB/IP service.";
const LOST: &str = "Edge connection lost. Check the USB cable and retry.";
const DEVICE: &str = "Unsupported Edge revision or USB configuration. Touch released.";
const START: &str =
    "Could not start the Edge. Check the USB binding and close other touch clients.";

struct Stream<'a> {
    tcp: TcpStream,
    lease: &'a Lease,
    deadline: Option<Instant>,
    device: u32,
    seq: u32,
}

fn number(data: &[u8], i: usize) -> u32 {
    u32::from_be_bytes(data[i..i + 4].try_into().unwrap())
}

impl<'a> Stream<'a> {
    fn connect(lease: &'a Lease, port: u16) -> Checked<Self> {
        lease.check()?;
        let address = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
        let tcp = TcpStream::connect_timeout(&address, Duration::from_millis(600))
            .map_err(|_| UNAVAILABLE)?;
        tcp.set_nodelay(true).map_err(|_| UNAVAILABLE)?;
        tcp.set_read_timeout(Some(Duration::from_millis(150)))
            .map_err(|_| UNAVAILABLE)?;
        tcp.set_write_timeout(Some(Duration::from_millis(500)))
            .map_err(|_| UNAVAILABLE)?;
        Ok(Self {
            tcp,
            lease,
            deadline: Some(Instant::now() + Duration::from_secs(18)),
            device: 0,
            seq: 0,
        })
    }

    fn write(&mut self, bytes: &[u8]) -> Checked<()> {
        self.lease.check()?;
        self.tcp.write_all(bytes).map_err(|_| LOST)
    }

    fn read(&mut self, mut dst: &mut [u8]) -> Checked<()> {
        while !dst.is_empty() {
            self.lease.check()?;
            if self.deadline.is_some_and(|d| Instant::now() >= d) {
                return Err("USB/IP timed out. Check the Edge and retry.");
            }
            match self.tcp.read(dst) {
                Ok(0) => return Err(LOST),
                Ok(n) => {
                    dst = &mut dst[n..];
                    if self.deadline.is_none() && !dst.is_empty() {
                        self.deadline = Some(Instant::now() + Duration::from_secs(2));
                    }
                }
                Err(e)
                    if matches!(
                        e.kind(),
                        ErrorKind::TimedOut | ErrorKind::WouldBlock | ErrorKind::Interrupted
                    ) => {}
                Err(_) => return Err(LOST),
            }
        }
        Ok(())
    }

    fn request(&mut self, op: u8, bus: Option<&str>) -> Checked<()> {
        let mut request = [0; 40];
        request[..4].copy_from_slice(&[1, 0x11, 0x80, op]);
        if let Some(bus) = bus {
            request[8..8 + bus.len()].copy_from_slice(bus.as_bytes());
            self.write(&request)?;
        } else {
            self.write(&request[..8])?;
        }
        let mut header = [0; 8];
        self.read(&mut header)?;
        if header[..4] != [1, 0x11, 0, op] {
            return Err(INVALID);
        }
        if number(&header, 4) != 0 {
            return Err(START);
        }
        Ok(())
    }

    fn device(&mut self, list: bool) -> Checked<Option<String>> {
        let mut d = [0; 312];
        self.read(&mut d)?;
        if list {
            let mut interfaces = vec![0; 4 * d[311] as usize];
            self.read(&mut interfaces)?;
            if d[300..304] != [0x27, 0xc0, 0x08, 0x59] {
                return Ok(None);
            }
            if !interfaces.is_empty()
                && (d[311] != 3 || interfaces.as_chunks::<4>().0.iter().any(|v| v[0] != 3))
            {
                return Err(DEVICE);
            }
        } else if d[300..304] != [0x27, 0xc0, 0x08, 0x59] {
            return Err(DEVICE);
        }
        let (bus, port) = (number(&d, 288), number(&d, 292));
        if !(1..=65535).contains(&bus) || !(1..=65535).contains(&port) {
            return Err(INVALID);
        }
        let id = format!("{bus}-{port}");
        if d[256..288].split(|b| *b == 0).next() != Some(id.as_bytes()) {
            return Err(INVALID);
        }
        self.device = (bus << 16) | port;
        Ok(Some(id))
    }

    fn find(mut self, saved: Option<&str>) -> Checked<String> {
        self.request(5, None)?;
        let mut count = [0; 4];
        self.read(&mut count)?;
        let count = u32::from_be_bytes(count);
        if count > 128 {
            return Err(INVALID);
        }
        let mut edge = None;
        for _ in 0..count {
            if let Some(id) = self.device(true)?
                && edge.replace(id).is_some()
            {
                return Err("Multiple matching touchscreens shared. Share only the Edge.");
            }
        }
        let id = edge.ok_or("Edge not shared. Check USB and run Edge-Direct.ps1 -Setup.")?;
        if saved.is_some_and(|s| s != id) {
            return Err("Edge USB port changed. Release Edge Direct and test again.");
        }
        Ok(id)
    }

    // USB/IP numbers are big-endian. The embedded USB setup packet is little-endian.
    fn submit(&mut self, ep: u8, setup: [u8; 8], data: &mut [u8]) -> Checked<usize> {
        self.seq = self.seq.wrapping_add(1);
        let input = ep != 0 || setup[0] & 0x80 != 0;
        let fields = [
            1,
            self.seq,
            self.device,
            u32::from(input),
            u32::from(ep),
            0,
            data.len() as u32,
            0,
            u32::MAX,
            u32::from(ep),
        ];
        let mut h = [0; 48];
        for (word, value) in h.as_chunks_mut::<4>().0.iter_mut().zip(fields) {
            word.copy_from_slice(&value.to_be_bytes())
        }
        h[40..].copy_from_slice(&setup);
        self.write(&h)?;
        if !input && !data.is_empty() {
            self.write(data)?
        }
        self.read(&mut h)?;
        if number(&h, 0) != 3 || number(&h, 4) != self.seq {
            return Err(INVALID);
        }
        if number(&h, 20) != 0 {
            return Err(START);
        }
        let n = number(&h, 24) as usize;
        if n > data.len() {
            return Err(INVALID);
        }
        if input {
            if self.deadline.is_none() {
                self.deadline = Some(Instant::now() + Duration::from_secs(2));
            }
            self.read(&mut data[..n])?;
        }
        Ok(n)
    }

    fn control(&mut self, kind: u8, request: u8, value: u16, data: &mut [u8]) -> Checked<()> {
        let [lo, hi] = value.to_le_bytes();
        let [n, m] = (data.len() as u16).to_le_bytes();
        if self.submit(0, [kind, request, lo, hi, 0, 0, n, m], data)? != data.len()
            && kind & 128 != 0
        {
            return Err(DEVICE);
        }
        Ok(())
    }

    fn attach(&mut self, bus: &str) -> Checked<Digitizer> {
        self.request(3, Some(bus))?;
        if self.device(false)?.as_deref() != Some(bus) {
            return Err(DEVICE);
        }
        // Recognise this panel's three HID interfaces before changing configuration.
        let mut config = [0; 91];
        self.control(0x80, 6, 0x0200, &mut config[..9])?;
        if config[..6] != [9, 2, 91, 0, 3, 1] {
            return Err(DEVICE);
        }
        self.control(0x80, 6, 0x0200, &mut config)?;
        if config[..6] != [9, 2, 91, 0, 3, 1]
            || config[9..17] != [9, 4, 0, 0, 1, 3, 0, 0]
            || config[18..20] != [9, 0x21]
            || config[23..27] != [1, 0x22, 0xc0, 2]
            || config[27..34] != [7, 5, 0x81, 3, 64, 0, 1]
            || config[34..42] != [9, 4, 1, 0, 2, 3, 0, 0]
            || config[66..74] != [9, 4, 2, 0, 1, 3, 0, 0]
        {
            return Err(DEVICE);
        }
        self.control(0, 9, 1, &mut [])?;
        let mut descriptor = [0; 704];
        self.control(0x81, 6, 0x2200, &mut descriptor)?;
        let digitizer = Digitizer::parse(&descriptor)?;
        let mut maximum = [0; 2];
        self.control(0xa1, 1, 0x030a, &mut maximum)?;
        if maximum != [10, 15] {
            return Err(DEVICE);
        }
        // HID Device Configuration, absolute multi-touch mode, identifier 0.
        self.control(0x21, 9, 0x0321, &mut [0x21, 2, 0])?;
        Ok(digitizer)
    }
}

pub(super) fn run(
    lease: &Lease,
    port: u16,
    saved: Option<&str>,
    mut ready: impl FnMut(String),
    mut frame: impl FnMut(Vec<(u32, f64, f64)>),
) -> Checked<()> {
    let bus = Stream::connect(lease, port)?.find(saved)?;
    let mut stream = Stream::connect(lease, port)?;
    let mut digitizer = stream.attach(&bus)?;
    ready(bus);
    let mut buf = [0; 64];
    loop {
        stream.deadline = None;
        let n = stream.submit(1, [0; 8], &mut buf)?;
        if let Some(active) = digitizer.report(&buf[..n])? {
            frame(active)
        }
    }
}
