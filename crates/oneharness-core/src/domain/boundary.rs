//! A confidentiality domain's boundary against agents outside it: what a tool
//! call may not name, and the per-run rules that say so to each harness.
//!
//! Pure. Resolving each declared domain's paths (environment-held roots and
//! keys, canonical spellings) is the `io` layer's
//! (`io::confidentiality::guarded`); this module decides over the result.
//!
//! Isolation is per target domain: a process inside domain A is held out of
//! every other declared domain exactly as a process outside all of them is.

use crate::domain::config::DomainName;
use crate::domain::hooks::{self, HookShape, HookSpec};
use serde_json::{json, Value};

/// The one reason a deny carries. It names no path, domain or command: a deny
/// is an outward string, held to classification alone.
pub const DENY_REASON: &str = "blocked by a confidentiality domain boundary";

/// The file commands a Codex rule forbids from taking a guarded path as their
/// first argument. A `prefix_rule` matches whole leading tokens only, so this
/// stops the plain spelling and nothing more; `domain guard` is what matches a
/// path anywhere in a call.
const PATH_COMMANDS: [&str; 12] = [
    "cat", "ls", "head", "tail", "less", "cp", "mv", "rm", "grep", "find", "tar", "cd",
];

/// The macOS `security` subcommands that read or export what a keychain
/// holds: an item's secret (`find-generic-password`, `find-internet-password`,
/// `find-key`), a whole keychain's (`dump-keychain`), or its keys and
/// identities (`export`). The guard denies each, the own domain's plain
/// `find-generic-password -s <its service>` lookup excepted, and each is a
/// forbidden Codex `prefix_rule`.
pub const SECURITY_SECRET_READS: [&str; 5] = [
    "find-generic-password",
    "find-internet-password",
    "find-key",
    "dump-keychain",
    "export",
];

/// Whether this platform's filesystems name a path case-insensitively by
/// default — APFS on macOS and NTFS on Windows — so that `/D/PHI` reaches
/// `/d/phi`. There the guard matches a guarded path, and the keyring lookup
/// commands, in any letter case; on Linux it matches them exactly, as the
/// filesystem does. A compile-time fact about the build, never a probe.
pub const PATHS_CASE_INSENSITIVE: bool = cfg!(any(target_os = "macos", windows));

/// One spelling of a guarded path: never empty, and free of control
/// characters, so it is something a tool input can name and a rule can quote.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GuardedPath(String);

impl GuardedPath {
    /// `spelling` as a guarded path, or `None` when it is not one.
    #[must_use]
    pub fn new(spelling: &str) -> Option<Self> {
        (!spelling.is_empty() && !spelling.chars().any(char::is_control))
            .then(|| Self(spelling.to_string()))
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// The service a domain's keyring entry is stored under: never empty, and free
/// of control characters, so a lookup command can name it as a word.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyringService(String);

impl KeyringService {
    /// `service` as a keyring service, or `None` when it is not one.
    #[must_use]
    pub fn new(service: &str) -> Option<Self> {
        (!service.is_empty() && !service.chars().any(char::is_control))
            .then(|| Self(service.to_string()))
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// One declared domain as the boundary sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Guarded {
    pub name: DomainName,
    /// The root, key file and `protect` paths, each in every spelling that
    /// names it (declared, canonical, home-relative).
    pub paths: Vec<GuardedPath>,
    /// The keyring service holding the key, when the key is a keyring entry.
    pub keyring_service: Option<KeyringService>,
}

/// The domains a process inside `own` (or outside every domain) is held out of.
pub fn others<'a>(
    domains: &'a [Guarded],
    own: Option<&'a DomainName>,
) -> impl Iterator<Item = &'a Guarded> {
    domains
        .iter()
        .filter(move |domain| Some(&domain.name) != own)
}

fn word_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b'.')
}

/// Whether `text` names `path` or anything beneath it: the path followed by
/// the end of a word, so `/d/phi` is not named by `/d/phi-2`.
fn names_path(text: &str, path: &GuardedPath) -> bool {
    let path = path.as_str();
    text.match_indices(path).any(|(start, _)| {
        text.as_bytes()
            .get(start + path.len())
            .is_none_or(|next| !word_byte(*next))
    })
}

/// Whether `text` holds `word` as a whole word: `svc-a` is named by neither
/// `svc-a-2` nor `svc-a.other`.
fn names_word(text: &str, word: &str) -> bool {
    !word.is_empty()
        && text.match_indices(word).any(|(start, _)| {
            let bytes = text.as_bytes();
            let before = start.checked_sub(1).and_then(|index| bytes.get(index));
            let after = bytes.get(start + word.len());
            before.is_none_or(|byte| !word_byte(*byte))
                && after.is_none_or(|byte| !word_byte(*byte))
        })
}

