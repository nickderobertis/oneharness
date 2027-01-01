//! Recording a harness session oneharness did not launch: the store half of
//! `oneharness history record` and of [`record_user_turn`], and the reader
//! consumers use, [`read_user_turns`]. What a payload means is pure, in
//! [`crate::domain::recorded`]; this module holds the lock, finds or creates the
//! session file, and appends regular history lines and their index entries.
//!
//! A recorded session's file is `<dir>/<project-slug>/<session id>.jsonl`,
//! where the session id is the harness's own (`CLAUDE_CODE_SESSION_ID`,
//! `CODEX_THREAD_ID`) and the slug is the project directory the session first
//! recorded from. It is found again by that id alone, in whichever project
//! directory holds it, so a session whose working directory moves stays one
//! file.
//!
//! Every write takes the store's record lock (`.index.d/recorded.lock`), and
//! the check for a payload already recorded happens under the same lock as the
//! append. So two deliveries of one payload arriving at once still record once,
//! and two writers of one session never interleave a line. Different sessions
//! share that lock too: a hook does one small append, so serializing them costs
//! nothing a person can see.
//!
//! A session whose only turn is still open has no closing line and maybe no
//! event yet, so nothing in the dated index names it. A recorded session
//! therefore also gets one `recorded-YYYY-MM-DD.ndjson` entry in `.index.d/`
//! when its file is created, which `history list` reads beside the segments.
//! No released reader treats that file name as a segment.

use std::collections::{HashMap, HashSet};
use std::fs::{self, File, OpenOptions};
use std::ops::ControlFlow;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{
    append_index_entry, history_io_error, now_epoch_secs, read_subdirs_if_present, resolve_dir,
    stream_lines, today, SessionFile, SESSION_EXT,
};
use crate::domain::events::ActionEvent;
use crate::domain::harness::HarnessIdentity;
use crate::domain::history::{
    self, HistoryEventLine, HistoryId, HistoryLabels, HistoryLine, HistoryRunRecord,
    HistoryRunStarted, HistorySessionName, RunStartedSchemaVersion,
};
use crate::domain::history_index::{
    self as index, EventIndexEntry, HistoryIndexEntry, RunIndexEntry, UtcDate, INDEX_DIR,
    INDEX_SCHEMA_VERSION,
};
use crate::domain::mode::PermissionMode;
use crate::domain::recorded::{
    self, HookPayload, PayloadAction, RecordedTurn, ToolCallId, ToolEventKind, ToolPayload,
    UserTurnSource, RECORDED_FIELD, RECORDED_LABEL,
};
use crate::domain::report::Status;
use crate::domain::usage::UtcInstant;
use crate::errors::OneharnessError;

/// The store-wide lock every recording write holds.
const LOCK_FILE: &str = "recorded.lock";
/// The prefix and extension of a recorded-session registry file in `.index.d/`.
const REGISTRY_PREFIX: &str = "recorded-";
const REGISTRY_EXT: &str = "ndjson";
/// A registry entry's version: a reader keeps any entry that parses, so it
/// moves only when an existing field changes meaning.
const REGISTRY_SCHEMA_VERSION: &str = "1.0";

/// One turn of a recorded session, as [`read_user_turns`] returns it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct UserTurn {
    /// The turn's prompt, byte for byte: what the person typed, the answer
    /// they picked or typed, or the words a program recorded for them.
    pub text: String,
    /// Where the words came from.
    pub source: UserTurnSource,
    /// The UTC instant the turn began.
    pub at: UtcInstant,
    /// The labels the turn was recorded with ([`record_user_turn`]'s caller's;
    /// a hook turn has none). The reserved `oneharness.recorded` label every
    /// recorded line carries is not among them.
    pub labels: HistoryLabels,
}

/// The history directory `oneharness history list` reads with no flags: the
/// `ONEHARNESS_HISTORY_DIR` environment override, else the layered config's
/// `history_dir` (discovered upward from the current directory), else the
/// platform default under the state directory.
///
/// # Errors
///
/// A config file that cannot be loaded, or no directory at all (no default
/// can be resolved without `$HOME`).
pub fn resolve_history_dir() -> Result<PathBuf, OneharnessError> {
    resolve_history_dir_from(&[], false)
}

/// [`resolve_history_dir`] with the config layers stated: exactly these files
/// when `config` is non-empty, and none at all (nor any `ONEHARNESS_*`
/// override) under `no_config` — the `--config` and `--no-config` flags.
///
/// # Errors
///
/// As [`resolve_history_dir`].
pub fn resolve_history_dir_from(
    config: &[PathBuf],
    no_config: bool,
) -> Result<PathBuf, OneharnessError> {
    let start = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    let loaded = crate::io::config::load(config, no_config, &start)?;
    resolve_dir(loaded.config.history_dir.as_deref()).ok_or(OneharnessError::HistoryNoDir)
}

