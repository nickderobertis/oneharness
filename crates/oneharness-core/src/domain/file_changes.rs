//! The `files_changed` event: what changed on disk under a turn's working
//! directory during one window of the turn, however it was changed. Pure: this
//! module holds the event's types and turns git's own output into them;
//! `io::file_changes` takes the snapshots.
//!
//! The event is an ordinary [`ActionEvent`] whose `kind` is [`KIND`]:
//! [`FilesChanged`] is its `input`, and its `output` is one unified diff in
//! git's format of the files whose content was kept, or `null` when none was.
//! `started_at` and `finished_at` are the window the change was seen in, from
//! the start of one snapshot to the end of the next, so neighbouring windows
//! overlap.

use std::collections::BinaryHeap;
use std::marker::PhantomData;

use onemessagebus::{Redactor, REDACTED};
use serde::{Deserialize, Serialize};

use crate::domain::events::ActionEvent;
use crate::domain::recorded::ToolCallId;
use crate::domain::report::RunInstant;

/// The [`ActionEvent::kind`] of a file-change event.
pub const KIND: &str = "files_changed";

/// The most files one event lists; `files_total` counts the rest.
pub const MAX_LISTED_FILES: usize = 200;

/// The most diff one event carries, in bytes.
pub const MAX_EVENT_DIFF_BYTES: usize = 256 * 1024;

/// The most diff one history session carries over all its events, in bytes.
/// File lists do not count toward it.
pub const MAX_SESSION_DIFF_BYTES: usize = 16 * 1024 * 1024;

/// Outside git, the most files a covered directory holds.
pub const MAX_UNTRACKED_FILES: usize = 1_000;

/// Outside git, the most bytes a covered directory holds.
pub const MAX_UNTRACKED_BYTES: u64 = 10 * 1000 * 1000;

/// A `files_changed` event's `input`: the summary, small whatever changed.
///
/// A change another process made in the same directory during the window cannot
/// be told from the agent's, so it is listed too.
// llmlint: ignore[invalid_states_unrepresentable] These fields side by side are the published event every consumer imports or reads as JSON, so `unavailable` cannot become an enum around the others. `FilesChanged::unavailable` is the one way oneharness makes a summary with a reason, and it lists and counts no file; `ChangeList::parse`, the one way it makes a summary with files, sets no reason.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FilesChanged {
    /// At most [`MAX_LISTED_FILES`] of the changed files.
    pub files: Vec<ChangedFile>,
    /// How many files changed, listed or not.
    pub files_total: u64,
    /// Lines added over every changed file, listed or not.
    pub added: u64,
    /// Lines removed over every changed file, listed or not.
    pub removed: u64,
    /// Every tool call open at some moment of the window: often several,
    /// sometimes none. Never a claim about which of them made the change.
    pub tool_call_ids: Vec<ToolCallId>,
    /// Why the window's changes could not be read, when they could not; `files`
    /// is then empty.
    pub unavailable: Option<Unavailable>,
}

/// The error returned when text is not a [`RelativePath`].
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("must be a `/`-separated path below the working directory, got {0:?}")]
pub struct RelativePathError(String);

/// The `/`-separated path of a file below the turn's working directory: never
/// absolute, and never leading out of it.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct RelativePath(String);

impl RelativePath {
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// This path with no credential in it.
    fn redacted(&self, redactor: &Redactor) -> Self {
        // A credential holding a separator can leave a path that is none.
        Self::try_from(redactor.redact(&self.0)).unwrap_or_else(|_| Self(REDACTED.to_string()))
    }
}

impl TryFrom<String> for RelativePath {
    type Error = RelativePathError;

    fn try_from(path: String) -> Result<Self, Self::Error> {
        // As the platform reads it too: Windows has drives and a second
        // separator, both ordinary characters of a name elsewhere.
        let below = std::path::Path::new(&path)
            .components()
            .all(|part| matches!(part, std::path::Component::Normal(_)));
        if !below || path.split('/').any(|part| matches!(part, "" | "." | "..")) {
            return Err(RelativePathError(path));
        }
        Ok(Self(path))
    }
}

impl From<RelativePath> for String {
    fn from(path: RelativePath) -> Self {
        path.0
    }
}

impl std::fmt::Display for RelativePath {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(f)
    }
}

