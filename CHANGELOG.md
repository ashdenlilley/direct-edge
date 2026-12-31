# Changelog

A new last number (0.2.0 to 0.2.1) is safe to take as it is. A new middle number (0.2.x to 0.3.0) means some apps have to change their own code. Those changes are listed first, under **Apps must**. See [Releases and updates](docs/releases.md).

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
