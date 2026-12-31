//! Noticing what changes on disk under a turn's working directory while the
//! turn runs, by comparing git snapshots of it. `domain::file_changes` holds
//! the event this produces.
//!
//! A snapshot is a git tree written from a private copy of the index into a
//! private object directory that borrows the repository's own objects, so
//! nothing of the repository is written: not its index, objects, refs or
//! stashes. One is taken when the turn starts, one each time a tool call ends,
//! and one when the turn ends, all on a thread beside the turn, so the turn
//! waits only for the last. Outside git, a small directory is covered the same
//! way through a private repository beside the snapshots.
//!
//! Nothing here fails a turn: what cannot be read becomes an event that says so.

use std::collections::VecDeque;
use std::fs;
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant, SystemTime};

use fs2::FileExt;
use onemessagebus::Redactor;
use serde_json::Value;

use crate::domain::events::{call_boundaries, CallBoundary};
use crate::domain::file_changes::{
    ChangeList, DiffCollector, FilesChanged, Unavailable, WindowChange, MAX_SESSION_DIFF_BYTES,
    MAX_UNTRACKED_BYTES, MAX_UNTRACKED_FILES,
};
use crate::domain::recorded::ToolCallId;
use crate::domain::report::RunInstant;
use crate::io::confidentiality::resolved;
use crate::io::process::{self, Bounded};
use crate::io::runner::epoch_millis;
use crate::io::scratch::{ScratchDir, PREFIX};

/// How long one snapshot, its comparison with the one before it included, may
/// take before capture ends for the turn.
const SNAPSHOT_LIMIT: Duration = Duration::from_secs(10);

/// The scratch tag of a turn's snapshot directory.
const TAG: &str = "file-changes-";

/// Held for as long as the directory's capture runs, so a later capture can
/// tell a leftover from one in use whatever became of the owner's pid.
const OWNER_LOCK: &str = "owner.lock";

/// Where a capture notes each snapshot it has taken, one line apiece: how many
/// milliseconds it took. Whoever watches a turn from outside learns from it what
/// has been read already; nothing here reads it back.
const TAKEN: &str = "taken";

/// How long a snapshot directory with no lock may exist before it counts as a
/// leftover: its owner may be between making the directory and locking it.
const UNLOCKED_GRACE: Duration = Duration::from_secs(60);

/// The diff bytes one history session still has room for, shared by every turn
/// that writes to it.
// llmlint: ignore[changed_behavior_has_e2e] Turns running together pass the limit only with some seventy of them, each filling an event: about a minute of the gate. `turns_that_end_together_never_spend_the_same_room_twice` below proves the sharing with real threads over a small budget, and the end-to-end session-limit journey proves the limit over one turn.
#[derive(Debug)]
pub(crate) struct SessionBudget(Mutex<usize>);

impl Default for SessionBudget {
    fn default() -> Self {
        Self(Mutex::new(MAX_SESSION_DIFF_BYTES))
    }
}

impl SessionBudget {
    /// Finish `collector` within the room left and take what it kept out of it,
    /// in one step: turns that end together never spend the same room twice.
    fn finish(&self, collector: DiffCollector<'_>) -> (FilesChanged, Option<String>) {
        let mut left = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let (summary, diff) = collector.finish(*left);
        *left = left.saturating_sub(diff.as_ref().map_or(0, String::len));
        (summary, diff)
    }
}

/// The live area a sealed turn's snapshots stay in.
#[derive(Debug, Clone)]
pub(crate) struct SealedArea {
    pub live: PathBuf,
    /// The area's own directories, which hold no work of the turn.
    pub own: Vec<PathBuf>,
}

/// One turn's capture, resolved but not started.
#[derive(Debug, Clone)]
pub(crate) struct CapturePlan {
    /// The turn's working directory.
    pub cwd: PathBuf,
    /// What oneharness itself writes while the turn runs (its history store),
    /// which is no change of the turn's.
    pub own_files: Vec<PathBuf>,
    pub sealed: Option<SealedArea>,
    pub redactor: Arc<Redactor>,
    pub budget: Arc<SessionBudget>,
}

impl CapturePlan {
    /// Where this turn's snapshot directory goes.
    fn scratch_root(&self) -> PathBuf {
        self.sealed
            .as_ref()
            .map_or_else(std::env::temp_dir, |sealed| sealed.live.join("tmp"))
    }

    /// Every directory a killed capture this one could follow left files in.
    fn reclaimed_roots(&self) -> Vec<PathBuf> {
        let mut roots = vec![std::env::temp_dir()];
        if let Some(areas) = self.sealed.as_ref().and_then(|sealed| sealed.live.parent()) {
            let areas = fs::read_dir(areas).into_iter().flatten().flatten();
            roots.extend(areas.map(|area| area.path().join("tmp")));
        }
        roots
    }
}

enum Message {
    Call(Instant, CallBoundary),
    End(Instant),
}

/// A turn's running capture.
pub(crate) struct Capture {
    messages: Sender<Message>,
    changes: Receiver<WindowChange>,
    worker: Option<std::thread::JoinHandle<()>>,
}

