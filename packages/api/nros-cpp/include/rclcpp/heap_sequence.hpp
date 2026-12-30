// nros-cpp: HeapSequence — heap-backed (alloc) growable sequence container
// Freestanding C++14 — no exceptions, no STL required
//
// Memory layout is repr(C) compatible: identical to
// `struct { T* data; size_t size; size_t capacity; }` (rclc's
// `rosidl_runtime_c__<T>__Sequence` shape). Used by codegen-generated message
// structs for `mode = "heap"` sequence fields.
//
// Allocation goes through the C-ABI `nros_platform_malloc` / `nros_platform_free`
// so the SAME allocator is used on both sides of the Rust↔C++ FFI: the Rust FFI
// deserializer allocates `data`, and this type's destructor frees it. Mixing a
// Rust-side allocator with a C++ `delete` would be undefined behaviour — using
// the shared platform allocator avoids that.

/**
 * @file heap_sequence.hpp
 * @ingroup grp_support
 * @brief `rclcpp::HeapSequence<T>` — heap-backed growable sequence container.
 */

#ifndef NROS_RCLCPP_HEAP_SEQUENCE_HPP
#define NROS_RCLCPP_HEAP_SEQUENCE_HPP

#include <cstddef>
#include <cstdint>
#include <new> // placement new (precedent: component_node.hpp factories)

#include <nros/platform.h>

#include "rclcpp/detail/traits.hpp"

