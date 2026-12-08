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

/// `rel`'s `/`-separated components joined under `base` one at a time, so the
/// path is spelled with the platform's separator, as oneharness reports it.
fn under(base: &Path, rel: &str) -> PathBuf {
    rel.split('/')
        .fold(base.to_path_buf(), |path, part| path.join(part))
}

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
        under(&self.root(), "pkg/inner").display().to_string()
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
        under(&self.root(), root).join(name)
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

    /// A verb that takes no `--env` (`list`, `history`), as hermetic as
    /// [`Repo::oh`].
    fn oh_bare(&self, args: &[&str]) -> Output {
        let mut cmd = Command::new(workspace_bin("oneharness"));
        for (var, _) in std::env::vars().filter(|(var, _)| var.starts_with("ONEHARNESS_")) {
            cmd.env_remove(var);
        }
        cmd.env("ONEHARNESS_NO_CONFIG", "1")
            .env("XDG_STATE_HOME", self.path("state"))
            .env("LOCALAPPDATA", self.path("state"));
        cmd.args(args).output().expect("run oneharness")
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
    for dir in [under(&root, "pkg/inner"), root.join("pkg"), root.clone()] {
        for skills in [".agents/skills", ".claude/skills"] {
            let path = under(&dir, skills).join("gamma").join("SKILL.md");
            assert!(
                stderr.contains(&path.display().to_string()),
                "{} not named: {stderr}",
                path.display()
            );
        }
    }
    let above = under(root.parent().unwrap(), ".agents/skills/gamma/SKILL.md");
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

/// Everything one invocation was handed: its argv, its stdin and the text of
/// every file it named while it ran.
fn everything(invocation: &Value) -> String {
    let mut text = argv(invocation).join("\n");
    text.push('\n');
    text.push_str(invocation["stdin"].as_str().unwrap_or_default());
    if let Some(files) = invocation["files"].as_object() {
        for body in files.values() {
            text.push('\n');
            text.push_str(body.as_str().unwrap_or_default());
        }
    }
    text
}

/// A result's skill records as (name, delivery) pairs, in order.
fn records(result: &Value) -> Vec<(String, String)> {
    result["skills"]
        .as_array()
        .map(|skills| {
            skills
                .iter()
                .map(|s| {
                    (
                        s["name"].as_str().unwrap().to_string(),
                        s["delivery"].as_str().unwrap().to_string(),
                    )
                })
                .collect()
        })
        .unwrap_or_default()
}

fn pairs(expected: &[(&str, &str)]) -> Vec<(String, String)> {
    expected
        .iter()
        .map(|(name, delivery)| ((*name).to_string(), (*delivery).to_string()))
        .collect()
}

/// One single-turn run of `id` from the repository's subdirectory, its
/// invocations logged to `log`, with `extra` arguments after the rest.
fn single(repo: &Repo, id: &str, log: &Path, extra: &[&str]) -> Output {
    let log_env = format!("MOCK_INVOCATION_LOG={}", log.display());
    let (b, cwd) = (bin(id), repo.cwd());
    let mut args = vec![
        "run",
        "--harness",
        id,
        "--prompt",
        "status?",
        "--cwd",
        &cwd,
        "--bin",
        &b,
        "--mode",
        "bypass",
        "--env",
        &log_env,
    ];
    args.extend_from_slice(extra);
    repo.oh(&args)
}

/// One turn of the named session `work` on `id`, whose session double keeps
/// its store under the scratch `home`; every turn's invocation is appended to
/// `turns.jsonl`.
fn session_turn(repo: &Repo, id: &str, extra: &[&str]) -> Output {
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
    args.extend_from_slice(extra);
    repo.oh(&args)
}

fn files_under(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(dir) = stack.pop() {
        for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let path = entry.path();
            if path.is_dir() {
                stack.push(path);
            } else {
                out.push(path);
            }
        }
    }
    out
}