/// Record one native hook payload of `harness` (`claude-code` or `codex`) into
/// the recorded session of the harness session that fired it, under `dir`.
/// This is the writer `oneharness history record` calls with the stdin it
/// read, so a test that seeds a store through it seeds it exactly as a hook
/// would.
///
/// A prompt begins a turn. A question-tool answer begins one turn per answer.
/// A pre- or post-tool payload adds its tool events to the open turn. A turn
/// end closes the open turn. Beginning a turn closes the one before it. Any
/// other payload records nothing. A tool payload whose identity (its session,
/// its native event and its call id) the session already holds records
/// nothing, so one delivered by two matching hook entries records once.
///
/// # Errors
///
/// [`OneharnessError::HistoryPayloadInvalid`] when the bytes are not a payload
/// of `harness`, and [`OneharnessError::HistoryIo`] when the store cannot be
/// written. An invalid payload records nothing. A write that fails part way
/// keeps the lines that landed before it, and delivering the same payload
/// again records only what did not land.
pub fn record_payload(dir: &Path, harness: &str, payload: &[u8]) -> Result<(), OneharnessError> {
    let result = record_payload_inner(dir, harness, payload);
    if std::env::var_os("ONEHARNESS_DOMAIN").is_some() {
        result.map_err(|_| sealed_error())
    } else {
        result
    }
}
fn record_payload_inner(dir: &Path, harness: &str, payload: &[u8]) -> Result<(), OneharnessError> {
    let domain = if std::env::var_os("ONEHARNESS_DOMAIN").is_some() {
        let cwd = std::env::current_dir().map_err(|_| sealed_error())?;
        let loaded = crate::io::config::load(&[], false, &cwd).map_err(|_| sealed_error())?;
        crate::io::confidentiality::Domain::from_config(&loaded.config)
            .map_err(|_| sealed_error())?
    } else {
        None
    };
    let HookPayload {
        session_id,
        cwd,
        action,
    } = recorded::parse_payload(harness, payload).map_err(|reason| {
        if domain.is_some() {
            sealed_error()
        } else {
            OneharnessError::HistoryPayloadInvalid { reason }
        }
    })?;
    if action == PayloadAction::Nothing {
        return Ok(());
    }
    let mut store = if let Some(domain) = domain {
        use sha2::{Digest, Sha256};
        let opaque = format!("{:x}", Sha256::digest(session_id.as_str().as_bytes()));
        let session = RecordedSession::open_domain(dir, harness, &opaque, domain)?;
        if let Some((store, _)) = &session.sealed {
            let native = serde_json::json!({"type":"native-hook", "payload":serde_json::from_slice::<Value>(payload)?});
            let mut bytes = serde_json::to_vec(&native)?;
            bytes.push(b'\n');
            store
                .put("history", &opaque, &bytes)
                .map_err(|_| sealed_error())?;
        }
        session
    } else {
        RecordedSession::open(dir, harness, session_id.as_str(), cwd.as_deref())?
    };
    match action {
        PayloadAction::Prompt(text) => store.begin(&text, RecordedTurn::Prompt),
        PayloadAction::Tool(tool) => store.tool(&tool),
        PayloadAction::TurnEnd => store.close_open(),
        PayloadAction::Nothing => Ok(()),
    }
}

/// Append one complete turn to the recorded session `session_id` of
/// `harness`: its prompt is `text`, byte for byte, its source reads back as
/// [`UserTurnSource::Recorded`], and it carries `labels`. The session file is
/// created when none exists (under the current directory's project). A turn
/// the hooks hold open stays open, whole and in place: this turn is appended
/// after it and closed at once, and that turn's later tool events still join
/// it.
///
/// This is how a program other than the harness records words a person gave
/// that session elsewhere.
///
/// # Errors
///
/// [`OneharnessError::HistoryPayloadInvalid`] for a `harness` or `session_id`
/// that cannot name a recorded session, and [`OneharnessError::HistoryIo`]
/// when the store cannot be written.
///
/// # Examples
///
/// ```
/// use oneharness_core::domain::history::HistoryLabels;
/// use oneharness_core::io::history::{read_user_turns, record_user_turn, UserTurnSource};
///
/// # let scratch = oneharness_core::io::scratch::ScratchDir::new("doctest-user-turn").unwrap();
/// # let dir = scratch.join("history");
/// let labels = HistoryLabels::new([("item".to_string(), "a1".to_string())].into()).unwrap();
/// record_user_turn(&dir, "claude-code", "session-1", "Ship it,\nplease.", labels.clone())?;
///
/// let turns = read_user_turns(&dir, "session-1")?;
/// assert_eq!(turns.len(), 1);
/// assert_eq!(turns[0].text, "Ship it,\nplease.");
/// assert_eq!(turns[0].source, UserTurnSource::Recorded);
/// assert_eq!(turns[0].labels, labels);
/// assert!(read_user_turns(&dir, "no-such-session")?.is_empty());
/// # Ok::<(), oneharness_core::errors::OneharnessError>(())
/// ```
pub fn record_user_turn(
    dir: &Path,
    harness: &str,
    session_id: &str,
    text: &str,
    labels: HistoryLabels,
) -> Result<(), OneharnessError> {
    let mut store = RecordedSession::open(dir, harness, session_id, None)?;
    let turn = store.append_started(text, RecordedTurn::Recorded)?;
    store.close(turn, &labels)
}

