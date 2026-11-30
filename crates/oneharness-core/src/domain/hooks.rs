//! Pure rendering of a normalized hook into each harness's native hook shape.
//!
//! oneharness models a pre-tool gate as one harness-agnostic [`HookSpec`] — a
//! command to run before a tool call, optionally scoped by a `matcher` — and the
//! registry tags each harness with the [`HookShape`] its config file expects.
//! This module turns the two into the exact JSON a harness reads. It is pure: no
//! file is touched here, so the same render feeds an in-file merge, a dedicated
//! hooks file, or a plugin's bundled `hooks.json` — delivery (which file,
//! seeding, plugin shims) lives in `src/io/sync.rs`.
//!
//! The shapes mirror the known-good formats each real CLI accepts, sourced from
//! the `nickderobertis/allowlister` adapters — never guessed; pinned
//! byte-for-byte in the tests below so a drift in a harness's schema fails here.
//!
//! A hook fires on one [`HookEvent`]. `pre-tool` — the default, and the only
//! event before it existed — renders through the harness's [`HookShape`]
//! exactly as it always has. Every other event lands on a native event only
//! some harnesses have, which [`native_hook`] names per harness (or says why
//! there is none), and [`render_native`] lays out.

use serde::{Deserialize, Serialize};

use crate::domain::harness::HookBinding;
use crate::domain::recorded::{native_vocabulary, RECORDING_HARNESSES};
use serde_json::{json, Map, Value};

/// The lifecycle event a normalized hook fires on — the `event` of a
/// `[[sync.hooks]]` entry.
#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, schemars::JsonSchema,
)]
#[serde(rename_all = "kebab-case")]
#[non_exhaustive]
pub enum HookEvent {
    /// Before a tool call runs: the gate every harness can install.
    #[default]
    PreTool,
    /// After a tool call completes (Claude Code's and Codex's `PostToolUse`).
    PostTool,
    /// When the user submits a prompt (`UserPromptSubmit`).
    UserPrompt,
    /// After the user answers the harness's own question tool, carrying the
    /// answers: the `PostToolUse` of that one tool.
    UserAnswer,
    /// When the agent finishes responding (`Stop`).
    TurnEnd,
}

impl HookEvent {
    /// The `[[sync.hooks]]` spelling.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            HookEvent::PreTool => "pre-tool",
            HookEvent::PostTool => "post-tool",
            HookEvent::UserPrompt => "user-prompt",
            HookEvent::UserAnswer => "user-answer",
            HookEvent::TurnEnd => "turn-end",
        }
    }

    /// Whether oneharness chooses this event's matcher itself, so a configured
    /// `matcher` beside it is a usage error. A prompt and a turn end have no
    /// tool to match, and the question tool's name is harness knowledge.
    #[must_use]
    pub fn owns_matcher(self) -> bool {
        matches!(
            self,
            HookEvent::UserPrompt | HookEvent::UserAnswer | HookEvent::TurnEnd
        )
    }
}

/// Where a non-`pre-tool` [`HookEvent`] lands in one harness's hook config:
/// the native event name, and the matcher oneharness supplies (`None` keeps
/// the entry's own, which for an event that [owns its
/// matcher](HookEvent::owns_matcher) is always absent).
///
/// Only [`native_hook`] makes one, so its event is always one a harness fires.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NativeHook {
    event: &'static str,
    matcher: Option<&'static str>,
}

impl NativeHook {
    /// The harness's own event name (`PostToolUse`, `Stop`, …).
    #[must_use]
    pub fn event(self) -> &'static str {
        self.event
    }

    /// The matcher oneharness supplies, if any.
    #[must_use]
    pub fn matcher(self) -> Option<&'static str> {
        self.matcher
    }
}