impl Capture {
    /// Start capturing: the first snapshot is taken beside the turn.
    pub(crate) fn start(plan: CapturePlan) -> Self {
        let (messages, heard) = channel();
        let (found, changes) = channel();
        let worker = std::thread::spawn(move || {
            Worker {
                plan,
                heard,
                found,
                pending: VecDeque::new(),
                open: Vec::new(),
                window: Vec::new(),
                owed: false,
                ended: None,
            }
            .run();
        });
        Self {
            messages,
            changes,
            worker: Some(worker),
        }
    }

    /// Note the tool calls one line of the harness's output starts and ends.
    pub(crate) fn line(&self, value: &Value) {
        let now = Instant::now();
        for boundary in call_boundaries(value) {
            // A worker that has ended records nothing more.
            let _ = self.messages.send(Message::Call(now, boundary));
        }
    }

    /// The changes found since the last call, without waiting.
    pub(crate) fn found(&self) -> Vec<WindowChange> {
        self.changes.try_iter().collect()
    }

    /// End the turn: take the last snapshot, and return what is still owed.
    pub(crate) fn finish(mut self) -> Vec<WindowChange> {
        self.end();
        self.found()
    }

    fn end(&mut self) {
        let _ = self.messages.send(Message::End(Instant::now()));
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

impl Drop for Capture {
    /// The worker owns the snapshot directory, so a capture dropped early still
    /// waits for it to be removed.
    fn drop(&mut self) {
        if self.worker.is_some() {
            self.end();
        }
    }
}

fn utc_now() -> RunInstant {
    RunInstant::from_epoch_millis(epoch_millis())
}

/// Why a snapshot, or a comparison of two, gave nothing.
#[derive(Debug)]
enum Trouble {
    TooSlow,
    /// Outside git, and too large to cover.
    NotCovered,
    Failed(String),
}

impl From<io::Error> for Trouble {
    fn from(error: io::Error) -> Self {
        Self::Failed(error.to_string())
    }
}

type Outcome<T> = Result<T, Trouble>;

struct Worker {
    plan: CapturePlan,
    heard: Receiver<Message>,
    found: Sender<WindowChange>,
    /// Messages received but later than the snapshot being answered.
    pending: VecDeque<Message>,
    /// The calls running now, and every call that ran at some moment of the
    /// window, each in the order it started.
    open: Vec<ToolCallId>,
    window: Vec<ToolCallId>,
    /// Whether a call ended since the last snapshot began.
    owed: bool,
    ended: Option<Instant>,
}

impl Worker {
    fn run(mut self) {
        for root in self.plan.reclaimed_roots() {
            reclaim_under(&root);
        }
        let mut from = utc_now();
        let mut began = Instant::now();
        let first = Area::create(&self.plan.scratch_root())
            .map_err(Trouble::from)
            .and_then(|area| Snapshots::open(&self.plan, area, began + SNAPSHOT_LIMIT));
        let mut snapshots = match first {
            Ok(snapshots) => snapshots,
            Err(trouble) => return self.report(&from, trouble),
        };
        let mut last = match snapshots.take(began + SNAPSHOT_LIMIT) {
            Ok(tree) => tree,
            Err(trouble) => return self.report(&from, trouble),
        };
        // Whether the snapshot `last` names could not be compared from.
        let mut after_failure = false;
        self.hear_until(Instant::now());
        snapshots.note_taken(began);
        loop {
            self.wait();
            if !self.owed && self.ended.is_none_or(|ended| ended <= began) {
                return;
            }
            self.owed = false;
            let since = std::mem::replace(&mut from, utc_now());
            began = Instant::now();
            let deadline = began + SNAPSHOT_LIMIT;
            let running = self.open.clone();
            let already_heard = self.window.len();
            let taken = snapshots.take(deadline);
            // A call that started while the snapshot was taken may have written
            // to it already, so it belongs to this window and to the next.
            self.hear_until(Instant::now());
            let mut next = running;
            next.extend(
                self.window[already_heard..]
                    .iter()
                    .filter(|id| !next.contains(id))
                    .cloned()
                    .collect::<Vec<_>>(),
            );
            let until = utc_now();
            if taken.is_ok() {
                snapshots.note_taken(began);
            }
            let compared = taken.and_then(|tree| {
                let change = snapshots.compare(&last, &tree, &self.plan, deadline)?;
                Ok((tree, change))
            });
            match compared {
                Ok((tree, change)) => {
                    if let Some((mut summary, diff)) = change {
                        summary.tool_call_ids = std::mem::take(&mut self.window);
                        self.send(since, until, summary, diff);
                    }
                    last = tree;
                    after_failure = false;
                }
                Err(Trouble::Failed(why)) if !after_failure => {
                    self.warn(&why);
                    let summary = FilesChanged {
                        tool_call_ids: std::mem::take(&mut self.window),
                        ..FilesChanged::unavailable(Unavailable::Failed)
                    };
                    self.send(since, until, summary, None);
                    from = utc_now();
                    began = Instant::now();
                    match snapshots.start_over(began + SNAPSHOT_LIMIT) {
                        Ok(tree) => last = tree,
                        Err(trouble) => return self.report(&from, trouble),
                    }
                    snapshots.note_taken(began);
                    after_failure = true;
                }
                Err(trouble) => return self.report(&since, trouble),
            }
            self.window = next;
        }
    }

    /// Wait until a call has ended since the last snapshot, or the turn has.
    fn wait(&mut self) {
        while !self.owed && self.ended.is_none() {
            let message = self
                .pending
                .pop_front()
                .or_else(|| self.heard.recv().ok())
                .unwrap_or_else(|| Message::End(Instant::now()));
            self.hear(message);
        }
        self.hear_until(Instant::now());
    }

    /// Take in every message sent by `moment`; later ones wait.
    fn hear_until(&mut self, moment: Instant) {
        self.pending.extend(self.heard.try_iter());
        while let Some(message) = self.pending.pop_front() {
            let (Message::Call(at, _) | Message::End(at)) = &message;
            if *at > moment {
                self.pending.push_front(message);
                return;
            }
            self.hear(message);
        }
    }

    fn hear(&mut self, message: Message) {
        match message {
            Message::End(at) => self.ended = Some(at),
            Message::Call(_, boundary) => {
                let id = match &boundary {
                    CallBoundary::Started(id) | CallBoundary::Finished(id) => id,
                };
                if !self.window.contains(id) {
                    self.window.push(id.clone());
                }
                if let CallBoundary::Finished(id) = &boundary {
                    self.open.retain(|open| open != id);
                    self.owed = true;
                } else if !self.open.contains(id) {
                    self.open.push(id.clone());
                }
            }
        }
    }

    /// Send the event that ends the turn's capture.
    fn report(&mut self, since: &RunInstant, trouble: Trouble) {
        let why = match trouble {
            Trouble::TooSlow => Unavailable::TooSlow,
            Trouble::NotCovered => Unavailable::NotARepository,
            Trouble::Failed(why) => {
                self.warn(&why);
                Unavailable::Failed
            }
        };
        let summary = FilesChanged {
            tool_call_ids: std::mem::take(&mut self.window),
            ..FilesChanged::unavailable(why)
        };
        self.send(since.clone(), utc_now(), summary, None);
    }

    fn send(
        &self,
        started_at: RunInstant,
        finished_at: RunInstant,
        summary: FilesChanged,
        diff: Option<String>,
    ) {
        let _ = self.found.send(WindowChange {
            started_at,
            finished_at,
            summary,
            diff,
        });
    }

    fn warn(&self, why: &str) {
        // What git complains of can name a sealed turn's files.
        let why = if self.plan.sealed.is_some() {
            "the reason is withheld for a sealed run".to_string()
        } else {
            self.plan.redactor.redact(why.trim())
        };
        eprintln!(
            "oneharness: warning: could not read what changed on disk during the turn: {why}"
        );
    }
}

/// One capture's private directory: locked while it lives, removed after it.
#[derive(Debug)]
struct Area {
    // Dropped first: Windows cannot remove a file held open.
    _lock: fs::File,
    dir: ScratchDir,
}

impl Area {
    fn create(root: &Path) -> io::Result<Self> {
        let dir = ScratchDir::under(root, &format!("{TAG}{}", uuid::Uuid::now_v7().simple()))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o700))?;
        }
        // Named only once held: a capture starting now would take a lock file
        // nobody holds yet for a dead owner's.
        let unnamed = dir.join("lock-being-taken");
        let lock = fs::File::create(&unnamed)?;
        lock.lock_exclusive()?;
        fs::rename(&unnamed, dir.join(OWNER_LOCK))?;
        Ok(Self { _lock: lock, dir })
    }
}

