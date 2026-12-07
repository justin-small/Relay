#pragma once

// The Clock feed (#222): the time of day, the countdown to the next service and the speaker timer. A pane on
// `kFeedClock` reads
//
//   GET /stream?stream=clock&panel=<id>
//
//   {"type":"clock","utc_offset_s":-18000,"next":{"name":"Sunday","starts_at":1794590000},
//    "speaker":{"id":"12","title":"Message","left_s":312.4},"amber_s":120,"red_s":30,"server_time":1794589000.2}
//
// Each message is the whole state (native/relay-server/src/web/clock.rs), sent when something changes and again
// every 5 s. **The panel counts itself between messages**: from `server_time` for the time of day and the
// countdown, and from `left_s` for the speaker, so a panel with no clock of its own is right. `next` and
// `speaker` are null when there is none. The thresholds are this panel's, set in Relay's admin.
//
// No LVGL or ESP-IDF here, so `test_native.cpp` checks it on a laptop.

#include <cstdint>
#include <cstdio>
#include <cstring>

#include "caption_format.h"
#include "pp_format.h"
#include "status_format.h"

constexpr size_t kClockNameBytes = 52;
constexpr uint32_t kClockStaleMs = 20000;       // four missed messages
constexpr int32_t kClockCountdownMax = 10 * 3600;  // further off than this is said in words: the digits stop at 9:59:59

struct clock_state {
    bool known = false;
    int32_t utc_offset_s = 0;
    int64_t server_ds = 0;      // Relay's clock, tenths of a second since 1970, as of `at_ms`
    bool has_next = false;
    char next_name[kClockNameBytes] = {};
    int64_t starts_at = 0;      // seconds since 1970
    bool has_speaker = false;
    char item[24] = {};
    char title[kClockNameBytes] = {};
    int32_t left_ds = 0;        // as of `at_ms`; negative once the item has run over
    int amber_s = 120;
    int red_s = 30;
    uint32_t at_ms = 0;         // the panel's clock when the last message arrived
    uint32_t changes = 0;       // counts every message that changed what the rows are made of
};

enum class clock_change : uint8_t { ignored, state, same, malformed };

inline void clock_clear(clock_state *s)
{
    *s = clock_state();
}

// Tenths of a second from a JSON number: the whole part and the first decimal.
inline bool clock_read_ds(const char *p, const char *e, int64_t *out)
{
    int64_t whole = 0;
    if (!status_read_seconds(p, e, &whole)) {
        return false;
    }
    const bool neg = *p == '-';
    while (p < e && (*p == '-' || (*p >= '0' && *p <= '9'))) {
        ++p;
    }
    int tenth = 0;
    if (p + 1 < e && *p == '.' && p[1] >= '0' && p[1] <= '9') {
        tenth = p[1] - '0';
    }
    *out = whole * 10 + (neg ? -tenth : tenth);
    return true;
}

// A name from `obj[key]`, folded to what the small fonts draw. Empty when it is missing.
inline void clock_read_name(const char *obj, const char *e, const char *key, char *out, size_t cap)
{
    char raw[160] = {};
    size_t n = 0;
    out[0] = '\0';
    const char *v = caption_json::get(obj, e, key);
    if (v != nullptr && caption_json::read_string(v, e, raw, sizeof raw, &n)) {
        caption_fold(raw, strnlen(raw, sizeof raw), out, cap);
    }
}

