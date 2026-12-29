---
id: 2441
title: "Workspace fixtures are keyed on the CLI's codegen fingerprint, so a change to what `nros build` / `nros configure` hand a build does not re-stale them"
status: resolved
type: tech-debt
severity: medium
area: [testing, fixtures, cli]
found: 2026-11-11
resolved: 2026-11-12
resolved_in: "workspace fixtures and the nros configure stamp key on a generated CLI planning-set fingerprint (option b), gated by check-cli-planning-set"
related: [issue-2439, issue-0196, issue-1018, issue-0604, phase-530]
---

> **Resolved (2026-11-12), option (b).** The ruling, verbatim: "Take (b) plus
> fixing the configure stamp." Workspace fixtures now key on the CLI's
> PLANNING fingerprint (`nros planning-stamp`), computed over a generated
> planning set, and the `nros configure` stamp records the same fingerprint,
> so a planning change re-runs configure. See "Resolution" below.

## What

Issue 2439's class, one lane over. `scripts/build/workspace-fixture-signature.sh`
names the CLI by `nros_codegen_fingerprint`: what its emitters produce for a
compiled-in corpus. A workspace fixture is built by `nros build`, so it is
also a function of the CLI's PLANNING: the seeds `nros configure` writes
(entity inventory, message bounds, sizing descriptor), the image statement,
the configure options. None of that is codegen output, so a CLI change to it
moves nothing the signature hashes, and the fixture is reused as fresh.

Issue 2439 fixed this for the six west compile-check rows by keying them on
the CLI SOURCE STAMP (`nros_cli_source_stamp`). That key was not applied here.

## Why not the same fix

`codegen-stamp.sh` and phase-318 W1 measured the cost of a wide CLI key on
this lane: a binary-keyed signature invalidated 40 fixtures / 35 build dirs,
a multi-hour ~100 GB rebuild, for a codegen change whose correct answer was
zero; 168 CLI binaries against 11 fingerprints. The source stamp is narrower
than a binary hash but still moves for a `doctor.rs` edit or a `play_launch`
pin bump.

## The decision

Which cost to pay:

