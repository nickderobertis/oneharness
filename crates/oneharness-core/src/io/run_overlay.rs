//! The per-run overlay a run-level allowlist reaches a harness through.
//!
//! Some harnesses read their permission rules only from their own home
//! directory: Codex honours an exec-policy rule only from `$CODEX_HOME/rules/`
//! (`spike-command-grant`). Writing the run's rule there would grant every
//! session of that user; writing it nowhere would grant nothing. So a granted
//! run gets a directory of its own under oneharness's per-user state directory
//! ([`overlay_root`]) — outside the project and every harness home — and the
//! harness is pointed at a home built inside it whose entries link back to the
//! real home's. Not under the temp dir: codex-cli 0.159.2 refuses to create its
//! PATH helpers (`apply_patch`, its sandbox launcher) for a `CODEX_HOME` there,
//! which an ungranted run of the same home has.
//!
//! What makes the overlay the run's alone:
//!
//! - **It is removed when the run ends** — on success, failure, timeout, and an
//!   interrupt the run's signal handler turns into a cancellation — because a
//!   [`RunOverlay`] removes its directory when dropped.
//! - **An orphan is reclaimed.** A run killed before it could clean up (SIGKILL)
//!   leaves its directory behind with its owner lock released; the next
//!   `oneharness run` finds it with [`reclaim_orphans`], stops every process
//!   that still carries its [`MARKER_ENV`], returns what the harness recorded to
//!   the real home, and removes it. A live run's lock is held, so a run beside
//!   it is never touched.
//! - **What the harness records lands in the real home.** Every entry is a
//!   symlink, so sessions, logs, the login (`auth.json`, which Codex resolves
//!   through the link and renames over its target) and every other file are
//!   written in place. A file the harness creates or replaces at the home's top
//!   level is moved into the real home when the run ends (`CodexHome::sweep`).
//!
//! The one exception is Codex's thread index (`state_<n>.sqlite`). Its rows
//! store each rollout's absolute path, which Codex builds from `CODEX_HOME`
//! without resolving links, and codex-cli 0.159.2 refuses to resume a thread
//! whose stored path no longer exists ("no rollout found for thread id"). So
//! the overlay keeps its own index, seeded from one Codex builds over an empty
//! home (already backfilled, so it never rescans the real `sessions/` tree),
//! and after the turn [`RunOverlay::repair_threads`] asks a Codex app-server on the real
//! home to read each thread the run touched: finding no row, Codex locates the
//! rollout under the real `sessions/` and writes the row with its real path.
//!
//! On Windows an entry is linked without the privilege a symbolic link there
//! needs: a directory by a junction, which Codex writes through as it would a
//! symlink, and a file by a hard link (a copy where the overlay and the home
//! are on different volumes). Codex replaces `auth.json` by renaming a new
//! file over it, which on a hard link replaces only the overlay's entry, so
//! the login stays where it was until the sweep returns the new file to the
//! real home, as it returns any file Codex created or replaced. So Windows
//! opens an overlay for an unsealed Codex run's guard beside a declared
//! domain, as Linux and macOS do; its run-level grant's rules file is
//! withheld there (`domain::grant::platform_withheld_reason_for`), unproven
//! against the real Codex on Windows.

