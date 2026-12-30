// GitHub #7785 -- upstream `tf2_ros::CreateTimerROS`, compiled unchanged
// against nano-ros's node-interface slices and free `rclcpp::create_timer`,
// then run on the stub backend.
//
// The two classes and every method body in the "upstream" block below are
// tf2_ros's (ros2/geometry2, humble: include/tf2_ros/create_timer_interface.hpp,
// include/tf2_ros/create_timer_ros.hpp, src/create_timer_ros.cpp; BSD-3-Clause,
// Open Source Robotics Foundation), copied as written, includes included as
// upstream spells them. Three things are not upstream's, all outside the
// classes: the three headers are one file here; `TF2_ROS_PUBLIC` is defined
// empty (upstream's `visibility_control.hpp`); and `tf2::Duration` is
// nano-ros's tf2 port (`packages/api/nros-tf2`), where upstream's is
// `std::chrono::nanoseconds`.
//
// The run below checks what a tf2 `Buffer` relies on: a created timer fires
// with its own handle, `cancel` stops it, `reset` restarts it, `remove` drops
// it, two timers fire independently, and a handle that does not exist throws
// `InvalidTimerHandleException`. It also checks
// `NodeTopicsInterface::resolve_topic_name`.

#include <cstdio>
#include <ctime>
#include <memory>
#include <string>

#include "tf2/time.hpp"

#include "rclcpp/rclcpp.hpp"

extern "C" {
#include "stub_rmw_backend.h"
}

#define TF2_ROS_PUBLIC

// ---- upstream: tf2_ros/create_timer_interface.hpp ---------------------------

#include <functional>
#include <memory>
#include <stdexcept>
#include <string>

namespace tf2_ros
{

using TimerHandle = uint64_t;
using TimerCallbackType = std::function<void (const TimerHandle &)>;

class CreateTimerInterfaceException : public std::runtime_error
{
public:
  TF2_ROS_PUBLIC
  explicit CreateTimerInterfaceException(const std::string & errorDescription)
  : std::runtime_error(errorDescription)
  {
  }
};

class InvalidTimerHandleException : public std::runtime_error
{
public:
  TF2_ROS_PUBLIC
  explicit InvalidTimerHandleException(const std::string & description)
  : std::runtime_error(description)
  {
  }
};

class CreateTimerInterface
{
public:
  using SharedPtr = std::shared_ptr<CreateTimerInterface>;
  using ConstSharedPtr = std::shared_ptr<const CreateTimerInterface>;
  using UniquePtr = std::unique_ptr<CreateTimerInterface>;

  TF2_ROS_PUBLIC
  virtual
  ~CreateTimerInterface() = default;

  TF2_ROS_PUBLIC
  virtual TimerHandle
  createTimer(
    rclcpp::Clock::SharedPtr clock,
    const tf2::Duration & period,
    TimerCallbackType callback) = 0;

  TF2_ROS_PUBLIC
  virtual void
  cancel(const TimerHandle & timer_handle) = 0;

  TF2_ROS_PUBLIC
  virtual void
  reset(const TimerHandle & timer_handle) = 0;

  TF2_ROS_PUBLIC
  virtual void
  remove(const TimerHandle & timer_handle) = 0;
};  // class CreateTimerInterface

}  // namespace tf2_ros

// ---- upstream: tf2_ros/create_timer_ros.hpp ---------------------------------

#include <mutex>
#include <unordered_map>

namespace tf2_ros
{

class CreateTimerROS : public CreateTimerInterface
{
public:
  TF2_ROS_PUBLIC
  CreateTimerROS(
    rclcpp::node_interfaces::NodeBaseInterface::SharedPtr node_base,
    rclcpp::node_interfaces::NodeTimersInterface::SharedPtr node_timers,
    rclcpp::CallbackGroup::SharedPtr callback_group = nullptr);

  virtual ~CreateTimerROS() = default;

  TF2_ROS_PUBLIC
  TimerHandle
  createTimer(
    rclcpp::Clock::SharedPtr clock,
    const tf2::Duration & period,
    TimerCallbackType callback) override;

  TF2_ROS_PUBLIC
  void
  cancel(const TimerHandle & timer_handle) override;

