// The parts of the Relay panel's firmware that can be wrong without a panel plugged in: the
// stored configuration's defaults, decode and string bounds; the setup page's form checks and
// page; the Wi-Fi start decisions; the rotation's mirror flags; RGB565 packing; and the bench
// test screen's colours, border, marker, text and strip schedule. The headers they come from
// are free of ESP-IDF, so this compiles and runs on a laptop.
//
// What is *not* here: the panel driver, NVS, the radio and the backlight. Those need the board.
// `display.cpp`, `settings.cpp` and `net.cpp` call the functions this file checks, and hold the
// calls that need the hardware.
//
// Adapted from the VXP compact display's test_native.cpp (vxp-compact-display 0.2.2): the checks
// for the panel, the Wi-Fi, the setup page and the button are carried over, and the checks for
// pairing, the room, the clock and the update are not, because this target has none of them.
//
// `build.sh` runs this before anything is built for the board:
//
//   c++ -std=c++17 -Wall -Werror -I components/... -o /tmp/relay-test test_native.cpp && /tmp/relay-test
//
// It is not in the component's SRCS (`main/CMakeLists.txt`): it has a `main()`, and linking it into
// the application would be a second one.
//
// No framework. A CHECK macro that reports the line, and a main that prints "ok" or exits 1.

#include <cstddef>
#include <cstdint>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <algorithm>
#include <initializer_list>

#include <string>
#include <utility>
#include <vector>

#if defined(RELAY_NATIVE_BOARD_GUITION_JC8012P4A1C)
#include "mixer_format.h"
#endif
#include "alert_format.h"
#include "auth.h"
#include "config.h"
// The STC8's backlight bytes are the CrowPanel's alone: the header names constants only its board header has.
#if !defined(RELAY_NATIVE_BOARD_GUITION_JC8012P4A1C)
#include "board_format.h"
#endif
#include "caption_format.h"
#include "caption_view_format.h"
#include "discovery_format.h"
#include "feed_format.h"
#include "button_policy.h"
#include "config.h"
#include "panel_format.h"
#include "panel_link_format.h"
#include "surface_format.h"
#include "paging_format.h"
#include "chime_format.h"
#include "pane_tag.h"
#include "signage_format.h"
#include "stage_format.h"
#include <math.h>
#include "headset_format.h"
#include "tally_format.h"
#include "pp_format.h"
#include "clock_format.h"
#include "service_format.h"
#include "settings_format.h"
#include "setup_format.h"
#include "setup_page.h"
#include "status_format.h"
#include "intercom_format.h"
#include "sound_format.h"
#include "ota_format.h"
#include "touch_format.h"
#include "update_format.h"
#include "wifi_policy.h"
#include "video_format.h"
#include "../components/relay_livekit/core/heard.h"