/// Every registered harness (as `list` reports it) declares it carries
/// required skills, and a run on each hands the skill's body to the harness
/// process and records the channel it went through: `system` exactly where
/// the harness takes a system file, `prompt` everywhere else.
#[test]
fn every_registered_harness_is_handed_a_required_skill_through_its_channel() {
    let repo = Repo::new("every");
    let list = repo.oh_bare(&["list", "--format", "json"]);
    assert!(list.status.success(), "{list:?}");
    let list = json(&list);
    let harnesses = list["harnesses"].as_array().unwrap();
    assert!(harnesses.len() >= 8, "{list}");
    let body = ALPHA_BODY.trim_end();
    for harness in harnesses {
        let id = harness["id"].as_str().unwrap();
        assert_eq!(harness["supports_required_skills"], true, "{id}: {harness}");
        let channel = if harness["supports_system_file"] == true {
            "system"
        } else {
            "prompt"
        };
        let log = repo.dir.join(format!("every-{id}.jsonl"));
        let out = single(&repo, id, &log, &["--require-skill", "alpha"]);
        let report = json(&out);
        assert_eq!(
            records(&report["results"][0]),
            pairs(&[("alpha", channel)]),
            "{id}: {report}"
        );
        let calls = invocations(&log);
        assert!(
            calls.iter().any(|call| everything(call).contains(body)),
            "{id}: the skill's body never reached the harness: {calls:?}"
        );
    }
}

/// A skill named twice is found, delivered and recorded once, at its first
/// place in the list.
#[test]
fn a_skill_named_twice_is_delivered_and_recorded_once() {
    let repo = Repo::new("dedupe");
    let log = repo.dir.join("dedupe.jsonl");
    let out = single(
        &repo,
        "codex",
        &log,
        &[
            "--require-skill",
            "alpha",
            "--require-skill",
            "beta",
            "--require-skill",
            "alpha",
        ],
    );
    assert!(out.status.success(), "{out:?}");
    let report = json(&out);
    assert_eq!(
        records(&report["results"][0]),
        pairs(&[("alpha", "prompt"), ("beta", "prompt")]),
        "{report}"
    );
    let calls = invocations(&log);
    assert_eq!(
        delivered("codex", &calls[0]).matches(ALPHA_MARKER).count(),
        1,
        "{}",
        calls[0]
    );
}