/// Whether `name` is a snapshot directory's, this process's or another's.
pub(crate) fn is_snapshot_dir(name: &std::ffi::OsStr) -> bool {
    name.to_str()
        .is_some_and(|name| name.starts_with(&format!("{PREFIX}{TAG}")))
}

/// Remove every snapshot directory under `root` whose capture is gone.
fn reclaim_under(root: &Path) {
    let entries = fs::read_dir(root).into_iter().flatten().flatten();
    for entry in entries.filter(|entry| is_snapshot_dir(&entry.file_name())) {
        let dir = entry.path();
        if !entry.file_type().is_ok_and(|kind| kind.is_dir()) {
            continue;
        }
        let abandoned = match fs::OpenOptions::new()
            .write(true)
            .open(dir.join(OWNER_LOCK))
        {
            Ok(lock) => lock.try_lock_exclusive().is_ok(),
            Err(_) => entry
                .metadata()
                .and_then(|metadata| metadata.modified())
                .ok()
                .and_then(|made| SystemTime::now().duration_since(made).ok())
                .is_some_and(|age| age >= UNLOCKED_GRACE),
        };
        if abandoned {
            let _ = fs::remove_dir_all(&dir);
        }
    }
}

/// The object id of a snapshot's tree: SHA-1's or SHA-256's hexadecimal digits.
#[derive(Debug, PartialEq, Eq)]
struct TreeId(String);

