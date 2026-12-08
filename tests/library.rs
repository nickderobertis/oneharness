//! The library face of `run`: what an in-process caller gets that a subprocess
//! hop used to be needed for.
//!
//! These drive [`oneharness_core::io::run::run`] **in this process** — no
//! `oneharness` binary between the caller and the engine — through the same
//! `oneharness-mock-harness` fixture the CLI suite uses, so they stay hermetic
//! and deterministic. Four properties, one per journey: events arrive while the
//! run is still going, a sink that says stop cuts the turn off, cancelling
//! reaches the harness the run spawned rather than only the run itself, and a
//! caller can take the harness child into the process group / job object it
//! supervises (the grouping a subprocess hop used to provide) without losing the
//! teardown that hop also provided. The fifth — that the report comes back
//! without anything being printed to reach it — is `library_stdout.rs`, alone in
//! its own test binary.

use std::path::PathBuf;
use std::process::{Child, Command};
use std::sync::{mpsc, Mutex};
use std::time::{Duration, Instant};

use oneharness_core::domain::batch::BatchStrategy;
use oneharness_core::domain::events::ActionEvent;
use oneharness_core::domain::fallback::RunMode;
use oneharness_core::domain::report::Status;
use oneharness_core::io::cancel::CancelToken;
use oneharness_core::io::run::{
    run, run_supervised, EventSink, RunControls, RunOutcome, RunRequest, SinkStep,
};
use oneharness_core::io::runner::ProcessSupervisor;
use serde_json::Value;

#[path = "common/library_fixture.rs"]
mod fixture;
use fixture::{bin_override, request, tool_part_lines, ProfileScratch};

/// Collects each event the run publishes, forwarding it to the test thread the
/// moment it arrives.
struct ChannelSink(mpsc::Sender<ActionEvent>);

impl EventSink for ChannelSink {
    fn event(&mut self, _harness_id: &str, event: &ActionEvent) -> SinkStep {
        // A receiver that has gone away is the consumer short-circuiting, which
        // is the same stop signal a broken stdout pipe is for the CLI.
        match self.0.send(event.clone()) {
            Ok(()) => SinkStep::Continue,
            Err(_) => SinkStep::Stop,
        }
    }
}

#[test]
fn an_omitted_library_timeout_outlives_the_former_120_second_default() {
    let profiles = ProfileScratch::new();
    // This is intentionally wall-clock evidence at the public library boundary:
    // resolving `None` is not enough to prove a hidden runner default cannot
    // still kill the child. The mock crosses the old deadline, then exits cleanly.
    let request = RunRequest {
        timeout: None,
        ..request(
            &profiles,
            "claude-code",
            &[
                ("MOCK_SLEEP_MS", "121000"),
                (
                    "MOCK_STDOUT",
                    r#"{"result":"finished after the old deadline"}"#,
                ),
            ],
        )
    };
    let started = Instant::now();
    let outcome = run(&request, RunControls::default()).expect("the mock run is valid");
    assert!(started.elapsed() >= Duration::from_secs(120));
    assert_eq!(outcome.report.results[0].status, Status::Ok);
    assert_eq!(
        outcome.report.results[0].text.as_deref(),
        Some("finished after the old deadline")
    );
}

