# GitHub #8010 -- a bounded message past the 1024 B crate default: one
# std_msgs colour (16 B) plus 896 fixed floats (3584 B) and a count. Bounded,
# so an image that subscribes to it must get a receive buffer that holds it,
# with no knob. The floats are a primitive array: a fixed array of a nested
# message does not build yet (generated Default needs the element to be Copy).
std_msgs/ColorRGBA color
float32[896] values
uint32 count
