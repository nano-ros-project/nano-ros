// nros-cpp: rclcpp::SyncParametersClient and rclcpp::AsyncParametersClient
// Freestanding C++ — no exceptions, no STL required

/**
 * @file parameter_client.hpp
 * @ingroup grp_parameter
 * @brief `rclcpp::SyncParametersClient` and `rclcpp::AsyncParametersClient`:
 *        another node's parameters, read and set over its six
 *        `rcl_interfaces` parameter services.
 *
 * ## Turning it on
 *
 * An image declares the `parameter_client` capability in its `system.toml`
 * (`features = ["parameter_client"]`). Without it the archive carries no
 * client, and every use of either class fails to BUILD with that reason; the
 * names still exist, so a header that mentions them in code nobody calls
 * still parses.
 *
 * ## What a client holds
 *
 * Six service clients and ONE reply buffer of
 * `NROS_CPP_PARAMS_CLIENT_REPLY_BYTES` bytes (the `NROS_PARAMS_CLIENT_REPLY_BYTES`
 * knob, 4096 by default), shared by the six services. A reply that does not
 * fit is refused and logged with the size it needed, never truncated. A
 * service takes one request at a time.
 *
 * ## What a call returns
 *
 * Upstream returns `std::vector`s of generated messages. These return objects
 * that hold the reply's own bytes and hand out one value per element on
 * access:
 *
 * | call | returns | element |
 * | --- | --- | --- |
 * | `get_parameters(names)` | `rclcpp::ParameterList` | `rclcpp::Parameter` |
 * | `set_parameters(params)` | `rclcpp::SetParametersResults` | `rclcpp::SetParametersResult` |
 * | `set_parameters_atomically(params)` | `rclcpp::SetParametersAtomicallyResult` | |
 * | `list_parameters(prefixes, depth)` | `rclcpp::ListParametersResult` | `.names`, `.prefixes` |
 * | `get_parameter_types(names)` | `rclcpp::ParameterTypeList` | `rclcpp::ParameterType` |
 * | `describe_parameters(names)` | `rclcpp::ParameterDescriptorList` | `ParameterDescriptorView` |
 *
 * Each list has `size()`, `empty()`, `operator[]` and iteration, and converts,
 * by deduction, to any container built from an iterator pair, so
 * `std::vector<rclcpp::Parameter> v = client->get_parameters({"a", "b"});`
 * compiles unchanged on a toolchain that has `std::vector`. An element is
 * built when it is read and returned BY VALUE: iterate with `const auto&` or
 * `auto`, not `auto&`. A `Parameter` is as large as the parameter store's
 * largest slot (about 8.5 KiB at its defaults), and a `ParameterList` holds a
 * reply and the request's names (2 x 4 KiB at the defaults), so place them
 * where that is affordable.
 *
 * `names` is deduced: an initializer list of literals, an array, or any range
 * of `const char*` or of things with `c_str()` and `size()`.
 *
 * ## Waiting
 *
 * `SyncParametersClient` drives the node's executor until the reply arrives or
 * the timeout expires. The timeout is a `std::chrono::duration` where there is
 * one, or a millisecond count; a negative one (upstream's default) waits
 * until the reply. Called from inside a callback of that executor it cannot
 * drive it: it sends nothing, returns an empty answer at once and logs that
 * once. `wait_for_service` takes a budget, always.
 *
 * `AsyncParametersClient` exists where there is a `std::shared_ptr`. Its calls
 * return a shared future whose waits drive the executor, as a service client's
 * shared future does, and take an optional callback run with that future once
 * the reply is in, from a 1 ms timer on the executor.
 */

#ifndef NROS_RCLCPP_PARAMETER_CLIENT_HPP
#define NROS_RCLCPP_PARAMETER_CLIENT_HPP

#include <cstddef>
#include <cstdint>
#include <initializer_list>
#include <stddef.h>

#include "rclcpp/detail/config.hpp" // NROS_HAS_PARAM_CLIENT and the client's sizes
#include "rclcpp/logging.hpp"       // rclcpp::detail::refuse, NROS_RCLCPP_REFUSE_*

#if defined(NROS_HAS_PARAM_CLIENT) && NROS_HAS_PARAM_CLIENT

#include "rclcpp/detail/driven_future.hpp" // the shared future, where there is one
#include "rclcpp/detail/nros_cpp_ffi.h"
#include "rclcpp/detail/std_detect.hpp"
#include "rclcpp/detail/wait_slice.hpp"
#include "rclcpp/parameter_value.hpp" // rclcpp::Parameter, built in place

namespace rclcpp {

namespace detail {

/// One text, borrowed: a pointer and a length, with `c_str()` and `size()`
/// so the parameter value's text setters take it.
struct PcText {
    const char* p;
    ::size_t n;
    const char* c_str() const { return p; }
    ::size_t size() const { return n; }
};

inline PcText pc_text(const char* s) {
    return PcText{s != nullptr ? s : "", pv_strlen(s)};
}
template <typename S, typename ::rclcpp::tr::enable_if<pv_has_c_str<S>::value, int>::type = 0>
inline PcText pc_text(const S& s) {
    return PcText{s.c_str(), static_cast<::size_t>(s.size())};
}

/// The first and last of a list of names: a C array, or anything with
/// `begin()` and `end()`.
template <typename R> inline auto pc_begin(const R& r) -> decltype(r.begin()) {
    return r.begin();
}
template <typename R> inline auto pc_end(const R& r) -> decltype(r.end()) {
    return r.end();
}
template <typename E, ::size_t N> inline const E* pc_begin(const E (&a)[N]) {
    return a;
}
template <typename E, ::size_t N> inline const E* pc_end(const E (&a)[N]) {
    return a + N;
}

/// The request's names, packed NUL-terminated one after another: what the
/// FFI sends, and what a `ParameterList` names its values by. A request is
/// written into the reply buffer, so names that do not fit it could never
/// be sent either.
class PcNames {
  public:
    PcNames() : bytes_(0), count_(0) {}

    /// Pack `[first, last)`; `false`, with nothing kept, when they do not fit.
    template <typename It> bool assign(It first, It last) {
        bytes_ = 0;
        count_ = 0;
        for (It it = first; it != last; ++it) {
            const PcText t = pc_text(*it);
            if (t.n + 1 > sizeof(buf_) - bytes_) {
                bytes_ = 0;
                count_ = 0;
                return false;
            }
            for (::size_t i = 0; i < t.n; ++i) {
                buf_[bytes_ + i] = t.p[i];
            }
            buf_[bytes_ + t.n] = '\0';
            bytes_ += t.n + 1;
            ++count_;
        }
        return true;
    }

    const char* data() const { return buf_; }
    ::size_t bytes() const { return bytes_; }
    ::size_t count() const { return count_; }
    /// Name `i`; `""` past the last.
    PcText at(::size_t i) const {
        ::size_t off = 0;
        for (::size_t k = 0; k < count_; ++k) {
            const ::size_t n = pv_strlen(buf_ + off);
            if (k == i) {
                return PcText{buf_ + off, n};
            }
            off += n + 1;
        }
        return PcText{"", 0};
    }

  private:
    char buf_[NROS_CPP_PARAMS_CLIENT_REPLY_BYTES];
    ::size_t bytes_;
    ::size_t count_;
};

/// A taken reply's bytes, read through the `nros_cpp_param_reply_*` FFI.
struct PcReply {
    PcReply() : len(0), count(0) {}
    uint8_t bytes[NROS_CPP_PARAMS_CLIENT_REPLY_BYTES];
    ::size_t len;
    /// Its element count once checked (`settle`); 0 until then.
    ::size_t count;

