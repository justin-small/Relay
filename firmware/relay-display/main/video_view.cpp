// Live video on the glass. `video_view.h` says what it shows.

#include "video_view.h"

#include <cstdio>
#include <cstdlib>
#include <cstring>

#include "caption_view_format.h"
#include "esp_log.h"
#include "pp_view_util.h"
#include "ui_fonts.h"

#if CONFIG_IDF_TARGET_ESP32P4
#include <unistd.h>

#include "captions.h"
#include "display.h"
#include "driver/jpeg_decode.h"
#include "esp_wifi.h"
#include "feeds.h"
#include "freertos/FreeRTOS.h"
#include "freertos/task.h"
#include "lwip/sockets.h"
#include "screen.h"
#endif

namespace {

const char *TAG = "view";

constexpr uint32_t kBgHex = 0x000000;
constexpr uint32_t kIdleHex = 0x5C5C5C;

lv_obj_t *s_idle = nullptr;

#if CONFIG_IDF_TARGET_ESP32P4

constexpr uint32_t kTapPauseMs = 10000;   // how long the ordinary picture stays after a tap
constexpr size_t kJpegBytes = 512 * 1024;
constexpr int kQuietReads = 5;            // one-second reads with nothing before the stream is given up
constexpr int kGlassW = 800;
constexpr int kGlassH = 1280;

enum class link : uint8_t { connecting, live, gone };

// All of this is read and written with the screen lock held.
bool s_want = false;       // a view is up and may play
bool s_allowed = false;    // nothing is over the screen
bool s_playing = false;    // the decoder has the glass
uint32_t s_gen = 0;        // bumped when the view or its source changes
char s_number[8] = {};
link s_link = link::connecting;
uint32_t s_pause_until = 0;
uint32_t s_frames = 0;
lv_obj_t *s_catch = nullptr;
TaskHandle_t s_task = nullptr;

// Give the screen back to LVGL, which draws all of it again.
void stop_playing()
{
    if (!s_playing) {
        return;
    }
    s_playing = false;
    display_video_end();
    if (s_catch != nullptr) {
        lv_obj_add_flag(s_catch, LV_OBJ_FLAG_HIDDEN);
    }
    lv_obj_invalidate(lv_screen_active());
}

void on_tap(lv_event_t *)
{
    s_pause_until = lv_tick_get() + kTapPauseMs;
    stop_playing();
}

bool still(uint32_t gen)
{
    screen_lock();
    const bool yes = s_want && gen == s_gen;
    screen_unlock();
    return yes;
}

// All `n` bytes, or false: the stream ended, stayed quiet, or is no longer wanted.
bool read_all(int fd, uint8_t *to, size_t n, uint32_t gen)
{
    int quiet = 0;
    while (n > 0) {
        const int got = recv(fd, to, n, 0);
        if (got > 0) {
            to += got;
            n -= got;
            quiet = 0;
        } else if (got == 0 || (errno != EAGAIN && errno != EWOULDBLOCK) || ++quiet >= kQuietReads || !still(gen)) {
            return false;
        }
    }
    return true;
}

bool read_line(int fd, char *out, size_t cap, uint32_t gen)
{
    size_t n = 0;
    uint8_t c = 0;
    while (read_all(fd, &c, 1, gen)) {
        if (c == '\n') {
            out[n] = '\0';
            return true;
        }
        if (c != '\r' && n + 1 < cap) {
            out[n++] = static_cast<char>(c);
        }
    }
    return false;
}

void show(jpeg_decoder_handle_t dec, const uint8_t *jpeg, size_t n, uint32_t gen)
{
    screen_lock();
    jpeg_decode_picture_info_t info = {};
    if (s_want && s_allowed && gen == s_gen && jpeg_decoder_get_info(jpeg, n, &info) == ESP_OK &&
        static_cast<int>(info.width) == kGlassW && static_cast<int>(info.height) == kGlassH) {
        if (!s_playing) {
            display_video_begin();
            s_playing = true;
            lv_obj_remove_flag(s_catch, LV_OBJ_FLAG_HIDDEN);
        }
        auto *to = static_cast<uint8_t *>(display_video_buffer());
        jpeg_decode_cfg_t cfg = {};
        cfg.output_format = JPEG_DECODE_OUT_FORMAT_RGB565;
        cfg.rgb_order = JPEG_DEC_RGB_ELEMENT_ORDER_BGR;   // little-endian RGB565, as the panel scans it
        cfg.conv_std = JPEG_YUV_RGB_CONV_STD_BT601;
        uint32_t out = 0;
        if (to != nullptr &&
            jpeg_decoder_process(dec, &cfg, jpeg, n, to, kGlassW * kGlassH * 2, &out) == ESP_OK &&
            display_video_flip() == ESP_OK) {
            ++s_frames;
            s_link = link::live;
            // The bench reads the rate from this; a line every ten seconds.
            static uint32_t since = 0, counted = 0;
            const uint32_t now = lv_tick_get();
            if (now - since >= 10000) {
                ESP_LOGI(TAG, "video: %u frames in %u ms", static_cast<unsigned>(s_frames - counted),
                         static_cast<unsigned>(now - since));
                since = now;
                counted = s_frames;
            }
        }
    }
    screen_unlock();
}

// One connection: every part of Relay's stream until it ends or the view changes.
void play(jpeg_decoder_handle_t dec, uint8_t *jpeg, size_t cap, uint32_t gen, const char *number)
{
    char url[sizeof(relay_settings_t::relay_addr)];
    char host[sizeof(relay_settings_t::relay_addr)];
    uint16_t port = 0;
    if (!captions_has_address() || !feeds_relay_url(url, sizeof url) || !caption_url_split(url, host, sizeof host, &port)) {
        return;
    }
    const int fd = captions_connect(host, port);
    if (fd < 0) {
        return;
    }
    char line[128];
    char request[256];
    const int len = snprintf(request, sizeof request, "GET /panel-video/%s?turn=%d HTTP/1.0\r\nHost: %.120s\r\n\r\n",
                             number, display_rotation(), host);
    if (len > 0 && len < static_cast<int>(sizeof request) && captions_send(fd, request, len) &&
        read_line(fd, line, sizeof line, gen) && strstr(line, " 200") != nullptr) {
        unsigned long part = 0;
        while (still(gen) && read_line(fd, line, sizeof line, gen)) {
            if (strncasecmp(line, "Content-Length:", 15) == 0) {
                part = strtoul(line + 15, nullptr, 10);
            } else if (line[0] == '\0' && part != 0) {
                if (part > cap || !read_all(fd, jpeg, part, gen)) {
                    break;
                }
                show(dec, jpeg, part, gen);
                part = 0;
                vTaskDelay(1);   // the LVGL task takes the lock in between
            }
        }
    }
    close(fd);
}

void video_task(void *)
{
    jpeg_decoder_handle_t dec = nullptr;
    jpeg_decode_engine_cfg_t engine = {};
    engine.timeout_ms = 500;
    jpeg_decode_memory_alloc_cfg_t in_cfg = {};
    in_cfg.buffer_direction = JPEG_DEC_ALLOC_INPUT_BUFFER;
    size_t cap = 0;
    auto *jpeg = static_cast<uint8_t *>(jpeg_alloc_decoder_mem(kJpegBytes, &in_cfg, &cap));
    if (jpeg == nullptr || jpeg_new_decoder_engine(&engine, &dec) != ESP_OK) {
        ESP_LOGE(TAG, "video: no JPEG decoder");
        dec = nullptr;
    }
    bool awake = false;
    wifi_ps_type_t before = WIFI_PS_MIN_MODEM;
    for (;;) {
        screen_lock();
        const bool want = s_want && dec != nullptr;
        const uint32_t gen = s_gen;
        char number[sizeof s_number];
        memcpy(number, s_number, sizeof number);
        screen_unlock();
        // Power save holds frames at the access point until the next beacon, so it is off while video is up.
        if (want != awake) {
            if (want) {
                esp_wifi_get_ps(&before);
            }
            esp_wifi_set_ps(want ? WIFI_PS_NONE : before);
            awake = want;
        }
        if (!want) {
            ulTaskNotifyTake(pdTRUE, portMAX_DELAY);
            continue;
        }
        play(dec, jpeg, cap, gen, number);
        screen_lock();
        if (gen == s_gen && s_want) {
            stop_playing();
            s_link = link::gone;
        }
        screen_unlock();
        ulTaskNotifyTake(pdTRUE, pdMS_TO_TICKS(2000));
    }
}

#endif  // CONFIG_IDF_TARGET_ESP32P4

}  // namespace

