//! A session oneharness did not launch records itself into the history store
//! through synced hooks, as a regular history session.
//!
//! Each journey drives the real built `oneharness`: `sync` installing the
//! `post-tool`, `user-prompt`, `user-answer` and `turn-end` events, and `history
//! record` fed the whole Claude Code and Codex hook payloads captured from real
//! interactive sessions (`tests/fixtures/hook-payloads/`). A journey reads the
//! store back the way a consumer does: through `oneharness-core`
//! (`read_user_turns`, `find_session_path`), and through `history list` and
//! `history show`.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use oneharness_core::domain::history::HistoryLabels;
use oneharness_core::io::history::{self as history_io, UserTurn, UserTurnSource};
use oneharness_core::io::scratch::ScratchDir;
use serde_json::{json, Value};

#[path = "../../../tests/profile-scratch/profile_scratch.rs"]
mod profile_scratch;
use profile_scratch::profile_redirect;

const CLAUDE_SESSION: &str = "52beb43b-5782-4a2d-a40b-92439b068006";
const CODEX_SESSION: &str = "01a22a48-d31d-7362-aaa0-f61580f7679e";
/// The events beyond `pre-tool`, in the order the configs below list them.
const NEW_EVENTS: [&str; 4] = ["user-prompt", "user-answer", "post-tool", "turn-end"];

fn workspace_bin(name: &str) -> PathBuf {
    let test_exe = std::env::current_exe().expect("test executable path");
    let profile_dir = test_exe
        .parent()
        .and_then(Path::parent)
        .expect("test executable under <target>/<profile>/deps");
    let path = profile_dir.join(format!("{name}{}", std::env::consts::EXE_SUFFIX));
    assert!(
        path.is_file(),
        "{} is not built; run this suite through its Nx target (`just e2e`)",
        path.display()
    );
    path
}

fn oneharness_bin() -> PathBuf {
    workspace_bin("oneharness")
}

// llmlint: ignore-block[e2e_not_mocked] Two journeys need a harness that oneharness itself launches: the deterministic gate cannot run the paid, authenticated CLIs, so the repository's mock harness stands in for the harness process alone, at the real `--bin` seam. It fires its hook the way a harness does (`MOCK_HOOK_COMMAND`, through the shell, the captured payload on stdin), with a payload captured whole from a real Claude Code session (`tests/fixtures/hook-payloads/`).
/// `--bin` naming the mock harness for `harness`.
fn mock_harness_bin(harness: &str) -> String {
    format!(
        "{harness}={}",
        workspace_bin("oneharness-mock-harness").display()
    )
}
// llmlint: ignore-end[e2e_not_mocked]

