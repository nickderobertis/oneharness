//! End-to-end journeys for the `files_changed` events a recorded run adds: what
//! a turn changed under its working directory, however it changed it.
//!
//! Each drives the real `oneharness run` over real files and a real git, with
//! the mock harness playing a scripted turn (`MOCK_TURN_STEPS`) in place of the
//! model: it says the lines the harness would print, runs the shell scripts a
//! tool would run, and waits for oneharness's own sign that a snapshot was
//! taken before it changes anything more, never for a length of time.
#![cfg(unix)]

use std::io::{BufRead as _, BufReader};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use oneharness_core::domain::config::FileConfig;
use oneharness_core::domain::events::ActionEvent;
use oneharness_core::domain::file_changes::{
    FilesChanged, Omitted, Unavailable, MAX_EVENT_DIFF_BYTES, MAX_SESSION_DIFF_BYTES,
    MAX_UNTRACKED_BYTES, MAX_UNTRACKED_FILES,
};
use oneharness_core::domain::recorded::ToolCallId;
use oneharness_core::io::confidentiality::{Domain, LiveArea};
use oneharness_core::io::scratch::ScratchDir;
use oneharness_core::io::server_pool::{pid_alive, Pid};
use serde_json::{json, Value};

#[path = "../../../tests/profile-scratch/profile_scratch.rs"]
mod profile_scratch;
use profile_scratch::ProfileScratch;

/// What every scripted turn answers, so a test can tell the turn's own result
/// is the one the harness gave.
const ANSWER: &str = "the turn's own answer";

const SNAPSHOT_DIR: &str = "oneharness-file-changes-";

fn workspace_bin(name: &str) -> PathBuf {
    let test = std::env::current_exe().expect("test executable path");
    let profile = test.parent().and_then(Path::parent).expect("target/<p>");
    let path = profile.join(name);
    assert!(
        path.is_file(),
        "{} is not built; run this suite through its Nx target (`just e2e`)",
        path.display()
    );
    path
}

// llmlint: ignore-block[e2e_not_mocked] The deterministic gate cannot run the paid, authenticated CLIs, so the repository's mock harness stands in for each harness's process alone, at the existing `--bin` seam. The built `oneharness`, git, the files changed and the history they are recorded in are all real.
fn harness_bin(id: &str) -> String {
    format!(
        "{id}={}",
        workspace_bin("oneharness-mock-harness").display()
    )
}
// llmlint: ignore-end[e2e_not_mocked]

/// Which harness, driven which way, takes the turn.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Driver {
    Claude,
    CodexExec,
    /// Codex over its app-server, as `--control` drives it.
    CodexControlled,
    /// OpenCode over its HTTP server, as `--control` drives it.
    OpenCodeHttp,
}

impl Driver {
    fn harness(self) -> &'static str {
        match self {
            Self::Claude => "claude-code",
            Self::CodexExec | Self::CodexControlled => "codex",
            Self::OpenCodeHttp => "opencode",
        }
    }

    fn controlled(self) -> bool {
        matches!(self, Self::CodexControlled | Self::OpenCodeHttp)
    }

    /// The lines that open the turn.
    fn opening(self) -> Vec<Value> {
        match self {
            Self::CodexExec => vec![
                json!({"type": "thread.started", "thread_id": "0199a213-81c0-7800-8aa1-bbab2a035a53"}),
                json!({"type": "turn.started"}),
            ],
            _ => Vec::new(),
        }
    }

    /// The line that says tool call `id` began: an edit, or a shell command.
    fn call_begins(self, id: &str, edit: bool) -> Value {
        match self {
            Self::Claude => {
                let (name, input) = if edit {
                    ("Edit", json!({"file_path": "a.txt"}))
                } else {
                    ("Bash", json!({"command": "sh work.sh"}))
                };
                json!({"type": "assistant", "message": {"content": [
                    {"type": "tool_use", "id": id, "name": name, "input": input}]}})
            }
            Self::CodexExec if edit => json!({"type": "item.started", "item": {"id": id,
                "type": "file_change", "changes": [{"path": "a.txt", "kind": "update"}],
                "status": "in_progress"}}),
            Self::CodexExec => json!({"type": "item.started", "item": {"id": id,
                "type": "command_execution", "command": "sh work.sh", "aggregated_output": "",
                "exit_code": null, "status": "in_progress"}}),
            Self::CodexControlled if edit => json!({"method": "item/started", "params": {"item":
                {"type": "fileChange", "id": id, "changes": [], "status": "inProgress"}}}),
            Self::CodexControlled => json!({"method": "item/started", "params": {"item":
                {"type": "commandExecution", "id": id, "command": "sh work.sh",
                 "status": "inProgress"}}}),
            // The HTTP server's stream shows no call.
            Self::OpenCodeHttp => json!({"type": "session.next.tool.called", "data": {}}),
        }
    }

    fn call_ends(self, id: &str, edit: bool) -> Value {
        match self {
            Self::Claude => json!({"type": "user", "message": {"content": [
                {"type": "tool_result", "tool_use_id": id, "content": "ok"}]}}),
            Self::CodexExec if edit => json!({"type": "item.completed", "item": {"id": id,
                "type": "file_change", "changes": [{"path": "a.txt", "kind": "update"}],
                "status": "completed"}}),
            Self::CodexExec => json!({"type": "item.completed", "item": {"id": id,
                "type": "command_execution", "command": "sh work.sh", "aggregated_output": "ok",
                "exit_code": 0, "status": "completed"}}),
            Self::CodexControlled if edit => json!({"method": "item/completed", "params": {"item":
                {"type": "fileChange", "id": id, "changes": [], "status": "completed"}}}),
            Self::CodexControlled => json!({"method": "item/completed", "params": {"item":
                {"type": "commandExecution", "id": id, "command": "sh work.sh",
                 "aggregatedOutput": "ok", "exitCode": 0, "status": "completed"}}}),
            Self::OpenCodeHttp => json!({"type": "session.next.tool.success", "data": {}}),
        }
    }

    /// The lines that answer and end the turn.
    fn closing(self) -> Vec<Value> {
        match self {
            Self::Claude => vec![
                json!({"type": "result", "subtype": "success", "is_error": false, "result": ANSWER}),
            ],
            Self::CodexExec => vec![
                json!({"type": "item.completed", "item": {"id": "m1", "type": "agent_message", "text": ANSWER}}),
                json!({"type": "turn.completed"}),
            ],
            Self::CodexControlled => vec![
                json!({"method": "item/agentMessage/delta", "params": {"itemId": "m1", "delta": ANSWER}}),
                json!({"method": "item/completed", "params": {"item":
                {"type": "agentMessage", "id": "m1", "text": ANSWER}}}),
            ],
            Self::OpenCodeHttp => {
                vec![json!({"type": "session.next.text.ended", "data": {"text": ANSWER}})]
            }
        }
    }
}

/// One test's working directory, temporary directory and history store.
struct World {
    dir: ScratchDir,
}

impl World {
    /// A git repository holding `a.txt` (three lines), `old.txt` (ten) and
    /// `gone.txt` (two), committed.
    fn new(tag: &str) -> Self {
        let world = Self::outside_git(tag);
        world.sh("printf 'one\\ntwo\\nthree\\n' > a.txt
            for n in 1 2 3 4 5 6 7 8 9 10; do echo \"line $n of old\"; done > old.txt
            printf 'gone 1\\ngone 2\\n' > gone.txt
            git init -q -b main .
            git config user.name tester
            git config user.email tester@example.com
            git add -A
            git commit -qm first");
        world
    }

    /// An empty working directory in no repository.
    fn outside_git(tag: &str) -> Self {
        // Under /tmp: a control socket's path has to stay short.
        let dir = ScratchDir::under(
            &oneharness_e2e::short_temp_root(),
            &format!("changes-{tag}"),
        )
        .unwrap();
        for sub in [
            "work", "tmp", "history", "sessions", "state", "codex", "mock",
        ] {
            std::fs::create_dir(dir.join(sub)).unwrap();
        }
        Self { dir }
    }

    fn path(&self, relative: &str) -> PathBuf {
        self.dir.join(relative)
    }

    fn work(&self) -> PathBuf {
        self.path("work")
    }

    /// Run `script` in the working directory, away from the machine's own git
    /// configuration, and return what it printed.
    fn sh(&self, script: &str) -> String {
        let output = in_no_ones_git(Command::new("sh").args(["-ec", script]))
            .current_dir(self.work())
            .output()
            .unwrap();
        assert!(output.status.success(), "`{script}`: {output:?}");
        String::from_utf8_lossy(&output.stdout).into_owned()
    }

    fn turn(&self, driver: Driver) -> Turn<'_> {
        let mut turn = Turn {
            world: self,
            driver,
            steps: Vec::new(),
            streams: true,
            captures: true,
            cwd: self.work(),
            taken: 0,
            envs: Vec::new(),
            agent_env: Vec::new(),
            config: String::new(),
            args: Vec::new(),
            overloaded: false,
            later: Vec::new(),
        };
        for line in driver.opening() {
            turn.steps.push(json!({"say": line}));
        }
        turn
    }

    /// Every snapshot directory there is now.
    fn snapshot_dirs(&self) -> Vec<PathBuf> {
        snapshot_dirs_in(&self.path("tmp"))
    }
}

fn snapshot_dirs_in(dir: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| {
            entry
                .file_name()
                .to_string_lossy()
                .starts_with(SNAPSHOT_DIR)
        })
        .map(|entry| entry.path())
        .collect()
}

/// `command` reading no git configuration but the repository's, and making each
/// commit at one fixed time, so the same work gives the same objects.
fn in_no_ones_git(command: &mut Command) -> &mut Command {
    command
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_AUTHOR_DATE", "2026-01-02T03:04:05Z")
        .env("GIT_COMMITTER_DATE", "2026-01-02T03:04:05Z")
}

/// A turn being scripted.
struct Turn<'w> {
    world: &'w World,
    driver: Driver,
    steps: Vec<Value>,
    streams: bool,
    captures: bool,
    /// The turn's working directory.
    cwd: PathBuf,
    /// How many snapshots the script has waited for.
    taken: usize,
    envs: Vec<(String, String)>,
    agent_env: Vec<String>,
    /// What the config file says beside turning history on.
    config: String,
    args: Vec<String>,
    /// The provider refuses the turn as overloaded instead of answering it.
    overloaded: bool,
    /// The turns the harness's later processes take, in the order they start.
    later: Vec<Vec<Value>>,
}

