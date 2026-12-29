# refused_launch_ws

GitHub #7618: a bringup with two clean images on their own launch files and
a third whose launch contract the resolver refuses. The clean images build
and run; the refused one is refused at its model door. See
`src/refusal_bringup/system.toml` and `tests/refused_launch_workspace.rs`.
