//! A confidentiality domain's boundary against agents outside it: what a tool
//! call may not name, and the per-run rules that say so to each harness.
//!
//! Pure. Resolving each declared domain's paths (environment-held roots and
//! keys, canonical spellings) is the `io` layer's
//! (`io::confidentiality::guarded`); this module decides over the result.
//!
//! Isolation is per target domain: a process inside domain A is held out of
//! every other declared domain exactly as a process outside all of them is.

use crate::domain::hooks::{self, HookShape, HookSpec};
use serde_json::{json, Value};

/// The one reason a deny carries. It names no path, domain or command: a deny
/// is an outward string, held to classification alone.
pub const DENY_REASON: &str = "blocked by a confidentiality domain boundary";

/// The executables a Codex rule forbids from taking a guarded path as their
/// first argument. A `prefix_rule` matches whole leading tokens only, so this
/// stops the plain spelling and nothing more; `domain guard` is what matches a
/// path anywhere in a call.
const PATH_READERS: [&str; 12] = [
    "cat", "ls", "head", "tail", "less", "cp", "mv", "rm", "grep", "find", "tar", "cd",
];

/// One declared domain as the boundary sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Guarded {
    pub name: String,
    /// The root, key file and `protect` paths, each in every spelling that
    /// names it (declared, canonical, home-relative).
    pub paths: Vec<String>,
    /// The keyring service holding the key, when the key is a keyring entry.
    pub keyring_service: Option<String>,
}

/// The domains a process inside `own` (or outside every domain) is held out of.
pub fn others<'a>(
    domains: &'a [Guarded],
    own: Option<&'a str>,
) -> impl Iterator<Item = &'a Guarded> {
    domains
        .iter()
        .filter(move |domain| Some(domain.name.as_str()) != own)
}

fn word_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b'.')
}

/// Whether `text` names `path` or anything beneath it: the path followed by
/// the end of a word, so `/d/phi` is not named by `/d/phi-2`.
fn names_path(text: &str, path: &str) -> bool {
    !path.is_empty()
        && text.match_indices(path).any(|(start, _)| {
            text.as_bytes()
                .get(start + path.len())
                .is_none_or(|next| !word_byte(*next))
        })
}

/// Whether `text` holds `word` as a whole word.
fn names_word(text: &str, word: &str) -> bool {
    !word.is_empty()
        && text.match_indices(word).any(|(start, _)| {
            let bytes = text.as_bytes();
            let before = start.checked_sub(1).and_then(|index| bytes.get(index));
            let after = bytes.get(start + word.len());
            before.is_none_or(|byte| !word_byte(*byte))
                && after.is_none_or(|byte| !word_byte(*byte) || *byte == b'.')
        })
}

/// Whether `text` runs an OS keyring lookup: Secret Service's `secret-tool`,
/// macOS's `security find-generic-password`, or Windows' `cmdkey`.
fn keyring_lookup(text: &str) -> bool {
    names_word(text, "secret-tool")
        || names_word(text, "cmdkey")
        || (names_word(text, "security") && names_word(text, "find-generic-password"))
}

fn strings<'a>(value: &'a Value, found: &mut Vec<&'a str>) {
    match value {
        Value::String(text) => found.push(text),
        Value::Array(items) => items.iter().for_each(|item| strings(item, found)),
        Value::Object(fields) => fields.values().for_each(|field| strings(field, found)),
        _ => {}
    }
}

