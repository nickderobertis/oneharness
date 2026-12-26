//! Command-line surface: all args, subcommands, and defaults in one place.

use std::path::PathBuf;

use clap::builder::{PossibleValuesParser, StringValueParser, TypedValueParser};
use clap::{Args, Parser, Subcommand};

use oneharness_core::domain::batch::BatchStrategy;
use oneharness_core::domain::config::DomainName;
use oneharness_core::domain::fallback::RunMode;
use oneharness_core::domain::harness::HarnessIdentity;
use oneharness_core::domain::lean::ToolClass;
use oneharness_core::domain::mode::PermissionMode;
use oneharness_core::domain::report::OutputFormat;
use oneharness_core::domain::sdk::NonEmptyString;
use oneharness_core::errors::{JsonOnlySelection, OneharnessError};

/// Parse `--output-format` into the core [`OutputFormat`], keeping the
/// possible-value list (and its `--help` listing + validation error) here in
/// the binary so `oneharness-core` need not depend on `clap`.
fn output_format_parser() -> impl TypedValueParser<Value = OutputFormat> {
    PossibleValuesParser::new(["text", "json", "stream-json"]).map(|s| match s.as_str() {
        "text" => OutputFormat::Text,
        "json" => OutputFormat::Json,
        _ => OutputFormat::StreamJson,
    })
}

/// One `--tool-set` occurrence: a comma-separated list, parsed whole so an
/// empty value is the empty set rather than a missing one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolSetArg(pub Vec<ToolClass>);

fn tool_set_parser(value: &str) -> Result<ToolSetArg, String> {
    ToolClass::parse_list(value).map(ToolSetArg)
}

/// Parse `--mode` into the core [`PermissionMode`], keeping the possible-value
/// list (and its `--help` listing + validation error) in the binary so
/// `oneharness-core` need not depend on `clap`.
fn mode_parser() -> impl TypedValueParser<Value = PermissionMode> {
    PossibleValuesParser::new(PermissionMode::ALL.map(|m| m.as_str()))
        .map(|s| PermissionMode::parse(&s).expect("clap restricts to valid mode tokens"))
}

/// Parse `--batch-strategy` into the core [`BatchStrategy`], keeping the
/// possible-value list (and its `--help` listing + validation error) in the
/// binary so `oneharness-core` need not depend on `clap`.
fn batch_strategy_parser() -> impl TypedValueParser<Value = BatchStrategy> {
    PossibleValuesParser::new(BatchStrategy::ALL.map(|s| s.as_str()))
        .map(|s| BatchStrategy::parse(&s).expect("clap restricts to valid strategy tokens"))
}

/// Parse `--run-mode` into the core [`RunMode`], keeping the possible-value list
/// (and its `--help` listing + validation error) in the binary so
/// `oneharness-core` need not depend on `clap`.
fn run_mode_parser() -> impl TypedValueParser<Value = RunMode> {
    PossibleValuesParser::new(RunMode::ALL.map(|m| m.as_str()))
        .map(|s| RunMode::parse(&s).expect("clap restricts to valid run-mode tokens"))
}

/// The value of a verb's `--format` flag: `text`, a human-readable view of
/// the report, or `json`, the programmatic contract. One type for every verb,
/// so the value list cannot drift between them; `HistoryWatchFormat` is the
/// deliberate exception (an unbounded stream, not a document). What a verb
/// reads is [`StdoutFormat`], the flag resolved beside `--compact`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Json,
    Text,
}

/// How a verb whose report is a JSON document renders it on stdout — what its
/// `--format` / `--compact` pair asked for, parsed as ONE value at the clap
/// boundary. `text` is the default on every verb, wherever stdout points
/// (never a TTY heuristic), and `json` is the opt-in; `--compact` is a JSON
/// rendering choice, so alone it selects `json` (which is what keeps every
/// consumer that already passed it on the contract). The pair one stdout
/// cannot be — an explicit `--format text` beside `--compact` — has no
/// representation past this type: clap refuses it as the usage error it is
/// (exit 2, naming both flags) before any verb has done a thing, so the
/// refusal never follows a sync that wrote, a probe that ran, or a turn that
/// was interrupted.
///
/// A printing choice, not a setting: it has no config key, no
/// `ONEHARNESS_FORMAT` layer, and no field on the engine's request types.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StdoutFormat {
    /// Neither flag: the text view, the default.
    DefaultText,
    /// `--format text`, said outright. Reads exactly as the default.
    Text,
    /// `--format json`, or `--compact` alone (which implies it): the JSON
    /// document, pretty unless `compact`.
    Json { compact: bool },
}

impl StdoutFormat {
    /// The rendering `--format` (`format`) and `--compact` (`compact`) resolve
    /// to, or the refusal the contradictory pair earns.
    fn from_flags(format: Option<Format>, compact: bool) -> Result<Self, OneharnessError> {
        match (format, compact) {
            (Some(Format::Text), true) => Err(OneharnessError::FormatConflict {
                selection: JsonOnlySelection::Compact,
            }),
            (Some(Format::Text), false) => Ok(Self::Text),
            (Some(Format::Json), compact) => Ok(Self::Json { compact }),
            (None, true) => Ok(Self::Json { compact: true }),
            (None, false) => Ok(Self::DefaultText),
        }
    }
}

/// `--format` and `--compact` on every JSON-document verb, flattened in, so
/// the pair reads and refuses the same way on each.
impl Args for StdoutFormat {
    fn augment_args(cmd: clap::Command) -> clap::Command {
        cmd.arg(
            clap::Arg::new("format")
                .long("format")
                .value_name("FORMAT")
                .value_parser(format_parser())
                .help(
                    "Output format: `text` (the default, a human-readable view) or `json` \
                     (the programmatic contract; `--compact` alone selects it too)",
                ),
        )
        .arg(
            clap::Arg::new("compact")
                .long("compact")
                .action(clap::ArgAction::SetTrue)
                .help(
                    "Emit compact single-line JSON instead of pretty-printed. A JSON \
                     rendering choice: alone it selects `--format json`; beside an \
                     explicit `--format text` it is a usage error",
                ),
        )
    }

    fn augment_args_for_update(cmd: clap::Command) -> clap::Command {
        Self::augment_args(cmd)
    }
}

impl clap::FromArgMatches for StdoutFormat {
    fn from_arg_matches(matches: &clap::ArgMatches) -> Result<Self, clap::Error> {
        let format = matches.get_one::<Format>("format").copied();
        let compact = matches.get_flag("compact");
        Self::from_flags(format, compact).map_err(|refusal| {
            clap::Error::raw(
                clap::error::ErrorKind::ArgumentConflict,
                refusal.to_string(),
            )
        })
    }

    fn update_from_arg_matches(&mut self, matches: &clap::ArgMatches) -> Result<(), clap::Error> {
        *self = Self::from_arg_matches(matches)?;
        Ok(())
    }
}

/// The continuous history stream's wire format. Kept separate from list/show so
/// those bounded commands cannot accidentally accept an unbounded format.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HistoryWatchFormat {
    /// One typed `HistoryStreamEnvelope` JSON object per line — the default,
    /// and the stream every program reads.
    Jsonl,
    /// One readable line per event (`render_event`'s form) and a short block
    /// per closing record — for a person tailing a run.
    Text,
}

fn history_watch_format_parser() -> impl TypedValueParser<Value = HistoryWatchFormat> {
    PossibleValuesParser::new(["jsonl", "text"]).map(|s| match s.as_str() {
        "text" => HistoryWatchFormat::Text,
        _ => HistoryWatchFormat::Jsonl,
    })
}

/// Parse `--format` into [`Format`], keeping the possible-value list in the
/// binary (the default is [`StdoutFormat`]'s to resolve, not this parser's).
fn format_parser() -> impl TypedValueParser<Value = Format> {
    PossibleValuesParser::new(["json", "text"]).map(|s| match s.as_str() {
        "text" => Format::Text,
        _ => Format::Json,
    })
}

/// A required name, refused when empty (`invalid value '' for '--session
/// <NAME>': must be a non-empty string`), as the SDKs' contract refuses it.
fn non_empty_parser() -> impl TypedValueParser<Value = NonEmptyString> {
    StringValueParser::new().try_map(NonEmptyString::try_from)
}

/// A `FILE` operand that must name a file, held to the same boundary the SDKs'
/// [`NonEmptyString`] holds their `file` to — one rule, so an empty operand is
/// refused here by name (`invalid value '' for '<FILE>': must be a non-empty
/// string`) rather than reaching a reader as a path that merely does not exist.
fn non_empty_path_parser() -> impl TypedValueParser<Value = PathBuf> {
    StringValueParser::new()
        .try_map(NonEmptyString::try_from)
        .map(|text| PathBuf::from(text.into_string()))
}

const ABOUT: &str = "One CLI across many agentic coding harnesses. Readable by default; \
--format json (or --compact) for programmatic consumers.";

const LONG_ABOUT: &str = "\
oneharness drives Claude Code, Codex, OpenCode, Goose, Qwen Code, Crush, Copilot
CLI, and Cursor through a single non-interactive interface, running them as a
fallback chain (the first that can run does; --run-mode parallel runs them all
at once) and returning one stable JSON shape.

Subcommands print a human-readable text view to stdout by default; pass
--format json (or --compact, which implies it) for the JSON document that is
the programmatic contract. Diagnostics go to stderr. `run` uses the
`default` approval mode (each harness's normal posture, mapped to its cleanest
non-interactive variant) unless told otherwise — pass --mode
<read-only|plan|default|edit|auto|bypass> to choose another (or --bypass,
shorthand for --mode bypass, to approve everything).

Defaults come from layered config files: a user-level config.toml (the platform
config dir, or $ONEHARNESS_CONFIG) under a project-level oneharness.toml /
.oneharness.toml discovered upward from the working directory. Each field also
has an ONEHARNESS_<FIELD> environment override (e.g. ONEHARNESS_MODEL,
ONEHARNESS_TIMEOUT, ONEHARNESS_HARNESSES) that beats the files. Full precedence,
lowest first: built-in defaults < user file < project file < environment < CLI
flags. --no-config (or ONEHARNESS_NO_CONFIG=1) ignores files AND env overrides;
--config <path> (repeatable) replaces discovery with the named files, each later
file overriding the earlier ones and each file's `extends` chain beneath it (the
env overrides still apply on top).";

