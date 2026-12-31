# Releases and updates

Change the driver only in this repo. Each release has two parts:

- **The code inside each app.** An app takes a new release when you run one command in it. Nothing updates by itself, so no app gets a touch change that you haven't tried in it.
- **The Windows driver installer**, which people install once for all their apps. The [download link](../README.md#offer-the-windows-driver) always gives them the newest one.

The installer only gives the Edge to WinUSB. How touch works is in the first part, so most releases don't require anyone to run a new installer.

| You want to | Do this |
| --- | --- |
| Fix or improve the driver | [Change it](#change-the-driver), then [release it](#release-it) |
| Get a new release into an app | Run [`npm run edge:update`](#update-an-app) there |
| Undo an update | [Go back a version](#go-back-a-version) |
| Use the driver in another app | [Add it to an app](../README.md#add-it-to-an-app) |

## Change the driver

1. Make the change here. Describe it in `CHANGELOG.md` under an `## Unreleased` heading above the newest version.
2. Try it in an app before you release it. In the app's folder, link to this one:

   ```sh
   npm install --no-save "../Direct Edge"
   ```

   The app now builds your working copy, including anything you edit later. Its `package.json` and lock files stay the same.
3. When you're done, go back to the released version:

   ```sh
   npm install
   ```

## Release it

1. Commit to `main` and push. Wait for the **Test** workflow to pass on Windows and macOS. It also builds the Windows installer and tries it with a virtual Edge. To try that installer with a real one first, download **Direct-Edge-Setup** from the bottom of the workflow run's page.
2. Create the version:

   ```sh
   npm version patch
   ```

   Use `npm version minor` instead if any app has to change its own code. List those changes first in the changelog, under **Apps must**.
3. Publish it:

   ```sh
   git push --follow-tags
   ```

   GitHub runs the same tests again, then publishes the release with its installer. The download link changes over once that has worked.

`npm version` puts the same number in `package.json`, `Cargo.toml`, `Cargo.lock` and the changelog, then commits and tags it. It refuses if there are no release notes, if anything is uncommitted or if a check fails.

Never move or delete a published tag. Release a new version instead. Never publish a release on GitHub by hand either: the link takes `Direct-Edge-Setup.exe` from the newest release, so one without that file breaks the link in every app.

## Update an app

In the app's folder:

```sh
npm run edge:update
```

It takes the newest release that needs no code changes, then prints the version Cargo will build. Only the driver's lines in `package-lock.json` and `Cargo.lock` change. Build the app, run its tests and try touch on a real Edge, then commit both lock files.

To update all three on this Mac:

```sh
for app in Clutch Eden Odyssey; do (cd ~/Developer/$app && npm run edge:update); done
```

A plain `npm install`, `npm ci` or GitHub build never changes the driver version.

### Take a release that needs code changes

`edge:update` skips these. Read **Apps must** in the changelog, make the changes, then name the new range:

```sh
npm install "direct-edge@github:ashdenlilley/direct-edge#semver:^0.4.0"
npm run edge:update
```

### Go back a version

Name the exact version:

```sh
npm install "direct-edge@github:ashdenlilley/direct-edge#semver:0.3.0"
npm run edge:update
```

The app stays on that version until you put the range back, such as `^0.3.0`. Versions before 0.3.0 don't work with the Windows driver.

## If something fails

| Message | Fix |
| --- | --- |
| `EALLOWGIT` | Add `allow-git=root` to the app's `.npmrc`. |
| `cannot update the lock file … because --locked was passed` | Only npm's half of the update ran. Run `npm run edge:update`. |
| ``no matching package named `direct-edge` found`` | Run `npm install` before Cargo. On GitHub, put `npm ci` before the Cargo steps. |
| The workflow for a new tag failed | Nothing was published, and the link still gives the previous installer. If GitHub had a passing problem, choose **Re-run failed jobs**. Otherwise fix it and release a new version. |
