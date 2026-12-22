# App Store submission

## Notes for Review (paste into App Store Connect)

> Relay Crew is the companion app for Relay, software a church runs on its own computer. Accounts are created by the
> church's administrator; there is no sign-up in the app.
>
> To review: open the app and tap **Try the demo** on the first screen. No account or server is needed. The demo has
> sample data for Home (plan, call time, check-in), Chat, Checklist, Files and notifications. Demo check-in
> uses sample data without requesting location. Real users accept the crew rules when signing in.
>
> The app connects to the church's own computer on its network and, only if the church switches it on, through the
> church's own secure address from outside.
>
> Chat is private to one church's signed-in team; accounts are made by the church, not by sign-up. Press and hold a
> message to report it to the church's moderators or to block its writer (unblock in the profile). Moderators see
> what was reported and can delete it, the sender can delete their own, and the church can list words the chat
> refuses. To try it in the demo: open Chat and press and hold one of Jordan's or Sam's messages.
>
> The Talk tab is the crew intercom: push-to-talk audio between signed-in members of one church, through that
> church's own computer. The microphone is sent only while someone holds Talk or has latched it, and nothing is
> recorded by the app. Background audio is for an active intercom session. In the
> demo the channels and the talk button work, and no audio is captured.

## Before submitting

- Verify ownership of `com.relay.crew` in the publisher's Apple Developer team and App Store Connect. Set a new `ios.buildNumber` in app.json for each upload. The first build uses 1.
- Run `npm ci`, `npx expo lint`, `npx tsc --noEmit` and `npx expo-doctor` here. Use the publisher's Expo project and distribution credentials with `npx eas-cli@latest build --platform ios --profile production`. Verify the selected Xcode and SDK against [Apple's current minimums](https://developer.apple.com/support/upcoming-requirements/). Run Validate App on the signed archive and review App Store Connect processing messages before TestFlight.
- Generate the archive's [privacy report](https://developer.apple.com/support/third-party-SDK-requirements/). Audit SDK signatures, required-reason APIs and [privacy answers](https://developer.apple.com/app-store/app-privacy-details/) against the actual release. Confirm which parties can access or retain account identifiers, messages, files, check-ins, precise location and intercom audio, including remote services. Distinguish on-device processing and real-time relay from retention. An empty collection list in the app manifest alone cannot establish the privacy label.
- Publish the reviewed [privacy policy](https://relaychurchsystems.com/privacy), [terms](https://relaychurchsystems.com/terms) and [deletion instructions](https://relaychurchsystems.com/data-deletion). Verify [support](https://relaychurchsystems.com/) and the contact link. Accounts are provisioned by the church. Revisit [in-app account deletion](https://developer.apple.com/help/app-review/guideline-reference/5-1-1-account-deletion/) if sign-up is introduced.
- Answer the current age rating questionnaire for user content and messaging. Verify filtering, reporting, timely moderation, blocking and support with two test accounts. Provide a working test Relay and reusable credentials privately in App Store Connect if review requires live features. See [Review Guidelines 1.2 and 2.1](https://developer.apple.com/app-store/review/guidelines/).
- Complete [export compliance](https://developer.apple.com/help/app-store-connect/manage-app-information/overview-of-export-compliance) for TLS and the bundled SQLCipher and OpenSSL code. Confirm the applicable classification and any documentation before declaring an exemption.
- On physical hardware test local network access, QR scanning, location check-in, Face ID, local reminders and denial paths. Verify Talk and release with a headset, screen lock and interruptions. Check that leaving the intercom stops audio. The app schedules notifications locally and does not need APNs.

## Simulator checks and screenshots

Use a dedicated English simulator with a signed-out Release install or a demo session. Keep Xcode's default simulator signing enabled. Disabling signing removes the Keychain access needed by SecureStore, including for the demo. The test opens sample data, checks in, visits the five tabs, joins the simulated intercom and verifies a chat draft across rotation. It creates a temporary XCTest project outside the generated Expo folders. With Xcode 27.3 and Homebrew CocoaPods, set UDID to the simulator identifier and choose an unused result path.

```sh
GEM_HOME="$(brew --prefix cocoapods)/libexec" "$(brew --prefix ruby)/bin/ruby" scripts/ios/run.rb "$UDID" /tmp/RelayStore.xcresult
xcrun xcresulttool export attachments --path /tmp/RelayStore.xcresult --output-path /tmp/RelayScreens
```

Run on an iPhone with a medium Dynamic Island display and a 13-inch iPad. In Device Hub, repeat on iPhone Duo in Closed and Open poses. With a draft visible, switch through Partially Open, Open and Closed, checking tab selection, draft text and the status rail. Check Home in both orientations for a visible full plan.

[Apple's screenshot specifications](https://developer.apple.com/help/app-store-connect/reference/app-information/screenshot-specifications) require iPhone and iPad images for this universal app. Starting in April 2027, apps built with the iOS 27.1 SDK or newer also need Duo screenshots. Capture the outer screen at 1398 × 2034 and the inner at 2007 × 2853, or their landscape equivalents. Use opaque PNG or JPEG exports of the demo. Exclude test drafts, system prompts and personal data.
