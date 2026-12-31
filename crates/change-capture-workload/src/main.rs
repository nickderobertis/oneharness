//! What recording a turn's file changes costs one whole `oneharness run`, for
//! this crate's `budgets.yaml`:
//!
//! - `turn-seconds`: the seconds it adds, over pairs of runs with it on and off.
//! - `turn-storage`: the megabytes of disk it uses.
//!
//! Both take one turn of 50 tool calls, 20 of which change one to five files
//! each, 0.1 s apart, in a git repository of 100,000 files and 1 GB. The turn is
//! scripted (`MOCK_TURN_STEPS`), so the calls and the files are real and no
//! model is asked. `--files N` and `--pairs N` measure less, for this crate's
//! own test.

use std::error::Error;
use std::fmt::Write as _;
use std::fs;
use std::io::{BufWriter, Write as _};
use std::num::NonZeroUsize;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant, SystemTime};

use oneharness_core::domain::events::ActionEvent;
use oneharness_core::domain::file_changes::FilesChanged;
use oneharness_core::io::scratch::ScratchDir;
use serde_json::{json, Value};

type Outcome<T> = Result<T, Box<dyn Error>>;

const CALLS: usize = 50;
const CHANGING_CALLS: usize = 20;
const CALL_SECONDS: f64 = 0.1;
const FILES: NonZeroUsize = NonZeroUsize::new(100_000).unwrap();
const FILE_BYTES: usize = 10_000;
const PAIRS: NonZeroUsize = NonZeroUsize::new(5).unwrap();

/// Set for the harness process a measured run spawns: this same executable.
const HARNESS: &str = "CHANGE_CAPTURE_WORKLOAD_HARNESS";

fn main() -> Outcome<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let part = args.first().map(String::as_str).unwrap_or_default();
    if part == "run" {
        let invocation = oneharness::Invocation::parse_or_exit();
        std::process::exit(oneharness::dispatch_invocation(invocation));
    }
    if std::env::var_os(HARNESS).is_some() {
        oneharness::mock_harness::run();
    }
    let measure = match part {
        "turn-seconds" => turn_seconds,
        "turn-storage" => turn_storage,
        _ => return Err(format!("`{part}` is not `turn-seconds` or `turn-storage`").into()),
    };
    let (mut files, mut pairs) = (FILES, PAIRS);
    for option in args[1..].chunks(2) {
        match option {
            [flag, count] if flag == "--files" => files = count.parse()?,
            [flag, count] if flag == "--pairs" => pairs = count.parse()?,
            _ => return Err("the options are `--files N` and `--pairs N`".into()),
        }
    }
    let result = std::env::var_os("ONEBUDGETSPEC_RESULT")
        .ok_or("ONEBUDGETSPEC_RESULT is unset; run this through `onebudgetspec check`")?;
    let workload = Workload::new(files, pairs)?;
    let (value, detail) = measure(&workload)?;
    fs::write(
        result,
        json!({"value": value, "detail": detail}).to_string(),
    )?;
    Ok(())
}

fn turn_seconds(workload: &Workload) -> Outcome<(f64, String)> {
    let (mut on, mut off) = (Vec::new(), Vec::new());
    for pair in 0..workload.pairs.get() {
        // Taken in turn, each first as often as it can be.
        for captures in [pair % 2 == 1, pair % 2 == 0] {
            let taken = workload.run(captures)?;
            if captures { &mut on } else { &mut off }.push(taken);
        }
    }
    let seconds = |runs: &[Taken]| median(runs.iter().map(|run| run.seconds));
    let (with, without) = (seconds(&on), seconds(&off));
    let first = median(on.iter().filter_map(|run| run.snapshots.first().copied()));
    let later = median(
        on.iter()
            .flat_map(|run| run.snapshots.iter().skip(1).copied()),
    );
    let detail = format!(
        "median of {} pairs: {with:.2} s with changes recorded, {without:.2} s without; \
         first snapshot {first:.2} s, median later snapshot {later:.2} s, wait at the end of the \
         turn {:.2} s (without: {:.2} s); {:.1} MB written to temporary storage; largest memory \
         of the process {:.0} MB (without: {:.0} MB); at least {} of {} added lines recorded; {} \
         files",
        workload.pairs,
        median(on.iter().map(|run| run.end_wait)),
        median(off.iter().map(|run| run.end_wait)),
        median(on.iter().map(|run| megabytes(run.temporary.written))),
        median(on.iter().map(|run| run.memory_megabytes)),
        median(off.iter().map(|run| run.memory_megabytes)),
        on.iter()
            .map(|run| run.history.lines_added)
            .min()
            .unwrap_or_default(),
        workload.lines_added,
        workload.files,
    );
    Ok((with - without, detail))
}

