// The sound desk as a mixer: `mixer_view.h` says what it is.
//
// A tap never rebuilds the screen it is on: it says where to go, and the next tick draws it, so no object is deleted
// inside its own event.

#include "mixer_view.h"

#if CONFIG_IDF_TARGET_ESP32P4

#include <cmath>
#include <cstdio>
#include <initializer_list>
#include <new>

#include "caption_view_format.h"
#include "esp_heap_caps.h"
#include "esp_timer.h"
#include "mixer_client.h"
#include "panel_lock.h"
#include "pp_view_util.h"
#include "ui_fonts.h"

using namespace mixer;

namespace {

constexpr uint32_t kBg = 0x101010;
constexpr uint32_t kKey = 0x30353C;
constexpr uint32_t kKeyOn = 0x20634F;
constexpr uint32_t kKeyOff = 0x1C1F23;
constexpr uint32_t kRed = 0xC52232;
constexpr uint32_t kAmber = 0xB36A12;
constexpr uint32_t kText = 0xFFFFFF;
constexpr uint32_t kDim = 0xB4B8C0;
constexpr uint32_t kWarn = 0xE08A3C;
constexpr uint32_t kMint = 0x57F7B5;
constexpr int kRow = 48;             // a row of keys
constexpr int kBarH = 56;
constexpr int kGap = 4;
constexpr int kPerPage = 16;
constexpr int kScenesPage = 32;
constexpr int kAddPage = 32;
constexpr int kCurve = 128;
constexpr uint32_t kIdleMs = 60000;  // an armed mixer nobody touches locks again
constexpr uint32_t kReadMs = 2500;   // how often what the desk does not report by itself is read again

enum class Screen : uint8_t { none, message, mix, channel, name, colour, scenes, banks, confirm };

enum class Do : uint8_t {
    none, pair, readonly, back, layer, page, channel, sends, main_mix, edit_name, edit_colour, scenes, banks,
    tab, step_input, gain, pad, phantom, main, dca, mutes, type, erase, shift, save_name, colour, scene, scene_page,
    yes, bank, slot, move, remove, add_layer, add_page, add, save_banks, pan, group, pre,
};

struct Fader {
    lv_obj_t *box = nullptr, *state = nullptr, *stripe = nullptr, *name = nullptr, *num = nullptr, *db = nullptr;
    lv_obj_t *track = nullptr, *cap = nullptr, *meter = nullptr, *peak = nullptr, *clip = nullptr;
    int at = -1;                     // the strip in the desk, -1 for one it no longer has
    char key[kKeyBytes] = {};
    bool has_db = false;             // what the cap and the key show: the strip's own, or its send
    int db10 = 0;
    tri on = tri::unknown;
};

// The copies the screen draws from: too big for the stack or for internal memory.
struct Shown {
    Desk desk;
    Levels levels;
    Channel channel;
    Sends sends;
    Scenes scenes;
};

struct View {
    lv_obj_t *root = nullptr, *bar = nullptr, *bar_text = nullptr, *bar_key = nullptr;
    int w = 0, h = 0;
    char pick[kDeskRefLen + 4] = {};
    Shown *d = nullptr;
    Status st;
    Screen screen = Screen::none, go = Screen::message, from = Screen::mix;
    bool rebuild = false, dirty = false;
    bool readonly = false;           // the person chose the read-only wall for now
    Phase phase_drawn = Phase::off;
    uint32_t touched = 0, read_at = 0;

    // The mixer
    int layer = 0, page = 0, pages = 1;
    char selected[kKeyBytes] = {};
    char to[kKeyBytes] = {};         // the mix whose sends are on the faders, or empty
    Fader fader[kPerPage];
    int travel = 0;
    lv_obj_t *info = nullptr, *hint = nullptr, *arm = nullptr, *pager = nullptr;
    lv_obj_t *layers[kLayers + kBanks] = {};
    lv_obj_t *b_channel = nullptr, *b_sends = nullptr, *b_name = nullptr, *b_colour = nullptr, *b_scenes = nullptr;
    Fader *held = nullptr;
    bool grip = false, blocked = false;
    int down_db = 0, down_y = 0;
    tri down_on = tri::unknown;
    char down_key[kKeyBytes] = {};

    // The other screens
    int tab = 0, input = 0;
    lv_obj_t *names = nullptr, *values = nullptr, *title = nullptr, *plot = nullptr, *level = nullptr;
    lv_obj_t *b_pad = nullptr, *b_phantom = nullptr, *b_main = nullptr, *b_dca[32] = {}, *b_mute[32] = {};
    lv_obj_t *b_pan[3] = {}, *b_group[32] = {};
    int16_t curve[kCurve] = {};
    bool curve_in = false;
    char typed[kNameBytes] = {}, was_name[kNameBytes] = {};
    bool upper = true;
    bool renamed = false;            // by somebody else, while a name was being typed
    int scene_page = 0;
    Job job;
    char question[160] = {};
    Bank edit[kBanks];
    int bank = 0, slot = -1, add_layer = 0, add_page = 0;
};

View v;

// ---- pieces ---------------------------------------------------------------------------------------------------------------

lv_obj_t *filled(lv_obj_t *parent, uint32_t hex, int x, int y, int w, int h)
{
    lv_obj_t *o = ppv::plain_box(parent);
    lv_obj_set_style_bg_color(o, ppv::hex(hex), 0);
    lv_obj_set_style_bg_opa(o, LV_OPA_COVER, 0);
    lv_obj_set_pos(o, x, y);
    lv_obj_set_size(o, w, h);
    return o;
}

void paint(lv_obj_t *o, uint32_t hex)
{
    if (o != nullptr && !lv_color_eq(lv_obj_get_style_bg_color(o, 0), ppv::hex(hex))) {
        lv_obj_set_style_bg_color(o, ppv::hex(hex), 0);
    }
}

lv_obj_t *words(lv_obj_t *parent, const lv_font_t *font, uint32_t hex, int x, int y, int w, const char *text, lv_text_align_t align = LV_TEXT_ALIGN_LEFT)
{
    lv_obj_t *l = ppv::text(parent, font, hex);
    lv_obj_set_width(l, w);
    lv_label_set_long_mode(l, LV_LABEL_LONG_DOT);
    lv_obj_set_style_text_align(l, align, 0);
    lv_obj_set_pos(l, x, y);
    lv_label_set_text(l, text);
    return l;
}

void act(Do what, int arg);

void on_key(lv_event_t *event)
{
    const auto code = reinterpret_cast<uintptr_t>(lv_event_get_user_data(event));
    v.touched = lv_tick_get();
    act(static_cast<Do>(code >> 16), static_cast<int16_t>(code & 0xFFFF));
}

lv_obj_t *key(lv_obj_t *parent, int x, int y, int w, int h, const char *text, Do what, int arg = 0, uint32_t hex = kKey)
{
    lv_obj_t *o = filled(parent, hex, x, y, w, h);
    lv_obj_set_style_radius(o, 5, 0);
    lv_obj_t *l = ppv::text(o, &RELAY_UI_FONT_SMALL, kText);
    lv_obj_set_width(l, w - 6);
    lv_label_set_long_mode(l, LV_LABEL_LONG_DOT);
    lv_obj_set_style_text_align(l, LV_TEXT_ALIGN_CENTER, 0);
    lv_label_set_text(l, text);
    lv_obj_set_height(l, lv_font_get_line_height(&RELAY_UI_FONT_SMALL));
    lv_obj_center(l);
    if (what != Do::none) {
        lv_obj_add_flag(o, LV_OBJ_FLAG_CLICKABLE);
        lv_obj_add_event_cb(o, on_key, LV_EVENT_SHORT_CLICKED,
                            reinterpret_cast<void *>(static_cast<uintptr_t>(what) << 16 | static_cast<uint16_t>(arg)));
    }
    return o;
}

lv_obj_t *label_of(lv_obj_t *k) { return lv_obj_get_child(k, 0); }

// A key that cannot be used now still answers a tap with why.
void enable(lv_obj_t *k, bool on, uint32_t hex = kKey)
{
    if (k != nullptr) {
        paint(k, on ? hex : kKeyOff);
        ppv::set_colour(label_of(k), on ? kText : 0x6F757D);
    }
}

void go(Screen s)
{
    v.go = s;
    v.rebuild = true;
}

const Strip *selected() { return v.selected[0] != '\0' ? find(v.d->desk, v.selected) : nullptr; }

bool may(Action a)
{
    const Desk &d = v.d->desk;
    return v.st.online && d.mix && (d.full || !needs_full(a)) && !panel_lock_refuses();
}

// Ask for a change; a refusal here says why in the info line.
void request(const Job &job)
{
    v.blocked = !v.st.armed || !change(job);
    v.read_at = 0;                   // read it back as soon as it has been answered
    v.dirty = true;
}

void ask_first(const Job &job, const char *question)
{
    v.job = job;
    snprintf(v.question, sizeof v.question, "%s", question);
    v.from = v.screen;
    go(Screen::confirm);
}

// ---- the scale ---------------------------------------------------------------------------------------------------------------

}  // namespace

