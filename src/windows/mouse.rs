//! Keep needs a click from a mouse other than the Edge, so that a working
//! pointer is at hand once Windows no longer sees the panel.

/// Whether a raw input device path is a physical USB mouse other than the
/// Edge. Check the device behind the Keep click as well as `has_mouse()`.
pub fn independent_mouse(device: &str) -> bool {
    let path = device.to_ascii_uppercase();
    path.contains("HID#")
        && path.contains("VID_")
        && path.contains("PID_")
        && !path.contains("VID_27C0&PID_0859")
        && !path.contains("VIRTUAL")
        && !path.contains("RDP")
}

/// Whether a physical USB mouse other than the Edge is connected.
#[cfg(windows)]
#[allow(unsafe_code)]
pub fn has_mouse() -> bool {
    use windows_sys::Win32::UI::Input::*;
    let mut count = 0;
    let size = size_of::<RAWINPUTDEVICELIST>() as u32;
    // SAFETY: first count devices, then provide the corresponding storage.
    unsafe {
        if GetRawInputDeviceList(std::ptr::null_mut(), &mut count, size) != 0
            || !(1..=4096).contains(&count)
        {
            return false;
        }
        let mut devices = vec![RAWINPUTDEVICELIST::default(); count as usize];
        let used = GetRawInputDeviceList(devices.as_mut_ptr(), &mut count, size) as usize;
        if used > devices.len() {
            return false;
        }
        devices[..used].iter().any(|d| {
            if d.dwType != RIM_TYPEMOUSE || d.hDevice.is_null() {
                return false;
            }
            let mut name = [0u16; 512];
            let mut n = name.len() as u32;
            GetRawInputDeviceInfoW(d.hDevice, RIDI_DEVICENAME, name.as_mut_ptr().cast(), &mut n)
                != u32::MAX
                && independent_mouse(&super::utf16(&name))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::independent_mouse;

    #[test]
    fn the_edge_and_virtual_pointers_do_not_count_as_a_mouse() {
        assert!(independent_mouse(
            r"\\?\HID#VID_046D&PID_C08B&MI_00#7&2c5d#{378de44c-56ef-11d1-bc8c-00a0c91405dd}"
        ));
        for path in [
            r"\\?\HID#VID_27C0&PID_0859&MI_02#8&11#{378de44c-56ef-11d1-bc8c-00a0c91405dd}",
            r"\\?\hid#vid_27c0&pid_0859&mi_02#8&11#{378de44c-56ef-11d1-bc8c-00a0c91405dd}",
            r"\\?\HID#VID_1234&PID_5678&Virtual#1#{378de44c-56ef-11d1-bc8c-00a0c91405dd}",
            r"\\?\Root#RDP_MOU#0000#{378de44c-56ef-11d1-bc8c-00a0c91405dd}",
            r"\\?\ACPI#PNP0F13#4&1#{378de44c-56ef-11d1-bc8c-00a0c91405dd}",
            "",
        ] {
            assert!(!independent_mouse(path), "{path}");
        }
    }
}
