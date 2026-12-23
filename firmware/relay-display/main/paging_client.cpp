// Parent paging's client: its task, its TLS connection and what it keeps in NVS.

#include "sdkconfig.h"

#if CONFIG_RELAY_PAGING

#include "paging_client.h"

#include "chime.h"

#include <cstdio>
#include <cstring>
#include <new>

#include "captions.h"
#include "config.h"
#include "esp_heap_caps.h"
#include "esp_log.h"
#include "esp_random.h"
#include "esp_timer.h"
#include "esp_tls.h"
#include "feeds.h"
#include "freertos/FreeRTOS.h"
#include "freertos/semphr.h"
#include "freertos/task.h"
#include "image_hash.h"
#include "mbedtls/ssl.h"
#include "nvs.h"

namespace {

const char *TAG = "paging";

constexpr uint32_t kPollMs = 5000;
constexpr uint32_t kWantedMs = 2000;   // a pane that has not ticked for this long is gone
constexpr size_t kReplyBytes = 16 * 1024;
constexpr int kTimeoutMs = 5000;

SemaphoreHandle_t s_lock = nullptr;
TaskHandle_t s_task = nullptr;
// Under `s_lock`.
paging_state *s_shown = nullptr;
uint32_t s_revision = 1;
char s_message[kPagingNoteBytes] = {};
paging_queue s_queue;                  // taps not yet sent
bool s_busy = false;                   // one is on its way
bool s_failed = false;                 // one of this run of taps did not go: later ones do not hide it
bool s_again = false;
volatile uint32_t s_wanted_at = 0;
// The task's own.
paging_state *s_work = nullptr;
char *s_reply = nullptr;
size_t s_reply_len = 0;
bool s_reply_over = false;
char s_id[33] = {};
char s_key[kPagingKeyBytes] = {};
relay_pin s_pin;
uint8_t s_code_for[32] = {};   // the certificate the pairing code on the glass was made with
bool s_code_shown = false;

uint32_t now_ms()
{
    return static_cast<uint32_t>(esp_timer_get_time() / 1000);
}

void new_key()
{
    uint8_t raw[16];
    esp_fill_random(raw, sizeof raw);
    for (int i = 0; i < 16; ++i) {
        snprintf(s_key + 2 * i, 3, "%02x", raw[i]);
    }
}

void save()
{
    nvs_handle_t h;
    if (nvs_open("paging", NVS_READWRITE, &h) != ESP_OK) {
        ESP_LOGW(TAG, "paging: could not save the pairing");
        return;
    }
    nvs_set_str(h, "key", s_key);
    if (s_pin.has_cert) {
        nvs_set_blob(h, "pin", s_pin.kept.cert, sizeof s_pin.kept.cert);
    } else {
        nvs_erase_key(h, "pin");
    }
    if (s_pin.has_key) {
        nvs_set_blob(h, "kpin", s_pin.kept.key, sizeof s_pin.kept.key);
    } else {
        nvs_erase_key(h, "kpin");
    }
    nvs_commit(h);
    nvs_close(h);
}

void load()
{
    nvs_handle_t h;
    if (nvs_open("paging", NVS_READONLY, &h) == ESP_OK) {
        size_t n = sizeof s_key;
        if (nvs_get_str(h, "key", s_key, &n) != ESP_OK) {
            s_key[0] = '\0';
        }
        n = sizeof s_pin.kept.cert;
        s_pin.has_cert = nvs_get_blob(h, "pin", s_pin.kept.cert, &n) == ESP_OK && n == sizeof s_pin.kept.cert;
        n = sizeof s_pin.kept.key;
        s_pin.has_key = nvs_get_blob(h, "kpin", s_pin.kept.key, &n) == ESP_OK && n == sizeof s_pin.kept.key;
        nvs_close(h);
    }
    if (!settings_panel_id_valid(s_key)) {
        new_key();
        s_pin = {};
        save();
    }
}

void sha256(const uint8_t *data, size_t n, uint8_t (&out)[32])
{
    image_hash h = {};
    h.start();
    h.update(data, n);
    h.finish(out);
    h.release();
}

void on_body(void *, const char *p, size_t n)
{
    if (s_reply_len + n >= kReplyBytes) {
        s_reply_over = true;
        return;
    }
    memcpy(s_reply + s_reply_len, p, n);
    s_reply_len += n;
    s_reply[s_reply_len] = '\0';
}

enum class sent : uint8_t { answered, unreachable, wrong_certificate };

// One POST over TLS. The certificate is checked against the pin before a byte of the key leaves.
sent post(const char *what, const char *field, const char *target, int *status, relay_seen &seen)
{
    char url[sizeof(relay_settings_t::relay_addr)];
    char host[sizeof(relay_settings_t::relay_addr)];
    uint16_t http_port = 0;
    const uint16_t port = feeds_paging_port();
    s_reply_len = 0;
    s_reply[0] = '\0';
    s_reply_over = false;
    *status = 0;
    if (port == 0 || !feeds_relay_url(url, sizeof url) || !captions_has_address() ||
        !caption_url_split(url, host, sizeof host, &http_port)) {
        return sent::unreachable;
    }
    esp_tls_cfg_t cfg = {};
    cfg.timeout_ms = kTimeoutMs;
    cfg.skip_common_name = true;   // Relay's own certificate: it is pinned instead, below
    esp_tls_t *tls = esp_tls_init();
    if (tls == nullptr) {
        return sent::unreachable;
    }
    sent out = sent::unreachable;
    char request[512];
    if (esp_tls_conn_new_sync(host, static_cast<int>(strlen(host)), port, &cfg, tls) == 1) {
        auto *ssl = static_cast<mbedtls_ssl_context *>(esp_tls_get_ssl_context(tls));
        const mbedtls_x509_crt *cert = ssl != nullptr ? mbedtls_ssl_get_peer_cert(ssl) : nullptr;
        if (cert != nullptr) {
            sha256(cert->raw.p, cert->raw.len, seen.cert);
            sha256(cert->pk_raw.p, cert->pk_raw.len, seen.key);
            if (s_pin.set() && !s_pin.matches(seen)) {
                out = sent::wrong_certificate;
            } else {
                const size_t n = paging_request(request, sizeof request, host, port, what, s_id, s_key, field, target,
                                                RELAY_FW_VERSION);
                size_t done = 0;
                while (n > 0 && done < n) {
                    const ssize_t w = esp_tls_conn_write(tls, request + done, n - done);
                    if (w <= 0) {
                        break;
                    }
                    done += static_cast<size_t>(w);
                }
                auto *http = new (std::nothrow) caption_http();
                if (http != nullptr && n > 0 && done == n) {
                    char buf[512];
                    const int64_t deadline = esp_timer_get_time() + 10 * 1000 * 1000;
                    while (esp_timer_get_time() < deadline) {
                        const ssize_t got = esp_tls_conn_read(tls, buf, sizeof buf);
                        if (got == ESP_TLS_ERR_SSL_WANT_READ) {
                            continue;
                        }
                        if (got <= 0 || !http->feed(buf, static_cast<size_t>(got), on_body, nullptr) ||
                            http->state() == caption_http::phase::done) {
                            break;
                        }
                    }
                    *status = http->status();
                    if (*status != 0 && !s_reply_over) {
                        out = sent::answered;
                    }
                }
                delete http;
            }
        }
    }
    esp_tls_conn_destroy(tls);
    return out;
}

// Put `*s_work` on show, if it differs from what is there.
void publish()
{
    xSemaphoreTake(s_lock, portMAX_DELAY);
    if (memcmp(s_shown, s_work, sizeof *s_work) != 0) {
        memcpy(static_cast<void *>(s_shown), s_work, sizeof *s_work);
        ++s_revision;
        ESP_LOGI(TAG, "paging: phase %d, %d children, %d paged", static_cast<int>(s_shown->phase), s_shown->kid_count,
                 s_shown->page_count);
    }
    xSemaphoreGive(s_lock);
}

void only(paging_phase phase)
{
    memset(static_cast<void *>(s_work), 0, sizeof *s_work);
    s_work->phase = phase;
    publish();
}

// What became of a tap. A failure stays on show while the taps after it succeed.
void result(bool ok, const char *label, const char *words)
{
    xSemaphoreTake(s_lock, portMAX_DELAY);
    if (!ok || !s_failed) {
        snprintf(s_message, sizeof s_message, "%.47s: %.75s", label, words);
        ++s_revision;
    }
    s_failed = s_failed || !ok;
    s_busy = false;
    xSemaphoreGive(s_lock);
}

void act(const paging_action &a)
{
    const bool page = strcmp(a.what, "page") == 0;
    int status = 0;
    relay_seen seen;
    // Never act before the panel has a certificate it was paired with.
    if (!s_pin.set() || post(a.what, page ? "kid" : "page", a.target, &status, seen) != sent::answered) {
        result(false, a.label, "Not sent, Relay did not answer");
        return;
    }
    ESP_LOGI(TAG, "paging: %s answered %d", a.what, status);
    if (status == 200) {
        result(true, a.label, page ? "Paged" : "Done");
        return;
    }
    char words[kPagingNoteBytes] = {};
    paging_text(s_reply, s_reply + s_reply_len, "error", words, sizeof words);
    result(false, a.label, words[0] != '\0' ? words : "Relay refused it");
}

void poll()
{
    if (feeds_paging_port() == 0) {
        only(paging_phase::not_offered);
        return;
    }
    int status = 0;
    relay_seen seen;
    const sent how = post("state", nullptr, nullptr, &status, seen);
    if (how == sent::wrong_certificate) {
        only(paging_phase::cert_changed);
        return;
    }
    if (how != sent::answered || status != 200 || !paging_apply(s_work, s_reply, s_reply_len)) {
        only(how == sent::answered && status == 404 ? paging_phase::not_offered : paging_phase::unreachable);
        return;
    }
    if (s_work->phase == paging_phase::pair) {
        char input[100];
        paging_pair_input(seen.cert, s_key, input, sizeof input);
        uint8_t digest[32] = {};
        sha256(reinterpret_cast<const uint8_t *>(input), strlen(input), digest);
        paging_pair_code(digest, s_work->pair_code);
        memcpy(s_code_for, seen.cert, sizeof s_code_for);
        s_code_shown = true;
    } else {
        // Paired. The certificate kept is the one whose code the operator compared.
        if (!s_pin.set() && s_code_shown && memcmp(s_code_for, seen.cert, sizeof s_code_for) != 0) {
            only(paging_phase::cert_changed);
            return;
        }
        if (s_pin.keep(seen)) {
            save();
            ESP_LOGI(TAG, "paging: paired; the certificate and its key are kept");
        }
    }
    static paging_heard heard;   // only this task's
    if (heard.take(*s_work)) {
        chime_play(chime_kind::page);
    }
    publish();
}

void task(void *)
{
    uint32_t polled_at = 0;
    bool more = false;
    for (;;) {
        const bool woken = ulTaskNotifyTake(pdTRUE, pdMS_TO_TICKS(more ? 0 : 500)) != 0;
        paging_action next;
        xSemaphoreTake(s_lock, portMAX_DELAY);
        const bool again = s_again;
        s_again = false;
        if (again) {
            s_queue = paging_queue();   // they named the old pairing's list
        }
        const bool have = s_queue.pop(&next);
        s_busy = have;
        more = s_queue.count > 0;
        xSemaphoreGive(s_lock);
        if (again) {
            new_key();
            s_pin = {};
            s_code_shown = false;
            save();
            only(paging_phase::connecting);
            polled_at = 0;
        }
        if (have) {
            act(next);
            polled_at = 0;
        }
        if (more) {
            continue;   // send what is waiting before reading the list
        }
        const uint32_t wanted = s_wanted_at;
        if (wanted == 0 || now_ms() - wanted > kWantedMs) {
            polled_at = 0;
            continue;
        }
        if (polled_at == 0 || woken || now_ms() - polled_at >= kPollMs) {
            poll();
            polled_at = now_ms();
        }
    }
}

void queue(const char *what, const char *target, const char *label)
{
    if (s_task == nullptr || target == nullptr || !paging_id_ok(target)) {
        return;
    }
    xSemaphoreTake(s_lock, portMAX_DELAY);
    if (s_queue.count == 0 && !s_busy) {
        s_failed = false;
    }
    if (!s_queue.push(what, target, label)) {
        snprintf(s_message, sizeof s_message, "%.47s: Not sent, too many waiting", label);
        s_failed = true;
    } else if (!s_failed) {
        snprintf(s_message, sizeof s_message, "%.47s: Sending", label);
    }
    ++s_revision;
    xSemaphoreGive(s_lock);
    xTaskNotifyGive(s_task);
}

void *big(size_t n)
{
    return heap_caps_calloc_prefer(1, n, 2, MALLOC_CAP_SPIRAM | MALLOC_CAP_8BIT, MALLOC_CAP_DEFAULT);
}

// The memory and the task, taken the first time a paging pane shows: a panel on other feeds keeps the memory for them.
// What could not be had is asked for again at the next call.
void begin()
{
    if (s_lock == nullptr) {
        s_lock = xSemaphoreCreateMutex();
    }
    if (s_shown == nullptr) {
        s_shown = static_cast<paging_state *>(big(sizeof(paging_state)));
    }
    if (s_work == nullptr) {
        s_work = static_cast<paging_state *>(big(sizeof(paging_state)));
    }
    if (s_reply == nullptr) {
        s_reply = static_cast<char *>(big(kReplyBytes));
    }
    if (s_lock == nullptr || s_shown == nullptr || s_work == nullptr || s_reply == nullptr) {
        return;
    }
    load();
    // A TLS handshake needs the stack.
    if (xTaskCreatePinnedToCore(task, "paging", 10240, nullptr, 3, &s_task, 0) != pdPASS) {
        s_task = nullptr;
    }
}

}  // namespace

