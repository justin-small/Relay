#pragma once

// The sound desk feeds (#569), read-only, on the 10.1" panel: a channel wall of one page of sixteen strips, and a
// micboard of who is on each mic. A pane on `kFeedWall` or `kFeedMics` reads
//
//   GET /stream?stream=desk&view=wall&desk=<ref>&page=<n>
//   GET /stream?stream=desk&view=mics
//
//   {"type":"desk","view":"wall","name":"FOH","connected":true,"scene":"Sunday","page":1,"pages":4,
//    "strips":[{"n":1,"name":"Pastor","colour":"red","db":-10.0,"muted":false}, ...]}
//   {"type":"desk","view":"mics","connected":true,"tiles":[{"n":"1","who":"Ann","role":"Vocals","muted":null}, ...]}
//
// sent when something changes (native/modules/audio_mixers). **A mute the desk has not said is unknown, never
// drawn as live or muted.** A wall feed's `feed_lang` is "<ref>:<page>".
//
// No LVGL or ESP-IDF here, so `test_native.cpp` checks it on a laptop.

#include <cstdint>
#include <cstdio>
#include <cstring>

#include "caption_format.h"
#include "clock_format.h"

constexpr int kDeskTilesMax = 16;
constexpr size_t kDeskRefLen = 16;
constexpr int kDeskOffersMax = 4;
constexpr int kDeskPagesMax = 8;

enum class desk_mute : uint8_t { unknown, live, muted };

struct desk_tile {
    char num[8] = {};
    char name[32] = {};
    char role[28] = {};
    uint32_t colour = 0;     // the desk's colour, 0 when it has none
    bool has_db = false;
    int16_t db10 = 0;        // tenths of a dB
    desk_mute mute = desk_mute::unknown;
};

struct desk_state {
    bool known = false;
    bool wall = false;
    bool gone = false;       // the desk the pane asked for is no longer set up
    bool connected = false;
    char name[44] = {};
    char scene[44] = {};
    int page = 1;
    int pages = 1;
    int count = 0;
    desk_tile tiles[kDeskTilesMax];
    uint32_t changes = 0;    // counts every message that changed anything
};

enum class desk_change : uint8_t { ignored, state, same, malformed };

inline void desk_clear(desk_state *s)
{
    *s = desk_state();
}

// "<16 hex>:<1..8>", the wall feed's choice.
inline bool desk_wall_pick_ok(const char *s)
{
    if (s == nullptr || strnlen(s, kDeskRefLen + 4) != kDeskRefLen + 2 || s[kDeskRefLen] != ':') {
        return false;
    }
    for (size_t i = 0; i < kDeskRefLen; ++i) {
        const char c = s[i];
        if (!((c >= '0' && c <= '9') || (c >= 'a' && c <= 'f'))) {
            return false;
        }
    }
    const char page = s[kDeskRefLen + 1];
    return page >= '1' && page <= '0' + kDeskPagesMax;
}

// The desk's colour word as a fill, or 0 for "off" and anything else.
inline uint32_t desk_colour_hex(const char *word)
{
    static const struct {
        const char *word;
        uint32_t hex;
    } kColours[] = {{"red", 0xD64545},    {"green", 0x3FA34D}, {"yellow", 0xD9B52F}, {"blue", 0x3D6FD6},
                    {"purple", 0x8E5BC2}, {"cyan", 0x2FB4C2},  {"white", 0xD0D0D0},  {"orange", 0xD9802F},
                    {"pink", 0xD65B9A}};
    for (const auto &c : kColours) {
        if (strcmp(word, c.word) == 0) {
            return c.hex;
        }
    }
    return 0;
}

// `obj[key]` folded to what the fonts draw; empty when it is not a string.
inline void desk_read_text(const char *obj, const char *e, const char *key, char *out, size_t cap)
{
    char raw[160] = {};
    size_t n = 0;
    out[0] = '\0';
    const char *v = caption_json::get(obj, e, key);
    if (v != nullptr && caption_json::read_string(v, e, raw, sizeof raw, &n)) {
        caption_fold(raw, strnlen(raw, sizeof raw), out, cap);
    }
}

