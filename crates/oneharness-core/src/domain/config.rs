//! Unified configuration: the schema of `oneharness.toml`, plus the pure
//! parse / validate / merge logic. Discovery and reading of the actual files
//! is I/O and lives in `src/io/config.rs`.
//!
//! The sources layer per field: CLI flags beat the `ONEHARNESS_*` environment
//! overrides ([`from_env`]), which beat the project file, which beats the user
//! file, which beats the built-in defaults. Within one resolved config, a
//! `[harness.<id>]` value beats the top-level value for that harness. The
//! layering — and the env layer's parsing — is resolved here, with no I/O (the
//! env reader is injected), so it is unit-testable.

use std::collections::{BTreeMap, BTreeSet};
use std::num::NonZeroU64;

use serde::{Deserialize, Deserializer, Serialize};

use crate::domain::fallback::RunMode;
use crate::domain::harness::{self, SyncSpec};
use crate::domain::history::{self, HistoryLabels};
use crate::domain::hooks::{HookEvent, HookSpec};
use crate::domain::lean::ToolClass;
use crate::domain::mode::PermissionMode;
use crate::domain::report::OutputFormat;

/// Default of two same-candidate retries after a zero-work Codex overload refusal.
pub const SERVER_OVERLOADED_MAX_RETRIES_DEFAULT: u32 = 2;

macro_rules! domain_name_pattern {
    () => {
        "[a-z0-9-]+"
    };
}

/// Domain names are portable opaque-reference prefixes.
pub const DOMAIN_NAME_PATTERN: &str = domain_name_pattern!();
pub(crate) const DOMAIN_NAME_SCHEMA_PATTERN: &str =
    concat!("^", domain_name_pattern!(), r"(?![\s\S])");

/// Where a controlled (`--control`) Codex dispatch's turn runs: the
/// `app_server` key of `[harness.codex]` and `[harness.codex.variant.<name>]`.
///
/// Resolved variant, then harness, then [`AppServerMode::Shared`] on every
/// platform, apart from `args` exactly as `plugins` is
/// ([`FileConfig::app_server_for`]). Accepted only for `codex`.
#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema,
)]
#[serde(rename_all = "kebab-case")]
pub enum AppServerMode {
    /// One `codex app-server --listen unix://…` per pool key, shared by every
    /// concurrent dispatch with that key and managed by oneharness's server
    /// pool. The default.
    #[default]
    Shared,
    /// The dispatch's own `codex app-server` stdio child, started for it and
    /// torn down with it — the behavior before pooling.
    PerDispatch,
}

impl AppServerMode {
    /// The TOML/JSON token for this mode.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            AppServerMode::Shared => "shared",
            AppServerMode::PerDispatch => "per-dispatch",
        }
    }
}

/// The base variables a shared Codex app-server keeps from the launching
/// environment on Unix: the ones a process needs to run at all. Everything
/// else is scrubbed, because the server's own environment reaches every
/// thread's commands, whichever dispatch they belong to.
pub const APP_SERVER_BASE_ENV_UNIX: &[&str] = &[
    "PATH", "HOME", "USER", "LOGNAME", "SHELL", "LANG", "TMPDIR", "TERM",
];

/// The prefix of the locale variables ([`APP_SERVER_BASE_ENV_UNIX`]'s `LC_*`)
/// a shared Codex app-server keeps on Unix.
pub const APP_SERVER_BASE_ENV_UNIX_PREFIX: &str = "LC_";

/// The base variables a shared Codex app-server keeps on Windows, matched
/// case-insensitively as Windows matches environment names.
pub const APP_SERVER_BASE_ENV_WINDOWS: &[&str] = &[
    "SystemRoot",
    "USERPROFILE",
    "APPDATA",
    "LOCALAPPDATA",
    "TEMP",
    "TMP",
    "PATH",
    "PATHEXT",
    "ComSpec",
];

/// The variables Codex reads for itself, which a shared app-server is launched
/// with as the launching dispatch's variant environment resolves them (`env`,
/// `env_file`, `env_from`, `unset_env`) — and which, with the base variables,
/// are the whole of what keys its pool entry. Any variable whose name starts
/// with [`CODEX_SERVER_ENV_PREFIX`] belongs too.
pub const CODEX_SERVER_ENV: &[&str] = &[
    "CODEX_HOME",
    "OPENAI_API_KEY",
    "OPENAI_BASE_URL",
    "HTTPS_PROXY",
    "HTTP_PROXY",
    "ALL_PROXY",
    "NO_PROXY",
    "https_proxy",
    "http_proxy",
    "all_proxy",
    "no_proxy",
    "SSL_CERT_FILE",
    "SSL_CERT_DIR",
];

/// Every variable named with this prefix is in [`CODEX_SERVER_ENV`]'s set.
pub const CODEX_SERVER_ENV_PREFIX: &str = "CODEX_";

/// One config file, as written by the user. Every field is optional: an absent
/// field defers to the next layer down. Unknown fields are rejected so a typo
/// fails loudly instead of being silently ignored.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FileConfig {
    // llmlint: ignore[invalid_states_unrepresentable] Task items 1 and 5 freeze this public serialized domain field; configuration and live-area boundaries validate identities before use.
    pub domain: Option<String>,
    #[serde(default)]
    // llmlint: ignore[invalid_states_unrepresentable] Task items 1 and 5 freeze this public serialized domain field; configuration and live-area boundaries validate identities before use.
    pub domains: BTreeMap<String, DomainDeclaration>,

    /// A parent config this file inherits from (`extends = "base.toml"`),
    /// exactly as this document spelled it. The parent is a layer immediately
    /// below the declaring file, folded with [`merge`], and may itself extend
    /// another. [`parse`] reads one document and follows nothing, so this is
    /// the unresolved path: the chain is followed only by
    /// `io::config::load` / `load_layers`, which resolve a relative path
    /// against the declaring file's own directory (never the process's
    /// working directory). A caller holding text with no filesystem location
    /// reads this to learn that the document asked for a parent it cannot
    /// reach, and decides for itself what that means.
    pub extends: Option<ExtendsPath>,
    /// Default selection: run every harness (like `--all`). Mutually exclusive
    /// with `harnesses`. Used only when the CLI passes no selection.
    pub all: Option<bool>,
    /// Default selection: the harness ids to run (like `--harness`).
    pub harnesses: Option<Vec<String>>,
    /// Harness ids excluded from an `all` selection (like `--exclude`).
    pub exclude: Option<Vec<String>>,
    /// Model passed to each harness that supports a model flag (like `--model`).
    /// The single-model base: used as each harness's model when no `models` list
    /// (and no CLI `--model`) is given, and overridable per harness via
    /// `[harness.<id>].model`.
    pub model: Option<String>,
    /// A list of models to **fan out** over (like repeated `--model`). When set
    /// (more than one entry), the run multiplies by the model axis: in `parallel`
    /// mode every selected harness runs once per model (the harness × model
    /// cross-product); in `fallback` mode the (harness, model) pairs form the
    /// priority chain, harness-major then model-minor, and a per-model rejection
    /// (`model_not_found` / `rate_limit`) falls through to the next model. A CLI
    /// `--model` (repeatable) overrides this entirely. Unlike the per-harness
    /// `model`, this list applies uniformly to every selected harness.
    pub models: Option<Vec<String>>,
    /// Portable system prompt (like `--system`).
    pub system: Option<String>,
    /// Reasoning / thinking effort (like `--reasoning`), an opaque string chosen
    /// for the model and forwarded verbatim to each harness that exposes effort
    /// on the argv (Claude Code's `--effort`, Codex's `model_reasoning_effort`).
    /// Naturally set per harness via `[harness.<id>].reasoning` next to that
    /// harness's `model`, since effort values are provider-specific. A harness
    /// with no headless reasoning surface is a loud usage error, never a silent
    /// drop.
    pub reasoning: Option<String>,
    /// Request each harness's bypass mode (default true; like `--no-bypass`
    /// when false). The CLI's `--bypass` / `--no-bypass` always win. Superseded
    /// by `mode` when both are set (`mode` is the richer spelling; `bypass =
    /// false` is exactly `mode = "default"`).
    pub bypass: Option<bool>,
    /// The normalized approval mode (like `--mode`): `plan` / `default` / `edit`
    /// / `auto` / `bypass`. Beats `bypass` when both are set. The CLI's `--mode`
    /// (and `--bypass` / `--no-bypass`) always win.
    pub mode: Option<PermissionMode>,
    /// Per-harness timeout in seconds (like `--timeout`); omitted or zero means no timeout.
    pub timeout: Option<u64>,
    /// The conversation size, in tokens, at which each harness compacts a
    /// session's context (like `--auto-compact-tokens`). A positive integer;
    /// unset changes nothing. Translated per harness by
    /// [`crate::domain::lean`]; a harness without a knob is reported.
    pub auto_compact_tokens: Option<NonZeroU64>,
    /// The built-in tool classes a turn loads (like `--tool-set`): `shell`,
    /// `read`. Every other built-in tool is not loaded; unset loads what the
    /// harness loads today.
    pub tool_set: Option<Vec<ToolClass>>,
    /// `false` loads no skills list (like `--no-skills`).
    pub load_skills: Option<bool>,
    /// `false` loads no MCP server or MCP tool (like `--no-mcp`).
    pub load_mcp: Option<bool>,
    /// `true` makes the run's system text replace the harness's own system
    /// prompt instead of being appended to it (like `--replace-system`).
    /// Translated per harness by [`crate::domain::lean`]; a harness with no
    /// replacing knob is refused for such a run, never handed the text to
    /// append. Unset or `false` appends, as before.
    pub replace_system: Option<bool>,
    /// Output format override (like `--output-format`).
    pub output_format: Option<OutputFormat>,
    /// Publish normalized events to stdout as they occur (like `--stream`; off
    /// by default). Exactly the flag's semantics, including its single-outcome
    /// validation — a config that turns streaming on for a selection it cannot
    /// stream (parallel multi-harness, a batch, `--schema`) is the same loud
    /// usage error the flag raises, never a silent downgrade. Most naturally set
    /// in the config of a supervising consumer that always reads events, so a
    /// wrapper no longer has to inject the flag per invocation. The CLI's
    /// `--stream` / `--no-stream` always win.
    pub stream: Option<bool>,
    /// Path to a JSON Schema file constraining each harness's final answer
    /// (like `--schema`). Resolved relative to the working directory. Turns the
    /// run into a structured-output run: the schema is delivered to the harness
    /// (natively where supported, else via the prompt), the result is validated,
    /// and a failure is re-prompted up to `schema_max_retries` times.
    pub schema_file: Option<String>,
    /// Maximum retries per harness when a response fails schema validation
    /// (like `--schema-max-retries`; default 2). Only meaningful with a schema.
    pub schema_max_retries: Option<u32>,
    /// Maximum retries for a zero-work Codex `server_overloaded` refusal.
    /// Defaults to [`SERVER_OVERLOADED_MAX_RETRIES_DEFAULT`]; `0` disables it.
    pub server_overloaded_max_retries: Option<u32>,
    /// Concurrency cap (like `--max-parallel`).
    pub max_parallel: Option<usize>,
    /// How the selected harnesses are run (like `--run-mode`): `fallback` (the
    /// default) runs them in priority order, stopping at the first that runs and
    /// falling through only harnesses that cannot run at all; `parallel` (the
    /// opt-in) runs them all at once. Most naturally set in a project
    /// `oneharness.toml` to declare the harnesses a repo supports, so whichever a
    /// contributor has set up is used.
    pub run_mode: Option<RunMode>,
    /// Treat a missing harness as a failure (like `--require-available`).
    pub require_available: Option<bool>,
    /// Record a normalized, cross-harness history of each run to disk (opt-in,
    /// off by default; like `--history` / `--no-history`). Most naturally set in
    /// a user-level `config.toml` so one turns it on across every project.
    pub history: Option<bool>,
    /// Record what changed on disk under the working directory during each turn
    /// as `files_changed` events, wherever history is recorded (on by default;
    /// no flag). The events carry file content, as a diff, into the history.
    pub history_file_changes: Option<bool>,
    /// Directory the history is written to and read from (like `--history-dir`).
    /// Defaults to `<platform state dir>/oneharness/history` when unset.
    pub history_dir: Option<String>,
    /// A run's **pointer file** (like `--history-pointer-file`): every harness
    /// run begun with history on appends one line there saying where its
    /// history session went, so a consumer that starts many runs finds their
    /// sessions by reading one small file rather than scanning the store. The
    /// store itself stays wherever `history_dir` puts it. Unset writes none.
    /// A raw string like `history_dir`, deliberately: this is the layer as the
    /// file or environment spelled it, where an empty value is a legal spelling
    /// of *unset* rather than an invalid path — `from_env` reads
    /// `ONEHARNESS_HISTORY_POINTER_FILE=` as no value at all, and a file's `""`
    /// reaches `io::run` as one it treats as unset — so a type refusing it
    /// would refuse a state the layering means. The resolved path is checked
    /// where it is used: `io::run` reads the layered value beside
    /// `history_dir`, and the writer's append refuses a path it cannot open.
    pub history_pointer_file: Option<String>,
    /// Labels attached to every history record from a run. Layers merge by key;
    /// higher-precedence values replace only the same key.
    pub history_labels: Option<HistoryLabels>,
    /// The run-level allowlist: tool/permission rules, in the unified rule
    /// syntax, that one run may use. `oneharness sync` never writes it — what
    /// `sync` writes lives in [`Self::sync`]. This release does not apply it
    /// either: a `run` whose resolved config holds a run-level rule is refused
    /// before anything is spawned. Resolved variant, then harness, then this
    /// top-level value ([`Self::allowed_tools_for`]).
    pub allowed_tools: Option<Vec<String>>,
    /// The sync policy: everything `oneharness sync` writes into each
    /// harness's own config file, and nothing else (`[sync]`).
    #[serde(default)]
    pub sync: SyncConfig,
    /// Extra environment for every harness process (like repeated `--env`).
    #[serde(default)]
    pub env: BTreeMap<String, String>,
    /// Per-harness overrides, keyed by canonical harness id.
    #[serde(default)]
    pub harness: BTreeMap<String, HarnessConfig>,
}

/// Overrides for one harness (`[harness.<id>]`). These beat the top-level
/// fields for that harness only — e.g. each harness can name its own model.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HarnessConfig {
    /// Model for this harness (model names differ per provider).
    pub model: Option<String>,
    /// Reasoning / thinking effort for this harness only; beats the top-level
    /// `reasoning`. Its accepted values are provider-specific, so it usually
    /// lives next to this harness's `model`.
    pub reasoning: Option<String>,
    /// Binary name or path (like `--bin <id>=<path>`, lowest precedence:
    /// `--bin` and `ONEHARNESS_BIN_<ID>` both beat it).
    pub bin: Option<String>,
    /// Extra arguments appended verbatim to this harness's command (the
    /// configurable counterpart of the CLI's trailing `-- <args…>`).
    pub args: Option<Vec<String>>,
    /// Opt this harness into its plugins feature (`codex` only; refused under
    /// any other harness). Unset means off: oneharness then starts Codex with
    /// `-c features.plugins=false`, since Codex otherwise downloads its whole remote
    /// plugin catalog on every process start. Resolved apart from `args`, so a
    /// variant or worker that supplies its own `args` keeps the opt-in. See
    /// [`FileConfig::plugins_for`].
    pub plugins: Option<bool>,
    /// Opt this harness into its ChatGPT apps (connectors) feature (`codex`
    /// only). Unset means off: oneharness then starts Codex with
    /// `-c features.apps=false`, since Codex otherwise connects to ChatGPT's
    /// apps MCP server and downloads its tool list (~580 KB) on every session.
    /// Resolved apart from `args`, like `plugins`. See [`FileConfig::apps_for`].
    pub apps: Option<bool>,
    /// Start Codex's one-shot turns with `--skip-git-repo-check` (`codex`
    /// only), so `codex exec` and `codex exec resume` run in a directory that
    /// is neither a git repository nor trusted. Unset means `false`. Never
    /// reaches `codex app-server`, which refuses the flag, so it leaves every
    /// controlled turn's argv and the pooled server's launch and pool key as
    /// they were. Resolved apart from `args`, like `plugins`. See
    /// [`FileConfig::skip_git_repo_check_for`].
    pub skip_git_repo_check: Option<bool>,
    /// Share one Codex model catalog per Codex home and Codex version across
    /// launches (`codex` only). Unset means on: oneharness keeps the catalog
    /// file and starts Codex with `-c model_catalog_json=<it>`, so a launch
    /// fetches no catalog of its own. `false` leaves Codex fetching it on every
    /// launch. Resolved apart from `args`, like `plugins`. See
    /// [`FileConfig::shared_model_catalog_for`].
    pub shared_model_catalog: Option<bool>,
    /// How old, in seconds, the shared model catalog may grow before a launch
    /// refreshes it (`codex` only; default
    /// [`DEFAULT_MODEL_CATALOG_REFRESH_SECONDS`]). Zero is refused at parse:
    /// a catalog stale the moment it is written would refresh on every launch.
    pub model_catalog_refresh_seconds: Option<NonZeroU64>,
    /// Let Codex send its analytics (`codex` only). Unset means off: oneharness
    /// starts Codex with `-c analytics.enabled=false`. Resolved apart from
    /// `args`, like `plugins`. See [`FileConfig::analytics_for`].
    pub analytics: Option<bool>,
    /// Where a controlled dispatch's turn runs (`codex` only): a pooled shared
    /// app-server (`"shared"`, the default) or its own stdio child
    /// (`"per-dispatch"`). Resolved apart from `args`, like `plugins`. See
    /// [`FileConfig::app_server_for`].
    pub app_server: Option<AppServerMode>,
    /// The run-level allowlist for this harness only; beats the top-level
    /// `allowed_tools`. Never synced (see [`FileConfig::allowed_tools`]).
    pub allowed_tools: Option<Vec<String>>,
    /// Extra environment for this harness only; beats the top-level `[env]`.
    #[serde(default)]
    pub env: BTreeMap<String, String>,
    #[serde(default)]
    pub variant: BTreeMap<VariantName, VariantConfig>,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, schemars::JsonSchema)]
#[serde(transparent)]
pub struct VariantName(String);

pub const VARIANT_NAME_PATTERN: &str = "[A-Za-z0-9][A-Za-z0-9_-]{0,63}";

/// Whether `name` has the portable environment-variable identifier shape.
pub fn valid_env_name(name: &str) -> bool {
    let mut chars = name.chars();
    chars
        .next()
        .is_some_and(|first| first == '_' || first.is_ascii_alphabetic())
        && chars.all(|character| character == '_' || character.is_ascii_alphanumeric())
}

/// Whether an `env_from` value names a **filesystem location** the identity
/// lives in (an absolute path) rather than an opaque credential.
///
/// Absolute is the whole test, and it is deliberately conservative in the safe
/// direction: a credential — an API key, a token, an account name — is never an
/// absolute path, so a secret can never be probed on disk, while every
/// home-directory indirection in practice is one (`CODEX_HOME`,
/// `CLAUDE_CONFIG_DIR`). A relative value stays untouched too: oneharness has no
/// business deciding what it would be relative to.
///
/// Pure: this asks what the string *is*, never what is on disk. The existence
/// check belongs to the caller at the I/O boundary.
pub fn names_absolute_path(value: &str) -> bool {
    std::path::Path::new(value).is_absolute()
}

impl VariantName {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Display for VariantName {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(formatter)
    }
}

impl std::borrow::Borrow<str> for VariantName {
    fn borrow(&self) -> &str {
        &self.0
    }
}

impl<'de> Deserialize<'de> for VariantName {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = String::deserialize(deserializer)?;
        validate_variant_name(&value).map_err(serde::de::Error::custom)?;
        Ok(Self(value))
    }
}

impl std::str::FromStr for VariantName {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        validate_variant_name(value)?;
        Ok(Self(value.to_string()))
    }
}

/// The parent path a config file's `extends` names, exactly as written: a
/// non-empty path without NUL. Unresolved — what it is relative to is the
/// declaring file's directory, which only the loader knows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtendsPath(String);

impl ExtendsPath {
    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn as_path(&self) -> &std::path::Path {
        std::path::Path::new(&self.0)
    }
}

impl std::fmt::Display for ExtendsPath {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(formatter)
    }
}

impl std::str::FromStr for ExtendsPath {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        if value.is_empty() || value.contains('\0') {
            return Err("`extends` must be a non-empty path without NUL".to_string());
        }
        Ok(Self(value.to_string()))
    }
}

impl<'de> Deserialize<'de> for ExtendsPath {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        String::deserialize(deserializer)?
            .parse()
            .map_err(serde::de::Error::custom)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VariantConfig {
    pub billing: Option<Billing>,
    #[serde(default)]
    // llmlint: ignore[invalid_states_unrepresentable] Task items 1 and 5 freeze this public serialized domain field; configuration and live-area boundaries validate identities before use.
    pub cleared_domains: Option<Vec<String>>,

    pub model: Option<String>,
    pub reasoning: Option<String>,
    pub bin: Option<String>,
    pub args: Option<Vec<String>>,
    /// This variant's plugins opt-in, beating its harness's `plugins`.
    pub plugins: Option<bool>,
    /// This variant's apps opt-in, beating its harness's `apps`.
    pub apps: Option<bool>,
    /// This variant's `skip_git_repo_check`, beating its harness's.
    pub skip_git_repo_check: Option<bool>,
    /// This variant's `shared_model_catalog`, beating its harness's.
    pub shared_model_catalog: Option<bool>,
    /// This variant's `model_catalog_refresh_seconds`, beating its harness's.
    pub model_catalog_refresh_seconds: Option<NonZeroU64>,
    /// This variant's `analytics`, beating its harness's.
    pub analytics: Option<bool>,
    /// This variant's `app_server`, beating its harness's.
    pub app_server: Option<AppServerMode>,
    /// This variant's run-level allowlist, beating its harness's.
    pub allowed_tools: Option<Vec<String>>,
    #[serde(default)]
    // llmlint: ignore[invalid_states_unrepresentable] This map shares the established TOML `[env]` string-key contract; `validate` checks every key before FileConfig is exposed, preserving backward-compatible merging without a second map-key representation.
    pub env: BTreeMap<String, String>,
    // llmlint: ignore[invalid_states_unrepresentable] The TOML contract intentionally stores a portable path string; deserialization rejects empty/NUL values and the I/O boundary resolves it, verifies it is a regular mode-private file, and reports the concrete path.
    pub env_file: Option<String>,
    #[serde(default)]
    // llmlint: ignore[invalid_states_unrepresentable] Environment names are TOML map keys/values that must remain strings for backward-compatible config merging; `validate` checks every target/source before FileConfig is exposed and the env-file parser independently validates external names.
    pub env_from: BTreeMap<String, String>,
    #[serde(default)]
    // llmlint: ignore[invalid_states_unrepresentable] These names share the established string-list config shape; `validate` checks the complete list before FileConfig is exposed, and Command receives only validated values.
    pub unset_env: Vec<String>,
}

/// Billing identity required by a confidentiality policy.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum Billing {
    ApiKey,
    Subscription,
}

