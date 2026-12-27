// GitHub #7067 -- nano-ros's tf2 port and the upstream Autoware call sites that
// use it, parsed for a freestanding target (RFC-0156 D5). `just check
// cpp-runtime` compiles this `-ffreestanding`, and `-nostdinc++` against each
// minimal libcpp shim (ThreadX's and Zephyr's), with -Werror. Nothing runs:
// `tf2_port_runtime.cpp` checks the values.
#include "tf2_upstream_call_sites.hpp"

int nros_tf2_freestanding_probe() {
    tf2_call_sites::PoseMsg pose;
    pose.orientation.w = 1.0;
    const tf2_call_sites::PoseMsg moved = tf2_call_sites::calcOffsetPose(pose, 1, 0, 0, 0.5);
    // GitHub #7981 -- tf2::Stamped, through autoware_utils's fromMsg.
    geometry_msgs::msg::PoseStamped stamped;
    stamped.header.frame_id = "map";
    stamped.pose = moved;
    tf2::Stamped<tf2::Transform> st;
    tf2::fromMsg(stamped, st);
    const geometry_msgs::msg::TransformStamped back = tf2::toMsg(st);
    if (tf2_ros::toMsg(st.stamp_).sec != back.header.stamp.sec) return 2;
    return tf2_call_sites::yawOf(moved) > 0.0 ? 0 : 1;
}
