//! The I/O halves of [`crate::domain::lean`]: reading the image files a run
//! attaches, the MCP server names a codex configuration declares, and the
//! per-call figures a codex rollout record holds. Everything they decide is
//! pure and lives in the domain module.

use std::path::{Path, PathBuf};

use crate::domain::harness::{self, HarnessIdentity};
use crate::domain::lean::{self, Diagnostic, ImageCapacity, ImageInput, Setting};
use crate::domain::report::{OutputFormat, RunResult, Status};
use crate::domain::signals::{self, Usage};
use crate::errors::OneharnessError;

/// Read and check every image a run attaches, before anything spawns, in the
/// order named; a path named more than once (the same absolute path, so
/// `./a.png` and `a.png` alike) is kept once, at its first position. A relative path is resolved against the
/// process's working directory (where the caller named it), so a harness
/// running elsewhere (`--cwd`) still finds it; its label keeps the path as
/// named.
///
/// # Errors
///
/// [`OneharnessError::ImageUnreadable`] for a file that is missing,
/// unreadable, named by a path that is not UTF-8 or that contains a control
/// character such as a line break, or not a PNG, JPEG, GIF or
/// WebP image whose size can be read.
pub fn read_images(paths: &[PathBuf]) -> Result<Vec<ImageInput>, OneharnessError> {
    let mut seen: Vec<PathBuf> = Vec::with_capacity(paths.len());
    let mut images = Vec::with_capacity(paths.len());
    for path in paths {
        if let Some(absolute) = unseen_absolute(path, &mut seen)? {
            images.push(read_image(path, &absolute)?);
        }
    }
    Ok(images)
}

/// `path` made absolute, or `None` when an earlier path in `seen` is the same
/// absolute path; a new one joins `seen`. It compares path text: two symlinks
/// to one file are two paths.
fn unseen_absolute(
    path: &Path,
    seen: &mut Vec<PathBuf>,
) -> Result<Option<PathBuf>, OneharnessError> {
    let absolute = std::path::absolute(path).map_err(|e| unreadable(path, e.to_string()))?;
    if seen.contains(&absolute) {
        return Ok(None);
    }
    seen.push(absolute.clone());
    Ok(Some(absolute))
}

fn unreadable(path: &Path, reason: String) -> OneharnessError {
    OneharnessError::ImageUnreadable {
        path: path.display().to_string(),
        reason,
    }
}

fn read_image(named: &Path, absolute: &Path) -> Result<ImageInput, OneharnessError> {
    // A path-taking harness is handed this path as text, and the label quotes
    // the caller's; a lossy conversion would name a different file than the
    // one read here.
    let not_utf8 = || unreadable(named, "the path is not valid UTF-8".to_string());
    let text = absolute.to_str().ok_or_else(not_utf8)?;
    let named_text = named.to_str().ok_or_else(not_utf8)?;
    // The label quotes this text verbatim, and the labelled prompt gives each
    // label one line: a line break (or any control character) would split it
    // into lines that read as other attachments.
    if named_text.chars().any(char::is_control) {
        return Err(unreadable(
            named,
            "the path contains a line break or other control character".to_string(),
        ));
    }
    let bytes = std::fs::read(absolute).map_err(|e| unreadable(named, e.to_string()))?;
    ImageInput::from_bytes(named_text, text, &bytes).ok_or_else(|| {
        unreadable(
            named,
            "not a PNG, JPEG, GIF or WebP image whose size can be read".to_string(),
        )
    })
}

