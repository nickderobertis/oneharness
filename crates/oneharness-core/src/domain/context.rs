//! The pure half of `oneharness session context`: whether a named session's
//! conversation can still be resumed, and how large its context is.
//!
//! The answer's shape ([`SessionContext`]), the directory name Claude Code
//! files a project's transcripts under ([`claude_project_dir_name`]), and the
//! readings of each harness's own stored conversation
//! ([`claude_context_tokens`], [`codex_context_tokens`]). Finding and reading
//! those files is [`crate::io::context`].

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::domain::lean::{
    self, CLAUDE_CACHE_READ_TOKENS, CLAUDE_CACHE_WRITE_TOKENS, CLAUDE_INPUT_TOKENS,
    CODEX_INPUT_TOKENS,
};

/// The [`SessionContext`] document's schema version, independent of the run
/// report's and the session store's: the answer versions on its own cadence.
pub const SCHEMA_VERSION: &str = "0.1";

/// Whether a session's conversation can be continued by `run --session`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum ContextStatus {
    /// The record names a conversation the harness still holds.
    Resumable,
    /// There is no record, the conversation it names is gone, or it belongs to
    /// a harness whose stored conversation oneharness does not read.
    NotResumable,
}

impl ContextStatus {
    /// The token used in the JSON document and the text view.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            ContextStatus::Resumable => "resumable",
            ContextStatus::NotResumable => "not-resumable",
        }
    }
}

/// What `oneharness session context` answers about one named session. Every
/// key is always present; an unknown value is `null`, never a guess.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SessionContext {
    /// This document's schema version (`0.1`).
    pub schema_version: String,
    /// The session name asked about.
    pub session: String,
    /// The harness identity the record is bound to; `null` with no record.
    // llmlint: ignore[invalid_states_unrepresentable] The identity as text is this document's wire contract, named by its consumer; it is rendered from a parsed `HarnessIdentity`, never read back.
    pub harness: Option<String>,
    /// The harness's native token the record names; `null` with no record.
    // llmlint: ignore[invalid_states_unrepresentable] `token: Option<String>` is the field the consumer contract (oneagentgraph's `graph-continue-conversation`) names, and it reports the record as written: a tampered token that `is_conversation_file_token` refuses is echoed here beside its `not-resumable` reason, so a validated type could not carry the fact the answer states.
    pub token: Option<String>,
    /// Whether `run --session` can continue the conversation.
    pub status: ContextStatus,
    /// The conversation's context size at its last model call, read from the
    /// harness's own stored conversation; `null` when it cannot be read.
    pub context_tokens: Option<u64>,
    /// Why the status is `not-resumable`, or why `context_tokens` is `null`.
    // llmlint: ignore[invalid_states_unrepresentable] Flat nullable keys beside `status` are the JSON shape the consumer contract fixes; `session_context` is the one producer and sets `reason` exactly when `status` or `context_tokens` needs one.
    pub reason: Option<String>,
}

/// The directory under `<config dir>/projects/` Claude Code files the
/// transcripts of a session started in `cwd` under: every character that is
/// not an ASCII letter or digit becomes `-`, one per UTF-16 unit, as its
/// JavaScript `replace(/[^a-zA-Z0-9]/g, "-")` does (`/home/me/p.x` is
/// `-home-me-p-x`).
#[must_use]
pub fn claude_project_dir_name(cwd: &str) -> String {
    let mut out = String::with_capacity(cwd.len());
    for ch in cwd.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch);
        } else {
            out.extend(std::iter::repeat_n('-', ch.len_utf16()));
        }
    }
    out
}

/// Whether a recorded token can name a conversation file: one plain file-name
/// component, so joining it under a harness's store can never reach outside
/// that store. The session record is read back from disk, where anything may
/// have rewritten it; a token with a path separator, a NUL, a drive prefix or
/// a `.`/`..` component is refused rather than joined.
#[must_use]
pub fn is_conversation_file_token(token: &str) -> bool {
    !token.is_empty()
        && token != "."
        && token != ".."
        && !token
            .chars()
            .any(|c| matches!(c, '/' | '\\' | ':' | '\0') || c.is_control())
}

/// The longest [`claude_project_dir_name`] Claude Code uses verbatim; a
/// longer one is cut to this many characters and suffixed with a hash of the
/// path, so only its prefix can be predicted.
pub const CLAUDE_PROJECT_DIR_MAX: usize = 200;