impl TreeId {
    /// The id `git write-tree` printed on a line of its own, or `None` when
    /// that is not what it printed.
    fn parse(printed: &[u8]) -> Option<Self> {
        let id = std::str::from_utf8(printed).ok()?.trim_end();
        let whole = matches!(id.len(), 40 | 64) && id.bytes().all(|b| b.is_ascii_hexdigit());
        whole.then(|| Self(id.to_string()))
    }
}

/// A window's summary and diff, or `None` when nothing changed.
type Compared = Option<(FilesChanged, Option<String>)>;

/// What the working directory lies in, which decides what a snapshot starts from.
enum Covered {
    /// A repository, by its own index, which each fresh start copies.
    Repository { index: PathBuf },
    /// No repository: only a small directory is covered, and the paths in
    /// `uncounted` do not count toward its size.
    OutsideGit { uncounted: Vec<PathBuf> },
}

/// The snapshots of one turn's working directory.
struct Snapshots {
    area: Area,
    cwd: PathBuf,
    /// `git` arguments and environment every call shares.
    settings: Vec<String>,
    /// More of them, from the last [`Snapshots::turn_programs_off`].
    programs_off: Vec<String>,
    env: Vec<(&'static str, std::ffi::OsString)>,
    covered: Covered,
    pathspecs: Vec<String>,
}

/// Every setting a snapshot's git runs with: no hook, monitor or maintenance of
/// the repository's fires, no fetch can start, and the throwaway objects are
/// never flushed. The private index is in git's smallest form and unhashed: each
/// snapshot rewrites it whole, with the old one still there. What has a name of
/// its own to be turned off by is left to [`Snapshots::turn_programs_off`].
const SETTINGS: [&str; 12] = [
    "core.hooksPath=/dev/null",
    "core.fsmonitor=false",
    "core.splitIndex=false",
    "core.safecrlf=false",
    "core.quotePath=false",
    "core.fsync=none",
    "index.version=4",
    "index.skipHash=true",
    "gc.auto=0",
    "maintenance.auto=false",
    "protocol.allow=never",
    "advice.addEmbeddedRepo=false",
];

/// The caller's own git variables, which would point git somewhere else.
const CLEARED_ENV: [&str; 9] = [
    "GIT_DIR",
    "GIT_WORK_TREE",
    "GIT_INDEX_FILE",
    "GIT_OBJECT_DIRECTORY",
    "GIT_ALTERNATE_OBJECT_DIRECTORIES",
    "GIT_COMMON_DIR",
    "GIT_PREFIX",
    "GIT_EXTERNAL_DIFF",
    "GIT_LITERAL_PATHSPECS",
];

const DIFF: [&str; 10] = [
    "diff-tree",
    "-r",
    "-M",
    "--relative",
    "--no-ext-diff",
    "--no-textconv",
    "--no-color",
    "--submodule=short",
    "--src-prefix=a/",
    "--dst-prefix=b/",
];

impl Snapshots {
    fn open(plan: &CapturePlan, area: Area, deadline: Instant) -> Outcome<Self> {
        let cwd = resolved(&plan.cwd);
        let mut env = vec![
            ("GIT_OPTIONAL_LOCKS", "0".into()),
            ("GIT_NO_LAZY_FETCH", "1".into()),
            ("LC_ALL", "C".into()),
        ];
        if let Some(areas) = plan.sealed.as_ref().and_then(|sealed| sealed.live.parent()) {
            // A live area is no part of a repository its domain's root is in.
            env.push(("GIT_CEILING_DIRECTORIES", areas.as_os_str().to_owned()));
        }
        let own: Vec<PathBuf> = plan
            .own_files
            .iter()
            .chain(plan.sealed.iter().flat_map(|sealed| &sealed.own))
            .map(|path| resolved(path))
            .collect();
        let mut snapshots = Self {
            pathspecs: excluded(&cwd, &own, &plan.scratch_root()),
            area,
            cwd,
            settings: SETTINGS.map(str::to_string).to_vec(),
            programs_off: Vec::new(),
            env,
            // Until git names a repository.
            covered: Covered::OutsideGit { uncounted: own },
        };
        match snapshots.repository(deadline)? {
            Some([index, objects]) => {
                snapshots.covered = Covered::Repository { index };
                snapshots
                    .env
                    .push(("GIT_ALTERNATE_OBJECT_DIRECTORIES", as_alternate(&objects)));
            }
            None => {
                snapshots.within_covered_size(deadline)?;
                let repository = snapshots.area.dir.join("repository");
                let mut init = snapshots.git();
                init.args(["init", "--quiet", "--bare", "--template="])
                    .arg(&repository);
                snapshots.output(init, deadline)?;
                snapshots.settings.push("core.bare=false".to_string());
                snapshots.env.push(("GIT_DIR", repository.into_os_string()));
                let work_tree = snapshots.cwd.clone().into_os_string();
                snapshots.env.push(("GIT_WORK_TREE", work_tree));
            }
        }
        snapshots.private_index(deadline)?;
        Ok(snapshots)
    }

