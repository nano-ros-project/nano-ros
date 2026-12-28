# A small nested element for fixed arrays of a message type (GitHub #8025):
# a generated struct is not `Copy`, so an array of one past 32 elements
# cannot use the array-repeat initialiser.
int32   x
float64 y
