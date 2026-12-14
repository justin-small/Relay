// The Talk view and the task that sends the voice. `talk_view.h` says what it shows; the rules are in `talk_format.h`.

#include "talk_view.h"

#include <atomic>
#include <cerrno>
#include <cstdio>
#include <cstring>

#include "caption_view_format.h"
#include "captions.h"
#include "config.h"
#include "esp_heap_caps.h"
#include "esp_log.h"
#include "esp_random.h"
#include "esp_timer.h"
#include "feeds.h"
#include "freertos/FreeRTOS.h"
#include "freertos/idf_additions.h"
#include "freertos/task.h"
#include "lwip/sockets.h"
#include "panel_link.h"
#include "pp_view_util.h"
#include "talk_format.h"
#include "talk_mic.h"
#include "ui_fonts.h"
#include "ui_scale.h"

namespace {

const char *TAG = "talk";

constexpr uint32_t kBgHex = 0x101010;
constexpr uint32_t kReadyHex = 0x1F3A5F;
constexpr uint32_t kTalkingHex = 0xC62828;
constexpr uint32_t kNoteHex = 0x8C8C8C;
constexpr uint32_t kShowResultMs = 4000;
constexpr int kPad = kCaptionPadX;

// Shared with the task.
portMUX_TYPE s_mux = portMUX_INITIALIZER_UNLOCKED;
std::atomic<bool> s_held{false};
char s_lane[kTalkLaneBytes] = {};
talk_result s_result = talk_result::idle;
uint32_t s_result_at = 0;
TaskHandle_t s_task = nullptr;
char s_id[33] = {};

// The task's own.
char s_request[640];
char s_reply[2048];
uint8_t *s_chunk = nullptr;

uint32_t now_ms()
{
    return static_cast<uint32_t>(esp_timer_get_time() / 1000);
}

void set_result(talk_result r)
{
    taskENTER_CRITICAL(&s_mux);
    s_result = r;
    s_result_at = now_ms();
    taskEXIT_CRITICAL(&s_mux);
}

// One chunk and its answer on the press's connection. `lost` when there is none within two seconds.
talk_result send_chunk(int fd, size_t head, size_t len)
{
    if (!captions_send(fd, s_request, head) || !captions_send(fd, reinterpret_cast<const char *>(s_chunk), len)) {
        return talk_result::lost;
    }
    size_t got_len = 0;
    const char *body = "";
    int status = 0;
    const int64_t deadline = esp_timer_get_time() + 2 * 1000 * 1000;
    while (status == 0 && got_len < sizeof s_reply - 1 && esp_timer_get_time() < deadline) {
        const ssize_t got = recv(fd, s_reply + got_len, sizeof s_reply - 1 - got_len, 0);
        if (got > 0) {
            got_len += static_cast<size_t>(got);
            s_reply[got_len] = '\0';
            status = talk_reply(s_reply, got_len, &body);
        } else if (got == 0 || (errno != EAGAIN && errno != EWOULDBLOCK)) {
            break;
        }
    }
    return talk_answer(status, body);
}

// From the first chunk until the button is let go, or something says stop.
talk_result press(const char *lane)
{
    const panel_service svc = panel_link_service();
    if (svc.talk_key[0] == '\0') {
        return talk_result::not_allowed;
    }
    char url[sizeof(relay_settings_t::relay_addr)];
    char host[sizeof(relay_settings_t::relay_addr)];
    uint16_t port = 0;
    if (!feeds_relay_url(url, sizeof url) || !captions_has_address() ||
        !caption_url_split(url, host, sizeof host, &port)) {
        return talk_result::lost;
    }
    char id[33];
    snprintf(id, sizeof id, "%08lx%08lx%08lx%08lx", static_cast<unsigned long>(esp_random()),
             static_cast<unsigned long>(esp_random()), static_cast<unsigned long>(esp_random()),
             static_cast<unsigned long>(esp_random()));
    if (!talk_mic_open()) {
        return talk_result::no_mic;
    }
    const int fd = captions_connect(host, port);
    talk_result r = fd < 0 ? talk_result::lost : talk_result::talking;
    int seq = 0;
    if (r == talk_result::talking) {
        ESP_LOGI(TAG, "talk: started into %s", lane);
    }
    while (r == talk_result::talking) {
        if (!talk_mic_read(s_chunk, kTalkChunkBytes)) {
            r = talk_result::no_mic;
            break;
        }
        const bool end = !s_held.load() || seq + 1 >= kTalkMaxChunks;
        const size_t head = talk_request(s_request, sizeof s_request, host, port, s_id, svc.talk_key, id, seq, lane,
                                         kTalkChunkBytes, end);
        r = head == 0 ? talk_result::lost : send_chunk(fd, head, kTalkChunkBytes);
        ++seq;
        if (r == talk_result::talking && end) {
            r = s_held.load() ? talk_result::too_long : talk_result::sent;
        }
    }
    talk_mic_close();
    if (fd >= 0) {
        shutdown(fd, SHUT_RDWR);
        close(fd);
    }
    ESP_LOGI(TAG, "talk: %d chunks, %s", seq, talk_words(r));
    return r;
}

void task(void *)
{
    for (;;) {
        ulTaskNotifyTake(pdTRUE, portMAX_DELAY);
        if (!s_held.load()) {
            continue;
        }
        char lane[kTalkLaneBytes];
        taskENTER_CRITICAL(&s_mux);
        memcpy(lane, s_lane, sizeof lane);
        taskEXIT_CRITICAL(&s_mux);
        set_result(talk_result::talking);
        set_result(press(lane));
    }
}

struct TPane {
    bool built = false;
    char lane[kTalkLaneBytes] = {};
    lv_obj_t *button = nullptr;
    lv_obj_t *words = nullptr;
    lv_obj_t *note = nullptr;
    uint32_t colour = 0;
    uint32_t since = 0;   // when this pane's press began, 0 when not held
};

TPane s_p[kFeedPanes];

void on_touch(lv_event_t *e)
{
    TPane &p = s_p[reinterpret_cast<uintptr_t>(lv_event_get_user_data(e))];
    const bool down = lv_event_get_code(e) == LV_EVENT_PRESSED;
    if (!down) {
        if (p.since != 0) {
            p.since = 0;
            s_held.store(false);
        }
        return;
    }
    if (s_task == nullptr || s_held.load()) {
        return;
    }
    if (panel_link_service().talk_key[0] == '\0') {
        ESP_LOGI(TAG, "talk: not allowed");
        return;
    }
    taskENTER_CRITICAL(&s_mux);
    memcpy(s_lane, p.lane, sizeof s_lane);
    taskEXIT_CRITICAL(&s_mux);
    p.since = now_ms();
    s_held.store(true);
    xTaskNotifyGive(s_task);
}

}  // namespace

