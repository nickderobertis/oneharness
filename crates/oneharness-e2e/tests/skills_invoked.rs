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
//! - `claude-skill-unknown.jsonl` (Claude Code 2.1.337): a `Skill` call
//!   naming a skill that does not exist, trimmed the same way.
//! - `<harness>-skill-invoked.jsonl` and `<harness>-skill-not-invoked.jsonl`
//!   for `qwen` (Qwen Code 0.28.4), `opencode` (OpenCode 1.19.6) and `cursor`
//!   (cursor-agent 2026.11.22-e9042b2): the live skill case's two turns in a
//!   project holding one skill, whose directory (`oh-live-tide-dir`) differs
//!   from the `name` it declares (`oh-live-tide-table`), as
//!   `scripts/e2e-lib.sh`'s `oh_events_assert` drove them on the harness's
//!   live job: one asking what the skill answers, one with no use for it. Each
//!   is the harness's stdout byte for byte but for the project directory,
//!   spelled `/oneharness-fixture/project` in place of the runner's.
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
//! `oh_events_assert` holds the same field to the real CLIs. A journey whose
//! transcript is composed says so: no recording has a harness misbehave on
//! cue, so those lines are written in the recorded shapes.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

use oneharness_core::io::scratch::ScratchDir;
use serde_json::Value;

#[path = "../../../tests/profile-scratch/profile_scratch.rs"]
mod profile_scratch;
use profile_scratch::ProfileScratch;

const CLAUDE_SKILLS: &str = include_str!("../../../tests/fixtures/claude-skill-invocations.jsonl");
const CODEX_SKILLS: &str = include_str!("../../../tests/fixtures/codex-skill-invocations.jsonl");
const CLAUDE_UNKNOWN_SKILL: &str =
    include_str!("../../../tests/fixtures/claude-skill-unknown.jsonl");
const CLAUDE_NO_SKILL: &str = include_str!("../../../tests/fixtures/claude-stream-json-turn.jsonl");
const CODEX_NO_SKILL: &str = include_str!("../../../tests/fixtures/codex-exec-turn.jsonl");
const QWEN_TURN: &str = include_str!("../../../tests/fixtures/qwen-stream-json-turn.jsonl");
const QWEN_SKILL: &str = include_str!("../../../tests/fixtures/qwen-skill-invoked.jsonl");
const QWEN_NO_SKILL: &str = include_str!("../../../tests/fixtures/qwen-skill-not-invoked.jsonl");
const OPENCODE_SKILL: &str = include_str!("../../../tests/fixtures/opencode-skill-invoked.jsonl");
const OPENCODE_NO_SKILL: &str =
    include_str!("../../../tests/fixtures/opencode-skill-not-invoked.jsonl");
const CURSOR_SKILL: &str = include_str!("../../../tests/fixtures/cursor-skill-invoked.jsonl");
const CURSOR_NO_SKILL: &str =
    include_str!("../../../tests/fixtures/cursor-skill-not-invoked.jsonl");

/// The live skill case's fixture skill: the `name` it declares.
const LIVE_SKILL_NAME: &str = "oh-live-tide-table";

/// Each harness recorded by the live skill case, with its two turns.
const LIVE_SKILL_CASES: [(&str, &str, &str); 3] = [
    ("qwen", QWEN_SKILL, QWEN_NO_SKILL),
    ("opencode", OPENCODE_SKILL, OPENCODE_NO_SKILL),
    ("cursor", CURSOR_SKILL, CURSOR_NO_SKILL),
];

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

    fn create_skill_dir(&self, root: &str, dir: &str) -> PathBuf {
        let skill = root
            .split('/')
            .fold(self.dir.path().to_path_buf(), |path, part| path.join(part))
            .join(dir);
        std::fs::create_dir_all(&skill).unwrap();
        skill
    }

    fn skill_md(&self, root: &str, dir: &str, text: &str) {
        std::fs::write(self.create_skill_dir(root, dir).join("SKILL.md"), text).unwrap();
    }

    fn skill(&self, root: &str, dir: &str, name: &str) {
        self.skill_md(
            root,
            dir,
            &format!("---\nname: {name}\ndescription: a fixture skill\n---\n\n# {name}\n"),
        );
    }

    /// Claude Code's recording with this directory where its own project
    /// directory was, so the skills it names are the ones written here.
    fn claude_recording(&self) -> String {
        let transcript = CLAUDE_SKILLS.replace(CLAUDE_RECORDED_PROJECT, &self.in_json());
        assert_ne!(transcript, CLAUDE_SKILLS, "the recording names its project");
        transcript
    }

    /// The `skills_invoked` of a `harness` run over `transcript`, the same on
    /// both report paths.
    fn skills_invoked(&self, harness: &str, transcript: &str) -> Value {
        let [buffered, streamed] =
            BOTH_PATHS.map(|path| self.result(harness, Some(transcript), path));
        assert!(buffered["events_source"].is_string(), "{buffered}");
        assert_eq!(
            buffered["skills_invoked"], streamed["skills_invoked"],
            "the buffered and streamed reports disagree"
        );
        buffered["skills_invoked"].clone()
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
        let (ended_ok, result) = self.run(harness, transcript, path, &[], &[]);
        assert!(ended_ok, "{harness} {path:?}: {result}");
        result
    }

    /// [`Project::result`] with further `run` arguments and mock settings,
    /// and whether `oneharness` exited 0.
    fn run(
        &self,
        harness: &str,
        transcript: Option<&str>,
        path: ReportPath,
        args: &[&str],
        mock_env: &[(&str, &str)],
    ) -> (bool, Value) {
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
        cmd.args(args).envs(mock_env.iter().copied());
        let output = cmd.output().expect("run oneharness");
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
        (output.status.success(), report["results"][0].clone())
    }
    // llmlint: ignore-end[e2e_not_mocked]
}

