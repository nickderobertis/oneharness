# Confidentiality domains

A named `domain` seals a configuration. Domain names match `[a-z0-9-]+`. `ONEHARNESS_DOMAIN` applies the same
selection to nested calls. Configuration and `extends` retain their normal
layering. The report schema is 0.20 and history schema is 1.15 (domains arrived
in 1.14, the `sandbox` failure kind in 1.15). Without a domain, behavior is
unchanged apart from schema versions.

A `[domains.NAME]` declaration supplies exactly one absolute `root` or
`root_from` environment variable, and a `key` containing exactly one `keyring`
(service and account), absolute `file`, or `file_from` variable. Optional
`billing` selects `api-key` or `subscription` for every run. `protect` contains
absolute paths guarded like the root and defaults to empty. `skills` lists
absolute skill directories (no two with one directory name) copied into each
sealed run's fresh configuration directory, and `files` names shared domain
files (`[A-Za-z0-9_-][A-Za-z0-9._-]{0,127}`, never holding `.conflict-`); both
default to empty (*Sealed sandbox, skills and files* below). Export kinds are arbitrary
configured names matching `[a-z0-9-]+`; oneharness assigns them no meaning.
Each `[[domains.NAME.export.KIND]]` supplies a name, command argv, timeout
(default 300 seconds), cacheable flag (default false), and `cache_inputs`
(default empty). Inputs name paths relative to the declaring file or a
`path_from` variable. There is no shape setting.

Variants declare `billing` and `cleared_domains` (default empty). A sealed
chain replaces each entry with the unique cleared variant of the same harness
and resolved model and the domain's billing. Already eligible variants stay.
Order is retained, repeats removed, and the config report records original and
resolved entries. Loading refuses undeclared domains, nonabsolute roots,
missing or ambiguous twins, and cleared variants with incompatible billing,
naming offending entries before any harness spawns. These usage errors exit 2.

API-key billing is checked before a prompt leaves. Claude Code's stream-json
`initialize` response must positively identify `ANTHROPIC_API_KEY`, `firstParty`
and an absent or `none` token source. An incompatible init event or transcript
`api-request-route` credential also fails billing. A billing failure never
falls through. Sealed Claude subscription turns also initialize before sending a
prompt and refuse API-key credential evidence; ordinary unsealed turns keep
their existing behavior.
Only a harness whose credential oneharness can verify runs sealed: Claude
Code under any billing, and Codex when the domain bills `api-key`. A sealed run
of Codex under `subscription` or no billing, or of OpenCode, Goose, Qwen,
Crush, Copilot or Cursor under any, ends `billing` before any process is
spawned, builds no per-run overlay, leaves no live area of its own, and never
falls through to a later chain entry; `domain::billing::prepare` refuses the
same variants.
`domain::billing::prepare` returns child environment for a cleared variant;
interactive Claude sessions use a prompt-less Anthropic `GET /v1/models`
check, with `ONEHARNESS_ANTHROPIC_KEY_CHECK_URL` as its test seam.
The key a sealed run checks and hands its child (`ANTHROPIC_API_KEY`, or
Codex's `OPENAI_API_KEY`) is selected through
the layers an unsealed child's environment is: `[env]`, then
`[harness.<id>.env]`, then the cleared variant's `env_file`, `env` and
`env_from`, then the run's `--env`, the last one naming it winning and the
ambient variable used only when none does, and never one the variant's
`unset_env` removes. A relative `env_file`
resolves against the run's `--cwd` (for `prepare` itself, the process
directory), and one that cannot be read ends the turn `billing`.

**Codex on an OpenAI API key.** Codex ignores `OPENAI_API_KEY`, so before a
sealed Codex turn of an `api-key` domain is spawned oneharness logs the
selected key into the run's own `CODEX_HOME` (a fresh directory in the live
area) with `codex login --with-api-key`, the key on stdin and on no argv. That
home's `config.toml` is written first with the API-key overlay:

```toml
forced_login_method = "api"
cli_auth_credentials_store = "file"

[analytics]
enabled = false
```

`codex exec` starts only when every check holds; any failure ends the turn
`billing`, unspawned:

- the login exits 0;
- `auth.json` has `auth_mode` `apikey`, a non-empty `OPENAI_API_KEY` equal to
  the selected key, and no non-empty `tokens`;
