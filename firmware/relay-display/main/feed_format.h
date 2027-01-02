#pragma once

// What a person at the panel can choose to show, and what the panel does about a choice, with no LVGL or
// ESP-IDF in it, so `test_native.cpp` checks it on a laptop. `feeds.cpp` keeps the choice and drives the
// caption client; `caption_view.cpp` draws the menu and the panes.
//
// The pieces:
//  * the **options**: Transcription plus the live translations, read from Relay's `targets` message, and only
//    those the panel can draw (the caption font is Latin, so a language whose `script` is not "latin" is never
//    offered);
//  * a **pick**: one pane's choice, as saved in NVS;
//  * the **resolved** feed: what a pane shows now, which is its pick unless the pick is a language that is not
//    live, and then it is the transcription until the language returns;
//  * the **panes**: where the one or two of them sit on the glass.

#include <cstddef>
#include <cstdint>
#include <cstring>
#include <initializer_list>

#include "caption_format.h"
#include "caption_view_format.h"
#include "desk_format.h"
#include "pp_format.h"
#include "service_format.h"
#include "settings_format.h"
#include "talk_format.h"

constexpr size_t kFeedLangBytes = sizeof(relay_settings_t::feed_lang);
// The 10.1" panel offers desk pages, button pages, cameras and screens as well, which is past 24 in an ordinary room;
// what does not fit is dropped from the end, the Alert buttons first.
constexpr int kFeedOptionsMax = kFeedPanes > 2 ? 64 : 24;

// A save of the choice that failed is tried again, this long after it.
constexpr uint32_t kFeedSaveRetryMs = 5000;

inline bool feed_save_due(bool dirty, bool failed, uint32_t ms_since_failure)
{
    return dirty && (!failed || ms_since_failure >= kFeedSaveRetryMs);
}
constexpr size_t kFeedLabelBytes = 32;

// ---------------------------------------------------------------------------
// A pick
// ---------------------------------------------------------------------------

// One pane's choice: kFeedNone, kFeedTranscription, kFeedTranslation with the language as Relay names it,
// kFeedService with the Planning Center service type id in `lang`, or kFeedAlert (the alert buttons, #121).
struct feed_pick {
    uint8_t stream = kFeedNone;
    char lang[kFeedLangBytes] = {};
};

inline feed_pick feed_pick_make(uint8_t stream, const char *lang)
{
    feed_pick p;
    if (stream > kFeedLast) {
        return p;
    }
    p.stream = stream;
    if ((stream == kFeedTranslation || stream == kFeedService || (stream == kFeedButtons && feed_page_ok(lang)) ||
         (stream == kFeedTally && feed_camera_ok(lang)) || (stream == kFeedSignage && feed_screen_ok(lang)) ||
         (stream == kFeedVideo && feed_camera_ok(lang)) ||
         (stream == kFeedWall && desk_wall_pick_ok(lang)) ||
         (stream == kFeedTalk && talk_lane_ok(lang) && strlen(lang) < sizeof p.lang)) &&
        lang != nullptr) {
        settings_set_text(p.lang, sizeof p.lang, lang);
    }
    // A tally with no camera, signage with no screen or a wall with no desk is no feed: there is nothing to ask Relay for.
    if ((stream == kFeedTally || stream == kFeedSignage || stream == kFeedVideo ||stream == kFeedWall || stream == kFeedTalk) && p.lang[0] == '\0') {
        p.stream = kFeedNone;
    }
    return p;
}

inline bool feed_pick_same(const feed_pick &a, const feed_pick &b)
{
    return a.stream == b.stream && strcmp(a.lang, b.lang) == 0;
}

// ---------------------------------------------------------------------------
// The options
// ---------------------------------------------------------------------------

struct feed_option {
    feed_pick pick;
    char label[kFeedLabelBytes] = {};
};

struct feed_options {
    // False until a `targets` message has been read. Until then nothing can be said about what is live.
    bool known = false;
    int count = 0;
    feed_option items[kFeedOptionsMax];

    bool has(const feed_pick &p) const
    {
        for (int i = 0; i < count; ++i) {
            if (feed_pick_same(items[i].pick, p)) {
                return true;
            }
        }
        return false;
    }

    // The first translation that is not `not_this`, or null.
    const feed_option *first_translation_but(const feed_pick &not_this) const
    {
        for (int i = 0; i < count; ++i) {
            if (items[i].pick.stream == kFeedTranslation && !feed_pick_same(items[i].pick, not_this)) {
                return &items[i];
            }
        }
        return nullptr;
    }
};

