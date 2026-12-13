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

/// How the guard matches a guarded path, and the keyring lookup commands,
/// against a tool input's text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PathCase {
    /// Byte for byte, as a case-sensitive filesystem names a path.
    Exact,
    /// In any letter case, as a case-insensitive filesystem names a path.
    Insensitive,
    /// In any letter case and with `\` and `/` alike, any run of them one
    /// separator, as Windows names a path: `C:\Users\x\phi`, `c:/users/x/phi`
    /// and `C:\\Users\\x\\phi` are one path.
    Windows,
}

/// How this platform's filesystems name a path by default: case-insensitively
/// on APFS (macOS), so that `/D/PHI` reaches `/d/phi`; case- and
/// separator-insensitively on NTFS (Windows); and exactly on Linux. A
/// compile-time fact about the build, never a probe.
pub const PLATFORM_PATH_CASE: PathCase = if cfg!(windows) {
    PathCase::Windows
} else if cfg!(target_os = "macos") {
    PathCase::Insensitive
} else {
    PathCase::Exact
};

/// `text` as `case` compares it: unchanged when exact, lower-cased when
/// insensitive, and on Windows also with every run of `\` and `/` one `/`.
fn folded(text: &str, case: PathCase) -> std::borrow::Cow<'_, str> {
    match case {
        PathCase::Exact => std::borrow::Cow::Borrowed(text),
        PathCase::Insensitive => std::borrow::Cow::Owned(text.to_lowercase()),
        PathCase::Windows => {
            let mut out = String::with_capacity(text.len());
            for c in text.chars().flat_map(char::to_lowercase) {
                let c = if c == '\\' { '/' } else { c };
                if !(c == '/' && out.ends_with('/')) {
                    out.push(c);
                }
            }
            std::borrow::Cow::Owned(out)
        }
    }
}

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

/// `text` as each shell a Windows command may run in reads it once its quotes
/// and escapes are removed — a POSIX shell's `\\`, PowerShell's backquote and
/// `cmd`'s `^` — each reading that differs from `text`, without repeats. The
/// guard is not told which shell runs a command (Codex lets the model name
/// one), so a path or lookup command it would deny in any of them is denied:
/// `C:/r/va\\ult` is `C:/r/vault` to a POSIX shell. A reading only adds text
/// to match, so the guard only ever denies more by it.
#[must_use]
pub fn shell_readings(text: &str) -> Vec<String> {
    let mut readings: Vec<String> = Vec::new();
    for reading in [
        posix_reading(text),
        powershell_reading(text),
        cmd_reading(text),
    ] {
        if reading != text && !readings.contains(&reading) {
            readings.push(reading);
        }
    }
    readings
}

/// The character an escape keeps of `next`: none for a newline, which the
/// escape joins to the line before (a line continuation, in every shell).
fn escaped(next: Option<char>) -> Option<char> {
    next.filter(|c| *c != '\n')
}

/// `text` after a POSIX shell's quote removal.
fn posix_reading(text: &str) -> String {
    let (mut out, mut chars) = (String::new(), text.chars().peekable());
    let (mut single, mut double) = (false, false);
    while let Some(c) = chars.next() {
        match c {
            '\'' if !double => single = !single,
            _ if single => out.push(c),
            '"' => double = !double,
            '\\' if double => match chars.peek() {
                Some('$' | '`' | '"' | '\\' | '\n') => out.extend(escaped(chars.next())),
                _ => out.push(c),
            },
            '\\' => out.extend(escaped(chars.next())),
            _ => out.push(c),
        }
    }
    out
}

/// `text` after PowerShell's quote removal.
fn powershell_reading(text: &str) -> String {
    let (mut out, mut chars) = (String::new(), text.chars().peekable());
    let (mut single, mut double) = (false, false);
    while let Some(c) = chars.next() {
        match c {
            '\'' if single && chars.peek() == Some(&'\'') => out.extend(chars.next()),
            '\'' if !double => single = !single,
            _ if single => out.push(c),
            '"' if double && chars.peek() == Some(&'"') => out.extend(chars.next()),
            '"' => double = !double,
            '`' => out.extend(escaped(chars.next())),
            _ => out.push(c),
        }
    }
    out
}

