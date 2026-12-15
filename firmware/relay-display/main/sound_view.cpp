// The Sound view on the glass. `sound_view.h` says what it shows; the rules are in `sound_format.h`.

#include "sound_view.h"

#include <cstdio>
#include <new>

#include "caption_view_format.h"
#include "captions.h"
#include "digit_row.h"
#include "esp_heap_caps.h"
#include "esp_log.h"
#include "pp_view_util.h"
#include "sound_format.h"
#include "ui_fonts.h"
#include "ui_scale.h"

namespace {

const char *TAG = "view";

constexpr uint32_t kBgHex = 0x101010;
constexpr uint32_t kNameHex = 0x8C8C8C;
constexpr uint32_t kDownHex = 0xE08A3C;
constexpr uint32_t kIdleHex = 0x5C5C5C;
constexpr uint32_t kTextHex = 0xFFFFFF;
constexpr uint32_t kPlainBarHex = 0x7FB2FF;
constexpr uint32_t kOkHex = 0x22C55E;
constexpr uint32_t kWarnHex = 0xF59E0B;
constexpr uint32_t kOverHex = 0xDC2626;
constexpr int kPad = kCaptionPadX;
constexpr int kLineH = ui_px(30);
constexpr int kColumns = 3;       // A, C, Leq
constexpr int kTicks = 10;        // the frequencies named under the spectrum: every third band from 31.5 Hz
const char *const kTickText[kTicks] = {"31", "63", "125", "250", "500", "1k", "2k", "4k", "8k", "16k"};

struct SPane {
    int slot = 0;
    int bars_h = 0;
    lv_obj_t *idle = nullptr;
    lv_obj_t *body = nullptr;           // everything but the idle words
    lv_obj_t *name = nullptr;
    lv_obj_t *note = nullptr;
    lv_obj_t *unit[kColumns] = {};
    ppv::digit_row digits[kColumns];
    lv_obj_t *bar[kSoundBands] = {};
    int bar_px[kSoundBands] = {};       // what each bar is drawn at, so it is only moved on change
    uint32_t bar_hex[kSoundBands] = {};
    sound_reading shown = {};           // copied out of the slot under its lock when it changed
    int count = 0;
    int index = 0;
    uint32_t changes = 0;
    caption_state state = caption_state::off;
    bool drawn = false;
    const char *idle_words = nullptr;
    bool tapped = false;
};

// Made when a pane shows the view and freed when it goes.
SPane *s_p[kFeedPanes];
// The meter a tap chose for each pane, kept across rebuilds (a rotation, a layout). Empty: Relay's default.
char s_chosen[kFeedPanes][kSoundIdBytes];

void copy_state(const sound_state *sound, caption_state state, void *ctx)
{
    const int pane = static_cast<int>(reinterpret_cast<intptr_t>(ctx));
    SPane &p = *s_p[pane];
    const uint32_t changes = sound != nullptr ? sound->changes : 0;
    if (p.drawn && !p.tapped && changes == p.changes && state == p.state) {
        return;
    }
    p.drawn = false;
    p.changes = changes;
    p.state = state;
    p.idle_words = sound_idle_text(sound != nullptr ? *sound : sound_state(), state == caption_state::feed_refused,
                                   state == caption_state::relay_not_running);
    if (p.idle_words != nullptr) {
        p.count = 0;
        return;
    }
    p.count = sound->count;
    p.index = sound_index(*sound, s_chosen[pane]);
    p.shown = sound->items[p.index];
}

// A tap shows the next meter.
void next_source(const sound_state *sound, caption_state, void *ctx)
{
    const int pane = static_cast<int>(reinterpret_cast<intptr_t>(ctx));
    if (sound == nullptr || sound->count < 2) {
        return;
    }
    const int next = (sound_index(*sound, s_chosen[pane]) + 1) % sound->count;
    snprintf(s_chosen[pane], sizeof s_chosen[pane], "%s", sound->items[next].id);
    s_p[pane]->tapped = true;
}

void on_tap(lv_event_t *e)
{
    const int pane = static_cast<int>(reinterpret_cast<intptr_t>(lv_event_get_user_data(e)));
    if (s_p[pane] != nullptr) {
        captions_read_sound(s_p[pane]->slot, next_source, reinterpret_cast<void *>(static_cast<intptr_t>(pane)));
    }
}

lv_obj_t *line(lv_obj_t *parent, const lv_font_t *font, uint32_t hex, int x, int y, int w)
{
    lv_obj_t *l = ppv::text(parent, font, hex);
    lv_obj_set_width(l, w);
    lv_label_set_long_mode(l, LV_LABEL_LONG_DOT);
    lv_obj_set_style_text_align(l, LV_TEXT_ALIGN_CENTER, 0);
    lv_obj_set_pos(l, x, y);
    lv_label_set_text(l, "");
    return l;
}

uint32_t level_hex(sound_level level, uint32_t plain)
{
    switch (level) {
    case sound_level::ok: return kOkHex;
    case sound_level::warn: return kWarnHex;
    case sound_level::over: return kOverHex;
    case sound_level::plain: break;
    }
    return plain;
}

void draw(SPane &p)
{
    const sound_reading &r = p.shown;
    const bool spl = sound_is_spl(r);
    const bool stale = p.state != caption_state::connected;

    char name[kSoundLabelBytes + 48];
    int n = snprintf(name, sizeof name, "%s", r.label[0] != '\0' ? r.label : "Sound");
    if (p.count > 1 && n >= 0 && n < static_cast<int>(sizeof name)) {
        n += snprintf(name + n, sizeof name - n, "  %d of %d, tap for the next", p.index + 1, p.count);
    }
    if (stale && n >= 0 && n < static_cast<int>(sizeof name)) {
        snprintf(name + n, sizeof name - n, "  -  not updating");
    }
    ppv::set_text(p.name, name);
    ppv::set_colour(p.name, stale ? kDownHex : kNameHex);
    ppv::set_text(p.note, sound_note(r));

    const char *units[kColumns] = {spl ? "dBA SPL" : "A, relative", spl ? "dBC SPL" : "C, relative",
                                   spl ? "Leq(A) 1 min, SPL" : "A average 1 min"};
    const int16_t values[kColumns] = {r.a, r.c, r.leq};
    for (int i = 0; i < kColumns; ++i) {
        const int16_t db = r.ok ? values[i] : kSoundNone;
        char text[8];
        sound_db_text(db, text, sizeof text);
        ppv::set_text(p.unit[i], units[i]);
        p.digits[i].show(text);
        // The thresholds are for A-weighted levels: C is left white.
        p.digits[i].colour(i == 1 ? kTextHex : level_hex(sound_level_of(r, db), kTextHex));
    }

    for (int i = 0; i < kSoundBands; ++i) {
        const bool on = r.ok && r.has_bands;
        const int px = on ? p.bars_h * sound_bar_permille(r.bands[i]) / 1000 : 0;
        const uint32_t hex = level_hex(sound_level_of(r, on ? r.bands[i] : kSoundNone), kPlainBarHex);
        if (px != p.bar_px[i]) {
            p.bar_px[i] = px;
            lv_obj_set_height(p.bar[i], px);
            lv_obj_set_y(p.bar[i], p.bars_h - px);
        }
        if (hex != p.bar_hex[i]) {
            p.bar_hex[i] = hex;
            lv_obj_set_style_bg_color(p.bar[i], ppv::hex(hex), 0);
        }
    }
}

void release(int pane)
{
    if (s_p[pane] != nullptr) {
        s_p[pane]->~SPane();
        heap_caps_free(s_p[pane]);
        s_p[pane] = nullptr;
    }
}

}  // namespace