/// Whether `text` runs an OS keyring lookup: Secret Service's `secret-tool`,
/// macOS's `security` with any of [`SECURITY_SECRET_READS`], or Windows'
/// `cmdkey` (by either of its spellings).
fn keyring_lookup(text: &str) -> bool {
    names_word(text, "secret-tool")
        || names_word(text, "cmdkey")
        || names_word(text, "cmdkey.exe")
        || (names_word(text, "security")
            && SECURITY_SECRET_READS
                .iter()
                .any(|subcommand| names_word(text, subcommand)))
}

fn strings<'a>(value: &'a Value, found: &mut Vec<&'a str>) {
    match value {
        Value::String(text) => found.push(text),
        Value::Array(items) => items.iter().for_each(|item| strings(item, found)),
        Value::Object(fields) => fields.values().for_each(|field| strings(field, found)),
        _ => {}
    }
}

/// The characters a lookup's argv may be written in: words, their separators
/// and plain quoting. Anything else (`;`, `|`, `&`, `$`, a backtick, a
/// redirect, a newline) can start a second command or rewrite an argument, so
/// a text holding one is no single lookup.
fn argv_char(character: char) -> bool {
    character.is_ascii_alphanumeric() || " \t_-./:@=+,'\"".contains(character)
}

/// `text` as one plain command's argv, or `None` when it is anything a shell
/// would read as more than that. A word may be wrapped whole in one pair of
/// quotes; a quote anywhere else refuses the text.
fn plain_argv(text: &str) -> Option<Vec<&str>> {
    if !text.chars().all(argv_char) {
        return None;
    }
    text.split_ascii_whitespace()
        .map(|word| {
            let bare = ['\'', '"']
                .into_iter()
                .find_map(|quote| word.strip_prefix(quote)?.strip_suffix(quote))
                .unwrap_or(word);
            (!bare.is_empty() && !bare.contains(['\'', '"'])).then_some(bare)
        })
        .collect()
}

/// Whether `secret-tool`'s arguments are `lookup` over attribute pairs that
/// hold the lookup to `service`: a `service` attribute, every one of them
/// naming it.
fn secret_tool_names(arguments: &[&str], service: &str) -> bool {
    let Some((&"lookup", pairs)) = arguments.split_first() else {
        return false;
    };
    let mut services = pairs
        .chunks(2)
        .filter(|pair| pair[0] == "service")
        .peekable();
    pairs.len() % 2 == 0 && services.peek().is_some() && services.all(|pair| pair[1] == service)
}

/// Whether `security`'s arguments are `find-generic-password` under options
/// that hold the lookup to `service`: only the options the subcommand
/// documents, no keychain operand, and `-s` given, every time naming it.
fn security_names(arguments: &[&str], service: &str) -> bool {
    let Some((&"find-generic-password", mut options)) = arguments.split_first() else {
        return false;
    };
    let mut named = false;
    while let Some((option, rest)) = options.split_first() {
        options = match *option {
            "-g" | "-w" => rest,
            "-s" | "-a" | "-c" | "-C" | "-D" | "-G" | "-j" | "-l" => {
                let Some((value, rest)) = rest.split_first() else {
                    return false;
                };
                if *option == "-s" {
                    if *value != service {
                        return false;
                    }
                    named = true;
                }
                rest
            }
            _ => return false,
        };
    }
    named
}

/// Whether `text` is exactly one keyring lookup held to `service`: a single
/// plain command (nothing chained, substituted or redirected) whose service
/// argument, parsed as the lookup command itself parses it, is `service`. The
/// service appearing elsewhere in the text constrains nothing and passes
/// nothing: `secret-tool search --all; echo svc-a` is no lookup of `svc-a`.
fn looks_up_only(text: &str, service: &KeyringService) -> bool {
    let service = service.as_str();
    match plain_argv(text).as_deref() {
        Some(["secret-tool", arguments @ ..]) => secret_tool_names(arguments, service),
        Some(["security", arguments @ ..]) => security_names(arguments, service),
        Some(["cmdkey" | "cmdkey.exe", target]) => target
            .strip_prefix("/list:")
            .is_some_and(|target| target == service),
        _ => false,
    }
}

