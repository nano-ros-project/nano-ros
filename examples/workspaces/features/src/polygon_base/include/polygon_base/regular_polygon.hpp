#pragma once

// The base class of pluginlib's tutorial, as upstream writes it: plugins are
// default-constructed, so their parameters arrive through initialize().
namespace polygon_base {

class RegularPolygon {
  public:
    virtual void initialize(double side_length) = 0;
    virtual double area() = 0;
    virtual ~RegularPolygon() {}

  protected:
    RegularPolygon() {}
};

} // namespace polygon_base
