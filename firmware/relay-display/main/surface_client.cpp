// The Buttons view's client: its task and socket.

#include "surface_client.h"

#include <cerrno>
#include <cstdio>
#include <cstring>
#include <new>

#include "captions.h"
#include "config.h"
#include "esp_log.h"
#include "esp_timer.h"
#include "feeds.h"
#include "freertos/FreeRTOS.h"
#include "freertos/task.h"
#include "lwip/sockets.h"
#include "panel_link.h"

namespace {

const char *TAG = "buttons";

portMUX_TYPE s_mux = portMUX_INITIALIZER_UNLOCKED;
char s_press[kSurfaceIdBytes] = {};   // the button tapped, until its answer is in
char s_page[17] = {};                 // and the page it is on
surface_client_state s_state;
TaskHandle_t s_task = nullptr;
char s_id[33] = {};
char s_request[512];
char s_body[96];
size_t s_body_len = 0;

uint32_t now_ms()
{
    return static_cast<uint32_t>(esp_timer_get_time() / 1000);
}

void on_body(void *, const char *p, size_t n)
{
    const size_t room = sizeof s_body - 1 - s_body_len;
    const size_t take = n < room ? n : room;
    memcpy(s_body + s_body_len, p, take);
    s_body_len += take;
    s_body[s_body_len] = '\0';
}

// One POST. Returns Relay's status (0: no answer) with the start of the body in `s_body`.
int send_press(const char *button, const char *page, const char *key)
{
    char url[sizeof(relay_settings_t::relay_addr)];
    char host[sizeof(relay_settings_t::relay_addr)];
    uint16_t port = 0;
    if (!feeds_relay_url(url, sizeof url) || !captions_has_address() ||
        !caption_url_split(url, host, sizeof host, &port)) {
        return 0;
    }
    const size_t n = surface_press_request(s_request, sizeof s_request, host, port, s_id, button, key,
                                           RELAY_FW_VERSION, page);
    if (n == 0) {
        return 0;
    }
    const int fd = captions_connect(host, port);
    if (fd < 0) {
        return 0;
    }
    auto *http = new (std::nothrow) caption_http();
    int status = 0;
    if (http != nullptr && captions_send(fd, s_request, n)) {
        char buf[256];
        // Relay gives the button 4 s to answer before it says so.
        const int64_t deadline = esp_timer_get_time() + 8 * 1000 * 1000;
        while (esp_timer_get_time() < deadline) {
            const ssize_t got = recv(fd, buf, sizeof buf, 0);
            if (got > 0) {
                if (!http->feed(buf, static_cast<size_t>(got), on_body, nullptr) ||
                    http->state() == caption_http::phase::done) {
                    break;
                }
                continue;
            }
            if (got < 0 && (errno == EAGAIN || errno == EWOULDBLOCK)) {
                continue;
            }
            break;   // closed: the body is whole (Connection: close)
        }
        status = http->status();
    }
    delete http;
    shutdown(fd, SHUT_RDWR);
    close(fd);
    return status;
}

void task(void *)
{
    for (;;) {
        ulTaskNotifyTake(pdTRUE, portMAX_DELAY);
        char button[kSurfaceIdBytes];
        char page[sizeof s_page];
        taskENTER_CRITICAL(&s_mux);
        memcpy(button, s_press, sizeof button);
        memcpy(page, s_page, sizeof page);
        taskEXIT_CRITICAL(&s_mux);
        if (button[0] == '\0') {
            continue;
        }
        const panel_service svc = panel_link_service();
        s_body_len = 0;
        s_body[0] = '\0';
        int status = 403;
        if (svc.button_key[0] != '\0') {
            status = send_press(button, page, svc.button_key);
        }
        const surface_result r = surface_result_from(status, s_body, s_body_len);
        ESP_LOGI(TAG, "buttons: %s: %d, %s", button, status, surface_result_words(r));
        taskENTER_CRITICAL(&s_mux);
        s_press[0] = '\0';
        s_state.result = r;
        s_state.at_ms = now_ms();
        taskEXIT_CRITICAL(&s_mux);
    }
}

}  // namespace

esp_err_t surface_client_start(const relay_settings_t &settings)
{
    if (s_task != nullptr) {
        return ESP_OK;
    }
    if (!settings_panel_id_valid(settings.panel_id)) {
        return ESP_ERR_INVALID_STATE;
    }
    snprintf(s_id, sizeof s_id, "%s", settings.panel_id);
    if (xTaskCreatePinnedToCore(task, "buttons", 4096, nullptr, 3, &s_task, 0) != pdPASS) {
        return ESP_ERR_NO_MEM;
    }
    return ESP_OK;
}

bool surface_client_press(const char *button, const char *page)
{
    if (s_task == nullptr || button == nullptr || !surface_id_ok(button) || page == nullptr ||
        (page[0] != '\0' && !feed_page_ok(page))) {
        return false;
    }
    taskENTER_CRITICAL(&s_mux);
    // A tap while one waits is dropped: a webhook may not be safe to run twice.
    const bool free = s_press[0] == '\0';
    if (free) {
        memcpy(s_press, button, strlen(button) + 1);   // `surface_id_ok` bounds it
        memcpy(s_page, page, strlen(page) + 1);        // and `feed_page_ok` this
        s_state.result = surface_result::sending;
        s_state.at_ms = now_ms();
    }
    taskEXIT_CRITICAL(&s_mux);
    if (free) {
        xTaskNotifyGive(s_task);
    }
    return free;
}

surface_client_state surface_client_get()
{
    taskENTER_CRITICAL(&s_mux);
    const surface_client_state st = s_state;
    taskEXIT_CRITICAL(&s_mux);
    return st;
}