// llmlint: ignore-block[invalid_states_unrepresentable] Task item 1 freezes this configuration DTO and its serialized fields; parsing validates the exclusive sources, paths, identities and durations before resolution.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct DomainDeclaration {
    pub root: Option<String>,
    pub root_from: Option<String>,
    pub key: DomainKeyDeclaration,
    pub billing: Option<Billing>,
    #[serde(default)]
    pub protect: Vec<std::path::PathBuf>,
    #[serde(default)]
    pub export: BTreeMap<String, Vec<ExportCheck>>,
    /// Absolute skill directories, each copied whole into every sealed run's
    /// fresh harness configuration directory (`<config dir>/skills/<name>/`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub skills: Vec<std::path::PathBuf>,
    /// Shared domain files, by name ([`DOMAIN_FILE_NAME_PATTERN`]), kept
    /// encrypted in the domain store and materialized in each live area.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<String>,
    /// How far a sealed run's tool commands reach the network: absent or
    /// `none`, no host; `open`, any host, for each harness whose own sandbox
    /// can open its network (see `docs/confidentiality-domains.md`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub network: Option<DomainNetwork>,
    /// A billing per harness id, beating `billing` for that harness. Naming
    /// Cursor here is what switches it on in the domain; a chain in a domain
    /// that does not name it passes over it.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub harness_billing: BTreeMap<String, Billing>,
}
// llmlint: ignore-end[invalid_states_unrepresentable]

/// The harness a domain runs sealed only when its `harness_billing` names
/// it: a chain in a domain that does not passes over it.
pub const HARNESS_BILLING_OPT_IN: &str = "cursor";

/// A domain's `network` setting.
#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, Serialize, schemars::JsonSchema,
)]
#[serde(rename_all = "kebab-case")]
#[non_exhaustive]
pub enum DomainNetwork {
    /// A sealed run's tool commands reach no host.
    #[default]
    None,
    /// A sealed run's tool commands make ordinary HTTP and HTTPS requests to
    /// any host, this machine's servers included. Nothing else about the
    /// seal changes.
    Open,
}

impl DomainDeclaration {
    /// The network a sealed run of this domain is given: `none` unless the
    /// domain says `open`.
    #[must_use]
    pub fn network_access(&self) -> DomainNetwork {
        self.network.unwrap_or_default()
    }

    /// The billing a sealed run of `harness` must use: its `harness_billing`
    /// entry, else the domain's `billing`. A composed identity
    /// (`cursor:sub`) is read as its harness id.
    // llmlint: ignore[invalid_states_unrepresentable] Every caller holds a registry id (a spec's `id`, a resolved entry's base, a result's `harness`) or a literal one; a composed identity is reduced to its base here, and an id no registry harness has finds no `harness_billing` entry (validation refuses one), so no text widens a domain's billing.
    pub(crate) fn billing_for(&self, harness: &str) -> Option<Billing> {
        self.harness_billing
            .get(base_id(harness))
            .copied()
            .or(self.billing)
    }

    /// Whether `harness` may run sealed in this domain at all: every harness
    /// may but [`HARNESS_BILLING_OPT_IN`], which only a `harness_billing`
    /// entry naming it switches on. A composed identity (`cursor:sub`) is
    /// read as its harness id, so a variant never stands in for its harness.
    // llmlint: ignore[invalid_states_unrepresentable] As for `billing_for`: callers hold a registry id or a literal one, and reducing a composed identity to its base is what keeps `cursor:<variant>` from reading as switched on.
    pub(crate) fn switches_on(&self, harness: &str) -> bool {
        let base = base_id(harness);
        base != HARNESS_BILLING_OPT_IN || self.harness_billing.contains_key(base)
    }
}

/// A harness entry's registry id, without any `:<variant>`.
fn base_id(harness: &str) -> &str {
    harness.split_once(':').map_or(harness, |(base, _)| base)
}

// llmlint: ignore-block[invalid_states_unrepresentable] Task item 1 freezes this configuration DTO and its serialized fields; parsing validates the exclusive sources, paths, identities and durations before resolution.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(untagged, deny_unknown_fields)]
pub enum DomainKeyDeclaration {
    Keyring { keyring: KeyringDeclaration },
    File { file: String },
    FileFrom { file_from: String },
}
// llmlint: ignore-end[invalid_states_unrepresentable]

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
// llmlint: ignore[invalid_states_unrepresentable] Task item 1 fixes the public keyring service/account strings; configuration parsing rejects empty values before constructing a domain.
pub struct KeyringDeclaration {
    pub service: String,
    pub account: String,
}

// llmlint: ignore-block[invalid_states_unrepresentable] Task item 1 freezes this configuration DTO and its serialized fields; parsing validates the exclusive sources, paths, identities and durations before resolution.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct ExportCheck {
    pub name: String,
    pub command: Vec<String>,
    #[serde(default = "export_timeout")]
    pub timeout_secs: u64,
    #[serde(default)]
    pub cacheable: bool,
    #[serde(default)]
    pub cache_inputs: Vec<CacheInput>,
}
// llmlint: ignore-end[invalid_states_unrepresentable]
fn export_timeout() -> u64 {
    300
}

// llmlint: ignore-block[invalid_states_unrepresentable] Task item 1 freezes this configuration DTO and its serialized fields; parsing validates the exclusive sources, paths, identities and durations before resolution.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(untagged, deny_unknown_fields)]
pub enum CacheInput {
    Path(String),
    From { path_from: String },
}
// llmlint: ignore-end[invalid_states_unrepresentable]

/// The `[sync]` section: the policy `oneharness sync` writes into each
/// harness's own project config file. It holds every sync-policy field and
/// nothing else, so a key's place says where it takes effect: inside `[sync]`
/// it is written into harness files, outside it applies to a run.
///
/// Precedence mirrors the run-level fields: a variant's value beats its
/// harness's, which beats this section's top.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SyncConfig {
    /// Allow rules, in the unified rule syntax, merged into each harness's
    /// allow list (Claude Code's `.claude/settings.json` `permissions.allow`,
    /// Cursor's `.cursor/cli.json`, Qwen's `.qwen/settings.json`, crush's
    /// `crush.json`) or translated into Codex's rules file, so the policy also
    /// applies outside oneharness. A harness with no mapping reports the rule
    /// as `unmapped` in the sync report rather than dropping it silently.
    pub allowed_tools: Option<Vec<String>>,
    /// Deny rules; synced like `allowed_tools` (for crush this lands in
    /// `options.disabled_tools`, hiding the tool entirely).
    pub denied_tools: Option<Vec<String>>,
    /// Normalized pre-tool hooks (`[[sync.hooks]]`), each fanned across the
    /// synced harnesses and rendered into every harness's native shape (a
    /// shared config file, a dedicated hooks file, or a plugin). Unlike the
    /// verbatim per-harness `[sync.harness.<id>.hooks]` table — which is one
    /// harness's own schema, limited to harnesses whose hooks share their
    /// config file — an entry here is harness-agnostic and reaches all of
    /// them. The two are independent and may both be set.
    pub hooks: Option<Vec<HookEntry>>,
    /// Per-harness sync policy (`[sync.harness.<id>]`), keyed by canonical
    /// harness id.
    #[serde(default)]
    // llmlint: ignore[invalid_states_unrepresentable] This is the deny-unknown-fields TOML boundary DTO, keyed exactly like the established `[harness.<id>]` map beside it: `validate` refuses an unknown id (naming `[sync.harness]`) before any FileConfig is exposed, and a registry-typed key could not carry the unknown spelling that refusal has to quote.
    pub harness: BTreeMap<String, SyncHarnessConfig>,
}

/// One harness's sync policy (`[sync.harness.<id>]`). Each field beats the
/// same field at the top of `[sync]` for this harness only. Rejected at parse
/// time when the harness's config file has no place for the field, so a rule
/// that cannot land fails loudly.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SyncHarnessConfig {
    /// Allow rules for this harness only.
    pub allowed_tools: Option<Vec<String>>,
    /// Deny rules for this harness only.
    pub denied_tools: Option<Vec<String>>,
    /// Lifecycle hooks, as an uninterpreted table in the harness's own hooks
    /// schema, synced into the harness's config file (Claude Code's
    /// `.claude/settings.json` `hooks` key).
    pub hooks: Option<toml::Value>,
    /// Raw settings merged verbatim into this harness's project config file —
    /// the escape hatch for config shapes the unified fields don't model
    /// (e.g. OpenCode's `permission` policy map).
    pub settings: Option<toml::Value>,
    /// Per-variant sync policy (`[sync.harness.<id>.variant.<name>]`).
    #[serde(default)]
    pub variant: BTreeMap<VariantName, SyncVariantConfig>,
}

/// One variant's sync policy (`[sync.harness.<id>.variant.<name>]`), beating
/// its harness's for a sync that selects the variant.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SyncVariantConfig {
    pub allowed_tools: Option<Vec<String>>,
    pub denied_tools: Option<Vec<String>>,
    pub hooks: Option<toml::Value>,
    pub settings: Option<toml::Value>,
}

/// One `[[sync.hooks]]` entry: a command installed into each targeted harness on
/// one lifecycle [`HookEvent`] — a pre-tool gate unless `event` names another.
/// The `command` may contain `{harness}`, replaced with the harness id when the
/// hook is built (so one entry can route `mygate hook {harness}` to every CLI).
///
/// Non-exhaustive so a field added later is no break: build one with
/// `HookEntry { command, ..Default::default() }` inside this crate, or parse it.
#[derive(Debug, Clone, Default, PartialEq, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct HookEntry {
    /// The command the harness runs on `event`. `{harness}` is substituted with
    /// the harness id. Required and non-empty.
    pub command: String,
    /// The event the command fires on. Absent means `pre-tool`, which renders
    /// exactly as an entry did before this field existed; a harness with no
    /// native hook for the event installs nothing for the entry and `sync`
    /// reports it under `unsupported_hooks`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    // llmlint: ignore[invalid_states_unrepresentable] HookEntry is the deny-unknown-fields TOML boundary DTO, `#[non_exhaustive]` so no other crate can build one: `validate_sync` refuses a `matcher` beside an event whose matcher oneharness chooses before any entry is exposed, which is what the TOML shape `[[sync.hooks]]` (two independent keys) requires.
    pub event: Option<HookEvent>,
    /// Tool-name matcher in the harness's dialect (most read it as a regex);
    /// applied to every targeted harness as written. Absent means match-all.
    /// Refused beside `user-prompt`, `user-answer` and `turn-end`, whose matcher
    /// oneharness chooses.
    pub matcher: Option<String>,
    /// Timeout in seconds, for the harnesses whose hook schema carries one
    /// (Goose, Crush); ignored by the others.
    pub timeout: Option<u64>,
    /// Identity for plugin-delivered harnesses (Goose, OpenCode) and Copilot's
    /// per-owner file, so two tools' hooks never collide. Defaults to
    /// `oneharness`.
    pub plugin_name: Option<String>,
    /// Restrict this entry to these harness ids; absent means every harness
    /// being synced.
    // llmlint: ignore[invalid_states_unrepresentable] HookEntry is the deny-unknown-fields TOML boundary DTO, so it must retain raw strings long enough to issue precise errors for unknown ids and variant selectors; `validate` rejects both before hooks are normalized or exposed to sync.
    pub harnesses: Option<Vec<String>>,
}

/// Parse one config file's text. Pure: the caller supplies the text and
/// attaches the path to any error. Rejects unknown fields, unknown harness
/// ids, and a selection that sets both `all` and `harnesses`.
///
/// One document only: an `extends` is read into [`FileConfig::extends`] and
/// not followed, and nothing is merged. Following a chain needs the declaring
/// file's directory, which only `io::config::load` / `load_layers` hold.
///
/// A sync-policy field outside `[sync]` — `denied_tools`, `hooks` (or
/// `[[hooks]]`) or `settings`, at the top level, in `[harness.<id>]` or in a
/// variant — is refused with a message naming each one and its `[sync]`
/// spelling. Any other unknown key (a version or format key among them) is
/// refused as the unknown field it is, ahead of that message, so no key ever
/// selects another reading of the file.
pub fn parse(text: &str) -> Result<FileConfig, String> {
    let config: FileConfig = match toml::from_str(text) {
        Ok(config) => config,
        Err(error) => return Err(misplaced_sync_policy(text).unwrap_or_else(|| error.to_string())),
    };
    validate(&config)?;
    Ok(config)
}

/// The fields that belong to `[sync]` alone and are refused anywhere else.
/// `allowed_tools` is not among them: outside `[sync]` it is the run-level
/// allowlist.
const SYNC_ONLY_FIELDS: [&str; 3] = ["denied_tools", "hooks", "settings"];

/// The spelling a refusal tells the user to write instead. `denied_tools` is
/// a list, so it stays a key of the `[sync…]` table; `hooks` and `settings`
/// are tables of their own. A top-level `settings` has no top-level home in
/// `[sync]` (its shape is per harness), so it points at the per-harness one.
fn sync_spelling(field: &str, table: Option<&str>) -> String {
    match (field, table) {
        ("hooks", None) => "`[[sync.hooks]]`".to_string(),
        ("settings", None) => "`[sync.harness.<id>.settings]`".to_string(),
        (field, None) => format!("`[sync] {field}`"),
        ("denied_tools", Some(table)) => format!("`[sync.{table}] denied_tools`"),
        (field, Some(table)) => format!("`[sync.{table}.{field}]`"),
    }
}

/// The refusal for `text` when the only thing keeping it from deserializing
/// is sync-policy fields outside `[sync]`, or another error ahead of it; `None`
/// when `text` holds no misplaced field (the original error then stands).
fn misplaced_sync_policy(text: &str) -> Option<String> {
    let mut table: toml::Table = toml::from_str(text).ok()?;
    let mut found = Vec::new();
    let mut take = |section: &mut toml::Table, place: Option<String>| {
        for field in SYNC_ONLY_FIELDS {
            if section.remove(field).is_some() {
                found.push((field, place.clone()));
            }
        }
    };
    take(&mut table, None);
    if let Some(toml::Value::Table(harnesses)) = table.get_mut("harness") {
        for (id, section) in harnesses.iter_mut() {
            let toml::Value::Table(section) = section else {
                continue;
            };
            take(section, Some(format!("harness.{id}")));
            if let Some(toml::Value::Table(variants)) = section.get_mut("variant") {
                for (name, variant) in variants.iter_mut() {
                    if let toml::Value::Table(variant) = variant {
                        take(variant, Some(format!("harness.{id}.variant.{name}")));
                    }
                }
            }
        }
    }
    if found.is_empty() {
        return None;
    }
    // Another fault (an unknown key such as a version marker, a bad value) is
    // reported as itself: the file is never read in some other shape.
    if let Err(error) = toml::Value::Table(table.clone()).try_into::<FileConfig>() {
        return Some(error.to_string());
    }
    let moves = found
        .iter()
        .map(|(field, place)| {
            let at = place
                .as_ref()
                .map_or_else(|| "at the top level".to_string(), |t| format!("in `[{t}]`"));
            format!(
                "`{field}` {at} belongs in {}",
                sync_spelling(field, place.as_deref())
            )
        })
        .collect::<Vec<_>>()
        .join("; ");
    let allowlist_note = if has_run_level_allowed_tools(&table) {
        ". `allowed_tools` outside `[sync]` is now the run-level allowlist, which \
         `sync` never writes: move it to `[sync] allowed_tools` to keep syncing it"
    } else {
        ""
    };
    Some(format!(
        "sync-policy fields are accepted only in the `[sync]` section: {moves}{allowlist_note}"
    ))
}

/// A file refused for a misplaced field that also sets `allowed_tools` outside
/// `[sync]` is almost certainly one an earlier release synced from, so the
/// refusal adds that its `allowed_tools` changed meaning too. Otherwise the user
/// would move only the refused fields and lose the allow list from sync.
fn has_run_level_allowed_tools(table: &toml::Table) -> bool {
    let holds = |value: &toml::Value| value.get("allowed_tools").is_some();
    table.contains_key("allowed_tools")
        || table
            .get("harness")
            .and_then(toml::Value::as_table)
            .is_some_and(|harnesses| {
                harnesses.values().any(|section| {
                    holds(section)
                        || section
                            .get("variant")
                            .and_then(toml::Value::as_table)
                            .is_some_and(|variants| variants.values().any(holds))
                })
            })
}

/// The default `model_catalog_refresh_seconds`: a shared Codex model catalog
/// is refreshed once it is an hour old.
pub const DEFAULT_MODEL_CATALOG_REFRESH_SECONDS: NonZeroU64 = match NonZeroU64::new(3_600) {
    Some(seconds) => seconds,
    None => unreachable!(),
};

/// The Codex-only launch keys a `[harness.<id>]` table (or one of its variants)
/// sets, each by name, so one check refuses every one of them elsewhere.
fn codex_launch_keys_set(
    plugins: Option<bool>,
    apps: Option<bool>,
    skip_git_repo_check: Option<bool>,
    shared_model_catalog: Option<bool>,
    model_catalog_refresh_seconds: Option<NonZeroU64>,
    analytics: Option<bool>,
    app_server: Option<AppServerMode>,
) -> impl Iterator<Item = &'static str> {
    [
        ("plugins", plugins.is_some()),
        ("apps", apps.is_some()),
        ("skip_git_repo_check", skip_git_repo_check.is_some()),
        ("shared_model_catalog", shared_model_catalog.is_some()),
        (
            "model_catalog_refresh_seconds",
            model_catalog_refresh_seconds.is_some(),
        ),
        ("analytics", analytics.is_some()),
        ("app_server", app_server.is_some()),
    ]
    .into_iter()
    .filter_map(|(key, set)| set.then_some(key))
}

/// Refuse a Codex-only launch key under any other harness, naming the key and
/// the table.
fn refuse_codex_launch_keys_elsewhere(id: &str, h: &HarnessConfig) -> Result<(), String> {
    if harness::has_plugins_toggle(id) {
        return Ok(());
    }
    let tables = std::iter::once((
        format!("[harness.{id}]"),
        codex_launch_keys_set(
            h.plugins,
            h.apps,
            h.skip_git_repo_check,
            h.shared_model_catalog,
            h.model_catalog_refresh_seconds,
            h.analytics,
            h.app_server,
        )
        .collect::<Vec<_>>(),
    ))
    .chain(h.variant.iter().map(|(name, v)| {
        (
            format!("[harness.{id}.variant.{name}]"),
            codex_launch_keys_set(
                v.plugins,
                v.apps,
                v.skip_git_repo_check,
                v.shared_model_catalog,
                v.model_catalog_refresh_seconds,
                v.analytics,
                v.app_server,
            )
            .collect(),
        )
    }));
    for (table, keys) in tables {
        if let Some(key) = keys.first() {
            return Err(format!(
                "`{key}` in `{table}` is not supported for harness `{id}`: only `codex` \
                 has a launch setting for it to become"
            ));
        }
    }
    Ok(())
}

macro_rules! sealed_component_pattern {
    () => {
        "[A-Za-z0-9_-]+"
    };
}

/// One component of a sealed reference (`<domain>:<kind>/<id>`): a single
/// portable file name, so no reference can name a path.
pub const SEALED_COMPONENT_PATTERN: &str = sealed_component_pattern!();

/// A shared domain file's name: one path component that starts with no dot
/// (so never `.` or `..`) and never holds `.conflict-`, the suffix a
/// conflicting copy is stored under.
pub const DOMAIN_FILE_NAME_PATTERN: &str = "[A-Za-z0-9_-][A-Za-z0-9._-]{0,127}";

/// Whether `name` is a declarable shared domain file name.
#[must_use]
pub fn valid_domain_file_name(name: &str) -> bool {
    static PATTERN: std::sync::OnceLock<Option<regex::Regex>> = std::sync::OnceLock::new();
    PATTERN
        .get_or_init(|| regex::Regex::new(&format!(r"\A(?:{DOMAIN_FILE_NAME_PATTERN})\z")).ok())
        .as_ref()
        .is_some_and(|pattern| pattern.is_match(name))
        && !name.contains(".conflict-")
}
pub(crate) const SEALED_COMPONENT_SCHEMA_PATTERN: &str =
    concat!("^", sealed_component_pattern!(), r"(?![\s\S])");

/// A whole sealed reference, `<domain>:<kind>/<id>`, built from the two
/// grammars above so a schema and `SealedRef`'s parser cannot disagree.
pub(crate) const SEALED_REF_SCHEMA_PATTERN: &str = concat!(
    "^",
    domain_name_pattern!(),
    ":",
    sealed_component_pattern!(),
    "/",
    sealed_component_pattern!(),
    r"(?![\s\S])"
);

pub(crate) fn valid_sealed_component(value: &str) -> bool {
    static PATTERN: std::sync::OnceLock<Option<regex::Regex>> = std::sync::OnceLock::new();
    PATTERN
        .get_or_init(|| regex::Regex::new(&format!(r"\A(?:{SEALED_COMPONENT_PATTERN})\z")).ok())
        .as_ref()
        .is_some_and(|pattern| pattern.is_match(value))
}

/// The id of a sealed archive, in the grammar the domain store accepts.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
#[non_exhaustive]
pub struct SealedId(String);
impl From<SealedId> for String {
    fn from(id: SealedId) -> Self {
        id.0
    }
}
impl schemars::JsonSchema for SealedId {
    fn inline_schema() -> bool {
        true
    }
    fn schema_name() -> std::borrow::Cow<'static, str> {
        "SealedId".into()
    }
    fn json_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
        schemars::json_schema!({"type": "string", "pattern": SEALED_COMPONENT_SCHEMA_PATTERN})
    }
}
impl std::ops::Deref for SealedId {
    type Target = str;
    fn deref(&self) -> &str {
        &self.0
    }
}
impl TryFrom<String> for SealedId {
    type Error = &'static str;
    fn try_from(value: String) -> std::result::Result<Self, Self::Error> {
        if valid_sealed_component(&value) {
            Ok(Self(value))
        } else {
            Err("invalid sealed archive id")
        }
    }
}

/// The shared grammar for configured domain identities.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
#[non_exhaustive]
pub struct DomainName(String);
impl From<DomainName> for String {
    fn from(name: DomainName) -> Self {
        name.0
    }
}
impl schemars::JsonSchema for DomainName {
    fn inline_schema() -> bool {
        true
    }
    fn schema_name() -> std::borrow::Cow<'static, str> {
        "DomainName".into()
    }
    fn json_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
        schemars::json_schema!({"type": "string", "pattern": DOMAIN_NAME_SCHEMA_PATTERN})
    }
}
impl std::ops::Deref for DomainName {
    type Target = str;
    fn deref(&self) -> &str {
        &self.0
    }
}
impl std::fmt::Display for DomainName {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(f)
    }
}
impl TryFrom<String> for DomainName {
    type Error = &'static str;
    fn try_from(value: String) -> std::result::Result<Self, Self::Error> {
        if crate::domain::config::valid_domain_name(&value) {
            Ok(Self(value))
        } else {
            Err("invalid domain identity")
        }
    }
}

pub(crate) fn deserialize_domain_name<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<String>, D::Error> {
    let value = Option::<String>::deserialize(deserializer)?;
    if value
        .as_deref()
        .is_some_and(|name| !valid_domain_name(name))
    {
        return Err(serde::de::Error::custom("invalid domain identity"));
    }
    Ok(value)
}

pub(crate) fn valid_domain_name(name: &str) -> bool {
    static PATTERN: std::sync::OnceLock<Option<regex::Regex>> = std::sync::OnceLock::new();
    PATTERN
        .get_or_init(|| regex::Regex::new(&format!(r"\A(?:{DOMAIN_NAME_PATTERN})\z")).ok())
        .as_ref()
        .is_some_and(|pattern| pattern.is_match(name))
}

