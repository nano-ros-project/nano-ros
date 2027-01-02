#include "dg_cpp_pkg/Sender.hpp"

#include <cstdio>

namespace dg_cpp_pkg {

Sender::Sender(::rclcpp::NodeHandle h) : ::rclcpp::NodeWithTimers<1>(h, "dg_cpp") {
    tx_ = datagram_sender("panel");
    if (!tx_.valid()) {
        std::printf("dg_cpp: no datagram sender `panel`\n");
    }
    create_wall_timer_in<Sender, &Sender::on_timer>(100);
}

void Sender::on_timer() {
    char payload[64];
    int len = std::snprintf(payload, sizeof(payload), "nros-datagram-cpp-%u", sent_);
    if (len > 0 && tx_.send(reinterpret_cast<const uint8_t*>(payload),
                            static_cast<std::size_t>(len)) == NROS_CPP_RET_OK) {
        ++sent_;
    }
}

} // namespace dg_cpp_pkg
