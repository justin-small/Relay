#include "mixer_client.h"
#if CONFIG_IDF_TARGET_ESP32P4
#include <atomic>
#include <new>

#include "esp_heap_caps.h"
#include "esp_timer.h"
#include "esp_tls.h"
#include "feeds.h"
#include "freertos/FreeRTOS.h"
#include "freertos/semphr.h"
#include "freertos/task.h"
#include "image_hash.h"
#include "mbedtls/ssl.h"
#include "nvs.h"
#include "panel_lock.h"

namespace mixer {
namespace {
Config config;
constexpr size_t buffer_size = 48 * 1024;
struct Work {
    Wall walls[2];
    char event[buffer_size];
    char reply[buffer_size];
    Status status;
    int active = 0;
    uint32_t revision = 0;
    uint32_t seen = 0;
    uint32_t notice_at = 0;
    uint32_t selection = 0;
    uint32_t epoch = 0;
    bool armed = false;
    const char *link = "Connecting to mixer";
};
Work *work;
SemaphoreHandle_t mutex;
TaskHandle_t stream_task, control_task;
std::atomic<uint32_t> wanted;
uint32_t now() { return esp_timer_get_time() / 1000; }
struct Lock {
    Lock() { xSemaphoreTake(mutex, portMAX_DELAY); }
    ~Lock() { xSemaphoreGive(mutex); }
};
struct Job {
    Action action;
    int input, value, before;
    uint32_t issued, epoch, selection;
};
Job pending;

bool fresh()
{
    return !work->link && now() - work->seen < 16000 && work->walls[work->active].meta.connected;
}

bool valid(const Job &j)
{
    if (!fresh() || now() - j.issued > 3000 || now() - wanted.load() > 1500 ||
        j.input < 1 || j.input > inputs) return false;
    const auto &t = work->walls[work->active].by_input[j.input];
    if (!*t.num) return false;
    if (j.action == Action::processing) return j.selection == work->selection && j.input == work->status.selected;
    if (!work->armed || panel_lock_refuses() || j.epoch != work->epoch) return false;
    return j.action == Action::mute ? t.mute != desk_mute::unknown && (t.mute == desk_mute::muted) == j.before
                                    : t.has_db && t.db10 == j.before;
}

void drop_link(const char *why)
{
    Lock lock;
    work->link = why;
    work->armed = false;
    ++work->epoch;
    ++work->revision;
    work->status.detail[0] = 0;
}

void on_event(void *, const caption_sse_event &event)
{
    int next = 1 - work->active;
    if (event.oversize || !parse_wall(work->walls[next], event.data, event.len)) {
        drop_link("Invalid desk feed");
        return;
    }
    Lock lock;
    work->active = next;
    work->link = nullptr;
    work->seen = now();
    ++work->revision;
    if (!work->walls[next].meta.connected) {
        ++work->epoch;
        work->armed = false;
        work->status.detail[0] = 0;
    }
}

void heartbeat(void *, const char *)
{
    Lock lock;
    if (!work->link) work->seen = now();
}

struct Response {
    caption_sse *events;
    size_t used = 0;
    bool overflow = false;
};
void body(void *ctx, const char *data, size_t len)
{
    auto &r = *static_cast<Response *>(ctx);
    if (r.events) r.events->feed(data, len, on_event, heartbeat, nullptr);
    else if (len >= buffer_size - r.used) r.overflow = true;
    else {
        memcpy(work->reply + r.used, data, len);
        r.used += len;
        work->reply[r.used] = 0;
    }
}

// The same certificate check protects the strip identities and the commands.
// Never send a token before checking the pin, follow redirects or retry writes.
int exchange(esp_tls_t *tls, const Job *job, Response &r)
{
    char url[160], host[160];
    uint16_t viewer = 0;
    if (!feeds_relay_url(url, sizeof url) || !caption_url_split(url, host, sizeof host, &viewer)) return 0;
    for (const char *ch = host; *ch; ++ch) {
        if (!alphanumeric(*ch) && *ch != '.' && *ch != '-') return 0;
    }
    esp_tls_cfg_t cfg = {};
    cfg.timeout_ms = job ? 5000 : 16000;
    cfg.skip_common_name = true;
    if (esp_tls_conn_new_sync(host, strlen(host), config.port, &cfg, tls) != 1) return 0;
    auto *ssl = static_cast<mbedtls_ssl_context *>(esp_tls_get_ssl_context(tls));
    auto *cert = ssl ? mbedtls_ssl_get_peer_cert(ssl) : nullptr;
    if (!cert) return -1;
    image_hash hash = {};
    uint8_t digest[32];
    hash.start();
    hash.update(cert->raw.p, cert->raw.len);
    hash.finish(digest);
    hash.release();
    if (memcmp(digest, config.pin, sizeof digest)) return -1;
    char path[128], payload[96] = {}, req[640];
    const bool post = job && job->action != Action::processing;
    if (!job) {
        snprintf(path, sizeof path, "/stream?stream=desk&view=wall&desk=%s&whole=1", config.ref);
    } else if (post) {
        snprintf(path, sizeof path, "/api/admin/audio_mixers/%s/control", config.id);
        if (!command(payload, sizeof payload, job->action, job->input, job->value)) return -2;
    } else {
        snprintf(path, sizeof path, "/api/admin/audio_mixers/%s/channel/%d", config.id, job->input);
    }
    const int size = snprintf(req, sizeof req, "%s %s HTTP/1.1\r\nHost: %s:%u\r\n%s%s%s"
        "Content-Type: application/json\r\nContent-Length: %u\r\nConnection: close\r\n\r\n%s",
        post ? "POST" : "GET", path, host, config.port, job ? "Authorization: Bearer " : "",
        job ? config.token : "", job ? "\r\n" : "", static_cast<unsigned>(strlen(payload)), payload);
    if (size < 1 || size >= static_cast<int>(sizeof req)) return 0;
    if (job) {
        Lock lock;
        if (!valid(*job)) return -2;
    }
    for (int done = 0; done < size;) {
        const int wrote = esp_tls_conn_write(tls, req + done, size - done);
        if (wrote <= 0) return 0;
        done += wrote;
    }
    caption_http http;
    char buf[1024];
    const uint32_t start = now();
    while (job ? now() - start < 8000 : now() - wanted.load() < 2000) {
        const int got = esp_tls_conn_read(tls, buf, sizeof buf);
        if (got == ESP_TLS_ERR_SSL_WANT_READ) continue;
        if (got <= 0) break;
        if (!http.feed(buf, got, body, &r) || r.overflow) return 0;
        if (http.status() >= 300 || http.state() == caption_http::phase::done) break;
        if (!job && now() - start > 17000) {
            Lock lock;
            if (work->link || now() - work->seen > 16000) return 0;
        }
    }
    return http.status();
}

int send(const Job *job, Response &r)
{
    auto *tls = esp_tls_init();
    if (!tls) return 0;
    const int code = exchange(tls, job, r);
    esp_tls_conn_destroy(tls);
    return code;
}

void stream(void *)
{
    for (;;) {
        if (now() - wanted.load() < 2000) {
            caption_sse events(work->event, buffer_size);
            Response r{&events};
            const int code = send(nullptr, r);
            drop_link(code == -1 ? "Mixer certificate changed" : "Mixer stream offline");
        }
        vTaskDelay(pdMS_TO_TICKS(1000));
    }
}

void control(void *)
{
    for (;;) {
        ulTaskNotifyTake(pdTRUE, portMAX_DELAY);
        Job j;
        {
            Lock lock;
            j = pending;
        }
        Response r{nullptr};
        const int code = send(&j, r);
        char result[384] = {};
        const bool info = j.action == Action::processing;
        const bool ok = code == 200 && (info ? processing(work->reply, r.used, j.input, result, sizeof result)
                                             : r.used && strstr(work->reply, "\"ok\":true"));
        Lock lock;
        auto &s = work->status;
        s.busy = false;
        ++work->revision;
        const char *why = code == 401 || code == 403 ? "Check mixer token and permissions" :
                          code == -1 ? "Certificate mismatch" : code == -2 ? "State changed. Try again." :
                          info ? "Processing unavailable. Check Avantis AH-Net." : "Change not confirmed. Check desk.";
        if (info) {
            if (j.selection == work->selection && fresh())
                snprintf(s.detail, sizeof s.detail, "%s", ok ? result : why);
        } else {
            work->notice_at = now();
            snprintf(s.notice, sizeof s.notice, "IP %d   %s", j.input, ok ? "Sent" : why);
            if (!ok) {
                ++work->epoch;
                work->armed = false;
            }
        }
    }
}
} // namespace

void load()
{
    nvs_handle_t h;
    if (nvs_open("mixer", NVS_READONLY, &h) != ESP_OK) return;
    char form[1537];
    size_t size = sizeof form;
    if (nvs_get_str(h, "setup", form, &size) == ESP_OK) configure(config, form);
    nvs_close(h);
}

bool save(const char *form)
{
    Config candidate;
    bool clear = !strcmp(form, "clear=yes");
    if (!clear && !configure(candidate, form)) return false;
    nvs_handle_t h;
    if (nvs_open("mixer", NVS_READWRITE, &h) != ESP_OK) return false;
    auto err = clear ? nvs_erase_all(h) : nvs_set_str(h, "setup", form);
    const bool ok = err == ESP_OK && nvs_commit(h) == ESP_OK;
    nvs_close(h);
    return ok;
}

bool matches(const char *pick)
{
    if (!config.port || !desk_wall_pick_ok(pick) || strncmp(pick, config.ref, kDeskRefLen)) return false;
    if (!work) {
        void *mem = heap_caps_calloc(1, sizeof(Work), MALLOC_CAP_SPIRAM | MALLOC_CAP_8BIT);
        if (!mem) return false;
        work = new (mem) Work;
    }
    if (!mutex) mutex = xSemaphoreCreateMutex();
    if (!mutex) return false;
    wanted = now();
    if (!stream_task && xTaskCreatePinnedToCore(stream, "mix_feed", 10240, nullptr, 3, &stream_task, 0) != pdPASS) return false;
    if (!control_task && xTaskCreatePinnedToCore(control, "mix_ctrl", 10240, nullptr, 3, &control_task, 0) != pdPASS) return false;
    return true;
}

void read(int page, int bank, desk_state &snapshot, Status &status)
{
    wanted = now();
    Lock lock;
    pick(work->walls[work->active], page, bank >= 1 && bank <= 3 ? config.banks[bank-1] : nullptr, snapshot);
    snapshot.changes = work->revision;
    if (!work->status.busy && work->status.notice[0] && now() - work->notice_at > 3500) {
        work->status.notice[0] = 0;
        snapshot.changes = ++work->revision;
    }
    status = work->status;
    status.online = fresh();
    status.armed = work->armed;
    if (!status.online) snprintf(status.notice, sizeof status.notice, "%s", work->link ? work->link : "Desk offline");
}

void select(int input)
{
    Lock lock;
    ++work->selection;
    work->status.selected = input;
    if (!work->status.busy) work->status.notice[0] = 0;
    work->status.detail[0] = 0;
    ++work->revision;
}

void arm(bool enabled)
{
    Lock lock;
    ++work->epoch;
    work->armed = enabled && fresh() && !panel_lock_refuses();
    work->status.notice[0] = 0;
    ++work->revision;
}

bool request(Action action, int input, int value, int before)
{
    Lock lock;
    Job j{action, input, value, before, now(), work->epoch, work->selection};
    auto &s = work->status;
    if (s.busy || !valid(j)) return false;
    pending = j;
    s.busy = true;
    ++work->revision;
    snprintf(s.notice, sizeof s.notice, "%s", action == Action::processing ? "" : "Sending...");
    xTaskNotifyGive(control_task);
    return true;
}
} // namespace mixer
#endif
