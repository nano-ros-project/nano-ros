# GitHub #7865 -- the shape the probe's record misread: `nros setup`'s own
# status line for a row it visits, printed before the error that stops the
# configure. Printed here, as NOTICE (stderr, no `-- ` prefix, as `nros setup`
# prints it), so the end-to-end test sees it on every host and not only on
# a host whose configure happens to run `nros setup` first.
message(NOTICE "nros setup --source nros-probe-fixture: source 1.0 — /nonexistent/nros-probe-fixture [already present (skip)]")
message(FATAL_ERROR "broken_pkg: NrosProbeBroken is not available on this host")
