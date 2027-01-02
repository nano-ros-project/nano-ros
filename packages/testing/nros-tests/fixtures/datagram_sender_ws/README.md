# datagram_sender_ws

One workspace per language. Each declares one datagram sender, `panel`, to
`127.0.0.1`, and one node that sends `nros-datagram-<lang>-<n>` through it every
100 ms on the FreeRTOS POSIX simulator. `tests/freertos_posix.rs` receives the
datagrams on a host socket.

A destination is baked into the image, so each `system.toml` states the port of
its matrix cell (`alloc::port_of(FreertosPosix, <lang>, DatagramSender)`), and
the test refuses a fixture that states another.
