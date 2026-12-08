//! Recognizing the skills an agent invoked from a harness's transcript. Pure:
//! no I/O.
//!
//! A harness has no shared way of showing that its agent picked a skill, so
//! each recognized shape is declared per harness
//! ([`crate::domain::harness::HarnessSpec::skill_invocation`]) and sourced from
//! a transcript captured from the real CLI, never guessed:
//! - **Claude Code** (2.1.337): a `Skill` tool call whose `input.skill` is the
//!   skill's directory name, answered by a non-error result and followed by a
//!   synthetic user message opening `Base directory for this skill: <dir>`.
//! - **Codex** (codex-cli 0.159.2): a completed shell command naming a skill's
//!   `<dir>/SKILL.md`, whose output is the file it read.
//!
//! Neither harness reports the `name` a `SKILL.md` declares in its front
//! matter: both identify a skill by its directory. So an invocation carries
//! every fact the transcript does give, and the caller settles the name
//! (`io::skill_invocation`).

use serde_json::Value;

use crate::domain::events::{ActionEvent, ToolCallStatus};

/// How a harness's transcript shows its agent invoking a skill.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SkillInvocationShape {
    /// A call of the harness's own `Skill` tool (Claude Code).
    SkillToolCall,
    /// A shell command reading the skill's `SKILL.md` (Codex).
    SkillFileRead,
}

/// One skill invocation as a transcript shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillInvocation {
    /// The name the harness identified the skill by: its directory's.
    pub identified_as: String,
    /// The `name` of the skill's front matter, when the transcript shows it.
    pub declared_name: Option<String>,
    /// The skill's `SKILL.md` as the transcript spells it, when it says where
    /// the skill lives; a relative one is relative to the run's directory.
    pub skill_md: Option<String>,
}

/// The file that makes a directory a skill.
const SKILL_FILE: &str = "SKILL.md";

/// The line Claude Code opens a loaded skill's text with.
const BASE_DIRECTORY_PREFIX: &str = "Base directory for this skill: ";

/// The skills `shape` recognizes the agent invoking in a run, one entry per
/// skill the harness identified, in order of first invocation. An entry holds
/// what any of that skill's invocations showed: a harness says where a skill
/// lives only the first time it loads it. `stdout` is the harness's raw
/// transcript and `events` the events normalized from it.
#[must_use]
pub fn invocations(
    shape: SkillInvocationShape,
    stdout: &str,
    events: &[ActionEvent],
) -> Vec<SkillInvocation> {
    let seen = match shape {
        SkillInvocationShape::SkillToolCall => skill_tool_calls(stdout),
        SkillInvocationShape::SkillFileRead => skill_file_reads(events),
    };
    let mut skills: Vec<SkillInvocation> = Vec::new();
    for invocation in seen {
        match skills
            .iter_mut()
            .find(|skill| skill.identified_as == invocation.identified_as)
        {
            Some(skill) => {
                skill.declared_name = skill.declared_name.take().or(invocation.declared_name);
                skill.skill_md = skill.skill_md.take().or(invocation.skill_md);
            }
            None => skills.push(invocation),
        }
    }
    skills
}

/// The `name` a `SKILL.md`'s front matter declares: the first top-level
/// `name:` between the `---` line that opens the text and the one that closes
/// it, unquoted. `None` without front matter, a closing line, or a name.
#[must_use]
pub fn declared_name(skill_md: &str) -> Option<String> {
    let mut lines = skill_md.trim_start_matches('\u{feff}').lines();
    if lines.next()?.trim_end() != "---" {
        return None;
    }
    let mut name = None;
    for line in lines {
        if line.trim_end() == "---" {
            return name;
        }
        if name.is_none() {
            name = line.strip_prefix("name:").and_then(|value| {
                let value = value.trim();
                let value = ['"', '\'']
                    .iter()
                    .find_map(|quote| value.strip_prefix(*quote)?.strip_suffix(*quote))
                    .unwrap_or(value);
                (!value.is_empty()).then(|| value.to_string())
            });
        }
    }
    None
}

/// `names` with every repeat after a name's first use dropped.
#[must_use]
pub fn in_first_use_order(names: impl IntoIterator<Item = String>) -> Vec<String> {
    let mut seen = Vec::new();
    for name in names {
        if !seen.contains(&name) {
            seen.push(name);
        }
    }
    seen
}