/// One completed Codex command in the shape `codex exec --json` records it,
/// under an item id of its own as Codex numbers them: two records sharing an
/// id are read as one tool call.
fn codex_command(command: Value, output: &str, status: &str) -> String {
    static ITEMS: AtomicUsize = AtomicUsize::new(0);
    serde_json::json!({
        "type": "item.completed",
        "item": {
            "id": format!("item_{}", ITEMS.fetch_add(1, Ordering::Relaxed)),
            "type": "command_execution",
            "command": command,
            "aggregated_output": output,
            "exit_code": if status == "completed" { 0 } else { 1 },
            "status": status,
        },
    })
    .to_string()
}

fn front_matter(name: &str) -> String {
    format!("---\nname: {name}\ndescription: a fixture skill\n---\n\nbody\n")
}

/// Claude Code names a skill by its directory and says where that directory
/// is. With the `SKILL.md` there, the report carries the `name` it declares;
/// the third invocation repeats the first skill and adds no second entry.
#[test]
fn claude_code_reports_each_invoked_skill_once_by_the_name_its_skill_md_declares() {
    let project = Project::new("claude-declared");
    project.skill(".claude/skills", "tide-dir", "tide-table");
    project.skill(".claude/skills", "ledger-fmt", "ledger-fmt");
    assert_eq!(
        project.skills_invoked("claude-code", &project.claude_recording()),
        serde_json::json!(["tide-table", "ledger-fmt"])
    );
}

/// The recording's own project directory is not on this machine, so no
/// `SKILL.md` can be read: each invocation is still reported, under the
/// directory name the harness identified the skill by.
#[test]
fn claude_code_reports_a_skill_whose_skill_md_is_gone_by_its_directory_name() {
    let project = Project::new("claude-directory");
    assert_eq!(
        project.skills_invoked("claude-code", CLAUDE_SKILLS),
        serde_json::json!(["tide-dir", "ledger-fmt"])
    );
}

/// A declared name is read as YAML writes a string: quoted, after a byte
/// order mark, under CRLF line endings, before a comment.
#[test]
fn a_skill_md_name_is_read_quoted_or_plain_under_any_line_ending() {
    let project = Project::new("claude-spellings");
    project.skill_md(
        ".claude/skills",
        "tide-dir",
        "\u{feff}---\r\ndescription: d\r\nname: \"tide-table\"\r\n---\r\nbody\r\n",
    );
    project.skill_md(
        ".claude/skills",
        "ledger-fmt",
        "---\nname: 'ledger-format' # shown to users\ndescription: d\n---\nbody\n",
    );
    assert_eq!(
        project.skills_invoked("claude-code", &project.claude_recording()),
        serde_json::json!(["tide-table", "ledger-format"])
    );
}

/// A double-quoted YAML string spells characters with escapes, and a
/// single-quoted one a quote as two: the name reported is the decoded string,
/// here for two skills whose directories are named otherwise.
#[test]
fn a_skill_md_name_written_with_yaml_escapes_is_reported_decoded() {
    let project = Project::new("claude-escapes");
    project.skill_md(
        ".claude/skills",
        "tide-dir",
        "---\nname: \"tide\\u002dtable\"\ndescription: d\n---\nbody\n",
    );
    project.skill_md(
        ".claude/skills",
        "ledger-fmt",
        "---\nname: 'the clerk''s \\x2D ledger' # single quotes keep a backslash\n---\nbody\n",
    );
    for path in BOTH_PATHS {
        let result = project.result("claude-code", Some(&project.claude_recording()), path);
        assert_eq!(
            result["skills_invoked"],
            serde_json::json!(["tide-table", "the clerk's \\x2D ledger"]),
            "{path:?}"
        );
    }
}

