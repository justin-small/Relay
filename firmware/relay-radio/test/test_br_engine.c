/* The engine on the host, with a platform that only records what it is asked. From firmware/relay-radio:
 *   cc -std=c11 -Wall -Werror -I br_ll test/test_br_engine.c br_ll/br_*.c -o /tmp/test_br_engine && /tmp/test_br_engine */
#include <assert.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include "br_engine.h"
#include "br_platform.h"
#include "br_proto.h"

static uint32_t s_now;
static uint32_t s_anchor; /* of the last transmit or receive slot asked for */
static unsigned s_slots;

static int tx(void *c, const br_radio_tx_req_t *r) { (void)c; s_anchor = r->anchor_us; s_slots++; return 0; }
static int rx(void *c, const br_radio_rx_req_t *r) { (void)c; s_anchor = r->anchor_us; s_slots++; return 0; }
static int pair(void *c, const br_radio_tx_req_t *t, const br_radio_rx_req_t *r) { (void)r; return tx(c, t); }
static uint32_t now_us(void *c) { (void)c; return s_now; }
static void to_host(void *c, const uint8_t *h4, uint16_t len) { (void)c; (void)h4; (void)len; }

static br_engine_t *engine(void)
{
	static const br_platform_ops_t ops = {
		.schedule_tx = tx, .schedule_rx = rx, .schedule_tx_rx = pair, .hci_to_host = to_host, .now_us = now_us,
	};
	static const uint8_t mac[6] = { 1, 2, 3, 4, 5, 6 };
	br_engine_t *e = br_engine_init(malloc(br_engine_storage_size()), br_engine_storage_size(), &ops, mac);
	assert(e);
	return e;
}

/* An inquiry after `idle_us` of silence starts within a few slots. */
static void starts_at_once_after(uint32_t idle_us)
{
	s_now = 1000u;
	br_engine_t *e = engine();
	s_now += idle_us;
	s_slots = 0u;
	static const uint8_t inquiry[9] = { 0x01, 0x01, 0x04, 5, 0x33, 0x8B, 0x9E, 4, 0 };
	assert(br_engine_hci_from_host(e, inquiry, sizeof(inquiry)));
	assert(s_slots == 1u);
	assert((uint32_t)(s_anchor - s_now) < 10u * 625u);
	assert(br_engine_busy(e));
	free(e);
}

/* Listening for a call leaves the state idle, and still counts for the crash guard. */
static void listening_is_busy(void)
{
	s_now = 1000u;
	br_engine_t *e = engine();
	assert(!br_engine_busy(e));
	const uint8_t listen[10] = { 0x01, 0x31, 0xFC, 6, 'B', 'R', 'C', '6', BR_VS_SET_LISTEN, 1 };
	assert(br_engine_hci_from_host(e, listen, sizeof(listen)));
	assert(br_engine_get_state(e) == BR_STATE_IDLE);
	assert(br_engine_busy(e));
	free(e);
}

int main(void)
{
	starts_at_once_after(2000u);
	starts_at_once_after(40u * 60u * 1000000u);
	starts_at_once_after(80u * 60u * 1000000u);
	listening_is_busy();
	puts("br_engine: ok");
	return 0;
}
