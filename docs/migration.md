# Moving Clutch, Eden and Odyssey to Direct Edge

These steps bring all three apps to Direct Edge 0.3.0, the first version with its own Windows driver. Clutch and Eden still have their own copy of the older driver. Odyssey's folder has an uncommitted move to Direct Edge 0.2, which still uses usbipd-win.

The code changes below were tried on 31 December 2026, on copies of Clutch 0.2.1, Eden 0.10.3 and Odyssey 0.7.1 with that move. The one exception is Clutch's and Eden's download button and new texts (steps 3 and 6). All three copies compiled for Windows, and Eden's for the Mac too. The tests that run on a Mac passed, and Clutch's and Odyssey's installers were built with the driver's box. Nothing was run on Windows or with an Edge, and the real apps were not changed.

Suggested order: Odyssey, Clutch, Eden. Odyssey needs the fewest changes, and Eden needs one change in this repo first.

## Before you start

- **Release Direct Edge 0.3.0 first.** The apps' installers download the driver from the newest release, so there has to be one with an installer.
- **Commit the app's own work first**, so the move is a separate change that you can undo. If the app isn't under Git, make a backup.
- **Move every app you use before you install the driver on a PC.** It takes the Edge away from usbipd-win, so older versions of the apps lose direct touch there. To go back, uninstall the driver and share the Edge again with the old script.

**Check that the app's own driver hasn't changed since it was merged here.** In Clutch, look at the Git history of the files you are about to delete. In Eden, run this in its folder:

```sh
find desktop/edge-direct/src desktop/src/mac/reader desktop/src/mac/reader.rs \
  desktop/src/mac/touch.rs desktop/src/windows/Verify-Edge.ps1 src/edge-touch.mjs \
  -type f ! -name .DS_Store | LC_ALL=C sort | xargs cat | shasum -a 256 | cut -c1-12
```

Eden 0.10.3 prints `4cd134ca361d`. It has one improvement that isn't here yet: `desktop/src/mac/reader/io.rs` keeps each USB report in a fixed buffer instead of allocating memory for it. Bring that into `src/macos/io.rs` and release it before you move Eden. If you get anything else, there are more changes to bring over.

## Every app

