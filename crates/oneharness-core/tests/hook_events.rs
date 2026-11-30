//! The hook-event surface driven from *outside* the crate, the way a sibling
//! tool links it: `oneharness-core` publishes `hook_specs_for` + `install` so a
//! consumer (allowlister) can install its own pre-tool gate, and
//! `place_native` decides which hook bindings can carry a native event.

use oneharness_core::domain::config::parse;
use oneharness_core::domain::harness::{by_id, HookBinding};
use oneharness_core::domain::harness::{HarnessSpec, LargeInput};
use oneharness_core::domain::hooks::{native_hook, place_native, HookEvent, HookShape, HookSpec};
use oneharness_core::io::hooks::{install, install_event, EventInstall, Scope};
use oneharness_core::io::scratch::ScratchDir;
use serde_json::Value;

/// A config holding a pre-tool gate beside an entry for each other event.
const MIXED: &str = r#"
[[sync.hooks]]
command = "gate {harness}"
matcher = "Bash"

[[sync.hooks]]
command = "record {harness}"
event = "user-prompt"

[[sync.hooks]]
command = "after {harness}"
event = "post-tool"

[[sync.hooks]]
command = "answer {harness}"
event = "user-answer"

[[sync.hooks]]
command = "done {harness}"
event = "turn-end"
"#;

/// A consumer installing every spec `hook_specs_for` gives it gets its
/// pre-tool gate and nothing else: an entry naming another event never lands
/// on `PreToolUse`, where it would run before every tool call.
#[test]
fn hook_specs_for_installs_only_the_pre_tool_entries() {
    let config = parse(MIXED).expect("config parses");
    let specs = config.sync.hook_specs_for("claude-code");
    assert_eq!(
        specs.iter().map(|s| s.command.as_str()).collect::<Vec<_>>(),
        ["gate claude-code"]
    );

    let dir = ScratchDir::new("hook-events-legacy").unwrap();
    let claude = by_id("claude-code").unwrap();
    for spec in &specs {
        install(Scope::Project(dir.path()), claude, spec, false).expect("install succeeds");
    }
    let text = std::fs::read_to_string(dir.path().join(".claude/settings.json")).unwrap();
    let hooks = serde_json::from_str::<Value>(&text).unwrap()["hooks"].clone();
    let events: Vec<_> = hooks.as_object().unwrap().keys().cloned().collect();
    assert_eq!(events, ["PreToolUse"]);
    let commands: Vec<_> = hooks["PreToolUse"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|group| group["hooks"].as_array().unwrap().clone())
        .map(|hook| hook["command"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(commands, ["gate claude-code"]);

    // Every entry is still there for a caller that installs by event.
    assert_eq!(config.sync.event_hook_specs_for("claude-code").len(), 5);
}

/// Only a nested JSON binding carries a native event; every other binding is
/// refused with its reason, which sync reports under `unsupported_hooks`.
#[test]
fn place_native_refuses_every_binding_but_a_nested_json_file() {
    let spec = HookSpec::command("record claude-code");
    let native = native_hook("claude-code", HookEvent::TurnEnd)
        .unwrap()
        .expect("claude-code has a turn-end event");
    let refusal = |binding: Option<&HookBinding>| match place_native(&spec, binding, native) {
        Ok(_) => panic!("binding should be refused"),
        Err(reason) => reason,
    };

    assert_eq!(refusal(None), "the harness declares no hook binding");
    let goose = HookBinding::GoosePlugin {
        shape: HookShape::Nested {
            event: "PreToolUse",
            with_timeout: true,
        },
        plugins_dir: ".goose/plugins",
        manifest: "{}",
        path: &["hooks"],
    };
    assert_eq!(
        refusal(Some(&goose)),
        "the harness delivers hooks through a plugin"
    );
    let js = HookBinding::JsPlugin {
        plugin_dir: ".opencode/plugin",
        template: "",
    };
    assert_eq!(
        refusal(Some(&js)),
        "the harness delivers hooks through a plugin"
    );
    let flat = HookBinding::SameFile {
        shape: HookShape::Flat {
            event: "PreToolUse",
        },
        path: &["hooks"],
    };
    assert_eq!(
        refusal(Some(&flat)),
        "the harness's hook shape has no `Stop` event group"
    );

    let nested = by_id("codex").unwrap().hooks.as_ref();
    let placed = place_native(&spec, nested, native).expect("a nested file carries Stop");
    assert_eq!(
        placed.value["Stop"][0]["hooks"][0]["command"],
        "record claude-code"
    );
    assert_eq!(placed.path, ["hooks"]);
}

/// A caller-built spec whose binding cannot carry a native event installs
/// nothing for it, and `install_event` reports why — naming the harness and
/// the event — rather than failing the sync or skipping it silently.
#[test]
fn install_event_reports_a_binding_with_no_native_event_and_writes_nothing() {
    // Claude Code with no hook binding; its sync and large-input specs are
    // not `Copy`, and nothing an unsupported install reads.
    let unbound = HarnessSpec {
        hooks: None,
        sync: None,
        large_input: LargeInput::NONE,
        ..*by_id("claude-code").unwrap()
    };
    let dir = ScratchDir::new("hook-events-unbound").unwrap();
    let hook = HookSpec::command("record claude-code");
    let outcome = install_event(
        Scope::Project(dir.path()),
        &unbound,
        &hook,
        HookEvent::TurnEnd,
        false,
    )
    .expect("an unsupported event is data, not an error");
    assert_eq!(
        outcome,
        EventInstall::Unsupported {
            reason: "harness `claude-code` has no `turn-end` event: the harness declares no hook \
                     binding"
                .to_string()
        }
    );
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
}