#[derive(Parser, Debug)]
#[command(name = "oneharness", version, about = ABOUT, long_about = LONG_ABOUT)]
// `session` joins the tree through the builder rather than as a `Command`
// variant: `Command` is an exhaustive public enum of this published crate, so
// a new variant would break every embedder that matches on it. It is parsed by
// [`Invocation::parse_or_exit`], and every walk of `Cli::command()` (help,
// the capability reconciliation) sees it like any other verb.
#[command(subcommands = [session_command()])]
pub struct Cli {
    #[command(subcommand)]
    pub command: Command,
}

impl Cli {
    /// Parse argv, exiting the way [`clap::Parser::parse`] does — except that a
    /// refusal clap could only raise once it had the *values*
    /// ([`StdoutFormat`]'s `--format text --compact`) is rendered against the
    /// verb that was invoked, not the root command (issue #1333). The derive's
    /// own error path formats every such error against the root, so
    /// `oneharness list --format text --compact` sent its reader to
    /// `Usage: oneharness <COMMAND>` — the one page that says nothing about
    /// the flags it just named. Exit code and message are unchanged: this
    /// decides which command's usage and `--help` hint the refusal carries.
    pub fn parse_or_exit() -> Self {
        use clap::{CommandFactory, FromArgMatches};

        let mut command = Self::command();
        // Parsed through `&mut command` so clap builds each matched subcommand
        // in place, giving it the usage name of the whole invocation
        // (`oneharness history list`) rather than its bare name.
        let matches = command.get_matches_mut();
        match Self::from_arg_matches(&matches) {
            Ok(cli) => cli,
            Err(refusal) => refusal
                .format(matched_command(&mut command, &matches))
                .exit(),
        }
    }
}

/// `oneharness session`, as the clap command [`Cli`] carries.
fn session_command() -> clap::Command {
    use clap::Args as _;
    SessionArgs::augment_args(clap::Command::new("session"))
        .subcommand_required(true)
        .arg_required_else_help(true)
}

/// What one invocation asked for: a [`Command`] verb, or a `session` verb.
#[derive(Debug)]
#[non_exhaustive]
pub enum Invocation {
    /// Every verb [`Cli`] parses into a [`Command`].
    Cli(Cli),
    /// `oneharness session <SUBCOMMAND>`.
    Session(SessionArgs),
}

impl Invocation {
    /// Parse argv as [`Cli::parse_or_exit`] does, including the `session`
    /// verbs.
    pub fn parse_or_exit() -> Self {
        use clap::{CommandFactory, FromArgMatches};

        let mut command = Cli::command();
        let matches = command.get_matches_mut();
        let parsed = match matches.subcommand() {
            Some(("session", sub)) => SessionArgs::from_arg_matches(sub).map(Invocation::Session),
            _ => Cli::from_arg_matches(&matches).map(Invocation::Cli),
        };
        match parsed {
            Ok(invocation) => invocation,
            Err(refusal) => refusal
                .format(matched_command(&mut command, &matches))
                .exit(),
        }
    }
}

/// Read what a named `run --session` session holds, without changing it.
#[derive(Args, Debug)]
pub struct SessionArgs {
    #[command(subcommand)]
    pub command: SessionCommand,
}

#[derive(Subcommand, Debug)]
#[non_exhaustive]
pub enum SessionCommand {
    /// Whether a named session's conversation can still be resumed, and how
    /// large its context is — read from the harness's own stored conversation,
    /// changing nothing.
    ///
    /// `status` is `resumable` when the record's conversation is still there
    /// (Claude Code's transcript in the `--cwd` project directory of its config
    /// directory, or codex's rollout under its `CODEX_HOME`), and
    /// `not-resumable` when nothing is recorded for `--session` in `--cwd`, the
    /// conversation it names is gone, or it belongs to a harness whose stored
    /// conversation oneharness does not read; `reason` says which.
    /// `context_tokens` is the size at the last model call — Claude Code's last
    /// assistant message's input + cache-read + cache-write tokens, codex's
    /// last `token_count` `last_token_usage.input_tokens` (which already counts
    /// its cached tokens) — or null, with `reason` saying why. Exits 0 for
    /// either status (`--format json` for the JSON document); a refused
    /// invocation exits 2.
    Context(SessionContextArgs),
}

#[derive(Args, Debug)]
pub struct SessionContextArgs {
    /// The caller-owned session name (`run --session <NAME>`); not empty.
    #[arg(long, value_name = "NAME", value_parser = non_empty_parser())]
    pub session: NonEmptyString,

    /// The project the session belongs to: the directory `run --session` ran
    /// in (default: the current directory).
    #[arg(long, value_name = "DIR")]
    pub cwd: Option<PathBuf>,

    /// Directory the session store lives in; must match the run's.
    /// Default: `<platform state dir>/oneharness/sessions`.
    #[arg(long, value_name = "DIR")]
    pub session_dir: Option<PathBuf>,

    /// Load configuration from exactly this file (repeatable).
    #[arg(long, value_name = "FILE")]
    pub config: Vec<PathBuf>,

    /// Ignore every configuration file and ONEHARNESS_* override.
    #[arg(long)]
    pub no_config: bool,

    /// `--format <text|json>` and `--compact`: how the answer reaches stdout.
    #[command(flatten)]
    pub stdout: StdoutFormat,
}

/// The deepest subcommand `matches` selected, or `command` itself when the
/// invocation named none — the command object whose usage a refusal about
/// those matches should carry.
fn matched_command<'a>(
    command: &'a mut clap::Command,
    matches: &clap::ArgMatches,
) -> &'a mut clap::Command {
    let Some((name, sub_matches)) = matches.subcommand() else {
        return command;
    };
    if command.find_subcommand(name).is_none() {
        return command;
    }
    let sub = command
        .find_subcommand_mut(name)
        .expect("the subcommand found immediately above");
    matched_command(sub, sub_matches)
}

#[derive(Subcommand, Debug)]
pub enum Command {
    /// Run a prompt across one or more harnesses — a fallback chain by default,
    /// all at once under --run-mode parallel; print a human-readable report
    /// (or the JSON one with `--format json` / `--compact`).
    ///
    /// Boxed because `RunArgs` is far larger than the other variants; keeping the
    /// enum small satisfies `clippy::large_enum_variant`.
    Run(Box<RunArgs>),
    /// List the supported harnesses (`--format json` for the JSON contract).
    List(ListArgs),
    /// Probe which harnesses are installed (binary + version); `--format json`
    /// for the JSON contract.
    Detect(DetectArgs),
    /// Show the effective layered configuration (`--format json` for the JSON
    /// contract): every field's value and which config file (or built-in
    /// default) it came from.
    Config(ConfigArgs),
    /// Merge the `[sync]` policy (permission rules, hooks, raw settings
    /// tables) into each harness's own project config file, so the policy
    /// also applies when the tools are used directly, without oneharness.
    /// Non-destructive: unrelated keys are preserved, lists are unioned. Reports
    /// what changed (`--format json` for the JSON contract).
    Sync(SyncArgs),
    /// Scaffold a starter `oneharness.toml` (a commented fallback-mode chain) at
    /// PATH (default `oneharness.toml`). Refuses to overwrite an existing file
    /// unless --force. Prints the path written; this is the one subcommand that
    /// CREATES config rather than reading it, so it takes no --config/--no-config.
    Init(InitArgs),
    /// Run the pre-tool gate for a harness: read that harness's hook event on
    /// stdin and, when it matches, emit the harness's native *deny* verdict on
    /// stdout (otherwise nothing — the call proceeds). This is what an installed
    /// `[[sync.hooks]]` hook invokes, so it is the runtime proof a synced hook is
    /// honored. Always exits 0 (a gate never blocks on its own error).
    Gate(GateArgs),
    /// Run the mock/spy responder for a harness: read its pre-tool hook event
    /// on stdin, append it to the spy log, and — when a `--rules` rule matches —
    /// emit the harness's native verdict on stdout: a *deny* (the model reads
    /// the message as tool feedback) or an *input rewrite* (the call runs with
    /// substituted arguments, e.g. a shell command swapped for a stub printing
    /// canned output). No match, or no rules, emits nothing (the call proceeds
    /// — spy-only). Installed the same way as `gate`, via a `[[sync.hooks]]` entry;
    /// exits 0 on any post-startup fault (never blocks a call on its own
    /// error), while a bad ruleset or an action the harness cannot express is
    /// a loud usage error up front.
    Mock(MockArgs),
    /// Act as a deterministic fake provider process, scripted by MOCK_* env
    /// variables. Usually selected through `run --mock-harness <ID>`.
    MockHarness,
    /// View and manage the standardized run history recorded by `run --history`.
    /// Every bounded subcommand prints a human-readable view by default; pass
    /// `--format json` for the programmatic contract.
    History(HistoryArgs),
    /// Initialize, inspect and audit confidentiality domains.
    Domain(DomainArgs),
    /// Report how much subscription headroom each harness identity has left
    /// (pass `--format json` for the programmatic contract).
    ///
    /// Every probe is free: no harness takes a model turn, so this is a
    /// pre-flight check you can run before launching long jobs. Each harness
    /// reports the headroom it can, and says plainly when it cannot — a missing
    /// binary, an unauthenticated harness, or a failed probe is reported as
    /// data, never as 0% used.
    Usage(UsageArgs),
    /// Interrupt the in-flight turn of a running `run --control --session <NAME>`
    /// without killing the dispatch or losing the session.
    ///
    /// This is a SEPARATE process from the run — which is the whole reason turn
    /// control is a socket rather than a flag: a supervisor watching a long turn
    /// go sideways can redirect it instead of destroying it. Pass `--input` to
    /// say what it should do instead, delivered with the stop as one operation:
    /// the answer then waits until the message has been written as the prompt
    /// of the turn that replaces the stopped one, and is a refusal — saying the
    /// redirection was not delivered — if that turn ends or the run exits first.
    /// Prints the control response frame on stdout (`--format json` for the
    /// JSON frame) and exits 0 when the interrupt was served, 1 when it was
    /// refused (with `reason`: `unsupported`, `not_running`, or
    /// `no_active_turn`).
    Interrupt(InterruptArgs),
    /// Compact a named session's context now, through the harness's own
    /// compaction: Claude Code's `/compact` on a fork of the session
    /// (`--resume <id> --fork-session`), Codex's `thread/fork` then
    /// `thread/compact/start` over its app-server.
    ///
    /// The session name is rebound to the compacted fork only once the
    /// compaction completes, so a cancelled (SIGINT/SIGTERM) or failed one
    /// leaves the session exactly as it was and the next `run --session`
    /// continues it uncompacted. Prints the outcome (`--format json` for the
    /// JSON document): `status` is `completed` (exit 0), or `cancelled`,
    /// `failed` or `unsupported` (exit 1), with `context_tokens_before`/
    /// `context_tokens_after` where the harness reports them and the
    /// compaction's own `usage`. A session unknown to the store, or bound to
    /// another harness than `--harness`, is refused (exit 2).
    Compact(CompactArgs),
}