/// Whether the tool call in hook `payload` crosses a boundary the calling
/// process, inside `own` or outside every domain, is held behind: its input
/// names a path of another declared domain, or runs a keyring lookup other
/// than one naming the keyring service of `own` and no other domain's.
///
/// The input is the payload's `tool_input`; a payload without one is read
/// whole, so a shape this does not know is still held to the same rule.
#[must_use]
pub fn denies(payload: &Value, domains: &[Guarded], own: Option<&str>) -> bool {
    let mut texts = Vec::new();
    strings(payload.get("tool_input").unwrap_or(payload), &mut texts);
    let service = |domain: &'_ Guarded| domain.keyring_service.clone();
    let own_service = domains
        .iter()
        .find(|domain| Some(domain.name.as_str()) == own)
        .and_then(service);
    texts.into_iter().any(|text| {
        let path = others(domains, own)
            .flat_map(|domain| &domain.paths)
            .any(|path| names_path(text, path));
        let own_named = own_service
            .as_deref()
            .is_some_and(|own| names_word(text, own));
        let other_named = others(domains, own)
            .filter_map(service)
            .any(|other| names_word(text, &other));
        let keyring = keyring_lookup(text) && (!own_named || other_named);
        path || keyring
    })
}

/// The command a harness's pre-tool hook runs to ask the guard.
#[must_use]
pub fn guard_command(exe: &str, format: &str) -> String {
    format!("{exe} domain guard --format {format}")
}

/// Claude Code's per-run settings holding a process inside `own` out of every
/// other declared domain: a `Read` and an `Edit` deny for each guarded path
/// and everything beneath it, and the guard as a `PreToolUse` hook. `None`
/// when no other domain is declared.
#[must_use]
pub fn claude_settings(domains: &[Guarded], own: Option<&str>, guard: &str) -> Option<Value> {
    let mut deny = Vec::new();
    for path in others(domains, own).flat_map(|domain| &domain.paths) {
        // Claude Code spells an absolute filesystem path `//<path>`.
        let rooted = format!("//{}", path.replace('\\', "/").trim_start_matches('/'));
        for tool in ["Read", "Edit"] {
            deny.push(format!("{tool}({rooted})"));
            deny.push(format!("{tool}({rooted}/**)"));
        }
    }
    others(domains, own).next()?;
    Some(json!({
        "permissions": { "deny": deny },
        "hooks": hooks::render(
            &HookSpec::command(guard),
            HookShape::Nested { event: "PreToolUse", with_timeout: false },
        ),
    }))
}

/// The Codex exec-policy statements of the same isolation: each keyring
/// lookup command forbidden, and each [`PATH_READERS`] executable forbidden
/// from taking a guarded path as its first argument. Empty when no other
/// domain is declared. A path holding a control character has no Starlark
/// literal and is left to the guard.
#[must_use]
pub fn codex_rules(domains: &[Guarded], own: Option<&str>) -> String {
    if others(domains, own).next().is_none() {
        return String::new();
    }
    let literal = |text: &str| Value::String(text.to_string()).to_string();
    let mut rules = String::from("\n# Confidentiality domain boundary.\n");
    for lookup in [
        vec!["secret-tool"],
        vec!["security", "find-generic-password"],
        vec!["cmdkey"],
    ] {
        let pattern: Vec<String> = lookup.into_iter().map(literal).collect();
        rules.push_str(&format!(
            "prefix_rule(pattern=[{}], decision=\"forbidden\")\n",
            pattern.join(", ")
        ));
    }
    let readers: Vec<String> = PATH_READERS.iter().map(|reader| literal(reader)).collect();
    for path in others(domains, own).flat_map(|domain| &domain.paths) {
        if path.chars().any(char::is_control) {
            continue;
        }
        rules.push_str(&format!(
            "prefix_rule(pattern=[[{}], {}], decision=\"forbidden\")\n",
            readers.join(", "),
            literal(path)
        ));
    }
    rules
}

