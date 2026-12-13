//! A sealed turn's write containment by its harness's own built-in sandbox,
//! and the command allowlist a sealed Codex turn's guard applies.
//!
//! The pure half: the settings and argv each harness is handed, the role
//! arguments that would escape the sandbox, the output that says a harness
//! could not start its sandbox, and the shell parsing that decides whether a
//! Codex command runs only granted executables. Writing the settings into a
//! sealed run's own configuration is the `io` layer's (`io::billing`).
//!
//! The keys come from each harness's own documentation as of Claude Code
//! 2.1.337 (sandboxing, settings and permissions pages) and codex-cli 0.159.2
//! (sandboxing docs and `codex-rs` config types), each confirmed present in
//! the installed release.

use crate::domain::grant::{Arguments, ResolvedRule, RuleKind};
use crate::domain::mode::PermissionMode;
use serde_json::{json, Value};

/// The oldest Claude Code release that knows
/// `permissions.blockWritesOutsideWorkingDirectories`, which holds the file
/// tools the OS sandbox does not cover. An older one ends a sealed turn
/// `sandbox` before it is spawned.
pub const CLAUDE_MIN_VERSION: (u64, u64, u64) = (2, 1, 314);

/// The tools a sealed Claude Code turn never has: sealed tool commands reach
/// no host, and these would reach one past the sandbox.
pub const CLAUDE_DISALLOWED_TOOLS: [&str; 2] = ["WebFetch", "WebSearch"];

/// The `startup_failure_reason` Claude Code's `result` event carries when
/// `sandbox.failIfUnavailable` refused to start (2.1.337, captured with
/// bubblewrap and socat missing on Linux). This and [`CLAUDE_SANDBOX_FAILED`]
/// are drift-gated against the installed bundle by the `skill-isolation`
/// target, beside the socket layouts.
pub const CLAUDE_SANDBOX_UNAVAILABLE: &str = "sandbox_required_unavailable";

/// What Claude Code hands back as a command's result when its sandbox could
/// not start for that command — on Linux, when its bridge sockets do not fit
/// under a `TMPDIR` longer than 74 bytes (2.1.337, captured): the turn goes
/// on, but no command can run, so the turn is the sandbox's failure too.
pub const CLAUDE_SANDBOX_FAILED: &str = "Sandbox is required but failed to initialize";

/// What Claude Code's seccomp helper prints, in a command's result, when it
/// could not apply the Bash sandbox and the command did not run — on a host
/// that denies the nested user namespace it needs, `apply-seccomp: write
/// /proc/self/setgroups (nested userns is capability-restricted; …):
/// Permission denied` (2.1.337, captured on ubuntu-latest). The helper prints
/// this prefix only on its failures, so any of them is the sandbox's failure.
pub const CLAUDE_SECCOMP_FAILED: &str = "apply-seccomp: ";

/// What macOS's own `/usr/bin/sandbox-exec` opens a line of its standard
/// error with when it cannot apply its Seatbelt profile and so never starts
/// the command (`sandbox-exec: sandbox_apply: Operation not permitted` inside
/// a process already confined by Seatbelt): both Claude Code and Codex run
/// each macOS command through it, so a command result with a line opening
/// with this is the sandbox's failure. Claude Code 2.1.331's own recogniser
/// of that refusal (`^(?:sandbox-exec: …)`) carries it, and the
/// `skill-isolation` target drift-gates it against the installed bundle and
/// the host's `sandbox-exec`, and ends a nested-Seatbelt turn of each harness
/// `sandbox` on `check (macos-latest)`.
pub const SEATBELT_FAILED: &str = "sandbox-exec: ";

/// The Seatbelt profile oneharness applies with `/usr/bin/sandbox-exec`
/// before a sealed Codex turn on macOS, to learn whether a Seatbelt sandbox
/// can start in this process at all. Codex 0.172.0 reports a command its
/// sandbox refused only to the model: the refusal ends the command before
/// its begin event, so no `command_execution` item or stderr line carries
/// it, and the turn would otherwise end `ok`.
pub const SEATBELT_PROBE: &str = "(version 1)(allow default)";

/// The refusal line of a [`SEATBELT_PROBE`] run that `sandbox-exec` could
/// not apply — one that failed with a stderr line opening with
/// [`SEATBELT_FAILED`] — or `None` when the probe ran or failed otherwise.
#[must_use]
pub fn seatbelt_probe_refusal(succeeded: bool, stderr: &str) -> Option<String> {
    if succeeded {
        return None;
    }
    stderr
        .lines()
        .map(str::trim)
        .find(|line| line.starts_with(SEATBELT_FAILED))
        .map(str::to_string)
}

/// What Codex prints when its Linux sandbox cannot be prepared (strings of the
/// codex-cli binary's sandbox setup errors, present from 0.159.2 through the
/// 0.172.0 CI pins). Drift-gated against the installed release's own native
/// executable by the `skill-isolation` target
/// (`the_codex_sandbox_failures_oneharness_reads_are_the_installed_releases_own`).
pub const CODEX_SANDBOX_UNAVAILABLE: [&str; 3] = [
    "failed to verify Linux sandbox capabilities",
    "failed to prepare process sandbox",
    "failed to start fs sandbox helper runtime",
];

/// What Codex prints when its macOS Seatbelt sandbox cannot be prepared (the
/// codex-cli 0.172.0 darwin executable's own error, beside the last two of
/// [`CODEX_SANDBOX_UNAVAILABLE`], which it carries too; the first is Linux's
/// alone). Drift-gated against the installed release on `check
/// (macos-latest)` by the same `skill-isolation` journey.
pub const CODEX_SEATBELT_UNAVAILABLE: [&str; 1] = ["failed to prepare Seatbelt sandbox"];

/// What Codex prints when its Windows sandbox cannot be prepared or started
/// (codex-cli 0.172.0's win32 executable, read from its strings and its
/// `codex-rs/sandboxing` and `windows-sandbox-rs` sources): the sandbox
/// transform's own refusals for the restricted-token (`elevated`) and `mxc`
/// backends, and the error line the sandbox wrapper process prints into a
/// command's output when it could not start the command — as when the
/// elevated backend's setup is missing (`sandbox setup required`) or was
/// refused. Drift-gated against the installed release on `check
/// (windows-latest)` by the same `skill-isolation` journey.
pub const CODEX_WINDOWS_SANDBOX_UNAVAILABLE: [&str; 4] = [
    "failed to prepare Windows sandbox",
    "failed to prepare MXC sandbox",
    "windows sandbox failed: ",
    "Windows sandbox setup failed: ",
];

/// Why a sealed Claude Code turn is refused on native Windows, before
/// anything is spawned: Claude Code ships no sandbox there (its commands run
/// unsandboxed), so no turn of it could be confined to its live area.
pub const CLAUDE_WINDOWS_REFUSAL: &str = "Claude Code offers no released sandbox on native \
Windows, so a sealed turn cannot be confined there; use a sealed Codex profile, which runs in \
Codex's Windows sandbox, or run Claude Code under WSL2";

/// The Windows sandbox backend a sealed Codex turn runs in, as Codex's
/// `[windows] sandbox` setting names it. Only the confined backends are
/// here: `unelevated` (a restricted token with no network confinement) is an
/// escape a sealed role or variant is refused for ([`escape`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum WindowsSandbox {
    /// Dedicated low-privilege sandbox users, ACLs and firewall egress rules,
    /// after the host's administrator-approved setup. The default.
    #[default]
    Elevated,
    /// Windows' own process containers, on the Windows 11 builds that ship
    /// them; no administrator setup.
    Mxc,
}

impl WindowsSandbox {
    /// Every confined backend: the one list the parser below and
    /// [`escape`] admit a `windows.sandbox` value from. Drift-gated against
    /// the installed Codex's own list of the setting's values by the
    /// `skill-isolation` journey, on every platform's `check`.
    pub const ALL: [WindowsSandbox; 2] = [WindowsSandbox::Elevated, WindowsSandbox::Mxc];

    /// The confined backend `value` names, or `None` for any other value.
    #[must_use]
    pub fn named(value: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|backend| backend.as_str() == value)
    }

    /// The value Codex's `[windows] sandbox` setting takes.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            WindowsSandbox::Elevated => "elevated",
            WindowsSandbox::Mxc => "mxc",
        }
    }
}

/// The Windows backend a sealed Codex turn whose role or variant carries
/// `args` runs in: the last confined backend a `-c windows.sandbox=<value>`
/// override names, else [`WindowsSandbox::Elevated`]. A backend that is not
/// confined is never chosen here; [`escape`] refuses it first.
#[must_use]
pub fn codex_windows_sandbox(args: &[String]) -> WindowsSandbox {
    let mut chosen = WindowsSandbox::default();
    for (index, arg) in args.iter().enumerate() {
        let config = match arg.as_str() {
            "-c" | "--config" => args.get(index + 1).map(String::as_str),
            other => other
                .strip_prefix("--config=")
                .or_else(|| other.strip_prefix("-c").filter(|rest| !rest.is_empty())),
        };
        if let Some((key, value)) = config.and_then(|config| config.split_once('=')) {
            if config_segments(key) == ["windows", "sandbox"] {
                if let Some(backend) = WindowsSandbox::named(unquoted(value)) {
                    chosen = backend;
                }
            }
        }
    }
    chosen
}

/// Where a sealed turn would run, as far as which harness sandboxes exist
/// there: native Windows, or a platform (Linux, macOS) where both Claude
/// Code's and Codex's are released.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SealedPlatform {
    NativeWindows,
    Other,
}

impl SealedPlatform {
    /// The platform this build runs on. A compile-time fact, not a read.
    #[must_use]
    pub fn current() -> Self {
        if cfg!(windows) {
            SealedPlatform::NativeWindows
        } else {
            SealedPlatform::Other
        }
    }
}

