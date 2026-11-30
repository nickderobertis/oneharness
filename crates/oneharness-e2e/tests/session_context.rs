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

/// Every file under `roots`, with its bytes.
fn files(roots: &[PathBuf]) -> Vec<(PathBuf, Vec<u8>)> {
    let mut out = Vec::new();
    let mut stack = roots.to_vec();
    while let Some(dir) = stack.pop() {
        for entry in std::fs::read_dir(dir).unwrap().flatten() {
            let path = entry.path();
            if path.is_dir() {
                stack.push(path);
            } else {
                out.push((path.clone(), std::fs::read(path).unwrap()));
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

    /// `session context --session watch` asked about project `project`.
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
        let out = oh(&args, envs);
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
    std::fs::write(
        &config,
        format!(
            "[env]\nCLAUDE_CONFIG_DIR = {:?}\nMOCK_CLAUDE_SESSIONS = \"1\"\n",
            w.s("home")
        ),
    )
    .unwrap();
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
        let out = oh(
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
        );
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

    // A record bound to a harness whose conversations oneharness does not read.
    let record = find(&w.path("store"), "watch.json");
    let mut other: Value = serde_json::from_slice(&std::fs::read(&record).unwrap()).unwrap();
    other["harness"] = Value::from("opencode");
    other["name"] = Value::from("elsewhere");
    std::fs::write(record.with_file_name("elsewhere.json"), other.to_string()).unwrap();
    let out = oh(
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
    );
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    let answer = json(&out);
    assert_eq!(answer["status"], "not-resumable", "{answer}");
    assert_eq!(answer["harness"], "opencode");
    let reason = answer["reason"].as_str().unwrap();
    assert!(reason.contains("`opencode`"), "{reason}");

    // A refused invocation is not an answer.
    let out = oh(
        &[
            "session",
            "context",
            "--session",
            "",
            "--session-dir",
            &store,
        ],
        &env,
    );
    assert_eq!(out.status.code(), Some(2), "{out:?}");
    assert!(out.stdout.is_empty(), "{out:?}");
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("--session"),
        "{out:?}"
    );
}
// llmlint: ignore-end[e2e_not_mocked]