namespace {

int g_failures = 0;

#define CHECK(cond)                                                              \
    do {                                                                         \
        if (!(cond)) {                                                           \
            fprintf(stderr, "%s:%d: check failed: %s\n", __FILE__, __LINE__, #cond); \
            ++g_failures;                                                        \
        }                                                                        \
    } while (0)

// A settings blob with every field filled in, as a board that was provisioned would hold it.
relay_settings_t example_settings()
{
    relay_settings_t s = {};
    settings_defaults_fill(&s, 180);
    settings_set_text(s.wifi_ssid, sizeof s.wifi_ssid, "Office-5G");
    settings_set_text(s.wifi_password, sizeof s.wifi_password, "correct horse");
    settings_set_text(s.relay_addr, sizeof s.relay_addr, "http://192.168.1.20:8000");
    settings_set_text(s.panel_id, sizeof s.panel_id, "0123456789abcdef0123456789abcdef");
    s.feed_stream = kFeedTranslation;
    settings_set_text(s.feed_lang, sizeof s.feed_lang, "SPANISH");
    return s;
}

// ---------------------------------------------------------------------------

// What the panel shows at (x, y) on the test screen, for the firmware's own version.
uint16_t screen(int x, int y)
{
    return test_screen_pixel(x, y, RELAY_FW_VERSION, static_cast<int>(strlen(RELAY_FW_VERSION)));
}

// Whether a glyph's pixel is lit: row `row`, column `col`, leftmost column first.

// Whether a glyph's pixel is lit: row `row`, column `col`, leftmost column first.
bool glyph_lit(int glyph, int row, int col)
{
    return ((kGlyphs[glyph][row] >> (kGlyphColumns - 1 - col)) & 1) != 0;
}


// ---------------------------------------------------------------------------

// ---------------------------------------------------------------------------
// The board. One set of checks per board header (`boards/`): `build.sh` compiles this file once for each,
// naming it with a `-D`. Everything after these four functions is the same code on every board.
// ---------------------------------------------------------------------------

#if defined(RELAY_NATIVE_BOARD_GUITION_JC8012P4A1C)

// The JC8012P4A1C: the glass is portrait, as the JD9365 scans it.
void check_panel_constants()
{
    CHECK(kLcdWidth == 800);
    CHECK(kLcdHeight == 1280);
    CHECK(kStripRows == 8);
    // The DSI driver has no mirror, so the half turn is `display.cpp`'s.
    CHECK(kPanelTurnsInSoftware);
    CHECK(std::strcmp(RELAY_BOARD_ID, "guition-jc8012p4a1c") == 0);
    CHECK(kUiScalePct == 75);
}

// The pins for this board, from its schematic. A mistyped one is a dark panel or a
// touch controller that does not answer, so the table is caught before a board is plugged in.
void check_board_pins()
{
    CHECK(kPinBacklight == 23);
    CHECK(kPinLcdReset == 27);
    CHECK(kPinTouchReset == 22);
    CHECK(kPinTouchInt == 21);
    CHECK(kPinI2cSda == 7);
    CHECK(kPinI2cScl == 8);
    CHECK(kPinBoot == 35);

    // No two signals share a pin.
    const int used[] = {kPinBacklight, kPinLcdReset, kPinTouchReset, kPinTouchInt, kPinI2cSda, kPinI2cScl, kPinBoot};
    const int n = static_cast<int>(sizeof used / sizeof used[0]);
    for (int i = 0; i < n; ++i) {
        for (int j = i + 1; j < n; ++j) {
            CHECK(used[i] != used[j]);
        }
    }
}

// The DSI link and its supply: two lanes at 1.5 Gbit/s, the pads on the chip's regulator channel 3 at 2.5 V.
void check_panel_timing()
{
    CHECK(kDsiLanes == 2);
    CHECK(kDsiLaneMbps == 1500);
    CHECK(kDsiPhyLdoChannel == 3);
    CHECK(kDsiPhyLdoMillivolts == 2500);
    // A frame is 880 by 1324 clocks at 70 MHz: about 60 a second.
    CHECK(kHsyncPulse + kHsyncBack + kLcdWidth + kHsyncFront == 880);
    CHECK(kVsyncPulse + kVsyncBack + kLcdHeight + kVsyncFront == 1324);
    CHECK(kDpiClockMhz == 70);
}

// The backlight is a PWM pin: ten bits of duty at 20 kHz, and full brightness is every bit set.
void check_backlight()
{
    CHECK(kI2cSpeedHz == 400000);
    CHECK(kBacklightPwmHz == 20000);
    CHECK(kBacklightDutyMax == 1023);
}

#else

void check_panel_constants()
{
    // The test screen's layout is drawn for this panel.
    CHECK(kLcdWidth == 800);
    CHECK(kLcdHeight == 480);
    CHECK(kStripRows == 8);
}

// The board's pins, as Elecrow names them for the CrowPanel Advance 7.0 at V1.2 and later. The data
// list is in the driver's order, B0 first. A mistyped pin shows on the bench as a wrong colour, so
// this catches the table before a board is plugged in.

// The board's pins, as Elecrow names them for the CrowPanel Advance 7.0 at V1.2 and later. The data
// list is in the driver's order, B0 first. A mistyped pin shows on the bench as a wrong colour, so
// this catches the table before a board is plugged in.
void check_board_pins()
{
    constexpr int kData[16] = {21, 47, 48, 45, 38, 9, 10, 11, 12, 13, 14, 7, 17, 18, 3, 46};
    for (int i = 0; i < 16; ++i) {
        CHECK(kPinData[i] == kData[i]);
    }
    CHECK(kPinPclk == 39);
    CHECK(kPinHsync == 40);
    CHECK(kPinVsync == 41);
    CHECK(kPinDe == 42);
    CHECK(kPinI2cSda == 15);
    CHECK(kPinI2cScl == 16);

    // No two signals share a pin, and none of them is GPIO0, which is the BOOT button.
    int used[16 + 6];
    int n = 0;
    for (int i = 0; i < 16; ++i) {
        used[n++] = kPinData[i];
    }
    used[n++] = kPinPclk;
    used[n++] = kPinHsync;
    used[n++] = kPinVsync;
    used[n++] = kPinDe;
    used[n++] = kPinI2cSda;
    used[n++] = kPinI2cScl;
    for (int i = 0; i < n; ++i) {
        CHECK(used[i] != 0);
        for (int j = i + 1; j < n; ++j) {
            CHECK(used[i] != used[j]);
        }
    }
}

// The porches and sync widths give the frame: 820 by 500 clocks. The rate `Kconfig.projbuild`
// quotes follows from that and the pixel clock, so a change to one of these is a change to the help.

// The porches and sync widths give the frame: 820 by 500 clocks. The rate `Kconfig.projbuild`
// quotes follows from that and the pixel clock, so a change to one of these is a change to the help.
void check_panel_timing()
{
    CHECK(kHsyncPulse == 4 && kHsyncBack == 8 && kHsyncFront == 8);
    CHECK(kVsyncPulse == 4 && kVsyncBack == 8 && kVsyncFront == 8);
    CHECK(kHsyncPulse + kHsyncBack + kLcdWidth + kHsyncFront == 820);
    CHECK(kVsyncPulse + kVsyncBack + kLcdHeight + kVsyncFront == 500);
}

// The STC8 is at 0x30 and the RTC at 0x51, on a 400 kHz bus. The backlight pair is one byte each,
// and each revision has its own. The two values for a revision are never the same byte.

// The STC8 is at 0x30 and the RTC at 0x51, on a 400 kHz bus. The backlight pair is one byte each,
// and each revision has its own. The two values for a revision are never the same byte.
void check_backlight()
{
    CHECK(kStc8Addr == 0x30);
    CHECK(kI2cSpeedHz == 400000);

    const stc8_backlight_commands v12 = stc8_backlight_for(true);
    CHECK(v12.on == 0x10);
    CHECK(v12.off == 0x05);

    const stc8_backlight_commands v13 = stc8_backlight_for(false);
    CHECK(v13.on == 0);
    CHECK(v13.off == 245);

    CHECK(v12.on != v12.off);
    CHECK(v13.on != v13.off);

    // A GT911: five fingers, and a product ID of "911" and a NUL. A GT9271's ID is another board's.
    CHECK(kTouchMaxPoints == 5);
    // Two frame buffers are flipped by handing the driver one of its own, which skips its mirror.
    CHECK(kPanelTurnsInSoftware);
    CHECK(std::strcmp(RELAY_BOARD_ID, "crowpanel-adv7") == 0);
    const uint8_t id[4] = {'9', '1', '1', 0};
    CHECK(gt911_id_matches(id));
    const uint8_t other[4] = {'9', '2', '7', '1'};
    CHECK(!gt911_id_matches(other));
    const uint8_t longer[4] = {'9', '1', '1', '0'};
    CHECK(!gt911_id_matches(longer));
}

#endif

void check_rgb565()
{
    CHECK(rgb565_pack(255, 255, 255) == 0xFFFF);
    CHECK(rgb565_pack(0, 0, 0) == 0x0000);
    CHECK(rgb565_pack(255, 0, 0) == 0xF800);
    CHECK(rgb565_pack(0, 255, 0) == 0x07E0);
    CHECK(rgb565_pack(0, 0, 255) == 0x001F);
    // The low three bits of red and blue and the low two of green are dropped, so a
    // value just under a step reads as the step below it.
    CHECK(rgb565_pack(7, 3, 7) == 0x0000);
    CHECK(rgb565_pack(8, 4, 8) == 0x0821);
    // The bar colours are the packed values, so a hand-typed constant cannot drift.
    CHECK(kBlack == 0x0000);
    CHECK(kWhite == 0xFFFF);
    CHECK(kRed == 0xF800);
    CHECK(kYellow == 0xFFE0);
    CHECK(kCyan == 0x07FF);
    CHECK(kGreen == 0x07E0);
    CHECK(kMagenta == 0xF81F);
    CHECK(kBlue == 0x001F);
}

void check_rotation()
{
    CHECK(panel_rotation_valid(0));
    CHECK(panel_rotation_valid(180));
    CHECK(panel_rotation_valid(90) && panel_rotation_valid(270));
    CHECK(!panel_rotation_valid(1));
    CHECK(!panel_rotation_valid(181));
    CHECK(!panel_rotation_valid(-180));
    CHECK(!panel_rotation_valid(360));

    // Only 180 mirrors. Upright draws the frame as it is.
    CHECK(!panel_rotation_mirrors(0));
    CHECK(panel_rotation_mirrors(180));
    CHECK(!panel_rotation_mirrors(90));
    // A quarter turn is portrait, and every turn maps the picture onto the glass and back.
    CHECK(panel_logical_width(90) == kLcdHeight && panel_logical_height(270) == kLcdWidth);
    CHECK(panel_logical_width(180) == kLcdWidth);
    for (int deg : {0, 90, 180, 270}) {
        const int lw = panel_logical_width(deg), lh = panel_logical_height(deg);
        for (int lx : {0, 7, lw - 1}) {
            for (int ly : {0, 13, lh - 1}) {
                const int px = panel_physical_x(lx, ly, deg), py = panel_physical_y(lx, ly, deg);
                CHECK(px >= 0 && px < kLcdWidth && py >= 0 && py < kLcdHeight);
                CHECK(panel_logical_x(px, py, deg) == lx && panel_logical_y(px, py, deg) == ly);
            }
        }
    }
    // At 90 the picture's top-left is the glass's top-right.
    CHECK(panel_physical_x(0, 0, 90) == kLcdWidth - 1 && panel_physical_y(0, 0, 90) == 0);
    CHECK(panel_physical_x(0, 0, 270) == 0 && panel_physical_y(0, 0, 270) == kLcdHeight - 1);
}

// The controller's report, and where it lands on the picture.
void check_touch()
{
#if !defined(RELAY_TOUCH_GSL3680)
    touch_raw t;
    CHECK(kGt911AddrPrimary == 0x5D);
    CHECK(kGt911AddrAlternate == 0x14);

    // Ready, one point at (0x0123, 0x00A5) = (291, 165).
    const uint8_t one[kGt911ReadBytes] = {0x81, 0x00, 0x23, 0x01, 0xA5, 0x00, 0x10, 0x00, 0x00};
    CHECK(gt911_decode(one, &t) == touch_report::pressed);
    CHECK(t.pressed && t.x == 291 && t.y == 165);

    // Ready with no points: the finger is up.
    const uint8_t up[kGt911ReadBytes] = {0x80};
    t = {true, 5, 6};
    CHECK(gt911_decode(up, &t) == touch_report::released);
    CHECK(!t.pressed);

    // Not ready: the bytes are stale and the state stands, whatever they say.
    const uint8_t stale[kGt911ReadBytes] = {0x01, 0x00, 0x23, 0x01, 0xA5, 0x00};
    t = {true, 7, 8};
    CHECK(gt911_decode(stale, &t) == touch_report::none);
    CHECK(t.pressed && t.x == 7 && t.y == 8);

    // More points than the chip tracks is bus noise, not a release.
    const uint8_t noisy[kGt911ReadBytes] = {0x8F};
    CHECK(gt911_decode(noisy, &t) == touch_report::none);
    CHECK(t.pressed);
#endif

    // The far corner of this board's glass: (799, 479) on the CrowPanel.
    const int W = kLcdWidth - 1;
    const int H = kLcdHeight - 1;
    // Upright: positions pass through, and a report past the edge is pulled onto it.
    CHECK(touch_logical_x(0, 0, 0) == 0 && touch_logical_y(0, 0, 0) == 0);
    CHECK(touch_logical_x(W, H, 0) == W && touch_logical_y(W, H, 0) == H);
    CHECK(touch_logical_x(400, 100, 0) == 400 && touch_logical_y(400, 100, 0) == 100);
    CHECK(touch_logical_x(W + 101, -3, 0) == W && touch_logical_y(W + 101, -3, 0) == 0);
    // Turned: both axes mirror, so the corners swap and the centre stays near the centre.
    CHECK(touch_logical_x(0, 0, 180) == W && touch_logical_y(0, 0, 180) == H);
    CHECK(touch_logical_x(W, H, 180) == 0 && touch_logical_y(W, H, 180) == 0);
    CHECK(touch_logical_x(100, 100, 180) == W - 100 && touch_logical_y(100, 100, 180) == H - 100);
    CHECK(touch_logical_x(W + 101, -3, 180) == 0 && touch_logical_y(W + 101, -3, 180) == H);
    // A quarter turn: the glass's top-right is the picture's top-left at 90.
    CHECK(touch_logical_x(W, 0, 90) == 0 && touch_logical_y(W, 0, 90) == 0);
    CHECK(touch_logical_x(0, H, 270) == 0 && touch_logical_y(0, H, 270) == 0);
}

void check_settings_text()
{
    char field[33];

    settings_set_text(field, sizeof field, "Office-5G");
    CHECK(strcmp(field, "Office-5G") == 0);

    settings_set_text(field, sizeof field, "");
    CHECK(field[0] == '\0');

    // Forty characters into a 33-byte field: the first 32 are kept and the field
    // ends in a terminator at 32. Nothing is written past it.
    const char *long_ssid = "ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789ABCD";
    CHECK(strlen(long_ssid) == 40);
    settings_set_text(field, sizeof field, long_ssid);
    CHECK(strlen(field) == 32);
    CHECK(field[32] == '\0');
    CHECK(memcmp(field, long_ssid, 32) == 0);

    // Exactly 32 characters fit, and the terminator is still at 32.
    settings_set_text(field, sizeof field, long_ssid + 8);
    CHECK(strlen(field) == 32);
    CHECK(field[32] == '\0');

    // A shorter value replaces a longer one: the new terminator ends it.
    settings_set_text(field, sizeof field, "x");
    CHECK(strlen(field) == 1);
    CHECK(field[1] == '\0');

    // A one-byte field holds only the terminator, and a zero-byte one is not written.
    char one[1] = {'q'};
    settings_set_text(one, sizeof one, "abc");
    CHECK(one[0] == '\0');
    char none[2] = {'q', 'z'};
    settings_set_text(none, 0, "abc");
    CHECK(none[0] == 'q' && none[1] == 'z');
}

// The rules for a stalled download, the video's pause and the one track heard.
void check_small_rules()
{
    CHECK(!update_format::download_stalled(100, update_format::kDownloadIdleSeconds - 1));
    CHECK(update_format::download_stalled(100, update_format::kDownloadIdleSeconds));
    CHECK(update_format::download_stalled(update_format::kMaxDownloadSeconds + 1, 0));

    // Not paused past the millisecond counter's half way, and a pause over its wrap still ends.
    video_pause pause;
    CHECK(!pause.paused(0x80000001u));
    pause.start(0xFFFFFFF0u, 100);
    CHECK(pause.paused(0xFFFFFFF0u) && pause.paused(50) && !pause.paused(84) && !pause.paused(0x80000100u));

    heard_t h = {};
    char drop[HEARD_SID_BYTES];
    CHECK(!heard_choose(&h, drop));
    heard_add(&h, "alice", "TR_a");
    heard_add(&h, "bob", "TR_b");
    CHECK(heard_choose(&h, drop) && drop[0] == '\0' && strcmp(h.chosen, "TR_a") == 0);
    CHECK(!heard_choose(&h, drop));
    // Alice mutes or leaves: Bob, who was already talking, is taken.
    heard_forget(&h, "alice");
    CHECK(heard_choose(&h, drop) && strcmp(drop, "TR_a") == 0 && strcmp(h.chosen, "TR_b") == 0);
    // Bob leaves and nobody is left: nothing is held, so the next talker is heard.
    heard_forget(&h, "bob");
    CHECK(heard_choose(&h, drop) && strcmp(drop, "TR_b") == 0 && h.chosen[0] == '\0');
    heard_add(&h, "carol", "TR_c");
    CHECK(heard_choose(&h, drop) && strcmp(h.chosen, "TR_c") == 0);
    for (int i = 0; i < HEARD_MAX + 3; ++i) {
        heard_add(&h, "crowd", "TR_x");
    }
    CHECK(h.count == HEARD_MAX);
}

void check_wifi_policy()
{
    CHECK(wifi_retry_after_drop(true, true, 8, false));   // the access point's own reason 8
    CHECK(!wifi_retry_after_drop(true, true, 8, true));   // the panel asked to leave
    CHECK(wifi_retry_after_drop(true, true, 201, true));
    CHECK(!wifi_retry_after_drop(false, true, 201, false) && !wifi_retry_after_drop(true, false, 201, false));

    // No SSID means no radio. Empty and missing both count.
    CHECK(!wifi_should_start(""));
    CHECK(!wifi_should_start(nullptr));
    CHECK(wifi_should_start("Office-5G"));
    char full[33];
    memset(full, 'S', 32);
    full[32] = '\0';
    CHECK(wifi_should_start(full));

    // An empty password is an open network. Anything else is WPA2, and a single
    // space is a password.
    CHECK(wifi_is_open(""));
    CHECK(wifi_is_open(nullptr));
    CHECK(!wifi_is_open("correct horse"));
    CHECK(!wifi_is_open(" "));
}

void check_glyphs()
{
    // Every character the screen prints has its own glyph, and none is blank.
    const char *drawn = "0123456789.VXP";
    const int count = static_cast<int>(strlen(drawn));
    for (int i = 0; i < count; ++i) {
        const int g = glyph_index(drawn[i]);
        CHECK(g != kSpaceIndex);
        bool any = false;
        for (int r = 0; r < kGlyphRows; ++r) {
            CHECK((kGlyphs[g][r] & ~0x1F) == 0);
            any = any || kGlyphs[g][r] != 0;
        }
        CHECK(any);
        for (int j = i + 1; j < count; ++j) {
            CHECK(g != glyph_index(drawn[j]));
        }
    }

    // The digits map to their own values.
    for (char d = '0'; d <= '9'; ++d) {
        CHECK(glyph_index(d) == d - '0');
    }

    // The version string is drawn in full, so every character in it has a glyph.
    // A version with a letter the font lacks would print a gap, and this fails
    // first.
    for (const char *p = RELAY_FW_VERSION; *p != '\0'; ++p) {
        CHECK(glyph_index(*p) != kSpaceIndex);
    }

    // Space, and anything the screen never prints, is blank. Unknown characters are
    // handled, not read past the table.
    CHECK(glyph_index(' ') == kSpaceIndex);
    CHECK(glyph_index('#') == kSpaceIndex);
    CHECK(glyph_index('@') == kSpaceIndex);
    CHECK(glyph_index('\0') == kSpaceIndex);
    for (int r = 0; r < kGlyphRows; ++r) {
        CHECK(kGlyphs[kSpaceIndex][r] == 0);
    }
    for (int r = 0; r < kGlyphRows; ++r) {
        for (int c = 0; c < kGlyphColumns; ++c) {
            CHECK(!text_lit(" ", 1, 1, 0, 0, c, r));
        }
    }
    // The characters added for the setup screen have glyphs of their own (#1267).
    CHECK(glyph_index('Q') != kSpaceIndex);
    CHECK(glyph_index('a') != kSpaceIndex);
    CHECK(glyph_index('-') != kSpaceIndex);
    CHECK(glyph_index('/') != kSpaceIndex);
    CHECK(glyph_index(':') != kSpaceIndex);

    // Shape checks, so a glyph filed under the wrong letter fails here and not on the
    // panel. V, X and 8 are symmetric left to right. P has a full stem on the left.
    for (int r = 0; r < kGlyphRows; ++r) {
        for (int c = 0; c < kGlyphColumns; ++c) {
            CHECK(glyph_lit(11, r, c) == glyph_lit(11, r, kGlyphColumns - 1 - c));
            CHECK(glyph_lit(12, r, c) == glyph_lit(12, r, kGlyphColumns - 1 - c));
            CHECK(glyph_lit(8, r, c) == glyph_lit(8, r, kGlyphColumns - 1 - c));
        }
        CHECK(glyph_lit(13, r, 0));
    }
    // A full stop sits on the baseline: nothing in the top five rows.
    for (int r = 0; r < 5; ++r) {
        for (int c = 0; c < kGlyphColumns; ++c) {
            CHECK(!glyph_lit(10, r, c));
        }
    }
    CHECK(glyph_lit(10, 6, 1) && glyph_lit(10, 6, 2) && !glyph_lit(10, 6, 0) && !glyph_lit(10, 6, 3));
}

// Every character the setup screen prints has a glyph: the network name's, the
// passphrase's and the page's address.

void check_test_screen_bars_and_border()
{
    // Eight bars, each 100 pixels wide, read along y = 200: below the marker and above
    // the bottom of the bars. The first bar starts inside the border, which is white,
    // and the last ends where the border starts.
    const uint16_t bars[8] = {kWhite, kYellow, kCyan, kGreen, kMagenta, kRed, kBlue, kBlack};
    for (int i = 0; i < 8; ++i) {
        const int left = i == 0 ? 6 : 100 * i;
        const int right = i == 7 ? 793 : 100 * i + 99;
        CHECK(screen(left, 200) == bars[i]);
        CHECK(screen(right, 200) == bars[i]);
    }

    // Every edge between two bars: the last pixel of one and the first of the next.
    for (int e = 100; e < 800; e += 100) {
        CHECK(screen(e - 1, 200) == bars[e / 100 - 1]);
        CHECK(screen(e, 200) == bars[e / 100]);
    }

    // The bars end at row 319, and the background starts at row 320.
    CHECK(screen(100, 319) == kYellow);
    CHECK(screen(100, 320) == kBlack);
    CHECK(screen(650, 319) == kBlue);

    // The border is white on all four sides. The left side is white like bar 0, so
    // the right, top and bottom are the ones that show it. The pixels at x=0 and
    // x=799 are on the border, and the bars are inside it.
    CHECK(screen(0, 0) == kWhite);
    CHECK(screen(kLcdWidth - 1, kLcdHeight - 1) == kWhite);
    CHECK(screen(kLcdWidth - 1, 200) == kWhite);
    CHECK(screen(0, 200) == kWhite);
    CHECK(screen(400, 5) == kWhite);
    CHECK(screen(400, 6) == kMagenta);
    CHECK(screen(kLcdWidth - 7, 200) == kBlack);
    CHECK(screen(kLcdWidth - 6, 200) == kWhite);
    CHECK(screen(400, kLcdHeight - 7) == kBlack);
    CHECK(screen(400, kLcdHeight - 6) == kWhite);
}

void check_test_screen_marker_title_version()
{
    // The red square: 40 pixels, from (16, 16) to (55, 55).
    CHECK(screen(16, 16) == kRed);
    CHECK(screen(55, 55) == kRed);
    CHECK(screen(15, 16) != kRed);
    CHECK(screen(56, 16) != kRed);
    CHECK(screen(16, 15) != kRed);
    CHECK(screen(16, 56) != kRed);

    // "RELAY" at scale 8: 232 pixels wide, starting at x=284, rows 340 to 395. R's top row is
    // 0x1E, so its first four columns are on and its fifth is off; E's top row is full and its
    // last row is full too. Each glyph pixel is eight screen pixels square.
    CHECK(screen(283, 340) == kBlack);
    CHECK(screen(284, 340) == kWhite);   // R, top-left
    CHECK(screen(315, 340) == kWhite);   // R, top row, fourth column
    CHECK(screen(316, 340) == kBlack);   // R, top row, the fifth column is off
    CHECK(screen(332, 340) == kWhite);   // E, top-left
    CHECK(screen(371, 340) == kWhite);   // E, top-right
    CHECK(screen(284, 395) == kWhite);   // R, last row of the stem
    CHECK(screen(292, 395) == kBlack);   // R, last row, the second column is off
    CHECK(screen(284, 396) == kBlack);   // one row below the title

    // The version at scale 4 with the firmware's string: "0.1.0" is 116 pixels wide,
    // starting at x=342, rows 420 to 447.
    CHECK(screen(342, 420) == kBlack);   // '0', top-left corner, unlit in its shape
    CHECK(screen(346, 420) == kWhite);   // '0', top row, second column
    CHECK(screen(366, 440) == kBlack);   // '.', the first column of its row
    CHECK(screen(370, 440) == kWhite);   // '.', lit in row 5
    CHECK(screen(458, 424) == kBlack);   // one pixel past the last glyph
    CHECK(screen(342 - 1, 420) == kBlack);
}

void check_text_clipping()
{
    // A single "1": lit where its glyph is, and nothing before the origin, above,
    // below, to the right of the text, or past its last glyph.
    CHECK(text_lit("1", 1, 4, 100, 420, 108, 420));
    CHECK(!text_lit("1", 1, 4, 100, 420, 99, 420));
    CHECK(!text_lit("1", 1, 4, 100, 420, 108, 419));
    CHECK(!text_lit("1", 1, 4, 100, 420, 108, 448));
    CHECK(!text_lit("1", 1, 4, 100, 420, 124, 420));

    // The gap between two glyphs is never lit.
    CHECK(!text_lit("11", 2, 4, 100, 420, 120, 420));
    CHECK(!text_lit("11", 2, 4, 100, 420, 123, 424));

    // A string wider than the panel starts off the left edge. The 80-character
    // version is 1916 pixels wide, so its origin is -558. Pixel x=0 is the seventh
    // column of the 24th character, a full stop, whose row 5 is lit in column 1.
    char longv[81];
    for (int i = 0; i < 80; ++i) {
        longv[i] = (i % 4 == 1 || i % 4 == 3) ? '.' : static_cast<char>('0' + (i % 4 == 0 ? 0 : 1));
    }
    longv[80] = '\0';
    CHECK(text_width(80, 4) == 1916);
    const int origin = (kLcdWidth - text_width(80, 4)) / 2;
    CHECK(origin == -558);
    CHECK(text_lit(longv, 80, 4, origin, 420, 0, 440));
    CHECK(!text_lit(longv, 80, 4, origin, 420, 0, 420));

    // The whole frame with that string never reads past its terminator, and it
    // draws. Run under -fsanitize=address, this is the check that the clip holds.
    int lit = 0;
    for (int y = 0; y < kLcdHeight; ++y) {
        for (int x = 0; x < kLcdWidth; ++x) {
            lit += test_screen_pixel(x, y, longv, 80) == kWhite ? 1 : 0;
        }
    }
    CHECK(lit > 0);
}

void check_strip_schedule()
{
    // The panel's rows, eight to a strip, all full: sixty strips on the CrowPanel's 480 rows, and a
    // hundred and sixty on the 1280 of the Waveshare board.
    const int full = kLcdHeight / kStripRows;
    CHECK(kLcdHeight % kStripRows == 0);
    CHECK(strip_count(kLcdHeight, kStripRows) == full);
    const strip_span first = strip_at(0, kLcdHeight, kStripRows);
    CHECK(first.y0 == 0 && first.rows == 8);
    const strip_span last = strip_at(full - 1, kLcdHeight, kStripRows);
    CHECK(last.y0 == kLcdHeight - 8 && last.rows == 8);

    // Every row is covered exactly once, in order, for the real panels and for heights
    // that do not divide evenly. A short last strip covers only the rows left.
    const int heights[] = {1280, 480, 470, 9, 8, 7, 1};
    for (int height : heights) {
        int covered[1280] = {};
        int next_row = 0;
        const int strips = strip_count(height, kStripRows);
        for (int i = 0; i < strips; ++i) {
            const strip_span s = strip_at(i, height, kStripRows);
            CHECK(s.y0 == next_row);
            CHECK(s.rows > 0 && s.rows <= kStripRows);
            for (int r = 0; r < s.rows; ++r) {
                covered[s.y0 + r] += 1;
            }
            next_row = s.y0 + s.rows;
        }
        CHECK(next_row == height);
        for (int y = 0; y < height; ++y) {
            CHECK(covered[y] == 1);
        }
    }

    // A 470-row panel ends in a six-row strip, and that strip is the one that writes
    // only its six rows and leaves the rest of the buffer alone.
    const strip_span short_last = strip_at(58, 470, kStripRows);
    CHECK(short_last.y0 == 464 && short_last.rows == 6);

    // render_strip: the last full strip of the real panel, rows 472 to 479. Each row
    // is filled from its own y, and the buffer holds exactly rows times width pixels.
    static uint16_t buf[kStripRows * kLcdWidth];
    auto row_pixel = [](int, int y) { return static_cast<uint16_t>(y); };
    render_strip(row_pixel, last.y0, last.rows, kLcdWidth, buf);
    for (int r = 0; r < last.rows; ++r) {
        CHECK(buf[r * kLcdWidth + 0] == last.y0 + r);
        CHECK(buf[r * kLcdWidth + 400] == last.y0 + r);
        CHECK(buf[r * kLcdWidth + kLcdWidth - 1] == last.y0 + r);
    }

    // The short strip writes six rows and not one pixel more.
    for (int i = 0; i < kStripRows * kLcdWidth; ++i) {
        buf[i] = 0xAAAA;
    }
    render_strip(row_pixel, short_last.y0, short_last.rows, kLcdWidth, buf);
    CHECK(buf[0] == 464);
    CHECK(buf[6 * kLcdWidth - 1] == 469);
    CHECK(buf[6 * kLcdWidth] == 0xAAAA);

    // The strip path paints what the pixel calls say, including the last strip.
    render_strip([](int x, int y) { return screen(x, y); }, last.y0, last.rows, kLcdWidth, buf);
    for (int r = 0; r < last.rows; ++r) {
        for (int x = 0; x < kLcdWidth; x += 37) {
            CHECK(buf[r * kLcdWidth + x] == screen(x, last.y0 + r));
        }
    }
}

void check_mirror_180()
{
    // The panel shows the frame the firmware drew, turned over in both axes for 180
    // degrees (`esp_lcd_panel_mirror`). What a pixel on the panel shows is the
    // logical pixel at its mirror image when mirrored, and the same pixel otherwise.
    auto shown = [](int deg, int px, int py) {
        const bool mirror = panel_rotation_mirrors(deg);
        return screen(mirror ? kLcdWidth - 1 - px : px, mirror ? kLcdHeight - 1 - py : py);
    };

    // The 180 output is the 0 output turned over in both axes, everywhere on the
    // panel. This is the whole check; the cases below say what it looks like.
    for (int py = 0; py < kLcdHeight; ++py) {
        for (int px = 0; px < kLcdWidth; ++px) {
            CHECK(shown(180, px, py) == shown(0, kLcdWidth - 1 - px, kLcdHeight - 1 - py));
        }
    }

    // Concretely: the marker moves to the bottom-right corner, and the bars read in
    // reverse, so the black bar is on the left.
    CHECK(shown(0, 16, 16) == kRed);
    CHECK(shown(180, kLcdWidth - 17, kLcdHeight - 17) == kRed);
    CHECK(shown(180, 16, 16) == kBlack);
    CHECK(shown(0, 50, 200) == kWhite);
    CHECK(shown(180, 50, kLcdHeight - 201) == kBlack);
    CHECK(shown(0, 750, 200) == kBlack);
    CHECK(shown(180, 750, kLcdHeight - 201) == kWhite);
}


// ---------------------------------------------------------------------------
// The setup network (#1267)
// ---------------------------------------------------------------------------

// A schema 1 blob: the first 272 bytes of the struct, with the schema it was written with.

void check_ipv4_parse()
{
    uint8_t a[4] = {9, 9, 9, 9};
    CHECK(ipv4_parse("192.168.1.50", a) && a[0] == 192 && a[1] == 168 && a[2] == 1 && a[3] == 50);
    CHECK(ipv4_parse("0.0.0.0", a) && a[0] == 0 && a[3] == 0);
    CHECK(ipv4_parse("255.255.255.255", a) && a[0] == 255 && a[3] == 255);
    CHECK(!ipv4_parse("256.1.1.1", a));
    CHECK(!ipv4_parse("1.2.3", a));
    CHECK(!ipv4_parse("1.2.3.4.5", a));
    CHECK(!ipv4_parse("1.2.3.", a));
    CHECK(!ipv4_parse(".1.2.3", a));
    CHECK(!ipv4_parse("1..2.3", a));
    CHECK(!ipv4_parse("01.2.3.4", a));   // a leading zero is refused
    CHECK(!ipv4_parse("1.2.3.04", a));
    CHECK(!ipv4_parse("1.2.3.a", a));
    CHECK(!ipv4_parse(" 1.2.3.4", a));
    CHECK(!ipv4_parse("1.2.3.4 ", a));
    CHECK(!ipv4_parse("", a));
    CHECK(!ipv4_parse(nullptr, a));
    CHECK(!ipv4_parse("1234.1.1.1", a));
}

void check_ipv4_mask_and_hosts()
{
    int prefix = 0;
    const uint8_t m24[4] = {255, 255, 255, 0};
    CHECK(ipv4_mask_prefix(m24, &prefix) && prefix == 24);
    const uint8_t m30[4] = {255, 255, 255, 252};
    CHECK(ipv4_mask_prefix(m30, &prefix) && prefix == 30);
    const uint8_t m8[4] = {255, 0, 0, 0};
    CHECK(ipv4_mask_prefix(m8, &prefix) && prefix == 8);
    const uint8_t bad[4] = {255, 0, 255, 0};  // not a run of ones
    CHECK(!ipv4_mask_prefix(bad, &prefix));
    const uint8_t gap[4] = {255, 255, 254, 255};
    CHECK(!ipv4_mask_prefix(gap, &prefix));

    const uint8_t lan[4] = {192, 168, 1, 1};
    const uint8_t zero[4] = {0, 0, 0, 0};
    const uint8_t lo[4] = {127, 0, 0, 1};
    const uint8_t multicast[4] = {224, 0, 0, 1};
    const uint8_t all_ones[4] = {255, 255, 255, 255};
    CHECK(ipv4_unicast_host(lan));
    CHECK(!ipv4_unicast_host(zero));
    CHECK(!ipv4_unicast_host(lo));
    CHECK(!ipv4_unicast_host(multicast));
    CHECK(!ipv4_unicast_host(all_ones));
}

void check_static_ip_rules()
{
    const uint8_t mask24[4] = {255, 255, 255, 0};
    const uint8_t gw[4] = {192, 168, 1, 1};
    const uint8_t dns[4] = {192, 168, 1, 1};
    const uint8_t none[4] = {0, 0, 0, 0};

    // A sound static configuration.
    const uint8_t good[4] = {192, 168, 1, 50};
    CHECK(static_ip_problem(good, mask24, gw, dns, none) == ip_problem::none);
    // A secondary DNS is optional, and a usable one is accepted.
    const uint8_t dns2[4] = {8, 8, 8, 8};
    CHECK(static_ip_problem(good, mask24, gw, dns, dns2) == ip_problem::none);

    // Each refusal is for the rule it breaks.
    const uint8_t network[4] = {192, 168, 1, 0};
    const uint8_t broadcast[4] = {192, 168, 1, 255};
    CHECK(static_ip_problem(network, mask24, gw, dns, none) == ip_problem::network_address);
    CHECK(static_ip_problem(broadcast, mask24, gw, dns, none) == ip_problem::broadcast_address);
    const uint8_t zero_addr[4] = {0, 0, 0, 0};
    CHECK(static_ip_problem(zero_addr, mask24, gw, dns, none) == ip_problem::address);
    const uint8_t loopback[4] = {127, 0, 0, 2};
    CHECK(static_ip_problem(loopback, mask24, gw, dns, none) == ip_problem::address);

    const uint8_t bad_mask[4] = {255, 0, 255, 0};
    CHECK(static_ip_problem(good, bad_mask, gw, dns, none) == ip_problem::mask);
    const uint8_t mask31[4] = {255, 255, 255, 254};
    CHECK(static_ip_problem(good, mask31, gw, dns, none) == ip_problem::mask);
    const uint8_t mask4[4] = {240, 0, 0, 0};
    CHECK(static_ip_problem(good, mask4, gw, dns, none) == ip_problem::mask);

    // The gateway: off the subnet, the network or broadcast address, the address itself, or
    // unusable.
    const uint8_t off[4] = {192, 168, 2, 1};
    CHECK(static_ip_problem(good, mask24, off, dns, none) == ip_problem::gateway_off_subnet);
    CHECK(static_ip_problem(good, mask24, network, dns, none) == ip_problem::gateway);
    CHECK(static_ip_problem(good, mask24, broadcast, dns, none) == ip_problem::gateway);
    CHECK(static_ip_problem(good, mask24, good, dns, none) == ip_problem::gateway_is_address);
    CHECK(static_ip_problem(good, mask24, zero_addr, dns, none) == ip_problem::gateway);

    // The primary DNS is required; the secondary is optional but must be usable if given.
    CHECK(static_ip_problem(good, mask24, gw, zero_addr, none) == ip_problem::dns_primary);
    const uint8_t bad_dns2[4] = {224, 0, 0, 1};
    CHECK(static_ip_problem(good, mask24, gw, dns, bad_dns2) == ip_problem::dns_secondary);

    // A /30 with two usable addresses works: address and gateway.
    const uint8_t m30[4] = {255, 255, 255, 252};
    const uint8_t a30[4] = {10, 0, 0, 1};
    const uint8_t g30[4] = {10, 0, 0, 2};
    CHECK(static_ip_problem(a30, m30, g30, dns, none) == ip_problem::none);
    // Every problem has a message, and the none case has none.
    CHECK(ip_problem_text(ip_problem::none)[0] == '\0');
    CHECK(ip_problem_text(ip_problem::gateway_off_subnet)[0] != '\0');
}

void check_ssid_and_password()
{
    CHECK(setup_ssid_problem(0) != nullptr);
    CHECK(setup_ssid_problem(1) == nullptr);
    CHECK(setup_ssid_problem(32) == nullptr);
    CHECK(setup_ssid_problem(33) != nullptr);

    // Empty is an open network, 8 to 63 is WPA2, and 1 to 7 and 64 and up are refused.
    CHECK(setup_password_problem(0) == nullptr);
    CHECK(setup_password_problem(7) != nullptr);
    CHECK(setup_password_problem(8) == nullptr);
    CHECK(setup_password_problem(63) == nullptr);
    CHECK(setup_password_problem(64) != nullptr);
}

void check_form_codecs()
{
    // An encoded body with a line break in a value (a pasted field) is decoded. A bad escape
    // is refused.
    setup_form_t f = {};
    CHECK(setup_form_parse("ssid=A%0ABC&vxp=https%3A%2F%2F10.0.0.5", &f) != nullptr);
    CHECK(setup_form_parse("ssid=Office&pass=%ZZ&vxp=https%3A%2F%2F10.0.0.5", &f) != nullptr);
    // An absent password is still an open network; only a malformed one is refused.
    CHECK(setup_form_parse("ssid=Office&vxp=https%3A%2F%2F10.0.0.5", &f) == nullptr);
    CHECK(f.password[0] == '\0');
}

void check_passphrase()
{
    // The alphabet has no look-alikes, and its length is the one the check assumes.
    CHECK(sizeof kSetupPassphraseAlphabet - 1 == 32);
    for (const char *p = "01OI"; *p != '\0'; ++p) {
        CHECK(strchr(kSetupPassphraseAlphabet, *p) == nullptr);
    }
    CHECK(kSetupPassphraseLength >= 12);

    // Every byte is accepted, and each of the 32 characters is drawn by eight of the 256
    // bytes: the mapping is even, so no character is more likely than another.
    int counts[256] = {0};
    for (int r = 0; r < 256; ++r) {
        char c = 0;
        CHECK(setup_passphrase_char(static_cast<uint8_t>(r), &c));
        CHECK(c != '\0');
        CHECK(strchr(kSetupPassphraseAlphabet, c) != nullptr);
        counts[static_cast<unsigned char>(c)]++;
    }
    for (const char *p = kSetupPassphraseAlphabet; *p != '\0'; ++p) {
        CHECK(counts[static_cast<unsigned char>(*p)] == 8);
    }
}

void check_ssid_for_mac()
{
    const uint8_t mac[6] = {0x24, 0x0A, 0xC4, 0x12, 0x3F, 0x9A};
    char name[17];
    setup_ssid_for_mac(mac, name);
    CHECK(strcmp(name, "Relay-Panel-3F9A") == 0);
    CHECK(strlen(name) == 16);
    const uint8_t low[6] = {0, 0, 0, 0, 0x00, 0x0B};
    setup_ssid_for_mac(low, name);
    CHECK(strcmp(name, "Relay-Panel-000B") == 0);
}

void check_setup_peers()
{
    // Clients of the setup network: .2 to .254 of 192.168.4.0/24.
    CHECK(setup_peer_allowed(0xC0A80402));  // 192.168.4.2
    CHECK(setup_peer_allowed(0xC0A804FE));  // 192.168.4.254
    CHECK(!setup_peer_allowed(0xC0A80401)); // the board's own address
    CHECK(!setup_peer_allowed(0xC0A80400)); // the network address
    CHECK(!setup_peer_allowed(0xC0A804FF)); // broadcast
    CHECK(!setup_peer_allowed(0xC0A80502)); // 192.168.5.2
    CHECK(!setup_peer_allowed(0x0A000005)); // 10.0.0.5, the building's network
    CHECK(!setup_peer_allowed(0x7F000001)); // loopback

    // The page's socket is dual-stack: an IPv4 client arrives as ::ffff:a.b.c.d.
    uint32_t mapped = 0;
    const uint8_t v4_in_v6[16] = {0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0xFF, 0xFF, 192, 168, 4, 2};
    CHECK(setup_peer_from_mapped_v6(v4_in_v6, &mapped));
    CHECK(mapped == 0xC0A80402);
    CHECK(setup_peer_allowed(mapped));
    const uint8_t link_local[16] = {0xFE, 0x80, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1};
    CHECK(!setup_peer_from_mapped_v6(link_local, &mapped));
    const uint8_t v4_compatible[16] = {0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 192, 168, 4, 2};
    CHECK(!setup_peer_from_mapped_v6(v4_compatible, &mapped));
}

void check_setup_wifi_qr()
{
    char qr[96];
    CHECK(setup_wifi_qr("VXP-Display-9330", "KAC9PKYRZ55V", qr, sizeof qr));
    CHECK(std::strcmp(qr, "WIFI:T:WPA;S:VXP-Display-9330;P:KAC9PKYRZ55V;;") == 0);
    // The format's special characters are escaped in the name and the password, and only there.
    CHECK(setup_wifi_qr("a;b", "c:d\\e", qr, sizeof qr));
    CHECK(std::strcmp(qr, "WIFI:T:WPA;S:a\\;b;P:c\\:d\\\\e;;") == 0);
    // A buffer one byte short is refused and left empty, never cut into a code that joins the wrong network.
    char exact[47];
    CHECK(setup_wifi_qr("VXP-Display-9330", "KAC9PKYRZ55V", exact, sizeof exact));
    char short_by_one[46];
    CHECK(!setup_wifi_qr("VXP-Display-9330", "KAC9PKYRZ55V", short_by_one, sizeof short_by_one));
    CHECK(short_by_one[0] == '\0');
}

void check_setup_dns()
{
    // A query for captive.apple.com, type A, as an iPhone sends it, with an EDNS record after the question.
    const uint8_t query[] = {0x12, 0x34, 0x01, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01,
                             7, 'c', 'a', 'p', 't', 'i', 'v', 'e', 5, 'a', 'p', 'p', 'l', 'e', 3, 'c', 'o', 'm', 0,
                             0x00, 0x01, 0x00, 0x01,
                             0x00, 0x00, 0x29, 0x10, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00};
    const size_t question_end = 12 + 19 + 4;
    uint8_t out[512];
    const size_t n = setup_dns_answer(query, sizeof query, kSetupHostAddress, out, sizeof out);
    CHECK(n == question_end + 16);
    CHECK(out[0] == 0x12 && out[1] == 0x34);    // the query's id
    CHECK(out[2] == 0x85 && out[3] == 0x80);    // a response, authoritative, RD kept, no error
    CHECK(out[5] == 1 && out[7] == 1 && out[11] == 0);  // one question, one answer, the EDNS record dropped
    CHECK(std::memcmp(out + 12, query + 12, question_end - 12) == 0);
    const uint8_t *a = out + question_end;
    CHECK(a[0] == 0xC0 && a[1] == 0x0C && a[3] == 1 && a[5] == 1 && a[9] == 10 && a[11] == 4);
    CHECK(a[12] == 192 && a[13] == 168 && a[14] == 4 && a[15] == 1);

    // AAAA: the name exists and has no such record, so the phone asks for A without waiting.
    uint8_t aaaa[sizeof query];
    std::memcpy(aaaa, query, sizeof query);
    aaaa[12 + 19 + 1] = 28;
    CHECK(setup_dns_answer(aaaa, sizeof aaaa, kSetupHostAddress, out, sizeof out) == question_end);
    CHECK(out[3] == 0x80 && out[7] == 0);

    // No reply: a response, another opcode, two questions, a name that runs off the end, a short buffer.
    uint8_t bad[sizeof query];
    std::memcpy(bad, query, sizeof query);
    bad[2] = 0x81;
    CHECK(setup_dns_answer(bad, sizeof bad, kSetupHostAddress, out, sizeof out) == 0);
    std::memcpy(bad, query, sizeof query);
    bad[2] = 0x28;  // opcode 5, an update
    CHECK(setup_dns_answer(bad, sizeof bad, kSetupHostAddress, out, sizeof out) == 0);
    std::memcpy(bad, query, sizeof query);
    bad[5] = 2;
    CHECK(setup_dns_answer(bad, sizeof bad, kSetupHostAddress, out, sizeof out) == 0);
    CHECK(setup_dns_answer(query, 20, kSetupHostAddress, out, sizeof out) == 0);
    std::memcpy(bad, query, sizeof query);
    bad[12] = 0xC0;  // a compressed name in a question
    CHECK(setup_dns_answer(bad, sizeof bad, kSetupHostAddress, out, sizeof out) == 0);
    CHECK(setup_dns_answer(query, sizeof query, kSetupHostAddress, out, question_end + 15) == 0);
}

void check_failure_reasons()
{
    // The reasons the station reports, by ESP-IDF's codes.
    CHECK(setup_failure_from_reason(201) == setup_failure::network_not_found);
    CHECK(setup_failure_from_reason(202) == setup_failure::wrong_password);
    CHECK(setup_failure_from_reason(15) == setup_failure::wrong_password);
    CHECK(setup_failure_from_reason(204) == setup_failure::wrong_password);
    CHECK(setup_failure_from_reason(203) == setup_failure::network_refused);
    CHECK(setup_failure_from_reason(200) == setup_failure::link_lost);
    CHECK(setup_failure_from_reason(2) == setup_failure::link_lost);
    // Every failure has a sentence for the page.
    for (int f = 1; f <= static_cast<int>(setup_failure::could_not_start); ++f) {
        CHECK(setup_failure_text(static_cast<setup_failure>(f))[0] != '\0');
    }
    CHECK(setup_failure_text(setup_failure::none)[0] == '\0');
    CHECK(kSetupReasonLeft == 8);
}

void check_origin_for_setup()
{
    // The setup page is plain HTTP, so its origin is http://, and the TLS rule refuses it.
    CHECK(origin_allowed_for("http://", "http://192.168.4.1", "192.168.4.1"));
    // The scheme is compared as the browser sends it, lower-case. An upper-case one is
    // refused, which fails closed; the shared rule is not loosened for this page.
    CHECK(!origin_allowed_for("http://", "HTTP://192.168.4.1", "192.168.4.1"));
    CHECK(origin_allowed_for("http://", nullptr, "192.168.4.1"));  // a script with no Origin
    CHECK(!origin_allowed_for("http://", "https://192.168.4.1", "192.168.4.1"));
    CHECK(!origin_allowed_for("http://", "http://evil.example", "192.168.4.1"));
    CHECK(!origin_allowed_for("http://", "null", "192.168.4.1"));
    // The board's own interface still needs https, and nothing here changed that.
    CHECK(origin_allowed("https://vxp.lan", "vxp.lan"));
    CHECK(!origin_allowed("http://vxp.lan", "vxp.lan"));
}

// The setup page: what it says, and what it never says.

// Samples the button every 20 ms over [from, to) with the level held at `pressed`, and counts the events of kind
// `want`.
int button_events(button::Hold &h, int64_t from, int64_t to, bool pressed, button::Event want)
{
    int events = 0;
    for (int64_t t = from; t < to; t += 20) {
        events += h.sample(t, pressed) == want ? 1 : 0;
    }
    return events;
}

// The one event of a press from 100 ms to `up` ms, and its release, on a fresh button.
button::Event button_press(int64_t up)
{
    button::Hold h;
    button::Event got = button::Event::none;
    for (int64_t t = 0; t < up + 200; t += 20) {
        const button::Event e = h.sample(t, t >= 100 && t < up);
        if (e != button::Event::none) {
            CHECK(got == button::Event::none);  // one press, one event
            got = e;
        }
    }
    return got;
}

// The BOOT button, on a fake clock. Times are milliseconds, and the button is sampled every 20 ms.
void check_button_hold()
{
    using button::Event;
    using button::Hold;
    CHECK(button::kRecoverHoldMs == 5000);
    CHECK(button::kFactoryResetHoldMs == 15000);

    CHECK(button_press(400) == Event::power);
    CHECK(button_press(5080) == Event::power);           // 4.98 s
    CHECK(button_press(5100) == Event::recover);         // 5 s
    CHECK(button_press(15000) == Event::recover);        // 14.9 s: warned, let go, nothing erased
    CHECK(button_press(20000) == Event::factory_reset);  // and nothing more on the release
    CHECK(button_press(120) == Event::none);             // shorter than the debounce

    // Nothing happens while the button is down until the reset, which fires once, at fifteen seconds.
    {
        Hold h;
        CHECK(button_events(h, 0, 100, false, Event::power) == 0);
        CHECK(h.held_ms(100) == -1);
        int64_t fired = -1;
        for (int64_t t = 100; t < 30100; t += 20) {
            const Event e = h.sample(t, true);
            if (e != Event::none) {
                CHECK(fired == -1);
                CHECK(e == Event::factory_reset);
                fired = t;
            }
        }
        CHECK(fired == 15100);
        CHECK(h.held_ms(30100) == -1);
    }

    // A release shorter than the debounce window does not end the press.
    {
        Hold h;
        CHECK(button_events(h, 0, 100, false, Event::power) == 0);
        CHECK(button_events(h, 100, 2000, true, Event::power) == 0);
        CHECK(h.sample(2000, false) == Event::none);
        CHECK(button_events(h, 2020, 6000, true, Event::power) == 0);
        CHECK(h.held_ms(6000) == 5900);
        CHECK(button_events(h, 6000, 6200, false, Event::recover) == 1);
    }

    // A press already down at the first sample, as at boot, reports nothing: not held, and not on release.
    {
        Hold h;
        CHECK(button_events(h, 0, 60000, true, Event::factory_reset) == 0);
        CHECK(h.held_ms(60000) == -1);
        for (int64_t t = 60000; t < 60200; t += 20) {
            CHECK(h.sample(t, false) == Event::none);
        }
        CHECK(button_events(h, 60200, 60600, true, Event::power) == 0);
        CHECK(button_events(h, 60600, 60800, false, Event::power) == 1);
    }
}

// ---- the room screen's layout (#1490) ---------------------------------------------------------

// ---------------------------------------------------------------------------
// The stored configuration
// ---------------------------------------------------------------------------

void check_settings_defaults()
{
    relay_settings_t s;
    memset(&s, 0xAA, sizeof s);
    settings_defaults_fill(&s, 180);
    CHECK(s.magic == kSettingsMagic);
    CHECK(s.schema == kSettingsSchema);
    CHECK(s.rotation_deg == 180);
    CHECK(s.wifi_ssid[0] == '\0' && s.wifi_password[0] == '\0');
    CHECK(s.relay_addr[0] == '\0');
    CHECK(s.panel_id[0] == '\0');
    CHECK(s.ip_mode == kIpModeDhcp);
    CHECK(s.feed_stream == kFeedNone && s.feed_lang[0] == '\0');
    uint8_t zero[4] = {0, 0, 0, 0};
    CHECK(memcmp(s.static_addr, zero, 4) == 0 && memcmp(s.static_dns2, zero, 4) == 0);
}

void check_settings_decode()
{
    const relay_settings_t good = example_settings();
    relay_settings_t out;
    settings_defaults_fill(&out, 0);
    CHECK(settings_decode(&good, sizeof good, &out, 0) == settings_blob::accepted);
    CHECK(strcmp(out.wifi_ssid, "Office-5G") == 0);
    CHECK(strcmp(out.relay_addr, "http://192.168.1.20:8000") == 0);
    CHECK(strcmp(out.panel_id, "0123456789abcdef0123456789abcdef") == 0);
    CHECK(out.feed_stream == kFeedTranslation && strcmp(out.feed_lang, "SPANISH") == 0);
    CHECK(out.rotation_deg == 180);

    // A refusal leaves the caller's defaults alone.
    settings_defaults_fill(&out, 0);
    CHECK(settings_decode(&good, sizeof good - 1, &out, 0) == settings_blob::wrong_size);
    CHECK(settings_decode(nullptr, sizeof good, &out, 0) == settings_blob::wrong_size);
    CHECK(out.wifi_ssid[0] == '\0');
    relay_settings_t bad = good;
    bad.magic = 0x44435856;  // the VXP display's magic: not this firmware's blob
    CHECK(settings_decode(&bad, sizeof bad, &out, 0) == settings_blob::wrong_magic);
    bad = good;
    bad.schema = kSettingsSchema + 1;
    CHECK(settings_decode(&bad, sizeof bad, &out, 0) == settings_blob::wrong_schema);
    CHECK(out.wifi_ssid[0] == '\0');

    // A rotation that is neither 0 nor 180 falls back to the build's.
    bad = good;
    bad.rotation_deg = 45;
    CHECK(settings_decode(&bad, sizeof bad, &out, 0) == settings_blob::rotation_reset);
    CHECK(out.rotation_deg == 0);

    // Text fields are terminated whatever the blob holds.
    bad = good;
    memset(bad.wifi_ssid, 'x', sizeof bad.wifi_ssid);
    memset(bad.relay_addr, 'y', sizeof bad.relay_addr);
    memset(bad.feed_lang, 'z', sizeof bad.feed_lang);
    CHECK(settings_decode(&bad, sizeof bad, &out, 0) == settings_blob::accepted);
    CHECK(strlen(out.wifi_ssid) == sizeof out.wifi_ssid - 1);
    CHECK(strlen(out.relay_addr) == sizeof out.relay_addr - 1);
    CHECK(strlen(out.feed_lang) == sizeof out.feed_lang - 1);

    // A damaged address mode is DHCP, and a damaged feed is no feed.
    bad = good;
    bad.ip_mode = 7;
    bad.feed_stream = kFeedLast + 1;
    CHECK(settings_decode(&bad, sizeof bad, &out, 0) == settings_blob::accepted);
    CHECK(out.ip_mode == kIpModeDhcp);
    CHECK(out.feed_stream == kFeedNone);

    // A panel ID this firmware did not make is dropped, so boot makes a new one.
    bad = good;
    settings_set_text(bad.panel_id, sizeof bad.panel_id, "NOT-A-PANEL-ID");
    CHECK(settings_decode(&bad, sizeof bad, &out, 0) == settings_blob::accepted);
    CHECK(out.panel_id[0] == '\0');
}

void check_panel_id()
{
    uint8_t bytes[16];
    for (int i = 0; i < 16; ++i) {
        bytes[i] = static_cast<uint8_t>(i * 17);
    }
    char id[33];
    settings_panel_id_from_bytes(bytes, id);
    CHECK(strcmp(id, "00112233445566778899aabbccddeeff") == 0);
    CHECK(settings_panel_id_valid(id));
    CHECK(!settings_panel_id_valid(""));
    CHECK(!settings_panel_id_valid("00112233445566778899AABBCCDDEEFF"));  // upper case is not what we make
    CHECK(!settings_panel_id_valid("00112233445566778899aabbccddeef"));   // one short
    CHECK(!settings_panel_id_valid("00112233445566778899aabbccddeeffa")); // one long
    CHECK(!settings_panel_id_valid("0011223344556677 899aabbccddeeff"));
}

// ---------------------------------------------------------------------------
// The setup page
// ---------------------------------------------------------------------------

void check_relay_address()
{
    char out[129];
    // Empty is valid: the panel finds Relay itself.
    CHECK(relay_url_normalise("", out, sizeof out) == url_problem::none && out[0] == '\0');
    CHECK(relay_url_normalise("   ", out, sizeof out) == url_problem::none && out[0] == '\0');
    // A bare host or address, with or without a port, gains http://.
    CHECK(relay_url_normalise("192.168.1.20", out, sizeof out) == url_problem::none);
    CHECK(strcmp(out, "http://192.168.1.20") == 0);
    CHECK(relay_url_normalise("192.168.1.20:8000", out, sizeof out) == url_problem::none);
    CHECK(strcmp(out, "http://192.168.1.20:8000") == 0);
    CHECK(relay_url_normalise("relay.local", out, sizeof out) == url_problem::none);
    CHECK(strcmp(out, "http://relay.local") == 0);
    // An http:// prefix is kept once, in any case, and one trailing slash is dropped.
    CHECK(relay_url_normalise("  HTTP://relay.local:8000/ ", out, sizeof out) == url_problem::none);
    CHECK(strcmp(out, "http://relay.local:8000") == 0);
    // What Relay does not serve or the board cannot use is refused.
    CHECK(relay_url_normalise("https://relay.local", out, sizeof out) == url_problem::scheme);
    CHECK(relay_url_normalise("relay.local/stream", out, sizeof out) == url_problem::path);
    CHECK(relay_url_normalise("user:pw@relay.local", out, sizeof out) == url_problem::credentials);
    CHECK(relay_url_normalise("relay.local:0", out, sizeof out) == url_problem::port);
    CHECK(relay_url_normalise("relay.local:70000", out, sizeof out) == url_problem::port);
    CHECK(relay_url_normalise("relay.local:", out, sizeof out) == url_problem::port);
    CHECK(relay_url_normalise("relay.local:80a", out, sizeof out) == url_problem::port);
    CHECK(relay_url_normalise("[::1]:8000", out, sizeof out) == url_problem::host);
    CHECK(relay_url_normalise("-bad-.local", out, sizeof out) == url_problem::host);
    CHECK(relay_url_normalise("http://", out, sizeof out) == url_problem::host);
    // It never writes past `cap`.
    char tiny[12];
    CHECK(relay_url_normalise("relay.example.org", tiny, sizeof tiny) == url_problem::too_long);
    // Every refusal has a sentence, and none of them names VXP.
    for (url_problem p : {url_problem::scheme, url_problem::host, url_problem::port, url_problem::path,
                          url_problem::credentials, url_problem::too_long}) {
        CHECK(url_problem_text(p)[0] != '\0');
        CHECK(strstr(url_problem_text(p), "VXP") == nullptr);
    }
}

void check_setup_form()
{
    setup_form_t form = {};
    // A complete DHCP form with a Relay address.
    CHECK(setup_form_parse("ssid=Office-5G&pass=correct+horse&mode=dhcp&relay=192.168.1.20%3A8000", &form) == nullptr);
    CHECK(strcmp(form.ssid, "Office-5G") == 0);
    CHECK(strcmp(form.password, "correct horse") == 0);
    CHECK(form.dhcp);
    CHECK(strcmp(form.relay_url, "http://192.168.1.20:8000") == 0);

    // The Relay address is optional: leaving it out, or empty, is a form that passes.
    CHECK(setup_form_parse("ssid=Office-5G&pass=&mode=dhcp", &form) == nullptr);
    CHECK(form.relay_url[0] == '\0');
    CHECK(setup_form_parse("ssid=Office-5G&pass=&mode=dhcp&relay=", &form) == nullptr);
    CHECK(form.relay_url[0] == '\0');

    // A bad address is refused with its sentence, and nothing is kept.
    const char *m = setup_form_parse("ssid=Office-5G&pass=&mode=dhcp&relay=https%3A%2F%2Fx.local", &form);
    CHECK(m != nullptr && strcmp(m, url_problem_text(url_problem::scheme)) == 0);
    CHECK(form.relay_url[0] == '\0');

    // A static form needs its addresses.
    CHECK(setup_form_parse("ssid=A&pass=&mode=static", &form) != nullptr);
    CHECK(setup_form_parse("ssid=A&pass=&mode=static&ip=192.168.1.50&mask=255.255.255.0&gw=192.168.1.1&dns1=192.168.1.1",
                           &form) == nullptr);
    CHECK(!form.dhcp && form.addr[3] == 50 && form.gateway[3] == 1);
    CHECK(setup_form_parse("ssid=A&pass=&mode=bogus", &form) != nullptr);
    CHECK(setup_form_parse("pass=&mode=dhcp", &form) != nullptr);  // a network name is required

    // Applying a form keeps the rotation, the panel ID and the saved feed: this page does not change them.
    relay_settings_t s = example_settings();
    CHECK(setup_form_parse("ssid=New-Net&pass=password1&mode=dhcp&relay=", &form) == nullptr);
    setup_form_apply(&s, form);
    CHECK(strcmp(s.wifi_ssid, "New-Net") == 0 && strcmp(s.wifi_password, "password1") == 0);
    CHECK(s.relay_addr[0] == '\0');  // an emptied override clears it
    CHECK(s.rotation_deg == 180);
    CHECK(strcmp(s.panel_id, "0123456789abcdef0123456789abcdef") == 0);
    CHECK(s.feed_stream == kFeedTranslation && strcmp(s.feed_lang, "SPANISH") == 0);
    // Switching back to DHCP clears the old static values rather than leaving them behind.
    relay_settings_t t = example_settings();
    t.ip_mode = kIpModeStatic;
    t.static_addr[0] = 10;
    CHECK(setup_form_parse("ssid=A&pass=&mode=dhcp", &form) == nullptr);
    setup_form_apply(&t, form);
    CHECK(t.ip_mode == kIpModeDhcp && t.static_addr[0] == 0);

    // The form a page shows first never carries the stored password.
    setup_form_t shown = {};
    setup_form_from_settings(example_settings(), &shown);
    CHECK(shown.password[0] == '\0');
    CHECK(strcmp(shown.ssid, "Office-5G") == 0 && strcmp(shown.relay_text, "http://192.168.1.20:8000") == 0);
}

void check_setup_page()
{
    static char page[6144];
    page_view_t view;
    setup_form_t form = {};
    setup_form_from_settings(example_settings(), &form);
    view.form = &form;
    CHECK(setup_page_render(page, sizeof page, view) > 0);
    CHECK(strstr(page, "Relay panel setup") != nullptr);
    CHECK(strstr(page, "VXP") == nullptr);
    // The stored password is never in a page, however the form was built.
    CHECK(strstr(page, "correct horse") == nullptr);
    CHECK(strstr(page, "<input type=\"password\" name=\"pass\" maxlength=\"63\" autocomplete=\"new-password\">") != nullptr);
    // The stored network and Relay address are shown, so a second visit needs no retyping; the field is optional.
    CHECK(strstr(page, "value=\"Office-5G\"") != nullptr);
    CHECK(strstr(page, "name=\"relay\" maxlength=\"159\" placeholder=\"192.168.1.20:8000\" value=\"http://192.168.1.20:8000\"") != nullptr);
    CHECK(strstr(page, "name=\"relay\" maxlength=\"159\" required") == nullptr);
    CHECK(strstr(page, "method=\"post\" action=\"/configure\"") != nullptr);

    // Escaping: a name with markup in it is shown as text.
    setup_form_t hostile = {};
    settings_set_text(hostile.ssid, sizeof hostile.ssid, "<script>x</script>");
    settings_set_text(hostile.relay_text, sizeof hostile.relay_text, "\"q'&");
    hostile.dhcp = true;
    view.form = &hostile;
    CHECK(setup_page_render(page, sizeof page, view) > 0);
    CHECK(strstr(page, "<script>x") == nullptr);
    CHECK(strstr(page, "&lt;script&gt;x&lt;/script&gt;") != nullptr);
    CHECK(strstr(page, "&quot;q&#39;&amp;") != nullptr);

    // A refused form shows its message as an error, escaped.
    view.form = &form;
    view.notice = "The Relay address needs a host name or an IPv4 address.";
    view.notice_is_error = true;
    CHECK(setup_page_render(page, sizeof page, view) > 0);
    CHECK(strstr(page, "<p class=\"notice error\">The Relay address") != nullptr);

    // Connecting: the page refreshes to itself and has no form.
    page_view_t connecting;
    connecting.state = page_state::connecting;
    connecting.network = "Office-5G";
    CHECK(setup_page_render(page, sizeof page, connecting) > 0);
    CHECK(strstr(page, "http-equiv=\"refresh\" content=\"2;url=/\"") != nullptr);
    CHECK(strstr(page, "<form") == nullptr);

    // Connected: the address is shown and the page says the network closes.
    page_view_t connected;
    connected.state = page_state::connected;
    connected.network = "Office-5G";
    connected.address = "192.168.1.50";
    connected.close_in_seconds = 60;
    CHECK(setup_page_render(page, sizeof page, connected) > 0);
    CHECK(strstr(page, "192.168.1.50") != nullptr);
    CHECK(strstr(page, "closes in about 60 seconds") != nullptr);

    // A page that is too big for its buffer is refused, not truncated.
    char small[200];
    CHECK(setup_page_render(small, sizeof small, view) == 0);
}

void check_setup_ssid_name()
{
    const uint8_t mac[6] = {0x24, 0x6F, 0x28, 0x01, 0xAB, 0xCD};
    char ssid[17];
    setup_ssid_for_mac(mac, ssid);
    CHECK(strcmp(ssid, "Relay-Panel-ABCD") == 0);
}

// ---------------------------------------------------------------------------
// The caption client (caption_format.h)
// ---------------------------------------------------------------------------

std::string fold(const char *s, size_t cap = kCaptionLineMax + 1)
{
    std::vector<char> out(cap);
    const size_t n = caption_fold(s, strlen(s), out.data(), cap);
    CHECK(n == strlen(out.data()));
    return std::string(out.data(), n);
}

void check_caption_fold()
{
    CHECK(fold("Hello, world.") == "Hello, world.");
    // Latin letters stay, in Spanish, French, German, Romanian and Vietnamese.
    CHECK(fold("¿Qué tal? Ça va. Größe. Ștefan. Tiếng Việt.") == "¿Qué tal? Ça va. Größe. Ștefan. Tiếng Việt.");
    CHECK(fold("5 €") == "5 €");
    // Typography becomes its plain form.
    CHECK(fold("\xE2\x80\x9CHola\xE2\x80\x9D \xE2\x80\x94 it\xE2\x80\x99s\xE2\x80\xA6") == "\"Hola\" - it's...");
    // Anything else is one visible "?" per run, never silently gone.
    CHECK(fold("Thanks \xF0\x9F\x91\x8D") == "Thanks ?");
    CHECK(fold("\xF0\x9F\x91\x8D\xF0\x9F\x8F\xBD great") == "? great");                      // emoji + skin tone
    CHECK(fold("\xF0\x9F\x91\xA8\xE2\x80\x8D\xF0\x9F\x91\xA9 family") == "? family");           // ZWJ sequence
    CHECK(fold("Name: \xE6\x9D\x8E\xE5\xB0\x8F\xE9\xBE\x99.") == "Name: ?.");
    CHECK(fold("a \xE6\x9D\x8E b \xE6\x9D\x8E c") == "a ? b ? c");
    // Invalid UTF-8 is a fallback too, and resynchronises.
    CHECK(fold("bad \xC3 byte") == "bad ? byte");
    CHECK(fold("over\xC0\xAFlong") == "over?long");
    CHECK(fold("\xED\xA0\x80surrogate") == "?surrogate");
    // Combining marks and invisible characters go; the base letter stays.
    CHECK(fold("cafe\xCC\x81 soft\xC2\xADhyphen zero\xE2\x80\x8Bwidth") == "cafe softhyphen zerowidth");
    // Whitespace is collapsed and trimmed; controls never reach the screen.
    CHECK(fold("  two\n\tlines\xC2\xA0here  ") == "two lines here");
    CHECK(fold("bell\x07") == "bell");
    CHECK(fold("") == "");
    CHECK(fold("\xF0\x9F\x91\x8D").size() == 1);
    // A long line is cut at a character and ends in "...".
    std::string longer(2000, 'a');
    std::string cut = fold(longer.c_str());
    CHECK(cut.size() == kCaptionLineMax && cut.substr(cut.size() - 3) == "...");
    CHECK(fold("ééééé", 8) == "éé...");  // 7 bytes of room: two two-byte letters and the dots
    CHECK(fold("abcdef", 7) == "abcdef");
    CHECK(fold("abcdefg", 7) == "abc...");
    CHECK(fold("abcdef", 4) == "...");
    CHECK(fold("abc", 4) == "abc");
}

void check_caption_json()
{
    using namespace caption_json;
    const char *j = R"({"a":1,"s":"x\"y\\z\u00e9\ud83d\udc4d\u0041","n":{"deep":[1,{"k":"v"}]},"b":true,"c":false,"seq":18446744073709551615})";
    const char *e = j + strlen(j);
    uint64_t v = 0;
    CHECK(read_uint(get(j, e, "a"), e, &v) && v == 1);
    CHECK(read_uint(get(j, e, "seq"), e, &v) && v == 18446744073709551615ULL);
    char s[32];
    size_t n = 0;
    CHECK(read_string(get(j, e, "s"), e, s, sizeof s, &n));
    CHECK(strcmp(s, "x\"y\\z\xC3\xA9\xF0\x9F\x91\x8D" "A") == 0 && n == strlen(s));
    bool b = false;
    CHECK(read_bool(get(j, e, "b"), e, &b) && b);
    CHECK(read_bool(get(j, e, "c"), e, &b) && !b);
    CHECK(get(j, e, "missing") == nullptr);
    CHECK(get(j, e, "k") == nullptr);  // only the top level is searched
    // Lone surrogates are U+FFFD, not garbage.
    const char *lone = R"({"t":"\ud800x\udc00"})";
    CHECK(read_string(get(lone, lone + strlen(lone), "t"), lone + strlen(lone), s, sizeof s, &n));
    CHECK(strcmp(s, "\xEF\xBF\xBDx\xEF\xBF\xBD") == 0);
    // A string longer than its room is cut whole characters at a time.
    const char *wide = R"({"t":"ééééé"})";
    CHECK(read_string(get(wide, wide + strlen(wide), "t"), wide + strlen(wide), s, 6, &n));
    CHECK(n == 4 && strcmp(s, "éé") == 0);
    // Malformed input is "not found", never a crash.
    for (const char *bad : {"", "{", "{\"a\"", "{\"a\":", "[1,2]", "{\"a\":\"\x01\"}", "{\"s\":\"\\q\"}"}) {
        const char *be = bad + strlen(bad);
        CHECK(!read_uint(get(bad, be, "a"), be, &v));
        CHECK(!read_string(get(bad, be, "s"), be, s, sizeof s, &n));
    }
    // Deep nesting is walked without recursion.
    std::string deep = "{\"x\":" + std::string(5000, '[') + std::string(5000, ']') + ",\"a\":7}";
    CHECK(read_uint(get(deep.c_str(), deep.c_str() + deep.size(), "a"), deep.c_str() + deep.size(), &v) && v == 7);
    // Arrays.
    const char *arr = R"({"lines":[ {"seq":1}, {"seq":2} ,{"seq":3}]})";
    const char *ae = arr + strlen(arr);
    array_iter it;
    CHECK(array_begin(get(arr, ae, "lines"), ae, &it));
    int count = 0;
    while (const char *el = array_next(&it)) {
        CHECK(read_uint(get(el, ae, "seq"), ae, &v) && v == static_cast<uint64_t>(++count));
    }
    CHECK(count == 3);
    for (const char *num : {"1.5", "-1", "1e3", "99999999999999999999"}) {
        CHECK(!read_uint(num, num + strlen(num), &v));
    }
}

