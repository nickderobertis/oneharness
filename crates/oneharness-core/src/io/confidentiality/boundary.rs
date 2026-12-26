//! Resolving the declared domains' guarded paths, and the guard's own command.
use super::{DomainError, Result};
use crate::domain::boundary::{self, Guarded, GuardedPath, KeyringService};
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
    let home = std::env::var_os("HOME").map(PathBuf::from);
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
                for spelling in spellings(&path, home.as_deref())? {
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
/// it under the home directory. A path that is not Unicode has no spelling a
/// tool input could be matched against, so it is refused rather than guarded
/// under a different one.
fn spellings(path: &Path, home: Option<&Path>) -> Result<Vec<String>> {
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
        if let Some(rest) = home.and_then(|home| path.strip_prefix(home).ok()) {
            let rest = rest.to_str().ok_or(DomainError::Invalid)?;
            spelled.push(format!("~/{rest}"));
            spelled.push(format!("$HOME/{rest}"));
        }
    }
    Ok(spelled)
}

/// `tool_input` beside the resolved spelling of each absolute path it names,
/// for [`denies_call`] to read: a call that reaches a
/// domain through a link nobody declared (macOS's `/var`, a link to an
/// ancestor of the root) names it by a spelling no declaration holds, and
/// resolves to the one the guard does. A path is a whole string or one
/// shell word of it, under the home directory when spelled `~/` or `$HOME/`.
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
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let mut found = Vec::new();
    texts(tool_input, &mut found);
    let mut resolved = Vec::new();
    for text in found {
        let words = text
            .split(|c: char| c.is_whitespace() || "\"'`;|&()<>=,".contains(c))
            .chain([text]);
        for word in words {
            let homed = ["~/", "$HOME/", "${HOME}/"]
                .iter()
                .find_map(|prefix| word.strip_prefix(prefix))
                .zip(home.as_deref())
                .map(|(rest, home)| home.join(rest));
            let path = homed.unwrap_or_else(|| PathBuf::from(word));
            if !path.is_absolute() {
                continue;
            }
            let spelled = super::resolved(&path);
            if spelled != Path::new(word) {
                if let Some(spelled) = spelled.to_str() {
                    resolved.push(serde_json::Value::String(spelled.to_string()));
                }
            }
        }
    }
    serde_json::json!([tool_input, resolved])
}

/// Whether the guard refuses `harness`'s call of `tool` with `tool_input` from
/// a process inside `own` or in no declared domain. The file text of a
/// file-writing tool is split off before paths are resolved, so a resolved
/// spelling of that text is held to the same check as the text itself.
#[must_use]
pub fn denies_call(
    harness: &str,
    tool: Option<&str>,
    tool_input: &serde_json::Value,
    domains: &[Guarded],
    own: Option<&DomainName>,
) -> bool {
    let split = boundary::split_written(harness, tool, tool_input);
    boundary::denies(&resolving(&split.acted_on), domains, own)
        || boundary::names_guarded(&resolving(&split.written), domains, own)
}

/// The oneharness executable a sealed turn's guard hook runs: `current` (this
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
/// discovers none of them).
pub(crate) fn guard_command(config_files: &[PathBuf]) -> String {
    let executable = guard_executable(std::env::current_exe().ok(), || {
        which::which("oneharness").ok()
    });
    let mut guard = format!("{} domain guard", shell_word(&executable));
    for file in config_files {
        let file = std::path::absolute(file).unwrap_or_else(|_| file.clone());
        guard.push_str(&format!(
            " --config {}",
            shell_word(&file.to_string_lossy())
        ));
    }
    guard.push_str(" --format");
    guard
}

/// A sealed Codex turn's guard: the domain boundary, and every shell command
/// held to the executables `rules` (the run's resolved `allowed_tools`) grant.
pub(crate) fn sealed_codex_guard(
    config_files: &[PathBuf],
    rules: &[crate::domain::grant::ResolvedRule],
) -> String {
    allowlist_guard(&guard_command(config_files), rules)
}

/// [`sealed_codex_guard`] over an already built [`guard_command`].
fn allowlist_guard(guard: &str, rules: &[crate::domain::grant::ResolvedRule]) -> String {
    let mut guard = format!("{guard} codex --allowlist");
    for rule in rules {
        guard.push_str(&format!(" {}", shell_word(&rule.resolved())));
    }
    guard
}

/// What holds one run out of every declared domain but its own: the path rules
/// each harness is handed, and a sealed turn's guard hook beside them.
#[derive(Debug, Clone)]
pub struct RunIsolation {
    domains: Vec<Guarded>,
    /// The seal of a turn inside a domain; `None` outside every domain, where
    /// nothing inspects the run's tool calls.
    seal: Option<Seal>,
}

#[derive(Debug, Clone)]
struct Seal {
    own: DomainName,
    /// The guard's command line up to its `--format` value.
    guard: String,
}

impl RunIsolation {
    /// The isolation of a run of `config` inside `own` (or outside every
    /// domain), or `None` when no other domain is declared. `config_files`
    /// are the files `config` was loaded from: a sealed turn's guard reloads
    /// exactly those, since its relocated home discovers none of them.
    ///
    /// # Errors
    ///
    /// A declared domain names a path [`guarded`] refuses.
    pub fn plan(
        config: &FileConfig,
        own: Option<&DomainName>,
        config_files: &[PathBuf],
    ) -> Result<Option<Self>> {
        let domains = guarded(config)?;
        if boundary::others(&domains, own).next().is_none() {
            return Ok(None);
        }
        Ok(Some(Self {
            domains,
            seal: own.map(|own| Seal {
                own: own.clone(),
                guard: guard_command(config_files),
            }),
        }))
    }

    /// Claude Code's per-run `--settings` document.
    #[must_use]
    pub fn claude_settings(&self) -> serde_json::Value {
        match &self.seal {
            Some(seal) => boundary::sealed_claude_settings(
                &self.domains,
                &seal.own,
                &format!("{} claude-code", seal.guard),
            ),
            None => boundary::claude_denies(&self.domains, None),
        }
    }

    /// The statements joining a Codex run's per-run overlay rules file.
    #[must_use]
    pub fn codex_rules(&self) -> String {
        boundary::codex_rules(&self.domains, self.seal.as_ref().map(|seal| &seal.own))
    }

    /// The `hooks.json` of a sealed Codex turn's overlay: the sealed home's own
    /// guard, holding the turn to `rules`, and the boundary beside it. `None`
    /// outside every domain.
    #[must_use]
    pub fn codex_hooks(
        &self,
        rules: &[crate::domain::grant::ResolvedRule],
    ) -> Option<serde_json::Value> {
        self.seal.as_ref().map(|seal| {
            let own = boundary::codex_hooks(None, &allowlist_guard(&seal.guard, rules));
            boundary::codex_hooks(Some(&own), &format!("{} codex", seal.guard))
        })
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
        // what its sealed runs register, and the bare name where there is none.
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
}
