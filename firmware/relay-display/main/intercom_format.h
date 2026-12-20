#pragma once

// What the panel and Relay's intercom say to each other over `/intercom/ws`. No ESP-IDF calls: `test_native.cpp`
// checks it on a computer.

#include <cstddef>
#include <cstdint>
#include <cstdio>
#include <cstring>

#include "caption_format.h"

constexpr int kIntercomChannels = 8;
constexpr size_t kIntercomNameBytes = 48;

struct intercom_channel {
    uint32_t id = 0;
    char name[kIntercomNameBytes] = {};
    bool can_talk = false;
    bool can_listen = false;
};

struct intercom_channels {
    int count = 0;
    intercom_channel items[kIntercomChannels] = {};
};

// The `"type"` of a message, "" when it has none that fits.
inline void intercom_type(const char *json, size_t len, char *out, size_t cap)
{
    const char *e = json + len;
    size_t n = 0;
    const char *v = caption_json::get(json, e, "type");
    if (v == nullptr || !caption_json::read_string(v, e, out, cap, &n)) {
        out[0] = '\0';
    }
}

// The channels of a `welcome` or `config` message.
inline void intercom_channels_parse(const char *json, size_t len, intercom_channels *out)
{
    *out = intercom_channels();
    const char *e = json + len;
    caption_json::array_iter it;
    const char *arr = caption_json::get(json, e, "channels");
    if (arr == nullptr || !caption_json::array_begin(arr, e, &it)) {
        return;
    }
    while (out->count < kIntercomChannels) {
        const char *item = caption_json::array_next(&it);
        if (item == nullptr) {
            break;
        }
        uint64_t id = 0;
        const char *v = caption_json::get(item, e, "id");
        if (v == nullptr || !caption_json::read_uint(v, e, &id) || id == 0 || id > 999999999) {
            continue;
        }
        intercom_channel &c = out->items[out->count++];
        c.id = static_cast<uint32_t>(id);
        char name[96] = {};
        size_t n = 0;
        v = caption_json::get(item, e, "name");
        if (v != nullptr && caption_json::read_string(v, e, name, sizeof name, &n)) {
            caption_fold(name, strnlen(name, sizeof name), c.name, sizeof c.name);
        }
        v = caption_json::get(item, e, "can_talk");
        c.can_talk = v != nullptr && e - v >= 4 && memcmp(v, "true", 4) == 0;
        v = caption_json::get(item, e, "can_listen");
        c.can_listen = v != nullptr && e - v >= 4 && memcmp(v, "true", 4) == 0;
    }
}

// The channel to sit in: the one chosen before, else the first that may talk, else the first. -1 with none.
inline int intercom_pick(const intercom_channels &c, uint32_t chosen)
{
    for (int i = 0; i < c.count; ++i) {
        if (c.items[i].id == chosen) {
            return i;
        }
    }
    for (int i = 0; i < c.count; ++i) {
        if (c.items[i].can_talk) {
            return i;
        }
    }
    return c.count > 0 ? 0 : -1;
}