/// Supplied system text and required skills share the system channel: the
/// run's own text first, then each skill, in the appended file or (with
/// `--replace-system`) the replacing one. Codex has no system file but does
/// have a replacing knob, so a replacing run delivers there through `system`;
/// that channel is passed again on every invocation, so a resume of the same
/// session re-supplies the skill and records `session`.
#[test]
fn required_skills_follow_supplied_system_text_in_the_system_channel() {
    const SYSTEM: &str = "SYSTEM-TEXT-FIRST";
    let body = ALPHA_BODY.trim_end();
    let repo = Repo::new("system");
    for (flag, replace) in [
        ("--append-system-prompt-file", false),
        ("--system-prompt-file", true),
    ] {
        let log = repo.dir.join(format!("system-{replace}.jsonl"));
        let mut extra = vec!["--system", SYSTEM, "--require-skill", "alpha"];
        if replace {
            extra.push("--replace-system");
        }
        let out = single(&repo, "claude-code", &log, &extra);
        assert!(out.status.success(), "{flag}: {out:?}");
        let report = json(&out);
        assert_eq!(
            records(&report["results"][0]),
            pairs(&[("alpha", "system")]),
            "{flag}: {report}"
        );
        let calls = invocations(&log);
        let args = argv(&calls[0]);
        let file = args
            .windows(2)
            .find(|w| w[0] == flag)
            .map(|w| w[1].clone())
            .unwrap_or_else(|| panic!("{flag} absent: {args:?}"));
        let text = calls[0]["files"][&file].as_str().unwrap();
        let (system, skill) = (text.find(SYSTEM), text.find(body));
        assert!(
            matches!((system, skill), (Some(s), Some(k)) if s < k),
            "{flag}: the system text must come first, then the skill: {text}"
        );
    }

    // Qwen replaces its base prompt with the file `QWEN_SYSTEM_MD` names:
    // the skill rides that file, after the supplied text, not the user turn.
    let log = repo.dir.join("system-qwen.jsonl");
    let out = single(
        &repo,
        "qwen",
        &log,
        &[
            "--system",
            SYSTEM,
            "--replace-system",
            "--require-skill",
            "alpha",
            "--env",
            "MOCK_RECORD_ENV=QWEN_SYSTEM_MD",
        ],
    );
    assert!(out.status.success(), "qwen: {out:?}");
    let report = json(&out);
    assert_eq!(
        records(&report["results"][0]),
        pairs(&[("alpha", "system")]),
        "qwen: {report}"
    );
    let calls = invocations(&log);
    let text = calls[0]["files"]
        .as_object()
        .unwrap()
        .values()
        .filter_map(Value::as_str)
        .find(|t| t.contains(body))
        .unwrap_or_else(|| panic!("qwen: no file named carries the skill: {}", calls[0]));
    assert!(
        text.find(SYSTEM)
            .is_some_and(|s| s < text.find(body).unwrap()),
        "qwen: the system text must come first, then the skill: {text}"
    );
    assert!(
        !calls[0]["stdin"].as_str().unwrap_or("").contains(body)
            && !argv(&calls[0]).iter().any(|a| a.contains(body)),
        "qwen: the skill must not also ride the user turn: {}",
        calls[0]
    );

    let replacing = [
        "--system",
        SYSTEM,
        "--replace-system",
        "--require-skill",
        "alpha",
    ];
    let first = session_turn(&repo, "codex", &replacing);
    assert!(first.status.success(), "{first:?}");
    let first = json(&first);
    assert_eq!(first["session"]["phase"], "create", "{first}");
    assert_eq!(
        records(&first["results"][0]),
        pairs(&[("alpha", "system")]),
        "{first}"
    );
    let second = session_turn(&repo, "codex", &replacing);
    assert!(second.status.success(), "{second:?}");
    let second = json(&second);
    assert_eq!(second["session"]["phase"], "continue", "{second}");
    assert_eq!(
        records(&second["results"][0]),
        pairs(&[("alpha", "session")]),
        "{second}"
    );
    let calls = invocations(&repo.dir.join("turns.jsonl"));
    assert_eq!(calls.len(), 2, "{calls:?}");
    for call in &calls {
        let files = call["files"].as_object().unwrap();
        assert!(
            files
                .values()
                .any(|text| text.as_str().is_some_and(|t| t.contains(body))),
            "the replacing instructions must carry the skill on every turn: {call}"
        );
        assert!(
            !call["stdin"].as_str().unwrap().contains(body),
            "the skill must not also ride the user turn: {call}"
        );
    }
}

/// A skill whose `SKILL.md` changed since the session was handed it is
/// delivered again, with the new digest, rather than read as already held.
#[test]
fn a_changed_skill_is_delivered_again_on_resume_with_its_new_digest() {
    let repo = Repo::new("changed");
    let ok = |out: Output| {
        assert!(out.status.success(), "{out:?}");
        json(&out)
    };
    ok(session_turn(&repo, "codex", &[]));
    let second = ok(session_turn(&repo, "codex", &["--require-skill", "alpha"]));
    assert_eq!(second["results"][0]["skills"][0]["delivery"], "prompt");

    let updated = format!("{ALPHA_BODY}ALPHA-UPDATED: also cite the file you changed.\n");
    std::fs::write(repo.skill_dir("alpha").join("SKILL.md"), &updated).unwrap();
    let third = ok(session_turn(&repo, "codex", &["--require-skill", "alpha"]));
    let record = &third["results"][0]["skills"][0];
    assert_eq!(record["delivery"], "prompt", "{third}");
    assert_eq!(record["sha256"], sha256(&updated), "{third}");
    let calls = invocations(&repo.dir.join("turns.jsonl"));
    assert!(
        calls[2]["stdin"]
            .as_str()
            .unwrap()
            .contains("ALPHA-UPDATED"),
        "{}",
        calls[2]
    );

    let fourth = ok(session_turn(&repo, "codex", &["--require-skill", "alpha"]));
    assert_eq!(
        fourth["results"][0]["skills"][0]["delivery"], "session",
        "{fourth}"
    );
}