/// One changed file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "ChangedFileJson", into = "ChangedFileJson")]
pub struct ChangedFile {
    pub path: RelativePath,
    pub status: FileStatus,
    /// `None` for a binary file.
    pub lines: Option<LineCounts>,
    /// Why the file's content is not in the event's diff, when it is not.
    pub omitted: Option<Omitted>,
}

/// How many lines of a text file changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LineCounts {
    pub added: u64,
    pub removed: u64,
}

/// A word a later release introduced, kept as it came. `Of` is the enum the word
/// is one of, and only reading JSON makes one, so it is never a word that enum
/// already has a variant for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LaterWord<Of> {
    word: String,
    of: PhantomData<Of>,
}

impl<Of> LaterWord<Of> {
    /// `word` must be none of `Of`'s own, which each caller has just matched.
    fn unmatched(word: String) -> Self {
        Self {
            word,
            of: PhantomData,
        }
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.word
    }
}

/// What happened to a file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FileStatus {
    Added,
    Modified,
    Deleted,
    Renamed {
        old_path: RelativePath,
    },
    /// A word a later release introduced, with the old path it may come with.
    Other {
        word: LaterWord<FileStatus>,
        old_path: Option<RelativePath>,
    },
}

impl FileStatus {
    #[must_use]
    pub fn as_str(&self) -> &str {
        match self {
            Self::Added => "added",
            Self::Modified => "modified",
            Self::Deleted => "deleted",
            Self::Renamed { .. } => "renamed",
            Self::Other { word, .. } => word.as_str(),
        }
    }

    /// The path the file had before, when it had another.
    #[must_use]
    pub fn old_path(&self) -> Option<&RelativePath> {
        match self {
            Self::Added | Self::Modified | Self::Deleted => None,
            Self::Renamed { old_path } => Some(old_path),
            Self::Other { old_path, .. } => old_path.as_ref(),
        }
    }
}

/// The error returned when JSON describes a file no change leaves.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ChangedFileError {
    #[error("a renamed file must have an `old_path`")]
    RenamedFromNowhere,
    #[error("a file that is {0} has no `old_path`")]
    OldPathWithoutRename(String),
    #[error("`added` and `removed` must both be numbers or both be null")]
    OneLineCount,
}

/// A [`ChangedFile`] as the event's JSON spells it.
#[derive(Serialize, Deserialize)]
struct ChangedFileJson {
    path: RelativePath,
    old_path: Option<RelativePath>,
    status: String,
    added: Option<u64>,
    removed: Option<u64>,
    omitted: Option<Omitted>,
}

impl From<ChangedFile> for ChangedFileJson {
    fn from(file: ChangedFile) -> Self {
        Self {
            path: file.path,
            old_path: file.status.old_path().cloned(),
            status: file.status.as_str().to_string(),
            added: file.lines.map(|lines| lines.added),
            removed: file.lines.map(|lines| lines.removed),
            omitted: file.omitted,
        }
    }
}

impl TryFrom<ChangedFileJson> for ChangedFile {
    type Error = ChangedFileError;

    fn try_from(json: ChangedFileJson) -> Result<Self, Self::Error> {
        let status = match (json.status.as_str(), json.old_path) {
            ("added", None) => FileStatus::Added,
            ("modified", None) => FileStatus::Modified,
            ("deleted", None) => FileStatus::Deleted,
            ("renamed", Some(old_path)) => FileStatus::Renamed { old_path },
            ("renamed", None) => return Err(ChangedFileError::RenamedFromNowhere),
            ("added" | "modified" | "deleted", Some(_)) => {
                return Err(ChangedFileError::OldPathWithoutRename(json.status));
            }
            (_, old_path) => FileStatus::Other {
                word: LaterWord::unmatched(json.status),
                old_path,
            },
        };
        let lines = match (json.added, json.removed) {
            (Some(added), Some(removed)) => Some(LineCounts { added, removed }),
            (None, None) => None,
            _ => return Err(ChangedFileError::OneLineCount),
        };
        Ok(Self {
            path: json.path,
            status,
            lines,
            omitted: json.omitted,
        })
    }
}

impl ChangedFile {
    /// This file with no credential in its names.
    fn redacted(&self, redactor: &Redactor) -> Self {
        let mut file = self.clone();
        file.path = file.path.redacted(redactor);
        if let FileStatus::Renamed { old_path } = &mut file.status {
            *old_path = old_path.redacted(redactor);
        }
        file
    }
}

