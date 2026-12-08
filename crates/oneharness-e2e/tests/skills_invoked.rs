//! End-to-end journeys for a result's `skills_invoked`: the skills a run's
//! transcript shows its agent invoked, by the `name` each `SKILL.md` declares.
//!
//! Each drives the real `oneharness` binary over a transcript recorded from a
//! real CLI, on both the buffered `--format json` report and the terminal
//! result report of `--stream --format json`. The recordings, under
//! `tests/fixtures/`:
//! - `claude-skill-invocations.jsonl` (Claude Code 2.1.337) and
//!   `codex-skill-invocations.jsonl` (codex-cli 0.159.2): one prompt in a
//!   project holding two skills, `ledger-fmt` and one whose directory
//!   (`tide-dir`) differs from the `name` it declares (`tide-table`), which
//!   the agent invoked as tide, ledger, tide again. Claude's drops its `init`
//!   and `rate_limit_event` lines, which describe the recording machine.
//! - `qwen-stream-json-turn.jsonl` (Qwen Code 0.28.4): the real CLI answering
//!   from `scripts/chat-capture-endpoint.py` in place of a model, as the live
//!   suite's `oh_context_free_enforce` drives it.
//! - `claude-stream-json-turn.jsonl` and `codex-exec-turn.jsonl`: tool-using
//!   turns that invoke no skill.
//!
//! Why the harness process is the mock, stated once for every journey's
//! `e2e_not_mocked` suppression below: the deterministic gate cannot run the
//! paid, authenticated CLIs, so only that process is replaced, at the existing
//! `--bin` seam, replaying what the real one wrote. The live suites'
//! `oh_skills_invoked_assert` holds the same field to the real CLIs.

use std::path::{Path, PathBuf};
use std::process::Command;

use oneharness_core::io::scratch::ScratchDir;
use serde_json::Value;

#[path = "../../../tests/profile-scratch/profile_scratch.rs"]
mod profile_scratch;
use profile_scratch::ProfileScratch;

const CLAUDE_SKILLS: &str = include_str!("../../../tests/fixtures/claude-skill-invocations.jsonl");
const CODEX_SKILLS: &str = include_str!("../../../tests/fixtures/codex-skill-invocations.jsonl");
const CLAUDE_NO_SKILL: &str = include_str!("../../../tests/fixtures/claude-stream-json-turn.jsonl");
const CODEX_NO_SKILL: &str = include_str!("../../../tests/fixtures/codex-exec-turn.jsonl");
const QWEN_TURN: &str = include_str!("../../../tests/fixtures/qwen-stream-json-turn.jsonl");

/// The project directory Claude Code's recording was made in, as its
/// transcript spells it: a `mktemp` directory that exists on no other machine.
const CLAUDE_RECORDED_PROJECT: &str = "/tmp/oneharness-capture.lChRi1/project";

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

/// Which of `run`'s two JSON reports a journey reads.
#[derive(Debug, Clone, Copy)]
enum ReportPath {
    /// The one document `--format json` prints.
    Buffered,
    /// The report inside the terminal `result` line of `--stream --format json`.
    StreamResult,
}

const BOTH_PATHS: [ReportPath; 2] = [ReportPath::Buffered, ReportPath::StreamResult];

/// A project directory a run is made in, with whichever skills a journey
/// writes into it.
struct Project {
    dir: ScratchDir,
}

impl Project {
    fn new(tag: &str) -> Self {
        Self {
            dir: ScratchDir::new(&format!("skills-invoked-{tag}")).unwrap(),
        }
    }

    /// Write `<root>/<dir>/SKILL.md` declaring `name` in its front matter.
    fn skill(&self, root: &str, dir: &str, name: &str) {
        let skill = root
            .split('/')
            .fold(self.dir.path().to_path_buf(), |path, part| path.join(part))
            .join(dir);
        std::fs::create_dir_all(&skill).unwrap();
        std::fs::write(
            skill.join("SKILL.md"),
            format!("---\nname: {name}\ndescription: a fixture skill\n---\n\n# {name}\n"),
        )
        .unwrap();
    }

    /// This directory as a JSON string's contents spell it, so it can stand in
    /// a recorded transcript where the recording's own project directory was.
    fn in_json(&self) -> String {
        let quoted = serde_json::to_string(&self.dir.path().display().to_string()).unwrap();
        quoted[1..quoted.len() - 1].to_string()
    }

    // llmlint: ignore-block[e2e_not_mocked] The real built `oneharness` runs; only the harness process is the repository's mock harness, replaying a transcript recorded from the real CLI at the existing `--bin` seam, because the paid, authenticated CLIs cannot run in the deterministic gate (module doc).
    /// The one result of a hermetic `oneharness run` of `harness` in this
    /// directory whose harness process writes `transcript` (the mock's default
    /// document when `None`), read off `path`. `--events` asks for the
    /// transcript on the buffered path, as `--stream` already does.
    fn result(&self, harness: &str, transcript: Option<&str>, path: ReportPath) -> Value {
        let profiles = ProfileScratch::new();
        let mock = workspace_bin("oneharness-mock-harness");
        let mut cmd = Command::new(workspace_bin("oneharness"));
        for (var, _) in std::env::vars().filter(|(var, _)| var.starts_with("ONEHARNESS_")) {
            cmd.env_remove(var);
        }
        cmd.env("ONEHARNESS_NO_CONFIG", "1");
        if let Some(transcript) = transcript {
            cmd.env("MOCK_STDOUT", transcript);
        }
        cmd.args(["run", "--harness", harness, "--prompt", "hi"])
            .args(["--bin", &format!("{harness}={}", mock.display())])
            .args(["--cwd", &self.dir.path().display().to_string()])
            .args(["--env", profiles.as_str(), "--format", "json"])
            .arg(match path {
                ReportPath::Buffered => "--events",
                ReportPath::StreamResult => "--stream",
            });
        let output = cmd.output().expect("run oneharness");
        assert!(output.status.success(), "{harness} {path:?}: {output:?}");
        let stdout = String::from_utf8_lossy(&output.stdout);
        let report = match path {
            ReportPath::Buffered => serde_json::from_str::<Value>(&stdout).expect("a JSON report"),
            ReportPath::StreamResult => stdout
                .lines()
                .map(|line| serde_json::from_str::<Value>(line).expect("a stream envelope"))
                .find(|line| line["type"] == "result")
                .map(|line| line["report"].clone())
                .expect("a terminal result line"),
        };
        report["results"][0].clone()
    }
    // llmlint: ignore-end[e2e_not_mocked]
}

