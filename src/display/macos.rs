//! Apple has no public way to reach an external display's settings. Display
//! utilities use these IOKit functions on Apple silicon. They are looked up
//! when needed, so a macOS version without them gives an error and the app
//! still opens.
use super::{Level, MISSING, MULTIPLE, Result, ddc};
use std::{
    ffi::{CStr, c_char, c_void},
    mem::transmute,
    ptr::{null, without_provenance_mut},
    thread::sleep,
    time::Duration,
};

const APPLE_SILICON: &str = "Display settings need a Mac with Apple silicon.";
const UNAVAILABLE: &str = "This version of macOS doesn't offer display settings.";
/// The display's I2C address, and the address this Mac sends from.
const CHIP: u32 = 0x37;
const HOST: u32 = 0x51;
/// DDC/CI allows a display 40 ms to prepare a reply and 50 ms to apply a change.
const PAUSE: Duration = Duration::from_millis(60);

type Ref = *const c_void;
type Create = unsafe extern "C" fn(Ref, u32) -> Ref;
type CopyEdid = unsafe extern "C" fn(Ref, *mut Ref) -> i32;
type Transfer = unsafe extern "C" fn(Ref, u32, u32, *mut c_void, u32) -> i32;

#[link(name = "IOKit", kind = "framework")]
unsafe extern "C" {
    fn IOServiceMatching(name: *const c_char) -> Ref;
    fn IOServiceGetMatchingServices(port: u32, matching: Ref, found: *mut u32) -> i32;
    fn IOIteratorNext(iterator: u32) -> u32;
    fn IOObjectRelease(object: u32) -> i32;
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFRelease(value: Ref);
    fn CFGetTypeID(value: Ref) -> usize;
    fn CFDataGetTypeID() -> usize;
    fn CFDataGetLength(data: Ref) -> isize;
    fn CFDataGetBytePtr(data: Ref) -> *const u8;
}

unsafe extern "C" {
    fn dlsym(library: *mut c_void, name: *const c_char) -> *mut c_void;
}

/// One Core Foundation reference that must be released.
struct Owned(Ref);
impl Owned {
    fn new(value: Ref) -> Option<Self> {
        (!value.is_null()).then_some(Self(value))
    }
}
impl Drop for Owned {
    fn drop(&mut self) {
        // SAFETY: this wrapper owns one reference.
        unsafe { CFRelease(self.0) }
    }
}

/// One IOKit object that must be released.
struct Object(u32);
impl Object {
    fn new(value: u32) -> Option<Self> {
        (value != 0).then_some(Self(value))
    }
}
impl Drop for Object {
    fn drop(&mut self) {
        // SAFETY: this wrapper owns one reference.
        unsafe { IOObjectRelease(self.0) };
    }
}

struct Calls {
    create: Create,
    copy_edid: CopyEdid,
    read: Transfer,
    write: Transfer,
}
impl Calls {
    fn load() -> Option<Self> {
        let find = |name: &CStr| {
            let everywhere = without_provenance_mut(usize::MAX - 1); // RTLD_DEFAULT
            // SAFETY: the name is nul-terminated. IOKit is linked above.
            let address = unsafe { dlsym(everywhere, name.as_ptr()) };
            (!address.is_null()).then_some(address)
        };
        // SAFETY: Apple doesn't document these. The types are the ones that
        // open source display utilities use.
        unsafe {
            Some(Self {
                create: transmute::<*mut c_void, Create>(find(c"IOAVServiceCreateWithService")?),
                copy_edid: transmute::<*mut c_void, CopyEdid>(find(c"IOAVServiceCopyEDID")?),
                read: transmute::<*mut c_void, Transfer>(find(c"IOAVServiceReadI2C")?),
                write: transmute::<*mut c_void, Transfer>(find(c"IOAVServiceWriteI2C")?),
            })
        }
    }

    fn is_edge(&self, display: &Owned) -> bool {
        let mut data = null();
        // SAFETY: a successful call stores one CFData that this function owns.
        // Its bytes are only read while it is alive.
        unsafe {
            let result = (self.copy_edid)(display.0, &mut data);
            let Some(data) = Owned::new(data) else {
                return false;
            };
            if result != 0 || CFGetTypeID(data.0) != CFDataGetTypeID() {
                return false;
            }
            let (bytes, length) = (CFDataGetBytePtr(data.0), CFDataGetLength(data.0));
            !bytes.is_null()
                && length > 0
                && ddc::is_edge(std::slice::from_raw_parts(bytes, length as usize))
        }
    }
}

pub struct Monitor {
    calls: Calls,
    display: Owned,
}

impl Monitor {
    pub fn find() -> Result<Self> {
        if cfg!(not(target_arch = "aarch64")) {
            return Err(APPLE_SILICON);
        }
        let calls = Calls::load().ok_or(UNAVAILABLE)?;
        let mut found = 0;
        // SAFETY: the search consumes the matching rule and stores one iterator.
        let result = unsafe {
            let rule = IOServiceMatching(c"DCPAVServiceProxy".as_ptr());
            IOServiceGetMatchingServices(0, rule, &mut found)
        };
        let connections = Object::new(found).filter(|_| result == 0).ok_or(MISSING)?;
        let mut edge = None;
        // SAFETY: the iterator is alive, and each service it returns is owned.
        while let Some(service) = Object::new(unsafe { IOIteratorNext(connections.0) }) {
            // SAFETY: the service is alive. A display that can't be reached this
            // way, such as a built-in one, returns null.
            let display = Owned::new(unsafe { (calls.create)(null(), service.0) });
            if let Some(display) = display.filter(|display| calls.is_edge(display))
                && edge.replace(display).is_some()
            {
                return Err(MULTIPLE);
            }
        }
        let display = edge.ok_or(MISSING)?;
        Ok(Self { calls, display })
    }

    fn write<const N: usize>(&self, mut message: [u8; N]) -> bool {
        // SAFETY: the display is alive, and the message and its length match.
        let result = unsafe {
            (self.calls.write)(
                self.display.0,
                CHIP,
                HOST,
                message.as_mut_ptr().cast(),
                N as u32,
            )
        };
        sleep(PAUSE);
        result == 0
    }
}

impl super::Link for Monitor {
    fn ask(&self, code: u8) -> Option<Level> {
        if !self.write(ddc::get(code)) {
            return None;
        }
        let mut reply = [0; ddc::REPLY_LEN];
        // SAFETY: the display is alive, and the buffer and its length match.
        let result = unsafe {
            (self.calls.read)(
                self.display.0,
                CHIP,
                HOST,
                reply.as_mut_ptr().cast(),
                ddc::REPLY_LEN as u32,
            )
        };
        ddc::level(code, &reply).filter(|_| result == 0)
    }

    fn send(&self, code: u8, value: u16) {
        self.write(ddc::set(code, value));
    }
}
