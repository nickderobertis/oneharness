//! A recorded session — a harness session oneharness did not launch, recorded
//! through its hooks by `oneharness history record` — reads as a regular
//! session of turns to the released `oneharness-core` 0.34.0: the history
//! reader onepipeline and onepipeline-ui link (a pinned dev-dependency; see
//! this crate's `Cargo.toml`). Each prompt and each question-tool answer is one
//! record, holding the tool events fed during it, with no reader change.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use oneharness_core::io::scratch::ScratchDir;
use oneharness_core_v0_34 as released;

#[path = "../../../tests/profile-scratch/profile_scratch.rs"]
mod profile_scratch;
#[cfg(unix)]
use profile_scratch::profile_redirect;

const SESSION: &str = "52beb43b-5782-4a2d-a40b-92439b068006";

/// A record as `(prompt, [(event kind, tool name)])`.
type Turn<'a> = (&'a str, Vec<(&'a str, Option<&'a str>)>);

fn oneharness_bin() -> PathBuf {
    workspace_bin("oneharness")
}

/// A binary this crate's Nx `test` target builds beside it.
fn workspace_bin(name: &str) -> PathBuf {
    let test_exe = std::env::current_exe().expect("test executable path");
    let profile_dir = test_exe
        .parent()
        .and_then(Path::parent)
        .expect("test executable under <target>/<profile>/deps");
    let path = profile_dir.join(format!("{name}{}", std::env::consts::EXE_SUFFIX));
    assert!(
        path.is_file(),
        "{} is not built; run the workspace suite with `just test`",
        path.display()
    );
    path
}