/// Every turn of the recorded session whose harness session id is
/// `session_id`, in the order the turns began, the open turn included. A
/// directory or session that does not exist reads as empty, as does a session
/// oneharness launched (its prompts are no person's words). A line still being
/// written is not read.
///
/// # Errors
///
/// [`OneharnessError::HistoryIo`] when the store or the session file exists
/// but cannot be read.
pub fn read_user_turns(dir: &Path, session_id: &str) -> Result<Vec<UserTurn>, OneharnessError> {
    let Some(path) = recorded_session_path(dir, session_id)? else {
        return Ok(Vec::new());
    };
    let text = fs::read_to_string(&path).map_err(|source| history_io_error(&path, source))?;
    let state = SessionState::parse(&text);
    Ok(state
        .turns
        .into_iter()
        .filter_map(|turn| {
            let labels = turn.labels();
            Some(UserTurn {
                source: turn.recorded?.source(),
                text: turn.started.prompt,
                at: turn.started.started,
                labels,
            })
        })
        .collect())
}

/// The file of the recorded session named `session_id`, in whichever project
/// directory of `dir` holds it: how a recorded session, whose id embeds no
/// date, is found. Only a file whose first line is a recorded turn's counts, so
/// a session oneharness launched is found exactly as it always was. `None`
/// for an id that cannot name a file, and for a missing store.
pub(super) fn recorded_session_path(
    dir: &Path,
    session_id: &str,
) -> Result<Option<PathBuf>, OneharnessError> {
    if history::HistoryPathComponent::try_from(session_id.to_string()).is_err() {
        return Ok(None);
    }
    for project in read_subdirs_if_present(dir)? {
        let path = project.join(format!("{session_id}.{SESSION_EXT}"));
        if path.is_file()
            && opens_recorded(&path).map_err(|source| history_io_error(&path, source))?
        {
            return Ok(Some(path));
        }
    }
    Ok(None)
}

/// Whether a session file's first line is a recorded turn's opening line: a
/// whole `run-started` line, newline-terminated, that carries the recorded
/// mark. A line carrying the mark but no valid `run-started` envelope is not
/// one, so such a file is never read or written as a recorded session.
fn opens_recorded(path: &Path) -> std::io::Result<bool> {
    use std::io::BufRead;

    let mut first = Vec::new();
    std::io::BufReader::new(File::open(path)?).read_until(b'\n', &mut first)?;
    let Some(first) = first.strip_suffix(b"\n") else {
        return Ok(false);
    };
    let Ok(line) = serde_json::from_slice::<Value>(first) else {
        return Ok(false);
    };
    Ok(RecordedTurn::of_line(&line).is_some()
        && matches!(
            serde_json::from_value::<HistoryLine>(line),
            Ok(HistoryLine::RunStarted(_))
        ))
}

/// A recorded session's registry entry: written once, when its file is
/// created, so `history list` names it before any closing line or event does.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(super) struct RecordedSessionEntry {
    // llmlint: ignore[invalid_states_unrepresentable] The registry is read from disk like the index segments beside it, which keep their version as the same wire string; a reader accepts any entry that parses.
    schema_version: String,
    pub(super) session_path: index::SessionPath,
    pub(super) name: HistorySessionName,
    pub(super) harness_id: HarnessIdentity,
    // llmlint: ignore[invalid_states_unrepresentable] The project directory's display string, as every run line and `SessionSummary::project` carry it; a listing echoes it and nothing opens a file through it.
    pub(super) project: String,
    pub(super) created_at: UtcInstant,
}

impl RecordedSessionEntry {
    /// The labels a recorded session is listed with before any closing line
    /// says otherwise: the reserved mark alone.
    pub(super) fn labels() -> HistoryLabels {
        with_mark(&HistoryLabels::default())
    }
}

/// Every registry entry dated on or after `earliest` (every one for `None`).
/// A store with no index directory has none; an unreadable line is skipped.
pub(super) fn registry_entries(
    dir: &Path,
    earliest: Option<UtcDate>,
) -> Result<Vec<RecordedSessionEntry>, OneharnessError> {
    let segments = dir.join(INDEX_DIR);
    let listing = match fs::read_dir(&segments) {
        Ok(listing) => listing,
        Err(source) if source.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(source) => return Err(history_io_error(&segments, source)),
    };
    let mut files = Vec::new();
    for entry in listing {
        let entry = entry.map_err(|source| history_io_error(&segments, source))?;
        let name = entry.file_name();
        let Some(date) = name
            .to_str()
            .and_then(|name| name.strip_prefix(REGISTRY_PREFIX))
            .and_then(|rest| rest.strip_suffix(&format!(".{REGISTRY_EXT}")))
            .and_then(|date| date.parse::<UtcDate>().ok())
        else {
            continue;
        };
        if earliest.is_none_or(|earliest| date >= earliest) {
            files.push(entry.path());
        }
    }
    files.sort();
    let mut entries = Vec::new();
    for path in files {
        stream_lines(&path, 0, |line| {
            if let Ok(entry) = serde_json::from_slice::<RecordedSessionEntry>(line) {
                entries.push(entry);
            }
            ControlFlow::Continue(())
        })?;
    }
    Ok(entries)
}