// **Only a Latin script is offered.** The panel carries one small Latin font, so a language Relay marks
// "cyrillic", "han" and so on would draw as boxes. A missing `script` is not offered either: what the panel
// cannot be sure of it does not show.
inline bool feed_script_drawable(const char *script)
{
    return script != nullptr && strcmp(script, "latin") == 0;
}

// Read a `targets` message (`{"type":"targets","source":{..,"script":..},"live":[{"target":..,"label":..,
// "script":..},..],..}`) into the options: Transcription first when the source language can be drawn, then the
// live translations that can be, in Relay's order (it sorts them by label), at most `kFeedOptionsMax`.
// False when it is not JSON the client reads, and `*out` is then untouched.
inline bool feed_options_parse(const char *json, size_t len, feed_options *out)
{
    const char *e = json + len;
    const char *p = caption_json::ws(json, e);
    if (p == nullptr || p >= e || *p != '{' || caption_json::skip_value(p, e) == nullptr) {
        return false;
    }
    feed_options o;
    o.known = true;

    char script[24] = {};
    const char *source = caption_json::get(p, e, "source");
    if (source != nullptr) {
        const char *sv = caption_json::get(source, e, "script");
        if (sv != nullptr) {
            caption_json::read_string(sv, e, script, sizeof script, nullptr);
        }
    }
    if (feed_script_drawable(script)) {
        feed_option &t = o.items[o.count++];
        t.pick = feed_pick_make(kFeedTranscription, "");
        settings_set_text(t.label, sizeof t.label, "Transcription");
    }

    caption_json::array_iter it;
    const char *live = caption_json::get(p, e, "live");
    if (live != nullptr && caption_json::array_begin(live, e, &it)) {
        while (o.count < kFeedOptionsMax) {
            const char *item = caption_json::array_next(&it);
            if (item == nullptr) {
                break;
            }
            char target[kFeedLangBytes + 8] = {};
            char label[kFeedLabelBytes + 8] = {};
            char item_script[24] = {};
            size_t target_len = 0;
            const char *tv = caption_json::get(item, e, "target");
            if (tv == nullptr || !caption_json::read_string(tv, e, target, sizeof target, &target_len) ||
                target_len == 0 || target_len >= kFeedLangBytes) {
                continue;
            }
            const char *sv = caption_json::get(item, e, "script");
            if (sv != nullptr) {
                caption_json::read_string(sv, e, item_script, sizeof item_script, nullptr);
            }
            if (!feed_script_drawable(item_script)) {
                continue;
            }
            const char *lv = caption_json::get(item, e, "label");
            if (lv != nullptr) {
                caption_json::read_string(lv, e, label, sizeof label, nullptr);
            }
            feed_option &t = o.items[o.count++];
            t.pick = feed_pick_make(kFeedTranslation, target);
            settings_set_text(t.label, sizeof t.label, label[0] != '\0' ? label : target);
        }
    }
    *out = o;
    return true;
}

// The menu with the Planning Center service added: Relay's `service` offers, as the panel's service mode allows.
// Off offers none; a service type the operator set offers only that one. One offer reads "Service"; several read
// "Service: <name>". They come after the captions.
inline feed_options feed_options_with_service(const feed_options &base, const service_offers &offers,
                                              const panel_service &mode)
{
    feed_options out = base;
    if (mode.mode == service_mode::off) {
        return out;
    }
    int shown = 0;
    for (int i = 0; i < offers.count; ++i) {
        if (mode.type[0] == '\0' || strcmp(mode.type, offers.items[i].type) == 0) {
            ++shown;
        }
    }
    for (int i = 0; i < offers.count && out.count < kFeedOptionsMax; ++i) {
        const service_offer &o = offers.items[i];
        if (mode.type[0] != '\0' && strcmp(mode.type, o.type) != 0) {
            continue;
        }
        feed_option &t = out.items[out.count++];
        t.pick = feed_pick_make(kFeedService, o.type);
        char ascii[kFeedLabelBytes] = {};
        service_ascii(o.label, ascii, sizeof ascii);
        if (shown == 1) {
            settings_set_text(t.label, sizeof t.label, "Service");
        } else {
            char label[kFeedLabelBytes + 16];
            snprintf(label, sizeof label, "Service: %s", ascii);
            settings_set_text(t.label, sizeof t.label, label);
        }
    }
    return out;
}