/// A name is reported as the string YAML reads, in whichever style the
/// `SKILL.md` writes it: plain, single- or double-quoted, each also run over
/// several lines, and a literal or folded block scalar under each chomping,
/// as under a quoted key, an anchor, or a tag that makes a number a string.
/// Codex's transcript shows the front matter itself, read the same way; its
/// lines are composed in the recorded shape, one `cat` per style.
#[test]
fn a_skill_md_name_is_reported_from_every_yaml_string_style() {
    for (style, tide, tide_name, ledger, ledger_name) in [
        (
            "plain",
            "name: tide-table",
            "tide-table",
            "name:\n  ledger\n  format # folded to one line",
            "ledger format",
        ),
        (
            "single-quoted",
            "name: 'tide-table'",
            "tide-table",
            "name: 'the clerk''s\n\n  ledger'",
            "the clerk's\nledger",
        ),
        (
            "double-quoted",
            "name: \"tide-table\"",
            "tide-table",
            "name: \"ledger-\\\n  format\\x21\"",
            "ledger-format!",
        ),
        (
            "literal",
            "name: |-\n  tide-table",
            "tide-table",
            "name: |\n  ledger\n  format",
            "ledger\nformat\n",
        ),
        (
            "folded",
            "name: >-\n  tide-table",
            "tide-table",
            "name: >\n  ledger\n  format",
            "ledger format\n",
        ),
        (
            "folded-further-indented",
            "name: >-\n  tide\n\n  table",
            "tide\ntable",
            "name: >-\n  ledger\n   more\n  format",
            "ledger\n more\nformat",
        ),
        (
            "quoted-key-tag-and-anchor",
            "\"name\": &tide !!str 123",
            "123",
            "'name' : !<tag:yaml.org,2002:str> true",
            "true",
        ),
        (
            "kept-and-indented",
            "name: >+\n  tide-table\n",
            "tide-table\n\n",
            "name: |2-\n   ledger",
            " ledger",
        ),
    ] {
        let skill_md = |name: &str| format!("---\n{name}\ndescription: d\n---\n\nbody\n");
        let expected = serde_json::json!([tide_name, ledger_name]);

        let project = Project::new(&format!("claude-yaml-{style}"));
        project.skill_md(".claude/skills", "tide-dir", &skill_md(tide));
        project.skill_md(".claude/skills", "ledger-fmt", &skill_md(ledger));
        assert_eq!(
            project.skills_invoked("claude-code", &project.claude_recording()),
            expected,
            "claude-code {style}"
        );

        let shown = [
            codex_command(
                "cat skills/tide-dir/SKILL.md".into(),
                &skill_md(tide),
                "completed",
            ),
            codex_command(
                "cat skills/ledger-fmt/SKILL.md".into(),
                &skill_md(ledger),
                "completed",
            ),
        ]
        .join("\n");
        assert_eq!(
            Project::new(&format!("codex-yaml-{style}")).skills_invoked("codex", &shown),
            expected,
            "codex {style}"
        );
    }
}

/// Which of a front matter's lines is the name, and where it ends: the first
/// of two `name` keys, a plain scalar up to a ` #` comment or a comment line
/// (a `#` inside a word is part of it), a double-quoted scalar's control and
/// Unicode escapes decoded, and a kept block scalar holding only its break.
#[test]
fn a_skill_md_name_is_the_first_key_read_up_to_its_comment_and_decoded() {
    for (tag, tide, tide_name, ledger, ledger_name) in [
        (
            "first-key-and-comment-line",
            "name: 'tide-table'\nname: second",
            "tide-table",
            "name: ledger\n  # ends the name\n  ignored",
            "ledger",
        ),
        (
            "hash-in-a-word-and-comment-after-a-fold",
            "name: tide#table",
            "tide#table",
            "name: ledger\n\n\n  format # ends the name\n  ignored",
            "ledger\n\nformat",
        ),
        (
            "control-and-unicode-escapes",
            "name: \"\\0\\a\\b\\t\\n\\v\\f\\r\\e\"",
            "\0\u{7}\u{8}\t\n\u{b}\u{c}\r\u{1b}",
            "name: \"nb\\_sp\\ l\\L\\P\\N\\U0000002D\\\"\\\\\\/\"",
            "nb\u{a0}sp l\u{2028}\u{2029}\u{85}-\"\\/",
        ),
        (
            "kept-empty-block-and-leading-blank-line",
            "name: |+\n",
            "\n",
            "name: >-\n\n  ledger",
            "\nledger",
        ),
    ] {
        let project = Project::new(&format!("claude-read-{tag}"));
        for (dir, name) in [("tide-dir", tide), ("ledger-fmt", ledger)] {
            let text = format!("---\n{name}\ndescription: d\n---\n\nbody\n");
            project.skill_md(".claude/skills", dir, &text);
        }
        assert_eq!(
            project.skills_invoked("claude-code", &project.claude_recording()),
            serde_json::json!([tide_name, ledger_name]),
            "{tag}"
        );
    }
}

