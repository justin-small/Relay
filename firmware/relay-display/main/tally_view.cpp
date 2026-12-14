// The Tally view on the glass. `tally_view.h` says what it shows; the rules are in `tally_format.h`.

#include "tally_view.h"

#include "caption_view_format.h"
#include "captions.h"
#include "esp_log.h"
#include "pp_view_util.h"
#include "tally_format.h"
#include "ui_fonts.h"
#include "ui_scale.h"

namespace {

const char *TAG = "view";

struct TPane {
    bool built = false;
    int slot = 0;
    lv_obj_t *fill = nullptr;
    lv_obj_t *word = nullptr;
    lv_obj_t *name = nullptr;
    tally_shows shows = tally_shows::offline;
};

TPane s_p[kFeedPanes];
tally_state s_snap;   // copied out of the slot under its lock each tick; the LVGL task's own
caption_state s_snap_state = caption_state::off;

void copy_state(const tally_state *tally, caption_state state, void *)
{
    s_snap_state = state;
    s_snap = tally != nullptr ? *tally : tally_state();
}

}  // namespace

void tally_view_build(int pane, lv_obj_t *box, int slot, int w, int h)
{
    if (pane < 0 || pane >= kFeedPanes) {
        return;
    }
    TPane &p = s_p[pane];
    p = TPane();
    p.slot = slot;

    p.fill = ppv::plain_box(box);
    lv_obj_set_pos(p.fill, 0, kCaptionHeaderH);
    lv_obj_set_size(p.fill, w, h - kCaptionHeaderH);
    lv_obj_set_style_bg_opa(p.fill, LV_OPA_COVER, 0);
    lv_obj_set_style_bg_color(p.fill, ppv::hex(tally_colour(tally_shows::offline)), 0);

    p.word = ppv::text(p.fill, &RELAY_UI_FONT_ALERT, 0xFFFFFF);
    lv_obj_set_width(p.word, w);
    lv_obj_set_style_text_align(p.word, LV_TEXT_ALIGN_CENTER, 0);
    lv_obj_align(p.word, LV_ALIGN_CENTER, 0, -ui_px(30));
    lv_label_set_text(p.word, "");

    p.name = ppv::text(p.fill, &RELAY_UI_FONT_LARGE, 0xFFFFFF);
    lv_obj_set_width(p.name, w);
    lv_obj_set_style_text_align(p.name, LV_TEXT_ALIGN_CENTER, 0);
    lv_obj_align(p.name, LV_ALIGN_CENTER, 0, ui_px(40));
    lv_label_set_text(p.name, "");

    p.built = true;
    tally_view_tick(pane);
}

void tally_view_tick(int pane)
{
    if (pane < 0 || pane >= kFeedPanes || !s_p[pane].built) {
        return;
    }
    TPane &p = s_p[pane];
    captions_read_tally(p.slot, copy_state, nullptr);
    p.shows = tally_show(s_snap, s_snap_state == caption_state::connected);
    const lv_color_t colour = ppv::hex(tally_colour(p.shows));
    if (!lv_color_eq(lv_obj_get_style_bg_color(p.fill, 0), colour)) {
        lv_obj_set_style_bg_color(p.fill, colour, 0);
    }
    ppv::set_text(p.word, tally_words(p.shows));
    ppv::set_text(p.name, s_snap.name);
}

void tally_view_teardown()
{
    for (TPane &p : s_p) {
        p.built = false;   // the objects go with the screen
    }
}

void tally_view_report()
{
    for (int i = 0; i < kFeedPanes; ++i) {
        if (s_p[i].built) {
            ESP_LOGI(TAG, "view: report: pane %d tally, %s", i + 1, tally_words(s_p[i].shows));
        }
    }
}
