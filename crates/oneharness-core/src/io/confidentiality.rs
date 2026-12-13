//! Domain-owned plaintext lifetimes and authenticated, audited encrypted storage.
pub(crate) use crate::domain::config::DomainName;
use crate::domain::config::{DomainDeclaration, DomainKeyDeclaration, SealedId, VariantConfig};
use crate::domain::control::SealedSessionKey;
use crate::domain::harness::HarnessIdentity;
use chacha20poly1305::{
    aead::{rand_core::RngCore, Aead, KeyInit, OsRng},
    XChaCha20Poly1305, XNonce,
};
use fs2::FileExt;
use serde::{Deserialize, Serialize};
use std::fs::{self, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
mod boundary;
mod exec;
mod export;
mod files;
#[cfg(windows)]
mod owner_only;
pub(crate) use boundary::{guard_command, sealed_codex_guard, GuardedHarness, HookShell};
pub use boundary::{guarded, resolving, RunIsolation};
pub use exec::{ExecError, ExecOutcome};
pub use export::{CheckOutcome, CheckVerdict, ExportOutcome, ExportRequest, ExportVerdict};
pub use files::{CloseOutcome, SharedFileName};
const LIVE_ENV: &str = "_ONEHARNESS_DOMAIN_LIVE";

/// Errors deliberately carry no underlying filesystem or provider diagnostics.
#[derive(Debug, thiserror::Error)]
pub enum DomainError {
    #[error("invalid confidentiality domain declaration")]
    Invalid,
    #[error("confidentiality domain operation failed")]
    Io,
    #[error("confidentiality domain key unavailable")]
    Key,
    #[error("confidentiality domain authentication failed")]
    Authentication,
}
type Result<T> = std::result::Result<T, DomainError>;
fn safe(value: &str) -> bool {
    crate::domain::config::valid_sealed_component(value)
}
fn directory(path: &Path) -> Result<()> {
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        // Ancestors may be platform aliases (for example macOS /var). Check
        // domain-owned directories separately before resolving their children.
        if !parent.is_dir() {
            directory(parent)?;
        }
    }
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.file_type().is_symlink() || !metadata.is_dir() => {
            return Err(DomainError::Invalid);
        }
        Ok(_) => (),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            create_private_dir(path).map_err(|_| DomainError::Io)?;
        }
        Err(_) => return Err(DomainError::Io),
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o700))
            .map_err(|_| DomainError::Io)?;
    }
    Ok(())
}
fn owned_file(root: &Path, path: &Path) -> Result<()> {
    let relative = path.strip_prefix(root).map_err(|_| DomainError::Invalid)?;
    let mut current = root.to_path_buf();
    let components: Vec<_> = relative.components().collect();
    for index in 0..=components.len() {
        match fs::symlink_metadata(&current) {
            Ok(metadata) => {
                let valid_type = if index == components.len() {
                    metadata.is_file()
                } else {
                    metadata.is_dir()
                };
                if metadata.file_type().is_symlink() || !valid_type {
                    return Err(DomainError::Invalid);
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(_) => return Err(DomainError::Io),
        }
        if let Some(component) = components.get(index) {
            current.push(component);
        }
    }
    Ok(())
}
/// Create the directory `path` owner-only from the moment it exists: on
/// Windows with a protected DACL granting only the current user and `SYSTEM`
/// ([`owner_only`]); on Unix [`directory`] narrows it to 0700 before anything
/// is written in it.
fn create_private_dir(path: &Path) -> std::io::Result<()> {
    #[cfg(windows)]
    {
        owner_only::create_dir(path)
    }
    #[cfg(not(windows))]
    {
        fs::create_dir(path)
    }
}
/// Make the existing file or directory `path` readable by its owner alone —
/// on Unix mode 0600 (a directory 0700), on Windows a protected DACL owned by
/// the current user granting only that user and `SYSTEM` — as a domain key
/// file must be before a domain reads it.
pub fn restrict_to_owner(path: &Path) -> std::io::Result<()> {
    #[cfg(windows)]
    {
        owner_only::restrict(path)
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = if fs::symlink_metadata(path)?.is_dir() {
            0o700
        } else {
            0o600
        };
        fs::set_permissions(path, fs::Permissions::from_mode(mode))
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = path;
        Ok(())
    }
}
/// Owner-only options for the domain's own files: created 0600 on Unix, and
/// on Windows with a protected DACL granting only the current user and
/// `SYSTEM`, so no byte of one is ever written under an inherited DACL.
///
/// Read access is part of every such handle because these files are locked:
/// Windows refuses to lock a handle opened for append alone, and its locks are
/// mandatory, so whatever is read under a lock is read through the handle that
/// holds it ([`read_shared`], the ledger's read-check-append).
fn private_options() -> PrivateOptions {
    let mut options = OpenOptions::new();
    options.read(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    PrivateOptions {
        options,
        create: false,
        create_new: false,
    }
}
/// [`OpenOptions`] whose creations are owner-only on every platform. Windows'
/// standard library cannot hand a security descriptor to the creation, so
/// there the file is first created owner-only ([`owner_only`]), empty, and
/// then opened as the options say.
struct PrivateOptions {
    options: OpenOptions,
    create: bool,
    create_new: bool,
}
impl PrivateOptions {
    fn create(&mut self, create: bool) -> &mut Self {
        self.create = create;
        self.options.create(create);
        self
    }
    fn create_new(&mut self, create_new: bool) -> &mut Self {
        self.create_new = create_new;
        self.options.create_new(create_new);
        self
    }
    fn truncate(&mut self, truncate: bool) -> &mut Self {
        self.options.truncate(truncate);
        self
    }
    fn append(&mut self, append: bool) -> &mut Self {
        self.options.append(append);
        self
    }
    fn open(&self, path: impl AsRef<Path>) -> std::io::Result<fs::File> {
        let path = path.as_ref();
        #[cfg(windows)]
        if self.create || self.create_new {
            match owner_only::create_file(path) {
                Ok(()) => {}
                Err(error)
                    if error.kind() == std::io::ErrorKind::AlreadyExists && !self.create_new => {}
                Err(error) => return Err(error),
            }
            // It exists now, owner-only if this call made it: open it as it is.
            let mut options = self.options.clone();
            options.create(false).create_new(false);
            return options.open(path);
        }
        self.options.open(path)
    }
}
/// Read a domain file whole under a shared lock, through the locking handle:
/// a second handle would be refused by a writer's lock on Windows.
fn read_shared(mut file: fs::File) -> std::io::Result<String> {
    FileExt::lock_shared(&file)?;
    let mut text = String::new();
    file.read_to_string(&mut text)?;
    Ok(text)
}

/// `path` as the filesystem resolves it, links and platform aliases (macOS's
/// `/var`) followed: its deepest existing ancestor canonicalized, under the
/// components not yet created. A domain's root is resolved once, here, so its
/// live areas, records, deny rules and the paths a child inherits all spell
/// one location one way. Windows' `\\?\` drive prefix is dropped, since a
/// child's environment and a harness's rules take the plain spelling.
pub(super) fn resolved(path: &Path) -> PathBuf {
    let mut pending = Vec::new();
    let mut existing = path;
    let canonical = loop {
        if let Ok(canonical) = fs::canonicalize(existing) {
            break canonical;
        }
        match (existing.parent(), existing.file_name()) {
            (Some(parent), Some(name)) => {
                pending.push(name);
                existing = parent;
            }
            _ => return path.to_path_buf(),
        }
    };
    let mut resolved = match canonical
        .to_str()
        .and_then(|text| text.strip_prefix(r"\\?\"))
    {
        Some(rest) if rest.as_bytes().get(1) == Some(&b':') => PathBuf::from(rest),
        _ => canonical,
    };
    resolved.extend(pending.into_iter().rev());
    resolved
}

/// A live area's id: one safe path component, as every live area's own
/// directory name is.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct LiveId(String);

impl LiveId {
    pub(crate) fn new(id: &str) -> Option<Self> {
        safe(id).then(|| Self(id.to_string()))
    }

    pub(crate) fn as_str(&self) -> &str {
        &self.0
    }
}

/// Whether a caller opened the live area it runs in, and so closes it, or
/// inherited one its opener closes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LiveOwnership {
    Owned,
    Inherited,
}

/// A fresh live area id: 16 random lowercase hex characters, short so the
/// area's `tmp` stays within the unix-socket address budget a sealed
/// harness's sandbox binds its sockets under.
pub(crate) fn fresh_live_id() -> Result<LiveId> {
    let mut bytes = [0u8; 8];
    OsRng
        .try_fill_bytes(&mut bytes)
        .map_err(|_| DomainError::Io)?;
    Ok(LiveId(
        bytes.iter().map(|byte| format!("{byte:02x}")).collect(),
    ))
}

/// `path` made absolute and resolved as a domain's paths are, so a run's
/// working directory compares with its live area spelled one way.
pub(crate) fn resolving_path(path: &Path) -> PathBuf {
    resolved(&std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf()))
}

#[derive(Clone, Debug)]
pub struct Domain {
    name: DomainName,
    root: PathBuf,
    declaration: DomainDeclaration,
    variants: std::collections::BTreeMap<HarnessIdentity, VariantConfig>,
    /// The resolved config's environment layers (`[env]`, each
    /// `[harness.<id>]`'s `env` and variants), which a sealed credential is
    /// selected through exactly as an unsealed run's environment is.
    environment: crate::domain::config::FileConfig,
}
impl Domain {
    pub fn from_config(config: &crate::domain::config::FileConfig) -> Result<Option<Self>> {
        let Some(name) = &config.domain else {
            return Ok(None);
        };
        let declaration = config
            .domains
            .get(name)
            .ok_or(DomainError::Invalid)?
            .clone();
        let environment = crate::domain::config::FileConfig {
            env: config.env.clone(),
            harness: config.harness.clone(),
            allowed_tools: config.allowed_tools.clone(),
            ..Default::default()
        };
        Ok(Some(
            Self::new(name.clone(), declaration)?
                .with_environment(environment)
                .with_variants(
                    config
                        .harness
                        .iter()
                        .flat_map(|(harness, settings)| {
                            settings.variant.iter().map(move |(name, variant)| {
                                format!("{harness}:{name}")
                                    .parse::<HarnessIdentity>()
                                    .map(|identity| (identity, variant.clone()))
                                    .map_err(|_| DomainError::Invalid)
                            })
                        })
                        .collect::<Result<_>>()?,
                ),
        ))
    }
    pub fn new(name: String, declaration: DomainDeclaration) -> Result<Self> {
        let name = DomainName::try_from(name).map_err(|_| DomainError::Invalid)?;
        let mut config = crate::domain::config::FileConfig::default();
        config.domains.insert(name.to_string(), declaration.clone());
        crate::domain::config::validate(&config).map_err(|_| DomainError::Invalid)?;
        if declaration.protect.iter().any(|path| !path.is_absolute()) {
            return Err(DomainError::Invalid);
        }
        let root = match (&declaration.root, &declaration.root_from) {
            (Some(root), None) => PathBuf::from(root),
            (None, Some(var)) => PathBuf::from(std::env::var_os(var).ok_or(DomainError::Invalid)?),
            _ => return Err(DomainError::Invalid),
        };
        if !root.is_absolute() {
            return Err(DomainError::Invalid);
        }
        let root = resolved(&root);
        Ok(Self {
            name,
            root,
            declaration,
            variants: Default::default(),
            environment: Default::default(),
        })
    }
    fn with_environment(mut self, environment: crate::domain::config::FileConfig) -> Self {
        self.environment = environment;
        self
    }
    /// The config layers a cleared variant's environment is selected from.
    pub(crate) fn environment(&self) -> &crate::domain::config::FileConfig {
        &self.environment
    }
    fn with_variants(
        mut self,
        variants: std::collections::BTreeMap<HarnessIdentity, VariantConfig>,
    ) -> Self {
        self.variants = variants;
        self
    }
    pub fn variant(&self, name: &str) -> Option<&VariantConfig> {
        name.parse::<HarnessIdentity>()
            .ok()
            .and_then(|identity| self.variants.get(&identity))
    }
    pub(crate) fn identity(&self) -> &DomainName {
        &self.name
    }
    pub fn name(&self) -> &str {
        &self.name
    }
    pub fn root(&self) -> &Path {
        &self.root
    }
    pub fn declaration(&self) -> &DomainDeclaration {
        &self.declaration
    }
    // llmlint: ignore[invalid_states_unrepresentable] Task item 4 freezes Domain::open_live(id: &str); this public boundary validates the caller identifier before creating any path.
    pub fn open_live(&self, id: &str) -> Result<LiveArea> {
        if !safe(id) {
            return Err(DomainError::Invalid);
        }
        directory(&self.root)?;
        directory(&self.root.join("live"))?;
        // The shared files are decrypted into the area, so the key is
        // needed before the area exists.
        let binding = if self.declaration.files.is_empty() {
            None
        } else {
            Some(files::FilesBinding {
                store: self.store()?,
                names: self
                    .declaration
                    .files
                    .iter()
                    .map(|name| files::DeclaredFile::new(name).ok_or(DomainError::Invalid))
                    .collect::<Result<_>>()?,
            })
        };
        let path = self.root.join("live").join(id);
        create_private_dir(&path).map_err(|_| DomainError::Io)?;
        directory(&path)?;
        let area = LiveArea {
            name: self.name.clone(),
            path,
            files: binding,
        };
        let prepared = (|| {
            directory(&area.tmp())?;
            directory(&area.work_dir())?;
            directory(&area.files_dir())?;
            if let Some(binding) = &area.files {
                area.materialize(binding)?;
            }
            Ok(())
        })();
        if let Err(error) = prepared {
            let _ = fs::remove_dir_all(&area.path);
            return Err(error);
        }
        Ok(area)
    }
    pub fn inherited_live(&self) -> Result<Option<LiveArea>> {
        let Some(path) = std::env::var_os(LIVE_ENV) else {
            return Ok(None);
        };
        self.live_at(Path::new(&path)).map(Some)
    }
    /// Validate a child environment's area without mutating process-global environment.
    pub fn live_at(&self, path: &Path) -> Result<LiveArea> {
        for owned in [&self.root, &self.root.join("live"), path] {
            let metadata = fs::symlink_metadata(owned).map_err(|_| DomainError::Invalid)?;
            if metadata.file_type().is_symlink() || !metadata.is_dir() {
                return Err(DomainError::Invalid);
            }
        }
        let base = resolved(&self.root.join("live"));
        let resolved = resolved(path);
        if resolved.parent() != Some(base.as_path()) || !resolved.is_dir() {
            return Err(DomainError::Invalid);
        }
        let area = LiveArea {
            name: self.name.clone(),
            path: resolved,
            files: None,
        };
        // The area's own children are written through (prompt files, `TMPDIR`),
        // so one replaced by a link would carry plaintext out of the area. A
        // closed area has neither, and validating one creates nothing.
        for child in [area.tmp(), area.work_dir(), area.files_dir()] {
            match fs::symlink_metadata(&child) {
                Ok(metadata) if metadata.file_type().is_symlink() || !metadata.is_dir() => {
                    return Err(DomainError::Invalid);
                }
                Ok(_) => (),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => (),
                Err(_) => return Err(DomainError::Invalid),
            }
        }
        Ok(area)
    }
    fn key_path(&self) -> Result<PathBuf> {
        let path = match &self.declaration.key {
            DomainKeyDeclaration::File { file } => PathBuf::from(file),
            DomainKeyDeclaration::FileFrom { file_from } => {
                PathBuf::from(std::env::var_os(file_from).ok_or(DomainError::Key)?)
            }
            _ => return Err(DomainError::Key),
        };
        if !path.is_absolute() {
            return Err(DomainError::Key);
        }
        Ok(path)
    }
    /// Initialize without replacing either a root or a key already present.
    pub fn init(&self) -> Result<()> {
        if self.root.exists() {
            return Err(DomainError::Invalid);
        }
        create_private_dir(&self.root).map_err(|_| DomainError::Io)?;
        directory(&self.root)?;
        let result = (|| {
            let mut bytes = [0; 32];
            OsRng
                .try_fill_bytes(&mut bytes)
                .map_err(|_| DomainError::Key)?;
            match &self.declaration.key {
                DomainKeyDeclaration::Keyring { keyring } => {
                    // llmlint: ignore[changed_behavior_has_e2e] Native keyring services are unavailable on this Linux host; task item 6 platform selection is tested natively, and domain_run drives existing-entry refusal, provider errors and malformed keys with the keyring crate's mock provider.
                    let entry = keyring::Entry::new(&keyring.service, &keyring.account)
                        .map_err(|_| DomainError::Key)?;
                    match entry.get_secret() {
                        Err(keyring::Error::NoEntry) => (),
                        _ => return Err(DomainError::Key),
                    }
                    entry.set_secret(&bytes).map_err(|_| DomainError::Key)?;
                }
                _ => {
                    private_options()
                        .create_new(true)
                        .open(self.key_path()?)
                        .and_then(|mut f| f.write_all(&bytes))
                        .map_err(|_| DomainError::Key)?;
                }
            }
            Ok(())
        })();
        if result.is_err() {
            let _ = fs::remove_dir(&self.root);
        }
        result
    }
    /// Archive native harness artifacts before the plaintext live area is removed.
    pub fn seal_live(&self, live: &LiveArea, reference: &SealedRef) -> Result<()> {
        self.live_at(live.path())?;
        if !reference.0.starts_with(&format!("{}:history/", self.name)) {
            return Err(DomainError::Invalid);
        }
        fn visit(
            store: &DomainStore,
            base: &Path,
            path: &Path,
            reference: &SealedRef,
        ) -> Result<()> {
            for entry in fs::read_dir(path).map_err(|_| DomainError::Io)? {
                let entry = entry.map_err(|_| DomainError::Io)?;
                let kind = entry.file_type().map_err(|_| DomainError::Io)?;
                if kind.is_symlink() {
                    continue;
                }
                if kind.is_dir() {
                    visit(store, base, &entry.path(), reference)?;
                } else if kind.is_file() {
                    let bytes = fs::read(entry.path()).map_err(|_| DomainError::Io)?;
                    let record = serde_json::json!({"type":"live-artifact", "path": entry.path().strip_prefix(base).map_err(|_| DomainError::Invalid)?.to_string_lossy(), "text":String::from_utf8(bytes.clone()).ok(), "bytes":bytes});
                    let mut line = serde_json::to_vec(&record).map_err(|_| DomainError::Io)?;
                    line.push(b'\n');
                    let (_, rest) = reference.0.split_once(':').ok_or(DomainError::Invalid)?;
                    let (kind, id) = rest.split_once('/').ok_or(DomainError::Invalid)?;
                    store.put(kind, id, &line)?;
                }
            }
            Ok(())
        }
        visit(&self.store()?, live.path(), live.path(), reference)
    }
    /// Why this domain's key file is not its reader's alone on Windows — the
    /// account other than the current user that owns it or that its DACL
    /// grants, named (`DOMAIN\name (S-…)`), or an inherited DACL — the reason
    /// [`Domain::store`] refuses it. `None` for a keyring key, a key file only
    /// its owner can reach, one that cannot be read, and on every other
    /// platform, where the refusal is the file's mode.
    #[must_use]
    pub fn key_file_exposure(&self) -> Option<String> {
        #[cfg(windows)]
        {
            if matches!(self.declaration.key, DomainKeyDeclaration::Keyring { .. }) {
                return None;
            }
            owner_only::key_exposure(&self.key_path().ok()?)
                .ok()
                .flatten()
        }
        #[cfg(not(windows))]
        {
            None
        }
    }
    /// Record that `reader` was refused `reference` because it is outside
    /// this domain. Neither the key nor the store is opened: the entry is
    /// the audit log's alone.
    pub fn refuse_read(&self, reference: &SealedRef, reader: &AuditReader) -> Result<()> {
        if reference.domain() != self.name() {
            return Err(DomainError::Invalid);
        }
        self.append_audit(reference, reader, AuditOutcome::Refused)
    }
    fn append_audit(
        &self,
        reference: &SealedRef,
        reader: &AuditReader,
        outcome: AuditOutcome,
    ) -> Result<()> {
        let at = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|_| DomainError::Io)?
            .as_millis()
            .try_into()
            .map_err(|_| DomainError::Io)?;
        let audit = AuditRecord {
            at,
            reader: reader.verb.clone(),
            pid: std::num::NonZeroU32::new(std::process::id()).ok_or(DomainError::Io)?,
            reference: reference.clone(),
            outcome: Some(outcome),
            membership: reader.membership.clone(),
            session: reader.session.clone(),
            run_id: reader.run_id,
        };
        let audit = serde_json::to_string(&audit).map_err(|_| DomainError::Io)?;
        owned_file(&self.root, &self.root.join("audit.jsonl"))?;
        // llmlint: ignore[boundary_inputs_validated] The threat model in docs/confidentiality-domains.md excludes adversarial concurrent same-user symlink swaps: the user chose guard/instructions and encryption, not a hard OS boundary. Pre-open link rejection stays tested.
        let mut file = private_options()
            .create(true)
            .append(true)
            .open(self.root.join("audit.jsonl"))
            .map_err(|_| DomainError::Io)?;
        file.lock_exclusive().map_err(|_| DomainError::Io)?;
        writeln!(file, "{audit}").map_err(|_| DomainError::Io)
    }
    pub fn store(&self) -> Result<DomainStore> {
        let bytes = match &self.declaration.key {
            DomainKeyDeclaration::Keyring { keyring } => {
                // llmlint: ignore[changed_behavior_has_e2e] Native Keychain, Credential Manager and Secret Service are platform facilities; domain_run tests our provider failure and malformed-secret handling with keyring's mock store, alongside native builder selection.
                keyring::Entry::new(&keyring.service, &keyring.account)
                    .map_err(|_| DomainError::Key)?
                    .get_secret()
                    .map_err(|_| DomainError::Key)?
            }
            _ => {
                let path = self.key_path()?;
                let metadata = fs::symlink_metadata(&path).map_err(|_| DomainError::Key)?;
                if !metadata.is_file() || metadata.file_type().is_symlink() {
                    return Err(DomainError::Key);
                }
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    if metadata.permissions().mode() & 0o777 != 0o600 {
                        return Err(DomainError::Key);
                    }
                }
                #[cfg(windows)]
                if !matches!(owner_only::key_exposure(&path), Ok(None)) {
                    return Err(DomainError::Key);
                }
                // llmlint: ignore[boundary_inputs_validated] The threat model in docs/confidentiality-domains.md excludes adversarial concurrent same-user symlink swaps: the user chose guard/instructions and encryption, not a hard OS boundary. Pre-open link rejection stays tested.
                fs::read(path).map_err(|_| DomainError::Key)?
            }
        };
        let key: [u8; 32] = bytes.try_into().map_err(|_| DomainError::Key)?;
        self.store_with(DomainKey::from_bytes(key))
    }
    pub fn store_with(&self, key: DomainKey) -> Result<DomainStore> {
        directory(&self.root)?;
        directory(&self.root.join("history"))?;
        Ok(DomainStore {
            domain: self.clone(),
            key,
        })
    }
}

/// An authenticated-read attempt recorded under the domain root.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct AuditRecord {
    pub at: u64,
    /// The verb that read (`oneharness history show`, `oneharness domain
    /// export`, or a library caller's own label).
    pub reader: String,
    pub pid: std::num::NonZeroU32,
    #[serde(rename = "ref")]
    pub reference: SealedRef,
    /// Whether the read was made or refused. Every entry written since
    /// readers were attributed carries it; an entry without it predates that.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outcome: Option<AuditOutcome>,
    /// The domain the reading process was inside (`ONEHARNESS_DOMAIN`).
    /// Absent on an attributed entry, the reader was outside every domain.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub membership: Option<DomainName>,
    /// The `oneharness run --session` name the reader ran under
    /// (`ONEHARNESS_SESSION`), when it had one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session: Option<AuditSession>,
    /// The history id of the `oneharness run` the reader ran under
    /// (`ONEHARNESS_RUN_ID`), when it had one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_id: Option<crate::domain::history::HistoryId>,
}