use std::fs;
use std::io::{self, BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use fs2::FileExt;
use serde_json::{json, Value};
use wait_timeout::ChildExt;

use crate::domain::dialogue;
use crate::domain::grant::RUN_RULES_FILE;
use crate::io::marked_processes::{self, ProcessMarker};
use crate::io::scratch::{ScratchDir, PREFIX};

/// The environment variable every process an overlay's run starts carries,
/// whose value is the overlay directory's name: how [`reclaim_orphans`] finds
/// a killed run's harness, which may have outlived it.
pub const MARKER_ENV: &str = "ONEHARNESS_RUN_OVERLAY";

/// What `--print-command` shows in place of the overlay directory a run would
/// create: a dry run creates nothing on disk.
pub const PLANNED_OVERLAY: &str = "<run-overlay>";

/// The scratch tag every overlay directory's name opens with, after
/// [`PREFIX`].
const TAG: &str = "run-overlay-";

/// The path under oneharness's per-user state directory every overlay is made
/// in, one component per entry.
const ROOT_COMPONENTS: [&str; 2] = ["oneharness", "run-overlays"];

/// The file inside an overlay its owning run holds an exclusive lock on for
/// the run's lifetime.
const OWNER_LOCK: &str = "owner.lock";

/// The file recording the real Codex home an overlay's home links into, read
/// back when an orphan is reclaimed.
const REAL_HOME_FILE: &str = "real-codex-home";

/// Where a granted Codex's `CODEX_HOME` sits inside its overlay. A run builds
/// it here and reclaiming an orphan sweeps it from here, possibly in a later
/// oneharness, so both must name the same place.
const CODEX_HOME_DIR: &str = "codex-home";

/// The hooks file Codex reads at its home's top level.
const RUN_HOOKS_FILE: &str = "hooks.json";

/// The file inside an overlay recording that its home's [`RUN_HOOKS_FILE`] is
/// the run's own, so a sweep (this run's, or a later one reclaiming it as an
/// orphan) never returns it to the real home.
const RUN_HOOKS_MARKER: &str = "run-hooks";

/// How long an overlay with no owner lock yet may exist before it counts as
/// an orphan (a run killed between creating the directory and locking it).
const UNLOCKED_GRACE: Duration = Duration::from_secs(60);

/// How long one helper app-server exchange may take before it is abandoned:
/// a real Codex answers it in about 0.1-0.3 s, so a helper this slow is
/// stuck, and the turn it serves must not wait on it longer.
const HELPER_DEADLINE: Duration = Duration::from_secs(5);

/// One granted run's overlay directory: locked while it lives, removed when
/// dropped.
#[derive(Debug)]
pub struct RunOverlay {
    // Field order is drop order: the lock is released (and its file handle
    // closed, which Windows needs) before the directory is removed.
    _lock: fs::File,
    codex: Option<CodexHome>,
    dir: ScratchDir,
}

impl RunOverlay {
    /// Create and lock a fresh overlay directory.
    ///
    /// # Errors
    ///
    /// Creating the directory or its lock file failed.
    pub fn create() -> io::Result<RunOverlay> {
        let root = overlay_root().ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::NotFound,
                "no per-user state directory (`$XDG_STATE_HOME`, or `$HOME`) to hold a run overlay",
            )
        })?;
        RunOverlay::create_in(&root)
    }

    /// [`RunOverlay::create`], under an explicit root.
    ///
    /// # Errors
    ///
    /// As [`RunOverlay::create`].
    pub fn create_in(root: &Path) -> io::Result<RunOverlay> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.subsec_nanos());
        let tag = format!("{TAG}{}{nanos:x}", NEXT.fetch_add(1, Ordering::Relaxed));
        create_private_dir(root)?;
        let dir = ScratchDir::under(root, &tag)?;
        let lock = fs::File::create(dir.join(OWNER_LOCK))?;
        lock.lock_exclusive()?;
        Ok(RunOverlay {
            _lock: lock,
            codex: None,
            dir,
        })
    }

    /// The overlay directory.
    #[must_use]
    pub fn path(&self) -> &Path {
        self.dir.path()
    }

    /// The `(name, value)` every process of this run carries.
    #[must_use]
    pub fn marker(&self) -> (String, String) {
        (MARKER_ENV.to_string(), dir_name(self.dir.path()))
    }

    /// Build the Codex home this run is pointed at, linking every entry of
    /// `real` but its `rules/` and thread index, with `rules/` linking each of
    /// the real home's rule files beside one file holding `rules_text`.
    ///
    /// # Errors
    ///
    /// Reading the real home or creating a link failed.
    pub fn codex_home(&mut self, real: &Path, rules_text: &str) -> io::Result<PathBuf> {
        let home = self.dir.join(CODEX_HOME_DIR);
        fs::create_dir_all(&home)?;
        if let Some(real) = real.to_str() {
            fs::write(self.dir.join(REAL_HOME_FILE), real)?;
        }
        for entry in fs::read_dir(real)? {
            let name = entry?.file_name();
            let text = name.to_string_lossy();
            if text == "rules" || is_thread_index(&text) {
                continue;
            }
            overlay_entry(&real.join(&name), &home.join(&name))?;
        }
        let rules = home.join("rules");
        fs::create_dir_all(&rules)?;
        // A home with no `rules/` has no user rule to carry. Any other failure
        // to read it, or a user file under the run's own rules file name,
        // stops the overlay: building one without every user rule file would
        // drop their `forbidden` rules while adding the run's allows.
        match fs::read_dir(real.join("rules")) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
            Ok(entries) => {
                for entry in entries {
                    let name = entry?.file_name();
                    let user = real.join("rules").join(&name);
                    if name == RUN_RULES_FILE {
                        return Err(io::Error::new(
                            io::ErrorKind::AlreadyExists,
                            format!(
                                "the Codex home's own `{}` has the name of the run's rules \
                                 file, so the overlay cannot carry it beside the run's rules",
                                user.display()
                            ),
                        ));
                    }
                    overlay_entry(&user, &rules.join(&name))?;
                }
            }
        }
        fs::write(rules.join(RUN_RULES_FILE), rules_text)?;
        self.codex = Some(CodexHome {
            home: home.clone(),
            real: real.to_path_buf(),
        });
        Ok(home)
    }

    /// Give the overlay home a `hooks.json` of the run's own, in place of
    /// its link to the real home's. It stays behind when the home is swept.
    ///
    /// # Errors
    ///
    /// The home was not built yet, or writing the file failed.
    pub fn codex_hooks(&mut self, text: &str) -> io::Result<()> {
        let codex = self
            .codex
            .as_ref()
            .ok_or_else(|| io::Error::other("the overlay has no Codex home"))?;
        let hooks = codex.home.join(RUN_HOOKS_FILE);
        match fs::remove_file(&hooks) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
            _ => {}
        }
        fs::write(self.dir.join(RUN_HOOKS_MARKER), "")?;
        fs::write(hooks, text)
    }

    /// Seed the overlay home's thread index with one `bin` builds over an
    /// empty home, so the run never backfills the real `sessions/` tree. Only
    /// when the real home keeps an index. Every way a seed can fail — the
    /// template directory, the helper's exchange, reading or copying what it
    /// built — takes one path: a warning on stderr, no partial index in the
    /// home, and Codex indexing what it finds, slower but correct. The
    /// journey `a_helper_that_refuses_answers_badly_or_never_answers_leaves_the_turn_whole`
    /// drives that path.
    pub fn seed_thread_index(&self, launch: &HelperLaunch<'_>) {
        let Some(codex) = self.codex.as_ref().filter(|codex| codex.indexed()) else {
            return;
        };
        let template = self.dir.join("thread-index-seed");
        let seeded = self.build_seed(launch, &template, &codex.home);
        let _ = fs::remove_dir_all(&template);
        if let Err(error) = seeded {
            eprintln!(
                "oneharness: warning: could not build the run overlay's Codex thread index \
                 ({error}); Codex will index the home itself"
            );
        }
    }

    fn build_seed(
        &self,
        launch: &HelperLaunch<'_>,
        template: &Path,
        home: &Path,
    ) -> Result<(), String> {
        fs::create_dir_all(template).map_err(|error| error.to_string())?;
        exchange(launch, template, self.marker(), &[seed_request()])?;
        copy_thread_index(template, home).map_err(|error| error.to_string())
    }

    /// After a granted Codex turn has ended, have a Codex app-server on the
    /// real home read each thread the run touched, so the real thread index
    /// holds it under its real rollout path. Best-effort: a thread Codex has no
    /// row for is still found by resume, which writes the row itself.
    pub fn repair_threads(&self, launch: &HelperLaunch<'_>, threads: &[String]) {
        let Some(codex) = self.codex.as_ref().filter(|codex| codex.indexed()) else {
            return;
        };
        if threads.is_empty() {
            return;
        }
        let requests: Vec<(&str, Value)> = threads
            .iter()
            .map(|thread| repair_request(thread))
            .collect();
        if let Err(error) = exchange(launch, &codex.real, self.marker(), &requests) {
            eprintln!(
                "oneharness: warning: could not record the granted run's Codex thread in the \
                 real home's index ({error}); resuming it still finds it"
            );
        }
    }

    /// Return what the harness created or replaced at the overlay home's top
    /// level (and in its `rules/`) to the real home now, while the overlay
    /// stays. Dropping the overlay sweeps again, which finds nothing new.
    pub fn sweep_now(&self) {
        if let Some(codex) = &self.codex {
            codex.sweep();
        }
    }

    /// Return what the harness recorded at the home's top level to the real
    /// home, then remove the overlay. Dropping the overlay does the same, but
    /// leaves the shared root behind.
    pub fn finish(self) {
        self.retire();
    }
}

impl Drop for RunOverlay {
    fn drop(&mut self) {
        if let Some(codex) = &self.codex {
            codex.sweep();
        }
    }
}

impl RunOverlay {
    /// Remove the overlay now, and with it the shared root if no other run
    /// holds one there. The `ScratchDir` field would remove the directory
    /// anyway as it drops; the root can only follow once it has.
    fn retire(self) {
        let root = self.dir.path().parent().map(Path::to_path_buf);
        drop(self);
        if let Some(root) = root {
            remove_root_if_empty(&root);
        }
    }
}

/// How a helper Codex app-server is launched: the run's own executable and
/// launch settings, its environment, and its working directory.
#[derive(Debug, Clone)]
pub struct HelperLaunch<'a> {
    pub bin: &'a str,
    /// The argv after the executable (`app-server` and its launch settings).
    pub args: &'a [String],
    pub env: &'a [(String, String)],
    pub env_remove: &'a [String],
    pub cwd: Option<&'a Path>,
}

#[derive(Debug)]
struct CodexHome {
    home: PathBuf,
    real: PathBuf,
}

impl CodexHome {
    /// Whether the real home keeps a thread index. One that does not has
    /// nothing to seed from or repair: Codex indexes it on its next run, as it
    /// would after an ungranted one.
    fn indexed(&self) -> bool {
        fs::read_dir(&self.real).is_ok_and(|entries| {
            entries
                .flatten()
                .any(|entry| is_thread_index(&entry.file_name().to_string_lossy()))
        })
    }

