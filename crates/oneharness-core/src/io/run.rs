//! The run engine: drive selected harnesses and return one [`RunReport`].
//!
//! This is `oneharness run` minus the process it used to require. The verb's
//! whole orchestration lives here — selection, validation, job construction,
//! the four execution models (parallel, fallback, streamed, server-submitted),
//! history, sessions, and report assembly — behind [`run`], which **returns**
//! the report instead of printing it. Nothing on this path writes to the
//! process's stdout; the `oneharness` binary is the thin shell that prints what
//! it gets back, and an in-process caller reads the same value.
//!
//! Four things a caller supplies that a subprocess hop used to give for free —
//! three through [`RunControls`], the fourth through [`run_supervised`]:
//!
//! * an [`EventSink`], so normalized events arrive **as they occur** rather than
//!   when the run ends (the CLI's sink is the one that writes the NDJSON stream
//!   protocol to its stdout);
//! * a [`CancelToken`], so the caller can tear the harness tree down through the
//!   ordinary [`crate::io::runner`] `Finish::Terminate` path — a harness is its
//!   own process-group leader, so nothing the caller signals reaches it;
//! * whether oneharness may own the host's SIGINT/SIGTERM disposition
//!   ([`RunControls::signal_cancel`]), which the CLI wants and an embedder with
//!   its own signal handling does not;
//! * a [`ProcessSupervisor`] ([`run_supervised`]), so the caller can put each
//!   harness child into the process group / job object it supervises — the
//!   grouping the subprocess hop provided, without which a watchdog cannot see
//!   the harness subtree as one unit and the caller's own kill does not reap it.
//!
//! Diagnostics still go to the host's stderr (`eprintln!`), exactly as the CLI
//! emitted them, so a warning a run produces is never silently dropped.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

/// Finite backstop applied only when an omitted timeout meets a mode that may
/// wait for interactive approval headlessly.
pub const APPROVAL_WAIT_TIMEOUT_SECS: u64 = 120;

use crate::domain::batch::{self, BatchStrategy};
use crate::domain::control::{self, ControlReport, ControlShape, DialAddress};
use crate::domain::dialogue::{Dialogue, DialogueConfig, DialogueResume};
use crate::domain::events::ActionEvent;
use crate::domain::fallback::{self, RunMode};
use crate::domain::file_changes::WindowChange;
use crate::domain::grant;
use crate::domain::harness::{
    self, BuildCtx, HarnessIdentity, HarnessSpec, NativeSchemaArg, PromptDelivery, SystemFile,
};
use crate::domain::http::{self, HttpShape};
use crate::domain::lean;
use crate::domain::mock::{self, MockDelivery};
use crate::domain::mode::{ApprovalPosture, ModeHeadless, PermissionMode};
use crate::domain::report::{
    BatchReport, Capture, CodexReindex, CodexReindexStarted, FallThrough, FallbackReport,
    OutputFormat, RunReport, RunResult, SessionReport, SkillDelivery, Status, SCHEMA_VERSION,
};
use crate::domain::select::select_specs;
use crate::domain::session::{self, SessionPlan, SessionRecord};
use crate::domain::signals::Usage;
use crate::domain::structured::{self, NativeSchema, Schema};
use crate::domain::{events, normalize, signals};
use crate::errors::{OneharnessError, RunModeOrigin};
use crate::io::cancel::{self, CancelToken};
use crate::io::confidentiality::LiveOwnership;
use crate::io::config as config_io;
use crate::io::control as control_io;
use crate::io::crush_store as crush_store_io;
use crate::io::detect::{self, BinOverrides};
use crate::io::file_changes as file_changes_io;
use crate::io::history::{self, HistoryWriter};
use crate::io::hooks::{self as hooks_io, HookSnapshot, Scope};
use crate::io::http_turn;
use crate::io::identity::{
    variant_environment, variant_unprovisioned_identity, UnprovisionedIdentity,
};
use crate::io::lean as lean_io;
use crate::io::model_catalog;
#[cfg(unix)]
use crate::io::run_overlay::{self, HelperLaunch, RunOverlay};
use crate::io::runner::{self, Job, NextRun, Outcome, ProcessSupervisor, SpawnControls};
use crate::io::server_pool;
use crate::io::session as session_io;
use crate::io::skill_invocation as skill_invocation_io;
use crate::io::skill_ledger::{HeldSkill, SkillLedger};
use crate::skills::{self, LoadedSkill};

/// Every harness the run drove succeeded (or was tolerably absent).
pub const EXIT_OK: i32 = 0;
/// At least one harness failed — see `results[].status` / `results[].error`.
/// (The `oneharness` CLI reserves 2 for its own usage/configuration faults,
/// which surface here as an [`OneharnessError`] instead.)
pub const EXIT_FAILURE: i32 = 1;

/// What an [`EventSink`] asks the run to do next.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SinkStep {
    /// Keep running — deliver the next event when it arrives.
    Continue,
    /// Stop now: the consumer has seen enough (it short-circuited on an observed
    /// action, or its own output went away). The run tears the harness tree down
    /// through the ordinary terminate path and still returns a report.
    Stop,
}

pub use crate::domain::history::RunBegun;

/// Where a run announces its history location and publishes streamed events.
///
/// The primitive one layer down ([`crate::io::runner::run_job_streaming`]) has
/// always taken a per-line callback; this is what carries it out to a caller.
/// The `oneharness` binary's sink writes the NDJSON stream protocol to its own
/// stdout, which is why nothing in this module does.
pub trait EventSink {
    /// Locate a history-enabled candidate as it begins, whether or not the run streams.
    fn run_began(&mut self, _begun: &RunBegun) -> SinkStep {
        SinkStep::Continue
    }

    /// Deliver one event, attributed to the plan entry that produced it
    /// (`harness_id` is the variant-qualified selector, so a model fan-out's
    /// repeated harness is still attributable). Returning [`SinkStep::Stop`]
    /// ends the run.
    fn event(&mut self, harness_id: &str, event: &ActionEvent) -> SinkStep;

    /// Codex is about to start without a seeded thread index and will index the
    /// real sessions itself before its turn, silently and for up to hours.
    /// Called right before that Codex starts, whether or not the run streams.
    fn codex_reindex(&mut self, _started: &CodexReindexStarted) -> SinkStep {
        SinkStep::Continue
    }
}

struct StreamFilteredSink<'a> {
    sink: &'a mut dyn EventSink,
    stream: bool,
}

impl EventSink for StreamFilteredSink<'_> {
    fn run_began(&mut self, begun: &RunBegun) -> SinkStep {
        self.sink.run_began(begun)
    }

    fn event(&mut self, harness_id: &str, event: &ActionEvent) -> SinkStep {
        if self.stream {
            self.sink.event(harness_id, event)
        } else {
            SinkStep::Continue
        }
    }

    fn codex_reindex(&mut self, started: &CodexReindexStarted) -> SinkStep {
        self.sink.codex_reindex(started)
    }
}

/// The caller-owned side channels of a run: where events go, how it is
/// cancelled, whose signal disposition applies, and which version the report
/// names.
///
/// [`Default`] is the embedder's baseline — no sink, a fresh token, the host's
/// own signal handling left alone, and the engine's version on the report.
///
/// Every field is public and the struct is exhaustively constructible, which is
/// exactly why a *new* side channel does not arrive here: adding a field breaks
/// every literal a consumer has already written, so a capability that is purely
/// additive would ship as a major bump. New ones take their own entry point
/// instead — [`run_supervised`] is the first, and this struct passes through it
/// unchanged.
#[derive(Default)]
pub struct RunControls<'a> {
    /// Receives each normalized event of a **streaming** run
    /// ([`RunRequest::stream`], or `stream` in config / `ONEHARNESS_STREAM`).
    /// A buffered run publishes nothing incrementally, so this is never called
    /// for one — its events are on the returned report.
    pub events: Option<&'a mut dyn EventSink>,
    /// Cancels this run. Cancelling terminates each harness tree the run spawned
    /// through `Finish::Terminate` — a harness is its own process-group leader,
    /// so a signal the caller sends its own group never reaches one — and the
    /// run still returns a report, with the cut-short harnesses as
    /// [`Status::Cancelled`].
    pub cancel: CancelToken,
    /// Install SIGINT/SIGTERM (Unix) / console-control (Windows) handlers that
    /// cancel the run instead of killing the host. Process-global and therefore
    /// opt-in: the CLI sets it, an embedder with its own signal handling leaves
    /// it `false` and cancels [`RunControls::cancel`] itself.
    // llmlint: ignore[changed_behavior_has_e2e] The `true` arm is already driven end to end by `a_host_signal_cancels_the_run_and_terminates_a_silent_harness` (tests/cli.rs), which SIGTERMs a real `oneharness run` — the CLI is the only caller that sets this — and asserts the harness's descendant stopped and the report still landed; the `false` arm is what every test in tests/library.rs runs under. A second test would have to install a process-wide handler and signal its own test process, which under the `cargo test` fallback (one process, many tests) poisons its siblings.
    pub signal_cancel: bool,
    /// The version the report attributes the run to. `None` uses this engine's
    /// own crate version; the CLI passes its binary version so `oneharness run`
    /// keeps naming the shipped artifact.
    pub version: Option<String>,
}

/// What a finished [`run`] hands back: the report, the exit code it maps to, and
/// the two things the CLI shell needs to reproduce its output byte for byte.
pub struct RunOutcome {
    /// The report — the same document `oneharness run` prints on stdout.
    pub report: RunReport,
    /// [`EXIT_OK`] or [`EXIT_FAILURE`], by the run mode's own success rule.
    pub exit_code: i32,
    /// Whether the run published incrementally, so a consumer that read the
    /// events closes with the terminal `{"type":"result",…}` envelope.
    pub streamed: bool,
    /// The one-line summary a non-zero `exit_code` deserves, naming which
    /// harnesses did not succeed. `None` on success. The CLI writes it to stderr
    /// after the report so the stdout document stays first.
    pub failure_summary: Option<String>,
}

/// A session continuation: the harness's own session id, and whether to branch
/// a new session from it instead of appending to it.
///
/// One value rather than two fields, because forking is a property *of* a
/// resume — there is nothing to branch from without one, and no adapter emits
/// its fork flag ([`crate::domain::harness::BuildCtx::fork`]) outside the
/// `--resume` arm.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Resume {
    /// The harness's native session id, as it reported one.
    // llmlint: ignore[invalid_states_unrepresentable] A native session id is opaque provider text with no shared grammar across the eight harnesses (a UUID here, a thread id there); the engine forwards it verbatim through each adapter's verified `--resume` mapping, and a harness that cannot resolve it answers with the `session_not_found` classification — the only validation that could be honest.
    pub session: String,
    /// Branch a new session from [`Resume::session`] instead of appending, so
    /// the original (and its cached prefix) is untouched. Only for a harness
    /// that declares `supports_fork`; others are a loud usage error.
    pub fork: bool,
}

/// One run, as data.
///
/// Field-for-field the `oneharness run` flag surface (the binary's clap `RunArgs`
/// converts into this), minus `--compact`: that is about how the shell *prints*
/// the report, not how the engine produces it. Every field is a plain owned
/// value, so a library caller builds one with [`Default`] and struct-update
/// syntax — which also keeps a future field from breaking them:
///
/// ```
/// use oneharness_core::io::run::RunRequest;
/// let request = RunRequest {
///     harness: vec!["claude-code".to_string()],
///     prompt: vec!["say hi".to_string()],
///     ..RunRequest::default()
/// };
/// assert!(!request.all);
/// ```
///
/// The layered defaults still apply: anything left unset falls through to the
/// discovered `oneharness.toml` files and the `ONEHARNESS_*` environment
/// overrides, exactly as it does for the CLI. Set [`RunRequest::no_config`] for a
/// hermetic run.
///
/// Where the CLI spells a choice as a mutually-exclusive *pair* of flags, this
/// carries the one value they resolve to, so the conflicting state cannot be
/// built at all: `--stream`/`--no-stream` and `--history`/`--no-history` are one
/// `Option<bool>` each (`None` = defer to config), `--bypass`/`--no-bypass` fold
/// into [`RunRequest::mode`] (they are shorthands for one), and `--fork` lives
/// inside the [`Resume`] it has no meaning without. The binary's own conversion
/// applies clap's precedence on the way in.
#[derive(Debug, Clone, Default)]
pub struct RunRequest {
    /// Run against every supported harness.
    pub all: bool,
    /// Harness id(s) to run, in priority order (`base` or `base:variant`).
    pub harness: Vec<String>,
    /// Replace this selected harness's provider process with oneharness's own
    /// deterministic mock responder (a test hook).
    pub mock_harness: Vec<String>,
    /// Harness id(s) to exclude under [`RunRequest::all`].
    pub exclude: Vec<String>,
    /// The prompt(s) to send. More than one makes this a **batch**: one harness
    /// fanned over each prompt, sharing the cacheable system/model prefix.
    pub prompt: Vec<String>,
    /// Files to read further whole prompts from; `-` reads stdin once.
    pub prompt_file: Vec<String>,
    /// The model(s). More than one is a **model fan-out** (harness × model).
    pub model: Vec<String>,
    /// Supplied system text: Claude uses its native system file; other harnesses
    /// fold it into the user turn (Goose loses native system-slot priority).
    pub system: Option<String>,
    /// Reasoning / thinking effort, forwarded verbatim to a harness that
    /// exposes one on the argv.
    pub reasoning: Option<String>,
    /// Read the system prompt from a file (`-` for stdin) instead of inline.
    pub system_file: Option<String>,
    /// Continue a prior session by its native id, optionally branching it.
    pub resume: Option<Resume>,
    /// Continue (or start) a conversation by a stable, caller-owned name.
    pub session: Option<String>,
    /// Where the [`RunRequest::session`] store lives.
    pub session_dir: Option<PathBuf>,
    /// Open the out-of-band turn-control socket for the run's lifetime.
    pub control: bool,
    /// Pin the output format requested from each harness.
    pub output_format: Option<OutputFormat>,
    /// Surface each harness's normalized tool-call `events`.
    pub events: bool,
    /// Publish events incrementally to [`RunControls::events`] as they occur.
    /// `None` defers to `stream` in config / `ONEHARNESS_STREAM` (off by
    /// default); `Some` overrides it in either direction.
    pub stream: Option<bool>,
    /// A one-shot mock/spy ruleset for the selected harnesses' tool calls.
    pub mock_rules: Option<PathBuf>,
    /// Append one JSONL record per observed tool call to this file.
    pub spy_file: Option<PathBuf>,
    /// Constrain each harness's final answer to this JSON Schema file.
    pub schema: Option<PathBuf>,
    /// Max re-prompts when a response fails schema validation (default 2).
    pub schema_max_retries: Option<u32>,
    /// Max retries for a zero-work Codex server-overloaded refusal; omitted
    /// uses [`crate::domain::config::SERVER_OVERLOADED_MAX_RETRIES_DEFAULT`].
    pub server_overloaded_max_retries: Option<u32>,
    /// Also write each harness's raw stdout/stderr under this directory.
    pub output_dir: Option<PathBuf>,
    /// Per-harness timeout in seconds; omitted or zero means no timeout.
    pub timeout: Option<u64>,
    /// Compact a session's context once it reaches this many tokens. `None`
    /// defers to config `auto_compact_tokens` / `ONEHARNESS_AUTO_COMPACT_TOKENS`;
    /// unset everywhere changes nothing. See [`crate::domain::lean`].
    pub auto_compact_tokens: Option<std::num::NonZeroU64>,
    /// The built-in tool classes a turn loads; every other built-in tool is
    /// not loaded. `None` defers to config `tool_set`; unset everywhere loads
    /// what each harness loads today.
    pub tool_set: Option<Vec<crate::domain::lean::ToolClass>>,
    /// `Some(false)` loads no skills list. `None` defers to config.
    pub load_skills: Option<bool>,
    /// `Some(false)` loads no MCP server or MCP tool. `None` defers to config.
    pub load_mcp: Option<bool>,
    /// `Some(true)` makes the run's system text replace each harness's own
    /// system prompt instead of being appended to it; `Some(false)` appends
    /// whatever config says. `None` defers to config `replace_system` /
    /// `ONEHARNESS_REPLACE_SYSTEM`. Without system text it changes nothing. A
    /// harness with no replacing knob is refused for such a run as
    /// [`crate::domain::signals::FailureKind::UnsupportedInput`], never handed
    /// the text to append.
    pub replace_system: Option<bool>,
    /// Image files attached to the prompt as images the model sees, in this
    /// order, a file named twice attached once. Each is labelled with its path
    /// as given ([`crate::domain::lean::image_label`]) and, past its harness's
    /// unscaled limit, cut into full-resolution parts
    /// ([`crate::domain::lean::cut_image`]). A missing or unreadable file is
    /// refused before any harness starts; a harness without image input, or
    /// one whose per-turn count the images exceed once cut, is refused for
    /// this run as [`crate::domain::signals::FailureKind::UnsupportedInput`];
    /// when no harness of the run can carry them, the run is
    /// [`OneharnessError::ImageCountExceeded`] and nothing spawns.
    pub images: Vec<PathBuf>,
    /// Repository skills, by name, each delivered into every candidate's
    /// context in this order. Each is found from [`RunRequest::cwd`] with
    /// [`crate::skills::locate`] before anything spawns; one that is not
    /// found refuses the run ([`OneharnessError::RequiredSkill`]). Each
    /// result records what it was given in
    /// [`crate::domain::report::RunResult::skills`]. Empty changes nothing.
    // llmlint: ignore[invalid_states_unrepresentable] The shared contract the next consumers build against fixes required skill names as plain strings; each is validated by `skills::validate_name` (inside `skills::locate`) before anything spawns, and an invalid one refuses the run with exit 2.
    pub required_skills: Vec<String>,
    /// Working directory each harness process runs in; also where project
    /// config discovery starts.
    pub cwd: Option<PathBuf>,
    /// Extra `KEY=VALUE` environment for each harness process.
    pub env: Vec<String>,
    /// The approval mode requested from each harness. `None` defers to config
    /// `mode` (then the legacy config `bypass`, then [`PermissionMode::Default`]).
    /// The CLI's `--bypass` / `--no-bypass` shorthands resolve into this.
    pub mode: Option<PermissionMode>,
    /// Silence the warning that the chosen mode may block on an approval prompt.
    pub permit_prompts: bool,
    /// Load configuration from exactly these files, in order, skipping
    /// user/project discovery — the repeatable `--config` flag. Each later file
    /// (its own `extends` chain beneath it) overrides the earlier ones; empty
    /// means discovery. See [`crate::io::config::load_layers`].
    // llmlint: ignore[invalid_states_unrepresentable] shape fixed by manager ruling 1; the config/no_config pair predates this change, the SDKs refuse both together and the library gives no_config precedence.
    pub config: Vec<PathBuf>,
    /// Ignore every configuration file and `ONEHARNESS_*` override. Takes
    /// precedence over `config`: set together, no file is loaded.
    pub no_config: bool,
    /// Maximum harnesses (or batch prompts) to run concurrently.
    pub max_parallel: Option<usize>,
    /// How a batch run schedules its calls.
    pub batch_strategy: Option<BatchStrategy>,
    /// The fallback priority chain (the default when unset here and in every
    /// config layer) or parallel.
    pub run_mode: Option<RunMode>,
    /// Build and report each command without executing it (dry run).
    pub print_command: bool,
    /// Harness binary overrides, `ID=PATH`.
    pub bin: Vec<String>,
    /// Treat a not-installed harness as a failure.
    pub require_available: bool,
    /// Record this run to the normalized cross-harness history store. `None`
    /// defers to `history` in config / `ONEHARNESS_HISTORY` (off by default);
    /// `Some` overrides it in either direction.
    pub history: Option<bool>,
    /// Directory history is written to.
    pub history_dir: Option<PathBuf>,
    /// The run's pointer file: with history on, every harness run this run
    /// begins appends one [`crate::domain::history::HistoryPointer`] line here
    /// saying where its session went. `None` defers to config
    /// `history_pointer_file` / `ONEHARNESS_HISTORY_POINTER_FILE`; unset
    /// everywhere writes none.
    pub history_pointer_file: Option<PathBuf>,
    /// Human-meaningful name for this history session.
    pub history_name: Option<String>,
    /// Validated `KEY=VALUE` labels attached to every history record.
    pub history_label: Vec<String>,
    /// Extra arguments appended verbatim to each harness command.
    pub passthrough: Vec<String>,
}

/// How long a freshly launched control server is given to start answering. A
/// launched server is not a reachable one — opencode takes seconds to bind, and
/// crush's socket file appears before it accepts — so this is generous; the
/// run's own timeout bounds it further.
const SERVER_READY_WINDOW: Duration = Duration::from_secs(90);

/// How many times one dispatch will launch a control server before giving up.
/// One relaunch, and only for a server that exited during bring-up — see
/// [`bring_up_server`] for which failure earns it and why the other does not.
const SERVER_START_ATTEMPTS: usize = 2;

/// Own sensitive prompt files until all attempts finish. Register each exclusively
/// created file before writing, so even a partial write is removed on return.
#[derive(Default)]
struct TempPromptFiles(Vec<PathBuf>, Option<PathBuf>);

impl Drop for TempPromptFiles {
    fn drop(&mut self) {
        for path in &self.0 {
            let _ = std::fs::remove_file(path);
        }
    }
}

impl TempPromptFiles {
    fn write(
        &mut self,
        id: &str,
        index: usize,
        contents: &str,
    ) -> Result<PathBuf, OneharnessError> {
        self.write_as(id, index, contents, "txt")
    }

    /// [`TempPromptFiles::write`] under a file `extension` of the caller's.
    fn write_as(
        &mut self,
        id: &str,
        index: usize,
        contents: &str,
        extension: &str,
    ) -> Result<PathBuf, OneharnessError> {
        self.write_bytes(id, index, contents.as_bytes(), extension)
    }

    /// [`TempPromptFiles::write_as`] for content that is not text (an image
    /// part).
    fn write_bytes(
        &mut self,
        id: &str,
        index: usize,
        contents: &[u8],
        extension: &str,
    ) -> Result<PathBuf, OneharnessError> {
        use std::io::Write;
        let path = self
            .1
            .clone()
            .unwrap_or_else(std::env::temp_dir)
            .join(format!(
                "oneharness-input-{id}-{}-{index}.{extension}",
                uuid::Uuid::now_v7()
            ));
        let error = |source| OneharnessError::PromptFile {
            path: path.display().to_string(),
            source,
        };
        let mut file = create_private_prompt_file(&path).map_err(error)?;
        self.0.push(path.clone());
        file.write_all(contents).map_err(error)?;
        Ok(path)
    }
}

#[cfg(unix)]
fn create_private_prompt_file(path: &std::path::Path) -> std::io::Result<std::fs::File> {
    use std::os::unix::fs::OpenOptionsExt;
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
}

/// Create with a protected DACL granting only the owner read, write and delete.
/// Security is applied atomically at creation, before any content is written.
#[cfg(windows)]
fn create_private_prompt_file(path: &std::path::Path) -> std::io::Result<std::fs::File> {
    use std::os::windows::{ffi::OsStrExt, io::FromRawHandle};
    use windows_sys::Win32::{
        Foundation::{CloseHandle, LocalFree, INVALID_HANDLE_VALUE},
        Security::{
            Authorization::{
                ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW,
            },
            GetTokenInformation, TokenUser, SECURITY_ATTRIBUTES, TOKEN_QUERY, TOKEN_USER,
        },
        Storage::FileSystem::{CreateFileW, CREATE_NEW, FILE_ATTRIBUTE_NORMAL, FILE_GENERIC_WRITE},
        System::Threading::{GetCurrentProcess, OpenProcessToken},
    };
    let path: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    let mut descriptor = std::ptr::null_mut();
    // SAFETY: buffers are sized by the OS and aligned for TOKEN_USER; handles
    // and LocalAlloc strings are released before every return. Terminated
    // strings and descriptors live through their calls. A successful file
    // handle is transferred to File exactly once.
    unsafe {
        let mut token = std::ptr::null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
            return Err(std::io::Error::last_os_error());
        }
        let mut size = 0;
        GetTokenInformation(token, TokenUser, std::ptr::null_mut(), 0, &mut size);
        let mut buffer = vec![0usize; (size as usize).div_ceil(std::mem::size_of::<usize>())];
        let ok = GetTokenInformation(
            token,
            TokenUser,
            buffer.as_mut_ptr().cast(),
            size,
            &mut size,
        );
        let error = std::io::Error::last_os_error();
        CloseHandle(token);
        if ok == 0 {
            return Err(error);
        }
        let user = &*buffer.as_ptr().cast::<TOKEN_USER>();
        let mut sid = std::ptr::null_mut();
        if ConvertSidToStringSidW(user.User.Sid, &mut sid) == 0 {
            return Err(std::io::Error::last_os_error());
        }
        let mut len = 0;
        while *sid.add(len) != 0 {
            len += 1;
        }
        let sid_text = String::from_utf16_lossy(std::slice::from_raw_parts(sid, len));
        LocalFree(sid.cast());
        // Name the actual token user as owner and sole trustee, including when
        // an elevated token's default owner would be the Administrators group.
        let sddl: Vec<u16> = format!("O:{sid_text}D:P(A;;GRGWSD;;;{sid_text})")
            .encode_utf16()
            .chain(Some(0))
            .collect();
        if ConvertStringSecurityDescriptorToSecurityDescriptorW(
            sddl.as_ptr(),
            1,
            &mut descriptor,
            std::ptr::null_mut(),
        ) == 0
        {
            return Err(std::io::Error::last_os_error());
        }
        let attributes = SECURITY_ATTRIBUTES {
            nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: descriptor,
            bInheritHandle: 0,
        };
        let handle = CreateFileW(
            path.as_ptr(),
            FILE_GENERIC_WRITE,
            0,
            &attributes,
            CREATE_NEW,
            FILE_ATTRIBUTE_NORMAL,
            std::ptr::null_mut(),
        );
        let error = std::io::Error::last_os_error();
        LocalFree(descriptor);
        if handle == INVALID_HANDLE_VALUE {
            Err(error)
        } else {
            Ok(std::fs::File::from_raw_handle(handle))
        }
    }
}

/// What one unit's inputs ask of [`plan_input`]: its system text and whether
/// that text replaces the harness's own prompt, and its schema with the
/// native path chosen for it (`None` keeps the schema on the prompt).
struct UnitInput<'a> {
    system: Option<&'a str>,
    replace_system: bool,
    schema: Option<&'a Schema>,
    native_schema: Option<NativeSchema>,
}

/// Apply the registry's delivery route to every input, including dry runs.
/// Control owns its transport: the assembled text rides its initial turn.
/// It is what sets [`HarnessPlan::system_file`] and
/// [`HarnessPlan::schema_route`], each with the payload its route reads.
fn plan_input(
    plan: &mut HarnessPlan,
    spec: &HarnessSpec,
    input: &UnitInput<'_>,
    index: usize,
    temp_files: &mut TempPromptFiles,
    dry_run: bool,
) -> Result<(), OneharnessError> {
    let li = &spec.large_input;
    // A replacing knob reads a file on every harness that has one, so a
    // replace run materializes the text even where it would otherwise fold.
    let replace = input.replace_system;
    if let Some(text) = input
        .system
        .filter(|_| li.system_file_flag.is_some() || replace)
    {
        let path = if dry_run {
            // Symbolic only: dry runs neither create files nor launch a child.
            "<private-system-prompt-file>".to_string()
        } else {
            temp_files
                .write(spec.id, index, text)?
                .display()
                .to_string()
        };
        plan.system_file = Some(if replace {
            PlannedSystemFile::Replace(path)
        } else {
            PlannedSystemFile::Append(path)
        });
    }
    plan.schema_route = match (input.schema, input.native_schema) {
        (Some(sch), Some(native)) if native.takes_file() => SchemaRoute::File(if dry_run {
            "<private-schema-file>".to_string()
        } else {
            temp_files
                .write(&format!("{}-schema", spec.id), index, sch.as_text())?
                .display()
                .to_string()
        }),
        (Some(_), Some(_)) => SchemaRoute::Inline,
        _ => SchemaRoute::Prompt,
    };
    if li.prompt_stdin && plan.delivery == PromptDelivery::Argv {
        plan.delivery = PromptDelivery::Stdin;
    }
    Ok(())
}

/// Drive the requested harnesses and return the report.
///
/// The whole `oneharness run` verb, minus its process: selection and validation
/// (every refusable shape is a loud [`OneharnessError`] before anything spawns),
/// job construction, the execution model the request implies, history, the
/// session store, and the assembled [`RunReport`]. A harness's own behavior is
/// never an error here — a missing binary is `skipped`, a non-zero exit is
/// `nonzero`, a hang is `timeout`, a cancellation is `cancelled` — so `Err` means
/// the *request* could not be honored, and `Ok` always carries a report.
///
/// Nothing on this path writes to the process's stdout. Warnings go to stderr.
///
/// ```no_run
/// use oneharness_core::io::run::{run, RunControls, RunRequest};
///
/// let request = RunRequest {
///     harness: vec!["claude-code".to_string()],
///     prompt: vec!["say hi".to_string()],
///     ..RunRequest::default()
/// };
/// let outcome = run(&request, RunControls::default())?;
/// println!("{}", outcome.report.results[0].text.as_deref().unwrap_or(""));
/// # Ok::<(), oneharness_core::errors::OneharnessError>(())
/// ```
pub fn run(args: &RunRequest, controls: RunControls<'_>) -> Result<RunOutcome, OneharnessError> {
    run_supervised(args, controls, None)
}

/// [`run`], with the caller's own claim on every harness child it spawns.
///
/// `supervisor` puts each one into the **process group (POSIX) or job object
/// (Windows) the caller supervises** — the grouping a consumer had for free
/// while it drove the `oneharness` binary as a subprocess, and which calling the
/// engine in-process otherwise takes away: without it an activity watchdog
/// cannot see a harness subtree as one unit (a busy member reads as idle), and a
/// kill the caller issues does not reap the tree, leaving paid harness processes
/// running. `None` is [`run`] exactly.
///
/// oneharness still owns and tears down every tree it spawns; only a `spawning`
/// hook that re-parents the child's process group moves that responsibility, and
/// then only for the part it took. [`ProcessSupervisor`] states the division and
/// where each hook sits.
///
/// It is a second entry point rather than a field on [`RunControls`] because
/// that struct is exhaustively constructible by every embedder: a field there
/// would break the literals consumers have already written, turning an
/// otherwise additive capability into a major release. Pass the same
/// [`RunControls`] through here.
///
/// ```no_run
/// use std::process::Child;
/// use oneharness_core::io::run::{run_supervised, RunControls, RunRequest};
/// use oneharness_core::io::runner::ProcessSupervisor;
///
/// struct Watchdog;
/// impl ProcessSupervisor for Watchdog {
///     fn spawned(&self, child: &Child) {
///         // The harness leads its own process group, so this pid is the pgid a
///         // watchdog can poll and a kill can reap.
///         eprintln!("harness pid {}", child.id());
///     }
/// }
///
/// let request = RunRequest::default();
/// let outcome = run_supervised(&request, RunControls::default(), Some(&Watchdog))?;
/// # let _ = outcome;
/// # Ok::<(), oneharness_core::errors::OneharnessError>(())
/// ```
pub fn run_supervised(
    args: &RunRequest,
    controls: RunControls<'_>,
    supervisor: Option<&dyn ProcessSupervisor>,
) -> Result<RunOutcome, OneharnessError> {
    let project = args
        .cwd
        .clone()
        .unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")));
    let loaded = config_io::load(&args.config, args.no_config, &project)?;
    let sealed = if loaded.config.domain.is_some() {
        let domain = crate::io::confidentiality::Domain::from_config(&loaded.config)
            .map_err(|_| sealed_error())?
            .ok_or_else(sealed_error)?;
        domain
            .store()
            .and_then(|store| store.put("preflight", &uuid::Uuid::now_v7().to_string(), b""))
            .map_err(|_| sealed_error())?;
        let inherited = domain.inherited_live().map_err(|_| sealed_error())?;
        let ownership = if inherited.is_none() {
            LiveOwnership::Owned
        } else {
            LiveOwnership::Inherited
        };
        let live = match inherited {
            Some(live) => live,
            None => crate::io::confidentiality::fresh_live_id()
                .and_then(|id| domain.open_live(id.as_str()))
                .map_err(|_| sealed_error())?,
        };
        // Prompt files are written through the area's `tmp` before any
        // candidate's billing check, so it is an owned directory by then.
        live.child_directory(&["tmp"]).map_err(|_| sealed_error())?;
        Some(SealedRun {
            domain,
            live,
            ownership,
            history_ids: Default::default(),
        })
    } else {
        None
    };
    let mut routed = args.clone();
    if let Some(sealed) = &sealed {
        routed.session_dir = Some(sealed.live.path().join("session"));
    }
    // A sealed turn's one writable directory is its live area, so a run
    // pointed anywhere else would work where its sandbox lets it write nothing
    // and its file tools write what they may.
    let outside = sealed.as_ref().is_some_and(|sealed| {
        !crate::io::confidentiality::resolving_path(&project).starts_with(sealed.live.path())
    });
    let outcome = if outside {
        Err(sealed_refusal(
            "its working directory is outside its live area; run it from inside the area \
             a `oneharness domain exec` opens",
        ))
    } else {
        run_inner(&routed, controls, supervisor, sealed.as_ref(), loaded)
    };
    if let Some(sealed) = sealed {
        let archived = (|| -> Result<(), OneharnessError> {
            for id in sealed
                .history_ids
                .lock()
                .map_err(|_| sealed_error())?
                .iter()
            {
                let id = id.to_string();
                let full = match &outcome {
                    Ok(outcome) => {
                        serde_json::json!({"type":"run-outcome", "report":outcome.report, "root":sealed.domain.root(), "live":sealed.live.path(), "session":args.session})
                    }
                    Err(error) => {
                        serde_json::json!({"type":"error", "error":format!("{error:?}"), "root":sealed.domain.root(), "live":sealed.live.path()})
                    }
                };
                let mut bytes = serde_json::to_vec(&full)?;
                bytes.push(b'\n');
                let reference = sealed
                    .domain
                    .store()
                    .and_then(|store| store.put("history", &id, &bytes))
                    .map_err(|_| sealed_error())?;
                sealed
                    .domain
                    .seal_live(&sealed.live, &reference)
                    .map_err(|_| sealed_error())?;
            }
            Ok(())
        })();
        let closed = if matches!(sealed.ownership, LiveOwnership::Owned) {
            sealed.live.close().map(|_| ()).map_err(|_| sealed_error())
        } else {
            Ok(())
        };
        archived?;
        closed?;
        outcome.map_err(|error| {
            if is_sealed_refusal(&error) {
                error
            } else {
                sealed_error()
            }
        })
    } else {
        outcome
    }
}

fn sealed_error() -> OneharnessError {
    OneharnessError::EnvConfigInvalid("sealed domain operation failed".to_string())
}

/// What opens every refusal of a sealed run's own configuration: the one
/// kind of sealed error whose text is shown, since it names configuration
/// (a flag, a mode, a reason) and never anything the domain holds.
const SEALED_REFUSAL: &str = "sealed run refused: ";

/// A usage refusal of a sealed run, made before anything is spawned.
fn sealed_refusal(why: &str) -> OneharnessError {
    OneharnessError::DomainRefused(format!("{SEALED_REFUSAL}{why}"))
}

fn is_sealed_refusal(error: &OneharnessError) -> bool {
    matches!(error, OneharnessError::DomainRefused(_))
}

struct SealedRun {
    domain: crate::io::confidentiality::Domain,
    live: crate::io::confidentiality::LiveArea,
    ownership: LiveOwnership,
    history_ids: std::sync::Arc<std::sync::Mutex<Vec<crate::domain::history::HistoryId>>>,
}

fn run_inner(
    args: &RunRequest,
    controls: RunControls<'_>,
    supervisor: Option<&dyn ProcessSupervisor>,
    sealed: Option<&SealedRun>,
    loaded: config_io::LoadedConfig,
) -> Result<RunOutcome, OneharnessError> {
    // Shared diagnostics may contain harness output or routed paths.
    macro_rules! eprintln { ($($arg:tt)*) => { if sealed.is_none() { std::eprintln!($($arg)*); } } }
    let RunControls {
        events: mut event_sink,
        cancel,
        signal_cancel,
        version,
    } = controls;
    // The two side channels every spawn in this run answers to, resolved once so
    // each driver hands the runner the same pair: the token that tears a harness
    // tree down, and the caller that may also own it.
    let spawn = SpawnControls {
        cancel: &cancel,
        supervisor,
        turns: None,
    };
    // Project config is discovered from where the harnesses will run (--cwd,
    // else the current directory): the project being operated on is the one
    // whose config should apply.
    let project_start = match &args.cwd {
        Some(dir) => dir.clone(),
        None => std::env::current_dir().unwrap_or_else(|_| std::path::PathBuf::from(".")),
    };
    let cfg = &loaded.config;
    // While any domain is declared, a run is held out of every one but its
    // own: by the path rules each harness below is handed and, sealed in a
    // domain, by the guard hook.
    let config_files = loaded
        .files
        .iter()
        .filter(|file| file.as_str() != crate::domain::config::ENV_SOURCE)
        .map(PathBuf::from)
        .collect::<Vec<_>>();
    let isolation = crate::io::confidentiality::RunIsolation::plan(
        cfg,
        sealed.map(|sealed| sealed.domain.identity()),
        &config_files,
    )
    .map_err(|_| {
        OneharnessError::EnvConfigInvalid(
            "a declared domain's root, key and protect paths must be absolute".to_string(),
        )
    })?;
    // A granted run killed before it could remove its overlay (SIGKILL) left
    // the directory, and maybe its harness, behind with the owner lock
    // released. Every run that may spawn reclaims such orphans first; a live
    // run's overlay is locked and left alone. Only a Unix build ever makes one.
    #[cfg(unix)]
    if !args.print_command {
        run_overlay::reclaim_orphans();
    }

    // stdin can be consumed only once total, so `--prompt-file -` and
    // `--system-file -` cannot both read it (repeated `--prompt-file -` is caught
    // in resolve_prompts). Validated before any read so it never blocks on stdin.
    if args.system_file.as_deref() == Some("-") && args.prompt_file.iter().any(|p| p == "-") {
        return Err(OneharnessError::MultipleStdinConsumers { count: 2 });
    }

    let prompts = resolve_prompts(args)?;
    // A batch run is "one harness over N prompts that share a cacheable prefix"
    // (the same --system/model). It is signalled simply by more than one prompt;
    // a single prompt keeps the ordinary "one prompt across the selected
    // harnesses" behavior.
    let batch_run = prompts.len() > 1;
    let batch_strategy = args.batch_strategy.unwrap_or(BatchStrategy::Speed);
    // The model axis. An explicit list — repeated `--model` (CLI beats config)
    // or config `models` — turns the run into a **model fan-out**: the harness ×
    // model cross-product in parallel, or the (harness, model) priority chain in
    // fallback. Absent, each harness resolves its own single model (`model_for`),
    // exactly as before. A one-element list is not a fan-out (it behaves like the
    // historical single `--model`), so `multi_model` gates on more than one.
    let explicit_models: Option<Vec<String>> = if !args.model.is_empty() {
        Some(args.model.clone())
    } else {
        cfg.models.clone()
    };
    let multi_model = explicit_models.as_ref().is_some_and(|m| m.len() > 1);
    // Structured output: an optional compiled schema and the per-harness retry
    // budget. Compiling here (once) turns an invalid schema into a loud usage
    // error before any harness is spawned.
    let schema = load_schema(args, cfg, &project_start)?;
    let max_retries = args
        .schema_max_retries
        .or(cfg.schema_max_retries)
        .unwrap_or(2);
    let server_overloaded_max_retries = args
        .server_overloaded_max_retries
        .or(cfg.server_overloaded_max_retries)
        .unwrap_or(crate::domain::config::SERVER_OVERLOADED_MAX_RETRIES_DEFAULT);
    // A CLI selection (--all / --harness) replaces the config selection
    // entirely; config `exclude` still applies unless --exclude is given.
    let (all, include) = if args.all || !args.harness.is_empty() {
        (args.all, args.harness.clone())
    } else {
        (
            cfg.all.unwrap_or(false),
            cfg.harnesses.clone().unwrap_or_default(),
        )
    };
    let exclude = if args.exclude.is_empty() {
        cfg.exclude.clone().unwrap_or_default()
    } else {
        args.exclude.clone()
    };
    for id in include.iter().chain(exclude.iter()) {
        if let Some((base, variant)) = id.split_once(':') {
            if !cfg.declares_variant(id) {
                return Err(OneharnessError::UnknownHarnessVariant {
                    id: id.clone(),
                    base: base.to_string(),
                    variant: variant.to_string(),
                });
            }
        }
    }
    let (all, include) = if sealed.is_some() {
        let mut selection = cfg.clone();
        selection.harnesses = Some(if all {
            harness::all()
                .iter()
                .map(|spec| spec.id.to_string())
                .collect()
        } else {
            include
        });
        crate::domain::config::resolve_domain(&mut selection)
            .map_err(OneharnessError::EnvConfigInvalid)?;
        (false, selection.harnesses.unwrap_or_default())
    } else {
        (all, include)
    };
    let specs = select_specs(all, &include, &exclude)?;
    let selected_ids: Vec<String> = if all {
        specs.iter().map(|spec| spec.id.to_string()).collect()
    } else {
        let mut seen = BTreeSet::new();
        include
            .iter()
            .filter(|id| seen.insert((*id).clone()))
            .cloned()
            .collect()
    };
    // `--run-mode` (CLI beats config; an unset mode is `RunMode::default()` —
    // the one source, which `config::explain` reports from too — on every
    // surface: a library caller, the CLI and the SDKs; `parallel` is the
    // opt-in). Fallback
    // runs the selected harnesses in priority order, stopping at the first that
    // runs and falling through only harnesses that cannot run at all. It is
    // single-outcome by nature, so it refuses the multi-prompt / continuation
    // shapes up front — but the *whole candidate set* still flows through every
    // capability validator below, so a flag unsupported by ANY listed harness
    // fails fast even though only one harness will run (the command must be
    // valid for the whole set).
    let run_mode = args.run_mode.or(cfg.run_mode).unwrap_or_default();
    let run_mode_origin = if args.run_mode.is_none() && cfg.run_mode.is_none() {
        RunModeOrigin::Default
    } else {
        RunModeOrigin::Selected
    };
    // A chain is a chain only with something to fall through to. The two
    // shapes a chain cannot carry — a batch, and a `--resume`/`--fork`
    // continuation — are refused over two or more candidates, and run on a
    // one-candidate chain as the single-harness run they are (`fallback` is
    // then `null` in the report, since no chain ran). Without that, an unset
    // mode would refuse every bare single-harness continuation and batch. So
    // what the rest of this function reads is the execution decision — whether
    // THIS invocation is driven as a chain — not the selected mode alone.
    let continuation = args.resume.is_some();
    let single_candidate_batch_or_continuation = specs.len() == 1 && (batch_run || continuation);
    let drive_fallback_chain =
        run_mode == RunMode::Fallback && !single_candidate_batch_or_continuation;
    // The driver is an implementation detail; the exit code is not. A chain of
    // one that carries a batch or continuation keeps fallback's outcome rule
    // (issue #1324): when its only candidate cannot run, nothing did the task,
    // and the process says so with exit 1 exactly as the plain-prompt chain
    // does — `skipped` stays the result's own status, never a successful
    // process outcome. Only `--run-mode parallel` keeps its documented
    // tolerance of a missing harness.
    let undriven_chain_of_one =
        run_mode == RunMode::Fallback && single_candidate_batch_or_continuation;
    // Streaming is a CLI flag with a config/env layer, resolved once here so every
    // validator, the format selection, and the driver choice read the same
    // effective value.
    let stream = resolve_stream(args, cfg);
    if run_mode == RunMode::Fallback && specs.len() > 1 {
        validate_fallback(batch_run, args, run_mode_origin)?;
    }
    // `--control` is validated before the session is resolved so its own
    // vocabulary wins the diagnostic: a supervisor who passed `--control` needs
    // to be told which control rule they broke, not a session rule that happens
    // to catch the same shape first.
    let explicit_format = args.output_format.or(cfg.output_format);
    let mode = resolve_mode(args, cfg);
    // A sealed turn runs inside its harness's sandbox, so nothing that
    // escapes it is accepted: neither the `bypass` mode nor a role argument
    // that turns the sandbox or its approvals off.
    if let Some(sealed) = sealed {
        // Claude Code's sandbox binds a unix socket under the area's `tmp`;
        // past the address budget no sandboxed command could run, so the run
        // is refused before anything spawns, saying why.
        if selected_ids
            .iter()
            .any(|id| id.split(':').next() == Some("claude-code"))
        {
            if let Some(why) = sealed.live.claude_socket_refusal() {
                return Err(sealed_refusal(&why));
            }
        }
        if let Some(skill) = crate::io::billing::first_unreadable_skill(&sealed.domain) {
            return Err(sealed_refusal(&format!(
                "the domain's skill `{}` is not a directory this run can read",
                skill.display()
            )));
        }
        if mode == PermissionMode::Bypass {
            return Err(sealed_refusal(
                "the `bypass` mode escapes the harness sandbox a sealed turn runs in",
            ));
        }
        for id in &selected_ids {
            let mut role_args = cfg.args_for(id).to_vec();
            role_args.extend(args.passthrough.iter().cloned());
            if let Some(escape) = crate::domain::sandbox::escape(&role_args) {
                return Err(sealed_refusal(&format!(
                    "`{id}` carries `{escape}`, which escapes the harness sandbox a sealed turn runs in"
                )));
            }
        }
    }
    // Whether the run asks to replace, decided from the request's shape before
    // its system text is read (a `--system-file -` read waits for stdin): the
    // text is present exactly when one of its three sources is.
    let replace_requested =
        (args.system.is_some() || args.system_file.is_some() || cfg.system.is_some())
            && args.replace_system.or(cfg.replace_system).unwrap_or(false);
    let control_shape = validate_control(
        args,
        &specs,
        explicit_format,
        schema.is_some(),
        batch_run,
        multi_model,
        run_mode,
        stream,
        mode,
        replace_requested,
    )?;
    // A model fan-out multiplies the run into several (harness, model) units, so —
    // like a batch — it refuses every single-unit shape up front (loud usage
    // errors). It is *compatible* with fallback: the model list is exactly the
    // fallback chain there.
    if multi_model {
        validate_multi_model(batch_run, drive_fallback_chain, stream, args)?;
    }
    // Selection already preserves explicit caller/config order (and uses registry
    // order for `--all`). Fallback treats that sequence as its priority chain;
    // parallel schedules it concurrently while retaining the same report order.
    // A batch (multi-prompt) run is single-harness by nature — a provider cache
    // prefix is per harness/model/tools — and is a fresh fan-out, not a session
    // continuation. Refuse both before anything spawns (loud usage errors).
    if batch_run {
        validate_batch(&specs, args.resume.is_some())?;
    }
    let resume = args.resume.as_ref().map(|r| r.session.as_str());
    let fork = args.resume.as_ref().is_some_and(|r| r.fork);
    validate_resume(resume, &specs)?;
    // `--fork` (clap-guaranteed to imply `--resume`) branches a new session
    // instead of appending; refused before spawning for a harness that can't fork.
    validate_fork(fork, &specs)?;
    // `--session <name>`: resolve the uniform handle to the harness's native
    // token (via the session store) before building argv. Validates capability +
    // no-batch loudly; in parallel it is single-harness, in fallback it binds to
    // the anchor (the identity the stored record belongs to when it is still a
    // candidate, else the first session-capable one). On a continue it
    // yields the token to resume with, reusing the harness's verified `--resume`
    // mapping. `None` when the flag was not passed.
    let session_wiring = setup_session(
        args,
        &selected_ids,
        batch_run,
        drive_fallback_chain,
        &project_start,
        control_shape.is_some(),
    )?;
    let session_resume: Option<String> = session_wiring
        .as_ref()
        .and_then(|w| w.plan.resume_token.clone());
    // The variant-qualified id the session is bound to (the anchor in fallback,
    // the single harness in parallel). The resume token is applied ONLY to this
    // unit's argv below, never to a different fallback candidate that happens to
    // win — and never to a *sibling variant*, whose identity cannot resolve it.
    let session_anchor: Option<HarnessIdentity> =
        session_wiring.as_ref().map(|w| w.harness.clone());
    // An explicitly selected format keeps its authority, but a named session can
    // use it only when that harness actually emits an id in the format. Refuse a
    // lossy pin before spawning instead of accepting `--session` and silently
    // leaving the store empty. With no explicit format, the plan loop below
    // selects the anchor harness's preferred session-bearing format.
    // A mechanism that drives the turn over its own protocol captures the
    // session id on the wire, so the harness's stdout format has no bearing on
    // it — checking one here would refuse a perfectly good pairing. Read off the
    // ANCHOR's own mechanism rather than the chain's first: this is a question
    // about the identity the session is bound to, and in a chain whose
    // candidates control differently those are not the same harness.
    let anchor_control = control_shape.and_then(|_| {
        let anchor = session_anchor.as_ref()?;
        let index = selected_ids.iter().position(|id| id == anchor.as_str())?;
        specs[index].control
    });
    if !anchor_control.is_some_and(ControlShape::drives_turn) {
        validate_session_output_format(session_wiring.as_ref(), explicit_format)?;
    }
    validate_stream(
        stream,
        &specs,
        batch_run,
        schema.is_some(),
        drive_fallback_chain,
    )?;
    // Resolve the approval mode (CLI --mode > --bypass/--no-bypass > config
    // `mode` > config `bypass` > the built-in default, which is `default`). A
    // A mode a selected harness cannot express is refused here. A prompt-capable
    // mode still runs, with a safety deadline unless the caller selected zero.
    validate_modes(mode, &specs)?;
    let requested_timeout = args.timeout.or(cfg.timeout);
    let hang_prone_ids = hang_prone(mode, &specs);
    // Ordinary turns follow the caller's lifecycle when no deadline is asked
    // for. Prompt-capable headless modes are the exception: omission must not
    // turn an unattended approval prompt into a silent infinite stall. An
    // explicit zero remains the deliberate opt-out introduced in 0.6.16.
    // Validate an explicit invocation-wide timeout once. When it is omitted,
    // each job resolves its own safety deadline from its harness's mode below.
    effective_timeout(requested_timeout, TimeoutPolicy::Ordinary)?;
    // A reasoning/effort setting for a harness that has no headless argv surface
    // for it is refused here (no way to deliver it) — a loud usage error rather
    // than a silent drop, mirroring an unsupported mode.
    validate_reasoning(args, cfg, &specs)?;
    let lean_settings = lean::LeanSettings {
        auto_compact_tokens: args.auto_compact_tokens.or(cfg.auto_compact_tokens),
        tool_set: args.tool_set.clone().or_else(|| cfg.tool_set.clone()),
        load_skills: args.load_skills.or(cfg.load_skills),
        load_mcp: args.load_mcp.or(cfg.load_mcp),
    };
    let images = lean_io::read_images(&args.images)?;
    validate_images(&images, &specs, explicit_format)?;
    refuse_uncarried_image_count(&images, &specs)?;
    let required_skills = load_required_skills(&args.required_skills, &project_start)?;
    // A run naming no skills must leave the session store exactly as before,
    // so it never touches the ledger.
    let skill_ledger = (!required_skills.is_empty()).then(|| {
        SkillLedger::at(session_io::resolve_dir(
            args.session_dir
                .as_deref()
                .and_then(std::path::Path::to_str),
        ))
    });
    if !args.permit_prompts {
        for id in hang_prone_ids {
            let protection = if requested_timeout == Some(0) {
                "--timeout 0 disables the deadline, so this approval wait is unbounded"
            } else if requested_timeout.is_none() {
                "applying a 120s approval-wait safety deadline (pass --timeout 0 to opt out)"
            } else {
                "relying on the requested --timeout as the deadline backstop"
            };
            eprintln!(
                "oneharness: warning: `--mode {}` may block on an interactive approval prompt for \
                 harness `{id}` headlessly; {protection}. Sync allow-rules (and pass \
                 --permit-prompts to silence this), or use --mode bypass / read-only.",
                mode.as_str()
            );
        }
    }
    let config_bins: std::collections::HashMap<String, String> = cfg
        .harness
        .iter()
        .filter_map(|(id, h)| h.bin.clone().map(|bin| (id.clone(), bin)))
        .collect();
    let mut config_bins = config_bins;
    for (base, harness) in &cfg.harness {
        for name in harness.variant.keys() {
            let id = format!("{base}:{name}");
            if let Some(bin) = cfg.bin_for(&id) {
                config_bins.insert(id, bin.to_string());
            }
        }
    }
    for id in &args.mock_harness {
        if !specs.iter().any(|spec| spec.id == id) {
            return Err(OneharnessError::MockHarnessNotSelected { id: id.clone() });
        }
    }
    let mut bin_args = args.bin.clone();
    let current_exe = std::env::current_exe().map_err(OneharnessError::MockHarnessExecutable)?;
    for id in &args.mock_harness {
        bin_args.push(format!("{id}={}", current_exe.display()));
    }
    let overrides = BinOverrides::parse(&bin_args)?.with_config_bins(config_bins);
    // One-shot mock/spy wiring (`--mock-rules` / `--spy-file`): validate the
    // ruleset and every selected harness's capability loudly, then deliver the
    // hook ephemerally — on the argv where the harness supports it, else via a
    // snapshotted project-scope install restored after the run.
    let mock_wiring = setup_mock(args, &specs, &project_start, &overrides)?;
    let mut env_args = args.env.clone();
    if !args.mock_harness.is_empty() {
        env_args.push(format!("{}=1", crate::domain::app_server::MOCK_HARNESS_VAR));
    }
    let cli_env = parse_env(&env_args)?;
    // The effective top-level model for the report/history: the first fan-out
    // model when a list was given, else the single configured/CLI model. Each
    // result's own `model` (set per unit below) is authoritative on a fan-out.
    let top_model: Option<String> = explicit_models
        .as_ref()
        .and_then(|l| l.first().cloned())
        .or_else(|| cfg.model.clone());
    let model = top_model.as_deref();
    // Present on the report only for a real fan-out (more than one model), the
    // signal a consumer keys on to read each result's own `model`.
    let report_models: Option<Vec<String>> = if multi_model {
        explicit_models.clone()
    } else {
        None
    };
    // The effective system prompt comes from `--system` xor `--system-file` (the
    // argv-limit escape hatch, mirroring `--prompt-file`), then config `system`.
    let system_text: Option<String> = resolve_system(args)?.or_else(|| cfg.system.clone());
    let system = system_text.as_deref();
    // Only the run's own system text replaces anything: a grant's statement
    // alone (added per unit below) never stands in for a harness's prompt.
    let replace_system =
        system.is_some() && args.replace_system.or(cfg.replace_system).unwrap_or(false);
    let require_available =
        args.require_available || cfg.require_available.unwrap_or(false) || undriven_chain_of_one;

    // History (opt-in): --history/--no-history beats config `history`; the
    // directory is --history-dir, else config `history_dir`, else the platform
    // default. Never recorded under --print-command (nothing runs). Best-effort —
    // a store that cannot be opened warns and disables history for the run, so a
    // history problem never takes the results down (see "never panic on a
    // harness's behavior"). The absolute path is echoed in the report as the
    // programmatic handle a consumer reads the session back with.
    let history_writer = open_history_writer(args, cfg, &project_start, &prompts, sealed)?;
    let change_watch = history_writer
        .as_ref()
        .filter(|_| cfg.history_file_changes.unwrap_or(true))
        .map(|writer| ChangeWatch::new(writer, sealed));
    let history_file = history_writer.as_ref().map(|w| {
        std::path::absolute(w.path())
            .unwrap_or_else(|_| w.path().to_path_buf())
            .display()
            .to_string()
    });

    // The (harness, model, prompt) units to run:
    //  - a **batch** run is the single selected harness against each prompt, one
    //    model (batch refuses a fan-out), so `results` is one entry per prompt;
    //  - a **model fan-out** is the harness × model cross-product (harness-major,
    //    model-minor), one prompt, so each harness repeats once per model;
    //  - an ordinary run is each selected harness against the one prompt, with its
    //    own resolved model (`model_for`) — the historical behavior.
    // In fallback mode `specs` is already in priority order, so this ordering is
    // the fallback chain.
    let units: Vec<(&'static HarnessSpec, String, Option<String>, &str)> = if batch_run {
        let m = explicit_models
            .as_ref()
            .and_then(|l| l.first().cloned())
            .or_else(|| cfg.model_for(specs[0].id).map(str::to_string));
        prompts
            .iter()
            .map(|p| (specs[0], selected_ids[0].clone(), m.clone(), p.as_str()))
            .collect()
    } else if let Some(list) = &explicit_models {
        let mut units = Vec::with_capacity(specs.len() * list.len());
        for (spec, selected_id) in specs.iter().zip(&selected_ids) {
            for m in list {
                units.push((
                    *spec,
                    selected_id.clone(),
                    Some(m.clone()),
                    prompts[0].as_str(),
                ));
            }
        }
        units
    } else {
        specs
            .iter()
            .zip(&selected_ids)
            .map(|(s, selected_id)| {
                (
                    *s,
                    selected_id.clone(),
                    cfg.model_for(selected_id).map(str::to_string),
                    prompts[0].as_str(),
                )
            })
            .collect()
    };
    // The same units as the typed identity a history record binds to and a
    // pointer line names. Selection already rejected an unknown harness or a
    // malformed variant, so every composed id here parses.
    let unit_identities: Vec<HarnessIdentity> = units
        .iter()
        .map(|(_, id, _, _)| {
            id.parse()
                .expect("harness selection validated every composed id")
        })
        .collect();

    // Own SIGINT/SIGTERM while materializing inputs and running children. A harness is its own
    // process-group leader, so a signal that killed oneharness outright would
    // leave the harness (and its descendants) running and billing; instead the
    // signal cancels the in-flight runs, which tears each tree down and still
    // emits the report — with the cut-short harnesses as `status: "cancelled"`.
    // A second signal exits immediately, so an operator is never trapped.
    //
    // Installed after prompt/system stdin reads, before any private file exists:
    // a handler over a restarted stdin read would swallow the interrupt, while
    // a default handler during file creation would bypass its cleanup guard. Skipped under `--print-command`, which
    // spawns nothing to cancel — and skipped entirely unless the caller asked for
    // it, since it takes over the host's signal disposition (an embedder cancels
    // its own `CancelToken` instead).
    if signal_cancel && !args.print_command {
        if let Err(err) = cancel::install_signal_cancel() {
            eprintln!(
                "oneharness: warning: could not install the cancellation signal handler ({err}); \
                 an interrupt will kill oneharness and may leave a harness running"
            );
        }
    }

    // Build a plan entry for every unit; queue jobs only for the ones that are
    // available and actually being executed. `job_plans` parallels `jobs` and
    // retains what the structured-output retry loop needs to rebuild a unit's
    // argv with a feedback prompt.
    let mut plan: Vec<Plan> = Vec::with_capacity(units.len());
    let mut jobs: Vec<Job> = Vec::new();
    let mut job_plans: Vec<HarnessPlan> = Vec::new();
    // The assembled prompt each control-enabled candidate delivers as its first
    // stdin frame (the adapter left the positional off), by plan-entry index.
    //
    // Per candidate rather than one for the run: a chain binds the mechanism of
    // whoever serves, and the prompt is that candidate's own — a mode's
    // `instruction` is prepended per harness, so two candidates can assemble
    // different text from the same `--prompt`. `None` for an entry that never
    // built one (a skipped candidate, or any entry at all when control is off).
    let mut control_prompts: Vec<Option<String>> = Vec::with_capacity(units.len());
    // Per plan entry beside it: `Some` for a codex candidate whose turn runs on
    // the shared app-server (`app_server = "shared"`, the default), so the
    // driver leases the pooled server instead of spawning its own.
    let mut control_app_servers: Vec<Option<SharedAppServer>> = Vec::with_capacity(units.len());
    let mut control_hook_trust: Vec<bool> = Vec::with_capacity(units.len());
    // Per plan entry beside it: the sealed sandbox a controlled Codex
    // candidate's turns run in, `None` for an unsealed one.
    let mut control_codex_sandbox: Vec<Option<crate::domain::sandbox::CodexSealedSandbox>> =
        Vec::with_capacity(units.len());
    // Temp files backing off-argv system prompts, cleaned up on drop (covers every
    // return path below). Never populated under --print-command (nothing spawns).
    let mut temp_files = TempPromptFiles(Vec::new(), sealed.map(|sealed| sealed.live.tmp()));
    // The open-network proxy every sealed Claude Code turn of an open domain
    // in this run is pointed at: started for the first such turn and stopped
    // when the run returns, as `temp_files` is removed.
    let mut open_proxy: Option<crate::io::proxy::OpenProxy> = None;
    let mut unit_calls: Vec<lean_io::CallsPlan> = Vec::with_capacity(units.len());
    // Per unit beside it: the store a plain `crush run` writes its turn to, read
    // back once the run ends in case crush's stdout cut the reply short.
    let mut unit_crush_stores: Vec<Option<crush_store_io::CrushStore>> =
        Vec::with_capacity(units.len());
    // Per unit beside it: the overlay a granted Codex unit runs through (with
    // what repairing the real home's thread index needs once the turn ends),
    // and the environment the overlay sets, which the result reports.
    #[cfg(unix)]
    let mut unit_overlays: Vec<Option<UnitOverlay>> = Vec::with_capacity(units.len());
    let mut unit_overlay_env: Vec<std::collections::BTreeMap<String, String>> =
        Vec::with_capacity(units.len());
    // Per unit beside it: why its Codex has no seeded thread index, kept only
    // for a unit whose Codex starts (`announce_reindex`).
    let mut unit_reindexes: Vec<Option<CodexReindex>> = Vec::with_capacity(units.len());
    // Per unit beside it: the skill records its result carries if it runs, and
    // what its resumed session held before, for the ledger written after.
    let mut unit_skills: Vec<UnitSkills> = Vec::with_capacity(units.len());

    for (spec, selected_id, unit_model, unit_prompt) in &units {
        let spec = *spec;
        let jobs_before = jobs.len();
        let resolved = detect::resolve_named(spec, selected_id, &overrides);
        let mut preflight = Vec::new();
        let identity = selected_id.parse::<HarnessIdentity>().ok();
        // A Claude Code release not known to hold the file tools to the live
        // area — too old, or naming no version — cannot run a sealed turn; it
        // ends `sandbox`, unspawned.
        let too_old = sealed.is_some()
            && spec.id == "claude-code"
            && !args.print_command
            && resolved.available
            && !detect::probe_version(&resolved.bin)
                .is_some_and(|version| crate::domain::sandbox::claude_version_supported(&version));
        // A sealed Codex turn on macOS whose Seatbelt sandbox cannot start in
        // this process ends `sandbox`, unspawned: Codex tells only the model
        // when its sandbox refused a command (`sandbox::SEATBELT_PROBE`).
        let seatbelt_refusal =
            (sealed.is_some() && spec.id == "codex" && !args.print_command && resolved.available)
                .then(seatbelt_refusal)
                .flatten();
        // A sealed Claude Code turn of an open domain reaches the network
        // through the run's open-network proxy; one that cannot start ends
        // the turn `sandbox`, before any prompt leaves.
        let proxied = sealed.is_some_and(|sealed| {
            sealed.domain.declaration().network_access()
                == crate::domain::config::DomainNetwork::Open
        }) && spec.id == "claude-code"
            && !args.print_command
            && resolved.available
            && !too_old;
        let proxy_refusal = if proxied && open_proxy.is_none() {
            match crate::io::proxy::OpenProxy::start() {
                Ok(proxy) => {
                    open_proxy = Some(proxy);
                    None
                }
                Err(error) => Some(format!(
                    "the open domain's network proxy cannot start: {error}"
                )),
            }
        } else {
            None
        };
        let sandbox_refusal = if too_old {
            Some(format!(
                "a sealed Claude Code turn needs release {}.{}.{} or later",
                crate::domain::sandbox::CLAUDE_MIN_VERSION.0,
                crate::domain::sandbox::CLAUDE_MIN_VERSION.1,
                crate::domain::sandbox::CLAUDE_MIN_VERSION.2
            ))
        } else {
            proxy_refusal.or_else(|| {
                seatbelt_refusal.map(|line| format!("the Seatbelt sandbox cannot start: {line}"))
            })
        };
        let sandbox_refused = sandbox_refusal.is_some();
        let cursor_seal = sealed.filter(|_| spec.id == "cursor").map(cursor_seal);
        let billing_env = sealed
            .filter(|_| !sandbox_refused && cursor_seal.is_none())
            .map(|sealed| {
                let identity = identity
                    .as_ref()
                    .ok_or(crate::domain::billing::BillingFailure)?;
                crate::io::billing::prepare_in(
                    &sealed.domain,
                    identity,
                    &sealed.live,
                    if args.print_command {
                        crate::io::billing::CredentialCheck::Planned
                    } else {
                        crate::io::billing::CredentialCheck::Handshake
                    },
                    &project_start,
                    &cli_env,
                    Some(&resolved.bin),
                    &mut preflight,
                )
            });
        if let (Some(writer), Some(identity), false) =
            (&history_writer, &identity, preflight.is_empty())
        {
            writer.queue_preflight(identity, preflight);
        }
        // A sealed Codex home is the only home its turn may read a login from:
        // an overlay links it, never the user's own.
        let sealed_codex_home = billing_env
            .as_ref()
            .and_then(|env| env.as_ref().ok())
            .and_then(|env| env.iter().find(|(name, _)| name == "CODEX_HOME"))
            .map(|(_, home)| PathBuf::from(home));
        // THIS candidate's control mechanism, not the run's: every one of them
        // can serve the turn, so each is planned for the delivery and output
        // format its own mechanism needs. `validate_control` already refused a
        // controlled selection holding a candidate that declares none.
        let unit_control = control_shape.and(spec.control);
        // The prompt this candidate would open its turn with, kept only when it
        // is planned for the control delivery (so it never appears on the argv).
        let mut unit_control_prompt: Option<String> = None;
        // A pooled app-server runs on the user's own home, outside the domain.
        let unit_app_server = (unit_control == Some(control::ControlShape::CodexAppServer)
            && cfg.app_server_for(selected_id) == crate::domain::config::AppServerMode::Shared
            && sealed.is_none())
        .then(|| SharedAppServer {
            plugins: cfg.plugins_for(selected_id),
        });
        // On a batch run each result records the prompt it ran (they differ);
        // on an ordinary run the single top-level `prompt` covers them all.
        let result_prompt = batch_run.then(|| unit_prompt.to_string());
        // Explicit format (CLI or config) always wins (and was validated above
        // when a named session is in play). Otherwise events/streaming selects the
        // harness's transcript-bearing format; absent that, the named-session
        // anchor selects its id-bearing format. Ordinary runs keep the default.
        let want_events = args.events || stream || history_writer.is_some();
        // Timing is a best-effort normalized signal, like usage. Harnesses that
        // expose a provider/tool boundary trace select its required format;
        // others still write history with the timing fields absent.
        let telemetry_spec = history_writer.is_some().then_some(spec.telemetry).flatten();
        let chosen_format = if sealed.is_some() && spec.id == "claude-code" {
            OutputFormat::StreamJson
        } else if sealed.is_some() && spec.id == crate::io::billing::CODEX_API_KEY_HARNESS {
            // The event stream is where a revoked key shows itself.
            unit_control
                .and_then(ControlShape::required_format)
                .unwrap_or(OutputFormat::Json)
        } else {
            unit_control
                .and_then(ControlShape::required_format)
                .unwrap_or_else(|| {
                    explicit_format.unwrap_or_else(|| {
                        if let Some(telemetry) = telemetry_spec {
                            telemetry.format
                        } else if want_events {
                            spec.events_format.unwrap_or(spec.output_format)
                        } else if session_anchor.as_ref().map(HarnessIdentity::as_str)
                            == Some(selected_id.as_str())
                        {
                            // A control run on a protocol-driven harness may have no
                            // session-bearing format at all: its id comes off the
                            // wire, not out of the harness's stdout document.
                            spec.session_format().unwrap_or(spec.output_format)
                        } else {
                            spec.output_format
                        }
                    })
                })
        };
        // A schema rides the harness's native knob when it has one that takes
        // this schema (codex's only a strict-mode one); otherwise the prompt.
        let native_schema = spec
            .native_schema
            .filter(|n| schema.as_ref().is_some_and(|sch| n.accepts(sch)));
        let image_frame = !images.is_empty() && lean::images_ride_stdin_frame(spec.id);
        // The images as this harness receives them: each labelled, and cut into
        // parts within its measured limits. None for a harness that takes no
        // images or cannot carry this many, which is refused below instead.
        let image_count_refusal = lean::image_count_refusal(spec.id, &images);
        let unit_parts =
            if image_count_refusal.is_some() || !lean::supports(spec.id, lean::Setting::Images) {
                Vec::new()
            } else {
                cut_images(&images, lean::image_capacity(spec.id).as_ref())?
            };
        let output_format = if image_frame {
            // A stream-json input frame is read only beside stream-json output,
            // where Claude Code's `structured_output` rides the `result` event.
            OutputFormat::StreamJson
        } else if native_schema == Some(NativeSchema::ClaudeJsonSchema) {
            // Claude Code's `structured_output` rides the stream-json `result`
            // event, beside the per-call usage only stream-json reports, so a
            // schema run stays on stream-json unless the caller explicitly
            // asked for another format; that one reads the single `json`
            // result document instead, and lists no `calls`.
            if explicit_format.is_some_and(|f| f != OutputFormat::StreamJson) {
                OutputFormat::Json
            } else {
                OutputFormat::StreamJson
            }
        } else {
            chosen_format
        };
        let unit_replace_system =
            replace_system && lean::supports(spec.id, lean::Setting::ReplaceSystem);
        if let Some(telemetry) = telemetry_spec {
            if output_format != telemetry.format {
                return Err(OneharnessError::HistoryTelemetryFormat {
                    id: spec.id.to_string(),
                    required: telemetry.format.as_str().to_string(),
                    selected: output_format.as_str().to_string(),
                });
            }
        }
        // Reasoning / thinking effort is delivered in the harness's native shape,
        // resolved per harness so effort can sit next to each harness's own model
        // (CLI `--reasoning` beats config). Append-style deliveries (Claude's
        // `--effort`, Codex's `-c model_reasoning_effort=`, Copilot's
        // `--reasoning-effort`) lead `extra` so a raw `--` passthrough can still
        // override them; a model-suffix delivery (Cursor's `model[effort=…]`)
        // instead decorates the resolved model, so it needs one. A harness with no
        // reasoning surface was already refused by `validate_reasoning`, so
        // `spec.reasoning` is `Some` whenever a value is.
        // A sealed Codex turn starts no MCP server, its project's included:
        // the lean mechanism disables each one its home and project declare.
        let unit_lean = if sealed.is_some() && spec.id == "codex" {
            lean::LeanSettings {
                load_mcp: Some(false),
                ..lean_settings.clone()
            }
        } else {
            lean_settings.clone()
        };
        let lean_settings = &unit_lean;
        let codex_mcp = if spec.id == "codex" && lean_settings.load_mcp == Some(false) {
            let mut env = variant_environment(cfg, selected_id, &project_start).unwrap_or_default();
            env.extend(cli_env.iter().cloned());
            let env_remove = cfg
                .variant_for(selected_id)
                .map_or_else(Vec::new, |variant| variant.unset_env.clone());
            let cwd = args.cwd.clone().unwrap_or_else(|| project_start.clone());
            let home = lean_io::codex_home(&env, &env_remove, Some(&cwd));
            lean_io::codex_mcp_servers(home.as_deref(), &cwd)
        } else {
            Vec::new()
        };
        let lean_delivery = lean::deliver(spec.id, lean_settings, &codex_mcp, mode);
        // The run-level allowlist, resolved against the environment this unit
        // would spawn with and planned for its harness. Empty — every run whose
        // config sets none — it changes nothing below.
        let unit_grant = plan_unit_grant(
            if sealed.is_some() {
                GrantPolicy::Sealed
            } else {
                GrantPolicy::Ordinary
            },
            cfg,
            spec,
            selected_id,
            mode,
            &project_start,
            args.cwd.as_deref(),
            &lean_delivery.env,
            &cli_env,
            &args.passthrough,
        )?;
        // Ahead of every caller-supplied arg, so a caller's own later override
        // of the same key still wins.
        let mut extra: Vec<String> = lean_delivery.args.clone();
        // The image args follow the lean args, built with the files they name.
        let image_args_at = extra.len();
        let image_delivery = if image_frame {
            ImageDelivery::Frame
        } else {
            // A cut part rides a file written only once its unit is runnable.
            ImageDelivery::Files(
                unit_parts
                    .iter()
                    .map(|part| match part.origin() {
                        lean::PartOrigin::File(path) => ImageFile::Original(path.clone()),
                        lean::PartOrigin::Cut => ImageFile::Unwritten,
                    })
                    .collect(),
            )
        };
        let mut plan_model = unit_model.clone();
        if let Some(value) = args
            .reasoning
            .as_deref()
            .or_else(|| cfg.reasoning_for(selected_id))
        {
            let delivery = spec.reasoning.expect(
                "validate_reasoning refused a reasoning value for a harness without delivery",
            );
            if let Some(suffix) = delivery.model_suffix(value) {
                match plan_model.as_mut() {
                    Some(m) => m.push_str(&suffix),
                    None => {
                        return Err(OneharnessError::ReasoningNeedsModel {
                            id: spec.id.to_string(),
                        });
                    }
                }
            } else {
                extra.extend(delivery.args(value));
            }
        }
        extra.extend(cfg.args_for(selected_id).iter().cloned());
        extra.extend(args.passthrough.iter().cloned());
        let mut mock_args = mock_wiring
            .as_ref()
            .map_or_else(Vec::new, |wiring| wiring.extra_args_for(spec.id));
        // `codex app-server` refuses the hook-trust flag `codex exec` takes
        // (codex-cli 0.159.2 exits 2 on it), so a turn driven over it is given
        // the same trust on its thread instead (`Dialogue::trusting_hooks`).
        let app_server_turn = unit_control == Some(control::ControlShape::CodexAppServer);
        let mut unit_hook_trust = false;
        let mut unit_codex_sandbox = None;
        if app_server_turn {
            let before = mock_args.len();
            mock_args.retain(|arg| arg != HOOK_TRUST_FLAG);
            unit_hook_trust = mock_args.len() != before;
        }
        // Claude Code reads one `--settings` document, so a mocked run's hook
        // settings join the isolation's instead of riding a flag of their own.
        let claude_isolation = isolation.as_ref().filter(|_| spec.id == "claude-code");
        let mut isolation_settings = claude_isolation.map(|isolation| isolation.claude_settings());
        // A sealed Claude Code turn runs in its OS sandbox, writable only in
        // its live area, through the same one per-run settings document.
        if let Some(sealed) = sealed.filter(|_| spec.id == "claude-code") {
            let sandbox = crate::domain::sandbox::claude_settings_for(
                &sealed.live.path().to_string_lossy(),
                open_proxy
                    .as_ref()
                    .filter(|_| proxied)
                    .map(crate::io::proxy::OpenProxy::port),
            );
            isolation_settings = Some(match isolation_settings {
                Some(isolation) => crate::domain::sync::deep_merge(&isolation, &sandbox),
                None => sandbox,
            });
            extra.extend(crate::domain::sandbox::claude_args());
        }
        if let (Some(settings), Some(mocked)) = (
            isolation_settings.as_mut(),
            mock_wiring
                .as_ref()
                .and_then(|wiring| wiring.settings.get(spec.id)),
        ) {
            *settings = crate::domain::sync::deep_merge(mocked, settings);
            mock_args.clear();
        }
        extra.extend(mock_args);
        if isolation_settings.is_some() {
            extra.extend(["--settings".to_string(), PLANNED_ISOLATION.to_string()]);
        }
        // A sealed Codex home carries the guard hook, so its turn loads hooks. A
        // turn outside every domain has none, and loads its own home's hooks
        // exactly as it would with no domain declared.
        if sealed_codex_home.is_some() {
            // Codex loads a hooks file nobody has reviewed only when told to
            // (a mocked run's hook delivery asks for the same).
            for flag in hook_flags(spec) {
                if app_server_turn && flag == [HOOK_TRUST_FLAG] {
                    unit_hook_trust = true;
                    continue;
                }
                if !extra
                    .iter()
                    .any(|given| flag.last() == Some(&given.as_str()))
                {
                    extra.extend(flag.iter().map(|arg| arg.to_string()));
                }
            }
        }
        let mut harness_plan = HarnessPlan {
            spec,
            bin: resolved.bin.clone(),
            // The model the argv carries: the unit's resolved model (a fan-out
            // model, the batch's single model, or the harness's own `model_for`
            // — per-harness `[harness.<id>]` beating the top-level), decorated
            // with a reasoning suffix above for a model-suffix harness (cursor).
            // The *recorded* model (in the result) stays the plain `unit_model`.
            model: plan_model,
            // The turn's system instructions gain the grant's statement — each
            // granted executable by its absolute path — through the harness's
            // own system mapping, only where a rule is actually applied.
            system: grant::with_statement(system, unit_grant.statement()),
            // A `--session` continue supplies the native token to resume with,
            // reusing the harness's verified `--resume` mapping; a create (or no
            // session) leaves it to the explicit `--resume` value (they are
            // mutually exclusive, so at most one is `Some`). The session token is
            // scoped to the anchor *identity*: in fallback the chain holds several
            // candidates, but a native token belongs to exactly one of them, so a
            // *different* candidate that ends up winning must never be handed it
            // (it would resume the wrong harness — or the same harness under a
            // different home directory — with a foreign id). In parallel the
            // anchor is the only unit, so this filter is a no-op there.
            resume: session_resume
                .clone()
                .filter(|_| {
                    session_anchor.as_ref().map(HarnessIdentity::as_str)
                        == Some(selected_id.as_str())
                })
                .or_else(|| resume.map(str::to_string)),
            fork,
            mode,
            output_format,
            // Both routes are set by `plan_input`, with the payload each reads.
            schema_route: SchemaRoute::Prompt,
            base_prompt: unit_prompt.to_string(),
            extra,
            system_file: None,
            // Every candidate of a controlled run, not just the session anchor:
            // the one that ends up serving opens its turn over the control
            // channel, and which one that is, is decided while the chain runs.
            // A candidate planned for the argv delivery it would get without
            // `--control` could not be interrupted at all if it served.
            delivery: if unit_control.is_some() {
                PromptDelivery::ControlStream
            } else if image_frame {
                PromptDelivery::MessageFrame
            } else {
                PromptDelivery::Argv
            },
            tools: lean_settings.tool_set.clone(),
            allowed_tools: unit_grant.claude().cloned(),
            images: unit_parts.clone(),
            image_delivery,
            image_args_at,
            plugins: cfg.plugins_for(selected_id),
            apps: cfg.apps_for(selected_id),
            skip_git_repo_check: cfg.skip_git_repo_check_for(selected_id),
            analytics: cfg.analytics_for(selected_id),
            model_catalog: None,
        };
        // A sealed Codex turn's sandbox is `workspace-write` with the live
        // area its one writable root, and its guard holds every shell command
        // to the executables the run grants; both live in its own home.
        if let (Some(sealed), Some(home)) = (sealed, &sealed_codex_home) {
            let sandbox = crate::domain::sandbox::CodexSealedSandbox::new(
                control::AbsolutePath::new(sealed.live.path()).map_err(|_| sealed_error())?,
                sealed.domain.declaration().network_access(),
            );
            if harness_plan.delivery.is_control_stream() {
                unit_codex_sandbox = Some(sandbox);
            } else {
                harness_plan.extra.extend(sandbox.exec_args(
                    mode,
                    if harness_plan.resume.is_some() {
                        crate::domain::sandbox::CodexTurn::Resumed
                    } else {
                        crate::domain::sandbox::CodexTurn::Fresh
                    },
                ));
            }
            if !args.print_command && billing_env.as_ref().is_some_and(Result::is_ok) {
                let rules = unit_grant.sealed_rules();
                crate::io::billing::seal_codex_home(
                    home,
                    sealed.live.path(),
                    sealed.domain.declaration().network_access(),
                    &crate::io::confidentiality::sealed_codex_guard(&config_files, rules),
                    &[],
                    cfg.plugins_for(selected_id),
                )
                .map_err(|_| sealed_error())?;
            }
        }
        let shared_model_catalog =
            harness::has_plugins_toggle(spec.id) && cfg.shared_model_catalog_for(selected_id);
        // A granted Codex turn runs on a home of its own, so a controlled one
        // starts its own app-server there: a pooled server's rules are its
        // home's, which would grant every lease or none.
        #[cfg(unix)]
        let mut codex_overlay =
            CodexOverlayPlan::of(&unit_grant, isolation.as_ref(), sealed_codex_home.as_ref());
        #[cfg(unix)]
        let unit_app_server = if codex_overlay.is_some() {
            None
        } else {
            unit_app_server
        };
        // Only a Unix build opens an overlay, the one thing that sets this; elsewhere
        // every result reports the empty environment.
        #[cfg(unix)]
        let mut overlay_env = std::collections::BTreeMap::new();
        #[cfg(not(unix))]
        let overlay_env = std::collections::BTreeMap::new();
        #[cfg(unix)]
        if codex_overlay.is_some() && args.print_command {
            overlay_env.insert(
                "CODEX_HOME".to_string(),
                format!("{}/codex-home", run_overlay::PLANNED_OVERLAY),
            );
            overlay_env.insert(
                run_overlay::MARKER_ENV.to_string(),
                run_overlay::PLANNED_OVERLAY.to_string(),
            );
        }
        #[cfg(unix)]
        let mut unit_overlay: Option<UnitOverlay> = None;
        #[cfg(unix)]
        let mut unit_reindex: Option<CodexReindex> = None;
        #[cfg(not(unix))]
        let unit_reindex: Option<CodexReindex> = None;

        // Required skills join the unit's system text, so they ride the
        // harness's own system mapping: its system file where it has one (or
        // the replacing file), else folded into the user turn.
        let mut skill_plan = UnitSkills::default();
        if let Some(ledger) = &skill_ledger {
            let channel = if spec.large_input.system_file_flag.is_some() || unit_replace_system {
                skills::TurnChannel::System
            } else {
                skills::TurnChannel::Prompt
            };
            skill_plan.held_before = harness_plan
                .resume
                .as_deref()
                .map(|session| ledger.held(selected_id, session))
                .unwrap_or_default();
            let (text, records) =
                skills::plan_delivery(&required_skills, channel, &skill_plan.held_before);
            skill_plan.records = records;
            harness_plan.system = join_system(harness_plan.system.take(), text);
        }
        // The unit's own system text: the run's, plus the grant's statement
        // where a rule is applied, so a materialized system file carries both.
        let unit_system = harness_plan.system.clone();
        let unit_input = UnitInput {
            system: unit_system.as_deref(),
            replace_system: unit_replace_system,
            schema: schema.as_ref(),
            native_schema,
        };
        plan_input(
            &mut harness_plan,
            spec,
            &unit_input,
            jobs.len(),
            &mut temp_files,
            true,
        )?;
        if sealed.is_some() && spec.id == "claude-code" {
            harness_plan.delivery = PromptDelivery::MessageFrame;
        }
        if args.print_command {
            // A dry run cannot ask the executable for the version the catalog
            // path is keyed by, so it names the flag with a placeholder.
            if shared_model_catalog {
                harness_plan.model_catalog =
                    Some(PathBuf::from(model_catalog::PLANNED_MODEL_CATALOG));
            }
            // A server-submitted control run would launch the harness's SERVER,
            // never its CLI, so that is the command a dry run must show — with
            // the address left as its placeholder, because the pool picks one
            // only when it actually starts a server.
            let planned_command = unit_control
                .and_then(HttpShape::of)
                .and(spec.server)
                .map(|server| {
                    std::iter::once(resolved.bin.clone())
                        .chain(server.launch.iter().map(|arg| (*arg).to_string()))
                        .chain(server.address_args.iter().map(|arg| (*arg).to_string()))
                        .collect()
                })
                .unwrap_or_else(|| harness_plan.build(schema.as_ref(), None).argv);
            plan.push(Plan::Ready(Box::new(planned_result(
                spec,
                &resolved.bin,
                resolved.available,
                planned_command,
                output_format,
                result_prompt,
                unit_model.clone(),
            ))));
        } else if cursor_seal == Some(CursorSeal::NotSwitchedOn) {
            plan.push(Plan::Ready(Box::new(cursor_passed_over(
                spec,
                &resolved.bin,
                output_format,
                result_prompt,
                unit_model.clone(),
                None,
            ))));
        } else if !resolved.available {
            plan.push(Plan::Ready(Box::new(skipped_result(
                spec,
                &resolved.bin,
                harness_plan.build(schema.as_ref(), None).argv,
                output_format,
                result_prompt,
                unit_model.clone(),
            ))));
        } else if let (Some(sealed), Some(CursorSeal::SwitchedOn), Some(identity)) =
            (sealed, cursor_seal, identity.as_ref())
        {
            let login = crate::io::billing::cursor_login(
                &sealed.domain,
                identity,
                &sealed.live,
                &project_start,
                &cli_env,
            );
            plan.push(Plan::Ready(Box::new(match login {
                Ok(crate::domain::billing::CursorLogin::Declared) => cursor_passed_over(
                    spec,
                    &resolved.bin,
                    output_format,
                    result_prompt,
                    unit_model.clone(),
                    Some(crate::domain::sandbox::CURSOR_UNMET_GUARANTEE),
                ),
                Ok(crate::domain::billing::CursorLogin::Absent) => {
                    let mut result = skipped_result(
                        spec,
                        &resolved.bin,
                        Vec::new(),
                        output_format,
                        result_prompt,
                        unit_model.clone(),
                    );
                    result.available = true;
                    result.failure_kind = Some(signals::FailureKind::Auth);
                    // llmlint: ignore[invalid_states_unrepresentable] `failure_kind_source` is an open serialized string by contract (see its field doc); this is the sealed Cursor login check's one producer, pinned by the journey that reads it.
                    result.failure_kind_source = Some("domain:cursor-login".to_string());
                    result.error = Some(
                        "this sealed Cursor variant holds no login in its live area; harness not run"
                            .to_string(),
                    );
                    result
                }
                Ok(crate::domain::billing::CursorLogin::Other) => not_started_result(
                    spec,
                    &resolved.bin,
                    output_format,
                    result_prompt,
                    unit_model.clone(),
                    crate::io::billing::CheckFailure::Refused,
                ),
                Err(failure) => not_started_result(
                    spec,
                    &resolved.bin,
                    output_format,
                    result_prompt,
                    unit_model.clone(),
                    failure,
                ),
            })));
        } else if let Some(refusal) = image_count_refusal {
            plan.push(Plan::Ready(Box::new(image_count_result(
                spec,
                &refusal,
                &resolved.bin,
                output_format,
                result_prompt,
                unit_model.clone(),
            ))));
        } else if let Some(setting) = unsupported_input(
            &images,
            replace_system,
            !required_skills.is_empty(),
            spec.id,
        ) {
            plan.push(Plan::Ready(Box::new(unsupported_input_result(
                spec,
                setting,
                &resolved.bin,
                harness_plan.build(schema.as_ref(), None).argv,
                output_format,
                result_prompt,
                unit_model.clone(),
            ))));
        } else if let Some(refusal) = sandbox_refusal {
            let mut result = skipped_result(
                spec,
                &resolved.bin,
                Vec::new(),
                output_format,
                result_prompt,
                unit_model.clone(),
            );
            result.available = true;
            result.status = Status::Nonzero;
            result.exit_code = Some(1);
            result.failure_kind = Some(signals::FailureKind::Sandbox);
            result.failure_kind_source = Some("sandbox".to_string());
            result.error = Some(refusal);
            plan.push(Plan::Ready(Box::new(result)));
        } else if let Some(Err(failure)) = &billing_env {
            plan.push(Plan::Ready(Box::new(not_started_result(
                spec,
                &resolved.bin,
                output_format,
                result_prompt,
                unit_model.clone(),
                *failure,
            ))));
        } else if let Some(identity) = sealed
            .is_none()
            .then(|| variant_unprovisioned_identity(cfg, selected_id))
            .flatten()
        {
            // The identity this variant selects has no home directory on disk, so
            // it holds no credentials: an `auth` failure a chain falls through,
            // exactly like the empty-directory state the harness itself reports.
            // Not spawning is the point — the harness would either refuse
            // unreadably or create the directory for an account nobody has logged
            // into.
            plan.push(Plan::Ready(Box::new(unprovisioned_result(
                spec,
                &resolved.bin,
                harness_plan.build(schema.as_ref(), None).argv,
                output_format,
                result_prompt,
                unit_model.clone(),
                &identity,
            ))));
        } else {
            let job_index = jobs.len();
            // Only a runnable unit needs a real file. Skipped units and dry
            // runs retain the same route with its symbolic path.
            plan_input(
                &mut harness_plan,
                spec,
                &unit_input,
                job_index,
                &mut temp_files,
                false,
            )?;
            write_image_parts(&mut harness_plan, spec.id, &mut temp_files)?;
            if let Some(settings) = &isolation_settings {
                let path =
                    temp_files.write_as(spec.id, job_index, &settings.to_string(), "json")?;
                for arg in &mut harness_plan.extra {
                    if arg == PLANNED_ISOLATION {
                        *arg = path.display().to_string();
                    }
                }
            }
            let job_timeout = effective_timeout(requested_timeout, timeout_policy(spec, mode))?;
            // Env layers, applied in order (the runner is last-write-wins):
            // the harness's declared defaults, then any env that delivers the
            // approval mode (Goose's GOOSE_MODE), then config ([env], then
            // [harness.<id>.env]), then the explicit `--env`, which always wins.
            let mut job_env: Vec<(String, String)> = spec
                .default_env
                .iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect();
            if let Some(ms) = spec.mode(mode) {
                job_env.extend(ms.env.iter().map(|(k, v)| (k.to_string(), v.to_string())));
            }
            job_env.extend(lean_delivery.env.iter().cloned());
            if let Some(PlannedSystemFile::Replace(path)) = &harness_plan.system_file {
                job_env.extend(lean::replace_system_env(spec.id, path));
            }
            job_env.extend(variant_environment(cfg, selected_id, &project_start)?);
            job_env.extend(cli_env.iter().cloned());
            if let Some(Ok(env)) = &billing_env {
                job_env.extend(env.iter().cloned());
            }
            if let Some(billing) = sealed
                .filter(|_| spec.id == "claude-code")
                .and_then(|sealed| sealed.domain.declaration().billing_for("claude-code"))
            {
                job_env.push(runner::ClaudeBillingGate::from(billing).environment());
            }
            if sealed_codex_home.is_some() {
                job_env.push((runner::CODEX_BILLING_GATE.into(), "1".into()));
            }
            let mut env_remove = cfg
                .variant_for(selected_id)
                .map_or_else(Vec::new, |variant| variant.unset_env.clone());
            if sealed.is_some() {
                env_remove.extend(
                    crate::io::billing::SCRUBBED_ENV
                        .iter()
                        .chain(&crate::io::billing::UNSET_HOME_ENV)
                        .map(|key| key.to_string()),
                );
                job_env
                    .retain(|(key, _)| !crate::io::billing::SCRUBBED_ENV.contains(&key.as_str()));
                env_remove.extend(crate::io::billing::unset_git_identity(&job_env));
            }
            let mut codex_login_failure = None;
            if spec.id == "codex" && sealed.is_none() {
                let login = crate::io::billing::prepare_codex_api_key(
                    &resolved.bin,
                    cfg.declared_billing(selected_id),
                    &mut job_env,
                    &mut env_remove,
                )
                .map_err(|source| OneharnessError::HarnessConfigWrite {
                    path: "Codex API-key home".into(),
                    source,
                })?;
                if let Some(capture) = login {
                    #[cfg(unix)]
                    if let Some(overlay) = &mut codex_overlay {
                        overlay.real_home =
                            lean_io::codex_home(&job_env, &env_remove, args.cwd.as_deref())
                                .expect("API-key preparation set CODEX_HOME");
                    }
                    if capture.exit_code != Some(0) {
                        codex_login_failure = Some(capture);
                    }
                }
            }
            if shared_model_catalog && sealed.is_none() {
                let choice = model_catalog::resolve(&model_catalog::CatalogLaunch {
                    bin: &resolved.bin,
                    cwd: args.cwd.as_deref(),
                    env: &job_env,
                    env_remove: &env_remove,
                    refresh_seconds: cfg.model_catalog_refresh_seconds_for(selected_id),
                });
                if let Some(warning) = choice.warning {
                    eprintln!("oneharness: warning: {selected_id}: {warning}");
                }
                harness_plan.model_catalog = choice.catalog;
            }
            // After the catalog: it is the real home's, shared with every
            // ungranted launch, never the overlay's.
            #[cfg(unix)]
            if let Some(codex) = &codex_overlay {
                let mut overlaid = open_codex_overlay(
                    codex,
                    &resolved.bin,
                    &job_env,
                    &env_remove,
                    args.cwd.as_deref(),
                    sealed.map(|sealed| sealed.live.path()),
                    &cancel,
                )?;
                unit_reindex = overlaid.reindex.take();
                if let Some(reindex) = &unit_reindex {
                    // Conditional, since a chain may never reach this candidate.
                    // Flattened, since the detail holds the helper's own words.
                    eprintln!(
                        "oneharness: warning: could not build the run overlay's Codex thread \
                         index ({}); a Codex started for this run will index the real sessions \
                         itself (the real index is {} bytes)",
                        crate::domain::render::printable(
                            reindex.detail.as_deref().unwrap_or_default()
                        ),
                        reindex.real_index_bytes
                    );
                }
                overlaid.resumed = harness_plan.resume.clone();
                let (marker_name, marker_value) = overlaid.overlay.marker();
                job_env.push((
                    "CODEX_HOME".to_string(),
                    overlaid.home.display().to_string(),
                ));
                job_env.push((marker_name.clone(), marker_value.clone()));
                env_remove.retain(|name| name != "CODEX_HOME" && name != &marker_name);
                overlay_env.insert(
                    "CODEX_HOME".to_string(),
                    overlaid.home.display().to_string(),
                );
                overlay_env.insert(marker_name, marker_value);
                unit_overlay = Some(overlaid);
            }
            let built = harness_plan.build(schema.as_ref(), None);
            if unit_control.is_some() {
                unit_control_prompt = Some(built.prompt.clone());
            }
            if let Some(capture) = codex_login_failure {
                let result = executed_result(
                    spec,
                    resolved.bin.clone(),
                    crate::io::billing::codex_login_argv(&resolved.bin),
                    OutputFormat::Json,
                    &capture,
                    None,
                    1,
                    result_prompt,
                    unit_model.clone(),
                );
                plan.push(Plan::Ready(Box::new(result)));
            } else {
                let mut job = Job {
                    argv: built.argv,
                    cwd: args.cwd.clone(),
                    env: job_env,
                    env_remove,
                    timeout: job_timeout,
                    stdin: built.stdin,
                };
                attribute_job(&mut job, args.session.as_deref(), None);
                jobs.push(job);
                plan.push(Plan::Pending {
                    spec,
                    bin: resolved.bin,
                    output_format,
                    job_index,
                    prompt: result_prompt,
                    model: unit_model.clone(),
                });
                job_plans.push(harness_plan);
            }
        }
        let mut diagnostics = lean_delivery.diagnostics;
        diagnostics.extend(unit_grant.diagnostics());
        let mut calls_plan = lean_io::CallsPlan {
            diagnostics,
            codex_home: None,
            codex_resumed_from: None,
            earlier_attempts: Vec::new(),
        };
        if spec.id == "codex" && jobs.len() > jobs_before {
            // An overlaid run's rollout is in the real home its `sessions/`
            // links to, which outlives the overlay.
            #[cfg(unix)]
            let overlaid_home = unit_overlay
                .as_ref()
                .map(|overlaid| overlaid.real_home.clone());
            #[cfg(not(unix))]
            let overlaid_home: Option<PathBuf> = None;
            calls_plan.codex_home = overlaid_home.or_else(|| {
                jobs.last().and_then(|job| {
                    lean_io::codex_home(&job.env, &job.env_remove, job.cwd.as_deref())
                })
            });
            if let Some(thread) = job_plans.last().and_then(|plan| plan.resume.clone()) {
                calls_plan.note_codex_resume(&thread);
            }
        }
        unit_calls.push(calls_plan);
        unit_crush_stores.push(
            (spec.id == "crush" && unit_control.is_none() && jobs.len() > jobs_before)
                .then(|| jobs.last())
                .flatten()
                .and_then(|job| crush_store_io::CrushStore::for_job(job, runner::epoch_millis())),
        );
        control_prompts.push(unit_control_prompt);
        control_app_servers.push(unit_app_server);
        control_hook_trust.push(unit_hook_trust);
        control_codex_sandbox.push(unit_codex_sandbox);
        #[cfg(unix)]
        unit_overlays.push(unit_overlay);
        unit_overlay_env.push(overlay_env);
        unit_reindexes.push(unit_reindex);
        unit_skills.push(skill_plan);
    }
    debug_assert_eq!(control_prompts.len(), plan.len());

    // Schedule and run the jobs. `--print-command` never executes, so it always
    // takes the last branch, which emits the planned rows.
    let stream_run = stream && !args.print_command;
    // Keep candidate announcements in buffered mode, but publish action events
    // only when the caller requested streaming.
    let mut filtered_sink = event_sink.take().map(|sink| StreamFilteredSink {
        sink,
        stream: stream_run,
    });
    let mut event_sink = filtered_sink
        .as_mut()
        .map(|sink| sink as &mut dyn EventSink);
    let mut forked = false;
    // Open the control socket before anything spawns, so a supervisor that races
    // the dispatch finds an address rather than a gap. The ADDRESS is all that is
    // opened here: which mechanism sits behind it is the serving candidate's, and
    // a chain has not chosen one yet — so the socket is bound unbound, and an
    // interrupt racing the first spawn is an honest `no_active_turn`.
    // `--print-command` executes nothing, so it opens nothing.
    let mut control_listener = match control_shape.filter(|_| !args.print_command) {
        Some(starts_on) => {
            let wiring = session_wiring
                .as_ref()
                .expect("validate_control refuses --control without --session");
            // Before anything spawns, and loud: an address past this platform's
            // `sun_path` budget is a run whose control channel could never have
            // existed, and a supervisor told the lever is there must not find out
            // by interrupting into nothing.
            //
            // A sealed run's store is inside its domain's live area, as deep as
            // the domain's root is: its socket binds there whatever that costs.
            let (path, bound) = if sealed.is_some() {
                let path = control::sealed_socket_path(&wiring.dir, &wiring.name);
                let bound = control_io::bind_sealed(&path, starts_on);
                (path, bound)
            } else {
                let path = control::socket_path(&wiring.dir, &wiring.name)
                    .map_err(|source| OneharnessError::ControlSocketAddress { source })?;
                let bound = control_io::bind(&path, starts_on);
                (path, bound)
            };
            Some(bound.map_err(|source| OneharnessError::ControlSocket {
                path: path.display().to_string(),
                source,
            })?)
        }
        None => None,
    };
    if let (Some(listener), Some(sealed)) = (&control_listener, sealed) {
        listener.handle_ref().seal_with(
            sealed.domain.store().map_err(|_| sealed_error())?,
            sealed.history_ids.clone(),
        );
    }
    // Everything the sequential driver needs to bind a candidate's mechanism as
    // it takes the turn. The per-turn values (cwd, mode) are the run's; the
    // prompt, the model and the mechanism are the candidate's — the model
    // deliberately NOT the run-level `model` above, see `ControlledRun::bind`.
    let controlled = match control_listener.as_ref() {
        Some(listener) => Some(ControlledRun {
            handle: listener.handle_ref(),
            prompts: &control_prompts,
            app_servers: &control_app_servers,
            hook_trust: &control_hook_trust,
            codex_sandboxes: &control_codex_sandbox,
            cwd: control_cwd(args)?,
            mode,
            // The same token the argv path puts on the anchor's `--resume`, on
            // the one route a driven turn has for it. `setup_session` already
            // refused a continue whose mechanism cannot ask for one, so a
            // token here always has a protocol request waiting to carry it.
            resume: session_anchor
                .clone()
                .zip(session_resume.clone())
                .map(|(anchor, token)| ControlResume { anchor, token }),
            held_server: std::sync::Arc::default(),
        }),
        None => None,
    };
    // A server-submitted mechanism takes this driver too. It never spawns the
    // harness CLI, so the driver submits its turn to the pooled server instead of
    // running the job — which is what lets a chain hold both kinds. Outside a
    // chain the single-turn HTTP branch below is unchanged.
    let controlled_fallback = drive_fallback_chain && controlled.is_some() && !args.print_command;
    // The third element is one entry per result, minted BEFORE its harness
    // spawns so the pointer file (if any) names the run as it begins: the
    // sequential driver mints per candidate as the chain reaches it, and each
    // buffered branch mints per plan entry before its first spawn.
    // The stdout of every attempt a schema re-ask replaced, per result in
    // result order: their model calls are part of the result's `calls`.
    // Empty on the branches that never re-ask (streamed, controlled).
    let mut earlier_attempts: Vec<Vec<String>> = Vec::new();
    let (mut results, mut fallback_report, begun_history): (
        Vec<RunResult>,
        Option<FallbackReport>,
        Vec<BegunHistory>,
    ) = if stream_run || controlled_fallback {
        // One id per plan entry, not per selected harness: a model fan-out
        // repeats a harness once per model, so `selected_ids` is the wrong axis
        // to attribute a streamed event to.
        let streamed = drive_plan_sequentially(
            plan,
            &jobs,
            drive_fallback_chain,
            multi_model,
            history_writer.as_ref(),
            &unit_identities,
            &prompts[0],
            controlled.as_ref(),
            &mut unit_reindexes,
            &mut event_sink,
            spawn,
            server_overloaded_max_retries,
            sealed,
            args.session.as_deref(),
            change_watch.as_ref(),
            stream_run,
        );
        // A driven turn's signals are applied per candidate, inside the driver:
        // they come off that candidate's own protocol conversation, and the next
        // candidate's binding replaces it.
        (streamed.results, streamed.fallback, streamed.history)
    } else if let Some((shape, listener)) = control_shape
        .and_then(HttpShape::of)
        .filter(|_| !args.print_command)
        .zip(control_listener.as_ref())
    {
        // The third execution model: the harness CLI is never spawned at all.
        // Its interrupt only reaches a turn the SERVER is running (driving one
        // from the CLI was live-refuted for both harnesses), so oneharness
        // submits the turn over HTTP and the socket's interrupt is one more
        // request against that same session.
        //
        // Parallel selection is exactly one harness under `--control`, so this
        // is that one candidate's turn: `run_http_controlled` binds the channel
        // to its mechanism for the turn's lifetime, exactly as a chain does.
        //
        // The empty prompt is part of the pattern, not an `expect`: a harness
        // whose binary is missing never reaches the branch that assembles one,
        // and its plan holds a `skipped` row already. Falling through publishes
        // that row — an absent CLI is data in the report, never a panic.
        let begun = begin_each_plan_entry(
            history_writer.as_ref(),
            &plan,
            &unit_identities,
            &prompts[0],
            &mut unit_reindexes,
            &mut event_sink,
            &cancel,
        );
        let results = if cancel.is_cancelled() {
            unstarted_results(plan, &jobs, schema.as_ref())
        } else {
            run_http_controlled(
                shape,
                listener.handle_ref(),
                plan,
                &control_prompts
                    .first()
                    .cloned()
                    .flatten()
                    .unwrap_or_default(),
                &control_cwd(args)?,
                mode,
                effective_timeout(requested_timeout, timeout_policy(specs[0], mode))?,
                change_watch.as_ref(),
            )
        };
        (results, None, begun)
    } else if let Some(chain) = controlled.as_ref().filter(|_| !jobs.is_empty()) {
        // `--schema` is refused alongside `--control` up front. Parallel
        // selection is one harness under `--control`, so the single candidate
        // binds the channel once while any zero-work overload retries repeat
        // its turn — the same binding a chain does per candidate, on a chain
        // of one.
        let shape = specs[0]
            .control
            .expect("validate_control refuses a controlled harness with no mechanism");
        let prompt = chain.prompt(0);
        let candidate_model = match &plan[0] {
            Plan::Pending { model, .. } => model.clone(),
            Plan::Ready(_) => None,
        };
        let begun = begin_each_plan_entry(
            history_writer.as_ref(),
            &plan,
            &unit_identities,
            &prompts[0],
            &mut unit_reindexes,
            &mut event_sink,
            &cancel,
        );
        attribute_plan(&mut jobs, &plan, &begun, args.session.as_deref());
        let mut attempts = 0;
        // A sink that stopped at the announcement leaves nothing to bind or spawn.
        let results = if cancel.is_cancelled() {
            unstarted_results(plan, &jobs, schema.as_ref())
        } else {
            let watched = change_watch.as_ref().map(|watch| watch.start(&jobs[0]));
            let mut results = loop {
                attempts += 1;
                let pooled = chain.bind(
                    shape,
                    specs[0],
                    &selected_ids[0],
                    candidate_model.as_deref(),
                    &prompt,
                    0,
                    &jobs[0],
                );
                let input = runner::ControlledInput {
                    handle: chain.handle,
                    prompt: prompt.clone(),
                    app_server: pooled.as_ref(),
                };
                let capture =
                    runner::run_job_streaming_supervised(&jobs[0], Some(&input), spawn, |_| {
                        runner::StreamStep::Continue
                    });
                let results: Vec<_> = plan
                    .iter()
                    .map(|entry| match entry {
                        Plan::Ready(result) => (**result).clone(),
                        Plan::Pending {
                            spec,
                            bin,
                            output_format,
                            job_index,
                            prompt,
                            model,
                        } => {
                            let mut result = executed_result(
                                spec,
                                bin.clone(),
                                jobs[*job_index].argv.clone(),
                                *output_format,
                                &capture,
                                schema.as_ref(),
                                attempts,
                                prompt.clone(),
                                model.clone(),
                            );
                            // Read off the conversation before the mechanism is
                            // released: a driven turn's session id and answer are
                            // knowable only from its protocol frames.
                            apply_dialogue_signals(&mut result, chain.handle);
                            result
                        }
                    })
                    .collect();
                chain.handle.release();
                let retry = attempts <= server_overloaded_max_retries
                    && results.iter().any(|result| {
                        result.failure_kind == Some(signals::FailureKind::ServerOverloaded)
                            && fallback::RunWork::from_result(result) == fallback::RunWork::None
                    });
                if !retry {
                    chain.end_candidate();
                    break results;
                }
                server_overloaded_backoff(attempts);
            };
            if let (Some(watched), Some(result)) = (watched, results.first_mut()) {
                add_file_changes(result, watched.finish());
            }
            results
        };
        (results, None, begun)
    } else if drive_fallback_chain && !args.print_command {
        // Sequential fallback: run the priority chain until one harness runs.
        // The workspace-restoring mock finish happens below, after every spawn
        // this branch does is complete.
        let (results, fb, begun, earlier) = run_fallback(
            plan,
            &jobs,
            &job_plans,
            schema.as_ref(),
            RetryLimits {
                schema: max_retries,
                server_overloaded: server_overloaded_max_retries,
            },
            multi_model,
            history_writer.as_ref(),
            &unit_identities,
            &prompts[0],
            &mut unit_reindexes,
            &mut event_sink,
            spawn,
            sealed,
            args.session.as_deref(),
            change_watch.as_ref(),
        );
        earlier_attempts = earlier;
        (results, Some(fb), begun)
    } else {
        let max_parallel = args
            .max_parallel
            .or(cfg.max_parallel)
            .unwrap_or(jobs.len().max(1));
        // Fork-based `min-tokens`: when a batch's single harness can fork, the
        // warm-up (prompt[0]) establishes a session and the fan-out branches
        // forks of it, so each reuses the warmed cached prefix — the realizable
        // token saving on these CLIs (a static --system is re-created per
        // process, so plain warm-then-fan saves nothing). It needs the warm-up's
        // *runtime* session id, so it cannot run under --print-command.
        // Codex cannot enter this branch: `server_overloaded` is a Codex-only
        // failure dialect, while only Claude Code declares `fork_reuses_cache`.
        // Codex batches therefore use `run_in_waves` below, including its
        // same-candidate overload retry policy.
        // A forked fan-out drops the warm-up's system delivery, and with it
        // any required skill, so a run requiring skills fans out unforked.
        let fork_batch = batch_run
            && required_skills.is_empty()
            && batch_strategy == BatchStrategy::MinTokens
            && specs[0].fork_reuses_cache
            && !args.print_command
            && !jobs.is_empty();
        // `min-tokens` reduces tokens only when the harness has a *cache-reusing*
        // fork (the warm-up writes the shared prefix, the forked fan-out reads
        // it). When it does not — no fork at all, or a fork that re-sends the
        // prefix cold, like OpenCode — `min-tokens` can only order the calls; say
        // so rather than imply a saving the harness can't deliver.
        if batch_run
            && batch_strategy == BatchStrategy::MinTokens
            && !specs[0].fork_reuses_cache
            && !args.print_command
        {
            eprintln!(
                    "oneharness: warning: `--batch-strategy min-tokens` cannot reduce tokens on `{}` \
                     (no cache-reusing fork available); it only orders the calls. Token savings need a \
                     harness whose fork reuses the prompt cache (see `fork_reuses_cache` in \
                     `oneharness list`).",
                    specs[0].id
                );
        }
        // Nothing falls through on this branch, so every plan entry is begun
        // now, before the first wave spawns. Under `--print-command` the
        // writer is `None`, so nothing is minted.
        let begun = begin_each_plan_entry(
            history_writer.as_ref(),
            &plan,
            &unit_identities,
            &prompts[0],
            &mut unit_reindexes,
            &mut event_sink,
            &cancel,
        );
        attribute_plan(&mut jobs, &plan, &begun, args.session.as_deref());
        let watched_jobs = change_watch.as_ref().map(WatchedJobs::new);
        let outcomes = if fork_batch {
            let o = run_fork_batch(
                &mut jobs,
                &mut job_plans,
                schema.as_ref(),
                max_retries,
                max_parallel,
                spawn,
                watched_jobs.as_ref(),
            );
            // The fan-out actually forked iff the warm-up exposed a session to
            // branch (run_fork_batch sets the fan-out plans' `resume` only then).
            forked = job_plans.len() > 1 && job_plans[1].resume.is_some();
            o
        } else {
            let waves = if batch_run {
                batch::waves(batch_strategy, jobs.len())
            } else if jobs.is_empty() {
                Vec::new()
            } else {
                vec![(0..jobs.len()).collect()]
            };
            run_in_waves(
                &jobs,
                &job_plans,
                schema.as_ref(),
                RetryLimits {
                    schema: max_retries,
                    server_overloaded: server_overloaded_max_retries,
                },
                max_parallel,
                &waves,
                spawn,
                watched_jobs.as_ref(),
            )
        };

        earlier_attempts = plan
            .iter()
            .map(|entry| match entry {
                Plan::Ready(_) => Vec::new(),
                Plan::Pending { job_index, .. } => earlier_stdouts(&outcomes[*job_index]),
            })
            .collect();
        let results: Vec<RunResult> = plan
            .into_iter()
            .map(|entry| match entry {
                Plan::Ready(result) => *result,
                Plan::Pending {
                    spec,
                    bin,
                    output_format,
                    job_index,
                    prompt,
                    model,
                } => {
                    let outcome = &outcomes[job_index];
                    // The argv actually run (fork-batch rewrites the fan-out jobs
                    // to resume+fork the warmed session, so read it back).
                    let command = jobs[job_index].argv.clone();
                    let mut result = executed_result(
                        spec,
                        bin,
                        command,
                        output_format,
                        &outcome.capture,
                        schema.as_ref(),
                        outcome.attempts,
                        prompt,
                        model,
                    );
                    if let Some(watched) = &watched_jobs {
                        add_file_changes(&mut result, watched.take(job_index));
                    }
                    result
                }
            })
            .collect();
        (results, None, begun)
    };
    for (index, (((result, (spec, selected_id, _, _)), calls_plan), crush_store)) in results
        .iter_mut()
        .zip(&units)
        .zip(unit_calls.iter_mut())
        .zip(&unit_crush_stores)
        .enumerate()
    {
        if let Some(store) = crush_store {
            if crush_store_io::recover(result, store) {
                revalidate_recovered(result, spec, schema.as_ref());
            }
        }
        apply_result_identity(result, selected_id);
        if let Some(sealed) = sealed {
            // The chain drivers already did this before each fallback
            // decision; a parallel or batch unit is judged here.
            refuse_contradicted_billing(result, Some(sealed));
            refuse_unavailable_sandbox(result, Some(sealed));
            result.domain = Some(sealed.domain.name().to_string());
            result.text_chars = Some(
                result
                    .text
                    .as_ref()
                    .map_or(0, |text| text.chars().count() as u64),
            );
        }
        result.skills_invoked = skill_invocation_io::names(spec, result, &project_start);
        calls_plan.earlier_attempts = earlier_attempts.get(index).cloned().unwrap_or_default();
        lean_io::attach(result, calls_plan);
    }
    // Every granted turn has ended (and a controlled one's own app-server has
    // retired with it): record each thread the run touched in the real home's
    // thread index, return what Codex wrote at the overlay home's top level,
    // and remove the overlay.
    for (result, env) in results.iter_mut().zip(unit_overlay_env) {
        result.overlay_env = env;
    }
    for (result, reindex) in results.iter_mut().zip(unit_reindexes) {
        result.codex_reindex = reindex;
    }
    if let Some(ledger) = &skill_ledger {
        for (result, unit) in results.iter_mut().zip(unit_skills) {
            record_skill_delivery(ledger, result, unit, args.print_command);
        }
    }
    #[cfg(unix)]
    {
        for (result, overlaid) in results.iter_mut().zip(unit_overlays.iter_mut()) {
            if let Some(overlaid) = overlaid.take() {
                result.overlay_timings = Some(overlaid.finish(result.session_id.as_deref()));
            }
        }
        drop(unit_overlays);
    }
    if let Some(report) = fallback_report.as_mut() {
        for (fallthrough, result) in report.fell_through.iter_mut().zip(&results) {
            fallthrough.harness = result.harness_id.clone();
        }
        if report.ran.is_some() {
            report.ran = results.last().map(|result| result.harness_id.clone());
        }
    }

    // Every job is done (or `print_command` ran none): put the workspace back
    // before anything else can fail, so a later I/O error never leaves the
    // ephemeral hook behind. Unconditional for that reason — a dry run that also
    // asked for mock wiring (which the CLI's own flags refuse) still restores.
    let mock_report = mock_wiring.map(MockWiring::finish);

    record_begun_history(&history_writer, mode, &prompts[0], &results, &begun_history);
    if let Some(writer) = &history_writer {
        writer.check_error().map_err(|_| sealed_error())?;
    }
    // Persist the captured session token (if `--session` was in play) and build
    // its report block, binding it to the candidate that actually did the turn:
    // the one the fallback chain stopped at, or — in parallel, which `--session`
    // holds to one harness — the single result.
    let session_ran = match &fallback_report {
        Some(fb) => fb
            .ran
            .as_deref()
            .and_then(|id| results.iter().find(|result| result.harness_id == id)),
        None => results.first(),
    };
    let session_report = finalize_session(session_wiring, session_ran, args.print_command);
    // Every interrupt this run served, read once the listener has stopped
    // serving (`finish`) and before it is dropped (which removes the socket).
    // Not off the live handle: the turn is over, but the request that ended it
    // may still be between delivering its abort and recording itself, and a
    // report assembled in that window would say `served` with an empty
    // `interrupts`.
    // `bind` canonicalized the socket path, so it is absolute by construction;
    // a run that somehow held a relative one has no address to publish.
    let control_report = match control_listener.as_mut() {
        Some(listener) => Some(ControlReport {
            socket: control::AbsolutePath::new(listener.path()).map_err(|message| {
                OneharnessError::ControlSocket {
                    path: listener.path().display().to_string(),
                    source: std::io::Error::new(std::io::ErrorKind::InvalidInput, message),
                }
            })?,
            mechanism: listener.handle_ref().shape(),
            interrupts: listener.finish(),
            app_server: listener.handle_ref().app_server(),
        }),
        None => None,
    };

    if sealed.is_none() {
        if let Some(dir) = &args.output_dir {
            write_output_dir(dir, &results)?;
        }
    }

    // Fallback has its own success rule: a hard failure only when NO candidate
    // could run (nothing executed), else the outcome of the one harness that ran
    // — the fallen-through candidates never count against it. Parallel mode keeps
    // the "any harness failed" rule.
    let exit = match &fallback_report {
        Some(fb) => fallback_exit(&results, fb.ran.is_some()),
        None => exit_code(&results, require_available),
    };

    let report = build_report(
        results,
        &prompts,
        model,
        report_models,
        args,
        mode,
        schema.as_ref(),
        max_retries,
        batch_run.then_some(BatchReport {
            strategy: batch_strategy,
            prompt_count: prompts.len(),
            forked,
        }),
        fallback_report,
        loaded.files,
        mock_report,
        history_file,
        session_report,
        control_report,
        version,
    );

    Ok(RunOutcome {
        failure_summary: (exit != EXIT_OK).then(|| {
            if sealed.is_some() {
                "sealed run failed".to_string()
            } else {
                failure_summary(&report, require_available)
            }
        }),
        report,
        exit_code: exit,
        streamed: stream_run,
    })
}

/// The one-line explanation a non-zero exit owes its caller, naming what did not
/// succeed. Each run mode has its own shape: a fallback chain that never got a
/// candidate off the ground, a fallback candidate that ran and failed, or the
/// parallel count of failed harnesses.
///
/// A chain that stopped at a candidate says which of three endings it was —
/// the candidate failed at a task it is known to have done, showed nothing
/// for itself, or failed for a cause this crate could not classify — and
/// carries that candidate's own account ([`failure_account`]) in the sentence.
/// This line is what a supervisor publishes when it reports the run, and for a
/// detached run it is the only thing that reaches one: the per-result fields
/// live in the report and the process's stderr is a log nobody opens, so the
/// sentence must carry the cause itself rather than point at a report field.
fn failure_summary(report: &RunReport, require_available: bool) -> String {
    match &report.fallback {
        // Fallback where nothing could run: every candidate failed to start.
        Some(fb) if fb.ran.is_none() => {
            let chain = fb
                .fell_through
                .iter()
                .map(|f| format!("{} [{}]", f.harness, f.reason.as_str()))
                .collect::<Vec<_>>()
                .join(", ");
            format!(
                "oneharness: no selected harness could be run — all {} fallback candidate(s) \
                 failed to start ({chain}); nothing executed",
                fb.fell_through.len()
            )
        }
        // Fallback where a candidate ran and stopped the chain: both drivers
        // push the fallen-through results first and the one that ran last, so
        // the candidate is the last result. Named by its variant-qualified id,
        // because on a chain of identities the identity is the finding.
        Some(fb) => {
            let candidate = report.results.last();
            let ran = candidate
                .map(|r| r.harness_id.as_str())
                .or(fb.ran.as_deref())
                .unwrap_or_default();
            let account = candidate.map(failure_account).unwrap_or_default();
            let envelope = candidate.map(failure_envelope).unwrap_or_default();
            // The `stopped_without_work` reading is the report's own, read back
            // rather than re-derived; the other two are told apart by the
            // candidate's published `work` — `done` where the crate saw the
            // task done and still has no name for the failure, `null` where a
            // classifier (or the status alone) already says what happened.
            let ending = if fb.stopped_without_work {
                // A candidate that showed nothing for itself. Said in the
                // summary and not only in the report, because this sentence is
                // what a supervisor quotes: "ran but did not succeed" is the
                // reading that made a five-identity chain look like a
                // candidate's own task failure and hid the untried rest.
                "failed with nothing to show for it — no tool call, no billed usage, and no \
                 cause it could classify"
            } else if candidate.is_some_and(|r| r.work == Some(fallback::RunWork::Done)) {
                // A candidate the crate saw do the task's work, whose failure
                // it could not name: the stop is the right verdict (the work
                // was billed), and the cause is whatever the harness said.
                "did the task's work and did not succeed, for a cause it could not classify"
            } else {
                // A candidate that failed at its task with a named cause, or a
                // status that is its own explanation.
                "ran but did not succeed"
            };
            format!(
                "oneharness: fallback harness `{ran}` {ending} ({envelope}) — so the chain \
                 stopped there and tried no candidate after it; it said: {account}"
            )
        }
        // Nothing executed because no selected harness is installed: the same
        // sentence the chain above says, since to the supervisor quoting it a
        // one-candidate batch or continuation IS that chain (issue #1324).
        None if require_available
            && !report.results.is_empty()
            && report
                .results
                .iter()
                .all(|r| r.status == Status::Skipped && !r.available) =>
        {
            let mut missing: Vec<&str> = Vec::new();
            for result in &report.results {
                if !missing.contains(&result.harness_id.as_str()) {
                    missing.push(&result.harness_id);
                }
            }
            format!(
                "oneharness: no selected harness could be run — not installed: {}; nothing \
                 executed",
                missing.join(", ")
            )
        }
        None => {
            let failed = report
                .results
                .iter()
                .filter(|r| {
                    is_failure(
                        r.status,
                        r.available,
                        require_available,
                        r.schema_valid,
                        r.failure_kind,
                    )
                })
                .count();
            format!(
                "oneharness: {failed}/{} harness run(s) did not succeed (see results[].status and results[].error)",
                report.results.len()
            )
        }
    }
}

/// The status half of a stopped candidate's one-line account: the report's own
/// tokens (`status`, `exit_code`, `failure_kind`), so a reader can find the same
/// values in the JSON beside the sentence.
fn failure_envelope(result: &RunResult) -> String {
    let mut parts = vec![format!("status {}", result.status.as_str())];
    if let Some(code) = result.exit_code {
        parts.push(format!("exit {code}"));
    }
    if let Some(kind) = result.failure_kind {
        parts.push(format!("failure_kind {}", kind.as_str()));
    }
    parts.join(", ")
}

/// Longest account a summary carries of what a candidate said; past this the
/// line stops being one a supervisor can publish, and the report has the rest.
const FAILURE_ACCOUNT_CHARS: usize = 400;

/// A stopped candidate's **own** account of its failure, for the summary line:
/// the result's `error` where oneharness composed one (a deadline, a
/// cancellation, a refusal the provider stated); else the schema verdict on a
/// run whose answer did not conform; else the last thing the harness wrote to
/// stderr, then to stdout — a plain non-zero exit composes no `error` at all,
/// so the harness's last words are the only cause there is. Never empty: a
/// candidate that died silently says so, because "nothing" is itself the
/// finding a reader needs. Folded onto one line, stripped of control
/// characters (harness output is untrusted, and a terminal escape has no place
/// in a line a supervisor publishes), and bounded at [`FAILURE_ACCOUNT_CHARS`].
///
/// The last words are a **tail of lines**, not the last line: a diagnostic is
/// written after the warnings that preceded it, so the tail is the right
/// region, but its final line is the least of it — a Node crash ends in a
/// version footer, a shell wrapper in the exit line, a Python traceback in the
/// exception with its frames above. So [`last_words`] keeps as many trailing
/// non-blank lines as fit the bound, whole when the diagnostic does, and a
/// leading `…` says where earlier lines were dropped.
fn failure_account(result: &RunResult) -> String {
    let account = result
        .error
        .clone()
        .or_else(|| {
            result
                .schema_error
                .as_ref()
                .map(|why| format!("the answer did not conform to the schema: {why}"))
        })
        .or_else(|| last_words(&result.stderr, "(stderr) "))
        .or_else(|| last_words(&result.stdout, "(stdout) "))
        .unwrap_or_else(|| "nothing — it wrote no error, no stderr and no stdout".to_string());
    let folded = account
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .filter(|c| !c.is_control())
        .collect::<String>();
    if folded.chars().count() <= FAILURE_ACCOUNT_CHARS {
        return folded;
    }
    let mut cut = folded
        .chars()
        .take(FAILURE_ACCOUNT_CHARS)
        .collect::<String>();
    cut.push('…');
    cut
}

/// The trailing non-blank lines of a captured stream that fit
/// [`FAILURE_ACCOUNT_CHARS`] behind `tag`, joined on one line — at least the
/// final line, however long (the caller's bound then cuts it). `None` for a
/// stream with no words at all. A leading `…` marks lines dropped before the
/// kept ones, so a reader knows the diagnostic began earlier than the line
/// shows and the report has it whole.
fn last_words(captured: &str, tag: &str) -> Option<String> {
    let budget = FAILURE_ACCOUNT_CHARS.saturating_sub(tag.chars().count());
    let mut kept: Vec<&str> = Vec::new();
    let mut width = 0;
    let mut dropped = false;
    for line in captured
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
    {
        // One separator per join, plus the marker a drop would add.
        let cost = line.chars().count() + usize::from(!kept.is_empty());
        if !kept.is_empty() && width + cost + 1 > budget {
            dropped = true;
            break;
        }
        width += cost;
        kept.push(line);
    }
    if kept.is_empty() {
        return None;
    }
    kept.reverse();
    let marker = if dropped { "…" } else { "" };
    Some(format!("{tag}{marker}{}", kept.join(" ")))
}

fn apply_result_identity(result: &mut RunResult, composed: &str) {
    // llmlint: ignore[invalid_states_unrepresentable] This private helper is called only with ids returned by select_specs after successful config variant lookup; retaining &str avoids introducing a competing identity representation behind that validation boundary.
    result.harness_id = composed.to_string();
    result.variant = composed
        .split_once(':')
        .map(|(_, variant)| variant.to_string());
}

/// What `--mock-rules`/`--spy-file` wired up before spawning, and how to undo
/// it. Built by [`setup_mock`]; consumed by [`MockWiring::finish`] the moment
/// every job is done — the restore must run on the same code path as the run
/// itself, so a later failure (report I/O) can never leave the ephemeral hook
/// installed in the workspace.
struct MockWiring {
    /// Per-harness argv additions: Claude Code's `--settings <tempfile>`,
    /// Codex's hook-engine opt-in flags.
    extra_args: std::collections::HashMap<&'static str, Vec<String>>,
    /// Byte snapshots of every project config file the installs touched
    /// (existing files restored verbatim, created ones deleted).
    snapshot: HookSnapshot,
    /// Temp settings files to delete afterwards (the `SettingsFlag` delivery).
    temp_files: Vec<std::path::PathBuf>,
    /// What each of those files holds, by harness: a run that hands the same
    /// harness more settings joins them to this instead of adding a flag.
    settings: std::collections::HashMap<&'static str, serde_json::Value>,
    /// What the report records.
    rules: Option<serde_json::Value>,
    spy_file: Option<String>,
}

/// The report-facing remainder of a finished [`MockWiring`].
struct MockReport {
    rules: Option<serde_json::Value>,
    spy_file: Option<String>,
}

impl MockWiring {
    fn extra_args_for(&self, id: &str) -> Vec<String> {
        self.extra_args.get(id).cloned().unwrap_or_default()
    }

    /// Undo everything: restore the snapshotted config files and delete the
    /// temp settings files. Best-effort with a stderr warning per failure — a
    /// restore problem must never take the run's results down with it.
    fn finish(self) -> MockReport {
        for (path, err) in self.snapshot.restore() {
            eprintln!(
                "oneharness: warning: could not restore `{}` after the mocked run: {err}",
                path.display()
            );
        }
        for path in &self.temp_files {
            if let Err(err) = std::fs::remove_file(path) {
                if err.kind() != std::io::ErrorKind::NotFound {
                    eprintln!(
                        "oneharness: warning: could not remove temp settings `{}`: {err}",
                        path.display()
                    );
                }
            }
        }
        MockReport {
            rules: self.rules,
            spy_file: self.spy_file,
        }
    }
}

/// Validate and deliver the one-shot mock hook for every selected harness.
/// `None` when neither `--mock-rules` nor `--spy-file` was given. Everything
/// refusable is refused here, before any file is touched or process spawned:
/// a harness with no one-shot delivery (qwen, copilot), a rule action a
/// harness cannot express, an unreadable/invalid ruleset, or a path that
/// cannot be embedded into a hook command. Only then are the hooks delivered —
/// on the argv where possible, else installed at project scope in the working
/// directory (layering onto existing config via the non-destructive merge)
/// with every touched file snapshotted for [`MockWiring::finish`].
fn setup_mock(
    args: &RunRequest,
    specs: &[&'static HarnessSpec],
    project_dir: &std::path::Path,
    overrides: &BinOverrides,
) -> Result<Option<MockWiring>, OneharnessError> {
    if args.mock_rules.is_none() && args.spy_file.is_none() {
        return Ok(None);
    }

    // Parse + validate the ruleset (loud), and keep the raw value for the report.
    let mut rules_value = None;
    let mut parsed_rules = None;
    if let Some(path) = &args.mock_rules {
        let text =
            std::fs::read_to_string(path).map_err(|source| OneharnessError::MockRulesFile {
                path: path.display().to_string(),
                source,
            })?;
        let rules =
            mock::parse_rules(&text).map_err(|message| OneharnessError::MockRulesInvalid {
                path: path.display().to_string(),
                message,
            })?;
        rules_value = serde_json::from_str(&text).ok();
        parsed_rules = Some(rules);
    }

    // Every selected harness must be able to take the hook AND express every
    // rule action — refused before anything is delivered anywhere.
    for spec in specs {
        if spec.mock_delivery.is_none() {
            return Err(OneharnessError::MockDeliveryUnsupported {
                id: spec.id.to_string(),
                reason: match spec.id {
                    "qwen" => {
                        "its hooks fire only at user scope headlessly (project hooks sit behind \
                         folder trust) — sync a [[sync.hooks]] mock with --global into a redirected \
                         HOME instead (see the README)"
                    }
                    _ => {
                        "its hooks never fire in a headless run (probe-refuted), so no delivery \
                          could make the CLI honor them"
                    }
                },
            });
        }
        if let Some(rules) = &parsed_rules {
            if let Some(action) = mock::unsupported_action(rules, spec.gate_deny, spec.mock_rewrite)
            {
                return Err(OneharnessError::MockActionUnsupported {
                    id: spec.id.to_string(),
                    action,
                });
            }
        }
    }

    // The hook command embeds this binary and the (absolutized) paths — the
    // hook runs from the harness's own cwd, and some harnesses tokenize the
    // command on whitespace, so space-bearing paths are refused loudly.
    let exe = std::env::current_exe().map_err(|err| OneharnessError::MockSetup {
        message: format!("could not resolve the oneharness binary path: {err}"),
    })?;
    let rules_abs = args
        .mock_rules
        .as_deref()
        .map(std::path::absolute)
        .transpose()
        .map_err(|err| OneharnessError::MockSetup {
            message: format!("could not absolutize --mock-rules: {err}"),
        })?;
    let spy_abs = args
        .spy_file
        .as_deref()
        .map(std::path::absolute)
        .transpose()
        .map_err(|err| OneharnessError::MockSetup {
            message: format!("could not absolutize --spy-file: {err}"),
        })?;
    let embed = |p: &std::path::Path| -> Result<String, OneharnessError> {
        // Forward slashes work everywhere Windows paths are consumed here, and
        // keep the string safe for JSON/TOML/shim embedding.
        let text = p.display().to_string().replace('\\', "/");
        if text.chars().any(char::is_whitespace) {
            return Err(OneharnessError::MockPathWhitespace { path: text });
        }
        Ok(text)
    };
    let exe = embed(&exe)?;
    let rules_str = rules_abs.as_deref().map(embed).transpose()?;
    let spy_str = spy_abs.as_deref().map(embed).transpose()?;

    let mut wiring = MockWiring {
        extra_args: std::collections::HashMap::new(),
        snapshot: HookSnapshot::default(),
        temp_files: Vec::new(),
        settings: std::collections::HashMap::new(),
        rules: rules_value,
        spy_file: spy_str.clone(),
    };

    for spec in specs {
        // A missing binary is a skipped result; do not touch the workspace for it.
        if !detect::resolve(spec, overrides).available {
            continue;
        }
        let command = mock::hook_command(&exe, spec.id, rules_str.as_deref(), spy_str.as_deref());
        match spec.mock_delivery.expect("validated above") {
            MockDelivery::SettingsFlag { flag } => {
                let path = std::env::temp_dir().join(format!(
                    "oneharness-mock-{}-{}.json",
                    spec.id,
                    std::process::id()
                ));
                let settings = mock::settings_hooks(&command);
                std::fs::write(&path, settings.to_string()).map_err(|err| {
                    OneharnessError::MockSetup {
                        message: format!(
                            "could not write temp settings `{}`: {err}",
                            path.display()
                        ),
                    }
                })?;
                let path_str = embed(&path)?;
                wiring.temp_files.push(path);
                wiring.settings.insert(spec.id, settings);
                wiring
                    .extra_args
                    .insert(spec.id, vec![flag.to_string(), path_str]);
            }
            MockDelivery::ProjectHooks { extra_args } => {
                let hook = crate::domain::hooks::HookSpec {
                    plugin_name: Some("oneharness-mock".into()),
                    ..crate::domain::hooks::HookSpec::command(&command)
                };
                // Plan first (check mode) to learn which files the install will
                // touch, snapshot exactly those, then install for real. Captured
                // per spec so one harness's install is never re-captured as
                // another's pre-existing state.
                let planned = hooks_io::install(Scope::Project(project_dir), spec, &hook, true)?;
                let paths: Vec<std::path::PathBuf> = planned.into_iter().map(|w| w.path).collect();
                wiring.snapshot.extend(HookSnapshot::capture(&paths));
                hooks_io::install(Scope::Project(project_dir), spec, &hook, false)?;
                let mut argv: Vec<String> = extra_args.iter().map(|a| a.to_string()).collect();
                argv.extend(mock::project_trust_args(
                    spec,
                    &project_trust_keys(project_dir),
                ));
                if !argv.is_empty() {
                    wiring.extra_args.insert(spec.id, argv);
                }
            }
        }
    }
    Ok(Some(wiring))
}

/// The spellings a harness may look the trust of `dir` up under: the absolute
/// path as given, and its canonical form (symlinks resolved; on Windows the
/// long name with backslashes, the `\\?\` verbatim prefix dropped as Codex's
/// `dunce::canonicalize` drops it).
fn project_trust_keys(dir: &std::path::Path) -> mock::ProjectTrustKeys {
    let mut keys = mock::ProjectTrustKeys::default();
    if let Ok(absolute) = std::path::absolute(dir) {
        keys.push(absolute.display().to_string());
    }
    // A directory that cannot be resolved (missing) has no canonical form to
    // name; its absolute spelling still stands.
    if let Ok(canonical) = std::fs::canonicalize(dir) {
        keys.push(without_verbatim_prefix(canonical.display().to_string()));
    }
    keys
}

/// `text` without the `\\?\` verbatim prefix Windows' canonicalize puts before
/// a drive path (`\\?\C:\…` → `C:\…`), as `dunce` drops it; every other
/// spelling — a verbatim UNC path included — unchanged.
fn without_verbatim_prefix(text: String) -> String {
    match text.strip_prefix(r"\\?\") {
        Some(rest) if rest.as_bytes().get(1) == Some(&b':') => rest.to_string(),
        _ => text,
    }
}

/// Assemble the top-level [`RunReport`] from the finished results and the shared
/// run metadata. Extracted so the normal and streaming paths emit an identical
/// envelope shape (the streaming path passes `batch: None`).
// llmlint: ignore[suppressions_justified] The allow is justified here: this
// assembles the report's own top-level fields, so the parameter list IS the
// contract's shape — bundling it into a struct would create a second definition
// of `RunReport` that has to be kept in step with the first.
#[allow(clippy::too_many_arguments)]
fn build_report(
    results: Vec<RunResult>,
    prompts: &[String],
    model: Option<&str>,
    models: Option<Vec<String>>,
    args: &RunRequest,
    mode: PermissionMode,
    schema: Option<&Schema>,
    max_retries: u32,
    batch: Option<BatchReport>,
    fallback: Option<FallbackReport>,
    config_files: Vec<String>,
    mock: Option<MockReport>,
    history_file: Option<String>,
    session: Option<SessionReport>,
    control: Option<ControlReport>,
    version: Option<String>,
) -> RunReport {
    RunReport {
        schema_version: SCHEMA_VERSION.to_string(),
        // The caller's own version when it has one (the CLI names the shipped
        // binary), else this engine's.
        oneharness_version: version.unwrap_or_else(|| env!("CARGO_PKG_VERSION").to_string()),
        // On a batch run the per-result `prompt` is authoritative; the top-level
        // field repeats the first prompt for back-compat (it is always present).
        prompt: prompts[0].clone(),
        // The effective top-level model (first fan-out model, else the single
        // CLI/config model); each result's own `model` is authoritative.
        model: model.map(str::to_string),
        // The model fan-out list, present only on a multi-model run.
        models,
        resume: args.resume.as_ref().map(|r| r.session.clone()),
        fork: args.resume.as_ref().is_some_and(|r| r.fork),
        session,
        permission_mode: mode,
        bypass_permissions: mode.is_bypass(),
        dry_run: args.print_command,
        schema: schema.map(|s| s.as_value().clone()),
        schema_max_retries: schema.map(|_| max_retries),
        batch,
        fallback,
        mock_rules: mock.as_ref().and_then(|m| m.rules.clone()),
        spy_file: mock.and_then(|m| m.spy_file),
        history_file,
        config_files,
        control,
        results,
    }
}

/// The resolved `--session` context, carried from validation to finalization:
/// which named session, on which harness/project, where its store file lives,
/// what it already held, and the create-vs-continue plan.
struct SessionWiring {
    name: String,
    /// The anchor's **variant-qualified** identity (`claude-code:alternate`) —
    /// the one candidate whose argv carries the stored token, because that token
    /// exists only in the session namespace of the identity that minted it. Its
    /// registry entry (for the session-bearing output format) comes from
    /// [`HarnessIdentity::spec`] rather than a second field that could disagree.
    harness: HarnessIdentity,
    project: PathBuf,
    /// The resolved session store directory — also the anchor for the run's
    /// `control/<name>.sock`, so both addresses come from one resolution.
    dir: PathBuf,
    path: PathBuf,
    existing: Option<SessionRecord>,
    plan: SessionPlan,
}

/// The comma-joined ids of every session-capable harness, for the "supported:"
/// hint on a `--session` capability error.
fn session_capable_ids() -> String {
    harness::all()
        .iter()
        .filter(|s| s.session_capable())
        .map(|s| s.id)
        .collect::<Vec<_>>()
        .join(", ")
}

/// The comma-joined ids of every harness whose control mechanism can continue a
/// named session, for the "Mechanisms that continue a session under --control:"
/// hint on a [`OneharnessError::SessionControlNoResume`].
fn control_session_capable_ids() -> String {
    let ids: Vec<&str> = harness::all()
        .iter()
        .filter(|spec| spec.control.is_some_and(ControlShape::carries_session))
        .map(|spec| spec.id)
        .collect();
    if ids.is_empty() {
        "none".to_string()
    } else {
        ids.join(", ")
    }
}

/// Validate and resolve a `--session <name>` request against the store, or
/// `Ok(None)` when the flag was not passed. Loud usage errors up front (nothing
/// spawns): a batch run, a harness that exposes no session id (`session_capable`),
/// an unresolvable store directory, or a name already bound to a different harness.
/// On success the returned plan says whether to create fresh or continue a stored
/// token.
///
/// Which harness the session binds to depends on the run mode:
///
/// * **Parallel** — the run is single-harness by contract, so more than one
///   selected harness makes a single session name ambiguous
///   ([`OneharnessError::SessionMultipleHarnesses`]).
/// * **Fallback** — the whole priority chain is selected, but exactly ONE harness
///   ultimately runs (fallback stops at the first that runs), so `--session` is
///   allowed. It binds to the *anchor*: the candidate the stored record already
///   belongs to when that candidate is still in the chain, else the first
///   session-capable one. Preferring the record's own identity is what keeps a
///   session that moved (see [`finalize_session`]) continuing where it lives
///   instead of conflicting with the head of the chain. A chain with no
///   session-capable harness at all cannot carry a named handle
///   ([`OneharnessError::SessionUnsupported`]).
///
/// The anchor is a **variant-qualified** id, because that is the granularity a
/// native token actually belongs to: each variant points its harness at its own
/// home directory, so `claude-code:alternate`'s session store knows nothing of
/// `claude-code:primary`'s ids. The token is applied to the anchor's argv *only*
/// (see the job loop's `session_anchor` filter), so a different candidate that
/// ends up winning is never handed a token its identity cannot resolve.
fn setup_session(
    args: &RunRequest,
    selected_ids: &[String],
    batch_run: bool,
    fallback_mode: bool,
    project: &std::path::Path,
    control: bool,
) -> Result<Option<SessionWiring>, OneharnessError> {
    let Some(name) = args.session.as_deref() else {
        return Ok(None);
    };
    if batch_run {
        return Err(OneharnessError::SessionBatch);
    }
    // A `--session-dir` that cannot be spelled as UTF-8 is refused rather than
    // dropped, exactly as the `interrupt` verb refuses it: silently falling
    // back to the default store would put the session handle somewhere the
    // caller did not ask for, and leave the interrupt looking for it there.
    let configured = match args.session_dir.as_deref() {
        Some(path) => Some(
            path.to_str()
                .ok_or_else(|| OneharnessError::SessionDirInvalid {
                    path: path.display().to_string(),
                })?,
        ),
        None => None,
    };
    let dir = session_io::resolve_dir(configured).ok_or(OneharnessError::SessionNoStore)?;
    let path = session_io::session_path(&dir, project, name);
    // A record this build cannot resume is no record at all: the run creates a
    // fresh session rather than guessing which identity minted a legacy token.
    let existing = session::resumable(session_io::read(&path));
    // Selection already rejected an unknown harness or a malformed variant, so
    // every composed id here parses; the typed identity is what the record binds
    // to and what the argv filter matches on.
    let candidates: Vec<HarnessIdentity> = selected_ids
        .iter()
        .map(|id| {
            id.parse()
                .expect("harness selection validated every composed id")
        })
        .collect();
    let id = if fallback_mode {
        // Continue where the session already lives when that identity is still a
        // candidate; otherwise bind to the first session-capable one in priority
        // order. A chain with none cannot carry a named handle (list the whole
        // selection in the error, since no single harness is the offender).
        candidates
            .iter()
            .find(|id| {
                id.spec().session_capable_under(control)
                    && existing.as_ref().is_some_and(|r| &r.harness == *id)
            })
            .or_else(|| {
                candidates
                    .iter()
                    .find(|id| id.spec().session_capable_under(control))
            })
            .ok_or_else(|| OneharnessError::SessionUnsupported {
                id: selected_ids.join(", "),
                supported: session_capable_ids(),
            })?
            .clone()
    } else {
        if candidates.len() != 1 {
            return Err(OneharnessError::SessionMultipleHarnesses {
                count: candidates.len(),
                selected: selected_ids.join(", "),
            });
        }
        let id = candidates[0].clone();
        if !id.spec().session_capable_under(control) {
            return Err(OneharnessError::SessionUnsupported {
                id: id.to_string(),
                supported: session_capable_ids(),
            });
        }
        id
    };
    if let Some(was) = session::harness_conflict(existing.as_ref(), &id) {
        return Err(OneharnessError::SessionHarnessConflict {
            name: name.to_string(),
            was: was.to_string(),
            now: id.to_string(),
        });
    }
    let plan = SessionPlan::decide(existing.as_ref());
    // The handle and the mechanism have to agree about what a turn is. A driven
    // turn negotiates prompt, model, cwd and approvals on the wire and builds no
    // argv at all, so the harness's verified `--resume` mapping is never reached
    // and the protocol's own resume request is the ONLY way one conversation
    // continues. Without one, a continue would open a new conversation and then
    // overwrite the stored token with its id — the flag accepted, the store
    // healthy, the report normal, and every earlier turn gone.
    //
    // A *create* is honest on any mechanism (a new conversation is what was
    // asked for), so it runs — and says, once, that this handle will not
    // continue, rather than leaving the next turn to discover it.
    if control {
        if let Some(shape) = id.spec().control.filter(|s| !s.carries_session()) {
            if plan.phase == session::SessionPhase::Continue {
                return Err(OneharnessError::SessionControlNoResume {
                    name: name.to_string(),
                    id: id.to_string(),
                    mechanism: shape.as_str(),
                    supported: control_session_capable_ids(),
                });
            }
            eprintln!(
                "oneharness: warning: session `{name}` starts a NEW conversation on `{id}`, and \
                 its control mechanism `{}` implements no resume request — so the next \
                 `--control --session {name}` turn will be refused rather than silently starting \
                 over. Mechanisms that continue a session under --control: {}",
                shape.as_str(),
                control_session_capable_ids()
            );
        }
    }
    Ok(Some(SessionWiring {
        name: name.to_string(),
        harness: id,
        project: project.to_path_buf(),
        dir,
        path,
        existing,
        plan,
    }))
}

/// Refuse a caller-pinned output format that cannot carry the named session's
/// native id. `None` means the normal automatic selection remains in force.
/// Only the session anchor is checked: in fallback mode the other candidates do
/// not own this named session and must retain their ordinary format behavior.
fn validate_session_output_format(
    wiring: Option<&SessionWiring>,
    explicit_format: Option<OutputFormat>,
) -> Result<(), OneharnessError> {
    let (Some(wiring), Some(format)) = (wiring, explicit_format) else {
        return Ok(());
    };
    let (spec, id) = (wiring.harness.spec(), wiring.harness.as_str());
    if spec.format_carries_session(format) {
        return Ok(());
    }
    Err(OneharnessError::SessionOutputFormat {
        id: id.to_string(),
        format: format.as_str().to_string(),
        supported: spec
            .session_formats
            .iter()
            .map(|format| format.as_str())
            .collect::<Vec<_>>()
            .join(", "),
    })
}

/// Persist the session token this run captured (best-effort) and build the
/// report block. On a create the token is the result's extracted `session_id`;
/// on a continue it is re-affirmed (a harness may rotate it). Under
/// `--print-command` nothing ran, so nothing is written and the block echoes the
/// stored token (or null on a fresh create). A create run that exposed no session
/// id warns — the handle cannot be continued — rather than storing an empty one.
///
/// `ran` is the result of the candidate that **did the turn**, which is what the
/// record must bind to. In parallel single-harness mode that is the only result.
/// In fallback it is the one the chain stopped at — *not* necessarily the anchor:
/// when the anchor falls through (its identity is out of quota, or the stored
/// token predates it), a later candidate does the work and exposes a token in its
/// own session namespace. Storing the anchor's id beside that token, or picking
/// the first result that shares the anchor's *base* id (a fell-through variant),
/// is exactly the "wrong token" this function exists to rule out.
fn finalize_session(
    wiring: Option<SessionWiring>,
    ran: Option<&RunResult>,
    dry_run: bool,
) -> Option<SessionReport> {
    let wiring = wiring?;
    let captured = ran.and_then(|r| r.session_id.clone());
    // The identity the record binds to: whoever ran. With nothing run there is no
    // new token either, so the anchor's binding stands unchanged.
    let bound = ran.map_or_else(
        || wiring.harness.clone(),
        |r| {
            r.harness_id
                .parse()
                .expect("a result's identity came from the validated selection")
        },
    );
    if !dry_run {
        match &captured {
            Some(token) => {
                if bound != wiring.harness {
                    eprintln!(
                        "oneharness: warning: session `{}` was bound to `{}`, but `{bound}` ran \
                         this turn, so the handle now continues on `{bound}` (a native session \
                         token is not portable between identities)",
                        wiring.name, wiring.harness
                    );
                }
                if let Err(err) = session_io::write(
                    &wiring.path,
                    &wiring.project,
                    &bound,
                    &wiring.name,
                    token,
                    wiring
                        .existing
                        .as_ref()
                        .filter(|record| record.harness == bound),
                ) {
                    eprintln!(
                        "oneharness: warning: could not write session store `{}`: {err}",
                        wiring.path.display()
                    );
                }
            }
            None => eprintln!(
                "oneharness: warning: harness `{}` exposed no session id, so `--session {}` \
                 cannot be continued (nothing was stored)",
                bound, wiring.name
            ),
        }
    }
    // Report the fresh capture if any, else the token we resumed with.
    let token = captured.or_else(|| wiring.plan.resume_token.clone());
    // The planned phase describes the *anchor*. A candidate that is not the anchor
    // never received the stored token (the job loop's `session_anchor` filter), so
    // it started a new conversation whatever the plan intended — reporting
    // `continue` there would claim a continuation nothing performed.
    let phase = if bound == wiring.harness {
        wiring.plan.phase
    } else {
        session::SessionPhase::Create
    };
    let store_file = std::path::absolute(&wiring.path)
        .map(|p| p.display().to_string())
        .unwrap_or_else(|_| wiring.path.display().to_string());
    Some(SessionReport {
        // Echo the sanitized handle — exactly what the store keyed the file on.
        name: crate::domain::history::sanitize_name(&wiring.name),
        phase,
        token,
        store_file: Some(store_file),
    })
}

/// Open the history session writer for this run, or `None` when history is off,
/// under `--print-command`, or the store cannot be opened. Best-effort: every
/// failure warns on stderr and disables history rather than aborting the run.
fn open_history_writer(
    args: &RunRequest,
    cfg: &crate::domain::config::FileConfig,
    project_start: &std::path::Path,
    prompts: &[String],
    sealed: Option<&SealedRun>,
) -> Result<Option<HistoryWriter>, OneharnessError> {
    let cli_labels =
        crate::domain::history::parse_labels(args.history_label.iter().map(String::as_str))
            .map_err(OneharnessError::HistoryLabelInvalid)?;
    let mut labels = cfg.history_labels.clone().unwrap_or_default();
    labels.extend(&cli_labels);
    if args.print_command {
        return Ok(None);
    }
    let enabled = sealed.is_some() || args.history.unwrap_or_else(|| cfg.history.unwrap_or(false));
    if !enabled {
        return Ok(None);
    }
    let configured = args
        .history_dir
        .as_deref()
        .map(|p| p.display().to_string())
        .or_else(|| cfg.history_dir.clone());
    let Some(dir) = history::resolve_dir(configured.as_deref()) else {
        if sealed.is_some() {
            return Err(sealed_error());
        }
        eprintln!(
            "oneharness: warning: history is enabled but no history directory could be resolved \
             (pass --history-dir, set `history_dir`, or ONEHARNESS_HISTORY_DIR); \
             skipping history for this run"
        );
        return Ok(None);
    };
    let name = if sealed.is_some() {
        "sealed".to_string()
    } else {
        args.history_name.clone().unwrap_or_else(|| {
            crate::domain::history::session_name(prompts.first().map(String::as_str).unwrap_or(""))
        })
    };
    // The pointer file layers like the directory: --history-pointer-file, else
    // config `history_pointer_file` (which `from_env` already fed from
    // ONEHARNESS_HISTORY_POINTER_FILE); an empty value is unset.
    let pointer_file = args
        .history_pointer_file
        .clone()
        .or_else(|| cfg.history_pointer_file.as_deref().map(PathBuf::from))
        .filter(|path| !path.as_os_str().is_empty());
    match if let Some(sealed) = sealed {
        HistoryWriter::open_domain(&dir, &sealed.domain, sealed.live.clone())
    } else {
        HistoryWriter::open(&dir, project_start, &name, labels)
    } {
        Ok(writer) => {
            if let Some(sealed) = sealed {
                return Ok(Some(
                    writer
                        .with_run_ids(sealed.history_ids.clone())
                        .with_control_session(
                            args.session
                                .as_deref()
                                .filter(|_| args.control)
                                .map(control::SealedSessionKey::of),
                        )
                        .with_pointer_file(pointer_file),
                ));
            }
            Ok(Some(writer.with_pointer_file(pointer_file)))
        }
        Err(_) if sealed.is_some() => Err(sealed_error()),
        Err(err) => {
            eprintln!(
                "oneharness: warning: could not open a history file under `{}`: {err}; \
                 skipping history for this run",
                dir.display()
            );
            Ok(None)
        }
    }
}

/// Hand a harness process the run it serves, which an audited domain read it
/// makes records ([`crate::io::confidentiality::AuditReader`]): this run's
/// `--session` name and the history id its run was begun with. Either one this
/// run has not is removed, so a run nested in another is never attributed to
/// the outer one's.
fn attribute_job(
    job: &mut Job,
    session: Option<&str>,
    run_id: Option<crate::domain::history::HistoryId>,
) {
    use crate::io::confidentiality::{RUN_ID_ENV, SESSION_ENV};
    for (name, value) in [
        (SESSION_ENV, session.map(str::to_string)),
        (RUN_ID_ENV, run_id.map(|id| id.to_string())),
    ] {
        job.env.retain(|(key, _)| key != name);
        job.env_remove.retain(|key| key != name);
        match value {
            Some(value) => job.env.push((name.to_string(), value)),
            None => job.env_remove.push(name.to_string()),
        }
    }
}

/// [`attribute_job`] for every pending entry of a plan whose ids were begun
/// before any spawn (`begun` is index-aligned with `plan`).
fn attribute_plan(jobs: &mut [Job], plan: &[Plan], begun: &[BegunHistory], session: Option<&str>) {
    for (entry, begun) in plan.iter().zip(begun) {
        if let Plan::Pending { job_index, .. } = entry {
            if let Some(job) = jobs.get_mut(*job_index) {
                attribute_job(job, session, begun.run_id);
            }
        }
    }
}

/// One result's begun history: `run_id` is `None` when history is off, and the
/// indexes are the events a streamed run already appended live, which the
/// closing record must not write again (empty on the buffered path).
struct BegunHistory {
    run_id: Option<crate::domain::history::HistoryId>,
    persisted_event_indexes: BTreeSet<usize>,
}

/// The rows of a plan whose candidates were announced but never started,
/// because the caller's sink stopped the run at its announcement.
fn unstarted_results(plan: Vec<Plan>, jobs: &[Job], schema: Option<&Schema>) -> Vec<RunResult> {
    plan.into_iter()
        .map(|entry| match entry {
            Plan::Ready(result) => *result,
            Plan::Pending {
                spec,
                bin,
                output_format,
                job_index,
                prompt,
                model,
            } => {
                let job = &jobs[job_index];
                executed_result(
                    spec,
                    bin,
                    job.argv.clone(),
                    output_format,
                    &runner::unstarted_capture(job),
                    schema,
                    0,
                    prompt,
                    model,
                )
            }
        })
        .collect()
}

fn begin_candidate(
    writer: &HistoryWriter,
    identity: &HarnessIdentity,
    prompt: &str,
    sink: &mut Option<&mut dyn EventSink>,
    cancel: &CancelToken,
) -> crate::domain::history::HistoryId {
    let run_id = writer
        .try_begin_harness_run(identity, prompt)
        .unwrap_or_else(|_| {
            cancel.cancel();
            writer.begin_run()
        });
    if sink
        .as_mut()
        .is_some_and(|sink| sink.run_began(&writer.run_begun(identity, run_id)) == SinkStep::Stop)
    {
        cancel.cancel();
    }
    run_id
}

/// Tell the caller that this candidate's Codex, about to start, has no seeded
/// thread index. A candidate that will not start — resolved already, or
/// cancelled, which a sink that stops here does — keeps no record, so a result
/// does not say Codex indexed the real sessions when none was started to.
fn announce_reindex(
    reindex: &mut Option<CodexReindex>,
    entry: &Plan,
    identity: &HarnessIdentity,
    sink: &mut Option<&mut dyn EventSink>,
    cancel: &CancelToken,
) {
    if matches!(entry, Plan::Ready(_)) || crate::io::cancel::cancellation_requested(cancel) {
        *reindex = None;
    }
    let (Some(found), Some(sink)) = (reindex.as_ref(), sink.as_mut()) else {
        return;
    };
    let started = CodexReindexStarted {
        harness_id: identity.clone(),
        reindex: found.clone(),
    };
    if sink.codex_reindex(&started) == SinkStep::Stop {
        cancel.cancel();
        *reindex = None;
    }
}

/// Begin every entry of a plan a buffered branch runs in full: one id per plan
/// entry, minted now — and its pointer line written now — before any of them
/// spawns. Every entry, not only the pending ones: a row the plan already
/// resolved (a harness whose binary is missing) closes as its own `skipped`
/// record exactly as it did before pointers existed, and a record no pointer
/// line names cannot be found from the file. `unit_ids` is index-aligned with
/// the plan, so entry `i`'s identity is `unit_ids[i]`.
fn begin_each_plan_entry(
    writer: Option<&HistoryWriter>,
    plan: &[Plan],
    unit_ids: &[HarnessIdentity],
    default_prompt: &str,
    reindexes: &mut [Option<CodexReindex>],
    sink: &mut Option<&mut dyn EventSink>,
    cancel: &CancelToken,
) -> Vec<BegunHistory> {
    let begun = (0..plan.len())
        .map(|index| {
            let run_id = writer.map(|writer| {
                begin_candidate(
                    writer,
                    &unit_ids[index],
                    plan[index].prompt(default_prompt),
                    sink,
                    cancel,
                )
            });
            announce_reindex(
                &mut reindexes[index],
                &plan[index],
                &unit_ids[index],
                sink,
                cancel,
            );
            BegunHistory {
                run_id,
                persisted_event_indexes: BTreeSet::new(),
            }
        })
        .collect();
    // A stop at a later entry keeps the ones announced before it from starting.
    if crate::io::cancel::cancellation_requested(cancel) {
        reindexes.fill(None);
    }
    begun
}

/// Close each result's history record under the id its run was begun with, if
/// history is on. Best-effort per record: a write failure warns and moves on
/// (the run's stdout report is authoritative; history is a side channel). Each
/// record carries the result's own `model`, so a model fan-out records the
/// model each harness ran. A result with no begun id (a branch that minted
/// none) is not recorded — there is no id a pointer line could have named.
fn record_begun_history(
    writer: &Option<HistoryWriter>,
    mode: PermissionMode,
    run_prompt: &str,
    results: &[RunResult],
    begun: &[BegunHistory],
) {
    let Some(writer) = writer else { return };
    debug_assert_eq!(
        results.len(),
        begun.len(),
        "every result was begun before it ran"
    );
    for (result, begun) in results.iter().zip(begun) {
        let Some(run_id) = begun.run_id else {
            continue;
        };
        if let Err(err) = writer.append_streamed(
            run_id,
            mode,
            result.model.as_deref(),
            run_prompt,
            result,
            &begun.persisted_event_indexes,
        ) {
            eprintln!(
                "oneharness: warning: could not write history record for `{}`: {err}",
                result.harness
            );
        }
    }
}

/// A codex candidate whose controlled turn runs on the shared app-server.
#[derive(Clone, Copy)]
struct SharedAppServer {
    /// The candidate's resolved `plugins`, part of the key of the server it leases.
    plugins: bool,
}

/// Everything a controlled run's driver needs to bind the mechanism of the
/// candidate that is about to serve: the run-wide per-turn settings plus every
/// candidate's assembled prompt. The rest — mechanism, conversation, approval
/// posture — comes from the candidate itself as it takes the turn.
struct ControlledRun<'a> {
    /// The shared handle behind the run's socket address. The address is the
    /// run's for its whole lifetime; what sits behind it changes per candidate.
    handle: &'a control_io::ControlHandle,
    /// One entry per plan entry: the prompt that candidate opens its turn with,
    /// or `None` for an entry that never assembled one (a skipped candidate).
    prompts: &'a [Option<String>],
    /// One entry per plan entry: `Some` for a candidate whose turn runs on the
    /// shared Codex app-server.
    app_servers: &'a [Option<SharedAppServer>],
    /// One entry per plan entry: whether that candidate's Codex thread runs
    /// the hooks its app-server loaded without their persisted trust.
    hook_trust: &'a [bool],
    /// One entry per plan entry: the sealed sandbox that candidate's Codex
    /// turns run in, `None` for an unsealed one.
    codex_sandboxes: &'a [Option<crate::domain::sandbox::CodexSealedSandbox>],
    cwd: control::AbsolutePath,
    mode: PermissionMode,
    /// The stored conversation this run continues, and the identity that minted
    /// it. `None` on a fresh session (or with no `--session` at all).
    resume: Option<ControlResume>,
    /// The serving candidate's shared app-server lease, kept across its
    /// overload retries so each retry runs on the server the first attempt
    /// leased; released by [`ControlledRun::end_candidate`].
    held_server: std::sync::Arc<crate::io::app_server::HeldServer>,
}

/// A `--session` continue as the control channel needs it: the native token,
/// and the one identity it means anything to.
///
/// The two travel together for the same reason [`HarnessPlan::resume`] is
/// filtered by the session anchor on the argv path: a native token exists only
/// in the session namespace of the identity that minted it, so handing it to a
/// different fallback candidate would ask one harness — or one variant's home
/// directory — to reopen a conversation it has never heard of.
struct ControlResume {
    anchor: HarnessIdentity,
    token: String,
}

impl ControlledRun<'_> {
    /// Bind the channel to `spec`'s mechanism for the turn it is about to
    /// serve, building the protocol conversation the shape needs.
    ///
    /// `harness_id` is the variant-qualified selector of the candidate taking
    /// the turn — the axis the session token is scoped to, since a chain holds
    /// several candidates and the token belongs to exactly one of them.
    ///
    /// `model` is the candidate's **own** resolved model (`unit.model`, the
    /// value the result's and the record's `model` report), never the
    /// run-level one.
    // llmlint: ignore[comments_earn_their_place] The measured mechanism behind issue #1283 is stated here by that issue's own resolution: the issue's diagnosis was wrong, and this is the one place a reader of the binding finds the corrected one. Until this change `bind` took the run-level model (`--model`, else top-level `model`), which no other path used, so a per-harness `[harness.codex].model` never reached `thread/start` — the frame went out as `{"approvalPolicy":"never","cwd":…}` — and codex ran its own default, which moved from `gpt-5.6-sol` to `gpt-6-astra` at codex 0.153; the top-level `model` workaround did reach the wire, which is what made the defect read as a version regression.
    ///
    /// Answers the shared app-server plan when the candidate's turn runs on
    /// one: its `job` is the launch its own child would have had, which keys
    /// the pooled server, and the plan's per-thread `config` rides the
    /// conversation built here.
    #[allow(clippy::too_many_arguments)] // llmlint: ignore[suppressions_justified] Each parameter is one fact about the candidate taking the turn — its mechanism, registry entry, selector, model, prompt, plan position and launch — read at the one call site per execution model; a struct would only move the list.
    fn bind(
        &self,
        shape: ControlShape,
        spec: &'static HarnessSpec,
        harness_id: &str,
        model: Option<&str>,
        prompt: &str,
        index: usize,
        job: &Job,
    ) -> Option<crate::io::app_server::PooledDispatch> {
        let pooled = self
            .app_servers
            .get(index)
            .copied()
            .flatten()
            .filter(|_| shape == ControlShape::CodexAppServer)
            .and_then(|shared| {
                crate::io::app_server::PooledDispatch::plan(
                    &job.argv,
                    &job.env,
                    &job.env_remove,
                    self.cwd.as_path(),
                    shared.plugins,
                )
            })
            .map(|pooled| pooled.held_in(&self.held_server));
        let dialogue = Dialogue::new(
            shape,
            DialogueConfig {
                prompt: prompt.to_string(),
                cwd: self.cwd.clone(),
                model: model.map(str::to_string),
                mode: self.mode,
                // Only the anchor's own turn continues the stored conversation:
                // every other candidate opens a fresh one, exactly as the argv
                // path's `session_anchor` filter leaves it holding no `--resume`.
                // `DialogueResume` then answers for the mechanism — a shape with
                // no resume request has no continuation to build, which is the
                // pairing the command layer already refused before spawning.
                resume: self
                    .resume
                    .as_ref()
                    .filter(|resume| resume.anchor.as_str() == harness_id)
                    .and_then(|resume| DialogueResume::new(shape, resume.token.clone())),
                // The harness's own posture for this mode, not the spectrum's:
                // goose and copilot share one ACP shape and do not share a
                // mapping, and a driven turn must answer with what the same mode
                // gives without `--control`. Read off the candidate that is
                // SERVING, so a chain holding both answers as whichever is live.
                posture: spec
                    .mode(self.mode)
                    .map_or(ApprovalPosture::of(self.mode), |declared| declared.posture),
                shell_environment_policy: pooled.as_ref().map(|pooled| pooled.policy().clone()),
            },
        )
        .map(|dialogue| {
            if self.hook_trust.get(index).copied().unwrap_or(false) {
                dialogue.trusting_hooks()
            } else {
                dialogue
            }
        })
        .map(
            |dialogue| match self.codex_sandboxes.get(index).cloned().flatten() {
                Some(sandbox) => dialogue.in_codex_sandbox(sandbox),
                None => dialogue,
            },
        );
        // One arm per mechanism family, chosen from the shape right here: a
        // conversation binds as itself and carries its own protocol, so nothing
        // downstream is handed a shape that could contradict it.
        self.handle.bind(match dialogue {
            Some(dialogue) => control_io::Binding::Dialogue(Box::new(dialogue)),
            None => match HttpShape::of(shape) {
                Some(http) => control_io::Binding::PooledServer(http),
                None => control_io::Binding::Stdin,
            },
        });
        pooled
    }

    /// End the serving candidate's turns: the shared app-server lease its
    /// retries held, if any, is released here, once, so the next candidate —
    /// whose server may be keyed differently — leases its own.
    fn end_candidate(&self) {
        self.held_server.release();
    }

    fn prompt(&self, index: usize) -> String {
        self.prompts
            .get(index)
            .cloned()
            .flatten()
            .unwrap_or_default()
    }
}

/// What [`drive_plan_sequentially`] produced; `fallback` is `Some` only in fallback mode.
struct StreamedPlan {
    results: Vec<RunResult>,
    fallback: Option<FallbackReport>,
    history: Vec<BegunHistory>,
}

/// Drive the plan one candidate at a time, publishing each one's normalized
/// events to `sink` as they arrive. In fallback mode a candidate is one plan
/// entry — a harness, or a (harness, model) pair when a model list is the chain.
///
/// Two callers want this rather than the parallel driver, and only one of them
/// is `--stream`: a controlled fallback chain needs the sequential order too,
/// because control drives one live turn. There `sink` is `None` (the caller
/// asked for a buffered report), so the live half is history alone — which is
/// why the name is the ordering, not the protocol.
///
/// Publishing a candidate before the chain has settled is safe: one that
/// published a tool event has it in its result too (the report's events are the
/// published ones), which is [`fallback::RunWork::Done`] — so it cannot then
/// fall through. A candidate that does fall through published at most text and
/// `files_changed` events, under its own identity.
// llmlint: ignore[suppressions_justified] The allow is justified here: every parameter is one already-resolved input of the streamed chain — the plan and its jobs, the two mode flags the chain reads, and the four side channels (history, attribution, control, sink/cancel) — assembled by the single caller from four different places, so a struct would move the list one call up rather than shorten it.
#[allow(clippy::too_many_arguments)]
fn drive_plan_sequentially(
    plan: Vec<Plan>,
    jobs: &[Job],
    fallback_mode: bool,
    multi_model: bool,
    history_writer: Option<&HistoryWriter>,
    unit_ids: &[HarnessIdentity],
    default_prompt: &str,
    controlled: Option<&ControlledRun<'_>>,
    reindexes: &mut [Option<CodexReindex>],
    sink: &mut Option<&mut dyn EventSink>,
    spawn: SpawnControls<'_>,
    server_overloaded_max_retries: u32,
    sealed: Option<&SealedRun>,
    session: Option<&str>,
    watch: Option<&ChangeWatch>,
    streams: bool,
) -> StreamedPlan {
    let mut results: Vec<RunResult> = Vec::new();
    let mut history: Vec<BegunHistory> = Vec::new();
    let mut fallback_report = FallbackReport {
        ran: None,
        fell_through: Vec::new(),
        stopped_without_work: false,
    };
    for (index, entry) in plan.into_iter().enumerate() {
        // Begun as the chain reaches it — an already-resolved row too, since
        // it closes as its own record (see `begin_each_plan_entry`).
        let run_id = history_writer.map(|writer| {
            writer
                .try_begin_harness_run(&unit_ids[index], entry.prompt(default_prompt))
                .unwrap_or_else(|_| {
                    spawn.cancel.cancel();
                    writer.begin_run()
                })
        });
        let mut stop_at_opening = false;
        if let Some((writer, run_id)) = history_writer.zip(run_id) {
            if sink.as_mut().is_some_and(|sink| {
                sink.run_began(&writer.run_begun(&unit_ids[index], run_id)) == SinkStep::Stop
            }) {
                stop_at_opening = true;
                spawn.cancel.cancel();
            }
        }
        announce_reindex(
            &mut reindexes[index],
            &entry,
            &unit_ids[index],
            sink,
            spawn.cancel,
        );
        let streamed = match entry {
            Plan::Ready(result) => StreamedHarness {
                result: *result,
                persisted_event_indexes: BTreeSet::new(),
            },
            Plan::Pending {
                spec,
                bin,
                output_format,
                job_index,
                prompt,
                model,
            } => {
                let mut job = jobs[job_index].clone();
                attribute_job(&mut job, session, run_id);
                let unit = StreamedUnit {
                    job: &job,
                    spec,
                    bin: &bin,
                    output_format,
                    prompt,
                    model,
                    harness_id: unit_ids[index].as_str(),
                };
                let mut turn = TurnEvents::new(
                    history_writer.zip(run_id),
                    unit.harness_id,
                    watch
                        .filter(|_| !crate::io::cancel::cancellation_requested(spawn.cancel))
                        .map(|watch| watch.start(&job)),
                    streams,
                );
                let run_candidate = |turn: &mut TurnEvents<'_>, sink: &mut _| {
                    if crate::io::cancel::cancellation_requested(spawn.cancel) {
                        return cancelled_streamed_harness(unit.clone());
                    }
                    match controlled {
                        // Every candidate, not just one chosen up front: the channel
                        // binds to whichever is serving and releases when its turn
                        // ends, so a chain that falls through carries control with
                        // it instead of leaving the rest of the run unaddressable.
                        Some(chain) => drive_controlled_candidate(
                            unit.clone(),
                            chain,
                            index,
                            turn,
                            sink,
                            spawn,
                        ),
                        None => stream_one_harness(unit.clone(), turn, None, sink, spawn),
                    }
                };
                let mut result = run_candidate(&mut turn, sink);
                for retry in 0..server_overloaded_max_retries {
                    if result.failure_kind != Some(signals::FailureKind::ServerOverloaded)
                        || fallback::RunWork::from_result(&result) != fallback::RunWork::None
                    {
                        break;
                    }
                    server_overloaded_backoff(retry + 1);
                    result = run_candidate(&mut turn, sink);
                }
                if let Some(chain) = controlled {
                    chain.end_candidate();
                }
                let persisted_event_indexes = turn.close(&mut result, sink);
                StreamedHarness {
                    result,
                    persisted_event_indexes,
                }
            }
        };
        let StreamedHarness {
            mut result,
            persisted_event_indexes,
        } = streamed;
        refuse_contradicted_billing(&mut result, sealed);
        refuse_unavailable_sandbox(&mut result, sealed);
        let keep_going = fallback_step(&result, multi_model, &mut fallback_report);
        results.push(result);
        history.push(BegunHistory {
            run_id,
            persisted_event_indexes,
        });
        if stop_at_opening || !fallback_mode || !keep_going {
            break;
        }
    }
    StreamedPlan {
        results,
        fallback: fallback_mode.then_some(fallback_report),
        history,
    }
}

/// Run one candidate of a controlled run with the channel bound to **its**
/// mechanism, and release it the moment that candidate's turn ends.
///
/// This is where a chain stops reasoning over the candidate set and starts
/// reasoning over the candidate that is serving. The mechanism is read off
/// `unit.spec`, not off the selection, so a chain whose candidates control
/// differently serves each one over its own — one at a time, which is the only
/// way a chain ever runs them. Between two candidates nothing is bound at all,
/// so an interrupt that arrives across a fall-through is `no_active_turn` rather
/// than a frame written at a mechanism nobody is on.
fn drive_controlled_candidate(
    unit: StreamedUnit<'_>,
    chain: &ControlledRun<'_>,
    index: usize,
    turn: &mut TurnEvents<'_>,
    sink: &mut Option<&mut dyn EventSink>,
    spawn: SpawnControls<'_>,
) -> RunResult {
    let spec = unit.spec;
    // A chain's candidate with no control surface runs as it would without
    // `--control`: nothing is bound, so an interrupt while it serves finds no
    // active turn.
    let Some(shape) = spec.control else {
        let line = format!(
            "oneharness: `{}` has no out-of-band turn control; this candidate ran without it",
            unit.harness_id
        );
        eprintln!("{line}");
        let mut result = stream_one_harness(unit, turn, None, sink, spawn);
        // The result says so in its own stderr, after what the harness wrote.
        if !result.stderr.is_empty() && !result.stderr.ends_with('\n') {
            result.stderr.push('\n');
        }
        result.stderr.push_str(&line);
        result.stderr.push('\n');
        return result;
    };
    let prompt = chain.prompt(index);
    // A server-submitted candidate never spawns the harness CLI at all, so it
    // takes its own execution model here rather than the job the plan built for
    // it. Nothing about that is shared with the candidate beside it in the
    // chain — which is exactly why the mechanism is bound per candidate.
    if let Some(http) = HttpShape::of(shape) {
        return http_controlled_result(
            http,
            chain.handle,
            HttpCandidate {
                spec,
                bin: unit.bin.to_string(),
                output_format: unit.output_format,
                result_prompt: unit.prompt,
                model: unit.model,
                timeout: unit.job.timeout,
            },
            &prompt,
            &chain.cwd,
            chain.mode,
        );
    }
    let pooled = chain.bind(
        shape,
        spec,
        unit.harness_id,
        unit.model.as_deref(),
        &prompt,
        index,
        unit.job,
    );
    let mut result = stream_one_harness(
        unit,
        turn,
        Some(&runner::ControlledInput {
            handle: chain.handle,
            prompt,
            app_server: pooled.as_ref(),
        }),
        sink,
        spawn,
    );
    // Read off the conversation before it is released: the session id and the
    // answer a driven turn produced are knowable only from its protocol frames,
    // and the next candidate's binding replaces them.
    apply_dialogue_signals(&mut result, chain.handle);
    chain.handle.release();
    result
}

/// One harness's finished streaming run. The events *outside*
/// `persisted_event_indexes` are still owed to history by the closing record.
struct StreamedHarness {
    result: RunResult,
    persisted_event_indexes: BTreeSet<usize>,
}

/// One plan entry, resolved, as the streaming driver needs it.
#[derive(Clone)]
struct StreamedUnit<'a> {
    job: &'a Job,
    spec: &'static HarnessSpec,
    bin: &'a str,
    output_format: OutputFormat,
    /// The per-result prompt on a batch run; `None` otherwise.
    prompt: Option<String>,
    /// The model this unit ran with; `None` when the harness used its own.
    model: Option<String>,
    /// The variant-qualified selector this entry was planned from — the axis a
    /// streamed event is attributed to, since a model fan-out repeats a harness.
    harness_id: &'a str,
}

fn cancelled_streamed_harness(unit: StreamedUnit<'_>) -> RunResult {
    let capture = runner::unstarted_capture(unit.job);
    executed_result(
        unit.spec,
        unit.bin.to_string(),
        unit.job.argv.clone(),
        unit.output_format,
        &capture,
        None,
        0,
        unit.prompt,
        unit.model,
    )
}

/// Notices what each turn of a run changes on disk, for the run's history.
struct ChangeWatch {
    /// What this process writes for itself while a turn runs.
    own_files: Vec<PathBuf>,
    sealed: Option<file_changes_io::SealedArea>,
    budget: std::sync::Arc<file_changes_io::SessionBudget>,
}

impl ChangeWatch {
    fn new(writer: &HistoryWriter, sealed: Option<&SealedRun>) -> Self {
        Self {
            own_files: writer.written_paths(),
            sealed: sealed.map(|sealed| file_changes_io::SealedArea {
                live: sealed.live.path().to_path_buf(),
                own: sealed.live.own_dirs(),
            }),
            budget: std::sync::Arc::default(),
        }
    }

    /// Start watching the working directory of the turn `job` is about to take.
    fn start(&self, job: &Job) -> file_changes_io::Capture {
        self.start_in(job.cwd.as_deref().unwrap_or(Path::new(".")), &job.env)
    }

    fn start_in(&self, cwd: &Path, agent_env: &[(String, String)]) -> file_changes_io::Capture {
        file_changes_io::Capture::start(file_changes_io::CapturePlan {
            cwd: cwd.to_path_buf(),
            own_files: self.own_files.clone(),
            sealed: self.sealed.clone(),
            redactor: std::sync::Arc::new(file_changes_io::redactor(agent_env)),
            budget: std::sync::Arc::clone(&self.budget),
        })
    }
}

/// The turns of jobs that run together, each watched from its first spawn to
/// its last exit.
struct WatchedJobs<'a> {
    watch: &'a ChangeWatch,
    running: std::sync::Mutex<BTreeMap<usize, file_changes_io::Capture>>,
    found: std::sync::Mutex<BTreeMap<usize, Vec<WindowChange>>>,
}

impl<'a> WatchedJobs<'a> {
    fn new(watch: &'a ChangeWatch) -> Self {
        Self {
            watch,
            running: std::sync::Mutex::default(),
            found: std::sync::Mutex::default(),
        }
    }

    /// What the job at `index` changed, once it has ended.
    fn take(&self, index: usize) -> Vec<WindowChange> {
        locked(&self.found).remove(&index).unwrap_or_default()
    }
}

/// A subset of [`WatchedJobs`], as one call to the runner numbers its own jobs.
struct WatchedWave<'a> {
    jobs: &'a WatchedJobs<'a>,
    /// Each of the call's jobs' index among all of them.
    indexes: &'a [usize],
}

impl runner::TurnWatch for WatchedWave<'_> {
    fn starting(&self, index: usize, job: &Job) {
        let capture = self.jobs.watch.start(job);
        locked(&self.jobs.running).insert(self.indexes[index], capture);
    }

    fn ended(&self, index: usize) {
        let index = self.indexes[index];
        let capture = locked(&self.jobs.running).remove(&index);
        // Waited for with no lock held: the other jobs' turns go on.
        if let Some(capture) = capture {
            let found = capture.finish();
            locked(&self.jobs.found).insert(index, found);
        }
    }
}

fn locked<T>(mutex: &std::sync::Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Add the changes a turn that did not stream made to its result, numbered
/// after its other events. `events_source` says where a harness's own trace came
/// from, so changes alone leave it null.
fn add_file_changes(result: &mut RunResult, changes: Vec<WindowChange>) {
    if changes.is_empty() {
        return;
    }
    let events = result.events.get_or_insert_with(Vec::new);
    let first = events.last().map_or(0, |event| event.index + 1);
    events.extend(
        changes
            .into_iter()
            .zip(first..)
            .map(|(change, index)| change.into_event(index)),
    );
}

/// One turn's events as they are read, numbered once: what a streaming consumer
/// and the history see live is what the turn's result reports.
struct TurnEvents<'a> {
    history: Option<(&'a HistoryWriter, crate::domain::history::HistoryId)>,
    harness_id: &'a str,
    changes: Option<file_changes_io::Capture>,
    /// Whether the run streams, so its tool calls divide the turn's changes. A
    /// run that does not gives them as one event, whichever way it is driven.
    streams: bool,
    stream: events::EventStream,
    recorded: Vec<ActionEvent>,
    persisted: BTreeSet<usize>,
    /// A digest of every line read live, in order: what the harness wrote
    /// beyond them is read from its captured output once it has ended.
    lines: std::collections::VecDeque<u64>,
    /// The consumer closed the stream.
    stopped: bool,
}

impl<'a> TurnEvents<'a> {
    fn new(
        history: Option<(&'a HistoryWriter, crate::domain::history::HistoryId)>,
        harness_id: &'a str,
        changes: Option<file_changes_io::Capture>,
        streams: bool,
    ) -> Self {
        Self {
            history,
            harness_id,
            changes,
            streams,
            stream: events::EventStream::default(),
            recorded: Vec::new(),
            persisted: BTreeSet::new(),
            lines: std::collections::VecDeque::new(),
            stopped: false,
        }
    }

    /// Read one line as the harness writes it. An open item (a codex call's
    /// `item.started`) yields nothing until the record that completes it.
    fn line(&mut self, line: &str, sink: &mut Option<&mut dyn EventSink>) -> runner::StreamStep {
        self.lines.push_back(digest(line));
        if self.file_changes(sink) == runner::StreamStep::Stop {
            return runner::StreamStep::Stop;
        }
        let Ok(value) = serde_json::from_str::<serde_json::Value>(line) else {
            return runner::StreamStep::Continue;
        };
        for event in self.stream.push(&value) {
            if self.deliver(event, sink) == runner::StreamStep::Stop {
                return runner::StreamStep::Stop;
            }
        }
        if let Some(changes) = self.changes.as_ref().filter(|_| self.streams) {
            changes.line(&value);
        }
        runner::StreamStep::Continue
    }

    /// Deliver the changes found on disk since the last call.
    fn file_changes(&mut self, sink: &mut Option<&mut dyn EventSink>) -> runner::StreamStep {
        let found = self
            .changes
            .as_ref()
            .map(file_changes_io::Capture::found)
            .unwrap_or_default();
        self.deliver_changes(found, sink)
    }

    fn deliver_changes(
        &mut self,
        changes: Vec<WindowChange>,
        sink: &mut Option<&mut dyn EventSink>,
    ) -> runner::StreamStep {
        for change in changes {
            let event = self.stream.insert(change);
            if self.deliver(event, sink) == runner::StreamStep::Stop {
                return runner::StreamStep::Stop;
            }
        }
        runner::StreamStep::Continue
    }

    /// Persist and publish one numbered event.
    fn deliver(
        &mut self,
        event: ActionEvent,
        sink: &mut Option<&mut dyn EventSink>,
    ) -> runner::StreamStep {
        let harness_id = self.harness_id;
        if let Some((writer, run_id)) = self.history {
            match writer.append_event_tracked(run_id, harness_id, event.clone()) {
                Ok(outcome) => {
                    self.persisted.insert(event.index);
                    if let Some(err) = outcome.index_error {
                        eprintln!(
                            "oneharness: warning: could not index history event for `{harness_id}`: {err}"
                        );
                    }
                }
                Err(err) => {
                    eprintln!(
                        "oneharness: warning: could not write history event for `{harness_id}`: {err}"
                    );
                }
            }
        }
        // A sink that cannot take the event (the CLI's stdout pipe broke: the
        // consumer short-circuited and left) is the stop signal — stop reading
        // and tear the child down.
        if !self.stopped {
            if let Some(sink) = sink.as_mut() {
                self.stopped = sink.event(harness_id, &event) == SinkStep::Stop;
            }
        }
        self.recorded.push(event);
        if self.stopped {
            runner::StreamStep::Stop
        } else {
            runner::StreamStep::Continue
        }
    }

    /// The turn's events so far as its result reports them: the ones delivered,
    /// then those in output the live reading never saw (written as the harness
    /// was stopped, or readable only as one whole document), then the calls that
    /// never finished. The added ones still owe their history line.
    fn reading(
        &mut self,
        capture: &Capture,
        format: OutputFormat,
    ) -> Option<events::EventsReading> {
        let mut delivered = std::mem::take(&mut self.lines);
        for line in capture.stdout.lines() {
            if delivered.front() == Some(&digest(line)) {
                delivered.pop_front();
            } else if let Ok(value) = serde_json::from_str::<serde_json::Value>(line) {
                self.recorded.extend(self.stream.push(&value));
            }
        }
        if self.stream.recognizer().is_none() {
            for value in events::json_candidates(&capture.stdout) {
                self.recorded.extend(self.stream.push(&value));
            }
        }
        self.recorded.extend(self.stream.finish());
        let recognizer = self.stream.recognizer()?;
        Some(events::EventsReading {
            source: format!("{}:{recognizer}", events::format_prefix(format)),
            events: self.recorded.clone(),
        })
    }

    /// End the turn: take what the last snapshot found, and complete `result`
    /// with it. Returns the indexes of the events history already holds.
    fn close(
        mut self,
        result: &mut RunResult,
        sink: &mut Option<&mut dyn EventSink>,
    ) -> BTreeSet<usize> {
        let reported = self.recorded.len();
        if let Some(changes) = self.changes.take() {
            let found = changes.finish();
            // A consumer that has left still leaves the change to history.
            let _ = self.deliver_changes(found, sink);
        }
        match &mut result.events {
            Some(events) => events.extend(self.recorded.drain(reported..)),
            // No trace was read, which the result keeps saying by its null
            // `events_source`; what changed on disk was still seen.
            None => {
                self.recorded
                    .retain(|event| event.kind == crate::domain::file_changes::KIND);
                result.events = (!self.recorded.is_empty()).then_some(self.recorded);
            }
        }
        self.persisted
    }
}

fn digest(line: &str) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    line.trim_end_matches(['\n', '\r']).hash(&mut hasher);
    hasher.finish()
}

/// Run one harness with streaming: feed each stdout line through the event
/// extractor as it arrives, publish any new normalized events to `sink`, then
/// return the same [`RunResult`] a batch run would produce (from the accumulated
/// output). A sink that answers [`SinkStep::Stop`] (the consumer closed the
/// stream — short-circuiting on what it saw) tells the runner to stop and tear
/// the child down. `schema` is always `None` here (`--stream` and `--schema` are
/// mutually exclusive, enforced up front).
fn stream_one_harness(
    unit: StreamedUnit<'_>,
    turn: &mut TurnEvents<'_>,
    controlled: Option<&runner::ControlledInput>,
    sink: &mut Option<&mut dyn EventSink>,
    spawn: SpawnControls<'_>,
) -> RunResult {
    let live = std::cell::RefCell::new((&mut *turn, sink));
    let capture = runner::run_job_streaming_attended(
        unit.job,
        controlled,
        spawn,
        |line| {
            let (turn, sink) = &mut *live.borrow_mut();
            turn.line(line, sink)
        },
        &|| {
            let (turn, sink) = &mut *live.borrow_mut();
            turn.file_changes(sink)
        },
    );
    let reading = turn.reading(&capture, unit.output_format);
    result_with_events(
        unit.spec,
        unit.bin.to_string(),
        unit.job.argv.clone(),
        unit.output_format,
        &capture,
        None,
        1,
        unit.prompt,
        unit.model,
        reading,
    )
}

/// Validate a `--control` request and return the mechanism the channel *starts*
/// on — the first candidate's — or `None` when the flag was not passed (which
/// must change nothing at all: no socket, no extra process, and a byte-identical
/// argv).
///
/// `Some` means "this run is controlled", not "this run is on one mechanism". A
/// fallback chain binds each candidate's own as it takes the turn, so the value
/// here is only what the report names until the first one does.
///
/// Every check here is a *loud usage error* before anything spawns, because the
/// failure this feature must never have is a supervisor being told the lever
/// exists when it does not. In order: a caller-owned handle to address the run
/// by (oneharness never infers one — an unaddressable run is the whole reason
/// `--session` is required), one prompt and exactly one concurrent turn (one
/// harness in parallel mode, or a sequential fallback chain; a batch or fan-out
/// has no single turn to interrupt), then — for *every* candidate, since every
/// candidate can serve — a *proven* control mechanism, an expressible mode, and
/// an explicit output format compatible with that mechanism, and — last — a
/// platform with unix sockets.
///
/// The approval mode is almost never among them: `--control` no longer derives
/// a posture for the wire, so whatever a harness supports uncontrolled it
/// supports controlled, and an unsupported mode is `validate_modes`' refusal —
/// the same one an ordinary run gets. The one exception is a mode delivered
/// through the harness's own environment on a server-submitted turn; see below.
#[allow(clippy::fn_params_excessive_bools, clippy::too_many_arguments)] // llmlint: ignore[suppressions_justified] The parameters ARE the list of independently-resolved run properties the control rules must check, each decided separately by the caller; folding them into a struct used at this single call site would hide the list rather than shorten it.
fn validate_control(
    args: &RunRequest,
    specs: &[&'static HarnessSpec],
    explicit_format: Option<OutputFormat>,
    schema: bool,
    batch_run: bool,
    multi_model: bool,
    run_mode: RunMode,
    stream: bool,
    mode: PermissionMode,
    replace_system: bool,
) -> Result<Option<ControlShape>, OneharnessError> {
    if !args.control {
        return Ok(None);
    }
    if args.session.is_none() {
        return Err(OneharnessError::ControlNeedsSession);
    }
    // A batch fans one harness over N prompts, so there is no single live turn
    // to address. `--session` refuses a batch too, but say it in the control
    // vocabulary rather than leaving a supervisor to infer it.
    if batch_run {
        return Err(OneharnessError::ControlBatch);
    }
    // A model fan-out multiplies the run into several (harness, model) units,
    // and the controlled path drives exactly one live turn. `--session` refuses
    // a fan-out too, but a supervisor who passed `--control` needs to be told
    // which control rule they broke.
    if multi_model {
        return Err(OneharnessError::MultiModelConflict {
            with: "--control",
            why: "control drives one live turn, and a fan-out has no single turn to interrupt",
        });
    }
    // The validate/retry loop re-prompts, which is a second turn — and the
    // control channel owns the one open stdin. Refuse rather than silently
    // running with retries disabled.
    if schema {
        return Err(OneharnessError::ControlSchema);
    }
    // An image is a fact about the request too, so it is refused here, ahead
    // of the platform check below, and reads the same on every machine.
    if !args.images.is_empty() {
        return Err(OneharnessError::ImagesConflict {
            conflict: "--control",
            reason: "a controlled turn's prompt is a protocol message that carries no image"
                .to_string(),
        });
    }
    // Parallel selection starts every harness together, while fallback starts
    // candidates one at a time. Control needs the former to name one harness;
    // the latter is already one live turn, and the channel binds to whichever
    // candidate is serving it.
    if specs.len() != 1 && run_mode != RunMode::Fallback {
        return Err(OneharnessError::ControlSingleHarness {
            selected: specs
                .iter()
                .map(|spec| spec.id)
                .collect::<Vec<_>>()
                .join(", "),
        });
    }
    // Every candidate is checked, because every candidate can serve: a chain
    // reaches candidate N+1 only when candidate N has finished, so which one
    // holds the channel is decided while the chain runs, not here.
    //
    // What is decided here is only what would be true of a candidate WHATEVER it
    // ends up doing — it declares no control surface at all, it cannot express
    // this mode, its mechanism pins a format the caller pinned differently. Each
    // is a property of the request, so each is a loud usage error before
    // anything spawns; a supervisor told the lever exists must never find that
    // the candidate serving them has none.
    //
    // What is NOT decided here is which mechanism the channel speaks. That is
    // the serving candidate's, bound as it takes the turn and released when the
    // turn ends (`ControlHandle::bind`), so a chain whose candidates control
    // differently is a chain of differing mechanisms served one at a time —
    // never two at once, and never one harness's mechanism bound to another's
    // turn.
    // A fallback chain may hold a candidate with no control surface: when it
    // is the one serving, it runs without turn control and an interrupt finds
    // no active turn (its own stderr line says so); every candidate with one
    // keeps it. A run with no candidate that has one has no lever at all.
    let chain = run_mode == RunMode::Fallback && specs.len() > 1;
    if let Some(spec) = specs
        .iter()
        .find(|spec| spec.control.is_none())
        .filter(|_| !chain || specs.iter().all(|spec| spec.control.is_none()))
    {
        return Err(OneharnessError::ControlUnsupported {
            id: spec.id.to_string(),
            supported: control_capable_ids(),
        });
    }
    for spec in specs {
        let Some(shape) = spec.control else {
            continue;
        };
        // Almost no mode is refused here. Where the mode's policy travels on the
        // controlled launch itself — copilot's permission flags beside `--acp`,
        // Claude Code's ordinary `-p` argv — a controlled run is under exactly
        // the policy `spec.modes` declares, and an unexpressible mode is
        // `validate_modes`' refusal, the same one an ordinary run gets.
        //
        // The exception is a mode whose policy is the harness's OWN environment
        // on a turn submitted to a pooled server (opencode's `edit`, carried in
        // `OPENCODE_CONFIG_CONTENT`). That environment belongs to the server
        // process, not to the turn, and handing it over there was reverted: it
        // made the mode a component of the pool key and gave a controlled
        // `--mode default` turn a policy it never ended under (see the known gap
        // recorded in `control_mode_parity`). Delivering nothing would run the
        // turn under whatever policy the server was started with, which is the
        // silent reshaping `--control` must never do.
        if shape.needs_pooled_server()
            && spec
                .mode(mode)
                .is_some_and(|declared| !declared.env.is_empty())
        {
            return Err(OneharnessError::ControlModeUnsupported {
                id: spec.id.to_string(),
                mode: mode.as_str(),
            });
        }
        // A server-submitted turn never spawns the harness CLI, so there is no
        // stdout to publish line by line. Refusing is what keeps `--stream` from
        // silently selecting the ordinary run — whose interrupt does NOT reach
        // the turn, which is the whole reason this mechanism exists. Refused for
        // ANY candidate that declares one, not just the first: `--stream` is a
        // promise about this run's stdout made before a candidate is chosen, and
        // discovering mid-chain that the serving one cannot keep it is the
        // silent downgrade the flag exists to prevent.
        if stream && HttpShape::of(shape).is_some() {
            return Err(OneharnessError::ControlStreamUnsupported {
                id: spec.id.to_string(),
            });
        }
        if let (Some(required), Some(explicit)) = (shape.required_format(), explicit_format) {
            if required != explicit {
                return Err(OneharnessError::ControlOutputFormat {
                    id: spec.id.to_string(),
                    required: required.as_str().to_string(),
                    selected: explicit.as_str().to_string(),
                });
            }
        }
    }
    // A launch-time replacing knob on a controlled turn is a request fact too,
    // so it is refused after each candidate's control surface (qwen has none,
    // and says so first) and ahead of the platform check below.
    validate_replace_system(replace_system, specs)?;
    let shape = specs
        .iter()
        .find_map(|spec| spec.control)
        .expect("a selection always has at least one harness that declares control here");
    // Last, and only for a run that would actually open one. Every check above
    // states something about the REQUEST — this harness has no control surface,
    // this mode is not expressible, this format is incompatible — and each is
    // true on every platform, so answering with the platform first would hand a
    // supervisor the one reason that disappears when they change machines while
    // hiding the one that does not.
    //
    // A dry run is exempt outright: `--print-command` opens no socket and spawns
    // nothing (the listener is bound only when it is absent), and the argv it
    // answers with — the control-stream flags, or the server a submitted turn
    // would be launched against — is a platform-independent fact. The report
    // still carries a null `control` block, so nothing claims a channel exists.
    if !args.print_command && !control_io::supported() {
        return Err(OneharnessError::ControlPlatform);
    }
    Ok(Some(shape))
}

/// Drive one turn on a pooled control server over HTTP, and shape it into the
/// ordinary result envelope.
///
/// This is the third execution model: nothing about the harness's own CLI run
/// is involved, because its interrupt does not reach one (live-REFUTED for both
/// harnesses). The recorded `command` is therefore the SERVER's launch argv —
/// what oneharness actually ran — rather than a headless invocation that never
/// happened.
///
/// Every failure here is a result, never a panic: a server that will not start
/// or a route that refuses is `spawn_error`/`nonzero` with the reason in
/// `error`, exactly like a harness that could not be spawned.
#[allow(clippy::too_many_arguments)] // llmlint: ignore[suppressions_justified] Each argument is one input of the server-driven run, read at its single call site; a struct would only move the list.
fn run_http_controlled(
    shape: HttpShape,
    handle: &control_io::ControlHandle,
    plan: Vec<Plan>,
    prompt: &str,
    cwd: &control::AbsolutePath,
    mode: PermissionMode,
    timeout: Duration,
    watch: Option<&ChangeWatch>,
) -> Vec<RunResult> {
    plan.into_iter()
        .map(|entry| match entry {
            Plan::Ready(result) => *result,
            Plan::Pending {
                spec,
                bin,
                output_format,
                prompt: result_prompt,
                model,
                ..
            } => {
                // The server runs in this process's own environment.
                let watched = watch.map(|watch| watch.start_in(cwd.as_path(), &[]));
                let mut result = http_controlled_result(
                    shape,
                    handle,
                    HttpCandidate {
                        spec,
                        bin,
                        output_format,
                        result_prompt,
                        model,
                        timeout,
                    },
                    prompt,
                    cwd,
                    mode,
                );
                if let Some(watched) = watched {
                    add_file_changes(&mut result, watched.finish());
                }
                result
            }
        })
        .collect()
}

/// One plan entry, as the server-submitted execution model needs it.
///
/// Its own type because this model shares nothing with the CLI job the plan also
/// built for the entry: the argv is never spawned, and the `command` the result
/// records is the SERVER's launch instead.
struct HttpCandidate {
    spec: &'static HarnessSpec,
    bin: String,
    output_format: OutputFormat,
    /// The per-result prompt on a batch run; `None` otherwise.
    result_prompt: Option<String>,
    model: Option<String>,
    timeout: Duration,
}

/// Submit one candidate's turn to its pooled control server and shape the answer
/// into the ordinary result envelope.
///
/// Shared by the single-turn HTTP driver and the sequential chain driver, so a
/// server-submitted candidate reached through a fallback chain is exactly the
/// turn it is on its own — the same lease, the same session, the same recorded
/// server argv.
fn http_controlled_result(
    shape: HttpShape,
    handle: &control_io::ControlHandle,
    candidate: HttpCandidate,
    prompt: &str,
    cwd: &control::AbsolutePath,
    mode: PermissionMode,
) -> RunResult {
    let HttpCandidate {
        spec,
        bin,
        output_format,
        result_prompt,
        model,
        timeout,
    } = candidate;
    let outcome = drive_http_turn(
        shape,
        handle,
        spec,
        &bin,
        prompt,
        cwd,
        mode,
        timeout,
        model.as_deref(),
    );
    let (command, capture, session_id) = match outcome {
        Ok((command, outcome, session_id)) => (command, outcome, Some(session_id)),
        Err(err) => (vec![bin.clone()], http_turn::TurnOutcome::failed(err), None),
    };
    let mut result = executed_result(
        spec,
        bin,
        command,
        output_format,
        &capture.to_capture(),
        None,
        1,
        result_prompt,
        model,
    );
    // The turn's own signals: the server's session id, and the text the event
    // stream carried. Both `None` rather than guessed when the turn produced
    // neither.
    result.session_id = session_id;
    if let Some(text) = capture.text() {
        result.text = Some(text.to_string());
        result.text_source = Some(format!("http:{}", shape.shape().as_str()));
    }
    result
}

/// Bring up the harness's control server (reusing a pooled one where a live
/// dispatch already has it), open a session on it, and run the turn.
#[allow(clippy::too_many_arguments)] // llmlint: ignore[suppressions_justified] Every parameter is one input the server bring-up genuinely needs — harness identity, address, prompt, and posture — and grouping them into a struct used at one call site would hide the list rather than shorten it.
fn drive_http_turn(
    shape: HttpShape,
    handle: &control_io::ControlHandle,
    spec: &'static HarnessSpec,
    bin: &str,
    prompt: &str,
    cwd: &control::AbsolutePath,
    mode: PermissionMode,
    timeout: Duration,
    model: Option<&str>,
) -> Result<(Vec<String>, http_turn::TurnOutcome, String), String> {
    // Parsed before anything is brought up: a model this protocol cannot name
    // is refused rather than dropped, because dropping it runs the turn on
    // whatever the server picks — which is how a controlled opencode turn came
    // to run on a free model that answers 401.
    let session_model = match (shape, model) {
        (HttpShape::Opencode, Some(model)) => Some(http::OpencodeModel::parse(model).ok_or_else(
            || {
                format!(
                    "a controlled `{}` turn names its model to the session it opens, and that route takes a provider and an id: `--model {model}` names no provider. Use the fully-qualified `<provider>/<model>` form (e.g. `anthropic/claude-haiku-4-5`), the same id `opencode run --model` takes",
                    spec.id
                )
            },
        )?),
        // Crush's model is the server's, settled at launch.
        _ => None,
    };
    let server = spec.server.ok_or_else(|| {
        format!(
            "`{}` declares HTTP control but no server to run it",
            spec.id
        )
    })?;
    let root = server_pool::resolve_root(None)
        .ok_or_else(|| "no state directory to keep the control-server pool in".to_string())?;
    // The harness's own mapping for this mode. Resolved here rather than from
    // the normalized spectrum, so a controlled turn runs under exactly the
    // policy the same mode gives without `--control`. Support was checked before
    // anything spawned, so an absent one is a bug rather than a user error.
    let mode_spec = spec
        .mode(mode)
        .ok_or_else(|| format!("`{}` cannot express `--mode {}`", spec.id, mode.as_str()))?;
    // The mode's own environment does NOT travel to the server. Handing it over
    // was tried and reverted: it made the approval mode a component of the pool
    // key, and the controlled `--mode default` turn it was meant to prove never
    // ended on opencode across four CI cycles. A mode that can only be delivered
    // that way is refused before anything spawns (`validate_control`), so the
    // server is never launched under a policy other than its own — and the gap
    // is recorded rather than papered over (`control_mode_parity`).
    // Per-turn settings are deliberately not in the key either: they are
    // negotiated on the wire, and keying on them would start a fresh server per
    // dispatch.
    let key_env: Vec<(String, Option<String>)> = server
        .key_env
        .iter()
        .map(|name| ((*name).to_string(), std::env::var(name).ok()))
        .collect();
    let key = control::pool_key(spec.id, &key_env, &[]);
    let (lease, address) = bring_up_server(shape, spec, bin, &root, &key, timeout)?;
    let command = lease.record().argv.as_slice().to_vec();

    let decision = http::permits_action(mode_spec);
    let turn = http_turn::open(
        shape,
        address,
        cwd,
        decision,
        &http_turn::client_id(spec.id),
        session_model.as_ref(),
    )
    .map_err(|err| format!("{err}"))?;
    let session_id = turn.session_id().to_string();

    // Addressable from the socket thread only while the turn is in flight, so
    // an interrupt before or after it is an honest `no_active_turn`. The
    // mechanism is bound here rather than for the run, so a chain that reaches
    // this candidate after falling through a CLI-driven one moves the channel
    // onto the server with it — and releases it again below, leaving the next
    // candidate free to bind its own.
    // Named by the server it is submitted to, so the binding carries no shape
    // that could disagree with the mechanism actually serving.
    handle.bind(control_io::Binding::PooledServer(shape));
    handle.begin_http_turn(turn.clone());
    // The driver asks for a redirection each time a turn ends: an interrupt
    // commits its message to the handle, and this is where the run hands it to a
    // session that has actually gone idle — and tells the handle whether the
    // session took it, which is when that interrupt is answered.
    let outcome = http_turn::drive(&turn, prompt, decision, timeout, handle);
    handle.end_http_turn();
    handle.release();
    // The lease is released here (not at process exit), so a server nobody is
    // using can be reclaimed once its linger expires.
    drop(lease);
    Ok((command, outcome, session_id))
}

/// Lease a running control server for this dispatch: pick a candidate address,
/// have the pool start (or reuse) a server there, and wait until it answers.
///
/// The wait can end two ways, and only one of them is retried. A server that
/// EXITED during bring-up is relaunched once at a *fresh* candidate address,
/// because losing the address is one of the ways a server dies at once: a TCP
/// port is reserved by binding and letting go, so between the reservation and
/// the launch it belongs to whoever asks the kernel next, and the loser dies on
/// `EADDRINUSE`. A server that is merely SILENT is never relaunched — it is
/// still running, and re-rolling a window the caller already bounded would just
/// spend the budget twice.
fn bring_up_server(
    shape: HttpShape,
    spec: &'static HarnessSpec,
    bin: &str,
    root: &std::path::Path,
    key: &control::PoolKey,
    timeout: Duration,
) -> Result<(server_pool::ServerLease, DialAddress), String> {
    // Re-read rather than taken as a parameter: the caller already proved it is
    // there, and this is the one place the launch is assembled.
    let server = spec.server.ok_or_else(|| {
        format!(
            "`{}` declares HTTP control but no server to run it",
            spec.id
        )
    })?;
    let mut attempts_left = SERVER_START_ATTEMPTS;
    loop {
        attempts_left -= 1;
        let candidate = candidate_address(server.transport, root, key)?;
        let plan = server_pool::LaunchPlan::new(bin, &server, &[], candidate, Vec::new())
            .map_err(|err| format!("could not plan the control server launch: {err}"))?;
        let lease = server_pool::acquire(root, key, &plan, server_pool::DEFAULT_LINGER)
            .map_err(|err| format!("could not start the control server: {err}"))?;
        // Narrowed to a dialable address once, here, where the HTTP control path
        // takes hold of the running server: everything downstream is then handed
        // an address it can actually open a socket to.
        let address = DialAddress::try_from(lease.record().address.clone()).map_err(|err| {
            format!(
                "the control server for `{}` cannot be reached over HTTP: {err}",
                spec.id
            )
        })?;
        let record = lease.record().clone();
        // Bounded by the run's own timeout as well as the window, because a
        // server that never comes up must not hold a dispatch past the budget
        // its caller set: a `--timeout 5` run waiting 90s for a bring-up is a
        // hang as far as the caller is concerned.
        let ready_timeout = if timeout.is_zero() {
            SERVER_READY_WINDOW
        } else {
            SERVER_READY_WINDOW.min(timeout)
        };
        match http_turn::await_ready(shape, &address, ready_timeout, &|| record.is_running()) {
            Ok(()) => return Ok((lease, address)),
            Err(not_ready) => {
                // Released before relaunching, so the pool sees the dead entry
                // for what it is and starts a server this dispatch can vouch for.
                drop(lease);
                if attempts_left == 0 || !not_ready.exited() {
                    return Err(not_ready.to_string());
                }
            }
        }
    }
}

/// Where a freshly launched server should listen. A reused one keeps its own
/// address; this is only the candidate the pool uses if it has to start one.
fn candidate_address(
    transport: control::ServerTransport,
    root: &std::path::Path,
    key: &control::PoolKey,
) -> Result<control::ServerAddress, String> {
    match transport {
        control::ServerTransport::Tcp => {
            // Ask the OS for a free port by binding and immediately dropping:
            // the same trick every test harness uses, and the only way to pick
            // one that is not already taken.
            let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).map_err(|err| {
                format!("could not find a free port for the control server: {err}")
            })?;
            let port = listener
                .local_addr()
                .map_err(|err| format!("could not read the chosen control-server port: {err}"))?
                .port();
            control::Port::new(port)
                .map(|port| control::ServerAddress::Tcp { port })
                .map_err(|err| format!("the OS offered no usable port: {err}"))
        }
        control::ServerTransport::UnixSocket => {
            let path = root.join(key.as_str()).join("server.sock");
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent)
                    .map_err(|err| format!("could not prepare the control-server socket: {err}"))?;
            }
            control::AbsolutePath::new(&path)
                .map(|path| control::ServerAddress::UnixSocket { path })
                .map_err(|err| format!("the control-server socket path is unusable: {err}"))
        }
        control::ServerTransport::Stdio => {
            Err("a stdio server is not reached over HTTP".to_string())
        }
    }
}

/// Take the normalized signals a protocol-driven control run produced from the
/// dialogue that produced them.
///
/// A server-backed mechanism's stdout is a JSON-RPC stream, not the harness's
/// ordinary output document, so the generic extractors read nothing from it.
/// The dialogue already parsed the same stream to drive the turn, and is the
/// only thing that knows which frame carried the session id, which carried the
/// answer, and which carried the server's own statement of the model the
/// thread runs under. It leaves each `null` when the turn produced none — a
/// protocol run never fabricates a signal any more than a plain one does.
///
/// A dialogue that ended in a [`DialogueRefusal`] never opened a turn, and the
/// runner's teardown of the server it was talking to is not that server
/// failing — so the refusal is written over the envelope here: a non-`ok`
/// status, the classified kind, and an `error` naming both models. The
/// `exit_code` stays `null`, since the server was torn down rather than exited.
///
/// [`DialogueRefusal`]: crate::domain::dialogue::DialogueRefusal
fn apply_dialogue_signals(result: &mut RunResult, handle: &crate::io::control::ControlHandle) {
    if !handle.drives_turn_over_stdin() {
        return;
    }
    result.session_id = handle.session_id();
    result.observed_model = handle.observed_model();
    if let Some((text, source)) = handle.text() {
        result.text = Some(text);
        result.text_source = Some(source.to_string());
    }
    // The server's own per-turn token accounting, priced exactly as an exec
    // turn's is, and re-read as work evidence since the envelope's was read
    // before the dialogue's signals arrived.
    if let Some((mut usage, source)) = handle.usage() {
        signals::apply_model_price(&mut usage, &result.harness_id, result.model.as_deref());
        result.usage = usage;
        result.usage_source = Some(source.to_string());
        result.refresh_work_evidence();
    }
    // A turn on the shared app-server records the server's launch — what
    // oneharness actually ran — and, when the server went away under the live
    // turn, the retryable kind that says so rather than a turn failure.
    if let Some(command) = handle.app_server_command() {
        result.command = command;
    }
    if handle.app_server_lost() {
        result.status = Status::Nonzero;
        result.exit_code = None;
        result.failure_kind = Some(signals::FailureKind::AppServerLost);
        result.failure_kind_source = Some("pool:codex-app-server".to_string());
        result.work = None;
        return;
    }
    if let Some((refusal, source)) = handle.refusal() {
        // Matched exhaustively on purpose: a new refusal kind is a deliberate
        // answer to which `FailureKind` it publishes as, not an inherited one.
        let kind = match &refusal {
            crate::domain::dialogue::DialogueRefusal::ModelMismatch { .. } => {
                signals::FailureKind::ModelMismatch
            }
        };
        result.status = Status::Nonzero;
        result.exit_code = None;
        result.failure_kind = Some(kind);
        result.failure_kind_source = Some(source.to_string());
        result.error = Some(refusal.error(&result.harness));
        // Re-derived from the envelope just written, exactly as every
        // constructor derives it: a classified refusal publishes no reading.
        result.work =
            crate::domain::report::unclassified_failure(result.status, result.failure_kind)
                .then(|| fallback::RunWork::from_result(result));
    }
}

/// The absolute working directory a controlled turn runs in.
///
/// A server-backed mechanism negotiates the directory on the wire rather than
/// inheriting it from a spawn, and the server may well resolve a relative path
/// against its own cwd rather than the dispatch's — so it is made absolute here,
/// once, from the same `--cwd` an ordinary run would spawn into.
fn control_cwd(args: &RunRequest) -> Result<control::AbsolutePath, OneharnessError> {
    let cwd = args
        .cwd
        .clone()
        .unwrap_or_else(|| PathBuf::from(std::path::Component::CurDir.as_os_str()));
    let absolute = if cwd.is_absolute() {
        cwd
    } else {
        std::env::current_dir()
            .map(|base| base.join(&cwd))
            .unwrap_or(cwd)
    };
    let absolute = std::fs::canonicalize(&absolute).unwrap_or(absolute);
    control::AbsolutePath::new(&absolute).map_err(|message| OneharnessError::ControlSocket {
        path: absolute.display().to_string(),
        source: std::io::Error::new(std::io::ErrorKind::InvalidInput, message),
    })
}

/// The comma-joined ids of every control-capable harness, for the "control
/// capable:" hint on a `--control` capability error.
fn control_capable_ids() -> String {
    let ids: Vec<&str> = harness::all()
        .iter()
        .filter(|spec| spec.control.is_some())
        .map(|spec| spec.id)
        .collect();
    if ids.is_empty() {
        "none".to_string()
    } else {
        ids.join(", ")
    }
}

/// Refuse `--stream` combined with anything it cannot serve: a batch
/// (multi-prompt) run or structured output — each needs the whole output at
/// once, which streaming does not provide — and, in `parallel` mode, more than
/// one harness. A loud usage error before anything spawns.
///
/// A **fallback** chain may list several candidates — harnesses, and each
/// harness's models (the multi-model half is refused in [`validate_multi_model`],
/// which allows it here for the same reason): only the candidate that runs ever
/// publishes (see [`drive_plan_sequentially`]), so there is nothing to interleave.
fn validate_stream(
    stream: bool,
    specs: &[&'static HarnessSpec],
    batch_run: bool,
    has_schema: bool,
    fallback_mode: bool,
) -> Result<(), OneharnessError> {
    if !stream {
        return Ok(());
    }
    if specs.len() > 1 && !fallback_mode {
        return Err(OneharnessError::StreamInvalid(
            "--stream runs a single harness; select exactly one with --harness <id>, or use \
             --run-mode fallback to stream the first candidate that runs (a multi-harness \
             parallel stream would interleave unrelated event streams on one stdout)"
                .to_string(),
        ));
    }
    if batch_run {
        return Err(OneharnessError::StreamInvalid(
            "--stream is incompatible with a batch (multiple prompts): the batch fan-out needs \
             each run's whole output. Stream one prompt at a time instead."
                .to_string(),
        ));
    }
    if has_schema {
        return Err(OneharnessError::StreamInvalid(
            "--stream is incompatible with --schema: structured-output validation and its retry \
             loop need the complete answer, not an incremental stream."
                .to_string(),
        ));
    }
    Ok(())
}

/// Whether this run streams: `--stream` / `--no-stream` (clap-exclusive, so at
/// most one is set) beat the layered `stream` config value, which is off by
/// default.
///
/// The flag wins in both directions on purpose. A consumer that always reads
/// events declares `stream = true` once instead of injecting the flag per
/// invocation, and a single call that needs the buffered report back says
/// `--no-stream` instead of having to unset the config it inherited.
fn resolve_stream(args: &RunRequest, cfg: &crate::domain::config::FileConfig) -> bool {
    args.stream.unwrap_or_else(|| cfg.stream.unwrap_or(false))
}

/// Run `jobs` wave by wave, preserving global order in the returned outcomes.
/// Each wave is a set of job indices run concurrently (up to `max_parallel`),
/// with a barrier between waves — so a `min-tokens` batch's warm-up call fully
/// completes (writing the shared cache prefix) before the readers fan out. The
/// structured-output retry closure is rebound per wave so its local index maps
/// back to the right `job_plans` entry. Every index in `0..jobs.len()` must
/// appear in exactly one wave (guaranteed by `batch::waves` and the single-wave
/// fallback), so every outcome slot is filled exactly once.
#[allow(clippy::too_many_arguments)] // llmlint: ignore[suppressions_justified] Each argument is one input every wave is run with, read at the single call site; a struct would only move the list.
fn run_in_waves(
    jobs: &[Job],
    job_plans: &[HarnessPlan],
    schema: Option<&Schema>,
    retry_limits: RetryLimits,
    max_parallel: usize,
    waves: &[Vec<usize>],
    spawn: SpawnControls<'_>,
    watched: Option<&WatchedJobs<'_>>,
) -> Vec<Outcome> {
    let mut slots: Vec<Option<Outcome>> = (0..jobs.len()).map(|_| None).collect();
    for wave in waves {
        let wave_jobs: Vec<Job> = wave.iter().map(|&i| jobs[i].clone()).collect();
        let watched = watched.map(|jobs| WatchedWave {
            jobs,
            indexes: wave,
        });
        let spawn = watching(spawn, &watched);
        let overload_attempts: Vec<_> = wave.iter().map(|_| AtomicU32::new(0)).collect();
        let schema_attempts: Vec<_> = wave.iter().map(|_| AtomicU32::new(0)).collect();
        let outs = match schema {
            // After each run, first retry a zero-work overload (including its
            // bounded backoff), otherwise validate structured output and, when
            // retries remain, rebuild with a feedback prompt. The runner owns
            // the spawning.
            Some(sch) => runner::run_jobs_supervised(
                &wave_jobs,
                max_parallel,
                spawn,
                |k, _attempt, capture| {
                    let overload_attempt = overload_attempts[k].load(Ordering::Relaxed) + 1;
                    if let Some(next) = server_overloaded_retry_after_backoff(
                        &job_plans[wave[k]],
                        overload_attempt,
                        retry_limits.server_overloaded,
                        capture,
                        Some(sch),
                    ) {
                        overload_attempts[k].fetch_add(1, Ordering::Relaxed);
                        return Some(next);
                    }
                    if is_server_overloaded_without_work(&job_plans[wave[k]], capture) {
                        return None;
                    }
                    let schema_attempt = schema_attempts[k].load(Ordering::Relaxed) + 1;
                    let next = retry_decision(
                        &job_plans[wave[k]],
                        sch,
                        schema_attempt,
                        retry_limits.schema,
                        capture,
                    );
                    if next.is_some() {
                        schema_attempts[k].fetch_add(1, Ordering::Relaxed);
                    }
                    next
                },
            ),
            None => runner::run_jobs_supervised(
                &wave_jobs,
                max_parallel,
                spawn,
                |k, _attempt, capture| {
                    let overload_attempt = overload_attempts[k].load(Ordering::Relaxed) + 1;
                    server_overloaded_retry_after_backoff(
                        &job_plans[wave[k]],
                        overload_attempt,
                        retry_limits.server_overloaded,
                        capture,
                        None,
                    )
                    .inspect(|_| {
                        overload_attempts[k].fetch_add(1, Ordering::Relaxed);
                    })
                },
            ),
        };
        for (k, out) in outs.into_iter().enumerate() {
            slots[wave[k]] = Some(out);
        }
    }
    slots
        .into_iter()
        .map(|o| o.expect("every job is scheduled into exactly one wave"))
        .collect()
}

/// `spawn`, with `watched` told of each of its jobs' turns.
fn watching<'a>(
    spawn: SpawnControls<'a>,
    watched: &'a Option<WatchedWave<'_>>,
) -> SpawnControls<'a> {
    SpawnControls {
        turns: watched.as_ref().map(|watched| watched as _),
        ..spawn
    }
}

/// Execute a fork-based `min-tokens` batch (job 0 is the warm-up, jobs 1.. the
/// fan-out). Runs the warm-up to establish a session, then — if it exposed a
/// session id — rewrites each fan-out job to `--resume <sid> --fork` (dropping
/// `--system`, which the session already carries) so the fan-out reuses the
/// warmed cached prefix, and runs them concurrently. Falls back to plain
/// independent fan-out (a warning, no reuse) when no session id is exposed.
/// Mutates `jobs`/`job_plans` in place (the caller reads back the rewritten argv
/// for the report, and checks `job_plans[1].resume` to learn whether it forked).
/// Returns outcomes in job order. The structured-output retry closure is rebound
/// per wave so its local index maps to the right `job_plans` entry.
fn run_fork_batch(
    jobs: &mut [Job],
    job_plans: &mut [HarnessPlan],
    schema: Option<&Schema>,
    max_retries: u32,
    max_parallel: usize,
    spawn: SpawnControls<'_>,
    watched: Option<&WatchedJobs<'_>>,
) -> Vec<Outcome> {
    let n = jobs.len();
    let indexes: Vec<usize> = (0..n).collect();
    let wave = |range: std::ops::Range<usize>| {
        watched.map(|jobs| WatchedWave {
            jobs,
            indexes: &indexes[range],
        })
    };
    // Warm-up: job 0 alone (its own wave).
    let warm_watch = wave(0..1);
    let warm_spawn = watching(spawn, &warm_watch);
    let warm = runner::run_jobs_supervised(&jobs[0..1], 1, warm_spawn, |_, attempt, capture| {
        schema.and_then(|s| retry_decision(&job_plans[0], s, attempt, max_retries, capture))
    })
    .into_iter()
    .next()
    .expect("one warm-up outcome");
    if n == 1 {
        return vec![warm];
    }
    // Branch the fan-out from the warmed session, when one was exposed. A
    // fork-capable harness (claude-code, opencode) emits a session id headlessly;
    // if absent, leave the fan-out as independent runs so the batch still
    // produces results (no cache reuse).
    match signals::extract_session(&warm.capture.stdout) {
        Some(sid) => {
            for plan in job_plans.iter_mut().skip(1) {
                plan.resume = Some(sid.clone());
                plan.fork = true;
                plan.system = None; // the session already carries --system
                plan.system_file = None; // ...so drop any off-argv system delivery too
            }
            for (i, job) in jobs.iter_mut().enumerate().skip(1) {
                let built = job_plans[i].build(schema, None);
                job.argv = built.argv;
                job.stdin = built.stdin;
            }
        }
        None => eprintln!(
            "oneharness: warning: the batch warm-up exposed no session id to fork; \
             the fan-out runs independently (no cache reuse)."
        ),
    }
    // Fan-out: jobs 1..n concurrently (local index k → job 1 + k).
    let fan_watch = wave(1..n);
    let spawn = watching(spawn, &fan_watch);
    let fan =
        runner::run_jobs_supervised(&jobs[1..n], max_parallel, spawn, |k, attempt, capture| {
            schema.and_then(|s| retry_decision(&job_plans[1 + k], s, attempt, max_retries, capture))
        });
    let mut outcomes = Vec::with_capacity(n);
    outcomes.push(warm);
    outcomes.extend(fan);
    outcomes
}

/// Refuse the run shapes a fallback chain cannot express, before anything spawns.
/// Fallback drives several harnesses in priority order for one prompt, stopping
/// at the first that runs — so a multi-prompt batch and the explicit `--resume` /
/// `--fork` continuations (each pins one *specific* harness's native id) are loud
/// usage errors here. Called only for a chain of two or more candidates: a
/// one-candidate chain has nothing to fall through to, so it carries both
/// shapes as the single-harness run (see the
/// `single_candidate_batch_or_continuation` resolution in [`run`]). `origin`
/// is whether the mode was left unset — fallback is the default — so the
/// diagnostic can say which mode the caller met.
/// `--stream` is *not* refused (see [`drive_plan_sequentially`]).
/// `--session` is *not* refused either: the
/// higher-level named handle binds to the anchor (the first session-capable
/// harness in the chain), which fallback settles on under stable availability —
/// see [`setup_session`], which does the capability check for it. The *capability*
/// validation of the requested features against every listed harness stays in the
/// shared validators (`validate_modes`, `setup_mock`, …), which run over all specs
/// regardless of mode — so a flag no candidate could honor still fails fast even
/// though only one harness will run.
fn validate_fallback(
    batch_run: bool,
    args: &RunRequest,
    origin: RunModeOrigin,
) -> Result<(), OneharnessError> {
    let conflict = |with, why| Err(OneharnessError::FallbackConflict { with, why, origin });
    if batch_run {
        return conflict(
            "a batch run (more than one prompt)",
            "a chain tries harnesses in order for one prompt, while a batch fans one harness over many prompts; select one harness",
        );
    }
    if args.resume.is_some() {
        return conflict(
            "--resume/--fork",
            "a resumed session belongs to one specific harness, so it cannot fall through to another; select that harness alone, use --session (which binds to the chain's anchor), or pass --run-mode parallel",
        );
    }
    Ok(())
}

/// Refuse the run shapes a model fan-out cannot express, before anything spawns.
/// Fanning over models multiplies the run into several (harness, model) units, so
/// every single-unit shape is a loud usage error: a batch (its shared cache prefix
/// is per harness/model, so it cannot also vary the model), and each single-harness
/// continuation — `--resume` / `--fork` / `--session` (bound to one model context).
/// `--run-mode fallback` is deliberately *not* refused: the model list is exactly
/// the fallback chain there.
///
/// `--stream` follows from that. In `parallel` the fan-out really is several
/// concurrent results whose event streams would interleave on one stdout, so it
/// stays refused; in `fallback` the (harness, model) pairs are a priority chain
/// run one at a time with a single outcome — the same shape a multi-harness
/// chain streams in (see [`drive_plan_sequentially`] and [`validate_stream`]).
fn validate_multi_model(
    batch_run: bool,
    fallback_mode: bool,
    stream: bool,
    args: &RunRequest,
) -> Result<(), OneharnessError> {
    let conflict = |with, why| Err(OneharnessError::MultiModelConflict { with, why });
    if batch_run {
        return conflict(
            "a batch run (more than one prompt)",
            "a batch shares one cacheable prefix, which is per harness/model — fan out over models or over prompts, not both",
        );
    }
    if args.resume.is_some() {
        return conflict(
            "--resume/--fork",
            "a resumed session is tied to one model, so it cannot fan out over several",
        );
    }
    if args.session.is_some() {
        return conflict(
            "--session",
            "a named session is tied to one model, so it cannot fan out over several",
        );
    }
    if stream && !fallback_mode {
        return conflict(
            "--stream",
            "streaming emits one incremental output; a parallel model fan-out produces several results at once. Use --run-mode fallback to stream the first (harness, model) pair that runs",
        );
    }
    Ok(())
}

/// Run a single harness job under the overload and structured-output retry
/// loops — the one-harness analogue of a [`run_in_waves`] wave of size one —
/// returning its outcome. Used by the fallback driver, which spawns harnesses
/// one at a time.
#[derive(Clone, Copy)]
struct RetryLimits {
    schema: u32,
    server_overloaded: u32,
}

fn run_one_job(
    job: &Job,
    plan: &HarnessPlan,
    schema: Option<&Schema>,
    retry_limits: RetryLimits,
    spawn: SpawnControls<'_>,
) -> Outcome {
    let jobs = std::slice::from_ref(job);
    let overload_attempts = AtomicU32::new(0);
    let schema_attempts = AtomicU32::new(0);
    let outs = runner::run_jobs_supervised(jobs, 1, spawn, |_, _attempt, capture| {
        let overload_attempt = overload_attempts.load(Ordering::Relaxed) + 1;
        if let Some(next) = server_overloaded_retry_after_backoff(
            plan,
            overload_attempt,
            retry_limits.server_overloaded,
            capture,
            schema,
        ) {
            overload_attempts.fetch_add(1, Ordering::Relaxed);
            return Some(next);
        }
        if is_server_overloaded_without_work(plan, capture) {
            return None;
        }
        schema.and_then(|sch| {
            let schema_attempt = schema_attempts.load(Ordering::Relaxed) + 1;
            let next = retry_decision(plan, sch, schema_attempt, retry_limits.schema, capture);
            if next.is_some() {
                schema_attempts.fetch_add(1, Ordering::Relaxed);
            }
            next
        })
    });
    outs.into_iter().next().expect("one job, one outcome")
}

/// Drive the selected harnesses in priority order, stopping at the first that
/// actually runs the task (success OR real failure). A harness that could not run
/// at all — not installed, unspawnable, or rejected before doing any work (auth /
/// quota) — is fallen through to the next. Returns one result per *attempted*
/// harness (the fallen-through ones in order, then the one that ran), plus the
/// fallback report; candidates after the one that ran are never spawned and do
/// not appear. `plan`/`jobs`/`job_plans` are the same structures the parallel
/// path builds — a `Ready` entry is an already-resolved (here, always `Skipped`)
/// row, a `Pending` entry carries a job to spawn.
// llmlint: ignore[suppressions_justified] Like `drive_plan_sequentially`, every parameter is one already-resolved input of the chain the single caller assembles from different places; the two history parameters are the per-candidate begin the pointer file needs, which cannot be minted before the chain reaches a candidate.
#[allow(clippy::too_many_arguments)]
fn run_fallback(
    plan: Vec<Plan>,
    jobs: &[Job],
    job_plans: &[HarnessPlan],
    schema: Option<&Schema>,
    retry_limits: RetryLimits,
    multi_model: bool,
    history_writer: Option<&HistoryWriter>,
    unit_ids: &[HarnessIdentity],
    default_prompt: &str,
    reindexes: &mut [Option<CodexReindex>],
    sink: &mut Option<&mut dyn EventSink>,
    spawn: SpawnControls<'_>,
    sealed: Option<&SealedRun>,
    session: Option<&str>,
    watch: Option<&ChangeWatch>,
) -> (
    Vec<RunResult>,
    FallbackReport,
    Vec<BegunHistory>,
    Vec<Vec<String>>,
) {
    let mut results: Vec<RunResult> = Vec::new();
    let mut history: Vec<BegunHistory> = Vec::new();
    let mut earlier: Vec<Vec<String>> = Vec::new();
    let mut fallback_report = FallbackReport {
        ran: None,
        fell_through: Vec::new(),
        stopped_without_work: false,
    };
    for (index, entry) in plan.into_iter().enumerate() {
        // Begun as the chain reaches it — a candidate after the one that ran is
        // never begun, so it gets no id and no pointer line.
        let run_id = history_writer.map(|writer| {
            begin_candidate(
                writer,
                &unit_ids[index],
                entry.prompt(default_prompt),
                sink,
                spawn.cancel,
            )
        });
        announce_reindex(
            &mut reindexes[index],
            &entry,
            &unit_ids[index],
            sink,
            spawn.cancel,
        );
        let (result, replaced) = match entry {
            Plan::Ready(result) => (*result, Vec::new()),
            Plan::Pending {
                spec,
                bin,
                output_format,
                job_index,
                prompt,
                model,
            } => {
                let mut job = jobs[job_index].clone();
                attribute_job(&mut job, session, run_id);
                let watched = watch
                    .filter(|_| !crate::io::cancel::cancellation_requested(spawn.cancel))
                    .map(|watch| watch.start(&job));
                let outcome = run_one_job(&job, &job_plans[job_index], schema, retry_limits, spawn);
                let command = jobs[job_index].argv.clone();
                let replaced = earlier_stdouts(&outcome);
                let mut result = executed_result(
                    spec,
                    bin,
                    command,
                    output_format,
                    &outcome.capture,
                    schema,
                    outcome.attempts,
                    prompt,
                    model,
                );
                if let Some(watched) = watched {
                    add_file_changes(&mut result, watched.finish());
                }
                (result, replaced)
            }
        };
        let mut result = result;
        refuse_contradicted_billing(&mut result, sealed);
        refuse_unavailable_sandbox(&mut result, sealed);
        let keep_going = fallback_step(&result, multi_model, &mut fallback_report);
        results.push(result);
        earlier.push(replaced);
        history.push(BegunHistory {
            run_id,
            persisted_event_indexes: BTreeSet::new(),
        });
        if spawn.cancel.is_cancelled() || !keep_going {
            break;
        }
    }
    (results, fallback_report, history, earlier)
}

/// The stdout of each attempt `outcome`'s re-asks replaced, oldest first.
fn earlier_stdouts(outcome: &Outcome) -> Vec<String> {
    outcome
        .earlier
        .iter()
        .map(|capture| capture.stdout.clone())
        .collect()
}

/// A sealed candidate whose credential check did not pass, never started: a
/// refusal ends `billing`, which no chain passes; a check that could not
/// complete learned nothing about the credential, so it ends `spawn-error`, a
/// candidate that could not be started, and a chain moves to its next entry,
/// whose own check runs first. Either `error` names the harness and what was
/// found, in words [`crate::domain::billing`] writes.
fn not_started_result(
    spec: &HarnessSpec,
    bin: &str,
    output_format: OutputFormat,
    prompt: Option<String>,
    model: Option<String>,
    failure: crate::io::billing::CheckFailure,
) -> RunResult {
    let mut result = skipped_result(spec, bin, Vec::new(), output_format, prompt, model);
    result.available = true;
    match failure {
        crate::io::billing::CheckFailure::Refused => {
            result.status = Status::Nonzero;
            result.exit_code = Some(1);
            result.failure_kind = Some(signals::FailureKind::Billing);
            result.failure_kind_source = Some("billing".to_string());
            result.error =
                Some(crate::domain::billing::BillingEnd::NotProven.error(&result.harness));
        }
        crate::io::billing::CheckFailure::Incomplete(step) => {
            result.status = Status::SpawnError;
            result.error = Some(step.error(&result.harness));
        }
    }
    result.with_work_evidence()
}

/// End a sealed Claude Code candidate of a domain declaring a billing `billing` when the native
/// transcript it left contradicts the credential its handshake reported.
///
/// The chain drivers call this before [`fallback_step`], because `billing`
/// never falls through: judged afterwards, a candidate that also failed for a
/// reason the chain moves past (auth, quota) would hand the prompt to the next
/// candidate first.
fn refuse_contradicted_billing(result: &mut RunResult, sealed: Option<&SealedRun>) {
    let Some(sealed) = sealed else { return };
    let Some(billing) = sealed.domain.declaration().billing_for(&result.harness) else {
        return;
    };
    // A turn its sandbox refused never ran, so no transcript can say
    // anything about its credential; that refusal stands.
    if result.failure_kind == Some(signals::FailureKind::Sandbox) {
        return;
    }
    if result.harness == "claude-code"
        && result.status != Status::Skipped
        && sealed.live.claude_billing_valid(billing).is_err()
    {
        result.status = Status::Nonzero;
        result.failure_kind = Some(signals::FailureKind::Billing);
        result.failure_kind_source = Some("billing".to_string());
        result.error =
            Some(crate::domain::billing::BillingEnd::TranscriptContradicts.error(&result.harness));
    }
}

/// The refusal line of macOS's own `sandbox-exec` when it cannot apply
/// [`SEATBELT_PROBE`](crate::domain::sandbox::SEATBELT_PROBE) in this
/// process — as inside another Seatbelt sandbox that denies it — or `None`
/// when the probe ran.
#[cfg(target_os = "macos")]
fn seatbelt_refusal() -> Option<String> {
    let output = std::process::Command::new("/usr/bin/sandbox-exec")
        .args([
            "-p",
            crate::domain::sandbox::SEATBELT_PROBE,
            "/usr/bin/true",
        ])
        .stdin(std::process::Stdio::null())
        .output()
        .ok()?;
    crate::domain::sandbox::seatbelt_probe_refusal(
        output.status.success(),
        &String::from_utf8_lossy(&output.stderr),
    )
}

/// Seatbelt is macOS's alone: elsewhere a harness's own sandbox reports
/// that it could not start.
#[cfg(not(target_os = "macos"))]
fn seatbelt_refusal() -> Option<String> {
    None
}

/// End a sealed candidate `sandbox` when its harness reported it could not
/// start the sandbox its turn must run in. Judged after billing, and before
/// the fallback verdict, so it wins and never falls through.
fn refuse_unavailable_sandbox(result: &mut RunResult, sealed: Option<&SealedRun>) {
    if sealed.is_none() || result.status == Status::Skipped {
        return;
    }
    let unavailable = match result.harness.as_str() {
        "claude-code" => {
            crate::domain::sandbox::claude_sandbox_unavailable(&result.stdout, &result.stderr)
        }
        "codex" => {
            crate::domain::sandbox::codex_sandbox_unavailable(&result.stdout, &result.stderr)
        }
        _ => false,
    };
    if unavailable {
        result.status = Status::Nonzero;
        result.failure_kind = Some(signals::FailureKind::Sandbox);
        result.failure_kind_source = Some("sandbox".to_string());
        result.error = Some("the harness sandbox is unavailable".to_string());
    }
}

/// Apply the fallback verdict to one finished candidate: record why it fell
/// through, or name it as the harness that ran. Returns whether the chain should
/// try the next candidate.
///
/// The record carries the candidate's own `error` alongside oneharness's reason
/// token, so the cause travels with the classification: for a precondition
/// refusal that is the provider's machine-readable object (see
/// [`refusal_error`]), and for a missing binary or a spawn fault it is the
/// diagnostic the result already holds. Copied from the finished result rather
/// than re-read out of stdout — the layer above should never have to rediscover
/// something this run already classified.
///
/// Both drivers call this — the buffered [`run_fallback`] and the streaming
/// [`drive_plan_sequentially`] — on the same normalized [`RunResult`], so a streamed chain
/// and a buffered chain cannot select different candidates.
fn fallback_step(result: &RunResult, multi_model: bool, report: &mut FallbackReport) -> bool {
    let work = fallback::RunWork::from_result(result);
    // A model the candidate's *account* may not use is a per-identity
    // rejection with its own verdict (why: `account_model_refusal_reason`);
    // every other outcome, other `model_not_found`s included, keeps the
    // generic one.
    let account_refusal = result.failure_kind == Some(signals::FailureKind::ModelNotFound)
        && harness::by_id(&result.harness_id).is_some_and(|spec| {
            signals::model_refused_for_account(failure_dialect(spec), &result.stdout)
        });
    let reason = if account_refusal {
        fallback::account_model_refusal_reason(result.status, work)
    } else {
        fallback::startup_failure_reason(result.status, result.failure_kind, multi_model, work)
    };
    match reason {
        Some(reason) => {
            report.fell_through.push(FallThrough {
                harness: result.harness.clone(),
                reason,
                detail: result.error.clone(),
            });
            true
        }
        None => {
            report.ran = Some(result.harness.clone());
            // An unclassified failure stops here under either work reading
            // (why: `startup_failure_reason`); what is decided here is only
            // the attribution. The candidate that stops the chain is the one a
            // reader is left looking at, so it is here that "it failed and
            // nothing says why, and nothing says it did anything either" has
            // to be said. Read off the result's own published reading rather
            // than re-derived, so the attribution and the verdict above cannot
            // disagree.
            report.stopped_without_work = result.work == Some(fallback::RunWork::None);
            false
        }
    }
}

/// Exit code for a fallback run: a hard failure when no candidate could run at
/// all (nothing executed), otherwise the success of the one harness that ran —
/// which is always the last result. A real task failure or timeout there is a
/// failure; the fallen-through candidates never count against it, which is the
/// whole point of the mode. `require_available` does not apply (a missing harness
/// is the expected, tolerated case in fallback).
fn fallback_exit(results: &[RunResult], ran: bool) -> i32 {
    if !ran {
        return EXIT_FAILURE;
    }
    let last = results.last().expect("a harness ran, so there is a result");
    if is_failure(
        last.status,
        last.available,
        false,
        last.schema_valid,
        last.failure_kind,
    ) {
        EXIT_FAILURE
    } else {
        EXIT_OK
    }
}

/// A planned harness: either fully resolved (skipped/planned) or awaiting a job.
/// `Ready` is boxed because `RunResult` is far larger than `Pending`'s fields.
enum Plan {
    Ready(Box<RunResult>),
    Pending {
        spec: &'static HarnessSpec,
        bin: String,
        output_format: OutputFormat,
        job_index: usize,
        /// The per-result prompt on a batch run; `None` otherwise.
        prompt: Option<String>,
        /// The model this unit ran with (fan-out / per-harness); `None` when the
        /// harness used its own default.
        model: Option<String>,
    },
}

impl Plan {
    fn prompt<'a>(&'a self, default: &'a str) -> &'a str {
        match self {
            Self::Ready(result) => result.prompt.as_deref().unwrap_or(default),
            Self::Pending { prompt, .. } => prompt.as_deref().unwrap_or(default),
        }
    }
}

fn planned_result(
    spec: &HarnessSpec,
    bin: &str,
    available: bool,
    command: Vec<String>,
    output_format: OutputFormat,
    prompt: Option<String>,
    model: Option<String>,
) -> RunResult {
    RunResult {
        domain: None,
        text_chars: None,
        harness: spec.id.to_string(),
        variant: None,
        harness_id: spec.id.to_string(),
        bin: bin.to_string(),
        available,
        status: Status::Planned,
        prompt,
        model,
        observed_model: None,
        exit_code: None,
        duration_ms: None,
        telemetry: None,
        command,
        output_format,
        text: None,
        text_source: None,
        usage: Usage::default(),
        usage_source: None,
        calls: None,
        diagnostics: Vec::new(),
        overlay_env: std::collections::BTreeMap::new(),
        overlay_timings: None,
        codex_reindex: None,
        startup: None,
        skills: Vec::new(),
        session_id: None,
        events: None,
        events_source: None,
        skills_invoked: None,
        structured: None,
        schema_valid: None,
        schema_attempts: None,
        schema_error: None,
        failure_kind: None,
        work: None,
        failure_kind_source: None,
        stdout: String::new(),
        stderr: String::new(),
        error: None,
    }
    .with_work_evidence()
}

fn skipped_result(
    spec: &HarnessSpec,
    bin: &str,
    command: Vec<String>,
    output_format: OutputFormat,
    prompt: Option<String>,
    model: Option<String>,
) -> RunResult {
    RunResult {
        domain: None,
        text_chars: None,
        harness: spec.id.to_string(),
        variant: None,
        harness_id: spec.id.to_string(),
        bin: bin.to_string(),
        available: false,
        status: Status::Skipped,
        prompt,
        model,
        observed_model: None,
        exit_code: None,
        duration_ms: None,
        telemetry: None,
        command,
        output_format,
        text: None,
        text_source: None,
        usage: Usage::default(),
        usage_source: None,
        calls: None,
        diagnostics: Vec::new(),
        overlay_env: std::collections::BTreeMap::new(),
        overlay_timings: None,
        codex_reindex: None,
        startup: None,
        skills: Vec::new(),
        session_id: None,
        events: None,
        events_source: None,
        skills_invoked: None,
        structured: None,
        schema_valid: None,
        schema_attempts: None,
        schema_error: None,
        failure_kind: None,
        work: None,
        failure_kind_source: None,
        stdout: String::new(),
        stderr: String::new(),
        error: Some(format!(
            "`{bin}` not found on PATH; harness skipped. Install it: {}",
            spec.install_hint
        )),
    }
    .with_work_evidence()
}

/// A candidate whose variant selects an identity with no home directory on disk.
///
/// Reported as an `auth` failure that was **not run**: the binary is installed
/// (`available: true`, unlike [`skipped_result`]) and the argv is recorded, but
/// there are no credentials at the path the indirection names, so spawning could
/// only produce the harness's own unreadable refusal — or, worse, leave a config
/// directory behind for an account nobody has authenticated. `auth` is the
/// classification a fallback chain routes around, so an unauthenticated
/// candidate costs a chain nothing, exactly as an *empty* home directory already
/// does (see [`variant_unprovisioned_identity`]).
fn unprovisioned_result(
    spec: &HarnessSpec,
    bin: &str,
    command: Vec<String>,
    output_format: OutputFormat,
    prompt: Option<String>,
    model: Option<String>,
    identity: &UnprovisionedIdentity,
) -> RunResult {
    RunResult {
        domain: None,
        text_chars: None,
        available: true,
        status: Status::Skipped,
        failure_kind: Some(signals::FailureKind::Auth),
        // llmlint: ignore[invalid_states_unrepresentable] `failure_kind_source` is an open serialized string by contract (see its field doc); this is its one pre-spawn producer, pinned by the integration test that reads the emitted value.
        failure_kind_source: Some("config:env_from".to_string()),
        error: Some(format!(
            "`{target}` (from `{source}`) points at `{path}`, which does not exist, so this \
             identity has no credentials; harness not run. Create and authenticate that directory, \
             or drop this candidate from the selection.",
            target = identity.target,
            source = identity.source,
            path = identity.path.display(),
        )),
        ..skipped_result(spec, bin, command, output_format, prompt, model)
    }
    .with_work_evidence()
}

/// One unit's required-skill delivery: the records its result carries if it
/// runs, and the skills its resumed session held before this turn.
#[derive(Debug, Default)]
struct UnitSkills {
    records: Vec<SkillDelivery>,
    held_before: BTreeSet<HeldSkill>,
}

/// Find every required skill from the run's working directory, in order and
/// once each, before anything spawns.
fn load_required_skills(
    names: &[String],
    start: &std::path::Path,
) -> Result<Vec<LoadedSkill>, OneharnessError> {
    let mut seen = BTreeSet::new();
    names
        .iter()
        .filter(|name| seen.insert(name.as_str()))
        .map(|name| {
            skills::load(start, name).map_err(|source| OneharnessError::RequiredSkill { source })
        })
        .collect()
}

/// The skills follow the unit's own system text, so an instruction the caller
/// gave reads before the skills that serve it.
fn join_system(system: Option<String>, skills: Option<String>) -> Option<String> {
    match (system, skills) {
        (Some(system), Some(skills)) => Some(format!("{system}\n\n{skills}")),
        (system, skills) => system.or(skills),
    }
}

/// Put a unit's skill records on its result when its harness ran, and record
/// what the resulting session now holds. A candidate that never ran (skipped,
/// planned, unspawnable or cancelled before its turn) was given nothing, so
/// it carries no record; a cancelled turn is left out with them, since
/// whether its input was read is not known.
fn record_skill_delivery(
    ledger: &SkillLedger,
    result: &mut RunResult,
    unit: UnitSkills,
    dry_run: bool,
) {
    // The cancelled case has no end-to-end test: cancelling mid-turn from the
    // CLI races a signal against the harness reading its input, a flaky test
    // costing more than this one-arm regression. The proof is this status
    // match itself, whose other arms the `required_skills` e2e journey
    // `only_a_result_whose_harness_ran_carries_skill_records` pins.
    if dry_run
        || !matches!(
            result.status,
            Status::Ok | Status::Nonzero | Status::Timeout
        )
    {
        return;
    }
    if let Some(session) = result.session_id.as_deref() {
        let mut held = unit.held_before;
        held.extend(
            unit.records
                .iter()
                .map(|record| (record.name.clone(), record.sha256.clone())),
        );
        if let Err(err) = ledger.record(&result.harness_id, session, &held) {
            eprintln!(
                "oneharness: warning: could not record which skills session `{session}` holds \
                 (`{}`): {err}; a later resume will deliver them again",
                ledger.location(&result.harness_id, session)
            );
        }
    }
    result.skills = unit.records;
}

/// The request input harness `id` cannot take, when there is one: images on a
/// harness with no image input, or a `replace_system` run on one with no
/// replacing knob (`replace` is already false without system text).
fn unsupported_input(
    images: &[lean::ImageInput],
    replace: bool,
    required_skills: bool,
    id: &str,
) -> Option<lean::Setting> {
    [
        (!images.is_empty(), lean::Setting::Images),
        (replace, lean::Setting::ReplaceSystem),
        (required_skills, lean::Setting::RequiredSkills),
    ]
    .into_iter()
    .find(|(asked, setting)| *asked && !lean::supports(id, *setting))
    .map(|(_, setting)| setting)
}

/// How a sealed run treats a Cursor entry: passed over, cleared for the
/// domain or not, where the domain's `harness_billing` does not name Cursor,
/// and gated by its login where it does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CursorSeal {
    NotSwitchedOn,
    SwitchedOn,
}

fn cursor_seal(sealed: &SealedRun) -> CursorSeal {
    if sealed.domain.declaration().switches_on("cursor") {
        CursorSeal::SwitchedOn
    } else {
        CursorSeal::NotSwitchedOn
    }
}

/// A sealed Cursor entry passed over at its place, unspawned and without the
/// prompt: the domain does not switch Cursor on (`unmet` is `None`), or
/// Cursor cannot meet the sealed guarantee `unmet` names. Classified
/// `unsupported_input`, so a chain goes on to its next entry.
fn cursor_passed_over(
    spec: &HarnessSpec,
    bin: &str,
    output_format: OutputFormat,
    prompt: Option<String>,
    model: Option<String>,
    unmet: Option<crate::domain::sandbox::SealedGuarantee>,
) -> RunResult {
    let (source, error) = match unmet.map(crate::domain::sandbox::SealedGuarantee::as_str) {
        None => (
            "domain:not-switched-on".to_string(),
            "the domain's `harness_billing` does not name Cursor, so a sealed run passes it \
             over; harness not run."
                .to_string(),
        ),
        Some(guarantee) => (
            format!("domain:unmet:{guarantee}"),
            format!(
                "Cursor cannot meet the sealed guarantee `{guarantee}`, so a sealed run passes \
                 it over; harness not run."
            ),
        ),
    };
    RunResult {
        domain: None,
        text_chars: None,
        available: true,
        status: Status::Skipped,
        failure_kind: Some(signals::FailureKind::UnsupportedInput),
        // llmlint: ignore[invalid_states_unrepresentable] `failure_kind_source` is an open serialized string by contract (see its field doc); this is the sealed Cursor pass-over's one producer (`domain:not-switched-on` or `domain:unmet:<guarantee>`), pinned by the journeys that read it.
        failure_kind_source: Some(source),
        error: Some(error),
        ..skipped_result(spec, bin, Vec::new(), output_format, prompt, model)
    }
    .with_work_evidence()
}

/// A candidate refused because the run asks for an input it cannot take —
/// images it has no image input for, or a system prompt it cannot replace:
/// classified `unsupported_input` and not run, so a fallback chain moves on
/// rather than answering without the picture, or with the text appended.
fn unsupported_input_result(
    spec: &HarnessSpec,
    setting: lean::Setting,
    bin: &str,
    command: Vec<String>,
    output_format: OutputFormat,
    prompt: Option<String>,
    model: Option<String>,
) -> RunResult {
    let t = lean::translation(spec.id, setting);
    let error = match setting {
        lean::Setting::ReplaceSystem => format!(
            "`{}` {} has no knob that replaces its own system prompt, so a run with \
             `replace_system` was not sent to it ({}); harness not run.",
            spec.id, t.version, t.source
        ),
        lean::Setting::RequiredSkills => format!(
            "`{}` {} has no channel that carries a required skill into the agent's context, so \
             a run with `required_skills` was not sent to it ({}); harness not run.",
            spec.id, t.version, t.source
        ),
        _ => format!(
            "`{}` {} has no image input, so a run with `images` was not sent to it ({}); \
             harness not run.",
            spec.id, t.version, t.source
        ),
    };
    RunResult {
        domain: None,
        text_chars: None,
        available: true,
        status: Status::Skipped,
        failure_kind: Some(signals::FailureKind::UnsupportedInput),
        // llmlint: ignore[invalid_states_unrepresentable] `failure_kind_source` is an open serialized string by contract (see its field doc); this is the unsupported-input refusal's one producer (`request:images`, `request:replace_system` or `request:required_skills`), pinned by the tests that read it.
        failure_kind_source: Some(format!("request:{}", setting.as_str())),
        error: Some(error),
        ..skipped_result(spec, bin, command, output_format, prompt, model)
    }
    .with_work_evidence()
}

/// Refuse a `replace_system` run on `--control` for a harness whose replacing
/// knob is set at launch (codex's `-c`): a controlled turn runs on a server
/// started without the run's text. Claude Code's controlled turn is an
/// ordinary `-p` launch, so its flag applies. Qwen, which also replaces at
/// launch, has no turn control at all and is refused before this check.
///
/// Called from `validate_control`, so only for a controlled run, and ahead of
/// its platform check: the conflict reads the same on every machine.
fn validate_replace_system(
    replace: bool,
    specs: &[&'static HarnessSpec],
) -> Result<(), OneharnessError> {
    if !replace {
        return Ok(());
    }
    match specs
        .iter()
        .find(|s| s.id != "claude-code" && lean::supports(s.id, lean::Setting::ReplaceSystem))
    {
        Some(spec) => Err(OneharnessError::ReplaceSystemConflict {
            conflict: "--control",
            reason: format!(
                "`{}` replaces its system prompt only at launch, and a controlled turn runs on a \
                 server started without this run's text",
                spec.id
            ),
        }),
        None => Ok(()),
    }
}

/// Refuse the request shapes an image cannot ride, before anything spawns.
/// A schema rides beside images on every harness: Claude Code reads its
/// `structured_output` from the stream-json `result` event.
fn validate_images(
    images: &[lean::ImageInput],
    specs: &[&'static HarnessSpec],
    explicit_format: Option<OutputFormat>,
) -> Result<(), OneharnessError> {
    if images.is_empty() {
        return Ok(());
    }
    for spec in specs.iter().filter(|s| lean::images_ride_stdin_frame(s.id)) {
        if let Some(format) = explicit_format.filter(|f| *f != OutputFormat::StreamJson) {
            return Err(OneharnessError::ImagesConflict {
                conflict: "--output-format",
                reason: format!(
                    "`{}` reads images from a stream-json input frame, which it accepts only \
                     beside `--output-format stream-json`, not `{}`",
                    spec.id,
                    format.as_str()
                ),
            });
        }
    }
    Ok(())
}

/// Refuse, before anything spawns, a run whose images no image-capable
/// harness of it carries in one turn once they are cut. A harness that alone
/// cannot carry them is refused at its place in the chain instead, so the run
/// falls through to one that can.
fn refuse_uncarried_image_count(
    images: &[lean::ImageInput],
    specs: &[&'static HarnessSpec],
) -> Result<(), OneharnessError> {
    let capable: Vec<&'static str> = specs
        .iter()
        .map(|spec| spec.id)
        .filter(|id| lean::supports(id, lean::Setting::Images))
        .collect();
    if images.is_empty() || capable.is_empty() {
        return Ok(());
    }
    let refusals: Vec<lean::ImageCountRefusal> = capable
        .iter()
        .filter_map(|id| lean::image_count_refusal(id, images))
        .collect();
    if refusals.len() == capable.len() {
        return Err(OneharnessError::ImageCountExceeded { refusals });
    }
    Ok(())
}

/// Every image as one harness receives it under `capacity`, in order.
fn cut_images(
    images: &[lean::ImageInput],
    capacity: Option<&lean::ImageCapacity>,
) -> Result<Vec<lean::ImagePart>, OneharnessError> {
    let mut parts = Vec::with_capacity(images.len());
    for image in images {
        parts.extend(lean::cut_image(image, capacity).map_err(|reason| {
            OneharnessError::ImageUnreadable {
                path: image.named().to_string(),
                reason,
            }
        })?);
    }
    Ok(parts)
}

/// How a unit's images reach its harness ([`HarnessPlan::image_delivery`]).
#[derive(Debug, Clone, PartialEq, Eq)]
enum ImageDelivery {
    /// Inside its stdin frame (claude-code), each part's bytes in the frame.
    Frame,
    /// As files on its argv, one per part in order.
    Files(Vec<ImageFile>),
}

/// The file a path-taking unit's image part is read from.
#[derive(Debug, Clone, PartialEq, Eq)]
enum ImageFile {
    /// The caller's own file, whole and unchanged.
    Original(String),
    /// A cut part's private file, written for a runnable unit.
    Written(PathBuf),
    /// A cut part not yet written: every unit that is not run, and every dry
    /// run, which shows [`ImageFile::UNWRITTEN`] in its place.
    Unwritten,
}

impl ImageFile {
    /// What `--print-command` shows for the `index`-th part's unwritten file.
    const UNWRITTEN: &'static str = "<private-image-part-";

    fn path(&self, index: usize) -> String {
        match self {
            ImageFile::Original(path) => path.clone(),
            ImageFile::Written(path) => path.display().to_string(),
            ImageFile::Unwritten => format!("{}{index}>", ImageFile::UNWRITTEN),
        }
    }
}

/// Write each cut part a runnable path-taking unit reads to its own private
/// file, removed when the run ends.
fn write_image_parts(
    plan: &mut HarnessPlan,
    id: &str,
    temp_files: &mut TempPromptFiles,
) -> Result<(), OneharnessError> {
    let ImageDelivery::Files(files) = &mut plan.image_delivery else {
        return Ok(());
    };
    for (index, (part, file)) in plan.images.iter().zip(files.iter_mut()).enumerate() {
        if *file == ImageFile::Unwritten {
            *file = ImageFile::Written(temp_files.write_bytes(
                &format!("{id}-image"),
                index,
                part.bytes(),
                "png",
            )?);
        }
    }
    Ok(())
}

/// A candidate refused because the run's images, once cut, are more than it
/// carries in one turn: classified `unsupported_input` like a harness with no
/// image input, so a chain falls through rather than sending a turn the
/// harness would refuse, or dropping an image.
fn image_count_result(
    spec: &HarnessSpec,
    refusal: &lean::ImageCountRefusal,
    bin: &str,
    output_format: OutputFormat,
    prompt: Option<String>,
    model: Option<String>,
) -> RunResult {
    RunResult {
        domain: None,
        text_chars: None,
        available: true,
        status: Status::Skipped,
        failure_kind: Some(signals::FailureKind::UnsupportedInput),
        // llmlint: ignore[invalid_states_unrepresentable] `failure_kind_source` is an open serialized string by contract (see its field doc); a count refusal shares the image refusal's `request:images`, pinned by the tests that read it.
        failure_kind_source: Some(format!("request:{}", lean::Setting::Images.as_str())),
        error: Some(format!(
            "{refusal}, so a run with these `images` was not sent to it; harness not run."
        )),
        ..skipped_result(spec, bin, Vec::new(), output_format, prompt, model)
    }
    .with_work_evidence()
}

/// Re-check a schema run's answer after its `text` was read back from the
/// harness's own store: the check `executed_result` made read the stdout that
/// was cut short.
fn revalidate_recovered(result: &mut RunResult, spec: &HarnessSpec, schema: Option<&Schema>) {
    let (Some(schema), Some(answer)) = (schema, result.text.as_deref()) else {
        return;
    };
    let check = structured::check(schema, spec.native_schema, answer, &result.stdout);
    result.schema_valid = Some(check.is_valid());
    result.schema_error = (!check.is_valid()).then(|| check.errors.join("; "));
    result.structured = check.value;
}

fn failure_dialect(spec: &HarnessSpec) -> signals::FailureDialect {
    match spec.id {
        "claude-code" => signals::FailureDialect::ClaudeCode,
        "codex" => signals::FailureDialect::Codex,
        _ => signals::FailureDialect::Generic,
    }
}

// llmlint: ignore[suppressions_justified] The allow is justified here: each
// argument is a separately-owned piece of the run this result freezes — the
// registry spec, what was actually spawned, what came back, the schema, and the
// per-unit prompt/model a batch or model fan-out varies. Grouping them into a
// struct would move the same list one call up, where three different callers
// assemble it from three different places.
#[allow(clippy::too_many_arguments)]
fn executed_result(
    spec: &HarnessSpec,
    bin: String,
    command: Vec<String>,
    output_format: OutputFormat,
    capture: &Capture,
    schema: Option<&Schema>,
    attempts: u32,
    prompt: Option<String>,
    model: Option<String>,
) -> RunResult {
    let reading = events::extract_events(&capture.stdout, output_format);
    result_with_events(
        spec,
        bin,
        command,
        output_format,
        capture,
        schema,
        attempts,
        prompt,
        model,
        reading,
    )
}

/// [`executed_result`], given the events its caller already read from the turn.
#[allow(clippy::too_many_arguments)] // llmlint: ignore[suppressions_justified] `executed_result`'s own list, for its reason, plus the reading its one other caller made while the turn ran.
fn result_with_events(
    spec: &HarnessSpec,
    bin: String,
    command: Vec<String>,
    output_format: OutputFormat,
    capture: &Capture,
    schema: Option<&Schema>,
    attempts: u32,
    prompt: Option<String>,
    model: Option<String>,
    events_reading: Option<events::EventsReading>,
) -> RunResult {
    // A timeout does not invalidate bytes already captured from the process.
    // Normalize them best-effort exactly like an exited run. SpawnError retains
    // its existing null-signal semantics because a failed wait cannot establish
    // that its captured output is complete or trustworthy.
    // A run cut short still gets its captured bytes normalized: the same rule a
    // timeout follows, for the same reason — output already produced is evidence,
    // and discarding it would be the only thing that made the stop lossy.
    let normalize_capture = matches!(
        capture.status,
        Status::Ok | Status::Nonzero | Status::Timeout | Status::Cancelled
    );
    let extracted = normalize_capture
        .then(|| normalize::extract(&capture.stdout, output_format))
        .flatten();
    let (text, text_source) = match &extracted {
        Some(e) => (Some(e.text.clone()), Some(e.source.clone())),
        None => (None, None),
    };
    // Structured output: re-derive the validated value for the final capture so
    // the report and the retry loop share one source of truth. Null fields when
    // no schema was requested, or when the run produced nothing to validate.
    let (structured, schema_valid, schema_attempts, schema_error) = match schema {
        Some(sch) if matches!(capture.status, Status::Ok | Status::Nonzero) => {
            let answer = extracted.as_ref().map(|e| e.text.as_str()).unwrap_or("");
            let check = structured::check(sch, spec.native_schema, answer, &capture.stdout);
            if check.is_valid() {
                (check.value, Some(true), Some(attempts), None)
            } else {
                (
                    check.value,
                    Some(false),
                    Some(attempts),
                    Some(check.errors.join("; ")),
                )
            }
        }
        // Ran under a schema but timed out / could not be spawned: nothing to
        // validate, but the attempt count is still meaningful.
        Some(_) => (None, None, Some(attempts), None),
        None => (None, None, None, None),
    };
    let usage_reading = normalize_capture
        .then(|| signals::extract_usage(&capture.stdout))
        .flatten();
    let (mut usage, usage_source) = match usage_reading {
        Some(r) => (r.usage, Some(r.source)),
        None => (Usage::default(), None),
    };
    signals::apply_model_price(&mut usage, spec.id, model.as_deref());
    let session_id = normalize_capture
        .then(|| signals::extract_session(&capture.stdout))
        .flatten();
    let events_reading = events_reading.filter(|_| normalize_capture);
    let (mut normalized_events, events_source) = match events_reading {
        Some(r) => (Some(r.events), Some(r.source)),
        None => (None, None),
    };
    let timing = spec
        .telemetry
        .filter(|telemetry| telemetry.format == output_format)
        .map(|telemetry| {
            let mut no_events = Vec::new();
            let timed_events = normalized_events.as_mut().unwrap_or(&mut no_events);
            events::apply_observed_timing(
                timed_events,
                &capture.stdout_observations,
                capture.status,
                capture.duration_ms,
                telemetry.trace,
            )
        });
    let observed_tool_ms = if timing.is_none() {
        let mut no_events = Vec::new();
        let timed_events = normalized_events.as_mut().unwrap_or(&mut no_events);
        events::apply_stdout_observed_tool_timing(
            timed_events,
            &capture.stdout_observations,
            capture.status,
            capture.duration_ms,
        )
    } else {
        None
    };
    // Whether this harness/format pair advertises a provider trace at all: only
    // then is an incomplete one a *shortfall* whose invocation bounds are worth
    // preserving. A harness that declares no trace has nothing to fall short of.
    let attempted_trace = timing.is_some();
    let telemetry = timing
        .filter(|timing| timing.trace_complete)
        // The runner mints both bounds, so parsing them is a boundary check
        // rather than a doubt — the same one the partial arm below applies.
        // Text that is not a millisecond-precision UTC instant yields no
        // telemetry rather than a measurement nothing measured.
        .and_then(|timing| {
            capture.started_at.parse().ok().map(|started_at| {
                crate::domain::report::ExecutionTelemetry::ProviderMeasured {
                    started_at,
                    finished_at: capture
                        .finished_at
                        .as_deref()
                        .and_then(|text| text.parse().ok()),
                    model_ms: timing.model_ms,
                    tool_ms: timing.tool_ms,
                    time_to_first_token_ms: timing.time_to_first_token_ms,
                }
            })
        })
        .or_else(|| {
            observed_tool_ms.map(|observed_tool_ms| {
                crate::domain::report::ExecutionTelemetry::StdoutObserved {
                    tool_ms: observed_tool_ms,
                }
            })
        })
        .or_else(|| {
            // A trace-capable run that failed before its trace completed. The
            // provider/tool split was never derivable, but the instant the runner
            // itself watched the invocation start is measured, not inferred — so
            // it is preserved rather than discarded with the split.
            // The runner mints this instant, so the parse is a boundary check
            // rather than a doubt: text that is not a canonical UTC instant
            // yields no telemetry rather than a claim about when the run began.
            // `attempts == 0` is the one case with nothing to preserve: the job
            // was cancelled while still queued, so it has no invocation to bound
            // and saying when it "started" would be the fabrication this arm
            // exists to avoid.
            (attempts > 0 && attempted_trace && crate::domain::history::run_failed(capture.status))
                .then(|| capture.started_at.parse().ok())
                .flatten()
                .map(
                    |started_at| crate::domain::report::ExecutionTelemetry::PartialInvocation {
                        started_at,
                    },
                )
        });
    // A deferred-tool dead-end: the harness completed cleanly (exit 0) but only
    // *deferred* a builtin tool call instead of running it (Claude Code bridge
    // deployments — issue #1114). It exits 0, so it is not caught by the non-zero
    // classification below; detect it from the output shape and give it a distinct
    // `tool_deferred` kind + an actionable `error`, rather than letting it look
    // like an empty/invalid answer. Checked for any run that produced output.
    let deferred = match capture.status {
        Status::Ok | Status::Nonzero => signals::detect_deferred_tool(&capture.stdout),
        _ => None,
    };
    // Classify only an actual non-zero run: timeouts/spawn failures already carry
    // a oneharness-generated `error`, and `status` explains them. A detected
    // deferral is more specific and actionable, so it wins over a coarse match.
    let provider_failure = match capture.status {
        Status::Ok | Status::Nonzero => {
            signals::detect_harness_provider_failure(failure_dialect(spec), &capture.stdout)
        }
        _ => None,
    };
    let failure = match (&deferred, provider_failure, capture.status) {
        (Some(_), _, _) => Some(signals::FailureReading {
            kind: signals::FailureKind::ToolDeferred,
            source: "stdout".to_string(),
            detail: None,
        }),
        (None, Some(failure), _) => Some(failure),
        (None, None, Status::Nonzero) => signals::classify_harness_failure(
            failure_dialect(spec),
            &capture.stdout,
            &capture.stderr,
        ),
        (None, None, _) => None,
    };
    // A harness that refused a resume target it does not hold before it
    // answered the billing gate sent no prompt and verified no credential
    // either way: the session is what is missing, not the billing.
    let missing_session = capture.error.as_deref() == Some("billing")
        && failure
            .as_ref()
            .is_some_and(|f| f.kind == signals::FailureKind::SessionNotFound)
        && !crate::domain::billing::claude_billing_answered(&capture.stdout);
    let billing_error = if missing_session {
        None
    } else {
        capture.error.clone()
    };
    let failure = if billing_error.as_deref() == Some("billing") {
        Some(signals::FailureReading {
            kind: signals::FailureKind::Billing,
            source: "billing".to_string(),
            detail: None,
        })
    } else {
        failure
    };
    let (failure_kind, failure_kind_source, failure_detail) = match failure {
        Some(f) => (Some(f.kind), Some(f.source), f.detail),
        None => (None, None, None),
    };
    // A deferral produced no answer, so surface an actionable `error` in place of
    // the harness's (absent) one — even though the process exited 0.
    let error = match &deferred {
        Some(d) => Some(deferred_tool_error(spec.id, d.tool.as_deref())),
        None if capture.status == Status::Timeout => capture
            .error
            .as_ref()
            .map(|why| format!("harness `{}` hit its oneharness deadline: {why}", spec.id)),
        // A refusal the provider stated in machine-readable terms says more than
        // the exit code does, and a non-zero run has no oneharness-generated
        // `error` of its own to displace. Carrying it here is what puts the cause
        // in front of the caller — and, through the fallback block, in front of a
        // supervisor — instead of leaving it in stdout to be rediscovered.
        None => failure_detail
            .as_ref()
            .map(|detail| refusal_error(spec.id, detail))
            .or(billing_error.map(|error| {
                if error == "billing" {
                    crate::domain::billing::started_billing_end(spec.id, &capture.stdout)
                        .error(spec.id)
                } else {
                    error
                }
            })),
    };
    RunResult {
        domain: None,
        text_chars: None,
        harness: spec.id.to_string(),
        variant: None,
        harness_id: spec.id.to_string(),
        bin,
        available: true,
        status: capture.status,
        prompt,
        model,
        observed_model: None,
        exit_code: capture.exit_code,
        duration_ms: capture.duration_ms,
        telemetry,
        command,
        output_format,
        text,
        text_source,
        usage,
        usage_source,
        calls: None,
        diagnostics: Vec::new(),
        overlay_env: std::collections::BTreeMap::new(),
        overlay_timings: None,
        codex_reindex: None,
        startup: capture.startup,
        skills: Vec::new(),
        session_id,
        events: normalized_events,
        events_source,
        skills_invoked: None,
        structured,
        schema_valid,
        schema_attempts,
        schema_error,
        failure_kind,
        work: None,
        failure_kind_source,
        stdout: capture.stdout.clone(),
        stderr: capture.stderr.clone(),
        error,
    }
    .with_work_evidence()
}

/// The `error` for a refusal the provider stated in machine-readable terms:
/// oneharness names the harness that refused, then quotes the provider's own
/// object **verbatim** (`{"input_error_code":"input_too_large","max_chars":…}`).
/// Quoted rather than paraphrased because a caller acts on the code and the
/// numbers — shard the input to `max_chars`, pick a candidate with the room —
/// and a rewording would be oneharness inventing a contract the provider owns.
fn refusal_error(harness_id: &str, detail: &str) -> String {
    format!("harness `{harness_id}` refused the request before running it: {detail}")
}

/// The actionable `error` for a deferred-tool dead-end (issue #1114): the harness
/// deferred `tool` (when named) instead of executing it, so the run produced
/// nothing. Names the cause (a bridged/managed deployment) and the way out.
fn deferred_tool_error(harness_id: &str, tool: Option<&str>) -> String {
    let what = match tool {
        Some(name) => format!("a `{name}` tool call"),
        None => "a builtin tool call".to_string(),
    };
    format!(
        "harness `{harness_id}` deferred {what} instead of executing it, so the run produced no \
         result — you appear to be in a bridged/managed deployment where builtin tools are \
         deferred (empty `tengu_non_deferrable_builtins`). Tool-using runs need a deployment that \
         executes tools inline: run from a standalone environment/CI, or select a harness that \
         executes tools inline."
    )
}

/// Everything needed to (re)build one harness's argv, retained so the
/// structured-output loop can re-run it with a feedback prompt. Holds owned
/// data because the retry closure runs on the runner's worker threads.
struct HarnessPlan {
    spec: &'static HarnessSpec,
    bin: String,
    model: Option<String>,
    system: Option<String>,
    resume: Option<String>,
    fork: bool,
    mode: PermissionMode,
    output_format: OutputFormat,
    /// How a schema run's schema reaches the harness: its native flag, inline
    /// or from the file it reads (so the prompt is left alone), or else the
    /// schema instruction appended to the prompt.
    schema_route: SchemaRoute,
    base_prompt: String,
    /// Config `args` + CLI passthrough, appended verbatim after the built argv.
    extra: Vec<String>,
    /// Native system file (Claude Code's appended one, or any harness's
    /// replacing knob under `replace_system`), materialized before spawning or
    /// symbolic for a dry run. Absent for folded systems or no supplied system;
    /// a [`PlannedSystemFile::Replace`] is never also folded into the prompt.
    system_file: Option<PlannedSystemFile>,
    /// How the user prompt reaches the harness. [`PromptDelivery::Stdin`] (a
    /// prompt on a stdin-capable harness) makes `build` omit the
    /// positional and return the assembled prompt as [`BuiltCommand::stdin`];
    /// [`PromptDelivery::ControlStream`] (a `--control` run) makes it the first
    /// frame or HTTP turn payload the control channel writes. The planner
    /// replaces [`PromptDelivery::Argv`] before any registry-supported run.
    delivery: PromptDelivery,
    /// The identity's resolved `plugins` opt-in ([`FileConfig::plugins_for`]),
    /// carried apart from `extra` so a variant's own `args` cannot drop it.
    plugins: bool,
    /// The identity's resolved `apps` opt-in ([`FileConfig::apps_for`]),
    /// carried apart from `extra` like `plugins`.
    apps: bool,
    /// The identity's resolved `skip_git_repo_check`
    /// ([`FileConfig::skip_git_repo_check_for`]), carried apart from `extra`
    /// like `plugins`.
    skip_git_repo_check: bool,
    /// The identity's resolved `analytics` ([`FileConfig::analytics_for`]),
    /// carried apart from `extra` like `plugins`.
    analytics: bool,
    /// The shared model catalog this launch reads
    /// ([`model_catalog::resolve`]), or `None` for Codex's own fetch.
    model_catalog: Option<PathBuf>,
    /// The lean `tool_set`, carried to [`BuildCtx::tools`].
    tools: Option<Vec<lean::ToolClass>>,
    /// The run-level allowlist's Claude Code grant, carried to
    /// [`BuildCtx::allowed_tools`]; `None` for every other harness.
    allowed_tools: Option<grant::ClaudeGrant>,
    /// The unit's images, labelled and cut for its harness; empty for a run
    /// without images or a harness that takes none.
    images: Vec<lean::ImagePart>,
    /// How [`HarnessPlan::images`] reach the harness.
    image_delivery: ImageDelivery,
    /// Where in `extra` a path-taking harness's image args go: after the lean
    /// args, ahead of every caller-supplied one.
    image_args_at: usize,
}

/// The planned file a unit's system text rides ([`HarnessPlan::system_file`]),
/// the owned twin of [`SystemFile`]: one value, so a replace run always names
/// the file its replacing knob reads.
#[derive(Debug, Clone, PartialEq, Eq)]
enum PlannedSystemFile {
    /// Appended to the harness's own system prompt.
    Append(String),
    /// Replaces the harness's own system prompt, on its replacing knob.
    Replace(String),
}

impl PlannedSystemFile {
    fn as_ctx(&self) -> SystemFile<'_> {
        match self {
            PlannedSystemFile::Append(path) => SystemFile::Append(path),
            PlannedSystemFile::Replace(path) => SystemFile::Replace(path),
        }
    }
}

/// How a schema run's schema reaches the harness ([`HarnessPlan::schema_route`]).
#[derive(Debug, Clone, PartialEq, Eq)]
enum SchemaRoute {
    /// The schema instruction appended to the prompt (no native path).
    Prompt,
    /// Inline on the harness's native flag (Claude Code's `--json-schema`).
    Inline,
    /// The file the harness's native flag reads (codex's `--output-schema`).
    File(String),
}

/// The result of building one attempt: the argv to spawn and, when the prompt is
/// delivered off the argv, the bytes to pipe to stdin.
struct BuiltCommand {
    argv: Vec<String>,
    stdin: Option<String>,
    /// The fully assembled prompt (mode instruction + schema/retry additions).
    /// A control-enabled run delivers it as the first stdin frame rather than an
    /// argv positional, so it needs the same text the argv would have carried.
    prompt: String,
}

impl HarnessPlan {
    /// Whether the system text is folded into the user prompt: for a harness
    /// whose system rides the prompt, unless it rides a replacing knob.
    fn folds_system(&self) -> bool {
        self.spec.large_input.system_rides_prompt
            && !matches!(self.system_file, Some(PlannedSystemFile::Replace(_)))
    }

    /// Build the argv (and any stdin payload) for one attempt. `schema` drives
    /// structured output: non-native harnesses get the schema instruction appended
    /// to the prompt, native ones get it on the flag. `feedback` (the prior answer
    /// + validation errors) is appended on a retry so the model can correct itself.
    ///
    /// Under [`PromptDelivery::Stdin`] the assembled prompt is returned as
    /// [`BuiltCommand::stdin`] instead of riding the argv (the adapter omits the
    /// positional), with the system prompt folded in for a harness whose system
    /// rides the prompt ([`LargeInput::system_rides_prompt`]) — so the bytes the
    /// fold separators come from `prompt_with_system_text`. Under
    /// [`PromptDelivery::ControlStream`] the adapter also omits the positional,
    /// and [`BuiltCommand::prompt`] is what the control channel writes as its
    /// first frame.
    fn build(&self, schema: Option<&Schema>, feedback: Option<(&str, &[String])>) -> BuiltCommand {
        let mut prompt = self.base_prompt.clone();
        // A mode that synthesizes a behavioral posture from an instruction
        // (Codex's `plan`) prepends it so it frames the task. Single-line +
        // space-joined, matching the structured-output convention, so the prompt
        // argument stays newline-free for a `.cmd`-shim harness on Windows.
        if let Some(instruction) = self.spec.mode(self.mode).and_then(|m| m.instruction) {
            prompt = format!("{instruction} {prompt}");
        }
        if let Some(sch) = schema {
            // Join with a space, not a newline: the structured-output additions
            // must keep the prompt argument newline-free so it can still be passed
            // to a `.bat`/`.cmd` harness shim on Windows (Rust's std rejects an
            // argument with `\n`/`\r` there — see `structured::prompt_instruction`).
            if self.schema_route == SchemaRoute::Prompt {
                prompt.push(' ');
                prompt.push_str(&structured::prompt_instruction(sch.as_text()));
            }
            if let Some((previous, errors)) = feedback {
                prompt.push(' ');
                prompt.push_str(&structured::retry_instruction(
                    sch.as_text(),
                    previous,
                    errors,
                ));
            }
        }
        // Registry folding preserves the six existing prependers' separators;
        // Goose deliberately shares that user-turn route. Claude's system stays
        // in its separate native file slot.
        // A harness whose input admits no text between its images reads every
        // label, numbered in attachment order, at the head of its prompt.
        let mut extra = self.extra.clone();
        if let ImageDelivery::Files(files) = &self.image_delivery {
            let attached: Vec<lean::AttachedImage> = self
                .images
                .iter()
                .zip(files)
                .enumerate()
                .map(|(index, (part, file))| lean::AttachedImage::new(part, file.path(index)))
                .collect();
            prompt = lean::labelled_prompt(&attached, &prompt);
            let at = self.image_args_at.min(extra.len());
            extra.splice(at..at, lean::image_args(self.spec.id, &attached));
        }
        let stdin = if self.delivery.is_message_frame() {
            Some(lean::claude_image_frame(&prompt, &self.images))
        } else if self.delivery.is_stdin_blob() {
            Some(if self.folds_system() {
                harness::prompt_with_system_text(self.system.as_deref(), &prompt)
            } else {
                prompt.clone()
            })
        } else {
            None
        };
        let ctx = BuildCtx {
            bin: &self.bin,
            prompt: &prompt,
            model: self.model.as_deref(),
            system: self.system.as_deref(),
            resume: self.resume.as_deref(),
            fork: self.fork,
            mode: self.mode,
            output_format: self.output_format,
            schema: match (&self.schema_route, schema) {
                (SchemaRoute::Inline, Some(sch)) => Some(NativeSchemaArg::Inline(sch.as_text())),
                (SchemaRoute::File(path), Some(_)) => Some(NativeSchemaArg::File(path)),
                _ => None,
            },
            system_file: self.system_file.as_ref().map(PlannedSystemFile::as_ctx),
            delivery: self.delivery,
            plugins: self.plugins,
            apps: self.apps,
            skip_git_repo_check: self.skip_git_repo_check,
            analytics: self.analytics,
            model_catalog: self.model_catalog.as_deref(),
            tools: self.tools.as_deref(),
            allowed_tools: self.allowed_tools.as_ref(),
        };
        let argv = harness::argv_with_caller_args(self.spec, &ctx, &extra);
        let prompt = if self.delivery.is_control_stream() && self.folds_system() {
            harness::prompt_with_system_text(self.system.as_deref(), &prompt)
        } else {
            prompt
        };
        BuiltCommand {
            argv,
            stdin,
            prompt,
        }
    }
}

/// Decide whether to re-run one harness under the structured-output loop. Returns
/// the next attempt's argv when the response failed validation and retries
/// remain, else `None`. `attempt` is the number of runs completed so far.
fn retry_decision(
    plan: &HarnessPlan,
    schema: &Schema,
    attempt: u32,
    max_retries: u32,
    capture: &Capture,
) -> Option<NextRun> {
    // Only a run that produced output can be validated; a timeout / spawn error
    // is not a validation failure and re-running it would just burn the budget.
    if !matches!(capture.status, Status::Ok | Status::Nonzero) {
        return None;
    }
    // A deferred-tool dead-end (issue #1114) is deterministic — the deployment
    // will defer again on every retry — so re-prompting only burns real model
    // calls without ever producing a value. Stop immediately; the result carries
    // the `tool_deferred` classification either way.
    if signals::detect_deferred_tool(&capture.stdout).is_some() {
        return None;
    }
    let answer = normalize::extract(&capture.stdout, plan.output_format).map(|e| e.text);
    let check = structured::check(
        schema,
        plan.spec.native_schema,
        answer.as_deref().unwrap_or(""),
        &capture.stdout,
    );
    if check.is_valid() || attempt > max_retries {
        return None;
    }
    // Feed back what the harness actually said (its extracted answer, else the
    // raw stdout) so the correction prompt is grounded in its own output. The
    // rebuild reuses the unit's delivery (a stdin prompt re-prompts via stdin).
    let previous = match &answer {
        Some(text) if !text.is_empty() => text.clone(),
        _ => capture.stdout.trim().to_string(),
    };
    let built = plan.build(Some(schema), Some((&previous, &check.errors)));
    Some(NextRun {
        argv: built.argv,
        stdin: built.stdin,
    })
}

/// Initial and maximum delay for same-candidate Codex overload retries. The
/// exponential is saturated and capped, so every wait remains bounded even for
/// an unusually large configured retry count.
const SERVER_OVERLOADED_BACKOFF_INITIAL_MS: u64 = 100;
const SERVER_OVERLOADED_BACKOFF_MAX_MS: u64 = 1_000;
const SERVER_OVERLOADED_BACKOFF_INITIAL: Duration =
    Duration::from_millis(SERVER_OVERLOADED_BACKOFF_INITIAL_MS);
const SERVER_OVERLOADED_BACKOFF_MAX: Duration =
    Duration::from_millis(SERVER_OVERLOADED_BACKOFF_MAX_MS);

fn server_overloaded_retry_after_backoff(
    plan: &HarnessPlan,
    attempt: u32,
    max_retries: u32,
    capture: &Capture,
    schema: Option<&Schema>,
) -> Option<NextRun> {
    if attempt > max_retries || !is_server_overloaded_without_work(plan, capture) {
        return None;
    }
    server_overloaded_backoff(attempt);
    let built = plan.build(schema, None);
    Some(NextRun {
        argv: built.argv,
        stdin: built.stdin,
    })
}

fn is_server_overloaded_without_work(plan: &HarnessPlan, capture: &Capture) -> bool {
    if !matches!(capture.status, Status::Ok | Status::Nonzero) {
        return false;
    }
    let failure =
        signals::detect_harness_provider_failure(failure_dialect(plan.spec), &capture.stdout);
    if failure.map(|failure| failure.kind) != Some(signals::FailureKind::ServerOverloaded) {
        return false;
    }
    let billed_work = signals::extract_usage(&capture.stdout)
        .is_some_and(|reading| reading.usage.reports_billed_work());
    let used_tools = events::extract_events(&capture.stdout, plan.output_format)
        .is_some_and(|reading| reading.events.iter().any(ActionEvent::is_tool_activity));
    // On Codex, normalized text comes only from an agent-message item; the
    // terminal overload object's diagnostic is not an answer. Retrying after
    // an emitted answer could repeat work even when usage was not reported.
    let produced_answer = normalize::extract(&capture.stdout, plan.output_format)
        .is_some_and(|reading| !reading.text.is_empty());
    !billed_work && !used_tools && !produced_answer
}

fn server_overloaded_backoff(attempt: u32) {
    std::thread::sleep(server_overloaded_backoff_duration(attempt));
}

fn server_overloaded_backoff_duration(attempt: u32) -> Duration {
    let shift = attempt.saturating_sub(1).min(31);
    let millis = SERVER_OVERLOADED_BACKOFF_INITIAL
        .as_millis()
        .saturating_mul(1u128 << shift)
        .min(SERVER_OVERLOADED_BACKOFF_MAX.as_millis()) as u64;
    Duration::from_millis(millis)
}

/// Load and compile the structured-output schema, if one was requested. A
/// `--schema` path is relative to the process's working directory; a config
/// `schema_file` is relative to the project directory (where config was
/// discovered), mirroring how each source is written.
fn load_schema(
    args: &RunRequest,
    cfg: &crate::domain::config::FileConfig,
    project_start: &std::path::Path,
) -> Result<Option<Schema>, OneharnessError> {
    let path = if let Some(p) = &args.schema {
        p.clone()
    } else if let Some(rel) = &cfg.schema_file {
        project_start.join(rel)
    } else {
        return Ok(None);
    };
    let text = std::fs::read_to_string(&path).map_err(|source| OneharnessError::SchemaFile {
        path: path.display().to_string(),
        source,
    })?;
    Schema::compile(&text)
        .map(Some)
        .map_err(OneharnessError::Schema)
}

/// A harness "failed" when it ran and did not exit cleanly, when it could not be
/// spawned, when it was cancelled before finishing (no answer, whoever asked for
/// the stop), when — under `--require-available` — it was skipped as missing, when
/// a structured-output run never produced a schema-conforming answer (a run you
/// asked for JSON from and didn't get is a failure, regardless of exit code), or
/// when it dead-ended by deferring a tool call (`tool_deferred`) — a clean exit
/// that nonetheless did no useful work (issue #1114).
fn is_failure(
    status: Status,
    available: bool,
    require_available: bool,
    schema_valid: Option<bool>,
    failure_kind: Option<signals::FailureKind>,
) -> bool {
    if schema_valid == Some(false) {
        return true;
    }
    if failure_kind.is_some() {
        return true;
    }
    match status {
        Status::Nonzero | Status::Timeout | Status::SpawnError | Status::Cancelled => true,
        Status::Skipped => require_available && !available,
        Status::Ok | Status::Planned => false,
    }
}

fn exit_code(results: &[RunResult], require_available: bool) -> i32 {
    let failed = results.iter().any(|r| {
        is_failure(
            r.status,
            r.available,
            require_available,
            r.schema_valid,
            r.failure_kind,
        )
    });
    if failed {
        EXIT_FAILURE
    } else {
        EXIT_OK
    }
}

/// Resolve the prompt list, in order: every `--prompt` value, then every
/// `--prompt-file` (each file read whole as one prompt; `-` reads stdin once).
/// More than one prompt makes this a batch run. Empty is a usage error.
fn resolve_prompts(args: &RunRequest) -> Result<Vec<String>, OneharnessError> {
    let mut prompts: Vec<String> = args.prompt.clone();
    // stdin can be consumed only once; reading it twice would block/return empty.
    let stdin_count = args.prompt_file.iter().filter(|p| *p == "-").count();
    if stdin_count > 1 {
        return Err(OneharnessError::MultipleStdinPrompts { count: stdin_count });
    }
    for path in &args.prompt_file {
        if path == "-" {
            let mut buf = String::new();
            std::io::Read::read_to_string(&mut std::io::stdin(), &mut buf).map_err(|source| {
                OneharnessError::PromptFile {
                    path: "<stdin>".to_string(),
                    source,
                }
            })?;
            prompts.push(buf);
        } else {
            let text =
                std::fs::read_to_string(path).map_err(|source| OneharnessError::PromptFile {
                    path: path.clone(),
                    source,
                })?;
            prompts.push(text);
        }
    }
    if prompts.is_empty() {
        return Err(OneharnessError::NoPrompt);
    }
    Ok(prompts)
}

/// Resolve the effective system prompt from the mutually-exclusive `--system`
/// (inline argv) and `--system-file` (file, or `-` for stdin). `--system-file` is
/// the argv-limit escape hatch mirroring `--prompt-file`: a system prompt too
/// large for a single argv string trips `E2BIG` at spawn, so it is read from a
/// file instead. Returns `None` when neither flag is set, so the caller's config
/// `system` fallback applies. The `-`/stdin collision with `--prompt-file -` is
/// guarded before any read, so this never double-consumes stdin.
fn resolve_system(args: &RunRequest) -> Result<Option<String>, OneharnessError> {
    if let Some(text) = &args.system {
        return Ok(Some(text.clone()));
    }
    let Some(path) = &args.system_file else {
        return Ok(None);
    };
    let text = if path == "-" {
        let mut buf = String::new();
        std::io::Read::read_to_string(&mut std::io::stdin(), &mut buf).map_err(|source| {
            OneharnessError::SystemFile {
                path: "<stdin>".to_string(),
                source,
            }
        })?;
        buf
    } else {
        std::fs::read_to_string(path).map_err(|source| OneharnessError::SystemFile {
            path: path.clone(),
            source,
        })?
    };
    Ok(Some(text))
}

/// A batch run (more than one prompt) fans **one** harness over the prompts so
/// they share a provider cache prefix, which is per harness/model/tools — so it
/// requires exactly one selected harness — and is a fresh fan-out rather than a
/// session continuation, so it cannot combine with `--resume`/`--fork`. Both are
/// usage errors caught before anything spawns.
fn validate_batch(
    specs: &[&'static HarnessSpec],
    resume_or_fork: bool,
) -> Result<(), OneharnessError> {
    if specs.len() != 1 {
        return Err(OneharnessError::BatchMultipleHarnesses {
            count: specs.len(),
            selected: specs.iter().map(|s| s.id).collect::<Vec<_>>().join(", "),
        });
    }
    if resume_or_fork {
        return Err(OneharnessError::BatchResume);
    }
    Ok(())
}

/// Write each result's raw stdout/stderr to `<dir>/<harness>.{stdout,stderr}`.
/// Lets consumers (e.g. allowlister's e2e scripts) read the transcript from files
/// without a JSON parser, preserving their existing `$stream`/`$stream.err`
/// contract.
fn write_output_dir(dir: &std::path::Path, results: &[RunResult]) -> Result<(), OneharnessError> {
    std::fs::create_dir_all(dir).map_err(|source| OneharnessError::OutputDir {
        path: dir.display().to_string(),
        source,
    })?;
    // On a batch run every result is the same harness, so a bare `<harness>`
    // stem would overwrite itself. Disambiguate with the index whenever a harness
    // id repeats; unique ids (the ordinary `--all` case) keep their plain name.
    let counts = results.iter().fold(
        std::collections::HashMap::<&str, usize>::new(),
        |mut m, r| {
            *m.entry(r.harness.as_str()).or_default() += 1;
            m
        },
    );
    for (index, result) in results.iter().enumerate() {
        let stem = if counts.get(result.harness.as_str()).copied().unwrap_or(0) > 1 {
            format!("{}-{index}", result.harness)
        } else {
            result.harness.clone()
        };
        for (suffix, contents) in [("stdout", &result.stdout), ("stderr", &result.stderr)] {
            let path = dir.join(format!("{stem}.{suffix}"));
            std::fs::write(&path, contents).map_err(|source| OneharnessError::OutputDir {
                path: path.display().to_string(),
                source,
            })?;
        }
    }
    Ok(())
}

/// Resume is stateful and single-session: it requires exactly one selected
/// harness, and that harness must support continuation. Both are usage errors,
/// caught before any process is spawned (`--all` is already excluded by clap).
fn validate_resume(
    resume: Option<&str>,
    specs: &[&'static HarnessSpec],
) -> Result<(), OneharnessError> {
    if resume.is_none() {
        return Ok(());
    }
    if specs.len() != 1 {
        return Err(OneharnessError::ResumeMultipleHarnesses {
            count: specs.len(),
            selected: specs.iter().map(|s| s.id).collect::<Vec<_>>().join(", "),
        });
    }
    let spec = specs[0];
    if !spec.supports_resume {
        return Err(OneharnessError::ResumeUnsupported {
            id: spec.id.to_string(),
            supported: harness::all()
                .iter()
                .filter(|s| s.supports_resume)
                .map(|s| s.id)
                .collect::<Vec<_>>()
                .join(", "),
        });
    }
    Ok(())
}

/// `--fork` branches a new session from the resumed one instead of appending. It
/// implies `--resume` (clap-enforced), so the single-harness constraint is already
/// guaranteed by [`validate_resume`]; the only extra check is that the selected
/// harness can actually fork — otherwise it is a usage error, never a silent
/// linear resume. Caught before any process is spawned.
fn validate_fork(fork: bool, specs: &[&'static HarnessSpec]) -> Result<(), OneharnessError> {
    if !fork {
        return Ok(());
    }
    // clap guarantees `--fork` implies `--resume`, and `validate_resume` already
    // proved exactly one harness; guard defensively all the same.
    let Some(spec) = specs.first() else {
        return Ok(());
    };
    if !spec.supports_fork {
        return Err(OneharnessError::ForkUnsupported {
            id: spec.id.to_string(),
            supported: harness::all()
                .iter()
                .filter(|s| s.supports_fork)
                .map(|s| s.id)
                .collect::<Vec<_>>()
                .join(", "),
        });
    }
    Ok(())
}

/// Resolve the effective approval mode. Precedence, highest first: CLI `--mode`,
/// then the CLI `--bypass` / `--no-bypass` shorthands, then config `mode`, then
/// the legacy config `bypass` boolean, then the built-in default — `default`
/// (the harness's normal permission posture, mapped to its cleanest
/// non-interactive variant), *not* bypass: bypass is the opt-in.
fn resolve_mode(args: &RunRequest, cfg: &crate::domain::config::FileConfig) -> PermissionMode {
    if let Some(m) = args.mode {
        m
    } else if let Some(m) = cfg.mode {
        m
    } else {
        // Legacy `bypass = true/false` maps to bypass/default; unset → default.
        cfg.bypass
            .map(PermissionMode::from_bypass)
            .unwrap_or(PermissionMode::Default)
    }
}

/// Refuse — before any process is spawned — a mode a selected harness *cannot
/// express*: there is no command to build for it, so it is a loud usage error
/// ([`OneharnessError::ModeUnsupported`]) rather than a silent downgrade. A mode
/// that is supported but might *block on a prompt* headlessly is not refused
/// here — see [`hang_prone`] (it is warned about and run with the approval-wait
/// safety deadline). Reports the first offending harness, mirroring `validate_resume`.
fn validate_modes(
    mode: PermissionMode,
    specs: &[&'static HarnessSpec],
) -> Result<(), OneharnessError> {
    for spec in specs {
        if spec.mode(mode).is_none() {
            return Err(OneharnessError::ModeUnsupported {
                id: spec.id.to_string(),
                mode: mode.as_str().to_string(),
                supported: spec
                    .modes
                    .iter()
                    .map(|m| m.mode.as_str())
                    .collect::<Vec<_>>()
                    .join(", "),
            });
        }
    }
    Ok(())
}

/// Refuse — before anything spawns — a reasoning/effort setting for a selected
/// harness that has no headless argv surface for it ([`HarnessSpec::reasoning`]
/// is `None`): there is nothing to deliver it through, so it is a loud usage
/// error ([`OneharnessError::ReasoningUnsupported`]) rather than a silent drop.
/// Resolves the effective value per harness exactly as the run does (CLI
/// `--reasoning` beats config `[harness.<id>]`/top-level `reasoning`), so a
/// value scoped to a capable harness never trips one that isn't selected for it.
fn validate_reasoning(
    args: &RunRequest,
    cfg: &crate::domain::config::FileConfig,
    specs: &[&'static HarnessSpec],
) -> Result<(), OneharnessError> {
    for spec in specs {
        let set = args.reasoning.is_some() || cfg.reasoning_for(spec.id).is_some();
        if set && spec.reasoning.is_none() {
            return Err(OneharnessError::ReasoningUnsupported {
                id: spec.id.to_string(),
                supported: harness::all()
                    .iter()
                    .filter(|h| h.reasoning.is_some())
                    .map(|h| h.id)
                    .collect::<Vec<_>>()
                    .join(", "),
            });
        }
    }
    Ok(())
}

/// The selected harnesses for which `mode` is supported but would block on an
/// interactive approval prompt headlessly (`ModeHeadless::Hangs`). The caller
/// warns about each (unless `--permit-prompts`) but still runs them with the
/// approval-wait safety deadline when the caller omitted a timeout.
fn hang_prone(mode: PermissionMode, specs: &[&'static HarnessSpec]) -> Vec<&'static str> {
    specs
        .iter()
        .filter(|spec| {
            spec.mode(mode)
                .is_some_and(|m| m.headless == ModeHeadless::Hangs)
        })
        .map(|spec| spec.id)
        .collect()
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum TimeoutPolicy {
    Ordinary,
    ApprovalWaitSafety,
}

fn timeout_policy(spec: &HarnessSpec, mode: PermissionMode) -> TimeoutPolicy {
    if spec
        .mode(mode)
        .is_some_and(|mode| mode.headless == ModeHeadless::Hangs)
    {
        TimeoutPolicy::ApprovalWaitSafety
    } else {
        TimeoutPolicy::Ordinary
    }
}

fn effective_timeout(
    requested: Option<u64>,
    policy: TimeoutPolicy,
) -> Result<Duration, OneharnessError> {
    let seconds = requested.unwrap_or(match policy {
        TimeoutPolicy::Ordinary => 0,
        TimeoutPolicy::ApprovalWaitSafety => APPROVAL_WAIT_TIMEOUT_SECS,
    });
    let timeout = Duration::from_secs(seconds);
    if !timeout.is_zero() && Instant::now().checked_add(timeout).is_none() {
        return Err(OneharnessError::TimeoutOutOfRange { seconds });
    }
    Ok(timeout)
}

pub(crate) fn parse_env(values: &[String]) -> Result<Vec<(String, String)>, OneharnessError> {
    values
        .iter()
        .map(|v| {
            v.split_once('=')
                .filter(|(k, _)| !k.is_empty())
                .map(|(k, val)| (k.to_string(), val.to_string()))
                .ok_or_else(|| OneharnessError::BadEnv(v.clone()))
        })
        .collect()
}

/// One unit's run-level allowlist, resolved and planned for its harness.
/// Each applying variant carries what its delivery needs, so a Codex grant
/// cannot exist without the real home its overlay links into.
enum UnitGrant {
    /// No run-level rule for this unit: the run is exactly as without.
    None,
    /// The grant is withheld, and this diagnostic says why.
    Withheld(lean::Diagnostic),
    /// No rule is one the harness can express; nothing reaches it.
    Unexpressible(lean::Diagnostic),
    /// Claude Code's `--allowedTools` entries. Like every applying variant,
    /// Unix only: on Windows the platform withholds the grant.
    #[cfg(unix)]
    Claude {
        grant: grant::ClaudeGrant,
        statement: Option<String>,
    },
    /// A sealed Codex turn's grant: the resolved rules its guard enforces
    /// over every shell command, with no rules file written.
    SealedCodex {
        statement: Option<String>,
        rules: Vec<grant::ResolvedRule>,
    },
    /// A Codex grant, applied through an overlay of `real_home`.
    #[cfg(unix)]
    Codex {
        grant: grant::CodexGrant,
        statement: Option<String>,
        unmapped: Option<lean::Diagnostic>,
        real_home: PathBuf,
    },
}

/// What `--print-command` shows in place of the per-run settings file a
/// run inside or beside a declared domain would write.
const PLANNED_ISOLATION: &str = "<domain-settings>";

/// The `codex exec` flag that runs hooks without their persisted trust, which
/// `codex app-server` does not take.
const HOOK_TRUST_FLAG: &str = "--dangerously-bypass-hook-trust";

/// The flags that have `spec`'s harness load a hooks file nobody reviewed:
/// the registry's probe-verified opt-in for the mock hook, reused for the
/// guard, each flag with the value that follows it.
fn hook_flags(spec: &HarnessSpec) -> Vec<&'static [&'static str]> {
    let Some(MockDelivery::ProjectHooks { extra_args }) = spec.mock_delivery else {
        return Vec::new();
    };
    let mut flags = Vec::new();
    let mut rest = extra_args;
    while !rest.is_empty() {
        let takes_value = rest.get(1).is_some_and(|next| !next.starts_with('-'));
        let (flag, after) = rest.split_at(1 + usize::from(takes_value));
        flags.push(flag);
        rest = after;
    }
    flags
}

/// The per-run overlay of one Codex unit: the run-level grant's rules, a
/// declared domain's isolation, or both, over one real home.
#[cfg(unix)]
struct CodexOverlayPlan {
    rules: String,
    real_home: PathBuf,
    /// A sealed turn's `hooks.json`, in place of the link to its home's own.
    hooks: Option<serde_json::Value>,
}

#[cfg(unix)]
impl CodexOverlayPlan {
    /// The overlay a unit needs, if any: a sealed turn's for its isolation,
    /// over its sealed home, and an unsealed one's for its grant alone.
    fn of(
        grant: &UnitGrant,
        isolation: Option<&crate::io::confidentiality::RunIsolation>,
        sealed_home: Option<&PathBuf>,
    ) -> Option<Self> {
        let (mut rules, real_home) = match (grant, sealed_home) {
            (_, Some(home)) => {
                isolation?;
                (String::new(), home.clone())
            }
            (
                UnitGrant::Codex {
                    grant, real_home, ..
                },
                None,
            ) => (grant.rules().to_string(), real_home.clone()),
            _ => return None,
        };
        if let Some(isolation) = isolation {
            rules.push_str(&isolation.codex_rules());
        }
        Some(Self {
            rules,
            real_home,
            hooks: isolation.and_then(|isolation| isolation.codex_hooks(grant.sealed_rules())),
        })
    }
}

impl UnitGrant {
    /// The rules a sealed Codex turn's guard holds its shell commands to.
    fn sealed_rules(&self) -> &[grant::ResolvedRule] {
        match self {
            UnitGrant::SealedCodex { rules, .. } => rules,
            _ => &[],
        }
    }

    fn statement(&self) -> Option<&str> {
        match self {
            #[cfg(unix)]
            UnitGrant::Claude { statement, .. } | UnitGrant::Codex { statement, .. } => {
                statement.as_deref()
            }
            UnitGrant::SealedCodex { statement, .. } => statement.as_deref(),
            UnitGrant::None | UnitGrant::Withheld(_) | UnitGrant::Unexpressible(_) => None,
        }
    }

    fn claude(&self) -> Option<&grant::ClaudeGrant> {
        match self {
            #[cfg(unix)]
            UnitGrant::Claude { grant, .. } => Some(grant),
            _ => None,
        }
    }

    fn diagnostics(&self) -> Vec<lean::Diagnostic> {
        match self {
            UnitGrant::Withheld(d) | UnitGrant::Unexpressible(d) => vec![d.clone()],
            #[cfg(unix)]
            UnitGrant::Codex {
                unmapped: Some(d), ..
            } => vec![d.clone()],
            _ => Vec::new(),
        }
    }
}

/// How a unit's run-level allowlist may be applied.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum GrantPolicy {
    /// An ordinary run: a withheld grant is reported and the run goes on.
    Ordinary,
    /// A sealed run: the grant applies or the run is refused, and a Codex
    /// grant is its guard's to enforce, never a rules file.
    Sealed,
}

/// Resolve and plan the run-level allowlist for one unit, before anything is
/// spawned. Empty when the config sets none for the unit's selector — then
/// nothing is read and the plan is empty.
///
/// A `$NAME` command resolves against the environment the unit would spawn
/// with: the harness's own defaults and its mode's, the lean settings', the
/// config's `env` and the identity's `env_from`, then `--env`, with
/// `unset_env` removing a name last — the same layering the job gets.
#[allow(clippy::too_many_arguments)] // llmlint: ignore[suppressions_justified] Each argument is one input of the unit's spawn environment or identity, read at the one call site in the unit loop; a struct would only restate the loop's locals.
fn plan_unit_grant(
    policy: GrantPolicy,
    cfg: &crate::domain::config::FileConfig,
    spec: &'static HarnessSpec,
    selected_id: &str,
    mode: PermissionMode,
    project_start: &std::path::Path,
    cwd: Option<&std::path::Path>,
    lean_env: &[(String, String)],
    cli_env: &[(String, String)],
    passthrough: &[String],
) -> Result<UnitGrant, OneharnessError> {
    let rules = cfg.allowed_tools_for(selected_id);
    // A sealed Cursor entry is passed over unspawned, so it has no grant to
    // apply or withhold.
    if rules.is_empty() || (policy == GrantPolicy::Sealed && spec.id == "cursor") {
        return Ok(UnitGrant::None);
    }
    let (env, env_remove) = unit_spawn_environment(
        cfg,
        spec,
        selected_id,
        mode,
        project_start,
        lean_env,
        cli_env,
    )?;
    let lookup = |name: &str| -> Option<String> {
        if env_remove.iter().any(|removed| removed == name) {
            return None;
        }
        env.iter()
            .rev()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.clone())
            .or_else(|| std::env::var(name).ok())
    };
    let resolved = grant::resolve(rules, mode, &lookup).map_err(|refusal| {
        OneharnessError::RunAllowlistRefused {
            harness: selected_id.to_string(),
            refusal,
        }
    })?;
    let platform_reason = grant::platform_withheld_reason();
    let planned = grant::plan(spec.id, &resolved, platform_reason.as_deref());
    // A sealed run applies its allowlist or does not run: a withheld grant is
    // refused, and a Codex grant is the guard's to enforce, never a rules file
    // (a granted `prefix_rule` would run outside the sandbox).
    if policy == GrantPolicy::Sealed {
        match planned {
            grant::GrantPlan::Withheld(diagnostic) => {
                return Err(sealed_refusal(&format!(
                    "`{selected_id}` withholds the run-level allowlist: {}",
                    diagnostic.message
                )));
            }
            grant::GrantPlan::Codex { statement, .. } => {
                return Ok(UnitGrant::SealedCodex {
                    statement,
                    rules: resolved.rules().to_vec(),
                });
            }
            _ => {}
        }
    }
    // Every variant but Codex's is the plan's own; a Codex plan becomes a
    // grant only with the real home its overlay links into, and is withheld
    // when there is none.
    Ok(match planned {
        grant::GrantPlan::None => UnitGrant::None,
        grant::GrantPlan::Withheld(d) => UnitGrant::Withheld(d),
        grant::GrantPlan::Unexpressible(d) => UnitGrant::Unexpressible(d),
        // Off Unix the platform's reason withholds every plan before one can
        // apply (and on a Unix but Linux and macOS it does too), so the
        // applying arms are compiled on Unix alone.
        #[cfg(not(unix))]
        grant::GrantPlan::Claude { .. } | grant::GrantPlan::Codex { .. } => {
            let _ = (cwd, passthrough);
            UnitGrant::Withheld(grant::withheld(
                spec.id,
                &resolved,
                platform_reason.as_deref().unwrap_or_default(),
            ))
        }
        #[cfg(unix)]
        grant::GrantPlan::Claude { grant, statement } => UnitGrant::Claude { grant, statement },
        #[cfg(unix)]
        grant::GrantPlan::Codex {
            grant,
            statement,
            unmapped,
        } => {
            match codex_overlay_home_in(
                cfg,
                selected_id,
                &env,
                &env_remove,
                cwd.unwrap_or(project_start),
                passthrough,
            ) {
                Err(reason) => UnitGrant::Withheld(grant::withheld(spec.id, &resolved, &reason)),
                Ok(real_home) => UnitGrant::Codex {
                    grant,
                    statement,
                    unmapped,
                    real_home,
                },
            }
        }
    })
}

/// A unit's spawn environment: what is set, then the names removed.
type SpawnEnvironment = (Vec<(String, String)>, Vec<String>);

/// The environment a unit would spawn with, and the names removed from it:
/// the harness's own defaults and its mode's, the lean settings', the
/// config's `env` and the identity's `env_from`, then `--env`.
fn unit_spawn_environment(
    cfg: &crate::domain::config::FileConfig,
    spec: &'static HarnessSpec,
    selected_id: &str,
    mode: PermissionMode,
    project_start: &std::path::Path,
    lean_env: &[(String, String)],
    cli_env: &[(String, String)],
) -> Result<SpawnEnvironment, OneharnessError> {
    let mut env: Vec<(String, String)> = spec
        .default_env
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
    if let Some(ms) = spec.mode(mode) {
        env.extend(ms.env.iter().map(|(k, v)| (k.to_string(), v.to_string())));
    }
    env.extend(lean_env.iter().cloned());
    env.extend(variant_environment(cfg, selected_id, project_start)?);
    env.extend(cli_env.iter().cloned());
    let env_remove = cfg
        .variant_for(selected_id)
        .map_or_else(Vec::new, |variant| variant.unset_env.clone());
    Ok((env, env_remove))
}

/// The real home a Codex unit spawning with `env` can be given an overlay
/// of, or why it cannot.
#[cfg(unix)]
fn codex_overlay_home_in(
    cfg: &crate::domain::config::FileConfig,
    selected_id: &str,
    env: &[(String, String)],
    env_remove: &[String],
    cwd: &std::path::Path,
    passthrough: &[String],
) -> Result<PathBuf, String> {
    let home = lean_io::codex_home(env, env_remove, Some(cwd));
    // Every arg the launch carries that can name a login store: the
    // identity's own, then the caller's passthrough, which rides last.
    let launch_args: Vec<String> = cfg
        .args_for(selected_id)
        .iter()
        .chain(passthrough)
        .cloned()
        .collect();
    codex_overlay_home(home.as_deref(), &launch_args).map(std::path::Path::to_path_buf)
}

/// Every `-c` / `--config` override in a Codex argv, in order, as `(key,
/// value)`: the separate (`-c k=v`, `--config k=v`) and attached (`-ck=v`,
/// `--config=k=v`) spellings Codex accepts, with whitespace around `=`
/// trimmed and a quoted TOML string value unquoted.
#[cfg(unix)]
fn codex_config_overrides(args: &[String]) -> Vec<(String, String)> {
    let mut overrides = Vec::new();
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        let assignment = match arg.as_str() {
            "-c" | "--config" => args.next().map(String::as_str),
            other => other
                .strip_prefix("--config=")
                .or_else(|| other.strip_prefix("-c").filter(|rest| !rest.is_empty())),
        };
        if let Some((key, value)) = assignment.and_then(|a| a.split_once('=')) {
            let value = value.trim();
            let value = value
                .strip_prefix('"')
                .and_then(|v| v.strip_suffix('"'))
                .or_else(|| value.strip_prefix('\'').and_then(|v| v.strip_suffix('\'')))
                .unwrap_or(value);
            overrides.push((key.trim().to_string(), value.to_string()));
        }
    }
    overrides
}

/// The real home this Codex run's grant can be applied through an overlay
/// of, or why it cannot.
#[cfg(unix)]
fn codex_overlay_home<'a>(
    home: Option<&'a std::path::Path>,
    args: &[String],
) -> Result<&'a std::path::Path, String> {
    if run_overlay::overlay_root().is_none() {
        return Err(
            "there is no per-user state directory (an absolute `$XDG_STATE_HOME`, or \
             `$HOME`) of oneharness's own to make its overlay in"
                .to_string(),
        );
    }
    let Some(home) = home.filter(|home| home.is_dir()) else {
        return Err(format!(
            "its home{} does not exist, so an overlay has no login or sessions to link to",
            home.map(|h| format!(" `{}`", h.display()))
                .unwrap_or_default()
        ));
    };
    // The store the home's own config names. A config that cannot be read or
    // parsed, or names the store as anything but a string, leaves the store
    // unknown — and an unknown store may be the keyring, so the grant is
    // withheld rather than built over a login the overlay might not reach.
    let config = home.join("config.toml");
    let configured = match std::fs::read_to_string(&config) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => {
            return Err(format!(
                "its config `{}` could not be read ({error}), so where its login is stored is \
                 unknown",
                config.display()
            ))
        }
        Ok(text) => match text.parse::<toml::Table>() {
            Err(error) => {
                return Err(format!(
                    "its config `{}` is not valid TOML ({}), so where its login is stored is \
                     unknown",
                    config.display(),
                    error.message()
                ))
            }
            Ok(table) => match table.get("cli_auth_credentials_store") {
                None => None,
                Some(toml::Value::String(store)) => Some(store.clone()),
                Some(other) => {
                    return Err(format!(
                        "its config `{}` names `cli_auth_credentials_store` as {other}, not a \
                         store, so where its login is stored is unknown",
                        config.display()
                    ))
                }
            },
        },
    };
    let overridden = codex_config_overrides(args)
        .into_iter()
        .rev()
        .find_map(|(key, value)| (key == "cli_auth_credentials_store").then_some(value));
    // Only the file store (Codex's default) keeps the login where the
    // overlay's link reaches; `keyring` and `auto` may keep it in the OS
    // keyring, keyed by the home's path, and a store this release does not
    // know could keep it anywhere.
    match overridden.or(configured).as_deref() {
        None | Some("file") => Ok(home),
        Some(store @ ("keyring" | "auto")) => Err(format!(
            "its login may be stored in the OS keyring (`cli_auth_credentials_store = \"{store}\"`), \
             which Codex keys by the home's path, so an overlay home cannot reach it"
        )),
        Some(store) => Err(format!(
            "its login store `cli_auth_credentials_store = \"{store}\"` is not one an overlay is \
             known to reach (only `file` is)"
        )),
    }
}

/// A granted Codex unit's open overlay, with what finishing it needs.
#[cfg(unix)]
struct UnitOverlay {
    overlay: RunOverlay,
    home: PathBuf,
    real_home: PathBuf,
    bin: String,
    /// The unit's environment without the overlay's `CODEX_HOME`, so the
    /// repair app-server runs on the real home exactly as the identity's
    /// ungranted turn would.
    env: Vec<(String, String)>,
    env_remove: Vec<String>,
    cwd: Option<PathBuf>,
    /// A thread this run continued (`--resume` / `--session`), which the
    /// repair reads too.
    resumed: Option<String>,
    /// Why the overlay has no seeded thread index, when it has none.
    reindex: Option<CodexReindex>,
    build: Duration,
}

#[cfg(unix)]
impl UnitOverlay {
    fn launch_args() -> Vec<String> {
        [
            "app-server",
            "-c",
            "features.plugins=false",
            "-c",
            "features.apps=false",
            "-c",
            "analytics.enabled=false",
        ]
        .map(String::from)
        .to_vec()
    }

    /// Record the run's thread in the real home's index, then remove the
    /// overlay (returning what Codex wrote at its top level). Answers what
    /// the overlay cost.
    fn finish(self, session: Option<&str>) -> crate::domain::report::OverlayTimings {
        let started = Instant::now();
        let args = Self::launch_args();
        let launch = HelperLaunch {
            bin: &self.bin,
            args: &args,
            env: &self.env,
            env_remove: &self.env_remove,
            cwd: self.cwd.as_deref(),
        };
        let mut threads: Vec<String> = session.map(str::to_string).into_iter().collect();
        if let Some(resumed) = self.resumed.filter(|r| !threads.contains(r)) {
            threads.push(resumed);
        }
        // Sweep first, so a file Codex created is in the real home before the
        // repair app-server starts there.
        let build = self.build;
        let UnitOverlay { overlay, .. } = self;
        overlay.sweep_now();
        overlay.repair_threads(&launch, &threads);
        overlay.finish();
        crate::domain::report::OverlayTimings {
            build_ms: millis(build),
            teardown_ms: millis(started.elapsed()),
        }
    }
}

/// Create a granted Codex unit's overlay: its home linking `real_home`, its
/// per-run rules, and its own thread index seeded by `bin`.
#[cfg(unix)]
fn open_codex_overlay(
    plan: &CodexOverlayPlan,
    bin: &str,
    env: &[(String, String)],
    env_remove: &[String],
    cwd: Option<&std::path::Path>,
    live_root: Option<&std::path::Path>,
    cancel: &CancelToken,
) -> Result<UnitOverlay, OneharnessError> {
    let started = Instant::now();
    let failed = |source: std::io::Error| OneharnessError::RunOverlay { source };
    let mut overlay = match live_root {
        Some(root) => RunOverlay::create_in(root),
        None => RunOverlay::create(),
    }
    .map_err(failed)?;
    // A link that cannot be made fails here through the same error, dropping
    // (and so removing) the half-built overlay. The journey
    // `an_overlay_that_cannot_be_made_stops_the_run_before_anything_spawns`
    // proves that path from `create`; a filesystem that refuses a symlink
    // inside a directory oneharness has just made cannot be arranged portably.
    let real_home = plan.real_home.as_path();
    let home = overlay.codex_home(real_home, &plan.rules).map_err(failed)?;
    if let Some(hooks) = &plan.hooks {
        overlay.codex_hooks(&hooks.to_string()).map_err(failed)?;
    }
    let args = UnitOverlay::launch_args();
    let launch = HelperLaunch {
        bin,
        args: &args,
        env,
        env_remove,
        cwd,
    };
    let reindex = overlay.seed_thread_index(&launch, cancel);
    Ok(UnitOverlay {
        overlay,
        home,
        real_home: real_home.to_path_buf(),
        bin: bin.to_string(),
        env: env.to_vec(),
        env_remove: env_remove.to_vec(),
        cwd: cwd.map(std::path::Path::to_path_buf),
        resumed: None,
        reindex,
        build: started.elapsed(),
    })
}

#[cfg(unix)]
fn millis(elapsed: Duration) -> u64 {
    u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn result(status: Status, available: bool) -> RunResult {
        RunResult {
            domain: None,
            text_chars: None,
            harness: "x".into(),
            variant: None,
            harness_id: "x".into(),
            bin: "x".into(),
            available,
            status,
            prompt: None,
            model: None,
            observed_model: None,
            exit_code: None,
            duration_ms: None,
            telemetry: None,
            command: vec![],
            output_format: OutputFormat::Text,
            text: None,
            text_source: None,
            usage: Usage::default(),
            usage_source: None,
            calls: None,
            diagnostics: Vec::new(),
            overlay_env: std::collections::BTreeMap::new(),
            overlay_timings: None,
            codex_reindex: None,
            startup: None,
            skills: Vec::new(),
            session_id: None,
            events: None,
            events_source: None,
            skills_invoked: None,
            structured: None,
            schema_valid: None,
            schema_attempts: None,
            schema_error: None,
            failure_kind: None,
            work: None,
            failure_kind_source: None,
            stdout: String::new(),
            stderr: String::new(),
            error: None,
        }
    }

    #[test]
    fn a_stopped_candidate_accounts_for_itself_from_whatever_it_left() {
        // `error` first: oneharness composed it (a deadline, a refusal object)
        // and it already says the most.
        let mut r = result(Status::Timeout, true);
        r.error = Some("harness `x` hit its oneharness deadline: 1s".into());
        r.stderr = "ignored when error speaks\n".into();
        assert_eq!(
            failure_account(&r),
            "harness `x` hit its oneharness deadline: 1s"
        );
        assert_eq!(failure_envelope(&r), "status timeout");

        // A conforming-answer failure exits 0 with no error: the schema verdict
        // is the cause.
        let mut r = result(Status::Ok, true);
        r.exit_code = Some(0);
        r.schema_error = Some("\"answer\" is a required property".into());
        assert_eq!(
            failure_account(&r),
            "the answer did not conform to the schema: \"answer\" is a required property"
        );
        assert_eq!(failure_envelope(&r), "status ok, exit 0");

        // A plain non-zero exit composes no `error`, so the harness's last
        // words on stderr are what there is — blank lines dropped, the rest
        // folded onto one line.
        let mut r = result(Status::Nonzero, true);
        r.exit_code = Some(2);
        r.failure_kind = Some(signals::FailureKind::ModelNotFound);
        r.stderr = "warning: first\nmodel not found:\n\t gpt-9  \n\n".into();
        assert_eq!(
            failure_account(&r),
            "(stderr) warning: first model not found: gpt-9"
        );
        assert_eq!(
            failure_envelope(&r),
            "status nonzero, exit 2, failure_kind model_not_found"
        );

        // A multi-line diagnostic that fits is carried whole: the crash's own
        // message, not the footer a Node process signs off with.
        let mut r = result(Status::Nonzero, true);
        r.stderr = concat!(
            "(node:41) Warning: deprecated\n",
            "Error: ENOENT: no such file or directory, open '/home/u/.claude/settings.json'\n",
            "    at Object.<anonymous> (/usr/lib/node_modules/claude/cli.js:12:11)\n",
            "\n",
            "Node.js v22.14.0\n",
        )
        .into();
        assert_eq!(
            failure_account(&r),
            "(stderr) (node:41) Warning: deprecated Error: ENOENT: no such file or directory, \
             open '/home/u/.claude/settings.json' at Object.<anonymous> \
             (/usr/lib/node_modules/claude/cli.js:12:11) Node.js v22.14.0"
        );

        // One that does not fit keeps its tail — the lines nearest the end —
        // and says that earlier lines were dropped.
        let mut r = result(Status::Nonzero, true);
        let frames = (0..20)
            .map(|n| format!("  File \"/srv/agent/step{n}.py\", line {n}, in run\n"))
            .collect::<String>();
        r.stderr = format!("Traceback (most recent call last):\n{frames}KeyError: 'session'\n");
        let account = failure_account(&r);
        assert!(account.starts_with("(stderr) …File \""), "{account}");
        assert!(account.ends_with("KeyError: 'session'"), "{account}");
        assert!(
            account.chars().count() <= FAILURE_ACCOUNT_CHARS,
            "{account}"
        );
        assert!(
            !account.contains("Traceback"),
            "the head was dropped: {account}"
        );

        // Then stdout, where a harness that wrote nothing to stderr may have
        // left an error record.
        let mut r = result(Status::Nonzero, true);
        r.stdout = "{\"type\":\"error\",\"message\":\"boom\"}\n".into();
        assert_eq!(
            failure_account(&r),
            "(stdout) {\"type\":\"error\",\"message\":\"boom\"}"
        );

        // Control characters are the harness's, not the summary's: a
        // terminal escape or a bell is dropped at this boundary.
        let mut r = result(Status::Nonzero, true);
        r.stderr = "\u{1b}[31mred\u{7} words\u{1b}[0m".into();
        assert_eq!(failure_account(&r), "(stderr) [31mred words[0m");

        // Silence is itself the finding, never an empty sentence.
        let r = result(Status::Nonzero, true);
        assert_eq!(
            failure_account(&r),
            "nothing — it wrote no error, no stderr and no stdout"
        );

        // Bounded, in characters, so the line stays one a supervisor can
        // publish; the report keeps the whole text.
        let mut r = result(Status::Nonzero, true);
        r.stderr = "é".repeat(FAILURE_ACCOUNT_CHARS + 50);
        let account = failure_account(&r);
        assert_eq!(account.chars().count(), FAILURE_ACCOUNT_CHARS + 1);
        assert!(account.ends_with('…'), "{account}");
        assert!(account.starts_with("(stderr) éé"), "{account}");
    }

    fn crush_plan() -> HarnessPlan {
        HarnessPlan {
            spec: harness::by_id("crush").unwrap(),
            bin: "crush".into(),
            model: None,
            system: None,
            resume: None,
            fork: false,
            mode: PermissionMode::Bypass,
            output_format: OutputFormat::Text,
            schema_route: SchemaRoute::Prompt,
            base_prompt: "p".into(),
            extra: Vec::new(),
            system_file: None,
            delivery: PromptDelivery::Argv,
            plugins: false,
            apps: false,
            skip_git_repo_check: false,
            analytics: false,
            model_catalog: None,
            tools: None,
            allowed_tools: None,
            images: Vec::new(),
            image_delivery: ImageDelivery::Files(Vec::new()),
            image_args_at: 0,
        }
    }

    fn capture(status: Status, stdout: &str) -> Capture {
        Capture {
            status,
            exit_code: None,
            duration_ms: Some(1),
            stdout: stdout.into(),
            stderr: String::new(),
            error: None,
            started_at: "2026-01-01T00:00:00.000Z".to_string(),
            finished_at: Some("2026-01-01T00:00:00.001Z".to_string()),
            stdout_observations: Vec::new(),
            startup: None,
        }
    }

    #[test]
    fn delivery_planning_uses_registry_for_every_size() {
        for spec in harness::all() {
            assert!(spec.large_input.prompt_stdin, "{}", spec.id);
            assert!(
                spec.large_input.system_rides_prompt || spec.large_input.system_file_flag.is_some(),
                "{}",
                spec.id
            );
            for prompt in ["small".to_string(), "x".repeat(140 * 1024)] {
                let mut plan = crush_plan();
                plan.spec = spec;
                plan.base_prompt = prompt;
                let mut temps = TempPromptFiles::default();
                let input = UnitInput {
                    system: Some("system"),
                    replace_system: false,
                    schema: None,
                    native_schema: None,
                };
                plan_input(&mut plan, spec, &input, 0, &mut temps, true).unwrap();
                assert!(plan.delivery.is_stdin_blob());
                assert_eq!(
                    plan.system_file.is_some(),
                    spec.large_input.system_file_flag.is_some()
                );
                assert!(temps.0.is_empty());
            }
        }
    }

    #[test]
    fn schema_argv_prompt_stays_newline_free_including_on_retry() {
        // Windows passes the prompt as one argv element to a `.cmd` harness shim,
        // which Rust's std refuses if it contains `\n`/`\r`. The structured-output
        // additions (instruction + retry feedback, even with a multi-line prior
        // answer) must never introduce one.
        let schema = Schema::compile(r#"{"type":"object"}"#).unwrap();
        // Prompt-based (non-native): first attempt appends the instruction.
        let plan = crush_plan();
        let argv = plan.build(Some(&schema), None).argv;
        assert!(argv.iter().all(|a| !a.contains('\n')), "{argv:?}");
        // ... and a retry with a multi-line prior answer + errors.
        let argv = plan
            .build(
                Some(&schema),
                Some((
                    "multi\nline\r\nanswer",
                    &["e1".to_string(), "e2".to_string()],
                )),
            )
            .argv;
        assert!(
            argv.iter().all(|a| !a.contains('\n') && !a.contains('\r')),
            "{argv:?}"
        );
        // Native (claude) retry: schema rides the flag, feedback rides the prompt.
        let mut native = crush_plan();
        native.spec = harness::by_id("claude-code").unwrap();
        native.schema_route = SchemaRoute::Inline;
        native.output_format = OutputFormat::Json;
        let argv = native
            .build(Some(&schema), Some(("multi\nline", &["e".to_string()])))
            .argv;
        assert!(argv.iter().all(|a| !a.contains('\n')), "{argv:?}");
    }

    #[test]
    fn retry_decision_covers_valid_invalid_exhausted_and_timeout() {
        let schema = Schema::compile(
            r#"{"type":"object","required":["a"],"properties":{"a":{"type":"integer"}}}"#,
        )
        .unwrap();
        let plan = crush_plan();
        // Conforming → stop.
        assert!(retry_decision(&plan, &schema, 1, 2, &capture(Status::Ok, r#"{"a":1}"#)).is_none());
        // Non-conforming with budget left → re-run with a feedback prompt.
        let next = retry_decision(&plan, &schema, 1, 2, &capture(Status::Ok, r#"{"a":"x"}"#))
            .expect("should retry");
        assert!(next.argv.iter().any(|a| a.contains("did not conform")));
        // Budget spent → stop even though still invalid.
        assert!(retry_decision(&plan, &schema, 3, 2, &capture(Status::Ok, "{}")).is_none());
        // A timeout is not a validation failure, so it is never retried.
        assert!(retry_decision(&plan, &schema, 1, 2, &capture(Status::Timeout, "")).is_none());
        // No extractable answer falls back to the raw stdout in the feedback.
        assert!(retry_decision(&plan, &schema, 1, 2, &capture(Status::Ok, "  ")).is_some());
        // A deferred-tool dead-end is deterministic, so it is never retried even
        // with budget left (issue #1114) — re-prompting would only burn calls.
        let deferred = capture(
            Status::Ok,
            r#"{"stop_reason":"tool_deferred","result":"","deferred_tool_use":{"name":"Read"}}"#,
        );
        assert!(retry_decision(&plan, &schema, 1, 2, &deferred).is_none());
    }

    #[test]
    fn deferred_tool_error_names_the_tool_or_stays_generic() {
        // Both arms of the actionable message: a named tool is quoted; an unnamed
        // deferral falls back to "a builtin tool call" (never a fabricated name).
        let named = deferred_tool_error("claude-code", Some("Read"));
        assert!(named.contains("`Read`"), "{named}");
        assert!(named.contains("inline"), "actionable: {named}");
        let generic = deferred_tool_error("claude-code", None);
        assert!(generic.contains("a builtin tool call"), "{generic}");
        assert!(!generic.contains("``"), "no empty backtick pair: {generic}");
    }

    #[test]
    fn is_failure_treats_provider_failures_as_failure_on_a_clean_exit() {
        // A provider-declared failure can exit 0 (Status::Ok), which is normally
        // a success; the typed signal is what makes it fail so exit_code and
        // fallback orchestration see the dead-end. Without a signal, it succeeds.
        assert!(is_failure(
            Status::Ok,
            true,
            false,
            None,
            Some(signals::FailureKind::ToolDeferred)
        ));
        assert!(is_failure(
            Status::Ok,
            true,
            false,
            None,
            Some(signals::FailureKind::Auth)
        ));
        assert!(!is_failure(Status::Ok, true, false, None, None));
    }

    #[test]
    fn executed_result_classifies_a_deferred_dead_end() {
        // A clean (exit 0) capture that only deferred a tool becomes a
        // tool_deferred result with an actionable error — not an empty answer.
        let spec = harness::by_id("claude-code").unwrap();
        let cap = capture(
            Status::Ok,
            r#"{"type":"result","stop_reason":"tool_deferred","result":"",
               "deferred_tool_use":{"name":"Read"}}"#,
        );
        let r = executed_result(
            spec,
            "claude".into(),
            vec!["claude".into()],
            OutputFormat::Json,
            &cap,
            None,
            1,
            None,
            None,
        );
        assert_eq!(r.status, Status::Ok);
        assert_eq!(r.failure_kind, Some(signals::FailureKind::ToolDeferred));
        assert_eq!(r.failure_kind_source.as_deref(), Some("stdout"));
        assert!(r.error.as_deref().unwrap().contains("`Read`"));
    }

    /// A resume target the harness does not hold is a missing session, sealed
    /// or not: a sealed Claude Code that refuses it exits before it answers
    /// the billing gate's `initialize`, and that is no billing failure. A
    /// harness that ends with the gate unanswered without saying so, or
    /// refuses the resume only after the gate passed, still is one.
    #[test]
    fn executed_result_reads_a_missing_resume_target_as_a_missing_session_never_billing() {
        let spec = harness::by_id("claude-code").unwrap();
        let refusal = "No conversation found with session ID: 0199a1b2-0000-7000-8000-000000000000";
        let answered = format!(
            "{}\n",
            serde_json::json!({"type": "control_response", "response": {
                "request_id": crate::domain::billing::CLAUDE_BILLING_REQUEST_ID,
                "subtype": "success"}})
        );
        let classify = |stderr: &str, stdout: &str, gate: Option<&str>| {
            let mut cap = capture(Status::Nonzero, stdout);
            cap.exit_code = Some(1);
            cap.stderr = stderr.into();
            cap.error = gate.map(Into::into);
            let r = executed_result(
                spec,
                "claude".into(),
                vec!["claude".into()],
                OutputFormat::Json,
                &cap,
                None,
                1,
                None,
                None,
            );
            (r.status, r.failure_kind, r.error)
        };
        // Sealed: the gate never answered because the session was missing.
        let (status, kind, error) = classify(refusal, "", Some("billing"));
        assert_eq!(status, Status::Nonzero);
        assert_eq!(kind, Some(signals::FailureKind::SessionNotFound));
        assert!(
            !error.as_deref().is_some_and(|e| e.starts_with("billing")),
            "{error:?}"
        );
        // Unsealed: no gate at all, the same refusal reads the same way.
        let (_, kind, _) = classify(refusal, "", None);
        assert_eq!(kind, Some(signals::FailureKind::SessionNotFound));
        // The gate unanswered with no refusal is still billing.
        let (_, kind, error) = classify("the harness ended", "", Some("billing"));
        assert_eq!(kind, Some(signals::FailureKind::Billing));
        assert_eq!(
            error.as_deref(),
            Some(
                "billing: harness `claude-code` ended because it never answered the billing \
                 handshake sent before the prompt, so no prompt was sent"
            )
        );
        // A gate that answered and then failed is billing, refusal or not.
        let (_, kind, _) = classify(refusal, &answered, Some("billing"));
        assert_eq!(kind, Some(signals::FailureKind::Billing));
    }

    #[test]
    fn executed_result_normalizes_a_partial_timeout_transcript() {
        // A timeout is still a timeout, but every complete JSONL record captured
        // before the deadline remains usable. The truncated tail is ignored by
        // each best-effort extractor rather than invalidating earlier evidence.
        let transcript = concat!(
            "{\"type\":\"text\",\"sessionID\":\"ses-timeout\",\"part\":",
            "{\"type\":\"text\",\"text\":\"partial answer\"}}\n",
            "{\"type\":\"tool_use\",\"sessionID\":\"ses-timeout\",\"part\":",
            "{\"type\":\"tool\",\"tool\":\"bash\",\"state\":",
            "{\"input\":{\"command\":\"echo hi\"},\"output\":\"hi\"}}}\n",
            "{\"type\":\"step_finish\",\"sessionID\":\"ses-timeout\",\"part\":",
            "{\"cost\":0.01,\"tokens\":{\"input\":12,\"output\":3,",
            "\"cache\":{\"read\":9,\"write\":4}}}}\n",
            "{\"type\":\"task_complete\",\"text\":\"emitted before exit\"}\n",
            "{\"type\":\"incomplete\"",
        );
        let cap = capture(Status::Timeout, transcript);
        let r = executed_result(
            harness::by_id("opencode").unwrap(),
            "opencode".into(),
            vec!["opencode".into()],
            OutputFormat::Json,
            &cap,
            None,
            1,
            None,
            None,
        );

        assert_eq!(r.status, Status::Timeout);
        assert_eq!(r.text.as_deref(), Some("partial answer"));
        assert_eq!(r.text_source.as_deref(), Some("json:opencode-parts"));
        assert_eq!(r.usage.input_tokens, Some(12));
        assert_eq!(r.usage.output_tokens, Some(3));
        assert_eq!(r.usage.cache_read_tokens, Some(9));
        assert_eq!(r.usage.cache_write_tokens, Some(4));
        assert_eq!(r.usage.cost_usd, Some(0.01));
        assert_eq!(r.session_id.as_deref(), Some("ses-timeout"));
        let events = r.events.expect("the complete events survive");
        assert_eq!(events.len(), 2);
        assert_eq!(events[0].kind, "message");
        assert_eq!(events[0].output.as_deref(), Some("partial answer"));
        assert_eq!(events[1].name.as_deref(), Some("bash"));
    }

    #[test]
    fn a_never_invoked_cancelled_job_claims_no_invocation_bounds() {
        // A job cancelled while still queued has `attempts == 0`. Its status is a
        // failed one on a trace-capable harness, which is exactly the shape that
        // would otherwise report invocation bounds — but there was no invocation,
        // so reporting when it "started" would be a measurement of nothing. The
        // same run *after* a spawn keeps its bounds, which is the contrast here.
        let cap = capture(Status::Cancelled, "");
        let result_for = |attempts| {
            executed_result(
                harness::by_id("opencode").unwrap(),
                "opencode".into(),
                vec!["opencode".into()],
                OutputFormat::Json,
                &cap,
                None,
                attempts,
                None,
                None,
            )
        };
        assert!(result_for(0).telemetry.is_none());
        assert!(matches!(
            result_for(1).telemetry,
            Some(crate::domain::report::ExecutionTelemetry::PartialInvocation { .. })
        ));
    }

    #[test]
    fn executed_spawn_error_keeps_null_signals_even_with_output() {
        let transcript = concat!(
            "{\"type\":\"text\",\"sessionID\":\"ses-untrusted\",\"part\":",
            "{\"type\":\"text\",\"text\":\"untrusted answer\"}}\n",
            "{\"type\":\"step_finish\",\"sessionID\":\"ses-untrusted\",\"part\":",
            "{\"cost\":0.01,\"tokens\":{\"input\":12,\"output\":3}}}\n",
        );
        let cap = capture(Status::SpawnError, transcript);
        let r = executed_result(
            harness::by_id("opencode").unwrap(),
            "opencode".into(),
            vec!["opencode".into()],
            OutputFormat::Json,
            &cap,
            None,
            1,
            None,
            None,
        );
        assert!(r.text.is_none());
        assert_eq!(r.usage, Usage::default());
        assert!(r.session_id.is_none());
        assert!(r.events.is_none());
    }

    #[test]
    fn executed_result_fills_schema_fields_per_status() {
        let schema = Schema::compile(r#"{"type":"object","required":["a"]}"#).unwrap();
        let spec = harness::by_id("crush").unwrap();
        // A conforming ok run: valid, with the value and attempt count.
        let ok = capture(Status::Ok, r#"{"a":1}"#);
        let r = executed_result(
            spec,
            "crush".into(),
            vec!["crush".into()],
            OutputFormat::Text,
            &ok,
            Some(&schema),
            1,
            Some("the batch prompt".into()),
            Some("sonnet".into()),
        );
        assert_eq!(r.schema_valid, Some(true));
        assert_eq!(r.schema_attempts, Some(1));
        assert!(r.structured.is_some());
        // The per-result prompt and model are carried through verbatim.
        assert_eq!(r.prompt.as_deref(), Some("the batch prompt"));
        assert_eq!(r.model.as_deref(), Some("sonnet"));
        // Timed out under a schema: nothing to validate, attempts still recorded.
        let to = capture(Status::Timeout, "");
        let r = executed_result(
            spec,
            "crush".into(),
            vec![],
            OutputFormat::Text,
            &to,
            Some(&schema),
            1,
            None,
            None,
        );
        assert!(r.schema_valid.is_none());
        assert_eq!(r.schema_attempts, Some(1));
        // No prompt / model recorded on an ordinary (non-batch, no-model) result.
        assert!(r.prompt.is_none());
        assert!(r.model.is_none());
        // No schema requested: every structured field is null.
        let r = executed_result(
            spec,
            "crush".into(),
            vec![],
            OutputFormat::Text,
            &ok,
            None,
            1,
            None,
            None,
        );
        assert!(r.schema_valid.is_none());
        assert!(r.schema_attempts.is_none());
        assert!(r.structured.is_none());
    }

    #[test]
    fn schema_invalid_result_is_a_failure_even_when_status_ok() {
        // A structured-output run that exited cleanly but never conformed is a
        // failure (non-zero exit), so a consumer can gate on it.
        let mut r = result(Status::Ok, true);
        r.schema_valid = Some(false);
        assert_eq!(exit_code(std::slice::from_ref(&r), false), EXIT_FAILURE);
        // A conforming (or schema-less) ok run still passes.
        r.schema_valid = Some(true);
        assert_eq!(exit_code(std::slice::from_ref(&r), false), EXIT_OK);
    }

    #[test]
    fn ok_and_skipped_pass_by_default() {
        let results = vec![result(Status::Ok, true), result(Status::Skipped, false)];
        assert_eq!(exit_code(&results, false), EXIT_OK);
    }

    #[test]
    fn nonzero_fails() {
        let results = vec![result(Status::Ok, true), result(Status::Nonzero, true)];
        assert_eq!(exit_code(&results, false), EXIT_FAILURE);
    }

    #[test]
    fn skipped_fails_under_require_available() {
        let results = vec![result(Status::Skipped, false)];
        assert_eq!(exit_code(&results, true), EXIT_FAILURE);
        assert_eq!(exit_code(&results, false), EXIT_OK);
    }

    #[test]
    fn validate_resume_ok_for_single_supported_harness() {
        let claude = harness::by_id("claude-code").unwrap();
        assert!(validate_resume(Some("sid"), &[claude]).is_ok());
        // No --resume: anything goes.
        assert!(validate_resume(None, &[claude, claude]).is_ok());
    }

    #[test]
    fn validate_resume_rejects_multiple_harnesses() {
        let claude = harness::by_id("claude-code").unwrap();
        assert!(matches!(
            validate_resume(Some("sid"), &[claude, claude]),
            Err(OneharnessError::ResumeMultipleHarnesses { count: 2, .. })
        ));
    }

    /// A no-op argv builder, for the synthetic spec below.
    fn noop_argv(_: &BuildCtx) -> Vec<String> {
        Vec::new()
    }

    /// A synthetic harness that supports neither resume nor fork, to exercise the
    /// capability guards. Every real harness now supports resume (and two support
    /// fork), so the rejection branches have no real-spec witness; this stands in
    /// without weakening the guard. Promoted to `'static` (all-const fields).
    fn unsupported_spec() -> &'static HarnessSpec {
        &HarnessSpec {
            id: "test-unsupported",
            display: "Test Unsupported",
            default_bin: "test-unsupported",
            install_hint: "",
            output_format: OutputFormat::Text,
            events_format: None,
            skill_invocation: None,
            telemetry: None,
            supports_resume: false,
            session_formats: &[],
            supports_fork: false,
            fork_reuses_cache: false,
            sync: None,
            hooks: None,
            global_hook: None,
            gate_deny: None,
            mock_rewrite: None,
            mock_delivery: None,
            default_env: &[],
            native_schema: None,
            large_input: crate::domain::harness::LargeInput::NONE,
            modes: &[],
            reasoning: None,
            usage: crate::domain::usage::UsageSupport::NoPlanQuota,
            control: None,
            server: None,
            build_argv: noop_argv,
        }
    }

    /// Every registered harness carries required skills today, so the refusal
    /// has no real-harness witness; the synthetic spec, which the translation
    /// table does not register, stands in for one that cannot carry them.
    #[test]
    fn a_harness_that_cannot_carry_required_skills_is_refused_so_a_chain_moves_on() {
        for spec in harness::all() {
            assert_eq!(
                unsupported_input(&[], false, true, spec.id),
                None,
                "{}",
                spec.id
            );
        }
        let spec = unsupported_spec();
        assert_eq!(unsupported_input(&[], false, false, spec.id), None);
        assert_eq!(
            unsupported_input(&[], false, true, spec.id),
            Some(lean::Setting::RequiredSkills)
        );
        let result = unsupported_input_result(
            spec,
            lean::Setting::RequiredSkills,
            spec.default_bin,
            vec![spec.default_bin.to_string()],
            OutputFormat::Text,
            None,
            None,
        );
        assert_eq!(result.status, Status::Skipped);
        assert_eq!(
            result.failure_kind,
            Some(signals::FailureKind::UnsupportedInput)
        );
        assert_eq!(
            result.failure_kind_source.as_deref(),
            Some("request:required_skills")
        );
        assert!(result.skills.is_empty());
        let error = result.error.as_deref().unwrap();
        assert!(error.contains("required_skills"), "{error}");
        assert_eq!(
            fallback::startup_failure_reason(
                result.status,
                result.failure_kind,
                false,
                fallback::RunWork::from_result(&result)
            ),
            Some(fallback::FallThroughReason::UnsupportedInput)
        );
    }

    #[test]
    fn validate_resume_rejects_unsupported_harness() {
        assert!(matches!(
            validate_resume(Some("sid"), &[unsupported_spec()]),
            Err(OneharnessError::ResumeUnsupported { .. })
        ));
    }

    #[test]
    fn validate_fork_ok_for_capable_harness_and_noop_without_fork() {
        let claude = harness::by_id("claude-code").unwrap();
        assert!(validate_fork(true, &[claude]).is_ok());
        // Without --fork, any selection passes (the flag wasn't requested).
        let codex = harness::by_id("codex").unwrap();
        assert!(validate_fork(false, &[codex]).is_ok());
        // Defensive empty-selection guard (clap prevents this in practice).
        assert!(validate_fork(true, &[]).is_ok());
    }

    #[test]
    fn validate_fork_rejects_resume_only_harness() {
        // Codex supports --resume but resumes linearly (no fork).
        let codex = harness::by_id("codex").unwrap();
        assert!(matches!(
            validate_fork(true, &[codex]),
            Err(OneharnessError::ForkUnsupported { .. })
        ));
    }

    /// Codex 0.169.0 loads no project `.codex/` layer of an untrusted cwd under
    /// `exec`, so the hooks.json `--mock-rules` installs would sit unread: the
    /// wiring trusts the project directory for the run alone — one
    /// inline-table override naming each spelling Codex may look it up by,
    /// after the hook-engine opt-in — while the hooks file lands in that
    /// directory and comes out again. A dotted directory name stays whole.
    #[test]
    fn mock_wiring_trusts_codexs_project_directory_for_the_run() {
        let dir = crate::io::scratch::ScratchDir::new("mock-trust.dotted").unwrap();
        let rules = dir.join("rules.json");
        std::fs::write(
            &rules,
            r#"{"rules":[{"match":{"event_contains":"MARK"},"action":{"deny":{"message":"m"}}}]}"#,
        )
        .unwrap();
        let args = RunRequest {
            mock_rules: Some(rules),
            ..run_args()
        };
        let codex = harness::by_id("codex").unwrap();
        let exe = std::env::current_exe().unwrap();
        let overrides = BinOverrides::parse(&[format!("codex={}", exe.display())]).unwrap();
        let wiring = setup_mock(&args, &[codex], dir.path(), &overrides)
            .unwrap()
            .expect("--mock-rules wires the mock");
        assert!(
            dir.join(".codex/hooks.json").is_file(),
            "the hook is installed"
        );

        let argv = wiring.extra_args_for("codex");
        let at = argv
            .iter()
            .position(|a| a.starts_with("projects="))
            .unwrap_or_else(|| panic!("no per-run project trust override in {argv:?}"));
        assert_eq!(
            argv[..at - 1],
            [
                "-c",
                "features.hooks=true",
                "--dangerously-bypass-hook-trust"
            ],
            "the trust follows the hook-engine opt-in: {argv:?}"
        );
        assert_eq!(argv[at - 1], "-c");
        let value = argv[at].strip_prefix("projects=").unwrap();
        let parsed: toml::Table = toml::from_str(&format!("projects = {value}")).unwrap();
        let projects = parsed["projects"].as_table().unwrap();
        let canonical = std::fs::canonicalize(dir.path())
            .unwrap()
            .display()
            .to_string();
        let canonical = canonical.strip_prefix(r"\\?\").unwrap_or(&canonical);
        for key in [dir.path().display().to_string(), canonical.to_string()] {
            assert_eq!(
                projects.get(&key).and_then(|p| p["trust_level"].as_str()),
                Some("trusted"),
                "{key} must be trusted: {value}"
            );
        }

        wiring.finish();
        assert!(
            !dir.join(".codex").exists(),
            "the created .codex is removed"
        );
    }

    /// A `--spy-file` run with no rules delivers its hook through the same
    /// project hooks.json, so it carries the same per-run trust; without it
    /// codex 0.169.0 never fires the hook and the spy log stays empty.
    #[test]
    fn a_spy_only_mock_trusts_codexs_project_directory_too() {
        let dir = crate::io::scratch::ScratchDir::new("mock-trust-spy").unwrap();
        let args = RunRequest {
            spy_file: Some(dir.join("spy.jsonl")),
            ..run_args()
        };
        let codex = harness::by_id("codex").unwrap();
        let exe = std::env::current_exe().unwrap();
        let overrides = BinOverrides::parse(&[format!("codex={}", exe.display())]).unwrap();
        let wiring = setup_mock(&args, &[codex], dir.path(), &overrides)
            .unwrap()
            .expect("--spy-file wires the mock");
        assert!(dir.join(".codex/hooks.json").is_file());
        let argv = wiring.extra_args_for("codex");
        assert!(
            argv.iter().any(|a| a.starts_with("projects={")
                && a.contains(&toml::Value::from(dir.path().display().to_string()).to_string())),
            "no per-run trust of {} in {argv:?}",
            dir.path().display()
        );
        wiring.finish();
    }

    /// A drive path loses Windows' verbatim prefix, as Codex's canonical
    /// spelling has none; nothing else is touched.
    #[test]
    fn the_verbatim_prefix_comes_off_a_drive_path_only() {
        let strip = |text: &str| without_verbatim_prefix(text.to_string());
        assert_eq!(strip(r"\\?\C:\Users\x\tmp.a"), r"C:\Users\x\tmp.a");
        assert_eq!(strip(r"\\?\UNC\host\share"), r"\\?\UNC\host\share");
        assert_eq!(strip("/tmp/tmp.a"), "/tmp/tmp.a");
    }

    /// A directory that does not resolve keeps its absolute spelling alone,
    /// and a path with no absolute form gives no key at all.
    #[test]
    fn project_trust_keys_keep_what_resolves() {
        let dir = crate::io::scratch::ScratchDir::new("trust-keys").unwrap();
        let missing = dir.join("gone");
        assert_eq!(
            project_trust_keys(&missing).as_slice(),
            [missing.display().to_string()]
        );
        assert!(project_trust_keys(std::path::Path::new("")).is_empty());
    }

    /// A project reached through a symlink, as every macOS temp dir is
    /// (`/var/folders/…` resolving through `/private/var`), is trusted under
    /// both spellings: Codex looks the cwd up by each.
    #[cfg(unix)]
    #[test]
    fn project_trust_keys_name_a_linked_project_by_both_spellings() {
        let dir = crate::io::scratch::ScratchDir::new("trust-linked").unwrap();
        let real = dir.join("private-var");
        std::fs::create_dir(&real).unwrap();
        let link = dir.join("var");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        let canonical = std::fs::canonicalize(&real).unwrap();
        assert_eq!(
            project_trust_keys(&link).as_slice(),
            [link.display().to_string(), canonical.display().to_string()]
        );
    }

    fn run_args() -> RunRequest {
        // A minimal request with only the mode-relevant fields set; the rest keep
        // their defaults — exactly what the CLI's own conversion produces for
        // `oneharness run --prompt hi`.
        RunRequest {
            prompt: vec!["hi".to_string()],
            ..RunRequest::default()
        }
    }

    #[test]
    fn a_controlled_run_with_an_image_is_refused_as_a_request_fact_on_every_platform() {
        // Decided inside `validate_control`, ahead of its platform check, so a
        // platform without unix sockets names `--image` rather than the socket.
        let args = RunRequest {
            control: true,
            session: Some("s".to_string()),
            images: vec![PathBuf::from("frame.png")],
            ..run_args()
        };
        let specs = [harness::by_id("claude-code").unwrap()];
        let refused = validate_control(
            &args,
            &specs,
            None,
            false,
            false,
            false,
            RunMode::Parallel,
            false,
            PermissionMode::Default,
            false,
        );
        assert!(
            matches!(
                refused,
                Err(OneharnessError::ImagesConflict {
                    conflict: "--control",
                    ..
                })
            ),
            "{refused:?}"
        );
    }

    #[test]
    fn a_controlled_codex_replace_system_run_is_refused_as_a_request_fact_on_every_platform() {
        // Like the image refusal above: decided ahead of the platform check, so
        // a platform without unix sockets names `replace_system`, not the socket.
        let args = RunRequest {
            control: true,
            session: Some("s".to_string()),
            ..run_args()
        };
        let specs = [harness::by_id("codex").unwrap()];
        let refused = validate_control(
            &args,
            &specs,
            None,
            false,
            false,
            false,
            RunMode::Parallel,
            false,
            PermissionMode::Default,
            true,
        );
        assert!(
            matches!(
                refused,
                Err(OneharnessError::ReplaceSystemConflict {
                    conflict: "--control",
                    ..
                })
            ),
            "{refused:?}"
        );
    }

    fn cfg_with(
        mode: Option<PermissionMode>,
        bypass: Option<bool>,
    ) -> crate::domain::config::FileConfig {
        crate::domain::config::FileConfig {
            mode,
            bypass,
            ..Default::default()
        }
    }

    #[test]
    fn resolve_mode_precedence() {
        let empty = cfg_with(None, None);
        // Built-in default is `default`, not bypass.
        assert_eq!(resolve_mode(&run_args(), &empty), PermissionMode::Default);
        // Legacy config bypass=true → bypass; bypass=false → default.
        assert_eq!(
            resolve_mode(&run_args(), &cfg_with(None, Some(true))),
            PermissionMode::Bypass
        );
        assert_eq!(
            resolve_mode(&run_args(), &cfg_with(None, Some(false))),
            PermissionMode::Default
        );
        // config mode beats config bypass.
        assert_eq!(
            resolve_mode(
                &run_args(),
                &cfg_with(Some(PermissionMode::Plan), Some(true))
            ),
            PermissionMode::Plan
        );
        // An explicit request mode beats every config layer. (The CLI's
        // `--bypass` / `--no-bypass` shorthands resolve into this same field
        // before the engine sees them — pinned in the binary's own conversion
        // test, since the precedence between the three is a clap-surface rule.)
        let mut a = run_args();
        a.mode = Some(PermissionMode::Edit);
        assert_eq!(
            resolve_mode(&a, &cfg_with(Some(PermissionMode::Plan), None)),
            PermissionMode::Edit
        );
        let mut a = run_args();
        a.mode = Some(PermissionMode::Default);
        assert_eq!(
            resolve_mode(&a, &cfg_with(Some(PermissionMode::Plan), None)),
            PermissionMode::Default
        );
        let mut a = run_args();
        a.mode = Some(PermissionMode::Bypass);
        assert_eq!(
            resolve_mode(&a, &cfg_with(None, Some(false))),
            PermissionMode::Bypass
        );
    }

    #[test]
    fn validate_modes_refuses_only_unsupported() {
        let crush = harness::by_id("crush").unwrap();
        let cursor = harness::by_id("cursor").unwrap();
        let claude = harness::by_id("claude-code").unwrap();
        // crush has no plan mode → unsupported (hard error, no command to build).
        assert!(matches!(
            validate_modes(PermissionMode::Plan, &[crush]),
            Err(OneharnessError::ModeUnsupported { .. })
        ));
        // A supported-but-hang-prone mode is not refused; cursor `default` is
        // valid and receives its safety deadline later in run planning.
        assert!(validate_modes(PermissionMode::Default, &[cursor]).is_ok());
        assert!(validate_modes(PermissionMode::Plan, &[claude]).is_ok());
        assert!(validate_modes(PermissionMode::Bypass, &[crush, cursor, claude]).is_ok());
    }

    #[test]
    fn hang_prone_lists_only_supported_hang_modes() {
        let cursor = harness::by_id("cursor").unwrap();
        let claude = harness::by_id("claude-code").unwrap();
        let crush = harness::by_id("crush").unwrap();
        // cursor `default` hangs; claude `default` is clean; crush doesn't support
        // plan at all (so it's not "hang-prone", it's unsupported → not listed).
        assert_eq!(hang_prone(PermissionMode::Default, &[cursor]), ["cursor"]);
        assert!(hang_prone(PermissionMode::Default, &[claude]).is_empty());
        assert!(hang_prone(PermissionMode::Plan, &[crush]).is_empty());
        assert!(hang_prone(PermissionMode::Bypass, &[cursor, claude]).is_empty());
    }

    #[test]
    fn only_an_omitted_timeout_in_a_prompt_capable_mode_gets_the_safety_deadline() {
        assert_eq!(
            effective_timeout(None, TimeoutPolicy::Ordinary).unwrap(),
            Duration::ZERO
        );
        assert_eq!(
            effective_timeout(None, TimeoutPolicy::ApprovalWaitSafety).unwrap(),
            Duration::from_secs(APPROVAL_WAIT_TIMEOUT_SECS)
        );
        assert_eq!(
            effective_timeout(Some(0), TimeoutPolicy::ApprovalWaitSafety).unwrap(),
            Duration::ZERO
        );
        assert_eq!(
            effective_timeout(Some(17), TimeoutPolicy::ApprovalWaitSafety).unwrap(),
            Duration::from_secs(17)
        );
        assert!(matches!(
            effective_timeout(Some(u64::MAX), TimeoutPolicy::Ordinary),
            Err(OneharnessError::TimeoutOutOfRange { .. })
        ));
    }

    #[test]
    fn parse_env_rejects_malformed() {
        assert!(parse_env(&["KEY=val".into()]).is_ok());
        assert!(parse_env(&["noeq".into()]).is_err());
        assert!(parse_env(&["=val".into()]).is_err());
    }

    #[test]
    fn parse_env_allows_empty_value_and_equals_in_value() {
        let parsed = parse_env(&["A=".into(), "B=x=y".into()]).unwrap();
        assert_eq!(
            parsed,
            vec![("A".into(), "".into()), ("B".into(), "x=y".into())]
        );
    }

    /// The composed selection `setup_session` reads, in the owned form the run
    /// path hands it — selection has already validated every id, so each one
    /// parses into an identity.
    fn ids(values: &[&str]) -> Vec<String> {
        values.iter().map(|id| (*id).to_string()).collect()
    }

    /// A `RunArgs` carrying a `--session <name>` request pointed at an isolated,
    /// non-existent store directory. `resolve_dir` returns the path verbatim and
    /// the (absent) record reads back as `None`, so `setup_session` resolves a
    /// fresh *create* without touching a real store — enough to assert which
    /// harness the session anchors to.
    fn session_args(name: &str) -> RunRequest {
        let mut a = run_args();
        a.session = Some(name.to_string());
        a.session_dir = Some(std::env::temp_dir().join("oh-unit-no-such-session-store"));
        a
    }

    #[test]
    fn setup_session_in_fallback_anchors_to_first_session_capable() {
        // A fallback chain with more than one harness is ACCEPTED (unlike parallel)
        // and the session binds to the first *session-capable* harness in priority
        // order — here `codex`, skipping the non-capable `goose` ahead of it.
        let wiring = setup_session(
            &session_args("greet"),
            &ids(&["goose", "codex", "claude-code"]),
            false,
            true,
            std::path::Path::new("/proj"),
            false,
        )
        .expect("fallback + multi-harness --session is allowed")
        .expect("a wiring is returned when --session is set");
        assert_eq!(wiring.harness.as_str(), "codex");
        // A fresh store means a create plan (no token to resume).
        assert_eq!(wiring.plan.phase, session::SessionPhase::Create);
        assert!(wiring.plan.resume_token.is_none());
    }

    #[test]
    fn setup_session_parallel_still_rejects_multiple_harnesses() {
        // Parallel mode is single-harness by contract: more than one selected
        // harness makes a single session name ambiguous, exactly as before.
        assert!(matches!(
            setup_session(
                &session_args("x"),
                &ids(&["claude-code", "codex"]),
                false,
                false,
                std::path::Path::new("/proj"),
                false,
            ),
            Err(OneharnessError::SessionMultipleHarnesses { count: 2, .. })
        ));
    }

    #[test]
    fn setup_session_fallback_with_no_session_capable_harness_rejects() {
        // A fallback chain where NO harness exposes a session id headlessly cannot
        // carry a named handle — a loud SessionUnsupported, never a silent fresh
        // start on whichever harness happens to win.
        assert!(matches!(
            setup_session(
                &session_args("x"),
                &ids(&["goose", "crush"]),
                false,
                true,
                std::path::Path::new("/proj"),
                false,
            ),
            Err(OneharnessError::SessionUnsupported { .. })
        ));
    }

    #[test]
    fn server_overloaded_backoff_is_exponential_and_capped() {
        // Integration journeys prove that configured waits happen. Keep the
        // saturation proof structural: observing a full capped sleep end to
        // end would add a deliberate second to the ordinary unit-test tier for
        // no additional boundary coverage.
        assert_eq!(
            server_overloaded_backoff_duration(1),
            Duration::from_millis(100)
        );
        assert_eq!(
            server_overloaded_backoff_duration(2),
            Duration::from_millis(200)
        );
        assert_eq!(
            server_overloaded_backoff_duration(32),
            Duration::from_secs(1)
        );
    }

    #[test]
    fn server_overloaded_readme_values_match_runtime_constants() {
        let readme = include_str!("../../../../README.md").replace("\r\n", "\n");
        let cli = include_str!("../../../../src/cli.rs");
        assert!(readme.contains(&format!(
            "before fallback (default {};",
            crate::domain::config::SERVER_OVERLOADED_MAX_RETRIES_DEFAULT
        )));
        assert!(readme.contains(&format!(
            "from {} ms, capped at\n  {} second per retry",
            SERVER_OVERLOADED_BACKOFF_INITIAL_MS,
            SERVER_OVERLOADED_BACKOFF_MAX_MS / 1_000
        )));
        assert!(readme.contains(&format!(
            "server_overloaded_max_retries = {} # --server-overloaded-max-retries (default {})",
            crate::domain::config::SERVER_OVERLOADED_MAX_RETRIES_DEFAULT,
            crate::domain::config::SERVER_OVERLOADED_MAX_RETRIES_DEFAULT
        )));
        assert!(readme.contains(&format!(
            "fall through — `{}`",
            fallback::FallThroughReason::ServerOverloaded.as_str()
        )));
        assert!(cli.contains(&format!(
            "/// {}). Each retry waits with bounded exponential backoff; 0 disables retry.",
            crate::domain::config::SERVER_OVERLOADED_MAX_RETRIES_DEFAULT
        )));
    }
}
