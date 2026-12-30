#include "touch.h"

#include <cstring>
#include <initializer_list>

#include "board_i2c.h"
#include "config.h"
#include "esp_log.h"
#include "freertos/FreeRTOS.h"
#include "lvgl.h"
#include "screen.h"
#include "sdkconfig.h"

#if defined(RELAY_TOUCH_GSL3680) && !CONFIG_RELAY_QEMU
#include "esp_check.h"
#include "esp_lcd_panel_io.h"
#include "esp_lcd_panel_io_interface.h"
#include "freertos/task.h"
#include "esp_lcd_touch_gsl3680.h"
#endif

namespace {

const char *TAG = "touch";

int s_rotation_deg = 0;
touch_source *s_source = nullptr;

// What LVGL is told between reads. LVGL polls on its own timer and wants a state every time, so
// the last known one is kept for the polls that find nothing new, and for a read that failed: a
// failed read lifts the finger, because a press that never ends would hold a button down forever.
touch_raw s_last = {};

void read_cb(lv_indev_t *, lv_indev_data_t *data)
{
    touch_report report = touch_report::none;
    touch_raw raw = s_last;
    if (s_source == nullptr || s_source->read(&report, &raw) != ESP_OK) {
        raw.pressed = false;
        report = touch_report::released;
    }
    if (report != touch_report::none) {
        const bool changed = raw.pressed != s_last.pressed;
        s_last = raw;
        if (changed) {
            // Down and up only, not every sample of a drag. Quiet on the board, where a person is
            // using the screen; the emulator suite reads these lines.
#if CONFIG_RELAY_QEMU
            ESP_LOGI(TAG, "pointer %s at (%d, %d)", raw.pressed ? "down" : "up",
                     touch_logical_x(raw.x, raw.y, s_rotation_deg), touch_logical_y(raw.x, raw.y, s_rotation_deg));
#else
            ESP_LOGD(TAG, "pointer %s", raw.pressed ? "down" : "up");
#endif
        }
    }
    data->point.x = touch_logical_x(s_last.x, s_last.y, s_rotation_deg);
    data->point.y = touch_logical_y(s_last.x, s_last.y, s_rotation_deg);
    data->state = s_last.pressed ? LV_INDEV_STATE_PRESSED : LV_INDEV_STATE_RELEASED;
}

esp_err_t register_pointer()
{
    lv_indev_t *indev = lv_indev_create();
    if (indev == nullptr) {
        return ESP_ERR_NO_MEM;
    }
    lv_indev_set_type(indev, LV_INDEV_TYPE_POINTER);
    lv_indev_set_read_cb(indev, read_cb);
    return ESP_OK;
}

#if CONFIG_RELAY_QEMU

// The emulator's finger: set from the console task and read by LVGL's task, so the pair is
// guarded. A report is `pressed` or `released` once per change and `none` after that, as the
// controller's ready bit behaves.
portMUX_TYPE s_inject_lock = portMUX_INITIALIZER_UNLOCKED;
touch_raw s_inject = {};
bool s_inject_fresh = false;

class injected_touch : public touch_source {
public:
    esp_err_t read(touch_report *report, touch_raw *out) override
    {
        taskENTER_CRITICAL(&s_inject_lock);
        const bool fresh = s_inject_fresh;
        const touch_raw now = s_inject;
        s_inject_fresh = false;
        taskEXIT_CRITICAL(&s_inject_lock);
        if (!fresh) {
            *report = touch_report::none;
            return ESP_OK;
        }
        *out = now;
        *report = now.pressed ? touch_report::pressed : touch_report::released;
        return ESP_OK;
    }
};

injected_touch s_injected;

#elif defined(RELAY_TOUCH_GSL3680)

// The Silead GSL3680, through its component (`idf_component.yml`), which loads the controller's program at
// every boot, scales its numbers to the glass and smooths a moving finger.

// The component's own writes, kept so each can be tried again (see `begin`).
esp_err_t (*s_gsl3680_tx)(esp_lcd_panel_io_t *, int, const void *, size_t) = nullptr;
constexpr int kGsl3680WriteTries = 20;

esp_err_t gsl3680_tx_retry(esp_lcd_panel_io_t *io, int reg, const void *data, size_t size)
{
    esp_err_t err = s_gsl3680_tx(io, reg, data, size);
    int tries = 1;
    for (; err != ESP_OK && tries < kGsl3680WriteTries; ++tries) {
        // At 100 Hz a 5 ms delay rounds down to zero. Back off only on a
        // failed write. One extra tick guarantees at least 10 ms even when
        // the next tick arrives immediately.
        vTaskDelay(pdMS_TO_TICKS(10) + 1);
        err = s_gsl3680_tx(io, reg, data, size);
    }
    if (tries > 1) {
        ESP_LOGW(TAG, "gsl3680: write 0x%02x took %d tries: %s", reg, tries, esp_err_to_name(err));
    }
    return err;
}

class gsl3680_touch : public touch_source {
public:
    esp_err_t begin()
    {
        i2c_master_bus_handle_t bus = board_i2c_init();
        if (bus == nullptr) {
            return ESP_ERR_INVALID_STATE;
        }
        // 8-bit registers with no control byte, at the component's own bus speed.
        esp_lcd_panel_io_i2c_config_t io_config = {};
        io_config.dev_addr = ESP_LCD_TOUCH_IO_I2C_GSL3680_ADDRESS;
        io_config.control_phase_bytes = 1;
        io_config.lcd_cmd_bits = 8;
        io_config.lcd_param_bits = 8;
        io_config.flags.disable_control_phase = 1;
        io_config.scl_speed_hz = 100000;
        esp_lcd_panel_io_handle_t io = nullptr;
        ESP_RETURN_ON_ERROR(esp_lcd_new_panel_io_i2c(bus, &io_config, &io), TAG, "gsl3680 io");

        esp_lcd_touch_config_t config = {};
        config.x_max = kLcdWidth;
        config.y_max = kLcdHeight;
        config.rst_gpio_num = static_cast<gpio_num_t>(kPinTouchReset);
        config.int_gpio_num = static_cast<gpio_num_t>(kPinTouchInt);
        config.flags.mirror_x = kTouchMirrorX;
        config.flags.mirror_y = kTouchMirrorY;
        // On the board the controller sometimes does not answer a write while it starts, and the component gives
        // up at the first one, so each write is sent again for a while.
        s_gsl3680_tx = io->tx_param;
        io->tx_param = gsl3680_tx_retry;
        const esp_err_t err = esp_lcd_touch_new_i2c_gsl3680(io, &config, &handle_);
        if (err != ESP_OK) {
            ESP_LOGW(TAG, "gsl3680: did not start (%s); the screen shows captions without touch", esp_err_to_name(err));
            esp_lcd_panel_io_del(io);
            return err;
        }
        ESP_LOGI(TAG, "gsl3680: loaded");
        return ESP_OK;
    }

