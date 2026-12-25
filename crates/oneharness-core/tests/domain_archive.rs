//! What a domain's encrypted store keeps of the live areas sealed into it, how
//! large each object is on disk, and what its readers are given back.
use chacha20poly1305::{
    aead::{Aead, KeyInit, Payload},
    XChaCha20Poly1305, XNonce,
};
use oneharness_core::domain::config::DomainDeclaration;
use oneharness_core::io::confidentiality::{Domain, DomainError, SealedRef};
use oneharness_core::io::scratch::ScratchDir;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

/// A frame's tag, length, nonce and authentication tag
/// (docs/confidentiality-domains.md, "On disk").
const OVERHEAD: u64 = 4 + 8 + 24 + 16;
const BINARY: &[u8] = &[0, 159, 146, 150, b'\n', b'[', 255];
const TEXT: &[u8] = "naïve notes\nsecond line\n".as_bytes();

struct World {
    scratch: ScratchDir,
    domain: Domain,
}

impl World {
    fn new(tag: &str) -> Self {
        let scratch = ScratchDir::new(tag).unwrap();
        let declaration: DomainDeclaration = toml::from_str(&format!(
            "root = {:?}\nkey = {{ file = {:?} }}\nfiles = ['terms.yaml']",
            scratch.join("sealed").to_string_lossy(),
            scratch.join("key").to_string_lossy()
        ))
        .unwrap();
        let domain = Domain::new("private".into(), declaration).unwrap();
        domain.init().unwrap();
        Self { scratch, domain }
    }

    fn records(&self, reference: &SealedRef) -> Result<Vec<Value>, DomainError> {
        let bytes = self.domain.store()?.get(reference, "archive-reader")?;
        Ok(String::from_utf8(bytes)
            .unwrap()
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect())
    }

    /// Every stored content object, with its length on disk.
    fn contents(&self) -> Vec<(PathBuf, u64)> {
        let mut found: Vec<_> = std::fs::read_dir(self.domain.root().join("content"))
            .unwrap()
            .map(|entry| {
                let entry = entry.unwrap();
                (entry.path(), entry.metadata().unwrap().len())
            })
            .collect();
        found.sort_by_key(|(_, length)| *length);
        found
    }

    /// A whole frame the domain's key authenticates, tagged `tag`.
    fn frame(&self, tag: &str, name: &str, plaintext: &[u8]) -> Vec<u8> {
        let (nonce, encrypted) = self.encrypt(&format!("{name}\0{tag}"), plaintext);
        let length = (encrypted.len() as u64).to_le_bytes();
        [tag.as_bytes(), &length, &nonce, &encrypted].concat()
    }

    /// Encrypt under the domain's key.
    fn encrypt(&self, associated: &str, plaintext: &[u8]) -> (Vec<u8>, Vec<u8>) {
        let key = std::fs::read(self.scratch.join("key")).unwrap();
        let nonce = vec![7; 24];
        let encrypted = XChaCha20Poly1305::new(key.as_slice().into())
            .encrypt(
                XNonce::from_slice(&nonce),
                Payload {
                    msg: plaintext,
                    aad: associated.as_bytes(),
                },
            )
            .unwrap();
        (nonce, encrypted)
    }
}

fn reference(id: &str) -> SealedRef {
    format!("private:history/{id}").parse().unwrap()
}

/// The record a reader is given for the file `name` of an area's `work`.
fn shown(name: &str, bytes: &[u8]) -> Value {
    json!({
        "type": "live-artifact",
        "path": Path::new("work").join(name),
        "text": std::str::from_utf8(bytes).ok(),
        "bytes": bytes,
    })
}

fn sorted(mut records: Vec<Value>) -> Vec<Value> {
    records.sort_by_key(|record| record["path"].to_string());
    records
}