/// A whole captured payload, byte for byte.
fn fixture(name: &str) -> Vec<u8> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/hook-payloads")
        .join(name);
    std::fs::read(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

fn prompt_of(name: &str) -> String {
    let payload: Value = serde_json::from_slice(&fixture(name)).unwrap();
    payload["prompt"].as_str().unwrap().to_string()
}

/// One journey's hermetic world: its own store, user config, home and working
/// directory, all in scratch it owns, and no ambient `ONEHARNESS_*` variable
/// (a suite run under `oneharness run` would otherwise carry the launched-run
/// marker into every child).
struct World {
    scratch: ScratchDir,
}

impl World {
    fn new(tag: &str) -> World {
        let scratch = ScratchDir::new(&format!("recorded-{tag}")).unwrap();
        for dir in ["work", "home", "store"] {
            std::fs::create_dir_all(scratch.join(dir)).unwrap();
        }
        std::fs::write(scratch.join("user.toml"), "").unwrap();
        World { scratch }
    }

    fn store(&self) -> PathBuf {
        self.scratch.join("store")
    }

    fn work(&self) -> PathBuf {
        self.scratch.join("work")
    }

    fn home(&self) -> PathBuf {
        self.scratch.join("home")
    }

    /// `program` in this world's environment — its per-user state dir under
    /// `home/state` on every platform — with the store named by
    /// `ONEHARNESS_HISTORY_DIR` and the directory holding the binary under
    /// test first on `PATH`, so a hook's `oneharness` is this build.
    fn command(&self, program: impl AsRef<std::ffi::OsStr>) -> Command {
        let mut command = Command::new(program);
        for (var, _) in std::env::vars_os() {
            if var.to_string_lossy().starts_with("ONEHARNESS_") {
                command.env_remove(var);
            }
        }
        let bin_dir = oneharness_bin().parent().unwrap().to_path_buf();
        let path = std::env::join_paths(std::iter::once(bin_dir).chain(std::env::split_paths(
            &std::env::var_os("PATH").unwrap_or_default(),
        )))
        .unwrap();
        command
            .current_dir(self.work())
            .env("PATH", path)
            .env("HOME", self.home())
            .env("USERPROFILE", self.home())
            .env("XDG_CONFIG_HOME", self.home().join(".config"))
            .env("XDG_STATE_HOME", self.home().join("state"))
            // Windows's per-user state dir: unset, the default store would be
            // the host's real `%LOCALAPPDATA%\oneharness\history`.
            .env("LOCALAPPDATA", self.home().join("state"))
            .env("ONEHARNESS_CONFIG", self.scratch.join("user.toml"))
            .env("ONEHARNESS_HISTORY_DIR", self.store());
        command
    }

    /// The binary under test with `args`, `stdin` piped in.
    fn oh(&self, args: &[&str], stdin: &[u8]) -> Output {
        self.oh_with(self.command(oneharness_bin()), args, stdin)
    }

    fn oh_with(&self, mut command: Command, args: &[&str], stdin: &[u8]) -> Output {
        command.args(args);
        run_with_stdin(command, stdin)
    }

    /// `history record <harness>` on a fixture, held to the hook contract: it
    /// recorded (exit 0) and wrote nothing to stdout.
    fn record(&self, harness: &str, name: &str) {
        let output = self.oh(&["history", "record", harness], &fixture(name));
        assert_hook_ok(&output, name);
    }

    /// `history show <session>` as JSON entries.
    fn show(&self, session: &str) -> Vec<Value> {
        let output = self.oh(
            &[
                "history",
                "show",
                session,
                "--all-projects",
                "--format",
                "json",
            ],
            b"",
        );
        assert!(output.status.success(), "{}", describe(&output));
        serde_json::from_slice(&output.stdout).unwrap()
    }

    fn list(&self) -> Vec<Value> {
        let output = self.oh(
            &["history", "list", "--all-projects", "--format", "json"],
            b"",
        );
        assert!(output.status.success(), "{}", describe(&output));
        serde_json::from_slice(&output.stdout).unwrap()
    }

    fn turns(&self, session: &str) -> Vec<UserTurn> {
        history_io::read_user_turns(&self.store(), session).unwrap()
    }
}

fn run_with_stdin(mut command: Command, stdin: &[u8]) -> Output {
    use std::io::Write;

    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn");
    // A hook that never reads its payload (the project's own `true` hook) may
    // exit first; a harness ignores the closed pipe, and so does this.
    match child.stdin.take().unwrap().write_all(stdin) {
        Err(error) if error.kind() != std::io::ErrorKind::BrokenPipe => panic!("stdin: {error}"),
        _ => {}
    }
    child.wait_with_output().unwrap()
}

fn describe(output: &Output) -> String {
    format!(
        "exit {:?}\nstdout: {}\nstderr: {}",
        output.status.code(),
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
}

fn assert_hook_ok(output: &Output, what: &str) {
    assert_eq!(
        output.status.code(),
        Some(0),
        "{what}: {}",
        describe(output)
    );
    assert!(
        output.stdout.is_empty(),
        "{what}: stdout must stay empty: {}",
        describe(output)
    );
}

/// Each turn as `(text, source)`.
fn texts(turns: &[UserTurn]) -> Vec<(String, UserTurnSource)> {
    turns
        .iter()
        .map(|turn| (turn.text.clone(), turn.source))
        .collect()
}

/// One event as `(kind, tool name, tool call id)`.
type Call = (String, String, String);

/// Each shown entry as `(prompt, its events)`.
fn shown(entries: &[Value]) -> Vec<(String, Vec<Call>)> {
    entries
        .iter()
        .map(|entry| {
            let events = entry["events"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|event| {
                    (
                        event["kind"].as_str().unwrap_or_default().to_string(),
                        event["name"].as_str().unwrap_or_default().to_string(),
                        event["tool_call_id"]
                            .as_str()
                            .unwrap_or_default()
                            .to_string(),
                    )
                })
                .collect();
            (
                entry["prompt"].as_str().unwrap_or_default().to_string(),
                events,
            )
        })
        .collect()
}

fn call(kind: &str, name: &str, id: &str) -> Call {
    (kind.to_string(), name.to_string(), id.to_string())
}

fn read_json(path: &Path) -> Value {
    serde_json::from_str(&std::fs::read_to_string(path).unwrap())
        .unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

/// Every file under `dir`, relative, with its bytes.
fn tree(dir: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    fn walk(root: &Path, dir: &Path, out: &mut BTreeMap<PathBuf, Vec<u8>>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries {
            let path = entry.unwrap().path();
            if path.is_dir() {
                walk(root, &path, out);
            } else {
                out.insert(
                    path.strip_prefix(root).unwrap().to_path_buf(),
                    std::fs::read(&path).unwrap(),
                );
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(dir, dir, &mut out);
    out
}

const RECORD_ENTRIES: &str = r#"
[[sync.hooks]]
command = "oneharness history record {harness}"
event = "user-prompt"

[[sync.hooks]]
command = "oneharness history record {harness}"
event = "user-answer"

[[sync.hooks]]
command = "oneharness history record {harness}"
event = "post-tool"

[[sync.hooks]]
command = "oneharness history record {harness}"
event = "turn-end"
"#;

/// A `post-tool` entry with a matcher of its own, which lands as written.
const MATCHED_POST_ENTRY: &str = r#"
[[sync.hooks]]
command = "after {harness}"
event = "post-tool"
matcher = "Bash"
"#;

const GATE_ENTRY: &str = r#"
[[sync.hooks]]
command = "gate {harness}"
matcher = "Bash"
"#;

/// The project's own `Stop` hook, declared before any sync: a command that
/// exists, so a journey that fires every `Stop` hook runs it too.
fn project_stop() -> Value {
    json!({ "hooks": [ { "type": "command", "command": "true" } ] })
}

/// A project directory holding `config` and a Claude Code settings file whose
/// own `Stop` hook predates the sync.
fn project(world: &World, name: &str, config: &str) -> PathBuf {
    let dir = world.scratch.join(name);
    std::fs::create_dir_all(dir.join(".claude")).unwrap();
    std::fs::write(dir.join("oneharness.toml"), config).unwrap();
    std::fs::write(
        dir.join(".claude/settings.json"),
        serde_json::to_string_pretty(&json!({ "hooks": { "Stop": [project_stop()] } })).unwrap(),
    )
    .unwrap();
    dir
}

fn sync(world: &World, dir: &Path, extra: &[&str]) -> Output {
    let mut command = world.command(oneharness_bin());
    command.current_dir(dir);
    let mut args = vec!["sync", "--format", "json"];
    args.extend_from_slice(extra);
    world.oh_with(command, &args, b"")
}

/// The hook groups a written file holds on one native event.
fn groups<'a>(file: &'a Value, event: &str) -> &'a [Value] {
    file["hooks"][event].as_array().map_or(&[], Vec::as_slice)
}

/// The record command's group on one event, with its matcher.
fn record_group<'a>(
    file: &'a Value,
    event: &str,
    harness: &str,
    matcher: Option<&str>,
) -> &'a Value {
    let command = format!("oneharness history record {harness}");
    groups(file, event)
        .iter()
        .find(|group| {
            group["hooks"][0]["command"] == command.as_str()
                && group.get("matcher").and_then(Value::as_str) == matcher
        })
        .unwrap_or_else(|| panic!("no `{command}` group on {event} matching {matcher:?}: {file:#}"))
}

/// What a sync of the five entries installs, held to the contract at either
/// scope: every new event on its native event in Claude Code's and Codex's
/// files, the project's own `Stop` hook untouched beside it, the pre-tool entry
/// exactly as before, and every other harness naming each new event under
/// `unsupported_hooks` with a stderr warning — while `--check` passes.
fn assert_installed(report: &Output, claude: &Value, codex: &Value) {
    assert_eq!(report.status.code(), Some(0), "{}", describe(report));
    let json: Value = serde_json::from_slice(&report.stdout).unwrap();
    let stderr = String::from_utf8_lossy(&report.stderr);
    for (file, harness, question) in [
        (claude, "claude-code", "AskUserQuestion"),
        (codex, "codex", "request_user_input"),
    ] {
        record_group(file, "UserPromptSubmit", harness, None);
        record_group(file, "PostToolUse", harness, Some(question));
        record_group(file, "PostToolUse", harness, None);
        record_group(file, "Stop", harness, None);
        assert!(
            groups(file, "PostToolUse").contains(&json!({
                "matcher": "Bash",
                "hooks": [ { "type": "command", "command": format!("after {harness}") } ],
            })),
            "a post-tool matcher lands as written: {file:#}"
        );
        assert_eq!(
            groups(file, "PreToolUse"),
            [
                json!({ "matcher": "Bash", "hooks": [ { "type": "command", "command": format!("gate {harness}") } ] })
            ],
            "the pre-tool entry renders exactly as before: {file:#}"
        );
    }
    assert_eq!(groups(claude, "Stop")[0], project_stop(), "{claude:#}");
    assert_eq!(groups(claude, "Stop").len(), 2, "{claude:#}");
    for result in json["results"].as_array().unwrap() {
        let harness = result["harness"].as_str().unwrap();
        let unsupported = result["unsupported_hooks"].as_array().unwrap();
        if matches!(harness, "claude-code" | "codex") {
            assert!(unsupported.is_empty(), "{harness}: {result:#}");
            continue;
        }
        let events: Vec<&str> = unsupported
            .iter()
            .map(|hook| hook["event"].as_str().unwrap())
            .collect();
        let mut expected = NEW_EVENTS.to_vec();
        expected.push("post-tool");
        assert_eq!(events, expected, "{harness}: {result:#}");
        for hook in unsupported {
            let event = hook["event"].as_str().unwrap();
            assert!(!hook["reason"].as_str().unwrap().is_empty(), "{hook}");
            assert!(
                stderr.contains(&format!(
                    "event `{event}` has no native hook in harness `{harness}` and was NOT installed"
                )),
                "{harness} {event}: {stderr}"
            );
        }
    }
}

#[test]
fn sync_installs_each_new_event_beside_the_projects_own_hooks_and_reports_the_rest() {
    let world = World::new("sync-project");
    let config = format!("{RECORD_ENTRIES}{MATCHED_POST_ENTRY}{GATE_ENTRY}");
    let all = project(&world, "all", &config);
    let gate_only = project(&world, "gate-only", GATE_ENTRY);

    let report = sync(&world, &all, &[]);
    assert_installed(
        &report,
        &read_json(&all.join(".claude/settings.json")),
        &read_json(&all.join(".codex/hooks.json")),
    );
    let check = sync(&world, &all, &["--check"]);
    assert_eq!(check.status.code(), Some(0), "{}", describe(&check));
    // The text view names each one too, under its harness.
    let mut text = world.command(oneharness_bin());
    text.current_dir(&all);
    let text = world.oh_with(text, &["sync", "--check", "--format", "text"], b"");
    assert_eq!(text.status.code(), Some(0), "{}", describe(&text));
    let stdout = String::from_utf8_lossy(&text.stdout);
    let goose = stdout.split("goose:\n").nth(1).unwrap_or_default();
    for event in NEW_EVENTS {
        assert!(
            goose.contains(&format!("  unsupported hook ({event}): ")),
            "{event}: {stdout}"
        );
    }
    assert!(stdout.ends_with("check: in sync\n"), "{stdout}");

    // Where only pre-tool lands (every harness but Claude Code and Codex), the
    // files are byte for byte what a config holding the pre-tool entry alone
    // writes.
    assert_eq!(sync(&world, &gate_only, &[]).status.code(), Some(0));
    let (with_events, alone) = (tree(&all), tree(&gate_only));
    let other_files: Vec<_> = alone
        .keys()
        .filter(|path| !path.starts_with(".claude") && !path.starts_with(".codex"))
        .filter(|path| {
            path.file_name()
                .is_some_and(|name| name != "oneharness.toml")
        })
        .collect();
    assert!(other_files.len() >= 6, "{other_files:?}");
    for path in other_files {
        assert_eq!(
            String::from_utf8_lossy(&with_events[path]),
            String::from_utf8_lossy(&alone[path]),
            "{}",
            path.display()
        );
    }
}

#[test]
fn global_sync_installs_each_new_event_into_the_user_files() {
    let world = World::new("sync-global");
    let dir = project(
        &world,
        "global",
        &format!("{RECORD_ENTRIES}{MATCHED_POST_ENTRY}{GATE_ENTRY}"),
    );
    let user_claude = world.home().join(".claude/settings.json");
    std::fs::create_dir_all(user_claude.parent().unwrap()).unwrap();
    std::fs::write(
        &user_claude,
        json!({ "hooks": { "Stop": [project_stop()] } }).to_string(),
    )
    .unwrap();

    let report = sync(&world, &dir, &["--global"]);
    assert_installed(
        &report,
        &read_json(&user_claude),
        &read_json(&world.home().join(".codex/hooks.json")),
    );
    let check = sync(&world, &dir, &["--global", "--check"]);
    assert_eq!(check.status.code(), Some(0), "{}", describe(&check));
}

#[test]
fn a_matcher_beside_an_event_oneharness_matches_is_a_usage_error() {
    let world = World::new("sync-matcher");
    for event in ["user-prompt", "user-answer", "turn-end"] {
        let dir = project(
            &world,
            event,
            &format!("[[sync.hooks]]\ncommand = \"x\"\nevent = \"{event}\"\nmatcher = \"Bash\"\n"),
        );
        let output = sync(&world, &dir, &[]);
        assert_eq!(
            output.status.code(),
            Some(2),
            "{event}: {}",
            describe(&output)
        );
        assert!(
            String::from_utf8_lossy(&output.stderr).contains("takes no `matcher`"),
            "{event}: {}",
            describe(&output)
        );
        assert_eq!(
            read_json(&dir.join(".claude/settings.json")),
            json!({ "hooks": { "Stop": [project_stop()] } }),
            "{event}: a refused sync writes nothing"
        );
    }
    // An event no harness has is refused the same way, naming it.
    let dir = project(
        &world,
        "unknown-event",
        "[[sync.hooks]]\ncommand = \"x\"\nevent = \"after-lunch\"\n",
    );
    let output = sync(&world, &dir, &[]);
    assert_eq!(output.status.code(), Some(2), "{}", describe(&output));
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("after-lunch"),
        "{}",
        describe(&output)
    );
    assert_eq!(
        read_json(&dir.join(".claude/settings.json")),
        json!({ "hooks": { "Stop": [project_stop()] } }),
        "a refused sync writes nothing"
    );
    assert!(!dir.join(".codex").exists());
}

/// The Claude Code payloads, in the order a session fired them: a multi-line
/// prompt, a Bash call, the question tool's completion (one picked option, one
/// free-text answer), a Bash call after it, and the turn's end.
const CLAUDE_JOURNEY: [&str; 5] = [
    "claude-code-user-prompt-submit.json",
    "claude-code-post-tool-use-bash.json",
    "claude-code-post-tool-use-ask-user-question.json",
    "claude-code-post-tool-use-bash-after-answer.json",
    "claude-code-stop.json",
];

/// The Codex payloads: a prompt, a Bash call's pre- and post-tool payloads, the
/// question tool's (`request_user_input`) pre- and post-tool payloads, and a
/// turn end.
const CODEX_JOURNEY: [&str; 6] = [
    "codex-user-prompt-submit.json",
    "codex-pre-tool-use-bash.json",
    "codex-post-tool-use-bash.json",
    "codex-pre-tool-use-request-user-input.json",
    "codex-post-tool-use-request-user-input.json",
    "codex-stop-after-answer.json",
];

#[test]
fn history_record_turns_each_prompt_and_answer_into_a_turn_of_the_harness_session() {
    let world = World::new("journey");
    for name in CLAUDE_JOURNEY {
        world.record("claude-code", name);
    }
    for name in CODEX_JOURNEY {
        world.record("codex", name);
    }
    // The pre-tool payloads too, fed to the Claude Code session after their calls.
    for name in [
        "claude-code-pre-tool-use-bash.json",
        "claude-code-pre-tool-use-ask-user-question.json",
        "claude-code-pre-tool-use-bash-after-answer.json",
    ] {
        world.record("claude-code", name);
    }
    // More prompts in the same session: one after the Stop above, a Bash call
    // in its turn, then one while that turn is still open (no Stop between),
    // and a Bash call in that newest turn. Each is the captured payload with
    // only its prompt, or its call id, changed.
    let after_stop = "Now the second thing:\n  keep the  spacing,\ttabs and \u{e9}.\n";
    let while_open = "And a third,\r\nsent before the second turn ended.";
    let prompt = |text: &str| {
        edited("claude-code-user-prompt-submit.json", |payload| {
            payload["prompt"] = json!(text);
        })
    };
    let bash = |id: &str| {
        edited("claude-code-post-tool-use-bash.json", |payload| {
            payload["tool_use_id"] = json!(id);
        })
    };
    for (payload, what) in [
        (prompt(after_stop), "a prompt after Stop"),
        (bash("toolu_second_turn_bash"), "the second turn's call"),
        (prompt(while_open), "a prompt while a turn is open"),
        (bash("toolu_third_turn_bash"), "the third turn's call"),
        (fixture("claude-code-stop.json"), "the last Stop"),
    ] {
        assert_hook_ok(
            &world.oh(&["history", "record", "claude-code"], &payload),
            what,
        );
    }

    let claude = world.turns(CLAUDE_SESSION);
    assert_eq!(
        texts(&claude),
        [
            (prompt_of(CLAUDE_JOURNEY[0]), UserTurnSource::Prompt),
            ("Large".to_string(), UserTurnSource::Answer),
            (
                "Roughly oval, with one flat edge".to_string(),
                UserTurnSource::Answer
            ),
            (after_stop.to_string(), UserTurnSource::Prompt),
            (while_open.to_string(), UserTurnSource::Prompt),
        ],
        "every prompt and answer, byte for byte, in the order each began"
    );
    assert!(claude[0].text.contains('\n'), "the prompt is multi-line");
    assert!(claude.windows(2).all(|pair| pair[0].at <= pair[1].at));
    assert!(claude.iter().all(|turn| turn.labels.is_empty()));
    assert_eq!(
        texts(&world.turns(CODEX_SESSION)),
        [
            (prompt_of(CODEX_JOURNEY[0]), UserTurnSource::Prompt),
            ("Red (Recommended)".to_string(), UserTurnSource::Answer),
            ("A ripe mango, please".to_string(), UserTurnSource::Answer),
        ]
    );
    assert!(world.turns("no-session-recorded-this").is_empty());

    for session in [CLAUDE_SESSION, CODEX_SESSION] {
        let path = history_io::find_session_path(&world.store(), None, session)
            .unwrap()
            .unwrap_or_else(|| panic!("{session} has no session file"));
        assert_eq!(path.file_stem().unwrap(), session);
    }

    // The tool calls fed during each turn are that turn's events; the late
    // pre-tool payloads find their calls already recorded and add nothing.
    assert_eq!(
        shown(&world.show(CLAUDE_SESSION)),
        [
            (
                prompt_of(CLAUDE_JOURNEY[0]),
                vec![
                    call("tool_call", "Bash", "toolu_01K7mFeTKf4WSZAeLWga7LsQ"),
                    call("tool_result", "Bash", "toolu_01K7mFeTKf4WSZAeLWga7LsQ"),
                    call(
                        "tool_call",
                        "AskUserQuestion",
                        "toolu_01Rxkj7t2HEwjQpCp2t8hAHm"
                    ),
                    call(
                        "tool_result",
                        "AskUserQuestion",
                        "toolu_01Rxkj7t2HEwjQpCp2t8hAHm"
                    ),
                ]
            ),
            ("Large".to_string(), vec![]),
            (
                "Roughly oval, with one flat edge".to_string(),
                vec![
                    call("tool_call", "Bash", "toolu_014A48Vp3GR4vfmVdHxYDMCD"),
                    call("tool_result", "Bash", "toolu_014A48Vp3GR4vfmVdHxYDMCD"),
                ]
            ),
            (
                after_stop.to_string(),
                vec![
                    call("tool_call", "Bash", "toolu_second_turn_bash"),
                    call("tool_result", "Bash", "toolu_second_turn_bash"),
                ]
            ),
            (
                while_open.to_string(),
                vec![
                    call("tool_call", "Bash", "toolu_third_turn_bash"),
                    call("tool_result", "Bash", "toolu_third_turn_bash"),
                ]
            ),
        ]
    );
    let codex = shown(&world.show(CODEX_SESSION));
    assert_eq!(codex[0].1.len(), 4, "{codex:?}");
    assert_eq!(
        codex[0].1[0],
        call(
            "tool_call",
            "Bash",
            "exec-9dfdacd0-d1fe-458a-abdf-6d63a698e220"
        )
    );
    assert_eq!(codex.len(), 3, "{codex:?}");

    let listed = world.list();
    assert_eq!(listed.len(), 2, "{listed:#?}");
    for session in &listed {
        assert_eq!(
            session["labels"]["oneharness.recorded"], "hooks",
            "{session:#}"
        );
    }
}

#[test]
fn input_that_is_no_payload_and_a_store_that_cannot_be_written_exit_1_and_record_nothing() {
    let world = World::new("refusals");
    world.record("claude-code", "claude-code-user-prompt-submit.json");
    let before = tree(&world.store());

    for (harness, stdin) in [
        ("claude-code", b"not a payload".to_vec()),
        ("claude-code", b"[\"a JSON array\"]".to_vec()),
        ("claude-code", fixture("codex-user-prompt-submit.json")),
        ("codex", fixture("claude-code-post-tool-use-bash.json")),
        ("goose", fixture("claude-code-stop.json")),
    ] {
        let output = world.oh(&["history", "record", harness], &stdin);
        assert_eq!(
            output.status.code(),
            Some(1),
            "{harness}: {}",
            describe(&output)
        );
        assert!(output.stdout.is_empty(), "{}", describe(&output));
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(stderr.contains("hook payload"), "{stderr}");
        assert_eq!(stderr.trim_end().lines().count(), 1, "one line: {stderr}");
    }
    let missing = world.oh(&["history", "record"], b"");
    assert_eq!(missing.status.code(), Some(1), "{}", describe(&missing));
    // A session id that would name a path outside its project directory.
    let mut escaping: Value =
        serde_json::from_slice(&fixture("claude-code-user-prompt-submit.json")).unwrap();
    escaping["session_id"] = json!("../outside");
    let output = world.oh(
        &["history", "record", "claude-code"],
        &serde_json::to_vec(&escaping).unwrap(),
    );
    assert_eq!(output.status.code(), Some(1), "{}", describe(&output));
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("cannot name a session file"),
        "{}",
        describe(&output)
    );
    // A config it cannot load is a reason on stderr and exit 1, never 2.
    let mut unloadable = world.command(oneharness_bin());
    unloadable.env(
        "ONEHARNESS_CONFIG",
        world.scratch.join("no-such-config.toml"),
    );
    let output = world.oh_with(
        unloadable,
        &["history", "record", "claude-code"],
        &fixture("claude-code-user-prompt-submit.json"),
    );
    assert_eq!(output.status.code(), Some(1), "{}", describe(&output));
    assert!(output.stdout.is_empty());
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("no-such-config.toml"),
        "{}",
        describe(&output)
    );
    // Stdin it cannot read (a directory) is the same.
    #[cfg(unix)]
    {
        let mut unreadable = world.command(oneharness_bin());
        unreadable
            .args(["history", "record", "claude-code"])
            .stdin(std::fs::File::open(world.work()).unwrap());
        let output = unreadable.output().unwrap();
        assert_eq!(output.status.code(), Some(1), "{}", describe(&output));
        assert!(output.stdout.is_empty());
        assert!(
            String::from_utf8_lossy(&output.stderr).contains("could not read stdin"),
            "{}",
            describe(&output)
        );
    }
    // The library refuses a session id that names no file, as the verb does.
    let refused = history_io::record_user_turn(
        &world.store(),
        "claude-code",
        "../outside",
        "words",
        HistoryLabels::default(),
    )
    .unwrap_err();
    assert!(
        refused.to_string().contains("cannot name a session file"),
        "{refused}"
    );
    // The library refuses a harness it cannot name, as the verb does.
    let refused = history_io::record_user_turn(
        &world.store(),
        "no-such-harness",
        CLAUDE_SESSION,
        "words",
        HistoryLabels::default(),
    )
    .unwrap_err();
    assert!(refused.to_string().contains("no-such-harness"), "{refused}");
    assert_eq!(
        tree(&world.store()),
        before,
        "a refused payload records nothing"
    );

    // A store under a regular file cannot be created, let alone written.
    let blocker = world.scratch.join("blocker");
    std::fs::write(&blocker, b"").unwrap();
    let mut command = world.command(oneharness_bin());
    command.env("ONEHARNESS_HISTORY_DIR", blocker.join("store"));
    let output = world.oh_with(
        command,
        &["history", "record", "claude-code"],
        &fixture("claude-code-user-prompt-submit.json"),
    );
    assert_eq!(output.status.code(), Some(1), "{}", describe(&output));
    assert!(output.stdout.is_empty());
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("could not access history"),
        "{}",
        describe(&output)
    );
    assert_eq!(std::fs::read(&blocker).unwrap(), b"");
}

