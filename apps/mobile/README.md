# Relay Crew Mobile

Shared React Native app for iOS and Android, built with Expo development builds.

See the [App Store checklist](APP_REVIEW.md) and [Google Play checklist](PLAY_STORE.md) for signing, reviewer access and foldable tests.

**Try the demo** on the first screen opens the app on sample data with no server, for people looking it over and for
app store review.

Otherwise it talks to a real Relay: scan the invite code (Crew app page, Setup, Invite the crew), sign in with a Relay account,
and use Home (now and next, call time, check-in, plan), Chat, Checklist, Files, Talk (the intercom: listen, hold or
latch to talk) and notifications. The profile opens Tally and, for those allowed, Activity. Chat is live and shows
talkback lanes. Each install is listed among the account's phones in Relay, where forgetting it signs it out. If
Relay's address changes, the app finds it again by its `.local` name.

- Someone who may page the crew gets **Team**: who has arrived, checklist progress and sending a notification.
- Team leads and operators edit checklists, and add or remove files and links.
- Chat marks channels with new messages and keeps messages written while offline until Relay is back. Holding a message
  reports it or blocks its writer, and deletes your own (any, for a moderator).
- A temporary password is replaced during sign-in; the profile changes it later.
- Profile switches: call-time reminders and a background check for notifications, an app lock, keep the screen on.

Not in the app yet:

- **Push.** The background check runs only when the phone allows (at most about every 15 minutes) and only in reach of
  Relay. Reaching a closed app at once needs APNs and FCM
  ([Relay#503](https://github.com/justin-small/Relay/issues/503)).

## Watch apps

Apple Watch (`watch/ios`) and Wear OS (`watch/wear`): pages with Got it, tally with a complication (and a tile on Wear
OS), and Talk. The watch holds no sign-in and no microphone: `src/state/watchLink.ts` tells it what to show and does
what it asks, so Talk opens the phone's microphone and the phone has to be on the intercom. `plugins/with-watch.js`
adds both to the generated projects at `expo prebuild`. The Wear OS app is `./gradlew :wear:assembleDebug` in
`android/`.

As with the phone's own "on air", nothing wakes a closed app: tally and pages reach the watch while the phone app is
in front or on the intercom. After 10 seconds without word the watch reads "No tally" instead of "ON AIR". With no camera
chosen the watch shows no tally. The watch buzzes as its camera goes live; with the wrist down an Apple Watch needs
notifications allowed and the Tally complication on the face, which is what lets the phone wake it. A store
release needs signing for the two new iOS targets (`com.relay.crew.watchkitapp` and `.tally`, app group
`group.com.relay.crew.watch`).

The Wear OS screens, tile and complication have been tried on an emulator with seeded state. Not yet tried: a Wear OS
watch paired with a phone, the Apple Watch complication, and any real watch.

Not yet tried on a physical phone: Talk with the screen locked (iOS background audio; on Android the foreground service
in `modules/relay-talk`), headset and push-to-talk buttons (Android, off until switched on in the profile), and the
"on air" Live Activity (iOS) or ongoing notification (Android). Those two follow tally only while the app is in front
or the phone is on the intercom: without push, nothing wakes a closed app.

## Away from the building

An operator can switch on **Phone app away from the building** (Crew app page, Setup) for operators and admins or for
everyone on the crew; it is off until then, and needs Relay's remote access (the Cloudflare tunnel). The phone signs in
once on the church network, learns the outside address, and uses it when Relay cannot be reached at home. That address
has a public certificate, checked the ordinary way; at home the pinned certificate is still the only one trusted. The
server side is `/remote-app` (`native/relay-server/src/outside.rs`).

Talk from outside also needs the Remote crew module, its "may connect from outside" switch for the person, and an
enrolled install (audio goes through Cloudflare Realtime). Per-channel volume is not offered there. An intercom session
that is already joined does not move between the two networks: leave and join again.

## Run

```sh
npm install
npm run prebuild
npm run ios   # or npm run android
npm start
```

Requires Node.js 22.13 or newer, Xcode/CocoaPods for iOS, and Android Studio for Android. LiveKit, OP-SQLite and the
pinned-HTTPS module require a development build; Expo Go is not supported.

A Relay bound to `127.0.0.1` refuses other host names, so from an Android emulator use `adb reverse tcp:<port>
tcp:<port>` and type `127.0.0.1:<port>`, not `10.0.2.2`.

## Structure

- `src/app/` — Expo Router routes; `src/screens/` — the screens.
- `src/state/crewStore.ts` — Zustand state: what Relay last answered and the calls that refresh it.
- `src/state/talkStore.ts` — the intercom; `src/data/link.ts` — pinned WebSockets and event streams.
- `src/data/demo.ts` — the demo's pretend Relay; add a path here when the app starts calling a new one.
- `src/data/relay.ts` — sign-in, the session (kept in SecureStore) and JSON calls.
- `src/data/localDatabase.ts` — the SQLCipher cache of the last answers, shown with no connection.
- `modules/relay-pinned-http/` — local Expo module (Swift, Kotlin): HTTPS that trusts exactly the certificate whose
  SHA-256 the invite carried. Every request to Relay goes through it; `fetch` would refuse Relay's own certificate.
- `app.json` — native settings; `ios/` and `android/` are generated by Expo Prebuild and stay out of Git.
