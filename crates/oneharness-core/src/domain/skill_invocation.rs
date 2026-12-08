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
//!   `<dir>/SKILL.md`, whose output shows the front matter of what it read.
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
    /// A shell command naming the skill's `SKILL.md` whose output shows a
    /// skill's front matter (Codex).
    SkillFileShown,
}

/// One skill invocation as a transcript shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillInvocation {
    // llmlint: ignore-block[invalid_states_unrepresentable] Each field is a harness's own text carried verbatim from one transcript record to `io::skill_invocation`, which is its only reader: no rule holds for it beyond being non-blank, which both recognizers already require, and a path stays as the harness's shell spelled it because it may be another platform's.
    /// The name the harness identified the skill by: its directory's.
    pub identified_as: String,
    /// The `name` of the skill's front matter, when the transcript shows it.
    pub declared_name: Option<String>,
    /// The skill's `SKILL.md` as the transcript spells it, when it says where
    /// the skill lives; a relative one is relative to the run's directory.
    pub skill_md: Option<String>,
    // llmlint: ignore-end[invalid_states_unrepresentable]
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
        SkillInvocationShape::SkillFileShown => skill_files_shown(events),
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
/// it, when its value is a string. `None` without front matter, a closing
/// line, or such a name.
#[must_use]
pub fn declared_name(skill_md: &str) -> Option<String> {
    let mut lines = skill_md.trim_start_matches('\u{feff}').lines();
    if lines.next()?.trim_end() != "---" {
        return None;
    }
    front_matter_name(&mut lines)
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

/// The name a front-matter block declares, reading `lines` from just past the
/// block's opening `---` through its closing one.
fn front_matter_name<'a>(lines: &mut impl Iterator<Item = &'a str>) -> Option<String> {
    let mut name = None;
    for line in lines {
        if line.trim_end() == "---" {
            return name;
        }
        if name.is_none() {
            name = line
                .strip_prefix("name:")
                .filter(|value| value.is_empty() || value.starts_with([' ', '\t']))
                .and_then(string_scalar);
        }
    }
    None
}

/// A YAML value that is one string on one line: a quoted scalar, decoded, or
/// a plain scalar up to its ` #` comment that YAML would not read as a null,
/// boolean, number, collection, block scalar, alias or tag. Anything else
/// yields `None`, and the skill keeps its directory's name.
fn string_scalar(value: &str) -> Option<String> {
    let value = value.trim();
    let name = match value.chars().next().filter(|c| matches!(c, '"' | '\'')) {
        Some(quote) => {
            let (contents, after) = quoted_scalar(&value[1..], quote)?;
            let after = after.trim_start();
            if !(after.is_empty() || after.starts_with('#')) {
                return None;
            }
            contents
        }
        None => {
            let plain = value.split(" #").next().unwrap_or(value).trim_end();
            let not_a_string = plain
                .starts_with(['[', '{', '|', '>', '&', '*', '!', '%', '@', '`', '#'])
                || plain.contains(": ")
                || is_yaml_non_string(plain);
            if not_a_string {
                return None;
            }
            plain.to_string()
        }
    };
    (!name.is_empty() && !name.chars().any(char::is_control)).then_some(name)
}

/// Whether YAML's core schema reads the plain scalar `plain` as a null, a
/// boolean or a number (decimal, octal, hexadecimal, float, infinity or
/// not-a-number), and so not as a string.
fn is_yaml_non_string(plain: &str) -> bool {
    let lower = plain.to_ascii_lowercase();
    let unsigned = lower.strip_prefix(['+', '-']).unwrap_or(&lower);
    let radix = |prefix: &str, radix: u32| {
        lower
            .strip_prefix(prefix)
            .is_some_and(|digits| !digits.is_empty() && digits.chars().all(|c| c.is_digit(radix)))
    };
    let decimal = unsigned.starts_with(|c: char| c.is_ascii_digit() || c == '.')
        && unsigned
            .chars()
            .all(|c| c.is_ascii_digit() || matches!(c, '.' | 'e' | '+' | '-'))
        && unsigned.parse::<f64>().is_ok();
    ["null", "~", "true", "false", ".nan"].contains(&lower.as_str())
        || unsigned == ".inf"
        || radix("0o", 8)
        || radix("0x", 16)
        || decimal
}

