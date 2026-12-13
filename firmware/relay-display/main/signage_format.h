// The Signage feed (#211): a signage screen's pictures, as `/stream?stream=signage&screen=<id>` sends them, and which
// one is up. No ESP-IDF calls, so `test_native.cpp` runs the same code.
//
//   {"type":"signage","state":"ok","name":"Lobby","port":8090,
//    "items":[{"img":"<64 hex>.png","fill":false,"s":10,"fade":true}],
//    "push":{"img":"<64 hex>.jpg","fill":false,"s":10,"once":true,"id":4}}
//
// The panel asks the signage port for `/signage/_/panel/<w>x<h>/<fit|fill>/<img>`, a JPEG of exactly that size.

#pragma once

#include <cstdint>
#include <cstdio>
#include <cstring>

#include "caption_format.h"

constexpr int kSignageItemsMax = 16;
constexpr size_t kSignageImgBytes = 72;   // 64 hex, a dot and an extension
constexpr uint32_t kSignageMaxSeconds = 86400;

struct signage_item {
    char img[kSignageImgBytes];
    bool fill;
    bool fade;
    uint32_t seconds;
};

enum class signage_status : uint8_t { ok, gone, board };

struct signage_state {
    bool known;   // a message has been read
    signage_status status;
    uint16_t port;
    int count;
    signage_item items[kSignageItemsMax];
    bool has_push;
    bool push_once;
    uint32_t push_id;
    signage_item push;
    uint32_t changes;   // moves when anything above does
};

inline void signage_clear(signage_state *s)
{
    memset(static_cast<void *>(s), 0, sizeof *s);
}

// A stored upload's name: it goes into a request path, so nothing else is let through.
inline bool signage_img_ok(const char *s)
{
    for (int i = 0; i < 64; ++i) {
        if (!((s[i] >= '0' && s[i] <= '9') || (s[i] >= 'a' && s[i] <= 'f'))) {
            return false;
        }
    }
    const char *ext = s + 64;
    return strcmp(ext, ".jpg") == 0 || strcmp(ext, ".png") == 0 || strcmp(ext, ".webp") == 0 || strcmp(ext, ".gif") == 0;
}

inline bool signage_read_item(const char *obj, const char *e, signage_item *out)
{
    size_t n = 0;
    const char *v = caption_json::get(obj, e, "img");
    if (v == nullptr || !caption_json::read_string(v, e, out->img, sizeof out->img, &n) || !signage_img_ok(out->img)) {
        memset(out->img, 0, sizeof out->img);
        return false;
    }
    v = caption_json::get(obj, e, "fill");
    out->fill = v != nullptr && e - v >= 4 && memcmp(v, "true", 4) == 0;
    v = caption_json::get(obj, e, "fade");
    out->fade = v != nullptr && e - v >= 4 && memcmp(v, "true", 4) == 0;
    uint64_t s = 0;
    v = caption_json::get(obj, e, "s");
    if (v == nullptr || !caption_json::read_uint(v, e, &s) || s == 0) {
        s = 10;
    }
    out->seconds = s > kSignageMaxSeconds ? kSignageMaxSeconds : static_cast<uint32_t>(s);
    return true;
}