void sound_view_build(int pane, lv_obj_t *box, int slot, int w, int h)
{
    if (pane < 0 || pane >= kFeedPanes) {
        return;
    }
    release(pane);
    void *mem = heap_caps_malloc_prefer(sizeof(SPane), 2, MALLOC_CAP_SPIRAM | MALLOC_CAP_8BIT, MALLOC_CAP_DEFAULT);
    if (mem == nullptr) {
        ESP_LOGE(TAG, "view: no memory for the sound view");
        return;
    }
    SPane &p = *new (mem) SPane();
    s_p[pane] = &p;
    p.slot = slot;
    lv_obj_set_style_bg_color(box, ppv::hex(kBgHex), 0);
    lv_obj_set_style_bg_opa(box, LV_OPA_COVER, 0);

    const int top = kCaptionHeaderH + ui_px(4);
    const int bw = w - 2 * kPad;
    const int bh = h - top - ui_px(8);
    p.body = ppv::plain_box(box);
    lv_obj_set_pos(p.body, kPad, top);
    lv_obj_set_size(p.body, bw, bh);
    p.name = line(p.body, &RELAY_UI_FONT_SMALL, kNameHex, 0, 0, bw);

    // Three numbers across, each under what it is, in the upper part.
    const int column = bw / kColumns;
    const int digits_h = bh * 2 / 5 - 2 * kLineH;
    const int font = pp_digit_pick(1, "888", column, digits_h, 0);
    const int digits_line = kPpDigitFont[font].line;
    for (int i = 0; i < kColumns; ++i) {
        p.unit[i] = line(p.body, &RELAY_UI_FONT_SMALL, kNameHex, i * column, kLineH, column);
        lv_obj_t *cell = ppv::plain_box(p.body);
        lv_obj_set_pos(cell, i * column, 2 * kLineH);
        lv_obj_set_size(cell, column, digits_line);
        p.digits[i].build(cell, font, column, 0);
    }

    // The spectrum takes what is left, with the frequencies and the note under it.
    const int bars_top = 2 * kLineH + digits_line + ui_px(8);
    p.bars_h = bh - bars_top - 2 * kLineH;
    p.bars_h = p.bars_h > 0 ? p.bars_h : 0;
    lv_obj_t *bars = ppv::plain_box(p.body);
    lv_obj_set_pos(bars, 0, bars_top);
    lv_obj_set_size(bars, bw, p.bars_h);
    const int step = bw / kSoundBands;
    const int left = (bw - step * kSoundBands) / 2;
    for (int i = 0; i < kSoundBands; ++i) {
        p.bar[i] = ppv::plain_box(bars);
        lv_obj_set_pos(p.bar[i], left + i * step + 1, p.bars_h);
        lv_obj_set_size(p.bar[i], step > 3 ? step - 3 : 1, 0);
        lv_obj_set_style_bg_opa(p.bar[i], LV_OPA_COVER, 0);
    }
    const int every = step * 3 >= ui_px(48) ? 1 : 2;   // a narrow pane names every other one
    for (int t = 0; t < kTicks; t += every) {
        const int band = 2 + 3 * t;
        lv_obj_t *l = line(p.body, &RELAY_UI_FONT_SMALL, kNameHex, left + band * step - step, bars_top + p.bars_h, 3 * step);
        lv_label_set_text(l, kTickText[t]);
    }
    p.note = line(p.body, &RELAY_UI_FONT_SMALL, kDownHex, 0, bh - kLineH, bw);

    lv_obj_t *tap = ppv::plain_box(p.body);
    lv_obj_set_size(tap, bw, bh);
    lv_obj_add_flag(tap, LV_OBJ_FLAG_CLICKABLE);
    lv_obj_add_event_cb(tap, on_tap, LV_EVENT_CLICKED, reinterpret_cast<void *>(static_cast<intptr_t>(pane)));

    p.idle = ppv::text(box, &RELAY_UI_FONT_MEDIUM, kIdleHex);
    lv_obj_set_width(p.idle, bw);
    lv_label_set_long_mode(p.idle, LV_LABEL_LONG_WRAP);
    lv_obj_set_style_text_align(p.idle, LV_TEXT_ALIGN_CENTER, 0);
    lv_obj_align(p.idle, LV_ALIGN_CENTER, 0, kCaptionHeaderH / 2);
    lv_label_set_text(p.idle, "");

    sound_view_tick(pane);
}