/// A `SKILL.md` is read as text whatever its bytes: one that is not UTF-8
/// still declares its name, with each invalid byte the replacement character.
/// One that cannot be opened declares nothing, and the skill keeps its
/// directory's name.
#[test]
fn a_skill_md_that_is_not_utf8_or_cannot_be_opened_still_reports_its_skill() {
    let project = Project::new("claude-bytes");
    let tide = project
        .create_skill_dir(".claude/skills", "tide-dir")
        .join("SKILL.md");
    std::fs::write(
        &tide,
        b"---\nname: tide-\xfftable\ndescription: \xfe\n---\n",
    )
    .unwrap();
    project.skill(".claude/skills", "ledger-fmt", "ledger-format");
    assert_eq!(
        project.skills_invoked("claude-code", &project.claude_recording()),
        serde_json::json!(["tide-\u{fffd}table", "ledger-format"])
    );

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&tide, std::fs::Permissions::from_mode(0o000)).unwrap();
        // A superuser reads it anyway, so there is no refusal to observe.
        if std::fs::read(&tide).is_err() {
            assert_eq!(
                project.skills_invoked("claude-code", &project.claude_recording()),
                serde_json::json!(["tide-dir", "ledger-format"])
            );
        }
        std::fs::set_permissions(&tide, std::fs::Permissions::from_mode(0o644)).unwrap();
    }
}

/// A `SKILL.md` that is there and declares no string `name` leaves the skill
/// under its directory name, as one that is no regular file does.
#[test]
fn a_skill_md_declaring_no_string_name_leaves_the_directory_name() {
    for (tag, tide, ledger) in [
        (
            "nested-and-list",
            "---\nmetadata:\n  name: nested\n---\nbody\n",
            "---\nname: [a, b]\n---\nbody\n",
        ),
        (
            "number-and-escape",
            "---\nname: 0x2A\n---\nbody\n",
            "---\nname: \"led\\qger\"\n---\nbody\n",
        ),
        (
            "null-and-boolean",
            "---\nname: ~\n---\nbody\n",
            "---\nname: True\n---\nbody\n",
        ),
        (
            "decimal-and-octal",
            "---\nname: -6.02e+23\n---\nbody\n",
            "---\nname: 0o17\n---\nbody\n",
        ),
        (
            "infinity-and-not-a-number",
            "---\nname: -.inf\n---\nbody\n",
            "---\nname: .NaN\n---\nbody\n",
        ),
        (
            "null-word-and-block-header",
            "---\nname: null\n---\nbody\n",
            "---\nname: |x\n  ledger-format\n---\nbody\n",
        ),
        (
            "unclosed-and-plain",
            "---\nname: never-closed\nbody\n",
            "# ledger\n\nname: not-front-matter\n",
        ),
        (
            "empty-quoted-and-no-value",
            "---\nname: \"\"\n---\nbody\n",
            "---\nname:\ndescription: d\n---\nbody\n",
        ),
        (
            "alias-and-comment-only",
            "---\nname: *shared\n---\nbody\n",
            "---\nname: # only a comment\n---\nbody\n",
        ),
        (
            "non-string-tag-and-tag-alone",
            "---\nname: !!int 7\n---\nbody\n",
            "---\nname: !!str\n---\nbody\n",
        ),
        (
            "unterminated-and-trailing-text",
            "---\nname: \"never closed\n---\nbody\n",
            "---\nname: \"ledger\" format\n---\nbody\n",
        ),
        (
            "escape-at-the-end-and-short-unicode",
            "---\nname: \"ends in an escape \\\n---\nbody\n",
            "---\nname: \"short \\u00\"\n---\nbody\n",
        ),
        (
            "unicode-not-hex-and-no-such-scalar",
            "---\nname: \"not hex \\uzzzz\"\n---\nbody\n",
            "---\nname: \"no scalar \\UFFFFFFFF\"\n---\nbody\n",
        ),
        (
            "empty-block-and-tab-indented-block",
            "---\nname: |\n---\nbody\n",
            "---\nname: |-\n\tledger-format\n---\nbody\n",
        ),
        (
            "block-header-chomped-twice-and-with-text",
            "---\nname: |--\n  tide-table\n---\nbody\n",
            "---\nname: >- text\n  ledger-format\n---\nbody\n",
        ),
        (
            "mapping-and-glued-colon",
            "---\nname: key: value\n---\nbody\n",
            "---\nname:glued\n---\nbody\n",
        ),
    ] {
        let project = Project::new(&format!("claude-{tag}"));
        project.skill_md(".claude/skills", "tide-dir", tide);
        project.skill_md(".claude/skills", "ledger-fmt", ledger);
        assert_eq!(
            project.skills_invoked("claude-code", &project.claude_recording()),
            serde_json::json!(["tide-dir", "ledger-fmt"]),
            "{tag}"
        );
    }

    let project = Project::new("claude-not-a-file");
    project.skill(".claude/skills", "tide-dir", "tide-table");
    std::fs::create_dir(
        project
            .create_skill_dir(".claude/skills", "ledger-fmt")
            .join("SKILL.md"),
    )
    .unwrap();
    assert_eq!(
        project.skills_invoked("claude-code", &project.claude_recording()),
        serde_json::json!(["tide-table", "ledger-fmt"])
    );
}

