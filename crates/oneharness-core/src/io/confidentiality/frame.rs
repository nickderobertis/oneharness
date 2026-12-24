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

#[cfg(test)]
mod tests {
    use super::super::{Domain, SealedRef};
    use super::*;
    use crate::io::scratch::ScratchDir;
    use chacha20poly1305::aead::{Aead, Payload};
    use std::path::Path;

    /// The cells of each row of the table headed `head` in `section`.
    fn rows<'a>(section: &'a str, head: &str) -> Vec<Vec<&'a str>> {
        let (_, table) = section.split_once(head).expect(head);
        let lines = table.lines().skip(2);
        lines
            .take_while(|line| line.starts_with('|'))
            .map(|line| line.trim_matches('|').split('|').map(str::trim).collect())
            .collect()
    }

    fn last_number(cell: &str) -> usize {
        cell.rsplit(' ').next().unwrap().parse().expect(cell)
    }

    fn quoted(cell: &str) -> &str {
        cell.split('`').nth(1).expect(cell)
    }

    /// Reads what the store writes by the documented layout alone, so neither
    /// the document nor this module changes without the other.
    #[test]
    fn the_documented_layout_opens_an_object_of_every_kind() {
        let doc =
            include_str!("../../../../../docs/confidentiality-domains.md").replace("\r\n", "\n");
        let (_, section) = doc.split_once("**On disk.**").unwrap();
        let (section, _) = section.split_once("When a sealed run ends").unwrap();
        let prose = section.split_whitespace().collect::<Vec<_>>().join(" ");

        let fields = rows(section, "| Bytes | Holds |");
        let widths: Vec<usize> = fields.iter().map(|row| last_number(row[0])).collect();
        assert_eq!(widths, [TAG, LENGTH, NONCE, MAC]);
        assert!(prose.contains(&format!("its plaintext's length plus {OVERHEAD}:")));
        assert!(fields[1][1].ends_with("little-endian"));
        assert!(prose.contains(
            "The associated data is the object's name, a zero byte and the frame's tag."
        ));

        let kinds = rows(section, "| Tag | At | Named | Holds |");
        let tags: Vec<&[u8]> = kinds.iter().map(|row| quoted(row[0]).as_bytes()).collect();
        assert_eq!(tags, Kind::ALL.map(|kind| &kind.tag()[..]));

        let scratch = ScratchDir::new("frame-layout").unwrap();
        let declaration = serde_json::from_value(serde_json::json!({
            "root": scratch.join("sealed"),
            "key": {"file": scratch.join("key")},
            "files": ["terms.yaml"],
        }))
        .unwrap();
        let domain = Domain::new("private".into(), declaration).unwrap();
        domain.init().unwrap();
        let live = domain.open_live("layout").unwrap();
        std::fs::write(live.files_dir().join("terms.yaml"), "shared").unwrap();
        live.close().unwrap();
        let live = domain.open_live("layout").unwrap();
        std::fs::remove_file(live.path().join("files-state.json")).unwrap();
        std::fs::remove_file(live.files_dir().join("terms.yaml")).unwrap();
        std::fs::write(live.work_dir().join("notes"), "archived").unwrap();
        let store = domain.store().unwrap();
        store.put("history", "session", b"put").unwrap();
        let session: SealedRef = "private:history/session".parse().unwrap();
        domain.seal_live(&live, &session).unwrap();
        live.close().unwrap();
        let content = std::fs::read_dir(domain.root().join("content"))
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect::<Vec<_>>();
        let [content] = &content[..] else {
            panic!("one archived content: {content:?}");
        };

        let key = std::fs::read(scratch.join("key")).unwrap();
        let (mut at, mut named) = ("", "");
        let mut opened = Vec::new();
        for row in &kinds {
            if row[1] != "the same" {
                (at, named) = (row[1], quoted(row[2]));
            }
            let fill = |template: &str| {
                template
                    .replace("<domain>", "private")
                    .replace("<kind>", "history")
                    .replace("<id>", "session")
                    .replace("<content id>", content)
                    .replace("<name>", "terms.yaml")
            };
            let mut rest = &std::fs::read(domain.root().join(fill(quoted(at)))).unwrap()[..];
            let mut name = fill(named);
            if let Some((_, suffix)) = at.split_once("the version's ") {
                let width = suffix.split_once("-byte UUID").unwrap().0.parse::<usize>();
                let (frame, version) = rest.split_at(rest.len() - width.unwrap());
                let version = uuid::Uuid::from_slice(version).unwrap().to_string();
                name = name.replace("<version>", &version);
                rest = frame;
            }
            while !rest.is_empty() {
                let (tag, after) = rest.split_at(widths[0]);
                let (length, after) = after.split_at(widths[1]);
                let (nonce, after) = after.split_at(widths[2]);
                let length = u64::from_le_bytes(length.try_into().unwrap());
                let (encrypted, after) = after.split_at(usize::try_from(length).unwrap());
                rest = after;
                if tag == quoted(row[0]).as_bytes() {
                    let aad = [name.as_bytes(), b"\0", tag].concat();
                    let plaintext = XChaCha20Poly1305::new(key.as_slice().into())
                        .decrypt(
                            XNonce::from_slice(nonce),
                            Payload {
                                msg: encrypted,
                                aad: &aad,
                            },
                        )
                        .unwrap();
                    assert_eq!(plaintext.len() + widths[3], encrypted.len());
                    opened.push(String::from_utf8(plaintext).unwrap());
                }
            }
        }
        let record = serde_json::json!({
            "type": "live-artifact",
            "path": Path::new("work").join("notes"),
            "content": content,
        });
        assert_eq!(opened.len(), 4, "{opened:?}");
        assert_eq!(opened[0], "put");
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&opened[1]).unwrap(),
            record
        );
        assert_eq!(opened[2..], ["archived", "shared"]);
    }
}
