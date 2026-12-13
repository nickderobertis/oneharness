//! A domain's shared files: each one kept encrypted in the domain store,
//! decrypted into a live area when it opens, and sealed back when it closes.
use super::{
    directory, owned_file, private_options, DomainError, DomainStore, LiveArea, LiveId, Result,
};
use chacha20poly1305::{
    aead::{rand_core::RngCore, Aead, KeyInit, OsRng},
    XChaCha20Poly1305, XNonce,
};
use fs2::FileExt;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use uuid::Uuid;

/// The suffix a conflicting copy of a shared file is stored under, before
/// the live area id that wrote it.
const CONFLICT: &str = ".conflict-";
/// The area's record of what it materialized: each file's stored version
/// and the digest of the plaintext it wrote, so its close knows what changed.
const STATE: &str = "files-state.json";

/// What closing a live area did to its domain's shared files: the names it
/// sealed back, and the conflicting copies it stored beside a file another
/// area changed first. Names only; never content.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize)]
#[non_exhaustive]
pub struct CloseOutcome {
    /// Each shared file this area changed and stored as the new version.
    pub sealed: Vec<SharedFileName>,
    /// Each `<name>.conflict-<live id>` stored because the file changed in
    /// the store after this area read it.
    pub conflicted: Vec<SharedFileName>,
}

/// The name of a file a domain's store keeps: a declared shared file, or a
/// `<name>.conflict-<live id>` copy of one. Only this crate builds one, from
/// a validated declared name and live area id, so it is always one plain path
/// component; it displays and serializes as that text.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct SharedFileName(StoredName);

impl std::fmt::Display for SharedFileName {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0.component())
    }
}

impl serde::Serialize for SharedFileName {
    fn serialize<S: serde::Serializer>(
        &self,
        serializer: S,
    ) -> std::result::Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.0.component())
    }
}

/// A shared file name the domain declares: validated once, so every path
/// joined from one is a single plain component of the store or the area.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct DeclaredFile(String);

impl DeclaredFile {
    /// `name` when it is one a domain may declare, else `None`.
    pub(super) fn new(name: &str) -> Option<Self> {
        crate::domain::config::valid_domain_file_name(name).then(|| Self(name.to_string()))
    }
}

/// A file the store keeps for a declared name: the file itself, or a
/// conflicting copy of it that live area `live` stored.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum StoredName {
    Declared(DeclaredFile),
    Conflict { of: DeclaredFile, live: LiveId },
}

impl StoredName {
    /// The one path component this name is stored and materialized under.
    fn component(&self) -> String {
        match self {
            Self::Declared(DeclaredFile(name)) => name.clone(),
            Self::Conflict {
                of: DeclaredFile(name),
                live,
            } => format!("{name}{CONFLICT}{}", live.as_str()),
        }
    }

    /// The conflicting copy area `live` stores of this name's file: of the
    /// declared file it stands for, never a copy of a copy.
    fn conflict(&self, live: LiveId) -> Self {
        match self {
            Self::Declared(of) | Self::Conflict { of, .. } => Self::Conflict {
                of: of.clone(),
                live,
            },
        }
    }
}

/// The shared files a live area this process opened materialized, with the
/// store it seals them back into.
#[derive(Clone)]
pub(super) struct FilesBinding {
    pub(super) store: DomainStore,
    pub(super) names: Vec<DeclaredFile>,
}

impl FilesBinding {
    /// `text` read back as a name this binding materializes: a declared
    /// file, or a conflicting copy of one carrying a live area id. Anything
    /// else — another name, a path, a traversal — is `None`.
    fn parse(&self, text: &str) -> Option<StoredName> {
        self.names.iter().find_map(|declared| {
            if text == declared.0 {
                return Some(StoredName::Declared(declared.clone()));
            }
            let live = text.strip_prefix(&declared.0)?.strip_prefix(CONFLICT)?;
            Some(StoredName::Conflict {
                of: declared.clone(),
                live: LiveId::new(live)?,
            })
        })
    }
}

impl std::fmt::Debug for FilesBinding {
    /// The store holds the key, which is never formatted.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FilesBinding")
            .field("names", &self.names)
            .finish_non_exhaustive()
    }
}

/// What a live area read of one stored file: nothing, or one version whose
/// plaintext had this SHA-256 digest — never one without the other.
#[derive(serde::Serialize, serde::Deserialize, Clone, PartialEq, Eq)]
#[serde(tag = "state", rename_all = "snake_case")]
enum Materialized {
    Absent,
    Present { version: Uuid, digest: [u8; 32] },
}

