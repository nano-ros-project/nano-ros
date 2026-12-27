// GitHub #7067 -- the values nano-ros's tf2 port computes, against known
// answers (RFC-0156 D7). A RUN: exits non-zero naming the first wrong value.
//
// Every check goes through `tf2_upstream_call_sites.hpp`, i.e. through the
// upstream Autoware code a port compiles, so what is checked is what a ported
// controller computes. Negative controls, measured: swapping `x` and `w` in
// `fromMsg(Quaternion)` fails the yaw cases; dropping `out.w` from
// `toMsg(Quaternion)` fails the round trip.
//
// `just check ported-upstream-parity` builds this same file, unchanged,
// against the ROS 2 install's own tf2 and tf2_geometry_msgs.

#include <cmath>
#include <cstdio>
#include <cstring>

#include "tf2_upstream_call_sites.hpp"

namespace {

int failures = 0;

void expect_str(const char* what, const char* got, const char* want) {
    if (std::strcmp(got, want) != 0) {
        std::fprintf(stderr, "FAIL %s: got \"%s\", want \"%s\"\n", what, got, want);
        ++failures;
    }
}

void expect_near(const char* what, double got, double want, double tol = 1e-12) {
    if (!(std::fabs(got - want) <= tol)) {
        std::fprintf(stderr, "FAIL %s: got %.17g, want %.17g\n", what, got, want);
        ++failures;
    }
}

geometry_msgs::msg::Quaternion from_rpy(double r, double p, double y) {
    tf2::Quaternion q;
    q.setRPY(r, p, y);
    return tf2::toMsg(q);
}

} // namespace

