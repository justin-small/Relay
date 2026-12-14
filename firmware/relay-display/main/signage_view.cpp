// A signage screen's pictures on the glass. `signage_view.h` says what it shows; the rules are in `signage_format.h`.

#include "signage_view.h"

#include <cstdio>
#include <cstring>

#include "caption_view_format.h"
#include "captions.h"
#include "esp_log.h"
#include "feeds.h"
#include "pp_view_util.h"
#include "signage_format.h"
#include "ui_fonts.h"
#include "ui_scale.h"

#if CONFIG_IDF_TARGET_ESP32P4
#include "driver/jpeg_decode.h"
#include "freertos/FreeRTOS.h"
#include "freertos/semphr.h"
#include "freertos/task.h"
#endif

namespace {

const char *TAG = "view";

constexpr uint32_t kBgHex = 0x000000;
constexpr uint32_t kIdleHex = 0x5C5C5C;
constexpr int kFadeMs = 400;
constexpr uint32_t kRetryMs = 5000;   // before a picture that did not load is asked for again

struct SPane {
    bool built = false;
    int slot = 0;
    int img_w = 0;   // the picture's size: the pane below its header, in whole 16-pixel blocks (the decoder's)
    int img_h = 0;
    lv_obj_t *image = nullptr;
    lv_obj_t *idle = nullptr;
    uint32_t revision = 0xFFFFFFFF;
    signage_play play;
    char shown[128] = {};   // the path of the picture that is up
};

SPane s_p[kFeedPanes];
signage_state s_snap[kFeedPanes];
caption_state s_snap_state[kFeedPanes] = {};

void copy_state(const signage_state *signage, caption_state state, void *ctx)
{
    const int pane = *static_cast<int *>(ctx);
    s_snap_state[pane] = state;
    if (signage != nullptr) {
        memcpy(static_cast<void *>(&s_snap[pane]), signage, sizeof s_snap[pane]);
    } else {
        signage_clear(&s_snap[pane]);
    }
}

#if CONFIG_IDF_TARGET_ESP32P4

// ---------------------------------------------------------------------------
// The pictures: fetched and decoded off the LVGL task, two kept for each pane (the one up and the next).
// ---------------------------------------------------------------------------

constexpr size_t kJpegBytes = 1536 * 1024;

enum class load : uint8_t { empty, wanted, loading, ready, failed };

struct Picture {
    load state = load::empty;
    char path[128] = {};
    int w = 0;
    int h = 0;
    uint16_t port = 0;
    uint32_t failed_ms = 0;
    uint8_t *pixels = nullptr;   // RGB565, `w` x `h`; only the task writes it, and only while `loading`
    size_t cap = 0;
    lv_image_dsc_t dsc = {};
};

Picture s_pic[kFeedPanes][2];
SemaphoreHandle_t s_lock = nullptr;
TaskHandle_t s_task = nullptr;

bool fetch(jpeg_decoder_handle_t dec, uint8_t *jpeg, size_t jpeg_cap, Picture &pic)
{
    char url[sizeof(relay_settings_t::relay_addr)];
    char host[sizeof(relay_settings_t::relay_addr)];
    uint16_t relay_port = 0;
    if (!feeds_relay_url(url, sizeof url) || !caption_url_split(url, host, sizeof host, &relay_port)) {
        return false;
    }
    const size_t n = captions_fetch_file(host, pic.port, pic.path, jpeg, jpeg_cap);
    // A whole JPEG ends with its end marker; a body cut short does not.
    if (n < 4 || jpeg[n - 2] != 0xFF || jpeg[n - 1] != 0xD9) {
        return false;
    }
    jpeg_decode_picture_info_t info = {};
    if (jpeg_decoder_get_info(jpeg, n, &info) != ESP_OK || static_cast<int>(info.width) != pic.w ||
        static_cast<int>(info.height) != pic.h) {
        return false;
    }
    const size_t need = static_cast<size_t>(pic.w) * pic.h * 2;
    if (pic.cap < need) {
        free(pic.pixels);
        jpeg_decode_memory_alloc_cfg_t out_cfg = {};
        out_cfg.buffer_direction = JPEG_DEC_ALLOC_OUTPUT_BUFFER;
        pic.cap = 0;
        pic.pixels = static_cast<uint8_t *>(jpeg_alloc_decoder_mem(need, &out_cfg, &pic.cap));
        if (pic.pixels == nullptr) {
            return false;
        }
    }
    jpeg_decode_cfg_t cfg = {};
    cfg.output_format = JPEG_DECODE_OUT_FORMAT_RGB565;
    cfg.rgb_order = JPEG_DEC_RGB_ELEMENT_ORDER_BGR;   // little-endian RGB565, as LVGL reads it
    cfg.conv_std = JPEG_YUV_RGB_CONV_STD_BT601;
    uint32_t out = 0;
    return jpeg_decoder_process(dec, &cfg, jpeg, n, pic.pixels, pic.cap, &out) == ESP_OK;
}

void picture_task(void *)
{
    jpeg_decoder_handle_t dec = nullptr;
    jpeg_decode_engine_cfg_t engine = {};
    engine.timeout_ms = 500;
    jpeg_decode_memory_alloc_cfg_t in_cfg = {};
    in_cfg.buffer_direction = JPEG_DEC_ALLOC_INPUT_BUFFER;
    size_t jpeg_cap = 0;
    auto *jpeg = static_cast<uint8_t *>(jpeg_alloc_decoder_mem(kJpegBytes, &in_cfg, &jpeg_cap));
    if (jpeg == nullptr || jpeg_new_decoder_engine(&engine, &dec) != ESP_OK) {
        ESP_LOGE(TAG, "signage: no JPEG decoder; pictures cannot be shown");
        dec = nullptr;
    }
    for (;;) {
        Picture *next = nullptr;
        xSemaphoreTake(s_lock, portMAX_DELAY);
        for (auto &pane : s_pic) {
            for (Picture &pic : pane) {
                if (next == nullptr && pic.state == load::wanted) {
                    pic.state = load::loading;
                    next = &pic;
                }
            }
        }
        xSemaphoreGive(s_lock);
        if (next == nullptr) {
            ulTaskNotifyTake(pdTRUE, portMAX_DELAY);
            continue;
        }
        const bool ok = dec != nullptr && fetch(dec, jpeg, jpeg_cap, *next);
        if (!ok) {
            ESP_LOGW(TAG, "signage: could not load %s", next->path);
        }
        xSemaphoreTake(s_lock, portMAX_DELAY);
        next->state = ok ? load::ready : load::failed;
        next->failed_ms = lv_tick_get();
        xSemaphoreGive(s_lock);
    }
}

bool pictures_start()
{
    if (s_task != nullptr) {
        return true;
    }
    if (s_lock == nullptr) {
        s_lock = xSemaphoreCreateMutex();
    }
    // Core 0, with the network: core 1 is the panel's (main.cpp).
    return s_lock != nullptr && xTaskCreatePinnedToCore(picture_task, "signage", 6144, nullptr, 3, &s_task, 0) == pdPASS;
}

// The descriptor of the picture at `path` once it is decoded; else null, having asked for it. The buffer of `keep`
// (the one on the glass) is never given away. `*failed` is set while it cannot be loaded.
const lv_image_dsc_t *picture(int pane, const char *path, uint16_t port, int w, int h, const char *keep, bool *failed)
{
    *failed = false;
    if (s_task == nullptr) {
        return nullptr;
    }
    const lv_image_dsc_t *out = nullptr;
    bool wake = false;
    xSemaphoreTake(s_lock, portMAX_DELAY);
    Picture *hit = nullptr;
    Picture *spare = nullptr;
    for (Picture &pic : s_pic[pane]) {
        if (strcmp(pic.path, path) == 0 && pic.w == w && pic.h == h && pic.state != load::empty) {
            hit = &pic;
        } else if (pic.state != load::loading && pic.state != load::wanted && (keep[0] == '\0' || strcmp(pic.path, keep) != 0)) {
            spare = &pic;
        }
    }
    if (hit != nullptr && hit->state == load::failed && lv_tick_get() - hit->failed_ms >= kRetryMs) {
        hit->state = load::wanted;
        wake = true;
    }
    if (hit != nullptr) {
        *failed = hit->state == load::failed;
        if (hit->state == load::ready) {
            lv_image_dsc_t &d = hit->dsc;
            d.header.magic = LV_IMAGE_HEADER_MAGIC;
            d.header.cf = LV_COLOR_FORMAT_RGB565;
            d.header.w = w;
            d.header.h = h;
            d.header.stride = w * 2;
            d.data_size = static_cast<uint32_t>(w) * h * 2;
            d.data = hit->pixels;
            out = &d;
        }
    } else if (spare != nullptr) {
        snprintf(spare->path, sizeof spare->path, "%s", path);
        spare->w = w;
        spare->h = h;
        spare->port = port;
        spare->state = load::wanted;
        wake = true;
    }
    xSemaphoreGive(s_lock);
    if (wake) {
        xTaskNotifyGive(s_task);
    }
    return out;
}

#endif  // CONFIG_IDF_TARGET_ESP32P4

void say(SPane &p, const char *words)
{
    lv_obj_add_flag(p.image, LV_OBJ_FLAG_HIDDEN);
    p.shown[0] = '\0';
    ppv::set_text(p.idle, words);
    ppv::set_shown(p.idle, true);
}

}  // namespace