fn turn_storage(workload: &Workload) -> Outcome<(f64, String)> {
    let off = workload.run(false)?;
    let on = workload.run(true)?;
    let grown = on.history.total.saturating_sub(off.history.total);
    let used = megabytes(grown + on.temporary.most_held);
    let detail = format!(
        "{:.2} MB of history and {:.2} MB of temporary files at most; the history's is {:.2} MB \
         of diffs and {:.2} MB of file lists and the rest of the events; {} events; {} bytes left \
         in temporary storage after the run; {} files",
        megabytes(grown),
        megabytes(on.temporary.most_held),
        megabytes(on.history.diffs),
        megabytes(grown.saturating_sub(on.history.diffs)),
        on.history.events,
        on.left,
        workload.files,
    );
    Ok((used, detail))
}

fn megabytes(bytes: u64) -> f64 {
    bytes as f64 / 1e6
}

fn median(values: impl Iterator<Item = f64>) -> f64 {
    let mut values: Vec<f64> = values.collect();
    values.sort_by(f64::total_cmp);
    let middle = values.len() / 2;
    match values.len() {
        0 => 0.0,
        odd if odd % 2 == 1 => values[middle],
        _ => (values[middle - 1] + values[middle]) / 2.0,
    }
}

/// The repository a measured turn works in, and the turn.
struct Workload {
    scratch: ScratchDir,
    files: NonZeroUsize,
    pairs: NonZeroUsize,
    /// The lines the turn adds, over every file it changes.
    lines_added: u64,
}

/// What one run took and left.
struct Taken {
    seconds: f64,
    /// From the harness's last act to the end of the run.
    end_wait: f64,
    /// The seconds each snapshot took, in order.
    snapshots: Vec<f64>,
    memory_megabytes: f64,
    temporary: Temporary,
    history: History,
    /// The bytes under the run's temporary directory once it ended.
    left: u64,
}

#[derive(Default)]
struct Temporary {
    most_held: u64,
    written: u64,
}

#[derive(Default)]
struct History {
    total: u64,
    diffs: u64,
    events: usize,
    lines_added: u64,
}

impl Workload {
    fn new(files: NonZeroUsize, pairs: NonZeroUsize) -> Outcome<Self> {
        let scratch = ScratchDir::new("change-capture-workload")?;
        let repository = scratch.join("repository");
        fs::create_dir(&repository)?;
        git(&repository, &["init", "-q", "-b", "main"])?;
        git(&repository, &["config", "gc.auto", "0"])?;
        commit_files(&repository, files.get())?;
        let mut workload = Self {
            scratch,
            files,
            pairs,
            lines_added: 0,
        };
        workload.script_turn()?;
        Ok(workload)
    }

    /// Write the turn the harness plays: Claude Code's `stream-json`, around
    /// calls that really take their time and change files.
    fn script_turn(&mut self) -> Outcome<()> {
        let mut steps = Vec::new();
        let mut changing = 0;
        for call in 0..CALLS {
            let id = format!("call-{call}");
            steps.push(json!({"say": {"type": "assistant", "message": {"content": [
                {"type": "tool_use", "id": id, "name": "Bash", "input": {"command": "work"}}]}}}));
            let half = CALL_SECONDS / 2.0;
            let mut script = format!("sleep {half}\n");
            if call * CHANGING_CALLS / CALLS != (call + 1) * CHANGING_CALLS / CALLS {
                let lines = changing % 5 + 1;
                let mark = self.scratch.join(format!("changes/{changing}-{lines}"));
                writeln!(script, "touch '{}'", mark.display())?;
                for nth in 0..lines {
                    let file = file_name((changing * 7_919 + nth * 104_729) % self.files);
                    writeln!(script, "echo 'changed by call {call}' >> {file}")?;
                    self.lines_added += 1;
                }
                changing += 1;
            }
            writeln!(script, "sleep {half}")?;
            steps.push(json!({"sh": script}));
            steps.push(json!({"say": {"type": "user", "message": {"content": [
                {"type": "tool_result", "tool_use_id": id, "content": "ok"}]}}}));
        }
        let ended = self.scratch.join("ended");
        steps.push(json!({"sh": format!("touch '{}'", ended.display())}));
        steps.push(json!({"say":
            {"type": "result", "subtype": "success", "is_error": false, "result": "done"}}));
        fs::write(self.scratch.join("turn.json"), json!(steps).to_string())?;
        Ok(())
    }