/// How many of `paths`, taken from the front in order, every harness in
/// `harnesses` carries in one turn, each image counted as the parts it is cut
/// into for that harness ([`lean::image_regions`]) and a file named again
/// counted once (the same absolute path), as a run delivers it. `harnesses` are ids as a oneharness
/// configuration's chain names them (`codex`, `claude-code:alternate`); a
/// harness without image input is left out of the count, and one with no
/// measured count carries any number. So every path fits when none of them
/// bounds it.
///
/// The one place a caller learns the cap: it never restates a harness's limit
/// or its cutting rule.
///
/// # Errors
///
/// [`OneharnessError::UnknownHarness`] for an id that names no harness, and
/// [`OneharnessError::ImageUnreadable`] for an image it has to read to count
/// (one within the prefix, or the first past it) that cannot be read. Nothing
/// past the first image that does not fit is read, and when no harness is
/// bounded no image is.
pub fn images_fitting(
    harnesses: &[impl AsRef<str>],
    paths: &[impl AsRef<Path>],
) -> Result<usize, OneharnessError> {
    let mut bounded: Vec<(ImageCapacity, usize)> = Vec::new();
    for id in harnesses {
        let id = id.as_ref();
        let identity: HarnessIdentity =
            id.parse().map_err(|_| OneharnessError::UnknownHarness {
                id: id.to_string(),
                valid: harness::valid_ids(),
            })?;
        let base = identity.base();
        if !lean::supports(base, Setting::Images) {
            continue;
        }
        if let Some(capacity) = lean::image_capacity(base) {
            bounded.push((capacity, 0));
        }
    }
    let mut seen: Vec<PathBuf> = Vec::with_capacity(paths.len());
    for (index, path) in paths.iter().enumerate() {
        let path = path.as_ref();
        let Some(absolute) = unseen_absolute(path, &mut seen)? else {
            continue;
        };
        if bounded.is_empty() {
            continue;
        }
        let image = read_image(path, &absolute)?;
        for (capacity, carried) in &mut bounded {
            *carried = carried.saturating_add(image.part_count(Some(capacity)));
            if *carried > capacity.per_turn.cap() {
                return Ok(index);
            }
        }
    }
    Ok(paths.len())
}

/// The codex home a launch with `env`, `env_remove` and `cwd` uses — the
/// same resolution the model catalog reads (`model_catalog`): its
/// `CODEX_HOME` unless removed, else `HOME` (or `USERPROFILE`)`/.codex`.
#[must_use]
pub fn codex_home(
    env: &[(String, String)],
    env_remove: &[String],
    cwd: Option<&Path>,
) -> Option<PathBuf> {
    crate::io::model_catalog::resolve_codex_home(env, env_remove, cwd)
}

/// The MCP server names codex would load for a launch in `cwd` with `home`:
/// those of `<home>/config.toml` and of every `.codex/config.toml` from `cwd`
/// upward, deduplicated. A file that cannot be read declares none.
#[must_use]
pub fn codex_mcp_servers(home: Option<&Path>, cwd: &Path) -> Vec<String> {
    let mut files: Vec<PathBuf> = home.map(|h| h.join("config.toml")).into_iter().collect();
    let start = std::path::absolute(cwd).unwrap_or_else(|_| cwd.to_path_buf());
    files.extend(
        start
            .ancestors()
            .map(|dir| dir.join(".codex").join("config.toml")),
    );
    let mut names: Vec<String> = Vec::new();
    for file in files {
        if let Ok(text) = std::fs::read_to_string(&file) {
            for name in lean::codex_mcp_server_names(&text) {
                if !names.contains(&name) {
                    names.push(name);
                }
            }
        }
    }
    names
}

/// The rollout record codex keeps for `thread` under `home`
/// (`sessions/YYYY/MM/DD/rollout-<stamp>-<thread>.jsonl`).
#[must_use]
pub fn find_codex_rollout(home: &Path, thread: &str) -> Option<PathBuf> {
    let suffix = format!("-{thread}.jsonl");
    let mut stack = vec![home.join("sessions")];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                stack.push(path);
            } else if path
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with("rollout-") && n.ends_with(&suffix))
            {
                return Some(path);
            }
        }
    }
    None
}

/// What a run knew before it spawned that its per-call reading needs.
#[derive(Debug, Clone, Default)]
pub struct CallsPlan {
    /// The settings the harness could not apply, attached to its result.
    pub diagnostics: Vec<Diagnostic>,
    /// The codex home the launch used (codex only).
    pub codex_home: Option<PathBuf>,
    /// A resumed codex thread's rollout and its length before the run, so only
    /// the calls this run appended are read.
    pub codex_resumed_from: Option<(String, u64)>,
    /// The stdout of each attempt a schema re-ask replaced, oldest first. Their
    /// model calls lead the result's `calls`, so a re-asked run lists one usage
    /// per call it made, not only its last attempt's.
    pub earlier_attempts: Vec<String>,
}

impl CallsPlan {
    /// Record a resumed codex thread's rollout length before the run.
    pub fn note_codex_resume(&mut self, thread: &str) {
        if let Some(home) = &self.codex_home {
            let length = find_codex_rollout(home, thread)
                .and_then(|path| std::fs::metadata(path).ok())
                .map_or(0, |meta| meta.len());
            self.codex_resumed_from = Some((thread.to_string(), length));
        }
    }
}