void signage_view_build(int pane, lv_obj_t *box, int slot, int w, int h)
{
    if (pane < 0 || pane >= kFeedPanes) {
        return;
    }
    SPane &p = s_p[pane];
    p = SPane();
    p.slot = slot;
    p.img_w = w & ~15;
    p.img_h = (h - kCaptionHeaderH) & ~15;
    lv_obj_set_style_bg_color(box, ppv::hex(kBgHex), 0);
    lv_obj_set_style_bg_opa(box, LV_OPA_COVER, 0);

    p.image = lv_image_create(box);
    lv_obj_set_pos(p.image, (w - p.img_w) / 2, kCaptionHeaderH + (h - kCaptionHeaderH - p.img_h) / 2);
    lv_obj_add_flag(p.image, LV_OBJ_FLAG_HIDDEN);

    p.idle = ppv::text(box, &RELAY_UI_FONT_MEDIUM, kIdleHex);
    lv_obj_set_width(p.idle, w - 2 * kCaptionPadX);
    lv_label_set_long_mode(p.idle, LV_LABEL_LONG_WRAP);
    lv_obj_set_style_text_align(p.idle, LV_TEXT_ALIGN_CENTER, 0);
    lv_obj_align(p.idle, LV_ALIGN_CENTER, 0, kCaptionHeaderH / 2);
    lv_label_set_text(p.idle, "");

#if CONFIG_IDF_TARGET_ESP32P4
    if (!pictures_start()) {
        ESP_LOGE(TAG, "signage: no memory for the picture task");
    }
#endif
    p.built = true;
    signage_view_tick(pane, lv_tick_get());
}