#[derive(Args, Debug)]
pub struct CompactArgs {
    /// The caller-owned session name (`run --session <NAME>`); not empty.
    #[arg(long, value_name = "NAME", value_parser = non_empty_parser())]
    pub session: NonEmptyString,

    /// Directory the session store lives in; must match the run's.
    /// Default: `<platform state dir>/oneharness/sessions`.
    #[arg(long, value_name = "DIR")]
    pub session_dir: Option<PathBuf>,

    /// The harness identity the session is expected to be bound to
    /// (`<id>` or `<id>:<variant>`); default: the one the store recorded.
    #[arg(long, value_name = "ID")]
    pub harness: Option<String>,

    /// The project the session belongs to, and where the harness runs.
    #[arg(long, value_name = "DIR")]
    pub cwd: Option<PathBuf>,

    /// The model the compaction runs under (default: config).
    #[arg(long, value_name = "MODEL")]
    pub model: Option<String>,

    /// Extra environment variable KEY=VALUE for the harness (repeatable).
    #[arg(long = "env", value_name = "KEY=VALUE")]
    pub env: Vec<String>,

    /// Override a harness binary, `ID=PATH` (repeatable).
    #[arg(long, value_name = "ID=PATH")]
    pub bin: Vec<String>,

    /// Seconds before the compaction is abandoned as `failed` (default:
    /// config `timeout`; none when unset or 0).
    #[arg(long, value_name = "SECS")]
    pub timeout: Option<u64>,

    /// Load configuration from exactly this file (repeatable).
    #[arg(long, value_name = "FILE")]
    pub config: Vec<PathBuf>,

    /// Ignore every configuration file and ONEHARNESS_* override.
    #[arg(long)]
    pub no_config: bool,

    /// `--format <text|json>` and `--compact`: how the report reaches stdout.
    #[command(flatten)]
    pub stdout: StdoutFormat,
}

#[derive(Args, Debug)]
pub struct InterruptArgs {
    /// The caller-owned session handle the target run was started with
    /// (`run --control --session <NAME>`).
    #[arg(long, value_name = "NAME")]
    pub session: String,

    /// A user message delivered with the interrupt: the turn stops and this
    /// becomes the next one, in a single operation. Without it the interrupt is
    /// only a stop, and the session has to be redispatched to say anything.
    ///
    /// The run takes ownership of the message when it accepts the interrupt, so
    /// there is no window in which the turn is dead and the message is lost, and
    /// the answer frame says so. Refused (exit 2) when it is blank, past the
    /// length bound the refusal names, or carrying characters that are not
    /// message text.
    #[arg(long, value_name = "TEXT")]
    pub input: Option<String>,

    /// Directory the `--session` store (and its `control/` sockets) lives in;
    /// must match the run's. Default: `<platform state dir>/oneharness/sessions`.
    #[arg(long, value_name = "DIR")]
    pub session_dir: Option<PathBuf>,

    /// Working directory used to resolve the project the session belongs to
    /// (only used to report which harness the session is bound to).
    #[arg(long, value_name = "DIR")]
    pub cwd: Option<PathBuf>,

    /// `--format <text|json>` and `--compact`: how the report reaches stdout.
    #[command(flatten)]
    pub stdout: StdoutFormat,
}

/// Per-probe timeout when `--timeout` is not given. Generous next to the
/// single-digit seconds a probe's session startup takes, because the cost of
/// being too tight is a spurious "unknown" for a user who does have headroom.
///
/// Clap applies and renders it, so the value, the `--help` text, and the
/// documented default all read from here.
pub const USAGE_DEFAULT_TIMEOUT_SECS: u64 = 60;

#[derive(Args, Debug)]
pub struct UsageArgs {
    /// Probe every supported harness (the default when none are named).
    #[arg(long, conflicts_with = "harness")]
    pub all: bool,

    /// Harness id(s) to probe, `<id>` or `<id>:<variant>` (repeatable,
    /// comma-separated). A variant selects a *distinct identity* — the same
    /// per-process credential directory `run` would use — so two subscriptions
    /// of one harness are reported as separately attributed entries.
    #[arg(long, value_delimiter = ',', value_name = "ID")]
    pub harness: Vec<String>,

    /// Harness id(s) to drop from the all-harness sweep (repeatable,
    /// comma-separated). It narrows the sweep, so it cannot combine with
    /// --harness, which already states the selection outright.
    #[arg(
        long,
        value_delimiter = ',',
        value_name = "ID",
        conflicts_with = "harness"
    )]
    pub exclude: Vec<String>,

    /// Override a harness binary: --bin ID=PATH (repeatable).
    #[arg(long = "bin", value_name = "ID=PATH")]
    pub bin: Vec<String>,

    /// Working directory for the probes (also where config discovery starts).
    #[arg(long, value_name = "DIR")]
    pub cwd: Option<PathBuf>,

    /// Per-probe timeout in seconds. A probe that exceeds it is reported as
    /// unknown, never as headroom.
    ///
    /// Clap renders the default from [`USAGE_DEFAULT_TIMEOUT_SECS`] and rejects
    /// anything past the engine's own ceiling
    /// ([`oneharness_core::io::usage::MAX_TIMEOUT_SECS`], named in the rejection),
    /// so neither bound is restated here to drift from.
    #[arg(
        long,
        value_name = "SECS",
        default_value_t = USAGE_DEFAULT_TIMEOUT_SECS,
        value_parser = clap::value_parser!(u64)
            .range(1..=oneharness_core::io::usage::MAX_TIMEOUT_SECS)
    )]
    pub timeout: u64,

    /// Load configuration from these files only, skipping user/project
    /// discovery. Repeatable: files layer in the order given, each later file
    /// (and its own `extends` chain beneath it) overriding the earlier ones.
    #[arg(long, value_name = "PATH", conflicts_with = "no_config")]
    pub config: Vec<PathBuf>,

    /// Ignore all configuration files (also via ONEHARNESS_NO_CONFIG=1).
    #[arg(long)]
    pub no_config: bool,

    /// `--format <text|json>` and `--compact`: how the report reaches stdout.
    #[command(flatten)]
    pub stdout: StdoutFormat,
}

#[derive(Args, Debug)]
pub struct HistoryArgs {
    #[command(subcommand)]
    pub command: HistoryCommand,
}

#[derive(Subcommand, Debug)]
pub enum HistoryCommand {
    /// List recorded sessions, newest first: id, name, project, start time,
    /// harnesses, and record count. Reads the dated index for the last 7 UTC
    /// days unless --since or --all-time says otherwise.
    List(HistoryListArgs),
    /// Print the normalized records of one session, resolved by id or name (name
    /// is non-unique — the newest match wins unless --all is given), or one
    /// record by its history id.
    Show(HistoryShowArgs),
    /// Follow normalized history records continuously. Today's records are
    /// emitted first (or only records after --after, or from --since /
    /// --all-time), then new records as they are indexed. Output is one tagged
    /// JSON envelope per line.
    Watch(HistoryWatchArgs),
    /// Delete recorded sessions. Reports (`--format json` for the contract) what it
    /// WOULD remove and removes nothing unless --yes is given (so it is safe to
    /// run non-interactively first).
    Clear(HistoryClearArgs),
    /// Rewrite legacy 0.1/0.2/0.3 whole-record stores into the event-sourced
    /// 1.0 line format; reports each file rewritten (`--format json` for the
    /// contract). It writes session files only — `history reindex` indexes what
    /// it migrated.
    Migrate(HistoryMigrateArgs),
    /// Index every session line the dated index lacks: read every session file
    /// in the store and append one entry for each run or event line its date's
    /// segment does not hold yet, and the registry entry each recorded session
    /// lacks (what lists a session whose only turn is open). Idempotent and
    /// append-only — it never
    /// rewrites a segment, a legacy index file or a session file — and never
    /// run implicitly. Reports what it added to each segment and names every
    /// file it could not read (`--format json` for the contract).
    Reindex(HistoryReindexArgs),
    /// Read a run's pointer file (`run --history-pointer-file`): one line per
    /// harness run begun with history on, naming its session's store, project,
    /// session id and file. `oneharness history show <history_session>
    /// --project <project> --history-dir <history_dir>` opens a line's session
    /// file by name, for a run of any age; `history show <history-id>` finds a
    /// run the dated index holds.
    /// A missing file reads as empty; a torn or foreign line is counted as
    /// skipped, never an error.
    Pointers(HistoryPointersArgs),
    /// Record one native hook payload (read on stdin) into the history of the
    /// harness session that fired it: the command a synced `[[sync.hooks]]`
    /// entry runs (`oneharness history record {harness}`), so a session
    /// oneharness did not launch records itself as a regular history session.
    /// A prompt begins a turn, a question-tool answer begins one turn per
    /// answer, a tool payload adds the open turn's tool events, and a turn end
    /// closes it. Writes nothing to stdout, exits 0 when it recorded the payload
    /// or deliberately recorded nothing (inside a harness `oneharness run`
    /// launched, or for an event nothing is recorded for), and 1 with a reason
    /// on stderr otherwise; never 2, which a harness reads as blocking the
    /// prompt. The store is the one `history list` reads with no flags.
    Record(HistoryRecordArgs),
}

#[derive(Args, Debug)]
pub struct HistoryRecordArgs {
    /// The harness whose payload stdin holds: `claude-code` or `codex`.
    /// Optional to clap, so a hook missing it exits 1 rather than clap's 2.
    #[arg(value_name = "HARNESS")]
    pub harness: Option<String>,
}

#[derive(Args, Debug)]
pub struct HistoryPointersArgs {
    /// The pointer file to read.
    #[arg(value_name = "FILE", value_parser = non_empty_path_parser())]
    pub file: PathBuf,

    /// `--format <text|json>` and `--compact`: how the report reaches stdout.
    #[command(flatten)]
    pub stdout: StdoutFormat,
}

