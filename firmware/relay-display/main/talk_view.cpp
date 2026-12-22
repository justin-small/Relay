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
#include "intercom_client.h"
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
std::atomic<uint32_t> s_press{0};   // counts holds, so a quick second one is not mistaken for the first
char s_lane[kTalkLaneBytes] = {};
talk_result s_result = talk_result::idle;
uint32_t s_result_at = 0;
TaskHandle_t s_task = nullptr;
char s_id[33] = {};

// The task's own.
char s_request[640];
char s_reply[2048];
uint8_t *s_chunk = nullptr;

// The recording: the capture task fills it while the press task sends it, so a slow network delays words, never loses
// them.
constexpr size_t kRecordBytes = kTalkChunkBytes * kTalkMaxChunks;
constexpr size_t kBlockBytes = kTalkChunkBytes / 5;    // 20 ms, one read of the microphone
constexpr size_t kSendMax = 2 * kTalkChunkBytes;       // the most Relay takes in one request (`CHUNK_MAX`)
uint8_t *s_record = nullptr;
std::atomic<size_t> s_recorded{0};
std::atomic<bool> s_capturing{false};
std::atomic<bool> s_stop{false};       // the press is over, whatever the finger does
std::atomic<bool> s_mic_bad{false};
std::atomic<uint32_t> s_capture_press{0};
std::atomic<bool> s_full{false};       // the recording stopped at 30 s with the button still held
std::atomic<bool> s_busy{false};       // a press is still being sent
TaskHandle_t s_capture = nullptr;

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