    /// Check the bytes for `code` and count them: `false` (and empty) for a
    /// malformed reply, or one holding other than `want` elements.
    bool settle(uint8_t code, ::size_t want) {
        ::size_t n = 0;
        if (nros_cpp_param_reply_count(code, bytes, len, &n, nullptr) != NROS_CPP_RET_OK ||
            n != want) {
            clear();
            return false;
        }
        count = n;
        return true;
    }
    void clear() {
        len = 0;
        count = 0;
    }
};

/// The iterator every reply list hands out: an index into `Owner`, whose
/// `operator[]` builds the element.
template <typename Owner, typename Value> class PcIter {
  public:
    using value_type = Value;
    using reference = Value;
    using pointer = void;
    using difference_type = long;
#if defined(NROS_CPP_STD) // hosted-family: container-interop
    using iterator_category = ::std::input_iterator_tag;
#endif

    PcIter() : owner_(nullptr), i_(0) {}
    PcIter(const Owner* owner, ::size_t i) : owner_(owner), i_(i) {}
    Value operator*() const { return (*owner_)[i_]; }
    PcIter& operator++() {
        ++i_;
        return *this;
    }
    PcIter operator++(int) {
        PcIter old = *this;
        ++i_;
        return old;
    }
    bool operator==(const PcIter& o) const { return i_ == o.i_ && owner_ == o.owner_; }
    bool operator!=(const PcIter& o) const { return !(*this == o); }

  private:
    const Owner* owner_;
    ::size_t i_;
};

// --- a get_parameters value, into a Parameter in place ---------------------

/// Element `i` of a reply value's array, by type.
struct PcByteAt {
    using type = unsigned char;
    static type get(const nros_cpp_param_item_t* it, ::size_t i) { return it->byte_array[i]; }
};
struct PcBoolAt {
    using type = bool;
    static type get(const nros_cpp_param_item_t* it, ::size_t i) { return it->byte_array[i] != 0; }
};
struct PcIntAt {
    using type = int64_t;
    static type get(const nros_cpp_param_item_t* it, ::size_t i) {
        return nros_cpp_param_item_integer_at(it, i);
    }
};
struct PcDoubleAt {
    using type = double;
    static type get(const nros_cpp_param_item_t* it, ::size_t i) {
        return nros_cpp_param_item_double_at(it, i);
    }
};
struct PcStringAt {
    using type = PcText;
    static type get(const nros_cpp_param_item_t* it, ::size_t i) {
        ::size_t n = 0;
        const char* p = nros_cpp_param_item_string_at(it, i, &n);
        return PcText{p != nullptr ? p : "", n};
    }
};

/// A reply value's array as the range `ParameterAccess::set` copies from.
template <typename At> struct PcItemRange {
    using value_type = typename At::type;
    struct iter {
        const nros_cpp_param_item_t* item;
        ::size_t i;
        value_type operator*() const { return At::get(item, i); }
        iter& operator++() {
            ++i;
            return *this;
        }
        bool operator!=(const iter& o) const { return i != o.i; }
        bool operator==(const iter& o) const { return i == o.i; }
    };
    const nros_cpp_param_item_t* item;
    ::size_t n;
    iter begin() const { return iter{item, 0}; }
    iter end() const { return iter{item, n}; }
};

struct PcFill {
    Parameter* out;
    PcText name;
};

/// The `get_parameters` value the FFI hands over, written into `*ctx->out`.
inline void pc_fill_value(::size_t, const nros_cpp_param_item_t* item, void* ctx) {
    PcFill* f = static_cast<PcFill*>(ctx);
    if (!ParameterAccess::name(*f->out, f->name.p, f->name.n)) {
        return;
    }
    ParameterValue& v = ParameterAccess::value(*f->out);
    const ::size_t n = item->array_len;
    switch (item->param_type) {
    case ::rclcpp::param_type::BOOL:
        ParameterAccess::set(v, item->bool_value);
        break;
    case ::rclcpp::param_type::INTEGER:
        ParameterAccess::set(v, item->integer_value);
        break;
    case ::rclcpp::param_type::DOUBLE:
        ParameterAccess::set(v, item->double_value);
        break;
    case ::rclcpp::param_type::STRING:
        ParameterAccess::set(
            v, PcText{item->string_value != nullptr ? item->string_value : "", item->string_len});
        break;
    case ::rclcpp::param_type::BYTE_ARRAY:
        ParameterAccess::set(v, PcItemRange<PcByteAt>{item, n});
        break;
    case ::rclcpp::param_type::BOOL_ARRAY:
        ParameterAccess::set(v, PcItemRange<PcBoolAt>{item, n});
        break;
    case ::rclcpp::param_type::INTEGER_ARRAY:
        ParameterAccess::set(v, PcItemRange<PcIntAt>{item, n});
        break;
    case ::rclcpp::param_type::DOUBLE_ARRAY:
        ParameterAccess::set(v, PcItemRange<PcDoubleAt>{item, n});
        break;
    case ::rclcpp::param_type::STRING_ARRAY:
        ParameterAccess::set(v, PcItemRange<PcStringAt>{item, n});
        break;
    default:
        ParameterAccess::set_not_set(v);
        break;
    }
}

// --- a set request, one Parameter at a time ---------------------------------

/// Where `pc_next_param` reads the parameters to set from.
template <typename It> struct PcParamCursor {
    It it;
};

/// Fill the FFI's entry `*out` from the next parameter. The pointers it
/// stores point into that `Parameter`, which the caller's range keeps alive
/// for the send.
template <typename It> inline bool pc_next_param(::size_t, nros_cpp_param_in_t* out, void* ctx) {
    PcParamCursor<It>* c = static_cast<PcParamCursor<It>*>(ctx);
    const Parameter& p = *c->it;
    ++c->it;
    out->name = p.get_name().c_str();
    out->param_type = static_cast<uint8_t>(p.get_type());
    switch (p.get_type()) {
    case PARAMETER_BOOL:
        out->bool_value = p.as_bool();
        break;
    case PARAMETER_INTEGER:
        out->integer_value = p.as_int();
        break;
    case PARAMETER_DOUBLE:
        out->double_value = p.as_double();
        break;
    case PARAMETER_STRING:
        out->string_value = p.as_string().c_str();
        break;
    case PARAMETER_BYTE_ARRAY:
        out->byte_array = p.as_byte_array().data();
        out->array_len = p.as_byte_array().size();
        break;
    case PARAMETER_BOOL_ARRAY:
        out->bool_array = p.as_bool_array().data();
        out->array_len = p.as_bool_array().size();
        break;
    case PARAMETER_INTEGER_ARRAY:
        out->integer_array = p.as_integer_array().data();
        out->array_len = p.as_integer_array().size();
        break;
    case PARAMETER_DOUBLE_ARRAY:
        out->double_array = p.as_double_array().data();
        out->array_len = p.as_double_array().size();
        break;
    case PARAMETER_STRING_ARRAY: {
        // The elements are fixed-capacity texts in one array, so element `j`
        // is `j * sizeof(ParameterString)` bytes past the first.
        const ParameterArray<ParameterString>& a = p.as_string_array();
        out->string_array = a.empty() ? nullptr : a[0].c_str();
        out->string_stride = sizeof(ParameterString);
        out->array_len = a.size();
        break;
    }
    default:
        break;
    }
    return true;
}

/// A set request's parameters must be `rclcpp::Parameter` lvalues: the FFI
/// reads each through pointers into it while the request is written.
template <typename It> struct pc_param_range_ok {
    using Ref = decltype(*pv_declval<It&>());
    static constexpr bool value =
        ::rclcpp::tr::is_same<typename ::rclcpp::tr::decay<Ref>::type, Parameter>::value &&
        !::rclcpp::tr::is_same<typename ::rclcpp::tr::remove_reference<Ref>::type, Ref>::value;
};

// --- waiting ------------------------------------------------------------------

/// A wait budget in milliseconds: a count as given (negative: until the
/// reply), or a `std::chrono::duration` rounded up.
inline int64_t pc_budget_ms(long long ms) {
    return static_cast<int64_t>(ms);
}
#if defined(NROS_CPP_HAS_STD_CHRONO) // hosted-family: chrono-interop
template <typename Rep, typename Period>
inline int64_t pc_budget_ms(::std::chrono::duration<Rep, Period> timeout) {
    return chrono_wait_budget_ms(timeout);
}
#endif

/// Say, once per image, that a blocking call was refused inside a callback.
inline void pc_say_in_callback() {
    static bool said = false;
    if (claim_once(&said)) {
        NROS_RCLCPP_SAY_REFUSED(NROS_RCLCPP_REFUSE_PARAMETERS_CLIENT_IN_CALLBACK_RUNTIME);
    }
}

/// The one client both classes hold: nros-node's `ParameterClient`, in place,
/// and the executor its waits drive.
class PcCore {
  public:
    PcCore() : executor_(nullptr), live_(false) {}
    ~PcCore() { close(); }
    PcCore(const PcCore&) = delete;
    PcCore& operator=(const PcCore&) = delete;

    /// Create the client of `remote`'s services for the node behind
    /// `node` / `executor`; `false` when it could not be created.
    bool open(const nros_cpp_node_t* node, void* executor, const char* remote) {
        if (node == nullptr || executor == nullptr) return false;
        if (nros_cpp_parameter_client_create(node, remote, storage_) != NROS_CPP_RET_OK) {
            return false;
        }
        executor_ = executor;
        live_ = true;
        return true;
    }
    void close() {
        if (live_) {
            (void)nros_cpp_parameter_client_destroy(storage_);
            live_ = false;
        }
    }
    bool live() const { return live_; }
    void* storage() { return storage_; }
    void* executor() const { return executor_; }

    bool services_ready() {
        bool ready = false;
        return live_ &&
               nros_cpp_parameter_client_services_ready(storage_, &ready) == NROS_CPP_RET_OK &&
               ready;
    }

    /// Whether a wait could drive the executor now: false inside one of its
    /// callbacks, which is then said once. A zero-budget spin outside one.
    bool may_block() {
        if (!live_) return false;
        if (::rclcpp::detail::wait_slice(executor_, 0)) return true;
        pc_say_in_callback();
        return false;
    }

    /// Spin until all six services are matched, for at most `budget_ms`.
    bool wait_for_service(int64_t budget_ms) {
        if (!live_) return false;
        if (budget_ms < 0) {
            NROS_RCLCPP_SAY_REFUSED(NROS_RCLCPP_REFUSE_UNBOUNDED_WAIT_RUNTIME);
            return false;
        }
        const uint64_t start_ns = nros_cpp_time_ns();
        const uint64_t budget_ns = static_cast<uint64_t>(budget_ms) * 1000000ULL;
        while (true) {
            if (services_ready()) return true;
            const uint64_t spent_ns = nros_cpp_time_ns() - start_ns;
            if (spent_ns >= budget_ns) return false;
            if (!::rclcpp::detail::wait_slice(executor_, slice_ms(budget_ns - spent_ns))) {
                pc_say_in_callback();
                return services_ready();
            }
        }
    }

