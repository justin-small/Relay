#pragma once

// The Buttons feed (#223): the operator's own buttons, which a pane on `kFeedButtons` draws and presses.
//
//   GET /stream?stream=buttons
//
//   {"type":"buttons","buttons":[{"id":"b1","label":"House lights","colour":"green"},..]}
//
// Each message is the whole list (native/relay-server/src/web/buttons.rs). A press is
//
//   POST /api/panels/<panel id>/buttons/<button id>   {"key":"<the panel's button key>"}
//
// A pick with a page (#380) asks for `&page=<16 hex>`, whose message also has "title", "more" (buttons that did not
// fit) and each button's "on" where it is known, and presses `/api/panels/<panel id>/pages/<page>/<button id>`.
// Either way a press is answered with {"ok":true} or {"ok":false,"error":"<code>"}. The key is the `button_key` of the panel's `service`
// object, given only while the operator lets this panel press.
//
// No LVGL or ESP-IDF here, so `test_native.cpp` checks it on a laptop.

#include <cstdint>
#include <cstdio>
#include <cstring>

#include "caption_format.h"

constexpr int kSurfaceButtonsMax = 24;
constexpr size_t kSurfaceIdBytes = 17;
constexpr size_t kSurfaceLabelBytes = 52;

enum class surface_colour : uint8_t { plain, green, amber, red, blue };

struct surface_button {
    char id[kSurfaceIdBytes] = {};
    char label[kSurfaceLabelBytes] = {};
    surface_colour colour = surface_colour::plain;
    bool on = false;   // what it turns on is on now; false also where Relay does not know
};

struct surface_state {
    bool known = false;
    int count = 0;
    char title[kSurfaceLabelBytes] = {};   // the page's name; empty for the operator's own buttons
    int more = 0;                          // buttons on the page that were not sent
    surface_button items[kSurfaceButtonsMax];
    uint32_t changes = 0;   // counts every message that changed the buttons
};

enum class surface_change : uint8_t { ignored, state, same, malformed };

inline void surface_clear(surface_state *s)
{
    *s = surface_state();
}

// Lower-case letters and digits: it goes into the request's path.
inline bool surface_id_ok(const char *id)
{
    size_t n = 0;
    for (; id[n] != '\0'; ++n) {
        const char c = id[n];
        if (n >= kSurfaceIdBytes - 1 || !((c >= 'a' && c <= 'z') || (c >= '0' && c <= '9'))) {
            return false;
        }
    }
    return n > 0;
}

inline surface_colour surface_colour_of(const char *word)
{
    return strcmp(word, "green") == 0   ? surface_colour::green
           : strcmp(word, "amber") == 0 ? surface_colour::amber
           : strcmp(word, "red") == 0   ? surface_colour::red
           : strcmp(word, "blue") == 0  ? surface_colour::blue
                                        : surface_colour::plain;
}

// Read one message into `*s`. The list is built in place: it is too big for a task's stack to hold two.
inline surface_change surface_apply(surface_state *s, const char *json, size_t len)
{
    const char *e = json + len;
    const char *p = caption_json::ws(json, e);
    if (p == nullptr || p >= e || *p != '{' || caption_json::skip_value(p, e) == nullptr) {
        return surface_change::malformed;
    }
    char word[16];
    size_t n = 0;
    const char *t = caption_json::get(p, e, "type");
    if (t == nullptr || !caption_json::read_string(t, e, word, sizeof word, &n) || strcmp(word, "buttons") != 0) {
        return surface_change::ignored;
    }
    caption_json::array_iter it;
    const char *arr = caption_json::get(p, e, "buttons");
    if (arr == nullptr || !caption_json::array_begin(arr, e, &it)) {
        return surface_change::malformed;
    }
    bool changed = !s->known;
    int count = 0;
    while (count < kSurfaceButtonsMax) {
        const char *item = caption_json::array_next(&it);
        if (item == nullptr) {
            break;
        }
        surface_button b;
        const char *v = caption_json::get(item, e, "id");
        char id[32] = {};
        if (v == nullptr || !caption_json::read_string(v, e, id, sizeof id, &n) || !surface_id_ok(id)) {
            continue;
        }
        memcpy(b.id, id, strlen(id) + 1);
        char raw[128] = {};
        v = caption_json::get(item, e, "label");
        if (v != nullptr && caption_json::read_string(v, e, raw, sizeof raw, &n)) {
            caption_fold(raw, strnlen(raw, sizeof raw), b.label, sizeof b.label);
        }
        if (b.label[0] == '\0') {
            snprintf(b.label, sizeof b.label, "Button %d", count + 1);
        }
        v = caption_json::get(item, e, "colour");
        char colour[8] = {};
        if (v != nullptr && caption_json::read_string(v, e, colour, sizeof colour, &n)) {
            b.colour = surface_colour_of(colour);
        }
        v = caption_json::get(item, e, "on");
        bool on = false;
        b.on = v != nullptr && caption_json::read_bool(v, e, &on) && on;
        surface_button &old = s->items[count];
        if (count >= s->count || strcmp(old.id, b.id) != 0 || strcmp(old.label, b.label) != 0 ||
            old.colour != b.colour || old.on != b.on) {
            old = b;
            changed = true;
        }
        ++count;
    }
    changed = changed || count != s->count;
    char title[kSurfaceLabelBytes] = {};
    char raw_title[128] = {};
    const char *v = caption_json::get(p, e, "title");
    if (v != nullptr && caption_json::read_string(v, e, raw_title, sizeof raw_title, &n)) {
        caption_fold(raw_title, strnlen(raw_title, sizeof raw_title), title, sizeof title);
    }
    uint64_t more = 0;
    v = caption_json::get(p, e, "more");
    if (v == nullptr || !caption_json::read_uint(v, e, &more) || more > 999) {
        more = 0;
    }
    changed = changed || strcmp(title, s->title) != 0 || static_cast<int>(more) != s->more;
    memcpy(s->title, title, sizeof s->title);
    s->more = static_cast<int>(more);
    s->count = count;
    s->known = true;
    if (changed) {
        ++s->changes;
    }
    return changed ? surface_change::state : surface_change::same;
}