// Read one message into `*s`. `now_ms` is the panel's clock. Every message re-anchors the counts; `state` is
// returned, and `changes` moves, only when what the rows are made of is different.
inline clock_change clock_apply(clock_state *s, const char *json, size_t len, uint32_t now_ms)
{
    const char *e = json + len;
    const char *p = caption_json::ws(json, e);
    if (p == nullptr || p >= e || *p != '{' || caption_json::skip_value(p, e) == nullptr) {
        return clock_change::malformed;
    }
    char word[16];
    size_t n = 0;
    const char *t = caption_json::get(p, e, "type");
    if (t == nullptr || !caption_json::read_string(t, e, word, sizeof word, &n) || strcmp(word, "clock") != 0) {
        return clock_change::ignored;
    }
    clock_state next;
    next.known = true;
    const char *v = caption_json::get(p, e, "server_time");
    if (v == nullptr || !clock_read_ds(v, e, &next.server_ds)) {
        return clock_change::malformed;
    }
    int64_t number = 0;
    v = caption_json::get(p, e, "utc_offset_s");
    if (v != nullptr && status_read_seconds(v, e, &number) && number > -86400 && number < 86400) {
        next.utc_offset_s = static_cast<int32_t>(number);
    }
    const char *obj = caption_json::get(p, e, "next");
    if (obj != nullptr && *obj == '{') {
        v = caption_json::get(obj, e, "starts_at");
        if (v != nullptr && status_read_seconds(v, e, &next.starts_at)) {
            next.has_next = true;
            clock_read_name(obj, e, "name", next.next_name, sizeof next.next_name);
        }
    }
    obj = caption_json::get(p, e, "speaker");
    if (obj != nullptr && *obj == '{') {
        v = caption_json::get(obj, e, "left_s");
        int64_t ds = 0;
        if (v != nullptr && clock_read_ds(v, e, &ds)) {
            next.has_speaker = true;
            const int64_t limit = 10 * 86400;
            next.left_ds = static_cast<int32_t>(ds > limit ? limit : ds < -limit ? -limit : ds);
            clock_read_name(obj, e, "id", next.item, sizeof next.item);
            clock_read_name(obj, e, "title", next.title, sizeof next.title);
        }
    }
    uint64_t amber = 120;
    uint64_t red = 30;
    v = caption_json::get(p, e, "amber_s");
    if (v != nullptr) {
        caption_json::read_uint(v, e, &amber);
    }
    v = caption_json::get(p, e, "red_s");
    if (v != nullptr) {
        caption_json::read_uint(v, e, &red);
    }
    next.amber_s = static_cast<int>(amber > 86399 ? 86399 : amber);
    next.red_s = static_cast<int>(red > static_cast<uint64_t>(next.amber_s) ? next.amber_s : red);

    const bool changed = !s->known || s->utc_offset_s != next.utc_offset_s || s->has_next != next.has_next ||
                         s->starts_at != next.starts_at || strcmp(s->next_name, next.next_name) != 0 ||
                         s->has_speaker != next.has_speaker || strcmp(s->item, next.item) != 0 ||
                         strcmp(s->title, next.title) != 0 || s->amber_s != next.amber_s || s->red_s != next.red_s;
    next.at_ms = now_ms;
    next.changes = s->changes + (changed ? 1 : 0);
    *s = next;
    return changed ? clock_change::state : clock_change::same;
}

// ---- counting -----------------------------------------------------------------------------------------------------

// Tenths of a second since the last message. A clock that has gone backwards counts as no time.
inline int64_t clock_since_ds(const clock_state &s, uint32_t now_ms)
{
    return static_cast<int32_t>(now_ms - s.at_ms) > 0 ? (now_ms - s.at_ms) / 100 : 0;
}

inline int64_t clock_epoch_s(const clock_state &s, uint32_t now_ms)
{
    return (s.server_ds + clock_since_ds(s, now_ms)) / 10;
}

// The time of day in Relay's zone, as "9:05:07", and whether it is the afternoon.
inline bool clock_time_text(const clock_state &s, uint32_t now_ms, char *out, size_t cap)
{
    int64_t day = (clock_epoch_s(s, now_ms) + s.utc_offset_s) % 86400;
    if (day < 0) {
        day += 86400;
    }
    const unsigned secs = static_cast<unsigned>(day);
    const unsigned hour = secs / 3600;
    snprintf(out, cap, "%u:%02u:%02u", hour % 12 == 0 ? 12u : hour % 12, secs / 60 % 60, secs % 60);
    return hour >= 12;
}

// Seconds to the next service, never below zero (Relay sends the one after it within a second).
inline int64_t clock_countdown_s(const clock_state &s, uint32_t now_ms)
{
    const int64_t left = s.starts_at - clock_epoch_s(s, now_ms);
    return left > 0 ? left : 0;
}

// "in 14 hours", "in 3 days": for a service too far off for the digits.
inline void clock_far_words(int64_t secs, char *out, size_t cap)
{
    const long long hours = static_cast<long long>(secs / 3600);
    if (hours < 48) {
        snprintf(out, cap, "in %lld hours", hours);
    } else {
        snprintf(out, cap, "in %lld days", hours / 24);
    }
}

// The speaker's seconds now, whole seconds toward zero as the ProPresenter timers count.
inline int32_t clock_speaker_s(const clock_state &s, uint32_t now_ms)
{
    return static_cast<int32_t>((s.left_ds - clock_since_ds(s, now_ms)) / 10);
}

// Amber, then red, then over, on the same rule and colours as a ProPresenter countdown.
inline pp_level clock_speaker_level(const clock_state &s, int32_t secs)
{
    pp_timer t;
    t.state = pp_timer_state::running;
    return pp_timer_level(t, secs, s.amber_s, s.red_s);
}

inline bool clock_stale(const clock_state &s, uint32_t now_ms)
{
    return static_cast<int32_t>(now_ms - s.at_ms) > static_cast<int32_t>(kClockStaleMs);
}

// What the pane says before it has been told anything, or null once it has: the panel can then go on telling the
// time by itself.
inline const char *clock_idle_text(const clock_state &s, bool refused, bool relay_down)
{
    if (refused) {
        return "Relay is not offering the clock.\nUpdate Relay.";
    }
    if (s.known) {
        return nullptr;
    }
    return relay_down ? "Relay is not running" : "Connecting to Relay";
}
