//! Windows has documented functions for this and builds the messages itself.
use super::{Level, MISSING, MULTIPLE, NO_ANSWER, Result, is_edge_path};
use std::ptr::{null, null_mut};
use windows_sys::{
    Win32::{
        Devices::Display::*,
        Foundation::{HANDLE, LPARAM, RECT},
        Graphics::Gdi::*,
    },
    core::BOOL,
};

const DUPLICATED: &str =
    "The XENEON EDGE duplicates another display. Extend the desktop to it and retry.";
/// Asks for a display's full path instead of its short name.
const EDD_GET_DEVICE_INTERFACE_NAME: u32 = 1;

pub struct Monitor(HANDLE);

impl Monitor {
    pub fn find() -> Result<Self> {
        let mut edge = None;
        for screen in screens() {
            let displays = displays(screen);
            if !displays.iter().any(|path| is_edge_path(path)) {
                continue;
            }
            if displays.len() > 1 {
                return Err(DUPLICATED);
            }
            if edge.replace(screen).is_some() {
                return Err(MULTIPLE);
            }
        }
        Self::open(edge.ok_or(MISSING)?)
    }

    fn open(screen: HMONITOR) -> Result<Self> {
        let mut count = 0;
        let mut monitor = PHYSICAL_MONITOR::default();
        // SAFETY: the array has room for the one monitor it is said to have.
        unsafe {
            if GetNumberOfPhysicalMonitorsFromHMONITOR(screen, &mut count) == 0 || count == 0 {
                return Err(NO_ANSWER);
            }
            // With two, nothing says which one is the Edge.
            if count > 1 {
                return Err(DUPLICATED);
            }
            if GetPhysicalMonitorsFromHMONITOR(screen, 1, &mut monitor) == 0 {
                return Err(NO_ANSWER);
            }
        }
        Ok(Self(monitor.hPhysicalMonitor))
    }
}

impl Drop for Monitor {
    fn drop(&mut self) {
        // SAFETY: `open` got this handle, and nothing uses it after this.
        unsafe { DestroyPhysicalMonitor(self.0) };
    }
}

impl super::Link for Monitor {
    fn ask(&self, code: u8) -> Option<Level> {
        let (mut now, mut max) = (0, 0);
        // SAFETY: the handle is open. The type of control may be left out.
        let done = unsafe {
            GetVCPFeatureAndVCPFeatureReply(self.0, code, null_mut(), &mut now, &mut max)
        };
        if done == 0 {
            return None;
        }
        Some(Level {
            now: now.try_into().ok()?,
            max: max.try_into().ok()?,
        })
    }

    fn send(&self, code: u8, value: u16) {
        // SAFETY: the handle is open. `set` reads the value back to check it.
        unsafe { SetVCPFeature(self.0, code, value.into()) };
    }
}

/// Every part of the desktop that has its own screen.
fn screens() -> Vec<HMONITOR> {
    unsafe extern "system" fn add(screen: HMONITOR, _: HDC, _: *mut RECT, list: LPARAM) -> BOOL {
        // SAFETY: this is the list below, which outlives the enumeration.
        unsafe { (*(list as *mut Vec<HMONITOR>)).push(screen) };
        1
    }
    let mut list: Vec<HMONITOR> = Vec::new();
    // SAFETY: Windows only calls `add` before this returns.
    unsafe { EnumDisplayMonitors(null_mut(), null(), Some(add), &raw mut list as LPARAM) };
    list
}

/// The paths of the displays that show one screen. Duplicated displays share it.
fn displays(screen: HMONITOR) -> Vec<String> {
    let mut info = MONITORINFOEXW::default();
    info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
    // SAFETY: cbSize tells Windows that this is the longer structure.
    if unsafe { GetMonitorInfoW(screen, (&raw mut info).cast()) } == 0 {
        return Vec::new();
    }
    (0..)
        .map_while(|index| {
            let mut display = DISPLAY_DEVICEW {
                cb: size_of::<DISPLAY_DEVICEW>() as u32,
                ..Default::default()
            };
            // SAFETY: Windows filled in the nul-terminated name, and cb is set.
            let found = unsafe {
                EnumDisplayDevicesW(
                    info.szDevice.as_ptr(),
                    index,
                    &mut display,
                    EDD_GET_DEVICE_INTERFACE_NAME,
                )
            };
            (found != 0).then_some(display)
        })
        .filter(|display| display.StateFlags & DISPLAY_DEVICE_ACTIVE != 0)
        .map(|display| {
            let path = display.DeviceID.split(|c| *c == 0).next().unwrap_or(&[]);
            String::from_utf16_lossy(path)
        })
        .collect()
}
