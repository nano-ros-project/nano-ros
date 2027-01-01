/// @file main.cpp
/// @brief C++ parameter client example: read and set ANOTHER node's parameters.
///
/// `rclcpp::SyncParametersClient` talks to the six `rcl_interfaces/srv/*`
/// parameter services of a remote node. This program asks a node that declares
/// two integer parameters, `rate` and `stepped` (`stepped` with the range
/// 0..100, step 5), and does what `ros2 param` does, from C++:
///
///  1. waits for the remote node's parameter services;
///  2. lists its parameters;
///  3. gets `rate` and `stepped`;
///  4. describes `stepped` (its range and description);
///  5. sets `rate` to 20;
///  6. sets `stepped` to 12, which is off its step, so the node refuses it and
///     says why;
///  7. gets `rate` back.
///
/// Each step prints one `param_client:` line. The program exits 0 when every
/// call got a reply (a refusal is a reply), and 1 otherwise.
///
/// Which node it asks: `NROS_PARAM_TARGET` where there is an environment,
/// `/alpha` otherwise. Any node declaring the two parameters answers, for
/// example a stock rclpy node:
///
/// ```console
/// $ python3 - <<'EOF' &
/// import rclpy
/// from rclpy.node import Node
/// from rcl_interfaces.msg import IntegerRange, ParameterDescriptor
/// rclpy.init(); n = Node("alpha")
/// n.declare_parameter("rate", 10)
/// n.declare_parameter("stepped", 10, ParameterDescriptor(
///     description="a step-5 lattice",
///     integer_range=[IntegerRange(from_value=0, to_value=100, step=5)]))
/// rclpy.spin(n)
/// EOF
/// $ ./cpp_parameter_client
/// ```
///
/// The code is freestanding (no `std::string`, no `std::vector`, no
/// exceptions), so the same file runs on a board.

#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>

#include <rclcpp/rclcpp.hpp>

namespace {

/// How long to wait for the remote node's six services. A board boots, brings
/// its network up and opens its session first.
constexpr int kServiceBudgetMs = 30000;
/// How long to wait for each reply.
constexpr int kReplyBudgetMs = 5000;

const char* target_node() {
#if defined(NROS_CPP_STD) || (__STDC_HOSTED__ + 0)
    // Host only: a board has no environment, and newlib's freestanding
    // <stdlib.h> declares no getenv.
    const char* t = getenv("NROS_PARAM_TARGET");
    if (t != nullptr && *t != '\0') return t;
#endif
    return "/alpha";
}

/// Print one integer parameter as `<name>=<value>`, or `<name>=<type>` when
/// it is not an integer (`PARAMETER_NOT_SET` for a name the node lacks).
void print_value(const char* step, const rclcpp::Parameter& p) {
    if (p.get_type() == rclcpp::PARAMETER_INTEGER) {
        printf("param_client: %s %s=%ld\n", step, p.get_name().c_str(),
               static_cast<long>(p.as_int()));
    } else {
        printf("param_client: %s %s type=%s\n", step, p.get_name().c_str(), p.get_type_name());
    }
}

int run() {
    if (!rclcpp::init_in().ok()) {
        printf("param_client: FAILED init\n");
        return 1;
    }
    rclcpp::Node node;
    if (!rclcpp::create_node(node, "param_client").ok()) {
        printf("param_client: FAILED create_node\n");
        return 1;
    }

    const char* target = target_node();
    rclcpp::SyncParametersClient client(&node, target);
    if (!client.is_valid()) {
        printf("param_client: FAILED create client\n");
        return 1;
    }

    // 1. wait for the remote node's parameter services.
    if (!client.wait_for_service(kServiceBudgetMs)) {
        printf("param_client: FAILED wait_for_service %s\n", target);
        return 1;
    }
    printf("param_client: services ready %s\n", target);
    int failed = 0;

    // 2. list: no prefixes, every depth.
    {
        const rclcpp::ListParametersResult listed =
            client.list_parameters(std::initializer_list<const char*>{}, 0, kReplyBudgetMs);
        if (listed.names.empty()) {
            printf("param_client: FAILED list\n");
            ++failed;
        }
        for (const auto& name : listed.names) {
            printf("param_client: list %.*s\n", static_cast<int>(name.size()), name.c_str());
        }
    }

    // 3. get both.
    {
        const rclcpp::ParameterList got =
            client.get_parameters({"rate", "stepped"}, kReplyBudgetMs);
        if (got.size() != 2) {
            printf("param_client: FAILED get\n");
            ++failed;
        }
        for (const auto& p : got) {
            print_value("get", p);
        }
    }

    // 4. describe `stepped`: its description and its integer range.
    {
        const rclcpp::ParameterDescriptorList described =
            client.describe_parameters({"stepped"}, kReplyBudgetMs);
        if (described.size() != 1) {
            printf("param_client: FAILED describe\n");
            ++failed;
        } else {
            const rclcpp::ParameterDescriptorView d = described[0];
            printf("param_client: describe %.*s description=%.*s\n",
                   static_cast<int>(d.name.size()), d.name.c_str(),
                   static_cast<int>(d.description.size()), d.description.c_str());
            if (!d.integer_range.empty()) {
                printf("param_client: describe %.*s range=%ld..%ld step=%lu\n",
                       static_cast<int>(d.name.size()), d.name.c_str(),
                       static_cast<long>(d.integer_range[0].from_value),
                       static_cast<long>(d.integer_range[0].to_value),
                       static_cast<unsigned long>(d.integer_range[0].step));
            }
        }
    }

    // 5. set `rate` to 20, and 6. set `stepped` off its step. Each parameter
    // is set on its own, so the second refusal does not undo the first.
    {
        const rclcpp::SetParametersResults set = client.set_parameters(
            {rclcpp::Parameter("rate", 20), rclcpp::Parameter("stepped", 12)}, kReplyBudgetMs);
        if (set.size() != 2) {
            printf("param_client: FAILED set\n");
            ++failed;
        } else {
            printf("param_client: set rate=20 %s\n", set[0].successful ? "accepted" : "refused");
            const rclcpp::SetParametersResult off_step = set[1];
            printf("param_client: set stepped=12 %s reason=%.*s\n",
                   off_step.successful ? "accepted" : "refused",
                   static_cast<int>(off_step.reason.size()), off_step.reason.c_str());
        }
    }

    // 7. read `rate` back.
    {
        const rclcpp::ParameterList again = client.get_parameters({"rate"}, kReplyBudgetMs);
        if (again.size() != 1) {
            printf("param_client: FAILED get after set\n");
            ++failed;
        } else {
            print_value("get after set", again[0]);
        }
    }

    printf("param_client: done, %d failed\n", failed);
    rclcpp::shutdown();
    return failed == 0 ? 0 : 1;
}

} // namespace

int main(int argc, char** argv) {
    (void)argc;
    (void)argv;
    // Line-buffer stdout: glibc full-buffers non-tty stdout, so when piped to
    // a test harness each line must flush on its newline.
#ifdef _IOLBF
    setvbuf(stdout, nullptr, _IOLBF, 0);
#endif
    return run();
}
