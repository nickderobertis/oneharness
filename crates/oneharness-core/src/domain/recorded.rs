//! Recorded sessions: a harness session oneharness did not launch, recorded
//! into the history store through its synced hooks (`oneharness history
//! record`). This module is pure. It reads one native hook payload into what
//! it records, and names the parts of a recorded session's lines that no
//! launched session writes. The store I/O (the lock, the session file, the
//! index) lives in `io::history`.
//!
//! A recorded session is a regular history session: each turn is the
//! `run-started` line a launched run opens with, its tool calls are `event`
//! lines, and turn end writes its closing `run` line. What marks it as
//! recorded rides inside those lines:
//!
//! - every `run-started` line carries a [`RECORDED_FIELD`] object, the
//!   [`RecordedTurn`]: the turn's source and, for an answer turn, the question
//!   tool's call id;
//! - every closing `run` line, and every index entry, carries the reserved
//!   label [`RECORDED_LABEL`].
//!
//! Readers that predate this ignore both.
//!
//! The payloads are Claude Code's and Codex's hook JSON, captured whole from
//! real sessions in `tests/fixtures/hook-payloads/`: both name the harness's
//! own `session_id` and `hook_event_name`. Codex also always sends the
//! `turn_id` that Claude Code never does, which is how a payload is told to be
//! the named harness's.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::domain::events::ActionEvent;
use crate::domain::history::HistoryPathComponent;

/// The extra key a recorded turn's `run-started` line carries. Its value is a
/// [`RecordedTurn`].
pub const RECORDED_FIELD: &str = "recorded";

/// The reserved label every recorded session's lines carry, so `history list`
/// marks the session as recorded (and `--label oneharness.recorded=hooks`
/// filters for them). [`crate::io::history::read_user_turns`] does not return
/// it among a turn's labels.
pub const RECORDED_LABEL: (&str, &str) = ("oneharness.recorded", "hooks");

/// Where a recorded turn's words came from.
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    Hash,
    Serialize,
    Deserialize,
    schemars::JsonSchema,
)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum UserTurnSource {
    /// A prompt the user typed and submitted.
    Prompt,
    /// An answer the user gave to the harness's own question tool: an option's
    /// label, or the free text typed in its place.
    Answer,
    /// Words a program other than the harness recorded for the session
    /// (`record_user_turn`), such as an answer given elsewhere.
    Recorded,
}

/// A harness's own tool call id (`tool_use_id`): never empty, so it can
/// identify the call a payload reports.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct ToolCallId(String);

impl TryFrom<String> for ToolCallId {
    type Error = String;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        if value.is_empty() {
            Err("an empty tool call id".to_string())
        } else {
            Ok(Self(value))
        }
    }
}

impl From<ToolCallId> for String {
    fn from(id: ToolCallId) -> Self {
        id.0
    }
}

impl ToolCallId {
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// The [`RECORDED_FIELD`] object of a recorded turn's `run-started` line:
/// `{"source": "prompt"}`, `{"source": "answer", "answer_of": <call id>}` or
/// `{"source": "recorded"}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "source", rename_all = "snake_case")]
pub enum RecordedTurn {
    Prompt,
    /// An answer to the question-tool call `answer_of`: how a second delivery
    /// of the same completion is recognized when no turn held its tool events.
    Answer {
        answer_of: ToolCallId,
    },
    Recorded,
}

impl RecordedTurn {
    /// Read the [`RECORDED_FIELD`] of one raw session line, if it has one.
    #[must_use]
    pub fn of_line(line: &Value) -> Option<Self> {
        serde_json::from_value(line.get(RECORDED_FIELD)?.clone()).ok()
    }

    /// Where the turn's words came from.
    #[must_use]
    pub fn source(&self) -> UserTurnSource {
        match self {
            RecordedTurn::Prompt => UserTurnSource::Prompt,
            RecordedTurn::Answer { .. } => UserTurnSource::Answer,
            RecordedTurn::Recorded => UserTurnSource::Recorded,
        }
    }