    /// One whole `oneharness run` of the turn, over the repository as committed.
    fn run(&self, captures: bool) -> Outcome<Taken> {
        let repository = self.scratch.join("repository");
        git(&repository, &["checkout", "-q", "--", "."])?;
        // As a repository someone works in is: its index knows every file.
        git(&repository, &["status", "--short"])?;
        let [history, temporary, changes] =
            ["history", "temporary", "changes"].map(|name| self.scratch.join(name));
        for directory in [&history, &temporary, &changes] {
            if directory.exists() {
                fs::remove_dir_all(directory)?;
            }
            fs::create_dir(directory)?;
        }
        let config = self.scratch.join("oneharness.toml");
        fs::write(
            &config,
            format!("history = true\nhistory_file_changes = {captures}\n"),
        )?;

        let executable = std::env::current_exe()?;
        let mut command = Command::new(&executable);
        for (name, _) in std::env::vars_os() {
            if name.to_string_lossy().starts_with("ONEHARNESS_") {
                command.env_remove(name);
            }
        }
        command
            .args(["run", "--harness", "claude-code", "--prompt", "work"])
            .args(["--stream", "--format", "json", "--mode", "bypass"])
            .arg("--bin")
            .arg(format!("claude-code={}", executable.display()))
            .arg("--config")
            .arg(&config)
            .arg("--history-dir")
            .arg(&history)
            .arg("--cwd")
            .arg(&repository)
            .env(HARNESS, "1")
            .env("MOCK_TURN_STEPS", self.scratch.join("turn.json"))
            .env("TMPDIR", &temporary)
            .stdin(Stdio::null())
            .stdout(fs::File::create(self.scratch.join("stdout"))?);
        let began = Instant::now();
        let mut child = command.spawn()?;
        let mut watched = Watched::default();
        let status = loop {
            watched.look(&temporary, child.id());
            if let Some(status) = child.try_wait()? {
                break status;
            }
            std::thread::sleep(Duration::from_millis(2));
        };
        let seconds = began.elapsed().as_secs_f64();
        let finished = SystemTime::now();
        if !status.success() {
            return Err(format!("the measured run ended {status}").into());
        }
        let ended = fs::metadata(self.scratch.join("ended"))?.modified()?;
        let history = History::read(&history)?;
        // A change made before the first snapshot has read its file is not
        // recorded; every later one is.
        let owed = match watched.first_taken {
            Some(taken) if captures => lines_added_since(&changes, taken)?,
            None if captures => return Err("no snapshot was seen".into()),
            _ => 0,
        };
        let most = if captures { self.lines_added } else { 0 };
        if !(owed..=most).contains(&history.lines_added) {
            let recorded = history.lines_added;
            return Err(
                format!("{recorded} added lines were recorded, not {owed} to {most}").into(),
            );
        }
        Ok(Taken {
            seconds,
            end_wait: finished.duration_since(ended)?.as_secs_f64(),
            snapshots: watched.snapshots,
            memory_megabytes: watched.memory_megabytes,
            temporary: watched.temporary,
            history,
            left: bytes_under(&temporary),
        })
    }
}

/// What is seen of a run from beside it.
#[derive(Default)]
struct Watched {
    temporary: Temporary,
    snapshots: Vec<f64>,
    /// When the first snapshot was seen to be taken.
    first_taken: Option<SystemTime>,
    memory_megabytes: f64,
    /// The private index as last seen, which each snapshot may write anew.
    index: Option<SystemTime>,
    indexes_written: u64,
}

impl Watched {
    fn look(&mut self, temporary: &Path, pid: u32) {
        let held = bytes_under(temporary);
        self.temporary.most_held = self.temporary.most_held.max(held);
        // The peak so far, as the kernel keeps it.
        if let Some(peak) = fs::read_to_string(format!("/proc/{pid}/status"))
            .ok()
            .and_then(|status| {
                let line = status
                    .lines()
                    .find_map(|line| line.strip_prefix("VmHWM:"))?;
                line.trim().strip_suffix("kB")?.trim().parse::<f64>().ok()
            })
        {
            self.memory_megabytes = peak * 1024.0 / 1e6;
        }
        for directory in fs::read_dir(temporary).into_iter().flatten().flatten() {
            let directory = directory.path();
            if let Ok(taken) = fs::read_to_string(directory.join("taken")) {
                let taken: Vec<f64> = taken
                    .lines()
                    .filter_map(|line| Some(line.parse::<f64>().ok()? / 1000.0))
                    .collect();
                if taken.len() > self.snapshots.len() {
                    self.first_taken.get_or_insert_with(SystemTime::now);
                    self.snapshots = taken;
                }
            }
            let Ok(index) = fs::metadata(directory.join("index")) else {
                continue;
            };
            let written = index.modified().ok();
            if written != self.index {
                self.index = written;
                self.indexes_written += index.len();
            }
            let objects = bytes_under(&directory.join("objects"));
            self.temporary.written = self.temporary.written.max(self.indexes_written + objects);
        }
    }
}