/// Claude Code names a skill by its directory and says where that directory
/// is. With the `SKILL.md` there, the report carries the `name` it declares;
/// the third invocation repeats the first skill and adds no second entry.
#[test]
fn claude_code_reports_each_invoked_skill_once_by_the_name_its_skill_md_declares() {
    let project = Project::new("claude-declared");
    project.skill(".claude/skills", "tide-dir", "tide-table");
    project.skill(".claude/skills", "ledger-fmt", "ledger-fmt");
    let transcript = CLAUDE_SKILLS.replace(CLAUDE_RECORDED_PROJECT, &project.in_json());
    assert_ne!(transcript, CLAUDE_SKILLS, "the recording names its project");
    for path in BOTH_PATHS {
        let result = project.result("claude-code", Some(&transcript), path);
        assert_eq!(
            result["skills_invoked"],
            serde_json::json!(["tide-table", "ledger-fmt"]),
            "{path:?}"
        );
    }
}

/// The recording's own project directory is not on this machine, so no
/// `SKILL.md` can be read: each invocation is still reported, under the
/// directory name the harness identified the skill by.
#[test]
fn claude_code_reports_a_skill_whose_skill_md_is_gone_by_its_directory_name() {
    let project = Project::new("claude-directory");
    for path in BOTH_PATHS {
        let result = project.result("claude-code", Some(CLAUDE_SKILLS), path);
        assert_eq!(
            result["skills_invoked"],
            serde_json::json!(["tide-dir", "ledger-fmt"]),
            "{path:?}"
        );
    }
}

/// Codex read `tide-dir/SKILL.md` on its own, so the transcript itself shows
/// the `name` that file declares, with nothing on disk here. It read
/// `ledger-fmt/SKILL.md` only beside another file, so that one is named by
/// its directory.
#[test]
fn codex_reports_the_name_the_transcript_shows_a_skill_md_declaring() {
    let project = Project::new("codex-transcript");
    for path in BOTH_PATHS {
        let result = project.result("codex", Some(CODEX_SKILLS), path);
        assert_eq!(
            result["skills_invoked"],
            serde_json::json!(["tide-table", "ledger-fmt"]),
            "{path:?}"
        );
    }
}

/// Codex names a skill's file relative to the run's directory. The
/// `SKILL.md` found there settles the name the transcript did not show.
#[test]
fn codex_reads_the_name_of_a_skill_md_the_run_directory_holds() {
    let project = Project::new("codex-disk");
    project.skill(".agents/skills", "ledger-fmt", "ledger-format");
    for path in BOTH_PATHS {
        let result = project.result("codex", Some(CODEX_SKILLS), path);
        assert_eq!(
            result["skills_invoked"],
            serde_json::json!(["tide-table", "ledger-format"]),
            "{path:?}"
        );
    }
}

/// A transcript oneharness read, of a turn that used tools and no skill, is
/// an empty list, never `null`.
#[test]
fn a_transcript_with_no_skill_invocation_reports_an_empty_list() {
    let project = Project::new("none-invoked");
    for (harness, transcript) in [("claude-code", CLAUDE_NO_SKILL), ("codex", CODEX_NO_SKILL)] {
        for path in BOTH_PATHS {
            let result = project.result(harness, Some(transcript), path);
            assert!(
                result["events_source"].is_string(),
                "{harness} {path:?}: {result}"
            );
            assert_eq!(
                result["skills_invoked"],
                serde_json::json!([]),
                "{harness} {path:?}"
            );
        }
    }
}

/// A run whose output carries no transcript (here the single result document
/// each mock answers with by default) says nothing about skills: `null`.
#[test]
fn a_run_with_no_transcript_reports_null() {
    let project = Project::new("no-transcript");
    for harness in ["claude-code", "codex"] {
        for path in BOTH_PATHS {
            let result = project.result(harness, None, path);
            assert_eq!(result["status"], "ok", "{harness} {path:?}: {result}");
            assert!(
                result["events_source"].is_null(),
                "{harness} {path:?}: {result}"
            );
            assert!(
                result.as_object().unwrap().contains_key("skills_invoked")
                    && result["skills_invoked"].is_null(),
                "{harness} {path:?}: {result}"
            );
        }
    }
}

/// Qwen Code's transcript is read (`events_source` is set), but no shape of
/// its skill invocations is recognized, so the field is `null` and never a
/// misleading empty list.
#[test]
fn a_harness_with_a_transcript_and_no_recognized_skill_shape_reports_null() {
    let project = Project::new("qwen");
    for path in BOTH_PATHS {
        let result = project.result("qwen", Some(QWEN_TURN), path);
        assert_eq!(
            result["events_source"], "stream-json:content-blocks",
            "{path:?}: {result}"
        );
        assert!(
            result.as_object().unwrap().contains_key("skills_invoked")
                && result["skills_invoked"].is_null(),
            "{path:?}: {result}"
        );
    }
}
