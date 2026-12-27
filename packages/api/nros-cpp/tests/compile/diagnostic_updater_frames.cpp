// GitHub #7986 -- no diagnostic_updater function holds a whole
// `DiagnosticStatus` (and so never a `DiagnosticArray`) on its stack.
//
// A `DiagnosticArray` is `status` capacity x `values` capacity key/values
// inline. At the code generator's defaults that is 2,214,096 bytes, and
// `Updater::publish_now()` held one as a local, so a downstream image that
// left the capacities at their defaults ran a 2.2 MB frame on its timer task
// and overwrote a neighbouring task's stack. The size comes from the
// application's capacities, so no image in this tree shows it; the rule that
// holds for every capacity is the one checked here: no frame of these
// functions is as large as one status.
//
// Built `-c -fstack-usage -fno-inline` by `just check cpp-runtime`, which
// reads the `.su` beside the object and compares each function's frame with
// the `sizeof` this file prints when it is built and run. Negative control,
// measured: the old `publish_now()` (a local array and a by-value cast of the
// wrapper) fails it, and so does the old `DiagnosticStatusWrapper::clear()`.

#include <diagnostic_updater/diagnostic_updater.hpp>

#include <cstdio>

// Callers of each function the check reads; `-fno-inline` keeps every callee
// out of line, so each has its own `.su` line.
void nros_frames_updater(diagnostic_updater::Updater& updater) {
    updater.force_update();
    updater.broadcast(1, "frames");
}

void nros_frames_clear(diagnostic_updater::DiagnosticStatusWrapper& stat) { stat.clear(); }

void nros_frames_composite(diagnostic_updater::DiagnosticStatusWrapper& stat) {
    diagnostic_updater::CompositeDiagnosticTask task("composite");
    task.run(stat);
}

#ifdef NROS_FRAMES_PRINT_SIZE
// Linked with the runtime library, which calls the image's backend hook; this
// program opens no session.
extern "C" void nros_app_register_backends(void);
extern "C" void nros_app_register_backends(void) {}

int main() {
    std::printf("%zu\n", sizeof(::diagnostic_msgs::msg::DiagnosticStatus));
    return 0;
}
#endif