// The menu with ProPresenter's lyrics and timers (#138), as Relay's `targets` offers them. Not offered, and a panel
// already on one keeps showing it: its pane says what is wrong (see feed_resolve).
//
// **A feed_options is about 1.5 KB, and the feeds task has 6 KB of stack**: each of these has an in-place form
// (`feed_options_add_*`) so the task's step can build the menu in a static, not in a chain of temporaries. Nesting
// the by-value forms overflowed that stack once the third was added (found by the emulator suite).
inline void feed_options_add_propresenter(feed_options *out, const pp_offers &offers)
{
    if (offers.lyrics && out->count < kFeedOptionsMax) {
        feed_option &t = out->items[out->count++];
        t.pick = feed_pick_make(kFeedLyrics, "");
        settings_set_text(t.label, sizeof t.label, "Lyrics");
    }
    if (offers.timers && out->count < kFeedOptionsMax) {
        feed_option &t = out->items[out->count++];
        t.pick = feed_pick_make(kFeedTimers, "");
        settings_set_text(t.label, sizeof t.label, "Timers");
    }
}

inline feed_options feed_options_with_propresenter(const feed_options &base, const pp_offers &offers)
{
    feed_options out = base;
    feed_options_add_propresenter(&out, offers);
    return out;
}

// The status view (#224), offered while Relay's `targets` says `"status": true` (an older Relay has no status feed).
inline bool status_offered_parse(const char *json, size_t len)
{
    const char *e = json + len;
    bool b = false;
    const char *v = caption_json::get(json, e, "status");
    return v != nullptr && caption_json::read_bool(v, e, &b) && b;
}

inline void feed_options_add_status(feed_options *out, bool offered)
{
    if (offered && out->count < kFeedOptionsMax) {
        feed_option &t = out->items[out->count++];
        t.pick = feed_pick_make(kFeedStatus, "");
        settings_set_text(t.label, sizeof t.label, "Status");
    }
}

// The clock view (#222), offered while Relay's `targets` says `"clock": true` (an older Relay has no clock feed).
inline bool clock_offered_parse(const char *json, size_t len)
{
    const char *e = json + len;
    bool b = false;
    const char *v = caption_json::get(json, e, "clock");
    return v != nullptr && caption_json::read_bool(v, e, &b) && b;
}

inline void feed_options_add_clock(feed_options *out, bool offered)
{
    if (offered && out->count < kFeedOptionsMax) {
        feed_option &t = out->items[out->count++];
        t.pick = feed_pick_make(kFeedClock, "");
        settings_set_text(t.label, sizeof t.label, "Clock");
    }
}

// The stage timer (#930), offered while Relay's `targets` says `"stage": true`: the module is on.
inline bool stage_offered_parse(const char *json, size_t len)
{
    const char *e = json + len;
    bool b = false;
    const char *v = caption_json::get(json, e, "stage");
    return v != nullptr && caption_json::read_bool(v, e, &b) && b;
}

inline void feed_options_add_stage(feed_options *out, bool offered)
{
    if (offered && out->count < kFeedOptionsMax) {
        feed_option &t = out->items[out->count++];
        t.pick = feed_pick_make(kFeedStage, "");
        settings_set_text(t.label, sizeof t.label, "Stage timer");
    }
}

// The sound view (#149): the meters ride on the status feed, so it is offered wherever that is. With no meter on, the
// pane says so.
inline void feed_options_add_sound(feed_options *out, bool offered)
{
    if (offered && out->count < kFeedOptionsMax) {
        feed_option &t = out->items[out->count++];
        t.pick = feed_pick_make(kFeedSound, "");
        settings_set_text(t.label, sizeof t.label, "Sound");
    }
}

// The sound desk views (#569): the micboard, then each desk's channel wall, a page of sixteen strips at a time.
inline void feed_options_add_desks(feed_options *out, const desk_offers &offers)
{
    if (offers.count > 0 && out->count < kFeedOptionsMax) {
        feed_option &t = out->items[out->count++];
        t.pick = feed_pick_make(kFeedMics, "");
        settings_set_text(t.label, sizeof t.label, "Micboard");
    }
    for (int i = 0; i < offers.count; ++i) {
        const auto &d = offers.desks[i];
        for (int page = 1; page <= d.pages && out->count < kFeedOptionsMax; ++page) {
            char pick[kDeskRefLen + 4] = {};
            char label[kFeedLabelBytes] = {};
            snprintf(pick, sizeof pick, "%.16s:%d", d.ref, page > kDeskPagesMax ? kDeskPagesMax : page);
            snprintf(label, sizeof label, "%.20s wall %d", d.name, page > kDeskPagesMax ? kDeskPagesMax : page);
            feed_option &t = out->items[out->count++];
            t.pick = feed_pick_make(kFeedWall, pick);
            settings_set_text(t.label, sizeof t.label, label);
        }
    }
}

