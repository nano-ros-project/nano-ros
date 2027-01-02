/*
 * The C datagram sender (<rclc/datagram.h>), run over real sockets: the table a
 * generated entry would install, a node that looks its sender up, and the
 * datagram read back on a host socket.
 *
 * `RCLC_RET_FULL` is not here: a loopback socket cannot be made to report it on
 * demand. nros-c's tests/datagram_sender.rs covers it over a stated platform.
 *
 * Same stub backend and archive as the other run probes: no router.
 */

#include "stub_rmw_backend.h"

#include <nros/platform_net.h>
#include <rclc/datagram.h>
#include <rclc/rclc.h>

#include <netinet/in.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/socket.h>
#include <sys/time.h>
#include <unistd.h>

/* The registration hook every C image owes `rclc_support_init`. */
void nros_app_register_backends(void);
void nros_app_register_backends(void) {
    (void)nros_stub_rmw_register();
}

static int s_failures = 0;

#define CHECK(cond, msg)                                                                           \
    do {                                                                                           \
        if (!(cond)) {                                                                             \
            fprintf(stderr, "FAIL: %s (%s:%d)\n", (msg), __FILE__, __LINE__);                      \
            s_failures++;                                                                          \
        }                                                                                          \
    } while (0)

#define CHECK_RET(expr, expected, msg)                                                             \
    do {                                                                                           \
        rcl_ret_t _r = (expr);                                                                     \
        if (_r != (expected)) {                                                                    \
            fprintf(stderr, "FAIL: %s -- got %d, expected %d (%s:%d)\n", (msg), (int)_r,           \
                    (int)(expected), __FILE__, __LINE__);                                          \
            s_failures++;                                                                          \
        }                                                                                          \
    } while (0)

/* A UDP socket on a loopback port of the kernel's choosing. */
static int open_receiver(uint16_t* port) {
    int fd = socket(AF_INET, SOCK_DGRAM, 0);
    struct sockaddr_in addr;
    socklen_t len = sizeof addr;
    struct timeval wait = {2, 0};
    memset(&addr, 0, sizeof addr);
    addr.sin_family = AF_INET;
    addr.sin_addr.s_addr = htonl(INADDR_LOOPBACK);
    if (fd < 0 || bind(fd, (struct sockaddr*)&addr, sizeof addr) != 0 ||
        getsockname(fd, (struct sockaddr*)&addr, &len) != 0 ||
        setsockopt(fd, SOL_SOCKET, SO_RCVTIMEO, &wait, sizeof wait) != 0) {
        perror("datagram_sender: receiver");
        exit(1);
    }
    *port = ntohs(addr.sin_port);
    return fd;
}

int main(void) {
    setenv("NROS_RMW", NROS_STUB_RMW_NAME, 1);

    uint16_t port = 0;
    const int receiver = open_receiver(&port);
    /* "unreachable" goes to UDP port 0, which the host refuses at send time. */
    static rclc_datagram_sender_row_t rows[2] = {
        {"gateway", "panel", 8, {127, 0, 0, 1}, 0},
        {"gateway", "unreachable", 8, {127, 0, 0, 1}, 0},
    };
    rows[0].port = port;
    /* The platform's UDP functions, as a generated entry fills them. */
    static const rclc_datagram_udp_ops_t ops = {
        nros_platform_udp_create_endpoint, nros_platform_udp_free_endpoint, nros_platform_udp_open,
        nros_platform_udp_close, nros_platform_udp_try_send,
    };
    CHECK_RET(rclc_datagram_senders_install_with(rows, 2, NULL), RCL_RET_ERROR,
              "no UDP functions, no table");
    CHECK_RET(rclc_datagram_senders_install_with(rows, 2, &ops), RCL_RET_OK,
              "the sender table installs");

    struct rclc_support_t support = rclc_support_get_zero_initialized();
    CHECK_RET(rclc_support_init_rmw(&support, "stub://none", 47, "datagram_c", NROS_STUB_RMW_NAME),
              RCL_RET_OK, "support opened on the stub backend");
    struct rcl_node_t node = rcl_get_zero_initialized_node();
    CHECK_RET(rclc_node_init_default(&node, "gateway", "", &support), RCL_RET_OK, "node");

    rclc_datagram_sender_t tx = {0};
    CHECK_RET(rclc_datagram_send(&tx, (const uint8_t*)"x", 1), RCL_RET_ERROR,
              "a sender that was never initialised sends nothing");
    CHECK_RET(rclc_datagram_sender_init(&tx, &node, "nothing"), RCL_RET_ERROR,
              "an undeclared name");
    CHECK_RET(rclc_datagram_sender_init(&tx, &node, NULL), RCL_RET_INVALID_ARGUMENT, "no name");
    CHECK_RET(rclc_datagram_sender_init(&tx, &node, "panel"), RCL_RET_OK, "the declared sender");

    CHECK_RET(rclc_datagram_send(&tx, (const uint8_t*)"hello", 5), RCL_RET_OK, "sent");
    uint8_t got[16];
    CHECK(recv(receiver, got, sizeof got, 0) == 5 && memcmp(got, "hello", 5) == 0,
          "the datagram arrived whole");
    CHECK_RET(rclc_datagram_send(&tx, (const uint8_t*)"123456789", 9), RCL_RET_INVALID_ARGUMENT,
              "over max_payload");

    rclc_datagram_sender_t bad = {0};
    CHECK_RET(rclc_datagram_sender_init(&bad, &node, "unreachable"), RCL_RET_OK, "declared");
    CHECK_RET(rclc_datagram_send(&bad, (const uint8_t*)"x", 1), RCL_RET_ERROR,
              "a send the host refuses");

    close(receiver);
    if (s_failures != 0) {
        fprintf(stderr, "datagram_sender: %d failure(s)\n", s_failures);
        return 1;
    }
    printf("datagram_sender: OK\n");
    return 0;
}
