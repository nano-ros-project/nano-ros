/* GitHub #8336 — an arrival while a subscription callback runs in place.
 *
 * No agent. A reliable publish inside an in-place callback flushes the
 * session, and the flush delivers inbound samples to `xrce_topic_callback`
 * while the callback still borrows its ring entry. Those arrivals must land in
 * the ring's other entries, up to DEPTH - 1, as zenoh's ring keeps them; only
 * the one that would overwrite the borrowed entry (ring full) is dropped, and
 * the borrowed bytes never change under the callback. Before, every such
 * arrival was dropped, whatever room the ring had.
 */

#include "internal.h"
#include "nros/rmw_entity.h"
#include "nros/rmw_ret.h"
#include "nros/rmw_vtable.h"
#include "nros_rmw_xrce.h"

#include <stdio.h>
#include <string.h>

static int failures = 0;

#define CHECK(cond, what)                                                                          \
    do {                                                                                           \
        if (!(cond)) {                                                                             \
            printf("  FAIL: %s\n", (what));                                                        \
            failures++;                                                                            \
        } else {                                                                                   \
            printf("  ok    %s\n", (what));                                                        \
        }                                                                                          \
    } while (0)

static const nros_rmw_vtable_t* g_vtable = NULL;
rmw_ret_t nros_rmw_cffi_register_named(const char* name, const nros_rmw_vtable_t* vtable) {
    (void)name;
    g_vtable = vtable;
    return NROS_RMW_RET_OK;
}

enum { READER_ID = 5 };

/* A CDR-framed sample whose last byte is `tag`. */
static void arrival(xrce_session_state_t* st, uint8_t tag) {
    uint8_t payload[8] = {0, 1, 0, 0, 0, 0, 0, tag};
    ucdrBuffer ub;
    ucdr_init_buffer(&ub, payload, sizeof(payload));
    uxrStreamId stream = {0};
    xrce_topic_callback(NULL, uxr_object_id(READER_ID, UXR_DATAREADER_ID), 0, stream, &ub,
                        sizeof(payload), st);
}

typedef struct {
    xrce_session_state_t* st;
    xrce_subscriber_slot* slot;
    int arrivals;      /* how many samples "the flush" delivers */
    int calls;         /* callback invocations */
    uint8_t seen_tag;  /* the borrowed sample's tag, read before the flush */
    bool stable;       /* the borrowed bytes equal before and after the flush */
    uint16_t count_in; /* ring count after the flush, inside the callback */
} cb_ctx_t;

/* The in-place callback: reads its sample, then "publishes" -- delivering
 * `arrivals` inbound samples, as `xrce_session_flush` does -- and reads its
 * sample again. */
static void publishing_callback(void* ctx, rmw_byte_span_t message) {
    cb_ctx_t* c = (cb_ctx_t*)ctx;
    c->calls++;
    uint8_t before[8];
    size_t n = message.len < sizeof(before) ? message.len : sizeof(before);
    memcpy(before, message.data, n);
    c->seen_tag = message.data[message.len - 1];
    for (int i = 0; i < c->arrivals; ++i) {
        arrival(c->st, (uint8_t)(100 + i));
    }
    c->stable = memcmp(before, message.data, n) == 0;
    c->count_in = c->slot->count;
}

int main(void) {
    printf("arrivals while a subscription callback runs in place\n");
    CHECK(nros_rmw_xrce_register() == NROS_RMW_RET_OK && g_vtable != NULL, "vtable registered");
    if (g_vtable == NULL || g_vtable->process_raw_in_place == NULL) {
        return 1;
    }
    xrce_session_state_t* st =
        (xrce_session_state_t*)nros_xrce_calloc(1, sizeof(xrce_session_state_t));
    xrce_subscriber_state* ss =
        (xrce_subscriber_state*)nros_xrce_calloc(1, sizeof(xrce_subscriber_state));
    if (st == NULL || ss == NULL) {
        return 1;
    }
    xrce_subscriber_slot* slot = &st->subscriber_slots[0];
    slot->active = true;
    slot->datareader_id = READER_ID;
    ss->session_state = st;
    ss->slot = slot;
    rmw_subscription_t sub;
    memset(&sub, 0, sizeof(sub));
    sub.backend_data = ss;

    const int depth = XRCE_SUBSCRIBER_RING_DEPTH;

    /* One sample queued; the callback's flush delivers DEPTH arrivals. */
    arrival(st, 7);
    CHECK(slot->count == 1, "one sample queued before the callback");
    cb_ctx_t c = {st, slot, depth, 0, 0, false, 0};
    bool processed = false;
    CHECK(g_vtable->process_raw_in_place(&sub, &c, publishing_callback, &processed) ==
                  NROS_RMW_RET_OK &&
              processed && c.calls == 1,
          "the callback ran once, in place");
    CHECK(c.seen_tag == 7, "it borrowed the queued sample");
    CHECK(c.stable, "the borrowed bytes did not change while arrivals landed");
    CHECK(c.count_in == depth,
          "arrivals during the callback filled the other DEPTH - 1 entries (the borrowed one "
          "still counted), and only the arrival that would overwrite it was dropped");
    CHECK(slot->count == depth - 1, "after the callback the DEPTH - 1 arrivals remain queued");

    /* They are taken in arrival order, the first of the flush first. */
    uint8_t buf[16];
    bool ordered = true;
    for (int i = 0; i < depth - 1; ++i) {
        rmw_mut_byte_span_t out = {buf, sizeof(buf), 0};
        bool taken = false;
        rmw_ret_t r = xrce_subscription_take(&sub, &out, &taken);
        if (r != NROS_RMW_RET_OK || !taken || out.len == 0 ||
            buf[out.len - 1] != (uint8_t)(100 + i)) {
            ordered = false;
        }
    }
    CHECK(ordered, "the kept arrivals are taken in order, oldest first");
    CHECK(slot->count == 0, "and the ring is empty after them");

    printf(failures == 0 ? "PASS\n" : "FAIL (%d)\n", failures);
    return failures == 0 ? 0 : 1;
}