struct http_capture {
    std::string body;
};

void http_sink(void *ctx, const char *p, size_t n)
{
    static_cast<http_capture *>(ctx)->body.append(p, n);
}

// Feed `wire` to a fresh reader `step` bytes at a time.
caption_http http_read(const std::string &wire, size_t step, http_capture *got)
{
    caption_http h;
    for (size_t i = 0; i < wire.size(); i += step) {
        h.feed(wire.data() + i, std::min(step, wire.size() - i), http_sink, got);
    }
    return h;
}

void check_caption_http()
{
    const std::string chunked =
        "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream; charset=utf-8\r\n"
        "Transfer-Encoding: chunked\r\nX-Long: " + std::string(500, 'x') + "\r\n\r\n"
        "5\r\nhello\r\n19;ext=1\r\n, chunked world, in parts\r\n0\r\nTrailer: t\r\n\r\n";
    for (size_t step : {1u, 2u, 3u, 7u, 64u, 10000u}) {
        http_capture got;
        caption_http h = http_read(chunked, step, &got);
        CHECK(h.status() == 200 && h.chunked() && h.event_stream());
        CHECK(got.body == "hello, chunked world, in parts");
        CHECK(h.state() == caption_http::phase::done);
    }
    // Identity body (HTTP/1.0 or a proxy that dechunks): everything after the headers.
    http_capture plain;
    caption_http h = http_read("HTTP/1.0 200 OK\nContent-Type: text/event-stream\n\ndata: x\n\n", 5, &plain);
    CHECK(h.status() == 200 && !h.chunked() && h.event_stream() && plain.body == "data: x\n\n");
    // Status codes come through for the caller to judge.
    http_capture none;
    CHECK(http_read("HTTP/1.1 502 Bad Gateway\r\n\r\n", 4, &none).status() == 502);
    CHECK(http_read("HTTP/1.1 400 Bad Request\r\ncontent-type: application/json\r\n\r\n{}", 4, &none).status() == 400);
    // Not HTTP, or a broken chunk size, is a bad response.
    CHECK(http_read("SSH-2.0-OpenSSH\r\n", 3, &none).state() == caption_http::phase::bad);
    CHECK(http_read("HTTP/1.1 2x0 OK\r\n", 3, &none).state() == caption_http::phase::bad);
    CHECK(http_read("HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\nzz\r\n", 3, &none).state() ==
          caption_http::phase::bad);
    CHECK(http_read("HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n3\r\nabcX", 3, &none).state() ==
          caption_http::phase::bad);
}

struct sse_capture {
    std::vector<std::string> data;
    std::vector<std::string> ids;
    std::vector<std::string> types;
    std::vector<std::string> comments;
    int oversize = 0;
};

void sse_on_event(void *ctx, const caption_sse_event &ev)
{
    auto *c = static_cast<sse_capture *>(ctx);
    CHECK(ev.data[ev.len] == '\0');
    if (ev.oversize) {
        ++c->oversize;
        return;
    }
    c->data.emplace_back(ev.data, ev.len);
    c->ids.emplace_back(ev.id);
    c->types.emplace_back(ev.type);
}

void sse_on_comment(void *ctx, const char *text)
{
    static_cast<sse_capture *>(ctx)->comments.emplace_back(text);
}

sse_capture sse_read(const std::string &wire, size_t step, size_t cap = 4096)
{
    std::vector<char> buf(cap);
    caption_sse sse(buf.data(), cap);
    sse_capture got;
    for (size_t i = 0; i < wire.size(); i += step) {
        sse.feed(wire.data() + i, std::min(step, wire.size() - i), sse_on_event, sse_on_comment, &got);
    }
    return got;
}

void check_caption_sse()
{
    // Relay's frames, a ping, and the line endings the spec allows, split at every boundary.
    const std::string wire =
        "id: 12\ndata: {\"seq\":12}\n\n"
        ": ping\n\n"
        "data: {\"type\":\"targets\"}\r\n\r\n"
        "id:13\rdata:one\rdata: two\r\r"
        "event: custom\r\nretry: 5\r\nunknown: x\r\ndata\r\n\r\n"
        "id: 14\n\n";  // an id with no data dispatches nothing
    for (size_t step : {1u, 2u, 5u, 4096u}) {
        sse_capture got = sse_read(wire, step);
        CHECK(got.data.size() == 4);
        if (got.data.size() != 4) {
            continue;
        }
        CHECK(got.data[0] == "{\"seq\":12}" && got.ids[0] == "12");
        CHECK(got.data[1] == "{\"type\":\"targets\"}" && got.ids[1].empty());
        CHECK(got.data[2] == "one\ntwo" && got.ids[2] == "13");
        CHECK(got.data[3].empty() && got.types[3] == "custom");
        CHECK(got.comments.size() == 1 && got.comments[0] == "ping");
    }
    // An event larger than the buffer is reported as oversize and does not spill into the next.
    sse_capture big = sse_read("data: " + std::string(100, 'x') + "\n\ndata: ok\n\n", 7, 64);
    CHECK(big.oversize == 1 && big.data.size() == 1 && big.data[0] == "ok");
    // A field name too long to be one of ours is skipped whole.
    sse_capture odd = sse_read(std::string(100, 'n') + ": v\ndata: kept\n\n", 3);
    CHECK(odd.data.size() == 1 && odd.data[0] == "kept");
}

void check_caption_buffer()
{
    caption_buffer b(malloc, free);
    CHECK(b.size() == 0 && !b.contains(1));
    char text[16];
    for (int i = 1; i <= 250; ++i) {
        const int n = snprintf(text, sizeof text, "line %d", i);
        CHECK(b.push(static_cast<uint64_t>(i), text, static_cast<size_t>(n)));
    }
    // The newest 200, oldest first.
    CHECK(b.size() == kCaptionLines);
    CHECK(b.at(0).seq == 51 && strcmp(b.at(0).text, "line 51") == 0);
    CHECK(b.at(199).seq == 250 && strcmp(b.at(199).text, "line 250") == 0 && b.at(199).len == 8);
    for (int i = 1; i < b.size(); ++i) {
        CHECK(b.at(i).seq == b.at(i - 1).seq + 1);
    }
    CHECK(!b.contains(50) && b.contains(51) && b.contains(250));
    b.clear();
    CHECK(b.size() == 0);
    CHECK(b.push(7, "again", 5) && b.size() == 1 && b.at(0).seq == 7);
    // A failed allocation leaves the buffer as it was.
    caption_buffer none([](size_t) -> void * { return nullptr; }, free);
    CHECK(!none.push(1, "x", 1) && none.size() == 0);
}

std::string final_line(uint64_t seq, const char *text)
{
    return "{\"stream\":\"translation\",\"lang\":\"SPANISH\",\"seq\":" + std::to_string(seq) +
           ",\"delta\":\"\",\"text\":\"" + text + "\",\"final\":true,\"ts\":1730000000.5}";
}

caption_change feed_apply(caption_feed &f, const std::string &json)
{
    return f.apply(json.data(), json.size());
}

std::vector<uint64_t> seqs(const caption_feed &f)
{
    std::vector<uint64_t> out;
    for (int i = 0; i < f.lines().size(); ++i) {
        out.push_back(f.lines().at(i).seq);
    }
    return out;
}

void check_caption_feed()
{
    auto *f = new caption_feed(malloc, free);
    CHECK(f->resume_id() == 0);

    // A fresh connection: the snapshot fills the buffer and sets the resume point.
    CHECK(feed_apply(*f, R"({"type":"snapshot","stream":"translation","lang":"SPANISH","lines":[)"
                    R"({"seq":3,"text":"uno","ts":1},{"seq":9,"text":"dos","ts":2}],"open":"","ts":3})") ==
          caption_change::rebuilt);
    CHECK((seqs(*f) == std::vector<uint64_t>{3, 9}) && f->resume_id() == 9);

    // Finished lines append; seqs have gaps because Relay's counter is shared by every feed.
    CHECK(feed_apply(*f, final_line(15, "tres")) == caption_change::line);
    CHECK(feed_apply(*f, final_line(22, "\\u201ccuatro\\u201d \xF0\x9F\x99\x82")) == caption_change::line);
    CHECK(f->resume_id() == 22 && strcmp(f->lines().at(3).text, "\"cuatro\" ?") == 0);

    // A replayed line is not added twice.
    CHECK(feed_apply(*f, final_line(15, "tres")) == caption_change::ignored);
    CHECK(f->lines().size() == 4 && f->resume_id() == 22);

    // Partial lines, unknown types and pings never touch the buffer.
    CHECK(feed_apply(*f, R"({"stream":"translation","lang":"SPANISH","seq":23,"delta":"ho","final":false,"ts":1})") ==
          caption_change::ignored);
    CHECK(feed_apply(*f, R"({"type":"status","x":1})") == caption_change::ignored);
    CHECK(feed_apply(*f, "not json") == caption_change::malformed);
    CHECK(feed_apply(*f, "{\"final\":true,\"seq\":31,\"text\":\"cut\",") == caption_change::malformed);
    CHECK(feed_apply(*f, R"({"final":true,"text":"no seq"})") == caption_change::malformed);
    CHECK(feed_apply(*f, final_line(30, "   ")) == caption_change::ignored);  // nothing left to show
    CHECK(f->lines().size() == 4 && f->resume_id() == 22);

    // Targets are kept whole for the feed picker.
    const std::string targets = R"({"type":"targets","source":{"lang":"ENGLISH"},"live":["SPANISH"],"running":true})";
    CHECK(feed_apply(*f, targets) == caption_change::targets);
    CHECK(f->targets() == targets && f->targets_revision() == 1);

    // A reset (Start) is a snapshot with no lines: the buffer empties, and the resume point stays, so a
    // reconnect asks only for what came after it.
    CHECK(feed_apply(*f, R"({"type":"snapshot","lines":[],"open":""})") == caption_change::cleared);
    CHECK(f->lines().size() == 0 && f->resume_id() == 22);
    CHECK(feed_apply(*f, final_line(40, "nuevo")) == caption_change::line);

    // A Relay that restarted counts from 1 again: its lines are taken and the resume point follows.
    CHECK(feed_apply(*f, final_line(2, "otra vez")) == caption_change::line);
    CHECK(f->resume_id() == 2 && (seqs(*f) == std::vector<uint64_t>{40, 2}));

    // 250 lines keep the newest 200.
    for (uint64_t s = 100; s < 350; ++s) {
        CHECK(feed_apply(*f, final_line(s, "x")) == caption_change::line);
    }
    CHECK(f->lines().size() == kCaptionLines && f->lines().at(0).seq == 150 && f->resume_id() == 349);

    // A snapshot of 500 lines (Relay's most) keeps its newest 200.
    std::string snap = R"({"type":"snapshot","lines":[)";
    for (int s = 1; s <= 500; ++s) {
        snap += (s > 1 ? "," : "") + std::string("{\"seq\":") + std::to_string(s) + ",\"text\":\"l\",\"ts\":0}";
    }
    snap += "]}";
    CHECK(feed_apply(*f, snap) == caption_change::rebuilt);
    CHECK(f->lines().size() == kCaptionLines && f->lines().at(0).seq == 301 && f->resume_id() == 500);
    delete f;

    // Lines that cannot be stored are counted, not silently lost.
    auto *starved = new caption_feed([](size_t) -> void * { return nullptr; }, free);
    CHECK(feed_apply(*starved, final_line(1, "x")) == caption_change::no_memory && starved->lost() == 1);
    CHECK(starved->resume_id() == 0);
    delete starved;
}

void check_caption_connection()
{
    char host[64];
    uint16_t port = 0;
    CHECK(caption_url_split("http://192.168.1.20:8000", host, sizeof host, &port));
    CHECK(strcmp(host, "192.168.1.20") == 0 && port == 8000);
    CHECK(caption_url_split("relay.local/", host, sizeof host, &port) && strcmp(host, "relay.local") == 0 && port == 80);
    CHECK(!caption_url_split("http://", host, sizeof host, &port));
    CHECK(!caption_url_split("http://h:0", host, sizeof host, &port));
    CHECK(!caption_url_split("http://h:65536", host, sizeof host, &port));
    CHECK(!caption_url_split("http://h/stream", host, sizeof host, &port));
    CHECK(!caption_url_split("http://u@h", host, sizeof host, &port));
    CHECK(!caption_url_split("http://h:80x", host, sizeof host, &port));
    CHECK(!caption_url_split("http://h", host, 1, &port));

    char req[512];
    CHECK(caption_request(req, sizeof req, "10.0.2.2", 8000, kFeedTranslation, "SPANISH", 0, "0.1.0") > 0);
    CHECK(strncmp(req, "GET /stream?stream=translation&lang=SPANISH&finals=1 HTTP/1.1\r\n", 63) == 0);
    CHECK(strstr(req, "\r\nHost: 10.0.2.2:8000\r\n") != nullptr);
    CHECK(strstr(req, "\r\nAccept: text/event-stream\r\n") != nullptr);
    CHECK(strstr(req, "last_id") == nullptr);
    CHECK(strcmp(req + strlen(req) - 4, "\r\n\r\n") == 0);
    CHECK(caption_request(req, sizeof req, "relay.local", 80, kFeedTranscription, "", 123456789012ULL, "0.1.0") > 0);
    CHECK(strncmp(req, "GET /stream?stream=transcription&finals=1&last_id=123456789012 HTTP/1.1\r\n", 73) == 0);
    CHECK(strstr(req, "\r\nHost: relay.local\r\n") != nullptr);
    CHECK(caption_request(req, sizeof req, "h", 80, kFeedTranslation, "A B&", 0, "v") > 0);
    CHECK(strstr(req, "lang=A%20B%26&finals=1") != nullptr);
    CHECK(caption_request(req, sizeof req, "h", 80, kFeedTranslation, "", 0, "v") == 0);
    CHECK(caption_request(req, sizeof req, "h", 80, kFeedNone, "X", 0, "v") == 0);
    CHECK(caption_request(req, 40, "h", 80, kFeedTranscription, "", 0, "v") == 0);

    // Backoff: 1 s doubling to 30 s.
    CHECK(caption_backoff_ms(0) == 1000 && caption_backoff_ms(1) == 2000 && caption_backoff_ms(4) == 16000);
    CHECK(caption_backoff_ms(5) == 30000 && caption_backoff_ms(1000) == 30000);
    CHECK(caption_failures_after(4, true, kCaptionHealthyMs) == 0);
    CHECK(caption_failures_after(4, true, 500) == 5);
    CHECK(caption_failures_after(4, false, 60000) == 5);

    // What the UI is told.
    CHECK(caption_state_after(caption_end::refused, 0) == caption_state::relay_not_running);
    CHECK(caption_state_after(caption_end::http_status, 502) == caption_state::relay_not_running);
    CHECK(caption_state_after(caption_end::http_status, 400) == caption_state::feed_refused);
    CHECK(caption_state_after(caption_end::closed, 0) == caption_state::reconnecting);
    CHECK(caption_state_after(caption_end::silent, 0) == caption_state::reconnecting);
    CHECK(caption_state_after(caption_end::unreachable, 0) == caption_state::reconnecting);
    CHECK(strcmp(caption_state_name(caption_state::relay_not_running), "relay not running") == 0);
}

// What the caption view decides: following, what to add and remove on the glass, and the header's words.
void check_caption_view()
{
    // Following: on by default, a drag away pauses, back to the bottom resumes, and a pause times out.
    caption_follow f;
    f.reset(1000);
    CHECK(f.following());
    CHECK(!f.user_scrolled(true, 1100) && f.following());   // a drag that stayed at the bottom changes nothing
    CHECK(f.user_scrolled(false, 1200) && !f.following());  // away from the bottom: paused
    CHECK(!f.user_scrolled(false, 1300) && !f.following());
    CHECK(f.user_scrolled(true, 1400) && f.following());    // back at the bottom: live again
    CHECK(f.user_scrolled(false, 2000) && !f.following());
    CHECK(f.jump(2500) && f.following());                    // the button
    CHECK(!f.jump(2600));
    // The pause times out after a minute of no touch, and a touch restarts the minute.
    CHECK(f.user_scrolled(false, 10000));
    CHECK(!f.tick(10000 + kCaptionAutoLiveMs - 1) && !f.following());
    f.touched(10000 + kCaptionAutoLiveMs - 1);
    CHECK(!f.tick(10000 + kCaptionAutoLiveMs) && !f.following());
    CHECK(f.tick(10000 + 2 * kCaptionAutoLiveMs - 1) && f.following());
    CHECK(!f.tick(10000 + 5 * kCaptionAutoLiveMs));  // following already: nothing to end
    // The tick counter wraps.
    caption_follow w;
    w.reset(0);
    CHECK(w.user_scrolled(false, 0xFFFFFF00u) && !w.following());
    CHECK(!w.tick(0xFFFFFF00u + 1000));
    CHECK(w.tick(0xFFFFFF00u + kCaptionAutoLiveMs));
    CHECK(caption_at_bottom(0) && caption_at_bottom(kCaptionBottomSlackPx) && !caption_at_bottom(kCaptionBottomSlackPx + 1));
    CHECK(caption_at_bottom(-12));  // a list shorter than the view has "negative" content below

    // What to do to the glass when the buffer changes.
    auto buf = new caption_buffer(malloc, free);
    std::vector<caption_shown_line> shown;
    auto sync = [&](const caption_plan &plan) {
        if (plan.rebuild) {
            shown.clear();
        }
        shown.erase(shown.begin(), shown.begin() + plan.drop_front);
        if (plan.append_from >= 0) {
            for (int i = plan.append_from; i < buf->size(); ++i) {
                shown.push_back({buf->at(i).seq, caption_text_hash(buf->at(i).text)});
            }
        }
    };
    auto consistent = [&]() {
        if (static_cast<int>(shown.size()) != buf->size()) {
            return false;
        }
        for (int i = 0; i < buf->size(); ++i) {
            if (shown[i].seq != buf->at(i).seq || shown[i].hash != caption_text_hash(buf->at(i).text)) {
                return false;
            }
        }
        return true;
    };
    auto plan = [&]() { return caption_plan_update(shown.data(), static_cast<int>(shown.size()), *buf); };

    CHECK(plan().rebuild);  // nothing on the glass yet: build it (an empty buffer is a rebuild to nothing)
    sync(plan());
    CHECK(consistent());
    buf->push(5, "one", 3);
    buf->push(9, "two", 3);
    caption_plan p = plan();
    CHECK(p.rebuild);  // an empty glass is always a rebuild
    sync(p);
    CHECK(consistent() && plan().nothing());  // the same buffer again: nothing to do
    buf->push(12, "three", 5);
    p = plan();
    CHECK(!p.rebuild && p.drop_front == 0 && p.append_from == 2);
    sync(p);
    CHECK(consistent());
    // A full buffer: each new line evicts the oldest, and the glass drops one from the top and adds one.
    for (int i = 0; i < kCaptionLines + 20; ++i) {
        char t[16];
        const int n = snprintf(t, sizeof t, "line %d", i);
        buf->push(100 + static_cast<uint64_t>(i), t, static_cast<size_t>(n));
        p = plan();
        CHECK(!p.rebuild);
        sync(p);
        CHECK(consistent());
    }
    CHECK(buf->size() == kCaptionLines && shown.size() == static_cast<size_t>(kCaptionLines));
    // Several lines at once, with eviction.
    buf->push(400, "a", 1);
    buf->push(401, "b", 1);
    buf->push(402, "c", 1);
    p = plan();
    CHECK(!p.rebuild && p.drop_front == 3 && p.append_from == kCaptionLines - 3);
    sync(p);
    CHECK(consistent());
    // Lines evicted from the buffer faster than the glass was synced still plan as an append.
    for (int i = 0; i < 50; ++i) {
        buf->push(500 + static_cast<uint64_t>(i), "x", 1);
    }
    p = plan();
    CHECK(!p.rebuild && p.drop_front == 50 && p.append_from == kCaptionLines - 50);
    sync(p);
    CHECK(consistent());
    // More than a buffer's worth between syncs: nothing on the glass is in the buffer, so rebuild.
    for (int i = 0; i < kCaptionLines + 5; ++i) {
        buf->push(1000 + static_cast<uint64_t>(i), "y", 1);
    }
    CHECK(plan().rebuild);
    sync(plan());
    CHECK(consistent());
    // A snapshot that replaces the buffer with other lines, or with the same seqs and other text, is a rebuild.
    buf->clear();
    buf->push(1000 + kCaptionLines + 4, "y", 1);
    p = plan();  // a snapshot that holds only the newest line is the same picture as 199 evictions
    CHECK(!p.rebuild && p.drop_front == kCaptionLines - 1 && p.append_from == -1);
    sync(p);
    CHECK(consistent());
    buf->clear();
    buf->push(3, "restarted", 9);
    CHECK(plan().rebuild);  // a Relay restart: lower seqs
    sync(plan());
    buf->clear();
    buf->push(3, "different text", 14);
    CHECK(plan().rebuild);  // the same seq after a reset, other words
    sync(plan());
    CHECK(consistent());
    buf->clear();
    CHECK(plan().rebuild);  // reset: the glass empties
    sync(plan());
    CHECK(shown.empty());
    delete buf;

    // The header.
    char title[40];
    CHECK(caption_feed_title(kFeedTranscription, "", title, sizeof title) == 13 && strcmp(title, "Transcription") == 0);
    caption_feed_title(kFeedTranslation, "SPANISH", title, sizeof title);
    CHECK(strcmp(title, "Spanish") == 0);
    caption_feed_title(kFeedTranslation, "CHINESE_SIMPLIFIED", title, sizeof title);
    CHECK(strcmp(title, "Chinese Simplified") == 0);
    caption_feed_title(kFeedTranslation, "", title, sizeof title);
    CHECK(strcmp(title, "Translation") == 0);
    CHECK(caption_feed_title(kFeedNone, "", title, sizeof title) == 0 && title[0] == '\0');
    char tiny[6];
    caption_feed_title(kFeedTranscription, "", tiny, sizeof tiny);
    CHECK(strcmp(tiny, "Trans") == 0);  // cut at the buffer, still terminated
    CHECK(caption_state_tone(caption_state::connected) == caption_tone::good);
    CHECK(caption_state_tone(caption_state::reconnecting) == caption_tone::busy);
    CHECK(caption_state_tone(caption_state::relay_not_running) == caption_tone::bad);
    CHECK(caption_state_tone(caption_state::off) == caption_tone::idle);
    for (int s = 0; s <= static_cast<int>(caption_state::feed_refused); ++s) {
        const auto st = static_cast<caption_state>(s);
        CHECK(caption_state_label(st)[0] != '\0' && caption_empty_text(st)[0] != '\0');
    }
}

// ---------------------------------------------------------------------------
// The feed picker: what is offered, what a pane shows, and the saved choice
// ---------------------------------------------------------------------------

// A `targets` message as Relay sends it (`Engine.targets_payload`).
const char *kTargets =
    "{\"type\":\"targets\",\"source\":{\"lang\":\"ENGLISH\",\"label\":\"English\",\"iso\":\"en\",\"script\":\"latin\"},"
    "\"live\":[{\"target\":\"FRENCH\",\"label\":\"French\",\"iso\":\"fr\",\"script\":\"latin\",\"state\":\"open\"},"
    "{\"target\":\"JAPANESE\",\"label\":\"Japanese\",\"iso\":\"ja\",\"script\":\"kana\",\"state\":\"open\"},"
    "{\"target\":\"SPANISH\",\"label\":\"Spanish\",\"iso\":\"es\",\"script\":\"latin\",\"state\":\"open\"},"
    "{\"target\":\"RUSSIAN\",\"label\":\"Russian\",\"iso\":\"ru\",\"script\":\"cyrillic\",\"state\":\"open\"}],"
    "\"running\":true,\"font_px\":48}";

feed_options parse_options(const char *json)
{
    feed_options o;
    CHECK(feed_options_parse(json, strlen(json), &o));
    return o;
}

void check_feed_options()
{
    // Transcription first, then the live translations the panel can draw, in Relay's order. Japanese (kana) and
    // Russian (cyrillic) are not drawable and are never offered.
    const feed_options o = parse_options(kTargets);
    CHECK(o.known && o.count == 3);
    CHECK(o.items[0].pick.stream == kFeedTranscription && strcmp(o.items[0].label, "Transcription") == 0);
    CHECK(o.items[1].pick.stream == kFeedTranslation && strcmp(o.items[1].pick.lang, "FRENCH") == 0);
    CHECK(strcmp(o.items[1].label, "French") == 0);
    CHECK(strcmp(o.items[2].pick.lang, "SPANISH") == 0);
    CHECK(!o.has(feed_pick_make(kFeedTranslation, "JAPANESE")));
    CHECK(!o.has(feed_pick_make(kFeedTranslation, "RUSSIAN")));
    CHECK(o.has(feed_pick_make(kFeedTranscription, "")));

    // A source language the panel cannot draw has no transcription on offer; the translations still are.
    const feed_options ru = parse_options(
        "{\"type\":\"targets\",\"source\":{\"lang\":\"RUSSIAN\",\"script\":\"cyrillic\"},"
        "\"live\":[{\"target\":\"ENGLISH\",\"label\":\"English\",\"script\":\"latin\"}]}");
    CHECK(ru.known && ru.count == 1 && ru.items[0].pick.stream == kFeedTranslation);
    CHECK(!ru.has(feed_pick_make(kFeedTranscription, "")));

    // A language with no script is not offered: what the panel cannot be sure of it does not draw.
    const feed_options none = parse_options(
        "{\"type\":\"targets\",\"source\":{\"script\":\"latin\"},\"live\":[{\"target\":\"GERMAN\",\"label\":\"German\"}]}");
    CHECK(none.count == 1);  // the transcription only

    // Nothing live is a known, short list. A label that is missing falls back to the language's name.
    const feed_options empty = parse_options("{\"type\":\"targets\",\"source\":{\"script\":\"latin\"},\"live\":[]}");
    CHECK(empty.known && empty.count == 1);
    const feed_options nolabel = parse_options(
        "{\"type\":\"targets\",\"source\":{\"script\":\"latin\"},\"live\":[{\"target\":\"ITALIAN\",\"script\":\"latin\"}]}");
    CHECK(nolabel.count == 2 && strcmp(nolabel.items[1].label, "ITALIAN") == 0);

    // A poll that says nothing new is not a change; a language coming or going is.
    CHECK(feed_options_same(o, parse_options(kTargets)));
    CHECK(!feed_options_same(o, empty));
    CHECK(!feed_options_same(o, feed_options()));

    // Not JSON the client reads leaves the options as they were.
    feed_options keep = parse_options(kTargets);
    CHECK(!feed_options_parse("nope", 4, &keep));
    CHECK(keep.count == 3);

    // More languages than the menu holds are cut, never overrun.
    std::string many = "{\"type\":\"targets\",\"source\":{\"script\":\"latin\"},\"live\":[";
    for (int i = 0; i < kFeedOptionsMax + 16; ++i) {
        many += std::string(i ? "," : "") + "{\"target\":\"L" + std::to_string(i) + "\",\"label\":\"L\",\"script\":\"latin\"}";
    }
    many += "]}";
    const feed_options big = parse_options(many.c_str());
    CHECK(big.count == kFeedOptionsMax);

    // A language name longer than the saved field is dropped rather than cut into another language.
    const feed_options longname = parse_options(
        "{\"type\":\"targets\",\"source\":{\"script\":\"latin\"},\"live\":[{\"target\":\"ABCDEFGHIJKLMNOPQRSTUVWXYZ\",\"script\":\"latin\"}]}");
    CHECK(longname.count == 1);
}

void check_feed_resolve()
{
    const feed_options o = parse_options(kTargets);
    const feed_options unknown;  // no `targets` yet
    const feed_pick es = feed_pick_make(kFeedTranslation, "SPANISH");
    const feed_pick de = feed_pick_make(kFeedTranslation, "GERMAN");
    const feed_pick tr = feed_pick_make(kFeedTranscription, "");

    // A live language is shown as chosen.
    feed_resolved r = feed_resolve(es, o, false);
    CHECK(feed_pick_same(r.pick, es) && !r.fallback);
    // A language that is not live falls back to the transcription, and says so.
    r = feed_resolve(de, o, false);
    CHECK(feed_pick_same(r.pick, tr) && r.fallback);
    // ...and the same pick is shown again the moment the language is live: nothing was forgotten.
    feed_options back = o;
    feed_option g;
    g.pick = de;
    back.items[back.count++] = g;
    r = feed_resolve(de, back, false);
    CHECK(feed_pick_same(r.pick, de) && !r.fallback);
    // A language the panel cannot draw is never shown, even when chosen (a saved choice from another build).
    r = feed_resolve(feed_pick_make(kFeedTranslation, "JAPANESE"), o, false);
    CHECK(feed_pick_same(r.pick, tr) && r.fallback);

    // No choice is the transcription.
    r = feed_resolve(feed_pick(), o, false);
    CHECK(feed_pick_same(r.pick, tr) && !r.fallback);
    r = feed_resolve(feed_pick(), unknown, false);
    CHECK(feed_pick_same(r.pick, tr) && !r.fallback);

    // Before Relay has said what is live, a pick is tried as it is; a 4xx on it says it is not live.
    r = feed_resolve(es, unknown, false);
    CHECK(feed_pick_same(r.pick, es) && !r.fallback);
    r = feed_resolve(es, unknown, true);
    CHECK(feed_pick_same(r.pick, tr) && r.fallback);

    // A source the panel cannot draw has no transcription: a pane that wants it, or falls back to it, shows nothing.
    const feed_options ru = parse_options(
        "{\"type\":\"targets\",\"source\":{\"script\":\"cyrillic\"},\"live\":[{\"target\":\"ENGLISH\",\"script\":\"latin\"}]}");
    r = feed_resolve(tr, ru, false);
    CHECK(r.pick.stream == kFeedNone && !r.fallback);
    r = feed_resolve(de, ru, false);
    CHECK(r.pick.stream == kFeedNone && r.fallback);

    // The second pane's default is the first live translation that is not the first pane's.
    CHECK(feed_pick_same(feed_default_second(o, tr), feed_pick_make(kFeedTranslation, "FRENCH")));
    CHECK(feed_pick_same(feed_default_second(o, feed_pick_make(kFeedTranslation, "FRENCH")),
                         feed_pick_make(kFeedTranslation, "SPANISH")));
    CHECK(feed_pick_same(feed_default_second(unknown, tr), tr));  // nothing to pair with yet

    // The notice.
    char note[64];
    CHECK(feed_fallback_note(feed_pick_make(kFeedTranslation, "CHINESE_SIMPLIFIED"), note, sizeof note) > 0);
    CHECK(strcmp(note, "Chinese Simplified is not live") == 0);
    CHECK(feed_fallback_note(es, note, sizeof note) > 0 && strcmp(note, "Spanish is not live") == 0);
    CHECK(feed_fallback_note(tr, note, sizeof note) == 0 && note[0] == '\0');
    char tiny[8];
    feed_fallback_note(es, tiny, sizeof tiny);
    CHECK(strlen(tiny) == sizeof tiny - 1);
}

void check_targets_request()
{
    char req[256];
    const size_t n = caption_targets_request(req, sizeof req, "10.0.2.2", 8000, "0.1.0");
    CHECK(n > 0 && n == strlen(req));
    CHECK(strncmp(req, "GET /api/targets HTTP/1.1\r\nHost: 10.0.2.2:8000\r\n", 47) == 0);
    CHECK(strstr(req, "Connection: close\r\n\r\n") != nullptr);
    CHECK(caption_targets_request(req, sizeof req, "relay.local", 80, "0.1.0") > 0 && strstr(req, "Host: relay.local\r\n") != nullptr);
    CHECK(caption_targets_request(req, 20, "10.0.2.2", 8000, "0.1.0") == 0);  // does not fit

    // The answer's body is a `targets` message without its `type`, and the options read it the same.
    const feed_options o = parse_options(
        "{\"source\":{\"lang\":\"ENGLISH\",\"script\":\"latin\"},\"live\":[{\"target\":\"SPANISH\",\"label\":\"Spanish\","
        "\"script\":\"latin\"}],\"running\":true,\"font_px\":48}");
    CHECK(o.known && o.count == 2);
}

