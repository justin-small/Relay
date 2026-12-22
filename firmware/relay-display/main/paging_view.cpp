// The Parent paging view on the glass. `paging_view.h` says what it shows; the rules are in `paging_format.h`.

#include "paging_view.h"

#include <cstdio>
#include <cstring>

#include "caption_view_format.h"
#include "esp_log.h"
#include "pane_tag.h"
#include "pp_view_util.h"
#include "sdkconfig.h"
#include "ui_fonts.h"
#include "ui_scale.h"

#if CONFIG_RELAY_PAGING

#include "esp_heap_caps.h"
#include "paging_client.h"

namespace {

const char *TAG = "view";

constexpr uint32_t kBgHex = 0x101010;
constexpr uint32_t kRowHex = 0x2E2E2E;
constexpr uint32_t kPagedHex = 0x1F4E8C;
constexpr uint32_t kDimHex = 0x9C9C9C;
constexpr int kPad = kCaptionPadX;
constexpr int kGap = ui_px(10);
constexpr int kRowH = ui_px(96);
constexpr int kNoteH = ui_px(34);
constexpr uint32_t kMessageMs = 5000;

struct PPane {
    bool built = false;
    int w = 0;
    int h = 0;
    lv_obj_t *box = nullptr;
    lv_obj_t *list = nullptr;
    lv_obj_t *note = nullptr;
    lv_obj_t *confirm = nullptr;   // the "page this parent?" card, while it is up
    uint32_t revision = 0;
    paging_state *shown = nullptr;   // what the list was built from; kept for the pane's taps
    char asked[kPagingIdBytes] = {};
    char asked_name[kPagingNameBytes] = {};
    char message[kPagingNoteBytes] = {};
    uint32_t message_at = 0;
};

PPane s_p[kFeedPanes];

// A tap carries the pane and an index (`pane_tag.h`).
void *tag(int pane, int index)
{
    return reinterpret_cast<void *>(pane_tag(pane, index));
}

// The tapped pane, or nullptr when the tag names none or the pane has no list to act on.
PPane *tagged(lv_event_t *e, int *index)
{
    const intptr_t v = reinterpret_cast<intptr_t>(lv_event_get_user_data(e));
    *index = pane_tag_index(v);
    const int pane = pane_tag_pane(v);
    return pane >= 0 && s_p[pane].shown != nullptr ? &s_p[pane] : nullptr;
}

void close_confirm(PPane &p)
{
    if (p.confirm != nullptr) {
        // Async: this is called from a tap on one of its own buttons.
        lv_obj_delete_async(p.confirm);
        p.confirm = nullptr;
    }
}

lv_obj_t *button(lv_obj_t *parent, const char *words, uint32_t colour, lv_event_cb_t cb, void *data)
{
    lv_obj_t *b = lv_button_create(parent);
    lv_obj_set_style_bg_color(b, ppv::hex(colour), 0);
    lv_obj_set_style_radius(b, ui_px(8), 0);
    lv_obj_set_style_shadow_width(b, 0, 0);
    lv_obj_add_event_cb(b, cb, LV_EVENT_CLICKED, data);
    lv_obj_t *l = ppv::text(b, &RELAY_UI_FONT_MEDIUM, 0xFFFFFF);
    lv_label_set_text(l, words);
    lv_obj_center(l);
    return b;
}

void on_yes(lv_event_t *e)
{
    int index = 0;
    PPane *p = tagged(e, &index);
    if (p == nullptr) {
        return;
    }
    paging_client_page(p->asked, p->asked_name);
    close_confirm(*p);
}

void on_no(lv_event_t *e)
{
    int index = 0;
    if (PPane *p = tagged(e, &index)) {
        close_confirm(*p);
    }
}

void on_kid(lv_event_t *e)
{
    int index = 0;
    PPane *found = tagged(e, &index);
    if (found == nullptr || found->confirm != nullptr || index >= found->shown->kid_count) {
        return;
    }
    PPane &p = *found;
    const paging_kid &k = p.shown->kids[index];
    memcpy(p.asked, k.id, sizeof p.asked);
    memcpy(p.asked_name, k.name, sizeof p.asked_name);
    const int pane = static_cast<int>(&p - s_p);

    p.confirm = ppv::plain_box(p.box);
    lv_obj_set_pos(p.confirm, 0, kCaptionHeaderH);
    lv_obj_set_size(p.confirm, p.w, p.h - kCaptionHeaderH);
    lv_obj_set_style_bg_color(p.confirm, ppv::hex(kBgHex), 0);
    lv_obj_set_style_bg_opa(p.confirm, LV_OPA_COVER, 0);
    lv_obj_add_flag(p.confirm, LV_OBJ_FLAG_CLICKABLE);   // nothing under it takes a tap

    lv_obj_t *words = ppv::text(p.confirm, &RELAY_UI_FONT_LARGE, 0xFFFFFF);
    lv_obj_set_width(words, p.w - 2 * kPad);
    lv_label_set_long_mode(words, LV_LABEL_LONG_WRAP);
    lv_obj_set_style_text_align(words, LV_TEXT_ALIGN_CENTER, 0);
    lv_label_set_text_fmt(words, "Page the parent of\n%s (%s)?", k.name, k.code);
    lv_obj_align(words, LV_ALIGN_CENTER, 0, -ui_px(80));

    const int bw = (p.w - 3 * kPad) / 2;
    lv_obj_t *no = button(p.confirm, "Cancel", kRowHex, on_no, tag(pane, 0));
    lv_obj_set_size(no, bw, kRowH);
    lv_obj_align(no, LV_ALIGN_CENTER, -(bw + kPad) / 2, ui_px(80));
    lv_obj_t *yes = button(p.confirm, "Page", kPagedHex, on_yes, tag(pane, 0));
    lv_obj_set_size(yes, bw, kRowH);
    lv_obj_align(yes, LV_ALIGN_CENTER, (bw + kPad) / 2, ui_px(80));
}

void on_arrived(lv_event_t *e)
{
    int index = 0;
    const PPane *p = tagged(e, &index);
    if (p != nullptr && index < p->shown->page_count) {
        paging_client_arrived(p->shown->pages[index].id, p->shown->pages[index].code);
    }
}

void on_pair_again(lv_event_t *)
{
    paging_client_pair_again();
}

lv_obj_t *line(PPane &p, const lv_font_t *font, uint32_t colour, const char *words)
{
    lv_obj_t *l = ppv::text(p.list, font, colour);
    lv_obj_set_width(l, p.w - 2 * kPad);
    lv_label_set_long_mode(l, LV_LABEL_LONG_WRAP);
    lv_label_set_text(l, words);
    return l;
}

lv_obj_t *row(PPane &p, uint32_t colour)
{
    lv_obj_t *r = ppv::plain_box(p.list);
    lv_obj_set_size(r, p.w - 2 * kPad, kRowH);
    lv_obj_set_style_bg_color(r, ppv::hex(colour), 0);
    lv_obj_set_style_bg_opa(r, LV_OPA_COVER, 0);
    lv_obj_set_style_radius(r, ui_px(8), 0);
    return r;
}

void build_list(PPane &p)
{
    const paging_state &s = *p.shown;
    const int pane = static_cast<int>(&p - s_p);
    const int32_t scrolled = lv_obj_get_scroll_y(p.list);
    lv_obj_clean(p.list);
    const char *idle = paging_idle_text(s.phase);
    if (idle != nullptr) {
        close_confirm(p);
        line(p, &RELAY_UI_FONT_MEDIUM, kDimHex, idle);
        if (s.phase == paging_phase::pair) {
            line(p, &RELAY_UI_FONT_ALERT, 0xFFFFFF, s.pair_code);
        }
        if (s.phase == paging_phase::cert_changed) {
            lv_obj_t *b = button(p.list, "Pair again", kPagedHex, on_pair_again, nullptr);
            lv_obj_set_size(b, p.w / 2, kRowH);
        }
        return;
    }
    if (s.note[0] != '\0') {
        line(p, &RELAY_UI_FONT_SMALL, 0xFFB020, s.note);
    }
    if (s.page_count > 0) {
        line(p, &RELAY_UI_FONT_MEDIUM, 0xFFFFFF, "Paged now");
        for (int i = 0; i < s.page_count; ++i) {
            const paging_page &g = s.pages[i];
            lv_obj_t *r = row(p, kPagedHex);
            lv_obj_t *what = ppv::text(r, &RELAY_UI_FONT_MEDIUM, 0xFFFFFF);
            lv_label_set_text_fmt(what, "%s\n%s", g.code, paging_status_words(g.status));
            lv_obj_align(what, LV_ALIGN_LEFT_MID, kPad, 0);
            lv_obj_t *b = button(r, "Parent arrived", kRowHex, on_arrived, tag(pane, i));
            lv_obj_set_size(b, ui_px(300), kRowH - 2 * kGap);
            lv_obj_align(b, LV_ALIGN_RIGHT_MID, -kGap, 0);
        }
    }
    line(p, &RELAY_UI_FONT_MEDIUM, 0xFFFFFF, s.room[0] != '\0' ? s.room : "Checked in");
    if (s.kid_count == 0) {
        line(p, &RELAY_UI_FONT_SMALL, kDimHex, "Nobody is checked in to this room");
    }
    for (int i = 0; i < s.kid_count; ++i) {
        const paging_kid &k = s.kids[i];
        lv_obj_t *r = row(p, k.paged ? kPagedHex : kRowHex);
        lv_obj_add_flag(r, LV_OBJ_FLAG_CLICKABLE);
        lv_obj_add_event_cb(r, on_kid, LV_EVENT_CLICKED, tag(pane, i));
        lv_obj_t *name = ppv::text(r, &RELAY_UI_FONT_MEDIUM, 0xFFFFFF);
        lv_label_set_text(name, k.name);
        lv_obj_align(name, LV_ALIGN_LEFT_MID, kPad, 0);
        lv_obj_t *code = ppv::text(r, &RELAY_UI_FONT_MEDIUM, 0xFFFFFF);
        lv_label_set_text(code, k.code);
        lv_obj_align(code, LV_ALIGN_RIGHT_MID, -kPad, 0);
    }
    if (s.more > 0) {
        char words[64];
        snprintf(words, sizeof words, "%d more are not shown: use the room's web page", s.more);
        line(p, &RELAY_UI_FONT_SMALL, kDimHex, words);
    }
    lv_obj_update_layout(p.list);
    lv_obj_scroll_to_y(p.list, scrolled, LV_ANIM_OFF);
}

}  // namespace