pub(crate) fn validate(config: &FileConfig) -> Result<(), String> {
    for (name, declaration) in &config.domains {
        if !valid_domain_name(name) {
            return Err(format!(
                "invalid `[domains.{name}]` name; expected {DOMAIN_NAME_PATTERN}"
            ));
        }
        if declaration.root.is_some() == declaration.root_from.is_some() {
            return Err(format!(
                "domain `{name}` requires exactly one of root or root_from"
            ));
        }
        let valid_variable = |name: &str| {
            !name.is_empty()
                && name.bytes().enumerate().all(|(i, b)| {
                    b == b'_' || b.is_ascii_alphabetic() || (i > 0 && b.is_ascii_digit())
                })
        };
        if declaration
            .root_from
            .as_ref()
            .is_some_and(|name| !valid_variable(name))
        {
            return Err(format!("domain `{name}` has invalid root_from"));
        }
        match &declaration.key {
            DomainKeyDeclaration::File { file } if !std::path::Path::new(file).is_absolute() => {
                return Err(format!("domain `{name}` key file must be absolute"))
            }
            DomainKeyDeclaration::FileFrom { file_from } if !valid_variable(file_from) => {
                return Err(format!("domain `{name}` has invalid file_from"))
            }
            DomainKeyDeclaration::Keyring { keyring }
                if keyring.service.is_empty() || keyring.account.is_empty() =>
            {
                return Err(format!(
                    "domain `{name}` requires keyring service and account"
                ))
            }
            _ => {}
        }
        if declaration.skills.iter().any(|skill| {
            !skill.is_absolute()
                || skill.file_name().is_none()
                || skill
                    .to_str()
                    .is_none_or(|text| text.chars().any(char::is_control))
        }) {
            return Err(format!(
                "domain `{name}` skills must be absolute directory paths"
            ));
        }
        let mut skill_names = BTreeSet::new();
        if !declaration
            .skills
            .iter()
            .filter_map(|skill| skill.file_name())
            .all(|skill| skill_names.insert(skill))
        {
            return Err(format!(
                "domain `{name}` declares two skills with one directory name"
            ));
        }
        if let Some(id) = declaration
            .harness_billing
            .keys()
            .find(|id| harness::by_id(id).is_none())
        {
            return Err(format!(
                "domain `{name}` names unknown harness id `{id}` in `harness_billing`. valid ids: {}",
                harness::valid_ids()
            ));
        }
        let mut file_names = BTreeSet::new();
        for file in &declaration.files {
            if !valid_domain_file_name(file) || !file_names.insert(file) {
                return Err(format!(
                    "domain `{name}` has invalid or repeated file `{file}`; expected \
                     {DOMAIN_FILE_NAME_PATTERN} without `.conflict-`"
                ));
            }
        }
        for (kind, checks) in &declaration.export {
            if kind.is_empty()
                || !kind
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
            {
                return Err(format!("domain `{name}` has invalid export kind `{kind}`"));
            }
            for check in checks {
                for input in &check.cache_inputs {
                    match input {
                        CacheInput::Path(path) if path.is_empty() || path.contains('\0') => {
                            return Err(format!("domain `{name}` has invalid cache input"))
                        }
                        CacheInput::From { path_from } if !valid_variable(path_from) => {
                            return Err(format!("domain `{name}` has invalid cache input variable"))
                        }
                        _ => {}
                    }
                }
                if check.name.is_empty()
                    || check.command.is_empty()
                    || check.command[0].is_empty()
                    || check.timeout_secs == 0
                {
                    return Err(format!("domain `{name}` has an invalid export check"));
                }
            }
        }
    }

    for harness in config.harness.values() {
        for variant in harness.variant.values() {
            if variant
                .cleared_domains
                .iter()
                .flatten()
                .any(|name| !valid_domain_name(name))
            {
                return Err("invalid cleared domain identity".into());
            }
            if variant
                .env_file
                .as_ref()
                .is_some_and(|path| path.is_empty() || path.contains('\0'))
            {
                return Err("variant `env_file` must be a non-empty path without NUL".to_string());
            }
        }
    }
    if config.all == Some(true) && config.harnesses.is_some() {
        return Err("`all = true` and `harnesses` are mutually exclusive".to_string());
    }
    let named = config
        .harnesses
        .iter()
        .flatten()
        .chain(config.exclude.iter().flatten())
        .filter_map(|id| {
            id.split_once(':')
                .map_or(Some(id.as_str()), |(base, _)| Some(base))
        })
        .chain(config.harness.keys().map(String::as_str));
    for id in named {
        if harness::by_id(id).is_none() {
            return Err(format!(
                "unknown harness id `{id}`. valid ids: {}",
                harness::valid_ids()
            ));
        }
    }
    for id in config.sync.harness.keys() {
        if harness::by_id(id).is_none() {
            return Err(format!(
                "unknown harness id `{id}` in `[sync.harness]`. valid ids: {}",
                harness::valid_ids()
            ));
        }
    }
    for (id, h) in &config.harness {
        for name in h.variant.keys() {
            validate_variant_name(name.as_str())?;
        }
        // These keys become flags on one harness's own launches; nowhere else
        // is there a flag for them to become, so setting one there is a mistake.
        refuse_codex_launch_keys_elsewhere(id, h)?;
    }
    validate_sync(&config.sync)?;
    for key in config
        .env
        .keys()
        .chain(config.harness.values().flat_map(|h| h.env.keys()))
        .chain(
            config
                .harness
                .values()
                .flat_map(|h| h.variant.values())
                .flat_map(|variant| {
                    variant
                        .env
                        .keys()
                        .chain(variant.env_from.keys())
                        .chain(variant.env_from.values())
                        .chain(variant.unset_env.iter())
                }),
        )
    {
        if !valid_env_name(key) {
            return Err("environment variable names must match [A-Za-z_][A-Za-z0-9_]*".to_string());
        }
    }
    for composed in config
        .harnesses
        .iter()
        .flatten()
        .chain(config.exclude.iter().flatten())
    {
        if let Some((_, name)) = composed.split_once(':') {
            validate_variant_name(name)?;
        }
    }
    Ok(())
}

/// Validate the `[sync]` section: every `[[sync.hooks]]` entry can land, and
/// every per-harness field has a place in that harness's config file.
fn validate_sync(sync_config: &SyncConfig) -> Result<(), String> {
    // A `[[sync.hooks]]` entry must carry a command, and any harness it
    // explicitly targets must be one oneharness can install a hook into — a
    // hook that could never land is a loud error, not a silent drop.
    for entry in sync_config.hooks.iter().flatten() {
        if entry.command.trim().is_empty() {
            return Err("a `[[sync.hooks]]` entry needs a non-empty `command`".to_string());
        }
        if let (Some(event), Some(_)) = (entry.event, &entry.matcher) {
            if event.owns_matcher() {
                return Err(format!(
                    "a `[[sync.hooks]]` entry with `event = \"{}\"` takes no `matcher`: oneharness chooses it",
                    event.as_str()
                ));
            }
        }
        for id in entry.harnesses.iter().flatten() {
            if id.contains(':') {
                return Err(format!(
                    "`[[sync.hooks]].harnesses` accepts base harness ids, not variant selector `{id}`; variants share one synced harness config"
                ));
            }
            let Some(spec) = harness::by_id(id) else {
                return Err(format!(
                    "unknown harness id `{id}`. valid ids: {}",
                    harness::valid_ids()
                ));
            };
            if spec.hooks.is_none() {
                return Err(format!(
                    "`[[sync.hooks]]` targets harness `{id}`, which oneharness cannot install a hook into"
                ));
            }
        }
    }
    // Sync settings scoped to a harness whose config file (if any) has no
    // place for them are rejected here, at parse time: a permission rule or
    // hook that silently would not land is worse than an error.
    for (id, h) in &sync_config.harness {
        let spec = harness::by_id(id).expect("ids validated by the caller");
        for name in h.variant.keys() {
            validate_variant_name(name.as_str())?;
        }
        let sync = spec.sync.as_ref();
        // A raw `settings` table is merged into a JSON config file; Codex's
        // rules file has no keys to merge it into.
        let takes_settings = sync.is_some_and(|value| value.format() == harness::SyncFormat::Json);
        let unsupported = |allowed: bool, denied: bool, hooks: bool, settings: bool| {
            [
                (allowed && !sync.is_some_and(SyncSpec::carries_allowed_tools))
                    .then_some("allowed_tools"),
                (denied && !sync.is_some_and(SyncSpec::carries_denied_tools))
                    .then_some("denied_tools"),
                (hooks && sync.and_then(|s| s.hooks_path).is_none()).then_some("hooks"),
                (settings && !takes_settings).then_some("settings"),
            ]
            .into_iter()
            .flatten()
            .next()
        };
        if let Some(setting) = unsupported(
            h.allowed_tools.is_some(),
            h.denied_tools.is_some(),
            h.hooks.is_some(),
            h.settings.is_some(),
        ) {
            return Err(format!(
                "`oneharness sync` cannot deliver `{setting}` for harness `{id}`: its \
                 config file has no mapping for it. Use `[sync.harness.{id}.settings]` if \
                 the harness has a config file (see `sync_file` in `oneharness list`), or \
                 `[harness.{id}] args` for flag-based harnesses"
            ));
        }
        // Both are merged into a JSON object, so anything but a table would
        // corrupt the harness's config file — reject the shape up front.
        for (name, value) in [("hooks", &h.hooks), ("settings", &h.settings)] {
            if value.as_ref().is_some_and(|v| !v.is_table()) {
                return Err(format!(
                    "`{name}` for harness `{id}` must be a table (e.g. `[sync.harness.{id}.{name}]`)"
                ));
            }
        }
        for (name, variant) in &h.variant {
            if let Some(setting) = unsupported(
                variant.allowed_tools.is_some(),
                variant.denied_tools.is_some(),
                variant.hooks.is_some(),
                variant.settings.is_some(),
            ) {
                return Err(format!(
                    "`oneharness sync` cannot deliver `{setting}` for harness variant \
                     `{id}:{name}`"
                ));
            }
            for (field, value) in [("hooks", &variant.hooks), ("settings", &variant.settings)] {
                if value.as_ref().is_some_and(|value| !value.is_table()) {
                    return Err(format!(
                        "`{field}` for harness variant `{id}:{name}` must be a table"
                    ));
                }
            }
        }
    }
    Ok(())
}

/// Whether `name` is a legal `[harness.<id>.variant.<name>]` key — the one
/// spelling of [`VARIANT_NAME_PATTERN`], shared so every place that admits a
/// variant (config validation here, [`super::harness::HarnessIdentity`] parsing a
/// composed id) accepts exactly the same set rather than drifting apart.
#[must_use]
pub(crate) fn is_valid_variant_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name
            .bytes()
            .enumerate()
            .all(|(i, b)| b.is_ascii_alphanumeric() || (i > 0 && matches!(b, b'-' | b'_')))
}

fn validate_variant_name(name: &str) -> Result<(), String> {
    is_valid_variant_name(name).then_some(()).ok_or_else(|| {
        format!("invalid harness variant name `{name}`; expected {VARIANT_NAME_PATTERN}")
    })
}

/// The `source` recorded for a value that comes from an `ONEHARNESS_*`
/// environment override rather than a config file or a built-in default. It is
/// not a path, so it never collides with a file source or [`DEFAULT_SOURCE`].
pub const ENV_SOURCE: &str = "environment";

/// Build a config layer from the `ONEHARNESS_*` environment overrides, reading
/// each variable through `get` (kept a parameter so this stays pure and
/// unit-testable — the io layer passes `std::env::var`). Returns `Ok(None)` when
/// no override is set (so no layer is added), `Ok(Some(_))` otherwise, and an
/// `Err` for a value that cannot be parsed (a bad boolean/integer/output format,
/// or a selection that names an unknown harness or sets both `all` and
/// `harnesses`) — a malformed override fails loudly, exactly like a malformed
/// file.
///
/// Every name mirrors its config field and CLI flag: `ONEHARNESS_<FIELD>` in
/// upper snake case (`model` → `ONEHARNESS_MODEL`, `schema_max_retries` →
/// `ONEHARNESS_SCHEMA_MAX_RETRIES`). List fields are comma-separated like the
/// repeatable `--harness` / `--exclude` flags. An empty value counts as unset,
/// matching `ONEHARNESS_CONFIG` / `ONEHARNESS_BIN_<ID>`. Only the top-level
/// fields with a `run` flag are mapped; the sync-policy fields
/// (`allowed_tools` / `denied_tools` / `hooks` / `settings`), the `[env]` table,
/// and the `[harness.<id>]` overrides have no env form by design.
pub fn from_env(get: impl Fn(&str) -> Option<String>) -> Result<Option<FileConfig>, String> {
    let read = |name: &str| get(name).filter(|v| !v.is_empty());

    let config = FileConfig {
        domain: read("ONEHARNESS_DOMAIN"),
        all: env_bool(&read, "ONEHARNESS_ALL")?,
        harnesses: env_list(&read, "ONEHARNESS_HARNESSES"),
        exclude: env_list(&read, "ONEHARNESS_EXCLUDE"),
        model: read("ONEHARNESS_MODEL"),
        models: env_list(&read, "ONEHARNESS_MODELS"),
        system: read("ONEHARNESS_SYSTEM"),
        reasoning: read("ONEHARNESS_REASONING"),
        bypass: env_bool(&read, "ONEHARNESS_BYPASS")?,
        mode: env_mode(&read)?,
        timeout: env_num(&read, "ONEHARNESS_TIMEOUT", "a non-negative integer")?,
        auto_compact_tokens: env_num(
            &read,
            "ONEHARNESS_AUTO_COMPACT_TOKENS",
            "a positive integer",
        )?,
        tool_set: read("ONEHARNESS_TOOL_SET")
            .map(|value| {
                ToolClass::parse_list(&value).map_err(|e| format!("`ONEHARNESS_TOOL_SET`: {e}"))
            })
            .transpose()?,
        load_skills: env_bool(&read, "ONEHARNESS_LOAD_SKILLS")?,
        load_mcp: env_bool(&read, "ONEHARNESS_LOAD_MCP")?,
        replace_system: env_bool(&read, "ONEHARNESS_REPLACE_SYSTEM")?,
        output_format: env_output_format(&read)?,
        stream: env_bool(&read, "ONEHARNESS_STREAM")?,
        schema_file: read("ONEHARNESS_SCHEMA_FILE"),
        schema_max_retries: env_num(
            &read,
            "ONEHARNESS_SCHEMA_MAX_RETRIES",
            "a non-negative integer",
        )?,
        server_overloaded_max_retries: env_num(
            &read,
            "ONEHARNESS_SERVER_OVERLOADED_MAX_RETRIES",
            "a non-negative integer",
        )?,
        max_parallel: env_num(&read, "ONEHARNESS_MAX_PARALLEL", "a non-negative integer")?,
        run_mode: env_run_mode(&read)?,
        require_available: env_bool(&read, "ONEHARNESS_REQUIRE_AVAILABLE")?,
        history: env_bool(&read, "ONEHARNESS_HISTORY")?,
        history_file_changes: env_bool(&read, "ONEHARNESS_HISTORY_FILE_CHANGES")?,
        history_dir: read("ONEHARNESS_HISTORY_DIR"),
        history_pointer_file: read("ONEHARNESS_HISTORY_POINTER_FILE"),
        history_labels: read("ONEHARNESS_HISTORY_LABELS")
            .map(|value| history::parse_labels(value.split(',').map(str::trim)))
            .transpose()?,
        ..FileConfig::default()
    };

    // No override touched anything: contribute no layer at all, so the report's
    // `config_files` and provenance only mention `environment` when it matters.
    if config == FileConfig::default() {
        return Ok(None);
    }
    validate(&config)?;
    Ok(Some(config))
}

/// Read an `ONEHARNESS_*` boolean: `true`/`false` (case-insensitive) or `1`/`0`.
fn env_bool<F: Fn(&str) -> Option<String>>(read: &F, name: &str) -> Result<Option<bool>, String> {
    match read(name) {
        None => Ok(None),
        Some(v) => match v.to_ascii_lowercase().as_str() {
            "true" | "1" => Ok(Some(true)),
            "false" | "0" => Ok(Some(false)),
            _ => Err(format!("`{name}` must be `true` or `false`, got `{v}`")),
        },
    }
}

/// Read an `ONEHARNESS_*` value that parses via [`std::str::FromStr`] (the
/// numeric fields), attaching the variable name to any parse failure.
fn env_num<T, F>(read: &F, name: &str, what: &str) -> Result<Option<T>, String>
where
    T: std::str::FromStr,
    F: Fn(&str) -> Option<String>,
{
    match read(name) {
        None => Ok(None),
        Some(v) => v
            .parse::<T>()
            .map(Some)
            .map_err(|_| format!("`{name}` must be {what}, got `{v}`")),
    }
}

/// Read a comma-separated `ONEHARNESS_*` list (the selection fields), trimming
/// each entry and dropping empties, mirroring the `--harness` / `--exclude`
/// delimiter behavior.
fn env_list<F: Fn(&str) -> Option<String>>(read: &F, name: &str) -> Option<Vec<String>> {
    read(name).map(|v| {
        v.split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .collect()
    })
}

/// Read `ONEHARNESS_MODE`, accepting the same tokens as the `--mode` flag.
fn env_mode<F: Fn(&str) -> Option<String>>(read: &F) -> Result<Option<PermissionMode>, String> {
    let name = "ONEHARNESS_MODE";
    match read(name) {
        None => Ok(None),
        Some(v) => PermissionMode::parse(&v)
            .map(Some)
            .map_err(|e| format!("`{name}` {e}")),
    }
}

/// Read `ONEHARNESS_RUN_MODE`, accepting the same tokens as the `--run-mode` flag.
fn env_run_mode<F: Fn(&str) -> Option<String>>(read: &F) -> Result<Option<RunMode>, String> {
    let name = "ONEHARNESS_RUN_MODE";
    match read(name) {
        None => Ok(None),
        Some(v) => RunMode::parse(&v)
            .map(Some)
            .ok_or_else(|| format!("`{name}` must be one of `parallel`, `fallback`, got `{v}`")),
    }
}

/// Read `ONEHARNESS_OUTPUT_FORMAT`, accepting the same tokens as the CLI flag.
fn env_output_format<F: Fn(&str) -> Option<String>>(
    read: &F,
) -> Result<Option<OutputFormat>, String> {
    let name = "ONEHARNESS_OUTPUT_FORMAT";
    match read(name) {
        None => Ok(None),
        Some(v) => match v.as_str() {
            "text" => Ok(Some(OutputFormat::Text)),
            "json" => Ok(Some(OutputFormat::Json)),
            "stream-json" => Ok(Some(OutputFormat::StreamJson)),
            _ => Err(format!(
                "`{name}` must be one of `text`, `json`, `stream-json`, got `{v}`"
            )),
        },
    }
}

/// Layer `over` (e.g. the project file) on top of `base` (e.g. the user file):
/// a field set in `over` wins, an absent one falls through to `base`. The env
/// tables merge key-wise (`over` wins per key); the per-harness tables merge
/// per id and then per field. The selection (`all` + `harnesses`) moves as a
/// unit so the layers can never combine into a contradictory selection.
///
/// This is also how an `extends` parent sits under the file declaring it
/// (`merge(parent, child)`). The result carries no `extends`: a folded config
/// has already had its parents layered in, so there is nothing left to follow.
pub fn merge(base: FileConfig, over: FileConfig) -> FileConfig {
    let (all, harnesses) = if over.all.is_some() || over.harnesses.is_some() {
        (over.all, over.harnesses)
    } else {
        (base.all, base.harnesses)
    };

    let mut env = base.env;
    env.extend(over.env);

    let history_labels = match (base.history_labels.clone(), over.history_labels.clone()) {
        (None, None) => None,
        (base, higher) => {
            let mut labels = base.unwrap_or_default();
            if let Some(higher) = higher {
                labels.extend(&higher);
            }
            Some(labels)
        }
    };

    let mut harness = base.harness;
    for (id, o) in over.harness {
        let entry = harness.entry(id).or_default();
        let mut merged_env = std::mem::take(&mut entry.env);
        merged_env.extend(o.env);
        *entry = HarnessConfig {
            model: o.model.or(entry.model.take()),
            reasoning: o.reasoning.or(entry.reasoning.take()),
            bin: o.bin.or(entry.bin.take()),
            args: o.args.or(entry.args.take()),
            plugins: o.plugins.or(entry.plugins.take()),
            apps: o.apps.or(entry.apps.take()),
            skip_git_repo_check: o.skip_git_repo_check.or(entry.skip_git_repo_check.take()),
            shared_model_catalog: o.shared_model_catalog.or(entry.shared_model_catalog.take()),
            model_catalog_refresh_seconds: o
                .model_catalog_refresh_seconds
                .or(entry.model_catalog_refresh_seconds.take()),
            analytics: o.analytics.or(entry.analytics.take()),
            app_server: o.app_server.or(entry.app_server.take()),
            allowed_tools: o.allowed_tools.or(entry.allowed_tools.take()),
            env: merged_env,
            variant: merge_variant_maps(std::mem::take(&mut entry.variant), o.variant),
        };
    }

    let mut domains = base.domains;
    domains.extend(over.domains);
    FileConfig {
        domain: over.domain.or(base.domain),
        domains,
        extends: None,
        all,
        harnesses,
        exclude: over.exclude.or(base.exclude),
        model: over.model.or(base.model),
        models: over.models.or(base.models),
        system: over.system.or(base.system),
        reasoning: over.reasoning.or(base.reasoning),
        bypass: over.bypass.or(base.bypass),
        mode: over.mode.or(base.mode),
        timeout: over.timeout.or(base.timeout),
        auto_compact_tokens: over.auto_compact_tokens.or(base.auto_compact_tokens),
        tool_set: over.tool_set.or(base.tool_set),
        load_skills: over.load_skills.or(base.load_skills),
        load_mcp: over.load_mcp.or(base.load_mcp),
        replace_system: over.replace_system.or(base.replace_system),
        output_format: over.output_format.or(base.output_format),
        stream: over.stream.or(base.stream),
        schema_file: over.schema_file.or(base.schema_file),
        schema_max_retries: over.schema_max_retries.or(base.schema_max_retries),
        server_overloaded_max_retries: over
            .server_overloaded_max_retries
            .or(base.server_overloaded_max_retries),
        max_parallel: over.max_parallel.or(base.max_parallel),
        run_mode: over.run_mode.or(base.run_mode),
        require_available: over.require_available.or(base.require_available),
        history: over.history.or(base.history),
        history_file_changes: over.history_file_changes.or(base.history_file_changes),
        history_dir: over.history_dir.or(base.history_dir),
        history_pointer_file: over.history_pointer_file.or(base.history_pointer_file),
        history_labels,
        allowed_tools: over.allowed_tools.or(base.allowed_tools),
        sync: merge_sync(base.sync, over.sync),
        env,
        harness,
    }
}

