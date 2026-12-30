# Hardware notes

The driver recognises one controller and layout, and refuses anything else. The layouts come from two public projects: [Myseri/xeneon-edge-multitouch-macos](https://github.com/Myseri/xeneon-edge-multitouch-macos/tree/main/docs) for the touch reports and [MorganZ/xeneon-edge-touch-macos](https://github.com/MorganZ/xeneon-edge-touch-macos/blob/main/Driver.swift) for the mouse report. A real Edge connected to a Mac matched the USB ID, release, interfaces, descriptor and report sizes, and display ID below.

## Controller

USB `27C0:0859` (WCH), device release 0150, three HID interfaces:

| Interface | Role | Endpoint | Descriptor | Input report |
| --- | --- | --- | --- | --- |
| 0 | Touch, 10 fingers | `0x81` | 704 bytes | 54 bytes, ID `0x0D` |
| 1 | Vendor, never opened | | | |
| 2 | Absolute mouse, 1 finger | `0x83` | 80 bytes | 7 bytes, ID `7` |

- Touch coordinates run to 16383 across and 9599 down. The driver reports both as 0 to 1.
- On Windows the driver reads feature report `0x0A` and expects `[10, 15]`. It then writes `[0x21, 2, 0]` to interface 0 to turn on multi-touch. The only other request that changes anything is the standard one that selects the USB configuration.
- On macOS it opens interfaces 0 and 2 and writes nothing, so the Edge stays in one-finger mode.
- The panel is 2560 × 720. Its display ID is vendor `0x0E58`, model `0xED00`.

A USB ID alone doesn't prove which screen was touched. The trial does, because the user sees the dots under their fingers.

## Limits

| Limit | Value |
| --- | --- |
| Trial | 30 seconds |
| Missing heartbeats | After 3 seconds, Windows sessions and Mac trials end. A kept Mac session pauses |
| Oldest contact accepted | 250 ms |
| Unread updates | The same happens at 64 |
| Connecting to usbipd-win | 600 ms, then up to 18 seconds for the USB handshake |
| Share check | 20 seconds |

On Windows a closed session can take up to 150 ms to let go of the controller. Starting a new one within that time can fail once with an error. Trying again works. On macOS, closing a session waits until the controller is free, which takes up to 80 ms.

## Open checks

Only the ticked checks have been done with this driver. Keep Edge Direct labelled Beta until the rest are. For each run, note the date, app version, Windows or macOS build, cable and result.

Start with `cargo run --example monitor`. It needs none of the apps, so it separates driver problems from app problems.

### Windows

- [x] Run the three script tests in Windows PowerShell 5.1. Passed on GitHub's `windows-latest`, 31 December 2026.
- [ ] Set up a new share, recheck it with **S** and remove it with **U**.
- [ ] Recheck and remove a share made by Odyssey or Clutch.
- [ ] Run the monitor. All four corners read correctly, two fingers appear together, the picture stays on, the cursor stays still and the front window keeps focus.
- [ ] Keep a trial by clicking with a USB mouse while a game is in front. A click from the Edge or a Bluetooth mouse is refused.
- [ ] Restart the app. It checks the share and reconnects without a new trial.
- [ ] End a session in each of these ways: the shortcut, a normal exit, ending the app in Task Manager, a frozen page, unplugging USB, and sleep. Touch returns to Windows and no old tap does anything.
- [ ] Make at least 50 taps in each game and display mode you use, with steering held. No focus changes, cursor jumps, missed taps or double taps.

### macOS

- [x] The driver recognises the panel and both report layouts without opening it. Checked on macOS 27.2.1, 31 December 2026.
- [ ] Start a test with the USB cable unplugged. The app says the cable is missing, and macOS doesn't ask for permission.
- [ ] Allow Input Monitoring, then run the monitor. The cursor stays still while you tap.
- [ ] Pass the two corner targets, keep the trial and tap once more.
- [ ] Restart the app. It resumes without a trial and needs one complete tap. After you move the cable to another USB port, it asks for a new trial.
- [ ] Work in another app for 10 minutes and tap the panel now and then. Touch stays on, no typed characters are lost and focus doesn't move.
- [ ] After Keep, freeze the app for 5 seconds and tap while it is frozen. Nothing happens on either screen. When the app continues, it asks for one tap, and one is enough.
- [ ] After Keep, put another window over part of the panel. Taps on that part do nothing, and touch works again after one tap once it is clear.
- [ ] End a session with the shortcut, a normal exit, unplugging USB, screen lock and sleep. Touch returns to macOS each time.

### What Eden already tested

Most of the Mac code in this driver comes from Eden. Its 0.8.1 audit records two results from a development build with a real Edge:

- With the app frozen for four seconds, it kept both touch interfaces. It then asked for a new tap.
- After that, all three on-screen lights responded to touch while a document had focus on the main display, which was unaffected.

The audit didn't check taps during the freeze. Eden's notes also mention an earlier report of a click that reached another app. It was never reproduced or confirmed as fixed, so watch for it in the checks above.