/// Why a sealed turn of harness `id` (`<base>[:<variant>]`) whose role or
/// variant carries `args` is refused before anything is spawned, or `None`
/// when it may run on `platform`. On native Windows Claude Code, which has no
/// sandbox there, is refused ([`CLAUDE_WINDOWS_REFUSAL`]), and so is a Codex
/// override turning `allow_login_shell` back on: the sealed home sets it
/// `false` there so no PowerShell profile of the real user's loads.
/// Anywhere, an argument that escapes the harness's sandbox ([`escape`]) is
/// refused, naming it. `run` and `domain exec --harness` both refuse by this,
/// so a person's session and a run say the same thing.
#[must_use]
pub fn sealed_refusal(
    id: &crate::domain::harness::HarnessIdentity,
    args: &[String],
    platform: SealedPlatform,
) -> Option<String> {
    let windows = platform == SealedPlatform::NativeWindows;
    if windows && id.base() == "claude-code" {
        return Some(format!("`{id}`: {CLAUDE_WINDOWS_REFUSAL}"));
    }
    let login_shell = || {
        args.iter()
            .enumerate()
            .filter_map(|(index, arg)| match arg.as_str() {
                "-c" | "--config" => args.get(index + 1).map(String::as_str),
                other => other
                    .strip_prefix("--config=")
                    .or_else(|| other.strip_prefix("-c").filter(|rest| !rest.is_empty())),
            })
            .find(|override_| {
                override_.split_once('=').is_some_and(|(key, value)| {
                    config_segments(key) == ["allow_login_shell"] && unquoted(value) != "false"
                })
            })
    };
    if windows {
        if let Some(override_) = login_shell() {
            return Some(format!(
                "`{id}` carries `{override_}`, which escapes the harness sandbox a sealed turn runs in"
            ));
        }
    }
    escape(args).map(|escape| {
        format!(
            "`{id}` carries `{escape}`, which escapes the harness sandbox a sealed turn runs in"
        )
    })
}

/// Claude Code's sandbox and permission settings for a sealed turn whose one
/// writable directory is `live`: the OS sandbox on (refusing to start
/// without it), no command run outside it or approved by it alone, writes
/// only under `live`, no network host for tool commands, and the file tools
/// held to the working directories.
#[must_use]
pub fn claude_settings(live: &str) -> Value {
    json!({
        "sandbox": {
            "enabled": true,
            "failIfUnavailable": true,
            "allowUnsandboxedCommands": false,
            "autoAllowBashIfSandboxed": false,
            "excludedCommands": [],
            "filesystem": { "allowWrite": [live] },
            "network": { "allowedDomains": [], "strictAllowlist": true },
        },
        "permissions": {
            "additionalDirectories": [live],
            "blockWritesOutsideWorkingDirectories": true,
        },
    })
}

/// The argv a sealed Claude Code turn gains beside its settings: the web
/// tools disallowed and no MCP server but the (empty) one the run names.
#[must_use]
pub fn claude_args() -> Vec<String> {
    vec![
        "--disallowedTools".into(),
        CLAUDE_DISALLOWED_TOOLS.join(","),
        "--strict-mcp-config".into(),
    ]
}

/// A sealed `domain exec --harness claude-code:…` session's user settings:
/// [`claude_settings`], with what a sealed run's argv carries stated as
/// settings (the person's command line is theirs): `dontAsk`, the resolved
/// rules allowed and the web tools denied, and no project MCP server enabled.
#[must_use]
pub fn claude_exec_settings(live: &str, rules: &[ResolvedRule]) -> Value {
    let mut settings = claude_settings(live);
    settings["permissions"]["defaultMode"] = json!("dontAsk");
    settings["permissions"]["allow"] =
        json!(rules.iter().map(ResolvedRule::resolved).collect::<Vec<_>>());
    settings["permissions"]["deny"] = json!(CLAUDE_DISALLOWED_TOOLS);
    settings["enableAllProjectMcpServers"] = json!(false);
    settings
}

/// Whether `version_output` (`claude --version`) names a release that knows
/// every setting [`claude_settings`] relies on: only a parsed release at or
/// past [`CLAUDE_MIN_VERSION`] does. Output naming no version is a release
/// whose containment cannot be established, so a sealed turn does not run it.
#[must_use]
pub fn claude_version_supported(version_output: &str) -> bool {
    let Some(word) = version_output.split_whitespace().next() else {
        return false;
    };
    let mut parts = word.split('.').map(str::parse::<u64>);
    match (parts.next(), parts.next(), parts.next()) {
        (Some(Ok(major)), Some(Ok(minor)), Some(Ok(patch))) => {
            (major, minor, patch) >= CLAUDE_MIN_VERSION
        }
        _ => false,
    }
}

/// The longest unix socket Claude Code's sandbox binds under the `TMPDIR` it
/// is handed, on one platform, and that platform's `sun_path` budget (the
/// terminating NUL included). A `TMPDIR` that puts the socket past the budget
/// leaves the sandbox unable to start its network proxy, so no sandboxed
/// command can run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct SandboxSocket {
    /// The socket's file name, its random parts spelled `X` at their length.
    pub name: &'static str,
    /// The platform's unix-socket address budget, in bytes.
    pub limit: usize,
    /// What the socket is, as a refusal names it.
    pub role: &'static str,
}

/// Linux: the HTTP bridge, `join(os.tmpdir(), "claude-http-<16 hex>.sock")`,
/// which only Linux starts (a socat `UNIX-LISTEN` the bubblewrap sandbox
/// reaches its proxy through). Its `claude-socks-<16 hex>.sock` twin is bound
/// only when the HTTP and SOCKS proxy ports differ, which they do not without
/// an external proxy; the proxy mux's `srt-mux-<pid>-<n>.sock` beside it is
/// shorter. Read from the Claude Code 2.1.331 and 2.1.337 bundles, and
/// measured on Linux: a 74-byte `TMPDIR` binds it, a 75-byte one fails.
/// Both sockets' layouts are drift-gated against the installed bundle by the
/// `skill-isolation` target
/// (`the_claude_sandbox_sockets_and_failures_oneharness_reads_are_the_installed_releases_own`).
pub const CLAUDE_LINUX_SOCKET: SandboxSocket = SandboxSocket {
    name: "claude-http-XXXXXXXXXXXXXXXX.sock",
    limit: 108,
    role: "HTTP bridge socket",
};

/// macOS: the proxy mux's HTTP backend,
/// `join(os.tmpdir(), "srt-mux-<pid>-<n>.sock")` (`<n>` its base-36
/// counter, `0` for a process's first proxy), which every platform but
/// Windows binds; the Linux bridge is never started there. A macOS pid has at
/// most five digits. Read from the Claude Code 2.1.331 and 2.1.337 bundles
/// (`listenHttpBackend` binds it unless the platform is Windows), and
/// measured on `check (macos-latest)` by the `skill-isolation` target
/// (`a_domain_root_at_the_socket_budget_runs_and_one_byte_longer_is_refused`):
/// a root of exactly [`max_root`] binds it and runs, one byte longer is
/// refused before spawn.
pub const CLAUDE_MACOS_SOCKET: SandboxSocket = SandboxSocket {
    name: "srt-mux-XXXXX-X.sock",
    limit: 104,
    role: "proxy socket",
};

/// The socket Claude Code's sandbox binds under `TMPDIR` on this platform,
/// or `None` where it binds none there (Windows, whose proxy is TCP).
#[must_use]
pub fn claude_sandbox_socket() -> Option<SandboxSocket> {
    if cfg!(target_os = "linux") {
        Some(CLAUDE_LINUX_SOCKET)
    } else if cfg!(target_os = "macos") {
        Some(CLAUDE_MACOS_SOCKET)
    } else {
        None
    }
}

/// Why `socket` cannot be bound under `tmp`: its address, `tmp` joined to its
/// name, is past its platform's budget. The path is named as `shown_tmp`
/// joined to the name (`shown_tmp` masks the live area's id at its length),
/// so the length named is the real one. `None` where it fits.
#[must_use]
pub fn sandbox_socket_too_long(
    socket: SandboxSocket,
    tmp: &std::path::Path,
    shown_tmp: &std::path::Path,
) -> Option<String> {
    let bytes = tmp.join(socket.name).as_os_str().len() + 1;
    (bytes > socket.limit).then(|| {
        format!(
            "Claude Code's sandbox would bind its {} at `{}`, {bytes} bytes (terminating NUL \
             included), past this platform's {}-byte unix-socket address limit; declare a domain \
             root of at most {} bytes",
            socket.role,
            shown_tmp.join(socket.name).display(),
            socket.limit,
            max_root(socket)
        )
    })
}

/// The longest domain root under which `socket` still fits.
#[must_use]
pub fn max_root(socket: SandboxSocket) -> usize {
    socket
        .limit
        .saturating_sub(SEALED_TMP_OVERHEAD + 1 + socket.name.len() + 1)
}

/// [`sandbox_socket_too_long`] for this platform's [`claude_sandbox_socket`].
#[must_use]
pub fn claude_sandbox_socket_too_long(
    tmp: &std::path::Path,
    shown_tmp: &std::path::Path,
) -> Option<String> {
    claude_sandbox_socket().and_then(|socket| sandbox_socket_too_long(socket, tmp, shown_tmp))
}

/// What a sealed turn's `TMPDIR` adds to its domain root:
/// `/live/<16-hex area id>/tmp`.
pub const SEALED_TMP_OVERHEAD: usize = "/live/".len() + 16 + "/tmp".len();

/// The sealed Codex home's sandbox settings, merged into its `config.toml`:
/// `workspace-write` with `live` its one writable root, no network for
/// commands, neither `/tmp` nor `$TMPDIR` writable, approval `never`, no web
/// search tool, and hooks loaded (the guard). Built as TOML values, so any
/// `live` path text is one string value, whatever characters it holds.
#[must_use]
pub fn codex_settings(live: &str) -> toml::Table {
    codex_settings_for(live, None)
}

