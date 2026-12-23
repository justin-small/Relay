#pragma once

// Parent paging from a kids room panel (#313): the module's answers, the requests, and the pairing code.
//
// Over HTTPS only, on the port Relay's `targets` names (native/modules/parent_paging/src/panels.rs):
//
//   POST /paging/_panel/state    {"panel","key"}           {"state":"pair"|"no_room"|"ok","room","kids":[..],"pages":[..],..}
//   POST /paging/_panel/page     {"panel","key","kid"}     {"ok":true} or {"error":"<words>"}
//   POST /paging/_panel/arrived  {"panel","key","page"}    the same
//
// `key` is the panel's own secret. It trusts no certificate until the operator has compared the pairing code on this
// screen with the one on Relay's admin page; after that it sends the key to that certificate only.
//
// No LVGL or ESP-IDF here, so `test_native.cpp` checks it on a laptop.

#include <cstdint>
#include <cstdio>
#include <cstring>

#include "caption_format.h"

constexpr int kPagingKidsMax = 60;   // `panels::KIDS_MAX`
constexpr int kPagingPagesMax = 12;
constexpr size_t kPagingIdBytes = 24;
constexpr size_t kPagingNameBytes = 48;
constexpr size_t kPagingCodeBytes = 12;
constexpr size_t kPagingNoteBytes = 128;
constexpr size_t kPagingKeyBytes = 33;
constexpr size_t kPagingPairCodeBytes = 20;   // "XXXX XXXX XXXX XXXX"

struct paging_kid {
    char id[kPagingIdBytes] = {};
    char name[kPagingNameBytes] = {};
    char code[kPagingCodeBytes] = {};
    bool paged = false;
};

enum class paging_status : uint8_t { waiting, shown, sent, pending };

struct paging_page {
    char id[kPagingIdBytes] = {};
    char code[kPagingCodeBytes] = {};
    paging_status status = paging_status::waiting;
};

enum class paging_phase : uint8_t {
    connecting,     // nothing has been answered yet
    pair,           // waiting for the operator to pair this panel
    no_room,        // paired with a room that is gone
    ok,             // the room's list
    cert_changed,   // Relay's certificate is not the one this panel was paired with
    unreachable,
    not_offered,    // parent paging is off in Relay
};

struct paging_state {
    paging_phase phase = paging_phase::connecting;
    char room[kPagingNameBytes] = {};
    char note[kPagingNoteBytes] = {};
    char pair_code[kPagingPairCodeBytes] = {};
    int more = 0;
    int kid_count = 0;
    paging_kid kids[kPagingKidsMax];
    int page_count = 0;
    paging_page pages[kPagingPagesMax];
};

// An id as it goes into a request: letters, digits, '-' and '_'.
inline bool paging_id_ok(const char *id)
{
    size_t n = 0;
    for (; id[n] != '\0'; ++n) {
        const char c = id[n];
        if (n >= kPagingIdBytes - 1 || !((c >= 'a' && c <= 'z') || (c >= 'A' && c <= 'Z') || (c >= '0' && c <= '9') ||
                                         c == '-' || c == '_')) {
            return false;
        }
    }
    return n > 0;
}

// One string field, folded to what the font draws. Empty when it is not there.
inline void paging_text(const char *obj, const char *e, const char *key, char *out, size_t cap)
{
    out[0] = '\0';
    char raw[192] = {};
    size_t n = 0;
    const char *v = caption_json::get(obj, e, key);
    if (v != nullptr && caption_json::read_string(v, e, raw, sizeof raw, &n)) {
        caption_fold(raw, strnlen(raw, sizeof raw), out, cap);
    }
}

// An id field. False when it is missing, too long or not one: it is never cut into another id.
inline bool paging_read_id(const char *obj, const char *e, const char *key, char (&out)[kPagingIdBytes])
{
    char raw[kPagingIdBytes + 8] = {};
    size_t n = 0;
    const char *v = caption_json::get(obj, e, key);
    if (v == nullptr || !caption_json::read_string(v, e, raw, sizeof raw, &n) || !paging_id_ok(raw)) {
        return false;
    }
    memcpy(out, raw, strlen(raw) + 1);
    return true;
}