// 32 lower-case hex digits: a panel id, and its button key.
inline bool surface_hex32(const char *s)
{
    size_t n = 0;
    for (; s[n] != '\0'; ++n) {
        if (n >= 32 || !((s[n] >= '0' && s[n] <= '9') || (s[n] >= 'a' && s[n] <= 'f'))) {
            return false;
        }
    }
    return n == 32;
}

// The press, or 0 for an id, key or page that is not one, or a buffer too small. `page` is empty or null for the
// operator's own buttons.
inline size_t surface_press_request(char *out, size_t cap, const char *host, uint16_t port, const char *panel_id,
                                    const char *button, const char *key, const char *version,
                                    const char *page = nullptr)
{
    if (!surface_id_ok(button) || !surface_hex32(panel_id) || !surface_hex32(key)) {
        return 0;
    }
    const bool paged = page != nullptr && page[0] != '\0';
    if (paged && !feed_page_ok(page)) {
        return 0;
    }
    char where[40];
    snprintf(where, sizeof where, paged ? "pages/%s" : "buttons", page);
    char body[48];
    const int blen = snprintf(body, sizeof body, "{\"key\":\"%s\"}", key);
    const int n = snprintf(out, cap,
                           "POST /api/panels/%s/%s/%s HTTP/1.1\r\n"
                           "Host: %s:%u\r\n"
                           "Content-Type: application/json\r\n"
                           "Content-Length: %d\r\n"
                           "User-Agent: relay-display/%s\r\n"
                           "Connection: close\r\n"
                           "\r\n"
                           "%s",
                           panel_id, where, button, host,static_cast<unsigned>(port), blen, version, body);
    return n > 0 && static_cast<size_t>(n) < cap ? static_cast<size_t>(n) : 0;
}

enum class surface_result : uint8_t { none, sending, done, unreachable, not_allowed, too_fast, gone, no_answer, refused };

// From Relay's status (0: no answer) and its body.
inline surface_result surface_result_from(int status, const char *body, size_t len)
{
    if (status == 200) {
        return surface_result::done;
    }
    if (status == 0) {
        return surface_result::unreachable;
    }
    if (status == 403) {
        return surface_result::not_allowed;
    }
    if (status == 429) {
        return surface_result::too_fast;
    }
    if (status == 404) {
        return surface_result::gone;
    }
    char code[16] = {};
    size_t n = 0;
    const char *v = caption_json::get(body, body + len, "error");
    if (v != nullptr && caption_json::read_string(v, body + len, code, sizeof code, &n) &&
        strcmp(code, "unreachable") == 0) {
        return surface_result::no_answer;
    }
    return surface_result::refused;
}

inline const char *surface_result_words(surface_result r)
{
    switch (r) {
    case surface_result::none: return "";
    case surface_result::sending: return "Sending";
    case surface_result::done: return "Done";
    case surface_result::unreachable: return "Relay did not answer";
    case surface_result::not_allowed: return "This panel may not press buttons";
    case surface_result::too_fast: return "Too fast";
    case surface_result::gone: return "That button is gone";
    case surface_result::no_answer: return "Nothing answered the button";
    case surface_result::refused: return "The button failed";
    }
    return "";
}

// What the pane says instead of buttons, or null while it has some to show.
inline const char *surface_idle_text(const surface_state &s, bool refused, bool relay_down)
{
    if (refused) {
        return "Relay is not offering buttons.\nUpdate Relay.";
    }
    if (!s.known) {
        return relay_down ? "Relay is not running" : "Connecting to Relay";
    }
    return s.count == 0 ? "No buttons are set up in Relay" : nullptr;
}

// How many columns `count` buttons are drawn in, in a pane `w` x `h`.
inline int surface_columns(int count, int w, int h)
{
    const int wide = count <= 1 ? 1 : count <= 4 ? 2 : count <= 9 ? 3 : count <= 16 ? 4 : 6;
    if (w >= h) {
        return wide;
    }
    return count <= 3 ? 1 : count <= 8 ? 2 : count <= 18 ? 3 : 4;
}
