// The C++ datagram sender (<rclcpp/datagram.hpp>), run over real sockets: a node
// looks its declared sender up and the datagram is read back on a host socket.
// The table is installed as a generated entry installs it.
//
// `NROS_CPP_RET_FULL` is not here: a loopback socket cannot be made to report it
// on demand. nros-cpp's src/datagram.rs covers it over a stated platform.

extern "C" {
#include "stub_rmw_backend.h"
}

#include <nros/platform_net.h>
#include <rclc/datagram.h>
#include <rclcpp/rclcpp.hpp>

#include <netinet/in.h>
#include <sys/socket.h>
#include <sys/time.h>
#include <unistd.h>

#include <cstdint>
#include <cstdio>
#include <cstdlib>
#include <cstring>

extern "C" void nros_app_register_backends(void);
extern "C" void nros_app_register_backends(void) {
    (void)nros_stub_rmw_register();
}

static int s_failures = 0;

#define CHECK(cond, msg)                                                                           \
    do {                                                                                           \
        if (!(cond)) {                                                                             \
            std::fprintf(stderr, "FAIL: %s (%s:%d)\n", (msg), __FILE__, __LINE__);                 \
            s_failures++;                                                                          \
        }                                                                                          \
    } while (0)

static int open_receiver(uint16_t& port) {
    int fd = socket(AF_INET, SOCK_DGRAM, 0);
    sockaddr_in addr{};
    socklen_t len = sizeof addr;
    timeval wait{2, 0};
    addr.sin_family = AF_INET;
    addr.sin_addr.s_addr = htonl(INADDR_LOOPBACK);
    if (fd < 0 || bind(fd, reinterpret_cast<sockaddr*>(&addr), sizeof addr) != 0 ||
        getsockname(fd, reinterpret_cast<sockaddr*>(&addr), &len) != 0 ||
        setsockopt(fd, SOL_SOCKET, SO_RCVTIMEO, &wait, sizeof wait) != 0) {
        std::perror("datagram_sender_runtime: receiver");
        std::exit(1);
    }
    port = ntohs(addr.sin_port);
    return fd;
}

static rclcpp::Executor g_exec;

int main() {
    uint16_t port = 0;
    const int receiver = open_receiver(port);
    // "unreachable" goes to UDP port 0, which the host refuses at send time.
    static rclc_datagram_sender_row_t rows[2] = {
        {"gateway", "panel", 8, {127, 0, 0, 1}, 0},
        {"gateway", "unreachable", 8, {127, 0, 0, 1}, 0},
    };
    rows[0].port = port;
    // The platform's UDP functions, as a generated entry fills them.
    static const rclc_datagram_udp_ops_t ops = {
        nros_platform_udp_create_endpoint, nros_platform_udp_free_endpoint, nros_platform_udp_open,
        nros_platform_udp_close, nros_platform_udp_try_send,
    };
    CHECK(rclc_datagram_senders_install_with(rows, 2, &ops) == RCL_RET_OK,
          "the sender table installs");

    CHECK(rclcpp::Executor::create_with_rmw(g_exec, NROS_STUB_RMW_NAME, nullptr, 48, "datagram_cpp")
              .ok(),
          "the executor opens on the stub backend");
    rclcpp::Node node;
    CHECK(g_exec.create_node(node, "gateway").ok(), "node");

    const uint8_t* hello = reinterpret_cast<const uint8_t*>("hello");
    rclcpp::DatagramSender none;
    CHECK(!none.valid() && none.send(hello, 5) == NROS_CPP_RET_ERROR,
          "a default sender sends nothing");
    CHECK(!node.datagram_sender("nothing").valid(), "an undeclared name");
    CHECK(!node.datagram_sender(nullptr).valid(), "no name");

    rclcpp::DatagramSender tx = node.datagram_sender("panel");
    CHECK(tx.valid(), "the declared sender");
    CHECK(tx.send(hello, 5) == NROS_CPP_RET_OK, "sent");
    uint8_t got[16];
    CHECK(recv(receiver, got, sizeof got, 0) == 5 && std::memcmp(got, "hello", 5) == 0,
          "the datagram arrived whole");
    CHECK(tx.send(reinterpret_cast<const uint8_t*>("123456789"), 9) ==
              NROS_CPP_RET_INVALID_ARGUMENT,
          "over max_payload");
    rclcpp::DatagramSender bad = node.datagram_sender("unreachable");
    CHECK(bad.valid() && bad.send(hello, 5) == NROS_CPP_RET_ERROR, "a send the host refuses");

    close(receiver);
    if (s_failures != 0) {
        std::fprintf(stderr, "datagram_sender_runtime: %d failure(s)\n", s_failures);
        return 1;
    }
    std::printf("datagram_sender_runtime: OK\n");
    return 0;
}