    /// Wait for the reply to `code`'s request, copied into `out`. `false`
    /// (the request forgotten) when the budget runs out, the reply is refused,
    /// or the wait finds itself inside a callback. A negative budget waits
    /// until the reply.
    bool await(uint8_t code, int64_t budget_ms, PcReply& out) {
        const uint64_t start_ns = nros_cpp_time_ns();
        const uint64_t budget_ns =
            budget_ms < 0 ? 0 : static_cast<uint64_t>(budget_ms) * 1000000ULL;
        while (true) {
            bool taken = false;
            out.len = 0;
            if (nros_cpp_parameter_client_take(storage_, code, out.bytes, sizeof(out.bytes),
                                               &out.len, &taken) != NROS_CPP_RET_OK) {
                break;
            }
            if (taken) return true;
            uint64_t left_ns = ~static_cast<uint64_t>(0);
            if (budget_ms >= 0) {
                const uint64_t spent_ns = nros_cpp_time_ns() - start_ns;
                if (spent_ns >= budget_ns) break;
                left_ns = budget_ns - spent_ns;
            }
            if (!::rclcpp::detail::wait_slice(executor_, slice_ms(left_ns))) {
                pc_say_in_callback();
                break;
            }
        }
        (void)nros_cpp_parameter_client_abandon(storage_, code);
        out.clear();
        return false;
    }

  private:
    /// One spin's budget: the entry's slice, or what is left of the wait.
    int32_t slice_ms(uint64_t left_ns) const {
        const int32_t entry_ms = nros_cpp_entry_spin_budget_ms(executor_);
        const uint64_t left_ms = left_ns / 1000000ULL + 1;
        return left_ms < static_cast<uint64_t>(entry_ms) ? static_cast<int32_t>(left_ms) : entry_ms;
    }

    alignas(8) uint8_t storage_[NROS_PARAMETER_CLIENT_SIZE];
    void* executor_;
    bool live_;
};

/// A node, however the caller holds it: a pointer, or (hosted) a
/// `std::shared_ptr`.
template <typename NodeT> inline NodeT* pc_node(NodeT* node) {
    return node;
}
#if defined(NROS_CPP_HAS_SHARED_PTR) // hosted-family: shared-ptr-interop
template <typename NodeT> inline NodeT* pc_node(const ::std::shared_ptr<NodeT>& node) {
    return node.get();
}
#endif

/// Open `core` on `node`'s executor; false for a null or uninitialised node.
template <typename NodeT> inline bool pc_open(PcCore& core, NodeT* node, const char* remote) {
    return node != nullptr && core.open(node->ffi_handle(), node->executor_handle(), remote);
}

} // namespace detail

// ---------------------------------------------------------------------------
// What the calls return
// ---------------------------------------------------------------------------

/// One `text`, borrowed from the reply that holds it: valid while that reply
/// is. `c_str()` is NUL-terminated (the wire carries the NUL).
class ReplyText {
  public:
    ReplyText() : p_(""), n_(0) {}
    ReplyText(const char* p, ::size_t n) : p_(p != nullptr ? p : ""), n_(p != nullptr ? n : 0) {}
    const char* c_str() const { return p_; }
    const char* data() const { return p_; }
    ::size_t size() const { return n_; }
    ::size_t length() const { return n_; }
    bool empty() const { return n_ == 0; }
    const char* begin() const { return p_; }
    const char* end() const { return p_ + n_; }
    /// Converts to anything constructible from `(const char*, size_t)`.
    template <typename S, typename = decltype(S(static_cast<const char*>(nullptr), ::size_t{}))>
    operator S() const {
        return S(p_, n_);
    }
    bool operator==(const char* s) const {
        return detail::pv_text_equal(p_, n_, s != nullptr ? s : "", detail::pv_strlen(s));
    }
    bool operator!=(const char* s) const { return !(*this == s); }

  private:
    const char* p_;
    ::size_t n_;
};

/// `rcl_interfaces::msg::SetParametersResult`: whether one set was accepted,
/// and why not. `reason` is a view of the reply that holds it, whole: valid
/// while the `SetParametersResults` (or `SetParametersAtomicallyResult`) it
/// came from is.
struct SetParametersResult {
    SetParametersResult() : successful(false) {}

    bool successful;
    ReplyText reason;
};

/// What `set_parameters_atomically` returns: its one `SetParametersResult`,
/// standing alone. It holds the reply's bytes, so `reason` is the whole text
/// and stays valid as long as this object; a copy re-points it at the copy.
/// It is not a `SetParametersResult`, so it cannot be sliced into a view of
/// bytes that are gone.
class SetParametersAtomicallyResult {
  public:
    SetParametersAtomicallyResult() : successful(false) {}
    SetParametersAtomicallyResult(const SetParametersAtomicallyResult& o)
        : successful(o.successful), reply_(o.reply_) {
        repoint(o);
    }
    SetParametersAtomicallyResult& operator=(const SetParametersAtomicallyResult& o) {
        if (this != &o) {
            successful = o.successful;
            reply_ = o.reply_;
            repoint(o);
        }
        return *this;
    }

    bool successful;
    /// The whole reason, a view of this object's own bytes.
    ReplyText reason;

  private:
    friend class SyncParametersClient;
    friend class AsyncParametersClient;

    /// Keep `r` and read its result; unsuccessful with no reason for a
    /// malformed one.
    void settle(const detail::PcReply& r) {
        reply_ = r;
        const char* p = nullptr;
        ::size_t n = 0;
        if (nros_cpp_param_reply_result_at(NROS_CPP_PARAM_SERVICE_SET_ATOMICALLY, reply_.bytes,
                                           reply_.len, 0, &successful, &p, &n) == NROS_CPP_RET_OK) {
            reason = ReplyText(p, n);
        } else {
            successful = false;
            reason = ReplyText();
            reply_.clear();
        }
    }
    /// Point `reason` at this object's bytes, where `o`'s pointed into its own.
    void repoint(const SetParametersAtomicallyResult& o) {
        const char* base = reinterpret_cast<const char*>(o.reply_.bytes);
        const char* p = o.reason.c_str();
        if (p >= base && p < base + sizeof(o.reply_.bytes)) {
            reason = ReplyText(reinterpret_cast<const char*>(reply_.bytes) + (p - base),
                               o.reason.size());
        } else {
            reason = ReplyText();
        }
    }

    detail::PcReply reply_;
};

/// The reply of `get_parameters`: one `rclcpp::Parameter` per requested name,
/// in request order, built when it is read. A name the remote node does not
/// hold reads as `PARAMETER_NOT_SET`. Empty when there was no reply.
class ParameterList {
  public:
    using value_type = Parameter;
    using size_type = ::size_t;
    using const_iterator = detail::PcIter<ParameterList, Parameter>;
    using iterator = const_iterator;

    ParameterList() {}

    ::size_t size() const { return reply_.count; }
    bool empty() const { return size() == 0; }

    /// Element `i`, as a `Parameter` built now. Past the last, an unnamed
    /// `PARAMETER_NOT_SET` one.
    Parameter operator[](::size_t i) const {
        Parameter p;
        (void)fill(i, p);
        return p;
    }
    /// `operator[]`.
    Parameter at(::size_t i) const { return (*this)[i]; }

    /// Element `i`, written into `out` in place, which spares a caller's stack
    /// the temporary `operator[]` returns. `false` past the last.
    bool fill(::size_t i, Parameter& out) const {
        if (i >= size()) {
            (void)detail::ParameterAccess::name(out, "", 0);
            return false;
        }
        detail::PcFill f{&out, names_.at(i)};
        return nros_cpp_param_reply_value_at(reply_.bytes, reply_.len, i, &detail::pc_fill_value,
                                             &f) == NROS_CPP_RET_OK;
    }

    const_iterator begin() const { return const_iterator(this, 0); }
    const_iterator end() const { return const_iterator(this, size()); }

    /// Converts to anything constructible from an iterator pair:
    /// `std::vector<rclcpp::Parameter> v = list;`.
    template <typename C, typename = decltype(C(const_iterator(), const_iterator()))>
    operator C() const {
        return C(begin(), end());
    }

  private:
    friend class SyncParametersClient;
    friend class AsyncParametersClient;

    detail::PcReply reply_;
    detail::PcNames names_;
};

/// The reply of `set_parameters`: one `SetParametersResult` per parameter, in
/// request order, built when it is read, its `reason` a view of this list's
/// bytes (so a result, or a container converted from this list, is valid
/// while the list is). Empty when there was no reply.
class SetParametersResults {
  public:
    using value_type = SetParametersResult;
    using size_type = ::size_t;
    using const_iterator = detail::PcIter<SetParametersResults, SetParametersResult>;
    using iterator = const_iterator;

    SetParametersResults() {}

