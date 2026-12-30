# Moving Clutch, Eden and Odyssey to Direct Edge

Each app still has its own copy of the driver. These steps replace that copy with this repo.

On 31 December 2026 they were applied to copies of Clutch 0.2.1, Eden 0.8.2 and 0.9.0, and Odyssey 0.7.1. Every copy passed its own tests, and each app took a test release with `npm run edge:update`. The Windows packages for all three and Eden's Mac app were built too, using Eden 0.8.2. Nothing was run on Windows or with an Edge, and the real apps were not changed.

Suggested order: Clutch, Eden, Odyssey. Clutch and Eden mostly delete files. Odyssey has an older driver and needs new behaviour.

## Before you start

- **Commit the app's own work first**, so the move is a separate change that you can undo. If the app isn't under Git, make a backup.
- **Keep the USB share you have.** The new setup script records new shares as `DirectEdge`, which the released apps don't all accept:

| Share made by | Clutch 0.2.1, Eden 0.9.0 | Odyssey 0.7.1 | Any app on Direct Edge |
| --- | --- | --- | --- |
| Odyssey or Clutch | Works | Works | Works |
| DirectEdge | **Refused** | Works | Works |

The new script can recheck and remove all three. The old scripts only manage their own.

**Check that the app's own driver hasn't changed since it was merged here.** In Clutch and Odyssey, look at the Git history of the files you are about to delete. In Eden, run this in its folder:

```sh
find desktop/edge-direct/src desktop/src/mac/reader desktop/src/mac/reader.rs \
  desktop/src/mac/touch.rs desktop/src/windows/Verify-Edge.ps1 src/edge-touch.mjs \
  -type f ! -name .DS_Store | LC_ALL=C sort | xargs cat | shasum -a 256 | cut -c1-12
```

It printed `f04194302a99` for the version merged here. If you get anything else, bring the new changes into this repo first.

## Every app