/// [`codex_settings`], with the Windows backend a turn on native Windows
/// runs in (`windows`): Codex's `[windows] sandbox`, and no login shell (a
/// PowerShell login shell loads the profile under the real user's Documents
/// folder, which no routed variable moves). `None` off Windows.
#[must_use]
pub fn codex_settings_for(live: &str, windows: Option<WindowsSandbox>) -> toml::Table {
    let table = |entries: Vec<(&str, toml::Value)>| {
        entries
            .into_iter()
            .map(|(key, value)| (key.to_string(), value))
            .collect::<toml::Table>()
    };
    let mut settings = table(vec![
        ("sandbox_mode", "workspace-write".into()),
        ("approval_policy", "never".into()),
        ("web_search", "disabled".into()),
        (
            "sandbox_workspace_write",
            toml::Value::Table(table(vec![
                ("writable_roots", toml::Value::Array(vec![live.into()])),
                ("network_access", false.into()),
                ("exclude_slash_tmp", true.into()),
                ("exclude_tmpdir_env_var", true.into()),
            ])),
        ),
        (
            "features",
            toml::Value::Table(table(vec![("hooks", true.into())])),
        ),
    ]);
    if let Some(backend) = windows {
        settings.insert("allow_login_shell".into(), false.into());
        settings.insert(
            "windows".into(),
            toml::Value::Table(table(vec![("sandbox", backend.as_str().into())])),
        );
    }
    settings
}

/// [`codex_settings`] as the TOML document a `config.toml` holds.
#[must_use]
pub fn codex_config(live: &str) -> String {
    codex_settings(live).to_string()
}

/// `config` (a sealed Codex home's `config.toml`) with [`codex_config`]'s
/// settings merged in: each table key by key, so the home's own tables keep
/// what they hold and the sandbox settings stay top-level keys.
pub fn apply_codex_config(config: &mut toml::Table, live: &str) {
    apply_codex_config_for(config, live, None);
}

/// [`apply_codex_config`], with [`codex_settings_for`]'s Windows backend.
pub fn apply_codex_config_for(
    config: &mut toml::Table,
    live: &str,
    windows: Option<WindowsSandbox>,
) {
    fn merge(into: &mut toml::Table, from: toml::Table) {
        for (key, value) in from {
            match (into.get_mut(&key), value) {
                (Some(toml::Value::Table(existing)), toml::Value::Table(value)) => {
                    merge(existing, value);
                }
                (_, value) => {
                    into.insert(key, value);
                }
            }
        }
    }
    merge(config, codex_settings_for(live, windows));
}

/// Which `codex exec` invocation a sealed turn is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CodexTurn {
    /// A fresh `codex exec`.
    Fresh,
    /// `codex exec resume`, which rejects `--sandbox`.
    Resumed,
}

/// The argv a sealed Codex `exec` turn under `mode` gains so its sandbox is
/// `workspace-write`: `-s workspace-write` on a fresh turn, and on `codex exec
/// resume` the `-c sandbox_mode=` override. Nothing under any mode but
/// `default`, each of which already names a sandbox (`read-only`, `plan`,
/// `auto`), which [`crate::domain::harness`] states in the same two spellings.
#[must_use]
pub fn codex_args(mode: PermissionMode, turn: CodexTurn) -> Vec<String> {
    match (mode, turn) {
        (PermissionMode::Default, CodexTurn::Fresh) => {
            vec!["-s".into(), "workspace-write".into()]
        }
        (PermissionMode::Default, CodexTurn::Resumed) => {
            vec!["-c".into(), "sandbox_mode=workspace-write".into()]
        }
        _ => Vec::new(),
    }
}

/// The first argument of a sealed role or variant that escapes its harness's
/// sandbox, as it is named in the refusal: a bypass flag, a sandbox wider
/// than `workspace-write`, an approval reviewer, or a non-empty
/// `excludedCommands` in an inline settings document.
#[must_use]
pub fn escape(args: &[String]) -> Option<String> {
    const FLAGS: [&str; 5] = [
        "--dangerously-bypass-approvals-and-sandbox",
        "--approve-for-me",
        "--dangerously-skip-permissions",
        "--allow-dangerously-skip-permissions",
        // Codex's live web search reaches a host past the sandbox's network.
        "--search",
    ];
    // Each names a directory the harness then treats as its own to write:
    // Claude Code's and Codex's extra working directories, and Codex's
    // working root, which `workspace-write` makes writable.
    const WIDENING: [&str; 3] = ["--add-dir", "--cd", "-C"];
    for (index, arg) in args.iter().enumerate() {
        let next = args.get(index + 1).map(String::as_str);
        if let Some(flag) = FLAGS.iter().find(|flag| arg == *flag) {
            return Some((*flag).to_string());
        }
        if let Some(flag) = WIDENING.iter().find(|flag| {
            arg == *flag
                || arg.starts_with(&format!("{flag}="))
                || (**flag == "-C" && arg.starts_with("-C") && arg.len() > 2)
        }) {
            return Some((*flag).to_string());
        }
        let sandbox = match arg.as_str() {
            "-s" | "--sandbox" => next,
            other => other
                .strip_prefix("--sandbox=")
                .or_else(|| other.strip_prefix("-s").filter(|rest| !rest.is_empty())),
        };
        if sandbox == Some("danger-full-access") {
            return Some(if arg.ends_with("danger-full-access") {
                arg.clone()
            } else {
                format!("{arg} danger-full-access")
            });
        }
        // Codex applies feature switches after every config override, so one
        // could turn off the hooks the guard runs through.
        if arg == "--enable" || arg == "--disable" {
            return Some(
                format!("{arg} {}", next.unwrap_or_default())
                    .trim_end()
                    .to_string(),
            );
        }
        if arg.starts_with("--enable=") || arg.starts_with("--disable=") {
            return Some(arg.clone());
        }
        let mode = match arg.as_str() {
            "--permission-mode" => next,
            other => other.strip_prefix("--permission-mode="),
        };
        if mode == Some("bypassPermissions") {
            return Some(if arg == "--permission-mode" {
                "--permission-mode bypassPermissions".into()
            } else {
                arg.clone()
            });
        }
        let config = match arg.as_str() {
            "-c" | "--config" => next,
            other => other
                .strip_prefix("--config=")
                .or_else(|| other.strip_prefix("-c").filter(|rest| !rest.is_empty())),
        };
        if let Some(escaping) = config.and_then(config_escape) {
            return Some(escaping);
        }
        if arg.contains("excludedCommands") && !excluded_commands_empty(arg) {
            return Some("excludedCommands".into());
        }
    }
    None
}

/// The Codex config tables a sealed turn's containment is made of: its
/// sandbox and approval, its Windows backend, the hooks its guard runs
/// through, its MCP servers and tools, and the profiles any of those could be
/// selected from.
const CODEX_SEALED_KEYS: [&str; 11] = [
    "sandbox_mode",
    "sandbox_workspace_write",
    "approval_policy",
    "approvals_reviewer",
    "features",
    "hooks",
    "mcp_servers",
    "tools",
    "profile",
    "profiles",
    "windows",
];

/// How a Codex `-c key=value` override escapes a sealed turn's sandbox, as the
/// refusal names it. Fail-closed: any override of a table the containment is
/// made of escapes, except the two values that keep it at least as narrow
/// (`sandbox_mode` `workspace-write` or `read-only`, `web_search` `disabled`).
fn config_escape(override_: &str) -> Option<String> {
    let (key, value) = override_.split_once('=')?;
    let key = key.trim();
    let value = unquoted(value);
    // A dotted key at any depth (`profiles.x.approvals_reviewer`) or quoted
    // segment is judged by every segment, so no spelling slips past.
    let segments = config_segments(key);
    if segments.contains(&"approvals_reviewer") {
        return Some("approvals_reviewer".into());
    }
    match segments.as_slice() {
        ["sandbox_mode"] if matches!(value, "workspace-write" | "read-only") => None,
        ["web_search"] if value == "disabled" => None,
        ["web_search"] => Some(format!("web_search={value}")),
        // Only the confined Windows backends: `unelevated` holds no network,
        // and any other `windows` setting could loosen the one chosen.
        ["windows", "sandbox"] if WindowsSandbox::named(value).is_some() => None,
        [root, ..] if CODEX_SEALED_KEYS.contains(root) => Some(format!("{key}={value}")),
        _ => None,
    }
}

/// A Codex `-c` override's key as its dotted segments, each unquoted.
fn config_segments(key: &str) -> Vec<&str> {
    key.trim()
        .split('.')
        .map(|segment| segment.trim().trim_matches(|c| c == '"' || c == '\''))
        .collect()
}

/// A Codex `-c` override's value with its surrounding quotes removed.
fn unquoted(value: &str) -> &str {
    value.trim().trim_matches(|c| c == '"' || c == '\'')
}

/// Whether an argument mentioning `excludedCommands` is an inline settings
/// document whose every `excludedCommands` is an empty list. Anything else —
/// text that is not JSON, or one non-empty list — names commands run outside
/// the sandbox.
fn excluded_commands_empty(arg: &str) -> bool {
    fn all_empty(value: &Value) -> bool {
        match value {
            Value::Object(fields) => fields.iter().all(|(key, field)| {
                if key == "excludedCommands" {
                    field.as_array().is_some_and(Vec::is_empty)
                } else {
                    all_empty(field)
                }
            }),
            Value::Array(items) => items.iter().all(all_empty),
            _ => true,
        }
    }
    serde_json::from_str::<Value>(arg).is_ok_and(|value| all_empty(&value))
}

/// Whether a finished Claude Code turn's output says its required sandbox
/// could not start: its `result` event's startup refusal, its stderr
/// refusal, or a command's `tool_result` carrying [`CLAUDE_SANDBOX_FAILED`]
/// or [`CLAUDE_SECCOMP_FAILED`], or a line opening with [`SEATBELT_FAILED`].
/// Only the harness's own reports count — the model's text quoting a marker
/// is never read as one.
#[must_use]
pub fn claude_sandbox_unavailable(stdout: &str, stderr: &str) -> bool {
    stderr.contains("sandbox required but unavailable")
        || json_events(stdout).any(|event| {
            event.get("startup_failure_reason").and_then(Value::as_str)
                == Some(CLAUDE_SANDBOX_UNAVAILABLE)
                || (event.get("type").and_then(Value::as_str) == Some("user")
                    && event
                        .pointer("/message/content")
                        .and_then(Value::as_array)
                        .into_iter()
                        .flatten()
                        .filter(|block| {
                            block.get("type").and_then(Value::as_str) == Some("tool_result")
                        })
                        .any(|block| {
                            let text = text_of(block.get("content"));
                            text.contains(CLAUDE_SANDBOX_FAILED)
                                || text.contains(CLAUDE_SECCOMP_FAILED)
                                || seatbelt_refused(&text)
                        }))
        })
}

