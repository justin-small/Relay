# Relay Signage for iPad, iPhone and Apple TV

Turns an iPad, iPhone (iOS 17 or newer) or Apple TV (tvOS 17 or newer) into a Relay signage screen. One app covers all of
them. It does what the [Android app](../signage-android/README.md) does: it is added by a code on Relay's Signage page,
keeps the screen awake, keeps playing uploaded images and videos while Relay is off, recovers by itself, and has a menu
with an optional PIN and a demo. It can also be a [live display](../signage-android/README.md#live-display). It shows no
crew or operator pages.

To open the menu, hold the top left corner of an iPad or iPhone, or press Back on the Apple TV remote. On a live display,
tap the screen and choose **Feeds** (on Apple TV press Back), then **Menu**.

## What Apple TV cannot show

Apple gives apps on Apple TV no way to show web content. There the app draws the playlist itself: images, videos,
countdowns, pushed files and alert banners. Web pages, YouTube, live captions, the service rundown and boards are skipped,
and a screen with nothing else says so. tvOS may also delete the saved files when it runs short of space; the app fetches
them again when Relay is there.

A live display on Apple TV draws everything itself, captions and the service included. It cannot talk: tvOS gives apps no
microphone.

## The Xcode project

There is no Xcode project in the repository yet. Make one in this folder with Xcode, called `RelaySignage`:

| Setting | Value |
|---|---|
| App target | `RelaySignage`, bundle identifier `com.relay.signage`, version 1.0.0 |
| Folders | `RelaySignage` in the app target, `RelaySignageTests` in a unit test target |
| Supported platforms | iOS, iOS Simulator, tvOS, tvOS Simulator (`TARGETED_DEVICE_FAMILY` 1,2,3) |
| Minimum versions | iOS 17, tvOS 17 |
| Swift language mode | 5 |
| Info.plist file | `Info.plist`, with the generated keys also on |
| Display name | Relay Signage |
| App icon | `AppIcon`; for `[sdk=appletv*]` `TVIcon` |
| iPhone and iPad | launch screen generated, status bar hidden, all orientations, dark appearance |

Add a build phase that copies `../../app/modules/signage/static/player.js` into the app: the demo on iPhone and iPad plays
with it. Then choose a signing team, and run the app on a device or simulator from Xcode.

## A device that does nothing else

Apple does not let an app open itself at power-on or keep someone from leaving it. The device's own settings do:

- **iPad or iPhone, by hand:** switch on **Guided Access** in Settings, Accessibility. Open the app and press the side (or
  Home) button three times. After a restart someone has to open the app and start it again.
- **Any of them, managed:** **Single App Mode**, set with Apple Configurator or a device management service on a supervised
  device, opens the app by itself after a restart and keeps it open.

Turn off automatic updates, or have them installed at a time when the screen is not needed.

## How it talks to Relay

It finds Relay and is given a screen in the same way as the [Android app](../signage-android/README.md#how-it-talks-to-relay).

- **iPhone and iPad** show the screen's own page in a web view. The page's requests go through a small proxy inside the
  app (`Proxy.swift`), open to this device only, which saves what passes and answers from it while Relay is away. WebKit
  does not use a proxy for `127.0.0.1` or `localhost`, so a Relay at such an address plays but its page is not saved: test
  with this computer's network address.
- **Apple TV** has its own player (`TvPlayer.swift`), which follows the same state and events as `player.js`. A change to
  what a playlist can hold has to be made in both.

A live display is in `Live.swift`, `LiveView.swift`, `Feeds.swift`, `Wire.swift` and `PagingLink.swift`, file for file as in
the Android app.

Decisions with no Apple interface in them are in `Logic.swift`, `Reel.swift`, `Feeds.swift` and `Wire.swift`, tested by
`LogicTests.swift` and `LiveTests.swift`.
