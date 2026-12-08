//! Library runs stay active while the real CLI decrypts their growing history.
#![cfg(unix)]

#[path = "../../oneharness-core/tests/domain_run.rs"]
mod domain_run;

#[test]
fn history_cli_reads_a_running_session_in_a_shared_live_area() {
    let profile = std::env::current_exe().unwrap();
    let profile = profile.parent().unwrap().parent().unwrap();
    domain_run::running_history_cli_journey(
        &profile.join("oneharness"),
        &profile.join("oneharness-mock-harness"),
        std::thread::current().name().unwrap(),
    );
}