#[test]
fn an_open_turn_reads_back_and_a_recorded_turn_never_splits_it() {
    let world = World::new("open-turn");
    world.record("claude-code", "claude-code-user-prompt-submit.json");
    let prompt = prompt_of("claude-code-user-prompt-submit.json");
    assert_eq!(
        texts(&world.turns(CLAUDE_SESSION)),
        [(prompt.clone(), UserTurnSource::Prompt)]
    );

    let labels = HistoryLabels::new(
        [("item".to_string(), "a1".to_string())]
            .into_iter()
            .collect(),
    )
    .unwrap();
    let answer = "Yes — ship it.\nBut not on Friday.";
    history_io::record_user_turn(
        &world.store(),
        "claude-code",
        CLAUDE_SESSION,
        answer,
        labels.clone(),
    )
    .unwrap();
    world.record("claude-code", "claude-code-post-tool-use-bash.json");

    let turns = world.turns(CLAUDE_SESSION);
    assert_eq!(
        texts(&turns),
        [
            (prompt.clone(), UserTurnSource::Prompt),
            (answer.to_string(), UserTurnSource::Recorded),
        ]
    );
    assert_eq!(turns[1].labels, labels);
    assert!(turns[0].labels.is_empty());

    // The tool call still belongs to the open prompt turn, shown in flight.
    let entries = world.show(CLAUDE_SESSION);
    assert_eq!(entries.len(), 2, "{entries:#?}");
    assert_eq!(entries[0]["prompt"], answer);
    assert_eq!(entries[0]["labels"]["item"], "a1");
    assert_eq!(entries[1]["type"], "incomplete", "{entries:#?}");
    assert_eq!(
        shown(&entries[1..])[0].1,
        [
            call("tool_call", "Bash", "toolu_01K7mFeTKf4WSZAeLWga7LsQ"),
            call("tool_result", "Bash", "toolu_01K7mFeTKf4WSZAeLWga7LsQ"),
        ]
    );

    // A session with no file: the recorded turn creates it.
    history_io::record_user_turn(
        &world.store(),
        "codex",
        "fresh-session",
        "only words",
        HistoryLabels::default(),
    )
    .unwrap();
    assert_eq!(
        texts(&world.turns("fresh-session")),
        [("only words".to_string(), UserTurnSource::Recorded)]
    );
}

#[test]
fn concurrent_recorders_of_one_store_never_lose_or_join_a_line() {
    let world = World::new("concurrent");
    let template: Value =
        serde_json::from_slice(&fixture("claude-code-user-prompt-submit.json")).unwrap();
    let sessions: Vec<(String, String)> = (0..8)
        .map(|n| {
            (
                format!("concurrent-session-{n}"),
                format!(
                    "Writer {n}, line one.\nWriter {n}, line two: {}\n",
                    "x".repeat(4096)
                ),
            )
        })
        .collect();
    let children: Vec<_> = sessions
        .iter()
        .map(|(session, prompt)| {
            let mut payload = template.clone();
            payload["session_id"] = json!(session);
            payload["prompt"] = json!(prompt);
            let mut command = world.command(oneharness_bin());
            command
                .args(["history", "record", "claude-code"])
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped());
            let mut child = command.spawn().unwrap();
            let stdin = child.stdin.take().unwrap();
            (child, stdin, serde_json::to_vec(&payload).unwrap())
        })
        .collect();
    let recorded: Vec<(String, String)> = sessions[..2]
        .iter()
        .map(|(session, _)| {
            (
                session.clone(),
                format!("Recorded for {session}\nby the test."),
            )
        })
        .collect();
    std::thread::scope(|scope| {
        for (session, text) in &recorded {
            let store = world.store();
            scope.spawn(move || {
                history_io::record_user_turn(
                    &store,
                    "claude-code",
                    session,
                    text,
                    HistoryLabels::default(),
                )
                .unwrap();
            });
        }
        let mut waiting = Vec::new();
        for (child, mut stdin, payload) in children {
            scope.spawn(move || {
                use std::io::Write;
                stdin.write_all(&payload).unwrap();
            });
            waiting.push(child);
        }
        for child in waiting {
            assert_hook_ok(&child.wait_with_output().unwrap(), "concurrent record");
        }
    });

    for (session, prompt) in &sessions {
        let mut got = texts(&world.turns(session));
        got.sort();
        let mut want = vec![(prompt.clone(), UserTurnSource::Prompt)];
        want.extend(
            recorded
                .iter()
                .filter(|(id, _)| id == session)
                .map(|(_, text)| (text.clone(), UserTurnSource::Recorded)),
        );
        want.sort();
        assert_eq!(got, want, "{session}");
        let path = history_io::find_session_path(&world.store(), None, session)
            .unwrap()
            .unwrap();
        let text = std::fs::read_to_string(path).unwrap();
        for line in text.lines() {
            let line: Value = serde_json::from_str(line).unwrap_or_else(|e| panic!("{e}: {line}"));
            if let Some(prompt) = line["prompt"].as_str() {
                assert!(
                    prompt.contains(&session.replace("concurrent-session-", "Writer "))
                        || prompt.contains(session.as_str()),
                    "{session} holds another writer's words: {prompt:?}"
                );
            }
        }
    }
    let listed = world.list();
    assert_eq!(listed.len(), 8, "{listed:#?}");
    assert!(listed
        .iter()
        .all(|session| session["labels"]["oneharness.recorded"] == "hooks"));
}

// llmlint: ignore-block[e2e_not_mocked] The real `oneharness` binary and its history writers run; only the harness process is the repository's mock harness, at the real `--bin` seam, because the deterministic gate cannot run the paid, authenticated CLIs. What the hooks feed `history record` are payloads captured whole from real Claude Code and Codex sessions (`tests/fixtures/hook-payloads/`).
#[test]
fn a_prompt_hook_fired_inside_oneharness_run_records_nothing() {
    let world = World::new("launched");
    let payload = world.scratch.join("payload.json");
    std::fs::write(&payload, fixture("claude-code-user-prompt-submit.json")).unwrap();
    let hook = format!(
        "\"{}\" history record claude-code",
        oneharness_bin().display()
    );
    // Fired from the buffered and the streaming runner alike: each spawns the
    // harness on its own path.
    let run = |name: &str, with_hook: bool, stream: bool| {
        // Config stays on (the world's own, empty), so the hook resolves its
        // store from `ONEHARNESS_HISTORY_DIR` exactly as a hook outside a run.
        let mut command = world.command(oneharness_bin());
        let result = world.scratch.join(format!("{name}-hook.json"));
        if with_hook {
            command
                .env("MOCK_HOOK_COMMAND", &hook)
                .env("MOCK_HOOK_PAYLOAD", &payload)
                .env("MOCK_HOOK_RESULT", &result);
        }
        let store = world.store().display().to_string();
        let bin = mock_harness_bin("claude-code");
        let profiles = world.scratch.join(format!("profiles-{name}"));
        std::fs::create_dir_all(&profiles).unwrap();
        let redirect = profile_redirect(&profiles);
        let mut args = vec![
            "run",
            "--harness",
            "claude-code",
            "--prompt",
            "launched prompt",
            "--bin",
            &bin,
            "--env",
            &redirect,
            "--format",
            "json",
            "--history",
            "--history-dir",
            &store,
            "--history-name",
            name,
        ];
        if stream {
            args.push("--stream");
        }
        let output = world.oh_with(command, &args, b"");
        assert_eq!(output.status.code(), Some(0), "{}", describe(&output));
        if with_hook {
            let fired = read_json(&result);
            assert_eq!(fired["exit"], 0, "{name}: the hook ran: {fired}");
            assert_eq!(fired["stdout"], "", "{name}");
        }
    };
    run("with-hook", true, false);
    run("streamed-hook", true, true);
    run("without-hook", false, false);

    // Nowhere: neither the store the hook names nor the default one.
    let default_store = world.home().join("state/oneharness/history");
    for store in [world.store(), default_store] {
        assert!(
            history_io::read_user_turns(&store, CLAUDE_SESSION)
                .unwrap()
                .is_empty(),
            "a launched run's prompt is no person's input: {}",
            store.display()
        );
    }
    // The run's own history is the same with the hook as without it.
    let normalized = |name: &str| {
        let listed = world.list();
        let session = listed
            .iter()
            .find(|session| session["name"] == name)
            .unwrap_or_else(|| panic!("{name}: {listed:#?}"));
        let mut records = world.show(session["id"].as_str().unwrap());
        for record in &mut records {
            for key in [
                "history_id",
                "session",
                "name",
                "timestamp",
                "duration_ms",
                "started_at",
                "finished_at",
                "model_ms",
                "tool_ms",
            ] {
                record.as_object_mut().unwrap().remove(key);
            }
        }
        records
    };
    assert_eq!(
        world.list().len(),
        3,
        "only the runs' own sessions: {:#}",
        json!(world.list())
    );
    assert_eq!(normalized("with-hook"), normalized("without-hook"));

    // The same payload fed outside any run is recorded.
    world.record("claude-code", "claude-code-user-prompt-submit.json");
    assert_eq!(world.turns(CLAUDE_SESSION).len(), 1);
}
// llmlint: ignore-end[e2e_not_mocked]

