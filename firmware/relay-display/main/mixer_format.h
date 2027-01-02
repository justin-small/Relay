#pragma once

// The sound desk a full-screen pane controls (#1276, #1277): what Relay says of it, what the panel asks for, and the banks
// kept on the panel. Over HTTPS only, on the port Relay's `targets` names as `desk_port`, and only to the certificate the
// panel was paired with (native/modules/audio_mixers/src/panel_routes.rs):
//
//   POST /mixer/_panel/state    {"panel","key"[,"pair":true,"desk"]}
//   POST /mixer/_panel/wall     {"panel","key"}            the desk and its meters, as server-sent events
//   POST /mixer/_panel/channel  {"panel","key","n"}        one input's processing
//   POST /mixer/_panel/sends    {"panel","key","to"}       what every input sends to one mix
//   POST /mixer/_panel/scenes   {"panel","key"}
//   POST /mixer/_panel/control  {"panel","key","action",..,"was"}
//
// **What the desk has not said is unknown, never a default**, and a change always carries what the panel was showing, so
// Relay refuses it when somebody else moved first.
//
// No LVGL or ESP-IDF here, so `test_native.cpp` checks it on a laptop.

#include <cmath>
#include <cstdint>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <new>

#include "desk_format.h"
#include "form.h"
#include "paging_format.h"