/// The record of which skills a session holds is best-effort: when it is
/// unreadable, or written by a ledger version this one does not know, the
/// resume delivers the skill again rather than leave the session without it.
#[test]
fn an_unreadable_skill_ledger_redelivers_on_resume() {
    let repo = Repo::new("corrupt");
    let ok = |out: Output| {
        assert!(out.status.success(), "{out:?}");
        json(&out)
    };
    ok(session_turn(&repo, "codex", &[]));
    ok(session_turn(&repo, "codex", &["--require-skill", "alpha"]));
    let ledger = repo.dir.join("store").join("skills");
    let files = files_under(&ledger);
    assert!(!files.is_empty(), "no ledger under {}", ledger.display());

    // llmlint: ignore-block[tests_mirror_real_usage] The recovery path's only trigger is a session-store file damaged or written by another oneharness version, which no public command produces; writing that file on disk is how a real store reaches this state.
    for file in &files {
        std::fs::write(file, "not json").unwrap();
    }
    let third = ok(session_turn(&repo, "codex", &["--require-skill", "alpha"]));
    assert_eq!(
        third["results"][0]["skills"][0]["delivery"], "prompt",
        "{third}"
    );

    for file in &files_under(&ledger) {
        let mut record: Value =
            serde_json::from_str(&std::fs::read_to_string(file).unwrap()).unwrap();
        record["schema_version"] = Value::String("999".to_string());
        std::fs::write(file, record.to_string()).unwrap();
    }
    // llmlint: ignore-end[tests_mirror_real_usage]
    let fourth = ok(session_turn(&repo, "codex", &["--require-skill", "alpha"]));
    assert_eq!(
        fourth["results"][0]["skills"][0]["delivery"], "prompt",
        "{fourth}"
    );
    let calls = invocations(&repo.dir.join("turns.jsonl"));
    for call in &calls[2..] {
        assert!(
            call["stdin"]
                .as_str()
                .unwrap()
                .contains(ALPHA_BODY.trim_end()),
            "{call}"
        );
    }
}

/// A session whose ledger cannot be written still runs and reports its
/// skills; stderr warns that a later resume will deliver them again, and it
/// does.
#[test]
fn a_ledger_that_cannot_be_written_warns_and_the_next_resume_redelivers() {
    let repo = Repo::new("unwritable");
    // llmlint: ignore[tests_mirror_real_usage] A store the ledger cannot write into (read-only, full, or obstructed) has no public command that produces it; obstructing the path on disk is the portable way to reach that real failure.
    std::fs::write(repo.dir.join("store").join("skills"), "in the way").unwrap();
    let first = session_turn(&repo, "codex", &[]);
    assert!(first.status.success(), "{first:?}");
    for turn in ["second", "third"] {
        let out = session_turn(&repo, "codex", &["--require-skill", "alpha"]);
        assert!(out.status.success(), "{turn}: {out:?}");
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(
            stderr.contains("could not record which skills session"),
            "{turn}: {stderr}"
        );
        let report = json(&out);
        assert_eq!(
            records(&report["results"][0]),
            pairs(&[("alpha", "prompt")]),
            "{turn}: {report}"
        );
    }
    let calls = invocations(&repo.dir.join("turns.jsonl"));
    assert_eq!(calls.len(), 3, "{calls:?}");
    assert!(calls[2]["stdin"]
        .as_str()
        .unwrap()
        .contains(ALPHA_BODY.trim_end()));
}