/// The separate process of [`resolve_history_dir_finds_what_history_record_wrote`]:
/// under the parent's environment, it prints `read_user_turns(resolve_history_dir(), ..)`.
// llmlint: ignore[tests_assert_real_behavior] This is not a test but the child-process entry point `resolve_history_dir_finds_what_history_record_wrote` re-executes this binary into: the criterion needs `resolve_history_dir` read from a separate process, an integration test can only spawn its own binary, and libtest only runs code reached from a test. It returns at once outside that parent; what it reads is asserted by the parent.
#[test]
fn resolve_history_dir_child() {
    let Ok(session) = std::env::var("OH_RECORDED_CHILD_SESSION") else {
        return;
    };
    let dir = history_io::resolve_history_dir().unwrap();
    let texts: Vec<String> = history_io::read_user_turns(&dir, &session)
        .unwrap()
        .into_iter()
        .map(|turn| turn.text)
        .collect();
    std::fs::write(
        std::env::var("OH_RECORDED_CHILD_OUT").unwrap(),
        json!({ "dir": dir, "texts": texts }).to_string(),
    )
    .unwrap();
}

#[test]
fn resolve_history_dir_finds_what_history_record_wrote() {
    let world = World::new("resolve");
    let configured = world.scratch.join("configured-store");
    let prompt = prompt_of("claude-code-user-prompt-submit.json");
    for (case, project_config, expected) in [
        (
            "default",
            None,
            world.home().join("state/oneharness/history"),
        ),
        (
            "configured",
            Some(format!(
                "history_dir = {:?}\n",
                configured.display().to_string()
            )),
            configured.clone(),
        ),
    ] {
        let cwd = world.scratch.join(case);
        std::fs::create_dir_all(&cwd).unwrap();
        if let Some(config) = &project_config {
            std::fs::write(cwd.join("oneharness.toml"), config).unwrap();
        }
        let unset = |mut command: Command| {
            command
                .env_remove("ONEHARNESS_HISTORY_DIR")
                .current_dir(&cwd);
            command
        };
        let output = world.oh_with(
            unset(world.command(oneharness_bin())),
            &["history", "record", "claude-code"],
            &fixture("claude-code-user-prompt-submit.json"),
        );
        assert_hook_ok(&output, case);

        let out = world.scratch.join(format!("{case}-child.json"));
        let mut child = unset(world.command(std::env::current_exe().unwrap()));
        child
            .args([
                "--exact",
                "resolve_history_dir_child",
                "--nocapture",
                "--test-threads",
                "1",
            ])
            .env("OH_RECORDED_CHILD_SESSION", CLAUDE_SESSION)
            .env("OH_RECORDED_CHILD_OUT", &out);
        let finished = child.output().unwrap();
        assert!(finished.status.success(), "{case}: {}", describe(&finished));
        let read = read_json(&out);
        assert_eq!(
            std::fs::canonicalize(read["dir"].as_str().unwrap()).unwrap(),
            std::fs::canonicalize(&expected).unwrap(),
            "{case}"
        );
        assert_eq!(read["texts"], json!([prompt]), "{case}");
    }
}

// llmlint: ignore-block[e2e_not_mocked] The real `oneharness` binary and its history writers run; only the harness process is the repository's mock harness, at the real `--bin` seam, because the deterministic gate cannot run the paid, authenticated CLIs. What the hooks feed `history record` are payloads captured whole from real Claude Code and Codex sessions (`tests/fixtures/hook-payloads/`).
#[test]
fn list_show_and_reindex_report_launched_runs_exactly_as_without_a_recorded_session() {
    let plain = World::new("compat-plain");
    let bin = mock_harness_bin("codex");
    let profiles = plain.scratch.join("profiles");
    std::fs::create_dir_all(&profiles).unwrap();
    let redirect = profile_redirect(&profiles);
    let store = plain.store().display().to_string();
    for name in ["first", "second"] {
        let mut command = plain.command(oneharness_bin());
        command.env("ONEHARNESS_NO_CONFIG", "1").env(
            "MOCK_STDOUT",
            include_str!("../../../tests/fixtures/codex-exec-turn.jsonl"),
        );
        let output = plain.oh_with(
            command,
            &[
                "run",
                "--harness",
                "codex",
                "--prompt",
                "the launched prompt",
                "--bin",
                &bin,
                "--env",
                &redirect,
                "--format",
                "json",
                "--stream",
                "--history",
                "--history-dir",
                &store,
                "--history-name",
                name,
            ],
            b"",
        );
        assert_eq!(output.status.code(), Some(0), "{}", describe(&output));
    }
    let with = World::new("compat-recorded");
    for (path, bytes) in tree(&plain.store()) {
        let target = with.store().join(path);
        std::fs::create_dir_all(target.parent().unwrap()).unwrap();
        std::fs::write(target, bytes).unwrap();
    }
    for name in CLAUDE_JOURNEY {
        with.record("claude-code", name);
    }

    // Each store lists its own file paths; everything else is the same.
    let launched = |world: &World| -> Vec<Value> {
        world
            .list()
            .into_iter()
            .filter(|session| session["labels"]["oneharness.recorded"].is_null())
            .map(|mut session| {
                session.as_object_mut().unwrap().remove("path");
                session
            })
            .collect()
    };
    let shows = |world: &World| -> Vec<Value> {
        launched(&plain)
            .iter()
            .map(|session| json!(world.show(session["id"].as_str().unwrap())))
            .collect()
    };
    let recorded: Vec<Value> = with
        .list()
        .into_iter()
        .filter(|session| session["labels"]["oneharness.recorded"] == "hooks")
        .collect();
    assert_eq!(
        recorded.len(),
        1,
        "the recorded session is marked: {recorded:#?}"
    );
    assert_eq!(recorded[0]["id"], CLAUDE_SESSION);
    assert_eq!(launched(&plain).len(), 2);
    assert_eq!(launched(&with), launched(&plain));
    assert_eq!(shows(&with), shows(&plain));

    let reindex = |world: &World| {
        let output = world.oh(&["history", "reindex", "--format", "json"], b"");
        assert!(output.status.success(), "{}", describe(&output));
        let mut report: Value = serde_json::from_slice(&output.stdout).unwrap();
        let files = report["files_read"].take();
        (report, files)
    };
    let (plain_report, plain_files) = reindex(&plain);
    let (with_report, with_files) = reindex(&with);
    assert_eq!(with_report, plain_report);
    assert_eq!(
        with_files.as_u64().unwrap(),
        plain_files.as_u64().unwrap() + 1
    );
    assert_eq!(launched(&with), launched(&plain));
    assert_eq!(shows(&with), shows(&plain));

    for session in launched(&with)
        .iter()
        .map(|s| s["id"].as_str().unwrap().to_string())
        .chain([CLAUDE_SESSION.to_string()])
    {
        assert!(
            with.turns(&session)
                .iter()
                .all(|turn| turn.text != "the launched prompt"),
            "{session}"
        );
    }
}
// llmlint: ignore-end[e2e_not_mocked]

