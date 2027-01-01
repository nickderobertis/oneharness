//! What recording a turn's file changes costs one whole `oneharness run`, for
//! this crate's `budgets.yaml`:
//!
//! - `turn-seconds`: the seconds it adds, over pairs of runs with it on and off.
//! - `turn-storage`: the megabytes of disk it uses.
//!
//! Both take one turn of 50 tool calls, 20 of which change one to five files
//! each, 0.1 s apart, in a git repository of 100,000 files and 1 GB. The turn is
//! scripted (`MOCK_TURN_STEPS`), so the calls and the files are real and no
//! model is asked. `--files N` and `--pairs N` measure less, for this crate's
//! own test.
//!
//! The run's memory is read through `/proc`, so the figures are Linux's alone
//! and the measuring is built only there.

#[cfg(target_os = "linux")]
mod measure;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    #[cfg(target_os = "linux")]
    return measure::main();
    #[cfg(not(target_os = "linux"))]
    Err("a turn is measured through `/proc`, on Linux alone; run this there".into())
}