// The scale is drawn as one object per strip: a label for every graduation would multiply the pane's heap cost.
void mixer_view_scale(lv_event_t *event)
{
    lv_area_t a;
    lv_obj_get_coords(static_cast<lv_obj_t *>(lv_event_get_target(event)), &a);
    auto *layer = lv_event_get_layer(event);
    const int x = (a.x1 + a.x2) / 2;
    const int travel = a.y2 - a.y1 - 24;
    lv_draw_rect_dsc_t rect;
    lv_draw_rect_dsc_init(&rect);
    auto paint_at = [&](int left, int top, int width, int height, uint32_t colour) {
        const lv_area_t area = {left, top, left + width - 1, top + height - 1};
        rect.bg_color = ppv::hex(colour);
        lv_draw_rect(layer, &rect, &area);
    };
    lv_draw_label_dsc_t label;
    lv_draw_label_dsc_init(&label);
    label.font = &RELAY_UI_FONT_SMALL;
    label.align = LV_TEXT_ALIGN_CENTER;
    static constexpr const char *marks[] = {"-60", "-50", "-40", "-30", "-20", "-10", "0", "+10"};
    for (int db = -60; db <= 10; db += 5) {
        if (travel < 120 && db % 10 != 0) {
            continue;
        }
        const int y = a.y2 - 12 - travel * desk_fader_permille(db * 10) / 1000;
        const bool labelled = travel >= 180 && a.x2 - a.x1 >= 68 && db % 10 == 0;
        if (labelled) {
            label.text = marks[(db + 60) / 10];
            label.color = ppv::hex(db == 0 ? kMint : kDim);
            const lv_area_t bounds = {a.x1, y - 10, x - 6, y + 10};
            lv_draw_label(layer, &label, &bounds);
        }
        const int span = db == 0 ? 19 : db % 10 == 0 ? 15 : 10;
        paint_at(labelled ? x : x - span, y, (labelled ? span : span * 2) + 1, db == 0 ? 2 : 1, db == 0 ? kMint : 0x737981);
    }
    paint_at(x - 4, a.y1 + 8, 9, travel + 9, 0x020304);
    paint_at(x - 1, a.y1 + 8, 3, travel + 9, 0x41464B);
}