#[derive(Args, Debug)]
pub struct HistoryMigrateArgs {
    /// History directory to migrate (default: config `history_dir`,
    /// ONEHARNESS_HISTORY_DIR, else the platform state dir).
    #[arg(long, value_name = "DIR")]
    pub history_dir: Option<PathBuf>,

    /// Load configuration from these files only, skipping user/project
    /// discovery. Repeatable: files layer in the order given, each later file
    /// (and its own `extends` chain beneath it) overriding the earlier ones.
    #[arg(long, value_name = "PATH", conflicts_with = "no_config")]
    pub config: Vec<PathBuf>,

    /// Ignore all configuration files (also via ONEHARNESS_NO_CONFIG=1).
    #[arg(long)]
    pub no_config: bool,

    /// `--format <text|json>` and `--compact`: how the report reaches stdout.
    #[command(flatten)]
    pub stdout: StdoutFormat,
}

#[derive(Args, Debug)]
pub struct HistoryReindexArgs {
    /// History directory to reindex (default: config `history_dir`,
    /// ONEHARNESS_HISTORY_DIR, else the platform state dir).
    #[arg(long, value_name = "DIR")]
    pub history_dir: Option<PathBuf>,

    // llmlint: ignore-block[invalid_states_unrepresentable] the same `--config`/`--no-config` pair every other history verb takes; clap's `conflicts_with` makes both unreachable at the only boundary that constructs this struct, and `resolve_dir` reads them as one source.
    /// Load configuration from these files only, skipping user/project
    /// discovery. Repeatable: files layer in the order given, each later file
    /// (and its own `extends` chain beneath it) overriding the earlier ones.
    #[arg(long, value_name = "PATH", conflicts_with = "no_config")]
    pub config: Vec<PathBuf>,

    /// Ignore all configuration files (also via ONEHARNESS_NO_CONFIG=1).
    #[arg(long)]
    pub no_config: bool,
    // llmlint: ignore-end[invalid_states_unrepresentable]
    /// `--format <text|json>` and `--compact`: how the report reaches stdout.
    #[command(flatten)]
    pub stdout: StdoutFormat,
}

#[derive(Args, Debug)]
pub struct HistoryWatchArgs {
    /// Stream action event lines as they arrive, in addition to closing records.
    #[arg(long)]
    pub events: bool,

    // llmlint: ignore-block[invalid_states_unrepresentable] clap's derive cannot build one enum from several named flags, and `--since`/`--all-time`/`--days` are the CLI contract; `conflicts_with` makes every combination unreachable at the only boundary that constructs this struct, and `commands::history::chosen_window` folds the survivor into one `HistoryWindow` before any read. `--after` joins them because a cursor is the other answer to where a watch starts; the command folds all four into one `WatchStart`.
    /// Resume strictly after this history record UUID, without duplicating it.
    #[arg(long, value_name = "CURSOR")]
    pub after: Option<String>,

    /// Start from this UTC date's index segments rather than today's.
    #[arg(
        long,
        value_name = "YYYY-MM-DD",
        conflicts_with_all = ["after", "all_time"]
    )]
    pub since: Option<oneharness_core::io::history::UtcDate>,

    /// Start from the first record the index holds: every dated segment, and
    /// the legacy index an older oneharness kept.
    #[arg(long, conflicts_with = "after")]
    pub all_time: bool,

    /// Start from the beginning of the last N UTC days, today included
    /// (`--days 1` is today, the default start).
    #[arg(
        long,
        value_name = "N",
        conflicts_with_all = ["after", "since", "all_time"]
    )]
    pub days: Option<std::num::NonZeroU32>,
    // llmlint: ignore-end[invalid_states_unrepresentable]
    /// Emit only records carrying this exact KEY=VALUE label (repeatable; all
    /// filters must match).
    #[arg(long = "label", value_name = "KEY=VALUE")]
    pub label: Vec<String>,

    /// Emit only records from this variant name.
    #[arg(long, value_name = "NAME")]
    pub variant: Option<oneharness_core::domain::config::VariantName>,

    /// Follow only this session: its id (as `history list` prints it), or its
    /// name — the newest session so named whose labels match every `--label`,
    /// including one still running, or the first to appear if none exists yet.
    #[arg(long, value_name = "NAME|ID")]
    pub session: Option<oneharness_core::domain::history::HistorySessionSelector>,

    /// Follow records for this project; defaults to the current directory.
    #[arg(long, value_name = "DIR")]
    pub project: Option<PathBuf>,

    /// Follow records across every project.
    #[arg(long, conflicts_with = "project")]
    pub all_projects: bool,

    /// History directory to follow (default: config `history_dir`,
    /// ONEHARNESS_HISTORY_DIR, else the platform state dir).
    #[arg(long, value_name = "DIR")]
    pub history_dir: Option<PathBuf>,

    /// Streaming output format: `jsonl` (the default) is one typed envelope per
    /// line for programs; `text` is one readable line per event for a person.
    #[arg(
        long,
        value_parser = history_watch_format_parser(),
        default_value = "jsonl"
    )]
    pub format: HistoryWatchFormat,

    /// Load configuration from these files only, skipping user/project
    /// discovery. Repeatable: files layer in the order given, each later file
    /// (and its own `extends` chain beneath it) overriding the earlier ones.
    #[arg(long, value_name = "PATH", conflicts_with = "no_config")]
    pub config: Vec<PathBuf>,

    /// Ignore all configuration files (also via ONEHARNESS_NO_CONFIG=1).
    #[arg(long)]
    pub no_config: bool,
}

#[derive(Args, Debug)]
pub struct HistoryListArgs {
    /// List only sessions containing this variant name.
    #[arg(long, value_name = "NAME")]
    pub variant: Option<oneharness_core::domain::config::VariantName>,
    /// The project whose sessions to list (its history subdir); defaults to the
    /// current directory. Ignored when --all-projects is given.
    #[arg(long, value_name = "DIR")]
    pub project: Option<PathBuf>,

    /// List sessions across every project, not just one.
    #[arg(long, conflicts_with = "project")]
    pub all_projects: bool,

    // llmlint: ignore-block[invalid_states_unrepresentable] clap's derive cannot build one enum from several named flags, and `--since`/`--all-time`/`--days` are the CLI contract; `conflicts_with` makes every combination unreachable at the only boundary that constructs this struct, and `commands::history::chosen_window` folds the survivor into one `HistoryWindow` before any read.
    /// List sessions with runs indexed on or after this UTC date, instead of
    /// the last 7 UTC days.
    #[arg(long, value_name = "YYYY-MM-DD", conflicts_with = "all_time")]
    pub since: Option<oneharness_core::io::history::UtcDate>,

    /// List from every dated index segment, plus the legacy index an older
    /// oneharness kept, instead of the last 7 UTC days.
    #[arg(long)]
    pub all_time: bool,

    /// List sessions with runs indexed in the last N UTC days, today included,
    /// instead of the last 7.
    #[arg(long, value_name = "N", conflicts_with_all = ["since", "all_time"])]
    pub days: Option<std::num::NonZeroU32>,
    // llmlint: ignore-end[invalid_states_unrepresentable]
    /// History directory to read (default: config `history_dir`,
    /// ONEHARNESS_HISTORY_DIR, else the platform state dir).
    #[arg(long, value_name = "DIR")]
    pub history_dir: Option<PathBuf>,

    /// `--format <text|json>` and `--compact`: how the report reaches stdout.
    #[command(flatten)]
    pub stdout: StdoutFormat,

    /// Load configuration from these files only, skipping user/project
    /// discovery. Repeatable: files layer in the order given, each later file
    /// (and its own `extends` chain beneath it) overriding the earlier ones.
    #[arg(long, value_name = "PATH", conflicts_with = "no_config")]
    pub config: Vec<PathBuf>,

    /// Ignore all configuration files (also via ONEHARNESS_NO_CONFIG=1).
    #[arg(long)]
    pub no_config: bool,
}

#[derive(Args, Debug)]
pub struct HistoryShowArgs {
    /// Decrypt a session in this confidentiality domain (audited).
    #[arg(long)]
    // llmlint: ignore[invalid_states_unrepresentable] Task item 8 fixes the domain CLI argument; the real configuration loader validates the identity and declaration before use.
    pub domain: Option<String>,

    /// The session id or name to show, or one record's history id (a UUID).
    /// Optional with --last (the newest session).
    #[arg(value_name = "SESSION", required_unless_present = "last")]
    pub session: Option<String>,

    /// Show the most recent session (in the selected project scope) instead of
    /// naming one.
    #[arg(long, conflicts_with = "session")]
    pub last: bool,

    /// When the name matches more than one session, show all of them (records
    /// concatenated, newest first) rather than just the newest.
    #[arg(long)]
    pub all: bool,

    /// The project scope for resolving the session; defaults to the current
    /// directory. Ignored when --all-projects is given.
    #[arg(long, value_name = "DIR")]
    pub project: Option<PathBuf>,

    /// Resolve the session across every project, not just one.
    #[arg(long, conflicts_with = "project")]
    pub all_projects: bool,

    // llmlint: ignore-block[invalid_states_unrepresentable] clap's derive cannot build one enum from several named flags, and `--since`/`--all-time`/`--days` are the CLI contract; `conflicts_with` makes every combination unreachable at the only boundary that constructs this struct, and `commands::history::chosen_window` folds the survivor into one `HistoryWindow` before any read.
    /// Resolve a session name or --last among runs indexed on or after this
    /// UTC date, instead of the last 7 UTC days.
    #[arg(long, value_name = "YYYY-MM-DD", conflicts_with = "all_time")]
    pub since: Option<oneharness_core::io::history::UtcDate>,

    /// Resolve across every dated index segment plus the legacy index an older
    /// oneharness kept — which also finds a `<history-id>` the dated index does
    /// not hold.
    #[arg(long)]
    pub all_time: bool,

    /// Resolve a session name or --last among runs indexed in the last N UTC
    /// days, today included, instead of the last 7.
    #[arg(long, value_name = "N", conflicts_with_all = ["since", "all_time"])]
    pub days: Option<std::num::NonZeroU32>,
    // llmlint: ignore-end[invalid_states_unrepresentable]
    /// History directory to read (default: config `history_dir`,
    /// ONEHARNESS_HISTORY_DIR, else the platform state dir).
    #[arg(long, value_name = "DIR")]
    pub history_dir: Option<PathBuf>,

