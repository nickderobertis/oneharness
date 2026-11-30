//! End-to-end journeys for `oneharness session context`: whether a named
//! session's conversation can still be resumed, and how large its context is,
//! read from the harness's own stored conversation without changing anything.
//!
//! Each drives the real `oneharness` binary. The harness process is the
//! repository's mock harness at the `--bin` seam, because the deterministic
//! gate cannot run the paid, authenticated CLIs: under
//! `MOCK_CLAUDE_SESSIONS` it files each Claude Code conversation under its
//! working directory's project directory and records every call's usage, as
//! Claude Code does; codex's rollout is the recorded capture
//! `tests/fixtures/codex-rollout-token-counts.jsonl`, byte for byte.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use oneharness_core::io::scratch::ScratchDir;
use serde_json::Value;

#[path = "../../../tests/profile-scratch/profile_scratch.rs"]
mod profile_scratch;
use profile_scratch::ProfileScratch;

const ROLLOUT: &str = include_str!("../../../tests/fixtures/codex-rollout-token-counts.jsonl");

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

// llmlint: ignore-block[e2e_not_mocked] These journeys drive the real built `oneharness`; only the harness subprocess is replaced, by the repository's mock harness at the existing `--bin` seam, because the paid, authenticated CLIs cannot run in the deterministic gate. The mock files conversations where the real harnesses do, and codex's rollout is a recorded capture (module doc).
fn bin(id: &str) -> String {
    format!(
        "{id}={}",
        workspace_bin("oneharness-mock-harness").display()
    )
}
// llmlint: ignore-end[e2e_not_mocked]

/// One invocation of the binary, with `envs` set and every ambient
/// `ONEHARNESS_*` override, `CLAUDE_CONFIG_DIR` and `CODEX_HOME` removed, so
/// the host's own configuration and identities never reach an assertion.
/// Without `--config`, configuration is off (`ONEHARNESS_NO_CONFIG=1`);
/// without `--format`, it is `--format json`.
fn oh(args: &[&str], envs: &[(&str, &str)]) -> Output {
    oh_unset(args, envs, &[])
}

/// [`oh`] with the variables `unset` also removed from the environment.
fn oh_unset(args: &[&str], envs: &[(&str, &str)], unset: &[&str]) -> Output {
    oh_in(None, args, envs, unset)
}

/// [`oh_unset`] run from `dir` when it is given, as a caller in that project.
fn oh_in(dir: Option<&Path>, args: &[&str], envs: &[(&str, &str)], unset: &[&str]) -> Output {
    let profiles = ProfileScratch::new();
    let mut cmd = Command::new(workspace_bin("oneharness"));
    for (var, _) in std::env::vars().filter(|(var, _)| {
        var.starts_with("ONEHARNESS_") || var == "CLAUDE_CONFIG_DIR" || var == "CODEX_HOME"
    }) {
        cmd.env_remove(var);
    }
    if !args.contains(&"--config") {
        cmd.env("ONEHARNESS_NO_CONFIG", "1");
    }
    let mut argv: Vec<&str> = args.to_vec();
    // A spawned mock flushes its coverage profile into scratch space.
    if matches!(args.first(), Some(&"run") | Some(&"compact")) {
        argv.extend(["--env", profiles.as_str()]);
    }
    if !args.contains(&"--format") {
        argv.extend(["--format", "json"]);
    }
    cmd.args(&argv);
    for (key, value) in envs {
        cmd.env(key, value);
    }
    for key in unset {
        cmd.env_remove(key);
    }
    if let Some(dir) = dir {
        cmd.current_dir(dir);
    }
    cmd.output().expect("run oneharness")
}

