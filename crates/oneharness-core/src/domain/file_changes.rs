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

use onemessagebus::Redactor;
use serde::{Deserialize, Serialize};

use crate::domain::events::ActionEvent;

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
    pub tool_call_ids: Vec<String>,
    /// Why the window's changes could not be read, when they could not; `files`
    /// is then empty.
    pub unavailable: Option<Unavailable>,
}

/// One changed file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChangedFile {
    /// Relative to the turn's working directory, `/`-separated.
    pub path: String,
    /// The path a renamed file had before.
    pub old_path: Option<String>,
    pub status: FileStatus,
    /// Lines added; `null` for a binary file.
    pub added: Option<u64>,
    /// Lines removed; `null` for a binary file.
    pub removed: Option<u64>,
    /// Why the file's content is not in the event's diff, when it is not.
    pub omitted: Option<Omitted>,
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
            Other(String),
        }

        impl $name {
            #[must_use]
            pub fn as_str(&self) -> &str {
                match self {
                    $(Self::$variant => $word,)+
                    Self::Other(word) => word,
                }
            }
        }

        impl From<String> for $name {
            fn from(word: String) -> Self {
                match word.as_str() {
                    $($word => Self::$variant,)+
                    _ => Self::Other(word),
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
    /// What happened to a file.
    FileStatus {
        Added = "added",
        Modified = "modified",
        Deleted = "deleted",
        Renamed = "renamed",
    }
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
    pub started_at: String,
    pub finished_at: String,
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
            started_at: Some(self.started_at),
            finished_at: Some(self.finished_at),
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
        let mut fields = bytes
            .split(|byte| *byte == 0)
            .map(String::from_utf8_lossy)
            .peekable();
        let mut list = Self::default();
        while let Some(record) = fields.next_if(|field| field.starts_with(':')) {
            let letter = record.rsplit(' ').next()?.chars().next()?;
            let first = fields.next()?.into_owned();
            let (old_path, path) = if letter == 'R' {
                (Some(first), fields.next()?.into_owned())
            } else {
                (None, first)
            };
            list.sections.push(if letter == 'T' { 2 } else { 1 });
            if list.summary.files.len() < MAX_LISTED_FILES {
                list.summary.files.push(ChangedFile {
                    path,
                    old_path,
                    status: match letter {
                        'A' => FileStatus::Added,
                        'D' => FileStatus::Deleted,
                        'R' => FileStatus::Renamed,
                        _ => FileStatus::Modified,
                    },
                    added: None,
                    removed: None,
                    omitted: None,
                });
            }
        }
        list.summary.files_total = list.sections.len() as u64;
        // One count per record, in the records' order.
        for at in 0..list.sections.len() {
            let row = fields.next()?;
            let mut cells = row.splitn(3, '\t');
            let added = cells.next()?.parse::<u64>().ok();
            let removed = cells.next()?.parse::<u64>().ok();
            if cells.next()?.is_empty() {
                // A rename names its two paths in fields of their own.
                fields.next()?;
                fields.next()?;
            }
            list.summary.added += added.unwrap_or(0);
            list.summary.removed += removed.unwrap_or(0);
            if let Some(file) = list.summary.files.get_mut(at) {
                file.added = added;
                file.removed = removed;
                if added.is_none() {
                    file.omitted = Some(Omitted::Binary);
                }
            }
        }
        Some(list)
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
            file.path = self.redactor.redact(&file.path);
            file.old_path = file
                .old_path
                .as_deref()
                .map(|path| self.redactor.redact(path));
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
    let path = redactor.redact(&file.path);
    let old_path = file
        .old_path
        .as_deref()
        .map_or_else(|| path.clone(), |old| redactor.redact(old));
    // Git quotes a name with special characters, so a credential in one may
    // be spelled differently in the section's header than in the name itself.
    let renamed = path != file.path
        || file
            .old_path
            .as_deref()
            .is_some_and(|original| original != old_path);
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
            named("rename from ", &old_path)
        } else if line.starts_with("rename to ") {
            named("rename to ", &path)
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