inline desk_mute desk_mute_read(const char *obj, const char *e)
{
    bool b = false;
    const char *v = caption_json::get(obj, e, "muted");
    if (v == nullptr || !caption_json::read_bool(v, e, &b)) {
        return desk_mute::unknown;
    }
    return b ? desk_mute::muted : desk_mute::live;
}

inline bool desk_tile_same(const desk_tile &a, const desk_tile &b)
{
    return strcmp(a.num, b.num) == 0 && strcmp(a.name, b.name) == 0 && strcmp(a.role, b.role) == 0 &&
           a.colour == b.colour && a.has_db == b.has_db && a.db10 == b.db10 && a.mute == b.mute;
}

// Read one message into `*s`. `scratch` is a second state to read into (they are too big for a stream task's stack).
inline desk_change desk_apply(desk_state *s, desk_state *scratch, const char *json, size_t len)
{
    const char *e = json + len;
    const char *p = caption_json::ws(json, e);
    if (p == nullptr || p >= e || *p != '{' || caption_json::skip_value(p, e) == nullptr) {
        return desk_change::malformed;
    }
    char word[16];
    size_t n = 0;
    const char *t = caption_json::get(p, e, "type");
    if (t == nullptr || !caption_json::read_string(t, e, word, sizeof word, &n) || strcmp(word, "desk") != 0) {
        return desk_change::ignored;
    }
    desk_state &next = *scratch;
    next = desk_state();
    next.known = true;
    const char *v = caption_json::get(p, e, "view");
    next.wall = v != nullptr && caption_json::read_string(v, e, word, sizeof word, &n) && strcmp(word, "wall") == 0;
    bool b = false;
    v = caption_json::get(p, e, "gone");
    next.gone = v != nullptr && caption_json::read_bool(v, e, &b) && b;
    b = false;
    v = caption_json::get(p, e, "connected");
    next.connected = v != nullptr && caption_json::read_bool(v, e, &b) && b;
    desk_read_text(p, e, "name", next.name, sizeof next.name);
    desk_read_text(p, e, "scene", next.scene, sizeof next.scene);
    uint64_t u = 0;
    v = caption_json::get(p, e, "page");
    if (v != nullptr && caption_json::read_uint(v, e, &u) && u >= 1 && u <= kDeskPagesMax) {
        next.page = static_cast<int>(u);
    }
    v = caption_json::get(p, e, "pages");
    if (v != nullptr && caption_json::read_uint(v, e, &u) && u >= 1 && u <= kDeskPagesMax) {
        next.pages = static_cast<int>(u);
    }
    caption_json::array_iter it;
    const char *list = caption_json::get(p, e, next.wall ? "strips" : "tiles");
    if (list != nullptr && caption_json::array_begin(list, e, &it)) {
        while (next.count < kDeskTilesMax) {
            const char *item = caption_json::array_next(&it);
            if (item == nullptr) {
                break;
            }
            item = caption_json::ws(item, e);
            if (item == nullptr || item >= e || *item != '{') {
                continue;
            }
            desk_tile &tile = next.tiles[next.count++];
            if (next.wall) {
                v = caption_json::get(item, e, "n");
                if (v != nullptr && caption_json::read_uint(v, e, &u) && u <= 9999) {
                    snprintf(tile.num, sizeof tile.num, "%u", static_cast<unsigned>(u));
                }
                desk_read_text(item, e, "name", tile.name, sizeof tile.name);
                v = caption_json::get(item, e, "colour");
                if (v != nullptr && caption_json::read_string(v, e, word, sizeof word, &n)) {
                    tile.colour = desk_colour_hex(word);
                }
                int64_t db = 0;
                v = caption_json::get(item, e, "db");
                if (v != nullptr && clock_read_ds(v, e, &db)) {
                    tile.has_db = true;
                    tile.db10 = static_cast<int16_t>(db < -1280 ? -1280 : db > 200 ? 200 : db);
                }
            } else {
                desk_read_text(item, e, "n", tile.num, sizeof tile.num);
                desk_read_text(item, e, "who", tile.name, sizeof tile.name);
                desk_read_text(item, e, "role", tile.role, sizeof tile.role);
            }
            tile.mute = desk_mute_read(item, e);
        }
    }
    bool changed = !s->known || s->wall != next.wall || s->gone != next.gone || s->connected != next.connected ||
                   s->page != next.page || s->pages != next.pages || s->count != next.count ||
                   strcmp(s->name, next.name) != 0 || strcmp(s->scene, next.scene) != 0;
    for (int i = 0; !changed && i < next.count; ++i) {
        changed = !desk_tile_same(s->tiles[i], next.tiles[i]);
    }
    next.changes = s->changes + (changed ? 1 : 0);
    *s = next;
    return changed ? desk_change::state : desk_change::same;
}