    /// Move every entry Codex created or replaced (a regular file or
    /// directory where a link was, or a new name) into the real home. The
    /// overlay's own thread index and run rules stay behind.
    fn sweep(&self) {
        let own_hooks = self
            .home
            .parent()
            .is_some_and(|overlay| overlay.join(RUN_HOOKS_MARKER).exists());
        sweep_dir(&self.home, &self.real, &|name| {
            name == "rules" || is_thread_index(name) || (own_hooks && name == RUN_HOOKS_FILE)
        });
        sweep_dir(
            &self.home.join("rules"),
            &self.real.join("rules"),
            &|name| name == RUN_RULES_FILE,
        );
    }
}

/// The request that has Codex build its thread index over a home: Codex's
/// `thread/list` with no filter. Its params are held to the checked-in
/// `ThreadListParams` snapshot, which scripts/check-codex-usage-schema.sh
/// holds to the installed Codex.
fn seed_request() -> (&'static str, Value) {
    ("thread/list", json!({}))
}

/// The request that has Codex record `thread` in a home's thread index:
/// Codex's `thread/read`, held to the `ThreadReadParams` snapshot as
/// [`seed_request`] is to its own.
fn repair_request(thread: &str) -> (&'static str, Value) {
    ("thread/read", json!({ "threadId": thread }))
}

fn sweep_dir(from: &Path, to: &Path, keep: &dyn Fn(&str) -> bool) {
    let Ok(entries) = fs::read_dir(from) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        if keep(&name.to_string_lossy()) {
            continue;
        }
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        if kind.is_symlink() {
            continue;
        }
        if let Err(error) =
            fs::create_dir_all(to).and_then(|()| move_into(&entry.path(), &to.join(&name)))
        {
            eprintln!(
                "oneharness: warning: could not return `{}` from the run overlay to `{}`: {error}",
                entry.path().display(),
                to.display()
            );
        }
    }
}

/// Move `from` to `to`, replacing a file there and merging into a directory
/// there, across filesystems when a rename cannot. No link is followed, at
/// either end: one at `from` is moved as the link it is (to decide neither
/// whether it is a directory nor what to copy), and one at `to` is replaced as
/// Codex replaced that entry. So a link Codex left can neither empty its
/// target into the real home nor read outside the overlay, and a link in the
/// real home is never written through.
fn move_into(from: &Path, to: &Path) -> io::Result<()> {
    let from_meta = fs::symlink_metadata(from)?;
    let from_dir = from_meta.is_dir();
    let mut to_meta = fs::symlink_metadata(to).ok();
    if let Some(meta) = to_meta.as_ref().filter(|meta| meta.is_symlink()) {
        remove_link(to, link_kind(meta))?;
        to_meta = None;
    }
    let to_dir = to_meta.as_ref().is_some_and(fs::Metadata::is_dir);
    if from_dir && to_dir {
        move_entries(from, to)?;
        return fs::remove_dir_all(from);
    }
    if to_dir {
        return Err(io::Error::other("a directory is in the way"));
    }
    if fs::rename(from, to).is_ok() {
        return Ok(());
    }
    if from_dir {
        fs::create_dir(to)?;
        move_entries(from, to)?;
        return fs::remove_dir_all(from);
    }
    if to_meta.is_some() {
        fs::remove_file(to)?;
    }
    if from_meta.is_symlink() {
        relink(&fs::read_link(from)?, to, link_kind(&from_meta))?;
    } else {
        fs::copy(from, to)?;
    }
    fs::remove_file(from)
}

/// [`move_into`] each entry of the directory `from` into `to`, in name order
/// so the outcome does not depend on how a filesystem lists a directory. An
/// entry that cannot be returned (a link where the real home keeps a
/// directory) does not stop its siblings: every other entry is still moved,
/// and the first error is reported once they are.
fn move_entries(from: &Path, to: &Path) -> io::Result<()> {
    let mut names: Vec<_> = fs::read_dir(from)?
        .map(|entry| entry.map(|e| e.file_name()))
        .collect::<io::Result<_>>()?;
    names.sort();
    let mut first_error = None;
    for name in names {
        if let Err(error) = move_into(&from.join(&name), &to.join(&name)) {
            first_error.get_or_insert(error);
        }
    }
    first_error.map_or(Ok(()), Err)
}

/// Whether `name` is part of Codex's thread index (`state_<n>.sqlite` and its
/// SQLite companions), which an overlay keeps for itself.
#[must_use]
pub fn is_thread_index(name: &str) -> bool {
    let Some(rest) = name.strip_prefix("state_") else {
        return false;
    };
    let digits = rest.chars().take_while(char::is_ascii_digit).count();
    if digits == 0 {
        return false;
    }
    matches!(
        &rest[digits..],
        ".sqlite" | ".sqlite-wal" | ".sqlite-shm" | ".sqlite-journal"
    )
}

/// Where every run's overlay directory is made: oneharness's per-user state
/// directory (`$XDG_STATE_HOME`, else `~/.local/state`) under
/// `oneharness/run-overlays`. `None` when neither is set, or the one that
/// is names a relative path (which would land under whatever directory the
/// run started in, as the XDG spec has such a value ignored): then there is
/// no directory of oneharness's own to make one in (the host temp dir is
/// shared, not oneharness's to restrict, and codex-cli refuses its helpers
/// for a home there), so no overlay is made and a Codex grant is withheld.
#[must_use]
pub fn overlay_root() -> Option<PathBuf> {
    let state = crate::io::server_pool::state_dir().filter(|dir| dir.is_absolute());
    state.map(|dir| {
        ROOT_COMPONENTS
            .iter()
            .fold(dir, |path, part| path.join(part))
    })
}

/// `dir`, created if missing, readable by its owner alone: mode 0700 on
/// Unix, an owner-only protected DACL on Windows.
fn create_private_dir(dir: &Path) -> io::Result<()> {
    fs::create_dir_all(dir)?;
    crate::io::confidentiality::restrict_to_owner(dir)
}

/// Reclaim every overlay whose run is gone.
///
/// Called as a run starts. Returns the overlays it removed.
pub fn reclaim_orphans() -> Vec<PathBuf> {
    let Some(root) = overlay_root() else {
        return Vec::new();
    };
    let reclaimed = reclaim_under(&root);
    remove_root_if_empty(&root);
    reclaimed
}

/// The shared root is the last thing a run's overlay leaves; once no run
/// holds one it goes too. Best-effort: a sibling run that has just made its
/// overlay keeps it (removing a non-empty directory fails).
fn remove_root_if_empty(root: &Path) {
    if root != std::env::temp_dir() {
        let _ = fs::remove_dir(root);
    }
}

fn reclaim_under(root: &Path) -> Vec<PathBuf> {
    let prefix = format!("{PREFIX}{TAG}");
    let Ok(entries) = fs::read_dir(root) else {
        return Vec::new();
    };
    let mut reclaimed = Vec::new();
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if !name.starts_with(&prefix) || !entry.file_type().is_ok_and(|t| t.is_dir()) {
            continue;
        }
        let dir = entry.path();
        let lock = match fs::OpenOptions::new()
            .write(true)
            .open(dir.join(OWNER_LOCK))
        {
            Ok(lock) => lock,
            // No lock file: a run killed between making its directory and
            // locking it. Proven by `only_an_overlay_whose_owner_is_gone_is_
            // reclaimed` rather than end to end, because that window is the
            // few instructions inside `RunOverlay::create`, which no signal a
            // journey sends through the CLI can be aimed at.
            Err(_) => {
                let young = entry
                    .metadata()
                    .and_then(|m| m.modified())
                    .ok()
                    .and_then(|t| t.elapsed().ok())
                    .is_none_or(|age| age < UNLOCKED_GRACE);
                if young {
                    continue;
                }
                reclaim(&dir, &name);
                if !dir.exists() {
                    reclaimed.push(dir);
                }
                continue;
            }
        };
        if lock.try_lock_exclusive().is_err() {
            continue;
        }
        reclaim(&dir, &name);
        drop(lock);
        let _ = fs::remove_dir_all(&dir);
        if !dir.exists() {
            reclaimed.push(dir);
        }
    }
    reclaimed
}

