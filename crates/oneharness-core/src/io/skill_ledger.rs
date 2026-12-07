//! Which required skills a harness session's context already holds, so a turn
//! that resumes it adds no second copy.
//!
//! One small JSON file per (identity, native session id) under the session
//! store's directory: `<dir>/skills/<identity>/<session>-<hash>.json`, where
//! `<identity>` and `<session>` are the sanitized names and `<hash>` is the
//! session id's 16-hex-digit FNV-1a, which keeps two ids that sanitize alike
//! apart. Native session ids are unique within an identity, so the file is not
//! partitioned by project. The ledger is best-effort: a file that is absent, unreadable or
//! foreign reads as holding nothing, so the skills are delivered again — a
//! second copy is safe where a missing skill is not.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::domain::history::sanitize_name;

/// The ledger file's own shape version.
const LEDGER_VERSION: &str = "1";

/// A skill a session holds: its name and the digest of the `SKILL.md` it was
/// given, so a skill whose file changed since is delivered again.
// llmlint: ignore[invalid_states_unrepresentable] A held pair is only ever compared against a located skill's validated (name, digest) pair; a malformed one read from this best-effort ledger matches nothing, so the skill is delivered again, which is the safe outcome (module doc).
pub(crate) type HeldSkill = (String, String);

#[derive(Debug, Serialize, Deserialize)]
struct LedgerFile {
    // llmlint: ignore[invalid_states_unrepresentable] Read as an open string on purpose: a ledger another oneharness version wrote must still parse, then compare unequal to `LEDGER_VERSION` and read as holding nothing, so its skills are delivered again rather than the read failing.
    schema_version: String,
    skills: Vec<LedgerEntry>,
}

// llmlint: ignore-block[invalid_states_unrepresentable] The ledger is a best-effort cache read only to compare against located skills; an entry with a malformed name or digest matches no located skill, so it is delivered again rather than trusted (module doc).
#[derive(Debug, Serialize, Deserialize)]
struct LedgerEntry {
    name: String,
    sha256: String,
}
// llmlint: ignore-end[invalid_states_unrepresentable]

/// The ledger under one session store directory; `None` when no directory
/// resolves, which reads as holding nothing and records nothing.
#[derive(Debug, Clone)]
pub(crate) struct SkillLedger {
    dir: Option<PathBuf>,
}

impl SkillLedger {
    pub(crate) fn at(store: Option<PathBuf>) -> Self {
        Self {
            dir: store.map(|dir| dir.join("skills")),
        }
    }

    // Isolation between identities and between ids that sanitize alike has
    // no end-to-end journey: the harness mints native session ids, so two
    // that collide after sanitizing cannot be produced through the CLI
    // without a mock knob that would exist only for this test. The proof is
    // the unit test `a_recorded_session_reads_back_and_others_hold_nothing`
    // (`sess/1` against `sess-1`, `claude-code` against `codex`).
    fn path(&self, identity: &str, session: &str) -> Option<PathBuf> {
        // No store (no state directory resolves) reads as holding nothing, so
        // every turn delivers in full. No journey: a hermetic run cannot unset
        // every platform's state directory without also breaking the session
        // store the resume itself needs; the unit test
        // `an_unreadable_or_absent_store_holds_nothing` is the proof.
        let dir = self.dir.as_ref()?;
        // Sanitizing can make two distinct ids collide; a hash suffix keeps
        // them apart.
        let file = format!(
            "{}-{:016x}.json",
            sanitize_name(session),
            fnv1a(session.as_bytes())
        );
        Some(dir.join(sanitize_name(identity)).join(file))
    }

    /// The skills `session` of `identity` holds; empty when nothing is
    /// recorded or the record cannot be read.
    pub(crate) fn held(&self, identity: &str, session: &str) -> BTreeSet<HeldSkill> {
        self.path(identity, session)
            .and_then(|path| fs::read_to_string(path).ok())
            .and_then(|text| serde_json::from_str::<LedgerFile>(&text).ok())
            .filter(|file| file.schema_version == LEDGER_VERSION)
            .map(|file| {
                file.skills
                    .into_iter()
                    .map(|entry| (entry.name, entry.sha256))
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Record that `session` of `identity` holds exactly `skills`.
    pub(crate) fn record(
        &self,
        identity: &str,
        session: &str,
        skills: &BTreeSet<HeldSkill>,
    ) -> std::io::Result<()> {
        let Some(path) = self.path(identity, session) else {
            return Ok(());
        };
        let file = LedgerFile {
            schema_version: LEDGER_VERSION.to_string(),
            skills: skills
                .iter()
                .map(|(name, sha256)| LedgerEntry {
                    name: name.clone(),
                    sha256: sha256.clone(),
                })
                .collect(),
        };
        write_atomically(&path, &serde_json::to_string(&file)?)
    }

    pub(crate) fn location(&self, identity: &str, session: &str) -> String {
        self.path(identity, session).map_or_else(
            || "<no session store>".to_string(),
            |p| p.display().to_string(),
        )
    }
}

// The failure arms here (the temp write, the rename, and the cleanup after a
// failed rename) have no journey of their own: every one returns the error to
// `record`, whose caller warns and redelivers next time, and that whole path
// is driven end to end by the `required_skills` journey
// `a_ledger_that_cannot_be_written_warns_and_the_next_resume_redelivers`
// through the first failure point. Forcing each later point separately would
// take a filesystem fault injector, costing far more than this cleanup.
fn write_atomically(path: &Path, text: &str) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    // A per-process temp name: two runs finishing on one session never write
    // into each other's half-written file.
    let tmp = path.with_extension(format!("json.{}.tmp", std::process::id()));
    fs::write(&tmp, text)?;
    fs::rename(&tmp, path).inspect_err(|_| {
        let _ = fs::remove_file(&tmp);
    })
}

/// FNV-1a, 64-bit: a stable, dependency-free spread for the file name.
fn fnv1a(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
        (hash ^ u64::from(*byte)).wrapping_mul(0x0100_0000_01b3)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::io::scratch::ScratchDir;

    fn held(pairs: &[(&str, &str)]) -> BTreeSet<HeldSkill> {
        pairs
            .iter()
            .map(|(n, s)| ((*n).to_string(), (*s).to_string()))
            .collect()
    }

    #[test]
    fn a_recorded_session_reads_back_and_others_hold_nothing() {
        let scratch = ScratchDir::new("skill-ledger").unwrap();
        let ledger = SkillLedger::at(Some(scratch.path().to_path_buf()));
        let skills = held(&[("deploy", "aa"), ("lint", "bb")]);
        ledger.record("claude-code", "sess/1", &skills).unwrap();
        assert_eq!(ledger.held("claude-code", "sess/1"), skills);
        assert!(ledger.held("claude-code", "sess-1").is_empty());
        assert!(ledger.held("codex", "sess/1").is_empty());
    }

    #[test]
    fn an_unreadable_or_absent_store_holds_nothing() {
        let scratch = ScratchDir::new("skill-ledger-bad").unwrap();
        let ledger = SkillLedger::at(Some(scratch.path().to_path_buf()));
        let path = ledger.path("codex", "t1").unwrap();
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, "not json").unwrap();
        assert!(ledger.held("codex", "t1").is_empty());
        let none = SkillLedger::at(None);
        assert!(none.held("codex", "t1").is_empty());
        none.record("codex", "t1", &held(&[("a", "b")])).unwrap();
        assert_eq!(none.location("codex", "t1"), "<no session store>");
    }
}
