// GitHub #7785 -- the value-object parameter surface and
// `NodeParametersInterface` are freestanding: a node declares and reads every
// store type through `ParameterValue` / `Parameter`, by `const char*` name,
// with no standard-library type. Compiled at C++14 behind decoy standard
// headers (each an `#error`) by `just check cpp-runtime`, and RUN against the
// stub backend's executor store.
//
// Covered:
// - `Node::declare_parameter(name, ParameterValue)` for every store type, the
//   string array included (the store answers one packed text, unpacked in the
//   value's own storage), with the value in effect read back;
// - a value with no store form (not set, a byte array) declares nothing;
// - a launch override is what the declaration answers;
// - a second declaration of the name with another type refuses the boot
//   (`ok()` false), as the typed declaration does;
// - `get_parameter(name)` / `get_parameter(name, Parameter&)`;
// - the descriptor message form, and `NodeParametersInterface`'s methods.

#include "rclcpp/rclcpp.hpp"
#include "rclcpp/fixed_sequence.hpp"
#include "rclcpp/fixed_string.hpp"

extern "C" {
#include "stub_rmw_backend.h"
}

#include <stdio.h>
#include <string.h>

extern "C" void nros_app_register_backends(void);
extern "C" void nros_app_register_backends(void) {
    (void)nros_stub_rmw_register();
}

// The descriptor message, in the shape the codegen emits it.
namespace rcl_interfaces {
namespace msg {
struct FloatingPointRange {
    double from_value = 0.0;
    double to_value = 0.0;
    double step = 0.0;
};
struct IntegerRange {
    int64_t from_value = 0;
    int64_t to_value = 0;
    uint64_t step = 0;
};
struct ParameterDescriptor {
    rclcpp::FixedString<256> name = {};
    uint8_t type_ = {};
    rclcpp::FixedString<256> description = {};
    rclcpp::FixedString<256> additional_constraints = {};
    bool read_only = {};
    bool dynamic_typing = {};
    rclcpp::FixedSequence<FloatingPointRange, 1> floating_point_range = {};
    rclcpp::FixedSequence<IntegerRange, 1> integer_range = {};
};
} // namespace msg
} // namespace rcl_interfaces

namespace {

int g_failures = 0;

void check(bool ok, const char* what) {
    if (!ok) {
        ++g_failures;
        printf("FAIL: %s\n", what);
    }
}

bool eq(double a, double b) {
    return a - b < 1e-9 && b - a < 1e-9;
}

/// Text for a string-array value: anything with `c_str()` and `size()`.
struct Text {
    const char* s;
    size_t n;
    const char* c_str() const { return s; }
    size_t size() const { return n; }
};

} // namespace