/// Attach a finished result's diagnostics and per-call usage.
pub fn attach(result: &mut RunResult, plan: &CallsPlan) {
    if !matches!(
        result.status,
        Status::Ok | Status::Nonzero | Status::Timeout | Status::Cancelled
    ) {
        return;
    }
    result.diagnostics.extend(plan.diagnostics.iter().cloned());
    let id = result.harness.clone();
    let calls = match id.as_str() {
        "claude-code" if result.output_format == OutputFormat::StreamJson => plan
            .earlier_attempts
            .iter()
            .chain(std::iter::once(&result.stdout))
            .map(|stdout| lean::claude_stream_calls(stdout).unwrap_or_default())
            .reduce(|mut all, more| {
                all.extend(more);
                all
            })
            .filter(|calls| !calls.is_empty())
            .ok_or_else(|| {
                "the stream-json output carried no assistant usage to read per call".to_string()
            }),
        "claude-code" => Err(format!(
            "claude-code reports per-call usage only under `--output-format stream-json`; this \
             run used `{}`",
            result.output_format.as_str()
        )),
        "codex" => codex_calls(result, plan),
        "opencode" => plan
            .earlier_attempts
            .iter()
            .chain(std::iter::once(&result.stdout))
            .filter_map(|stdout| lean::opencode_step_calls(stdout))
            .reduce(|mut all, more| {
                all.extend(more);
                all
            })
            .ok_or_else(|| {
                format!(
                    "the `{}` output carried no `step_finish` token figures to read per call",
                    result.output_format.as_str()
                )
            }),
        _ => Err(format!(
            "{id} exposes no per-call usage ({})",
            lean::translation(&id, Setting::Calls).source
        )),
    };
    match calls {
        Ok(calls) => result.calls = Some(calls),
        Err(reason) => result
            .diagnostics
            .push(lean::calls_unavailable(&id, &reason)),
    }
}

fn codex_calls(result: &RunResult, plan: &CallsPlan) -> Result<Vec<Usage>, String> {
    let thread = result
        .session_id
        .as_deref()
        .ok_or("codex named no thread, so its rollout record cannot be found")?;
    let home = plan.codex_home.as_deref().ok_or("no codex home to read")?;
    // Each attempt is one turn: a fresh thread, or (resumed) one more turn on
    // the same one. Every thread is read once, for as many of its last turns
    // as attempts ran on it, so a resumed re-ask is never counted twice.
    let mut threads: Vec<(String, usize)> = Vec::new();
    for named in plan
        .earlier_attempts
        .iter()
        .map(|stdout| signals::extract_session(stdout))
        .chain(std::iter::once(Some(thread.to_string())))
        .flatten()
    {
        match threads.iter_mut().find(|(t, _)| *t == named) {
            Some((_, turns)) => *turns += 1,
            None => threads.push((named, 1)),
        }
    }
    let mut calls = Vec::new();
    for (named, turns) in &threads {
        // An earlier attempt whose record is gone adds no calls; only the
        // final attempt's absence is the run's to report.
        match codex_thread_calls(home, named, *turns, plan) {
            Ok(more) => calls.extend(more),
            Err(reason) if named == thread => return Err(reason),
            Err(_) => {}
        }
    }
    Ok(calls)
}

/// The calls of the last `turns` turns `thread`'s rollout under `home` holds
/// past where this run began.
fn codex_thread_calls(
    home: &Path,
    thread: &str,
    turns: usize,
    plan: &CallsPlan,
) -> Result<Vec<Usage>, String> {
    let path = find_codex_rollout(home, thread).ok_or_else(|| {
        format!(
            "no rollout record for thread `{thread}` under {}",
            home.display()
        )
    })?;
    let bytes = std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    let start = match &plan.codex_resumed_from {
        Some((resumed, length)) if resumed == thread => usize::try_from(*length).unwrap_or(0),
        _ => 0,
    };
    let appended = String::from_utf8_lossy(bytes.get(start..).unwrap_or_default());
    let per_turn = lean::codex_rollout_turn_calls(&appended);
    let calls: Vec<Usage> = per_turn
        .iter()
        .skip(per_turn.len().saturating_sub(turns))
        .flatten()
        .cloned()
        .collect();
    if calls.is_empty() {
        Err(format!(
            "the rollout record {} holds no token_count for this run",
            path.display()
        ))
    } else {
        Ok(calls)
    }
}
