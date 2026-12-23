/* Raw HCI over esp_hosted 2.11 with the ESP-IDF Bluetooth stack disabled (CONFIG_BT_ENABLED unset). */
#include <stdlib.h>
#include <string.h>
#include "esp_heap_caps.h"
#include "esp_hosted.h"
#include "esp_hosted_cyberdeck.h"
#include "esp_log.h"

/* Private to esp_hosted; the same calls its own HCI drivers make. ESP_HCI_IF is 4 in esp_hosted_interface.h. */
extern uint8_t is_transport_tx_ready(void);
extern int esp_hosted_tx(uint8_t iface_type, uint8_t iface_num, uint8_t *payload_buf, uint16_t payload_len,
                         uint8_t buff_zerocopy, uint8_t *buffer_to_free, void (*free_buf_func)(void *ptr),
                         uint8_t flags);
#define BTC_HCI_IF 4

static const char *TAG = "btc_hosted";
static esp_hosted_cyberdeck_hci_rx_cb_t s_cb;
static bool s_controller_up;
static bool s_started_before; /* a controller that may already be running: refusing to start it again is no fault */

void esp_hosted_cyberdeck_reset(void)
{
    s_controller_up = false;
}

/* Overrides esp_hosted's weak handler; the packet starts with its H4 type byte. */
int hci_rx_handler(uint8_t *buf, size_t buf_len)
{
    if (s_cb && buf && buf_len) s_cb(buf, (uint32_t)buf_len);
    return ESP_OK;
}

bool esp_hosted_cyberdeck_link_up(void)
{
    return is_transport_tx_ready() != 0;
}

bool esp_hosted_cyberdeck_transport_up(void)
{
    return s_controller_up && is_transport_tx_ready() != 0;
}

esp_err_t esp_hosted_cyberdeck_connect(uint32_t timeout_ms)
{
    (void)timeout_ms;
    if (!is_transport_tx_ready() && esp_hosted_connect_to_slave() != 0) return ESP_ERR_TIMEOUT;
    if (!s_controller_up) {
        /* The co-processor starts its controller (and the Classic radio) only when asked. */
        esp_err_t e = esp_hosted_bt_controller_init();
        if (e == ESP_OK) e = esp_hosted_bt_controller_enable();
        if (e != ESP_OK && !s_started_before) {
            ESP_LOGE(TAG, "co-processor Bluetooth: %s", esp_err_to_name(e));
            return e;
        }
        s_controller_up = true;
        s_started_before = true;
    }
    return ESP_OK;
}

esp_err_t esp_hosted_cyberdeck_add_hci_rx_cb(esp_hosted_cyberdeck_hci_rx_cb_t cb)
{
    s_cb = cb;
    return ESP_OK;
}

int esp_hosted_cyberdeck_hci_tx(const uint8_t *data, uint16_t len)
{
    if (!data || !len || !is_transport_tx_ready()) return ESP_FAIL;
    uint8_t *copy = heap_caps_aligned_alloc(64, len, MALLOC_CAP_DMA | MALLOC_CAP_INTERNAL);
    if (!copy) return ESP_ERR_NO_MEM;
    memcpy(copy, data, len);
    /* The transport owns the copy from here, also when it fails. */
    return esp_hosted_tx(BTC_HCI_IF, 0, copy, len, 0, copy, free, 0);
}
