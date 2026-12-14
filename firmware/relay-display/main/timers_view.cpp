// ProPresenter's timers on the glass. `timers_view.h` says what it shows; the rules are in `pp_format.h`.

#include "timers_view.h"

#include <cstdio>
#include <cstring>

#include "caption_view_format.h"
#include "captions.h"
#include "digit_row.h"
#include "esp_log.h"
#include "pp_view_util.h"
#include "service_format.h"
#include "ui_fonts.h"
#include "ui_scale.h"

namespace {

const char *TAG = "view";

constexpr uint32_t kBgHex = 0x101010;
constexpr uint32_t kNameHex = 0x8C8C8C;
constexpr uint32_t kIdleHex = 0x5C5C5C;
constexpr int kPad = kCaptionPadX;
constexpr int kNameH = ui_px(30);
struct Row {
    lv_obj_t *box = nullptr;
    lv_obj_t *name = nullptr;
    ppv::digit_row digits;
    bool stale = false;
};

struct TPane {
    bool built = false;
    int slot = 0;
    int w = 0;
    int h = 0;
    int area_h = 0;
    lv_obj_t *box = nullptr;
    lv_obj_t *idle = nullptr;
    Row rows[kPpTimersMax];
    int row_count = 0;
    int font = 0;                 // an index into kPpDigitFont
    uint32_t drawn_changes = 0xFFFFFFFF;
    caption_state drawn_state = caption_state::off;
    bool drawn = false;
    bool rows_up = false;
};

TPane s_p[kFeedPanes];
timers_state s_snap;   // copied out of the slot under its lock each tick; the LVGL task's own (a few hundred bytes)
caption_state s_snap_state = caption_state::off;

void copy_state(const timers_state *timers, caption_state state, void *)
{
    s_snap_state = state;
    if (timers != nullptr) {
        s_snap = *timers;
    } else {
        timers_clear(&s_snap);
    }
}

void set_ascii(lv_obj_t *label, const char *s)
{
    char out[96];
    service_ascii(s, out, sizeof out);
    ppv::set_text(label, out);
}

// The rows are made again when the timers themselves change (one added or renamed, one started or stopped, the
// thresholds), never because a count moved.
void build_rows(TPane &p)
{
    for (Row &r : p.rows) {
        if (r.box != nullptr) {
            lv_obj_delete(r.box);
        }
        r = Row();
    }
    p.row_count = s_snap.count;
    if (p.row_count == 0) {
        return;
    }
    const int w = p.w - 2 * kPad;
    p.font = pp_digit_pick(p.row_count, pp_timers_sample(s_snap), w, p.area_h, kNameH);
    const pp_digit_font &f = kPpDigitFont[p.font];
    const int row_h = p.area_h / p.row_count;
    const int top = kCaptionHeaderH + ui_px(4);
    for (int i = 0; i < p.row_count; ++i) {
        Row &r = p.rows[i];
        r.box = ppv::plain_box(p.box);
        lv_obj_set_pos(r.box, kPad, top + i * row_h);
        lv_obj_set_size(r.box, w, row_h);
        r.name = ppv::text(r.box, &RELAY_UI_FONT_SMALL, kNameHex);
        lv_obj_set_width(r.name, w);
        lv_label_set_long_mode(r.name, LV_LABEL_LONG_DOT);
        lv_obj_set_style_text_align(r.name, LV_TEXT_ALIGN_CENTER, 0);
        lv_obj_set_pos(r.name, 0, ui_px(4));
        lv_label_set_text(r.name, "");
        r.digits.build(r.box, p.font, w, kNameH + (row_h - kNameH - f.line) / 2);
    }
}

// One row, for the time it is now: the digit that changed, and the colour if that did.
void draw_row(TPane &p, int i, uint32_t now_ms, bool stale)
{
    Row &r = p.rows[i];
    const pp_timer &t = s_snap.timers[i];
    const int32_t secs = pp_timer_seconds(t, s_snap.at_ms, now_ms);
    char text[ppv::kDigitCells + 4];
    pp_timer_format(secs, text, sizeof text);
    r.digits.show(text);
    const pp_level level = pp_timer_level(t, secs, s_snap.amber_s, s_snap.red_s);
    r.digits.colour(pp_level_hex(level, pp_timer_counting(t.state), stale));
    r.stale = stale;
}

// The name and the words for the state. These change only when the rows do, or when Relay goes quiet.
void draw_names(TPane &p, bool stale)
{
    for (int i = 0; i < p.row_count; ++i) {
        const pp_timer &t = s_snap.timers[i];
        char line[kPpTimerNameBytes + 40];
        snprintf(line, sizeof line, "%s  -  %s", t.name[0] != '\0' ? t.name : "Timer",
                 stale ? "not updating" : pp_timer_state_words(t.state, t.down));
        set_ascii(p.rows[i].name, line);
    }
}

}  // namespace