/// The lines added by the calls that began changing files after `taken`, each
/// of which leaves a mark named `<nth>-<lines>` first.
fn lines_added_since(changes: &Path, taken: SystemTime) -> Outcome<u64> {
    let mut lines = 0;
    for mark in fs::read_dir(changes)? {
        let mark = mark?;
        if mark.metadata()?.modified()? > taken {
            let name = mark.file_name();
            let (_, added) = name
                .to_str()
                .and_then(|name| name.split_once('-'))
                .ok_or("a mark is not named for its lines")?;
            lines += added.parse::<u64>()?;
        }
    }
    Ok(lines)
}

fn names(metadata: &fs::Metadata) -> u64 {
    #[cfg(unix)]
    return std::os::unix::fs::MetadataExt::nlink(metadata);
    #[cfg(not(unix))]
    {
        let _ = metadata;
        1
    }
}

/// The bytes of every file under `directory` that is still there to be asked.
fn bytes_under(directory: &Path) -> u64 {
    fs::read_dir(directory)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| match entry.metadata() {
            Ok(metadata) if metadata.is_dir() => bytes_under(&entry.path()),
            // Another name for a file of the repository's takes no disk.
            Ok(metadata) if names(&metadata) > 1 => 0,
            Ok(metadata) => metadata.len(),
            Err(_) => 0,
        })
        .sum()
}

impl History {
    fn read(store: &Path) -> Outcome<Self> {
        let mut read = Self::default();
        for project in fs::read_dir(store)? {
            let project = project?.path();
            if project.file_name().is_some_and(|name| name == ".index.d") || !project.is_dir() {
                continue;
            }
            for session in fs::read_dir(project)? {
                read.session(&session?.path())?;
            }
        }
        Ok(read)
    }

    fn session(&mut self, session: &PathBuf) -> Outcome<()> {
        let text = fs::read_to_string(session)?;
        self.total += text.len() as u64;
        for line in text.lines() {
            let mut line: Value = serde_json::from_str(line)?;
            let Ok(event) = serde_json::from_value::<ActionEvent>(line["event"].take()) else {
                continue;
            };
            if let Some(summary) = FilesChanged::of(&event) {
                self.events += 1;
                self.lines_added += summary.added;
                // As the file holds it: a JSON string.
                self.diffs += json!(event.output).to_string().len() as u64;
            }
        }
        Ok(())
    }
}

/// Write the repository's files and commit them. The commit is streamed into one
/// pack, as a clone has: adding 100,000 files one object at a time takes minutes
/// on a busy disk.
fn commit_files(repository: &Path, files: usize) -> Outcome<()> {
    let mut import = Command::new("git")
        .args(["-c", "core.fsync=none", "-c", "core.compression=1"])
        .args(["fast-import", "--quiet", "--depth=0"])
        .current_dir(repository)
        .stdin(Stdio::piped())
        .spawn()?;
    let mut stream = BufWriter::new(import.stdin.take().ok_or("git takes no input")?);
    let message = "base";
    write!(
        stream,
        "commit refs/heads/main\ncommitter workload <workload@example.invalid> 0 +0000\n\
         data {}\n{message}\n",
        message.len()
    )?;
    for file in 0..files {
        let (name, text) = (file_name(file), content(file));
        let path = repository.join(&name);
        if let Some(directory) = path.parent().filter(|_| file % 100 == 0) {
            fs::create_dir_all(directory)?;
        }
        fs::write(path, &text)?;
        write!(
            stream,
            "M 100644 inline {name}\ndata {}\n{text}\n",
            text.len()
        )?;
    }
    drop(stream.into_inner()?);
    if !import.wait()?.success() {
        return Err("git fast-import failed".into());
    }
    git(repository, &["read-tree", "HEAD"])?;
    git(repository, &["update-index", "-q", "--refresh"])
}

fn file_name(file: usize) -> String {
    format!("d{:02}/s{:03}/f{file}.txt", file / 100 % 50, file / 100)
}

/// About [`FILE_BYTES`] of text no other file shares a line with.
fn content(file: usize) -> String {
    let mut text = String::with_capacity(FILE_BYTES + 64);
    let mut word = (file as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
    while text.len() < FILE_BYTES {
        word ^= word << 13;
        word ^= word >> 7;
        word ^= word << 17;
        let _ = writeln!(text, "line {word:016x} of an invented file {file}");
    }
    text
}

fn git(repository: &Path, args: &[&str]) -> Outcome<()> {
    let output = Command::new("git")
        .args(args)
        .current_dir(repository)
        .output()?;
    if output.status.success() {
        return Ok(());
    }
    let why = String::from_utf8_lossy(&output.stderr);
    Err(format!("git {}: {}", args.join(" "), why.trim()).into())
}