esp_err_t talk_client_start(const relay_settings_t &settings)
{
    if (s_task != nullptr) {
        return ESP_OK;
    }
    if (!settings_panel_id_valid(settings.panel_id)) {
        return ESP_ERR_INVALID_STATE;
    }
    snprintf(s_id, sizeof s_id, "%s", settings.panel_id);
    s_chunk = static_cast<uint8_t *>(heap_caps_malloc(kTalkChunkBytes, MALLOC_CAP_SPIRAM));
    if (s_chunk == nullptr ||
        xTaskCreatePinnedToCoreWithCaps(task, "talk", 8192, nullptr, 4, &s_task, 0, MALLOC_CAP_SPIRAM) != pdPASS) {
        return ESP_ERR_NO_MEM;
    }
    return ESP_OK;
}

void talk_view_build(int pane, lv_obj_t *box, const char *lane, int w, int h)
{
    if (pane < 0 || pane >= kFeedPanes) {
        return;
    }
    TPane &p = s_p[pane];
    p = TPane();
    snprintf(p.lane, sizeof p.lane, "%s", lane != nullptr ? lane : "");
    lv_obj_set_style_bg_color(box, ppv::hex(kBgHex), 0);
    lv_obj_set_style_bg_opa(box, LV_OPA_COVER, 0);
    const int top = kCaptionHeaderH + ui_px(12);
    const int note_h = ui_px(34);

    p.button = lv_button_create(box);
    lv_obj_set_pos(p.button, kPad, top);
    lv_obj_set_size(p.button, w - 2 * kPad, h - top - note_h - ui_px(12));
    lv_obj_set_style_radius(p.button, ui_px(24), 0);
    lv_obj_set_style_shadow_width(p.button, 0, 0);
    lv_obj_remove_flag(p.button, LV_OBJ_FLAG_SCROLL_ON_FOCUS);
    void *user = reinterpret_cast<void *>(static_cast<uintptr_t>(pane));
    lv_obj_add_event_cb(p.button, on_touch, LV_EVENT_PRESSED, user);
    lv_obj_add_event_cb(p.button, on_touch, LV_EVENT_RELEASED, user);
    lv_obj_add_event_cb(p.button, on_touch, LV_EVENT_PRESS_LOST, user);

    p.words = ppv::text(p.button, &RELAY_UI_FONT_LARGE, 0xFFFFFF);
    lv_obj_set_width(p.words, w - 4 * kPad);
    lv_label_set_long_mode(p.words, LV_LABEL_LONG_WRAP);
    lv_obj_set_style_text_align(p.words, LV_TEXT_ALIGN_CENTER, 0);
    lv_obj_align(p.words, LV_ALIGN_CENTER, 0, 0);
    lv_label_set_text(p.words, "");

    p.note = ppv::text(box, &RELAY_UI_FONT_SMALL, kNoteHex);
    lv_obj_set_width(p.note, w - 2 * kPad);
    lv_label_set_long_mode(p.note, LV_LABEL_LONG_DOT);
    lv_obj_set_style_text_align(p.note, LV_TEXT_ALIGN_CENTER, 0);
    lv_obj_set_pos(p.note, kPad, h - note_h - ui_px(4));
    lv_label_set_text(p.note, "");

    p.built = true;
    talk_view_tick(pane, lv_tick_get());
}

