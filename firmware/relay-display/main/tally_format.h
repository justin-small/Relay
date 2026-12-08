#pragma once

// The Tally feed (#246): whether one camera is on program or preview, drawn by a pane on `kFeedTally`.
//
//   GET /stream?stream=tally&camera=<n>
//
//   {"type":"tally","camera":2,"name":"Wide","program":true,"preview":false,"active":true,"known":true}
//
// Each message is the whole state, sent on a change and every 5 s (native/relay-server/src/tally.rs). `active` is false
// while no switcher is publishing, and `known` while the switcher has no camera with that number.
//
// **A panel never keeps a stale red**: with no connection, or with `active` false, it shows neither colour.
//
// No LVGL or ESP-IDF here, so `test_native.cpp` checks it on a laptop.

#include <cstdint>
#include <cstring>

#include "caption_format.h"

constexpr size_t kTallyNameBytes = 48;
// Three missed repeats: the connection is taken as dead long before the captions' own limit.
constexpr uint32_t kTallySilenceS = 16;

struct tally_state {
    bool known = false;     // a message has been read since the connection opened
    bool program = false;
    bool preview = false;
    bool active = false;
    bool camera = false;    // the switcher has this camera
    char name[kTallyNameBytes] = {};
};

enum class tally_change : uint8_t { ignored, state, same, malformed };

inline tally_change tally_apply(tally_state *s, const char *json, size_t len)
{
    const char *e = json + len;
    const char *p = caption_json::ws(json, e);
    if (p == nullptr || p >= e || *p != '{' || caption_json::skip_value(p, e) == nullptr) {
        return tally_change::malformed;
    }
    char word[16] = {};
    size_t n = 0;
    const char *t = caption_json::get(p, e, "type");
    if (t == nullptr || !caption_json::read_string(t, e, word, sizeof word, &n) || strcmp(word, "tally") != 0) {
        return tally_change::ignored;
    }
    auto flag = [&](const char *key) {
        bool b = false;
        const char *v = caption_json::get(p, e, key);
        return v != nullptr && caption_json::read_bool(v, e, &b) && b;
    };
    tally_state next;
    next.known = true;
    next.program = flag("program");
    next.preview = flag("preview");
    next.active = flag("active");
    next.camera = flag("known");
    char raw[128] = {};
    const char *v = caption_json::get(p, e, "name");
    if (v != nullptr && caption_json::read_string(v, e, raw, sizeof raw, &n)) {
        caption_fold(raw, strnlen(raw, sizeof raw), next.name, sizeof next.name);
    }
    const bool same = s->known && s->program == next.program && s->preview == next.preview &&
                      s->active == next.active && s->camera == next.camera && strcmp(s->name, next.name) == 0;
    *s = next;
    return same ? tally_change::same : tally_change::state;
}

enum class tally_shows : uint8_t { offline, no_switcher, no_camera, program, preview, idle };

// Program wins over preview: a camera can be both.
inline tally_shows tally_show(const tally_state &s, bool connected)
{
    if (!connected || !s.known) {
        return tally_shows::offline;
    }
    if (!s.active) {
        return tally_shows::no_switcher;
    }
    if (!s.camera) {
        return tally_shows::no_camera;
    }
    return s.program ? tally_shows::program : s.preview ? tally_shows::preview : tally_shows::idle;
}

inline const char *tally_words(tally_shows t)
{
    switch (t) {
    case tally_shows::offline: return "NO TALLY";
    case tally_shows::no_switcher: return "NO SWITCHER";
    case tally_shows::no_camera: return "NO SUCH CAMERA";
    case tally_shows::program: return "ON AIR";
    case tally_shows::preview: return "PREVIEW";
    case tally_shows::idle: return "STANDBY";
    }
    return "";
}

inline uint32_t tally_colour(tally_shows t)
{
    switch (t) {
    case tally_shows::program: return 0xC4121A;
    case tally_shows::preview: return 0x0F7A2E;
    case tally_shows::idle: return 0x101010;
    case tally_shows::offline:
    case tally_shows::no_switcher:
    case tally_shows::no_camera: break;
    }
    return 0x3A3A3A;
}
