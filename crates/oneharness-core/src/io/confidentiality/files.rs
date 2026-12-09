//! A domain's shared files: each one kept encrypted in the domain store,
//! decrypted into a live area when it opens, and sealed back when it closes.
use super::{directory, owned_file, private_options, DomainError, DomainStore, LiveArea, Result};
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
    pub sealed: Vec<String>,
    /// Each `<name>.conflict-<live id>` stored because the file changed in
    /// the store after this area read it.
    pub conflicted: Vec<String>,
}

/// The shared files a live area this process opened materialized, with the
/// store it seals them back into.
#[derive(Clone)]
pub(super) struct FilesBinding {
    pub(super) store: DomainStore,
    pub(super) names: Vec<String>,
}

impl std::fmt::Debug for FilesBinding {
    /// The store holds the key, which is never formatted.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FilesBinding")
            .field("names", &self.names)
            .finish_non_exhaustive()
    }
}

#[derive(serde::Serialize, serde::Deserialize, Clone, PartialEq, Eq)]
struct Materialized {
    version: Option<String>,
    digest: Option<String>,
}

#[derive(serde::Serialize, serde::Deserialize)]
struct Stored {
    version: String,
    nonce: Vec<u8>,
    data: Vec<u8>,
}

fn digest(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

impl DomainStore {
    fn files_dir(&self) -> PathBuf {
        self.domain.root.join("files")
    }

    fn aad(&self, name: &str, version: &str) -> String {
        format!("{}:files/{name}@{version}", self.domain.name)
    }

    /// The stored version of shared file `name` and its plaintext, or `None`
    /// when the store holds none.
    fn read_file(&self, name: &str) -> Result<Option<(String, Vec<u8>)>> {
        let path = self.files_dir().join(name);
        owned_file(&self.domain.root, &path)?;
        let text = match fs::read(&path) {
            Ok(text) => text,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(_) => return Err(DomainError::Io),
        };
        let stored: Stored =
            serde_json::from_slice(&text).map_err(|_| DomainError::Authentication)?;
        if stored.nonce.len() != 24 {
            return Err(DomainError::Authentication);
        }
        let plaintext = XChaCha20Poly1305::new((&self.key.0).into())
            .decrypt(
                XNonce::from_slice(&stored.nonce),
                chacha20poly1305::aead::Payload {
                    msg: &stored.data,
                    aad: self.aad(name, &stored.version).as_bytes(),
                },
            )
            .map_err(|_| DomainError::Authentication)?;
        Ok(Some((stored.version, plaintext)))
    }

    /// Store `bytes` as a new version of shared file `name`, replacing the
    /// whole file at once (a rename), so a reader sees one version or the other.
    fn write_file(&self, name: &str, bytes: &[u8]) -> Result<()> {
        let dir = self.files_dir();
        directory(&dir)?;
        let version = uuid::Uuid::now_v7().to_string();
        let mut nonce = [0; 24];
        OsRng
            .try_fill_bytes(&mut nonce)
            .map_err(|_| DomainError::Key)?;
        let data = XChaCha20Poly1305::new((&self.key.0).into())
            .encrypt(
                XNonce::from_slice(&nonce),
                chacha20poly1305::aead::Payload {
                    msg: bytes,
                    aad: self.aad(name, &version).as_bytes(),
                },
            )
            .map_err(|_| DomainError::Authentication)?;
        let encoded = serde_json::to_vec(&Stored {
            version,
            nonce: nonce.to_vec(),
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
        let target = dir.join(name);
        owned_file(&self.domain.root, &target)?;
        fs::rename(&staged, &target).map_err(|_| {
            let _ = fs::remove_file(&staged);
            DomainError::Io
        })
    }

    fn remove_file(&self, name: &str) -> Result<()> {
        let path = self.files_dir().join(name);
        owned_file(&self.domain.root, &path)?;
        match fs::remove_file(path) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(DomainError::Io),
            _ => Ok(()),
        }
    }

    /// The conflicting copies stored beside `name`.
    fn conflicts_of(&self, name: &str) -> Result<Vec<String>> {
        let prefix = format!("{name}{CONFLICT}");
        let entries = match fs::read_dir(self.files_dir()) {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(_) => return Err(DomainError::Io),
        };
        let mut found = Vec::new();
        for entry in entries {
            let entry = entry.map_err(|_| DomainError::Io)?;
            if let Some(stored) = entry.file_name().to_str() {
                if stored.starts_with(&prefix) && entry.file_type().is_ok_and(|kind| kind.is_file())
                {
                    found.push(stored.to_string());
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

impl LiveArea {
    /// Where this area's shared domain files are: `ONEHARNESS_DOMAIN_FILES`.
    #[must_use]
    pub fn files_dir(&self) -> PathBuf {
        self.path.join("files")
    }

    /// The live area's id: the name a conflicting copy it stores carries.
    fn id(&self) -> String {
        self.path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default()
    }

    /// Decrypt each declared shared file, and each conflicting copy stored
    /// beside one, into [`LiveArea::files_dir`], recording what was read.
    pub(super) fn materialize(&self, binding: &FilesBinding) -> Result<()> {
        let dir = self.files_dir();
        directory(&dir)?;
        let mut state = BTreeMap::new();
        let _lock = binding.store.lock_files()?;
        for name in &binding.names {
            let mut names = vec![name.clone()];
            names.extend(binding.store.conflicts_of(name)?);
            for name in names {
                let read = binding.store.read_file(&name)?;
                let entry = match read {
                    Some((version, plaintext)) => {
                        let path = dir.join(&name);
                        owned_file(&self.path, &path)?;
                        // llmlint: ignore[boundary_inputs_validated] The threat model in docs/confidentiality-domains.md excludes adversarial concurrent same-user symlink swaps: the user chose guard/instructions and encryption, not a hard OS boundary. Pre-open link rejection stays tested.
                        private_options()
                            .create_new(true)
                            .open(&path)
                            .and_then(|mut file| file.write_all(&plaintext))
                            .map_err(|_| DomainError::Io)?;
                        Materialized {
                            version: Some(version),
                            digest: Some(digest(&plaintext)),
                        }
                    }
                    None => Materialized {
                        version: None,
                        digest: None,
                    },
                };
                state.insert(name, entry);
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
        let state: BTreeMap<String, Materialized> = match fs::read(&path) {
            Ok(text) => serde_json::from_slice(&text).map_err(|_| DomainError::Invalid)?,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => BTreeMap::new(),
            Err(_) => return Err(DomainError::Io),
        };
        let mut outcome = CloseOutcome::default();
        let _lock = binding.store.lock_files()?;
        for (name, read) in state {
            let current = current_file(&self.files_dir().join(&name))?;
            if current.as_deref().map(digest) == read.digest {
                continue;
            }
            let stored = binding.store.read_file(&name)?.map(|(version, _)| version);
            if stored == read.version {
                match &current {
                    Some(bytes) => binding.store.write_file(&name, bytes)?,
                    None => binding.store.remove_file(&name)?,
                }
                outcome.sealed.push(name);
            } else if let Some(bytes) = current {
                let copy = if name.contains(CONFLICT) {
                    name
                } else {
                    format!("{name}{CONFLICT}{}", self.id())
                };
                binding.store.write_file(&copy, &bytes)?;
                outcome.conflicted.push(copy);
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