void signage_view_tick(int pane, uint32_t now_ms)
{
    if (pane < 0 || pane >= kFeedPanes || !s_p[pane].built) {
        return;
    }
    SPane &p = s_p[pane];
    const uint32_t rev = captions_revision(p.slot);
    if (rev != p.revision) {
        p.revision = rev;
        captions_read_signage(p.slot, copy_state, &pane);
    }
#if CONFIG_IDF_TARGET_ESP32P4
    const signage_state &s = s_snap[pane];
    const bool refused = s_snap_state[pane] == caption_state::feed_refused;
    const bool down = s_snap_state[pane] == caption_state::relay_not_running;
    // What is up stays up through a drop: the pictures are still the screen's.
    const signage_item *item = refused ? nullptr : signage_pick(&p.play, s, now_ms);
    char path[sizeof p.shown];
    if (item == nullptr || signage_image_path(path, sizeof path, *item, p.img_w, p.img_h) == 0) {
        say(p, signage_idle_text(s, refused, down));
        return;
    }
    bool failed = false;
    if (strcmp(path, p.shown) != 0) {
        const lv_image_dsc_t *dsc = picture(pane, path, s.port, p.img_w, p.img_h, p.shown, &failed);
        if (dsc == nullptr) {
            if (!failed) {
                p.play.since_ms = now_ms;   // its seconds start when it is seen
            }
            if (p.shown[0] == '\0') {
                say(p, failed ? "The picture could not be loaded" : "Loading");
            }
            return;
        }
        lv_image_cache_drop(dsc);
        lv_image_set_src(p.image, dsc);
        lv_obj_invalidate(p.image);
        ppv::set_shown(p.idle, false);
        ppv::set_shown(p.image, true);
        if (item->fade) {
            lv_obj_fade_in(p.image, kFadeMs, 0);
        }
        p.play.since_ms = now_ms;
        snprintf(p.shown, sizeof p.shown, "%s", path);
        return;
    }
    // Fetch the next one while this one is up.
    if (!p.play.in_push && s.count > 1) {
        const signage_item &next = s.items[(p.play.index + 1) % s.count];
        if (signage_image_path(path, sizeof path, next, p.img_w, p.img_h) != 0 && strcmp(path, p.shown) != 0) {
            picture(pane, path, s.port, p.img_w, p.img_h, p.shown, &failed);
        }
    }
#else
    (void)now_ms;
    say(p, "Signage needs the 10.1\" panel");
#endif
}

void signage_view_teardown()
{
    for (SPane &p : s_p) {
        p.built = false;
    }
}

void signage_view_report()
{
    for (int i = 0; i < kFeedPanes; ++i) {
        if (s_p[i].built) {
            ESP_LOGI(TAG, "view: report: pane %d signage, %s", i + 1, s_p[i].shown[0] != '\0' ? s_p[i].shown : "no picture");
        }
    }
}