namespace {

// ---- what the person did ----------------------------------------------------------------------------------------------------

void stop_mixing()
{
    arm(false);
    v.held = nullptr;
    v.dirty = true;
}

void pick_strip(const char *key_text)
{
    snprintf(v.selected, sizeof v.selected, "%s", key_text);
    v.blocked = false;
    v.dirty = true;
}

void open_channel(int n)
{
    v.input = n;
    v.read_at = 0;
    go(Screen::channel);
}

void toggle_assign(const char *to, tri now)
{
    Job j;
    j.action = Action::assign;
    snprintf(j.strip, sizeof j.strip, "in%d", v.input);
    snprintf(j.to, sizeof j.to, "%s", to);
    j.was_on = now;
    j.on = now != tri::on;
    request(j);
}

void act(Do what, int arg)
{
    const Desk &d = v.d->desk;
    const Channel &c = v.d->channel;
    const bool read = c.n != 0 && c.n == v.input;
    Job j;
    char text[40];
    v.dirty = true;
    v.blocked = false;
    switch (what) {
    case Do::none: break;
    case Do::pair:
        v.readonly = false;
        pair();
        break;
    case Do::readonly:
        v.readonly = !v.readonly;
        if (v.readonly) {
            stop_mixing();
            pair_cancel();
        }
        break;
    case Do::back: go(v.screen == Screen::confirm ? v.from : Screen::mix); break;
    case Do::layer:
        stop_mixing();               // other strips are under the fingers now
        v.layer = arg;
        v.page = 0;
        break;
    case Do::page:
        stop_mixing();
        v.page = (v.page + arg + v.pages) % v.pages;
        break;
    case Do::channel: {
        const char *kind = nullptr;
        const int n = strip_number(v.selected, &kind);
        if (n != 0 && strcmp(kind, "in") == 0 && d.can.channel) {
            v.tab = 0;
            open_channel(n);
        }
        break;
    }
    case Do::sends:
        if (d.can.send && d.can.sends && (strip_is(v.selected, "mix") || strip_is(v.selected, "smix"))) {
            stop_mixing();
            snprintf(v.to, sizeof v.to, "%s", v.selected);
            v.selected[0] = '\0';
            v.layer = v.page = 0;
            v.read_at = 0;
            go(Screen::mix);
        }
        break;
    case Do::main_mix:
        stop_mixing();
        v.to[0] = '\0';
        go(Screen::mix);
        break;
    case Do::edit_name:
        if (const Strip *s = selected(); s != nullptr && d.can.name > 0 && may(Action::name)) {
            snprintf(v.typed, sizeof v.typed, "%.*s", d.can.name, s->name);
            snprintf(v.was_name, sizeof v.was_name, "%s", s->name);
            v.renamed = false;
            go(Screen::name);
        }
        break;
    case Do::edit_colour:
        if (selected() != nullptr && d.can.colours > 0 && may(Action::colour)) {
            go(Screen::colour);
        }
        break;
    case Do::scenes:
        if (d.can.scenes > 0) {
            v.read_at = 0;
            v.scene_page = 0;
            go(Screen::scenes);
        }
        break;
    case Do::banks:
        if (!panel_lock_refuses()) {
            stop_mixing();
            for (int i = 0; i < kBanks; ++i) {
                v.edit[i] = banks()[i];
            }
            v.slot = -1;
            v.bank = v.layer >= kLayers ? v.layer - kLayers : 0;
            go(Screen::banks);
        }
        break;
    case Do::tab:
        v.tab = arg;
        go(Screen::channel);
        break;
    case Do::step_input: {
        int n = 0;                   // the next input the desk has
        for (int i = v.input + arg; i >= 1 && i <= kInputsMax && n == 0; i += arg) {
            snprintf(text, sizeof text, "in%d", i);
            n = find(d, text) != nullptr ? i : 0;
        }
        if (n != 0) {
            stop_mixing();
            snprintf(v.selected, sizeof v.selected, "in%d", n);
            open_channel(n);
        }
        break;
    }
    case Do::gain:
        if (read && c.has_gain) {
            j.action = Action::gain;
            j.input = v.input;
            j.was_has_db = true;
            j.was_gain = c.gain;
            j.value = c.gain10 + arg * 10;
            j.value = j.value < 50 ? 50 : j.value > 600 ? 600 : j.value;
            request(j);
        }
        break;
    case Do::pad:
    case Do::phantom: {
        const tri now = what == Do::pad ? c.pad : c.phantom;
        if (!read || now == tri::unknown) {
            break;
        }
        j.action = what == Do::pad ? Action::pad : Action::phantom;
        j.input = v.input;
        j.was_on = now;
        j.on = now == tri::off;
        if (what == Do::pad) {
            request(j);
        } else if (v.st.armed) {
            char ask[160];
            snprintf(ask, sizeof ask, "Turn 48V %s on input %d?\nMute it first: the change can be heard as a loud click.", j.on ? "on" : "off", v.input);
            ask_first(j, ask);
        } else {
            v.blocked = true;
        }
        break;
    }
    case Do::main:
        if (read && c.main != tri::unknown) {
            toggle_assign("main1", c.main);
        }
        break;
    case Do::dca:
    case Do::mutes:
        if (read && (what == Do::dca ? c.has_dcas : c.has_mutes)) {
            snprintf(text, sizeof text, "%s%d", what == Do::dca ? "dca" : "mgrp", arg);
            toggle_assign(text, tri_of(((what == Do::dca ? c.dcas : c.mutes) >> (arg - 1) & 1) != 0));
        }
        break;
    case Do::type: {
        const size_t n = strlen(v.typed);
        if (n < d.can.name && n + 1 < sizeof v.typed) {
            v.typed[n] = static_cast<char>(arg);
            v.typed[n + 1] = '\0';
        }
        break;
    }
    case Do::erase:
        if (const size_t n = strlen(v.typed); n > 0) {
            v.typed[n - 1] = '\0';
        }
        break;
    case Do::shift:
        v.upper = !v.upper;
        go(Screen::name);
        break;
    case Do::save_name:
        if (const Strip *s = selected(); s != nullptr && strcmp(s->name, v.was_name) != 0) {
            // Somebody else renamed it while this was being typed: show theirs, and let the person decide.
            snprintf(v.was_name, sizeof v.was_name, "%s", s->name);
            v.renamed = true;
        } else {
            j.action = Action::name;
            snprintf(j.strip, sizeof j.strip, "%s", v.selected);
            snprintf(j.text, sizeof j.text, "%s", v.typed);
            request(j);
            if (!v.blocked) {
                go(Screen::mix);
            }
        }
        break;
    case Do::colour:
        if (arg >= 0 && arg < d.can.colours) {
            j.action = Action::colour;
            snprintf(j.strip, sizeof j.strip, "%s", v.selected);
            snprintf(j.text, sizeof j.text, "%s", d.can.colour[arg]);
            request(j);
            if (!v.blocked) {
                go(Screen::mix);
            }
        }
        break;
    case Do::scene:
        if (arg >= 0 && arg < v.d->scenes.count && v.st.armed && may(Action::scene)) {
            const auto &s = v.d->scenes.list[arg];
            j.action = Action::scene;
            j.value = s.n;
            char ask[160];
            snprintf(ask, sizeof ask, "Recall scene %d%s%s?\nIt can change every fader and mute on the desk.", s.n, s.name[0] ? ", " : "", s.name);
            ask_first(j, ask);
        } else {
            v.blocked = true;
        }
        break;
    case Do::scene_page:
        v.scene_page += arg;
        go(Screen::scenes);
        break;
    case Do::yes:
        request(v.job);
        go(v.from);
        break;
    case Do::bank:
        v.bank = arg;
        v.slot = -1;
        go(Screen::banks);
        break;
    case Do::slot:
        v.slot = v.slot == arg ? -1 : arg;
        go(Screen::banks);
        break;
    case Do::move:
        v.slot = bank_move(&v.edit[v.bank], v.slot, arg);
        go(Screen::banks);
        break;
    case Do::remove:
        bank_remove(&v.edit[v.bank], v.slot);
        v.slot = -1;
        go(Screen::banks);
        break;
    case Do::add_layer:
        v.add_layer = arg;
        v.add_page = 0;
        go(Screen::banks);
        break;
    case Do::add_page:
        v.add_page += arg;
        go(Screen::banks);
        break;
    case Do::add:
        if (arg >= 0 && arg < d.count) {
            const int at = bank_find(v.edit[v.bank], d.strips[arg].key);
            if (at >= 0) {
                v.slot = at;         // already there: show where
            } else if (bank_add(&v.edit[v.bank], d.strips[arg].key)) {
                v.slot = v.edit[v.bank].count - 1;
            }
            go(Screen::banks);
        }
        break;
    case Do::save_banks:
        v.blocked = !save_banks(v.edit);
        if (!v.blocked) {
            v.layer = kLayers + v.bank;
            v.page = 0;
            go(Screen::mix);
        }
        break;
    case Do::pan:                    // `arg` steps from where it is; 0 centres
        if (read && c.has_pan) {
            j.action = Action::pan;
            snprintf(j.strip, sizeof j.strip, "in%d", v.input);
            j.was_pan = c.pan;
            j.value = arg == 0 ? 0 : c.pan + arg;
            j.value = j.value < -37 ? -37 : j.value > 37 ? 37 : j.value;
            request(j);
        }
        break;
    case Do::group:
        if (read && c.has_grps) {
            j.action = Action::group;
            snprintf(j.strip, sizeof j.strip, "in%d", v.input);
            snprintf(j.to, sizeof j.to, "grp%d", arg);
            j.was_on = tri_of((c.grps >> (arg - 1) & 1) != 0);
            j.on = j.was_on != tri::on;
            request(j);
        }
        break;
    case Do::pre:
        if (const char *kind = nullptr; v.d->sends.at != 0 && strcmp(v.d->sends.to, v.to) == 0) {
            const int n = strip_number(v.selected, &kind);
            if (n != 0 && n <= kInputsMax && strcmp(kind, "in") == 0) {
                j.action = Action::pre;
                snprintf(j.strip, sizeof j.strip, "%s", v.selected);
                snprintf(j.to, sizeof j.to, "%s", v.to);
                j.was_on = v.d->sends.in[n].pre;
                j.on = j.was_on != tri::on;
                request(j);
            }
        }
        break;
    }
}

void on_arm(lv_event_t *event)
{
    v.touched = lv_tick_get();
    v.blocked = false;
    if (v.st.armed) {
        stop_mixing();
    } else if (lv_event_get_code(event) == LV_EVENT_LONG_PRESSED && may(Action::level)) {
        arm(true);
    }
    v.dirty = true;
}

// ---- the faders ---------------------------------------------------------------------------------------------------------------

void db_label(Fader &f, bool has, int db10)
{
    desk_tile t;
    t.has_db = has;
    t.db10 = static_cast<int16_t>(db10);
    char text[12];
    desk_db_text(t, text, sizeof text);
    ppv::set_text(f.db, has ? text : "--");
}

int cap_y(int db10) { return v.travel - v.travel * desk_fader_permille(db10) / 1000; }

// A change to a strip, or to its send while those are on the faders.
Job job_for(const Fader &f, bool level)
{
    Job j;
    snprintf(j.strip, sizeof j.strip, "%s", f.key);
    j.was_has_db = f.has_db;
    j.was_db10 = v.down_db;
    j.was_on = v.down_on;
    if (v.to[0] != '\0') {
        j.action = Action::send;
        snprintf(j.to, sizeof j.to, "%s", v.to);
        j.on = level || v.down_on != tri::on;
        j.value = f.has_db ? v.down_db : kOffDb10;
    } else {
        j.action = level ? Action::level : Action::mute;
        j.on = v.down_on != tri::on;
    }
    return j;
}

void on_fader(lv_event_t *event)
{
    const auto code = lv_event_get_code(event);
    if (code != LV_EVENT_PRESSED && code != LV_EVENT_PRESSING && code != LV_EVENT_RELEASED && code != LV_EVENT_SHORT_CLICKED &&
        code != LV_EVENT_PRESS_LOST) {
        return;
    }
    Fader &f = *static_cast<Fader *>(lv_event_get_user_data(event));
    const bool on_state = lv_event_get_target(event) == f.state;
    v.touched = lv_tick_get();
    if (f.key[0] == '\0') {
        return;
    }
    lv_point_t point = {};
    lv_indev_get_point(lv_indev_active(), &point);
    if (code == LV_EVENT_PRESSED) {
        v.held = nullptr;
        v.grip = v.blocked = false;
        v.down_on = f.on;
        v.down_db = f.db10;
        snprintf(v.down_key, sizeof v.down_key, "%s", f.key);
        // Relay sets no level on a send that is off. One that is all the way down is turned on by raising it.
        const bool moves = v.to[0] == '\0' || f.on == tri::on || (f.on == tri::off && f.db10 <= kOffDb10);
        if (v.st.armed && !v.st.busy && !on_state && f.has_db && moves) {
            lv_area_t cap;
            lv_obj_get_coords(f.cap, &cap);
            if (point.y >= cap.y1 - 14 && point.y <= cap.y2 + 14) {
                v.down_y = point.y;
                v.grip = true;
                v.held = &f;
            }
        }
        return;
    }
    const bool same = strcmp(v.down_key, f.key) == 0;
    if (code == LV_EVENT_SHORT_CLICKED && same && (!v.st.armed || (!on_state && !v.grip))) {
        pick_strip(strcmp(v.selected, f.key) == 0 ? "" : f.key);
        return;
    }
    if (code == LV_EVENT_PRESS_LOST || !same || !v.st.armed) {
        v.held = nullptr;
        v.dirty = true;
        return;
    }
    if (on_state && code == LV_EVENT_SHORT_CLICKED) {
        request(job_for(f, false));
        return;
    }
    if (v.held != &f) {
        return;
    }
    const int dy = point.y - v.down_y;
    const int db = dy < -3 || dy > 3 ? drag(v.down_db, dy, v.travel) : v.down_db;
    if (code == LV_EVENT_PRESSING) {
        lv_obj_set_y(f.cap, cap_y(db));
        db_label(f, true, db);
    } else if (code == LV_EVENT_RELEASED) {
        v.held = nullptr;
        v.dirty = true;
        if (db != v.down_db) {
            Job j = job_for(f, true);
            j.value = db;
            request(j);
        }
    }
}

void build_fader(Fader &f, int x, int y, int w, int h)
{
    f = Fader();
    f.box = filled(v.root, 0x191C20, x, y, w, h);
    lv_obj_set_style_radius(f.box, 3, 0);
    f.state = filled(f.box, 0x33383D, 2, 2, w - 4, 36);
    lv_obj_set_style_radius(f.state, 4, 0);
    lv_obj_t *l = ppv::text(f.state, &RELAY_UI_FONT_SMALL, kText);
    lv_obj_center(l);
    lv_label_set_text(l, "");
    f.clip = filled(f.box, kRed, w / 2, 40, w / 2 - 2, 4);
    f.stripe = filled(f.box, kKey, 2, 46, w - 4, 27);
    f.name = words(f.stripe, &RELAY_UI_FONT_SMALL, kText, 0, 3, w - 4, "", LV_TEXT_ALIGN_CENTER);
    f.num = words(f.box, &RELAY_UI_FONT_SMALL, kDim, 0, 76, w, "", LV_TEXT_ALIGN_CENTER);
    f.db = words(f.box, &RELAY_UI_FONT_SMALL, kText, 0, h - 25, w, "", LV_TEXT_ALIGN_CENTER);
    v.travel = h - 150;
    f.track = filled(f.box, 0x0B0D10, 2, 98, w - 4, v.travel + 25);
    lv_obj_add_event_cb(f.track, mixer_view_scale, LV_EVENT_DRAW_MAIN, nullptr);
    f.meter = filled(f.track, 0x3FA34D, w - 14, v.travel + 24, 8, 0);
    f.peak = filled(f.track, kText, w - 14, 0, 8, 2);
    f.cap = filled(f.track, 0xCDD1D5, (w - 5) / 2 - 16, 0, 32, 25);
    lv_obj_set_style_radius(f.cap, 4, 0);
    lv_obj_set_style_bg_grad_color(f.cap, ppv::hex(0x747B83), 0);
    lv_obj_set_style_bg_grad_dir(f.cap, LV_GRAD_DIR_VER, 0);
    filled(f.cap, 0x101215, 0, 11, 32, 3);
    for (lv_obj_t *o : {f.box, f.state, f.track}) {
        lv_obj_add_flag(o, LV_OBJ_FLAG_CLICKABLE);
        lv_obj_add_event_cb(o, on_fader, LV_EVENT_ALL, &f);
    }
    lv_obj_add_flag(f.track, LV_OBJ_FLAG_PRESS_LOCK);
}

void draw_meter(Fader &f)
{
    const Levels &l = v.d->levels;
    const int16_t now = f.at >= 0 && f.at < l.count ? l.now[f.at] : kNoLevel;
    const int16_t peak = f.at >= 0 && f.at < l.count ? l.peak[f.at] : kNoLevel;
    const int full = v.travel + 24, height = full * meter_permille(now) / 1000;
    if (lv_obj_get_style_height(f.meter, 0) != height) {
        lv_obj_set_height(f.meter, height);
        lv_obj_set_y(f.meter, full - height);
    }
    paint(f.meter, now >= -30 ? kRed : now >= -120 ? 0xD9B52F : 0x3FA34D);
    ppv::set_shown(f.peak, peak != kNoLevel && peak > -600);
    const int peak_y = full - full * meter_permille(peak) / 1000;
    if (lv_obj_get_style_y(f.peak, 0) != peak_y) {
        lv_obj_set_y(f.peak, peak_y);
    }
    ppv::set_shown(f.clip, f.at >= 0 && f.at < l.count && clipped(l, f.at, static_cast<uint32_t>(esp_timer_get_time() / 1000)));
}

// The text that reads on a desk's colour: only on its blue and purple is that the light one.
uint32_t on_colour(uint32_t hex)
{
    return hex == 0 || hex == 0x3D6FD6 || hex == 0x8E5BC2 ? kText : 0x050608;
}

void draw_fader(Fader &f, int slot, int count, const int *at)
{
    const Desk &d = v.d->desk;
    const bool shown = slot < count;
    ppv::set_shown(f.box, shown);
    f.at = shown ? at[slot] : -1;
    const Strip *s = f.at >= 0 ? &d.strips[f.at] : nullptr;
    char was[kKeyBytes];
    memcpy(was, f.key, sizeof was);
    snprintf(f.key, sizeof f.key, "%s", s != nullptr ? s->key : "");
    if (v.held == &f && strcmp(was, f.key) != 0) {
        v.held = nullptr;
    }
    if (!shown) {
        return;
    }
    const bool sends = v.to[0] != '\0';
    const int input = s != nullptr && strip_is(s->key, "in") ? strip_number(s->key) : 0;
    const bool read = sends && v.d->sends.at != 0 && strcmp(v.d->sends.to, v.to) == 0 && input > 0 && input <= kInputsMax;
    const Send send = read ? v.d->sends.in[input] : Send();
    f.has_db = sends ? send.has_db : s != nullptr && s->has_db;
    f.db10 = sends ? send.db10 : s != nullptr ? s->db10 : 0;
    f.on = sends ? send.on : s == nullptr || s->mute == desk_mute::unknown ? tri::unknown : tri_of(s->mute == desk_mute::muted);

    const bool picked = f.key[0] != '\0' && strcmp(v.selected, f.key) == 0;
    paint(f.box, picked ? kKeyOn : 0x191C20);
    lv_obj_t *state = label_of(f.state);
    if (sends) {
        paint(f.state, f.on == tri::on ? kAmber : 0x33383D);
        ppv::set_text(state, f.on == tri::on ? "ON" : f.on == tri::off ? "OFF" : "?");
    } else {
        paint(f.state, f.on == tri::on ? kRed : 0x33383D);
        ppv::set_text(state, f.on == tri::on ? "MUTED" : f.on == tri::off ? "OPEN" : "?");
    }
    ppv::set_colour(state, f.on == tri::unknown ? kWarn : kText);
    const uint32_t colour = s != nullptr && s->colour != 0 ? s->colour : 0x69737F;
    paint(f.stripe, colour);
    ppv::set_colour(f.name, colour == 0x69737F ? kText : on_colour(colour));
    char place[16] = "Not on desk", num[32];
    if (s != nullptr) {
        strip_place(s->key, place, sizeof place);
    }
    ppv::set_text(f.name, s != nullptr ? s->name : "");
    snprintf(num, sizeof num, sends ? "%s %s" : "%s", place, send.pre == tri::on ? "PRE" : send.pre == tri::off ? "POST" : "");
    ppv::set_text(f.num, num);
    ppv::set_colour(f.num, picked ? kMint : kDim);
    if (v.held == &f) {
        return;
    }
    db_label(f, f.has_db, f.db10);
    ppv::set_shown(f.cap, f.has_db);
    if (f.has_db && lv_obj_get_style_y(f.cap, 0) != cap_y(f.db10)) {
        lv_obj_set_y(f.cap, cap_y(f.db10));
    }
}

void arm_key(int x, int y, int w)
{
    v.arm = key(v.root, x, y, w, kRow, "", Do::none);
    lv_obj_add_flag(v.arm, LV_OBJ_FLAG_CLICKABLE);
    lv_obj_add_event_cb(v.arm, on_arm, LV_EVENT_SHORT_CLICKED, nullptr);
    lv_obj_add_event_cb(v.arm, on_arm, LV_EVENT_LONG_PRESSED, nullptr);
}

void build_mix()
{
    const bool sends = v.to[0] != '\0';
    constexpr int kTop = 130;
    v.info = words(v.root, &RELAY_UI_FONT_MEDIUM, kText, 12, 14, v.w - 3 * kTop - 24, "");
    if (!sends) {
        v.b_scenes = key(v.root, v.w - 3 * kTop, kGap, kTop - kGap, kRow, "Scenes", Do::scenes);
        key(v.root, v.w - 2 * kTop, kGap, kTop - kGap, kRow, "Edit banks", Do::banks);
    } else {
        key(v.root, v.w - 3 * kTop, kGap, 2 * kTop - kGap, kRow, "Back to main mix", Do::main_mix, 0, kAmber);
    }
    arm_key(v.w - kTop, kGap, kTop - kGap);
    // Sends are of inputs: the other layers have none to show.
    int y = kRow + 2 * kGap, x = 0;
    const int cells = kLayers + kBanks + 3, w = v.w / cells;
    for (int i = 0; i < kLayers + kBanks; ++i) {
        const char bank[] = {'B', 'a', 'n', 'k', ' ', static_cast<char>('A' + i - kLayers), '\0'};
        v.layers[i] = nullptr;
        if (!sends || i == 0 || i >= kLayers) {
            v.layers[i] = key(v.root, x, y, w - kGap, kRow, i < kLayers ? kLayerNames[i] : bank, Do::layer, i);
            x += w;
        }
    }
    x = v.w - 3 * w;
    key(v.root, x, y, w - kGap, kRow, LV_SYMBOL_LEFT, Do::page, -1);
    v.pager = words(v.root, &RELAY_UI_FONT_SMALL, kDim, x + w, y + 15, w, "", LV_TEXT_ALIGN_CENTER);
    key(v.root, x + 2 * w, y, w - kGap, kRow, LV_SYMBOL_RIGHT, Do::page, 1);
    y += kRow + kGap;
    const int cols = v.w >= 1200 ? 16 : 8, rows = kPerPage / cols;
    const int sw = v.w / cols, sh = (v.h - y - kRow - 2 * kGap) / rows;
    for (int i = 0; i < kPerPage; ++i) {
        build_fader(v.fader[i], i % cols * sw + 1, y + i / cols * sh, sw - 2, sh - 2);
    }
    y = v.h - kRow - kGap;
    v.b_channel = key(v.root, 0, y, kTop - kGap, kRow, "Channel", Do::channel);
    v.b_sends = key(v.root, kTop, y, kTop - kGap, kRow, "Sends", v.to[0] == '\0' ? Do::sends : Do::pre);
    v.b_name = key(v.root, 2 * kTop, y, kTop - kGap, kRow, "Name", Do::edit_name);
    v.b_colour = key(v.root, 3 * kTop, y, kTop - kGap, kRow, "Colour", Do::edit_colour);
    v.hint = words(v.root, &RELAY_UI_FONT_SMALL, kDim, 4 * kTop + 8, y + 5, v.w - 4 * kTop - 16, "");
    lv_label_set_long_mode(v.hint, LV_LABEL_LONG_WRAP);
}

// What the last thing did, or how things stand. Returns the colour to say it in.
uint32_t info_text(char *out, size_t cap)
{
    const Desk &d = v.d->desk;
    if (!v.st.online) {
        snprintf(out, cap, "%s", d.notice[0] != '\0' ? d.notice : "OFFLINE: the desk is not connected to Relay");
        return kWarn;
    }
    if (v.blocked && v.st.notice[0] == '\0') {
        snprintf(out, cap, "%s", panel_lock_refuses() ? "Not sent: this panel is locked" : !v.st.armed ? "Hold to mix first"
                                 : "Not sent: it is not known, has just changed, or another change is on its way");
        return kWarn;
    }
    if (v.st.notice[0] != '\0') {
        snprintf(out, cap, "%s", v.st.notice);
        return v.st.failed ? kWarn : kMint;
    }
    return 0;
}

// `title` shows when there is nothing to report; without one, the desk and its scene.
void draw_info(const char *title = nullptr, uint32_t title_colour = kText)
{
    const Desk &d = v.d->desk;
    char text[160];
    uint32_t colour = info_text(text, sizeof text);
    if (colour == 0 && title != nullptr) {
        snprintf(text, sizeof text, "%s", title);
        colour = title_colour;
    } else if (colour == 0) {
        colour = kText;
        if (v.to[0] != '\0') {
            char place[16];
            strip_place(v.to, place, sizeof place);
            const Strip *to = find(d, v.to);
            const char *name = to != nullptr && strcmp(to->name, place) != 0 ? to->name : "";
            snprintf(text, sizeof text, "SENDS TO %s  %s%s", place, name, v.d->sends.at == 0 ? "  (reading)" : "");
            colour = kWarn;
        } else if (d.scene != 0) {
            snprintf(text, sizeof text, "%s  /  Scene %d %s", d.name, d.scene, d.scene_name);
        } else {
            snprintf(text, sizeof text, "%s  /  Scene not known", d.name);
        }
    }
    ppv::set_text(v.info, text);
    ppv::set_colour(v.info, colour);
    const bool can = may(Action::level);
    enable(v.arm, v.st.armed || can, v.st.armed ? 0xA3301F : kKey);
    ppv::set_text(label_of(v.arm), v.st.armed ? "Stop mixing" : panel_lock_refuses() ? "Locked" : !d.mix ? "View only" : "Hold to mix");
}

void draw_mix()
{
    const Desk &d = v.d->desk;
    int at[kPerPage], count = 0;
    v.pages = page_strips(d, banks(), v.layer, v.page, kPerPage, at, &count);
    if (v.page >= v.pages) {
        v.page = 0;
        v.pages = page_strips(d, banks(), v.layer, 0, kPerPage, at, &count);
    }
    for (int i = 0; i < kPerPage; ++i) {
        draw_fader(v.fader[i], i, count, at);
    }
    for (int i = 0; i < kLayers + kBanks; ++i) {
        if (v.layers[i] != nullptr) {
            paint(v.layers[i], i == v.layer ? kKeyOn : kKey);
        }
    }
    char text[200];
    snprintf(text, sizeof text, "%d / %d", v.page + 1, v.pages);
    ppv::set_text(v.pager, text);
    draw_info();

    const Strip *s = selected();
    const bool mix = s != nullptr && (strip_is(s->key, "mix") || strip_is(s->key, "smix"));
    enable(v.b_channel, s != nullptr && strip_is(s->key, "in") && d.can.channel && v.st.online);
    enable(v.b_sends, mix && d.can.send && d.can.sends && v.to[0] == '\0');
    if (v.to[0] != '\0') {           // the same key says, and switches, where the selected input's send is taken
        const char *kind = nullptr;
        const int n = s != nullptr ? strip_number(s->key, &kind) : 0;
        const bool read = n > 0 && n <= kInputsMax && strcmp(kind, "in") == 0 && v.d->sends.at != 0 && strcmp(v.d->sends.to, v.to) == 0;
        const tri pre = read ? v.d->sends.in[n].pre : tri::unknown;
        ppv::set_text(label_of(v.b_sends), pre == tri::on ? "Pre fader" : pre == tri::off ? "Post fader" : "Pre/post");
        enable(v.b_sends, pre != tri::unknown && d.can.mix_strip && may(Action::pre));
    }
    enable(v.b_name, s != nullptr && d.can.name > 0 && may(Action::name));
    enable(v.b_colour, s != nullptr && d.can.colours > 0 && may(Action::colour));
    if (v.to[0] == '\0') {
        enable(v.b_scenes, d.can.scenes > 0 && v.st.online);
    }
    if (count == 0) {
        snprintf(text, sizeof text, "%s", v.layer >= kLayers ? "This bank is empty. Tap Edit banks to fill it." : "The desk has none of these.");
    } else if (mix && !(d.can.send && d.can.sends)) {
        snprintf(text, sizeof text, "Relay cannot read the sends of this desk, so they cannot go on the faders.");
    } else if (s != nullptr && strip_is(s->key, "in") && !d.can.channel) {
        snprintf(text, sizeof text, "Relay cannot read this desk's input processing.");
    } else if (v.st.armed) {
        snprintf(text, sizeof text, "%s", v.to[0] != '\0' ? "Tap ON or OFF to switch a send. Drag the cap of one that is on and release to set its level."
                                                         : "Drag a cap and release to set its level. Tap OPEN or MUTED to switch it.");
    } else if (!d.mix) {
        snprintf(text, sizeof text, "This panel may only watch the desk. An operator can allow more in Relay, under Audio Mixers.");
    } else if (v.st.old_token) {
        snprintf(text, sizeof text, "The old API token is still on this panel. Restart it to erase the token, and revoke it in Relay.");
    } else {
        snprintf(text, sizeof text, "Tap a strip to select it. Hold to mix for 60 seconds after the last touch.%s",
                 d.can.meters ? "" : " This desk has no meters Relay can read.");
    }
    ppv::set_text(v.hint, text);
}

// ---- an input's processing -----------------------------------------------------------------------------------------------------

constexpr int kPlotDb = 18;

void draw_plot(lv_event_t *event)
{
    lv_area_t a;
    lv_obj_get_coords(static_cast<lv_obj_t *>(lv_event_get_target(event)), &a);
    auto *layer = lv_event_get_layer(event);
    const int w = a.x2 - a.x1, h = a.y2 - a.y1;
    lv_draw_line_dsc_t line;
    lv_draw_line_dsc_init(&line);
    auto draw = [&](int x1, int y1, int x2, int y2, uint32_t hex, int width) {
        line.p1 = {static_cast<lv_value_precise_t>(x1), static_cast<lv_value_precise_t>(y1)};
        line.p2 = {static_cast<lv_value_precise_t>(x2), static_cast<lv_value_precise_t>(y2)};
        line.color = ppv::hex(hex);
        line.width = width;
        lv_draw_line(layer, &line);
    };
    lv_draw_label_dsc_t label;
    lv_draw_label_dsc_init(&label);
    label.font = &RELAY_UI_FONT_SMALL;
    label.color = ppv::hex(kDim);
    auto y_of = [&](int db10) { return a.y1 + h / 2 - db10 * (h / 2) / (kPlotDb * 10); };
    for (int db = -12; db <= 12; db += 6) {
        draw(a.x1, y_of(db * 10), a.x2, y_of(db * 10), db == 0 ? 0x5C6470 : 0x2C3138, 1);
        static constexpr const char *kNames[] = {"-12", "-6", "0", "+6", "+12"};
        label.text = kNames[(db + 12) / 6];
        const lv_area_t at = {a.x1 + 4, y_of(db * 10) - 18, a.x1 + 50, y_of(db * 10)};
        lv_draw_label(layer, &label, &at);
    }
    static constexpr struct { int hz; const char *name; } kMarks[] = {{100, "100"}, {1000, "1k"}, {10000, "10k"}};
    for (const auto &m : kMarks) {
        const int x = a.x1 + static_cast<int>(w * log10f(m.hz / 20.0f) / 3);
        draw(x, a.y1, x, a.y2, 0x2C3138, 1);
        label.text = m.name;
        const lv_area_t at = {x + 4, a.y2 - 20, x + 50, a.y2};
        lv_draw_label(layer, &label, &at);
    }
    for (int i = 1; i < kCurve; ++i) {
        draw(a.x1 + w * (i - 1) / (kCurve - 1), y_of(v.curve[i - 1]), a.x1 + w * i / (kCurve - 1), y_of(v.curve[i]), v.curve_in ? kMint : 0x6F757D, 3);
    }
}

// Worked out once per change: the chip has no double-precision unit, and a drawing pass comes in strips.
void plot_curve()
{
    const Channel &c = v.d->channel;
    bool moved = v.curve_in != (c.peq == tri::on);
    v.curve_in = c.peq == tri::on;
    for (int i = 0; i < kCurve; ++i) {
        const double g = eq_gain(c, 20 * pow(10, 3.0 * i / (kCurve - 1))) * 10;
        const auto value = static_cast<int16_t>(g > kPlotDb * 10 ? kPlotDb * 10 : g < -kPlotDb * 10 ? -kPlotDb * 10 : g);
        moved = moved || value != v.curve[i];
        v.curve[i] = value;
    }
    if (moved && v.plot != nullptr) {
        lv_obj_invalidate(v.plot);
    }
}

int count_kind(const char *kind)
{
    int n = 0;
    for (int i = 0; i < v.d->desk.count; ++i) {
        n += strip_is(v.d->desk.strips[i].key, kind) ? 1 : 0;
    }
    return n > 32 ? 32 : n;
}

void build_channel()
{
    v.info = words(v.root, &RELAY_UI_FONT_MEDIUM, kText, 12, 14, v.w - 420, "");
    key(v.root, v.w - 400, kGap, 60, kRow, LV_SYMBOL_LEFT, Do::step_input, -1);
    key(v.root, v.w - 336, kGap, 60, kRow, LV_SYMBOL_RIGHT, Do::step_input, 1);
    arm_key(v.w - 272, kGap, 130);
    key(v.root, v.w - 138, kGap, 134, kRow, "Back", Do::back);
    int y = kRow + 2 * kGap;
    for (int i = 0; i < kPages; ++i) {
        key(v.root, i * (v.w / kPages), y, v.w / kPages - kGap, kRow, kPageNames[i], Do::tab, i, i == v.tab ? kKeyOn : kKey);
    }
    y += kRow + 16;
    const bool wide = v.w >= 1000;
    v.names = ppv::text(v.root, &RELAY_UI_FONT_MEDIUM, kDim);
    v.values = ppv::text(v.root, &RELAY_UI_FONT_MEDIUM, kText);
    lv_obj_set_pos(v.names, 20, y);
    lv_obj_set_pos(v.values, 230, y);
    for (lv_obj_t *l : {v.names, v.values}) {
        lv_obj_set_style_text_line_space(l, 8, 0);
        lv_label_set_text(l, "");
    }
    const int x = wide ? 640 : 20, top = wide ? y : y + 520, w = v.w - x - 20;
    v.plot = v.level = v.b_pad = v.b_phantom = v.b_main = nullptr;
    memset(v.b_dca, 0, sizeof v.b_dca);
    memset(v.b_mute, 0, sizeof v.b_mute);
    memset(v.b_pan, 0, sizeof v.b_pan);
    memset(v.b_group, 0, sizeof v.b_group);
    const Desk &d = v.d->desk;
    const char *note = "View only: Relay cannot set this on the desk.";
    if (v.tab == 0 && d.can.preamp) {
        v.level = words(v.root, &RELAY_UI_FONT_LARGE, kText, x, top, w, "");
        static constexpr int kSteps[] = {-5, -1, 1, 5};
        static constexpr const char *kNames[] = {"-5 dB", "-1 dB", "+1 dB", "+5 dB"};
        for (int i = 0; i < 4; ++i) {
            key(v.root, x + i * (w / 4), top + 52, w / 4 - kGap, 64, kNames[i], Do::gain, kSteps[i]);
        }
        v.b_pad = key(v.root, x, top + 130, w / 2 - kGap, 64, "", Do::pad);
        v.b_phantom = key(v.root, x + w / 2, top + 130, w / 2 - kGap, 64, "", Do::phantom);
        note = "Gain, pad and 48V can be set on the desk's own preamps and GX4816 sockets. The rest is view only.";
    } else if (v.tab == 1) {
        note = "View only. Relay cannot read gain reduction from the desk, or set its dynamics.";
    } else if (v.tab == 2) {
        v.plot = filled(v.root, 0x0B0D10, x, top, w, 360);
        lv_obj_add_event_cb(v.plot, draw_plot, LV_EVENT_DRAW_MAIN, nullptr);
        plot_curve();
        note = "Drawn from the desk's settings, grey while the EQ is bypassed. View only.";
    } else if (v.tab == 4 && d.can.assign) {
        v.b_main = key(v.root, x, top, (d.can.mix_strip ? w / 2 : w) - kGap, kRow, "Main mix", Do::main);
        int row = top + kRow + 12;
        if (d.can.mix_strip) {
            static constexpr int kSteps[] = {-4, 0, 4};
            static constexpr const char *kNames[] = {"Pan left", "Centre", "Pan right"};
            for (int i = 0; i < 3; ++i) {
                v.b_pan[i] = key(v.root, x + w / 2 + i * (w / 6), top, w / 6 - kGap, kRow, kNames[i], Do::pan, kSteps[i]);
            }
        }
        for (const bool dca : {true, false}) {
            const int n = count_kind(dca ? "dca" : "mgrp");
            words(v.root, &RELAY_UI_FONT_SMALL, kDim, x, row, w, dca ? "DCAs" : "Mute groups");
            row += 24;
            for (int i = 0; i < n; ++i) {
                char text[8];
                snprintf(text, sizeof text, "%d", i + 1);
                (dca ? v.b_dca : v.b_mute)[i] = key(v.root, x + i % 8 * (w / 8), row + i / 8 * (kRow + kGap), w / 8 - kGap, kRow, text, dca ? Do::dca : Do::mutes, i + 1);
            }
            row += (n + 7) / 8 * (kRow + kGap) + 10;
        }
        if (d.can.mix_strip) {
            words(v.root, &RELAY_UI_FONT_SMALL, kDim, x, row, w, "Groups");
            for (int i = 0, n = count_kind("grp"); i < n; ++i) {
                char text[8];
                snprintf(text, sizeof text, "%d", i + 1);
                v.b_group[i] = key(v.root, x + i % 8 * (w / 8), row + 24 + i / 8 * (kRow + kGap), w / 8 - kGap, kRow, text, Do::group, i + 1);
            }
        }
        note = d.can.mix_strip ? "Tap to assign or remove. FX sends are view only." : "Tap to assign or remove. Groups and FX sends are view only.";
    }
    words(v.root, &RELAY_UI_FONT_SMALL, kDim, 20, v.h - 30, v.w - 40, note);
}

void draw_channel()
{
    const Channel &c = v.d->channel;
    const bool read = c.n != 0 && c.n == v.input;
    char text[64], k[kKeyBytes];
    snprintf(k, sizeof k, "in%d", v.input);
    const Strip *s = find(v.d->desk, k);
    snprintf(text, sizeof text, "IP %d  %s%s", v.input, s != nullptr ? s->name : "", read ? "" : "  (reading)");
    draw_info(text);
    ppv::set_text(v.names, read ? c.page[v.tab].names : "");
    ppv::set_text(v.values, read ? c.page[v.tab].values : "");
    const bool full = may(Action::gain);
    if (v.level != nullptr) {
        if (!read || !c.has_gain) {
            snprintf(text, sizeof text, "Gain --");
        } else {
            snprintf(text, sizeof text, "Gain %d.%d dB", c.gain10 / 10, c.gain10 % 10);
        }
        ppv::set_text(v.level, read && !c.socket ? "Relay cannot set this preamp" : text);
        const bool set = read && c.socket && full;
        ppv::set_text(label_of(v.b_pad), !read || c.pad == tri::unknown ? "Pad ?" : c.pad == tri::on ? "Pad ON" : "Pad off");
        ppv::set_text(label_of(v.b_phantom), !read || c.phantom == tri::unknown ? "48V ?" : c.phantom == tri::on ? "48V ON" : "48V off");
        enable(v.b_pad, set && c.pad != tri::unknown, c.pad == tri::on ? kKeyOn : kKey);
        enable(v.b_phantom, set && c.phantom != tri::unknown, c.phantom == tri::on ? kRed : kKey);
    }
    if (v.plot != nullptr) {
        ppv::set_shown(v.plot, read);
        plot_curve();
    }
    if (v.b_main != nullptr) {
        enable(v.b_main, read && full && c.main != tri::unknown, c.main == tri::on ? kKeyOn : kKey);
        for (int i = 0; i < 32; ++i) {
            enable(v.b_dca[i], read && full && c.has_dcas, c.dcas >> i & 1 ? kKeyOn : kKey);
            enable(v.b_mute[i], read && full && c.has_mutes, c.mutes >> i & 1 ? kRed : kKey);
        }
        for (lv_obj_t *k : v.b_pan) {
            enable(k, read && full && c.has_pan);
        }
        for (int i = 0; i < 32; ++i) {
            enable(v.b_group[i], read && full && c.has_grps, c.grps >> i & 1 ? kKeyOn : kKey);
        }
    }
}

// ---- the other screens -----------------------------------------------------------------------------------------------------------

void top_row(bool armed)
{
    v.info = words(v.root, &RELAY_UI_FONT_MEDIUM, kText, 12, 14, v.w - 300, "");
    if (armed) {
        arm_key(v.w - 272, kGap, 130);
    }
    key(v.root, v.w - 138, kGap, 134, kRow, "Back", Do::back);
}

void build_name()
{
    top_row(true);
    v.title = words(v.root, &RELAY_UI_FONT_ALERT, kText, 20, 90, v.w - 40, "", LV_TEXT_ALIGN_CENTER);
    static constexpr const char *kRows[] = {"1234567890", "qwertyuiop", "asdfghjkl-", "zxcvbnm.&/"};
    const int w = (v.w - 40) / 10, top = 180;
    for (int r = 0; r < 4; ++r) {
        for (int i = 0; i < 10; ++i) {
            char c = kRows[r][i];
            c = v.upper && c >= 'a' && c <= 'z' ? static_cast<char>(c - 'a' + 'A') : c;
            const char text[] = {c, '\0'};
            key(v.root, 20 + i * w, top + r * 74, w - kGap, 70, text, Do::type, c);
        }
    }
    const int y = top + 4 * 74;
    key(v.root, 20, y, 2 * w - kGap, 70, v.upper ? "abc" : "ABC", Do::shift);
    key(v.root, 20 + 2 * w, y, 3 * w - kGap, 70, "Space", Do::type, ' ');
    key(v.root, 20 + 5 * w, y, 2 * w - kGap, 70, LV_SYMBOL_BACKSPACE, Do::erase);
    key(v.root, 20 + 7 * w, y, 3 * w - kGap, 70, "Save name", Do::save_name, 0, kKeyOn);
}

void draw_name()
{
    const Strip *s = selected();
    char text[120], place[16] = {};
    strip_place(v.selected, place, sizeof place);
    snprintf(text, sizeof text, "%s is now \"%s\". Up to %d letters.", place, s != nullptr ? s->name : "", v.d->desk.can.name);
    draw_info(text, v.renamed ? kWarn : kText);
    snprintf(text, sizeof text, "%s_", v.typed);
    ppv::set_text(v.title, text);
}

void build_colour()
{
    top_row(true);
    const Can &can = v.d->desk.can;
    const int cols = 5, w = (v.w - 40) / cols;
    for (int i = 0; i < can.colours; ++i) {
        const uint32_t hex = desk_colour_hex(can.colour[i]);
        char text[sizeof can.colour[i]];
        snprintf(text, sizeof text, "%s", can.colour[i]);
        text[0] = text[0] >= 'a' && text[0] <= 'z' ? static_cast<char>(text[0] - 'a' + 'A') : text[0];
        lv_obj_t *k = key(v.root, 20 + i % cols * w, 90 + i / cols * 150, w - 10, 140, text, Do::colour, i, hex != 0 ? hex : kKey);
        ppv::set_colour(label_of(k), on_colour(hex));
    }
}

void build_scenes()
{
    top_row(true);
    const Scenes &s = v.d->scenes;
    const int pages = s.count > 0 ? (s.count + kScenesPage - 1) / kScenesPage : 1;
    v.scene_page = (v.scene_page % pages + pages) % pages;
    const int cols = v.w >= 1200 ? 4 : 2, rows = kScenesPage / cols, w = (v.w - 16) / cols, top = kRow + 12;
    const int h = (v.h - top - kRow - 8) / rows;
    for (int i = 0; i < kScenesPage && v.scene_page * kScenesPage + i < s.count; ++i) {
        const int at = v.scene_page * kScenesPage + i;
        char text[56];
        snprintf(text, sizeof text, "%d  %s", s.list[at].n, s.list[at].name);
        key(v.root, 8 + i / rows * w, top + i % rows * h, w - 6, h - 6, text, Do::scene, at, s.list[at].n == v.d->desk.scene ? kKeyOn : kKey);
    }
    const int y = v.h - kRow - kGap;
    if (pages > 1) {
        key(v.root, 8, y, 160, kRow, LV_SYMBOL_LEFT, Do::scene_page, -1);
        key(v.root, v.w - 168, y, 160, kRow, LV_SYMBOL_RIGHT, Do::scene_page, 1);
    }
    char text[60];
    if (!s.known) {
        snprintf(text, sizeof text, "Reading the scenes");
    } else if (s.count == 0) {
        snprintf(text, sizeof text, "Relay knows no scenes of this desk");
    } else {
        snprintf(text, sizeof text, "Page %d of %d", v.scene_page + 1, pages);
    }
    words(v.root, &RELAY_UI_FONT_SMALL, kDim, 180, y + 15, v.w - 360, text, LV_TEXT_ALIGN_CENTER);
}

void strip_label(const char *key_text, char *out, size_t cap)
{
    char place[16];
    strip_place(key_text, place, sizeof place);
    const Strip *s = find(v.d->desk, key_text);
    snprintf(out, cap, "%s\n%s", place, s == nullptr ? "Not on desk" : s->name);
}

// A key with the strip's place over its name.
void strip_key(int x, int y, int w, int h, const char *key_text, Do what, int arg, uint32_t hex)
{
    char text[48];
    strip_label(key_text, text, sizeof text);
    lv_obj_t *k = key(v.root, x, y, w, h, text, what, arg, hex);
    lv_obj_set_height(label_of(k), 2 * lv_font_get_line_height(&RELAY_UI_FONT_SMALL) + 2);
    lv_obj_center(label_of(k));
}

void build_banks()
{
    const Bank &b = v.edit[v.bank];
    const Desk &d = v.d->desk;
    v.info = words(v.root, &RELAY_UI_FONT_MEDIUM, kText, 12, 14, v.w - 700, "");
    for (int i = 0; i < kBanks; ++i) {
        const char text[] = {'B', 'a', 'n', 'k', ' ', static_cast<char>('A' + i), '\0'};
        key(v.root, v.w - 680 + i * 110, kGap, 106, kRow, text, Do::bank, i, i == v.bank ? kKeyOn : kKey);
    }
    key(v.root, v.w - 300, kGap, 146, kRow, "Save banks", Do::save_banks, 0, kKeyOn);
    key(v.root, v.w - 150, kGap, 146, kRow, "Cancel", Do::back);
    const int w = v.w / 8;
    int y = kRow + 2 * kGap;
    for (int i = 0; i < kBankStrips; ++i) {
        const int sx = i % 8 * w, sy = y + i / 8 * 64;
        if (i < b.count) {
            strip_key(sx, sy, w - kGap, 60, b.keys[i], Do::slot, i, i == v.slot ? kKeyOn : kKey);
        } else {
            filled(v.root, kKeyOff, sx, sy, w - kGap, 60);
        }
    }
    y += 2 * 64 + 4;
    const bool picked = v.slot >= 0 && v.slot < b.count;
    enable(key(v.root, 0, y, 200, kRow, "Move left", Do::move, -1), picked);
    enable(key(v.root, 204, y, 200, kRow, "Move right", Do::move, 1), picked);
    enable(key(v.root, 408, y, 200, kRow, "Remove", Do::remove), picked);
    y += kRow + 20;
    words(v.root, &RELAY_UI_FONT_SMALL, kDim, 12, y, v.w - 24, "Tap a strip to add it to the bank");
    y += 26;
    const int lw = v.w / (kLayers + 2);
    for (int i = 0; i < kLayers; ++i) {
        key(v.root, i * lw, y, lw - kGap, kRow, kLayerNames[i], Do::add_layer, i, i == v.add_layer ? kKeyOn : kKey);
    }
    int at[kAddPage], count = 0;
    int pages = page_strips(d, v.edit, v.add_layer, 0, kAddPage, at, &count);
    v.add_page = (v.add_page % pages + pages) % pages;
    page_strips(d, v.edit, v.add_layer, v.add_page, kAddPage, at, &count);
    if (pages > 1) {
        key(v.root, kLayers * lw, y, lw - kGap, kRow, LV_SYMBOL_LEFT, Do::add_page, -1);
        key(v.root, (kLayers + 1) * lw, y, lw - kGap, kRow, LV_SYMBOL_RIGHT, Do::add_page, 1);
    }
    y += kRow + kGap;
    for (int i = 0; i < count; ++i) {
        const char *k = d.strips[at[i]].key;
        strip_key(i % 8 * w, y + i / 8 * 64, w - kGap, 60, k, Do::add, at[i], bank_find(b, k) >= 0 ? kKeyOn : kKey);
    }
}

void build_confirm()
{
    const int w = 720, h = 280, x = (v.w - w) / 2, y = (v.h - h) / 2;
    filled(v.root, 0x1E2227, x, y, w, h);
    lv_obj_t *l = words(v.root, &RELAY_UI_FONT_MEDIUM, kText, x + 20, y + 30, w - 40, v.question, LV_TEXT_ALIGN_CENTER);
    lv_label_set_long_mode(l, LV_LABEL_LONG_WRAP);
    key(v.root, x + 20, y + h - 90, w / 2 - 30, 70, "Cancel", Do::back);
    key(v.root, x + w / 2 + 10, y + h - 90, w / 2 - 30, 70, v.job.action == Action::scene ? "Recall it" : "Change it", Do::yes, 0, 0xA3301F);
}

void build_message()
{
    const Phase p = v.st.phase;
    const char *text = phase_text(p);
    v.title = nullptr;
    lv_obj_t *l = words(v.root, &RELAY_UI_FONT_LARGE, kText, 60, v.h / 2 - 150, v.w - 120, text != nullptr ? text : "", LV_TEXT_ALIGN_CENTER);
    lv_label_set_long_mode(l, LV_LABEL_LONG_WRAP);
    if (p == Phase::pair) {
        v.title = words(v.root, &RELAY_UI_FONT_ALERT, kMint, 20, v.h / 2 - 240, v.w - 40, v.st.code, LV_TEXT_ALIGN_CENTER);
    }
    const int y = v.h / 2 + 60;
    if (phase_can_pair(p)) {
        enable(key(v.root, v.w / 2 - 310, y, 300, 70, "Pair again", Do::pair, 0, kKeyOn), !panel_lock_refuses(), kKeyOn);
        key(v.root, v.w / 2 + 10, y, 300, 70, "Show the read-only wall", Do::readonly);
    } else {
        key(v.root, v.w / 2 - 150, y, 300, 70, p == Phase::pair ? "Cancel" : "Show the read-only wall", Do::readonly);
    }
}

// ---- drawing ------------------------------------------------------------------------------------------------------------------------

void build()
{
    v.screen = v.go;
    v.rebuild = false;
    v.held = nullptr;
    v.dirty = true;
    v.info = v.hint = v.arm = v.pager = v.title = v.plot = v.level = nullptr;
    lv_obj_clean(v.root);
    for (Fader &f : v.fader) {
        f = Fader();
    }
    switch (v.screen) {
    case Screen::none: break;
    case Screen::message: build_message(); break;
    case Screen::mix: build_mix(); break;
    case Screen::channel: build_channel(); break;
    case Screen::name: build_name(); break;
    case Screen::colour: build_colour(); break;
    case Screen::scenes: build_scenes(); break;
    case Screen::banks: build_banks(); break;
    case Screen::confirm: build_confirm(); break;
    }
}

void draw()
{
    v.dirty = false;
    switch (v.screen) {
    case Screen::message:
        if (v.title != nullptr) {
            ppv::set_text(v.title, v.st.code);
        }
        break;
    case Screen::mix: draw_mix(); break;
    case Screen::channel: draw_channel(); break;
    case Screen::name: draw_name(); break;
    case Screen::colour: draw_info("Choose a colour"); break;
    case Screen::scenes: draw_info(v.d->scenes.count > 0 ? "Scenes: tap one to recall it" : "Scenes"); break;
    case Screen::banks:
        ppv::set_text(v.info, v.blocked ? "The banks could not be saved" : "Edit the banks on this panel");
        ppv::set_colour(v.info, v.blocked ? kWarn : kText);
        break;
    case Screen::none:
    case Screen::confirm: break;
    }
}

// What the desk does not send by itself: read when a screen opens, after a change, and every few seconds.
void read_again()
{
    if (v.st.busy || !v.st.online || v.held != nullptr || (v.read_at != 0 && lv_tick_elaps(v.read_at) < kReadMs)) {
        return;
    }
    bool asked = false;
    if (v.screen == Screen::channel) {
        asked = read_channel(v.input);
    } else if (v.screen == Screen::mix && v.to[0] != '\0') {
        asked = read_sends(v.to);
    } else if (v.screen == Screen::scenes && v.read_at == 0) {
        asked = read_scenes();
    }
    if (asked) {
        v.read_at = lv_tick_get() != 0 ? lv_tick_get() : 1;
    }
}

}  // namespace

