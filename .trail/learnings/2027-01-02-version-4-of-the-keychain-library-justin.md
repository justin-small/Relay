---
title: "Version 4 of the keychain library needs the old Windows entry name spelled out, or Relay makes a new key and loses sealed settings"
author: Justin
date: 2027-01-02
branch: chore/deps-1298
cost: { minutes: 6, tokens: 158774 }
id: l-1fcb4fa5
scope: repo
status: active
src: agent
touches:
  - native/relay-config/src/secretbox.rs
  - firmware/relay-radio/esp_hosted.patch
  - firmware/relay-display/components/relay_headset/src/btc_hosted.c
  - firmware/relay-display/main/talk_mic.cpp
  - apps/mobile/eslint.config.js
  - firmware/relay-display/components/relay_headset/src/headset.cpp
  - firmware/relay-display/main/idf_component.yml
---

## Decided
With version 4 of the keychain library, the Windows entry is built through the lower-level core library with an explicit target name equal to the one version 3 saved, because version 4's own constructor cannot take a name. macOS can use the plain constructor: same login keychain, service and account.
The panel's side of the radio link moves to version 3 before the radio chip's firmware does. A version 3 panel works with a version 2 radio, factory or Relay's, but a version 2 panel cannot talk to a version 3 radio. The two are separate pull requests, and stopping after the panel is a supported place to stop.
Justin dropped version 3 of Espressif's radio link and version 2 of the audio codec driver from the panel upgrade on 2027-01-02, after seeing what each needs. Both stay pinned, and so does Relay's radio firmware.

## Tried and ruled out
The plain constructor on Windows: it looks for user, dot, service, while Relay saved user, at sign, service (the name Python's keyring used).
Radio first, as the migration guide's text says: its own compatibility table marks that pairing unsupported.
Applying Relay's radio patch to version 3: the project it patches no longer exists there, so each change has to be moved by hand.

## Watch out
A missing entry is the one case where Relay makes a new key, so a wrong name does not fail: it silently leaves every sealed setting unreadable. Found by reading the published source, not by running it, so test on Windows with an entry saved by version 3.

In the code: `keyring_entry` and `keyring_key` in `native/relay-config/src/secretbox.rs`. `Entry::new_with_target` is gone from `keyring` 4.2.0; `windows-native-keyring-store` 1.1.0 takes a `target` modifier. Issue 1295.
Once a radio is on version 3, going back to older panel firmware cuts off Wi-Fi, so the panel cannot repair itself over the air.
In version 2 of the audio codec driver the speaker reference setting reversed its meaning: left at zero it is now off, where before it was on.
Found by reading the guides and published source of esp_hosted 3.1.0 and esp_codec_dev 2.0.0, not by running them.

In the code: `firmware/relay-radio/esp_hosted.patch`, `firmware/relay-display/components/relay_headset/src/btc_hosted.c` (private calls), `firmware/relay-display/main/talk_mic.cpp` (`dac_cfg.ref_enable = true`). Issue 1301.
The panel-first order and the reversed speaker reference setting recorded beside this apply only if someone takes those upgrades up again.

In the code: `esp_hosted` 2.11.7 and `esp_codec_dev` 1.5.4 in `firmware/relay-display/main/idf_component.yml`. Issue 1301.
