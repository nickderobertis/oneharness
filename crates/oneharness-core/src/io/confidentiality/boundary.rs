//! Resolving the declared domains' guarded paths, and the guard's own command.
use super::{DomainError, Result};
use crate::domain::boundary::{Guarded, GuardedPath, KeyringService};
use crate::domain::config::{DomainKeyDeclaration, DomainName, FileConfig};
use std::path::{Path, PathBuf};

/// Every declared domain's guarded paths, in each spelling that names them.
///
/// A root or key held by an environment variable that is unset here names no
/// path this process could guard; a domain's other paths still are. A root,
/// key or `protect` path that is not absolute, is not Unicode, or holds a
/// control character is refused: a path the guard cannot place is a domain it
/// would silently leave open.
pub fn guarded(config: &FileConfig) -> Result<Vec<Guarded>> {
    let homes = Homes::from_env();
    config
        .domains
        .iter()
        .map(|(name, declaration)| {
            let from = |variable: &Option<String>| {
                variable
                    .as_ref()
                    .and_then(std::env::var_os)
                    .map(PathBuf::from)
            };
            let root = declaration
                .root
                .as_ref()
                .map(PathBuf::from)
                .or_else(|| from(&declaration.root_from));
            let (key, keyring_service) = match &declaration.key {
                DomainKeyDeclaration::File { file } => (Some(PathBuf::from(file)), None),
                DomainKeyDeclaration::FileFrom { file_from } => {
                    (from(&Some(file_from.clone())), None)
                }
                DomainKeyDeclaration::Keyring { keyring } => (
                    None,
                    Some(KeyringService::new(&keyring.service).ok_or(DomainError::Invalid)?),
                ),
            };
            let mut paths = Vec::new();
            for path in root
                .into_iter()
                .chain(key)
                .chain(declaration.protect.iter().cloned())
            {
                if !path.is_absolute() {
                    return Err(DomainError::Invalid);
                }
                for spelling in spellings(&path, &homes)? {
                    let spelling = GuardedPath::new(&spelling).ok_or(DomainError::Invalid)?;
                    if !paths.contains(&spelling) {
                        paths.push(spelling);
                    }
                }
            }
            Ok(Guarded {
                name: DomainName::try_from(name.clone()).map_err(|_| DomainError::Invalid)?,
                paths,
                keyring_service,
            })
        })
        .collect()
}

/// `path` as declared, as the filesystem resolves it, and as a shell spells
/// it under each home directory. A path that is not Unicode has no spelling a
/// tool input could be matched against, so it is refused rather than guarded
/// under a different one.
fn spellings(path: &Path, homes: &Homes) -> Result<Vec<String>> {
    // The same resolution a domain's root gets, so the guard and the paths a
    // sealed run is handed spell one location alike.
    let mut found = vec![path.to_path_buf()];
    let canonical = super::resolved(path);
    if canonical != path {
        found.push(canonical);
    }
    let mut spelled = Vec::new();
    for path in found {
        spelled.push(path.to_str().ok_or(DomainError::Invalid)?.to_string());
        for (prefix, variables) in HOME_PREFIXES {
            for home in homes.of(variables) {
                if let Ok(rest) = path.strip_prefix(home) {
                    let rest = rest.to_str().ok_or(DomainError::Invalid)?;
                    let spelling = format!("{prefix}/{rest}");
                    if !spelled.contains(&spelling) {
                        spelled.push(spelling);
                    }
                }
            }
        }
    }
    Ok(spelled)
}

/// The variable a home spelling reads.
#[derive(Clone, Copy)]
enum HomeVariable {
    Home,
    UserProfile,
}

/// How a shell spells the home directory at the head of a path, and which
/// variables it may name: a POSIX shell's `~` and `$HOME` everywhere (`HOME`),
/// and on Windows also `cmd`'s `%USERPROFILE%` and PowerShell's
/// `$env:USERPROFILE` in either of its spellings (`USERPROFILE`). On Windows
/// `~` and `$HOME` name `USERPROFILE` too, since PowerShell resolves both to
/// the profile while Git Bash reads `HOME`, so each is guarded under both.
/// Windows matches each in any letter case and with either separator after it
/// (`domain::boundary::PathCase::Windows`).
const HOME_PREFIXES: &[(&str, &[HomeVariable])] = {
    use HomeVariable::{Home, UserProfile};
    if cfg!(windows) {
        &[
            ("~", &[Home, UserProfile]),
            ("$HOME", &[Home, UserProfile]),
            ("${HOME}", &[Home, UserProfile]),
            ("%USERPROFILE%", &[UserProfile]),
            ("$env:USERPROFILE", &[UserProfile]),
            ("${env:USERPROFILE}", &[UserProfile]),
        ]
    } else {
        &[("~", &[Home]), ("$HOME", &[Home]), ("${HOME}", &[Home])]
    }
};

