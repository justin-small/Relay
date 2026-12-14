// The Buttons view on the glass. `surface_view.h` says what it shows; the rules are in `surface_format.h`.

#include "surface_view.h"

#include <cstdio>
#include <cstring>

#include "caption_view_format.h"
#include "captions.h"
#include "esp_log.h"
#include "pp_view_util.h"
#include "surface_client.h"
#include "ui_fonts.h"
#include "ui_scale.h"

namespace {

const char *TAG = "view";

constexpr uint32_t kBgHex = 0x101010;
constexpr uint32_t kIdleHex = 0x5C5C5C;
constexpr uint32_t kNoteHex = 0x8C8C8C;
constexpr int kPad = kCaptionPadX;
constexpr int kGap = ui_px(10);
constexpr int kNoteH = ui_px(30);
constexpr uint32_t kResultMs = 4000;   // how long a press's result stays on the glass
constexpr size_t kFeedLangDrawn = sizeof(relay_settings_t::feed_lang);

struct SPane {
    bool built = false;
    int slot = 0;
    int w = 0;
    int h = 0;
    lv_obj_t *grid = nullptr;
    lv_obj_t *idle = nullptr;
    lv_obj_t *note = nullptr;
    char ids[kSurfaceButtonsMax][kSurfaceIdBytes] = {};   // what each button's tap is handed
    int count = 0;
    uint32_t drawn_changes = 0xFFFFFFFF;
    char page[kFeedLangDrawn] = {};   // the page drawn, which a tap is sent for
    bool live = false;                // drawn while connected: only then is "on" shown
};

SPane s_p[kFeedPanes];
surface_state s_snap;   // copied out of the slot under its lock each tick; the LVGL task's own
caption_state s_snap_state = caption_state::off;

void copy_state(const surface_state *surface, caption_state state, void *)
{
    s_snap_state = state;
    if (surface != nullptr) {
        s_snap = *surface;
    } else {
        surface_clear(&s_snap);
    }
}

uint32_t colour_hex(surface_colour c)
{
    switch (c) {
    case surface_colour::green: return 0x1B6E37;
    case surface_colour::amber: return 0x8A5A00;
    case surface_colour::red: return 0x9B2226;
    case surface_colour::blue: return 0x1F4E8C;
    case surface_colour::plain: break;
    }
    return 0x2E2E2E;
}

void on_tap(lv_event_t *e)
{
    const char *id = static_cast<const char *>(lv_event_get_user_data(e));
    for (const SPane &p : s_p) {
        if (p.built && id >= p.ids[0] && id <= p.ids[kSurfaceButtonsMax - 1]) {
            surface_client_press(id, p.page);
        }
    }
}

void build_buttons(SPane &p)
{
    lv_obj_clean(p.grid);
    p.count = s_snap.count;
    if (p.count == 0) {
        return;
    }
    const int w = p.w - 2 * kPad;
    const int h = p.h - kCaptionHeaderH - kNoteH - kGap;
    const int cols = surface_columns(p.count, w, h);
    const int rows = (p.count + cols - 1) / cols;
    const int bw = (w - (cols - 1) * kGap) / cols;
    const int bh = (h - (rows - 1) * kGap) / rows;
    for (int i = 0; i < p.count; ++i) {
        const surface_button &item = s_snap.items[i];
        memcpy(p.ids[i], item.id, sizeof p.ids[i]);
        lv_obj_t *b = lv_button_create(p.grid);
        lv_obj_set_pos(b, (i % cols) * (bw + kGap), (i / cols) * (bh + kGap));
        lv_obj_set_size(b, bw, bh);
        lv_obj_set_style_bg_color(b, ppv::hex(colour_hex(item.colour)), 0);
        lv_obj_set_style_bg_color(b, ppv::hex(0x6A6A6A), LV_STATE_PRESSED);
        lv_obj_set_style_radius(b, ui_px(8), 0);
        lv_obj_set_style_shadow_width(b, 0, 0);
        if (item.on && p.live) {
            lv_obj_set_style_border_color(b, ppv::hex(0xFFFFFF), 0);
            lv_obj_set_style_border_width(b, ui_px(8), 0);
        }
        lv_obj_add_event_cb(b, on_tap, LV_EVENT_CLICKED, p.ids[i]);
        lv_obj_t *label = ppv::text(b, &RELAY_UI_FONT_MEDIUM, 0xFFFFFF);
        lv_obj_set_width(label, bw - 2 * kGap);
        lv_label_set_long_mode(label, LV_LABEL_LONG_WRAP);
        lv_obj_set_style_text_align(label, LV_TEXT_ALIGN_CENTER, 0);
        lv_label_set_text(label, item.label);
        lv_obj_center(label);
    }
}

}  // namespace