/// The hook commands a written file holds on one native event, each beside
/// its matcher.
#[cfg(unix)] // only the unix-only `sh -c` and permission tests use it
fn hook_commands(file: &Value, event: &str) -> Vec<(Option<String>, String)> {
    groups(file, event)
        .iter()
        .flat_map(|group| {
            let matcher = group
                .get("matcher")
                .and_then(Value::as_str)
                .map(str::to_string);
            group["hooks"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(move |hook| {
                    Some((matcher.clone(), hook["command"].as_str()?.to_string()))
                })
        })
        .collect()
}

/// The commands a harness runs for one payload: every group on its native
/// event whose matcher is absent or names the payload's tool (both harnesses
/// read a matcher as a pattern over the tool name; these are literal names
/// or `|` alternations).
#[cfg(unix)] // only the unix-only `sh -c` and permission tests use it
fn matching(file: &Value, payload: &[u8]) -> Vec<String> {
    let payload: Value = serde_json::from_slice(payload).unwrap();
    let event = payload["hook_event_name"].as_str().unwrap();
    let tool = payload["tool_name"].as_str();
    hook_commands(file, event)
        .into_iter()
        .filter(|(matcher, _)| match (matcher.as_deref(), tool) {
            (None | Some("" | "*"), _) => true,
            (Some(matcher), Some(tool)) => matcher.split('|').any(|name| name == tool),
            (Some(_), None) => false,
        })
        .map(|(_, command)| command)
        .collect()
}

/// Run one hook command as Claude Code and Codex run a command hook: through
/// the shell (`sh -c`), the payload on stdin, in the session's environment.
#[cfg(unix)] // only the unix-only `sh -c` and permission tests use it
fn fire(world: &World, command: &str, payload: &[u8]) -> Output {
    let mut shell = world.command("sh");
    shell.args(["-c", command]);
    run_with_stdin(shell, payload)
}

/// Fire every command matching `payload` at once, as Claude Code runs the hooks
/// one event matches, returning how many fired.
#[cfg(unix)] // only the unix-only `sh -c` and permission tests use it
fn fire_all(world: &World, file: &Value, payload: &[u8]) -> usize {
    let commands = matching(file, payload);
    std::thread::scope(|scope| {
        let fired: Vec<_> = commands
            .iter()
            .map(|command| scope.spawn(|| fire(world, command, payload)))
            .collect();
        for output in fired {
            assert_hook_ok(&output.join().unwrap(), "hook");
        }
    });
    commands.len()
}

#[cfg(unix)] // only the unix-only `sh -c` and permission tests use it
struct HarnessCase {
    harness: &'static str,
    file: &'static str,
    session: &'static str,
    prompt: &'static str,
    completion: &'static str,
    later_tool: &'static str,
    stop: &'static str,
    answers: [&'static str; 2],
}

#[cfg(unix)] // only the unix-only `sh -c` and permission tests use it
const CASES: [HarnessCase; 2] = [
    HarnessCase {
        harness: "claude-code",
        file: ".claude/settings.json",
        session: CLAUDE_SESSION,
        prompt: "claude-code-user-prompt-submit.json",
        completion: "claude-code-post-tool-use-ask-user-question.json",
        later_tool: "claude-code-post-tool-use-bash-after-answer.json",
        stop: "claude-code-stop.json",
        answers: ["Large", "Roughly oval, with one flat edge"],
    },
    HarnessCase {
        harness: "codex",
        file: ".codex/hooks.json",
        session: CODEX_SESSION,
        prompt: "codex-user-prompt-submit.json",
        completion: "codex-post-tool-use-request-user-input.json",
        later_tool: "codex-post-tool-use-bash.json",
        stop: "codex-stop-after-answer.json",
        answers: ["Red (Recommended)", "A ripe mango, please"],
    },
];

#[cfg(unix)]
#[test]
fn synced_hooks_run_the_way_each_harness_runs_them_record_the_payload_they_carry() {
    let world = World::new("synced-run");
    let dir = project(&world, "synced", RECORD_ENTRIES);
    assert_eq!(sync(&world, &dir, &[]).status.code(), Some(0));
    for case in CASES {
        let file = read_json(&dir.join(case.file));
        // Each entry's own command, read out of the file sync wrote, fed the
        // payload of the event it is installed on.
        let entry = |event: &str, matcher: Option<&str>| {
            let commands: Vec<String> = hook_commands(&file, event)
                .into_iter()
                .filter(|(found, command)| {
                    found.as_deref() == matcher && command.contains("history record")
                })
                .map(|(_, command)| command)
                .collect();
            assert_eq!(
                commands.len(),
                1,
                "{} {event} {matcher:?}: {file:#}",
                case.harness
            );
            commands.into_iter().next().unwrap()
        };
        let question = if case.harness == "codex" {
            "request_user_input"
        } else {
            "AskUserQuestion"
        };
        let fed = [
            (entry("UserPromptSubmit", None), case.prompt),
            (entry("PostToolUse", None), case.later_tool),
            (entry("PostToolUse", Some(question)), case.completion),
            (entry("Stop", None), case.stop),
        ];
        let mut turns = vec![(prompt_of(case.prompt), UserTurnSource::Prompt)];
        for (step, (command, payload)) in fed.iter().enumerate() {
            assert_hook_ok(&fire(&world, command, &fixture(payload)), payload);
            if step == 2 {
                turns.extend(
                    case.answers
                        .map(|answer| (answer.to_string(), UserTurnSource::Answer)),
                );
            }
            assert_eq!(
                texts(&world.turns(case.session)),
                turns,
                "{} after {payload}",
                case.harness
            );
        }
        let entries = shown(&world.show(case.session));
        let later: Value = serde_json::from_slice(&fixture(case.later_tool)).unwrap();
        let later_id = later["tool_use_id"].as_str().unwrap();
        assert_eq!(entries.len(), 3, "{entries:?}");
        assert!(
            entries[0]
                .1
                .iter()
                .any(|(kind, _, id)| kind == "tool_result" && id == later_id),
            "the post-tool entry recorded its call in the prompt turn: {entries:?}"
        );
    }
}

#[cfg(unix)]
#[test]
fn every_hook_matching_a_question_tool_completion_records_its_answers_once() {
    let world = World::new("overlap");
    let dir = project(&world, "overlap", RECORD_ENTRIES);
    assert_eq!(sync(&world, &dir, &[]).status.code(), Some(0));
    for case in CASES {
        let file = read_json(&dir.join(case.file));
        let selected = matching(&file, &fixture(case.completion));
        assert_eq!(
            selected,
            vec![format!("oneharness history record {}", case.harness); 2],
            "{}: the user-answer and the post-tool entries both match the completion",
            case.harness
        );
        assert_eq!(fire_all(&world, &file, &fixture(case.prompt)), 1);
        assert_eq!(
            fire_all(&world, &file, &fixture(case.completion)),
            2,
            "both invoked"
        );
        assert_eq!(fire_all(&world, &file, &fixture(case.later_tool)), 1);
        // Claude Code's file also holds the project's own `Stop` hook.
        let stops = if case.harness == "claude-code" { 2 } else { 1 };
        assert_eq!(fire_all(&world, &file, &fixture(case.stop)), stops);

        assert_eq!(
            texts(&world.turns(case.session)),
            [
                (prompt_of(case.prompt), UserTurnSource::Prompt),
                (case.answers[0].to_string(), UserTurnSource::Answer),
                (case.answers[1].to_string(), UserTurnSource::Answer),
            ],
            "{}",
            case.harness
        );
        let entries = shown(&world.show(case.session));
        let ids = |payload: &str| {
            let payload: Value = serde_json::from_slice(&fixture(payload)).unwrap();
            (
                payload["tool_name"].as_str().unwrap().to_string(),
                payload["tool_use_id"].as_str().unwrap().to_string(),
            )
        };
        let (ask, ask_id) = ids(case.completion);
        let (later, later_id) = ids(case.later_tool);
        assert_eq!(
            entries,
            [
                (
                    prompt_of(case.prompt),
                    vec![
                        call("tool_call", &ask, &ask_id),
                        call("tool_result", &ask, &ask_id)
                    ]
                ),
                (case.answers[0].to_string(), vec![]),
                (
                    case.answers[1].to_string(),
                    vec![
                        call("tool_call", &later, &later_id),
                        call("tool_result", &later, &later_id)
                    ]
                ),
            ],
            "{}",
            case.harness
        );
    }
}

#[test]
fn a_payload_delivered_twice_records_once_and_both_sides_of_a_call_record() {
    let world = World::new("redelivered");
    world.record("claude-code", "claude-code-user-prompt-submit.json");
    world.record("claude-code", "claude-code-pre-tool-use-bash.json");
    world.record("claude-code", "claude-code-post-tool-use-bash.json");
    world.record(
        "claude-code",
        "claude-code-post-tool-use-ask-user-question.json",
    );
    world.record(
        "claude-code",
        "claude-code-post-tool-use-ask-user-question.json",
    );
    assert_eq!(
        texts(&world.turns(CLAUDE_SESSION))
            .into_iter()
            .map(|(text, _)| text)
            .collect::<Vec<_>>(),
        [
            prompt_of("claude-code-user-prompt-submit.json"),
            "Large".into(),
            "Roughly oval, with one flat edge".into()
        ]
    );
    let bash = "toolu_01K7mFeTKf4WSZAeLWga7LsQ";
    let ask = "toolu_01Rxkj7t2HEwjQpCp2t8hAHm";
    assert_eq!(
        shown(&world.show(CLAUDE_SESSION))[0].1,
        [
            call("tool_call", "Bash", bash),
            call("tool_result", "Bash", bash),
            call("tool_call", "AskUserQuestion", ask),
            call("tool_result", "AskUserQuestion", ask),
        ]
    );
}

/// A captured payload with `edit` applied: each case below changes only the
/// field it is about, so the rest stays exactly what the harness sent.
fn edited(name: &str, edit: impl FnOnce(&mut Value)) -> Vec<u8> {
    let mut payload: Value = serde_json::from_slice(&fixture(name)).unwrap();
    edit(&mut payload);
    serde_json::to_vec(&payload).unwrap()
}

#[test]
fn an_event_nothing_records_and_a_payload_missing_what_its_event_needs_leave_the_store_alone() {
    let world = World::new("edges-refused");
    let notification = edited("claude-code-stop.json", |payload| {
        payload["hook_event_name"] = json!("Notification");
    });
    assert_hook_ok(
        &world.oh(&["history", "record", "claude-code"], &notification),
        "an unrecorded event",
    );
    assert!(tree(&world.store()).is_empty(), "nothing was written");

    let without = |name: &str, key: &str| {
        edited(name, |payload| {
            payload.as_object_mut().unwrap().remove(key);
        })
    };
    for (harness, payload, why) in [
        (
            "claude-code",
            without("claude-code-user-prompt-submit.json", "prompt"),
            "no `prompt`",
        ),
        (
            "claude-code",
            without("claude-code-post-tool-use-bash.json", "tool_use_id"),
            "no `tool_use_id`",
        ),
        (
            "claude-code",
            without("claude-code-post-tool-use-bash.json", "tool_name"),
            "no `tool_name`",
        ),
        (
            "claude-code",
            without("claude-code-stop.json", "session_id"),
            "no `session_id`",
        ),
        (
            "claude-code",
            without("claude-code-stop.json", "hook_event_name"),
            "no `hook_event_name`",
        ),
        (
            "codex",
            edited("codex-stop.json", |payload| {
                payload["turn_id"] = Value::Null
            }),
            "no `turn_id` string",
        ),
    ] {
        let output = world.oh(&["history", "record", harness], &payload);
        assert_eq!(
            output.status.code(),
            Some(1),
            "{why}: {}",
            describe(&output)
        );
        assert!(output.stdout.is_empty());
        assert!(
            String::from_utf8_lossy(&output.stderr).contains(why),
            "{why}: {}",
            describe(&output)
        );
    }
    assert!(
        tree(&world.store()).is_empty(),
        "a refused payload writes nothing"
    );
}

#[test]
fn edge_payloads_record_what_they_carry() {
    let world = World::new("edges");
    world.record("claude-code", "claude-code-user-prompt-submit.json");

    // A shell result with stderr carries both streams, as a run's result does.
    let noisy = edited("claude-code-post-tool-use-bash.json", |payload| {
        payload["tool_response"]["stderr"] = json!("warning: from stderr");
    });
    assert_hook_ok(
        &world.oh(&["history", "record", "claude-code"], &noisy),
        "stderr",
    );
    // A response that is neither text nor a shell result (an MCP tool's content
    // blocks) is kept as its JSON.
    let blocks = edited("claude-code-pre-tool-use-bash.json", |payload| {
        payload["hook_event_name"] = json!("PostToolUse");
        payload["tool_use_id"] = json!("toolu_blocks");
        payload["tool_response"] = json!([{ "type": "text", "text": "a block" }]);
    });
    assert_hook_ok(
        &world.oh(&["history", "record", "claude-code"], &blocks),
        "blocks",
    );

    // A turn end, then the question-tool completion twice: with no open turn to
    // hold its tool events, the answers alone say it was recorded.
    world.record("claude-code", "claude-code-stop.json");
    let multi = edited(
        "claude-code-post-tool-use-ask-user-question.json",
        |payload| {
            for question in payload["tool_input"]["questions"].as_array_mut().unwrap() {
                question["multiSelect"] = json!(true);
            }
            let answers = json!({
                "Which size?": "Small, Large",
                "Which shape?": "Roughly oval, with one flat edge",
            });
            payload["tool_input"]["answers"] = answers.clone();
            payload["tool_response"]["answers"] = answers;
        },
    );
    for delivery in ["first", "second"] {
        assert_hook_ok(
            &world.oh(&["history", "record", "claude-code"], &multi),
            delivery,
        );
    }

    // A line an interrupted writer left unterminated, then a payload naming
    // another working directory: the session stays one file, its tail closed off.
    let path = history_io::find_session_path(&world.store(), None, CLAUDE_SESSION)
        .unwrap()
        .unwrap();
    // llmlint: ignore-block[tests_mirror_real_usage] A writer killed mid-line is the one state no interface produces on demand; the session file is the store's documented on-disk contract (`docs/history-index.md`), and these bytes are exactly what such a writer leaves at its end.
    {
        use std::io::Write;
        let mut file = std::fs::OpenOptions::new()
            .append(true)
            .open(&path)
            .unwrap();
        file.write_all(br#"{"type":"event","schema_versi"#).unwrap();
    }
    // llmlint: ignore-end[tests_mirror_real_usage]
    let elsewhere = world.scratch.join("elsewhere");
    std::fs::create_dir_all(&elsewhere).unwrap();
    let moved = edited(
        "claude-code-post-tool-use-bash-after-answer.json",
        |payload| {
            payload["cwd"] = json!(elsewhere.display().to_string());
        },
    );
    assert_hook_ok(
        &world.oh(&["history", "record", "claude-code"], &moved),
        "moved",
    );

    assert_eq!(
        texts(&world.turns(CLAUDE_SESSION)),
        [
            (
                prompt_of("claude-code-user-prompt-submit.json"),
                UserTurnSource::Prompt
            ),
            // A multi-select answer is one turn per picked label, and free text
            // that merely holds a comma stays whole.
            ("Small".to_string(), UserTurnSource::Answer),
            ("Large".to_string(), UserTurnSource::Answer),
            (
                "Roughly oval, with one flat edge".to_string(),
                UserTurnSource::Answer
            ),
        ]
    );
    assert_eq!(
        history_io::find_session_path(&world.store(), None, CLAUDE_SESSION).unwrap(),
        Some(path),
        "one file, wherever the harness moved"
    );
    assert_eq!(world.list().len(), 1);
    let entries = world.show(CLAUDE_SESSION);
    let outputs: Vec<&str> = entries
        .iter()
        .flat_map(|entry| entry["events"].as_array().into_iter().flatten())
        .filter(|event| event["kind"] == "tool_result")
        .filter_map(|event| event["output"].as_str())
        .collect();
    assert_eq!(
        outputs,
        [
            "before-question\nwarning: from stderr",
            r#"[{"text":"a block","type":"text"}]"#,
            "after-answer",
        ],
        "{entries:#?}"
    );

    // Codex's question tool answering with an object rather than its usual
    // JSON string reads the same answers.
    world.record("codex", "codex-user-prompt-submit.json");
    let object = edited("codex-post-tool-use-request-user-input.json", |payload| {
        let text = payload["tool_response"].as_str().unwrap().to_string();
        payload["tool_response"] = serde_json::from_str(&text).unwrap();
    });
    assert_hook_ok(
        &world.oh(&["history", "record", "codex"], &object),
        "object",
    );
    assert_eq!(
        texts(&world.turns(CODEX_SESSION))[1..],
        [
            ("Red (Recommended)".to_string(), UserTurnSource::Answer),
            ("A ripe mango, please".to_string(), UserTurnSource::Answer),
        ]
    );
}

#[test]
fn a_session_whose_only_turn_is_open_lists_inside_its_window_past_a_torn_registry_line() {
    let world = World::new("registry");
    world.record("claude-code", "claude-code-user-prompt-submit.json");
    let registry: Vec<PathBuf> = std::fs::read_dir(world.store().join(".index.d"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| {
            path.file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("recorded-")
        })
        .collect();
    assert_eq!(registry.len(), 1, "{registry:?}");
    // Garbage, then a line no writer finished: both skipped, the entry kept.
    // llmlint: ignore-block[tests_mirror_real_usage] A foreign or half-written registry line is a state no interface produces on demand; the registry file is the store's documented on-disk contract (`docs/history-index.md`).
    {
        use std::io::Write;
        let mut file = std::fs::OpenOptions::new()
            .append(true)
            .open(&registry[0])
            .unwrap();
        file.write_all(b"not an entry\n{\"schema_version\":")
            .unwrap();
    }
    // llmlint: ignore-end[tests_mirror_real_usage]
    let listed = |window: &[&str]| -> Vec<Value> {
        let mut args = vec!["history", "list", "--all-projects", "--format", "json"];
        args.extend_from_slice(window);
        let output = world.oh(&args, b"");
        assert!(output.status.success(), "{}", describe(&output));
        serde_json::from_slice(&output.stdout).unwrap()
    };
    let all = listed(&[]);
    assert_eq!(all.len(), 1, "{all:#?}");
    assert_eq!(all[0]["id"], CLAUDE_SESSION);
    assert_eq!(all[0]["record_count"], 0, "its one turn is still open");
    let day = all[0]["started"].as_str().unwrap()[..10].to_string();
    assert_eq!(
        listed(&["--since", &day]).len(),
        1,
        "its own day is in the window"
    );
    assert!(
        listed(&["--since", "9999-12-31"]).is_empty(),
        "a later window omits it"
    );

    // A session first recorded after the damage registers past the torn line
    // rather than onto its end, so its one open turn lists too.
    let later = "registry-after-torn-tail";
    let prompt = edited("claude-code-user-prompt-submit.json", |payload| {
        payload["session_id"] = json!(later);
    });
    assert_hook_ok(
        &world.oh(&["history", "record", "claude-code"], &prompt),
        "prompt",
    );
    let ids: Vec<Value> = listed(&[])
        .iter()
        .map(|entry| entry["id"].clone())
        .collect();
    assert_eq!(ids.len(), 2, "{ids:?}");
    assert!(ids.contains(&json!(later)), "{ids:?}");
}

/// A question completion whose recording fails after its tool events land but
/// before its answer turns do loses no answer: delivering it again records
/// the answers alone, each once, and its events stay recorded once.
#[cfg(unix)]
#[test]
fn a_question_completion_cut_short_by_a_failed_write_records_its_answers_when_delivered_again() {
    use std::os::unix::fs::PermissionsExt;

    // SAFETY: geteuid reads the calling process's credentials and cannot fail.
    if unsafe { libc::geteuid() } == 0 {
        eprintln!("skipped: permission bits do not bind root");
        return;
    }
    let world = World::new("answers-cut-short");
    let prompt = "claude-code-user-prompt-submit.json";
    let completion = "claude-code-post-tool-use-ask-user-question.json";
    for name in [
        prompt,
        "claude-code-pre-tool-use-bash.json",
        "claude-code-post-tool-use-bash.json",
        "claude-code-stop.json",
        prompt,
    ] {
        world.record("claude-code", name);
    }
    // The first turn's close made today's run-index segment; a segment that
    // cannot be written fails the completion at the close its first answer
    // turn needs, after its tool events landed.
    let runs = runs_segment(&world);
    let mode = |bits: u32| {
        std::fs::set_permissions(&runs, std::fs::Permissions::from_mode(bits)).unwrap();
    };
    mode(0o444);
    let failed = world.oh(&["history", "record", "claude-code"], &fixture(completion));
    mode(0o644);
    assert_eq!(failed.status.code(), Some(1), "{}", describe(&failed));
    assert!(failed.stdout.is_empty(), "{}", describe(&failed));
    assert_eq!(
        world.turns(CLAUDE_SESSION).len(),
        2,
        "no answer turn landed"
    );

    world.record("claude-code", completion);
    world.record("claude-code", completion);
    let typed = prompt_of(prompt);
    assert_eq!(
        texts(&world.turns(CLAUDE_SESSION)),
        [
            (typed.clone(), UserTurnSource::Prompt),
            (typed.clone(), UserTurnSource::Prompt),
            ("Large".to_string(), UserTurnSource::Answer),
            (
                "Roughly oval, with one flat edge".to_string(),
                UserTurnSource::Answer
            ),
        ]
    );
    let question = "toolu_01Rxkj7t2HEwjQpCp2t8hAHm";
    assert_eq!(
        shown(&world.show(CLAUDE_SESSION))[1],
        (
            typed,
            vec![
                call("tool_call", "AskUserQuestion", question),
                call("tool_result", "AskUserQuestion", question),
            ]
        ),
        "the completion's events, recorded once"
    );
}

/// Today's run-index segment, the one every turn's close appends to.
#[cfg(unix)] // only the unix-only `sh -c` and permission tests use it
fn runs_segment(world: &World) -> PathBuf {
    let runs: Vec<PathBuf> = std::fs::read_dir(world.store().join(".index.d"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| {
            path.file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("runs-")
        })
        .collect();
    assert_eq!(runs.len(), 1, "{runs:?}");
    runs.into_iter().next().unwrap()
}

/// A question completion cut short after its first answer turn landed begins
/// only the rest when delivered again: each answer is one turn, once.
#[cfg(unix)]
#[test]
fn a_question_completion_cut_short_after_its_first_answer_records_only_the_rest_when_delivered_again(
) {
    use std::os::unix::fs::PermissionsExt;

    // SAFETY: geteuid reads the calling process's credentials and cannot fail.
    if unsafe { libc::geteuid() } == 0 {
        eprintln!("skipped: permission bits do not bind root");
        return;
    }
    let world = World::new("answers-partly-landed");
    let completion = "claude-code-post-tool-use-ask-user-question.json";
    // The prompt's turn is closed, so the first answer turn begins with no
    // close (no index write); the second closes the first, whose index entry
    // is what fails.
    for name in [
        "claude-code-user-prompt-submit.json",
        "claude-code-pre-tool-use-bash.json",
        "claude-code-post-tool-use-bash.json",
        "claude-code-stop.json",
    ] {
        world.record("claude-code", name);
    }
    let runs = runs_segment(&world);
    let mode = |bits: u32| {
        std::fs::set_permissions(&runs, std::fs::Permissions::from_mode(bits)).unwrap();
    };
    mode(0o444);
    let failed = world.oh(&["history", "record", "claude-code"], &fixture(completion));
    mode(0o644);
    assert_eq!(failed.status.code(), Some(1), "{}", describe(&failed));
    assert!(failed.stdout.is_empty(), "{}", describe(&failed));
    let typed = prompt_of("claude-code-user-prompt-submit.json");
    assert_eq!(
        texts(&world.turns(CLAUDE_SESSION)),
        [
            (typed.clone(), UserTurnSource::Prompt),
            ("Large".to_string(), UserTurnSource::Answer),
        ],
        "the first answer turn landed"
    );

    world.record("claude-code", completion);
    world.record("claude-code", completion);
    assert_eq!(
        texts(&world.turns(CLAUDE_SESSION)),
        [
            (typed, UserTurnSource::Prompt),
            ("Large".to_string(), UserTurnSource::Answer),
            (
                "Roughly oval, with one flat edge".to_string(),
                UserTurnSource::Answer
            ),
        ]
    );
    world.record("claude-code", "claude-code-stop.json");
    let shown = shown(&world.show(CLAUDE_SESSION));
    assert_eq!(shown.len(), 3, "{shown:?}");
    assert!(
        shown[1..].iter().all(|(_, events)| events.is_empty()),
        "no turn was open to hold the completion's events: {shown:?}"
    );
}

/// A post-tool completion with no pre-tool payload before it records a
/// synthesized call and then its result. Cut short after the call lands but
/// before the result is written, it appends only the missing result when
/// delivered again, then its answer turns, and a further delivery records
/// nothing.
#[cfg(unix)]
#[test]
fn a_post_tool_completion_cut_short_after_its_synthesized_call_appends_only_the_rest_when_delivered_again(
) {
    use std::os::unix::fs::PermissionsExt;

    // SAFETY: geteuid reads the calling process's credentials and cannot fail.
    if unsafe { libc::geteuid() } == 0 {
        eprintln!("skipped: permission bits do not bind root");
        return;
    }
    let world = World::new("synthesized-call-cut-short");
    let completion = "claude-code-post-tool-use-ask-user-question.json";
    // The turn stays open, so the completion's events land in it. The Bash
    // call made today's event-index segment; a segment that cannot be written
    // fails the completion at its synthesized call's index entry, after that
    // call's session line landed and before its result is written.
    for name in [
        "claude-code-user-prompt-submit.json",
        "claude-code-pre-tool-use-bash.json",
        "claude-code-post-tool-use-bash.json",
    ] {
        world.record("claude-code", name);
    }
    let events: Vec<PathBuf> = std::fs::read_dir(world.store().join(".index.d"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| {
            path.file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("events-")
        })
        .collect();
    assert_eq!(events.len(), 1, "{events:?}");
    let mode = |bits: u32| {
        std::fs::set_permissions(&events[0], std::fs::Permissions::from_mode(bits)).unwrap();
    };
    mode(0o444);
    let failed = world.oh(&["history", "record", "claude-code"], &fixture(completion));
    mode(0o644);
    assert_eq!(failed.status.code(), Some(1), "{}", describe(&failed));
    assert!(failed.stdout.is_empty(), "{}", describe(&failed));

    let typed = prompt_of("claude-code-user-prompt-submit.json");
    let bash = "toolu_01K7mFeTKf4WSZAeLWga7LsQ";
    let question = "toolu_01Rxkj7t2HEwjQpCp2t8hAHm";
    let before_answers = vec![
        call("tool_call", "Bash", bash),
        call("tool_result", "Bash", bash),
        call("tool_call", "AskUserQuestion", question),
    ];
    let open = shown(&world.show(CLAUDE_SESSION));
    assert_eq!(open.len(), 1, "no answer turn landed: {open:?}");
    assert_eq!(
        open[0].1, before_answers,
        "the synthesized call landed, its result did not"
    );

    world.record("claude-code", completion);
    world.record("claude-code", completion);
    assert_eq!(
        texts(&world.turns(CLAUDE_SESSION)),
        [
            (typed.clone(), UserTurnSource::Prompt),
            ("Large".to_string(), UserTurnSource::Answer),
            (
                "Roughly oval, with one flat edge".to_string(),
                UserTurnSource::Answer
            ),
        ],
        "each answer turn once"
    );
    let mut completed = before_answers;
    completed.push(call("tool_result", "AskUserQuestion", question));
    world.record("claude-code", "claude-code-stop.json");
    let shown = shown(&world.show(CLAUDE_SESSION));
    assert_eq!(shown.len(), 3, "{shown:?}");
    assert_eq!(
        shown[0],
        (typed, completed),
        "only the missing result was appended"
    );
    assert!(
        shown[1..].iter().all(|(_, events)| events.is_empty()),
        "{shown:?}"
    );
}

/// A session whose registry entry was written but whose file could not be
/// created is not listed, and recording it again creates it once: one listed
/// session, holding the one turn.
#[cfg(unix)]
#[test]
fn a_session_file_that_cannot_be_created_after_its_registration_lists_nothing_until_recorded_again()
{
    use std::os::unix::fs::PermissionsExt;

    // SAFETY: geteuid reads the calling process's credentials and cannot fail.
    if unsafe { libc::geteuid() } == 0 {
        eprintln!("skipped: permission bits do not bind root");
        return;
    }
    let world = World::new("registered-not-created");
    world.record("claude-code", "claude-code-user-prompt-submit.json");
    let project = history_io::find_session_path(&world.store(), None, CLAUDE_SESSION)
        .unwrap()
        .unwrap()
        .parent()
        .unwrap()
        .to_path_buf();
    let later = "registered-before-its-file";
    let prompt = edited("claude-code-user-prompt-submit.json", |payload| {
        payload["session_id"] = json!(later);
    });
    let mode = |bits: u32| {
        std::fs::set_permissions(&project, std::fs::Permissions::from_mode(bits)).unwrap();
    };
    mode(0o555);
    let failed = world.oh(&["history", "record", "claude-code"], &prompt);
    mode(0o755);
    assert_eq!(failed.status.code(), Some(1), "{}", describe(&failed));
    assert!(failed.stdout.is_empty(), "{}", describe(&failed));
    let ids = |listed: Vec<Value>| -> Vec<Value> {
        listed.iter().map(|entry| entry["id"].clone()).collect()
    };
    assert_eq!(
        ids(world.list()),
        [json!(CLAUDE_SESSION)],
        "the orphan registration is not listed"
    );
    assert!(world.turns(later).is_empty());

    assert_hook_ok(
        &world.oh(&["history", "record", "claude-code"], &prompt),
        "retry",
    );
    let listed = ids(world.list());
    assert_eq!(listed.len(), 2, "{listed:?}");
    assert!(listed.contains(&json!(later)), "{listed:?}");
    assert_eq!(
        texts(&world.turns(later)),
        [(
            prompt_of("claude-code-user-prompt-submit.json"),
            UserTurnSource::Prompt
        )]
    );
}

/// A file whose first line carries the recorded mark but no `run-started`
/// envelope is not a recorded session: no reader finds it as one, and a hook
/// naming its id is refused rather than writing into it.
#[test]
fn a_first_line_with_the_recorded_mark_but_no_run_started_envelope_is_no_recorded_session() {
    let world = World::new("foreign-opening");
    world.record("claude-code", "claude-code-user-prompt-submit.json");
    let path = history_io::find_session_path(&world.store(), None, CLAUDE_SESSION)
        .unwrap()
        .expect("the recorded session's file");
    let foreign = b"{\"recorded\":{\"source\":\"prompt\"}}\n";
    // llmlint: ignore-block[tests_mirror_real_usage] A session file whose opening line is foreign is a state no interface produces on demand; the session file's line kinds are the store's documented on-disk contract (`docs/history-index.md`).
    std::fs::write(&path, foreign).unwrap();
    // llmlint: ignore-end[tests_mirror_real_usage]

    assert_eq!(
        history_io::find_session_path(&world.store(), None, CLAUDE_SESSION).unwrap(),
        None
    );
    assert!(world.turns(CLAUDE_SESSION).is_empty());
    let refused = world.oh(
        &["history", "record", "claude-code"],
        &fixture("claude-code-user-prompt-submit.json"),
    );
    assert_eq!(refused.status.code(), Some(1), "{}", describe(&refused));
    assert!(refused.stdout.is_empty(), "{}", describe(&refused));
    assert!(
        String::from_utf8_lossy(&refused.stderr).contains("is not a recorded session"),
        "{}",
        describe(&refused)
    );
    assert_eq!(
        std::fs::read(&path).unwrap(),
        foreign,
        "the file is untouched"
    );
}

/// The store's writes can fail after the lock is taken: a registry that cannot
/// be written leaves no session behind, and an index entry that cannot be
/// written fails the hook (exit 1) with its line already in the session file,
/// which `history reindex` then indexes.
#[cfg(unix)]
#[test]
fn a_write_that_fails_exits_1_and_reindex_indexes_what_landed() {
    use std::os::unix::fs::PermissionsExt;

    // SAFETY: geteuid reads the calling process's credentials and cannot fail.
    if unsafe { libc::geteuid() } == 0 {
        eprintln!("skipped: permission bits do not bind root");
        return;
    }
    let world = World::new("write-failures");
    let index = world.store().join(".index.d");
    std::fs::create_dir_all(&index).unwrap();
    std::fs::write(index.join("recorded.lock"), b"").unwrap();
    let mode = |path: &Path, bits: u32| {
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(bits)).unwrap();
    };

    mode(&index, 0o555);
    let refused = world.oh(
        &["history", "record", "claude-code"],
        &fixture("claude-code-user-prompt-submit.json"),
    );
    mode(&index, 0o755);
    assert_eq!(refused.status.code(), Some(1), "{}", describe(&refused));
    assert!(refused.stdout.is_empty());
    assert!(
        world.turns(CLAUDE_SESSION).is_empty(),
        "no session behind it"
    );

    world.record("claude-code", "claude-code-user-prompt-submit.json");
    world.record("claude-code", "claude-code-pre-tool-use-bash.json");
    let segments: Vec<PathBuf> = std::fs::read_dir(&index)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| {
            path.file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("events-")
        })
        .collect();
    assert_eq!(segments.len(), 1, "{segments:?}");
    mode(&segments[0], 0o444);
    let unindexed = world.oh(
        &["history", "record", "claude-code"],
        &fixture("claude-code-post-tool-use-bash.json"),
    );
    mode(&segments[0], 0o644);
    assert_eq!(unindexed.status.code(), Some(1), "{}", describe(&unindexed));
    assert!(
        String::from_utf8_lossy(&unindexed.stderr).contains("could not access history"),
        "{}",
        describe(&unindexed)
    );

    let reindexed = world.oh(&["history", "reindex", "--format", "json"], b"");
    assert!(reindexed.status.success(), "{}", describe(&reindexed));
    let report: Value = serde_json::from_slice(&reindexed.stdout).unwrap();
    assert!(report["entries_added"].as_u64().unwrap() >= 1, "{report}");
    let bash = "toolu_01K7mFeTKf4WSZAeLWga7LsQ";
    assert_eq!(
        shown(&world.show(CLAUDE_SESSION))[0].1,
        [
            call("tool_call", "Bash", bash),
            call("tool_result", "Bash", bash)
        ]
    );
}

#[test]
fn a_question_tool_completion_records_the_answers_it_holds() {
    let world = World::new("answers");
    let session = |n: usize| format!("answers-session-{n}");
    let begin = |n: usize, harness: &str, prompt: &str| {
        let payload = edited(prompt, |payload| payload["session_id"] = json!(session(n)));
        assert_hook_ok(&world.oh(&["history", "record", harness], &payload), prompt);
    };
    let complete = |n: usize, harness: &str, name: &str, edit: &dyn Fn(&mut Value)| {
        let payload = edited(name, |payload| {
            payload["session_id"] = json!(session(n));
            edit(payload);
        });
        assert_hook_ok(&world.oh(&["history", "record", harness], &payload), name);
        texts(&world.turns(&session(n)))
            .into_iter()
            .skip(1)
            .map(|(text, _)| text)
            .collect::<Vec<_>>()
    };
    let claude = "claude-code-post-tool-use-ask-user-question.json";
    let codex = "codex-post-tool-use-request-user-input.json";

    // The answers a response leaves out are read from the tool's input.
    begin(0, "claude-code", "claude-code-user-prompt-submit.json");
    let from_input = complete(0, "claude-code", claude, &|payload| {
        payload["tool_response"]
            .as_object_mut()
            .unwrap()
            .remove("answers");
    });
    assert_eq!(from_input, ["Large", "Roughly oval, with one flat edge"]);

    // No answers anywhere: the call is recorded, no answer turn begins.
    begin(1, "claude-code", "claude-code-user-prompt-submit.json");
    let none = complete(1, "claude-code", claude, &|payload| {
        payload["tool_response"]
            .as_object_mut()
            .unwrap()
            .remove("answers");
        payload["tool_input"]
            .as_object_mut()
            .unwrap()
            .remove("answers");
    });
    assert!(none.is_empty(), "{none:?}");
    assert_eq!(
        shown(&world.show(&session(1)))[0].1.len(),
        2,
        "the call and its result"
    );

    // A question the user left unanswered begins no turn.
    begin(2, "claude-code", "claude-code-user-prompt-submit.json");
    let partial = complete(2, "claude-code", claude, &|payload| {
        let answers = json!({ "Which size?": "Large" });
        payload["tool_input"]["answers"] = answers.clone();
        payload["tool_response"]["answers"] = answers;
    });
    assert_eq!(partial, ["Large"]);

    // A Codex response that is not JSON holds no answers; an answer that is
    // not text is skipped.
    begin(3, "codex", "codex-user-prompt-submit.json");
    let unparsed = complete(3, "codex", codex, &|payload| {
        payload["tool_response"] = json!("not json");
    });
    assert!(unparsed.is_empty(), "{unparsed:?}");
    begin(4, "codex", "codex-user-prompt-submit.json");
    let mixed = complete(4, "codex", codex, &|payload| {
        payload["tool_response"] =
            json!(r#"{"answers":{"colour":{"answers":[7,"Blue"]},"fruit":{"answers":"Pear"}}}"#);
    });
    assert_eq!(mixed, ["Blue"]);
}

#[test]
fn a_tool_payload_missing_its_input_or_response_records_the_call_without_them() {
    let world = World::new("partial-tool");
    let shown_events = |session: &str| -> Vec<Value> {
        world
            .show(session)
            .iter()
            .filter_map(|entry| entry["events"].as_array())
            .flatten()
            .cloned()
            .collect()
    };

    // A completion with no `tool_response`: the result carries no output, and
    // the answers come from the question tool's input alone.
    world.record("claude-code", "claude-code-user-prompt-submit.json");
    let unanswered = edited(
        "claude-code-post-tool-use-ask-user-question.json",
        |payload| {
            payload.as_object_mut().unwrap().remove("tool_response");
        },
    );
    assert_hook_ok(
        &world.oh(&["history", "record", "claude-code"], &unanswered),
        "no tool_response",
    );
    let turns = texts(&world.turns(CLAUDE_SESSION));
    assert_eq!(
        turns
            .iter()
            .skip(1)
            .map(|(text, _)| text.as_str())
            .collect::<Vec<_>>(),
        ["Large", "Roughly oval, with one flat edge"],
        "{turns:?}"
    );
    let events = shown_events(CLAUDE_SESSION);
    let result = events
        .iter()
        .find(|event| event["kind"] == "tool_result")
        .unwrap_or_else(|| panic!("a result is recorded: {events:?}"));
    assert!(
        result.get("output").is_none_or(Value::is_null),
        "no output is invented: {result}"
    );

    // A completion with neither `tool_input` nor answers in its response: the
    // call records a null input and no answer turn begins.
    let session = "partial-tool-no-input";
    let prompt = edited("claude-code-user-prompt-submit.json", |payload| {
        payload["session_id"] = json!(session);
    });
    assert_hook_ok(
        &world.oh(&["history", "record", "claude-code"], &prompt),
        "prompt",
    );
    let inputless = edited(
        "claude-code-post-tool-use-ask-user-question.json",
        |payload| {
            payload["session_id"] = json!(session);
            payload.as_object_mut().unwrap().remove("tool_input");
            payload["tool_response"]
                .as_object_mut()
                .unwrap()
                .remove("answers");
        },
    );
    assert_hook_ok(
        &world.oh(&["history", "record", "claude-code"], &inputless),
        "no tool_input",
    );
    let turns = world.turns(session);
    assert_eq!(turns.len(), 1, "no answer is invented: {:?}", texts(&turns));
    let events = shown_events(session);
    let call = events
        .iter()
        .find(|event| event["kind"] == "tool_call")
        .unwrap_or_else(|| panic!("the call is recorded: {events:?}"));
    assert!(call["input"].is_null(), "a null input: {call}");
    assert_eq!(call["name"], "AskUserQuestion", "{call}");
}

/// A session file is read from disk, so an event index may be anything that
/// parses: one at `usize::MAX` leaves no index to record the next tool call
/// at, and recording refuses it (exit 1) rather than overflow, leaving the
/// file as it was.
#[test]
fn a_session_whose_recorded_event_index_has_no_successor_refuses_the_next_tool_call() {
    let world = World::new("index-exhausted");
    world.record("claude-code", "claude-code-user-prompt-submit.json");
    world.record("claude-code", "claude-code-post-tool-use-bash.json");
    let path = history_io::find_session_path(&world.store(), None, CLAUDE_SESSION)
        .unwrap()
        .expect("the session has a file");
    let text = std::fs::read_to_string(&path).unwrap();
    let mut events = 0;
    // llmlint: ignore-block[tests_mirror_real_usage] The state under test is a session file whose persisted index no interface can reach (it takes 2^64 recorded events): the file is the store's documented on-disk contract (`docs/history-index.md`), read back from disk, and a corrupted index is exactly what the boundary check guards against.
    let exhausted: String = text
        .lines()
        .map(|line| {
            let mut value: Value = serde_json::from_str(line).unwrap();
            if value["type"] == "event" {
                events += 1;
                value["event"]["index"] = json!(u64::MAX);
            }
            format!("{value}\n")
        })
        .collect();
    assert!(events > 0, "the tool call recorded events: {text}");
    std::fs::write(&path, &exhausted).unwrap();
    // llmlint: ignore-end[tests_mirror_real_usage]

    let output = world.oh(
        &["history", "record", "claude-code"],
        &fixture("claude-code-post-tool-use-bash-after-answer.json"),
    );
    assert_eq!(output.status.code(), Some(1), "{}", describe(&output));
    assert!(output.stdout.is_empty(), "{}", describe(&output));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("leave no index to record at"),
        "{}",
        describe(&output)
    );
    assert_eq!(std::fs::read_to_string(&path).unwrap(), exhausted);

    // A turn end takes no event index, so the session still closes.
    world.record("claude-code", "claude-code-stop.json");
    assert_eq!(world.turns(CLAUDE_SESSION).len(), 1);
}

#[test]
fn a_tool_call_with_no_open_turn_records_nothing_and_a_session_stays_its_harnesss() {
    let world = World::new("no-turn");
    world.record("claude-code", "claude-code-user-prompt-submit.json");
    world.record("claude-code", "claude-code-stop.json");
    let before = tree(&world.store());
    world.record("claude-code", "claude-code-post-tool-use-bash.json");
    assert_eq!(tree(&world.store()), before, "no turn holds the call");

    // Codex's payload naming the Claude Code session is refused, not recorded
    // under the wrong harness.
    let foreign = edited("codex-user-prompt-submit.json", |payload| {
        payload["session_id"] = json!(CLAUDE_SESSION);
    });
    let output = world.oh(&["history", "record", "codex"], &foreign);
    assert_eq!(output.status.code(), Some(1), "{}", describe(&output));
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("is a `claude-code` session"),
        "{}",
        describe(&output)
    );
    assert_eq!(tree(&world.store()), before);
}

/// A recorded session file the reader cannot open is an error, never an empty
/// read that would pass for a session with no turns.
#[cfg(unix)]
#[test]
fn read_user_turns_reports_a_session_file_it_cannot_read() {
    use std::os::unix::fs::PermissionsExt;

    // SAFETY: geteuid reads the calling process's credentials and cannot fail.
    if unsafe { libc::geteuid() } == 0 {
        eprintln!("skipped: permission bits do not bind root");
        return;
    }
    let world = World::new("unreadable");
    world.record("claude-code", "claude-code-user-prompt-submit.json");
    let path = history_io::find_session_path(&world.store(), None, CLAUDE_SESSION)
        .unwrap()
        .unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o000)).unwrap();
    let read = history_io::read_user_turns(&world.store(), CLAUDE_SESSION);
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
    let error = read.unwrap_err();
    assert!(
        error.to_string().contains("could not access history"),
        "{error}"
    );
}

#[test]
fn reindex_rebuilds_a_lost_index_for_a_session_whose_only_turn_is_open() {
    let world = World::new("reindex-open");
    world.record("claude-code", "claude-code-user-prompt-submit.json");
    let prompt = prompt_of("claude-code-user-prompt-submit.json");
    assert_eq!(world.list().len(), 1, "listed before the index is lost");

    // The index is derived: losing all of it loses no history.
    std::fs::remove_dir_all(world.store().join(".index.d")).unwrap();
    assert!(world.list().is_empty(), "nothing names the session now");

    let reindexed = world.oh(&["history", "reindex", "--format", "json"], b"");
    assert!(reindexed.status.success(), "{}", describe(&reindexed));
    let listed = world.list();
    assert_eq!(listed.len(), 1, "{listed:#?}");
    assert_eq!(listed[0]["id"], CLAUDE_SESSION);
    assert_eq!(listed[0]["labels"]["oneharness.recorded"], "hooks");
    assert_eq!(
        texts(&world.turns(CLAUDE_SESSION)),
        [(prompt, UserTurnSource::Prompt)]
    );

    // A second reindex finds the registry whole and adds nothing to it.
    let again = world.oh(&["history", "reindex", "--format", "json"], b"");
    assert!(again.status.success(), "{}", describe(&again));
    let registry: Vec<String> = std::fs::read_dir(world.store().join(".index.d"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| {
            path.file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("recorded-")
        })
        .map(|path| std::fs::read_to_string(path).unwrap())
        .collect();
    assert_eq!(registry.concat().lines().count(), 1, "{registry:?}");
    assert_eq!(world.list().len(), 1);
}

#[test]
fn reindex_rebuilds_a_lost_index_for_a_closed_recorded_session() {
    let world = World::new("reindex-closed");
    for name in CLAUDE_JOURNEY {
        world.record("claude-code", name);
    }
    let before = world.list();
    assert_eq!(before.len(), 1, "{before:#?}");
    assert_eq!(before[0]["id"], CLAUDE_SESSION);
    let turns = texts(&world.turns(CLAUDE_SESSION));

    // The index is derived: losing all of it loses no history, and reindex
    // lists the closed session again exactly as before — its project, its
    // harness, when it began and its labels.
    std::fs::remove_dir_all(world.store().join(".index.d")).unwrap();
    let reindexed = world.oh(&["history", "reindex", "--format", "json"], b"");
    assert!(reindexed.status.success(), "{}", describe(&reindexed));
    assert_eq!(world.list(), before);
    assert_eq!(texts(&world.turns(CLAUDE_SESSION)), turns);
}

// llmlint: ignore-block[e2e_not_mocked] The real `oneharness` binary and its history writers run; only the harness process is the repository's mock harness, at the real `--bin` seam, because the deterministic gate cannot run the paid, authenticated CLIs and the test needs a launched run's history file to collide with. The payload fed to `history record` is one captured whole from a real Codex session (`tests/fixtures/hook-payloads/`).
/// A harness session id that names a launched run's history file is refused
/// (exit 1, nothing written): a person's turns never land in a launched run.
#[test]
fn a_payload_naming_a_launched_runs_history_file_records_nothing() {
    let world = World::new("launched-collision");
    let bin = mock_harness_bin("codex");
    let profiles = world.scratch.join("profiles");
    std::fs::create_dir_all(&profiles).unwrap();
    let redirect = profile_redirect(&profiles);
    let store = world.store().display().to_string();
    let mut command = world.command(oneharness_bin());
    command.env("ONEHARNESS_NO_CONFIG", "1").env(
        "MOCK_STDOUT",
        include_str!("../../../tests/fixtures/codex-exec-turn.jsonl"),
    );
    let output = world.oh_with(
        command,
        &[
            "run",
            "--harness",
            "codex",
            "--prompt",
            "the launched prompt",
            "--bin",
            &bin,
            "--env",
            &redirect,
            "--format",
            "json",
            "--history",
            "--history-dir",
            &store,
        ],
        b"",
    );
    assert_eq!(output.status.code(), Some(0), "{}", describe(&output));
    let launched = world.list();
    assert_eq!(launched.len(), 1, "{launched:#?}");
    let id = launched[0]["id"].as_str().unwrap().to_string();
    let before = tree(&world.store());

    let work = std::fs::canonicalize(world.work()).unwrap();
    let payload = edited("codex-user-prompt-submit.json", |payload| {
        payload["session_id"] = json!(id);
        payload["cwd"] = json!(work.display().to_string());
    });
    let output = world.oh(&["history", "record", "codex"], &payload);
    assert_eq!(output.status.code(), Some(1), "{}", describe(&output));
    assert!(output.stdout.is_empty(), "{}", describe(&output));
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("is not a recorded session"),
        "{}",
        describe(&output)
    );
    let unchanged = |tree: BTreeMap<PathBuf, Vec<u8>>| -> BTreeMap<PathBuf, Vec<u8>> {
        tree.into_iter()
            .filter(|(path, _)| !path.ends_with(".index.d/recorded.lock"))
            .collect()
    };
    assert_eq!(unchanged(tree(&world.store())), unchanged(before));
    assert!(world.turns(&id).is_empty());
}
// llmlint: ignore-end[e2e_not_mocked]

/// One recording to interrupt: the payloads recorded before it, and the
/// payload whose sequential writes are cut short.
struct Interruption {
    what: &'static str,
    harness: &'static str,
    session: &'static str,
    before: &'static [&'static str],
    payload: &'static str,
    /// A prompt carries no identity and records on every delivery, so a
    /// delivery after all its writes landed is a second prompt, not a retry.
    records_every_delivery: bool,
}