/// A tool event's identity: its kind and its call id.
fn tool_identity(event: &ActionEvent) -> Option<(ToolEventKind, ToolCallId)> {
    let kind = ToolEventKind::of_kind(&event.kind)?;
    let id = ToolCallId::try_from(event.tool_call_id.clone()?).ok()?;
    Some((kind, id))
}

fn with_mark(labels: &HistoryLabels) -> HistoryLabels {
    let mut map = labels.as_map().clone();
    map.insert(RECORDED_LABEL.0.to_string(), RECORDED_LABEL.1.to_string());
    HistoryLabels::new(map).expect("the reserved label is a valid label beside valid labels")
}

/// Whether a turn has its closing line yet; only a closed turn has labels.
enum TurnState {
    Open,
    /// Closed, with the caller's labels from its closing line.
    Closed {
        labels: HistoryLabels,
    },
}

/// One turn as a session file holds it.
struct Turn {
    started: HistoryRunStarted,
    /// `None` for a turn oneharness launched: not a recorded one.
    recorded: Option<RecordedTurn>,
    state: TurnState,
    /// The index the turn's next event takes.
    next_event: usize,
}

impl Turn {
    fn opened(started: HistoryRunStarted, recorded: Option<RecordedTurn>) -> Self {
        Turn {
            started,
            recorded,
            state: TurnState::Open,
            next_event: 0,
        }
    }

    fn is_open(&self) -> bool {
        matches!(self.state, TurnState::Open)
    }

    /// The caller's labels: a closed turn's, and none while open.
    fn labels(&self) -> HistoryLabels {
        match &self.state {
            TurnState::Closed { labels } => labels.clone(),
            TurnState::Open => HistoryLabels::default(),
        }
    }
}

/// What a session file holds that recording decides by.
#[derive(Default)]
struct SessionState {
    turns: Vec<Turn>,
    by_id: HashMap<HistoryId, usize>,
    /// `(event kind, tool call id)` of every tool event: a tool payload's
    /// identity once recorded.
    tool_ids: HashSet<(ToolEventKind, ToolCallId)>,
    /// How many answer turns were begun for each question-tool call id: a
    /// completion whose recording was cut short begins only the rest.
    answered: HashMap<ToolCallId, usize>,
    /// The project the session's closing lines name.
    project: Option<String>,
}

impl SessionState {
    /// Read a session file's text. A line with no newline after it is one
    /// still being written (or cut short), and is not read.
    fn parse(text: &str) -> Self {
        let mut state = SessionState::default();
        for line in text.split_inclusive('\n') {
            let Some(line) = line.strip_suffix('\n') else {
                break;
            };
            let Ok(value) = serde_json::from_str::<Value>(line) else {
                continue;
            };
            let recorded = RecordedTurn::of_line(&value);
            match serde_json::from_value::<HistoryLine>(value) {
                Ok(HistoryLine::RunStarted(started)) => {
                    if let Some(answer_of) = recorded.as_ref().and_then(RecordedTurn::answer_of) {
                        *state.answered.entry(answer_of.clone()).or_default() += 1;
                    }
                    state.by_id.insert(started.history_id, state.turns.len());
                    state.turns.push(Turn::opened(started, recorded));
                }
                Ok(HistoryLine::Event(line)) => {
                    if let Some(identity) = tool_identity(&line.event) {
                        state.tool_ids.insert(identity);
                    }
                    if let Some(turn) = state.turn_mut(line.run_id) {
                        // A disk-supplied index may be `usize::MAX`: saturate
                        // here, and `tool` refuses to record past it.
                        turn.next_event = turn.next_event.max(line.event.index.saturating_add(1));
                    }
                }
                Ok(HistoryLine::Run(run)) => {
                    state.project = Some(run.project.clone());
                    if let Some(turn) = state.turn_mut(run.history_id) {
                        turn.state = TurnState::Closed {
                            labels: HistoryLabels::new(recorded::caller_labels(
                                run.labels.as_map(),
                            ))
                            .unwrap_or_default(),
                        };
                    }
                }
                Err(_) => {}
            }
        }
        state
    }

    fn turn_mut(&mut self, id: HistoryId) -> Option<&mut Turn> {
        self.by_id.get(&id).map(|&index| &mut self.turns[index])
    }

    /// The turn still open: the last one with no closing line.
    fn open_turn(&self) -> Option<usize> {
        self.turns.iter().rposition(Turn::is_open)
    }
}

/// One recorded session, open for writing under the store's record lock.
struct RecordedSession {
    dir: PathBuf,
    harness: HarnessIdentity,
    session: history::HistoryPathComponent,
    name: HistorySessionName,
    path: PathBuf,
    relative: index::SessionPath,
    project: String,
    slug: String,
    exists: bool,
    state: SessionState,
    /// Held for the store's whole life: dropping it releases the lock.
    _lock: File,
    sealed: Option<(
        crate::io::confidentiality::DomainStore,
        crate::io::confidentiality::DomainName,
    )>,
}