/// Layer one `[sync]` section over another exactly as [`merge`] layers the
/// run-level fields: per field, per harness id, per variant name, `over`
/// winning wherever it sets a value. `hooks` and `settings` tables replace
/// whole, as they always have.
fn merge_sync(base: SyncConfig, over: SyncConfig) -> SyncConfig {
    let mut harness = base.harness;
    for (id, o) in over.harness {
        let entry = harness.entry(id).or_default();
        let mut variant = std::mem::take(&mut entry.variant);
        for (name, ov) in o.variant {
            let e = variant.entry(name).or_default();
            *e = SyncVariantConfig {
                allowed_tools: ov.allowed_tools.or(e.allowed_tools.take()),
                denied_tools: ov.denied_tools.or(e.denied_tools.take()),
                hooks: ov.hooks.or(e.hooks.take()),
                settings: ov.settings.or(e.settings.take()),
            };
        }
        *entry = SyncHarnessConfig {
            allowed_tools: o.allowed_tools.or(entry.allowed_tools.take()),
            denied_tools: o.denied_tools.or(entry.denied_tools.take()),
            hooks: o.hooks.or(entry.hooks.take()),
            settings: o.settings.or(entry.settings.take()),
            variant,
        };
    }
    SyncConfig {
        allowed_tools: over.allowed_tools.or(base.allowed_tools),
        denied_tools: over.denied_tools.or(base.denied_tools),
        hooks: over.hooks.or(base.hooks),
        harness,
    }
}

fn merge_variant_maps(
    mut base: BTreeMap<VariantName, VariantConfig>,
    over: BTreeMap<VariantName, VariantConfig>,
) -> BTreeMap<VariantName, VariantConfig> {
    for (name, o) in over {
        let e = base.entry(name).or_default();
        let mut env = std::mem::take(&mut e.env);
        env.extend(o.env);
        let mut env_from = std::mem::take(&mut e.env_from);
        env_from.extend(o.env_from);
        *e = VariantConfig {
            billing: o.billing.or(e.billing),
            cleared_domains: o.cleared_domains.or(e.cleared_domains.take()),
            model: o.model.or(e.model.take()),
            reasoning: o.reasoning.or(e.reasoning.take()),
            bin: o.bin.or(e.bin.take()),
            args: o.args.or(e.args.take()),
            plugins: o.plugins.or(e.plugins.take()),
            apps: o.apps.or(e.apps.take()),
            skip_git_repo_check: o.skip_git_repo_check.or(e.skip_git_repo_check.take()),
            shared_model_catalog: o.shared_model_catalog.or(e.shared_model_catalog.take()),
            model_catalog_refresh_seconds: o
                .model_catalog_refresh_seconds
                .or(e.model_catalog_refresh_seconds.take()),
            analytics: o.analytics.or(e.analytics.take()),
            app_server: o.app_server.or(e.app_server.take()),
            allowed_tools: o.allowed_tools.or(e.allowed_tools.take()),
            env,
            env_file: o.env_file.or(e.env_file.take()),
            env_from,
            unset_env: if o.unset_env.is_empty() {
                std::mem::take(&mut e.unset_env)
            } else {
                o.unset_env
            },
        };
    }
    base
}

// llmlint: ignore-block[invalid_states_unrepresentable] Task item 2 freezes this configuration DTO and its serialized fields; parsing validates the exclusive sources, paths, identities and durations before resolution.
#[derive(Debug, Clone, PartialEq, Serialize, schemars::JsonSchema)]
#[non_exhaustive]
pub struct DomainReplacement {
    pub original: String,
    pub resolved: String,
}
// llmlint: ignore-end[invalid_states_unrepresentable]

/// Resolve a sealed chain before any process can receive its prompt.
pub fn resolve_domain(config: &mut FileConfig) -> Result<Vec<DomainReplacement>, String> {
    let Some(name) = config.domain.clone() else {
        return Ok(Vec::new());
    };
    let declaration = config
        .domains
        .get(&name)
        .ok_or_else(|| format!("undeclared domain `{name}`"))?;
    let mut replacements = Vec::new();
    let mut resolved = Vec::new();
    let mut errors = Vec::new();
    let mut passed_over = Vec::new();
    for original in config.harnesses.clone().unwrap_or_default() {
        let (base, _) = config.split_harness_id(&original);
        // A harness the domain does not switch on keeps its place — resolved
        // to its cleared twin where it has one, as itself where not — to be
        // passed over there, saying so, without receiving the prompt.
        let switched_on = declaration.switches_on(base);
        let eligible = |variant: &VariantConfig| {
            variant
                .cleared_domains
                .as_ref()
                .is_some_and(|domains| domains.contains(&name))
                && declaration
                    .billing_for(base)
                    .is_none_or(|billing| variant.billing == Some(billing))
        };
        if config.variant_for(&original).is_some_and(|variant| {
            variant
                .cleared_domains
                .as_ref()
                .is_some_and(|domains| domains.contains(&name))
                && !eligible(variant)
        }) {
            if switched_on {
                errors.push(original);
            } else {
                passed_over.push(original.clone());
                if !resolved.contains(&original) {
                    resolved.push(original);
                }
            }
            continue;
        }
        let selected = if config.variant_for(&original).is_some_and(eligible) {
            Some(original.clone())
        } else {
            let candidates: Vec<String> = config
                .harness
                .get(base)
                .into_iter()
                .flat_map(|h| &h.variant)
                .filter_map(|(variant, value)| {
                    let candidate = format!("{base}:{variant}");
                    (eligible(value) && config.model_for(&candidate) == config.model_for(&original))
                        .then_some(candidate)
                })
                .collect();
            if candidates.len() == 1 {
                candidates.into_iter().next()
            } else {
                None
            }
        };
        if let Some(selected) = selected {
            if !switched_on {
                passed_over.push(selected.clone());
            }
            replacements.push(DomainReplacement {
                original,
                resolved: selected.clone(),
            });
            if !resolved.contains(&selected) {
                resolved.push(selected);
            }
        } else if switched_on {
            errors.push(original);
        } else {
            passed_over.push(original.clone());
            if !resolved.contains(&original) {
                resolved.push(original);
            }
        }
    }
    // A chain of nothing but entries passed over is refused, as before.
    if errors.is_empty()
        && !resolved.is_empty()
        && resolved.iter().all(|entry| passed_over.contains(entry))
    {
        errors = resolved.clone();
    }
    if !errors.is_empty() {
        return Err(format!(
            "domain `{name}` has no unique cleared billing twin for: {}",
            errors.join(", ")
        ));
    }
    config.harnesses = Some(resolved);
    Ok(replacements)
}

impl FileConfig {
    // llmlint: ignore[invalid_states_unrepresentable] This public helper preserves the existing serialized-selector API used across the core/binary crate boundary; config validation and command selection reject malformed/unknown variants before resolution, while this function only borrows the base/name slices without asserting validity.
    pub fn split_harness_id<'a>(&self, composed: &'a str) -> (&'a str, Option<&'a str>) {
        composed
            .split_once(':')
            .map_or((composed, None), |(id, variant)| (id, Some(variant)))
    }

    pub fn variant_for(&self, composed: &str) -> Option<&VariantConfig> {
        let (id, name) = self.split_harness_id(composed);
        self.harness.get(id)?.variant.get(name?)
    }

    /// The billing the variant `composed` declares, if any. An unsealed Codex
    /// turn of a `subscription` variant runs on the stored login its
    /// environment selects even when `OPENAI_API_KEY` is set; undeclared, or
    /// `api-key`, it is logged in with that key in its own home instead.
    #[must_use]
    pub(crate) fn declared_billing(&self, composed: &str) -> Option<Billing> {
        self.variant_for(composed)?.billing
    }

    /// The model for one harness: its `[harness.<id>]` override, else the
    /// top-level `model`. (A CLI `--model` beats both; the caller applies it.)
    pub fn model_for(&self, id: &str) -> Option<&str> {
        let (base, _) = self.split_harness_id(id);
        if let Some(value) = self.variant_for(id).and_then(|v| v.model.as_deref()) {
            return Some(value);
        }
        self.harness
            .get(base)
            .and_then(|h| h.model.as_deref())
            .or(self.model.as_deref())
    }

    /// The reasoning/effort for one harness: its `[harness.<id>]` override, else
    /// the top-level `reasoning`. (A CLI `--reasoning` beats both; the caller
    /// applies it.)
    pub fn reasoning_for(&self, id: &str) -> Option<&str> {
        let (base, _) = self.split_harness_id(id);
        if let Some(value) = self.variant_for(id).and_then(|v| v.reasoning.as_deref()) {
            return Some(value);
        }
        self.harness
            .get(base)
            .and_then(|h| h.reasoning.as_deref())
            .or(self.reasoning.as_deref())
    }

    /// The configured binary override for one harness, if any.
    pub fn bin_for(&self, id: &str) -> Option<&str> {
        let (base, _) = self.split_harness_id(id);
        self.variant_for(id)
            .and_then(|v| v.bin.as_deref())
            .or_else(|| self.harness.get(base).and_then(|h| h.bin.as_deref()))
    }

    /// Extra args appended to one harness's command (before CLI passthrough).
    pub fn args_for(&self, id: &str) -> &[String] {
        let (base, _) = self.split_harness_id(id);
        if let Some(args) = self.variant_for(id).and_then(|v| v.args.as_deref()) {
            return args;
        }
        self.harness
            .get(base)
            .and_then(|h| h.args.as_deref())
            .unwrap_or(&[])
    }

    /// Whether a launch of harness `id` (`codex` or `codex:<variant>`) opts
    /// into its plugins feature: the variant's `plugins`, else the harness's,
    /// else `false`. Read apart from [`Self::args_for`], so no layer's `args`
    /// can drop it.
    pub fn plugins_for(&self, id: &str) -> bool {
        let (base, _) = self.split_harness_id(id);
        self.variant_for(id)
            .and_then(|variant| variant.plugins)
            .or_else(|| self.harness.get(base).and_then(|h| h.plugins))
            .unwrap_or(false)
    }

    /// Whether a launch of `id` (`codex` or `codex:<variant>`) opts into
    /// Codex's ChatGPT apps feature: the variant's `apps`, else the harness's,
    /// else `false`. Read apart from [`Self::args_for`], like
    /// [`Self::plugins_for`].
    pub fn apps_for(&self, id: &str) -> bool {
        let (base, _) = self.split_harness_id(id);
        self.variant_for(id)
            .and_then(|variant| variant.apps)
            .or_else(|| self.harness.get(base).and_then(|h| h.apps))
            .unwrap_or(false)
    }

    /// Whether a launch of `id` (`codex` or `codex:<variant>`) skips Codex's
    /// git-repository check on its `exec` turns: the variant's
    /// `skip_git_repo_check`, else the harness's, else `false`. Read apart
    /// from [`Self::args_for`], like [`Self::plugins_for`].
    pub fn skip_git_repo_check_for(&self, id: &str) -> bool {
        let (base, _) = self.split_harness_id(id);
        self.variant_for(id)
            .and_then(|variant| variant.skip_git_repo_check)
            .or_else(|| self.harness.get(base).and_then(|h| h.skip_git_repo_check))
            .unwrap_or(false)
    }

    /// Whether a launch of `id` uses the shared Codex model catalog: the
    /// variant's `shared_model_catalog`, else the harness's, else `true`. Read
    /// apart from [`Self::args_for`], like [`Self::plugins_for`].
    pub fn shared_model_catalog_for(&self, id: &str) -> bool {
        let (base, _) = self.split_harness_id(id);
        self.variant_for(id)
            .and_then(|variant| variant.shared_model_catalog)
            .or_else(|| self.harness.get(base).and_then(|h| h.shared_model_catalog))
            .unwrap_or(true)
    }

    /// How old, in seconds, the shared model catalog a launch of `id` uses may
    /// be: the variant's `model_catalog_refresh_seconds`, else the harness's,
    /// else [`DEFAULT_MODEL_CATALOG_REFRESH_SECONDS`].
    pub fn model_catalog_refresh_seconds_for(&self, id: &str) -> NonZeroU64 {
        let (base, _) = self.split_harness_id(id);
        self.variant_for(id)
            .and_then(|variant| variant.model_catalog_refresh_seconds)
            .or_else(|| {
                self.harness
                    .get(base)
                    .and_then(|h| h.model_catalog_refresh_seconds)
            })
            .unwrap_or(DEFAULT_MODEL_CATALOG_REFRESH_SECONDS)
    }

    /// Whether a launch of `id` lets Codex send analytics: the variant's
    /// `analytics`, else the harness's, else `false`. Read apart from
    /// [`Self::args_for`], like [`Self::plugins_for`].
    pub fn analytics_for(&self, id: &str) -> bool {
        let (base, _) = self.split_harness_id(id);
        self.variant_for(id)
            .and_then(|variant| variant.analytics)
            .or_else(|| self.harness.get(base).and_then(|h| h.analytics))
            .unwrap_or(false)
    }

    /// Where a controlled launch of `id` (`codex` or `codex:<variant>`) runs
    /// its turn: the variant's `app_server`, else the harness's, else
    /// [`AppServerMode::Shared`] on every platform. Read apart from
    /// [`Self::args_for`], like [`Self::plugins_for`].
    pub fn app_server_for(&self, id: &str) -> AppServerMode {
        let (base, _) = self.split_harness_id(id);
        self.variant_for(id)
            .and_then(|variant| variant.app_server)
            .or_else(|| self.harness.get(base).and_then(|h| h.app_server))
            .unwrap_or_default()
    }

    /// The run-level allowlist for one harness: its variant's, else its
    /// `[harness.<id>]` value, else the top-level `allowed_tools`. Never
    /// synced; [`SyncConfig::allowed_tools_for`] is what `sync` writes.
    pub fn allowed_tools_for(&self, id: &str) -> &[String] {
        let (base, _) = self.split_harness_id(id);
        if let Some(value) = self
            .variant_for(id)
            .and_then(|variant| variant.allowed_tools.as_deref())
        {
            return value;
        }
        self.harness
            .get(base)
            .and_then(|h| h.allowed_tools.as_deref())
            .or(self.allowed_tools.as_deref())
            .unwrap_or(&[])
    }

    /// Whether the composed selector `<id>:<name>` names a declared variant:
    /// one with a `[harness.<id>.variant.<name>]` table, a
    /// `[sync.harness.<id>.variant.<name>]` table, or both. A bare id names
    /// no variant and is never declared by this.
    pub fn declares_variant(&self, composed: &str) -> bool {
        self.variant_for(composed).is_some() || self.sync.variant_for(composed).is_some()
    }

    /// The configured environment for one harness, in application order:
    /// top-level `[env]` first, then `[harness.<id>.env]` so it wins on a key
    /// collision. (The harness's own `default_env` goes before these, and CLI
    /// `--env` after; the runner applies env last-write-wins.)
    pub fn env_for(&self, id: &str) -> Vec<(String, String)> {
        let (base, _) = self.split_harness_id(id);
        let mut env: Vec<(String, String)> = self
            .env
            .iter()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        if let Some(h) = self.harness.get(base) {
            env.extend(h.env.iter().map(|(k, v)| (k.clone(), v.clone())));
        }
        if let Some(v) = self.variant_for(id) {
            env.extend(v.env.iter().map(|(k, v)| (k.clone(), v.clone())));
        }
        env
    }
}

impl SyncConfig {
    /// The `[sync.harness.<id>.variant.<name>]` policy a composed selector
    /// names, if declared.
    pub fn variant_for(&self, composed: &str) -> Option<&SyncVariantConfig> {
        let (id, name) = composed.split_once(':')?;
        self.harness.get(id)?.variant.get(name)
    }

    /// Allow rules `sync` writes for one harness (or composed variant
    /// selector): the variant's, else `[sync.harness.<id>]`, else `[sync]`'s.
    pub fn allowed_tools_for(&self, id: &str) -> &[String] {
        let base = id.split_once(':').map_or(id, |(base, _)| base);
        self.variant_for(id)
            .and_then(|variant| variant.allowed_tools.as_deref())
            .or_else(|| {
                self.harness
                    .get(base)
                    .and_then(|h| h.allowed_tools.as_deref())
            })
            .or(self.allowed_tools.as_deref())
            .unwrap_or(&[])
    }

    /// Deny rules for one harness, resolved like [`Self::allowed_tools_for`].
    pub fn denied_tools_for(&self, id: &str) -> &[String] {
        let base = id.split_once(':').map_or(id, |(base, _)| base);
        self.variant_for(id)
            .and_then(|variant| variant.denied_tools.as_deref())
            .or_else(|| {
                self.harness
                    .get(base)
                    .and_then(|h| h.denied_tools.as_deref())
            })
            .or(self.denied_tools.as_deref())
            .unwrap_or(&[])
    }

    /// The verbatim hooks table for one harness, if configured (per-harness
    /// only: hooks schemas are harness-specific, so `[[sync.hooks]]` is the
    /// harness-agnostic form).
    pub fn hooks_for(&self, id: &str) -> Option<&toml::Value> {
        let base = id.split_once(':').map_or(id, |(base, _)| base);
        self.variant_for(id)
            .and_then(|variant| variant.hooks.as_ref())
            .or_else(|| self.harness.get(base).and_then(|h| h.hooks.as_ref()))
    }

    /// The normalized pre-tool `[[sync.hooks]]` that apply to harness `id`,
    /// ready for [`crate::io::hooks::install`]: entries with no `harnesses`
    /// filter or one naming `id`, with `{harness}` substituted in the command.
    /// Order follows the config (later entries install after earlier ones).
    ///
    /// An entry naming another `event` is left out — installing it as a
    /// pre-tool hook would gate every tool call on, say, a prompt recorder;
    /// [`event_hook_specs_for`](Self::event_hook_specs_for) returns every entry
    /// beside its event.
    pub fn hook_specs_for(&self, id: &str) -> Vec<HookSpec> {
        self.event_hook_specs_for(id)
            .into_iter()
            .filter(|(event, _)| *event == HookEvent::PreTool)
            .map(|(_, spec)| spec)
            .collect()
    }

    /// [`hook_specs_for`](Self::hook_specs_for), each spec beside the
    /// [`HookEvent`] its entry fires on (`pre-tool` when it names none).
    pub fn event_hook_specs_for(&self, id: &str) -> Vec<(HookEvent, HookSpec)> {
        self.hooks
            .iter()
            .flatten()
            .filter(|entry| match &entry.harnesses {
                Some(ids) => ids.iter().any(|h| h == id),
                None => true,
            })
            .map(|entry| {
                (
                    entry.event.unwrap_or_default(),
                    HookSpec {
                        command: entry.command.replace("{harness}", id),
                        matcher: entry.matcher.clone(),
                        timeout: entry.timeout,
                        plugin_name: entry.plugin_name.clone(),
                        description: None,
                    },
                )
            })
            .collect()
    }

    /// The raw settings table for one harness, if configured (per-harness
    /// only: the shape is that harness's own config schema).
    pub fn settings_for(&self, id: &str) -> Option<&toml::Value> {
        let base = id.split_once(':').map_or(id, |(base, _)| base);
        self.variant_for(id)
            .and_then(|variant| variant.settings.as_ref())
            .or_else(|| self.harness.get(base).and_then(|h| h.settings.as_ref()))
    }
}

/// Where the run-level `allowed_tools` resolved for `id` comes from: the last
/// of `layers` that sets the field at the place [`FileConfig::allowed_tools_for`]
/// resolves it from (the variant, else the harness, else the top level).
/// `None` when no layer sets it. Pure.
#[must_use]
pub fn allowed_tools_source<'a>(layers: &'a [(String, FileConfig)], id: &str) -> Option<&'a str> {
    let (base, name) = id
        .split_once(':')
        .map_or((id, None), |(base, name)| (base, Some(name)));
    let last = |get: &dyn Fn(&FileConfig) -> bool| {
        layers
            .iter()
            .rev()
            .find(|(_, config)| get(config))
            .map(|(path, _)| path.as_str())
    };
    name.and_then(|name| {
        last(&|c| {
            c.harness
                .get(base)
                .and_then(|h| h.variant.get(name))
                .is_some_and(|v| v.allowed_tools.is_some())
        })
    })
    .or_else(|| {
        last(&|c| {
            c.harness
                .get(base)
                .is_some_and(|h| h.allowed_tools.is_some())
        })
    })
    .or_else(|| last(&|c| c.allowed_tools.is_some()))
}

/// The `source` recorded for a value that comes from no file: the built-in
/// default. File sources are paths, so the two can't collide.
pub const DEFAULT_SOURCE: &str = "default";

/// One resolved field in the `oneharness config` report: the effective value
/// plus where it came from (a config file path, or [`DEFAULT_SOURCE`]). Both
/// are `null` when the field is unset everywhere and has no built-in default.
#[derive(Debug, Clone, PartialEq, Serialize, schemars::JsonSchema)]
pub struct Field<T> {
    pub value: Option<T>,
    pub source: Option<String>,
}

impl<T> Field<T> {
    fn unset() -> Self {
        Self {
            value: None,
            source: None,
        }
    }

    fn default_value(value: T) -> Self {
        Self {
            value: Some(value),
            source: Some(DEFAULT_SOURCE.to_string()),
        }
    }

    fn or_default(self, value: T) -> Self {
        if self.value.is_some() {
            self
        } else {
            Self::default_value(value)
        }
    }

    /// A variant's own value, else its harness's (`inherited`), else `value`.
    fn or_inherited(self, inherited: &Self, value: T) -> Self
    where
        T: Clone,
    {
        if self.value.is_some() {
            self
        } else {
            inherited.clone().or_default(value)
        }
    }
}

/// The `oneharness config` report: the fully layered configuration with the
/// provenance of every value, so a consumer can see exactly which file (or
/// default) shaped each setting of a run.
#[derive(Debug, Serialize, schemars::JsonSchema)]
pub struct ConfigReport {
    // llmlint: ignore[invalid_states_unrepresentable] Task items 1 and 5 freeze this public serialized domain field; configuration and live-area boundaries validate identities before use.
    pub domain: Field<String>,
    // llmlint: ignore[invalid_states_unrepresentable] Task items 1 and 5 freeze this public serialized domain field; configuration and live-area boundaries validate identities before use.
    pub domains: BTreeMap<String, DomainDeclaration>,
    pub domain_replacements: Vec<DomainReplacement>,

    pub schema_version: &'static str,
    /// The files consulted, in layering order (user first, project last).
    pub config_files: Vec<String>,
    pub all: Field<bool>,
    pub harnesses: Field<Vec<String>>,
    pub exclude: Field<Vec<String>>,
    pub model: Field<String>,
    /// The model fan-out list (`models` / repeated `--model` / `ONEHARNESS_MODELS`),
    /// if any. Unset when the run uses a single per-harness model.
    pub models: Field<Vec<String>>,
    pub system: Field<String>,
    /// Reasoning / thinking effort (`--reasoning` / `ONEHARNESS_REASONING`), if
    /// any. Forwarded to reasoning-capable harnesses only.
    pub reasoning: Field<String>,
    pub bypass: Field<bool>,
    /// The configured `mode`, if any. Unset when only the legacy `bypass` field
    /// (or neither) is set — the effective mode then derives from `bypass`.
    pub mode: Field<PermissionMode>,
    pub timeout: Field<u64>,
    // The layered `auto_compact_tokens`, `tool_set`, `load_skills`,
    // `load_mcp` and `replace_system`, each unset unless a layer sets it. `//` rather than `///`:
    // a doc comment beside a `Field` `$ref` makes the SDK generator inline a
    // fresh copy of the type under a new name.
    pub auto_compact_tokens: Field<u64>,
    pub tool_set: Field<Vec<ToolClass>>,
    pub load_skills: Field<bool>,
    pub load_mcp: Field<bool>,
    pub replace_system: Field<bool>,
    pub output_format: Field<OutputFormat>,
    /// Whether config asks every `run` to stream (`--stream` / ONEHARNESS_STREAM);
    /// defaults to false, the built-in buffered report.
    pub stream: Field<bool>,
    pub schema_file: Field<String>,
    pub schema_max_retries: Field<u32>,
    pub server_overloaded_max_retries: Field<u32>,
    pub max_parallel: Field<usize>,
    /// The effective run mode: a configured value, else `fallback` (the
    /// built-in default, attributed to [`DEFAULT_SOURCE`]) — the report says what
    /// a run would do, so an unset mode is never shown as `null`.
    pub run_mode: Field<RunMode>,
    pub require_available: Field<bool>,
    pub history: Field<bool>,
    pub history_file_changes: Field<bool>,
    pub history_dir: Field<String>,
    pub history_pointer_file: Field<String>,
    /// Per-key provenance for history labels.
    pub history_labels: BTreeMap<String, Field<String>>,
    // The run-level allowlist (`allowed_tools` outside `[sync]`), never
    // synced. `//`, like the comment above: a doc comment would inline a copy.
    pub allowed_tools: Field<Vec<String>>,
    /// The `[sync]` section, mirroring the file's shape, each value with its
    /// provenance: what `oneharness sync` writes into each harness's files.
    pub sync: SyncPolicyReport,
    /// Per-key provenance for the top-level `[env]`.
    pub env: BTreeMap<String, Field<String>>,
    /// Per-harness overrides, with per-field provenance.
    pub harness: BTreeMap<String, HarnessReport>,
}