/// Why no size is read when `domain::lean`'s `calls` row no longer names a
/// usage record in the shape this reader takes.
const USAGE_SELECTOR_UNREADABLE: &str =
    "the usage selector in domain::lean's `calls` row is not the shape this reader \
     takes, so no context size is read";

/// The context size a Claude Code transcript's conversation had at its last
/// model call: the input plus cache-read plus cache-write tokens of its last
/// assistant message.
///
/// Messages that are no model call of this conversation are passed over: a
/// subagent's (`isSidechain`) and the ones Claude Code writes itself (model
/// `<synthetic>`, all zeroes). A cache figure the message does not carry
/// counts as none; a missing `input_tokens` does not, because then nothing
/// says how large the prompt was. A figure that is present but is no
/// non-negative count (a string, a negative or fractional number), or a sum
/// that overflows a `u64`, leaves the size unread rather than guessed.
///
/// # Errors
///
/// Why the size cannot be read: no assistant message, one whose usage is
/// missing, or a compaction recorded after it, which leaves the last call's
/// figure describing a context the conversation no longer has.
pub fn claude_context_tokens(transcript: &str) -> Result<u64, String> {
    // The usage record's place and names are the `calls` row's in
    // `domain::lean`'s translation table: a transcript's `assistant` line is
    // the stream-json `assistant` event as Claude Code persists it.
    let Some((event, message_field, usage_field)) = lean::claude_usage_selector() else {
        return Err(USAGE_SELECTOR_UNREADABLE.to_string());
    };
    let model = format!("/{message_field}/model");
    let usage_at = format!("/{message_field}/{usage_field}");
    let mut last: Option<Option<u64>> = None;
    let mut compacted = false;
    for value in transcript
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line.trim()).ok())
    {
        match value.get("type").and_then(Value::as_str) {
            Some(found) if found == event => {
                if value.get("isSidechain").and_then(Value::as_bool) == Some(true)
                    || value.pointer(&model).and_then(Value::as_str) == Some("<synthetic>")
                {
                    continue;
                }
                let usage = value.pointer(&usage_at).and_then(Value::as_object);
                let size = usage.and_then(|usage| {
                    let input = usage.get(CLAUDE_INPUT_TOKENS).and_then(Value::as_u64)?;
                    // Absent (or `null`) is none; present, it must be a count.
                    let cached = |key: &str| match usage.get(key) {
                        None | Some(Value::Null) => Some(0),
                        Some(figure) => figure.as_u64(),
                    };
                    let read = cached(CLAUDE_CACHE_READ_TOKENS)?;
                    let write = cached(CLAUDE_CACHE_WRITE_TOKENS)?;
                    input.checked_add(read)?.checked_add(write)
                });
                last = Some(size);
                compacted = false;
            }
            Some("system")
                if value.get("subtype").and_then(Value::as_str) == Some("compact_boundary") =>
            {
                compacted = true;
            }
            _ => {}
        }
    }
    match last {
        None => Err(
            "the transcript records no assistant message, so no model call's usage \
                     says how large its context is"
                .to_string(),
        ),
        Some(_) if compacted => Err("the conversation was compacted after its last model \
                                     call, so no recorded usage describes its context yet"
            .to_string()),
        Some(None) => Err(
            "the transcript's last assistant message carries no readable \
                           usage (an `input_tokens` count, and its cache figures as \
                           counts if present), so its context size could not be read"
                .to_string(),
        ),
        Some(Some(size)) => Ok(size),
    }
}