/// Where `event` lands in harness `harness_id`'s native hook config. `Ok(None)`
/// for `pre-tool`, which [`render`] places through the harness's
/// [`HookShape`]; `Ok(Some)` names the native event; `Err` is why the harness
/// installs nothing for it — reported, never skipped silently.
///
/// The events beyond `pre-tool` install for the harnesses whose payloads
/// `oneharness history record` reads, under the names their
/// [`native_vocabulary`] declares — the same names the recorder reads a
/// payload by — with the question tool's name as the `user-answer` matcher.
pub fn native_hook(harness_id: &str, event: HookEvent) -> Result<Option<NativeHook>, String> {
    let Some(names) = native_vocabulary(harness_id) else {
        if event == HookEvent::PreTool {
            return Ok(None);
        }
        return Err(format!(
            "oneharness installs `{}` hooks for {} only: it has no captured \
             payload of this harness's native event to install and record against",
            event.as_str(),
            RECORDING_HARNESSES.join(" and ")
        ));
    };
    let native = |event, matcher| Ok(Some(NativeHook { event, matcher }));
    match event {
        HookEvent::PreTool => Ok(None),
        HookEvent::PostTool => native(names.post_tool(), None),
        HookEvent::UserPrompt => native(names.user_prompt(), None),
        HookEvent::UserAnswer => native(names.post_tool(), Some(names.question_tool())),
        HookEvent::TurnEnd => native(names.turn_end(), None),
    }
}

/// A normalized, harness-agnostic pre-tool hook: run `command` before a tool
/// call, optionally only when the tool matches `matcher` (each harness
/// interprets the matcher in its own dialect — a regex on the tool name for most
/// of them), with an optional `timeout` in seconds for the harnesses whose
/// schema carries one. The command is supplied by the caller, never invented
/// here, so this stays a generic installer rather than any one tool's wiring.
#[derive(Debug, Clone, PartialEq)]
pub struct HookSpec {
    pub command: String,
    pub matcher: Option<String>,
    pub timeout: Option<u64>,
    /// Identity for the plugin-delivered harnesses (Goose, OpenCode): it names
    /// the plugin directory/file/manifest and the dedicated Copilot hook file,
    /// so two tools installing hooks never clobber each other's plugin. Ignored
    /// by harnesses that merge into a shared config file. The delivery layer
    /// falls back to `oneharness` when this is `None`.
    pub plugin_name: Option<String>,
    /// Human-facing description for the harnesses that carry plugin metadata
    /// (currently Goose's `plugin.json`), so a consuming tool can brand its own
    /// plugin rather than inherit oneharness's default text. `None` keeps the
    /// default; ignored by harnesses whose hook carries no description field.
    pub description: Option<String>,
}

impl HookSpec {
    /// A bare command hook with no matcher, timeout, plugin name, or description.
    pub fn command(command: impl Into<String>) -> Self {
        Self {
            command: command.into(),
            matcher: None,
            timeout: None,
            plugin_name: None,
            description: None,
        }
    }
}

/// How one harness's config file spells a pre-tool hook. Pure registry data: the
/// shape decides how [`render`] lays out the entry. Each variant carries the
/// harness's event name(s), since those differ across CLIs (`PreToolUse`,
/// `preToolUse`, Cursor's three `before*` events).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum HookShape {
    /// Claude Code / Qwen / Codex / Goose: an event maps to a list of groups,
    /// each `{matcher?, hooks:[{type:"command", command, timeout?}]}`. `with_timeout`
    /// flags the harnesses whose schema accepts the per-hook `timeout` (Claude
    /// Code and Goose) — the key is still only emitted when the spec provides one.
    Nested {
        event: &'static str,
        with_timeout: bool,
    },
    /// Crush: a flatter group `{matcher?, command, timeout?}` — no inner `hooks`
    /// list, `matcher` is a regex on the tool name.
    Flat { event: &'static str },
    /// Cursor: each named event maps to a list of `{command}` entries; there is
    /// no matcher, the event itself is the scope.
    CommandOnly { events: &'static [&'static str] },
    /// Copilot: one event maps to `{type:"command", bash, powershell}` — the
    /// same command run under either shell.
    CrossShell { event: &'static str },
}

