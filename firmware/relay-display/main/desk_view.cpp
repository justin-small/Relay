// The sound desk views on the glass. `desk_view.h` says what they show; the rules are in `desk_format.h`.

#include "desk_view.h"

#include <cstdio>

#include "caption_view_format.h"
#include "captions.h"
#include "desk_format.h"
#include "esp_log.h"
#include "mixer_view.h"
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
#if CONFIG_IDF_TARGET_ESP32P4
    lv_obj_t *selected = nullptr;
    bool dirty = false;
    bool mixer = false;           // once paired, a mixer covers the wall (`mixer_view.h`)
#endif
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

#if CONFIG_IDF_TARGET_ESP32P4
constexpr uint32_t kMint = 0x57F7B5;

void select_strip(lv_event_t *event)
{
    auto &p = *static_cast<DPane *>(lv_event_get_user_data(event));
    auto *box = static_cast<lv_obj_t *>(lv_event_get_target(event));
    p.selected = p.selected == box ? nullptr : box;
    p.dirty = true;
}

void build_strip(DPane &p, Tile &t, int w, int h)
{
    lv_obj_set_style_radius(t.box, 3, 0);
    lv_obj_add_flag(t.box, LV_OBJ_FLAG_CLICKABLE);
    lv_obj_add_event_cb(t.box, select_strip, LV_EVENT_SHORT_CLICKED, &p);
    const auto *font = &RELAY_UI_FONT_SMALL;
    t.state = line(t.box, font, kTextHex, w - 8, 4);
    lv_obj_set_x(t.state, 4);
    lv_obj_set_style_bg_opa(t.state, LV_OPA_COVER, 0);
    lv_obj_set_style_radius(t.state, 4, 0);
    lv_obj_set_style_pad_ver(t.state, 2, 0);
    t.stripe = filled(t.box, kUnknownHex);
    lv_obj_set_pos(t.stripe, 2, 31);
    lv_obj_set_size(t.stripe, w - 4, 27);
    t.name = line(t.stripe, font, kTextHex, w - 6, 3);
    t.num = line(t.box, font, kDimHex, w, 61);
    t.detail = line(t.box, font, kTextHex, w, h - 25);
    p.track_h = h - 136;
    if (p.track_h <= 0) {
        t.track = nullptr;
        return;
    }
    t.track = filled(t.box, 0x0B0D10);
    lv_obj_set_pos(t.track, 2, 84);
    lv_obj_set_size(t.track, w - 4, p.track_h + 25);
    lv_obj_add_event_cb(t.track, mixer_view_scale, LV_EVENT_DRAW_MAIN, nullptr);
    t.fill = filled(t.track, 0xCDD1D5);
    lv_obj_set_size(t.fill, 32, 25);
    lv_obj_set_x(t.fill, (w - 5) / 2 - 16);
    lv_obj_set_style_radius(t.fill, 4, 0);
    lv_obj_set_style_bg_grad_color(t.fill, ppv::hex(0x747B83), 0);
    lv_obj_set_style_bg_grad_dir(t.fill, LV_GRAD_DIR_VER, 0);
    auto *index = filled(t.fill, 0x101215);
    lv_obj_set_pos(index, 0, 11);
    lv_obj_set_size(index, 32, 3);
}

void update_strip(DPane &p, Tile &t, const desk_tile &d, char *bar, size_t cap)
{
    const bool selected = p.selected == t.box;
    const bool muted = d.mute == desk_mute::muted;
    const bool unknown = d.mute == desk_mute::unknown;
    const bool narrow = p.w < 600;
    const char *state = muted ? "MUTED" : unknown ? "?" : "OPEN";
    const uint32_t colour = d.colour ? d.colour : 0x69737F;
    lv_obj_set_style_bg_color(t.box, ppv::hex(selected ? 0x20634F : 0x191C20), 0);
    lv_obj_set_style_bg_color(t.state, ppv::hex(muted ? 0xC52232 : 0x33383D), 0);
    ppv::set_text(t.state, narrow ? (muted ? "M" : unknown ? "?" : "On") : state);
    ppv::set_colour(t.state, unknown ? kBarDownHex : kTextHex);
    lv_obj_set_style_bg_color(t.stripe, ppv::hex(colour), 0);
    ppv::set_colour(t.name, colour == 0x3D6FD6 || colour == 0x8E5BC2 || colour == 0x69737F ? kTextHex : 0x050608);
    ppv::set_text(t.name, d.name);
    char number[16];
    snprintf(number, sizeof number, "IP %s", d.num);
    ppv::set_text(t.num, narrow ? d.num : number);
    ppv::set_colour(t.num, selected ? kMint : kDimHex);
    char db[10];
    desk_db_text(d, db, sizeof db);
    char compact[10];
    if (narrow && d.has_db && d.db10 > -900) {
        snprintf(compact, sizeof compact, "%d", (d.db10 + (d.db10 < 0 ? -5 : 5)) / 10);
        ppv::set_text(t.detail, compact);
    } else {
        ppv::set_text(t.detail, d.has_db ? db : "--");
    }
    if (t.track != nullptr) {
        const int pos = d.has_db ? p.track_h - p.track_h * desk_fader_permille(d.db10) / 1000 : -1;
        ppv::set_shown(t.fill, d.has_db);
        if (pos != t.fader && d.has_db) {
            lv_obj_set_y(t.fill, pos);
        }
        t.fader = pos;
    }
    if (selected) {
        snprintf(bar, cap, "%s   /   %s   /   %s%s   /   %s", number, d.name, d.has_db ? db : "Level unknown",
                 d.has_db ? " dB" : "", unknown ? "Mute unknown" : state);
    }
}
#endif