/// What became of an audited read.
#[derive(
    Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize, schemars::JsonSchema,
)]
#[serde(rename_all = "lowercase")]
pub enum AuditOutcome {
    /// The reader was inside the domain, so the read was let through. The
    /// entry is written before the store is opened (an unaudited read is
    /// never made), so it records the permission, not that decryption then
    /// succeeded: a missing key or a failed authentication follows it.
    Permitted,
    /// The reader was outside the domain: no key was opened and nothing
    /// was decrypted.
    Refused,
}

/// The environment variable naming the `oneharness run --session` a process
/// runs under; `oneharness run` sets it on every harness it spawns.
pub const SESSION_ENV: &str = "ONEHARNESS_SESSION";
/// The environment variable holding the history id of the `oneharness run` a
/// process runs under; `oneharness run` sets it on every harness it spawns.
pub const RUN_ID_ENV: &str = "ONEHARNESS_RUN_ID";
/// The environment variable a sealed run and `oneharness domain exec` set to
/// the domain their process is inside: the membership the guard and every
/// decrypting read decide by.
pub const MEMBERSHIP_ENV: &str = "ONEHARNESS_DOMAIN";

/// A session name as an audit entry records it: 1 to 128 characters, none of
/// them a control character.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct AuditSession(String);
impl TryFrom<String> for AuditSession {
    type Error = &'static str;
    fn try_from(value: String) -> std::result::Result<Self, Self::Error> {
        if value.is_empty() || value.chars().count() > 128 || value.chars().any(char::is_control) {
            return Err("a session name of 1 to 128 characters, none a control character");
        }
        Ok(Self(value))
    }
}
impl From<AuditSession> for String {
    fn from(session: AuditSession) -> Self {
        session.0
    }
}
impl std::ops::Deref for AuditSession {
    type Target = str;
    fn deref(&self) -> &str {
        &self.0
    }
}
impl schemars::JsonSchema for AuditSession {
    fn inline_schema() -> bool {
        true
    }
    fn schema_name() -> std::borrow::Cow<'static, str> {
        "AuditSession".into()
    }
    fn json_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
        schemars::json_schema!({
            "type": "string",
            "minLength": 1,
            "maxLength": 128,
            // A forbidden-character search, not an anchored whole-string
            // match: `$` matches before a final newline in Python's `re`, so
            // an anchored pattern would let "name\n" through there.
            "not": { "pattern": "[\\u0000-\\u001f\\u007f-\\u009f]" }
        })
    }
}