- **Source stamp** (2439's key): correct, and pays a full workspace rebuild
  on most CLI edits.
- **A second fingerprint over the planning surface**: e.g. hash the
  `nros configure` outputs for a compiled-in corpus, as `codegen-fingerprint`
  does for emitters. Narrow and correct, but needs a corpus that exercises
  the planning paths, and is only as complete as that corpus.
- **Keep it**: accept that a planning regression can pass this lane on a
  reused build until something else rebuilds it.

## Resolution

The user's ruling (2026-11-12): "Take (b) plus fixing the configure stamp."

**The set is generated, not hand-listed.** `scripts/gen-cli-planning-set.py`
writes `packages/cli/cli-planning-set.txt`; `check-cli-planning-set` (fast
line, `[group("ci")]`) fails when the committed file disagrees with it and
names the direction of each line. It is the `cli-source-dirs.txt`
arrangement (issue 0604), chosen over deriving at stamp time for that file's
reason: the stamp lives in `source_stamp.rs`, which `build.rs` `include!`s,
so it can run neither `cargo metadata` nor a TOML parser, and the reach walk
below is no work to repeat on every `nros build`. The file has two parts:

- `+` lines: every in-repo crate the `nros` binary compiles, from the SAME
  cargo resolve `gen-cli-source-dirs.py` makes (`closure_package_dirs`, now
  shared), plus `packages/cli/Cargo.{toml,lock}` and the set file itself;
- `-` lines: each crate's `tests/`, `benches/`, `testdata/`, `examples/`, and
  the `nros-cli-core/src` files a reach walk from `lib.rs` does not reach.

The walk is computed: `crate::`/`self::`/`super::`/bare paths and `use`
trees (aliases and module imports bound, so `entry_codegen::x` resolves),
macro uses, `include!`, and impl blocks (an `impl T` in another file is an
edge INTO it from `T`'s file, since a method call reaches it by type). It
blanks comments, literals and `#[cfg(test)]` items first. `mod x;` is not an
edge. The one authored input is `LEAF_VERBS`, method (b)'s 13 leaf verbs
(`cmd/doctor.rs` and the rest): the walk drops a dispatcher's
(`lib.rs`, `cmd/mod.rs`, `cmd/dev.rs`) edge into a leaf, follows every other
edge, and FAILS naming the edge if any other file reaches a leaf. The file
lists exclusions rather than inclusions inside a crate, so a new source no
one regenerated for is INSIDE the set (an over-watch) until the gate asks.

At HEAD the walk reaches 163 of 185 `nros-cli-core/src` files (method (b)
measured 162). It differs from the hand-measured set where the measured walk
was file-granular or guessed: `cmd/prepare.rs` (used only by `nros flash`)
and `codegen/entry/emit_rust.rs` (the parity renderer, used only by tests)
are OUT; `cmd/setup/session.rs`, `orchestration/python_provider.rs` and
`orchestration/release_manifest.rs` are IN, reached from `cmd/setup.rs` and
`cmd/pin.rs`, which are not leaves. `cargo-nano-ros`'s `scaffold.rs` and
`workspace_scaffold.rs` stay IN: crates other than `nros-cli-core` are taken
whole, and `cmd/new.rs`, which calls them, is reached from `cmd/build.rs`
through `run_plan`. `examples/templates/**` is out (no crate reaches it).

**The fingerprint.** `source_stamp::planning_stamp` hashes every source under
a `+` path and no `-` path, with the source stamp's own entry encoding (one
shared `content_entries`/`fold_entries`, not a second loop): tracked content,
worktree edits, and untracked files under `packages/cli`. `build.rs` bakes it
as `NROS_CLI_PLANNING_STAMP`; `nros planning-stamp` (hidden) prints it for
the sources on disk.

**Fixtures.** `workspace-fixture-signature.sh` (v4) adds
`tool:nros-planning` through `nros_cli_planning_stamp`
(`scripts/build/codegen-fingerprint.sh`), beside the codegen fingerprint,
which stays: it still covers the emitter corpus under `rosidl-codegen/tests/`
and a toolchain change that moves no source. The ladder falls back to the
source stamp (wider) for an `nros` without the verb, never to "unchanged".
The test side (`current_workspace_fixture_signature`) runs the same script.

**Configure.** The stamp gains `cli_planning`; `currency` reports
`CLI planning changed: <old> -> <new>` when the running binary's baked value
differs, and a stamp without the field is stale once.

**The metadata sidecars, the configure stamp's other CLI key.** A configure
is also stale when a probe sidecar is (`metadata_refresh::probe_inputs_key`),
and that key named the CLI by its SOURCE stamp, so a `doctor.rs` edit
re-probed every sidecar and re-ran every configure anyway. The harness and the
probe driver are planning code, so the key now names the planning stamp too.
Measured on `examples/workspaces/rust` after `just setup-cli`:

| edit (then reverted) | source stamp | planning stamp | `workspace-rust-native` signature | `nros configure` |
|---|---|---|---|---|
| none (baseline) | `e6d379bff66873e6` | `0bc4c312367fb21b` | `18561726...` | `up to date (86 image(s))` |
| `const` appended to `cmd/doctor.rs` | `4019e9980288d5f4` | `0bc4c312367fb21b` | `18561726...` | `up to date (86 image(s))` |
| `const` appended to `cmd/configure.rs` | `172e5b000b9a8155` | `0600fc62e0d51ddc` | `889a73f8...` | `CLI planning changed: 0bc4c312367fb21b -> 0600fc62e0d51ddc`, 6 sidecars re-probed |

**One class fix on the way.** `is_cli_input` did not watch `pack.toml`
(entry packs, read by `nros-cli-core/build_entry_packs.rs`; emitter packs,
read by `rosidl-codegen/build.rs`), which build scripts compile in through
`concat!(env!("CARGO_MANIFEST_DIR"), ...)`, invisible to
`every_embedded_file_is_watched`. A pack edit left both stamps unmoved; it
now moves them.

**Update (2026-12-07), issue 3149.** The planning stamp had the same blind
spot as the source stamp: it filtered the planning set's files by the
extension rule, so a data file a planning crate embeds (for example
`packages/core/nros-orchestration-ir/data/runtime-interface-types.json`) did
not move it. Both stamps now also watch `packages/cli/cli-embedded-files.txt`,
the list of files the compiler embeds or build scripts read, generated from
the release binary's dep-info. The planning stamp takes the listed files that
lie in the planning set, plus the listed descriptors outside every closure
directory that planning crates' build scripts read. A listed file under an
excluded path still does not move it.

## Measurements (2026-11-11)

Measurement only, taken before the ruling above.

### Method

**Window.** Every first-parent commit on `main` from 2026-10-28 00:00 to the
fetch at 2026-11-11 ~06:00 UTC: 1334 commits, about 14 days. Rates below
divide by 14.

**(a) source stamp.** A commit moves (a) when it changes a file the stamp
reads: `is_cli_input` in `packages/cli/nros-cli-core/src/source_stamp.rs`,
applied to `packages/cli` plus the `cli-source-dirs.txt` closure (both the
commit's and its parent's list), or the `play_launch` gitlink. 466 of the 1334
commits do.

**(b) planning set.** Defined here, file by file, as the code the fixture road
runs. The road is what `scripts/build/workspace-fixtures-build.sh` and the
cmake/west helpers invoke: `nros configure`, `nros build` (including
`--dry-run`'s stage 4), `nros dev codegen system`, the `dev codegen` /
`dev ws` / `dev profile` / `dev lock` / `dev board` / `dev sdk path` helpers
cmake calls, `nros locate`, the metadata probe, the entity census and the
sizing descriptor. The set is:

- every crate `cargo tree -p nros-cli -e normal,build` reaches (27 in-repo
  crates: the `rosidl-*` emitters, `nros-entry-lower`, `nros-lang`,
  `nros-pkg-index`, `nros-launch-parser`, `nros-msg-to-idl`, `cargo-nano-ros`,
  `nros-launcher`, `nros-extension`, `nros-orchestration-ir`, the core and
  tooling crates in the closure), their `Cargo.toml`, `build.rs` and templates,
  plus `packages/cli/Cargo.lock` and `cli-source-dirs.txt`;
- inside `nros-cli-core/src`, the files reachable from the road's verb modules
  (`cmd/{build,configure,ws,codegen,codegen_system,generate,locate,sdk_path,
  metadata,profile,board,entity_census,entity_inventory,sizing_descriptor,
  codegen_cyclonedds_descriptors,materialize,model_path,prepare,
  west_leaf_sizing,leaf_kconfig,leaf_settings,leaf_system,message_bound_knobs,
  image_facts}.rs`, the dispatchers `lib.rs`, `cmd/mod.rs`, `cmd/dev.rs`, and
  `stale_guard.rs`) by a module-reference walk (`crate::a::b`, `super::x`,
  sibling `x::`, `use crate::{..}`), with `codegen/entry/**` added whole.

It excludes:

- test-only code: any `tests/` or `benches/` dir (the `rosidl-codegen`
  fingerprint corpus is NOT excluded: it is `include_str!`d),
  `test_support.rs`, and the `#[cfg(test)]` modules `codegen/entry/golden.rs`,
  `parity.rs`, `emit/tests_{c,cpp,data_pack}.rs`;
- `nros-cli-core/src` files the walk does not reach from the road:
  `builder/dist.rs`, `cmd/{completions,config,doctor,explain,flash,graph,
  interface,monitor,probe_boot_rows,reserved,sdk_front,update,user}.rs`,
  `cmd/setup/session.rs`, `orchestration/{python_provider,release_manifest}.rs`;
- `packages/cli` crates the `nros` binary does not link: `nros-build`,
  `nros-launch-resolve` (keyed separately by `resolve-fingerprint.sh`),
  `colcon-cargo-ros2`, `build-support`, `interfaces`;
- scaffolding: `examples/templates/**` and `cargo-nano-ros/src/{scaffold,
  workspace_scaffold}.rs`, which only `nros new` emits.

The walk is file-granular, so it over-approximates: `cmd/build.rs` names
`run_plan`, which names `run_exec`, `bench` and the `new_*` verbs, and those
stay in. The result is that (b) is most of the CLI: 162 of the 185
`nros-cli-core/src` files. Two (b) columns are reported: **b-file** (the commit
touched a planning file) and **b** (it changed a planning file outside its
`#[cfg(test)] mod tests` block and outside comment-only lines, judged per diff
hunk). b is the narrowest key a source-level planning fingerprint could be;
an OUTPUT-level one (hash `nros configure` output for a corpus, as the issue
suggests) would be narrower still, and section "Configure output" below
estimates how much.

**(c) codegen fingerprint.** `rosidl_codegen::codegen_fingerprint()` (what
`nros codegen-fingerprint` prints) depends only on `rosidl-codegen` and its
dependency closure (`rosidl-parser`, `rosidl-resolve`, `rosidl-lower`,
`nros-lang`, `nros-serdes`, `nros-core`, the lock). For the 25 window commits
touching that closure, a scratch crate linking `rosidl-codegen` at the commit
and at its parent computed the fingerprint itself, so (c) below is exact, not
inferred from paths.

**Fixtures.** Row counts from `scripts/build/fixtures-manifest.py
list-workspaces`, narrowed with `--coords-from` the `lane-coords` output for
each lane: 388 rows in all (335 under `examples/workspaces/`), tier1 166
(152 linux, 7 zephyr, 7 threadx-linux), tier2 70, tier2-nightly 294. Every row
hashes the same CLI key, so under any option one key move restales every row
of the lane; no option narrows by row.

**Rebuild cost.** Measured in the ros2 box on one host, rows built one at a
time with `workspace-fixtures-build.sh <platform> --id <id>`, reading the
builder's own `row-time:` line (the per-workspace `nros configure` pre-pass is
outside it): four rows (linux rust, linux c, threadx-linux mixed, freertos
cpp), each (1) after a ~1 day catch-up from an older tree, (2) re-run with
nothing changed, (3) re-run after a CLI edit with no output effect (one
`const` appended to `cmd/doctor.rs`, `just setup-cli` rebuilt the binary in
85 s), (4) re-run after reverting it. The Zephyr row tried
(`workspace-c-zephyr-talker-xrce`) is built by the west lane, not this
builder, and was not timed. NuttX was skipped to keep off the shared kernel
tree (issue 0525).

### How often each key moves

| day | commits on main | (a) commits | b-file | b | (c) | (a) landing events | b events | (c) events |
|---|---|---|---|---|---|---|---|---|
| 2026-10-28 | 26 | 2 | 2 | 2 | 0 | 2 | 2 | 0 |
| 2026-10-29 | 62 | 16 | 16 | 11 | 0 | 15 | 10 | 0 |
| 2026-10-30 | 47 | 11 | 11 | 8 | 0 | 8 | 6 | 0 |
| 2026-10-31 | 79 | 22 | 21 | 16 | 0 | 16 | 13 | 0 |
| 2026-11-01 | 64 | 32 | 29 | 28 | 0 | 29 | 26 | 0 |
| 2026-11-02 | 42 | 17 | 16 | 16 | 0 | 17 | 16 | 0 |
| 2026-11-03 | 63 | 28 | 24 | 23 | 1 | 21 | 19 | 1 |
| 2026-11-04 | 119 | 42 | 38 | 37 | 0 | 20 | 17 | 0 |
| 2026-11-05 | 54 | 14 | 14 | 14 | 0 | 14 | 14 | 0 |
| 2026-11-06 | 171 | 52 | 45 | 36 | 1 | 36 | 28 | 1 |
| 2026-11-07 | 193 | 85 | 43 | 34 | 0 | 37 | 29 | 0 |
| 2026-11-08 | 1 | 1 | 1 | 1 | 0 | 1 | 1 | 0 |
| 2026-11-09 | 208 | 87 | 72 | 64 | 1 | 41 | 35 | 1 |
| 2026-11-10 | 171 | 49 | 40 | 33 | 0 | 34 | 27 | 0 |
| 2026-11-11 | 34 | 8 | 6 | 4 | 0 | 7 | 4 | 0 |
| **total** | 1334 | 466 | 378 | 327 | 3 | 298 | 247 | 3 |

A landing event is one committer timestamp: the queue rebase-merges a pull
request's commits with one timestamp, so an event is roughly one merged PR.
(a) moved on all 15 days, b on all 15, (c) on 3 (2026-11-03, 11-06, 11-09).
The three (c) moves are `fb7b343159a90f87cb5848ca6d2a00e4846ed6ac`,
`4a00cdd4830ac485a6e2abda23877d7cbfba3bce` and
`449c9486f63bda2174162d508042c67f12962984`; 22 other commits touched the
codegen crates without moving the fingerprint.

Of the 466 (a) commits, 139 (30 %) change no planning code (b says no): 70
touch only the leaf verbs listed above, 14 only tests, 3 only scaffolding, 1
only a crate outside the binary; the other 51 touch planning files only inside
`#[cfg(test)]` blocks or comments. Those 139 are (a)'s floor of false
restales. The ceiling is higher, see "Configure output": on 5 of the 15 days
the sampled configure output did not move at all although (a) and b did.

### Rebuild cost per restale

`row-time:` seconds per row, ros2 box, one row at a time:

| row | catch-up (~1 day of main) | no-op re-run | after a no-effect CLI edit | after revert |
|---|---|---|---|---|
| `workspace-rust-native` (linux, cargo) | 34 | 2 | 4 | 2 |
| `workspace-c-native` (linux, cmake) | 164 | 45 | 9 | 40 |
| `workspace-mixed-threadx-linux` | 161 | 51 | 51 | 52 |
| `workspace-cpp-mps3-an536-freertos` | 103 | 52 | 52 | 55 |

Wall clock per invocation, including the per-workspace `nros configure`
pre-pass, was 16 to 180 s. A no-effect CLI edit costs the same as a no-op
re-run: nothing recompiles, because the emitted files are byte-identical and
written only when changed. So a restale does not cause a rebuild of the image;
it causes a re-run of the builder pass, about 30 to 40 s per row here.

This matters for reading the cost. `workspace-fixtures-build.sh` never skips a
row whose `.inputsig` matches: it runs `nros build` for every row of the lane
every time, and the stamp is read only by the test side
(`require_prebuilt_workspace_binary`), which refuses a fixture whose signature
moved. So the key decides when a test run DEMANDS a builder pass, not what the
pass compiles. A lane that always builds before it tests (CI's `just build
tier1` / `tier2`) pays the pass on every run under every option; the key costs
extra only where fixtures are reused without a build in between (a developer's
`just test` after a pull, a test re-run against a kept fixture tree).

### Configure output

Sample: `examples/workspaces/rust` (cargo road) and `examples/workspaces/c`
(cmake road), which hold 167 of the 388 rows, every image in them. One scratch
worktree per role: CLI binaries built at the last CLI-touching commit of each
day (16 points, plus 6 more to split three days, below), each with its own
`nros-launch-resolve` for its `play_launch` pin; an evaluation worktree checked
out at the EARLIER point of each pair. For each pair, both binaries ran on the
same tree: wipe `build/`, `generated/` and `src/*/metadata/`, then `nros
configure --no-provider-index` (its older name `sync` before the 2026-11-04 rename) and
`nros build --dry-run --all` (stages 1 to 4: models, seeds, sizing
descriptors, `nros-cargo.toml`, generated cmake roots, entries, message
crates). Every text file written was diffed after rewriting the tree, binary
and resolver paths. A noise run (one binary twice) differed only inside the
metadata probe's own cmake build dir, which is excluded. Sidecar
`inputs_digest` lines carry the CLI stamp itself and are ignored.

On 2026-11-01, 11-03 and 11-06 the later binary refused the earlier tree's
board descriptors (a descriptor schema change landed with the CLI change).
Those days were split at the migrating commit
(`7c23ee8bda8de840ac48938e258fcf872da5c747`,
`2ab3abb92ddc696389d66de41128aabb39e1ebae`,
`c123775ff74330c80ee18730607f01d5ca3e2ac7`) and each half measured; the
migrating commit itself is code plus data and is not separable this way.

Configure output that moved, by day, with the commit that introduced the
changed text (found with `git log -S` on it, not by bisection):

| day | what changed in the output | commit(s) | kind | b | (c) |
|---|---|---|---|---|---|
| 10-28, 10-29, 10-30 | nothing | - | - | - | - |
| 10-31 | Zephyr entries gain a generated `prj.conf` | `269058a347eff7955660c56b8a9489a458539804`, `07ae50282dd9c629855d94cd499ec77fc084c55f` | build input | yes | no |
| 11-01 | model `resolver.version` (play_launch pin) only | pin bumps | resolver | yes | no |
| 11-02 | model `resolver.version` only | pin bump | resolver | yes | no |
| 11-03 | model schema 2 to 3, pin; message-crate emitter stamp | pin bump; `fb7b343159a90f87cb5848ca6d2a00e4846ed6ac` | resolver; codegen | yes | yes |
| 11-04 | model schema 3 to 4; sizing refusal text says `arrival_curve`; new configure `stamp.toml` files | `60139fff8f6de8232153988347f3413770124847`; `6e4630000d7e46723dd51c75c6b5569a4a649a4f`, `66c17b835b6aafef49c5dc44a67533d8afcec2bc`, `3d2131bffb410d80da3739f46848f03a8dc6da12` | resolver; text; bookkeeping | yes | no |
| 11-05 | model schema 4 to 5; seed comments say "sched task"; one entity digest | `c7c83cd35e4114813e4a08a933b0922e8bf8856c` | resolver; text | yes | no |
| 11-06 | entry `Cargo.toml` features (`ros-humble`, board features) and the selection crate folded into the entry; `NROS_ZENOH_MAX_LARGE_SUBSCRIBERS = "0"` in `nros-cargo.toml`; sizing text | `7b7a85a4b40e12cf8609043bce15fb8dc61ab47e`; `9eff7e19e6b893ab18763a3547db54c38dec8a88` | build input | yes | no (one (c) move this day, `4a00cdd4830ac485a6e2abda23877d7cbfba3bce`, is the emitter stamp only) |
| 11-07 | every cmake root renamed to name the bringup; sizing refusal text | `a9e810550792fe9e5ae9ecd6092cde08be702e24`; `a5ab8d632afff1cf1f2ba1c87ca297c351fdb173` | build input; text | yes | no |
| 11-08 | nothing | - | - | - | - |
| 11-09 | new per-coordinate seeds (`resolved.cmake`, `resolved-message-bounds.cmake`, `resolved-entity-inventory.json`, `coordinate.toml`); Zephyr Rust entry calls `nros_app_register_backends`; stamp format 3; generated comments name the current verbs | `23d8df8039218d656cf9cc9edde7d25b317ea6ed`, `7fd095682cbc4a142e54e805a0bca7faee881de5`; `245d29a9b9b199ce39ad20612158ed0479512dd9`, `5fdb3914050ed1658c2f44a578ac2599473d68ab`; `209e7a9ad4e1d62d1c2251163ef054b964724f13`; `449c9486f63bda2174162d508042c67f12962984` | build input; text | yes | only `449c9486f63bda2174162d508042c67f12962984` |
| 11-10 | `nros-cargo.toml` gains `[profile.nros-inspect]` | `ef4e8ff5f1addd49a16cc419f3f0996217d14ffa` | build input (a profile no default build selects) | yes | no |
| 11-11 (to 06:00) | nothing | - | - | - | - |

"Build input" means a file the image build reads changed; "text" means a
comment or a refusal reason; "resolver" rows are covered today by the
signature's `tool:resolve` term, not by (c). Counting commits whose change
reaches a build input: 10 named above on 5 days, none moved (c). Every
commit that moved the sampled output moved b. One of them also moved the
fixture RECORD itself (`a9e810550792fe9e5ae9ecd6092cde08be702e24` rewrote
`examples/fixtures.toml`'s build dirs), which re-keys those rows under every
option.

### Summary

Rates over 14 days. Rows per lane: tier1 166, tier2 70. "Pass" is one builder
pass over every row of the lane at the measured ~35 s per row, serial: tier1
about 97 min, tier2 about 41 min (the builder runs independent units in
parallel, so wall clock is lower; CPU is not).

| | (a) source stamp | (b) planning set (b) | (c) codegen fingerprint (today) |
|---|---|---|---|
| key moves, commits per day | 33.3 | 23.4 (b-file 27.0) | 0.21 |
| key moves, landing events per day | 21.3 | 17.6 | 0.21 |
| days the key moved, of 15 | 15 | 15 | 3 |
| rows restaled per event, tier1 / tier2 | 166 / 70 | 166 / 70 | 166 / 70 |
| row restales per day, tier1 / tier2 (per event) | 3533 / 1490 | 2922 / 1232 | 36 / 15 |
| pass minutes per day if every event is followed by a test run on kept fixtures, tier1 / tier2 | ~2070 / ~870 | ~1710 / ~720 | ~20 / ~9 |
| pass minutes per day if fixtures are refreshed once a day, tier1 / tier2 | ~97 / ~41 | ~97 / ~41 | ~19 / ~8 |
| extra minutes in a lane that always builds before testing (CI tier1/tier2) | 0 | 0 | 0 |
| sampled configure-output changes to a build input it would miss | 0 | 0 | 10 commits, 5 days |
| false restales (moved, sampled output did not) | 139 of 466 commits by code, and all of 5 quiet days | 5 quiet days | none observed |

### What a stale fixture risks under (c), and what a false restale costs under (a)

Under (c) a test reuses an image whose configure inputs the current CLI would
write differently, which is the issue's own case: the seeds `nros configure`
writes (entity inventory, message bounds, sizing descriptor), the image
statement, the configure options. The window shows the shape is not
hypothetical: 11-06 delivered a new knob value
(`NROS_ZENOH_MAX_LARGE_SUBSCRIBERS = "0"`) and new entry features, 11-09
changed what a Zephyr Rust entry registers at boot and added the seeds the
cmake road reads. A kept fixture built before those commits would have passed
as fresh while carrying the old image.

Under (a) a false restale costs one builder pass per lane per event (table
above) and nothing more, since the pass compiles nothing new. Under (a) and
(b) alike every CLI-touching landing marks all 166 tier1 rows stale, so a
developer reusing fixtures across pulls re-runs the lane on essentially every
pull.

One more finding, independent of the option: `nros configure` (since
2026-11-04) skips when its stamp is current, and the stamp
(`configure_stamp.rs`) keys on the project's inputs, the environment, the
resolver pin and the codegen VERSION constant, not on the CLI's planning code.
So in a kept build tree a planning-only CLI change does not re-run configure
even when the builder pass runs; its outputs (models, seeds, sidecars) stay as
the older CLI wrote them until an input changes or someone passes `--force`.
`nros build`'s own stage 4 (entry, sizing descriptor, `nros-cargo.toml`) is
rewritten on every build. Changing the fixture key alone would therefore make
the test demand a pass that, for configure outputs, may not refresh what the
key says moved. Not measured beyond reading the stamp code and observing one
`nros configure` after the CLI edit above.

### Caveats

- Sample, not census: two workspaces (167 of 388 rows, cargo and cmake roads,
  linux, threadx-linux, freertos, nuttx and zephyr images as dry-run stage 4
  writes them). Changes that only show in other workspaces (`cpp`, `mixed`,
  `features`, the realtime ones) or only in stage 5 (cmake/west configure of
  the generated root, the cargo build itself) are not counted, so the (c)
  misses are a lower bound. Daily granularity: a change made and reverted
  within one day is invisible.
- Attribution by `git log -S` names the commit that introduced the text, not
  a bisected first-bad commit; where two commits are listed, either may own
  the change.
- The three migrating commits (descriptor schema plus CLI) were not measured
  as a pair; their own configure effect is unknown.
- The (b) set is file-granular and comes from a regex module walk, not the
  compiler; it over-includes (verbs reached through `cmd/build.rs` ->
  `run_plan`), and could miss a module reached only through a macro or a
  re-export the walk does not parse. The b column's test/comment filter is
  per diff hunk and treats a `#[cfg(test)] mod tests` block as the end of a
  file's live code.
- Rebuild cost is four rows on one host under a light load, one run each; the
  no-op and edit columns differ by up to 36 s on one row, which is noise of
  the same size as the effect. Zephyr (west lane) and NuttX rows were not
  timed. Minutes per day assume every row costs the measured mean.
- Lane row counts came from the prebuilt `lane-coords` of 2026-11-10 in this
  worktree (tier2: 11 coordinates; the CI run of 2026-11-11 reported 12).
- The (a) column replays today's `is_cli_input` over the whole window. One
  rule changed inside it: `7683d861e36a66869b1156fa63847ef901643374`
  (2026-10-29) added the template-tree clauses, so before it a non-`.rs`
  template edit did not move the real stamp; it counts here.

### Per-commit table

All 466 commits in the window that move (a). b: yes (planning code moved
outside tests and comments), file-only (only test or comment lines of a
planning file), no. Subjects are as committed, with non-ASCII replaced and one retired CLI
spelling reworded (the `cli-old-spellings` gate).

<details>
<summary>466 rows</summary>

| date | commit | subject | areas touched | (a) | b | (c) |
|---|---|---|---|---|---|---|
| 2026-10-28 | cabbfd5271e584a380639de5c570171cef3f87c2 | fix(#2085): the CMake runtime umbrella carries the central patch | cli-core/lib | yes | yes | no |
| 2026-10-28 | 6e92de3a7b48058a80bd9df95f2c224d38c7d3b1 | fix(#2129,#2130): store fetches retry a network failure; live-peer releases compile intermediates | cli-core/orchestration | yes | yes | no |
| 2026-10-29 | 740cfcede4abfc54b933d6cf7a21d2666063ea0c | feat(phase-517 W4): workspace setup asks for its own OS keys and refuses an unknown <depend> | cli-core/cmd | yes | yes | no |
| 2026-10-29 | 618f502c2884ddbbea78e5d1a6c83ee588fc2f9f | feat(issue 2135): report received_timestamp on zenoh and XRCE takes | packages/core/nros-core | yes | file-only | no |
| 2026-10-29 | 46a0cf8fd6f7759fcceb9003a358a099cb37efd5 | fix(#2124): refuse every '[[domain]]' no bridge opens | cli-core/orchestration | yes | yes | no |
| 2026-10-29 | d411312e015d7755169be1f79cf9c276b0de499d | fix(#2123): C/C++ multi-session specs carry each session's RMW properties | cli-core/cmd, cli-core/codegen, cli-core/lib +2 | yes | yes | no |
| 2026-10-29 | faaba7cddc6f0342890a884bea316c005c47e5a5 | fix(issue 2137): nros build takes the census a cross image is checked against | cli-core/cmd | yes | yes | no |
| 2026-10-29 | 10a0b6a575d9d0d499bdd6022a141b2b81a9f1e8 | fix(issue 1782): the mps2-an385-zephyr board package owns its Kconfig | cli-core/cmd | yes | yes | no |
| 2026-10-29 | b9d0815ff5d81b72185264530756610406bd7124 | check(phase-515 W0.d): a code comment may not quote a symbol that exists nowhere | packages/tooling/nros-build-paths, packages/tooling/nros-cargo-profile, packages/tooling/nros-platform-config +2 | yes | file-only | no |
| 2026-10-29 | 5e800bb9d994ec018fc0f91d2b74fe64b59b1f01 | check(phase-515 W0.d): sweep packages/boards for names that exist nowhere | packages/boards/nros-board-common | yes | file-only | no |
| 2026-10-29 | f5d1174f928e1d3df4beaf191b3b2a2259c13b37 | check(phase-515 W0.d): sweep packages/cli for names that exist nowhere | cli-core/builder, cli-core/cmd, cli-core/codegen +17 | yes | file-only | no |
| 2026-10-29 | 22ab4fcd2e8d68b9dc5bd199de7b3e8b83098425 | check(phase-515 W0.d): sweep packages/core for names that exist nowhere | packages/core/nros-core, packages/core/nros-orchestration-ir, packages/core/nros-rmw +1 | yes | file-only | no |
| 2026-10-29 | 7683d861e36a66869b1156fa63847ef901643374 | feat(phase-517 W12): a real template per node role behind 'nros new --template' | cli-core/cmd, cli-core/lib, cli-core/source_stamp +2 | yes | yes | no |
| 2026-10-29 | 1e7a53384d842430e4a48e1aa22215836205bdad | refactor(phase-517 W14): one QEMU ladder crate for the CLI and the harness | cli-core/cmd, cli-core/orchestration, packages/cli/Cargo.lock +3 | yes | yes | no |
| 2026-10-29 | a13bc24d59bd922a9dfd44be330ebeb621c38d3f | feat(phase-517 W13): a Rust node off Linux names the workspace commands | cli-core/cmd, cli-core/orchestration, packages/cli/cargo-nano-ros | yes | yes | no |
| 2026-10-29 | c59da5926d727a8db5c97e4e3efb52bd3a490e67 | feat(issue 2136): take_response_with_info - a service client's rmw_service_info_t | packages/core/nros-rmw | yes | yes | no |
| 2026-10-29 | 860388c5d2f19094f059e35abf025e7abbf5c4f6 | feat(phase-517 W17): ship nros-build-profile, probe the other language roads, fix the nightly board channel | cli-core/builder, cli-core/cmd | yes | yes | no |
| 2026-10-29 | fba7681ebf86154e77c7142dc3509bd7f85feb90 | fix(phase-517 W17): the Zephyr Rust road builds - fetch zephyr-lang-rust, enable NET_DRIVERS for NSOS | cli-core/cmd | yes | yes | no |
| 2026-10-30 | 78ab065196049fd971b26e4c5b9e76e5d826e194 | docs(phase-515 W0.d): rewrite prose around struck names (cli, rmw, small areas) | cli-core/builder, cli-core/cmd, cli-core/codegen +9 | yes | file-only | no |
| 2026-10-30 | c0642730a49cc794622e3c75aa6008a0faec4742 | docs(phase-515 W0.d): rewrite prose around struck names (core, testing, api) | packages/core/nros-core, packages/core/nros-orchestration-ir, packages/core/nros-rmw | yes | file-only | no |
| 2026-10-30 | 0dd19e00ec60aea644abfcb8d5e1452393979d9f | fix(issues 2154/2156/2134): withdraw C++ TickCtx, drop dead wake/fd helpers, retire Embassy framework | cli-core/cmd, cli-core/codegen, cli-core/orchestration +3 | yes | yes | no |
| 2026-10-30 | 9b86916883baa15626104034643a59c8d84278ab | fix(issue 2152): a scaffolded Zephyr entry gets its selection package | cli-core/cmd, cli-core/orchestration | yes | yes | no |
| 2026-10-30 | da494687772144c11de6587a4ee8f499abc84bb2 | fix(issue 2151): provision and preflight a Rust image on Zephyr | cli-core/builder, cli-core/cmd, cli-core/orchestration | yes | yes | no |
| 2026-10-30 | 0090af66b06bd5fcdc385c347e7749a1f7ec38ba | fix(issue 2151): read the board catalog from the SDK root, not the index's directory | cli-core/cmd | yes | file-only | no |
| 2026-10-30 | 4963cb734a670424f1579ffcbc60e3ac5e85b835 | fix(issue 2151): a Rust Zephyr image needs rustup's clippy too | cli-core/builder, cli-core/cmd, cli-core/orchestration | yes | yes | no |
| 2026-10-30 | f3b64381fb1bc74f7eb8803b3803731830ff205d | fix(issue 2149): the cargo road configures the NuttX kernel before a Rust image | cli-core/cmd | yes | yes | no |
| 2026-10-30 | 7ac1cd3e78925a41616df6cfd3704a721400f0ed | fix(issue 2157): native_sim NSOS is one snippet the board names | cli-core/builder, cli-core/cmd, cli-core/orchestration | yes | yes | no |
| 2026-10-30 | 55302e02c10d22dcf7498056ce2fb2244c17d2ca | fix(issue 2153): refuse the plan's unapplied build-tuning keys by name | cli-core/orchestration | yes | yes | no |
| 2026-10-30 | 02b66808662653fb753a958e1daec8f79f7e4a9d | fix(#2058): cyclonedds-sys names the pinned make, so its nested build joins a fifo jobserver | packages/tooling/nros-build-paths | yes | yes | no |
| 2026-10-31 | 03d7071154963b830c0fa2e99852eb52bd1915ac | fix(issue 2170): the ThreadX dgram pair takes its machine line from the ladder | packages/tooling/nros-qemu-ladder | yes | yes | no |
| 2026-10-31 | fc95b2f73e2d0a1caa9c70d2de7ab4efb5e0fc12 | fix(issue 2169): the printed run command must equal the line its chapter boots | cli-core/cmd | yes | file-only | no |
| 2026-10-31 | 600b51706827868eed33122b68a221f6124b5894 | fix(issue 2168): an inherited dispatch marker no longer stops another nros from following the pin | packages/cli/nros-cli-core, packages/cli/nros-launcher | yes | yes | no |
| 2026-10-31 | 524c0d7f2fb1a77cd9c50bbcb77eb5d6c3e22af0 | fix(issues 2147, 2160): nros build's west road names its Zephyr toolchain; recipes see the checkout's real path | cli-core/builder, cli-core/cmd | yes | yes | no |
| 2026-10-31 | 97dcb1094be5eb6e67bd2f990f39d53297889122 | feat(phase-520 W3): 'nros::setup!' defers a 'dispatch = "deferred"' component and hands the host the drain | packages/cli/nros-pkg-index | yes | yes | no |
| 2026-10-31 | 7ca75abcdd1e229c712693465f88e63edf1b45ec | refactor(issue 2161): retire the per-node dispatch-slot registry nothing filled or drained | packages/cli/nros-build | yes | no | no |
| 2026-10-31 | 269058a347eff7955660c56b8a9489a458539804 | fix(#2179): a board package's Zephyr facts apply only to its own west board | cli-core/cmd, cli-core/orchestration | yes | yes | no |
| 2026-10-31 | 138a46a74b0d63c11e75935af5f42b6ebb7df1bf | fix(issue 2180): image-facts says why an existing workspace answered nothing | cli-core/cmd | yes | yes | no |
| 2026-10-31 | dcab3e435072af4968abdaf4b770cde6aa61dbc3 | fix(issue 2180): a plan query never refuses over the build toolchain | cli-core/cmd | yes | yes | no |
| 2026-10-31 | 8c7433d5c9802237d6e10b8f4afd5a2b427dcd27 | feat(issue 2178): replay the NuttX rv-virt Rust workspace image | cli-core/cmd | yes | file-only | no |
| 2026-10-31 | 916f9015440f20ff2bd6ae8c00f6bc5271689a64 | fix(#2183): a root only its outer build resolves is re-seeded, not realigned crate by crate | cli-core/orchestration | yes | yes | no |
| 2026-10-31 | 5b55bff2feab9c05f91bdaa930a4f22689e90cc0 | fix(#2184): the enclosing checkout's index outranks the store cache, and an unreadable cache is refetched | cli-core/cmd, cli-core/orchestration | yes | yes | no |
| 2026-10-31 | 07ae50282dd9c629855d94cd499ec77fc084c55f | fix(issue 2177): a scaffolded Zephyr Rust entry for mps2-an385-zephyr builds and boots | cli-core/builder, cli-core/cmd, packages/cli/nros-cli-core +1 | yes | yes | no |
| 2026-10-31 | d9c489b4ef309e947d3e001e81e86c5cdf31b438 | style(issue 2177): rustfmt the board table row | packages/core/nros-orchestration-ir | yes | yes | no |
| 2026-10-31 | e992c7f89ac0e9f8bc6fd01e5587b138a03f3cac | test(issue 2177): the three new Zephyr board keys join issue 1435's refused set | cli-core/codegen | yes | file-only | no |
| 2026-10-31 | 07268dd1680a9e8205d52f7a164fe4ae7ce59329 | docs(phase-418): the closure's content, which the previous commit left unstaged | cli-core/orchestration | yes | yes | no |
| 2026-10-31 | 0d0b9ef9e70cfd8e088dc859d83709b40588b1e1 | feat(phase-522 W1): the board registry states runs, cadence and breadth beside the tiers | cli-core/cmd | yes | yes | no |
| 2026-10-31 | 917557aea8766e1a6dcf3bdbc1bd303bdbfaa689 | feat(phase-522 W2): one generator writes the board-support views from the registry | cli-core/cmd | yes | file-only | no |
| 2026-10-31 | c294e4ba966560302acd4c3d78c6c59570620606 | feat(phase-522 W3): check-board-registry is the one board-support gate | cli-core/cmd | yes | file-only | no |
| 2026-10-31 | 3d198a5790fdb03726d79b55d704028886be063f | feat(phase-522 W4): the book reads the board registry and the tier numbers retire | cli-core/cmd | yes | yes | no |
| 2026-10-31 | d2ad8390c2fd6482c707b59d714a05f9736a6c9c | feat(phase-522 W5): nros board and nros doctor --report read the board registry | cli-core/cmd, packages/cli/nros-cli-core | yes | yes | no |
| 2026-10-31 | 11467f1f71a248a6830bc776276ac84de8f703a9 | fix(issue 2187): Zephyr 4.4 builds the mps2 rows and the confs 3.7 took through aliases | cli-core/orchestration | yes | yes | no |
| 2026-11-01 | 170b5690ad1c3291a37c3fe2d405f95555860546 | feat(phase-521 W3/W4): the readiness slot and the POSIX handle park | packages/core/nros-rmw | yes | yes | no |
| 2026-11-01 | a143471e573283f115100f7142d2a5423bf0ef95 | fix(issue 2189): a minimal Zephyr image configures on 4.4, and a Rust entry gets the Rust API | cli-core/cmd | yes | yes | no |
| 2026-11-01 | 644bb2ae6212b1dc507828e09e1f48bebe0a896a | feat(phase-522): the rendered book applies the board staleness rule; phase-522 archives | cli-core/cmd | yes | no | no |
| 2026-11-01 | 2a3eb762a0f6714a64e06b840903dcd5015f45a7 | chore(deps): ros-launch-manifest v0.3.0, play_launch 442faaa3 | play_launch pin; cli-core/cmd, cli-core/orchestration, packages/cli/Cargo.lock +3 | yes | yes | no |
| 2026-11-01 | 9d3e3d3c4b0100dcede3c9afc1350dfb6cc51f9f | feat(phase-523 W3/W4): the industrial extras and the adoption-probe briefs | cli-core/cmd, cli-core/orchestration, packages/cli/nros-cli | yes | yes | no |
| 2026-11-01 | de64a0e04624b84c2e433994a9531d7ba926bf87 | feat(#2173): a route monitor per hazard rung (play_launch phase 96 W4.2) | cli-core/codegen, packages/cli/nros-entry-lower, packages/core/nros-orchestration-ir | yes | yes | no |
| 2026-11-01 | 66202138e6d7d05b3f863882564942fa5543feca | feat(#2173): judge the rung actually running, timed from its starts_at | cli-core/codegen, packages/cli/nros-entry-lower, packages/core/nros-orchestration-ir | yes | yes | no |
| 2026-11-01 | 8e6df23d4dc1bf453bbcf3518620aec205bf2c52 | fix(cmake): don't derive MAX_LARGE_SUBSCRIBERS from a type count (2201) | cli-core/message_bound_knobs | yes | yes | no |
| 2026-11-01 | e39bd4889a51722e32a535949dcf13d1a8a0349b | feat(phase-524 W3, RFC-0115): Nucleo-F767ZI board package and registry row | cli-core/cmd, cli-core/codegen, packages/cli/nros-entry-lower +1 | yes | yes | no |
| 2026-11-01 | cac06e78d2bc1a97a95b7d2945326f1821531c4e | fix(zephyr): refuse a board rust_target zephyr-lang-rust does not pick (#2204) | cli-core/cmd | yes | yes | no |
| 2026-11-01 | 9225559e5a3c2f142e96c6e8e13f7ce92f5f7146 | fix(cli): name every resolver rung when nros-launch-resolve is missing (#2205) | cli-core/cmd, packages/core/nros-orchestration-ir | yes | yes | no |
| 2026-11-01 | 15998a749c8da215112db25765418780a9c40357 | fix(board-facts): resolve the leaf's own image, name the right one (#2199) | cli-core/cmd | yes | yes | no |
| 2026-11-01 | 84b43a3d13355c53d817517f058931cd37deccee | feat(#2174): warn on 'stale_after' where the backend carries no request source timestamp | cli-core/cmd, cli-core/codegen, cli-core/orchestration +1 | yes | yes | no |
| 2026-11-01 | f9c4b7c7644699a4427f1cabee3b72f9231b7b1e | fix(issue 2200): read nros CLI output line by line, never as a cmake list | cli-core/cmd | yes | yes | no |
| 2026-11-01 | d35888869a237e5280e88bf01b14e6e1a2755211 | feat(phase-519 W3a): the XRCE agent paces a subscription that declares an ingress rate | packages/core/nros-rmw | yes | yes | no |
| 2026-11-01 | 7c23ee8bda8de840ac48938e258fcf872da5c747 | feat(phase-528 W2): [board.run] / [board.console] in the board descriptor; the registry's emulator is derived from it | cli-core/builder, cli-core/cmd, cli-core/orchestration +2 | yes | yes | no |
| 2026-11-01 | 92e8fd2d4dd7c214563523b48237d3b878e56885 | feat(phase-519 W3b): a declared ingress reaches the XRCE agent's pace | cli-core/contract_join, cli-core/entity_inventory, cli-core/sizing_descriptor +1 | yes | yes | no |
| 2026-11-01 | a431a7885f2bc0444903b42859ec924fe73c211a | fix(issues 2175/2167): materialize rebases path deps; build cleans an entry whose cargo root changed | cli-core/builder, cli-core/cmd, cli-core/orchestration +1 | yes | yes | no |
| 2026-11-01 | a88bf4595db8df8d5de29b0c7ba89edb0f883a47 | test(cli): board_new_scaffold runs the nros binary cargo built for it | packages/cli/nros-cli, packages/cli/nros-cli-core | yes | no | no |
| 2026-11-01 | 993eaf7c2ff52a7ec62e353dc98372c8fcc02a7e | test(cli): use CARGO_BIN_EXE_nros in the moved board_new_scaffold | packages/cli/nros-cli | yes | no | no |
| 2026-11-01 | a7fd133ade96b8f0320e0ea821fd83200c9f6e46 | fix(cli): the cargo-leaf contract join keeps the declared ingress | cli-core/contract_join, cli-core/entity_inventory | yes | yes | no |
| 2026-11-01 | e1d747621aded8f7a7d686d68624518b246cbe2b | feat(phase-529 W1, schema): [board.flash], [image.<id>.flash/console], prepare steps and command templates | cli-core/orchestration, packages/core/nros-orchestration-ir | yes | yes | no |
| 2026-11-01 | 7a8522a2f55a095a0ec3c0877281263e76a5e531 | feat(phase-526 W1): the 'nros dev' tier, with silent aliases | cli-core/cmd, cli-core/lib, packages/cli/nros-cli | yes | yes | no |
| 2026-11-01 | c59982043c1b41cda7076d7dfb10dde1a8306074 | feat(phase-526 W1): 'nros help --aliases [--json]' prints the alias table | cli-core/cmd, packages/cli/nros-cli | yes | yes | no |
| 2026-11-01 | 087f8d05a5c1fb74f62dabce9cdfbe7109d2d99d | chore(deps): ros-launch-manifest v0.3.1, play_launch 0.22.0 (2c66272d) | play_launch pin; packages/cli/Cargo.lock, packages/cli/nros-cli-core, packages/cli/nros-launch-resolve +1 | yes | yes | no |
| 2026-11-01 | 2733f79a2b5239dc1c6c29506b624ee58faba90f | feat(phase-527 W3): packages/runners workspace and the nros-extension SDK crate | cli-core/lib, packages/cli/Cargo.lock, packages/cli/cli-source-dirs.txt +2 | yes | yes | no |
| 2026-11-01 | e3d6a9acd2f2e8ded5d74e0c3ff8206f4fe52c5f | feat(phase-521 W6a): entries park until their next deadline | cli-core/cmd, examples/templates/multi-node-workspace, packages/cli/cargo-nano-ros | yes | yes | no |
| 2026-11-01 | 5582a7a4fe0f0723ab99099038961ac17a9968f2 | feat(phase-526 W2): the user tier regrouped, with noting aliases | cli-core/cmd, cli-core/lib, packages/cli/nros-cli | yes | yes | no |
| 2026-11-01 | 7b521b1bbb28ab27c28f66aaf4e2d4ce2e9868a2 | feat(phase-524 W3, RFC-0115): Pico W board package and registry row | cli-core/cmd, cli-core/codegen, packages/cli/nros-entry-lower +1 | yes | yes | no |
| 2026-11-01 | 15b564f403fab6b009f1e790b1877af56e80e947 | feat(phase-528 W1): the RunPlan resolver, 'nros build''s next step from the plan, 'nros run --dry-run --why' | cli-core/cmd, cli-core/lib, cli-core/orchestration +3 | yes | yes | no |
| 2026-11-01 | ee8f3e5de6498ed091e13c4aada885e3c1140209 | feat(phase-526 W5): help text says what a verb does; history moves to // comments | cli-core/cmd, packages/cli/nros-cli | yes | file-only | no |
| 2026-11-01 | 23194cba50e83faf556652d0b0ac32d7ab144a5c | feat(phase-524 W4a): twin probe tracks renode-nucleo and wokwi-pico | cli-core/cmd, cli-core/orchestration | yes | yes | no |
| 2026-11-02 | be16c9aabd0c05a28ec955beef03a98064fc8151 | feat(phase-529 W1): execute a RunPlan's prepare steps | cli-core/cmd | yes | yes | no |
| 2026-11-02 | 5fa4301cc49074f94c991968e49c370af780eb25 | feat(phase-529 W4): 'nros bench scan/list' and RFC-0118 D6 port resolution | cli-core/cmd, cli-core/lib, packages/cli/nros-cli | yes | yes | no |
| 2026-11-02 | ddecfc0f426ca3a730631440cbc9a53d11a685b3 | fix(issues 2192, 2189): west fixtures per Zephyr line; a sibling image reaches Kconfig or is refused | cli-core/cmd | yes | yes | no |
| 2026-11-02 | 4118088106a9a3289146331c9d3bb03f77801ff6 | feat(phase-525 W2): the single-package front door, 'nros new --board' | cli-core/cmd, packages/cli/cargo-nano-ros, packages/cli/nros-cli-core | yes | yes | no |
| 2026-11-02 | 43de05d040890c3152a72cf0b94090b2996e7179 | ci(phase-524): the Wokwi twin leaves CI; it is user-run | cli-core/cmd | yes | no | no |
| 2026-11-02 | a2b927b307ca1cbaf900db0c8423b5664f2be3c9 | feat(phase-527 W1): the runner and command provider kinds | cli-core/builtin_verbs, cli-core/lib, packages/cli/Cargo.lock +3 | yes | yes | no |
| 2026-11-02 | 24c95fb45d7fdd88867fe0c8332658e54994dcd7 | feat(issue 2194): a board's [knobs] names any registry knob, and every road carries it | cli-core/cmd, cli-core/orchestration, packages/tooling/nros-platform-config | yes | yes | no |
| 2026-11-02 | 7c71c5cbe231fa9fec5297bbba8ec61db3b5ce65 | fix(#2214): a value-fault hazard is not observed through the silence row | packages/core/nros-orchestration-ir | yes | yes | no |
| 2026-11-02 | 1f0fc2b0be17bec1871e386510718daa69299f3e | feat(phase-525 W1): the user surface names no internal id | cli-core/builder, cli-core/cmd, packages/cli/cargo-nano-ros +2 | yes | yes | no |
| 2026-11-02 | d703033d438377b8ce5a28db105b028d7e16f3b2 | chore(deps): ros-launch-manifest v0.3.2, play_launch 0.23.0 (ea18e049) | play_launch pin; packages/cli/Cargo.lock, packages/cli/nros-cli-core, packages/cli/nros-launch-resolve +1 | yes | yes | no |
| 2026-11-02 | bc2647c8fbef4aea80b5d8d70d69f5f81f46b554 | fix(phase-527 W3): RunPlan prepare steps carry 'run' and a typed 'wait_for' | cli-core/cmd, packages/cli/nros-cli-core, packages/runners/nros-extension | yes | yes | no |
| 2026-11-02 | 153a3e7e189847bb911c5d8759b8670e6d0bdeef | fix(issue 2216): the entry-root clean no longer stops a fresh fixture build | cli-core/builder, cli-core/cmd | yes | yes | no |
| 2026-11-02 | 2f31c97b5b673900827eff8a93ee1a17e9a901da | feat(phase-526 W3): colcon's flag names on build, list, sync and new | cli-core/builder, cli-core/cmd, packages/cli/nros-cli +1 | yes | yes | no |
| 2026-11-02 | 6118fcb83accd49640e7af686ce177e5b44512fb | feat(phase-526 W4): check-cli-old-spellings, and the tree on the new spellings | cli-core/cmd, examples/templates/multi-node-workspace, packages/cli/cargo-nano-ros | yes | yes | no |
| 2026-11-02 | a7a9fecf2b17b675a1e2886fce3a87bac583a4b0 | feat(phase-527 W2): the host build role in nros build | cli-core/builder, cli-core/cmd, packages/cli/cargo-nano-ros +1 | yes | yes | no |
| 2026-11-02 | e5cb37d28f70281675a964e87ed42b1c1d11f017 | feat(RFC-0117 D4): '--generated-base' on the configure verb (then still named sync) names the generated-crate directory | cli-core/cmd, cli-core/leaf_payload_classes | yes | yes | no |
| 2026-11-02 | fcce4781aab3c707a93bf8181a6198615c0b7a3d | fix(issue 2211): check a Zephyr Rust image's triple against the board '-b' names | cli-core/cmd | yes | yes | no |
| 2026-11-03 | 2ab3abb92ddc696389d66de41128aabb39e1ebae | feat(phase-521 W6)!: retire the ESP32-C3 bare-metal board (RFC-0113 D5) | cli-core/builder, cli-core/cmd, cli-core/codegen +7 | yes | yes | no |
| 2026-11-03 | 390e432a5c9a494902d87889c8ee58b78b4a3266 | feat(phase-521 W7): the Zephyr idle-wake witness, and the first RTOS XRCE row | cli-core/cmd | yes | no | no |
| 2026-11-03 | 4fabf3475920007fd4fc30708b93e61543fae515 | feat(phase-521 W8a): 'px4' joins FRAMEWORKS, with the rank-ordered work-queue table | cli-core/cmd, packages/core/nros-orchestration-ir | yes | yes | no |
| 2026-11-03 | 62fc653e01f616fc51cf71d7167226dbab3ed0db | fix(issue 2207): a zenoh client open follows a stated connect budget, not a test-sized retry loop | cli-core/cmd, packages/tooling/nros-platform-config, packages/tooling/nros-zephyr-build | yes | yes | no |
| 2026-11-03 | 22e236726e34d9ea108da941e0788c79b03d9414 | feat(phase-521 W8b): the generated PX4 entry, one work item per tier | cli-core/codegen | yes | yes | no |
| 2026-11-03 | b80c8e0059afb0b727bcc74a2b398158ae29510c | feat(phase-528 W1): the emulator NIC and a console command reach the RunPlan | cli-core/cmd, packages/cli/nros-cli-core, packages/runners/nros-extension | yes | yes | no |
| 2026-11-03 | 4250e2bea03e0b68c4107ba548e015ce0b6bc539 | feat(phase-521 W8d): the PX4 examples on the generated entry; uORB states Notify | cli-core/cmd, cli-core/codegen | yes | yes | no |
| 2026-11-03 | 9601104205ca2572136045195dd077425d80ee9d | feat(phase-521 W8e): PX4 SITL runs in CI; the uORB cell is Gated, not carved out | cli-core/cmd | yes | no | no |
| 2026-11-03 | 7ff309aeeb05b276854240026ca09c7b3e5a6f4a | feat(phase-528 W3): runner packages native, qemu, fvp, west, command + check-board-runner-resolves | cli-core/cmd, packages/cli/nros-cli-core, packages/runners/nros-extension | yes | yes | no |
| 2026-11-03 | 00f005db90e4455a3dfa175e7ee088f2b5c605fb | feat(phase-521 W8e/f): D2 measured under PX4's work queues; PX4 admitted to Tier 1 | cli-core/codegen | yes | yes | no |
| 2026-11-03 | 3c2ff6a4fb904dd79ca1d57da68ffdb99206dfc8 | feat(phase-528 W1): how a board runs has one source, the descriptor | cli-core/cmd | yes | yes | no |
| 2026-11-03 | 362777df96b8886206a8bd75e2ec6d4a959b9a21 | fix(issue 2229): resolve Zephyr board facts from NROS_IMAGE_SYSTEM_DIR | cli-core/cmd | yes | yes | no |
| 2026-11-03 | 9ca98d552064688c3ae7a90939c86045751b42dc | fix(#2215): a C++ subscription feeds its topic's age row from the stamp | packages/cli/rosidl-codegen | yes | yes | yes |
| 2026-11-03 | 98cb814a11b231d99162554ec7668bd2e9648902 | chore(deps): ros-launch-manifest v0.3.3, the standard names | packages/cli/Cargo.lock, packages/cli/nros-cli-core, packages/core/nros-orchestration-ir | yes | yes | no |
| 2026-11-03 | ce09eba73d5ed39de5ba45b91dfd2998dc2e4a96 | feat(phase-528 W4): nros run executes its RunPlan | cli-core/cmd, cli-core/lib, cli-core/target_session +3 | yes | yes | no |
| 2026-11-03 | c331f20a95df6b36c978a6a8817f726903ae6758 | chore(phase-528 W4): record the session's three unsafe sites | cli-core/cmd | yes | file-only | no |
| 2026-11-03 | 1dd9094e5631252f32ce39b91bfe904f38b3839f | docs(phase-528 W4): the book and the CLI tests know nros run runs | packages/cli/nros-cli | yes | no | no |
| 2026-11-03 | d8f1fbf45c5a57441a9240aeb00ed8d796ca0f5a | feat(phase-528 W4): console commands, the qemu serial pty, and --prefix on the host runner | cli-core/cmd | yes | yes | no |
| 2026-11-03 | c0672904c26d0bda175213200e69a1c381bb0ff6 | fix(phase-528 W4): the run builds what the plan named; a serial guest waits for its router | cli-core/cmd | yes | yes | no |
| 2026-11-03 | c341bb5c8e50318f2dd6cf084c5994deb79de724 | chore(phase-528 W4): format, and issue 2231's links both ways | cli-core/cmd | yes | yes | no |
| 2026-11-03 | 68138b29339227a32d722f9f398fc5fb2d48b4cc | feat(phase-529 W2): the serial console runner and 'west flash'; espflash deferred | cli-core/cmd, packages/cli/nros-cli-core | yes | yes | no |
| 2026-11-03 | 6cf87005d80af1e28fd255c633edf05bc7f484bf | chore(deps): ros-launch-manifest v0.3.4, play_launch 0.24.0 (3a813cfe) | play_launch pin; packages/cli/Cargo.lock, packages/cli/nros-cli-core, packages/cli/nros-launch-resolve +1 | yes | yes | no |
| 2026-11-03 | 12f5ce0c3912e7fd76064dc90af1648342f4ac28 | fix(issue 2227): NuttX build scripts watch the config header they read, not the shared tree's | packages/boards/nros-board-common, packages/tooling/nros-build-paths | yes | yes | no |
| 2026-11-03 | ce89c8eb6f8402341b5a1ee77569c84230ea2061 | feat(phase-526): --parallel-workers defaults to the CPU count, under one jobserver | cli-core/builder, cli-core/cmd | yes | yes | no |
| 2026-11-03 | be018d11ac7dbe28efe9534e3c605d8b439d65d8 | feat(RFC-0117 D4): 'nros build -j N' is the job knob; '--parallel-workers' is refused | cli-core/builder, cli-core/cmd, packages/cli/nros-cli-core | yes | yes | no |
| 2026-11-03 | 769279f06388959b793cbde8048adae7d2a9eab6 | fix(issue 2224): board-facts refuses a named image it cannot resolve instead of panicking | cli-core/cmd | yes | yes | no |
| 2026-11-03 | ad435dec26b9fad7693937475d95bf4cc93686c2 | feat(phase-527 W2b): declared workspace overrides for provider packages | cli-core/cmd, cli-core/lib, cli-core/orchestration +3 | yes | yes | no |
| 2026-11-03 | 1cf35ddafbab165176db227066c78347db1fbd8b | test(phase-527 W2b): declare the host-role fixture's 'native' override | packages/cli/nros-cli-core | yes | no | no |
| 2026-11-04 | 833e987325a5b0ed47567ce9c595a9a6cb0c7021 | chore(deps): ros-launch-manifest v0.3.5, play_launch 0.24.1 (3b863cea) | play_launch pin; packages/cli/Cargo.lock, packages/cli/nros-cli-core, packages/cli/nros-launch-resolve +1 | yes | yes | no |
| 2026-11-04 | 43ff5b706e332a479215e61ea9b86d93cdbb3258 | docs(phase-529, phase-533): move the bench-only items to their own phase | cli-core/cmd | yes | file-only | no |
| 2026-11-04 | 620907430aae5fe03bc605140c24b6cbcf50a766 | feat(phase-529 W3): nros flash and nros monitor | cli-core/cmd, cli-core/lib, packages/cli/nros-cli +1 | yes | yes | no |
| 2026-11-04 | 764e8f3c432d379c1b547cfaaa84336b1f59ff6c | chore(phase-529 W3): select_target, and the monitor test's pty in the census | cli-core/cmd | yes | yes | no |
| 2026-11-04 | b12a87e8bd1041f076cc6f922545a48d14e0a6b8 | feat(phase-528 W4): nros run resolves its runner under the override policy | cli-core/cmd | yes | yes | no |
| 2026-11-04 | 85f5f42ffa75aea648c40d9631ca227a46e437a4 | feat(phase-524 W4c): a PlatformId and a Renode smoke cell for the Nucleo-F767ZI | cli-core/cmd | yes | yes | no |
| 2026-11-04 | 083f223150d5041b0e280d334eca536d1aeb0bc4 | feat(phase-527 W2c): source roots are peers; overrides live in nros.toml | cli-core/cmd, cli-core/lib, cli-core/orchestration +3 | yes | yes | no |
| 2026-11-04 | 905d98750fae217bfb16b74d62ecbc85a092d9be | feat(phase-527 W2c): the leaf system.toml fallback is one function and says where to move | cli-core/provider_overrides, packages/cli/nros-cli-core | yes | yes | no |
| 2026-11-04 | ddedc4fc574bb7e8f24502d10806a8caa4dfaf78 | test(phase-527 W2c): the host-role fixture declares its override in nros.toml | packages/cli/nros-cli-core | yes | no | no |
| 2026-11-04 | 7e68b157643b1abf25514650184aa01dcc003af6 | feat(phase-525 W4): the first chapter runs a board over serial, timed | cli-core/cmd | yes | yes | no |
| 2026-11-04 | f1fee542e8735e216bf7bcce36c71ba9ad0691b6 | chore(deps): play_launch 0.24.2 | play_launch pin | yes | yes | no |
| 2026-11-04 | 20e914aafd129d40321f91a70b938d76e542af07 | feat(phase-527 W2d): --base-paths names the source roots, on every verb | cli-core/builder, cli-core/cmd, packages/cli/cargo-nano-ros +1 | yes | yes | no |
| 2026-11-04 | 526c46ec8f909ab540d27040e3c586782939d524 | fix(issue 2219): nros build picks the jobserver form for the make on PATH, whatever drives the build | cli-core/builder, cli-core/cmd | yes | yes | no |
| 2026-11-04 | ce50a8342a2318de40b8f50bc3e5d68c1b21f642 | feat(cli): 'nros locate tool <name>' answers an SDK tool's directory | cli-core/cmd, packages/cli/nros-cli | yes | yes | no |
| 2026-11-04 | 1fcab1196d2913d81da9377c1b7ffaf0d70f86fa | chore(deps): ros-launch-manifest v0.3.8, play_launch 0.25.0 (phase 534 W1, W2, W4) | play_launch pin; packages/cli/Cargo.lock, packages/cli/nros-cli-core, packages/cli/nros-launch-resolve +1 | yes | yes | no |
| 2026-11-04 | af88065b85ff8e24f692c356f2e4f492df9a19b3 | refactor(cli): one shared exclusive file lock (phase-530 W1) | cli-core/file_lock, cli-core/lib, cli-core/orchestration | yes | yes | no |
| 2026-11-04 | 6e4630000d7e46723dd51c75c6b5569a4a649a4f | feat(cli): the configure stamp: input digest, recorded env (phase-530 W1) | cli-core/configure_stamp, cli-core/lib, cli-core/orchestration | yes | yes | no |
| 2026-11-04 | eefb55c02ed82fcbfe95f91ff14c779539f3f775 | fix(cli): configure stamp review fixes (phase-530 W1) | cli-core/configure_stamp, cli-core/orchestration | yes | yes | no |
| 2026-11-04 | 66c17b835b6aafef49c5dc44a67533d8afcec2bc | feat(cli): nros configure, with sync as its alias (phase-530 W1, RFC-0120 D2) | cli-core/builder, cli-core/cmd, cli-core/configure_stamp +6 | yes | yes | no |
| 2026-11-04 | 9eadd2f4dcccd88795a086e908b194b55a9c6623 | fix(cli): configure review fixes: leaf image switch, lock seed in C1 (phase-530 W1) | cli-core/cmd, cli-core/configure_stamp, packages/cli/nros-cli-core | yes | yes | no |
| 2026-11-04 | 74d5c9535134f7403a35410b7838b2680024408c | fix(cli): configure --offline reaches the lock prune; selection writer moves the marker (phase-530 W1) | cli-core/cmd, packages/cli/nros-cli-core | yes | yes | no |
| 2026-11-04 | 3d2131bffb410d80da3739f46848f03a8dc6da12 | feat(cli): nros build configures implicitly, like cargo (phase-530 W1, RFC-0120 D3) | cli-core/builder, cli-core/cmd, packages/cli/nros-cli-core | yes | yes | no |
| 2026-11-04 | 6dbacfe30b42d0f0930a3967094ceb09fb9d5ca4 | fix(cli): configure stamp review fixes: skip stamps, dry-run, ament, remedies (phase-530 W1) | cli-core/abi_guard, cli-core/cmd, cli-core/configure_stamp +7 | yes | yes | no |
| 2026-11-04 | 4def2a928e66bb9e2fefcd77193c0cf4e574469a | fix(cli): a skip stamp re-checks its image's preflight (phase-530 W1, Ruling R19) | cli-core/cmd, cli-core/configure_stamp | yes | yes | no |
| 2026-11-04 | 318e796c5286634166e3a64857da2bd31dac8c85 | chore: sweep nros sync -> nros configure (phase-530 W1, check-cli-old-spellings --fix) | examples/templates/multi-node-workspace, examples/templates/multi-node-workspace-cpp | yes | no | no |
| 2026-11-04 | 9e26d88e3f47472e0de5a15ae7dba57f8b287cdd | fix(cli): configure's census child no longer deadlocks on its lock (phase-530 W1, Ruling R20) | cli-core/cmd | yes | yes | no |
| 2026-11-04 | 9839080d7b797b76739a7c18d9abd97eab74a348 | fix(cli): configure final review fixes (phase-530 W1, I1 I2 R22 R25) | cli-core/cmd, cli-core/configure_stamp, cli-core/file_lock +2 | yes | yes | no |
| 2026-11-04 | 2c4e45476f54ae1eb92cdc1eb1e4fcc722b91acd | fix(cli): configure stamp: one search path, whole probe key, recorded env (phase-530 W1) | cli-core/cmd, cli-core/configure_stamp, cli-core/orchestration +1 | yes | yes | no |
| 2026-11-04 | 4146bfc2000110e0f9ce3da059a140b774ca0506 | fix(phase-530 W5): a reader digests the search path configure sets | cli-core/configure_stamp | yes | yes | no |
| 2026-11-04 | 0d2c79d67cf59735df8c611a901050b54d4fba94 | refactor(cli): one derivation of configure's default search path (phase-530 W1) | cli-core/cmd, cli-core/configure_stamp | yes | yes | no |
| 2026-11-04 | d8dc585f1011d0ea9b33d56bd5654ead311bdeb1 | fix(cli): configure round 2: dry runs write nothing, search path is an argument (phase-530 W1, R43 R44 R45) | cli-core/cmd, cli-core/configure_stamp, cli-core/contract_join +3 | yes | yes | no |
| 2026-11-04 | d6cb6fda0c6e4a9149337aa7b2e78b5d22163703 | fix(cli): R43 follow-ups: a dry run names its step; tests pin the new rule (phase-530 W1) | cli-core/cmd, cli-core/configure_stamp, packages/cli/nros-cli-core | yes | yes | no |
| 2026-11-04 | 5c36de5d6816b5f8ce4bc5a8c99209fc9a73892b | fix(cli): configure meets main's run, Args and docs (phase-530 W1 rebase) | cli-core/cmd, packages/cli/nros-cli-core | yes | yes | no |
| 2026-11-04 | a3d85876786936bce1d158809eb300592cd056cc | fix(cli): follow main's source-root API after the rebase (phase-530 W1) | cli-core/cmd, cli-core/configure_stamp | yes | yes | no |
| 2026-11-04 | 47c0a26fb910a1896e83e28053b640ad2edc1d68 | fix(#2253): a generated entry honours 'panic = "platform"' | cli-core/builder, cli-core/orchestration | yes | yes | no |
| 2026-11-04 | 841eacb60a5b87881d5951b9ecc0fe3825f8ac4d | feat(phase-527 W2e): a duplicate inside one source root is refused too | cli-core/builder | yes | yes | no |
| 2026-11-04 | 60139fff8f6de8232153988347f3413770124847 | feat(phase-534 W3)!: rlm v0.3.9 (model schema 4); nano-ros takes the standard names | play_launch pin; cli-core/cmd, cli-core/codegen, cli-core/contract_join +11 | yes | yes | no |
| 2026-11-04 | a6bae14327972722c88c84fda512dd469c34e029 | feat(phase-524 W4b): Nucleo-F767ZI runs in its Renode twin through 'nros run' | cli-core/cmd, cli-core/orchestration | yes | yes | no |
| 2026-11-04 | 0b548e6ee7e486d42b5bc8c52d588611ac8a0dcf | feat(phase-527 W4): dispatch an unknown verb to its command package | cli-core/builder, cli-core/builtin_verbs, cli-core/cmd +2 | yes | yes | no |
| 2026-11-04 | 0a2e00a1771e86754702d0ceae0b2f83dfafbc8c | feat(phase-535): the C++ workspace packages run the ROS 2 tutorial programs | packages/cli/nros-cli-core | yes | no | no |
| 2026-11-04 | f26a43d569d4b53cb512b2eb14fc41e0721823b1 | feat(phase-527 W6): the release underlay - prebuilt runner packages in share/nros/packages | cli-core/builder, cli-core/cmd, cli-core/orchestration +3 | yes | yes | no |
| 2026-11-04 | 5addd391e71ccfd57e920b1d2959ce38b72c88fd | test(cli): list shipping contracts from the index, not the disk (issue 1565 class) | packages/cli/nros-cli-core | yes | no | no |
| 2026-11-05 | 353bea20afd8a6faefb669e6f41ed25907ab0900 | docs(phase-532): two books by audience; the user book teaches the workspace | cli-core/cmd, cli-core/orchestration, packages/cli/cargo-nano-ros +3 | yes | yes | no |
| 2026-11-05 | dbb309f1beb22c1f37569050497a875e3a4e3905 | feat(phase-531 W2): system.toml only in a bringup - two ratchets and a sync warning | cli-core/cmd | yes | yes | no |
| 2026-11-05 | ac2022e7596ed4f08e580e2f487b8ead1645bdb1 | feat(sched): system.toml writes tasks, rlm v0.3.10 (phase 536 W1) | play_launch pin; cli-core/builder, cli-core/cmd, cli-core/codegen +8 | yes | yes | no |
| 2026-11-05 | 9359ff2467102f56035ec65932a3c4831dcd1ab8 | feat(phase-527 W5): nros router and nros px4 become command packages | cli-core/builder, cli-core/cmd, cli-core/lib +2 | yes | yes | no |
| 2026-11-05 | ec03362d08f16dcdbb8aac2dfd35710e9aa147cd | feat(sched): model schema 5, tiers refused, rlm v0.3.11 (phase 536 W3) | play_launch pin; cli-core/builder, cli-core/cmd, cli-core/codegen +7 | yes | yes | no |
| 2026-11-05 | 1f01a25504e826e074230e3a05e0db5f312eb2a6 | fix(issue 2280): the metadata probe skips a Zephyr west application instead of configuring it for the host | cli-core/builder, cli-core/cmd, cli-core/orchestration | yes | yes | no |
| 2026-11-05 | 0c17ad778ba860d01c74da418e521e8a151bed1f | chore(deps): rlm v0.3.12, play_launch 0.29.0 (phase 536, rlm R+2) | play_launch pin; packages/cli/Cargo.lock, packages/cli/nros-cli-core, packages/cli/nros-launch-resolve +1 | yes | yes | no |
| 2026-11-05 | 5ebb55075da44ab24ecc39da7631617b43c6144f | docs(book): move RTIC to Internals; drop it from the user book | cli-core/cmd, packages/core/nros-orchestration-ir | yes | yes | no |
| 2026-11-05 | 5fb20694be5feecf32678aed86ee20d11616fee8 | feat(phase-527 W7): runner and command scaffolds, and their checks | cli-core/builder, cli-core/cmd, cli-core/lib +4 | yes | yes | no |
| 2026-11-05 | 0e1b18af397432091101731b976d940eea7b8d92 | fix(issue 2281): a Zephyr C/C++ image stops relinking on every nros build / nros run | cli-core/builder, cli-core/cmd, packages/cli/nros-cli-core | yes | yes | no |
| 2026-11-05 | 30f8f1032960f9891a4f914f770c64d2ecd10f1f | fix(#2288): preflight asks rustup from the workspace it builds | cli-core/builder, cli-core/cmd | yes | yes | no |
| 2026-11-05 | 79723e8f41a2422d0cde1324404671776f36558f | docs(phase-536 W0): the tier rename table; task record -> callback record | cli-core/cmd, cli-core/codegen, packages/core/nros-orchestration-ir | yes | yes | no |
| 2026-11-05 | 620f4da1d8dc85574ab4de147dca3389d7cd461c | feat(phase-531 W3/W4): nros new writes a workspace; nros run <node> | cli-core/builder, cli-core/cmd, cli-core/model_gate +5 | yes | yes | no |
| 2026-11-05 | c7c83cd35e4114813e4a08a933b0922e8bf8856c | feat(phase-536 W2)!: a scheduling tier is a sched task in nano-ros's own names | cli-core/builder, cli-core/cmd, cli-core/codegen +9 | yes | yes | no |
| 2026-11-06 | d9e76d8ebba227fad034039d8eb6cbdeb56cfc8f | fix(issue 2282): nros new's next steps start the image the way the board says | cli-core/cmd | yes | yes | no |
| 2026-11-06 | 7b7a85a4b40e12cf8609043bce15fb8dc61ab47e | feat(phase-531 W5): the generated entry states its own selection | cli-core/builder, cli-core/cmd, cli-core/orchestration +1 | yes | yes | no |
| 2026-11-06 | d5d17f78df1a7d2830a02ffc0fba54330c56e4c9 | fix(phase-528 W5): nros run writes the console's last bytes before it exits | cli-core/cmd | yes | yes | no |
| 2026-11-06 | 0f594029b9a550f175207771c135cae6f2ea7a19 | perf(phase-528 W5): a runner lookup walks only the in-tree runner packages | cli-core/cmd, packages/cli/cargo-nano-ros | yes | yes | no |
| 2026-11-06 | cde4979528653c851f0d43794e42b26fe6238a17 | perf(phase-528 W5): a session's teardown answers an empty group in one syscall | cli-core/target_session | yes | yes | no |
| 2026-11-06 | 3ed425068acf7d3572f856470f463ca29346632b | fix(issue 2260): scaffold the sourced ROS 2 edition; nros run warns on a mismatch | cli-core/cmd, packages/cli/nros-cli-core | yes | yes | no |
| 2026-11-06 | 028a8958958ebab556ce2fb4cfd7e02f1c8eee12 | fix(issue 2254): a new nros build jobserver retires the orphaned FIFO dirs | cli-core/builder, cli-core/cmd | yes | yes | no |
| 2026-11-06 | 4a00cdd4830ac485a6e2abda23877d7cbfba3bce | docs(phase-536 W4)!: say sched task in records, messages and docs; archive phase 536 | cli-core/builder, cli-core/cmd, cli-core/codegen +14 | yes | yes | yes |
| 2026-11-06 | ab3132f0f07ff33f1bbde7f1814d9b039a1c0c1a | feat(phase-535 W3 pilot): freertos example pairs as workspace images | cli-core/builder, cli-core/cmd | yes | yes | no |
| 2026-11-06 | af170a63ed4ff340204f0b512f298003cbe434de | test(phase-535 W3 pilot): the selection-package reach floor follows retired leaves | cli-core/cmd | yes | file-only | no |
| 2026-11-06 | 45c006922d6de15d28163e352277fcf73ffb2f15 | fix(phase-531 W4): a workspace's C/C++ node package names no DEPLOY | cli-core/builder, cli-core/cmd, packages/cli/cargo-nano-ros | yes | yes | no |
| 2026-11-06 | 53c78653db2fff7859619c1d639b82646231c730 | feat(probe): keep awaits only where a CLI fix is still in flight | cli-core/cmd | yes | no | no |
| 2026-11-06 | 07788921505ddad79f4ebaf018c4969af61692cd | fix(cli): a package-only leaf's configure stamp sees a deleted generated/ crate | cli-core/configure_stamp | yes | yes | no |
| 2026-11-06 | ba2a30f4f8790eb32a9e38a6d8afbf37c93d7dbd | fix(issue 2257): a released nros reads the SDK index it ships with | cli-core/cmd | yes | yes | no |
| 2026-11-06 | 03e700baba77fccf23c55e8ec37af0bd54d055e1 | docs(book, phase-537 W1): move the Nucleo-F767ZI page to starters/ | cli-core/cmd | yes | file-only | no |
| 2026-11-06 | e9d681109249c7663114d780c63c57d6f2dc4c6e | docs(book, phase-537 W1): move the Tutorial pages | cli-core/cmd, packages/cli/cargo-nano-ros | yes | file-only | no |
| 2026-11-06 | 4ac097bc8cf4416f2e2b462bb8849c37d7e08cac | docs(book, phase-537 W1): move the User guide pages into their task groups | cli-core/cmd, packages/cli/cargo-nano-ros, packages/core/nros-rmw | yes | yes | no |
| 2026-11-06 | e45ab60cba2a3dd38c9bf1c6bed7ed4391dd2105 | docs(book, phase-537 W1): move the Background pages | packages/core/nros-orchestration-ir | yes | yes | no |
| 2026-11-06 | dcd1011ad291ae61edadf6f44984eb52a21bd0d9 | docs(book, phase-537 W1): move implementer pages and Arm FVP to Internals | cli-core/cmd, packages/core/nros-rmw | yes | yes | no |
| 2026-11-06 | f37f49750a09f0d2b1284d02c91af2331d69d799 | docs(boards): point the offline probe's note at the moved page | cli-core/cmd | yes | no | no |
| 2026-11-06 | 8fcd95e7044943b433daecebb182ac1c809b8db1 | style(cli): rustfmt the scaffold test's moved book paths | packages/cli/cargo-nano-ros | yes | no | no |
| 2026-11-06 | c6d2099c1fb978aabeca4f34407ec843da7891b5 | style(cli): rustfmt the other two moved book paths | cli-core/cmd | yes | yes | no |
| 2026-11-06 | cb6e117961cea453ac7448e4029120e8f712f0c6 | fix(issue 2296): nros configure's stamp records the resolver pin | cli-core/cmd, cli-core/configure_stamp | yes | yes | no |
| 2026-11-06 | c7fc653e23523f29cf55dccec2ce5c9d61f0aec3 | feat(probe): drop the bug-1 awaits; the C scaffold names its DEPLOY | cli-core/cmd | yes | no | no |
| 2026-11-06 | f7666ab0e127d9cbe4a3bdde3fee77996bc9bf04 | feat(issue 2197): 'nros setup --offline-dirs' names what an air-gapped copy needs | cli-core/cmd | yes | yes | no |
| 2026-11-06 | 5ba6a9de660bbf34fd8f78e5e7cefa5be9f94003 | fix(zephyr): set up a C-only west workspace, and keep a relative workspace path | cli-core/cmd | yes | yes | no |
| 2026-11-06 | 2983667d2ba50dc57033e40dd0f9937d681f850e | feat(phase-528 W5): QEMU cells launch through 'nros run --plan' | packages/tooling/nros-qemu-ladder | yes | yes | no |
| 2026-11-06 | c123775ff74330c80ee18730607f01d5ca3e2ac7 | chore(issue 2283)!: Wokwi is no twin; the Pico W has none | cli-core/cmd, cli-core/orchestration, packages/cli/nros-cli-core +3 | yes | yes | no |
| 2026-11-06 | 5e0cbce9c3578dd4fc45efd1e9de79337dba8570 | test(issue 2283): the scaffold reach check asks only of a board a leaf names | cli-core/cmd | yes | file-only | no |
| 2026-11-06 | a3b092dbbbcb0834879a7121e1690ae353fc7c2a | docs(book): rewrite The execution model | packages/core/nros-orchestration-ir | yes | yes | no |
| 2026-11-06 | 9eff7e19e6b893ab18763a3547db54c38dec8a88 | fix(#2298): a workspace image sizes its take buffer and payload classes | cli-core/cmd, cli-core/leaf_payload_classes, cli-core/leaf_take_buffer | yes | yes | no |
| 2026-11-06 | 8d7bf797412b381820de478faa2d384c15366fea | docs(book): generate the CLI reference from the CLI's own help | cli-core/cmd, packages/cli/nros-cli | yes | yes | no |
| 2026-11-06 | da141c19c9cc12d62818d96695bbfb8b41866dbd | fix(cli): name nros configure's --nano-ros-root value DIR | cli-core/cmd | yes | yes | no |
| 2026-11-06 | 4706bd4267a780059859b2a79c271e54a2c49f20 | feat(phase-535 W4): linux example pairs as workspace images, all three RMWs | packages/cli/nros-cli-core | yes | no | no |
| 2026-11-06 | 73da368e4c76ddd31ec25f087dc04e17999fab65 | fix(zephyr): a board that IS the network turns the network stack on | cli-core/cmd | yes | file-only | no |
| 2026-11-06 | cc98a598229462ca96d1ff902db6aed458f1661a | fix(issue 2270): a scaffolded talker builds quietly | cli-core/builder, cli-core/cmd, cli-core/codegen +12 | yes | yes | no |
| 2026-11-06 | 61b3361790c09a05eeb5734f11d384f7094d8c63 | docs(book): merge the board pages into Add a board | cli-core/cmd, packages/core/nros-orchestration-ir | yes | file-only | no |
| 2026-11-06 | 3157f8ddd689c2e56c66362dda2d34caa388901c | fix(issue 2293): nros config explain finds the workspace's platform packages | cli-core/cmd, packages/cli/nros-cli, packages/tooling/nros-platform-config | yes | yes | no |
| 2026-11-06 | 56c2a8f94bb354270b008884f6245e263a4ccf3c | style(cli): rustfmt the issue-2293 test's imports | packages/cli/nros-cli | yes | no | no |
| 2026-11-06 | da872cb426596af0ed5085d554c6e9c1085b93fb | fix(issue 2290): each Zephyr board's package states its own link | cli-core/cmd | yes | file-only | no |
| 2026-11-06 | 8a2824822b2b14831afb448b6fa8f69d3dc20d17 | fix(issue 2297): a workspace configure stamp sees a deleted generated/ crate | cli-core/cmd, cli-core/configure_stamp | yes | yes | no |
| 2026-11-06 | 5103497eecfdd132d9e2e3e0f93f91cbac25d7b5 | fix(issue 2279): the unsourced-ROS refusal names the verb the reader ran | cli-core/cmd, packages/cli/nros-cli-core | yes | yes | no |
| 2026-11-06 | 5a0a52ba4b010c55df9ea1e8da8353b785c2f1e5 | fix(issue 2311): a flash dry run prints its plan when the port does not resolve | cli-core/cmd | yes | no | no |
| 2026-11-06 | e1990cb54c1d54c249e6c6c970d5e3e737f98de0 | feat(phase-535 W4): threadx-linux example pairs as workspace images | cli-core/cmd | yes | file-only | no |
| 2026-11-06 | eede9044eabaa061e9d3e6756edbb670a1556622 | fix(issue 2291): nros board new --out-of-tree needs no checkout | cli-core/cmd, packages/cli/nros-cli | yes | yes | no |
| 2026-11-06 | 678d1a45360d047534eefcf2c9a16552a7630ce3 | fix(issue 2292): nros new board --for-platform calls the one board scaffolder | cli-core/cmd, packages/cli/nros-cli | yes | yes | no |
| 2026-11-06 | 4acbcd774ecc12d3720edc80733ec3d276ab2407 | fix(issue 2292): an out-of-tree board's next steps name no just recipe | cli-core/cmd, packages/cli/nros-cli | yes | yes | no |
| 2026-11-06 | 76ce475e6bdd8af7d9e49acdd277dd8e2d91bfc1 | fix(issue 2185): a west workspace you made gets the patch set, and an unpatched one is refused | cli-core/builder, cli-core/cmd | yes | yes | no |
| 2026-11-06 | 8592f5001e439a6b2932c368b13f2ac6b212e25c | fix(census): an action declared by its 'actions:' wiring is declared | cli-core/entity_census | yes | yes | no |
| 2026-11-06 | f1461149a64d87e6a6674980052262869276e78c | docs(issues): file 2304, 2305 and 2312 from the phase-537 W5 book session and renode replay | cli-core/entity_census | yes | file-only | no |
| 2026-11-06 | af33d5d5765ba25a51887ba5f9dff9e0ba90c817 | feat(phase-531 W6): nros dev migrate-bringup, the RFC-0121 D8 one-shot | cli-core/cmd | yes | yes | no |
| 2026-11-06 | aa65c47c07907ee47620d7296fe0396f3b76c8fa | fix(build): a message package beside a Rust node is no cmake node | cli-core/builder, cli-core/cmd, cli-core/orchestration +1 | yes | yes | no |
| 2026-11-07 | 9d0b1c2fe0a26626f16d2205834f68fcb33cd7f1 | refactor(cli): retire the manifest [deploy.*] table and the self-bringup it made (phase-531 W7 step 1) | cli-core/cmd, cli-core/orchestration, packages/core/nros-orchestration-ir | yes | yes | no |
| 2026-11-07 | b95fb275a08a77dcddfba58bca0c8d3ec3897707 | feat(phase-535 W4): zephyr native_sim example pairs as workspace images | cli-core/entity_census | yes | yes | no |
| 2026-11-07 | d1c6b4ae9217b20520390f4a9020603bd13d67e8 | feat(issue 2278): the CMake road refuses the bundled interfaces, as configure does | packages/cli/cargo-nano-ros | yes | yes | no |
| 2026-11-07 | 11f38bf779e0d2aad3cf4a18a1ef695259979980 | feat(issue 2294): one user-tier 'nros check <package>' for runner, command and board packages | cli-core/cmd, packages/cli/nros-cli, packages/cli/nros-cli-core | yes | yes | no |
| 2026-11-07 | b00db0e5a497c2be6fd4be7b9fea4333157b3806 | feat(registry): PX4 SITL gets a board-support row, Boots manual | cli-core/cmd | yes | no | no |
| 2026-11-07 | 0c857ab2de32cf136a18a88da1d9395414bab996 | feat(probe): a 'px4' installed-track probe track replays targets/px4.md | cli-core/cmd | yes | no | no |
| 2026-11-07 | 25658ba12239908be5a58fa8452b6b8cd49e5fdf | feat(probe): the px4 track awaits issue 2289 | cli-core/cmd | yes | no | no |
| 2026-11-07 | b7e179015abba9c3c62e98cd89ac2eab897a6047 | feat(probe): the px4 track drops its issue-2289 awaits | cli-core/cmd | yes | no | no |
| 2026-11-07 | 506110302fff936b050dfc0ff89c896cfb4627a5 | fix(registry): the px4 row and track follow the PX4 page to guide/platforms/ | cli-core/cmd | yes | no | no |
| 2026-11-07 | 70ddce6e3216e0355f9470f7711402d1b9f86305 | feat(registry): an external row states its flavour; PX4 reads Boots, manual (phase-542 W0) | cli-core/cmd | yes | no | no |
| 2026-11-07 | a9e810550792fe9e5ae9ecd6092cde08be702e24 | fix(issue 2287): the cmake build dir names the bringup | cli-core/cmd, examples/templates/multi-node-workspace-cpp, packages/cli/nros-cli-core | yes | yes | no |
| 2026-11-07 | 6109d4d89997df7e4efe5bed962c1932c4fd9e31 | fix(issue 2312): the Zephyr C road's nightly is read, installed and checked | cli-core/builder, cli-core/cmd | yes | yes | no |
| 2026-11-07 | a24f04b7677261af8c19f5feeef321e469cb8fb0 | fix(issue 2317): a release trusts its probe sidecars; the talker contract is complete | cli-core/cmd | yes | yes | no |
| 2026-11-07 | 1b444dd6a387f1b70a444f0d3b17c05024cf96b4 | feat(phase-545 W1): resolve every CLI rmw name through the provider scan | cli-core/builder, cli-core/cmd, cli-core/codegen +2 | yes | yes | no |
| 2026-11-07 | d4c28ca6d9d2b3635ffe945b9d1d3d6d4c577af6 | docs(phase-545 W1): strike the deleted rmw helpers as history | packages/cli/cargo-nano-ros | yes | file-only | no |
| 2026-11-07 | c2aa4fc804c814f9626d611936ac423be4f4eac5 | docs(book): put the Nucleo-F767ZI starter on the starter template | cli-core/cmd | yes | no | no |
| 2026-11-07 | af6499e73ce1d91d71b456702e35e2b7570a438b | docs(book): add the mps2-an385 bare-metal starter | cli-core/cmd | yes | no | no |
| 2026-11-07 | 96acddcc7a8a72e62e0b68651726758bfc165a7a | docs(book): add the mps2-an385 FreeRTOS starter | cli-core/cmd | yes | no | no |
| 2026-11-07 | dffc6d3c247d96538ebb1ac6ba21543b412aa67d | docs(book): add the mps2-an385 Zephyr starter | cli-core/cmd | yes | no | no |
| 2026-11-07 | b34bf4831409d4c43b5d7ff477e4ab62ff683bd3 | docs(book): add the NuttX in QEMU (Arm) starter | cli-core/cmd | yes | no | no |
| 2026-11-07 | 15d982a30d55471e15d98342c616ed363505d38a | docs(book): add the ThreadX in QEMU (RISC-V 64) starter | cli-core/cmd | yes | no | no |
| 2026-11-07 | 73d698f52032eb19769a1cc6611282e11b5956b2 | docs(book): add the Linux host starter | cli-core/cmd | yes | no | no |
| 2026-11-07 | a77400d6ee7de1b50582204d3bdd43a2407a9102 | docs(book): add the Zephyr native_sim starter | cli-core/cmd | yes | no | no |
| 2026-11-07 | 9d135ab74653ec54dfce46c509e13d05b1322526 | docs(book): add the FreeRTOS POSIX starter | cli-core/cmd | yes | no | no |
| 2026-11-07 | af04dd8821eb8e8cf2d464db44faf1f746fda1ae | test(cli): read the boot lines and the Rust module pin from the starters | cli-core/cmd | yes | file-only | no |
| 2026-11-07 | 0918c80b1e01661345b58489aca804679070b0b9 | style(cli): rustfmt the printed-run-command test's twin skip | cli-core/cmd | yes | file-only | no |
| 2026-11-07 | cda56030a524dd53fd8102ef4043156958555a40 | feat(probe): the three new starter tracks name what they wait on | cli-core/cmd | yes | no | no |
| 2026-11-07 | a88d1c43489e9fce95a2a6b6a8fd31ec91c35cb9 | docs(book): Tutorial 1, run a talker on an emulated board | cli-core/cmd | yes | no | no |
| 2026-11-07 | 7d8e9c8f6e14ee61cda6671e050abae0f85d45df | docs(book): Tutorial 2, what you just built | cli-core/cmd | yes | no | no |
| 2026-11-07 | a42d55cd6e821b6a3239bdef51fbfc9652e0bba8 | docs(book): Tutorial 3, add a second node, in three languages | cli-core/cmd | yes | no | no |
| 2026-11-07 | 04b71e2690589977e92be021510d2ecfa3a41a2a | docs(book): Tutorial 4, pick and configure the RMW | cli-core/cmd | yes | no | no |
| 2026-11-07 | 4e5f3ae849b7d8de0b2efd8707392fe5a97a3943 | docs(book): Tutorial 5, your own message | cli-core/cmd | yes | no | no |
| 2026-11-07 | b40d0563be91c47ab0ab5ea066d5cd566fb9356c | docs(book): Tutorial 6, services and actions | cli-core/cmd | yes | no | no |
| 2026-11-07 | 1cf4d95b39f39c8bec3a26339e0d80e1e84b0775 | docs(book): Tutorial 7, parameters and launch files | cli-core/cmd | yes | no | no |
| 2026-11-07 | 02d27db2c95efb2749b719ba93a255efac672224 | docs(book): Tutorial 8, tell the build what your system creates | cli-core/cmd | yes | no | no |
| 2026-11-07 | 0b987ba4fc4060b6a83b076d2236105a81863bd2 | docs(book): Tutorial 9, same project, another target | cli-core/cmd | yes | no | no |
| 2026-11-07 | 47fdc6476f82401aa4fefed38ad2047b3ecf899d | docs(book): Tutorial 10, talk to ROS 2 | cli-core/cmd | yes | no | no |
| 2026-11-07 | 6166dc22f57b83e9ac0f3deed5c605ba40566e56 | feat(probe): Tutorial tracks for the C and C++ tabs | cli-core/cmd | yes | no | no |
| 2026-11-07 | e88e63d2988578af7d293ab027ed08cb0a963052 | docs(book): Platforms, one page per platform, grouped by status | cli-core/cmd | yes | no | no |
| 2026-11-07 | c4f9dd81931eacb0b6724021a3de3cbdd72d93c3 | feat(probe): tracks for the platform pages; the west app page in tabs | cli-core/cmd | yes | no | no |
| 2026-11-07 | cf05eb200aa5f0272bd1869803a8492314076f8e | feat(probe): bench tracks for the starters' flash steps | cli-core/cmd | yes | no | no |
| 2026-11-07 | b791f634f21621196d1691e03160660e32828c73 | docs(book): follow main under the starters - awaits and sched tasks | cli-core/cmd | yes | no | no |
| 2026-11-07 | 08cf39f4b7b5b3535e48f40a2f290212e7211b8d | fix(registry): the C starter tracks keep their starter chapters; bug 1 is fixed | cli-core/cmd | yes | no | no |
| 2026-11-07 | c01d3de439c3d17bbc27ef1646b68a788d045bde | docs(book): the Pico W leaves the user book, following main's issue 2283 | cli-core/cmd | yes | no | no |
| 2026-11-07 | d45f5cffa4fcc09bc4644d2146ffe172a3095714 | docs(book): carry phase-523's book stops onto the reorganized pages | cli-core/cmd | yes | no | no |
| 2026-11-07 | 296126d040dc079631e857f0673ae62bb36c206c | fix(cli): the starters test drops its runnerless-twin skip | cli-core/cmd | yes | file-only | no |
| 2026-11-07 | b00ce754b2b82b337aef250f9672bd734870f194 | fix(cli): the starters test stops naming the Pico W starter | cli-core/cmd | yes | file-only | no |
| 2026-11-07 | 67df5e5f65da927f5ac42a8b0e0e5222ce3d54a6 | test(cli): the job-overlap test waits for the overlap instead of sleeping | cli-core/cmd | yes | yes | no |
| 2026-11-07 | 3942de807b38be1d445183b9c3aeaef4243efcd4 | refactor(cli): retire nros plan's synthesised one-node model (phase-531 W7 step 2) | cli-core/cmd, cli-core/orchestration, packages/cli/nros-cli-core | yes | yes | no |
| 2026-11-07 | a84a06fa162937aa4209b8dd9f227e8007f2db7c | feat(phase-545 W2): link a backend the board crate does not name | cli-core/builder, cli-core/orchestration, packages/core/nros-orchestration-ir | yes | yes | no |
| 2026-11-07 | 67a96620066247ce6797646c1db5518638935e48 | fix(issue 2341): the FreeRTOS POSIX board states its port for cargo | cli-core/cmd | yes | file-only | no |
| 2026-11-07 | b51f59580d2fb7c8b56a349f38c391d307620a21 | feat(phase-535): threadx-linux C++ Cyclone service and action as images | cli-core/cmd | yes | no | no |
| 2026-11-07 | 860f82c7ccb6cb8dace69401790bab4a23c7a47d | fix(issue 2343): a build retires the pre-2287 cmake root of its configuration | cli-core/builder, cli-core/cmd, packages/cli/nros-cli-core | yes | yes | no |
| 2026-11-07 | a454ac3e810fcbff9c7be7c3035704a80bb37f73 | fix(cli): the legacy-root messages name no issue id | cli-core/cmd | yes | yes | no |
| 2026-11-07 | c95e050a5c8cbd61636139fbd2591825a19ae61c | fix(issue 2330): add the ROS 2 apt source in Install, at a pinned version | cli-core/cmd | yes | no | no |
| 2026-11-07 | 7f2229385dccfd12ad1a1c95d8d8eac4c6371325 | docs(book): FreeRTOS POSIX starts on Cyclone DDS until zenoh builds there | cli-core/cmd | yes | no | no |
| 2026-11-07 | 0fa749b6ed5d58019239341cacb1147ab5e1b98a | fix(issue 2323): carry ROS 2 and the base packages in the offline .deb recipe | cli-core/cmd | yes | no | no |
| 2026-11-07 | 396579a78aaf2ec8ab3e2aedb3c4bd8d034a8ee2 | docs(book): the FreeRTOS POSIX starter shows no zenoh step that fails today | cli-core/cmd | yes | no | no |
| 2026-11-07 | 87655cec1079dfdfbba921794c761db4eb5e33ab | feat(RFC-0121 D9): '[image.<id>] node_features' turns on a Rust node's cargo features | cli-core/builder, cli-core/cmd, cli-core/orchestration | yes | yes | no |
| 2026-11-07 | 4ed1f2b647b528c35b1191a39e7ebb779ca507e0 | fix(issue 0476): every test stub goes through write_executable_stub; gate it | cli-core/cmd, packages/cli/nros-cli | yes | file-only | no |
| 2026-11-07 | 0b8f62cf5363547f4187c753e4600684c1550fc9 | fix(issue 2320): a workspace syncs its messages for its bringups' edition | cli-core/cmd | yes | yes | no |
| 2026-11-07 | a0f1e7a84d3a532dd8a59f52fb07c0b51d7f05ad | feat(phase-523 W3): release provenance, policy and memory evidence (issues 2321, 2325, 2326, 2328, 2329) | cli-core/cmd, cli-core/orchestration | yes | yes | no |
| 2026-11-07 | bf147f31b7620b1193c2569d9ce10d408901c5f3 | probe: drop the message-package awaits from Tutorial 5-10 | cli-core/cmd | yes | no | no |
| 2026-11-07 | 0cdd9ba944be4f78dbe9002581e22b04de3d680d | docs(issue 2350): nros run --dry-run refuses the stale model; Tutorial 9-10 await it | cli-core/cmd | yes | no | no |
| 2026-11-07 | fd108e18b07ce4ea27614622ce0a11a3b015760d | feat(phase-535 W5): threadx-riscv64 example pairs as workspace images | cli-core/orchestration | yes | yes | no |
| 2026-11-07 | 7497e3a0d39d6c7aaff5020103e9e260696c855c | fix(#2314): a west-built Rust entry is told its workspace on the configure line | cli-core/builder, cli-core/cmd, packages/cli/nros-cli-core | yes | yes | no |
| 2026-11-07 | fee792d5fdbed4beb493cf99af4cc99ef811b4a2 | feat(phase-546, issue 2342): zenoh on freertos-posix through a host-socket FreeRTOS arm | cli-core/cmd, packages/tooling/nros-platform-config | yes | yes | no |
| 2026-11-07 | 4a1512235ffce0056b48cc99f2c8cd2d289e0eaf | chore(phase-546): regenerate the board-support views on current main | cli-core/cmd | yes | no | no |
| 2026-11-07 | 538fa87f88dbb7abf622c47818985dfe714a9e7b | fix(phase-548 W3): the NuttX cross compiler is the store pin, with a C++ GCC floor | packages/boards/nros-board-common | yes | yes | no |
| 2026-11-07 | 2982528711ed15fa4cd766916a00333cd31e47dd | fix(phase-548 W3): the module doc's two links name their path | packages/boards/nros-board-common | yes | file-only | no |
| 2026-11-07 | 3bf948a42211e8806c6d059f6036602ea2744fa4 | feat(phase-548 W1): Rust on the FreeRTOS POSIX board (cyclonedds) | cli-core/builder, cli-core/cmd, cli-core/codegen +2 | yes | yes | no |
| 2026-11-07 | 9967da1b89b29b22fd36c56279a7b5a8a6d4f7a5 | fix(phase-548 W2): a generated Zephyr C++ application states C++17 | cli-core/builder, cli-core/codegen | yes | yes | no |
| 2026-11-07 | 45aa9075fb79b24e6d520242d83ff8e71e65b316 | feat(phase-548 W6): 'nros build' reconfigures a build dir whose cross compiler changed | cli-core/cmd | yes | yes | no |
| 2026-11-07 | 25db3ec014e2fcb999b1cb12653863da89b5c278 | fix(issue 2345): one cmake spelling of a platform kind; bare metal is 'baremetal' | cli-core/builder, cli-core/orchestration | yes | yes | no |
| 2026-11-07 | ee8f227ddf42de91b4644b25290c0ba099f1f267 | fix(phase-548 W1): a host-stack board dials its router on loopback | packages/boards/nros-board-common | yes | yes | no |
| 2026-11-07 | a5ab8d632afff1cf1f2ba1c87ca297c351fdb173 | fix(issue 2348): a Rust declaration states its buffered row, so a Cyclone listener is not sized at its type's bound | cli-core/sizing_descriptor | yes | yes | no |
| 2026-11-07 | 5bd59fe4360d959b14e92e5e217f4c88c4843a4c | fix(cli): nros version prints the release version (issue 2334) | cli-core/cmd | yes | yes | no |
| 2026-11-07 | 92b39f2e9d20863c3b5ede8a5340b2dae6d1985b | fix(cli): name NROS_OFFLINE=1 on a DNS failure (issue 2324) | cli-core/orchestration | yes | yes | no |
| 2026-11-07 | 2999fedc1bd0e50d45471e2f63b7648aa793e9b0 | fix(cli): setup outside a project locks in the store (issue 2333) | cli-core/cmd, cli-core/orchestration | yes | yes | no |
| 2026-11-07 | 313b2c2d096b7fd80187d29300a06aaa1bb4f516 | fix(cli): a clean build keeps its detail behind -v (issue 2332) | cli-core/build_notes, cli-core/cmd, cli-core/leaf_entity_env +6 | yes | yes | no |
| 2026-11-07 | 5e04e7628263c3337e4ae597930a68cd9be840bd | test(phase-548 W7): the Nucleo's runtime needs name thumbv7em-none-eabi | cli-core/builder, cli-core/cmd | yes | file-only | no |
| 2026-11-07 | 2edb114c99397aafad7333c4abba9ed80517d327 | fix(phase-531 W6): a generated Rust west application builds a Cyclone image | cli-core/builder, cli-core/cmd, cli-core/leaf_payload_classes | yes | yes | no |
| 2026-11-07 | d8635d8abc48217d4b9b061a826a0cba2cad214f | fix(issue 2350): a dry run reads a model its configure would re-resolve | cli-core/cmd, cli-core/model_gate, packages/cli/nros-cli | yes | yes | no |
| 2026-11-07 | 5c70b31497921b914a28598698e8624e92971e65 | fix(phase-548 W5): setup outside a checkout reads its own SDK root's index | cli-core/cmd | yes | yes | no |
| 2026-11-07 | 1b42454850fd5fb6c2c34e0d048cf25075803b61 | feat(run): an emulator image's router default is derived from its board, by one rule | cli-core/cmd, packages/boards/nros-board-common | yes | yes | no |
| 2026-11-08 | ded98621598f61b9dd638826f0f754c72e96492d | fix(phase-531 W6): migrate-bringup marks the workspace and places a west prj.conf | cli-core/cmd | yes | yes | no |
| 2026-11-09 | 7e66f916d989bf14a60b77a38aef41f9669ad5ff | fix(issue 2344): 'nros run''s router launcher uses the same sourced test | cli-core/cmd | yes | yes | no |
| 2026-11-09 | 030c6a49a32cb908e863e31704b7d72e1e02a7e7 | fix(phase-548 W10): 'nros run --expect' lets the matching line finish | cli-core/target_session | yes | yes | no |
| 2026-11-09 | bd146f436c3f4ad95188ab33ac7889228f4bb7b0 | fix(issue 2361): a stale probe sidecar stays a configure input | cli-core/configure_stamp, cli-core/contract_join, cli-core/orchestration | yes | yes | no |
| 2026-11-09 | e394b6a2cdaa7d4b4b8ce5126f7b0ac053ab5a54 | fix(phase-548 W9): rust-lld and llvm-ar come from the pinned toolchain, and setup provisions the pin | cli-core/cmd | yes | yes | no |
| 2026-11-09 | fcdcdd48a5134e2d5be0f2a2aee7fb317eff2891 | fix(issue 2315): 'nros run --router auto' reuses a zenoh router already on the locator | cli-core/cmd | yes | yes | no |
| 2026-11-09 | c62ca287924a9c587ff16a5801d29ab6d4b0fd07 | test(issue 2315): the router-port tests never claim a released port is free | cli-core/cmd | yes | yes | no |
| 2026-11-09 | 189ebae1ec727bec241de61445627fab111c97b2 | fix(issue 2358): nros setup board prints a west entry that fetches zephyr-lang-rust | cli-core/builder, cli-core/cmd | yes | yes | no |
| 2026-11-09 | bc85f1fd2189057e6891b43c03a1bfa2f2916c01 | test(issue 2358): the third-tree Zephyr fixture carries zephyr-lang-rust | packages/cli/nros-cli-core | yes | no | no |
| 2026-11-09 | c52bcccff4e7a169def5f909c815b0ebab762ab9 | fix(issue 2308): a Zephyr source tree without .west/ is not a west workspace | cli-core/cmd | yes | yes | no |
| 2026-11-09 | 221b759e0ca5e1a2090564331b70e81524e7f78a | fix(phase-544 W1, issue 2172): the harness reads each QEMU board's boot from [board.run.qemu] | cli-core/cmd, cli-core/orchestration, packages/core/nros-orchestration-ir | yes | yes | no |
| 2026-11-09 | bd07d415072abe675a3e34d22ac279c1548649d2 | feat(phase-530 W2): 'entities = "defaults"' parses, the census opt-out | cli-core/orchestration, packages/core/nros-orchestration-ir | yes | yes | no |
| 2026-11-09 | 5ef6611f9b15dd128a3d402a286e2511f32d9aa2 | feat(phase-530 W2): census by default, one pass, no 'nros build' spawn | cli-core/builder, cli-core/cmd, cli-core/leaf_census +3 | yes | yes | no |
| 2026-11-09 | 27e6ef77de0ac0427bd32ef2a99055a24ebedb64 | fix(phase-530 W2): 'nros build' names a Zephyr leaf's image to the hook | cli-core/cmd, packages/cli/nros-cli-core | yes | yes | no |
| 2026-11-09 | afbf6f2e4603599a544e9bfae03046bb99d933fe | fix(gates): W2's comment names and a test closure the language gate reads | cli-core/builder, cli-core/cmd | yes | file-only | no |
| 2026-11-09 | aa85aa0d6bd5cb71386f46b6221962acbe9428c9 | feat(phase-530 W2 R29): '[system] entities = "defaults"' | cli-core/cmd, cli-core/orchestration, packages/core/nros-orchestration-ir | yes | yes | no |
| 2026-11-09 | 6d5c1d82829cf619cbd91a01f08ea9a0cf11006d | fix(phase-530 W2 R29, M1/M5/M6): component-less leaves, the selected image | cli-core/cmd, cli-core/leaf_census, cli-core/leaf_entity_env +1 | yes | yes | no |
| 2026-11-09 | 9a5d275451a5fcaaa477eb26b59650ad6f60aac7 | fix(phase-530 W2 R29): a program is a call, and the nano-ros tree is not one | cli-core/cmd, cli-core/leaf_census | yes | yes | no |
| 2026-11-09 | d07d3cae3567b5c32b2876c7826a33b93cd3ef14 | fix(phase-530 W2): the host census build drops the cross configure's CC/CXX, after rebase onto main | cli-core/cmd | yes | yes | no |
| 2026-11-09 | b6e464a4f07ee54a589de264445af31ff70adfe5 | fix(phase-530 W2): the census toolchain check and 'take' speak main's APIs, after rebase onto main | cli-core/builder, cli-core/cmd | yes | yes | no |
| 2026-11-09 | 8973ac5a546cf01058d0d9021cadc0a0a527e1b4 | fix(issues 2353, 2301): 'nros run' on Zephyr finds its west tree and its router from the build | cli-core/cmd | yes | yes | no |
| 2026-11-09 | ffd6c3c4d390bdb505c2dee323b438f6220c5db4 | fix(issue 2307, phase-544 W3): a SIGKILLed nros run takes its image down | cli-core/target_session | yes | yes | no |
| 2026-11-09 | dc58a81af0f63998306ec395a31196dbcd986a58 | feat(contracts): rlm v0.3.13, the safety model's keys (play_launch phase 102 M4) | play_launch pin; cli-core/codegen, packages/cli/Cargo.lock, packages/cli/nros-cli-core +3 | yes | yes | no |
| 2026-11-09 | 78589fc1296f631d204b97d7601196c592109e0b | fix(#2339): the metadata probe takes a C++ component's shape from the verb that declared it | cli-core/orchestration | yes | yes | no |
| 2026-11-09 | abfe652daa87da43b5c5314a9f13d0dbea839024 | fix(#2347): 'nros new' teaches 'nros configure', and the old-spelling gate reads packages/ | packages/cli/cargo-nano-ros | yes | yes | no |
| 2026-11-09 | 27d1b75b2ee62d5d5acb21d871ca35432d7c306e | fix(#2370): copied-out projects build on the pinned toolchain on the cargo and west roads | cli-core/builder, cli-core/cmd | yes | yes | no |
| 2026-11-09 | f068c6b7516d073956c1bca0d64493c7d4cca607 | fix(#2370): the census host-toolchain check passes the toolchain argument main's caller lacked | cli-core/builder | yes | yes | no |
| 2026-11-09 | 5c08fd4a58d480417f81679e0cd3b7d7f7e16df2 | fix(issue 2365): zenoh task stacks no longer inherit the main stack; main stack per image | cli-core/cmd, packages/cli/cargo-nano-ros | yes | yes | no |
| 2026-11-09 | 23d8df8039218d656cf9cc9edde7d25b317ea6ed | feat(phase-530 W3): resolve the Rust west entry and the shared cmake configure | cli-core/builder, cli-core/cmd, cli-core/configure_stamp +1 | yes | yes | no |
| 2026-11-09 | 3b36f732c61bd4147d30e136f11d59b94fc0bfe8 | fix(phase-530 W3): the sizing decision file names no internal id | cli-core/cmd | yes | yes | no |
| 2026-11-09 | 0f314bd6b72069ad293230f36168231398e17d43 | fix(phase-530 W3): review round 1 (R27, R28 and four minors) | cli-core/cmd, cli-core/configure_stamp, cli-core/message_bound_knobs | yes | yes | no |
| 2026-11-09 | 7fd095682cbc4a142e54e805a0bca7faee881de5 | fix(phase-530 W3): review round 2 (R35, union coverage, SharedConfigure) | cli-core/cmd, cli-core/configure_stamp, cli-core/sizing_descriptor | yes | yes | no |
| 2026-11-09 | 5fdb3914050ed1658c2f44a578ac2599473d68ab | fix(#2354): a generated Zephyr image on Cyclone DDS configures and registers | cli-core/cmd | yes | yes | no |
| 2026-11-09 | b7592ecc1831d893635073ce56341ecbf3ca217a | feat(phase-535 W5): nuttx arm example pairs as workspace images | cli-core/cmd, packages/cli/nros-cli-core | yes | file-only | no |
| 2026-11-09 | 7ee41a2ceb600d751fdbd545c6e5d4e83cfdcb14 | test(phase-544 W2, issue 2273): the violation channel's QEMU leg | cli-core/cmd | yes | no | no |
| 2026-11-09 | d5e441dfa56a2c6780aa959bbc4774ef83fe42dc | fix(phase-544 W3, issue 2307): the verb waits for its runner's process chain | cli-core/cmd, cli-core/target_session, packages/runners/nros-extension | yes | yes | no |
| 2026-11-09 | 88648b92156a54b71b289db8a23bfca94c37273a | feat(phase-530 W4): configure locates an image's answer by identity | cli-core/builder, cli-core/cmd, cli-core/configure_stamp +2 | yes | yes | no |
| 2026-11-09 | 9518ff13d9b2e815cd6a097bbc1581ee86e702d4 | fix(phase-530 W4): locate's configured mode before its tests; fmt | cli-core/cmd | yes | yes | no |
| 2026-11-09 | 69f1f721a55f4eb457594d1a01fccb7bcbbbb043 | fix(phase-530 W4): a census's raw recorder document is not a census | cli-core/configure_stamp | yes | yes | no |
| 2026-11-09 | 37f9253792055c7f7a3c4b50d4f997723fb648f2 | fix(phase-530 W4): the fast line's gates over the hook and its test | cli-core/message_bound_knobs | yes | file-only | no |
| 2026-11-09 | b6a44a76db0a9ea0acd2c856b68b3eee87dc4856 | fix(phase-530 W4): seed only from a current stamp; walk up only for a generated app | cli-core/cmd, cli-core/configure_stamp | yes | yes | no |
| 2026-11-09 | c3bb21486d3726a34a1ec5aaf4615892d671fedc | fix(phase-530 W4): review minors; the leaf seed's edition is the host's | cli-core/cmd, cli-core/message_bound_knobs | yes | yes | no |
| 2026-11-09 | 63bdc14d09c9bdc2b5f27425ce231f9b51a2ad88 | fix(phase-530 W4): the Zephyr hook applies the image's ROS edition | cli-core/cmd, cli-core/message_bound_knobs | yes | file-only | no |
| 2026-11-09 | 5b82c93c9affa4b72aff0516aaacea5204b9c86f | fix(phase-530 W4): a stamp from an older configure is stale once | cli-core/cmd, cli-core/configure_stamp | yes | yes | no |
| 2026-11-09 | a1b01fd06c92b53aecdf16756822f968999864c0 | fix(issue 2322): an image is the same bytes from any project directory | cli-core/builder, cli-core/cmd | yes | yes | no |
| 2026-11-09 | d051f9ba37efa4459e4ae2f4f3cef3c8d2704d18 | fix(issue 2369): a release server's 5xx outage gets minutes, not 15 s | cli-core/orchestration | yes | yes | no |
| 2026-11-09 | db4d7b88961a3db1f686fec56cf8191a00e40eb8 | feat(phase-530 W5): the CMake hooks call 'nros configure' | cli-core/builder | yes | yes | no |
| 2026-11-09 | f540c912b10209fd36ef2a561cadca9d17dd668d | fix(phase-530 W5): the resolve composes a cmake image over its registrations | cli-core/builder, cli-core/cmd, cli-core/resolve | yes | yes | no |
| 2026-11-09 | 7e8d11a4a27955ee1dc02d7229b2a62f1e307423 | fix(phase-530 W5): the seed's package scope is the cmake root's SUBDIRS | cli-core/builder, cli-core/cmd, cli-core/resolve | yes | yes | no |
| 2026-11-09 | 1507bf70065159cb5590d72e6e2a65c79600a2db | feat(phase-530 W5): configure's digested files are host configure deps | cli-core/cmd, cli-core/configure_stamp | yes | yes | no |
| 2026-11-09 | d3767c1af719f83f34f542cbbf9a1de227cc2446 | fix(phase-530 W5): a stamp without its recorded inputs is stale once | cli-core/configure_stamp | yes | yes | no |
| 2026-11-09 | 94b72909e0fbf797a6d9087420838864b19e9064 | fix(issue 2378): one census taker per leaf at a time | cli-core/cmd | yes | yes | no |
| 2026-11-09 | 2ad765d53aa76f38955bb9433bd339ac27d9e2c8 | fix(issue 2374): a Zephyr build dir re-runs its config discovery on every configure | cli-core/builder | yes | file-only | no |
| 2026-11-09 | 4f4403f94ee88ddc2e37a8e5aefb5ac02ef95038 | fix(phase-545 W3): nros build finds a workspace RMW provider, and the image selects it | cli-core/cmd, cli-core/orchestration | yes | yes | no |
| 2026-11-09 | bde0326f1ca594cd594ec2124795a106aa95ed62 | test(phase-545 W3): an out-of-tree RMW backend builds and runs through nros build | packages/cli/nros-cli-core | yes | no | no |
| 2026-11-09 | 4785835b2a8e9d6d47823e281e763229fbd6f95d | test(phase-545 W3): hide the step-1 scratch copy from checkout-wide provider scans | packages/cli/nros-cli-core | yes | no | no |
| 2026-11-09 | 5648d371ccfc4eb98b7cb0069f74eff1c12fb340 | feat(issue 2379): the Zephyr QEMU boards state [board.run.qemu], held to Zephyr's run line | cli-core/cmd, packages/core/nros-orchestration-ir, packages/tooling/nros-qemu-ladder | yes | yes | no |
| 2026-11-09 | ff9a7c8f7a815e61f5ae08e73937a69d975f92b0 | fix(issue 2299): a host tool's cargo runs outside the workspace config | cli-core/builder, cli-core/cmd | yes | yes | no |
| 2026-11-09 | b19dfa8b6567c15ce29acc5c9dfd0ed4e0ea1a79 | test(issue 2299): a package toolchain that disagrees with the pin wins | cli-core/builder | yes | yes | no |
| 2026-11-09 | 35992c9ffc20b97af1e4abca472346325955bf58 | revert: issue 2322's '_ws' link breaks in-tree workspace builds | cli-core/builder, cli-core/cmd | yes | yes | no |
| 2026-11-09 | 988c5452acd51ce4d0cdc4a3380baca2728b323c | fix(issue 2381): nros run reads the RMW's declared host peer, not its name | cli-core/cmd, packages/cli/cargo-nano-ros, packages/runners/nros-extension | yes | yes | no |
| 2026-11-09 | 449c9486f63bda2174162d508042c67f12962984 | chore(issue 2347): the tree spells every nros verb the current way, baseline 340 files -> 0 | cli-core/abi_guard, cli-core/builder, cli-core/cmd +18 | yes | yes | yes |
| 2026-11-09 | 36c547fd310a2406bf78f97c2bf075f162b80dec | fix(issue 2386): a cross image's census works on a never-built workspace | cli-core/cmd | yes | yes | no |
| 2026-11-09 | a177aa3478eeee704caa53d570d3c9b6dd606db2 | docs(phase-545 W4): custom-rmw is an out-of-tree package, replayed by a probe track | cli-core/cmd | yes | no | no |
| 2026-11-09 | ae3dd5585e511d3bf221cb70dd5137bf2de312eb | perf(issue 2202): Zephyr kernel heap sized to what Zephyr itself uses | packages/cli/cargo-nano-ros | yes | no | no |
| 2026-11-09 | c5398f9a6a7dfbc93ed5484bbe21d29544176f3d | feat(phase-530 W6): a census digest, and a stamp that records what it said | cli-core/cmd, cli-core/configure_stamp | yes | yes | no |
| 2026-11-09 | 5333308129d233c7f99fb88218ef97b0893e6ad8 | fix(phase-530 W6): the fast line's gates over the census step | cli-core/cmd | yes | file-only | no |
| 2026-11-09 | 8c5e46505538a751355661c3f1a084355ff4406b | fix(phase-530 W6): take --build-step / --fail-if-changed; digest the flag | cli-core/cmd | yes | yes | no |
| 2026-11-09 | 76bd5762217027df341c944f8c9c39c535b44064 | feat(phase-530 W6): a workspace census re-taken in a build, no re-plan | cli-core/cmd | yes | yes | no |
| 2026-11-09 | cfa0eac159876e7a4ef87c5e19b35b0fa2d78b3c | fix(#2238): an incremental metadata probe keeps every member's row | cli-core/orchestration | yes | yes | no |
| 2026-11-09 | 209e7a9ad4e1d62d1c2251163ef054b964724f13 | fix(phase-530 W6): a stamp without its recorded censuses is stale once | cli-core/configure_stamp | yes | yes | no |
| 2026-11-09 | f5b897de6b626cd6272d1bd40194f84a0c7aba01 | fix(phase-530 W6): the issue-2378 lock test passes build_step | cli-core/cmd | yes | file-only | no |
| 2026-11-09 | 5a2ba923df86a0d268b493b0fd5fd35f379c95f5 | docs(starters): Rust, C and C++ tabs on every starter, one probe track each | cli-core/cmd | yes | no | no |
| 2026-11-09 | 78a3a7a82b9ded9cb02d6051bb64eabaf8b7697d | probe: the Tutorial's C and C++ tracks await phase-531 W6 batch 2 | cli-core/cmd | yes | no | no |
| 2026-11-09 | c7cb3dcd1e5cf401a3e025c08cf53ccd2e189bbc | docs(starters): expect the whole publish line; phase-548 W9 and W10 | cli-core/cmd | yes | no | no |
| 2026-11-09 | 3796a1c07b665f2de0a3f3597dbe18c7f1d11087 | docs(freertos-posix): zenoh on the board, probed in three tabs | cli-core/cmd | yes | no | no |
| 2026-11-09 | 7b5564155d005e91b138f66d1386adfe5703a702 | probe: recipes for the W8 tracks; chained platform tracks name their language | cli-core/cmd | yes | no | no |
| 2026-11-09 | 89f19ceb45065119ce7ee02b54e1c8bc62106613 | probe: Rust on FreeRTOS POSIX over Cyclone DDS replays green; the zenoh half awaits W1 | cli-core/cmd | yes | no | no |
| 2026-11-09 | 6e6a4c7ff527c2f4a94e1e8e4a6ed6a2c36d416f | docs(starters): bare metal stays Rust only; C and C++ readers go to FreeRTOS | cli-core/cmd | yes | no | no |
| 2026-11-09 | ec5bcab40f739595ef2420664b35e8562eac849a | docs(phase-548 W8): Rust over zenoh on FreeRTOS POSIX is green; drop its awaits | cli-core/cmd | yes | no | no |
| 2026-11-09 | feaf9af5a9bd9789cdc0ed0b0cb9fe093d2a46b1 | docs(phase-548 W8): drop awaits on the tracks the replay turned green | cli-core/cmd | yes | no | no |
| 2026-11-09 | 9229f5bab37bdc44c7a21f2218a800b8af18f66e | chore(deps): rlm v0.3.14 and play_launch 8bbd64df, in lockstep | play_launch pin; packages/cli/Cargo.lock, packages/cli/nros-cli-core, packages/cli/nros-launch-resolve +1 | yes | yes | no |
| 2026-11-09 | 245d29a9b9b199ce39ad20612158ed0479512dd9 | fix(phase-531 W6): a generated Zephyr Rust entry registers a backend with no rlib | cli-core/orchestration | yes | yes | no |
| 2026-11-09 | bc5b0365dd1ca20ac52c20b196910b5d801587de | feat(phase-542 W3): user-facing text never tells a user to run a dev verb | cli-core/cmd, cli-core/entity_census, examples/templates/multi-node-workspace +1 | yes | yes | no |
| 2026-11-09 | 2492e5e07902afbb338d707db89c0ddac2528f2d | feat(phase-530 W7): sizing-descriptor --from-leaf --entity-cmake | cli-core/cmd, packages/cli/nros-cli-core | yes | yes | no |
| 2026-11-09 | b75e463714173823439e9b0bf0757722df59e61a | feat(phase-530 W7): delete the fixed point (RFC-0120 D5) | cli-core/entity_inventory, cli-core/resolve | yes | file-only | no |
| 2026-11-09 | 78310766dd2de0bf7aa7fc1fd9d55585ff78e15f | fix(phase-530 W7): review round 1 -- west no-op, one default helper, gates | cli-core/cmd | yes | yes | no |
| 2026-11-09 | a597ed9a13c420b6fd68a9d76d87e6551d93ee4c | fix(phase-530 W7): review round 2 -- configured means built, honest remedies | cli-core/cmd | yes | yes | no |
| 2026-11-10 | 5c9f2aa1d84dea1e6e285c0884ab28c65d6731ac | feat(phase-535 W6): linux serial XRCE runs the plain images | cli-core/cmd | yes | file-only | no |
| 2026-11-10 | 1552b03ab697c1ccc5d41e39eebc8732c7ece79c | probe(tutorial-10): the track replays green; drop its awaits | cli-core/cmd | yes | no | no |
| 2026-11-10 | aef9459db1c8d6b222ebc67bfea4eddd97c7a7b6 | fix(issue 2399): a mixed cmake image's seed registers its Rust component | cli-core/cmd, cli-core/resolve | yes | yes | no |
| 2026-11-10 | 61faf28af300d421a9d16444f09a3c3911024528 | fix(issue 2396): the census build step takes nothing for a model with no contract | cli-core/cmd | yes | yes | no |
| 2026-11-10 | ddcbd7f329d5be19d7bf9c6269962314aacf7889 | fix(issue 2404): the message-bound seed's interface closure sees the workspace | cli-core/cmd, cli-core/message_bound_knobs, packages/cli/cargo-nano-ros | yes | yes | no |
| 2026-11-10 | 6a30d2d4397c37610373ed19f298b3c0b010f7f4 | feat(phase-542 W5): the PX4 SITL uORB cell is Runtime, in its own lane | cli-core/cmd | yes | no | no |
| 2026-11-10 | d9d10d75b851af0ba973120e05d661f9f200042f | fix(issue 2405): a hand-written C/C++ west entry gets its message-bound seed | cli-core/cmd | yes | yes | no |
| 2026-11-10 | 636e32de560e59598f2aa34939b6b04dcb3928a0 | docs(phase-548 W8): Zephyr Rust starters gain missing west steps | cli-core/cmd | yes | no | no |
| 2026-11-10 | 4ff85e3569e25b2fd7d52daefb8a1bd6faf8cd6f | feat(issue 2372): the Zephyr RMW choice is the descriptor's module backend | cli-core/cmd, packages/cli/cargo-nano-ros | yes | yes | no |
| 2026-11-10 | 1e9f7cc053289be50b8d1de2f5bc24a46f09f531 | test(issue 2372): the out-of-tree RMW image builds and runs on Zephyr | packages/cli/nros-cli-core | yes | no | no |
| 2026-11-10 | ad12e4b010a0e2678472fba570d66711bcdc5696 | feat(phase-535 W6): bare-metal serial and XRCE as workspace images | cli-core/cmd | yes | file-only | no |
| 2026-11-10 | ceea507c71072e369c35120a12bd2abb4ef19ffd | fix(issue 2393): every backend dependency line shares one feature derivation | cli-core/builder, cli-core/cmd, cli-core/orchestration | yes | yes | no |
| 2026-11-10 | d562701f8e0e2483ec0caadaf7e7dc247d3f6a9a | fix(issue 2376): 'nros new' refuses a C or C++ node on a board with no C/C++ entry | cli-core/cmd | yes | yes | no |
| 2026-11-10 | e7a9a2fcc39ac68bc96e4ef23a19bba835ea3e5b | docs(issue 2376): the Tutorial's C and C++ tabs run on mps2-an385-freertos | cli-core/cmd | yes | no | no |
| 2026-11-10 | d459df2215237f7baa5bb611019e627e12b6722e | docs(issue 2269): Lab: QoS is checked twice | cli-core/cmd | yes | no | no |
| 2026-11-10 | 9dea5ee8d4b901fbe730d9eca962c8d43d0cbafc | fix(issue 2376): 'nros new --to' adds the node's contract row | cli-core/cmd | yes | yes | no |
| 2026-11-10 | ef4e8ff5f1addd49a16cc419f3f0996217d14ffa | fix(#2407): every road asks cargo for the staticlib only, so the profile's LTO applies | packages/tooling/nros-cargo-profile | yes | yes | no |
| 2026-11-10 | baa3537d294303b14be2b4d9607323af7258ce3a | fix(phase-535 W6): the workspace road resolves board facts per image | cli-core/cmd | yes | yes | no |
| 2026-11-10 | 8c6b5820c04c2436c19f5b11fc7af8a5ba93dcb1 | feat(phase-535 W6): a generated RTIC entry depends on rtic and its device crate | cli-core/builder, cli-core/cmd | yes | yes | no |
| 2026-11-10 | 212ad41944d6632d88b32c5fa7a6995a3c73dbc4 | feat(phase-535 W6): bare-metal RTIC leaves as workspace images | cli-core/cmd, packages/cli/nros-cli-core | yes | file-only | no |
| 2026-11-10 | 457daf5fbc866ce6248a5da923a982d5dd4f98fa | fix(issue 2376): 'nros new --to' writes every role's contract row | cli-core/cmd | yes | yes | no |
| 2026-11-10 | 6d54087b941cd5759322e3877fdea0e508d4d4c1 | feat(issue 2394): user-tier homes for the census, source metadata and the bringup move | cli-core/cmd, cli-core/entity_census, packages/cli/cargo-nano-ros +1 | yes | yes | no |
| 2026-11-10 | 97d9ca5cb5949ab04ce322b0da479064a80b59c1 | fix(issue 2394): the stale-census line marks its image as a placeholder | cli-core/cmd | yes | yes | no |
| 2026-11-10 | c42f17628c9df4c47ea9198d4caeed7b8d700227 | fix(issue 2241): pick the jobserver form from every make the build runs, cached ones included | cli-core/builder, cli-core/cmd | yes | yes | no |
| 2026-11-10 | 77708d221ea6c4e614c59d4a3178b12f057db8e9 | fix(issue 2418): a leaf whose program registers nothing states entities = [] | cli-core/cmd | yes | yes | no |
| 2026-11-10 | eb27e10cd991ce29ce23506a516bac8e5fd15aa7 | feat(phase-531 W6, issue 2409): refuse a workspace image of another ROS edition; the linux Rust talker is a workspace | cli-core/cmd, packages/cli/nros-cli-core | yes | yes | no |
| 2026-11-10 | 4683a3747f19d7eaa417f852ca43cf92b8465fd8 | fix(issue 1371): a node with no callback groups is a verdict in the plan | cli-core/cmd, cli-core/orchestration, packages/cli/nros-cli-core | yes | yes | no |
| 2026-11-10 | bec3764d1cc7c4bc20a4e873b7a206d388a18f2a | refactor(phase-531 W7): migrate the entry-poc test bin into a one-package workspace | cli-core/builder, cli-core/cmd | yes | yes | no |
| 2026-11-10 | 5469f8118a7f8ae7884678797bb109c373e2065d | test(cli): the selection-package leaf floor drops to 73 with the entry-poc bin | cli-core/cmd | yes | file-only | no |
| 2026-11-10 | 3c66f302f770a0e418344a4dc18205cbf9d1a58b | feat(phase-535 W6): linux TLS and peer-mode pairs as workspace images | cli-core/cmd | yes | no | no |
| 2026-11-10 | fa349229c0d37d0a883aacc713c1d9d073578037 | fix(phase-535 W6): keep link-tls on the leaves; peer mode alone moves | cli-core/cmd | yes | no | no |
| 2026-11-10 | bad5c7199b39be7f103ec7d300280a9b551e993c | fix(cli): a bringup's component row declares its workspace node package to the metadata probe | cli-core/orchestration | yes | yes | no |
| 2026-11-10 | 988d863188f72cfab3acbea9808b9042e3c7a10a | fix(cli): report a bringup component row no declaration covers, and gate the tree on it | cli-core/orchestration | yes | yes | no |
| 2026-11-10 | 6142e918aa68882e020c2459b22f251fe9c8d309 | fix(cli): the undeclared-component report says what to do, without an issue id | cli-core/orchestration | yes | yes | no |
| 2026-11-10 | 03861ef55fa3739cd61bfdc645cd1b1376a72c08 | feat(RFC-0071 D19): one owned entry builds for several images (issue 2406) | cli-core/cmd, cli-core/orchestration, packages/core/nros-orchestration-ir | yes | yes | no |
| 2026-11-10 | e6cde2edc3d142dfba415033905e570f7d13b978 | fix(RFC-0071 D19): an entry's optional backend is re-declared only for its own image; tests follow the cargo road | cli-core/cmd, cli-core/orchestration | yes | yes | no |
| 2026-11-10 | d6be087f33cd023a2f2a32c62d17fd6ddbf3026f | fix(issue 2304): the cmake road generates the runtime's own interface types | packages/core/nros-orchestration-ir | yes | yes | no |
| 2026-11-10 | f01f6983c7118851d8259d1af3631baa5c37a11f | test(issue 2304): the C parameters example on Cyclone has a verdict | cli-core/cmd | yes | no | no |
| 2026-11-10 | ab1d961d43b9de8ad1b67aface25cd886569d3af | feat(run): '--expect' repeats, and every pattern must match | cli-core/cmd, cli-core/target_session | yes | yes | no |
| 2026-11-10 | 827341508839dbf1d8cf87126e5750b3cabfccbe | fix(phase-550 W2, W12): the NuttX make road names its kernel tree; dead and stale pieces go | cli-core/orchestration | yes | file-only | no |
| 2026-11-10 | 110b1b7cd9c2f5333eb9eaaa4290ae9952ee12a0 | feat(phase-535 W6): threadx-riscv64 C/C++ pubsub as workspace images | cli-core/cmd | yes | yes | no |
| 2026-11-10 | e2cd25651b8bf451e60dd7015259e49ce50bb3b1 | fix(cli): migrate-bringup keeps the service families a leaf manifest turned on, and drops a path-less default bin | cli-core/cmd | yes | yes | no |
| 2026-11-10 | 6642a755043887b21005bfc08d731f9ce8fbba9c | refactor(phase-531 W7): migrate the NuttX and rv-virt-threadx param-store bins into one-package workspaces | cli-core/cmd | yes | file-only | no |
| 2026-11-10 | 5b12ac1b53952c1a967695cae4d78203edbdacd0 | fix(cli): a bringup must declare the service families its node packages compile | cli-core/cmd, cli-core/orchestration | yes | yes | no |
| 2026-11-10 | 4d952331dd8f47b6268f70862366b27e269bd2a8 | fix(phase-531 W6): a migrated leaf's image-settings include is dropped | cli-core/cmd | yes | yes | no |
| 2026-11-10 | 0d5d9ee82f2b10c1a791c787af4ad2fe2ae16107 | fix(issue 2431): the census build step applies '[census] on_missing' | cli-core/cmd | yes | yes | no |
| 2026-11-10 | 9fa4c9106bc17533cdfc39c7df93cbc736980f40 | fix(cli): a component class is a Rust path; migrate-bringup writes the crate ident, not a dashed package name | cli-core/cmd, packages/core/nros-orchestration-ir | yes | yes | no |
| 2026-11-10 | f7a64d4d25d6d53655a94bf816cd207137c25480 | test(cli): the system.toml dispatch fixture names its class by the crate identifier | cli-core/cmd | yes | file-only | no |
| 2026-11-10 | 3e8559e4b4d1b75e780b05fbf1d7e438ec2ae0d9 | cli: build a multi-image owned entry on the CMake road (RFC-0071 D19) | cli-core/cmd | yes | yes | no |
| 2026-11-11 | 313a9dc7e1e788d487d6a363a56ebf0a7909513c | refactor(phase-535 W6): linux Rust listener, service and action as one-node workspaces | cli-core/cmd, packages/cli/nros-cli, packages/cli/nros-cli-core | yes | yes | no |
| 2026-11-11 | c336e06a95c4170e8bf09e82c97242702cacc35c | docs(issue 2269): Lab: two sched tasks keep a promise | cli-core/cmd | yes | no | no |
| 2026-11-11 | 1a5e2d6af307e09e7a03d14bb73fdea663fb42ef | fix(issue 2318): 'just generate-bindings' runs C1 alone via 'nros dev bindings' | cli-core/cmd, packages/cli/nros-cli-core | yes | yes | no |
| 2026-11-11 | e11f0460677c3d9b06b5f4add5947436575392bc | refactor(phase-535 W6): linux Rust demos as owned-entry one-package workspaces | cli-core/cmd | yes | file-only | no |
| 2026-11-11 | 504e48eab66f89f2435d35a12c7ed6b7bce0c819 | fix(issue 2435): re-probe a fresh sidecar with no probe build; cover 2405 | cli-core/orchestration | yes | yes | no |
| 2026-11-11 | adf7fab44b89258677fd798cba93a755090771a2 | fix(issue 2436): nros build states a hand-written west entry as its image | cli-core/cmd | yes | yes | no |
| 2026-11-11 | f3ef39d2d16785735c82f881232d2d32f8f9bcdd | cli: the selection-package reach floor follows the three migrated Rust talkers (64 -> 61) | cli-core/cmd | yes | file-only | no |
| 2026-11-11 | 093144c8cee2aa9af2f344ce85b480b0373bf99d | cli tests: the node-declaring example floor follows the three migrated Rust talkers (53 -> 50) | packages/cli/nros-cli-core | yes | no | no |

</details>