fn reclaim(dir: &Path, name: &str) {
    let marker = ProcessMarker {
        name: MARKER_ENV.to_string(),
        value: name.to_string(),
    };
    let _ = marked_processes::stop_marked(&marker, Duration::from_secs(2));
    if let Some(real) = recorded_real_home(dir) {
        CodexHome {
            home: dir.join(CODEX_HOME_DIR),
            real,
        }
        .sweep();
    }
    let _ = fs::remove_dir_all(dir);
}

/// The real home an orphan recorded, only when the record is one a sweep may
/// write into: an absolute path to a directory that every link of the
/// orphan's home points into. Anything else — a corrupt or foreign record —
/// returns nothing to anywhere, and the orphan is only removed.
///
/// Proven by the unit test beside it rather than end to end: a corrupt record
/// arises only when something outside oneharness rewrites a file inside its
/// private state directory, which no interface of oneharness can produce, so a
/// journey would have to forge the same file this test writes.
fn recorded_real_home(dir: &Path) -> Option<PathBuf> {
    let recorded = PathBuf::from(fs::read_to_string(dir.join(REAL_HOME_FILE)).ok()?);
    if !recorded.is_absolute() {
        return None;
    }
    // Containment on resolved paths: a `..` or a further link in a target
    // cannot pass for the home lexically and resolve outside it.
    let real = fs::canonicalize(&recorded)
        .ok()
        .filter(|real| real.is_dir())?;
    let mut links = 0;
    for entry in fs::read_dir(dir.join(CODEX_HOME_DIR)).ok()?.flatten() {
        if entry.file_type().is_ok_and(|kind| kind.is_symlink()) {
            let target = fs::canonicalize(fs::read_link(entry.path()).ok()?).ok()?;
            if !target.starts_with(&real) {
                return None;
            }
            links += 1;
        } else if cfg!(windows) && same_file(&entry.path(), &real.join(entry.file_name())) {
            // On Windows a file entry is a hard link: one that is still the
            // real home's own file vouches for it as a link would.
            links += 1;
        }
    }
    (links > 0).then_some(recorded)
}

/// Whether `a` and `b` are one file (a hard link of the other): the same
/// volume and file index. `false` when either cannot be read.
#[cfg(windows)]
fn same_file(a: &Path, b: &Path) -> bool {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION,
    };
    let identity = |path: &Path| {
        let file = fs::File::open(path).ok()?;
        // SAFETY: an all-zero `BY_HANDLE_FILE_INFORMATION` is a valid value
        // of the plain-data struct the call fills in.
        let mut info: BY_HANDLE_FILE_INFORMATION = unsafe { std::mem::zeroed() };
        // SAFETY: the handle is `file`'s, open for the call, and `info` is a
        // valid place for the answer.
        let read = unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) };
        (read != 0).then_some((
            info.dwVolumeSerialNumber,
            info.nFileIndexHigh,
            info.nFileIndexLow,
        ))
    };
    matches!((identity(a), identity(b)), (Some(a), Some(b)) if a == b)
}

/// Hard links are made only on Windows, so nothing else asks.
#[cfg(not(windows))]
fn same_file(_: &Path, _: &Path) -> bool {
    false
}

fn dir_name(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// `link`, an overlay home's entry, made to reach the real home's `target`:
/// a symbolic link on Unix.
#[cfg(unix)]
fn overlay_entry(target: &Path, link: &Path) -> io::Result<()> {
    std::os::unix::fs::symlink(target, link)
}

/// What a link names, as Windows records it on the link itself: a directory
/// (a junction or directory symbolic link) or a file. A Unix link has no kind
/// of its own and reads as [`LinkKind::File`], which it is recreated as alike.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LinkKind {
    #[cfg_attr(
        not(windows),
        expect(
            dead_code,
            reason = "a Unix link records no kind; only Windows reads one"
        )
    )]
    Directory,
    File,
}

fn link_kind(meta: &fs::Metadata) -> LinkKind {
    #[cfg(windows)]
    {
        use std::os::windows::fs::FileTypeExt;
        if meta.file_type().is_symlink_dir() {
            return LinkKind::Directory;
        }
    }
    let _ = meta;
    LinkKind::File
}

/// Remove the link at `path` itself, never its target: on Windows a link to
/// a directory (a junction or directory symbolic link) is removed as the
/// directory entry it is, which `remove_file` refuses with access denied.
fn remove_link(path: &Path, kind: LinkKind) -> io::Result<()> {
    match kind {
        LinkKind::Directory => fs::remove_dir(path),
        LinkKind::File => fs::remove_file(path),
    }
}

/// `link` made as the link a moved one was (`target` as it read, `kind` what
/// it named), never by following it: a symbolic link on Unix; on Windows a
/// junction to a directory, else a file symbolic link (which may need a
/// privilege the run lacks, and then is reported).
fn relink(target: &Path, link: &Path, kind: LinkKind) -> io::Result<()> {
    #[cfg(windows)]
    {
        match kind {
            LinkKind::Directory => junction(target, link),
            LinkKind::File => std::os::windows::fs::symlink_file(target, link),
        }
    }
    #[cfg(not(windows))]
    {
        let _ = kind;
        std::os::unix::fs::symlink(target, link)
    }
}

/// `link`, an overlay home's entry, made to reach the real home's `target`
/// with no privilege: a junction to a directory, a hard link to a file, else
/// a copy of it (a hard link cannot cross volumes).
#[cfg(windows)]
fn overlay_entry(target: &Path, link: &Path) -> io::Result<()> {
    overlay_entry_with(target, link, |target, link| fs::hard_link(target, link))
}

/// [`overlay_entry`] with the hard link made by `hard_link`, so the copy a
/// failed one falls back to is reachable from a test on one volume. A copy
/// is a plain file in the overlay home like a hard link, so what the run
/// wrote to it is returned to the real home at [`RunOverlay::finish`] by the
/// same sweep. No journey can reach the fallback: a hosted runner has one
/// volume, so every hard link there succeeds. It is proven through this seam
/// by `a_copied_entry_is_returned_like_a_hard_linked_one`, and the sweep it
/// shares by the Windows overlay run in `run_allowlist_platform`.
#[cfg(windows)]
fn overlay_entry_with(
    target: &Path,
    link: &Path,
    hard_link: impl FnOnce(&Path, &Path) -> io::Result<()>,
) -> io::Result<()> {
    if fs::metadata(target)?.is_dir() {
        return junction(target, link);
    }
    hard_link(target, link).or_else(|_| fs::copy(target, link).map(|_| ()))
}