    esp_err_t read(touch_report *report, touch_raw *out) override
    {
        ESP_RETURN_ON_ERROR(esp_lcd_touch_read_data(handle_), TAG, "gsl3680 read");
        esp_lcd_touch_point_data_t point = {};
        uint8_t count = 0;
        ESP_RETURN_ON_ERROR(esp_lcd_touch_get_data(handle_, &point, &count, 1), TAG, "gsl3680 points");
        out->pressed = count > 0;
        if (out->pressed) {
            out->x = point.x;
            out->y = point.y;
            if (!down_) {
                // Where on the glass the controller put it, for checking the board header's mirrors.
                ESP_LOGI(TAG, "gsl3680: press at glass (%d, %d)", out->x, out->y);
            }
        }
        down_ = out->pressed;
        *report = down_ ? touch_report::pressed : touch_report::released;
        return ESP_OK;
    }

private:
    esp_lcd_touch_handle_t handle_ = nullptr;
    bool down_ = false;
};

gsl3680_touch s_chip;
constexpr const char *kChipName = "gsl3680";

#else

class gt911_touch : public touch_source {
public:
    // Find the controller at either of its two addresses and read its product ID, so a bus that
    // answers with something else is not taken for it. Returns the reason when it is not found.
    esp_err_t begin()
    {
        i2c_master_bus_handle_t bus = board_i2c_init();
        if (bus == nullptr) {
            return ESP_ERR_INVALID_STATE;
        }
        // **Which address answers depends on the INT level when the controller left reset**, which
        // this firmware does not drive. Both are tried so the log says which this board has.
        for (const uint8_t addr : {kGt911AddrPrimary, kGt911AddrAlternate}) {
            if (i2c_master_probe(bus, addr, 50) != ESP_OK) {
                continue;
            }
            if (board_i2c_add_device(addr, &dev_) != ESP_OK) {
                return ESP_ERR_NO_MEM;
            }
            uint8_t id[4] = {};
            const esp_err_t err = read_reg(kGt911RegProductId, id, sizeof id);
            if (err != ESP_OK) {
                ESP_LOGW(TAG, "gt911: 0x%02x answered but its product ID could not be read (%s)", addr,
                         esp_err_to_name(err));
                return err;
            }
            // The ID is ASCII: the board's controller ("911", or "9271" on a board with a GT9271) and then
            // NULs. Anything else is some other device at this address.
            if (!gt911_id_matches(id)) {
                ESP_LOGW(TAG, "gt911: 0x%02x answered with ID %02x %02x %02x %02x, not a GT%s", addr, id[0], id[1],
                         id[2], id[3], kTouchProductId);
                return ESP_ERR_NOT_FOUND;
            }
            ESP_LOGI(TAG, "gt911: found at 0x%02x%s", addr, addr == kGt911AddrPrimary ? "" : " (the alternate address)");
            return ESP_OK;
        }
        ESP_LOGW(TAG, "gt911: no answer at 0x%02x or 0x%02x; the screen shows captions without touch",
                 kGt911AddrPrimary, kGt911AddrAlternate);
        return ESP_ERR_NOT_FOUND;
    }

