# RTOS scheduler comparison

<!-- type: reference · level: 3 -->

This page compares the four RTOS schedulers nano-ros runs on, limited to the
parts nano-ros uses. Read it before you write `[tasks.<name>.<rtos>]` values
for a board: the same intent needs different numbers, and sometimes a
different mechanism, on each kernel. Each row names the file its value comes
from, so you can check it against your own kernel configuration. A board on
real hardware can set these differently from the in-tree QEMU boards.

| | FreeRTOS | Zephyr | NuttX | ThreadX |
|---|---|---|---|---|
| **Priority range** | 0–7 (`configMAX_PRIORITIES` 8) | −16…−1 cooperative, 0–14 preemptive (`NUM_COOP_PRIORITIES` 16, `NUM_PREEMPT_PRIORITIES` 15) | 1–255 (`SCHED_PRIORITY_MIN`…`MAX`), default 100 | 0–31 (`TX_MAX_PRIORITIES` 32) |
| **More urgent is** | bigger | smaller | bigger | smaller |
| **Preemption** | always (`configUSE_PREEMPTION` 1) | preemptive at ≥ 0; a negative priority is cooperative | always; sched tasks run `SCHED_FIFO` | always; a **preemption threshold** narrows who may preempt |
| **Time slicing of equal priorities** | on by default; off in a multi-task image | off for sched tasks (`TIMESLICE_SIZE` 0) | none (`SCHED_FIFO`, not `SCHED_RR`) | off (`TX_NO_TIME_SLICE`) unless `time_slice` is set |
| **Mutex priority inheritance** | yes (FreeRTOS mutexes) | yes (`k_mutex`) | yes (`PTHREAD_PRIO_INHERIT` + `CONFIG_PRIORITY_INHERITANCE`) | yes (`TX_INHERIT`) |
| **Tick** | 1 ms (`configTICK_RATE_HZ` 1000) | 1 ms (`SYS_CLOCK_TICKS_PER_SEC` 1000) | 1 ms (`USEC_PER_TICK` 1000) | 10 ms (`TX_TIMER_TICKS_PER_SECOND` 100) |
| **Multicore** | one core per image in tree | SMP; pin with `k_thread_cpu_pin` | SMP (`arm-smp`: 2 CPUs); pin with `pthread_setaffinity_np` | SMP when built with `TX_THREAD_SMP`; pin by core exclusion |
| **Kernel extras nano-ros uses** | — | EDF among equal priorities (`deadline`) | sporadic server (`budget`, `period`) | `preempt_threshold`, `time_slice` |
| **Transport band** | 4 (read task, network poll) | k_thread 4 (zenoh read task) | 100 (inherited, not chosen) | 14 (read, lease and flush) |
| **Sched-task pool** | 1–3 (app default 3) | 5–14 | 1–99 | 15–30 |

## Where the values come from

