# Direct Edge

One shared touch driver for the Corsair XENEON EDGE, for Odyssey, Clutch and Eden on Windows and macOS.

By default the Edge acts as a mouse, so a tap on the panel can move the cursor or take focus from a game on the main screen. Direct Edge takes the touch controller away from the operating system and gives its raw contacts to one app. The picture on the panel is unaffected, and the driver never sends mouse, keyboard or touch input of its own.

> **Status: beta.** This shared version passes its automated tests on Windows and macOS, and recognises a real Edge on a Mac. Nobody has tapped one with it yet, and it has never been used with an Edge on Windows. Its Mac code comes from Eden, where a build of 0.8.1 passed a touch test on a real Edge. See the [open hardware checks](docs/hardware.md#open-checks).

Change the driver only here. Each app then takes a new release with one command: see [Releases and updates](docs/releases.md). The apps still have their own copies for now, and the [migration guide](docs/migration.md) has the steps to replace them.

## How it works

| | Windows | macOS |
| --- | --- | --- |
| Method | Imports the whole USB controller through a local [usbipd-win](https://github.com/dorssel/usbipd-win) share | Opens the controller's touch and mouse interfaces exclusively through IOKit |
| One-time setup | [Install usbipd-win 5.3.0 and share the Edge](docs/edge-direct.md) | Allow Input Monitoring for the app |
| Fingers | Up to 10, or 1 with `Input::single_touch()` | 1 |
| Trial | Two fingers together | Two corner targets |
| Release shortcut | Ctrl+Alt+F10 | Control+Option+F10 |
| If the app freezes | Touch returns to Windows after 3 seconds | A trial ends after 3 seconds. After Keep, touch pauses but stays with the app |
| Module | `direct_edge::windows` | `direct_edge::macos` |

A session starts as a 30-second trial that only draws dots. The user keeps it by clicking with a separate mouse. On Windows the next tap works a control straight away, while macOS needs one complete tap first. On later starts the app can reconnect without a trial if nothing has changed. Touch goes back to the operating system when the app releases it or exits. Only one app can hold the Edge at a time.

## Contents

| Path | Purpose |
| --- | --- |
| `src/windows.rs`, `src/windows/` | Windows session, USB/IP client, share and mouse checks |
| `src/macos.rs`, `src/macos/` | macOS reader and tap rules |
| `src/hid.rs` | Touch report decoder used by both |
| `web/edge-touch.mjs` | Page module that turns contacts into button actions and gestures |
| `windows/Edge-Direct.ps1` | Sets up, rechecks and removes the USB share. Ship it with each app |
| `windows/Verify-Edge.ps1` | Read-only share check, embedded in the crate |
| `windows/bundle-edge.mjs` | Downloads the pinned usbipd-win installer, its source and notices for packaging |
| `examples/monitor.rs` | Prints touches from a connected Edge without any app |
| `scripts/version.mjs` | Keeps the version number the same everywhere when you release |

## Add it to an app

npm fetches a release into `node_modules/direct-edge`, and Cargo builds the crate from that same folder. The Rust code, page module and Windows scripts therefore always have the same version.

1. In `package.json`, add the driver and an update command:

   ```json
   "dependencies": {
     "direct-edge": "github:ashdenlilley/direct-edge#semver:^0.2.0"
   },
   "scripts": {
     "edge:update": "npm update direct-edge && cargo tree --depth 0 -p direct-edge"
   }
   ```

2. Add this line to `.npmrc` beside it. Without it, npm 12 refuses to install anything from Git.

   ```ini
   allow-git=root
   ```

3. In `Cargo.toml`, add the crate:

   ```toml
   [dependencies]
   direct-edge = { path = "node_modules/direct-edge" }
   ```

   If `Cargo.toml` is in another folder, adjust that path and add `--manifest-path <folder>/Cargo.toml` to the update command.

4. Run `npm install`, then `cargo check`. Commit `package-lock.json` and `Cargo.lock`.

If the app builds on GitHub, run `npm ci` before any Cargo step. Copy `Edge-Direct.ps1` into the Windows package from `node_modules/direct-edge/windows/`.

## Use it in the app

### Windows

```rust
use direct_edge::windows::{Input, verify};

// On a worker thread. This can take 20 seconds.
let share = verify()?;

// On the UI thread, with the test panel open and the window covering the Edge.
let mut input = Input::default();
input.sync(display_id, None, true, Some(true), wake.clone(), &mut emit);
input.test(&share.bus, wake, &mut emit);

// Each time `wake` runs, and each time the page sends its heartbeat.
input.drain(Some(window_handle), &mut emit);
input.heartbeat();

// When the user clicks Keep with a separate mouse.
input.select(true, |_| save_consent(&share), &mut emit);
```

`emit` receives an event name and its payload. The names are listed on `windows::Emit`.

### macOS

```rust
use direct_edge::macos::{Gate, Reader, Update, prepare, usb_status};

// Any time, for example on a settings page. This never opens the Edge.
show_status(usb_status());

// When the user starts a test. macOS may ask for Input Monitoring here, but
// only if the Edge was found.
let location = prepare(usb_status(), true)?;
let mut reader = Reader::start(location, false, wake)?;
let mut gate = Gate::default();

// Each time the page sends its heartbeat or answers a ping.
reader.heartbeat();

// Each time `wake` runs.
for update in reader.drain() {
    match update {
        Update::Connected => show_targets(),
        Update::Ping(at) => ask_page(at),
        // The page stalled or a report was bad. The Edge still belongs to the app.
        Update::Rearm => {
            if let Some(cancel) = gate.rearm() {
                deliver(cancel);
            }
            ask_for_one_tap();
        }
        Update::Frame { contacts, at } if at < layout_changed => gate.discard(!contacts.is_empty()),
        // Something covers the window at this point, so the touch isn't for the app.
        Update::Frame { contacts, .. } if !gate.visible(&contacts, window_is_front) => {
            if let Some(cancel) = gate.rearm() {
                deliver(cancel);
            }
            gate.discard(!contacts.is_empty());
            ask_for_one_tap();
        }
        Update::Frame { contacts, at } => {
            if let Some(event) = gate.frame(&contacts, at, panel_open) {
                deliver(event);
            }
        }
        Update::Lost(reason) => release(reason),
    }
}

// When the user clicks Keep with a separate mouse.
let kept = gate.can_keep() && reader.keep() && gate.keep();
```

To skip the trial on a later start, call `prepare` with `false`, `Reader::start` with `true`, and use `Gate::resume()`. macOS then never shows a permission prompt.

### Page

```js
import { activeEdgeBus, createEdgeTouch } from 'direct-edge/edge-touch';

const touch = createEdgeTouch({ onAction: ({ action }) => run(action) });
window.receive = ({ type, payload }) => {
  if (type === 'edge') showTouchOn(Boolean(activeEdgeBus(payload)));
  touch.handle(type, payload);
};
touch.setContext({ session, layout, preview });
setInterval(() => send({ type: 'heartbeat' }), 500);
```

Buttons need `data-edge-action="name"`. Add `data-edge-gesture` to surfaces that need drags or pinches. On macOS, also pass `pinnedVisible`, because WebKit can report the page as hidden while you work in another app.

## What each app must do

The driver can't see the app's window, page or settings, so these rules are the app's job. Skipping one can send a tap to the wrong control or leave the user without a working pointer.

1. **Check the window.** Report `ready` only while the window exactly covers one extended, unmirrored 2560 × 720 Edge.
2. **Check the setup before every connection.** On Windows, save the whole `Share` when the user keeps a trial. On the next start, connect only if `verify()` returns the same share. On macOS, save the display and USB location, and resume only if both are the same. Otherwise run a new trial.
3. **Reserve the release shortcut before a trial**, and refuse the trial if another app holds it.
4. **Send a heartbeat from the page** about every 500 ms, so a frozen page can't act on touches. On macOS, also answer each `Ping`: run a short script in the page and call `heartbeat` if its result returns within 750 ms. The page's own timer can slow down while another app has focus.
5. **Accept Keep only from a separate mouse.** On Windows, check the device behind the click with `independent_mouse` and call `has_mouse`. Only USB mice count. Bluetooth mice don't.
6. **Call `interrupt` before a page or layout change**, so a touch that began on one control can't finish on another. On macOS, also `discard` frames from before the change and check that the window is `visible` under the finger, as in the example above. On Windows the driver drops old frames itself.
7. **Deliver contacts with `contact_script`.** It cancels any contact that waited more than 250 ms in the WebView.
8. **Only draw preview contacts.** They must never use a control.

## Test

```sh
npm run check
```

That runs the formatting, lint, Rust and page checks. The Windows setup scripts have their own tests. They fake every system command, so they never change a device, driver or firewall rule.

```powershell
.\windows\test-edge-rule.ps1
.\windows\test-edge-setup.ps1
.\windows\test-edge-verify.ps1
```

For every push to `main` and every pull request, `.github/workflows/test.yml` runs the checks on Windows and macOS, and the script tests on Windows.

To check that a connected Edge is recognised on a Mac, without opening it:

```sh
cargo test -- --ignored read_only_edge_descriptors --nocapture
```

To test real taps, close every app that uses the Edge and run the monitor. It holds touch for 30 seconds and prints each contact. The cursor should stay still. On Windows, set up the share first. On a Mac, allow your terminal app under Input Monitoring, then reopen it.

```sh
cargo run --example monitor
```

`Edge-Direct.ps1` and `Verify-Edge.ps1` contain the same block of firewall checks. Change both together. A Rust test fails if they differ.
