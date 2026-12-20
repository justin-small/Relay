# Relay's radio firmware (JC8012P4A1C)

The 10.1" panel's ESP32-P4 has no radio; the ESP32-C6 beside it does Wi-Fi with Espressif's `esp_hosted` slave. That
firmware cannot pair a headset (the C6 has Bluetooth LE only), so this builds the same `esp_hosted` 2.11.7 slave with a
Bluetooth Classic link layer in software.

    firmware/relay-radio/build.sh

`build.sh` leaves the image in `relay-display/components/relay_headset/radio/`; build the panel after it, then use
Settings, Bluetooth, **Update radio firmware**. The new image is on trial until the panel has reached it: if it does
not start, the radio goes back to the one before (`src/fw_guard.c`).

## Where it comes from

`br_ll/`, `cmake/` and the `br_c6*`, `cis_*` and `fw_guard*` files in `src/` are from
[ernimen7/esp32-p4-c6-le-audio](https://github.com/ernimen7/esp32-p4-c6-le-audio) (MIT, `LICENSE`), as is the panel's
half in `relay-display/components/relay_headset`. `esp_hosted.patch` is what they change in `esp_hosted`
(Apache-2.0, Espressif).