#[test]
fn an_area_sealed_twice_into_one_session_reads_back_twice_and_stores_each_file_once() {
    let world = World::new("archive-twice");
    let live = world.domain.open_live("turns").unwrap();
    // The area's own record of the shared files it materialized is no file of
    // the turn's.
    std::fs::remove_file(live.path().join("files-state.json")).unwrap();
    std::fs::write(live.work_dir().join("blob"), BINARY).unwrap();
    std::fs::write(live.work_dir().join("notes"), TEXT).unwrap();
    std::fs::write(live.work_dir().join("notes-copy"), TEXT).unwrap();
    let session = reference("session");
    world.domain.seal_live(&live, &session).unwrap();
    let once = world.contents();
    world.domain.seal_live(&live, &session).unwrap();

    let records = world.records(&session).unwrap();
    assert_eq!(records.len(), 6);
    let expected = vec![
        shown("blob", BINARY),
        shown("notes", TEXT),
        shown("notes-copy", TEXT),
    ];
    for turn in records.chunks(3) {
        assert_eq!(sorted(turn.to_vec()), expected);
    }
    // Two contents, whatever the number of paths and turns holding them, in
    // the objects the first turn stored.
    let lengths: Vec<u64> = once.iter().map(|(_, length)| *length).collect();
    assert_eq!(
        lengths,
        [BINARY.len() as u64 + OVERHEAD, TEXT.len() as u64 + OVERHEAD]
    );
    assert_eq!(world.contents(), once);

    // A changed file is a new content; the earlier turns keep the old one.
    std::fs::write(live.work_dir().join("blob"), b"changed").unwrap();
    world.domain.seal_live(&live, &session).unwrap();
    assert_eq!(world.contents().len(), 3);
    let records = world.records(&session).unwrap();
    assert_eq!(sorted(records[..3].to_vec()), expected);
    assert_eq!(sorted(records[6..].to_vec())[0], shown("blob", b"changed"));
    live.close().unwrap();
}

/// Each round is a new domain, whose first archives race to create its
/// `content` directory as well as the one object they share.
#[test]
fn runs_sealing_one_content_at_the_same_moment_all_succeed_and_store_it_once() {
    const SEALERS: usize = 8;
    for _ in 0..12 {
        let world = World::new("archive-race");
        // Half of the sealers share one live area; the others own theirs.
        let areas: Vec<_> = (0..=SEALERS / 2)
            .map(|at| {
                let live = world.domain.open_live(&format!("area-{at}")).unwrap();
                std::fs::remove_file(live.path().join("files-state.json")).unwrap();
                std::fs::write(live.work_dir().join("blob"), BINARY).unwrap();
                live
            })
            .collect();
        let together = std::sync::Barrier::new(SEALERS);
        std::thread::scope(|scope| {
            for at in 0..SEALERS {
                let live = &areas[at.saturating_sub(SEALERS / 2 - 1)];
                let (world, together) = (&world, &together);
                scope.spawn(move || {
                    together.wait();
                    let sealed = world.domain.seal_live(live, &reference(&at.to_string()));
                    sealed.unwrap_or_else(|error| panic!("sealer {at}: {error:?}"));
                });
            }
        });
        let lengths: Vec<u64> = world.contents().iter().map(|(_, length)| *length).collect();
        assert_eq!(lengths, [BINARY.len() as u64 + OVERHEAD]);
        for at in 0..SEALERS {
            assert_eq!(
                world.records(&reference(&at.to_string())).unwrap(),
                [shown("blob", BINARY)]
            );
        }
    }
}

#[test]
fn every_stored_object_is_its_plaintext_and_a_fixed_overhead_on_disk() {
    let world = World::new("archive-length");
    let store = world.domain.store().unwrap();
    for length in [0u64, 1, 255, 4096] {
        let id = format!("bytes-{length}");
        // Bytes a decimal or escaped encoding would grow.
        let bytes = vec![0xf0; length as usize];
        let stored = store.put("other", &id, &bytes).unwrap();
        let on_disk = std::fs::metadata(world.domain.root().join("history/other").join(&id));
        assert_eq!(on_disk.unwrap().len(), length + OVERHEAD);
        assert_eq!(store.get(&stored, "length").unwrap(), bytes);
    }

    let live = world.domain.open_live("file").unwrap();
    std::fs::write(live.files_dir().join("terms.yaml"), BINARY).unwrap();
    live.close().unwrap();
    let shared = std::fs::metadata(world.domain.root().join("files/terms.yaml")).unwrap();
    // A shared file's version id follows its frame.
    assert_eq!(shared.len(), BINARY.len() as u64 + OVERHEAD + 16);
}