impl Turn<'_> {
    /// The run does not stream, so its changes come as one event.
    fn buffered(mut self) -> Self {
        self.streams = false;
        self
    }

    /// The run records no file changes, as its config file says.
    fn uncaptured(self) -> Self {
        self.set_to(false).config("history_file_changes = false\n")
    }

    /// Whether the script may wait for snapshots, whatever turned them on or off.
    fn set_to(mut self, captures: bool) -> Self {
        self.captures = captures;
        self
    }

    fn config(mut self, text: &str) -> Self {
        self.config.push_str(text);
        self
    }

    fn arg(mut self, arg: &str) -> Self {
        self.args.push(arg.to_string());
        self
    }

    /// The harness's next process takes `turn`: a retry's, or another prompt's.
    fn then(mut self, turn: Turn<'_>) -> Self {
        self.later.push(turn.steps());
        self
    }

    /// Every step of the turn, its end included.
    fn steps(&self) -> Vec<Value> {
        let closing = if self.overloaded {
            vec![json!({"type": "turn.failed", "error": {"codex_error_info": "server_overloaded"}})]
        } else {
            self.driver.closing()
        };
        let closing = closing.into_iter().map(|line| json!({"say": line}));
        self.steps.iter().cloned().chain(closing).collect()
    }

    fn env(mut self, name: &str, value: &str) -> Self {
        self.envs.push((name.to_string(), value.to_string()));
        self
    }

    /// Run `script` in the working directory once the snapshot before it has
    /// been taken.
    fn sh(mut self, script: &str) -> Self {
        if self.taken == 0 {
            self = self.snapshot_taken();
        }
        let work = self.world.work();
        self.steps.push(json!({
            "sh": format!("cd '{}'\n{script}", work.display())
        }));
        self
    }

    /// Wait until oneharness has taken one more snapshot.
    fn snapshot_taken(mut self) -> Self {
        self.taken += 1;
        if self.captures {
            self.steps.push(json!({"snapshots":
                {"under": self.world.path("tmp"), "reach": self.taken}}));
        }
        self
    }

    fn begins(mut self, id: &str) -> Self {
        if self.taken == 0 {
            self = self.snapshot_taken();
        }
        let line = self.driver.call_begins(id, id.starts_with("edit"));
        self.steps.push(json!({"say": line}));
        self
    }

    fn ends(mut self, id: &str) -> Self {
        let line = self.driver.call_ends(id, id.starts_with("edit"));
        self.steps.push(json!({"say": line}));
        self
    }

    /// One whole tool call that runs `script`, alone in its window.
    fn call(self, id: &str, script: &str) -> Self {
        let divided = self.streams;
        let turn = self.begins(id).sh(script).ends(id);
        if divided {
            turn.snapshot_taken()
        } else {
            turn
        }
    }

    fn spawn(self) -> Running {
        let world = self.world;
        let steps = self.steps();
        static TURNS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let turn = TURNS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let script = world.path(&format!("turn-{turn}.json"));
        std::fs::write(&script, serde_json::to_vec(&steps).unwrap()).unwrap();
        let config = world.path(&format!("turn-{turn}.toml"));
        std::fs::write(&config, format!("history = true\n{}", self.config)).unwrap();

        let profiles = ProfileScratch::new();
        let mut command = Command::new(workspace_bin("oneharness"));
        for (name, _) in std::env::vars_os() {
            let shown = name.to_string_lossy();
            if shown.starts_with("ONEHARNESS_") || shown.starts_with("MOCK_") {
                command.env_remove(&name);
            }
        }
        let history = world.path(&format!("history/{turn}"));
        command
            .args(["run", "--harness", self.driver.harness(), "--prompt", "go"])
            .args(["--bin", &harness_bin(self.driver.harness())])
            .args(["--mode", "bypass", "--format", "json", "--events"])
            .args(["--timeout", "120", "--env", profiles.as_str()])
            .arg("--config")
            .arg(&config)
            .arg("--history-dir")
            .arg(&history)
            .arg("--cwd")
            .arg(&self.cwd);
        if self.streams {
            command.arg("--stream");
        }
        if self.driver.controlled() {
            command
                .args(["--control", "--session", &format!("s{turn}")])
                .arg("--session-dir")
                .arg(world.path("sessions"));
        }
        for assignment in &self.agent_env {
            command.args(["--env", assignment]);
        }
        command.args(&self.args);
        in_no_ones_git(&mut command)
            .env("TMPDIR", world.path("tmp"))
            .env("XDG_STATE_HOME", world.path("state"))
            .env("CODEX_HOME", world.path("codex"))
            .env("CODEX_MOCK_DIR", world.path("mock"))
            .env("ONEHARNESS_INTERNAL_APP_SERVER_LINGER_MS", "300")
            .env("MOCK_PRESERVE_STDOUT", "1")
            .env("MOCK_TURN_STEPS", &script);
        if !self.later.is_empty() {
            command.env(
                "MOCK_ATTEMPT_FILE",
                world.path(&format!("processes-{turn}")),
            );
        }
        for (n, later) in self.later.iter().enumerate() {
            let script = world.path(&format!("turn-{turn}-{n}.json"));
            std::fs::write(&script, serde_json::to_vec(later).unwrap()).unwrap();
            command.env(format!("MOCK_TURN_STEPS_{}", n + 2), &script);
        }
        if self.driver == Driver::OpenCodeHttp {
            command.env("MOCK_HTTP_CONTROL_LOG", world.path("http.log"));
        }
        for (name, value) in &self.envs {
            command.env(name, value);
        }
        let child = command
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("spawn oneharness");
        Running {
            child,
            history,
            state: world.path("state"),
            streams: self.streams,
            started: Instant::now(),
            _profiles: profiles,
        }
    }

    fn run(self) -> Ran {
        self.spawn().finish()
    }
}

struct Running {
    child: Child,
    history: PathBuf,
    state: PathBuf,
    streams: bool,
    started: Instant,
    _profiles: ProfileScratch,
}

impl Running {
    fn finish(self) -> Ran {
        let output = self.child.wait_with_output().unwrap();
        let took = self.started.elapsed();
        let stdout = String::from_utf8(output.stdout).unwrap();
        let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
        assert!(output.status.success(), "{stdout}\n{stderr}");
        // A server a controlled turn left warm stops on its own; the scratch
        // directory it lives in goes after it.
        wait_until("the warm server to stop", || !a_server_runs(&self.state));
        let lines: Vec<Value> = stdout
            .lines()
            .filter_map(|line| serde_json::from_str(line).ok())
            .collect();
        let (live, report) = if self.streams {
            let live = lines
                .iter()
                .filter(|line| line["type"] == "event")
                .map(|line| line["event"].clone())
                .collect();
            let end = lines.last().unwrap();
            assert_eq!(end["type"], "result", "{stdout}");
            (live, end["report"].clone())
        } else {
            (Vec::new(), serde_json::from_str(&stdout).unwrap())
        };
        let session = PathBuf::from(report["history_file"].as_str().unwrap());
        assert!(
            session.starts_with(self.history.canonicalize().unwrap())
                || session.starts_with(&self.history),
            "{}",
            session.display()
        );
        Ran {
            stdout,
            stderr,
            store: self.history,
            history: std::fs::read_to_string(session).unwrap(),
            streams: self.streams,
            live,
            report,
            took,
        }
    }
}

/// Whether a server recorded under `state` still runs.
fn a_server_runs(state: &Path) -> bool {
    std::fs::read_dir(state.join("oneharness/servers"))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| std::fs::read(entry.path().join("server.json")).ok())
        .filter_map(|record| serde_json::from_slice::<Value>(&record).ok())
        .filter_map(|record| u32::try_from(record["pid"].as_u64()?).ok())
        .filter_map(|pid| Pid::new(pid).ok())
        .any(pid_alive)
}