    esp_err_t read(touch_report *report, touch_raw *out) override
    {
        uint8_t buf[kGt911ReadBytes] = {};
        esp_err_t err = read_reg(kGt911RegStatus, buf, sizeof buf);
        if (err != ESP_OK) {
            return err;
        }
        *report = gt911_decode(buf, out);
        if (buf[0] & 0x80) {
            // **The ready bit is cleared by writing the status register**, and the controller does not
            // produce its next report until it is. Done for every ready report, including the ones
            // that were ignored.
            const uint8_t clear[3] = {static_cast<uint8_t>(kGt911RegStatus >> 8),
                                      static_cast<uint8_t>(kGt911RegStatus & 0xFF), 0};
            err = i2c_master_transmit(dev_, clear, sizeof clear, 20);
            if (err != ESP_OK) {
                return err;
            }
        }
        return ESP_OK;
    }

private:
    esp_err_t read_reg(uint16_t reg, uint8_t *buf, size_t len)
    {
        const uint8_t addr[2] = {static_cast<uint8_t>(reg >> 8), static_cast<uint8_t>(reg & 0xFF)};
        return i2c_master_transmit_receive(dev_, addr, sizeof addr, buf, len, 20);
    }

    i2c_master_dev_handle_t dev_ = nullptr;
};

gt911_touch s_chip;
constexpr const char *kChipName = "gt911";

#endif

}  // namespace

esp_err_t touch_start(int rotation_deg)
{
    s_rotation_deg = rotation_deg;
#if CONFIG_RELAY_QEMU
    s_source = &s_injected;
    ESP_LOGI(TAG, "touch: emulator input, rotation %d", rotation_deg);
#else
    const esp_err_t found = s_chip.begin();
    if (found != ESP_OK) {
        return found;
    }
    s_source = &s_chip;
    ESP_LOGI(TAG, "touch: %s up, rotation %d", kChipName, rotation_deg);
#endif
    screen_lock();
    const esp_err_t err = register_pointer();
    screen_unlock();
    return err;
}

esp_err_t touch_wake_start()
{
#if CONFIG_RELAY_QEMU
    return ESP_ERR_NOT_SUPPORTED;
#else
    return s_chip.begin();
#endif
}

bool touch_wake_pressed()
{
#if CONFIG_RELAY_QEMU
    return false;
#else
    // The GT911 has nothing new between its reports, so the last answer stands.
    static bool down = false;
    touch_report report = touch_report::none;
    touch_raw raw = {};
    if (s_chip.read(&report, &raw) != ESP_OK) {
        down = false;
    } else if (report != touch_report::none) {
        down = report == touch_report::pressed;
    }
    return down;
#endif
}

void touch_inject(int x, int y, bool pressed)
{
#if CONFIG_RELAY_QEMU
    // The suite's finger is on the panel as it hangs on a wall (a quarter turn, 1280 x 800), the frame it reads
    // the screen in; the controller reports the portrait glass underneath.
    const int wx = touch_clamp(x, kLcdHeight - 1), wy = touch_clamp(y, kLcdWidth - 1);
    taskENTER_CRITICAL(&s_inject_lock);
    s_inject.pressed = pressed;
    s_inject.x = panel_physical_x(wx, wy, 90);
    s_inject.y = panel_physical_y(wx, wy, 90);
    s_inject_fresh = true;
    taskEXIT_CRITICAL(&s_inject_lock);
#else
    (void)x;
    (void)y;
    (void)pressed;
#endif
}