- `config.toml` still holds the three overlay settings and names no
  `model_provider`, `model_providers`, `chatgpt_base_url` or `openai_base_url`
  anywhere (a profile's included);
- the child environment holds no `CODEX_API_KEY`, `CODEX_ACCESS_TOKEN` or
  `OPENAI_BASE_URL`;
- a prompt-less `GET /v1/models` at `https://api.openai.com` with the stored
  key as a bearer credential answers 200 (an error, a redirect, another status
  or no answer fails). `ONEHARNESS_CODEX_KEY_CHECK_URL` replaces the full
  `https://api.openai.com/v1/models` URL as its test seam; like the Anthropic
  seam it accepts `https`, or `http` only on a loopback host and port.

Codex has no prompt-less handshake, so the same check runs for every sealed
Codex start, a run's or `domain exec --harness codex:<variant>`'s, and for
every Codex entry of a chain before the first one starts; `--print-command`
runs none of it. A run's Codex turn is read as its `--json` event stream, and a
key revoked after the check is caught there: the first `error` or
`turn.failed` event naming `401` or `invalid_api_key` stops the turn, which
ends `billing`. A sealed Codex turn never leases the shared app-server, which
runs on the user's own home, and a per-run overlay (a grant or another
domain's guard) links the sealed home, never the user's. The child also gets
`OPENAI_API_KEY`, for a sealed command that calls the API itself. What the
login and the key check print is preflight evidence: sealed under the
domain's `billing` records and in the run's own record (a `billing` line read
through `history show --domain`), and never anywhere else.

Every harness starts with a fresh login-free configuration directory. Child
environments remove `ANTHROPIC_AUTH_TOKEN`, `CLAUDE_CODE_OAUTH_TOKEN`,
`CLAUDE_CODE_USE_BEDROCK`, `CLAUDE_CODE_USE_VERTEX`,
`CLAUDE_CODE_USE_FOUNDRY`, `CODEX_API_KEY`, `CODEX_ACCESS_TOKEN`, and
`OPENAI_BASE_URL`, and set `CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC=1`.
On macOS, the Anthropic key travels by environment, never the Keychain.

A domain's root is resolved once, where the domain is: links and platform
aliases on the way to it (macOS's `/var`) are followed, so its live areas, its
records, `ONEHARNESS_DOMAIN_ROOT` and every path a sealed child inherits spell
one location one way, whichever spelling the declaration used.

Plaintext lives in `<root>/live/<id>`, where oneharness mints `<id>` as 16
random hex characters. `Domain::open_live` creates a live area;
`LiveArea` exposes `path`, `tmp`, `harness_dir`, `work_dir`, `files_dir`,
`child_env`, and `close`. `child_env` propagates the domain, an internal area
reference and `ONEHARNESS_DOMAIN_FILES`;
`Domain::inherited_live` accepts only areas under that domain's live directory.
Inherited areas remain owned by their caller. A sealed run's working directory
must be inside its live area (below), so in practice a run inherits the area a
`domain exec` opened; `close` returns a `CloseOutcome`.
TMPDIR, harness configuration, the four XDG home directories, and the Codex
overlay are inside it, as is a `--control` run's socket, owner-only, whatever
the root's depth: where its address would pass the platform's unix-socket
limit (104 bytes on macOS, 108 on Linux) the run binds it, and `oneharness
interrupt` dials it, through a private alias under `/tmp` (a `0700` directory
holding one symlink) that is removed at once. Routing does not by itself
contain an agent's arbitrary tool writes: each harness's own sandbox does
(*Sealed sandbox, skills and files* below), with the boundary guard and
safety instructions beside it. That containment is proven against the
pinned real CLIs on Linux (bubblewrap) and on macOS (Seatbelt) by the
`skill-isolation` journeys, which `check (ubuntu-latest)` and `check
(macos-latest)` run: a sealed turn's write outside its live area fails and
leaves nothing, a connection to any host fails, and a sandbox that cannot
start ends the turn `sandbox` rather than running a command without it. On
native Windows the same is proven for Codex, in its confined `elevated`
sandbox, by those journeys on `check (windows-latest)`; a sealed Claude Code
turn is refused there before it starts (*Native Windows* below). Concurrent adversarial symlink swaps by
another process running as the same user are out of scope: guard rules,
instructions and encryption address this local model, rather than a hard OS
boundary.

Every outward string carries classification and activity only: failure kind,
exit status or signal, identity, kinds, counts, usage and timing. No content,
child output, or path under the root leaves through CLI stdout/stderr (the
one exception is the sandbox socket refusal below, which names the socket's
path with its random parts masked),
interrupt output, shared history/index/pointer, result text, failure summaries
or accounts, report diagnostics, library/CLI errors, or export verdicts.
`RunResult` carries `domain` and `text_chars`, with empty outward text.
Shared history uses existing line kinds: a domain-labelled `run-started`
without prompt, events with kind/index/timing/status/category/chars, and a run
with counts, usage, cost and timing. Tool categories are shell, read, edit,
search, web, agent and other. Pointers and index entries carry the domain.
The in-process `io::run::run` caller and its EventSink retain full content;
`domain::shape::event` and `domain::shape::report` define outward shaping.
Hook-driven `history record` honors `ONEHARNESS_DOMAIN` too.

The full transcript, including all child outputs and failures, is encrypted
under `<root>/history/` with XChaCha20-Poly1305 and a fresh 24-byte nonce per
appended line. Key files require Unix mode 0600, or on Windows a protected
DACL granting no account but the owner and SYSTEM (*Native Windows* below). OS keyrings use macOS
Keychain, Windows Credential Manager, or Linux Secret Service when available.
`Domain::store` opens the configured backend; `DomainKey::from_bytes` and
`store_with` support a caller-held key. `put(kind,name,bytes)` returns the safe
opaque reference `<domain>:<kind>/<id>`. Each `get(reference,reader)` appends
an audit record before it decrypts, including supplied-key history reads. A
wrong key cannot decrypt.

**Every audit record names its reader.** Beside `at` (time), `pid` and `ref`
(the reference), a record carries:

- `reader`: the verb that read (`oneharness history show`, `oneharness
  history record`, `oneharness domain export`, or a library caller's label);
- `outcome`: `permitted` for a reader inside the domain, or `refused` for one
  outside it (below). The entry is written before the store is opened, so
  `permitted` records that the read was let through, not that it then
  decrypted: a missing key or a wrong one still follows it;
- `membership`: the domain the reading process was inside, from its
  `ONEHARNESS_DOMAIN`. Absent on a record that carries `outcome`, the reader
  was outside every domain; a record without `outcome` predates attribution;
- `session` and `run_id`: the `oneharness run --session` name and the run's
  history id the reader ran under, from its `ONEHARNESS_SESSION` and
  `ONEHARNESS_RUN_ID`, each absent when the caller has none. `oneharness run`
  sets both on every harness it spawns (`ONEHARNESS_RUN_ID` is the history id
  the run's pointer line and record carry), and removes either one the run
  lacks, so a nested run is never attributed to the run around it.

A value that does not parse (a domain name outside the grammar, a session
name that is empty, longer than 128 characters or holds a control
character, a run id that is no history id) attributes nothing. No record
holds store content or key material: `domain audit` lists them as they are
(`DomainStore::get_as` and `AuditReader` give a library caller the same
record with a reader of its own).

Before spawn, each run appends its sealed history id to the live area's ledger.
`LiveArea::history_ids` returns these ids, once each. Sessions append encrypted
lines as events arrive, so a running session can be read through domain history.
`domain export --live-history` reads this ledger.
A `--control` run also records, beside the ledger and before its harness
spawns, which history id its session is writing. An interrupt is sealed under
the session it addressed (the run's own evidence and the frames `oneharness
interrupt` exchanged), never under another session sharing the area;
interrupting a session no run began in the area is refused with exit 2.

`oneharness domain init NAME` creates a private root (0700) and file key
(0600) or keyring entry, refusing overwrite. `domain show NAME` shows the
declaration without key material; `domain audit NAME` lists unseal entries.
`history show --domain NAME ID` decrypts and audits a session; under
`--no-config` no domain is declared, so it is refused without a read. Domain verbs
support JSON output.

**A decrypting read is made only from inside its domain.** `history show
--domain NAME` checks membership before it opens the key: the calling process
must be inside NAME by the rule the guard applies, its `ONEHARNESS_DOMAIN`
being NAME, which a run sealed in NAME and `oneharness domain exec NAME` give
their processes. Any other caller, outside every domain or inside another, is
refused: the key is not opened (a removed or unreadable key gives the same
refusal, never a key error), nothing is decrypted, nothing from the store and
no path under the root is printed, the command exits 2, and a `refused` audit
record is appended. Inside the domain the read is unchanged. To read from
outside, step in deliberately: `oneharness domain exec NAME -- oneharness
history show --domain NAME ID`. It is the one verb that hands decrypted store
content to its caller: `domain export` answers only a verdict and stays open
to callers outside the domain, `history record` decrypts only under its own
`ONEHARNESS_DOMAIN`, and `domain audit` decrypts nothing.

## Sealed sandbox, skills and files

A sealed turn's writes, instructions and shared files are the domain's own.
oneharness writes every setting below into the per-run configuration it
already owns, so no role file states them. The keys come from each harness's
own documentation and are confirmed present in Claude Code 2.1.337 and
codex-cli 0.159.2.

### Write containment (the harness's own sandbox)

Every sealed turn runs inside its harness's built-in sandbox, writable only
inside its live area.

**Claude Code** is handed, in its per-run `--settings` document:

```json
{
  "sandbox": {
    "enabled": true,
    "failIfUnavailable": true,
    "allowUnsandboxedCommands": false,
    "autoAllowBashIfSandboxed": false,
    "excludedCommands": [],
    "filesystem": { "allowWrite": ["<live>"] },
    "network": { "allowedDomains": [], "strictAllowlist": true }
  },
  "permissions": {
    "additionalDirectories": ["<live>"],
    "blockWritesOutsideWorkingDirectories": true
  }
}
```

and on its argv `--disallowedTools WebFetch,WebSearch`, `--strict-mcp-config`
(with no MCP config, so no server), and `--permission-mode dontAsk` (the
`default` mode's mapping) with the run's `--allowedTools`.
`blockWritesOutsideWorkingDirectories` holds the Edit, Write and NotebookEdit
tools, which the OS sandbox does not cover; `autoAllowBashIfSandboxed` stays
false because true would approve every sandboxed command past the allowlist;
sealed tool commands reach no host. Before a sealed Claude Code turn is
spawned, `<bin> --version` is read: a release older than 2.1.314 (no
`blockWritesOutsideWorkingDirectories`), or output naming no release at all,
ends the turn `sandbox` unspawned.

**Codex** gets sandbox mode `workspace-write` through the existing
fresh/resumed handling — `-s workspace-write` on a fresh `codex exec`, `-c
sandbox_mode=workspace-write` on `codex exec resume`, which rejects
`--sandbox` (under `read-only`/`plan` the read-only sandbox stays) — and its
sealed home's `config.toml` gains, merged key by key:

```toml
sandbox_mode = "workspace-write"
approval_policy = "never"
web_search = "disabled"

[sandbox_workspace_write]
writable_roots = ["<live>"]
network_access = false
exclude_slash_tmp = true
exclude_tmpdir_env_var = true

[features]
hooks = true
```

MCP is off through the `Setting::LoadMcp` lean mechanism, which disables each
server the home and the working directory's project configuration declare (an
empty `mcp_servers` table would disable nothing); the fresh home also trusts no
project, so Codex loads no project `.codex/config.toml` at all. No `--search`
is passed and `web_search` is disabled. Codex keeps `.git` and a worktree's
gitdir read-only, so a sealed Codex worker's `git commit` is refused; the
sealed session's work is committed at release and close (onevcs
`session prepare-release` and `close`), never inside a sealed turn — oneharness
adds no sandbox bypass.

**Refusals.** A sealed run whose role or variant carries a flag or setting that
escapes the sandbox — `--dangerously-bypass-approvals-and-sandbox`, `-s` /
`--sandbox danger-full-access` (or `-c sandbox_mode=danger-full-access`),
`--approve-for-me`, an `approvals_reviewer` override at any depth, any other
Codex `-c` override of the tables the containment is made of
(`sandbox_mode` other than `workspace-write` or `read-only`,
`sandbox_workspace_write`, `approval_policy`, `features`, `hooks`,
`mcp_servers`, `tools`, `profile`, `profiles`), a Codex `--enable` or
`--disable` feature switch, a directory the harness would treat as its own
to write (`--add-dir`, Codex's `-C` / `--cd`), a non-empty
`excludedCommands`, `--dangerously-skip-permissions`, `--permission-mode
bypassPermissions` (or `--permission-mode=bypassPermissions`), `--search`, a
`web_search` other than `disabled`, or a Codex `windows` setting other than a
confined `windows.sandbox` (`elevated` or `mxc`; `unelevated` holds no
network) — or
that runs under the `bypass` mode, exits 2 naming it, before anything is
spawned. So does a sealed `oneharness run` whose working directory (`--cwd`,
else its own) is outside its live area. A sandbox the harness reports
unavailable ends the turn with `failure_kind: "sandbox"`, which never falls
through to a later chain entry: Claude Code's `failIfUnavailable` refusal
(`startup_failure_reason: "sandbox_required_unavailable"`, e.g. bubblewrap or
socat missing on Linux, or native Windows) or a command result saying "Sandbox
is required but failed to initialize" or carrying its seccomp helper's
`apply-seccomp: ` failure; Codex's "failed to verify Linux sandbox
capabilities", "failed to prepare process sandbox", "failed to start fs
sandbox helper runtime", (macOS) "failed to prepare Seatbelt sandbox" or
(Windows) "failed to prepare Windows sandbox", "failed to prepare MXC
sandbox", "windows sandbox failed: " or "Windows sandbox setup failed: " on
its stderr, in an error event or in a command's output; and, on macOS, a command
result of either harness with a line opening `sandbox-exec: ` (Seatbelt's own
refusal, e.g. `sandbox-exec: sandbox_apply: Operation not permitted` inside a
process already sandboxed). Codex tells only the model when Seatbelt refused
a command — no event or stderr line carries it — so before a sealed Codex turn
on macOS oneharness applies a no-op profile with `/usr/bin/sandbox-exec`
itself, and a refusal there ends the turn `sandbox` before Codex is spawned.
Each is drift-gated against the pinned release
(and macOS's own `sandbox-exec`) by the `skill-isolation` target on its
platform. Only the harness's own reports count: the model's text quoting one of
these markers does not end the turn.

A sandbox that starts but cannot confine a command is the sandbox's failure
too: on Ubuntu 26.04, AppArmor's `bwrap-userns-restrict` profile denies
bubblewrap's children every capability, so Claude Code's seccomp helper
cannot set up its nested user namespace and each sandboxed command exits 1
(`apply-seccomp: write /proc/self/setgroups … Permission denied`). Claude
Code itself goes on and ends the turn successfully; oneharness reads the
helper's failure from the command's result and ends the turn
`failure_kind: "sandbox"`, never falling through. On such a host, unload the profile (`sudo apparmor_parser -R
/etc/apparmor.d/bwrap-userns-restrict`) for sealed Claude Code turns to run
commands; `bwrap --ro-bind / / --dev /dev --proc /proc --unshare-user -- unshare
--user --map-root-user true` succeeding shows the nested namespace starts.

**The socket limit.** Claude Code's sandbox binds unix sockets under the
`TMPDIR` it is handed — the live area's `tmp` — and a unix-socket address is
limited by `sun_path`, the terminating NUL included. The longest socket, its
budget and the domain root that fits it, per platform:

| Platform | Socket under `<root>/live/<16 hex>/tmp/` | `sun_path` budget | Longest domain root |
|---|---|---|---|
| Linux | `claude-http-<16 hex>.sock`, the HTTP bridge to the bubblewrap sandbox's proxy | 108 bytes | 47 bytes |
| macOS | `srt-mux-<pid>-<n>.sock`, the proxy mux's HTTP backend (`<pid>` at most five digits, `<n>` the base-36 count of the process's proxies, `0` for its first) | 104 bytes | 56 bytes |

Both are `join(os.tmpdir(), name)` in Claude Code 2.1.331 and 2.1.337: the
mux socket is bound on every platform but Windows (whose proxy is TCP), and
the bridge only on Linux, where it is the longer one (its `claude-socks-`
twin is bound only beside an external proxy, which a sealed turn never has).
Both figures are measured against the pinned Claude Code on its own
platform by the `skill-isolation` journey
`a_domain_root_at_the_socket_budget_runs_and_one_byte_longer_is_refused`
(`check (ubuntu-latest)` and `check (macos-latest)`): a sealed turn under a
root of exactly the longest length binds its socket and runs a sandboxed
command, and one byte longer is refused (on Linux a 75-byte `TMPDIR` fails
"Failed to create bridge sockets"). A sealed Claude Code run, or
`domain exec --harness claude-code:…`, whose socket path would pass its
platform's budget is refused with exit 2 before anything spawns, naming the
path (live-area id and random parts masked as `X`, length kept), its length
and the limit. So **declare a domain root of at most 47 bytes on Linux and
56 on macOS**, as the filesystem resolves it (macOS resolves `/tmp` to
`/private/tmp` and `/var` to `/private/var`) — e.g.
`/var/lib/oneharness/domains/phi` on Linux, or a directory directly under
`/tmp` — rather than one nested in a home, a workspace or macOS's own
temporary directory (`/var/folders/<..>/T/`, already about 49 bytes). Windows
binds no such socket and has no check.

**Gaps** (from each harness's own documentation): neither sandbox confines the
harness process itself, its hooks, or MCP or LSP servers; Claude Code's file
tools are held by its permission setting, not the OS; reads are not confined
(outbound traffic is: sealed tool commands reach no host). Claude Code reads
project and local settings beside the per-run `--settings`, so a project's
`.claude/settings.json` inside the area is read too.

### Native Windows

Claude Code ships no sandbox on native Windows (its commands run
unsandboxed there), so a sealed Claude Code `run` or `domain exec --harness`
session on Windows exits 2 before any harness process starts, saying so and
naming the alternatives: a sealed Codex profile, or Claude Code under WSL2.
An unsealed Claude Code run on Windows is unchanged.

A sealed Codex turn on Windows runs in a confined backend of Codex's own
Windows sandbox, which its home's `config.toml` names beside the settings
above, with no login shell (a PowerShell login shell would load the real
user's profile script, which no routed variable moves):

```toml
allow_login_shell = false

[windows]
sandbox = "elevated"   # or "mxc", where the role or variant names it
```

`elevated` runs each command as a dedicated low-privilege sandbox user, with
ACLs and firewall egress rules; `mxc` uses Windows 11's own process
containers (24H2 and later builds) and needs no setup. A role or variant
naming `-c windows.sandbox="mxc"` gets `mxc`; one naming `unelevated` (a
restricted token with no network confinement), or any other `windows`
setting, is refused with exit 2 by `run` and `domain exec --harness` alike.

**Prerequisite.** Codex keeps its elevated setup under each `CODEX_HOME`, and
a sealed turn has a home of its own, so Codex runs that setup for each sealed
turn's home on its first sandboxed command: run oneharness from an elevated
process (as GitHub's Windows runners are), or accept Codex's elevation prompt
for each sealed turn. Run `codex sandbox setup --elevated` once to create the
machine-wide sandbox accounts and firewall rules. oneharness never copies a
home's sandbox credentials into a live area. A setup that fails or is
declined ends the turn `failure_kind: "sandbox"`, never an unconfined run. The
Domain, Private and Public Windows Firewall profiles must all be enabled for
`elevated`; oneharness refuses the sealed turn before spawning Codex if it
cannot verify that prerequisite. Codex receives explicit writable roots for
the live work, temporary and shared directories and their existing shared
files, whose protected DACLs cannot inherit its sandbox capability grant.
The domain root, key and encrypted store receive no sandbox grant.

**Allowlist.** On Windows the guard is not told which shell runs a command.
Codex 0.172.0 runs every command through its `exec_command` tool. Without a
`shell` argument that is PowerShell (`pwsh`, else `powershell`), or `cmd`
where neither is found, and no configuration key selects another. But the
model may pass `shell` itself, and `bash`, `sh` or `zsh` on `PATH` (Git
Bash's, on GitHub's runners) then run the text, while the `PreToolUse` input
carries the command alone. So the guard admits only commands PowerShell,
`cmd` and a POSIX shell all read the same way: a granted executable's
absolute path matched in any letter case and with `\` or `/` (a grant may be
written either way, and a `Bash($NAME)` grant resolves a Windows path per
run), written with `/` (`C:/Tools/x.exe`) or quoted after PowerShell's call
operator (`& 'C:\Tools\x.exe'`); single or double quotes holding
nothing `cmd` acts on, each quoted segment standing alone (`''` is an
escaped quote to PowerShell but a join to a POSIX shell, so a doubled or
joined quote, or a quote inside the executable's word, is denied). Anything else is denied with the same reply: a
variable or substitution in any shell's spelling (`$x`, `$env:X`, `%X%`,
`!X!`, `` `…` ``), a script block, subexpression, splat, array, type or
redirection (`{`, `(`, `@`, `,`, `[`, `<`, `>`), `cmd`'s escape `^`, a
typographic quote, and the string runners `cmd`, `powershell`, `pwsh`,
`Invoke-Expression` and `iex` (so `cmd /c` and `-EncodedCommand`), an
unquoted `\` (a POSIX shell's escape: `C:/x\y` names `C:/xy` there), and
inside double quotes a `\` before `\`, `"`, `$` or a backquote. The domain
and keyring checks read each command as all three shells read it once their
quotes and escapes are removed, so `C:/r/va\ult`, ``C:/r/va`ult``,
`C:/r/va^ult` and `C:/r/"va"ult` each name `C:/r/vault`.

**Owner-only files.** Where Unix sets mode 0700 or 0600 — the domain root,
each live area, the store, shared files, a created key file and a run
overlay's root — Windows sets a protected DACL (not inherited from the
parent) granting only the current user, and SYSTEM, the OS itself, which a
Unix mode never excludes either. A key file is refused, naming why, when
another account owns it, its DACL inherits its folder's entries, or it
grants any other account — what a Unix key's own 0600 mode, readable only by
its owner, states. Make a hand-written key file owner-only with
`icacls <key> /setowner "%USERNAME%"` then
`icacls <key> /inheritance:r /grant:r "%USERNAME%:F"`.

**Guard spellings.** On Windows a protected path matches in any letter case,
with `\` or `/` and any run of them, and spelled from the home as `~`,
`$HOME`, `%USERPROFILE%` or `$env:USERPROFILE`.

**No user-level setup.** `HOME`, `USERPROFILE`, `APPDATA` and `LOCALAPPDATA`
are routed into the live area and `HOMEDRIVE` and `HOMEPATH` removed (below),
so a sealed Codex turn loads no instruction, skill or configuration from the
real user profile; the `skill-isolation` journeys prove it against the real
Codex on `check (windows-latest)`.

**No control socket.** `--control` serves a run through a Unix domain
socket, which Windows lacks, so a sealed `--control` run there exits 2 before
anything spawns, saying so (an unsealed one fails to bind the socket, as
before).

### The allowlist

A sealed run applies the run-level `allowed_tools` it resolves
(`domain::grant`, unchanged: `Bash(<abs>)` / `Bash(<abs>:*)`, `$NAME`
resolved per run, the grant statement in the system instructions) beside the
sandbox, so an unlisted command or tool is refused rather than run. No new list
or key.

- **Claude Code:** `dontAsk` with the resolved rules as `--allowedTools`; an
  unlisted tool or command is denied and the turn continues.
- **Codex:** no grant rules file is written — a granted `prefix_rule` would run
  outside the sandbox, and Codex 0.159.2 has no default deny. Instead the
  sealed home's `hooks.json` registers `oneharness domain guard --format codex
  --allowlist <rule>...` (each rule resolved, so one naming a `$NAME` is a
  usage error), which denies a shell command (`Bash` tool) unless every
  executable in command position is one the rules grant, by the grant's
  exact-path matching. `apply_patch` is left to the sandbox; any other tool
  (an MCP tool, which a sealed turn starts none of, or one Codex adds later)
  and a call naming no tool are denied. A pipe, `&&`, `||`, `;`, `&` or a
  newline joining granted commands of literal words passes. Any word carrying
  an expansion or substitution — `$NAME`, `${NAME}`, `${X@P}`, `$(…)`,
  `` `…` ``, `$((…))`, `<(…)`, or unquoted, a pathname pattern, tilde or
  brace (`*`, `?`, `[…]`, `~`, `{a,b}`) — or any redirection (`<`, `>`, `2>&1`) is
  denied whatever the executable, even when its value would be only text, as
  are a subshell or group, `eval`, a granted shell given anything but a
  literal script as its first argument (`sh -c '…'`, or a bare `sh` reading
  its standard input), an assignment or a variable in command position, and
  an unclosed quote.
- **Limits:** a sealed run whose grant `grant::plan` withholds (a harness other
  than Claude Code and Codex) exits 2 naming the reason. Not
  command-gated: Claude Code's file tools (held by
  `blockWritesOutsideWorkingDirectories`) and Codex's `apply_patch` (held by its
  sandbox); a granted executable's own children are its own.

### Skills, and no user-level setup

A sealed run's harness configuration directory is fresh
(`<live>/harness/<harness>-<variant>-<run id>`), and its child gets
`HOME=<live>/home` and, on every platform, `USERPROFILE=<live>/home`, with
`HOMEDRIVE` and `HOMEPATH` removed (`APPDATA` and `LOCALAPPDATA` are
`<live>/appdata` and `<live>/localappdata`). That home is an empty directory
holding only what the domain declares, so no user-level source loads: not
`~/.claude`, `~/.codex` or `$HOME/.agents/skills` (which Codex reads
independently of `CODEX_HOME`), nor anything else a harness reads under the
home. oneharness copies each `skills` directory of the domain whole into the
configuration directory, `<config dir>/skills/<dir name>/` for both Claude Code
and Codex, before spawn, and nothing else (a link inside a skill is refused).
A declared skill that is not a readable directory exits 2 before spawn.

Sessions are the one thing a run inherits, and only within its live area.
Before spawn, oneharness copies into a sealed Claude Code run's fresh
directory the session store (`projects/`) of every earlier run of the same
harness variant in the same live area — the sibling
`<live>/harness/<harness>-<variant>-<run id>` directories, never another
variant's or a directory without a run id — so a `--resume` or `--session`
turn finds the session an earlier turn started. No setting, hook or login
comes along, and no link is followed. Transcripts are append-only, so of each
file the longest earlier copy is taken: both sides of one conversation can run
the same variant in one area, each resuming its own session, and a side's
latest turn is never lost to a stale copy the other side carried. Carrying
is best-effort: a file that cannot be read or copied is left behind and the
run goes on. A Codex run inherits nothing. A run in another live area, of the same domain or another,
sees none of it; resuming a session it does not hold ends
`session_not_found`, never `billing` (the harness refuses before it answers
the billing gate, so no prompt was sent). The
`a_sealed_claude_code_session_resumes_within_its_live_area_and_nowhere_else`
`skill-isolation` journey proves it against the real Claude Code. The
child also gets `GIT_AUTHOR_NAME`, `GIT_AUTHOR_EMAIL`, `GIT_COMMITTER_NAME` and
`GIT_COMMITTER_EMAIL`, each from the environment when it already names one,
else from the host's `git config` `user.name` / `user.email`, read before
`HOME` is replaced. `domain exec --harness` does the same for Claude Code and
Codex alike. The `skill-isolation` journeys prove it against the real CLIs on
Linux and macOS: with canary skills, a Claude Code `settings.json` declaring
hooks and an environment variable, a `CLAUDE.md`, and a Codex `config.toml`
declaring an MCP server and a `notify` command and an `AGENTS.md` in the real
home, no canary hook, server or notify command runs, no granted executable
sees the variable, and no canary text reaches the model.

### Shared domain files

Each name in `files` is one file kept encrypted in the domain store
(`<root>/files/<name>`, XChaCha20-Poly1305, each version replacing the last
whole). Opening a live area decrypts each stored file into
`<live>/files/<name>` (`LiveArea::files_dir()`, `ONEHARNESS_DOMAIN_FILES`); an
inherited area is not re-materialized. Closing an area seals back each file
whose content changed since it was materialized: when the stored version is
still the one the area read it replaces it; otherwise the area's copy is stored
as `<name>.conflict-<live id>` and materialized beside it in later areas, for a
cleared person to merge. A conflict copy is sealed like the file it stands for:
an edit replaces it, deleting it removes it from the store, and an edit that
loses a race on it is stored as a copy of its own rather than over the other
area's. A deletion whose area read a version another area has since
replaced has no content to keep as a copy: it changes nothing, and the newer
version stays stored. The close reads its record of what the area materialized (which sits in
the area) back only as declared names and their copies, and fails on anything
else — removing the area all the same. `CloseOutcome` carries only the names sealed and conflicted, which
`domain exec` prints on stderr (`domain files sealed: …`, `domain files
conflicted: …`). No plaintext of a file remains outside an open live area.

### Export and exec

Export checks also get `ONEHARNESS_DOMAIN_FILES`: the inherited live area's
files, else those of a live area the export opens for its checks and closes
after them. The export cache key adds a digest of the domain files the checks
see; when they cannot be read, no key exists and no pass is cached or looked up.

`domain exec <name> [--harness <id:variant>] -- <command...>` runs inside an
inherited live area of the same domain when there is one (leaving it open)
and opens its own otherwise. With `--harness` the harness runs under the
sandbox and allowlist above whose one writable directory is the live area, so
its working directory must be inside an area it inherits (else exit 2, nothing
spawned), with the domain's skills. The person's own command line is theirs,
so the settings ride the fresh configuration directory: Claude Code's
`settings.json` holds the sandbox keys above plus `permissions.defaultMode =
"dontAsk"`, the resolved rules as `permissions.allow`, `WebFetch` and
`WebSearch` as `permissions.deny`, and `enableAllProjectMcpServers = false`;
the Codex home holds the `config.toml` settings and guard hook above, and
declares the session's starting directory and its git worktree root
untrusted projects, since `codex exec` otherwise trusts its directory itself
and loads that project's `.codex/config.toml` (MCP servers included); a
project the person enters after `cd`-ing elsewhere is Codex's own to trust.

### An annotated declaration

```toml
domain = "phi"                         # seal this config's runs (ONEHARNESS_DOMAIN does the same from the environment)

[domains.phi]
root_from = "PHI_DOMAIN_ROOT"          # or root = "/var/lib/oneharness/domains/phi"; the live area is always <root>/live/
key = { file_from = "PHI_DOMAIN_KEY" } # or { file = "/abs/key" } or { keyring = { service = "oneharness", account = "phi" } }
billing = "api-key"                    # every run of the domain must bill an API key
skills = ["/abs/skills/sealed-domain"] # copied into each sealed run's fresh config dir
files = ["privateterms.yaml"]          # shared, encrypted; at $ONEHARNESS_DOMAIN_FILES/privateterms.yaml while a live area is open
protect = ["/home/me/.config/chromium"] # more paths guarded like the root

[[domains.phi.export.branch]]          # a caller-named export kind, e.g. `branch`
name = "deidentify"
command = ["/abs/scripts/phi-export-check.sh"]  # request JSON on stdin; exit 0 passes
timeout_secs = 300
cacheable = true                       # reads only what the cache key covers

[variants.claude-code.api-key]         # a cleared twin: same harness and model as the subscription entry it replaces
billing = "api-key"
cleared_domains = ["phi"]
allowed_tools = ["Read", "Edit", "Bash($GIT:*)"] # the existing run-level allowlist, applied as above
```

(The variant table is written `[harness.claude-code.variant.api-key]` in a
`oneharness.toml`.)

## The boundary

Three things make a domain's edge: the checks content passes to leave it
(`export`), the guard that holds agents outside it away from it (`guard` and
the per-run rules), and the way a cleared person gets in (`exec`). With no
domain declared none of them changes anything.

### Export

`Domain::export(ExportRequest { kind, content, history_ids })` returns
`ExportVerdict { verdict: "pass" | "fail", checks: [{ name, verdict: "pass" |
"fail" | "error" }] }`. `content` is the caller's own JSON: oneharness hands it
to the checks and never reads it. `oneharness domain export --domain NAME
--kind KIND --input PATH|- [--live-history] [--json]` is the same call over an
input document `{"content": ..., "history_ids": [...]}`, printing the verdict
and exiting 0 on a pass, 1 on a fail and 2 on an error (an undeclared domain,
an input that is not that document, a malformed history id, an unavailable
key). The SDKs' `domainExport` / `domain_export` send the document on stdin, so
the content is on no argv.

Each check of the kind runs in the domain root with `ONEHARNESS_DOMAIN`,
`ONEHARNESS_DOMAIN_ROOT` and `ONEHARNESS_EXPORT_KIND` set, and reads the
request `{"schema_version": 1, "kind", "content", "history_ids"}` on stdin.
Exit 0 passes and any other exit fails. A check that gives no answer, by
passing its `timeout_secs`, by not starting at all, or by ending abnormally,
is an `error`. Ending abnormally is a signal on Unix; Windows has no signals,
so there it is an exit status in the system NTSTATUS error range
(`0xC0000000`–`0xCFFFFFFF`, such as a crash's `0xC0000005` or an interrupt's
`0xC000013A`), while an ordinary `exit(-1)` still fails. A Cygwin or Git Bash
check killed by a signal reaches oneharness as an ordinary exit code, so it
fails.

**The verdict fails closed.** A kind the domain does not declare, or declares
with no check, fails with no check run. Any `fail` or `error` makes the verdict
`fail`; only every check passing makes it `pass`. Every check runs whatever an
earlier one answered.

**Caching is opt-in.** A `pass` is cached, in the domain store, only when every
check of the kind declares `cacheable = true` (the default is `false`), so a
kind holding one check without it is checked on every export. The cache key
covers:

- the kind and the content;
- the domain's policy for the kind: its declared checks, the content of the
  file each check's `command[0]` resolves to, and each `cache_inputs` path (a
  directory recursively, by name and content);
- the request's `history_ids`, and a digest of each named session's sealed
  content.

An identical repeat under an unchanged key runs no check and answers `pass`;
anything else runs every check. If any input the key covers cannot be read
(a `cache_inputs` path, a check's executable, a named session's sealed
content), or a `cache_inputs` directory holds an entry name or link target
that is not Unicode, no key exists: the pass is not cached and none is looked
up, so a pass cached while a session was readable is not reused once it is
not. Only a pass is cached: a failed or unanswered export runs its checks
again on every repeat.

`--live-history` adds the history ids of the live area the process runs inside
(`Domain::inherited_live()`, then `LiveArea::history_ids()`) to the input's
own, each once, before any check runs or the key is taken. Outside a live area
of that domain it exits 2 with no check run. A library caller passes
`LiveArea::history_ids()` itself; `ExportRequest` has no field for it.

Every export appends one encrypted record under `<root>/history/export/`: the
kind, the content, the request's `history_ids`, the verdict, and each check's
exit code, stdout and stderr. That record is the only place a check's output
exists. The verdict, in every format, carries each check's configured name and
its outcome and nothing else.

### Keeping other agents out

`oneharness domain guard --format claude-code|codex` is a PreToolUse hook. It
reads the harness's hook payload on stdin and answers a deny in that harness's
own shape (the nested `hookSpecificOutput` verdict both Claude Code and Codex
read), or nothing at all for a call it allows. It denies a tool call whose
input names:

- a declared domain's root, its key file, or one of its `protect` paths (the
  path or anything beneath it, in its declared, resolved or home-relative
  spelling, or in any spelling that resolves to it through a link: each
  absolute path a call names is also read as the filesystem resolves it),
  unless the calling process is inside that domain (`ONEHARNESS_DOMAIN`);
- an OS keyring lookup (`secret-tool`, `security find-generic-password`,
  `cmdkey`), unless the calling process is inside a domain whose key is a
  keyring entry and the call is one plain lookup of that domain's keyring
  service, naming no other domain's. The service is read from the lookup's
  own service argument (`secret-tool lookup ... service <service> ...`,
  `security find-generic-password ... -s <service> ...`,
  `cmdkey /list:<service>`), never from anywhere else in the call: a lookup
  with no such argument, an option or operand the guard does not know, or a
  command line that chains, pipes, substitutes or redirects is denied inside
  the domain too.

- a step into a declared domain other than the caller's own, so that no
  tool call simply walks past the read check above. It is denied when any
  string of the call:
  - **assigns the membership variable** `ONEHARNESS_DOMAIN` to that
    domain's name: as a command prefix (`ONEHARNESS_DOMAIN=b cmd`), through
    `env`, through `export` (or `declare -x`, a bare assignment, or a
    `${ONEHARNESS_DOMAIN:=b}` default), the value read with its quotes
    removed, whether the quotes wrap the whole word
    (`env "ONEHARNESS_DOMAIN=b" cmd`) or split the name
    (`env ONEHARNESS_"DOMAIN"=b cmd`). A value the guard cannot know without
    running the shell (an expansion, a command substitution, an escape, an
    append) could be any domain and is denied too;
    an empty value (leaving every domain) or one naming no declared domain is
    not;
  - **runs `oneharness domain exec <name>`** into it: the words `domain
    exec` and the first operand after them (past `--harness`/`--config`
    values, before `--`), wherever they stand in a command, so a path to the
    executable or a wrapper does not hide them;
  - **runs a decrypting verb naming `--domain <name>`**: `history show` with
    a `--domain` value (`--domain b` or `--domain=b`) naming it.

  The same calls for the caller's own domain are allowed, and a call naming
  no domain is unchanged. Commands are split at shell operators (an operator
  inside quotes splits too, which only ever finds more), so a substitution
  `$(...)` or a chained command is read as its own command.

A payload that is not a hook payload carrying a tool's input object, a
configuration it cannot load, or a declared root, key or `protect` path that is
not absolute, is not Unicode or holds a control character is denied (and a
`oneharness run` under that configuration exits 2 before any harness starts):
the guard never waves through a call it could not
check. A root or key held by an environment variable that is unset where the
guard runs names no path there, so only that domain's other paths are guarded.
The deny's reason names no path, domain or command.

Isolation is per target domain. While any domain is declared, every
`oneharness run`, whether outside every domain or sealed in another, is handed
rules for each root, key and `protect` path of every declared domain but its
own, plus the guard hook:

- **Claude Code** gets a per-run `--settings` file: a `Read` and an `Edit`
  deny for each path and everything beneath it, and the guard under
  `hooks.PreToolUse`. A mocked run's own hook rides the same file. The file is
  removed when the run ends; a sealed run's is inside its live area.
- **Codex** outside every domain keeps its own `CODEX_HOME` — the
  identity's login, sessions and transcripts stay its own, and two identities
  with different homes stay apart in one run. The guard rides its argv as a
  `-c hooks.PreToolUse=[…]` config override, which Codex loads beside the
  home's own `hooks.json` and `config.toml` hooks (Linux and macOS). A run that also
  carries a run-level grant needs a per-run overlay home for its rules anyway,
  so there the overlay's rules file also forbids each keyring lookup command
  and common file commands taking a guarded path as their first argument (an
  exec-policy rule matches whole leading words only, so the guard is what
  matches a path anywhere in a call), and the overlay's `hooks.json` registers
  the guard beside the real home's own hooks, never reaching the real home; a
  hooks file of the home's own that cannot be read as a hooks document stops
  that run before the turn starts. A sealed turn's guard is in its sealed
  home. On Windows the overlay's entries are junctions (directories) and hard
  links (files), and Codex runs the guard hook through `cmd /C`, so its
  command is quoted for `cmd` there.
- **Codex hook trust.** A hook nobody reviewed runs only under trust:
  `codex exec` takes `-c features.hooks=true --dangerously-bypass-hook-trust`
  on its argv. `codex app-server` (every `--control` turn) refuses that flag
  (codex-cli 0.159.2 exits 2 on it), so it gets `-c features.hooks=true` alone
  and each thread it opens carries `bypass_hook_trust: true` in its
  `thread/start` / `thread/resume` `config` map, the one route the server
  reads it from. A person's own `codex` in a sealed `domain exec --harness
  codex:…` session passes neither, so the sealed home persists the guard's
  trust instead: its `config.toml` carries `[hooks.state."<hooks.json
  path>:pre_tool_use:0:0"] trusted_hash`, the hash Codex itself computes for
  the guard (drift-gated against the installed Codex's own `hooks/list`).
  Without it that session's Codex skipped the guard, and with it the run's
  allowlist.

The guard reloads exactly the configuration files the run loaded (they ride
its command line), because a sealed child's relocated home discovers none of
them. This is a boundary of blocked patterns, not an OS wall: a command that
never names a guarded path in its arguments is not stopped by it.

**Membership is a guard against an agent's ordinary commands, not an OS
boundary.** It is one environment variable, decided the same way by the guard
and by every decrypting read. On one machine under one account, a process
that sets it by a route the guard does not read (a script file it wrote and
then runs, another language's environment API) or reads the key file and
decrypts by itself is not stopped: the check, the guard and the audit keep an
agent's ordinary commands out of a domain and make every read through
oneharness attributable, while separate OS accounts or machines are what
hold a determined same-user process out.

### Exec

`oneharness domain exec NAME [--harness ID:VARIANT] -- COMMAND...` runs a
person's command inside the domain (`Domain::exec`): it opens a live area (or
inherits the one it runs inside, which it leaves open),
runs the command with the sealed environment above (the domain, the area, and
temporary, home and XDG directories inside it, with the scrubbed variables
removed), and removes the area when the command exits, also when a signal
stops it. The command keeps the caller's working directory and standard
streams, and its exit status is exec's. A `oneharness run` the command starts
uses the same live area and leaves it in place.

`--harness` takes only a variant the domain clears on its billing; any other
exits 2. Its billing is verified before the command starts, through
`domain::billing::prepare(.., interactive = true)`, which also adds the
variant's credential and a fresh configuration directory to the environment. A
failed check prints `billing` on stderr and exits 1 with the command never
started and no live area left. A `codex:` variant of an `api-key` domain is
checked by the Codex API-key preflight described above (login into a fresh
`CODEX_HOME`, the overlay and stored-login checks, then the key check), and its
command gets that `CODEX_HOME` and the variant's `OPENAI_API_KEY`.
