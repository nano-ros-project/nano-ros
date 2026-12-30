// GitHub #7786 -- MUST COMPILE, freestanding (`-ffreestanding -fno-exceptions
// -fno-rtti`, no NROS_CPP_STD), against an archive built with the
// `param-client` feature (the `parameter_client` capability): every call of
// rclcpp::SyncParametersClient, with every way of naming the parameters, and
// what each call returns read back. `just check cpp-headers` compiles it.
//
// With `-DNROS_PARAMS_CLIENT_HOSTED` (and `-DNROS_CPP_STD=1`) it compiles the
// hosted half too: std::chrono timeouts, std::string names, the deduced
// conversions to std::vector, and AsyncParametersClient.

#include <rclcpp/rclcpp.hpp>

#if defined(NROS_PARAMS_CLIENT_HOSTED)
#include <chrono>
#include <string>
#include <vector>
// The generated message, where a ROS 2 install is on the include path: the
// descriptor list converts into a vector of it. Run by hand with
// -I/opt/ros/<distro>/include/{rcl_interfaces,rosidl_runtime_cpp,...}.
#if __has_include(<rcl_interfaces/msg/parameter_descriptor.hpp>)
#include <rcl_interfaces/msg/parameter_descriptor.hpp>
#define NROS_PARAMS_CLIENT_HAS_RCL_INTERFACES 1
#endif

// A stand-in with the message's members, so the conversion is compiled on a
// host with no ROS 2 install too.
struct MessageShapedDescriptor {
    struct FloatingPointRange {
        double from_value, to_value, step;
    };
    struct IntegerRange {
        int64_t from_value, to_value;
        uint64_t step;
    };
    std::string name;
    uint8_t type = 0;
    std::string description;
    std::string additional_constraints;
    bool read_only = false;
    bool dynamic_typing = false;
    std::vector<FloatingPointRange> floating_point_range;
    std::vector<IntegerRange> integer_range;
};
#endif