    /// `--format <text|json>` and `--compact`: how the report reaches stdout.
    #[command(flatten)]
    pub stdout: StdoutFormat,

    /// Load configuration from these files only, skipping user/project
    /// discovery. Repeatable: files layer in the order given, each later file
    /// (and its own `extends` chain beneath it) overriding the earlier ones.
    #[arg(long, value_name = "PATH", conflicts_with = "no_config")]
    pub config: Vec<PathBuf>,

    /// Ignore all configuration files (also via ONEHARNESS_NO_CONFIG=1).
    #[arg(long)]
    pub no_config: bool,
}

#[derive(Args, Debug)]
pub struct HistoryClearArgs {
    /// The project whose sessions to delete; defaults to the current directory.
    /// Ignored when --all-projects is given.
    #[arg(long, value_name = "DIR")]
    pub project: Option<PathBuf>,

    /// Delete sessions across every project.
    #[arg(long, conflicts_with = "project")]
    pub all_projects: bool,

    /// Actually delete. Without it, `clear` only reports what it would remove.
    #[arg(long)]
    pub yes: bool,

    /// History directory to operate on (default: config `history_dir`,
    /// ONEHARNESS_HISTORY_DIR, else the platform state dir).
    #[arg(long, value_name = "DIR")]
    pub history_dir: Option<PathBuf>,

    /// Load configuration from these files only, skipping user/project
    /// discovery. Repeatable: files layer in the order given, each later file
    /// (and its own `extends` chain beneath it) overriding the earlier ones.
    #[arg(long, value_name = "PATH", conflicts_with = "no_config")]
    pub config: Vec<PathBuf>,

    /// Ignore all configuration files (also via ONEHARNESS_NO_CONFIG=1).
    #[arg(long)]
    pub no_config: bool,

    /// `--format <text|json>` and `--compact`: how the report reaches stdout.
    #[command(flatten)]
    pub stdout: StdoutFormat,
}

#[derive(Args, Debug)]
pub struct RunArgs {
    /// Run against every supported harness.
    #[arg(long, conflicts_with = "harness")]
    pub all: bool,

    /// Harness id(s) to run (repeatable, comma-separated). See `oneharness list`.
    #[arg(long, value_delimiter = ',', value_name = "ID")]
    pub harness: Vec<String>,

    /// Replace this selected harness's provider process with oneharness's
    /// deterministic MOCK_*-scripted responder (repeatable).
    #[arg(long, value_name = "ID")]
    pub mock_harness: Vec<String>,

    /// Harness id(s) to exclude when using --all (repeatable, comma-separated).
    #[arg(long, value_delimiter = ',', value_name = "ID")]
    pub exclude: Vec<String>,

    /// The prompt to send. Repeatable: passing it more than once (or combining
    /// it with multiple --prompt-file) runs a **batch** — one harness fanned over
    /// each prompt, sharing the cacheable --system/model prefix (see
    /// --batch-strategy). Combined prompt order is every --prompt, then every
    /// --prompt-file.
    ///
    /// `allow_hyphen_values` so a prompt that begins with `-`/`--` (or YAML
    /// front matter's `---`) is taken as the value rather than parsed as a flag.
    #[arg(long, allow_hyphen_values = true)]
    pub prompt: Vec<String>,

    /// Read a prompt from a file, or '-' for stdin. Repeatable: each file is one
    /// whole prompt (the file is not split per line); '-' may appear only once.
    /// Combines with --prompt to form a batch (see --prompt / --batch-strategy).
    #[arg(long, value_name = "PATH")]
    pub prompt_file: Vec<String>,

    /// Model passed to each harness that supports a model flag. Repeatable: pass
    /// it more than once (or set config `models`) to **fan out over models**. In
    /// the default `fallback` run mode the (harness, model) pairs are tried in
    /// priority order (harness-major, model-minor) and a per-model rejection
    /// (unknown model / rate limit) falls through to the next model; under
    /// --run-mode parallel that runs the harness × model cross-product (each
    /// selected harness once per model). A CLI value overrides config
    /// `model`/`models`. More than one model is incompatible with a batch
    /// (multi-prompt) run and with --resume / --fork / --session; it is
    /// incompatible with --stream only in `parallel` mode, since under fallback
    /// the pairs are tried one at a time and only the one that runs streams.
    #[arg(long)]
    pub model: Vec<String>,

    /// System text supplied to every harness, always outside the child's argv.
    /// Claude Code uses a private --append-system-prompt-file; other harnesses
    /// fold it into the user turn. Goose loses native system-slot priority.
    /// With --replace-system it replaces the harness's own system prompt instead.
    /// Values beginning with `-`/`--` or `---` front matter are accepted as text.
    #[arg(long, value_name = "TEXT", allow_hyphen_values = true)]
    pub system: Option<String>,

    /// Reasoning / thinking effort, forwarded verbatim to each harness that
    /// exposes it on the argv: Claude Code's --effort (low/medium/high/max/auto)
    /// and Codex's model_reasoning_effort (minimal/low/medium/high/xhigh). Pick a
    /// value your chosen model accepts — oneharness does not interpret it, so an
    /// unsupported value surfaces as that harness's own error, not a guess. A
    /// harness with no headless reasoning flag (every harness but claude-code and
    /// codex; the rest set effort via config only) is a loud usage error rather
    /// than a silent drop, so scope this per harness (config `[harness.<id>]
    /// reasoning`) when a selection mixes them. Overrides config `reasoning`.
    #[arg(long, value_name = "EFFORT")]
    pub reasoning: Option<String>,

    /// Read the system prompt from a file, or '-' for stdin — the file-based
    /// counterpart to --system (mirroring --prompt-file), for a system prompt too
    /// large to pass as an argv string: a big --system value can trip the OS
    /// single-argument limit and fail at spawn with `Argument list too long`
    /// (E2BIG) before any harness runs. Mutually exclusive with --system; config
    /// `system` remains the fallback for both. Front-matter/leading-`-` content is
    /// safe because it comes from the file, not argv. Only one input may read
    /// stdin, so '-' here cannot combine with `--prompt-file -`.
    #[arg(long, value_name = "PATH", conflicts_with = "system")]
    pub system_file: Option<String>,

    /// Continue a prior session: send the prompt as the next turn of `<SESSION>`.
    /// Single-harness only (a session belongs to one harness) and only for
    /// harnesses that support it (see `supports_resume` in `oneharness list`).
    #[arg(long, value_name = "SESSION", conflicts_with = "all")]
    pub resume: Option<String>,

    /// Fork the resumed session instead of appending to it: branch a new session
    /// from `<SESSION>` so the original (and its cached prefix) is untouched and can
    /// seed independent follow-ups. Requires --resume, and only for harnesses that
    /// support it (see `supports_fork` in `oneharness list`); others are a usage
    /// error rather than a silent linear resume.
    #[arg(long, requires = "resume")]
    pub fork: bool,

    /// Continue (or start) a named conversation by a stable, caller-owned handle.
    /// oneharness maps `<NAME>` to the harness's native session id in a small store,
    /// so you thread ONE name across turns instead of extracting and re-passing
    /// the id yourself: the first `--session <name>` run starts fresh and captures
    /// the id; later runs with the same name resume it. In the default fallback
    /// run mode it binds to the first session-capable harness in the priority
    /// chain (the one fallback settles on under stable availability); under
    /// --run-mode parallel it is single-harness. Only for harnesses that expose a
    /// session id headlessly (see `session_capable` in `oneharness list`); others
    /// are a loud usage error. When no output format is pinned, oneharness selects
    /// that harness's session-id-bearing format automatically; an explicit
    /// --output-format/config `output_format` that cannot carry the id is a usage
    /// error rather than a silent no-op. The lower-level, per-invocation
    /// counterpart to --resume — mutually exclusive with --resume/--fork/--all
    /// and with a batch (multi-prompt) run.
    #[arg(long, value_name = "NAME", conflicts_with_all = ["resume", "fork", "all"])]
    pub session: Option<String>,

    /// Directory the `--session` store lives in (default: `<platform state dir>`/
    /// oneharness/sessions). Like --resume/--fork, a per-invocation knob with no
    /// config/env layer; mainly for isolating the store in tests and scripts.
    #[arg(long, value_name = "DIR")]
    pub session_dir: Option<PathBuf>,

    /// Open an out-of-band turn-control socket for the run's lifetime, so a
    /// separate `oneharness interrupt --session <NAME>` process can abort the
    /// in-flight turn without killing this dispatch or losing the session.
    ///
    /// Requires --session (the socket is addressed by that caller-owned name;
    /// oneharness never infers one) and one live turn: a fallback chain of any
    /// length (the default mode starts candidates one at a time), or exactly
    /// one harness under --run-mode parallel. Every candidate must declare a
    /// control mechanism (see `control` in `oneharness list`) — an unsupported
    /// harness is a loud usage error, never a socket that reports success while
    /// the turn keeps running. The socket lives at
    /// `<session-dir>/control/<NAME>.sock`, mode 0600, and is removed when the run
    /// exits. Unix only. Without this flag nothing changes: no socket, no extra
    /// process, and the same argv.
    #[arg(long)]
    pub control: bool,

    /// Override the output format requested from each harness (default: the
    /// per-harness default; see `oneharness list`). Affects both the emitted
    /// format flag and how `text` is extracted. With --session, the explicit
    /// format keeps authority only when it can emit that harness's session id;
    /// an incompatible format is a loud usage error.
    #[arg(long, value_parser = output_format_parser())]
    pub output_format: Option<OutputFormat>,

    /// Surface each harness's normalized tool-call `events`. Selects the
    /// harness's events-capable output format when its default carries no tool
    /// transcript (e.g. Claude Code → stream-json), unless --output-format is set
    /// explicitly. Harnesses whose default already carries a transcript (Codex,
    /// OpenCode, Cursor) report `events` regardless; this flag just makes the
    /// upgrade explicit and covers the rest. With --session, an explicit format
    /// must also carry the session id.
    #[arg(long)]
    pub events: bool,