/// One harness's `[harness.<id>]` overrides, with provenance.
#[derive(Debug, Serialize, schemars::JsonSchema)]
pub struct HarnessReport {
    pub model: Field<String>,
    pub reasoning: Field<String>,
    pub bin: Field<String>,
    pub args: Field<Vec<String>>,
    /// The resolved plugins opt-in (`false` by default), present only for a
    /// harness with a plugins feature (`codex`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub plugins: Option<Field<bool>>,
    /// The resolved `apps` opt-in (`false` by default), present only for
    /// `codex`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub apps: Option<Field<bool>>,
    /// The resolved `skip_git_repo_check` (`false` by default), present only
    /// for `codex`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub skip_git_repo_check: Option<Field<bool>>,
    /// The resolved `shared_model_catalog` (`true` by default), present only
    /// for `codex`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shared_model_catalog: Option<Field<bool>>,
    /// The resolved `model_catalog_refresh_seconds` (`3600` by default),
    /// present only for `codex`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model_catalog_refresh_seconds: Option<Field<u64>>,
    /// The resolved `analytics` (`false` by default), present only for `codex`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub analytics: Option<Field<bool>>,
    /// The resolved `app_server` (`"shared"` by default), present only for
    /// `codex`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub app_server: Option<Field<AppServerMode>>,
    pub allowed_tools: Field<Vec<String>>,
    pub env: BTreeMap<String, Field<String>>,
    pub variant: BTreeMap<String, VariantReport>,
}

#[derive(Debug, Serialize, schemars::JsonSchema)]
pub struct VariantReport {
    pub billing: Field<Billing>,
    // llmlint: ignore[invalid_states_unrepresentable] Task items 1 and 5 freeze this public serialized domain field; configuration and live-area boundaries validate identities before use.
    pub cleared_domains: Field<Vec<String>>,
    pub model: Field<String>,
    pub reasoning: Field<String>,
    pub bin: Field<String>,
    pub args: Field<Vec<String>>,
    /// The plugins opt-in a launch of this variant resolves to: the variant's
    /// own, else its harness's, else `false`. Present only for a harness with
    /// a plugins feature (`codex`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub plugins: Option<Field<bool>>,
    /// The apps opt-in a launch of this variant resolves to: the variant's
    /// own, else its harness's, else `false`. Present only for `codex`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub apps: Option<Field<bool>>,
    /// The `skip_git_repo_check` a launch of this variant resolves to: the
    /// variant's own, else its harness's, else `false`. Present only for
    /// `codex`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub skip_git_repo_check: Option<Field<bool>>,
    /// The `shared_model_catalog` a launch of this variant resolves to: the
    /// variant's own, else its harness's, else `true`. Present only for `codex`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shared_model_catalog: Option<Field<bool>>,
    /// The `model_catalog_refresh_seconds` a launch of this variant resolves
    /// to: the variant's own, else its harness's, else `3600`. Present only for
    /// `codex`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model_catalog_refresh_seconds: Option<Field<u64>>,
    /// The `analytics` a launch of this variant resolves to: the variant's own,
    /// else its harness's, else `false`. Present only for `codex`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub analytics: Option<Field<bool>>,
    /// The `app_server` a launch of this variant resolves to: the variant's
    /// own, else its harness's, else `"shared"`. Present only for `codex`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub app_server: Option<Field<AppServerMode>>,
    pub allowed_tools: Field<Vec<String>>,
    pub env_file: Field<String>,
    pub env_from: BTreeMap<String, Field<String>>,
    pub unset_env: Field<Vec<String>>,
    pub env: BTreeMap<String, Field<String>>,
}

/// The `[sync]` section of the `config` report: every sync-policy field, in
/// the file's own shape, with provenance.
#[derive(Debug, Serialize, schemars::JsonSchema)]
pub struct SyncPolicyReport {
    pub allowed_tools: Field<Vec<String>>,
    pub denied_tools: Field<Vec<String>>,
    pub hooks: Field<Vec<HookEntry>>,
    /// Per-harness sync policy (`[sync.harness.<id>]`), with provenance,
    /// keyed by the registry's id.
    pub harness: BTreeMap<&'static str, SyncHarnessPolicyReport>,
}

/// One harness's `[sync.harness.<id>]` policy, with provenance.
#[derive(Debug, Serialize, schemars::JsonSchema)]
pub struct SyncHarnessPolicyReport {
    pub allowed_tools: Field<Vec<String>>,
    pub denied_tools: Field<Vec<String>>,
    // llmlint: ignore[invalid_states_unrepresentable] These two fields are deliberately raw passthrough TOML — the whole point is that oneharness does not interpret a harness's own settings table — so the schema says "an arbitrary object", which is the honest description of an uninterpreted value.
    #[schemars(with = "serde_json::Map<String, serde_json::Value>")]
    pub hooks: Field<toml::Value>,
    #[schemars(with = "serde_json::Map<String, serde_json::Value>")]
    pub settings: Field<toml::Value>,
    pub variant: BTreeMap<VariantName, SyncVariantPolicyReport>,
}

/// One variant's `[sync.harness.<id>.variant.<name>]` policy, with provenance.
#[derive(Debug, Serialize, schemars::JsonSchema)]
pub struct SyncVariantPolicyReport {
    pub allowed_tools: Field<Vec<String>>,
    pub denied_tools: Field<Vec<String>>,
    #[schemars(with = "serde_json::Map<String, serde_json::Value>")]
    pub hooks: Field<toml::Value>,
    #[schemars(with = "serde_json::Map<String, serde_json::Value>")]
    pub settings: Field<toml::Value>,
}

/// The `[sync]` section of `layers`, resolved with provenance like every
/// other field of the report.
fn explain_sync(layers: &[(String, FileConfig)]) -> SyncPolicyReport {
    let ids: std::collections::BTreeSet<&String> = layers
        .iter()
        .flat_map(|(_, c)| c.sync.harness.keys())
        .collect();
    let mut harness = BTreeMap::new();
    for id in ids {
        let section = |c: &FileConfig| c.sync.harness.get(id).cloned();
        let names: std::collections::BTreeSet<&VariantName> = layers
            .iter()
            .filter_map(|(_, c)| c.sync.harness.get(id))
            .flat_map(|h| h.variant.keys())
            .collect();
        let mut variant = BTreeMap::new();
        for name in names {
            let of = |c: &FileConfig| c.sync.harness.get(id)?.variant.get(name.as_str()).cloned();
            variant.insert(
                name.clone(),
                SyncVariantPolicyReport {
                    allowed_tools: pick(layers, |c| of(c).and_then(|v| v.allowed_tools)),
                    denied_tools: pick(layers, |c| of(c).and_then(|v| v.denied_tools)),
                    hooks: pick(layers, |c| of(c).and_then(|v| v.hooks)),
                    settings: pick(layers, |c| of(c).and_then(|v| v.settings)),
                },
            );
        }
        let id_key = harness::by_id(id).expect("ids validated at parse").id;
        harness.insert(
            id_key,
            SyncHarnessPolicyReport {
                allowed_tools: pick(layers, |c| section(c).and_then(|h| h.allowed_tools)),
                denied_tools: pick(layers, |c| section(c).and_then(|h| h.denied_tools)),
                hooks: pick(layers, |c| section(c).and_then(|h| h.hooks)),
                settings: pick(layers, |c| section(c).and_then(|h| h.settings)),
                variant,
            },
        );
    }
    SyncPolicyReport {
        allowed_tools: pick(layers, |c| c.sync.allowed_tools.clone()),
        denied_tools: pick(layers, |c| c.sync.denied_tools.clone()),
        hooks: pick(layers, |c| c.sync.hooks.clone()),
        harness,
    }
}

/// The last layer that sets the field wins — the same precedence [`merge`]
/// applies — but here the winning layer's path is recorded alongside.
fn pick<T: Clone>(
    layers: &[(String, FileConfig)],
    get: impl Fn(&FileConfig) -> Option<T>,
) -> Field<T> {
    let mut field = Field::unset();
    for (path, config) in layers {
        if let Some(value) = get(config) {
            field = Field {
                value: Some(value),
                source: Some(path.clone()),
            };
        }
    }
    field
}

/// Resolve the layers into a provenance report. Pure: `layers` are the parsed
/// files in layering order (user first, project last), exactly as loaded by
/// the io layer; built-in defaults are filled in with [`DEFAULT_SOURCE`].
pub fn explain(layers: &[(String, FileConfig)]) -> ConfigReport {
    // The selection moves as a unit (see `merge`): the last layer that states
    // any selection supplies both `all` and `harnesses`, so the report can
    // never show a contradictory mix of two files.
    let (all, harnesses) = layers
        .iter()
        .rev()
        .find(|(_, c)| c.all.is_some() || c.harnesses.is_some())
        .map(|(path, c)| {
            (
                Field {
                    source: c.all.is_some().then(|| path.clone()),
                    value: c.all,
                },
                Field {
                    source: c.harnesses.is_some().then(|| path.clone()),
                    value: c.harnesses.clone(),
                },
            )
        })
        .unwrap_or((Field::unset(), Field::unset()));

    let mut env: BTreeMap<String, Field<String>> = BTreeMap::new();
    for (path, config) in layers {
        for (key, value) in &config.env {
            env.insert(
                key.clone(),
                Field {
                    value: Some(value.clone()),
                    source: Some(path.clone()),
                },
            );
        }
    }

    let mut history_labels: BTreeMap<String, Field<String>> = BTreeMap::new();
    for (path, config) in layers {
        for (key, value) in config.history_labels.iter().flat_map(HistoryLabels::as_map) {
            history_labels.insert(
                key.clone(),
                Field {
                    value: Some(value.clone()),
                    source: Some(path.clone()),
                },
            );
        }
    }

    let mut harness: BTreeMap<String, HarnessReport> = BTreeMap::new();
    let ids: std::collections::BTreeSet<&String> =
        layers.iter().flat_map(|(_, c)| c.harness.keys()).collect();
    for id in ids {
        let section = |c: &FileConfig| c.harness.get(id).cloned();
        let mut h_env: BTreeMap<String, Field<String>> = BTreeMap::new();
        for (path, config) in layers {
            if let Some(h) = config.harness.get(id) {
                for (key, value) in &h.env {
                    h_env.insert(
                        key.clone(),
                        Field {
                            value: Some(value.clone()),
                            source: Some(path.clone()),
                        },
                    );
                }
            }
        }
        let takes_codex_launch_keys = harness::has_plugins_toggle(id);
        let harness_plugins = pick(layers, |c| section(c).and_then(|h| h.plugins));
        let harness_apps = pick(layers, |c| section(c).and_then(|h| h.apps));
        let harness_skip_git = pick(layers, |c| section(c).and_then(|h| h.skip_git_repo_check));
        let harness_catalog = pick(layers, |c| section(c).and_then(|h| h.shared_model_catalog));
        let harness_refresh = pick(layers, |c| {
            section(c).and_then(|h| h.model_catalog_refresh_seconds.map(NonZeroU64::get))
        });
        let harness_analytics = pick(layers, |c| section(c).and_then(|h| h.analytics));
        let harness_app_server = pick(layers, |c| section(c).and_then(|h| h.app_server));
        let mut variants = BTreeMap::new();
        let names: std::collections::BTreeSet<&VariantName> = layers
            .iter()
            .filter_map(|(_, config)| config.harness.get(id))
            .flat_map(|harness| harness.variant.keys())
            .collect();
        for name in names {
            let variant =
                |config: &FileConfig| config.harness.get(id)?.variant.get(name.as_str()).cloned();
            let mut v_env = BTreeMap::new();
            let mut env_from = BTreeMap::new();
            for (path, config) in layers {
                if let Some(value) = variant(config) {
                    for (key, value) in value.env {
                        v_env.insert(
                            key,
                            Field {
                                value: Some(value),
                                source: Some(path.clone()),
                            },
                        );
                    }
                    for (key, value) in value.env_from {
                        env_from.insert(
                            key,
                            Field {
                                value: Some(value),
                                source: Some(path.clone()),
                            },
                        );
                    }
                }
            }
            variants.insert(
                name.to_string(),
                VariantReport {
                    billing: pick(layers, |c| variant(c).and_then(|v| v.billing)),
                    cleared_domains: pick(layers, |c| variant(c).and_then(|v| v.cleared_domains)),
                    model: pick(layers, |c| variant(c).and_then(|v| v.model)),
                    reasoning: pick(layers, |c| variant(c).and_then(|v| v.reasoning)),
                    bin: pick(layers, |c| variant(c).and_then(|v| v.bin)),
                    args: pick(layers, |c| variant(c).and_then(|v| v.args)),
                    plugins: takes_codex_launch_keys.then(|| {
                        pick(layers, |c| variant(c).and_then(|v| v.plugins))
                            .or_inherited(&harness_plugins, false)
                    }),
                    apps: takes_codex_launch_keys.then(|| {
                        pick(layers, |c| variant(c).and_then(|v| v.apps))
                            .or_inherited(&harness_apps, false)
                    }),
                    skip_git_repo_check: takes_codex_launch_keys.then(|| {
                        pick(layers, |c| variant(c).and_then(|v| v.skip_git_repo_check))
                            .or_inherited(&harness_skip_git, false)
                    }),
                    shared_model_catalog: takes_codex_launch_keys.then(|| {
                        pick(layers, |c| variant(c).and_then(|v| v.shared_model_catalog))
                            .or_inherited(&harness_catalog, true)
                    }),
                    model_catalog_refresh_seconds: takes_codex_launch_keys.then(|| {
                        pick(layers, |c| {
                            variant(c)
                                .and_then(|v| v.model_catalog_refresh_seconds.map(NonZeroU64::get))
                        })
                        .or_inherited(
                            &harness_refresh,
                            DEFAULT_MODEL_CATALOG_REFRESH_SECONDS.get(),
                        )
                    }),
                    analytics: takes_codex_launch_keys.then(|| {
                        pick(layers, |c| variant(c).and_then(|v| v.analytics))
                            .or_inherited(&harness_analytics, false)
                    }),
                    app_server: takes_codex_launch_keys.then(|| {
                        pick(layers, |c| variant(c).and_then(|v| v.app_server))
                            .or_inherited(&harness_app_server, AppServerMode::default())
                    }),
                    allowed_tools: pick(layers, |c| variant(c).and_then(|v| v.allowed_tools)),
                    env_file: pick(layers, |c| variant(c).and_then(|v| v.env_file)),
                    unset_env: pick(layers, |c| variant(c).map(|v| v.unset_env)),
                    env: v_env,
                    env_from,
                },
            );
        }
        harness.insert(
            id.clone(),
            HarnessReport {
                model: pick(layers, |c| section(c).and_then(|h| h.model)),
                reasoning: pick(layers, |c| section(c).and_then(|h| h.reasoning)),
                bin: pick(layers, |c| section(c).and_then(|h| h.bin)),
                args: pick(layers, |c| section(c).and_then(|h| h.args)),
                plugins: takes_codex_launch_keys.then(|| harness_plugins.or_default(false)),
                apps: takes_codex_launch_keys.then(|| harness_apps.or_default(false)),
                skip_git_repo_check: takes_codex_launch_keys
                    .then(|| harness_skip_git.or_default(false)),
                shared_model_catalog: takes_codex_launch_keys
                    .then(|| harness_catalog.or_default(true)),
                model_catalog_refresh_seconds: takes_codex_launch_keys.then(|| {
                    harness_refresh.or_default(DEFAULT_MODEL_CATALOG_REFRESH_SECONDS.get())
                }),
                analytics: takes_codex_launch_keys.then(|| harness_analytics.or_default(false)),
                app_server: takes_codex_launch_keys
                    .then(|| harness_app_server.or_default(AppServerMode::default())),
                allowed_tools: pick(layers, |c| section(c).and_then(|h| h.allowed_tools)),
                env: h_env,
                variant: variants,
            },
        );
    }

    ConfigReport {
        domain: pick(layers, |c| c.domain.clone()),
        domains: layers
            .iter()
            .fold(FileConfig::default(), |base, (_, c)| merge(base, c.clone()))
            .domains,
        domain_replacements: Vec::new(),
        schema_version: crate::domain::report::SCHEMA_VERSION,
        config_files: layers.iter().map(|(path, _)| path.clone()).collect(),
        all,
        harnesses,
        exclude: pick(layers, |c| c.exclude.clone()),
        model: pick(layers, |c| c.model.clone()),
        models: pick(layers, |c| c.models.clone()),
        system: pick(layers, |c| c.system.clone()),
        reasoning: pick(layers, |c| c.reasoning.clone()),
        // Legacy `bypass` is opt-in now (the default mode is `default`), so its
        // built-in default is false; `mode` is the richer field.
        bypass: pick(layers, |c| c.bypass).or_default(false),
        mode: pick(layers, |c| c.mode),
        timeout: pick(layers, |c| c.timeout),
        auto_compact_tokens: pick(layers, |c| c.auto_compact_tokens.map(NonZeroU64::get)),
        tool_set: pick(layers, |c| c.tool_set.clone()),
        load_skills: pick(layers, |c| c.load_skills),
        load_mcp: pick(layers, |c| c.load_mcp),
        replace_system: pick(layers, |c| c.replace_system),
        output_format: pick(layers, |c| c.output_format),
        stream: pick(layers, |c| c.stream).or_default(false),
        schema_file: pick(layers, |c| c.schema_file.clone()),
        schema_max_retries: pick(layers, |c| c.schema_max_retries),
        server_overloaded_max_retries: pick(layers, |c| c.server_overloaded_max_retries)
            .or_default(SERVER_OVERLOADED_MAX_RETRIES_DEFAULT),
        max_parallel: pick(layers, |c| c.max_parallel),
        run_mode: pick(layers, |c| c.run_mode).or_default(RunMode::default()),
        require_available: pick(layers, |c| c.require_available).or_default(false),
        history: pick(layers, |c| c.history).or_default(false),
        history_file_changes: pick(layers, |c| c.history_file_changes).or_default(true),
        history_dir: pick(layers, |c| c.history_dir.clone()),
        history_pointer_file: pick(layers, |c| c.history_pointer_file.clone()),
        history_labels,
        allowed_tools: pick(layers, |c| c.allowed_tools.clone()),
        sync: explain_sync(layers),
        env,
        harness,
    }
}

/// The `oneharness config` report as printed: the fully layered configuration
/// with the provenance of every value, and beside it `answer_settings`, the
/// settings that can change each reachable candidate's answer.
//
// A type of its own rather than a field of `ConfigReport`, so that published
// struct stays exactly as it was; the SDKs know this shape as `ConfigReport`.
#[derive(Debug, Serialize, schemars::JsonSchema)]
#[schemars(rename = "ConfigReport")]
pub struct ConfigOutput {
    #[serde(flatten)]
    pub report: ConfigReport,
    /// The effective settings that can change each reachable candidate's
    /// answer, with no provenance ([`crate::domain::answer_settings`]).
    pub answer_settings: crate::domain::answer_settings::AnswerSettings,
}