/// The decoded contents of a YAML quoted scalar whose opening `quote` was just
/// read, and the text after its closing quote. A single-quoted scalar spells a
/// quote as two; a double-quoted one uses YAML's backslash escapes. `None`
/// when it never closes or holds an escape YAML does not define.
fn quoted_scalar(rest: &str, quote: char) -> Option<(String, &str)> {
    let mut contents = String::new();
    let mut chars = rest.char_indices();
    while let Some((at, c)) = chars.next() {
        if c == quote {
            let after = &rest[at + c.len_utf8()..];
            if quote == '\'' && after.starts_with('\'') {
                chars.next();
                contents.push('\'');
                continue;
            }
            return Some((contents, after));
        }
        if c != '\\' || quote == '\'' {
            contents.push(c);
            continue;
        }
        let (_, escape) = chars.next()?;
        let code_point = |digits: usize, chars: &mut std::str::CharIndices<'_>| {
            let hex: String = chars.by_ref().take(digits).map(|(_, c)| c).collect();
            (hex.len() == digits)
                .then(|| u32::from_str_radix(&hex, 16).ok())
                .flatten()
                .and_then(char::from_u32)
        };
        contents.push(match escape {
            '0' => '\0',
            'a' => '\u{7}',
            'b' => '\u{8}',
            't' | '\t' => '\t',
            'n' => '\n',
            'v' => '\u{b}',
            'f' => '\u{c}',
            'r' => '\r',
            'e' => '\u{1b}',
            ' ' | '"' | '/' | '\\' => escape,
            'N' => '\u{85}',
            '_' => '\u{a0}',
            'L' => '\u{2028}',
            'P' => '\u{2029}',
            'x' => code_point(2, &mut chars)?,
            'u' => code_point(4, &mut chars)?,
            'U' => code_point(8, &mut chars)?,
            _ => return None,
        });
    }
    None
}

/// The name each front-matter block in `text` declares, in order. A block
/// declaring none is not counted.
fn front_matter_names(text: &str) -> Vec<String> {
    let mut names = Vec::new();
    let mut lines = text.lines();
    while let Some(line) = lines.next() {
        if line.trim_end() == "---" {
            names.extend(front_matter_name(&mut lines));
        }
    }
    names
}

/// Claude Code's shape. A call counts once its tool block is seen and is
/// dropped again if the result that answers it is an error (an unknown skill).
/// The base directory is the one the loaded-skill message after a call's
/// result opens with, which is where the CLI puts it.
fn skill_tool_calls(stdout: &str) -> Vec<SkillInvocation> {
    let mut calls: Vec<(String, SkillInvocation)> = Vec::new();
    let mut loaded: Option<String> = None;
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
                    let skill = block
                        .get("input")
                        .and_then(|input| input.get("skill"))
                        .and_then(Value::as_str)
                        .filter(|skill| !skill.trim().is_empty());
                    if let (Some(id), Some(skill)) = (text("id"), skill) {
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
                    if block.get("is_error").and_then(Value::as_bool) == Some(true) {
                        calls.retain(|(call, _)| Some(call.as_str()) != id);
                    } else {
                        loaded = id.map(str::to_string);
                    }
                }
                Some("text") => {
                    let base = text("text")
                        .and_then(|text| text.strip_prefix(BASE_DIRECTORY_PREFIX))
                        .and_then(|rest| rest.lines().next())
                        .map(|base| base.trim().trim_end_matches(['/', '\\']))
                        .filter(|base| !base.is_empty());
                    let call = loaded
                        .take()
                        .and_then(|id| calls.iter_mut().find(|(call, _)| *call == id));
                    if let (Some(base), Some((_, call))) = (base, call) {
                        call.skill_md = Some(format!("{base}/{SKILL_FILE}"));
                    }
                }
                _ => {}
            }
        }
    }
    calls.into_iter().map(|(_, call)| call).collect()
}