// One event of the feed. True when it changed what there is to show.
inline bool signage_apply(signage_state *state, const char *json, size_t len)
{
    const char *e = json + len;
    char word[12] = {};
    size_t n = 0;
    const char *v = caption_json::get(json, e, "type");
    if (v == nullptr || !caption_json::read_string(v, e, word, sizeof word, &n) || strcmp(word, "signage") != 0) {
        return false;
    }
    signage_state next;
    signage_clear(&next);
    next.known = true;
    v = caption_json::get(json, e, "state");
    if (v != nullptr && caption_json::read_string(v, e, word, sizeof word, &n)) {
        next.status = strcmp(word, "gone") == 0    ? signage_status::gone
                      : strcmp(word, "board") == 0 ? signage_status::board
                                                   : signage_status::ok;
    }
    uint64_t number = 0;
    v = caption_json::get(json, e, "port");
    if (v != nullptr && caption_json::read_uint(v, e, &number) && number <= 65535) {
        next.port = static_cast<uint16_t>(number);
    }
    caption_json::array_iter it;
    v = caption_json::get(json, e, "items");
    if (v != nullptr && caption_json::array_begin(v, e, &it)) {
        while (next.count < kSignageItemsMax) {
            const char *item = caption_json::array_next(&it);
            if (item == nullptr) {
                break;
            }
            if (signage_read_item(item, e, &next.items[next.count])) {
                ++next.count;
            }
        }
    }
    const char *push = caption_json::get(json, e, "push");
    if (push != nullptr && signage_read_item(push, e, &next.push)) {
        next.has_push = true;
        v = caption_json::get(push, e, "once");
        next.push_once = v != nullptr && e - v >= 4 && memcmp(v, "true", 4) == 0;
        v = caption_json::get(push, e, "id");
        if (v != nullptr && caption_json::read_uint(v, e, &number)) {
            next.push_id = static_cast<uint32_t>(number);
        }
    }
    next.changes = state->changes;
    // Both were cleared byte for byte, padding too.
    if (memcmp(state, &next, sizeof next) == 0) {
        return false;
    }
    ++next.changes;
    memcpy(static_cast<void *>(state), &next, sizeof next);
    return true;
}

// Where a pane is in the playlist.
struct signage_play {
    int index = -1;
    uint32_t since_ms = 0;
    bool in_push = false;
    uint32_t push_id = 0;
    uint32_t done_id = 0;   // a "once" push already shown
    bool done = false;
};

// The picture that should be up at `now_ms`, or null when there is none. A push covers the playlist; a "once" push does
// so for its seconds and not again.
inline const signage_item *signage_pick(signage_play *p, const signage_state &s, uint32_t now_ms)
{
    if (s.has_push && !(s.push_once && p->done && p->done_id == s.push_id)) {
        if (!p->in_push || p->push_id != s.push_id) {
            p->in_push = true;
            p->push_id = s.push_id;
            p->since_ms = now_ms;
        }
        if (!s.push_once || now_ms - p->since_ms < s.push.seconds * 1000u) {
            return &s.push;
        }
        p->done = true;
        p->done_id = s.push_id;
    }
    if (p->in_push) {
        p->in_push = false;
        p->index = -1;
    }
    if (s.count <= 0) {
        return nullptr;
    }
    if (p->index < 0 || p->index >= s.count) {
        p->index = 0;
        p->since_ms = now_ms;
    } else if (s.count > 1 && now_ms - p->since_ms >= s.items[p->index].seconds * 1000u) {
        p->index = (p->index + 1) % s.count;
        p->since_ms = now_ms;
    }
    return &s.items[p->index];
}

// The request path of `item` at a pane's size, or 0 when it does not fit.
inline size_t signage_image_path(char *out, size_t cap, const signage_item &item, int w, int h)
{
    const int n = snprintf(out, cap, "/signage/_/panel/%dx%d/%s/%s", w, h, item.fill ? "fill" : "fit", item.img);
    return n > 0 && static_cast<size_t>(n) < cap ? static_cast<size_t>(n) : 0;
}

// What a pane with no picture says.
inline const char *signage_idle_text(const signage_state &s, bool refused, bool relay_down)
{
    if (relay_down) {
        return "Relay is not running";
    }
    if (refused) {
        return "Signage is off in Relay";
    }
    if (!s.known) {
        return "Waiting for Relay";
    }
    if (s.status == signage_status::gone) {
        return "This screen is no longer in Relay";
    }
    if (s.status == signage_status::board) {
        return "This screen is showing a board";
    }
    return s.count == 0 && !s.has_push ? "Nothing to show on this screen" : "";
}