/// [`explain`] the layers, and project their merge onto the settings that can
/// change a run's answer. Pure, like `explain`.
#[must_use]
pub fn explain_output(layers: &[(String, FileConfig)]) -> ConfigOutput {
    let merged = layers
        .iter()
        .fold(FileConfig::default(), |base, (_, c)| merge(base, c.clone()));
    ConfigOutput {
        report: explain(layers),
        answer_settings: crate::domain::answer_settings::project(&merged),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parsed(text: &str) -> FileConfig {
        parse(text).expect("config should parse")
    }

    #[test]
    fn confidentiality_documentation_names_the_public_policy_and_versions() {
        let document = include_str!("../../../../docs/confidentiality-domains.md");
        for field in [
            "root_from",
            "file_from",
            "billing",
            "protect",
            "cache_inputs",
            "cleared_domains",
            "skills",
            "files",
            "network",
            "harness_billing",
            "ONEHARNESS_DOMAIN",
        ] {
            assert!(
                document.contains(field),
                "missing domain contract field {field}"
            );
        }
        let scrubbed_section = document
            .split_once("environments remove ")
            .unwrap()
            .1
            .split_once(", and set ")
            .unwrap()
            .0;
        let variables = regex::Regex::new(r"`([A-Z_]+)`").unwrap();
        let documented: std::collections::BTreeSet<_> = variables
            .captures_iter(scrubbed_section)
            .map(|capture| capture[1].to_owned())
            .collect();
        let expected = crate::io::billing::SCRUBBED_ENV
            .into_iter()
            .map(str::to_owned)
            .collect();
        assert_eq!(documented, expected);
        let category_section = document
            .split_once("Tool categories are ")
            .unwrap()
            .1
            .split_once('.')
            .unwrap()
            .0
            .replace('\n', " ")
            .replace(" and ", ", ");
        let documented: std::collections::BTreeSet<_> =
            category_section.split(',').map(str::trim).collect();
        let categories =
            serde_json::to_value(schemars::schema_for!(crate::domain::events::ToolCategory))
                .unwrap();
        let expected = categories["enum"]
            .as_array()
            .unwrap()
            .iter()
            .map(|value| value.as_str().unwrap())
            .collect();
        assert_eq!(documented, expected);
        for version in [
            crate::domain::report::SCHEMA_VERSION,
            crate::domain::history::FIRST_DOMAIN_SCHEMA_VERSION,
            crate::domain::history::FIRST_SANDBOX_SCHEMA_VERSION,
        ] {
            assert!(
                document.contains(version),
                "missing domain schema version {version}"
            );
        }
        let flat = document.split_whitespace().collect::<Vec<_>>().join(" ");
        assert!(flat.contains(
            "That containment is proven against the pinned real CLIs on Linux (bubblewrap) and \
             on macOS (Seatbelt)"
        ));
        assert!(flat.contains("Windows is not yet proven."));
        assert!(include_str!("../../../../docs/contract.md").contains(DOMAIN_NAME_PATTERN));
        let contract = include_str!("../../../../docs/contract.md");
        assert!(contract.contains(&format!(
            "index schema **{}**",
            crate::domain::history_index::INDEX_SCHEMA_VERSION
        )));
        assert!(contract.contains(&format!(
            "pointer schema **{}**",
            crate::domain::history::POINTER_SCHEMA_VERSION
        )));
    }

    #[test]
    fn a_composed_identity_is_read_as_its_harness_for_billing_and_switching_on() {
        let declared = |extra: &str| {
            let text = format!(
                "[domains.secret]\nroot = \"/private\"\nkey = {{ file = \"/private/key\" }}\nbilling = \"api-key\"\n{extra}"
            );
            let text = if cfg!(windows) {
                text.replace("/private", "C:/private")
            } else {
                text
            };
            parse(&text).unwrap().domains.remove("secret").unwrap()
        };
        let off = declared("");
        assert!(!off.switches_on("cursor"));
        assert!(!off.switches_on("cursor:sub"));
        assert!(off.switches_on("claude-code:alt"));
        let on = declared("[domains.secret.harness_billing]\ncursor = \"subscription\"");
        assert!(on.switches_on("cursor:sub"));
        assert_eq!(on.billing_for("cursor:sub"), Some(Billing::Subscription));
        assert_eq!(on.billing_for("cursor"), Some(Billing::Subscription));
        assert_eq!(on.billing_for("codex:k"), Some(Billing::ApiKey));
    }

    #[test]
    fn domain_declarations_validate_policy_and_environment() {
        let base = r#"domain = "secret"
[domains.secret]
root = "/private"
key = { file = "/private/key" }
billing = "api-key"
[[domains.secret.export.custom-kind]]
name = "check"
command = ["checker"]
cache_inputs = ["terms", { path_from = "TERMS" }]
"#;
        let portable = |text: &str| {
            if cfg!(windows) {
                text.replace("/private", "C:/private")
            } else {
                text.to_owned()
            }
        };
        let config = parse(&portable(base)).unwrap();
        let check = &config.domains["secret"].export["custom-kind"][0];
        assert_eq!(check.timeout_secs, 300);
        assert!(!check.cacheable);
        assert_eq!(check.cache_inputs.len(), 2);
        assert_eq!(
            from_env(|name| (name == "ONEHARNESS_DOMAIN").then(|| "secret".to_owned()))
                .unwrap()
                .unwrap()
                .domain
                .as_deref(),
            Some("secret")
        );
        for invalid in [
            base.replace("domains.secret", "domains.Invalid"),
            base.replace("custom-kind", "Invalid"),
            base.replace("command = [\"checker\"]", "command = []"),
            base.replace(
                "root = \"/private\"",
                "root = \"/private\"\nroot_from = \"ROOT\"",
            ),
            base.replace("file = \"/private/key\"", "file = \"relative\""),
        ] {
            assert!(parse(&portable(&invalid)).is_err(), "{invalid}");
        }
    }

    #[test]
    fn empty_config_is_all_defaults() {
        let c = parsed("");
        assert_eq!(c, FileConfig::default());
    }

    #[test]
    fn variant_fields_layer_over_harness_and_top_level() {
        let base = parsed(
            r#"
model = "top"
[harness.claude-code]
model = "base"
args = ["base"]
[harness.claude-code.variant.work]
model = "work"
env_file = "/outside/work.env"
unset_env = ["ANTHROPIC_API_KEY"]
[harness.claude-code.variant.work.env_from]
ANTHROPIC_API_KEY = "ANTHROPIC_API_KEY_WORK"
"#,
        );
        let higher = parsed("[harness.claude-code.variant.work]\nargs = [\"higher\"]\n");
        let config = merge(base, higher);
        assert_eq!(config.model_for("claude-code:work"), Some("work"));
        assert_eq!(config.args_for("claude-code:work"), ["higher"]);
        assert_eq!(
            config.variant_for("claude-code:work").unwrap().env_from["ANTHROPIC_API_KEY"],
            "ANTHROPIC_API_KEY_WORK"
        );
    }

    #[test]
    fn variant_resolvers_cover_every_supported_override_and_base_fallback() {
        let config = parsed(
            r#"
allowed_tools = ["top-allow"]
[sync]
allowed_tools = ["sync-top-allow"]
denied_tools = ["top-deny"]
[sync.harness.claude-code.hooks]
base = true
[sync.harness.claude-code.settings]
base = true
[sync.harness.claude-code.variant.work]
allowed_tools = ["sync-variant-allow"]
denied_tools = ["variant-deny"]
[sync.harness.claude-code.variant.work.hooks]
variant = true
[sync.harness.claude-code.variant.work.settings]
variant = true
[env]
SHARED = "top"
[harness.claude-code]
reasoning = "base-reasoning"
bin = "base-bin"
args = ["base-arg"]
[harness.claude-code.env]
SHARED = "base"
BASE_ONLY = "yes"
[harness.claude-code.variant.work]
reasoning = "variant-reasoning"
bin = "variant-bin"
allowed_tools = ["variant-allow"]
[harness.claude-code.variant.work.env]
SHARED = "variant"
"#,
        );
        assert_eq!(
            config.reasoning_for("claude-code:work"),
            Some("variant-reasoning")
        );
        assert_eq!(config.bin_for("claude-code:work"), Some("variant-bin"));
        assert_eq!(
            config.allowed_tools_for("claude-code:work"),
            ["variant-allow"]
        );
        assert_eq!(
            config.sync.allowed_tools_for("claude-code:work"),
            ["sync-variant-allow"]
        );
        assert_eq!(
            config.sync.denied_tools_for("claude-code:work"),
            ["variant-deny"]
        );
        assert_eq!(
            config.sync.hooks_for("claude-code:work").unwrap()["variant"].as_bool(),
            Some(true)
        );
        assert_eq!(
            config.sync.settings_for("claude-code:work").unwrap()["variant"].as_bool(),
            Some(true)
        );
        assert_eq!(
            config.env_for("claude-code:work"),
            [
                ("SHARED".to_string(), "top".to_string()),
                ("BASE_ONLY".to_string(), "yes".to_string()),
                ("SHARED".to_string(), "base".to_string()),
                ("SHARED".to_string(), "variant".to_string()),
            ]
        );
        assert_eq!(config.reasoning_for("claude-code"), Some("base-reasoning"));
        assert_eq!(config.bin_for("claude-code"), Some("base-bin"));
        assert_eq!(config.args_for("claude-code"), ["base-arg"]);
        assert_eq!(config.allowed_tools_for("claude-code"), ["top-allow"]);
        assert_eq!(
            config.sync.allowed_tools_for("claude-code"),
            ["sync-top-allow"]
        );
        assert_eq!(config.sync.denied_tools_for("claude-code"), ["top-deny"]);
        assert_eq!(
            config.sync.hooks_for("claude-code").unwrap()["base"].as_bool(),
            Some(true)
        );
        assert_eq!(
            config.sync.settings_for("claude-code").unwrap()["base"].as_bool(),
            Some(true)
        );
        assert!(config.declares_variant("claude-code:work"));
        assert!(!config.declares_variant("claude-code:missing"));
        assert!(config.variant_for("claude-code:missing").is_none());
    }

    #[test]
    fn malformed_variant_names_fail_loudly() {
        for name in ["-work", "work.personal", "work:personal"] {
            assert!(parse(&format!(
                "[harness.claude-code.variant.\"{name}\"]\nmodel = \"x\""
            ))
            .is_err());
        }
    }

    #[test]
    fn documented_variant_name_grammar_tracks_the_parser_constant() {
        assert!(include_str!("../../../../README.md").contains(VARIANT_NAME_PATTERN));
    }

    #[test]
    fn malformed_variant_boundaries_fail_at_parse_time() {
        let too_long = "a".repeat(65);
        assert!(parse(&format!(
            "[harness.claude-code.variant.{too_long}]\nmodel = \"x\""
        ))
        .unwrap_err()
        .to_string()
        .contains("invalid harness variant name"));
        for text in [
            "[harness.claude-code.variant.work]\nhooks = \"not-a-table\"",
            "[harness.claude-code.variant.work]\nsettings = [\"not-a-table\"]",
            "[harness.claude-code.variant.work]\nunset_env = [\"\"]",
            "[harness.claude-code.variant.work]\nunset_env = [\"BAD-NAME\"]",
            "[harness.claude-code.variant.work.env_from]\nANTHROPIC_API_KEY = \"\"",
        ] {
            assert!(parse(text).is_err(), "{text}");
        }
    }

    #[test]
    fn full_config_round_trips() {
        let c = parsed(
            r#"
            harnesses = ["claude-code", "codex"]
            exclude = ["cursor"]
            model = "haiku"
            system = "be terse"
            bypass = false
            mode = "plan"
            timeout = 90
            output_format = "stream-json"
            schema_file = "schema.json"
            schema_max_retries = 4
            max_parallel = 2
            run_mode = "fallback"
            require_available = true
            history = true
            history_file_changes = false
            history_dir = "/var/hist"
            history_pointer_file = "/run/pointers.jsonl"

            [env]
            FOO = "bar"

            [harness.claude-code]
            model = "sonnet"
            bin = "/opt/claude"
            args = ["--max-turns", "6"]
            env = { BAZ = "qux" }
            "#,
        );
        assert_eq!(c.harnesses.as_deref().unwrap(), ["claude-code", "codex"]);
        assert_eq!(c.exclude.as_deref().unwrap(), ["cursor"]);
        assert_eq!(c.model.as_deref(), Some("haiku"));
        assert_eq!(c.bypass, Some(false));
        assert_eq!(c.mode, Some(PermissionMode::Plan));
        assert_eq!(c.timeout, Some(90));
        assert_eq!(c.output_format, Some(OutputFormat::StreamJson));
        assert_eq!(c.schema_file.as_deref(), Some("schema.json"));
        assert_eq!(c.schema_max_retries, Some(4));
        assert_eq!(c.max_parallel, Some(2));
        assert_eq!(c.run_mode, Some(RunMode::Fallback));
        assert_eq!(c.require_available, Some(true));
        assert_eq!(c.history, Some(true));
        assert_eq!(c.history_file_changes, Some(false));
        assert_eq!(c.history_dir.as_deref(), Some("/var/hist"));
        assert_eq!(
            c.history_pointer_file.as_deref(),
            Some("/run/pointers.jsonl")
        );
        assert_eq!(c.env["FOO"], "bar");
        assert_eq!(c.model_for("claude-code"), Some("sonnet"));
        assert_eq!(c.model_for("codex"), Some("haiku"));
        assert_eq!(c.bin_for("claude-code"), Some("/opt/claude"));
        assert_eq!(c.args_for("claude-code"), ["--max-turns", "6"]);
        assert_eq!(c.args_for("codex"), Vec::<String>::new().as_slice());
    }

    #[test]
    fn normalized_hooks_filter_and_substitute_per_harness() {
        let c = parsed(
            r#"
            [[sync.hooks]]
            command = "mygate hook {harness}"
            matcher = "Bash"
            timeout = 10

            [[sync.hooks]]
            command = "extra hook"
            harnesses = ["codex"]
            "#,
        );
        // The unfiltered entry applies everywhere with `{harness}` resolved; the
        // filtered one only adds to codex.
        let claude = c.sync.hook_specs_for("claude-code");
        assert_eq!(claude.len(), 1);
        assert_eq!(claude[0].command, "mygate hook claude-code");
        assert_eq!(claude[0].matcher.as_deref(), Some("Bash"));
        assert_eq!(claude[0].timeout, Some(10));

        let codex = c.sync.hook_specs_for("codex");
        assert_eq!(codex.len(), 2);
        assert_eq!(codex[0].command, "mygate hook codex");
        assert_eq!(codex[1].command, "extra hook");
    }

    #[test]
    fn hooks_merge_replaces_the_list_per_layer() {
        let base = parsed("[[sync.hooks]]\ncommand = \"user gate\"");
        let over = parsed("[[sync.hooks]]\ncommand = \"project gate\"");
        let merged = merge(base, over);
        let specs = merged.sync.hook_specs_for("claude-code");
        assert_eq!(specs.len(), 1);
        assert_eq!(specs[0].command, "project gate");
    }

    #[test]
    fn a_hook_entry_names_its_event_and_defaults_to_pre_tool() {
        let c = parsed(
            r#"
            [[sync.hooks]]
            command = "gate"

            [[sync.hooks]]
            command = "record {harness}"
            event = "user-prompt"

            [[sync.hooks]]
            command = "after"
            event = "post-tool"
            matcher = "Bash"
            "#,
        );
        let events: Vec<_> = c
            .sync
            .event_hook_specs_for("codex")
            .into_iter()
            .map(|(event, spec)| (event, spec.command, spec.matcher))
            .collect();
        assert_eq!(
            events,
            [
                (HookEvent::PreTool, "gate".to_string(), None),
                (HookEvent::UserPrompt, "record codex".to_string(), None),
                (
                    HookEvent::PostTool,
                    "after".to_string(),
                    Some("Bash".to_string())
                ),
            ]
        );
    }

    #[test]
    fn a_matcher_beside_an_event_oneharness_matches_is_rejected() {
        for event in ["user-prompt", "user-answer", "turn-end"] {
            let err = parse(&format!(
                "[[sync.hooks]]\ncommand = \"x\"\nevent = \"{event}\"\nmatcher = \"Bash\""
            ))
            .unwrap_err();
            assert!(
                err.contains(&format!("`event = \"{event}\"` takes no `matcher`")),
                "{err}"
            );
        }
        let err = parse("[[sync.hooks]]\ncommand = \"x\"\nevent = \"later\"").unwrap_err();
        assert!(err.contains("later"), "{err}");
    }

    #[test]
    fn an_empty_hook_command_is_rejected() {
        let err = parse("[[sync.hooks]]\ncommand = \"  \"").unwrap_err();
        assert!(err.contains("non-empty `command`"), "{err}");
    }

    #[test]
    fn a_hook_targeting_an_unknown_harness_is_rejected() {
        let err = parse("[[sync.hooks]]\ncommand = \"x\"\nharnesses = [\"bogus\"]").unwrap_err();
        assert!(err.contains("bogus"), "{err}");
    }

    #[test]
    fn a_hook_targeting_a_variant_is_rejected() {
        let err = parse("[[sync.hooks]]\ncommand = \"x\"\nharnesses = [\"claude-code:-bad\"]")
            .unwrap_err();
        assert!(err.contains("accepts base harness ids"), "{err}");
        assert!(err.contains("claude-code:-bad"), "{err}");
    }

    #[test]
    fn a_sync_policy_field_outside_sync_is_refused_naming_its_sync_spelling() {
        for (text, field, place, spelling) in [
            (
                "denied_tools = [\"x\"]",
                "denied_tools",
                "at the top level",
                "`[sync] denied_tools`",
            ),
            (
                "[[hooks]]\ncommand = \"g\"",
                "hooks",
                "at the top level",
                "`[[sync.hooks]]`",
            ),
            (
                "[settings]\nx = 1",
                "settings",
                "at the top level",
                "`[sync.harness.<id>.settings]`",
            ),
            (
                "[harness.claude-code]\ndenied_tools = [\"x\"]",
                "denied_tools",
                "in `[harness.claude-code]`",
                "`[sync.harness.claude-code] denied_tools`",
            ),
            (
                "[harness.claude-code.hooks]\nPreToolUse = []",
                "hooks",
                "in `[harness.claude-code]`",
                "`[sync.harness.claude-code.hooks]`",
            ),
            (
                "[harness.opencode.settings]\nx = 1",
                "settings",
                "in `[harness.opencode]`",
                "`[sync.harness.opencode.settings]`",
            ),
            (
                "[harness.claude-code.variant.work]\ndenied_tools = [\"x\"]",
                "denied_tools",
                "in `[harness.claude-code.variant.work]`",
                "`[sync.harness.claude-code.variant.work] denied_tools`",
            ),
            (
                "[harness.claude-code.variant.work.settings]\nx = 1",
                "settings",
                "in `[harness.claude-code.variant.work]`",
                "`[sync.harness.claude-code.variant.work.settings]`",
            ),
        ] {
            let err = parse(text).unwrap_err();
            assert!(
                err.contains("accepted only in the `[sync]` section"),
                "{text} -> {err}"
            );
            assert!(
                err.contains(&format!("`{field}` {place} belongs in {spelling}")),
                "{text} -> {err}"
            );
            assert!(!err.contains("run-level allowlist"), "{text} -> {err}");
        }
        // Every misplaced field is named at once, and a run-level
        // `allowed_tools` beside them is called out as no longer synced.
        let err = parse(
            "allowed_tools = [\"a\"]\ndenied_tools = [\"d\"]\n[harness.claude-code.hooks]\nX = 1",
        )
        .unwrap_err();
        assert!(err.contains("`denied_tools` at the top level"), "{err}");
        assert!(err.contains("`hooks` in `[harness.claude-code]`"), "{err}");
        assert!(err.contains("move it to `[sync] allowed_tools`"), "{err}");
    }

    #[test]
    fn a_version_key_is_an_unknown_field_even_beside_misplaced_policy() {
        for key in ["config_version = 2", "version = 1", "format = \"v1\""] {
            for text in [
                format!("{key}\ndenied_tools = [\"x\"]"),
                format!("denied_tools = [\"x\"]\n{key}"),
                format!("{key}\nallowed_tools = [\"x\"]"),
            ] {
                let err = parse(&text).unwrap_err();
                let name = key.split(' ').next().unwrap();
                assert!(
                    err.contains(&format!("unknown field `{name}`")),
                    "{text} -> {err}"
                );
                assert!(!err.contains("`[sync]` section"), "{text} -> {err}");
            }
        }
    }

    #[test]
    fn run_level_allowed_tools_parse_anywhere_and_never_reach_sync() {
        // A harness with no sync mapping takes a run-level list: it is not
        // sync policy, so the file mapping does not bound it.
        let c = parsed(
            "allowed_tools = [\"top\"]\n[harness.copilot]\nallowed_tools = [\"h\"]\n\
             [harness.copilot.variant.w]\nallowed_tools = [\"v\"]",
        );
        assert_eq!(c.allowed_tools_for("codex"), ["top"]);
        assert_eq!(c.allowed_tools_for("copilot"), ["h"]);
        assert_eq!(c.allowed_tools_for("copilot:w"), ["v"]);
        assert!(c.sync.allowed_tools_for("codex").is_empty());
        assert!(c.sync == SyncConfig::default());
        // The same field inside `[sync]` is bound by the mapping.
        let err = parse("[sync.harness.copilot]\nallowed_tools = [\"h\"]").unwrap_err();
        assert!(err.contains("cannot deliver `allowed_tools`"), "{err}");
    }

    #[test]
    fn allowed_tools_source_names_the_layer_its_resolved_value_comes_from() {
        let layers = vec![
            ("/a.toml".to_string(), parsed("allowed_tools = [\"a\"]")),
            (
                "/b.toml".to_string(),
                parsed("[harness.claude-code]\nallowed_tools = [\"b\"]"),
            ),
            (
                "/c.toml".to_string(),
                parsed("allowed_tools = [\"c\"]\n[harness.claude-code.variant.w]\nallowed_tools = [\"w\"]"),
            ),
        ];
        assert_eq!(allowed_tools_source(&layers, "codex"), Some("/c.toml"));
        assert_eq!(
            allowed_tools_source(&layers, "claude-code"),
            Some("/b.toml")
        );
        assert_eq!(
            allowed_tools_source(&layers, "claude-code:w"),
            Some("/c.toml")
        );
        assert_eq!(allowed_tools_source(&layers[1..2], "codex"), None);
    }

    #[test]
    fn the_sync_section_merges_and_explains_like_the_run_level_fields() {
        let base = parsed(concat!(
            "[sync]\nallowed_tools = [\"user\"]\ndenied_tools = [\"user-deny\"]\n",
            "[sync.harness.claude-code]\nallowed_tools = [\"user-claude\"]\n",
            "[sync.harness.claude-code.variant.work]\ndenied_tools = [\"user-work\"]\n",
        ));
        let over = parsed(concat!(
            "[sync]\nallowed_tools = [\"project\"]\n",
            "[sync.harness.claude-code.variant.work]\nallowed_tools = [\"project-work\"]\n",
        ));
        let layers = vec![
            ("/user.toml".to_string(), base.clone()),
            ("/project.toml".to_string(), over.clone()),
        ];
        let merged = merge(base, over);
        assert_eq!(merged.sync.allowed_tools_for("codex"), ["project"]);
        assert_eq!(merged.sync.denied_tools_for("codex"), ["user-deny"]);
        assert_eq!(
            merged.sync.allowed_tools_for("claude-code"),
            ["user-claude"]
        );
        assert_eq!(
            merged.sync.allowed_tools_for("claude-code:work"),
            ["project-work"]
        );
        assert_eq!(
            merged.sync.denied_tools_for("claude-code:work"),
            ["user-work"]
        );
        assert!(merged.declares_variant("claude-code:work"));
        assert!(merged.variant_for("claude-code:work").is_none());

        let report = explain(&layers);
        assert_eq!(
            report.sync.allowed_tools.source.as_deref(),
            Some("/project.toml")
        );
        assert_eq!(
            report.sync.denied_tools.source.as_deref(),
            Some("/user.toml")
        );
        let work = &report.sync.harness["claude-code"].variant["work"];
        assert_eq!(work.allowed_tools.source.as_deref(), Some("/project.toml"));
        assert_eq!(work.denied_tools.source.as_deref(), Some("/user.toml"));
        assert!(report.allowed_tools.value.is_none(), "nothing run-level");
        assert!(
            report.harness.is_empty(),
            "no `[harness]` table was written"
        );
    }

    #[test]
    fn unknown_top_level_field_is_rejected() {
        let err = parse("modle = \"typo\"").unwrap_err();
        assert!(err.contains("modle"), "{err}");
    }

    #[test]
    fn an_unknown_top_level_key_is_still_refused_now_that_extends_exists() {
        // Every consumer of `extends` is sequenced behind this: a reader that
        // predates a key must fail naming it, never ignore it — an ignored
        // `extends` would resolve to a file with none of its parent's
        // harnesses in it and run as if that were the configuration.
        let err = parse("extends = \"base.toml\"\nextend = \"typo.toml\"").expect_err(
            "an unknown top-level key must stay a loud error beside `extends`, or an \
             older reader silently drops a parent it cannot follow",
        );
        assert!(err.contains("extend"), "{err}");
    }

    #[test]
    fn parse_reads_extends_and_follows_nothing() {
        let c = parsed("extends = \"../shared/base.toml\"\nmodel = \"child\"");
        assert_eq!(
            c.extends.as_ref().map(ExtendsPath::as_str),
            Some("../shared/base.toml")
        );
        // The document's own fields only: nothing was read from the parent.
        assert_eq!(
            c,
            FileConfig {
                extends: Some("../shared/base.toml".parse().unwrap()),
                model: Some("child".to_string()),
                ..FileConfig::default()
            }
        );
        assert_eq!(parsed("model = \"x\"").extends, None);
    }

    #[test]
    fn extends_is_a_top_level_key_only() {
        for text in [
            "[harness.claude-code]\nextends = \"base.toml\"",
            "[harness.claude-code.variant.work]\nextends = \"base.toml\"",
        ] {
            let err = parse(text).unwrap_err();
            assert!(err.contains("unknown field `extends`"), "{text}: {err}");
        }
        for text in ["extends = \"\"", "extends = \"a\\u0000b\""] {
            let err = parse(text).unwrap_err();
            assert!(err.contains("non-empty path without NUL"), "{text}: {err}");
        }
    }

    #[test]
    fn merge_under_a_parent_follows_the_contract_and_drops_extends() {
        let parent = parsed(
            r#"
harnesses = ["codex", "claude-code"]
timeout = 30
stream = true
history_labels = { team = "parent", owner = "parent" }
[env]
SHARED = "parent"
PARENT_ONLY = "parent"
[harness.codex]
model = "parent-codex"
[harness.codex.env]
CODEX_SHARED = "parent"
CODEX_PARENT = "parent"
[harness.claude-code.variant.work]
model = "parent-model"
unset_env = ["A", "B"]
env = { WORK_SHARED = "parent", WORK_PARENT = "parent" }
[harness.claude-code.variant.work.env_from]
ANTHROPIC_API_KEY = "KEY_WORK"
[harness.claude-code.variant.home]
unset_env = ["C"]
"#,
        );
        let child = parsed(
            r#"
extends = "parent.toml"
harnesses = ["claude-code"]
timeout = 60
history_labels = { owner = "child" }
[env]
SHARED = "child"
[harness.codex.env]
CODEX_SHARED = "child"
[harness.claude-code.variant.work]
unset_env = ["Z"]
env = { WORK_SHARED = "child" }
[harness.claude-code.variant.work.env_from]
CLAUDE_CONFIG_DIR = "CLAUDE_DIR_WORK"
[harness.claude-code.variant.home]
model = "child-home"
"#,
        );
        let merged = merge(parent, child);
        assert_eq!(merged.extends, None);
        assert_eq!(merged.harnesses.as_deref().unwrap(), ["claude-code"]);
        assert_eq!(merged.timeout, Some(60));
        assert_eq!(merged.stream, Some(true));
        assert_eq!(merged.env["SHARED"], "child");
        assert_eq!(merged.env["PARENT_ONLY"], "parent");
        let labels = merged.history_labels.clone().unwrap();
        let labels = labels.as_map();
        assert_eq!(labels["team"], "parent");
        assert_eq!(labels["owner"], "child");
        let codex = &merged.harness["codex"];
        assert_eq!(codex.model.as_deref(), Some("parent-codex"));
        assert_eq!(codex.env["CODEX_SHARED"], "child");
        assert_eq!(codex.env["CODEX_PARENT"], "parent");
        let work = merged.variant_for("claude-code:work").unwrap();
        assert_eq!(work.model.as_deref(), Some("parent-model"));
        assert_eq!(work.unset_env, ["Z"]);
        assert_eq!(work.env["WORK_SHARED"], "child");
        assert_eq!(work.env["WORK_PARENT"], "parent");
        assert_eq!(work.env_from["ANTHROPIC_API_KEY"], "KEY_WORK");
        assert_eq!(work.env_from["CLAUDE_CONFIG_DIR"], "CLAUDE_DIR_WORK");
        let home = merged.variant_for("claude-code:home").unwrap();
        assert_eq!(home.unset_env, ["C"]);
        assert_eq!(home.model.as_deref(), Some("child-home"));

        // `all` moves with `harnesses`: a child stating either replaces the
        // parent's whole selection, so the two never combine.
        let merged = merge(
            parsed("harnesses = [\"codex\"]"),
            parsed("extends = \"parent.toml\"\nall = true"),
        );
        assert_eq!(merged.all, Some(true));
        assert_eq!(merged.harnesses, None);
    }

    #[test]
    fn unknown_per_harness_field_is_rejected() {
        assert!(parse("[harness.claude-code]\nmodle = \"x\"").is_err());
    }

    #[test]
    fn unknown_harness_id_is_rejected_everywhere() {
        for text in [
            "harnesses = [\"bogus\"]",
            "exclude = [\"bogus\"]",
            "[harness.bogus]\nmodel = \"x\"",
        ] {
            let err = parse(text).unwrap_err();
            assert!(err.contains("bogus"), "{text} -> {err}");
        }
    }

    #[test]
    fn all_and_harnesses_together_are_rejected() {
        let err = parse("all = true\nharnesses = [\"codex\"]").unwrap_err();
        assert!(err.contains("mutually exclusive"), "{err}");
    }

    #[test]
    fn allow_deny_and_hooks_parse_at_both_levels() {
        let c = parsed(
            r#"
            [sync]
            allowed_tools = ["Bash(git log:*)"]
            denied_tools = ["Bash(rm:*)"]

            [sync.harness.cursor]
            allowed_tools = ["Shell(git)"]

            [sync.harness.claude-code.hooks]
            PreToolUse = [{ matcher = "Bash", hooks = [{ type = "command", command = "./check.sh" }] }]
            "#,
        );
        // Per-harness beats top-level; others fall through to the top level.
        assert_eq!(c.sync.allowed_tools_for("cursor"), ["Shell(git)"]);
        assert_eq!(c.sync.allowed_tools_for("claude-code"), ["Bash(git log:*)"]);
        assert_eq!(c.sync.denied_tools_for("claude-code"), ["Bash(rm:*)"]);
        assert!(c.sync.hooks_for("claude-code").is_some());
        assert!(c.sync.hooks_for("cursor").is_none());
    }

    #[test]
    fn sync_settings_without_a_file_mapping_are_rejected_at_parse() {
        // goose/copilot have no project config file oneharness writes;
        // codex's is a rules file, which takes the rule lists and nothing
        // else; opencode's permission shape is a map, not a list; only
        // claude-code has a hooks mapping.
        for (text, what) in [
            ("[sync.harness.codex.settings]\nmodel = \"x\"", "settings"),
            (
                "[sync.harness.codex.variant.work.settings]\nmodel = \"x\"",
                "settings",
            ),
            ("[sync.harness.codex]\nhooks = {}", "hooks"),
            (
                "[sync.harness.copilot]\nallowed_tools = [\"x\"]",
                "allowed_tools",
            ),
            (
                "[sync.harness.opencode]\nallowed_tools = [\"x\"]",
                "allowed_tools",
            ),
            ("[sync.harness.crush]\nhooks = {}", "hooks"),
            (
                "[sync.harness.cursor.hooks]\nbeforeShellExecution = []",
                "hooks",
            ),
            (
                "[sync.harness.goose.settings]\nGOOSE_MODE = \"auto\"",
                "settings",
            ),
            (
                "[sync.harness.copilot.variant.work]\nallowed_tools = [\"x\"]",
                "allowed_tools",
            ),
        ] {
            let err = parse(text).unwrap_err();
            assert!(err.contains(what), "{text} -> {err}");
            assert!(err.contains("cannot deliver"), "{text} -> {err}");
        }
        // The same settings parse fine where a mapping exists — including
        // qwen deny (permissions.deny) and crush deny (options.disabled_tools),
        // which file sync supports even though no CLI flag does.
        for text in [
            "[sync.harness.qwen]\ndenied_tools = [\"Shell\"]",
            "[sync.harness.crush]\ndenied_tools = [\"bash\"]",
            "[sync.harness.cursor]\nallowed_tools = [\"Shell(ls)\"]",
            "[sync.harness.claude-code.hooks]\nPreToolUse = []",
            "[sync.harness.opencode.settings.permission]\nedit = \"deny\"",
            "[sync.harness.codex]\nallowed_tools = [\"Bash(ls:*)\"]\ndenied_tools = [\"Bash(rm:*)\"]",
            "[sync.harness.codex.variant.work]\ndenied_tools = [\"Bash(rm:*)\"]",
        ] {
            assert!(parse(text).is_ok(), "{text} should parse");
        }
    }

    #[test]
    fn non_table_hooks_and_settings_are_rejected_at_parse() {
        // A scalar would be merged into the harness's JSON config as a bare
        // value, corrupting it — the shape is validated before anything else.
        for text in [
            "[sync.harness.claude-code]\nhooks = \"oops\"",
            "[sync.harness.claude-code]\nsettings = 3",
            "[sync.harness.opencode]\nsettings = [\"list\"]",
        ] {
            let err = parse(text).unwrap_err();
            assert!(err.contains("must be a table"), "{text} -> {err}");
        }
    }

    #[test]
    fn merge_replaces_settings_tables_per_layer() {
        // Like hooks, a project-level settings table replaces the user-level
        // one wholesale (no deep merge across oneharness layers — the deep
        // merge happens against the harness's own file, at sync time).
        let base = parsed("[sync.harness.opencode.settings.permission]\nedit = \"deny\"");
        let over =
            parsed("[sync.harness.opencode.settings.permission.bash]\n\"git *\" = \"allow\"");
        let merged = merge(base, over);
        let settings = merged.sync.settings_for("opencode").unwrap();
        assert!(settings.get("permission").unwrap().get("bash").is_some());
        assert!(
            settings.get("permission").unwrap().get("edit").is_none(),
            "tables replace across layers, not merge"
        );
    }

    #[test]
    fn merge_replaces_rule_lists_per_field() {
        let base =
            parsed("[sync]\nallowed_tools = [\"user-rule\"]\ndenied_tools = [\"user-deny\"]");
        let over = parsed("[sync]\nallowed_tools = [\"project-rule\"]");
        let merged = merge(base, over);
        assert_eq!(
            merged.sync.allowed_tools.as_deref().unwrap(),
            ["project-rule"]
        );
        assert_eq!(merged.sync.denied_tools.as_deref().unwrap(), ["user-deny"]);

        // Per-harness hooks: the project's table replaces the user's whole.
        let base = parsed("[sync.harness.claude-code.hooks]\nPreToolUse = []");
        let over = parsed("[sync.harness.claude-code.hooks]\nPostToolUse = []");
        let merged = merge(base, over);
        let hooks = merged.sync.hooks_for("claude-code").unwrap();
        assert!(hooks.get("PostToolUse").is_some());
        assert!(
            hooks.get("PreToolUse").is_none(),
            "tables replace, not merge"
        );
    }

    #[test]
    fn explain_covers_rules_and_hooks() {
        let report = explain(&layers(
            "[sync]\nallowed_tools = [\"user-rule\"]",
            "[sync.harness.claude-code]\nallowed_tools = [\"claude-rule\"]\n[sync.harness.claude-code.hooks]\nPreToolUse = []",
        ));
        assert_eq!(
            report.sync.allowed_tools.value.as_deref().unwrap(),
            ["user-rule"]
        );
        assert_eq!(
            report.sync.allowed_tools.source.as_deref(),
            Some("/user.toml")
        );
        let claude = &report.sync.harness["claude-code"];
        assert_eq!(
            claude.allowed_tools.source.as_deref(),
            Some("/project.toml")
        );
        assert_eq!(claude.hooks.source.as_deref(), Some("/project.toml"));
    }

    #[test]
    fn merge_prefers_over_per_field_and_falls_through() {
        let base = parsed("model = \"user\"\nsystem = \"keep me\"\ntimeout = 30");
        let over = parsed("model = \"project\"");
        let merged = merge(base, over);
        assert_eq!(merged.model.as_deref(), Some("project"));
        assert_eq!(merged.system.as_deref(), Some("keep me"));
        assert_eq!(merged.timeout, Some(30));
    }

    #[test]
    fn merge_moves_selection_as_a_unit() {
        // The user file says "all"; the project names harnesses. The merged
        // selection must be the project's alone, not a contradictory mix.
        let base = parsed("all = true");
        let over = parsed("harnesses = [\"codex\"]");
        let merged = merge(base, over);
        assert_eq!(merged.all, None);
        assert_eq!(merged.harnesses.as_deref().unwrap(), ["codex"]);
        // And the reverse: a project `all` drops the user's harness list.
        let merged = merge(parsed("harnesses = [\"codex\"]"), parsed("all = true"));
        assert_eq!(merged.all, Some(true));
        assert_eq!(merged.harnesses, None);
    }

    #[test]
    fn schema_fields_layer_and_explain_per_field() {
        // schema_file/schema_max_retries layer like any scalar, and `explain`
        // attributes each to its winning file.
        let merged = merge(
            parsed("schema_file = \"user.json\"\nschema_max_retries = 1"),
            parsed("schema_max_retries = 5"),
        );
        assert_eq!(merged.schema_file.as_deref(), Some("user.json"));
        assert_eq!(merged.schema_max_retries, Some(5));

        let report = explain(&layers(
            "schema_file = \"user.json\"",
            "schema_file = \"proj.json\"\nschema_max_retries = 3",
        ));
        assert_eq!(report.schema_file.value.as_deref(), Some("proj.json"));
        assert_eq!(report.schema_file.source.as_deref(), Some("/project.toml"));
        assert_eq!(report.schema_max_retries.value, Some(3));
        // Unset everywhere stays null (no built-in default).
        let report = explain(&[]);
        assert_eq!(report.schema_max_retries, Field::unset());
        assert_eq!(report.schema_file, Field::unset());
    }

    #[test]
    fn merge_env_is_keywise_with_over_winning() {
        let base = parsed("[env]\nA = \"base\"\nB = \"base\"");
        let over = parsed("[env]\nB = \"over\"\nC = \"over\"");
        let merged = merge(base, over);
        assert_eq!(merged.env["A"], "base");
        assert_eq!(merged.env["B"], "over");
        assert_eq!(merged.env["C"], "over");
    }

    #[test]
    fn merge_harness_tables_per_field() {
        let base = parsed("[harness.claude-code]\nmodel = \"user\"\nbin = \"/usr/bin/claude\"");
        let over = parsed("[harness.claude-code]\nmodel = \"project\"");
        let merged = merge(base, over);
        assert_eq!(merged.model_for("claude-code"), Some("project"));
        assert_eq!(merged.bin_for("claude-code"), Some("/usr/bin/claude"));
    }

    #[test]
    fn plugins_merge_last_set_layer_wins_at_harness_and_variant_level() {
        // Every ordered pair of (earlier, later) at both levels: a later `Some`
        // overrides, a later `None` keeps the earlier value, and nothing set
        // anywhere resolves to off.
        let spell = |table: &str, value: Option<bool>| {
            value.map_or_else(
                || format!("[{table}]\nmodel = \"m\"\n"),
                |value| format!("[{table}]\nplugins = {value}\n"),
            )
        };
        let values = [None, Some(false), Some(true)];
        for earlier in values {
            for later in values {
                let want = later.or(earlier).unwrap_or(false);
                let merged = merge(
                    parsed(&spell("harness.codex", earlier)),
                    parsed(&spell("harness.codex", later)),
                );
                assert_eq!(
                    merged.plugins_for("codex"),
                    want,
                    "{earlier:?} then {later:?}"
                );
                let merged = merge(
                    parsed(&spell("harness.codex.variant.work", earlier)),
                    parsed(&spell("harness.codex.variant.work", later)),
                );
                assert_eq!(
                    merged.plugins_for("codex:work"),
                    want,
                    "variant {earlier:?} then {later:?}"
                );
            }
        }
    }

    #[test]
    fn plugins_resolve_variant_then_harness_then_off_whatever_args_say() {
        let config = parsed(
            r#"
[harness.codex]
plugins = true
args = ["--harness-arg"]
[harness.codex.variant.own-args]
args = ["--variant-arg"]
[harness.codex.variant.off]
plugins = false
args = ["--variant-arg"]
"#,
        );
        assert!(config.plugins_for("codex"));
        assert!(config.plugins_for("codex:own-args"), "args never drop it");
        assert!(!config.plugins_for("codex:off"));
        assert!(
            config.plugins_for("codex:undeclared"),
            "falls to the harness"
        );
        assert!(!parsed("").plugins_for("codex"));
        let one = parsed("[harness.codex.variant.on]\nplugins = true\n");
        assert!(one.plugins_for("codex:on"));
        assert!(!one.plugins_for("codex"), "one variant's opt-in is its own");
        // An `extends` parent is folded in with `merge(parent, child)`: a
        // child that sets only `args` keeps the parent's opt-in.
        let child = merge(
            parsed("[harness.codex]\nplugins = true\n"),
            parsed("[harness.codex]\nargs = [\"--child\"]\n"),
        );
        assert!(child.plugins_for("codex"));
        assert_eq!(child.args_for("codex"), ["--child"]);
    }

    #[test]
    fn plugins_outside_codex_is_refused_naming_key_and_harness() {
        for (text, table) in [
            (
                "[harness.claude-code]\nplugins = true\n",
                "[harness.claude-code]",
            ),
            (
                "[harness.goose.variant.work]\nplugins = false\n",
                "[harness.goose.variant.work]",
            ),
        ] {
            let err = parse(text).unwrap_err();
            assert!(err.contains("`plugins`"), "{err}");
            assert!(err.contains(table), "{err}");
            assert!(err.contains("not supported for harness"), "{err}");
        }
        assert!(parse("[harness.codex.variant.w]\nplugins = true\n").is_ok());
    }

    #[test]
    fn explain_reports_resolved_plugins_for_codex_only() {
        let report = explain(&layers(
            "[harness.codex]\nplugins = true\n[harness.claude-code]\nmodel = \"m\"\n",
            "[harness.codex.variant.off]\nplugins = false\n[harness.codex.variant.inherit]\nmodel = \"m\"\n",
        ));
        let codex = &report.harness["codex"];
        let from = |value: bool, source: &str| {
            Some(Field {
                value: Some(value),
                source: Some(source.to_string()),
            })
        };
        assert_eq!(codex.plugins, from(true, "/user.toml"));
        assert_eq!(codex.variant["off"].plugins, from(false, "/project.toml"));
        assert_eq!(codex.variant["inherit"].plugins, from(true, "/user.toml"));
        assert_eq!(report.harness["claude-code"].plugins, None);
        let serialized = serde_json::to_value(&report.harness["claude-code"]).unwrap();
        assert!(serialized.get("plugins").is_none(), "{serialized}");
        let unset = explain(&layers("[harness.codex.variant.v]\nmodel = \"m\"\n", ""));
        let codex = &unset.harness["codex"];
        assert_eq!(codex.plugins, Some(Field::default_value(false)));
        assert_eq!(
            codex.variant["v"].plugins,
            Some(Field::default_value(false))
        );
    }

    /// The Codex launch keys this module resolves apart from `args` beside
    /// `plugins` (whose own tests are above):
    /// the key, its default, and two non-default spellings with what each
    /// resolves to (`model_catalog_refresh_seconds` is not a bool).
    type Resolver = fn(&FileConfig, &str) -> String;
    const CODEX_LAUNCH_KEYS: [(&str, &str, [&str; 2], Resolver); 6] = [
        ("apps", "false", ["true", "false"], |c, id| {
            c.apps_for(id).to_string()
        }),
        (
            "skip_git_repo_check",
            "false",
            ["true", "false"],
            |c, id| c.skip_git_repo_check_for(id).to_string(),
        ),
        (
            "shared_model_catalog",
            "true",
            ["false", "true"],
            |c, id| c.shared_model_catalog_for(id).to_string(),
        ),
        (
            "model_catalog_refresh_seconds",
            "3600",
            ["60", "7200"],
            |c, id| c.model_catalog_refresh_seconds_for(id).to_string(),
        ),
        ("analytics", "false", ["true", "false"], |c, id| {
            c.analytics_for(id).to_string()
        }),
        (
            "app_server",
            "\"shared\"",
            ["\"per-dispatch\"", "\"shared\""],
            |c, id| format!("\"{}\"", c.app_server_for(id).as_str()),
        ),
    ];

    #[test]
    fn an_app_server_value_outside_the_two_modes_is_refused() {
        for text in [
            "[harness.codex]\napp_server = \"daemon\"\n",
            "[harness.codex.variant.w]\napp_server = true\n",
        ] {
            let err = parse(text).unwrap_err();
            assert!(err.contains("app_server"), "{err}");
        }
        assert_eq!(
            parsed("[harness.codex]\napp_server = \"per-dispatch\"\n").app_server_for("codex"),
            AppServerMode::PerDispatch
        );
    }

    #[test]
    fn codex_launch_keys_merge_last_set_layer_wins_at_harness_and_variant_level() {
        // Every ordered pair of (earlier, later) at both levels: a later value
        // overrides in either direction, a later layer without the key keeps
        // the earlier value, and nothing set anywhere resolves to the default.
        for (key, default, spellings, resolve) in CODEX_LAUNCH_KEYS {
            let spell = |table: &str, value: Option<&str>| {
                value.map_or_else(
                    || format!("[{table}]\nmodel = \"m\"\n"),
                    |value| format!("[{table}]\n{key} = {value}\n"),
                )
            };
            let values = [None, Some(spellings[0]), Some(spellings[1])];
            for earlier in values {
                for later in values {
                    let want = later.or(earlier).unwrap_or(default);
                    let merged = merge(
                        parsed(&spell("harness.codex", earlier)),
                        parsed(&spell("harness.codex", later)),
                    );
                    assert_eq!(
                        resolve(&merged, "codex"),
                        want,
                        "{key} {earlier:?} then {later:?}"
                    );
                    let merged = merge(
                        parsed(&spell("harness.codex.variant.work", earlier)),
                        parsed(&spell("harness.codex.variant.work", later)),
                    );
                    assert_eq!(
                        resolve(&merged, "codex:work"),
                        want,
                        "{key} variant {earlier:?} then {later:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn codex_launch_keys_resolve_variant_then_harness_then_default_whatever_args_say() {
        for (key, default, [first, second], resolve) in CODEX_LAUNCH_KEYS {
            let config = parsed(&format!(
                r#"
[harness.codex]
{key} = {first}
args = ["--harness-arg"]
[harness.codex.variant.own-args]
args = ["--variant-arg"]
[harness.codex.variant.own-value]
{key} = {second}
args = ["--variant-arg"]
"#
            ));
            assert_eq!(resolve(&config, "codex"), first, "{key}");
            assert_eq!(
                resolve(&config, "codex:own-args"),
                first,
                "{key}: args never drop it"
            );
            assert_eq!(resolve(&config, "codex:own-value"), second, "{key}");
            assert_eq!(resolve(&config, "codex:undeclared"), first, "{key}");
            assert_eq!(resolve(&parsed(""), "codex"), default, "{key}");
            let one = parsed(&format!("[harness.codex.variant.on]\n{key} = {first}\n"));
            assert_eq!(resolve(&one, "codex:on"), first, "{key}");
            assert_eq!(
                resolve(&one, "codex"),
                default,
                "{key}: a variant's value is its own"
            );
            // An `extends` parent is folded in with `merge(parent, child)`: a
            // child that sets only `args` keeps the parent's value.
            let child = merge(
                parsed(&format!("[harness.codex]\n{key} = {first}\n")),
                parsed("[harness.codex]\nargs = [\"--child\"]\n"),
            );
            assert_eq!(resolve(&child, "codex"), first, "{key}");
            assert_eq!(child.args_for("codex"), ["--child"]);
        }
    }

    #[test]
    fn codex_launch_keys_outside_codex_are_refused_naming_key_and_harness() {
        for (key, _, [value, _], _) in CODEX_LAUNCH_KEYS {
            for (text, table) in [
                (
                    format!("[harness.claude-code]\n{key} = {value}\n"),
                    "[harness.claude-code]",
                ),
                (
                    format!("[harness.goose.variant.work]\n{key} = {value}\n"),
                    "[harness.goose.variant.work]",
                ),
            ] {
                let err = parse(&text).unwrap_err();
                assert!(err.contains(&format!("`{key}`")), "{err}");
                assert!(err.contains(table), "{err}");
                assert!(err.contains("not supported for harness"), "{err}");
            }
            assert!(parse(&format!("[harness.codex.variant.w]\n{key} = {value}\n")).is_ok());
        }
    }

    #[test]
    fn a_zero_model_catalog_refresh_interval_is_refused() {
        // The type admits no zero, so the parser refuses it at the line that
        // set it, at harness and variant level alike.
        for text in [
            "[harness.codex]\nmodel_catalog_refresh_seconds = 0\n",
            "[harness.codex.variant.w]\nmodel_catalog_refresh_seconds = 0\n",
        ] {
            let err = parse(text).unwrap_err();
            assert!(err.contains("line 2"), "{err}");
            assert!(err.contains("model_catalog_refresh_seconds = 0"), "{err}");
            assert!(err.contains("expected a nonzero u64"), "{err}");
        }
        assert!(parse("[harness.codex]\nmodel_catalog_refresh_seconds = -1\n").is_err());
    }

    #[test]
    fn explain_reports_resolved_codex_launch_keys_for_codex_only() {
        let report = explain(&layers(
            "[harness.codex]\nshared_model_catalog = false\nmodel_catalog_refresh_seconds = 60\n\
             analytics = true\napps = true\napp_server = \"per-dispatch\"\n\
             skip_git_repo_check = true\n\
             [harness.claude-code]\nmodel = \"m\"\n",
            "[harness.codex.variant.own]\nshared_model_catalog = true\n\
             model_catalog_refresh_seconds = 120\nanalytics = false\napp_server = \"shared\"\n\
             skip_git_repo_check = false\n\
             [harness.codex.variant.inherit]\nmodel = \"m\"\n",
        ));
        let from = |source: &str| Some(source.to_string());
        let codex = &report.harness["codex"];
        let field = |f: &Option<Field<bool>>| f.as_ref().map(|f| (f.value, f.source.clone()));
        let seconds = |f: &Option<Field<u64>>| f.as_ref().map(|f| (f.value, f.source.clone()));
        assert_eq!(
            field(&codex.shared_model_catalog),
            Some((Some(false), from("/user.toml")))
        );
        assert_eq!(
            seconds(&codex.model_catalog_refresh_seconds),
            Some((Some(60), from("/user.toml")))
        );
        assert_eq!(
            field(&codex.analytics),
            Some((Some(true), from("/user.toml")))
        );
        assert_eq!(field(&codex.apps), Some((Some(true), from("/user.toml"))));
        assert_eq!(
            field(&codex.skip_git_repo_check),
            Some((Some(true), from("/user.toml")))
        );
        assert_eq!(
            field(&codex.variant["inherit"].skip_git_repo_check),
            Some((Some(true), from("/user.toml")))
        );
        assert_eq!(
            field(&codex.variant["own"].skip_git_repo_check),
            Some((Some(false), from("/project.toml")))
        );
        assert_eq!(
            field(&codex.variant["inherit"].apps),
            Some((Some(true), from("/user.toml")))
        );
        let own = &codex.variant["own"];
        assert_eq!(
            field(&own.shared_model_catalog),
            Some((Some(true), from("/project.toml")))
        );
        assert_eq!(
            seconds(&own.model_catalog_refresh_seconds),
            Some((Some(120), from("/project.toml")))
        );
        assert_eq!(
            field(&own.analytics),
            Some((Some(false), from("/project.toml")))
        );
        let mode =
            |f: &Option<Field<AppServerMode>>| f.as_ref().map(|f| (f.value, f.source.clone()));
        assert_eq!(
            mode(&codex.app_server),
            Some((Some(AppServerMode::PerDispatch), from("/user.toml")))
        );
        assert_eq!(
            mode(&own.app_server),
            Some((Some(AppServerMode::Shared), from("/project.toml")))
        );
        assert_eq!(
            mode(&codex.variant["inherit"].app_server),
            Some((Some(AppServerMode::PerDispatch), from("/user.toml")))
        );
        let inherit = &codex.variant["inherit"];
        assert_eq!(
            field(&inherit.shared_model_catalog),
            Some((Some(false), from("/user.toml")))
        );
        assert_eq!(
            seconds(&inherit.model_catalog_refresh_seconds),
            Some((Some(60), from("/user.toml")))
        );
        assert_eq!(
            field(&inherit.analytics),
            Some((Some(true), from("/user.toml")))
        );
        let claude = serde_json::to_value(&report.harness["claude-code"]).unwrap();
        for key in [
            "apps",
            "skip_git_repo_check",
            "shared_model_catalog",
            "model_catalog_refresh_seconds",
            "analytics",
            "app_server",
        ] {
            assert!(claude.get(key).is_none(), "{claude}");
        }
        let unset = explain(&layers("[harness.codex.variant.v]\nmodel = \"m\"\n", ""));
        for codex in [
            serde_json::to_value(&unset.harness["codex"]).unwrap(),
            serde_json::to_value(&unset.harness["codex"].variant["v"]).unwrap(),
        ] {
            assert_eq!(codex["shared_model_catalog"]["value"], true, "{codex}");
            assert_eq!(
                codex["model_catalog_refresh_seconds"]["value"], 3600,
                "{codex}"
            );
            assert_eq!(codex["analytics"]["value"], false, "{codex}");
            assert_eq!(codex["analytics"]["source"], DEFAULT_SOURCE, "{codex}");
            assert_eq!(codex["apps"]["value"], false, "{codex}");
            assert_eq!(codex["skip_git_repo_check"]["value"], false, "{codex}");
            assert_eq!(
                codex["skip_git_repo_check"]["source"], DEFAULT_SOURCE,
                "{codex}"
            );
            assert_eq!(codex["app_server"]["value"], "shared", "{codex}");
            assert_eq!(codex["app_server"]["source"], DEFAULT_SOURCE, "{codex}");
        }
    }

    fn layers(user: &str, project: &str) -> Vec<(String, FileConfig)> {
        vec![
            ("/user.toml".to_string(), parsed(user)),
            ("/project.toml".to_string(), parsed(project)),
        ]
    }

    #[test]
    fn explain_with_no_layers_shows_only_built_in_defaults() {
        let report = explain(&[]);
        assert!(report.config_files.is_empty());
        assert_eq!(report.model, Field::unset());
        assert_eq!(report.bypass, Field::default_value(false));
        assert_eq!(report.timeout, Field::unset());
        assert_eq!(report.require_available, Field::default_value(false));
        assert!(report.env.is_empty());
        assert!(report.harness.is_empty());
    }

    #[test]
    fn explain_attributes_each_field_to_its_winning_layer() {
        let report = explain(&layers(
            "model = \"user\"\ntimeout = 30",
            "model = \"project\"",
        ));
        assert_eq!(report.config_files, ["/user.toml", "/project.toml"]);
        assert_eq!(report.model.value.as_deref(), Some("project"));
        assert_eq!(report.model.source.as_deref(), Some("/project.toml"));
        assert_eq!(report.timeout.value, Some(30));
        assert_eq!(report.timeout.source.as_deref(), Some("/user.toml"));
        // Untouched fields fall to their defaults, attributed as such.
        assert_eq!(report.bypass.source.as_deref(), Some(DEFAULT_SOURCE));
    }

    #[test]
    fn explain_moves_selection_as_a_unit_like_merge() {
        let report = explain(&layers("all = true", "harnesses = [\"codex\"]"));
        assert_eq!(report.all, Field::unset());
        assert_eq!(report.harnesses.value.as_deref().unwrap(), ["codex"]);
        assert_eq!(report.harnesses.source.as_deref(), Some("/project.toml"));
    }

    #[test]
    fn explain_tracks_env_per_key_and_harness_per_field() {
        let report = explain(&layers(
            "[env]\nA = \"user\"\nB = \"user\"\n[harness.claude-code]\nbin = \"/u/claude\"",
            "[env]\nB = \"project\"\n[harness.claude-code]\nmodel = \"sonnet\"",
        ));
        assert_eq!(report.env["A"].source.as_deref(), Some("/user.toml"));
        assert_eq!(report.env["B"].value.as_deref(), Some("project"));
        assert_eq!(report.env["B"].source.as_deref(), Some("/project.toml"));
        let claude = &report.harness["claude-code"];
        assert_eq!(claude.bin.source.as_deref(), Some("/user.toml"));
        assert_eq!(claude.model.value.as_deref(), Some("sonnet"));
        assert_eq!(claude.model.source.as_deref(), Some("/project.toml"));
        assert_eq!(claude.args, Field::unset());
    }

    #[test]
    fn env_for_layers_global_then_harness() {
        let c = parsed("[env]\nA = \"global\"\nB = \"global\"\n[harness.qwen.env]\nB = \"qwen\"");
        assert_eq!(
            c.env_for("qwen"),
            vec![
                ("A".to_string(), "global".to_string()),
                ("B".to_string(), "global".to_string()),
                ("B".to_string(), "qwen".to_string()),
            ]
        );
        assert_eq!(
            c.env_for("codex"),
            vec![
                ("A".to_string(), "global".to_string()),
                ("B".to_string(), "global".to_string()),
            ]
        );
    }

    /// Build a getter over a fixed set of name→value pairs, the pure stand-in
    /// for the process environment.
    fn env_get<'a>(pairs: &'a [(&'a str, &'a str)]) -> impl Fn(&str) -> Option<String> + 'a {
        move |name: &str| {
            pairs
                .iter()
                .find(|(k, _)| *k == name)
                .map(|(_, v)| v.to_string())
        }
    }

    #[test]
    fn from_env_unset_contributes_no_layer() {
        assert_eq!(from_env(env_get(&[])).unwrap(), None);
        // An empty value counts as unset, like ONEHARNESS_CONFIG / _BIN_*.
        assert_eq!(
            from_env(env_get(&[("ONEHARNESS_MODEL", "")])).unwrap(),
            None
        );
    }

    #[test]
    fn from_env_maps_every_field_with_standard_names() {
        let c = from_env(env_get(&[
            ("ONEHARNESS_HARNESSES", "claude-code, codex"),
            ("ONEHARNESS_EXCLUDE", "cursor"),
            ("ONEHARNESS_MODEL", "haiku"),
            ("ONEHARNESS_SYSTEM", "be terse"),
            ("ONEHARNESS_REASONING", "high"),
            ("ONEHARNESS_BYPASS", "false"),
            ("ONEHARNESS_MODE", "plan"),
            ("ONEHARNESS_TIMEOUT", "90"),
            ("ONEHARNESS_OUTPUT_FORMAT", "stream-json"),
            ("ONEHARNESS_SCHEMA_FILE", "schema.json"),
            ("ONEHARNESS_SCHEMA_MAX_RETRIES", "4"),
            ("ONEHARNESS_SERVER_OVERLOADED_MAX_RETRIES", "3"),
            ("ONEHARNESS_MAX_PARALLEL", "2"),
            ("ONEHARNESS_RUN_MODE", "fallback"),
            ("ONEHARNESS_REQUIRE_AVAILABLE", "1"),
            ("ONEHARNESS_HISTORY", "true"),
            ("ONEHARNESS_HISTORY_FILE_CHANGES", "false"),
            ("ONEHARNESS_HISTORY_DIR", "/var/hist"),
            ("ONEHARNESS_HISTORY_POINTER_FILE", "/run/pointers.jsonl"),
            ("ONEHARNESS_HISTORY_LABELS", "graph=release,task=test"),
        ]))
        .unwrap()
        .unwrap();
        assert_eq!(c.harnesses.as_deref().unwrap(), ["claude-code", "codex"]);
        assert_eq!(c.exclude.as_deref().unwrap(), ["cursor"]);
        assert_eq!(c.model.as_deref(), Some("haiku"));
        assert_eq!(c.system.as_deref(), Some("be terse"));
        assert_eq!(c.reasoning.as_deref(), Some("high"));
        assert_eq!(c.bypass, Some(false));
        assert_eq!(c.mode, Some(PermissionMode::Plan));
        assert_eq!(c.timeout, Some(90));
        assert_eq!(c.output_format, Some(OutputFormat::StreamJson));
        assert_eq!(c.schema_file.as_deref(), Some("schema.json"));
        assert_eq!(c.schema_max_retries, Some(4));
        assert_eq!(c.server_overloaded_max_retries, Some(3));
        assert_eq!(c.max_parallel, Some(2));
        assert_eq!(c.run_mode, Some(RunMode::Fallback));
        assert_eq!(c.require_available, Some(true));
        assert_eq!(c.history, Some(true));
        assert_eq!(c.history_file_changes, Some(false));
        assert_eq!(c.history_dir.as_deref(), Some("/var/hist"));
        assert_eq!(
            c.history_pointer_file.as_deref(),
            Some("/run/pointers.jsonl")
        );
        assert_eq!(
            c.history_labels.unwrap().as_map(),
            &BTreeMap::from([
                ("graph".to_string(), "release".to_string()),
                ("task".to_string(), "test".to_string()),
            ])
        );
    }

    #[test]
    fn run_mode_layers_env_and_explains() {
        // Layers like any scalar: a project value beats the user one.
        let merged = merge(
            parsed("run_mode = \"parallel\""),
            parsed("run_mode = \"fallback\""),
        );
        assert_eq!(merged.run_mode, Some(RunMode::Fallback));

        // `explain` attributes it to the winning file; unset reads as the
        // built-in `fallback` default, which is what the run resolves it to.
        let report = explain(&layers(
            "run_mode = \"fallback\"",
            "run_mode = \"parallel\"",
        ));
        assert_eq!(report.run_mode.value, Some(RunMode::Parallel));
        assert_eq!(report.run_mode.source.as_deref(), Some("/project.toml"));
        assert_eq!(
            explain(&[]).run_mode,
            Field::default_value(RunMode::Fallback)
        );

        // The env layer parses the same tokens and rejects a bad one loudly.
        let c = from_env(env_get(&[("ONEHARNESS_RUN_MODE", "fallback")]))
            .unwrap()
            .unwrap();
        assert_eq!(c.run_mode, Some(RunMode::Fallback));
        let err = from_env(env_get(&[("ONEHARNESS_RUN_MODE", "nope")])).unwrap_err();
        assert!(err.contains("parallel"), "{err}");
    }

    #[test]
    fn models_list_layers_env_and_explains() {
        // The fan-out list parses, layers like any list (project beats user),
        // and coexists with the single-model `model` base.
        let c = parsed("model = \"base\"\nmodels = [\"opus\", \"sonnet\"]");
        assert_eq!(c.model.as_deref(), Some("base"));
        assert_eq!(c.models.as_deref().unwrap(), ["opus", "sonnet"]);

        let merged = merge(
            parsed("models = [\"user-a\", \"user-b\"]"),
            parsed("models = [\"proj\"]"),
        );
        assert_eq!(merged.models.as_deref().unwrap(), ["proj"]);

        // `explain` attributes the list to its winning file; unset stays null.
        let report = explain(&layers(
            "models = [\"user\"]",
            "models = [\"opus\", \"sonnet\"]",
        ));
        assert_eq!(report.models.value.as_deref().unwrap(), ["opus", "sonnet"]);
        assert_eq!(report.models.source.as_deref(), Some("/project.toml"));
        assert_eq!(explain(&[]).models, Field::unset());

        // The env layer reads a comma-separated list, trimming entries.
        let c = from_env(env_get(&[("ONEHARNESS_MODELS", "opus, sonnet")]))
            .unwrap()
            .unwrap();
        assert_eq!(c.models.as_deref().unwrap(), ["opus", "sonnet"]);
    }

    #[test]
    fn history_layers_and_explains_with_a_default() {
        // `history`/`history_dir` layer like any scalar; a project value beats
        // the user one and `explain` attributes it, defaulting `history` to false.
        let merged = merge(
            parsed("history = false\nhistory_file_changes = true\nhistory_dir = \"/user/h\""),
            parsed("history = true\nhistory_file_changes = false"),
        );
        assert_eq!(merged.history, Some(true));
        assert_eq!(merged.history_file_changes, Some(false));
        assert_eq!(merged.history_dir.as_deref(), Some("/user/h"));

        let report = explain(&layers(
            "history_dir = \"/user/h\"",
            "history = true\nhistory_dir = \"/proj/h\"",
        ));
        assert_eq!(report.history.value, Some(true));
        assert_eq!(report.history.source.as_deref(), Some("/project.toml"));
        assert_eq!(report.history_dir.value.as_deref(), Some("/proj/h"));
        assert_eq!(report.history_dir.source.as_deref(), Some("/project.toml"));
        // Unset everywhere: history defaults to false, dir stays null.
        let report = explain(&[]);
        assert_eq!(report.history, Field::default_value(false));
        assert_eq!(report.history_file_changes, Field::default_value(true));
        assert_eq!(report.history_dir, Field::unset());
        assert_eq!(report.history_pointer_file, Field::unset());
    }

    #[test]
    fn history_pointer_file_layers_like_history_dir_and_an_empty_env_value_is_unset() {
        let merged = merge(
            parsed("history_pointer_file = \"/user/p.jsonl\""),
            parsed("history_pointer_file = \"/proj/p.jsonl\""),
        );
        assert_eq!(
            merged.history_pointer_file.as_deref(),
            Some("/proj/p.jsonl")
        );
        let report = explain(&layers(
            "history_pointer_file = \"/user/p.jsonl\"",
            "history = true",
        ));
        assert_eq!(
            report.history_pointer_file.value.as_deref(),
            Some("/user/p.jsonl")
        );
        assert_eq!(
            report.history_pointer_file.source.as_deref(),
            Some("/user.toml")
        );
        // The environment layer reads it like every other `ONEHARNESS_*` value,
        // and an empty value contributes nothing (no layer at all when it is
        // the only override).
        let env = from_env(env_get(&[(
            "ONEHARNESS_HISTORY_POINTER_FILE",
            "/env/p.jsonl",
        )]))
        .unwrap()
        .unwrap();
        assert_eq!(env.history_pointer_file.as_deref(), Some("/env/p.jsonl"));
        assert_eq!(
            from_env(env_get(&[("ONEHARNESS_HISTORY_POINTER_FILE", "")])).unwrap(),
            None
        );
    }

    #[test]
    fn only_absolute_values_read_as_a_filesystem_identity() {
        // The home-directory indirections a variant maps are absolute; a
        // credential never is, so a secret is never probed on disk.
        let absolute = std::env::temp_dir().join("oneharness-identity");
        assert!(names_absolute_path(&absolute.display().to_string()));
        for opaque in [
            "sk-ant-api03-secret",
            "ghp_token",
            ".codex-alt",
            "relative/home",
            "",
        ] {
            assert!(!names_absolute_path(opaque), "{opaque} read as a path");
        }
    }

    #[test]
    fn stream_layers_from_file_and_environment_with_a_default() {
        // `stream` is an ordinary layered boolean: a project value beats the user
        // one, the environment beats both, and it defaults to off.
        let merged = merge(parsed("stream = false"), parsed("stream = true"));
        assert_eq!(merged.stream, Some(true));

        let report = explain(&layers("stream = true", "stream = false"));
        assert_eq!(report.stream.value, Some(false));
        assert_eq!(report.stream.source.as_deref(), Some("/project.toml"));
        assert_eq!(explain(&[]).stream, Field::default_value(false));

        let c = from_env(env_get(&[("ONEHARNESS_STREAM", "1")]))
            .unwrap()
            .unwrap();
        assert_eq!(c.stream, Some(true));
        assert!(from_env(env_get(&[("ONEHARNESS_STREAM", "yes")])).is_err());
    }

    #[test]
    fn history_labels_merge_by_key_and_validate_every_boundary() {
        let merged = merge(
            parsed("history_labels = { graph = \"release\", owner = \"config\" }"),
            parsed("history_labels = { owner = \"environment\", task = \"test\" }"),
        );
        assert_eq!(
            merged.history_labels.unwrap().as_map(),
            &BTreeMap::from([
                ("graph".to_string(), "release".to_string()),
                ("owner".to_string(), "environment".to_string()),
                ("task".to_string(), "test".to_string()),
            ])
        );

        let report = explain(&layers(
            "history_labels = { graph = \"release\", owner = \"user\" }",
            "history_labels = { owner = \"project\" }",
        ));
        assert_eq!(
            report.history_labels["graph"].value.as_deref(),
            Some("release")
        );
        assert_eq!(
            report.history_labels["graph"].source.as_deref(),
            Some("/user.toml")
        );
        assert_eq!(
            report.history_labels["owner"].value.as_deref(),
            Some("project")
        );
        assert_eq!(
            report.history_labels["owner"].source.as_deref(),
            Some("/project.toml")
        );

        assert!(parse("history_labels = { \"bad/key\" = \"value\" }").is_err());
        assert!(from_env(env_get(&[("ONEHARNESS_HISTORY_LABELS", "missing")])).is_err());
        assert!(from_env(env_get(&[("ONEHARNESS_HISTORY_LABELS", "key=")])).is_err());
    }

    #[test]
    fn from_env_all_true_selects_everything() {
        let c = from_env(env_get(&[("ONEHARNESS_ALL", "true")]))
            .unwrap()
            .unwrap();
        assert_eq!(c.all, Some(true));
    }

    #[test]
    fn from_env_rejects_malformed_values() {
        for (pairs, needle) in [
            (vec![("ONEHARNESS_BYPASS", "maybe")], "`true` or `false`"),
            (vec![("ONEHARNESS_TIMEOUT", "soon")], "non-negative integer"),
            (
                vec![("ONEHARNESS_MAX_PARALLEL", "-1")],
                "non-negative integer",
            ),
            (vec![("ONEHARNESS_OUTPUT_FORMAT", "yaml")], "text"),
            (vec![("ONEHARNESS_MODE", "yolo")], "bypass"),
        ] {
            let err = from_env(env_get(&pairs)).unwrap_err();
            assert!(err.contains(needle), "{pairs:?} -> {err}");
        }
    }

    #[test]
    fn mode_layers_and_explains_per_field() {
        // `mode` layers like any scalar; a project value beats the user one and
        // `explain` attributes it to the winning file. Unset stays null (the
        // effective mode then derives from `bypass`).
        let merged = merge(parsed("mode = \"plan\""), parsed("mode = \"bypass\""));
        assert_eq!(merged.mode, Some(PermissionMode::Bypass));
        let report = explain(&layers("mode = \"plan\"", "mode = \"edit\""));
        assert_eq!(report.mode.value, Some(PermissionMode::Edit));
        assert_eq!(report.mode.source.as_deref(), Some("/project.toml"));
        assert_eq!(explain(&[]).mode, Field::unset());
    }

    #[test]
    fn from_env_runs_the_same_validation_as_a_file() {
        // Unknown harness id and the all/harnesses conflict are rejected here too.
        let err = from_env(env_get(&[("ONEHARNESS_HARNESSES", "bogus")])).unwrap_err();
        assert!(err.contains("bogus"), "{err}");
        let err = from_env(env_get(&[
            ("ONEHARNESS_ALL", "true"),
            ("ONEHARNESS_HARNESSES", "codex"),
        ]))
        .unwrap_err();
        assert!(err.contains("mutually exclusive"), "{err}");
    }

    #[test]
    fn from_env_layer_explains_with_environment_source() {
        // The env layer flows through `explain` like any other, attributed to
        // ENV_SOURCE, and a later env layer beats an earlier file layer.
        let env = from_env(env_get(&[("ONEHARNESS_MODEL", "env-model")]))
            .unwrap()
            .unwrap();
        let report = explain(&[
            (
                "/project.toml".to_string(),
                parsed("model = \"file-model\""),
            ),
            (ENV_SOURCE.to_string(), env),
        ]);
        assert_eq!(report.model.value.as_deref(), Some("env-model"));
        assert_eq!(report.model.source.as_deref(), Some(ENV_SOURCE));
    }
}
