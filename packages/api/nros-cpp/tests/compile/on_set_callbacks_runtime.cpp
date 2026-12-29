// GitHub #7783 -- the set-parameter callbacks (RFC-0160 D3), RUN against the
// `param-services` archive on the stub backend:
//
// * a callback over `const auto&` takes the span; one over
//   `const std::vector<rclcpp::Parameter>&` gets the container reserved at
//   registration;
// * a plain set is one call with one parameter; an atomic set is ONE call
//   with the whole batch, and a refusal applies none of it;
// * an atomic batch over NROS_CPP_PARAMS_CALLBACK_BATCH is refused whole,
//   before any callback, and a stock-ROS caller's reply names the knob;
// * a callback's `reason` reaches the `~/set_parameters` reply, cut to
//   NROS_CPP_PARAMS_REASON_BYTES and ending in "...";
// * after registration, dispatch allocates NOTHING: malloc, calloc, realloc
//   and operator new are counted across every set below;
// * a full registry hands back an empty handle; the last handle copy going
//   unregisters.

#define NROS_CPP_STD 1
#define NROS_SYSTEM_PARAM_SERVICES 1

#include "rclcpp/rclcpp.hpp"
#include "rclcpp/fixed_string.hpp"

extern "C" {
#include "stub_rmw_backend.h"
}

#include <cstdio>
#include <cstring>
#include <new>
#include <string>
#include <vector>

// ---- the allocation counter --------------------------------------------------
// glibc's own entry points stay reachable as `__libc_*`, so these wrap them:
// every heap allocation in the process, Rust's included, passes through here.
extern "C" void* __libc_malloc(size_t);
extern "C" void* __libc_calloc(size_t, size_t);
extern "C" void* __libc_realloc(void*, size_t);
extern "C" void __libc_free(void*);

static volatile long g_allocs = 0;

extern "C" void* malloc(size_t n) {
    ++g_allocs;
    return __libc_malloc(n);
}
extern "C" void* calloc(size_t n, size_t s) {
    ++g_allocs;
    return __libc_calloc(n, s);
}
extern "C" void* realloc(void* p, size_t n) {
    ++g_allocs;
    return __libc_realloc(p, n);
}
extern "C" void free(void* p) {
    __libc_free(p);
}
void* operator new(size_t n) {
    ++g_allocs;
    return __libc_malloc(n);
}
void* operator new[](size_t n) {
    ++g_allocs;
    return __libc_malloc(n);
}
void operator delete(void* p) noexcept {
    __libc_free(p);
}
void operator delete[](void* p) noexcept {
    __libc_free(p);
}
void operator delete(void* p, size_t) noexcept {
    __libc_free(p);
}
void operator delete[](void* p, size_t) noexcept {
    __libc_free(p);
}

extern "C" void nros_app_register_backends(void);
extern "C" void nros_app_register_backends(void) {
    nros_stub_rmw_set_accept_entities(true);
    nros_stub_rmw_set_entity_wake_supported(false);
    (void)nros_stub_rmw_register();
}

namespace rcl_interfaces {
namespace msg {
struct SetParametersResult {
    bool successful = {};
    rclcpp::FixedString<256> reason = {};
};
} // namespace msg
} // namespace rcl_interfaces