// Push to talk (#827): `"talk":[{"lane":"<id>","name":".."}]`, one choice a lane.
inline void feed_options_add_talk(feed_options *out, const char *json, size_t len)
{
    const char *e = json + len;
    caption_json::array_iter it;
    const char *arr = caption_json::get(json, e, "talk");
    if (arr == nullptr || !caption_json::array_begin(arr, e, &it)) {
        return;
    }
    for (int i = 0; i < kTalkLanesMax && out->count < kFeedOptionsMax; ++i) {
        const char *item = caption_json::array_next(&it);
        if (item == nullptr) {
            break;
        }
        char lane[kTalkLaneBytes + 1] = {};
        char name[96] = {};
        size_t n = 0;
        const char *v = caption_json::get(item, e, "lane");
        if (v == nullptr || !caption_json::read_string(v, e, lane, sizeof lane, &n)) {
            continue;
        }
        const feed_pick pick = feed_pick_make(kFeedTalk, lane);
        if (pick.stream != kFeedTalk) {
            continue;
        }
        v = caption_json::get(item, e, "name");
        if (v != nullptr) {
            caption_json::read_string(v, e, name, sizeof name, &n);
        }
        char folded[kFeedLabelBytes] = {};
        caption_fold(name, strnlen(name, sizeof name), folded, sizeof folded);
        char label[kFeedLabelBytes + 8] = {};
        snprintf(label, sizeof label, "Talk: %.24s", folded);
        feed_option &t = out->items[out->count++];
        t.pick = pick;
        settings_set_text(t.label, sizeof t.label, label);
    }
}

// The operator's buttons (#223), offered while Relay's `targets` says `"buttons": true`: the module is on and has a
// button to offer.
inline bool buttons_offered_parse(const char *json, size_t len)
{
    const char *e = json + len;
    bool b = false;
    const char *v = caption_json::get(json, e, "buttons");
    return v != nullptr && caption_json::read_bool(v, e, &b) && b;
}

inline void feed_options_add_buttons(feed_options *out, bool offered)
{
    if (offered && out->count < kFeedOptionsMax) {
        feed_option &t = out->items[out->count++];
        t.pick = feed_pick_make(kFeedButtons, "");
        settings_set_text(t.label, sizeof t.label, "Buttons");
    }
}

// Pages of buttons (#380), cameras' tallies (#246) and parent paging (#313), as Relay's `targets` offers them:
//
//   "button_pages":[{"page":"<16 hex>","name":".."}], "tally":[{"n":1,"name":".."}], "paging":{"port":8443}
constexpr int kFeedPagesMax = 8;
constexpr int kFeedCamerasMax = 12;
constexpr int kFeedScreensMax = 8;

struct room_offers {
    int page_count = 0;
    struct {
        char page[17];
        char name[kFeedLabelBytes];
    } pages[kFeedPagesMax] = {};
    int camera_count = 0;
    struct {
        char number[4];
        char name[kFeedLabelBytes];
    } cameras[kFeedCamerasMax] = {};
    uint16_t paging_port = 0;   // Relay's HTTPS port for paging; 0 while paging is not offered
    uint16_t intercom_port = 0; // the same port for the intercom; 0 while the intercom is off
    uint16_t desk_port = 0;     // and for controlling a sound desk (#1276); 0 while no desk is offered
    int screen_count = 0;       // signage screens (#211)
    struct {
        char number[12];
        char name[kFeedLabelBytes];
    } screens[kFeedScreensMax] = {};
    int video_count = 0;        // live video sources
    struct {
        char number[4];
        char name[kFeedLabelBytes];
    } videos[kFeedScreensMax] = {};
};