/// Who is reading: the verb, and the membership, session and run the
/// reading process's environment places it in. A value that does not parse
/// (a domain name outside the grammar, a run id that is no history id) is
/// none: it attributes nothing, and is inside no domain.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct AuditReader {
    pub verb: String,
    pub membership: Option<DomainName>,
    pub session: Option<AuditSession>,
    pub run_id: Option<crate::domain::history::HistoryId>,
}
impl AuditReader {
    /// `verb`, placed by the values `get` returns for [`MEMBERSHIP_ENV`],
    /// [`SESSION_ENV`] and [`RUN_ID_ENV`]. Pure: [`Self::from_env`] passes
    /// the process environment.
    pub fn new(verb: &str, get: impl Fn(&str) -> Option<String>) -> Self {
        Self {
            verb: verb.to_string(),
            membership: get(MEMBERSHIP_ENV).and_then(|name| DomainName::try_from(name).ok()),
            session: get(SESSION_ENV).and_then(|name| AuditSession::try_from(name).ok()),
            run_id: get(RUN_ID_ENV).and_then(|id| id.parse().ok()),
        }
    }
    /// `verb`, placed by this process's own environment.
    pub fn from_env(verb: &str) -> Self {
        Self::new(verb, |name| std::env::var(name).ok())
    }
    /// Whether the reading process is inside `domain`.
    pub fn inside(&self, domain: &Domain) -> bool {
        self.membership.as_ref() == Some(&domain.name)
    }
}

