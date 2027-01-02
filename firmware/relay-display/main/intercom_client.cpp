// The intercom client's tasks: one holds Relay's socket and the LiveKit room, one turns the microphone into Opus,
// one plays what is heard. `intercom_client.h` says what it does.

#include "intercom_client.h"

#include <cstdio>
#include <cstring>

#include "nvs.h"
#include "sdkconfig.h"

#if CONFIG_IDF_TARGET_ESP32P4

#include <atomic>

#include "audio_levels.h"
#include "captions.h"
#include "config.h"
#include "esp_audio_dec.h"
#include "esp_heap_caps.h"
#include "esp_log.h"
#include "esp_opus_dec.h"
#include "esp_opus_enc.h"
#include "esp_random.h"
#include "esp_attr.h"
#include "esp_timer.h"
#include "esp_tls.h"
#include "esp_websocket_client.h"
#include "feeds.h"
#include "freertos/FreeRTOS.h"
#include "freertos/idf_additions.h"
#include "freertos/message_buffer.h"
#include "freertos/semphr.h"
#include "freertos/task.h"
#include "image_hash.h"
#include "livekit.h"
#include "mbedtls/pem.h"
#include "mbedtls/ssl.h"
#include "paging_format.h"
#include "relay_headset.h"
#include "talk_format.h"
#include "talk_mic.h"