void video_view_build(lv_obj_t *box, const char *number, int w, int h, bool sole)
{
    lv_obj_set_style_bg_color(box, ppv::hex(kBgHex), 0);
    lv_obj_set_style_bg_opa(box, LV_OPA_COVER, 0);
    s_idle = ppv::text(box, &RELAY_UI_FONT_MEDIUM, kIdleHex);
    lv_obj_set_width(s_idle, w - 2 * kCaptionPadX);
    lv_label_set_long_mode(s_idle, LV_LABEL_LONG_WRAP);
    lv_obj_set_style_text_align(s_idle, LV_TEXT_ALIGN_CENTER, 0);
    lv_obj_align(s_idle, LV_ALIGN_CENTER, 0, kCaptionHeaderH / 2);
    lv_label_set_text(s_idle, "");
    (void)h;
#if CONFIG_IDF_TARGET_ESP32P4
    if (!sole) {
        ppv::set_text(s_idle, "Video needs the whole screen. Make it the only feed.");
        return;
    }
    if (s_task == nullptr && xTaskCreate(video_task, "video", 6144, nullptr, 4, &s_task) != pdPASS) {
        ESP_LOGE(TAG, "video: no memory for the video task");
        s_task = nullptr;
        return;
    }
    ++s_gen;
    snprintf(s_number, sizeof s_number, "%s", number);
    s_want = true;
    s_allowed = false;
    s_link = link::connecting;
    s_pause_until = 0;
    // Over everything while the video is up, so that a tap anywhere is this view's.
    s_catch = lv_obj_create(lv_layer_sys());
    lv_obj_remove_style_all(s_catch);
    lv_obj_set_size(s_catch, LV_PCT(100), LV_PCT(100));
    lv_obj_add_flag(s_catch, LV_OBJ_FLAG_HIDDEN);
    lv_obj_add_flag(s_catch, LV_OBJ_FLAG_CLICKABLE);
    lv_obj_add_event_cb(s_catch, on_tap, LV_EVENT_PRESSED, nullptr);
    xTaskNotifyGive(s_task);
#else
    (void)number;
    (void)sole;
    ppv::set_text(s_idle, "Video needs the 10.1\" panel");
#endif
}

