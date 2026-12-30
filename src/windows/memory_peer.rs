//! Test-only, in-process byte stream for environments that disallow TCP listeners.
//! The client opens two connections on the calling thread (enumerate and import).
//! The fake peer runs on a scoped thread and sees exactly the usual protocol bytes.
use std::{
    cell::RefCell,
    io::{self, ErrorKind, Read, Write},
    net::SocketAddr,
    sync::mpsc::{self, Receiver, RecvTimeoutError, Sender},
    time::Duration,
};

thread_local! {
    static INCOMING: RefCell<Option<Sender<Stream>>> = const { RefCell::new(None) };
}

pub(super) struct Listener(Receiver<Stream>);
impl Listener {
    pub(super) fn new() -> Self {
        let (tx, rx) = mpsc::channel();
        INCOMING.with(|slot| slot.replace(Some(tx)));
        Self(rx)
    }
    pub(super) fn accept(&self) -> io::Result<(Stream, ())> {
        self.0
            .try_recv()
            .map(|s| (s, ()))
            .map_err(|_| ErrorKind::WouldBlock.into())
    }
}

pub(super) struct Stream {
    tx: Sender<u8>,
    rx: Receiver<u8>,
    timeout: std::cell::Cell<Duration>,
}
impl Stream {
    pub(super) fn connect_timeout(addr: &SocketAddr, timeout: Duration) -> io::Result<Self> {
        assert!(addr.ip().is_loopback());
        assert_eq!(addr.port(), 3240);
        let (a, b) = mpsc::channel();
        let (c, d) = mpsc::channel();
        let peer = Self {
            tx: a,
            rx: d,
            timeout: timeout.into(),
        };
        INCOMING.with(|slot| {
            slot.borrow()
                .as_ref()
                .ok_or(ErrorKind::NotConnected)?
                .send(peer)
                .map_err(|_| ErrorKind::ConnectionRefused)
        })?;
        Ok(Self {
            tx: c,
            rx: b,
            timeout: timeout.into(),
        })
    }
    pub(super) fn set_read_timeout(&self, d: Option<Duration>) -> io::Result<()> {
        self.timeout.set(d.ok_or(ErrorKind::InvalidInput)?);
        Ok(())
    }
    pub(super) fn set_write_timeout(&self, _: Option<Duration>) -> io::Result<()> {
        Ok(())
    }
    pub(super) fn set_nonblocking(&self, _: bool) -> io::Result<()> {
        Ok(())
    }
    pub(super) fn set_nodelay(&self, _: bool) -> io::Result<()> {
        Ok(())
    }
}
impl Read for Stream {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        if out.is_empty() {
            return Ok(0);
        }
        match self.rx.recv_timeout(self.timeout.get()) {
            Ok(b) => out[0] = b,
            Err(RecvTimeoutError::Disconnected) => return Ok(0),
            Err(RecvTimeoutError::Timeout) => return Err(ErrorKind::TimedOut.into()),
        }
        let mut n = 1;
        // Deliberately fragment transfers to exercise partial-read handling.
        while n < out.len().min(13) {
            let Ok(b) = self.rx.try_recv() else { break };
            out[n] = b;
            n += 1;
        }
        Ok(n)
    }
}
impl Write for Stream {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        for &b in bytes {
            self.tx.send(b).map_err(|_| ErrorKind::BrokenPipe)?;
        }
        Ok(bytes.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
