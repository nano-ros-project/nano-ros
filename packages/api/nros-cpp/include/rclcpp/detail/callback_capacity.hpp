// nros-cpp: the inline callback capacity
// Freestanding C++ — no exceptions, no STL required

/**
 * @file callback_capacity.hpp
 * @ingroup grp_support
 * @brief `NROS_CPP_CALLBACK_CAPACITY`, the inline storage a stored callback gets.
 */

#ifndef NROS_RCLCPP_DETAIL_CALLBACK_CAPACITY_HPP
#define NROS_RCLCPP_DETAIL_CALLBACK_CAPACITY_HPP

/// How many bytes of capture a callback may carry.
///
/// MEASURED, not chosen. Every capture in this tree and in the porting corpus
/// is a whole number of POINTERS, and the widest is three:
///
///   capture          x86_64   cortex-m3   riscv64
///   []                    1           1         1
///   [this]                8           4         8
///   [this, state]        16           8        16
///   [obj, method]        24          12        24
///
/// `[obj, method]` is `diagnostic_updater`'s, and it is wide because a
/// pointer-to-member-function is TWO words on the Itanium ABI. The default is
/// that widest shape plus one pointer of headroom.
///
/// SPELLED IN POINTERS, and that is the whole reason it is a `sizeof`
/// expression rather than a number: a byte count is correct on one word size
/// and wrong on the other, which is how a 32-bit target ends up either failing
/// to compile idiomatic code or paying 64-bit prices for it.
///
/// Cost, measured on eight registered callbacks at `-Os`, freestanding:
/// `align8(Cap) + 8` bytes of `.bss` each — 24 on cortex-m3 at this default, 40
/// on riscv64 — and `.text` FLAT across every candidate capacity (256 -> 276
/// bytes over capacities 8 through 48). Capacity is a `.bss` knob; raising it
/// does not grow code.
#ifndef NROS_CPP_CALLBACK_CAPACITY
#define NROS_CPP_CALLBACK_CAPACITY (4 * sizeof(void*))
#endif

#endif // NROS_RCLCPP_DETAIL_CALLBACK_CAPACITY_HPP