void timers_view_build(int pane, lv_obj_t *box, int slot, int w, int h)
{
    if (pane < 0 || pane >= kFeedPanes) {
        return;
    }
    TPane &p = s_p[pane];
    p = TPane();
    p.slot = slot;
    p.w = w;
    p.h = h;
    p.box = box;
    lv_obj_set_style_bg_color(box, ppv::hex(kBgHex), 0);
    lv_obj_set_style_bg_opa(box, LV_OPA_COVER, 0);
    p.area_h = h - kCaptionHeaderH - ui_px(12);

    p.idle = ppv::text(box, &RELAY_UI_FONT_MEDIUM, kIdleHex);
    lv_obj_set_width(p.idle, w - 2 * kPad);
    lv_label_set_long_mode(p.idle, LV_LABEL_LONG_WRAP);
    lv_obj_set_style_text_align(p.idle, LV_TEXT_ALIGN_CENTER, 0);
    lv_obj_align(p.idle, LV_ALIGN_CENTER, 0, kCaptionHeaderH / 2);
    lv_label_set_text(p.idle, "");

    p.built = true;
    timers_view_tick(pane, lv_tick_get());
}

void timers_view_tick(int pane, uint32_t now_ms)
{
    if (pane < 0 || pane >= kFeedPanes || !s_p[pane].built) {
        return;
    }
    TPane &p = s_p[pane];
    // The state is copied every tick, not only when the slot's revision moves: a repeat from Relay re-anchors the
    // count without announcing itself, and the count must follow it. The copy is a few hundred bytes; nothing is
    // drawn unless something shown differs.
    captions_read_timers(p.slot, copy_state, nullptr);
    const bool refused = s_snap_state == caption_state::feed_refused;
    const bool relay_down = s_snap_state == caption_state::relay_not_running;
    const char *idle = timers_idle_text(s_snap, refused, relay_down);
    const bool structure = !p.drawn || s_snap.changes != p.drawn_changes || s_snap_state != p.drawn_state;
    // Relay not being heard from, or the connection not up: the counts are no longer believed.
    const bool stale = s_snap.known && (pp_timers_stale(s_snap.at_ms, now_ms) ||
                                        s_snap_state != caption_state::connected);
    if (structure) {
        p.drawn = true;
        p.drawn_changes = s_snap.changes;
        p.drawn_state = s_snap_state;
        if (idle != nullptr) {
            for (Row &r : p.rows) {
                if (r.box != nullptr) {
                    lv_obj_delete(r.box);
                }
                r = Row();
            }
            p.row_count = 0;
            ppv::set_text(p.idle, idle);
            ppv::set_shown(p.idle, true);
            p.rows_up = false;
            return;
        }
        ppv::set_shown(p.idle, false);
        build_rows(p);
        p.rows_up = true;
        // Every row's words and digits are drawn the first time below.
        for (int i = 0; i < p.row_count; ++i) {
            p.rows[i].stale = !stale;   // differs from `stale`, so the words are made once
        }
    }
    if (idle != nullptr || !p.rows_up) {
        return;
    }
    // The words (name, state) change with the rows, and when the connection goes quiet or comes back.
    bool words_due = false;
    for (int i = 0; i < p.row_count; ++i) {
        words_due = words_due || p.rows[i].stale != stale || structure;
    }
    if (words_due) {
        draw_names(p, stale);
    }
    for (int i = 0; i < p.row_count; ++i) {
        draw_row(p, i, now_ms, stale);
    }
}

void timers_view_teardown()
{
    for (TPane &p : s_p) {
        p.built = false;
        for (Row &r : p.rows) {
            r = Row();   // the objects go with the screen
        }
        p.row_count = 0;
    }
}

void timers_view_report()
{
    for (int i = 0; i < kFeedPanes; ++i) {
        if (s_p[i].built) {
            ESP_LOGI(TAG, "view: report: pane %d timers, %d shown", i + 1, s_p[i].row_count);
        }
    }
}
