#pragma once

// The Stage timer feed (#930): the clock a speaker or band counts by, and the message sent to the stage. A pane on
// `kFeedStage` reads
//
//   GET /stream?stream=stage
//
//   {"type":"stage","kind":"down","label":"Message","running":true,"at":1794590000.5,"held":1800,"total":1800,
//    "warn":120,"alert":30,"message":{"text":"Wrap up","until":null},"server_time":1794589000.2}
//
// Sent when something changes (native/modules/stage_timer). **The panel counts itself**: a running countdown ends
// at `at`, a running count-up began at `at`, and a stopped one holds `held`.
//
// No LVGL or ESP-IDF here, so `test_native.cpp` checks it on a laptop.

#include <cstdint>
#include <cstring>

#include "caption_format.h"
#include "clock_format.h"
#include "pp_format.h"

constexpr size_t kStageMessageBytes = 132;

struct stage_state {
    bool known = false;
    bool up = false;
    bool running = false;
    int64_t at_ds = 0;       // tenths of a second since 1970: a countdown's end, or a count-up's start
    int32_t held_s = 0;
    int32_t total_s = 0;
    int32_t warn_s = 120;
    int32_t alert_s = 30;
    char label[kClockNameBytes] = {};
    char message[kStageMessageBytes] = {};
    int64_t until_ds = 0;    // 0: the message stays until it is cleared
    int64_t server_ds = 0;   // Relay's clock as of `at_ms`
    uint32_t at_ms = 0;      // the panel's clock when the last message arrived
    uint32_t changes = 0;    // counts every message that changed anything
};

enum class stage_change : uint8_t { ignored, state, same, malformed };

inline void stage_clear(stage_state *s)
{
    *s = stage_state();
}

// Read one message into `*s`. `now_ms` is the panel's clock.
inline stage_change stage_apply(stage_state *s, const char *json, size_t len, uint32_t now_ms)
{
    const char *e = json + len;
    const char *p = caption_json::ws(json, e);
    if (p == nullptr || p >= e || *p != '{' || caption_json::skip_value(p, e) == nullptr) {
        return stage_change::malformed;
    }
    char word[16];
    size_t n = 0;
    const char *t = caption_json::get(p, e, "type");
    if (t == nullptr || !caption_json::read_string(t, e, word, sizeof word, &n) || strcmp(word, "stage") != 0) {
        return stage_change::ignored;
    }
    stage_state next;
    next.known = true;
    const char *v = caption_json::get(p, e, "server_time");
    if (v == nullptr || !clock_read_ds(v, e, &next.server_ds)) {
        return stage_change::malformed;
    }
    v = caption_json::get(p, e, "kind");
    next.up = v != nullptr && caption_json::read_string(v, e, word, sizeof word, &n) && strcmp(word, "up") == 0;
    bool running = false;
    v = caption_json::get(p, e, "running");
    if (v != nullptr && caption_json::read_bool(v, e, &running) && running) {
        v = caption_json::get(p, e, "at");
        next.running = v != nullptr && clock_read_ds(v, e, &next.at_ds);
    }
    // Relay holds every count within 100 hours; anything else is held to it too.
    auto seconds = [e](const char *obj, const char *key, int32_t absent) {
        const char *at = caption_json::get(obj, e, key);
        int64_t whole = 0;
        if (at == nullptr || !status_read_seconds(at, e, &whole)) {
            return absent;
        }
        const int64_t limit = 100 * 3600;
        return static_cast<int32_t>(whole > limit ? limit : whole < -limit ? -limit : whole);
    };
    next.held_s = seconds(p, "held", 0);
    next.total_s = seconds(p, "total", 0);
    next.warn_s = seconds(p, "warn", 120);
    next.alert_s = seconds(p, "alert", 30);
    clock_read_name(p, e, "label", next.label, sizeof next.label);
    const char *m = caption_json::get(p, e, "message");
    if (m != nullptr && *m == '{') {
        char raw[500] = {};
        v = caption_json::get(m, e, "text");
        if (v != nullptr && caption_json::read_string(v, e, raw, sizeof raw, &n)) {
            caption_fold(raw, strnlen(raw, sizeof raw), next.message, sizeof next.message);
        }
        v = caption_json::get(m, e, "until");
        if (v == nullptr || !clock_read_ds(v, e, &next.until_ds)) {
            next.until_ds = 0;
        }
    }
    const bool changed = !s->known || s->up != next.up || s->running != next.running || s->at_ds != next.at_ds ||
                         s->held_s != next.held_s || s->total_s != next.total_s || s->warn_s != next.warn_s ||
                         s->alert_s != next.alert_s || s->until_ds != next.until_ds ||
                         strcmp(s->label, next.label) != 0 || strcmp(s->message, next.message) != 0;
    next.at_ms = now_ms;
    next.changes = s->changes + (changed ? 1 : 0);
    *s = next;
    return changed ? stage_change::state : stage_change::same;
}

// ---- counting -----------------------------------------------------------------------------------------------------

// Relay's clock now, tenths of a second, carried forward by the panel's.
inline int64_t stage_now_ds(const stage_state &s, uint32_t now_ms)
{
    return s.server_ds + (static_cast<int32_t>(now_ms - s.at_ms) > 0 ? (now_ms - s.at_ms) / 100 : 0);
}

// The number on the clock: seconds left of a countdown (below zero once over), or seconds counted.
inline int32_t stage_shown_s(const stage_state &s, uint32_t now_ms)
{
    if (!s.running) {
        return s.held_s;
    }
    const int64_t ds = s.up ? stage_now_ds(s, now_ms) - s.at_ds : s.at_ds - stage_now_ds(s, now_ms);
    // A countdown says 0:01 until it is over; a count-up says 0:00 for its first second.
    int64_t secs = s.up ? ds / 10 : (ds > 0 ? (ds + 9) / 10 : ds / 10);
    const int64_t limit = 100 * 3600;
    secs = secs > limit ? limit : secs < -limit ? -limit : secs;
    return static_cast<int32_t>(secs);
}

// Only a countdown is coloured, and one set shorter than a threshold is not warned about before it starts.
inline pp_level stage_level(const stage_state &s, int32_t secs)
{
    if (s.up) {
        return pp_level::ok;
    }
    if (secs < 0) {
        return pp_level::over;
    }
    if (secs <= s.alert_s && (s.running || s.total_s > s.alert_s)) {
        return pp_level::red;
    }
    if (secs <= s.warn_s && (s.running || s.total_s > s.warn_s)) {
        return pp_level::amber;
    }
    return pp_level::ok;
}

// The message to show, or "" when there is none or its time is up.
inline const char *stage_message(const stage_state &s, uint32_t now_ms)
{
    return s.until_ds != 0 && stage_now_ds(s, now_ms) >= s.until_ds ? "" : s.message;
}

// What the pane says in place of the clock, or null when it has one.
inline const char *stage_idle_text(const stage_state &s, bool refused, bool relay_down)
{
    if (s.known) {
        return nullptr;
    }
    if (refused) {
        return "Relay is not offering the stage timer.\nTurn it on in Relay admin.";
    }
    return relay_down ? "Relay is not running" : "Connecting to Relay";
}
