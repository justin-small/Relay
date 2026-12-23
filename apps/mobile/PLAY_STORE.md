# Relay Crew on Google Play

Reviewed December 21, 2026. Use the Android checklist below alongside [the reviewer notes](APP_REVIEW.md). The Apple privacy answers and background audio description do not apply to Google Play.

## Before uploading

- Verify the publisher identity and [register the package](https://support.google.com/googleplay/android-developer/answer/16984799) `com.relay.crew`. Check that the version code exceeds every previous upload. The initial code is 1.
- Review and publish the draft [terms](../../site/public/terms.html), [privacy](../../site/public/privacy.html) and [deletion instructions](../../site/public/data-deletion.html). Set their dates to the actual release date. Confirm the public pages load without a login.
- From this directory, run `npm ci`, `npx expo lint`, `npx tsc --noEmit` and `npx expo-doctor`. For a signed [Android App Bundle](https://developer.android.com/guide/app-bundle), use `npx eas-cli@latest build --platform android --profile production` with the publisher's Expo project and upload key. Verify the certificate against Play Console. Expo's generated local Gradle release uses the debug key. Never upload it.
- Enable Play App Signing and upload the signed AAB to internal testing. Install the Play-delivered build, review the pre-launch report and address policy issues. Check [API targets](https://support.google.com/googleplay/android-developer/answer/11926878) and [16 KB pages](https://developer.android.com/guide/practices/page-sizes) on each release. The current phone target is API 36.
- If the publisher uses a [personal account created after November 13, 2023](https://support.google.com/googleplay/android-developer/answer/14151465), meet the device verification and closed testing requirements. At least 12 testers must stay opted in continuously for 14 days before applying for production access.

## Play Console

- Complete the listing, support contact, [graphics and screenshots](https://support.google.com/googleplay/android-developer/answer/9866151), target audience, content rating (include chat, file sharing and voice), ads, health, financial and any other app content declarations shown. Use sample data for screenshots.
- **App access** — Open Relay Crew and tap **Try the demo**. Explore Home, Chat, Checklist, Files and Talk. Hold another person's chat message to report or block. Demo audio is simulated. Provide [reusable reviewer access](https://support.google.com/googleplay/android-developer/answer/15748846) to a dedicated test Relay for functions the demo cannot exercise. Include English steps, a reachable address, fingerprint and test login with no password reset, expiring invitation or onsite requirement. Keep credentials out of Git.
- **Moderation** — Confirm the church can review reports, identify authors, remove posts and handle abuse reports outside chat. Check acceptance before real sign-in and verify [reporting and blocking](https://support.google.com/googleplay/android-developer/answer/9876937) with two test users. Recheck any restored sessions from earlier distributions.
- **Data safety** — Use [Google's definitions](https://support.google.com/googleplay/android-developer/answer/10787469). Review all off-device flows, even when the church operates the server. Check user IDs, names, chat, files and their media types, attendance, checklist activity, optional location and live voice. Check for sensitive information about religion. Evaluate required versus optional use, ephemeral processing, retention, encryption, SDK behavior and remote service providers including Cloudflare. Camera scanning is local. Verify the declarations against the production setup.
- **Privacy and deletion** — Use https://relaychurchsystems.com/privacy and https://relaychurchsystems.com/data-deletion. Churches provision accounts. Confirm there is no in-app account creation or sign-up link. Recheck [deletion requirements](https://support.google.com/googleplay/android-developer/answer/13327111) if provisioning changes.
- **Permissions** — Exercise camera, mic, notifications and foreground location with grant and denial. Check in uses one location fix. Before targeting API 37, review the [Android location button requirement](https://support.google.com/googleplay/android-developer/answer/16909972) and local network permissions. Review merged foreground services and [declarations](https://support.google.com/googleplay/android-developer/answer/16559646): the intercom's service (`modules/relay-talk`) declares the microphone and media playback types. Do not advertise locked-screen Android intercom until it has been tried on a physical phone.

## Foldable regression

Use a fresh English Pixel Fold API 36 Google APIs AVD or Pixel 9 Pro Fold API 37 Google APIs 16 KB AVD at stock density and resolution. Install the release APK and leave the app signed out with the software keyboard enabled. The script temporarily enables continued use on the cover screen, restores the previous setting and leaves the demo open. With adb on PATH, run:

```sh
ANDROID_SERIAL=emulator-5554 python3 scripts/fold_smoke.py /tmp/relay-fold
```

Inspect the saved screenshots for clipped content, unreachable tabs, overlap with system bars and the keyboard, and hinge placement. Also exercise each tab, permissions, a live intercom session and file selection on hardware. Repeat with the app in split screen. Android's [adaptive behavior](https://developer.android.com/develop/adaptive-apps/guides/app-orientation-aspect-ratio-resizability) applies to large displays from 600 dp smallest width. No separate foldable test certificate is listed as a universal Play submission step.

For the optional foldable listing, provide 3–8 [screenshots](https://support.google.com/googleplay/android-developer/answer/9866151) including a square inner screen, a 4:3 landscape inner screen and a 10:16 portrait cover. Each side must be 960–3840 pixels and each file at most 8 MB.
