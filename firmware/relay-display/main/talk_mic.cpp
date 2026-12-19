// The microphone. `talk_mic.h` says what it gives.

#include "talk_mic.h"

#include "sdkconfig.h"

#if CONFIG_IDF_TARGET_ESP32P4

#include "board_i2c.h"
#include "boards/jc8012p4a1c.h"
#include "driver/i2s_std.h"
#include "esp_codec_dev.h"
#include "esp_codec_dev_defaults.h"
#include "esp_log.h"
#include "talk_format.h"

namespace {

const char *TAG = "talk";

constexpr float kGainDb = 30.0f;   // speech on the 10.1" panel peaks well under full scale

esp_codec_dev_handle_t s_mic = nullptr;

// Once: the I2S channel, the codec on the board's I2C bus, and the device over both.
esp_codec_dev_handle_t make()
{
    i2s_chan_config_t channel = I2S_CHANNEL_DEFAULT_CONFIG(I2S_NUM_0, I2S_ROLE_MASTER);
    // 400 ms of DMA buffers, so a busy processor does not lose speech (the default is 60 ms). Receive only: the speaker is never used.
    channel.dma_desc_num = 20;
    channel.dma_frame_num = kTalkRate / 50;
    i2s_chan_handle_t rx = nullptr;
    if (i2s_new_channel(&channel, nullptr, &rx) != ESP_OK) {
        return nullptr;
    }
    i2s_std_config_t std_cfg = {};
    std_cfg.clk_cfg = I2S_STD_CLK_DEFAULT_CONFIG(kTalkRate);
    std_cfg.slot_cfg = I2S_STD_PHILIPS_SLOT_DEFAULT_CONFIG(I2S_DATA_BIT_WIDTH_16BIT, I2S_SLOT_MODE_STEREO);
    std_cfg.gpio_cfg.mclk = static_cast<gpio_num_t>(kPinI2sMclk);
    std_cfg.gpio_cfg.bclk = static_cast<gpio_num_t>(kPinI2sBclk);
    std_cfg.gpio_cfg.ws = static_cast<gpio_num_t>(kPinI2sWs);
    std_cfg.gpio_cfg.dout = I2S_GPIO_UNUSED;
    std_cfg.gpio_cfg.din = static_cast<gpio_num_t>(kPinI2sDin);
    if (i2s_channel_init_std_mode(rx, &std_cfg) != ESP_OK || i2s_channel_enable(rx) != ESP_OK) {
        return nullptr;
    }

    audio_codec_i2s_cfg_t i2s_cfg = {};
    i2s_cfg.port = I2S_NUM_0;
    i2s_cfg.rx_handle = rx;
    audio_codec_i2c_cfg_t i2c_cfg = {};
    i2c_cfg.addr = ES8311_CODEC_DEFAULT_ADDR;
    i2c_cfg.bus_handle = board_i2c_init();
    es8311_codec_cfg_t es = {};
    es.ctrl_if = audio_codec_new_i2c_ctrl(&i2c_cfg);
    es.gpio_if = audio_codec_new_gpio();
    es.codec_mode = ESP_CODEC_DEV_WORK_MODE_ADC;
    es.pa_pin = -1;   // the speaker's amplifier stays off: this only listens
    es.use_mclk = true;
    esp_codec_dev_cfg_t dev = {};
    dev.dev_type = ESP_CODEC_DEV_TYPE_IN;
    dev.codec_if = es8311_codec_new(&es);
    dev.data_if = audio_codec_new_i2s_data(&i2s_cfg);
    return dev.codec_if != nullptr && dev.data_if != nullptr ? esp_codec_dev_new(&dev) : nullptr;
}

}  // namespace

bool talk_mic_open()
{
    static bool tried = false;
    if (!tried) {
        tried = true;
        s_mic = make();
        if (s_mic == nullptr) {
            ESP_LOGE(TAG, "talk: the audio codec did not start");
        }
    }
    if (s_mic == nullptr) {
        return false;
    }
    esp_codec_dev_sample_info_t fs = {};
    fs.bits_per_sample = 16;
    fs.channel = 1;
    fs.sample_rate = kTalkRate;
    if (esp_codec_dev_open(s_mic, &fs) != ESP_CODEC_DEV_OK) {
        return false;
    }
    esp_codec_dev_set_in_gain(s_mic, kGainDb);
    // The codec starts with a full-scale click: the first 100 ms are thrown away.
    static uint8_t click[kTalkChunkBytes];
    esp_codec_dev_read(s_mic, click, sizeof click);
    return true;
}

bool talk_mic_read(void *out, size_t len)
{
    return esp_codec_dev_read(s_mic, out, static_cast<int>(len)) == ESP_CODEC_DEV_OK;
}

void talk_mic_close()
{
    esp_codec_dev_close(s_mic);
}

#else

#include <cstring>

#include "freertos/FreeRTOS.h"
#include "freertos/task.h"
#include "talk_format.h"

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
