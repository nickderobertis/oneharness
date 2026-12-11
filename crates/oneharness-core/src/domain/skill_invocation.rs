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
//! - **Qwen Code** (0.28.4): a call of its `skill` tool whose `input.skill` is
//!   the `name` the skill's front matter declares, answered by a non-error
//!   result.
//! - **OpenCode** (1.19.6): a `completed` part of its `skill` tool whose
//!   `input.name` is the declared `name`, its `metadata.dir` the skill's
//!   directory.
//! - **Cursor** (cursor-agent 2026.11.22-e9042b2): a completed `readToolCall`
//!   of a skill's `<dir>/SKILL.md`, whose content shows that file's front
//!   matter.
//!
//! Claude Code and Codex identify a skill by its directory, Qwen Code and
//! OpenCode by its declared name, and Cursor's read shows both. So an
//! invocation carries every fact the transcript does give, and the caller
//! settles the name (`io::skill_invocation`).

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
    /// A call of the harness's own `skill` tool naming the skill by its
    /// declared name, in content blocks (Qwen Code).
    SkillToolCallByName,
    /// A completed part of the harness's own `skill` tool naming the skill by
    /// its declared name (OpenCode).
    SkillToolPart,
    /// A completed read of the skill's `SKILL.md` whose content shows its
    /// front matter (Cursor).
    SkillFileRead,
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
        SkillInvocationShape::SkillToolCall => skill_tool_calls(stdout, SkillTool::CLAUDE_CODE),
        SkillInvocationShape::SkillFileShown => skill_files_shown(events),
        SkillInvocationShape::SkillToolCallByName => skill_tool_calls(stdout, SkillTool::QWEN_CODE),
        SkillInvocationShape::SkillToolPart => skill_tool_parts(stdout),
        SkillInvocationShape::SkillFileRead => skill_files_read(stdout),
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
    let mut block: Vec<&'a str> = Vec::new();
    for line in lines {
        if line.trim_end() == "---" {
            let (at, value) = block
                .iter()
                .enumerate()
                .find_map(|(at, line)| Some((at, name_key(line)?)))?;
            return string_value(value, &block[at + 1..]);
        }
        block.push(line);
    }
    None
}

/// What follows the colon of a line that opens a top-level `name` key, plain
/// or quoted.
fn name_key<'a>(line: &&'a str) -> Option<&'a str> {
    let after = ["name", "\"name\"", "'name'"]
        .iter()
        .find_map(|key| line.strip_prefix(key))?;
    let value = after.trim_start_matches([' ', '\t']).strip_prefix(':')?;
    (value.is_empty() || value.starts_with([' ', '\t'])).then_some(value)
}

/// The tags that make YAML read a scalar as a string whatever it looks like.
const STRING_TAGS: [&str; 2] = ["!!str", "!<tag:yaml.org,2002:str>"];

/// The string a top-level key's value is, when YAML reads it as one, exactly
/// as YAML decodes it: a plain, single- or double-quoted scalar, folded over
/// the lines it spans, or a literal or folded block scalar. `first` is the
/// rest of the key's line and `following` the block's lines after it, where
/// the value may also begin. `None` for an empty string and for any value
/// YAML reads otherwise (a null, boolean, number, collection or alias), and
/// the skill keeps its directory's name.
fn string_value<'a>(first: &'a str, following: &[&'a str]) -> Option<String> {
    let mut rest = first.trim();
    let mut following = following.iter().copied();
    let mut tagged_string = false;
    loop {
        let (word, after) = rest.split_once([' ', '\t']).unwrap_or((rest, ""));
        if rest.is_empty() || rest.starts_with('#') {
            let line = following.by_ref().find(|line| {
                let line = line.trim();
                !(line.is_empty() || line.starts_with('#'))
            })?;
            if !line.starts_with([' ', '\t']) {
                return None;
            }
            rest = line.trim();
        } else if word.len() > 1 && word.starts_with('&') {
            rest = after.trim_start();
        } else if STRING_TAGS.contains(&word) {
            tagged_string = true;
            rest = after.trim_start();
        } else {
            break;
        }
    }
    let name = match rest.chars().next()? {
        quote @ ('"' | '\'') => quoted_scalar(&rest[1..], following, quote)?,
        style @ ('|' | '>') => block_scalar(&rest[1..], following, style == '>')?,
        _ => {
            let plain = plain_scalar(rest, following)?;
            if !tagged_string && is_yaml_non_string(&plain) {
                return None;
            }
            plain
        }
    };
    (!name.is_empty()).then_some(name)
}