1. Follow [Add it to an app](../README.md#add-it-to-an-app), including the driver's box in the installer.
2. Make the changes listed for the app below.
3. When `verify()` returns `DRIVER_NEEDED`, show its text with a button that opens `DRIVER_URL` in the browser. The pages of all three apps block links, so the button has to ask the app to open it.
4. Send contacts to the page with `direct_edge::contact_script("window.receive", &message)`. It replaces the hand-written check for late contacts in Clutch's `src/host/bridge.rs` and in Eden's `windows.rs` and `mac/direct.rs`.
5. Don't release touch when the page was slow or the PC goes to sleep. The driver pauses or reconnects by itself, and a released Edge ignores taps instead of going back to Windows.
6. Rewrite every text about usbipd-win, sharing, bus IDs, the firewall or `Edge-Direct.ps1`, in the app, its installer and its guides. The [Windows guide](edge-direct.md) covers setup and recovery for all apps. Also change texts that say Windows may receive taps again.
7. Add a line to the app's README or handoff notes: the touch driver is changed only in Direct Edge.
8. Run the app's own tests, then the [hardware checks](hardware.md#open-checks) for its platform before you rely on it during a game.

## Clutch

| File | Change |
| --- | --- |
| `Cargo.toml` | Replace `clutch-edge-direct` with `direct-edge` in the Windows section. Add it under `[dev-dependencies]` too, because `policy.rs` is also tested on a Mac. |
| `src/host/policy.rs` | Delete `Share`, its `parse` function and the `verification_never_runs_setup…` test. Add `pub use direct_edge::windows::Controller;` and use it for `consent`. In the test that saves the whole consent, load the JSON as a `Controller`. Saved consent stays valid. |
| `src/host/verification.rs` | Keep `Intent` and `begin`. Its thread now only calls `direct_edge::windows::verify()` and posts the result. Delete `inspect`. |
| `src/host/native.rs` | Delete `independent_mouse` and `has_mouse`. |
| `src/host/mod.rs` | Import `direct_edge::windows::{self as edge, Input}` and call both mouse checks through `edge`. Use `instance` instead of `bus`, and remove `owner`. For step 5, call `interrupt` instead of `release` on `HostEvent::Suspend`, and remove the release on a late `heartbeat`. |
| `web/app.js` | Import `createEdgeTouch` from `'direct-edge/edge-touch'`. |
| `web/pages.js`, `scripts/visual-check.mjs` | Replace the setup steps, as in steps 3 and 6. |
| `host-smoke.mjs` | Move it from `crates/edge-direct/web/` to `scripts/` and change its root from `'../../../'` to `'../'`. |
| `scripts/clutch.nsi` | Add the driver's box. The welcome text says that Edge Direct tools are included, which is no longer true. Delete the old driver files during an update, as shown below. |
| `scripts/package.mjs` | Delete `kit`, the checksum loop and both lines that copy the kit. In the source ZIP's file list, replace `crates` with `.npmrc`. |

An update moves the old version to `Clutch.rollback`, then deletes only the files that the new version has too. The old driver files would stay there, and Clutch's installer refuses to run while that folder exists. So delete them first:

```nsis
StrCpy $R1 "$INSTDIR.rollback"
; Versions up to 0.2.1 had a driver kit. Left behind, it blocks the next update.
Delete "$R1\Edge-Direct.ps1"
RMDir /r "$R1\Edge-Direct"
!include "../target/remove.nsh"
```

Delete `crates/`, `scripts/Verify-Edge.ps1` and the `crates` line in `.gitignore`. Update the old paths in `README.md`, `HANDOFF.md` and `docs/`.

The source ZIP no longer contains the driver's source, so building from it needs access to this repo.

## Eden

| File | Change |
| --- | --- |
| `package.json` | Add `--manifest-path desktop/Cargo.toml` to the update command. Remove `src/edge-touch.test.mjs` from `test`. |
| `desktop/Cargo.toml` | Remove `members = ["edge-direct"]` and `clutch-edge-direct`. Add `direct-edge = { path = "../node_modules/direct-edge" }` under `[dependencies]`, because both hosts use it. |
| `desktop/src/policy.rs` | Delete `Share`, its `parse` function, `status_message` and the `share_verification_is_read_only_and_strict` test. Add `#[cfg(windows)] pub use direct_edge::windows::Controller;`. |
| `desktop/src/windows.rs` | Import `direct_edge::windows::{self as edge, Input}`. Use `Input::single_touch()` instead of `Input::default()`, call both mouse checks through `edge`, and use `instance` instead of `bus`. In `setup`, save only `instance` as the controller. The user then has to pass one new touch test. For step 5, call `interrupt` instead of `release` on `HostEvent::Suspend`, remove `self.fresh()` from `valid`, and give `drain` the target `self.fresh().then_some(self.generation)`. The driver then drops touches while the page is slow, and the session goes on. |
| `desktop/src/windows/verification.rs`, `native.rs` | Make the same changes as Clutch. Also delete `system_dir`, which nothing else uses. |
| `desktop/src/mac.rs` | Remove `mod reader;` and `mod touch;`. |
| `desktop/src/mac/direct.rs` | Import `direct_edge::macos::{self as edge, Gate, Reader, Update}`. Change `reader::` and `super::touch::` to `edge::`. Replace the `Rearm` line as shown below. |
| `src/app.js`, `src/display.js` | Import from `'direct-edge/edge-touch'`. |

```rust
Update::Rearm => {
    // The reader waits for the lift itself, so the gate must not.
    if let Some(e) = self.gate.rearm() {
        self.emit(view, e);
    }
    self.since = Instant::now();
    if !self.shielded {
        self.note = Ok(NEUTRAL);
    }
    self.report(view);
}
```

Leave Eden's own `rearm` as it is. It handles a covered window.

Delete `desktop/edge-direct`, `desktop/src/mac/reader.rs`, `desktop/src/mac/reader/`, `desktop/src/mac/touch.rs`, `desktop/src/windows/Verify-Edge.ps1`, `src/edge-touch.mjs` and `src/edge-touch.test.mjs`. Remove `-p clutch-edge-direct` from the test commands in `desktop/README.md`.

`desktop/backport.py` and `backport_ui.py` copy some of those files into older releases. Retire both scripts, or keep the old files for them.

Eden's Windows download is a ZIP without an installer. Put the [driver's link](../README.md#offer-the-windows-driver) in `desktop/README.md`, which becomes `Start here.md` in the ZIP.

## Odyssey

These changes start from the uncommitted move to 0.2.

| File | Change |
| --- | --- |
| `package.json` | Change the range to `^0.3.0`, as in [Take a release that needs code changes](releases.md#take-a-release-that-needs-code-changes). |
| `src/touch.rs`, `src/display.rs`, `src/main.rs` | Use `Controller` instead of `Share`, and `instance` instead of `bus`. In the tests, `Controller { instance }` is all you need. |
| `src/touch.rs` | Define `UNVERIFIED` here, because the driver no longer has it. For step 5, delete `STALLED`, `SETTLE`, `alive` and `used`. The function `alive` then only sends the heartbeat and starts a check when one is `due`. Change the texts of `CHANGED` and `RELEASED`. |
| `src/touch.rs`, `src/main.rs` | Add a command for the download button that opens `DRIVER_URL` with `ShellExecuteW`. |
| `web/edge.js`, `web/main.js` | Replace the setup steps with the download button. Rename the **Windows** button to **Off**. Remove the USB bus from the heading, because `bus` is now a long device ID. |
| `scripts/edge.mjs` | Change the texts it looks for, and check that the download button sends its command. |
| `scripts/odyssey.nsi` | Remove the `Driver` section, its description and the components page. Add the driver's box, without the `..\` because Odyssey uses `-NOCD`. Rewrite the welcome, finish and uninstall texts. |
| `scripts/odyssey.nsi` | When installing, delete the old **Set up Edge Direct (Beta)** shortcut and `$INSTDIR\Edge-Direct.ps1`. Running that setup again would take the Edge away from the new driver. |
| `scripts/build-installer.mjs` | Remove `Edge-Direct.ps1` from the file list. |
| `.github/workflows/windows.yml` | Remove everything that uses `Edge-Direct.ps1`, `bundle-edge.mjs`, the `test-edge-*.ps1` files or the usbipd-win installer. 0.3.0 no longer has them. |

Update `README.md`, `docs/edge-direct.md`, `docs/controls.md` and `docs/handoff.md` too.

Keep `web/touch.js`: the 3D views need the pointer events it creates, which the shared page module doesn't send.