/// Whether a tool call with input `tool_input` crosses a boundary the calling
/// process, inside `own` or outside every domain, is held behind: the input
/// names a path of another declared domain, or runs a keyring lookup other
/// than the one plain lookup of the keyring service of `own` that names no
/// other domain's.
#[must_use]
pub fn denies(tool_input: &Value, domains: &[Guarded], own: Option<&DomainName>) -> bool {
    denies_folding(tool_input, domains, own, PATHS_CASE_INSENSITIVE)
}

/// [`denies`], with whether paths and lookup commands are matched in any
/// letter case (`fold`) given rather than this platform's
/// [`PATHS_CASE_INSENSITIVE`], so either platform's matching is testable on
/// every build. The own domain's lookup exception is matched exactly either
/// way: folding only ever denies more.
#[must_use]
pub fn denies_folding(
    tool_input: &Value,
    domains: &[Guarded],
    own: Option<&DomainName>,
    fold: bool,
) -> bool {
    let mut texts = Vec::new();
    strings(tool_input, &mut texts);
    let service = |domain: &'_ Guarded| domain.keyring_service.clone();
    let own_service = domains
        .iter()
        .find(|domain| Some(&domain.name) == own)
        .and_then(service);
    texts.into_iter().any(|text| {
        let folded = fold.then(|| text.to_lowercase());
        let matched = folded.as_deref().unwrap_or(text);
        let path = others(domains, own)
            .flat_map(|domain| &domain.paths)
            .any(|path| {
                if fold {
                    GuardedPath::new(&path.as_str().to_lowercase())
                        .is_some_and(|path| names_path(matched, &path))
                } else {
                    names_path(text, path)
                }
            });
        let own_lookup = own_service
            .as_ref()
            .is_some_and(|own| looks_up_only(text, own));
        let other_named = others(domains, own)
            .filter_map(service)
            .any(|other| names_word(text, other.as_str()));
        let keyring = keyring_lookup(matched) && (!own_lookup || other_named);
        path || keyring
    })
}

/// Claude Code's per-run settings holding a process inside `own` out of every
/// other declared domain: a `Read` and an `Edit` deny for each guarded path
/// and everything beneath it, and the guard as a `PreToolUse` hook.
#[must_use]
pub fn claude_settings(domains: &[Guarded], own: Option<&DomainName>, guard: &str) -> Value {
    let mut deny = Vec::new();
    for path in others(domains, own).flat_map(|domain| &domain.paths) {
        // Claude Code spells an absolute filesystem path `//<path>`.
        let rooted = format!(
            "//{}",
            path.as_str().replace('\\', "/").trim_start_matches('/')
        );
        for tool in ["Read", "Edit"] {
            deny.push(format!("{tool}({rooted})"));
            deny.push(format!("{tool}({rooted}/**)"));
        }
    }
    json!({
        "permissions": { "deny": deny },
        "hooks": hooks::render(
            &HookSpec::command(guard),
            HookShape::Nested { event: "PreToolUse", with_timeout: false },
        ),
    })
}

/// The Codex exec-policy statements of the same isolation: each keyring
/// lookup command forbidden, and each plain file command (`cat`, `ls`, `rm`
/// and the like) forbidden from taking a guarded path as its first argument.
/// A [`GuardedPath`] holds no control character, so its JSON string literal
/// is a Starlark one too.
#[must_use]
pub fn codex_rules(domains: &[Guarded], own: Option<&DomainName>) -> String {
    let literal = |text: &str| Value::String(text.to_string()).to_string();
    let mut rules = String::from("\n# Confidentiality domain boundary.\n");
    let security = SECURITY_SECRET_READS
        .iter()
        .map(|subcommand| vec!["security", subcommand]);
    for lookup in [vec!["secret-tool"]]
        .into_iter()
        .chain(security)
        .chain([vec!["cmdkey"]])
    {
        let pattern: Vec<String> = lookup.into_iter().map(literal).collect();
        rules.push_str(&format!(
            "prefix_rule(pattern=[{}], decision=\"forbidden\")\n",
            pattern.join(", ")
        ));
    }
    let commands: Vec<String> = PATH_COMMANDS
        .iter()
        .map(|command| literal(command))
        .collect();
    for path in others(domains, own).flat_map(|domain| &domain.paths) {
        rules.push_str(&format!(
            "prefix_rule(pattern=[[{}], {}], decision=\"forbidden\")\n",
            commands.join(", "),
            literal(path.as_str())
        ));
    }
    rules
}