/// Claude Code's shape. A call counts once its tool block is seen and is
/// dropped again if the result that answers it is an error (an unknown skill).
/// The base directory is taken from the first loaded-skill message after a
/// call's result, which is where the CLI puts it.
fn skill_tool_calls(stdout: &str) -> Vec<SkillInvocation> {
    let mut calls: Vec<(String, SkillInvocation)> = Vec::new();
    let mut awaiting_base: Option<String> = None;
    // A run streams thousands of token-delta lines; only a line that can hold
    // one of the three records is worth parsing.
    let relevant = |line: &&str| {
        ["\"tool_use\"", "\"tool_result\"", BASE_DIRECTORY_PREFIX]
            .iter()
            .any(|needle| line.contains(needle))
    };
    let records = stdout
        .lines()
        .filter(relevant)
        .filter_map(|line| serde_json::from_str::<Value>(line.trim()).ok());
    for value in records {
        let Some(blocks) = value
            .get("message")
            .and_then(|message| message.get("content"))
            .and_then(Value::as_array)
        else {
            continue;
        };
        for block in blocks {
            let text = |key: &str| block.get(key).and_then(Value::as_str);
            match text("type") {
                Some("tool_use") if text("name") == Some("Skill") => {
                    let (Some(id), Some(skill)) = (
                        text("id"),
                        block
                            .get("input")
                            .and_then(|input| input.get("skill"))
                            .and_then(Value::as_str)
                            .filter(|skill| !skill.trim().is_empty()),
                    ) else {
                        continue;
                    };
                    if calls.iter().all(|(call, _)| call != id) {
                        calls.push((
                            id.to_string(),
                            SkillInvocation {
                                identified_as: skill.to_string(),
                                declared_name: None,
                                skill_md: None,
                            },
                        ));
                    }
                }
                Some("tool_result") => {
                    let id = text("tool_use_id");
                    awaiting_base = None;
                    if block.get("is_error").and_then(Value::as_bool) == Some(true) {
                        calls.retain(|(call, _)| Some(call.as_str()) != id);
                    } else if let Some(id) = id.filter(|id| calls.iter().any(|(c, _)| c == id)) {
                        awaiting_base = Some(id.to_string());
                    }
                }
                Some("text") => {
                    let base = text("text")
                        .and_then(|text| text.strip_prefix(BASE_DIRECTORY_PREFIX))
                        .and_then(|rest| rest.lines().next())
                        .map(str::trim)
                        .filter(|base| !base.is_empty());
                    if let (Some(base), Some(id)) = (base, awaiting_base.take()) {
                        if let Some((_, call)) = calls.iter_mut().find(|(call, _)| *call == id) {
                            let base = base.trim_end_matches(['/', '\\']);
                            call.skill_md = Some(format!("{base}/{SKILL_FILE}"));
                        }
                    }
                }
                _ => {}
            }
        }
    }
    calls.into_iter().map(|(_, call)| call).collect()
}

/// Codex's shape: each `<dir>/SKILL.md` a completed command names. A command
/// that lists or edits a skill's file reads as an invocation too; telling
/// those apart would mean parsing shell, and an agent choosing a skill is what
/// touches that file in practice.
fn skill_file_reads(events: &[ActionEvent]) -> Vec<SkillInvocation> {
    let mut found = Vec::new();
    for event in events {
        if event.kind != "tool_call"
            || event.name.as_deref() != Some("command_execution")
            || event.status != Some(ToolCallStatus::Completed)
        {
            continue;
        }
        let Some(command) = event
            .input
            .as_ref()
            .and_then(|input| input.get("command"))
            .and_then(Value::as_str)
        else {
            continue;
        };
        let mut reads = skill_files_named(command);
        // One file read is the only case where the output is known to be that
        // file's text, so the only one whose front matter is attributed.
        if let [read] = reads.as_mut_slice() {
            read.declared_name = event.output.as_deref().and_then(declared_name);
        }
        found.extend(reads);
    }
    found
}