    ::size_t size() const { return reply_.count; }
    bool empty() const { return size() == 0; }
    /// Result `i`; past the last, an unsuccessful one with no reason.
    /// Its `reason` is a view of this list's bytes, valid while the list is.
    SetParametersResult operator[](::size_t i) const {
        SetParametersResult r;
        const char* reason = nullptr;
        ::size_t reason_len = 0;
        if (i < size() && nros_cpp_param_reply_result_at(NROS_CPP_PARAM_SERVICE_SET, reply_.bytes,
                                                         reply_.len, i, &r.successful, &reason,
                                                         &reason_len) == NROS_CPP_RET_OK) {
            r.reason = ReplyText(reason, reason_len);
        }
        return r;
    }
    /// `operator[]`.
    SetParametersResult at(::size_t i) const { return (*this)[i]; }

    const_iterator begin() const { return const_iterator(this, 0); }
    const_iterator end() const { return const_iterator(this, size()); }

    /// Converts to anything constructible from an iterator pair.
    template <typename C, typename = decltype(C(const_iterator(), const_iterator()))>
    operator C() const {
        return C(begin(), end());
    }

  private:
    friend class SyncParametersClient;
    friend class AsyncParametersClient;

    detail::PcReply reply_;
};

class ListParametersResult;

/// `.names` or `.prefixes` of a `ListParametersResult`: texts borrowed from
/// the result that holds them.
class ParameterNameList {
  public:
    using value_type = ReplyText;
    using size_type = ::size_t;
    using const_iterator = detail::PcIter<ParameterNameList, ReplyText>;
    using iterator = const_iterator;

    ::size_t size() const { return count_; }
    bool empty() const { return count_ == 0; }
    /// Text `i`; past the last, an empty one.
    ReplyText operator[](::size_t i) const;
    /// `operator[]`.
    ReplyText at(::size_t i) const { return (*this)[i]; }
    const_iterator begin() const { return const_iterator(this, 0); }
    const_iterator end() const { return const_iterator(this, size()); }

    /// Converts to anything constructible from an iterator pair:
    /// `std::vector<std::string> names = result.names;`.
    template <typename C, typename = decltype(C(const_iterator(), const_iterator()))>
    operator C() const {
        return C(begin(), end());
    }

  private:
    friend class ListParametersResult;
    ParameterNameList(const ListParametersResult* owner, bool prefixes)
        : owner_(owner), prefixes_(prefixes), count_(0) {}

    const ListParametersResult* owner_;
    bool prefixes_;
    ::size_t count_;
};

/// `rcl_interfaces::msg::ListParametersResult`: the names and the prefixes a
/// `list_parameters` call found. Empty when there was no reply.
class ListParametersResult {
  public:
    ListParametersResult() : names(this, false), prefixes(this, true) {}
    ListParametersResult(const ListParametersResult& o)
        : names(this, false), prefixes(this, true), reply_(o.reply_) {
        names.count_ = o.names.count_;
        prefixes.count_ = o.prefixes.count_;
    }
    ListParametersResult& operator=(const ListParametersResult& o) {
        if (this != &o) {
            reply_ = o.reply_;
            names.count_ = o.names.count_;
            prefixes.count_ = o.prefixes.count_;
        }
        return *this;
    }

    ParameterNameList names;
    ParameterNameList prefixes;

  private:
    friend class ParameterNameList;
    friend class SyncParametersClient;
    friend class AsyncParametersClient;

    /// Count the reply's names and prefixes; empty for a malformed one.
    void settle() {
        ::size_t n = 0;
        ::size_t p = 0;
        if (nros_cpp_param_reply_count(NROS_CPP_PARAM_SERVICE_LIST, reply_.bytes, reply_.len, &n,
                                       &p) != NROS_CPP_RET_OK) {
            n = 0;
            p = 0;
            reply_.clear();
        }
        names.count_ = n;
        prefixes.count_ = p;
    }

    detail::PcReply reply_;
};

inline ReplyText ParameterNameList::operator[](::size_t i) const {
    const char* p = nullptr;
    ::size_t n = 0;
    if (i < count_ && nros_cpp_param_reply_text_at(owner_->reply_.bytes, owner_->reply_.len,
                                                   prefixes_, i, &p, &n) == NROS_CPP_RET_OK) {
        return ReplyText(p, n);
    }
    return ReplyText();
}

/// The reply of `get_parameter_types`: one `rclcpp::ParameterType` per name,
/// in request order (`PARAMETER_NOT_SET` for one the node does not hold).
/// Empty when there was no reply.
class ParameterTypeList {
  public:
    using value_type = ParameterType;
    using size_type = ::size_t;
    using const_iterator = detail::PcIter<ParameterTypeList, ParameterType>;
    using iterator = const_iterator;

    ParameterTypeList() {}

    ::size_t size() const { return reply_.count; }
    bool empty() const { return size() == 0; }
    /// Type `i`; past the last, `PARAMETER_NOT_SET`.
    ParameterType operator[](::size_t i) const {
        uint8_t code = 0;
        if (i >= size() ||
            nros_cpp_param_reply_type_at(reply_.bytes, reply_.len, i, &code) != NROS_CPP_RET_OK) {
            code = 0;
        }
        return static_cast<ParameterType>(code);
    }
    /// `operator[]`.
    ParameterType at(::size_t i) const { return (*this)[i]; }
    const_iterator begin() const { return const_iterator(this, 0); }
    const_iterator end() const { return const_iterator(this, size()); }

    /// Converts to anything constructible from an iterator pair.
    template <typename C, typename = decltype(C(const_iterator(), const_iterator()))>
    operator C() const {
        return C(begin(), end());
    }

  private:
    friend class SyncParametersClient;
    friend class AsyncParametersClient;

    detail::PcReply reply_;
};

/// One parameter's `rcl_interfaces::msg::ParameterDescriptor`, read from a
/// `describe_parameters` reply with upstream's member names. Its texts are
/// views of the `ParameterDescriptorList` it came from, valid while that list
/// is. Each range is upstream's `[<=1]` sequence: `empty()`, or one element
/// with `from_value`, `to_value` and `step`.
///
/// It converts, by deduction, to any type with those members as a message
/// has them (texts with `assign(const char*, size_t)`, ranges with
/// `resize`), so `std::vector<rcl_interfaces::msg::ParameterDescriptor> d =
/// client->describe_parameters(names);` compiles where that message exists.
struct ParameterDescriptorView {
    /// `rcl_interfaces::msg::FloatingPointRange`.
    struct FloatingPointRange {
        double from_value;
        double to_value;
        double step;
    };
    /// `rcl_interfaces::msg::IntegerRange`.
    struct IntegerRange {
        int64_t from_value;
        int64_t to_value;
        uint64_t step;
    };
    /// A range as the message carries it: no element, or one.
    template <typename R> class RangeSeq {
      public:
        using value_type = R;
        using const_iterator = const R*;
        using iterator = const R*;
        using size_type = ::size_t;

        RangeSeq() : value_(), present_(false) {}
        explicit RangeSeq(const R& r) : value_(r), present_(true) {}
        ::size_t size() const { return present_ ? 1 : 0; }
        bool empty() const { return !present_; }
        /// Element `i`; `i` must be below `size()`, as with upstream's vector.
        const R& operator[](::size_t) const { return value_; }
        const R& front() const { return value_; }
        const R* begin() const { return &value_; }
        const R* end() const { return &value_ + size(); }

      private:
        R value_;
        bool present_;
    };

    ParameterDescriptorView() : type(0), read_only(false), dynamic_typing(false) {}

    ReplyText name;
    /// `rcl_interfaces/msg/ParameterType` code.
    uint8_t type;
    ReplyText description;
    ReplyText additional_constraints;
    bool read_only;
    bool dynamic_typing;
    RangeSeq<FloatingPointRange> floating_point_range;
    RangeSeq<IntegerRange> integer_range;

    /// Converts to anything with a parameter descriptor message's members.
    template <typename M,
              typename = decltype(detail::pv_declval<M&>().name.assign(
                                      static_cast<const char*>(nullptr), ::size_t{}),
                                  detail::pv_declval<M&>().description.assign(
                                      static_cast<const char*>(nullptr), ::size_t{}),
                                  detail::pv_declval<M&>().additional_constraints.assign(
                                      static_cast<const char*>(nullptr), ::size_t{}),
                                  detail::pv_declval<M&>().type = uint8_t{},
                                  detail::pv_declval<M&>().read_only = true,
                                  detail::pv_declval<M&>().dynamic_typing = true,
                                  detail::pv_declval<M&>().floating_point_range.resize(1),
                                  detail::pv_declval<M&>().floating_point_range[0].from_value = 0.0,
                                  detail::pv_declval<M&>().integer_range.resize(1),
                                  detail::pv_declval<M&>().integer_range[0].step = uint64_t{})>
    operator M() const {
        M m;
        m.name.assign(name.c_str(), name.size());
        m.type = type;
        m.description.assign(description.c_str(), description.size());
        m.additional_constraints.assign(additional_constraints.c_str(),
                                        additional_constraints.size());
        m.read_only = read_only;
        m.dynamic_typing = dynamic_typing;
        if (!floating_point_range.empty()) {
            m.floating_point_range.resize(1);
            m.floating_point_range[0].from_value = floating_point_range[0].from_value;
            m.floating_point_range[0].to_value = floating_point_range[0].to_value;
            m.floating_point_range[0].step = floating_point_range[0].step;
        }
        if (!integer_range.empty()) {
            m.integer_range.resize(1);
            m.integer_range[0].from_value = integer_range[0].from_value;
            m.integer_range[0].to_value = integer_range[0].to_value;
            m.integer_range[0].step = integer_range[0].step;
        }
        return m;
    }
};

/// The reply of `describe_parameters`: one `ParameterDescriptorView` per
/// requested name, in request order, built when it is read, its texts views
/// of this list's bytes (so an element is valid while the list is). Empty
/// when there was no reply.
class ParameterDescriptorList {
  public:
    using value_type = ParameterDescriptorView;
    using size_type = ::size_t;
    using const_iterator = detail::PcIter<ParameterDescriptorList, ParameterDescriptorView>;
    using iterator = const_iterator;