/// One stored version of a shared file: its id (bound into the
/// ciphertext's associated data), its XChaCha20 nonce, and the ciphertext.
#[derive(serde::Serialize, serde::Deserialize)]
struct Stored {
    version: Uuid,
    nonce: [u8; 24],
    data: Vec<u8>,
}

fn digest(bytes: &[u8]) -> [u8; 32] {
    Sha256::digest(bytes).into()
}

impl DomainStore {
    fn files_dir(&self) -> PathBuf {
        self.domain.root.join("files")
    }

    fn aad(&self, name: &str, version: &Uuid) -> String {
        format!("{}:files/{name}@{version}", self.domain.name)
    }

    /// The stored version of shared file `name` and its plaintext, or `None`
    /// when the store holds none.
    fn read_file(&self, name: &StoredName) -> Result<Option<(Uuid, Vec<u8>)>> {
        let name = name.component();
        let path = self.files_dir().join(&name);
        owned_file(&self.domain.root, &path)?;
        let text = match fs::read(&path) {
            Ok(text) => text,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(_) => return Err(DomainError::Io),
        };
        let stored: Stored =
            serde_json::from_slice(&text).map_err(|_| DomainError::Authentication)?;
        let plaintext = XChaCha20Poly1305::new((&self.key.0).into())
            .decrypt(
                XNonce::from_slice(&stored.nonce),
                chacha20poly1305::aead::Payload {
                    msg: &stored.data,
                    aad: self.aad(&name, &stored.version).as_bytes(),
                },
            )
            .map_err(|_| DomainError::Authentication)?;
        Ok(Some((stored.version, plaintext)))
    }

    /// Store `bytes` as a new version of shared file `name`, replacing the
    /// whole file at once (a rename), so a reader sees one version or the other.
    fn write_file(&self, name: &StoredName, bytes: &[u8]) -> Result<()> {
        let name = name.component();
        let dir = self.files_dir();
        directory(&dir)?;
        let version = Uuid::now_v7();
        let mut nonce = [0; 24];
        OsRng
            .try_fill_bytes(&mut nonce)
            .map_err(|_| DomainError::Key)?;
        let data = XChaCha20Poly1305::new((&self.key.0).into())
            .encrypt(
                XNonce::from_slice(&nonce),
                chacha20poly1305::aead::Payload {
                    msg: bytes,
                    aad: self.aad(&name, &version).as_bytes(),
                },
            )
            .map_err(|_| DomainError::Authentication)?;
        let encoded = serde_json::to_vec(&Stored {
            version,
            nonce,
            data,
        })
        .map_err(|_| DomainError::Io)?;
        let staged = dir.join(format!(".{}.{}", uuid::Uuid::now_v7(), "partial"));
        // llmlint: ignore[boundary_inputs_validated] The threat model in docs/confidentiality-domains.md excludes adversarial concurrent same-user symlink swaps: the user chose guard/instructions and encryption, not a hard OS boundary. The staged name is fresh and created exclusively.
        private_options()
            .create_new(true)
            .open(&staged)
            .and_then(|mut file| file.write_all(&encoded))
            .map_err(|_| DomainError::Io)?;
        let target = dir.join(&name);
        owned_file(&self.domain.root, &target)?;
        fs::rename(&staged, &target).map_err(|_| {
            let _ = fs::remove_file(&staged);
            DomainError::Io
        })
    }

    fn remove_file(&self, name: &StoredName) -> Result<()> {
        let path = self.files_dir().join(name.component());
        owned_file(&self.domain.root, &path)?;
        match fs::remove_file(path) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(DomainError::Io),
            _ => Ok(()),
        }
    }

    /// The conflicting copies stored beside `name`.
    fn conflicts_of(&self, name: &DeclaredFile) -> Result<Vec<StoredName>> {
        let entries = match fs::read_dir(self.files_dir()) {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(_) => return Err(DomainError::Io),
        };
        let mut found = Vec::new();
        for entry in entries {
            let entry = entry.map_err(|_| DomainError::Io)?;
            let live = entry.file_name().to_str().and_then(|stored| {
                LiveId::new(stored.strip_prefix(&name.0)?.strip_prefix(CONFLICT)?)
            });
            if let Some(live) = live {
                if entry.file_type().is_ok_and(|kind| kind.is_file()) {
                    found.push(StoredName::Conflict {
                        of: name.clone(),
                        live,
                    });
                }
            }
        }
        found.sort();
        Ok(found)
    }

    /// Hold the store's files lock for one compare-and-replace.
    fn lock_files(&self) -> Result<fs::File> {
        let dir = self.files_dir();
        directory(&dir)?;
        let path = dir.join(".lock");
        owned_file(&self.domain.root, &path)?;
        // llmlint: ignore[boundary_inputs_validated] The threat model in docs/confidentiality-domains.md excludes adversarial concurrent same-user symlink swaps: the user chose guard/instructions and encryption, not a hard OS boundary. Pre-open link rejection stays tested.
        let lock = private_options()
            .create(true)
            .truncate(false)
            .open(path)
            .map_err(|_| DomainError::Io)?;
        lock.lock_exclusive().map_err(|_| DomainError::Io)?;
        Ok(lock)
    }
}

