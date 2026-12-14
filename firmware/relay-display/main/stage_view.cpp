// The Stage timer view on the glass. `stage_view.h` says what it shows; the rules are in `stage_format.h`.

#include "stage_view.h"

#include <cstdio>

#include "caption_view_format.h"
#include "captions.h"
#include "digit_row.h"
#include "esp_log.h"
#include "pp_view_util.h"
#include "stage_format.h"
#include "ui_fonts.h"
#include "ui_scale.h"

namespace {

const char *TAG = "view";

constexpr uint32_t kBgHex = 0x101010;
constexpr uint32_t kNameHex = 0x8C8C8C;
constexpr uint32_t kIdleHex = 0x5C5C5C;
constexpr uint32_t kMessageBgHex = 0x1F3A5F;
constexpr int kPad = kCaptionPadX;
constexpr int kNameH = ui_px(30);

struct SPane {
    bool built = false;
    int slot = 0;
    int w = 0;
    int area_h = 0;
    lv_obj_t *idle = nullptr;
    lv_obj_t *name = nullptr;
    lv_obj_t *clock = nullptr;      // the box the digits are in
    lv_obj_t *message = nullptr;    // the box of the message to the stage
    lv_obj_t *words = nullptr;
    ppv::digit_row digits;
    bool with_message = false;      // which of the two layouts the digits are in
    char text[16] = {};
};

SPane s_p[kFeedPanes];
stage_state s_snap;   // copied out of the slot under its lock each tick; the LVGL task's own
caption_state s_snap_state = caption_state::off;

void copy_state(const stage_state *stage, caption_state state, void *)
{
    s_snap_state = state;
    s_snap = stage != nullptr ? *stage : stage_state();
}

// The digits take the whole pane, or the upper half while a message is up.
void lay_out(SPane &p, bool with_message)
{
    p.with_message = with_message;
    const int clock_h = (with_message ? p.area_h / 2 : p.area_h) - kNameH;
    lv_obj_clean(p.clock);
    lv_obj_set_size(p.clock, p.w - 2 * kPad, clock_h);
    const int font = pp_digit_pick(1, "-0:00:00", p.w - 2 * kPad, clock_h, 0);
    const int top = (clock_h - kPpDigitFont[font].line) / 2;
    p.digits.build(p.clock, font, p.w - 2 * kPad, top > 0 ? top : 0);
    ppv::set_shown(p.message, with_message);
}

}  // namespace

void stage_view_build(int pane, lv_obj_t *box, int slot, int w, int h)
{
    if (pane < 0 || pane >= kFeedPanes) {
        return;
    }
    SPane &p = s_p[pane];
    p = SPane();
    p.slot = slot;
    p.w = w;
    lv_obj_set_style_bg_color(box, ppv::hex(kBgHex), 0);
    lv_obj_set_style_bg_opa(box, LV_OPA_COVER, 0);
    p.area_h = h - kCaptionHeaderH - ui_px(12);
    const int top = kCaptionHeaderH + ui_px(4);

    p.name = ppv::text(box, &RELAY_UI_FONT_SMALL, kNameHex);
    lv_obj_set_width(p.name, w - 2 * kPad);
    lv_label_set_long_mode(p.name, LV_LABEL_LONG_DOT);
    lv_obj_set_style_text_align(p.name, LV_TEXT_ALIGN_CENTER, 0);
    lv_obj_set_pos(p.name, kPad, top + ui_px(4));
    lv_label_set_text(p.name, "");

    p.clock = ppv::plain_box(box);
    lv_obj_set_pos(p.clock, kPad, top + kNameH);

    p.message = ppv::plain_box(box);
    lv_obj_set_pos(p.message, kPad, top + p.area_h / 2);
    lv_obj_set_size(p.message, w - 2 * kPad, p.area_h - p.area_h / 2);
    lv_obj_set_style_bg_color(p.message, ppv::hex(kMessageBgHex), 0);
    lv_obj_set_style_bg_opa(p.message, LV_OPA_COVER, 0);
    lv_obj_set_style_radius(p.message, ui_px(12), 0);
    p.words = ppv::text(p.message, &RELAY_UI_FONT_LARGE, 0xFFFFFF);
    lv_obj_set_width(p.words, w - 4 * kPad);
    lv_label_set_long_mode(p.words, LV_LABEL_LONG_WRAP);
    lv_obj_set_style_text_align(p.words, LV_TEXT_ALIGN_CENTER, 0);
    lv_obj_align(p.words, LV_ALIGN_CENTER, 0, 0);
    lv_label_set_text(p.words, "");

    p.idle = ppv::text(box, &RELAY_UI_FONT_MEDIUM, kIdleHex);
    lv_obj_set_width(p.idle, w - 2 * kPad);
    lv_label_set_long_mode(p.idle, LV_LABEL_LONG_WRAP);
    lv_obj_set_style_text_align(p.idle, LV_TEXT_ALIGN_CENTER, 0);
    lv_obj_align(p.idle, LV_ALIGN_CENTER, 0, kCaptionHeaderH / 2);
    lv_label_set_text(p.idle, "");

    p.built = true;
    lay_out(p, false);
    stage_view_tick(pane, lv_tick_get());
}

void stage_view_tick(int pane, uint32_t now_ms)
{
    if (pane < 0 || pane >= kFeedPanes || !s_p[pane].built) {
        return;
    }
    SPane &p = s_p[pane];
    captions_read_stage(p.slot, copy_state, nullptr);
    const char *idle = stage_idle_text(s_snap, s_snap_state == caption_state::feed_refused,
                                       s_snap_state == caption_state::relay_not_running);
    ppv::set_shown(p.idle, idle != nullptr);
    ppv::set_shown(p.clock, idle == nullptr);
    ppv::set_shown(p.name, idle == nullptr);
    if (idle != nullptr) {
        ppv::set_text(p.idle, idle);
        ppv::set_shown(p.message, false);
        p.text[0] = '\0';
        return;
    }
    const char *message = stage_message(s_snap, now_ms);
    const bool with_message = message[0] != '\0';
    if (with_message != p.with_message) {
        lay_out(p, with_message);
    }
    ppv::set_shown(p.message, with_message);
    ppv::set_text(p.words, message);

    // With the stream down the panel keeps counting, greyed: the number may no longer be what was set.
    const bool stale = s_snap_state != caption_state::connected;
    const int32_t secs = stage_shown_s(s_snap, now_ms);
    pp_timer_format(secs, p.text, sizeof p.text);
    p.digits.show(p.text);
    p.digits.colour(pp_level_hex(stage_level(s_snap, secs), s_snap.running, stale));

    char name[kClockNameBytes + 24];
    const char *what = s_snap.label[0] != '\0' ? s_snap.label : "Stage timer";
    const char *note = stale ? "  -  not updating" : !s_snap.running ? "  -  paused" : "";
    snprintf(name, sizeof name, "%s%s", what, note);
    ppv::set_text(p.name, name);
}

void stage_view_teardown()
{
    for (SPane &p : s_p) {
        p = SPane();   // the objects go with the screen
    }
}

void stage_view_report()
{
    for (int i = 0; i < kFeedPanes; ++i) {
        if (s_p[i].built) {
            ESP_LOGI(TAG, "view: report: pane %d stage timer %s%s", i + 1, s_p[i].text,
                     s_p[i].with_message ? ", with a message" : "");
        }
    }
}
