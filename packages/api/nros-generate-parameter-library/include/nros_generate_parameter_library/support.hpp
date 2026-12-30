// nano-ros's runtime half of `generate_parameter_library`: what a generated
// `<target>.hpp` calls. Authored by nano-ros; upstream's
// generated header calls rsl's validators and fmt instead, which nano-ros's
// targets do not have.
//
// The seven validators the first version generates (bounds, gt, gt_eq, lt,
// lt_eq, one_of, fixed_size) keep rsl's names, argument order and failure
// wording, so a ported node's tests that compare a refusal's reason read the
// same text. Values print as rsl's `{:g}` / `{}` would; one_of's set prints as
// a bracketed list.
//
// Hosted C++ only in this version: the generated `Params` uses std::string,
// std::vector and std::map, as upstream's does.

#ifndef NROS_GENERATE_PARAMETER_LIBRARY_SUPPORT_HPP
#define NROS_GENERATE_PARAMETER_LIBRARY_SUPPORT_HPP

#include <cmath>
#include <cstddef>
#include <cstdint>
#include <limits>
#include <string>
#include <utility>
#include <vector>

#include <inttypes.h>
#include <stdio.h>

#include <rclcpp/rclcpp.hpp>
#include <rcl_interfaces/msg/set_parameters_result.hpp>

#if !defined(NROS_CPP_STD)
#error                                                                                             \
    "generate_parameter_library: the generated parameter code needs the hosted C++ surface (NROS_CPP_STD)"
#endif

namespace nros_generate_parameter_library {

/// rsl's `tl::expected<void, std::string>`, as far as generated code reads
/// it: truthy on success, `error()` on failure.
class ValidationResult {
  public:
    ValidationResult() : ok_(true) {}
    explicit ValidationResult(std::string error) : ok_(false), error_(std::move(error)) {}
    explicit operator bool() const { return ok_; }
    bool has_value() const { return ok_; }
    const std::string& error() const { return error_; }

