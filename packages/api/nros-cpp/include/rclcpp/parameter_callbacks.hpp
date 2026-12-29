// nros-cpp: set-parameter callbacks
// Freestanding C++ — no exceptions, no STL required

/**
 * @file parameter_callbacks.hpp
 * @ingroup grp_params
 * @brief `rclcpp::ParameterSpan` and the registry behind
 *        `Node::add_on_set_parameters_callback`.
 *
 * An on-set callback is stored INLINE in a slot of a static registry of
 * `NROS_CPP_PARAMS_MAX_SET_CALLBACKS` slots, and is invoked with a
 * `const rclcpp::ParameterSpan&` over the proposed writes: one for a plain
 * set, the whole batch for an atomic one, as upstream. It returns anything
 * with a `successful` member (upstream's `SetParametersResult`); a `reason`
 * with `c_str()`, or a character array, reaches the `~/set_parameters` reply.
 *
 * REGISTRATION MAY ALLOCATE, DISPATCH NEVER DOES. A callback written over a
 * container (`const std::vector<rclcpp::Parameter>&`) gets ONE container of
 * that type per slot, built and reserved at registration to
 * `NROS_CPP_PARAMS_CALLBACK_BATCH` parameters, and each call clears and
 * refills it within that capacity. A callback written over `const auto&`
 * takes the span directly and keeps no container. The span itself is one
 * shared array of `NROS_CPP_PARAMS_CALLBACK_BATCH` parameters per image,
 * contiguous because a span hands out `const Parameter*` iterators: a byte
 * arena cannot serve it. Callbacks are dispatched one at a time by the
 * executor, so one array serves every slot.
 *
 * The bound, stated: slots x (inline callable + reserved container header),
 * plus `NROS_CPP_PARAMS_CALLBACK_BATCH x sizeof(rclcpp::Parameter)` for the
 * span, plus that much heap per container callback, taken at registration.
 * An atomic set of more parameters than the batch bound, on a node with a
 * callback, is refused whole, and the reply names the knob.
 */

#ifndef NROS_RCLCPP_PARAMETER_CALLBACKS_HPP
#define NROS_RCLCPP_PARAMETER_CALLBACKS_HPP

#include <stddef.h>
#include <stdint.h>

#include "rclcpp/detail/nros_cpp_config_generated.h"
#include "rclcpp/detail/nros_cpp_ffi.h"
#include "rclcpp/detail/std_detect.hpp"
#include "rclcpp/detail/traits.hpp"
#include "rclcpp/detail/callback_capacity.hpp"
#include "rclcpp/parameter_value.hpp"

// Placement new without `<new>`, which a freestanding libcpp may not have.
namespace rclcpp {
namespace detail {
struct OnSetSlotTag {};
inline void on_set_copy_reason(const char* text, ::size_t len, char* out, ::size_t cap);
} // namespace detail
} // namespace rclcpp
inline void* operator new(size_t, void* p, ::rclcpp::detail::OnSetSlotTag) noexcept {
    return p;
}
inline void operator delete(void*, void*, ::rclcpp::detail::OnSetSlotTag) noexcept {}

namespace rclcpp {

/// A read-only view of the parameters one on-set callback call is handed:
/// a pointer and a count. Range-for, `size()`, `operator[]` and `data()`
/// work everywhere; it names no `std` type.
class ParameterSpan {
  public:
    using value_type = Parameter;
    using const_iterator = const Parameter*;
    using iterator = const Parameter*;

    constexpr ParameterSpan() : data_(nullptr), size_(0) {}
    constexpr ParameterSpan(const Parameter* data, ::size_t size) : data_(data), size_(size) {}

    ::size_t size() const { return size_; }
    bool empty() const { return size_ == 0; }
    const Parameter& operator[](::size_t i) const { return data_[i]; }
    const Parameter* data() const { return data_; }
    const Parameter* begin() const { return data_; }
    const Parameter* end() const { return data_ + size_; }
    const Parameter& front() const { return data_[0]; }
    const Parameter& back() const { return data_[size_ - 1]; }

  private:
    const Parameter* data_;
    ::size_t size_;
};

/// The proposed writes a pre-set callback is handed, editable: change a
/// parameter in place, append (`push_back`), remove (`erase`, `pop_back`,
/// `clear`). It holds the batch plus `NROS_CPP_PARAMS_PRESET_EXTRA` more; an
/// append past that fails, and the whole set is refused with a reason. It
/// names no std type and allocates nothing.
class ParameterEditList {
  public:
    using value_type = Parameter;
    using iterator = Parameter*;
    using const_iterator = const Parameter*;

    ParameterEditList(Parameter* data, ::size_t& size, ::size_t capacity, bool& overflowed)
        : data_(data), size_(&size), capacity_(capacity), overflowed_(&overflowed) {}

    ::size_t size() const { return *size_; }
    ::size_t capacity() const { return capacity_; }
    bool empty() const { return *size_ == 0; }
    Parameter& operator[](::size_t i) { return data_[i]; }
    const Parameter& operator[](::size_t i) const { return data_[i]; }
    Parameter* data() { return data_; }
    const Parameter* data() const { return data_; }
    Parameter* begin() { return data_; }
    Parameter* end() { return data_ + *size_; }
    const Parameter* begin() const { return data_; }
    const Parameter* end() const { return data_ + *size_; }
    Parameter& front() { return data_[0]; }
    Parameter& back() { return data_[*size_ - 1]; }