/// Whether a finished Codex turn's output says its sandbox could not start:
/// a marker of [`CODEX_SANDBOX_UNAVAILABLE`], [`CODEX_SEATBELT_UNAVAILABLE`]
/// or [`CODEX_WINDOWS_SANDBOX_UNAVAILABLE`] on its stderr, in an `error` or `turn.failed` event, or in a command
/// item's output, or a command's output line opening with
/// [`SEATBELT_FAILED`]. An agent message quoting one is not a report.
#[must_use]
pub fn codex_sandbox_unavailable(stdout: &str, stderr: &str) -> bool {
    let reported = |text: &str| {
        CODEX_SANDBOX_UNAVAILABLE
            .iter()
            .chain(&CODEX_SEATBELT_UNAVAILABLE)
            .chain(&CODEX_WINDOWS_SANDBOX_UNAVAILABLE)
            .any(|marker| text.contains(marker))
    };
    reported(stderr)
        || json_events(stdout).any(|event| match event.get("type").and_then(Value::as_str) {
            Some("error" | "turn.failed") => reported(&event.to_string()),
            Some("item.started" | "item.updated" | "item.completed") => {
                let item = &event["item"];
                let output = text_of(item.get("aggregated_output"));
                item.get("type").and_then(Value::as_str) == Some("command_execution")
                    && (reported(&output) || seatbelt_refused(&output))
            }
            _ => false,
        })
}

/// Whether a line of a command's output opens with macOS `sandbox-exec`'s
/// own refusal, [`SEATBELT_FAILED`].
fn seatbelt_refused(output: &str) -> bool {
    output
        .lines()
        .any(|line| line.trim_start().starts_with(SEATBELT_FAILED))
}

fn json_events(stdout: &str) -> impl Iterator<Item = Value> + '_ {
    stdout
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
}

/// The text a tool result or output field carries: a string, or the `text`
/// of each block of a list.
fn text_of(content: Option<&Value>) -> String {
    match content {
        Some(Value::String(text)) => text.clone(),
        Some(Value::Array(blocks)) => blocks
            .iter()
            .filter_map(|block| block.get("text").and_then(Value::as_str))
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    }
}

/// The command language a sealed turn's shell commands are read in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommandShell {
    /// A POSIX shell, as Codex runs commands on Linux and macOS.
    Posix,
    /// Native Windows, where any of PowerShell, `cmd` and a POSIX shell may
    /// read a command's text, and the guard is not told which: a command is
    /// read in a grammar all three read the same way.
    ///
    /// Codex 0.172.0 runs every command through `exec_command`, whose
    /// optional `shell` argument the model sets
    /// (`core/src/tools/handlers/shell_spec.rs` `create_exec_command_tool`;
    /// `unified_exec.rs` `get_command` resolves it through
    /// `get_shell_by_model_provided_path`, which finds `bash`, `sh` or `zsh`
    /// on `PATH`), while the `PreToolUse` input carries the command alone
    /// (`unified_exec/exec_command.rs` `pre_tool_use_payload`:
    /// `{"command": args.cmd}`). Without one, the session shell is
    /// PowerShell, else `cmd` (`shell-command/src/shell_detect.rs`
    /// `default_user_shell_from_path`), and no configuration key selects
    /// another. So an unquoted `\`, which a POSIX shell removes, is refused
    /// rather than read as a separator.
    Windows,
}

impl CommandShell {
    /// The language commands are read in on this build: [`CommandShell::Windows`]
    /// on Windows, [`CommandShell::Posix`] elsewhere. A compile-time fact
    /// about the build, never a probe.
    pub const HOST: CommandShell = if cfg!(windows) {
        CommandShell::Windows
    } else {
        CommandShell::Posix
    };
}

/// Whether every simple command of the shell `command` runs an executable a
/// rule of `rules` grants, by the grant's exact-path matching, read in this
/// build's [`CommandShell::HOST`] language ([`shell_command_granted_in`]).
#[must_use]
pub fn shell_command_granted(command: &str, rules: &[ResolvedRule]) -> bool {
    shell_command_granted_in(CommandShell::HOST, command, rules)
}

/// Whether every simple command of `command`, read as `shell` reads it, runs
/// an executable a rule of `rules` grants.
///
/// [`CommandShell::Posix`]: commands joined by `|`, `||`, `&&`, `;`, `&` or a
/// newline are each checked; a command is granted when its first word is
/// exactly a granted path, with no further word unless its rule takes
/// arguments (`Bash(<abs>:*)`), and every word is literal text. Anything else
/// is denied, whatever the executable: any word carrying a parameter,
/// command, arithmetic or process expansion (`$X`, `${X@P}`, `$(…)`, a
/// backquote, `<(…)`), an unquoted pattern, tilde or brace (`*`, `?`, `[…]`,
/// `~`, `{a,b}`), a redirection (`<`, `>`), a subshell or group, `eval`, a
/// shell given an option or no script (`sh -c`, `bash -s`), an assignment in
/// command position, or an unclosed quote.
///
/// [`CommandShell::Windows`]: the same, with a granted path matched in any
/// letter case and with `\` and `/` alike (`'C:\Tools\x'` is
/// `c:/tools/x`), PowerShell's call operator `&` allowed before a literal
/// executable, and anything PowerShell, `cmd` or a POSIX shell would read as
/// more than literal words, or read another way than the others, denied: an
/// unquoted backslash (a POSIX shell's escape, so `C:/x\y` is a different
/// path there; spell a path with `/`, or quote it after `&`), a variable or
/// substitution in any spelling (`$`, `%`, `!`, a backquote), a script block, subexpression, splat, array, type
/// or redirection (`{`, `(`, `@`, `,`, `[`, `<`, `>`), `cmd`'s escape `^`, a
/// typographic quote PowerShell reads as a quote, `cmd`'s and PowerShell's
/// string runners (`cmd`, `powershell`, `pwsh`, `Invoke-Expression`, `iex`),
/// inside a quoted word any character `cmd` would act on there, and a quoted
/// segment doubled or joined to another (`''`, `'a'"b"`) or to the text of
/// the executable's word.
#[must_use]
pub fn shell_command_granted_in(
    shell: CommandShell,
    command: &str,
    rules: &[ResolvedRule],
) -> bool {
    let commands = match shell {
        CommandShell::Posix => simple_commands(command),
        CommandShell::Windows => windows_commands(command),
    };
    let Some(commands) = commands else {
        return false;
    };
    let same = |granted: &str, typed: &str| match shell {
        CommandShell::Posix => granted == typed,
        CommandShell::Windows => windows_path_key(granted) == windows_path_key(typed),
    };
    !commands.is_empty()
        && commands.iter().all(|words| {
            let Some((first, rest)) = words.split_first() else {
                return false;
            };
            let runner = match shell {
                CommandShell::Posix => is_string_runner(first, rest),
                CommandShell::Windows => {
                    is_windows_string_runner(first) || is_string_runner(&windows_stem(first), rest)
                }
            };
            if first.contains('=') || runner {
                return false;
            }
            rules.iter().any(|rule| match rule.kind() {
                RuleKind::Executable { path, arguments } => {
                    same(path.as_str(), first) && (rest.is_empty() || *arguments == Arguments::Any)
                }
                RuleKind::Other { .. } => false,
            })
        })
}

/// A Windows path as the filesystem compares it: in any letter case, with
/// `\` and `/` alike.
fn windows_path_key(path: &str) -> String {
    path.to_lowercase().replace('\\', "/")
}

/// Whether `program` is one of Windows' own string runners, by its file name
/// in any case and with or without an extension: `cmd` (`/c`, `/k`),
/// PowerShell (`-Command`, `-EncodedCommand`, or a positional command) and
/// PowerShell's `Invoke-Expression`. Each runs text the guard cannot read as
/// the commands it is.
fn is_windows_string_runner(program: &str) -> bool {
    ["cmd", "powershell", "pwsh", "invoke-expression", "iex"]
        .contains(&windows_stem(program).as_str())
}

/// A Windows program's file name in lower case, without the executable
/// extension Windows would add (`C:\\Git\\bin\\Bash.EXE` is `bash`).
fn windows_stem(program: &str) -> String {
    let name = program
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(program)
        .to_lowercase();
    match name.rsplit_once('.') {
        Some((stem, extension)) if ["exe", "com", "bat", "cmd"].contains(&extension) => {
            stem.to_string()
        }
        _ => name,
    }
}

/// A typographic quote, which PowerShell reads as the quote it resembles.
fn typographic_quote(c: char) -> bool {
    ('\u{2018}'..='\u{201e}').contains(&c)
}