// Into `*out`, which the feeds task keeps in a static: it is too big to pass around its stack.
inline void room_offers_parse(const char *json, size_t len, room_offers *out)
{
    // Bytes, padding too: the feeds task compares two of these with memcmp.
    memset(static_cast<void *>(out), 0, sizeof *out);
    const char *e = json + len;
    caption_json::array_iter it;
    size_t n = 0;
    const char *arr = caption_json::get(json, e, "button_pages");
    if (arr != nullptr && caption_json::array_begin(arr, e, &it)) {
        while (out->page_count < kFeedPagesMax) {
            const char *item = caption_json::array_next(&it);
            if (item == nullptr) {
                break;
            }
            char page[24] = {};
            const char *v = caption_json::get(item, e, "page");
            if (v == nullptr || !caption_json::read_string(v, e, page, sizeof page, &n) || !feed_page_ok(page)) {
                continue;
            }
            auto &slot = out->pages[out->page_count++];
            settings_set_text(slot.page, sizeof slot.page, page);
            char name[96] = {};
            v = caption_json::get(item, e, "name");
            if (v != nullptr && caption_json::read_string(v, e, name, sizeof name, &n)) {
                caption_fold(name, strnlen(name, sizeof name), slot.name, sizeof slot.name);
            }
        }
    }
    arr = caption_json::get(json, e, "tally");
    if (arr != nullptr && caption_json::array_begin(arr, e, &it)) {
        while (out->camera_count < kFeedCamerasMax) {
            const char *item = caption_json::array_next(&it);
            if (item == nullptr) {
                break;
            }
            uint64_t number = 0;
            const char *v = caption_json::get(item, e, "n");
            if (v == nullptr || !caption_json::read_uint(v, e, &number) || number < 1 || number > 999) {
                continue;
            }
            auto &slot = out->cameras[out->camera_count++];
            snprintf(slot.number, sizeof slot.number, "%u", static_cast<unsigned>(number));
            char name[96] = {};
            v = caption_json::get(item, e, "name");
            if (v != nullptr && caption_json::read_string(v, e, name, sizeof name, &n)) {
                caption_fold(name, strnlen(name, sizeof name), slot.name, sizeof slot.name);
            }
        }
    }
    arr = caption_json::get(json, e, "signage");
    if (arr != nullptr && caption_json::array_begin(arr, e, &it)) {
        while (out->screen_count < kFeedScreensMax) {
            const char *item = caption_json::array_next(&it);
            if (item == nullptr) {
                break;
            }
            uint64_t number = 0;
            const char *v = caption_json::get(item, e, "screen");
            if (v == nullptr || !caption_json::read_uint(v, e, &number) || number < 1 || number > 999999999) {
                continue;
            }
            auto &slot = out->screens[out->screen_count++];
            snprintf(slot.number, sizeof slot.number, "%u", static_cast<unsigned>(number));
            char name[96] = {};
            v = caption_json::get(item, e, "name");
            if (v != nullptr && caption_json::read_string(v, e, name, sizeof name, &n)) {
                caption_fold(name, strnlen(name, sizeof name), slot.name, sizeof slot.name);
            }
        }
    }
    arr = caption_json::get(json, e, "video");
    if (arr != nullptr && caption_json::array_begin(arr, e, &it)) {
        while (out->video_count < kFeedScreensMax) {
            const char *item = caption_json::array_next(&it);
            if (item == nullptr) {
                break;
            }
            uint64_t number = 0;
            const char *v = caption_json::get(item, e, "video");
            if (v == nullptr || !caption_json::read_uint(v, e, &number) || number < 1 || number > 999) {
                continue;
            }
            auto &slot = out->videos[out->video_count++];
            snprintf(slot.number, sizeof slot.number, "%u", static_cast<unsigned>(number));
            char name[96] = {};
            v = caption_json::get(item, e, "name");
            if (v != nullptr && caption_json::read_string(v, e, name, sizeof name, &n)) {
                caption_fold(name, strnlen(name, sizeof name), slot.name, sizeof slot.name);
            }
        }
    }
    const char *paging = caption_json::get(json, e, "paging");
    if (paging != nullptr) {
        uint64_t port = 0;
        const char *v = caption_json::get(paging, e, "port");
        if (v != nullptr && caption_json::read_uint(v, e, &port) && port >= 1 && port <= 65535) {
            out->paging_port = static_cast<uint16_t>(port);
        }
    }
    const char *intercom = caption_json::get(json, e, "intercom");
    if (intercom != nullptr) {
        uint64_t port = 0;
        const char *v = caption_json::get(intercom, e, "port");
        if (v != nullptr && caption_json::read_uint(v, e, &port) && port >= 1 && port <= 65535) {
            out->intercom_port = static_cast<uint16_t>(port);
        }
    }
    uint64_t port = 0;
    const char *desk = caption_json::get(json, e, "desk_port");
    if (desk != nullptr && caption_json::read_uint(desk, e, &port) && port >= 1 && port <= 65535) {
        out->desk_port = static_cast<uint16_t>(port);
    }
}