fn json(output: &Output) -> Value {
    serde_json::from_slice(&output.stdout).unwrap_or_else(|err| {
        panic!(
            "stdout was not JSON ({err}):\n{}\n--- stderr ---\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        )
    })
}

/// Every file under `roots`, with its bytes — or, for one a test made
/// unreadable on purpose, the error reading it gave.
type Snapshot = Vec<(PathBuf, Result<Vec<u8>, std::io::ErrorKind>)>;

fn files(roots: &[PathBuf]) -> Snapshot {
    let mut out = Vec::new();
    let mut stack = roots.to_vec();
    while let Some(dir) = stack.pop() {
        for entry in std::fs::read_dir(dir).unwrap().flatten() {
            let path = entry.path();
            if path.is_dir() {
                stack.push(path);
            } else {
                let bytes = std::fs::read(&path).map_err(|err| err.kind());
                out.push((path, bytes));
            }
        }
    }
    out.sort();
    out
}

/// The one file under `root` named `name`.
fn find(root: &Path, name: &str) -> PathBuf {
    let found: Vec<PathBuf> = files(&[root.to_path_buf()])
        .into_iter()
        .map(|(path, _)| path)
        .filter(|path| path.file_name().is_some_and(|n| n == name))
        .collect();
    assert_eq!(
        found.len(),
        1,
        "one {name} under {}: {found:?}",
        root.display()
    );
    found[0].clone()
}

/// Writes `text` as the configuration file at `path`, holding it first to the
/// reader of `oneharness-core` 0.34, the engine onejudge links: that reader
/// refuses an unknown key, so a key the verb needed but 0.34 never knew would
/// break onejudge's reading of the same file. Every journey writes its
/// configuration through here, so none is left unchecked.
fn write_config(path: &Path, text: &str) {
    std::fs::write(path, text).unwrap();
    let written = std::fs::read_to_string(path).unwrap();
    if let Err(message) = oneharness_core_0_34::domain::config::parse(&written) {
        panic!(
            "oneharness-core 0.34 refuses {}: {message}\n{written}",
            path.display()
        );
    }
}

#[test]
fn the_0_34_reader_refuses_a_key_it_does_not_know() {
    // What makes `write_config`'s check a check: the anchor is the strict
    // reader, not one that accepts anything.
    let refused = oneharness_core_0_34::domain::config::parse("context_budget = 1\n")
        .expect_err("0.34 refuses an unknown key");
    assert!(refused.contains("context_budget"), "{refused}");
}

struct World {
    dir: ScratchDir,
}

impl World {
    fn new(tag: &str) -> Self {
        let dir = ScratchDir::new(&format!("session-context-{tag}")).unwrap();
        for sub in ["a", "b", "store", "home"] {
            std::fs::create_dir_all(dir.join(sub)).unwrap();
        }
        Self { dir }
    }

    fn path(&self, sub: &str) -> PathBuf {
        self.dir.join(sub)
    }

    fn s(&self, sub: &str) -> String {
        self.path(sub).display().to_string()
    }

    /// Runs `call` — a `session context` invocation — and holds it to writing
    /// nothing: every file of the session store and of the harness home (the
    /// mock's conversation files, a codex thread's rollout) is byte-for-byte
    /// what it was before.
    fn unchanged<T>(&self, call: impl FnOnce() -> T) -> T {
        let roots = [self.path("store"), self.path("home")];
        let before = files(&roots);
        let out = call();
        let after = files(&roots);
        let changed: Vec<&PathBuf> = before
            .iter()
            .chain(&after)
            .map(|(path, _)| path)
            .filter(|path| {
                let bytes =
                    |set: &Snapshot| set.iter().find(|(p, _)| p == *path).map(|(_, b)| b.clone());
                bytes(&before) != bytes(&after)
            })
            .collect();
        assert!(
            changed.is_empty(),
            "`session context` must change neither the store nor the conversation; it changed {changed:?}"
        );
        out
    }

    /// `session context --session watch` asked about project `project`, held
    /// to writing nothing.
    fn context(&self, project: &str, extra: &[&str], envs: &[(&str, &str)]) -> Value {
        let (cwd, store) = (self.s(project), self.s("store"));
        let mut args = vec![
            "session",
            "context",
            "--session",
            "watch",
            "--cwd",
            &cwd,
            "--session-dir",
            &store,
        ];
        args.extend_from_slice(extra);
        let out = self.unchanged(|| oh(&args, envs));
        assert_eq!(out.status.code(), Some(0), "both statuses exit 0: {out:?}");
        json(&out)
    }
}

// llmlint: ignore-block[e2e_not_mocked] The real `oneharness` binary runs, compacts and reads; only the harness process is the mock harness, at the `--bin` seam (module doc).
#[test]
fn session_context_reads_a_claude_conversation_through_its_life() {
    let w = World::new("claude");
    // The identity's environment comes from configuration, as a variant's
    // would: the same file locates the conversation for every verb.
    let config = w.path("oneharness.toml");
    write_config(
        &config,
        &format!(
            "[env]\nCLAUDE_CONFIG_DIR = {:?}\nMOCK_CLAUDE_SESSIONS = \"1\"\n",
            w.s("home")
        ),
    );
    let (cfg, a, store, b) = (
        config.display().to_string(),
        w.s("a"),
        w.s("store"),
        bin("claude-code"),
    );
    let session = [
        "--session",
        "watch",
        "--session-dir",
        &store,
        "--cwd",
        &a,
        "--bin",
        &b,
        "--config",
        &cfg,
    ];
    let turn = |prompt: &str| {
        let mut args = vec!["run", "--harness", "claude-code", "--mode", "bypass"];
        args.extend(["--prompt", prompt]);
        args.extend_from_slice(&session);
        let out = oh(&args, &[]);
        assert!(out.status.success(), "{out:?}");
        json(&out)
    };
    let context = |project: &str| w.context(project, &["--config", &cfg], &[]);

    turn("alpha");
    let report = turn("beta");
    let token = report["session"]["token"].as_str().unwrap().to_string();
    let usage = &report["results"][0]["usage"];
    let reported = ["input_tokens", "cache_read_tokens", "cache_write_tokens"]
        .iter()
        .map(|key| {
            usage[key]
                .as_u64()
                .unwrap_or_else(|| panic!("{key}: {usage}"))
        })
        .sum::<u64>();

    let before = files(&[w.path("store"), w.path("home")]);
    let answer = context("a");
    assert_eq!(answer["status"], "resumable", "{answer}");
    assert_eq!(answer["schema_version"], "0.1");
    assert_eq!(answer["session"], "watch");
    assert_eq!(answer["harness"], "claude-code");
    assert_eq!(answer["token"], token.as_str());
    // The last call's input + cache-read + cache-write, not the first's.
    assert_eq!(answer["context_tokens"], reported, "{answer} vs {usage}");
    assert_eq!(answer["context_tokens"], 3 + 2_000 + 102);
    assert!(answer["reason"].is_null(), "{answer}");
    assert_eq!(
        files(&[w.path("store"), w.path("home")]),
        before,
        "reading the session changes neither store"
    );

    // Compacted, the name continues the fork, and so does the answer.
    let mut args = vec!["compact"];
    args.extend_from_slice(&session);
    let out = oh(&args, &[]);
    assert!(out.status.success(), "{out:?}");
    let fork = json(&out)["token"].as_str().unwrap().to_string();
    assert_ne!(fork, token);
    let answer = context("a");
    assert_eq!(answer["status"], "resumable", "{answer}");
    assert_eq!(answer["token"], fork.as_str());

    // One turn on the fork is its first call.
    turn("gamma");
    let answer = context("a");
    assert_eq!(answer["token"], fork.as_str());
    assert_eq!(answer["context_tokens"], 3 + 1_000 + 101, "{answer}");

    // Directory B has nothing recorded.
    let answer = context("b");
    assert_eq!(answer["status"], "not-resumable", "{answer}");
    assert!(
        answer["harness"].is_null() && answer["token"].is_null(),
        "{answer}"
    );
    let reason = answer["reason"].as_str().unwrap();
    assert!(reason.contains("no conversation is recorded"), "{reason}");
    assert!(reason.contains(&w.s("b")), "{reason}");

    // A last assistant message with no usage: still resumable, size unknown.
    let transcript = find(&w.path("home"), &format!("{fork}.jsonl"));
    let text = std::fs::read_to_string(&transcript).unwrap();
    let mut lines: Vec<Value> = text
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    let last = lines
        .iter_mut()
        .rev()
        .find(|v| v["type"] == "assistant")
        .expect("the mock recorded the call");
    last["message"].as_object_mut().unwrap().remove("usage");
    let edited: Vec<String> = lines.iter().map(Value::to_string).collect();
    std::fs::write(&transcript, edited.join("\n") + "\n").unwrap();
    let answer = context("a");
    assert_eq!(answer["status"], "resumable", "{answer}");
    assert!(answer["context_tokens"].is_null(), "{answer}");
    let reason = answer["reason"].as_str().unwrap();
    assert!(reason.contains("could not be read"), "{reason}");
    // The text view says the same: the status, the session, why no size.
    let mut args = vec!["session", "context", "--format", "text"];
    args.extend_from_slice(&session[..6]);
    args.extend(["--config", &cfg]);
    let out = oh(&args, &[]);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(
        text.starts_with("resumable · session watch on claude-code\n  size unknown: "),
        "{text}"
    );

    // The transcript gone from A's project directory: the record outlives it.
    std::fs::remove_file(&transcript).unwrap();
    let answer = context("a");
    assert_eq!(answer["status"], "not-resumable", "{answer}");
    assert_eq!(answer["token"], fork.as_str());
    let reason = answer["reason"].as_str().unwrap();
    assert!(
        reason.contains(&transcript.display().to_string()),
        "names {}: {reason}",
        transcript.display()
    );

    // With neither `CLAUDE_CONFIG_DIR` nor a home directory there is nowhere
    // to look, and the answer says so rather than guessing.
    let home_var = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
    let mut args = vec!["session", "context"];
    args.extend_from_slice(&session[..6]);
    let out = oh_unset(&args, &[], &[home_var]);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    let answer = json(&out);
    assert_eq!(answer["status"], "not-resumable", "{answer}");
    let reason = answer["reason"].as_str().unwrap();
    assert!(
        reason.contains("no Claude Code config directory"),
        "{reason}"
    );
}

#[test]
fn session_context_reads_a_codex_rollout_and_refuses_what_it_cannot_answer() {
    let w = World::new("codex");
    let home = w.s("home");
    let env = [("CODEX_HOME", home.as_str()), ("MOCK_CODEX_SESSIONS", "1")];
    let (a, store, b) = (w.s("a"), w.s("store"), bin("codex"));
    // A real turn records the session in A, naming its thread.
    let out = oh(
        &[
            "run",
            "--harness",
            "codex",
            "--mode",
            "bypass",
            "--prompt",
            "alpha",
            "--session",
            "watch",
            "--session-dir",
            &store,
            "--cwd",
            &a,
            "--bin",
            &b,
        ],
        &env,
    );
    assert!(out.status.success(), "{out:?}");
    let thread = json(&out)["session"]["token"].as_str().unwrap().to_string();
    // That thread's rollout is the recorded capture, byte for byte.
    let rollout = find(
        &w.path("home"),
        &format!("rollout-2026-11-02T00-00-00-{thread}.jsonl"),
    );
    std::fs::write(&rollout, ROLLOUT).unwrap();

    let answer = w.context("a", &[], &env);
    assert_eq!(answer["status"], "resumable", "{answer}");
    assert_eq!(answer["harness"], "codex");
    assert_eq!(answer["token"], thread.as_str());
    // `input_tokens` already counts its 12,928 cached tokens: 13,180, never
    // the 26,108 adding them again would give.
    assert_eq!(answer["context_tokens"], 13_180, "{answer}");
    assert!(answer["reason"].is_null(), "{answer}");
    let text = |session: &str| {
        let out = w.unchanged(|| {
            oh(
                &[
                    "session",
                    "context",
                    "--session",
                    session,
                    "--cwd",
                    &a,
                    "--session-dir",
                    &store,
                    "--format",
                    "text",
                ],
                &env,
            )
        });
        assert_eq!(out.status.code(), Some(0), "{out:?}");
        String::from_utf8_lossy(&out.stdout).into_owned()
    };
    assert_eq!(
        text("watch"),
        "resumable · session watch on codex · context 13180 tokens\n"
    );
    assert!(
        text("never-run").starts_with("not-resumable · session never-run\n  why: no conversation"),
        "{}",
        text("never-run")
    );

    // An earlier call's usage is readable, the last call's is not (its
    // `input_tokens` is not a number), and a rate-limit-only update with
    // `info: null` follows: the earlier size describes no current context,
    // so the size is unknown rather than stale.
    let mut lines: Vec<Value> = ROLLOUT
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    let last = lines.last_mut().unwrap();
    last["payload"]["info"]["last_token_usage"]["input_tokens"] = Value::from("13180");
    lines.push(serde_json::json!({
        "type": "event_msg",
        "payload": {"type": "token_count", "info": null, "rate_limits": {}},
    }));
    let edited: Vec<String> = lines.iter().map(Value::to_string).collect();
    std::fs::write(&rollout, edited.join("\n") + "\n").unwrap();
    let answer = w.context("a", &[], &env);
    assert_eq!(answer["status"], "resumable", "{answer}");
    assert!(
        answer["context_tokens"].is_null(),
        "an unreadable last call leaves no size, not the earlier one: {answer}"
    );
    let reason = answer["reason"].as_str().unwrap();
    assert!(reason.contains("last `token_count`"), "{reason}");

    // Rollouts whose last word on the size is something else: each answer
    // stays `resumable` with no size, and says which.
    let rate_only = serde_json::json!({
        "type": "event_msg",
        "payload": {"type": "token_count", "info": null, "rate_limits": {}},
    });
    let compacted = serde_json::json!({"type": "compacted", "payload": {"message": "summary"}});
    let unreadable_call = serde_json::json!({
        "type": "event_msg",
        "payload": {"type": "token_count", "info": {"last_token_usage": {"output_tokens": 5}}},
    });
    let unknown_size = |extra: &[&Value], with_fixture: bool, says: &str| {
        let mut lines: Vec<String> = if with_fixture {
            ROLLOUT.lines().map(str::to_string).collect()
        } else {
            Vec::new()
        };
        lines.extend(extra.iter().map(|v| v.to_string()));
        std::fs::write(&rollout, lines.join("\n") + "\n").unwrap();
        let answer = w.context("a", &[], &env);
        assert_eq!(answer["status"], "resumable", "{answer}");
        assert!(answer["context_tokens"].is_null(), "{answer}");
        let reason = answer["reason"].as_str().unwrap();
        assert!(reason.contains(says), "expected `{says}`: {reason}");
    };
    // Only rate-limit updates: no call reported at all.
    unknown_size(&[&rate_only, &rate_only], false, "reporting a model call");
    // Compacted after the last call: that call's size is the old context's.
    unknown_size(
        &[&compacted, &rate_only],
        true,
        "compacted after its last model call",
    );
    // A call after the compaction whose figure is unreadable: its own reason.
    unknown_size(&[&compacted, &unreadable_call], true, "carries no readable");
    // A readable call after the compaction is the new context's size.
    let resumed_call = serde_json::json!({
        "type": "event_msg",
        "payload": {"type": "token_count", "info": {"last_token_usage": {
            "input_tokens": 500, "cached_input_tokens": 120,
        }}},
    });
    let mut lines: Vec<String> = ROLLOUT.lines().map(str::to_string).collect();
    lines.extend([compacted.to_string(), resumed_call.to_string()]);
    std::fs::write(&rollout, lines.join("\n") + "\n").unwrap();
    let answer = w.context("a", &[], &env);
    assert_eq!(answer["status"], "resumable", "{answer}");
    assert_eq!(answer["context_tokens"], 500, "{answer}");
    assert!(answer["reason"].is_null(), "{answer}");

    // A rollout with no readable `last_token_usage`.
    let stripped: Vec<String> = ROLLOUT
        .lines()
        .map(|l| {
            let mut v: Value = serde_json::from_str(l).unwrap();
            v["payload"]["info"]
                .as_object_mut()
                .unwrap()
                .remove("last_token_usage");
            v.to_string()
        })
        .collect();
    std::fs::write(&rollout, stripped.join("\n") + "\n").unwrap();
    let answer = w.context("a", &[], &env);
    assert_eq!(answer["status"], "resumable", "{answer}");
    assert!(answer["context_tokens"].is_null(), "{answer}");
    let reason = answer["reason"].as_str().unwrap();
    assert!(reason.contains("last_token_usage"), "{reason}");

    // The rollout gone.
    std::fs::remove_file(&rollout).unwrap();
    let answer = w.context("a", &[], &env);
    assert_eq!(answer["status"], "not-resumable", "{answer}");
    assert_eq!(answer["token"], thread.as_str());
    let reason = answer["reason"].as_str().unwrap();
    assert!(
        reason.contains(&format!("rollout-*-{thread}.jsonl")),
        "names the rollout: {reason}"
    );

    // A session `run --session` recorded on a harness whose conversations
    // oneharness does not read: OpenCode, answering with its captured stream.
    let opencode = std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/opencode_run.jsonl"),
    )
    .unwrap();
    let ob = bin("opencode");
    let out = oh(
        &[
            "run",
            "--harness",
            "opencode",
            "--mode",
            "bypass",
            "--prompt",
            "alpha",
            "--session",
            "elsewhere",
            "--session-dir",
            &store,
            "--cwd",
            &a,
            "--bin",
            &ob,
        ],
        &[("MOCK_STDOUT", &opencode)],
    );
    assert!(out.status.success(), "{out:?}");
    let opencode_token = json(&out)["session"]["token"]
        .as_str()
        .unwrap_or_else(|| panic!("opencode records its session: {out:?}"))
        .to_string();
    let out = w.unchanged(|| {
        oh(
            &[
                "session",
                "context",
                "--session",
                "elsewhere",
                "--cwd",
                &a,
                "--session-dir",
                &store,
            ],
            &env,
        )
    });
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    let answer = json(&out);
    assert_eq!(answer["status"], "not-resumable", "{answer}");
    assert_eq!(answer["harness"], "opencode");
    assert_eq!(answer["token"], opencode_token.as_str());
    let reason = answer["reason"].as_str().unwrap();
    assert!(reason.contains("`opencode`"), "{reason}");

    // With neither `CODEX_HOME` nor a home directory there is no rollout to
    // look for, and the answer says so.
    let home_var = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
    let out = w.unchanged(|| {
        oh_unset(
            &[
                "session",
                "context",
                "--session",
                "watch",
                "--cwd",
                &a,
                "--session-dir",
                &store,
            ],
            &[],
            &[home_var],
        )
    });
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    let answer = json(&out);
    assert_eq!(answer["status"], "not-resumable", "{answer}");
    let reason = answer["reason"].as_str().unwrap();
    assert!(reason.contains("no codex home"), "{reason}");

    // A refused invocation is not an answer.
    let out = w.unchanged(|| {
        oh(
            &[
                "session",
                "context",
                "--session",
                "",
                "--session-dir",
                &store,
            ],
            &env,
        )
    });
    assert_eq!(out.status.code(), Some(2), "{out:?}");
    assert!(out.stdout.is_empty(), "{out:?}");
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("--session"),
        "{out:?}"
    );
}