// capability: run
#[test]
fn an_unset_run_mode_is_a_fallback_chain_at_the_library_boundary() {
    let profiles = ProfileScratch::new();
    // The default is decided at ONE site, in the engine, so it is proven where
    // a library caller meets it: a request that names two harnesses and no
    // mode, over a fixture that sets none (`no_config` keeps every file and
    // `ONEHARNESS_RUN_MODE` out), runs them as a chain — the first alone when
    // it can run, the second when the first cannot — and `parallel` is the
    // opt-in that runs both.
    let mut chain = request(
        &profiles,
        "claude-code",
        &[("MOCK_STDOUT", r#"{"result":"first"}"#)],
    );
    chain.harness.push("opencode".to_string());
    chain.bin.push(bin_override("opencode"));
    assert_eq!(chain.run_mode, None, "the request leaves the mode unset");

    let outcome = run(&chain, RunControls::default()).expect("a valid hermetic run");
    let fallback = outcome
        .report
        .fallback
        .as_ref()
        .expect("an unset mode ran a fallback chain");
    assert_eq!(fallback.ran.as_deref(), Some("claude-code"));
    assert!(fallback.fell_through.is_empty(), "{fallback:?}");
    assert_eq!(outcome.report.results.len(), 1, "the head ran alone");
    assert_eq!(outcome.report.results[0].text.as_deref(), Some("first"));

    // The head cannot run at all: it is routed around, and the chain says so.
    let mut routed = chain.clone();
    routed.bin[0] = "claude-code=/nonexistent/oneharness-absent-harness".to_string();
    let outcome = run(&routed, RunControls::default()).expect("a valid hermetic run");
    let fallback = outcome.report.fallback.as_ref().expect("a chain ran");
    assert_eq!(fallback.ran.as_deref(), Some("opencode"));
    assert_eq!(fallback.fell_through.len(), 1, "{fallback:?}");
    assert_eq!(fallback.fell_through[0].harness, "claude-code");
    assert_eq!(
        fallback.fell_through[0].reason,
        oneharness_core::domain::fallback::FallThroughReason::NotInstalled
    );
    assert_eq!(outcome.report.results[0].status, Status::Skipped);
    assert_eq!(outcome.report.results[1].status, Status::Ok);

    // `parallel` is the opt-in: the same selection runs as the cross-product.
    let parallel = RunRequest {
        run_mode: Some(RunMode::Parallel),
        ..chain
    };
    let outcome = run(&parallel, RunControls::default()).expect("a valid hermetic run");
    assert!(outcome.report.fallback.is_none(), "no chain ran");
    assert_eq!(outcome.report.results.len(), 2, "both harnesses ran");
    assert!(outcome
        .report
        .results
        .iter()
        .all(|result| result.status == Status::Ok));
}

/// Codex telemetry the history writer accepts as a complete record.
const CODEX_TELEMETRY: &str = concat!(
    "{\"type\":\"turn.started\"}\n",
    "{\"type\":\"item.completed\",\"item\":{\"id\":\"m1\",\"type\":\"agent_message\",\"text\":\"pointed\"}}\n",
    "{\"type\":\"turn.completed\"}\n",
);

// capability: run
// capability: historyPointers
#[test]
fn an_in_process_run_points_at_its_history_session_before_the_harness_spawns() {
    // An `oneagentgraph` member's turn spawns no `oneharness` process, so the
    // pointer line has to come from the engine itself: a library caller names
    // the file on the request, and every harness run the engine begins appends
    // its line there BEFORE the harness is spawned — proven from inside the
    // harness, which copies the pointer file to its stdout as it starts.
    use oneharness_core::io::history::{read_pointers, read_session};
    use oneharness_core::io::scratch::ScratchDir;

    // Owned scratch: given back whether the journey passes or panics.
    let store = ScratchDir::new("library-pointer-store").expect("a scratch store");
    let cwd = ScratchDir::new("library-pointer-cwd").expect("a scratch cwd");
    let profiles = ProfileScratch::new();
    let pointer_file = store.join("run").join("pointers.jsonl");
    let history_dir = store.join("history");
    let pointed = |env: &[(&str, &str)]| RunRequest {
        history: Some(true),
        history_dir: Some(history_dir.clone()),
        history_pointer_file: Some(pointer_file.clone()),
        history_name: Some("library pointer".to_string()),
        cwd: Some(cwd.to_path_buf()),
        ..request(&profiles, "codex", env)
    };

    // Buffered path: the mock's stdout is what the pointer file held when the
    // harness started.
    let outcome = run(
        &pointed(&[("MOCK_CAT_FILE", &pointer_file.display().to_string())]),
        RunControls::default(),
    )
    .expect("a valid hermetic run");
    assert_eq!(outcome.report.results[0].status, Status::Ok);
    let seen_at_spawn: Vec<Value> = outcome.report.results[0]
        .stdout
        .lines()
        .map(|line| serde_json::from_str(line).expect("a whole pointer line"))
        .collect();
    assert_eq!(
        seen_at_spawn.len(),
        1,
        "the line was on disk before the harness ran: {seen_at_spawn:?}"
    );
    assert_eq!(seen_at_spawn[0]["harness_id"], "codex");
    let read = read_pointers(&pointer_file).expect("the pointer file reads");
    assert_eq!(read.skipped, 0);
    assert_eq!(
        serde_json::to_value(&read.pointers).unwrap(),
        Value::Array(seen_at_spawn)
    );

    // Streamed path: the second line, holding every field to the record that
    // run then closed.
    let outcome = run(
        &RunRequest {
            stream: Some(true),
            ..pointed(&[("MOCK_STDOUT", CODEX_TELEMETRY)])
        },
        RunControls::default(),
    )
    .expect("a valid hermetic run");
    assert!(outcome.streamed);
    assert_eq!(outcome.report.results[0].status, Status::Ok);
    let history_file = outcome.report.history_file.clone().expect("history was on");
    let record = read_session(std::path::Path::new(&history_file))
        .expect("the session reads")
        .into_iter()
        .next()
        .expect("the streamed run closed a record");

    let read = read_pointers(&pointer_file).expect("the pointer file reads");
    assert_eq!(read.skipped, 0);
    assert_eq!(read.pointers.len(), 2, "one line per run begun, in order");
    let pointer = &read.pointers[1];
    assert_eq!(pointer.history_id(), record.history_id);
    assert_eq!(pointer.history_file(), history_file);
    assert_eq!(pointer.history_session(), record.session);
    assert_eq!(pointer.name(), record.name);
    assert_eq!(pointer.name(), "library-pointer");
    assert_eq!(pointer.project(), record.project);
    assert_eq!(
        pointer.project(),
        std::fs::canonicalize(&*cwd).unwrap().display().to_string()
    );
    assert_eq!(pointer.harness(), "codex");
    assert_eq!(pointer.variant(), None);
    assert_eq!(pointer.harness_id(), "codex");
    assert_eq!(
        std::path::Path::new(&pointer.history_dir())
            .join(pointer.history_project())
            .join(format!("{}.jsonl", pointer.history_session()))
            .display()
            .to_string(),
        history_file
    );

    // A request that names the file with history off writes nothing.
    let outcome = run(
        &RunRequest {
            history: Some(false),
            ..pointed(&[("MOCK_STDOUT", CODEX_TELEMETRY)])
        },
        RunControls::default(),
    )
    .expect("a valid hermetic run");
    assert!(outcome.report.history_file.is_none());
    assert_eq!(read_pointers(&pointer_file).unwrap().pointers.len(), 2);
}

// capability: run
// capability: runStream
#[test]
fn a_streaming_caller_sees_an_event_before_the_run_finishes() {
    let profiles = ProfileScratch::new();
    // "As they occur" is the property, so the test has to observe an event while
    // the run is demonstrably still in flight — not merely receive five of them
    // by the end, which a buffered implementation would also satisfy. The mock
    // spaces five events 300 ms apart, so the first arrives with well over a
    // second of run still to go.
    let request = RunRequest {
        stream: Some(true),
        ..request(
            &profiles,
            "opencode",
            &[
                ("MOCK_STDOUT", &tool_part_lines(5)),
                ("MOCK_STREAM_DELAY_MS", "300"),
            ],
        )
    };

    let (tx, rx) = mpsc::channel();
    let running = std::thread::spawn(move || {
        let mut sink = ChannelSink(tx);
        run(
            &request,
            RunControls {
                events: Some(&mut sink),
                ..RunControls::default()
            },
        )
    });

    let first = rx
        .recv_timeout(Duration::from_secs(30))
        .expect("the first event reaches the sink");
    let first_at = Instant::now();
    assert_eq!(first.name.as_deref(), Some("bash"));
    assert_eq!(first.index, 0);
    assert!(
        !running.is_finished(),
        "the event only arrived once the run was over — that is not streaming"
    );

    let outcome = running
        .join()
        .expect("the run thread did not panic")
        .expect("a hermetic mock stream is not a usage error");
    // The load-bearing assertion, and the one an implementation that collected
    // the events and handed them over at the end would fail: four more 300 ms
    // lines were still to come when the first event landed, so the run had well
    // over a second left to live.
    assert!(
        first_at.elapsed() >= Duration::from_millis(600),
        "the first event arrived only as the run ended ({:?} before it finished) — \
         that is a buffered handover, not a live stream",
        first_at.elapsed()
    );
    assert!(outcome.streamed);
    assert_eq!(outcome.exit_code, 0);
    // Every event the sink saw is also on the returned report, so a caller that
    // ignored the incremental stream loses nothing.
    let delivered: Vec<ActionEvent> = std::iter::once(first).chain(rx.try_iter()).collect();
    assert_eq!(delivered.len(), 5, "{delivered:?}");
    assert_eq!(
        outcome.report.results[0].events.as_ref().map(Vec::len),
        Some(5)
    );
}

#[test]
fn a_sink_that_stops_tears_the_harness_down_mid_turn() {
    let profiles = ProfileScratch::new();
    // The short-circuit the sink exists for: a consumer that has seen enough
    // says so, and the turn is cut off rather than paid for in full. The CLI
    // reaches this through a broken stdout pipe; a library caller reaches it by
    // answering `Stop`. Proven by the fixture's own sentinel — it appends
    // COMPLETE only if it streamed every line, so its absence is the teardown.
    let sentinel = std::env::temp_dir().join(format!(
        "oneharness-lib-stop-{}-{:?}.log",
        std::process::id(),
        std::thread::current().id()
    ));
    let _ = std::fs::remove_file(&sentinel);
    let request = RunRequest {
        stream: Some(true),
        ..request(
            &profiles,
            "opencode",
            &[
                ("MOCK_STDOUT", &tool_part_lines(5)),
                ("MOCK_STREAM_DELAY_MS", "300"),
                ("MOCK_LOG_FILE", &sentinel.display().to_string()),
            ],
        )
    };

    let mut sink = StopAfterFirst(0);
    let outcome = run(
        &request,
        RunControls {
            events: Some(&mut sink),
            ..RunControls::default()
        },
    )
    .expect("a stopped stream still reports");

    assert_eq!(
        sink.0, 1,
        "the run kept publishing after the sink said stop"
    );
    let log = std::fs::read_to_string(&sentinel).unwrap_or_default();
    assert!(
        !log.contains("COMPLETE"),
        "the harness was not torn down on the sink's stop (it ran to completion): {log:?}"
    );
    // A consumer-driven stop is not a failure, and the report is still returned
    // with whatever the harness had produced by then.
    assert_eq!(outcome.exit_code, 0);
    assert_eq!(outcome.report.results[0].status, Status::Ok);
    let _ = std::fs::remove_file(&sentinel);
}

/// Answers [`SinkStep::Stop`] to the very first event, counting how many it was
/// offered — so a run that ignored the stop is visible as a count above one.
struct StopAfterFirst(usize);

impl EventSink for StopAfterFirst {
    fn event(&mut self, _harness_id: &str, _event: &ActionEvent) -> SinkStep {
        self.0 += 1;
        SinkStep::Stop
    }
}

#[cfg(any(unix, windows))]
#[test]
fn cancelling_a_run_terminates_the_harness_the_run_spawned() {
    let profiles = ProfileScratch::new();
    // The supervision a subprocess hop used to provide. The harness leads its own
    // process group (Unix) / job object (Windows), so nothing the caller signals
    // its own group reaches it — the token is the only handle that does. The
    // fixture is a launcher whose native descendant ignores TERM and ticks a file
    // while alive, so the proof comes from *outside* the tree: it stopped
    // answering. The harness is otherwise silent, so no output line could have
    // ended the run instead, and its timeout is far beyond the teardown measured
    // here.
    let ticks = std::env::temp_dir().join(format!(
        "oneharness-lib-cancel-{}-{:?}.ticks",
        std::process::id(),
        std::thread::current().id()
    ));
    let _ = std::fs::remove_file(&ticks);
    let request = request(
        &profiles,
        "claude-code",
        &[
            ("MOCK_NATIVE_GRANDCHILD_MS", "20000"),
            ("MOCK_TICK_FILE", &ticks.display().to_string()),
        ],
    );

    let token = CancelToken::new();
    let canceller = {
        let token = token.clone();
        let ticks = ticks.clone();
        std::thread::spawn(move || {
            // Cancel only once the descendant has proven it is really running, so
            // the teardown assertion is about a live tree rather than a spawn race.
            let deadline = Instant::now() + Duration::from_secs(20);
            while std::fs::metadata(&ticks).map(|m| m.len()).unwrap_or(0) == 0 {
                assert!(
                    Instant::now() < deadline,
                    "the silent harness never started its descendant"
                );
                std::thread::sleep(Duration::from_millis(20));
            }
            let cancelled_at = Instant::now();
            token.cancel();
            cancelled_at
        })
    };

    let outcome = run(
        &request,
        RunControls {
            cancel: token,
            ..RunControls::default()
        },
    )
    .expect("a cancelled run still reports");
    let cancelled_at = canceller
        .join()
        .expect("the cancelling thread did not panic");

    assert!(
        cancelled_at.elapsed() < Duration::from_secs(15),
        "the cancelled run did not tear down promptly: {:?}",
        cancelled_at.elapsed()
    );
    // A cancelled run is a value a consumer reads, not a process that vanished.
    let result = &outcome.report.results[0];
    assert_eq!(result.status, Status::Cancelled);
    assert_eq!(result.exit_code, None);
    assert!(
        result
            .error
            .as_deref()
            .unwrap_or_default()
            .contains("cancel"),
        "{:?}",
        result.error
    );
    assert_eq!(outcome.exit_code, 1);
    assert!(outcome.failure_summary.is_some());

    assert_descendant_stopped(&ticks);
    let _ = std::fs::remove_file(&ticks);
}

/// Prove from outside the harness tree that the fixture's native descendant
/// stopped: it appends a byte every tick while alive, so a sustained quiet
/// interval is the only evidence needed — and the only evidence a caller who
/// cannot signal that process could ever have.
#[cfg(any(unix, windows))]
fn assert_descendant_stopped(path: &std::path::Path) {
    let witness_deadline = Instant::now() + Duration::from_secs(2);
    let witnessed = loop {
        let length = std::fs::metadata(path).map(|meta| meta.len()).unwrap_or(0);
        if length > 0 {
            break length;
        }
        assert!(
            Instant::now() < witness_deadline,
            "native descendant never wrote its durable tick witness"
        );
        std::thread::sleep(Duration::from_millis(20));
    };

    // A live fixture ticks at least every 50 ms. Poll for a sustained quiet
    // interval instead of assuming one fixed sleep is enough on a busy runner.
    let stop_deadline = Instant::now() + Duration::from_secs(3);
    let mut last_length = witnessed;
    let mut quiet_since = Instant::now();
    loop {
        std::thread::sleep(Duration::from_millis(20));
        let length = std::fs::metadata(path).map(|meta| meta.len()).unwrap_or(0);
        if length != last_length {
            last_length = length;
            quiet_since = Instant::now();
        }
        if quiet_since.elapsed() >= Duration::from_millis(750) {
            return;
        }
        assert!(
            Instant::now() < stop_deadline,
            "native descendant kept ticking after the cancelled run's teardown"
        );
    }
}

/// One hand-over recorded from the caller's side, so an assertion can be made
/// about it after the run has ended and the child is gone.
struct SeenChild {
    pid: u32,
    /// The process group the child is really in — the handle a watchdog polls
    /// and a kill reaps.
    #[cfg(unix)]
    group: libc::pid_t,
    /// The harness's own run log as it stood when the child was handed over.
    log_at_handover: String,
}

/// An **observing** supervisor: it records what each hook receives and leaves
/// the child in the tree oneharness owns. This is the shape a consumer uses to
/// hand a watchdog the pid (and, on Unix, the pgid it leads).
#[derive(Default)]
struct Recorder {
    /// An environment entry set on the spawning `Command` — the run's own answer
    /// then shows whether the hook held the `Command` that was really spawned.
    inject: Option<(String, String)>,
    /// The harness's run log, read at hand-over.
    log: Option<PathBuf>,
    /// Holds each child at startup until this supervisor has asked the OS about
    /// it — see [`HoldPen`].
    hold: Option<HoldPen>,
    /// Stay inside the hand-over this long before reading the fixture's log and
    /// releasing the child, so what a held child did meanwhile is observable.
    linger: Option<Duration>,
    commands: Mutex<Vec<(String, Vec<String>)>>,
    children: Mutex<Vec<SeenChild>>,
}

impl ProcessSupervisor for Recorder {
    fn spawning(&self, command: &mut Command) {
        if let Some((key, value)) = &self.inject {
            command.env(key, value);
        }
        if let Some(hold) = &self.hold {
            hold.hold(command);
        }
        let program = command.get_program().to_string_lossy().into_owned();
        let args = command
            .get_args()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect();
        self.commands
            .lock()
            .expect("recorder mutex poisoned")
            .push((program, args));
    }

    fn spawned(&self, child: &Child) {
        // Everything the OS can only answer about a live child is read first,
        // before the mutex — a hand-over that blocked on another thread's lock
        // would otherwise be asking about a process that had since exited.
        let pid = child.id();
        #[cfg(unix)]
        let group = child_group(child);
        if let Some(linger) = self.linger {
            std::thread::sleep(linger);
        }
        let log_at_handover = self
            .log
            .as_ref()
            .map(|path| std::fs::read_to_string(path).unwrap_or_default())
            .unwrap_or_default();
        if let Some(hold) = &self.hold {
            hold.release(pid);
        }
        self.children
            .lock()
            .expect("recorder mutex poisoned")
            .push(SeenChild {
                pid,
                #[cfg(unix)]
                group,
                log_at_handover,
            });
    }
}

/// Holds every mock child this supervisor spawns at its own startup, and
/// releases each one only once the hand-over has finished asking the OS about
/// it.
///
/// `getpgid` answers about a *running* process. A child that has already exited
/// is a zombie the run still holds — its pid stays reserved, but macOS refuses
/// the question and answers `-1`, so a mock fast enough to exit inside the
/// hand-over turned a correct grouping into a failure (observed on macOS CI,
/// never on Linux, where `getpgid` does answer for a zombie). Holding the child
/// makes that an event rather than a sleep long enough to hope.
struct HoldPen(PathBuf);

impl HoldPen {
    fn new(tag: &str) -> Self {
        Self(scratch(tag))
    }

    /// Make a child spawned from `command` wait for its release.
    fn hold(&self, command: &mut Command) {
        command.env("MOCK_HOLD_FILE", &self.0);
    }

    /// Let `pid` past its startup wait.
    fn release(&self, pid: u32) {
        if let Ok(mut file) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.0)
        {
            use std::io::Write;
            let _ = writeln!(file, "{pid}");
            let _ = file.flush();
        }
    }
}

impl Drop for HoldPen {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// The process group a spawned child belongs to, asked of the OS rather than
/// assumed — the whole question these hooks exist to let a caller answer.
#[cfg(unix)]
fn child_group(child: &Child) -> libc::pid_t {
    let pid = libc::pid_t::try_from(child.id()).expect("a child PID fits pid_t");
    // SAFETY: `getpgid` only reads the process table for `pid`, and the run
    // still holds this child, so the pid is live.
    unsafe { libc::getpgid(pid) }
}

/// A private path for one test's fixture file, cleared so a rerun starts fresh.
fn scratch(tag: &str) -> PathBuf {
    let path = std::env::temp_dir().join(format!(
        "oneharness-lib-{tag}-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    let _ = std::fs::remove_file(&path);
    path
}

#[test]
fn the_pre_spawn_hook_holds_the_command_the_run_actually_spawns() {
    let profiles = ProfileScratch::new();
    // The promise is that the `Command` handed to `spawning` is the one spawned,
    // not a copy taken before the run finished assembling it — otherwise a
    // `pre_exec`/`creation_flags` a caller registers for grouping never reaches
    // the harness. Proven from both ends: the environment the hook sets is what
    // the harness answers with (overriding the request's own value, since the
    // hook is the last writer), and the program and argv it saw are the ones the
    // report says were run.
    let recorder = Recorder {
        inject: Some((
            "MOCK_STDOUT".to_string(),
            r#"{"result":"the hook's command ran"}"#.to_string(),
        )),
        ..Recorder::default()
    };
    let request = request(
        &profiles,
        "claude-code",
        &[("MOCK_STDOUT", r#"{"result":"the request's command ran"}"#)],
    );

    let outcome = run_supervised(&request, RunControls::default(), Some(&recorder))
        .expect("the mock run is valid");

    assert_eq!(outcome.report.results[0].status, Status::Ok);
    assert_eq!(
        outcome.report.results[0].text.as_deref(),
        Some("the hook's command ran"),
        "the hook mutated a Command the run then did not spawn"
    );
    let commands = recorder.commands.lock().expect("recorder mutex poisoned");
    assert_eq!(commands.len(), 1, "one harness, one spawn: {commands:?}");
    let (program, args) = &commands[0];
    assert!(
        program.contains("oneharness-mock-harness"),
        "the hook was handed some other process's command: {program}"
    );
    assert_eq!(
        args.as_slice(),
        &outcome.report.results[0].command[1..],
        "the argv the hook saw is not the argv the report says was run"
    );
}

#[test]
fn the_post_spawn_hook_reaches_the_child_before_its_exit_is_observable() {
    let profiles = ProfileScratch::new();
    // Handing the child over only once the run had observed it exit would give a
    // caller a pid it cannot adopt — and one the OS may already have reused. The
    // fixture writes `S` when it starts and `E` when it ends, two seconds apart,
    // so an `E`-free log at hand-over places the hook inside the child's own
    // lifetime. (On Windows it is stricter still: the child is handed over
    // suspended, before its first instruction.)
    let log = scratch("handover.log");
    let recorder = Recorder {
        log: Some(log.clone()),
        ..Recorder::default()
    };
    let request = request(
        &profiles,
        "claude-code",
        &[
            ("MOCK_SLEEP_MS", "2000"),
            ("MOCK_LOG_FILE", &log.display().to_string()),
            ("MOCK_STDOUT", r#"{"result":"handed over while alive"}"#),
        ],
    );

    let started = Instant::now();
    let outcome = run_supervised(&request, RunControls::default(), Some(&recorder))
        .expect("the mock run is valid");

    assert_eq!(outcome.report.results[0].status, Status::Ok);
    assert!(started.elapsed() >= Duration::from_secs(2));
    let children = recorder.children.lock().expect("recorder mutex poisoned");
    assert_eq!(children.len(), 1, "one harness, one hand-over");
    assert!(children[0].pid > 0);
    assert!(
        !children[0].log_at_handover.contains('E'),
        "the child was handed over after it had already ended: {:?}",
        children[0].log_at_handover
    );
    // Without this the assertion above would pass against a fixture that never
    // wrote an end marker at all, proving nothing.
    assert!(
        std::fs::read_to_string(&log)
            .unwrap_or_default()
            .contains('E'),
        "the fixture never recorded its own end, so its absence at hand-over is not evidence"
    );
    let _ = std::fs::remove_file(&log);
}

#[test]
fn a_held_child_has_not_run_at_all_while_its_hand_over_asks_about_it() {
    let profiles = ProfileScratch::new();
    // The proof that [`HoldPen`] is in force, which every hand-over that asks
    // the OS about a child's process group rests on. The fixture's first act
    // after its release is the `S` marker, so this hand-over stays inside the
    // child's startup for 300ms — three hundred times what the fixture needs to
    // reach that marker — and finds the log still empty. Without the hold the
    // child would have run to completion in that window, which is precisely the
    // race that made macOS answer `-1` for a group.
    let log = scratch("held-handover.log");
    let recorder = Recorder {
        log: Some(log.clone()),
        hold: Some(HoldPen::new("held-handover-hold")),
        linger: Some(Duration::from_millis(300)),
        ..Recorder::default()
    };
    let request = request(
        &profiles,
        "claude-code",
        &[
            ("MOCK_LOG_FILE", &log.display().to_string()),
            ("MOCK_STDOUT", r#"{"result":"held until handed over"}"#),
        ],
    );

    let outcome = run_supervised(&request, RunControls::default(), Some(&recorder))
        .expect("the mock run is valid");

    assert_eq!(outcome.report.results[0].status, Status::Ok);
    let children = recorder.children.lock().expect("recorder mutex poisoned");
    assert_eq!(children.len(), 1, "one harness, one hand-over");
    assert_eq!(
        children[0].log_at_handover, "",
        "the child had already started while the hand-over was still asking about it, \
         so it was not held and the group it reports is a race"
    );
    // Without this the emptiness above would be evidence of a fixture that never
    // logged rather than of a child still waiting to be released.
    assert!(
        std::fs::read_to_string(&log)
            .unwrap_or_default()
            .contains('S'),
        "the fixture never recorded its own start, so its absence at hand-over is not evidence"
    );
    let _ = std::fs::remove_file(&log);
}

#[cfg(any(unix, windows))]
#[test]
fn an_observing_supervisor_leaves_the_descendant_teardown_to_oneharness() {
    let profiles = ProfileScratch::new();
    // Setting a hook must not quietly move teardown to the caller. A supervisor
    // that only observes re-parents nothing, so the harness still leads the tree
    // oneharness created and a cancellation still ends the whole of it — the
    // same proof as the no-supervisor test, run with a supervisor set. On Unix
    // the recorded group says so directly: the child leads its own.
    let ticks = scratch("observed-cancel.ticks");
    let recorder = Recorder::default();
    let request = request(
        &profiles,
        "claude-code",
        &[
            ("MOCK_NATIVE_GRANDCHILD_MS", "20000"),
            ("MOCK_TICK_FILE", &ticks.display().to_string()),
        ],
    );

    let token = CancelToken::new();
    let canceller = {
        let token = token.clone();
        let ticks = ticks.clone();
        std::thread::spawn(move || {
            let deadline = Instant::now() + Duration::from_secs(20);
            while std::fs::metadata(&ticks).map(|m| m.len()).unwrap_or(0) == 0 {
                assert!(
                    Instant::now() < deadline,
                    "the silent harness never started its descendant"
                );
                std::thread::sleep(Duration::from_millis(20));
            }
            let cancelled_at = Instant::now();
            token.cancel();
            cancelled_at
        })
    };

    let outcome = run_supervised(
        &request,
        RunControls {
            cancel: token,
            ..RunControls::default()
        },
        Some(&recorder),
    )
    .expect("a cancelled run still reports");
    let cancelled_at = canceller
        .join()
        .expect("the cancelling thread did not panic");

    assert!(
        cancelled_at.elapsed() < Duration::from_secs(15),
        "the cancelled run did not tear down promptly: {:?}",
        cancelled_at.elapsed()
    );
    assert_eq!(outcome.report.results[0].status, Status::Cancelled);
    let children = recorder.children.lock().expect("recorder mutex poisoned");
    assert_eq!(children.len(), 1);
    #[cfg(unix)]
    assert_eq!(
        children[0].group,
        libc::pid_t::try_from(children[0].pid).expect("a child PID fits pid_t"),
        "an observing supervisor changed the group oneharness put the child in"
    );
    assert_descendant_stopped(&ticks);
    let _ = std::fs::remove_file(&ticks);
}

/// A supervisor that does what the two downstream consumers asked for: it moves
/// each harness child into a process group the **caller** owns, so one watchdog
/// sees the whole subtree and one `kill(-group)` reaps it.
///
/// The move lands even though oneharness has already made the child a group
/// leader — POSIX refuses `setpgid` for a **session** leader, not a group one —
/// and `a_caller_can_take_the_harness_child_into_its_own_process_group` proves
/// it the only way that claim can be proven: by asking the OS which group the
/// child ended up in.
#[cfg(unix)]
struct AdoptIntoCallerGroup {
    group: libc::pid_t,
    /// Holds the child until its group has been read — see [`HoldPen`].
    hold: HoldPen,
    /// `(pid, the group the child ended up in)`, read at hand-over.
    seen: Mutex<Vec<(u32, libc::pid_t)>>,
}

#[cfg(unix)]
impl ProcessSupervisor for AdoptIntoCallerGroup {
    fn spawning(&self, command: &mut Command) {
        use std::os::unix::process::CommandExt;
        self.hold.hold(command);
        let group = self.group;
        // Registered after oneharness's own `setpgid(0, 0)`, so this runs second
        // and is the assignment the child keeps: an error here would fail the
        // spawn, and the group the OS reports afterwards is the caller's.
        //
        // SAFETY: `pre_exec` runs after fork in the child, before exec. The
        // closure calls only async-signal-safe `setpgid`, captures one integer,
        // and reports the OS error directly.
        unsafe {
            command.pre_exec(move || {
                if libc::setpgid(0, group) == -1 {
                    Err(std::io::Error::last_os_error())
                } else {
                    Ok(())
                }
            });
        }
    }

    fn spawned(&self, child: &Child) {
        let seen = (child.id(), child_group(child));
        self.hold.release(seen.0);
        self.seen
            .lock()
            .expect("supervisor mutex poisoned")
            .push(seen);
    }
}

#[cfg(unix)]
#[test]
fn a_caller_can_take_the_harness_child_into_its_own_process_group() {
    let profiles = ProfileScratch::new();
    // The acceptance criterion, from the caller's side: with only the public
    // API, the harness child lands in the process group this test process is in
    // — which is what makes the subtree one unit to a watchdog and one target to
    // a kill.
    // SAFETY: `getpgrp` reads this process's own group and cannot fail.
    let caller_group = unsafe { libc::getpgrp() };
    let supervisor = AdoptIntoCallerGroup {
        group: caller_group,
        hold: HoldPen::new("adopt-group-hold"),
        seen: Mutex::new(Vec::new()),
    };
    let request = request(
        &profiles,
        "claude-code",
        &[("MOCK_STDOUT", r#"{"result":"adopted"}"#)],
    );

    let outcome = run_supervised(&request, RunControls::default(), Some(&supervisor))
        .expect("the mock run is valid");

    assert_eq!(outcome.report.results[0].status, Status::Ok);
    assert_eq!(outcome.report.results[0].text.as_deref(), Some("adopted"));
    let seen = supervisor.seen.lock().expect("supervisor mutex poisoned");
    assert_eq!(seen.len(), 1, "one harness, one hand-over");
    let (pid, group) = seen[0];
    assert_eq!(
        group, caller_group,
        "the harness child did not join the caller's process group"
    );
    assert_ne!(
        group,
        libc::pid_t::try_from(pid).expect("a child PID fits pid_t"),
        "the child still leads a group of its own — the caller's setpgid did not win"
    );
}

/// A process group the **caller** owns outright, led by a process of its own —
/// not the test runner's group, which a test could never kill to prove
/// ownership. `sleep` is the leader; the harness children join it.
#[cfg(unix)]
fn caller_owned_group() -> (Child, libc::pid_t) {
    use std::os::unix::process::CommandExt;
    let mut command = Command::new("sleep");
    command
        .arg("30")
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    // SAFETY: `pre_exec` runs after fork in the child, before exec; `setpgid` is
    // async-signal-safe, captures nothing, and reports its OS error directly.
    unsafe {
        command.pre_exec(|| {
            if libc::setpgid(0, 0) == -1 {
                Err(std::io::Error::last_os_error())
            } else {
                Ok(())
            }
        });
    }
    let leader = command.spawn().expect("a group leader of the caller's own");
    let group = libc::pid_t::try_from(leader.id()).expect("a PID fits pid_t");
    (leader, group)
}

/// Prove from outside the harness tree that the fixture's native descendant is
/// still running: it appends a byte per tick, so growth over a window is the
/// only evidence a caller who cannot signal that process could have.
#[cfg(unix)]
fn assert_descendant_ticking(path: &std::path::Path, why: &str) {
    let length = || std::fs::metadata(path).map(|meta| meta.len()).unwrap_or(0);
    let before = length();
    let deadline = Instant::now() + Duration::from_secs(3);
    while length() <= before {
        assert!(Instant::now() < deadline, "{why}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[cfg(unix)]
#[test]
fn an_adopted_tree_is_the_callers_to_reap_and_oneharness_leaves_it_alone() {
    let profiles = ProfileScratch::new();
    // The other side of the bargain, and the reason teardown asks the OS which
    // group the child is really in. Once a `spawning` hook has moved the harness
    // into a group of the caller's, that group is the caller's to signal —
    // oneharness may end the process it spawned and nothing else, because the
    // group can hold the caller's own processes. So all three halves are checked
    // here: the run's own child is gone, the group's other members are not, the
    // adopted descendant is still running, and one `kill(-group)` — the whole
    // point of adopting — reaps it.
    let (mut leader, group) = caller_owned_group();
    let ticks = scratch("adopted-cancel.ticks");
    let supervisor = AdoptIntoCallerGroup {
        group,
        hold: HoldPen::new("adopted-cancel-hold"),
        seen: Mutex::new(Vec::new()),
    };
    let request = request(
        &profiles,
        "claude-code",
        &[
            ("MOCK_NATIVE_GRANDCHILD_MS", "20000"),
            ("MOCK_TICK_FILE", &ticks.display().to_string()),
        ],
    );

    let token = CancelToken::new();
    let (outcome, cancelled_at) = std::thread::scope(|scope| {
        let canceller = {
            let token = token.clone();
            let ticks = ticks.clone();
            scope.spawn(move || {
                // Cancel only once the descendant has proven it is really
                // running, so the assertions are about a live tree rather than a
                // spawn race.
                let deadline = Instant::now() + Duration::from_secs(20);
                while std::fs::metadata(&ticks).map(|m| m.len()).unwrap_or(0) == 0 {
                    assert!(
                        Instant::now() < deadline,
                        "the silent harness never started its descendant"
                    );
                    std::thread::sleep(Duration::from_millis(20));
                }
                let cancelled_at = Instant::now();
                token.cancel();
                cancelled_at
            })
        };
        let outcome = run_supervised(
            &request,
            RunControls {
                cancel: token.clone(),
                ..RunControls::default()
            },
            Some(&supervisor),
        )
        .expect("a cancelled run still reports");
        (
            outcome,
            canceller
                .join()
                .expect("the cancelling thread did not panic"),
        )
    });

    // oneharness still ends the process it spawned: it is the *group* it may not
    // signal, not the child.
    assert_eq!(outcome.report.results[0].status, Status::Cancelled);
    assert!(
        cancelled_at.elapsed() < Duration::from_secs(15),
        "the cancelled run did not tear the adopted child down promptly: {:?}",
        cancelled_at.elapsed()
    );
    assert!(
        leader.try_wait().expect("the leader is waitable").is_none(),
        "oneharness signalled a process group it did not create"
    );
    assert_descendant_ticking(
        &ticks,
        "the adopted descendant stopped: oneharness reached into a tree it had handed to the caller",
    );

    // And the caller can do what adopting the group was for.
    // SAFETY: a negative PID addresses the group created above, whose only
    // members are this test's leader and the harness tree it adopted.
    unsafe { libc::kill(-group, libc::SIGKILL) };
    assert_descendant_stopped(&ticks);
    let _ = leader.wait();
    let _ = std::fs::remove_file(&ticks);
}

/// The Windows half of the same claim: the caller's own Job Object, which the
/// child is assigned to while it is still suspended.
///
/// A raw job handle is a kernel handle, valid from any thread, which is what
/// makes sharing it across a parallel run's spawns sound.
#[cfg(windows)]
struct CallerJob(windows_sys::Win32::Foundation::HANDLE);

// SAFETY: a Job Object handle is process-wide and thread-agnostic; this test
// owns it for the whole run and closes it exactly once, in `Drop`.
#[cfg(windows)]
unsafe impl Send for CallerJob {}
// SAFETY: as for `Send`; the handle is only read through `&self`, and the Win32
// job calls it is passed to are thread-safe.
#[cfg(windows)]
unsafe impl Sync for CallerJob {}

#[cfg(windows)]
impl CallerJob {
    fn create() -> Self {
        // SAFETY: null security/name pointers request an unnamed job object with
        // default security; the returned handle is owned by `CallerJob`.
        let job = unsafe {
            windows_sys::Win32::System::JobObjects::CreateJobObjectW(
                std::ptr::null(),
                std::ptr::null(),
            )
        };
        assert!(
            !job.is_null(),
            "could not create the caller's job object: {}",
            std::io::Error::last_os_error()
        );
        Self(job)
    }
}

#[cfg(windows)]
impl Drop for CallerJob {
    fn drop(&mut self) {
        // SAFETY: `self.0` is owned here and closed exactly once. The job
        // carries no kill-on-close limit, so this ends nothing.
        unsafe { windows_sys::Win32::Foundation::CloseHandle(self.0) };
    }
}

/// Assigns each harness child to a job object the **caller** owns, so one
/// `TerminateJobObject` reaps the whole subtree — the Windows shape of what the
/// two downstream consumers asked for.
#[cfg(windows)]
struct AdoptIntoCallerJob {
    job: CallerJob,
    /// `(the assignment succeeded, the child is a member)`, read at hand-over.
    seen: Mutex<Vec<(bool, bool)>>,
}

#[cfg(windows)]
impl ProcessSupervisor for AdoptIntoCallerJob {
    fn spawned(&self, child: &Child) {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::Foundation::HANDLE;
        use windows_sys::Win32::System::JobObjects::{AssignProcessToJobObject, IsProcessInJob};

        let process = child.as_raw_handle() as HANDLE;
        // SAFETY: both handles are live, and the child is still suspended — the
        // window this hook is called in exists precisely so a descendant cannot
        // be created outside the caller's job.
        let assigned = unsafe { AssignProcessToJobObject(self.job.0, process) } != 0;
        let mut member: i32 = 0;
        // SAFETY: `member` is a live i32 the call writes a BOOL into.
        let queried = unsafe { IsProcessInJob(process, self.job.0, &mut member) } != 0;
        self.seen
            .lock()
            .expect("supervisor mutex poisoned")
            .push((assigned, queried && member != 0));
    }
}

#[cfg(windows)]
#[test]
fn a_caller_can_take_the_harness_child_into_its_own_job_object() {
    let profiles = ProfileScratch::new();
    // The acceptance criterion on Windows, asked of the OS from the caller's
    // side: `IsProcessInJob` says the harness child is in the job this test
    // created, so terminating that job reaps the subtree. Job objects nest, so
    // the child is in oneharness's job as well and either side's teardown ends
    // it — which is why nothing changes hands here.
    let supervisor = AdoptIntoCallerJob {
        job: CallerJob::create(),
        seen: Mutex::new(Vec::new()),
    };
    let request = request(
        &profiles,
        "claude-code",
        &[("MOCK_STDOUT", r#"{"result":"adopted"}"#)],
    );

    let outcome = run_supervised(&request, RunControls::default(), Some(&supervisor))
        .expect("the mock run is valid");

    assert_eq!(outcome.report.results[0].status, Status::Ok);
    assert_eq!(outcome.report.results[0].text.as_deref(), Some("adopted"));
    let seen = supervisor.seen.lock().expect("supervisor mutex poisoned");
    assert_eq!(seen.len(), 1, "one harness, one hand-over");
    let (assigned, member) = seen[0];
    assert!(
        assigned,
        "the harness child could not be assigned to the caller's job object: {}",
        std::io::Error::last_os_error()
    );
    assert!(
        member,
        "the harness child is not a member of the caller's job object"
    );
}

/// Drive `request` with an observing supervisor and hand back both the outcome
/// and every child the run offered it.
fn supervised_spawns(request: &RunRequest) -> (RunOutcome, Vec<SeenChild>) {
    let recorder = Recorder {
        hold: Some(HoldPen::new("supervised-hold")),
        ..Recorder::default()
    };
    let outcome = run_supervised(request, RunControls::default(), Some(&recorder))
        .expect("the mock run is valid");
    let children = recorder
        .children
        .into_inner()
        .expect("recorder mutex poisoned");
    (outcome, children)
}

/// Every child in `seen` is a distinct process that led the process group
/// oneharness put it in — so a count is evidence about real spawns rather than
/// about how often a hook happened to fire.
fn assert_distinct_live_children(seen: &[SeenChild], what: &str) {
    for (i, child) in seen.iter().enumerate() {
        assert!(child.pid > 0, "{what}: hand-over {i} carried no process");
        #[cfg(unix)]
        assert_eq!(
            child.group,
            libc::pid_t::try_from(child.pid).expect("a child PID fits pid_t"),
            "{what}: hand-over {i} was not the leader of the group oneharness created \
             (a group of -1 is the OS declining to answer about a child that had \
             already exited, which the hand-over's HoldPen exists to prevent)"
        );
        assert!(
            seen[..i].iter().all(|earlier| earlier.pid != child.pid),
            "{what}: the same process was handed over twice"
        );
    }
}

#[test]
fn every_execution_model_hands_its_harness_children_to_the_supervisor() {
    let profiles = ProfileScratch::new();
    // A run reaches the runner through several entry points — buffered waves,
    // the streaming driver, a fork batch's warm-up and fan-out — and each is a
    // separate place the supervisor has to be carried to. A hook dropped at one
    // of them is exactly how a consumer loses the grouping for the run that
    // needed it, and nothing else in the report would say so.
    let (outcome, seen) = supervised_spawns(&RunRequest {
        stream: Some(true),
        ..request(
            &profiles,
            "opencode",
            &[("MOCK_STDOUT", &tool_part_lines(2))],
        )
    });
    assert!(outcome.streamed);
    assert_eq!(seen.len(), 1, "a streaming run spawns one harness");
    assert_distinct_live_children(&seen, "streaming");

    // A parallel wave spawns from several worker threads at once — the reason
    // the supervisor is shared as `&dyn ProcessSupervisor + Sync`. Named,
    // because an unset mode is a chain.
    let mut parallel = request(
        &profiles,
        "claude-code",
        &[("MOCK_STDOUT", r#"{"result":"ok"}"#)],
    );
    parallel.harness.push("opencode".to_string());
    parallel.bin.push(bin_override("opencode"));
    parallel.run_mode = Some(RunMode::Parallel);
    let (outcome, seen) = supervised_spawns(&parallel);
    assert_eq!(outcome.report.results.len(), 2);
    assert_eq!(seen.len(), 2, "two harnesses, two hand-overs");
    assert_distinct_live_children(&seen, "parallel");

    // A `min-tokens` fork batch is two spawn sites in one run: the warm-up that
    // establishes the session, then the fan-out that forks it.
    let (outcome, seen) = supervised_spawns(&RunRequest {
        prompt: vec!["warm".to_string(), "q1".to_string(), "q2".to_string()],
        batch_strategy: Some(BatchStrategy::MinTokens),
        ..request(
            &profiles,
            "claude-code",
            &[(
                "MOCK_STDOUT",
                r#"{"result":"ok","session_id":"SID-SUPERVISED"}"#,
            )],
        )
    });
    assert!(
        outcome.report.batch.as_ref().is_some_and(|b| b.forked),
        "the batch did not fork, so its fan-out is not the spawn site under test"
    );
    assert_eq!(seen.len(), 3, "one warm-up plus two forked fan-out calls");
    assert_distinct_live_children(&seen, "fork batch");

    // A fallback chain spawns candidate by candidate through its own driver;
    // the first here cannot run at all, so the one that does is the second.
    let mut fallback = request(
        &profiles,
        "claude-code",
        &[("MOCK_STDOUT", r#"{"result":"ok"}"#)],
    );
    fallback.harness.insert(0, "codex".to_string());
    fallback
        .bin
        .push("codex=/nonexistent/oneharness-absent-harness".to_string());
    fallback.run_mode = Some(RunMode::Fallback);
    let (outcome, seen) = supervised_spawns(&fallback);
    assert_eq!(outcome.report.results[0].status, Status::Skipped);
    assert_eq!(outcome.report.results[1].status, Status::Ok);
    assert_eq!(seen.len(), 1, "only the candidate that ran was spawned");
    assert_distinct_live_children(&seen, "fallback");

    // A structured-output retry re-spawns the same job, and a caller that
    // supervises the first attempt must be handed the second one too.
    let schema = scratch("supervised-schema.json");
    std::fs::write(
        &schema,
        r#"{"type":"object","properties":{"name":{"type":"string"},"age":{"type":"integer"}},"required":["name","age"]}"#,
    )
    .expect("a schema file");
    let counter = scratch("supervised-attempts");
    let (outcome, seen) = supervised_spawns(&RunRequest {
        schema: Some(schema.clone()),
        schema_max_retries: Some(3),
        ..request(
            &profiles,
            "crush",
            &[
                ("MOCK_ATTEMPT_FILE", &counter.display().to_string()),
                ("MOCK_STDOUT_1", r#"{"name":"Ada"}"#),
                ("MOCK_STDOUT_2", r#"{"name":"Ada","age":36}"#),
            ],
        )
    });
    assert_eq!(outcome.report.results[0].schema_attempts, Some(2));
    assert_eq!(seen.len(), 2, "one hand-over per attempt");
    assert_distinct_live_children(&seen, "structured-output retry");
    let _ = std::fs::remove_file(&schema);
    let _ = std::fs::remove_file(&counter);
}

/// A short `/tmp`-rooted directory, because a controlled run's socket address
/// lives under it and `sockaddr_un.sun_path` is 104 bytes on macOS (which
/// canonicalizes `/tmp` to `/private/tmp` before binding).
#[cfg(unix)]
fn control_store(tag: &str) -> PathBuf {
    let dir = PathBuf::from("/tmp").join(format!("oh-lib-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("a control store directory");
    dir
}

#[cfg(unix)]
#[test]
fn a_controlled_turn_hands_its_harness_child_to_the_supervisor() {
    let profiles = ProfileScratch::new();
    // The execution model where the grouping matters most: a controlled run is
    // one live, billing turn a supervisor exists to be able to reap. It spawns
    // through its own entry point, so it needs its own proof.
    let store = control_store("ctl");
    let cwd = control_store("ctlcwd");
    let turn_log = store.join("turn.log");
    let request = RunRequest {
        control: true,
        session: Some("sup".to_string()),
        session_dir: Some(store.clone()),
        cwd: Some(cwd.clone()),
        ..request(
            &profiles,
            "claude-code",
            &[("MOCK_TURN_LOG", &turn_log.display().to_string())],
        )
    };

    let (outcome, seen) = supervised_spawns(&request);

    assert_eq!(outcome.report.results[0].status, Status::Ok);
    assert_eq!(outcome.report.results[0].text.as_deref(), Some("mock turn"));
    assert_eq!(seen.len(), 1, "one controlled turn, one hand-over");
    assert_distinct_live_children(&seen, "controlled turn");
    let _ = std::fs::remove_dir_all(&store);
    let _ = std::fs::remove_dir_all(&cwd);
}

/// The streaming entry points that hold a child's stdin open for turn control,
/// called with no control — as a library caller streaming an ordinary job does —
/// run it exactly as `run_job_streaming` would: each stdout line reaches the
/// caller as it arrives and the capture keeps all of it, and a caller that
/// says stop is handed no further line.
#[test]
fn the_controlled_streaming_entry_points_stream_an_uncontrolled_job() {
    use oneharness_core::io::runner::{
        run_job_streaming_controlled, run_job_streaming_controlled_cancellable, Job, StreamStep,
    };
    let job = |stdout: &str| Job {
        argv: vec![fixture::mock_bin().display().to_string()],
        cwd: None,
        env: vec![
            ("MOCK_STDOUT".to_string(), stdout.to_string()),
            ("ONEHARNESS_NO_CONFIG".to_string(), "1".to_string()),
        ],
        env_remove: Vec::new(),
        timeout: Duration::from_secs(60),
        stdin: None,
    };

    let mut seen = Vec::new();
    let capture = run_job_streaming_controlled(&job("one\ntwo\n"), None, |line| {
        seen.push(line.to_string());
        StreamStep::Continue
    });
    assert_eq!(capture.status, Status::Ok, "{:?}", capture.error);
    assert_eq!(capture.exit_code, Some(0));
    assert_eq!(seen, ["one", "two"]);
    assert_eq!(capture.stdout, "one\ntwo\n");

    let mut seen = Vec::new();
    let capture = run_job_streaming_controlled_cancellable(
        &job("three\nfour\n"),
        None,
        &CancelToken::new(),
        |line| {
            seen.push(line.to_string());
            StreamStep::Continue
        },
    );
    assert_eq!(capture.status, Status::Ok, "{:?}", capture.error);
    assert_eq!(seen, ["three", "four"]);
    assert_eq!(capture.stdout, "three\nfour\n");

    // A caller that has gone away after the first line is handed nothing
    // more, and the run stays `ok`: the caller already has what it asked for.
    let mut seen = Vec::new();
    let capture = run_job_streaming_controlled_cancellable(
        &job("five\nsix\n"),
        None,
        &CancelToken::new(),
        |line| {
            seen.push(line.to_string());
            StreamStep::Stop
        },
    );
    assert_eq!(seen, ["five"]);
    assert_eq!(capture.status, Status::Ok, "{capture:?}");
}

/// A caller that stops after the first line ends the job while its child,
/// whose whole answer is already written, is exiting. The teardown that
/// follows must let that exit run to its end and reap the child before the
/// call returns: an exit cut short by TERM is, under coverage, a truncated
/// profile that fails the suite's merge. `MOCK_EXIT_MARK` holds the mock's
/// exit until the teardown's TERM arrives — standing in for the profile write
/// on an uninstrumented build too — so the TERM lands mid-exit by
/// construction, and no timed exit races the grace on a slow host.
#[cfg(unix)]
#[test]
fn a_stopped_job_lets_its_exiting_child_finish_before_returning() {
    use oneharness_core::io::runner::{run_job_streaming_controlled_cancellable, Job, StreamStep};
    let mark = scratch("stopped-exit.mark");
    let job = Job {
        argv: vec![fixture::mock_bin().display().to_string()],
        cwd: None,
        env: vec![
            ("MOCK_STDOUT".to_string(), "five\nsix\n".to_string()),
            ("ONEHARNESS_NO_CONFIG".to_string(), "1".to_string()),
            ("MOCK_EXIT_MARK".to_string(), mark.display().to_string()),
        ],
        env_remove: Vec::new(),
        timeout: Duration::from_secs(60),
        stdin: None,
    };

    let mut seen = Vec::new();
    let capture =
        run_job_streaming_controlled_cancellable(&job, None, &CancelToken::new(), |line| {
            seen.push(line.to_string());
            StreamStep::Stop
        });
    let exited = std::fs::read_to_string(&mark).ok();
    let _ = std::fs::remove_file(&mark);

    assert_eq!(seen, ["five"]);
    assert_eq!(capture.status, Status::Ok, "{capture:?}");
    assert_eq!(
        exited.as_deref(),
        Some("exited\n"),
        "the stopped job's teardown cut its child's exit short (the call took {:?} ms)",
        capture.duration_ms
    );
}

#[test]
fn run_began_locates_each_candidate_before_events_and_history_off_preserves_events() {
    use oneharness_core::io::run::RunBegun;
    use oneharness_core::io::scratch::ScratchDir;
    #[derive(Default)]
    struct LocatedSink {
        begun: Vec<RunBegun>,
        events: Vec<ActionEvent>,
        history: bool,
    }
    impl EventSink for LocatedSink {
        fn run_began(&mut self, begun: &RunBegun) -> SinkStep {
            let file = begun
                .history_dir
                .join(&begun.history_project)
                .join(format!("{}.jsonl", begun.history_session));
            assert!(file.is_absolute());
            let live = std::fs::read_to_string(file).unwrap();
            let lines: Vec<Value> = live
                .lines()
                .map(|line| serde_json::from_str(line).unwrap())
                .collect();
            assert!(lines.iter().any(|line| line["type"] == "run-started"
                && line["history_id"] == begun.history_id.to_string()
                && line["harness_id"] == begun.harness_id.as_str()));
            assert!(
                self.events.is_empty(),
                "both candidates open before the successful one's event"
            );
            self.begun.push(begun.clone());
            SinkStep::Continue
        }
        fn event(&mut self, _id: &str, event: &ActionEvent) -> SinkStep {
            assert_eq!(self.begun.len(), if self.history { 2 } else { 0 });
            self.events.push(event.clone());
            SinkStep::Continue
        }
    }
    let profiles = ProfileScratch::new();
    for (history, stream) in [(true, true), (false, true), (true, false), (false, false)] {
        let store = ScratchDir::new(if history {
            "library-begun-on"
        } else {
            "library-begun-off"
        })
        .unwrap();
        let lines = r#"{"type":"assistant","message":{"content":[{"type":"tool_use","id":"t1","name":"Bash","input":{"command":"pwd"}}]}}"#;
        let req = RunRequest {
            history: Some(history),
            history_dir: Some(store.to_path_buf()),
            stream: Some(stream),
            model: vec!["bad-model".into(), "good-model".into()],
            ..request(
                &profiles,
                "claude-code",
                &[("MOCK_FAIL_IF_MODEL", "bad-model"), ("MOCK_STDOUT", lines)],
            )
        };
        let mut sink = LocatedSink {
            history,
            ..LocatedSink::default()
        };
        let outcome = run(
            &req,
            RunControls {
                events: Some(&mut sink),
                ..RunControls::default()
            },
        )
        .unwrap();
        assert_eq!(outcome.report.results.len(), 2);
        assert_eq!(sink.events.len(), usize::from(stream));
        assert_eq!(sink.begun.len(), if history { 2 } else { 0 });
        if history {
            assert_ne!(sink.begun[0].history_id, sink.begun[1].history_id);
            let located = sink.begun[0]
                .history_dir
                .join(&sink.begun[0].history_project)
                .join(format!("{}.jsonl", sink.begun[0].history_session));
            assert_eq!(
                located.display().to_string(),
                outcome.report.history_file.unwrap()
            );
        }
        let (sender, receiver) = mpsc::channel();
        let mut legacy = ChannelSink(sender);
        run(
            &req,
            RunControls {
                events: Some(&mut legacy),
                ..RunControls::default()
            },
        )
        .unwrap();
        let events: Vec<_> = receiver.try_iter().collect();
        assert_eq!(events.len(), sink.events.len());
        if stream {
            assert_eq!(events[0].kind, sink.events[0].kind);
            assert_eq!(events[0].input, sink.events[0].input);
        }
    }
}

#[test]
fn stopping_at_run_began_prevents_harness_execution() {
    use oneharness_core::io::run::RunBegun;
    use oneharness_core::io::scratch::ScratchDir;
    struct StopAtOpening {
        begun: usize,
    }
    impl EventSink for StopAtOpening {
        fn run_began(&mut self, _: &RunBegun) -> SinkStep {
            self.begun += 1;
            SinkStep::Stop
        }
        fn event(&mut self, _: &str, _: &ActionEvent) -> SinkStep {
            panic!("stopping at opening must prevent events");
        }
    }
    let profiles = ProfileScratch::new();
    for (missing, stream, run_mode, batch) in [
        (false, true, None, false),
        (true, true, None, false),
        (false, false, None, false),
        (true, false, None, false),
        (false, false, Some(RunMode::Parallel), false),
        (false, false, Some(RunMode::Parallel), true),
    ] {
        let store = ScratchDir::new(if missing {
            "stop-at-missing-opening"
        } else {
            "stop-at-opening"
        })
        .unwrap();
        let log = store.join("mock.log");
        let mut req = RunRequest {
            run_mode,
            history: Some(true),
            history_dir: Some(store.join("history")),
            stream: Some(stream),
            ..request(
                &profiles,
                "claude-code",
                &[("MOCK_LOG_FILE", &log.display().to_string())],
            )
        };
        if missing {
            req.bin = vec![format!("claude-code={}", store.join("missing").display())];
        }
        if batch {
            req.prompt.push("second prompt".into());
        } else if run_mode != Some(RunMode::Parallel) {
            req.harness.push("codex".to_string());
            req.bin.push(bin_override("codex"));
        }
        let mut sink = StopAtOpening { begun: 0 };
        let outcome = run(
            &req,
            RunControls {
                events: Some(&mut sink),
                ..RunControls::default()
            },
        )
        .unwrap();
        assert_eq!(
            sink.begun,
            if batch { 2 } else { 1 },
            "only begun plan entries are announced"
        );
        assert_eq!(outcome.report.results.len(), if batch { 2 } else { 1 });
        for result in &outcome.report.results {
            assert_eq!(
                result.status,
                if missing {
                    Status::Skipped
                } else {
                    Status::Cancelled
                }
            );
        }
        assert!(!log.exists(), "the harness must never start");
    }
}

/// Records the `LLVM_PROFILE_FILE` each spawned harness `Command` carries — the
/// value the child receives, read off the command the run really spawns.
#[derive(Default)]
struct ProfileFileSeen(Mutex<Vec<Option<PathBuf>>>);

impl ProcessSupervisor for ProfileFileSeen {
    fn spawning(&self, command: &mut Command) {
        let seen = command
            .get_envs()
            .find(|(key, _)| *key == "LLVM_PROFILE_FILE")
            .and_then(|(_, value)| value.map(PathBuf::from));
        self.0.lock().expect("recorder mutex poisoned").push(seen);
    }
}

/// One mock killed on its deadline and one run to completion, both through
/// `profiles`; returns the profile path each child was handed. Under coverage
/// the completed child writes its profile into `profiles` on exit.
fn killed_and_completed_runs(profiles: &ProfileScratch) -> Vec<Option<PathBuf>> {
    let seen = ProfileFileSeen::default();
    let killed = RunRequest {
        timeout: Some(1),
        ..request(profiles, "claude-code", &[("MOCK_SLEEP_MS", "30000")])
    };
    let outcome = run_supervised(&killed, RunControls::default(), Some(&seen))
        .expect("the mock run is valid");
    assert_eq!(outcome.report.results[0].status, Status::Timeout);
    let completed = request(
        profiles,
        "claude-code",
        &[("MOCK_STDOUT", r#"{"result":"exited"}"#)],
    );
    let outcome = run_supervised(&completed, RunControls::default(), Some(&seen))
        .expect("the mock run is valid");
    assert_eq!(outcome.report.results[0].status, Status::Ok);
    seen.0.into_inner().expect("recorder mutex poisoned")
}

#[test]
fn a_killed_mocks_coverage_profile_lives_and_dies_with_its_fixture() {
    // #1431: the redirect that keeps a killed child's truncated profile out of
    // the coverage merge used to point at bare system temp, where nothing ever
    // removed it. Each child must be handed a path inside the fixture's own
    // scratch, and that scratch — profiles included — must be gone once the
    // fixture drops, whether the test passed or panicked.
    // `cargo llvm-cov` sets this for the test process; the mock is instrumented
    // the same way then, so the completed child really writes a profile.
    let instrumented = std::env::var_os("LLVM_PROFILE_FILE").is_some();
    let assert_owned = |profiles: &ProfileScratch, seen: &[Option<PathBuf>]| {
        assert_eq!(seen.len(), 2, "two runs, two spawns: {seen:?}");
        for path in seen {
            let path = path
                .as_deref()
                .expect("every child is handed a profile path");
            assert_eq!(
                path,
                profiles.dir().join(fixture::PROFILE_PATTERN),
                "a child's profile was sent outside its fixture's scratch"
            );
        }
        if instrumented {
            let written: Vec<_> = std::fs::read_dir(profiles.dir())
                .unwrap()
                .filter_map(Result::ok)
                .filter(|entry| entry.path().extension().is_some_and(|ext| ext == "profraw"))
                .collect();
            assert!(
                !written.is_empty(),
                "an instrumented mock wrote no profile into {}",
                profiles.dir().display()
            );
        }
    };

    let dir = {
        let profiles = ProfileScratch::new();
        let seen = killed_and_completed_runs(&profiles);
        assert_owned(&profiles, &seen);
        profiles.dir().to_path_buf()
    };
    assert!(
        !dir.exists(),
        "the fixture dropped but its profiles outlived it: {}",
        dir.display()
    );

    let panicked_in = Mutex::new(None);
    let unwound = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let profiles = ProfileScratch::new();
        *panicked_in.lock().unwrap() = Some(profiles.dir().to_path_buf());
        let seen = killed_and_completed_runs(&profiles);
        assert_owned(&profiles, &seen);
        panic!("the test this stands in for failed");
    }));
    assert!(unwound.is_err(), "the scope must have unwound");
    let dir = panicked_in
        .into_inner()
        .unwrap()
        .expect("the panicking scope made its fixture");
    assert!(
        !dir.exists(),
        "an unwinding test left its profiles behind: {}",
        dir.display()
    );
}

#[test]
fn buffered_candidates_announce_live_history_before_the_held_harness_finishes() {
    use oneharness_core::io::run::RunBegun;
    use oneharness_core::io::scratch::ScratchDir;
    struct Sink(mpsc::Sender<RunBegun>);
    impl EventSink for Sink {
        fn run_began(&mut self, begun: &RunBegun) -> SinkStep {
            self.0.send(begun.clone()).unwrap();
            SinkStep::Continue
        }
        fn event(&mut self, _: &str, _: &ActionEvent) -> SinkStep {
            panic!("a buffered sink must receive no action events");
        }
    }
    struct Held {
        openings: Mutex<mpsc::Receiver<RunBegun>>,
        seen: Mutex<Vec<(RunBegun, Vec<Value>)>>,
        release: PathBuf,
    }
    impl ProcessSupervisor for Held {
        fn spawned(&self, child: &Child) {
            // The mock cannot exit until this hook releases its exact PID.
            let begun = self
                .openings
                .lock()
                .unwrap()
                .recv_timeout(Duration::from_secs(5))
                .ok();
            if let Some(begun) = begun {
                let file = begun
                    .history_dir
                    .join(&begun.history_project)
                    .join(format!("{}.jsonl", begun.history_session));
                let lines: Vec<Value> = std::fs::read_to_string(file)
                    .unwrap()
                    .lines()
                    .map(|line| serde_json::from_str(line).unwrap())
                    .collect();
                self.seen.lock().unwrap().push((begun, lines));
            }
            use std::io::Write;
            writeln!(
                std::fs::OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(&self.release)
                    .unwrap(),
                "{}",
                child.id()
            )
            .unwrap();
        }
    }
    let profiles = ProfileScratch::new();
    for (fallback, run_mode) in [
        (false, None),
        (false, Some(RunMode::Parallel)),
        (true, None),
    ] {
        let store = ScratchDir::new("buffered-live-begun").unwrap();
        let release = store.join("release");
        let req = RunRequest {
            run_mode,
            stream: Some(false),
            history: Some(true),
            history_dir: Some(store.join("history")),
            model: if fallback {
                vec!["bad-model".into(), "good-model".into()]
            } else {
                vec![]
            },
            ..request(
                &profiles,
                "claude-code",
                &[
                    ("MOCK_HOLD_FILE", &release.display().to_string()),
                    ("MOCK_FAIL_IF_MODEL", "bad-model"),
                    ("MOCK_STDOUT", r#"{"result":"finished"}"#),
                ],
            )
        };
        let (sender, receiver) = mpsc::channel();
        let mut sink = Sink(sender);
        let held = Held {
            openings: Mutex::new(receiver),
            seen: Mutex::new(Vec::new()),
            release,
        };
        let outcome = run_supervised(
            &req,
            RunControls {
                events: Some(&mut sink),
                ..RunControls::default()
            },
            Some(&held),
        )
        .unwrap();
        assert!(!outcome.streamed);
        assert_eq!(outcome.exit_code, 0);
        assert_eq!(
            outcome.report.results.last().unwrap().text.as_deref(),
            Some("finished")
        );
        let seen = held.seen.lock().unwrap();
        assert_eq!(seen.len(), if fallback { 2 } else { 1 });
        for (begun, lines) in seen.iter() {
            let opening = lines
                .iter()
                .find(|line| {
                    line["type"] == "run-started"
                        && line["history_id"] == begun.history_id.to_string()
                })
                .unwrap();
            assert_eq!(opening["harness_id"], begun.harness_id.as_str());
            assert!(!lines
                .iter()
                .any(|line| line["type"] == "run"
                    && line["history_id"] == begun.history_id.to_string()));
        }
        if fallback {
            assert_ne!(seen[0].0.history_id, seen[1].0.history_id);
        }
        assert_eq!(
            outcome.report.history_file.as_deref(),
            Some(
                seen[0]
                    .0
                    .history_dir
                    .join(&seen[0].0.history_project)
                    .join(format!("{}.jsonl", seen[0].0.history_session))
                    .to_str()
                    .unwrap()
            )
        );
    }
}

// capability: run
#[test]
fn required_skills_are_found_and_refused_the_same_way_through_an_in_process_request() {
    use oneharness_core::errors::OneharnessError;
    use oneharness_core::io::scratch::ScratchDir;
    use oneharness_core::skills::{locate, SkillLookupError};

    let profiles = ProfileScratch::new();
    let scratch = ScratchDir::new("library-required-skills").unwrap();
    let skill = |at: &std::path::Path, root: &str, name: &str| {
        let dir = at.join(root).join(name);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("SKILL.md"), format!("{root} {name}\n")).unwrap();
        dir.join("SKILL.md")
    };
    // A skill above the repository root is outside it.
    skill(&scratch, ".agents/skills", "outside");
    let repo = scratch.join("repo");
    let cwd = repo.join("pkg");
    std::fs::create_dir_all(repo.join(".git")).unwrap();
    std::fs::create_dir_all(&cwd).unwrap();
    let preferred = skill(&repo, ".agents/skills", "deploy");
    skill(&repo, ".claude/skills", "deploy");

    let mut request = request(&profiles, "codex", &[]);
    request.cwd = Some(cwd.clone());
    request.session_dir = Some(scratch.join("store"));
    request.required_skills = vec!["deploy".to_string()];
    let outcome = run(&request, RunControls::default()).expect("a valid hermetic run");
    let delivered = &outcome.report.results[0].skills;
    assert_eq!(delivered.len(), 1, "{delivered:?}");
    assert_eq!(delivered[0].name, "deploy");
    // Compared as paths: on Windows the fixture's `.agents/skills` keeps its
    // `/` while the reported path is spelled with `\` throughout.
    assert_eq!(std::path::Path::new(&delivered[0].skill_md), preferred);
    assert_eq!(delivered[0].delivery, "prompt");
    assert_eq!(delivered[0].sha256, locate(&cwd, "deploy").unwrap().sha256);

    request.required_skills = vec!["outside".to_string()];
    match run(&request, RunControls::default()) {
        Err(OneharnessError::RequiredSkill {
            source: SkillLookupError::NotFound { name, searched },
        }) => {
            assert_eq!(name, "outside");
            assert_eq!(searched.len(), 4, "{searched:?}");
            assert!(
                searched.iter().all(|p| p.starts_with(&repo)),
                "{searched:?}"
            );
        }
        Err(other) => panic!("expected the skill to be refused as not found: {other}"),
        Ok(_) => panic!("a skill outside the repository root was delivered"),
    }

    request.required_skills = vec!["Deploy".to_string()];
    assert!(matches!(
        run(&request, RunControls::default()),
        Err(OneharnessError::RequiredSkill {
            source: SkillLookupError::InvalidName { .. }
        })
    ));
}

// capability: run
#[test]
fn locate_takes_the_nearest_skill_and_bounds_its_climb_at_the_repository_root() {
    use oneharness_core::io::scratch::ScratchDir;
    use oneharness_core::skills::{locate, SkillLookupError};

    let scratch = ScratchDir::new("library-locate").unwrap();
    let skill = |at: &std::path::Path, root: &str, name: &str| {
        let dir = at.join(root).join(name);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("SKILL.md"), format!("{} {name}\n", at.display())).unwrap();
        dir
    };

    // A worktree's `.git` is a file, and it bounds the climb like a directory.
    let worktree = scratch.join("worktree");
    let inner = worktree.join("pkg/inner");
    std::fs::create_dir_all(&inner).unwrap();
    std::fs::write(worktree.join(".git"), "gitdir: /elsewhere\n").unwrap();
    skill(&scratch, ".agents/skills", "above");
    skill(&worktree, ".agents/skills", "deploy");
    // The nearest directory wins, even over the preferred root further up.
    let nearest = skill(&worktree.join("pkg"), ".claude/skills", "deploy");
    let found = locate(&inner, "deploy").unwrap();
    assert_eq!(found.dir, nearest);
    assert_eq!(found.skill_md, nearest.join("SKILL.md"));
    assert!(matches!(
        locate(&inner, "above"),
        Err(SkillLookupError::NotFound { .. })
    ));

    // A `SKILL.md` that is not a regular file is passed over, and the search
    // goes on to the next candidate.
    let odd = worktree.join("pkg/inner/.agents/skills/deploy/SKILL.md");
    std::fs::create_dir_all(&odd).unwrap();
    assert_eq!(locate(&inner, "deploy").unwrap().dir, nearest);

    // With no `.git` anywhere above, only the start directory is searched.
    let loose = scratch.join("loose/sub");
    std::fs::create_dir_all(&loose).unwrap();
    skill(&scratch.join("loose"), ".agents/skills", "parent");
    match locate(&loose, "parent") {
        Err(SkillLookupError::NotFound { searched, .. }) => assert_eq!(
            searched,
            vec![
                loose.join(".agents/skills/parent/SKILL.md"),
                loose.join(".claude/skills/parent/SKILL.md"),
            ]
        ),
        other => panic!("expected only the start directory searched: {other:?}"),
    }

    // A skill directory that is a symlink is followed, and reported at the
    // path it was found under.
    #[cfg(unix)]
    {
        let linked = scratch.join("linked");
        std::fs::create_dir_all(linked.join(".git")).unwrap();
        std::fs::create_dir_all(linked.join(".agents/skills")).unwrap();
        let real = linked.join("real-skills/shared");
        std::fs::create_dir_all(&real).unwrap();
        std::fs::write(real.join("SKILL.md"), "real\n").unwrap();
        std::os::unix::fs::symlink(&real, linked.join(".agents/skills/shared")).unwrap();
        let found = locate(&linked, "shared").unwrap();
        assert_eq!(
            found.skill_md,
            linked.join(".agents/skills/shared/SKILL.md")
        );
        assert_eq!(found.sha256.len(), 64, "{found:?}");
    }

    // A relative start is resolved against the current directory, and what
    // comes back is absolute.
    #[cfg(unix)]
    {
        let here = std::env::current_dir().unwrap();
        let up = "../".repeat(here.components().count() - 1);
        let relative = std::path::PathBuf::from(format!(
            "{up}{}",
            inner.strip_prefix("/").unwrap().display()
        ));
        assert!(relative.is_relative());
        let found = locate(&relative, "deploy").unwrap();
        assert!(found.skill_md.is_absolute(), "{found:?}");
        assert!(found.dir.is_absolute(), "{found:?}");
    }
}
