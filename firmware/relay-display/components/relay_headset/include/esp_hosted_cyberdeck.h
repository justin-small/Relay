/* The four calls the headset host needs from esp_hosted, on an unpatched esp_hosted 2.11. */
#pragma once
#include <stdbool.h>
#include <stdint.h>
#include "esp_err.h"
#ifdef __cplusplus
extern "C" {
#endif
typedef void (*esp_hosted_cyberdeck_hci_rx_cb_t)(const uint8_t *data, uint32_t len);
esp_err_t esp_hosted_cyberdeck_add_hci_rx_cb(esp_hosted_cyberdeck_hci_rx_cb_t cb);
int esp_hosted_cyberdeck_hci_tx(const uint8_t *data, uint16_t len);
esp_err_t esp_hosted_cyberdeck_connect(uint32_t timeout_ms);
bool esp_hosted_cyberdeck_transport_up(void);
/* The co-processor may have restarted: the next connect starts its controller again. */
void esp_hosted_cyberdeck_reset(void);
/* The link to the co-processor is up (the network brings it up): nothing is asked of it before that. */
bool esp_hosted_cyberdeck_link_up(void);
#ifdef __cplusplus
}
#endif