/// Codex's shape: each `<dir>/SKILL.md` named by a completed command whose
/// output shows a skill's front matter. That is how an agent loading a skill
/// looks, and it stops short of proving the command read that file: telling a
/// read from a command that prints front matter and only mentions the path
/// would mean parsing shell. It does leave out a command that only lists,
/// edits or mentions the file, at the price of missing a read that skips the
/// file's head. Each name the output shows is
/// attributed to a file only when it shows one per file named, in order, as
/// `cat` of those files prints them.
fn skill_files_shown(events: &[ActionEvent]) -> Vec<SkillInvocation> {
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
        let shown = front_matter_names(event.output.as_deref().unwrap_or_default());
        if shown.is_empty() {
            continue;
        }
        let mut named = skill_files_named(command);
        if named.len() == shown.len() {
            for (skill, name) in named.iter_mut().zip(shown) {
                skill.declared_name = Some(name);
            }
        }
        found.extend(named);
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
        invocations(SkillInvocationShape::SkillFileShown, transcript, &events)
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

    /// The recording reads both skills' files in one command, whose output
    /// shows both front matters in the order named, then `tide-dir`'s alone.
    #[test]
    fn codex_skill_files_shown_are_one_entry_per_skill_with_the_name_its_output_shows() {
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
                    declared_name: Some("ledger-fmt".into()),
                    skill_md: Some(".agents/skills/ledger-fmt/SKILL.md".into()),
                },
            ]
        );
    }

    const FRONT_MATTER: &str = "---\nname: shown\ndescription: d\n---\nbody\n";

    #[test]
    fn only_a_completed_command_showing_front_matter_is_a_codex_skill_read() {
        let failed = command("cat skills/failed/SKILL.md", FRONT_MATTER)
            .replace("\"completed\"", "\"failed\"");
        let transcript = [
            command(
                "echo skills/mentioned/SKILL.md",
                "skills/mentioned/SKILL.md",
            ),
            command("rm skills/removed/SKILL.md", ""),
            command(
                "sed -n '9,20p' skills/tail-only/SKILL.md",
                "body\n---\nrule\n",
            ),
            command(
                "cat .agents/skills/*/SKILL.md ./SKILL.md ../SKILL.md",
                FRONT_MATTER,
            ),
            command(
                "cat \"$CODEX_HOME/skills/$name/SKILL.md\" /SKILL.md",
                FRONT_MATTER,
            ),
            command("cat skills/a/SKILL.md.bak skills/a/README.md", FRONT_MATTER),
            failed,
            command(
                "Get-Content C:\\Users\\dev\\.codex\\skills\\win-skill\\SKILL.md",
                FRONT_MATTER,
            ),
            command("(cat '/abs/skills/quoted/SKILL.md')|head", FRONT_MATTER),
        ]
        .join("\n");
        assert_eq!(
            codex(&transcript),
            [
                SkillInvocation {
                    identified_as: "win-skill".into(),
                    declared_name: Some("shown".into()),
                    skill_md: Some("C:\\Users\\dev\\.codex\\skills\\win-skill\\SKILL.md".into()),
                },
                SkillInvocation {
                    identified_as: "quoted".into(),
                    declared_name: Some("shown".into()),
                    skill_md: Some("/abs/skills/quoted/SKILL.md".into()),
                },
            ]
        );
    }

    /// Names are attributed only when the output shows one per file named.
    #[test]
    fn front_matter_is_attributed_only_when_the_output_shows_one_per_file() {
        let both = "---\nname: first\n---\nbody\n---\nname: second\n---\nbody\n";
        let names = |output: &str| {
            codex(&command("cat s/a/SKILL.md s/b/SKILL.md", output))
                .into_iter()
                .map(|skill| (skill.identified_as, skill.declared_name))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            names(both),
            [
                ("a".to_string(), Some("first".to_string())),
                ("b".to_string(), Some("second".to_string())),
            ]
        );
        assert_eq!(
            names(FRONT_MATTER),
            [("a".to_string(), None), ("b".to_string(), None)]
        );
    }

    #[test]
    fn a_tool_call_with_no_command_string_is_no_codex_invocation() {
        let events = extract_events(&command("cat a/SKILL.md", FRONT_MATTER), OutputFormat::Json)
            .unwrap()
            .events;
        assert_eq!(
            invocations(SkillInvocationShape::SkillFileShown, "", &events).len(),
            1
        );
        let events = events
            .into_iter()
            .map(|mut event| {
                event.input = Some(serde_json::json!({"command": ["cat", "a/SKILL.md"]}));
                event
            })
            .collect::<Vec<_>>();
        assert_eq!(
            invocations(SkillInvocationShape::SkillFileShown, "", &events),
            []
        );
    }

    #[test]
    fn the_declared_name_is_the_front_matters_first_top_level_string_name() {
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
            ("---\nname: plain # a comment\n---\n", Some("plain")),
            ("---\nname: \"quoted\" # a comment\n---\n", Some("quoted")),
            ("---\nname: \"123\"\n---\n", Some("123")),
            ("---\nname: v2-skill\n---\n", Some("v2-skill")),
            ("---\nname: 123\n---\n", None),
            ("---\nname: 1.5\n---\n", None),
            ("---\nname: -7\n---\n", None),
            ("---\nname: 6.02e+23\n---\n", None),
            ("---\nname: .5\n---\n", None),
            ("---\nname: 0x10\n---\n", None),
            ("---\nname: 0o17\n---\n", None),
            ("---\nname: -.inf\n---\n", None),
            ("---\nname: .NaN\n---\n", None),
            ("---\nname: nan\n---\n", Some("nan")),
            ("---\nname: infinity\n---\n", Some("infinity")),
            ("---\nname: 0xcafe-skill\n---\n", Some("0xcafe-skill")),
            ("---\nname: 3d-print\n---\n", Some("3d-print")),
            ("---\nname: 1.2.3\n---\n", Some("1.2.3")),
            ("---\nname: True\n---\n", None),
            ("---\nname: null\n---\n", None),
            ("---\nname: ~\n---\n", None),
            ("---\nname: \"tide\\u002dtable\"\n---\n", Some("tide-table")),
            ("---\nname: \"a\\x2Db\\U0000002Dc\"\n---\n", Some("a-b-c")),
            (
                "---\nname: \"say \\\"hi\\\" \\\\ \\/ ok\" # c\n---\n",
                Some("say \"hi\" \\ / ok"),
            ),
            (
                "---\nname: \"nb\\_sp\\ l\\L\\P\"\n---\n",
                Some("nb\u{a0}sp l\u{2028}\u{2029}"),
            ),
            ("---\nname: \"next\\Nline\"\n---\n", None),
            (
                "---\nname: 'it''s \\u002d raw'\n---\n",
                Some("it's \\u002d raw"),
            ),
            ("---\nname: \"tab\\there\"\n---\n", None),
            ("---\nname: \"\\0\\a\\b\\n\\v\\f\\r\\e\"\n---\n", None),
            ("---\nname: \"bad \\q escape\"\n---\n", None),
            ("---\nname: \"short \\u00\"\n---\n", None),
            ("---\nname: \"not hex \\uzzzz\"\n---\n", None),
            ("---\nname: \"no scalar \\UFFFFFFFF\"\n---\n", None),
            ("---\nname: \"ends in escape \\\n---\n", None),
            ("---\nname: \"quoted\" trailing\n---\n", None),
            ("---\nname: \"unterminated\n---\n", None),
            ("---\nname: \"\"\n---\n", None),
            ("---\nname:\ttabbed\n---\n", Some("tabbed")),
            ("---\nmetadata:\n  name: nested\n---\n", None),
            ("---\nname:\n---\n", None),
            ("---\nname:glued\n---\n", None),
            ("---\nname: [a, b]\n---\n", None),
            ("---\nname: {a: b}\n---\n", None),
            ("---\nname: |\n  block\n---\n", None),
            ("---\nname: key: value\n---\n", None),
            ("---\nname: # only a comment\n---\n", None),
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
