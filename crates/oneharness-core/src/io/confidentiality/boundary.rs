//! Resolving the declared domains' guarded paths, and the guard's own command.
use crate::domain::boundary::Guarded;
use crate::domain::config::{DomainKeyDeclaration, FileConfig};
use std::path::{Path, PathBuf};

/// Every declared domain's guarded paths, in each spelling that names them.
///
/// A root or key held by an environment variable that is unset here names no
/// path this process could guard; a domain's other paths still are.
#[must_use]
pub fn guarded(config: &FileConfig) -> Vec<Guarded> {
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
                DomainKeyDeclaration::Keyring { keyring } => (None, Some(keyring.service.clone())),
            };
            let mut paths = Vec::new();
            for path in root
                .into_iter()
                .chain(key)
                .chain(declaration.protect.iter().cloned())
                .filter(|path| path.is_absolute())
            {
                for spelling in spellings(&path, home.as_deref()) {
                    if !paths.contains(&spelling) {
                        paths.push(spelling);
                    }
                }
            }
            Guarded {
                name: name.clone(),
                paths,
                keyring_service,
            }
        })
        .collect()
}

/// `path` as declared, as the filesystem resolves it, and as a shell spells
/// it under the home directory.
fn spellings(path: &Path, home: Option<&Path>) -> Vec<String> {
    let mut found = vec![path.to_path_buf()];
    if let Ok(canonical) = std::fs::canonicalize(path) {
        found.push(canonical);
    }
    let mut spelled = Vec::new();
    for path in found {
        spelled.push(path.to_string_lossy().into_owned());
        if let Some(rest) = home.and_then(|home| path.strip_prefix(home).ok()) {
            let rest = rest.to_string_lossy();
            spelled.push(format!("~/{rest}"));
            spelled.push(format!("$HOME/{rest}"));
        }
    }
    spelled
}

/// The oneharness executable a per-run guard hook runs: this process when it
/// is the CLI, else the `oneharness` on `PATH` (a library embedder's own
/// executable has no `domain guard`). `None` when neither exists, or the path
/// could not ride a hook's command line.
#[must_use]
pub fn guard_executable() -> Option<String> {
    let cli = std::env::current_exe().ok().filter(|exe| {
        exe.file_stem()
            .is_some_and(|stem| stem.eq_ignore_ascii_case("oneharness"))
    });
    let exe = cli.or_else(|| which::which("oneharness").ok())?;
    let text = exe.to_string_lossy().replace('\\', "/");
    (!text.chars().any(char::is_whitespace)).then_some(text)
}