    /// The question-tool call an answer turn answers.
    #[must_use]
    pub fn answer_of(&self) -> Option<&ToolCallId> {
        match self {
            RecordedTurn::Answer { answer_of } => Some(answer_of),
            RecordedTurn::Prompt | RecordedTurn::Recorded => None,
        }
    }
}

/// Which side of a tool call a tool payload reports, with what only that side
/// carries.
#[derive(Debug, Clone, PartialEq)]
pub enum ToolSide {
    /// `PreToolUse`: the call, before it runs.
    Pre,
    /// `PostToolUse`: the call after it ran.
    Post {
        /// The result text, when the payload carries a response.
        output: Option<String>,
        /// For a completion of the harness's question tool, each answer in
        /// question order: the turns it begins. Empty for any other tool.
        answers: Vec<String>,
    },
}

/// The two kinds of tool event line a recorded session holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ToolEventKind {
    /// `tool_call`.
    Call,
    /// `tool_result`.
    Result,
}

impl ToolEventKind {
    /// The kind of an event line's `kind`, when it is a tool event.
    #[must_use]
    pub fn of_kind(kind: &str) -> Option<Self> {
        match kind {
            "tool_call" => Some(ToolEventKind::Call),
            "tool_result" => Some(ToolEventKind::Result),
            _ => None,
        }
    }

    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            ToolEventKind::Call => "tool_call",
            ToolEventKind::Result => "tool_result",
        }
    }
}

impl ToolSide {
    /// The kind of the event line whose `tool_call_id` identifies a payload of
    /// this side as already recorded.
    #[must_use]
    pub fn identity_kind(&self) -> ToolEventKind {
        match self {
            ToolSide::Pre => ToolEventKind::Call,
            ToolSide::Post { .. } => ToolEventKind::Result,
        }
    }
}

/// One tool payload, normalized as a run's tool events are.
#[derive(Debug, Clone, PartialEq)]
pub struct ToolPayload {
    /// The harness's tool call id (`tool_use_id`): with the session and the
    /// side, the payload's identity.
    pub call_id: ToolCallId,
    pub name: String,
    pub input: Value,
    pub side: ToolSide,
}

impl ToolPayload {
    /// The answers a question-tool completion carries; empty otherwise.
    #[must_use]
    pub fn answers(&self) -> &[String] {
        match &self.side {
            ToolSide::Post { answers, .. } => answers,
            ToolSide::Pre => &[],
        }
    }
}

/// What one hook payload records.
#[derive(Debug, Clone, PartialEq)]
pub enum PayloadAction {
    /// Begin a turn whose prompt is this text, byte for byte.
    Prompt(String),
    /// Record tool events in the current turn (and, for a question-tool
    /// completion, begin its answer turns).
    Tool(ToolPayload),
    /// Close the current turn.
    TurnEnd,
    /// A payload of an event nothing is recorded for.
    Nothing,
}

/// One hook payload, read.
#[derive(Debug, Clone, PartialEq)]
pub struct HookPayload {
    /// The harness's own session id: the recorded session's id, and so its
    /// file's name.
    pub session_id: HistoryPathComponent,
    /// The directory the harness session runs in, when the payload names it.
    pub cwd: Option<String>,
    pub action: PayloadAction,
}

/// The variable `oneharness` sets on every harness process it spawns, which
/// that harness's hooks inherit: `oneharness history record` run under it
/// records nothing, since the run already keeps its own history and a prompt
/// oneharness delivered is not a person's input.
pub const LAUNCHED_ENV: &str = "ONEHARNESS_LAUNCHED_RUN";

/// The harnesses whose payloads [`parse_payload`] reads: exactly those with a
/// [`native_vocabulary`].
pub const RECORDING_HARNESSES: [&str; 2] = ["claude-code", "codex"];

/// A recording harness's native hook vocabulary: the event names its hooks
/// fire under and the name of its question tool. This is the one declaration
/// of both. [`crate::domain::hooks::native_hook`] installs a synced entry under
/// these names and [`parse_payload`] reads a payload by them, so an entry is
/// always installed under the event whose payload records what it is for.
#[derive(Debug, Clone, Copy)]
pub struct NativeVocabulary {
    user_prompt: &'static str,
    pre_tool: &'static str,
    post_tool: &'static str,
    turn_end: &'static str,
    question_tool: &'static str,
    /// Reads the answers out of the question tool's post-tool payload, given
    /// its `tool_input` and its `tool_response`.
    answers: fn(&Value, Option<&Value>) -> Vec<String>,
}

