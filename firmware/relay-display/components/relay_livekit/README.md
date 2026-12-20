# relay_livekit

LiveKit's ESP32 SDK, `livekit/livekit` 0.3.13 (Apache-2.0, `LICENSE.txt`), copied here and changed so the 10.1"
panel can join Relay's intercom on ESP-IDF 6.1:

- sound only: `esp_capture` and `av_render` are replaced by `include/livekit_audio.h` (Opus packets in and out),
  and `media_lib_sal` by `core/lk_os.h`;
- `livekit_set_server_certificate` pins Relay's own certificate on the signalling connection.

The video messages and options are still there and do nothing.
