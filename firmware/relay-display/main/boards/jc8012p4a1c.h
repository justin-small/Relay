#pragma once

// An application slot in `partitions.jc8012p4a1c.csv`: the largest update this board can take.
#define RELAY_APP_SLOT_BYTES 0x600000u

#include <cstdint>

// The Guition JC8012P4A1C (JC8012P4A1C_I_W_Y): an ESP32-P4 (32 MB PSRAM in the package, 16 MB flash) driving a
// 10.1" 800 x 1280 panel over two-lane MIPI-DSI, with Wi-Fi from an ESP32-C6 beside it. `config.h` includes this
// file when the build is for this board, and nothing else includes it. `board_dsi_jd9365.cpp` is the driver that
// reads the panel's values.
//
// The values are Guition's, from the schematic (JC8012P4A1) and the board support package in their
// `lvgl_demo_v9` for the "new panel" (marked V2 on the case label). README.md, "Boards", lists what a board on
// the desk still has to confirm.

#define RELAY_BOARD_NAME "Guition JC8012P4A1C"
// The board's short name: the build directory's and the sdkconfig file's (`sdkconfig.board.<this>`).
#define RELAY_BOARD_ID "guition-jc8012p4a1c"

// The UI scale (`ui_scale.h`): this glass has smaller pixels than the CrowPanel's, so 75% is about the same
// size on the wall as 65% there.
#define RELAY_UI_SCALE_PCT 75

// ---------------------------------------------------------------------------
// The panel
//
// **The glass is portrait: 800 wide and 1280 tall, as the JD9365 scans it.** A panel on a wall is turned a
// quarter (`CONFIG_RELAY_ROTATION_DEG` is 90 for this board), and `display.cpp` makes that turn.
// ---------------------------------------------------------------------------

constexpr int kLcdWidth = 800;
constexpr int kLcdHeight = 1280;

// The DSI driver has no mirror, so `display.cpp` makes the 180 degree turn, as it does for the emulator.
constexpr bool kPanelTurnsInSoftware = true;

// MIPI-DSI: two data lanes at 1.5 Gbit/s each. The bus has no GPIO numbers to give: its pads are the chip's own.
constexpr int kDsiLanes = 2;
constexpr uint32_t kDsiLaneMbps = 1500;

// The DSI pads are powered from the chip's own regulator: channel 3 (LDO_VO3, wired to VDD_MIPI_DPHY) at 2.5 V.
// Without it the bus stays in "no power" and the panel is dark.
constexpr int kDsiPhyLdoChannel = 3;
constexpr int kDsiPhyLdoMillivolts = 2500;

// The video timing: a 70 MHz pixel clock over 880 x 1324 clocks, about 60 frames a second.
constexpr int kDpiClockMhz = 70;
constexpr int kHsyncPulse = 20;
constexpr int kHsyncBack = 20;
constexpr int kHsyncFront = 40;
constexpr int kVsyncPulse = 4;
constexpr int kVsyncBack = 10;
constexpr int kVsyncFront = 30;

constexpr int kPinLcdReset = 27;

// ---------------------------------------------------------------------------
// The backlight: a PWM pin (LCD_PWM, into the MP3202's enable), high for on, at 20 kHz with ten bits of duty.
// This firmware only uses full and off.
// ---------------------------------------------------------------------------

constexpr int kPinBacklight = 23;
constexpr uint32_t kBacklightPwmHz = 20000;
constexpr uint32_t kBacklightDutyMax = 1023;

// **GPIO35 is the BOOT button, active low** (SW3 on BOOTMODE). Read only after the ROM has sampled it at reset.
constexpr int kPinBoot = 35;
// The ESP32-C6's enable line, the radio's reset (`esp_hosted` drives it). Held low while the panel is off.
constexpr int kPinRadioReset = 54;

// ---------------------------------------------------------------------------
// The board's I2C bus (`board_i2c.cpp`): the touch controller, and the audio codec (push to talk).
// ---------------------------------------------------------------------------

constexpr int kPinI2cSda = 7;
constexpr int kPinI2cScl = 8;
constexpr uint32_t kI2cSpeedHz = 400000;

// The ES8311's I2S lines (#827); DIN is the codec's output, the microphone, and DOUT its input, the speaker's
// sound (the intercom). The speaker's amplifier is PA_CTRL.
constexpr int kPinI2sMclk = 13;
constexpr int kPinI2sBclk = 12;
constexpr int kPinI2sWs = 10;
constexpr int kPinI2sDin = 11;
constexpr int kPinI2sDout = 9;
constexpr int kPinSpeakerAmp = 20;

// ---------------------------------------------------------------------------
// Touch: a Silead GSL3680 at 0x40, which is loaded with its program at every boot. The component
// `guition-jc/esp_lcd_touch_gsl3680` (`idf_component.yml`) carries that program and turns the controller's numbers
// into positions on the glass; the board says only the pins and which way it is mirrored.
// ---------------------------------------------------------------------------

#define RELAY_TOUCH_GSL3680 1

constexpr int kPinTouchReset = 22;
constexpr int kPinTouchInt = 21;
constexpr bool kTouchMirrorX = true;
constexpr bool kTouchMirrorY = false;

// ---------------------------------------------------------------------------
// Wi-Fi is not this chip's: the ESP32-P4 has no radio. The ESP32-C6 on the board is the radio, reached over SDIO
// by `esp_hosted`, and `esp_wifi_remote` gives the application the same `esp_wifi` calls `net.cpp` already makes.
// The schematic's SDIO pins (GPIO14-19, reset GPIO54) are esp_hosted's defaults, so there are none to name here.
// ---------------------------------------------------------------------------