void check_feed_panes()
{
    // A failed save stays to be written, after a pause.
    CHECK(feed_save_due(true, false, 0));
    CHECK(!feed_save_due(false, false, 0) && !feed_save_due(false, true, kFeedSaveRetryMs));
    CHECK(!feed_save_due(true, true, kFeedSaveRetryMs - 1) && feed_save_due(true, true, kFeedSaveRetryMs));

    // One feed takes the whole width; two split it with a divider, and the halves are equal.
    feed_pane_rect a = feed_pane_rect_for(false, 0, 800, 480);
    CHECK(a.x == 0 && a.w == 800 && a.h == 480);
    a = feed_pane_rect_for(true, 0, 800, 480);
    const feed_pane_rect b = feed_pane_rect_for(true, 1, 800, 480);
    CHECK(a.x == 0 && a.w == 398 && b.x == 402 && b.w == 398 && !a.stacked);
    CHECK(a.x + a.w + kFeedPaneDividerPx == b.x && b.x + b.w == 800);
    // Upright (#122): one above the other, full width.
    const feed_pane_rect t = feed_pane_rect_for(true, 0, 480, 800);
    const feed_pane_rect u = feed_pane_rect_for(true, 1, 480, 800);
    CHECK(t.stacked && t.y == 0 && t.w == 480 && u.y == t.h + kFeedPaneDividerPx && u.y + u.h == 800);
    // A saved language is a whole language name: the field is as long as the settings'.
    CHECK(kFeedLangBytes == sizeof(relay_settings_t::feed2_lang));
}

void check_settings_split_and_v1()
{
    // The split choice is saved and read back whole.
    relay_settings_t s = example_settings();
    s.feed_split = 1;
    s.feed2_stream = kFeedTranslation;
    settings_set_text(s.feed2_lang, sizeof s.feed2_lang, "FRENCH");
    relay_settings_t out;
    settings_defaults_fill(&out, 0);
    CHECK(settings_decode(&s, sizeof s, &out, 0) == settings_blob::accepted);
    CHECK(out.feed_split == 1 && out.feed2_stream == kFeedTranslation && strcmp(out.feed2_lang, "FRENCH") == 0);
    CHECK(out.schema == kSettingsSchema);

    // Damaged values are not read as a choice.
    relay_settings_t bad = s;
    bad.feed_split = 7;
    bad.feed2_stream = kFeedLast + 1;
    memset(bad.feed2_lang, 'z', sizeof bad.feed2_lang);
    settings_defaults_fill(&out, 0);
    CHECK(settings_decode(&bad, sizeof bad, &out, 0) == settings_blob::accepted);
    CHECK(out.feed_split == 0 && out.feed2_stream == kFeedNone);
    CHECK(strlen(out.feed2_lang) == sizeof out.feed2_lang - 1);

    // **A schema 1 blob is kept**: its network, panel ID and feed read as stored, and the split reads as off. A panel
    // updated over one that wrote schema 1 does not lose its setup.
    relay_settings_t v1src = example_settings();
    v1src.schema = 1;
    uint8_t v1[kSettingsSizeV1];
    memcpy(v1, &v1src, sizeof v1);
    settings_defaults_fill(&out, 0);
    CHECK(settings_decode(v1, sizeof v1, &out, 0) == settings_blob::accepted);
    CHECK(strcmp(out.wifi_ssid, "Office-5G") == 0);
    CHECK(strcmp(out.panel_id, "0123456789abcdef0123456789abcdef") == 0);
    CHECK(out.feed_stream == kFeedTranslation && strcmp(out.feed_lang, "SPANISH") == 0);
    CHECK(out.feed_split == 0 && out.feed2_stream == kFeedNone && out.feed2_lang[0] == '\0');
    CHECK(out.schema == kSettingsSchema);
    // A short blob that names schema 2, and a long one that names schema 1, are not read.
    relay_settings_t lie = example_settings();
    memcpy(v1, &lie, sizeof v1);
    CHECK(settings_decode(v1, sizeof v1, &out, 0) == settings_blob::wrong_schema);
    lie.schema = 1;
    CHECK(settings_decode(&lie, sizeof lie, &out, 0) == settings_blob::wrong_schema);
}

}  // namespace

void check_discovery()
{
    char name[kRelayNameCap];
    relay_name_clean("  Main Hall  ", name, sizeof name);
    CHECK(strcmp(name, "Main Hall") == 0);
    relay_name_clean("Caf\xC3\xA9 \xE2\x80\x93 hall", name, sizeof name);  // each non-ASCII character is one ?
    CHECK(strcmp(name, "Caf? ? hall") == 0);
    relay_name_clean(std::string(80, 'x').c_str(), name, sizeof name);
    CHECK(strlen(name) == kRelayNameCap - 1);
    relay_name_clean("tab\there", name, sizeof name);
    CHECK(strcmp(name, "tab?here") == 0);
    relay_name_clean(nullptr, name, sizeof name);
    CHECK(name[0] == '\0');

    relay_found a = {{192, 168, 1, 20}, 80, "Main Hall"};
    relay_found b = {{192, 168, 1, 31}, 8080, "Chapel"};
    char url[64];
    CHECK(relay_url_make(a, url, sizeof url) && strcmp(url, "http://192.168.1.20") == 0);
    CHECK(relay_url_make(b, url, sizeof url) && strcmp(url, "http://192.168.1.31:8080") == 0);
    CHECK(!relay_url_make(a, url, 10));  // too small a buffer
    CHECK(!relay_url_make(relay_found{{0, 0, 0, 0}, 80, "x"}, url, sizeof url));
    CHECK(!relay_url_make(relay_found{{127, 0, 0, 1}, 80, "x"}, url, sizeof url));
    CHECK(!relay_url_make(relay_found{{10, 0, 0, 1}, 0, "x"}, url, sizeof url));
    // What the panel hands the caption client is something it reads back.
    char host[64];
    uint16_t port = 0;
    CHECK(relay_url_make(b, url, sizeof url) && caption_url_split(url, host, sizeof host, &port));
    CHECK(strcmp(host, "192.168.1.31") == 0 && port == 8080);
    CHECK(relay_url_make(a, url, sizeof url) && caption_url_split(url, host, sizeof host, &port) && port == 80);

    // Nothing remembered: the first usable answer. Unusable answers are skipped.
    relay_found bad = {{0, 0, 0, 0}, 80, "Broken"};
    const relay_found both[] = {bad, a, b};
    CHECK(relay_pick(both, 3, "") == 1);
    CHECK(relay_pick(both, 3, nullptr) == 1);
    CHECK(relay_pick(both, 0, "") == -1);
    CHECK(relay_pick(&bad, 1, "") == -1);
    // Remembered: stays with that one, whatever order the answers come in, and never takes another.
    const relay_found swapped[] = {b, a};
    CHECK(relay_pick(swapped, 2, "Main Hall") == 1);
    CHECK(relay_pick(swapped, 2, "Chapel") == 0);
    CHECK(relay_pick(&b, 1, "Main Hall") == -1);
    CHECK(relay_pick(swapped, 2, "main hall") == -1);  // names are compared exactly
    // With the id remembered too, a renamed Relay is still this panel's, ahead of one that took its old name.
    relay_found renamed = a, taker = b;
    snprintf(renamed.id, sizeof renamed.id, "%s", "0123456789abcdef");
    snprintf(taker.name, sizeof taker.name, "%s", "Main Hall");
    const relay_found moved[] = {taker, renamed};
    CHECK(relay_pick(moved, 2, "Old name", "0123456789abcdef") == 1);
    CHECK(relay_pick(moved, 2, "Main Hall", "0123456789abcdef") == 1);
    // A Relay that announces no id, or another one, is still known by its name.
    CHECK(relay_pick(moved, 1, "Main Hall", "0123456789abcdef") == 0);
    CHECK(relay_pick(moved, 1, "Chapel", "0123456789abcdef") == -1);
}

// The panel's check-in with Relay, and what Relay tells it back (`panel_link_format.h`).
// The operator's lock (#126): what Relay sends, the keypad's rules and the NVS copy.
void check_lock()
{
    auto parse = [](const char *json, panel_policy *out) { return lock_policy_parse(json, json + strlen(json), out); };
    panel_policy p;
    CHECK(parse("{\"type\":\"panel_policy\",\"lock\":true,\"pin\":\"2468\",\"unlock_s\":600}", &p) && p.lock &&
          strcmp(p.pin, "2468") == 0 && p.unlock_s == 600);
    CHECK(parse("{\"lock\":false}", &p) && !p.lock && p.pin[0] == '\0' && p.unlock_s == kLockUnlockDefaultS);
    CHECK(parse("{\"lock\":true,\"pin\":\"\"}", &p) && p.lock && p.pin[0] == '\0');
    CHECK(parse("{\"lock\":true,\"pin\":\"12345678\",\"unlock_s\":60}", &p) && strcmp(p.pin, "12345678") == 0);
    // Nothing partial: a bad field leaves the old policy as it was.
    panel_policy keep;
    keep.lock = true;
    snprintf(keep.pin, sizeof keep.pin, "%s", "1111");
    for (const char *bad : {"{}", "{\"lock\":\"yes\"}", "{\"lock\":1}", "{\"lock\":true,\"pin\":\"123\"}",
                            "{\"lock\":true,\"pin\":\"123456789\"}", "{\"lock\":true,\"pin\":\"12a4\"}",
                            "{\"lock\":true,\"pin\":1234}", "{\"lock\":true,\"unlock_s\":59}",
                            "{\"lock\":true,\"unlock_s\":3601}", "{\"lock\":true,\"unlock_s\":-5}"}) {
        panel_policy q = keep;
        CHECK(!parse(bad, &q) && lock_policy_equal(q, keep));
    }
    // On the stream and in a check-in reply. An event of a type the panel does not know is still nothing.
    const char *ev = "{\"type\":\"panel_policy\",\"lock\":true,\"pin\":\"2468\",\"unlock_s\":300}";
    panel_event e = panel_parse_event(ev, strlen(ev));
    CHECK(e.kind == panel_message::policy && e.policy.lock && strcmp(e.policy.pin, "2468") == 0);
    const char *odd = "{\"type\":\"panel_policy\",\"lock\":true,\"pin\":\"24\"}";
    CHECK(panel_parse_event(odd, strlen(odd)).kind == panel_message::none);
    const char *reply = "{\"ok\":true,\"name\":\"Lobby\",\"interval_s\":30,\"service\":{\"mode\":\"off\",\"service_type\":null},"
                        "\"policy\":{\"type\":\"panel_policy\",\"lock\":false,\"pin\":\"\",\"unlock_s\":300}}";
    panel_reply r = panel_parse_reply(reply, strlen(reply));
    CHECK(r.ok && r.has_policy && !r.policy.lock);
    const char *old = "{\"ok\":true,\"name\":\"Lobby\",\"interval_s\":30}";
    CHECK(!panel_parse_reply(old, strlen(old)).has_policy);

    // The keypad.
    lock_state st;
    CHECK(!st.refuses() && st.try_pin("1234", 0) == lock_try::open);
    panel_policy locked;
    locked.lock = true;
    st.set(locked);
    CHECK(st.refuses() && !st.has_pin() && st.try_pin("1234", 0) == lock_try::no_pin);
    snprintf(locked.pin, sizeof locked.pin, "%s", "2468");
    locked.unlock_s = 120;
    st.set(locked);
    CHECK(st.refuses() && st.has_pin());
    CHECK(st.try_pin("2469", 10) == lock_try::wrong && st.refuses());
    CHECK(st.try_pin("246", 20) == lock_try::wrong && st.try_pin("24680", 30) == lock_try::wrong);
    CHECK(st.try_pin("2468", 40) == lock_try::unlocked && !st.refuses() && st.wrong == 0);
    st.tick(119999);
    CHECK(!st.refuses());
    st.tick(120000);
    CHECK(st.refuses());  // locked again after the unlock time with no touch
    // The same policy again (it comes on every check-in) keeps an unlock; a new PIN ends it.
    CHECK(st.try_pin("2468", 50) == lock_try::unlocked);
    st.set(locked);
    CHECK(!st.refuses());
    panel_policy longer = locked;
    longer.unlock_s = 600;
    st.set(longer);
    CHECK(!st.refuses() && st.policy.unlock_s == 600);  // only the time changed
    snprintf(longer.pin, sizeof longer.pin, "%s", "1357");
    st.set(longer);
    CHECK(st.refuses());
    // Five wrong in a row: the keypad waits a minute, even for the right PIN, then starts again.
    for (int i = 0; i < 4; ++i) {
        CHECK(st.try_pin("0000", 1000) == lock_try::wrong);
    }
    CHECK(st.try_pin("0000", 1000) == lock_try::wait && st.wait_left_ms(1000) == kLockWaitMs);
    CHECK(st.try_pin("1357", 1000 + kLockWaitMs - 1) == lock_try::wait && st.refuses());
    CHECK(st.wait_left_ms(1000 + kLockWaitMs) == 0);
    CHECK(st.try_pin("0000", 1000 + kLockWaitMs) == lock_try::wrong && st.wrong == 1);
    CHECK(st.try_pin("1357", 1000 + kLockWaitMs) == lock_try::unlocked);
    // The tick wraps (LVGL's 32-bit milliseconds): the wait still ends.
    lock_state w;
    w.set(longer);
    for (int i = 0; i < 5; ++i) {
        w.try_pin("0000", 0xFFFFFF00u);
    }
    CHECK(w.wait_left_ms(0xFFFFFF00u + kLockWaitMs) == 0);
    // Unlocking from Relay ends it at once.
    panel_policy open;
    st.set(open);
    CHECK(!st.refuses() && st.try_pin("1357", 0) == lock_try::open);

    // The NVS copy.
    panel_policy back;
    CHECK(lock_from_blob(lock_to_blob(longer), &back) && lock_policy_equal(back, longer));
    lock_blob b = lock_to_blob(longer);
    b.version = 9;
    CHECK(!lock_from_blob(b, &back));
    b = lock_to_blob(longer);
    b.unlock_s = 5;
    CHECK(!lock_from_blob(b, &back));
    b = lock_to_blob(longer);
    memset(b.pin, '7', sizeof b.pin);
    CHECK(!lock_from_blob(b, &back));
    b = lock_to_blob(longer);
    b.pin[1] = 'x';
    CHECK(!lock_from_blob(b, &back));
}

void check_panel_link()
{
    panel_status st = {};
    snprintf(st.id, sizeof st.id, "%s", "0123456789abcdef0123456789abcdef");
    snprintf(st.version, sizeof st.version, "%s", "0.1.0");
    snprintf(st.ip, sizeof st.ip, "%s", "192.168.1.50");
    st.uptime_s = 42;
    st.has_rssi = true;
    st.rssi = -58;
    st.feed_count = 1;
    st.feeds[0] = feed_pick_make(kFeedTranslation, "SPANISH");

    char body[kPanelBodyMax];
    size_t n = panel_checkin_body(body, sizeof body, st);
    CHECK(n > 0 && n == strlen(body));
    char expected[kPanelBodyMax];
    snprintf(expected, sizeof expected, "%s%s%s",
             "{\"id\":\"0123456789abcdef0123456789abcdef\",\"name\":\"Panel 0123\",\"version\":\"0.1.0\","
             "\"rotation\":0,\"scripts\":[\"latin\"],\"feeds\":[{\"stream\":\"translation\",\"lang\":\"SPANISH\"}],",
             kFeedPanes > 2 ? "\"panes\":4," : "",
             "\"ip\":\"192.168.1.50\",\"uptime_s\":42,\"rssi\":-58,\"feed_rev\":0,\"rotation_rev\":0,\"idle_s\":0}");
    CHECK(strcmp(body, expected) == 0);
    // The body is JSON the readers here understand.
    uint64_t up = 0;
    CHECK(caption_json::read_uint(caption_json::get(body, body + n, "uptime_s"), body + n, &up) && up == 42);

    // Two feeds, a transcription, no radio and no address: the fields that are unknown are left out.
    st.feed_count = 2;
    st.feeds[0] = feed_pick_make(kFeedTranscription, nullptr);
    st.feeds[1] = feed_pick_make(kFeedTranslation, "FRENCH");
    st.has_rssi = false;
    st.ip[0] = '\0';
    st.feed_rev = 7;
    n = panel_checkin_body(body, sizeof body, st);
    CHECK(strstr(body, "\"feeds\":[{\"stream\":\"transcription\"},{\"stream\":\"translation\",\"lang\":\"FRENCH\"}]") != nullptr);
    CHECK(strstr(body, "\"ip\"") == nullptr && strstr(body, "\"rssi\"") == nullptr);
    st.idle_s = 4000000000u;
    n = panel_checkin_body(body, sizeof body, st);
    CHECK(strstr(body, "\"feed_rev\":7,\"rotation_rev\":0,\"idle_s\":4000000000}") != nullptr);
    st.idle_s = 0;
    // The board and the rotation (#122), and a Service feed with its type.
    snprintf(st.board, sizeof st.board, "%s", RELAY_BOARD_ID);
    st.rotation = 180;
    st.feeds[1] = feed_pick_make(kFeedService, "7");
    n = panel_checkin_body(body, sizeof body, st);
    CHECK(strstr(body, "\"version\":\"0.1.0\",\"board\":\"" RELAY_BOARD_ID "\",\"rotation\":180,") != nullptr);
    CHECK(strstr(body, "{\"stream\":\"service\",\"service_type\":\"7\"}]") != nullptr);
    st.feeds[1] = feed_pick_make(kFeedService, "");  // a service with no type is not reported
    n = panel_checkin_body(body, sizeof body, st);
    CHECK(strstr(body, "\"feeds\":[{\"stream\":\"transcription\"}]") != nullptr);
    st.feeds[1] = feed_pick_make(kFeedTranslation, "FRENCH");
    st.board[0] = '\0';
    st.rotation = 0;
    st.feed_count = 0;  // a panel with nothing chosen says so
    n = panel_checkin_body(body, sizeof body, st);
    CHECK(strstr(body, "\"feeds\":[]") != nullptr);
    st.feed_count = 2;
    st.feeds[0] = feed_pick();  // a pane with no feed is not reported
    n = panel_checkin_body(body, sizeof body, st);
    CHECK(strstr(body, "\"feeds\":[{\"stream\":\"translation\",\"lang\":\"FRENCH\"}]") != nullptr);

    // Text is escaped, and a body that does not fit is refused, not cut.
    snprintf(st.version, sizeof st.version, "%s", "a\"b\\c\n");
    n = panel_checkin_body(body, sizeof body, st);
    CHECK(strstr(body, "\"version\":\"a\\\"b\\\\c\\u000a\"") != nullptr);
    CHECK(panel_checkin_body(body, 60, st) == 0);
    CHECK(panel_checkin_body(body, 0, st) == 0);
    CHECK(kPanelBodyMax < 2048);  // Relay's cap (app/panels.py CHECKIN_MAX_BYTES)

    char name[kPanelNameMax];
    CHECK(panel_default_name("abcd1234", name, sizeof name) > 0 && strcmp(name, "Panel abcd") == 0);

    // The requests.
    char req[640];
    n = panel_checkin_request(req, sizeof req, "10.0.2.2", 8000, "{\"a\":1}", 7, "0.1.0");
    CHECK(n > 0 && n == strlen(req));
    CHECK(strncmp(req, "POST /api/panels/checkin HTTP/1.1\r\nHost: 10.0.2.2:8000\r\n", 56) == 0);
    CHECK(strstr(req, "Content-Length: 7\r\n") != nullptr && strstr(req, "Connection: close\r\n\r\n{\"a\":1}") != nullptr);
    CHECK(panel_checkin_request(req, sizeof req, "relay.local", 80, "{}", 2, "0.1.0") > 0 &&
          strstr(req, "Host: relay.local\r\n") != nullptr);
    CHECK(panel_checkin_request(req, 30, "10.0.2.2", 8000, "{}", 2, "0.1.0") == 0);
    n = panel_events_request(req, sizeof req, "10.0.2.2", 8000, st.id, "0.1.0");
    CHECK(n > 0 && strncmp(req, "GET /api/panels/0123456789abcdef0123456789abcdef/events HTTP/1.1\r\n", 65) == 0);
    CHECK(strstr(req, "Accept: text/event-stream\r\n") != nullptr);
    CHECK(panel_events_request(req, sizeof req, "10.0.2.2", 8000, "../admin", "0.1.0") == 0);  // not a panel ID
    CHECK(panel_events_request(req, 40, "10.0.2.2", 8000, st.id, "0.1.0") == 0);

    // A `set_feed`, as Relay writes it.
    auto event = [](const char *json) { return panel_parse_event(json, strlen(json)); };
    panel_event ev = event("{\"type\":\"set_feed\",\"rev\":3,\"feeds\":[{\"stream\":\"transcription\"}]}");
    CHECK(ev.kind == panel_message::set_feed && ev.feed.rev == 3 && ev.feed.count == 1 &&
          ev.feed.feeds[0].stream == kFeedTranscription);
    ev = event("{\"type\":\"set_feed\",\"rev\":4,\"feeds\":[{\"stream\":\"translation\",\"lang\":\"FRENCH\"},"
               "{\"stream\":\"translation\",\"lang\":\"SPANISH\"}]}");
    CHECK(ev.kind == panel_message::set_feed && ev.feed.count == 2 && strcmp(ev.feed.feeds[0].lang, "FRENCH") == 0 &&
          strcmp(ev.feed.feeds[1].lang, "SPANISH") == 0);
    // What Relay would never send is ignored, not half applied.
    for (const char *bad : {
             "{\"type\":\"set_feed\",\"rev\":1,\"feeds\":[]}",
             "{\"type\":\"set_feed\",\"rev\":1}",
             "{\"type\":\"set_feed\",\"feeds\":[{\"stream\":\"transcription\"}]}",
             "{\"type\":\"set_feed\",\"rev\":-1,\"feeds\":[{\"stream\":\"transcription\"}]}",
             "{\"type\":\"set_feed\",\"rev\":99999999999,\"feeds\":[{\"stream\":\"transcription\"}]}",
             "{\"type\":\"set_feed\",\"rev\":1,\"feeds\":[{\"stream\":\"nope\"}]}",
             "{\"type\":\"set_feed\",\"rev\":1,\"feeds\":[{\"stream\":\"translation\"}]}",
             "{\"type\":\"set_feed\",\"rev\":1,\"feeds\":[{\"stream\":\"translation\",\"lang\":\"\"}]}",
             "{\"type\":\"set_feed\",\"rev\":1,\"feeds\":[{\"stream\":\"transcription\"},{\"stream\":\"transcription\"},"
             "{\"stream\":\"transcription\"}]}",
             "{\"type\":\"set_feed\",\"rev\":1,\"feeds\":\"transcription\"}",
             "{\"type\":\"snapshot\"}", "{\"type\":5}", "{}", "[]", "nope", ""}) {
        CHECK(event(bad).kind == panel_message::none);
    }
    // The service as a feed (#122): its type is kept where a translation keeps its language.
    ev = event("{\"type\":\"set_feed\",\"rev\":5,\"feeds\":[{\"stream\":\"service\",\"service_type\":\"1234567\"},"
               "{\"stream\":\"transcription\"}]}");
    CHECK(ev.kind == panel_message::set_feed && ev.feed.count == 2 && ev.feed.feeds[0].stream == kFeedService &&
          strcmp(ev.feed.feeds[0].lang, "1234567") == 0 && ev.feed.feeds[1].stream == kFeedTranscription);
    for (const char *bad : {
             "{\"type\":\"set_feed\",\"rev\":1,\"feeds\":[{\"stream\":\"service\"}]}",
             "{\"type\":\"set_feed\",\"rev\":1,\"feeds\":[{\"stream\":\"service\",\"service_type\":\"\"}]}",
             "{\"type\":\"set_feed\",\"rev\":1,\"feeds\":[{\"stream\":\"service\",\"service_type\":\"7a\"}]}",
             "{\"type\":\"set_feed\",\"rev\":1,\"feeds\":[{\"stream\":\"service\",\"service_type\":7}]}",
             "{\"type\":\"set_feed\",\"rev\":1,\"feeds\":[{\"stream\":\"service\",\"service_type\":"
             "\"12345678901234567890123\"}]}"}) {
        CHECK(event(bad).kind == panel_message::none);
    }
    // Rotation and Reboot (#122).
    ev = event("{\"type\":\"set_rotation\",\"rev\":2,\"deg\":180}");
    CHECK(ev.kind == panel_message::set_rotation && ev.rotation.rev == 2 && ev.rotation.deg == 180);
    ev = event("{\"type\":\"set_rotation\",\"rev\":3,\"deg\":0}");
    CHECK(ev.kind == panel_message::set_rotation && ev.rotation.rev == 3 && ev.rotation.deg == 0);
    for (const char *bad : {"{\"type\":\"set_rotation\",\"rev\":1,\"deg\":45}",
                            "{\"type\":\"set_rotation\",\"rev\":1,\"deg\":-180}",
                            "{\"type\":\"set_rotation\",\"rev\":1,\"deg\":\"180\"}", "{\"type\":\"set_rotation\"}",
                            "{\"type\":\"set_rotation\",\"deg\":180}",
                            "{\"type\":\"set_rotation\",\"rev\":1,\"deg\":4294967476}"}) {
        CHECK(event(bad).kind == panel_message::none);
    }
    CHECK(event("{\"type\":\"reboot\"}").kind == panel_message::reboot);
    CHECK(panel_rotation_needs_restart(180, 0) && panel_rotation_needs_restart(0, 180));
    CHECK(!panel_rotation_needs_restart(180, 180) && !panel_rotation_needs_restart(0, 0));
    CHECK(panel_rotation_needs_restart(90, 0) && !panel_rotation_needs_restart(45, 0));

    ev = event("{\"type\":\"update_available\",\"version\":\"0.2.0\",\"size\":1234}");
    CHECK(ev.kind == panel_message::update_available && !ev.update.present);  // not enough to act on
    CHECK(event("{\"type\":\"update_available\"}").kind == panel_message::update_available);

    // A check-in reply.
    auto reply = [](const char *json) { return panel_parse_reply(json, strlen(json)); };
    panel_reply r = reply("{\"ok\":true,\"name\":\"Lobby\",\"interval_s\":30}");
    CHECK(r.ok && !r.has_feed && strcmp(r.name, "Lobby") == 0);
    r = reply("{\"ok\":true,\"name\":\"Lobby\",\"interval_s\":30,\"set_feed\":{\"type\":\"set_feed\",\"rev\":2,"
              "\"feeds\":[{\"stream\":\"translation\",\"lang\":\"FRENCH\"}]}}");
    CHECK(r.ok && r.has_feed && r.feed.rev == 2 && r.feed.count == 1 && strcmp(r.feed.feeds[0].lang, "FRENCH") == 0);
    r = reply("{\"ok\":true,\"set_feed\":{\"rev\":2,\"feeds\":[]}}");
    CHECK(r.ok && !r.has_feed);  // a feed that does not read is dropped, the check-in still counts
    CHECK(!r.has_rotation);      // no rotation set: the panel is left as it is
    r = reply("{\"ok\":true,\"set_rotation\":{\"type\":\"set_rotation\",\"rev\":4,\"deg\":180}}");
    CHECK(r.ok && r.has_rotation && r.rotation.rev == 4 && r.rotation.deg == 180);
    r = reply("{\"ok\":true,\"set_rotation\":{\"rev\":4,\"deg\":45}}");
    CHECK(r.ok && !r.has_rotation);
    CHECK(!reply("{\"ok\":true,\"rotation\":180}").has_rotation);  // the angle alone is not an operator rotation
    CHECK(!reply("{\"ok\":false}").ok && !reply("{\"detail\":\"too many panels\"}").ok && !reply("").ok);
    // A name longer than the field is cut, not overrun.
    r = reply("{\"ok\":true,\"name\":\"0123456789012345678901234567890123456789\"}");
    CHECK(r.ok && strlen(r.name) < kPanelNameMax);

    // Applying: a revision already applied is not applied again; any other is.
    CHECK(!panel_should_apply(3, 3));
    CHECK(panel_should_apply(4, 3));
    CHECK(panel_should_apply(1, 3));  // Relay's counter restarted
    CHECK(panel_should_apply(1, 0));

    // The stream's retry: a panel Relay does not know is retried soon, anything else backs off.
    CHECK(panel_events_wait_ms(5, 404) == 2000);
    CHECK(panel_events_wait_ms(0, 0) == 1000 && panel_events_wait_ms(9, 500) == 30000);
}

// An application head as a built image has it: header, segment header, descriptor with version and project.
static void make_head(uint8_t *h, const char *version, const char *project)
{
    memset(h, 0, kOtaHeadBytes);
    h[0] = 0xE9;
    h[kOtaAppDescMagicOffset] = 0x32;
    h[kOtaAppDescMagicOffset + 1] = 0x54;
    h[kOtaAppDescMagicOffset + 2] = 0xCD;
    h[kOtaAppDescMagicOffset + 3] = 0xAB;
    memcpy(h + kOtaVersionOffset, version, strlen(version));
    memcpy(h + kOtaProjectOffset, project, strlen(project));
}

// Alerts (#121): the Alert feed's buttons, the flash, the requests, and the feed as a pick.
void check_alerts()
{
    // The buttons, whole in each message.
    const char *msg =
        R"({"type":"alerts","buttons":[{"id":"0677be7d","name":"FOH booth","state":"on","from":"Drums","seen_on":"",)"
        R"("age_s":3},{"id":"1234abcd","name":"Everyone on stage","state":"seen","seen_on":"Wedge L","age_s":75},)"
        R"({"id":"nothex!!","name":"Bad"},{"id":"aaaabbbb","name":""},{"id":"ccccdddd","name":"Keys"}]})";
    alert_board b;
    CHECK(alert_apply(&b, msg, strlen(msg), 1000) == alert_change::state);
    CHECK(b.known && b.count == 3 && b.changes == 1 && b.at_ms == 1000);
    CHECK(strcmp(b.buttons[0].name, "FOH booth") == 0 && b.buttons[0].state == alert_button_state::on &&
          strcmp(b.buttons[0].from, "Drums") == 0 && b.buttons[0].age_s == 3);
    CHECK(b.buttons[1].state == alert_button_state::seen && strcmp(b.buttons[1].seen_on, "Wedge L") == 0);
    CHECK(strcmp(b.buttons[2].id, "ccccdddd") == 0 && b.buttons[2].state == alert_button_state::idle);
    // The same again (a heartbeat) changes nothing the pane shows, though the ages move.
    CHECK(alert_apply(&b, msg, strlen(msg), 16000) == alert_change::tick && b.changes == 1 && b.at_ms == 16000);
    const char *other = R"({"type":"targets","live":[]})";
    CHECK(alert_apply(&b, other, strlen(other), 0) == alert_change::ignored && b.count == 3);
    const char *junk = R"({"type":"alerts","buttons":7})";
    CHECK(alert_apply(&b, junk, strlen(junk), 0) == alert_change::malformed && b.count == 3);
    CHECK(alert_apply(&b, "nope", 4, 0) == alert_change::malformed);
    const char *none = R"({"type":"alerts","buttons":[]})";
    CHECK(alert_apply(&b, none, strlen(none), 0) == alert_change::state && b.known && b.count == 0 && b.changes == 2);

    // The words under a button.
    char words[96];
    alert_button on;
    on.state = alert_button_state::on;
    snprintf(on.from, sizeof on.from, "Drums");
    alert_button_words(on, 0, words, sizeof words);
    CHECK(strcmp(words, "Flashing - from Drums - tap to stop") == 0);
    alert_button seen;
    seen.state = alert_button_state::seen;
    snprintf(seen.seen_on, sizeof seen.seen_on, "Booth");
    alert_button_words(seen, 75, words, sizeof words);
    CHECK(strcmp(words, "Seen on Booth - 1 min ago") == 0);
    alert_button missed;
    missed.state = alert_button_state::missed;
    alert_button_words(missed, 12, words, sizeof words);
    CHECK(strcmp(words, "Not seen - 12 s ago") == 0);
    CHECK(alert_button_words(alert_button(), 0, words, sizeof words) == 0 && words[0] == '\0');

    // Being flashed: on the event stream.
    const char *flash = R"({"type":"alert","id":"00112233aabbccdd","from":"Drums","to":"FOH booth","ends_in_s":120,"hz":9})";
    panel_event ev = panel_parse_event(flash, strlen(flash));
    CHECK(ev.kind == panel_message::alert && strcmp(ev.alert.id, "00112233aabbccdd") == 0 &&
          strcmp(ev.alert.from, "Drums") == 0 && strcmp(ev.alert.to, "FOH booth") == 0 && ev.alert.ends_in_s == 120);
    CHECK(ev.alert.hz == kAlertFlashMaxHz);   // never faster than twice a second, whatever Relay says
    const char *noid = R"({"type":"alert","id":"xyz","from":"Drums"})";
    CHECK(panel_parse_event(noid, strlen(noid)).kind == panel_message::none);
    const char *forever = R"({"type":"alert","id":"00112233aabbccdd","ends_in_s":99999})";
    CHECK(panel_parse_event(forever, strlen(forever)).alert.ends_in_s == kAlertEndsMaxS);
    const char *end = R"({"type":"alert_end","id":"00112233aabbccdd","why":"seen"})";
    ev = panel_parse_event(end, strlen(end));
    CHECK(ev.kind == panel_message::alert_end && strcmp(ev.alert_end_id, "00112233aabbccdd") == 0);

    // Stage messages (#214): words over the feed, no flash, no tap.
    const char *smsg = R"({"type":"message","id":"00112233aabbccdd","from":"Drums","text":"Wrap up","banner":true,"ends_in_s":300})";
    ev = panel_parse_event(smsg, strlen(smsg));
    CHECK(ev.kind == panel_message::message && strcmp(ev.message.id, "00112233aabbccdd") == 0 &&
          strcmp(ev.message.text, "Wrap up") == 0 && strcmp(ev.message.from, "Drums") == 0 && ev.message.banner &&
          ev.message.ends_in_s == 300);
    const char *plain = R"({"type":"message","id":"00112233aabbccdd","text":"5 minutes"})";
    ev = panel_parse_event(plain, strlen(plain));
    CHECK(ev.kind == panel_message::message && !ev.message.banner && ev.message.from[0] == '\0' &&
          ev.message.ends_in_s == kMessageEndsMaxS);
    const char *nowords = R"({"type":"message","id":"00112233aabbccdd","text":""})";
    CHECK(panel_parse_event(nowords, strlen(nowords)).kind == panel_message::none);
    const char *noid2 = R"({"type":"message","id":"xyz","text":"Hi"})";
    CHECK(panel_parse_event(noid2, strlen(noid2)).kind == panel_message::none);
    const char *mend = R"({"type":"message_end","id":"00112233aabbccdd"})";
    ev = panel_parse_event(mend, strlen(mend));
    CHECK(ev.kind == panel_message::message_end && strcmp(ev.message_end_id, "00112233aabbccdd") == 0);
    alert_message sm;
    sm.ends_in_s = 10;
    CHECK(!alert_message_expired(sm, 14999) && alert_message_expired(sm, 15000));

    // Levels (#215): info is steady blue, attention flashes amber, urgent flashes red and white.
    const char *lvl_alert = R"({"type":"alert","id":"00112233aabbccdd","level":"attention","hz":1})";
    ev = panel_parse_event(lvl_alert, strlen(lvl_alert));
    CHECK(ev.kind == panel_message::alert && ev.alert.level == alert_level::attention);
    const char *lvl_info = R"({"type":"alert","id":"00112233aabbccdd","level":"info","hz":0})";
    ev = panel_parse_event(lvl_info, strlen(lvl_info));
    CHECK(ev.alert.level == alert_level::info && ev.alert.hz == 1);
    ev = panel_parse_event(flash, strlen(flash));
    CHECK(ev.alert.level == alert_level::urgent);   // an older Relay sends none: urgent, as before levels
    const char *lvl_bad = R"({"type":"alert","id":"00112233aabbccdd","level":"loud"})";
    CHECK(panel_parse_event(lvl_bad, strlen(lvl_bad)).alert.level == alert_level::urgent);
    const char *lvl_msg = R"({"type":"message","id":"00112233aabbccdd","text":"Go","level":"urgent"})";
    ev = panel_parse_event(lvl_msg, strlen(lvl_msg));
    CHECK(ev.kind == panel_message::message && ev.message.level == alert_level::urgent);
    ev = panel_parse_event(plain, strlen(plain));
    CHECK(ev.message.level == alert_level::info);   // a message with none is info
    CHECK(!alert_level_flashes(alert_level::info) && alert_level_flashes(alert_level::attention) &&
          alert_level_flashes(alert_level::urgent));
    CHECK(alert_level_look(alert_level::urgent, true).bg == 0xE00000 &&
          alert_level_look(alert_level::urgent, false).bg == 0xFFFFFF);
    CHECK(alert_level_look(alert_level::attention, true).bg == 0xF5B342 &&
          alert_level_look(alert_level::attention, false).bg != 0xF5B342);
    CHECK(alert_level_look(alert_level::info, true).bg == 0x1F52C2 &&
          alert_level_look(alert_level::info, false).bg == 0x1F52C2);

    // Red then white, half a period each; a panel that lost Relay stops a little after the auto-stop.
    CHECK(alert_flash_red(0, 1) && alert_flash_red(499, 1) && !alert_flash_red(500, 1) && alert_flash_red(1000, 1));
    CHECK(alert_flash_red(0, 2) && !alert_flash_red(250, 2) && alert_flash_red(500, 2));
    CHECK(!alert_flash_red(250, 7));   // clamped to two a second
    alert_flash f;
    f.ends_in_s = 60;
    CHECK(!alert_flash_expired(f, 64999) && alert_flash_expired(f, 65000));

    // Two alerts on: the newer shows, and ending it brings the older back.
    alert_stack<alert_flash, 2> live;
    alert_flash first = f;
    alert_flash second = f;
    snprintf(first.id, sizeof first.id, "aaaaaaaaaaaaaaaa");
    snprintf(second.id, sizeof second.id, "bbbbbbbbbbbbbbbb");
    live.put(first, 0);
    live.put(second, 10000);
    live.put(first, 1000);  // said again by a reconnect: it stays under the newer one
    CHECK(live.count == 2 && strcmp(live.items[1].id, second.id) == 0);
    CHECK(live.remove(second.id) && live.count == 1 && strcmp(live.items[0].id, first.id) == 0 && !live.remove(second.id));
    live.put(second, 10000);
    CHECK(live.prune(66000, alert_flash_expired) && live.count == 1 && strcmp(live.items[0].id, second.id) == 0);

    // Taps wait their turn instead of overwriting each other, and a failed acknowledgement is tried again.
    alert_queue q;
    q.push(first.id);
    q.push(second.id);
    q.push(first.id);
    char next[kAlertFlashIdBytes];
    CHECK(q.count == 2 && q.pop(next) && strcmp(next, first.id) == 0 && q.pop(next) && strcmp(next, second.id) == 0 &&
          !q.pop(next));
    CHECK(alert_ack_retry(0) && alert_ack_retry(503) && !alert_ack_retry(200) && !alert_ack_retry(404));

    // The requests.
    const char *pid = "0123456789abcdef0123456789abcdef";
    char req[512];
    size_t n = alert_send_request(req, sizeof req, "relay.local", 8000, "0677be7d", pid, "0.6.0");
    CHECK(n > 0 && strstr(req, "POST /api/alerts/0677be7d/send HTTP/1.1\r\n") == req);
    CHECK(strstr(req, "Host: relay.local:8000\r\n") != nullptr && strstr(req, "Content-Length: 44\r\n") != nullptr);
    CHECK(strstr(req, "\r\n\r\n{\"panel\":\"0123456789abcdef0123456789abcdef\"}") != nullptr);
    CHECK(alert_send_request(req, sizeof req, "relay.local", 8000, "../admin", pid, "0.6.0") == 0);
    CHECK(alert_send_request(req, sizeof req, "relay.local", 8000, "0677be7d", "short", "0.6.0") == 0);
    CHECK(alert_send_request(req, 40, "relay.local", 8000, "0677be7d", pid, "0.6.0") == 0);
    n = alert_ack_request(req, sizeof req, "relay.local", 80, "00112233aabbccdd", pid, "0.6.0");
    CHECK(n > 0 && strstr(req, "POST /api/alerts/ack HTTP/1.1\r\nHost: relay.local\r\n") == req);
    CHECK(strstr(req, "{\"id\":\"00112233aabbccdd\",\"panel\":\"0123456789abcdef0123456789abcdef\"}") != nullptr);
    CHECK(alert_ack_request(req, sizeof req, "relay.local", 80, "00112233", pid, "0.6.0") == 0);

    // The Alert feed as a pick: saved, offered last, never a fallback, reported and set by Relay.
    const feed_pick a = feed_pick_make(kFeedAlert, "ignored");
    CHECK(a.stream == kFeedAlert && a.lang[0] == '\0');
    feed_options base;
    base.known = true;
    const feed_options with = feed_options_with_alert(base);
    CHECK(with.count == 1 && with.items[0].pick.stream == kFeedAlert && strcmp(with.items[0].label, "Alert buttons") == 0);
    const feed_resolved r = feed_resolve(a, base, false);
    CHECK(feed_pick_same(r.pick, a) && !r.fallback);
    CHECK(caption_request(req, sizeof req, "relay.local", 8000, kFeedAlert, "", 99, "0.6.0") > 0);
    CHECK(strstr(req, "GET /stream?stream=alert HTTP/1.1\r\n") == req);
    char title[24];
    caption_feed_title(kFeedAlert, "", title, sizeof title);
    CHECK(strcmp(title, "Alerts") == 0);
    relay_settings_t st = example_settings();
    st.feed_stream = kFeedAlert;
    st.feed2_stream = kFeedLast + 1;
    relay_settings_t out = {};
    CHECK(settings_decode(&st, sizeof st, &out, 0) == settings_blob::accepted);
    CHECK(out.feed_stream == kFeedAlert && out.feed2_stream == kFeedNone);
    const char *set = R"({"type":"set_feed","rev":4,"feeds":[{"stream":"alert"},{"stream":"transcription"}]})";
    ev = panel_parse_event(set, strlen(set));
    CHECK(ev.kind == panel_message::set_feed && ev.feed.count == 2 && ev.feed.feeds[0].stream == kFeedAlert);
    panel_status ps = {};
    snprintf(ps.id, sizeof ps.id, "%s", pid);
    snprintf(ps.version, sizeof ps.version, "0.6.0");
    ps.feed_count = 1;
    ps.feeds[0] = a;
    char body[600];
    CHECK(panel_checkin_body(body, sizeof body, ps) > 0 && strstr(body, R"("feeds":[{"stream":"alert"}])") != nullptr);
}

