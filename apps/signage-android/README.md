# Relay Signage for Android and Android TV

Turns an Android TV, tablet or phone (Android 8 or newer) into a Relay signage screen. One app covers all of them.

The app opens a screen's own page from Relay, so it plays what a browser at that address plays. It adds:

- **Adding by a code.** The device finds Relay on the network and shows a six-character code. Someone enters the code on
  Relay's Signage page, under Screens, and picks what the device shows. It can be given another screen there at any time.
- **Playing without Relay.** The page, the last playlist and the uploaded images and videos are kept on the device, up to
  4 GB, always leaving 300 MB free. Web pages, YouTube, live captions and other live content still need their source.
- **Looking after itself.** It keeps the screen awake, opens its page again after a crash, keeps trying when Relay is
  away, and finds the same Relay again at a new address if it was chosen from the list.
- **A menu for whoever set it up.** Hold Back on a remote, or the top left corner of a touch screen. It can have a PIN.
- **A demo** that needs no Relay.
- **A live display** in place of a signage screen: what a caption panel shows, straight from Relay.

It shows no crew or operator pages, and needs no account.

## Live display

**Use as a live display**, on the code page and in the menu, turns the app into something like a
[caption panel](../../firmware/relay-display/README.md): captions, the service, lyrics, timers, clock, status, sound desk,
microphones, tally, cameras, stage layouts, buttons, parent paging, signage, alerts and push to talk. It has none of a
panel's layout or limits: any number of feeds, arranged to fit the screen, in any script, with words as large as you like.

- Tick the feeds on the device, or set up to four on Relay's Panels page, where the display is listed with the panels. The
  newest change wins. Names, locks, PINs, and leave to press buttons and talk are set there too.
- Press a feed's name to give it the whole screen.
- A locked display needs its PIN to change its feeds or open the menu.

## Build

You need Java 17, Gradle 9.9 and the Android SDK (platform 36). Set `ANDROID_HOME`, then from this folder:

```bash
gradle assembleDebug testDebugUnitTest lintDebug
```

The app is `app/build/outputs/apk/debug/app-debug.apk`. The demo uses `app/modules/signage/static/player.js` from this
repository, copied in at build time, so build inside a full checkout.

### Release builds

Make an upload key once and keep it, and its passwords, somewhere safe outside the repository. Then create
`keystore.properties` in this folder (git ignores it):

```properties
storeFile=/path/to/upload.jks
storePassword=...
keyAlias=upload
keyPassword=...
```

`gradle assembleRelease` makes the APK to download directly, `gradle bundleRelease` the bundle for Google Play. Without
`keystore.properties` they are not signed. Raise `versionCode` in `app/build.gradle.kts` for every release.

## Install on a TV

Turn on Developer options and USB or network debugging on the TV, then from a computer on the same network:

```bash
adb connect <the TV's address>:5555
```

```bash
adb install app-debug.apk
```

## Open when the device turns on

In the app's menu choose **Opens when the device turns on**. Android then asks for one permission, "display over other
apps". Some TVs have no page for it; give it from a computer instead, then choose the menu entry again:

```bash
adb shell appops set com.relay.signage SYSTEM_ALERT_WINDOW allow
```

A few makers also have an "auto start" setting of their own that must allow the app.

## Kiosk

For a device that should do nothing else, make the app the device's owner. It then opens itself without the permission
above, and Home, notifications and other apps are out of reach until **Close the app** is chosen in the menu. Set a PIN
too, or anyone can open the menu. Until then the app opens itself again, locked, if it ends.

This works only on a device with no accounts on it, so do it right after a factory reset, skipping the sign-in:

```bash
adb shell dpm set-device-owner com.relay.signage/.KioskAdmin
```

Then open the app. Opening at power-on still has to be switched on in the menu. To undo it, factory reset the device.

Some TVs leave out the part of Android this needs, and the command answers "Can't set package ... as device owner"
(the Android TV 16 emulator does). `adb shell pm list features` lists `android.software.device_admin` on a device that
can. On one that cannot, use the permission above and a PIN; Home still leaves the app.

## Try it on an emulator

An emulator is behind its own network, so it does not find Relay, and Relay refuses the emulator's name for this
computer (10.0.2.2). Pass the port through and type `127.0.0.1` in the app:

```bash
adb reverse tcp:8090 tcp:8090
```

## How it talks to Relay

- It looks for `_relay-captions._tcp` on the network; the TXT entry `signage.screens` is the port of the screens' pages.
- It makes a random key once and posts it to `/signage/_/device` with its name, model and version, every 3 seconds while
  waiting for a screen and every 10 while playing. Relay answers with a code or with the screen's address
  (`native/modules/signage/src/devices.rs`).
- Everything is plain HTTP on the local network, as signage is for browsers.
- The page runs in a WebView with no bridge into the app, because a playlist can hold any web page.

A live display talks to Relay as a caption panel does, so a change to a panel's messages has to be made here too:

- It checks in at `/api/panels/checkin` on the viewer's port every half minute, follows `/api/panels/<id>/events`, and
  reads each feed from `/stream`. `whole=1` asks for what a panel's small screen has no room for (`Live.kt`, `Wire.kt`).
- Parent paging goes over HTTPS, to the one certificate seen when the display was paired (`PagingLink.kt`).
- Talking sends the microphone's sound to Relay over plain HTTP while the button is held. Android asks for the microphone
  the first time.

Decisions with no Android in them are in `Logic.kt`, `Feeds.kt` and `Wire.kt`, tested by `LogicTest.kt` and `LiveTest.kt`.
