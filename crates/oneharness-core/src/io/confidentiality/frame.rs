//! The one binary shape every encrypted object of a domain's store is written
//! in: a four-byte tag, the ciphertext's length, the nonce, then the
//! ciphertext and its authentication tag, all raw bytes.
use super::{DomainError, DomainKey, Result};
use chacha20poly1305::{
    aead::{rand_core::RngCore, AeadInPlace, KeyInit, OsRng},
    XChaCha20Poly1305, XNonce,
};

const TAG: usize = 4;
const LENGTH: usize = 8;
const NONCE: usize = 24;
const MAC: usize = 16;
/// What a frame takes on disk beyond its plaintext, whatever that holds.
pub(super) const OVERHEAD: usize = TAG + LENGTH + NONCE + MAC;

/// What a frame's plaintext is. The frame's tag states it and the ciphertext
/// authenticates it, so bytes a caller stored are never read as a reference
/// this crate wrote.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Kind {
    /// Bytes returned to a reader exactly as they were appended.
    Bytes,
    /// A live artifact's path and the id of its content.
    Artifact,
    /// The bytes of one archived file.
    Content,
    /// One version of a shared file.
    SharedFile,
}

impl Kind {
    const ALL: [Self; 4] = [Self::Bytes, Self::Artifact, Self::Content, Self::SharedFile];

    /// None starts as an object of the older JSON shapes does (`[` or `{`).
    fn tag(self) -> &'static [u8; TAG] {
        match self {
            Self::Bytes => b"OH1b",
            Self::Artifact => b"OH1a",
            Self::Content => b"OH1c",
            Self::SharedFile => b"OH1f",
        }
    }

    fn associated(self, name: &str) -> Vec<u8> {
        [name.as_bytes(), b"\0", self.tag()].concat()
    }
}

/// Encrypt `plaintext` as a frame bound to `kind` and `name`.
pub(super) fn seal(key: &DomainKey, kind: Kind, name: &str, plaintext: &[u8]) -> Result<Vec<u8>> {
    let mut nonce = [0; NONCE];
    OsRng
        .try_fill_bytes(&mut nonce)
        .map_err(|_| DomainError::Key)?;
    let mut frame = Vec::with_capacity(plaintext.len() + OVERHEAD);
    frame.extend_from_slice(kind.tag());
    frame.extend_from_slice(&((plaintext.len() + MAC) as u64).to_le_bytes());
    frame.extend_from_slice(&nonce);
    let body = frame.len();
    frame.extend_from_slice(plaintext);
    let mac = XChaCha20Poly1305::new((&key.0).into())
        .encrypt_in_place_detached(
            XNonce::from_slice(&nonce),
            &kind.associated(name),
            &mut frame[body..],
        )
        .map_err(|_| DomainError::Authentication)?;
    frame.extend_from_slice(&mac);
    Ok(frame)
}

/// A frame found in stored bytes, not yet authenticated.
pub(super) struct Frame<'a> {
    pub(super) kind: Kind,
    nonce: &'a [u8],
    encrypted: &'a [u8],
}

impl<'a> Frame<'a> {
    /// The frame `stored` starts with and what follows it; `None` where it
    /// starts with no whole frame.
    pub(super) fn split(stored: &'a [u8]) -> Option<(Self, &'a [u8])> {
        let (tag, rest) = stored.split_at_checked(TAG)?;
        let kind = Kind::ALL.into_iter().find(|kind| kind.tag() == tag)?;
        let (length, rest) = rest.split_at_checked(LENGTH)?;
        let length = usize::try_from(u64::from_le_bytes(length.try_into().ok()?)).ok()?;
        let (nonce, rest) = rest.split_at_checked(NONCE)?;
        let (encrypted, rest) = rest.split_at_checked(length)?;
        Some((
            Self {
                kind,
                nonce,
                encrypted,
            },
            rest,
        ))
    }

    pub(super) fn open(&self, key: &DomainKey, name: &str) -> Result<Vec<u8>> {
        decrypt(key, self.nonce, self.encrypted, &self.kind.associated(name))
    }
}

/// Decrypt one ciphertext, refusing a nonce of any other length.
pub(super) fn decrypt(
    key: &DomainKey,
    nonce: &[u8],
    encrypted: &[u8],
    associated: &[u8],
) -> Result<Vec<u8>> {
    if nonce.len() != NONCE {
        return Err(DomainError::Authentication);
    }
    let mut buffer = encrypted.to_vec();
    XChaCha20Poly1305::new((&key.0).into())
        .decrypt_in_place(XNonce::from_slice(nonce), associated, &mut buffer)
        .map_err(|_| DomainError::Authentication)?;
    Ok(buffer)
}