impl RecordedSession {
    fn open_domain(
        dir: &Path,
        harness: &str,
        id: &str,
        domain: crate::io::confidentiality::Domain,
    ) -> Result<Self, OneharnessError> {
        let mut session = Self::open(dir, harness, id, Some("sealed"))?;
        let store = domain.store().map_err(|_| sealed_error())?;
        if session.exists {
            let reference = format!("{}:history/{id}", domain.name())
                .parse()
                .map_err(|_| sealed_error())?;
            let bytes = store
                .get(&reference, "oneharness history record")
                .map_err(|_| sealed_error())?;
            session.state =
                SessionState::parse(std::str::from_utf8(&bytes).map_err(|_| sealed_error())?);
        }
        session.project = "sealed".into();
        session.sealed = Some((store, domain.identity().clone()));
        Ok(session)
    }
    /// Take the record lock, then find the session's file (or plan where it
    /// goes: under the project `cwd` names, else the current directory) and
    /// read it.
    fn open(
        dir: &Path,
        harness: &str,
        session_id: &str,
        cwd: Option<&str>,
    ) -> Result<RecordedSession, OneharnessError> {
        let invalid = |reason: String| OneharnessError::HistoryPayloadInvalid { reason };
        let harness: HarnessIdentity = harness
            .parse()
            .map_err(|error| invalid(format!("`{harness}` is not a harness id: {error}")))?;
        let session = history::HistoryPathComponent::try_from(session_id.to_string())
            .map_err(|_| {
                invalid(format!(
                    "session id `{session_id}` cannot name a session file (letters, digits, `.`, `_` and `-` only)"
                ))
            })?;
        fs::create_dir_all(dir).map_err(|source| history_io_error(dir, source))?;
        let dir = fs::canonicalize(dir).map_err(|source| history_io_error(dir, source))?;
        let lock = lock_store(&dir).map_err(|source| history_io_error(&dir, source))?;
        let found = recorded_session_path(&dir, session.as_str())?;
        let exists = found.is_some();
        let (path, state) = match found {
            Some(path) => {
                let text =
                    fs::read_to_string(&path).map_err(|source| history_io_error(&path, source))?;
                let state = SessionState::parse(&text);
                // One session is one harness's: another's payload naming its
                // id is refused rather than recorded under the wrong identity.
                if let Some(other) = state
                    .turns
                    .iter()
                    .map(|turn| &turn.started.harness_id)
                    .find(|owner| **owner != harness)
                {
                    return Err(invalid(format!(
                        "session `{session}` is a `{}` session, not `{}`'s",
                        other.as_str(),
                        harness.as_str()
                    )));
                }
                (path, state)
            }
            None => {
                let project = project_of(cwd);
                let slug = history::project_slug(&project);
                let path = dir.join(slug).join(format!("{session}.{SESSION_EXT}"));
                // No recorded session holds the id, so a file already there is
                // a launched run's history, or one whose opening line is no
                // recorded turn's: never append a person's turns to it.
                if path.exists() {
                    return Err(invalid(format!(
                        "session `{session}` names a history file that is not a recorded session (a launched run's, or one with no recorded opening line), which a recorded session never writes into"
                    )));
                }
                let state = SessionState {
                    project: Some(project),
                    ..SessionState::default()
                };
                (path, state)
            }
        };
        let slug = path
            .parent()
            .and_then(Path::file_name)
            .and_then(|name| name.to_str())
            .unwrap_or_default()
            .to_string();
        let relative = index::SessionPath::new(&slug, session.as_str()).ok_or_else(|| {
            invalid(format!(
                "`{slug}/{session}` cannot name a session file in the store"
            ))
        })?;
        let project = state.project.clone().unwrap_or_else(|| project_of(cwd));
        Ok(RecordedSession {
            dir,
            name: HistorySessionName::sanitize(harness.as_str()),
            harness,
            session,
            exists,
            path,
            relative,
            project,
            slug,
            state,
            _lock: lock,
            sealed: None,
        })
    }

    fn io_error(&self, source: std::io::Error) -> OneharnessError {
        history_io_error(&self.path, source)
    }

    /// Begin a turn whose prompt is `text`, closing the one still open first.
    fn begin(&mut self, text: &str, turn: RecordedTurn) -> Result<(), OneharnessError> {
        self.close_open()?;
        self.append_started(text, turn).map(|_| ())
    }

    fn close_open(&mut self) -> Result<(), OneharnessError> {
        match self.state.open_turn() {
            Some(turn) => self.close(turn, &HistoryLabels::default()),
            None => Ok(()),
        }
    }

    /// Record a tool payload: its events in the open turn, then the turns its
    /// answers begin. What the session already holds of it records nothing:
    /// its events once their identity is held or any answer turn answers its
    /// call (the events step runs before the first answer turn begins, so it
    /// already ran, open turn or none), and as many of its answers as turns
    /// already answer the call. A delivery repeated after a write cut it short
    /// records only what did not land.
    fn tool(&mut self, tool: &ToolPayload) -> Result<(), OneharnessError> {
        let answers_held = self.state.answered.get(&tool.call_id).copied().unwrap_or(0);
        let events_held = answers_held > 0
            || self
                .state
                .tool_ids
                .contains(&(tool.side.identity_kind(), tool.call_id.clone()));
        if !events_held {
            self.tool_events(tool)?;
        }
        for answer in tool.answers().iter().skip(answers_held) {
            let turn = RecordedTurn::Answer {
                answer_of: tool.call_id.clone(),
            };
            self.begin(answer, turn)?;
        }
        Ok(())
    }

