# AGENTS (history-compat)

Subtree rules for the history compatibility tests: PUBLISHED
`oneharness-core` releases reading the history this tree writes — 0.19.0
(oneharness v0.17.0's history reader, `tests/v0_17_reader.rs`) and 0.34.0 (the
reader onepipeline and onepipeline-ui link, reading a recorded session,
`tests/v0_34_reader.rs`).

- **Each anchor is fixed by design.** A registry dependency is a
  compatibility anchor and never follows the workspace member; it lives in this
  `publish = false` crate because the binary crate carrying it made `cargo
  package` refuse to verify the tarball.
- **It spawns this tree's binaries**, which its `test` target builds beside it
  (`scripts/cargo-test.sh --with oneharness --with oneharness-mock-harness`).