namespace mixer {

constexpr int kStripsMax = 344;      // an Avantis addresses 339
constexpr int kInputsMax = 128;
constexpr int kBanks = 3;
constexpr int kBankStrips = 16;
constexpr int kLayers = 8;
constexpr int kColoursMax = 10;
constexpr int kScenesMax = 500;
constexpr int kBandsMax = 8;
constexpr int16_t kNoLevel = INT16_MIN;
constexpr int kOffDb10 = -900;
constexpr size_t kKeyBytes = 8;      // "smtx20"
constexpr size_t kNameBytes = 20;

// Back to its first state in place: these are too big to make one on a task's stack and copy it over.
template <class T> inline void reset(T *p)
{
    p->~T();
    new (p) T();
}

enum class tri : uint8_t { unknown, off, on };
inline tri tri_of(bool b) { return b ? tri::on : tri::off; }

enum class Phase : uint8_t {
    off,            // not paired: the pane shows the public wall
    connecting,
    pair,           // the code is on the glass
    expired,        // nobody approved it in time
    ok,
    revoked,        // an operator took the pairing back
    cert_changed,   // Relay's certificate is not the one this panel was paired with
    other_desk,     // paired, with another desk than the pane's
    no_desk,        // the desk was removed from Relay
    unreachable,
    not_offered,    // Relay offers no desks, or has no HTTPS port
};

// What the pane says while it has no mixer to show, or null.
inline const char *phase_text(Phase p)
{
    switch (p) {
    case Phase::connecting: return "Connecting to Relay";
    case Phase::pair:
        return "In Relay, open Audio Mixers and then Panels.\nCheck that it shows this code, choose what the panel may do, and pair it.";
    case Phase::expired: return "The code is too old. Tap Pair again for a new one.";
    case Phase::revoked: return "This panel is no longer paired with the sound desk.\nAn operator unpaired it in Relay. Tap Pair again to ask for it.";
    case Phase::cert_changed:
        return "Relay's certificate is not the one this panel was paired with.\nCheck with whoever runs Relay, then tap Pair again.";
    case Phase::other_desk: return "This panel is paired with another sound desk.\nTap Pair again to pair it with this one instead.";
    case Phase::no_desk: return "That sound desk is no longer set up in Relay.";
    case Phase::unreachable: return "Relay did not answer. The panel keeps trying.\nNothing you do here reaches the desk until it is back.";
    case Phase::not_offered: return "Relay is not offering the sound desks.\nTurn Audio Mixers on in Relay admin.";
    case Phase::off:
    case Phase::ok: break;
    }
    return nullptr;
}

inline bool phase_can_pair(Phase p)
{
    return p == Phase::expired || p == Phase::revoked || p == Phase::cert_changed || p == Phase::other_desk;
}

// ---- reading ------------------------------------------------------------------------------------------------------------

// `obj[key]` as a number.
inline bool read_number(const char *obj, const char *e, const char *key, double *out)
{
    const char *v = obj != nullptr ? caption_json::get(obj, e, key) : nullptr;
    v = v != nullptr ? caption_json::ws(v, e) : nullptr;
    const char *q = v != nullptr ? caption_json::skip_value(v, e) : nullptr;
    char text[24];
    if (q == nullptr || q <= v || q - v >= static_cast<int>(sizeof text) || !(*v == '-' || (*v >= '0' && *v <= '9'))) {
        return false;
    }
    memcpy(text, v, q - v);
    text[q - v] = '\0';
    *out = strtod(text, nullptr);
    return true;
}

// One array member in tenths of a dB, `kNoLevel` when it is null or not a number.
inline int16_t read_level(const char *v, const char *e)
{
    int64_t ds = 0;
    if (v == nullptr || !clock_read_ds(v, e, &ds)) {
        return kNoLevel;
    }
    return static_cast<int16_t>(ds < -1280 ? -1280 : ds > 300 ? 300 : ds);
}

inline tri read_tri(const char *obj, const char *e, const char *key)
{
    bool b = false;
    const char *v = obj != nullptr ? caption_json::get(obj, e, key) : nullptr;
    return v != nullptr && caption_json::read_bool(v, e, &b) ? tri_of(b) : tri::unknown;
}

inline int read_int(const char *obj, const char *e, const char *key, int most)
{
    uint64_t n = 0;
    const char *v = obj != nullptr ? caption_json::get(obj, e, key) : nullptr;
    return v != nullptr && caption_json::read_uint(v, e, &n) && n <= static_cast<uint64_t>(most) ? static_cast<int>(n) : 0;
}

inline bool whole_object(const char *json, size_t len)
{
    const char *e = json + len;
    const char *p = caption_json::ws(json, e);
    if (p == nullptr || p >= e || *p != '{') {
        return false;
    }
    const char *end = caption_json::skip_value(p, e);
    return end != nullptr && caption_json::ws(end, e) == e;
}

// ---- strips -------------------------------------------------------------------------------------------------------------

constexpr const char *kKinds[] = {"in", "mix", "main", "dca", "grp", "sgrp", "smix", "mtx", "smtx", "fxs", "sfxs", "fxr", "mgrp"};

// The number in a strip's key ("smix3" is 3) and its kind; 0 for anything that is no key.
inline int strip_number(const char *key, const char **kind = nullptr)
{
    size_t n = 0;
    while (key[n] >= 'a' && key[n] <= 'z') {
        ++n;
    }
    int number = 0;
    size_t digits = 0;
    for (; key[n + digits] >= '0' && key[n + digits] <= '9' && digits < 4; ++digits) {
        number = number * 10 + key[n + digits] - '0';
    }
    if (digits == 0 || digits > 3 || key[n] == '0' || key[n + digits] != '\0') {
        return 0;
    }
    for (const char *k : kKinds) {
        if (strlen(k) == n && strncmp(k, key, n) == 0) {
            if (kind != nullptr) {
                *kind = k;
            }
            return number;
        }
    }
    return 0;
}

inline bool strip_is(const char *key, const char *kind)
{
    const char *k = nullptr;
    return strip_number(key, &k) != 0 && strcmp(k, kind) == 0;
}

// The key of input `n`, which is at most `kInputsMax`.
inline void input_key(int n, char (&out)[kKeyBytes])
{
    snprintf(out, sizeof out, "in%u", static_cast<unsigned>(static_cast<uint8_t>(n)));
}

constexpr const char *kLayerNames[kLayers] = {"Inputs", "Groups", "Mixes", "FX", "Matrix", "Main", "DCAs", "Mute grp"};

// Which layer shows a strip.
inline int strip_layer(const char *key)
{
    static constexpr int kOf[] = {0, 2, 5, 6, 1, 1, 2, 4, 4, 3, 3, 3, 7};
    const char *kind = nullptr;
    if (strip_number(key, &kind) == 0) {
        return -1;
    }
    for (size_t i = 0; i < sizeof kOf / sizeof kOf[0]; ++i) {
        if (strcmp(kKinds[i], kind) == 0) {
            return kOf[i];
        }
    }
    return -1;
}

// "IP 12", "ST Mix 3": a strip's place on the desk.
inline void strip_place(const char *key, char *out, size_t cap)
{
    static constexpr const char *kShort[] = {"IP", "Mix", "Main", "DCA", "Grp", "ST Grp", "ST Mix", "Mtx", "ST Mtx", "FX", "ST FX", "FX Rtn", "Mute"};
    const char *kind = nullptr;
    const int n = strip_number(key, &kind);
    out[0] = '\0';
    for (size_t i = 0; n != 0 && i < sizeof kShort / sizeof kShort[0]; ++i) {
        if (strcmp(kKinds[i], kind) == 0) {
            snprintf(out, cap, "%s %d", kShort[i], n);
        }
    }
}

struct Strip {
    char key[kKeyBytes] = {};
    char name[kNameBytes] = {};
    uint32_t colour = 0;
    bool has_db = false;
    int16_t db10 = 0;
    desk_mute mute = desk_mute::unknown;
};

// What the desk's own protocol lets Relay do.
struct Can {
    uint8_t name = 0;          // the longest name it takes, 0 for none
    bool send = false;         // sends can be set
    bool sends = false;        // and read
    bool assign = false;
    bool mix_strip = false;    // an input's pan, send pre or post and groups can be set
    bool preamp = false;
    bool channel = false;      // an input's processing can be read
    int scenes = 0;
    bool meters = false;
    bool full_scale = false;   // the meters are dBFS, so a clip can be told
    int colours = 0;
    char colour[kColoursMax][8] = {};
};

struct Desk {
    bool known = false;
    bool connected = false;
    bool mix = false;          // the operator allows faders, mutes and sends
    bool full = false;         // and the rest
    Can can;
    char name[44] = {};
    char notice[96] = {};
    int scene = 0;
    char scene_name[44] = {};
    int count = 0;
    Strip strips[kStripsMax];
};

inline const Strip *find(const Desk &d, const char *key)
{
    for (int i = 0; i < d.count; ++i) {
        if (strcmp(d.strips[i].key, key) == 0) {
            return &d.strips[i];
        }
    }
    return nullptr;
}

inline void read_access(const char *obj, const char *e, bool *mix, bool *full)
{
    char word[12];
    desk_read_text(obj, e, "access", word, sizeof word);
    *full = strcmp(word, "full") == 0;
    *mix = *full || strcmp(word, "mix") == 0;
}

// A `{"type":"mixer"}` event into `*d`. False, with `*d` cleared, when it is not whole.
inline bool parse_desk(Desk *d, const char *json, size_t len)
{
    reset(d);
    const char *e = json + len;
    char word[12];
    if (!whole_object(json, len)) {
        return false;
    }
    desk_read_text(json, e, "type", word, sizeof word);
    if (strcmp(word, "mixer") != 0) {
        return false;
    }
    const char *v = caption_json::get(json, e, "connected");
    caption_json::array_iter it;
    const char *list = caption_json::get(json, e, "strips");
    if (v == nullptr || !caption_json::read_bool(v, e, &d->connected) || list == nullptr || !caption_json::array_begin(list, e, &it)) {
        return false;
    }
    read_access(json, e, &d->mix, &d->full);
    desk_read_text(json, e, "name", d->name, sizeof d->name);
    desk_read_text(json, e, "notice", d->notice, sizeof d->notice);
    desk_read_text(json, e, "scene_name", d->scene_name, sizeof d->scene_name);
    d->scene = read_int(json, e, "scene", 9999);
    if (const char *c = caption_json::get(json, e, "can")) {
        d->can.name = static_cast<uint8_t>(read_int(c, e, "name", kNameBytes - 1));
        d->can.send = read_tri(c, e, "send") == tri::on;
        d->can.sends = read_tri(c, e, "sends") == tri::on;
        d->can.assign = read_tri(c, e, "assign") == tri::on;
        d->can.mix_strip = read_tri(c, e, "mix_strip") == tri::on;
        d->can.preamp = read_tri(c, e, "preamp") == tri::on;
        d->can.channel = read_tri(c, e, "channel") == tri::on;
        d->can.scenes = read_int(c, e, "scenes", 9999);
        desk_read_text(c, e, "meters", word, sizeof word);
        d->can.meters = word[0] != '\0';
        d->can.full_scale = strcmp(word, "dbfs") == 0;
        caption_json::array_iter ci;
        const char *colours = caption_json::get(c, e, "colours");
        if (colours != nullptr && caption_json::array_begin(colours, e, &ci)) {
            size_t n = 0;
            while (d->can.colours < kColoursMax) {
                const char *item = caption_json::array_next(&ci);
                if (item == nullptr) {
                    break;
                }
                auto &slot = d->can.colour[d->can.colours];
                // "off" is a colour a strip can be given; any other must be one this panel draws.
                if (caption_json::read_string(item, e, slot, sizeof slot, &n) && (strcmp(slot, "off") == 0 || desk_colour_hex(slot) != 0)) {
                    ++d->can.colours;
                }
            }
        }
    }
    while (d->count < kStripsMax) {
        const char *item = caption_json::array_next(&it);
        if (item == nullptr) {
            break;
        }
        caption_json::array_iter cell;
        const char *key = caption_json::array_begin(item, e, &cell) ? caption_json::array_next(&cell) : nullptr;
        Strip &s = d->strips[d->count];
        s = Strip();
        size_t n = 0;
        if (key == nullptr || !caption_json::read_string(key, e, s.key, sizeof s.key, &n) || strip_number(s.key) == 0) {
            reset(d);
            return false;
        }
        char raw[96] = {};
        if ((v = caption_json::array_next(&cell)) != nullptr && caption_json::read_string(v, e, raw, sizeof raw, &n)) {
            caption_fold(raw, strnlen(raw, sizeof raw), s.name, sizeof s.name);
        }
        char colour[8] = {};
        if ((v = caption_json::array_next(&cell)) != nullptr && caption_json::read_string(v, e, colour, sizeof colour, &n)) {
            s.colour = desk_colour_hex(colour);
        }
        const int16_t db = read_level(caption_json::array_next(&cell), e);
        s.has_db = db != kNoLevel;
        s.db10 = s.has_db ? db : 0;
        bool muted = false;
        if ((v = caption_json::array_next(&cell)) != nullptr && caption_json::read_bool(v, e, &muted)) {
            s.mute = muted ? desk_mute::muted : desk_mute::live;
        }
        ++d->count;
    }
    d->known = true;
    return true;
}

// The meters, one per strip of the last desk event, with the highest of the last moments held.
struct Levels {
    int count = 0;
    int16_t now[kStripsMax];
    int16_t peak[kStripsMax];
    uint32_t peak_at[kStripsMax];
    uint32_t clip_at[kStripsMax];   // 0 when it has not