#[derive(Clone, Debug)]
pub struct LiveArea {
    name: DomainName,
    path: PathBuf,
    /// The shared files this process materialized here, which its close
    /// seals back; `None` for an inherited area, which is its caller's.
    files: Option<files::FilesBinding>,
}
impl LiveArea {
    pub fn path(&self) -> &Path {
        &self.path
    }
    pub fn tmp(&self) -> PathBuf {
        self.path.join("tmp")
    }
    /// Why Claude Code's sandbox could not bind its socket under this area's
    /// `tmp` on this platform, naming the socket's path (the area id and the socket's
    /// random part masked, its length kept), its length and the limit.
    pub(crate) fn claude_socket_refusal(&self) -> Option<String> {
        let id = self.path.file_name().map_or(0, |name| name.len());
        let shown = self
            .path
            .parent()
            .map(|live| live.join("X".repeat(id)).join("tmp"))
            .unwrap_or_default();
        crate::domain::sandbox::claude_sandbox_socket_too_long(&self.tmp(), &shown)
    }
    pub fn work_dir(&self) -> PathBuf {
        self.path.join("work")
    }
    // llmlint: ignore[invalid_states_unrepresentable] Task item 4 fixes LiveArea::harness_dir(harness_id) for the billing and stacked exec callers; this string input is validated before constructing the directory.
    pub fn harness_dir(&self, harness_id: &str) -> Result<PathBuf> {
        if !safe(harness_id) {
            return Err(DomainError::Invalid);
        }
        directory(&self.path)?;
        directory(&self.path.join("harness"))?;
        let path = self.path.join("harness").join(harness_id);
        directory(&path)?;
        Ok(path)
    }
    pub(crate) fn child_directory(&self, components: &[&str]) -> Result<PathBuf> {
        directory(&self.path)?;
        let mut path = self.path.clone();
        for component in components {
            if !safe(component) {
                return Err(DomainError::Invalid);
            }
            path.push(component);
            directory(&path)?;
        }
        Ok(path)
    }
    pub fn child_env(&self) -> Vec<(String, String)> {
        vec![
            ("ONEHARNESS_DOMAIN".into(), self.name.to_string()),
            (LIVE_ENV.into(), self.path.to_string_lossy().into_owned()),
            (
                "ONEHARNESS_DOMAIN_FILES".into(),
                self.files_dir().to_string_lossy().into_owned(),
            ),
        ]
    }
    /// Seal back the shared files this area changed, then remove the area.
    /// The area is removed even when sealing fails, so no plaintext outlives
    /// it; the failure is still returned.
    pub fn close(self) -> Result<CloseOutcome> {
        let sealed = match &self.files {
            Some(binding) => self.seal_files(binding),
            None => Ok(CloseOutcome::default()),
        };
        let removed = fs::remove_dir_all(&self.path).map_err(|_| DomainError::Io);
        let outcome = sealed?;
        removed?;
        Ok(outcome)
    }
    // llmlint: ignore[invalid_states_unrepresentable] Task item 7a freezes the live ledger's string history ids; this boundary validates both writes and subsequent disk reads.
    pub fn append_history_id(&self, id: &str) -> Result<()> {
        let id = SealedId::try_from(id.to_owned()).map_err(|_| DomainError::Invalid)?;
        self.append_listed(&self.path.join("history-ids"), &id)
    }
    /// Append `id` to the id list `file` of this area, once, under its lock.
    fn append_listed(&self, file: &Path, id: &SealedId) -> Result<()> {
        owned_file(&self.path, file)?;
        // llmlint: ignore-block[boundary_inputs_validated] The threat model in docs/confidentiality-domains.md excludes adversarial concurrent same-user symlink swaps: the user chose guard/instructions and encryption, not a hard OS boundary. Pre-open link rejection stays tested.
        let mut file = private_options()
            .create(true)
            .append(true)
            .open(file)
            .map_err(|_| DomainError::Io)?;
        file.lock_exclusive().map_err(|_| DomainError::Io)?;
        let mut existing = String::new();
        file.read_to_string(&mut existing)
            .map_err(|_| DomainError::Io)?;
        // llmlint: ignore-end[boundary_inputs_validated]
        if existing.lines().any(|line| !safe(line)) {
            return Err(DomainError::Invalid);
        }
        if !existing.lines().any(|line| line == &**id) {
            writeln!(file, "{}", &**id).map_err(|_| DomainError::Io)?;
        }
        Ok(())
    }
    // llmlint: ignore[invalid_states_unrepresentable] Task item 7a fixes LiveArea::history_ids() -> Result<Vec<String>> as the stacked export task's ledger interface; every disk entry is validated here.
    pub fn history_ids(&self) -> Result<Vec<String>> {
        Ok(self
            .listed(&self.path.join("history-ids"))?
            .into_iter()
            .map(String::from)
            .collect())
    }
    /// The id list `file` of this area, each entry validated; empty when absent.
    fn listed(&self, file: &Path) -> Result<Vec<SealedId>> {
        owned_file(&self.path, file)?;
        // llmlint: ignore[boundary_inputs_validated] The threat model in docs/confidentiality-domains.md excludes adversarial concurrent same-user symlink swaps: the user chose guard/instructions and encryption, not a hard OS boundary. Pre-open link rejection stays tested.
        match fs::File::open(file).and_then(read_shared) {
            Ok(text) => text
                .lines()
                .map(|id| SealedId::try_from(id.to_owned()).map_err(|_| DomainError::Invalid))
                .collect(),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(vec![]),
            Err(_) => Err(DomainError::Io),
        }
    }
    /// Record that the run serving control session `session` in this area
    /// writes sealed history `id`. A run records each one it begins before
    /// its harness spawns, so an interrupt of one session is archived under
    /// that session's run and no other sharing the area.
    pub fn bind_session_history(&self, session: &SealedSessionKey, id: &SealedId) -> Result<()> {
        let file = self
            .child_directory(&["session-history"])?
            .join(session.as_str());
        self.append_listed(&file, id)
    }
    /// The sealed history id of the run last serving control session
    /// `session` in this area, or `None` when no run of it began here.
    pub fn session_history(&self, session: &SealedSessionKey) -> Result<Option<SealedId>> {
        let file = self.path.join("session-history").join(session.as_str());
        Ok(self.listed(&file)?.pop())
    }
}

