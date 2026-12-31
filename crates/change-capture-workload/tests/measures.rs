//! The measuring commands themselves, over a repository small enough for the
//! gate: what they report, and that they refuse to report what they did not
//! measure. The figures at the stated size are `budgets.yaml`'s to hold.

use std::process::{Command, Output};

fn workload(args: &[&str], result: Option<&std::path::Path>) -> Output {
    command(args, result).output().unwrap()
}

fn command(args: &[&str], result: Option<&std::path::Path>) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_change-capture-workload"));
    command.args(args).env_remove("ONEBUDGETSPEC_RESULT");
    if let Some(result) = result {
        command.env("ONEBUDGETSPEC_RESULT", result);
    }
    command
}

#[cfg(not(target_os = "linux"))]
#[test]
fn a_host_it_cannot_measure_on_is_refused() {
    let output = workload(&["turn-seconds"], None);
    assert!(!output.status.success());
    let said = String::from_utf8_lossy(&output.stderr);
    assert!(said.contains("on Linux alone"), "{said}");
}

#[cfg(target_os = "linux")]
#[test]
fn a_run_no_budget_check_asked_for_is_refused() {
    for (args, why) in [
        (&["turn-seconds"][..], "ONEBUDGETSPEC_RESULT is unset"),
        (&["turn-hours"], "is not `turn-seconds` or `turn-storage`"),
        (&["turn-storage", "--file"], "the options are"),
        (&["turn-seconds", "--pairs", "0"], "Zero"),
        (&["turn-storage", "--files", "0"], "Zero"),
    ] {
        let output = workload(args, None);
        assert!(!output.status.success(), "{args:?}");
        let said = String::from_utf8_lossy(&output.stderr);
        assert!(said.contains(why), "{args:?}: {said}");
    }
}

/// The measured turn is a shell's work, read through `/proc`.
#[cfg(target_os = "linux")]
mod measured {
    use oneharness_core::io::scratch::ScratchDir;
    use serde_json::Value;

    use super::{command, workload};

    fn reported(tag: &str, args: &[&str]) -> (f64, String) {
        let scratch = ScratchDir::new(tag).unwrap();
        let result = scratch.join("result.json");
        let output = workload(args, Some(&result));
        assert!(output.status.success(), "{output:?}");
        let report: Value = serde_json::from_slice(&std::fs::read(result).unwrap()).unwrap();
        (
            report["value"].as_f64().unwrap(),
            report["detail"].as_str().unwrap().to_string(),
        )
    }

    #[test]
    fn turn_seconds_reports_what_capture_adds_to_a_run() {
        let args = ["turn-seconds", "--files", "300", "--pairs", "1"];
        let (added, detail) = reported("workload-seconds", &args);
        assert!((-5.0..5.0).contains(&added), "{added}: {detail}");
        // Fifty calls 0.1 s apart, so either median is of the whole turn.
        let seconds = detail.split("pairs: ").nth(1).unwrap();
        let with: f64 = seconds.split(' ').next().unwrap().parse().unwrap();
        assert!(with >= 5.0, "{detail}");
        assert!(!detail.contains("first snapshot 0.00 s"), "{detail}");
        assert!(
            !detail.contains(" 0.0 MB written") && !detail.contains("process 0 MB"),
            "{detail}"
        );
    }

    #[test]
    fn turn_storage_reports_what_capture_wrote_and_left() {
        let args = ["turn-storage", "--files", "300"];
        let (used, detail) = reported("workload-storage", &args);
        assert!(used > 0.0 && used < 15.0, "{used}: {detail}");
        assert!(detail.contains("; 0 bytes left"), "{detail}");
        assert!(!detail.contains("; 0 events"), "{detail}");
    }

    #[test]
    fn a_run_that_did_not_record_every_change_gives_no_figure() {
        let scratch = ScratchDir::new("workload-incomplete").unwrap();
        // Git then takes each file it wrote itself for unchanged, so a snapshot
        // misses what the second run's turn changes again.
        let config = scratch.join("gitconfig");
        std::fs::write(&config, "[core]\n\tignoreStat = true\n").unwrap();
        let result = scratch.join("result.json");
        let output = command(&["turn-storage", "--files", "300"], Some(&result))
            .env("GIT_CONFIG_GLOBAL", &config)
            .output()
            .unwrap();
        let said = String::from_utf8_lossy(&output.stderr);
        assert!(!output.status.success(), "{output:?}");
        assert!(said.contains("added lines were recorded, not"), "{said}");
        assert!(!result.exists(), "a figure was reported all the same");
    }
}
