//! End-to-end journeys for `run --require-skill`: each named repository skill
//! is found from `--cwd`, delivered into the harness's context in order, and
//! recorded in the result's `skills`; a skill that cannot be found refuses
//! the run before anything spawns; and a resumed session never receives a
//! second copy of a skill it already holds.
//!
//! Each drives the real `oneharness` binary with the repository's mock harness
//! standing in for the harness process, and asserts what that process received
//! (its argv, the files it names, and its stdin, recorded by the mock) and what
//! the report says. Why the harness process is the mock, stated once for every
//! journey's `e2e_not_mocked` suppression below: the deterministic gate cannot
//! run the paid, authenticated CLIs, so only that process is replaced, at the
//! existing `--bin` seam. The session doubles (`MOCK_CLAUDE_SESSIONS`,
//! `MOCK_CODEX_SESSIONS`) replay the captures `domain::lean`'s translation
//! table cites; the `required_skills` rows themselves were confirmed by live
//! runs against Claude Code and Codex.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use oneharness_core::io::scratch::ScratchDir;
use serde_json::Value;
use sha2::{Digest, Sha256};

#[path = "../../../tests/profile-scratch/profile_scratch.rs"]
mod profile_scratch;
use profile_scratch::ProfileScratch;

/// `alpha`'s one instruction line: it holds no character a JSON session
/// record escapes, so a copy of it in a harness's store reads verbatim.
const ALPHA_MARKER: &str = "ALPHA-INSTRUCTION: end every answer with the word PINEAPPLE.";
const ALPHA_BODY: &str = "---\nname: alpha\ndescription: first skill\n---\n\
                          ALPHA-INSTRUCTION: end every answer with the word PINEAPPLE.\n";
const BETA_BODY: &str = "---\nname: beta\ndescription: second skill\n---\n\
                         BETA-INSTRUCTION: run `scripts/check.sh` before answering.\n";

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

// llmlint: ignore-block[e2e_not_mocked] These journeys drive the real built `oneharness` against the repository's mock harness standing in for each harness's process, because the paid, authenticated CLIs cannot run in the deterministic gate; only that subprocess is replaced, at the existing `--bin` seam (module doc).
fn bin(id: &str) -> String {
    format!(
        "{id}={}",
        workspace_bin("oneharness-mock-harness").display()
    )
}
// llmlint: ignore-end[e2e_not_mocked]

/// A scratch repository: `.git` at its root, `alpha` under `.agents/skills`,
/// `beta` under `.claude/skills`, and the run's working directory two levels
/// below the root, so every lookup climbs.
struct Repo {
    dir: ScratchDir,
}

impl Repo {
    fn new(tag: &str) -> Self {
        let dir = ScratchDir::new(&format!("required-skills-{tag}")).unwrap();
        let root = dir.join("repo");
        std::fs::create_dir_all(root.join(".git")).unwrap();
        std::fs::create_dir_all(root.join("pkg/inner")).unwrap();
        for (skills, name, body) in [
            (".agents/skills", "alpha", ALPHA_BODY),
            (".claude/skills", "beta", BETA_BODY),
        ] {
            let skill = root.join(skills).join(name);
            std::fs::create_dir_all(&skill).unwrap();
            std::fs::write(skill.join("SKILL.md"), body).unwrap();
        }
        for sub in ["store", "state", "home"] {
            std::fs::create_dir_all(dir.join(sub)).unwrap();
        }
        Self { dir }
    }

    fn root(&self) -> PathBuf {
        self.dir.join("repo")
    }

    fn cwd(&self) -> String {
        self.root().join("pkg/inner").display().to_string()
    }

    fn path(&self, sub: &str) -> String {
        self.dir.join(sub).display().to_string()
    }

    fn skill_dir(&self, name: &str) -> PathBuf {
        let root = if name == "alpha" {
            ".agents/skills"
        } else {
            ".claude/skills"
        };
        self.root().join(root).join(name)
    }