// `paging` and `signage` are false in a build that has no such view (the 7" panel).
inline void feed_options_add_room(feed_options *out, const room_offers &offers, bool paging, bool signage = false)
{
    auto add = [out](uint8_t stream, const char *lang, const char *label) {
        if (out->count < kFeedOptionsMax) {
            feed_option &t = out->items[out->count++];
            t.pick = feed_pick_make(stream, lang);
            settings_set_text(t.label, sizeof t.label, label);
        }
    };
    char label[kFeedLabelBytes + 16];
    for (int i = 0; i < offers.page_count; ++i) {
        add(kFeedButtons, offers.pages[i].page, offers.pages[i].name[0] != '\0' ? offers.pages[i].name : "Buttons page");
    }
    for (int i = 0; i < offers.camera_count; ++i) {
        snprintf(label, sizeof label, "Tally: %s", offers.cameras[i].name[0] != '\0' ? offers.cameras[i].name
                                                                                  : offers.cameras[i].number);
        add(kFeedTally, offers.cameras[i].number, label);
    }
    if (paging && offers.paging_port != 0) {
        add(kFeedPaging, "", "Parent paging");
    }
    for (int i = 0; signage && i < offers.screen_count; ++i) {
        snprintf(label, sizeof label, "Signage: %s", offers.screens[i].name[0] != '\0' ? offers.screens[i].name
                                                                                   : offers.screens[i].number);
        add(kFeedSignage, offers.screens[i].number, label);
    }
    // The same builds that draw signage decode video.
    for (int i = 0; signage && i < offers.video_count; ++i) {
        snprintf(label, sizeof label, "Video: %s", offers.videos[i].name[0] != '\0' ? offers.videos[i].name
                                                                                 : offers.videos[i].number);
        add(kFeedVideo, offers.videos[i].number, label);
    }
}

// The menu with the alert buttons (#121) last. Always offered: the pane says itself when Relay has no buttons.
inline void feed_options_add_alert(feed_options *out)
{
    if (out->count < kFeedOptionsMax) {
        feed_option &t = out->items[out->count++];
        t.pick = feed_pick_make(kFeedAlert, "");
        settings_set_text(t.label, sizeof t.label, "Alert buttons");
    }
}

inline feed_options feed_options_with_alert(const feed_options &base)
{
    feed_options out = base;
    feed_options_add_alert(&out);
    return out;
}

// Whether two option lists offer the same things, so a poll that says nothing new changes nothing.
inline bool feed_options_same(const feed_options &a, const feed_options &b)
{
    if (a.known != b.known || a.count != b.count) {
        return false;
    }
    for (int i = 0; i < a.count; ++i) {
        if (!feed_pick_same(a.items[i].pick, b.items[i].pick) || strcmp(a.items[i].label, b.items[i].label) != 0) {
            return false;
        }
    }
    return true;
}

// ---------------------------------------------------------------------------
// What a pane shows
// ---------------------------------------------------------------------------

struct feed_resolved {
    feed_pick pick;     // what the pane's caption slot is pointed at
    bool fallback;      // the pane's own pick is a language that is not live, and this is the transcription
};

// **A language that stops being live falls back to the transcription, and the pick is kept**, so the pane
// switches back the moment the language is live again. Nothing is saved when it falls back.
//
//  * No pick is the transcription: a panel nobody has chosen on shows it.
//  * With `options.known`, a translation is shown only if it is on offer. Before the first `targets`,
//    nothing is known, and the pick is tried as it is; `refused` (Relay answered it with a 4xx, which it
//    does for a language it does not offer) is then what says it is not live.
//  * A transcription that is not on offer (a source language the panel cannot draw) shows nothing.
//  * A Service pick is always shown as it is: its pane says when there is no service.
inline feed_resolved feed_resolve(const feed_pick &saved, const feed_options &options, bool refused)
{
    const feed_pick transcription = feed_pick_make(kFeedTranscription, "");
    feed_pick want = saved.stream == kFeedNone ? transcription : saved;
    if (want.stream == kFeedTranscription) {
        if (options.known && !options.has(want)) {
            return {feed_pick(), false};
        }
        return {want, false};
    }
    if (want.stream == kFeedService || want.stream == kFeedAlert || want.stream == kFeedLyrics ||
        want.stream == kFeedTimers || want.stream == kFeedStatus || want.stream == kFeedClock ||
        want.stream == kFeedButtons || want.stream == kFeedTally || want.stream == kFeedPaging ||
        want.stream == kFeedSignage || want.stream == kFeedStage || want.stream == kFeedWall || want.stream == kFeedMics || want.stream == kFeedTalk ||
        want.stream == kFeedSound || want.stream == kFeedVideo) {
        // **A Service pick never falls back to the transcription.** Nor does lyrics or timers: each pane says what is wrong. The Service pane says itself when there is
        // nothing to show (no service planned today, Relay does not follow it, Planning Center unreachable), so it
        // is shown whether or not the menu offers it right now.
        return {want, false};
    }
    const bool live = options.known ? options.has(want) : !refused;
    if (live) {
        return {want, false};
    }
    if (options.known && !options.has(transcription)) {
        return {feed_pick(), true};
    }
    return {transcription, true};
}