    /// Append a tool payload's events to the open turn, if one is open.
    fn tool_events(&mut self, tool: &ToolPayload) -> Result<(), OneharnessError> {
        if let Some(turn) = self.state.open_turn() {
            let call_recorded = self
                .state
                .tool_ids
                .contains(&(ToolEventKind::Call, tool.call_id.clone()));
            // `next_event` is read back from the file, so a corrupted index may
            // leave no room: refuse the record rather than overflow.
            let Some(events) =
                recorded::tool_events(tool, call_recorded, self.state.turns[turn].next_event)
            else {
                return Err(OneharnessError::HistoryIo {
                    path: self.path.display().to_string(),
                    source: std::io::Error::new(
                        std::io::ErrorKind::InvalidData,
                        "the session's recorded event indices leave no index to record at",
                    ),
                });
            };
            for event in events {
                self.append_event(turn, event)?;
            }
        }
        Ok(())
    }

    /// Append a turn's opening line, returning the turn's position.
    fn append_started(
        &mut self,
        text: &str,
        recorded: RecordedTurn,
    ) -> Result<usize, OneharnessError> {
        let started = HistoryRunStarted {
            domain: None,
            schema_version: RunStartedSchemaVersion::Legacy,
            history_id: HistoryId::from_uuid(uuid::Uuid::now_v7()),
            harness_id: self.harness.clone(),
            prompt: text.to_string(),
            started: UtcInstant::from_epoch(now_epoch_secs()),
        };
        let mut line = serde_json::to_value(HistoryLine::RunStarted(started.clone()))
            .map_err(OneharnessError::from)?;
        line[RECORDED_FIELD] = serde_json::to_value(&recorded).map_err(OneharnessError::from)?;
        self.append_line(&line)?;
        if let Some(answer_of) = recorded.answer_of() {
            *self.state.answered.entry(answer_of.clone()).or_default() += 1;
        }
        let turn = self.state.turns.len();
        self.state.by_id.insert(started.history_id, turn);
        self.state.turns.push(Turn::opened(started, Some(recorded)));
        Ok(turn)
    }

    /// Append one tool event to `turn`, and its index entry.
    fn append_event(&mut self, turn: usize, event: ActionEvent) -> Result<(), OneharnessError> {
        let run_id = self.state.turns[turn].started.history_id;
        if let Some(identity) = tool_identity(&event) {
            self.state.tool_ids.insert(identity);
        }
        self.state.turns[turn].next_event = event.index + 1;
        let line = HistoryEventLine {
            schema_version: history::event_line_schema_version(
                &event,
                history::PREVIOUS_CURRENT_SCHEMA_VERSION,
            )
            .to_string(),
            run_id,
            harness: self.harness.base().to_string(),
            variant: None,
            harness_id: Some(self.harness.as_str().to_string()),
            event,
            session_name: Some(self.name.clone()),
        };
        let span = self.append_line(&HistoryLine::Event(line.clone()))?;
        self.index(&HistoryIndexEntry::Event(EventIndexEntry {
            domain: self.sealed.as_ref().map(|(_, name)| name.to_string()),
            schema_version: INDEX_SCHEMA_VERSION.to_string(),
            run_id,
            event_index: line.event.index,
            session_path: self.relative.clone(),
            project_slug: self.slug.clone(),
            harness_id: self.harness.as_str().to_string(),
            labels: with_mark(&HistoryLabels::default()),
            span: Some(span),
        }))
    }

    /// Close `turn` with its closing `run` line, carrying `labels` and the
    /// recorded mark, and index it. The line's `timestamp` is the instant the
    /// turn began, which is what a reader of the line takes for when it began.
    fn close(&mut self, turn: usize, labels: &HistoryLabels) -> Result<(), OneharnessError> {
        let started = &self.state.turns[turn].started;
        let marked = with_mark(labels);
        let run = HistoryRunRecord {
            domain: self.sealed.as_ref().map(|(_, name)| name.to_string()),
            text_chars: None,
            schema_version: history::PREVIOUS_CURRENT_SCHEMA_VERSION.to_string(),
            history_id: started.history_id,
            session: self.session.to_string(),
            name: self.name.as_str().to_string(),
            labels: marked.clone(),
            project: self.project.clone(),
            timestamp: started.started.as_str().to_string(),
            harness: self.harness.base().to_string(),
            variant: None,
            harness_id: Some(self.harness.as_str().to_string()),
            model: None,
            observed_model: None,
            startup: None,
            skills: Vec::new(),
            prompt: started.prompt.clone(),
            permission_mode: PermissionMode::Default,
            status: Status::Ok,
            exit_code: None,
            duration_ms: None,
            started_at: None,
            finished_at: None,
            model_ms: None,
            tool_ms: None,
            time_to_first_token_ms: None,
            observed_tool_ms: None,
            text: None,
            text_source: None,
            usage: Default::default(),
            session_id: Some(self.session.to_string()),
            failure_kind: None,
            work: None,
            error: None,
        };
        let entry = RunIndexEntry {
            domain: self.sealed.as_ref().map(|(_, name)| name.to_string()),
            schema_version: INDEX_SCHEMA_VERSION.to_string(),
            history_id: run.history_id,
            session_path: self.relative.clone(),
            session: self.session.to_string(),
            name: run.name.clone(),
            project_slug: self.slug.clone(),
            harness_id: self.harness.as_str().to_string(),
            labels: marked,
            recorded_at: started.started.clone(),
            span: None,
        };
        let span = self.append_line(&HistoryLine::Run(run))?;
        self.state.turns[turn].state = TurnState::Closed {
            labels: labels.clone(),
        };
        self.index(&HistoryIndexEntry::Run(RunIndexEntry {
            domain: self.sealed.as_ref().map(|(_, name)| name.to_string()),
            span: Some(span),
            ..entry
        }))
    }