void surface_view_build(int pane, lv_obj_t *box, int slot, int w, int h)
{
    if (pane < 0 || pane >= kFeedPanes) {
        return;
    }
    SPane &p = s_p[pane];
    p = SPane();
    p.slot = slot;
    p.w = w;
    p.h = h;
    lv_obj_set_style_bg_color(box, ppv::hex(kBgHex), 0);
    lv_obj_set_style_bg_opa(box, LV_OPA_COVER, 0);

    p.grid = ppv::plain_box(box);
    lv_obj_set_pos(p.grid, kPad, kCaptionHeaderH + ui_px(4));
    lv_obj_set_size(p.grid, w - 2 * kPad, h - kCaptionHeaderH - kNoteH - kGap);

    p.idle = ppv::text(box, &RELAY_UI_FONT_MEDIUM, kIdleHex);
    lv_obj_set_width(p.idle, w - 2 * kPad);
    lv_label_set_long_mode(p.idle, LV_LABEL_LONG_WRAP);
    lv_obj_set_style_text_align(p.idle, LV_TEXT_ALIGN_CENTER, 0);
    lv_obj_align(p.idle, LV_ALIGN_CENTER, 0, kCaptionHeaderH / 2);
    lv_label_set_text(p.idle, "");

    p.note = ppv::text(box, &RELAY_UI_FONT_SMALL, kNoteHex);
    lv_obj_set_width(p.note, w - 2 * kPad);
    lv_obj_set_style_text_align(p.note, LV_TEXT_ALIGN_CENTER, 0);
    lv_obj_set_pos(p.note, kPad, h - kNoteH);
    lv_label_set_text(p.note, "");

    p.built = true;
    surface_view_tick(pane, lv_tick_get());
}

void surface_view_tick(int pane, uint32_t now_ms)
{
    if (pane < 0 || pane >= kFeedPanes || !s_p[pane].built) {
        return;
    }
    SPane &p = s_p[pane];
    captions_read_surface(p.slot, copy_state, nullptr);
    const char *idle = surface_idle_text(s_snap, s_snap_state == caption_state::feed_refused,
                                         s_snap_state == caption_state::relay_not_running);
    if (idle != nullptr) {
        if (p.count > 0) {
            lv_obj_clean(p.grid);
            p.count = 0;
        }
        p.drawn_changes = 0xFFFFFFFF;
        ppv::set_text(p.idle, idle);
        ppv::set_shown(p.idle, true);
    } else {
        ppv::set_shown(p.idle, false);
        char page[kFeedLangDrawn] = {};
        captions_feed_choice(p.slot, page, sizeof page);
        const bool live = s_snap_state == caption_state::connected;
        if (p.count == 0 || s_snap.changes != p.drawn_changes || live != p.live || strcmp(page, p.page) != 0) {
            p.drawn_changes = s_snap.changes;
            p.live = live;
            memcpy(p.page, page, sizeof p.page);
            build_buttons(p);
        }
    }
    // The tick's clock is LVGL's and the result's is the system's: only the age since it was first seen counts.
    static uint32_t seen_at[kFeedPanes] = {};
    static uint32_t seen_ms[kFeedPanes] = {};
    const surface_client_state press = surface_client_get();
    if (press.at_ms != seen_at[pane]) {
        seen_at[pane] = press.at_ms;
        seen_ms[pane] = now_ms;
    }
    const bool show = press.result != surface_result::none &&
                      (press.result == surface_result::sending || now_ms - seen_ms[pane] < kResultMs);
    // Between presses the line names the page.
    char page_line[kSurfaceLabelBytes + 32] = {};
    if (s_snap.more > 0) {
        snprintf(page_line, sizeof page_line, "%s (%d more not shown)", s_snap.title, s_snap.more);
    } else {
        snprintf(page_line, sizeof page_line, "%s", s_snap.title);
    }
    ppv::set_text(p.note, show ? surface_result_words(press.result) : page_line);
}

void surface_view_teardown()
{
    for (SPane &p : s_p) {
        p.built = false;   // the objects go with the screen
        p.count = 0;
    }
}

void surface_view_report()
{
    for (int i = 0; i < kFeedPanes; ++i) {
        if (s_p[i].built) {
            ESP_LOGI(TAG, "view: report: pane %d buttons, %d shown", i + 1, s_p[i].count);
        }
    }
}
