// pluginlib's tutorial plugins, written as upstream writes them: the classes,
// then PLUGINLIB_EXPORT_CLASS for each. Nothing here knows about nano-ros.

#include <cmath>

#include <pluginlib/class_list_macros.hpp>
#include <polygon_base/regular_polygon.hpp>

namespace polygon_plugins {

class Square : public polygon_base::RegularPolygon {
  public:
    void initialize(double side_length) override { side_length_ = side_length; }
    double area() override { return side_length_ * side_length_; }

  protected:
    double side_length_ = 0.0;
};

class Triangle : public polygon_base::RegularPolygon {
  public:
    void initialize(double side_length) override { side_length_ = side_length; }
    double area() override { return 0.5 * side_length_ * getHeight(); }
    double getHeight() {
        return std::sqrt((side_length_ * side_length_) - ((side_length_ / 2) * (side_length_ / 2)));
    }

  protected:
    double side_length_ = 0.0;
};

} // namespace polygon_plugins

PLUGINLIB_EXPORT_CLASS(polygon_plugins::Square, polygon_base::RegularPolygon)
PLUGINLIB_EXPORT_CLASS(polygon_plugins::Triangle, polygon_base::RegularPolygon)
