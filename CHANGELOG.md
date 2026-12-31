# Changelog

A new last number (0.2.0 to 0.2.1) is safe to take as it is. A new middle number (0.2.x to 0.3.0) means some apps have to change their own code. Those changes are listed first, under **Apps must**. See [Releases and updates](docs/releases.md).

## 0.3.0 - 2026-12-31

Windows gets its own driver and installer. They replace usbipd-win, which carried every touch over a network connection inside the PC. Nobody has used the new driver with a real Edge yet.

**Apps must**

- **Windows:** offer the [driver installer](https://github.com/ashdenlilley/direct-edge/releases/latest/download/Direct-Edge-Setup.exe) in your app's own installer, and in the app when `verify()` returns `DRIVER_NEEDED`. People install it once for all their apps. The link never changes. For NSIS, include `windows/direct-edge.nsh`, which adds a box that downloads and opens the newest one.
- **Windows:** use `Controller` instead of `Share`, and its `instance` instead of the bus ID in `sync`, `test` and `select`. The `bus` in the `edge` payload is now that `instance` too. Consent saved with an older version still loads.
- **Windows:** change texts that say Windows gets touch back. While the driver is installed, a released Edge ignores taps. For the same reason, don't release touch when the page is slow or the PC goes to sleep.
- **Windows:** stop shipping `Edge-Direct.ps1`, `Verify-Edge.ps1` and the usbipd-win installer. They are gone from this repo.

The [migration guide](docs/migration.md) has the steps for each app.

**Added**

- **Windows:** the driver gives the Edge's touch controller to WinUSB, on every USB port and from the moment it is connected. Windows never makes a mouse or a touchscreen out of it, so it can't move the cursor or take focus.
- **Windows:** one app opens the controller at a time. Any other app gets an error until the first one lets go.
- **Windows:** four reads always wait in the USB driver, and a high-priority thread passes each touch on at once.
- **Windows:** after Keep, a slow page only pauses touch. An unplugged cable or a sleeping PC interrupts it, and it comes back by itself.
- **Windows:** `verify()` takes a few milliseconds instead of up to 20 seconds, and needs no thread.
- **Windows:** **Direct Edge touch test** in the Start menu prints every touch, without any app or Rust.

**Fixed**

- **Windows:** closing a session waits for the controller, so the next one can no longer fail by starting too soon.

## 0.2.1 - 2026-12-31

**Added**

- **Display settings:** `direct_edge::display` reads and changes the Edge's own brightness, contrast and red, green and blue levels, on Windows and on Macs with Apple silicon. It is separate from touch, so apps can take this release without changing anything. It needs Rust 1.89 or later. Brightness, contrast, red and green were changed on a real Edge from a Mac. Blue and Windows haven't been tried on one. iCUE's Backlight setting isn't included yet.

## 0.2.0 - 2026-12-31

Merges the driver changes Eden made up to 0.8.2 and fixes two problems found in them. Clutch 0.2.1 and Odyssey 0.7.1 had no driver changes.

**Apps must**

- **macOS:** handle `Update::Rearm`. Call `gate.rearm()`, send the cancel it returns and ask for one complete tap.

**Added**

- **macOS:** after Keep, a stalled page or a bad report no longer turns the Edge back into a mouse. The app holds on to it, drops any waiting touch and asks for one tap. Unplugging the Edge still ends the session.
- **macOS:** `Gate::visible` checks that the app's window is still on top where the finger is, including on lift. `Gate::rearm` pauses touch when it isn't.
- **macOS:** `MISSING`, so an app can wait for a late USB connection at login.
- **Windows:** `Input::single_touch()` for apps that only use taps. The default still accepts up to 10 fingers, because Odyssey and Clutch use pinches.
- **Page:** `shielded: true` in the `edge` payload pauses touch while something covers the window.

**Fixed**

- **Windows:** a tap queued just before the connection ended can no longer act afterwards, and the app always gets the real reason it ended.
- **macOS:** an idle mouse report from the Edge no longer ends a touch.
- **macOS:** an idle Edge wakes the CPU about 12 times a second instead of 50.

The two problems, both on macOS:

- After an interruption with a finger down, Eden 0.8.2 ignores the tap it asks for and needs a second one. Here one is enough.
- If the Edge changes report mode, Eden 0.8.2 rejects every later tap. Here it takes one tap to recover.

## 0.1.0 - 2026-12-30

First shared version, from the drivers in Odyssey 0.7.1, Clutch 0.2.0 and Eden.
