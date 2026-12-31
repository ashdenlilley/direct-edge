# Direct Edge

One shared driver for the Corsair XENEON EDGE, for Odyssey, Clutch and Eden on Windows and macOS. It handles touch, and the display's own brightness, contrast and colour levels.

**Windows:** [download the driver installer](https://github.com/ashdenlilley/direct-edge/releases/latest/download/Direct-Edge-Setup.exe) and run it once. One copy serves every app. See [Windows setup and recovery](docs/edge-direct.md).\
**Mac:** there is nothing to install.

By default the Edge acts as a mouse, so a tap on the panel can move the cursor or take focus from a game on the main screen. Direct Edge takes the touch controller away from the operating system and gives its raw contacts to one app. The picture on the panel is unaffected, and the driver never sends mouse, keyboard or touch input of its own.

> **Status: beta.** The Windows driver is new, and nobody has used it with a real Edge yet. On a Mac, Direct Edge recognises a real Edge and has changed its display settings, but nobody has tapped one with it. Its Mac touch code comes from Eden, where a build of 0.8.1 passed a touch test on a real Edge. See the [open hardware checks](docs/hardware.md#open-checks).

Change the driver only here. Each app then takes a new release with one command: see [Releases and updates](docs/releases.md). The published apps still have their own copies, and the [migration guide](docs/migration.md) has the steps to replace them.

## How it works

| | Windows | macOS |
| --- | --- | --- |
| Method | The installer gives the whole USB controller to WinUSB, the USB driver that comes with Windows. One app then opens it exclusively | Opens the controller's touch and mouse interfaces exclusively through IOKit |
| One-time setup | [Run the driver installer](docs/edge-direct.md) | Allow Input Monitoring for the app |
| When no app is using it | The Edge ignores taps | The Edge acts as a mouse |
| Fingers | Up to 10, or 1 with `Input::single_touch()` | 1 |
| Trial | Two fingers together | Two corner targets |
| Release shortcut | Ctrl+Alt+F10 | Control+Option+F10 |
| If the app freezes | A trial ends after 3 seconds. After Keep, touch pauses but stays with the app | The same |
| If the USB cable is pulled or the PC sleeps | After Keep, touch comes back by itself | The session ends |
| Module | `direct_edge::windows` | `direct_edge::macos` |

A session starts as a 30-second trial that only draws dots. The user keeps it by clicking with a separate mouse. On Windows the next tap works a control straight away, while macOS needs one complete tap first. On later starts the app can reconnect without a trial if nothing has changed. Only one app can hold the Edge at a time, and it lets go when it exits.

On Windows, the installer changes what the Edge is: from then on Windows never makes a mouse or a touchscreen out of it, on any USB port, even before an app starts. That is what keeps it from ever disturbing another screen. Uninstalling the driver makes it a normal touchscreen again.

## Contents

| Path | Purpose |
| --- | --- |
| `src/windows.rs`, `src/windows/` | Windows session, WinUSB reader, and the checks for the Edge and the mouse |
| `src/macos.rs`, `src/macos/` | macOS reader and tap rules |
| `src/hid.rs` | Touch report decoder used by both |
| `src/display.rs`, `src/display/` | Brightness, contrast and colour levels, separate from touch |
| `src/bin/direct-edge-driver/` | The program inside the Windows installer. It installs, removes and tests the driver |
| `web/edge-touch.mjs` | Page module that turns contacts into button actions and gestures |
| `windows/direct-edge.nsh` | Lets an app's own installer download and open the driver's installer |
| `windows/direct-edge.inf` | The Windows driver: a text file that gives the Edge to WinUSB |
| `windows/setup.nsi`, `windows/build.ps1` | Build the Windows installer |
| `examples/monitor.rs` | Prints touches from a connected Edge without any app |
| `examples/display.rs` | Prints a connected Edge's display settings, or changes one |
| `scripts/version.mjs` | Keeps the version number the same everywhere when you release |

## Add it to an app

npm fetches a release into `node_modules/direct-edge`, and Cargo builds the crate from that same folder. The Rust code and the page module therefore always have the same version.

1. In `package.json`, add the driver and an update command:

   ```json
   "dependencies": {
     "direct-edge": "github:ashdenlilley/direct-edge#semver:^0.3.0"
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

If the app builds on GitHub, run `npm ci` before any Cargo step.

### Offer the Windows driver

Your app's installer should offer the driver. This link always downloads the newest version, so you never have to change it:

```text
https://github.com/ashdenlilley/direct-edge/releases/latest/download/Direct-Edge-Setup.exe
```

With NSIS, one line adds the box **Install the latest Direct Edge touch driver** to the last page of your installer. If the user ticks it, your installer downloads the driver's installer from that link and opens it. If the download fails, it opens the link in the browser. Add the line after `!include MUI2.nsh` and before `MUI_PAGE_FINISH`:

```nsis
!include "..\node_modules\direct-edge\windows\direct-edge.nsh"
```

That path starts at the folder your `.nsi` file is in. With `makensis -NOCD` it starts at the folder you run `makensis` in, so leave out the `..\`. The box takes the place of NSIS's own `MUI_FINISHPAGE_SHOWREADME`, so you can't use that as well.

Show the link in the app too, whenever `verify()` returns `DRIVER_NEEDED`. In Rust it is `direct_edge::windows::DRIVER_URL`.

The driver and your app don't need the same version. Every newer driver works with older apps.

## Use it in the app

### Windows

```rust
use direct_edge::windows::{DRIVER_NEEDED, DRIVER_URL, Input, verify};

// This takes a few milliseconds and never opens the Edge.
let edge = match verify() {
    Err(DRIVER_NEEDED) => return offer_download(DRIVER_URL),
    result => result?,
};

// On the UI thread, with the test panel open and the window covering the Edge.
let mut input = Input::default();
input.sync(display_id, None, true, Some(true), wake.clone(), &mut emit);
input.test(&edge.instance, wake, &mut emit);

// Each time `wake` runs, and each time the page sends its heartbeat.
input.drain(Some(window_handle), &mut emit);
input.heartbeat();

// When the user clicks Keep with a separate mouse.
input.select(true, |_| save_consent(&edge), &mut emit);
```

`emit` receives an event name and its payload. The names are listed on `windows::Emit`.

`wake` runs on the USB thread. It must only wake the UI thread and never wait for it. After Keep, `running()` stays true while the Edge is unplugged or the PC wakes up. The status then has `signal` off and the reason in `error`, until touch is back. Don't release touch for that, or for a slow page: a released Edge ignores every tap until the user turns it on again.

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

### Display settings

`direct_edge::display` changes the panel itself, where a page can only dim its own window. It works on Windows and on Macs with Apple silicon, whether or not an app holds touch. It needs no Windows driver, trial or Input Monitoring. Threads and apps can use it at the same time, because they take turns.

```rust
use direct_edge::display::{Control, Display};

// On a worker thread. A read takes about 0.1 seconds and a change about 0.2.
std::thread::spawn(move || {
    let result = Display::find().and_then(|edge| edge.set(Control::Brightness, 60));
    post(result);
});
```

Use `read` to fill in a settings page. It returns the value now and the highest one the display accepts.

| Control | Highest | Corsair's default |
| --- | --- | --- |
| `Brightness` | 100 | 50 |
| `Contrast` | 100 | 50 |
| `Red` | 255 | 151 |
| `Green` | 255 | 127 |
| `Blue` | 255 | 139 |

The Edge takes colours in steps of 1%, so a colour can end up 1 away from the value you ask for. `set` returns the value it ended on.

Change a value when the user lets go of a slider, not on every movement. Stop sliders above 0. With contrast or all three colours at 0 the picture can go black, and the slider with it.

Some Mac HDMI ports and docks [don't carry these settings](docs/hardware.md#mac-connections). iCUE's separate Backlight setting [isn't available yet](docs/hardware.md#backlight).

## What each app must do

The driver can't see the app's window, page or settings, so these rules are the app's job. Skipping one can send a tap to the wrong control or leave the user without a working pointer.

1. **Check the window.** Report `ready` only while the window exactly covers one extended, unmirrored 2560 × 720 Edge.
2. **Check the setup before every connection.** On Windows, save the `Controller` from `verify()` when the user keeps a trial. On the next start, connect only if `verify()` returns the same one. On macOS, save the display and USB location, and resume only if both are the same. Otherwise run a new trial.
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

That runs the formatting, lint, Rust and page checks, with a scripted Edge instead of a real one.

For every push to `main` and every pull request, `.github/workflows/test.yml` runs them on Windows and macOS. It also builds the Windows installer and tries it with a virtual Edge, which Windows can't tell from a USB device. That test installs the driver, taps, pulls the cable, updates, uninstalls, and checks what Windows makes of the Edge at each step. The installer it built is attached to the run.

To build the installer yourself, use Windows with Rust, Node.js and [NSIS](https://nsis.sourceforge.io). It ends up in `dist`.

```powershell
.\windows\build.ps1
```

To check that a connected Edge is recognised on a Mac, without opening it:

```sh
cargo test -- --ignored read_only_edge_descriptors --nocapture
```

To test real taps, close every app that uses the Edge and run the monitor. It holds touch for 30 seconds and prints each contact. The cursor should stay still. On Windows, install the driver first. On a Mac, allow your terminal app under Input Monitoring, then reopen it.

```sh
cargo run --example monitor
```

A Windows PC without Rust can do the same with **Direct Edge touch test** in the Start menu.

To print the display settings of a connected Edge, or change one:

```sh
cargo run --example display
cargo run --example display -- brightness 60
```

To test all of them, watch the Edge and run this. It changes each setting for a second, then puts it back. A colour can end up 1 away from where it was.

```sh
cargo test --lib -- --ignored a_real_edge_takes_every_change --nocapture
```