/// A run recording history writes each delivery into its history record,
/// which needs a reader of history schema 1.13, and `history show` reads it
/// back.
#[test]
fn a_recorded_run_keeps_its_skill_deliveries_in_history() {
    let repo = Repo::new("history");
    let history = repo.path("history");
    let log = repo.dir.join("history.jsonl");
    let out = single(
        &repo,
        "claude-code",
        &log,
        &[
            "--require-skill",
            "alpha",
            "--history",
            "--history-dir",
            &history,
        ],
    );
    assert!(out.status.success(), "{out:?}");
    let shown = repo.oh_bare(&[
        "history",
        "show",
        "--last",
        "--all-projects",
        "--history-dir",
        &history,
        "--compact",
    ]);
    assert!(shown.status.success(), "{shown:?}");
    let shown = json(&shown);
    let record = &shown[0];
    assert_eq!(record["schema_version"], "1.13", "{record}");
    assert_eq!(records(record), pairs(&[("alpha", "system")]), "{record}");
    assert_eq!(
        record["skills"][0]["sha256"],
        sha256(ALPHA_BODY),
        "{record}"
    );
    assert_eq!(
        record["skills"][0]["skill_md"],
        repo.skill_dir("alpha")
            .join("SKILL.md")
            .display()
            .to_string(),
        "{record}"
    );
}

/// A result carries skill records only when its harness was handed them: a
/// turn that exits non-zero or times out was; a dry run and a harness whose
/// binary is missing were not.
#[test]
fn only_a_result_whose_harness_ran_carries_skill_records() {
    let repo = Repo::new("inclusion");
    let skill = ["--require-skill", "alpha"];
    let ran = |tag: &str, extra: &[&str], status: &str| {
        let log = repo.dir.join(format!("{tag}.jsonl"));
        let mut args = skill.to_vec();
        args.extend_from_slice(extra);
        let report = json(&single(&repo, "codex", &log, &args));
        let result = &report["results"][0];
        assert_eq!(result["status"], status, "{tag}: {report}");
        (result.clone(), invocations(&log))
    };

    let (result, calls) = ran("nonzero", &["--env", "MOCK_EXIT=3"], "nonzero");
    assert_eq!(records(&result), pairs(&[("alpha", "prompt")]), "{result}");
    assert_eq!(calls.len(), 1);

    let (result, _) = ran(
        "timeout",
        &["--timeout", "1", "--env", "MOCK_SLEEP_MS=20000"],
        "timeout",
    );
    assert_eq!(records(&result), pairs(&[("alpha", "prompt")]), "{result}");

    let log = repo.dir.join("planned.jsonl");
    let mut args = skill.to_vec();
    args.push("--print-command");
    let report = json(&single(&repo, "codex", &log, &args));
    assert!(report["results"][0].get("skills").is_none(), "{report}");
    assert!(!log.exists(), "a dry run spawned the harness");

    let missing = format!("codex={}", repo.dir.join("no-such-codex").display());
    let cwd = repo.cwd();
    let out = repo.oh(&[
        "run",
        "--harness",
        "codex",
        "--prompt",
        "status?",
        "--require-skill",
        "alpha",
        "--cwd",
        &cwd,
        "--bin",
        &missing,
    ]);
    let report = json(&out);
    assert_eq!(report["results"][0]["status"], "skipped", "{report}");
    assert!(report["results"][0].get("skills").is_none(), "{report}");
}

/// A batch requiring a skill hands it to every process the batch starts and
/// records it on every result: under `min-tokens` the forked fan-out would
/// drop the warm-up's system delivery, so such a batch runs unforked.
#[test]
fn every_process_of_a_batch_is_handed_the_required_skills() {
    let repo = Repo::new("batch");
    let log = repo.dir.join("batch.jsonl");
    let home = format!("CLAUDE_CONFIG_DIR={}", repo.path("home"));
    let out = single(
        &repo,
        "claude-code",
        &log,
        &[
            "--prompt",
            "second?",
            "--prompt",
            "third?",
            "--batch-strategy",
            "min-tokens",
            "--require-skill",
            "alpha",
            "--env",
            &home,
            "--env",
            "MOCK_CLAUDE_SESSIONS=1",
        ],
    );
    assert!(out.status.success(), "{out:?}");
    let report = json(&out);
    let results = report["results"].as_array().unwrap();
    assert_eq!(results.len(), 3, "{report}");
    for result in results {
        assert_eq!(records(result), pairs(&[("alpha", "system")]), "{report}");
    }
    let calls = invocations(&log);
    assert_eq!(calls.len(), 3, "{calls:?}");
    for call in &calls {
        assert!(
            !argv(call).iter().any(|a| a == "--fork-session"),
            "a batch requiring skills was forked: {call}"
        );
        assert!(
            delivered("claude-code", call).contains(ALPHA_BODY.trim_end()),
            "{call}"
        );
    }
}