void check_update()
{
    using namespace update_format;
    uint8_t head[kOtaHeadBytes];
    make_head(head, "0.2.0", "relay-display-app");
    CHECK(ota_inspect_head(head, sizeof head) == ota_verdict::accept);
    CHECK(ota_inspect_head(head, sizeof head - 1) == ota_verdict::not_an_image);
    uint8_t bad[kOtaHeadBytes];
    memcpy(bad, head, sizeof bad);
    bad[0] = 0x00;
    CHECK(ota_inspect_head(bad, sizeof bad) == ota_verdict::not_an_image);
    memcpy(bad, head, sizeof bad);
    bad[kOtaAppDescMagicOffset] = 0;  // a bootloader's descriptor: the merged serial image
    CHECK(ota_inspect_head(bad, sizeof bad) == ota_verdict::merged_image);
    CHECK(error_for(ota_verdict::merged_image) == update_error::compatible && error_for(ota_verdict::older) == update_error::version &&
          error_for(ota_verdict::not_an_image) == update_error::download);

    CHECK(ota_project_matches(head, sizeof head, "relay-display-app"));
    CHECK(!ota_project_matches(head, sizeof head, "relay-display"));      // a prefix is not the name
    CHECK(!ota_project_matches(head, sizeof head, "relay-display-app2"));
    CHECK(!ota_project_matches(head, sizeof head, "vxp-io-8di8ro"));
    uint8_t other[kOtaHeadBytes];
    make_head(other, "0.2.0", "vxp-io-8di8ro");
    CHECK(!ota_project_matches(other, sizeof other, "relay-display-app"));
    CHECK(ota_version_matches(head, sizeof head, "0.2.0") && !ota_version_matches(head, sizeof head, "0.2.1") &&
          !ota_version_matches(head, sizeof head, "0.2"));

    // An update only goes forward; the same version again is allowed.
    CHECK(ota_inspect_version(head, sizeof head, "0.1.0") == ota_verdict::accept);
    CHECK(ota_inspect_version(head, sizeof head, "0.2.0") == ota_verdict::accept);
    CHECK(ota_inspect_version(head, sizeof head, "0.2.1") == ota_verdict::older);
    CHECK(ota_inspect_version(head, sizeof head, "0.10.0") == ota_verdict::older);    // numbers, not text
    uint8_t ten[kOtaHeadBytes];
    make_head(ten, "0.10.0", "relay-display-app");
    CHECK(ota_inspect_version(ten, sizeof ten, "0.9.0") == ota_verdict::accept);
    CHECK(ota_inspect_version(head, sizeof head, "junk") == ota_verdict::accept);     // a running version nobody can read
    uint8_t unreadable[kOtaHeadBytes];
    make_head(unreadable, "next", "relay-display-app");
    CHECK(ota_inspect_version(unreadable, sizeof unreadable, "0.1.0") == ota_verdict::older);

    // What proves a new image works.
    CHECK(ota_confirmed_by(true, true, true));
    CHECK(!ota_confirmed_by(false, true, true) && !ota_confirmed_by(true, false, true) &&
          !ota_confirmed_by(true, true, false));

    // What Relay may offer.
    CHECK(version_ok("0.2.0") && version_ok("10.20.30"));
    CHECK(!version_ok("") && !version_ok("0.2") && !version_ok("v0.2.0") && !version_ok("0.2.0-rc1") && !version_ok(nullptr));
    CHECK(path_ok("/api/panels/firmware/0.2.0.bin"));
    CHECK(!path_ok("") && !path_ok("api/x") && !path_ok("http://evil/x") && !path_ok("//evil/x") && !path_ok("/a/../b") &&
          !path_ok("/a b") && !path_ok("/a?x=1") && !path_ok("/a%2e%2e/b") && !path_ok("/a\\b"));
    const char *sha = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
    CHECK(sha256_ok(sha) && !sha256_ok("0123") && !sha256_ok(nullptr));
    char upper[65];
    snprintf(upper, sizeof upper, "%s", sha);
    upper[3] = 'D';
    CHECK(!sha256_ok(upper));

    // Reading the offer, as Relay writes it.
    const char *offer = "{\"version\":\"0.2.0\",\"size\":1048576,\"sha256\":\"0123456789abcdef0123456789abcdef0123456789abcdef"
                        "0123456789abcdef\",\"path\":\"/api/panels/firmware/0.2.0.bin\",\"now\":true}";
    Order o = panel_read_update(offer, offer + strlen(offer), 0x1E0000);
    CHECK(o.present && o.now && o.size == 1048576 && strcmp(o.version, "0.2.0") == 0 &&
          strcmp(o.path, "/api/panels/firmware/0.2.0.bin") == 0);
    CHECK(!panel_read_update(offer, offer + strlen(offer), 1000).present);  // bigger than the slot
    const char *no_now = "{\"version\":\"0.2.0\",\"size\":2000,\"sha256\":\"0123456789abcdef0123456789abcdef0123456789abcdef"
                         "0123456789abcdef\",\"path\":\"/x\"}";
    o = panel_read_update(no_now, no_now + strlen(no_now), 0x1E0000);
    CHECK(o.present && !o.now);
    for (const char *badoffer : {
             "{\"version\":\"0.2.0\",\"size\":2000,\"sha256\":\"00\",\"path\":\"/x\"}",
             "{\"version\":\"x\",\"size\":2000,\"sha256\":\"0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef\",\"path\":\"/x\"}",
             "{\"version\":\"0.2.0\",\"size\":2000,\"sha256\":\"0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef\",\"path\":\"http://h/x\"}",
             "{\"version\":\"0.2.0\",\"size\":10,\"sha256\":\"0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef\",\"path\":\"/x\"}",
             "{\"version\":\"0.2.0\",\"sha256\":\"0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef\",\"path\":\"/x\"}"}) {
        CHECK(!panel_read_update(badoffer, badoffer + strlen(badoffer), 0x1E0000).present);
    }
    // In a check-in reply, and absent from one.
    char reply_json[512];
    snprintf(reply_json, sizeof reply_json, "{\"ok\":true,\"name\":\"Lobby\",\"interval_s\":30,\"update\":%s}", offer);
    panel_reply r = panel_parse_reply(reply_json, strlen(reply_json));
    CHECK(r.ok && r.update.present && strcmp(r.update.version, "0.2.0") == 0);
    const char *plain = "{\"ok\":true,\"name\":\"Lobby\",\"interval_s\":30}";
    r = panel_parse_reply(plain, strlen(plain));
    CHECK(r.ok && !r.update.present);  // the ask withdrawn
    // On the stream, with its type.
    char event_json[512];
    snprintf(event_json, sizeof event_json, "{\"type\":\"update_available\",%s", offer + 1);
    panel_event ev = panel_parse_event(event_json, strlen(event_json));
    CHECK(ev.kind == panel_message::update_available && ev.update.present && ev.update.now);

    // The decisions.
    CHECK(may_restart(true, true, false) && may_restart(true, false, true) && !may_restart(true, false, false) &&
          !may_restart(false, true, true));
    CHECK(!quiet_moment(kQuietSeconds - 1, kQuietSeconds) && quiet_moment(kQuietSeconds, kQuietSeconds));
    CHECK(!quiet_moment(kQuietSeconds, kQuietSeconds - 1));  // somebody is at the screen
    CHECK(panel_parse_reply("{\"ok\":true,\"busy\":true}", 23).busy);
    CHECK(!panel_parse_reply("{\"ok\":true}", 11).busy && !panel_parse_reply("{\"ok\":true,\"busy\":1}", 20).busy);
    CHECK(attempt_was_taken_back("0.2.0", "0.1.0", false));   // the attempt is on record and the old image runs
    CHECK(!attempt_was_taken_back("0.2.0", "0.2.0", false));  // confirmed: the record was not cleared
    CHECK(!attempt_was_taken_back("0.2.0", "0.2.0", true));   // on approval
    CHECK(!attempt_was_taken_back("", "0.1.0", false) && !attempt_was_taken_back(nullptr, "0.1.0", false));
    CHECK(retry_seconds(0) == 0 && retry_seconds(1) == 60 && retry_seconds(2) == 120 && retry_seconds(30) == 1800);

    // The words Relay keeps (`app/panels.py`, UPDATE_STATES and UPDATE_ERRORS).
    CHECK(strcmp(state_word(update_state::downloading), "downloading") == 0 && strcmp(state_word(update_state::ready), "ready") == 0 &&
          strcmp(state_word(update_state::restarting), "restarting") == 0 && strcmp(state_word(update_state::failed), "failed") == 0);
    CHECK(strcmp(error_word(update_error::signature), "signature") == 0 && strcmp(error_word(update_error::rollback), "rollback") == 0 &&
          strcmp(error_word(update_error::none), "") == 0);
    char body[160];
    CHECK(report_body(body, sizeof body, "downloading", "0.2.0", 40, "") > 0 &&
          strcmp(body, "{\"state\":\"downloading\",\"version\":\"0.2.0\",\"progress\":40}") == 0);
    CHECK(report_body(body, sizeof body, "failed", "0.2.0", 0, "signature") > 0 &&
          strcmp(body, "{\"state\":\"failed\",\"version\":\"0.2.0\",\"error\":\"signature\"}") == 0);
    CHECK(report_body(body, 10, "failed", "0.2.0", 0, "signature") == 0);

    // The two requests.
    char req[512];
    const char *id = "0123456789abcdef0123456789abcdef";
    size_t n = panel_update_report_request(req, sizeof req, "10.0.2.2", 8000, id, "{\"a\":1}", 7, "0.1.0");
    CHECK(n > 0 && strncmp(req, "POST /api/panels/0123456789abcdef0123456789abcdef/update HTTP/1.1\r\nHost: 10.0.2.2:8000\r\n", 83) == 0);
    CHECK(panel_update_report_request(req, sizeof req, "10.0.2.2", 8000, "../x", "{}", 2, "0.1.0") == 0);
    n = panel_image_request(req, sizeof req, "10.0.2.2", 8000, "/api/panels/firmware/0.2.0.bin", "0.1.0");
    CHECK(n > 0 && strncmp(req, "GET /api/panels/firmware/0.2.0.bin HTTP/1.1\r\nHost: 10.0.2.2:8000\r\n", 66) == 0);
    CHECK(panel_image_request(req, sizeof req, "10.0.2.2", 8000, "http://evil/x", "0.1.0") == 0);
}

// ---------------------------------------------------------------------------
// The Planning Center service (#82)
// ---------------------------------------------------------------------------

// A `service` message as app/modules/planning_center/servicefeed.py sends it.
const char *kService =
    "{\"type\":\"service\",\"service_type\":\"7\",\"followed\":true,\"name\":\"Sunday AM\","
    "\"plan\":{\"id\":\"700\",\"title\":\"Sunday Morning\",\"series_title\":\"Autumn\",\"dates\":\"November 8, 2026\"},"
    "\"items\":[{\"id\":\"1\",\"title\":\"Countdown\",\"type\":\"media\",\"length\":300,\"position\":\"pre\"},"
    "{\"id\":\"2\",\"title\":\"Worship\",\"type\":\"header\",\"length\":0,\"position\":\"during\"},"
    "{\"id\":\"3\",\"title\":\"Caf\\u00e9 Song \\u201cLive\\u201d\",\"type\":\"song\",\"length\":240,\"position\":\"during\","
    "\"key\":\"G\",\"arrangement\":\"Radio\",\"sequence\":[\"Verse 1\",\"Chorus 1\",\"Bridge\"],"
    "\"notes\":[{\"category\":\"Vocals\",\"content\":\"Ask Jos\\u00e9 to lead\"},{\"category\":\"\",\"content\":\"Slow end\"}]},"
    "{\"id\":\"4\",\"title\":\"Sermon\",\"type\":\"item\",\"length\":1500,\"position\":\"during\"},"
    "{\"id\":\"5\",\"title\":\"Odd\",\"type\":\"something\",\"length\":-3,\"position\":\"post\"}],"
    "\"notes\":true,\"current_item\":\"3\",\"next_item\":\"4\",\"item_started_at\":1799999940.0,\"item_length_s\":240,"
    "\"item_left_s\":20.0,\"service_started_at\":1799999400,\"service_over_s\":-45.5,"
    "\"live\":true,\"controller\":\"Dana Ort\\u00edz\",\"reachable\":true,\"updated_at\":1800000000.0,"
    "\"server_time\":1800000000.5}";

void check_service()
{
    // The panel's service mode, from a check-in reply or a `service_mode` event.
    {
        panel_service m;
        const char *both = "{\"mode\":\"both\",\"service_type\":\"7\",\"key\":\"0123456789abcdef0123456789abcdef\"}";
        CHECK(panel_service_parse(both, both + strlen(both), &m));
        CHECK(m.mode == service_mode::both && strcmp(m.type, "7") == 0 && strlen(m.key) == 32);
        CHECK(service_mode_shows(m.mode) && service_mode_controls(m.mode));
        const char *show = "{\"mode\":\"show\",\"service_type\":null,\"key\":\"0123456789abcdef0123456789abcdef\"}";
        CHECK(panel_service_parse(show, show + strlen(show), &m));
        CHECK(m.mode == service_mode::show && m.type[0] == '\0' && m.key[0] == '\0');  // no key without control
        const char *bad_type = "{\"mode\":\"control\",\"service_type\":\"x1\",\"key\":\"short\"}";
        CHECK(panel_service_parse(bad_type, bad_type + strlen(bad_type), &m));
        CHECK(m.type[0] == '\0' && m.key[0] == '\0');
        panel_service keep = m;
        const char *unknown = "{\"mode\":\"sideways\"}";
        CHECK(!panel_service_parse(unknown, unknown + strlen(unknown), &keep));
        CHECK(keep.mode == service_mode::control);

        const char *ev = "{\"type\":\"service_mode\",\"mode\":\"show\",\"service_type\":\"42\"}";
        const panel_event e = panel_parse_event(ev, strlen(ev));
        CHECK(e.kind == panel_message::service_mode && e.service.mode == service_mode::show &&
              strcmp(e.service.type, "42") == 0);
        const char *reply = "{\"ok\":true,\"name\":\"Lobby\",\"interval_s\":30,\"service\":{\"mode\":\"off\",\"service_type\":null}}";
        const panel_reply r = panel_parse_reply(reply, strlen(reply));
        CHECK(r.ok && r.has_service && r.service.mode == service_mode::off);
        const char *old_relay = "{\"ok\":true,\"name\":\"Lobby\",\"interval_s\":30}";
        CHECK(!panel_parse_reply(old_relay, strlen(old_relay)).has_service);
    }

    // The offers in `targets`, and the menu the mode allows.
    {
        std::string targets = kTargets;
        targets.insert(targets.size() - 1,
                       ",\"service\":[{\"service_type\":\"7\",\"label\":\"Sunday AM\"},"
                       "{\"service_type\":\"42\",\"label\":\"Mi\\u00e9rcoles\"},{\"service_type\":\"x\",\"label\":\"Bad\"}]");
        const service_offers offers = service_offers_parse(targets.c_str(), targets.size());
        CHECK(offers.count == 2 && strcmp(offers.items[1].type, "42") == 0);
        const feed_options base = parse_options(targets.c_str());
        CHECK(base.count == 3);  // the captions alone: Transcription, French, Spanish

        panel_service off;
        CHECK(feed_options_same(feed_options_with_service(base, offers, off), base));
        panel_service show;
        show.mode = service_mode::show;
        feed_options all = feed_options_with_service(base, offers, show);
        CHECK(all.count == 5 && all.items[3].pick.stream == kFeedService && strcmp(all.items[3].pick.lang, "7") == 0);
        CHECK(strcmp(all.items[3].label, "Service: Sunday AM") == 0);
        CHECK(strcmp(all.items[4].label, "Service: Miercoles") == 0);  // the menu's font is ASCII
        snprintf(show.type, sizeof show.type, "42");
        feed_options one = feed_options_with_service(base, offers, show);
        CHECK(one.count == 4 && strcmp(one.items[3].label, "Service") == 0 && strcmp(one.items[3].pick.lang, "42") == 0);
        CHECK(service_offers_parse(kTargets, strlen(kTargets)).count == 0);  // an older Relay offers none

        // A service pick is always shown, offered or not: the Service pane says when there is no service.
        const feed_pick svc = feed_pick_make(kFeedService, "42");
        CHECK(svc.stream == kFeedService && strcmp(svc.lang, "42") == 0);
        feed_resolved r = feed_resolve(svc, one, false);
        CHECK(feed_pick_same(r.pick, svc) && !r.fallback);
        r = feed_resolve(svc, base, false);
        CHECK(feed_pick_same(r.pick, svc) && !r.fallback);
        char note[64];
        CHECK(feed_fallback_note(svc, note, sizeof note) > 0);
        feed_options unknown;
        r = feed_resolve(svc, unknown, false);
        CHECK(feed_pick_same(r.pick, svc));  // tried before Relay has said what it offers
        CHECK(feed_pick_make(kFeedLast + 1, "1").stream == kFeedNone);
    }

    // The request.
    {
        char req[512];
        CHECK(caption_request(req, sizeof req, "relay.local", 8000, kFeedService, "678893", 99, "0.3.0") > 0);
        CHECK(strstr(req, "GET /stream?stream=service&type=678893 HTTP/1.1") != nullptr);  // no finals, no resume
        CHECK(caption_request(req, sizeof req, "relay.local", 8000, kFeedService, "7&x=1", 0, "0.3.0") == 0);
        CHECK(caption_request(req, sizeof req, "relay.local", 8000, kFeedService, "", 0, "0.3.0") == 0);
    }

    // The settings keep a saved service pick; an unknown feed is still none.
    {
        relay_settings_t st;
        settings_defaults_fill(&st, 0);
        st.feed_stream = kFeedService;
        st.feed2_stream = kFeedLast + 1;
        relay_settings_t out;
        CHECK(settings_decode(&st, sizeof st, &out, 0) == settings_blob::accepted);
        CHECK(out.feed_stream == kFeedService && out.feed2_stream == kFeedNone);
    }

    // The message.
    {
        static service_state s;
        CHECK(service_apply(&s, kService, strlen(kService), 1000) == service_change::state);
        CHECK(s.known && s.followed && strcmp(s.name, "Sunday AM") == 0);
        CHECK(s.has_plan && strcmp(s.plan_title, "Sunday Morning") == 0);
        CHECK(s.count == 5 && s.total == 5);
        CHECK(s.items[0].type == service_item_type::media && s.items[0].position == service_position::pre);
        CHECK(s.items[1].type == service_item_type::header);
        CHECK(s.items[4].type == service_item_type::item && s.items[4].length_s == 0 &&
              s.items[4].position == service_position::post);
        const service_item &song = s.items[2];
        CHECK(strcmp(song.title, "Caf\xC3\xA9 Song \"Live\"") == 0);  // accents kept for the caption font
        CHECK(strcmp(song.key, "G") == 0 && strcmp(song.sequence, "Verse 1, Chorus 1, Bridge") == 0);
        CHECK(strcmp(song.notes, "Vocals: Ask Jos\xC3\xA9 to lead\nSlow end") == 0);
        CHECK(s.current == 2 && s.next == 3 && s.timing && s.item_left_s == 20.0 && s.has_over);
        CHECK(s.live && s.reachable && s.notes_allowed && strcmp(s.controller, "Dana Ort\xC3\xADz") == 0);
        char words[96];
        service_song_words(song, words, sizeof words);
        CHECK(strcmp(words, "Key G - Verse 1, Chorus 1, Bridge") == 0);
        service_length_words(s.items[3], words, sizeof words);
        CHECK(strcmp(words, "25:00") == 0);
        service_length_words(s.items[1], words, sizeof words);
        CHECK(words[0] == '\0');  // a header has no length

        // The countdown, from when the message arrived.
        CHECK(service_item_left(s, 6000) == 15.0);
        service_item_left_words(s, 6000, words, sizeof words);
        CHECK(strcmp(words, "0:15 left") == 0);
        service_item_left_words(s, 95000, words, sizeof words);
        CHECK(strcmp(words, "1:14 over") == 0);
        // Over/under only grows once the item has run past its length.
        CHECK(service_over(s, 11000) == -45.5);
        CHECK(service_over(s, 21000) == -45.5);
        CHECK(service_over(s, 101000) == 34.5);
        service_over_words(s, 1000, words, sizeof words);
        CHECK(strcmp(words, "Service 0:45 ahead") == 0);
        service_over_words(s, 41000, words, sizeof words);
        CHECK(strcmp(words, "Service on time") == 0);
        service_over_words(s, 201000, words, sizeof words);
        CHECK(strcmp(words, "Service 2:14 behind") == 0);
        service_status st = service_footer(s, 201000);
        CHECK(st.tone == service_tone::good);
        char ascii[96];
        service_ascii(st.text, ascii, sizeof ascii);
        CHECK(strcmp(ascii, "Service 2:14 behind - Dana Ortiz is controlling") == 0);
        CHECK(service_focus(s) == 2);

        // A tick moves `updated_at` and leaves the countdown alone.
        const char *tick = "{\"type\":\"service_tick\",\"service_type\":\"7\",\"server_time\":1800000015.5,\"updated_at\":1800000014}";
        CHECK(service_apply(&s, tick, strlen(tick), 16000) == service_change::tick);
        CHECK(s.updated_at == 1800000014.0 && service_item_left(s, 16000) == 5.0);
        CHECK(s.changes == 1);

        // The footer, worst news first.
        std::string m = kService;
        auto with = [&](const char *from, const char *to) {
            std::string out = m;
            out.replace(out.find(from), strlen(from), to);
            return out;
        };
        std::string j = with("\"reachable\":true", "\"reachable\":false");
        service_apply(&s, j.c_str(), j.size(), 0);
        CHECK(strcmp(service_footer(s, 0).text, "Planning Center unreachable") == 0 &&
              service_footer(s, 0).tone == service_tone::bad);
        j = with("\"live\":true,\"controller\":\"Dana Ort\\u00edz\"", "\"live\":false,\"controller\":null");
        service_apply(&s, j.c_str(), j.size(), 0);
        CHECK(strcmp(service_footer(s, 0).text, "Not live") == 0 && s.controller[0] == '\0');
        j = with("\"followed\":true", "\"followed\":false");
        service_apply(&s, j.c_str(), j.size(), 0);
        CHECK(strcmp(service_footer(s, 0).text, "Relay does not follow this service") == 0);
        const char *unfollowed = "{\"type\":\"service\",\"service_type\":\"8\",\"followed\":false,\"server_time\":1}";
        CHECK(service_apply(&s, unfollowed, strlen(unfollowed), 0) == service_change::state);
        CHECK(!s.followed && s.count == 0 && s.current == -1 && service_focus(s) == -1);
        const char *noplan = "{\"type\":\"service\",\"followed\":true,\"plan\":null,\"items\":[],\"live\":false}";
        service_apply(&s, noplan, strlen(noplan), 0);
        CHECK(!s.has_plan && strcmp(service_footer(s, 0).text, "No service planned today") == 0);
        CHECK(service_apply(&s, "{\"type\":\"targets\"}", 18, 0) == service_change::ignored);
        CHECK(service_apply(&s, "nope", 4, 0) == service_change::malformed);
        static service_state fresh;
        CHECK(service_apply(&fresh, tick, strlen(tick), 0) == service_change::ignored);  // a tick before any state
        CHECK(strcmp(service_footer(fresh, 0).text, "Waiting for Relay") == 0);

        // A long plan keeps the first kServiceItemsMax and says how many there were; a current item naming none of
        // them leaves it so.
        std::string big = "{\"type\":\"service\",\"followed\":true,\"items\":[";
        for (int i = 0; i < kServiceItemsMax + 5; ++i) {
            big += (i ? "," : "") + std::string("{\"id\":\"") + std::to_string(i) + "\",\"title\":\"Item\"}";
        }
        big += "],\"current_item\":\"" + std::to_string(kServiceItemsMax + 2) + "\"}";
        service_apply(&s, big.c_str(), big.size(), 0);
        CHECK(s.count == kServiceItemsMax && s.total == kServiceItemsMax + 5 && s.current >= 0);
        CHECK(strcmp(s.items[s.current].id, std::to_string(kServiceItemsMax + 2).c_str()) == 0);

        // Item 55 of 60 is live: the list is the last 48, and current and next are both in it.
        std::string plan = "{\"type\":\"service\",\"followed\":true,\"items\":[";
        for (int i = 0; i < 60; ++i) {
            plan += (i ? "," : "") + std::string("{\"id\":\"") + std::to_string(i) + "\",\"title\":\"Item\"}";
        }
        plan += "],\"current_item\":\"55\",\"next_item\":\"56\"}";
        service_apply(&s, plan.c_str(), plan.size(), 0);
        CHECK(s.count == kServiceItemsMax && s.total == 60 && strcmp(s.items[0].id, "12") == 0);
        CHECK(s.current >= 0 && s.next == s.current + 1 && strcmp(s.items[s.current].id, "55") == 0);
    }

    // Clocks and the ASCII the Montserrat text needs.
    {
        char c[16];
        service_clock(3725.9, c, sizeof c);
        CHECK(strcmp(c, "1:02:05") == 0);
        service_clock(-61, c, sizeof c);
        CHECK(strcmp(c, "1:01") == 0);
        char a[64];
        service_ascii("\xC3\x89" "glise \xC5\x81\xC3\xB3" "d\xC5\xBA \xE2\x80\x94 \xE6\x97\xA5", a, sizeof a);
        CHECK(strcmp(a, "Eglise Lodz - ?") == 0);
    }
}

// The LIVE buttons (#83).
void check_service_control()
{
    const char *id = "0123456789abcdef0123456789abcdef";
    const char *key = "fedcba9876543210fedcba9876543210";
    char req[512];
    const size_t n = service_action_request(req, sizeof req, "relay.local", 8000, id, service_action::take_control,
                                            key, "7", "0.3.0");
    CHECK(n > 0);
    CHECK(strstr(req, "POST /api/panels/0123456789abcdef0123456789abcdef/service/take_control HTTP/1.1\r\n") == req);
    const char *body = strstr(req, "\r\n\r\n");
    CHECK(body != nullptr && strcmp(body + 4, "{\"key\":\"fedcba9876543210fedcba9876543210\",\"type\":\"7\"}") == 0);
    CHECK(strstr(req, "Content-Length: 53\r\n") != nullptr);
    CHECK(service_action_request(req, sizeof req, "h", 80, id, service_action::next, "short", "7", "0") == 0);
    CHECK(service_action_request(req, sizeof req, "h", 80, id, service_action::next, key, "7&x", "0") == 0);
    CHECK(service_action_request(req, sizeof req, "h", 80, "NOTANID", service_action::next, key, "7", "0") == 0);
    CHECK(service_action_request(req, 40, "h", 80, id, service_action::next, key, "7", "0") == 0);
    CHECK(strcmp(service_action_path(service_action::previous), "previous") == 0);
    CHECK(strcmp(service_action_path(service_action::release), "release") == 0);

    auto result = [](int status, const char *b) { return service_result_from(status, b, strlen(b)); };
    CHECK(result(200, "{\"ok\":true,\"service\":{}}") == service_result::done);
    CHECK(result(0, "") == service_result::no_relay);
    CHECK(result(403, "{\"ok\":false,\"error\":\"bad_key\"}") == service_result::not_allowed);
    CHECK(result(403, "{\"ok\":false,\"error\":\"not_allowed\"}") == service_result::not_allowed);
    CHECK(result(429, "{\"ok\":false,\"error\":\"too_fast\"}") == service_result::too_fast);
    CHECK(result(409, "{\"ok\":false,\"error\":\"not_controlling\"}") == service_result::not_controlling);
    CHECK(result(409, "{\"ok\":false,\"error\":\"no_plan\"}") == service_result::no_service);
    CHECK(result(502, "{\"ok\":false,\"error\":\"unreachable\"}") == service_result::unreachable);
    CHECK(result(502, "{\"ok\":false,\"error\":\"refused\"}") == service_result::refused);
    CHECK(result(404, "{\"detail\":\"unknown panel\"}") == service_result::not_allowed);
    CHECK(strcmp(service_result_words(service_result::not_allowed), "Not allowed") == 0);
    CHECK(strcmp(service_result_words(service_result::unreachable), "Planning Center unreachable") == 0);
    CHECK(service_result_words(service_result::done)[0] == '\0');

    static service_state s;
    service_apply(&s, kService, strlen(kService), 0);
    CHECK(!s.relay_controls);
    char q[96];
    CHECK(service_take_question(s, q, sizeof q) > 0 && strcmp(q, "Take control from Dana Ortiz?") == 0);
    std::string mine = kService;
    mine.replace(mine.find("\"live\":true"), 11, "\"live\":true,\"relay_controls\":true");
    service_apply(&s, mine.c_str(), mine.size(), 0);
    CHECK(s.relay_controls && service_take_question(s, q, sizeof q) == 0);

    // Next and Previous shown at once, ahead of Relay's answer: headers stepped over, nothing past the ends.
    static service_state v;
    v = s;
    CHECK(v.current == 2 && v.timing);
    CHECK(service_preview_step(v, true) && v.current == 3 && v.next == 4 && !v.timing);
    CHECK(service_preview_step(v, true) && v.current == 4 && v.next == -1);
    CHECK(!service_preview_step(v, true) && v.current == 4);
    CHECK(service_preview_step(v, false) && v.current == 3);
    CHECK(service_preview_step(v, false) && v.current == 2);
    CHECK(service_preview_step(v, false) && v.current == 0 && v.next == 2);   // over the "Worship" header
    CHECK(!service_preview_step(v, false) && v.current == 0);
    v = s;
    v.relay_controls = false;
    CHECK(!service_preview_step(v, true) && v.current == 2);   // without control Planning Center refuses it
    const char *nobody = "{\"type\":\"service\",\"followed\":true,\"live\":false,\"controller\":null}";
    service_apply(&s, nobody, strlen(nobody), 0);
    CHECK(service_take_question(s, q, sizeof q) == 0);   // nobody to take it from: pressed at once
}