/// The home directories a tool input's home spellings name, each read from
/// its own variable: `HOME`, and on Windows `USERPROFILE`, the profile Windows
/// itself names. The two may differ, so neither stands in for the other.
struct Homes {
    home: Option<PathBuf>,
    profile: Option<PathBuf>,
}

impl Homes {
    fn from_env() -> Self {
        let read = |name: &str| {
            std::env::var_os(name)
                .filter(|dir| !dir.is_empty())
                .map(PathBuf::from)
        };
        Self {
            home: read("HOME"),
            profile: cfg!(windows).then(|| read("USERPROFILE")).flatten(),
        }
    }

    /// The set directories `variables` name, without repeats.
    fn of(&self, variables: &[HomeVariable]) -> Vec<&Path> {
        let mut dirs: Vec<&Path> = Vec::new();
        for variable in variables {
            let dir = match variable {
                HomeVariable::Home => self.home.as_deref(),
                HomeVariable::UserProfile => self.profile.as_deref(),
            };
            if let Some(dir) = dir.filter(|dir| !dirs.contains(dir)) {
                dirs.push(dir);
            }
        }
        dirs
    }
}

/// `word` with a leading home spelling ([`HOME_PREFIXES`], then `/`, or on
/// Windows `\\` and in any letter case) replaced by each directory that
/// spelling may name.
fn homed(word: &str, homes: &Homes) -> Vec<PathBuf> {
    HOME_PREFIXES
        .iter()
        .find_map(|(prefix, variables)| {
            let head = word.get(..prefix.len())?;
            let same = if cfg!(windows) {
                head.eq_ignore_ascii_case(prefix)
            } else {
                head == *prefix
            };
            let rest = word[prefix.len()..].strip_prefix('/').or_else(|| {
                cfg!(windows)
                    .then(|| word[prefix.len()..].strip_prefix('\\'))
                    .flatten()
            })?;
            same.then(|| {
                homes
                    .of(variables)
                    .into_iter()
                    .map(|home| home.join(rest))
                    .collect()
            })
        })
        .unwrap_or_default()
}

/// `tool_input` beside the resolved spelling of each absolute path it names,
/// for [`crate::domain::boundary::denies`] to read: a call that reaches a
/// domain through a link nobody declared (macOS's `/var`, a link to an
/// ancestor of the root) names it by a spelling no declaration holds, and
/// resolves to the one the guard does. A path is a whole string or one
/// shell word of it, under the home directory when spelled `~/` or `$HOME/`.
///
/// On Windows each string also stands beside every reading a shell Codex
/// may run it in gives it ([`crate::domain::boundary::shell_readings`]),
/// since the guard is not told which shell that is, and each reading's paths
/// are resolved too.
#[must_use]
pub fn resolving(tool_input: &serde_json::Value) -> serde_json::Value {
    fn texts<'a>(value: &'a serde_json::Value, found: &mut Vec<&'a str>) {
        match value {
            serde_json::Value::String(text) => found.push(text),
            serde_json::Value::Array(items) => items.iter().for_each(|item| texts(item, found)),
            serde_json::Value::Object(fields) => {
                fields.values().for_each(|field| texts(field, found));
            }
            _ => {}
        }
    }
    let homes = Homes::from_env();
    let mut found = Vec::new();
    texts(tool_input, &mut found);
    let readings: Vec<String> = if cfg!(windows) {
        found
            .iter()
            .flat_map(|text| crate::domain::boundary::shell_readings(text))
            .collect()
    } else {
        Vec::new()
    };
    let mut resolved: Vec<serde_json::Value> = readings
        .iter()
        .map(|reading| serde_json::Value::String(reading.clone()))
        .collect();
    for text in found.into_iter().chain(readings.iter().map(String::as_str)) {
        let words = text
            .split(|c: char| c.is_whitespace() || "\"'`;|&()<>=,".contains(c))
            .chain([text]);
        for word in words {
            let mut paths = homed(word, &homes);
            if paths.is_empty() {
                paths.push(PathBuf::from(word));
            }
            for path in paths.into_iter().filter(|path| path.is_absolute()) {
                let spelled = super::resolved(&path);
                if spelled != Path::new(word) {
                    if let Some(spelled) = spelled.to_str() {
                        resolved.push(serde_json::Value::String(spelled.to_string()));
                    }
                }
            }
        }
    }
    serde_json::json!([tool_input, resolved])
}