int mixer_view_room(int w, int h, const char *pick)
{
    return pick != nullptr && w >= 800 && h >= 700 && desk_wall_pick_ok(pick) ? kBarH : 0;
}

void mixer_view_build(lv_obj_t *box, int w, int h, const char *pick)
{
    Shown *d = v.d;
    reset(&v);
    if (d == nullptr) {
        void *mem = heap_caps_calloc(1, sizeof(Shown), MALLOC_CAP_SPIRAM | MALLOC_CAP_8BIT);
        d = mem != nullptr ? new (mem) Shown : nullptr;
    }
    if (d == nullptr) {
        return;
    }
    v.d = d;
    reset(&d->desk);
    d->levels.clear();
    v.w = w;
    v.h = h - kCaptionHeaderH;
    snprintf(v.pick, sizeof v.pick, "%s", pick);
    v.bar = filled(box, 0x1E2227, 0, h - kBarH, w, kBarH);
    v.bar_text = words(v.bar, &RELAY_UI_FONT_SMALL, kDim, 16, 20, w - 320, "");
    v.bar_key = key(v.bar, w - 290, kGap, 280, kRow, "", Do::pair, 0, kKeyOn);
    v.root = filled(box, kBg, 0, kCaptionHeaderH, w, v.h);
    lv_obj_add_flag(v.root, LV_OBJ_FLAG_CLICKABLE);   // nothing under it is touched
    ppv::set_shown(v.root, false);
}

