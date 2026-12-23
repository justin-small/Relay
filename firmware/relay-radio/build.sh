#!/usr/bin/env bash
# Build the radio firmware for the JC8012P4A1C's ESP32-C6: Espressif's esp_hosted slave (the Wi-Fi the panel
# already uses) with a Bluetooth Classic radio added, so a headset can be paired. Needs Docker.
#
#   firmware/relay-radio/build.sh
#
# The image is left where the panel's build picks it up (relay-display/components/relay_headset/radio/), and the
# panel's Settings page then offers to send it to the radio.
set -euo pipefail

here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
# Pinned by digest: the radio's link layer hooks the controller library of exactly this ESP-IDF.
image="espressif/idf:v5.5.5@sha256:a9231d0697ab8f7517cc072e93b7c83e04907bfbfba80b6440d7dbbf90665cf2"
out="$here/build"
mkdir -p "$out" "$here/../relay-display/components/relay_headset/radio"

docker run --rm -v "$here:/radio:ro" -v "$out:/out" "$image" bash -c '
  set -e
  . /opt/esp/idf/export.sh >/dev/null 2>&1
  cd /out
  [ -d slave ] || idf.py create-project-from-example "espressif/esp_hosted==2.11.7:slave"
  rm -rf work && cp -r slave work && cd work
  patch -p1 < /radio/esp_hosted.patch
  cp /radio/src/* main/
  cp -r /radio/br_ll /radio/cmake .
  idf.py set-target esp32c6
  idf.py build
  python3 cmake/verify_hooks.py --elf build/network_adapter.elf --map build/network_adapter.map \
    --hooks cmake/ble_hooks.txt \
    --orig-lib "$IDF_PATH/components/bt/controller/lib_esp32c6/esp32c6-bt-lib/esp32c6/libble_app.a"
  gcc -Wall -Imain /radio/test/test_fw_guard_policy.c main/fw_guard_policy.c -o /tmp/t && /tmp/t
  gcc -std=c11 -Wall -Ibr_ll /radio/test/test_br_engine.c br_ll/br_*.c -o /tmp/e && /tmp/e
  cp build/network_adapter.bin /out/
'
cp "$out/network_adapter.bin" "$here/../relay-display/components/relay_headset/radio/"
ls -l "$out/network_adapter.bin"