    /// Append `p`; past the capacity nothing is appended and the set is
    /// refused.
    void push_back(const Parameter& p) {
        if (*size_ >= capacity_) {
            *overflowed_ = true;
            return;
        }
        data_[(*size_)++] = p;
    }
    void pop_back() {
        if (*size_ > 0) --*size_;
    }
    void clear() { *size_ = 0; }
    /// Remove the parameter at `pos`; returns the position after it.
    Parameter* erase(Parameter* pos) {
        for (Parameter* p = pos; p + 1 < end(); ++p) {
            *p = *(p + 1);
        }
        if (*size_ > 0) --*size_;
        return pos;
    }

  private:
    Parameter* data_;
    ::size_t* size_;
    ::size_t capacity_;
    bool* overflowed_;
};

namespace node_interfaces {

/// One slot of the on-set callback registry, and what
/// `add_on_set_parameters_callback(f)` hands back a handle to.
///
/// `SharedPtr` is a reference-counted handle to the slot: copies share it,
/// and when the last one goes the callback unregisters, as upstream's last
/// `shared_ptr` does. `remove_on_set_parameters_callback(handle.get())`
/// unregisters early. The slot names its node by the node's FFI handle, so a
/// handle must not outlive its node; a member of the node's own subclass
/// does not (members are destroyed before the base), which is how upstream
/// code holds one.
class OnSetParametersCallbackHandle {
  public:
    class SharedPtr;
    using WeakPtr = SharedPtr;

    constexpr OnSetParametersCallbackHandle()
        : node_(nullptr), invoke_(nullptr), destroy_(nullptr), refs_(0), token_(0), in_use_(false),
          registered_(false), kind_(0), callable_(), container_() {}
    OnSetParametersCallbackHandle(const OnSetParametersCallbackHandle&) = delete;
    OnSetParametersCallbackHandle& operator=(const OnSetParametersCallbackHandle&) = delete;

    /// Whether the callback is still registered with its node's store.
    bool registered() const { return registered_; }

    /// Unregister and destroy the callback; idempotent. The slot itself is
    /// freed when the last handle goes.
    void unregister() {
        if (registered_) {
            (void)nros_cpp_node_remove_on_set_params_callback(node_, token_);
            registered_ = false;
        }
        if (destroy_ != nullptr) {
            destroy_(*this);
            destroy_ = nullptr;
        }
        invoke_ = nullptr;
    }

  private:
    friend struct OnSetRegistryAccess;

    union MaxAlign {
        long long a;
        double b;
        void* c;
        void (*d)();
    };
    struct alignas(MaxAlign) Storage {
        unsigned char bytes[NROS_CPP_CALLBACK_CAPACITY];
    };
    /// A container header (`std::vector` is three pointers).
    struct alignas(MaxAlign) ContainerStorage {
        unsigned char bytes[4 * sizeof(void*)];
    };

    using Invoke = bool (*)(OnSetParametersCallbackHandle&, const ParameterSpan&, char*, ::size_t);
    using Destroy = void (*)(OnSetParametersCallbackHandle&);

    const nros_cpp_node_t* node_;
    Invoke invoke_;
    Destroy destroy_;
    int refs_;
    uint16_t token_;
    bool in_use_;
    bool registered_;
    /// What the slot holds: an on-set, a pre-set or a post-set callback.
    uint8_t kind_;
    Storage callable_;
    ContainerStorage container_;
};

/// The handle `add_on_set_parameters_callback(f)` returns: reference-counted,
/// copyable, and empty (`nullptr`) when no slot was free.
class OnSetParametersCallbackHandle::SharedPtr {
  public:
    using element_type = OnSetParametersCallbackHandle;

    SharedPtr() : slot_(nullptr) {}
    SharedPtr(decltype(nullptr)) : slot_(nullptr) {}
    SharedPtr(const SharedPtr& other) : slot_(other.slot_) { retain(); }
    SharedPtr(SharedPtr&& other) : slot_(other.slot_) { other.slot_ = nullptr; }
    SharedPtr& operator=(const SharedPtr& other) {
        SharedPtr copy(other);
        swap(copy);
        return *this;
    }
    SharedPtr& operator=(SharedPtr&& other) {
        SharedPtr taken(static_cast<SharedPtr&&>(other));
        swap(taken);
        return *this;
    }
    SharedPtr& operator=(decltype(nullptr)) {
        reset();
        return *this;
    }
    ~SharedPtr() { reset(); }

    /// Drop this handle; the callback unregisters if it was the last one.
    void reset();
    void swap(SharedPtr& other) {
        OnSetParametersCallbackHandle* s = slot_;
        slot_ = other.slot_;
        other.slot_ = s;
    }
    OnSetParametersCallbackHandle* get() const { return slot_; }
    OnSetParametersCallbackHandle* operator->() const { return slot_; }
    OnSetParametersCallbackHandle& operator*() const { return *slot_; }
    explicit operator bool() const { return slot_ != nullptr; }
    friend bool operator==(const SharedPtr& a, decltype(nullptr)) { return a.slot_ == nullptr; }
    friend bool operator!=(const SharedPtr& a, decltype(nullptr)) { return a.slot_ != nullptr; }
    friend bool operator==(const SharedPtr& a, const SharedPtr& b) { return a.slot_ == b.slot_; }
    friend bool operator!=(const SharedPtr& a, const SharedPtr& b) { return a.slot_ != b.slot_; }

