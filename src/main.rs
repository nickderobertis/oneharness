//! Thin entry point: parse args (clap handles --help/--version/usage errors),
//! dispatch, and exit with the returned code. No behavior lives here.

use oneharness::{dispatch_invocation, Invocation};

fn main() {
    // A process the shared Codex app-server pool started as a pool entry's
    // sweeper runs as one and exits; any other run records that this binary
    // can host one.
    oneharness_core::io::app_server::serve_sweeper_if_requested();
    if std::env::var_os(oneharness_core::domain::app_server::MOCK_HARNESS_VAR).is_some() {
        oneharness::mock_harness::run();
    }
    let invocation = Invocation::parse_or_exit();
    std::process::exit(dispatch_invocation(invocation));
}