    /// One `oneharness` invocation, hermetic: no config, no ambient
    /// `ONEHARNESS_*`, the platform state directory (where an unnamed run's
    /// skill ledger lives) inside the scratch tree, and the report as JSON.
    fn oh(&self, args: &[&str]) -> Output {
        let profiles = ProfileScratch::new();
        let mut cmd = Command::new(workspace_bin("oneharness"));
        for (var, _) in std::env::vars().filter(|(var, _)| var.starts_with("ONEHARNESS_")) {
            cmd.env_remove(var);
        }
        cmd.env("ONEHARNESS_NO_CONFIG", "1")
            .env("XDG_STATE_HOME", self.path("state"))
            .env("LOCALAPPDATA", self.path("state"));
        cmd.args(args)
            .args(["--env", profiles.as_str(), "--format", "json"]);
        cmd.output().expect("run oneharness")
    }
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

/// Every invocation the mock recorded under MOCK_INVOCATION_LOG, in order.
fn invocations(path: &Path) -> Vec<Value> {
    std::fs::read_to_string(path)
        .unwrap_or_default()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

fn argv(invocation: &Value) -> Vec<String> {
    invocation["argv"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| a.as_str().unwrap().to_string())
        .collect()
}

/// The text one harness invocation was handed as context: Claude Code's
/// appended system file, else its stdin.
fn delivered(id: &str, invocation: &Value) -> String {
    if id == "claude-code" {
        let args = argv(invocation);
        let file = args
            .windows(2)
            .find(|w| w[0] == "--append-system-prompt-file")
            .map(|w| w[1].clone())
            .unwrap_or_else(|| panic!("no appended system file: {args:?}"));
        invocation["files"][&file]
            .as_str()
            .unwrap_or_else(|| panic!("system file unreadable while it ran: {invocation}"))
            .to_string()
    } else {
        invocation["stdin"].as_str().unwrap().to_string()
    }
}

fn sha256(text: &str) -> String {
    Sha256::digest(text.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// The channel each harness's skills go through: Claude Code's system file,
/// codex's user turn.
fn channel(id: &str) -> &'static str {
    if id == "claude-code" {
        "system"
    } else {
        "prompt"
    }
}

// llmlint: ignore-block[e2e_not_mocked] The real `oneharness` binary resolves, delivers and records the skills; only the harness process is the mock harness (module doc).
/// Two skills, one under each skills root at the repository root, reach
/// Claude Code and Codex from a subdirectory: each skill's name, directory
/// and body in the order the run named them, and one record per skill in
/// the report.
#[test]
fn two_required_skills_reach_each_harness_in_order_and_are_recorded() {
    let repo = Repo::new("two");
    for id in ["claude-code", "codex"] {
        let log = repo.dir.join(format!("{id}.jsonl"));
        let log_env = format!("MOCK_INVOCATION_LOG={}", log.display());
        let (b, cwd) = (bin(id), repo.cwd());
        let out = repo.oh(&[
            "run",
            "--harness",
            id,
            "--prompt",
            "status?",
            "--require-skill",
            "alpha",
            "--require-skill",
            "beta",
            "--cwd",
            &cwd,
            "--bin",
            &b,
            "--mode",
            "bypass",
            "--env",
            &log_env,
        ]);
        assert!(out.status.success(), "{id}: {out:?}");
        let calls = invocations(&log);
        assert_eq!(calls.len(), 1, "{id}");
        let text = delivered(id, &calls[0]);
        let at = |needle: &str| {
            text.find(needle)
                .unwrap_or_else(|| panic!("{id}: {needle:?} was not delivered: {text}"))
        };
        let (alpha_dir, beta_dir) = (
            repo.skill_dir("alpha").display().to_string(),
            repo.skill_dir("beta").display().to_string(),
        );
        assert!(at("`alpha`") < at("`beta`"), "{id}: {text}");
        assert!(at(&alpha_dir) < at(&beta_dir), "{id}: {text}");
        assert!(
            at(ALPHA_BODY.trim_end()) < at(BETA_BODY.trim_end()),
            "{id}: {text}"
        );
        let report = json(&out);
        let skills = report["results"][0]["skills"].as_array().unwrap();
        let records: Vec<(&str, String, String, &str)> = skills
            .iter()
            .map(|s| {
                (
                    s["name"].as_str().unwrap(),
                    s["skill_md"].as_str().unwrap().to_string(),
                    s["sha256"].as_str().unwrap().to_string(),
                    s["delivery"].as_str().unwrap(),
                )
            })
            .collect();
        let expected: Vec<(&str, String, String, &str)> =
            [("alpha", ALPHA_BODY), ("beta", BETA_BODY)]
                .into_iter()
                .map(|(name, body)| {
                    let skill_md = repo.skill_dir(name).join("SKILL.md");
                    assert!(skill_md.is_absolute());
                    (
                        name,
                        skill_md.display().to_string(),
                        sha256(body),
                        channel(id),
                    )
                })
                .collect();
        assert_eq!(records, expected, "{id}: {report}");
    }
}

/// A skill no searched directory holds, and a name the Agent Skills rule
/// refuses, each stop the run before the harness is spawned: exit 2, nothing
/// in the mock's invocation log, and an error naming the skill (and, for a
/// miss, every path searched, from `--cwd` up to the repository root).
#[test]
fn a_missing_or_invalid_skill_refuses_the_run_before_anything_spawns() {
    let repo = Repo::new("refuse");
    let log = repo.dir.join("never.jsonl");
    let log_env = format!("MOCK_INVOCATION_LOG={}", log.display());
    let (b, cwd) = (bin("codex"), repo.cwd());
    let run = |skill: &str| {
        repo.oh(&[
            "run",
            "--harness",
            "codex",
            "--prompt",
            "status?",
            "--require-skill",
            "alpha",
            "--require-skill",
            skill,
            "--cwd",
            &cwd,
            "--bin",
            &b,
            "--env",
            &log_env,
        ])
    };

    let out = run("gamma");
    assert_eq!(out.status.code(), Some(2), "{out:?}");
    assert!(
        !log.exists(),
        "the harness was spawned: {:?}",
        invocations(&log)
    );
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("skill `gamma` was not found"), "{stderr}");
    let root = repo.root();
    for dir in [root.join("pkg/inner"), root.join("pkg"), root.clone()] {
        for skills in [".agents/skills", ".claude/skills"] {
            let path = dir.join(skills).join("gamma").join("SKILL.md");
            assert!(
                stderr.contains(&path.display().to_string()),
                "{} not named: {stderr}",
                path.display()
            );
        }
    }
    let above = root.parent().unwrap().join(".agents/skills/gamma/SKILL.md");
    assert!(
        !stderr.contains(&above.display().to_string()),
        "searched above the repository root: {stderr}"
    );

    let out = run("Not_A_Skill");
    assert_eq!(out.status.code(), Some(2), "{out:?}");
    assert!(
        !log.exists(),
        "the harness was spawned: {:?}",
        invocations(&log)
    );
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("skill name `Not_A_Skill` is invalid"),
        "{stderr}"
    );
}

/// Every file under `dir`, with its text: the harness's own session store.
fn stored_text(dir: &Path) -> String {
    let mut out = String::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(dir) = stack.pop() {
        for entry in std::fs::read_dir(dir).unwrap().flatten() {
            let path = entry.path();
            if path.is_dir() {
                stack.push(path);
            } else {
                out.push_str(&String::from_utf8_lossy(&std::fs::read(path).unwrap()));
            }
        }
    }
    out
}

/// A session resumed by a turn naming a skill for the first time is handed
/// it through that harness's channel; a further resume naming it again adds
/// no second copy to the session, and reads `session`. Claude Code's system
/// file is read per invocation, so it is passed again there (and the session
/// keeps none); codex's user turn is kept in its thread, so it is not.
#[test]
fn a_resumed_session_holds_each_required_skill_exactly_once_on_both_channels() {
    for id in ["claude-code", "codex"] {
        let repo = Repo::new(&format!("resume-{id}"));
        let log = repo.dir.join("turns.jsonl");
        let log_env = format!("MOCK_INVOCATION_LOG={}", log.display());
        let home = repo.path("home");
        let (home_env, sessions_env) = if id == "claude-code" {
            (
                format!("CLAUDE_CONFIG_DIR={home}"),
                "MOCK_CLAUDE_SESSIONS=1",
            )
        } else {
            (format!("CODEX_HOME={home}"), "MOCK_CODEX_SESSIONS=1")
        };
        let (b, cwd, store) = (bin(id), repo.cwd(), repo.path("store"));
        let turn = |skills: &[&str]| {
            let mut args = vec![
                "run",
                "--harness",
                id,
                "--session",
                "work",
                "--session-dir",
                &store,
                "--prompt",
                "next step?",
                "--cwd",
                &cwd,
                "--bin",
                &b,
                "--mode",
                "bypass",
                "--env",
                &log_env,
                "--env",
                &home_env,
                "--env",
                sessions_env,
            ];
            for skill in skills {
                args.extend(["--require-skill", skill]);
            }
            let out = repo.oh(&args);
            assert!(out.status.success(), "{id}: {out:?}");
            json(&out)
        };
        let body = ALPHA_BODY.trim_end();

        let first = turn(&[]);
        assert_eq!(first["session"]["phase"], "create", "{id}: {first}");
        assert!(first["results"][0].get("skills").is_none(), "{id}: {first}");

        let second = turn(&["alpha"]);
        assert_eq!(second["session"]["phase"], "continue", "{id}: {second}");
        let calls = invocations(&log);
        assert!(argv(&calls[1])
            .iter()
            .any(|a| a == "resume" || a == "--resume"));
        assert!(
            delivered(id, &calls[1]).contains(body),
            "{id}: the first turn requiring it is handed it: {}",
            calls[1]
        );
        assert_eq!(
            second["results"][0]["skills"][0]["delivery"],
            channel(id),
            "{id}: {second}"
        );
        let held = stored_text(&repo.dir.join("home"))
            .matches(ALPHA_MARKER)
            .count();
        assert!(held <= 1, "{id}: {held} copies in the session");

        let third = turn(&["alpha"]);
        let calls = invocations(&log);
        assert_eq!(calls.len(), 3, "{id}");
        assert_eq!(
            third["results"][0]["skills"][0]["delivery"], "session",
            "{id}: {third}"
        );
        assert_eq!(
            third["results"][0]["skills"][0]["sha256"],
            sha256(ALPHA_BODY),
            "{id}"
        );
        let stored = stored_text(&repo.dir.join("home"));
        assert_eq!(
            stored.matches(ALPHA_MARKER).count(),
            held,
            "{id}: the further resume added a copy to the session"
        );
        if id == "codex" {
            assert_eq!(held, 1, "codex's thread keeps the turn that carried it");
            assert!(
                !calls[2]["stdin"].as_str().unwrap().contains(body),
                "codex was handed a second copy: {}",
                calls[2]
            );
        } else {
            // Claude Code reads its appended system file on every invocation
            // and keeps none of it, so the resume passes the skill again.
            assert_eq!(held, 0, "claude keeps no system text in its session");
            assert!(delivered(id, &calls[2]).contains(body), "{}", calls[2]);
        }
    }
}

fn png(dir: &Path) -> PathBuf {
    let path = dir.join("pixel.png");
    // A 1x1 PNG.
    let bytes: &[u8] = &[
        0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0, 0, 0, 13, 0x49, 0x48, 0x44, 0x52, 0, 0,
        0, 1, 0, 0, 0, 1, 8, 2, 0, 0, 0, 0x90, 0x77, 0x53, 0xde, 0, 0, 0, 12, 0x49, 0x44, 0x41,
        0x54, 0x08, 0xd7, 0x63, 0xf8, 0xcf, 0xc0, 0x00, 0x00, 0x03, 0x01, 0x01, 0x00, 0x18, 0xdd,
        0x8d, 0xb0, 0, 0, 0, 0, 0x49, 0x45, 0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
    ];
    std::fs::write(&path, bytes).unwrap();
    path
}

/// A candidate refused for an input it cannot take is skipped as
/// `unsupported-input` and never handed the skills; the chain's next
/// candidate runs with them delivered. Every registered harness carries
/// required skills, so the refusal here is the images one, through the same
/// machinery a `request:required_skills` refusal takes (whose own refusal is
/// held in `io::run`'s unit tests against a spec that cannot carry them).
#[test]
fn a_fallback_chain_moves_past_an_unsupported_candidate_with_the_skills_delivered() {
    let repo = Repo::new("chain");
    let log = repo.dir.join("chain.jsonl");
    let log_env = format!("MOCK_INVOCATION_LOG={}", log.display());
    let image = png(&repo.dir).display().to_string();
    let (goose, claude, cwd) = (bin("goose"), bin("claude-code"), repo.cwd());
    let out = repo.oh(&[
        "run",
        "--harness",
        "goose",
        "--harness",
        "claude-code",
        "--prompt",
        "what is this?",
        "--image",
        &image,
        "--require-skill",
        "alpha",
        "--cwd",
        &cwd,
        "--bin",
        &goose,
        "--bin",
        &claude,
        "--mode",
        "bypass",
        "--env",
        &log_env,
    ]);
    assert!(out.status.success(), "{out:?}");
    let report = json(&out);
    let fallback = &report["fallback"];
    assert_eq!(fallback["ran"], "claude-code", "{report}");
    assert_eq!(fallback["fell_through"][0]["harness"], "goose", "{report}");
    assert_eq!(
        fallback["fell_through"][0]["reason"], "unsupported-input",
        "{report}"
    );
    let skipped = &report["results"][0];
    assert_eq!(skipped["status"], "skipped", "{report}");
    assert_eq!(skipped["failure_kind"], "unsupported_input", "{report}");
    assert!(skipped.get("skills").is_none(), "{report}");
    let ran = &report["results"][1];
    assert_eq!(ran["harness"], "claude-code", "{report}");
    assert_eq!(ran["skills"][0]["name"], "alpha", "{report}");
    assert_eq!(ran["skills"][0]["delivery"], "system", "{report}");
    let calls = invocations(&log);
    assert_eq!(calls.len(), 1, "only claude-code was spawned: {calls:?}");
    assert!(delivered("claude-code", &calls[0]).contains(ALPHA_BODY.trim_end()));
}
// llmlint: ignore-end[e2e_not_mocked]