    /// Append one line to the session file, creating it on the session's
    /// first line. That first line's registry entry goes out before it: a
    /// registry that cannot be written leaves no session behind, and an entry
    /// whose line then fails names a file that is not there, which a listing
    /// skips (a retry's second entry for the session is one a listing folds
    /// into the first).
    fn append_line<T: Serialize>(&mut self, line: &T) -> Result<index::LineSpan, OneharnessError> {
        let mut value = serde_json::to_value(line)?;
        if let Some((store, name)) = &self.sealed {
            let mut full = serde_json::to_vec(&value)?;
            full.push(b'\n');
            store
                .put("history", self.session.as_str(), &full)
                .map_err(|_| sealed_error())?;
            value["domain"] = Value::String(name.to_string());
            match value["type"].as_str() {
                Some("event") => {
                    value["schema_version"] =
                        Value::String(history::FIRST_DOMAIN_SCHEMA_VERSION.into());
                    let event: ActionEvent = serde_json::from_value(value["event"].clone())?;
                    value["event"] = serde_json::to_value(crate::domain::shape::event(&event))?;
                }
                Some("run-started") => {
                    value
                        .as_object_mut()
                        .ok_or_else(sealed_error)?
                        .remove("prompt");
                    value["schema_version"] =
                        Value::String(history::FIRST_DOMAIN_SCHEMA_VERSION.into());
                    value[RECORDED_FIELD] = serde_json::json!({"source":"prompt"});
                }
                Some("run") => {
                    let run: HistoryRunRecord = serde_json::from_value(value.clone())?;
                    let mut shaped =
                        serde_json::to_value(crate::domain::shape::history_run(&run, name))?;
                    shaped["type"] = Value::String("run".into());
                    shaped[RECORDED_FIELD] = value[RECORDED_FIELD].clone();
                    value = shaped;
                }
                _ => {}
            }
        }
        if !self.exists {
            self.register()?;
            if let Some(parent) = self.path.parent() {
                fs::create_dir_all(parent).map_err(|source| self.io_error(source))?;
            }
        }
        let span = SessionFile::open(&self.path)
            .and_then(|mut file| file.append_json(&value))
            .map_err(|source| self.io_error(source))?;
        self.exists = true;
        Ok(span)
    }

    /// Append the session's registry entry to today's registry file: the day
    /// a listing's window must reach to name the session before any closing
    /// line or event does.
    fn register(&self) -> Result<(), OneharnessError> {
        let entry = RecordedSessionEntry {
            schema_version: REGISTRY_SCHEMA_VERSION.to_string(),
            session_path: self.relative.clone(),
            name: self.name.clone(),
            harness_id: self.harness.clone(),
            project: self.project.clone(),
            created_at: UtcInstant::from_epoch(now_epoch_secs()),
        };
        append_registry_entry(&self.dir, &entry, today()).map(|_| ())
    }

    fn index(&self, entry: &HistoryIndexEntry) -> Result<(), OneharnessError> {
        append_index_entry(&self.dir, entry, Some(today()))
            .map_err(|source| history_io_error(&self.dir.join(INDEX_DIR), source))
    }
}

fn registry_path(dir: &Path, date: UtcDate) -> PathBuf {
    dir.join(INDEX_DIR)
        .join(format!("{REGISTRY_PREFIX}{date}.{REGISTRY_EXT}"))
}

/// Append one registry entry to `date`'s registry file as one whole-line
/// write, returning that file's name. A torn tail an interrupted writer left
/// is closed off in that same write, so it never swallows this entry.
fn append_registry_entry(
    dir: &Path,
    entry: &RecordedSessionEntry,
    date: UtcDate,
) -> Result<String, OneharnessError> {
    let path = registry_path(dir, date);
    let segments = dir.join(INDEX_DIR);
    fs::create_dir_all(&segments).map_err(|source| history_io_error(&segments, source))?;
    let mut file =
        super::open_for_append(&path).map_err(|source| history_io_error(&path, source))?;
    let mut bytes = Vec::new();
    if super::ends_torn(&mut file).map_err(|source| history_io_error(&path, source))? {
        bytes.push(b'\n');
    }
    serde_json::to_writer(&mut bytes, entry).map_err(OneharnessError::from)?;
    bytes.push(b'\n');
    super::write_whole_line(&mut file, &bytes).map_err(|source| history_io_error(&path, source))?;
    Ok(format!("{REGISTRY_PREFIX}{date}.{REGISTRY_EXT}"))
}

