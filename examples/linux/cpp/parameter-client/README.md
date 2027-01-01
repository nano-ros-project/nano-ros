# `parameter-client` — linux / cpp

Standalone copy-out example: copy this directory anywhere, nothing above it
is required ([example directory layout](https://github.com/nano-ros-project/nano-ros/blob/main/docs/design/0026-example-directory-layout.md)).

`rclcpp::SyncParametersClient` reads and sets ANOTHER node's parameters, as
`ros2 param` does: it lists them, gets `rate` and `stepped`, describes
`stepped`, sets `rate` to 20, sets `stepped` to a value off its step (which
the node refuses, with its reason), and reads `rate` back.

## Build

A one-package workspace: `src/cpp_parameter_client` holds the program, and
`src/cpp_parameter_client_bringup` holds the `system.toml` that says what to
build. `features = ["parameter_client"]` there turns the client on.

```bash
cp -r examples/linux/cpp/parameter-client ~/my-parameter-client && cd ~/my-parameter-client
source /path/to/nano-ros/activate.sh     # puts that checkout's nros on PATH
nros build cpp_parameter_client_bringup:linux
```

## Run

Needs a zenoh router (`ros2 run rmw_zenoh_cpp rmw_zenohd`) and a node
declaring two integer parameters, `rate` and `stepped` (with an integer range
whose step is above 1); `src/cpp_parameter_client/src/main.cpp` shows a
short rclpy one. Then:

```bash
NROS_PARAM_TARGET=/alpha nros run linux
```

`NROS_PARAM_TARGET` names the node (default `/alpha`).

## Config

Board, RMW, domain and capability axes: `src/cpp_parameter_client_bringup/system.toml`
(`[image.*]` + `[system]`). The same program has a FreeRTOS image there,
`mps2-an385-freertos` (QEMU), which asks `/alpha` through the router its
`locator` names.

Copy-out contract + the full example matrix: [`examples/README.md`](https://github.com/nano-ros-project/nano-ros/blob/main/examples/README.md).
