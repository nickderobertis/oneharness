//! The checks content passes to leave a domain, and the cache of passes.
use super::{directory, Domain, DomainError, DomainStore, Result, SealedRef};
use crate::domain::config::{CacheInput, ExportCheck, SealedId};
use crate::domain::report::Status;
use crate::io::runner::{run_job, Job};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// The label every export's own store read is audited under.
const READER: &str = "oneharness domain export";
const RECORD_KIND: &str = "export";
const CACHE_KIND: &str = "export-cache";

/// Content asking to leave a domain. `content` is the caller's own JSON, which
/// oneharness hands to the checks and never reads.
// llmlint: ignore-block[invalid_states_unrepresentable] Task item 7 freezes `ExportRequest { kind: String, content: serde_json::Value, history_ids: Vec<String> }` as the library contract the stacked tasks build against; `Domain::export` holds the kind to the declaration (an undeclared one is a `fail`) and every history id to `SealedId` before any path is formed.
#[derive(Clone, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ExportRequest {
    pub kind: String,
    pub content: serde_json::Value,
    #[serde(default)]
    pub history_ids: Vec<String>,
}
// llmlint: ignore-end[invalid_states_unrepresentable]
impl std::fmt::Debug for ExportRequest {
    /// The content is what the domain seals, so it is never formatted.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ExportRequest").finish_non_exhaustive()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum ExportOutcome {
    Pass,
    Fail,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum CheckOutcome {
    Pass,
    Fail,
    /// The check gave no answer: it timed out, could not be started, or
    /// ended abnormally (a signal on Unix, an NTSTATUS error on Windows).
    Error,
}

/// One check's classification: its configured name and outcome, never its output.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct CheckVerdict {
    pub name: String,
    pub verdict: CheckOutcome,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct ExportVerdict {
    pub verdict: ExportOutcome,
    pub checks: Vec<CheckVerdict>,
}

impl Domain {
    /// Decide whether `request` may leave this domain, failing closed: a kind
    /// with no declared check fails with none run, and any check that fails or
    /// gives no answer fails the export. Every check's output stays in the
    /// encrypted export record; the verdict carries classification only.
    pub fn export(&self, request: ExportRequest) -> Result<ExportVerdict> {
        let history_ids = request
            .history_ids
            .iter()
            .map(|id| SealedId::try_from(id.clone()).map_err(|_| DomainError::Invalid))
            .collect::<Result<Vec<_>>>()?;
        let store = self.store()?;
        let checks = self
            .declaration
            .export
            .get(&request.kind)
            .map(Vec::as_slice)
            .unwrap_or_default();
        if checks.is_empty() {
            let verdict = ExportVerdict {
                verdict: ExportOutcome::Fail,
                checks: Vec::new(),
            };
            record(&store, &request, &verdict, &[], false)?;
            return Ok(verdict);
        }
        // The checks read the domain's shared files from the live area the
        // export runs inside, else from one it opens for them and closes.
        let inherited = self.inherited_live()?;
        let owned = match inherited {
            Some(_) => None,
            None => Some(self.open_live(crate::io::confidentiality::fresh_live_id()?.as_str())?),
        };
        let files = inherited
            .as_ref()
            .or(owned.as_ref())
            .map(super::LiveArea::files_dir)
            .ok_or(DomainError::Io)?;
        let checked = self.run_checks(&store, &request, checks, &history_ids, &files);
        let closed = owned.map(super::LiveArea::close).transpose();
        let verdict = checked?;
        closed?;
        Ok(verdict)
    }

