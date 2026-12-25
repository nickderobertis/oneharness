//! The files a sealed run archives: each one's content stored once per domain,
//! and a record naming its path and that content.
use super::{directory, frame, owned_file, DomainError, DomainKey, DomainStore, Result, SealedRef};
use hmac::{Hmac, Mac};
use serde::{Deserialize, Serialize};
use sha2::Sha256;
use std::fs;

/// The id one file's content is stored under: an HMAC of it under the domain's
/// key, so equal contents share one object while its name tells a reader
/// without the key nothing about which file it is.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
struct ContentId(String);

impl ContentId {
    fn of(key: &DomainKey, content: &[u8]) -> Result<Self> {
        let mut mac = Hmac::<Sha256>::new_from_slice(&key.0).map_err(|_| DomainError::Key)?;
        mac.update(b"oneharness live-artifact content\0");
        mac.update(content);
        let id = mac.finalize().into_bytes();
        Ok(Self(id.iter().map(|byte| format!("{byte:02x}")).collect()))
    }
}
impl TryFrom<String> for ContentId {
    type Error = DomainError;
    fn try_from(value: String) -> Result<Self> {
        let hex = |byte: u8| matches!(byte, b'0'..=b'9' | b'a'..=b'f');
        (value.len() == 64 && value.bytes().all(hex))
            .then_some(Self(value))
            .ok_or(DomainError::Invalid)
    }
}
impl From<ContentId> for String {
    fn from(id: ContentId) -> Self {
        id.0
    }
}

/// The `type` an archived file's record states, stored or shown.
#[derive(Serialize, Deserialize)]
enum RecordType {
    #[serde(rename = "live-artifact")]
    LiveArtifact,
}

/// An archived file as its record stores it.
#[derive(Serialize, Deserialize)]
struct Stored {
    #[serde(rename = "type")]
    kind: RecordType,
    path: String,
    content: ContentId,
}

/// An archived file as every reader is given it, whichever shape stored it.
#[derive(Serialize)]
struct Shown<'a> {
    bytes: &'a [u8],
    path: &'a str,
    text: Option<&'a str>,
    #[serde(rename = "type")]
    kind: RecordType,
}

impl DomainStore {
    /// Append the record of a file at `path` holding `content` to `reference`.
    pub(super) fn put_artifact(
        &self,
        reference: &SealedRef,
        path: String,
        content: &[u8],
    ) -> Result<()> {
        // The content first: a record never names an object not yet stored.
        let content = self.put_content(content)?;
        let record = serde_json::to_vec(&Stored {
            kind: RecordType::LiveArtifact,
            path,
            content,
        })
        .map_err(|_| DomainError::Io)?;
        self.append(reference, frame::Kind::Artifact, &record)
    }

    /// The JSON line a reader is given for the artifact record `stored`.
    pub(super) fn show_artifact(&self, stored: &[u8]) -> Result<Vec<u8>> {
        let record: Stored =
            serde_json::from_slice(stored).map_err(|_| DomainError::Authentication)?;
        let bytes = self.content(&record.content)?;
        let mut line = serde_json::to_vec(&Shown {
            bytes: &bytes,
            path: &record.path,
            text: std::str::from_utf8(&bytes).ok(),
            kind: RecordType::LiveArtifact,
        })
        .map_err(|_| DomainError::Io)?;
        line.push(b'\n');
        Ok(line)
    }

    fn content_name(&self, id: &ContentId) -> String {
        format!("{}:content/{}", self.domain.name, id.0)
    }

    fn put_content(&self, content: &[u8]) -> Result<ContentId> {
        let id = ContentId::of(&self.key, content)?;
        let dir = self.domain.root.join("content");
        directory(&dir)?;
        let path = dir.join(&id.0);
        owned_file(&self.domain.root, &path)?;
        // An object cut short (a host that lost power) is stored again.
        let length = (content.len() + frame::OVERHEAD) as u64;
        let whole = || fs::metadata(&path).is_ok_and(|stored| stored.len() == length);
        if whole() {
            return Ok(id);
        }
        let sealed = frame::seal(
            &self.key,
            frame::Kind::Content,
            &self.content_name(&id),
            content,
        )?;
        // Windows may refuse to rename onto a name a concurrent run is renaming
        // onto; that run stored these same bytes.
        self.replace(&path, &sealed)
            .or_else(|error| if whole() { Ok(()) } else { Err(error) })?;
        Ok(id)
    }

    fn content(&self, id: &ContentId) -> Result<Vec<u8>> {
        let path = self.domain.root.join("content").join(&id.0);
        owned_file(&self.domain.root, &path)?;
        // llmlint: ignore[boundary_inputs_validated] The threat model in docs/confidentiality-domains.md excludes adversarial concurrent same-user symlink swaps: the user chose guard/instructions and encryption, not a hard OS boundary. Pre-open link rejection stays tested.
        let stored = fs::read(path).map_err(|_| DomainError::Io)?;
        match frame::Frame::split(&stored) {
            Some((found, [])) if found.kind == frame::Kind::Content => {
                found.open(&self.key, &self.content_name(id))
            }
            _ => Err(DomainError::Authentication),
        }
    }
}