/// An enum over an open set of words: a word this release does not know is kept
/// as it came, so a reader shows it as text instead of failing.
macro_rules! open_words {
    ($(#[$doc:meta])* $name:ident { $($(#[$variant_doc:meta])* $variant:ident = $word:literal),+ $(,)? }) => {
        $(#[$doc])*
        #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
        #[serde(from = "String", into = "String")]
        pub enum $name {
            $($(#[$variant_doc])* $variant,)+
            /// A word a later release introduced.
            Other(LaterWord<$name>),
        }

        impl $name {
            /// Every word this release writes.
            #[cfg(test)]
            const WORDS: &'static [&'static str] = &[$($word),+];

            #[must_use]
            pub fn as_str(&self) -> &str {
                match self {
                    $(Self::$variant => $word,)+
                    Self::Other(word) => word.as_str(),
                }
            }
        }

        impl From<String> for $name {
            fn from(word: String) -> Self {
                match word.as_str() {
                    $($word => Self::$variant,)+
                    _ => Self::Other(LaterWord::unmatched(word)),
                }
            }
        }

        impl From<$name> for String {
            fn from(word: $name) -> Self {
                word.as_str().to_string()
            }
        }
    };
}

open_words! {
    /// Why a listed file's content is not in the event's diff.
    Omitted {
        Binary = "binary",
        /// The event's diff was already full of smaller files' content.
        TooLarge = "too_large",
        /// The history session already holds [`MAX_SESSION_DIFF_BYTES`] of diff.
        SessionLimit = "session_limit",
    }
}

open_words! {
    /// Why a window's changes could not be read.
    Unavailable {
        /// Outside git, and larger than the directories covered there.
        NotARepository = "not_a_repository",
        /// A snapshot took longer than its limit; no later change of the turn
        /// is recorded.
        TooSlow = "too_slow",
        Failed = "failed",
    }
}

impl FilesChanged {
    /// An event that says only why the window's changes could not be read.
    #[must_use]
    pub fn unavailable(why: Unavailable) -> Self {
        Self {
            unavailable: Some(why),
            ..Self::default()
        }
    }

    /// The summary `event` carries, or `None` when it is of another kind, is a
    /// sealed event reduced to its kind and size, or holds no readable summary.
    #[must_use]
    pub fn of(event: &ActionEvent) -> Option<Self> {
        if event.kind != KIND {
            return None;
        }
        Self::deserialize(event.input.as_ref()?).ok()
    }
}

/// One window's change, before the event stream numbers it.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct WindowChange {
    pub started_at: RunInstant,
    pub finished_at: RunInstant,
    pub summary: FilesChanged,
    pub diff: Option<String>,
}

impl WindowChange {
    pub(crate) fn into_event(self, index: usize) -> ActionEvent {
        ActionEvent {
            category: None,
            chars: None,
            kind: KIND.to_string(),
            name: None,
            input: serde_json::to_value(self.summary).ok(),
            output: self.diff,
            index,
            tool_call_id: None,
            started_at: Some(self.started_at.to_string()),
            finished_at: Some(self.finished_at.to_string()),
            duration_ms: None,
            status: None,
            timing_source: None,
        }
    }
}

/// What two snapshots differ by, from `git diff-tree -r --raw --numstat -z`.
#[derive(Debug, Default)]
pub(crate) struct ChangeList {
    pub(crate) summary: FilesChanged,
    /// How many `diff --git` sections each changed file has in the `-p` output
    /// of the same two trees, in its order: a change of file type is written as
    /// a deletion and an addition.
    sections: Vec<u8>,
}

impl ChangeList {
    /// `None` when `bytes` is not that output.
    pub(crate) fn parse(bytes: &[u8]) -> Option<Self> {
        let mut list = Self::default();
        if bytes.is_empty() {
            return Some(list);
        }
        let mut fields = bytes
            .strip_suffix(b"\0")?
            .split(|byte| *byte == 0)
            .map(String::from_utf8_lossy)
            .peekable();
        while let Some(record) = fields.next_if(|field| field.starts_with(':')) {
            // Two modes, two object names, and the status with its score.
            let [_, _, _, _, status] = record.split(' ').collect::<Vec<_>>()[..] else {
                return None;
            };
            let mut named = || RelativePath::try_from(fields.next()?.into_owned()).ok();
            let (status, sections) = match status.chars().next()? {
                'A' => (FileStatus::Added, 1),
                'D' => (FileStatus::Deleted, 1),
                'M' => (FileStatus::Modified, 1),
                // Its old name comes before its new one.
                'R' => (FileStatus::Renamed { old_path: named()? }, 1),
                'T' => (FileStatus::Modified, 2),
                _ => return None,
            };
            let path = named()?;
            list.sections.push(sections);
            if list.summary.files.len() < MAX_LISTED_FILES {
                list.summary.files.push(ChangedFile {
                    path,
                    status,
                    lines: None,
                    omitted: None,
                });
            }
        }
        list.summary.files_total = list.sections.len() as u64;
        // One count per record, in the records' order.
        for at in 0..list.sections.len() {
            let row = fields.next()?;
            let mut cells = row.splitn(3, '\t');
            let lines = match (cells.next()?, cells.next()?) {
                // Git counts no lines of a binary file.
                ("-", "-") => None,
                (added, removed) => Some(LineCounts {
                    added: added.parse().ok()?,
                    removed: removed.parse().ok()?,
                }),
            };
            let named = cells.next()?;
            let path = if named.is_empty() {
                // A rename names its two paths in fields of their own.
                fields.next()?;
                fields.next()?
            } else {
                named.into()
            };
            if let Some(lines) = lines {
                list.summary.added += lines.added;
                list.summary.removed += lines.removed;
            }
            if let Some(file) = list.summary.files.get_mut(at) {
                if file.path.as_str() != path {
                    return None;
                }
                file.lines = lines;
                if lines.is_none() {
                    file.omitted = Some(Omitted::Binary);
                }
            }
        }
        fields.next().is_none().then_some(list)
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.sections.is_empty()
    }
}

/// One file's part of a diff, already redacted. Ordered by size, so a heap
/// gives up the largest first.
#[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
struct FileDiff {
    bytes: usize,
    file: usize,
    text: String,
}

/// The unified diff of a [`ChangeList`]'s files, read as git writes it and
/// never holding more than an event may carry.
pub(crate) struct DiffCollector<'a> {
    list: ChangeList,
    redactor: &'a Redactor,
    kept: BinaryHeap<FileDiff>,
    kept_bytes: usize,
    /// The file the section being read belongs to, and how many of its sections
    /// are still to come.
    file: Option<usize>,
    sections_left: u8,
    /// The current file's content so far, or `None` once it cannot be kept.
    current: Option<Vec<u8>>,
}

const SECTION_START: &[u8] = b"diff --git ";

impl<'a> DiffCollector<'a> {
    pub(crate) fn new(list: ChangeList, redactor: &'a Redactor) -> Self {
        Self {
            list,
            redactor,
            kept: BinaryHeap::new(),
            kept_bytes: 0,
            file: None,
            sections_left: 0,
            current: None,
        }
    }

    /// Take one line of the diff, its newline included. No line of a file's
    /// content can be mistaken for the start of a section: git puts a mark
    /// before each.
    pub(crate) fn line(&mut self, line: &[u8]) {
        if line.starts_with(SECTION_START) {
            if self.sections_left > 0 {
                self.sections_left -= 1;
            } else {
                self.close_file();
                let next = self.file.map_or(0, |file| file + 1);
                self.file = Some(next);
                self.sections_left = self
                    .list
                    .sections
                    .get(next)
                    .map_or(0, |sections| sections.saturating_sub(1));
                self.current = self
                    .list
                    .summary
                    .files
                    .get(next)
                    .filter(|file| file.omitted.is_none())
                    .map(|_| Vec::new());
            }
        }
        let Some(current) = &mut self.current else {
            return;
        };
        if current.len() + line.len() > MAX_EVENT_DIFF_BYTES {
            self.current = None;
            self.omit_current(Omitted::TooLarge);
        } else {
            current.extend_from_slice(line);
        }
    }

    fn omit_current(&mut self, why: Omitted) {
        if let Some(file) = self
            .file
            .and_then(|file| self.list.summary.files.get_mut(file))
        {
            file.omitted = Some(why);
        }
    }

    fn close_file(&mut self) {
        let (Some(bytes), Some(file)) = (self.current.take(), self.file) else {
            return;
        };
        let Some(changed) = self.list.summary.files.get(file) else {
            return;
        };
        let text = redacted_section(&String::from_utf8_lossy(&bytes), changed, self.redactor);
        self.kept_bytes += text.len();
        self.kept.push(FileDiff {
            bytes: text.len(),
            file,
            text,
        });
        self.shrink_to(MAX_EVENT_DIFF_BYTES, &Omitted::TooLarge);
    }

    /// Give up the largest files' content until what is kept fits `limit`.
    fn shrink_to(&mut self, limit: usize, why: &Omitted) {
        while self.kept_bytes > limit {
            let Some(largest) = self.kept.pop() else {
                return;
            };
            self.kept_bytes -= largest.bytes;
            if let Some(file) = self.list.summary.files.get_mut(largest.file) {
                file.omitted = Some(why.clone());
            }
        }
    }

    /// The finished summary and diff, `session_left` being the diff bytes the
    /// history session still has room for.
    pub(crate) fn finish(mut self, session_left: usize) -> (FilesChanged, Option<String>) {
        self.close_file();
        self.shrink_to(session_left, &Omitted::SessionLimit);
        let mut kept = self.kept.into_vec();
        kept.sort_by_key(|part| part.file);
        let diff: String = kept.into_iter().map(|part| part.text).collect();
        let mut summary = self.list.summary;
        for file in &mut summary.files {
            *file = file.redacted(self.redactor);
        }
        (summary, (!diff.is_empty()).then_some(diff))
    }
}

/// The longest text kept after a hunk header's second `@@`. Git cuts the line
/// it copies there at 80 bytes, and a credential cut short is no longer the
/// value the redactor knows, so a heading near that length is left out.
const MAX_HUNK_HEADING_BYTES: usize = 60;

/// `section` — one file's part of a diff — with no credential in it.
fn redacted_section(section: &str, file: &ChangedFile, redactor: &Redactor) -> String {
    let masked = file.redacted(redactor);
    let path = &masked.path;
    let old_path = masked.status.old_path().unwrap_or(path);
    // Git quotes a name with special characters, so a credential in one may
    // be spelled differently in the section's header than in the name itself.
    let renamed = masked != *file;
    let mut out = String::with_capacity(section.len());
    let mut in_header = true;
    for line in section.split_inclusive('\n') {
        if line.as_bytes().starts_with(SECTION_START) {
            in_header = true;
        } else if line.starts_with("@@ ") {
            in_header = false;
            out.push_str(&hunk_header(line));
            continue;
        }
        if !(in_header && renamed) {
            out.push_str(line);
            continue;
        }
        let named = |mark: &str, name: &str| format!("{mark}{}\n", quoted(name));
        let old = format!("a/{old_path}");
        let new = format!("b/{path}");
        out.push_str(&if line.as_bytes().starts_with(SECTION_START) {
            format!("diff --git {} {}\n", quoted(&old), quoted(&new))
        } else if line.starts_with("--- ") && !line.starts_with("--- /dev/null") {
            named("--- ", &old)
        } else if line.starts_with("+++ ") && !line.starts_with("+++ /dev/null") {
            named("+++ ", &new)
        } else if line.starts_with("rename from ") {
            named("rename from ", old_path.as_str())
        } else if line.starts_with("rename to ") {
            named("rename to ", path.as_str())
        } else {
            line.to_string()
        });
    }
    redactor.redact(&out)
}

/// A hunk header line, without its heading when that may have been cut short.
fn hunk_header(line: &str) -> String {
    let heading = line
        .get(3..)
        .and_then(|rest| rest.find(" @@").map(|at| 3 + at + " @@".len()));
    match heading {
        Some(end) if line.len() - end > MAX_HUNK_HEADING_BYTES => format!("{}\n", &line[..end]),
        _ => line.to_string(),
    }
}

/// `name` as git writes it in a diff's header: in C quotes when it holds a
/// character a header line cannot.
fn quoted(name: &str) -> String {
    if !name.contains(|c: char| c.is_control() || c == '"' || c == '\\') {
        return name.to_string();
    }
    let mut out = String::from("\"");
    for c in name.chars() {
        match c {
            '"' | '\\' => {
                out.push('\\');
                out.push(c);
            }
            c if c.is_ascii_control() => out.push_str(&format!("\\{:03o}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn path(text: &str) -> RelativePath {
        RelativePath::try_from(text.to_string()).unwrap()
    }

    fn summary_event(input: serde_json::Value) -> ActionEvent {
        let window = WindowChange {
            started_at: RunInstant::from_epoch_millis(1_000),
            finished_at: RunInstant::from_epoch_millis(2_000),
            summary: FilesChanged::default(),
            diff: None,
        };
        ActionEvent {
            input: Some(input),
            ..window.into_event(3)
        }
    }

    #[test]
    fn the_documentation_names_every_field_word_and_bound() {
        let doc = include_str!("../../../../docs/file-changes.md");
        let summary = json!(FilesChanged::default());
        let file = json!(ChangedFile {
            path: path("a"),
            status: FileStatus::Added,
            lines: None,
            omitted: None,
        });
        let fields = [&summary, &file].map(|shape| shape.as_object().expect("an object").keys());
        let words = [KIND]
            .into_iter()
            .chain(["added", "modified", "deleted", "renamed"])
            .chain(Omitted::WORDS.iter().copied())
            .chain(Unavailable::WORDS.iter().copied());
        for name in fields
            .into_iter()
            .flatten()
            .map(String::as_str)
            .chain(words)
        {
            assert!(
                doc.contains(&format!("`{name}`")),
                "{name} is not described"
            );
        }
        for bound in [
            format!("at most {MAX_LISTED_FILES} of the changed files"),
            format!("at most {} KiB of diff", MAX_EVENT_DIFF_BYTES / 1024),
            format!(
                "at most {} MiB of diff",
                MAX_SESSION_DIFF_BYTES / 1024 / 1024
            ),
            format!(
                "at most 1,000 files and {} MB",
                MAX_UNTRACKED_BYTES / 1_000_000
            ),
        ] {
            assert!(doc.contains(&bound), "{bound} is not stated");
        }
        assert_eq!(MAX_UNTRACKED_FILES, 1_000);
    }

    #[test]
    fn a_summary_serializes_every_field_and_reads_back() {
        let summary = FilesChanged {
            files: vec![ChangedFile {
                path: path("new.rs"),
                status: FileStatus::Renamed {
                    old_path: path("old.rs"),
                },
                lines: Some(LineCounts {
                    added: 1,
                    removed: 0,
                }),
                omitted: Some(Omitted::SessionLimit),
            }],
            files_total: 1,
            added: 1,
            removed: 0,
            tool_call_ids: vec![ToolCallId::try_from("c1".to_string()).unwrap()],
            unavailable: None,
        };
        let written = serde_json::to_value(&summary).unwrap();
        assert_eq!(
            written,
            json!({
                "files": [{"path": "new.rs", "old_path": "old.rs", "status": "renamed",
                    "added": 1, "removed": 0, "omitted": "session_limit"}],
                "files_total": 1, "added": 1, "removed": 0,
                "tool_call_ids": ["c1"], "unavailable": null
            })
        );
        assert_eq!(FilesChanged::of(&summary_event(written)), Some(summary));
    }

    #[test]
    fn a_word_a_later_release_introduced_is_kept_as_text() {
        let input = json!({
            "files": [
                {"path": "a", "old_path": "b", "status": "copied",
                    "added": 1, "removed": 0, "omitted": "secret"},
                {"path": "c", "old_path": null, "status": "locked",
                    "added": null, "removed": null, "omitted": null}],
            "files_total": 2, "added": 1, "removed": 0, "tool_call_ids": [],
            "unavailable": "asleep"
        });
        let read = FilesChanged::of(&summary_event(input.clone())).unwrap();
        assert_eq!(read.files[0].status.as_str(), "copied");
        assert_eq!(
            read.files[0].omitted,
            Some(Omitted::from("secret".to_string()))
        );
        assert_eq!(
            read.unavailable,
            Some(Unavailable::from("asleep".to_string()))
        );
        assert_eq!(serde_json::to_value(read).unwrap(), input);
    }

    #[test]
    fn a_file_no_change_leaves_is_refused() {
        let read = |old_path: Option<&str>, status: &str, added: Option<u64>| {
            let file = json!({"path": "a", "old_path": old_path, "status": status,
                "added": added, "removed": 0, "omitted": null});
            serde_json::from_value::<ChangedFile>(file).map_err(|error| error.to_string())
        };
        assert!(read(Some("b"), "renamed", Some(1)).is_ok());
        for (refused, why) in [
            (
                read(None, "renamed", Some(1)),
                ChangedFileError::RenamedFromNowhere,
            ),
            (
                read(Some("b"), "deleted", Some(1)),
                ChangedFileError::OldPathWithoutRename("deleted".to_string()),
            ),
            (read(None, "added", None), ChangedFileError::OneLineCount),
        ] {
            assert_eq!(refused, Err(why.to_string()));
        }
    }

    #[test]
    fn an_event_with_no_readable_summary_gives_none() {
        let mut other = summary_event(json!({}));
        assert_eq!(FilesChanged::of(&other), None);
        other.input = None;
        assert_eq!(FilesChanged::of(&other), None, "a sealed event's shape");
        other.kind = "message".to_string();
        assert_eq!(FilesChanged::of(&other), None);
    }

    /// What git 2.x writes for a binary file, a rename, and a file that became
    /// a symbolic link.
    fn mixed() -> ChangeList {
        let zero = "0000000";
        let raw = format!(
            ":000000 100644 {zero} 1111111 A\0image.bin\0\
             :100644 100644 2222222 3333333 R090\0old.txt\0new.txt\0\
             :100644 120000 4444444 5555555 T\0link\0\
             -\t-\timage.bin\0\
             2\t1\t\0old.txt\0new.txt\0\
             1\t3\tlink\0"
        );
        ChangeList::parse(raw.as_bytes()).unwrap()
    }

    #[test]
    fn a_change_list_reads_kinds_counts_and_both_names_of_a_rename() {
        let list = mixed();
        let files: Vec<_> = list
            .summary
            .files
            .iter()
            .map(|file| {
                (
                    file.status.as_str(),
                    file.status.old_path().map(RelativePath::as_str),
                    file.path.as_str(),
                    file.lines.map(|lines| (lines.added, lines.removed)),
                )
            })
            .collect();
        assert_eq!(
            files,
            [
                ("added", None, "image.bin", None),
                ("renamed", Some("old.txt"), "new.txt", Some((2, 1))),
                ("modified", None, "link", Some((1, 3))),
            ]
        );
        assert_eq!(list.summary.files[0].omitted, Some(Omitted::Binary));
        assert_eq!((list.summary.added, list.summary.removed), (3, 4));
        assert!(ChangeList::parse(b"").unwrap().is_empty());
    }

    #[test]
    fn output_in_no_known_form_is_never_a_shorter_or_binary_change_list() {
        let good = ":100644 100644 a b M\0f\x001\t2\tf\0";
        assert!(ChangeList::parse(good.as_bytes()).is_some());
        for bad in [
            "warning: something else\0",
            ":100644 100644 a b M\0cut short\0",
            ":100644 100644 a b M\0f\x001\t2\tf",
            ":100644 100644 a b M\0f\x001\t2\tf\0more\0",
            ":100644 100644 a b M\0f\0one\t2\tf\0",
            ":100644 100644 a b M\0f\0-\t2\tf\0",
            ":100644 100644 a b M\0f\x001\t2\tg\0",
            ":100644 100644 a b X\0f\x001\t2\tf\0",
            ":100644 a b M\0f\x001\t2\tf\0",
            ":100644 100644 a b M\0../f\x001\t2\t../f\0",
        ] {
            assert!(ChangeList::parse(bad.as_bytes()).is_none(), "{bad:?}");
        }
    }

    #[test]
    fn a_path_is_one_below_the_working_directory() {
        for good in ["a", "a/b.rs", "..a/.b"] {
            assert_eq!(path(good).as_str(), good);
        }
        let mut refused = vec!["", "/etc/passwd", "../a", "a/../b", "a//b", "a/", "./a"];
        let elsewhere = ["C:/outside", r"C:\outside", r"..\outside"];
        if cfg!(windows) {
            refused.extend(elsewhere);
        } else {
            // Names a file may have here.
            assert!(elsewhere.iter().all(|name| path(name).as_str() == *name));
        }
        for bad in refused {
            assert!(RelativePath::try_from(bad.to_string()).is_err(), "{bad}");
            let file = json!({"path": bad, "old_path": null, "status": "added",
                "added": 1, "removed": 0, "omitted": null});
            assert!(
                serde_json::from_value::<ChangedFile>(file).is_err(),
                "{bad}"
            );
        }
        // Masking a credential that holds a separator leaves a path all the same.
        let redactor = Redactor::new().with_secret("first/second-of-it".to_string());
        let masked = path("d/first/second-of-it/f").redacted(&redactor);
        assert!(!masked.as_str().contains("second-of-it"), "{masked}");
    }

    #[test]
    fn each_file_takes_its_own_sections_of_the_diff() {
        let redactor = Redactor::new();
        let mut collector = DiffCollector::new(mixed(), &redactor);
        let rename = "diff --git a/old.txt b/new.txt\nrename from old.txt\nrename to new.txt\n";
        // A change of type is written as a deletion and an addition.
        let link = "diff --git a/link b/link\ndeleted file mode 100644\n\
                    diff --git a/link b/link\nnew file mode 120000\n";
        let all =
            format!("diff --git a/image.bin b/image.bin\nBinary files differ\n{rename}{link}");
        for line in all.split_inclusive('\n') {
            collector.line(line.as_bytes());
        }
        let (summary, diff) = collector.finish(MAX_SESSION_DIFF_BYTES);
        assert_eq!(diff.unwrap(), format!("{rename}{link}"));
        assert_eq!(summary.files[2].omitted, None);
    }

    #[test]
    fn a_session_with_little_room_left_keeps_the_smallest_files() {
        let redactor = Redactor::new();
        let mut collector = DiffCollector::new(mixed(), &redactor);
        let small = "diff --git a/old.txt b/new.txt\n";
        let large = format!(
            "diff --git a/link b/link\n{}\ndiff --git a/link b/link\n",
            "x".repeat(500)
        );
        let all = format!("diff --git a/image.bin b/image.bin\n{small}{large}");
        for line in all.split_inclusive('\n') {
            collector.line(line.as_bytes());
        }
        let (summary, diff) = collector.finish(100);
        assert_eq!(diff.as_deref(), Some(small));
        assert_eq!(summary.files[1].omitted, None);
        assert_eq!(summary.files[2].omitted, Some(Omitted::SessionLimit));
    }

    #[test]
    fn a_credential_in_a_name_is_out_of_every_header_that_spells_it() {
        let secret = "hunter2-the-second-of-that-name";
        let redactor = Redactor::new().with_secret(secret.to_string());
        let file = ChangedFile {
            path: path(&format!("\u{7}{secret}\"new")),
            status: FileStatus::Renamed {
                old_path: path(&format!("{secret}-old")),
            },
            lines: Some(LineCounts {
                added: 1,
                removed: 0,
            }),
            omitted: None,
        };
        // Git quotes the odd name, and may write its characters as escapes.
        let escaped = secret.replace('-', "\\055");
        let section = format!(
            "diff --git a/{secret}-old \"b/\\007{escaped}\\\"new\"\n\
             similarity index 90%\nrename from {secret}-old\n\
             rename to \"\\007{escaped}\\\"new\"\n\
             --- a/{secret}-old\n+++ \"b/\\007{escaped}\\\"new\"\n@@ -1 +1,2 @@ fn a()\n+x\n"
        );
        let out = redacted_section(&section, &file, &redactor);
        assert!(!out.contains("hunter2"), "{out}");
        assert!(out.contains("similarity index 90%\n"), "{out}");
        assert!(
            out.contains("+++ \"b/\\007") && out.contains("\\\"new\""),
            "{out}"
        );
        assert!(out.ends_with("@@ -1 +1,2 @@ fn a()\n+x\n"), "{out}");
    }

    #[test]
    fn a_hunk_heading_git_may_have_cut_is_left_out() {
        let short = "@@ -1,2 +1,3 @@ fn main() {\n";
        assert_eq!(hunk_header(short), short);
        let cut = format!("@@ -1,2 +1,3 @@ let key = \"{}\n", "k".repeat(70));
        assert_eq!(hunk_header(&cut), "@@ -1,2 +1,3 @@\n");
        assert_eq!(hunk_header("@@ no end"), "@@ no end");
    }
}