/// Where `oneharness domain put` reads the bytes it stores.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PutSource {
    /// Standard input, read to its end.
    Stdin,
    /// The file at this path.
    Path(PathBuf),
}

/// Why a put stored nothing. Each reason names the caller's own argument or
/// the domain's configuration, never a path under its root or anything it holds.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum PutError {
    #[error("the file is not one this domain declares in `files`")]
    Undeclared,
    #[error("the `--from` source cannot be read")]
    Source,
    #[error("the domain is not initialized; run `oneharness domain init` first")]
    Uninitialized,
    #[error("the domain's key cannot be read")]
    Key,
    #[error("confidentiality domain operation failed")]
    Store,
}

impl super::Domain {
    /// Store `source`'s bytes as shared file `name` when the store holds no
    /// version of it yet, and do nothing when it does: the answer is the same
    /// either way, so a caller outside the domain learns nothing about what it
    /// holds. Only whether the stored file exists is checked, under the files
    /// lock; nothing stored is opened, decrypted or read, and no live area
    /// opens.
    pub fn put_file(&self, name: &str, source: &PutSource) -> std::result::Result<(), PutError> {
        let declared = self
            .declaration()
            .files
            .iter()
            .any(|file| file == name)
            .then(|| DeclaredFile::new(name))
            .flatten()
            .ok_or(PutError::Undeclared)?;
        match fs::symlink_metadata(self.root()) {
            Ok(metadata) if metadata.is_dir() && !metadata.file_type().is_symlink() => {}
            Ok(_) => return Err(PutError::Store),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Err(PutError::Uninitialized)
            }
            // llmlint: ignore[changed_behavior_has_e2e] An error other than absence on the root's own metadata needs an unreadable ancestor, which also hides the configuration and key the test must reach; it is the same opaque `Store` refusal domain_files.rs drives through a root that is no directory.
            Err(_) => return Err(PutError::Store),
        }
        let mut bytes = Vec::new();
        match source {
            PutSource::Stdin => std::io::Read::read_to_end(&mut std::io::stdin(), &mut bytes),
            // llmlint: ignore[boundary_inputs_validated] The caller's own source file, outside the domain: its bytes are stored verbatim and never interpreted, and the guard denies a `--from` naming the domain's root or key.
            PutSource::Path(path) => fs::File::open(path)
                .and_then(|mut file| std::io::Read::read_to_end(&mut file, &mut bytes)),
        }
        .map_err(|_| PutError::Source)?;
        let store = self.store().map_err(|error| match error {
            DomainError::Key => PutError::Key,
            _ => PutError::Store,
        })?;
        let name = StoredName::Declared(declared);
        let _lock = store.lock_files().map_err(|_| PutError::Store)?;
        let path = store.files_dir().join(name.component());
        owned_file(&self.root, &path).map_err(|_| PutError::Store)?;
        // llmlint: ignore-block[changed_behavior_has_e2e] A metadata error other than absence, and a failed encrypted write, come only from a filesystem fault: the lock step re-applies 0700 to the files directory, so a same-owner test cannot make it unwritable without fault injection. Both map to the opaque `Store` refusal domain_files.rs drives through a link, a directory and a file in the store's place; the write itself is the existing `write_file` a live area's close is tested through.
        match fs::symlink_metadata(&path) {
            Ok(_) => Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                store.write_file(&name, &bytes).map_err(|_| PutError::Store)
            }
            Err(_) => Err(PutError::Store),
        }
        // llmlint: ignore-end[changed_behavior_has_e2e]
    }
}

impl LiveArea {
    /// Where this area's shared domain files are: `ONEHARNESS_DOMAIN_FILES`.
    #[must_use]
    pub fn files_dir(&self) -> PathBuf {
        self.path.join("files")
    }

    /// The live area's id: the name a conflicting copy it stores carries.
    fn id(&self) -> Result<LiveId> {
        self.path
            .file_name()
            .and_then(|name| name.to_str())
            .and_then(LiveId::new)
            .ok_or(DomainError::Invalid)
    }