/// Each path to a skill's `SKILL.md` a shell command names, with the directory
/// holding it. A path whose directory is a glob or a shell expansion names no
/// one skill and is left out.
fn skill_files_named(command: &str) -> Vec<SkillInvocation> {
    let is_path_end = |c: char| c.is_whitespace() || "'\"`;|&()<>=,".contains(c);
    command
        .split(is_path_end)
        .filter_map(|word| {
            let dir = word
                .strip_suffix(SKILL_FILE)?
                .strip_suffix(['/', '\\'])?
                .rsplit(['/', '\\'])
                .next()?;
            let names_one_skill = !dir.is_empty()
                && dir != "."
                && dir != ".."
                && !dir.contains(['*', '?', '[', ']', '{', '}', '$']);
            names_one_skill.then(|| SkillInvocation {
                identified_as: dir.to_string(),
                declared_name: None,
                skill_md: Some(word.to_string()),
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::events::extract_events;
    use crate::domain::report::OutputFormat;

    const CLAUDE: &str = include_str!("../../../../tests/fixtures/claude-skill-invocations.jsonl");
    const CODEX: &str = include_str!("../../../../tests/fixtures/codex-skill-invocations.jsonl");

    fn codex(transcript: &str) -> Vec<SkillInvocation> {
        let events = extract_events(transcript, OutputFormat::Json)
            .unwrap()
            .events;
        invocations(SkillInvocationShape::SkillFileRead, transcript, &events)
    }

    fn claude(transcript: &str) -> Vec<SkillInvocation> {
        invocations(SkillInvocationShape::SkillToolCall, transcript, &[])
    }

    fn command(command: &str, output: &str) -> String {
        serde_json::json!({
            "type": "item.completed",
            "item": {
                "id": "item_1",
                "type": "command_execution",
                "command": command,
                "aggregated_output": output,
                "exit_code": 0,
                "status": "completed",
            },
        })
        .to_string()
    }

    /// The recording invokes tide, ledger, then tide again. The repeat says
    /// the skill "is already loaded above" and restates no base directory, so
    /// the one entry keeps what the first invocation showed.
    #[test]
    fn claude_code_skill_tool_calls_are_one_entry_per_skill_with_its_base_directory() {
        assert_eq!(
            claude(CLAUDE),
            [
                SkillInvocation {
                    identified_as: "tide-dir".into(),
                    declared_name: None,
                    skill_md: Some(
                        "/tmp/oneharness-capture.lChRi1/project/.claude/skills/tide-dir/SKILL.md"
                            .into()
                    ),
                },
                SkillInvocation {
                    identified_as: "ledger-fmt".into(),
                    declared_name: None,
                    skill_md: Some(
                        "/tmp/oneharness-capture.lChRi1/project/.claude/skills/ledger-fmt/SKILL.md"
                            .into()
                    ),
                },
            ]
        );
    }

    /// The call and its result are Claude Code 2.1.337's own records for a
    /// skill that does not exist; the envelope around each is cut to the
    /// fields read.
    #[test]
    fn a_claude_code_skill_call_answered_by_an_error_is_no_invocation() {
        let transcript = concat!(
            r#"{"type":"assistant","message":{"content":[{"type":"tool_use","id":"toolu_014iDqvSHtqSgTsYJLgukUzq","name":"Skill","input":{"skill":"no-such-skill-zz"},"caller":{"type":"direct"}}]}}"#,
            "\n",
            r#"{"type":"user","message":{"content":[{"type":"tool_result","content":"<tool_use_error>Unknown skill: no-such-skill-zz</tool_use_error>","is_error":true,"tool_use_id":"toolu_014iDqvSHtqSgTsYJLgukUzq"}]}}"#,
        );
        assert_eq!(claude(transcript), []);
    }

    /// A base directory is attributed only to the call whose result it
    /// follows, and a `Skill` block naming no skill, or carrying no id, is no
    /// call at all.
    #[test]
    fn a_base_directory_belongs_to_the_skill_call_whose_result_it_follows() {
        let line = |role: &str, block: serde_json::Value| {
            serde_json::json!({"type": role, "message": {"content": [block]}}).to_string()
        };
        let skill = |id: &str, name: &str| {
            line(
                "assistant",
                serde_json::json!({"type": "tool_use", "id": id, "name": "Skill", "input": {"skill": name}}),
            )
        };
        let result = |id: &str| {
            line(
                "user",
                serde_json::json!({"type": "tool_result", "tool_use_id": id, "content": "ok"}),
            )
        };
        let base = |dir: &str| {
            line(
                "user",
                serde_json::json!({"type": "text", "text": format!("{BASE_DIRECTORY_PREFIX}{dir}\n\n# body")}),
            )
        };
        let transcript = [
            base("/skills/stray"),
            skill("call-a", "alpha"),
            skill("call-a", "alpha"),
            skill("call-b", " "),
            line(
                "assistant",
                serde_json::json!({"type": "tool_use", "name": "Skill", "input": {"skill": "no-id"}}),
            ),
            line(
                "assistant",
                serde_json::json!({"type": "tool_use", "id": "call-c", "name": "Bash", "input": {}}),
            ),
            result("call-a"),
            result("call-c"),
            base("/skills/after-another-tool"),
            skill("call-d", "delta"),
            result("call-d"),
            base("/skills/delta/"),
            r#"{"type":"user","message":"a line holding "tool_result" that is not a record"#.into(),
            r#"{"type":"stream_event","note":"\"tool_use\""}"#.into(),
        ]
        .join("\n");
        assert_eq!(
            claude(&transcript),
            [
                SkillInvocation {
                    identified_as: "alpha".into(),
                    declared_name: None,
                    skill_md: None,
                },
                SkillInvocation {
                    identified_as: "delta".into(),
                    declared_name: None,
                    skill_md: Some("/skills/delta/SKILL.md".into()),
                },
            ]
        );
    }

    /// The recording reads both skills' files in one command, whose output is
    /// attributed to neither, then `tide-dir`'s alone, whose output is that
    /// file and shows the `name` it declares.
    #[test]
    fn codex_skill_file_reads_are_one_entry_per_skill_with_the_name_its_output_shows() {
        assert_eq!(
            codex(CODEX),
            [
                SkillInvocation {
                    identified_as: "tide-dir".into(),
                    declared_name: Some("tide-table".into()),
                    skill_md: Some(".agents/skills/tide-dir/SKILL.md".into()),
                },
                SkillInvocation {
                    identified_as: "ledger-fmt".into(),
                    declared_name: None,
                    skill_md: Some(".agents/skills/ledger-fmt/SKILL.md".into()),
                },
            ]
        );
    }

    #[test]
    fn only_a_completed_command_naming_one_skills_file_is_a_codex_invocation() {
        let failed =
            command("cat skills/failed/SKILL.md", "").replace("\"completed\"", "\"failed\"");
        let transcript = [
            command("find . -name SKILL.md", "./skills/a/SKILL.md"),
            command("cat .agents/skills/*/SKILL.md ./SKILL.md ../SKILL.md", ""),
            command("cat \"$CODEX_HOME/skills/$name/SKILL.md\" /SKILL.md", ""),
            command("cat skills/a/SKILL.md.bak skills/a/README.md", ""),
            failed,
            command(
                "sed -n '1,40p' C:\\Users\\dev\\.codex\\skills\\win-skill\\SKILL.md",
                "body",
            ),
            command(
                "(cat '/abs/skills/quoted/SKILL.md')|head",
                "no front matter",
            ),
        ]
        .join("\n");
        let found = codex(&transcript);
        assert_eq!(
            found
                .iter()
                .map(|skill| (skill.identified_as.as_str(), skill.skill_md.as_deref()))
                .collect::<Vec<_>>(),
            [
                (
                    "win-skill",
                    Some("C:\\Users\\dev\\.codex\\skills\\win-skill\\SKILL.md")
                ),
                ("quoted", Some("/abs/skills/quoted/SKILL.md")),
            ]
        );
        assert!(found.iter().all(|skill| skill.declared_name.is_none()));
    }

    #[test]
    fn a_tool_call_with_no_command_string_is_no_codex_invocation() {
        let events = extract_events(&command("cat a/SKILL.md", ""), OutputFormat::Json)
            .unwrap()
            .events
            .into_iter()
            .map(|mut event| {
                event.input = Some(serde_json::json!({"command": ["cat", "a/SKILL.md"]}));
                event
            })
            .collect::<Vec<_>>();
        assert_eq!(
            invocations(SkillInvocationShape::SkillFileRead, "", &events),
            []
        );
    }

    #[test]
    fn the_declared_name_is_the_front_matters_first_top_level_name() {
        for (text, name) in [
            (
                "---\nname: tide-table\ndescription: d\n---\nbody",
                Some("tide-table"),
            ),
            ("\u{feff}---\r\nname: \"quoted\"\r\n---\r\n", Some("quoted")),
            (
                "---\ndescription: d\nname: 'single'\nname: second\n---\n",
                Some("single"),
            ),
            ("---\nmetadata:\n  name: nested\n---\n", None),
            ("---\nname:\n---\n", None),
            ("---\nname: never-closed\n", None),
            ("# heading\nname: not-front-matter\n", None),
            ("", None),
        ] {
            assert_eq!(declared_name(text).as_deref(), name, "{text:?}");
        }
    }

    #[test]
    fn first_use_order_keeps_each_name_once() {
        let names = ["b", "a", "b", "c", "a"].map(String::from);
        assert_eq!(in_first_use_order(names), ["b", "a", "c"]);
    }
}