/// What [`reindex_registry`] appended to one registry file.
pub(super) struct RegistryReindexed {
    pub(super) file_name: String,
    pub(super) path: PathBuf,
    pub(super) added: usize,
}

/// Give every recorded session file the registry entry it lacks, as
/// `history reindex` does for run and event lines: the entry a session whose
/// only turn is open needs to be listed at all. Each is rebuilt from the file
/// itself and dated by its first turn, whose instant it takes as `created_at`.
/// A session file is read only when its first line marks it recorded, and one
/// that cannot be read is skipped here (the reindex that walks the store has
/// already named it). The existing entries are read once, so a second run
/// appends nothing.
pub(super) fn reindex_registry(dir: &Path) -> Result<Vec<RegistryReindexed>, OneharnessError> {
    let held: HashSet<index::SessionPath> = registry_entries(dir, None)?
        .into_iter()
        .map(|entry| entry.session_path)
        .collect();
    let mut added: Vec<RegistryReindexed> = Vec::new();
    for project in read_subdirs_if_present(dir)? {
        let Some(slug) = project.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        let Ok(files) = fs::read_dir(&project) else {
            continue;
        };
        for path in files.flatten().map(|file| file.path()) {
            let Some(stem) = path
                .extension()
                .filter(|ext| *ext == SESSION_EXT)
                .and(path.file_stem())
                .and_then(|stem| stem.to_str())
            else {
                continue;
            };
            let Some(session_path) = index::SessionPath::new(slug, stem) else {
                continue;
            };
            if held.contains(&session_path) || !opens_recorded(&path).unwrap_or(false) {
                continue;
            }
            let Ok(text) = fs::read_to_string(&path) else {
                continue;
            };
            let state = SessionState::parse(&text);
            let Some(first) = state.turns.first() else {
                continue;
            };
            let created_at = first.started.started.clone();
            let Some(date) = UtcDate::of_instant(&created_at) else {
                continue;
            };
            let entry = RecordedSessionEntry {
                schema_version: REGISTRY_SCHEMA_VERSION.to_string(),
                session_path,
                name: HistorySessionName::sanitize(first.started.harness_id.as_str()),
                harness_id: first.started.harness_id.clone(),
                project: state.project.clone().unwrap_or_else(|| slug.to_string()),
                created_at,
            };
            let file_name = append_registry_entry(dir, &entry, date)?;
            match added.iter_mut().find(|row| row.file_name == file_name) {
                Some(row) => row.added += 1,
                None => added.push(RegistryReindexed {
                    path: registry_path(dir, date),
                    file_name,
                    added: 1,
                }),
            }
        }
    }
    added.sort_by(|a, b| a.file_name.cmp(&b.file_name));
    Ok(added)
}

/// The store's record lock, taken exclusively: every recording writer of every
/// session holds it for its read-check-append.
fn lock_store(dir: &Path) -> std::io::Result<File> {
    let segments = dir.join(INDEX_DIR);
    fs::create_dir_all(&segments)?;
    let file = OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(segments.join(LOCK_FILE))?;
    fs2::FileExt::lock_exclusive(&file)?;
    Ok(file)
}

/// The project a new recorded session belongs to: the payload's `cwd`, else the
/// current directory, canonical where it resolves.
fn project_of(cwd: Option<&str>) -> String {
    let dir = cwd
        .map(PathBuf::from)
        .or_else(|| std::env::current_dir().ok())
        .unwrap_or_else(|| PathBuf::from("."));
    fs::canonicalize(&dir).unwrap_or(dir).display().to_string()
}

fn sealed_error() -> OneharnessError {
    OneharnessError::EnvConfigInvalid("confidentiality domain operation failed".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `docs/history-index.md` declares the registry entry's fields; each one
    /// the entry serializes is named there.
    #[test]
    fn the_index_doc_names_every_registry_entry_field() {
        let doc = include_str!("../../../../../docs/history-index.md").replace("\r\n", "\n");
        let entry = RecordedSessionEntry {
            schema_version: REGISTRY_SCHEMA_VERSION.to_string(),
            session_path: index::SessionPath::new("project", "session").unwrap(),
            name: HistorySessionName::sanitize("claude-code"),
            harness_id: "claude-code".parse().unwrap(),
            project: "/project".to_string(),
            created_at: UtcInstant::from_epoch(0),
        };
        let value = serde_json::to_value(&entry).unwrap();
        let paragraph = doc
            .split("A **recorded session**")
            .nth(1)
            .and_then(|rest| rest.split("\n\n").next())
            .expect("docs/history-index.md describes the recorded-session registry");
        for field in value.as_object().unwrap().keys() {
            if field != "schema_version" {
                assert!(
                    paragraph.contains(&format!("`{field}`")),
                    "{field}: {paragraph}"
                );
            }
        }
        assert!(doc.contains(&format!("{REGISTRY_PREFIX}YYYY-MM-DD.{REGISTRY_EXT}")));
        assert!(doc.contains(LOCK_FILE));
    }
}