/// Render `spec` into the value that belongs at a harness's hooks key: an object
/// mapping the harness's event name(s) to its native entry list. Pure.
///
/// Delivery merges this under the harness's hooks path (an existing settings
/// file, a dedicated hooks file, or a plugin's `hooks.json`); the array-union in
/// [`crate::domain::sync::deep_merge`] makes re-rendering the same spec
/// idempotent.
pub fn render(spec: &HookSpec, shape: HookShape) -> Value {
    match shape {
        HookShape::Nested {
            event,
            with_timeout,
        } => {
            let mut hook = Map::new();
            hook.insert("type".into(), json!("command"));
            hook.insert("command".into(), json!(spec.command));
            if with_timeout {
                if let Some(timeout) = spec.timeout {
                    hook.insert("timeout".into(), json!(timeout));
                }
            }
            let mut group = Map::new();
            if let Some(matcher) = &spec.matcher {
                group.insert("matcher".into(), json!(matcher));
            }
            group.insert("hooks".into(), Value::Array(vec![Value::Object(hook)]));
            event_map(&[event], Value::Array(vec![Value::Object(group)]))
        }
        HookShape::Flat { event } => {
            let mut group = Map::new();
            if let Some(matcher) = &spec.matcher {
                group.insert("matcher".into(), json!(matcher));
            }
            group.insert("command".into(), json!(spec.command));
            if let Some(timeout) = spec.timeout {
                group.insert("timeout".into(), json!(timeout));
            }
            event_map(&[event], Value::Array(vec![Value::Object(group)]))
        }
        HookShape::CommandOnly { events } => {
            let entry = Value::Array(vec![json!({ "command": spec.command })]);
            event_map(events, entry)
        }
        HookShape::CrossShell { event } => {
            let entry = json!({
                "type": "command",
                "bash": spec.command,
                "powershell": spec.command,
            });
            event_map(&[event], Value::Array(vec![entry]))
        }
    }
}

/// Render `spec` on a [`native_hook`] event: the nested group shape Claude Code
/// and Codex read, under `native.event`, with `native.matcher` in place of the
/// entry's own when oneharness supplies one. `None` for any other shape — no
/// harness [`native_hook`] maps uses one.
#[must_use]
pub fn render_native(spec: &HookSpec, shape: HookShape, native: NativeHook) -> Option<Value> {
    let HookShape::Nested { with_timeout, .. } = shape else {
        return None;
    };
    let spec = HookSpec {
        matcher: native
            .matcher
            .map(str::to_string)
            .or_else(|| spec.matcher.clone()),
        ..spec.clone()
    };
    Some(render(
        &spec,
        HookShape::Nested {
            event: native.event,
            with_timeout,
        },
    ))
}

/// Where an event hook lands in one harness's hook binding: the rendered
/// value, the key path it nests under in the file, and the seed a dedicated
/// file starts from when absent, beside the binding they came from: what
/// [`place_native`] returns.
#[derive(Clone)]
pub struct NativePlacement<'a> {
    /// The binding the hook is written through.
    pub binding: &'a HookBinding,
    /// What [`render_native`] lays out for the event, before nesting.
    pub value: Value,
    /// The keys the value nests under at the file's top level.
    pub path: &'static [&'static str],
    /// The text a dedicated hooks file is created with when absent.
    pub seed: Option<&'static str>,
}

/// Place `spec` on `native` in a harness's hook `binding`. Only a JSON
/// binding (shared or dedicated file) with the nested group shape can carry a
/// native event, so an absent binding, a plugin-delivered one or any other
/// shape is `Err`, with the reason a sync reports under `unsupported_hooks`.
///
/// No registry harness [`native_hook`] maps reaches that `Err` today — Claude
/// Code and Codex both bind a nested JSON file — so it guards a caller-built
/// spec, and `tests/hook_events.rs` drives each refusal from the public API.
///
/// # Errors
///
/// Why `binding` cannot carry a native event.
pub fn place_native<'a>(
    spec: &HookSpec,
    binding: Option<&'a HookBinding>,
    native: NativeHook,
) -> Result<NativePlacement<'a>, String> {
    let Some(binding) = binding else {
        return Err("the harness declares no hook binding".to_string());
    };
    let (shape, path, seed) = match binding {
        HookBinding::SameFile { shape, path } => (*shape, *path, None),
        HookBinding::File {
            shape, path, seed, ..
        } => (*shape, *path, *seed),
        HookBinding::GoosePlugin { .. } | HookBinding::JsPlugin { .. } => {
            return Err("the harness delivers hooks through a plugin".to_string())
        }
    };
    let value = render_native(spec, shape, native).ok_or_else(|| {
        format!(
            "the harness's hook shape has no `{}` event group",
            native.event
        )
    })?;
    Ok(NativePlacement {
        binding,
        value,
        path,
        seed,
    })
}