esp_err_t paging_client_start(const relay_settings_t &settings)
{
    if (!settings_panel_id_valid(settings.panel_id)) {
        return ESP_ERR_INVALID_STATE;
    }
    snprintf(s_id, sizeof s_id, "%s", settings.panel_id);
    return ESP_OK;
}

void paging_client_wanted()
{
    if (s_task == nullptr && s_id[0] != '\0') {
        begin();
    }
    const uint32_t t = now_ms();
    s_wanted_at = t != 0 ? t : 1;
}

bool paging_client_get(paging_state *out, uint32_t *revision)
{
    if (s_task == nullptr) {
        return false;
    }
    xSemaphoreTake(s_lock, portMAX_DELAY);
    const bool changed = *revision != s_revision;
    if (changed) {
        memcpy(static_cast<void *>(out), s_shown, sizeof *out);
        *revision = s_revision;
    }
    xSemaphoreGive(s_lock);
    return changed;
}

void paging_client_message(char *out, size_t cap)
{
    if (s_task == nullptr) {
        snprintf(out, cap, "%s", "");
        return;
    }
    xSemaphoreTake(s_lock, portMAX_DELAY);
    snprintf(out, cap, "%s", s_message);
    xSemaphoreGive(s_lock);
}

void paging_client_page(const char *kid, const char *name)
{
    queue("page", kid, name);
}

void paging_client_arrived(const char *page, const char *code)
{
    queue("arrived", page, code);
}

void paging_client_pair_again()
{
    if (s_task == nullptr) {
        return;
    }
    xSemaphoreTake(s_lock, portMAX_DELAY);
    s_again = true;
    xSemaphoreGive(s_lock);
    xTaskNotifyGive(s_task);
}

#endif  // CONFIG_RELAY_PAGING
