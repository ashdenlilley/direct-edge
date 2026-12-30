# Edge Direct (Beta) · Windows setup and recovery

**Press Ctrl+Alt+F10 to give touch back to Windows.** If your app stops responding, stop tapping the Edge, because Windows may already be receiving those taps. Close the app with a mouse or keyboard.

Edge Direct gives one app exclusive use of the Edge's touch controller, so tapping the panel can't move the cursor or interrupt a game. While it is on, Windows and every other app, including iCUE, lose touch from that controller. The picture is unaffected. It is optional, and ordinary Windows touch keeps working until you turn it on in an app.

It has not been tested on Windows with a real Edge yet. Try it with the game closed or paused first.

## Before you start

- Connect a separate **USB** mouse and a keyboard, and keep them connected. A Bluetooth mouse can't confirm the touch test.
- Connect the Edge's USB data cable. In Windows Display settings choose **Extend**, landscape, 2560 × 720.
- Use a PC you trust, with Windows Firewall on. On a managed PC, ask its administrator first.
- If UPDD controls the Edge, quit UPDD Commander and check UPDD Status. If it still owns the controller, follow the [vendor's uninstall steps](https://support.touch-base.com/drivers/driver-installations/windows-desktop/quick-installation-guide/) and confirm that ordinary Windows touch works.
- Close every app that uses the Edge.

**Already set up through Odyssey or Clutch?** Skip to [Test it in your app](#3-test-it-in-your-app). One share serves every app.

## 1. Install the USB service

Open **64-bit Windows PowerShell** in the folder that contains `Edge-Direct.ps1`. Use one of these:

```powershell
.\Edge-Direct.ps1 -DownloadInstall   # downloads the official installer
.\Edge-Direct.ps1 -Install           # uses the copy in the Edge-Direct folder
```

Both check the installer's SHA-256 and Windows signature before opening it. It is [usbipd-win 5.3.0](https://github.com/dorssel/usbipd-win/releases/tag/v5.3.0), which adds a driver, a service and a firewall exception for your local network. Keep the default location and restart if asked. Nothing is shared yet.

The helper leaves an existing 5.x installation alone, but apps only accept version **5.3.0**.

## 2. Share the Edge

1. Run `.\Edge-Direct.ps1`. It lists matching controllers and changes nothing.
2. Find the Edge's **BusId**. If you aren't sure, unplug its USB cable, run the command again and see which entry disappears. Stop if you can't tell.
3. Run `.\Edge-Direct.ps1 -Configure`, choose **S** and enter that BusId.
4. Approve the administrator prompt, check the device shown and type the BusId again.

Leave all USB devices connected until it finishes. Setup blocks TCP port 3240 for every address except this PC, checks that the block works, and only then shares the Edge. It stops if any other USB device is shared.

The share and the block survive restarts. Any program on this PC can connect to the share, so keep the firewall on and never open port 3240 to the network. Write down the BusId. You need it to remove the share.

## 3. Test it in your app

1. Start the app as your normal user, not as administrator, and pin it to the Edge.
2. Open its Edge Direct or Touch input page and start the test. It lasts 30 seconds and only draws dots.
3. Touch the panel with **two fingers together**, then lift both.
4. Click **Keep** with the USB mouse before the time runs out.
5. Tap an empty area of the Edge. Direct touch is on when the app shows it as active.

If the test runs out, touch goes back to Windows and you can try again. After a restart the app checks the share and reconnects without another test.

## Release, recover or remove

| You want to | Do this |
| --- | --- |
| Give touch back to Windows | Press **Ctrl+Alt+F10** or choose Windows touch in the app. Allow a few seconds for Windows to find the controller. |
| Recover a frozen or missing window | Close the app with the keyboard or Task Manager, then start it with `--windowed` if it has that option. Direct touch stays off for that run. |
| Switch to another app | Close the first app normally, then start the other one. Only one can hold the Edge. |
| Move the Edge to another USB port | Remove the share with the **original** BusId, then set it up again. |
| Remove the share | Close every app that uses the Edge. Run `.\Edge-Direct.ps1 -Configure`, choose **U** and enter the original BusId. Do this before deleting the script. |
| Remove usbipd-win | Remove the share first, then uninstall **usbipd-win** from Windows Installed apps. |

## If setup stops

**It says the block was kept.** Leave the firewall and the block on. Run `-Configure` again and choose **S** with the same Edge and BusId. The script rechecks what it already did. Don't share the device by hand or open the port.

**It names a failed firewall check.** Note the message. A policy that turns off local firewall rules, a disabled rule or a restricted network scope all prevent the check. If the Edge is already shared, choose **U** to stop sharing it.

**It was interrupted.** Run `.\Edge-Direct.ps1` to see the current state.

- If the Edge is still attached after every app has closed, run `usbipd detach --busid 2-4` with its real BusId, then choose **U**.
- If the share was never recorded, run `usbipd state`. For the exact Edge you just shared, run `usbipd unbind --guid <PersistedGuid>`, then choose **U**. Never remove another device's share.

**It says "No unique matching Edge Direct rule found".** Either this BusId was never set up, or two setups claim it. In Windows Firewall's inbound rules, look for `DirectEdge Edge Direct (2-4)`, `Clutch Edge Direct (2-4)` and `Odyssey Edge Direct (2-4)` with your BusId. If there are two, run `usbipd state`, keep the rule whose description contains the Edge's `PersistedGuid` and delete the other.

**PowerShell won't run the script.** If it came in a downloaded ZIP, open the ZIP's Properties and choose **Unblock** before extracting it. This command then allows the script for one run without changing any policy:

```powershell
powershell -NoProfile -ExecutionPolicy RemoteSigned -File .\Edge-Direct.ps1
```

If a group policy blocks scripts, keep using Windows touch.