// The second pane's pick when a person turns on two feeds and has not chosen for it: the first live
// translation that is not the first pane's (the `/both` page's pairing), else the transcription.
inline feed_pick feed_default_second(const feed_options &options, const feed_pick &first)
{
    const feed_option *t = options.first_translation_but(first);
    if (t != nullptr && first.stream != kFeedNone) {
        return t->pick;
    }
    if (first.stream == kFeedTranscription && t != nullptr) {
        return t->pick;
    }
    return feed_pick_make(kFeedTranscription, "");
}

// A language as the header words it: "Spanish" from "SPANISH", "Chinese Simplified" from
// "CHINESE_SIMPLIFIED". The same words `caption_feed_title` gives a translation.
inline size_t feed_language_words(const char *lang, char *out, size_t cap)
{
    return caption_feed_title(kFeedTranslation, lang, out, cap);
}

// The notice a pane shows while its pick is not live: "Spanish is not live". Empty when there is nothing to say.
inline size_t feed_fallback_note(const feed_pick &saved, char *out, size_t cap)
{
    if (cap == 0) {
        return 0;
    }
    out[0] = '\0';
    if (saved.stream == kFeedService) {
        const int n = snprintf(out, cap, "The service is not shown on this panel");
        return n > 0 ? static_cast<size_t>(n) : 0;
    }
    if (saved.stream != kFeedTranslation || saved.lang[0] == '\0') {
        return 0;
    }
    char words[kFeedLabelBytes] = {};
    feed_language_words(saved.lang, words, sizeof words);
    size_t o = 0;
    for (const char *s : {static_cast<const char *>(words), " is not live"}) {
        for (const char *c = s; *c != '\0' && o + 1 < cap; ++c) {
            out[o++] = *c;
        }
    }
    out[o] = '\0';
    return o;
}

// ---------------------------------------------------------------------------
// The panes
// ---------------------------------------------------------------------------

constexpr int kFeedPaneDividerPx = 4;

struct feed_pane_rect {
    int x;
    int y;
    int w;
    int h;
    bool stacked;  // two panes one above the other (an upright panel), not side by side
};

// ---------------------------------------------------------------------------
// A layout the operator drew (#826)
// ---------------------------------------------------------------------------

// Panes placed on a 12 x 8 grid of a landscape picture. An upright picture (90 or 270) reads the same grid with
// across and down exchanged, so panes side by side come out one above the other, as two feeds do. A pane is at least
// a third of the width and half of the height: smaller than that no view is readable.
constexpr int kLayoutCols = 12;
constexpr int kLayoutRows = 8;
constexpr int kLayoutMinW = 4;
constexpr int kLayoutMinH = 4;

struct feed_cell {
    uint8_t x;
    uint8_t y;
    uint8_t w;
    uint8_t h;
};

// What NVS keeps of a layout: the cells and each pane's pick. `count` 0 is no layout.
struct feed_layout_blob {
    uint8_t count;
    uint8_t reserved[3];
    struct {
        feed_cell cell;
        uint8_t stream;
        char lang[kFeedLangBytes];
    } pane[kFeedPanes];
};

