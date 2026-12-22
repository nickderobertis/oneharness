//! Read a named session's conversation without changing anything —
//! `oneharness session context` as a library call.
//!
//! [`session_context`] resolves the session as `run --session` and
//! `compact` do (the store, the identity it is bound to, that identity's
//! environment), then looks for the conversation the record names in the
//! harness's own store: Claude Code's transcript
//! (`<config dir>/projects/<cwd as a dir name>/<token>.jsonl`) or codex's
//! rollout (`$CODEX_HOME/sessions/**/rollout-*-<thread>.jsonl`). It answers
//! whether that conversation can be resumed and how large its context was at
//! its last model call. It writes nothing.

use std::path::{Path, PathBuf};

use crate::domain::context::{
    self, ContextStatus, SessionContext, CLAUDE_PROJECT_DIR_MAX, SCHEMA_VERSION,
};
use crate::domain::session::{self, SessionRecord};
use crate::errors::OneharnessError;
use crate::io::config as config_io;
use crate::io::identity::variant_environment;
use crate::io::lean::{codex_home, find_codex_rollout};
use crate::io::session as session_io;
use crate::io::usage::{EnvView, CLAUDE_IDENTITY_ENV};

/// Which session to read, and where its store lives, as on
/// [`crate::io::compact::CompactRequest`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContextRequest {
    /// The project the session belongs to: the directory `run --session` ran
    /// in, which keys both oneharness's store and the harness's own.
    pub cwd: PathBuf,
    /// The caller-owned session name (`run --session <name>`). An empty name
    /// names no session, so it answers `not-resumable`.
    // llmlint: ignore[invalid_states_unrepresentable] `String` is the field type the consumer contract (oneagentgraph's `graph-continue-conversation`) names; an empty name is answered `not-resumable` here and refused by the CLI's non-empty parser.
    pub session: String,
    /// Where the session store lives (`--session-dir`); the platform default
    /// when `None`.
    pub session_dir: Option<PathBuf>,
}

/// Whether the named session's conversation can still be resumed, and its
/// context size at its last model call.
///
/// `config` and `no_config` are the configuration inputs
/// [`crate::io::compact::compact_session`] takes (`--config`, `--no-config`):
/// a variant's environment (its `CLAUDE_CONFIG_DIR`, its `CODEX_HOME`) locates
/// its conversation exactly as it does for a run. Every fact about the session
/// is an answer — no record, a conversation gone, a harness whose store is not
/// read are each `not-resumable` with a `reason` — and nothing is written.
///
/// # Errors
///
/// Usage and configuration faults only: an unreadable or invalid config, a
/// `session_dir` that is not UTF-8, no resolvable store directory, or a
/// variant `env_file` that cannot be read.
pub fn session_context(
    request: &ContextRequest,
    config: &[PathBuf],
    no_config: bool,
) -> Result<SessionContext, OneharnessError> {
    let project = &request.cwd;
    let loaded = config_io::load(config, no_config, project)?;
    let cfg = &loaded.config;
    let configured = match request.session_dir.as_deref() {
        Some(path) => Some(
            path.to_str()
                .ok_or_else(|| OneharnessError::SessionDirInvalid {
                    path: path.display().to_string(),
                })?,
        ),
        None => None,
    };
    let dir = session_io::resolve_dir(configured).ok_or(OneharnessError::SessionNoStore)?;
    let answer = Answer {
        session: request.session.clone(),
    };
    if request.session.is_empty() {
        return Ok(answer.unrecorded("an empty session name names no session".to_string()));
    }
    let path = session_io::session_path(&dir, project, &request.session);
    let Some(record) = session_io::read(&path) else {
        return Ok(answer.unrecorded(format!(
            "no conversation is recorded for session `{}` in {} (no record at {})",
            request.session,
            project.display(),
            path.display()
        )));
    };
    if session::resumable(Some(record.clone())).is_none() {
        return Ok(answer.recorded(
            &record,
            format!(
                "the record at {} predates session store {}; `run --session` starts it fresh",
                path.display(),
                session::SCHEMA_VERSION
            ),
        ));
    }
    let identity = &record.harness;
    if let Some(variant) = identity.variant() {
        if cfg.variant_for(identity.as_str()).is_none() {
            return Ok(answer.recorded(
                &record,
                format!(
                    "the session is bound to `{identity}`, and the configuration declares no \
                     `{}` variant `{variant}` to locate its conversation with",
                    identity.base()
                ),
            ));
        }
    }
    let spec = identity.spec();
    let mut env: Vec<(String, String)> = spec
        .default_env
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
    env.extend(variant_environment(cfg, identity.as_str(), project)?);
    let env_remove = cfg
        .variant_for(identity.as_str())
        .map_or_else(Vec::new, |variant| variant.unset_env.clone());
    let token_is_a_file_name = context::is_conversation_file_token(&record.token);
    let found = match spec.id {
        "claude-code" | "codex" if !token_is_a_file_name => Err(format!(
            "the record at {} names token `{}`, which is no single file name, so no \
             conversation file is looked up for it",
            path.display(),
            record.token.escape_debug()
        )),
        "claude-code" => claude_conversation(&record, &env, &env_remove, project),
        "codex" => codex_conversation(
            &record,
            cfg.declared_billing(identity.as_str()),
            &env,
            &env_remove,
            project,
        ),
        other => Err(format!(
            "`{other}` keeps its conversations where oneharness does not read them, so \
             whether session `{}` can be resumed is not known; only claude-code's and \
             codex's are read",
            request.session
        )),
    };
    Ok(match found {
        Err(reason) => answer.recorded(&record, reason),
        Ok(Conversation { size }) => SessionContext {
            schema_version: SCHEMA_VERSION.to_string(),
            session: answer.session,
            harness: Some(identity.to_string()),
            token: Some(record.token.clone()),
            status: ContextStatus::Resumable,
            context_tokens: size.as_ref().ok().copied(),
            reason: size.err(),
        },
    })
}