void capture(void *)
{
    for (;;) {
        ulTaskNotifyTake(pdTRUE, portMAX_DELAY);
        if (!s_capturing.load()) {
            continue;
        }
        const uint32_t mine = s_capture_press.load();
        size_t n = 0;
        // At least one chunk, so a quick tap still says something.
        while (!s_stop.load() && n < kRecordBytes &&
               (n < kTalkChunkBytes || (s_held.load() && s_press.load() == mine))) {
            if (!talk_mic_read(s_record + n, kBlockBytes)) {
                s_mic_bad.store(true);
                break;
            }
            n += kBlockBytes;
            s_recorded.store(n);
        }
        // Said now, not when the last of it arrives: a slow network is still sending long after this.
        if (n >= kRecordBytes && s_held.load() && s_press.load() == mine) {
            s_full.store(true);
            set_result(talk_result::too_long);
        }
        s_capturing.store(false);
    }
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
talk_result press(const char *lane, uint32_t mine)
{
    const auto held = [mine] { return s_held.load() && s_press.load() == mine; };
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
    // Recording starts before the connection, so the first words are not lost to it.
    s_recorded.store(0);
    s_stop.store(false);
    s_mic_bad.store(false);
    s_full.store(false);
    s_capture_press.store(mine);
    s_capturing.store(true);
    xTaskNotifyGive(s_capture);
    const int fd = captions_connect(host, port);
    talk_result r = fd < 0 ? talk_result::lost : talk_result::talking;
    int seq = 0;
    int peak = 0;   // the loudest sample heard, of 32767: says whether the microphone hears anything
    size_t sent = 0;
    if (r == talk_result::talking) {
        ESP_LOGI(TAG, "talk: started into %s", lane);
    }
    while (r == talk_result::talking) {
        const bool done = !s_capturing.load();   // read before the length, so a done recording's length is its last
        const size_t avail = s_recorded.load() - sent;
        // While recording, a block is held back so there is always something left to carry the end.
        if (!done && avail < kTalkChunkBytes + kBlockBytes) {
            vTaskDelay(pdMS_TO_TICKS(10));
            continue;
        }
        if (avail == 0) {   // only a microphone that gave nothing
            r = talk_result::no_mic;
            break;
        }
        size_t len = done ? avail : avail - kBlockBytes;
        len = len > kSendMax ? kSendMax : len;
        const bool end = done && len == avail;
        memcpy(s_chunk, s_record + sent, len);
        peak = talk_peak(s_chunk, len, peak);
        const size_t head =
            talk_request(s_request, sizeof s_request, host, port, s_id, svc.talk_key, id, seq, lane, len, end);
        r = head == 0 ? talk_result::lost : send_chunk(fd, head, len);
        ++seq;
        sent += len;
        if (r == talk_result::talking && end) {
            r = s_mic_bad.load() ? talk_result::no_mic
                : s_full.load()  ? talk_result::too_long
                                 : talk_result::sent;
        }
    }
    s_stop.store(true);
    while (s_capturing.load()) {
        vTaskDelay(pdMS_TO_TICKS(5));
    }
    talk_mic_close();
    if (fd >= 0) {
        shutdown(fd, SHUT_RDWR);
        close(fd);
    }
    ESP_LOGI(TAG, "talk: %d chunks, %s, peak %d", seq, talk_words(r), peak);
    return r;
}

void task(void *)
{
    for (;;) {
        ulTaskNotifyTake(pdTRUE, portMAX_DELAY);
        if (!s_held.load()) {
            continue;
        }
        const uint32_t mine = s_press.load();
        char lane[kTalkLaneBytes];
        taskENTER_CRITICAL(&s_mux);
        memcpy(lane, s_lane, sizeof lane);
        taskEXIT_CRITICAL(&s_mux);
        set_result(talk_result::talking);
        s_busy.store(true);
        const talk_result r = press(lane, mine);
        s_busy.store(false);
        // A newer hold has the screen now; its own result follows.
        if (s_press.load() == mine) {
            set_result(r);
        }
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
            intercom_client_press(false);
        }
        return;
    }
    if (intercom_client_chosen()) {
        intercom_view v;
        intercom_client_get(&v);
        if (v.phase == intercom_phase::cert_changed) {
            intercom_client_pair_again();
            return;
        }
        p.since = now_ms();
        intercom_client_press(true);
        return;
    }
    // Not while the last hold is still sending: the button would turn red with nothing recording.
    if (s_task == nullptr || s_held.load() || s_busy.load()) {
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
    set_result(talk_result::talking);   // not what the last hold ended with
    s_press.fetch_add(1);
    s_held.store(true);
    xTaskNotifyGive(s_task);
}

// The pane's button when talk goes to the intercom: what the panel is on, and what has to happen first.
void intercom_tick(TPane &p)
{
    intercom_view v;
    intercom_client_get(&v);
    lv_obj_remove_flag(p.button, LV_OBJ_FLAG_HIDDEN);
    const bool talking = p.since != 0 && v.talking;
    const uint32_t colour = talking ? kTalkingHex : kReadyHex;
    if (colour != p.colour) {
        p.colour = colour;
        lv_obj_set_style_bg_color(p.button, ppv::hex(colour), 0);
    }
    char words[160];
    const char *note = v.note;
    switch (v.phase) {
    case intercom_phase::off:
        snprintf(words, sizeof words, "Intercom is off in Relay");
        break;
    case intercom_phase::connecting:
        snprintf(words, sizeof words, "Connecting to the intercom");
        break;
    case intercom_phase::unreachable:
        snprintf(words, sizeof words, "Relay is not answering");
        break;
    case intercom_phase::waiting:
        snprintf(words, sizeof words, "Add this panel to a channel\nin Relay > Intercom\n\nCode %s", v.code);
        break;
    case intercom_phase::cert_changed:
        snprintf(words, sizeof words, "Relay's certificate changed\n\nPair again");
        break;
    case intercom_phase::joining:
        snprintf(words, sizeof words, "Joining %s", v.channel);
        break;
    case intercom_phase::ready:
        if (talking) {
            snprintf(words, sizeof words, "TALKING\n%s\nLet go to stop", v.channel);
        } else if (v.can_talk) {
            snprintf(words, sizeof words, "Hold to talk\n%s", v.channel);
        } else {
            snprintf(words, sizeof words, "Listening\n%s", v.channel);
        }
        if (note[0] == '\0' && v.channels > 1) {
            note = "Tap here for the next channel";
        }
        break;
    }
    ppv::set_text(p.words, words);
    ppv::set_text(p.note, note);
}

void on_note(lv_event_t *)
{
    if (intercom_client_chosen()) {
        intercom_client_next_channel();
    }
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
    s_chunk = static_cast<uint8_t *>(heap_caps_malloc(kSendMax, MALLOC_CAP_SPIRAM));
    s_record = static_cast<uint8_t *>(heap_caps_malloc(kRecordBytes, MALLOC_CAP_SPIRAM));
    if (s_chunk == nullptr || s_record == nullptr ||
        xTaskCreatePinnedToCoreWithCaps(capture, "talk_mic", 4096, nullptr, 5, &s_capture, 0, MALLOC_CAP_SPIRAM) !=
            pdPASS ||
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
    lv_obj_add_flag(p.note, LV_OBJ_FLAG_CLICKABLE);
    lv_obj_set_ext_click_area(p.note, ui_px(12));
    lv_obj_add_event_cb(p.note, on_note, LV_EVENT_CLICKED, nullptr);

    p.built = true;
    talk_view_tick(pane, true);
}

void talk_view_tick(int pane, bool offered)
{
    if (pane < 0 || pane >= kFeedPanes || !s_p[pane].built) {
        return;
    }
    TPane &p = s_p[pane];
    if (intercom_client_chosen()) {
        intercom_tick(p);
        return;
    }
    taskENTER_CRITICAL(&s_mux);
    const talk_result result = s_result;
    const uint32_t at = s_result_at;
    taskEXIT_CRITICAL(&s_mux);
    const bool allowed = panel_link_service().talk_key[0] != '\0';
    // With Talkback off, or the lane gone, there is no button. A panel that may not talk keeps it, to say so.
    const bool gone = allowed && !offered;
    if (gone != lv_obj_has_flag(p.button, LV_OBJ_FLAG_HIDDEN)) {
        if (gone) {
            lv_obj_add_flag(p.button, LV_OBJ_FLAG_HIDDEN);
        } else {
            lv_obj_remove_flag(p.button, LV_OBJ_FLAG_HIDDEN);
        }
    }
    if (gone && p.since != 0) {
        p.since = 0;
        s_held.store(false);
    }
    // Red only while Relay is taking it: a refused or lost hold must not look heard.
    const bool talking = p.since != 0 && result == talk_result::talking;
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
    const char *note = allowed ? "" : "Turn on talk for this panel in Relay";
    if (gone) {
        note = talk_words(talk_result::off);
    } else if (recent) {
        note = talk_words(result);
    }
    ppv::set_text(p.note, note);
}

void talk_view_teardown()
{
    s_held.store(false);
    intercom_client_press(false);
    for (TPane &p : s_p) {
        p = TPane();   // the objects go with the screen
    }
}

void talk_view_report()
{
    for (int i = 0; i < kFeedPanes; ++i) {
        if (s_p[i].built) {
            const char *state = s_p[i].colour == kTalkingHex ? "talking" : "ready";
            if (lv_obj_has_flag(s_p[i].button, LV_OBJ_FLAG_HIDDEN)) {
                state = "no button";
            }
            ESP_LOGI(TAG, "view: report: pane %d talk into %s, %s", i + 1, s_p[i].lane, state);
        }
    }
}