namespace {

const char *TAG = "intercom";

constexpr size_t kMessageBytes = 16 * 1024;
constexpr size_t kPacketBytes = 1280;                 // the most one Opus packet may be
constexpr size_t kFrameSamples = kTalkRate / 50;      // 20 ms
constexpr size_t kHeardSamples = kTalkRate * 60 / 1000;

SemaphoreHandle_t s_lock = nullptr;
intercom_view s_view = {};                            // under `s_lock`
std::atomic<bool> s_chosen{true};
std::atomic<bool> s_choice_changed{false};
std::atomic<bool> s_held{false};
std::atomic<bool> s_next{false};
std::atomic<bool> s_talking{false};                   // granted: the microphone goes out
std::atomic<bool> s_sending{false};                   // the room takes packets
std::atomic<int> s_socket{0};                         // 0 none, 1 trying, 2 open, 3 closed
std::atomic<int> s_room_state{LIVEKIT_CONNECTION_STATE_DISCONNECTED};
MessageBufferHandle_t s_from_relay = nullptr;         // whole socket messages
MessageBufferHandle_t s_heard = nullptr;              // Opus packets from the room
MessageBufferHandle_t s_said = nullptr;               // Opus packets for the room

char s_id[33] = {};
char s_key[33] = {};
relay_pin s_pin;
std::atomic<bool> s_pair_again{false};
uint32_t s_channel = 0;                               // the chosen channel's id

void say(intercom_phase phase)
{
    xSemaphoreTake(s_lock, portMAX_DELAY);
    s_view.phase = phase;
    xSemaphoreGive(s_lock);
}

void note(const char *words)
{
    xSemaphoreTake(s_lock, portMAX_DELAY);
    snprintf(s_view.note, sizeof s_view.note, "%s", words);
    xSemaphoreGive(s_lock);
}

void save()
{
    nvs_handle_t h;
    if (nvs_open("intercom", NVS_READWRITE, &h) != ESP_OK) {
        ESP_LOGW(TAG, "could not save");
        return;
    }
    nvs_set_str(h, "key", s_key);
    nvs_set_u32(h, "channel", s_channel);
    nvs_set_u8(h, "talkback", s_chosen ? 0 : 1);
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

// A new key, which Relay has not added: nothing kept from before applies to it.
void new_key()
{
    uint8_t raw[16];
    esp_fill_random(raw, sizeof raw);
    for (int i = 0; i < 16; ++i) {
        snprintf(s_key + 2 * i, 3, "%02x", raw[i]);
    }
    s_pin = {};
}

void load()
{
    nvs_handle_t h;
    if (nvs_open("intercom", NVS_READONLY, &h) == ESP_OK) {
        size_t n = sizeof s_key;
        if (nvs_get_str(h, "key", s_key, &n) != ESP_OK) {
            s_key[0] = '\0';
        }
        n = sizeof s_pin.kept.cert;
        s_pin.has_cert = nvs_get_blob(h, "pin", s_pin.kept.cert, &n) == ESP_OK && n == sizeof s_pin.kept.cert;
        n = sizeof s_pin.kept.key;
        s_pin.has_key = nvs_get_blob(h, "kpin", s_pin.kept.key, &n) == ESP_OK && n == sizeof s_pin.kept.key;
        nvs_get_u32(h, "channel", &s_channel);
        uint8_t talkback = 0;
        nvs_get_u8(h, "talkback", &talkback);
        s_chosen = talkback == 0;
        nvs_close(h);
    }
    if (!settings_panel_id_valid(s_key)) {
        new_key();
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

// Relay's certificate as PEM, with its fingerprint. Nothing is sent on this connection.
bool fetch_certificate(const char *host, uint16_t port, char *pem, size_t cap, relay_seen &seen)
{
    esp_tls_cfg_t cfg = {};
    cfg.timeout_ms = 5000;
    cfg.skip_common_name = true;
    esp_tls_t *tls = esp_tls_init();
    if (tls == nullptr) {
        return false;
    }
    bool ok = false;
    if (esp_tls_conn_new_sync(host, static_cast<int>(strlen(host)), port, &cfg, tls) == 1) {
        auto *ssl = static_cast<mbedtls_ssl_context *>(esp_tls_get_ssl_context(tls));
        const mbedtls_x509_crt *cert = ssl != nullptr ? mbedtls_ssl_get_peer_cert(ssl) : nullptr;
        size_t n = 0;
        if (cert != nullptr) {
            sha256(cert->raw.p, cert->raw.len, seen.cert);
            sha256(cert->pk_raw.p, cert->pk_raw.len, seen.key);
            ok = mbedtls_pem_write_buffer("-----BEGIN CERTIFICATE-----\n", "-----END CERTIFICATE-----\n",
                                          cert->raw.p, cert->raw.len, reinterpret_cast<unsigned char *>(pem), cap,
                                          &n) == 0;
        }
    }
    esp_tls_conn_destroy(tls);
    return ok;
}

// --- Relay's socket ------------------------------------------------------------------------------------------

void log_tls_heap(const char *stage)
{
    constexpr uint32_t internal = MALLOC_CAP_INTERNAL | MALLOC_CAP_8BIT;
    constexpr uint32_t external = MALLOC_CAP_SPIRAM | MALLOC_CAP_8BIT;
    ESP_LOGI(TAG, "%s free/largest bytes: internal %u/%u, PSRAM %u/%u", stage,
             static_cast<unsigned>(heap_caps_get_free_size(internal)),
             static_cast<unsigned>(heap_caps_get_largest_free_block(internal)),
             static_cast<unsigned>(heap_caps_get_free_size(external)),
             static_cast<unsigned>(heap_caps_get_largest_free_block(external)));
}

void on_socket(void *, esp_event_base_t, int32_t event, void *data)
{
    static char *whole = nullptr;
    if (whole == nullptr) {
        whole = static_cast<char *>(heap_caps_malloc(kMessageBytes, MALLOC_CAP_SPIRAM));
    }
    const auto *d = static_cast<esp_websocket_event_data_t *>(data);
    if (event == WEBSOCKET_EVENT_CONNECTED) {
        log_tls_heap("WSS connected");
        s_socket = 2;
    } else if (event == WEBSOCKET_EVENT_DISCONNECTED || event == WEBSOCKET_EVENT_CLOSED) {
        log_tls_heap("WSS closed");
        s_socket = 3;
    } else if (event == WEBSOCKET_EVENT_DATA && whole != nullptr && d->op_code <= 1 && d->data_len > 0) {
        const size_t at = static_cast<size_t>(d->payload_offset);
        const size_t n = static_cast<size_t>(d->data_len);
        if (static_cast<size_t>(d->payload_len) >= kMessageBytes || at + n >= kMessageBytes) {
            return;   // longer than anything this panel reads
        }
        memcpy(whole + at, d->data_ptr, n);
        if (at + n == static_cast<size_t>(d->payload_len)) {
            xMessageBufferSend(s_from_relay, whole, at + n, pdMS_TO_TICKS(200));
        }
    }
}

void tell(esp_websocket_client_handle_t ws, const char *text)
{
    if (esp_websocket_client_send_text(ws, text, static_cast<int>(strlen(text)), pdMS_TO_TICKS(2000)) < 0) {
        ESP_LOGW(TAG, "could not send");
    }
}

// --- sound ---------------------------------------------------------------------------------------------------

void encode_task(void *)
{
    esp_opus_enc_config_t cfg = ESP_OPUS_ENC_CONFIG_DEFAULT();
    cfg.sample_rate = kTalkRate;
    cfg.channel = 1;
    cfg.bitrate = 40000;
    void *enc = nullptr;
    if (esp_opus_enc_open(&cfg, sizeof cfg, &enc) != ESP_AUDIO_ERR_OK) {
        ESP_LOGE(TAG, "the encoder did not start");
        vTaskDelete(nullptr);
    }
    static int16_t pcm[kFrameSamples];
    static uint8_t packet[kPacketBytes];
    bool mic = false;
    TickType_t woke = xTaskGetTickCount();
    for (;;) {
        const bool talk = s_sending && s_talking;
        if (talk && !mic) {
            mic = talk_mic_open();
        } else if (!talk && mic) {
            talk_mic_close();
            mic = false;
        }
        if (!s_sending) {
            vTaskDelay(pdMS_TO_TICKS(20));
            woke = xTaskGetTickCount();
            continue;
        }
        // Silence while not talking: the server only knows the track, to unmute it, once packets arrive.
        if (mic && talk_mic_read(pcm, sizeof pcm)) {
            woke = xTaskGetTickCount();
        } else {
            memset(pcm, 0, sizeof pcm);
            vTaskDelayUntil(&woke, pdMS_TO_TICKS(20));
        }
        esp_audio_enc_in_frame_t in = {};
        in.buffer = reinterpret_cast<uint8_t *>(pcm);
        in.len = sizeof pcm;
        esp_audio_enc_out_frame_t out = {};
        out.buffer = packet;
        out.len = sizeof packet;
        if (esp_opus_enc_process(enc, &in, &out) == ESP_AUDIO_ERR_OK && out.encoded_bytes > 0) {
            xMessageBufferSend(s_said, packet, out.encoded_bytes, 0);
        }
    }
}

void play_task(void *)
{
    esp_opus_dec_cfg_t cfg = ESP_OPUS_DEC_CONFIG_DEFAULT();
    cfg.sample_rate = kTalkRate;
    cfg.channel = 1;
    void *dec = nullptr;
    if (esp_opus_dec_open(&cfg, sizeof cfg, &dec) != ESP_AUDIO_ERR_OK) {
        ESP_LOGE(TAG, "the decoder did not start");
        vTaskDelete(nullptr);
    }
    static uint8_t packet[kPacketBytes];
    EXT_RAM_BSS_ATTR static int16_t pcm[kHeardSamples];
    for (;;) {
        const size_t n = xMessageBufferReceive(s_heard, packet, sizeof packet, pdMS_TO_TICKS(500));
        if (n == 0) {
            talk_play_end();
            continue;
        }
        esp_audio_dec_in_raw_t raw = {};
        raw.buffer = packet;
        raw.len = n;
        esp_audio_dec_out_frame_t out = {};
        out.buffer = reinterpret_cast<uint8_t *>(pcm);
        out.len = sizeof pcm;
        esp_audio_dec_info_t info = {};
        // Not while talking: the panel's microphone would hear its own speaker.
        if (esp_opus_dec_decode(dec, &raw, &out, &info) != ESP_AUDIO_ERR_OK || s_talking) {
            continue;
        }
        const size_t samples = out.decoded_size / sizeof pcm[0];
        talk_play(pcm, samples);
    }
}

void io_start(void *)
{
    xMessageBufferReset(s_said);
    s_sending = true;
}

void io_stop(void *)
{
    s_sending = false;
}

int io_read(void *, uint8_t *packet, int cap)
{
    return s_sending ? static_cast<int>(xMessageBufferReceive(s_said, packet, static_cast<size_t>(cap), 0)) : 0;
}

void io_write(void *, const uint8_t *packet, int len)
{
    if (len > 0 && static_cast<size_t>(len) <= kPacketBytes) {
        xMessageBufferSend(s_heard, packet, static_cast<size_t>(len), 0);
    }
}

const livekit_audio_io_t kIo = {io_start, io_stop, io_read, io_write, nullptr};

void on_room_state(livekit_connection_state_t state, void *)
{
    s_room_state = state;
    ESP_LOGI(TAG, "room: %s", livekit_connection_state_str(state));
}

// --- the task that holds it together -------------------------------------------------------------------------

struct session {
    esp_websocket_client_handle_t ws = nullptr;
    livekit_room_handle_t room = nullptr;
    char host[sizeof(relay_settings_t::relay_addr)] = {};
    uint16_t port = 0;
    relay_seen seen;
char pem[4096] = {};
    intercom_channels channels;
    uint32_t joined = 0;        // the channel a token was asked for
    bool welcomed = false;
    bool wanted_talk = false;
    uint32_t seq = 0;
    uint32_t pinged = 0;
    uint32_t beat = 0;
    uint32_t asked = 0;
};

uint32_t now_ms()
{
    return static_cast<uint32_t>(esp_timer_get_time() / 1000);
}

void leave_room(session &s)
{
    s_talking = false;
    s_sending = false;
    if (s.room != nullptr) {
        livekit_room_close(s.room);
        vTaskDelay(pdMS_TO_TICKS(300));
        livekit_room_destroy(s.room);
        s.room = nullptr;
    }
    s.joined = 0;
    s_room_state = LIVEKIT_CONNECTION_STATE_DISCONNECTED;
}

void hang_up(session &s)
{
    leave_room(s);
    if (s.ws != nullptr) {
        esp_websocket_client_destroy(s.ws);
        s.ws = nullptr;
    }
    s.welcomed = false;
    s.channels = intercom_channels();
    s_socket = 0;
    xMessageBufferReset(s_from_relay);
}

bool dial(session &s)
{
    uint16_t http_port = 0;
    char url[sizeof(relay_settings_t::relay_addr)];
    if (!feeds_relay_url(url, sizeof url) || !captions_has_address() ||
        !caption_url_split(url, s.host, sizeof s.host, &http_port) ||
        !fetch_certificate(s.host, s.port, s.pem, sizeof s.pem, s.seen)) {
        say(intercom_phase::unreachable);
        return false;
    }
    if (s_pin.set() && !s_pin.matches(s.seen)) {
        say(intercom_phase::cert_changed);
        return false;
    }
    char uri[sizeof s.host + 48];
    snprintf(uri, sizeof uri, "wss://%s:%u/intercom/ws", s.host, s.port);
    esp_websocket_client_config_t cfg = {};
    cfg.uri = uri;
    cfg.cert_pem = s.pem;
    cfg.skip_cert_common_name_check = true;   // the certificate itself is pinned
    cfg.disable_auto_reconnect = true;
    cfg.network_timeout_ms = 5000;
    cfg.task_stack = 6144;
    cfg.buffer_size = 2048;
    log_tls_heap("WSS start");
    s.ws = esp_websocket_client_init(&cfg);
    if (s.ws == nullptr) {
        return false;
    }
    s_socket = 1;
    esp_websocket_register_events(s.ws, WEBSOCKET_EVENT_ANY, on_socket, nullptr);
    if (esp_websocket_client_start(s.ws) != ESP_OK) {
        return false;
    }
    livekit_set_server_certificate(s.pem);
    return true;
}

void show_waiting(const session &s)
{
    char input[100];
    paging_pair_input(s.seen.cert, s_key, input, sizeof input);
    uint8_t digest[32] = {};
    sha256(reinterpret_cast<const uint8_t *>(input), strlen(input), digest);
    xSemaphoreTake(s_lock, portMAX_DELAY);
    paging_pair_code(digest, s_view.code);
    s_view.phase = intercom_phase::waiting;
    s_view.channels = 0;
    s_view.channel[0] = '\0';
    xSemaphoreGive(s_lock);
}

// Ask for the room of the chosen channel, if the panel is not in it.
void follow_channel(session &s)
{
    const int i = intercom_pick(s.channels, s_channel);
    xSemaphoreTake(s_lock, portMAX_DELAY);
    s_view.channels = s.channels.count;
    snprintf(s_view.channel, sizeof s_view.channel, "%s", i >= 0 ? s.channels.items[i].name : "");
    s_view.can_talk = i >= 0 && s.channels.items[i].can_talk;
    xSemaphoreGive(s_lock);
    if (i < 0) {
        leave_room(s);
        show_waiting(s);
        return;
    }
    if (s.joined == s.channels.items[i].id && s.room != nullptr) {
        return;
    }
    leave_room(s);
    s.joined = s.channels.items[i].id;
    s.asked = now_ms();
    say(intercom_phase::joining);
    char ask[48];
    snprintf(ask, sizeof ask, "{\"type\":\"token\",\"channel\":%u}", static_cast<unsigned>(s.joined));
    tell(s.ws, ask);
}

void join_room(session &s, const char *json, size_t len)
{
    EXT_RAM_BSS_ATTR static char token[2048];
    const char *e = json + len;
    size_t n = 0;
    const char *v = caption_json::get(json, e, "token");
    if (v == nullptr || !caption_json::read_string(v, e, token, sizeof token, &n) || s.room != nullptr) {
        return;
    }
    livekit_room_options_t options = {};
    options.publish.kind = LIVEKIT_MEDIA_TYPE_AUDIO;
    options.publish.audio_encode.codec = LIVEKIT_AUDIO_CODEC_OPUS;
    options.publish.audio_encode.sample_rate = 48000;
    options.publish.audio_encode.channel_count = 1;
    options.publish.audio = &kIo;
    options.subscribe.kind = LIVEKIT_MEDIA_TYPE_AUDIO;
    options.subscribe.audio = &kIo;
    options.on_state_changed = on_room_state;
    char url[sizeof s.host + 32];
    snprintf(url, sizeof url, "wss://%s:%u/intercom", s.host, s.port);
    if (livekit_room_create(&s.room, &options) != LIVEKIT_ERR_NONE) {
        s.room = nullptr;
        return;
    }
    if (livekit_room_connect(s.room, url, token) != LIVEKIT_ERR_NONE) {
        leave_room(s);
    }
}

const char *refusal(const char *reason)
{
    if (strcmp(reason, "muted") == 0) {
        return "Muted by the operator";
    }
    if (strcmp(reason, "busy") == 0) {
        return "Somebody else is talking";
    }
    return "Not taken";
}

void take(session &s, const char *json, size_t len)
{
    char type[24];
    intercom_type(json, len, type, sizeof type);
    if (strcmp(type, "welcome") == 0 || strcmp(type, "config") == 0) {
        if (strcmp(type, "welcome") == 0) {
            s.welcomed = true;
            if (s_pin.keep(s.seen)) {
                save();
            }
        }
        intercom_channels_parse(json, len, &s.channels);
        follow_channel(s);
    } else if (strcmp(type, "token") == 0) {
        join_room(s, json, len);
    } else if (strcmp(type, "talk.granted") == 0) {
        note("");
        s_talking = s_held.load();
    } else if (strcmp(type, "talk.queued") == 0) {
        note("Waiting for your turn");
    } else if (strncmp(type, "talk.", 5) == 0 && strcmp(type, "talk.warning") != 0) {
        s_talking = false;
        const char *e = json + len;
        char reason[32] = {};
        size_t n = 0;
        const char *v = caption_json::get(json, e, "reason");
        if (v != nullptr && caption_json::read_string(v, e, reason, sizeof reason, &n) && s_held) {
            note(refusal(reason));
        }
    }
}

void talk(session &s)
{
    const bool held = s_held;
    if (held != s.wanted_talk) {
        s.wanted_talk = held;
        if (held && s.joined != 0) {
            note("");
            char ask[96];
            snprintf(ask, sizeof ask, "{\"type\":\"talk.request\",\"channels\":[%u],\"seq\":%u,\"latched\":false}",
                     static_cast<unsigned>(s.joined), static_cast<unsigned>(++s.seq));
            tell(s.ws, ask);
            s.beat = now_ms();
        } else if (!held) {
            s_talking = false;
            tell(s.ws, "{\"type\":\"talk.release\"}");
        }
    }
    if (held && now_ms() - s.beat >= 2000) {
        s.beat = now_ms();
        tell(s.ws, "{\"type\":\"talk.beat\"}");
    }
}

void task(void *)
{
    // In PSRAM, as the other large buffers here: in internal RAM they left no room for the DMA pool, and the
    // panel boot-looped.
    EXT_RAM_BSS_ATTR static session s;
    EXT_RAM_BSS_ATTR static char message[kMessageBytes];
    livekit_system_init();
    for (;;) {
        // Only this internal-stack task writes NVS after startup. Consume the choice even
        // when switching off, before the disconnected path can skip the rest of the loop.
        const bool choice_changed = s_choice_changed.exchange(false);
        if (s_pair_again.exchange(false)) {
            if (s.ws != nullptr) {
                hang_up(s);
            }
            new_key();
            save();
            say(intercom_phase::connecting);
        } else if (choice_changed) {
            save();
        }
        const uint16_t port = feeds_intercom_port();
        if (port == 0 || !s_chosen) {
            if (s.ws != nullptr) {
                hang_up(s);
            }
            say(intercom_phase::off);
            vTaskDelay(pdMS_TO_TICKS(1000));
            continue;
        }
        if (s.ws == nullptr) {
            s.port = port;
            log_tls_heap("certificate probe");
            if (!dial(s)) {
                hang_up(s);
                vTaskDelay(pdMS_TO_TICKS(5000));
            }
            continue;
        }
        if (s_socket == 3) {
            // Closed before a welcome, once it had opened: Relay does not know this panel yet.
            const bool refused = !s.welcomed;
            hang_up(s);
            if (refused) {
                show_waiting(s);
            } else {
                say(intercom_phase::connecting);
            }
            vTaskDelay(pdMS_TO_TICKS(5000));
            continue;
        }
        if (s_socket == 2 && s.pinged == 0) {
            char hello[128];
            snprintf(hello, sizeof hello, "{\"type\":\"hello\",\"credential\":\"panel:%s:%s\"}", s_id, s_key);
            tell(s.ws, hello);
            s.pinged = now_ms() | 1;
        }
        if (s_socket == 1) {
            s.pinged = 0;
        }
        const size_t n = xMessageBufferReceive(s_from_relay, message, sizeof message - 1, pdMS_TO_TICKS(50));
        if (n > 0) {
            message[n] = '\0';
            take(s, message, n);
        }
        if (s_socket != 2 || !s.welcomed) {
            continue;
        }
        if (now_ms() - s.pinged >= 25000) {
            s.pinged = now_ms() | 1;
            tell(s.ws, "{\"type\":\"ping\"}");
        }
        if (s_next.exchange(false) && s.channels.count > 1) {
            const int i = intercom_pick(s.channels, s_channel);
            s_channel = s.channels.items[(i + 1) % s.channels.count].id;
            save();
            follow_channel(s);
        }
        const int room = s_room_state;
        if (s.room != nullptr && room == LIVEKIT_CONNECTION_STATE_CONNECTED) {
            say(intercom_phase::ready);
        } else if (s.joined != 0 && (room == LIVEKIT_CONNECTION_STATE_FAILED || now_ms() - s.asked > 20000)) {
            leave_room(s);   // and ask again
            follow_channel(s);
        }
        talk(s);
    }
}

}  // namespace

void intercom_client_start(const relay_settings_t &settings)
{
    if (s_lock != nullptr || !settings_panel_id_valid(settings.panel_id)) {
        return;
    }
    snprintf(s_id, sizeof s_id, "%s", settings.panel_id);
    s_lock = xSemaphoreCreateMutex();
    load();
    s_from_relay = xMessageBufferCreateWithCaps(2 * kMessageBytes, MALLOC_CAP_SPIRAM);
    s_heard = xMessageBufferCreateWithCaps(16 * 1024, MALLOC_CAP_SPIRAM);
    s_said = xMessageBufferCreateWithCaps(8 * 1024, MALLOC_CAP_SPIRAM);
    if (s_lock == nullptr || s_from_relay == nullptr || s_heard == nullptr || s_said == nullptr ||
        // Saving the pin on welcome accesses flash with the cache disabled. Only the control task needs
        // an internal stack for NVS, the codec stacks can stay in PSRAM.
        xTaskCreatePinnedToCore(task, "intercom", 12288, nullptr, 4, nullptr, 0) != pdPASS ||
        xTaskCreateWithCaps(encode_task, "ic_enc", 40960, nullptr, 6, nullptr, MALLOC_CAP_SPIRAM) != pdPASS ||
        xTaskCreateWithCaps(play_task, "ic_play", 24576, nullptr, 6, nullptr, MALLOC_CAP_SPIRAM) != pdPASS) {
        ESP_LOGE(TAG, "not enough memory");
    }
}

void intercom_client_get(intercom_view *out)
{
    if (s_lock == nullptr) {
        memset(out, 0, sizeof *out);
        return;
    }
    xSemaphoreTake(s_lock, portMAX_DELAY);
    *out = s_view;
    xSemaphoreGive(s_lock);
    out->talking = s_talking;
}

void intercom_client_press(bool down)
{
    s_held = down;
    if (!down) {
        s_talking = false;
    }
}

void intercom_client_next_channel()
{
    s_next = true;
}

void intercom_client_pair_again()
{
    s_pair_again = true;
}

bool intercom_client_chosen()
{
    return s_chosen;
}

void intercom_client_choose(bool intercom)
{
    if (s_chosen.exchange(intercom) != intercom) {
        s_choice_changed = true;
    }
}

#else

void intercom_client_start(const relay_settings_t &) {}
void intercom_client_get(intercom_view *out) { memset(out, 0, sizeof *out); }
void intercom_client_press(bool) {}
void intercom_client_next_channel() {}
void intercom_client_pair_again() {}
bool intercom_client_chosen() { return false; }
void intercom_client_choose(bool) {}

#endif
