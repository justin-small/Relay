#pragma once

// The room's sound (#149): a pane on `kFeedSound` reads the status feed with its sound block,
//
//   GET /stream?stream=status&sound=1
//
//   {"type":"status",...,"sound":{"state":"ok","kind":"room","calibrated":true,"warn_db":85,"limit_db":95,
//    "a_slow":72.4,"c_slow":80.1,"leq_a":71.0,"bands":[31 numbers],
//    "sources":{"m1":{"label":"Room", ...the same fields}}}}
//
// (native/relay-audio/src/metering.rs, `Metering::public`). No `sound` means nothing is measuring. Relay sends the
// whole state when it changes, at most once a second.
//
// No LVGL or ESP-IDF here, so `test_native.cpp` checks it on a laptop.

#include <cstdint>
#include <cstdio>
#include <cstring>

#include "caption_format.h"

constexpr int kSoundBands = 31;           // third octaves, 20 Hz to 20 kHz
constexpr int kSoundSourcesMax = 8;       // as many as a tap is worth stepping through
constexpr size_t kSoundIdBytes = 24;
constexpr size_t kSoundLabelBytes = 41;   // Relay's meter names are at most 40
constexpr int16_t kSoundNone = INT16_MIN;
constexpr int kSoundBarMin = 20;          // the spectrum's scale, as Relay's board widget draws it
constexpr int kSoundBarMax = 120;

struct sound_reading {
    char id[kSoundIdBytes];
    char label[kSoundLabelBytes];
    bool ok;            // false: the meter has no signal
    bool calibrated;
    bool mix;           // the level of the stream mix, not of the room
    bool has_bands;
    int16_t a;          // A slow, C slow, Leq(A): whole dB, kSoundNone when not said
    int16_t c;
    int16_t leq;
    int16_t warn;
    int16_t limit;
    int16_t bands[kSoundBands];
};

struct sound_state {
    bool known = false;
    int count = 0;              // 0: nothing is measuring
    int head = 0;               // Relay's default reading
    sound_reading items[kSoundSourcesMax] = {};
    uint32_t changes = 0;       // counts every message that changed something shown
};

enum class sound_change : uint8_t { ignored, state, same, malformed };

// A JSON number as whole dB, rounded half away from zero and held within +-999. kSoundNone for anything else.
inline int16_t sound_read_db(const char *p, const char *e)
{
    if (p == nullptr || p >= e) {
        return kSoundNone;
    }
    const bool neg = *p == '-';
    if (neg) {
        ++p;
    }
    if (p >= e || *p < '0' || *p > '9') {
        return kSoundNone;
    }
    int v = 0;
    while (p < e && *p >= '0' && *p <= '9') {
        v = v * 10 + (*p - '0');
        v = v > 999 ? 999 : v;
        ++p;
    }
    if (p + 1 < e && *p == '.' && p[1] >= '5' && p[1] <= '9') {
        ++v;
    }
    return static_cast<int16_t>(neg ? -v : v);
}

// One reading's fields from the object at `p` into `*r`, which the caller has zeroed.
inline void sound_read_fields(const char *p, const char *e, sound_reading *r)
{
    char word[16];
    size_t n = 0;
    const char *v = caption_json::get(p, e, "state");
    r->ok = v != nullptr && caption_json::read_string(v, e, word, sizeof word, &n) && strcmp(word, "ok") == 0;
    v = caption_json::get(p, e, "kind");
    r->mix = v != nullptr && caption_json::read_string(v, e, word, sizeof word, &n) && strcmp(word, "mix") == 0;
    bool b = false;
    v = caption_json::get(p, e, "calibrated");
    r->calibrated = v != nullptr && caption_json::read_bool(v, e, &b) && b;
    r->a = sound_read_db(caption_json::get(p, e, "a_slow"), e);
    r->c = sound_read_db(caption_json::get(p, e, "c_slow"), e);
    r->leq = sound_read_db(caption_json::get(p, e, "leq_a"), e);
    r->warn = sound_read_db(caption_json::get(p, e, "warn_db"), e);
    r->limit = sound_read_db(caption_json::get(p, e, "limit_db"), e);
    caption_json::array_iter it;
    const char *list = caption_json::get(p, e, "bands");
    int count = 0;
    if (list != nullptr && caption_json::array_begin(list, e, &it)) {
        while (count < kSoundBands) {
            const char *item = caption_json::array_next(&it);
            if (item == nullptr) {
                break;
            }
            const int16_t db = sound_read_db(item, e);
            if (db == kSoundNone) {
                break;
            }
            r->bands[count++] = db;
        }
    }
    r->has_bands = count == kSoundBands;
}

