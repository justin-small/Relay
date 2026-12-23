// The headset's task. `relay_headset.h` says what it offers. Bluetooth calls block for seconds, so the screen
// only posts commands here; flash is written from this task too, never from the Bluetooth host's threads.

#include <math.h>
#include <string.h>

#include "aacdecoder_lib.h"
#include "br_proto.h"
#include "bt_classic.h"
#include "esp_hosted.h"
#include "esp_hosted_cyberdeck.h"
#include "esp_hosted_ota.h"
#include "esp_log.h"
#include "esp_netif.h"
#include "esp_system.h"
#include "esp_timer.h"
#include "esp_heap_caps.h"
#include "freertos/FreeRTOS.h"
#include "freertos/idf_additions.h"
#include "freertos/message_buffer.h"
#include "freertos/queue.h"
#include "freertos/semphr.h"
#include "freertos/stream_buffer.h"
#include "freertos/task.h"
#include "headset_format.h"
#include "nvs.h"
#include "relay_headset.h"

#if RELAY_HAS_RADIO_IMAGE
extern const uint8_t radio_start[] asm("_binary_network_adapter_bin_start");
extern const uint8_t radio_end[] asm("_binary_network_adapter_bin_end");
#endif

namespace {

const char *TAG = "headset";

// The radio firmware's version: esp_hosted's, which `firmware/relay-radio` builds on.
constexpr unsigned kRadioMajor = 2, kRadioMinor = 11, kRadioPatch = 7;

enum class cmd : uint8_t { search, connect, connect_saved, disconnect, forget, tone, update };

struct command {
    cmd what;
    int arg;
};

QueueHandle_t s_queue;
SemaphoreHandle_t s_lock;
headset_status s_status;
volatile int s_volume = 70;

// Remembered pairings: a RAM copy the Bluetooth threads use, written to flash by `flush_bonds`.
uint8_t s_bonds[768];
size_t s_bonds_len;
bool s_bonds_dirty;
portMUX_TYPE s_bonds_mux = portMUX_INITIALIZER_UNLOCKED;   // for the three above

int bonds_get(void *, const char *, uint8_t *buf, size_t cap, size_t *len)
{
    int result = -1;
    portENTER_CRITICAL(&s_bonds_mux);
    if (s_bonds_len != 0 && s_bonds_len <= cap) {
        memcpy(buf, s_bonds, s_bonds_len);
        *len = s_bonds_len;
        result = 0;
    }
    portEXIT_CRITICAL(&s_bonds_mux);
    return result;
}

int bonds_set(void *, const char *, const uint8_t *val, size_t len)
{
    if (len > sizeof s_bonds) {
        return -1;
    }
    portENTER_CRITICAL(&s_bonds_mux);
    memcpy(s_bonds, val, len);
    s_bonds_len = len;
    s_bonds_dirty = true;
    portEXIT_CRITICAL(&s_bonds_mux);
    return 0;
}

int bonds_erase(void *, const char *)
{
    portENTER_CRITICAL(&s_bonds_mux);
    s_bonds_len = 0;
    s_bonds_dirty = true;
    portEXIT_CRITICAL(&s_bonds_mux);
    return 0;
}

void load_bonds()
{
    nvs_handle_t h;
    if (nvs_open("headset", NVS_READONLY, &h) != ESP_OK) {
        return;
    }
    size_t len = sizeof s_bonds;
    s_bonds_len = nvs_get_blob(h, "bonds", s_bonds, &len) == ESP_OK ? len : 0;
    nvs_close(h);
}

// The headset task's alone. A write that fails is tried again the next time round.
void flush_bonds()
{
    static uint8_t copy[sizeof s_bonds];
    static size_t len;
    headset_flush(
        [] {
            portENTER_CRITICAL(&s_bonds_mux);
            const bool dirty = s_bonds_dirty;
            s_bonds_dirty = false;
            len = s_bonds_len;
            memcpy(copy, s_bonds, len);
            portEXIT_CRITICAL(&s_bonds_mux);
            return dirty;
        },
        [] {
            nvs_handle_t h;
            if (nvs_open("headset", NVS_READWRITE, &h) != ESP_OK) {
                return false;
            }
            esp_err_t e = len != 0 ? nvs_set_blob(h, "bonds", copy, len) : nvs_erase_key(h, "bonds");
            if (e == ESP_ERR_NVS_NOT_FOUND) {
                e = ESP_OK;   // nothing to erase
            }
            if (e == ESP_OK) {
                e = nvs_commit(h);
            }
            nvs_close(h);
            if (e != ESP_OK) {
                ESP_LOGW(TAG, "the pairings were not saved: %s", esp_err_to_name(e));
            }
            return e == ESP_OK;
        },
        [] {
            portENTER_CRITICAL(&s_bonds_mux);
            s_bonds_dirty = true;
            portEXIT_CRITICAL(&s_bonds_mux);
        });
}

struct held {
    held() { xSemaphoreTake(s_lock, portMAX_DELAY); }
    ~held() { xSemaphoreGive(s_lock); }
};

// Without a note, the one there stays while the state does.
void set_state(headset_state state, const char *note = nullptr)
{
    held h;
    if (note == nullptr && s_status.state != state) {
        note = "";
    }
    s_status.state = state;
    if (note != nullptr) {
        snprintf(s_status.note, sizeof s_status.note, "%s", note);
    }
}

// --- microphone ------------------------------------------------------------------------------------------

MessageBufferHandle_t s_frames;    // AAC frames from the Bluetooth task
StreamBufferHandle_t s_pcm;        // 24 kHz audio for the talk task
volatile bool s_mic_open;
volatile int s_mic_gain = 200;

void on_mic_frame(const uint8_t *frame, size_t len, void *)
{
    if (s_mic_open && len != 0) {
        xMessageBufferSend(s_frames, frame, len, 0);   // full: the frame is lost rather than the link held up
    }
}

// FDK needs about 43 KB of stack, so this task's is in PSRAM. Its decoder takes about 490 KB of heap.
void decode_task(void *)
{
    HANDLE_AACDECODER dec = aacDecoder_Open(TT_MP4_RAW, 1);
    UCHAR asc[4] = {0xF8, 0xE6, 0x30, 0}, *conf = asc;   // AAC-ELD, mono, 480 samples
    UINT conf_len = sizeof asc;
    if (dec == nullptr || aacDecoder_ConfigRaw(dec, &conf, &conf_len) != AAC_DEC_OK) {
        ESP_LOGE(TAG, "the microphone's decoder did not start");
        vTaskDelete(nullptr);
    }
    static uint8_t frame[256];
    static INT_PCM pcm[2048];
    static int16_t out[512];
    static headset_resampler down;
    for (;;) {
        const size_t n = xMessageBufferReceive(s_frames, frame, sizeof frame, portMAX_DELAY);
        UCHAR *in = frame;
        UINT size = n, valid = n;
        if (n == 0 || aacDecoder_Fill(dec, &in, &size, &valid) != AAC_DEC_OK ||
            aacDecoder_DecodeFrame(dec, pcm, 2048, 0) != AAC_DEC_OK) {
            continue;
        }
        const size_t made = down.run(pcm, 480, out);
        headset_gain(out, made, s_mic_gain);
        xStreamBufferSend(s_pcm, out, made * sizeof out[0], 0);
    }
}

bool start_microphone()
{
    s_frames = xMessageBufferCreateWithCaps(8 * 1024, MALLOC_CAP_SPIRAM);
    s_pcm = xStreamBufferCreateWithCaps(48000, 1, MALLOC_CAP_SPIRAM);   // one second
    if (s_frames == nullptr || s_pcm == nullptr ||
        xTaskCreateWithCaps(decode_task, "aac", 65536, nullptr, 5, nullptr, MALLOC_CAP_SPIRAM) != pdPASS) {
        return false;
    }
    bt_classic_set_mic_cb(on_mic_frame, nullptr);
    return true;
}

// --- the radio -------------------------------------------------------------------------------------------

bool radio_is_ours()
{
    esp_hosted_coprocessor_fwver_t v = {};
    return esp_hosted_get_coprocessor_fwversion(&v) == ESP_OK && v.major1 == kRadioMajor && v.minor1 == kRadioMinor &&
           v.patch1 == kRadioPatch;
}

bool start_bluetooth(const char *name)
{
    if (esp_hosted_cyberdeck_connect(30000) != ESP_OK) {
        return false;
    }
    load_bonds();
    bt_classic_config_t cfg = BT_CLASSIC_CONFIG_DEFAULT();
    cfg.device_name = name;
    cfg.sbc_bitpool = 18;   // Wi-Fi shares the antenna
    cfg.kv.get = bonds_get;
    cfg.kv.set = bonds_set;
    cfg.kv.erase = bonds_erase;
    return bt_classic_init(&cfg) == ESP_OK;
}

void update_radio()
{
#if RELAY_HAS_RADIO_IMAGE
    static uint8_t chunk[1400];
    const size_t total = radio_end - radio_start;
    headset_state before;
    {
        held h;
        before = s_status.state;
    }
    set_state(headset_state::updating_radio);
    esp_err_t e = esp_hosted_slave_ota_begin();
    for (size_t at = 0; e == ESP_OK && at < total; at += sizeof chunk) {
        const size_t n = total - at < sizeof chunk ? total - at : sizeof chunk;
        memcpy(chunk, radio_start + at, n);
        e = esp_hosted_slave_ota_write(chunk, n);
        held h;
        s_status.update_percent = static_cast<int>((at + n) * 100 / total);
    }
    if (e == ESP_OK) {
        e = esp_hosted_slave_ota_end();
    }
    if (e != ESP_OK) {
        ESP_LOGE(TAG, "radio update: %s", esp_err_to_name(e));
        set_state(before, "The update did not finish. Try again.");
        return;
    }
    // Reports a timeout although the new image starts; the radio's own guard goes back if it does not.
    ESP_LOGI(TAG, "radio update: activate %s", esp_err_to_name(esp_hosted_slave_ota_activate()));
    vTaskDelay(pdMS_TO_TICKS(8000));
    esp_restart();
#endif
}

// --- connecting ------------------------------------------------------------------------------------------

void note_saved()
{
    bt_classic_saved_t saved[1] = {};
    const bool any = bt_classic_saved(saved, 1) > 0;
    held h;
    s_status.saved = any;
    if (s_status.state != headset_state::connected) {
        snprintf(s_status.name, sizeof s_status.name, "%s", any ? saved[0].name : "");
    }
}

void connected()
{
    bt_classic_status_t st = {};
    bt_classic_get_status(&st);
    bt_classic_set_volume(headset_volume_255(s_volume));
    held h;
    s_status.state = headset_state::connected;
    s_status.note[0] = '\0';
    snprintf(s_status.name, sizeof s_status.name, "%s", st.peer_name);
}

void tone()
{
    static int16_t pcm[441];
    float ph = 0;
    bt_classic_set_volume(headset_volume_255(s_volume));
    if (bt_classic_start() != ESP_OK) {
        return;
    }
    for (int block = 0; block < 100 && bt_classic_ready(); ++block) {   // one second
        for (int k = 0; k < 441; ++k) {
            pcm[k] = static_cast<int16_t>(9000 * sinf(ph));
            ph = fmodf(ph + 6.2831853f * 660 / 44100, 6.2831853f);
        }
        bt_classic_write_pcm(pcm, 441, 44100, 1, 200);
    }
    bt_classic_stop();
}

void search()
{
    static bt_classic_device_t devices[16];
    set_state(headset_state::searching);
    bt_classic_listen(false);
    const int n = bt_classic_scan(devices, 16, 6400, true);
    held h;
    s_status.found_count = 0;
    for (int i = 0; i < n && s_status.found_count < kHeadsetFound; ++i) {
        if (!devices[i].is_audio_sink) {
            continue;
        }
        headset_device &d = s_status.found[s_status.found_count++];
        memcpy(d.addr, devices[i].addr, sizeof d.addr);
        snprintf(d.name, sizeof d.name, "%s", devices[i].name);
    }
    s_status.state = headset_state::ready;
    snprintf(s_status.note, sizeof s_status.note, "%s", headset_search_note(n, s_status.found_count));
}

void connect_to(const uint8_t *addr)
{
    set_state(headset_state::connecting);
    bt_classic_listen(false);
    vTaskDelay(pdMS_TO_TICKS(30));
    const esp_err_t e = addr != nullptr ? bt_classic_connect_addr(addr, 0, 1) : bt_classic_connect_bonded();
    flush_bonds();
    if (e == ESP_OK) {
        connected();
    } else {
        ESP_LOGW(TAG, "connect: %s", esp_err_to_name(e));
        set_state(headset_state::ready,
                  e == ESP_ERR_INVALID_RESPONSE ? "Pair this headset again: search for it." : "Could not connect.");
    }
    note_saved();
}

void run(const command &c)
{
    switch (c.what) {
    case cmd::search:
        search();
        break;
    case cmd::connect: {
        uint8_t addr[6];
        {
            held h;
            if (c.arg < 0 || c.arg >= s_status.found_count) {
                return;
            }
            memcpy(addr, s_status.found[c.arg].addr, sizeof addr);
            s_status.found_count = 0;
        }
        connect_to(addr);
        break;
    }
    case cmd::connect_saved:
        connect_to(nullptr);
        break;
    case cmd::disconnect:
        bt_classic_disconnect();
        set_state(headset_state::ready, "");
        break;
    case cmd::forget:
        bt_classic_disconnect();
        bt_classic_forget_bonds();
        flush_bonds();
        set_state(headset_state::ready, "");
        note_saved();
        break;
    case cmd::tone:
        tone();
        break;
    case cmd::update: {
        bool offered;
        {
            held h;
            offered = s_status.update_offered;
        }
        if (offered) {
            bt_classic_disconnect();
            update_radio();
        }
        break;
    }
    }
}

// Whether the panel has an address yet.
bool have_network()
{
    esp_netif_t *wifi = esp_netif_get_handle_from_ifkey("WIFI_STA_DEF");
    esp_netif_ip_info_t ip = {};
    return wifi != nullptr && esp_netif_get_ip_info(wifi, &ip) == ESP_OK && ip.ip.addr != 0;
}

// A saved headset asks for this panel by paging it, for some seconds. Listening takes the radio Wi-Fi also needs:
// without a break Wi-Fi never got its address. So it is a short window in every few seconds, and none while the
// network is being joined.
bool called()
{
    bt_classic_listen(true);
    vTaskDelay(pdMS_TO_TICKS(700));
    bt_classic_listen_hits();   // asks; the count is in the answer
    vTaskDelay(pdMS_TO_TICKS(60));
    const uint32_t hits = bt_classic_listen_hits();
    bt_classic_listen(false);
    return hits >= 7;
}

void headset_task(void *arg)
{
    static char name[32];
    snprintf(name, sizeof name, "%s", static_cast<const char *>(arg));
    free(arg);
    // **Nothing is asked of the radio until the network has brought its link up.** A request sent before then is
    // answered to whoever asks next, and esp_hosted crashes on the wrong answer (a boot loop on the panel).
    while (!esp_hosted_cyberdeck_link_up()) {
        vTaskDelay(pdMS_TO_TICKS(200));
    }
    vTaskDelay(pdMS_TO_TICKS(3000));
    // Without our radio firmware only the update is offered.
    while (!radio_is_ours() || !start_bluetooth(name) || !bt_classic_c6_supported()) {
        set_state(headset_state::needs_radio);
        command c;
        if (xQueueReceive(s_queue, &c, portMAX_DELAY) == pdTRUE && c.what == cmd::update) {
            update_radio();
        }
    }
    if (!start_microphone()) {
        set_state(headset_state::failed, "Not enough memory.");
        vTaskDelete(nullptr);
    }
#if RELAY_HAS_RADIO_IMAGE
    {
        const bool outdated = headset_radio_outdated(bt_classic_radio_build(), BR_RADIO_BUILD);
        held h;
        s_status.update_offered = outdated;
    }
#endif
    set_state(headset_state::ready);
    note_saved();

    bool hold = false;
    int without_network = 0;
    int idle_rounds = 0;
    for (;;) {
        headset_state state;
        bool saved;
        {
            held h;
            state = s_status.state;
            saved = s_status.saved;
        }
        command c;
        if (xQueueReceive(s_queue, &c, pdMS_TO_TICKS(1800)) == pdTRUE) {
            hold = c.what == cmd::disconnect;
            run(c);
            continue;
        }
        without_network = have_network() ? 0 : without_network + 1;
        if (state == headset_state::connected) {
            if (!bt_classic_ready()) {
                set_state(headset_state::ready);
                note_saved();
            } else {
                held h;
                s_status.mic = bt_classic_has_mic();
            }
        } else if (state == headset_state::ready && saved && !hold &&
                   (without_network == 0 || without_network > 15) && called()) {
            connect_to(nullptr);
        }
        // A radio that restarted while nothing was connected is found here, about twice a minute.
        if (state == headset_state::ready && ++idle_rounds >= 15) {
            idle_rounds = 0;
            bt_classic_check_radio();
        }
        flush_bonds();
    }
}

void post(cmd what, int arg = 0)
{
    const command c = {what, arg};
    if (s_queue != nullptr) {
        xQueueSend(s_queue, &c, 0);
    }
}

}  // namespace

