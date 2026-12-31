# AGENTS (change-capture-workload)

Subtree rules for the workload that measures what recording a turn's file
changes costs, held by `budgets.yaml` (this project's `budgets` target).

- **One executable plays every part**: the measuring command, `oneharness`
  itself (first argument `run`) and the scripted harness
  (`CHANGE_CAPTURE_WORKLOAD_HARNESS`), so a figure is of the tree it was built
  from and no other binary has to be built first.
- **The turn's size is the budgets' own**: 50 calls, 20 changing files, 100,000
  files, 1 GB. `--files` and `--pairs` exist for `tests/measures.rs` alone; a
  figure taken with either says nothing about a budget.
- **A run that did not record every change is an error, not a figure**, so a
  capture that does less can never read as one that got cheaper.