// Read one status message into `*s`; `scratch` is the second state it is read into first (too big for a task's stack).
inline sound_change sound_apply(sound_state *s, sound_state *scratch, const char *json, size_t len)
{
    const char *e = json + len;
    const char *p = caption_json::ws(json, e);
    if (p == nullptr || p >= e || *p != '{' || caption_json::skip_value(p, e) == nullptr) {
        return sound_change::malformed;
    }
    char word[16];
    size_t n = 0;
    const char *t = caption_json::get(p, e, "type");
    if (t == nullptr || !caption_json::read_string(t, e, word, sizeof word, &n) || strcmp(word, "status") != 0) {
        return sound_change::ignored;
    }
    sound_state &next = *scratch;
    memset(static_cast<void *>(&next), 0, sizeof next);   // padding too: the readings are compared as bytes
    next.known = true;

    const char *sound = caption_json::get(p, e, "sound");
    if (sound != nullptr && *sound == '{') {
        sound_reading head;
        memset(&head, 0, sizeof head);
        sound_read_fields(sound, e, &head);
        // `sources` is an object by id: walk its members.
        const char *q = caption_json::get(sound, e, "sources");
        if (q != nullptr && *q == '{') {
            ++q;
            while (next.count < kSoundSourcesMax) {
                q = caption_json::ws(q, e);
                if (q >= e || *q != '"') {
                    break;
                }
                const char *key = q;
                q = caption_json::skip_string(q, e);
                if (q == nullptr) {
                    break;
                }
                q = caption_json::ws(q, e);
                if (q >= e || *q != ':') {
                    break;
                }
                const char *value = caption_json::ws(q + 1, e);
                q = caption_json::skip_value(value, e);
                if (q == nullptr) {
                    break;
                }
                if (*value == '{') {
                    sound_reading &r = next.items[next.count];
                    caption_json::read_string(key, e, r.id, sizeof r.id, &n);
                    const char *label = caption_json::get(value, e, "label");
                    if (label != nullptr) {
                        char raw[96] = {};
                        if (caption_json::read_string(label, e, raw, sizeof raw, &n)) {
                            caption_fold(raw, strnlen(raw, sizeof raw), r.label, sizeof r.label);
                        }
                    }
                    sound_read_fields(value, e, &r);
                    // Another tool's source gives no thresholds of its own: the default meter's, as the board does.
                    r.warn = r.warn != kSoundNone ? r.warn : head.warn;
                    r.limit = r.limit != kSoundNone ? r.limit : head.limit;
                    ++next.count;
                }
                q = caption_json::ws(q, e);
                if (q >= e || *q != ',') {
                    break;
                }
                ++q;
            }
        }
        if (next.count == 0) {
            next.items[0] = head;
            next.count = 1;
        }
        // The head is one of the sources again, without its name.
        for (int i = 0; i < next.count; ++i) {
            const sound_reading &r = next.items[i];
            if (r.a == head.a && r.c == head.c && r.leq == head.leq && r.calibrated == head.calibrated &&
                memcmp(r.bands, head.bands, sizeof head.bands) == 0) {
                next.head = i;
                break;
            }
        }
        for (int i = 0; i < next.count; ++i) {
            sound_reading &r = next.items[i];
            r.warn = r.warn != kSoundNone ? r.warn : 85;
            r.limit = r.limit != kSoundNone ? r.limit : 95;
        }
    }

    const bool changed = !s->known || s->count != next.count || s->head != next.head ||
                         memcmp(s->items, next.items, sizeof next.items) != 0;
    if (!changed) {
        return sound_change::same;
    }
    next.changes = s->changes + 1;
    memcpy(static_cast<void *>(s), &next, sizeof next);
    return sound_change::state;
}

// The reading to show: the one the screen chose by id while Relay still has it, else Relay's default.
inline int sound_index(const sound_state &s, const char *chosen)
{
    for (int i = 0; chosen[0] != '\0' && i < s.count; ++i) {
        if (strcmp(s.items[i].id, chosen) == 0) {
            return i;
        }
    }
    return s.head;
}

// A room level in dB SPL: a calibrated meter that is not reading the stream mix. Only then is it called SPL.
inline bool sound_is_spl(const sound_reading &r)
{
    return r.calibrated && !r.mix;
}

enum class sound_level : uint8_t { plain, ok, warn, over };

// Against the meter's thresholds, which mean nothing to a level that is not SPL.
inline sound_level sound_level_of(const sound_reading &r, int16_t db)
{
    if (!sound_is_spl(r) || db == kSoundNone) {
        return sound_level::plain;
    }
    return db >= r.limit ? sound_level::over : db >= r.warn ? sound_level::warn : sound_level::ok;
}

// Whole dB, or "--". At most four characters.
inline void sound_db_text(int16_t db, char *out, size_t cap)
{
    if (db == kSoundNone) {
        snprintf(out, cap, "--");
    } else {
        snprintf(out, cap, "%d", static_cast<int>(db < -999 ? -999 : db > 999 ? 999 : db));
    }
}

// A band's bar, in thousandths of the spectrum's height.
inline int sound_bar_permille(int16_t db)
{
    const int v = (static_cast<int>(db) - kSoundBarMin) * 1000 / (kSoundBarMax - kSoundBarMin);
    return v < 0 ? 0 : v > 1000 ? 1000 : v;
}

// The line under the spectrum: why the numbers are not the room's SPL, or that there is no signal.
inline const char *sound_note(const sound_reading &r)
{
    if (!r.ok) {
        return "No signal on the meter input";
    }
    if (r.mix) {
        return "Mix level, not room SPL";
    }
    return r.calibrated ? "" : "Not calibrated: levels are relative";
}

// What the pane says in place of the meter, or null when it has one.
inline const char *sound_idle_text(const sound_state &s, bool refused, bool relay_down)
{
    if (refused) {
        return "This Relay has no status feed.\nUpdate Relay.";
    }
    if (relay_down) {
        return "Relay is not running";
    }
    if (!s.known) {
        return "Connecting to Relay";
    }
    return s.count == 0 ? "No sound meter is on.\nTurn one on in Relay admin." : nullptr;
}