void video_view_tick(uint32_t now_ms, bool menu_open)
{
#if CONFIG_IDF_TARGET_ESP32P4
    if (!s_want) {
        return;
    }
    const bool paused = static_cast<int32_t>(s_pause_until - now_ms) > 0;
    s_allowed = !menu_open && !paused && lv_obj_get_child_count(lv_layer_top()) == 0;
    if (!s_allowed) {
        stop_playing();
    }
    ppv::set_text(s_idle, s_link == link::gone      ? "The video is not available. Trying again."
                          : s_link == link::live    ? "The video comes back in a moment."
                                                    : "Connecting to the video. Tap the screen for the menu.");
#else
    (void)now_ms;
    (void)menu_open;
#endif
}

void video_view_teardown()
{
#if CONFIG_IDF_TARGET_ESP32P4
    if (s_want) {
        stop_playing();
        s_want = false;
        ++s_gen;
        xTaskNotifyGive(s_task);
    }
    if (s_catch != nullptr) {
        lv_obj_delete(s_catch);
        s_catch = nullptr;
    }
#endif
    s_idle = nullptr;
}

void video_view_report()
{
#if CONFIG_IDF_TARGET_ESP32P4
    if (s_want) {
        ESP_LOGI(TAG, "view: report: video %s, %s, %u frames", s_number, s_playing ? "playing" : "held",
                 static_cast<unsigned>(s_frames));
    }
#endif
}