inline bool feed_cells_ok(const feed_cell *cells, int count)
{
    if (count < 1 || count > kFeedPanes) {
        return false;
    }
    for (int i = 0; i < count; ++i) {
        const feed_cell &a = cells[i];
        if (a.w < kLayoutMinW || a.h < kLayoutMinH || a.x + a.w > kLayoutCols || a.y + a.h > kLayoutRows) {
            return false;
        }
        for (int j = 0; j < i; ++j) {
            const feed_cell &b = cells[j];
            if (a.x < b.x + b.w && b.x < a.x + a.w && a.y < b.y + b.h && b.y < a.y + a.h) {
                return false;
            }
        }
    }
    return true;
}

// The arrangements the panel's settings page offers for each number of panes. A `plain` preset is one feed or the
// two-feed split, which are not layouts.
struct feed_preset {
    uint8_t count;
    bool plain;
    feed_cell cells[4];
};

constexpr feed_preset kFeedPresets[] = {
    {1, true, {{0, 0, 12, 8}}},
    {2, true, {{0, 0, 6, 8}, {6, 0, 6, 8}}},
    {2, false, {{0, 0, 12, 4}, {0, 4, 12, 4}}},
    {2, false, {{0, 0, 8, 8}, {8, 0, 4, 8}}},
    {2, false, {{0, 0, 4, 8}, {4, 0, 8, 8}}},
    {3, false, {{0, 0, 4, 8}, {4, 0, 4, 8}, {8, 0, 4, 8}}},
    {3, false, {{0, 0, 8, 8}, {8, 0, 4, 4}, {8, 4, 4, 4}}},
    {3, false, {{0, 0, 4, 4}, {0, 4, 4, 4}, {4, 0, 8, 8}}},
    {3, false, {{0, 0, 12, 4}, {0, 4, 6, 4}, {6, 4, 6, 4}}},
    {3, false, {{0, 0, 6, 4}, {6, 0, 6, 4}, {0, 4, 12, 4}}},
    {4, false, {{0, 0, 6, 4}, {6, 0, 6, 4}, {0, 4, 6, 4}, {6, 4, 6, 4}}},
    {4, false, {{0, 0, 12, 4}, {0, 4, 4, 4}, {4, 4, 4, 4}, {8, 4, 4, 4}}},
    {4, false, {{0, 0, 4, 4}, {4, 0, 4, 4}, {8, 0, 4, 4}, {0, 4, 12, 4}}},
};
constexpr int kFeedPresetCount = static_cast<int>(sizeof kFeedPresets / sizeof kFeedPresets[0]);

// A cell's place on the picture, with half a divider taken off each side that faces another cell.
inline feed_pane_rect feed_cell_rect(const feed_cell &c, int panel_w, int panel_h)
{
    const bool upright = panel_h > panel_w;
    const int cols = upright ? kLayoutRows : kLayoutCols;
    const int rows = upright ? kLayoutCols : kLayoutRows;
    const int cx = upright ? c.y : c.x;
    const int cy = upright ? c.x : c.y;
    const int cw = upright ? c.h : c.w;
    const int ch = upright ? c.w : c.h;
    int x0 = cx * panel_w / cols;
    int x1 = (cx + cw) * panel_w / cols;
    int y0 = cy * panel_h / rows;
    int y1 = (cy + ch) * panel_h / rows;
    x0 += x0 > 0 ? kFeedPaneDividerPx / 2 : 0;
    y0 += y0 > 0 ? kFeedPaneDividerPx / 2 : 0;
    x1 -= x1 < panel_w ? kFeedPaneDividerPx / 2 : 0;
    y1 -= y1 < panel_h ? kFeedPaneDividerPx / 2 : 0;
    return {x0, y0, x1 - x0, y1 - y0, upright};
}

// Where pane `index` sits on a `panel_w` x `panel_h` picture: all of it for one feed. Two feeds are two halves with a
// divider between them, side by side on a landscape picture and one above the other on an upright one (90 or 270,
// #122), where side by side would leave each a column too narrow to read.
inline feed_pane_rect feed_pane_rect_for(bool split, int index, int panel_w, int panel_h)
{
    if (!split) {
        return {0, 0, panel_w, panel_h, false};
    }
    if (panel_h > panel_w) {
        const int half = (panel_h - kFeedPaneDividerPx) / 2;
        return index == 0 ? feed_pane_rect{0, 0, panel_w, half, true}
                          : feed_pane_rect{0, panel_h - half, panel_w, half, true};
    }
    const int half = (panel_w - kFeedPaneDividerPx) / 2;
    return index == 0 ? feed_pane_rect{0, 0, half, panel_h, false} : feed_pane_rect{panel_w - half, 0, half, panel_h, false};
}
