//! Domain-owned plaintext lifetimes and authenticated, audited encrypted storage.
use crate::domain::config::{DomainDeclaration, DomainKeyDeclaration, VariantConfig};
use chacha20poly1305::{
    aead::{rand_core::RngCore, Aead, KeyInit, OsRng},
    XChaCha20Poly1305, XNonce,
};
use fs2::FileExt;
use serde::{Deserialize, Serialize};
use std::fs::{self, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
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
    !value.is_empty()
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}
fn directory(path: &Path) -> Result<()> {
    fs::create_dir_all(path).map_err(|_| DomainError::Io)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o700))
            .map_err(|_| DomainError::Io)?;
    }
    Ok(())
}
fn private_options() -> OpenOptions {
    let mut options = OpenOptions::new();
    options.write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options
}

#[derive(Clone, Debug)]
pub struct Domain {
    name: String,
    root: PathBuf,
    declaration: DomainDeclaration,
    variants: std::collections::BTreeMap<String, VariantConfig>,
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
        Ok(Some(
            Self::new(name.clone(), declaration)?.with_variants(
                config
                    .harness
                    .iter()
                    .flat_map(|(harness, settings)| {
                        settings.variant.iter().map(move |(name, variant)| {
                            (format!("{harness}:{name}"), variant.clone())
                        })
                    })
                    .collect(),
            ),
        ))
    }
    pub fn new(name: String, declaration: DomainDeclaration) -> Result<Self> {
        if !safe(&name) {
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
        Ok(Self {
            name,
            root,
            declaration,
            variants: Default::default(),
        })
    }
    pub fn with_variants(
        mut self,
        variants: std::collections::BTreeMap<String, VariantConfig>,
    ) -> Self {
        self.variants = variants;
        self
    }
    pub fn variant(&self, name: &str) -> Option<&VariantConfig> {
        self.variants.get(name)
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
    pub fn open_live(&self, id: &str) -> Result<LiveArea> {
        if !safe(id) {
            return Err(DomainError::Invalid);
        }
        directory(&self.root.join("live"))?;
        let path = self.root.join("live").join(id);
        fs::create_dir(&path).map_err(|_| DomainError::Io)?;
        directory(&path)?;
        let area = LiveArea {
            name: self.name.clone(),
            path,
        };
        directory(&area.tmp())?;
        directory(&area.work_dir())?;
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
        let base = fs::canonicalize(self.root.join("live")).map_err(|_| DomainError::Invalid)?;
        let resolved = fs::canonicalize(path).map_err(|_| DomainError::Invalid)?;
        if resolved.parent() != Some(base.as_path()) || !resolved.is_dir() {
            return Err(DomainError::Invalid);
        }
        Ok(LiveArea {
            name: self.name.clone(),
            path: resolved,
        })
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
        fs::create_dir(&self.root).map_err(|_| DomainError::Io)?;
        directory(&self.root)?;
        let result = (|| {
            let mut bytes = [0; 32];
            OsRng
                .try_fill_bytes(&mut bytes)
                .map_err(|_| DomainError::Key)?;
            match &self.declaration.key {
                DomainKeyDeclaration::Keyring { keyring } => {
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
    pub fn seal_live(&self, live: &LiveArea, history_id: &str) -> Result<()> {
        self.live_at(live.path())?;
        fn visit(store: &DomainStore, base: &Path, path: &Path, id: &str) -> Result<()> {
            for entry in fs::read_dir(path).map_err(|_| DomainError::Io)? {
                let entry = entry.map_err(|_| DomainError::Io)?;
                let kind = entry.file_type().map_err(|_| DomainError::Io)?;
                if kind.is_symlink() {
                    continue;
                }
                if kind.is_dir() {
                    visit(store, base, &entry.path(), id)?;
                } else if kind.is_file() {
                    let bytes = fs::read(entry.path()).map_err(|_| DomainError::Io)?;
                    let record = serde_json::json!({"type":"live-artifact", "path": entry.path().strip_prefix(base).map_err(|_| DomainError::Invalid)?.to_string_lossy(), "text":String::from_utf8(bytes.clone()).ok(), "bytes":bytes});
                    let mut line = serde_json::to_vec(&record).map_err(|_| DomainError::Io)?;
                    line.push(b'\n');
                    store.put("history", id, &line)?;
                }
            }
            Ok(())
        }
        visit(&self.store()?, live.path(), live.path(), history_id)
    }
    pub fn store(&self) -> Result<DomainStore> {
        let bytes = match &self.declaration.key {
            DomainKeyDeclaration::Keyring { keyring } => {
                keyring::Entry::new(&keyring.service, &keyring.account)
                    .map_err(|_| DomainError::Key)?
                    .get_secret()
                    .map_err(|_| DomainError::Key)?
            }
            _ => {
                let path = self.key_path()?;
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    if fs::metadata(&path)
                        .map_err(|_| DomainError::Key)?
                        .permissions()
                        .mode()
                        & 0o777
                        != 0o600
                    {
                        return Err(DomainError::Key);
                    }
                }
                fs::read(path).map_err(|_| DomainError::Key)?
            }
        };
        let key: [u8; 32] = bytes.try_into().map_err(|_| DomainError::Key)?;
        self.store_with(DomainKey::from_bytes(key))
    }
    pub fn store_with(&self, key: DomainKey) -> Result<DomainStore> {
        directory(&self.root.join("history"))?;
        Ok(DomainStore {
            domain: self.clone(),
            key,
        })
    }
}

#[derive(Clone, Debug)]
pub struct LiveArea {
    name: String,
    path: PathBuf,
}
impl LiveArea {
    pub fn path(&self) -> &Path {
        &self.path
    }
    pub fn tmp(&self) -> PathBuf {
        self.path.join("tmp")
    }
    pub fn work_dir(&self) -> PathBuf {
        self.path.join("work")
    }
    pub fn harness_dir(&self, harness_id: &str) -> Result<PathBuf> {
        if !safe(harness_id) {
            return Err(DomainError::Invalid);
        }
        let path = self.path.join("harness").join(harness_id);
        directory(&path)?;
        Ok(path)
    }
    pub fn child_env(&self) -> Vec<(String, String)> {
        vec![
            ("ONEHARNESS_DOMAIN".into(), self.name.clone()),
            (LIVE_ENV.into(), self.path.to_string_lossy().into_owned()),
        ]
    }
    pub fn close(self) -> Result<()> {
        fs::remove_dir_all(self.path).map_err(|_| DomainError::Io)
    }
    pub fn append_history_id(&self, id: &str) -> Result<()> {
        if !safe(id) {
            return Err(DomainError::Invalid);
        }
        let mut file = private_options()
            .read(true)
            .create(true)
            .append(true)
            .open(self.path.join("history-ids"))
            .map_err(|_| DomainError::Io)?;
        file.lock_exclusive().map_err(|_| DomainError::Io)?;
        let existing =
            fs::read_to_string(self.path.join("history-ids")).map_err(|_| DomainError::Io)?;
        if !existing.lines().any(|line| line == id) {
            writeln!(file, "{id}").map_err(|_| DomainError::Io)?;
        }
        Ok(())
    }
    pub fn history_ids(&self) -> Result<Vec<String>> {
        match fs::read_to_string(self.path.join("history-ids")) {
            Ok(text) => Ok(text.lines().map(str::to_owned).collect()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(vec![]),
            Err(_) => Err(DomainError::Io),
        }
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
#[serde(transparent)]
pub struct SealedRef(String);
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
        if !safe(domain) || !safe(kind) || !safe(id) {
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
    pub fn put(&self, kind: &str, name: &str, bytes: &[u8]) -> Result<SealedRef> {
        if !safe(kind) || !safe(name) {
            return Err(DomainError::Invalid);
        }
        let reference = SealedRef(format!("{}:{kind}/{name}", self.domain.name));
        let path = self.path(&reference)?;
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
        if domain != self.domain.name {
            return Err(DomainError::Invalid);
        }
        Ok(self.domain.root.join("history").join(rest))
    }
    pub fn get(&self, reference: &SealedRef, reader: &str) -> Result<Vec<u8>> {
        let path = self.path(reference)?;
        let at = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|_| DomainError::Io)?
            .as_millis();
        let audit =
            serde_json::json!({"at":at,"reader":reader,"pid":std::process::id(),"ref":reference});
        let mut file = private_options()
            .create(true)
            .append(true)
            .open(self.domain.root.join("audit.jsonl"))
            .map_err(|_| DomainError::Io)?;
        file.lock_exclusive().map_err(|_| DomainError::Io)?;
        writeln!(file, "{audit}").map_err(|_| DomainError::Io)?;
        let mut session = fs::File::open(path).map_err(|_| DomainError::Io)?;
        FileExt::lock_shared(&session).map_err(|_| DomainError::Io)?;
        let mut records = String::new();
        session
            .read_to_string(&mut records)
            .map_err(|_| DomainError::Io)?;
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
    pub fn audit(&self) -> Result<Vec<serde_json::Value>> {
        match fs::read_to_string(self.domain.root.join("audit.jsonl")) {
            Ok(text) => text
                .lines()
                .map(|line| serde_json::from_str(line).map_err(|_| DomainError::Io))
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
        assert_eq!(audit[1]["reader"], "wrong-key");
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
        assert_eq!(inherited.path(), live.path());
        assert!(domain.live_at(&scratch).is_err());
        assert!(live
            .harness_dir("claude-code-api-key")
            .unwrap()
            .starts_with(live.path()));
        assert!(live.harness_dir("../escape").is_err());
        assert!(domain.open_live("../escape").is_err());
        fs::write(live.tmp().join("native.jsonl"), "native-output-canary").unwrap();
        domain.seal_live(&live, "session").unwrap();
        let key: [u8; 32] = fs::read(scratch.join("key")).unwrap().try_into().unwrap();
        let decrypted = crate::io::history::read_sealed_session(
            &domain,
            "session",
            DomainKey::from_bytes(key),
            "library-reader",
        )
        .unwrap();
        assert!(String::from_utf8(decrypted)
            .unwrap()
            .contains("native-output-canary"));
        let path = live.path().to_owned();
        drop(inherited);
        assert!(path.exists());
        live.close().unwrap();
        assert!(!path.exists());
    }
}