/// `breaks` blank lines between two lines of a flow scalar, as YAML folds
/// them: a lone line break is a space, and each blank line a line feed.
fn push_fold(scalar: &mut String, breaks: usize) {
    if breaks == 0 {
        scalar.push(' ');
    } else {
        scalar.push_str(&"\n".repeat(breaks));
    }
}

/// A YAML plain scalar opening with `first` and continuing over each indented
/// line of `following`, up to a ` #` comment. `None` when it opens as a
/// collection, block scalar, alias or tag, or holds a mapping's `: `.
fn plain_scalar<'a>(first: &'a str, following: impl Iterator<Item = &'a str>) -> Option<String> {
    let opens_an_entry = ["-", "?", ":"].iter().any(|indicator| {
        first
            .strip_prefix(indicator)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with([' ', '\t']))
    });
    if opens_an_entry
        || first.starts_with([
            '[', ']', '{', '}', ',', '|', '>', '&', '*', '!', '%', '@', '`', '#',
        ])
    {
        return None;
    }
    let continued =
        following.take_while(|line| line.starts_with([' ', '\t']) || line.trim().is_empty());
    let mut scalar = String::new();
    let mut breaks = 0;
    for line in std::iter::once(first).chain(continued) {
        let line = line.trim();
        if line.is_empty() {
            breaks += 1;
            continue;
        }
        if line.starts_with('#') {
            break;
        }
        let comment = line
            .match_indices('#')
            .map(|(at, _)| at)
            .find(|at| line[..*at].ends_with([' ', '\t']));
        let text = comment.map_or(line, |at| line[..at].trim_end());
        if text.contains(": ") || text.contains(":\t") || text.ends_with(':') {
            return None;
        }
        if !scalar.is_empty() {
            push_fold(&mut scalar, breaks);
        }
        scalar.push_str(text);
        breaks = 0;
        if comment.is_some() {
            break;
        }
    }
    Some(scalar)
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
/// read: `first` is the rest of that line, and the scalar may run on over
/// the lines of `following`, folded. `None` when it never closes, holds
/// an escape YAML does not define, or is followed by anything but a comment.
fn quoted_scalar<'a>(
    first: &'a str,
    mut following: impl Iterator<Item = &'a str>,
    quote: char,
) -> Option<String> {
    let mut contents = String::new();
    let mut line = first;
    loop {
        match quoted_line(line, quote, &mut contents)? {
            QuotedLine::Closed(after) => {
                let after = after.trim_start();
                return (after.is_empty() || after.starts_with('#')).then_some(contents);
            }
            QuotedLine::Open { escaped_break } => {
                let mut breaks = 0;
                line = loop {
                    let next = following.next()?;
                    if !next.trim().is_empty() {
                        break next.trim_start();
                    }
                    breaks += 1;
                };
                if escaped_break {
                    contents.push_str(&"\n".repeat(breaks));
                } else {
                    push_fold(&mut contents, breaks);
                }
            }
        }
    }
}

/// How one line of a quoted scalar ended.
enum QuotedLine<'a> {
    /// At the closing quote, with the text after it.
    Closed(&'a str),
    /// Still open; a double-quoted line ending in `\` escapes its line break.
    Open { escaped_break: bool },
}