/// The `-c` override that hands a Codex run the guard as a `PreToolUse` hook
/// without touching its home: Codex's config carries hooks inline under
/// `hooks.<Event>` (`HooksToml`), and a `-c` value is read as one more
/// config layer (codex-cli 0.159.2 lists it with `source: sessionFlags`), so
/// the home's own `hooks.json` and `config.toml` hooks load beside it. Like
/// any hook nobody reviewed it runs only under the run's hook trust.
#[must_use]
pub fn codex_hook_override(guard: &str) -> String {
    let rendered = hooks::render(
        &HookSpec::command(guard),
        HookShape::Nested {
            event: "PreToolUse",
            with_timeout: false,
        },
    );
    let groups = toml::Value::try_from(&rendered["PreToolUse"])
        .expect("a rendered hook group is plain strings and arrays");
    format!("hooks.PreToolUse={groups}")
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

    fn name(name: &str) -> DomainName {
        DomainName::try_from(name.to_string()).unwrap()
    }

    /// The override is one `key=value` Codex reads back as TOML: the same
    /// command `hooks.json` would carry, its quotes and backslashes intact.
    #[test]
    fn the_codex_hook_override_is_the_hooks_json_group_as_inline_toml() {
        let guard = r#"'/opt/one harness' domain guard --config '/c "x"\y.toml' --format codex"#;
        let given = codex_hook_override(guard);
        let value = given.strip_prefix("hooks.PreToolUse=").unwrap();
        let parsed: toml::Table = toml::from_str(&format!("v = {value}")).unwrap();
        let as_json = serde_json::to_value(&parsed["v"]).unwrap();
        assert_eq!(as_json, codex_hooks(None, guard)["hooks"]["PreToolUse"]);
        assert_eq!(as_json[0]["hooks"][0]["command"], guard);
        assert!(!given.contains('\n'), "one argv word: {given}");
    }

    fn paths(spellings: &[&str]) -> Vec<GuardedPath> {
        spellings
            .iter()
            .map(|spelling| GuardedPath::new(spelling).unwrap())
            .collect()
    }

    fn domains() -> Vec<Guarded> {
        vec![
            Guarded {
                name: name("a"),
                paths: paths(&["/d/a", "/keys/a"]),
                keyring_service: KeyringService::new("svc-a"),
            },
            Guarded {
                name: name("a-2"),
                paths: paths(&["/d/a-2"]),
                keyring_service: KeyringService::new("svc-a-2"),
            },
        ]
    }

    fn call(command: &str) -> Value {
        json!({"command": command})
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
            assert_eq!(
                denies(&call(command), &domains, own.map(name).as_ref()),
                denied,
                "{command}"
            );
        }
        // A guarded path is one a tool input can name and a rule can quote.
        for refused in ["", "/d/a\n", "/d/\u{7}a"] {
            assert_eq!(GuardedPath::new(refused), None, "{refused:?}");
            assert_eq!(KeyringService::new(refused), None, "{refused:?}");
        }
        // Every string of the input is read, however deep it sits.
        assert!(denies(
            &json!({"args": [{"path": "/d/a/key"}]}),
            &domains,
            None
        ));
        assert!(!denies(
            &json!({"count": 1, "flags": [true, null]}),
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
            // A longer name is another service, however it extends this one.
            ("secret-tool lookup service svc-a.other", Some("a"), true),
            ("secret-tool lookup service svc-a_other", Some("a"), true),
            ("secret-tool lookup service svc-a-2", Some("a-2"), false),
            ("secret-tool search --all", Some("a"), true),
            (
                "security find-generic-password -s svc-a -w",
                Some("a"),
                false,
            ),
            ("security find-generic-password -s svc-a -w", None, true),
            ("security list-keychains", None, false),
            // Every subcommand that reads or exports a secret, whatever
            // options precede it, and the own service names none of them.
            (
                "security find-internet-password -s svc-a -w",
                Some("a"),
                true,
            ),
            (
                "security find-internet-password -s host.example -g",
                None,
                true,
            ),
            ("security dump-keychain -d", Some("a"), true),
            ("security -q dump-keychain -d login.keychain", None, true),
            (
                "security export -k login.keychain -t identities",
                Some("a"),
                true,
            ),
            ("security find-key -t private", None, true),
            ("security find-certificate -a", None, false),
            ("cmdkey.exe /list", Some("a"), true),
            ("cmdkey /list:svc-a", Some("a"), false),
            ("cmdkey /list:svc-a /delete:svc-a", Some("a"), true),
            (
                "secret-tool lookup 'service' \"svc-a\" account me",
                Some("a"),
                false,
            ),
            // The service named anywhere but the lookup's own service
            // argument constrains nothing.
            ("secret-tool search --all; echo svc-a", Some("a"), true),
            (
                "secret-tool lookup service svc-a; secret-tool search --all",
                Some("a"),
                true,
            ),
            (
                "secret-tool lookup service svc-a && secret-tool search --all",
                Some("a"),
                true,
            ),
            (
                "secret-tool lookup service svc-a | tee out",
                Some("a"),
                true,
            ),
            (
                "secret-tool lookup service $(echo x) svc-a",
                Some("a"),
                true,
            ),
            (
                "secret-tool lookup service svc-a\nsecret-tool search --all",
                Some("a"),
                true,
            ),
            ("secret-tool lookup account svc-a", Some("a"), true),
            (
                "secret-tool lookup service other account svc-a",
                Some("a"),
                true,
            ),
            (
                "secret-tool lookup service svc-a service other",
                Some("a"),
                true,
            ),
            ("secret-tool lookup service svc-a account", Some("a"), true),
            ("secret-tool lookup service 'svc-a", Some("a"), true),
            ("secret-tool lookup", Some("a"), true),
            ("secret-tool search service svc-a", Some("a"), true),
            ("env secret-tool lookup service svc-a", Some("a"), true),
            (
                "security find-generic-password -a svc-a -w",
                Some("a"),
                true,
            ),
            (
                "security find-generic-password -a me -s svc-a -g",
                Some("a"),
                false,
            ),
            (
                "security find-generic-password -s other -s svc-a",
                Some("a"),
                true,
            ),
            (
                "security find-generic-password -s svc-a login.keychain",
                Some("a"),
                true,
            ),
            ("security find-generic-password -s", Some("a"), true),
            ("security find-generic-password -w", Some("a"), true),
            (
                "security dump-keychain find-generic-password svc-a",
                Some("a"),
                true,
            ),
            ("echo my-secret-tool-notes", None, false),
        ] {
            assert_eq!(
                denies(&call(command), &domains, own.map(name).as_ref()),
                denied,
                "{command}"
            );
        }
    }

    /// On a case-insensitive filesystem a path spelled in another letter case
    /// is the same path, and a lookup command named in one runs; matched
    /// exactly, neither is named.
    #[test]
    fn a_folding_platform_names_a_guarded_path_and_a_lookup_in_any_letter_case() {
        let domains = domains();
        let a2 = Some(name("a-2"));
        for (command, own, folded_denied, exact_denied) in [
            ("cat /D/A/history/x", a2.as_ref(), true, false),
            ("ls /d/A", None, true, false),
            ("cat /KEYS/a", None, true, false),
            ("ls /D/A-2/live", a2.as_ref(), false, false),
            ("ls /D/ABOUT", None, false, false),
            (
                "SECURITY Find-Generic-Password -s svc-a -w",
                None,
                true,
                false,
            ),
            // Folding only ever denies more: the own lookup in another case
            // is no exact lookup of the own service.
            (
                "security find-generic-password -s SVC-A -w",
                Some(&name("a")),
                true,
                true,
            ),
        ] {
            assert_eq!(
                denies_folding(&call(command), &domains, own, true),
                folded_denied,
                "folded: {command}"
            );
            assert_eq!(
                denies_folding(&call(command), &domains, own, false),
                exact_denied,
                "exact: {command}"
            );
        }
        assert_eq!(
            PATHS_CASE_INSENSITIVE,
            cfg!(any(target_os = "macos", windows))
        );
    }

    #[test]
    fn each_harness_is_handed_every_other_domains_paths_and_none_of_its_own() {
        let domains = domains();
        let settings = claude_settings(&domains, Some(&name("a")), "oh domain guard");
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
        let rules = codex_rules(&domains, Some(&name("a")));
        assert!(rules.contains("\"/d/a-2\"], decision=\"forbidden\""));
        assert!(!rules.contains("\"/d/a\""));
        assert!(rules.contains("prefix_rule(pattern=[\"secret-tool\"], decision=\"forbidden\")"));
        for subcommand in SECURITY_SECRET_READS {
            assert!(
                rules.contains(&format!(
                    "prefix_rule(pattern=[\"security\", \"{subcommand}\"], decision=\"forbidden\")"
                )),
                "{rules}"
            );
        }
        let merged = codex_hooks(
            Some(
                &json!({"hooks": {"PreToolUse": [{"hooks": [{"type": "command", "command": "mine"}]}]}}),
            ),
            "oh domain guard",
        );
        assert_eq!(merged["hooks"]["PreToolUse"].as_array().unwrap().len(), 2);
    }
}