/// Front matter opens a `SKILL.md`, so only the file's first 64 KiB is read:
/// a block that closes past that declares nothing oneharness reads.
#[test]
fn front_matter_closing_past_the_first_64_kib_leaves_the_directory_name() {
    let project = Project::new("claude-long-front-matter");
    let long = format!(
        "---\nname: tide-table\ndescription: {}\n---\nbody\n",
        "d".repeat(64 * 1024)
    );
    project.skill_md(".claude/skills", "tide-dir", &long);
    project.skill(".claude/skills", "ledger-fmt", "ledger-fmt");
    assert_eq!(
        project.skills_invoked("claude-code", &project.claude_recording()),
        serde_json::json!(["tide-dir", "ledger-fmt"])
    );
}

/// Two directories whose `SKILL.md` declare one name are one name in the
/// report, at its first use.
#[test]
fn two_skill_directories_declaring_one_name_are_reported_once() {
    let project = Project::new("claude-same-name");
    project.skill(".claude/skills", "tide-dir", "shared-name");
    project.skill(".claude/skills", "ledger-fmt", "shared-name");
    assert_eq!(
        project.skills_invoked("claude-code", &project.claude_recording()),
        serde_json::json!(["shared-name"])
    );
}

/// A `Skill` call the harness answered with an error loaded nothing: the
/// recording asks for a skill that does not exist.
#[test]
fn a_claude_code_skill_call_that_failed_is_not_reported() {
    let project = Project::new("claude-unknown");
    assert_eq!(
        project.skills_invoked("claude-code", CLAUDE_UNKNOWN_SKILL),
        serde_json::json!([])
    );
}

/// Composed: `Skill` blocks carrying no call id or no skill name are no
/// invocation, and a loaded-skill message gives a skill its directory only
/// straight after that skill's own result: one before any result, or after
/// another tool's, belongs to no call.
#[test]
fn a_claude_code_skill_block_naming_no_call_or_no_skill_is_not_reported() {
    let line = |role: &str, block: Value| {
        serde_json::json!({"type": role, "message": {"role": role, "content": [block]}}).to_string()
    };
    let project = Project::new("claude-malformed");
    project.skill(".claude/skills", "stray", "never-loaded");
    let stray = format!(
        "Base directory for this skill: {}",
        project
            .create_skill_dir(".claude/skills", "stray")
            .display()
    );
    let transcript = [
        line("user", serde_json::json!({"type": "text", "text": stray.clone()})),
        line(
            "assistant",
            serde_json::json!({"type": "tool_use", "name": "Skill", "input": {"skill": "no-id"}}),
        ),
        line(
            "assistant",
            serde_json::json!({"type": "tool_use", "id": "toolu_blank", "name": "Skill", "input": {"skill": " "}}),
        ),
        line(
            "assistant",
            serde_json::json!({"type": "tool_use", "id": "toolu_stray", "name": "Skill", "input": {"skill": "stray"}}),
        ),
        line(
            "user",
            serde_json::json!({"type": "tool_result", "tool_use_id": "toolu_stray", "content": "Launching skill: stray"}),
        ),
        line(
            "user",
            serde_json::json!({"type": "tool_result", "tool_use_id": "toolu_bash", "content": "ok"}),
        ),
        line("user", serde_json::json!({"type": "text", "text": stray})),
    ]
    .join("\n");
    assert_eq!(
        project.skills_invoked("claude-code", &transcript),
        serde_json::json!(["stray"])
    );
}

