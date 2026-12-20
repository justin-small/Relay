// The BOOT button: off and on, the setup network, and the factory reset. `button_policy.h` decides what a
// press means by how long it is held, and this file says it on the screen and does it.
//
// **"Off" is a restart into a state that starts nothing.** The backlight stays dark, the screen controller,
// the radio chip (Wi-Fi and Bluetooth) and the speaker's amplifier are held off, and the only thing running
// is a loop that reads the button and the touch screen. A press of either restarts the panel as usual. It is
// not deep sleep: the ESP32-P4
// wakes from deep sleep only on GPIO0-15, and BOOT is GPIO35. Taking the power away also turns it on again:
// the flag is in RAM that only a software restart keeps.
//
// **A configured board still never opens its setup network unattended.** A held button is a person at the
// device, and it is the only trigger here that does not come from a timer or from the network.

#include "button.h"

#include <atomic>
#include <cstdio>

#include "button_policy.h"
#include "config.h"
#include "driver/gpio.h"
#include "esp_attr.h"
#include "esp_check.h"
#include "esp_err.h"
#include "esp_log.h"
#include "esp_ota_ops.h"
#include "esp_system.h"
#include "esp_timer.h"
#include "freertos/FreeRTOS.h"
#include "freertos/task.h"
#include "lvgl.h"
#include "provision.h"
#include "screen.h"
#include "sdkconfig.h"
#include "settings.h"
#include "touch.h"
#include "ui_fonts.h"
#include "ui_scale.h"

// Off and on is the JC8012P4A1C's. The CrowPanel is frozen, and its short press stays nothing.
#if CONFIG_RELAY_BOARD_GUITION_JC8012P4A1C
#define RELAY_BUTTON_OFF 1
#else
#define RELAY_BUTTON_OFF 0
#endif

