#pragma once

// Push to talk (#827): what a panel says into talkback. No ESP-IDF calls, so `test_native.cpp` checks it.
//
// `targets` offers `"talk":[{"lane":"<id>","name":".."}]` while Talkback is on, and the panel's `service` carries
// `talk_key` while the operator lets it talk. While the button is held the panel records 24 kHz mono 16-bit audio and
// posts it, 100 to 200 ms at a time, to `POST /talkback/_panel/talk` on one connection; the headers say who, which press, which chunk
// and which lane, and the last says `x-talk-end: 1`.

#include <cstddef>
#include <cstdint>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <strings.h>

constexpr uint32_t kTalkRate = 24000;
constexpr size_t kTalkChunkBytes = kTalkRate * 2 / 10;   // 100 ms
constexpr int kTalkMaxChunks = 300;                      // 30 s, as Relay allows
constexpr size_t kTalkLaneBytes = 33;
constexpr int kTalkLanesMax = 8;

enum class talk_result : uint8_t {
    idle,
    talking,
    sent,
    too_long,
    not_allowed,
    off,       // Talkback is off, or the lane is gone
    busy,
    failed,    // Relay cannot transcribe
    lost,      // no answer: the Wi-Fi or Relay went
    no_mic,
};

inline bool talk_lane_ok(const char *s)
{
    if (s == nullptr || s[0] == '\0') {
        return false;
    }
    size_t n = 0;
    for (; s[n] != '\0'; ++n) {
        const char c = s[n];
        const bool ok = (c >= 'a' && c <= 'z') || (c >= 'A' && c <= 'Z') || (c >= '0' && c <= '9') || c == '-' || c == '_';
        if (!ok || n >= kTalkLaneBytes - 1) {
            return false;
        }
    }
    return true;
}

// The loudest of `len` bytes of 16-bit little-endian samples, or `peak` if that is louder.
inline int talk_peak(const uint8_t *pcm, size_t len, int peak)
{
    for (size_t i = 0; i + 1 < len; i += 2) {
        const int v = static_cast<int16_t>(static_cast<uint16_t>(pcm[i] | (pcm[i + 1] << 8)));
        const int a = v < 0 ? -v : v;
        peak = a > peak ? a : peak;
    }
    return peak;
}

// The request line and headers of chunk `seq`. 0 when they do not fit.
inline size_t talk_request(char *out, size_t cap, const char *host, uint16_t port, const char *panel, const char *key,
                           const char *press, int seq, const char *lane, size_t body_len, bool end)
{
    const int n = snprintf(out, cap,
                           "POST /talkback/_panel/talk HTTP/1.1\r\n"
                           "Host: %s:%u\r\n"
                           "Content-Type: application/octet-stream\r\n"
                           "Content-Length: %u\r\n"
                           "x-panel: %s\r\n"
                           "x-talk-key: %s\r\n"
                           "x-talk-id: %s\r\n"
                           "x-talk-seq: %d\r\n"
                           "x-talk-lane: %s\r\n"
                           "%s"
                           "\r\n",
                           host, static_cast<unsigned>(port), static_cast<unsigned>(body_len), panel, key, press, seq,
                           lane, end ? "x-talk-end: 1\r\n" : "");
    return n > 0 && static_cast<size_t>(n) < cap ? static_cast<size_t>(n) : 0;
}

// The answer on the press's connection, which stays open, so its end is told by Content-Length. `buf` holds `len`
// bytes and a NUL. The status once the whole answer is in (`*body` its body), 0 while more is to come, -1 for one
// that cannot be read.
inline int talk_reply(const char *buf, size_t len, const char **body)
{
    const char *end = strstr(buf, "\r\n\r\n");
    if (end == nullptr) {
        return 0;
    }
    if (strncmp(buf, "HTTP/1.", 7) != 0 || end - buf < 12) {
        return -1;
    }
    const int status = atoi(buf + 9);
    for (const char *line = strstr(buf, "\r\n"); line != nullptr && line < end; line = strstr(line + 2, "\r\n")) {
        if (strncasecmp(line + 2, "content-length:", 15) != 0) {
            continue;
        }
        const long n = atol(line + 17);
        const size_t head = static_cast<size_t>(end + 4 - buf);
        if (status < 100 || n < 0 || n > 4096) {
            return -1;
        }
        *body = end + 4;
        return len - head >= static_cast<size_t>(n) ? status : 0;
    }
    return -1;
}

// What Relay's answer to a chunk means; `talking` while it takes more.
inline talk_result talk_answer(int status, const char *body)
{
    if (status == 200) {
        return talk_result::talking;
    }
    if (status == 403) {
        return talk_result::not_allowed;
    }
    if (status == 404) {
        return talk_result::off;
    }
    if (status == 409) {
        if (strstr(body, "too_long") != nullptr) {
            return talk_result::too_long;
        }
        if (strstr(body, "busy") != nullptr) {
            return talk_result::busy;
        }
        return talk_result::failed;
    }
    return talk_result::lost;
}

inline const char *talk_words(talk_result r)
{
    switch (r) {
    case talk_result::talking: return "Talking";
    case talk_result::sent: return "Sent";
    case talk_result::too_long: return "Stopped at 30 seconds";
    case talk_result::not_allowed: return "This panel may not talk";
    case talk_result::off: return "Talkback is off";
    case talk_result::busy: return "Talkback is busy";
    case talk_result::failed: return "Relay cannot transcribe";
    case talk_result::lost: return "Talk lost: no connection";
    case talk_result::no_mic: return "No microphone";
    case talk_result::idle: break;
    }
    return "";
}