    ParameterDescriptorList() {}

    ::size_t size() const { return reply_.count; }
    bool empty() const { return size() == 0; }
    /// Descriptor `i`; past the last, an empty one.
    ParameterDescriptorView operator[](::size_t i) const {
        ParameterDescriptorView d;
        nros_cpp_param_descriptor_t raw;
        if (i >= size() || nros_cpp_param_reply_descriptor_at(reply_.bytes, reply_.len, i, &raw) !=
                               NROS_CPP_RET_OK) {
            return d;
        }
        d.name = ReplyText(raw.name, raw.name_len);
        d.type = raw.param_type;
        d.description = ReplyText(raw.description, raw.description_len);
        d.additional_constraints =
            ReplyText(raw.additional_constraints, raw.additional_constraints_len);
        d.read_only = raw.read_only;
        d.dynamic_typing = raw.dynamic_typing;
        if (raw.has_floating_point_range) {
            d.floating_point_range =
                ParameterDescriptorView::RangeSeq<ParameterDescriptorView::FloatingPointRange>(
                    {raw.floating_point_from, raw.floating_point_to, raw.floating_point_step});
        }
        if (raw.has_integer_range) {
            d.integer_range =
                ParameterDescriptorView::RangeSeq<ParameterDescriptorView::IntegerRange>(
                    {raw.integer_from, raw.integer_to, raw.integer_step});
        }
        return d;
    }
    /// `operator[]`.
    ParameterDescriptorView at(::size_t i) const { return (*this)[i]; }
    const_iterator begin() const { return const_iterator(this, 0); }
    const_iterator end() const { return const_iterator(this, size()); }

    /// Converts to anything constructible from an iterator pair:
    /// `std::vector<rcl_interfaces::msg::ParameterDescriptor> d = list;`.
    template <typename C, typename = decltype(C(const_iterator(), const_iterator()))>
    operator C() const {
        return C(begin(), end());
    }

  private:
    friend class SyncParametersClient;
    friend class AsyncParametersClient;

    detail::PcReply reply_;
};

// ---------------------------------------------------------------------------
// The request half, shared by both clients
// ---------------------------------------------------------------------------

namespace detail {

/// Send a `get_parameters` / `get_parameter_types` request for `names`.
inline bool pc_send_names(PcCore& core, uint8_t code, const PcNames& names) {
    int64_t seq = 0;
    return core.live() &&
           nros_cpp_parameter_client_send_names(core.storage(), code, names.data(), names.bytes(),
                                                names.count(), &seq) == NROS_CPP_RET_OK;
}

/// Send a `list_parameters` request for `prefixes`.
inline bool pc_send_list(PcCore& core, const PcNames& prefixes, uint64_t depth) {
    int64_t seq = 0;
    return core.live() &&
           nros_cpp_parameter_client_send_list(core.storage(), prefixes.data(), prefixes.bytes(),
                                               prefixes.count(), depth, &seq) == NROS_CPP_RET_OK;
}

/// Send a set request for the `n` parameters from `first`.
template <typename It>
inline bool pc_send_set(PcCore& core, bool atomically, It first, ::size_t n) {
    static_assert(pc_param_range_ok<It>::value,
                  "set_parameters takes a range of rclcpp::Parameter it can point into (a "
                  "std::vector<rclcpp::Parameter>, an array, or an initializer list of them); "
                  "copy a ParameterList into one first");
    if (!core.live()) return false;
    PcParamCursor<It> cursor{first};
    int64_t seq = 0;
    return nros_cpp_parameter_client_send_set(core.storage(), atomically, n, &pc_next_param<It>,
                                              &cursor, &seq) == NROS_CPP_RET_OK;
}

template <typename It> inline ::size_t pc_distance(It first, It last) {
    ::size_t n = 0;
    for (; first != last; ++first)
        ++n;
    return n;
}

} // namespace detail

// ---------------------------------------------------------------------------
// SyncParametersClient
// ---------------------------------------------------------------------------

/// `rclcpp::SyncParametersClient`: reads and sets another node's parameters,
/// driving this node's executor until each reply arrives. See the file
/// comment for what each call returns and how it waits.
class SyncParametersClient {
  public:
#if defined(NROS_CPP_HAS_SHARED_PTR) // hosted-family: shared-ptr-interop
    using SharedPtr = ::std::shared_ptr<SyncParametersClient>;
#endif

    /// A client of `remote_node_name`'s parameters: absolute, relative to the
    /// node's namespace, or empty for the node itself. `node` is a pointer
    /// or, hosted, a `std::shared_ptr`, to an initialised node.
    template <typename NodeLike>
    explicit SyncParametersClient(const NodeLike& node, const char* remote_node_name = "") {
        (void)detail::pc_open(core_, detail::pc_node(node), remote_node_name);
    }
    /// The same, with a name that has `c_str()` (`std::string`).
    template <typename NodeLike, typename S,
              typename ::rclcpp::tr::enable_if<detail::pv_has_c_str<S>::value, int>::type = 0>
    SyncParametersClient(const NodeLike& node, const S& remote_node_name) {
        (void)detail::pc_open(core_, detail::pc_node(node), remote_node_name.c_str());
    }

    SyncParametersClient(const SyncParametersClient&) = delete;
    SyncParametersClient& operator=(const SyncParametersClient&) = delete;

    /// Whether the client was created. A node that was not initialised, or a
    /// client pool with no room, leaves it unusable, and every call answers
    /// empty.
    bool is_valid() const { return core_.live(); }

    /// All six of the remote node's parameter services are matched.
    bool service_is_ready() { return core_.services_ready(); }

    /// Spin until the services are matched or `timeout` (a
    /// `std::chrono::duration`, or milliseconds) runs out. A negative
    /// timeout is refused at the call: there is no unbounded wait. Inside a
    /// callback it answers at once.
    template <typename TimeoutT> bool wait_for_service(TimeoutT timeout) {
        return core_.wait_for_service(detail::pc_budget_ms(timeout));
    }
    /// **REFUSED** — `wait_for_service()` with no budget.
    template <typename T = void> bool wait_for_service() {
        static_assert(detail::refuse<T>::value, NROS_RCLCPP_REFUSE_UNBOUNDED_WAIT);
        return false;
    }

    /// The values of `names`, in order.
    template <typename E, typename TimeoutT = long long>
    ParameterList get_parameters(::std::initializer_list<E> names,
                                 TimeoutT timeout = TimeoutT(-1)) {
        return get_parameters_(names.begin(), names.end(), detail::pc_budget_ms(timeout));
    }
    /// The values of `names`, any range or array of names, in order.
    template <typename R, typename TimeoutT = long long>
    ParameterList get_parameters(const R& names, TimeoutT timeout = TimeoutT(-1)) {
        return get_parameters_(detail::pc_begin(names), detail::pc_end(names),
                               detail::pc_budget_ms(timeout));
    }

    /// The value of `name` as `T`; `T()` when there is no reply or the node
    /// does not hold it.
    template <typename T, typename N> T get_parameter(const N& name) {
        return get_parameter_<T>(detail::pc_text(name), nullptr);
    }
    /// The value of `name` as `T`, or `default_value` when there is no reply
    /// or the node does not hold it.
    template <typename T, typename N> T get_parameter(const N& name, const T& default_value) {
        return get_parameter_<T>(detail::pc_text(name), &default_value);
    }

    /// The remote node holds `name`.
    template <typename N> bool has_parameter(const N& name) {
        const detail::PcText t = detail::pc_text(name);
        const ListParametersResult r = list_parameters_(&t, &t + 1, 1, -1);
        for (::size_t i = 0; i < r.names.size(); ++i) {
            const ReplyText n = r.names[i];
            if (detail::pv_text_equal(n.c_str(), n.size(), t.p, t.n)) return true;
        }
        return false;
    }

    /// Set each of `parameters` on its own: one result per parameter.
    template <typename TimeoutT = long long>
    SetParametersResults set_parameters(::std::initializer_list<Parameter> parameters,
                                        TimeoutT timeout = TimeoutT(-1)) {
        return set_parameters_(parameters.begin(), parameters.size(),
                               detail::pc_budget_ms(timeout));
    }
    /// The same, for any range or array of `rclcpp::Parameter`.
    template <typename R, typename TimeoutT = long long>
    SetParametersResults set_parameters(const R& parameters, TimeoutT timeout = TimeoutT(-1)) {
        return set_parameters_(
            detail::pc_begin(parameters),
            detail::pc_distance(detail::pc_begin(parameters), detail::pc_end(parameters)),
            detail::pc_budget_ms(timeout));
    }

