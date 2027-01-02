// The microphone. `talk_mic.h` says what it gives.

#include "talk_mic.h"

#include "audio_levels.h"
#include "relay_headset.h"

#include "sdkconfig.h"

#if CONFIG_IDF_TARGET_ESP32P4

#include "board_i2c.h"
#include <atomic>

#include "boards/jc8012p4a1c.h"
#include "driver/i2s_std.h"
#include "esp_codec_dev.h"
#include "esp_codec_dev_defaults.h"
#include "esp_log.h"
#include "freertos/FreeRTOS.h"
#include "freertos/semphr.h"
#include "talk_format.h"

namespace {

const char *TAG = "talk";


esp_codec_dev_handle_t s_mic = nullptr;
esp_codec_dev_handle_t s_speaker = nullptr;
bool s_on_headset = false;   // this press listens to the headset, not the codec
std::atomic<bool> s_busy{false};   // the microphone is open

SemaphoreHandle_t play_lock()
{
    static const SemaphoreHandle_t lock = xSemaphoreCreateRecursiveMutex();
    return lock;
}

// Once: the I2S channels, the codec on the board's I2C bus, and a device each way over both.
void make()
{
    i2s_chan_config_t channel = I2S_CHANNEL_DEFAULT_CONFIG(I2S_NUM_0, I2S_ROLE_MASTER);
    // Six 10 ms buffers per direction at 24 kHz stereo take 11,520 DMA bytes. The old 400 ms
    // rings needed 76,800 bytes before descriptors, more than the free DMA heap in intercom (#1269).
    channel.dma_desc_num = 6;
    channel.dma_frame_num = kTalkRate / 100;
    channel.auto_clear_after_cb = true;   // silence, not the last block again, when nothing is played
    i2s_chan_handle_t tx = nullptr;
    i2s_chan_handle_t rx = nullptr;
    if (i2s_new_channel(&channel, &tx, &rx) != ESP_OK) {
        return;
    }
    i2s_std_config_t std_cfg = {};
    std_cfg.clk_cfg = I2S_STD_CLK_DEFAULT_CONFIG(kTalkRate);
    std_cfg.slot_cfg = I2S_STD_PHILIPS_SLOT_DEFAULT_CONFIG(I2S_DATA_BIT_WIDTH_16BIT, I2S_SLOT_MODE_STEREO);
    std_cfg.gpio_cfg.mclk = static_cast<gpio_num_t>(kPinI2sMclk);
    std_cfg.gpio_cfg.bclk = static_cast<gpio_num_t>(kPinI2sBclk);
    std_cfg.gpio_cfg.ws = static_cast<gpio_num_t>(kPinI2sWs);
    std_cfg.gpio_cfg.dout = static_cast<gpio_num_t>(kPinI2sDout);
    std_cfg.gpio_cfg.din = static_cast<gpio_num_t>(kPinI2sDin);
    if (i2s_channel_init_std_mode(tx, &std_cfg) != ESP_OK || i2s_channel_init_std_mode(rx, &std_cfg) != ESP_OK ||
        i2s_channel_enable(tx) != ESP_OK || i2s_channel_enable(rx) != ESP_OK) {
        return;
    }

    audio_codec_i2s_cfg_t i2s_cfg = {};
    i2s_cfg.port = I2S_NUM_0;
    i2s_cfg.rx_handle = rx;
    i2s_cfg.tx_handle = tx;
    audio_codec_i2c_cfg_t i2c_cfg = {};
    i2c_cfg.addr = ES8311_CODEC_DEFAULT_ADDR;
    i2c_cfg.bus_handle = board_i2c_init();
    es8311_codec_cfg_t es = {};
    es.ctrl_if = audio_codec_new_i2c_ctrl(&i2c_cfg);
    es.gpio_if = audio_codec_new_gpio();
    es.codec_mode = ESP_CODEC_DEV_WORK_MODE_BOTH;
    es.pa_pin = kPinSpeakerAmp;
    es.use_mclk = true;
    esp_codec_dev_cfg_t dev = {};
    dev.codec_if = es8311_codec_new(&es);
    dev.data_if = audio_codec_new_i2s_data(&i2s_cfg);
    if (dev.codec_if == nullptr || dev.data_if == nullptr) {
        return;
    }
    dev.dev_type = ESP_CODEC_DEV_TYPE_IN;
    s_mic = esp_codec_dev_new(&dev);
    dev.dev_type = ESP_CODEC_DEV_TYPE_OUT;
    s_speaker = esp_codec_dev_new(&dev);
}

// The microphone's and the speaker's first use both come here, from different tasks: C++ runs it once.
void ready()
{
    static const bool made = [] {
        make();
        if (s_mic == nullptr) {
            ESP_LOGE(TAG, "talk: the audio codec did not start");
        }
        return true;
    }();
    static_cast<void>(made);
}

esp_codec_dev_sample_info_t format()
{
    esp_codec_dev_sample_info_t fs = {};
    fs.bits_per_sample = 16;
    fs.channel = 1;
    fs.sample_rate = kTalkRate;
    return fs;
}

}  // namespace