  private:
    friend struct OnSetRegistryAccess;
    /// Adopt a slot whose count is already 1.
    struct Adopt {};
    SharedPtr(OnSetParametersCallbackHandle* slot, Adopt) : slot_(slot) {}
    void retain();

    OnSetParametersCallbackHandle* slot_;
};

/// The registry: its slots, and the span's shared storage.
struct OnSetRegistryAccess {
    enum Kind : uint8_t { ON_SET = 0, PRE_SET = 1, POST_SET = 2 };

    struct Registry {
        OnSetParametersCallbackHandle slots[NROS_CPP_PARAMS_MAX_SET_CALLBACKS];
    };

    static Registry& registry() {
        static Registry r;
        return r;
    }

    /// `N` parameters of raw storage, constructed at first use: a static of a
    /// type with a non-trivial constructor would need a guard on every
    /// target. One per use, so an image pays only for what it registers.
    template <::size_t N, int Tag> struct ParameterArrayStore {
        alignas(Parameter) unsigned char bytes[N * sizeof(Parameter)] = {};
        bool ready = false;
        Parameter* get() {
            Parameter* p = reinterpret_cast<Parameter*>(bytes);
            if (!ready) {
                for (::size_t i = 0; i < N; ++i) {
                    new (static_cast<void*>(p + i), ::rclcpp::detail::OnSetSlotTag{}) Parameter();
                }
                ready = true;
            }
            return p;
        }
    };

    /// The shared span the on-set and post-set callbacks are handed.
    static Parameter* span_storage() {
        static ParameterArrayStore<NROS_CPP_PARAMS_CALLBACK_BATCH, 0> s;
        return s.get();
    }

    static constexpr ::size_t edit_capacity =
        NROS_CPP_PARAMS_CALLBACK_BATCH + NROS_CPP_PARAMS_PRESET_EXTRA;

    /// The pre-set callbacks' shared edit list: the batch, edited in place by
    /// each callback in turn, then handed back to the store.
    struct EditState {
        ::size_t size = 0;
        ::size_t proposed = 0;
        unsigned long fingerprint = 0;
        bool overflowed = false;
    };
    static Parameter* edit_storage() {
        static ParameterArrayStore<edit_capacity, 1> s;
        return s.get();
    }
    static EditState& edit_state() {
        static EditState e;
        return e;
    }

    /// A byte fingerprint of the edit list, which says whether any callback
    /// changed it: an untouched batch keeps the proposed path.
    static unsigned long fingerprint(const Parameter* p, ::size_t n) {
        unsigned long h = 2166136261ul ^ static_cast<unsigned long>(n);
        const unsigned char* b = reinterpret_cast<const unsigned char*>(p);
        for (::size_t i = 0; i < n * sizeof(Parameter); ++i) {
            h = (h ^ b[i]) * 16777619ul;
        }
        return h;
    }

    /// A free slot, marked in use with a count of 1; `nullptr` when full.
    static OnSetParametersCallbackHandle* acquire(const nros_cpp_node_t* node) {
        Registry& r = registry();
        for (::size_t i = 0; i < NROS_CPP_PARAMS_MAX_SET_CALLBACKS; ++i) {
            OnSetParametersCallbackHandle& s = r.slots[i];
            if (!s.in_use_) {
                s.in_use_ = true;
                s.refs_ = 1;
                s.node_ = node;
                s.invoke_ = nullptr;
                s.destroy_ = nullptr;
                s.registered_ = false;
                s.kind_ = ON_SET;
                return &s;
            }
        }
        return nullptr;
    }

    static void release(OnSetParametersCallbackHandle& s) {
        s.unregister();
        s.node_ = nullptr;
        s.in_use_ = false;
    }

    /// Register `s` (whose callable is stored) with its node's store.
    static OnSetParametersCallbackHandle::SharedPtr commit(OnSetParametersCallbackHandle& s) {
        uint16_t token = 0;
        const nros_cpp_ret_t ret = nros_cpp_node_add_on_set_params_batch_callback(
            s.node_, &trampoline, &s, static_cast<uint16_t>(NROS_CPP_PARAMS_CALLBACK_BATCH),
            &token);
        if (ret != NROS_CPP_RET_OK) {
            release(s);
            return OnSetParametersCallbackHandle::SharedPtr();
        }
        s.token_ = token;
        s.registered_ = true;
        return OnSetParametersCallbackHandle::SharedPtr(
            &s, OnSetParametersCallbackHandle::SharedPtr::Adopt{});
    }

    /// Register a pre-set (or post-set) slot with its node's store.
    static OnSetParametersCallbackHandle::SharedPtr commit_kind(OnSetParametersCallbackHandle& s,
                                                                Kind kind) {
        s.kind_ = kind;
        uint16_t token = 0;
        nros_cpp_ret_t ret = NROS_CPP_RET_INVALID_ARGUMENT;
        if (kind == PRE_SET) {
            ret = nros_cpp_node_add_pre_set_params_callback(
                s.node_, &pre_trampoline, &pre_fill, &s,
                static_cast<uint16_t>(NROS_CPP_PARAMS_CALLBACK_BATCH), &token);
        } else if (kind == POST_SET) {
            ret = nros_cpp_node_add_post_set_params_callback(
                s.node_, &post_trampoline, &s,
                static_cast<uint16_t>(NROS_CPP_PARAMS_CALLBACK_BATCH), &token);
        }
        if (ret != NROS_CPP_RET_OK) {
            release(s);
            return OnSetParametersCallbackHandle::SharedPtr();
        }
        s.token_ = token;
        s.registered_ = true;
        return OnSetParametersCallbackHandle::SharedPtr(
            &s, OnSetParametersCallbackHandle::SharedPtr::Adopt{});
    }