void headset_start(const char *name)
{
    if (s_queue != nullptr) {
        return;
    }
    s_lock = xSemaphoreCreateMutex();
    s_queue = xQueueCreate(4, sizeof(command));
    s_status.state = headset_state::starting;
#if RELAY_HAS_RADIO_IMAGE
    s_status.can_update = true;
#endif
    xTaskCreate(headset_task, "headset", 8192, strdup(name), 3, nullptr);
}

void headset_get(headset_status *out)
{
    if (s_lock == nullptr) {
        memset(out, 0, sizeof *out);
        return;
    }
    held h;
    *out = s_status;
}

void headset_search() { post(cmd::search); }
void headset_connect(int found_index) { post(cmd::connect, found_index); }
void headset_connect_saved() { post(cmd::connect_saved); }
void headset_disconnect() { post(cmd::disconnect); }
void headset_forget() { post(cmd::forget); }
void headset_test_tone() { post(cmd::tone); }
void headset_update_radio() { post(cmd::update); }

void headset_set_volume(int percent)
{
    s_volume = percent;
    headset_status st;
    headset_get(&st);
    if (st.state == headset_state::connected) {
        bt_classic_set_volume(headset_volume_255(percent));
    }
}

static bool s_streaming = false;   // only the player's task touches it
static headset_stream_gate s_gate; // the same