    void clear()
    {
        count = 0;
        for (int i = 0; i < kStripsMax; ++i) {
            now[i] = peak[i] = kNoLevel;
            peak_at[i] = clip_at[i] = 0;
        }
    }
};

constexpr uint32_t kPeakHoldMs = 1500;
constexpr uint32_t kClipHoldMs = 3000;

// A `{"type":"levels"}` event. `full_scale`: the desk's meters are dBFS, so one at the top has clipped.
inline bool parse_levels(Levels *l, const char *json, size_t len, bool full_scale, uint32_t t)
{
    const char *e = json + len;
    caption_json::array_iter it;
    const char *list = whole_object(json, len) ? caption_json::get(json, e, "db") : nullptr;
    if (list == nullptr || !caption_json::array_begin(list, e, &it)) {
        return false;
    }
    int i = 0;
    for (; i < kStripsMax; ++i) {
        const char *v = caption_json::array_next(&it);
        if (v == nullptr) {
            break;
        }
        const int16_t db = read_level(v, e);
        l->now[i] = db;
        if (db == kNoLevel || db >= l->peak[i] || t - l->peak_at[i] > kPeakHoldMs) {
            l->peak[i] = db;
            l->peak_at[i] = t;
        }
        if (full_scale && db != kNoLevel && db >= -1) {
            l->clip_at[i] = t != 0 ? t : 1;
        }
    }
    l->count = i;
    return true;
}

inline bool clipped(const Levels &l, int i, uint32_t t)
{
    return l.clip_at[i] != 0 && t - l.clip_at[i] < kClipHoldMs;
}

// How far up a meter is drawn, 0 to 1000: -60 dB at the bottom, 0 at the top.
inline int meter_permille(int16_t db10)
{
    const int p = db10 == kNoLevel ? 0 : (db10 + 600) * 1000 / 600;
    return p < 0 ? 0 : p > 1000 ? 1000 : p;
}

// ---- banks --------------------------------------------------------------------------------------------------------------

struct Bank {
    int count = 0;
    char keys[kBankStrips][kKeyBytes] = {};
};

inline int bank_find(const Bank &b, const char *key)
{
    for (int i = 0; i < b.count; ++i) {
        if (strcmp(b.keys[i], key) == 0) {
            return i;
        }
    }
    return -1;
}

inline bool bank_add(Bank *b, const char *key)
{
    if (b->count >= kBankStrips || strip_number(key) == 0 || strlen(key) >= kKeyBytes || bank_find(*b, key) >= 0) {
        return false;
    }
    snprintf(b->keys[b->count++], kKeyBytes, "%s", key);
    return true;
}

inline void bank_remove(Bank *b, int at)
{
    if (at < 0 || at >= b->count) {
        return;
    }
    for (int i = at; i + 1 < b->count; ++i) {
        memcpy(b->keys[i], b->keys[i + 1], kKeyBytes);
    }
    b->keys[--b->count][0] = '\0';
}

// Move the strip at `at` one place. Returns where it is now.
inline int bank_move(Bank *b, int at, int by)
{
    const int to = at + by;
    if (at < 0 || at >= b->count || to < 0 || to >= b->count) {
        return at;
    }
    char held[kKeyBytes];
    memcpy(held, b->keys[at], kKeyBytes);
    memcpy(b->keys[at], b->keys[to], kKeyBytes);
    memcpy(b->keys[to], held, kKeyBytes);
    return to;
}

// Kept as "in1,smix3|dca1||" (each bank ends with '|').
constexpr size_t kBanksText = kBanks * (kBankStrips * kKeyBytes + 1) + 1;

inline void banks_write(const Bank (&banks)[kBanks], char (&out)[kBanksText])
{
    size_t o = 0;
    out[0] = '\0';
    for (const Bank &b : banks) {
        for (int i = 0; i < b.count; ++i) {
            o += snprintf(out + o, sizeof out - o, "%s%s", i ? "," : "", b.keys[i]);
        }
        o += snprintf(out + o, sizeof out - o, "|");
    }
}

// False, with the banks left alone, for anything `banks_write` did not write.
inline bool banks_read(const char *text, Bank (&out)[kBanks])
{
    Bank banks[kBanks];
    for (Bank &b : banks) {
        while (*text != '|') {
            char key[kKeyBytes] = {};
            size_t n = 0;
            while (*text != '\0' && *text != ',' && *text != '|' && n + 1 < sizeof key) {
                key[n++] = *text++;
            }
            if (!bank_add(&b, key) || (*text != ',' && *text != '|') || (*text == ',' && *++text == '|')) {
                return false;
            }
        }
        ++text;
    }
    if (*text != '\0') {
        return false;
    }
    for (int i = 0; i < kBanks; ++i) {
        out[i] = banks[i];
    }
    return true;
}

// The banks of a panel set up before pairing (#1276): a form with "a", "b" and "c", each up to 16 input numbers.
inline bool banks_from_form(const char *form, Bank (&out)[kBanks])
{
    Bank banks[kBanks];
    for (int i = 0; i < kBanks; ++i) {
        const char field[] = {static_cast<char>('a' + i), '\0'};
        char text[112];
        if (form_get(form, field, text, sizeof text) < 0) {
            return false;
        }
        for (const char *p = text; *p != '\0';) {
            int n = 0;
            const char *start = p;
            while (*p >= '0' && *p <= '9' && n <= kInputsMax) {
                n = n * 10 + *p++ - '0';
            }
            char key[kKeyBytes];
            input_key(n, key);
            if (p == start || n < 1 || n > kInputsMax || !bank_add(&banks[i], key) || (*p == ',' && *++p == '\0')) {
                return false;
            }
        }
    }
    for (int i = 0; i < kBanks; ++i) {
        out[i] = banks[i];
    }
    return true;
}

// The strips of one page of a layer (0 to 7) or a bank (8 to 10), as indices into the desk's; -1 for a bank's strip the
// desk no longer has. Returns how many pages there are.
inline int page_strips(const Desk &d, const Bank (&banks)[kBanks], int layer, int page, int per_page, int *out, int *count)
{
    *count = 0;
    if (layer >= kLayers) {
        const Bank &b = banks[layer - kLayers < kBanks ? layer - kLayers : 0];
        const int pages = b.count > per_page ? (b.count + per_page - 1) / per_page : 1;
        for (int i = page * per_page; i < b.count && *count < per_page; ++i) {
            const Strip *s = find(d, b.keys[i]);
            out[(*count)++] = s != nullptr ? static_cast<int>(s - d.strips) : -1;
        }
        return pages;
    }
    int n = 0;
    for (int i = 0; i < d.count; ++i) {
        if (strip_layer(d.strips[i].key) == layer) {
            if (n >= page * per_page && *count < per_page) {
                out[(*count)++] = i;
            }
            ++n;
        }
    }
    return n > per_page ? (n + per_page - 1) / per_page : 1;
}

// ---- sends --------------------------------------------------------------------------------------------------------------

struct Send {
    tri on = tri::unknown;
    tri pre = tri::unknown;
    bool has_db = false;
    int16_t db10 = 0;
};

struct Sends {
    char to[kKeyBytes] = {};
    char name[kNameBytes] = {};
    uint32_t at = 0;            // when it was read
    Send in[kInputsMax + 1];    // by input number
};

inline bool parse_sends(Sends *s, const char *json, size_t len, uint32_t t)
{
    reset(s);
    const char *e = json + len;
    const char *all = whole_object(json, len) ? caption_json::get(json, e, "sends") : nullptr;
    size_t n = 0;
    const char *to = all != nullptr ? caption_json::get(json, e, "to") : nullptr;
    if (to == nullptr || !caption_json::read_string(to, e, s->to, sizeof s->to, &n) || strip_number(s->to) == 0) {
        reset(s);
        return false;
    }
    desk_read_text(json, e, "name", s->name, sizeof s->name);
    for (int i = 1; i <= kInputsMax; ++i) {
        char key[kKeyBytes];
        input_key(i, key);
        const char *v = caption_json::get(all, e, key);
        if (v == nullptr) {
            continue;
        }
        Send &one = s->in[i];
        one.on = read_tri(v, e, "on");
        one.pre = read_tri(v, e, "pre");
        const int16_t db = read_level(caption_json::get(v, e, "db"), e);
        one.has_db = db != kNoLevel;
        one.db10 = one.has_db ? db : 0;
    }
    s->at = t != 0 ? t : 1;
    return true;
}

// ---- scenes -------------------------------------------------------------------------------------------------------------

struct Scenes {
    bool known = false;
    int most = 0;
    int count = 0;
    struct {
        uint16_t n;
        char name[42];
    } list[kScenesMax];
};

inline bool parse_scenes(Scenes *s, const char *json, size_t len)
{
    memset(static_cast<void *>(s), 0, sizeof *s);
    const char *e = json + len;
    caption_json::array_iter it;
    const char *list = whole_object(json, len) ? caption_json::get(json, e, "scenes") : nullptr;
    if (list == nullptr || !caption_json::array_begin(list, e, &it)) {
        return false;
    }
    s->most = read_int(json, e, "most", 9999);
    while (s->count < kScenesMax) {
        const char *item = caption_json::array_next(&it);
        if (item == nullptr) {
            break;
        }
        caption_json::array_iter cell;
        uint64_t n = 0;
        size_t used = 0;
        char raw[160] = {};
        const char *v = caption_json::array_begin(item, e, &cell) ? caption_json::array_next(&cell) : nullptr;
        if (v == nullptr || !caption_json::read_uint(v, e, &n) || n < 1 || n > 9999) {
            continue;
        }
        auto &slot = s->list[s->count++];
        slot.n = static_cast<uint16_t>(n);
        if ((v = caption_json::array_next(&cell)) != nullptr && caption_json::read_string(v, e, raw, sizeof raw, &used)) {
            caption_fold(raw, strnlen(raw, sizeof raw), slot.name, sizeof slot.name);
        }
    }
    s->known = true;
    return true;
}

// ---- an input's processing ------------------------------------------------------------------------------------------------

struct Band {
    bool in = false;
    bool known = false;      // it has a frequency
    double hz = 0;
    double db = 0;
    double octaves = 1;
    char type[12] = {};
};

// A screen of the channel: a line of names and the values beside them.
struct Page {
    char names[360] = {};
    char values[520] = {};
};

constexpr int kPages = 5;
constexpr const char *kPageNames[kPages] = {"Preamp", "Dynamics", "EQ", "Filters", "Routing"};

struct Channel {
    int n = 0;                 // 0: nothing read
    bool socket = false;       // the input is on a preamp Relay can set
    bool has_gain = false;
    int gain10 = 0;
    double gain = 0;           // as Relay said it, to hand back
    tri pad = tri::unknown;
    tri phantom = tri::unknown;
    tri main = tri::unknown;
    bool has_pan = false;
    int pan = 0;               // steps right of the middle, -37 to 37
    bool has_grps = false;
    uint32_t grps = 0;         // bit n-1: in group n
    bool has_dcas = false;
    bool has_mutes = false;
    uint32_t dcas = 0;         // bit n-1
    uint32_t mutes = 0;
    tri peq = tri::unknown;
    int bands = 0;
    Band band[kBandsMax];
    Page page[kPages];
};

inline const char *in_text(tri t)
{
    return t == tri::on ? "In" : t == tri::off ? "Bypassed" : "Not known";
}

inline void put(Page &p, const char *name, const char *value)
{
    const size_t a = strlen(p.names), b = strlen(p.values);
    if (a + strlen(name) + 2 > sizeof p.names || b + strlen(value) + 2 > sizeof p.values) {
        return;   // both or neither: the two columns stay level
    }
    snprintf(p.names + a, sizeof p.names - a, "%s%s", a ? "\n" : "", name);
    snprintf(p.values + b, sizeof p.values - b, "%s%s", b ? "\n" : "", value);
}

inline void db_words(double v, char *out, size_t cap)
{
    if (v <= -90) {
        snprintf(out, cap, "-inf dB");
    } else {
        snprintf(out, cap, "%s%.1f dB", v > 0 ? "+" : "", v);
    }
}

inline void hz_words(double v, char *out, size_t cap)
{
    if (v >= 1000) {
        snprintf(out, cap, "%.2f kHz", v / 1000);
    } else {
        snprintf(out, cap, v >= 100 ? "%.0f Hz" : "%.1f Hz", v);
    }
}

enum class unit : uint8_t { db, hz, ms };

inline void put_number(Page &p, const char *name, const char *obj, const char *e, const char *key, unit u)
{
    char text[24] = "Not known";
    double v = 0;
    if (read_number(obj, e, key, &v)) {
        if (u == unit::db) {
            db_words(v, text, sizeof text);
        } else if (u == unit::hz) {
            hz_words(v, text, sizeof text);
        } else {
            snprintf(text, sizeof text, v < 1 ? "%.2f ms" : "%.1f ms", v);
        }
    }
    put(p, name, text);
}

inline void put_text(Page &p, const char *name, const char *obj, const char *e, const char *key)
{
    char text[64] = {};
    if (obj != nullptr) {
        desk_read_text(obj, e, key, text, sizeof text);
    }
    put(p, name, text[0] != '\0' ? text : "Not known");
}

inline void put_switch(Page &p, const char *name, const char *obj, const char *e, const char *key, const char *on, const char *off)
{
    const tri t = read_tri(obj, e, key);
    put(p, name, t == tri::on ? on : t == tri::off ? off : "Not known");
}

// A list of names or numbers, or of `{"n"}` objects.
inline void put_list(Page &p, const char *name, const char *obj, const char *e, const char *key, uint32_t *bits = nullptr, bool *known = nullptr)
{
    char text[160] = {};
    size_t o = 0;
    caption_json::array_iter it;
    const char *list = obj != nullptr ? caption_json::get(obj, e, key) : nullptr;
    if (list == nullptr || !caption_json::array_begin(list, e, &it)) {
        put(p, name, "Not known");
        return;
    }
    if (known != nullptr) {
        *known = true;
    }
    while (const char *item = caption_json::array_next(&it)) {
        char word[48] = {};
        uint64_t n = 0;
        size_t used = 0;
        const char *v = caption_json::ws(item, e);
        if (v != nullptr && *v == '{') {
            v = caption_json::get(v, e, "n");
        }
        if (v == nullptr) {
            continue;
        }
        if (caption_json::read_uint(v, e, &n)) {
            snprintf(word, sizeof word, "%u", static_cast<unsigned>(n));
            if (bits != nullptr && n >= 1 && n <= 32) {
                *bits |= 1u << (n - 1);
            }
        } else {
            char raw[96] = {};
            if (caption_json::read_string(v, e, raw, sizeof raw, &used)) {
                caption_fold(raw, strnlen(raw, sizeof raw), word, sizeof word);
            }
        }
        if (word[0] != '\0' && o + strlen(word) + 3 < sizeof text) {
            o += snprintf(text + o, sizeof text - o, "%s%s", o ? ", " : "", word);
        }
    }
    put(p, name, o ? text : "None");
}

// "1/4" or "0.3" octaves.
inline double octaves_of(const char *width)
{
    char *end = nullptr;
    const double a = strtod(width, &end);
    const double b = end != nullptr && *end == '/' ? strtod(end + 1, nullptr) : 1;
    return a > 0 && b > 0 ? a / b : 1;
}

// The usual digital EQ shapes with the desk's settings, as the web page draws them (audio_mixers_channel.js). The
// console's own filters may differ slightly, above all in a shelf.
inline double band_gain(const Band &b, double f)
{
    if (!b.in || !b.known || b.hz <= 0) {
        return 0;
    }
    constexpr double kPi = 3.14159265358979323846, kRate = 96000;
    const double w0 = 2 * kPi * (b.hz < kRate / 2.1 ? b.hz : kRate / 2.1) / kRate, w = 2 * kPi * f / kRate;
    const double c = cos(w0), s = sin(w0), A = pow(10, b.db / 40), r = 2 * sqrt(A);
    double a = s / sqrt(2.0), n[3], d[3];
    if (strcmp(b.type, "Bell") == 0) {
        a = s * sinh(log(2.0) / 2 * b.octaves * w0 / s);
        n[0] = 1 + a * A; n[1] = -2 * c; n[2] = 1 - a * A;
        d[0] = 1 + a / A; d[1] = -2 * c; d[2] = 1 - a / A;
    } else if (strcmp(b.type, "LF shelf") == 0 || strcmp(b.type, "HF shelf") == 0) {
        const double k = b.type[0] == 'L' ? 1 : -1;
        n[0] = A * (A + 1 - k * (A - 1) * c + r * a); n[1] = k * 2 * A * (A - 1 - k * (A + 1) * c); n[2] = A * (A + 1 - k * (A - 1) * c - r * a);
        d[0] = A + 1 + k * (A - 1) * c + r * a; d[1] = k * -2 * (A - 1 + k * (A + 1) * c); d[2] = A + 1 + k * (A - 1) * c - r * a;
    } else if (strcmp(b.type, "Low pass") == 0 || strcmp(b.type, "High pass") == 0) {
        const double k = b.type[0] == 'L' ? 1 : -1, m = 1 - k * c;
        n[0] = m / 2; n[1] = k * m; n[2] = m / 2;
        d[0] = 1 + a; d[1] = -2 * c; d[2] = 1 - a;
    } else {
        return 0;
    }
    auto power = [w](const double (&x)[3]) {
        const double re = x[0] + x[1] * cos(w) + x[2] * cos(2 * w), im = x[1] * sin(w) + x[2] * sin(2 * w);
        return re * re + im * im;
    };
    const double q = power(n) / power(d);
    return 10 * log10(q > 1e-9 ? q : 1e-9);
}

// The EQ's gain in dB at `f`, whether or not the whole EQ is bypassed.
inline double eq_gain(const Channel &c, double f)
{
    double sum = 0;
    for (int i = 0; i < c.bands; ++i) {
        sum += band_gain(c.band[i], f);
    }
    return sum;
}

inline bool parse_channel(Channel *c, int n, const char *json, size_t len)
{
    reset(c);
    const char *e = json + len;
    if (!whole_object(json, len) || read_int(json, e, "channel", kInputsMax) != n || n < 1) {
        return false;
    }
    auto get = [&](const char *key) -> const char * {
        const char *v = caption_json::get(json, e, key);
        v = v != nullptr ? caption_json::ws(v, e) : nullptr;
        return v != nullptr && v < e && *v == '{' ? v : nullptr;
    };
    const char *level = get("level"), *pre = get("preamp"), *trim = get("trim"), *model = get("model");
    const char *gate = get("gate"), *comp = get("comp"), *peq = get("peq"), *hpf = get("hpf"), *lpf = get("lpf"), *delay = get("delay");
    c->socket = get("socket") != nullptr && pre != nullptr;
    c->has_gain = read_number(pre, e, "gain", &c->gain);
    c->gain10 = static_cast<int>(lround(c->gain * 10));
    c->pad = read_tri(pre, e, "pad");
    c->phantom = read_tri(pre, e, "phantom");
    c->main = read_tri(level, e, "main");

    Page &p = c->page[0];
    put_text(p, "Patched from", json, e, "source");
    if (pre != nullptr) {
        put_number(p, "Gain", pre, e, "gain", unit::db);
        put_switch(p, "Pad", pre, e, "pad", "On", "Off");
        put_switch(p, "48V", pre, e, "phantom", "On", "Off");
    } else {
        put(p, "Gain", "No preamp Relay can read");
    }
    put_number(p, "Trim", trim, e, "db", unit::db);
    put_switch(p, "Polarity", trim, e, "polarity", "Reversed", "Normal");
    put_text(p, "Preamp model", model, e, "model");
    put(p, "Model state", in_text(read_tri(model, e, "in")));
    put_number(p, "Before the fader", level, e, "meter", unit::db);

    Page &dyn = c->page[1];
    put(dyn, "Gate", in_text(read_tri(gate, e, "in")));
    put_text(dyn, "Type", gate, e, "type");
    if (gate != nullptr && caption_json::get(gate, e, "upper") != nullptr) {
        put_number(dyn, "Upper threshold", gate, e, "upper", unit::db);
        put_number(dyn, "Lower threshold", gate, e, "lower", unit::db);
    } else {
        put_number(dyn, "Threshold", gate, e, "threshold", unit::db);
    }
    put_number(dyn, "Depth", gate, e, "depth", unit::db);
    put_number(dyn, "Attack", gate, e, "attack", unit::ms);
    put_number(dyn, "Hold", gate, e, "hold", unit::ms);
    put_number(dyn, "Release", gate, e, "release", unit::ms);
    put(dyn, "Compressor", in_text(read_tri(comp, e, "in")));
    put_text(dyn, "Type", comp, e, "type");
    if (read_tri(comp, e, "read") != tri::off) {
        put_number(dyn, "Threshold", comp, e, "threshold", unit::db);
        put_text(dyn, "Ratio", comp, e, "ratio");
        put_number(dyn, "Make-up gain", comp, e, "gain", unit::db);
        put_number(dyn, "Attack", comp, e, "attack", unit::ms);
        put_number(dyn, "Release", comp, e, "release", unit::ms);
    } else {
        put(dyn, "Controls", "Relay reads Manual Peak and Manual RMS only");
    }

    Page &eq = c->page[2];
    c->peq = read_tri(peq, e, "in");
    put(eq, "Parametric EQ", in_text(c->peq));
    caption_json::array_iter it;
    const char *bands = peq != nullptr ? caption_json::get(peq, e, "bands") : nullptr;
    if (bands != nullptr && caption_json::array_begin(bands, e, &it)) {
        while (c->bands < kBandsMax) {
            const char *item = caption_json::array_next(&it);
            if (item == nullptr) {
                break;
            }
            Band &b = c->band[c->bands++];
            const tri in = read_tri(item, e, "in");
            b.in = in == tri::on;
            b.known = read_number(item, e, "hz", &b.hz);
            read_number(item, e, "db", &b.db);
            desk_read_text(item, e, "type", b.type, sizeof b.type);
            char width[8];
            desk_read_text(item, e, "width", width, sizeof width);
            b.octaves = octaves_of(width);
            char name[24], text[72], hz[16] = "--", db[16];
            if (b.known) {
                hz_words(b.hz, hz, sizeof hz);
            }
            db_words(b.db, db, sizeof db);
            snprintf(name, sizeof name, "Band %d", c->bands);
            snprintf(text, sizeof text, "%s, %s, %s, %s", hz, db, b.type[0] != '\0' ? b.type : "--", in_text(in));
            put(eq, name, text);
        }
    }

    Page &f = c->page[3];
    put(f, "High-pass", in_text(read_tri(hpf, e, "in")));
    put_number(f, "Frequency", hpf, e, "hz", unit::hz);
    put_text(f, "Slope", hpf, e, "slope");
    put(f, "Low-pass", in_text(read_tri(lpf, e, "in")));
    put_number(f, "Frequency", lpf, e, "hz", unit::hz);
    put_text(f, "Slope", lpf, e, "slope");
    put(f, "Delay", in_text(read_tri(delay, e, "in")));
    put_number(f, "Time", delay, e, "ms", unit::ms);

    Page &r = c->page[4];
    put_switch(r, "Main mix", level, e, "main", "Assigned", "Not assigned");
    double pan = 0;
    char text[24] = "Not known";
    if (read_number(level, e, "pan", &pan)) {
        c->has_pan = true;
        c->pan = static_cast<int>(lround(pan));
        snprintf(text, sizeof text, pan == 0 ? "Centre" : pan < 0 ? "Left %.0f" : "Right %.0f", fabs(pan));
    }
    put(r, "Pan", text);
    put_list(r, "Groups", json, e, "groups");
    caption_json::array_iter ids;
    const char *grps = caption_json::get(json, e, "grps");
    if (grps != nullptr && caption_json::array_begin(grps, e, &ids)) {
        c->has_grps = true;
        while (const char *item = caption_json::array_next(&ids)) {
            uint64_t g = 0;
            const char *v = caption_json::ws(item, e);
            if (v != nullptr && caption_json::read_uint(v, e, &g) && g >= 1 && g <= 32) {
                c->grps |= 1u << (g - 1);
            }
        }
    }
    put_list(r, "DCAs", json, e, "dcas", &c->dcas, &c->has_dcas);
    put_list(r, "Mute groups", json, e, "mute_groups", &c->mutes, &c->has_mutes);
    put_list(r, "FX sends", json, e, "fx");
    c->n = n;
    return true;
}

// ---- asking -------------------------------------------------------------------------------------------------------------

enum class Action : uint8_t { mute, level, send, name, colour, assign, gain, pad, phantom, scene, pan, pre, group };

inline bool needs_full(Action a)
{
    return a != Action::mute && a != Action::level && a != Action::send;
}

// The ones Relay wants confirmed, which the panel asks about first.
inline bool risky(Action a)
{
    return a == Action::phantom || a == Action::scene;
}

struct Job {
    Action action = Action::mute;
    char strip[kKeyBytes] = {};
    char to[kKeyBytes] = {};       // a send's mix, or what the strip is assigned to
    int input = 0;                 // a preamp's input
    bool on = false;
    int value = 0;                 // tenths of a dB, the scene, or a pan
    char text[kNameBytes] = {};    // a name or colour
    // What the panel was showing. A send's level can be unknown while its switch is not.
    tri was_on = tri::unknown;
    bool was_has_db = false;
    int was_db10 = 0;
    int was_pan = 0;
    double was_gain = 0;
};

inline void db_json(int db10, char *out, size_t cap)
{
    const int a = db10 < 0 ? -db10 : db10;
    snprintf(out, cap, "%s%d.%d", db10 < 0 ? "-" : "", a / 10, a % 10);
}

// A name as the panel's keyboard types it: nothing that needs escaping.
inline bool name_ok(const char *s)
{
    for (; *s != '\0'; ++s) {
        if (*s < ' ' || *s > '~' || *s == '"' || *s == '\\') {
            return false;
        }
    }
    return true;
}

// The members of a change, after "panel" and "key". 0 when it may not be asked for: an unknown value is never changed.
inline size_t job_json(const Job &j, char *out, size_t cap)
{
    const auto fits = [cap](int n) { return n > 0 && static_cast<size_t>(n) < cap ? static_cast<size_t>(n) : 0; };
    const char *on = j.on ? "true" : "false";
    const char *was = j.was_on == tri::on ? "true" : "false";
    char db[12], before[12] = "null";
    db_json(j.value, db, sizeof db);
    if (j.was_has_db) {
        db_json(j.was_db10, before, sizeof before);
    }
    const bool preamp = j.action == Action::gain || j.action == Action::pad || j.action == Action::phantom;
    if (preamp ? j.input < 1 || j.input > kInputsMax : j.action != Action::scene && strip_number(j.strip) == 0) {
        return 0;
    }
    if (preamp && j.action != Action::gain && j.was_on == tri::unknown) {
        return 0;
    }
    switch (j.action) {
    case Action::mute:
        return j.was_on == tri::unknown ? 0 : fits(snprintf(out, cap, R"(,"action":"mute","strip":"%s","value":%s,"was":%s)", j.strip, on, was));
    case Action::level:
        return !j.was_has_db || j.value < kOffDb10 || j.value > 100
                   ? 0 : fits(snprintf(out, cap, R"(,"action":"level","strip":"%s","value":%s,"was":%s)", j.strip, db, before));
    case Action::send: {
        if (strip_number(j.to) == 0 || j.was_on == tri::unknown || j.value < kOffDb10 || j.value > 100 || (j.on && j.value <= kOffDb10)) {
            return 0;
        }
        return fits(snprintf(out, cap, R"(,"action":"send","strip":"%s","to":"%s","on":%s,"db":%s,"was":{"on":%s,"db":%s})", j.strip, j.to, on, db, was, before));
    }
    case Action::name:
        return !name_ok(j.text) ? 0 : fits(snprintf(out, cap, R"(,"action":"name","strip":"%s","value":"%s")", j.strip, j.text));
    case Action::colour:
        return !name_ok(j.text) ? 0 : fits(snprintf(out, cap, R"(,"action":"colour","strip":"%s","value":"%s")", j.strip, j.text));
    case Action::assign:
    case Action::group:
    case Action::pre:
        return strip_number(j.to) == 0 || j.was_on == tri::unknown
                   ? 0 : fits(snprintf(out, cap, R"(,"action":"%s","strip":"%s","value":{"to":"%s","on":%s},"was":%s)",
                                       j.action == Action::group ? "group" : j.action == Action::pre ? "pre" : "assign", j.strip, j.to, on, was));
    case Action::pan:
        return j.value < -37 || j.value > 37
                   ? 0 : fits(snprintf(out, cap, R"(,"action":"pan","strip":"%s","value":%d,"was":%d)", j.strip, j.value, j.was_pan));
    case Action::gain:
        return !j.was_has_db || j.value < 50 || j.value > 600
                   ? 0 : fits(snprintf(out, cap, R"(,"action":"preamp","n":%d,"value":{"gain":%s},"was":{"gain":%.2f})", j.input, db, j.was_gain));
    case Action::pad:
        return fits(snprintf(out, cap, R"(,"action":"preamp","n":%d,"value":{"pad":%s},"was":{"pad":%s})", j.input, on, was));
    case Action::phantom:
        return fits(snprintf(out, cap, R"(,"action":"preamp","n":%d,"value":{"phantom":%s},"was":{"phantom":%s},"confirm":true)", j.input, on, was));
    case Action::scene:
        return j.value < 1 || j.value > 9999 ? 0 : fits(snprintf(out, cap, R"(,"action":"scene","value":%d,"confirm":true)", j.value));
    }
    return 0;
}

// Whether the strip still is as it was when the finger went down. What the panel cannot see here Relay compares.
inline bool unmoved(const Job &j, const Desk &d)
{
    const Strip *s = find(d, j.strip);
    if (j.action == Action::mute) {
        return s != nullptr && s->mute != desk_mute::unknown && tri_of(s->mute == desk_mute::muted) == j.was_on;
    }
    if (j.action == Action::level) {
        return s != nullptr && s->has_db && s->db10 == j.was_db10;
    }
    return j.action == Action::scene || j.input != 0 || s != nullptr;
}

// The whole request. `members` starts with a comma, or is empty. 0 when anything is not what it should be.
inline size_t request(char *out, size_t cap, const char *host, uint16_t port, const char *what, const char *panel_id,
                      const char *key, const char *members, const char *version)
{
    if (!settings_panel_id_valid(panel_id) || !settings_panel_id_valid(key)) {
        return 0;
    }
    const int body = snprintf(nullptr, 0, R"({"panel":"%s","key":"%s"%s})", panel_id, key, members);
    const int n = snprintf(out, cap,
                           "POST /mixer/_panel/%s HTTP/1.1\r\nHost: %s:%u\r\nContent-Type: application/json\r\nContent-Length: %d\r\n"
                           "User-Agent: relay-display/%s\r\nConnection: close\r\n\r\n"
                           R"({"panel":"%s","key":"%s"%s})",
                           what, host, static_cast<unsigned>(port), body, version, panel_id, key, members);
    return body > 0 && n > 0 && static_cast<size_t>(n) < cap ? static_cast<size_t>(n) : 0;
}

// Relay's answer to `state`: what the panel is to it now. `unreachable` for an answer that is none.
inline Phase read_state(const char *json, size_t len, char *name, size_t cap)
{
    char word[12];
    if (!whole_object(json, len)) {
        return Phase::unreachable;
    }
    desk_read_text(json, json + len, "state", word, sizeof word);
    desk_read_text(json, json + len, "name", name, cap);
    return strcmp(word, "ok") == 0        ? Phase::ok
           : strcmp(word, "pair") == 0    ? Phase::pair
           : strcmp(word, "expired") == 0 ? Phase::expired
           : strcmp(word, "no_desk") == 0 ? Phase::no_desk
           : strcmp(word, "unpaired") == 0 ? Phase::revoked
                                           : Phase::unreachable;
}

// Where a dragged cap is, in tenths of a dB between -60 and +10.
inline int drag(int start, int dy, int travel)
{
    if (travel <= 0 || dy == 0) {
        return start;
    }
    const int db = (start < -600 ? -600 : start) - dy * 700 / travel;
    return db < -600 ? -600 : db > 100 ? 100 : db;
}

}  // namespace mixer
