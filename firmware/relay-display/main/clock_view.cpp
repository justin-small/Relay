// The clock view on the glass. `clock_view.h` says what it shows; the rules are in `clock_format.h`.

#include "clock_view.h"

#include <cstdio>
#include <cstring>

#include "caption_view_format.h"
#include "captions.h"
#include "digit_row.h"
#include "esp_log.h"
#include "pp_view_util.h"
#include "ui_fonts.h"
#include "ui_scale.h"

namespace {

const char *TAG = "view";

constexpr uint32_t kBgHex = 0x101010;
constexpr uint32_t kNameHex = 0x8C8C8C;
constexpr uint32_t kIdleHex = 0x5C5C5C;
constexpr int kPad = kCaptionPadX;
constexpr int kNameH = ui_px(30);
constexpr int kRowsMax = 3;

enum class row_kind : uint8_t { time, speaker, next };

struct Row {
    lv_obj_t *box = nullptr;
    lv_obj_t *name = nullptr;
    ppv::digit_row digits;
    row_kind kind = row_kind::time;
};

struct CPane {
    bool built = false;
    int slot = 0;
    int w = 0;
    int area_h = 0;
    lv_obj_t *box = nullptr;
    lv_obj_t *idle = nullptr;
    Row rows[kRowsMax];
    int row_count = 0;
    uint32_t drawn_changes = 0xFFFFFFFF;
};

CPane s_p[kFeedPanes];
clock_state s_snap;   // copied out of the slot under its lock each tick; the LVGL task's own (a few hundred bytes)
caption_state s_snap_state = caption_state::off;

void copy_state(const clock_state *clock, caption_state state, void *)
{
    s_snap_state = state;
    if (clock != nullptr) {
        s_snap = *clock;
    } else {
        clock_clear(&s_snap);
    }
}

void drop_rows(CPane &p)
{
    for (Row &r : p.rows) {
        if (r.box != nullptr) {
            lv_obj_delete(r.box);
        }
        r = Row();
    }
    p.row_count = 0;
}

// The rows are made again when what they show changes, never because a count moved.
void build_rows(CPane &p)
{
    drop_rows(p);
    row_kind kinds[kRowsMax] = {row_kind::time};
    int count = 1;
    if (s_snap.has_speaker) {
        kinds[count++] = row_kind::speaker;
    }
    if (s_snap.has_next) {
        kinds[count++] = row_kind::next;
    }
    const int w = p.w - 2 * kPad;
    const int font = pp_digit_pick(count, "00:00:00", w, p.area_h, kNameH);
    const int row_h = p.area_h / count;
    const int top = kCaptionHeaderH + ui_px(4);
    for (int i = 0; i < count; ++i) {
        Row &r = p.rows[i];
        r.kind = kinds[i];
        r.box = ppv::plain_box(p.box);
        lv_obj_set_pos(r.box, kPad, top + i * row_h);
        lv_obj_set_size(r.box, w, row_h);
        r.name = ppv::text(r.box, &RELAY_UI_FONT_SMALL, kNameHex);
        lv_obj_set_width(r.name, w);
        lv_label_set_long_mode(r.name, LV_LABEL_LONG_DOT);
        lv_obj_set_style_text_align(r.name, LV_TEXT_ALIGN_CENTER, 0);
        lv_obj_set_pos(r.name, 0, ui_px(4));
        lv_label_set_text(r.name, "");
        r.digits.build(r.box, font, w, kNameH + (row_h - kNameH - kPpDigitFont[font].line) / 2);
    }
    p.row_count = count;
}

// One row for the time it is now. Nothing is set to what it already is.
void draw_row(Row &r, uint32_t now_ms, bool stale)
{
    char name[kClockNameBytes + 40];
    char digits[16] = {};
    uint32_t rgb = pp_level_hex(pp_level::ok, true, stale);
    if (r.kind == row_kind::time) {
        // The time of day stays right with Relay gone: it is the panel's own count.
        const bool pm = clock_time_text(s_snap, now_ms, digits, sizeof digits);
        snprintf(name, sizeof name, "%s", pm ? "PM" : "AM");
        rgb = 0xFFFFFF;
    } else if (r.kind == row_kind::speaker) {
        const int32_t secs = clock_speaker_s(s_snap, now_ms);
        const pp_level level = clock_speaker_level(s_snap, secs);
        pp_timer_format(secs, digits, sizeof digits);
        snprintf(name, sizeof name, "%s  -  %s", s_snap.title[0] != '\0' ? s_snap.title : "Speaker",
                 stale ? "not updating" : level == pp_level::over ? "over time" : "time left");
        rgb = pp_level_hex(level, true, stale);
    } else {
        const int64_t left = clock_countdown_s(s_snap, now_ms);
        const char *what = s_snap.next_name[0] != '\0' ? s_snap.next_name : "Next service";
        if (left < kClockCountdownMax) {
            pp_timer_format(static_cast<int32_t>(left), digits, sizeof digits);
            snprintf(name, sizeof name, "%s  -  %s", what, stale ? "not updating" : "starts in");
        } else {
            char far[24];
            clock_far_words(left, far, sizeof far);
            snprintf(name, sizeof name, "%s  -  %s", what, far);
        }
    }
    ppv::set_text(r.name, name);
    r.digits.show(digits);
    r.digits.colour(rgb);
}

}  // namespace

void clock_view_build(int pane, lv_obj_t *box, int slot, int w, int h)
{
    if (pane < 0 || pane >= kFeedPanes) {
        return;
    }
    CPane &p = s_p[pane];
    p = CPane();
    p.slot = slot;
    p.w = w;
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
    clock_view_tick(pane, lv_tick_get());
}

void clock_view_tick(int pane, uint32_t now_ms)
{
    if (pane < 0 || pane >= kFeedPanes || !s_p[pane].built) {
        return;
    }
    CPane &p = s_p[pane];
    captions_read_clock(p.slot, copy_state, nullptr);
    const char *idle = clock_idle_text(s_snap, s_snap_state == caption_state::feed_refused,
                                       s_snap_state == caption_state::relay_not_running);
    if (idle != nullptr) {
        if (p.row_count > 0) {
            drop_rows(p);
        }
        p.drawn_changes = 0xFFFFFFFF;
        ppv::set_text(p.idle, idle);
        ppv::set_shown(p.idle, true);
        return;
    }
    ppv::set_shown(p.idle, false);
    if (p.row_count == 0 || s_snap.changes != p.drawn_changes) {
        p.drawn_changes = s_snap.changes;
        build_rows(p);
    }
    const bool stale = clock_stale(s_snap, now_ms) || s_snap_state != caption_state::connected;
    for (int i = 0; i < p.row_count; ++i) {
        draw_row(p.rows[i], now_ms, stale);
    }
}

void clock_view_teardown()
{
    for (CPane &p : s_p) {
        p.built = false;
        for (Row &r : p.rows) {
            r = Row();   // the objects go with the screen
        }
        p.row_count = 0;
    }
}

void clock_view_report()
{
    for (int i = 0; i < kFeedPanes; ++i) {
        if (s_p[i].built) {
            ESP_LOGI(TAG, "view: report: pane %d clock, %d rows", i + 1, s_p[i].row_count);
        }
    }
}