const INTERRUPTIONS: [Interruption; 7] = [
    Interruption {
        what: "a question completion with no pre-tool payload, in an open turn",
        harness: "claude-code",
        session: CLAUDE_SESSION,
        before: &[
            "claude-code-user-prompt-submit.json",
            "claude-code-post-tool-use-bash.json",
        ],
        payload: "claude-code-post-tool-use-ask-user-question.json",
        records_every_delivery: false,
    },
    Interruption {
        what: "a question completion after its pre-tool payload",
        harness: "claude-code",
        session: CLAUDE_SESSION,
        before: &[
            "claude-code-user-prompt-submit.json",
            "claude-code-pre-tool-use-ask-user-question.json",
        ],
        payload: "claude-code-post-tool-use-ask-user-question.json",
        records_every_delivery: false,
    },
    Interruption {
        what: "a question completion with no turn open",
        harness: "claude-code",
        session: CLAUDE_SESSION,
        before: &[
            "claude-code-user-prompt-submit.json",
            "claude-code-post-tool-use-bash.json",
            "claude-code-stop.json",
        ],
        payload: "claude-code-post-tool-use-ask-user-question.json",
        records_every_delivery: false,
    },
    Interruption {
        what: "a Codex question completion",
        harness: "codex",
        session: CODEX_SESSION,
        before: &[
            "codex-user-prompt-submit.json",
            "codex-pre-tool-use-bash.json",
            "codex-post-tool-use-bash.json",
        ],
        payload: "codex-post-tool-use-request-user-input.json",
        records_every_delivery: false,
    },
    Interruption {
        what: "a post-tool call with no pre-tool payload",
        harness: "claude-code",
        session: CLAUDE_SESSION,
        before: &["claude-code-user-prompt-submit.json"],
        payload: "claude-code-post-tool-use-bash.json",
        records_every_delivery: false,
    },
    Interruption {
        what: "a turn end",
        harness: "claude-code",
        session: CLAUDE_SESSION,
        before: &[
            "claude-code-user-prompt-submit.json",
            "claude-code-post-tool-use-bash.json",
        ],
        payload: "claude-code-stop.json",
        records_every_delivery: false,
    },
    Interruption {
        what: "a prompt that closes the open turn",
        harness: "claude-code",
        session: CLAUDE_SESSION,
        before: &[
            "claude-code-user-prompt-submit.json",
            "claude-code-post-tool-use-bash.json",
        ],
        payload: "claude-code-user-prompt-submit.json",
        records_every_delivery: true,
    },
];