void sound_view_tick(int pane)
{
    if (pane < 0 || pane >= kFeedPanes || s_p[pane] == nullptr) {
        return;
    }
    SPane &p = *s_p[pane];
    captions_read_sound(p.slot, copy_state, reinterpret_cast<void *>(static_cast<intptr_t>(pane)));
    // Nothing to redraw until the meter, the connection or a tap says something new.
    if (p.drawn) {
        return;
    }
    p.drawn = true;
    p.tapped = false;
    ppv::set_shown(p.idle, p.idle_words != nullptr);
    ppv::set_shown(p.body, p.idle_words == nullptr);
    if (p.idle_words != nullptr) {
        ppv::set_text(p.idle, p.idle_words);
        return;
    }
    draw(p);
}

void sound_view_teardown()
{
    for (int i = 0; i < kFeedPanes; ++i) {
        release(i);   // the objects go with the screen
    }
}

void sound_view_report()
{
    for (int i = 0; i < kFeedPanes; ++i) {
        if (s_p[i] == nullptr) {
            continue;
        }
        const SPane &p = *s_p[i];
        if (p.idle_words != nullptr) {
            ESP_LOGI(TAG, "view: report: pane %d sound idle", i + 1);
            continue;
        }
        const sound_reading &r = p.shown;
        char a[8], c[8], leq[8];
        sound_db_text(r.ok ? r.a : kSoundNone, a, sizeof a);
        sound_db_text(r.ok ? r.c : kSoundNone, c, sizeof c);
        sound_db_text(r.ok ? r.leq : kSoundNone, leq, sizeof leq);
        int bars = 0;
        for (int px : p.bar_px) {
            bars += px > 0 ? 1 : 0;
        }
        ESP_LOGI(TAG, "view: report: pane %d sound %s: A %s C %s Leq %s %s, %d bars, %d of %d", i + 1, r.label, a, c, leq,
                 sound_is_spl(r) ? "SPL" : "relative", bars, p.index + 1, p.count);
    }
}
