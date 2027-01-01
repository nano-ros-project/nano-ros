/*
 * UDP send on the host's sockets, for the FreeRTOS POSIX board (RFC-0162 D4).
 *
 * This board has no lwIP, so the FreeRTOS platform port's `net.c` is not
 * compiled. The process's network is the host kernel's, so the send functions
 * are the POSIX port's own, compiled here from its source: create/free
 * endpoint, open, close, send and try_send. The rest of the UDP surface is
 * not offered and answers -1.
 *
 * The POSIX source comes first: it states its feature-test macros before any
 * system header.
 */

#define NROS_POSIX_NET_UDP_SEND_ONLY 1
#include "../../../platform/nros-platform-posix/src/net.c"

/* ---- Not offered: a stub per function, so that a consumer of the UDP surface
 * links and is refused at run time. ---- */

int8_t nros_platform_udp_listen(void* sock, const void* endpoint, uint32_t timeout_ms) {
    (void)sock;
    (void)endpoint;
    (void)timeout_ms;
    return -1;
}

size_t nros_platform_udp_read(const void* sock, uint8_t* buf, size_t len) {
    (void)sock;
    (void)buf;
    (void)len;
    return NROS_PLATFORM_NET_SOCKET_ERROR;
}

size_t nros_platform_udp_read_exact(const void* sock, uint8_t* buf, size_t len) {
    (void)sock;
    (void)buf;
    (void)len;
    return NROS_PLATFORM_NET_SOCKET_ERROR;
}

void nros_platform_udp_set_recv_timeout(const void* sock, uint32_t timeout_ms) {
    (void)sock;
    (void)timeout_ms;
}

int32_t nros_platform_udp_readiness_handle(const void* sock) {
    (void)sock;
    return -1;
}

int8_t nros_platform_udp_set_rx_notify(const void* sock, void (*notify)(void* ctx), void* ctx) {
    (void)sock;
    (void)notify;
    (void)ctx;
    return -1;
}

int8_t nros_platform_udp_mcast_open(void* sock, const void* endpoint, void* lep,
                                    uint32_t timeout_ms, const uint8_t* iface) {
    (void)sock;
    (void)endpoint;
    (void)lep;
    (void)timeout_ms;
    (void)iface;
    return -1;
}

int8_t nros_platform_udp_mcast_listen(void* sock, const void* endpoint, uint32_t timeout_ms,
                                      const uint8_t* iface, const uint8_t* join) {
    (void)sock;
    (void)endpoint;
    (void)timeout_ms;
    (void)iface;
    (void)join;
    return -1;
}

void nros_platform_udp_mcast_close(void* sockrecv, void* socksend, const void* rep,
                                   const void* lep) {
    (void)sockrecv;
    (void)socksend;
    (void)rep;
    (void)lep;
}

size_t nros_platform_udp_mcast_read(const void* sock, uint8_t* buf, size_t len, const void* lep,
                                    void* addr) {
    (void)sock;
    (void)buf;
    (void)len;
    (void)lep;
    (void)addr;
    return NROS_PLATFORM_NET_SOCKET_ERROR;
}

size_t nros_platform_udp_mcast_read_exact(const void* sock, uint8_t* buf, size_t len,
                                          const void* lep, void* addr) {
    (void)sock;
    (void)buf;
    (void)len;
    (void)lep;
    (void)addr;
    return NROS_PLATFORM_NET_SOCKET_ERROR;
}

size_t nros_platform_udp_mcast_send(const void* sock, const uint8_t* buf, size_t len,
                                    const void* endpoint) {
    (void)sock;
    (void)buf;
    (void)len;
    (void)endpoint;
    return NROS_PLATFORM_NET_SOCKET_ERROR;
}