    /// Stream normalized events to stdout as they occur (one harness at a time),
    /// then a final result line — instead of one report at the end. Implies
    /// --events' format selection. Lets a consumer short-circuit (close stdin /
    /// signal) the moment it observes a disallowed action. Mutually exclusive with
    /// --schema and batch prompts, and — under --run-mode parallel — with a
    /// multi-harness selection or a model fan-out (their streams would
    /// interleave). In the default fallback mode a whole candidate chain IS allowed,
    /// over harnesses and over models alike: candidates run one at a time, only
    /// the one that runs publishes, and the chain selects the same candidate a
    /// buffered run would. Also settable via `stream` in config or
    /// ONEHARNESS_STREAM — most naturally in the config of a consumer that always
    /// reads events, so no wrapper has to inject the flag per invocation.
    /// However the stream was selected, stdout is the readable text stream (one
    /// line per event, then the text report) unless `--format json` asks for
    /// the NDJSON event/result protocol a program reads.
    // llmlint: ignore[invalid_states_unrepresentable] clap's `conflicts_with` makes both-true unreachable at the only boundary that constructs RunArgs, and this is the established spelling of a config-overriding toggle here (`--history`/`--no-history`); a lone Option<bool> would break that symmetry and clap's own `--no-` flag rendering.
    #[arg(long, conflicts_with = "no_stream")]
    pub stream: bool,

    /// Do NOT stream this run, overriding `stream` in config or ONEHARNESS_STREAM.
    // llmlint: ignore[invalid_states_unrepresentable] The negative half of the same clap-exclusive pair; see the note on `stream`.
    #[arg(long)]
    pub no_stream: bool,

    /// Mock/spy the selected harnesses' tool calls FOR THIS RUN ONLY: a JSON
    /// ruleset (same format as `oneharness mock --rules`) whose matching rules
    /// deny a call or rewrite its input. Delivery is ephemeral and layers on
    /// top of any existing workspace config: Claude Code takes the hook on the
    /// argv (--settings, zero file mutation); the other harnesses get a
    /// project-scope install via the non-destructive merge, snapshotted and
    /// restored after the run (Codex's hook-engine opt-in flags are appended
    /// automatically). A selected harness whose hooks cannot fire this way
    /// (qwen, copilot), or a rule action it cannot express, is a loud usage
    /// error before anything spawns.
    #[arg(long, value_name = "PATH", conflicts_with = "print_command")]
    pub mock_rules: Option<PathBuf>,

    /// Append one JSONL record per observed tool call (the raw hook event plus
    /// the action taken) to this file — the spy channel, recording the
    /// original call even when a rewrite substituted its input. Works with or
    /// without --mock-rules (alone it is a pure observer: every call allowed
    /// through, all of them recorded). Same ephemeral delivery as
    /// --mock-rules.
    #[arg(long, value_name = "PATH", conflicts_with = "print_command")]
    pub spy_file: Option<PathBuf>,

    /// Constrain each harness's final answer to this JSON Schema file
    /// (structured output). The schema is delivered natively where the harness
    /// supports it (Claude Code's --json-schema, with or without --image; Codex's
    /// --output-schema, with or without --image, for a schema OpenAI strict mode
    /// accepts) and via the prompt otherwise; the response is validated and, on
    /// failure, re-prompted up to --schema-max-retries times. Each result gains
    /// `structured`, `schema_valid`, `schema_attempts`, and `schema_error`.
    #[arg(long, value_name = "PATH")]
    pub schema: Option<PathBuf>,

    /// Max retries when a response fails schema validation (default 2; only with
    /// --schema). The harness is invoked at most 1 + N times per run.
    #[arg(long, value_name = "N")]
    pub schema_max_retries: Option<u32>,

    /// Max retries after Codex reports `server_overloaded` with no work (default
    /// 2). Each retry waits with bounded exponential backoff; 0 disables retry.
    #[arg(long, value_name = "N")]
    pub server_overloaded_max_retries: Option<u32>,

    /// Write each harness's raw stdout/stderr to `<DIR>/<harness>.stdout` and
    /// `<DIR>/<harness>.stderr` (in addition to the JSON report on stdout).
    #[arg(long, value_name = "DIR")]
    pub output_dir: Option<PathBuf>,

    /// Per-harness timeout in seconds. By default there is no deadline (or use
    /// 0 explicitly). Prompt-capable modes retain a 120s approval-wait safety
    /// deadline unless a timeout, including 0, is explicitly selected.
    #[arg(long, value_name = "SECS")]
    pub timeout: Option<u64>,

    /// Compact a session's context once it reaches N tokens (a positive
    /// integer). Claude Code: CLAUDE_CODE_AUTO_COMPACT_WINDOW (N + 33000);
    /// Codex: model_auto_compact_token_limit. A harness without a knob runs
    /// anyway and its result carries a diagnostic.
    #[arg(long, value_name = "N")]
    pub auto_compact_tokens: Option<std::num::NonZeroU64>,

    /// Load only these built-in tool classes: shell, read (comma-separated,
    /// or repeat the flag; the occurrences are joined). Every other built-in
    /// tool is not loaded (Claude Code: --tools Bash Read; Codex: every tool
    /// its config can remove). `--tool-set ""` loads none.
    #[arg(long, value_name = "CLASSES", value_parser = tool_set_parser)]
    pub tool_set: Vec<ToolSetArg>,

    /// Load no skills list (Claude Code: --disable-slash-commands; Codex:
    /// skills.include_instructions=false).
    #[arg(long)]
    pub no_skills: bool,

    /// Load no MCP server or MCP tool (Claude Code: --strict-mcp-config;
    /// Codex: each configured server disabled, apps off).
    #[arg(long)]
    pub no_mcp: bool,

    /// Make the system text (--system / --system-file / config `system`)
    /// replace each harness's own system prompt instead of being appended to
    /// it (Claude Code: --system-prompt-file; Codex: -c
    /// model_instructions_file=; Qwen: QWEN_SYSTEM_MD). A harness with no
    /// replacing knob is refused for the run (`unsupported_input`), never
    /// handed the text to append. Without system text it changes nothing.
    #[arg(long)]
    pub replace_system: bool,

    /// Attach an image file to the prompt as an image the model sees
    /// (repeatable), in the order named; a file named twice is attached once.
    /// Each is labelled `Image: <PATH>` as typed, and one over its harness's
    /// unscaled limit is cut into full-resolution parts, each labelled with
    /// its region. A missing or unreadable file is refused before any
    /// harness starts; a harness without image input, or one that cannot
    /// carry this many images in a turn, is refused for the run
    /// (`unsupported_input`), so a fallback chain moves on.
    #[arg(long = "image", value_name = "PATH")]
    pub image: Vec<PathBuf>,

    /// Require a repository skill by name (repeatable): each is delivered
    /// into every candidate's context, in this order, and recorded in each
    /// result's `skills`. It is found from --cwd upward to the repository root,
    /// in `.agents/skills/NAME/SKILL.md` then `.claude/skills/NAME/SKILL.md`; a
    /// skill that is not found refuses the run (exit 2) before anything spawns.
    #[arg(long = "require-skill", value_name = "NAME")]
    // llmlint: ignore[invalid_states_unrepresentable] These feed `RunRequest.required_skills`, whose shared contract fixes required skill names as plain strings; each is validated by `skills::validate_name` (inside `skills::locate`) before anything spawns, and an invalid one refuses the run with exit 2.
    pub require_skill: Vec<String>,

    /// Working directory each harness process runs in.
    #[arg(long, value_name = "DIR")]
    pub cwd: Option<PathBuf>,

    /// Extra environment variable KEY=VALUE for each harness (repeatable).
    #[arg(long = "env", value_name = "KEY=VALUE")]
    pub env: Vec<String>,

    /// Approval mode requested from each harness: read-only, plan, default, edit,
    /// auto, or bypass (default: default). Each harness maps it to its native
    /// mechanism; `oneharness list` shows which modes each supports. A mode a
    /// selected harness can't express is refused up front; one that may block on
    /// a prompt headlessly is warned about and run with a 120s approval-wait
    /// safety deadline. Setting --timeout 0 explicitly removes that protection.
    /// Supersedes --bypass / --no-bypass.
    #[arg(long, value_parser = mode_parser(), conflicts_with_all = ["bypass", "no_bypass"])]
    pub mode: Option<PermissionMode>,

    /// Do NOT request each harness's bypass/yolo mode. Shorthand for `--mode
    /// default`.
    #[arg(long)]
    pub no_bypass: bool,

    /// Request bypass mode even when config sets `bypass`/`mode`. Shorthand for
    /// `--mode bypass`.
    #[arg(long, conflicts_with = "no_bypass")]
    pub bypass: bool,

    /// Silence the warning that the chosen mode may block on an approval prompt
    /// for a selected harness (the run proceeds either way). Use when allow-rules
    /// have been synced so the prompt never fires.
    #[arg(long)]
    pub permit_prompts: bool,

    /// Load configuration from these files only, skipping user/project
    /// discovery. Repeatable: files layer in the order given, each later file
    /// (and its own `extends` chain beneath it) overriding the earlier ones.
    #[arg(long, value_name = "PATH", conflicts_with = "no_config")]
    pub config: Vec<PathBuf>,

    /// Ignore all configuration files (also via ONEHARNESS_NO_CONFIG=1).
    #[arg(long)]
    pub no_config: bool,

    /// Maximum harnesses (or, in a batch run, prompts) to run concurrently
    /// (default: all at once).
    #[arg(long, value_name = "N")]
    pub max_parallel: Option<usize>,

    /// How a **batch** run (more than one prompt) schedules its calls (no effect on
    /// a single-prompt run). `speed` (the DEFAULT) fires all prompts at once for
    /// minimum wall-clock. `min-tokens` reduces tokens by warming the shared
    /// --system as a session on the first prompt and forking it for the rest, so
    /// the fan-out reuses the cached prefix — but only on a harness whose fork
    /// reuses the cache (today Claude Code only; see `fork_reuses_cache` in
    /// `oneharness list`). On any other harness `min-tokens` only orders the calls
    /// (no saving, with a stderr warning), so `speed` is the safe default.
    #[arg(long, value_parser = batch_strategy_parser(), value_name = "STRATEGY")]
    pub batch_strategy: Option<BatchStrategy>,