  TF2_ROS_PUBLIC
  void
  reset(const TimerHandle & timer_handle) override;

  TF2_ROS_PUBLIC
  void
  remove(const TimerHandle & timer_handle) override;

private:
  void
  cancelNoLock(const TimerHandle & timer_handle);

  void
  timerCallback(
    const TimerHandle & timer_handle,
    TimerCallbackType callback);

  rclcpp::node_interfaces::NodeBaseInterface::SharedPtr node_base_;
  rclcpp::node_interfaces::NodeTimersInterface::SharedPtr node_timers_;
  TimerHandle next_timer_handle_index_;
  std::unordered_map<TimerHandle, rclcpp::TimerBase::SharedPtr> timers_map_;
  std::mutex timers_map_mutex_;

  rclcpp::CallbackGroup::SharedPtr callback_group_;
};  // class CreateTimerROS

}  // namespace tf2_ros

// ---- upstream: src/create_timer_ros.cpp -------------------------------------

#include "rclcpp/create_timer.hpp"

namespace tf2_ros
{

CreateTimerROS::CreateTimerROS(
  rclcpp::node_interfaces::NodeBaseInterface::SharedPtr node_base,
  rclcpp::node_interfaces::NodeTimersInterface::SharedPtr node_timers,
  rclcpp::CallbackGroup::SharedPtr callback_group)
: node_base_(node_base), node_timers_(node_timers), next_timer_handle_index_(0),
  callback_group_(callback_group)
{
}

TimerHandle
CreateTimerROS::createTimer(
  rclcpp::Clock::SharedPtr clock,
  const tf2::Duration & period,
  TimerCallbackType callback)
{
  std::lock_guard<std::mutex> lock(timers_map_mutex_);
  auto timer_handle_index = next_timer_handle_index_++;
  auto timer = rclcpp::create_timer<std::function<void()>>(
    node_base_,
    node_timers_,
    clock,
    period,
    std::bind(&CreateTimerROS::timerCallback, this, timer_handle_index, callback),
    callback_group_);
  timers_map_[timer_handle_index] = timer;
  return timer_handle_index;
}

void
CreateTimerROS::cancel(const TimerHandle & timer_handle)
{
  std::lock_guard<std::mutex> lock(timers_map_mutex_);
  cancelNoLock(timer_handle);
}

void
CreateTimerROS::reset(const TimerHandle & timer_handle)
{
  std::lock_guard<std::mutex> lock(timers_map_mutex_);
  try {
    timers_map_.at(timer_handle)->reset();
  } catch (const std::out_of_range &) {
    throw InvalidTimerHandleException("Invalid timer handle in reset()");
  }
}

void
CreateTimerROS::remove(const TimerHandle & timer_handle)
{
  std::lock_guard<std::mutex> lock(timers_map_mutex_);
  try {
    cancelNoLock(timer_handle);
  } catch (const InvalidTimerHandleException &) {
    throw InvalidTimerHandleException("Invalid timer handle in remove()");
  }
  timers_map_.erase(timer_handle);
}

void
CreateTimerROS::cancelNoLock(const TimerHandle & timer_handle)
{
  try {
    timers_map_.at(timer_handle)->cancel();
  } catch (const std::out_of_range &) {
    throw InvalidTimerHandleException("Invalid timer handle in cancel()");
  }
}

void
CreateTimerROS::timerCallback(
  const TimerHandle & timer_handle,
  TimerCallbackType callback)
{
  callback(timer_handle);
}

}  // namespace tf2_ros

// ---- the run ----------------------------------------------------------------

extern "C" void nros_app_register_backends(void);
extern "C" void nros_app_register_backends(void) {
    nros_stub_rmw_set_accept_entities(true);
    (void)nros_stub_rmw_register();
}