/// The context size a codex rollout's conversation had at its last model
/// call: `info.last_token_usage.input_tokens` of its last `event_msg`
/// `token_count` event that reports a call. That figure already counts its
/// `cached_input_tokens`, so they are not added again. A `token_count` whose
/// `info` is absent or `null` (codex sends rate-limit updates that way)
/// reports no call and is passed over; one whose `info` is present reports a
/// call, so if its figure cannot be read the earlier calls' sizes no longer
/// describe the context and none is returned.
///
/// # Errors
///
/// Why the size cannot be read: no `token_count` reports a call, the last one
/// that does carries no readable `last_token_usage.input_tokens`, or a
/// compaction (`compacted`) is recorded after it.
pub fn codex_context_tokens(rollout: &str) -> Result<u64, String> {
    // The record, its payload type and the usage record's pointer are the
    // `calls` row's in `domain::lean`'s translation table, which
    // `lean::codex_rollout_calls` reads the same rollout by.
    let Some((record, kind, usage_at)) = lean::codex_usage_selector() else {
        return Err(USAGE_SELECTOR_UNREADABLE.to_string());
    };
    // The object that reports a call is the usage record's parent (`info`).
    let reported_at = usage_at
        .rsplit_once('/')
        .map_or(usage_at.as_str(), |(parent, _)| parent);
    // The last call's figure: `Some(None)` when that call's is unreadable.
    let mut last: Option<Option<u64>> = None;
    let mut compacted = false;
    for value in rollout
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line.trim()).ok())
    {
        match value.get("type").and_then(Value::as_str) {
            Some(found)
                if found == record
                    && value.pointer("/payload/type").and_then(Value::as_str) == Some(kind) =>
            {
                if value.pointer(reported_at).is_none_or(Value::is_null) {
                    continue;
                }
                last = Some(
                    value
                        .pointer(&usage_at)
                        .and_then(|usage| usage.get(CODEX_INPUT_TOKENS))
                        .and_then(Value::as_u64),
                );
                compacted = false;
            }
            Some("compacted") => compacted = true,
            _ => {}
        }
    }
    match last {
        None => Err(
            "the rollout holds no `event_msg` `token_count` event reporting a model \
                     call, so its context size could not be read"
                .to_string(),
        ),
        Some(_) if compacted => Err("the conversation was compacted after its last model \
                                     call, so no recorded usage describes its context yet"
            .to_string()),
        Some(None) => Err(
            "the last `token_count` event reporting a model call carries no \
                           readable `info.last_token_usage.input_tokens`, so its context size \
                           could not be read"
                .to_string(),
        ),
        Some(Some(size)) => Ok(size),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ROLLOUT: &str =
        include_str!("../../../../tests/fixtures/codex-rollout-token-counts.jsonl");

    fn assistant(usage: &str) -> String {
        format!(r#"{{"type":"assistant","message":{{"id":"m","model":"claude","usage":{usage}}}}}"#)
    }

    #[test]
    fn the_project_dir_name_replaces_every_non_alphanumeric_unit() {
        assert_eq!(claude_project_dir_name("/home/me/p.x_y"), "-home-me-p-x-y");
        assert_eq!(claude_project_dir_name(r"C:\Users\me"), "C--Users-me");
        // One `-` per UTF-16 unit: `é` is one, `🦀` is two.
        assert_eq!(claude_project_dir_name("/é/🦀"), "-----");
    }

    #[test]
    fn claude_reads_the_last_assistant_message_input_and_cache_figures() {
        let transcript = [
            r#"{"type":"user","message":{"content":"hi"}}"#.to_string(),
            assistant(r#"{"input_tokens":1,"cache_read_input_tokens":2,"cache_creation_input_tokens":3}"#),
            assistant(r#"{"input_tokens":4,"cache_read_input_tokens":50,"cache_creation_input_tokens":600,"output_tokens":9}"#),
            r#"{"type":"assistant","isSidechain":true,"message":{"usage":{"input_tokens":99999}}}"#.to_string(),
            r#"{"type":"assistant","message":{"model":"<synthetic>","usage":{"input_tokens":0}}}"#.to_string(),
            "not json".to_string(),
        ]
        .join("\n");
        assert_eq!(claude_context_tokens(&transcript), Ok(654));
        // Absent cache figures count as none.
        assert_eq!(
            claude_context_tokens(&assistant(r#"{"input_tokens":7}"#)),
            Ok(7)
        );
    }

    #[test]
    fn claude_says_why_when_the_size_cannot_be_read() {
        let none = claude_context_tokens(r#"{"type":"user"}"#).unwrap_err();
        assert!(none.contains("no assistant message"), "{none}");
        let bare = format!(
            "{}\n{}",
            assistant(r#"{"input_tokens":5}"#),
            r#"{"type":"assistant","message":{"id":"n"}}"#
        );
        let missing = claude_context_tokens(&bare).unwrap_err();
        assert!(missing.contains("carries no readable usage"), "{missing}");
        let compacted = format!(
            "{}\n{}",
            assistant(r#"{"input_tokens":5}"#),
            r#"{"type":"system","subtype":"compact_boundary"}"#
        );
        let after = claude_context_tokens(&compacted).unwrap_err();
        assert!(
            after.contains("compacted after its last model call"),
            "{after}"
        );
        // A call after the compaction is read again.
        let resumed = format!("{compacted}\n{}", assistant(r#"{"input_tokens":8}"#));
        assert_eq!(claude_context_tokens(&resumed), Ok(8));
        // Figures that overflow a u64 are no size.
        let huge = assistant(&format!(
            r#"{{"input_tokens":{},"cache_read_input_tokens":1}}"#,
            u64::MAX
        ));
        assert!(claude_context_tokens(&huge).is_err());
    }

    #[test]
    fn codex_reads_the_last_input_figure_without_adding_its_cached_tokens() {
        // The captured rollout's last `last_token_usage`: 13,180 input, of
        // which 12,928 cached — the size is 13,180, never 26,108.
        assert_eq!(codex_context_tokens(ROLLOUT), Ok(13_180));
        let rate_only = format!(
            "{ROLLOUT}\n{}",
            r#"{"type":"event_msg","payload":{"type":"token_count","info":null}}"#
        );
        assert_eq!(codex_context_tokens(&rate_only), Ok(13_180));
    }

    #[test]
    fn codex_says_why_when_the_size_cannot_be_read() {
        let empty = codex_context_tokens(
            r#"{"type":"event_msg","payload":{"type":"token_count","info":{"total_token_usage":{}}}}"#,
        )
        .unwrap_err();
        assert!(empty.contains("last_token_usage"), "{empty}");
        // An unreadable last call invalidates an earlier readable one; a
        // rate-limit-only update after it changes nothing.
        let stale = format!(
            "{ROLLOUT}\n{}\n{}",
            r#"{"type":"event_msg","payload":{"type":"token_count","info":{"last_token_usage":{"input_tokens":"9"}}}}"#,
            r#"{"type":"event_msg","payload":{"type":"token_count","info":null}}"#
        );
        let unreadable = codex_context_tokens(&stale).unwrap_err();
        assert!(unreadable.contains("last `token_count`"), "{unreadable}");
        let none = codex_context_tokens(
            r#"{"type":"event_msg","payload":{"type":"token_count","info":null}}"#,
        )
        .unwrap_err();
        assert!(none.contains("no `event_msg` `token_count`"), "{none}");
        let compacted = format!("{ROLLOUT}\n{}", r#"{"type":"compacted","payload":{}}"#);
        let after = codex_context_tokens(&compacted).unwrap_err();
        assert!(
            after.contains("compacted after its last model call"),
            "{after}"
        );
    }

    #[test]
    fn claude_refuses_cache_figures_that_are_present_but_no_count() {
        for bad in [r#""12""#, "-5", "1.5", "true"] {
            let usage = format!(r#"{{"input_tokens":4,"cache_read_input_tokens":{bad}}}"#);
            let err = claude_context_tokens(&assistant(&usage)).unwrap_err();
            assert!(err.contains("carries no readable usage"), "{bad}: {err}");
        }
        // `null` is as absent.
        assert_eq!(
            claude_context_tokens(&assistant(
                r#"{"input_tokens":4,"cache_creation_input_tokens":null}"#
            )),
            Ok(4)
        );
    }

    #[test]
    fn only_a_plain_file_name_is_a_conversation_token() {
        for good in ["9e02ec47-3a9e-4737-a89a-ce9ed05abf43", "mock-1a-2", "a.b"] {
            assert!(is_conversation_file_token(good), "{good}");
        }
        for bad in [
            "", ".", "..", "../x", "a/b", r"a\b", "/abs", "C:x", "a\0b", "a\nb",
        ] {
            assert!(!is_conversation_file_token(bad), "{bad:?}");
        }
    }

    #[test]
    fn the_status_serializes_kebab_case() {
        assert_eq!(
            serde_json::to_value(ContextStatus::NotResumable).unwrap(),
            "not-resumable"
        );
        assert_eq!(ContextStatus::Resumable.as_str(), "resumable");
        assert_eq!(ContextStatus::NotResumable.as_str(), "not-resumable");
    }
}