// Only compiled, never run: the probe checks that every call is spelled.
int use(rclcpp::Node* node) {
    rclcpp::SyncParametersClient client(node, "/remote");
    rclcpp::SyncParametersClient self(node);
    int sum = client.is_valid() ? 1 : 0;
    sum += self.service_is_ready() ? 1 : 0;
    sum += client.wait_for_service(1000) ? 1 : 0;

    // names: an initializer list of literals, an array, a timeout or none.
    rclcpp::ParameterList list = client.get_parameters({"a", "bb"}, 500);
    const char* names[] = {"a", "b", "c"};
    rclcpp::ParameterList list2 = client.get_parameters(names);
    sum += static_cast<int>(list.size() + list2.size());
    for (const auto& p : list) {
        sum += static_cast<int>(p.get_type());
        sum += static_cast<int>(p.get_name().size());
        sum += static_cast<int>(p.as_int());
    }
    const rclcpp::Parameter first = list[0];
    sum += first.as_bool() ? 1 : 0;
    rclcpp::Parameter in_place;
    sum += list.fill(1, in_place) ? 1 : 0;

    sum += client.get_parameter<int>("a");
    sum += static_cast<int>(client.get_parameter<double>("b", 2.5));
    sum += client.has_parameter("a") ? 1 : 0;

    // set: an initializer list of Parameters, and an array of them.
    rclcpp::SetParametersResults results =
        client.set_parameters({rclcpp::Parameter("a", 1), rclcpp::Parameter("b", "text")}, 500);
    for (const auto& r : results) {
        sum += r.successful ? 1 : 0;
        sum += static_cast<int>(r.reason.size());
    }
    static rclcpp::Parameter params[2] = {rclcpp::Parameter("x", 3.0),
                                          rclcpp::Parameter("y", true)};
    sum += static_cast<int>(client.set_parameters(params).size());
    const rclcpp::SetParametersAtomicallyResult atomic =
        client.set_parameters_atomically(params, 100);
    const rclcpp::SetParametersAtomicallyResult copied = atomic;
    sum += atomic.successful ? 1 : 0;
    sum += copied.reason == "" ? 1 : 0;
    sum += static_cast<int>(copied.reason.size());

    const rclcpp::ListParametersResult listed = client.list_parameters({"a", "b."}, 0, 250);
    for (const auto& n : listed.names)
        sum += static_cast<int>(n.size());
    for (const auto& p : listed.prefixes)
        sum += p == "b" ? 1 : 0;

    // describe: every field, by upstream's member names.
    const rclcpp::ParameterDescriptorList descs = client.describe_parameters({"a", "b"}, 250);
    for (const auto& d : descs) {
        sum += static_cast<int>(d.name.size() + d.description.size() +
                                d.additional_constraints.size());
        sum += d.type + (d.read_only ? 1 : 0) + (d.dynamic_typing ? 1 : 0);
        if (!d.floating_point_range.empty()) {
            sum += static_cast<int>(d.floating_point_range[0].from_value +
                                    d.floating_point_range[0].to_value +
                                    d.floating_point_range[0].step);
        }
        if (d.integer_range.size() == 1) {
            sum += static_cast<int>(d.integer_range[0].from_value + d.integer_range[0].to_value +
                                    static_cast<int64_t>(d.integer_range[0].step));
        }
    }
    sum += static_cast<int>(client.describe_parameters(names).size());

    const rclcpp::ParameterTypeList types = client.get_parameter_types({"a"});
    for (const auto t : types)
        sum += t == rclcpp::PARAMETER_INTEGER ? 1 : 0;

#if defined(NROS_PARAMS_CLIENT_HOSTED)
    using namespace std::chrono_literals;
    sum += client.wait_for_service(1s) ? 1 : 0;
    const std::vector<std::string> wanted = {"a", "b"};
    std::vector<rclcpp::Parameter> values = client.get_parameters(wanted, 100ms);
    const std::vector<rclcpp::Parameter> setting = {rclcpp::Parameter("a", 2)};
    // The results' reasons are views of the list's bytes: keep the list.
    const rclcpp::SetParametersResults set_list = client.set_parameters(setting, 1s);
    std::vector<rclcpp::SetParametersResult> set_results = set_list;
    std::string first_reason = set_list[0].reason;
    sum += first_reason.size();
    std::vector<std::string> listed_names = client.list_parameters(wanted, 1, 1s).names;
    std::vector<rclcpp::ParameterType> listed_types = client.get_parameter_types(wanted);
    sum += client.get_parameter<std::string>(std::string("s"), std::string("default")).size();
    sum += static_cast<int>(values.size() + set_results.size() + listed_names.size() +
                            listed_types.size());

    auto shared = std::make_shared<rclcpp::SyncParametersClient>(node, std::string("remote"));
    sum += shared->is_valid() ? 1 : 0;

    auto async = std::make_shared<rclcpp::AsyncParametersClient>(node, "remote");
    sum += async->wait_for_service(1s) ? 1 : 0;
    auto got = async->get_parameters({"a", "b"});
    if (got.wait_for(1s) == std::future_status::ready) sum += got.get().size();
    auto set = async->set_parameters(
        setting, [](rclcpp::AsyncParametersClient::SharedFuture<rclcpp::SetParametersResults> f) {
            (void)f.get().size();
        });
    sum += set.valid() ? 1 : 0;
    auto atomic_async = async->set_parameters_atomically(setting);
    sum += atomic_async.get().successful ? 1 : 0;
    auto listed_async = async->list_parameters({"a"}, 0);
    sum += listed_async.get().names.size();
    auto types_async = async->get_parameter_types(wanted);
    sum += types_async.get().size();
    auto descs_async = async->describe_parameters({"a"});
    sum += descs_async.get().size();

    // The descriptors convert into upstream's vector (views: keep the list).
    const rclcpp::ParameterDescriptorList described = client.describe_parameters(wanted, 1s);
    std::vector<MessageShapedDescriptor> shaped = described;
    sum += shaped.size();
#if defined(NROS_PARAMS_CLIENT_HAS_RCL_INTERFACES)
    std::vector<rcl_interfaces::msg::ParameterDescriptor> messages = described;
    sum += messages.size();
#endif
#endif
    return sum;
}

int main() {
    return 0;
}