/// The Codex `hooks.json` document registering the guard as a `PreToolUse`
/// hook, merged over `existing` (the home's own hooks file, when it has one).
#[must_use]
pub fn codex_hooks(existing: Option<&Value>, guard: &str) -> Value {
    let ours = json!({
        "hooks": hooks::render(
            &HookSpec::command(guard),
            HookShape::Nested { event: "PreToolUse", with_timeout: false },
        ),
    });
    match existing {
        Some(existing) => crate::domain::sync::deep_merge(existing, &ours),
        None => ours,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn domains() -> Vec<Guarded> {
        vec![
            Guarded {
                name: "a".into(),
                paths: vec!["/d/a".into(), "/keys/a".into()],
                keyring_service: Some("svc-a".into()),
            },
            Guarded {
                name: "a-2".into(),
                paths: vec!["/d/a-2".into()],
                keyring_service: Some("svc-a-2".into()),
            },
        ]
    }

    fn call(command: &str) -> Value {
        json!({"tool_name": "Bash", "tool_input": {"command": command}})
    }

    #[test]
    fn a_path_is_named_only_at_a_word_end_and_only_across_a_boundary() {
        let domains = domains();
        for (command, own, denied) in [
            ("cat /d/a/history/x", None, true),
            ("cat /d/a", None, true),
            ("cat '/keys/a'", Some("a-2"), true),
            ("cat /d/a/history/x", Some("a"), false),
            // A sibling whose name extends another's is its own domain.
            ("ls /d/a-2/live", Some("a-2"), false),
            ("ls /d/a-2/live", Some("a"), true),
            ("ls /d/about", None, false),
        ] {
            assert_eq!(denies(&call(command), &domains, own), denied, "{command}");
        }
        // A payload with no `tool_input` is read whole.
        assert!(denies(&json!({"args": ["/d/a/key"]}), &domains, None));
        assert!(!denies(
            &json!({"tool_input": {"n": 1}, "cwd": "/d/a"}),
            &domains,
            None
        ));
    }

    #[test]
    fn a_keyring_lookup_passes_only_inside_the_domain_whose_service_it_names() {
        let domains = domains();
        for (command, own, denied) in [
            ("secret-tool lookup service svc-a", None, true),
            ("secret-tool lookup service svc-a", Some("a"), false),
            ("secret-tool lookup service svc-a-2", Some("a"), true),
            ("secret-tool lookup service svc-a-2", Some("a-2"), false),
            ("secret-tool search --all", Some("a"), true),
            (
                "security find-generic-password -s svc-a -w",
                Some("a"),
                false,
            ),
            ("security find-generic-password -s svc-a -w", None, true),
            ("security list-keychains", None, false),
            ("cmdkey.exe /list", Some("a"), true),
            ("echo my-secret-tool-notes", None, false),
        ] {
            assert_eq!(denies(&call(command), &domains, own), denied, "{command}");
        }
    }

    #[test]
    fn each_harness_is_handed_every_other_domains_paths_and_none_of_its_own() {
        let domains = domains();
        let settings = claude_settings(&domains, Some("a"), "oh domain guard").unwrap();
        assert_eq!(
            settings["permissions"]["deny"],
            json!([
                "Read(//d/a-2)",
                "Read(//d/a-2/**)",
                "Edit(//d/a-2)",
                "Edit(//d/a-2/**)"
            ])
        );
        assert_eq!(
            settings["hooks"]["PreToolUse"][0]["hooks"][0]["command"],
            "oh domain guard"
        );
        let rules = codex_rules(&domains, Some("a"));
        assert!(rules.contains("\"/d/a-2\"], decision=\"forbidden\""));
        assert!(!rules.contains("\"/d/a\""));
        assert!(rules.contains("prefix_rule(pattern=[\"secret-tool\"], decision=\"forbidden\")"));
        let one = &domains[..1];
        assert_eq!(claude_settings(one, Some("a"), "g"), None);
        assert_eq!(codex_rules(one, Some("a")), "");
        let merged = codex_hooks(
            Some(
                &json!({"hooks": {"PreToolUse": [{"hooks": [{"type": "command", "command": "mine"}]}]}}),
            ),
            "oh domain guard",
        );
        assert_eq!(merged["hooks"]["PreToolUse"].as_array().unwrap().len(), 2);
    }
}