    /// How the selected harnesses are run (also `run_mode` in config /
    /// ONEHARNESS_RUN_MODE). `fallback` (the DEFAULT) runs them in **priority
    /// order** (the --harness / config order, else registry order under --all)
    /// and stops at the first that actually runs the task, falling through only
    /// harnesses that cannot run at all — not installed, unspawnable, or rejected
    /// before doing any work (auth / no-credit quota). A real task failure or a
    /// timeout does NOT fall through (it would mask a real failure), and neither
    /// does a candidate whose result shows work done (a tool call, or billed
    /// tokens/cost) whatever its terminal record says. Over two or more
    /// candidates a chain is incompatible with a batch run and with --resume /
    /// --fork (each pins one harness's native id); a one-candidate chain runs
    /// them as the single-harness run. --session and --stream are supported.
    /// Every listed harness is validated up front, so a flag unsupported by ANY
    /// candidate is a usage error even if that harness is never reached —
    /// keeping the command valid for the whole set. `parallel` (the opt-in) runs
    /// them all at once and reports each.
    #[arg(long, value_parser = run_mode_parser(), value_name = "MODE")]
    pub run_mode: Option<RunMode>,

    /// Build and report each command without executing it (dry run).
    #[arg(long)]
    pub print_command: bool,

    /// Override a harness binary: --bin ID=PATH (repeatable). Also via
    /// `ONEHARNESS_BIN_<ID>` env vars.
    #[arg(long = "bin", value_name = "ID=PATH")]
    pub bin: Vec<String>,

    /// Treat a not-installed harness as a failure (non-zero exit).
    #[arg(long)]
    pub require_available: bool,

    /// Record a normalized, cross-harness history of this run to disk (opt-in;
    /// off by default). Also settable via `history` in config or ONEHARNESS_HISTORY
    /// — most naturally in a user-level config.toml, to turn it on everywhere.
    /// Never written under --print-command. See `oneharness history` to view it.
    #[arg(long, conflicts_with = "no_history")]
    pub history: bool,

    /// Do NOT record history for this run, overriding `history` in config or
    /// ONEHARNESS_HISTORY.
    #[arg(long)]
    pub no_history: bool,

    /// Directory history is written to (default: `<platform state dir>`/oneharness/
    /// history; also `history_dir` in config or ONEHARNESS_HISTORY_DIR).
    #[arg(long, value_name = "DIR")]
    pub history_dir: Option<PathBuf>,

    /// Append one line per harness run this run begins (with history on) to
    /// this file, saying where its history session went — so a consumer that
    /// starts many runs finds their sessions by reading one small file. Also
    /// `history_pointer_file` in config or ONEHARNESS_HISTORY_POINTER_FILE.
    /// Read it back with `oneharness history pointers <FILE>`.
    #[arg(long, value_name = "FILE")]
    pub history_pointer_file: Option<PathBuf>,

    /// Human-meaningful label for this session, shown by `oneharness history list`
    /// and resolvable by `oneharness history show`. Defaults to a slug of the
    /// first prompt.
    #[arg(long, value_name = "NAME")]
    pub history_name: Option<String>,

    /// Attach a validated KEY=VALUE label to every history record (repeatable).
    /// Labels from the CLI override the same keys from
    /// ONEHARNESS_HISTORY_LABELS and config `history_labels`.
    #[arg(long = "history-label", value_name = "KEY=VALUE")]
    pub history_label: Vec<String>,

    /// `--format <text|json>` and `--compact`: how the report reaches stdout.
    #[command(flatten)]
    pub stdout: StdoutFormat,

    /// Extra arguments appended verbatim to each harness command, after `--`.
    /// Intended for single-harness runs (the flags differ per harness).
    #[arg(last = true, value_name = "HARNESS_ARG")]
    pub passthrough: Vec<String>,
}

#[derive(Args, Debug)]
pub struct ListArgs {
    /// `--format <text|json>` and `--compact`: how the report reaches stdout.
    #[command(flatten)]
    pub stdout: StdoutFormat,
}

#[derive(Args, Debug)]
pub struct ConfigArgs {
    /// Discover the project config from this directory (mirrors `run --cwd`),
    /// so the output shows exactly what a run there would load.
    #[arg(long, value_name = "DIR")]
    pub cwd: Option<PathBuf>,

    /// Load configuration from these files only, skipping user/project
    /// discovery. Repeatable: files layer in the order given, each later file
    /// (and its own `extends` chain beneath it) overriding the earlier ones.
    #[arg(long, value_name = "PATH", conflicts_with = "no_config")]
    pub config: Vec<PathBuf>,

    /// Ignore all configuration files (also via ONEHARNESS_NO_CONFIG=1).
    #[arg(long)]
    pub no_config: bool,

    /// `--format <text|json>` and `--compact`: how the report reaches stdout.
    #[command(flatten)]
    pub stdout: StdoutFormat,
}

#[derive(Args, Debug)]
pub struct SyncArgs {
    /// Project directory whose harness config files are written (mirrors
    /// `run --cwd`; defaults to the current directory). Project config
    /// discovery also starts here.
    #[arg(long, value_name = "DIR")]
    pub cwd: Option<PathBuf>,

    /// Harness id(s) to sync (default: every harness that has something to
    /// sync). Repeatable, comma-separated.
    #[arg(long, value_delimiter = ',', value_name = "ID")]
    pub harness: Vec<String>,

    /// Check only: report what would change and exit 1 if anything is out of
    /// sync, writing nothing. For CI.
    #[arg(long)]
    pub check: bool,

    /// Hold each harness's allow/deny list to exactly the configured one, in
    /// source order: entries removed from the config, and entries added to the
    /// harness file by hand, are dropped. Every other key is merged as usual.
    /// With --check, any difference in those lists (extras included) exits 1,
    /// and the report names each added and removed entry.
    #[arg(long)]
    pub exact: bool,

    /// Install hooks into the user-global config location (resolved from $HOME /
    /// $XDG_CONFIG_HOME) instead of the project. Only `[[sync.hooks]]` entries have a
    /// global mapping; permission rules and raw `settings` are project-scoped, so
    /// a config that sets them is a usage error under --global.
    #[arg(long)]
    pub global: bool,

    /// Load configuration from these files only, skipping user/project
    /// discovery. Repeatable: files layer in the order given, each later file
    /// (and its own `extends` chain beneath it) overriding the earlier ones.
    #[arg(long, value_name = "PATH", conflicts_with = "no_config")]
    pub config: Vec<PathBuf>,

    /// Ignore all configuration files (also via ONEHARNESS_NO_CONFIG=1).
    #[arg(long)]
    pub no_config: bool,

    /// `--format <text|json>` and `--compact`: how the report reaches stdout.
    #[command(flatten)]
    pub stdout: StdoutFormat,
}

#[derive(Args, Debug)]
pub struct InitArgs {
    /// Where to write the starter config (default: `oneharness.toml` in the
    /// current directory). An explicit path lets a tool scaffold differently
    /// named configs, e.g. `oneharness init oneharness.judge.toml`.
    #[arg(value_name = "PATH", default_value = "oneharness.toml")]
    pub path: PathBuf,

    /// Overwrite PATH if it already exists. Without it, an existing file is a
    /// loud error (nothing is written) so a scaffold never clobbers real config.
    #[arg(long)]
    pub force: bool,
}

#[derive(Args, Debug)]
pub struct GateArgs {
    /// Harness id whose hook protocol to speak (see `oneharness list`).
    #[arg(value_name = "ID")]
    pub harness: String,

    /// Block any tool call whose hook event (the JSON the harness pipes to
    /// stdin) contains this substring; everything else is allowed (empty
    /// stdout). Without it the gate allows everything — the inert default.
    #[arg(long, value_name = "SUBSTR")]
    pub deny_if_contains: Option<String>,

    /// Reason surfaced to the model when a call is blocked.
    #[arg(
        long,
        value_name = "TEXT",
        default_value = "blocked by oneharness gate"
    )]
    pub reason: String,
}

#[derive(Args, Debug)]
pub struct MockArgs {
    /// Harness id whose hook protocol to speak (see `oneharness list`).
    #[arg(value_name = "ID")]
    pub harness: String,

    /// JSON ruleset deciding which tool calls to intercept and how (first
    /// matching rule wins): {"rules":[{"match":{"tool":…,"event_contains":…},
    /// "action":{"deny":{"message":…}} | {"rewrite":{"input":{…}}}}]}. Without
    /// it every call is allowed through and only spied on.
    #[arg(long, value_name = "PATH")]
    pub rules: Option<PathBuf>,

    /// Append one JSONL record per observed hook event (the raw event plus the
    /// action taken) to this file — the spy channel, recording the *original*
    /// tool call even when a rewrite substituted its input. Also settable via
    /// ONEHARNESS_SPY_FILE (the flag wins); absent means no spy log.
    #[arg(long, value_name = "PATH")]
    pub spy_file: Option<PathBuf>,
}

#[derive(Args, Debug)]
pub struct DetectArgs {
    /// Probe every supported harness (the default when none are named).
    #[arg(long, conflicts_with = "harness")]
    pub all: bool,

    /// Harness id(s) to probe (repeatable, comma-separated).
    #[arg(long, value_delimiter = ',', value_name = "ID")]
    pub harness: Vec<String>,

    /// Harness id(s) to exclude (repeatable, comma-separated).
    #[arg(long, value_delimiter = ',', value_name = "ID")]
    pub exclude: Vec<String>,

    /// Override a harness binary: --bin ID=PATH (repeatable).
    #[arg(long = "bin", value_name = "ID=PATH")]
    pub bin: Vec<String>,

    /// Load configuration from these files only, skipping user/project
    /// discovery. Repeatable: files layer in the order given, each later file
    /// (and its own `extends` chain beneath it) overriding the earlier ones.
    #[arg(long, value_name = "PATH", conflicts_with = "no_config")]
    pub config: Vec<PathBuf>,

    /// Ignore all configuration files (also via ONEHARNESS_NO_CONFIG=1).
    #[arg(long)]
    pub no_config: bool,

    /// Exit non-zero if any probed harness is not installed.
    #[arg(long)]
    pub require_available: bool,

    /// `--format <text|json>` and `--compact`: how the report reaches stdout.
    #[command(flatten)]
    pub stdout: StdoutFormat,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_guard_skips_the_value_of_every_domain_exec_option_that_takes_one() {
        // The guard reads the domain `domain exec` enters past the options
        // that take a value; its list must be exactly clap's, or an option's
        // value would be taken for the domain (or the domain for a value).
        use clap::CommandFactory;
        let cli = Cli::command();
        let exec = cli
            .find_subcommand("domain")
            .and_then(|domain| domain.find_subcommand("exec"))
            .expect("the domain exec verb");
        let mut declared: Vec<String> = exec
            .get_arguments()
            .filter(|arg| arg.get_action().takes_values() && !arg.is_positional())
            .filter_map(|arg| arg.get_long().map(|long| format!("--{long}")))
            .collect();
        declared.sort();
        let mut guarded: Vec<&str> =
            oneharness_core::domain::boundary::DOMAIN_EXEC_VALUE_OPTIONS.to_vec();
        guarded.sort_unstable();
        assert_eq!(declared, guarded);
    }