// C linkage, spelled out: built with -ffreestanding, clang does not treat
// `main` as the program's entry and mangles it like any other function, so
// the hosted startup code that runs this test finds no `main` to call.
extern "C" int main() {
    nros_stub_rmw_set_accept_entities(true);
    rclcpp::Executor exec;
    check(rclcpp::Executor::create_with_rmw(exec, NROS_STUB_RMW_NAME, nullptr, 0, "i7785b").ok(),
          "executor create on the stub backend");
    // A launch value for `speed`, seeded on the node about to be created.
    check(nros_cpp_declare_param(exec.handle(), 0, "speed", "2.5") == NROS_CPP_RET_OK,
          "seed a launch value");
    rclcpp::Node node;
    check(exec.create_node(node, "fs_params").ok(), "create the node");

    using rclcpp::ParameterValue;

    // Scalars, and the launch value winning over the default.
    check(node.declare_parameter("enabled", ParameterValue(true)).as_bool(), "bool");
    check(node.declare_parameter("count", ParameterValue(7)).as_int() == 7, "integer");
    check(eq(node.declare_parameter("speed", ParameterValue(1.0)).as_double(), 2.5),
          "a launch value is what the declaration answers");
    check(node.declare_parameter("frame", ParameterValue("map")).as_string() == "map", "string");

    // Arrays.
    rclcpp::FixedSequence<double, 4> gains;
    gains.push_back(0.5);
    gains.push_back(1.5);
    const ParameterValue g = node.declare_parameter("gains", ParameterValue(gains));
    check(g.get_type() == rclcpp::PARAMETER_DOUBLE_ARRAY && g.as_double_array().size() == 2 &&
              eq(g.as_double_array()[1], 1.5),
          "double array");
    rclcpp::FixedSequence<int64_t, 4> ids;
    ids.push_back(3);
    ids.push_back(-4);
    ids.push_back(5);
    check(node.declare_parameter("ids", ParameterValue(ids)).as_integer_array().size() == 3,
          "integer array");
    rclcpp::FixedSequence<bool, 4> flags;
    flags.push_back(false);
    flags.push_back(true);
    check(node.declare_parameter("flags", ParameterValue(flags)).as_bool_array()[1], "bool array");

    // A string array, its longest element at the value's full width: the
    // packed text the store answers is unpacked in place, last element first.
    char longest[NROS_CPP_PARAMS_MAX_STRING_VALUE_BYTES + 1];
    memset(longest, 'x', NROS_CPP_PARAMS_MAX_STRING_VALUE_BYTES);
    longest[NROS_CPP_PARAMS_MAX_STRING_VALUE_BYTES] = '\0';
    rclcpp::FixedSequence<Text, 4> names;
    names.push_back(Text{"a", 1});
    names.push_back(Text{"", 0});
    names.push_back(Text{longest, NROS_CPP_PARAMS_MAX_STRING_VALUE_BYTES});
    names.push_back(Text{"tail", 4});
    const ParameterValue sv = node.declare_parameter("names", ParameterValue(names));
    check(sv.get_type() == rclcpp::PARAMETER_STRING_ARRAY && sv.as_string_array().size() == 4,
          "string array: every element");
    check(sv.as_string_array()[0] == "a" && sv.as_string_array()[1] == "" &&
              sv.as_string_array()[2] == longest && sv.as_string_array()[3] == "tail",
          "string array: each element, in order, unpacked intact");

    // Full-width elements first: each slot then starts only a header's width
    // past its own packed text, so an element copied front-to-back would
    // overwrite the text it is still reading.
    rclcpp::FixedSequence<Text, 2> wide;
    longest[0] = 'a';
    wide.push_back(Text{longest, NROS_CPP_PARAMS_MAX_STRING_VALUE_BYTES});
    wide.push_back(Text{longest, NROS_CPP_PARAMS_MAX_STRING_VALUE_BYTES});
    const ParameterValue wv = node.declare_parameter("wide", ParameterValue(wide));
    check(wv.as_string_array().size() == 2 && wv.as_string_array()[0] == longest &&
              wv.as_string_array()[1] == longest,
          "string array: full-width elements unpacked intact");

    // No store form: nothing is declared.
    check(node.declare_parameter("unset", ParameterValue()).get_type() ==
                  rclcpp::PARAMETER_NOT_SET &&
              !node.has_parameter("unset"),
          "a not-set value declares nothing");

    // get_parameter, both spellings.
    rclcpp::Parameter p = node.get_parameter("frame");
    check(p.get_name() == "frame" && p.as_string() == "map", "get_parameter(name)");
    rclcpp::Parameter q;
    check(node.get_parameter("names", q) && q.as_string_array()[3] == "tail",
          "get_parameter(name, Parameter&)");
    check(!node.get_parameter("missing", q) && q.get_type() == rclcpp::PARAMETER_NOT_SET,
          "an undeclared name reads as not set");

    // Through the interface, with a descriptor message.
    rclcpp::node_interfaces::NodeParametersInterface::SharedPtr pi =
        node.get_node_parameters_interface();
    check(pi->has_parameter("count"), "the interface sees the node's parameters");
    rcl_interfaces::msg::ParameterDescriptor d;
    d.description = "limit";
    rcl_interfaces::msg::IntegerRange range;
    range.from_value = 0;
    range.to_value = 10;
    d.integer_range.push_back(range);
    check(pi->declare_parameter("limit", ParameterValue(4), d).as_int() == 4,
          "declare through the interface, with a descriptor message");
    rclcpp::ParameterDescriptor got = rclcpp::parameter_descriptor();
    check(node.describe_parameter("limit", got, nullptr, 0).ok() && got.has_range &&
              got.integer_to == 10,
          "the descriptor's range is attached");
    rclcpp::Parameter r;
    check(pi->get_parameter("limit", r) && r.as_int() == 4 &&
              pi->get_parameter("limit").as_int() == 4,
          "get_parameter through the interface");

    // Declared again with another type: the boot is refused.
    check(node.ok(), "the node is ok before a mismatched declaration");
    (void)node.declare_parameter("count", ParameterValue(1.0));
    check(!node.ok(), "a second declaration with another type refuses the boot");

    if (g_failures != 0) {
        printf("node_parameters_freestanding_runtime: %d failure(s)\n", g_failures);
        return 1;
    }
    printf("node_parameters_freestanding_runtime: OK\n");
    return 0;
}