/// The oneharness executable a per-run guard hook runs: `current` (this
/// process) when it is the CLI, else the `oneharness` that `on_path` finds (a
/// library embedder's own executable has no `domain guard`), else the bare
/// name for the hook's own shell to resolve.
fn guard_executable(current: Option<PathBuf>, on_path: impl FnOnce() -> Option<PathBuf>) -> String {
    current
        .filter(|exe| {
            exe.file_stem()
                .is_some_and(|stem| stem.eq_ignore_ascii_case("oneharness"))
        })
        .or_else(on_path)
        .map_or_else(
            || "oneharness".into(),
            |exe| exe.to_string_lossy().into_owned(),
        )
}

/// The shell a harness runs its hook command through: a POSIX shell, but
/// for Codex on Windows, which runs it with `cmd /C` (codex-cli 0.172.0's
/// `hooks` engine, `COMSPEC` else `cmd.exe`), where a single quote quotes
/// nothing. Claude Code runs its hooks in a POSIX shell (Git Bash) there too.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum HookShell {
    Posix,
    Cmd,
}

/// A harness the domain guard registers a hook on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum GuardedHarness {
    ClaudeCode,
    Codex,
}

impl GuardedHarness {
    /// Its base id, as the guard's command line names it.
    fn id(self) -> &'static str {
        match self {
            GuardedHarness::ClaudeCode => "claude-code",
            GuardedHarness::Codex => "codex",
        }
    }
}

impl HookShell {
    /// The shell `harness` runs a hook command in here.
    pub(crate) fn of(harness: GuardedHarness) -> HookShell {
        match harness {
            GuardedHarness::Codex if cfg!(windows) => HookShell::Cmd,
            GuardedHarness::Codex | GuardedHarness::ClaudeCode => HookShell::Posix,
        }
    }

    fn word(self, word: &str) -> std::result::Result<String, Unquotable> {
        match self {
            HookShell::Posix => Ok(shell_word(word)),
            HookShell::Cmd => cmd_word(word),
        }
    }
}

/// A hook word its shell cannot carry literally: `cmd` expands `%NAME%`
/// before it reads any quoting, so a path holding `%` would reach the guard
/// as some variable's value, and a `"` ends `cmd`'s quoting whatever the C
/// runtime's escape before it, so what follows would be `cmd`'s to act on.
/// Refused before anything spawns rather than handed to a hook that would
/// load another configuration, or none.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Unquotable(String);

impl std::fmt::Display for Unquotable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let (held, why) = if self.0.contains('%') {
            ('%', "`cmd` expands inside any quoting")
        } else {
            ('"', "ends `cmd`'s quoting")
        };
        write!(
            f,
            "`{}` holds `{held}`, which {why}, so the domain guard hook Codex runs on \
             Windows cannot name it; move it to a path without `{held}`",
            self.0
        )
    }
}

/// `word` as one word of a `cmd /C` command line, as the program it starts
/// reads its arguments back (the C runtime's rules): plain text as it is,
/// anything else in double quotes, where `cmd` acts on none of `&|<>()^`,
/// with a run of backslashes before the closing quote doubled. A word
/// holding `%` or `"` is [`Unquotable`]: no quoting stops `cmd` expanding
/// the one or ending its quoting at the other.
fn cmd_word(word: &str) -> std::result::Result<String, Unquotable> {
    if word.contains(['%', '"']) {
        return Err(Unquotable(word.to_string()));
    }
    let plain = !word.is_empty()
        && word
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"/\\._-:+=@,".contains(&byte));
    if plain {
        return Ok(word.to_string());
    }
    let trailing = word.len() - word.trim_end_matches('\\').len();
    Ok(format!("\"{word}{}\"", "\\".repeat(trailing)))
}

/// `word` as one POSIX shell word: a harness runs its hook command through a shell.
fn shell_word(word: &str) -> String {
    let word = word.replace('\\', "/");
    let plain = !word.is_empty()
        && word
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"/._-:+=@,".contains(&byte));
    if plain {
        word
    } else {
        format!("'{}'", word.replace('\'', "'\\''"))
    }
}

