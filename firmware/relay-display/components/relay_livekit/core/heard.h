/*
 * Relay: which one remote audio track is heard. No LiveKit types, so main/test_native.cpp checks it.
 */
#pragma once

#include <stdbool.h>
#include <stddef.h>
#include <string.h>

#define HEARD_MAX 16
#define HEARD_SID_BYTES 48

typedef struct {
    char participant[HEARD_SID_BYTES];
    char track[HEARD_SID_BYTES];
} heard_track_t;

/* The unmuted remote audio tracks, and the one subscribed to (empty: none). All zero is an empty room. */
typedef struct {
    heard_track_t tracks[HEARD_MAX];
    int count;
    char chosen[HEARD_SID_BYTES];
} heard_t;

static inline void heard_copy(char *to, const char *from)
{
    size_t n = 0;
    while (n < HEARD_SID_BYTES - 1 && from[n] != '\0') {
        ++n;
    }
    memcpy(to, from, n);
    to[n] = '\0';
}

/* Forget what a participant had: what it has now is added again, unless it has left. */
static inline void heard_forget(heard_t *h, const char *participant)
{
    int kept = 0;
    for (int i = 0; i < h->count; i++) {
        if (strncmp(h->tracks[i].participant, participant, HEARD_SID_BYTES - 1) != 0) {
            h->tracks[kept++] = h->tracks[i];
        }
    }
    h->count = kept;
}

static inline void heard_add(heard_t *h, const char *participant, const char *track)
{
    if (h->count < HEARD_MAX && track[0] != '\0') {
        heard_copy(h->tracks[h->count].participant, participant);
        heard_copy(h->tracks[h->count].track, track);
        h->count++;
    }
}

/* Choose again after a change: the track heard is kept while it is still there, and otherwise the longest waiting one
 * is taken. True when the choice changed; `dropped` then holds the one to stop (empty: none). */
static inline bool heard_choose(heard_t *h, char dropped[HEARD_SID_BYTES])
{
    dropped[0] = '\0';
    for (int i = 0; i < h->count; i++) {
        if (strcmp(h->tracks[i].track, h->chosen) == 0) {
            return false;
        }
    }
    if (h->chosen[0] == '\0' && h->count == 0) {
        return false;
    }
    heard_copy(dropped, h->chosen);
    heard_copy(h->chosen, h->count > 0 ? h->tracks[0].track : "");
    return true;
}