impl NativeVocabulary {
    /// The event fired when the user submits a prompt.
    #[must_use]
    pub fn user_prompt(&self) -> &'static str {
        self.user_prompt
    }

    /// The event fired before a tool call runs.
    #[must_use]
    pub fn pre_tool(&self) -> &'static str {
        self.pre_tool
    }

    /// The event fired after a tool call completes, the question tool's
    /// included.
    #[must_use]
    pub fn post_tool(&self) -> &'static str {
        self.post_tool
    }

    /// The event fired when the agent finishes responding.
    #[must_use]
    pub fn turn_end(&self) -> &'static str {
        self.turn_end
    }

    /// The tool the harness asks the user a question with, whose post-tool
    /// payload carries the answers.
    #[must_use]
    pub fn question_tool(&self) -> &'static str {
        self.question_tool
    }
}

/// Claude Code's hooks (`AskUserQuestion` is its question tool).
const CLAUDE_CODE_VOCABULARY: NativeVocabulary = NativeVocabulary {
    user_prompt: "UserPromptSubmit",
    pre_tool: "PreToolUse",
    post_tool: "PostToolUse",
    turn_end: "Stop",
    question_tool: "AskUserQuestion",
    answers: claude_answers,
};

/// Codex's hooks: `request_user_input` is its question tool, whose
/// `PostToolUse` carries the answers (captured from Codex 0.159.2 in Plan
/// mode).
const CODEX_VOCABULARY: NativeVocabulary = NativeVocabulary {
    user_prompt: "UserPromptSubmit",
    pre_tool: "PreToolUse",
    post_tool: "PostToolUse",
    turn_end: "Stop",
    question_tool: "request_user_input",
    answers: codex_answers,
};

/// The native hook vocabulary of `harness`, `None` for a harness whose
/// payloads oneharness does not record.
#[must_use]
pub fn native_vocabulary(harness: &str) -> Option<&'static NativeVocabulary> {
    match harness {
        "claude-code" => Some(&CLAUDE_CODE_VOCABULARY),
        "codex" => Some(&CODEX_VOCABULARY),
        _ => None,
    }
}

/// Read one native hook payload of `harness`. `Err` says why the bytes are not
/// one: not JSON, not an object, missing the fields every payload of that
/// harness carries, or a harness whose payloads oneharness does not read.
pub fn parse_payload(harness: &str, bytes: &[u8]) -> Result<HookPayload, String> {
    let Some(names) = native_vocabulary(harness) else {
        return Err(format!(
            "oneharness records hook payloads of {} only, not `{harness}`",
            RECORDING_HARNESSES.join(" and ")
        ));
    };
    let value: Value = serde_json::from_slice(bytes)
        .map_err(|error| format!("not a `{harness}` hook payload: not JSON ({error})"))?;
    let not_payload = |why: &str| format!("not a `{harness}` hook payload: {why}");
    let object = value
        .as_object()
        .ok_or_else(|| not_payload("not a JSON object"))?;
    let text = |key: &str| object.get(key).and_then(Value::as_str);
    let session_id = text("session_id").ok_or_else(|| not_payload("no `session_id`"))?;
    let session_id = HistoryPathComponent::try_from(session_id.to_string()).map_err(|_| {
        not_payload(&format!(
            "session id `{session_id}` cannot name a session file (letters, digits, `.`, `_` and `-` only)"
        ))
    })?;
    let event = text("hook_event_name").ok_or_else(|| not_payload("no `hook_event_name`"))?;
    match (harness, object.get("turn_id")) {
        ("codex", Some(Value::String(turn))) if !turn.is_empty() => {}
        ("codex", _) => {
            return Err(not_payload(
                "no `turn_id` string, which every Codex payload carries",
            ))
        }
        ("claude-code", Some(_)) => {
            return Err(not_payload(
                "a `turn_id`, which only a Codex payload carries",
            ))
        }
        _ => {}
    }
    let action = if event == names.user_prompt {
        PayloadAction::Prompt(
            text("prompt")
                .ok_or_else(|| not_payload(&format!("a `{event}` with no `prompt`")))?
                .to_string(),
        )
    } else if event == names.pre_tool {
        PayloadAction::Tool(tool_payload(harness, object, |_, _| ToolSide::Pre)?)
    } else if event == names.post_tool {
        PayloadAction::Tool(tool_payload(harness, object, |name, input| {
            let response = object.get("tool_response");
            ToolSide::Post {
                output: response.map(response_text),
                answers: if name == names.question_tool {
                    (names.answers)(input, response)
                } else {
                    Vec::new()
                },
            }
        })?)
    } else if event == names.turn_end {
        PayloadAction::TurnEnd
    } else {
        PayloadAction::Nothing
    };
    Ok(HookPayload {
        session_id,
        cwd: text("cwd").map(str::to_string),
        action,
    })
}

