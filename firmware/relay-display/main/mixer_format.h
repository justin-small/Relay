#pragma once

#include "desk_format.h"
#include "form.h"

// The setup network is the only place that can change this binding. The token
// goes to the pinned operator listener, never to the discovered viewer port.
namespace mixer {
constexpr int inputs = 128;
struct Config {
    char id[25] = {};
    char ref[17] = {};
    char token[50] = {};
    uint8_t pin[32] = {};
    uint16_t port = 0;
    uint8_t banks[3][kDeskTilesMax] = {};
};

inline int number(const char *&p, int limit)
{
    int n = 0;
    while (*p >= '0' && *p <= '9') {
        n = n * 10 + *p++ - '0';
        if (n > limit) return -1;
    }
    return n;
}

inline bool bank_parse(const char *p, uint8_t (&bank)[kDeskTilesMax])
{
    int count = 0;
    while (*p) {
        const int n = number(p, inputs);
        if (n < 1 || count == kDeskTilesMax) return false;
        for (int i = 0; i < count; ++i) {
            if (bank[i] == n) return false;
        }
        bank[count++] = n;
        if (*p && (*p++ != ',' || !*p)) return false;
    }
    return true;
}

inline bool alphanumeric(char ch)
{
    return (ch >= 'a' && ch <= 'z') || (ch >= 'A' && ch <= 'Z') || (ch >= '0' && ch <= '9');
}

inline bool configure(Config &out, const char *form)
{
    Config c;
    char value[112];
    if (form_get(form, "desk", c.id, sizeof c.id) < 1 || c.id[0] == '-' ||
        strspn(c.id, "abcdefghijklmnopqrstuvwxyz0123456789-") != strlen(c.id) ||
        form_get(form, "token", c.token, sizeof c.token) != 49 || strncmp(c.token, "relay_", 6) ||
        form_get(form, "port", value, sizeof value) < 1) return false;
    for (const char *ch = c.token + 6; *ch; ++ch) {
        if (!alphanumeric(*ch) && *ch != '-' && *ch != '_') return false;
    }
    const char *p = value;
    const int port = number(p, 65535);
    if (*p || port < 1) return false;
    c.port = port;
    if (form_get(form, "pin", value, sizeof value) != 64) return false;
    bool nonzero = false;
    for (int i = 0; i < 32; ++i) {
        const int a = form_hex_value(value[2*i]), b = form_hex_value(value[2*i+1]);
        if (a < 0 || b < 0) return false;
        c.pin[i] = a * 16 + b;
        nonzero |= c.pin[i] != 0;
    }
    if (!nonzero) return false;
    for (int i = 0; i < 3; ++i) {
        const char key[] = {static_cast<char>('a' + i), 0};
        if (form_get(form, key, value, sizeof value) < 0 || !bank_parse(value, c.banks[i])) return false;
    }
    // Same stable public page reference as relay_core::caps::page_ref.
    uint64_t hash = 0xcbf29ce484222325ULL;
    auto add = [&](unsigned char ch) { hash = (hash ^ ch) * 0x100000001b3ULL; };
    for (char ch : "audio_mixers") add(ch); // includes the separating NUL
    for (const char *s = c.id; *s; ++s) add(*s);
    snprintf(c.ref, sizeof c.ref, "%016llx", static_cast<unsigned long long>(hash));
    out = c;
    return true;
}

struct Wall {
    desk_state meta;
    desk_tile by_input[inputs + 1];
    uint8_t order[inputs];
    int count;
};

// Only the worker touches the scratch wall. Publish complete snapshots.
inline bool parse_wall(Wall &w, const char *json, size_t len)
{
    const char *e = json + len;
    const char *end = caption_json::skip_value(json, e);
    if (!end || caption_json::ws(end, e) != e) return false;
    char tag[16];
    desk_read_text(json, e, "view", tag, sizeof tag);
    if (strcmp(tag, "wall")) return false;
    auto &m = w.meta;
    m.known = m.wall = true;
    if (!caption_json::read_bool(caption_json::get(json, e, "connected"), e, &m.connected)) return false;
    desk_read_text(json, e, "name", m.name, sizeof m.name);
    desk_read_text(json, e, "scene", m.scene, sizeof m.scene);
    caption_json::array_iter it;
    if (!caption_json::array_begin(caption_json::get(json, e, "strips"), e, &it)) return false;
    for (auto &tile : w.by_input) tile = desk_tile();
    w.count = 0;
    while (auto item = caption_json::array_next(&it)) {
        uint64_t n = 0;
        if (!caption_json::read_uint(caption_json::get(item, e, "n"), e, &n) || !n) return false;
        if (n > inputs) continue;
        auto &t = w.by_input[n];
        if (*t.num || w.count == inputs) return false;
        w.order[w.count++] = n;
        snprintf(t.num, sizeof t.num, "%u", static_cast<unsigned>(n));
        desk_read_text(item, e, "name", t.name, sizeof t.name);
        desk_read_text(item, e, "colour", tag, sizeof tag);
        t.colour = desk_colour_hex(tag);
        t.mute = desk_mute_read(item, e);
        int64_t db = 0;
        auto v = caption_json::get(item, e, "db");
        if (v && clock_read_ds(v, e, &db) && db >= -1280 && db <= 200) {
            t.has_db = true;
            t.db10 = db;
        }
    }
    m.pages = (w.count + 15) / 16;
    return true;
}

inline void pick(const Wall &w, int page, const uint8_t *bank, desk_state &s)
{
    s = w.meta;
    s.page = page;
    s.count = 0;
    for (int i = 0; i < kDeskTilesMax; ++i) {
        const int slot = (page - 1) * kDeskTilesMax + i;
        const int n = bank ? bank[i] : slot >= 0 && slot < w.count ? w.order[slot] : 0;
        if (n && n <= inputs && *w.by_input[n].num) s.tiles[s.count++] = w.by_input[n];
    }
}

enum class Action { processing, level, mute };

inline bool command(char *out, size_t cap, Action action, int input, int value)
{
    if (input < 1 || input > inputs || action == Action::processing) return false;
    char arg[12];
    if (action == Action::level) {
        if (value < -600 || value > 100) return false;
        const int magnitude = value < 0 ? -value : value;
        snprintf(arg, sizeof arg, "%s%d.%d", value < 0 ? "-" : "", magnitude / 10, magnitude % 10);
    } else {
        if (value != 0 && value != 1) return false;
        snprintf(arg, sizeof arg, "%s", value ? "true" : "false");
    }
    const int n = snprintf(out, cap, R"({"action":"%s","strip":"in%d","value":%s})",
                           action == Action::mute ? "mute" : "level", input, arg);
    return n > 0 && static_cast<size_t>(n) < cap;
}

inline int drag(int start, int dy, int travel)
{
    if (travel <= 0 || !dy) return start;
    int db = (start < -600 ? -600 : start) - dy * 700 / travel;
    return db < -600 ? -600 : db > 100 ? 100 : db;
}

// Only show known numeric values, preserving the server's precision and units.
inline bool processing(const char *json, size_t len, int input, char *out, size_t cap)
{
    const char *e = json + len;
    const char *end = caption_json::skip_value(json, e);
    uint64_t n = 0;
    if (!end || caption_json::ws(end, e) != e ||
        !caption_json::read_uint(caption_json::get(json, e, "channel"), e, &n) || n != static_cast<unsigned>(input)) return false;
    auto get = [&](const char *obj, const char *key) { return obj ? caption_json::get(obj, e, key) : nullptr; };
    auto mode = [&](const char *obj) {
        bool on = false;
        return caption_json::read_bool(get(obj, "in"), e, &on) ? (on ? "IN" : "OUT") : "--";
    };
    size_t used = 0;
    auto append = [&](const char *fmt, auto... args) {
        if (used >= cap) return;
        int size = snprintf(out + used, cap - used, fmt, args...);
        if (size > 0) used += size;
    };
    auto field = [&](const char *obj, const char *key, const char *unit) {
        const char *p = get(obj, key);
        const char *q = p ? caption_json::skip_value(p, e) : nullptr;
        if (q && q > p && q - p <= 12 && (*p == '-' || (*p >= '0' && *p <= '9')))
            append("%.*s %s", static_cast<int>(q - p), p, unit);
        else append("%s", "--");
    };
    const char *hp = get(json,"hpf"), *gate = get(json,"gate"), *comp = get(json,"comp");
    const char *eq = get(json,"peq"), *delay = get(json,"delay");
    append("HPF %s  ", mode(hp)); field(hp,"hz","Hz");
    append("     Gate %s  ", mode(gate)); field(gate,"threshold","dB");
    append("     Comp %s  ", mode(comp)); field(comp,"threshold","dB");
    append("     Delay %s  ", mode(delay)); field(delay,"ms","ms");
    append("\nPEQ %s", mode(eq));
    caption_json::array_iter it;
    if (caption_json::array_begin(get(eq,"bands"), e, &it)) {
        for (int i = 0; i < 4; ++i) {
            const char *b = caption_json::array_next(&it);
            if (!b) break;
            append("     %d %s  ", i+1, mode(b)); field(b,"hz","Hz"); append("%s"," / "); field(b,"db","dB");
        }
    }
    return used < cap;
}
} // namespace mixer