/// `command` split into simple commands of literal words, read in the
/// grammar [`CommandShell::Windows`] states, or `None` for anything else.
fn windows_commands(command: &str) -> Option<Vec<Vec<String>>> {
    let mut commands: Vec<Vec<String>> = vec![Vec::new()];
    let mut word: Option<String> = None;
    let mut called = false;
    let mut chars = command.chars().peekable();
    let finish = |word: &mut Option<String>, commands: &mut Vec<Vec<String>>| {
        if let Some(done) = word.take() {
            commands.last_mut().expect("one command").push(done);
        }
    };
    // What `cmd` acts on even inside quotes, and so what no quoted word may
    // hold: its variables and escape, its operators, and the other quote.
    let cmd_active = |c: char| "%!^&|<>".contains(c) || c.is_control() || typographic_quote(c);
    while let Some(c) = chars.next() {
        match c {
            '$' | '`' | '%' | '!' | '^' | '@' | ',' | '(' | ')' | '{' | '}' | '[' | ']' | '<'
            | '>' | '*' | '?' => return None,
            // A `~` is read only where it follows a letter or digit inside a
            // word, as in an 8.3 short name (`RUNNER~1`): a leading one is
            // PowerShell's home, and one after `=` or `:` a POSIX shell's.
            '~' if !word
                .as_deref()
                .and_then(|w| w.chars().last())
                .is_some_and(char::is_alphanumeric) =>
            {
                return None;
            }
            c if typographic_quote(c) => return None,
            // A quoted segment is read alike only standing alone: `''` is
            // PowerShell's escaped quote but a POSIX shell's empty
            // concatenation (`'a''b'` is `a'b` to one and `ab` to the
            // other), and the shells join a quoted segment to the text
            // around it differently, which matters in the executable's word.
            '\'' | '"' if word.is_some() && commands.last().is_some_and(Vec::is_empty) => {
                return None;
            }
            '\'' => {
                let current = word.get_or_insert_with(String::new);
                loop {
                    match chars.next()? {
                        '\'' => break,
                        '"' => return None,
                        c if cmd_active(c) => return None,
                        other => current.push(other),
                    }
                }
                if quoted_segment_joins(chars.peek().copied(), commands.last()) {
                    return None;
                }
            }
            '"' => {
                let current = word.get_or_insert_with(String::new);
                loop {
                    match chars.next()? {
                        '"' => break,
                        // A POSIX shell's escapes inside double quotes.
                        '\\' if matches!(chars.peek(), Some('"' | '\\' | '$' | '`' | '\n')) => {
                            return None;
                        }
                        '$' | '`' => return None,
                        c if cmd_active(c) => return None,
                        other => current.push(other),
                    }
                }
                if quoted_segment_joins(chars.peek().copied(), commands.last()) {
                    return None;
                }
            }
            // PowerShell's call operator, once, before a command's first word.
            '&' if word.is_none()
                && commands.last().is_some_and(Vec::is_empty)
                && chars.peek() != Some(&'&')
                && !called =>
            {
                called = true;
            }
            '|' | '&' | ';' | '\n' => {
                finish(&mut word, &mut commands);
                if matches!(c, '|' | '&') && chars.peek() == Some(&c) {
                    chars.next();
                }
                called = false;
                commands.push(Vec::new());
            }
            ' ' | '\t' => finish(&mut word, &mut commands),
            // A POSIX shell's escape, which PowerShell and `cmd` keep: the
            // word would name another path in one of them.
            '\\' => return None,
            c if c.is_whitespace() || c.is_control() => return None,
            other => word.get_or_insert_with(String::new).push(other),
        }
    }
    finish(&mut word, &mut commands);
    if commands.last().is_some_and(Vec::is_empty) {
        commands.pop();
    }
    if commands.iter().any(Vec::is_empty) {
        return None;
    }
    Some(commands)
}

/// Whether the character after a closing quote (`next`) joins that quoted
/// segment to more of its word in a way the shells read apart: another
/// quote anywhere (`''`, `""`, `'a'"b"`), or any text in the executable's
/// word (`command` still empty).
fn quoted_segment_joins(next: Option<char>, command: Option<&Vec<String>>) -> bool {
    let ends = |c: char| matches!(c, ' ' | '\t' | '\n' | ';' | '|' | '&');
    match next {
        None => false,
        Some('\'' | '"') => true,
        Some(c) => !ends(c) && command.is_some_and(Vec::is_empty),
    }
}

/// `eval`, or a shell given anything but a literal script to run: text the
/// guard cannot read as the commands it runs. A shell runs only as `<shell>
/// <script> [args]`, its first word a literal operand; an option (`-c`, `-s`,
/// `-o`, a long one) could make it read a command string or its standard
/// input, and no operand at all reads standard input.
fn is_string_runner(program: &str, rest: &[String]) -> bool {
    let name = program.rsplit('/').next().unwrap_or(program);
    name == "eval"
        || (["sh", "bash", "dash", "zsh", "ksh"].contains(&name)
            && rest
                .first()
                .is_none_or(|script| script.starts_with(['-', '+'])))
}