/// The answer about the size, when the conversation is there but its size is
/// not read: `resumable`, `context_tokens` null, and a reason saying `says`.
fn unknown_size(answer: &Value, says: &str) {
    assert_eq!(answer["status"], "resumable", "{answer}");
    assert!(answer["context_tokens"].is_null(), "{answer}");
    let reason = answer["reason"].as_str().unwrap();
    assert!(reason.contains(says), "expected `{says}`: {reason}");
}

/// The working-directory spelling Claude Code files a project under: every
/// unit that is not an ASCII letter or digit made `-`. Only the symlinked
/// project, a unix-only journey, needs it spelled out.
#[cfg(unix)]
fn claude_dir_name(path: &Path) -> String {
    path.display()
        .to_string()
        .chars()
        .flat_map(|c| {
            let (ch, n) = if c.is_ascii_alphanumeric() {
                (c, 1)
            } else {
                ('-', c.len_utf16())
            };
            std::iter::repeat_n(ch, n)
        })
        .collect()
}

#[test]
fn session_context_reads_a_claude_transcript_as_claude_code_writes_it() {
    let w = World::new("claude-shapes");
    // A project whose path is not ASCII: Claude Code files it one `-` per
    // UTF-16 unit, so `é` is one and `🦀` two.
    let sub = "a-é🦀";
    std::fs::create_dir_all(w.path(sub)).unwrap();
    let (project, store, home, b) = (w.s(sub), w.s("store"), w.s("home"), bin("claude-code"));
    let env = [
        ("CLAUDE_CONFIG_DIR", home.as_str()),
        ("MOCK_CLAUDE_SESSIONS", "1"),
    ];
    let out = oh(
        &[
            "run",
            "--harness",
            "claude-code",
            "--mode",
            "bypass",
            "--prompt",
            "alpha",
            "--session",
            "watch",
            "--session-dir",
            &store,
            "--cwd",
            &project,
            "--bin",
            &b,
        ],
        &env,
    );
    assert!(out.status.success(), "{out:?}");
    let token = json(&out)["session"]["token"].as_str().unwrap().to_string();
    let transcript = find(&w.path("home"), &format!("{token}.jsonl"));
    let filed = transcript.parent().unwrap().file_name().unwrap();
    assert!(
        filed.to_string_lossy().ends_with("a----"),
        "filed per UTF-16 unit: {}",
        transcript.display()
    );
    let read = || w.context(sub, &[], &env);
    let answer = read();
    assert_eq!(answer["status"], "resumable", "{answer}");
    assert_eq!(answer["token"], token.as_str());
    assert_eq!(answer["context_tokens"], 3 + 1_000 + 101, "{answer}");

    let original: Vec<String> = std::fs::read_to_string(&transcript)
        .unwrap()
        .lines()
        .map(str::to_string)
        .collect();
    let read_with = |lines: &[String]| {
        std::fs::write(&transcript, lines.join("\n") + "\n").unwrap();
        read()
    };
    // The same transcript with its last assistant message's usage replaced.
    let with_usage = |usage: Value| {
        let mut lines: Vec<Value> = original
            .iter()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        let last = lines
            .iter_mut()
            .rev()
            .find(|v| v["type"] == "assistant")
            .expect("the mock recorded the call");
        last["message"]["usage"] = usage;
        lines.iter().map(Value::to_string).collect::<Vec<_>>()
    };

    // What is no model call of this conversation is passed over: a
    // subagent's message, one Claude Code wrote itself, a line that is not
    // JSON, and a final record cut off mid-write.
    let mut noisy = original.clone();
    noisy.extend([
        r#"{"type":"assistant","isSidechain":true,"message":{"model":"claude","usage":{"input_tokens":99999}}}"#.to_string(),
        r#"{"type":"assistant","message":{"model":"<synthetic>","usage":{"input_tokens":0}}}"#.to_string(),
        "not json".to_string(),
        r#"{"type":"assistant","message":{"usage":{"input_tokens":9"#.to_string(),
    ]);
    assert_eq!(read_with(&noisy)["context_tokens"], 3 + 1_000 + 101);

    // Cache figures the message does not carry count as none.
    let answer = read_with(&with_usage(serde_json::json!({"input_tokens": 7})));
    assert_eq!(answer["context_tokens"], 7, "{answer}");
    assert!(answer["reason"].is_null(), "{answer}");
    // ...and so do those it carries as `null`.
    let answer = read_with(&with_usage(serde_json::json!({
        "input_tokens": 4,
        "cache_read_input_tokens": null,
        "cache_creation_input_tokens": 6,
    })));
    assert_eq!(answer["context_tokens"], 4 + 6, "{answer}");
    // A cache figure that is there but is no count, and figures whose sum
    // overflows, leave the size unread rather than guessed.
    unknown_size(
        &read_with(&with_usage(
            serde_json::json!({"input_tokens": 4, "cache_read_input_tokens": -5}),
        )),
        "carries no readable usage",
    );
    unknown_size(
        &read_with(&with_usage(
            serde_json::json!({"input_tokens": u64::MAX, "cache_creation_input_tokens": 1}),
        )),
        "carries no readable usage",
    );

    // A transcript with no assistant message has no call to read.
    let unanswered: Vec<String> = original
        .iter()
        .filter(|l| !l.contains(r#""type":"assistant""#))
        .cloned()
        .collect();
    unknown_size(&read_with(&unanswered), "no assistant message");

    // Compacted after its last call, the size is the old context's; the next
    // call after the compaction is read again.
    let mut compacted = original.clone();
    compacted.push(r#"{"type":"system","subtype":"compact_boundary"}"#.to_string());
    unknown_size(
        &read_with(&compacted),
        "compacted after its last model call",
    );
    compacted.push(
        r#"{"type":"assistant","message":{"model":"claude","usage":{"input_tokens":8}}}"#
            .to_string(),
    );
    assert_eq!(read_with(&compacted)["context_tokens"], 8);

    // A transcript that is there but cannot be read: resumable, size unknown.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::write(&transcript, original.join("\n") + "\n").unwrap();
        std::fs::set_permissions(&transcript, std::fs::Permissions::from_mode(0o000)).unwrap();
        // A superuser reads it regardless; there is nothing to show then.
        if std::fs::read(&transcript).is_err() {
            unknown_size(&read(), "could not be read");
        }
        std::fs::set_permissions(&transcript, std::fs::Permissions::from_mode(0o644)).unwrap();
    }

    // The store is a file anything may rewrite. A record whose token would
    // step out of the transcript directory is not followed, even to a
    // readable transcript waiting where it points.
    std::fs::write(
        w.path("home").join("escaped.jsonl"),
        original.join("\n") + "\n",
    )
    .unwrap();
    let record = find(&w.path("store"), "watch.json");
    let mut tampered: Value = serde_json::from_slice(&std::fs::read(&record).unwrap()).unwrap();
    tampered["token"] = Value::from("../../escaped");
    std::fs::write(&record, tampered.to_string()).unwrap();
    let answer = read();
    assert_eq!(answer["status"], "not-resumable", "{answer}");
    assert_eq!(answer["token"], "../../escaped");
    let reason = answer["reason"].as_str().unwrap();
    assert!(reason.contains("no single file name"), "{reason}");
}

#[test]
fn session_context_finds_claude_code_where_its_identity_keeps_it() {
    let w = World::new("claude-identity");
    let b = bin("claude-code");
    let (home_var, state_var) = if cfg!(windows) {
        ("USERPROFILE", "LOCALAPPDATA")
    } else {
        ("HOME", "XDG_STATE_HOME")
    };
    let turn = |dir: Option<&Path>, args: &[&str], envs: &[(&str, &str)]| {
        let mut argv = vec!["run", "--mode", "bypass", "--prompt", "alpha", "--bin", &b];
        argv.extend_from_slice(args);
        if !args.contains(&"--harness") {
            argv.extend(["--harness", "claude-code"]);
        }
        let out = oh_in(dir, &argv, envs, &[]);
        assert!(out.status.success(), "{out:?}");
        json(&out)["session"]["token"].as_str().unwrap().to_string()
    };
    let ask = |dir: Option<&Path>, args: &[&str], envs: &[(&str, &str)]| {
        let mut argv = vec!["session", "context"];
        argv.extend_from_slice(args);
        oh_in(dir, &argv, envs, &[])
    };
    let answer = |out: Output| {
        assert_eq!(out.status.code(), Some(0), "{out:?}");
        json(&out)
    };
    let refused = |out: Output, says: &str| {
        assert_eq!(out.status.code(), Some(2), "{out:?}");
        assert!(out.stdout.is_empty(), "{out:?}");
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(stderr.contains(says), "expected `{says}`: {stderr}");
    };

    // No `--cwd`, no `--session-dir`, no `CLAUDE_CONFIG_DIR`: the caller's
    // own directory, the platform's state directory and `~/.claude`.
    let (home, state) = (w.s("home"), w.s("state"));
    let env = [
        (home_var, home.as_str()),
        (state_var, state.as_str()),
        ("MOCK_CLAUDE_SESSIONS", "1"),
    ];
    let a = w.path("a");
    let token = turn(Some(&a), &["--session", "watch"], &env);
    find(&w.path("home").join(".claude"), &format!("{token}.jsonl"));
    find(&w.path("state"), "watch.json");
    let got = answer(ask(Some(&a), &["--session", "watch"], &env));
    assert_eq!(got["status"], "resumable", "{got}");
    assert_eq!(got["token"], token.as_str());
    assert_eq!(got["context_tokens"], 3 + 1_000 + 101, "{got}");
    // Asked from another directory, the session is that directory's: none.
    let got = answer(ask(Some(&w.path("b")), &["--session", "watch"], &env));
    assert_eq!(got["status"], "not-resumable", "{got}");
    // With no state directory either, there is no store to read: refused.
    let out = oh_in(
        Some(&a),
        &["session", "context", "--session", "watch"],
        &[],
        &[home_var, state_var],
    );
    refused(out, "cannot resolve a session store directory");

    let store = w.s("store");
    let config = |name: &str, toml: &str| {
        let path = w.path(name);
        write_config(&path, toml);
        path.display().to_string()
    };

    // A relative `CLAUDE_CONFIG_DIR` is the project's, for the harness and
    // the answer alike.
    let relative = config(
        "relative.toml",
        "[env]\nCLAUDE_CONFIG_DIR = \"rel-claude\"\nMOCK_CLAUDE_SESSIONS = \"1\"\n",
    );
    let bdir = w.s("b");
    let at_b = [
        "--session",
        "rel",
        "--session-dir",
        &store,
        "--cwd",
        &bdir,
        "--config",
        &relative,
    ];
    let token = turn(None, &at_b, &[]);
    find(&w.path("b").join("rel-claude"), &format!("{token}.jsonl"));
    let got = answer(ask(None, &at_b, &[]));
    assert_eq!(got["status"], "resumable", "{got}");
    assert_eq!(got["token"], token.as_str());

    // A variant's `env_file` names its identity's directory.
    let env_file = w.path("work.env");
    std::fs::write(
        &env_file,
        format!(
            "CLAUDE_CONFIG_DIR={}\nMOCK_CLAUDE_SESSIONS=1\n",
            w.s("work")
        ),
    )
    .unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&env_file, std::fs::Permissions::from_mode(0o600)).unwrap();
    }
    let work = config(
        "work.toml",
        &format!(
            "[harness.claude-code.variant.work]\nenv_file = {:?}\n",
            env_file.display().to_string()
        ),
    );
    let adir = w.s("a");
    let as_work = |cfg: &str| -> Vec<String> {
        [
            "--session",
            "work",
            "--session-dir",
            &store,
            "--cwd",
            &adir,
            "--config",
            cfg,
        ]
        .iter()
        .map(|s| s.to_string())
        .collect()
    };
    let work_args = as_work(&work);
    let work_args: Vec<&str> = work_args.iter().map(String::as_str).collect();
    let mut run_args = work_args.clone();
    run_args.extend(["--harness", "claude-code:work"]);
    let token = turn(None, &run_args, &[]);
    find(&w.path("work"), &format!("{token}.jsonl"));
    let got = answer(ask(None, &work_args, &[]));
    assert_eq!(got["status"], "resumable", "{got}");
    assert_eq!(got["harness"], "claude-code:work");
    assert_eq!(got["token"], token.as_str());
    // An `env_from` whose source is unset is a configuration fault, as for a
    // run: refused, not answered.
    let missing = config(
        "missing.toml",
        "[harness.claude-code.variant.work.env_from]\n\
         CLAUDE_CONFIG_DIR = \"OH_SESSION_CONTEXT_UNSET_SOURCE\"\n",
    );
    let missing_args = as_work(&missing);
    let missing_args: Vec<&str> = missing_args.iter().map(String::as_str).collect();
    refused(
        oh_in(
            None,
            &[&["session", "context"][..], &missing_args].concat(),
            &[],
            &["OH_SESSION_CONTEXT_UNSET_SOURCE"],
        ),
        "variant environment indirection",
    );
    // So is an `env_file` that is gone.
    std::fs::remove_file(&env_file).unwrap();
    refused(
        ask(None, &work_args, &[]),
        "could not read variant environment file",
    );

    // A variant's `unset_env` keeps an ambient `CLAUDE_CONFIG_DIR` from
    // locating its conversation: the harness falls back to `~/.claude`, and
    // so does the answer.
    let bare = config(
        "bare.toml",
        "[harness.claude-code.variant.bare]\nunset_env = [\"CLAUDE_CONFIG_DIR\"]\n",
    );
    let (ambient, home2) = (w.s("ambient"), w.s("home2"));
    let env = [
        ("CLAUDE_CONFIG_DIR", ambient.as_str()),
        (home_var, home2.as_str()),
        ("MOCK_CLAUDE_SESSIONS", "1"),
    ];
    let bare_args = [
        "--session",
        "bare",
        "--session-dir",
        &store,
        "--cwd",
        &adir,
        "--config",
        &bare,
    ];
    let token = turn(
        None,
        &[&bare_args[..], &["--harness", "claude-code:bare"]].concat(),
        &env,
    );
    find(&w.path("home2").join(".claude"), &format!("{token}.jsonl"));
    assert!(
        !w.path("ambient").exists(),
        "the ambient directory is unused"
    );
    let got = answer(ask(None, &bare_args, &env));
    assert_eq!(got["status"], "resumable", "{got}");
    assert_eq!(got["token"], token.as_str());

    #[cfg(unix)]
    {
        // A project named through a symlink: a transcript filed under the
        // spelling the project was named by, not the resolved one, is found.
        std::fs::create_dir_all(w.path("c")).unwrap();
        let link = w.path("link");
        std::os::unix::fs::symlink(w.path("c"), &link).unwrap();
        let (l, home3) = (link.display().to_string(), w.s("home3"));
        let env = [
            ("CLAUDE_CONFIG_DIR", home3.as_str()),
            ("MOCK_CLAUDE_SESSIONS", "1"),
        ];
        let at_link = ["--session", "linked", "--session-dir", &store, "--cwd", &l];
        let token = turn(None, &at_link, &env);
        let transcript = find(&w.path("home3"), &format!("{token}.jsonl"));
        let named = w
            .path("home3")
            .join("projects")
            .join(claude_dir_name(&link));
        assert_ne!(transcript.parent().unwrap(), named.as_path());
        std::fs::rename(transcript.parent().unwrap(), &named).unwrap();
        let got = answer(ask(None, &at_link, &env));
        assert_eq!(got["status"], "resumable", "{got}");
        assert_eq!(got["context_tokens"], 3 + 1_000 + 101, "{got}");
        // Gone, the answer names every place it looked — the spelling the
        // project was named by among them, where the transcript last was.
        let named_transcript = named.join(format!("{token}.jsonl"));
        std::fs::remove_file(&named_transcript).unwrap();
        let got = answer(ask(None, &at_link, &env));
        assert_eq!(got["status"], "not-resumable", "{got}");
        let reason = got["reason"].as_str().unwrap();
        assert!(
            reason.contains(&named_transcript.display().to_string()),
            "names {}: {reason}",
            named_transcript.display()
        );

        // A `--session-dir` that is not UTF-8 addresses no store: refused.
        use std::os::unix::ffi::OsStrExt;
        let out = Command::new(workspace_bin("oneharness"))
            .args(["session", "context", "--session", "watch", "--session-dir"])
            .arg(std::ffi::OsStr::from_bytes(b"/nowhere/\xff-store"))
            .env("ONEHARNESS_NO_CONFIG", "1")
            .output()
            .expect("run oneharness");
        refused(out, "is not valid UTF-8");
    }
}
// llmlint: ignore-end[e2e_not_mocked]