int main() {
    using namespace tf2_call_sites;
    const double pi = 3.14159265358979323846;

    // tf2::getYaw, as `tf2::getYaw(pose.orientation)` calls it.
    const double yaws[] = {0.0, 0.5, -2.5, pi / 2, 3.0};
    for (double yaw : yaws) {
        PoseMsg pose;
        pose.orientation = from_rpy(0, 0, yaw);
        expect_near("getYaw(pose.orientation)", yawOf(pose), yaw);
    }
    // A pure yaw quaternion written out, with no tf2 on the way in: (0, 0,
    // sin(t/2), cos(t/2)) is a yaw of t.
    {
        QuaternionMsg q;
        q.z = std::sin(0.7 / 2);
        q.w = std::cos(0.7 / 2);
        expect_near("getYaw(z = sin, w = cos)", tf2::getYaw(q), 0.7);
        // Upstream normalises inside getYaw, so a scaled quaternion is the same yaw.
        q.z *= 3;
        q.w *= 3;
        expect_near("getYaw(scaled quaternion)", tf2::getYaw(q), 0.7);
    }
    // getEulerYPR and the Matrix3x3 call sites agree on roll, pitch, yaw.
    {
        const QuaternionMsg q = from_rpy(0.1, 0.2, 0.3);
        double yaw = 0, pitch = 0, roll = 0;
        tf2::getEulerYPR(q, yaw, pitch, roll);
        expect_near("getEulerYPR yaw", yaw, 0.3);
        expect_near("getEulerYPR pitch", pitch, 0.2);
        expect_near("getEulerYPR roll", roll, 0.1);
        const Vector3Msg rpy = getRPY(q);
        expect_near("getRPY x", rpy.x, 0.1);
        expect_near("getRPY y", rpy.y, 0.2);
        expect_near("getRPY z", rpy.z, 0.3);
        expect_near("getPitchByPose", getPitchByPose(q), 0.2);
    }

    // Round trips: msg -> tf2 -> msg is the identity, field by field.
    {
        QuaternionMsg m;
        m.x = 0.1;
        m.y = -0.2;
        m.z = 0.3;
        m.w = 0.9;
        tf2::Quaternion q;
        tf2::fromMsg(m, q);
        const QuaternionMsg back = tf2::toMsg(q);
        expect_near("quaternion round trip x", back.x, m.x, 0);
        expect_near("quaternion round trip y", back.y, m.y, 0);
        expect_near("quaternion round trip z", back.z, m.z, 0);
        expect_near("quaternion round trip w", back.w, m.w, 0);
        const QuaternionMsg conv = viaConvert(fromConvert(m));
        expect_near("convert round trip x", conv.x, m.x, 0);
        expect_near("convert round trip w", conv.w, m.w, 0);
    }
    {
        PoseMsg p;
        p.position.x = 1.5;
        p.position.y = -2.0;
        p.position.z = 0.25;
        p.orientation = from_rpy(0, 0, 1.0);
        tf2::Transform t;
        tf2::fromMsg(p, t);
        PoseMsg back;
        tf2::toMsg(t, back);
        expect_near("pose round trip x", back.position.x, 1.5, 0);
        expect_near("pose round trip y", back.position.y, -2.0, 0);
        expect_near("pose round trip z", back.position.z, 0.25, 0);
        // tf2::Transform holds the rotation as a Matrix3x3, so the quaternion
        // comes back through getRotation() to within rounding, as upstream's.
        expect_near("pose round trip qz", back.orientation.z, p.orientation.z, 1e-15);
        expect_near("pose round trip qw", back.orientation.w, p.orientation.w, 1e-15);

        geometry_msgs::msg::Point pt;
        tf2::toMsg(tf2::Vector3(4, 5, 6), pt);
        tf2::Vector3 v;
        tf2::fromMsg(pt, v);
        expect_near("point round trip", v.y(), 5, 0);
        const Vector3Msg vm = tf2::toMsg(tf2::Vector3(7, 8, 9));
        tf2::fromMsg(vm, v);
        expect_near("vector3 round trip", v.z(), 9, 0);
    }

    // Composition: a pose at (1, 0) facing +y, offset 1 m forward, is at (1, 1)
    // still facing +y; then turned a further pi/2 it faces -x.
    {
        PoseMsg p;
        p.position.x = 1;
        p.orientation = from_rpy(0, 0, pi / 2);
        const PoseMsg moved = calcOffsetPose(p, 1, 0, 0, 0);
        expect_near("offset x", moved.position.x, 1, 1e-12);
        expect_near("offset y", moved.position.y, 1, 1e-12);
        expect_near("offset yaw", yawOf(moved), pi / 2);
        const PoseMsg turned = calcOffsetPose(p, 0, 0, 0, pi / 2);
        expect_near("turned yaw", std::fabs(yawOf(turned)), pi);
    }

    // Interpolation: halfway between yaw 0 and yaw 1 is yaw 0.5, both spellings.
    {
        const QuaternionMsg a = from_rpy(0, 0, 0);
        const QuaternionMsg b = from_rpy(0, 0, 1.0);
        expect_near("tf2::slerp halfway", tf2::getYaw(slerp(a, b, 0.5)), 0.5);
        expect_near("Quaternion::slerp halfway", tf2::getYaw(lerpOrientation(a, b, 0.5)), 0.5);
    }

    // The quaternion operators geometry.cpp spells.
    {
        const QuaternionMsg a = from_rpy(0, 0, 0.4);
        const QuaternionMsg b = from_rpy(0, 0, 0.1);
        expect_near("a - b is the relative yaw", tf2::getYaw(minus(a, b)), 0.3);
        expect_near("-a negates w", negate(a).w, -a.w, 0);
        expect_near("a + a doubles z", plus(a, a).z, 2 * a.z, 0);
    }

    // getTransformIdentity, through tf2::convert.
    {
        const TransformMsg id = identity();
        expect_near("identity w", id.rotation.w, 1, 0);
        expect_near("identity x", id.translation.x, 0, 0);
    }

    // tf2::Stamped and the stamp conversions (GitHub #7981): autoware_utils's
    // fromMsg(PoseStamped, Stamped<Transform>&), then the tf2_geometry_msgs
    // round trips. Every string is read through `c_str()` and every stamp
    // through `tf2_ros::toMsg`, which both the port and upstream have.
    {
        geometry_msgs::msg::PoseStamped ps;
        ps.header.stamp.sec = 12;
        ps.header.stamp.nanosec = 345678901;
        ps.header.frame_id = "map";
        ps.pose.position.x = 1.0;
        ps.pose.position.y = -2.0;
        ps.pose.position.z = 0.5;
        ps.pose.orientation = from_rpy(0, 0, 0.6);
        tf2::Stamped<tf2::Transform> st;
        tf2::fromMsg(ps, st);
        expect_str("PoseStamped frame_id_", st.frame_id_.c_str(), "map");
        const builtin_interfaces::msg::Time t = tf2_ros::toMsg(st.stamp_);
        expect_near("PoseStamped stamp sec", t.sec, 12, 0);
        expect_near("PoseStamped stamp nanosec", t.nanosec, 345678901, 0);
        expect_near("PoseStamped stamp seconds", tf2::timeToSec(st.stamp_), 12.345678901, 1e-9);
        expect_near("PoseStamped origin x", st.getOrigin().getX(), 1.0, 0);
        expect_near("PoseStamped origin y", st.getOrigin().getY(), -2.0, 0);
        expect_near("PoseStamped origin z", st.getOrigin().getZ(), 0.5, 0);
        expect_near("PoseStamped yaw", tf2::getYaw(st.getRotation()), 0.6);

        // Stamped<Transform> -> TransformStamped -> Stamped<Transform>.
        const geometry_msgs::msg::TransformStamped ts = tf2::toMsg(st);
        expect_str("TransformStamped frame_id", ts.header.frame_id.c_str(), "map");
        expect_near("TransformStamped stamp sec", ts.header.stamp.sec, 12, 0);
        expect_near("TransformStamped stamp nanosec", ts.header.stamp.nanosec, 345678901, 0);
        expect_near("TransformStamped translation y", ts.transform.translation.y, -2.0, 0);
        tf2::Stamped<tf2::Transform> back;
        tf2::fromMsg(ts, back);
        expect_near("Stamped<Transform> round trip equal", back == st ? 1 : 0, 1, 0);
        back.frame_id_ = "odom";
        expect_near("a different frame_id_ is unequal", back == st ? 1 : 0, 0, 0);
    }
    {
        tf2::Quaternion q;
        q.setRPY(0.1, 0.2, 0.3);
        const tf2::Stamped<tf2::Quaternion> sq(q, tf2::timeFromSec(3.25), "base_link");
        const geometry_msgs::msg::QuaternionStamped qs = tf2::toMsg(sq);
        expect_str("QuaternionStamped frame_id", qs.header.frame_id.c_str(), "base_link");
        expect_near("QuaternionStamped stamp sec", qs.header.stamp.sec, 3, 0);
        expect_near("QuaternionStamped stamp nanosec", qs.header.stamp.nanosec, 250000000, 0);
        expect_near("QuaternionStamped w", qs.quaternion.w, q.getW(), 0);
        tf2::Stamped<tf2::Quaternion> back;
        tf2::fromMsg(qs, back);
        expect_str("Stamped<Quaternion> frame_id_", back.frame_id_.c_str(), "base_link");
        expect_near("Stamped<Quaternion> round trip equal", back == sq ? 1 : 0, 1, 0);
    }
    {
        const tf2::Stamped<tf2::Transform> unset;
        expect_str("default frame_id_", unset.frame_id_.c_str(), "NO_ID_STAMPED_DEFAULT_CONSTRUCTION");
        expect_near("default stamp", tf2::timeToSec(unset.stamp_), 0, 0);
    }
    // tf2/time's second conversions, with upstream's rounding.
    {
        expect_near("durationFromSec(1.5)", static_cast<double>(tf2::durationFromSec(1.5).count()),
                    1500000000.0, 0);
        expect_near("durationFromSec(-0.25)",
                    static_cast<double>(tf2::durationFromSec(-0.25).count()), -250000000.0, 0);
        expect_near("durationToSec(-0.25 s)", tf2::durationToSec(tf2::durationFromSec(-0.25)), -0.25,
                    0);
        expect_near("timeFromSec / timeToSec", tf2::timeToSec(tf2::timeFromSec(7.000000001)),
                    7.000000001, 1e-9);
        expect_near("TimePointZero", tf2::timeToSec(tf2::TimePointZero), 0, 0);
        const builtin_interfaces::msg::Duration d = tf2_ros::toMsg(tf2::durationFromSec(2.5));
        expect_near("Duration msg sec", d.sec, 2, 0);
        expect_near("Duration msg nanosec", d.nanosec, 500000000, 0);
        expect_near("Duration msg back", tf2::durationToSec(tf2_ros::fromMsg(d)), 2.5, 0);
    }

    if (failures != 0) {
        std::fprintf(stderr, "tf2 port: %d check(s) failed\n", failures);
        return 1;
    }
    std::printf("tf2 port: every value matches\n");
    return 0;
}
