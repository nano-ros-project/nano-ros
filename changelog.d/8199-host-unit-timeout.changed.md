`just test-ignored` now builds only the `packages/cli` test targets that hold an `#[ignore]`d test, read from the source, instead of every test binary in that workspace.