/// A `SKILL.md` that cannot be read as text refuses the run before anything
/// spawns, naming the file: one that is not UTF-8 and, where permissions are
/// enforced, one the user cannot read.
#[test]
fn an_unreadable_skill_file_refuses_the_run_before_anything_spawns() {
    let repo = Repo::new("unreadable");
    let log = repo.dir.join("never.jsonl");
    let alpha = repo.skill_dir("alpha").join("SKILL.md");
    std::fs::write(&alpha, [0xff, 0xfe, 0x00, b'\n']).unwrap();
    let out = single(&repo, "codex", &log, &["--require-skill", "alpha"]);
    assert_eq!(out.status.code(), Some(2), "{out:?}");
    assert!(!log.exists(), "the harness was spawned");
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains(&alpha.display().to_string()) && stderr.contains("not UTF-8"),
        "{stderr}"
    );

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let beta = repo.skill_dir("beta").join("SKILL.md");
        std::fs::set_permissions(&beta, std::fs::Permissions::from_mode(0o000)).unwrap();
        // A superuser reads it anyway, so there is no refusal to observe.
        if std::fs::read(&beta).is_err() {
            let out = single(&repo, "codex", &log, &["--require-skill", "beta"]);
            assert_eq!(out.status.code(), Some(2), "{out:?}");
            assert!(!log.exists(), "the harness was spawned");
            let stderr = String::from_utf8_lossy(&out.stderr);
            assert!(
                stderr.contains(&format!("skill file `{}` cannot be read", beta.display())),
                "{stderr}"
            );
        }
        std::fs::set_permissions(&beta, std::fs::Permissions::from_mode(0o644)).unwrap();
    }
}

/// A controlled turn (`--control`, Codex's app-server) carries the skill in
/// its `turn/start` input the first time the session requires it, and a
/// further controlled turn on that thread adds no second copy. Unix only:
/// `--control` needs a unix domain socket, and elsewhere it is refused.
#[cfg(unix)]
#[test]
fn a_controlled_session_is_handed_a_required_skill_once() {
    let repo = Repo::new("control");
    let frames_log = repo.dir.join("app-server.jsonl");
    // The store's control socket is an address, and macOS's `$TMPDIR`
    // overruns its 104-byte `sun_path` before a name, so the store sits under
    // `/tmp` with a short tag.
    let short = ScratchDir::under(Path::new("/tmp"), "rsk").unwrap();
    let store = short.join("s").display().to_string();
    let (b, cwd) = (bin("codex"), repo.cwd());
    let log_env = format!("MOCK_CODEX_APP_SERVER_LOG={}", frames_log.display());
    let home_env = format!("CODEX_HOME={}", repo.path("home"));
    let turn = || {
        let out = repo.oh(&[
            "run",
            "--harness",
            "codex",
            "--prompt",
            "next step?",
            "--control",
            "--session",
            "work",
            "--session-dir",
            &store,
            "--require-skill",
            "alpha",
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
            "MOCK_CODEX_COMPLETE_TURN=1",
        ]);
        assert!(out.status.success(), "{out:?}");
        json(&out)
    };
    let starts = || -> Vec<String> {
        std::fs::read_to_string(&frames_log)
            .unwrap_or_default()
            .lines()
            .filter_map(|l| serde_json::from_str::<Value>(l).ok())
            .filter(|f| f["method"] == "turn/start")
            .map(|f| f["params"].to_string())
            .collect()
    };
    let marker = ALPHA_MARKER;

    let first = turn();
    assert_eq!(
        records(&first["results"][0]),
        pairs(&[("alpha", "prompt")]),
        "{first}"
    );
    let sent = starts();
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert!(
        sent[0].contains(marker),
        "the turn carries the skill: {sent:?}"
    );

    let second = turn();
    assert_eq!(
        records(&second["results"][0]),
        pairs(&[("alpha", "session")]),
        "{second}"
    );
    let sent = starts();
    assert_eq!(sent.len(), 2, "{sent:?}");
    assert!(
        !sent[1].contains(marker),
        "the thread already holds it, so no second copy: {sent:?}"
    );
}

