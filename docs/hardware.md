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

## Display settings

The Edge answers DDC/CI, the standard that monitors use for their settings, over its display connection. A real Edge gave these values on 31 December 2026, over USB-C to a Mac with an M4 Pro:

| Setting | Code | Value | Highest |
| --- | --- | --- | --- |
| Brightness | `0x10` | 50 | 100 |
| Contrast | `0x12` | 50 | 100 |
| Red | `0x16` | 151 | 255 |
| Green | `0x18` | 127 | 255 |
| Blue | `0x1A` | 139 | 255 |

They match the iCUE defaults in [Corsair's manual](https://www.corsair.com/explorer/gamer/monitors/corsair-xeneon-edge/). The driver sends only the standard's Get and Set requests, only for these five codes, and only to a display with the Edge's ID. It never sends the codes that save settings or reset the display.

The Edge reports colours from 0 to 255 but takes every new value as a percentage. It rounds down, and anything above 100 counts as 100. Sending red its own value of 151 therefore sets it to 255. The driver sends the closest percentage instead:

| Sent to red | 58 | 59 | 60 | 61 | 151 | 236 |
| --- | --- | --- | --- | --- | --- | --- |
| Red afterwards | 147 | 150 | 153 | 155 | 255 | 255 |

No percentage gives exactly 151 or 139, so once red or blue has been changed it can only return to 150 or 140. That is too small a difference to see. These results are from an Edge whose own USB device reports version 2.00. The driver reads every change back, so firmware that behaves differently gives an error.

The display has room for one reply at a time. When two programs asked at once, about 70% of their reads failed. The driver therefore makes threads and apps take turns, using the lock file `direct-edge-display.lock` in the user's temporary folder. Other display utilities don't use that lock, so the driver also repeats a request twice if its reply is lost.

### Mac connections

[MonitorControl](https://github.com/MonitorControl/MonitorControl), a display utility that sends the same requests, lists connections that don't carry them:

- the built-in HDMI port of any M1 Mac, and of the entry-level M2 Mac mini
- DisplayLink docks and adapters

There the driver finds the Edge but reports that it didn't answer. Connect it over USB-C instead.

### Backlight

iCUE has a separate Backlight setting, 95% by default. The Edge doesn't offer it over DDC/CI: it doesn't support the two standard backlight codes, and no other code held 95. The Edge also has a USB device of its own, `1B1C:1D0D`, with 64-byte messages that Corsair doesn't document. iCUE probably uses that. Never send it a guess.

To find the command, record what iCUE sends on a Windows PC:

1. Install [Wireshark](https://www.wireshark.org/download.html). In its installer, tick **Install USBPcap**, which is off by default. Restart the PC.
2. Find the Edge. In Wireshark, click the gear next to each USBPcap interface and read the list under **Attached USB Devices**. Unplug the Edge's USB cable, open the options again and see which entries are gone. Plug it back in.
3. Open the options of that interface once more. Turn off **Capture from all devices connected** and **Capture from newly connected devices**, then tick only the Edge's entries. Otherwise the recording also contains what you type on a USB keyboard.
4. Start recording. In iCUE, set the Edge's Backlight to 90, then 50, then 95. Wait 5 seconds between changes.
5. Stop, and save the recording as `backlight.pcapng`.
6. Do the same with Brightness at 60, 40 and 50, and save it as `brightness.pcapng`.

If moving a slider records nothing, iCUE uses the display connection for it instead.

## Limits

| Limit | Value |
| --- | --- |
| Trial | 30 seconds |
| Missing heartbeats | After 3 seconds, Windows sessions and Mac trials end. A kept Mac session pauses |
| Oldest contact accepted | 250 ms |
| Unread updates | The same happens at 64 |
| Connecting to usbipd-win | 600 ms, then up to 18 seconds for the USB handshake |
| Share check | 20 seconds |
| Waiting for another app to finish with the display's settings | 3 seconds |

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
- [ ] Run the display test in the [README](../README.md#test). Each setting visibly changes and comes back, and touch keeps working.
- [ ] Change the brightness, then unplug the Edge and connect it again. It keeps the new value.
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
- [x] The driver reads all five display settings, also with three apps reading at once. Checked over USB-C on macOS 27.2.1, 31 December 2026.
- [x] Brightness, contrast, red and green change one at a time and go back. Checked over USB-C on macOS 27.2.1, 31 December 2026, by reading the values. Blue wasn't changed.
- [ ] Run the display test in the [README](../README.md#test). Each setting visibly changes and comes back, and touch keeps working.
- [ ] Change the brightness, then unplug the Edge and connect it again. It keeps the new value.
- [ ] End a session with the shortcut, a normal exit, unplugging USB, screen lock and sleep. Touch returns to macOS each time.

### What Eden already tested

Most of the Mac code in this driver comes from Eden. Its 0.8.1 audit records two results from a development build with a real Edge:

- With the app frozen for four seconds, it kept both touch interfaces. It then asked for a new tap.
- After that, all three on-screen lights responded to touch while a document had focus on the main display, which was unaffected.

The audit didn't check taps during the freeze. Eden's notes also mention an earlier report of a click that reached another app. It was never reproduced or confirmed as fixed, so watch for it in the checks above.