// Read the answer to `state` into `*s`, which is too big for a task's stack. False when it is not one, and `*s` is then
// cleared. The pairing code is the caller's: Relay does not send it.
inline bool paging_apply(paging_state *s, const char *json, size_t len)
{
    memset(static_cast<void *>(s), 0, sizeof *s);
    const char *e = json + len;
    const char *p = caption_json::ws(json, e);
    if (p == nullptr || p >= e || *p != '{' || caption_json::skip_value(p, e) == nullptr) {
        return false;
    }
    char word[16] = {};
    size_t n = 0;
    const char *v = caption_json::get(p, e, "state");
    if (v == nullptr || !caption_json::read_string(v, e, word, sizeof word, &n)) {
        return false;
    }
    if (strcmp(word, "pair") == 0) {
        s->phase = paging_phase::pair;
        return true;
    }
    if (strcmp(word, "no_room") == 0) {
        s->phase = paging_phase::no_room;
        return true;
    }
    if (strcmp(word, "ok") != 0) {
        return false;
    }
    s->phase = paging_phase::ok;
    paging_text(p, e, "room", s->room, sizeof s->room);
    paging_text(p, e, "note", s->note, sizeof s->note);
    uint64_t more = 0;
    v = caption_json::get(p, e, "more");
    if (v != nullptr && caption_json::read_uint(v, e, &more) && more <= 9999) {
        s->more = static_cast<int>(more);
    }
    caption_json::array_iter it;
    v = caption_json::get(p, e, "kids");
    if (v != nullptr && caption_json::array_begin(v, e, &it)) {
        while (s->kid_count < kPagingKidsMax) {
            const char *item = caption_json::array_next(&it);
            if (item == nullptr) {
                break;
            }
            paging_kid &k = s->kids[s->kid_count];
            if (!paging_read_id(item, e, "id", k.id)) {
                continue;
            }
            paging_text(item, e, "name", k.name, sizeof k.name);
            paging_text(item, e, "code", k.code, sizeof k.code);
            char page[kPagingIdBytes] = {};
            k.paged = paging_read_id(item, e, "page", page);
            ++s->kid_count;
        }
    }
    v = caption_json::get(p, e, "pages");
    if (v != nullptr && caption_json::array_begin(v, e, &it)) {
        while (s->page_count < kPagingPagesMax) {
            const char *item = caption_json::array_next(&it);
            if (item == nullptr) {
                break;
            }
            paging_page &g = s->pages[s->page_count];
            if (!paging_read_id(item, e, "id", g.id)) {
                continue;
            }
            paging_text(item, e, "code", g.code, sizeof g.code);
            char status[12] = {};
            paging_text(item, e, "status", status, sizeof status);
            g.status = strcmp(status, "shown") == 0     ? paging_status::shown
                       : strcmp(status, "sent") == 0    ? paging_status::sent
                       : strcmp(status, "pending") == 0 ? paging_status::pending
                                                        : paging_status::waiting;
            ++s->page_count;
        }
    }
    return true;
}

// The pages this panel has already sounded for (#1137). The first list after a start is silent; after that a page
// not heard before sounds, whether or not Relay was lost in between.
struct paging_heard {
    bool listed = false;
    int count = 0;
    char ids[kPagingPagesMax][kPagingIdBytes] = {};

    // Takes a state from Relay. True when it brings a new page.
    bool take(const paging_state &s)
    {
        if (s.phase != paging_phase::ok) {
            return false;
        }
        bool fresh = false;
        for (int i = 0; i < s.page_count && listed; ++i) {
            bool known = false;
            for (int j = 0; j < count; ++j) {
                known = known || strcmp(ids[j], s.pages[i].id) == 0;
            }
            fresh = fresh || !known;
        }
        listed = true;
        count = s.page_count;
        for (int i = 0; i < count; ++i) {
            memcpy(ids[i], s.pages[i].id, sizeof ids[i]);
        }
        return fresh;
    }
};

inline const char *paging_status_words(paging_status s)
{
    switch (s) {
    case paging_status::waiting: return "Waiting for the booth";
    case paging_status::shown: return "On screen";
    case paging_status::sent: return "Sent to ProPresenter";
    case paging_status::pending: return "Not on screen yet";
    }
    return "";
}

// What the pane says instead of the room's list, or null while it has the list.
inline const char *paging_idle_text(paging_phase p)
{
    switch (p) {
    case paging_phase::connecting: return "Connecting to Relay";
    case paging_phase::pair:
        return "To use parent paging here, open Parent paging in Relay admin,\n"
               "check that it shows this code, and pair this panel with a room.";
    case paging_phase::no_room: return "This panel's room is gone. Choose another in Relay admin.";
    case paging_phase::cert_changed:
        return "Relay's certificate is not the one this panel was paired with.\n"
               "Tap Pair again, then pair it in Relay admin.";
    case paging_phase::unreachable: return "Relay did not answer";
    case paging_phase::not_offered: return "Parent paging is off in Relay";
    case paging_phase::ok: break;
    }
    return nullptr;
}

constexpr int kPagingActionsMax = 8;