    /// Set all of `parameters` or none.
    template <typename TimeoutT = long long>
    SetParametersAtomicallyResult
    set_parameters_atomically(::std::initializer_list<Parameter> parameters,
                              TimeoutT timeout = TimeoutT(-1)) {
        return set_atomically_(parameters.begin(), parameters.size(),
                               detail::pc_budget_ms(timeout));
    }
    /// The same, for any range or array of `rclcpp::Parameter`.
    template <typename R, typename TimeoutT = long long>
    SetParametersAtomicallyResult set_parameters_atomically(const R& parameters,
                                                            TimeoutT timeout = TimeoutT(-1)) {
        return set_atomically_(
            detail::pc_begin(parameters),
            detail::pc_distance(detail::pc_begin(parameters), detail::pc_end(parameters)),
            detail::pc_budget_ms(timeout));
    }

    /// The names under `prefixes`, `depth` levels deep (0: every level).
    template <typename E, typename TimeoutT = long long>
    ListParametersResult list_parameters(::std::initializer_list<E> prefixes, uint64_t depth,
                                         TimeoutT timeout = TimeoutT(-1)) {
        return list_parameters_(prefixes.begin(), prefixes.end(), depth,
                                detail::pc_budget_ms(timeout));
    }
    /// The same, for any range or array of prefixes.
    template <typename R, typename TimeoutT = long long>
    ListParametersResult list_parameters(const R& prefixes, uint64_t depth,
                                         TimeoutT timeout = TimeoutT(-1)) {
        return list_parameters_(detail::pc_begin(prefixes), detail::pc_end(prefixes), depth,
                                detail::pc_budget_ms(timeout));
    }

    /// The type of each of `names`, in order.
    template <typename E, typename TimeoutT = long long>
    ParameterTypeList get_parameter_types(::std::initializer_list<E> names,
                                          TimeoutT timeout = TimeoutT(-1)) {
        return get_types_(names.begin(), names.end(), detail::pc_budget_ms(timeout));
    }
    /// The same, for any range or array of names.
    template <typename R, typename TimeoutT = long long>
    ParameterTypeList get_parameter_types(const R& names, TimeoutT timeout = TimeoutT(-1)) {
        return get_types_(detail::pc_begin(names), detail::pc_end(names),
                          detail::pc_budget_ms(timeout));
    }

    /// The descriptor of each of `names`, in order.
    template <typename E, typename TimeoutT = long long>
    ParameterDescriptorList describe_parameters(::std::initializer_list<E> names,
                                                TimeoutT timeout = TimeoutT(-1)) {
        return describe_(names.begin(), names.end(), detail::pc_budget_ms(timeout));
    }
    /// The same, for any range or array of names.
    template <typename R, typename TimeoutT = long long>
    ParameterDescriptorList describe_parameters(const R& names, TimeoutT timeout = TimeoutT(-1)) {
        return describe_(detail::pc_begin(names), detail::pc_end(names),
                         detail::pc_budget_ms(timeout));
    }

  private:
    template <typename It> ParameterDescriptorList describe_(It first, It last, int64_t budget_ms) {
        ParameterDescriptorList out;
        detail::PcNames names;
        if (!names.assign(first, last) || !core_.may_block() ||
            !detail::pc_send_names(core_, NROS_CPP_PARAM_SERVICE_DESCRIBE, names)) {
            return out;
        }
        if (!core_.await(NROS_CPP_PARAM_SERVICE_DESCRIBE, budget_ms, out.reply_) ||
            !out.reply_.settle(NROS_CPP_PARAM_SERVICE_DESCRIBE, names.count())) {
            out.reply_.clear();
        }
        return out;
    }

    template <typename It> ParameterList get_parameters_(It first, It last, int64_t budget_ms) {
        ParameterList out;
        if (!out.names_.assign(first, last) || !core_.may_block() ||
            !detail::pc_send_names(core_, NROS_CPP_PARAM_SERVICE_GET, out.names_)) {
            return ParameterList();
        }
        if (!core_.await(NROS_CPP_PARAM_SERVICE_GET, budget_ms, out.reply_) ||
            !out.reply_.settle(NROS_CPP_PARAM_SERVICE_GET, out.names_.count())) {
            out.reply_.clear();
        }
        return out;
    }

    template <typename T> T get_parameter_(detail::PcText name, const T* fallback) {
        const detail::PcText* p = &name;
        const ParameterList list = get_parameters_(p, p + 1, -1);
        Parameter value;
        if (!list.fill(0, value) || value.get_type() == PARAMETER_NOT_SET) {
            return fallback != nullptr ? *fallback : T();
        }
        return value.template get_value<T>();
    }

    template <typename It>
    SetParametersResults set_parameters_(It first, ::size_t n, int64_t budget_ms) {
        SetParametersResults out;
        if (!core_.may_block() || !detail::pc_send_set(core_, false, first, n)) return out;
        if (!core_.await(NROS_CPP_PARAM_SERVICE_SET, budget_ms, out.reply_) ||
            !out.reply_.settle(NROS_CPP_PARAM_SERVICE_SET, n)) {
            out.reply_.clear();
        }
        return out;
    }

    template <typename It>
    SetParametersAtomicallyResult set_atomically_(It first, ::size_t n, int64_t budget_ms) {
        SetParametersAtomicallyResult out;
        if (!core_.may_block() || !detail::pc_send_set(core_, true, first, n)) return out;
        detail::PcReply reply;
        if (core_.await(NROS_CPP_PARAM_SERVICE_SET_ATOMICALLY, budget_ms, reply)) out.settle(reply);
        return out;
    }

    template <typename It>
    ListParametersResult list_parameters_(It first, It last, uint64_t depth, int64_t budget_ms) {
        ListParametersResult out;
        detail::PcNames prefixes;
        if (!prefixes.assign(first, last) || !core_.may_block() ||
            !detail::pc_send_list(core_, prefixes, depth)) {
            return out;
        }
        if (core_.await(NROS_CPP_PARAM_SERVICE_LIST, budget_ms, out.reply_)) out.settle();
        return out;
    }

    template <typename It> ParameterTypeList get_types_(It first, It last, int64_t budget_ms) {
        ParameterTypeList out;
        detail::PcNames names;
        if (!names.assign(first, last) || !core_.may_block() ||
            !detail::pc_send_names(core_, NROS_CPP_PARAM_SERVICE_GET_TYPES, names)) {
            return out;
        }
        if (!core_.await(NROS_CPP_PARAM_SERVICE_GET_TYPES, budget_ms, out.reply_) ||
            !out.reply_.settle(NROS_CPP_PARAM_SERVICE_GET_TYPES, names.count())) {
            out.reply_.clear();
        }
        return out;
    }

    detail::PcCore core_;
};

// ---------------------------------------------------------------------------
// AsyncParametersClient
// ---------------------------------------------------------------------------

namespace detail {
struct PcAsyncCore;
} // namespace detail

#if defined(NROS_CPP_HAS_SHARED_PTR) // hosted-family: shared-ptr-interop

namespace detail {

/// One request in flight, shared by every copy of the future it returned.
/// The pump cell is the first member so a `shared_ptr<PumpCell>` can alias it.
#if defined(NROS_CPP_HAS_STD_PROMISE) // hosted-family: shared-future-interop
template <typename T> struct PcRequest {
    PumpCell cell;
    ::std::promise<T> promise;
    bool settled = false;
    PumpCell& pump_cell() { return cell; }
    void settle(T&& v) {
        if (settled) return;
        settled = true;
        promise.set_value(static_cast<T&&>(v));
    }
};
template <typename T> using PcFuture = DrivenSharedFuture<T>;
template <typename T> inline PcFuture<T> pc_future(const ::std::shared_ptr<PcRequest<T>>& st) {
    return PcFuture<T>(st->promise.get_future().share(),
                       ::std::shared_ptr<PumpCell>(st, &st->cell));
}
#else
template <typename T> struct PcRequest {
    SharedSlot<T> slot;
    PumpCell& pump_cell() { return slot.cell; }
    void settle(T&& v) {
        if (slot.settled) return;
        slot.value = static_cast<T&&>(v);
        slot.settled = true;
    }
};
template <typename T> using PcFuture = PumpedSharedFuture<T>;
template <typename T> inline PcFuture<T> pc_future(const ::std::shared_ptr<PcRequest<T>>& st) {
    return PcFuture<T>(::std::shared_ptr<SharedSlot<T>>(st, &st->slot));
}
#endif

/// What an `AsyncParametersClient` owns, on the heap so a timer and every
/// future can name it while the client object moves: the client, one waiting
/// request per service (what settles it from a reply, and what settles it
/// empty), and the timer that runs callbacks.
struct PcAsyncCore {
    PcCore core;
    ::std::function<void(const PcReply&)> on_reply[6];
    ::std::function<void()> on_drop[6];
    ::size_t callbacks = 0;
    ::size_t timer_id = 0;
    bool timer_live = false;
    bool armed = false;