    #[test]
    fn the_readme_history_synopsis_names_only_real_flags_and_values() {
        // README.md's `history` synopsis is read against the clap definition
        // it documents: every `--flag` it shows is that verb's, and every
        // `--flag a|b` value list is exactly the values the verb accepts.
        use clap::CommandFactory;
        let cli = Cli::command();
        let history = cli.find_subcommand("history").expect("the history verb");
        let readme = include_str!("../README.md").replace("\r\n", "\n");
        let synopsis: Vec<&str> = readme
            .lines()
            .filter(|line| line.starts_with("oneharness history "))
            .collect();
        assert!(
            synopsis
                .iter()
                .any(|line| line.starts_with("oneharness history watch ")),
            "README.md must carry the history watch synopsis"
        );
        for line in synopsis {
            let usage = line.split(" # ").next().unwrap_or(line);
            let mut words = usage.split_whitespace().skip(2);
            let verb = words.next().expect("a history subcommand");
            let command = history
                .find_subcommand(verb)
                .unwrap_or_else(|| panic!("README.md names `history {verb}`: {line}"));
            let words: Vec<&str> = words
                .map(|word| word.trim_matches(|c| matches!(c, '[' | ']' | '|')))
                .collect();
            for (i, word) in words.iter().enumerate() {
                let Some(long) = word.strip_prefix("--") else {
                    continue;
                };
                let arg = command
                    .get_arguments()
                    .find(|arg| arg.get_long() == Some(long))
                    .unwrap_or_else(|| {
                        panic!("README.md shows `--{long}` on `history {verb}`: {line}")
                    });
                let Some(values) = words
                    .get(i + 1)
                    .filter(|value| value.contains('|') && !value.starts_with('<'))
                else {
                    continue;
                };
                let documented: Vec<&str> = values.split('|').collect();
                let accepted: Vec<String> = arg
                    .get_possible_values()
                    .iter()
                    .map(|value| value.get_name().to_string())
                    .collect();
                assert_eq!(documented, accepted, "`history {verb} --{long}`: {line}");
            }
        }
    }

    #[test]
    fn stdout_format_defaults_to_text_unless_compact_asks_for_json() {
        assert_eq!(
            StdoutFormat::from_flags(None, false).unwrap(),
            StdoutFormat::DefaultText
        );
        assert_eq!(
            StdoutFormat::from_flags(None, true).unwrap(),
            StdoutFormat::Json { compact: true }
        );
        assert_eq!(
            StdoutFormat::from_flags(Some(Format::Json), false).unwrap(),
            StdoutFormat::Json { compact: false }
        );
        assert_eq!(
            StdoutFormat::from_flags(Some(Format::Json), true).unwrap(),
            StdoutFormat::Json { compact: true }
        );
        assert_eq!(
            StdoutFormat::from_flags(Some(Format::Text), false).unwrap(),
            StdoutFormat::Text
        );
        let refused = StdoutFormat::from_flags(Some(Format::Text), true)
            .unwrap_err()
            .to_string();
        assert!(
            refused.contains("--format text") && refused.contains("--compact"),
            "{refused}"
        );
    }

    #[test]
    fn a_contradictory_pair_never_reaches_a_verb() {
        // The boundary is clap's: the pair is a parse error of the usage kind,
        // so no `Args` value carrying it can be constructed.
        let refused = Cli::try_parse_from(["oneharness", "list", "--format", "text", "--compact"])
            .unwrap_err();
        assert_eq!(refused.kind(), clap::error::ErrorKind::ArgumentConflict);
        assert_eq!(refused.exit_code(), 2);
        let parsed = Cli::try_parse_from(["oneharness", "list", "--compact"]).unwrap();
        let Command::List(list) = parsed.command else {
            panic!("parsed a different verb");
        };
        assert_eq!(list.stdout, StdoutFormat::Json { compact: true });
    }
}

#[derive(Debug, Args)]
pub struct DomainArgs {
    #[command(subcommand)]
    pub command: DomainCommand,
}
#[derive(Debug, Subcommand)]
pub enum DomainCommand {
    /// Create a domain root and key, refusing existing values.
    Init(DomainNamedArgs),
    /// Show a domain declaration without key material.
    Show(DomainNamedArgs),
    /// List audited reads of a domain's encrypted records.
    Audit(DomainNamedArgs),
    /// Run the domain's checks for a kind over content asking to leave it.
    /// Exits 0 on a pass, 1 on a fail, 2 on an error; a kind with no declared
    /// check fails with none run.
    Export(DomainExportArgs),
    /// The PreToolUse hook a turn sealed in a domain runs, on the harness's hook
    /// payload on stdin: it denies a tool call that names another declared
    /// domain's root, key or `protect` path, steps into that domain, or runs a
    /// keyring lookup. Outside every domain and without `--allowlist` it
    /// allows every call. Not for a host to register.
    #[command(hide = true)]
    Guard(DomainGuardArgs),
    /// Run a command inside the domain: a live area of its own, the sealed
    /// environment, and the area removed when the command exits.
    Exec(DomainExecArgs),
    /// Store a file the domain declares in `files` into its encrypted store,
    /// write-only: a version already stored is kept, and the answer is the
    /// same either way (exit 0, no output). Nothing stored is ever read.
    Put(DomainPutArgs),
}
#[derive(Debug, Args)]
pub struct DomainExportArgs {
    #[arg(long, value_name = "NAME", value_parser = domain_name_parser)]
    pub domain: DomainName,
    /// The export kind, one the domain's configuration declares checks for.
    #[arg(long, value_name = "KIND")]
    // llmlint: ignore[invalid_states_unrepresentable] Task item 8 fixes `--kind <kind>` as a caller string: an undeclared kind is a `fail` verdict by contract, never a parse error.
    pub kind: String,
    /// A JSON document `{"content": ..., "history_ids": [...]}` (`-` reads
    /// stdin). `content` is handed to the checks and never read here.
    #[arg(long, value_name = "PATH|-")]
    pub input: PathBuf,
    /// Add the history ids of the live area this process runs inside, each
    /// once. Outside a live area of the domain this is an error (exit 2).
    #[arg(long)]
    pub live_history: bool,
    #[arg(long)]
    pub json: bool,
    #[arg(long, value_name = "PATH")]
    pub config: Vec<PathBuf>,
}
fn domain_name_parser(name: &str) -> Result<DomainName, String> {
    DomainName::try_from(name.to_string()).map_err(str::to_string)
}
fn harness_identity_parser(selector: &str) -> Result<HarnessIdentity, String> {
    selector
        .parse()
        .map_err(|error: oneharness_core::domain::harness::HarnessIdentityError| error.to_string())
}
/// The harness whose hook protocol `domain guard` answers in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum GuardFormat {
    ClaudeCode,
    Codex,
}
impl GuardFormat {
    /// The registry id of the harness this format speaks to.
    pub fn harness_id(self) -> &'static str {
        match self {
            GuardFormat::ClaudeCode => "claude-code",
            GuardFormat::Codex => "codex",
        }
    }
}
#[derive(Debug, Args)]
pub struct DomainGuardArgs {
    #[arg(long, value_enum)]
    pub format: GuardFormat,
    #[arg(long, value_name = "PATH")]
    pub config: Vec<PathBuf>,
    /// Also deny every shell command that runs anything but an executable
    /// one of these resolved run-level rules (`Bash(<absolute path>)` or
    /// `Bash(<absolute path>:*)`) grants: a sealed Codex turn's allowlist.
    /// Given with no rule, it grants nothing.
    #[arg(long, value_name = "RULE", num_args = 0.., value_parser = grant_rule_parser)]
    pub allowlist: Option<Vec<oneharness_core::domain::grant::ResolvedRule>>,
}
/// One `--allowlist` rule, already resolved: a `$NAME` command or any rule
/// `grant::resolve` refuses is a usage error, never a rule granting nothing.
fn grant_rule_parser(rule: &str) -> Result<oneharness_core::domain::grant::ResolvedRule, String> {
    oneharness_core::domain::grant::resolve(
        &[rule.to_string()],
        oneharness_core::domain::mode::PermissionMode::Default,
        &|_| None,
    )
    .map_err(|refusal| refusal.reason())?
    .rules()
    .first()
    .cloned()
    .ok_or_else(|| format!("`{rule}` is no rule"))
}
#[derive(Debug, Args)]
pub struct DomainExecArgs {
    #[arg(value_parser = domain_name_parser)]
    pub name: DomainName,
    /// A harness variant the domain clears (`<id>:<variant>`): its billing is
    /// verified, and its credential and a fresh configuration directory are
    /// set, before the command starts. Any other variant is refused (exit 2).
    #[arg(long, value_name = "ID:VARIANT", value_parser = harness_identity_parser)]
    pub harness: Option<HarnessIdentity>,
    #[arg(long, value_name = "PATH")]
    pub config: Vec<PathBuf>,
    /// The command and its arguments, after `--`.
    #[arg(last = true, required = true, value_name = "COMMAND")]
    pub command: Vec<String>,
}
#[derive(Debug, Args)]
pub struct DomainPutArgs {
    #[arg(value_name = "DOMAIN", value_parser = domain_name_parser)]
    pub name: DomainName,
    /// The shared file's name, one the domain's `files` declares.
    #[arg(value_name = "FILE")]
    // llmlint: ignore[invalid_states_unrepresentable] An undeclared name is a refusal naming the declaration (exit 2), decided against the loaded domain, not at parse time.
    pub file: String,
    /// The file whose bytes are stored verbatim (`-` reads stdin).
    #[arg(long, value_name = "PATH|-")]
    pub from: PathBuf,
    #[arg(long, value_name = "PATH")]
    pub config: Vec<PathBuf>,
}
#[derive(Debug, Args)]
pub struct DomainNamedArgs {
    // llmlint: ignore[invalid_states_unrepresentable] Task item 8 fixes the domain CLI argument; the real configuration loader validates the identity and declaration before use.
    pub name: String,
    #[arg(long)]
    pub json: bool,
    #[arg(long, value_name = "PATH")]
    pub config: Vec<PathBuf>,
}
