// nros-cpp: declared UDP datagram senders
// Freestanding C++14: no exceptions, no STL.

/**
 * @file datagram.hpp
 * @brief `rclcpp::DatagramSender`, a node's handle on a declared, send-only,
 *        non-blocking UDP output.
 *
 * rclcpp has no such API; this is a nano-ros extension. The image declares each
 * sender in `system.toml` with `[[datagram_sender]]`, and the generated entry
 * opens its socket before the first spin. `Node::datagram_sender(name)` finds
 * one of the node's own. The handle owns nothing (the socket belongs to the
 * image), so it copies freely and has nothing to close.
 */

#ifndef NROS_RCLCPP_DATAGRAM_HPP
#define NROS_RCLCPP_DATAGRAM_HPP

#include <cstddef>
#include <cstdint>

#include "rclcpp/detail/nros_cpp_ffi.h"
#include "rclcpp/result.hpp" // NROS_NODISCARD

namespace rclcpp {

class Node;

/// A declared datagram sender. A default-constructed one is no sender.
class DatagramSender {
  public:
    constexpr DatagramSender() noexcept : index_(-1) {}

    /// True when the node declares the sender this was looked up by.
    bool valid() const noexcept { return index_ >= 0; }

    /// Send `len` bytes at `buf` as one datagram, without blocking and without
    /// retrying.
    ///
    /// `NROS_CPP_RET_OK`; `NROS_CPP_RET_FULL` when the send would block (the
    /// datagram is dropped and counted); `NROS_CPP_RET_INVALID_ARGUMENT` when
    /// `len` is over the sender's `max_payload`, or `buf` is null with a
    /// non-zero `len`; `NROS_CPP_RET_ERROR` on any other failure, an invalid
    /// sender included.
    NROS_NODISCARD nros_cpp_ret_t send(const uint8_t* buf, std::size_t len) const noexcept {
        return nros_cpp_datagram_send(index_, buf, len);
    }

  private:
    friend class Node;
    explicit DatagramSender(int32_t index) noexcept : index_(index) {}

    int32_t index_;
};

} // namespace rclcpp

#endif // NROS_RCLCPP_DATAGRAM_HPP