/// Codex's output shows the front matter of each file it read, so the
/// transcript itself gives both declared names: the files written here
/// declare other names and are not what is reported.
#[test]
fn codex_reports_the_name_the_transcript_shows_a_skill_md_declaring() {
    let project = Project::new("codex-transcript");
    project.skill(".agents/skills", "tide-dir", "on-disk-tide");
    project.skill(".agents/skills", "ledger-fmt", "on-disk-ledger");
    assert_eq!(
        project.skills_invoked("codex", CODEX_SKILLS),
        serde_json::json!(["tide-table", "ledger-fmt"])
    );
}

/// Composed: a command reading two skills' files whose output shows one front
/// matter cannot say which file declared it. Codex names each file relative
/// to the run's directory, so the `SKILL.md` found there settles one name and
/// the other, with no file there, is its directory's.
#[test]
fn codex_reads_the_name_of_a_skill_md_the_run_directory_holds() {
    let project = Project::new("codex-disk");
    project.skill(".agents/skills", "ledger-fmt", "ledger-format");
    let transcript = codex_command(
        "/bin/bash -lc 'cat .agents/skills/tide-dir/SKILL.md .agents/skills/ledger-fmt/SKILL.md'"
            .into(),
        &front_matter("shown-once"),
        "completed",
    );
    assert_eq!(
        project.skills_invoked("codex", &transcript),
        serde_json::json!(["tide-dir", "ledger-format"])
    );
}

/// Composed: what a later read of a skill shows completes what an earlier one
/// left open, and the skill keeps its first place.
#[test]
fn a_later_codex_read_supplies_the_name_an_earlier_one_did_not_show() {
    let project = Project::new("codex-later-read");
    let transcript = [
        codex_command(
            "cat skills/first/SKILL.md skills/second/SKILL.md".into(),
            &front_matter("shown-once"),
            "completed",
        ),
        codex_command(
            "cat skills/second/SKILL.md".into(),
            &front_matter("second-declared"),
            "completed",
        ),
    ]
    .join("\n");
    assert_eq!(
        project.skills_invoked("codex", &transcript),
        serde_json::json!(["first", "second-declared"])
    );
}

/// Composed: a skill's file is found however the shell spells its path. A
/// Windows path names its directory after a backslash, and a quoted absolute
/// path is read where it points, whatever the run's directory.
#[test]
fn a_codex_skill_path_is_read_with_backslashes_or_quotes() {
    let project = Project::new("codex-path-spellings");
    project.skill("elsewhere/skills", "quoted", "quoted-on-disk");
    let quoted = project
        .create_skill_dir("elsewhere/skills", "quoted")
        .join("SKILL.md");
    let transcript = [
        codex_command(
            r"Get-Content C:\Users\dev\.codex\skills\win-skill\SKILL.md".into(),
            &front_matter("win-declared"),
            "completed",
        ),
        codex_command(
            format!("(cat '{}')|head -99", quoted.display()).into(),
            &format!("{}{}", front_matter("one"), front_matter("two")),
            "completed",
        ),
    ]
    .join("\n");
    assert_eq!(
        project.skills_invoked("codex", &transcript),
        serde_json::json!(["win-declared", "quoted-on-disk"])
    );
}