1. Follow [Add it to an app](../README.md#add-it-to-an-app).
2. Make the changes listed for the app below.
3. Send contacts to the page with `direct_edge::contact_script("window.receive", &message)`. It replaces the hand-written check for late contacts in Clutch's `src/host/bridge.rs` and in Eden's `windows.rs` and `mac/direct.rs`.
4. Add a line to the app's README or handoff notes: the touch driver is changed only in Direct Edge.
5. Run the app's own tests, then the [hardware checks](hardware.md#open-checks) for its platform before you rely on it during a game.

## Clutch

| File | Change |
| --- | --- |
| `Cargo.toml` | Replace `clutch-edge-direct` with `direct-edge` in the Windows section. Add it under `[dev-dependencies]` too, because `policy.rs` is also tested on a Mac. |
| `src/host/policy.rs` | Delete `Share`, its `parse` function and the `verification_never_runs_setup…` test. Add `pub use direct_edge::windows::Share;`. Saved consent stays valid. |
| `src/host/verification.rs` | Keep `Intent` and `begin`. The thread now calls `direct_edge::windows::verify()` and posts the result. Re-export `UNVERIFIED`. |
| `src/host/native.rs` | Delete `independent_mouse` and `has_mouse`. |
| `src/host/mod.rs` | Import `direct_edge::windows::{self as edge, Input}` and call both mouse checks through `edge`. |
| `web/app.js` | Import `createEdgeTouch` from `'direct-edge/edge-touch'`. |
| `host-smoke.mjs` | Move it from `crates/edge-direct/web/` to `scripts/` and change its root from `'../../../'` to `'../'`. |
| `scripts/package.mjs` | See below. |

Delete `crates/`, `scripts/Verify-Edge.ps1` and the `crates` line in `.gitignore`. Update the old paths in `README.md`, `HANDOFF.md` and `docs/`.

**Packaging.** Move `crates/edge-direct/windows/Edge-Direct` to `vendor/Edge-Direct`. In `package.mjs`, replace the checksum loop with this command, which checks every file and downloads only what a newer driver changed:

```sh
node node_modules/direct-edge/windows/bundle-edge.mjs vendor
```

Take `Edge-Direct.ps1` from `node_modules/direct-edge/windows/`. In the source ZIP's file list, replace `crates` with `vendor` and `.npmrc`. That ZIP no longer contains the driver's source, so building from it needs access to this repo.

## Eden

| File | Change |
| --- | --- |
| `package.json` | Add `--manifest-path desktop/Cargo.toml` to the update command. Remove `src/edge-touch.test.mjs` from `test`. |
| `desktop/Cargo.toml` | Remove `members = ["edge-direct"]` and `clutch-edge-direct`. Add `direct-edge = { path = "../node_modules/direct-edge" }` under `[dependencies]`, because both hosts use it. |
| `desktop/src/policy.rs` | Delete `Share`, its `parse` function and the `share_verification_is_read_only_and_strict` test. Add `#[cfg(windows)] pub use direct_edge::windows::Share;`. Remove the "Clutch stopped" case from `status_message`. |
| `desktop/src/windows.rs` | Import `direct_edge::windows::{self as edge, Input}`. Use `Input::single_touch()` instead of `Input::default()`, and call both mouse checks through `edge`. |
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

Eden doesn't include the setup script, so it still relies on a share made elsewhere. Add `Edge-Direct.ps1` to its Windows package to change that.

## Odyssey

Odyssey gains protections it lacks today: a share check before every connection, release when the page freezes, a two-finger test, a separate-mouse check, a release shortcut and a guard against late contacts.

| File | Change |
| --- | --- |
| `Cargo.toml` | Add `direct-edge` under `[dependencies]`. |
| `src/main.rs` | Replace `mod edge;` with `#[cfg(windows)] use direct_edge::windows as edge;`. Then see below. |
| `src/display.rs` | Replace `edge_bus: Option<String>` with `edge: Option<Share>` and keep `#[serde(default)]`. Old settings still load, but the user has to pass one new touch test. In `attach`, reserve Ctrl+Alt+F10 with `RegisterHotKey`. In `changed`, turn `WM_HOTKEY` into a release command. |
| `web/main.js` | After `send('ready')`, add `setInterval(() => s.windows && send('edge_alive'), 500);`. Without it, touch returns to Windows after 3 seconds. |
| `web/edge.js` | Base `canKeep` on `state.edge.two` instead of a single contact, and ask for two fingers in the instructions. |
| `scripts/edge.mjs` | Add `two: true` to the two-finger statuses. |
| `.github/workflows/windows.yml` | Take `Edge-Direct.ps1`, `bundle-edge.mjs` and the `test-edge-*.ps1` files from `node_modules/direct-edge/windows/`. |

Delete `src/edge/`, and delete `Edge-Direct.ps1`, `bundle-edge.mjs` and the two `test-edge-*.ps1` files from `scripts/`. Keep `web/touch.js`: the 3D views need the pointer events it creates, which the shared page module doesn't send. Update the setup steps in `README.md`, `docs/edge-direct.md` and `docs/controls.md`.

**`src/main.rs`.** Run `verify()` on a thread and post its result back as a command. Then:

- **On start and on Retry,** pass the saved bus to `sync` only after `verify()` returns the saved share, because `sync` connects straight away. If the share changed, clear the saved one.
- **On Test,** refuse if the shortcut is taken or `has_mouse()` is false. Verify, then call `direct.test(&share.bus, …)`.
- **On Keep,** require a mouse click from the last 900 ms, as shown below, and `has_mouse()`.
- **On the shortcut,** call `direct.select(false, …)`.
- **On the page's heartbeat,** call `direct.heartbeat()`.
- **In `emit`,** send `native_touch` and `edge_preview` through `contact_script` with the receiver `"(m=>window.odyssey?.(m.type,m.payload))"`.

```rust
Event::DeviceEvent {
    device_id,
    event: DeviceEvent::Button { button: 1, state: ElementState::Released, .. },
    ..
} if direct.testing()
    && device_id
        .persistent_identifier()
        .is_some_and(|id| edge::independent_mouse(&id)) =>
{
    mouse_up = Some(Instant::now());
}
```