/// `command` split into simple commands of literal words after quote
/// removal, or `None` for text holding anything but literal words and the
/// operators that join commands.
fn simple_commands(command: &str) -> Option<Vec<Vec<String>>> {
    let mut commands = vec![Vec::new()];
    let mut word: Option<String> = None;
    let mut chars = command.chars().peekable();
    let finish = |word: &mut Option<String>, commands: &mut Vec<Vec<String>>| {
        if let Some(done) = word.take() {
            commands.last_mut().expect("one command").push(done);
        }
    };
    while let Some(c) = chars.next() {
        match c {
            // Every expansion, substitution and redirection; unquoted, a
            // pattern (`*`, `?`, `[`), a tilde, or a brace or parenthesis
            // (brace expansion, an extended glob, a subshell or group) is
            // one too, whatever word it is in.
            '`' | '$' | '<' | '>' | '*' | '?' | '[' | ']' | '~' | '(' | ')' | '{' | '}' => {
                return None;
            }
            '\'' => {
                let current = word.get_or_insert_with(String::new);
                loop {
                    match chars.next()? {
                        '\'' => break,
                        other => current.push(other),
                    }
                }
            }
            '"' => {
                let current = word.get_or_insert_with(String::new);
                loop {
                    match chars.next()? {
                        '"' => break,
                        '`' | '$' => return None,
                        // Inside double quotes a backslash escapes only `$`,
                        // a backquote, `"`, a backslash and a newline; before
                        // anything else it is itself part of the word.
                        '\\' => match chars.next()? {
                            escaped @ ('$' | '`' | '"' | '\\') => current.push(escaped),
                            '\n' => {}
                            other => {
                                current.push('\\');
                                current.push(other);
                            }
                        },
                        other => current.push(other),
                    }
                }
            }
            '\\' => {
                let escaped = chars.next()?;
                if escaped != '\n' {
                    word.get_or_insert_with(String::new).push(escaped);
                }
            }
            '|' | '&' | ';' | '\n' => {
                finish(&mut word, &mut commands);
                if matches!(chars.peek(), Some(next) if *next == c && c != '\n') {
                    chars.next();
                }
                commands.push(Vec::new());
            }
            ' ' | '\t' => finish(&mut word, &mut commands),
            // The shell splits words on a space or tab alone: any other
            // unquoted whitespace or control character (a carriage return, a
            // no-break space) stays inside the word it names, so it is refused
            // rather than read as a split the shell would not make.
            c if c.is_whitespace() || c.is_control() => return None,
            other => word.get_or_insert_with(String::new).push(other),
        }
    }
    finish(&mut word, &mut commands);
    // A trailing `;` or `&` leaves an empty command; an empty one between
    // two operators is a syntax error the shell refuses anyway.
    if commands.last().is_some_and(Vec::is_empty) {
        commands.pop();
    }
    if commands.iter().any(Vec::is_empty) {
        return None;
    }
    Some(commands)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ident(id: &str) -> crate::domain::harness::HarnessIdentity {
        id.parse().unwrap()
    }
    use crate::domain::grant::resolve;
    use crate::domain::mode::PermissionMode;

    /// `text` with each `/opt/` and `/bin/` path made absolute on this
    /// platform, so the rules resolve as executables wherever the test runs.
    fn host(text: &str) -> String {
        if cfg!(windows) {
            text.replace("/opt/", "C:/opt/").replace("/bin/", "C:/bin/")
        } else {
            text.to_string()
        }
    }

    fn rules(rules: &[&str]) -> Vec<ResolvedRule> {
        let rules = resolve(
            &rules.iter().map(|rule| host(rule)).collect::<Vec<_>>(),
            PermissionMode::Default,
            &|_| None,
        )
        .unwrap()
        .rules()
        .to_vec();
        assert!(rules.iter().all(|rule| rule.executable().is_some()));
        rules
    }

    fn granted(command: &str, rules: &[ResolvedRule]) -> bool {
        shell_command_granted(&host(command), rules)
    }

    #[test]
    fn granted_executables_pass_alone_and_joined_by_operators() {
        let granted_rules = rules(&["Bash(/opt/canary:*)", "Bash(/bin/true)", "Bash(/bin/sh:*)"]);
        for command in [
            "/bin/sh script.sh -c",
            "/opt/canary",
            "/opt/canary --flag 'quoted $arg' x=1",
            "/opt/canary | /opt/canary",
            "/opt/canary && /opt/canary; /opt/canary || /bin/true",
            "/opt/canary &",
            "/opt/canary a\n/opt/canary b",
            // Escapes the shell itself removes, in and out of double quotes.
            "\"/opt/canary\" \"a \\\"quoted\\\" \\$word\" c\\ d",
            "/opt/ca\\\nnary",
            // Pattern, tilde and brace characters the shell takes literally.
            "/opt/canary '*.sh' \"~\" \\? '[a]' \"{b,c}\"",
        ] {
            // POSIX grammar on every host: the Windows shell's own is proven
            // by the `windows_granted` cases.
            assert!(
                shell_command_granted_in(CommandShell::Posix, &host(command), &granted_rules),
                "{command}"
            );
        }
    }

    #[test]
    fn anything_not_read_as_literal_granted_commands_is_denied() {
        let granted_rules = rules(&["Bash(/opt/canary:*)", "Bash(/bin/true)", "Bash(/bin/sh:*)"]);
        for command in [
            "",
            "curl http://127.0.0.1:1",
            "/opt/canary | curl http://127.0.0.1:1",
            "$(curl http://127.0.0.1:1)",
            // Any expansion or substitution in any word, whatever the
            // executable: even one whose value is only text.
            "/opt/canary \"$(curl x)\"",
            "/opt/canary `curl x`",
            "/opt/canary \"`curl x`\"",
            "/opt/canary <(curl x)",
            "/opt/canary \"${X@P}\"",
            // Pathname, tilde and brace expansion of an unquoted word.
            "/opt/canary *",
            "/opt/canary /tmp/*.sh",
            "/bin/sh /tmp/*.sh",
            "/bin/sh /tmp/scrip?.sh",
            "/opt/canary [ab]",
            "/opt/canary ~",
            "/opt/canary ~root/a",
            "/opt/canary x=~/a",
            "/opt/canary a{b,c}",
            "/opt/canary @(a|b)",
            "/opt/canary ${X@P}",
            "/opt/canary ${!X}",
            "/opt/canary $[X]",
            "/opt/canary $((1 + 1))",
            "/opt/canary $HOME",
            "/opt/canary \"$HOME\"",
            "/opt/canary \"${HOME}/a\"",
            "/opt/canary a$",
            "/opt/canary $\\\n(curl x)",
            // Any redirection.
            "/opt/canary > out.txt",
            "/opt/canary 2>&1",
            "/opt/canary < in.txt",
            "/opt/canary >(curl x)",
            "eval /opt/canary",
            "sh -c '/opt/canary'",
            "/bin/bash -lc /opt/canary",
            "/bin/true arg",
            // A granted shell runs a literal script and nothing else: an
            // option or no operand reads a string or standard input.
            "/bin/sh -c 'curl x'",
            "/bin/sh -s",
            "/bin/sh +e script.sh",
            "/bin/sh",
            "/opt/canary | /bin/sh",
            // The shell keeps a backslash before an ordinary character in
            // double quotes, so this names another executable.
            "\"/opt/can\\ary\"",
            "$X",
            "\"$X\" arg",
            "X=1 /opt/canary",
            "( /opt/canary )",
            "{ /opt/canary; }",
            "/opt/canary 'unclosed",
            "/opt/canary \"unclosed",
            "/opt/canary && && /opt/canary",
            "canary",
            // Whitespace the shell keeps inside a word: each names another
            // executable than the granted one.
            "/opt/canary\u{a0}suffix",
            "/opt/canary\rsuffix",
            "/opt/canary\u{b}suffix",
            "/opt/canary\u{2003}x",
        ] {
            assert!(!granted(command, &granted_rules), "{command}");
        }
    }

    #[test]
    fn every_listed_escape_is_named() {
        let cases: [(&[&str], &str); 24] = [
            (
                &["--permission-mode=bypassPermissions"],
                "--permission-mode=bypassPermissions",
            ),
            (
                &["-c", "sandbox_workspace_write.network_access=true"],
                "sandbox_workspace_write.network_access=true",
            ),
            (
                &["-c", "sandbox_workspace_write.writable_roots=[\"/\"]"],
                "sandbox_workspace_write.writable_roots=[\"/\"]",
            ),
            (&["--config=features.hooks=false"], "features.hooks=false"),
            (&["--disable", "hooks"], "--disable hooks"),
            (&["--add-dir", "/elsewhere"], "--add-dir"),
            (&["--add-dir=/elsewhere"], "--add-dir"),
            (&["-C", "/elsewhere"], "-C"),
            (&["--cd=/elsewhere"], "--cd"),
            (
                &["--enable=web_search_request"],
                "--enable=web_search_request",
            ),
            (
                &["-c", "approval_policy=on-request"],
                "approval_policy=on-request",
            ),
            (
                &["-c", "profiles.x.approvals_reviewer=auto"],
                "approvals_reviewer",
            ),
            (
                &["-c", "mcp_servers.x.command=\"/bin/x\""],
                "mcp_servers.x.command=/bin/x",
            ),
            (&["--search"], "--search"),
            (&["-c", "web_search=\"live\""], "web_search=live"),
            (
                &["--dangerously-bypass-approvals-and-sandbox"],
                "--dangerously-bypass-approvals-and-sandbox",
            ),
            (&["-s", "danger-full-access"], "-s danger-full-access"),
            (
                &["--sandbox=danger-full-access"],
                "--sandbox=danger-full-access",
            ),
            (&["--approve-for-me"], "--approve-for-me"),
            (&["-c", "approvals_reviewer=auto"], "approvals_reviewer"),
            (
                &["-c", "sandbox_mode=\"danger-full-access\""],
                "sandbox_mode=danger-full-access",
            ),
            (
                &["--settings", r#"{"sandbox":{"excludedCommands":["git"]}}"#],
                "excludedCommands",
            ),
            (
                &["--permission-mode", "bypassPermissions"],
                "--permission-mode bypassPermissions",
            ),
            (
                &["--dangerously-skip-permissions"],
                "--dangerously-skip-permissions",
            ),
        ];
        for (args, named) in cases {
            let args: Vec<String> = args.iter().map(|arg| (*arg).to_string()).collect();
            assert_eq!(escape(&args).as_deref(), Some(named), "{args:?}");
        }
        let fine: Vec<String> = [
            "-c",
            "model_reasoning_effort=high",
            "--settings",
            r#"{"sandbox":{"excludedCommands":[]}}"#,
            "-s",
            "workspace-write",
            "-c",
            "web_search=disabled",
            "-c",
            "sandbox_mode=read-only",
            "--permission-mode",
            "dontAsk",
        ]
        .iter()
        .map(|arg| (*arg).to_string())
        .collect();
        assert_eq!(escape(&fine), None);
    }

    #[test]
    fn only_a_parsed_current_release_is_supported() {
        assert!(!claude_version_supported("2.1.313 (Claude Code)"));
        assert!(!claude_version_supported("1.9.999"));
        assert!(claude_version_supported("2.1.314 (Claude Code)"));
        assert!(claude_version_supported("2.2.0"));
        assert!(!claude_version_supported("{\"result\":\"mock ok\"}"));
        assert!(!claude_version_supported(""));
    }

    #[test]
    fn unavailable_sandboxes_are_read_from_each_harness_output() {
        let refused =
            r#"{"type":"result","startup_failure_reason":"sandbox_required_unavailable"}"#;
        assert!(claude_sandbox_unavailable(refused, ""));
        assert!(!claude_sandbox_unavailable(r#"{"type":"result"}"#, ""));
        let tool_result = r#"{"type":"user","message":{"content":[{"type":"tool_result","content":"Sandbox is required but failed to initialize: Failed to create bridge sockets after 5 attempts."}]}}"#;
        assert!(claude_sandbox_unavailable(tool_result, ""));
        let seccomp = r#"{"type":"user","message":{"content":[{"type":"tool_result","is_error":true,"content":"Exit code 1\napply-seccomp: write /proc/self/setgroups (nested userns is capability-restricted; caller must provide CAP_SYS_ADMIN): Permission denied"}]}}"#;
        assert!(claude_sandbox_unavailable(seccomp, ""));
        assert!(codex_sandbox_unavailable(
            "",
            "error: failed to verify Linux sandbox capabilities: bwrap"
        ));
        assert!(!codex_sandbox_unavailable("sandbox denied the write", ""));
        let command = r#"{"type":"item.completed","item":{"type":"command_execution","aggregated_output":"failed to prepare process sandbox: bwrap"}}"#;
        assert!(codex_sandbox_unavailable(command, ""));
        let failed = r#"{"type":"turn.failed","error":{"message":"failed to start fs sandbox helper runtime"}}"#;
        assert!(codex_sandbox_unavailable(failed, ""));
        // macOS: Seatbelt's own refusal in a command's result, and Codex's
        // darwin preparation error.
        let seatbelt = r#"{"type":"user","message":{"content":[{"type":"tool_result","is_error":true,"content":"Exit code 71\nsandbox-exec: sandbox_apply: Operation not permitted"}]}}"#;
        assert!(claude_sandbox_unavailable(seatbelt, ""));
        let nested = r#"{"type":"item.completed","item":{"type":"command_execution","aggregated_output":"sandbox-exec: sandbox_apply: Operation not permitted\n"}}"#;
        assert!(codex_sandbox_unavailable(nested, ""));
        assert!(codex_sandbox_unavailable(
            "",
            "error: failed to prepare Seatbelt sandbox: profile"
        ));
        // Only a line `sandbox-exec` opened is its refusal: a command that
        // printed the words mid-line ran.
        let mentioned = r#"{"type":"item.completed","item":{"type":"command_execution","aggregated_output":"grep found sandbox-exec: in notes"}}"#;
        assert!(!codex_sandbox_unavailable(mentioned, ""));
    }

    #[test]
    fn a_refused_seatbelt_probe_is_named_by_its_refusal_line() {
        let refused = "sandbox-exec: sandbox_apply: Operation not permitted\n";
        assert_eq!(
            seatbelt_probe_refusal(false, refused).as_deref(),
            Some("sandbox-exec: sandbox_apply: Operation not permitted")
        );
        assert_eq!(seatbelt_probe_refusal(true, refused), None);
        assert_eq!(seatbelt_probe_refusal(false, "true: killed\n"), None);
    }

    /// The model's own text quoting a marker is not the harness reporting
    /// it: a turn whose answer mentions the failure still ran.
    #[test]
    fn a_model_quoting_a_sandbox_marker_is_not_a_sandbox_failure() {
        let quoted = r#"{"type":"assistant","message":{"content":[{"type":"text","text":"Sandbox is required but failed to initialize means sandbox_required_unavailable"}]}}"#;
        let result = r#"{"type":"result","result":"Sandbox is required but failed to initialize"}"#;
        assert!(!claude_sandbox_unavailable(
            &format!("{quoted}\n{result}"),
            ""
        ));
        assert!(!claude_sandbox_unavailable(
            "Sandbox is required but failed to initialize",
            ""
        ));
        let listed = r#"{"type":"user","message":{"content":[{"type":"tool_result","content":[{"type":"text","text":"Sandbox is required but failed to initialize"}]}]}}"#;
        assert!(claude_sandbox_unavailable(listed, ""));
        let message = r#"{"type":"item.completed","item":{"type":"agent_message","text":"failed to prepare process sandbox"}}"#;
        assert!(!codex_sandbox_unavailable(message, ""));
        assert!(!codex_sandbox_unavailable(
            "failed to prepare process sandbox",
            ""
        ));
    }

    /// Each platform's socket refused one byte past its budget, named with
    /// its masked path, length and limit, and fitting exactly at it.
    #[test]
    fn a_sandbox_socket_past_its_platform_budget_is_named_with_its_length_and_limit() {
        let tmp =
            |root: &str| std::path::PathBuf::from(format!("{root}/live/{}/tmp", "a".repeat(16)));
        let shown = std::path::Path::new("/SHOWN");
        for (socket, root_budget) in [(CLAUDE_LINUX_SOCKET, 47), (CLAUDE_MACOS_SOCKET, 56)] {
            assert_eq!(max_root(socket), root_budget, "{socket:?}");
            let fits = format!("/{}", "r".repeat(root_budget - 1));
            assert_eq!(
                sandbox_socket_too_long(socket, &tmp(&fits), shown),
                None,
                "{socket:?}"
            );
            let deep = format!("/{}", "r".repeat(root_budget));
            let refusal = sandbox_socket_too_long(socket, &tmp(&deep), shown).unwrap();
            let named = format!(
                "`{}`, {} bytes",
                shown.join(socket.name).display(),
                socket.limit + 1
            );
            assert!(refusal.contains(&named), "{refusal}");
            assert!(
                refusal.contains(&format!("{}-byte unix-socket address limit", socket.limit)),
                "{refusal}"
            );
            assert!(
                refusal.contains(&format!("at most {root_budget} bytes")),
                "{refusal}"
            );
        }
        assert_eq!(CLAUDE_MACOS_SOCKET.name, "srt-mux-XXXXX-X.sock");
        assert!(CLAUDE_LINUX_SOCKET.name.starts_with("claude-http-"));
    }

    /// The budgets restate the platform's own `sun_path`
    /// ([`crate::domain::control::SOCKET_ADDRESS_MAX`]) where this build runs.
    #[test]
    fn this_platforms_sandbox_socket_uses_its_sun_path_budget() {
        match claude_sandbox_socket() {
            Some(socket) => {
                assert_eq!(socket.limit, crate::domain::control::SOCKET_ADDRESS_MAX);
                assert_eq!(
                    Some(socket),
                    if cfg!(target_os = "macos") {
                        Some(CLAUDE_MACOS_SOCKET)
                    } else {
                        Some(CLAUDE_LINUX_SOCKET)
                    }
                );
            }
            None => assert!(!cfg!(any(target_os = "linux", target_os = "macos"))),
        }
    }

    #[test]
    fn codex_settings_parse_as_the_documented_toml() {
        // A path holding a quote and a DEL, which JSON string escaping
        // would leave raw and TOML refuses, is still one string value.
        let config: toml::Table = codex_config("/r/live/a \"b\"\u{7f}").parse().unwrap();
        assert_eq!(config["sandbox_mode"].as_str(), Some("workspace-write"));
        assert_eq!(config["approval_policy"].as_str(), Some("never"));
        assert_eq!(config["web_search"].as_str(), Some("disabled"));
        let write = config["sandbox_workspace_write"].as_table().unwrap();
        assert_eq!(
            write["writable_roots"].as_array().unwrap()[0].as_str(),
            Some("/r/live/a \"b\"\u{7f}")
        );
        assert_eq!(write["network_access"].as_bool(), Some(false));
        assert_eq!(write["exclude_slash_tmp"].as_bool(), Some(true));
        assert_eq!(write["exclude_tmpdir_env_var"].as_bool(), Some(true));
        // Merged into a home whose own file ends in a table, the settings
        // stay top-level and the table keeps its own keys.
        let mut home: toml::Table = "forced_login_method = \"api\"\n[analytics]\nenabled = false\n"
            .parse()
            .unwrap();
        apply_codex_config(&mut home, "/r/live/a");
        let home: toml::Table = home.to_string().parse().unwrap();
        assert_eq!(home["sandbox_mode"].as_str(), Some("workspace-write"));
        assert_eq!(home["analytics"]["enabled"].as_bool(), Some(false));
        assert!(home["analytics"].get("sandbox_mode").is_none());
        assert_eq!(home["features"]["hooks"].as_bool(), Some(true));
        assert_eq!(
            codex_args(PermissionMode::Default, CodexTurn::Fresh),
            ["-s", "workspace-write"]
        );
        assert_eq!(
            codex_args(PermissionMode::Default, CodexTurn::Resumed),
            ["-c", "sandbox_mode=workspace-write"]
        );
        assert!(codex_args(PermissionMode::ReadOnly, CodexTurn::Resumed).is_empty());
    }

    fn windows_rules(rules: &[&str]) -> Vec<ResolvedRule> {
        let rules = resolve(
            &rules
                .iter()
                .map(|rule| (*rule).to_string())
                .collect::<Vec<_>>(),
            PermissionMode::Default,
            &|_| None,
        )
        .unwrap()
        .rules()
        .to_vec();
        rules
    }

    /// The Windows grammar is pure text, so it is read the same on every
    /// build; its rules are spelled as Windows absolute paths only where the
    /// host's own `Path::is_absolute` would accept them.
    fn windows_granted(command: &str) -> bool {
        let rules = if cfg!(windows) {
            windows_rules(&["Bash(C:/Tools/canary.exe:*)", "Bash(C:/Tools/bare.exe)"])
        } else {
            windows_rules(&["Bash(/Tools/canary.exe:*)", "Bash(/Tools/bare.exe)"])
        };
        let command = if cfg!(windows) {
            command.to_string()
        } else {
            command
                .replace("C:\\", "\\")
                .replace("C:/", "/")
                .replace("c:\\", "\\")
                .replace("c:/", "/")
        };
        shell_command_granted_in(CommandShell::Windows, &command, &rules)
    }

    #[test]
    fn a_windows_command_runs_a_granted_path_in_any_case_and_separator() {
        for command in [
            "C:/Tools/canary.exe",
            "C:/Tools/canary.exe one",
            "c:/tools/CANARY.EXE one",
            "C:/Tools/canary.exe 'quoted arg' \"double (x86) arg\"",
            "& 'C:\\Tools\\canary.exe' one",
            "& \"C:\\Tools\\canary.exe\" one",
            "& 'c:\\tools/CANARY.EXE' one",
            "C:/Tools/canary.exe a; C:/Tools/canary.exe b",
            "C:/Tools/canary.exe a && C:/Tools/canary.exe b || C:/Tools/bare.exe",
            "C:/Tools/canary.exe a | C:/Tools/canary.exe b",
            "C:/Tools/canary.exe 'it s'",
            "C:/Tools/canary.exe -n:'x y'",
            "C:/Tools/canary.exe 'C:\\data\\in.txt' \"C:\\data\\out.txt\"",
            "C:/Tools/canary.exe a\nC:/Tools/canary.exe b",
            "C:/Tools/canary.exe --flag=x -n:y #comment",
        ] {
            assert!(windows_granted(command), "{command}");
        }
    }

    /// `''` inside single quotes is PowerShell's escaped quote and a POSIX
    /// shell's concatenation, so `'C:/Tools/a''b.cmd'` is `a'b.cmd` to one and
    /// its twin `ab.cmd` to the other: the parser reads no word from it, nor
    /// from any quoted segment joined to another or to the executable's text,
    /// while a path quoted once reads as itself. (A grant cannot name `a'b.cmd`
    /// either: `ExecutablePath` refuses a quote, so that rule grants nothing.)
    #[test]
    fn a_doubled_or_joined_quote_reading_another_executable_is_denied() {
        let words = |command: &str| windows_commands(command);
        assert_eq!(
            words("& \"C:/Tools/a'b.cmd\" 'arg one' \"arg two\""),
            Some(vec![vec![
                "C:/Tools/a'b.cmd".to_string(),
                "arg one".to_string(),
                "arg two".to_string()
            ]])
        );
        assert_eq!(
            words("& 'C:\\Tools\\ab.cmd' -n:'x y'"),
            Some(vec![vec![
                "C:\\Tools\\ab.cmd".to_string(),
                "-n:x y".to_string()
            ]])
        );
        for command in [
            "& 'C:/Tools/a''b.cmd' x",
            "'C:/Tools/a''b.cmd'",
            "& 'C:/Tools/a'\"'b.cmd\"",
            "& \"C:/Tools/a\"\"'b.cmd\"",
            "& 'C:/Tools/a'b.cmd",
            "C:/Tools/a'b'.cmd",
            "C:/Tools/'a'b.cmd",
            "C:/Tools/ab.cmd 'it''s'",
        ] {
            assert_eq!(words(command), None, "{command}");
        }

        let prefix = if cfg!(windows) { "C:" } else { "" };
        let twin = windows_rules(&[&format!("Bash({prefix}/Tools/ab.cmd:*)")]);
        let doubled = format!("& '{prefix}/Tools/a''b.cmd' x");
        assert!(!shell_command_granted_in(
            CommandShell::Windows,
            &doubled,
            &twin
        ));
        assert!(shell_command_granted_in(
            CommandShell::Windows,
            &format!("& '{prefix}/Tools/ab.cmd' x"),
            &twin
        ));
        let apostrophe = windows_rules(&[&format!("Bash({prefix}/Tools/a'b.cmd:*)")]);
        assert!(apostrophe
            .iter()
            .all(|rule| !matches!(rule.kind(), RuleKind::Executable { .. })));
    }

    /// The guard is not told which shell Codex runs a command in (the model
    /// may name `bash`), so a backslash a POSIX shell would remove, making
    /// another path of a granted one, is denied however PowerShell reads it.
    #[test]
    fn a_windows_command_a_posix_shell_reads_as_another_path_is_denied() {
        for command in [
            "C:\\Tools\\canary.exe",
            "C:/Tools\\canary.exe one",
            "c:\\tools\\CANARY.EXE one",
            "C:/Tools/canary.exe a\\; C:/Tools/other.exe",
            "C:/Tools/canary.exe \\' ; C:/Tools/other.exe '",
            "& \"C:\\\\Tools\\canary.exe\" one",
            "& \"C:\\Tools\\canary.exe\\\\\" one",
            "C:/Tools/canary.exe \"a\\$b\"",
        ] {
            assert!(!windows_granted(command), "{command:?}");
        }
    }

    #[test]
    fn a_windows_short_name_reads_as_one_word_and_a_leading_tilde_does_not() {
        assert_eq!(
            windows_commands("C:/PROGRA~1/RUNNER~1/canary.exe a~b"),
            Some(vec![vec![
                "C:/PROGRA~1/RUNNER~1/canary.exe".to_string(),
                "a~b".to_string()
            ]])
        );
        for command in [
            "~\\canary.exe",
            "& ~/canary.exe",
            "C:\\Tools\\canary.exe ~\\x",
            "C:\\Tools\\canary.exe x=~\\a",
            "C:\\Tools\\canary.exe a:~\\b",
            "C:\\Tools\\~1\\canary.exe",
        ] {
            assert_eq!(windows_commands(command), None, "{command}");
        }
    }

    #[test]
    fn a_windows_command_any_shell_would_read_as_more_is_denied() {
        for command in [
            "",
            "C:\\Tools\\other.exe",
            "C:\\Tools\\bare.exe arg",
            "C:\\Tools\\canary.exe | C:\\Tools\\other.exe",
            // Variables and substitutions, in PowerShell's, cmd's and a
            // POSIX shell's spellings.
            "C:\\Tools\\canary.exe $env:USERPROFILE",
            "C:\\Tools\\canary.exe \"$HOME\"",
            "C:\\Tools\\canary.exe $(Get-Content x)",
            "C:\\Tools\\canary.exe %USERPROFILE%",
            "C:\\Tools\\canary.exe !X!",
            "C:\\Tools\\canary.exe `whoami`",
            "C:\\Tools\\canary.exe \"a`nb\"",
            // Script blocks, subexpressions, splats, arrays, types.
            "& { C:\\Tools\\other.exe }",
            "& $exe",
            "& (Get-Command x)",
            "C:\\Tools\\canary.exe @args",
            "C:\\Tools\\canary.exe a,b",
            "[Windows.Security.Credentials.PasswordVault]::new()",
            "C:\\Tools\\canary.exe (C:\\Tools\\other.exe)",
            // Redirections and cmd's escape.
            "C:\\Tools\\canary.exe > out.txt",
            "C:\\Tools\\canary.exe 2>&1",
            "C:\\Tools\\canary.exe a^&b",
            // cmd acts on these inside quotes.
            "C:\\Tools\\canary.exe 'a & C:\\Tools\\other.exe'",
            "C:\\Tools\\canary.exe \"a&b\"",
            "C:\\Tools\\canary.exe 'a \" & b'",
            "C:\\Tools\\canary.exe \"%TEMP%\"",
            // Quotes read another way by another shell.
            "C:\\Tools\\canary.exe \"a\"\"b\"",
            "C:\\Tools\\canary.exe \"a\\\" b\"",
            "C:\\Tools\\canary.exe \u{201c}a\u{201d}",
            "C:\\Tools\\canary.exe 'unclosed",
            // String runners, whatever their path or case.
            "cmd /c C:\\Tools\\canary.exe",
            "C:\\Windows\\System32\\CMD.EXE /c x",
            "powershell -EncodedCommand ZQBjAGgAbwA=",
            "pwsh -c x",
            "iex 'C:\\Tools\\canary.exe'",
            "Invoke-Expression x",
            "& & C:\\Tools\\canary.exe",
            "X=1 C:\\Tools\\canary.exe",
            "C:\\Tools\\canary.exe *.txt",
            "C:\\Tools\\canary.exe ~",
            "C:\\Tools\\canary.exe\u{a0}x",
            "C:\\Tools\\canary.exe;;C:\\Tools\\canary.exe",
        ] {
            assert!(!windows_granted(command), "{command:?}");
        }
    }

    #[test]
    fn a_posix_shell_runner_is_named_by_its_windows_file_name_too() {
        let rules = if cfg!(windows) {
            windows_rules(&["Bash(C:/Git/bin/bash.exe:*)"])
        } else {
            windows_rules(&["Bash(/Git/bin/bash.exe:*)"])
        };
        let prefix = if cfg!(windows) { "C:" } else { "" };
        let run = |args: &str| {
            shell_command_granted_in(
                CommandShell::Windows,
                &format!("{prefix}/Git/bin/BASH.EXE {args}"),
                &rules,
            )
        };
        assert!(run("script.sh"));
        assert!(!run("-c 'C:/x'"));
        assert!(!run(""));
    }

    #[test]
    fn this_build_reads_commands_in_its_own_shell() {
        assert_eq!(
            CommandShell::HOST,
            if cfg!(windows) {
                CommandShell::Windows
            } else {
                CommandShell::Posix
            }
        );
    }

    #[test]
    fn a_sealed_codex_turn_runs_in_the_confined_backend_its_role_names() {
        let args = |args: &[&str]| {
            args.iter()
                .map(|arg| (*arg).to_string())
                .collect::<Vec<_>>()
        };
        assert_eq!(codex_windows_sandbox(&[]), WindowsSandbox::Elevated);
        assert_eq!(
            codex_windows_sandbox(&args(&["-c", "windows.sandbox=\"mxc\""])),
            WindowsSandbox::Mxc
        );
        assert_eq!(
            codex_windows_sandbox(&args(&[
                "--config=windows.sandbox=mxc",
                "-c",
                "windows.sandbox='elevated'"
            ])),
            WindowsSandbox::Elevated
        );
        for named in [
            &["-c", "windows.sandbox=mxc"][..],
            &["-cwindows.sandbox=elevated"],
        ] {
            assert_eq!(escape(&args(named)), None, "{named:?}");
        }
        for (named, escaped) in [
            (
                &["-c", "windows.sandbox=\"unelevated\""][..],
                "windows.sandbox=unelevated",
            ),
            (
                &["--config=windows.sandbox=unelevated"],
                "windows.sandbox=unelevated",
            ),
            (
                &["-c", "windows={sandbox=\"unelevated\"}"],
                "windows={sandbox=\"unelevated\"}",
            ),
            (
                &["-c", "windows.sandbox_private_desktop=false"],
                "windows.sandbox_private_desktop=false",
            ),
        ] {
            assert_eq!(escape(&args(named)).as_deref(), Some(escaped), "{named:?}");
        }
        assert_eq!(
            sealed_refusal(&ident("codex:api"), &args(&["-c", "windows.sandbox=unelevated"]), SealedPlatform::NativeWindows).as_deref(),
            Some("`codex:api` carries `windows.sandbox=unelevated`, which escapes the harness sandbox a sealed turn runs in")
        );
        assert_eq!(
            sealed_refusal(
                &ident("codex:api"),
                &args(&["-c", "windows.sandbox=mxc"]),
                SealedPlatform::NativeWindows
            ),
            None
        );
        // On Windows, where the sealed home turns the login shell off, an
        // override turning it back on is refused in every spelling.
        for named in [
            &["-c", "allow_login_shell=true"][..],
            &["--config", "\"allow_login_shell\" = 'true'"],
            &["--config=allow_login_shell=true"],
            &["-callow_login_shell=yes"],
        ] {
            let refusal = sealed_refusal(
                &ident("codex:api"),
                &args(named),
                SealedPlatform::NativeWindows,
            )
            .unwrap_or_else(|| panic!("{named:?} was not refused"));
            assert!(refusal.contains("allow_login_shell"), "{refusal}");
            assert_eq!(
                sealed_refusal(&ident("codex:api"), &args(named), SealedPlatform::Other),
                None
            );
        }
        assert_eq!(
            sealed_refusal(
                &ident("codex:api"),
                &args(&["-c", "allow_login_shell=false"]),
                SealedPlatform::NativeWindows
            ),
            None
        );
    }

    #[test]
    fn a_sealed_claude_code_turn_is_refused_on_windows_alone() {
        let refusal = sealed_refusal(
            &ident("claude-code:api"),
            &[],
            SealedPlatform::NativeWindows,
        )
        .unwrap();
        assert!(refusal.starts_with("`claude-code:api`: Claude Code offers no released sandbox"));
        assert!(refusal.contains("sealed Codex profile") && refusal.contains("WSL2"));
        assert_eq!(
            sealed_refusal(&ident("claude-code:api"), &[], SealedPlatform::Other),
            None
        );
        assert_eq!(
            sealed_refusal(&ident("codex"), &[], SealedPlatform::NativeWindows),
            None
        );
    }

    #[test]
    fn a_windows_codex_home_names_its_backend_and_no_login_shell() {
        let windows: toml::Table = codex_settings_for("C:/r/live/a", Some(WindowsSandbox::Mxc))
            .to_string()
            .parse()
            .unwrap();
        assert_eq!(windows["windows"]["sandbox"].as_str(), Some("mxc"));
        assert_eq!(windows["allow_login_shell"].as_bool(), Some(false));
        assert_eq!(
            windows["sandbox_workspace_write"]["writable_roots"][0].as_str(),
            Some("C:/r/live/a")
        );
        let mut home: toml::Table = "[windows]\nsandbox = \"unelevated\"\n".parse().unwrap();
        apply_codex_config_for(&mut home, "C:/r/live/a", Some(WindowsSandbox::Elevated));
        assert_eq!(home["windows"]["sandbox"].as_str(), Some("elevated"));
        let elsewhere = codex_settings("/r/live/a");
        assert!(!elsewhere.contains_key("windows") && !elsewhere.contains_key("allow_login_shell"));
    }

    #[test]
    fn a_windows_sandbox_that_could_not_start_is_read_from_the_turns_output() {
        for marker in CODEX_WINDOWS_SANDBOX_UNAVAILABLE {
            let item = json!({"type": "item.completed", "item": {"type": "command_execution",
                "aggregated_output": format!("{marker}sandbox setup required: marker missing")}});
            assert!(codex_sandbox_unavailable(&item.to_string(), ""), "{marker}");
            assert!(codex_sandbox_unavailable("", marker), "{marker}");
            let message = json!({"type": "item.completed", "item": {"type": "agent_message", "text": marker}});
            assert!(
                !codex_sandbox_unavailable(&message.to_string(), ""),
                "{marker}"
            );
        }
    }
}
