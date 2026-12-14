// The sound desk views on the glass. `desk_view.h` says what they show; the rules are in `desk_format.h`.

#include "desk_view.h"

#include <cstdio>

#include "caption_view_format.h"
#include "captions.h"
#include "desk_format.h"
#include "esp_log.h"
#include "pp_view_util.h"
#include "ui_fonts.h"
#include "ui_scale.h"

namespace {

const char *TAG = "view";

constexpr uint32_t kBgHex = 0x101010;
constexpr uint32_t kBarHex = 0x8C8C8C;
constexpr uint32_t kBarDownHex = 0xE08A3C;
constexpr uint32_t kIdleHex = 0x5C5C5C;
constexpr uint32_t kTileHex = 0x24262A;
constexpr uint32_t kUnknownHex = 0x3A3D42;
constexpr uint32_t kLiveHex = 0x1E5B32;
constexpr uint32_t kMutedHex = 0x7A2323;
constexpr uint32_t kTrackHex = 0x0A0A0A;
constexpr uint32_t kFaderHex = 0x7FB2FF;
constexpr uint32_t kTextHex = 0xFFFFFF;
constexpr uint32_t kDimHex = 0xB4B8C0;
constexpr int kGap = ui_px(6);
constexpr int kBarH = ui_px(30);
constexpr int kStripeH = ui_px(8);
constexpr int kLineH = ui_px(34);

struct Tile {
    lv_obj_t *box = nullptr;
    lv_obj_t *stripe = nullptr;   // the desk's colour
    lv_obj_t *num = nullptr;
    lv_obj_t *name = nullptr;
    lv_obj_t *detail = nullptr;   // the position, or the fader's dB
    lv_obj_t *state = nullptr;    // LIVE, MUTED or ?
    lv_obj_t *track = nullptr;
    lv_obj_t *fill = nullptr;
    int fader = -1;               // what the fill is drawn at, so it is only moved on change
};

struct DPane {
    bool built = false;
    bool wall = false;            // how the tiles are laid out
    int slot = 0;
    int w = 0;
    int top = 0;
    int area_h = 0;
    int laid = -1;                // the count the tiles are laid out for
    int track_h = 0;
    lv_obj_t *idle = nullptr;
    lv_obj_t *bar = nullptr;
    Tile tiles[kDeskTilesMax];
    uint32_t shown_changes = 0;
    caption_state shown_state = caption_state::off;
    int shown_count = 0;
    int muted = 0;
};

DPane s_p[kFeedPanes];
desk_state s_snap;   // copied out of the slot under its lock when it changed; the LVGL task's own
bool s_have = false;
caption_state s_snap_state = caption_state::off;

void copy_state(const desk_state *desk, caption_state state, void *)
{
    s_snap_state = state;
    s_have = desk != nullptr;
    s_snap = desk != nullptr ? *desk : desk_state();
}

lv_obj_t *filled(lv_obj_t *parent, uint32_t hex)
{
    lv_obj_t *o = ppv::plain_box(parent);
    lv_obj_set_style_bg_color(o, ppv::hex(hex), 0);
    lv_obj_set_style_bg_opa(o, LV_OPA_COVER, 0);
    return o;
}

lv_obj_t *line(lv_obj_t *parent, const lv_font_t *font, uint32_t hex, int w, int y)
{
    lv_obj_t *l = ppv::text(parent, font, hex);
    lv_obj_set_width(l, w);
    lv_label_set_long_mode(l, LV_LABEL_LONG_DOT);
    lv_obj_set_style_text_align(l, LV_TEXT_ALIGN_CENTER, 0);
    lv_obj_set_pos(l, 0, y);
    lv_label_set_text(l, "");
    return l;
}

// The tiles for `count` of them: a wall keeps its sixteen places, a micboard grows its tiles when there are few.
void lay_out(DPane &p, bool wall, int count)
{
    p.wall = wall;
    p.laid = count;
    const int places = wall ? kDeskTilesMax : count < 1 ? 1 : count;
    const int cols = desk_columns(wall, count, p.w, p.area_h);
    const int rows = (places + cols - 1) / cols;
    const int tw = (p.w - kGap * (cols + 1)) / cols;
    const int th = (p.area_h - kGap * (rows + 1)) / rows;
    for (int i = 0; i < kDeskTilesMax; ++i) {
        Tile &t = p.tiles[i];
        lv_obj_clean(t.box);
        t.fader = -1;
        ppv::set_shown(t.box, i < count);
        if (i >= count) {
            continue;
        }
        lv_obj_set_pos(t.box, kGap + (i % cols) * (tw + kGap), p.top + kGap + (i / cols) * (th + kGap));
        lv_obj_set_size(t.box, tw, th);
        t.stripe = filled(t.box, kTileHex);
        lv_obj_set_pos(t.stripe, 0, 0);
        lv_obj_set_size(t.stripe, tw, kStripeH);
        t.num = line(t.box, wall ? &RELAY_UI_FONT_MEDIUM : &RELAY_UI_FONT_ALERT, kTextHex, tw, kStripeH + ui_px(4));
        const int name_y = kStripeH + (wall ? kLineH : ui_px(62));
        t.name = line(t.box, &RELAY_UI_FONT_CAPTION, kTextHex, tw, name_y);
        const int below = name_y + ui_px(40);
        if (wall) {
            const int track_h = th - below - 2 * kLineH;
            p.track_h = track_h > 0 ? track_h : 0;
            t.track = filled(t.box, kTrackHex);
            lv_obj_set_pos(t.track, tw / 2 - ui_px(9), below);
            lv_obj_set_size(t.track, ui_px(18), p.track_h);
            t.fill = filled(t.track, kFaderHex);
            lv_obj_set_width(t.fill, ui_px(18));
            t.detail = line(t.box, &RELAY_UI_FONT_SMALL, kDimHex, tw, th - 2 * kLineH + ui_px(4));
        } else {
            t.track = nullptr;
            t.fill = nullptr;
            t.detail = line(t.box, &RELAY_UI_FONT_SMALL, kDimHex, tw, below);
        }
        t.state = line(t.box, &RELAY_UI_FONT_MEDIUM, kTextHex, tw, th - kLineH);
    }
}

void draw(DPane &p)
{
    p.muted = 0;
    for (int i = 0; i < s_snap.count && i < kDeskTilesMax; ++i) {
        const desk_tile &d = s_snap.tiles[i];
        Tile &t = p.tiles[i];
        const bool muted = d.mute == desk_mute::muted;
        const bool live = d.mute == desk_mute::live;
        p.muted += muted ? 1 : 0;
        // A wall strip is only reddened when muted; a micboard tile says all three by colour and word.
        const uint32_t fill = muted ? kMutedHex : s_snap.wall ? kTileHex : live ? kLiveHex : kUnknownHex;
        lv_obj_set_style_bg_color(t.box, ppv::hex(fill), 0);
        lv_obj_set_style_bg_color(t.stripe, ppv::hex(d.colour != 0 ? d.colour : fill), 0);
        ppv::set_text(t.num, d.num);
        ppv::set_text(t.name, d.name);
        ppv::set_text(t.state, muted ? "MUTED" : live ? (s_snap.wall ? "" : "LIVE") : "?");
        if (!s_snap.wall) {
            ppv::set_text(t.detail, d.role);
            continue;
        }
        char db[10];
        desk_db_text(d, db, sizeof db);
        ppv::set_text(t.detail, db);
        const int height = d.has_db ? p.track_h * desk_fader_permille(d.db10) / 1000 : 0;
        if (height != t.fader) {
            t.fader = height;
            lv_obj_set_height(t.fill, height);
            lv_obj_set_y(t.fill, p.track_h - height);
        }
    }
    char bar[140];
    const char *stale = s_snap_state != caption_state::connected ? "  -  not updating"
                        : !s_snap.connected                      ? "  -  desk not connected"
                                                                 : "";
    if (s_snap.wall) {
        snprintf(bar, sizeof bar, "%s  -  %s  -  page %d of %d%s", s_snap.name, s_snap.scene[0] != '\0' ? s_snap.scene : "no scene",
                 s_snap.page, s_snap.pages, stale);
    } else {
        snprintf(bar, sizeof bar, "Micboard%s", stale);
    }
    ppv::set_text(p.bar, bar);
    ppv::set_colour(p.bar, stale[0] != '\0' ? kBarDownHex : kBarHex);
}

}  // namespace