    PcAsyncCore() {}
    PcAsyncCore(const PcAsyncCore&) = delete;
    PcAsyncCore& operator=(const PcAsyncCore&) = delete;
    ~PcAsyncCore() {
        for (uint8_t s = 0; s < 6; ++s)
            drop(s);
        if (timer_live) (void)nros_cpp_timer_release(core.executor(), timer_id);
    }

    /// Settle service `s`'s waiting request empty, if there is one.
    void drop(uint8_t s) {
        ::std::function<void()> f = static_cast<::std::function<void()>&&>(on_drop[s]);
        on_reply[s] = nullptr;
        on_drop[s] = nullptr;
        if (f) f();
    }

    /// One pass: take every reply that has come and settle its request.
    static void pump(void* ctx) {
        PcAsyncCore* c = static_cast<PcAsyncCore*>(ctx);
        for (uint8_t s = 0; s < 6; ++s) {
            if (!c->on_reply[s]) continue;
            ::std::unique_ptr<PcReply> reply(new PcReply());
            bool taken = false;
            if (nros_cpp_parameter_client_take(c->core.storage(), s, reply->bytes,
                                               sizeof(reply->bytes), &reply->len,
                                               &taken) != NROS_CPP_RET_OK) {
                c->drop(s);
            } else if (taken) {
                ::std::function<void(const PcReply&)> f =
                    static_cast<::std::function<void(const PcReply&)>&&>(c->on_reply[s]);
                c->on_reply[s] = nullptr;
                c->on_drop[s] = nullptr;
                f(*reply);
            }
        }
        if (c->callbacks == 0 && c->armed) {
            (void)nros_cpp_timer_cancel(c->core.executor(), c->timer_id);
            c->armed = false;
        }
    }

    /// Make the callback timer fire: create it once, restart it after it was
    /// cancelled for want of a callback.
    void arm() {
        if (armed) return;
        if (!timer_live) {
            if (nros_cpp_timer_create(core.executor(), 1, &PcAsyncCore::pump, this, &timer_id) !=
                0) {
                return;
            }
            timer_live = true;
        } else if (nros_cpp_timer_reset(core.executor(), timer_id) != 0) {
            return;
        }
        armed = true;
    }
};

/// A callback nobody gave.
struct PcNoCallback {};

} // namespace detail

#endif // NROS_CPP_HAS_SHARED_PTR

/// `rclcpp::AsyncParametersClient`: the calls of `SyncParametersClient`,
/// each returning a shared future whose `wait_for` / `get` drive the
/// executor, and taking an optional callback run with that future once the
/// reply is in.
///
/// One request per service is in flight at a time: a second call on the same
/// service before the first is answered returns an invalid future (`valid()`
/// false) and runs no callback.
///
/// The type exists on every target with one layout (its state is behind one
/// pointer); its calls need a `std::shared_ptr` for the shared future, so a
/// freestanding build refuses to construct one and names
/// `SyncParametersClient`.
class AsyncParametersClient {
  public:
#if !defined(NROS_CPP_HAS_SHARED_PTR) // hosted-family: shared-ptr-interop
    /// **REFUSED** freestanding: the shared future lives behind a
    /// `std::shared_ptr`.
    template <typename NodeLike, typename... A>
    explicit AsyncParametersClient(const NodeLike& /*node*/, const A&... /*name*/) : c_(nullptr) {
        static_assert(detail::refuse<NodeLike>::value,
                      NROS_RCLCPP_REFUSE_ASYNC_PARAMETERS_CLIENT_FREESTANDING);
    }
    AsyncParametersClient(const AsyncParametersClient&) = delete;
    AsyncParametersClient& operator=(const AsyncParametersClient&) = delete;
    /// Never true here: no constructor compiles.
    bool is_valid() const { return c_ != nullptr; }
#else
    using SharedPtr = ::std::shared_ptr<AsyncParametersClient>;
    /// The future each call returns.
    template <typename T> using SharedFuture = detail::PcFuture<T>;

    /// As `SyncParametersClient`'s constructor.
    template <typename NodeLike>
    explicit AsyncParametersClient(const NodeLike& node, const char* remote_node_name = "")
        : c_(new detail::PcAsyncCore()) {
        (void)detail::pc_open(c_->core, detail::pc_node(node), remote_node_name);
    }
    /// The same, with a name that has `c_str()` (`std::string`).
    template <typename NodeLike, typename S,
              typename ::rclcpp::tr::enable_if<detail::pv_has_c_str<S>::value, int>::type = 0>
    AsyncParametersClient(const NodeLike& node, const S& remote_node_name)
        : c_(new detail::PcAsyncCore()) {
        (void)detail::pc_open(c_->core, detail::pc_node(node), remote_node_name.c_str());
    }
    AsyncParametersClient(const AsyncParametersClient&) = delete;
    AsyncParametersClient& operator=(const AsyncParametersClient&) = delete;
    /// Every future still waiting settles empty; no callback runs.
    ~AsyncParametersClient() { delete c_; }

    /// Whether the client was created; see `SyncParametersClient::is_valid`.
    bool is_valid() const { return c_->core.live(); }
    /// All six of the remote node's parameter services are matched.
    bool service_is_ready() { return c_->core.services_ready(); }
    /// As `SyncParametersClient::wait_for_service`.
    template <typename TimeoutT> bool wait_for_service(TimeoutT timeout) {
        return c_->core.wait_for_service(detail::pc_budget_ms(timeout));
    }
    /// **REFUSED** — `wait_for_service()` with no budget.
    template <typename T = void> bool wait_for_service() {
        static_assert(detail::refuse<T>::value, NROS_RCLCPP_REFUSE_UNBOUNDED_WAIT);
        return false;
    }

    /// The values of `names`, in order.
    template <typename E, typename CallbackT = detail::PcNoCallback>
    SharedFuture<ParameterList> get_parameters(::std::initializer_list<E> names,
                                               CallbackT callback = CallbackT()) {
        return get_parameters_(names.begin(), names.end(), callback);
    }
    /// The same, for any range or array of names.
    template <typename R, typename CallbackT = detail::PcNoCallback>
    SharedFuture<ParameterList> get_parameters(const R& names, CallbackT callback = CallbackT()) {
        return get_parameters_(detail::pc_begin(names), detail::pc_end(names), callback);
    }

    /// Set each of `parameters` on its own.
    template <typename CallbackT = detail::PcNoCallback>
    SharedFuture<SetParametersResults> set_parameters(::std::initializer_list<Parameter> parameters,
                                                      CallbackT callback = CallbackT()) {
        return set_<SetParametersResults>(false, parameters.begin(), parameters.size(), callback);
    }
    /// The same, for any range or array of `rclcpp::Parameter`.
    template <typename R, typename CallbackT = detail::PcNoCallback>
    SharedFuture<SetParametersResults> set_parameters(const R& parameters,
                                                      CallbackT callback = CallbackT()) {
        return set_<SetParametersResults>(
            false, detail::pc_begin(parameters),
            detail::pc_distance(detail::pc_begin(parameters), detail::pc_end(parameters)),
            callback);
    }

    /// Set all of `parameters` or none.
    template <typename CallbackT = detail::PcNoCallback>
    SharedFuture<SetParametersAtomicallyResult>
    set_parameters_atomically(::std::initializer_list<Parameter> parameters,
                              CallbackT callback = CallbackT()) {
        return set_<SetParametersAtomicallyResult>(true, parameters.begin(), parameters.size(),
                                                   callback);
    }
    /// The same, for any range or array of `rclcpp::Parameter`.
    template <typename R, typename CallbackT = detail::PcNoCallback>
    SharedFuture<SetParametersAtomicallyResult>
    set_parameters_atomically(const R& parameters, CallbackT callback = CallbackT()) {
        return set_<SetParametersAtomicallyResult>(
            true, detail::pc_begin(parameters),
            detail::pc_distance(detail::pc_begin(parameters), detail::pc_end(parameters)),
            callback);
    }

    /// The names under `prefixes`, `depth` levels deep (0: every level).
    template <typename E, typename CallbackT = detail::PcNoCallback>
    SharedFuture<ListParametersResult> list_parameters(::std::initializer_list<E> prefixes,
                                                       uint64_t depth,
                                                       CallbackT callback = CallbackT()) {
        return list_(prefixes.begin(), prefixes.end(), depth, callback);
    }
    /// The same, for any range or array of prefixes.
    template <typename R, typename CallbackT = detail::PcNoCallback>
    SharedFuture<ListParametersResult> list_parameters(const R& prefixes, uint64_t depth,
                                                       CallbackT callback = CallbackT()) {
        return list_(detail::pc_begin(prefixes), detail::pc_end(prefixes), depth, callback);
    }

    /// The type of each of `names`, in order.
    template <typename E, typename CallbackT = detail::PcNoCallback>
    SharedFuture<ParameterTypeList> get_parameter_types(::std::initializer_list<E> names,
                                                        CallbackT callback = CallbackT()) {
        return types_(names.begin(), names.end(), callback);
    }
    /// The same, for any range or array of names.
    template <typename R, typename CallbackT = detail::PcNoCallback>
    SharedFuture<ParameterTypeList> get_parameter_types(const R& names,
                                                        CallbackT callback = CallbackT()) {
        return types_(detail::pc_begin(names), detail::pc_end(names), callback);
    }

