//! The controller through WinUSB. Only one program at a time can open a WinUSB
//! device, so nothing can take the Edge away from the app that holds it.
use super::{
    Checked,
    controller::Found,
    edge::{Device, LOST, PACKET},
    utf16,
};
use std::{
    cell::{Cell, UnsafeCell},
    fs::{File, OpenOptions},
    os::windows::{
        fs::OpenOptionsExt,
        io::{AsRawHandle, HandleOrNull, OwnedHandle},
    },
    ptr::{null, null_mut},
    time::Duration,
};
use windows_sys::{
    Win32::{
        Devices::{DeviceAndDriverInstallation::*, Usb::*},
        Foundation::*,
        Storage::FileSystem::FILE_FLAG_OVERLAPPED,
        System::{IO::OVERLAPPED, Threading::*},
    },
    core::GUID,
};

/// The same ID as in `windows/direct-edge.inf`. Apps find the driver by it, and
/// the download link always gives the newest one, so no later driver may drop it.
const INTERFACE: GUID = GUID::from_u128(0xe58ed9b2_9ceb_433d_b2e2_5387a411665a);
const TOUCH: u8 = 0x81;
/// With several reads waiting, the USB hardware never has to skip a poll while
/// this thread handles a report.
const READS: usize = 4;
pub(super) const BUSY: &str = "Another app is using the Edge. Close it, then try again.";
const START: &str = "The Edge didn't respond. Reconnect its USB cable.";

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

/// Reads one of Configuration Manager's lists. A device can arrive between
/// asking for the size and reading the list, so ask again if it no longer fits.
fn list(
    size: impl Fn(&mut u32) -> CONFIGRET,
    read: impl Fn(&mut [u16]) -> CONFIGRET,
) -> Vec<String> {
    loop {
        let mut length = 0;
        if size(&mut length) != CR_SUCCESS {
            return vec![];
        }
        let mut text = vec![0; length as usize];
        match read(&mut text) {
            CR_SUCCESS => {
                return String::from_utf16_lossy(&text)
                    .split_terminator('\0')
                    .filter(|item| !item.is_empty())
                    .map(Into::into)
                    .collect();
            }
            CR_BUFFER_SMALL => {}
            _ => return vec![],
        }
    }
}

/// Every connected device with this USB ID.
pub(super) fn connected(id: &str) -> Vec<Found> {
    let id = wide(id);
    let flags = CM_GETIDLIST_FILTER_ENUMERATOR | CM_GETIDLIST_FILTER_PRESENT;
    // SAFETY: `id` ends in a zero, and each buffer is passed with its length.
    let ids = list(
        |size| unsafe { CM_Get_Device_ID_List_SizeW(size, id.as_ptr(), flags) },
        |text| unsafe {
            CM_Get_Device_ID_ListW(id.as_ptr(), text.as_mut_ptr(), text.len() as u32, flags)
        },
    );
    ids.into_iter()
        .map(|instance| Found {
            hub: hub(&instance),
            instance,
        })
        .collect()
}

fn hub(instance: &str) -> Option<String> {
    let id = wide(instance);
    let (mut device, mut parent, mut text) = (0, 0, [0; 256]);
    // SAFETY: as above. The handles are plain numbers and need no closing.
    let found = unsafe {
        CM_Locate_DevNodeW(&mut device, id.as_ptr(), CM_LOCATE_DEVNODE_NORMAL) == CR_SUCCESS
            && CM_Get_Parent(&mut parent, device, 0) == CR_SUCCESS
            && CM_Get_Device_IDW(parent, text.as_mut_ptr(), text.len() as u32, 0) == CR_SUCCESS
    };
    found.then(|| utf16(&text))
}

/// The path that opens this Edge, if the Direct Edge driver is running it.
pub(super) fn interface(instance: &str) -> Option<String> {
    let id = wide(instance);
    let flags = CM_GET_DEVICE_INTERFACE_LIST_PRESENT;
    // SAFETY: as in `connected`.
    list(
        |size| unsafe { CM_Get_Device_Interface_List_SizeW(size, &INTERFACE, id.as_ptr(), flags) },
        |text| unsafe {
            CM_Get_Device_Interface_ListW(
                &INTERFACE,
                id.as_ptr(),
                text.as_mut_ptr(),
                text.len() as u32,
                flags,
            )
        },
    )
    .pop()
}

/// A read that Windows completes later. Until then Windows may write to it, so
/// it stays at one address and nothing here looks inside.
struct Read {
    overlapped: UnsafeCell<OVERLAPPED>,
    packet: UnsafeCell<[u8; PACKET]>,
    done: OwnedHandle,
    queued: Cell<bool>,
}
impl Read {
    fn new() -> Checked<Self> {
        // SAFETY: a new event without a name. This owns it.
        let done = unsafe { HandleOrNull::from_raw_handle(CreateEventW(null(), 1, 0, null())) };
        let done = OwnedHandle::try_from(done).map_err(|_| START)?;
        let overlapped = OVERLAPPED {
            hEvent: done.as_raw_handle(),
            ..Default::default()
        };
        Ok(Self {
            overlapped: overlapped.into(),
            packet: [0; PACKET].into(),
            done,
            queued: false.into(),
        })
    }
}

struct WinUsb {
    usb: WINUSB_INTERFACE_HANDLE,
    reads: Box<[Read]>,
    next: usize,
    /// Closes after `usb` is freed.
    _file: File,
}

