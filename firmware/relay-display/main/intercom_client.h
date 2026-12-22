#pragma once

// The panel on Relay's intercom (the JC8012P4A1C): it signs in over `/intercom/ws` with its own key, waits to be put
// on a channel in Relay, joins that channel's LiveKit room, plays what is said there and talks while a button is
// held. Every call returns at once; a task does the work and `intercom_client_get` says where it has got to. A build
// for another chip reports `off` and does nothing.

#include <cstdint>

#include "intercom_format.h"
#include "settings.h"

enum class intercom_phase : uint8_t {
    off,            // Relay offers no intercom, or this board has none
    connecting,
    unreachable,
    waiting,        // the panel is not on a channel yet: add it in Relay, comparing `code`
    cert_changed,   // Relay's certificate is not the one the panel was added with
    joining,
    ready,
};

struct intercom_view {
    intercom_phase phase;
    char channel[kIntercomNameBytes];
    char code[20];
    int channels;       // how many the panel is on
    bool can_talk;
    bool talking;       // Relay has said the channel hears this panel
    char note[48];      // why the last press was not taken; empty otherwise
};

void intercom_client_start(const relay_settings_t &settings);
void intercom_client_get(intercom_view *out);
void intercom_client_press(bool down);
void intercom_client_next_channel();
// Whether talk buttons go to the intercom (the default) rather than Talkback. Kept in NVS.
// Forget the certificate and take a new key, so Relay shows the panel as one to add. For `cert_changed`.
void intercom_client_pair_again();

bool intercom_client_chosen();
void intercom_client_choose(bool intercom);
