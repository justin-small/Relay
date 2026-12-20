#include "device_pages.h"

#include <cstdio>
#include <cstring>

#include "audio_levels.h"
#include "intercom_client.h"
#include "relay_headset.h"
#include "sdkconfig.h"
#include "ui_fonts.h"
#include "ui_scale.h"

namespace {

device_page s_page;
int s_armed = 0;   // a button that asks twice, tapped once: 1 forget, 2 radio firmware

enum action { kSearch, kSaved, kDisconnect, kForget, kTone, kUpdate };

lv_obj_t *words(int x, int y, int w, const lv_font_t *font, uint32_t colour, const char *s)
{
    lv_obj_t *l = lv_label_create(s_page.card);
    lv_obj_set_style_text_font(l, font, 0);
    lv_obj_set_style_text_color(l, lv_color_hex(colour), 0);
    lv_label_set_long_mode(l, LV_LABEL_LONG_WRAP);
    lv_obj_set_width(l, w);
    lv_obj_set_pos(l, x, y);
    lv_label_set_text(l, s);
    return l;
}

void on_action(lv_event_t *e)
{
    if (s_page.locked()) {
        return;
    }
    const int what = static_cast<int>(reinterpret_cast<intptr_t>(lv_event_get_user_data(e)));
    const int twice = what == kForget ? 1 : what == kUpdate ? 2 : 0;
    s_page.changed();
    if (twice != 0 && s_armed != twice) {
        s_armed = twice;
        return;
    }
    s_armed = 0;
    switch (what) {
    case kSearch:
        headset_search();
        break;
    case kSaved:
        headset_connect_saved();
        break;
    case kDisconnect:
        headset_disconnect();
        break;
    case kForget:
        headset_forget();
        break;
    case kTone:
        headset_test_tone();
        break;
    case kUpdate:
        headset_update_radio();
        break;
    }
}

void on_found(lv_event_t *e)
{
    if (!s_page.locked()) {
        headset_connect(static_cast<int>(reinterpret_cast<intptr_t>(lv_event_get_user_data(e))));
        s_page.changed();
    }
}

void act(int x, int y, int w, const char *label, int what, bool selected = false)
{
    lv_obj_t *b = s_page.button(s_page.card, label, w, ui_px(72), selected, on_action,
                                reinterpret_cast<void *>(static_cast<intptr_t>(what)));
    lv_obj_set_pos(b, x, y);
}

void bluetooth_page()
{
    static headset_status st;
    headset_get(&st);
    const int w = s_page.width;
    const int bw = ui_px(240);
    const int gap = ui_px(16);
    int y = s_page.top;
    char line[192];
    switch (st.state) {
    case headset_state::unsupported:
        snprintf(line, sizeof line, "This panel has no Bluetooth.");
        break;
    case headset_state::starting:
        snprintf(line, sizeof line, "Starting Bluetooth...");
        break;
    case headset_state::needs_radio:
        snprintf(line, sizeof line, "%s",
                 st.can_update ? "Headsets need this panel's radio firmware updated. It takes about a minute and the "
                                 "panel restarts. Do not unplug it."
                               : "Headsets need radio firmware that this build does not include.");
        break;
    case headset_state::updating_radio:
        snprintf(line, sizeof line, "Updating the radio: %d%%. Do not unplug the panel.", st.update_percent);
        break;
    case headset_state::ready:
        snprintf(line, sizeof line, "%s%s", st.saved ? "Not connected. Saved: " : "No headset paired.", st.name);
        break;
    case headset_state::searching:
        snprintf(line, sizeof line, "Searching. Keep the headset in pairing mode.");
        break;
    case headset_state::connecting:
        snprintf(line, sizeof line, "Connecting...");
        break;
    case headset_state::connected:
        snprintf(line, sizeof line, "Connected: %s\n%s", st.name,
                 st.mic ? "Push to talk uses its microphone." : "Push to talk uses the panel's microphone.");
        break;
    case headset_state::failed:
        snprintf(line, sizeof line, "Bluetooth did not start. Restart the panel.");
        break;
    }
    words(0, y, w, &RELAY_UI_FONT_MEDIUM, 0xFFFFFF, line);
    y += ui_px(96);
    if (st.note[0] != '\0') {
        words(0, y, w, &RELAY_UI_FONT_SMALL, 0xFFB020, st.note);
        y += ui_px(40);
    }
    if (st.state == headset_state::needs_radio && st.can_update) {
        act(0, y, ui_px(420), s_armed == 2 ? "Tap again to update" : "Update radio firmware", kUpdate, s_armed == 2);
    } else if (st.state == headset_state::ready) {
        act(0, y, bw, "Search", kSearch, !st.saved);
        if (st.saved) {
            act(bw + gap, y, bw, "Connect", kSaved, true);
            act(2 * (bw + gap), y, bw, s_armed == 1 ? "Tap again" : "Forget", kForget);
        }
        y += ui_px(72) + gap;
        for (int i = 0; i < st.found_count; ++i) {
            lv_obj_t *b = s_page.button(s_page.card, st.found[i].name, w, ui_px(60), false, on_found,
                                        reinterpret_cast<void *>(static_cast<intptr_t>(i)));
            lv_obj_set_pos(b, 0, y);
            y += ui_px(68);
        }
    } else if (st.state == headset_state::connected) {
        act(0, y, bw, "Test sound", kTone, true);
        act(bw + gap, y, bw, "Disconnect", kDisconnect);
        act(2 * (bw + gap), y, bw, s_armed == 1 ? "Tap again" : "Forget", kForget);
    }
}

void on_step(lv_event_t *e)
{
    const int v = static_cast<int>(reinterpret_cast<intptr_t>(lv_event_get_user_data(e)));
    audio_level_step(static_cast<audio_level>(v / 2), v % 2 ? 1 : -1);
    s_page.changed();
}

void on_talk_to(lv_event_t *e)
{
    if (!s_page.locked()) {
        intercom_client_choose(lv_event_get_user_data(e) != nullptr);
        s_page.changed();
    }
}

void audio_page()
{
    const int bw = ui_px(120);
    const int label_w = ui_px(340);
    const int value_w = ui_px(160);
    int y = s_page.top;
#if CONFIG_IDF_TARGET_ESP32P4
    // Where a talk button's voice goes.
    words(0, y + ui_px(20), label_w, &RELAY_UI_FONT_MEDIUM, 0xFFFFFF, "Talk button");
    static const char *const kTo[2] = {"Talkback", "Intercom"};
    for (int i = 1; i >= 0; --i) {
        lv_obj_t *b = s_page.button(s_page.card, kTo[i], ui_px(200), ui_px(72), intercom_client_chosen() == (i == 1),
                                    on_talk_to, reinterpret_cast<void *>(static_cast<intptr_t>(i)));
        lv_obj_set_pos(b, label_w + (1 - i) * ui_px(216), y);
    }
    y += ui_px(96);
#endif
    for (int i = 0; i < static_cast<int>(audio_level::count); ++i) {
        const audio_level which = static_cast<audio_level>(i);
        const audio_range &r = audio_level_range(which);
        words(0, y + ui_px(20), label_w, &RELAY_UI_FONT_MEDIUM, 0xFFFFFF, r.label);
        lv_obj_t *down = s_page.button(s_page.card, "-", bw, ui_px(72), false, on_step,
                                       reinterpret_cast<void *>(static_cast<intptr_t>(i * 2)));
        lv_obj_set_pos(down, label_w, y);
        char value[16];
        snprintf(value, sizeof value, "%d%s", audio_level_get(which), r.unit);
        lv_obj_t *l = words(label_w + bw, y + ui_px(20), value_w, &RELAY_UI_FONT_MEDIUM, 0xFFFFFF, value);
        lv_obj_set_style_text_align(l, LV_TEXT_ALIGN_CENTER, 0);
        lv_obj_t *up = s_page.button(s_page.card, "+", bw, ui_px(72), false, on_step,
                                     reinterpret_cast<void *>(static_cast<intptr_t>(i * 2 + 1)));
        lv_obj_set_pos(up, label_w + bw + value_w, y);
        y += ui_px(96);
    }
    static headset_status st;
    headset_get(&st);
    if (st.state == headset_state::connected) {
        act(0, y, ui_px(300), "Test sound", kTone);
    } else {
        words(0, y, s_page.width, &RELAY_UI_FONT_SMALL, 0x9A9A9A, "Connect a headset under Bluetooth to hear it.");
    }
}

}  // namespace

void device_page_reset()
{
    s_armed = 0;
}

void device_page_build(settings_section which, const device_page &page)
{
    s_page = page;
    if (which == settings_section::bluetooth) {
        bluetooth_page();
    } else if (which == settings_section::audio) {
        audio_page();
    }
}

uint32_t device_page_revision(settings_section which)
{
    if (which == settings_section::feeds) {
        return 0;
    }
    static headset_status st;
    headset_get(&st);
    uint32_t h = 2166136261u;
    const auto mix = [&h](const void *p, size_t n) {
        for (size_t i = 0; i < n; ++i) {
            h = (h ^ static_cast<const uint8_t *>(p)[i]) * 16777619u;
        }
    };
    const bool to_intercom = intercom_client_chosen();
    mix(&to_intercom, sizeof to_intercom);
    mix(&st.state, sizeof st.state);
    mix(&st.saved, sizeof st.saved);
    mix(&st.mic, sizeof st.mic);
    mix(&st.update_percent, sizeof st.update_percent);
    mix(&st.found_count, sizeof st.found_count);
    mix(st.name, strlen(st.name));
    mix(st.note, strlen(st.note));
    return h;
}