namespace {

int g_failures = 0;
void check(bool ok, const char* what) {
    if (!ok) {
        ++g_failures;
        std::printf("FAIL: %s\n", what);
    }
}

template <typename P> bool spin_until(const std::shared_ptr<rclcpp::Node>& node, P pred) {
    for (int i = 0; i < 400; ++i) {
        rclcpp::spin_some(node);
        if (pred()) return true;
        struct timespec ts = {0, 5 * 1000 * 1000};
        nanosleep(&ts, nullptr);
    }
    return false;
}

/// Spin for `ms` without a condition.
void spin_for(const std::shared_ptr<rclcpp::Node>& node, int ms) {
    for (int i = 0; i < ms / 5; ++i) {
        rclcpp::spin_some(node);
        struct timespec ts = {0, 5 * 1000 * 1000};
        nanosleep(&ts, nullptr);
    }
}

} // namespace

int main(int, char**) {
    // One remap, so `resolve_topic_name` is seen to apply it and
    // `only_expand` to skip it.
    char a0[] = "tf2_ros_create_timer_port_runtime";
    char a1[] = "--ros-args";
    char a2[] = "-r";
    char a3[] = "remapped_in:=/remapped_out";
    char a4[] = "--";
    char* args[] = {a0, a1, a2, a3, a4, nullptr};
    rclcpp::init(5, args);
    {
        auto node = rclcpp::Node::make_shared("timer_port");
        check(node->ok(), "the node constructs");

        // NodeTopicsInterface::resolve_topic_name, into a std::string as
        // upstream's return is.
        rclcpp::node_interfaces::NodeTopicsInterface::SharedPtr topics =
            node->get_node_topics_interface();
        std::string relative = topics->resolve_topic_name("chatter");
        std::string private_name = topics->resolve_topic_name(std::string("~/state"));
        std::string expanded = topics->resolve_topic_name("chatter", true);
        check(relative == "/chatter", "a relative name resolves under the root namespace");
        check(private_name == "/timer_port/state", "`~` resolves to the node's own name");
        check(expanded == "/chatter", "only_expand expands");
        std::string remapped = topics->resolve_topic_name("remapped_in");
        std::string unmapped = topics->resolve_topic_name("remapped_in", true);
        check(remapped == "/remapped_out", "a remap rule applies");
        check(unmapped == "/remapped_in", "only_expand does not apply the remap");
        check(topics->get_node_base_interface().node() == node.get(),
              "the topics slice names its base slice");

        tf2_ros::CreateTimerROS timers(node->get_node_base_interface(),
                                       node->get_node_timers_interface());
        int fired[2] = {0, 0};
        tf2_ros::TimerHandle seen = 99;
        tf2_ros::TimerHandle a = timers.createTimer(
            node->get_clock(), tf2::Duration(20 * 1000 * 1000),
            [&](const tf2_ros::TimerHandle& h) {
                seen = h;
                ++fired[0];
            });
        tf2_ros::TimerHandle b = timers.createTimer(node->get_clock(),
                                                    tf2::Duration(30 * 1000 * 1000),
                                                    [&](const tf2_ros::TimerHandle&) {
                                                        ++fired[1];
                                                    });
        check(a == 0 && b == 1, "handles count from 0");
        check(spin_until(node, [&]() { return fired[0] >= 2 && fired[1] >= 2; }),
              "both timers fire");
        check(seen == a, "the callback is handed its own timer's handle");

        timers.cancel(a);
        const int a_at_cancel = fired[0];
        const int b_at_cancel = fired[1];
        spin_for(node, 150);
        check(fired[0] == a_at_cancel, "a cancelled timer does not fire");
        check(fired[1] > b_at_cancel, "...and the other keeps firing");

        timers.reset(a);
        check(spin_until(node, [&]() { return fired[0] > a_at_cancel; }),
              "reset restarts a cancelled timer");

        timers.remove(b);
        const int b_at_remove = fired[1];
        spin_for(node, 150);
        check(fired[1] == b_at_remove, "a removed timer does not fire");

        bool threw = false;
        try {
            timers.reset(b);
        } catch (const tf2_ros::InvalidTimerHandleException&) {
            threw = true;
        }
        check(threw, "reset of a removed handle throws InvalidTimerHandleException");
    }
    rclcpp::shutdown();
    if (g_failures != 0) {
        std::printf("tf2_ros_create_timer_port_runtime: %d failure(s)\n", g_failures);
        return 1;
    }
    std::printf("tf2_ros_create_timer_port_runtime: OK\n");
    return 0;
}