#[test]
fn records_and_objects_in_the_older_shapes_read_back_unchanged() {
    let world = World::new("archive-older");
    let session = reference("older");
    let written = [shown("blob", BINARY), shown("notes", TEXT)];
    let mut disk = Vec::new();
    for record in &written {
        let line = format!("{record}\n");
        let pair = world.encrypt("private:history/older", line.as_bytes());
        disk.extend(serde_json::to_vec(&pair).unwrap());
        disk.push(b'\n');
    }
    assert!(disk.starts_with(b"[["));
    let dir = world.domain.root().join("history/history");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("older"), &disk).unwrap();
    assert_eq!(world.records(&session).unwrap(), written);

    // A session an older release began goes on in the newer shape.
    let version = "0198f0d0-7b31-7000-8000-000000000001";
    let (nonce, data) = world.encrypt(&format!("private:files/terms.yaml@{version}"), TEXT);
    let files = world.domain.root().join("files");
    std::fs::create_dir_all(&files).unwrap();
    std::fs::write(
        files.join("terms.yaml"),
        json!({"version": version, "nonce": nonce, "data": data}).to_string(),
    )
    .unwrap();
    let live = world.domain.open_live("reader").unwrap();
    assert_eq!(
        std::fs::read(live.files_dir().join("terms.yaml")).unwrap(),
        TEXT
    );
    std::fs::remove_file(live.path().join("files-state.json")).unwrap();
    std::fs::remove_file(live.files_dir().join("terms.yaml")).unwrap();
    std::fs::write(live.work_dir().join("blob"), BINARY).unwrap();
    world.domain.seal_live(&live, &session).unwrap();
    let records = world.records(&session).unwrap();
    assert_eq!(records[..2], written);
    assert_eq!(records[2..], [shown("blob", BINARY)]);
}

#[test]
fn a_content_object_lost_or_altered_fails_the_read_and_a_cut_one_is_stored_again() {
    let world = World::new("archive-damage");
    let live = world.domain.open_live("damage").unwrap();
    std::fs::remove_file(live.path().join("files-state.json")).unwrap();
    std::fs::write(live.work_dir().join("notes"), TEXT).unwrap();
    let session = reference("damage");
    world.domain.seal_live(&live, &session).unwrap();
    let (object, _) = world.contents().remove(0);
    let whole = std::fs::read(&object).unwrap();

    let mut altered = whole.clone();
    *altered.last_mut().unwrap() ^= 1;
    let mut trailing = whole.clone();
    trailing.push(0);
    for damaged in [&altered[..], &trailing, &whole[..20], b""] {
        std::fs::write(&object, damaged).unwrap();
        assert!(matches!(
            world.records(&session),
            Err(DomainError::Authentication)
        ));
    }
    std::fs::remove_file(&object).unwrap();
    assert!(matches!(world.records(&session), Err(DomainError::Io)));

    // What a host that lost power leaves is replaced by the next turn, which
    // makes the earlier record whole too.
    std::fs::write(&object, &whole[..20]).unwrap();
    world.domain.seal_live(&live, &session).unwrap();
    assert_eq!(
        world.records(&session).unwrap(),
        [shown("notes", TEXT), shown("notes", TEXT)]
    );
    assert_eq!(world.contents().len(), 1);

    #[cfg(unix)]
    {
        let outside = world.scratch.join("outside");
        std::fs::write(&outside, "untouched").unwrap();
        std::fs::remove_file(&object).unwrap();
        std::os::unix::fs::symlink(&outside, &object).unwrap();
        assert!(world.domain.seal_live(&live, &session).is_err());
        assert!(world.records(&session).is_err());
        assert_eq!(std::fs::read_to_string(&outside).unwrap(), "untouched");
    }
}

#[test]
fn stored_bytes_shaped_like_an_artifact_record_are_returned_as_they_were_put() {
    let world = World::new("archive-verbatim");
    let store = world.domain.store().unwrap();
    let line = format!(
        "{}\n",
        json!({"type": "live-artifact", "path": "work/x", "content": "0".repeat(64)})
    );
    let stored = store.put("history", "verbatim", line.as_bytes()).unwrap();
    assert_eq!(store.get(&stored, "verbatim").unwrap(), line.as_bytes());
}