    fn run_checks(
        &self,
        store: &DomainStore,
        request: &ExportRequest,
        checks: &[ExportCheck],
        history_ids: &[SealedId],
        files: &Path,
    ) -> Result<ExportVerdict> {
        let store = store.clone();
        let request = request.clone();
        let key = checks
            .iter()
            .all(|check| check.cacheable)
            .then(|| self.cache_key(&request, checks, history_ids, files))
            .flatten();
        if let Some(key) = &key {
            if self.cached_pass(&store, key) {
                let verdict = ExportVerdict {
                    verdict: ExportOutcome::Pass,
                    checks: checks
                        .iter()
                        .map(|check| CheckVerdict {
                            name: check.name.clone(),
                            verdict: CheckOutcome::Pass,
                        })
                        .collect(),
                };
                record(&store, &request, &verdict, &[], true)?;
                return Ok(verdict);
            }
        }
        directory(&self.root)?;
        let input = serde_json::to_string(&serde_json::json!({
            "schema_version": 1,
            "kind": request.kind,
            "content": request.content,
            "history_ids": request.history_ids,
        }))
        .map_err(|_| DomainError::Io)?;
        let mut outputs = Vec::with_capacity(checks.len());
        let mut verdicts = Vec::with_capacity(checks.len());
        // Every check runs, whatever an earlier one answered: the record then
        // holds each one's finding for the person reading it.
        for check in checks {
            let capture = run_job(&Job {
                argv: spawned_argv(&self.root, &check.command),
                cwd: Some(self.root.clone()),
                env: vec![
                    ("ONEHARNESS_DOMAIN".into(), self.name.to_string()),
                    (
                        "ONEHARNESS_DOMAIN_ROOT".into(),
                        self.root.to_string_lossy().into_owned(),
                    ),
                    ("ONEHARNESS_EXPORT_KIND".into(), request.kind.clone()),
                    (
                        "ONEHARNESS_DOMAIN_FILES".into(),
                        files.to_string_lossy().into_owned(),
                    ),
                ],
                env_remove: Vec::new(),
                timeout: Duration::from_secs(check.timeout_secs),
                stdin: Some(input.clone()),
            });
            let outcome = match (capture.status, capture.exit_code) {
                (Status::Timeout, _) => CheckOutcome::Error,
                (_, Some(0)) => CheckOutcome::Pass,
                (_, Some(code)) if ended_abnormally(code) => CheckOutcome::Error,
                (_, Some(_)) => CheckOutcome::Fail,
                (_, None) => CheckOutcome::Error,
            };
            outputs.push(serde_json::json!({
                "name": check.name,
                "verdict": outcome,
                "exit_code": capture.exit_code,
                "stdout": capture.stdout,
                "stderr": capture.stderr,
                "error": capture.error,
            }));
            verdicts.push(CheckVerdict {
                name: check.name.clone(),
                verdict: outcome,
            });
        }
        let passed = verdicts
            .iter()
            .all(|check| check.verdict == CheckOutcome::Pass);
        let verdict = ExportVerdict {
            verdict: if passed {
                ExportOutcome::Pass
            } else {
                ExportOutcome::Fail
            },
            checks: verdicts,
        };
        record(&store, &request, &verdict, &outputs, false)?;
        if let (true, Some(key)) = (passed, &key) {
            store.put(CACHE_KIND, key, b"pass")?;
        }
        Ok(verdict)
    }

    /// Whether the store holds a pass for `key` that this domain's key wrote.
    fn cached_pass(&self, store: &DomainStore, key: &str) -> bool {
        // An absent entry is the ordinary miss, and is no read to audit.
        if !self
            .root
            .join("history")
            .join(CACHE_KIND)
            .join(key)
            .is_file()
        {
            return false;
        }
        format!("{}:{CACHE_KIND}/{key}", self.name)
            .parse::<SealedRef>()
            .and_then(|reference| store.get(&reference, READER))
            .is_ok_and(|bytes| bytes == b"pass")
    }

    /// The digest a pass is cached under, or `None` when any input it covers
    /// cannot be read: such a pass is never cached, and none is looked up.
    fn cache_key(
        &self,
        request: &ExportRequest,
        checks: &[ExportCheck],
        history_ids: &[SealedId],
        files: &Path,
    ) -> Option<String> {
        let mut policy = Vec::with_capacity(checks.len());
        for check in checks {
            let executable = self.executable(&check.command[0])?;
            let inputs = check
                .cache_inputs
                .iter()
                .map(|input| {
                    let path = match input {
                        CacheInput::Path(path) => PathBuf::from(path),
                        CacheInput::From { path_from } => {
                            PathBuf::from(std::env::var_os(path_from)?)
                        }
                    };
                    digest_tree(&path)
                })
                .collect::<Option<Vec<_>>>()?;
            policy.push(serde_json::json!({
                "check": check,
                "executable": digest_file(&executable)?,
                "inputs": inputs,
            }));
        }
        let sessions = history_ids
            .iter()
            .map(|id| {
                let sealed = self.root.join("history").join("history").join(&**id);
                Some(serde_json::json!([&**id, digest_file(&sealed)?]))
            })
            .collect::<Option<Vec<_>>>()?;
        // The shared files the checks see: a check that reads them answers
        // for their content, so a pass is never reused once they change.
        let files = digest_tree(files)?;
        let keyed = serde_json::to_vec(&serde_json::json!({
            "version": 2,
            "kind": request.kind,
            "content": request.content,
            "policy": policy,
            "sessions": sessions,
            "files": files,
        }))
        .ok()?;
        Some(hex(&Sha256::digest(keyed)))
    }