/// A caller-provided key is never formatted into diagnostics.
#[derive(Clone)]
pub struct DomainKey([u8; 32]);
impl DomainKey {
    pub fn from_bytes(bytes: [u8; 32]) -> Self {
        Self(bytes)
    }
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(try_from = "String", into = "String")]
pub struct SealedRef(String);
impl TryFrom<String> for SealedRef {
    type Error = DomainError;
    fn try_from(value: String) -> Result<Self> {
        value.parse()
    }
}
impl SealedRef {
    fn domain(&self) -> &str {
        self.0.split_once(':').map_or("", |(domain, _)| domain)
    }
}
impl From<SealedRef> for String {
    fn from(value: SealedRef) -> Self {
        value.0
    }
}
impl schemars::JsonSchema for SealedRef {
    fn inline_schema() -> bool {
        true
    }
    fn schema_name() -> std::borrow::Cow<'static, str> {
        "SealedRef".into()
    }
    fn json_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
        schemars::json_schema!({
            "type": "string",
            "pattern": crate::domain::config::SEALED_REF_SCHEMA_PATTERN
        })
    }
}
impl std::fmt::Display for SealedRef {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(f)
    }
}
impl std::str::FromStr for SealedRef {
    type Err = DomainError;
    fn from_str(s: &str) -> Result<Self> {
        let (domain, rest) = s.split_once(':').ok_or(DomainError::Invalid)?;
        let (kind, id) = rest.split_once('/').ok_or(DomainError::Invalid)?;
        if !crate::domain::config::valid_domain_name(domain) || !safe(kind) || !safe(id) {
            return Err(DomainError::Invalid);
        }
        Ok(Self(s.into()))
    }
}
#[derive(Clone)]
pub struct DomainStore {
    domain: Domain,
    key: DomainKey,
}
impl DomainStore {
    // llmlint: ignore[invalid_states_unrepresentable] Task item 6 freezes DomainStore::put(kind, name, bytes) for callers and the stacked export task; components are validated before any storage path is formed.
    pub fn put(&self, kind: &str, name: &str, bytes: &[u8]) -> Result<SealedRef> {
        if !safe(kind) || !safe(name) {
            return Err(DomainError::Invalid);
        }
        let reference = SealedRef(format!("{}:{kind}/{name}", self.domain.name));
        let path = self.path(&reference)?;
        owned_file(&self.domain.root, &path)?;
        directory(path.parent().ok_or(DomainError::Invalid)?)?;
        let mut nonce = [0; 24];
        OsRng
            .try_fill_bytes(&mut nonce)
            .map_err(|_| DomainError::Key)?;
        let cipher = XChaCha20Poly1305::new((&self.key.0).into());
        let encrypted = cipher
            .encrypt(
                XNonce::from_slice(&nonce),
                chacha20poly1305::aead::Payload {
                    msg: bytes,
                    aad: reference.0.as_bytes(),
                },
            )
            .map_err(|_| DomainError::Authentication)?;
        let line = serde_json::to_vec(&(nonce.to_vec(), encrypted)).map_err(|_| DomainError::Io)?;
        // llmlint: ignore[boundary_inputs_validated] The threat model in docs/confidentiality-domains.md excludes adversarial concurrent same-user symlink swaps: the user chose guard/instructions and encryption, not a hard OS boundary. Pre-open link rejection stays tested.
        let mut file = private_options()
            .create(true)
            .append(true)
            .open(path)
            .map_err(|_| DomainError::Io)?;
        file.lock_exclusive().map_err(|_| DomainError::Io)?;
        file.write_all(&line)
            .and_then(|()| file.write_all(b"\n"))
            .map_err(|_| DomainError::Io)?;
        Ok(reference)
    }
    fn path(&self, reference: &SealedRef) -> Result<PathBuf> {
        let parsed: SealedRef = reference.0.parse()?;
        let (domain, rest) = parsed.0.split_once(':').ok_or(DomainError::Invalid)?;
        if domain != self.domain.name() {
            return Err(DomainError::Invalid);
        }
        Ok(self.domain.root.join("history").join(rest))
    }
    /// Decrypt `reference`, first auditing the read under `reader` placed by
    /// this process's environment ([`AuditReader::from_env`]).
    pub fn get(&self, reference: &SealedRef, reader: &str) -> Result<Vec<u8>> {
        self.get_as(reference, &AuditReader::from_env(reader))
    }
    /// Decrypt `reference`, first auditing the read under `reader`.
    pub fn get_as(&self, reference: &SealedRef, reader: &AuditReader) -> Result<Vec<u8>> {
        let path = self.path(reference)?;
        self.domain
            .append_audit(reference, reader, AuditOutcome::Permitted)?;
        owned_file(&self.domain.root, &path)?;
        // llmlint: ignore[boundary_inputs_validated] The threat model in docs/confidentiality-domains.md excludes adversarial concurrent same-user symlink swaps: the user chose guard/instructions and encryption, not a hard OS boundary. Pre-open link rejection stays tested.
        let records = fs::File::open(path)
            .and_then(read_shared)
            .map_err(|_| DomainError::Io)?;
        if records.is_empty() {
            return Err(DomainError::Authentication);
        }
        let cipher = XChaCha20Poly1305::new((&self.key.0).into());
        let mut result = vec![];
        for line in records.lines() {
            let (nonce, encrypted): (Vec<u8>, Vec<u8>) =
                serde_json::from_str(line).map_err(|_| DomainError::Authentication)?;
            if nonce.len() != 24 {
                return Err(DomainError::Authentication);
            }
            result.extend(
                cipher
                    .decrypt(
                        XNonce::from_slice(&nonce),
                        chacha20poly1305::aead::Payload {
                            msg: &encrypted,
                            aad: reference.0.as_bytes(),
                        },
                    )
                    .map_err(|_| DomainError::Authentication)?,
            );
        }
        Ok(result)
    }
    pub fn audit(&self) -> Result<Vec<AuditRecord>> {
        owned_file(&self.domain.root, &self.domain.root.join("audit.jsonl"))?;
        // llmlint: ignore[boundary_inputs_validated] The threat model in docs/confidentiality-domains.md excludes adversarial concurrent same-user symlink swaps: the user chose guard/instructions and encryption, not a hard OS boundary. Pre-open link rejection stays tested.
        match fs::File::open(self.domain.root.join("audit.jsonl")).and_then(read_shared) {
            Ok(text) => text
                .lines()
                .map(|line| {
                    let entry: AuditRecord =
                        serde_json::from_str(line).map_err(|_| DomainError::Io)?;
                    self.path(&entry.reference)?;
                    Ok(entry)
                })
                .collect(),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(vec![]),
            Err(_) => Err(DomainError::Io),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::io::scratch::ScratchDir;
    fn domain(scratch: &Path) -> Domain {
        let declaration: DomainDeclaration = toml::from_str(&format!(
            "root = {:?}\nkey = {{ file = {:?} }}",
            scratch.join("sealed").to_string_lossy(),
            scratch.join("key").to_string_lossy()
        ))
        .unwrap();
        Domain::new("private".into(), declaration).unwrap()
    }
    #[cfg(unix)]
    #[test]
    fn restricting_to_the_owner_makes_a_loose_key_open_the_store() {
        use std::os::unix::fs::PermissionsExt;
        let scratch = ScratchDir::new("restrict-to-owner").unwrap();
        let domain = domain(&scratch);
        domain.init().unwrap();
        let key = scratch.join("key");
        let dir = scratch.join("dir");
        fs::create_dir(&dir).unwrap();
        for path in [&key, &dir] {
            fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
        }
        assert!(matches!(domain.store(), Err(DomainError::Key)));
        // Unix names no grantee: the refusal is the file's mode.
        assert_eq!(domain.key_file_exposure(), None);
        restrict_to_owner(&key).unwrap();
        restrict_to_owner(&dir).unwrap();
        let mode = |path: &Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
        assert_eq!((mode(&key), mode(&dir)), (0o600, 0o700));
        assert!(domain.store().is_ok());
    }
    /// A refusal is the audit log's alone: it needs no key, records who was
    /// refused, and is never written for another domain's reference.
    #[test]
    fn a_refused_read_is_audited_without_a_key() {
        let scratch = ScratchDir::new("domain-refusal").unwrap();
        let domain = domain(&scratch);
        fs::create_dir(scratch.join("sealed")).unwrap();
        let reader = AuditReader::new("reader-verb", |name| match name {
            MEMBERSHIP_ENV => Some("other".into()),
            SESSION_ENV => Some("\u{7}".into()),
            RUN_ID_ENV => Some("0198f0d0-7b31-7000-8000-000000000001".into()),
            _ => None,
        });
        assert!(!reader.inside(&domain));
        let foreign: SealedRef = "other:history/id".parse().unwrap();
        assert!(matches!(
            domain.refuse_read(&foreign, &reader),
            Err(DomainError::Invalid)
        ));
        let reference: SealedRef = "private:history/id".parse().unwrap();
        domain.refuse_read(&reference, &reader).unwrap();
        assert!(!scratch.join("key").exists());
        let entry: serde_json::Value = serde_json::from_str(
            fs::read_to_string(scratch.join("sealed/audit.jsonl"))
                .unwrap()
                .trim(),
        )
        .unwrap();
        assert_eq!(entry["outcome"], "refused");
        assert_eq!(entry["membership"], "other");
        assert_eq!(entry["reader"], "reader-verb");
        assert_eq!(entry["run_id"], "0198f0d0-7b31-7000-8000-000000000001");
        // A session that is no session name attributes nothing.
        assert!(entry.get("session").is_none(), "{entry}");
    }

    #[test]
    fn public_domain_boundaries_reject_malformed_identity_and_references() {
        let scratch = ScratchDir::new("domain-validation").unwrap();
        let declaration = domain(&scratch).declaration().clone();
        for name in ["Private", "private_domain", "../private", ""] {
            assert!(Domain::new(name.into(), declaration.clone()).is_err());
        }
        for reference in ["private:session/../id", "Private:session/id", "garbage"] {
            assert!(serde_json::from_value::<SealedRef>(serde_json::json!(reference)).is_err());
        }
        let valid: SealedRef =
            serde_json::from_value(serde_json::json!("private:session/id")).unwrap();
        assert_eq!(valid.to_string(), "private:session/id");
    }

    #[test]
    fn constructor_validates_directly_deserialized_policy() {
        let scratch = ScratchDir::new("domain-direct-policy").unwrap();
        let declaration = serde_json::to_value(domain(&scratch).declaration()).unwrap();
        for (field, value) in [
            (
                "key",
                serde_json::json!({"keyring":{"service":"","account":"account"}}),
            ),
            ("key", serde_json::json!({"file_from":"invalid-variable"})),
            ("root_from", serde_json::json!("invalid-variable")),
            ("protect", serde_json::json!(["relative"])),
            ("export", serde_json::json!({"bad_kind":[]})),
            (
                "export",
                serde_json::json!({"result":[{"name":"check","command":[],"timeout_secs":300}]}),
            ),
        ] {
            let mut invalid = declaration.clone();
            invalid[field] = value;
            if field == "root_from" {
                invalid.as_object_mut().unwrap().remove("root");
            }
            let invalid: DomainDeclaration = serde_json::from_value(invalid).unwrap();
            assert!(Domain::new("private".into(), invalid).is_err(), "{field}");
        }
        assert!(Domain::new(
            "private".into(),
            serde_json::from_value(declaration).unwrap()
        )
        .is_ok());
    }

    /// Link `link` to the directory `target` (on Windows a directory
    /// symbolic link, which an account makes only holding the privilege, as
    /// the GitHub-hosted runners' administrator does).
    fn link_dir(target: &Path, link: &Path) {
        #[cfg(unix)]
        std::os::unix::fs::symlink(target, link).unwrap();
        #[cfg(windows)]
        std::os::windows::fs::symlink_dir(target, link).unwrap();
    }

    /// Remove a link [`link_dir`] made: Windows removes a directory link as
    /// the directory it stands for, Unix as a file.
    fn unlink_dir(link: &Path) {
        #[cfg(unix)]
        fs::remove_file(link).unwrap();
        #[cfg(windows)]
        fs::remove_dir(link).unwrap();
    }

    /// Link `link` to the file `target`.
    fn symlink(target: &Path, link: &Path) -> std::io::Result<()> {
        #[cfg(unix)]
        return std::os::unix::fs::symlink(target, link);
        #[cfg(windows)]
        return std::os::windows::fs::symlink_file(target, link);
    }

    #[test]
    fn store_and_live_area_refuse_link_redirection_and_nonregular_keys() {
        let scratch = ScratchDir::new("domain-link-boundaries").unwrap();
        let domain = domain(&scratch);
        domain.init().unwrap();
        let outside = scratch.join("outside");
        fs::create_dir(&outside).unwrap();
        link_dir(&outside, &domain.root().join("history"));
        assert!(domain.store().is_err());
        assert_eq!(fs::read_dir(&outside).unwrap().count(), 0);
        unlink_dir(&domain.root().join("history"));
        let store = domain.store().unwrap();
        let reference = store.put("session", "id", b"private-content").unwrap();
        assert_eq!(
            store.get(&reference, "validated-reader").unwrap(),
            b"private-content"
        );
        link_dir(&outside, &domain.root().join("live"));
        fs::create_dir(outside.join("inherited")).unwrap();
        assert!(domain.live_at(&outside.join("inherited")).is_err());
        assert!(domain.open_live("turn").is_err());
        unlink_dir(&domain.root().join("live"));
        let live = domain.open_live("turn").unwrap();
        link_dir(&outside, &live.path().join("harness"));
        assert!(live.harness_dir("claude-code-api-key").is_err());
        unlink_dir(&live.path().join("harness"));
        assert!(live.harness_dir("claude-code-api-key").is_ok());
        live.close().unwrap();
        fs::remove_file(scratch.join("key")).unwrap();
        fs::create_dir(scratch.join("key")).unwrap();
        assert!(matches!(domain.store(), Err(DomainError::Key)));
    }

    #[test]
    fn native_keyring_backend_selected() {
        let builder = keyring::default::default_credential_builder();
        #[cfg(target_os = "linux")]
        assert!(builder
            .as_any()
            .is::<keyring::secret_service::SsCredentialBuilder>());
        #[cfg(target_os = "macos")]
        assert!(builder
            .as_any()
            .is::<keyring::macos::MacCredentialBuilder>());
        #[cfg(target_os = "windows")]
        assert!(builder
            .as_any()
            .is::<keyring::windows::WinCredentialBuilder>());
    }
    #[test]
    fn init_preserves_existing_key_and_removes_fresh_root() {
        let scratch = ScratchDir::new("domain-existing-key").unwrap();
        let domain = domain(&scratch);
        let key = scratch.join("key");
        fs::write(&key, b"original-key-material").unwrap();
        assert!(domain.init().is_err());
        assert_eq!(fs::read(&key).unwrap(), b"original-key-material");
        assert!(!domain.root().exists());
        fs::remove_file(&key).unwrap();
        domain.init().unwrap();
        assert_eq!(fs::read(&key).unwrap().len(), 32);
        assert!(domain.root().is_dir());
    }

    #[test]
    fn encrypted_append_audited_reads_and_wrong_key() {
        let scratch = ScratchDir::new("domain-store").unwrap();
        let domain = domain(&scratch);
        domain.init().unwrap();
        assert!(domain.init().is_err());
        let store = domain.store().unwrap();
        let reference = store.put("session", "id", b"secret-first\n").unwrap();
        store.put("session", "id", b"secret-second\n").unwrap();
        let disk = fs::read_to_string(domain.root().join("history/session/id")).unwrap();
        assert!(!disk.contains("secret"));
        let records: Vec<(Vec<u8>, Vec<u8>)> = disk
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        assert_ne!(records[0].0, records[1].0);
        assert_eq!(
            store.get(&reference, "person").unwrap(),
            b"secret-first\nsecret-second\n"
        );
        let wrong = domain.store_with(DomainKey::from_bytes([0; 32])).unwrap();
        assert!(matches!(
            wrong.get(&reference, "wrong-key"),
            Err(DomainError::Authentication)
        ));
        let key: [u8; 32] = fs::read(scratch.join("key")).unwrap().try_into().unwrap();
        let supplied = domain.store_with(DomainKey::from_bytes(key)).unwrap();
        assert!(supplied.get(&reference, "browser").is_ok());
        let audit = store.audit().unwrap();
        assert_eq!(audit.len(), 3);
        assert_eq!(audit[1].reader, "wrong-key");
        assert!(store.put("../escape", "id", b"x").is_err());
        assert!("private:session/../id".parse::<SealedRef>().is_err());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(scratch.join("key"), fs::Permissions::from_mode(0o644)).unwrap();
            assert!(domain.store().is_err());
        }
    }
    #[test]
    fn key_inside_root_and_reference_authentication() {
        let scratch = ScratchDir::new("domain-contained-key").unwrap();
        let root = scratch.join("domain");
        let declaration: DomainDeclaration = toml::from_str(&format!(
            "root = {:?}\nkey = {{ file = {:?} }}",
            root.to_string_lossy(),
            root.join("key").to_string_lossy()
        ))
        .unwrap();
        let domain = Domain::new("private".into(), declaration).unwrap();
        domain.init().unwrap();
        let store = domain.store().unwrap();
        store.put("session", "original", b"content").unwrap();
        fs::rename(
            root.join("history/session/original"),
            root.join("history/session/moved"),
        )
        .unwrap();
        assert!(matches!(
            store.get(&"private:session/moved".parse().unwrap(), "tamper-check"),
            Err(DomainError::Authentication)
        ));
    }
    #[test]
    fn live_ledger_and_inherited_area_validate_ownership() {
        let scratch = ScratchDir::new("domain-live").unwrap();
        let domain = domain(&scratch);
        domain.init().unwrap();
        let live = domain.open_live("turn").unwrap();
        live.append_history_id("first").unwrap();
        live.append_history_id("second").unwrap();
        live.append_history_id("first").unwrap();
        assert_eq!(live.history_ids().unwrap(), ["first", "second"]);
        assert_eq!(
            live.child_env()[0],
            ("ONEHARNESS_DOMAIN".into(), "private".into())
        );
        let inherited = domain.live_at(live.path()).unwrap();
        assert_eq!(
            inherited.path().canonicalize().unwrap(),
            live.path().canonicalize().unwrap()
        );
        assert!(domain.live_at(&scratch).is_err());
        assert!(live
            .harness_dir("claude-code-api-key")
            .unwrap()
            .starts_with(live.path()));
        assert!(live.harness_dir("../escape").is_err());
        assert!(domain.open_live("../escape").is_err());
        fs::write(live.tmp().join("native.jsonl"), "native-output-canary").unwrap();
        fs::write(scratch.join("outside"), "linked-content-canary").unwrap();
        symlink(&scratch.join("outside"), &live.tmp().join("linked")).unwrap();
        assert!(domain
            .seal_live(&live, &"other:history/session".parse().unwrap())
            .is_err());
        assert!(domain
            .seal_live(&live, &"private:session/id".parse().unwrap())
            .is_err());
        domain
            .seal_live(&live, &"private:history/session".parse().unwrap())
            .unwrap();
        let key: [u8; 32] = fs::read(scratch.join("key")).unwrap().try_into().unwrap();
        let decrypted = crate::io::history::read_sealed_session(
            &domain,
            &"private:history/session".parse().unwrap(),
            DomainKey::from_bytes(key),
            "library-reader",
        )
        .unwrap();
        let decrypted = String::from_utf8(decrypted).unwrap();
        assert!(decrypted.contains("native-output-canary"));
        assert!(!decrypted.contains("linked-content-canary"));
        let path = live.path().to_owned();
        drop(inherited);
        assert!(path.exists());
        live.close().unwrap();
        assert!(!path.exists());
    }
    #[test]
    fn storage_files_and_ledger_reject_links_and_malformed_entries() {
        let scratch = ScratchDir::new("domain-storage-links").unwrap();
        let domain = domain(&scratch);
        domain.init().unwrap();
        let store = domain.store().unwrap();
        let reference = store.put("history", "id", b"content").unwrap();
        let object = domain.root().join("history/history/id");
        let outside = scratch.join("outside");
        fs::write(&outside, "untouched").unwrap();
        fs::remove_file(&object).unwrap();
        symlink(&outside, &object).unwrap();
        assert!(store.put("history", "id", b"more").is_err());
        assert!(store.get(&reference, "linked-object").is_err());
        fs::remove_file(&object).unwrap();
        store.put("history", "id", b"content").unwrap();
        let audit = domain.root().join("audit.jsonl");
        fs::remove_file(&audit).unwrap();
        symlink(&outside, &audit).unwrap();
        assert!(store.get(&reference, "linked-audit").is_err());
        assert!(store.audit().is_err());
        assert_eq!(fs::read_to_string(&outside).unwrap(), "untouched");
        fs::remove_file(&audit).unwrap();
        assert_eq!(store.get(&reference, "recovered").unwrap(), b"content");
        let live = domain.open_live("ledger").unwrap();
        let ledger = live.path().join("history-ids");
        fs::write(&ledger, "../escape\n").unwrap();
        assert!(live.history_ids().is_err());
        assert!(live.append_history_id("next").is_err());
        assert_eq!(fs::read_to_string(&ledger).unwrap(), "../escape\n");
        fs::remove_file(&ledger).unwrap();
        symlink(&outside, &ledger).unwrap();
        assert!(live.history_ids().is_err());
        assert!(live.append_history_id("id").is_err());
        fs::remove_file(&ledger).unwrap();
        live.append_history_id("id").unwrap();
        assert_eq!(live.history_ids().unwrap(), ["id"]);
        // A session's record names the run last serving it, and is held to
        // the ledger's rules: no malformed id in or out, no link followed.
        let id = |id: &str| SealedId::try_from(id.to_owned()).unwrap();
        let (session, another) = (
            SealedSessionKey::of("a session"),
            SealedSessionKey::of("another"),
        );
        assert_eq!(live.session_history(&session).unwrap(), None);
        assert!(!live.path().join("session-history").exists());
        live.bind_session_history(&session, &id("id")).unwrap();
        live.bind_session_history(&another, &id("other")).unwrap();
        live.bind_session_history(&session, &id("later")).unwrap();
        assert_eq!(live.session_history(&session).unwrap(), Some(id("later")));
        assert_eq!(live.session_history(&another).unwrap(), Some(id("other")));
        assert_eq!(live.history_ids().unwrap(), ["id"]);
        let record = live.path().join("session-history").join(session.as_str());
        fs::write(&record, "../escape\n").unwrap();
        assert!(live.session_history(&session).is_err());
        assert!(live.bind_session_history(&session, &id("id")).is_err());
        fs::remove_file(&record).unwrap();
        symlink(&outside, &record).unwrap();
        assert!(live.session_history(&session).is_err());
        assert!(live.bind_session_history(&session, &id("id")).is_err());
        fs::remove_file(&record).unwrap();
        live.close().unwrap();
    }
    #[test]
    fn malformed_ciphertext_and_nonce_are_refused_and_audited() {
        let scratch = ScratchDir::new("domain-corrupt-ciphertext").unwrap();
        let domain = domain(&scratch);
        domain.init().unwrap();
        let store = domain.store().unwrap();
        let reference = store.put("history", "id", b"original").unwrap();
        let path = domain.root().join("history/history/id");
        for bytes in [b"{broken".as_slice(), b"[[0],[1,2,3]]", b""] {
            fs::write(&path, bytes).unwrap();
            assert!(matches!(
                store.get(&reference, "corruption-reader"),
                Err(DomainError::Authentication)
            ));
        }
        assert_eq!(store.audit().unwrap().len(), 3);
    }
    #[test]
    fn live_close_reports_directory_replacement_and_allows_recovery() {
        let scratch = ScratchDir::new("domain-close-failure").unwrap();
        let domain = domain(&scratch);
        domain.init().unwrap();
        let live = domain.open_live("cleanup").unwrap();
        let path = live.path().to_path_buf();
        fs::remove_dir_all(&path).unwrap();
        fs::write(&path, "occupied").unwrap();
        let error = live.close().unwrap_err();
        assert!(matches!(error, DomainError::Io));
        assert!(!error.to_string().contains(path.to_str().unwrap()));
        fs::remove_file(&path).unwrap();
        domain.open_live("cleanup").unwrap().close().unwrap();
        assert!(!path.exists());
    }
}