bool mixer_view_tick()
{
    if (v.root == nullptr || !want(v.pick)) {
        return false;
    }
    Status st;
    get(&st);
    const bool copy = v.screen == Screen::none;
    if (copy || st.desk_rev != v.st.desk_rev) {
        get_desk(&v.d->desk);
        v.dirty = true;
    }
    const bool levels = copy || st.levels_rev != v.st.levels_rev;
    if (levels) {
        get_levels(&v.d->levels);
    }
    if (copy || st.read_rev != v.st.read_rev) {
        get_channel(&v.d->channel);
        get_sends(&v.d->sends);
        const bool had = v.d->scenes.known;
        get_scenes(&v.d->scenes);
        v.dirty = true;
        if (v.screen == Screen::scenes && !had) {
            v.rebuild = true;
        }
    }
    if (st.armed != v.st.armed || st.online != v.st.online || st.busy != v.st.busy || strcmp(st.notice, v.st.notice) != 0 ||
        strcmp(st.code, v.st.code) != 0) {
        v.dirty = true;
    }
    v.st = st;

    const bool show = st.phase != Phase::off && !v.readonly;
    ppv::set_shown(v.root, show);
    ppv::set_shown(v.bar, !show);
    if (!show) {
        const bool back = v.readonly && st.phase != Phase::off;
        ppv::set_text(v.bar_text, back ? "The read-only wall" : panel_lock_refuses() ? "Read-only. Unlock this panel to pair it with the desk."
            : st.old_token
            ? "Read-only. The API token this panel was set up with is no longer used: pair the panel, then revoke the token in Relay."
            : "Read-only. Pair this panel with the desk to mix from it.");
        ppv::set_text(label_of(v.bar_key), back ? "Back to the mixer" : "Pair this panel");
        if (back != (lv_obj_get_user_data(v.bar_key) != nullptr)) {
            // The one key of the bar does one of two things.
            lv_obj_remove_event_cb(v.bar_key, on_key);
            lv_obj_add_event_cb(v.bar_key, on_key, LV_EVENT_SHORT_CLICKED,
                                reinterpret_cast<void *>(static_cast<uintptr_t>(back ? Do::readonly : Do::pair) << 16));
            lv_obj_set_user_data(v.bar_key, back ? v.bar : nullptr);
        }
        return false;
    }
    if (st.armed && lv_tick_elaps(v.touched) > kIdleMs) {
        stop_mixing();
    }
    if (st.phase != Phase::ok) {
        if (v.screen != Screen::message || v.phase_drawn != st.phase) {
            go(Screen::message);
            v.phase_drawn = st.phase;
        }
    } else if (v.screen == Screen::message || v.screen == Screen::none) {
        // Back from being away: the mix again, and what was read before is read anew.
        v.read_at = 0;
        go(Screen::mix);
    }
    if (v.rebuild) {
        build();
    }
    if (v.dirty) {
        draw();
    }
    if (v.screen == Screen::mix) {
        for (Fader &f : v.fader) {
            if (f.box != nullptr && (levels || !lv_obj_has_flag(f.clip, LV_OBJ_FLAG_HIDDEN))) {
                draw_meter(f);
            }
        }
    }
    read_again();
    return true;
}

void mixer_view_teardown()
{
    if (v.root != nullptr && v.d != nullptr && v.screen != Screen::none) {
        arm(false);
    }
    Shown *d = v.d;
    reset(&v);                       // the objects go with the screen; the copies are kept for the next one
    v.d = d;
}

#endif