/// `text` after `cmd`'s quote and escape removal.
fn cmd_reading(text: &str) -> String {
    let (mut out, mut chars) = (String::new(), text.chars());
    let mut double = false;
    while let Some(c) = chars.next() {
        match c {
            '"' => double = !double,
            '^' if !double => out.extend(escaped(chars.next())),
            _ => out.push(c),
        }
    }
    out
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

/// The environment variable whose value is the domain a process is inside:
/// what a sealed run and `oneharness domain exec` set, and what the guard and
/// every decrypting read decide membership by.
pub const MEMBERSHIP_VARIABLE: &str = "ONEHARNESS_DOMAIN";

/// How a text sets [`MEMBERSHIP_VARIABLE`]: to a literal value, or to one the
/// guard cannot know without running the shell (an expansion, an escape, or
/// an append to whatever it already holds).
#[derive(Debug, PartialEq, Eq)]
enum Assignment {
    Literal(String),
    Unknown,
}

fn identifier_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

/// The quote a shell is inside at the end of `text`, if any: a single quote
/// ends only at the next single quote, a double one at the next double one.
fn open_quote(text: &str) -> Option<char> {
    text.chars()
        .fold(None, |quote, character| match (quote, character) {
            (None, '\'' | '"') => Some(character),
            (Some(open), _) if character == open => None,
            _ => quote,
        })
}

/// Every assignment of [`MEMBERSHIP_VARIABLE`] in `text`: a command prefix
/// (`ONEHARNESS_DOMAIN=b cmd`), an `env`, `export` or `declare` operand, a
/// bare shell assignment, or a `${ONEHARNESS_DOMAIN:=b}` default. Its value
/// runs to the next unquoted blank or shell operator, with its quotes
/// removed, a quote opened before the name counting as one around the value
/// (`env "ONEHARNESS_DOMAIN=b" cmd`). The text is read twice, the second time
/// with every quote and backslash dropped, so a name the shell only joins up
/// once it removes them (`env ONEHARNESS_"DOMAIN"=b cmd`) is found too.
fn membership_assignments(text: &str) -> Vec<Assignment> {
    let joined: String = text
        .chars()
        .filter(|character| !"'\"\\".contains(*character))
        .collect();
    let mut found = assignments_in(text);
    found.extend(assignments_in(&joined));
    found
}

fn assignments_in(text: &str) -> Vec<Assignment> {
    let bytes = text.as_bytes();
    text.match_indices(MEMBERSHIP_VARIABLE)
        .filter_map(|(start, name)| {
            let before = start.checked_sub(1).and_then(|index| bytes.get(index));
            if before.is_some_and(|byte| identifier_byte(*byte)) {
                return None;
            }
            let rest = &text[start + name.len()..];
            let (append, value) = if let Some(value) = rest.strip_prefix("+=") {
                (true, value)
            } else if let Some(value) = rest.strip_prefix(":=") {
                (false, value)
            } else {
                (false, rest.strip_prefix('=')?)
            };
            let mut literal = String::new();
            let mut quote = open_quote(&text[..start]);
            let mut unknown = append;
            for character in value.chars() {
                match (quote, character) {
                    (_, '$' | '`' | '\\') => unknown = true,
                    (None, '\'' | '"') => quote = Some(character),
                    (Some(open), _) if character == open => quote = None,
                    (None, _) if character.is_whitespace() || ";|&()<>}".contains(character) => {
                        break
                    }
                    _ => literal.push(character),
                }
            }
            Some(if unknown {
                Assignment::Unknown
            } else {
                Assignment::Literal(literal)
            })
        })
        .collect()
}

/// `text` as shell words grouped into simple commands: split at every shell
/// operator (`;`, `|`, `&`, a parenthesis, a redirect, a backtick, a line
/// break), each word with its quotes removed. Coarse by design: an operator
/// inside quotes splits too, which only ever finds more commands.
fn commands(text: &str) -> Vec<Vec<String>> {
    text.split(|character: char| ";|&()<>`\n".contains(character))
        .map(|command| {
            command
                .split(|character: char| character.is_whitespace() || "{}".contains(character))
                .map(|word| word.replace(['\'', '"'], ""))
                .filter(|word| !word.is_empty())
                .collect()
        })
        .collect()
}

/// Whether a word is one the guard cannot know without running the shell.
fn expanded(word: &str) -> bool {
    word.contains(['$', '\\', '*', '?', '['])
}

/// The options of `oneharness domain exec` that take a value as the next
/// word. The binary's clap declaration (`DomainExecArgs`) is reconciled with
/// this list by a test in `src/cli.rs`, so an option added there cannot leave
/// its value read as the domain operand here.
pub const DOMAIN_EXEC_VALUE_OPTIONS: &[&str] = &["--config", "--harness"];

/// The domain `oneharness domain exec` is asked to enter in `words`, which
/// follow the `exec`: the first operand before `--`, past the options that
/// take a value ([`DOMAIN_EXEC_VALUE_OPTIONS`]).
fn exec_operand(words: &[String]) -> Option<&str> {
    let mut words = words.iter().take_while(|word| *word != "--");
    while let Some(word) = words.next() {
        match word.as_str() {
            option if DOMAIN_EXEC_VALUE_OPTIONS.contains(&option) => {
                words.next();
            }
            option if option.starts_with('-') => {}
            operand => return Some(operand),
        }
    }
    None
}

/// The domains `history show` is asked to decrypt in `words`, which follow
/// the `show`: every `--domain` value.
fn show_domains(words: &[String]) -> Vec<&str> {
    let mut found = Vec::new();
    let mut words = words.iter().take_while(|word| *word != "--");
    while let Some(word) = words.next() {
        if word == "--domain" {
            if let Some(value) = words.next() {
                found.push(value.as_str());
            }
        } else if let Some(value) = word.strip_prefix("--domain=") {
            found.push(value);
        }
    }
    found
}

/// Whether `text` steps into a domain other than `own`: it sets
/// [`MEMBERSHIP_VARIABLE`] to another declared domain (or to a value the
/// guard cannot know), runs `oneharness domain exec` into one, or runs the
/// decrypting `oneharness history show --domain` on one. The verbs are
/// matched by their words wherever they stand in a command, so a wrapper, an
/// alias or a path to the executable does not hide them. A text naming no
/// other domain is never matched.
fn enters_other(text: &str, domains: &[Guarded], own: Option<&DomainName>) -> bool {
    let others: Vec<&str> = others(domains, own).map(|domain| &*domain.name).collect();
    if others.is_empty() {
        return false;
    }
    let entered = |name: &str| expanded(name) || others.contains(&name);
    let assigned = membership_assignments(text)
        .into_iter()
        .any(|assignment| match assignment {
            Assignment::Unknown => true,
            Assignment::Literal(value) => others.contains(&value.as_str()),
        });
    assigned
        || commands(text).iter().any(|words| {
            words.windows(2).enumerate().any(|(index, pair)| {
                let after = &words[index + 2..];
                match (pair[0].as_str(), pair[1].as_str()) {
                    ("domain", "exec") => exec_operand(after).is_some_and(entered),
                    ("history", "show") => show_domains(after).into_iter().any(entered),
                    _ => false,
                }
            })
        })
}

/// Whether a tool call with input `tool_input` crosses a boundary the calling
/// process, inside `own` or outside every domain, is held behind: the input
/// names a path of another declared domain, runs a keyring lookup other
/// than the one plain lookup of the keyring service of `own` that names no
/// other domain's, or steps into another declared domain (sets its
/// membership, runs `domain exec` into it, or decrypts it with `history show
/// --domain`).
#[must_use]
pub fn denies(tool_input: &Value, domains: &[Guarded], own: Option<&DomainName>) -> bool {
    denies_matching(tool_input, domains, own, PLATFORM_PATH_CASE)
}

/// [`denies`], with how paths and lookup commands are matched (`case`) given
/// rather than this platform's [`PLATFORM_PATH_CASE`], so either platform's
/// matching is testable on every build. The own domain's lookup exception is
/// matched exactly either way: case-insensitive matching only ever denies
/// more.
#[must_use]
pub fn denies_matching(
    tool_input: &Value,
    domains: &[Guarded],
    own: Option<&DomainName>,
    case: PathCase,
) -> bool {
    let mut texts = Vec::new();
    strings(tool_input, &mut texts);
    let service = |domain: &'_ Guarded| domain.keyring_service.clone();
    let own_service = domains
        .iter()
        .find(|domain| Some(&domain.name) == own)
        .and_then(service);
    texts.into_iter().any(|text| {
        let matched = folded(text, case);
        let matched = matched.as_ref();
        let path = others(domains, own)
            .flat_map(|domain| &domain.paths)
            .any(|path| {
                GuardedPath::new(&folded(path.as_str(), case))
                    .is_some_and(|path| names_path(matched, &path))
            });
        let own_lookup = own_service
            .as_ref()
            .is_some_and(|own| looks_up_only(text, own));
        let other_named = others(domains, own)
            .filter_map(service)
            .any(|other| names_word(text, other.as_str()));
        let keyring = keyring_lookup(matched) && (!own_lookup || other_named);
        path || keyring || enters_other(text, domains, own)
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

/// The persisted trust Codex reads before it runs a hook nobody passed
/// `--dangerously-bypass-hook-trust` for: one `[hooks.state."<key>"]` entry
/// per command hook of `hooks` (a `hooks.json` document) read from `source`
/// (that file's path, as Codex spells it), whose `trusted_hash` is the hash
/// Codex itself computes for the hook. A person's own `codex exec` in a
/// sealed `domain exec --harness` session has no flag of oneharness's, so
/// this is how that session's Codex runs the guard at all.
///
/// The key is `<source>:<event in snake case>:<group>:<handler>` and the
/// hash `sha256:` over the compact, key-sorted JSON of the hook's
/// normalized identity — its event, its group's matcher and the one handler
/// with its timeout defaulted (codex-cli 0.172.0's `hooks::hook_key` and
/// `hook_hash` over `config::version_for_toml`). Drift-gated against the
/// installed Codex's own `hooks/list` by the `skill-isolation` target.
/// A handler of any other shape (an option the guard never sets) gets no
/// entry, so Codex reports it untrusted rather than trusting a hash that
/// does not describe it.
#[must_use]
pub fn codex_hook_trust(hooks: &Value, source: &str) -> toml::Table {
    let mut state = toml::Table::new();
    let events = hooks.get("hooks").and_then(Value::as_object);
    for (event, groups) in events.into_iter().flatten() {
        let snake = event.chars().fold(String::new(), |mut snake, c| {
            if c.is_ascii_uppercase() {
                if !snake.is_empty() {
                    snake.push('_');
                }
                snake.push(c.to_ascii_lowercase());
            } else {
                snake.push(c);
            }
            snake
        });
        let groups = groups.as_array().into_iter().flatten().enumerate();
        for (group_index, group) in groups {
            let matcher = group.get("matcher");
            if matcher.is_some_and(|matcher| !matcher.is_string()) {
                continue;
            }
            let handlers = group.get("hooks").and_then(Value::as_array);
            for (handler_index, handler) in handlers.into_iter().flatten().enumerate() {
                let Some(hash) = codex_hook_hash(&snake, matcher, handler) else {
                    continue;
                };
                let mut entry = toml::Table::new();
                entry.insert("trusted_hash".into(), toml::Value::String(hash));
                state.insert(
                    format!("{source}:{snake}:{group_index}:{handler_index}"),
                    toml::Value::Table(entry),
                );
            }
        }
    }
    state
}

/// Codex's trust hash for one command `handler` of a group under `event`
/// (snake case) with `matcher`, or `None` for a handler shape the hash is not
/// known for.
fn codex_hook_hash(event: &str, matcher: Option<&Value>, handler: &Value) -> Option<String> {
    use sha2::{Digest, Sha256};
    let fields = handler.as_object()?;
    let known = ["type", "command", "timeout", "async", "statusMessage"];
    if handler.get("type")? != "command"
        || !handler.get("command")?.is_string()
        || fields.keys().any(|key| !known.contains(&key.as_str()))
    {
        return None;
    }
    // SessionEnd and Interrupt default to one second, capped at three; every
    // other event to ten minutes.
    let short = matches!(event, "session_end" | "interrupt");
    let timeout = match handler.get("timeout") {
        None => {
            if short {
                1
            } else {
                600
            }
        }
        Some(timeout) => {
            let timeout = timeout.as_u64()?;
            if short {
                timeout.clamp(1, 3)
            } else {
                timeout.max(1)
            }
        }
    };
    let mut normalized = serde_json::Map::new();
    normalized.insert(
        "async".into(),
        json!(handler.get("async").map_or(Some(false), Value::as_bool)?),
    );
    normalized.insert("command".into(), handler["command"].clone());
    if let Some(message) = handler.get("statusMessage") {
        normalized.insert("statusMessage".into(), json!(message.as_str()?));
    }
    normalized.insert("timeout".into(), json!(timeout));
    normalized.insert("type".into(), json!("command"));
    let mut identity = serde_json::Map::new();
    identity.insert("event_name".into(), json!(event));
    identity.insert("hooks".into(), json!([Value::Object(normalized)]));
    if let Some(matcher) = matcher {
        identity.insert("matcher".into(), matcher.clone());
    }
    let canonical = sorted_json(&Value::Object(identity));
    let digest = Sha256::digest(canonical.as_bytes());
    Some(format!(
        "sha256:{}",
        digest
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>()
    ))
}

/// `value` as compact JSON with every object's keys in sorted order.
fn sorted_json(value: &Value) -> String {
    match value {
        Value::Object(fields) => {
            let mut keys: Vec<&String> = fields.keys().collect();
            keys.sort();
            let inner: Vec<String> = keys
                .into_iter()
                .map(|key| format!("{}:{}", json!(key), sorted_json(&fields[key])))
                .collect();
            format!("{{{}}}", inner.join(","))
        }
        Value::Array(items) => {
            let inner: Vec<String> = items.iter().map(sorted_json).collect();
            format!("[{}]", inner.join(","))
        }
        other => other.to_string(),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn every_windows_shell_reading_of_a_command_is_named() {
        let readings = |text: &str| shell_readings(text);
        assert_eq!(readings("cat C:/r/va\\ult"), ["cat C:/r/vault"]);
        assert_eq!(
            readings("type C:\\r\\va^ult"),
            ["type C:rva^ult", "type C:\\r\\vault"]
        );
        assert_eq!(readings("gc C:/r/va`ult"), ["gc C:/r/vault"]);
        assert_eq!(
            readings("cat C:/r/\"va\"'ult'"),
            ["cat C:/r/vault", "cat C:/r/va'ult'"]
        );
        assert_eq!(readings("gc 'it''s'"), ["gc its", "gc it's"]);
        assert!(readings("cat C:/r/plain").is_empty());
        // An escaped newline continues the line: both are removed.
        assert_eq!(readings("cat C:/r/va\\\nult"), ["cat C:/r/vault"]);
        assert_eq!(
            readings("cat \"C:/r/va\\\nult\""),
            ["cat C:/r/vault", "cat C:/r/va\\\nult"]
        );
        assert_eq!(readings("gc C:/r/va`\nult"), ["gc C:/r/vault"]);
        assert_eq!(readings("type C:/r/va^\nult"), ["type C:/r/vault"]);
    }

    #[test]
    fn a_domain_path_any_windows_shell_reaches_is_denied() {
        let domains = vec![Guarded {
            name: DomainName::try_from("beta".to_string()).unwrap(),
            paths: vec![GuardedPath::new("C:/r/vault").unwrap()],
            keyring_service: None,
        }];
        for command in [
            "cat C:/r/va\\ult/x",
            "gc C:/r/va`ult/x",
            "type C:/r/va^ult/x",
            "cat C:/r/\"va\"ult/x",
            "cat C:/r/va\\\nult/x",
            "cat \"C:/r/va\\\nult/x\"",
            "gc C:/r/va`\nult/x",
            "type C:/r/va^\nult/x",
        ] {
            let input = serde_json::json!({ "command": command });
            assert!(
                !denies_matching(&input, &domains, None, PathCase::Windows),
                "{command}"
            );
            let read = serde_json::json!([input, shell_readings(command)]);
            assert!(
                denies_matching(&read, &domains, None, PathCase::Windows),
                "{command}"
            );
        }
    }

    use super::*;

    /// The trust entry matches what codex-cli 0.172.0's `hooks/list` reported
    /// for the same `hooks.json` (`echo guard` as its one `PreToolUse` hook,
    /// read from `/h/hooks.json`), and the guard's own document gets one entry
    /// per handler, keyed by its place in the file.
    #[test]
    fn codex_hook_trust_is_codexs_own_key_and_hash() {
        let hooks = json!({"hooks": {"PreToolUse": [{"hooks": [{"type": "command", "command": "echo guard"}]}]}});
        let trust = codex_hook_trust(&hooks, "/h/hooks.json");
        assert_eq!(
            trust["/h/hooks.json:pre_tool_use:0:0"]["trusted_hash"].as_str(),
            Some("sha256:55917a20251fef813d73025a4aa64b6e40aa10eafa95a52a22ead6fdbf39a5ff")
        );
        assert_eq!(trust.len(), 1);
        let guard = codex_hooks(None, "oh domain guard --format codex");
        let trust = codex_hook_trust(&guard, "/h/hooks.json");
        assert_eq!(trust.len(), 1, "{trust}");
        assert!(trust.contains_key("/h/hooks.json:pre_tool_use:0:0"));
        // Any other event keeps a timeout of at least a second, and a group
        // whose matcher is no string is no group Codex reads.
        let pre = |handler: Value| {
            codex_hook_trust(
                &json!({"hooks": {"PreToolUse": [{"hooks": [handler]}]}}),
                "/f",
            )["/f:pre_tool_use:0:0"]["trusted_hash"]
                .clone()
        };
        assert_eq!(
            pre(json!({"type": "command", "command": "x", "timeout": 0})),
            pre(json!({"type": "command", "command": "x", "timeout": 1}))
        );
        assert_ne!(
            pre(json!({"type": "command", "command": "x", "timeout": 1})),
            pre(json!({"type": "command", "command": "x"}))
        );
        for unreadable in [
            json!({"hooks": {"PreToolUse": [{"matcher": 1, "hooks": [{"type": "command", "command": "x"}]}]}}),
            json!({"hooks": {"PreToolUse": [{"hooks": [{"type": "command", "command": "x", "async": "no"}]}]}}),
            json!({"hooks": {"PreToolUse": [{"hooks": [{"type": "command", "command": "x", "statusMessage": 1}]}]}}),
            json!({"hooks": {"PreToolUse": [{"hooks": [{"type": "command", "command": "x", "timeout": "1"}]}]}}),
            json!({"hooks": []}),
        ] {
            assert!(
                codex_hook_trust(&unreadable, "/f").is_empty(),
                "{unreadable}"
            );
        }
        // A handler shape the hash is not known for is left untrusted.
        let unknown = json!({"hooks": {"PreToolUse": [{"hooks": [
            {"type": "command", "command": "x", "additionalContextLimit": 9},
            {"type": "prompt"},
        ]}]}});
        assert!(codex_hook_trust(&unknown, "/h/hooks.json").is_empty());
        // Each option the hash does cover changes it.
        let hash = |handler: Value, matcher: Option<&str>| {
            let mut group = json!({"hooks": [handler]});
            if let Some(matcher) = matcher {
                group["matcher"] = json!(matcher);
            }
            codex_hook_trust(&json!({"hooks": {"SessionEnd": [group]}}), "/f")["/f:session_end:0:0"]
                ["trusted_hash"]
                .clone()
        };
        let plain = hash(json!({"type": "command", "command": "x"}), None);
        assert_eq!(
            plain,
            hash(
                json!({"type": "command", "command": "x", "timeout": 1}),
                None
            )
        );
        assert_eq!(
            hash(
                json!({"type": "command", "command": "x", "timeout": 3}),
                None
            ),
            hash(
                json!({"type": "command", "command": "x", "timeout": 30}),
                None
            )
        );
        for changed in [
            hash(
                json!({"type": "command", "command": "x", "timeout": 2}),
                None,
            ),
            hash(
                json!({"type": "command", "command": "x", "async": true}),
                None,
            ),
            hash(
                json!({"type": "command", "command": "x", "statusMessage": "m"}),
                None,
            ),
            hash(json!({"type": "command", "command": "x"}), Some("Bash")),
        ] {
            assert_ne!(changed, plain);
        }
    }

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
                denies_matching(&call(command), &domains, own, PathCase::Insensitive),
                folded_denied,
                "folded: {command}"
            );
            assert_eq!(
                denies_matching(&call(command), &domains, own, PathCase::Exact),
                exact_denied,
                "exact: {command}"
            );
        }
        assert_eq!(
            PLATFORM_PATH_CASE,
            if cfg!(windows) {
                PathCase::Windows
            } else if cfg!(target_os = "macos") {
                PathCase::Insensitive
            } else {
                PathCase::Exact
            }
        );
    }

    /// Windows names one path in any letter case, with either separator and
    /// any run of them, and from the home in each of its shells' spellings
    /// (which the `io` layer adds to a domain's paths): every one reaches
    /// the guarded path, and a sibling whose name extends it does not.
    #[test]
    fn a_windows_path_is_named_in_any_case_separator_and_home_spelling() {
        let domains = vec![Guarded {
            name: name("phi"),
            paths: paths(&[
                "C:\\Users\\Pat\\phi",
                "~/phi",
                "$HOME/phi",
                "%USERPROFILE%\\phi",
                "$env:USERPROFILE\\phi",
            ]),
            keyring_service: None,
        }];
        for command in [
            "type C:\\Users\\Pat\\phi\\history\\x",
            "Get-Content c:/users/pat/PHI/history/x",
            "Get-Content 'C:\\\\Users\\\\Pat\\\\phi'",
            "Get-ChildItem C:/Users\\Pat//phi/live",
            "type %userprofile%\\PHI\\x",
            "Get-Content $env:UserProfile/phi/x",
            "Get-Content ~\\phi\\x",
            "cat $HOME/Phi/x",
        ] {
            assert!(
                denies_matching(&call(command), &domains, None, PathCase::Windows),
                "{command}"
            );
        }
        for command in ["type C:\\Users\\Pat\\phi-2\\x", "dir C:\\Users\\Pat"] {
            assert!(
                !denies_matching(&call(command), &domains, None, PathCase::Windows),
                "{command}"
            );
        }
        // A separator is a separator only on Windows.
        assert!(!denies_matching(
            &call("type C:\\Users\\Pat\\phi"),
            &[Guarded {
                name: name("phi"),
                paths: paths(&["C:/Users/Pat/phi"]),
                keyring_service: None,
            }],
            None,
            PathCase::Insensitive
        ));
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