/// Decodes one `line` of a quoted scalar into `contents`. A single-quoted
/// scalar spells a quote as two; a double-quoted one uses YAML's backslash
/// escapes. A line left open loses its trailing white space, as YAML folds it.
/// `None` for an escape YAML does not define.
fn quoted_line<'a>(line: &'a str, quote: char, contents: &mut String) -> Option<QuotedLine<'a>> {
    let mut kept = contents.len();
    let mut chars = line.char_indices();
    while let Some((at, c)) = chars.next() {
        if c == quote {
            let after = &line[at + c.len_utf8()..];
            if quote == '\'' && after.starts_with('\'') {
                chars.next();
                contents.push('\'');
                kept = contents.len();
                continue;
            }
            return Some(QuotedLine::Closed(after));
        }
        if c != '\\' || quote == '\'' {
            contents.push(c);
            if !matches!(c, ' ' | '\t') {
                kept = contents.len();
            }
            continue;
        }
        let Some((_, escape)) = chars.next() else {
            return Some(QuotedLine::Open {
                escaped_break: true,
            });
        };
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
        kept = contents.len();
    }
    contents.truncate(kept);
    Some(QuotedLine::Open {
        escaped_break: false,
    })
}

/// A YAML block scalar, literal (`|`) or `folded` (`>`), whose indicator was
/// just read: `header` is the rest of that line (an indentation digit, a
/// chomping `+` or `-`, a comment) and the content is the lines of `following`
/// indented under the key. Chomping decides the line feeds it ends with: none
/// for `-`, every one written for `+`, else one. `None` for a header YAML
/// does not define.
fn block_scalar<'a>(
    header: &str,
    following: impl Iterator<Item = &'a str>,
    folded: bool,
) -> Option<String> {
    let mut chomp = None;
    let mut indent = None;
    let mut rest = header;
    while let Some(c) = rest.chars().next().filter(|c| !c.is_whitespace()) {
        match c {
            '+' | '-' if chomp.is_none() => chomp = Some(c),
            '1'..='9' if indent.is_none() => indent = c.to_digit(10).map(|n| n as usize),
            _ => return None,
        }
        rest = &rest[c.len_utf8()..];
    }
    if !(rest.trim_start().is_empty() || rest.trim_start().starts_with('#')) {
        return None;
    }

    let mut lines: Vec<&str> = Vec::new();
    for line in following {
        let blank = line.trim().is_empty();
        let spaces = line.len() - line.trim_start_matches(' ').len();
        let width = match indent {
            Some(width) => width,
            None if blank => {
                lines.push("");
                continue;
            }
            // The first line with text sets the indentation.
            None => *indent.insert(spaces),
        };
        if spaces >= width && width > 0 {
            lines.push(&line[width..]);
        } else if blank {
            lines.push("");
        } else {
            break;
        }
    }
    let trailing = lines
        .iter()
        .rev()
        .take_while(|line| line.is_empty())
        .count();
    let body = &lines[..lines.len() - trailing];
    let mut scalar = if folded {
        folded_lines(body)
    } else {
        body.join("\n")
    };
    let final_breaks = match chomp {
        Some('-') => 0,
        Some(_) => trailing + usize::from(!body.is_empty()),
        None => usize::from(!body.is_empty()),
    };
    scalar.push_str(&"\n".repeat(final_breaks));
    Some(scalar)
}

