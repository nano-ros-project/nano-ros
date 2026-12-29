// GitHub #7784 -- the pre-set and post-set callbacks (RFC-0160 D3, Jazzy), RUN
// against the `param-services` archive on the stub backend:
//
// * a pre-set callback over `rclcpp::ParameterEditList&` and one over a ported
//   `std::vector<rclcpp::Parameter>&` run in turn on ONE edit list: the first
//   adds `gain_x2` for a proposed `gain`, the second clamps `limit`;
// * the edited list is what is applied, locally and over the stub wire;
// * an emptied list, and an addition past NROS_CPP_PARAMS_PRESET_EXTRA,
//   refuse the set with a reason;
// * post-set callbacks (span and vector) see the committed writes once per
//   set;
// * after registration, dispatch allocates NOTHING.
//
// The on-set probe this file's helpers come from: GitHub #7783 -- the
// set-parameter callbacks (RFC-0160 D3), RUN against the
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

int post_calls = 0;
size_t post_last = 0;
int64_t post_x2 = 0;

} // namespace

int main() {
    rclcpp::Executor exec;
    check(rclcpp::Executor::create_with_rmw(exec, NROS_STUB_RMW_NAME, nullptr, 0, "i7784").ok(),
          "executor create on the stub backend");
    rclcpp::Node node;
    check(exec.create_node(node, "pp_node").ok(), "create the node");
    check(node.start_parameter_services().ok(), "start the parameter services");
    for (const char* n : {"gain", "gain_x2", "limit", "wipe", "flood", "other"}) {
        (void)node.declare_parameter<int64_t>(n, 1);
    }

    // --- registration (may allocate) ------------------------------------------
    auto doubler = node.add_pre_set_parameters_callback([](auto& params) {
        int64_t gain = 0;
        bool seen = false;
        for (const auto& p : params) {
            if (p.get_name() == "gain") {
                gain = p.as_int();
                seen = true;
            }
            if (p.get_name() == "wipe") {
                params.clear();
                return;
            }
            if (p.get_name() == "flood") {
                for (size_t i = 0;
                     i < NROS_CPP_PARAMS_CALLBACK_BATCH + NROS_CPP_PARAMS_PRESET_EXTRA; ++i)
                    params.push_back(rclcpp::Parameter("other", int64_t(i)));
                return;
            }
        }
        if (seen) params.push_back(rclcpp::Parameter("gain_x2", 2 * gain));
    });
    check(static_cast<bool>(doubler), "a pre-set callback over the edit list registers");
    auto clamp = node.add_pre_set_parameters_callback([](std::vector<rclcpp::Parameter>& params) {
        for (auto& p : params) {
            if (p.get_name() == "limit" && p.as_int() > 10)
                p = rclcpp::Parameter("limit", int64_t(10));
        }
    });
    check(static_cast<bool>(clamp), "a pre-set callback over std::vector registers");
    auto post_span = node.add_post_set_parameters_callback([](const auto& params) {
        ++post_calls;
        post_last = params.size();
        for (const auto& p : params)
            if (p.get_name() == "gain_x2") post_x2 = p.as_int();
    });
    check(static_cast<bool>(post_span), "a post-set callback over the span registers");
    int post_vec_calls = 0;
    auto post_vec = node.add_post_set_parameters_callback(
        [&post_vec_calls](const std::vector<rclcpp::Parameter>&) { ++post_vec_calls; });
    check(static_cast<bool>(post_vec), "a post-set callback over std::vector registers");

    // --- dispatch allocates nothing --------------------------------------------
    const long before = g_allocs;
    check(node.set_parameter<int64_t>("gain", 3).ok(), "a set the pre-set callback extends");
    check(node.set_parameter<int64_t>("limit", 50).ok(), "a set the second pre-set callback edits");
    check(node.set_parameter<int64_t>("other", 7).ok(), "a set no callback changes");
    check(!node.set_parameter<int64_t>("wipe", 2).ok(), "a set whose list a callback empties");
    check(!node.set_parameter<int64_t>("flood", 2).ok(), "a set a callback overfills");
    const long dispatch_allocs = g_allocs - before;
    check(dispatch_allocs == 0, "dispatch, after registration, allocates nothing");
    if (dispatch_allocs != 0) std::fprintf(stderr, "  allocations: %ld\n", dispatch_allocs);

    int64_t got = 0;
    check(node.get_parameter<int64_t>("gain_x2", got) && got == 6,
          "the pre-set callback's addition is applied");
    check(node.get_parameter<int64_t>("limit", got) && got == 10,
          "the second callback's edit is what is stored");
    check(node.get_parameter<int64_t>("other", got) && got == 7, "an untouched set goes through");
    check(node.get_parameter<int64_t>("wipe", got) && got == 1, "an emptied set applies nothing");
    check(post_calls == 3 && post_vec_calls == 3, "post-set runs once per committed set");
    check(post_x2 == 6, "...and sees the committed, edited batch");

    {
        auto out = node.set_parameter(rclcpp::Parameter("wipe", 3));
        check(!out.successful && out.reason.find("cannot be empty") != std::string::npos,
              "an emptied list says why");
        auto over = node.set_parameter(rclcpp::Parameter("flood", 3));
        check(!over.successful && over.reason.find("NROS_PARAMS_PRESET_EXTRA") != std::string::npos,
              "an addition past the room names the knob");
    }

    // --- the edited list is what a remote set applies ---------------------------
    {
        Writer w;
        w.u32(1);
        w.int_param("gain", 4);
        bool ok = false;
        std::string reason;
        check(remote(exec, "/pp_node/set_parameters", 51, w, false, &ok, &reason),
              "set_parameters answers");
        check(ok && node.get_parameter<int64_t>("gain_x2", got) && got == 8,
              "a remote set applies the pre-set callback's edit");
    }
    {
        Writer w;
        w.u32(2);
        w.int_param("gain", 5);
        w.int_param("limit", 99);
        bool ok = false;
        std::string reason;
        check(remote(exec, "/pp_node/set_parameters_atomically", 52, w, true, &ok, &reason),
              "set_parameters_atomically answers");
        check(ok && node.get_parameter<int64_t>("gain_x2", got) && got == 10 &&
                  node.get_parameter<int64_t>("limit", got) && got == 10,
              "a remote atomic set applies the edited batch whole");
        check(post_last == 3, "...and post-set sees the three committed writes");
    }

    // Unregistering the doubler stops its edit.
    node.remove_pre_set_parameters_callback(doubler.get());
    check(node.set_parameter<int64_t>("gain", 9).ok() &&
              node.get_parameter<int64_t>("gain_x2", got) && got == 10,
          "remove_pre_set_parameters_callback(handle.get()) stops the edit");

    if (g_failures != 0) {
        std::fprintf(stderr, "pre_post_set_callbacks_runtime: %d failure(s)\n", g_failures);
        return 1;
    }
    std::printf("pre_post_set_callbacks_runtime: OK\n");
    return 0;
}