    /// Whether `s` is the first (`first`) or last pre-set slot of its node
    /// in the store's order, which is the token's.
    static bool pre_slot_is(const OnSetParametersCallbackHandle& s, bool first) {
        Registry& r = registry();
        for (::size_t i = 0; i < NROS_CPP_PARAMS_MAX_SET_CALLBACKS; ++i) {
            const OnSetParametersCallbackHandle& o = r.slots[i];
            if (&o == &s || !o.registered_ || o.kind_ != PRE_SET || o.node_ != s.node_) {
                continue;
            }
            if (first ? o.token_ < s.token_ : o.token_ > s.token_) {
                return false;
            }
        }
        return true;
    }

    /// The store's pre-set hook: the first pre-set slot collects the batch
    /// into the edit list; at the last write each slot's callback edits the
    /// list in turn, and the last slot says whether it changed.
    static int32_t pre_trampoline(const nros_cpp_param_write_t* write, uint16_t index,
                                  uint16_t count, char* reason, ::size_t reason_capacity,
                                  uint16_t* edited_count, void* context) {
        auto* s = static_cast<OnSetParametersCallbackHandle*>(context);
        const bool last = static_cast<uint16_t>(index + 1) >= count;
        if (write == nullptr || s == nullptr || s->invoke_ == nullptr) {
            return last ? NROS_CPP_PRESET_UNCHANGED : NROS_CPP_PRESET_CONTINUE;
        }
        if (index >= NROS_CPP_PARAMS_CALLBACK_BATCH || count > NROS_CPP_PARAMS_CALLBACK_BATCH) {
            return NROS_CPP_PRESET_REFUSED;
        }
        EditState& e = edit_state();
        Parameter* list = edit_storage();
        const bool first = pre_slot_is(*s, true);
        if (first) {
            ::rclcpp::detail::ParameterAccess::from_write(*write, list[index]);
            e.size = static_cast<::size_t>(index) + 1;
        }
        if (!last) {
            return NROS_CPP_PRESET_CONTINUE;
        }
        if (first) {
            e.proposed = e.size;
            e.overflowed = false;
            e.fingerprint = fingerprint(list, e.size);
        }
        if (!s->invoke_(*s, ::rclcpp::ParameterSpan(), reason, reason_capacity)) {
            return NROS_CPP_PRESET_REFUSED;
        }
        if (e.overflowed) {
            static const char overflow[] =
                "a pre-set callback added more parameters than NROS_PARAMS_PRESET_EXTRA "
                "leaves room for";
            ::rclcpp::detail::on_set_copy_reason(overflow, sizeof overflow - 1, reason,
                                                 reason_capacity);
            return NROS_CPP_PRESET_REFUSED;
        }
        if (!pre_slot_is(*s, false)) {
            return NROS_CPP_PRESET_UNCHANGED;
        }
        if (e.size == e.proposed && fingerprint(list, e.size) == e.fingerprint) {
            return NROS_CPP_PRESET_UNCHANGED;
        }
        *edited_count = static_cast<uint16_t>(e.size);
        return NROS_CPP_PRESET_EDITED;
    }

    /// Hand element `index` of the edit back to the store, as a write whose
    /// pointers name the edit list's own storage.
    static bool pre_fill(void*, uint16_t index, nros_cpp_param_write_t* out) {
        EditState& e = edit_state();
        if (out == nullptr || index >= e.size) {
            return false;
        }
        return on_set_write_of(edit_storage()[index], *out);
    }

    /// `p` as the write the store takes, pointing into `p` itself. A string
    /// array has no write form, so it refuses (`false`).
    static bool on_set_write_of(const Parameter& p, nros_cpp_param_write_t& w) {
        w = nros_cpp_param_write_t();
        w.name = p.get_name().c_str();
        w.param_type = static_cast<int32_t>(p.get_type());
        switch (p.get_type()) {
        case PARAMETER_BOOL:
            w.bool_value = p.as_bool();
            return true;
        case PARAMETER_INTEGER:
            w.integer_value = p.as_int();
            return true;
        case PARAMETER_DOUBLE:
            w.double_value = p.as_double();
            return true;
        case PARAMETER_STRING:
            w.string_value = p.as_string().c_str();
            return true;
        case PARAMETER_BYTE_ARRAY:
            w.byte_array = p.as_byte_array().data();
            w.array_len = p.as_byte_array().size();
            return true;
        case PARAMETER_BOOL_ARRAY:
            w.bool_array = p.as_bool_array().data();
            w.array_len = p.as_bool_array().size();
            return true;
        case PARAMETER_INTEGER_ARRAY:
            w.integer_array = p.as_integer_array().data();
            w.array_len = p.as_integer_array().size();
            return true;
        case PARAMETER_DOUBLE_ARRAY:
            w.double_array = p.as_double_array().data();
            w.array_len = p.as_double_array().size();
            return true;
        default:
            return false;
        }
    }

