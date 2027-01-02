// The sound desk's client: `mixer_client.h` says what it does.

#include "mixer_client.h"

#if CONFIG_IDF_TARGET_ESP32P4

#include <sys/select.h>

#include <atomic>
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
#include "panel_lock.h"

namespace mixer {
namespace {

const char *TAG = "mixer";

constexpr size_t kBuffer = 48 * 1024;      // the longest event or answer: 344 strips, or 500 scenes
constexpr uint32_t kWantedMs = 2000;       // a pane that has not ticked for this long is gone
constexpr uint32_t kFreshMs = 16000;       // Relay says something every 10 s
constexpr uint32_t kNoticeMs = 4000;
constexpr uint32_t kRetryMs = 2000;

// What is kept in NVS, and the certificate. The tasks and the screen both read it: under `s_lock`.
struct Kept {
    char key[kPagingKeyBytes] = {};
    char ref[kDeskRefLen + 1] = {};        // the desk this panel is paired with, empty until it is
    relay_pin pin;
    bool old_token = false;
    Bank banks[kBanks];
};

enum class Ask : uint8_t { change, channel, sends, scenes };

struct Request {
    Ask ask = Ask::change;
    Job job;
    int input = 0;
    char to[kKeyBytes] = {};
    uint32_t issued = 0;
    uint32_t epoch = 0;
    uint32_t turn = 0;
};

// In PSRAM, taken the first time the pane shows.
struct Work {
    Desk desks[2];             // one on show, one being read into
    Levels levels;
    Channel channels[2];
    Sends sends[2];
    Scenes scenes[2];
    int desk = 0, channel = 0, sends_at = 0, scenes_at = 0;
    Status status;
    uint32_t heard = 0;        // when the stream last said anything
    uint32_t notice_at = 0;
    uint32_t epoch = 0;        // moves whenever a change asked before is no longer meant
    char event[kBuffer];       // the stream task's
    char answer[kBuffer];      // the stream task's, for `state`
    char reply[kBuffer];       // the request task's
};

char s_id[33] = {};
Kept s_kept;
Work *s_w = nullptr;
SemaphoreHandle_t s_lock = nullptr;
TaskHandle_t s_stream = nullptr;
TaskHandle_t s_control = nullptr;
Request s_change, s_read;                  // at most one of each: a change waits for a reading to end
bool s_reading = false;
std::atomic<uint32_t> s_wanted{0};
char s_ref[kDeskRefLen + 1] = {};          // the pane's desk
bool s_pairing = false;                    // the person at the panel asked to pair
bool s_new_key = false;
uint8_t s_code_for[32] = {};               // the certificate the code on the glass was made with
bool s_code_shown = false;
std::atomic<uint32_t> s_since{0};          // when the pane turned to this desk
std::atomic<uint32_t> s_turn{0};           // moves when the pane turns to another desk: what was asked of the last one is not its

uint32_t now() { return static_cast<uint32_t>(esp_timer_get_time() / 1000); }

struct Lock {
    Lock() { xSemaphoreTake(s_lock, portMAX_DELAY); }
    ~Lock() { xSemaphoreGive(s_lock); }
};

bool wanted() { return s_wanted != 0 && now() - s_wanted < kWantedMs; }

void sha256(const uint8_t *data, size_t n, uint8_t (&out)[32])
{
    image_hash h = {};
    h.start();
    h.update(data, n);
    h.finish(out);
    h.release();
}

// ---- NVS ----------------------------------------------------------------------------------------------------------------

// The pairing, from a copy made under the lock. The old setup, with its API token, goes once the panel is paired.
bool save_pairing(const Kept &k)
{
    nvs_handle_t h;
    if (nvs_open("mixer", NVS_READWRITE, &h) != ESP_OK) {
        return false;
    }
    bool ok = nvs_set_str(h, "key", k.key) == ESP_OK && nvs_set_str(h, "ref", k.ref) == ESP_OK;
    if (k.pin.set()) {
        ok = ok && nvs_set_blob(h, "pin", k.pin.kept.cert, sizeof k.pin.kept.cert) == ESP_OK &&
             nvs_set_blob(h, "kpin", k.pin.kept.key, sizeof k.pin.kept.key) == ESP_OK;
    } else {
        nvs_erase_key(h, "pin");
        nvs_erase_key(h, "kpin");
    }
    if (ok && k.ref[0] != '\0') {
        nvs_erase_key(h, "setup");
    }
    ok = nvs_commit(h) == ESP_OK && ok;
    nvs_close(h);
    return ok;
}

bool store_banks(const Bank (&banks)[kBanks])
{
    char text[kBanksText];
    banks_write(banks, text);
    nvs_handle_t h;
    if (nvs_open("mixer", NVS_READWRITE, &h) != ESP_OK) {
        return false;
    }
    const bool ok = nvs_set_str(h, "banks", text) == ESP_OK && nvs_commit(h) == ESP_OK;
    nvs_close(h);
    return ok;
}

// ---- what is on show ------------------------------------------------------------------------------------------------------

// Under the lock.
bool online()
{
    return s_w->status.phase == Phase::ok && now() - s_w->heard < kFreshMs && s_w->desks[s_w->desk].connected;
}

void disarm()
{
    s_w->status.armed = false;
    ++s_w->epoch;
}

void say(bool failed, const char *words)
{
    snprintf(s_w->status.notice, sizeof s_w->status.notice, "%s", words);
    s_w->status.failed = failed;
    s_w->notice_at = now();
}

void set_phase(Phase p)
{
    Lock lock;
    if (s_w->status.phase != p) {
        ESP_LOGI(TAG, "mixer: phase %d", static_cast<int>(p));
        s_w->status.phase = p;
        if (p != Phase::ok) {
            disarm();
            s_w->levels.clear();
            ++s_w->status.levels_rev;
        }
    }
}

// ---- the connection ---------------------------------------------------------------------------------------------------------

struct Sink {
    caption_sse *events = nullptr;
    char *text = nullptr;
    size_t used = 0;
    bool overflow = false;
    bool ended = false;            // Relay said the pairing is over
    uint32_t turn = 0;             // the events': the desk they are of
};

// One desk event. Reads into the copy nobody shows.
void on_event(void *ctx, const caption_sse_event &event)
{
    Sink &sink = *static_cast<Sink *>(ctx);
    if (event.oversize) {
        return;
    }
    const char *e = event.data + event.len;
    char type[12];
    desk_read_text(event.data, e, "type", type, sizeof type);
    if (strcmp(type, "unpaired") == 0) {
        sink.ended = true;
        return;
    }
    if (strcmp(type, "levels") == 0) {
        Lock lock;
        if (sink.turn != s_turn) {
            return;
        }
        if (parse_levels(&s_w->levels, event.data, event.len, s_w->desks[s_w->desk].can.full_scale, now())) {
            ++s_w->status.levels_rev;
            s_w->heard = now();
        }
        return;
    }
    Desk &next = s_w->desks[1 - s_w->desk];
    if (!parse_desk(&next, event.data, event.len)) {
        return;
    }
    Lock lock;
    if (sink.turn != s_turn) {
        return;
    }
    const Desk &was = s_w->desks[s_w->desk];
    bool same = was.count == next.count;
    for (int i = 0; same && i < next.count; ++i) {
        same = strcmp(was.strips[i].key, next.strips[i].key) == 0;
    }
    if (!same || !next.connected) {
        s_w->levels.clear();       // they were in the old strips' order
        ++s_w->status.levels_rev;
    }
    if (!next.connected || !next.mix) {
        disarm();
    }
    s_w->desk = 1 - s_w->desk;
    ++s_w->status.desk_rev;
    s_w->heard = now();
    if (s_w->status.phase != Phase::ok) {
        ESP_LOGI(TAG, "mixer: %d strips, %s", next.count, next.connected ? "connected" : "desk away");
        s_w->status.phase = Phase::ok;
    }
}

void on_comment(void *, const char *)
{
    Lock lock;
    s_w->heard = now();
}

void on_body(void *ctx, const char *data, size_t len)
{
    Sink &s = *static_cast<Sink *>(ctx);
    if (s.events != nullptr) {
        s.events->feed(data, len, on_event, on_comment, &s);
    } else if (len >= kBuffer - s.used) {
        s.overflow = true;
    } else {
        memcpy(s.text + s.used, data, len);
        s.used += len;
        s.text[s.used] = '\0';
    }
}

enum class sent : uint8_t { answered, unreachable, wrong_certificate, dropped };

bool meant(const Request &r);

// Whether the connection has something to read within half a second, so a stream is left soon after nobody wants it.
bool readable(esp_tls_t *tls)
{
    int fd = -1;
    if (esp_tls_get_bytes_avail(tls) > 0 || esp_tls_get_conn_sockfd(tls, &fd) != ESP_OK || fd < 0) {
        return true;               // a broken connection is the read's to report
    }
    fd_set set;
    FD_ZERO(&set);
    FD_SET(fd, &set);
    timeval wait = {0, 500000};
    return select(fd + 1, &set, nullptr, nullptr, &wait) != 0;
}

// One POST over TLS. **The certificate is checked before a byte of the key leaves.** Without one to check it against only a
// pairing request may go, and its code is made from the certificate that was seen. Nothing is sent twice.
sent post(const char *what, const char *members, const Request *change, Sink &sink, int *status, relay_seen *seen)
{
    *status = 0;
    char url[sizeof(relay_settings_t::relay_addr)], host[sizeof(relay_settings_t::relay_addr)];
    uint16_t http_port = 0;
    const uint16_t port = feeds_desk_port();
    if (port == 0 || !feeds_relay_url(url, sizeof url) || !captions_has_address() || !caption_url_split(url, host, sizeof host, &http_port)) {
        return sent::unreachable;
    }
    Kept kept;
    {
        Lock lock;
        kept = s_kept;
    }
    esp_tls_cfg_t cfg = {};
    cfg.timeout_ms = sink.events != nullptr ? static_cast<int>(kFreshMs) : 5000;
    cfg.skip_common_name = true;   // Relay's own certificate: it is pinned instead
    esp_tls_t *tls = esp_tls_init();
    if (tls == nullptr) {
        return sent::unreachable;
    }
    sent out = sent::unreachable;
    if (esp_tls_conn_new_sync(host, static_cast<int>(strlen(host)), port, &cfg, tls) == 1) {
        auto *ssl = static_cast<mbedtls_ssl_context *>(esp_tls_get_ssl_context(tls));
        const mbedtls_x509_crt *cert = ssl != nullptr ? mbedtls_ssl_get_peer_cert(ssl) : nullptr;
        if (cert != nullptr) {
            sha256(cert->raw.p, cert->raw.len, seen->cert);
            sha256(cert->pk_raw.p, cert->pk_raw.len, seen->key);
        }
        char req[768];
        const size_t n = request(req, sizeof req, host, port, what, s_id, kept.key, members, RELAY_FW_VERSION);
        bool go = true;
        if (change != nullptr) {
            Lock lock;             // the handshake took a while: is it still meant?
            go = meant(*change);
        }
        if (cert == nullptr || n == 0) {
            // nothing to check, or nothing to say
        } else if (kept.pin.set() ? !kept.pin.matches(*seen) : strcmp(what, "state") != 0) {
            out = sent::wrong_certificate;
        } else if (!go) {
            out = sent::dropped;
        } else {
            size_t done = 0;
            while (done < n) {
                const ssize_t w = esp_tls_conn_write(tls, req + done, n - done);
                if (w <= 0) {
                    break;
                }
                done += static_cast<size_t>(w);
            }
            auto *http = new (std::nothrow) caption_http();
            if (http != nullptr && done == n) {
                char buf[1024];
                const uint32_t start = now();
                uint32_t said = start;
                while (sink.events != nullptr ? wanted() && sink.turn == s_turn && now() - said < kFreshMs : now() - start < 15000) {
                    if (sink.events != nullptr && !readable(tls)) {
                        continue;
                    }
                    const ssize_t got = esp_tls_conn_read(tls, buf, sizeof buf);
                    if (got == ESP_TLS_ERR_SSL_WANT_READ) {
                        continue;
                    }
                    if (got <= 0 || !http->feed(buf, static_cast<size_t>(got), on_body, &sink) || sink.overflow || sink.ended ||
                        http->state() == caption_http::phase::done || (sink.events != nullptr && http->status() >= 300)) {
                        break;
                    }
                    said = now();
                }
                *status = http->status();
                // A JSON answer cut short is no answer: a change is then not known to have been made.
                if (*status != 0 && !sink.overflow && (sink.events != nullptr || http->state() == caption_http::phase::done || whole_object(sink.text, sink.used))) {
                    out = sent::answered;
                }
            }
            delete http;
        }
    }
    esp_tls_conn_destroy(tls);
    memset(kept.key, 0, sizeof kept.key);
    return out;
}

// ---- the stream's task --------------------------------------------------------------------------------------------------------

// Ask Relay whether the panel is paired yet, and show the code meanwhile.
void ask_to_pair()
{
    char members[64], ref[kDeskRefLen + 1];
    {
        Lock lock;
        snprintf(ref, sizeof ref, "%s", s_ref);
        if (s_new_key) {
            s_new_key = false;
            uint8_t raw[16];
            esp_fill_random(raw, sizeof raw);
            for (int i = 0; i < 16; ++i) {
                snprintf(s_kept.key + 2 * i, 3, "%02x", raw[i]);
            }
            s_kept.pin = relay_pin();
            s_kept.ref[0] = '\0';
            s_code_shown = false;
            save_pairing(s_kept);
        }
    }
    snprintf(members, sizeof members, R"(,"pair":true,"desk":"%s")", ref);
    Sink sink;
    sink.text = s_w->answer;
    int status = 0;
    relay_seen seen;
    const sent how = post("state", members, nullptr, sink, &status, &seen);
    if (how == sent::wrong_certificate) {
        set_phase(Phase::cert_changed);
        return;
    }
    if (how != sent::answered || status != 200) {
        set_phase(how == sent::answered && status == 404 ? Phase::not_offered : Phase::unreachable);
        return;
    }
    char name[8];
    const Phase p = read_state(s_w->answer, sink.used, name, sizeof name);
    if (p == Phase::pair) {
        char input[100], code[kPagingPairCodeBytes];
        uint8_t digest[32] = {};
        Lock lock;
        paging_pair_input(seen.cert, s_kept.key, input, sizeof input);
        sha256(reinterpret_cast<const uint8_t *>(input), strlen(input), digest);
        paging_pair_code(digest, code);
        snprintf(s_w->status.code, sizeof s_w->status.code, "%s", code);
        memcpy(s_code_for, seen.cert, sizeof s_code_for);
        s_code_shown = true;
        s_w->status.phase = Phase::pair;
        return;
    }
    if (p != Phase::ok) {
        if (p == Phase::expired || p == Phase::no_desk) {
            Lock lock;
            s_pairing = false;
        }
        set_phase(p == Phase::revoked ? Phase::unreachable : p);
        return;
    }
    // Paired. The certificate kept is the one whose code the operator compared.
    Lock lock;
    if (!s_code_shown || memcmp(s_code_for, seen.cert, sizeof s_code_for) != 0) {
        s_pairing = false;
        s_w->status.phase = Phase::cert_changed;
        return;
    }
    s_kept.pin.keep(seen);
    snprintf(s_kept.ref, sizeof s_kept.ref, "%s", ref);
    if (save_pairing(s_kept)) {
        s_kept.old_token = false;
    }
    s_pairing = false;
    s_w->status.code[0] = '\0';
    s_w->status.old_token = s_kept.old_token;
    s_w->status.phase = Phase::connecting;
    ESP_LOGI(TAG, "mixer: paired; the certificate and its key are kept");
}

void follow(uint32_t turn)
{
    caption_sse events(s_w->event, kBuffer);
    Sink sink;
    sink.events = &events;
    sink.turn = turn;
    int status = 0;
    relay_seen seen;
    const sent how = post("wall", "", nullptr, sink, &status, &seen);
    if (turn != s_turn) {
        // the pane turned to another desk: how this one ended says nothing about it
    } else if (how == sent::wrong_certificate) {
        set_phase(Phase::cert_changed);
    } else if (sink.ended || (how == sent::answered && status == 403)) {
        set_phase(Phase::revoked);
    } else if (how == sent::answered && status == 404) {
        set_phase(Phase::not_offered);
    } else if (wanted()) {
        // A renewed certificate with the same key is Relay's: remembered, so the next one is checked against it.
        if (how == sent::answered && status == 200) {
            Lock lock;
            if (s_kept.pin.keep(seen)) {
                save_pairing(s_kept);
            }
        }
        set_phase(Phase::unreachable);
    }
}

void stream_task(void *)
{
    for (;;) {
        ulTaskNotifyTake(pdTRUE, pdMS_TO_TICKS(s_w->status.phase == Phase::connecting ? 100 : kRetryMs));
        if (!wanted()) {
            continue;
        }
        bool pairing, mine, other;
        uint32_t turn;
        {
            Lock lock;
            pairing = s_pairing;
            mine = s_kept.ref[0] != '\0' && strcmp(s_kept.ref, s_ref) == 0;
            other = s_kept.ref[0] != '\0' && !mine;
            turn = s_turn;
        }
        if ((pairing || mine) && feeds_desk_port() == 0) {
            // Relay's offer is read a moment after the start.
            set_phase(now() - s_since < 15000 ? Phase::connecting : Phase::not_offered);
        } else if (pairing) {
            ask_to_pair();
        } else if (mine) {
            const Phase p = s_w->status.phase;
            // These two wait for the person at the panel; the rest are tried again.
            if (p != Phase::cert_changed && p != Phase::revoked) {
                follow(turn);
            }
        } else if (other) {
            set_phase(Phase::other_desk);
        } else if (!phase_can_pair(s_w->status.phase) && s_w->status.phase != Phase::no_desk) {
            set_phase(Phase::off);
        }
    }
}

// ---- one request at a time -----------------------------------------------------------------------------------------------------

// Whether a change may still go: asked a moment ago, armed since, and the strip where the finger found it. Under the lock.
bool meant(const Request &r)
{
    const Desk &d = s_w->desks[s_w->desk];
    return online() && wanted() && now() - r.issued < 6000 && r.epoch == s_w->epoch && s_w->status.armed && !panel_lock_refuses() &&
           d.mix && (d.full || !needs_full(r.job.action)) && unmoved(r.job, d);
}

void answer_change(const Request &r, sent how, int status, size_t used)
{
    char words[96] = {};
    if (how == sent::answered && status != 200) {
        desk_read_text(s_w->reply, s_w->reply + used, "error", words, sizeof words);
    }
    const char *why = how == sent::dropped             ? "Not sent: the desk changed first. Look again and retry."
                      : how == sent::wrong_certificate ? "Not sent: Relay's certificate changed"
                      : how == sent::unreachable       ? "Relay did not answer. Check the desk before trying again."
                      : words[0] != '\0'               ? words
                                                       : "Relay refused it";
    const bool ok = how == sent::answered && status == 200;
    ESP_LOGI(TAG, "mixer: change %d answered %d", static_cast<int>(r.job.action), status);
    Lock lock;
    char place[16] = {}, text[96];
    strip_place(r.job.strip, place, sizeof place);
    snprintf(text, sizeof text, "%s%s%s", place, place[0] ? ": " : "", ok ? "Sent" : why);
    say(!ok, text);
    if (!ok && how != sent::answered) {
        disarm();   // what became of it is not known
    }
}

void control_task(void *)
{
    for (;;) {
        ulTaskNotifyTake(pdFALSE, portMAX_DELAY);   // one for each request
        Request r;
        {
            Lock lock;
            r = s_w->status.busy ? s_change : s_read;
        }
        char members[224] = {};
        const char *what = "control";
        bool whole = true;
        switch (r.ask) {
        case Ask::change: whole = job_json(r.job, members, sizeof members) > 0; break;
        case Ask::channel: what = "channel"; snprintf(members, sizeof members, R"(,"n":%d)", r.input); break;
        case Ask::sends: what = "sends"; snprintf(members, sizeof members, R"(,"to":"%s")", r.to); break;
        case Ask::scenes: what = "scenes"; break;
        }
        Sink sink;
        sink.text = s_w->reply;
        s_w->reply[0] = '\0';
        int status = 0;
        relay_seen seen;
        const sent how = whole ? post(what, members, r.ask == Ask::change ? &r : nullptr, sink, &status, &seen) : sent::dropped;
        bool ok = how == sent::answered && status == 200;
        if (r.ask == Ask::change) {
            answer_change(r, how, status, sink.used);
        } else {
            // Each is read into the copy nobody shows.
            if (r.ask == Ask::channel) {
                ok = ok && parse_channel(&s_w->channels[1 - s_w->channel], r.input, s_w->reply, sink.used);
            } else if (r.ask == Ask::sends) {
                ok = ok && parse_sends(&s_w->sends[1 - s_w->sends_at], s_w->reply, sink.used, now());
            } else {
                ok = ok && parse_scenes(&s_w->scenes[1 - s_w->scenes_at], s_w->reply, sink.used);
            }
            char words[96] = {};
            if (!ok) {
                desk_read_text(s_w->reply, s_w->reply + sink.used, "error", words, sizeof words);
                ESP_LOGW(TAG, "mixer: reading %s failed: %d, answered %d, %u bytes", what, static_cast<int>(how), status,
                         static_cast<unsigned>(sink.used));
            }
            Lock lock;
            if (r.turn != s_turn) {
                // read from the desk the pane has turned away from
            } else if (ok) {
                int &at = r.ask == Ask::channel ? s_w->channel : r.ask == Ask::sends ? s_w->sends_at : s_w->scenes_at;
                at = 1 - at;
            } else {
                say(true, words[0] != '\0' ? words : "The desk could not be read");
                // What was read of it before is no longer known to be so.
                if (r.ask == Ask::channel) {
                    reset(&s_w->channels[s_w->channel]);
                } else if (r.ask == Ask::sends) {
                    reset(&s_w->sends[s_w->sends_at]);
                }
            }
            ++s_w->status.read_rev;
        }
        Lock lock;
        (r.ask == Ask::change ? s_w->status.busy : s_reading) = false;
    }
}

bool ask(Request r)
{
    if (s_w == nullptr || s_control == nullptr) {
        return false;
    }
    Lock lock;
    r.issued = now();
    r.epoch = s_w->epoch;
    r.turn = s_turn;
    const bool change = r.ask == Ask::change;
    if (s_w->status.busy || (change ? !meant(r) : s_reading || !online())) {
        return false;
    }
    (change ? s_change : s_read) = r;
    (change ? s_w->status.busy : s_reading) = true;
    if (change) {
        say(false, "Sending");
    }
    xTaskNotifyGive(s_control);
    return true;
}

// The memory and the tasks, taken the first time the pane shows. What could not be had is asked for again next time.
bool begin()
{
    if (s_lock == nullptr) {
        s_lock = xSemaphoreCreateMutex();
    }
    if (s_lock != nullptr && s_w == nullptr) {
        void *mem = heap_caps_calloc(1, sizeof(Work), MALLOC_CAP_SPIRAM | MALLOC_CAP_8BIT);
        if (mem != nullptr) {
            s_w = new (mem) Work;
            s_w->levels.clear();
            s_w->status.old_token = s_kept.old_token;
            s_w->status.phase = Phase::connecting;
        }
    }
    if (s_w == nullptr) {
        return false;
    }
    // A TLS handshake needs the stack.
    if (s_stream == nullptr && xTaskCreatePinnedToCore(stream_task, "mix_feed", 10240, nullptr, 3, &s_stream, 0) != pdPASS) {
        s_stream = nullptr;
    }
    if (s_control == nullptr && xTaskCreatePinnedToCore(control_task, "mix_ctrl", 10240, nullptr, 3, &s_control, 0) != pdPASS) {
        s_control = nullptr;
    }
    return s_stream != nullptr && s_control != nullptr;
}

}  // namespace

void load(const char *panel_id)
{
    snprintf(s_id, sizeof s_id, "%s", panel_id);
    nvs_handle_t h;
    if (nvs_open("mixer", NVS_READONLY, &h) != ESP_OK) {
        return;
    }
    Kept k;
    size_t n = sizeof k.key;
    const bool key = nvs_get_str(h, "key", k.key, &n) == ESP_OK && settings_panel_id_valid(k.key);
    n = sizeof k.pin.kept.cert;
    k.pin.has_cert = nvs_get_blob(h, "pin", k.pin.kept.cert, &n) == ESP_OK && n == sizeof k.pin.kept.cert;
    n = sizeof k.pin.kept.key;
    k.pin.has_key = nvs_get_blob(h, "kpin", k.pin.kept.key, &n) == ESP_OK && n == sizeof k.pin.kept.key;
    n = sizeof k.ref;
    // A pairing is whole or it is none.
    if (nvs_get_str(h, "ref", k.ref, &n) != ESP_OK || !key || !k.pin.set()) {
        k.ref[0] = '\0';
        k.key[0] = '\0';
        k.pin = relay_pin();
    }
    char text[kBanksText];
    n = sizeof text;
    const bool banks = nvs_get_str(h, "banks", text, &n) == ESP_OK && banks_read(text, k.banks);
    bool moved = false;
    // A panel set up before pairing (#1276): its banks are kept, and its token goes when it is paired.
    static EXT_RAM_BSS_ATTR char form[1537];
    n = sizeof form;
    if (nvs_get_str(h, "setup", form, &n) == ESP_OK) {
        k.old_token = true;
        moved = !banks && banks_from_form(form, k.banks);
    }
    memset(form, 0, sizeof form);
    nvs_close(h);
    s_kept = k;
    if (moved) {
        const bool kept = store_banks(k.banks);
        ESP_LOGI(TAG, "mixer: the banks of the old setup are %s", kept ? "kept" : "not saved yet");
    }
    if (k.old_token && k.ref[0] != '\0') {
        s_kept.old_token = !save_pairing(k);   // the restart came between the two
    }
}

bool want(const char *pick)
{
    if (!desk_wall_pick_ok(pick) || !settings_panel_id_valid(s_id) || !begin()) {
        return false;
    }
    Lock lock;
    if (strncmp(s_ref, pick, kDeskRefLen) != 0) {
        snprintf(s_ref, sizeof s_ref, "%.16s", pick);
        s_pairing = false;
        s_since = now();
        ++s_turn;
        reset(&s_w->desks[s_w->desk]);
        reset(&s_w->channels[s_w->channel]);
        reset(&s_w->sends[s_w->sends_at]);
        reset(&s_w->scenes[s_w->scenes_at]);
        s_w->levels.clear();
        ++s_w->status.levels_rev;
        ++s_w->status.desk_rev;
        s_w->status.phase = Phase::connecting;
        disarm();
        xTaskNotifyGive(s_stream);
    }
    const uint32_t t = now();
    const bool woke = !wanted();
    s_wanted = t != 0 ? t : 1;
    if (woke) {
        xTaskNotifyGive(s_stream);
    }
    return true;
}

void get(Status *out)
{
    Lock lock;
    if (s_w->status.armed && (!online() || panel_lock_refuses())) {
        disarm();
    }
    if (s_w->status.notice[0] != '\0' && !s_w->status.busy && now() - s_w->notice_at > kNoticeMs) {
        s_w->status.notice[0] = '\0';
    }
    *out = s_w->status;
    out->online = online();
}

void get_desk(Desk *out)
{
    Lock lock;
    *out = s_w->desks[s_w->desk];
}

void get_levels(Levels *out)
{
    Lock lock;
    *out = s_w->levels;
}

void get_channel(Channel *out)
{
    Lock lock;
    *out = s_w->channels[s_w->channel];
}

void get_sends(Sends *out)
{
    Lock lock;
    *out = s_w->sends[s_w->sends_at];
}

void get_scenes(Scenes *out)
{
    Lock lock;
    *out = s_w->scenes[s_w->scenes_at];
}

void pair()
{
    if (panel_lock_refuses()) {
        return;
    }
    Lock lock;
    s_pairing = s_new_key = true;
    s_w->status.code[0] = '\0';
    s_w->status.phase = Phase::connecting;
    disarm();
    xTaskNotifyGive(s_stream);
}

void pair_cancel()
{
    Lock lock;
    s_pairing = false;
    if (s_w->status.phase != Phase::ok) {
        s_w->status.phase = Phase::off;
    }
}

void arm(bool on)
{
    Lock lock;
    ++s_w->epoch;
    s_w->status.armed = on && online() && s_w->desks[s_w->desk].mix && !panel_lock_refuses();
    s_w->status.notice[0] = '\0';
}

bool change(const Job &job)
{
    Request r;
    r.job = job;
    return ask(r);
}

bool read_channel(int input)
{
    Request r;
    r.ask = Ask::channel;
    r.input = input;
    return ask(r);
}

bool read_sends(const char *to)
{
    Request r;
    r.ask = Ask::sends;
    snprintf(r.to, sizeof r.to, "%s", to);
    return ask(r);
}

bool read_scenes()
{
    Request r;
    r.ask = Ask::scenes;
    return ask(r);
}

const Bank (&banks())[kBanks]
{
    return s_kept.banks;   // only the LVGL task changes them, in `save_banks`
}

bool save_banks(const Bank (&banks)[kBanks])
{
    if (panel_lock_refuses() || !store_banks(banks)) {
        return false;
    }
    Lock lock;
    for (int i = 0; i < kBanks; ++i) {
        s_kept.banks[i] = banks[i];
    }
    return true;
}

}  // namespace mixer

#endif