bool headset_play(const int16_t *pcm, size_t samples, uint32_t rate)
{
    headset_status st;
    headset_get(&st);
    if (st.state != headset_state::connected) {
        s_streaming = false;
        return false;
    }
    // Asked of the radio each time: a headset may stop its stream in the middle of a call.
    bt_classic_status_t bt = {};
    bt_classic_get_status(&bt);
    s_streaming = s_gate.ready(bt.state == BT_CLASSIC_STREAMING, esp_timer_get_time() / 1000,
                               [] { return bt_classic_start() == ESP_OK; });
    if (s_streaming) {
        bt_classic_write_pcm(pcm, static_cast<int>(samples), rate, 1, 200);
    }
    return s_streaming;   // false: the caller plays it on the speaker
}

void headset_play_end()
{
    if (s_streaming) {
        bt_classic_stop();
        s_streaming = false;
    }
}

bool headset_mic_open(int gain_percent)
{
    headset_status st;
    headset_get(&st);
    if (st.state != headset_state::connected || !st.mic) {
        return false;
    }
    s_mic_gain = gain_percent;
    xStreamBufferReset(s_pcm);
    s_mic_open = true;
    bt_classic_set_mic(true);
    return true;
}

bool headset_mic_read(void *out, size_t len)
{
    uint8_t *at = static_cast<uint8_t *>(out);
    while (len != 0) {
        // The microphone takes a moment to start; two seconds of nothing means it will not.
        const size_t got = xStreamBufferReceive(s_pcm, at, len, pdMS_TO_TICKS(2000));
        if (got == 0) {
            return false;
        }
        at += got;
        len -= got;
    }
    return true;
}

void headset_mic_close()
{
    s_mic_open = false;
    bt_classic_set_mic(false);
}