namespace {

const char *TAG = "button";

// What the Settings page asked for, for the task to do.
enum class Request { none, off, factory_reset };
std::atomic<Request> s_request{Request::none};

// Sampled every 20 ms, so the 50 ms debounce is about three samples and a hold is timed to within one sample.
constexpr int kSamplePeriodMs = 20;

// The setup network's start-up (`provision_open_setup`) and the warning's LVGL objects both run on it.
constexpr uint32_t kStackBytes = 6144;

// Below the serial console (3). Nothing waits on this task, and a press is a person's, not a deadline.
constexpr UBaseType_t kPriority = 2;

// The warning comes up after this long, so a tap to turn the panel off flashes nothing.
constexpr int64_t kWarnAfterMs = 1000;

// How long "Erasing" is on the glass before the erase and the restart.
constexpr int kErasingShownMs = 1500;

// **The emulator's board has no button**, and an unconnected pin reads low: read there, it would be held down from
// boot. So the pin is neither set up nor read under it.
esp_err_t button_pin()
{
#if CONFIG_RELAY_QEMU
    return ESP_OK;
#endif
    gpio_config_t cfg = {};
    cfg.pin_bit_mask = 1ULL << kPinBoot;
    cfg.mode = GPIO_MODE_INPUT;
    // The internal pull-up holds the level high while the button is up. It is harmless beside one the board has.
    cfg.pull_up_en = GPIO_PULLUP_ENABLE;
    cfg.pull_down_en = GPIO_PULLDOWN_DISABLE;
    cfg.intr_type = GPIO_INTR_DISABLE;
    return gpio_config(&cfg);
}

// Active low: the pin reads 0 while the button is down.
bool button_down()
{
#if CONFIG_RELAY_QEMU
    return false;
#else
    return gpio_get_level(static_cast<gpio_num_t>(kPinBoot)) == 0;
#endif
}

#if RELAY_BUTTON_OFF
constexpr uint32_t kOffMagic = 0x0FF0CAFE;
RTC_NOINIT_ATTR uint32_t s_off;

[[maybe_unused]] void hold_low(int pin)  // the emulator has no off state
{
    const gpio_num_t n = static_cast<gpio_num_t>(pin);
    gpio_reset_pin(n);
    gpio_set_direction(n, GPIO_MODE_OUTPUT);
    gpio_set_level(n, 0);
}

void turn_off()
{
    // A new image on approval is rolled back by a restart, so it is left to prove itself first.
    esp_ota_img_states_t state = ESP_OTA_IMG_UNDEFINED;
    if (esp_ota_get_state_partition(esp_ota_get_running_partition(), &state) == ESP_OK &&
        state == ESP_OTA_IMG_PENDING_VERIFY) {
        ESP_LOGW(TAG, "not turning off: a firmware update is still being checked");
        return;
    }
    ESP_LOGW(TAG, "turning off; tap the screen or press BOOT to turn on");
    s_off = kOffMagic;
    esp_restart();
}
#endif

struct Warning {
    lv_obj_t *overlay = nullptr;
    lv_obj_t *title = nullptr;
    lv_obj_t *detail = nullptr;
};

lv_obj_t *warning_line(lv_obj_t *parent, const lv_font_t *font)
{
    lv_obj_t *l = lv_label_create(parent);
    lv_obj_set_width(l, lv_pct(100));
    lv_obj_set_style_text_font(l, font, 0);
    lv_obj_set_style_text_color(l, lv_color_white(), 0);
    lv_obj_set_style_text_align(l, LV_TEXT_ALIGN_CENTER, 0);
    lv_label_set_long_mode(l, LV_LABEL_LONG_WRAP);
    return l;
}

// Over everything, alerts included: what letting go now does. `red` once holding on leads to the reset.
void warn(Warning &w, const char *title, const char *detail, bool red)
{
    screen_lock();
    if (w.overlay == nullptr) {
        lv_obj_t *o = lv_obj_create(lv_layer_top());
        lv_obj_remove_style_all(o);
        lv_obj_set_size(o, lv_pct(100), lv_pct(100));
        lv_obj_set_style_bg_opa(o, LV_OPA_COVER, 0);
        lv_obj_add_flag(o, LV_OBJ_FLAG_CLICKABLE);  // touches stop here
        lv_obj_set_flex_flow(o, LV_FLEX_FLOW_COLUMN);
        lv_obj_set_flex_align(o, LV_FLEX_ALIGN_CENTER, LV_FLEX_ALIGN_CENTER, LV_FLEX_ALIGN_CENTER);
        lv_obj_set_style_pad_all(o, ui_px(24), 0);
        lv_obj_set_style_pad_row(o, ui_px(24), 0);
        w.title = warning_line(o, &RELAY_UI_FONT_ALERT);
        w.detail = warning_line(o, &RELAY_UI_FONT_LARGE);
        w.overlay = o;
    }
    lv_obj_set_style_bg_color(w.overlay, lv_color_hex(red ? 0x8B0000 : 0x101010), 0);
    lv_label_set_text(w.title, title);
    lv_label_set_text(w.detail, detail);
    lv_obj_move_foreground(w.overlay);
    screen_unlock();
}

void warn_clear(Warning &w)
{
    if (w.overlay == nullptr) {
        return;
    }
    screen_lock();
    lv_obj_delete(w.overlay);
    w = Warning{};
    screen_unlock();
}

// The warning for a press held `held` ms, redrawn only when what it says changes.
void warn_for(Warning &w, int64_t held, int &shown)
{
    int now = -1;  // nothing; 0 the off stage; else the seconds left before the reset
    if (held >= button::kRecoverHoldMs) {
        now = static_cast<int>((button::kFactoryResetHoldMs - held + 999) / 1000);
    } else if (held >= kWarnAfterMs) {
        now = 0;
    }
    if (now == shown) {
        return;
    }
    shown = now;
    if (now < 0) {
        warn_clear(w);
    } else if (now == 0) {
        warn(w, RELAY_BUTTON_OFF ? "Let go to turn off" : "Keep holding", "Hold on for Wi-Fi setup", false);
    } else {
        char detail[64];
        snprintf(detail, sizeof detail, "Keep holding to erase all settings: %d", now);
        warn(w, "Let go for Wi-Fi setup", detail, true);
    }
}

// Comes back only if the erase failed, with the screen saying so.
void erase_all(Warning &w)
{
    warn(w, "Erasing all settings", "The panel restarts by itself", true);
    vTaskDelay(pdMS_TO_TICKS(kErasingShownMs));
    const esp_err_t err = settings_factory_reset();
    if (err == ESP_OK) {
        esp_restart();
    }
    // Restarting anyway would boot on whatever half of the storage survived.
    ESP_LOGE(TAG, "factory reset failed (%s); not restarting", esp_err_to_name(err));
    warn(w, "Reset failed", "Unplug the panel and try again", true);
}

void button_task(void *)
{
    button::Hold hold;
    Warning warning;
    int shown = -1;
    bool was_down = false;
    ESP_LOGI(TAG, "watching BOOT on GPIO%d, %s now", kPinBoot, button_down() ? "down" : "up");
    for (;;) {
        const bool down = button_down();
        const int64_t now = esp_timer_get_time() / 1000;
        if (down != was_down) {
            was_down = down;
            ESP_LOGI(TAG, "BOOT %s", down ? "down" : "up");
        }
        const button::Event event = hold.sample(now, down);
        if (event == button::Event::factory_reset) {
            ESP_LOGW(TAG, "BOOT held 15 s: factory reset");
            erase_all(warning);
        } else {
            // The reset's words stay up if it failed: `held_ms` is -1 after it, and `shown` is left alone.
            const int64_t held = hold.held_ms(now);
            if (held >= 0 || event != button::Event::none || !down) {
                warn_for(warning, held, shown);
            }
        }
        if (event == button::Event::recover) {
            ESP_LOGW(TAG, "BOOT held 5 s: opening the setup network");
            // The same call as `recover` on the console; `provision_open_setup` serialises the two.
            provision_open_setup(true);
        }
#if RELAY_BUTTON_OFF
        if (event == button::Event::power) {
            turn_off();
        }
#endif
        switch (s_request.exchange(Request::none)) {
        case Request::off:
#if RELAY_BUTTON_OFF
            turn_off();
#endif
            break;
        case Request::factory_reset:
            ESP_LOGW(TAG, "factory reset from the Settings page");
            erase_all(warning);
            break;
        case Request::none:
            break;
        }
        vTaskDelay(pdMS_TO_TICKS(kSamplePeriodMs));
    }
}

}  // namespace