void paging_view_build(int pane, lv_obj_t *box, int w, int h)
{
    if (pane < 0 || pane >= kFeedPanes) {
        return;
    }
    PPane &p = s_p[pane];
    paging_state *shown = p.shown;
    p = PPane();
    p.shown = shown != nullptr ? shown
                               : static_cast<paging_state *>(heap_caps_calloc_prefer(
                                     1, sizeof(paging_state), 2, MALLOC_CAP_SPIRAM | MALLOC_CAP_8BIT, MALLOC_CAP_DEFAULT));
    if (p.shown == nullptr) {
        return;
    }
    memset(static_cast<void *>(p.shown), 0, sizeof *p.shown);
    p.box = box;
    p.w = w;
    p.h = h;
    lv_obj_set_style_bg_color(box, ppv::hex(kBgHex), 0);
    lv_obj_set_style_bg_opa(box, LV_OPA_COVER, 0);

    p.list = lv_obj_create(box);
    lv_obj_remove_style_all(p.list);
    lv_obj_set_pos(p.list, kPad, kCaptionHeaderH + ui_px(4));
    lv_obj_set_size(p.list, w - 2 * kPad, h - kCaptionHeaderH - kNoteH - ui_px(4));
    lv_obj_set_flex_flow(p.list, LV_FLEX_FLOW_COLUMN);
    lv_obj_set_style_pad_row(p.list, kGap, 0);
    lv_obj_set_scroll_dir(p.list, LV_DIR_VER);

    p.note = ppv::text(box, &RELAY_UI_FONT_SMALL, 0xFFFFFF);
    lv_obj_set_width(p.note, w - 2 * kPad);
    lv_obj_set_style_text_align(p.note, LV_TEXT_ALIGN_CENTER, 0);
    lv_obj_set_pos(p.note, kPad, h - kNoteH);
    lv_label_set_text(p.note, "");

    p.built = true;
    paging_view_tick(pane, lv_tick_get());
}