/// Composed: only a completed command whose output shows a skill's front
/// matter read that skill. One that mentions, removes or fails to read the
/// file, shows only its tail, carries no command line, or names no one
/// skill's file (a glob or shell expansion for its directory, a `SKILL.md`
/// under no named directory, another file name ending the same way), did not.
/// Each such command shows a name of its own, so one wrongly taken for a read
/// would be reported under it.
#[test]
fn a_codex_command_that_did_not_read_one_skills_file_is_not_reported() {
    let transcript = [
        codex_command(
            "echo skills/mentioned/SKILL.md".into(),
            "skills/mentioned/SKILL.md\n",
            "completed",
        ),
        codex_command("rm skills/removed/SKILL.md".into(), "", "completed"),
        codex_command(
            "cat skills/failed/SKILL.md".into(),
            &front_matter("from-a-failed-command"),
            "failed",
        ),
        codex_command(
            "cat .agents/skills/*/SKILL.md ./SKILL.md ../SKILL.md".into(),
            &front_matter("from-no-one-directory"),
            "completed",
        ),
        codex_command(
            "cat \"$CODEX_HOME/skills/$name/SKILL.md\" /SKILL.md SKILL.md".into(),
            &front_matter("from-a-shell-expansion"),
            "completed",
        ),
        codex_command(
            "cat skills/backup/SKILL.md.bak skills/other/NOTSKILL.md skills/doc/README.md".into(),
            &front_matter("from-another-file"),
            "completed",
        ),
        codex_command(
            "sed -n '9,20p' skills/tail-only/SKILL.md".into(),
            "body\n---\nrule\n",
            "completed",
        ),
        codex_command(
            serde_json::json!(["cat", "skills/argv/SKILL.md"]),
            &front_matter("from-no-command-line"),
            "completed",
        ),
        codex_command(
            "cat skills/read/SKILL.md".into(),
            &front_matter("shown"),
            "completed",
        ),
    ]
    .join("\n");
    let project = Project::new("codex-not-a-read");
    assert_eq!(
        project.skills_invoked("codex", &transcript),
        serde_json::json!(["shown"])
    );
}

/// A run stopped at its timeout keeps what its transcript had shown: the
/// harness wrote one whole record of its recording and part of the next,
/// then hung. Codex's is the first skill read. Claude Code's is the first
/// `Skill` call, which counts before the result that answers it arrives, under
/// the directory name since nothing yet says where the skill lives.
#[test]
fn a_timed_out_run_reports_the_skills_its_partial_transcript_shows() {
    let record = |recording: &'static str, needles: [&str; 2]| {
        recording
            .lines()
            .find(|line| needles.iter().all(|needle| line.contains(needle)))
            .expect("the recording holds the record")
    };
    for (harness, record, expected) in [
        (
            "codex",
            record(CODEX_SKILLS, ["item.completed", "command_execution"]),
            serde_json::json!(["tide-table", "ledger-fmt"]),
        ),
        (
            "claude-code",
            record(
                CLAUDE_SKILLS,
                ["\"type\":\"assistant\"", "\"skill\":\"tide-dir\""],
            ),
            serde_json::json!(["tide-dir"]),
        ),
    ] {
        let project = Project::new(&format!("{harness}-timeout"));
        let transcript = format!("{record}\n{record}\n");
        let first_write = (record.len() + 1 + record.len() / 2).to_string();
        for path in BOTH_PATHS {
            let (ended_ok, result) = project.run(
                harness,
                Some(&transcript),
                path,
                &["--timeout", "1"],
                &[
                    ("MOCK_STREAM_CHUNK_BYTES", first_write.as_str()),
                    ("MOCK_STREAM_DELAY_MS", "30000"),
                ],
            );
            assert!(!ended_ok, "{harness} {path:?}: {result}");
            assert_eq!(result["status"], "timeout", "{harness} {path:?}: {result}");
            assert!(
                !result["stdout"].as_str().unwrap().ends_with('\n'),
                "{harness} {path:?}: the capture ends inside a record: {result}"
            );
            assert_eq!(result["skills_invoked"], expected, "{harness} {path:?}");
        }
    }
}

/// Qwen Code and OpenCode name the skill by the `name` it declares, and
/// Cursor's read shows that name: each live recording of a turn that asked
/// what the skill answers reports it, though no `SKILL.md` is here to read.
#[test]
fn qwen_opencode_and_cursor_report_the_skill_their_live_recording_invoked() {
    let project = Project::new("live-invoked");
    for (harness, invoked, _) in LIVE_SKILL_CASES {
        assert_eq!(
            project.skills_invoked(harness, invoked),
            serde_json::json!([LIVE_SKILL_NAME]),
            "{harness}"
        );
    }
}

/// A live recording with one field of its skill load changed, so the rest of
/// every line stays what the real CLI wrote.
fn edited(recording: &str, from: &str, to: &str) -> String {
    assert!(recording.contains(from), "the recording holds {from}");
    recording.replace(from, to)
}