// How far up a fader is drawn, 0 to 1000: -60 dB and below at the bottom, +10 at the top.
inline int desk_fader_permille(int db10)
{
    const int p = (db10 + 600) * 1000 / 700;
    return p < 0 ? 0 : p > 1000 ? 1000 : p;
}

// "-10.0", "+3.5", "-inf" at the desk's off, or "" when the desk has not said.
inline void desk_db_text(const desk_tile &t, char *out, size_t cap)
{
    if (!t.has_db) {
        out[0] = '\0';
    } else if (t.db10 <= -900) {
        snprintf(out, cap, "-inf");
    } else {
        const int a = t.db10 < 0 ? -t.db10 : t.db10;
        snprintf(out, cap, "%s%d.%d", t.db10 < 0 ? "-" : t.db10 > 0 ? "+" : "", a / 10, a % 10);
    }
}

// Columns for `count` tiles in a box `w` by `h`: a wall is eight wide (four when tall), a micboard up to eight.
inline int desk_columns(bool wall, int count, int w, int h)
{
    const int most = w >= h ? 8 : 4;
    return wall ? most : count < 1 ? 1 : count < most ? count : most;
}

// What the pane says in place of the tiles, or null when it has them.
inline const char *desk_idle_text(const desk_state &s, bool refused, bool relay_down)
{
    if (s.known && s.gone) {
        return "That sound desk is no longer set up.";
    }
    if (s.known) {
        return s.count > 0 ? nullptr : s.wall ? "The desk has no input channels" : "No mics are named or assigned";
    }
    if (refused) {
        return "Relay is not offering the sound desks.\nTurn Audio Mixers on in Relay admin.";
    }
    return relay_down ? "Relay is not running" : "Connecting to Relay";
}

// ---- the menu -----------------------------------------------------------------------------------------------------

struct desk_offers {
    int count = 0;
    struct {
        char ref[kDeskRefLen + 1] = {};
        char name[24] = {};
        uint8_t pages = 1;
    } desks[kDeskOffersMax];
};

// `targets`' `"desks": [{"ref","name","pages"}]`.
inline void desk_offers_parse(desk_offers *out, const char *json, size_t len)
{
    *out = desk_offers();
    const char *e = json + len;
    const char *list = caption_json::get(json, e, "desks");
    caption_json::array_iter it;
    if (list == nullptr || !caption_json::array_begin(list, e, &it)) {
        return;
    }
    while (out->count < kDeskOffersMax) {
        const char *item = caption_json::array_next(&it);
        if (item == nullptr) {
            break;
        }
        char ref[kDeskRefLen + 4] = {};
        size_t n = 0;
        const char *v = caption_json::get(item, e, "ref");
        if (v == nullptr || !caption_json::read_string(v, e, ref, sizeof ref - 1, &n) || strlen(ref) != kDeskRefLen) {
            continue;
        }
        char pick[kDeskRefLen + 4] = {};
        snprintf(pick, sizeof pick, "%.16s:1", ref);
        if (!desk_wall_pick_ok(pick)) {
            continue;
        }
        auto &d = out->desks[out->count++];
        memcpy(d.ref, ref, kDeskRefLen);
        desk_read_text(item, e, "name", d.name, sizeof d.name);
        uint64_t pages = 1;
        v = caption_json::get(item, e, "pages");
        if (v != nullptr && caption_json::read_uint(v, e, &pages) && pages >= 1) {
            d.pages = static_cast<uint8_t>(pages > kDeskPagesMax ? kDeskPagesMax : pages);
        }
    }
}