/// The guard hook's command line up to its `--format` value: the CLI,
/// reloading exactly `config_files` (a sealed child's relocated home
/// discovers none of them). [`Unquotable`] where `shell` cannot carry the
/// executable's or a file's path.
pub(crate) fn guard_command(
    config_files: &[PathBuf],
    shell: HookShell,
) -> std::result::Result<String, Unquotable> {
    let executable = guard_executable(std::env::current_exe().ok(), || {
        which::which("oneharness").ok()
    });
    let mut guard = format!("{} domain guard", shell.word(&executable)?);
    for file in config_files {
        let file = std::path::absolute(file).unwrap_or_else(|_| file.clone());
        guard.push_str(&format!(
            " --config {}",
            shell.word(&file.to_string_lossy())?
        ));
    }
    guard.push_str(" --format");
    Ok(guard)
}

/// A sealed Codex turn's guard: the domain boundary, and every shell command
/// held to the executables `rules` (the run's resolved `allowed_tools`) grant.
/// [`Unquotable`] where Codex's hook shell cannot carry a path or a rule.
pub(crate) fn sealed_codex_guard(
    config_files: &[PathBuf],
    rules: &[crate::domain::grant::ResolvedRule],
) -> std::result::Result<String, Unquotable> {
    let shell = HookShell::of(GuardedHarness::Codex);
    let mut guard = format!("{} codex --allowlist", guard_command(config_files, shell)?);
    for rule in rules {
        guard.push_str(&format!(" {}", shell.word(&rule.resolved())?));
    }
    Ok(guard)
}

/// What holds one run out of every declared domain but its own: the deny
/// rules and guard hook each harness is handed.
#[derive(Debug, Clone)]
pub struct RunIsolation {
    domains: Vec<Guarded>,
    own: Option<DomainName>,
    /// The guard's command line for Claude Code and for Codex, each quoted
    /// for the shell it runs hooks in, through its `--format` value.
    claude_guard: String,
    codex_guard: String,
}

impl RunIsolation {
    /// The isolation of a run of `config` inside `own` (or outside every
    /// domain), or `None` when no other domain is declared. `config_files`
    /// are the files `config` was loaded from: the guard reloads exactly
    /// those, since a sealed child's relocated home discovers none of them.
    ///
    /// # Errors
    ///
    /// A declared domain names a path [`guarded`] refuses, or the guard's
    /// executable or a configuration file has a path Codex's hook shell
    /// cannot carry (`%` on Windows).
    pub fn plan(
        config: &FileConfig,
        own: Option<&DomainName>,
        config_files: &[PathBuf],
    ) -> Result<Option<Self>> {
        let domains = guarded(config)?;
        if crate::domain::boundary::others(&domains, own)
            .next()
            .is_none()
        {
            return Ok(None);
        }
        let guard = |harness: GuardedHarness| {
            guard_command(config_files, HookShell::of(harness))
                .map(|command| format!("{command} {}", harness.id()))
                .map_err(|_| DomainError::Invalid)
        };
        Ok(Some(Self {
            domains,
            own: own.cloned(),
            claude_guard: guard(GuardedHarness::ClaudeCode)?,
            codex_guard: guard(GuardedHarness::Codex)?,
        }))
    }

    /// The guard's command line for `harness`.
    fn guard(&self, harness: GuardedHarness) -> &str {
        match harness {
            GuardedHarness::Codex => &self.codex_guard,
            GuardedHarness::ClaudeCode => &self.claude_guard,
        }
    }

    /// Claude Code's per-run `--settings` document.
    #[must_use]
    pub fn claude_settings(&self) -> serde_json::Value {
        crate::domain::boundary::claude_settings(
            &self.domains,
            self.own.as_ref(),
            self.guard(GuardedHarness::ClaudeCode),
        )
    }

    /// The statements joining a Codex run's per-run overlay rules file.
    #[must_use]
    pub fn codex_rules(&self) -> String {
        crate::domain::boundary::codex_rules(&self.domains, self.own.as_ref())
    }

    /// The `-c` override handing a Codex run the guard on its argv, leaving
    /// its own `CODEX_HOME` as it is.
    #[must_use]
    pub fn codex_hook_args(&self) -> [String; 2] {
        [
            "-c".to_string(),
            crate::domain::boundary::codex_hook_override(self.guard(GuardedHarness::Codex)),
        ]
    }