void button_request_off()
{
    s_request = Request::off;
}

void button_request_factory_reset()
{
    s_request = Request::factory_reset;
}

void button_stay_off()
{
// The emulator has nothing that could wake it, so there "off" is just the restart.
#if RELAY_BUTTON_OFF && !CONFIG_RELAY_QEMU
    // Only a restart this file asked for. After a power cut or the RESET button the word is noise or stale.
    const bool off = s_off == kOffMagic && esp_reset_reason() == ESP_RST_SW;
    s_off = 0;
    if (!off || button_pin() != ESP_OK) {
        return;
    }
    hold_low(kPinLcdReset);
    hold_low(kPinSpeakerAmp);
    hold_low(kPinRadioReset);
    // Kept from here on, so a restart from anywhere else leaves the panel off.
    s_off = kOffMagic;
    const bool touch = touch_wake_start() == ESP_OK;
    ESP_LOGW(TAG, "off: %s BOOT to turn on", touch ? "tap the screen or press" : "press");
    button::Hold hold;
    // A tap counts as a press of the button: it wakes on letting go, and one already down at the start does not.
    while (hold.sample(esp_timer_get_time() / 1000, button_down() || (touch && touch_wake_pressed())) ==
           button::Event::none) {
        vTaskDelay(pdMS_TO_TICKS(kSamplePeriodMs));
    }
    s_off = 0;
    ESP_LOGW(TAG, "turning on");
    esp_restart();
#endif
}

esp_err_t button_start()
{
    ESP_RETURN_ON_ERROR(button_pin(), TAG, "BOOT pin");
    if (xTaskCreate(button_task, "button", kStackBytes, nullptr, kPriority, nullptr) != pdPASS) {
        return ESP_ERR_NO_MEM;
    }
    return ESP_OK;
}