/// The byte offset each line of `bytes` ends at, its newline included.
fn line_ends(bytes: &[u8]) -> Vec<usize> {
    bytes
        .iter()
        .enumerate()
        .filter(|(_, byte)| **byte == b'\n')
        .map(|(at, _)| at + 1)
        .collect()
}

/// The session's index entries of `kind` (`events-` or `runs-` segments), each
/// as the id its line carries: `(run id, event index)` or `(history id, 0)`.
fn indexed(store: &Path, relative: &str, kind: &str) -> Vec<(String, u64)> {
    let mut keys = Vec::new();
    for (path, bytes) in tree(&store.join(".index.d")) {
        if !path.to_string_lossy().starts_with(kind) {
            continue;
        }
        for line in String::from_utf8(bytes).unwrap().lines() {
            let entry: Value = serde_json::from_str(line).unwrap();
            if entry["session_path"] != relative {
                continue;
            }
            keys.push(if kind == "events-" {
                (
                    entry["run_id"].as_str().unwrap().to_string(),
                    entry["event_index"].as_u64().unwrap(),
                )
            } else {
                (entry["history_id"].as_str().unwrap().to_string(), 0)
            });
        }
    }
    keys.sort();
    keys
}

/// What the session file holds, as the same keys: its event lines' and its
/// closing lines'.
fn held(session_file: &Path, kind: &str) -> Vec<(String, u64)> {
    let mut keys: Vec<(String, u64)> = std::fs::read_to_string(session_file)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .filter_map(|line| match (kind, line["type"].as_str()) {
            ("events-", Some("event")) => Some((
                line["run_id"].as_str().unwrap().to_string(),
                line["event"]["index"].as_u64().unwrap(),
            )),
            ("runs-", Some("run")) => Some((line["history_id"].as_str().unwrap().to_string(), 0)),
            _ => None,
        })
        .collect();
    keys.sort();
    keys
}