/// A tool payload's call, with the side `side` reads from its tool name and
/// input.
fn tool_payload(
    harness: &str,
    object: &Map<String, Value>,
    side: impl FnOnce(&str, &Value) -> ToolSide,
) -> Result<ToolPayload, String> {
    let missing =
        |key: &str| format!("not a `{harness}` hook payload: a tool event with no `{key}`");
    let name = object
        .get("tool_name")
        .and_then(Value::as_str)
        .ok_or_else(|| missing("tool_name"))?;
    let call_id = object
        .get("tool_use_id")
        .and_then(Value::as_str)
        .filter(|id| !id.is_empty())
        .ok_or_else(|| missing("tool_use_id"))?;
    let input = object.get("tool_input").cloned().unwrap_or(Value::Null);
    let side = side(name, &input);
    Ok(ToolPayload {
        call_id: ToolCallId::try_from(call_id.to_string())?,
        name: name.to_string(),
        input,
        side,
    })
}

/// A tool response as the text a run's `tool_result` carries: a string as it
/// is, a shell result's `stdout` (and `stderr`, when there is any), and any
/// other value as its JSON.
fn response_text(response: &Value) -> String {
    match response {
        Value::String(text) => text.clone(),
        Value::Object(object) => match object.get("stdout").and_then(Value::as_str) {
            Some(stdout) => match object.get("stderr").and_then(Value::as_str) {
                Some(stderr) if !stderr.is_empty() => format!("{stdout}\n{stderr}"),
                _ => stdout.to_string(),
            },
            None => response.to_string(),
        },
        other => other.to_string(),
    }
}

fn questions(input: &Value) -> &[Value] {
    input
        .get("questions")
        .and_then(Value::as_array)
        .map_or(&[], Vec::as_slice)
}

fn option_labels(question: &Value) -> Vec<&str> {
    question
        .get("options")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|option| option.get("label").and_then(Value::as_str))
        .collect()
}

/// Claude Code's `AskUserQuestion` completion: `answers` maps each question's
/// text to the picked option's label, or to the text typed in its place. A
/// multi-select answer joins its labels with `, `; it is split back into one
/// answer per label only when every part is one of the question's labels, so
/// free text that happens to hold a comma stays whole.
fn claude_answers(input: &Value, response: Option<&Value>) -> Vec<String> {
    let answers = response
        .and_then(|response| response.get("answers"))
        .or_else(|| input.get("answers"))
        .and_then(Value::as_object);
    let Some(answers) = answers else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for question in questions(input) {
        let Some(answer) = question
            .get("question")
            .and_then(Value::as_str)
            .and_then(|text| answers.get(text))
            .and_then(Value::as_str)
        else {
            continue;
        };
        let labels = option_labels(question);
        let parts: Vec<&str> = answer.split(", ").collect();
        let multi = question.get("multiSelect").and_then(Value::as_bool) == Some(true);
        if multi && parts.len() > 1 && parts.iter().all(|part| labels.contains(part)) {
            out.extend(parts.into_iter().map(str::to_string));
        } else {
            out.push(answer.to_string());
        }
    }
    out
}

/// The prefix Codex gives the free text typed beside (or in place of) an
/// option.
const CODEX_NOTE_PREFIX: &str = "user_note: ";
/// The option Codex adds to every question for an answer none of the offered
/// options gives.
const CODEX_NONE_OF_THE_ABOVE: &str = "None of the above";