void talk_speaker_write(const int16_t *pcm, size_t samples)
{
    static bool open = false;
    static int volume = -1;
    ready();
    if (s_speaker == nullptr) {
        return;
    }
    if (!open) {
        esp_codec_dev_sample_info_t fs = format();
        if (esp_codec_dev_open(s_speaker, &fs) != ESP_CODEC_DEV_OK) {
            return;
        }
        // Both handles share one ES8311. Once playback is open, closing the input should
        // stop RX without suspending the DAC and switching off the speaker amplifier.
        if (s_mic != nullptr) {
            esp_codec_set_disable_when_closed(s_mic, false);
        }
        // The stock curve gives -15 dB at 70%. With the driver's 3.6 dB compensation for
        // the 3.3 V DAC and 5 V amplifier, -3.5 dB puts the DAC at unity at that setting.
        // Keep the quiet end and the existing maximum. The driver copies these points.
        esp_codec_dev_vol_map_t points[] = {{0, -50.0f}, {20, -35.0f}, {50, -12.0f}, {70, -3.5f}, {100, 0.0f}};
        esp_codec_dev_vol_curve_t curve = {points, 5};
        if (esp_codec_dev_set_vol_curve(s_speaker, &curve) != ESP_CODEC_DEV_OK) {
            ESP_LOGW(TAG, "using default speaker volume curve");
        }
        open = true;
    }
    const int requested = audio_level_get(audio_level::panel_speaker);
    if (volume != requested) {
        if (esp_codec_dev_set_out_vol(s_speaker, requested) != ESP_CODEC_DEV_OK ||
            esp_codec_dev_set_out_mute(s_speaker, requested == 0) != ESP_CODEC_DEV_OK) {
            return;
        }
        volume = requested;
#if CONFIG_RELAY_DEV_DIAG
        int dac = 0;
        if (esp_codec_dev_read_reg(s_speaker, 0x32, &dac) == ESP_CODEC_DEV_OK) {
            ESP_LOGI(TAG, "panel speaker %d%%, ES8311 DAC register 0x%02x", volume, dac);
        }
#endif
    }
    const int result = esp_codec_dev_write(s_speaker, const_cast<int16_t *>(pcm), static_cast<int>(samples * sizeof pcm[0]));
#if CONFIG_RELAY_DEV_DIAG
    static bool played = false;
    if (!played && result == ESP_CODEC_DEV_OK) {
        ESP_LOGI(TAG, "first audio block written to panel speaker");
        played = true;
    }
#else
    static_cast<void>(result);
#endif
}

void talk_play_hold()
{
    xSemaphoreTakeRecursive(play_lock(), portMAX_DELAY);
}

void talk_play_release()
{
    xSemaphoreGiveRecursive(play_lock());
}

void talk_play(const int16_t *pcm, size_t samples)
{
    talk_play_hold();
    if (!headset_play(pcm, samples, kTalkRate)) {
        talk_speaker_write(pcm, samples);
    }
    talk_play_release();
}

void talk_play_end()
{
    talk_play_hold();
    headset_play_end();
    talk_play_release();
}

bool talk_mic_busy()
{
    return s_busy;
}

bool talk_mic_open()
{
    s_busy = true;   // before the codec is read, so a tone stops at once
    // A connected headset with a microphone is the one spoken into.
    s_on_headset = headset_mic_open(audio_level_get(audio_level::headset_mic));
    if (s_on_headset) {
        return true;
    }
    ready();
    if (s_mic == nullptr) {
        s_busy = false;
        return false;
    }
    esp_codec_dev_sample_info_t fs = format();
    talk_play_hold();
    const int result = esp_codec_dev_open(s_mic, &fs);
    talk_play_release();
    if (result != ESP_CODEC_DEV_OK) {
        s_busy = false;
        return false;
    }
    esp_codec_dev_set_in_gain(s_mic, static_cast<float>(audio_level_get(audio_level::panel_mic)));
    // The codec starts with a full-scale click: the first 100 ms are thrown away.
    static uint8_t click[kTalkChunkBytes];
    esp_codec_dev_read(s_mic, click, sizeof click);
    return true;
}

bool talk_mic_read(void *out, size_t len)
{
    if (s_on_headset) {
        return headset_mic_read(out, len);
    }
    return esp_codec_dev_read(s_mic, out, static_cast<int>(len)) == ESP_CODEC_DEV_OK;
}

void talk_mic_close()
{
    if (s_on_headset) {
        headset_mic_close();
    } else {
        talk_play_hold();
        esp_codec_dev_close(s_mic);
        talk_play_release();
    }
    s_busy = false;
}

#else

#include <cstdint>
#include <cstring>

#include "freertos/FreeRTOS.h"
#include "freertos/task.h"
#include "talk_format.h"

void talk_speaker_write(const int16_t *, size_t)
{
}

bool talk_mic_open()
{
    return true;
}

bool talk_mic_read(void *out, size_t len)
{
    vTaskDelay(pdMS_TO_TICKS(len * 1000 / (kTalkRate * 2)));
    memset(out, 0, len);
    return true;
}

void talk_mic_close()
{
}

#endif