namespace {

int g_failures = 0;

void check(bool cond, const char* what) {
    if (!cond) {
        ++g_failures;
        std::fprintf(stderr, "FAIL: %s\n", what);
    }
}

/// A little-endian CDR writer, enough for a request of integer parameters.
struct Writer {
    uint8_t buf[512] = {0x00, 0x01, 0x00, 0x00};
    size_t pos = 4;
    void align(size_t n) {
        while ((pos - 4) % n != 0)
            buf[pos++] = 0;
    }
    void u8(uint8_t v) { buf[pos++] = v; }
    void u32(uint32_t v) {
        align(4);
        for (int i = 0; i < 4; ++i)
            buf[pos++] = uint8_t(v >> (8 * i));
    }
    void u64(uint64_t v) {
        align(8);
        for (int i = 0; i < 8; ++i)
            buf[pos++] = uint8_t(v >> (8 * i));
    }
    void str(const char* s) {
        const uint32_t n = uint32_t(std::strlen(s) + 1);
        u32(n);
        std::memcpy(buf + pos, s, n);
        pos += n;
    }
    void int_param(const char* name, int64_t v) {
        str(name);
        u8(rclcpp::PARAMETER_INTEGER);
        u8(0);            // bool_value
        u64(uint64_t(v)); // integer_value
        u64(0);           // double_value
        str("");          // string_value
        for (int i = 0; i < 5; ++i)
            u32(0); // the five array values
    }
};

uint32_t le32(const uint8_t* p) {
    return uint32_t(p[0]) | uint32_t(p[1]) << 8 | uint32_t(p[2]) << 16 | uint32_t(p[3]) << 24;
}

/// One `SetParametersResult` at `off` (the encapsulation header excluded from
/// alignment): `successful`, then the reason.
bool read_result(const uint8_t* p, size_t len, size_t off, bool* ok, std::string* reason) {
    if (off + 1 > len) return false;
    *ok = p[off] != 0;
    size_t at = off + 1;
    while ((at - 4) % 4 != 0)
        ++at;
    if (at + 4 > len) return false;
    const uint32_t n = le32(p + at);
    at += 4;
    if (n == 0 || at + n > len) return false;
    reason->assign(reinterpret_cast<const char*>(p + at), n - 1);
    return true;
}

/// Stage `w` on `service` and spin until its reply; `atomic` replies hold one
/// result, a plain set's a sequence whose first result is read.
bool remote(rclcpp::Executor& exec, const char* service, int64_t seq, const Writer& w, bool atomic,
            bool* ok, std::string* reason) {
    if (!nros_stub_rmw_stage_request(service, seq, w.buf, w.pos)) return false;
    for (int i = 0; i < 50; ++i) {
        (void)exec.spin_once(1);
        int64_t got_seq = -1;
        size_t got_len = 0;
        const uint8_t* got = nros_stub_rmw_last_response(service, &got_seq, &got_len);
        if (got != nullptr && got_seq == seq) {
            if (atomic) return read_result(got, got_len, 4, ok, reason);
            if (got_len < 8 || le32(got + 4) < 1) return false;
            return read_result(got, got_len, 8, ok, reason);
        }
    }
    return false;
}

/// The span callback: counts its calls and the parameters each saw; refuses a
/// negative `gain` with a reason, and a `long` value with a long reason.
struct SpanWatcher {
    int calls = 0;
    size_t last_size = 0;
    long long long_reason_value = -1;
    rcl_interfaces::msg::SetParametersResult on_set(const rclcpp::ParameterSpan& params) {
        ++calls;
        last_size = params.size();
        rcl_interfaces::msg::SetParametersResult r;
        r.successful = true;
        for (const auto& p : params) {
            if (p.get_name() == "gain" && p.as_int() < 0) {
                r.successful = false;
                r.reason = "gain must not be negative";
            }
            if (p.get_name() == "gain" && p.as_int() == long_reason_value) {
                r.successful = false;
                char text[201];
                std::memset(text, 'x', 200);
                text[200] = '\0';
                r.reason = text;
            }
        }
        return r;
    }
};

} // namespace