/// Codex's `request_user_input` completion: `tool_response` is a JSON string
/// whose `answers` maps each question's `id` to `{answers: [...]}`, the
/// picked labels and any `user_note: <text>` typed beside them. The note's
/// text is the answer; Codex's own `None of the above` is dropped when a note
/// stands in its place.
fn codex_answers(input: &Value, response: Option<&Value>) -> Vec<String> {
    let parsed = match response {
        Some(Value::String(text)) => serde_json::from_str::<Value>(text).ok(),
        Some(other) => Some(other.clone()),
        None => None,
    };
    let Some(answers) = parsed
        .as_ref()
        .and_then(|value| value.get("answers"))
        .and_then(Value::as_object)
    else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for question in questions(input) {
        let Some(picked) = question
            .get("id")
            .and_then(Value::as_str)
            .and_then(|id| answers.get(id))
            .and_then(|answer| answer.get("answers"))
            .and_then(Value::as_array)
        else {
            continue;
        };
        let picked: Vec<&str> = picked.iter().filter_map(Value::as_str).collect();
        let noted = picked
            .iter()
            .any(|answer| answer.starts_with(CODEX_NOTE_PREFIX));
        for answer in picked {
            match answer.strip_prefix(CODEX_NOTE_PREFIX) {
                Some(note) => out.push(note.to_string()),
                None if noted && answer == CODEX_NONE_OF_THE_ABOVE => {}
                None => out.push(answer.to_string()),
            }
        }
    }
    out
}

/// The tool events one tool payload records, numbered from `next_index`. A
/// pre-tool payload is the call. A post-tool payload is the result, preceded
/// by the call when the session holds none for it (no pre-tool entry
/// recorded it), so a viewer that draws calls draws this one.
///
/// `None` when the events' indices, and the one after the last, which the
/// session numbers its next event from, do not fit in a `usize`: `next_index`
/// is read back from a session file, so it can be anything that parses.
#[must_use]
pub fn tool_events(
    tool: &ToolPayload,
    call_recorded: bool,
    next_index: usize,
) -> Option<Vec<ActionEvent>> {
    let count = match &tool.side {
        ToolSide::Post { .. } if !call_recorded => 2,
        _ => 1,
    };
    next_index.checked_add(count)?;
    let event = |kind: &str, index, input: Option<Value>, output: Option<String>| ActionEvent {
        category: None,
        chars: None,
        kind: kind.to_string(),
        name: Some(tool.name.clone()),
        input,
        output,
        index,
        tool_call_id: Some(tool.call_id.as_str().to_string()),
        started_at: None,
        finished_at: None,
        duration_ms: None,
        status: None,
        timing_source: None,
    };
    let call = || {
        event(
            ToolEventKind::Call.as_str(),
            next_index,
            Some(tool.input.clone()),
            None,
        )
    };
    Some(match &tool.side {
        ToolSide::Pre => vec![call()],
        ToolSide::Post { output, .. } if call_recorded => {
            vec![event(
                ToolEventKind::Result.as_str(),
                next_index,
                None,
                output.clone(),
            )]
        }
        ToolSide::Post { output, .. } => vec![
            call(),
            event(
                ToolEventKind::Result.as_str(),
                next_index + 1,
                None,
                output.clone(),
            ),
        ],
    })
}