    /// The file a check's `command[0]` runs, resolved as its spawn in the
    /// domain root resolves it.
    fn executable(&self, command: &str) -> Option<PathBuf> {
        let path = Path::new(command);
        if path.components().count() > 1 || path.is_absolute() {
            return Some(self.root.join(path));
        }
        which::which_in(command, std::env::var_os("PATH"), &self.root).ok()
    }
}

/// Whether a check's exit code says it ended without answering. Unix reports
/// a signal as no code at all; Windows has no signals, and a process that
/// crashed, was interrupted or was terminated with a status reports that
/// NTSTATUS error (`0xC0000005`, `0xC000013A`, ...) as its code. Only the
/// system-defined error range counts, so an ordinary `exit(-1)`
/// (`0xFFFFFFFF`) is still a failing answer.
fn ended_abnormally(code: i32) -> bool {
    cfg!(windows) && u32::from_ne_bytes(code.to_ne_bytes()) & 0xF000_0000 == 0xC000_0000
}

/// A check's `command` as it is spawned from the domain root. Unix reads a
/// relative program path with a directory part (`./check`) against the
/// root, the child's working directory; Windows' `CreateProcess` reads it
/// against this process's, so there it is joined to the root first — the
/// file `Domain::executable` keys a pass on, wherever it runs.
#[cfg(windows)]
fn spawned_argv(root: &Path, command: &[String]) -> Vec<String> {
    let mut argv = command.to_vec();
    if let Some(program) = argv.first_mut() {
        let path = Path::new(program.as_str());
        if path.components().count() > 1 && !path.is_absolute() {
            *program = root.join(path).to_string_lossy().into_owned();
        }
    }
    argv
}

/// A check's `command` as it is spawned: unchanged off Windows, which reads a
/// relative program path against the child's working directory, the root.
#[cfg(not(windows))]
fn spawned_argv(_root: &Path, command: &[String]) -> Vec<String> {
    command.to_vec()
}

fn record(
    store: &DomainStore,
    request: &ExportRequest,
    verdict: &ExportVerdict,
    outputs: &[serde_json::Value],
    cached: bool,
) -> Result<()> {
    let mut line = serde_json::to_vec(&serde_json::json!({
        "type": "export",
        "schema_version": 1,
        "kind": request.kind,
        "content": request.content,
        "history_ids": request.history_ids,
        "verdict": verdict.verdict,
        "cached": cached,
        "checks": if cached { serde_json::json!(verdict.checks) } else { serde_json::json!(outputs) },
    }))
    .map_err(|_| DomainError::Io)?;
    line.push(b'\n');
    store
        .put(RECORD_KIND, &uuid::Uuid::now_v7().to_string(), &line)
        .map(|_| ())
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn digest_file(path: &Path) -> Option<String> {
    Some(hex(&Sha256::digest(fs::read(path).ok()?)))
}

/// A file's content, or a directory's every entry by name, recursively. A
/// link inside a directory is keyed by its target text and never followed, so
/// a cycle cannot hang the walk. A name or target that is not Unicode has no
/// exact text to key on, so the tree has no digest and its pass stays uncached.
fn digest_tree(path: &Path) -> Option<String> {
    if !fs::metadata(path).ok()?.is_dir() {
        return digest_file(path);
    }
    let mut entries = fs::read_dir(path)
        .ok()?
        .collect::<std::io::Result<Vec<_>>>()
        .ok()?;
    entries.sort_by_key(fs::DirEntry::file_name);
    let mut hasher = Sha256::new();
    for entry in entries {
        let kind = entry.file_type().ok()?;
        let content = if kind.is_symlink() {
            fs::read_link(entry.path()).ok()?.to_str()?.to_owned()
        } else {
            digest_tree(&entry.path())?
        };
        hasher.update(
            serde_json::to_vec(&(
                entry.file_name().to_str()?,
                kind.is_dir(),
                kind.is_symlink(),
                content,
            ))
            .ok()?,
        );
    }
    Some(hex(&hasher.finalize()))
}
