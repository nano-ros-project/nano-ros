# A parameter YAML from Autoware, unmodified

`surround_obstacle_checker_node_parameters.yaml` is
`planning/autoware_surround_obstacle_checker/param/surround_obstacle_checker_node_parameters.yaml`
from [autoware_universe](https://github.com/autowarefoundation/autoware_universe) 0.53.2
(Apache-2.0), copied byte for byte. Its SHA-256 is `26e857a407577a02aaea5718adbb07a244cba223a04feebae544144244f273d3`,
and `just check cpp-runtime-scoped` refuses a file that does not match.

It is the input of nano-ros's `generate_parameter_library` runtime test
(GitHub #7076, RFC-0156 D8): the one package of the 17 RFC-0156 D8a measured
that uses `__map_<key>`, and most of its parameters have no default. The test
generates its header with this checkout's CLI and runs the node's own call
sites against it. A YAML that fails to generate here is a gap in the generator,
not a line to change.