void paging_view_tick(int pane, uint32_t now_ms)
{
    if (pane < 0 || pane >= kFeedPanes || !s_p[pane].built) {
        return;
    }
    PPane &p = s_p[pane];
    paging_client_wanted();
    // The list is not rebuilt under a finger: a drag would be lost.
    if (!lv_obj_is_scrolling(p.list)) {
        static paging_state *incoming = static_cast<paging_state *>(heap_caps_calloc_prefer(
            1, sizeof(paging_state), 2, MALLOC_CAP_SPIRAM | MALLOC_CAP_8BIT, MALLOC_CAP_DEFAULT));
        const uint32_t before = p.revision;
        if (incoming != nullptr && paging_client_get(incoming, &p.revision) &&
            (before == 0 || memcmp(incoming, p.shown, sizeof *incoming) != 0)) {
            memcpy(static_cast<void *>(p.shown), incoming, sizeof *incoming);
            build_list(p);
        }
    }
    char message[kPagingNoteBytes];
    paging_client_message(message, sizeof message);
    if (strcmp(message, p.message) != 0) {
        memcpy(p.message, message, sizeof p.message);
        p.message_at = now_ms;
    }
    ppv::set_text(p.note, now_ms - p.message_at < kMessageMs ? p.message : "");
}

void paging_view_teardown()
{
    for (PPane &p : s_p) {
        p.built = false;   // the objects go with the screen
        p.confirm = nullptr;
    }
}

void paging_view_report()
{
    for (int i = 0; i < kFeedPanes; ++i) {
        const PPane &p = s_p[i];
        if (p.built) {
            ESP_LOGI(TAG, "view: report: pane %d paging, phase %d, %d children, %d paged, code [%s]", i + 1,
                     static_cast<int>(p.shown->phase), p.shown->kid_count, p.shown->page_count, p.shown->pair_code);
        }
    }
}

#else

// The 7" panel has no paging: it is not offered there, and a pick an operator sends says why.
void paging_view_build(int, lv_obj_t *box, int w, int)
{
    lv_obj_t *l = ppv::text(box, &RELAY_UI_FONT_MEDIUM, 0x9C9C9C);
    lv_obj_set_width(l, w - 2 * kCaptionPadX);
    lv_label_set_long_mode(l, LV_LABEL_LONG_WRAP);
    lv_obj_set_style_text_align(l, LV_TEXT_ALIGN_CENTER, 0);
    lv_label_set_text(l, "This panel cannot do parent paging");
    lv_obj_center(l);
}

void paging_view_tick(int, uint32_t) {}
void paging_view_teardown() {}
void paging_view_report() {}

#endif  // CONFIG_RELAY_PAGING