/// The lines of a folded block scalar joined as YAML folds them: a line break
/// between two lines of text is a space and each blank line between them a
/// line feed, while a line indented further keeps every break around it.
fn folded_lines(body: &[&str]) -> String {
    let further_indented = |line: &str| line.starts_with([' ', '\t']);
    let mut scalar = String::new();
    let mut previous: Option<&str> = None;
    let mut breaks = 0;
    for line in body {
        if line.is_empty() {
            breaks += 1;
            continue;
        }
        match previous {
            None => scalar.push_str(&"\n".repeat(breaks)),
            Some(previous) if further_indented(previous) || further_indented(line) => {
                scalar.push_str(&"\n".repeat(breaks + 1));
            }
            Some(_) => push_fold(&mut scalar, breaks),
        }
        scalar.push_str(line);
        previous = Some(line);
        breaks = 0;
    }
    scalar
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

/// How one harness's content-block `skill` tool names what it loads.
#[derive(Clone, Copy)]
struct SkillTool {
    /// The tool's name in a `tool_use` block.
    name: &'static str,
    /// Whether `input.skill` is the declared `name` (else the directory's).
    names_declared: bool,
    /// Whether a loaded-skill message after the result gives its directory.
    states_base_directory: bool,
}

impl SkillTool {
    const CLAUDE_CODE: Self = Self {
        name: "Skill",
        names_declared: false,
        states_base_directory: true,
    };
    const QWEN_CODE: Self = Self {
        name: "skill",
        names_declared: true,
        states_base_directory: false,
    };
}

/// Claude Code's and Qwen Code's shape. A call counts once its tool block is
/// seen and is dropped again if the result that answers it is an error (an
/// unknown skill). Claude Code's base directory is the one the loaded-skill
/// message after a call's result opens with, which is where the CLI puts it.
fn skill_tool_calls(stdout: &str, tool: SkillTool) -> Vec<SkillInvocation> {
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
                Some("tool_use") if text("name") == Some(tool.name) => {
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
                                declared_name: tool.names_declared.then(|| skill.to_string()),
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
                Some("text") if tool.states_base_directory => {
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

/// The string `value` holds under `key`, if any.
fn text<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    value.get(key).and_then(Value::as_str)
}

/// OpenCode's shape: each `skill` tool part whose state is `completed`, naming
/// the skill by the declared `name` in its input; its `metadata.dir`, when a
/// string, is the directory holding the skill's `SKILL.md`. A part still
/// running or ended in an error loaded nothing.
fn skill_tool_parts(stdout: &str) -> Vec<SkillInvocation> {
    stdout
        .lines()
        .filter(|line| line.contains("\"skill\""))
        .filter_map(|line| serde_json::from_str::<Value>(line.trim()).ok())
        .filter_map(|value| {
            let part = value.get("part")?;
            if text(part, "type") != Some("tool") || text(part, "tool") != Some("skill") {
                return None;
            }
            let state = part.get("state")?;
            if text(state, "status") != Some("completed") {
                return None;
            }
            let name = state
                .get("input")
                .and_then(|input| text(input, "name"))
                .filter(|name| !name.trim().is_empty())?;
            let dir = state
                .get("metadata")
                .and_then(|metadata| text(metadata, "dir"))
                .map(|dir| dir.trim_end_matches(['/', '\\']))
                .filter(|dir| !dir.is_empty());
            Some(SkillInvocation {
                identified_as: name.to_string(),
                declared_name: Some(name.to_string()),
                skill_md: dir.map(|dir| format!("{dir}/{SKILL_FILE}")),
            })
        })
        .collect()
}

/// Cursor's shape: each completed `readToolCall` of a `<dir>/SKILL.md` whose
/// successful content opens with front matter declaring a `name`. A read that
/// failed, or that started past the file's head, does not show the skill
/// loaded and is left out.
fn skill_files_read(stdout: &str) -> Vec<SkillInvocation> {
    stdout
        .lines()
        .filter(|line| line.contains("\"readToolCall\""))
        .filter_map(|line| serde_json::from_str::<Value>(line.trim()).ok())
        .filter_map(|value| {
            if text(&value, "type") != Some("tool_call")
                || text(&value, "subtype") != Some("completed")
            {
                return None;
            }
            let read = value.get("tool_call")?.get("readToolCall")?;
            let path = read.get("args").and_then(|args| text(args, "path"))?;
            let content = read
                .get("result")
                .and_then(|result| result.get("success"))
                .and_then(|success| text(success, "content"))?;
            let mut skill = skill_file_at(path)?;
            skill.declared_name = Some(declared_name(content)?);
            Some(skill)
        })
        .collect()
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
        .filter_map(skill_file_at)
        .collect()
}

/// The skill whose `SKILL.md` is at `path`, identified by the directory
/// holding it. `None` for any other file, and for a directory that is a glob
/// or a shell expansion, which names no one skill.
fn skill_file_at(path: &str) -> Option<SkillInvocation> {
    let dir = path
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
        skill_md: Some(path.to_string()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::events::extract_events;
    use crate::domain::report::OutputFormat;

    const CLAUDE: &str = include_str!("../../../../tests/fixtures/claude-skill-invocations.jsonl");
    const CODEX: &str = include_str!("../../../../tests/fixtures/codex-skill-invocations.jsonl");
    const QWEN: [&str; 2] = [
        include_str!("../../../../tests/fixtures/qwen-skill-invoked.jsonl"),
        include_str!("../../../../tests/fixtures/qwen-skill-not-invoked.jsonl"),
    ];
    const OPENCODE: [&str; 2] = [
        include_str!("../../../../tests/fixtures/opencode-skill-invoked.jsonl"),
        include_str!("../../../../tests/fixtures/opencode-skill-not-invoked.jsonl"),
    ];
    const CURSOR: [&str; 2] = [
        include_str!("../../../../tests/fixtures/cursor-skill-invoked.jsonl"),
        include_str!("../../../../tests/fixtures/cursor-skill-not-invoked.jsonl"),
    ];
    /// Where the live skill case's project was, as the fixtures spell it.
    const RECORDED_SKILL: &str = "/oneharness-fixture/project";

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

    fn recorded(shape: SkillInvocationShape, transcript: &str) -> Vec<SkillInvocation> {
        invocations(shape, transcript, &[])
    }

    /// The live skill case's invoking turn names the skill by the `name` its
    /// front matter declares; its control turn invokes nothing.
    #[test]
    fn a_qwen_code_skill_tool_call_names_the_declared_skill() {
        let [invoked, not_invoked] = QWEN;
        let shape = SkillInvocationShape::SkillToolCallByName;
        assert_eq!(
            recorded(shape, invoked),
            [SkillInvocation {
                identified_as: "oh-live-tide-table".into(),
                declared_name: Some("oh-live-tide-table".into()),
                skill_md: None,
            }]
        );
        assert_eq!(recorded(shape, not_invoked), []);
    }

    /// Composed in Qwen Code's recorded shape: a call answered by an error
    /// loaded nothing, and Claude Code's `Skill` tool is not Qwen Code's.
    #[test]
    fn a_qwen_code_skill_call_answered_by_an_error_or_of_another_tool_is_none() {
        let line = |role: &str, block: serde_json::Value| {
            serde_json::json!({"type": role, "message": {"role": role, "content": [block]}})
                .to_string()
        };
        let transcript = [
            line(
                "assistant",
                serde_json::json!({"type": "tool_use", "id": "call_bad", "name": "skill", "input": {"skill": "no-such-skill"}}),
            ),
            line(
                "user",
                serde_json::json!({"type": "tool_result", "tool_use_id": "call_bad", "is_error": true, "content": "Skill \"no-such-skill\" not found"}),
            ),
            line(
                "assistant",
                serde_json::json!({"type": "tool_use", "id": "call_claude", "name": "Skill", "input": {"skill": "claude-cased"}}),
            ),
            line(
                "user",
                serde_json::json!({"type": "text", "text": format!("{BASE_DIRECTORY_PREFIX}/skills/claude-cased")}),
            ),
        ]
        .join("\n");
        assert_eq!(
            recorded(SkillInvocationShape::SkillToolCallByName, &transcript),
            []
        );
    }

    /// The live skill case's invoking turn loads the skill by its declared
    /// name and says which directory it came from; its control turn invokes
    /// nothing.
    #[test]
    fn an_opencode_skill_tool_part_names_the_declared_skill_and_its_directory() {
        let [invoked, not_invoked] = OPENCODE;
        let shape = SkillInvocationShape::SkillToolPart;
        assert_eq!(
            recorded(shape, invoked),
            [SkillInvocation {
                identified_as: "oh-live-tide-table".into(),
                declared_name: Some("oh-live-tide-table".into()),
                skill_md: Some(format!(
                    "{RECORDED_SKILL}/.opencode/skills/oh-live-tide-dir/SKILL.md"
                )),
            }]
        );
        assert_eq!(recorded(shape, not_invoked), []);
    }

    /// Composed from the recorded part: one still running, one ended in an
    /// error and one of another tool loaded nothing; one with no directory is
    /// still the skill it names.
    #[test]
    fn only_a_completed_opencode_skill_part_naming_a_skill_is_an_invocation() {
        let [invoked, _] = OPENCODE;
        let recorded_part = invoked
            .lines()
            .find(|line| line.contains("\"tool\":\"skill\""))
            .unwrap();
        let edited = |edit: &dyn Fn(&mut serde_json::Value)| {
            let mut value: serde_json::Value = serde_json::from_str(recorded_part).unwrap();
            edit(&mut value);
            value.to_string()
        };
        let transcript = [
            edited(&|v| v["part"]["state"]["status"] = "running".into()),
            edited(&|v| v["part"]["state"]["status"] = "error".into()),
            edited(&|v| v["part"]["tool"] = "bash".into()),
            edited(&|v| v["part"]["state"]["input"]["name"] = " ".into()),
            edited(&|v| {
                v["part"]["state"]["input"]["name"] = "no-dir".into();
                v["part"]["state"]["metadata"] = serde_json::json!({});
            }),
        ]
        .join("\n");
        assert_eq!(
            recorded(SkillInvocationShape::SkillToolPart, &transcript),
            [SkillInvocation {
                identified_as: "no-dir".into(),
                declared_name: Some("no-dir".into()),
                skill_md: None,
            }]
        );
    }

    /// The live skill case's invoking turn reads the skill's `SKILL.md`, whose
    /// content shows the name it declares; its control turn invokes nothing.
    #[test]
    fn a_cursor_read_of_a_skill_md_names_its_directory_and_declared_skill() {
        let [invoked, not_invoked] = CURSOR;
        let shape = SkillInvocationShape::SkillFileRead;
        assert_eq!(
            recorded(shape, invoked),
            [SkillInvocation {
                identified_as: "oh-live-tide-dir".into(),
                declared_name: Some("oh-live-tide-table".into()),
                skill_md: Some(format!(
                    "{RECORDED_SKILL}/.cursor/skills/oh-live-tide-dir/SKILL.md"
                )),
            }]
        );
        assert_eq!(recorded(shape, not_invoked), []);
    }

    /// Composed from the recorded read: its `started` record, a read that
    /// failed, a read of another file and a read past the front matter show
    /// no skill loaded.
    #[test]
    fn only_a_completed_cursor_read_showing_front_matter_is_an_invocation() {
        let [invoked, _] = CURSOR;
        let read = |subtype: &str| {
            invoked
                .lines()
                .find(|line| {
                    line.contains("\"readToolCall\"")
                        && line.contains(&format!("\"subtype\":\"{subtype}\""))
                })
                .unwrap()
        };
        let edited = |edit: &dyn Fn(&mut serde_json::Value)| {
            let mut value: serde_json::Value = serde_json::from_str(read("completed")).unwrap();
            edit(&mut value);
            value.to_string()
        };
        let transcript = [
            read("started").to_string(),
            edited(&|v| {
                v["tool_call"]["readToolCall"]["result"] =
                    serde_json::json!({"error": {"error": "File not found"}});
            }),
            edited(&|v| {
                v["tool_call"]["readToolCall"]["args"]["path"] =
                    "/oneharness-fixture/project/README.md".into();
            }),
            edited(&|v| {
                v["tool_call"]["readToolCall"]["result"]["success"]["content"] =
                    "The high tide at Marrow Cove is at 04:17.\n".into();
            }),
        ]
        .join("\n");
        assert_eq!(
            recorded(SkillInvocationShape::SkillFileRead, &transcript),
            []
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
            ("---\nname: \"next\\Nline\"\n---\n", Some("next\u{85}line")),
            (
                "---\nname: 'it''s \\u002d raw'\n---\n",
                Some("it's \\u002d raw"),
            ),
            ("---\nname: \"tab\\there\"\n---\n", Some("tab\there")),
            (
                "---\nname: \"\\0\\a\\b\\n\\v\\f\\r\\e\"\n---\n",
                Some("\0\u{7}\u{8}\n\u{b}\u{c}\r\u{1b}"),
            ),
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
            ("---\nname: key: value\n---\n", None),
            ("---\nname: # only a comment\n---\n", None),
            ("---\nname: never-closed\n", None),
            ("# heading\nname: not-front-matter\n", None),
            ("", None),
        ] {
            assert_eq!(declared_name(text).as_deref(), name, "{text:?}");
        }
    }

    /// Each style YAML writes a string in, over the lines it may span, read
    /// as the string YAML decodes it to.
    #[test]
    fn a_name_is_read_in_every_yaml_string_style() {
        for (value, name) in [
            (" tide-table", Some("tide-table")),
            ("\n  tide-table", Some("tide-table")),
            ("\n\n  # the name\n  tide-table", Some("tide-table")),
            (" tide\n  table", Some("tide table")),
            (" tide\n\n\n  table # c\n  ignored", Some("tide\n\ntable")),
            (" tide\n  # c\n  ignored", Some("tide")),
            (" tide#table", Some("tide#table")),
            (" -dash ?q :c", Some("-dash ?q :c")),
            (" tide\n  key: value", None),
            (" tide:", None),
            (" - item", None),
            ("\n  - item", None),
            (" -", None),
            (" ? key", None),
            ("\n  nested: value", None),
            ("\n# only a comment", None),
            (" *alias", None),
            (" !!str 123", Some("123")),
            (" !<tag:yaml.org,2002:str> true", Some("true")),
            (" &anchor tide-table", Some("tide-table")),
            (" &anchor !!str\n  tide-table", Some("tide-table")),
            (" !!int 7", None),
            (" !!str", None),
            (" 'tide-table'", Some("tide-table")),
            ("\n  'tide-table'", Some("tide-table")),
            (" 'tide \n  table'", Some("tide table")),
            (" 'tide\n\n  it''s\n  table'  # c", Some("tide\nit's table")),
            (" 'tide\ntable'", Some("tide table")),
            (" 'tide'#glued", Some("tide")),
            (" \"tide-table\"", Some("tide-table")),
            (" \"tide \t\n   table\"", Some("tide table")),
            (" \"tide\\t\n  table\"", Some("tide\t table")),
            (" \"tide-\\\n  table\"", Some("tide-table")),
            (" \"tide \\\n\n  table\"", Some("tide \ntable")),
            (" \"tide\n \n\n  table\"", Some("tide\n\ntable")),
            (" \"tide\n  table", None),
            (" |\n  tide-table", Some("tide-table\n")),
            (" |-\n  tide-table", Some("tide-table")),
            (" |+\n  tide-table\n", Some("tide-table\n\n")),
            (
                " |-\n  tide\n   table\n\n  end\n",
                Some("tide\n table\n\nend"),
            ),
            (" |2-\n   tide", Some(" tide")),
            (" |-2 # c\n   tide", Some(" tide")),
            (" |-\n\n  tide", Some("\ntide")),
            (" |-\n  tide\n \n  table", Some("tide\n\ntable")),
            (" |+\n", Some("\n")),
            (" |", None),
            (" |-\n\ttabbed", None),
            (" |x\n  tide", None),
            (" |--\n  tide", None),
            (" |- text\n  tide", None),
            (" >-\n  tide-table", Some("tide-table")),
            (" >\n  tide-table", Some("tide-table\n")),
            (" >+\n  tide-table\n", Some("tide-table\n\n")),
            (" >-\n  tide\n  table", Some("tide table")),
            (" >-\n  tide\n\n\n  table", Some("tide\n\ntable")),
            (" >-\n  tide\n   more\n  table", Some("tide\n more\ntable")),
            (" >-\n\n  tide", Some("\ntide")),
            (" >1-\n  tide", Some(" tide")),
        ] {
            let closed = format!("---\nname:{value}\ndescription: d\n---\nbody\n");
            assert_eq!(declared_name(&closed).as_deref(), name, "{closed:?}");
        }
        for key in ["\"name\"", "'name'", "name \t"] {
            let text = format!("---\n{key}: tide-table\n---\n");
            assert_eq!(declared_name(&text).as_deref(), Some("tide-table"));
        }
        assert_eq!(declared_name("---\nnames: tide-table\n---\n"), None);
    }

    #[test]
    fn first_use_order_keeps_each_name_once() {
        let names = ["b", "a", "b", "c", "a"].map(String::from);
        assert_eq!(in_first_use_order(names), ["b", "a", "c"]);
    }
}