    /// The store's post-set hook: collect the committed batch into the span;
    /// at its last write, invoke the callback over all of it.
    static void post_trampoline(const nros_cpp_param_write_t* write, uint16_t index, uint16_t count,
                                void* context) {
        auto* s = static_cast<OnSetParametersCallbackHandle*>(context);
        if (write == nullptr || s == nullptr || s->invoke_ == nullptr ||
            index >= NROS_CPP_PARAMS_CALLBACK_BATCH || count > NROS_CPP_PARAMS_CALLBACK_BATCH) {
            return;
        }
        Parameter* span = span_storage();
        ::rclcpp::detail::ParameterAccess::from_write(*write, span[index]);
        if (static_cast<uint16_t>(index + 1) < count) {
            return;
        }
        (void)s->invoke_(*s, ParameterSpan(span, count), nullptr, 0);
    }

    /// The edit list a pre-set callback is handed.
    static ParameterEditList edit_list() {
        EditState& e = edit_state();
        return ParameterEditList(edit_storage(), e.size, edit_capacity, e.overflowed);
    }

    static int& refs(OnSetParametersCallbackHandle& s) { return s.refs_; }

    /// The store's hook: collect each write into the span; at the batch's
    /// last write, invoke the callback over all of it.
    static bool trampoline(const nros_cpp_param_write_t* write, uint16_t index, uint16_t count,
                           char* reason, ::size_t reason_capacity, void* context) {
        auto* s = static_cast<OnSetParametersCallbackHandle*>(context);
        if (write == nullptr || s == nullptr || s->invoke_ == nullptr) {
            return true;
        }
        if (index >= NROS_CPP_PARAMS_CALLBACK_BATCH || count > NROS_CPP_PARAMS_CALLBACK_BATCH) {
            // The store refuses such a batch before any hook sees it.
            return false;
        }
        Parameter* span = span_storage();
        ::rclcpp::detail::ParameterAccess::from_write(*write, span[index]);
        if (static_cast<uint16_t>(index + 1) < count) {
            return true;
        }
        return s->invoke_(*s, ParameterSpan(span, count), reason, reason_capacity);
    }