struct Answer {
    session: String,
}

impl Answer {
    /// `not-resumable` with nothing recorded.
    fn unrecorded(self, reason: String) -> SessionContext {
        SessionContext {
            schema_version: SCHEMA_VERSION.to_string(),
            session: self.session,
            harness: None,
            token: None,
            status: ContextStatus::NotResumable,
            context_tokens: None,
            reason: Some(reason),
        }
    }

    /// `not-resumable` for a record whose conversation cannot be continued.
    fn recorded(self, record: &SessionRecord, reason: String) -> SessionContext {
        SessionContext {
            harness: Some(record.harness.to_string()),
            token: Some(record.token.clone()),
            ..self.unrecorded(reason)
        }
    }
}

/// A conversation that is there, and its size or why it cannot be read.
struct Conversation {
    size: Result<u64, String>,
}

fn read_conversation(path: &Path, reading: fn(&str) -> Result<u64, String>) -> Conversation {
    Conversation {
        size: std::fs::read(path)
            .map_err(|err| format!("{} could not be read: {err}", path.display()))
            .and_then(|bytes| reading(&String::from_utf8_lossy(&bytes))),
    }
}

/// Claude Code's config directory for this identity: its `CLAUDE_CONFIG_DIR`
/// (relative to `cwd`), else `~/.claude`.
fn claude_config_dir(env: &EnvView<'_>, cwd: &Path) -> Option<PathBuf> {
    let user = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
    let dir = env
        .get(CLAUDE_IDENTITY_ENV)
        .map(PathBuf::from)
        .or_else(|| {
            env.get(user)
                .map(|home| PathBuf::from(home).join(".claude"))
        })?;
    Some(if dir.is_relative() {
        cwd.join(dir)
    } else {
        dir
    })
}