void desk_view_build(int pane, lv_obj_t *box, int slot, int w, int h)
{
    if (pane < 0 || pane >= kFeedPanes) {
        return;
    }
    DPane &p = s_p[pane];
    p = DPane();
    p.slot = slot;
    p.w = w;
    p.top = kCaptionHeaderH + kBarH;
    p.area_h = h - p.top;
    lv_obj_set_style_bg_color(box, ppv::hex(kBgHex), 0);
    lv_obj_set_style_bg_opa(box, LV_OPA_COVER, 0);

    p.bar = line(box, &RELAY_UI_FONT_SMALL, kBarHex, w, kCaptionHeaderH + ui_px(6));
    for (Tile &t : p.tiles) {
        t.box = filled(box, kTileHex);
        lv_obj_set_style_radius(t.box, ui_px(8), 0);
        ppv::set_shown(t.box, false);
    }
    p.idle = ppv::text(box, &RELAY_UI_FONT_MEDIUM, kIdleHex);
    lv_obj_set_width(p.idle, w - 2 * kCaptionPadX);
    lv_label_set_long_mode(p.idle, LV_LABEL_LONG_WRAP);
    lv_obj_set_style_text_align(p.idle, LV_TEXT_ALIGN_CENTER, 0);
    lv_obj_align(p.idle, LV_ALIGN_CENTER, 0, kCaptionHeaderH / 2);
    lv_label_set_text(p.idle, "");

    p.built = true;
    desk_view_tick(pane, lv_tick_get());
}