    template <typename F> static F& callable(OnSetParametersCallbackHandle& s) {
        return *reinterpret_cast<F*>(&s.callable_);
    }
    template <typename C> static C& container(OnSetParametersCallbackHandle& s) {
        return *reinterpret_cast<C*>(&s.container_);
    }
    static void* callable_storage(OnSetParametersCallbackHandle& s) {
        return static_cast<void*>(&s.callable_);
    }
    static void* container_storage(OnSetParametersCallbackHandle& s) {
        return static_cast<void*>(&s.container_);
    }
    static void set_ops(OnSetParametersCallbackHandle& s, OnSetParametersCallbackHandle::Invoke i,
                        OnSetParametersCallbackHandle::Destroy d) {
        s.invoke_ = i;
        s.destroy_ = d;
    }
    static constexpr ::size_t callable_capacity = NROS_CPP_CALLBACK_CAPACITY;
    static constexpr ::size_t container_capacity = 4 * sizeof(void*);
    static constexpr ::size_t max_align = alignof(OnSetParametersCallbackHandle::MaxAlign);
};

inline void OnSetParametersCallbackHandle::SharedPtr::retain() {
    if (slot_ != nullptr) {
        (void)__atomic_add_fetch(&OnSetRegistryAccess::refs(*slot_), 1, __ATOMIC_RELAXED);
    }
}

inline void OnSetParametersCallbackHandle::SharedPtr::reset() {
    OnSetParametersCallbackHandle* s = slot_;
    slot_ = nullptr;
    if (s != nullptr &&
        __atomic_sub_fetch(&OnSetRegistryAccess::refs(*s), 1, __ATOMIC_ACQ_REL) == 0) {
        OnSetRegistryAccess::release(*s);
    }
}

} // namespace node_interfaces

namespace detail {

/// Copy `len` bytes of `text` into `out` (capacity `cap`, NUL included). A
/// longer text is cut and ends in "...", so the cut is visible in the reply.
inline void on_set_copy_reason(const char* text, ::size_t len, char* out, ::size_t cap) {
    if (out == nullptr || cap == 0) {
        return;
    }
    if (len + 1 <= cap) {
        for (::size_t i = 0; i < len; ++i) {
            out[i] = text[i];
        }
        out[len] = '\0';
        return;
    }
    const ::size_t keep = cap > 4 ? cap - 4 : 0;
    for (::size_t i = 0; i < keep; ++i) {
        out[i] = text[i];
    }
    ::size_t at = keep;
    for (::size_t i = 0; i < 3 && at + 1 < cap; ++i) {
        out[at++] = '.';
    }
    out[at] = '\0';
}

/// What a callback's result says: `successful`, and the reason if it has one.
template <typename R, typename = void> struct on_set_reason {
    static void copy(const R&, char*, ::size_t) {}
};
/// A `reason` with `c_str()` and `size()` (`std::string`).
template <typename R>
struct on_set_reason<R, typename pv_void<decltype(pv_declval<const R&>().reason.c_str()),
                                         decltype(pv_declval<const R&>().reason.size())>::type> {
    static void copy(const R& r, char* out, ::size_t cap) {
        on_set_copy_reason(r.reason.c_str(), r.reason.size(), out, cap);
    }
};
/// A character-array `reason` (a bounded message string).
template <typename R>
struct on_set_reason<
    R, typename pv_void<decltype(pv_declval<const R&>().reason[0] + 0),
                        typename tr::enable_if<
                            tr::is_array<decltype(pv_declval<R&>().reason)>::value>::type>::type> {
    static void copy(const R& r, char* out, ::size_t cap) {
        ::size_t n = 0;
        const ::size_t max = sizeof(r.reason);
        while (n < max && r.reason[n] != '\0') {
            ++n;
        }
        on_set_copy_reason(&r.reason[0], n, out, cap);
    }
};

/// A callback's verdict: a `successful` member, or a plain `bool`.
template <typename R> inline bool on_set_verdict(const R& r, char* reason, ::size_t cap) {
    const bool ok = static_cast<bool>(r.successful);
    if (!ok) {
        on_set_reason<R>::copy(r, reason, cap);
    }
    return ok;
}
inline bool on_set_verdict(bool r, char*, ::size_t) {
    return r;
}

/// The argument type of a callable whose `operator()` (or function) takes one.
template <typename T> struct on_set_arg_of_mfp {};
template <typename R, typename C, typename A> struct on_set_arg_of_mfp<R (C::*)(A)> {
    using type = typename tr::decay<A>::type;
};
template <typename R, typename C, typename A> struct on_set_arg_of_mfp<R (C::*)(A) const> {
    using type = typename tr::decay<A>::type;
};
template <typename F, typename = void> struct on_set_arg_of {};
template <typename F>
struct on_set_arg_of<F, typename pv_void<decltype(&F::operator())>::type>
    : on_set_arg_of_mfp<decltype(&F::operator())> {};
template <typename R, typename A> struct on_set_arg_of<R (*)(A), void> {
    using type = typename tr::decay<A>::type;
};

/// Whether `F` takes a `const ParameterSpan&`.
template <typename F, typename = void> struct on_set_takes_span : tr::false_type {};
template <typename F>
struct on_set_takes_span<F, typename pv_void<decltype(pv_declval<F&>()(
                                pv_declval<const ::rclcpp::ParameterSpan&>()))>::type>
    : tr::true_type {};

/// Whether `F` takes a `const C&`.
template <typename F, typename C, typename = void> struct on_set_takes : tr::false_type {};
template <typename F, typename C>
struct on_set_takes<F, C,
                    typename pv_void<decltype(pv_declval<F&>()(pv_declval<const C&>()))>::type>
    : tr::true_type {};

/// The container a callback over a container is written for: its declared
/// argument type, or `std::vector<rclcpp::Parameter>` on the porting surface
/// for a callable whose argument cannot be named (`std::bind`). `void` when
/// neither applies; the registration then fails to compile, naming the rule.
template <typename F, typename = void> struct on_set_container {
#if defined(NROS_CPP_STD) // hosted-family: container-interop
    using type = typename tr::conditional<on_set_takes<F, ::std::vector<Parameter>>::value,
                                          ::std::vector<Parameter>, void>::type;
#else
    using type = void;
#endif
};
template <typename F>
struct on_set_container<F, typename pv_void<typename on_set_arg_of<F>::type>::type> {
    using type = typename on_set_arg_of<F>::type;
};

/// Store `f` in `slot` and set its invoke/destroy pair. The span form.
template <typename F>
inline bool on_set_bind(node_interfaces::OnSetParametersCallbackHandle& s, F&& f, tr::true_type) {
    using A = node_interfaces::OnSetRegistryAccess;
    using D = typename tr::decay<F>::type;
    static_assert(sizeof(D) <= A::callable_capacity,
                  "on-set callback capture too large -- raise NROS_CPP_CALLBACK_CAPACITY");
    static_assert(alignof(D) <= A::max_align,
                  "on-set callback capture is over-aligned for the inline storage");
    new (A::callable_storage(s), OnSetSlotTag{}) D(static_cast<F&&>(f));
    A::set_ops(
        s,
        [](node_interfaces::OnSetParametersCallbackHandle& h, const ::rclcpp::ParameterSpan& span,
           char* reason,
           ::size_t cap) -> bool { return on_set_verdict(A::callable<D>(h)(span), reason, cap); },
        [](node_interfaces::OnSetParametersCallbackHandle& h) { A::callable<D>(h).~D(); });
    return true;
}

/// The container form: one container per slot, reserved here, at
/// registration, to the batch bound; each call refills it within that.
template <typename F>
inline bool on_set_bind(node_interfaces::OnSetParametersCallbackHandle& s, F&& f, tr::false_type) {
    using A = node_interfaces::OnSetRegistryAccess;
    using D = typename tr::decay<F>::type;
    using C = typename on_set_container<D>::type;
    static_assert(!tr::is_same<C, void>::value,
                  "add_on_set_parameters_callback: the callback takes neither "
                  "`const rclcpp::ParameterSpan&` (or `const auto&`) nor a container of "
                  "rclcpp::Parameter it names; write it over one of those");
    static_assert(sizeof(D) <= A::callable_capacity,
                  "on-set callback capture too large -- raise NROS_CPP_CALLBACK_CAPACITY");
    static_assert(alignof(D) <= A::max_align,
                  "on-set callback capture is over-aligned for the inline storage");
    static_assert(sizeof(C) <= A::container_capacity && alignof(C) <= A::max_align,
                  "the callback's parameter container does not fit its slot's inline storage");
    new (A::callable_storage(s), OnSetSlotTag{}) D(static_cast<F&&>(f));
    C* c = new (A::container_storage(s), OnSetSlotTag{}) C();
    c->reserve(NROS_CPP_PARAMS_CALLBACK_BATCH);
    A::set_ops(
        s,
        [](node_interfaces::OnSetParametersCallbackHandle& h, const ::rclcpp::ParameterSpan& span,
           char* reason, ::size_t cap) -> bool {
            C& params = A::container<C>(h);
            params.clear();
            for (const Parameter& p : span) {
                params.push_back(p);
            }
            return on_set_verdict(A::callable<D>(h)(static_cast<const C&>(params)), reason, cap);
        },
        [](node_interfaces::OnSetParametersCallbackHandle& h) {
            A::callable<D>(h).~D();
            A::container<C>(h).~C();
        });
    return true;
}

/// Register `f` for writes to `node`. Empty when every slot is taken, or
/// the store's hook table is full.
template <typename F>
inline node_interfaces::OnSetParametersCallbackHandle::SharedPtr
register_on_set_callback(const nros_cpp_node_t* node, F&& f) {
    using A = node_interfaces::OnSetRegistryAccess;
    using D = typename tr::decay<F>::type;
    node_interfaces::OnSetParametersCallbackHandle* s = A::acquire(node);
    if (s == nullptr) {
        return node_interfaces::OnSetParametersCallbackHandle::SharedPtr();
    }
    on_set_bind(*s, static_cast<F&&>(f),
                typename tr::conditional<on_set_takes_span<D>::value, tr::true_type,
                                         tr::false_type>::type{});
    return A::commit(*s);
}

// ---- pre-set and post-set (Jazzy) --------------------------------------------

/// Whether `F` takes a `ParameterEditList&`.
template <typename F, typename = void> struct pre_set_takes_edit_list : tr::false_type {};
template <typename F>
struct pre_set_takes_edit_list<F, typename pv_void<decltype(pv_declval<F&>()(
                                      pv_declval<::rclcpp::ParameterEditList&>()))>::type>
    : tr::true_type {};

/// Whether `F` takes a `C&`.
template <typename F, typename C, typename = void> struct pre_set_takes : tr::false_type {};
template <typename F, typename C>
struct pre_set_takes<F, C, typename pv_void<decltype(pv_declval<F&>()(pv_declval<C&>()))>::type>
    : tr::true_type {};

/// The container a pre-set callback written over one edits: its declared
/// argument type, or `std::vector<rclcpp::Parameter>` on the porting surface.
template <typename F, typename = void> struct pre_set_container {
#if defined(NROS_CPP_STD) // hosted-family: container-interop
    using type = typename tr::conditional<pre_set_takes<F, ::std::vector<Parameter>>::value,
                                          ::std::vector<Parameter>, void>::type;
#else
    using type = void;
#endif
};
template <typename F>
struct pre_set_container<F, typename pv_void<typename on_set_arg_of<F>::type>::type> {
    using type = typename on_set_arg_of<F>::type;
};

/// A pre-set callback over the edit list itself.
template <typename F>
inline void pre_set_bind(node_interfaces::OnSetParametersCallbackHandle& s, F&& f, tr::true_type) {
    using A = node_interfaces::OnSetRegistryAccess;
    using D = typename tr::decay<F>::type;
    static_assert(sizeof(D) <= A::callable_capacity,
                  "pre-set callback capture too large -- raise NROS_CPP_CALLBACK_CAPACITY");
    static_assert(alignof(D) <= A::max_align,
                  "pre-set callback capture is over-aligned for the inline storage");
    new (A::callable_storage(s), OnSetSlotTag{}) D(static_cast<F&&>(f));
    A::set_ops(
        s,
        [](node_interfaces::OnSetParametersCallbackHandle& h, const ::rclcpp::ParameterSpan&, char*,
           ::size_t) -> bool {
            ::rclcpp::ParameterEditList list = A::edit_list();
            A::callable<D>(h)(list);
            return true;
        },
        [](node_interfaces::OnSetParametersCallbackHandle& h) { A::callable<D>(h).~D(); });
}

/// A pre-set callback over a container (a ported `std::vector<Parameter>&`):
/// one container per slot, reserved here to the batch plus the extra room;
/// each call copies the edit list in, runs the callback, and copies it back.
template <typename F>
inline void pre_set_bind(node_interfaces::OnSetParametersCallbackHandle& s, F&& f, tr::false_type) {
    using A = node_interfaces::OnSetRegistryAccess;
    using D = typename tr::decay<F>::type;
    using C = typename pre_set_container<D>::type;
    static_assert(!tr::is_same<C, void>::value,
                  "add_pre_set_parameters_callback: the callback takes neither "
                  "`rclcpp::ParameterEditList&` (or `auto&`) nor a container of "
                  "rclcpp::Parameter it names; write it over one of those");
    static_assert(sizeof(D) <= A::callable_capacity,
                  "pre-set callback capture too large -- raise NROS_CPP_CALLBACK_CAPACITY");
    static_assert(alignof(D) <= A::max_align,
                  "pre-set callback capture is over-aligned for the inline storage");
    static_assert(sizeof(C) <= A::container_capacity && alignof(C) <= A::max_align,
                  "the callback's parameter container does not fit its slot's inline storage");
    new (A::callable_storage(s), OnSetSlotTag{}) D(static_cast<F&&>(f));
    C* c = new (A::container_storage(s), OnSetSlotTag{}) C();
    c->reserve(A::edit_capacity);
    A::set_ops(
        s,
        [](node_interfaces::OnSetParametersCallbackHandle& h, const ::rclcpp::ParameterSpan&, char*,
           ::size_t) -> bool {
            ::rclcpp::ParameterEditList list = A::edit_list();
            C& params = A::container<C>(h);
            params.clear();
            for (const Parameter& p : list) {
                params.push_back(p);
            }
            A::callable<D>(h)(params);
            list.clear();
            for (const Parameter& p : params) {
                list.push_back(p);
            }
            // Grown past the reservation: the callback's own allocation, and
            // past the edit list's room the set is refused (the list says so).
            return true;
        },
        [](node_interfaces::OnSetParametersCallbackHandle& h) {
            A::callable<D>(h).~D();
            A::container<C>(h).~C();
        });
}

/// Register a pre-set callback for writes to `node`.
template <typename F>
inline node_interfaces::OnSetParametersCallbackHandle::SharedPtr
register_pre_set_callback(const nros_cpp_node_t* node, F&& f) {
    using A = node_interfaces::OnSetRegistryAccess;
    using D = typename tr::decay<F>::type;
    node_interfaces::OnSetParametersCallbackHandle* s = A::acquire(node);
    if (s == nullptr) {
        return node_interfaces::OnSetParametersCallbackHandle::SharedPtr();
    }
    pre_set_bind(*s, static_cast<F&&>(f),
                 typename tr::conditional<pre_set_takes_edit_list<D>::value, tr::true_type,
                                          tr::false_type>::type{});
    return A::commit_kind(*s, A::PRE_SET);
}

/// A post-set callback over the span.
template <typename F>
inline void post_set_bind(node_interfaces::OnSetParametersCallbackHandle& s, F&& f, tr::true_type) {
    using A = node_interfaces::OnSetRegistryAccess;
    using D = typename tr::decay<F>::type;
    static_assert(sizeof(D) <= A::callable_capacity,
                  "post-set callback capture too large -- raise NROS_CPP_CALLBACK_CAPACITY");
    static_assert(alignof(D) <= A::max_align,
                  "post-set callback capture is over-aligned for the inline storage");
    new (A::callable_storage(s), OnSetSlotTag{}) D(static_cast<F&&>(f));
    A::set_ops(
        s,
        [](node_interfaces::OnSetParametersCallbackHandle& h, const ::rclcpp::ParameterSpan& span,
           char*, ::size_t) -> bool {
            A::callable<D>(h)(span);
            return true;
        },
        [](node_interfaces::OnSetParametersCallbackHandle& h) { A::callable<D>(h).~D(); });
}

/// A post-set callback over a container, reserved at registration.
template <typename F>
inline void post_set_bind(node_interfaces::OnSetParametersCallbackHandle& s, F&& f,
                          tr::false_type) {
    using A = node_interfaces::OnSetRegistryAccess;
    using D = typename tr::decay<F>::type;
    using C = typename on_set_container<D>::type;
    static_assert(!tr::is_same<C, void>::value,
                  "add_post_set_parameters_callback: the callback takes neither "
                  "`const rclcpp::ParameterSpan&` (or `const auto&`) nor a container of "
                  "rclcpp::Parameter it names; write it over one of those");
    static_assert(sizeof(D) <= A::callable_capacity,
                  "post-set callback capture too large -- raise NROS_CPP_CALLBACK_CAPACITY");
    static_assert(alignof(D) <= A::max_align,
                  "post-set callback capture is over-aligned for the inline storage");
    static_assert(sizeof(C) <= A::container_capacity && alignof(C) <= A::max_align,
                  "the callback's parameter container does not fit its slot's inline storage");
    new (A::callable_storage(s), OnSetSlotTag{}) D(static_cast<F&&>(f));
    C* c = new (A::container_storage(s), OnSetSlotTag{}) C();
    c->reserve(NROS_CPP_PARAMS_CALLBACK_BATCH);
    A::set_ops(
        s,
        [](node_interfaces::OnSetParametersCallbackHandle& h, const ::rclcpp::ParameterSpan& span,
           char*, ::size_t) -> bool {
            C& params = A::container<C>(h);
            params.clear();
            for (const Parameter& p : span) {
                params.push_back(p);
            }
            A::callable<D>(h)(static_cast<const C&>(params));
            return true;
        },
        [](node_interfaces::OnSetParametersCallbackHandle& h) {
            A::callable<D>(h).~D();
            A::container<C>(h).~C();
        });
}

/// Register a post-set callback for writes to `node`.
template <typename F>
inline node_interfaces::OnSetParametersCallbackHandle::SharedPtr
register_post_set_callback(const nros_cpp_node_t* node, F&& f) {
    using A = node_interfaces::OnSetRegistryAccess;
    using D = typename tr::decay<F>::type;
    node_interfaces::OnSetParametersCallbackHandle* s = A::acquire(node);
    if (s == nullptr) {
        return node_interfaces::OnSetParametersCallbackHandle::SharedPtr();
    }
    post_set_bind(*s, static_cast<F&&>(f),
                  typename tr::conditional<on_set_takes_span<D>::value, tr::true_type,
                                           tr::false_type>::type{});
    return A::commit_kind(*s, A::POST_SET);
}

} // namespace detail
} // namespace rclcpp

#endif // NROS_RCLCPP_PARAMETER_CALLBACKS_HPP