fn wait_until(what: &str, mut done: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(60);
    while !done() {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// A finished run, as each of its readers saw it.
struct Ran {
    stdout: String,
    stderr: String,
    /// The history directory, and the one session file in it, whole.
    store: PathBuf,
    history: String,
    streams: bool,
    /// The events streamed while the turn ran.
    live: Vec<Value>,
    report: Value,
    took: Duration,
}

/// One recorded change.
#[derive(Debug, Clone)]
struct Change {
    summary: FilesChanged,
    diff: Option<String>,
    event: Value,
}

impl Change {
    /// Each file as `status path +added -removed`, a rename as `old => new`.
    fn files(&self) -> Vec<String> {
        self.summary
            .files
            .iter()
            .map(|file| {
                let path = match file.status.old_path() {
                    Some(old) => format!("{old} => {}", file.path),
                    None => file.path.to_string(),
                };
                let counts = file.lines.map_or_else(
                    || "+? -?".to_string(),
                    |lines| format!("+{} -{}", lines.added, lines.removed),
                );
                format!("{} {path} {counts}", file.status.as_str())
            })
            .collect()
    }

    /// The calls that were open in the window.
    fn calls(&self) -> Vec<&str> {
        let ids = self.summary.tool_call_ids.iter();
        ids.map(ToolCallId::as_str).collect()
    }

    fn diff(&self) -> &str {
        self.diff.as_deref().unwrap_or_default()
    }
}

/// The changes among `events`.
fn changes_in(events: &[Value]) -> Vec<Change> {
    events
        .iter()
        .filter(|event| event["kind"] == "files_changed")
        .map(|event| {
            let read: ActionEvent = serde_json::from_value(event.clone()).unwrap();
            let summary = FilesChanged::of(&read).expect("a readable summary");
            assert!(event["started_at"].is_string() && event["finished_at"].is_string());
            assert!(event["started_at"].as_str() <= event["finished_at"].as_str());
            Change {
                summary,
                diff: read.output,
                event: event.clone(),
            }
        })
        .collect()
}

/// `events` as every reader sees them: a call's times are only in the report,
/// read once it has ended; a change is the same everywhere.
fn one_numbering(events: &[Value]) -> Vec<Value> {
    events
        .iter()
        .map(|event| {
            if event["kind"] == "files_changed" {
                event.clone()
            } else {
                json!([event["index"], event["kind"], event["tool_call_id"]])
            }
        })
        .collect()
}

impl Ran {
    /// The `files_changed` events, once the run is seen to be otherwise the one
    /// the harness gave, and every reader to have seen each event under the
    /// same number.
    fn changes(&self) -> Vec<Change> {
        self.changes_of(0)
    }

    /// [`Self::changes`], of the run's result at `at`.
    fn changes_of(&self, at: usize) -> Vec<Change> {
        let result = &self.report["results"][at];
        assert_eq!(result["status"], "ok", "{result:#}\n{}", self.stderr);
        assert_eq!(result["text"], ANSWER, "{result:#}");
        let (_, recorded) = self.recorded(at);
        if self.streams {
            assert_eq!(
                self.live, recorded,
                "the live stream and the history differ"
            );
        }
        changes_in(&recorded)
    }

    /// The history record of the run's result at `at`, and the events under it:
    /// the ones the report gives that result, by the same numbers.
    fn recorded(&self, at: usize) -> (Value, Vec<Value>) {
        let result = &self.report["results"][at];
        let reported = result["events"].as_array().cloned().unwrap_or_default();
        for (index, event) in reported.iter().enumerate() {
            assert_eq!(event["index"], index, "{reported:#?}");
        }
        let lines = json_lines(&self.history);
        let mut runs = lines.iter().filter(|line| line["type"] == "run-started");
        let run = runs.nth(at).expect("a run of its own in history").clone();
        let recorded: Vec<Value> = lines
            .iter()
            .filter(|line| line["type"] == "event" && line["run_id"] == run["history_id"])
            .map(|line| line["event"].clone())
            .collect();
        assert_eq!(
            one_numbering(&recorded),
            one_numbering(&reported),
            "the history and the report differ"
        );
        (run, recorded)
    }

    fn only_change(&self) -> Change {
        let mut changes = self.changes();
        assert_eq!(changes.len(), 1, "{changes:#?}\n{}", self.stderr);
        changes.remove(0)
    }
}

/// Apply every diff of `changes` in turn to the repository's first commit: the
/// tree that gives, which is the working directory's own when they say all that
/// changed.
fn replayed(world: &World, changes: &[Change]) -> String {
    let copy = world.path("replayed");
    world.sh(&format!(
        "git worktree add -q --detach '{}' main",
        copy.display()
    ));
    for (n, change) in changes.iter().enumerate() {
        let patch = world.path(&format!("{n}.patch"));
        std::fs::write(&patch, change.diff()).unwrap();
        world.sh(&format!(
            "cd '{}' && git apply --index '{}'",
            copy.display(),
            patch.display()
        ));
    }
    world.sh(&format!("cd '{}' && git write-tree", copy.display()))
}

/// The tree the working directory is, written away from its own index.
fn tree(world: &World) -> String {
    world.sh("export GIT_INDEX_FILE=\"$PWD/../compared-index\"; git add -A; git write-tree")
}

/// The work every harness's turn does: an edit, a shell command, a script that
/// creates, deletes and renames, and a change no call made.
fn varied_work(turn: Turn<'_>) -> Turn<'_> {
    turn.call("edit-1", "echo four >> a.txt")
        .call(
            "shell-2",
            "sed 1d a.txt > a2; mv a2 a.txt; printf 'x\\ny\\n' > made.txt",
        )
        .call(
            "script-3",
            "echo fresh > fresh.txt; rm gone.txt; mv old.txt new.txt; echo tail >> new.txt",
        )
        .sh("mkdir -p sub; echo between > sub/between.txt")
}

fn each_way_a_turn_changes_files_is_recorded(tag: &str, driver: Driver) {
    let world = World::new(tag);
    let ran = varied_work(world.turn(driver)).run();
    let changes = ran.changes();
    let seen: Vec<_> = changes
        .iter()
        .map(|change| (change.files(), change.calls()))
        .collect();
    let words = |words: &[&str]| {
        words
            .iter()
            .map(|word| word.to_string())
            .collect::<Vec<_>>()
    };
    assert_eq!(
        seen,
        [
            (words(&["modified a.txt +1 -0"]), vec!["edit-1"]),
            (
                words(&["modified a.txt +0 -1", "added made.txt +2 -0"]),
                vec!["shell-2"]
            ),
            (
                words(&[
                    "added fresh.txt +1 -0",
                    "deleted gone.txt +0 -2",
                    "renamed old.txt => new.txt +1 -0"
                ]),
                vec!["script-3"]
            ),
            (words(&["added sub/between.txt +1 -0"]), vec![]),
        ],
        "{driver:?}: {changes:#?}"
    );
    assert_eq!(changes[2].summary.files_total, 3);
    assert_eq!(
        (changes[2].summary.added, changes[2].summary.removed),
        (2, 2)
    );
    assert!(changes[0].diff().contains("\n+four\n"), "{changes:#?}");
    assert_eq!(replayed(&world, &changes), tree(&world), "{changes:#?}");
    assert_eq!(world.snapshot_dirs(), Vec::<PathBuf>::new());
}

#[test]
fn a_claude_code_turn_records_every_change_however_it_was_made() {
    each_way_a_turn_changes_files_is_recorded("claude", Driver::Claude);
}

#[test]
fn a_codex_exec_turn_records_every_change_however_it_was_made() {
    each_way_a_turn_changes_files_is_recorded("codex", Driver::CodexExec);
}

#[test]
fn a_controlled_codex_turn_records_every_change_however_it_was_made() {
    each_way_a_turn_changes_files_is_recorded("ctl", Driver::CodexControlled);
}

/// The one event of a turn that showed no call times, checked whole.
fn the_whole_turn_is_one_event(tag: &str, turn: impl FnOnce(&World) -> Turn<'_>) {
    let world = World::new(tag);
    let ran = varied_work(turn(&world)).run();
    let change = ran.only_change();
    assert_eq!(
        change.files(),
        [
            "modified a.txt +1 -1",
            "added fresh.txt +1 -0",
            "deleted gone.txt +0 -2",
            "added made.txt +2 -0",
            "renamed old.txt => new.txt +1 -0",
            "added sub/between.txt +1 -0",
        ]
    );
    assert_eq!(change.calls(), Vec::<&str>::new());
    assert_eq!(replayed(&world, &[change]), tree(&world));
    assert_eq!(world.snapshot_dirs(), Vec::<PathBuf>::new());
}

#[test]
fn a_run_without_streaming_records_the_same_changes_as_one_event() {
    for (tag, driver) in [
        ("claude-whole", Driver::Claude),
        ("codex-whole", Driver::CodexExec),
        ("ctl-whole", Driver::CodexControlled),
    ] {
        the_whole_turn_is_one_event(tag, |world| world.turn(driver).buffered());
    }
}

#[test]
fn a_turn_driven_over_http_records_its_changes_as_one_event() {
    // Such a turn has no line-by-line output, so `--stream` is refused for it.
    the_whole_turn_is_one_event("http", |world| world.turn(Driver::OpenCodeHttp).buffered());
}

#[test]
fn overlapping_calls_are_all_named_by_the_event_of_the_window_they_were_open_in() {
    let world = World::new("overlap");
    let ran = world
        .turn(Driver::Claude)
        .begins("a")
        .sh("echo a >> a.txt")
        .begins("b")
        .sh("echo b > b.txt")
        .ends("a")
        .snapshot_taken()
        .sh("echo more >> b.txt")
        .ends("b")
        .snapshot_taken()
        // Three calls that end before one snapshot could answer the first.
        .begins("c")
        .begins("d")
        .begins("e")
        .sh("echo c > c.txt; echo d > d.txt; echo e > e.txt")
        .ends("c")
        .ends("d")
        .ends("e")
        .run();
    let changes = ran.changes();
    let seen: Vec<_> = changes
        .iter()
        .map(|change| (change.files(), change.calls().join(" ")))
        .collect();
    assert_eq!(
        seen,
        [
            (
                vec![
                    "modified a.txt +1 -0".to_string(),
                    "added b.txt +1 -0".to_string()
                ],
                "a b".to_string()
            ),
            (vec!["modified b.txt +1 -0".to_string()], "b".to_string()),
            (
                ["c", "d", "e"]
                    .map(|name| format!("added {name}.txt +1 -0"))
                    .to_vec(),
                "c d e".to_string()
            ),
        ]
    );
    assert_eq!(replayed(&world, &changes), tree(&world));
}

/// Everything under the repository's own directory but the index, whose file
/// times differ between two copies, byte for byte; and what git reports.
fn git_state(world: &World) -> String {
    let files = world.sh(
        "cd .git; find . -type f ! -name index | LC_ALL=C sort | while read -r file; do
            printf '%s ' \"$file\"; git hash-object --no-filters \"$file\"; done",
    );
    let reported = world.sh(
        "git status --porcelain=v2 --branch; git ls-files --stage; git for-each-ref;
         git stash list; git fsck --no-progress 2>&1; cat a.txt staged.txt loose.txt",
    );
    format!("{files}\n{reported}")
}

#[test]
fn the_repository_is_left_as_the_same_turn_leaves_it_with_capture_off() {
    let mut states = Vec::new();
    for (tag, captured) in [("git-on", true), ("git-off", false)] {
        let world = World::new(tag);
        world.sh("echo stashed >> a.txt; git stash -q
             echo staged > staged.txt; git add staged.txt; echo unstaged >> staged.txt
             echo unstaged >> a.txt; echo loose > loose.txt; git branch other");
        let turn = world.turn(Driver::Claude);
        let turn = if captured { turn } else { turn.uncaptured() };
        let ran = turn
            .call("commit", "git commit -qm second")
            .call(
                "checkout",
                "git checkout -q other 2>/dev/null || true; git checkout -q -b third",
            )
            .call(
                "locked",
                "touch .git/index.lock; echo while-locked >> loose.txt",
            )
            .call("unlocked", "rm .git/index.lock; git add loose.txt")
            .run();
        let changes = ran.changes();
        if captured {
            let files: Vec<_> = changes.iter().flat_map(Change::files).collect();
            assert_eq!(files, ["modified loose.txt +1 -0"], "{changes:#?}");
        } else {
            assert_eq!(changes.len(), 0);
        }
        states.push(git_state(&world));
    }
    assert_eq!(states[0], states[1]);
    assert!(states[0].contains("stash@{0}") && states[0].contains("refs/heads/third"));
}

#[test]
fn git_work_that_leaves_the_files_as_they_were_is_no_change() {
    let world = World::new("same-files");
    world.sh("echo pending >> a.txt; echo loose > loose.txt");
    let ran = world
        .turn(Driver::Claude)
        .call("commit", "git commit -qam second")
        .call(
            "stash",
            "echo x >> a.txt; git stash -q -u; git stash pop -q; git checkout -q a.txt",
        )
        .call("checkout", "git checkout -q -b elsewhere")
        .run();
    assert!(ran.changes().is_empty(), "{:#?}", ran.changes());
}

#[test]
fn a_large_file_costs_only_its_own_content() {
    let world = World::new("large");
    let ran = world
        .turn(Driver::Claude)
        .call(
            "generate",
            "seq 1 90000 > generated.txt; echo small > small.txt; echo four >> a.txt",
        )
        .run();
    let change = ran.only_change();
    assert_eq!(
        change.files(),
        [
            "modified a.txt +1 -0",
            "added generated.txt +90000 -0",
            "added small.txt +1 -0"
        ]
    );
    let omitted: Vec<_> = change.summary.files.iter().map(|f| &f.omitted).collect();
    assert_eq!(omitted, [&None, &Some(Omitted::TooLarge), &None]);
    assert!(change.diff().len() <= MAX_EVENT_DIFF_BYTES);
    assert!(change.diff().contains("+small") && change.diff().contains("+four"));
    assert!(!change.diff().contains("generated.txt"));
}

/// One line longer than is ever held whole costs its own file's content, and
/// the files after it keep theirs.
#[test]
fn a_file_of_one_huge_line_costs_only_its_own_content() {
    let world = World::new("huge-line");
    let ran = world
        .turn(Driver::Claude)
        .call(
            "generate",
            &format!(
                "{{ head -c {} /dev/zero | tr '\\0' x; echo; echo end; }} > b.txt
                 echo four >> a.txt; echo small > c.txt",
                3 * MAX_EVENT_DIFF_BYTES
            ),
        )
        .run();
    let change = ran.only_change();
    assert_eq!(
        change.files(),
        [
            "modified a.txt +1 -0",
            "added b.txt +2 -0",
            "added c.txt +1 -0"
        ]
    );
    let omitted: Vec<_> = change.summary.files.iter().map(|f| &f.omitted).collect();
    assert_eq!(omitted, [&None, &Some(Omitted::TooLarge), &None]);
    assert!(change.diff().contains("+four\n") && change.diff().contains("+small\n"));
    assert!(!change.diff().contains("b.txt") && !change.diff().contains("xxx"));
}

#[test]
fn a_session_past_its_limit_keeps_the_list_and_counts_and_drops_the_content() {
    let world = World::new("session");
    let mut turn = world.turn(Driver::Claude);
    // Each call writes one file whose diff is just under an event's limit.
    let calls = MAX_SESSION_DIFF_BYTES / 250_000 + 2;
    for n in 0..calls {
        turn = turn.call(
            &format!("fill-{n}"),
            &format!("yes 'filler {n} ........................................' | head -c 245000 > fill-{n}.txt"),
        );
    }
    let ran = turn
        .call("small", "seq 1 30000 > last.txt; echo tiny > tiny.txt")
        .run();
    let changes = ran.changes();
    assert_eq!(changes.len(), calls + 1);
    let kept: usize = changes.iter().map(|change| change.diff().len()).sum();
    assert!(
        kept <= MAX_SESSION_DIFF_BYTES && kept > MAX_SESSION_DIFF_BYTES - 512 * 1024,
        "{kept}"
    );
    let last = changes.last().unwrap();
    assert_eq!(
        last.files(),
        ["added last.txt +30000 -0", "added tiny.txt +1 -0"]
    );
    assert_eq!(last.summary.files[0].omitted, Some(Omitted::SessionLimit));
}

#[test]
fn files_that_fit_alone_but_not_together_give_up_the_largest() {
    let world = World::new("aggregate");
    let filled = |name: &str, bytes: usize| {
        format!("yes '{name} ..............................' | head -c {bytes} > {name}.txt\n")
    };
    let script = filled("a-mid", 100_000) + &filled("b-big", 120_000) + &filled("c-small", 90_000);
    let ran = world.turn(Driver::Claude).call("fill", &script).run();
    let change = ran.only_change();
    let listed: Vec<_> = change
        .summary
        .files
        .iter()
        .map(|file| (file.path.as_str(), &file.omitted))
        .collect();
    assert_eq!(
        listed,
        [
            ("a-mid.txt", &None),
            ("b-big.txt", &Some(Omitted::TooLarge)),
            ("c-small.txt", &None),
        ]
    );
    assert!(change.diff().len() <= MAX_EVENT_DIFF_BYTES);
    assert!(change.diff().contains("+a-mid") && change.diff().contains("+c-small"));
    assert!(!change.diff().contains("b-big"));
}

#[test]
fn a_binary_file_an_ignored_one_and_an_unreadable_one_cost_nothing_else() {
    let world = World::new("kinds");
    world.sh("echo '*.log' > .gitignore; git add .gitignore; git commit -qm ignore");
    let ran = world
        .turn(Driver::Claude)
        .call(
            "write",
            "printf 'a\\000b' > image.bin; echo noise > run.log
             echo hidden > hidden.txt; chmod 000 hidden.txt; echo seen > seen.txt",
        )
        .run();
    world.sh("chmod 600 hidden.txt");
    let change = ran.only_change();
    assert_eq!(
        change.files(),
        ["added image.bin +? -?", "added seen.txt +1 -0"]
    );
    assert_eq!(change.summary.files[0].omitted, Some(Omitted::Binary));
    assert!(change.diff().contains("+seen") && !change.diff().contains("image.bin"));
    assert_eq!((change.summary.added, change.summary.removed), (1, 0));
}

#[test]
fn a_file_that_becomes_a_link_is_one_change_beside_its_neighbours() {
    let world = World::new("link");
    let ran = world
        .turn(Driver::Claude)
        .call("link", "ln -sf old.txt a.txt; echo gone 3 >> gone.txt")
        .run();
    let change = ran.only_change();
    assert_eq!(
        change.files(),
        ["modified a.txt +1 -3", "modified gone.txt +1 -0"]
    );
    assert!(change
        .summary
        .files
        .iter()
        .all(|file| file.omitted.is_none()));
    assert!(change.diff().contains("new file mode 120000"));
    assert_eq!(replayed(&world, &[change]), tree(&world));
}

#[test]
fn more_files_than_are_listed_are_all_counted() {
    let world = World::new("many");
    let ran = world
        .turn(Driver::Claude)
        .call(
            "many",
            "for n in $(seq 1 250); do printf '1\\n2\\n' > made-$n.txt; done",
        )
        .run();
    let summary = ran.only_change().summary;
    assert_eq!(summary.files.len(), 200);
    assert_eq!(
        (summary.files_total, summary.added, summary.removed),
        (250, 500, 0)
    );
}

#[test]
fn a_small_directory_outside_git_is_covered_and_left_with_no_repository() {
    let world = World::outside_git("plain");
    world.sh("printf 'one\\n' > a.txt; mkdir closed; echo x > closed/x.txt; chmod 000 closed");
    let ran = world
        .turn(Driver::Claude)
        .call("edit-1", "echo two >> a.txt")
        .call("shell-2", "mkdir sub; echo new > sub/new.txt")
        .run();
    let files: Vec<_> = ran.changes().iter().map(Change::files).collect();
    assert_eq!(
        files,
        [["modified a.txt +1 -0"], ["added sub/new.txt +1 -0"]]
    );
    assert!(ran.changes()[0].diff().contains("+two"));
    world.sh("chmod 700 closed");
    assert_eq!(world.sh("ls -A"), "a.txt\nclosed\nsub\n");
}

fn assert_unavailable(change: &Change, why: Unavailable) {
    assert_eq!(change.summary.unavailable, Some(why));
    assert_eq!(change.summary.files, []);
    assert_eq!(change.diff, None);
}

#[test]
fn a_directory_outside_git_past_either_limit_says_so_once() {
    let too_many = format!(
        "for n in $(seq 1 {}); do : > f$n; done",
        MAX_UNTRACKED_FILES + 1
    );
    let too_big = format!("head -c {} /dev/zero > big", MAX_UNTRACKED_BYTES + 1);
    for (tag, before, during, found) in [
        ("many-files", too_many.as_str(), "echo x > x.txt", 0),
        ("many-bytes", too_big.as_str(), "echo x > x.txt", 0),
        // Small as the turn starts, and grown past the limit in it.
        ("grown", "echo a > a.txt", too_many.as_str(), 1),
    ] {
        let world = World::outside_git(tag);
        world.sh(before);
        let mut turn = world.turn(Driver::Claude);
        if found == 0 {
            // Nothing is ever snapshotted, so there is no sign to wait for.
            turn.taken = 1;
            turn = turn.begins("c1").sh(during).ends("c1");
        } else {
            turn = turn
                .call("c0", "echo b >> a.txt")
                .begins("c1")
                .sh(during)
                .ends("c1");
        }
        let ran = turn
            .begins("c2")
            .sh("echo later > later.txt")
            .ends("c2")
            .run();
        let changes = ran.changes();
        assert_eq!(changes.len(), found + 1, "{tag}: {changes:#?}");
        assert_unavailable(&changes[found], Unavailable::NotARepository);
    }
}

/// Changes `file` with the object of its last version gone.
fn lose_the_object_of(file: &str) -> String {
    format!(
        "object=$(git rev-parse HEAD:{file})
         rm -f .git/objects/$(echo $object | cut -c1-2)/$(echo $object | cut -c3-)
         echo changed >> {file}"
    )
}

/// Neither a fresh start that fails nor one whose first comparison does is
/// tried again: the turn's last event says so, and the turn goes on.
#[test]
fn a_capture_that_cannot_start_afresh_ends_for_that_turn() {
    let broken_index = lose_the_object_of("a.txt") + "\nrm .git/index; echo junk > .git/index";
    let world = World::new("no-restart");
    let ran = world
        .turn(Driver::Claude)
        .begins("lose")
        .sh(&broken_index)
        .ends("lose")
        .begins("after")
        .sh("echo later > later.txt")
        .ends("after")
        .run();
    let changes = ran.changes();
    assert_eq!(changes.len(), 2, "{changes:#?}");
    for change in &changes {
        assert_unavailable(change, Unavailable::Failed);
    }
    assert_eq!(world.snapshot_dirs(), Vec::<PathBuf>::new());

    let world = World::new("fails-again");
    let ran = world
        .turn(Driver::Claude)
        .begins("lose")
        .sh(&lose_the_object_of("a.txt"))
        .ends("lose")
        // The window that failed, and the first snapshot of the fresh start.
        .snapshot_taken()
        .snapshot_taken()
        .begins("again")
        .sh(&lose_the_object_of("old.txt"))
        .ends("again")
        // Capture ends here, seen by its directory going: the sign that this
        // last snapshot was taken goes with it, maybe before anyone looks.
        .sh("n=0; while ls ../tmp | grep -q file-changes; do
                 [ $n -lt 600 ]; sleep 0.1; n=$((n + 1)); done")
        .begins("after")
        .sh("echo later > later.txt")
        .ends("after")
        .run();
    let changes = ran.changes();
    assert_eq!(changes.len(), 2, "{changes:#?}");
    for (change, call) in changes.iter().zip(["lose", "again"]) {
        assert_unavailable(change, Unavailable::Failed);
        assert_eq!(change.calls(), [call]);
    }
}

#[test]
fn a_snapshot_whose_object_is_gone_fails_its_own_window_only() {
    let world = World::new("gone-object");
    let ran = world
        .turn(Driver::Claude)
        .begins("lose")
        .sh(&lose_the_object_of("a.txt"))
        .ends("lose")
        // The window that failed, and the first snapshot of the fresh start.
        .snapshot_taken()
        .snapshot_taken()
        .call("after", "echo five >> a.txt")
        .run();
    let changes = ran.changes();
    assert_eq!(changes.len(), 2, "{changes:#?}");
    assert_unavailable(&changes[0], Unavailable::Failed);
    assert_eq!(changes[0].calls(), ["lose"]);
    assert_eq!(changes[1].files(), ["modified a.txt +1 -0"]);
    assert_eq!(changes[1].calls(), ["after"]);
}

#[test]
fn a_run_with_the_setting_off_records_no_change() {
    let world = World::new("off");
    let ran = varied_work(world.turn(Driver::Claude).uncaptured()).run();
    assert!(ran.changes().is_empty());
    assert!(!ran.history.contains("files_changed"));
    assert!(ran.history.contains("shell-2"), "the calls are recorded");
}

#[test]
fn the_environment_turns_the_setting_on_and_off_over_the_config_file() {
    let world = World::new("env");
    for (n, on) in [false, true].into_iter().enumerate() {
        let ran = world
            .turn(Driver::Claude)
            .set_to(on)
            .config(&format!("history_file_changes = {}\n", !on))
            .env("ONEHARNESS_HISTORY_FILE_CHANGES", &on.to_string())
            .call("write", &format!("echo new > made-{n}.txt"))
            .run();
        assert_eq!(ran.changes().len(), usize::from(on), "{on}");
    }
}

/// One capture runs over every try of a turn the provider refuses as
/// overloaded, and the events of all of them are numbered in one count.
#[test]
fn a_turn_tried_again_keeps_one_capture_and_one_count() {
    let world = World::new("retry");
    let mut refused = world
        .turn(Driver::CodexExec)
        .config("server_overloaded_max_retries = 1\n")
        .sh("echo early > early.txt");
    refused.overloaded = true;
    let mut again = world.turn(Driver::CodexExec);
    // The capture began with the first try.
    again.taken = refused.taken;
    let ran = refused
        .then(
            again
                .call("shell-1", "echo four >> a.txt")
                .call("shell-2", "echo late > late.txt"),
        )
        .run();
    assert_eq!(
        world.sh("cat ../processes-*"),
        "2",
        "the refused turn was tried once more"
    );
    let changes = ran.changes();
    let seen: Vec<_> = changes
        .iter()
        .map(|change| (change.files(), change.calls().join(" ")))
        .collect();
    assert_eq!(
        seen,
        [
            (
                vec![
                    "modified a.txt +1 -0".to_string(),
                    "added early.txt +1 -0".to_string()
                ],
                "shell-1".to_string()
            ),
            (
                vec!["added late.txt +1 -0".to_string()],
                "shell-2".to_string()
            ),
        ]
    );
}

/// Each harness a fallback run tries keeps the changes of its own turn, the one
/// it fell through included: under its own record, numbered from its own first
/// event.
#[test]
fn each_harness_of_a_fallback_run_keeps_its_own_changes() {
    for streams in [true, false] {
        let world = World::new(if streams { "chain" } else { "chain-buffered" });
        // No call: a harness that did any of the task's work ends the chain.
        let mut refused = world
            .turn(Driver::CodexExec)
            .config("server_overloaded_max_retries = 0\n")
            .sh("echo first > first.txt");
        refused.overloaded = true;
        refused.streams = streams;
        let mut next = world.turn(Driver::Claude);
        next.streams = streams;
        let ran = refused
            .then(next.call("shell-1", "echo second > second.txt"))
            .arg("--harness")
            .arg("claude-code")
            .arg("--bin")
            .arg(&harness_bin("claude-code"))
            .run();

        let fallback = &ran.report["fallback"];
        assert_eq!(fallback["ran"], "claude-code", "{fallback:#}");
        assert_eq!(fallback["fell_through"][0]["harness"], "codex");
        let mut live = Vec::new();
        for (at, harness, file, calls) in [
            (0, "codex", "first.txt", vec![]),
            (
                1,
                "claude-code",
                "second.txt",
                if streams { vec!["shell-1"] } else { vec![] },
            ),
        ] {
            let (record, events) = ran.recorded(at);
            assert_eq!(record["harness_id"], harness, "{record:#}");
            let changes = changes_in(&events);
            assert_eq!(changes.len(), 1, "{harness}: {changes:#?}");
            assert_eq!(changes[0].files(), [format!("added {file} +1 -0")]);
            assert_eq!(changes[0].calls(), calls, "{harness}");
            live.extend(events);
        }
        if streams {
            assert_eq!(ran.live, live, "the live stream and the history differ");
        }
    }
}

/// Each prompt of a batch gets the changes of its own turn, under its own
/// result and its own run in history, however the batch is scheduled.
#[test]
fn each_turn_of_a_batch_records_its_own_changes() {
    for (tag, driver, strategy, forks) in [
        ("batch", Driver::Claude, "speed", false),
        ("batch-waves", Driver::CodexExec, "min-tokens", false),
        ("batch-fork", Driver::Claude, "min-tokens", true),
    ] {
        let world = World::new(tag);
        let prompt = |n: usize| {
            let mut turn = world.turn(driver).buffered();
            if driver == Driver::Claude {
                turn.steps.push(json!({"say":
                    {"type": "system", "subtype": "init", "session_id": "SID-1"}}));
            }
            turn.call("work", &format!("echo {n} > made-{n}.txt"))
        };
        let ran = prompt(0)
            .then(prompt(1))
            .then(prompt(2))
            .arg("--prompt")
            .arg("second")
            .arg("--prompt")
            .arg("third")
            // One at a time, so no turn's window sees another's work.
            .arg("--max-parallel")
            .arg("1")
            .arg("--batch-strategy")
            .arg(strategy)
            .run();
        assert_eq!(ran.report["batch"]["forked"], forks, "{tag}");
        for n in 0..3 {
            let changes = ran.changes_of(n);
            let files: Vec<_> = changes.iter().map(Change::files).collect();
            assert_eq!(files, [[format!("added made-{n}.txt +1 -0")]], "{tag} {n}");
        }
    }
}

#[test]
fn a_consumer_that_leaves_still_leaves_the_rest_of_the_changes_to_history() {
    let world = World::new("leaves");
    let (written, release) = (world.path("written"), world.path("release"));
    let mut running = world
        .turn(Driver::Claude)
        .call("first", "echo four >> a.txt")
        .begins("second")
        .sh(&format!(
            "echo late > late.txt; touch '{}'; while [ ! -e '{}' ]; do sleep 0.05; done",
            written.display(),
            release.display()
        ))
        .ends("second")
        .spawn();
    let mut live = BufReader::new(running.child.stdout.take().unwrap()).lines();
    let (mut change_seen, mut second_seen) = (false, false);
    while !(change_seen && second_seen) {
        let line: Value = serde_json::from_str(&live.next().unwrap().unwrap()).unwrap();
        change_seen |= line["event"]["kind"] == "files_changed";
        second_seen |= line["event"]["tool_call_id"] == "second";
    }
    wait_until("the second call to write", || written.exists());
    drop(live);
    std::fs::write(&release, "").unwrap();
    running.child.wait().unwrap();

    let sessions = world.sh(&format!(
        "find '{}' -name '*.jsonl' ! -path '*/.index.d/*'",
        running.history.display()
    ));
    let history = std::fs::read_to_string(sessions.trim()).unwrap();
    let changes: Vec<FilesChanged> = json_lines(&history)
        .iter()
        .filter(|line| line["type"] == "event")
        .filter_map(|line| {
            FilesChanged::of(&serde_json::from_value(line["event"].clone()).unwrap())
        })
        .collect();
    let paths: Vec<_> = changes
        .iter()
        .flat_map(|change| &change.files)
        .map(|file| file.path.as_str())
        .collect();
    assert_eq!(paths, ["a.txt", "late.txt"], "{history}");
    assert_eq!(world.snapshot_dirs(), Vec::<PathBuf>::new());
}

#[test]
fn the_text_view_of_history_draws_a_change_on_one_line() {
    let world = World::new("text");
    let long = "long-name-".repeat(8);
    let ran = world
        .turn(Driver::Claude)
        .call("edit-1", "sed 1d a.txt > a2; echo x >> a2; mv a2 a.txt")
        .call(
            "many",
            &format!("for n in 1 2 3; do echo $n > {long}$n.txt; done"),
        )
        .begins("lose")
        .sh(&lose_the_object_of("old.txt"))
        .ends("lose")
        .run();
    assert_eq!(ran.changes().len(), 3);
    let lines = json_lines(&ran.history);
    let id = lines.last().unwrap()["history_id"].as_str().unwrap();
    let shown = Command::new(workspace_bin("oneharness"))
        .env("ONEHARNESS_NO_CONFIG", "1")
        .args(["history", "show", id, "--format", "text", "--history-dir"])
        .arg(&ran.store)
        .output()
        .unwrap();
    let shown = String::from_utf8(shown.stdout).unwrap();
    let drawn: Vec<&str> = shown
        .lines()
        .map(str::trim)
        .filter(|line| line.starts_with('±'))
        .collect();
    assert_eq!(
        drawn,
        [
            "± +1 -1 a.txt".to_string(),
            format!("± +3 -0 {long}1.txt and 2 more"),
            "± file changes unavailable: failed".to_string(),
        ],
        "{shown}"
    );
}

#[test]
fn a_merge_conflict_outside_the_working_directory_costs_nothing() {
    let world = World::new("conflict");
    world.sh(
        "mkdir -p sub; echo s > sub/s.txt; git add -A; git commit -qm sub
         git checkout -q -b theirs; echo theirs > a.txt; git commit -qam theirs
         git checkout -q main; echo ours > a.txt; git commit -qam ours
         git merge -q theirs >/dev/null 2>&1 || true
         test -n \"$(git ls-files --unmerged)\"",
    );
    let mut turn = world.turn(Driver::Claude);
    turn.cwd = world.path("work/sub");
    let ran = turn.call("edit-1", "echo t >> sub/s.txt").run();
    assert_eq!(ran.only_change().files(), ["modified s.txt +1 -0"]);
}

#[test]
fn no_program_of_the_repository_runs_and_a_nested_one_costs_nothing_else() {
    let world = World::new("filter");
    let programs = ["filter", "hook", "monitor"].map(|name| world.path(&format!("{name}-ran")));
    let [ran_filter, ran_hook, ran_monitor] = &programs;
    world.sh(&format!(
        "echo '*.big filter=spy' > .gitattributes; echo one > data.big
         git add -A; git commit -qm big
         git config filter.spy.clean \"touch '{0}'; cat\"
         git config filter.spy.required true
         mkdir nested; git -C nested init -q; echo own > nested/own.txt
         mkdir -p .git/hooks; printf '#!/bin/sh\\ntouch \"{1}\"\\n' > .git/hooks/post-index-change
         printf '#!/bin/sh\\ntouch \"{2}\"\\nexit 1\\n' > ../monitor
         chmod +x .git/hooks/post-index-change ../monitor
         git config core.fsmonitor \"$PWD/../monitor\"",
        ran_filter.display(),
        ran_hook.display(),
        ran_monitor.display()
    ));
    let ran = world
        .turn(Driver::Claude)
        .call("edit-1", "echo two >> data.big; echo x >> nested/own.txt")
        .run();
    assert_eq!(ran.only_change().files(), ["modified data.big +1 -0"]);
    for program in &programs {
        assert!(!program.exists(), "a snapshot ran {}", program.display());
    }
    world.sh("git add data.big");
    for program in &programs {
        assert!(program.exists(), "git never runs {}", program.display());
    }
}

/// The person's own git configuration names programs too, and it is read in a
/// repository, in a bare one and outside git alike.
#[test]
fn no_program_of_the_persons_own_git_configuration_runs() {
    for (tag, init) in [
        ("own-plain", ":"),
        ("own-bare", "git init -q --bare ."),
        ("own-repository", "git init -q ."),
    ] {
        let world = World::outside_git(tag);
        let ran = |program: &str| world.path(&format!("{program}-ran"));
        let config = world.path("gitconfig");
        world.sh(&format!(
            "{init}; echo '*.big filter=spy' > .gitattributes; echo one > data.big
             export GIT_CONFIG_GLOBAL='{}'
             git config --global filter.spy.clean \"touch '{}'; cat\"
             git config --global filter.spy.required true
             git config --global hook.spy.event post-index-change
             git config --global hook.spy.command \"touch '{}'; true\"
             mkdir ../hooks; printf '#!/bin/sh\\ntouch \"{}\"\\n' > ../hooks/post-index-change
             printf '#!/bin/sh\\ntouch \"{}\"\\nexit 1\\n' > ../monitor
             chmod +x ../hooks/post-index-change ../monitor
             git config --global core.hooksPath \"$PWD/../hooks\"
             git config --global core.fsmonitor \"$PWD/../monitor\"",
            config.display(),
            ran("filter").display(),
            ran("named-hook").display(),
            ran("hook").display(),
            ran("monitor").display(),
        ));
        let config = config.display().to_string();
        let turn = world
            .turn(Driver::Claude)
            .env("GIT_CONFIG_GLOBAL", &config)
            .call("edit-1", "echo two >> data.big")
            .run();
        assert_eq!(turn.only_change().files(), ["modified data.big +1 -0"]);
        let programs = ["filter", "named-hook", "hook", "monitor"];
        for program in programs {
            assert!(
                !ran(program).exists(),
                "{tag}: a snapshot ran the {program}"
            );
        }
        world.sh(&format!(
            "export GIT_CONFIG_GLOBAL='{config}'; git init -q ../control
             cp .gitattributes data.big ../control; git -C ../control add data.big"
        ));
        // An older git knows no hook named in configuration.
        let version = world.sh("git version");
        let mut numbers = version.split(['.', ' ']).filter_map(|n| n.parse().ok());
        let named_hooks = (numbers.next(), numbers.next()) >= (Some(2u32), Some(56u32));
        for program in programs {
            assert!(
                ran(program).exists() || (program == "named-hook" && !named_hooks),
                "{tag}: git never runs the {program}"
            );
        }
    }
}

#[test]
fn a_filter_the_agent_configures_during_the_turn_does_not_run_either() {
    let world = World::new("late-filter");
    let ran_filter = world.path("filter-ran");
    world.sh(
        "echo '*.big filter=late' > .gitattributes; echo one > data.big
         git add -A; git commit -qm big",
    );
    let ran = world
        .turn(Driver::Claude)
        .call(
            "edit-1",
            &format!(
                "git config filter.late.clean \"touch '{}'; cat\"; echo two >> data.big",
                ran_filter.display()
            ),
        )
        .run();
    assert_eq!(ran.only_change().files(), ["modified data.big +1 -0"]);
    assert!(!ran_filter.exists(), "a snapshot ran the filter");
    world.sh("git add data.big");
    assert!(ran_filter.exists(), "the filter runs when git is asked to");
}

/// A `PATH` whose `git` answers as the real one does, but runs `instead` when
/// asked something with `asked` among its arguments.
fn a_git_that_fails(world: &World, asked: &str, instead: &str) -> String {
    let bin = world.path("bin");
    std::fs::create_dir(&bin).unwrap();
    let git = world.sh("command -v git");
    // llmlint: ignore-block[e2e_not_mocked] No repository makes git fail at this one question alone: one it cannot read fails the first, and a missing object the listing before the diff. Every other question goes to the real git.
    let script = format!(
        "#!/bin/sh\nfor arg; do case $arg in {asked}) {instead};; esac; done\nexec '{}' \"$@\"\n",
        git.trim()
    );
    // llmlint: ignore-end[e2e_not_mocked]
    std::fs::write(bin.join("git"), script).unwrap();
    std::fs::set_permissions(bin.join("git"), std::fs::Permissions::from_mode(0o755)).unwrap();
    format!("{}:{}", bin.display(), std::env::var("PATH").unwrap())
}

/// A repository no snapshot can be taken of gives one event that says so. That
/// covers one with a content filter there is no way to turn off: a snapshot
/// would run it.
#[test]
fn a_repository_that_cannot_be_read_safely_says_so_once() {
    let world = World::new("filter-name");
    let ran_filter = world.path("filter-ran");
    world.sh(&format!(
        "echo '*.big filter=a=b' > .gitattributes; echo one > data.big
         git add -A; git commit -qm big
         git config filter.a=b.clean \"touch '{}'; cat\"",
        ran_filter.display()
    ));
    let broken = World::new("config");
    broken.sh("echo '[' >> .git/config");
    let unlisted = World::new("filter-list");
    let failing = a_git_that_fails(&unlisted, "--get-regexp", "exit 3");
    let without = World::new("no-git");
    let bin = without.path("bin");
    std::fs::create_dir(&bin).unwrap();
    let sh = without.sh("command -v sh");
    std::os::unix::fs::symlink(sh.trim(), bin.join("sh")).unwrap();

    for (world, path) in [
        (&world, None),
        (&broken, None),
        (&unlisted, Some(failing)),
        (&without, Some(bin.display().to_string())),
    ] {
        let mut turn = world.turn(Driver::Claude);
        if let Some(path) = &path {
            turn = turn.env("PATH", path);
        }
        // Nothing is ever snapshotted, so there is no sign to wait for.
        turn.taken = 1;
        let ran = turn
            .begins("edit-1")
            .sh("echo two >> data.big")
            .ends("edit-1")
            .run();
        assert_unavailable(&ran.only_change(), Unavailable::Failed);
        assert_eq!(world.snapshot_dirs(), Vec::<PathBuf>::new());
    }
    assert!(!ran_filter.exists(), "a snapshot ran the filter");
    world.sh("git add data.big");
    assert!(ran_filter.exists(), "the filter runs when git is asked to");
}

/// Git failing between two snapshots, or answering in a form not known, is a
/// window that could not be read, never one with fewer changes.
#[test]
fn a_comparison_git_does_not_finish_is_never_a_shorter_change() {
    for (tag, asked, instead) in [
        ("listing", "--numstat", "printf 'something else\\0'; exit 0"),
        ("patch", "-p", "echo 'diff --git a/a.txt b/a.txt'; exit 3"),
    ] {
        let world = World::new(tag);
        let path = a_git_that_fails(&world, asked, instead);
        let ran = world
            .turn(Driver::Claude)
            .env("PATH", &path)
            .call("edit-1", "echo four >> a.txt")
            .run();
        assert_unavailable(&ran.only_change(), Unavailable::Failed);
    }
}

/// A repository with no index yet, and a bare one, which has no work tree and is
/// covered as a directory outside git is.
#[test]
fn a_repository_with_nothing_staged_or_no_work_tree_is_covered() {
    for (tag, init) in [
        ("unstaged", "git init -q ."),
        ("bare", "git init -q --bare ."),
    ] {
        let world = World::outside_git(tag);
        world.sh(&format!("{init}; echo before > before.txt"));
        let ran = world
            .turn(Driver::Claude)
            .call("edit-1", "echo new > new.txt; echo more >> before.txt")
            .run();
        assert_eq!(
            ran.only_change().files(),
            ["modified before.txt +1 -0", "added new.txt +1 -0"]
        );
    }
}

#[test]
fn a_submodule_shows_a_commit_in_it_and_no_edit() {
    let world = World::new("submodule");
    world.sh("git init -q nested; cd nested; git config user.name tester
         git config user.email tester@example.com; echo own > own.txt; git add -A
         git commit -qm own; cd ..; git add nested 2>/dev/null; git commit -qm nested");
    let ran = world
        .turn(Driver::Claude)
        .call("edit-1", "echo more >> nested/own.txt")
        .call("commit", "git -C nested commit -qam more")
        .run();
    let change = ran.only_change();
    assert_eq!(change.files(), ["modified nested +1 -1"]);
    assert_eq!(change.calls(), ["commit"]);
    assert!(
        change.diff().contains("\n+Subproject commit "),
        "{change:#?}"
    );
}

/// Git complains of each file it cannot read: more than is kept of it, and more
/// than a pipe holds, stops nothing.
#[test]
fn a_thousand_unreadable_files_cost_nothing_else() {
    let world = World::new("unreadable");
    let ran = world
        .turn(Driver::Claude)
        .call(
            "write",
            "mkdir closed; cd closed; name=$(printf '%0150d' 0)
             for n in $(seq 1 1000); do echo x > $n-$name; done
             find . -type f -exec chmod 000 {} +; cd ..; echo seen > seen.txt",
        )
        .run();
    assert_eq!(ran.only_change().files(), ["added seen.txt +1 -0"]);
}

/// The history a run writes, the files that lead to it and the snapshots
/// themselves are no change of the turn's, wherever they are kept.
#[test]
fn what_oneharness_keeps_in_the_working_directory_is_no_change() {
    for world in [World::new("inside"), World::outside_git("inside-plain")] {
        for (name, inside) in [("history", "kept/history"), ("tmp", "kept/t[m]p")] {
            let inside = world.work().join(inside);
            std::fs::create_dir_all(&inside).unwrap();
            std::fs::remove_dir(world.path(name)).unwrap();
            std::os::unix::fs::symlink(&inside, world.path(name)).unwrap();
        }
        let ran = world
            .turn(Driver::Claude)
            .call("edit-1", "echo one > kept/one.txt")
            .call("edit-2", "echo two > 'kept/t[m]p/two.txt'")
            .run();
        let files: Vec<_> = ran.changes().iter().map(Change::files).collect();
        assert_eq!(
            files,
            [
                ["added kept/one.txt +1 -0"],
                ["added kept/t[m]p/two.txt +1 -0"]
            ]
        );
        let kept = std::fs::read_dir(world.work().join("kept/history")).unwrap();
        assert_ne!(kept.count(), 0, "the history was kept elsewhere");
    }
}

/// Git takes a list of object directories, divided by `:`, so one with that in
/// its path has to be quoted for a snapshot to find the repository's objects.
#[test]
fn a_repository_whose_path_holds_a_separator_or_a_quote_is_covered() {
    let world = World::new("odd-path");
    world.sh(r#"mv .git '../git:"dir'; echo 'gitdir: ../git:"dir' > .git
           mkdir -p '../git:"dir/info'; echo noise.txt >> '../git:"dir/info/exclude'
           git status --porcelain"#);
    let ran = world
        .turn(Driver::Claude)
        // The caller's own git variables name another repository.
        .env("GIT_DIR", "/nowhere")
        .env("GIT_INDEX_FILE", "/nowhere/index")
        .call(
            "edit-1",
            "echo four >> a.txt; mv old.txt new.txt; echo x > noise.txt",
        )
        .run();
    let change = ran.only_change();
    assert_eq!(
        change.files(),
        ["modified a.txt +1 -0", "renamed old.txt => new.txt +0 -0"]
    );
    assert_eq!(replayed(&world, &[change]), tree(&world));
}

/// Snapshots kept on another file system start from a copy of the index, which
/// says when the real one was written: git reads again a file as new as its
/// index, whose change its size and time do not show. The real one, here a link,
/// is left alone.
// macOS has no second file system a test may write to.
#[cfg(target_os = "linux")]
#[test]
fn a_copied_index_hides_no_earlier_change() {
    use std::os::unix::fs::MetadataExt as _;

    let world = World::new("copied-index");
    let elsewhere = ScratchDir::under(Path::new("/dev/shm"), "changes-copied-index").unwrap();
    std::fs::remove_dir(world.path("tmp")).unwrap();
    std::os::unix::fs::symlink(elsewhere.path(), world.path("tmp")).unwrap();
    let device = |path: &Path| std::fs::metadata(path).unwrap().dev();
    assert_ne!(
        device(elsewhere.path()),
        device(&world.work()),
        "/dev/shm is no file system of its own"
    );
    world.sh(
        "git config core.trustctime false; git config core.checkStat minimal
         touch -d 2026-01-02T03:04:05Z a.txt; git add a.txt
         mv .git/index ../real-index; ln -s ../../real-index .git/index
         printf 'ONE\\ntwo\\nthree\\n' > a.txt
         touch -d 2026-01-02T03:04:05Z a.txt ../real-index",
    );
    let index = world.sh("git hash-object --no-filters ../real-index");
    let ran = world
        .turn(Driver::Claude)
        .call("edit-1", "echo four >> a.txt")
        .run();
    let change = ran.only_change();
    assert_eq!(change.files(), ["modified a.txt +1 -0"]);
    assert!(change.diff().contains("\n ONE\n"), "{change:#?}");
    assert!(std::fs::symlink_metadata(world.work().join(".git/index"))
        .unwrap()
        .is_symlink());
    assert_eq!(
        world.sh("git hash-object --no-filters ../real-index"),
        index
    );
}

/// Makes the next snapshot never finish: git reads the repository's own exclude
/// file, and opening a pipe nothing writes to waits for good.
const STOP_GIT: &str =
    "mkdir -p \"$(git rev-parse --git-dir)/info\"; cd \"$(git rev-parse --git-dir)/info\"
     rm -f exclude; mkfifo exclude; cd - >/dev/null";

/// A snapshot that never finishes ends capture for its turn alone. `script`
/// goes on with the turn and runs [`STOP_GIT`] in it.
fn a_snapshot_that_never_finishes(tag: &str, script: impl for<'w> FnOnce(Turn<'w>) -> Turn<'w>) {
    let world = World::new(tag);
    let ran = script(
        world
            .turn(Driver::Claude)
            .call("before", "echo four >> a.txt")
            // Its snapshot follows the whole of the one before, so no part of
            // that is left for a hanging git to stop.
            .call("nothing", "true"),
    )
    .run();
    let changes = ran.changes();
    assert_eq!(changes.len(), 2, "{changes:#?}");
    assert_eq!(changes[0].files(), ["modified a.txt +1 -0"]);
    assert_unavailable(&changes[1], Unavailable::TooSlow);
    assert!(
        (Duration::from_secs(10)..Duration::from_secs(40)).contains(&ran.took),
        "{:?}",
        ran.took
    );
    assert_eq!(world.snapshot_dirs(), Vec::<PathBuf>::new());

    world.sh("rm .git/info/exclude");
    let next = world
        .turn(Driver::Claude)
        .call("next", "echo next > next.txt")
        .run();
    assert_eq!(next.only_change().files(), ["added next.txt +1 -0"]);
}

/// A git that keeps writing is late at the same moment as one that says nothing,
/// though there is always more of its output to read.
#[test]
fn a_git_that_never_stops_writing_ends_at_the_deadline_too() {
    let world = World::new("chatty");
    // It gives up long after the deadline, so a run that waits for it still ends.
    let path = a_git_that_fails(&world, "-p", "yes & sleep 45; kill $!; exit 0");
    let ran = world
        .turn(Driver::Claude)
        .env("PATH", &path)
        .call("edit-1", "echo four >> a.txt")
        .run();
    assert_unavailable(&ran.only_change(), Unavailable::TooSlow);
    assert!(
        (Duration::from_secs(10)..Duration::from_secs(40)).contains(&ran.took),
        "{:?}",
        ran.took
    );
    assert_eq!(world.snapshot_dirs(), Vec::<PathBuf>::new());
}

#[test]
fn a_snapshot_that_never_finishes_mid_turn_ends_capture_for_that_turn() {
    a_snapshot_that_never_finishes("slow-mid", |turn| {
        turn.begins("stuck")
            .sh(&format!("echo five >> a.txt; {STOP_GIT}"))
            .ends("stuck")
            .begins("later")
            .sh("echo later > later.txt")
            .ends("later")
    });
}

#[test]
fn a_snapshot_that_never_finishes_at_the_end_ends_the_run_in_bounded_time() {
    a_snapshot_that_never_finishes("slow-end", |turn| {
        turn.sh(&format!("echo five >> a.txt; {STOP_GIT}"))
    });
}

#[test]
fn a_credential_reaches_no_reader_of_a_change() {
    // Assembled here, so no scanner takes this file for one that leaks them.
    let known_shape = format!("{}_{}", "ghp", "Zq7Rk2Lm9Xw4Tb6Vn1Cd8Hs3Jf5Pg0YaUeIo");
    let from_env = "correct-horse-battery-staple-7315";
    let for_agent = "agent-only-value-90417-zebra";
    let several_lines = "first-secret-line-5521\nsecond-secret-line-8840\nthird-secret-line-1207";
    let secrets = [known_shape.as_str(), from_env, for_agent, several_lines];

    let world = World::new("secrets");
    // Each value as it may lie in a file: alone, after a name, in quotes.
    let written = |prefix: &str| {
        for (n, secret) in secrets.iter().enumerate() {
            std::fs::write(
                world.path(&format!("work/{prefix}-{n}.txt")),
                format!("kept before\n{secret}\nNAME={secret}\nquoted: \"{secret}\"\nkept after\n"),
            )
            .unwrap();
        }
    };
    written("removed");
    world.sh("git add -A; git commit -qm secrets");
    std::fs::create_dir(world.path("ready")).unwrap();
    written("ready");
    world.sh("mv ready-* ../ready/");

    let mut script = String::from(
        "for n in 0 1 2 3; do printf 'kept before\\nkept after\\n' > removed-$n.txt; done
         cp ../ready/* .\n",
    );
    for secret in [known_shape.as_str(), from_env, for_agent] {
        script.push_str(&format!("echo named > '{secret}.txt'\n"));
    }
    // The script is the agent's own work, kept apart from what it says.
    std::fs::write(world.path("write-secrets.sh"), script).unwrap();
    let mut turn = world
        .turn(Driver::Claude)
        .env("SERVICE_API_KEY", from_env)
        .env("DEPLOY_PRIVATE_KEY", several_lines);
    turn.agent_env.push(format!("AGENT_TOKEN={for_agent}"));
    let ran = turn.call("write", "sh ../write-secrets.sh").run();

    let change = ran.only_change();
    assert_eq!(change.summary.files_total, 11);
    assert_eq!((change.summary.added, change.summary.removed), (29, 18));
    let diff = change.diff();
    assert!(
        diff.contains("+kept before") && diff.contains("+NAME="),
        "{diff}"
    );
    assert!(diff.contains("-quoted: \""), "{diff}");
    let event = change.event.to_string();
    for piece in secrets.iter().flat_map(|secret| secret.lines()) {
        for (reader, text) in [
            ("event", &event),
            ("history", &ran.history),
            ("live stream and report", &ran.stdout),
            ("diagnostics", &ran.stderr),
        ] {
            assert!(!text.contains(piece), "the {reader} holds `{piece}`");
        }
    }
}

/// Git writes a name with an odd character in escapes, and cuts the line it
/// copies beside a hunk's place: either could show part of a credential in a
/// form the redactor does not know.
#[test]
fn a_credential_git_would_escape_or_cut_short_reaches_no_reader() {
    let secret = "emeraude\"battery-staple-7315-correct-horse-of-long-standing";
    // One that spans two directories' names.
    let divided = "first-half-of-it/second-half-of-it";
    let world = World::new("odd-secrets");
    // The heading is the last line that starts a block, here cut within the value.
    let heading = format!("fn configured_with_a_fairly_long_name(key: &str = \"{secret}\") {{");
    let body = (1..=9)
        .map(|n| format!("    line {n};\n"))
        .collect::<String>();
    std::fs::write(world.path("work/code.rs"), format!("{heading}\n{body}")).unwrap();
    std::fs::write(world.path("work/plain.txt"), "one\ntwo\nthree\nfour\n").unwrap();
    world.sh("git add -A; git commit -qm code");
    std::fs::write(
        world.path("name.sh"),
        format!(
            "sed 's/line 9/line nine/' code.rs > c; mv c code.rs; git mv plain.txt '{secret}\t.txt'
             mkdir -p 'in/{divided}'; echo named > 'in/{divided}/f.txt'"
        ),
    )
    .unwrap();
    let ran = world
        .turn(Driver::Claude)
        .env("SERVICE_API_KEY", secret)
        .env("DIVIDED_TOKEN", divided)
        .call("write", "sh ../name.sh")
        .run();
    let change = ran.only_change();
    assert_eq!(change.summary.files.len(), 3, "{change:#?}");
    let diff = change.diff();
    assert!(diff.contains("+    line nine;"), "{diff}");
    assert!(diff.contains("rename from plain.txt"), "{diff}");
    // Whole, escaped, or the part a cut heading would have kept.
    for piece in ["battery-staple", "meraude", "half-of-it"] {
        for (reader, text) in [
            ("event", &change.event.to_string()),
            ("history", &ran.history),
            ("live stream and report", &ran.stdout),
            ("diagnostics", &ran.stderr),
        ] {
            assert!(
                !text.contains(piece),
                "the {reader} holds `{piece}`: {diff}"
            );
        }
    }
}

/// Waits for `release` to exist, and not for ever: a test that fails first never
/// makes it, and the shell outlives the run it belongs to.
fn until(release: &Path) -> String {
    format!(
        "n=0; while [ ! -e '{}' ] && [ $n -lt 2400 ]; do sleep 0.05; n=$((n + 1)); done",
        release.display()
    )
}

/// Scripts a turn that has changed a file and then goes on until `release`
/// exists.
fn working_until<'w>(turn: Turn<'w>, release: &Path) -> Turn<'w> {
    turn.sh(&format!("echo working >> a.txt; {}", until(release)))
}

fn assert_private(dir: &Path) {
    let mode = std::fs::metadata(dir).unwrap().permissions().mode();
    assert_eq!(
        mode & 0o077,
        0,
        "{}: others may enter ({mode:o})",
        dir.display()
    );
}

#[test]
fn what_a_killed_run_left_is_removed_by_the_next_and_a_working_run_keeps_its_own() {
    let world = World::new("killed");
    let release = world.path("release");
    let taken = |dirs: &[PathBuf]| dirs.iter().filter(|dir| dir.join("taken").exists()).count();
    let mut killed = working_until(world.turn(Driver::Claude), &release).spawn();
    wait_until("the first run's snapshot", || {
        taken(&world.snapshot_dirs()) == 1
    });
    let left = world.snapshot_dirs().remove(0);
    assert_private(&left);
    // The process this test started, by the handle it holds.
    killed.child.kill().unwrap();
    killed.child.wait().unwrap();
    assert!(left.join("objects").is_dir(), "a killed run leaves its own");

    // Its scripted turn waits for its own snapshot, not for the one left.
    let mut working = working_until(world.turn(Driver::Claude), &release);
    working.steps.retain(|step| step.get("snapshots").is_none());
    let working = working.spawn();
    wait_until("the second run to remove what the first left", || {
        !left.exists() && taken(&world.snapshot_dirs()) == 1
    });
    let own = world.snapshot_dirs().remove(0);

    let mut next = world.turn(Driver::Claude);
    next.steps.retain(|step| step.get("snapshots").is_none());
    next.run();
    assert_eq!(world.snapshot_dirs(), [own], "a working run's are kept");
    std::fs::write(&release, "").unwrap();
    working.finish();
    assert_eq!(world.snapshot_dirs(), Vec::<PathBuf>::new());
}

#[test]
fn a_leftover_its_owner_never_locked_is_removed_once_it_is_old() {
    let world = World::new("unlocked");
    let [old, new] = ["old", "new"].map(|name| world.path(&format!("tmp/{SNAPSHOT_DIR}{name}")));
    // llmlint: ignore-block[tests_mirror_real_usage] Only a run killed in the instant between making its directory and locking it leaves one without a lock. Nothing a run does or shows marks that instant, so no command, option or signal can be timed to it; the empty directory such a run leaves, and its age, are made on disk instead.
    for dir in [&old, &new] {
        std::fs::create_dir(dir).unwrap();
    }
    world.sh(&format!("touch -t 202601010000 '{}'", old.display()));
    // llmlint: ignore-end[tests_mirror_real_usage]
    let ran = world
        .turn(Driver::Claude)
        .call("write", "echo four >> a.txt")
        .run();
    assert_eq!(ran.only_change().files(), ["modified a.txt +1 -0"]);
    assert_eq!(world.snapshot_dirs(), [new], "its owner may be locking it");
}

/// What a killed run left, moved elsewhere by its user and linked from where it
/// was: a link leads to what is no capture's to remove.
#[test]
fn a_leftover_moved_away_and_linked_is_left_where_it_is() {
    let world = World::new("linked");
    let release = world.path("release");
    let mut killed = working_until(world.turn(Driver::Claude), &release).spawn();
    let left = || {
        let mut dirs = world.snapshot_dirs();
        dirs.retain(|dir| dir.join("taken").exists());
        dirs.pop()
    };
    wait_until("the run's snapshot", || left().is_some());
    let link = left().unwrap();
    // The process this test started, by the handle it holds.
    killed.child.kill().unwrap();
    killed.child.wait().unwrap();
    std::fs::write(&release, "").unwrap();
    let kept = world.path("kept");
    world.sh(&format!(
        "mv '{link}' '{kept}'; ln -s '{kept}' '{link}'",
        link = link.display(),
        kept = kept.display()
    ));

    let mut next = world.turn(Driver::Claude);
    next.steps.retain(|step| step.get("snapshots").is_none());
    next.run();
    assert!(kept.join("objects").is_dir(), "what the link leads to");
    assert_eq!(world.snapshot_dirs(), [link]);
}

/// A domain whose sealed runs are started by hand in live areas of it.
struct SealedWorld {
    world: World,
    config: PathBuf,
    domain: Domain,
}

impl SealedWorld {
    fn new(tag: &str) -> Self {
        let world = World::outside_git(tag);
        let config = world.path("domain.toml");
        // llmlint: ignore-block[e2e_not_mocked] As `harness_bin`: the paid Claude Code alone is replaced, through the variant's `bin`.
        let text = format!(
            "domain = 'hidden'\nharnesses = ['claude-code:cleared']\nhistory = true\n\
             [domains.hidden]\nroot = {root:?}\nkey = {{file = {key:?}}}\nbilling = 'api-key'\n\
             [harness.claude-code.variant.cleared]\nbin = {mock:?}\nbilling = 'api-key'\n\
             cleared_domains = ['hidden']\n",
            root = world.path("domain"),
            key = world.path("domain/key"),
            mock = workspace_bin("oneharness-mock-harness"),
        );
        // llmlint: ignore-end[e2e_not_mocked]
        std::fs::write(&config, &text).unwrap();
        let parsed: FileConfig = toml::from_str(&text).unwrap();
        let domain = Domain::from_config(&parsed).unwrap().unwrap();
        domain.init().unwrap();
        Self {
            world,
            config,
            domain,
        }
    }

    /// Start a sealed run in `live` whose turn goes on until `release` exists.
    fn spawn(&self, live: &LiveArea, release: &Path) -> Child {
        self.command(live, vec![json!({"sh": until(release)})])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap()
    }

    /// A sealed run in `live`, from its work directory, whose turn plays `steps`.
    fn command(&self, live: &LiveArea, mut steps: Vec<Value>) -> Command {
        steps.push(json!({"say": {"type": "result", "result": ANSWER}}));
        let script = self.world.path("sealed-turn.json");
        std::fs::write(&script, serde_json::to_vec(&steps).unwrap()).unwrap();
        let mut command = Command::new(workspace_bin("oneharness"));
        for (name, _) in std::env::vars_os() {
            let shown = name.to_string_lossy();
            if shown.starts_with("ONEHARNESS_") || shown.starts_with("MOCK_") {
                command.env_remove(&name);
            }
        }
        command
            .args(["run", "--config"])
            .arg(&self.config)
            .args(["--prompt", "go", "--timeout", "120", "--format", "json"])
            .envs(live.child_env())
            .env("ANTHROPIC_API_KEY", "synthetic-key")
            .env("MOCK_CLAUDE_VERSION", oneharness_e2e::SEALED_CLAUDE_VERSION)
            .env(
                "MOCK_BILLING_ACCOUNT",
                r#"{"apiKeySource":"ANTHROPIC_API_KEY","apiProvider":"firstParty","tokenSource":"none"}"#,
            )
            .env("MOCK_TURN_STEPS", &script)
            .current_dir(live.work_dir())
            .stdin(Stdio::null());
        command
    }

    /// The one snapshot directory `live` holds, once a snapshot is in it.
    fn snapshots_in(live: &LiveArea) -> PathBuf {
        let tmp = live.path().join("tmp");
        let taken = || {
            snapshot_dirs_in(&tmp)
                .into_iter()
                .find(|dir| dir.join("taken").exists())
        };
        wait_until("a sealed run's snapshot", || taken().is_some());
        taken().unwrap()
    }
}

#[test]
fn what_a_killed_sealed_run_left_in_its_domain_is_removed_by_the_next() {
    let sealed = SealedWorld::new("sealed-kill");
    let release = sealed.world.path("release");
    let [first, second, third] =
        ["first", "second", "third"].map(|name| sealed.domain.open_live(name).unwrap());
    let mut killed = sealed.spawn(&first, &release);
    let left = SealedWorld::snapshots_in(&first);
    assert_private(&left);
    // The process this test started, by the handle it holds.
    killed.kill().unwrap();
    killed.wait().unwrap();
    assert!(left.exists(), "a killed run leaves its own");

    let mut working = sealed.spawn(&second, &release);
    let kept = SealedWorld::snapshots_in(&second);
    assert!(!left.exists(), "another area's leftover is removed");
    let mut next = sealed.spawn(&third, &release);
    let own = SealedWorld::snapshots_in(&third);
    assert!(kept.join("taken").exists(), "a working run's are kept");
    assert_eq!(sealed.world.snapshot_dirs(), Vec::<PathBuf>::new());

    std::fs::write(&release, "").unwrap();
    assert!(working.wait().unwrap().success() && next.wait().unwrap().success());
    assert!(!kept.exists() && !own.exists());
}

/// A sealed run working in its live area itself, whose domain lies in a
/// repository that ignores it: what the area keeps for itself is no change, and
/// the repository around the domain is not the run's.
#[test]
fn a_sealed_run_covers_its_whole_area_but_the_area_s_own_directories() {
    let sealed = SealedWorld::new("sealed-area");
    sealed
        .world
        .sh("cd ..; git init -q .; echo '*' > .gitignore");
    let live = sealed.domain.open_live("area").unwrap();
    let tmp = live.path().join("tmp");
    let taken = |reach: usize| json!({"snapshots": {"under": tmp, "reach": reach}});
    let call = |id: &str, script: &str| {
        [
            json!({"say": Driver::Claude.call_begins(id, false)}),
            json!({"sh": format!("cd '{}'; {script}", live.path().display())}),
            json!({"say": Driver::Claude.call_ends(id, false)}),
        ]
    };
    let mut steps = vec![taken(1)];
    steps.extend(call(
        "own",
        "mkdir -p tmp harness; echo x > tmp/x.txt; echo x > harness/x.txt",
    ));
    steps.push(taken(2));
    steps.extend(call("work", "echo made > made.txt"));
    let run = sealed
        .command(&live, steps)
        .args(["--stream", "--events", "--cwd"])
        .arg(live.path())
        .output()
        .unwrap();
    assert!(run.status.success(), "{run:?}");
    let changes: Vec<Value> = json_lines(&String::from_utf8(run.stdout).unwrap())
        .into_iter()
        .filter(|line| line["event"]["kind"] == "files_changed")
        .collect();
    assert_eq!(changes.len(), 1, "{changes:#?}");
    assert!(changes[0]["event"]["chars"].as_u64().unwrap() > 100);
}

/// What git complains of can name a sealed run's files, so nobody outside is
/// told more than that its changes could not be read.
#[test]
fn why_a_sealed_run_s_changes_could_not_be_read_is_withheld() {
    let sealed = SealedWorld::new("sealed-why");
    let live = sealed.domain.open_live("why").unwrap();
    let path = a_git_that_fails(&sealed.world, "init", "echo ledger-of-names >&2; exit 3");
    let run = sealed
        .command(&live, Vec::new())
        .arg("--events")
        .env("PATH", path)
        .output()
        .unwrap();
    assert!(run.status.success(), "{run:?}");
    let said = String::from_utf8(run.stderr).unwrap();
    assert!(said.contains("could not read what changed"), "{said}");
    assert!(!said.contains("ledger-of-names"), "{said}");
    let report: Value = serde_json::from_slice(&run.stdout).unwrap();
    assert_eq!(report["results"][0]["events"][0]["kind"], "files_changed");
}

/// History recorded by the published 0.42.0, the release before file changes
/// were recorded, reads whole through every history command.
#[test]
fn history_recorded_before_file_changes_were_reads_whole() {
    let store = ScratchDir::new("changes-v0-42").unwrap();
    let project = store.join("work-notes");
    std::fs::create_dir(&project).unwrap();
    let history = |args: &[&str]| {
        let mut command = Command::new(workspace_bin("oneharness"));
        for (name, _) in std::env::vars_os() {
            if name.to_string_lossy().starts_with("ONEHARNESS_") {
                command.env_remove(&name);
            }
        }
        command
            .env("ONEHARNESS_NO_CONFIG", "1")
            .arg("history")
            .args(args)
            .arg("--history-dir")
            .arg(store.path());
        command
    };
    let oneharness = |args: &[&str]| {
        let output = history(args).output().unwrap();
        assert!(output.status.success(), "{args:?}: {output:?}");
        String::from_utf8(output.stdout).unwrap()
    };
    let recorded = [
        (
            "claude-notes",
            include_str!("fixtures/history-v0.42.0/claude.jsonl"),
        ),
        (
            "codex-notes",
            include_str!("fixtures/history-v0.42.0/codex.jsonl"),
        ),
    ];
    for (_, text) in recorded {
        let run = json_lines(text).pop().unwrap();
        let session = run["session"].as_str().unwrap();
        std::fs::write(project.join(format!("{session}.jsonl")), text).unwrap();
    }
    oneharness(&["reindex"]);

    let scope = ["--all-time", "--all-projects", "--format", "json"];
    let listed: Value =
        serde_json::from_str(&oneharness(&[&["list"], &scope[..]].concat())).unwrap();
    // It follows the store until it is stopped, so it is once it has read both.
    let mut watch = history(&["watch", "--all-time", "--all-projects", "--events"])
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut watched: Vec<Value> = Vec::new();
    for line in BufReader::new(watch.stdout.take().unwrap()).lines() {
        watched.push(serde_json::from_str(&line.unwrap()).unwrap());
        if watched
            .iter()
            .filter(|line| line["type"] == "record")
            .count()
            == recorded.len()
        {
            break;
        }
    }
    watch.kill().unwrap();
    watch.wait().unwrap();
    for (name, text) in recorded {
        let lines = json_lines(text);
        let run = lines.last().unwrap();
        let events: Vec<Value> = lines
            .iter()
            .filter(|line| line["type"] == "event")
            .map(|line| line["event"].clone())
            .collect();
        assert!(events.iter().any(|event| event["kind"] == "message"));
        assert!(events.iter().any(|event| event["kind"] == "tool_call"));

        assert!(listed
            .to_string()
            .contains(run["session"].as_str().unwrap()));
        let id = run["history_id"].as_str().unwrap();
        let shown = oneharness(&["show", id, "--format", "json"]);
        let shown: Value = serde_json::from_str(&shown).unwrap();
        assert_eq!(shown[0]["events"], json!(events), "{name}");
        assert_eq!(shown[0]["text"], run["text"], "{name}");
        let text = oneharness(&["show", id, "--format", "text"]);
        assert!(
            text.contains("Looking first.") && text.contains("ls notes"),
            "{text}"
        );
        let streamed: Vec<&Value> = watched
            .iter()
            .filter(|line| line["line"]["run_id"] == id)
            .map(|line| &line["line"]["event"])
            .collect();
        assert_eq!(streamed, events.iter().collect::<Vec<_>>(), "{name}");
    }
}

fn json_lines(text: &str) -> Vec<Value> {
    text.lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}
