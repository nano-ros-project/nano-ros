/**
 * @file datagram.h
 * @brief Declared UDP datagram senders: send-only and non-blocking.
 *
 * A nano-ros extension; rclc has no counterpart. The image declares each sender
 * in `system.toml` with `[[datagram_sender]]`, and the generated entry opens
 * its socket before the first spin. A node finds one of its own by name with
 * rclc_datagram_sender_init() and sends one datagram per rclc_datagram_send().
 * Neither call opens a socket, and a send never blocks or retries.
 */

#ifndef NROS_DATAGRAM_H
#define NROS_DATAGRAM_H

/* Type and function definitions live in <rclc/detail/nros_generated.h>. */
#include "rclc/types.h"

#endif /* NROS_DATAGRAM_H */