fn fixture(name: &str) -> Vec<u8> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/hook-payloads")
        .join(name);
    std::fs::read(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

/// Feed one captured payload to the real `history record`, as a hook would.
fn record(scratch: &ScratchDir, store: &Path, name: &str) {
    let mut command = Command::new(oneharness_bin());
    for (var, _) in std::env::vars_os() {
        if var.to_string_lossy().starts_with("ONEHARNESS_") {
            command.env_remove(var);
        }
    }
    std::fs::write(scratch.join("user.toml"), "").unwrap();
    let mut child = command
        .args(["history", "record", "claude-code"])
        .current_dir(scratch.path())
        .env("ONEHARNESS_CONFIG", scratch.join("user.toml"))
        .env("ONEHARNESS_HISTORY_DIR", store)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(&fixture(name))
        .unwrap();
    let output = child.wait_with_output().unwrap();
    assert_eq!(output.status.code(), Some(0), "{name}: {output:?}");
    assert!(output.stdout.is_empty(), "{name}: {output:?}");
}

#[test]
fn oneharness_core_0_34_0_reads_a_recorded_session_as_one_record_per_turn() {
    let scratch = ScratchDir::new("history-compat-recorded").unwrap();
    let store = scratch.join("store");
    for name in [
        "claude-code-user-prompt-submit.json",
        "claude-code-post-tool-use-bash.json",
        "claude-code-post-tool-use-ask-user-question.json",
        "claude-code-post-tool-use-bash-after-answer.json",
        "claude-code-stop.json",
    ] {
        record(&scratch, &store, name);
    }
    let path = oneharness_core::io::history::find_session_path(&store, None, SESSION)
        .unwrap()
        .expect("the recorded session's file");

    let records = released::io::history::read_session(&path).unwrap();
    let turns: Vec<Turn> = records
        .iter()
        .map(|record| {
            (
                record.prompt.as_str(),
                record
                    .events
                    .iter()
                    .flatten()
                    .map(|event| (event.kind.as_str(), event.name.as_deref()))
                    .collect(),
            )
        })
        .collect();
    let prompt = String::from_utf8(fixture("claude-code-user-prompt-submit.json")).unwrap();
    let prompt: serde_json::Value = serde_json::from_str(&prompt).unwrap();
    assert_eq!(
        turns,
        [
            (
                prompt["prompt"].as_str().unwrap(),
                vec![
                    ("tool_call", Some("Bash")),
                    ("tool_result", Some("Bash")),
                    ("tool_call", Some("AskUserQuestion")),
                    ("tool_result", Some("AskUserQuestion")),
                ]
            ),
            ("Large", vec![]),
            (
                "Roughly oval, with one flat edge",
                vec![("tool_call", Some("Bash")), ("tool_result", Some("Bash"))]
            ),
        ]
    );
    for record in &records {
        assert_eq!(record.session_id.as_deref(), Some(SESSION));
        assert!(!record.timestamp.is_empty(), "the time the turn began");
    }

    // Its display reader shows the same three turns, none of them in flight,
    // and its listing names the session.
    let shown = released::io::history::read_session_display(&path).unwrap();
    assert_eq!(shown.len(), 3);
    for entry in &shown {
        assert!(
            matches!(
                entry,
                released::domain::history::HistoryShowEntry::Record(_)
            ),
            "{entry:?}"
        );
    }
    let listed = released::io::history::list_sessions(&store, None, Default::default()).unwrap();
    assert_eq!(listed.len(), 1, "{listed:?}");
    assert_eq!(listed[0].id, SESSION);
    assert_eq!(listed[0].record_count, 3);
}

/// How a Codex turn started is in the history only of a turn that has those
/// steps, a controlled Codex one. This build reads that record and every other;
/// the released 0.34.0 reads every other, and is never handed the new one as
/// something it is not.
#[cfg(unix)]
#[test]
fn oneharness_core_0_34_0_reads_every_run_that_records_no_start() {
    // Under /tmp: the controlled run binds a socket whose address is bounded.
    let scratch = ScratchDir::under(Path::new("/tmp"), "history-compat-start").unwrap();
    let mock = workspace_bin("oneharness-mock-harness");
    let run = |harness: &str, stdout: &str, extra: &[&str]| -> PathBuf {
        let store = scratch.join(format!("store-{harness}-{}", extra.len()));
        let output = Command::new(oneharness_bin())
            .env("ONEHARNESS_NO_CONFIG", "1")
            .env("XDG_STATE_HOME", scratch.join("state"))
            .env("CODEX_HOME", scratch.join("codex-home"))
            .env("ONEHARNESS_INTERNAL_APP_SERVER_LINGER_MS", "200")
            .env("MOCK_STDOUT", stdout)
            .args(["run", "--harness", harness, "--prompt", "compat"])
            .args(["--bin", &format!("{harness}={}", mock.display())])
            .args(["--env", &profile_redirect(&scratch)])
            .args(["--format", "json", "--history", "--history-dir"])
            .arg(&store)
            .arg("--cwd")
            .arg(scratch.path())
            .args(extra)
            .output()
            .expect("run oneharness");
        assert!(output.status.success(), "{harness}: {output:?}");
        store
    };
    std::fs::create_dir_all(scratch.join("codex-home")).unwrap();
    let codex = include_str!("../../../tests/fixtures/codex-exec-turn.jsonl");
    let claude = r#"{"type":"result","subtype":"success","result":"done"}"#;
    let sessions = scratch.join("sessions");
    let control = [
        "--control",
        "--session",
        "start",
        "--session-dir",
        sessions.to_str().unwrap(),
    ];

    for (harness, stdout, extra, starts) in [
        ("claude-code", claude, &[][..], false),
        ("codex", codex, &[][..], false),
        ("codex", codex, &control[..], true),
    ] {
        let store = run(harness, stdout, extra);
        let listed =
            oneharness_core::io::history::list_sessions(&store, None, Default::default()).unwrap();
        assert_eq!(listed.len(), 1, "{harness}: {listed:?}");
        let file = Path::new(&listed[0].path);
        let ours = oneharness_core::io::history::read_session(file).unwrap();
        assert_eq!(ours.len(), 1, "{harness}: this build reads its own record");
        assert_eq!(
            ours[0].startup.is_some(),
            starts,
            "{harness}: {:?}",
            ours[0]
        );
        assert_eq!(
            std::fs::read_to_string(file)
                .unwrap()
                .contains("\"startup\""),
            starts,
            "{harness}: absent means no key at all"
        );
        let theirs = released::io::history::read_session(file).map_or(0, |records| records.len());
        assert_eq!(theirs, usize::from(!starts), "{harness}");
    }
}