    /// The overlay home's `hooks.json`, over the real home's own (`existing`).
    #[must_use]
    pub fn codex_hooks(&self, existing: Option<&serde_json::Value>) -> serde_json::Value {
        crate::domain::boundary::codex_hooks(existing, self.guard(GuardedHarness::Codex))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_guard_runs_the_cli_and_never_an_embedders_own_executable() {
        let cli = PathBuf::from("/opt/bin/oneharness");
        let found = || Some(PathBuf::from("/usr/bin/oneharness"));
        assert_eq!(guard_executable(Some(cli), found), "/opt/bin/oneharness");
        // An embedder's executable has no `domain guard`: the CLI on PATH is
        // what its runs register, and the bare name where there is none.
        let embedder = || Some(PathBuf::from("/opt/bin/orchestrator"));
        assert_eq!(guard_executable(embedder(), found), "/usr/bin/oneharness");
        assert_eq!(guard_executable(embedder(), || None), "oneharness");
        assert_eq!(guard_executable(None, || None), "oneharness");
    }

    #[test]
    fn a_hook_word_is_quoted_whenever_a_shell_would_split_or_expand_it() {
        assert_eq!(shell_word("/opt/bin/oneharness"), "/opt/bin/oneharness");
        assert_eq!(shell_word("C:\\bin\\oh.exe"), "C:/bin/oh.exe");
        assert_eq!(shell_word("/a dir/it's $HOME"), r"'/a dir/it'\''s $HOME'");
        assert_eq!(shell_word(""), "''");
    }

    fn cmd_word_ok(word: &str) -> String {
        cmd_word(word).unwrap()
    }

    /// A word holding `%` or `"` is refused on `cmd`, naming it and the
    /// character, wherever it sits in the guard's command line, and carried
    /// as it is in a POSIX shell.
    #[test]
    fn a_percent_or_quote_word_is_refused_for_cmd_and_never_expanded() {
        for (word, held) in [
            ("C:\\a%USERPROFILE%\\x", "`%`"),
            ("%", "`%`"),
            ("Bash(C:/50%/x:*)", "`%`"),
            ("Bash(C:/x \" & calc :*)", "`\"`"),
            ("say \"hi\"", "`\"`"),
        ] {
            let refused = cmd_word(word).unwrap_err();
            assert_eq!(refused, Unquotable(word.to_string()));
            let message = refused.to_string();
            assert!(
                message.contains(word) && message.contains(held),
                "{message}"
            );
        }
        let config = [PathBuf::from("/cfg/100%PATH%/oneharness.toml")];
        assert!(guard_command(&config, HookShell::Cmd)
            .unwrap_err()
            .to_string()
            .contains("100%PATH%"));
        // Made absolute on the host (`C:\cfg\...` on Windows), then written
        // with `/` and single-quoted, its `%` carried as it is.
        let absolute = std::path::absolute(&config[0]).unwrap();
        let posix = absolute.to_string_lossy().replace('\\', "/");
        assert!(posix.ends_with("/cfg/100%PATH%/oneharness.toml"), "{posix}");
        let rendered = guard_command(&config, HookShell::Posix).unwrap();
        assert!(
            rendered.contains(&format!(" --config '{posix}' ")),
            "{rendered}"
        );
    }

    /// A `cmd /C` word reads back, under the C runtime's argument rules, as
    /// the word it was: `cmd` acts on nothing inside the quotes.
    #[test]
    fn a_cmd_hook_word_is_double_quoted_whenever_cmd_would_split_or_act_on_it() {
        assert_eq!(cmd_word_ok("C:\\bin\\oh.exe"), "C:\\bin\\oh.exe");
        assert_eq!(cmd_word_ok("Bash(C:/x:*)"), "\"Bash(C:/x:*)\"");
        assert_eq!(
            cmd_word_ok("C:\\Program Files\\oh.exe"),
            "\"C:\\Program Files\\oh.exe\""
        );
        assert_eq!(cmd_word_ok("a & b"), "\"a & b\"");
        assert_eq!(cmd_word_ok("a dir\\"), "\"a dir\\\\\"");
        assert_eq!(cmd_word_ok(""), "\"\"");
        assert_eq!(HookShell::of(GuardedHarness::ClaudeCode), HookShell::Posix);
        assert_eq!(
            HookShell::of(GuardedHarness::Codex),
            if cfg!(windows) {
                HookShell::Cmd
            } else {
                HookShell::Posix
            }
        );
    }
}