/// Make `link` a new junction (an NTFS mount point) to the directory
/// `target`, as `mklink /J` does: an empty directory given a mount-point
/// reparse point whose substitute name is `\\??\\<absolute target>`.
#[cfg(windows)]
fn junction(target: &Path, link: &Path) -> io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Foundation::{CloseHandle, GENERIC_WRITE, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::Storage::FileSystem::{
        CreateFileW, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, OPEN_EXISTING,
    };
    use windows_sys::Win32::System::IO::DeviceIoControl;
    // winioctl.h and winnt.h.
    const FSCTL_SET_REPARSE_POINT: u32 = 0x0009_00A4;
    const IO_REPARSE_TAG_MOUNT_POINT: u32 = 0xA000_0003;
    let invalid = |why: &str| io::Error::new(io::ErrorKind::InvalidInput, why.to_string());
    let target = std::path::absolute(target)?;
    let text = target
        .to_str()
        .ok_or_else(|| invalid("a junction target must be Unicode"))?;
    let text = text.strip_prefix(r"\\?\").unwrap_or(text);
    if text.as_bytes().get(1) != Some(&b':') {
        return Err(invalid("a junction targets a drive-letter path"));
    }
    let substitute: Vec<u16> = format!(r"\??\{text}").encode_utf16().collect();
    let print: Vec<u16> = text.encode_utf16().collect();
    let too_long = || invalid("a junction target is too long");
    let substitute_bytes = u16::try_from(substitute.len() * 2).map_err(|_| too_long())?;
    let print_bytes = u16::try_from(print.len() * 2).map_err(|_| too_long())?;
    // The four offset and length fields, then both names, each terminated.
    let data_len =
        u16::try_from(8 + (substitute.len() + print.len() + 2) * 2).map_err(|_| too_long())?;
    let mut buffer = Vec::with_capacity(8 + usize::from(data_len));
    buffer.extend(IO_REPARSE_TAG_MOUNT_POINT.to_le_bytes());
    buffer.extend(data_len.to_le_bytes());
    buffer.extend(0u16.to_le_bytes());
    buffer.extend(0u16.to_le_bytes());
    buffer.extend(substitute_bytes.to_le_bytes());
    buffer.extend((substitute_bytes + 2).to_le_bytes());
    buffer.extend(print_bytes.to_le_bytes());
    for unit in substitute.iter().chain(&[0]).chain(&print).chain(&[0]) {
        buffer.extend(unit.to_le_bytes());
    }
    let buffer_len = u32::try_from(buffer.len()).map_err(|_| too_long())?;
    fs::create_dir(link)?;
    let wide: Vec<u16> = link.as_os_str().encode_wide().chain([0]).collect();
    // SAFETY: `wide` is a NUL-terminated UTF-16 path that outlives the call;
    // no security attributes or template handle are passed.
    let handle = unsafe {
        CreateFileW(
            wide.as_ptr(),
            GENERIC_WRITE,
            0,
            std::ptr::null(),
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT,
            std::ptr::null_mut(),
        )
    };
    if handle == INVALID_HANDLE_VALUE {
        let error = io::Error::last_os_error();
        let _ = fs::remove_dir(link);
        return Err(error);
    }
    let mut returned = 0u32;
    // SAFETY: `handle` is the directory opened above and still open; the
    // input is `buffer`, `buffer_len` bytes long and alive for the call; no
    // output buffer or overlapped structure is passed, and `returned` is a
    // valid place for the byte count.
    let set = unsafe {
        DeviceIoControl(
            handle,
            FSCTL_SET_REPARSE_POINT,
            buffer.as_ptr().cast(),
            buffer_len,
            std::ptr::null_mut(),
            0,
            &mut returned,
            std::ptr::null_mut(),
        )
    };
    let error = (set == 0).then(io::Error::last_os_error);
    // SAFETY: `handle` is open and closed exactly once, here.
    unsafe { CloseHandle(handle) };
    if let Some(error) = error {
        let _ = fs::remove_dir(link);
        return Err(error);
    }
    Ok(())
}

/// Copy every thread-index file at `template`'s top level into `home`. A copy
/// that fails part-way removes every destination it reached — the one whose
/// copy failed included, which `fs::copy` may already have created or
/// truncated — so `home` holds the whole index or none of it. The unit tests
/// beside it prove that, since no journey can make one copy within the
/// overlay fail and not the others.
fn copy_thread_index(template: &Path, home: &Path) -> io::Result<()> {
    let mut copied = Vec::new();
    let result = (|| {
        let mut names = Vec::new();
        for entry in fs::read_dir(template)? {
            let name = entry?.file_name();
            if is_thread_index(&name.to_string_lossy()) {
                names.push(name);
            }
        }
        // In name order, the database before its companions.
        names.sort();
        for name in names {
            let to = home.join(&name);
            // Registered before the copy, which can fail after creating it.
            copied.push(to.clone());
            fs::copy(template.join(&name), &to)?;
        }
        Ok(())
    })();
    if result.is_err() {
        for path in &copied {
            let _ = fs::remove_file(path);
        }
    }
    result
}

/// Start a Codex app-server on `home`, initialize it, send `requests` in turn
/// and wait for each reply, then close its stdin and wait for it to exit.
fn exchange(
    launch: &HelperLaunch<'_>,
    home: &Path,
    marker: (String, String),
    requests: &[(&str, Value)],
) -> Result<(), String> {
    let mut command = Command::new(launch.bin);
    command
        .args(launch.args)
        .envs(launch.env.iter().map(|(k, v)| (k.as_str(), v.as_str())))
        .env("CODEX_HOME", home)
        .env(&marker.0, &marker.1)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    for name in launch.env_remove {
        if name != "CODEX_HOME" {
            command.env_remove(name);
        }
    }
    if let Some(cwd) = launch.cwd {
        command.current_dir(cwd);
    }
    let mut child = command.spawn().map_err(|e| e.to_string())?;
    let mut stdin = child.stdin.take().ok_or("no stdin")?;
    let stdout = child.stdout.take().ok_or("no stdout")?;
    let (tx, rx) = mpsc::channel::<Value>();
    std::thread::spawn(move || {
        for line in BufReader::new(stdout).lines() {
            let Ok(line) = line else { break };
            if let Ok(value) = serde_json::from_str::<Value>(&line) {
                if tx.send(value).is_err() {
                    break;
                }
            }
        }
    });
    let deadline = Instant::now() + HELPER_DEADLINE;
    let send = |stdin: &mut std::process::ChildStdin,
                id: u64,
                method: &str,
                frame: String|
     -> Result<(), String> {
        stdin
            .write_all(frame.as_bytes())
            .map_err(|e| e.to_string())?;
        stdin.flush().map_err(|e| e.to_string())?;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            let reply = rx
                .recv_timeout(left)
                .map_err(|_| format!("no reply to `{method}`"))?;
            if reply.get("id").and_then(Value::as_u64) == Some(id) {
                return match (reply.get("error"), reply.get("result")) {
                    (Some(error), _) => Err(format!("`{method}` failed: {error}")),
                    (None, Some(result)) if result.is_object() => Ok(()),
                    (None, other) => Err(format!(
                        "`{method}` answered with no result object: {}",
                        other.map_or_else(|| "nothing".to_string(), Value::to_string)
                    )),
                };
            }
        }
    };
    let mut outcome = send(&mut stdin, 0, "initialize", dialogue::codex_initialize(0));
    if outcome.is_ok() {
        let _ = stdin.write_all(dialogue::codex_initialized().as_bytes());
        for (id, (method, params)) in (1..).zip(requests) {
            let frame = dialogue::request(id, method, params.clone());
            if let Err(error) = send(&mut stdin, id, method, frame) {
                outcome = Err(error);
                break;
            }
        }
    }
    drop(stdin);
    let waited = child.wait_timeout(Duration::from_secs(5)).ok().flatten();
    if waited.is_none() {
        let _ = child.kill();
        let _ = child.wait();
    }
    outcome
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An operating-system link of `link` to `target`, as a user's own home
    /// may hold one: a symbolic link (on Windows a file or directory one, by
    /// what `target` is; the runner may make one).
    fn os_symlink(target: &Path, link: &Path) {
        #[cfg(unix)]
        std::os::unix::fs::symlink(target, link).unwrap();
        #[cfg(windows)]
        if target.is_dir() {
            std::os::windows::fs::symlink_dir(target, link).unwrap();
        } else {
            std::os::windows::fs::symlink_file(target, link).unwrap();
        }
    }

    /// Remove the link, file or empty directory at `path`.
    fn unlink(path: &Path) {
        fs::remove_file(path)
            .or_else(|_| fs::remove_dir(path))
            .unwrap();
    }

    /// `entry` reaches the real home's `real`: a link on Unix and, on
    /// Windows, a junction to a directory or the same file as a hard link,
    /// seen by a write through `real` reaching it.
    fn assert_linked(entry: &Path, real: &Path) {
        let meta = fs::symlink_metadata(entry).unwrap();
        if cfg!(unix) || meta.is_symlink() {
            assert!(meta.is_symlink(), "{} is not a link", entry.display());
            return;
        }
        let before = fs::read(real).unwrap();
        fs::write(real, b"written through").unwrap();
        assert_eq!(
            fs::read(entry).unwrap(),
            b"written through",
            "{}",
            entry.display()
        );
        fs::write(real, before).unwrap();
    }

    #[test]
    fn the_thread_index_is_the_state_database_and_its_companions_only() {
        for name in [
            "state_5.sqlite",
            "state_5.sqlite-wal",
            "state_5.sqlite-shm",
            "state_12.sqlite-journal",
        ] {
            assert!(is_thread_index(name), "{name}");
        }
        for name in [
            "state.sqlite",
            "state_x.sqlite",
            "state_5.sqlite.bak",
            "thread_history_1.sqlite",
            "logs_2.sqlite",
            "sessions",
        ] {
            assert!(!is_thread_index(name), "{name}");
        }
    }

    #[test]
    fn a_thread_index_copy_that_fails_part_way_leaves_no_partial_index() {
        let scratch = ScratchDir::new("seed-copy").unwrap();
        let (template, home) = (scratch.join("template"), scratch.join("home"));
        fs::create_dir_all(&template).unwrap();
        fs::create_dir_all(&home).unwrap();
        fs::write(template.join("state_5.sqlite"), "db").unwrap();
        fs::write(template.join("state_5.sqlite-shm"), "shm").unwrap();
        fs::write(template.join("logs_2.sqlite"), "not the index").unwrap();
        copy_thread_index(&template, &home).unwrap();
        let mut names: Vec<String> = fs::read_dir(&home)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        assert_eq!(names, ["state_5.sqlite", "state_5.sqlite-shm"]);
        // The last companion in name order cannot be copied (a directory), so
        // the database and `-shm` were copied first: none is left behind.
        let home = scratch.join("home-2");
        fs::create_dir_all(&home).unwrap();
        fs::create_dir_all(template.join("state_5.sqlite-wal")).unwrap();
        assert!(copy_thread_index(&template, &home).is_err());
        assert_eq!(fs::read_dir(&home).unwrap().count(), 0);
    }

    // Linux only: it needs `/dev/full`, which macOS has no device for. The
    // cleanup it drives is the same code on every Unix.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_thread_index_copy_that_fails_after_opening_its_destination_removes_it() {
        // The `-wal` destination is a link to `/dev/full`: `fs::copy` opens it
        // for writing, then its first write fails with ENOSPC — a copy that
        // reached its destination and failed, as on a full disk.
        let scratch = ScratchDir::new("seed-copy-enospc").unwrap();
        let (template, home) = (scratch.join("template"), scratch.join("home"));
        fs::create_dir_all(&template).unwrap();
        fs::create_dir_all(&home).unwrap();
        fs::write(template.join("state_5.sqlite"), "db").unwrap();
        fs::write(template.join("state_5.sqlite-wal"), "wal").unwrap();
        std::os::unix::fs::symlink("/dev/full", home.join("state_5.sqlite-wal")).unwrap();
        let error = copy_thread_index(&template, &home).unwrap_err();
        assert_eq!(error.raw_os_error(), Some(28), "{error}"); // ENOSPC
        let left: Vec<_> = fs::read_dir(&home)
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert!(left.is_empty(), "{left:?}");
    }

    #[test]
    fn an_overlay_home_links_the_real_home_and_returns_what_codex_wrote() {
        let real = ScratchDir::new("run-overlay-test-real").unwrap();
        fs::create_dir_all(real.join("sessions")).unwrap();
        fs::write(real.join("auth.json"), "{}").unwrap();
        fs::write(real.join("config.toml"), "a = 1\n").unwrap();
        fs::write(real.join("state_5.sqlite"), "real index").unwrap();
        fs::create_dir_all(real.join("rules")).unwrap();
        fs::write(real.join("rules").join("user.rules"), "# user\n").unwrap();

        let root = ScratchDir::new("run-overlay-test-overlays").unwrap();
        let mut overlay = RunOverlay::create_in(&root.join("run-overlays")).unwrap();
        let dir = overlay.path().to_path_buf();
        let home = overlay.codex_home(real.path(), "# run\n").unwrap();
        assert_linked(&home.join("auth.json"), &real.join("auth.json"));
        assert!(fs::symlink_metadata(home.join("sessions"))
            .unwrap()
            .is_symlink());
        assert!(!home.join("state_5.sqlite").exists());
        assert_linked(
            &home.join("rules").join("user.rules"),
            &real.join("rules").join("user.rules"),
        );
        assert_eq!(
            fs::read_to_string(home.join("rules").join(RUN_RULES_FILE)).unwrap(),
            "# run\n"
        );
        // What Codex would do during a turn: write through a link, replace a
        // linked file, create a new top-level file and its own index.
        fs::write(home.join("sessions").join("rollout.jsonl"), "r").unwrap();
        fs::remove_file(home.join("config.toml")).unwrap();
        fs::write(home.join("config.toml"), "a = 2\n").unwrap();
        fs::write(home.join("session_index.jsonl"), "i").unwrap();
        fs::write(home.join("state_5.sqlite"), "overlay index").unwrap();
        // A directory Codex created, and one it replaced a link with while
        // the real home gained the same name: the first moves, the second
        // merges into the real one.
        fs::create_dir_all(home.join("created").join("deep")).unwrap();
        fs::write(home.join("created").join("deep").join("f"), "c").unwrap();
        fs::create_dir_all(real.join("both")).unwrap();
        fs::write(real.join("both").join("kept"), "k").unwrap();
        fs::create_dir_all(home.join("both")).unwrap();
        fs::write(home.join("both").join("added"), "a").unwrap();

        overlay.finish();
        assert!(!dir.exists(), "the overlay is removed");
        assert!(
            !root.join("run-overlays").exists(),
            "an emptied root goes with it"
        );
        assert_eq!(
            fs::read_to_string(real.join("sessions").join("rollout.jsonl")).unwrap(),
            "r"
        );
        assert_eq!(
            fs::read_to_string(real.join("config.toml")).unwrap(),
            "a = 2\n"
        );
        assert_eq!(
            fs::read_to_string(real.join("session_index.jsonl")).unwrap(),
            "i"
        );
        assert_eq!(
            fs::read_to_string(real.join("state_5.sqlite")).unwrap(),
            "real index"
        );
        assert!(!real.join("rules").join(RUN_RULES_FILE).exists());
        assert_eq!(fs::read_to_string(real.join("auth.json")).unwrap(), "{}");
        assert_eq!(
            fs::read_to_string(real.join("created/deep/f")).unwrap(),
            "c"
        );
        assert_eq!(fs::read_to_string(real.join("both/kept")).unwrap(), "k");
        assert_eq!(fs::read_to_string(real.join("both/added")).unwrap(), "a");
    }

    /// Each request an overlay sends is one Codex's own schema accepts: every
    /// param it sends is declared, in its declared type, and every required
    /// param is sent. The snapshots are what scripts/check-codex-usage-schema.sh
    /// regenerates from the installed Codex.
    #[test]
    fn the_requests_an_overlay_sends_hold_codex_s_schema() {
        let snapshot = |text: &str| serde_json::from_str::<Value>(text).unwrap();
        for ((method, params), schema, title) in [
            (
                seed_request(),
                snapshot(include_str!(
                    "../../../../tests/fixtures/codex-thread-list-params.schema.json"
                )),
                "ThreadListParams",
            ),
            (
                repair_request("th-1"),
                snapshot(include_str!(
                    "../../../../tests/fixtures/codex-thread-read-params.schema.json"
                )),
                "ThreadReadParams",
            ),
        ] {
            assert_eq!(schema["title"], title, "{method} is sent with {title}");
            let declared = schema["properties"].as_object().unwrap();
            let sent = params.as_object().unwrap();
            for (name, value) in sent {
                let property = declared.get(name).unwrap_or_else(|| {
                    panic!("{method} sends `{name}`, which {title} does not declare")
                });
                let types: Vec<&str> = match &property["type"] {
                    Value::String(one) => vec![one.as_str()],
                    Value::Array(many) => many.iter().filter_map(Value::as_str).collect(),
                    _ => continue,
                };
                let actual = match value {
                    Value::Null => "null",
                    Value::Bool(_) => "boolean",
                    Value::Number(_) => "number",
                    Value::String(_) => "string",
                    Value::Array(_) => "array",
                    Value::Object(_) => "object",
                };
                assert!(
                    types.contains(&actual),
                    "{method} sends `{name}` as {actual}; {title} declares {types:?}"
                );
            }
            for required in schema["required"].as_array().into_iter().flatten() {
                let required = required.as_str().unwrap();
                assert!(
                    sent.contains_key(required),
                    "{method} omits `{required}`, which {title} requires"
                );
            }
        }
    }

    /// A link Codex left inside a directory it created is returned as the
    /// link it is: never followed, so neither a merge into the real home nor
    /// a copy across filesystems moves or reads what it points at.
    #[test]
    fn a_nested_link_is_returned_as_a_link_and_its_target_is_left_alone() {
        let shm = Path::new("/dev/shm");
        // Same filesystem (rename) and, where a tmpfs is mounted, another
        // one (copy), each merging into a directory the real home has.
        let roots: Vec<ScratchDir> = std::iter::once(ScratchDir::new("run-overlay-test-nested"))
            .chain(
                shm.is_dir()
                    .then(|| ScratchDir::under(shm, "run-overlay-test-nested")),
            )
            .map(Result::unwrap)
            .collect();
        for root in &roots {
            let outside = ScratchDir::new("run-overlay-test-outside").unwrap();
            fs::create_dir_all(outside.join("dir")).unwrap();
            fs::write(outside.join("dir").join("secret"), "s").unwrap();
            fs::write(outside.join("file"), "f").unwrap();
            let real = root.join("real");
            fs::create_dir_all(real.join("made").join("dir-link")).unwrap();
            fs::write(real.join("made").join("dir-link").join("own"), "o").unwrap();
            // A real-home entry that is itself a link, which Codex replaced
            // with a directory of its own.
            fs::create_dir_all(outside.join("linked")).unwrap();
            os_symlink(&outside.join("linked"), &real.join("replaced"));

            let overlays = ScratchDir::new("run-overlay-test-nested-overlays").unwrap();
            let mut overlay = RunOverlay::create_in(&overlays.join("run-overlays")).unwrap();
            let home = overlay.codex_home(&real, "# run\n").unwrap();
            // Codex replaced the overlay's link with a directory of its own.
            unlink(&home.join("made"));
            fs::create_dir(home.join("made")).unwrap();
            os_symlink(&outside.join("dir"), &home.join("made").join("dir-link"));
            os_symlink(&outside.join("file"), &home.join("made").join("file-link"));
            unlink(&home.join("replaced"));
            fs::create_dir(home.join("replaced")).unwrap();
            fs::write(home.join("replaced").join("new"), "n").unwrap();
            overlay.finish();

            assert!(
                fs::read_dir(outside.join("linked"))
                    .unwrap()
                    .next()
                    .is_none(),
                "a directory was moved through a real-home link into its target ({})",
                root.display()
            );
            assert!(
                fs::symlink_metadata(real.join("replaced"))
                    .unwrap()
                    .is_dir(),
                "the real home's link was not replaced by Codex's directory ({})",
                root.display()
            );
            assert_eq!(
                fs::read_to_string(real.join("replaced").join("new")).unwrap(),
                "n"
            );

            assert_eq!(
                fs::read_to_string(outside.join("dir").join("secret"))
                    .ok()
                    .as_deref(),
                Some("s"),
                "a merge followed the link and moved its target's contents ({})",
                root.display()
            );
            assert!(
                !real.join("made").join("dir-link").join("secret").exists(),
                "the link's target was merged into the real home ({})",
                root.display()
            );
            assert_eq!(
                fs::read_to_string(real.join("made").join("dir-link").join("own")).unwrap(),
                "o"
            );
            let returned = real.join("made").join("file-link");
            assert!(
                fs::symlink_metadata(&returned).unwrap().is_symlink(),
                "a link was returned as a copy of its target ({})",
                root.display()
            );
            assert_eq!(fs::read_link(&returned).unwrap(), outside.join("file"));
            assert_eq!(fs::read_to_string(outside.join("file")).unwrap(), "f");
        }
    }

    /// An entry that cannot be returned — a link where the real home keeps a
    /// directory — sorts first here, so a merge that stopped at it would leave
    /// every later sibling in the overlay; each one still reaches the real
    /// home, and the blocked one is reported.
    #[test]
    fn an_entry_that_cannot_be_returned_does_not_strand_its_siblings() {
        let root = ScratchDir::new("run-overlay-test-blocked").unwrap();
        let (from, to) = (root.join("from"), root.join("to"));
        fs::create_dir_all(to.join("a-dir")).unwrap();
        fs::write(to.join("a-dir").join("own"), "o").unwrap();
        fs::create_dir_all(&from).unwrap();
        os_symlink(&root.join("elsewhere"), &from.join("a-dir"));
        fs::write(from.join("b-file"), "b").unwrap();
        os_symlink(&root.join("target"), &from.join("c-link"));

        let error = move_into(&from, &to).expect_err("the blocked entry is reported");
        assert!(error.to_string().contains("in the way"), "{error}");
        assert_eq!(fs::read_to_string(to.join("b-file")).unwrap(), "b");
        assert_eq!(
            fs::read_link(to.join("c-link")).unwrap(),
            root.join("target")
        );
        assert_eq!(
            fs::read_to_string(to.join("a-dir").join("own")).unwrap(),
            "o"
        );
    }

    /// A real-home file the overlay cannot hard-link (it is on another
    /// volume) is copied in: the copy is independent of the real file while
    /// the run works, and what the run wrote to it is returned at finish
    /// like a hard-linked entry, an untouched copy leaving its file as it was.
    #[cfg(windows)]
    #[test]
    fn a_copied_entry_is_returned_like_a_hard_linked_one() {
        let real = ScratchDir::new("run-overlay-test-copied").unwrap();
        fs::write(real.join("auth.json"), "{}").unwrap();
        fs::write(real.join("config.toml"), "a = 1\n").unwrap();
        let root = ScratchDir::new("run-overlay-test-copied-overlays").unwrap();
        let mut overlay = RunOverlay::create_in(&root.join("run-overlays")).unwrap();
        let dir = overlay.path().to_path_buf();
        let home = overlay.codex_home(real.path(), "# run\n").unwrap();
        let another_volume = |_: &Path, _: &Path| Err(io::Error::other("another volume"));
        for name in ["auth.json", "config.toml"] {
            fs::remove_file(home.join(name)).unwrap();
            overlay_entry_with(&real.join(name), &home.join(name), another_volume).unwrap();
            assert!(!fs::symlink_metadata(home.join(name)).unwrap().is_symlink());
        }
        assert_eq!(fs::read_to_string(home.join("auth.json")).unwrap(), "{}");
        fs::write(home.join("config.toml"), "a = 2\n").unwrap();
        assert_eq!(
            fs::read_to_string(real.join("config.toml")).unwrap(),
            "a = 1\n",
            "a copy, not a link"
        );

        overlay.finish();
        assert!(!dir.exists(), "the overlay is removed");
        assert_eq!(
            fs::read_to_string(real.join("config.toml")).unwrap(),
            "a = 2\n"
        );
        assert_eq!(fs::read_to_string(real.join("auth.json")).unwrap(), "{}");
    }

    #[test]
    fn an_orphans_recorded_home_is_trusted_only_when_its_links_agree() {
        let root = ScratchDir::new("run-overlay-test-recorded").unwrap();
        let real = root.join("real");
        fs::create_dir_all(&real).unwrap();
        fs::write(real.join("auth.json"), "{}").unwrap();
        let orphan = root.join("orphan");
        fs::create_dir_all(orphan.join(CODEX_HOME_DIR)).unwrap();
        overlay_entry(
            &real.join("auth.json"),
            &orphan.join(CODEX_HOME_DIR).join("auth.json"),
        )
        .unwrap();
        let record = |text: &str| fs::write(orphan.join(REAL_HOME_FILE), text).unwrap();
        record(real.to_str().unwrap());
        assert_eq!(recorded_real_home(&orphan), Some(real.clone()));
        record("relative/home");
        assert_eq!(recorded_real_home(&orphan), None);
        record(root.join("missing").to_str().unwrap());
        assert_eq!(recorded_real_home(&orphan), None);
        let elsewhere = root.join("elsewhere");
        fs::create_dir_all(&elsewhere).unwrap();
        record(elsewhere.to_str().unwrap());
        assert_eq!(
            recorded_real_home(&orphan),
            None,
            "its links point elsewhere"
        );
        // A target that names the home lexically but resolves out of it.
        let sneaky = orphan.join(CODEX_HOME_DIR).join("sneaky");
        overlay_entry(&real.join("..").join("elsewhere"), &sneaky).unwrap();
        record(real.to_str().unwrap());
        assert_eq!(
            recorded_real_home(&orphan),
            None,
            "a `..` target escapes the home"
        );
    }

    #[test]
    fn a_reclaimed_orphan_returns_what_codex_wrote_and_never_the_runs_own_hooks() {
        let root = ScratchDir::new("run-overlay-test-orphan-hooks").unwrap();
        let real = root.join("real");
        fs::create_dir_all(&real).unwrap();
        fs::write(real.join("hooks.json"), "the user's own").unwrap();
        // A second entry, so the overlay holds a link that vouches for `real`.
        fs::write(real.join("auth.json"), "{}").unwrap();
        let overlays = root.join("overlays");
        let mut overlay = RunOverlay::create_in(&overlays).unwrap();
        let home = overlay.codex_home(&real, "# run\n").unwrap();
        overlay.codex_hooks("the run's own").unwrap();
        fs::write(home.join("written-by-codex"), "kept").unwrap();
        let dir = overlay.path().to_path_buf();
        // A run killed before it could clean up: its lock is released, and
        // nothing of its own ran on the way out.
        FileExt::unlock(&overlay._lock).unwrap();
        std::mem::forget(overlay);

        assert_eq!(reclaim_under(&overlays), [dir.clone()]);
        assert!(!dir.exists());
        assert_eq!(
            fs::read_to_string(real.join("hooks.json")).unwrap(),
            "the user's own"
        );
        assert_eq!(
            fs::read_to_string(real.join("written-by-codex")).unwrap(),
            "kept"
        );
    }

    #[test]
    fn only_an_overlay_whose_owner_is_gone_is_reclaimed() {
        let root = ScratchDir::new("run-overlay-test-root").unwrap();
        let live = root.join(format!("{PREFIX}{TAG}live"));
        fs::create_dir_all(&live).unwrap();
        let held = fs::File::create(live.join(OWNER_LOCK)).unwrap();
        held.lock_exclusive().unwrap();
        let dead = root.join(format!("{PREFIX}{TAG}dead"));
        fs::create_dir_all(dead.join(CODEX_HOME_DIR)).unwrap();
        fs::File::create(dead.join(OWNER_LOCK)).unwrap();
        let fresh = root.join(format!("{PREFIX}{TAG}fresh"));
        fs::create_dir_all(&fresh).unwrap();
        let other = root.join(format!("{PREFIX}something-else"));
        fs::create_dir_all(&other).unwrap();
        // A run killed between making its directory and locking it: no lock,
        // and older than the grace a run takes to lock one.
        let stale = root.join(format!("{PREFIX}{TAG}stale"));
        fs::create_dir_all(&stale).unwrap();
        let mut open = fs::OpenOptions::new();
        open.read(true);
        // A directory opens on Windows only with backup semantics, and its
        // time is set only through a handle that may write attributes.
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            open.write(true).custom_flags(0x0200_0000);
        }
        open.open(&stale)
            .unwrap()
            .set_modified(SystemTime::now() - UNLOCKED_GRACE - Duration::from_secs(5))
            .unwrap();

        let mut reclaimed = reclaim_under(root.path());
        reclaimed.sort();
        assert_eq!(reclaimed, [dead.clone(), stale.clone()]);
        assert!(!dead.exists() && !stale.exists());
        assert!(live.exists() && fresh.exists() && other.exists());
        drop(held);
    }
}