// The tiles for `count` of them: a wall keeps its sixteen places, a micboard grows its tiles when there are few.
void lay_out(DPane &p, bool wall, int count)
{
    p.wall = wall;
    p.laid = count;
    const int places = wall ? kDeskTilesMax : count < 1 ? 1 : count;
    int cols = desk_columns(wall, count, p.w, p.area_h);
    int gap = kGap;
#if CONFIG_IDF_TARGET_ESP32P4
    p.selected = nullptr;
    if (wall) {
        gap = 2;
        cols = p.w >= 1200 ? 16 : p.w < 600 && p.area_h >= 620 ? 4 : 8;
    }
#endif
    const int rows = (places + cols - 1) / cols;
    const int tw = (p.w - gap * (cols + 1)) / cols;
    const int th = (p.area_h - gap * (rows + 1)) / rows;
    for (int i = 0; i < kDeskTilesMax; ++i) {
        Tile &t = p.tiles[i];
        lv_obj_clean(t.box);
        t.fader = -1;
        ppv::set_shown(t.box, i < count);
        if (i >= count) {
            continue;
        }
        lv_obj_set_pos(t.box, gap + (i % cols) * (tw + gap), p.top + gap + (i / cols) * (th + gap));
        lv_obj_set_size(t.box, tw, th);
#if CONFIG_IDF_TARGET_ESP32P4
        lv_obj_remove_event_cb(t.box, select_strip);
        if (wall) {
            build_strip(p, t, tw, th);
            continue;
        }
        lv_obj_remove_flag(t.box, LV_OBJ_FLAG_CLICKABLE);
        lv_obj_set_style_radius(t.box, ui_px(8), 0);
#endif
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
    char bar[192] = {};
#if CONFIG_IDF_TARGET_ESP32P4
    p.dirty = false;
#endif
    p.muted = 0;
    for (int i = 0; i < s_snap.count && i < kDeskTilesMax; ++i) {
        const desk_tile &d = s_snap.tiles[i];
        Tile &t = p.tiles[i];
        const bool muted = d.mute == desk_mute::muted;
        const bool live = d.mute == desk_mute::live;
        p.muted += muted ? 1 : 0;
#if CONFIG_IDF_TARGET_ESP32P4
        if (s_snap.wall) {
            update_strip(p, t, d, bar, sizeof bar);
            continue;
        }
#endif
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

    const char *stale = s_snap_state != caption_state::connected ? "  -  not updating"
                        : !s_snap.connected                      ? "  -  desk not connected"
                                                                 : "";
#if CONFIG_IDF_TARGET_ESP32P4
    if (s_snap.wall && stale[0] != '\0') {
        snprintf(bar, sizeof bar, "%s%s", "OFFLINE", stale);
    } else if (s_snap.wall && p.selected == nullptr) {
        snprintf(bar, sizeof bar, "%s   /   %s   /   %d of %d   /   %d muted   /   Tap a strip for dB",
                 s_snap.name, s_snap.scene[0] ? s_snap.scene : "no scene", s_snap.page, s_snap.pages, p.muted);
    } else if (!s_snap.wall) {
        snprintf(bar, sizeof bar, "Micboard%s", stale);
    }
#else
    if (s_snap.wall) {
        snprintf(bar, sizeof bar, "%s  -  %s  -  page %d of %d%s", s_snap.name, s_snap.scene[0] != '\0' ? s_snap.scene : "no scene",
                 s_snap.page, s_snap.pages, stale);
    } else {
        snprintf(bar, sizeof bar, "Micboard%s", stale);
    }
#endif
    ppv::set_text(p.bar, bar);
    ppv::set_colour(p.bar, stale[0] != '\0' ? kBarDownHex : kBarHex);
}

}  // namespace

#if CONFIG_IDF_TARGET_ESP32P4
void desk_view_build(int pane, lv_obj_t *box, int slot, int w, int h, const char *pick)
#else
void desk_view_build(int pane, lv_obj_t *box, int slot, int w, int h)
#endif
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
#if CONFIG_IDF_TARGET_ESP32P4
    const int room = mixer_view_room(w, h, pick);   // the pairing bar at the foot
    p.mixer = room > 0;
    p.area_h -= room;
#endif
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
#if CONFIG_IDF_TARGET_ESP32P4
    if (p.mixer) {
        mixer_view_build(box, w, h, pick);
    }
#endif

    p.built = true;
    desk_view_tick(pane, lv_tick_get());
}

void desk_view_tick(int pane, uint32_t)
{
    if (pane < 0 || pane >= kFeedPanes || !s_p[pane].built) {
        return;
    }
    DPane &p = s_p[pane];
#if CONFIG_IDF_TARGET_ESP32P4
    if (p.mixer && mixer_view_tick()) {
        return;
    }
#endif
    captions_read_desk(p.slot, copy_state, nullptr);
    // Nothing to redraw until the desk or the connection says something new.
    if (
#if CONFIG_IDF_TARGET_ESP32P4
        !p.dirty &&
#endif
        p.laid >= 0 && s_have && s_snap.changes == p.shown_changes && s_snap_state == p.shown_state) {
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
#if CONFIG_IDF_TARGET_ESP32P4
        p.dirty = false;
#endif
        ppv::set_text(p.idle, idle);
        return;
    }
    draw(p);
}

void desk_view_teardown()
{
    for (DPane &p : s_p) {
#if CONFIG_IDF_TARGET_ESP32P4
        if (p.mixer) {
            mixer_view_teardown();
        }
#endif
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
