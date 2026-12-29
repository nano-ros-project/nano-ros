// `rclcpp::ParameterValue` / `rclcpp::Parameter` on the freestanding surface:
// every form, held inline, with no standard library anywhere. GitHub #7782.
//
// The lane compiles this with a directory of DECOY standard headers first on
// the include path (`<string>`, `<vector>`, `<functional>`, ... each one an
// `#error`), so a parameter header that reached for the standard library would
// not compile here. Its negative control compiles the same file with
// `-DNROS_CPP_STD=1`, where the porting surface does include them, and wants
// the decoy's `#error`: that proves the decoys sit where the compiler looks.
//
// The deduced conversions are exercised against this file's OWN text and
// container types, which is the point: the views name no standard type, so a
// `std::string` binds through the same mechanism `Text` does here.

#include "rclcpp/parameter_value.hpp"
// GitHub #7783 -- the on-set callback registry is freestanding too.
#include "rclcpp/parameter_callbacks.hpp"

#include <stdio.h>

// The archive is linked only for the per-build header's configuration guard
// symbol, and that pulls in its init path, which names the application's
// backend hook. This test never initializes a runtime, so the hook is empty.
extern "C" void nros_app_register_backends(void);
extern "C" void nros_app_register_backends(void) {}

namespace {

int g_failures = 0;

void check(bool ok, const char* what) {
    if (!ok) {
        ++g_failures;
        printf("FAIL: %s\n", what);
    }
}

/// A caller's own string type: constructible from `(const char*, size_t)`, and
/// readable through `c_str()` / `size()`.
struct Text {
    char buf[512];
    ::size_t n;
    Text() : n(0) { buf[0] = '\0'; }
    Text(const char* s, ::size_t len) : n(len) {
        for (::size_t i = 0; i < len; ++i) {
            buf[i] = s[i];
        }
        buf[len] = '\0';
    }
    const char* c_str() const { return buf; }
    ::size_t size() const { return n; }
};

/// A caller's own container: an iterator pair builds it, `push_back` grows it.
template <typename T> struct Vec {
    using value_type = T;
    T items[64];
    ::size_t n;
    Vec() : n(0) {}
    template <typename I> Vec(I first, I last) : n(0) {
        for (; first != last; ++first) {
            push_back(static_cast<T>(*first));
        }
    }
    void push_back(const T& v) { items[n++] = v; }
    const T* begin() const { return items; }
    const T* end() const { return items + n; }
    ::size_t size() const { return n; }
};

bool same(const char* a, const char* b) {
    ::size_t i = 0;
    for (; a[i] != '\0' && b[i] != '\0'; ++i) {
        if (a[i] != b[i]) {
            return false;
        }
    }
    return a[i] == b[i];
}

void fill(char* out, ::size_t n, char c) {
    for (::size_t i = 0; i < n; ++i) {
        out[i] = c;
    }
    out[n] = '\0';
}

} // namespace