    /// The repository's index and object directory, or `None` outside git.
    fn repository(&self, deadline: Instant) -> Outcome<Option<[PathBuf; 2]>> {
        let mut asked = self.git();
        asked.args([
            "rev-parse",
            "--path-format=absolute",
            "--is-inside-work-tree",
        ]);
        asked.args(["--git-path", "index", "--git-path", "objects"]);
        let mut out = Vec::new();
        match self.run(asked, deadline, &mut |bytes| out.extend_from_slice(bytes))? {
            (Some(0), _) => {}
            (_, why) if why.contains("not a git repository") => return Ok(None),
            (_, why) => return Err(Trouble::Failed(why)),
        }
        let text = String::from_utf8_lossy(&out);
        let mut lines = text.lines();
        // A git directory itself, or a bare repository, has no work tree.
        if lines.next() != Some("true") {
            return Ok(None);
        }
        match (lines.next(), lines.next()) {
            (Some(index), Some(objects)) => Ok(Some([index.into(), objects.into()])),
            _ => Err(Trouble::Failed("git named no index".to_string())),
        }
    }

    /// Turn off every program git is configured to run now, whichever of its
    /// configuration files names it, so a snapshot starts none: content filters
    /// (Git LFS's writes to the repository), and hooks named in configuration,
    /// which `core.hooksPath` does not reach. Every call that writes the index or
    /// a tree can run one. Done again for each snapshot, since the turn can
    /// configure one.
    fn turn_programs_off(&mut self, deadline: Instant) -> Outcome<()> {
        let mut listed = self.git();
        listed.args([
            "config",
            "--null",
            "--name-only",
            "--get-regexp",
            "^(filter|hook)\\.",
        ]);
        let mut names = Vec::new();
        match self.run(listed, deadline, &mut |bytes| {
            names.extend_from_slice(bytes)
        })? {
            // Exit 1 means none is configured.
            (Some(0 | 1), _) => {}
            (_, why) => {
                return Err(Trouble::Failed(format!(
                    "git could not list the programs it is configured to run: {why}"
                )))
            }
        }
        let names = String::from_utf8(names).map_err(|_| {
            Trouble::Failed("a content filter's or hook's name is not UTF-8".to_string())
        })?;
        let mut off = Vec::new();
        for key in names.split('\0') {
            let Some((program, setting)) = key.rsplit_once('.') else {
                continue;
            };
            let turned_off = match (program.split_once('.'), setting) {
                (Some(("filter", _)), "clean" | "process") => format!("{program}.{setting}="),
                (Some(("filter", _)), "required") => format!("{program}.required=false"),
                (Some(("hook", _)), "command") => format!("{program}.enabled=false"),
                _ => continue,
            };
            // `-c` ends a setting's name at its first `=`, so this one would
            // stay on and run.
            if program.contains('=') {
                return Err(Trouble::Failed(
                    "a content filter or hook with `=` in its name cannot be turned off"
                        .to_string(),
                ));
            }
            off.push(turned_off);
        }
        // The names listed include those already turned off.
        off.sort();
        off.dedup();
        self.programs_off = off;
        Ok(())
    }

    /// Start the private index and object directory: the index begins as the real
    /// one, so a file unchanged since git last looked is never read again.
    fn private_index(&mut self, deadline: Instant) -> Outcome<()> {
        let index = self.area.dir.join("index");
        let objects = self.area.dir.join("objects");
        for path in [&index, &self.area.dir.join("index.lock")] {
            match fs::remove_file(path) {
                Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error.into()),
                _ => {}
            }
        }
        fs::create_dir_all(&objects)?;
        let begun = match &self.covered {
            Covered::Repository { index: real } => same_index(real, &index)?,
            Covered::OutsideGit { .. } => false,
        };
        self.env
            .retain(|(name, _)| !matches!(*name, "GIT_INDEX_FILE" | "GIT_OBJECT_DIRECTORY"));
        self.env.push(("GIT_INDEX_FILE", index.into_os_string()));
        self.env
            .push(("GIT_OBJECT_DIRECTORY", objects.into_os_string()));
        if begun {
            self.turn_programs_off(deadline)?;
            // The setting is for a new index only.
            let mut shrink = self.git();
            shrink.args(["update-index", "--index-version", "4"]);
            self.output(shrink, deadline)?;
        }
        Ok(())
    }

    /// A fresh first snapshot, after one that failed.
    fn start_over(&mut self, deadline: Instant) -> Outcome<TreeId> {
        self.private_index(deadline)?;
        self.take(deadline)
    }

    /// Take a snapshot: the id of the tree the working directory is now.
    fn take(&mut self, deadline: Instant) -> Outcome<TreeId> {
        self.within_covered_size(deadline)?;
        self.turn_programs_off(deadline)?;
        self.add(".", deadline)?;
        let tree = match self.write_tree(deadline) {
            // A merge conflict outside the working directory: settle it in the
            // private index from the files as they are.
            Err(Trouble::Failed(_)) => {
                self.add(":/", deadline)?;
                self.write_tree(deadline)?
            }
            settled => settled?,
        };
        TreeId::parse(&tree).ok_or_else(|| Trouble::Failed("git named no tree".to_string()))
    }