/// A turn's labels without the reserved [`RECORDED_LABEL`]: what the caller
/// gave it.
#[must_use]
pub fn caller_labels(labels: &BTreeMap<String, String>) -> BTreeMap<String, String> {
    labels
        .iter()
        .filter(|(key, _)| key.as_str() != RECORDED_LABEL.0)
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(name: &str) -> Vec<u8> {
        let path = format!(
            "{}/../../tests/fixtures/hook-payloads/{name}",
            env!("CARGO_MANIFEST_DIR")
        );
        std::fs::read(&path).unwrap_or_else(|error| panic!("{path}: {error}"))
    }

    fn tool(harness: &str, name: &str) -> ToolPayload {
        match parse_payload(harness, &fixture(name)).unwrap().action {
            PayloadAction::Tool(tool) => tool,
            other => panic!("{name}: {other:?}"),
        }
    }

    #[test]
    fn a_prompt_payload_keeps_its_text_byte_for_byte() {
        let payload = parse_payload(
            "claude-code",
            &fixture("claude-code-user-prompt-submit.json"),
        )
        .unwrap();
        assert_eq!(
            payload.session_id.as_str(),
            "52beb43b-5782-4a2d-a40b-92439b068006"
        );
        let PayloadAction::Prompt(text) = payload.action else {
            panic!("{:?}", payload.action);
        };
        assert!(text.starts_with("Second capture, first line: run `echo before-question`"));
        assert!(text.contains(".\nSecond line: "), "{text:?}");
    }

    #[test]
    fn claude_code_answers_are_the_picked_label_and_the_typed_text_in_question_order() {
        let ask = tool(
            "claude-code",
            "claude-code-post-tool-use-ask-user-question.json",
        );
        assert_eq!(ask.answers(), ["Large", "Roughly oval, with one flat edge"]);
        assert_eq!(ask.call_id.as_str(), "toolu_01Rxkj7t2HEwjQpCp2t8hAHm");
        assert!(tool("claude-code", "claude-code-post-tool-use-bash.json")
            .answers()
            .is_empty());
    }

    #[test]
    fn codex_answers_take_the_note_in_place_of_none_of_the_above() {
        let ask = tool("codex", "codex-post-tool-use-request-user-input.json");
        assert_eq!(ask.answers(), ["Red (Recommended)", "A ripe mango, please"]);
    }

    #[test]
    fn a_multi_select_answer_splits_only_into_offered_labels() {
        let input = serde_json::json!({"questions": [
            {"question": "Which?", "multiSelect": true,
             "options": [{"label": "A"}, {"label": "B"}]},
            {"question": "Why?", "multiSelect": true,
             "options": [{"label": "A"}]},
        ]});
        let response = serde_json::json!({"answers": {"Which?": "A, B", "Why?": "A, or so"}});
        assert_eq!(
            claude_answers(&input, Some(&response)),
            ["A", "B", "A, or so"]
        );
    }

    #[test]
    fn a_tool_result_is_its_shell_output_and_post_tool_records_the_call_it_lacks() {
        let bash = tool("claude-code", "claude-code-post-tool-use-bash.json");
        let output = |tool: &ToolPayload| match &tool.side {
            ToolSide::Post { output, .. } => output.clone(),
            ToolSide::Pre => None,
        };
        assert_eq!(output(&bash).as_deref(), Some("before-question"));
        let kinds = |events: Vec<ActionEvent>| {
            events
                .into_iter()
                .map(|event| (event.kind, event.index))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            kinds(tool_events(&bash, false, 3).unwrap()),
            [("tool_call".to_string(), 3), ("tool_result".to_string(), 4)]
        );
        assert_eq!(
            kinds(tool_events(&bash, true, 3).unwrap()),
            [("tool_result".to_string(), 3)]
        );
        let codex = tool("codex", "codex-post-tool-use-bash.json");
        assert_eq!(output(&codex).as_deref(), Some("codex-capture-ok\n"));
    }

    #[test]
    fn a_payload_of_the_other_harness_or_no_payload_at_all_is_refused() {
        let codex = fixture("codex-user-prompt-submit.json");
        let claude = fixture("claude-code-user-prompt-submit.json");
        assert!(parse_payload("claude-code", &codex)
            .unwrap_err()
            .contains("turn_id"));
        assert!(parse_payload("codex", &claude)
            .unwrap_err()
            .contains("turn_id"));
        assert!(parse_payload("codex", b"not json")
            .unwrap_err()
            .contains("not JSON"));
        assert!(parse_payload("codex", b"[]")
            .unwrap_err()
            .contains("object"));
        assert!(parse_payload("goose", &claude)
            .unwrap_err()
            .contains("`goose`"));
        let stop = parse_payload("codex", &fixture("codex-stop.json")).unwrap();
        assert_eq!(stop.action, PayloadAction::TurnEnd);
        let other = br#"{"session_id":"s","hook_event_name":"SessionStart"}"#;
        assert_eq!(
            parse_payload("claude-code", other).unwrap().action,
            PayloadAction::Nothing
        );
    }
}