int main() {
    using rclcpp::Parameter;
    using rclcpp::ParameterValue;

    printf("sizeof(ParameterValue) = %u, sizeof(Parameter) = %u\n",
           static_cast<unsigned>(sizeof(ParameterValue)), static_cast<unsigned>(sizeof(Parameter)));

    // The capacities are the store's, as this build resolved them.
    check(rclcpp::ParameterName::capacity() == NROS_CPP_PARAMS_MAX_NAME_BYTES &&
              rclcpp::ParameterString::capacity() == NROS_CPP_PARAMS_MAX_STRING_VALUE_BYTES &&
              rclcpp::ParameterArray<double>::capacity() == NROS_CPP_PARAMS_MAX_ARRAY_LEN &&
              rclcpp::ParameterArray<rclcpp::ParameterString>::capacity() ==
                  NROS_CPP_PARAMS_MAX_STRING_ARRAY_LEN &&
              rclcpp::ParameterArray<uint8_t>::capacity() == NROS_CPP_PARAMS_MAX_BYTE_ARRAY_BYTES,
          "every view's capacity is the store's");

    // A string value from a literal, and from a caller's own text type.
    {
        Parameter p("frame_id", ParameterValue("odom"));
        check(p.get_type() == rclcpp::PARAMETER_STRING, "a literal builds a string value");
        check(p.get_name() == "frame_id" && p.as_string() == "odom", "name and value compare");
        check(p.as_string().size() == 4 && same(p.as_string().c_str(), "odom"), "c_str / size");
        Text t = p.as_string();
        check(t.size() == 4 && same(t.c_str(), "odom"), "a text view converts to a caller's type");
        check(p.get_value<Text>().size() == 4, "get_value<T> builds a caller's text type");
        Text name("frame_id", 8);
        check(p.get_name() == name && name == p.get_name(), "== against any c_str() type");
        Parameter q(name, Text("map", 3));
        check(q.get_name() == "frame_id" && q.as_string() == "map",
              "Parameter(name, value) from a caller's text types");
    }

    // A wrong-type read answers the empty view, not the other payload.
    {
        ParameterValue v(2.5);
        check(v.as_string().empty() && v.as_string() == "" && v.as_double_array().empty() &&
                  v.as_string_array().empty() && v.as_int() == 0 && !v.as_bool(),
              "wrong-type reads are empty / zero");
        ParameterValue s("abc");
        check(s.as_byte_array().empty() && s.as_double() < 0.5,
              "a string is not a byte array or a double");
        // Non-empty payloads, so a view that ignored the tag would read the
        // other payload's length rather than zero.
        Vec<double> three;
        three.push_back(1.0);
        three.push_back(2.0);
        three.push_back(3.0);
        ParameterValue arr(three);
        check(arr.as_string().empty() && arr.as_string() == "" &&
                  arr.as_string().c_str()[0] == '\0' && arr.as_string_array().empty() &&
                  arr.as_bool_array().empty() && arr.as_integer_array().empty(),
              "a double array is not a string, a string array or another array");
        check(s.as_string_array().empty() && s.as_integer_array().empty(),
              "a string is not a string array");
    }

    // An array value from a caller's range, and back to a caller's container.
    {
        Vec<double> in;
        in.push_back(0.5);
        in.push_back(1.5);
        in.push_back(2.5);
        ParameterValue v(in);
        check(v.get_type() == rclcpp::PARAMETER_DOUBLE_ARRAY && v.as_double_array().size() == 3,
              "a range of double builds a double array");
        check(v.as_double_array() == in && in == v.as_double_array(), "== against any range");
        double sum = 0.0;
        for (double d : v.as_double_array()) {
            sum += d;
        }
        check(sum > 4.4 && sum < 4.6, "range-for over the view");
        Vec<double> out = v.as_double_array();
        check(out.size() == 3, "an array view converts to a caller's container");
        Vec<int> ints = ParameterValue(Vec<int>(in.begin(), in.end())).get<Vec<int>>();
        check(ints.size() == 3, "get<T> fills a caller's container");
        const auto& view = v.as_double_array();
        check(view[1] > 1.4 && view[1] < 1.6 && view.data() == view.begin(), "operator[] / data");

        Vec<bool> flags;
        flags.push_back(true);
        flags.push_back(false);
        check(ParameterValue(flags).get_type() == rclcpp::PARAMETER_BOOL_ARRAY, "bool array");
        Vec<uint8_t> bytes;
        bytes.push_back(7);
        check(ParameterValue(bytes).get_type() == rclcpp::PARAMETER_BYTE_ARRAY,
              "a range of uint8_t is a byte array, as upstream's vector<uint8_t> is");
        Vec<Text> names;
        names.push_back(Text("a", 1));
        names.push_back(Text("bc", 2));
        ParameterValue sv(names);
        check(sv.get_type() == rclcpp::PARAMETER_STRING_ARRAY && sv.as_string_array().size() == 2 &&
                  sv.as_string_array()[1] == "bc" && sv.as_string_array() == names,
              "a range of text is a string array");
    }

    // Too much for the store is NOT_SET, never truncated.
    {
        static char longest[NROS_CPP_PARAMS_MAX_STRING_VALUE_BYTES + 2];
        fill(longest, NROS_CPP_PARAMS_MAX_STRING_VALUE_BYTES, 'x');
        check(ParameterValue(longest).as_string().size() == NROS_CPP_PARAMS_MAX_STRING_VALUE_BYTES,
              "a string at the capacity fits");
        fill(longest, NROS_CPP_PARAMS_MAX_STRING_VALUE_BYTES + 1, 'x');
        check(ParameterValue(longest).get_type() == rclcpp::PARAMETER_NOT_SET,
              "a string past the capacity is NOT_SET");
        Vec<double> many;
        for (::size_t i = 0; i < NROS_CPP_PARAMS_MAX_ARRAY_LEN + 1 && i < 64; ++i) {
            many.push_back(1.0);
        }
        if (NROS_CPP_PARAMS_MAX_ARRAY_LEN < 64) {
            check(ParameterValue(many).get_type() == rclcpp::PARAMETER_NOT_SET,
                  "an array past the bound is NOT_SET");
        }
        static char long_name[NROS_CPP_PARAMS_MAX_NAME_BYTES + 2];
        fill(long_name, NROS_CPP_PARAMS_MAX_NAME_BYTES + 1, 'n');
        Parameter p(long_name, ParameterValue(1.0));
        check(p.get_name().empty() && p.get_type() == rclcpp::PARAMETER_NOT_SET,
              "a name past the capacity leaves the parameter unnamed and not set");
    }

    // The on-set callback's Parameter, from the store's write, borrows nothing.
    {
        char name[16] = "gains";
        double d[3] = {1.0, 2.0, 3.0};
        nros_cpp_param_write_t w = {};
        w.name = name;
        w.param_type = rclcpp::PARAMETER_DOUBLE_ARRAY;
        w.double_array = d;
        w.array_len = 3;
        Parameter p = Parameter::from_write(w);
        name[0] = 'X';
        d[0] = 9.0;
        check(p.get_name() == "gains" && p.as_double_array().size() == 3 &&
                  p.as_double_array()[0] < 1.5,
              "from_write copies the name and the elements");

        char label[8] = "hello";
        w.name = "label";
        w.param_type = rclcpp::PARAMETER_STRING;
        w.string_value = label;
        Parameter s = Parameter::from_write(w);
        check(s.as_string() == "hello" && s.as_double_array().empty(), "from_write, a string");

        w.name = "plugins";
        w.param_type = rclcpp::PARAMETER_STRING_ARRAY;
        Parameter a = Parameter::from_write(w);
        check(a.get_type() == rclcpp::PARAMETER_STRING_ARRAY && a.as_string_array().empty(),
              "from_write, a string array: name and type, no elements");

        Parameter copy = p;
        check(copy == p && copy != s, "a copy compares equal; another parameter does not");
        check(same(p.get_type_name(), "double_array"), "get_type_name");
    }

    // Values compare by type and content.
    {
        check(ParameterValue(1.5) == ParameterValue(1.5) &&
                  ParameterValue(1.5) != ParameterValue(2.5),
              "double values compare");
        check(ParameterValue(3) != ParameterValue(3.0), "an integer is not a double");
        check(ParameterValue("a") == ParameterValue("a") && ParameterValue() == ParameterValue(),
              "string and NOT_SET values compare");
    }

    // GitHub #7783 -- an on-set callback over `const auto&` takes the span
    // and registers through the freestanding registry. With no node the
    // store refuses it, so the handle comes back empty and the slot is free
    // again: registering until the bound proves no slot leaked.
    {
        Parameter two[2] = {Parameter("gain", 2), Parameter("mode", "fast")};
        const rclcpp::ParameterSpan span(two, 2);
        int seen = 0;
        for (const auto& p : span) {
            seen += (p.get_name() == "gain" || p.get_name() == "mode") ? 1 : 0;
        }
        check(seen == 2 && span.size() == 2 && span[1].as_string() == "fast",
              "a ParameterSpan iterates its parameters");
        struct Result {
            bool successful;
            char reason[32];
        };
        int calls = 0;
        for (::size_t i = 0; i < NROS_CPP_PARAMS_MAX_SET_CALLBACKS + 1; ++i) {
            auto h =
                rclcpp::detail::register_on_set_callback(nullptr, [&calls](const auto& params) {
                    calls += static_cast<int>(params.size());
                    Result r = {true, {0}};
                    return r;
                });
            check(!h, "a registration with no node is refused, and frees its slot");
        }
        check(calls == 0, "a refused registration never runs the callback");
    }

    if (g_failures != 0) {
        printf("parameter_views_freestanding: %d failure(s)\n", g_failures);
        return 1;
    }
    printf("parameter_views_freestanding: ok\n");
    return 0;
}