/// A resume naming a held skill beside a new one hands over only the new
/// one, records each by its own channel in the order named, and the session
/// goes on holding the earlier skill through turns that do not name it.
#[test]
fn a_resume_mixing_held_and_new_skills_hands_over_only_the_new_one() {
    let repo = Repo::new("mixed");
    let turn = |skills: &[&str]| {
        let mut extra = Vec::new();
        for skill in skills {
            extra.extend(["--require-skill", *skill]);
        }
        let out = session_turn(&repo, "codex", &extra);
        assert!(out.status.success(), "{out:?}");
        json(&out)
    };
    let (alpha, beta) = (ALPHA_BODY.trim_end(), BETA_BODY.trim_end());
    turn(&[]);
    let first = turn(&["alpha"]);
    assert_eq!(records(&first["results"][0]), pairs(&[("alpha", "prompt")]));

    let mixed = turn(&["beta", "alpha"]);
    assert_eq!(
        records(&mixed["results"][0]),
        pairs(&[("beta", "prompt"), ("alpha", "session")]),
        "{mixed}"
    );
    let calls = invocations(&repo.dir.join("turns.jsonl"));
    let stdin = calls[2]["stdin"].as_str().unwrap();
    assert!(
        stdin.contains(beta),
        "beta is new, so it is handed over: {stdin}"
    );
    assert!(
        !stdin.contains(alpha),
        "alpha is held, so it is not: {stdin}"
    );

    turn(&["beta"]);
    let later = turn(&["alpha"]);
    assert_eq!(
        records(&later["results"][0]),
        pairs(&[("alpha", "session")]),
        "a turn naming only beta must not drop alpha from the session: {later}"
    );
    let calls = invocations(&repo.dir.join("turns.jsonl"));
    assert!(!calls[4]["stdin"].as_str().unwrap().contains(alpha));
}

/// A parallel run hands every candidate it runs each required skill through
/// that candidate's own channel, and each result records its own deliveries.
#[test]
fn a_parallel_run_hands_every_candidate_the_skills_through_its_own_channel() {
    let repo = Repo::new("parallel");
    let log = repo.dir.join("parallel.jsonl");
    let log_env = format!("MOCK_INVOCATION_LOG={}", log.display());
    let (claude, codex, cwd) = (bin("claude-code"), bin("codex"), repo.cwd());
    let out = repo.oh(&[
        "run",
        "--run-mode",
        "parallel",
        "--harness",
        "claude-code",
        "--harness",
        "codex",
        "--prompt",
        "status?",
        "--require-skill",
        "alpha",
        "--require-skill",
        "beta",
        "--cwd",
        &cwd,
        "--bin",
        &claude,
        "--bin",
        &codex,
        "--mode",
        "bypass",
        "--env",
        &log_env,
    ]);
    assert!(out.status.success(), "{out:?}");
    let report = json(&out);
    let results = report["results"].as_array().unwrap();
    assert_eq!(results.len(), 2, "{report}");
    for result in results {
        let id = result["harness"].as_str().unwrap();
        let channel = channel(id);
        assert_eq!(
            records(result),
            pairs(&[("alpha", channel), ("beta", channel)]),
            "{id}: {report}"
        );
    }
    let calls = invocations(&log);
    assert_eq!(calls.len(), 2, "{calls:?}");
    for call in &calls {
        let id = if argv(call)
            .iter()
            .any(|a| a == "--append-system-prompt-file")
        {
            "claude-code"
        } else {
            "codex"
        };
        let text = delivered(id, call);
        let (a, b) = (
            text.find(ALPHA_BODY.trim_end()),
            text.find(BETA_BODY.trim_end()),
        );
        assert!(
            matches!((a, b), (Some(a), Some(b)) if a < b),
            "{id}: both skills, in order: {text}"
        );
    }
}
// llmlint: ignore-end[e2e_not_mocked]