/// Opens the Edge for this thread alone.
pub(super) fn open(instance: &str) -> Checked<Box<dyn Device>> {
    hurry();
    let path = interface(instance).ok_or(LOST)?;
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .share_mode(0)
        .custom_flags(FILE_FLAG_OVERLAPPED)
        .open(path)
        .map_err(|e| match e.raw_os_error().map(|code| code as u32) {
            Some(ERROR_ACCESS_DENIED | ERROR_SHARING_VIOLATION) => BUSY,
            _ => LOST,
        })?;
    let reads = (0..READS).map(|_| Read::new()).collect::<Checked<_>>()?;
    let mut usb = null_mut();
    // SAFETY: `file` stays open for as long as `usb` is used.
    if unsafe { WinUsb_Initialize(file.as_raw_handle(), &mut usb) } == 0 {
        return Err(START);
    }
    let device = WinUsb {
        usb,
        reads,
        next: 0,
        _file: file,
    };
    // Reads go straight to the USB stack instead of through WinUSB's own queue.
    device.policy(TOUCH, RAW_IO, &1u8)?;
    // Milliseconds, so that a dead controller can't hold up closing.
    device.policy(0, PIPE_TRANSFER_TIMEOUT, &1000u32)?;
    for read in &device.reads {
        device.queue(read)?;
    }
    Ok(Box::new(device))
}

/// Keeps a busy game from delaying touches. This thread does very little work.
fn hurry() {
    let full_speed = THREAD_POWER_THROTTLING_STATE {
        Version: THREAD_POWER_THROTTLING_CURRENT_VERSION,
        ControlMask: THREAD_POWER_THROTTLING_EXECUTION_SPEED,
        StateMask: 0,
    };
    // SAFETY: both calls only affect this thread. If Windows refuses either one,
    // touch still works.
    unsafe {
        SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_TIME_CRITICAL);
        SetThreadInformation(
            GetCurrentThread(),
            ThreadPowerThrottling,
            (&raw const full_speed).cast(),
            size_of_val(&full_speed) as u32,
        );
    }
}

impl WinUsb {
    fn policy<T>(&self, pipe: u8, policy: WINUSB_PIPE_POLICY, value: &T) -> Checked<()> {
        let size = size_of::<T>() as u32;
        // SAFETY: Windows copies `size` bytes of `value` during the call.
        let set = unsafe {
            WinUsb_SetPipePolicy(self.usb, pipe, policy, size, (&raw const *value).cast())
        };
        if set == 0 { Err(START) } else { Ok(()) }
    }

    fn queue(&self, read: &Read) -> Checked<()> {
        // SAFETY: this read isn't queued, so only this thread uses its memory.
        // `Drop` keeps that memory until Windows has finished with it.
        let queued = unsafe {
            ResetEvent(read.done.as_raw_handle());
            WinUsb_ReadPipe(
                self.usb,
                TOUCH,
                read.packet.get().cast(),
                PACKET as u32,
                null_mut(),
                read.overlapped.get(),
            ) != 0
                || GetLastError() == ERROR_IO_PENDING
        };
        read.queued.set(queued);
        if queued { Ok(()) } else { Err(LOST) }
    }
}

impl Device for WinUsb {
    fn configuration(&mut self, out: &mut [u8]) -> Checked<usize> {
        let mut length = 0;
        // SAFETY: the buffer is passed with its length.
        let read = unsafe {
            WinUsb_GetDescriptor(
                self.usb,
                USB_CONFIGURATION_DESCRIPTOR_TYPE as u8,
                0,
                0,
                out.as_mut_ptr(),
                out.len() as u32,
                &mut length,
            )
        };
        if read == 0 {
            return Err(START);
        }
        Ok(length as usize)
    }

    fn control(&mut self, kind: u8, request: u8, value: u16, data: &mut [u8]) -> Checked<usize> {
        let setup = WINUSB_SETUP_PACKET {
            RequestType: kind,
            Request: request,
            Value: value,
            Index: 0,
            Length: data.len() as u16,
        };
        let mut length = 0;
        // SAFETY: without an OVERLAPPED, this returns only when the request is
        // finished and Windows no longer uses `data`.
        let done = unsafe {
            WinUsb_ControlTransfer(
                self.usb,
                setup,
                data.as_mut_ptr(),
                data.len() as u32,
                &mut length,
                null(),
            )
        };
        if done == 0 {
            return Err(START);
        }
        Ok(length as usize)
    }

    fn read(&mut self, wait: Duration) -> Checked<Option<([u8; PACKET], usize)>> {
        // Windows completes them in the order they were queued.
        let read = &self.reads[self.next];
        // SAFETY: the event belongs to `read`.
        match unsafe { WaitForSingleObject(read.done.as_raw_handle(), wait.as_millis() as u32) } {
            WAIT_OBJECT_0 => {}
            WAIT_TIMEOUT => return Ok(None),
            _ => return Err(LOST),
        }
        read.queued.set(false);
        let mut length = 0;
        // SAFETY: the event says that Windows has finished with this read.
        let packet = unsafe {
            if WinUsb_GetOverlappedResult(self.usb, read.overlapped.get(), &mut length, 0) == 0 {
                return Err(LOST);
            }
            *read.packet.get()
        };
        self.queue(read)?;
        self.next = (self.next + 1) % READS;
        Ok(Some((packet, length as usize)))
    }
}

impl Drop for WinUsb {
    fn drop(&mut self) {
        // SAFETY: `usb` is still open. Cancelled reads count as finished only once
        // Windows says so, and their memory is freed after that.
        unsafe {
            WinUsb_AbortPipe(self.usb, TOUCH);
            for read in self.reads.iter().filter(|read| read.queued.get()) {
                WinUsb_GetOverlappedResult(self.usb, read.overlapped.get(), &mut 0, 1);
            }
            WinUsb_Free(self.usb);
        }
    }
}