/// Composed from each live recording by changing only its skill load: one
/// the harness failed or had not finished, of another tool, naming no skill,
/// or a read of another file or of no front matter loaded no skill, so the
/// run reports `[]` though it asked what the skill answers.
#[test]
fn a_skill_load_that_failed_or_shows_no_skill_is_not_reported() {
    let project = Project::new("live-rejected");
    for (harness, transcript) in [
        (
            "qwen",
            edited(
                QWEN_SKILL,
                r#""tool_use_id":"call_Pfn8YhYfglrOjpmby5ezvd1z","is_error":false"#,
                r#""tool_use_id":"call_Pfn8YhYfglrOjpmby5ezvd1z","is_error":true"#,
            ),
        ),
        (
            "qwen",
            edited(
                QWEN_SKILL,
                r#""name":"skill","input":{"skill":"oh-live-tide-table"}"#,
                r#""name":"Skill","input":{"skill":"oh-live-tide-table"}"#,
            ),
        ),
        (
            "opencode",
            edited(
                OPENCODE_SKILL,
                r#""tool":"skill","callID":"toolu_01Gg2FAHkPEnhPGTVLfuxnef","state":{"status":"completed""#,
                r#""tool":"skill","callID":"toolu_01Gg2FAHkPEnhPGTVLfuxnef","state":{"status":"error""#,
            ),
        ),
        (
            "opencode",
            edited(
                OPENCODE_SKILL,
                r#""tool":"skill","callID":"toolu_01Gg2FAHkPEnhPGTVLfuxnef","state":{"status":"completed""#,
                r#""tool":"skill","callID":"toolu_01Gg2FAHkPEnhPGTVLfuxnef","state":{"status":"running""#,
            ),
        ),
        (
            "opencode",
            edited(
                OPENCODE_SKILL,
                r#""state":{"status":"completed","input":{"name":"oh-live-tide-table"}"#,
                r#""state":{"status":"completed","input":{"name":" "}"#,
            ),
        ),
        (
            "cursor",
            edited(
                CURSOR_SKILL,
                r#""result":{"success":{"content""#,
                r#""result":{"error":{"content""#,
            ),
        ),
        (
            "cursor",
            edited(
                CURSOR_SKILL,
                "oh-live-tide-dir/SKILL.md",
                "oh-live-tide-dir/NOTES.md",
            ),
        ),
        (
            "cursor",
            edited(
                CURSOR_SKILL,
                r#""content":"---\nname: oh-live-tide-table"#,
                r##""content":"# no front matter\nname: oh-live-tide-table"##,
            ),
        ),
    ] {
        assert_eq!(
            project.skills_invoked(harness, &transcript),
            serde_json::json!([]),
            "{harness}"
        );
    }
}

/// Composed from OpenCode's live recording with the directory its skill part
/// names removed: the skill it loaded by name is still reported.
#[test]
fn an_opencode_skill_part_naming_no_directory_still_reports_its_skill() {
    let transcript = edited(
        OPENCODE_SKILL,
        r#""dir":"/oneharness-fixture/project/.opencode/skills/oh-live-tide-dir","#,
        "",
    );
    assert_eq!(
        Project::new("opencode-no-dir").skills_invoked("opencode", &transcript),
        serde_json::json!([LIVE_SKILL_NAME])
    );
}

/// A transcript oneharness read, of a turn that used tools and no skill, is
/// an empty list, never `null`. The live recordings' control turns ran in the
/// project holding the skill.
#[test]
fn a_transcript_with_no_skill_invocation_reports_an_empty_list() {
    let project = Project::new("none-invoked");
    let recorded = LIVE_SKILL_CASES.map(|(harness, _, not_invoked)| (harness, not_invoked));
    let cases = [
        ("claude-code", CLAUDE_NO_SKILL),
        ("codex", CODEX_NO_SKILL),
        ("qwen", QWEN_TURN),
    ];
    for (harness, transcript) in cases.into_iter().chain(recorded) {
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
    for harness in ["claude-code", "codex", "qwen", "opencode", "cursor"] {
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

/// Output that is no transcript, such as a stream cut to text that is no
/// JSON, says nothing about skills either: `null` for each harness whose
/// recognizer the live skill case proved, never a misleading empty list.
#[test]
fn an_unreadable_stream_reports_null() {
    let project = Project::new("unreadable");
    for (harness, _, _) in LIVE_SKILL_CASES {
        for path in BOTH_PATHS {
            let result = project.result(harness, Some("oh-live-tide-table\nnot a record\n"), path);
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

/// Goose declares no skill-invocation shape, yet reads a content-block
/// transcript (`events_source` is set). Replaying Qwen Code's invoking
/// recording through it, the field is `null`, never a list guessed from
/// another harness's shape.
#[test]
fn a_harness_with_a_transcript_and_no_recognized_skill_shape_reports_null() {
    let project = Project::new("goose");
    for path in BOTH_PATHS {
        let result = project.result("goose", Some(QWEN_SKILL), path);
        assert!(result["events_source"].is_string(), "{path:?}: {result}");
        assert!(
            result.as_object().unwrap().contains_key("skills_invoked")
                && result["skills_invoked"].is_null(),
            "{path:?}: {result}"
        );
    }
}