    /// Note in [`TAKEN`] a snapshot begun at `began`.
    fn note_taken(&self, began: Instant) {
        // Only a watcher is worse off without it.
        let _ = fs::File::options()
            .create(true)
            .append(true)
            .open(self.area.dir.join(TAKEN))
            .and_then(|mut taken| writeln!(taken, "{}", began.elapsed().as_millis()));
    }

    fn write_tree(&self, deadline: Instant) -> Outcome<Vec<u8>> {
        let mut write = self.git();
        // An object that is gone matters only if the file it held changes.
        write.args(["write-tree", "--missing-ok"]);
        self.output(write, deadline)
    }

    /// Stage everything under `pathspec` in the private index.
    fn add(&self, pathspec: &str, deadline: Instant) -> Outcome<()> {
        let mut add = self.git();
        add.args(["add", "-A", "--sparse", "--ignore-errors", "--", pathspec]);
        add.args(&self.pathspecs);
        match self.run(add, deadline, &mut |_| {})? {
            // Exit 1: a file could not be read, or a nested repository has no
            // commit to record, and everything else was staged.
            (Some(0 | 1), _) => Ok(()),
            (_, why) => Err(Trouble::Failed(why)),
        }
    }

    fn compare(
        &self,
        old: &TreeId,
        new: &TreeId,
        plan: &CapturePlan,
        deadline: Instant,
    ) -> Outcome<Compared> {
        if old == new {
            return Ok(None);
        }
        let mut listed = self.git_between_trees();
        listed
            .args(DIFF)
            .args(["--raw", "--numstat", "-z", &old.0, &new.0]);
        let list = ChangeList::parse(&self.output(listed, deadline)?)
            .ok_or_else(|| Trouble::Failed("git listed the changes in no known form".into()))?;
        if list.is_empty() {
            return Ok(None);
        }
        let mut collector = DiffCollector::new(list, &plan.redactor);
        let mut lines = Lines::default();
        let mut patch = self.git_between_trees();
        patch.args(DIFF).args(["--unified=3", "-p", &old.0, &new.0]);
        match self.run(patch, deadline, &mut |bytes| {
            lines.push(bytes, &mut |line| collector.line(line));
        })? {
            (Some(0), _) => {}
            (_, why) => return Err(Trouble::Failed(why)),
        }
        Ok(Some(plan.budget.finish(collector)))
    }

    /// Outside git, whether the directory is small enough to cover. Counting
    /// stops at the limit.
    fn within_covered_size(&self, deadline: Instant) -> Outcome<()> {
        let Covered::OutsideGit { uncounted } = &self.covered else {
            return Ok(());
        };
        let (mut files, mut bytes) = (0usize, 0u64);
        let mut directories = vec![self.cwd.clone()];
        while let Some(directory) = directories.pop() {
            // llmlint: ignore[changed_behavior_has_e2e] Only a file system that takes ten seconds to list at most a thousand entries reaches this, which a test could stage only with a slow mount of its own, as root. It ends in the same `TooSlow` the two never-finishing-snapshot journeys drive through git.
            if Instant::now() >= deadline {
                return Err(Trouble::TooSlow);
            }
            // An unreadable directory costs only its own files.
            for entry in fs::read_dir(directory).into_iter().flatten().flatten() {
                let path = entry.path();
                if is_snapshot_dir(&entry.file_name()) || uncounted.contains(&path) {
                    continue;
                }
                match entry.file_type() {
                    Ok(kind) if kind.is_dir() => {
                        if entry.file_name() != ".git" {
                            directories.push(path);
                        }
                    }
                    Ok(kind) => {
                        files += 1;
                        if kind.is_file() {
                            bytes += entry.metadata().map_or(0, |metadata| metadata.len());
                        }
                        if files > MAX_UNTRACKED_FILES || bytes > MAX_UNTRACKED_BYTES {
                            return Err(Trouble::NotCovered);
                        }
                    }
                    Err(_) => {}
                }
            }
        }
        Ok(())
    }

    fn git(&self) -> Command {
        let mut git = Command::new(process::resolve_program("git"));
        git.current_dir(&self.cwd);
        for name in CLEARED_ENV {
            git.env_remove(name);
        }
        for (name, value) in &self.env {
            git.env(name, value);
        }
        for setting in self.settings.iter().chain(&self.programs_off) {
            git.args(["-c", setting]);
        }
        git
    }

    /// A `git` that compares two snapshots and nothing else. Given the index it
    /// would read a file from the working directory wherever the index says it
    /// is unchanged, and the turn may write to it between the two.
    fn git_between_trees(&self) -> Command {
        let mut git = self.git();
        git.env("GIT_INDEX_FILE", self.area.dir.join("no-index"));
        git
    }

    /// Run `git` to its end: its exit code and what it complained of.
    fn run(
        &self,
        git: Command,
        deadline: Instant,
        take: &mut dyn FnMut(&[u8]),
    ) -> Outcome<(Option<i32>, String)> {
        match process::run_bounded(git, deadline, take)? {
            Bounded::Exited { code, stderr } => Ok((code, stderr)),
            Bounded::DeadlinePassed => Err(Trouble::TooSlow),
        }
    }