/// Map each event name to a clone of `entries` (the same hook lands on every
/// event a harness gates with — e.g. Cursor's three `before*` events).
fn event_map(events: &[&str], entries: Value) -> Value {
    let mut map = Map::new();
    for event in events {
        map.insert((*event).to_string(), entries.clone());
    }
    Value::Object(map)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The nested `{matcher, hooks:[{type, command}]}` shape Codex and Qwen read —
    /// no timeout in their schema, so a provided timeout is dropped.
    #[test]
    fn nested_without_timeout_drops_timeout() {
        let spec = HookSpec {
            command: "guard hook codex".into(),
            matcher: Some("Bash".into()),
            timeout: Some(10),
            plugin_name: None,
            description: None,
        };
        let shape = HookShape::Nested {
            event: "PreToolUse",
            with_timeout: false,
        };
        assert_eq!(
            render(&spec, shape),
            json!({
                "PreToolUse": [
                    {
                        "matcher": "Bash",
                        "hooks": [ { "type": "command", "command": "guard hook codex" } ],
                    }
                ]
            }),
            "timeout must be dropped for a shape whose schema has no timeout",
        );
    }

    /// Claude Code and Goose are the nested shapes that *do* carry a per-hook
    /// timeout, emitted when the spec provides one.
    #[test]
    fn nested_with_timeout_keeps_timeout() {
        let spec = HookSpec {
            command: "guard hook claude-code".into(),
            matcher: Some("Bash".into()),
            timeout: Some(10),
            plugin_name: None,
            description: None,
        };
        let shape = HookShape::Nested {
            event: "PreToolUse",
            with_timeout: true,
        };
        assert_eq!(
            render(&spec, shape),
            json!({
                "PreToolUse": [
                    {
                        "matcher": "Bash",
                        "hooks": [
                            { "type": "command", "command": "guard hook claude-code", "timeout": 10 }
                        ],
                    }
                ]
            }),
        );
    }

    /// Crush's flat group: command and timeout sit directly on the entry.
    #[test]
    fn flat_matches_crush_shape() {
        let spec = HookSpec {
            command: "guard hook crush".into(),
            matcher: Some("bash".into()),
            timeout: Some(10),
            plugin_name: None,
            description: None,
        };
        assert_eq!(
            render(
                &spec,
                HookShape::Flat {
                    event: "PreToolUse"
                }
            ),
            json!({
                "PreToolUse": [
                    { "matcher": "bash", "command": "guard hook crush", "timeout": 10 }
                ]
            }),
        );
    }

    /// Cursor fans the same command across its three `before*` events plus
    /// `preToolUse` (the one event whose reply can rewrite the tool's input),
    /// with no matcher key.
    #[test]
    fn command_only_matches_cursor_shape() {
        let spec = HookSpec::command("guard hook cursor");
        let shape = HookShape::CommandOnly {
            events: &[
                "beforeShellExecution",
                "beforeReadFile",
                "beforeMCPExecution",
                "preToolUse",
            ],
        };
        assert_eq!(
            render(&spec, shape),
            json!({
                "beforeShellExecution": [ { "command": "guard hook cursor" } ],
                "beforeReadFile": [ { "command": "guard hook cursor" } ],
                "beforeMCPExecution": [ { "command": "guard hook cursor" } ],
                "preToolUse": [ { "command": "guard hook cursor" } ],
            }),
        );
    }

    /// Copilot carries the one command under both `bash` and `powershell`.
    #[test]
    fn cross_shell_matches_copilot_shape() {
        let spec = HookSpec::command("guard hook copilot");
        assert_eq!(
            render(
                &spec,
                HookShape::CrossShell {
                    event: "preToolUse"
                }
            ),
            json!({
                "preToolUse": [
                    {
                        "type": "command",
                        "bash": "guard hook copilot",
                        "powershell": "guard hook copilot",
                    }
                ]
            }),
        );
    }

    /// A spec with no matcher omits the key entirely (the harness treats an
    /// absent matcher as match-all) rather than emitting `null` or `""`.
    #[test]
    fn absent_matcher_is_omitted_not_nulled() {
        let spec = HookSpec::command("guard hook claude-code");
        let nested = render(
            &spec,
            HookShape::Nested {
                event: "PreToolUse",
                with_timeout: false,
            },
        );
        let group = &nested["PreToolUse"][0];
        assert!(
            group.get("matcher").is_none(),
            "absent matcher must not appear: {group}",
        );
        let flat = render(
            &spec,
            HookShape::Flat {
                event: "PreToolUse",
            },
        );
        assert!(flat["PreToolUse"][0].get("matcher").is_none());
    }

    /// The events beyond `pre-tool` land on Claude Code's and Codex's native
    /// events, the question tool matched by its own name; every other harness
    /// names why it has none, and `pre-tool` keeps the shape's own placement.
    #[test]
    fn native_hooks_map_each_event_for_claude_code_and_codex_only() {
        let hook = |id, event| native_hook(id, event).map(|n| n.map(|n| (n.event, n.matcher)));
        for (id, question) in [
            ("claude-code", "AskUserQuestion"),
            ("codex", "request_user_input"),
        ] {
            assert_eq!(hook(id, HookEvent::PreTool), Ok(None));
            assert_eq!(
                hook(id, HookEvent::PostTool),
                Ok(Some(("PostToolUse", None)))
            );
            assert_eq!(
                hook(id, HookEvent::UserPrompt),
                Ok(Some(("UserPromptSubmit", None)))
            );
            assert_eq!(
                hook(id, HookEvent::UserAnswer),
                Ok(Some(("PostToolUse", Some(question))))
            );
            assert_eq!(hook(id, HookEvent::TurnEnd), Ok(Some(("Stop", None))));
        }
        assert_eq!(hook("goose", HookEvent::PreTool), Ok(None));
        let reason = native_hook("goose", HookEvent::TurnEnd).unwrap_err();
        assert!(reason.contains("`turn-end`"), "{reason}");
    }

    /// Installation and recording read one vocabulary, and this holds it to
    /// what each harness really sends: for every recording harness and every
    /// event it installs, the payload captured from a real session of that
    /// event names the native event (and, for `user-answer`, the tool) the
    /// entry is installed under, and the recorder reads that payload as what
    /// the event is for. The registry's pre-tool hook is installed under the
    /// pre-tool event the recorder reads.
    #[test]
    fn each_installed_event_is_the_one_whose_captured_payload_records_it() {
        use crate::domain::harness::{self, HookBinding};
        use crate::domain::recorded::{parse_payload, PayloadAction};

        let captured = |name: &str| -> Vec<u8> {
            let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../tests/fixtures/hook-payloads")
                .join(name);
            std::fs::read(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
        };
        for (harness, prompt, tool, answer, stop) in [
            (
                "claude-code",
                "claude-code-user-prompt-submit.json",
                "claude-code-post-tool-use-bash.json",
                "claude-code-post-tool-use-ask-user-question.json",
                "claude-code-stop.json",
            ),
            (
                "codex",
                "codex-user-prompt-submit.json",
                "codex-post-tool-use-bash.json",
                "codex-post-tool-use-request-user-input.json",
                "codex-stop.json",
            ),
        ] {
            for (event, fixture) in [
                (HookEvent::UserPrompt, prompt),
                (HookEvent::PostTool, tool),
                (HookEvent::UserAnswer, answer),
                (HookEvent::TurnEnd, stop),
            ] {
                let bytes = captured(fixture);
                let payload: Value = serde_json::from_slice(&bytes).unwrap();
                let installed = native_hook(harness, event).unwrap().unwrap();
                assert_eq!(
                    payload["hook_event_name"],
                    installed.event(),
                    "{harness} {fixture}"
                );
                if let Some(matcher) = installed.matcher() {
                    assert_eq!(payload["tool_name"], matcher, "{harness} {fixture}");
                }
                let action = parse_payload(harness, &bytes).unwrap().action;
                let recorded = match (&action, event) {
                    (PayloadAction::Prompt(_), HookEvent::UserPrompt) => true,
                    (PayloadAction::Tool(tool), HookEvent::UserAnswer) => {
                        !tool.answers().is_empty()
                    }
                    (PayloadAction::Tool(tool), HookEvent::PostTool) => tool.answers().is_empty(),
                    (PayloadAction::TurnEnd, HookEvent::TurnEnd) => true,
                    _ => false,
                };
                assert!(recorded, "{harness} {fixture}: {action:?}");
            }
            let shape = match harness::by_id(harness).unwrap().hooks {
                Some(HookBinding::SameFile { shape, .. } | HookBinding::File { shape, .. }) => {
                    shape
                }
                _ => panic!("{harness}: no nested hook file binding"),
            };
            let HookShape::Nested { event, .. } = shape else {
                panic!("{harness}: {shape:?}");
            };
            let pre_tool = captured(&format!("{harness}-pre-tool-use-bash.json"));
            let payload: Value = serde_json::from_slice(&pre_tool).unwrap();
            assert_eq!(
                payload["hook_event_name"], event,
                "{harness}: the pre-tool hook installs under its payload's event"
            );
            let action = parse_payload(harness, &pre_tool).unwrap().action;
            assert!(
                matches!(action, PayloadAction::Tool(_)),
                "{harness}: the pre-tool payload records its call: {action:?}"
            );
        }
        for spec in harness::all() {
            assert_eq!(
                native_vocabulary(spec.id).is_some(),
                RECORDING_HARNESSES.contains(&spec.id),
                "{}",
                spec.id
            );
        }
    }

    /// The README's event table is what a person configures from, so each row
    /// is held to what [`native_hook`] installs for Claude Code and Codex.
    #[test]
    fn the_readme_event_table_names_each_native_hook() {
        let readme = include_str!("../../../../README.md");
        let events = [
            HookEvent::PreTool,
            HookEvent::PostTool,
            HookEvent::UserPrompt,
            HookEvent::UserAnswer,
            HookEvent::TurnEnd,
        ];
        for event in events {
            let row = readme
                .lines()
                .find(|line| line.starts_with(&format!("| `{}` |", event.as_str())))
                .unwrap_or_else(|| {
                    panic!("README has no event-table row for `{}`", event.as_str())
                });
            let cells: Vec<&str> = row.split('|').map(str::trim).collect();
            for (cell, harness) in [(cells[3], "claude-code"), (cells[4], "codex")] {
                let expected = match native_hook(harness, event).unwrap() {
                    None => "`PreToolUse`".to_string(),
                    Some(NativeHook {
                        event,
                        matcher: None,
                    }) => format!("`{event}`"),
                    Some(NativeHook {
                        event,
                        matcher: Some(matcher),
                    }) => format!("`{event}` matched to `{matcher}`"),
                };
                assert_eq!(cell, expected, "{harness}: {row}");
            }
        }
    }

    /// A native render is the nested group under the native event, with the
    /// question tool's matcher where oneharness supplies one and the entry's
    /// own otherwise; a non-nested shape has no native render.
    #[test]
    fn render_native_places_the_group_under_the_native_event() {
        let spec = HookSpec {
            matcher: Some("Bash".into()),
            timeout: Some(5),
            ..HookSpec::command("record claude-code")
        };
        let shape = HookShape::Nested {
            event: "PreToolUse",
            with_timeout: true,
        };
        let post = NativeHook {
            event: "PostToolUse",
            matcher: None,
        };
        assert_eq!(
            render_native(&spec, shape, post),
            Some(json!({ "PostToolUse": [ {
                "matcher": "Bash",
                "hooks": [ { "type": "command", "command": "record claude-code", "timeout": 5 } ],
            } ] }))
        );
        let answer = NativeHook {
            event: "PostToolUse",
            matcher: Some("AskUserQuestion"),
        };
        let bare = HookSpec::command("record claude-code");
        assert_eq!(
            render_native(&bare, shape, answer).unwrap()["PostToolUse"][0]["matcher"],
            "AskUserQuestion"
        );
        assert_eq!(
            render_native(
                &bare,
                HookShape::Flat {
                    event: "PreToolUse"
                },
                post
            ),
            None
        );
    }

    /// An absent timeout on a timeout-bearing shape omits the key, leaving the
    /// harness to apply its own default.
    #[test]
    fn absent_timeout_is_omitted() {
        let spec = HookSpec {
            command: "guard hook goose".into(),
            matcher: None,
            timeout: None,
            plugin_name: None,
            description: None,
        };
        let rendered = render(
            &spec,
            HookShape::Nested {
                event: "PreToolUse",
                with_timeout: true,
            },
        );
        assert!(rendered["PreToolUse"][0]["hooks"][0]
            .get("timeout")
            .is_none());
    }
}