- **FreeRTOS.** The kernel configuration is shared by every in-tree FreeRTOS
  board, including the S32Z270:
  [`nros_freertos_family_config.h`](https://github.com/nano-ros-project/nano-ros/blob/main/packages/boards/nros-board-freertos/config/nros_freertos_family_config.h).
  The priority plan is in
  [`nros-platform-freertos/nros-platform.toml`](https://github.com/nano-ros-project/nano-ros/blob/main/packages/platform/nros-platform-freertos/nros-platform.toml).
  No in-tree board sets `configNUMBER_OF_CORES`, so each image schedules one
  core; the S32Z270 runs on one Cortex-R52 of RTU0
  ([`nros-board.toml`](https://github.com/nano-ros-project/nano-ros/blob/main/packages/boards/nros-board-s32z270-freertos/nros-board.toml)).
  A `core` pin takes effect only when the kernel has `configUSE_CORE_AFFINITY`.
  Otherwise the build says so and drops it
  ([`freertos_run_sched_tasks.c`](https://github.com/nano-ros-project/nano-ros/blob/main/packages/boards/nros-board-freertos/c/freertos_run_sched_tasks.c)).
- **Zephyr.** The band is not fixed. It depends on each image's Kconfig, so
  the build works it out from the image's `.config`. The numbers in the table
  are for the default 15 preemptive priorities
  ([`priority_plan.rs`](https://github.com/nano-ros-project/nano-ros/blob/main/packages/core/nros-orchestration-ir/src/priority_plan.rs)).
  The zenoh read task is a `SCHED_RR` pthread at
  `CONFIG_NROS_ZENOH_READ_PRIORITY`, which defaults to 200 out of 255
  ([`zephyr/Kconfig`](https://github.com/nano-ros-project/nano-ros/blob/main/zephyr/Kconfig)).
  Without `CONFIG_POSIX_PRIORITY_SCHEDULING` and `CONFIG_PREEMPT_ENABLED`, the
  transport never gets that priority and takes its creator's priority instead.
  A sched task's priority goes to `k_thread_create` unchanged, so a negative
  value makes it cooperative. Pinning needs `CONFIG_SCHED_CPU_MASK`. EDF needs
  `CONFIG_SCHED_DEADLINE`, and Zephyr applies deadlines only among threads of
  equal static priority
  ([`zephyr_run_sched_tasks.c`](https://github.com/nano-ros-project/nano-ros/blob/main/packages/boards/nros-board-zephyr/c/zephyr_run_sched_tasks.c)).
- **NuttX.** The range and default come from the kernel's `sys/types.h`, as
  recorded in
  [`nros-board-nuttx-qemu/nros-board.toml`](https://github.com/nano-ros-project/nano-ros/blob/main/packages/boards/nros-board-nuttx-qemu/nros-board.toml).
  The zenoh threads inherit priority 100 from the boot task, so the band is
  where two defaults met rather than a decision. The kernel work queues sit at
  100 and at 192 or 224, and the build keeps sched tasks below all of them.
  Sched tasks run `SCHED_FIFO`, or `SCHED_SPORADIC` when the kernel has it
  ([`nuttx_run_sched_tasks.c`](https://github.com/nano-ros-project/nano-ros/blob/main/packages/boards/nros-board-nuttx-qemu/c/nuttx_run_sched_tasks.c)).
  Every platform mutex is created priority-inheriting
  ([`nros-platform-posix/src/platform.c`](https://github.com/nano-ros-project/nano-ros/blob/main/packages/platform/nros-platform-posix/src/platform.c)).
  The `arm-smp` and `riscv` configurations enable
  `CONFIG_PRIORITY_INHERITANCE`, and `arm` gets it from the upstream
  `qemu-armv7a:nsh` configuration it includes. That upstream configuration is
  also where the 1 ms tick comes from.
- **ThreadX.** The range, band and pool are in
  [`nros-board-threadx-linux/nros-board.toml`](https://github.com/nano-ros-project/nano-ros/blob/main/packages/boards/nros-board-threadx-linux/nros-board.toml),
  and the tick is in each board's `config/tx_user.h`. The kernel's timer thread
  runs at 0, NetX Duo's IP and BSD threads at 1 and 2, and the host-socket
  receive notifier on `threadx-linux` at 31. So the pool stops at 30.
  `preempt_threshold` and `time_slice` are applied through
  `tx_thread_preemption_change` and `tx_thread_time_slice_change`. A time slice
  is rounded up to whole 10 ms ticks
  ([`threadx_hooks.c`](https://github.com/nano-ros-project/nano-ros/blob/main/packages/boards/nros-board-common/c/threadx_hooks.c)).
  Every mutex is created with `TX_INHERIT`
  ([`nros-platform-threadx/src/platform.c`](https://github.com/nano-ros-project/nano-ros/blob/main/packages/platform/nros-platform-threadx/src/platform.c)).

## Why the transport sits above the sched tasks

The transport band holds the tasks that move bytes: the zenoh read task, which
also runs the lease and keep-alive, the network poll task, and the TX flush
task where one exists. Every sched task depends on them. On FreeRTOS they run
at raw priority 4 and the application at 3. These are the same units that
`[tasks.<name>.freertos] priority` is written in
([`freertos_config.rs`](https://github.com/nano-ros-project/nano-ros/blob/main/packages/tooling/nros-board-facts/src/freertos_config.rs)),
so the two can be compared directly.

With the ordering reversed, the read task starves under inbound load. Frames
are dropped, every publisher waits on lwIP retransmission, and the whole image
freezes for 1–3 s at a time. An evaluation image that ran its sched tasks
above the band measured exactly that
([`entry.rs`](https://github.com/nano-ros-project/nano-ros/blob/main/packages/boards/nros-board-freertos/src/entry.rs)).
The ordering used instead has a cost: transport work can preempt a sched task.
nano-ros bounds that cost instead of removing it.
A board states a measured per-frame receive cost in `[board.rx]`: 940 µs per
frame plus an 11 ms floor on the MPS2-AN385 QEMU board. The build then refuses
a subscriber arrival rate the sched tasks' slack cannot absorb.

The build assigns sched-task priorities from the pool and refuses a priority
inside the band. At boot, the FreeRTOS entry checks every sched task against
the band it actually created, and a safety image refuses to boot if one meets
it ([`entry.rs`](https://github.com/nano-ros-project/nano-ros/blob/main/packages/boards/nros-board-freertos/src/entry.rs)).
A sched task that must outrank the transport says so with
`above = "transport"`.

Watch the direction on ThreadX and Zephyr. "Below the transport" means
numerically smaller on FreeRTOS and NuttX (≤ 3, ≤ 99) but numerically larger
on ThreadX and Zephyr (≥ 15, ≥ 5).

## RTOS manuals

- FreeRTOS: [kernel documentation](https://www.freertos.org/Documentation),
  the `FreeRTOSConfig.h` customization and mutex pages.
- Zephyr: [scheduling](https://docs.zephyrproject.org/latest/kernel/services/scheduling/index.html),
  covering cooperative and preemptive threads, time slicing, deadline
  scheduling and CPU masks.
- NuttX: [documentation](https://nuttx.apache.org/docs/latest/), the
  scheduling and POSIX thread sections.
- ThreadX: [Eclipse ThreadX documentation](https://github.com/eclipse-threadx/rtos-docs),
  chapter 3 on preemption threshold and time slicing.

## See also

- [Pick a scheduling model](../../guide/realtime/pick-a-scheduling-model.md):
  the steps that write these values in `system.toml`.
- [Scheduling wiring matrix](sched-matrix.md): which
  capabilities each platform delivers, generated from the code.
- [The execution model](../../background/execution-model.md#the-rtos-underneath):
  fixed-priority preemption, rate-monotonic assignment and EDF in general.

## Design background

- [RFC-0002: RT execution model](https://github.com/nano-ros-project/nano-ros/blob/main/docs/design/0002-rt-execution-model.md)
- [RFC-0016: RTOS scheduling features](https://github.com/nano-ros-project/nano-ros/blob/main/docs/design/0016-rtos-scheduling-features.md)
- [RFC-0053: ThreadX multi-tier execution](https://github.com/nano-ros-project/nano-ros/blob/main/docs/design/0053-threadx-multi-tier-execution.md)
- [RFC-0079: priority is allocated, not authored](https://github.com/nano-ros-project/nano-ros/blob/main/docs/design/0079-priority-is-allocated-not-authored.md)
- [RFC-0161: scheduling capabilities](https://github.com/nano-ros-project/nano-ros/blob/main/docs/design/0161-scheduling-capabilities.md)
- [Platform and RMW implementation notes](https://github.com/nano-ros-project/nano-ros/blob/main/book-internals/src/platform/implementation-notes.md)