// ProPresenter's lyrics and timers on the panel (#138): `pp_format.h`, and the places it meets the feed menu, the request,
// the settings and the panel link.
void check_propresenter()
{
    // ---- what Relay offers ----
    {
        const char *both = R"({"type":"targets","live":[],"propresenter":{"lyrics":true,"timers":true},"running":true})";
        pp_offers o = pp_offers_parse(both, strlen(both));
        CHECK(o.lyrics && o.timers);
        const char *one = R"({"propresenter":{"lyrics":false,"timers":true}})";
        o = pp_offers_parse(one, strlen(one));
        CHECK(!o.lyrics && o.timers);
        const char *old = R"({"type":"targets","live":[],"service":[]})";   // an older Relay
        o = pp_offers_parse(old, strlen(old));
        CHECK(!o.lyrics && !o.timers);
        const char *odd = R"({"propresenter":{"lyrics":"yes","timers":1}})";
        o = pp_offers_parse(odd, strlen(odd));
        CHECK(!o.lyrics && !o.timers);

        feed_options base;
        base.known = true;
        base.count = 1;
        base.items[0].pick = feed_pick_make(kFeedTranscription, "");
        settings_set_text(base.items[0].label, sizeof base.items[0].label, "Transcription");
        pp_offers on;
        on.lyrics = on.timers = true;
        const feed_options with = feed_options_with_alert(feed_options_with_propresenter(base, on));
        CHECK(with.count == 4 && with.items[1].pick.stream == kFeedLyrics && strcmp(with.items[1].label, "Lyrics") == 0 &&
              with.items[2].pick.stream == kFeedTimers && strcmp(with.items[2].label, "Timers") == 0 &&
              with.items[3].pick.stream == kFeedAlert);
        CHECK(feed_options_with_propresenter(base, pp_offers()).count == 1);
        // A pick is held whether or not it is on offer: the pane says what is wrong, it does not fall back.
        const feed_pick lyr = feed_pick_make(kFeedLyrics, "ignored");
        CHECK(lyr.stream == kFeedLyrics && lyr.lang[0] == '\0');
        const feed_resolved r = feed_resolve(lyr, base, true);
        CHECK(r.pick.stream == kFeedLyrics && !r.fallback);
        CHECK(feed_resolve(feed_pick_make(kFeedTimers, ""), base, false).pick.stream == kFeedTimers);
        CHECK(feed_pick_make(kFeedLast + 1, "").stream == kFeedNone);
    }

    // ---- the requests ----
    {
        char req[400];
        CHECK(caption_request(req, sizeof req, "relay.local", 8000, kFeedLyrics, "", 99, "0.6.0") > 0);
        CHECK(strstr(req, "GET /stream?stream=lyrics&for=panel HTTP/1.1\r\n") == req && strstr(req, "last_id") == nullptr &&
              strstr(req, "finals") == nullptr);
        const char *id = "0123456789abcdef0123456789abcdef";
        CHECK(caption_request(req, sizeof req, "relay.local", 8000, kFeedTimers, id, 99, "0.6.0") > 0);
        CHECK(strstr(req, "GET /stream?stream=pptimers&for=panel&panel=0123456789abcdef0123456789abcdef HTTP/1.1\r\n") == req &&
              strstr(req, "last_id") == nullptr);
        // An id that is not 32 lower-case hex is left out, never sent.
        CHECK(caption_request(req, sizeof req, "relay.local", 8000, kFeedTimers, "NOT-AN-ID", 0, "0.6.0") > 0 &&
              strstr(req, "panel=") == nullptr && strstr(req, "stream=pptimers&for=panel HTTP") != nullptr);
        CHECK(caption_request(req, sizeof req, "relay.local", 8000, kFeedTimers, "", 0, "0.6.0") > 0 &&
              strstr(req, "panel=") == nullptr);
        CHECK(caption_request(req, sizeof req, "relay.local", 8000, kFeedLast + 1, "", 0, "0.6.0") == 0);
        char title[48];
        caption_feed_title(kFeedLyrics, "", title, sizeof title);
        CHECK(strcmp(title, "Lyrics") == 0);
        caption_feed_title(kFeedTimers, "", title, sizeof title);
        CHECK(strcmp(title, "Timers") == 0);
    }

    // ---- the saved choice and the operator's, through the panel link ----
    {
        relay_settings_t st = example_settings();
        st.feed_stream = kFeedLyrics;
        st.feed2_stream = kFeedTimers;
        relay_settings_t out = {};
        CHECK(settings_decode(&st, sizeof st, &out, 180) == settings_blob::accepted);
        CHECK(out.feed_stream == kFeedLyrics && out.feed2_stream == kFeedTimers);
        st.feed2_stream = kFeedLast + 1;
        CHECK(settings_decode(&st, sizeof st, &out, 180) == settings_blob::accepted &&
              out.feed2_stream == kFeedNone);

        const char *set = R"({"type":"set_feed","rev":4,"feeds":[{"stream":"lyrics"},{"stream":"timers"}]})";
        panel_event ev = panel_parse_event(set, strlen(set));
        CHECK(ev.kind == panel_message::set_feed && ev.feed.count == 2 && ev.feed.feeds[0].stream == kFeedLyrics &&
              ev.feed.feeds[1].stream == kFeedTimers);
        const char *bad = R"({"type":"set_feed","rev":4,"feeds":[{"stream":"lyrics"},{"stream":"sparkles"}]})";
        CHECK(panel_parse_event(bad, strlen(bad)).kind != panel_message::set_feed);
    }

    // ---- lyrics: parse ----
    {
        const char *msg =
            R"({"type":"lyrics","enabled":true,"live":true,"song":true,"title":"Great Is Thy Faithfulness","part":"Verse 1",)"
            R"("index":3,"text":"Great is Thy faithfulness\nO God my Father","next":"Morning by morning","rev":12,"server_time":1760000000.0})";
        lyrics_state s;
        CHECK(lyrics_apply(&s, msg, strlen(msg)) == lyrics_change::state);
        CHECK(s.known && s.enabled && s.live && s.changes == 1);
        CHECK(strcmp(s.title, "Great Is Thy Faithfulness") == 0 && strcmp(s.part, "Verse 1") == 0);
        CHECK(strcmp(s.text, "Great is Thy faithfulness\nO God my Father") == 0 && strcmp(s.next, "Morning by morning") == 0);

        // **A still screen is not redrawn**: the same slide again, with a new `rev` and a new `server_time`, says nothing new.
        const char *again =
            R"({"type":"lyrics","enabled":true,"live":true,"song":true,"title":"Great Is Thy Faithfulness","part":"Verse 1",)"
            R"("index":3,"text":"Great is Thy faithfulness\nO God my Father","next":"Morning by morning","rev":99,"server_time":1760000015.0})";
        CHECK(lyrics_apply(&s, again, strlen(again)) == lyrics_change::same && s.changes == 1);
        // A different slide is a change.
        const char *moved =
            R"({"type":"lyrics","enabled":true,"live":true,"title":"Great Is Thy Faithfulness","part":"Chorus","index":4,)"
            R"("text":"Morning by morning","next":"","rev":100,"server_time":1.0})";
        CHECK(lyrics_apply(&s, moved, strlen(moved)) == lyrics_change::state && s.changes == 2 && strcmp(s.part, "Chorus") == 0 &&
              s.next[0] == '\0');
        // Folding: accents are kept, typography is made plain, a long dash is a hyphen, blank lines go, CRLF is a line end.
        const char *acc =
            R"({"type":"lyrics","enabled":true,"live":true,"title":"Señor","part":"","text":"Santo — Santo\r\n\r\n  Digno eres  ","next":"a\nb"})";
        CHECK(lyrics_apply(&s, acc, strlen(acc)) == lyrics_change::state);
        CHECK(strcmp(s.title, "Se\xC3\xB1or") == 0 && strcmp(s.text, "Santo - Santo\nDigno eres") == 0 && strcmp(s.next, "a b") == 0);
        CHECK(!pp_ascii_only(s.title) && pp_ascii_only(s.text));
        // Off, or not live: the text is gone, never kept.
        const char *off = R"({"type":"lyrics","enabled":false,"live":false,"server_time":1.0})";
        CHECK(lyrics_apply(&s, off, strlen(off)) == lyrics_change::state && !s.enabled && !s.live && s.text[0] == '\0' &&
              s.title[0] == '\0');
        const char *dark = R"({"type":"lyrics","enabled":true,"live":false,"title":"Stale","text":"Stale words","rev":1})";
        CHECK(lyrics_apply(&s, dark, strlen(dark)) == lyrics_change::state && s.enabled && !s.live && s.text[0] == '\0');
        // Not for this feed, or not JSON, leaves it as it was.
        const char *other = R"({"type":"targets","live":[]})";
        CHECK(lyrics_apply(&s, other, strlen(other)) == lyrics_change::ignored);
        CHECK(lyrics_apply(&s, "nope", 4) == lyrics_change::malformed);
        const char *nobool = R"({"type":"lyrics","enabled":"yes"})";
        CHECK(lyrics_apply(&s, nobool, strlen(nobool)) == lyrics_change::malformed);
        // A slide longer than the state holds is cut with "..." and does not run past it.
        std::string big = R"({"type":"lyrics","enabled":true,"live":true,"text":")";
        for (int i = 0; i < 150; ++i) {
            big += "word" + std::to_string(i % 10) + "\\n";
        }
        big += R"("})";
        CHECK(lyrics_apply(&s, big.c_str(), big.size()) == lyrics_change::state && strlen(s.text) < kLyricsTextBytes);
        char folded[24];
        lyrics_fold_lines("first line\nsecond line\nthird", 28, folded, sizeof folded);
        CHECK(strlen(folded) < sizeof folded && strstr(folded, "...") != nullptr && strncmp(folded, "first line", 10) == 0);
    }

    // ---- lyrics: what the pane says ----
    {
        lyrics_state s;
        CHECK(strcmp(lyrics_idle_text(s, false, false), "Connecting to Relay") == 0);
        CHECK(strstr(lyrics_idle_text(s, true, false), "not offering lyrics") != nullptr);
        CHECK(strcmp(lyrics_idle_text(s, false, true), "Relay is not running") == 0);
        s.known = true;
        CHECK(strstr(lyrics_idle_text(s, false, false), "switched off") != nullptr);
        s.enabled = true;
        CHECK(strcmp(lyrics_idle_text(s, false, false), "No song on screen") == 0);
        s.live = true;
        CHECK(strcmp(lyrics_idle_text(s, false, false), "") == 0);   // a blank slide: nothing
        snprintf(s.text, sizeof s.text, "words");
        CHECK(lyrics_idle_text(s, false, false) == nullptr);
        // Whatever the text says, a pane that is not live never shows it.
        s.live = false;
        CHECK(lyrics_idle_text(s, false, false) != nullptr);

        // Which size: a short line takes the biggest, a verse a smaller one, accents the caption font.
        const int px[kLyricsTiers] = {48, 26, 23};
        CHECK(lyrics_pick_tier("Amazing grace", true, px, 760, 300) == 0);
        CHECK(lyrics_pick_tier("Amazing grace how sweet the sound\nthat saved a wretch like me\nI once was lost but now am found",
                               true, px, 760, 300) > 0);
        CHECK(lyrics_pick_tier("Se\xC3\xB1" "or", false, px, 760, 300) == 2);
        std::string wall(2000, 'a');
        CHECK(lyrics_pick_tier(wall.c_str(), true, px, 760, 300) == kLyricsTiers - 1);   // nothing fits: the smallest
        CHECK(pp_wrapped_rows("a\n\nb", 20, 400) == 3);
    }

    // ---- timers: parse ----
    {
        const char *msg =
            R"({"type":"pptimers","enabled":true,"live":true,"amber_s":120,"red_s":30,"timers":[)"
            R"({"id":"195531B6-629A-5F0B-A1E9-0EE260CC7C2D","name":"Segment Countdown","state":"running","dir":"down","value":298.4,"level":"ok"},)"
            R"({"id":"B26F3BCD-1AFD-59B2-9F8E-7C433AECE1F6","name":"Game Timer","state":"stopped","dir":"up","value":-3.5,"level":"ok"},)"
            R"({"id":"x","name":"No value","state":"running","dir":"down"}],"rev":7,"server_time":1760000000.0})";
        timers_state s;
        CHECK(timers_apply(&s, msg, strlen(msg), 1000) == timers_change::state);
        CHECK(s.known && s.enabled && s.live && s.count == 2 && s.amber_s == 120 && s.red_s == 30 && s.at_ms == 1000 && s.changes == 1);
        CHECK(strcmp(s.timers[0].name, "Segment Countdown") == 0 && s.timers[0].state == pp_timer_state::running &&
              s.timers[0].down && s.timers[0].value_ds == 2984);
        CHECK(!s.timers[1].down && s.timers[1].state == pp_timer_state::stopped && s.timers[1].value_ds == -35);

        // A heartbeat re-anchors the count and changes nothing the pane is made of: no new rows.
        const char *beat =
            R"({"type":"pptimers","enabled":true,"live":true,"amber_s":120,"red_s":30,"timers":[)"
            R"({"id":"195531B6-629A-5F0B-A1E9-0EE260CC7C2D","name":"Segment Countdown","state":"running","dir":"down","value":283.4},)"
            R"({"id":"B26F3BCD-1AFD-59B2-9F8E-7C433AECE1F6","name":"Game Timer","state":"stopped","dir":"up","value":-3.5}],"rev":9})";
        CHECK(timers_apply(&s, beat, strlen(beat), 16000) == timers_change::same && s.changes == 1 && s.at_ms == 16000 &&
              s.timers[0].value_ds == 2834);
        // A stopped timer's value changing is a change; so is a state, a name, the thresholds.
        const char *reset =
            R"({"type":"pptimers","enabled":true,"live":true,"amber_s":120,"red_s":30,"timers":[)"
            R"({"id":"195531B6-629A-5F0B-A1E9-0EE260CC7C2D","name":"Segment Countdown","state":"running","dir":"down","value":283.4},)"
            R"({"id":"B26F3BCD-1AFD-59B2-9F8E-7C433AECE1F6","name":"Game Timer","state":"stopped","dir":"up","value":0.0}]})";
        CHECK(timers_apply(&s, reset, strlen(reset), 17000) == timers_change::state && s.changes == 2);
        const char *stopped =
            R"({"type":"pptimers","enabled":true,"live":true,"amber_s":120,"red_s":30,"timers":[)"
            R"({"id":"195531B6-629A-5F0B-A1E9-0EE260CC7C2D","name":"Segment Countdown","state":"stopped","dir":"down","value":283.4},)"
            R"({"id":"B26F3BCD-1AFD-59B2-9F8E-7C433AECE1F6","name":"Game Timer","state":"stopped","dir":"up","value":0.0}]})";
        CHECK(timers_apply(&s, stopped, strlen(stopped), 18000) == timers_change::state && s.changes == 3);
        const char *thresholds =
            R"({"type":"pptimers","enabled":true,"live":true,"amber_s":90,"red_s":600,"timers":[)"
            R"({"id":"195531B6-629A-5F0B-A1E9-0EE260CC7C2D","name":"Segment Countdown","state":"stopped","dir":"down","value":283.4},)"
            R"({"id":"B26F3BCD-1AFD-59B2-9F8E-7C433AECE1F6","name":"Game Timer","state":"stopped","dir":"up","value":0.0}]})";
        CHECK(timers_apply(&s, thresholds, strlen(thresholds), 19000) == timers_change::state && s.amber_s == 90 &&
              s.red_s == 90);   // red is held to amber
        // Not live: no rows. Not for this feed, or not JSON: as it was.
        const char *down = R"({"type":"pptimers","enabled":true,"live":false,"timers":[],"server_time":1.0})";
        CHECK(timers_apply(&s, down, strlen(down), 20000) == timers_change::state && s.count == 0 && s.enabled && !s.live);
        const char *other = R"({"type":"lyrics","enabled":true})";
        CHECK(timers_apply(&s, other, strlen(other), 0) == timers_change::ignored);
        CHECK(timers_apply(&s, "nope", 4, 0) == timers_change::malformed);
        // At most four rows, however many Relay sends.
        std::string many = R"({"type":"pptimers","enabled":true,"live":true,"timers":[)";
        for (int i = 0; i < 6; ++i) {
            many += std::string(i > 0 ? "," : "") + R"({"id":"t)" + std::to_string(i) + R"(","name":"T","state":"stopped","dir":"down","value":60.0})";
        }
        many += "]}";
        CHECK(timers_apply(&s, many.c_str(), many.size(), 0) == timers_change::state && s.count == kPpTimersMax);
    }

    // ---- timers: counting ----
    {
        pp_timer down;
        down.state = pp_timer_state::running;
        down.value_ds = 1250;   // 125.0 s
        CHECK(pp_timer_seconds(down, 1000, 1000) == 125);
        CHECK(pp_timer_seconds(down, 1000, 1500) == 124);    // 124.5, shown as 124: never more time than there is
        CHECK(pp_timer_seconds(down, 1000, 2000) == 124);
        CHECK(pp_timer_seconds(down, 1000, 126000) == 0 || pp_timer_seconds(down, 1000, 126000) == -1);
        CHECK(pp_timer_seconds(down, 1000, 11000) == 115);   // ten seconds on
        // Past zero it goes on counting, into the overrun, toward zero (-0.5 is 0, never "-0:00").
        CHECK(pp_timer_seconds(down, 1000, 126500) == 0 && pp_timer_seconds(down, 1000, 128000) == -2);
        pp_timer up;
        up.state = pp_timer_state::running;
        up.down = false;
        up.value_ds = 600;
        CHECK(pp_timer_seconds(up, 0, 2500) == 62);
        pp_timer still = down;
        still.state = pp_timer_state::stopped;
        CHECK(pp_timer_seconds(still, 0, 90000) == 125);
        pp_timer over = down;
        over.state = pp_timer_state::overrunning;
        over.value_ds = -20;
        CHECK(pp_timer_seconds(over, 0, 3000) == -5);
        // A clock that has gone backwards counts nothing.
        CHECK(pp_timer_seconds(down, 5000, 1000) == 125);
        // Across the 32-bit millisecond clock's wrap.
        CHECK(pp_timer_seconds(down, 0xFFFFFC18u, 1000) == 123);   // 2 s later: 1000 - (-1000)

        char t[16];
        pp_timer_format(300, t, sizeof t);
        CHECK(strcmp(t, "5:00") == 0);
        pp_timer_format(754, t, sizeof t);
        CHECK(strcmp(t, "12:34") == 0);
        pp_timer_format(3723, t, sizeof t);
        CHECK(strcmp(t, "1:02:03") == 0);
        pp_timer_format(0, t, sizeof t);
        CHECK(strcmp(t, "0:00") == 0);
        pp_timer_format(-5, t, sizeof t);
        CHECK(strcmp(t, "-0:05") == 0);
        pp_timer_format(-3725, t, sizeof t);
        CHECK(strcmp(t, "-1:02:05") == 0);
        pp_timer_format(99 * 3600, t, sizeof t);
        CHECK(strcmp(t, "9:59:59") == 0);
        pp_timer_format(-99 * 3600, t, sizeof t);
        CHECK(strcmp(t, "-9:59:59") == 0 && strlen(t) <= 8);
        CHECK(pp_timer_format(12345, t, 4) == 3 && strlen(t) == 3);   // never past its buffer
        CHECK(pp_timer_format(5, t, 0) == 0);
    }

    // ---- timers: the colour ----
    {
        pp_timer t;
        t.state = pp_timer_state::running;
        CHECK(pp_timer_level(t, 300, 120, 30) == pp_level::ok);
        CHECK(pp_timer_level(t, 121, 120, 30) == pp_level::ok);
        CHECK(pp_timer_level(t, 120, 120, 30) == pp_level::amber);   // inclusive
        CHECK(pp_timer_level(t, 31, 120, 30) == pp_level::amber);
        CHECK(pp_timer_level(t, 30, 120, 30) == pp_level::red);
        CHECK(pp_timer_level(t, 0, 120, 30) == pp_level::red);
        CHECK(pp_timer_level(t, -1, 120, 30) == pp_level::over);
        t.state = pp_timer_state::overrunning;
        CHECK(pp_timer_level(t, 0, 120, 30) == pp_level::over);
        t.state = pp_timer_state::complete;
        CHECK(pp_timer_level(t, 500, 120, 30) == pp_level::red);
        pp_timer elapsed;
        elapsed.down = false;
        elapsed.state = pp_timer_state::running;
        CHECK(pp_timer_level(elapsed, 5, 120, 30) == pp_level::ok && pp_timer_level(elapsed, -5, 120, 30) == pp_level::ok);
        CHECK(pp_level_hex(pp_level::amber, true, false) == 0xF5B342 && pp_level_hex(pp_level::red, true, false) == 0xF0524F &&
              pp_level_hex(pp_level::over, false, false) == 0xF0524F);
        CHECK(pp_level_hex(pp_level::ok, true, false) == 0xFFFFFF && pp_level_hex(pp_level::ok, false, false) == 0x9A9A9A);
        CHECK(pp_level_hex(pp_level::red, true, true) == 0x6A6A6A);   // not heard from: grey whatever it was
        CHECK(strcmp(pp_timer_state_words(pp_timer_state::running, true), "Running") == 0 &&
              strcmp(pp_timer_state_words(pp_timer_state::running, false), "Counting up") == 0 &&
              strcmp(pp_timer_state_words(pp_timer_state::overrunning, true), "Overrunning") == 0 &&
              strcmp(pp_timer_state_words(pp_timer_state::stopped, true), "Stopped") == 0);
        CHECK(!pp_timers_stale(1000, 1000 + 15000) && !pp_timers_stale(1000, 1000 + 40000) && pp_timers_stale(1000, 1000 + 40001));
        CHECK(!pp_timers_stale(0xFFFFFF00u, 100));   // across the wrap
    }

    // ---- timers: what the pane says, the sizes, the cells ----
    {
        timers_state s;
        CHECK(strcmp(timers_idle_text(s, false, false), "Connecting to Relay") == 0);
        CHECK(strstr(timers_idle_text(s, true, false), "not offering timers") != nullptr);
        s.known = true;
        CHECK(strstr(timers_idle_text(s, false, false), "not set up") != nullptr);
        s.enabled = true;
        CHECK(strstr(timers_idle_text(s, false, false), "not answering") != nullptr);
        s.live = true;
        CHECK(strcmp(timers_idle_text(s, false, false), "No timers to show") == 0);
        s.count = 1;
        CHECK(timers_idle_text(s, false, false) == nullptr);

        // One or two timers on the 7-inch glass are as big as it goes; in half the width, or with four rows, the middle size;
        // more rows than that, the least.
        CHECK(pp_digit_pick(1, "-00:00", 760, 400, 30) == 0);
        CHECK(pp_digit_pick(1, "-00:00", 360, 400, 30) == 1);
        CHECK(pp_digit_pick(2, "-00:00", 760, 400, 30) == 0);
        CHECK(pp_digit_pick(4, "-00:00", 760, 400, 30) == 1);
        CHECK(pp_digit_pick(5, "-00:00", 760, 400, 30) == 2);
        CHECK(pp_digit_pick(1, "-00:00", 100, 400, 30) == kPpDigitFonts - 1);   // nothing fits: the least
        CHECK(pp_digit_pick(0, "-00:00", 760, 400, 30) == 0);
        // An hour or more is wider.
        s.count = 1;
        s.timers[0].value_ds = 40000;
        CHECK(strcmp(pp_timers_sample(s), "-0:00:00") == 0);
        s.timers[0].value_ds = 3000;
        CHECK(strcmp(pp_timers_sample(s), "-00:00") == 0);
        for (int i = 0; i < kPpDigitFonts; ++i) {
            CHECK(kPpDigitFont[i].line > 0 && kPpDigitFont[i].digit_w > kPpDigitFont[i].colon_w);
        }
        // The cells: fixed width per kind of glyph, centred, so a ticking digit never moves its neighbours.
        int x[8], cw[8];
        const pp_digit_font &f = kPpDigitFont[1];
        CHECK(pp_timer_cells("12:34", f, 400, x, cw, 8) == 5);
        CHECK(cw[0] == f.digit_w && cw[2] == f.colon_w && x[1] == x[0] + f.digit_w && x[3] == x[2] + f.colon_w);
        const int width = pp_timer_width("12:34", f);
        CHECK(width == 4 * f.digit_w + f.colon_w && x[0] == (400 - width) / 2);
        int x2[8], cw2[8];
        pp_timer_cells("11:11", f, 400, x2, cw2, 8);
        CHECK(x2[0] == x[0] && x2[4] == x[4]);   // "1" takes the same cell as "2"
        CHECK(pp_timer_cells("-1:02:03", f, 100, x, cw, 4) == 4 && x[0] == 0);   // too wide: starts at the edge; capped
    }
}

void check_status()
{
    // ---- the feed kind ----
    CHECK(kFeedStatus == 7);
    CHECK(feed_pick_make(kFeedStatus, "x").stream == kFeedStatus && feed_pick_make(kFeedStatus, "x").lang[0] == '\0');
    {
        relay_settings_t st = example_settings();
        st.feed_stream = kFeedStatus;
        st.feed2_stream = kFeedStatus;
        relay_settings_t out = {};
        CHECK(settings_decode(&st, sizeof st, &out, 180) == settings_blob::accepted);
        CHECK(out.feed_stream == kFeedStatus && out.feed2_stream == kFeedStatus);
    }
    {
        char req[400];
        CHECK(caption_request(req, sizeof req, "relay.local", 8000, kFeedStatus, "", 99, "0.7.0") > 0);
#if defined(RELAY_NATIVE_BOARD_GUITION_JC8012P4A1C)
        CHECK(strstr(req, "GET /stream?stream=status&desk=1 HTTP/1.1") != nullptr);   // nothing to resume, no finals
#else
        CHECK(strstr(req, "GET /stream?stream=status HTTP/1.1") != nullptr);   // nothing to resume, no finals
#endif
        char title[48];
        caption_feed_title(kFeedStatus, "", title, sizeof title);
        CHECK(strcmp(title, "Status") == 0);
    }
    // Offered only when Relay says so: an older Relay has no status feed.
    {
        const char *with = R"({"type":"targets","live":[],"status":true,"running":true})";
        const char *old = R"({"type":"targets","live":[],"running":true})";
        const char *odd = R"({"status":"yes"})";
        CHECK(status_offered_parse(with, strlen(with)));
        CHECK(!status_offered_parse(old, strlen(old)));
        CHECK(!status_offered_parse(odd, strlen(odd)));
        static feed_options o;
        o = feed_options();
        feed_options_add_status(&o, false);
        CHECK(o.count == 0);
        feed_options_add_status(&o, true);
        CHECK(o.count == 1 && o.items[0].pick.stream == kFeedStatus && strcmp(o.items[0].label, "Status") == 0);
        static feed_options base;
        base = feed_options();
        CHECK(feed_resolve(feed_pick_make(kFeedStatus, ""), base, false).pick.stream == kFeedStatus);
    }
    // Relay sets it, and the panel reports it.
    {
        const char *set = R"({"type":"set_feed","rev":4,"feeds":[{"stream":"status"},{"stream":"transcription"}]})";
        panel_event ev = panel_parse_event(set, strlen(set));
        CHECK(ev.kind == panel_message::set_feed && ev.feed.count == 2 && ev.feed.feeds[0].stream == kFeedStatus);
    }

    // ---- reading a message ----
    {
        static status_state s;
        s = status_state();
        const char *m1 =
            R"({"type":"status","running":true,"started_at":1000.5,"input":{"state":"ok","dbfs":-18},)"
            R"("languages":["Spanish","Français"],"viewers":37,"on_air":true,)"
            R"("streams":[{"source":"obs","label":"OBS Studio","on_air":true,"health":"ok","live_since":2000.0,"viewers":null},)"
            R"({"source":"youtube","label":"YouTube","on_air":false,"health":"warn","live_since":null,"viewers":142}],)"
            R"("server_time":3720.9})";
        CHECK(status_apply(&s, m1, strlen(m1), 5000) == status_change::state);
        CHECK(s.known && s.running && s.run_s == 2720 && s.input == status_input::ok && s.dbfs == -18);
        CHECK(s.lang_count == 2 && strcmp(s.langs[0], "Spanish") == 0);
        CHECK(s.viewers == 37 && s.on_air == status_air::on && s.stream_count == 2);
        CHECK(strcmp(s.streams[0].label, "OBS Studio") == 0 && s.streams[0].air == status_air::on &&
              s.streams[0].health == status_health::ok && s.streams[0].live_s == 1720 && s.streams[0].viewers == -1);
        CHECK(s.streams[1].air == status_air::off && s.streams[1].live_s == -1 && s.streams[1].viewers == 142 &&
              s.streams[1].health == status_health::warn);
        CHECK(s.at_ms == 5000 && s.changes == 1);
        // The same five seconds later: the clocks move, nothing else, so it is not a change. The level is not either.
        const char *m2 =
            R"({"type":"status","running":true,"started_at":1000.5,"input":{"state":"ok","dbfs":-21},)"
            R"("languages":["Spanish","Français"],"viewers":37,"on_air":true,)"
            R"("streams":[{"source":"obs","label":"OBS Studio","on_air":true,"health":"ok","live_since":2000.0,"viewers":null},)"
            R"({"source":"youtube","label":"YouTube","on_air":false,"health":"warn","live_since":null,"viewers":142}],)"
            R"("server_time":3725.9})";
        CHECK(status_apply(&s, m2, strlen(m2), 10000) == status_change::same);
        CHECK(s.run_s == 2725 && s.dbfs == -21 && s.at_ms == 10000 && s.changes == 1);
        // A recording starting is a change; its clock running is not. It does not put anything on air.
        {
            static status_state r;
            r = status_state();
            const char *off = R"({"type":"status","on_air":false,"server_time":100})";
            const char *rec = R"({"type":"status","on_air":false,"recording":{"since":40},"server_time":100})";
            const char *later = R"({"type":"status","on_air":false,"recording":{"since":40},"server_time":105})";
            CHECK(status_apply(&r, off, strlen(off), 0) == status_change::state && r.rec_s == -1);
            CHECK(status_apply(&r, rec, strlen(rec), 1) == status_change::state && r.rec_s == 60);
            CHECK(status_apply(&r, later, strlen(later), 2) == status_change::same && r.rec_s == 65);
            CHECK(r.on_air == status_air::off);
            CHECK(status_apply(&r, off, strlen(off), 3) == status_change::state && r.rec_s == -1);
        }
        // A viewer more is.
        const char *m3 = R"({"type":"status","running":false,"input":{"state":"off","dbfs":-60},"languages":[],)"
                         R"("viewers":0,"on_air":null,"streams":[],"server_time":4000})";
        CHECK(status_apply(&s, m3, strlen(m3), 11000) == status_change::state);
        CHECK(!s.running && s.run_s == -1 && s.on_air == status_air::unknown && s.stream_count == 0 && s.lang_count == 0);
        // Not ours, and not readable.
        const char *other = R"({"type":"targets","live":[]})";
        CHECK(status_apply(&s, other, strlen(other), 0) == status_change::ignored);
        const char *bad = R"({"type":"status","running":true)";
        CHECK(status_apply(&s, bad, strlen(bad), 0) == status_change::malformed);
        const char *no_clock = R"({"type":"status","running":true})";
        CHECK(status_apply(&s, no_clock, strlen(no_clock), 0) == status_change::malformed);
    }
    // At most kStatusStreamsMax streams and kStatusLangsMax languages; an unlabelled stream is skipped.
    {
        static status_state s;
        s = status_state();
        std::string m = R"({"type":"status","running":true,"languages":["a","b","c","d","e","f","g","h"],"streams":[)";
        m += R"({"label":"","on_air":true},)";
        for (int i = 0; i < 6; ++i) {
            m += std::string(i ? "," : "") + R"({"label":"S)" + std::to_string(i) + R"(","on_air":false,"health":"great"})";
        }
        m += R"(],"server_time":1})";
        CHECK(status_apply(&s, m.c_str(), m.size(), 0) == status_change::state);
        CHECK(s.lang_count == kStatusLangsMax && s.stream_count == kStatusStreamsMax);
        CHECK(strcmp(s.streams[0].label, "S0") == 0 && s.streams[0].health == status_health::idle);
    }
    // Seconds: the whole part, and nothing that is not a number.
    {
        int64_t v = 0;
        const char *a = "1794592520.987";
        CHECK(status_read_seconds(a, a + strlen(a), &v) && v == 1794592520LL);
        const char *b = "-3.5";
        CHECK(status_read_seconds(b, b + strlen(b), &v) && v == -3);
        const char *c = "1e9";
        CHECK(!status_read_seconds(c, c + strlen(c), &v));
        const char *d = "null";
        CHECK(!status_read_seconds(d, d + strlen(d), &v));
        const char *f = "\"12\"";
        CHECK(!status_read_seconds(f, f + strlen(f), &v));
    }

    // ---- what the pane says ----
    {
        char t[16];
        status_elapsed_text(-1, t, sizeof t);
        CHECK(t[0] == '\0');
        status_elapsed_text(5, t, sizeof t);
        CHECK(strcmp(t, "0:05") == 0);
        status_elapsed_text(3723, t, sizeof t);
        CHECK(strcmp(t, "1:02:03") == 0);
        CHECK(status_seconds(10, 1000, 4500) == 13 && status_seconds(-1, 0, 9000) == -1);
        CHECK(status_seconds(10, 0xFFFFFF00u, 900) == 11);   // across the wrap
        CHECK(!status_stale(1000, 21000) && status_stale(1000, 21001));
        CHECK(strcmp(status_input_words(status_input::clipping), "Clipping") == 0);
        CHECK(status_input_tone(status_input::silent) == status_tone::warn &&
              status_input_tone(status_input::lost) == status_tone::bad &&
              status_input_tone(status_input::off) == status_tone::idle);
        static status_state s;
        s = status_state();
        CHECK(strcmp(status_air_words(s), "NOT WATCHED") == 0);
        CHECK(strcmp(status_idle_text(s, false, false), "Connecting to Relay") == 0);
        CHECK(strstr(status_idle_text(s, true, false), "Update Relay") != nullptr);
        s.known = true;
        CHECK(status_idle_text(s, false, false) == nullptr);
        s.stream_count = 1;
        s.on_air = status_air::off;
        CHECK(strcmp(status_air_words(s), "OFF AIR") == 0);
        s.on_air = status_air::on;
        s.streams[0].air = status_air::on;
        s.streams[0].live_s = 60;
        CHECK(strcmp(status_air_words(s), "ON AIR") == 0 && status_air_live_s(s) == 60);
        char row[96];
        s.streams[0].health = status_health::ok;
        status_stream_text(s.streams[0], 0, 2000, row, sizeof row);
        CHECK(strcmp(row, "live 1:02 - healthy") == 0);
        s.streams[0].viewers = 142;
        s.streams[0].health = status_health::warn;
        status_stream_text(s.streams[0], 0, 0, row, sizeof row);
        CHECK(strcmp(row, "live 1:00 - needs a look - 142 watching") == 0);
        s.streams[0].air = status_air::off;
        s.streams[0].live_s = -1;
        s.streams[0].viewers = -1;
        status_stream_text(s.streams[0], 0, 0, row, sizeof row);
        CHECK(strcmp(row, "off air - needs a look") == 0);
    }
}