/// The spellings of `cwd` a harness process started in it may report as its
/// working directory, most likely first. Its `run` spawns the harness in `cwd`
/// as named — the spelling the session store is keyed by — and the harness
/// files its conversation under what the operating system then reports: on
/// unix `getcwd`, which resolves symlinks, so the resolved spelling first and
/// the named one after it; on Windows `GetCurrentDirectory`, which reports the
/// directory as it was set (an 8.3 short name stays short), so the named
/// spelling alone. Windows' `canonicalize` is no such spelling: it expands
/// short names and adds a `\\?\` verbatim prefix no harness ever reports.
///
/// Public so a caller that plants or predicts a conversation (a test
/// fixture, a sibling tool) derives its directory from the spelling this
/// reader looks under, rather than from a `canonicalize` that disagrees with
/// it on Windows.
#[must_use]
pub fn harness_cwd_spellings(cwd: &Path) -> Vec<PathBuf> {
    let absolute = std::path::absolute(cwd).unwrap_or_else(|_| cwd.to_path_buf());
    let mut spellings = Vec::new();
    if cfg!(unix) {
        if let Ok(resolved) = std::fs::canonicalize(&absolute) {
            spellings.push(resolved);
        }
    }
    if !spellings.contains(&absolute) {
        spellings.push(absolute);
    }
    spellings
}

/// The project directories Claude Code may have filed `cwd`'s transcripts
/// under, most likely first, one per [`harness_cwd_spellings`] spelling.
fn claude_project_dirs(projects: &Path, cwd: &Path) -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    for spelling in harness_cwd_spellings(cwd) {
        let name = context::claude_project_dir_name(&spelling.display().to_string());
        if name.len() > CLAUDE_PROJECT_DIR_MAX {
            // Cut and hashed: the prefix is all that can be predicted.
            let prefix = format!("{}-", &name[..CLAUDE_PROJECT_DIR_MAX]);
            if let Ok(entries) = std::fs::read_dir(projects) {
                dirs.extend(
                    entries
                        .flatten()
                        .filter(|e| e.file_name().to_string_lossy().starts_with(&prefix))
                        .map(|e| e.path()),
                );
            }
        }
        dirs.push(projects.join(name));
    }
    dirs
}

fn claude_conversation(
    record: &SessionRecord,
    env: &[(String, String)],
    env_remove: &[String],
    cwd: &Path,
) -> Result<Conversation, String> {
    let view = EnvView::new(env, env_remove);
    let config_dir = claude_config_dir(&view, cwd).ok_or_else(|| {
        format!("no Claude Code config directory: neither {CLAUDE_IDENTITY_ENV} nor a home directory is set")
    })?;
    let projects = config_dir.join("projects");
    let file = format!("{}.jsonl", record.token);
    let dirs = claude_project_dirs(&projects, cwd);
    match dirs.iter().map(|dir| dir.join(&file)).find(|p| p.is_file()) {
        Some(transcript) => Ok(read_conversation(
            &transcript,
            context::claude_context_tokens,
        )),
        None => Err(format!(
            "claude-code's transcript of session `{}` is gone: {} does not exist",
            record.token,
            dirs.iter()
                .map(|dir| dir.join(&file).display().to_string())
                .collect::<Vec<_>>()
                .join(" nor ")
        )),
    }
}

fn codex_conversation(
    record: &SessionRecord,
    billing: Option<crate::domain::config::Billing>,
    env: &[(String, String)],
    env_remove: &[String],
    cwd: &Path,
) -> Result<Conversation, String> {
    let home = crate::io::billing::codex_api_key_identity(billing, env, env_remove)
        .map_err(|error| format!("cannot locate the Codex API-key identity: {error}"))?
        .or_else(|| codex_home(env, env_remove, Some(cwd)))
        .ok_or("no codex home: neither CODEX_HOME nor a home directory is set")?;
    match find_codex_rollout(&home, &record.token) {
        Some(rollout) => Ok(read_conversation(&rollout, context::codex_context_tokens)),
        None => Err(format!(
            "codex's rollout of thread `{}` is gone: no rollout-*-{}.jsonl under {}",
            record.token,
            record.token,
            home.join("sessions").display()
        )),
    }
}