    /// [`Self::run`] for a `git` whose failure is one: what it printed.
    fn output(&self, git: Command, deadline: Instant) -> Outcome<Vec<u8>> {
        let mut out = Vec::new();
        match self.run(git, deadline, &mut |bytes| out.extend_from_slice(bytes))? {
            (Some(0), _) => Ok(out),
            (_, why) => Err(Trouble::Failed(why)),
        }
    }
}

/// Make `private`, which does not exist, the same index as `real`: another name
/// for it where that can be, since git replaces an index and never writes into
/// one, and else a copy. `false` when there is none, as in a repository with
/// nothing staged yet.
fn same_index(real: &Path, private: &Path) -> io::Result<bool> {
    // On Windows a file open under one name cannot be replaced under another,
    // so the agent's own git would fail. Git writes through a symbolic link, so
    // one is never another name for it.
    let plain = fs::symlink_metadata(real).is_ok_and(|metadata| metadata.is_file());
    if cfg!(unix) && plain && fs::hard_link(real, private).is_ok() {
        return Ok(true);
    }
    match fs::copy(real, private) {
        Ok(_) => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(error),
    }
    // Git takes a file changed after the index was written for one that may have
    // changed without its size or time showing it, and reads it. The copy keeps
    // the real index's time so it still does.
    let written = fs::metadata(real)?.modified()?;
    fs::File::options()
        .write(true)
        .open(private)?
        .set_modified(written)?;
    Ok(true)
}

/// The pathspecs that keep what is not the turn's work out of its snapshots:
/// `own` and any capture's snapshot directory under `scratch_root`, where they
/// lie inside `cwd`.
fn excluded(cwd: &Path, own: &[PathBuf], scratch_root: &Path) -> Vec<String> {
    let inside = |path: &Path| {
        let relative = path.strip_prefix(cwd).ok()?.to_str()?;
        Some(relative.replace(std::path::MAIN_SEPARATOR, "/"))
    };
    let mut specs: Vec<String> = own
        .iter()
        .filter_map(|path| inside(path))
        .filter(|relative| !relative.is_empty())
        .map(|relative| format!(":(exclude,literal){relative}"))
        .collect();
    let root = resolved(scratch_root);
    if let Some(relative) = inside(&root) {
        let mut pattern = String::new();
        for c in relative.chars() {
            if matches!(c, '*' | '?' | '[' | '\\') {
                pattern.push('\\');
            }
            pattern.push(c);
        }
        if !pattern.is_empty() {
            pattern.push('/');
        }
        specs.push(format!(":(exclude,glob){pattern}{PREFIX}{TAG}*/**"));
    }
    specs
}

/// An object directory as the list-valued variable that names it holds it: in
/// quotes when the separator is in its path.
fn as_alternate(objects: &Path) -> std::ffi::OsString {
    match objects.to_str() {
        Some(path) if cfg!(unix) && path.contains([':', '"']) => {
            format!("\"{}\"", path.replace('\\', "\\\\").replace('"', "\\\"")).into()
        }
        _ => objects.as_os_str().to_owned(),
    }
}

/// The most of one line that is ever kept: more than an event may carry, so
/// what a cut line belongs to is left out as too large.
const MAX_LINE: usize = 2 * crate::domain::file_changes::MAX_EVENT_DIFF_BYTES;

/// Splits chunks of output into lines, dropping what a line has past
/// [`MAX_LINE`], so a file of one huge line costs little memory.
#[derive(Default)]
struct Lines {
    line: Vec<u8>,
}

impl Lines {
    fn push(&mut self, bytes: &[u8], take: &mut dyn FnMut(&[u8])) {
        for piece in bytes.split_inclusive(|byte| *byte == b'\n') {
            let room = MAX_LINE.saturating_sub(self.line.len());
            self.line.extend_from_slice(&piece[..piece.len().min(room)]);
            if piece.ends_with(b"\n") {
                take(&self.line);
                self.line.clear();
            }
        }
    }
}