namespace rclcpp {

/// Heap-backed growable sequence container (`mode = "heap"`).
///
/// Layout is `{ T* data; size_t size; size_t capacity; }` — C-ABI compatible
/// with the runtime and the Rust FFI mirror. Owns its buffer (freed in the
/// destructor via `nros_platform_free`); non-copyable, movable.
///
/// **Element lifetime.** Destruction paths (destructor,
/// move-assign, `clear()`) run each element's destructor before freeing the
/// buffer, so elements that OWN heap memory (`rclcpp::HeapString`, a nested
/// `HeapSequence`, generated message structs containing either) are torn down
/// recursively — a two-level `mode = "heap"` config no longer leaks. The
/// pseudo-destructor call compiles to nothing for trivially destructible
/// element types.
///
/// **Element relocation contract.** `reserve()` moves elements to the grown
/// buffer by byte copy WITHOUT running destructors on the old slots
/// (ownership relocates). Every permitted element type is trivially
/// relocatable: standard-layout, self-contained owning pointers, no
/// self-references — the same contract the C runtime's
/// `rosidl_runtime_c__*__Sequence` realloc path assumes.
///
/// Usage:
/// ```cpp
/// rclcpp::HeapSequence<uint8_t> pixels;
/// pixels.push_back(0xAB);
/// for (size_t i = 0; i < pixels.length(); ++i) { use(pixels[i]); }
///
/// // Owning (non-copyable) element types are built in place:
/// rclcpp::HeapSequence<pkg::msg::DiagnosticStatus> statuses;
/// if (auto* s = statuses.emplace_back()) { s->name.assign("motor", 5); }
/// ```
template <typename T> struct HeapSequence {
    T* data;
    size_t size_;
    size_t capacity;

    /// `std::vector`'s member types, which ported code names.
    /// `reserve` already exists (it allocates, and answers `false` when the
    /// allocator refuses). `emplace_back()` keeps its pointer answer,
    /// `nullptr` when growth fails, because a heap sequence can run out of
    /// memory at any length and a trap there would be a crash on a full heap.
    using value_type = T;
    using size_type = size_t;
    using difference_type = ptrdiff_t;
    using reference = T&;
    using const_reference = const T&;
    using pointer = T*;
    using const_pointer = const T*;
    using iterator = T*;
    using const_iterator = const T*;

    HeapSequence() : data(nullptr), size_(0), capacity(0) {}
    ~HeapSequence() {
        destroy_elements();
        nros_platform_free(data);
    }

    // Owns memory → non-copyable, movable.
    HeapSequence(const HeapSequence&) = delete;
    HeapSequence& operator=(const HeapSequence&) = delete;
    HeapSequence(HeapSequence&& o) noexcept : data(o.data), size_(o.size_), capacity(o.capacity) {
        o.data = nullptr;
        o.size_ = 0;
        o.capacity = 0;
    }
    HeapSequence& operator=(HeapSequence&& o) noexcept {
        if (this != &o) {
            destroy_elements();
            nros_platform_free(data);
            data = o.data;
            size_ = o.size_;
            capacity = o.capacity;
            o.data = nullptr;
            o.size_ = 0;
            o.capacity = 0;
        }
        return *this;
    }

    // ---- stock ROS interop --------------------------------------------------
    //
    // In stock ROS this field is a `std::vector<T>`; these copy into and out
    // of vectors and other ranges as ported code expects. A heap sequence has
    // no fixed capacity, so nothing here is ever cut short for room: an
    // allocation failure leaves the sequence EMPTY and `assign()` answers
    // `false`, as `push_back` / `HeapString::operator=` do.

    /// From any range whose elements convert to `T` (`std::vector<T>`).
    template <typename R,
              typename = decltype(static_cast<T>(*static_cast<const R*>(nullptr)->begin()),
                                  static_cast<const R*>(nullptr)->end()),
              typename = typename ::rclcpp::tr::enable_if<
                  !::rclcpp::tr::is_same<R, HeapSequence>::value>::type>
    HeapSequence(const R& r) : data(nullptr), size_(0), capacity(0) {
        (void)assign(r.begin(), r.end());
    }
    /// Assign from any range (`seq = std::vector<T>{...}`); empty on alloc failure.
    template <typename R,
              typename = decltype(static_cast<T>(*static_cast<const R*>(nullptr)->begin()),
                                  static_cast<const R*>(nullptr)->end()),
              typename = typename ::rclcpp::tr::enable_if<
                  !::rclcpp::tr::is_same<R, HeapSequence>::value>::type>
    HeapSequence& operator=(const R& r) {
        (void)assign(r.begin(), r.end());
        return *this;
    }
    /// `std::vector::assign(first, last)`; `false`, and empty, on alloc failure.
    template <typename It> bool assign(It first, It last) {
        clear();
        size_t n = 0;
        for (It it = first; it != last; ++it)
            ++n;
        if (!reserve(n)) return false;
        for (It it = first; it != last; ++it) {
            new (data + size_) T(*it);
            ++size_;
        }
        return true;
    }
    /// Converts to any container built from an iterator pair, which is how
    /// `std::vector<T> v = msg.items;` compiles without naming `std::vector`.
    template <
        typename C,
        typename = decltype(C(static_cast<const T*>(nullptr), static_cast<const T*>(nullptr))),
        typename =
            typename ::rclcpp::tr::enable_if<!::rclcpp::tr::is_same<C, HeapSequence>::value>::type>
    operator C() const {
        return C(begin(), end());
    }
    /// `std::vector::insert(pos, first, last)`. Elements after `pos` move by
    /// byte relocation, as growth does. On alloc failure nothing is inserted,
    /// and the answer is `nullptr`.
    template <typename It> T* insert(const T* pos, It first, It last) {
        size_t at = static_cast<size_t>(pos - data);
        if (data == nullptr || at > size_) at = size_;
        size_t k = 0;
        for (It it = first; it != last; ++it)
            ++k;
        if (k == 0) return data + at;
        if (size_ + k > capacity && !reserve(size_ + k)) return nullptr;
        unsigned char* bytes = reinterpret_cast<unsigned char*>(data);
        for (size_t b = (size_ - at) * sizeof(T); b > 0; --b)
            bytes[(at + k) * sizeof(T) + b - 1] = bytes[at * sizeof(T) + b - 1];
        size_t j = at;
        for (It it = first; it != last; ++it, ++j)
            new (data + j) T(*it);
        size_ += k;
        return data + at;
    }

    /// Ensure capacity for at least `n` elements. Returns false on alloc failure.
    ///
    /// Grows by BYTE RELOCATION (see the element-relocation contract above):
    /// live elements move to the new buffer without destructor/constructor
    /// pairs, so owning element types stay valid across growth.
    bool reserve(size_t n) {
        if (n <= capacity) return true;
        T* fresh = static_cast<T*>(nros_platform_malloc(n * sizeof(T)));
        if (fresh == nullptr) return false;
        const unsigned char* src = reinterpret_cast<const unsigned char*>(data);
        unsigned char* dst = reinterpret_cast<unsigned char*>(fresh);
        for (size_t b = 0; b < size_ * sizeof(T); ++b)
            dst[b] = src[b];
        nros_platform_free(data);
        data = fresh;
        capacity = n;
        return true;
    }

    /// Append a copy of `val`. Returns false on alloc failure. Placement-new
    /// copy-constructs into the (uninitialized) slot — assignment would invoke
    /// `operator=` on garbage, which is UB for owning element types. Only
    /// available for copy-constructible `T`; owning (non-copyable) element
    /// types use [`emplace_back`].
    bool push_back(const T& val) {
        if (size_ >= capacity) {
            size_t next = capacity == 0 ? 4 : capacity * 2;
            if (!reserve(next)) return false;
        }
        new (data + size_) T(val);
        ++size_;
        return true;
    }

    /// Append a default-constructed element in place and return it, or
    /// `nullptr` on alloc failure. The way to BUILD sequences of owning
    /// (non-copyable) element types: fill the returned element through its
    /// own mutators (the two-level heap use case).
    T* emplace_back() {
        if (size_ >= capacity) {
            size_t next = capacity == 0 ? 4 : capacity * 2;
            if (!reserve(next)) return nullptr;
        }
        T* slot = new (data + size_) T();
        ++size_;
        return slot;
    }

    /// Drop all elements (running their destructors) and release the buffer.
    void clear() {
        destroy_elements();
        nros_platform_free(data);
        data = nullptr;
        size_ = 0;
        capacity = 0;
    }

    T& operator[](size_t i) { return data[i]; }
    const T& operator[](size_t i) const { return data[i]; }

    /// Run every live element's destructor. A pseudo-destructor
    /// call is valid for scalar `T` too and compiles to nothing when `T` is
    /// trivially destructible — no `<type_traits>` needed.
    void destroy_elements() {
        for (size_t i = 0; i < size_; ++i)
            data[i].~T();
    }

    /// Current number of elements.
    size_t length() const { return size_; }

    /// `std::vector::size()`, the spelling ported code reads
    /// (`if (msg.items.size() == 0)`). The element count is the `size_` member,
    /// whose position in the struct is the C layout the runtime shares.
    size_t size() const { return size_; }
    /// `std::vector::empty()`.
    bool empty() const { return size_ == 0; }
    /// `std::vector::at(i)`: bounds-checked. Upstream throws
    /// `std::out_of_range`; with no exceptions here an out-of-range index
    /// stops the program at the call (a trap), never reads past the end.
    T& at(size_t i) {
        if (i >= size_) __builtin_trap();
        return data[i];
    }
    const T& at(size_t i) const {
        if (i >= size_) __builtin_trap();
        return data[i];
    }
    /// `std::vector::front()` / `back()`, checked as `at()` is: on an empty
    /// sequence they trap rather than read an element that is not there.
    T& front() { return at(0); }
    const T& front() const { return at(0); }
    T& back() { return at(size_ - 1); }
    const T& back() const { return at(size_ - 1); }
    /// Iterator support.
    T* begin() { return data; }
    T* end() { return data + size_; }
    const T* begin() const { return data; }
    const T* end() const { return data + size_; }
};

} // namespace rclcpp

#endif // NROS_RCLCPP_HEAP_SEQUENCE_HPP