    /// Decrypt each declared shared file, and each conflicting copy stored
    /// beside one, into [`LiveArea::files_dir`], recording what was read.
    pub(super) fn materialize(&self, binding: &FilesBinding) -> Result<()> {
        let dir = self.files_dir();
        directory(&dir)?;
        let mut state = BTreeMap::new();
        let _lock = binding.store.lock_files()?;
        for name in &binding.names {
            let mut names = vec![StoredName::Declared(name.clone())];
            names.extend(binding.store.conflicts_of(name)?);
            for name in names {
                let read = binding.store.read_file(&name)?;
                let entry = match read {
                    Some((version, plaintext)) => {
                        let path = dir.join(name.component());
                        owned_file(&self.path, &path)?;
                        // llmlint: ignore[boundary_inputs_validated] The threat model in docs/confidentiality-domains.md excludes adversarial concurrent same-user symlink swaps: the user chose guard/instructions and encryption, not a hard OS boundary. Pre-open link rejection stays tested.
                        private_options()
                            .create_new(true)
                            .open(&path)
                            .and_then(|mut file| file.write_all(&plaintext))
                            .map_err(|_| DomainError::Io)?;
                        Materialized::Present {
                            version,
                            digest: digest(&plaintext),
                        }
                    }
                    None => Materialized::Absent,
                };
                state.insert(name.component(), entry);
            }
        }
        let path = self.path.join(STATE);
        owned_file(&self.path, &path)?;
        // llmlint: ignore[boundary_inputs_validated] The threat model in docs/confidentiality-domains.md excludes adversarial concurrent same-user symlink swaps: the user chose guard/instructions and encryption, not a hard OS boundary. Pre-open link rejection stays tested.
        private_options()
            .create_new(true)
            .open(path)
            .and_then(|mut file| file.write_all(&serde_json::to_vec(&state).unwrap_or_default()))
            .map_err(|_| DomainError::Io)
    }

    /// Seal back each shared file whose content changed since this area
    /// materialized it: over the stored version when that is still the one
    /// this area read, else as `<name>.conflict-<live id>`.
    pub(super) fn seal_files(&self, binding: &FilesBinding) -> Result<CloseOutcome> {
        let path = self.path.join(STATE);
        owned_file(&self.path, &path)?;
        let raw: BTreeMap<String, Materialized> = match fs::read(&path) {
            Ok(text) => serde_json::from_slice(&text).map_err(|_| DomainError::Invalid)?,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => BTreeMap::new(),
            Err(_) => return Err(DomainError::Io),
        };
        // The record sits in the area a child can write, so each name is
        // read back only as one this binding materializes: no other name, and
        // never a path, reaches the store or the area.
        let state = raw
            .into_iter()
            .map(|(name, read)| Some((binding.parse(&name)?, read)))
            .collect::<Option<Vec<_>>>()
            .ok_or(DomainError::Invalid)?;
        // The directory a child can replace is read only as itself: a link
        // in its place would have every file read through it.
        let files_dir = self.files_dir();
        match fs::symlink_metadata(&files_dir) {
            Ok(metadata) if metadata.is_dir() => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            _ => return Err(DomainError::Invalid),
        }
        let mut outcome = CloseOutcome::default();
        let _lock = binding.store.lock_files()?;
        for (name, read) in state {
            let current = current_file(&files_dir.join(name.component()))?;
            let (read_version, read_digest) = match &read {
                Materialized::Absent => (None, None),
                Materialized::Present { version, digest } => (Some(version), Some(digest)),
            };
            if current.as_deref().map(digest).as_ref() == read_digest {
                continue;
            }
            let stored = binding.store.read_file(&name)?.map(|(version, _)| version);
            if stored.as_ref() == read_version {
                match &current {
                    Some(bytes) => binding.store.write_file(&name, bytes)?,
                    None => binding.store.remove_file(&name)?,
                }
                outcome.sealed.push(SharedFileName(name));
            } else if let Some(bytes) = current {
                // A copy of its own, even over a conflicting copy another
                // area changed first, so neither area's edit is lost.
                let copy = name.conflict(self.id()?);
                binding.store.write_file(&copy, &bytes)?;
                outcome.conflicted.push(SharedFileName(copy));
            }
        }
        Ok(outcome)
    }
}

/// A materialized file's content now, or `None` once it is gone. A link or
/// directory in its place is refused rather than followed or read.
fn current_file(path: &Path) -> Result<Option<Vec<u8>>> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.is_file() => fs::read(path).map(Some).map_err(|_| DomainError::Io),
        Ok(_) => Err(DomainError::Invalid),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(_) => Err(DomainError::Io),
    }
}