/// Recording a payload is a sequence of writes: each session line (a tool
/// call, possibly one synthesized from a post-tool payload, its result, the
/// close of the turn an answer or prompt ends, each answer turn's opening line)
/// and, after each event or close, its index entry. Interrupted after any one
/// of them, delivering the same payload again leaves the session holding every
/// turn and event exactly once, as one uninterrupted delivery does, and after
/// `history reindex` the index names each of its lines exactly once.
#[test]
fn a_recording_interrupted_after_any_of_its_writes_is_completed_by_delivering_it_again() {
    for case in &INTERRUPTIONS {
        let world = World::new("interrupted");
        for name in case.before {
            world.record(case.harness, name);
        }
        let session_file = history_io::find_session_path(&world.store(), None, case.session)
            .unwrap()
            .unwrap();
        let landed_before = line_ends(&std::fs::read(&session_file).unwrap()).len();
        world.record(case.harness, case.payload);
        let whole = (
            texts(&world.turns(case.session)),
            shown(&world.show(case.session)),
        );
        let written = std::fs::read(&session_file).unwrap();
        let ends = line_ends(&written);
        assert!(
            ends.len() > landed_before,
            "{}: the payload wrote no line",
            case.what
        );
        let relative = session_file
            .strip_prefix(world.store())
            .unwrap()
            .to_string_lossy()
            .replace('\\', "/");
        let store = tree(&world.store());

        // `lines` of the session file landed, and the index entries of the
        // first `indexed_lines` of them: the line before the cut either got
        // its index entry or was interrupted before it.
        let last = ends.len() - usize::from(case.records_every_delivery);
        let mut cuts = Vec::new();
        for lines in landed_before + 1..=last {
            if lines < ends.len() {
                cuts.push((lines, lines));
            }
            cuts.push((lines, lines - 1));
        }
        for (lines, indexed_lines) in cuts {
            let at = format!(
                "{}, cut after line {lines} with {indexed_lines} lines indexed",
                case.what
            );
            let cut = World::new("interrupted-cut");
            // llmlint: ignore-block[tests_mirror_real_usage] The state under test is the store as a recording interrupted between two of its writes leaves it, at every such point; no interface stops a writer there on demand. Each write is one whole line appended to the session file or an index segment (the store's documented on-disk contract, `docs/history-index.md`), so the session file's first lines and the index entries naming them are exactly what such a writer leaves behind.
            for (path, bytes) in &store {
                let target = cut.store().join(path);
                std::fs::create_dir_all(target.parent().unwrap()).unwrap();
                let name = path.to_string_lossy().replace('\\', "/");
                let kept = if name == relative {
                    bytes[..ends[lines - 1]].to_vec()
                } else if name.contains("/events-") || name.contains("/runs-") {
                    let indexed_to = if indexed_lines == 0 {
                        0
                    } else {
                        ends[indexed_lines - 1] as u64
                    };
                    let mut kept = Vec::new();
                    for line in bytes.split_inclusive(|byte| *byte == b'\n') {
                        let entry: Value = serde_json::from_slice(line).unwrap();
                        let end =
                            entry["offset"].as_u64().unwrap() + entry["length"].as_u64().unwrap();
                        if entry["session_path"] != relative.as_str() || end <= indexed_to {
                            kept.extend_from_slice(line);
                        }
                    }
                    kept
                } else {
                    bytes.clone()
                };
                std::fs::write(target, kept).unwrap();
            }
            // llmlint: ignore-end[tests_mirror_real_usage]

            let retried = cut.oh(&["history", "record", case.harness], &fixture(case.payload));
            assert_hook_ok(&retried, &at);
            assert_eq!(
                (
                    texts(&cut.turns(case.session)),
                    shown(&cut.show(case.session))
                ),
                whole,
                "{at}: every turn and event once, nothing lost"
            );
            let cut_file = cut.store().join(&relative);
            let reindexed = cut.oh(&["history", "reindex"], b"");
            assert!(reindexed.status.success(), "{at}: {}", describe(&reindexed));
            for kind in ["events-", "runs-"] {
                assert_eq!(
                    indexed(&cut.store(), &relative, kind),
                    held(&cut_file, kind),
                    "{at}: the {kind} index names each line once"
                );
            }
            assert_eq!(cut.list().len(), 1, "{at}");
        }
    }
}