void desk_view_tick(int pane, uint32_t)
{
    if (pane < 0 || pane >= kFeedPanes || !s_p[pane].built) {
        return;
    }
    DPane &p = s_p[pane];
    captions_read_desk(p.slot, copy_state, nullptr);
    // Nothing to redraw until the desk or the connection says something new.
    if (p.laid >= 0 && s_have && s_snap.changes == p.shown_changes && s_snap_state == p.shown_state) {
        return;
    }
    p.shown_changes = s_snap.changes;
    p.shown_state = s_snap_state;
    const char *idle = desk_idle_text(s_snap, s_snap_state == caption_state::feed_refused,
                                      s_snap_state == caption_state::relay_not_running);
    ppv::set_shown(p.idle, idle != nullptr);
    ppv::set_shown(p.bar, idle == nullptr);
    const int count = idle != nullptr ? 0 : s_snap.count;
    p.shown_count = count;
    if (count != p.laid || p.wall != s_snap.wall) {
        lay_out(p, s_snap.wall, count);
    }
    if (idle != nullptr) {
        ppv::set_text(p.idle, idle);
        return;
    }
    draw(p);
}

void desk_view_teardown()
{
    for (DPane &p : s_p) {
        p = DPane();   // the objects go with the screen
    }
}

void desk_view_report()
{
    for (int i = 0; i < kFeedPanes; ++i) {
        const DPane &p = s_p[i];
        if (p.built) {
            ESP_LOGI(TAG, "view: report: pane %d %s %d tiles, %d muted", i + 1, p.wall ? "wall" : "micboard", p.shown_count,
                     p.muted);
        }
    }
}