void check_clock()
{
    // ---- the feed kind ----
    CHECK(kFeedClock == 8 && kFeedLast >= kFeedClock);
    CHECK(feed_pick_make(kFeedClock, "x").stream == kFeedClock && feed_pick_make(kFeedClock, "x").lang[0] == '\0');
    {
        char req[400];
        CHECK(caption_request(req, sizeof req, "relay.local", 8000, kFeedClock, "0123456789abcdef0123456789abcdef", 99,
                              "0.7.0") > 0);
        CHECK(strstr(req, "GET /stream?stream=clock&panel=0123456789abcdef0123456789abcdef HTTP/1.1") != nullptr);
        CHECK(caption_request(req, sizeof req, "relay.local", 8000, kFeedClock, "nope", 0, "0.7.0") > 0);
        CHECK(strstr(req, "GET /stream?stream=clock HTTP/1.1") != nullptr);
        char title[32];
        caption_feed_title(kFeedClock, "", title, sizeof title);
        CHECK(strcmp(title, "Clock") == 0);
    }
    {
        const char *with = R"({"type":"targets","clock":true})";
        const char *old = R"({"type":"targets","status":true})";
        CHECK(clock_offered_parse(with, strlen(with)));
        CHECK(!clock_offered_parse(old, strlen(old)));
        static feed_options o;
        o = feed_options();
        feed_options_add_clock(&o, false);
        CHECK(o.count == 0);
        feed_options_add_clock(&o, true);
        CHECK(o.count == 1 && o.items[0].pick.stream == kFeedClock && strcmp(o.items[0].label, "Clock") == 0);
        static feed_options base;
        base = feed_options();
        base.known = true;
        CHECK(feed_resolve(feed_pick_make(kFeedClock, ""), base, false).pick.stream == kFeedClock);
        const char *set = R"({"type":"set_feed","rev":9,"feeds":[{"stream":"clock"}]})";
        panel_event ev = panel_parse_event(set, strlen(set));
        CHECK(ev.kind == panel_message::set_feed && ev.feed.count == 1 && ev.feed.feeds[0].stream == kFeedClock);
    }

    // ---- a message, and what counts as a change ----
    static clock_state s;
    clock_clear(&s);
    CHECK(strcmp(clock_idle_text(s, false, false), "Connecting to Relay") == 0);
    CHECK(strcmp(clock_idle_text(s, false, true), "Relay is not running") == 0);
    CHECK(strstr(clock_idle_text(s, true, false), "Update Relay") != nullptr);
    // 14:59:00 UTC, five hours behind: 9:59:00 in the morning.
    const char *m1 = R"({"type":"clock","utc_offset_s":-18000,"next":{"name":"Sunday","starts_at":1794581999},)"
                     R"("speaker":{"id":"12","title":"Message","left_s":121.5},"amber_s":120,"red_s":30,)"
                     R"("server_time":1794581940.5})";
    CHECK(clock_apply(&s, m1, strlen(m1), 5000) == clock_change::state);
    CHECK(s.known && s.has_next && s.has_speaker && s.utc_offset_s == -18000 && s.left_ds == 1215);
    CHECK(strcmp(s.next_name, "Sunday") == 0 && strcmp(s.title, "Message") == 0);
    CHECK(clock_idle_text(s, false, true) == nullptr);   // once told, the panel goes on telling the time
    CHECK(clock_apply(&s, m1, strlen(m1), 5000) == clock_change::same);

    // ---- the panel counts by itself ----
    char text[16];
    const int64_t day = (1794581940 - 18000) % 86400;
    char want[16];
    snprintf(want, sizeof want, "%d:%02d:%02d", static_cast<int>(day / 3600 % 12 == 0 ? 12 : day / 3600 % 12),
             static_cast<int>(day / 60 % 60), static_cast<int>(day % 60));
    CHECK(clock_time_text(s, 5000, text, sizeof text) == (day >= 43200));
    CHECK(strcmp(text, want) == 0);
    CHECK(clock_epoch_s(s, 5500) == 1794581941);   // the half second Relay sent counts
    CHECK(clock_countdown_s(s, 5000) == 59);
    CHECK(clock_countdown_s(s, 999000) == 0);      // never below zero
    CHECK(clock_speaker_s(s, 5000) == 121 && clock_speaker_level(s, 121) == pp_level::ok);
    CHECK(clock_speaker_s(s, 6500) == 120 && clock_speaker_level(s, 120) == pp_level::amber);
    CHECK(clock_speaker_level(s, 30) == pp_level::red && clock_speaker_level(s, -1) == pp_level::over);
    CHECK(clock_speaker_s(s, 5000 + 125000) == -3);
    CHECK(!clock_stale(s, 25000) && clock_stale(s, 25001));
    {
        char words[24];
        clock_far_words(14 * 3600 + 5, words, sizeof words);
        CHECK(strcmp(words, "in 14 hours") == 0);
        clock_far_words(3 * 86400, words, sizeof words);
        CHECK(strcmp(words, "in 3 days") == 0);
    }

    // ---- nothing to count, and messages that are not this one ----
    const char *m2 = R"({"type":"clock","utc_offset_s":0,"next":null,"speaker":null,"amber_s":90,"red_s":600,)"
                     R"("server_time":43200})";
    CHECK(clock_apply(&s, m2, strlen(m2), 0) == clock_change::state);
    CHECK(!s.has_next && !s.has_speaker && s.amber_s == 90 && s.red_s == 90);   // red is never before amber
    CHECK(clock_time_text(s, 0, text, sizeof text) && strcmp(text, "12:00:00") == 0);
    const char *over = R"({"type":"clock","speaker":{"left_s":-0.7},"server_time":1})";
    CHECK(clock_apply(&s, over, strlen(over), 0) == clock_change::state);
    CHECK(s.has_speaker && s.left_ds == -7);
    const char *other = R"({"type":"status"})";
    CHECK(clock_apply(&s, other, strlen(other), 0) == clock_change::ignored);
    const char *no_clock = R"({"type":"clock"})";
    CHECK(clock_apply(&s, no_clock, strlen(no_clock), 0) == clock_change::malformed);
    CHECK(clock_apply(&s, "{", 1, 0) == clock_change::malformed);
}

void check_surface()
{
    // ---- the feed kind ----
    CHECK(kFeedButtons == 9 && kFeedLast >= kFeedButtons);
    CHECK(feed_pick_make(kFeedButtons, "x").stream == kFeedButtons && feed_pick_make(kFeedButtons, "x").lang[0] == '\0');
    {
        char req[400];
        CHECK(caption_request(req, sizeof req, "relay.local", 8000, kFeedButtons, "", 99, "0.7.0") > 0);
        CHECK(strstr(req, "GET /stream?stream=buttons HTTP/1.1") != nullptr);
        char title[32];
        caption_feed_title(kFeedButtons, "", title, sizeof title);
        CHECK(strcmp(title, "Buttons") == 0);
        const char *with = R"({"type":"targets","buttons":true})";
        const char *without = R"({"type":"targets","clock":true})";
        CHECK(buttons_offered_parse(with, strlen(with)));
        CHECK(!buttons_offered_parse(without, strlen(without)));
        static feed_options o;
        o = feed_options();
        feed_options_add_buttons(&o, false);
        CHECK(o.count == 0);
        feed_options_add_buttons(&o, true);
        CHECK(o.count == 1 && o.items[0].pick.stream == kFeedButtons && strcmp(o.items[0].label, "Buttons") == 0);
        static feed_options base;
        base = feed_options();
        base.known = true;
        CHECK(feed_resolve(feed_pick_make(kFeedButtons, ""), base, false).pick.stream == kFeedButtons);
        const char *set = R"({"type":"set_feed","rev":9,"feeds":[{"stream":"buttons"}]})";
        panel_event ev = panel_parse_event(set, strlen(set));
        CHECK(ev.kind == panel_message::set_feed && ev.feed.count == 1 && ev.feed.feeds[0].stream == kFeedButtons);
    }

    // ---- the key, whatever the service mode is ----
    {
        panel_service m;
        const char *with = R"({"mode":"off","button_key":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"})";
        CHECK(panel_service_parse(with, with + strlen(with), &m));
        CHECK(strcmp(m.button_key, "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa") == 0 && m.key[0] == '\0');
        panel_service none;
        const char *without = R"({"mode":"off","button_key":"short"})";
        CHECK(panel_service_parse(without, without + strlen(without), &none));
        CHECK(none.button_key[0] == '\0' && !panel_service_same(m, none));
    }

    // ---- the list ----
    static surface_state s;
    surface_clear(&s);
    CHECK(strcmp(surface_idle_text(s, false, false), "Connecting to Relay") == 0);
    CHECK(strcmp(surface_idle_text(s, false, true), "Relay is not running") == 0);
    CHECK(strstr(surface_idle_text(s, true, false), "Update Relay") != nullptr);
    const char *m1 = R"({"type":"buttons","buttons":[{"id":"b1","label":"House lights","colour":"green"},)"
                     R"({"id":"../x","label":"Bad"},{"id":"b2","label":""}]})";
    CHECK(surface_apply(&s, m1, strlen(m1)) == surface_change::state);
    CHECK(s.count == 2 && strcmp(s.items[0].label, "House lights") == 0 && s.items[0].colour == surface_colour::green);
    CHECK(strcmp(s.items[1].id, "b2") == 0 && strcmp(s.items[1].label, "Button 2") == 0);
    CHECK(surface_idle_text(s, false, false) == nullptr);
    CHECK(surface_apply(&s, m1, strlen(m1)) == surface_change::same && s.changes == 1);
    const char *empty = R"({"type":"buttons","buttons":[]})";
    CHECK(surface_apply(&s, empty, strlen(empty)) == surface_change::state && s.count == 0 && s.changes == 2);
    CHECK(strcmp(surface_idle_text(s, false, false), "No buttons are set up in Relay") == 0);
    const char *other = R"({"type":"clock"})";
    CHECK(surface_apply(&s, other, strlen(other)) == surface_change::ignored);
    CHECK(surface_apply(&s, "{", 1) == surface_change::malformed);

    // ---- a press ----
    {
        const char *panel = "0123456789abcdef0123456789abcdef";
        const char *key = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
        char req[400];
        CHECK(surface_press_request(req, sizeof req, "relay.local", 8000, panel, "b1", key, "0.7.0") > 0);
        CHECK(strstr(req, "POST /api/panels/0123456789abcdef0123456789abcdef/buttons/b1 HTTP/1.1") != nullptr);
        CHECK(strstr(req, "Content-Length: 42\r\n") != nullptr);
        CHECK(strstr(req, "{\"key\":\"bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb\"}") != nullptr);
        CHECK(surface_press_request(req, sizeof req, "relay.local", 8000, panel, "b/1", key, "0.7.0") == 0);
        CHECK(surface_press_request(req, sizeof req, "relay.local", 8000, panel, "b1", "", "0.7.0") == 0);
        CHECK(surface_press_request(req, 20, "relay.local", 8000, panel, "b1", key, "0.7.0") == 0);
    }
    CHECK(surface_result_from(200, "", 0) == surface_result::done);
    CHECK(surface_result_from(0, "", 0) == surface_result::unreachable);
    CHECK(surface_result_from(403, "", 0) == surface_result::not_allowed);
    CHECK(surface_result_from(404, "", 0) == surface_result::gone);
    CHECK(surface_result_from(429, "", 0) == surface_result::too_fast);
    const char *quiet = R"({"ok":false,"error":"unreachable"})";
    CHECK(surface_result_from(502, quiet, strlen(quiet)) == surface_result::no_answer);
    CHECK(surface_result_from(502, "{}", 2) == surface_result::refused);
    CHECK(surface_columns(1, 800, 400) == 1 && surface_columns(12, 800, 400) == 4 && surface_columns(8, 300, 600) == 2);
    CHECK(surface_columns(24, 800, 400) == 6 && surface_columns(24, 300, 600) == 4);
}

// A page of buttons (#380): the pick, the request, the message and the press.
void check_button_pages()
{
    const char *page = "0123456789abcdef";
    CHECK(feed_page_ok(page) && !feed_page_ok("0123456789ABCDEF") && !feed_page_ok("0123456789abcde") &&
          !feed_page_ok("0123456789abcdef0") && !feed_page_ok("") && !feed_page_ok(nullptr));
    const feed_pick pick = feed_pick_make(kFeedButtons, page);
    CHECK(pick.stream == kFeedButtons && strcmp(pick.lang, page) == 0);
    char req[400];
    CHECK(caption_request(req, sizeof req, "relay.local", 8000, kFeedButtons, page, 99, "0.8.0") > 0);
    CHECK(strstr(req, "GET /stream?stream=buttons&page=0123456789abcdef HTTP/1.1") != nullptr);
    CHECK(caption_request(req, sizeof req, "relay.local", 8000, kFeedButtons, "a&b=1", 0, "0.8.0") == 0);

    const char *set = R"({"type":"set_feed","rev":2,"feeds":[{"stream":"buttons","page":"0123456789abcdef"}]})";
    panel_event ev = panel_parse_event(set, strlen(set));
    CHECK(ev.kind == panel_message::set_feed && ev.feed.count == 1 && strcmp(ev.feed.feeds[0].lang, page) == 0);
    const char *bad = R"({"type":"set_feed","rev":2,"feeds":[{"stream":"buttons","page":"../x"}]})";
    CHECK(panel_parse_event(bad, strlen(bad)).kind != panel_message::set_feed);

    static surface_state s;
    surface_clear(&s);
    const char *m = R"({"type":"buttons","title":"Lighting: Worship","more":3,"buttons":[)"
                    R"({"id":"00000000000000aa","label":"Verse","colour":"blue","on":true},)"
                    R"({"id":"00000000000000bb","label":"Chorus","colour":""}]})";
    CHECK(surface_apply(&s, m, strlen(m)) == surface_change::state && s.count == 2 && s.more == 3);
    CHECK(strcmp(s.title, "Lighting: Worship") == 0 && s.items[0].on && !s.items[1].on);
    const char *off = R"({"type":"buttons","title":"Lighting: Worship","more":3,"buttons":[)"
                      R"({"id":"00000000000000aa","label":"Verse","colour":"blue","on":false},)"
                      R"({"id":"00000000000000bb","label":"Chorus","colour":""}]})";
    CHECK(surface_apply(&s, off, strlen(off)) == surface_change::state && !s.items[0].on);

    const char *panel = "0123456789abcdef0123456789abcdef";
    const char *key = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
    CHECK(surface_press_request(req, sizeof req, "relay.local", 8000, panel, "00000000000000aa", key, "0.8.0", page) > 0);
    CHECK(strstr(req, "POST /api/panels/0123456789abcdef0123456789abcdef/pages/0123456789abcdef/00000000000000aa HTTP/1.1") !=
          nullptr);
    CHECK(surface_press_request(req, sizeof req, "relay.local", 8000, panel, "b1", key, "0.8.0", "../x") == 0);
}

// One camera's tally (#246).
void check_tally()
{
    CHECK(kFeedTally == 10);
    CHECK(feed_camera_ok("1") && feed_camera_ok("999") && !feed_camera_ok("0") && !feed_camera_ok("01") &&
          !feed_camera_ok("1000") && !feed_camera_ok("1&x") && !feed_camera_ok("") && !feed_camera_ok(nullptr));
    CHECK(feed_pick_make(kFeedTally, "3").stream == kFeedTally && feed_pick_make(kFeedTally, "x").stream == kFeedNone);
    char req[400];
    CHECK(caption_request(req, sizeof req, "relay.local", 8000, kFeedTally, "3", 99, "0.8.0") > 0);
    CHECK(strstr(req, "GET /stream?stream=tally&camera=3 HTTP/1.1") != nullptr && strstr(req, "last_id") == nullptr);
    CHECK(caption_request(req, sizeof req, "relay.local", 8000, kFeedTally, "", 0, "0.8.0") == 0);
    const char *set = R"({"type":"set_feed","rev":2,"feeds":[{"stream":"tally","camera":3}]})";
    panel_event ev = panel_parse_event(set, strlen(set));
    CHECK(ev.kind == panel_message::set_feed && ev.feed.feeds[0].stream == kFeedTally &&
          strcmp(ev.feed.feeds[0].lang, "3") == 0);
    const char *bad = R"({"type":"set_feed","rev":2,"feeds":[{"stream":"tally"}]})";
    CHECK(panel_parse_event(bad, strlen(bad)).kind != panel_message::set_feed);

    tally_state t;
    CHECK(tally_show(t, true) == tally_shows::offline);
    const char *air = R"({"type":"tally","camera":3,"name":"Wide","program":true,"preview":true,"active":true,"known":true})";
    CHECK(tally_apply(&t, air, strlen(air)) == tally_change::state && strcmp(t.name, "Wide") == 0);
    CHECK(tally_apply(&t, air, strlen(air)) == tally_change::same);
    CHECK(tally_show(t, true) == tally_shows::program);
    CHECK(tally_show(t, false) == tally_shows::offline);   // never a stale red
    t.program = false;
    CHECK(tally_show(t, true) == tally_shows::preview);
    t.preview = false;
    CHECK(tally_show(t, true) == tally_shows::idle);
    t.camera = false;
    CHECK(tally_show(t, true) == tally_shows::no_camera);
    const char *off = R"({"type":"tally","camera":3,"program":true,"active":false,"known":true})";
    CHECK(tally_apply(&t, off, strlen(off)) == tally_change::state && tally_show(t, true) == tally_shows::no_switcher);
    CHECK(tally_apply(&t, "{", 1) == tally_change::malformed);
    CHECK(tally_apply(&t, R"({"type":"clock"})", 16) == tally_change::ignored);
}

// Pages, cameras and paging in the menu.
void check_room_offers()
{
    static room_offers o;
    const char *json = R"({"type":"targets","button_pages":[{"page":"0123456789abcdef","name":"Lighting: Worship"},)"
                       R"({"page":"nope","name":"x"}],"tally":[{"n":1,"name":"Wide"},{"n":0},{"n":2,"name":""}],)"
                       R"("paging":{"port":8443},"desk_port":9443})";
    room_offers_parse(json, strlen(json), &o);
    CHECK(o.page_count == 1 && o.camera_count == 2 && o.paging_port == 8443 && o.desk_port == 9443);
    static feed_options menu;
    menu = feed_options();
    feed_options_add_room(&menu, o, true);
    CHECK(menu.count == 4 && menu.items[0].pick.stream == kFeedButtons &&
          strcmp(menu.items[1].label, "Tally: Wide") == 0 && strcmp(menu.items[2].label, "Tally: 2") == 0 &&
          menu.items[3].pick.stream == kFeedPaging);
    menu = feed_options();
    feed_options_add_room(&menu, o, false);
    CHECK(menu.count == 3);
    room_offers_parse("{}", 2, &o);
    CHECK(o.page_count == 0 && o.camera_count == 0 && o.paging_port == 0);
}

// Parent paging (#313): the answers, the requests and the pairing code.
void check_paging()
{
    CHECK(kFeedPaging == 11 && kFeedLast >= kFeedPaging);
    const char *set = R"({"type":"set_feed","rev":2,"feeds":[{"stream":"paging"}]})";
    panel_event ev = panel_parse_event(set, strlen(set));
    CHECK(ev.kind == panel_message::set_feed && ev.feed.feeds[0].stream == kFeedPaging);

    static paging_state s;
    const char *ok = R"({"state":"ok","room":"Room 3","mode":"queue","note":"","more":2,)"
                     R"("kids":[{"id":"101","name":"Emma S.","code":"X7K","page":"0a1b2c3d"},)"
                     R"({"id":"a/b","name":"Bad","code":"1"},{"id":"102","name":"Liam","code":"B2M","page":""}],)"
                     R"("pages":[{"id":"0a1b2c3d","code":"X7K","status":"shown","age_s":4}]})";
    CHECK(paging_apply(&s, ok, strlen(ok)) && s.phase == paging_phase::ok && strcmp(s.room, "Room 3") == 0);
    CHECK(s.kid_count == 2 && s.more == 2 && s.kids[0].paged && !s.kids[1].paged &&
          strcmp(s.kids[0].name, "Emma S.") == 0);
    CHECK(s.page_count == 1 && s.pages[0].status == paging_status::shown && paging_idle_text(s.phase) == nullptr);
    CHECK(paging_apply(&s, R"({"state":"pair"})", 16) && s.phase == paging_phase::pair && s.kid_count == 0);
    CHECK(paging_apply(&s, R"({"state":"no_room"})", 19) && s.phase == paging_phase::no_room);
    CHECK(!paging_apply(&s, R"({"state":"?"})", 13) && !paging_apply(&s, "{", 1) && s.kid_count == 0);

    const char *panel = "0123456789abcdef0123456789abcdef";
    const char *key = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
    char req[512];
    CHECK(paging_request(req, sizeof req, "relay.local", 8443, "state", panel, key, nullptr, nullptr, "0.8.0") > 0);
    CHECK(strstr(req, "POST /paging/_panel/state HTTP/1.1") != nullptr && strstr(req, "Host: relay.local:8443") != nullptr);
    CHECK(paging_request(req, sizeof req, "relay.local", 8443, "page", panel, key, "kid", "101", "0.8.0") > 0);
    CHECK(strstr(req, "\"kid\":\"101\"}") != nullptr);
    CHECK(paging_request(req, sizeof req, "relay.local", 8443, "page", panel, key, "kid", "1\"}", "0.8.0") == 0);
    CHECK(paging_request(req, sizeof req, "relay.local", 8443, "state", panel, "", nullptr, nullptr, "0.8.0") == 0);

    // The same vector as Rust's `panels::pairing_code` test.
    uint8_t fingerprint[32];
    memset(fingerprint, 0xAA, sizeof fingerprint);
    char input[100];
    paging_pair_input(fingerprint, key, input, sizeof input);
    CHECK(strlen(input) == 97 && strncmp(input, "aaaaaaaa", 8) == 0 && input[64] == ':' && strcmp(input + 65, key) == 0);
    const uint8_t digest[32] = {0xa1, 0x46, 0xaa, 0xa4, 0x61, 0x6b, 0xb2, 0xf6};
    char code[kPagingPairCodeBytes];
    paging_pair_code(digest, code);
    CHECK(strcmp(code, "A146 AAA4 616B B2F6") == 0);

    const char *late = R"({"state":"ok","pages":[{"id":"1","code":"X","status":"pending"}]})";
    CHECK(paging_apply(&s, late, strlen(late)) && s.pages[0].status == paging_status::pending);

    // Taps made while one is being sent wait their turn, in order.
    static paging_queue q;
    paging_action a;
    CHECK(q.push("page", "101", "Emma S.") && q.push("page", "102", "Liam") && q.push("page", "101", "Emma S."));
    CHECK(q.count == 2 && q.pop(&a) && strcmp(a.target, "101") == 0 && strcmp(a.label, "Emma S.") == 0);
    CHECK(q.pop(&a) && strcmp(a.target, "102") == 0 && !q.pop(&a));
    for (int i = 0; i < kPagingActionsMax; ++i) {
        char id[8];
        snprintf(id, sizeof id, "%d", i);
        CHECK(q.push("arrived", id, "X7K"));
    }
    CHECK(!q.push("page", "999", "Late") && q.pop(&a) && strcmp(a.target, "0") == 0);

    relay_seen first, renewed, other;
    first.cert[0] = 1;
    first.key[0] = 2;
    renewed = first;
    renewed.cert[0] = 3;  // a new certificate, the same key
    other.cert[0] = 4;
    other.key[0] = 5;
    relay_pin pin;
    CHECK(!pin.set() && !pin.matches(first));
    CHECK(pin.keep(first) && pin.set() && !pin.keep(first));
    CHECK(pin.matches(first) && pin.matches(renewed) && !pin.matches(other));
    CHECK(pin.keep(renewed));
    relay_pin old;  // added before the key was kept
    old.has_cert = true;
    old.kept.cert[0] = 1;
    CHECK(old.matches(first) && !old.matches(renewed));
    CHECK(old.keep(first) && old.matches(renewed));
}

// The tones (#1137): which pages sound, and what each tone is made of.
void check_chime()
{
    static paging_state s;
    s = paging_state();
    static paging_heard heard;
    s.phase = paging_phase::ok;
    s.page_count = 1;
    strcpy(s.pages[0].id, "a");
    CHECK(!heard.take(s) && !heard.take(s));   // the first list is silent, and so is the same one again
    s.page_count = 2;
    strcpy(s.pages[1].id, "b");
    CHECK(heard.take(s));
    static paging_state lost;
    lost = paging_state();
    lost.phase = paging_phase::unreachable;
    CHECK(!heard.take(lost) && !heard.take(s));   // lost and found, nothing new
    s.page_count = 1;
    strcpy(s.pages[0].id, "c");
    CHECK(heard.take(s));
    s.page_count = 0;
    CHECK(!heard.take(s));

    CHECK(chime_for_alert(alert_level::info) == chime_kind::alert_info);
    CHECK(chime_for_alert(alert_level::urgent) == chime_kind::alert_urgent);
    for (chime_kind k : {chime_kind::page, chime_kind::alert_info, chime_kind::alert_attention,
                         chime_kind::alert_urgent}) {
        CHECK(chime_length(k) % kChimeChunk == 0 && chime_length(k) <= kChimeRate);   // under a second
        int peak = 0;
        for (size_t i = 0; i < chime_length(k); ++i) {
            peak = abs(chime_sample(k, i)) > peak ? abs(chime_sample(k, i)) : peak;
        }
        CHECK(peak > 12000 && peak <= 13000);
        CHECK(chime_sample(k, 0) == 0 && chime_sample(k, kChimeLead) == 0 && chime_sample(k, chime_length(k)) == 0);
    }
}

// A signage screen as a feed (#211): the pick, the request, the offers, the message and which picture is up.
void check_signage()
{
    CHECK(kFeedSignage == 12 && kFeedLast >= kFeedSignage);
    CHECK(feed_pick_make(kFeedSignage, "7").stream == kFeedSignage && feed_pick_make(kFeedSignage, "07").stream == kFeedNone &&
          feed_pick_make(kFeedSignage, "").stream == kFeedNone && feed_pick_make(kFeedSignage, "1&x").stream == kFeedNone);

    char req[400];
    CHECK(caption_request(req, sizeof req, "relay.local", 8000, kFeedSignage, "7", 99, "0.9.0") > 0);
    CHECK(strstr(req, "GET /stream?stream=signage&screen=7 HTTP/1.1\r\n") == req);
    CHECK(caption_request(req, sizeof req, "relay.local", 8000, kFeedSignage, "x", 0, "0.9.0") == 0);

    static room_offers offers;
    const char *json = R"({"signage":[{"screen":7,"name":"Lobby"},{"screen":0,"name":"No"}]})";
    room_offers_parse(json, strlen(json), &offers);
    CHECK(offers.screen_count == 1 && strcmp(offers.screens[0].number, "7") == 0);
    static feed_options menu;
    menu = feed_options();
    feed_options_add_room(&menu, offers, false);
    CHECK(menu.count == 0);   // the 7" panel is not offered it
    feed_options_add_room(&menu, offers, false, true);
    CHECK(menu.count == 1 && menu.items[0].pick.stream == kFeedSignage && strcmp(menu.items[0].label, "Signage: Lobby") == 0);

    const char *set = R"({"type":"set_feed","rev":5,"feeds":[{"stream":"signage","screen":7}]})";
    panel_event ev = panel_parse_event(set, strlen(set));
    CHECK(ev.kind == panel_message::set_feed && ev.feed.feeds[0].stream == kFeedSignage &&
          strcmp(ev.feed.feeds[0].lang, "7") == 0);

    static signage_state s;
    signage_clear(&s);
    const std::string a(64, 'a'), b(64, 'b');
    const std::string two = "{\"type\":\"signage\",\"state\":\"ok\",\"name\":\"Lobby\",\"port\":8090,\"items\":[{\"img\":\"" + a +
                            ".png\",\"fill\":true,\"s\":5,\"fade\":false},{\"img\":\"../x.png\",\"s\":1},{\"img\":\"" + b +
                            ".jpg\",\"s\":3,\"fade\":true}]}";
    CHECK(signage_apply(&s, two.c_str(), two.size()) && s.count == 2 && s.port == 8090 && s.items[0].fill &&
          s.items[1].fade && !s.has_push);
    CHECK(!signage_apply(&s, two.c_str(), two.size()));   // a repeat changes nothing
    CHECK(!signage_apply(&s, R"({"type":"targets"})", 18) && s.count == 2);

    char path[128];
    CHECK(signage_image_path(path, sizeof path, s.items[0], 800, 1200) > 0 &&
          std::string(path) == "/signage/_/panel/800x1200/fill/" + a + ".png");
    CHECK(signage_image_path(path, 20, s.items[0], 800, 1200) == 0);

    signage_play play;
    CHECK(signage_pick(&play, s, 1000) == &s.items[0]);
    CHECK(signage_pick(&play, s, 5999) == &s.items[0] && signage_pick(&play, s, 6000) == &s.items[1]);
    CHECK(signage_pick(&play, s, 9000) == &s.items[0]);

    // A push covers the playlist; one shown "once" goes after its seconds and does not come back.
    s.has_push = true;
    s.push = s.items[1];
    s.push_once = true;
    s.push_id = 4;
    CHECK(signage_pick(&play, s, 10000) == &s.push && signage_pick(&play, s, 12999) == &s.push);
    CHECK(signage_pick(&play, s, 13000) == &s.items[0] && signage_pick(&play, s, 14000) == &s.items[0]);
    s.push_once = false;
    CHECK(signage_pick(&play, s, 15000) == &s.push && signage_pick(&play, s, 999000) == &s.push);

    signage_clear(&s);
    CHECK(signage_pick(&play, s, 1) == nullptr && strcmp(signage_idle_text(s, false, false), "Waiting for Relay") == 0);
    CHECK(signage_apply(&s, R"({"type":"signage","state":"gone","items":[]})", 44) && s.status == signage_status::gone);
}

void check_video()
{
    CHECK(kFeedVideo == 18 && kFeedLast >= kFeedVideo);
    CHECK(feed_pick_make(kFeedVideo, "3").stream == kFeedVideo && feed_pick_make(kFeedVideo, "").stream == kFeedNone &&
          feed_pick_make(kFeedVideo, "1&x").stream == kFeedNone);

    static room_offers offers;
    const char *json = R"({"video":[{"video":3,"name":"Stage camera"},{"video":0,"name":"No"}]})";
    room_offers_parse(json, strlen(json), &offers);
    CHECK(offers.video_count == 1 && strcmp(offers.videos[0].number, "3") == 0);
    static feed_options menu;
    menu = feed_options();
    feed_options_add_room(&menu, offers, false);
    CHECK(menu.count == 0);   // the 7" panel is not offered it
    feed_options_add_room(&menu, offers, false, true);
    CHECK(menu.count == 1 && menu.items[0].pick.stream == kFeedVideo &&
          strcmp(menu.items[0].label, "Video: Stage camera") == 0);

    const char *set = R"({"type":"set_feed","rev":5,"feeds":[{"stream":"video","video":3}]})";
    panel_event ev = panel_parse_event(set, strlen(set));
    CHECK(ev.kind == panel_message::set_feed && ev.feed.feeds[0].stream == kFeedVideo &&
          strcmp(ev.feed.feeds[0].lang, "3") == 0);
}

void check_headset()
{
    CHECK(headset_volume_255(0) == 0 && headset_volume_255(100) == 255 && headset_volume_255(130) == 255);
    CHECK(headset_volume_255(-4) == 0 && headset_volume_255(50) == 128);
    int16_t loud[3] = {100, 20000, -20000};
    headset_gain(loud, 3, 200);
    CHECK(loud[0] == 200 && loud[1] == 32767 && loud[2] == -32768);
    // 64 kHz to 24 kHz: three samples for every eight, a steady level kept, a tone above the new band removed.
    static int16_t in[6400], out[2401];
    for (int i = 0; i < 6400; ++i) {
        in[i] = 10000;
    }
    headset_resampler flat;
    size_t made = 0;
    for (int at = 0; at < 6400; at += 480) {
        made += flat.run(in + at, at + 480 <= 6400 ? 480 : 6400 - at, out + made);
    }
    CHECK(made == 2400 && out[2000] > 9900 && out[2000] < 10100);
    for (int i = 0; i < 6400; ++i) {
        in[i] = static_cast<int16_t>(10000.0 * sin(6.283185307 * 20000 * i / 64000));
    }
    headset_resampler high;
    made = high.run(in, 6400, out);
    int peak = 0;
    for (size_t i = 100; i < made; ++i) {
        peak = abs(out[i]) > peak ? abs(out[i]) : peak;
    }
    CHECK(peak < 200);
    // A search that failed does not ask anyone to check the headset.
    CHECK(strstr(headset_search_note(-1, 0), "did not work") != nullptr);
    CHECK(strstr(headset_search_note(0, 0), "pairing mode") != nullptr && headset_search_note(3, 2)[0] == '\0');
    // A radio from before build numbers, or an older build, is offered the newer image.
    CHECK(headset_radio_outdated(0, 2) && headset_radio_outdated(1, 2) && !headset_radio_outdated(2, 2) &&
          !headset_radio_outdated(3, 2));
    // A headset that will not start its sound is left to the speaker, and asked again only later.
    headset_stream_gate gate;
    int asked = 0;
    const auto refuses = [&asked] { return ++asked, false; };
    CHECK(!gate.ready(false, 0, refuses) && !gate.ready(false, 5000, refuses) && asked == 1);
    CHECK(!gate.ready(false, headset_stream_gate::kRetryMs, refuses) && asked == 2);
    CHECK(gate.ready(true, 0, refuses) && gate.ready(false, 100000, [] { return true; }));
    // A pairing whose write failed is written again.
    bool dirty = true;
    int writes = 0;
    const auto take = [&dirty] {
        const bool was = dirty;
        dirty = false;
        return was;
    };
    const auto write = [&writes] { return ++writes > 1; };
    const auto mark = [&dirty] { dirty = true; };
    for (int i = 0; i < 4; ++i) {
        headset_flush(take, write, mark);
    }
    CHECK(writes == 2 && !dirty);
}

void check_talk()
{
    CHECK(kFeedTalk == 16 && kFeedLast >= kFeedTalk);
    CHECK(talk_lane_ok("lane-2") && !talk_lane_ok("") && !talk_lane_ok("a b") && !talk_lane_ok("a\r\n"));
    CHECK(feed_pick_make(kFeedTalk, "a b").stream == kFeedNone);
    static feed_options menu;
    const char *targets = "{\"talk\":[{\"lane\":\"talkback\",\"name\":\"Production\"},{\"lane\":\"bad lane\"}]}";
    feed_options_add_talk(&menu, targets, strlen(targets));
    CHECK(menu.count == 1 && menu.items[0].pick.stream == kFeedTalk && strcmp(menu.items[0].label, "Talk: Production") == 0);
        const char *set = "{\"type\":\"set_feed\",\"rev\":3,\"feeds\":[{\"stream\":\"talk\",\"lane\":\"talkback\"}]}";
    const panel_event ev = panel_parse_event(set, strlen(set));
    CHECK(ev.kind == panel_message::set_feed && ev.feed.feeds[0].stream == kFeedTalk);
    const uint8_t pcm[] = {0x10, 0x00, 0x00, 0x80, 0x05, 0x00};
    CHECK(talk_peak(pcm, 2, 0) == 16 && talk_peak(pcm, sizeof pcm, 0) == 32768 && talk_peak(pcm, 2, 40) == 40);
    char req[640];
    CHECK(talk_request(req, sizeof req, "relay.local", 80, "p", "k", "i", 0, "talkback", 4800, true) > 0);
    CHECK(strstr(req, "x-talk-seq: 0\r\n") != nullptr && strstr(req, "x-talk-end: 1\r\n\r\n") != nullptr);
    CHECK(talk_request(req, 40, "relay.local", 80, "p", "k", "i", 0, "talkback", 4800, false) == 0);
    const char *body = nullptr;
    const char *reply = "HTTP/1.1 409 Conflict\r\nContent-Length: 4\r\n\r\nbusy";
    CHECK(talk_reply(reply, strlen(reply), &body) == 409 && strcmp(body, "busy") == 0);
    CHECK(talk_reply(reply, strlen(reply) - 1, &body) == 0 && talk_reply("HTTP/1.1 200 OK\r\n", 17, &body) == 0);
    CHECK(talk_reply("HTTP/1.1 200 OK\r\n\r\n", 19, &body) == -1);
    CHECK(talk_answer(200, "") == talk_result::talking && talk_answer(403, "") == talk_result::not_allowed);
    CHECK(talk_answer(409, "{\"code\":\"too_long\"}") == talk_result::too_long && talk_answer(0, "") == talk_result::lost);
}