  private:
    bool ok_;
    std::string error_;
};

namespace detail {

template <typename T> struct Get;
template <> struct Get<bool> {
    static bool from(const rclcpp::Parameter& p) { return p.as_bool(); }
};
template <> struct Get<int64_t> {
    static int64_t from(const rclcpp::Parameter& p) { return p.as_int(); }
};
template <> struct Get<double> {
    static double from(const rclcpp::Parameter& p) { return p.as_double(); }
};
template <> struct Get<std::string> {
    static std::string from(const rclcpp::Parameter& p) {
        const auto& s = p.as_string();
        return std::string(s.c_str(), s.size());
    }
};
template <> struct Get<std::vector<double>> {
    static std::vector<double> from(const rclcpp::Parameter& p) {
        const auto& a = p.as_double_array();
        return std::vector<double>(a.begin(), a.end());
    }
};
template <> struct Get<std::vector<std::string>> {
    static std::vector<std::string> from(const rclcpp::Parameter& p) {
        const auto& a = p.as_string_array();
        std::vector<std::string> out;
        out.reserve(a.size());
        for (const auto& s : a) {
            out.emplace_back(s.c_str(), s.size());
        }
        return out;
    }
};

inline std::string format_value(bool v) {
    return v ? "true" : "false";
}
inline std::string format_value(int64_t v) {
    char b[24];
    snprintf(b, sizeof b, "%" PRId64, v);
    return b;
}
inline std::string format_value(double v) {
    char b[32];
    snprintf(b, sizeof b, "%g", v);
    return b;
}
inline std::string format_value(const std::string& v) {
    return v;
}

inline std::string quoted(const std::string& v) {
    return "\"" + v + "\"";
}
template <typename T> std::string quoted(const T& v) {
    return format_value(v);
}

template <typename T> std::string format_list(const std::vector<T>& v) {
    std::string out = "[";
    for (size_t i = 0; i < v.size(); ++i) {
        if (i > 0) {
            out += ", ";
        }
        out += quoted(v[i]);
    }
    return out + "]";
}

inline std::string name_of(const rclcpp::Parameter& p) {
    return std::string(p.get_name());
}

template <typename T, typename Cmp>
ValidationResult compare(const rclcpp::Parameter& p, const T& x, Cmp cmp, const char* what) {
    const T v = Get<T>::from(p);
    if (cmp(v, x)) {
        return ValidationResult();
    }
    return ValidationResult("Parameter '" + name_of(p) + "' with the value '" + format_value(v) +
                            "' must be " + what + " '" + format_value(x) + "'");
}

/// A parameter's length: a string's characters, an array's elements.
inline size_t length_of(const rclcpp::Parameter& p) {
    switch (p.get_type()) {
    case rclcpp::ParameterType::PARAMETER_STRING:
        return p.as_string().size();
    case rclcpp::ParameterType::PARAMETER_BYTE_ARRAY:
        return p.as_byte_array().size();
    case rclcpp::ParameterType::PARAMETER_BOOL_ARRAY:
        return p.as_bool_array().size();
    case rclcpp::ParameterType::PARAMETER_INTEGER_ARRAY:
        return p.as_integer_array().size();
    case rclcpp::ParameterType::PARAMETER_DOUBLE_ARRAY:
        return p.as_double_array().size();
    case rclcpp::ParameterType::PARAMETER_STRING_ARRAY:
        return p.as_string_array().size();
    default:
        return 0;
    }
}

/// The boot-error texts the listener latches when a startup value is refused:
/// literals, because `set_error` keeps the pointer. The line logged before
/// each names the parameter and the reason.
constexpr const char* STARTUP_VALUE_UNSET_WHAT =
    "generate_parameter_library: a parameter with no default has no value";
constexpr const char* STARTUP_VALUE_INVALID_WHAT =
    "generate_parameter_library: a parameter's startup value fails its validation";

inline void refuse_at_startup(rclcpp::node_interfaces::NodeParametersInterface& iface,
                              const rclcpp::Logger& logger, const std::string& line,
                              const char* what) {
    RCLCPP_ERROR(logger, "%s", line.c_str());
    if (iface.node() != nullptr) {
        iface.node()->set_error(what, NROS_CPP_RET_INVALID_ARGUMENT);
    }
}

} // namespace detail

/// Read a parameter as the generated field's type.
template <typename T> T get(const rclcpp::Parameter& p) {
    return detail::Get<T>::from(p);
}

/// What a declaration with a default passes: `rclcpp::ParameterValue(v)`.
template <typename T> rclcpp::ParameterValue to_parameter_value(const T& value) {
    return rclcpp::ParameterValue(value);
}

/// Inclusive on both ends, as rsl's.
template <typename T>
ValidationResult bounds(const rclcpp::Parameter& p, const T& lower, const T& upper) {
    const T v = detail::Get<T>::from(p);
    if (v < lower || v > upper) {
        return ValidationResult("Parameter '" + detail::name_of(p) + "' with the value '" +
                                detail::format_value(v) + "' must be within bounds '[" +
                                detail::format_value(lower) + ", " + detail::format_value(upper) +
                                "]'");
    }
    return ValidationResult();
}

template <typename T> ValidationResult gt(const rclcpp::Parameter& p, const T& x) {
    return detail::compare<T>(
        p, x, [](const T& a, const T& b) { return a > b; }, "greater than");
}
template <typename T> ValidationResult gt_eq(const rclcpp::Parameter& p, const T& x) {
    return detail::compare<T>(
        p, x, [](const T& a, const T& b) { return a >= b; }, "greater than or equal to");
}
template <typename T> ValidationResult lt(const rclcpp::Parameter& p, const T& x) {
    return detail::compare<T>(
        p, x, [](const T& a, const T& b) { return a < b; }, "less than");
}
template <typename T> ValidationResult lt_eq(const rclcpp::Parameter& p, const T& x) {
    return detail::compare<T>(
        p, x, [](const T& a, const T& b) { return a <= b; }, "less than or equal to");
}

template <typename T>
ValidationResult one_of(const rclcpp::Parameter& p, const std::vector<T>& collection) {
    const T v = detail::Get<T>::from(p);
    for (const auto& c : collection) {
        if (c == v) {
            return ValidationResult();
        }
    }
    return ValidationResult("Parameter '" + detail::name_of(p) + "' with the value '" +
                            detail::format_value(v) + "' is not in the set '" +
                            detail::format_list(collection) + "'");
}

/// A string's length or an array's size, whatever `T` names (upstream
/// passes the element type).
template <typename T> ValidationResult fixed_size(const rclcpp::Parameter& p, size_t size) {
    const size_t n = detail::length_of(p);
    if (n == size) {
        return ValidationResult();
    }
    return ValidationResult("Length of parameter '" + detail::name_of(p) + "' is '" +
                            detail::format_value(static_cast<int64_t>(n)) +
                            "' but must be equal to '" +
                            detail::format_value(static_cast<int64_t>(size)) + "'");
}

/// rsl's `to_parameter_result_msg`.
inline rcl_interfaces::msg::SetParametersResult
to_parameter_result_msg(const ValidationResult& result) {
    rcl_interfaces::msg::SetParametersResult msg;
    msg.successful = static_cast<bool>(result);
    msg.reason = result ? "" : result.error().c_str();
    return msg;
}

/// A write whose type is not the declared one: refused, naming both.
inline rcl_interfaces::msg::SetParametersResult wrong_type(const rclcpp::Parameter& p,
                                                           const char* declared) {
    return to_parameter_result_msg(ValidationResult("Parameter '" + detail::name_of(p) +
                                                    "' is declared as " + declared +
                                                    " and cannot take a value of another type"));
}

/// The descriptor range's open end for `gt` / `lt` on a double.
inline double next_up(double x) {
    return std::nextafter(x, std::numeric_limits<double>::infinity());
}
inline double next_down(double x) {
    return std::nextafter(x, -std::numeric_limits<double>::infinity());
}

/// At startup: is there a value of the declared type to read? Upstream
/// throws `ParameterUninitializedException` for an unset one; this reports it
/// with upstream's wording and latches the node's boot error.
inline bool startup_value_ok(rclcpp::node_interfaces::NodeParametersInterface& iface,
                             const rclcpp::Logger& logger, const rclcpp::Parameter& p,
                             rclcpp::ParameterType declared) {
    if (p.get_type() == rclcpp::ParameterType::PARAMETER_NOT_SET) {
        detail::refuse_at_startup(iface, logger,
                                  "parameter '" + detail::name_of(p) + "' is not initialized",
                                  detail::STARTUP_VALUE_UNSET_WHAT);
        return false;
    }
    if (p.get_type() != declared) {
        detail::refuse_at_startup(
            iface, logger, "parameter '" + detail::name_of(p) + "' does not have its declared type",
            detail::STARTUP_VALUE_INVALID_WHAT);
        return false;
    }
    return true;
}

/// At startup: a value that fails its validation. Upstream throws
/// `InvalidParameterValueException` with this text.
inline void report_invalid_at_startup(rclcpp::node_interfaces::NodeParametersInterface& iface,
                                      const rclcpp::Logger& logger, const char* name,
                                      const ValidationResult& result) {
    detail::refuse_at_startup(
        iface, logger,
        std::string("Invalid value set during initialization for parameter '") + name +
            "': " + result.error(),
        detail::STARTUP_VALUE_INVALID_WHAT);
}

} // namespace nros_generate_parameter_library

#endif // NROS_GENERATE_PARAMETER_LIBRARY_SUPPORT_HPP