// A tap waiting to be sent: "page" a child or mark a page "arrived". `label` is the name or code its result is told by.
struct paging_action {
    char what[8] = {};
    char target[kPagingIdBytes] = {};
    char label[kPagingNameBytes] = {};
};

// Taps made while a request is on its way, sent in the order they were made.
struct paging_queue {
    paging_action items[kPagingActionsMax];
    int head = 0;
    int count = 0;

    // False when it is full. The same tap already waiting is not added twice.
    bool push(const char *what, const char *target, const char *label)
    {
        for (int i = 0; i < count; ++i) {
            const paging_action &a = items[(head + i) % kPagingActionsMax];
            if (strcmp(a.what, what) == 0 && strcmp(a.target, target) == 0) {
                return true;
            }
        }
        if (count >= kPagingActionsMax) {
            return false;
        }
        paging_action &a = items[(head + count) % kPagingActionsMax];
        snprintf(a.what, sizeof a.what, "%s", what);
        snprintf(a.target, sizeof a.target, "%s", target);
        snprintf(a.label, sizeof a.label, "%s", label);
        ++count;
        return true;
    }

    bool pop(paging_action *out)
    {
        if (count == 0) {
            return false;
        }
        *out = items[head];
        head = (head + 1) % kPagingActionsMax;
        --count;
        return true;
    }
};

// The request for `what` ("state", "page" or "arrived"). `field` and `id` add one more member ("kid" or "page"), or are
// null. 0 for anything that is not what it should be, or a buffer too small.
inline size_t paging_request(char *out, size_t cap, const char *host, uint16_t port, const char *what,
                             const char *panel_id, const char *key, const char *field, const char *id,
                             const char *version)
{
    if (!settings_panel_id_valid(panel_id) || !settings_panel_id_valid(key) ||
        (field != nullptr && (id == nullptr || !paging_id_ok(id)))) {
        return 0;
    }
    char body[160];
    int blen = snprintf(body, sizeof body, "{\"panel\":\"%s\",\"key\":\"%s\"", panel_id, key);
    if (field != nullptr) {
        blen += snprintf(body + blen, sizeof body - blen, ",\"%s\":\"%s\"", field, id);
    }
    blen += snprintf(body + blen, sizeof body - blen, "}");
    const int n = snprintf(out, cap,
                           "POST /paging/_panel/%s HTTP/1.1\r\n"
                           "Host: %s:%u\r\n"
                           "Content-Type: application/json\r\n"
                           "Content-Length: %d\r\n"
                           "User-Agent: relay-display/%s\r\n"
                           "Connection: close\r\n"
                           "\r\n"
                           "%s",
                           what, host, static_cast<unsigned>(port), blen, version, body);
    return n > 0 && static_cast<size_t>(n) < cap ? static_cast<size_t>(n) : 0;
}

// What the pairing code is the SHA-256 of: the certificate's fingerprint in lower-case hex, ':', the key
// (`panels::pairing_code`).
inline void paging_pair_input(const uint8_t (&fingerprint)[32], const char *key, char *out, size_t cap)
{
    size_t o = 0;
    for (int i = 0; i < 32 && o + 2 < cap; ++i) {
        o += snprintf(out + o, cap - o, "%02x", fingerprint[i]);
    }
    snprintf(out + o, cap - o, ":%s", key);
}

// The first 64 bits of that SHA-256, as both ends show them.
inline void paging_pair_code(const uint8_t (&digest)[32], char (&out)[kPagingPairCodeBytes])
{
    snprintf(out, sizeof out, "%02X%02X %02X%02X %02X%02X %02X%02X", digest[0], digest[1], digest[2], digest[3],
             digest[4], digest[5], digest[6], digest[7]);
}

// What a connection showed: the SHA-256 of the certificate, and of its public key (SubjectPublicKeyInfo).
struct relay_seen {
    uint8_t cert[32] = {};
    uint8_t key[32] = {};
};

// The Relay a panel was added to. Relay keeps its key when it replaces its certificate, so the key's hash decides once
// the panel has it. A panel added before it was kept has only the certificate's, and takes the key from that one.
struct relay_pin {
    relay_seen kept;
    bool has_cert = false;
    bool has_key = false;

    bool set() const { return has_cert || has_key; }

    bool matches(const relay_seen &seen) const
    {
        if (has_key) {
            return memcmp(seen.key, kept.key, sizeof kept.key) == 0;
        }
        return has_cert && memcmp(seen.cert, kept.cert, sizeof kept.cert) == 0;
    }

    // Keep what this connection showed. True when that changed what is kept.
    bool keep(const relay_seen &seen)
    {
        if (has_cert && has_key && memcmp(&kept, &seen, sizeof kept) == 0) {
            return false;
        }
        kept = seen;
        has_cert = has_key = true;
        return true;
    }
};