void check_intercom()
{
    const char *welcome = "{\"type\":\"welcome\",\"channels\":[{\"id\":4,\"name\":\"House\",\"can_talk\":false,"
                          "\"can_listen\":true},{\"id\":0},{\"id\":7,\"name\":\"Production\",\"can_talk\":true,"
                          "\"can_listen\":true}]}";
    char type[24];
    intercom_type(welcome, strlen(welcome), type, sizeof type);
    CHECK(strcmp(type, "welcome") == 0);
    static intercom_channels c;
    intercom_channels_parse(welcome, strlen(welcome), &c);
    CHECK(c.count == 2 && c.items[0].id == 4 && !c.items[0].can_talk && c.items[0].can_listen);
    CHECK(strcmp(c.items[1].name, "Production") == 0 && c.items[1].can_talk);
    CHECK(intercom_pick(c, 0) == 1 && intercom_pick(c, 4) == 0 && intercom_pick(intercom_channels(), 4) == -1);
    const char *offers = "{\"intercom\":{\"port\":8443}}";
    static room_offers o;
    room_offers_parse(offers, strlen(offers), &o);
    CHECK(o.intercom_port == 8443 && o.paging_port == 0);
}

void check_stage()
{
    CHECK(kFeedStage == 13 && kFeedLast >= kFeedStage);
    char req[400];
    CHECK(caption_request(req, sizeof req, "relay.local", 8000, kFeedStage, "", 99, "0.9.0") > 0);
    CHECK(strstr(req, "GET /stream?stream=stage HTTP/1.1\r\n") == req);

    const char *targets = R"({"type":"targets","stage":true})";
    static feed_options menu;
    menu = feed_options();
    feed_options_add_stage(&menu, stage_offered_parse(targets, strlen(targets)));
    CHECK(menu.count == 1 && menu.items[0].pick.stream == kFeedStage && strcmp(menu.items[0].label, "Stage timer") == 0);
    CHECK(!stage_offered_parse("{}", 2));
    // Kept when Relay stops offering it: the pane says why.
    CHECK(feed_resolve(menu.items[0].pick, feed_options(), true).pick.stream == kFeedStage);

    const char *set = R"({"type":"set_feed","rev":5,"feeds":[{"stream":"stage"}]})";
    panel_event ev = panel_parse_event(set, strlen(set));
    CHECK(ev.kind == panel_message::set_feed && ev.feed.feeds[0].stream == kFeedStage);

    static stage_state s;
    stage_clear(&s);
    const std::string down =
        R"({"type":"stage","kind":"down","label":"Message","running":true,"at":1090.0,"held":90,"total":90,"warn":60,"alert":10,"message":null,"server_time":1000.0})";
    CHECK(stage_apply(&s, down.c_str(), down.size(), 5000) == stage_change::state);
    CHECK(stage_apply(&s, down.c_str(), down.size(), 5000) == stage_change::same);
    CHECK(stage_shown_s(s, 5000) == 90 && stage_shown_s(s, 5500) == 90 && stage_shown_s(s, 6000) == 89);
    CHECK(stage_level(s, 89) == pp_level::ok && stage_level(s, 60) == pp_level::amber &&
          stage_level(s, 10) == pp_level::red && stage_level(s, -1) == pp_level::over);
    CHECK(stage_shown_s(s, 5000 + 89500) == 1 && stage_shown_s(s, 5000 + 92000) == -2);
    CHECK(stage_message(s, 5000)[0] == '\0');

    const std::string up =
        R"({"type":"stage","kind":"up","label":"","running":false,"at":null,"held":75,"total":0,"warn":60,"alert":10,"message":{"text":"Wrap up","until":1010},"server_time":1000.0})";
    CHECK(stage_apply(&s, up.c_str(), up.size(), 5000) == stage_change::state);
    CHECK(s.up && !s.running && stage_shown_s(s, 900000) == 75 && stage_level(s, 0) == pp_level::ok);
    CHECK(strcmp(stage_message(s, 14000), "Wrap up") == 0 && stage_message(s, 15000)[0] == '\0');

    const char *bad = R"({"type":"stage"})";
    CHECK(stage_apply(&s, bad, strlen(bad), 0) == stage_change::malformed && s.up);
    CHECK(stage_apply(&s, "{", 1, 0) == stage_change::malformed);
    CHECK(stage_apply(&s, R"({"type":"targets"})", 18, 0) == stage_change::ignored);
    stage_clear(&s);
    CHECK(strcmp(stage_idle_text(s, false, false), "Connecting to Relay") == 0);
}

// Panes the operator lays out (#826): the grid's rules, where a cell lands either way up, and the wire.
void check_layout()
{
    const feed_cell halves[] = {{0, 0, 6, 8}, {6, 0, 6, 8}};
    const feed_cell overlap[] = {{0, 0, 7, 8}, {6, 0, 6, 8}};
    const feed_cell small[] = {{0, 0, 3, 8}};
    const feed_cell outside[] = {{8, 0, 6, 8}};
    CHECK(feed_cells_ok(halves, 2) && !feed_cells_ok(overlap, 2) && !feed_cells_ok(small, 1) && !feed_cells_ok(outside, 1));
    CHECK(!feed_cells_ok(halves, 0) && !feed_cells_ok(halves, kFeedPanes + 1));
    // Every arrangement the settings page offers is a layout the panel accepts, and covers the whole screen.
    for (const feed_preset &p : kFeedPresets) {
        if (p.count > kFeedPanes) {
            continue;
        }
        int area = 0;
        for (int i = 0; i < p.count; ++i) {
            area += p.cells[i].w * p.cells[i].h;
        }
        CHECK(feed_cells_ok(p.cells, p.count) && area == kLayoutCols * kLayoutRows);
        CHECK(!p.plain || p.count <= 2);
    }

    // Two halves are the two feeds' places, landscape and upright.
    for (const bool upright : {false, true}) {
        const int w = upright ? 800 : 1280;
        const int h = upright ? 1280 : 800;
        for (int i = 0; i < 2; ++i) {
            const feed_pane_rect a = feed_cell_rect(halves[i], w, h);
            const feed_pane_rect b = feed_pane_rect_for(true, i, w, h);
            CHECK(a.x == b.x && a.y == b.y && a.w == b.w && a.h == b.h && a.stacked == b.stacked);
        }
    }

    auto event = [](const char *json) { return panel_parse_event(json, strlen(json)); };
    const panel_event ev = event("{\"type\":\"set_feed\",\"rev\":6,\"feeds\":[{\"stream\":\"transcription\",\"at\":[0,0,6,8]},"
                                 "{\"stream\":\"clock\",\"at\":[6,0,6,4]},{\"stream\":\"status\",\"at\":[6,4,6,4]}]}");
    if (kFeedPanes > 2) {
        CHECK(ev.kind == panel_message::set_feed && ev.feed.layout && ev.feed.count == 3);
        CHECK(ev.feed.at[ev.feed.count - 1].y == 4);

        static panel_status st = {};
        snprintf(st.id, sizeof st.id, "%s", "0123456789abcdef0123456789abcdef");
        snprintf(st.version, sizeof st.version, "%s", "1.0.0");
        st.layout = true;
        st.feed_count = ev.feed.count;
        for (int i = 0; i < st.feed_count; ++i) {
            st.feeds[i] = ev.feed.feeds[i];
            st.at[i] = ev.feed.at[i];
        }
        static char body[kPanelBodyMax];
        CHECK(panel_checkin_body(body, sizeof body, st) > 0);
        CHECK(strstr(body, "{\"stream\":\"clock\",\"at\":[6,0,6,4]}") != nullptr);
        CHECK(strstr(body, "\"panes\":4") != nullptr);
    } else {
        CHECK(ev.kind == panel_message::none);   // the 7" panel has two panes
    }
    for (const char *bad : {
             "{\"type\":\"set_feed\",\"rev\":1,\"feeds\":[{\"stream\":\"clock\",\"at\":[0,0,6,8]},{\"stream\":\"status\"}]}",
             "{\"type\":\"set_feed\",\"rev\":1,\"feeds\":[{\"stream\":\"clock\"},{\"stream\":\"status\",\"at\":[0,0,6,8]}]}",
             "{\"type\":\"set_feed\",\"rev\":1,\"feeds\":[{\"stream\":\"clock\",\"at\":[0,0,6]}]}",
             "{\"type\":\"set_feed\",\"rev\":1,\"feeds\":[{\"stream\":\"clock\",\"at\":[0,0,6,8,1]}]}",
             "{\"type\":\"set_feed\",\"rev\":1,\"feeds\":[{\"stream\":\"clock\",\"at\":[0,0,13,8]}]}",
             "{\"type\":\"set_feed\",\"rev\":1,\"feeds\":[{\"stream\":\"clock\",\"at\":[0,0,6,8]},{\"stream\":\"status\",\"at\":[4,0,6,8]}]}",
         }) {
        CHECK(event(bad).kind == panel_message::none);
    }
}

#if defined(RELAY_NATIVE_BOARD_GUITION_JC8012P4A1C)
// The mixer a full-screen pane becomes (#1276, #1277): the desk, its banks, what may be asked, and what is only read.
void check_mixer()
{
    using namespace mixer;
    const char *json =
        R"({"type":"mixer","ref":"01a117c8a7c47c70","name":"FOH","access":"full","can":{"name":8,"colours":["off","red","plaid"],"send":true,)"
        R"("sends":true,"assign":true,"preamp":true,"channel":true,"scenes":500,"meters":"dbfs"},"connected":true,"notice":"","scene":3,"scene_name":"Walk in",)"
        R"("strips":[["in1","Lead","red",-0.5,true],["in17","Keys",null,null,null],["smix3","Band",null,-90,false],["dca1","All",null,0,false],["mgrp2","Drums",null,null,true]]})";
    static Desk d;
    CHECK(parse_desk(&d, json, strlen(json)) && d.known && d.connected && d.mix && d.full && d.count == 5);
    CHECK(d.scene == 3 && strcmp(d.scene_name, "Walk in") == 0 && d.can.name == 8 && d.can.full_scale && d.can.colours == 2);
    CHECK(d.strips[0].has_db && d.strips[0].db10 == -5 && d.strips[0].mute == desk_mute::muted && d.strips[0].colour == 0xD64545);
    CHECK(!d.strips[1].has_db && d.strips[1].mute == desk_mute::unknown && d.strips[1].colour == 0);
    for (size_t n = 0; n < strlen(json); ++n) {
        CHECK(!parse_desk(&d, json, n) && !d.known);   // a cut event is no desk
    }
    const char *odd = R"({"type":"mixer","connected":true,"strips":[["in1x","Lead",null,0,false]]})";
    CHECK(!parse_desk(&d, odd, strlen(odd)) && d.count == 0);
    const char *viewer = R"({"type":"mixer","access":"monitor","connected":true,"strips":[]})";
    CHECK(parse_desk(&d, viewer, strlen(viewer)) && !d.mix && !d.full && d.can.scenes == 0 && !d.can.meters);

    CHECK(strip_number("in12") == 12 && strip_number("smtx20") == 20 && strip_number("in0") == 0 && strip_number("in") == 0 &&
          strip_number("in1;") == 0 && strip_number("vca1") == 0 && strip_number("in1234") == 0);
    CHECK(strip_layer("in1") == 0 && strip_layer("sgrp1") == 1 && strip_layer("smix1") == 2 && strip_layer("fxr1") == 3 &&
          strip_layer("smtx1") == 4 && strip_layer("main1") == 5 && strip_layer("dca1") == 6 && strip_layer("mgrp1") == 7 && strip_layer("x1") == -1);

    // The meters, in the strips' order.
    static Levels l;
    l.clear();
    const char *loud = R"({"type":"levels","db":[-20.5,null,0.0]})", *quiet = R"({"type":"levels","db":[-40,-10,-50]})";
    CHECK(parse_levels(&l, loud, strlen(loud), true, 1000) && l.count == 3 && l.now[0] == -205 && l.now[1] == kNoLevel);
    CHECK(clipped(l, 2, 1000) && !clipped(l, 0, 1000) && !clipped(l, 2, 1000 + kClipHoldMs));
    CHECK(parse_levels(&l, quiet, strlen(quiet), true, 1200) && l.now[0] == -400 && l.peak[0] == -205 && l.peak[1] == -100);
    CHECK(parse_levels(&l, quiet, strlen(quiet), true, 1001 + kPeakHoldMs) && l.peak[0] == -400);
    l.clear();
    CHECK(parse_levels(&l, loud, strlen(loud), false, 1000) && !clipped(l, 2, 1000));   // an unknown scale never says clip
    CHECK(meter_permille(kNoLevel) == 0 && meter_permille(-600) == 0 && meter_permille(-300) == 500 && meter_permille(10) == 1000);

    // Banks: kept as text, and moved from the form of a panel set up before pairing.
    Bank banks[kBanks], back[kBanks];
    CHECK(bank_add(&banks[0], "in17") && bank_add(&banks[0], "smix3") && bank_add(&banks[0], "dca9") && !bank_add(&banks[0], "in17") &&
          !bank_add(&banks[0], "nope1") && bank_add(&banks[2], "in1"));
    CHECK(bank_move(&banks[0], 2, -1) == 1 && bank_move(&banks[0], 0, -1) == 0);
    char text[kBanksText];
    banks_write(banks, text);
    CHECK(strcmp(text, "in17,dca9,smix3||in1|") == 0 && banks_read(text, back) && back[0].count == 3 && back[1].count == 0 &&
          strcmp(back[2].keys[0], "in1") == 0);
    for (const char *bad : {"", "in1", "in1||", "in1,|||", ",in1|||", "in1,in1|||", "x|||", "in1|||x", "in1||||"}) {
        CHECK(!banks_read(bad, back) && back[0].count == 3);
    }
    CHECK(parse_desk(&d, json, strlen(json)));
    int at[16], count = 0;
    CHECK(page_strips(d, banks, kLayers, 0, 16, at, &count) == 1 && count == 3 && at[0] == 1 && at[1] == -1 && at[2] == 2);
    CHECK(page_strips(d, banks, 0, 0, 1, at, &count) == 2 && count == 1 && at[0] == 0);
    CHECK(page_strips(d, banks, 0, 1, 1, at, &count) == 2 && count == 1 && at[0] == 1);
    CHECK(page_strips(d, banks, 3, 0, 16, at, &count) == 1 && count == 0);
    bank_remove(&banks[0], 0);
    CHECK(banks[0].count == 2 && strcmp(banks[0].keys[0], "dca9") == 0);
    const std::string form = "desk=desk1&port=8443&token=relay_x&a=17%2C1&b=&c=128";
    CHECK(banks_from_form(form.c_str(), back) && back[0].count == 2 && strcmp(back[0].keys[0], "in17") == 0 && back[1].count == 0 &&
          strcmp(back[2].keys[0], "in128") == 0);
    for (const char *more : {",128", ",129", ",", "x"}) {
        CHECK(!banks_from_form((form + more).c_str(), back));
    }
    Bank full;
    for (int i = 1; i <= kBankStrips; ++i) {
        char key[kKeyBytes];
        snprintf(key, sizeof key, "smtx%d", i);
        CHECK(bank_add(&full, key));
    }
    CHECK(!bank_add(&full, "in1"));
    for (Bank &b : banks) {
        b = full;
    }
    banks_write(banks, text);
    CHECK(banks_read(text, back) && back[2].count == kBankStrips);   // the longest there can be

    // What is asked carries what was shown, and what was not known is never changed.
    char out[256];
    Job j;
    j.action = Action::level;
    snprintf(j.strip, sizeof j.strip, "in17");
    j.value = -5;
    CHECK(job_json(j, out, sizeof out) == 0);
    j.was_has_db = true;
    j.was_db10 = -100;
    CHECK(job_json(j, out, sizeof out) > 0 && strcmp(out, R"(,"action":"level","strip":"in17","value":-0.5,"was":-10.0)") == 0);
    CHECK(!unmoved(j, d));
    snprintf(j.strip, sizeof j.strip, "in1");
    j.was_db10 = -5;
    CHECK(unmoved(j, d));
    j.value = 101;
    CHECK(job_json(j, out, sizeof out) == 0);
    j = Job();
    snprintf(j.strip, sizeof j.strip, "in1");
    CHECK(job_json(j, out, sizeof out) == 0);
    j.was_on = tri::on;
    CHECK(job_json(j, out, sizeof out) > 0 && strcmp(out, R"(,"action":"mute","strip":"in1","value":false,"was":true)") == 0 && unmoved(j, d));
    j.was_on = tri::off;
    CHECK(!unmoved(j, d));
    j.action = Action::send;
    j.on = true;
    j.value = -900;
    snprintf(j.to, sizeof j.to, "mix1");
    CHECK(job_json(j, out, sizeof out) == 0);   // Relay refuses a send that is on with no level
    j.value = -60;
    CHECK(job_json(j, out, sizeof out) > 0 && strstr(out, R"("to":"mix1","on":true,"db":-6.0,"was":{"on":false,"db":null})"));
    j = Job();
    j.action = Action::phantom;
    j.input = 4;
    CHECK(job_json(j, out, sizeof out) == 0 && risky(j.action) && needs_full(j.action));
    j.was_on = tri::off;
    j.on = true;
    CHECK(job_json(j, out, sizeof out) > 0 && strcmp(out, R"(,"action":"preamp","n":4,"value":{"phantom":true},"was":{"phantom":false},"confirm":true)") == 0);
    j.action = Action::name;
    j.input = 0;
    snprintf(j.strip, sizeof j.strip, "in4");
    snprintf(j.text, sizeof j.text, "a\"b");
    CHECK(job_json(j, out, sizeof out) == 0);
    CHECK(job_json(j, out, 8) == 0 && !needs_full(Action::send) && needs_full(Action::scene));

    // Pan, send pre or post, and groups.
    Job mix;
    snprintf(mix.strip, sizeof mix.strip, "in3");
    mix.action = Action::pan;
    mix.value = -4;
    CHECK(job_json(mix, out, sizeof out) > 0 && strcmp(out, R"(,"action":"pan","strip":"in3","value":-4,"was":0)") == 0 && needs_full(mix.action));
    mix.value = 38;
    CHECK(job_json(mix, out, sizeof out) == 0);
    mix.action = Action::pre;
    snprintf(mix.to, sizeof mix.to, "smix1");
    CHECK(job_json(mix, out, sizeof out) == 0);   // not known, so not changed
    mix.was_on = tri::off;
    mix.on = true;
    CHECK(job_json(mix, out, sizeof out) > 0 && strcmp(out, R"(,"action":"pre","strip":"in3","value":{"to":"smix1","on":true},"was":false)") == 0);
    mix.action = Action::group;
    snprintf(mix.to, sizeof mix.to, "grp2");
    CHECK(job_json(mix, out, sizeof out) > 0 && strcmp(out, R"(,"action":"group","strip":"in3","value":{"to":"grp2","on":true},"was":false)") == 0);
    static Channel seen;
    const char *routed = R"({"channel":3,"level":{"pan":-12},"grps":[1,10]})";
    CHECK(parse_channel(&seen, 3, routed, strlen(routed)) && seen.has_pan && seen.pan == -12 && seen.has_grps && seen.grps == (1u | 1u << 9));

    char req[768];
    const std::string id(32, 'a'), key(32, 'b');
    CHECK(request(req, sizeof req, "10.0.0.5", 8443, "sends", id.c_str(), key.c_str(), R"(,"to":"mix1")", "1.0.0") > 0);
    const char *body = strstr(req, "\r\n\r\n") + 4;
    char length[40];
    snprintf(length, sizeof length, "Content-Length: %u\r\n", static_cast<unsigned>(strlen(body)));
    CHECK(strncmp(req, "POST /mixer/_panel/sends HTTP/1.1\r\n", 35) == 0 && strstr(req, length) && strstr(body, R"("to":"mix1"})"));
    CHECK(request(req, sizeof req, "10.0.0.5", 8443, "wall", id.c_str(), "short", "", "1.0.0") == 0);
    CHECK(request(req, 100, "10.0.0.5", 8443, "wall", id.c_str(), key.c_str(), "", "1.0.0") == 0);

    auto state = [](const char *s) {
        char name[24];
        return read_state(s, strlen(s), name, sizeof name);
    };
    CHECK(state(R"({"state":"ok"})") == Phase::ok && state(R"({"state":"pair","name":"FOH"})") == Phase::pair &&
          state(R"({"state":"expired"})") == Phase::expired && state(R"({"state":"unpaired"})") == Phase::revoked &&
          state(R"({"state":"no_desk"})") == Phase::no_desk && state(R"({"state":"o)") == Phase::unreachable && state("[]") == Phase::unreachable);
    for (int p = 0; p <= static_cast<int>(Phase::not_offered); ++p) {
        const Phase phase = static_cast<Phase>(p);
        CHECK((phase_text(phase) == nullptr) == (phase == Phase::off || phase == Phase::ok));
    }

    // Sends and scenes.
    static Sends sends;
    const char *s = R"({"to":"mix1","name":"Wedge","sends":{"in1":{"on":true,"pre":null,"db":-6.5},"in2":{"on":false,"pre":true,"db":null}}})";
    CHECK(parse_sends(&sends, s, strlen(s), 7) && strcmp(sends.name, "Wedge") == 0 && sends.in[1].on == tri::on && sends.in[1].pre == tri::unknown &&
          sends.in[1].db10 == -65 && !sends.in[2].has_db && sends.in[2].pre == tri::on && sends.in[3].on == tri::unknown && sends.at == 7);
    CHECK(!parse_sends(&sends, s, strlen(s) - 1, 7) && sends.at == 0);
    static Scenes scenes;
    s = R"({"scene":1,"most":500,"scenes":[[1,"Walk in"],[2,null],["x","y"],[40,"Sermon"]]})";
    CHECK(parse_scenes(&scenes, s, strlen(s)) && scenes.count == 3 && scenes.most == 500 && scenes.list[1].name[0] == '\0' &&
          scenes.list[2].n == 40 && strcmp(scenes.list[2].name, "Sermon") == 0);

    // An input's processing: bypassed and unknown are told apart.
    static Channel c;
    s = R"({"channel":17,"source":"I/O Port 1 socket 34","socket":{"socket":"local","n":4},"preamp":{"gain":40.21,"pad":false,"phantom":true},)"
        R"("level":{"fader":-0.5,"muted":true,"main":true,"pan":-12,"meter":-41.5},"hpf":{"in":true,"hz":100,"slope":"18 dB"},"lpf":null,)"
        R"("gate":{"in":false,"type":"Gate","threshold":-30},"comp":{"in":true,"type":"Opto","read":false},"delay":{"in":false,"ms":0},)"
        R"("peq":{"in":false,"bands":[{"db":6,"hz":1000,"width":"1","type":"Bell","in":true},{"db":-3,"hz":8000,"width":"1","type":"HF shelf","in":false}]},)"
        R"("groups":["Band"],"dcas":[1,9],"mute_groups":null,"fx":[{"n":5,"db":-6}]})";
    CHECK(parse_channel(&c, 17, s, strlen(s)) && c.socket && c.gain10 == 402 && c.pad == tri::off && c.phantom == tri::on && c.main == tri::on);
    CHECK(c.has_dcas && c.dcas == 0x101 && !c.has_mutes && c.peq == tri::off && c.bands == 2);
    CHECK(strstr(c.page[0].values, "I/O Port 1 socket 34\n+40.2 dB\nOff\nOn\nNot known"));
    CHECK(strstr(c.page[1].values, "Bypassed\nGate\n-30.0 dB") && strstr(c.page[1].values, "In\nOpto\nRelay reads"));
    CHECK(strstr(c.page[2].values, "1.00 kHz, +6.0 dB, Bell, In") && strstr(c.page[2].values, "HF shelf, Bypassed"));
    CHECK(strstr(c.page[3].values, "In\n100 Hz\n18 dB\nNot known"));
    CHECK(strstr(c.page[4].values, "Assigned\nLeft 12\nBand\n1, 9\nNot known\n5"));
    for (const Page &p : c.page) {
        int names = 0, values = 0;
        for (const char *t = p.names; *t; ++t) {
            names += *t == '\n';
        }
        for (const char *t = p.values; *t; ++t) {
            values += *t == '\n';
        }
        CHECK(names == values);
    }
    CHECK(fabs(eq_gain(c, 1000) - 6) < 0.01 && fabs(eq_gain(c, 20)) < 0.1 && fabs(eq_gain(c, 15000)) < 0.1);
    c.band[1].in = true;
    CHECK(fabs(eq_gain(c, 20000) + 3) < 0.2);
    CHECK(!parse_channel(&c, 1, s, strlen(s)) && c.n == 0 && !parse_channel(&c, 17, s, strlen(s) - 1));
    CHECK(fabs(octaves_of("1/4") - 0.25) < 1e-9 && fabs(octaves_of("0.3") - 0.3) < 1e-9 && octaves_of("") == 1);

    CHECK(drag(0, -1000, 500) == 100 && drag(0, 1000, 500) == -600 && drag(-100, 50, 700) == -150 && drag(5, 3, 0) == 5);
}
#endif

void check_desk()
{
#if defined(RELAY_NATIVE_BOARD_GUITION_JC8012P4A1C)
    check_mixer();
#endif
    CHECK(kFeedWall == 14 && kFeedMics == 15 && kFeedLast >= kFeedMics);
    const char *pick = "0123456789abcdef:2";
    CHECK(desk_wall_pick_ok(pick) && !desk_wall_pick_ok("0123456789abcdef:9") && !desk_wall_pick_ok("0123456789abcde:1"));
    CHECK(feed_pick_make(kFeedWall, "nope").stream == kFeedNone);
    char req[400];
    CHECK(caption_request(req, sizeof req, "relay.local", 8000, kFeedWall, pick, 99, "0.9.0") > 0);
    CHECK(strstr(req, "GET /stream?stream=desk&view=wall&desk=0123456789abcdef&page=2 HTTP/1.1\r\n") == req);
    CHECK(caption_request(req, sizeof req, "relay.local", 8000, kFeedMics, "", 0, "0.9.0") > 0);
    CHECK(strstr(req, "GET /stream?stream=desk&view=mics HTTP/1.1\r\n") == req);
    CHECK(caption_request(req, sizeof req, "relay.local", 8000, kFeedWall, "x", 0, "0.9.0") == 0);

    const char *targets = R"({"type":"targets","desks":[{"ref":"0123456789abcdef","name":"FOH","pages":2},{"ref":"bad","name":"x","pages":1}]})";
    static desk_offers offers;
    desk_offers_parse(&offers, targets, strlen(targets));
    CHECK(offers.count == 1 && offers.desks[0].pages == 2);
    static feed_options menu;
    menu = feed_options();
    feed_options_add_desks(&menu, offers);
    CHECK(menu.count == 3 && menu.items[0].pick.stream == kFeedMics && strcmp(menu.items[2].label, "FOH wall 2") == 0);
    CHECK(feed_resolve(menu.items[2].pick, feed_options(), true).pick.stream == kFeedWall);

    const char *set = R"({"type":"set_feed","rev":5,"feeds":[{"stream":"wall","desk":"0123456789abcdef","page":2},{"stream":"mics"}]})";
    panel_event ev = panel_parse_event(set, strlen(set));
    CHECK(ev.kind == panel_message::set_feed && ev.feed.count == 2 && strcmp(ev.feed.feeds[0].lang, pick) == 0 &&
          ev.feed.feeds[1].stream == kFeedMics);

    static desk_state s, scratch;
    desk_clear(&s);
    const std::string wall =
        R"({"type":"desk","view":"wall","name":"FOH","connected":true,"scene":"Sunday","page":1,"pages":4,"strips":[{"n":1,"name":"Pastor","colour":"red","db":-10.5,"muted":null},{"n":2,"name":"","colour":null,"db":null,"muted":true}]})";
    CHECK(desk_apply(&s, &scratch, wall.c_str(), wall.size()) == desk_change::state);
    CHECK(desk_apply(&s, &scratch, wall.c_str(), wall.size()) == desk_change::same);
    CHECK(s.wall && s.connected && s.count == 2 && s.pages == 4 && s.tiles[0].db10 == -105 && s.tiles[0].colour != 0);
    CHECK(s.tiles[0].mute == desk_mute::unknown && s.tiles[1].mute == desk_mute::muted && !s.tiles[1].has_db);
    char db[10];
    desk_db_text(s.tiles[0], db, sizeof db);
    CHECK(strcmp(db, "-10.5") == 0);
    CHECK(desk_fader_permille(-600) == 0 && desk_fader_permille(100) == 1000);
    CHECK(desk_columns(true, 16, 1280, 700) == 8 && desk_columns(false, 3, 1280, 700) == 3 && desk_columns(true, 16, 800, 1200) == 4);

    const std::string mics = R"({"type":"desk","view":"mics","connected":true,"tiles":[{"n":"H1","who":"Ann","role":"Vocals","muted":false}]})";
    CHECK(desk_apply(&s, &scratch, mics.c_str(), mics.size()) == desk_change::state);
    CHECK(!s.wall && s.count == 1 && strcmp(s.tiles[0].num, "H1") == 0 && s.tiles[0].mute == desk_mute::live);
    const char *gone = R"({"type":"desk","view":"wall","gone":true})";
    CHECK(desk_apply(&s, &scratch, gone, strlen(gone)) == desk_change::state && desk_idle_text(s, false, false) != nullptr);
    CHECK(desk_apply(&s, &scratch, "{", 1) == desk_change::malformed);
}

void check_sound()
{
    CHECK(kFeedSound == 17 && kFeedLast >= kFeedSound);
    char req[400];
    CHECK(caption_request(req, sizeof req, "relay.local", 8000, kFeedSound, "", 99, "0.9.0") > 0);
    CHECK(strstr(req, "GET /stream?stream=status&sound=1 HTTP/1.1\r\n") == req);

    static feed_options menu;
    menu = feed_options();
    feed_options_add_sound(&menu, false);
    feed_options_add_sound(&menu, true);
    CHECK(menu.count == 1 && menu.items[0].pick.stream == kFeedSound && strcmp(menu.items[0].label, "Sound") == 0);
    CHECK(feed_resolve(menu.items[0].pick, feed_options(), true).pick.stream == kFeedSound);

    const char *set = R"({"type":"set_feed","rev":5,"feeds":[{"stream":"sound"}]})";
    panel_event ev = panel_parse_event(set, strlen(set));
    CHECK(ev.kind == panel_message::set_feed && ev.feed.feeds[0].stream == kFeedSound);

    auto db = [](const char *t) { return sound_read_db(t, t + strlen(t)); };
    CHECK(db("72.4") == 72 && db("72.5") == 73 && db("-18.6") == -19 && db("null") == kSoundNone && db("123456") == 999);

    static sound_state s, scratch;
    std::string bands;
    for (int i = 0; i < kSoundBands; ++i) {
        bands += (i ? ",70" : "70");
    }
    const std::string room = R"("state":"ok","kind":"room","calibrated":true,"warn_db":85,"limit_db":95,"a_slow":72.4,"c_slow":80.1,"leq_a":71.0,"bands":[)" + bands + "]";
    const std::string msg = R"({"type":"status","sound":{)" + room + R"(,"sources":{"m1":{"label":"Room",)" + room +
                            R"(},"x":{"label":"Tool","state":"no_input","calibrated":true,"kind":"room"}}}})";
    CHECK(sound_apply(&s, &scratch, msg.c_str(), msg.size()) == sound_change::state);
    CHECK(sound_apply(&s, &scratch, msg.c_str(), msg.size()) == sound_change::same);
    CHECK(s.count == 2 && s.head == 0 && strcmp(s.items[0].id, "m1") == 0 && strcmp(s.items[0].label, "Room") == 0);
    CHECK(s.items[0].a == 72 && s.items[0].c == 80 && s.items[0].leq == 71 && s.items[0].has_bands && s.items[0].bands[30] == 70);
    CHECK(!s.items[1].ok && s.items[1].a == kSoundNone && s.items[1].warn == 85 && s.items[1].limit == 95);
    CHECK(sound_index(s, "") == 0 && sound_index(s, "x") == 1 && sound_index(s, "gone") == 0);
    CHECK(sound_is_spl(s.items[0]) && sound_level_of(s.items[0], 84) == sound_level::ok &&
          sound_level_of(s.items[0], 85) == sound_level::warn && sound_level_of(s.items[0], 95) == sound_level::over);
    CHECK(sound_note(s.items[0])[0] == '\0' && strstr(sound_note(s.items[1]), "No signal") != nullptr);

    // Not calibrated, or the stream mix: never called SPL, never coloured.
    const std::string raw = R"({"type":"status","sound":{"state":"ok","kind":"mix","calibrated":false,"a_slow":-20.0}})";
    CHECK(sound_apply(&s, &scratch, raw.c_str(), raw.size()) == sound_change::state);
    CHECK(s.count == 1 && s.items[0].a == -20 && !s.items[0].has_bands && !sound_is_spl(s.items[0]));
    CHECK(sound_level_of(s.items[0], 120) == sound_level::plain && sound_bar_permille(-20) == 0 && sound_bar_permille(200) == 1000);

    const char *off = R"({"type":"status","running":false})";
    CHECK(sound_apply(&s, &scratch, off, strlen(off)) == sound_change::state && s.count == 0);
    CHECK(strstr(sound_idle_text(s, false, false), "No sound meter") != nullptr);
    CHECK(sound_apply(&s, &scratch, "{", 1) == sound_change::malformed);
}

// A tap keeps its own pane, all four of the 10.1" panel's, and one the board lacks is dropped (#1047).
static void check_pane_tag()
{
    for (int pane = 0; pane < 4; ++pane) {
        for (const int index : {0, 1, 255, 999, 1000}) {
            const intptr_t tag = pane_tag(pane, index);
            CHECK(pane_tag_pane(tag, 4) == pane && pane_tag_index(tag) == index);
        }
    }
    CHECK(pane_tag_pane(pane_tag(2, 0), 2) == -1 && pane_tag_pane(pane_tag(4, 0), 4) == -1);
    CHECK(pane_tag_pane(-1, 4) == -1 && pane_tag_pane(pane_tag(kFeedPanes - 1, 0)) == kFeedPanes - 1);
}

int main()
{
    check_pane_tag();
    check_sound();
    check_desk();
    check_layout();
    check_stage();
    check_headset();
    check_chime();
    check_talk();
    check_intercom();
    check_panel_constants();
    check_board_pins();
    check_panel_timing();
    check_backlight();
    check_rgb565();
    check_rotation();
    check_settings_defaults();
    check_settings_decode();
    check_settings_text();
    check_panel_id();
    check_small_rules();
    check_wifi_policy();
    check_glyphs();
    check_test_screen_bars_and_border();
    check_test_screen_marker_title_version();
    check_text_clipping();
    check_strip_schedule();
    check_mirror_180();
    check_ipv4_parse();
    check_ipv4_mask_and_hosts();
    check_static_ip_rules();
    check_ssid_and_password();
    check_relay_address();
    check_discovery();
    check_setup_form();
    check_form_codecs();
    check_passphrase();
    check_ssid_for_mac();
    check_setup_ssid_name();
    check_setup_peers();
    check_setup_wifi_qr();
    check_setup_dns();
    check_failure_reasons();
    check_origin_for_setup();
    check_setup_page();
    check_button_hold();
    check_touch();
    check_caption_fold();
    check_caption_json();
    check_caption_http();
    check_caption_sse();
    check_caption_buffer();
    check_caption_feed();
    check_caption_connection();
    check_caption_view();
    check_feed_options();
    check_feed_resolve();
    check_feed_panes();
    check_targets_request();
    check_settings_split_and_v1();
    check_panel_link();
    check_lock();
    check_service();
    check_service_control();
    check_alerts();
    check_propresenter();
    check_status();
    check_clock();
    check_surface();
    check_button_pages();
    check_tally();
    check_room_offers();
    check_paging();
    check_signage();
    check_video();
    check_update();

    if (g_failures != 0) {
        fprintf(stderr, "%d check(s) failed\n", g_failures);
        return 1;
    }
    printf("ok\n");
    return 0;
}