    /// The descriptor of each of `names`, in order.
    template <typename E, typename CallbackT = detail::PcNoCallback>
    SharedFuture<ParameterDescriptorList> describe_parameters(::std::initializer_list<E> names,
                                                              CallbackT callback = CallbackT()) {
        return describe_(names.begin(), names.end(), callback);
    }
    /// The same, for any range or array of names.
    template <typename R, typename CallbackT = detail::PcNoCallback>
    SharedFuture<ParameterDescriptorList> describe_parameters(const R& names,
                                                              CallbackT callback = CallbackT()) {
        return describe_(detail::pc_begin(names), detail::pc_end(names), callback);
    }

  private:
    template <typename It, typename CallbackT>
    SharedFuture<ParameterDescriptorList> describe_(It first, It last, CallbackT callback) {
        ::std::unique_ptr<detail::PcNames> names(new detail::PcNames());
        if (!names->assign(first, last) ||
            !detail::pc_send_names(c_->core, NROS_CPP_PARAM_SERVICE_DESCRIBE, *names)) {
            return SharedFuture<ParameterDescriptorList>();
        }
        const ::size_t n = names->count();
        return wait_<ParameterDescriptorList>(
            NROS_CPP_PARAM_SERVICE_DESCRIBE,
            [n](const detail::PcReply& r, ParameterDescriptorList& out) {
                out.reply_ = r;
                if (!out.reply_.settle(NROS_CPP_PARAM_SERVICE_DESCRIBE, n)) out.reply_.clear();
            },
            callback);
    }

    template <typename T>
    static ::std::function<void(SharedFuture<T>)> callback_of(detail::PcNoCallback) {
        return nullptr;
    }
    template <typename T, typename F>
    static ::std::function<void(SharedFuture<T>)> callback_of(F f) {
        return ::std::function<void(SharedFuture<T>)>(f);
    }

    /// Register the request just sent on `code`: `read` builds its value from
    /// the reply; an empty value settles it when the reply can never come.
    template <typename T, typename Read, typename CallbackT>
    SharedFuture<T> wait_(uint8_t code, Read read, CallbackT callback) {
        ::std::shared_ptr<detail::PcRequest<T>> st = ::std::make_shared<detail::PcRequest<T>>();
        st->pump_cell().fn = &detail::PcAsyncCore::pump;
        st->pump_cell().ctx = c_;
        st->pump_cell().executor = c_->core.executor();
        const SharedFuture<T> future = detail::pc_future(st);
        detail::PcAsyncCore* core = c_;
        const ::std::function<void(SharedFuture<T>)> cb = callback_of<T>(callback);
        const bool has_cb = static_cast<bool>(cb);
        if (has_cb) {
            ++core->callbacks;
            core->arm();
        }
        core->on_reply[code] = [st, read, future, cb, core](const detail::PcReply& r) {
            ::std::unique_ptr<T> v(new T());
            read(r, *v);
            st->settle(static_cast<T&&>(*v));
            if (cb) {
                --core->callbacks;
                cb(future);
            }
        };
        core->on_drop[code] = [st, core, has_cb]() {
            // The client is going, or the reply was refused: settle empty, so
            // no copy of the future waits forever, and run no callback.
            st->pump_cell().ctx = nullptr;
            st->settle(T());
            if (has_cb) --core->callbacks;
        };
        detail::PcAsyncCore::pump(core); // a reply already in settles now
        return future;
    }

    template <typename It, typename CallbackT>
    SharedFuture<ParameterList> get_parameters_(It first, It last, CallbackT callback) {
        ::std::shared_ptr<detail::PcNames> names = ::std::make_shared<detail::PcNames>();
        if (!names->assign(first, last) ||
            !detail::pc_send_names(c_->core, NROS_CPP_PARAM_SERVICE_GET, *names)) {
            return SharedFuture<ParameterList>();
        }
        return wait_<ParameterList>(
            NROS_CPP_PARAM_SERVICE_GET,
            [names](const detail::PcReply& r, ParameterList& out) {
                out.reply_ = r;
                out.names_ = *names;
                if (!out.reply_.settle(NROS_CPP_PARAM_SERVICE_GET, names->count())) {
                    out.reply_.clear();
                }
            },
            callback);
    }

    static void read_set(const detail::PcReply& r, ::size_t n, SetParametersResults& out) {
        out.reply_ = r;
        if (!out.reply_.settle(NROS_CPP_PARAM_SERVICE_SET, n)) out.reply_.clear();
    }
    static void read_set(const detail::PcReply& r, ::size_t, SetParametersAtomicallyResult& out) {
        out.settle(r);
    }

    template <typename T, typename It, typename CallbackT>
    SharedFuture<T> set_(bool atomically, It first, ::size_t n, CallbackT callback) {
        if (!detail::pc_send_set(c_->core, atomically, first, n)) return SharedFuture<T>();
        return wait_<T>(
            atomically ? NROS_CPP_PARAM_SERVICE_SET_ATOMICALLY : NROS_CPP_PARAM_SERVICE_SET,
            [n](const detail::PcReply& r, T& out) { read_set(r, n, out); }, callback);
    }

    template <typename It, typename CallbackT>
    SharedFuture<ListParametersResult> list_(It first, It last, uint64_t depth,
                                             CallbackT callback) {
        ::std::unique_ptr<detail::PcNames> prefixes(new detail::PcNames());
        if (!prefixes->assign(first, last) || !detail::pc_send_list(c_->core, *prefixes, depth)) {
            return SharedFuture<ListParametersResult>();
        }
        return wait_<ListParametersResult>(
            NROS_CPP_PARAM_SERVICE_LIST,
            [](const detail::PcReply& r, ListParametersResult& out) {
                out.reply_ = r;
                out.settle();
            },
            callback);
    }

    template <typename It, typename CallbackT>
    SharedFuture<ParameterTypeList> types_(It first, It last, CallbackT callback) {
        ::std::unique_ptr<detail::PcNames> names(new detail::PcNames());
        if (!names->assign(first, last) ||
            !detail::pc_send_names(c_->core, NROS_CPP_PARAM_SERVICE_GET_TYPES, *names)) {
            return SharedFuture<ParameterTypeList>();
        }
        const ::size_t n = names->count();
        return wait_<ParameterTypeList>(
            NROS_CPP_PARAM_SERVICE_GET_TYPES,
            [n](const detail::PcReply& r, ParameterTypeList& out) {
                out.reply_ = r;
                if (!out.reply_.settle(NROS_CPP_PARAM_SERVICE_GET_TYPES, n)) out.reply_.clear();
            },
            callback);
    }

#endif // NROS_CPP_HAS_SHARED_PTR

  private:
    detail::PcAsyncCore* c_;
};

} // namespace rclcpp

#else // !NROS_HAS_PARAM_CLIENT

namespace rclcpp {

/// `rclcpp::SyncParametersClient` on an image that did not declare the
/// `parameter_client` capability. The NAME exists, so a header that mentions
/// it in code nobody calls still parses (Autoware's
/// `autoware_utils_rclcpp/parameter.hpp` has such a function), and every
/// member is a template whose body is a dependent `static_assert`, so any
/// code that constructs one or calls a member fails to BUILD, naming the
/// declaration to add. It never compiles into something that answers empty.
class SyncParametersClient {
  public:
    template <typename NodeT, typename NameT>
    SyncParametersClient(NodeT* /*node*/, const NameT& /*remote_node_name*/) {
        static_assert(detail::refuse<NodeT>::value, NROS_RCLCPP_REFUSE_PARAMETERS_CLIENT);
    }

    template <typename Rep, typename Period, template <typename, typename> class DurationT>
    bool wait_for_service(DurationT<Rep, Period> /*timeout*/) {
        static_assert(detail::refuse<Rep>::value, NROS_RCLCPP_REFUSE_PARAMETERS_CLIENT);
        return false;
    }

    template <typename NameT> bool has_parameter(const NameT& /*name*/) {
        static_assert(detail::refuse<NameT>::value, NROS_RCLCPP_REFUSE_PARAMETERS_CLIENT);
        return false;
    }

    template <typename T, typename NameT> T get_parameter(const NameT& /*name*/) {
        static_assert(detail::refuse<T>::value, NROS_RCLCPP_REFUSE_PARAMETERS_CLIENT);
        return T();
    }

    template <typename T, typename NameT> T get_parameter(const NameT& /*name*/, const T& value) {
        static_assert(detail::refuse<T>::value, NROS_RCLCPP_REFUSE_PARAMETERS_CLIENT);
        return value;
    }
};

/// `rclcpp::AsyncParametersClient` without the capability: as above.
class AsyncParametersClient {
  public:
    template <typename NodeT, typename NameT>
    AsyncParametersClient(NodeT* /*node*/, const NameT& /*remote_node_name*/) {
        static_assert(detail::refuse<NodeT>::value, NROS_RCLCPP_REFUSE_PARAMETERS_CLIENT);
    }
};

} // namespace rclcpp

#endif // NROS_HAS_PARAM_CLIENT

#endif // NROS_RCLCPP_PARAMETER_CLIENT_HPP