/// The redactor a turn's changes pass through: it holds every value under a
/// credential-shaped name in this process's environment and in the one the
/// harness gets, on top of the shapes a token is known by.
pub(crate) fn redactor<'a>(agent_env: impl IntoIterator<Item = &'a (String, String)>) -> Redactor {
    let own = std::env::vars_os().map(|(name, value)| {
        (
            name.to_string_lossy().into_owned(),
            value.to_string_lossy().into_owned(),
        )
    });
    own.chain(agent_env.into_iter().cloned())
        .filter(|(name, _)| {
            let name = name.to_ascii_uppercase();
            onemessagebus::CREDENTIAL_WORDS
                .iter()
                .any(|word| name.contains(word))
        })
        .fold(Redactor::new(), |redactor, (_, value)| {
            redactor.with_secret(value)
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tree_id_is_a_whole_object_id_and_nothing_else() {
        for digits in [40, 64] {
            let id = "0a".repeat(digits / 2);
            assert_eq!(
                TreeId::parse(format!("{id}\n").as_bytes()),
                Some(TreeId(id))
            );
        }
        let (short, other) = ("a".repeat(39), "g".repeat(40));
        for bad in ["", "\n", "-p", &short, &other] {
            assert_eq!(TreeId::parse(bad.as_bytes()), None, "{bad:?}");
        }
        assert_eq!(TreeId::parse(&[0xff; 40]), None);
    }

    #[test]
    fn what_is_not_the_turns_is_excluded_only_where_it_lies_inside() {
        // Resolved as a capture's is: Windows puts the drive before it.
        let cwd = &resolved(Path::new("/live"));
        let own = [cwd.join("harness"), PathBuf::from("/elsewhere")];
        assert_eq!(
            excluded(cwd, &own, &cwd.join("t[m]p")),
            [
                ":(exclude,literal)harness".to_string(),
                format!(":(exclude,glob)t\\[m]p/{PREFIX}{TAG}*/**"),
            ]
        );
        assert_eq!(
            excluded(cwd, &[], cwd),
            [format!(":(exclude,glob){PREFIX}{TAG}*/**")]
        );
        assert!(excluded(cwd, &[], Path::new("/tmp-of-the-host")).is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn a_private_index_never_leads_git_to_the_real_one() {
        let scratch = ScratchDir::new("same-index").unwrap();
        let [real, link, private] = ["real", "link", "private"].map(|name| scratch.join(name));
        assert!(!same_index(&real, &private).unwrap());
        fs::write(&real, "entries").unwrap();
        std::os::unix::fs::symlink(&real, &link).unwrap();
        for named in [&real, &link] {
            assert!(same_index(named, &private).unwrap());
            assert!(fs::symlink_metadata(&private).unwrap().is_file());
            assert_eq!(fs::read(&private).unwrap(), b"entries");
            fs::remove_file(&private).unwrap();
        }
    }

    #[cfg(unix)]
    #[test]
    fn an_object_directory_with_a_separator_in_its_path_is_quoted() {
        assert_eq!(as_alternate(Path::new("/a/b")), "/a/b");
        assert_eq!(as_alternate(Path::new("/a:b/\"c")), "\"/a:b/\\\"c\"");
    }

    #[test]
    fn one_huge_line_is_cut_and_the_next_is_whole() {
        let mut lines = Lines::default();
        let mut seen = Vec::new();
        let mut push = |bytes: &[u8]| lines.push(bytes, &mut |line| seen.push(line.len()));
        push(&vec![b'x'; MAX_LINE]);
        push(b"more of it\nne");
        push(b"xt\n");
        assert_eq!(seen, [MAX_LINE, 5]);
    }

    #[test]
    fn a_leftover_is_told_from_a_directory_in_use_by_its_lock() {
        let root = ScratchDir::new("reclaim-changes").unwrap();
        let held = Area::create(root.path()).unwrap();
        let leftover = root.join(format!("{PREFIX}{TAG}left"));
        fs::create_dir(&leftover).unwrap();
        fs::write(leftover.join(OWNER_LOCK), "").unwrap();
        // Its owner may be about to lock it.
        let unlocked = root.join(format!("{PREFIX}{TAG}new"));
        fs::create_dir(&unlocked).unwrap();
        let unrelated = root.join("file-changes-of-someone-else");
        fs::create_dir(&unrelated).unwrap();
        reclaim_under(root.path());
        assert!(!leftover.exists());
        assert!(held.dir.path().exists() && unlocked.exists() && unrelated.exists());
    }

    #[test]
    fn turns_that_end_together_never_spend_the_same_room_twice() {
        let redactor = Redactor::new();
        let section = format!("diff --git a/f b/f\n{}\n", "x".repeat(300));
        let ends = || {
            let list = b":100644 100644 a b M\0f\x001\t0\tf\0";
            let mut collector = DiffCollector::new(ChangeList::parse(list).unwrap(), &redactor);
            for line in section.split_inclusive('\n') {
                collector.line(line.as_bytes());
            }
            collector
        };
        for _ in 0..50 {
            // Room for three of the eight.
            let budget = SessionBudget(Mutex::new(3 * section.len() + 1));
            let together = std::sync::Barrier::new(8);
            let kept: usize = std::thread::scope(|scope| {
                let turns: Vec<_> = (0..8)
                    .map(|_| {
                        scope.spawn(|| {
                            let collector = ends();
                            together.wait();
                            budget.finish(collector).1.map_or(0, |diff| diff.len())
                        })
                    })
                    .collect();
                turns.into_iter().map(|turn| turn.join().unwrap()).sum()
            });
            assert_eq!(kept, 3 * section.len());
        }
    }

    #[test]
    fn a_credential_named_value_of_either_environment_is_held() {
        let agent = [
            (
                "SERVICE_TOKEN".to_string(),
                "agent-only-4471-value".to_string(),
            ),
            ("EDITOR".to_string(), "an-ordinary-value".to_string()),
        ];
        let held = redactor(&agent);
        let out = held.redact("agent-only-4471-value an-ordinary-value");
        assert!(!out.contains("agent-only-4471-value"), "{out}");
        assert!(out.contains("an-ordinary-value"), "{out}");
    }
}