#[test]
fn an_authentic_artifact_record_of_no_valid_shape_is_refused() {
    let world = World::new("archive-malformed");
    let session = reference("malformed");
    let store = world.domain.store().unwrap();
    store.put("history", "malformed", b"kept\n").unwrap();
    let path = world.domain.root().join("history/history/malformed");
    let kept = std::fs::read(&path).unwrap();
    let id = "0".repeat(64);
    for record in [
        "{\"type\":".to_string(),
        json!({"type": "live-artifact", "path": "work/x"}).to_string(),
        json!({"type": "live-artifact", "content": id}).to_string(),
        json!({"type": "live-artifact", "path": 1, "content": id}).to_string(),
        json!({"path": "work/x", "content": id}).to_string(),
        json!({"type": "other", "path": "work/x", "content": id}).to_string(),
        json!({"type": "live-artifact", "path": "work/x", "content": "0"}).to_string(),
        json!({"type": "live-artifact", "path": "work/x", "content": "A".repeat(64)}).to_string(),
        json!({"type": "live-artifact", "path": "work/x", "content": "../key"}).to_string(),
    ] {
        let forged = world.frame("OH1a", "private:history/malformed", record.as_bytes());
        std::fs::write(&path, [&kept[..], &forged].concat()).unwrap();
        let read = store.get(&session, "malformed");
        assert!(
            matches!(read, Err(DomainError::Authentication)),
            "{record}: {read:?}"
        );
    }
    // A record of the right shape gets as far as the content it names.
    let whole = json!({"type": "live-artifact", "path": "work/x", "content": id}).to_string();
    let forged = world.frame("OH1a", "private:history/malformed", whole.as_bytes());
    std::fs::write(&path, forged).unwrap();
    assert!(matches!(
        store.get(&session, "malformed"),
        Err(DomainError::Io)
    ));
}

#[test]
fn an_authentic_object_of_another_kind_is_refused_wherever_it_stands() {
    let world = World::new("archive-kinds");
    let live = world.domain.open_live("kinds").unwrap();
    std::fs::remove_file(live.path().join("files-state.json")).unwrap();
    std::fs::write(live.work_dir().join("notes"), TEXT).unwrap();
    let session = reference("kinds");
    world.domain.seal_live(&live, &session).unwrap();
    live.close().unwrap();

    let (object, _) = world.contents().remove(0);
    let id = object.file_name().unwrap().to_str().unwrap();
    let name = format!("private:content/{id}");
    for tag in ["OH1b", "OH1a", "OH1f"] {
        std::fs::write(&object, world.frame(tag, &name, TEXT)).unwrap();
        assert!(matches!(
            world.records(&session),
            Err(DomainError::Authentication)
        ));
    }
    std::fs::write(&object, world.frame("OH1c", &name, TEXT)).unwrap();
    assert_eq!(world.records(&session).unwrap(), [shown("notes", TEXT)]);

    let path = world.domain.root().join("history/history/kinds");
    for tag in ["OH1c", "OH1f"] {
        std::fs::write(&path, world.frame(tag, "private:history/kinds", b"{}\n")).unwrap();
        assert!(matches!(
            world.records(&session),
            Err(DomainError::Authentication)
        ));
    }
    std::fs::write(&path, world.frame("OH1b", "private:history/kinds", b"{}\n")).unwrap();
    assert_eq!(world.records(&session).unwrap(), [json!({})]);

    let version = uuid::Uuid::now_v7();
    let name = format!("private:files/terms.yaml@{version}");
    let files = world.domain.root().join("files");
    std::fs::create_dir_all(&files).unwrap();
    let store_as = |tag: &str| {
        let stored = [&world.frame(tag, &name, TEXT)[..], version.as_bytes()].concat();
        std::fs::write(files.join("terms.yaml"), stored).unwrap();
        world.domain.open_live("reader")
    };
    assert!(matches!(store_as("OH1b"), Err(DomainError::Authentication)));
    store_as("OH1f").unwrap().close().unwrap();
}
