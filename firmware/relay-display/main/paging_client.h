#pragma once

// Parent paging's client (#313): a task of its own that talks to the parent paging module over HTTPS, pinned to the
// certificate the panel was paired with. It asks only while a Paging pane is on the glass. Built only with
// CONFIG_RELAY_PAGING. The wire is `paging_format.h`'s.

#include <cstdint>

#include "esp_err.h"
#include "paging_format.h"
#include "settings_format.h"

esp_err_t paging_client_start(const relay_settings_t &settings);

// A Paging pane is on the glass: called from its tick.
void paging_client_wanted();

// Copy the state into `*out` when it has changed since `*revision`. True when it did.
bool paging_client_get(paging_state *out, uint32_t *revision);

// What happened to the last tap, in words; empty when there is nothing to say.
void paging_client_message(char *out, size_t cap);

// Page the parent of the child with this id, and mark a page's parent as arrived. Each waits its turn; `name` and
// `code` say which one a result is about.
void paging_client_page(const char *kid, const char *name);
void paging_client_arrived(const char *page, const char *code);

// Forget the key and the certificate, and ask to be paired again.
void paging_client_pair_again();
