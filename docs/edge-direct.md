# Edge Direct (Beta) · Windows setup and recovery

Edge Direct lets one app at a time read touch straight from the XENEON EDGE. Tapping the panel can then never move the cursor or interrupt a game. It needs a small driver, which you install once for all your apps.

**What the driver changes:** only apps made for Direct Edge can use the Edge's touch. Everywhere else, including on the Windows desktop and in iCUE, the Edge still shows its picture but ignores taps. [Uninstall the driver](#stop-recover-or-remove) to make it a normal touchscreen again.

It has not been tested on Windows with a real Edge yet. Try it with the game closed or paused first.

## Before you start

- You need Windows 10 (version 1703 or later) or Windows 11, on an Intel or AMD processor.
- Connect the Edge's USB data cable. In Windows Display settings choose **Extend**, landscape, 2560 × 720.
- Connect a separate **USB** mouse and a keyboard. A Bluetooth mouse can't confirm the touch test.
- If UPDD controls the Edge, uninstall it first with the [vendor's steps](https://support.touch-base.com/drivers/driver-installations/windows-desktop/quick-installation-guide/).
- Close every app that uses the Edge's touch.

## 1. Install the driver

1. If the last page of your app's installer offers **Install the latest Direct Edge touch driver**, tick it. Otherwise download [Direct-Edge-Setup.exe](https://github.com/ashdenlilley/direct-edge/releases/latest/download/Direct-Edge-Setup.exe) and run it. You get the newest version either way.
2. If Windows says it protected your PC, choose **More info**, then **Run anyway**. Direct Edge doesn't have a paid signing certificate, so Windows doesn't know its publisher.
3. Approve the administrator prompt and follow the steps. The Edge may stop responding for a few seconds.

To check it without an app, open **Direct Edge touch test** from the Start menu. It prints every touch for 30 seconds while the cursor stays still.

## 2. Test it in your app

1. Start the app as your normal user, not as administrator, and pin it to the Edge.
2. Open its Edge Direct or Touch input page and start the test. It lasts 30 seconds and only draws dots.
3. Touch the panel with **two fingers together**, then lift both.
4. Click **Keep** with the USB mouse before the time runs out.
5. Tap an empty area of the Edge. Direct touch is on when the app shows it as active.

If the test runs out, you can try again. After a restart, the app connects without another test. It also comes back by itself after you unplug the Edge or the PC sleeps.

## Stop, recover or remove

| You want to | Do this |
| --- | --- |
| Turn direct touch off in an app | Press **Ctrl+Alt+F10**, or turn it off in the app. The Edge then ignores taps until an app uses it again. |
| Recover a frozen or missing window | Close the app with the keyboard or Task Manager, then start it with `--windowed` if it has that option. Direct touch stays off for that run. |
| Switch to another app | Close the first app, then start the other one. Only one can hold the Edge. |
| Move the Edge to another USB port | Just move it. |
| Update the driver | Close every app that uses the Edge, then download and run the newest installer. |
| Use the Edge as a normal touchscreen again | In Windows Settings, open **Apps > Installed apps** and uninstall **Direct Edge touch driver**. |

## If something goes wrong

| Message or problem | What to do |
| --- | --- |
| Another touchscreen on this PC uses the same USB chip as the Edge | The chip is a common one, and Windows would give both screens this driver. The other screen would lose its touch. To install anyway, unplug that screen first. It then stops responding to touch until you uninstall the driver. |
| Setup asks you to restart | An app was still using the Edge, or Windows needs to finish the change. Restart, then start your app. |
| Windows didn't accept the driver's certificate, or couldn't install the driver | A work or school PC can forbid this. Ask its administrator. |
| Windows blocks the installer, with no way to run it | Smart App Control does this to apps it doesn't know, and has no exceptions. The driver can't be installed while it is on. |
| Install the latest Direct Edge driver, then try again | The driver is missing or older than the app. Run the newest installer. |
| Another app is using the Edge | Close the other app that has direct touch on. The touch test counts too. |
| Edge not found | Check the USB data cable. The picture uses a different cable. |
| This Edge has an unknown revision | Corsair changed the touch controller, and Direct Edge refuses to guess. Uninstall the driver to keep using touch in Windows. |

## If you used usbipd-win before

Older versions of Odyssey, Clutch and Eden reached the Edge through a separate program, usbipd-win. The installer stops sharing the Edge there, so **those versions lose direct touch**. Update each app to a version that uses this driver.

Setup leaves usbipd-win itself alone, because you might share other devices with it. If you don't:

1. Uninstall **usbipd-win** in Windows Installed apps.
2. In Windows Firewall's inbound rules, delete `DirectEdge Edge Direct`, `Clutch Edge Direct` or `Odyssey Edge Direct`, whichever you have. They only blocked usbipd-win's network port.

## What the installer adds

- **The driver.** It is one text file that gives the Edge's touch controller to WinUSB, which Microsoft includes with Windows. It contains no program code of its own.
- **A certificate**, in Windows' Trusted Root and Trusted Publishers lists. Windows needs it to accept the driver. Each release makes a new one, signs this one driver with it and destroys the key, so it can't be used to sign anything else.
- **A small program** in `C:\Program Files\Direct Edge`, for the touch test and for uninstalling.

Uninstalling removes all of it.

`Direct-Edge-Setup.exe /S` installs without any windows. It exits with 0 when the driver is ready, 3010 when Windows has to restart first, or 1 if nothing was installed.