void talk_view_tick(int pane, uint32_t)
{
    if (pane < 0 || pane >= kFeedPanes || !s_p[pane].built) {
        return;
    }
    TPane &p = s_p[pane];
    taskENTER_CRITICAL(&s_mux);
    const talk_result result = s_result;
    const uint32_t at = s_result_at;
    taskEXIT_CRITICAL(&s_mux);
    const bool allowed = panel_link_service().talk_key[0] != '\0';
    const bool talking = p.since != 0 && result != talk_result::too_long && result != talk_result::lost;
    const uint32_t colour = talking ? kTalkingHex : kReadyHex;
    if (colour != p.colour) {
        p.colour = colour;
        lv_obj_set_style_bg_color(p.button, ppv::hex(colour), 0);
    }
    char words[64];
    if (!allowed) {
        snprintf(words, sizeof words, "%s", talk_words(talk_result::not_allowed));
    } else if (talking) {
        const unsigned s = static_cast<unsigned>((now_ms() - p.since) / 1000);
        snprintf(words, sizeof words, "TALKING  %u s\nLet go to stop", s);
    } else {
        snprintf(words, sizeof words, "Hold to talk");
    }
    ppv::set_text(p.words, words);
    const bool recent = result != talk_result::idle && result != talk_result::talking && now_ms() - at < kShowResultMs;
    ppv::set_text(p.note, recent ? talk_words(result) : allowed ? "" : "Turn on talk for this panel in Relay");
}

void talk_view_teardown()
{
    s_held.store(false);
    for (TPane &p : s_p) {
        p = TPane();   // the objects go with the screen
    }
}

void talk_view_report()
{
    for (int i = 0; i < kFeedPanes; ++i) {
        if (s_p[i].built) {
            ESP_LOGI(TAG, "view: report: pane %d talk into %s", i + 1, s_p[i].lane);
        }
    }
}