int main() {
    rclcpp::Executor exec;
    check(rclcpp::Executor::create_with_rmw(exec, NROS_STUB_RMW_NAME, nullptr, 0, "i7783").ok(),
          "executor create on the stub backend");
    rclcpp::Node node;
    check(exec.create_node(node, "cb_node").ok(), "create the node");
    check(node.start_parameter_services().ok(), "start the parameter services");
    for (const char* n : {"gain", "a", "b", "c", "d", "e"}) {
        (void)node.declare_parameter<int64_t>(n, 1);
    }

    // --- registration (may allocate) ------------------------------------------
    SpanWatcher span_watch;
    auto span_handle = node.add_on_set_parameters_callback(
        [&span_watch](const auto& params) { return span_watch.on_set(params); });
    check(static_cast<bool>(span_handle), "a span callback registers");

    int vec_calls = 0;
    size_t vec_last = 0;
    size_t vec_capacity = 0;
    auto vec_handle =
        node.add_on_set_parameters_callback([&](const std::vector<rclcpp::Parameter>& params) {
            ++vec_calls;
            vec_last = params.size();
            vec_capacity = params.capacity();
            rcl_interfaces::msg::SetParametersResult r;
            r.successful = true;
            return r;
        });
    check(static_cast<bool>(vec_handle), "a std::vector callback registers");

    // --- dispatch allocates nothing --------------------------------------------
    const long before = g_allocs;
    check(node.set_parameter<int64_t>("gain", 5).ok(), "a plain set both callbacks accept");
    check(!node.set_parameter<int64_t>("gain", -1).ok(), "a plain set the span callback refuses");
    rclcpp::ParameterWrite batch[3];
    std::memset(batch, 0, sizeof batch);
    const char* names[3] = {"a", "b", "c"};
    for (int i = 0; i < 3; ++i) {
        batch[i].name = names[i];
        batch[i].param_type = rclcpp::PARAMETER_INTEGER;
        batch[i].integer_value = 10 + i;
    }
    const int span_calls_before = span_watch.calls;
    check(node.set_parameters_atomically(batch, 3).ok(), "an atomic batch of 3 is accepted");
    const long dispatch_allocs = g_allocs - before;
    check(dispatch_allocs == 0, "dispatch, after registration, allocates nothing");
    if (dispatch_allocs != 0) std::fprintf(stderr, "  allocations: %ld\n", dispatch_allocs);

    check(span_watch.calls == span_calls_before + 1 && span_watch.last_size == 3,
          "an atomic batch is ONE call over the whole batch");
    check(vec_last == 3, "...and the vector callback sees all of it too");
    check(vec_capacity >= NROS_CPP_PARAMS_CALLBACK_BATCH,
          "the vector was reserved to the batch bound at registration");
    int64_t got = 0;
    check(node.get_parameter<int64_t>("c", got) && got == 12, "...and the batch is stored");

    // An atomic batch whose last element the callback refuses applies none of it.
    batch[0].integer_value = 20;
    batch[2].name = "gain";
    batch[2].integer_value = -7;
    check(!node.set_parameters_atomically(batch, 3).ok(), "a refused atomic batch fails");
    check(node.get_parameter<int64_t>("a", got) && got == 10, "...and applies none of it");

    // Over the bound: refused before any callback sees it.
    const int calls_before = span_watch.calls;
    rclcpp::ParameterWrite big[NROS_CPP_PARAMS_CALLBACK_BATCH + 1];
    std::memset(big, 0, sizeof big);
    const char* big_names[] = {"a", "b", "c", "d", "e", "gain"};
    for (size_t i = 0; i < NROS_CPP_PARAMS_CALLBACK_BATCH + 1; ++i) {
        big[i].name = big_names[i % 6];
        big[i].param_type = rclcpp::PARAMETER_INTEGER;
        big[i].integer_value = 3;
    }
    check(!node.set_parameters_atomically(big, NROS_CPP_PARAMS_CALLBACK_BATCH + 1).ok(),
          "an atomic batch over NROS_CPP_PARAMS_CALLBACK_BATCH is refused");
    check(span_watch.calls == calls_before, "...before any callback saw it");

    // --- the local setter's result carries the callback's reason ---------------
    {
        auto out = node.set_parameter(rclcpp::Parameter("gain", -2));
        check(!out.successful && out.reason == "gain must not be negative",
              "set_parameter(Parameter) returns the callback's reason, as upstream");
    }

    // --- the reasons, as a stock ROS caller reads them --------------------------
    {
        Writer w;
        w.u32(1);
        w.int_param("gain", -3);
        bool ok = true;
        std::string reason;
        check(remote(exec, "/cb_node/set_parameters", 41, w, false, &ok, &reason),
              "set_parameters answers");
        check(!ok && reason == "gain must not be negative",
              "a callback's reason is the remote caller's reason");
    }
    {
        span_watch.long_reason_value = 77;
        Writer w;
        w.u32(1);
        w.int_param("gain", 77);
        bool ok = true;
        std::string reason;
        check(remote(exec, "/cb_node/set_parameters", 42, w, false, &ok, &reason),
              "set_parameters answers a long reason");
        check(!ok && reason.size() == NROS_CPP_PARAMS_REASON_BYTES &&
                  reason.compare(reason.size() - 3, 3, "...") == 0,
              "a long reason is cut to NROS_CPP_PARAMS_REASON_BYTES and ends in \"...\"");
        span_watch.long_reason_value = -1;
    }
    {
        Writer w;
        w.u32(uint32_t(NROS_CPP_PARAMS_CALLBACK_BATCH + 1));
        for (size_t i = 0; i < NROS_CPP_PARAMS_CALLBACK_BATCH + 1; ++i)
            w.int_param(big_names[i % 6], 4);
        bool ok = true;
        std::string reason;
        check(remote(exec, "/cb_node/set_parameters_atomically", 43, w, true, &ok, &reason),
              "set_parameters_atomically answers");
        check(!ok && reason.find("NROS_PARAMS_CALLBACK_BATCH") != std::string::npos,
              "a stock atomic set over the bound is told which knob bounds it");
        if (reason.find("NROS_PARAMS_CALLBACK_BATCH") == std::string::npos)
            std::fprintf(stderr, "  reason: '%s'\n", reason.c_str());
    }

    // --- handles: copies share, the last one unregisters --------------------------
    {
        auto copy = vec_handle;
        vec_handle.reset();
        const int seen = vec_calls;
        (void)node.set_parameter<int64_t>("d", 2);
        check(vec_calls == seen + 1, "a copy keeps the callback registered");
        copy.reset();
        (void)node.set_parameter<int64_t>("d", 3);
        check(vec_calls == seen + 1, "the last copy going unregisters it");
    }
    node.remove_on_set_parameters_callback(span_handle.get());
    check(node.set_parameter<int64_t>("gain", -9).ok(),
          "remove_on_set_parameters_callback(handle.get()) stops the veto");
    span_handle.reset();

    // --- a full registry is an empty handle, never an eviction --------------------
    {
        rclcpp::Node::OnSetParametersCallbackHandle::SharedPtr
            held[NROS_CPP_PARAMS_MAX_SET_CALLBACKS + 1];
        size_t taken = 0;
        for (auto& h : held) {
            h = node.add_on_set_parameters_callback([](const auto&) { return true; });
            if (h) ++taken;
        }
        check(taken == NROS_CPP_PARAMS_MAX_SET_CALLBACKS,
              "every slot registers, and one past the bound does not");
        check(!held[NROS_CPP_PARAMS_MAX_SET_CALLBACKS], "...it is an empty handle");
    }

    if (g_failures != 0) {
        std::fprintf(stderr, "on_set_callbacks_runtime: %d failure(s)\n", g_failures);
        return 1;
    }
    std::printf("on_set_callbacks_runtime: OK\n");
    return 0;
}
