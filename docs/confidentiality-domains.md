# Confidentiality domains

A named `domain` seals a configuration. Domain names match `[a-z0-9-]+`. `ONEHARNESS_DOMAIN` applies the same
selection to nested calls. Configuration and `extends` retain their normal
layering. The report schema is 0.22 and history schema is 1.16 (domains arrived
in 1.14, the `sandbox` failure kind in 1.15). Without a domain, behavior is
unchanged apart from schema versions.

A `[domains.NAME]` declaration supplies exactly one absolute `root` or
`root_from` environment variable, and a `key` containing exactly one `keyring`
(service and account), absolute `file`, or `file_from` variable. Optional
`billing` selects `api-key` or `subscription` for every run, and an optional
`[domains.NAME.harness_billing]` table overrides it for each harness it names
by registry id. A harness it does not name uses `billing`. A chain entry of
that harness resolves to the cleared twin of that billing, and its run is
held to it. Naming `cursor` is also what switches Cursor on in the domain
(*Cursor in a domain* below). Optional `network` is `none` (the default: a
sealed tool command reaches no host) or `open` (*Network* below). A `network`
value other than those two, or a `harness_billing` entry naming no registry
harness or no billing, exits 2, naming the entry. `protect` contains
absolute paths protected like the root and defaults to empty. `skills` lists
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
falls through. The response has a fixed 60 seconds to arrive (less only when
the run's own `--timeout` is shorter), long enough for a loaded host; one still
missing then is a check that could not complete (below), not a billing failure.
Sealed Claude subscription turns also initialize before sending a
prompt and refuse API-key credential evidence; ordinary unsealed turns keep
their existing behavior.
Only a harness whose credential oneharness can verify runs sealed: Claude
Code under any billing, and Codex when the domain bills `api-key`. A sealed run
of Codex under `subscription` or no billing, or of OpenCode, Goose, Qwen,
Crush or Copilot under any, ends `billing` before any process is
spawned, builds no per-run overlay, leaves no live area of its own, and never
falls through to a later chain entry; `domain::billing::prepare` refuses the
same variants. Cursor is the exception: a chain passes over it instead
(*Cursor in a domain* below).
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
directory). One that is absent, readable by others, not text or malformed
ends the turn `billing`; one that is there but cannot be read is a check that could not
complete (below).

**Codex on an OpenAI API key.** Codex ignores `OPENAI_API_KEY`, so before a
sealed Codex turn of an `api-key` domain is spawned oneharness logs the
selected key into the run's own `CODEX_HOME` (a fresh directory at
`<live>/.codex/codex-<variant>-<run id>`, which Codex's sandbox keeps read-only to
the agent) with `codex login --with-api-key`, the key on stdin and on no argv. That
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
  key as a bearer credential answers a clean 200 (a redirect, another status
  or a 200 whose body is cut short refuses; no status at all, or no client to
  ask with, is a check that could not complete). `ONEHARNESS_CODEX_KEY_CHECK_URL` replaces the full
  `https://api.openai.com/v1/models` URL as its test seam; like the Anthropic
  seam it accepts `https`, or `http` only on a loopback host and port.

Codex has no prompt-less handshake, so the same check runs for every sealed
Codex start, a run's or `domain exec --harness codex:<variant>`'s, and for
every Codex entry of a chain before the first one starts; `--print-command`
runs none of it. A run's Codex turn is read as its `--json` event stream, and a
key revoked after the check is caught there: the first `error` or
`turn.failed` event naming the status `401` or `invalid_api_key` stops the
turn, which ends `billing`. `401` counts only as a status of its own, never as
digits of a port, address or identifier: Codex's transport retries name the
model server's URL, and one at `127.0.0.1:40123` is no refused key.

**A check that could not complete is no refusal.** A credential check that
learned nothing about the credential — a key file that is there but cannot
be read, a login that never exited (it could not start, or
hung), a key check with no answer, or a Claude Code billing handshake
unanswered at its 60-second deadline — does not end the turn `billing`. The candidate is sent no prompt and ends
`spawn-error`, unclassified, its `error` naming the harness and the step and
no path or value; a chain moves to its next entry, whose own check runs
before it does. What the check did find refusing the run — a key or login
that is absent, malformed, not the declared kind or refused by its provider,
or a live area holding a planted link — still ends `billing`, which no chain
passes. A sealed Codex turn never leases the shared app-server, which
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
start ends the turn `sandbox` rather than running a command without it.
Windows is not yet proven. Concurrent adversarial symlink swaps by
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
`RunResult` carries `domain` and `text_chars`, with empty outward text. The
one `error` it keeps is one oneharness writes itself for a credential check,
kept only when it is one of those messages word for word: a `billing`
ending's (the credential missing or not the declared kind before the start, a
handshake the harness ended without answering, a refused key) or a check that could not complete
(the step). Each names the harness and what was found, never a credential,
a path or anything the harness said. A `codex_reindex` record, in a result or
its stream line, keeps its reason and size and drops its `detail`, which quotes
the helper Codex.
Shared history uses existing line kinds: a domain-labelled `run-started`
without prompt, events with kind/index/timing/status/category/chars, and a run
with counts, usage, cost and timing (a Codex turn's `startup` among it). Tool categories are shell, read, edit,
search, web, agent and other. Pointers and index entries carry the domain.
The in-process `io::run::run` caller and its EventSink retain full content;
`domain::shape::event` and `domain::shape::report` define outward shaping.
Hook-driven `history record` honors `ONEHARNESS_DOMAIN` too.

A sealed turn's file changes (`docs/file-changes.md`) are recorded like any
other turn's. Their snapshots stay in the live area and are gone before it is
archived, the whole event goes only into the encrypted store, and shared history
gets its kind and size.

The full transcript, including all child outputs and failures, is encrypted
under `<root>/history/` with XChaCha20-Poly1305 and a fresh 24-byte nonce per
appended record (*On disk* below). Key files require Unix mode 0600. OS keyrings use macOS
Keychain, Windows Credential Manager, or Linux Secret Service when available.
`Domain::store` opens the configured backend; `DomainKey::from_bytes` and
`store_with` support a caller-held key. `put(kind,name,bytes)` returns the safe
opaque reference `<domain>:<kind>/<id>`. Each `get(reference,reader)` appends
an audit record before it decrypts, including supplied-key history reads. A
wrong key cannot decrypt.

**On disk.** Every encrypted object is one frame of raw bytes, its plaintext's
length plus 52:

| Bytes | Holds |
| --- | --- |
| 4 | the tag naming its kind (below) |
| 8 | the length of the ciphertext and its authentication tag, little-endian |
| 24 | the nonce |
| the plaintext's length, then 16 | the ciphertext, then its authentication tag |

The associated data is the object's name, a zero byte and the frame's tag.

| Tag | At | Named | Holds |
| --- | --- | --- | --- |
| `OH1b` | `history/<kind>/<id>`, one frame per append | `<domain>:<kind>/<id>` | the bytes `put` was given |
| `OH1a` | the same | the same | an archived file's record: its `path` and its `content` id |
| `OH1c` | `content/<content id>` | `<domain>:content/<content id>` | one archived file's bytes |
| `OH1f` | `files/<name>`, followed by the version's 16-byte UUID | `<domain>:files/<name>@<version>` | a shared file |

When a sealed run ends, each regular file of its live area is archived: its
bytes under `content/`, once per domain however many turns, runs or paths hold
them, and a record of its path in the run's session. The content id is an
HMAC-SHA256 of the bytes under the domain's key, so without the key the store
does not show which files it holds. A session needs the content its records
name: remove `content/` only with every session of the domain.

Every reader (`history show --domain`, `get`, `read_sealed_session`) is given an
archived file as one JSON line: `type` (`live-artifact`), `path`, `bytes` (the
file's exact bytes, an array of numbers) and `text` (the same bytes when they
are UTF-8, else `null`). `history show` prints one record at a time, and
`DomainStore::records_as` gives a library caller the same, so neither holds more
than one archived file at once. A content object that is missing or altered ends
the read with an error; `history show` exits 2, after the records before it.

Objects written before this layout, as JSON arrays of byte numbers, still read
back the same, and a session begun in it goes on in this one. An older
oneharness cannot read what this one writes.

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
(0600) or keyring entry, refusing overwrite. Directories above the root that
do not exist yet (a fresh host's `domains` directory) are created first,
owner-only (0700); existing ones are left as they are, and an existing root is
still refused. `domain show NAME` shows the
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
sealed tool commands reach no host (in an open domain, the settings add one
`httpProxyPort`; see *Network*). Before a sealed Claude Code turn is
spawned, `<bin> --version` is read: a release older than 2.1.314 (no
`blockWritesOutsideWorkingDirectories`), or output naming no release at all,
ends the turn `sandbox` unspawned.

**Codex** runs in one sealed sandbox, declared once
(`sandbox::CodexSealedSandbox`): the live area is its one writable root,
neither `/tmp` nor `$TMPDIR` is writable, and its commands reach a host
exactly when the domain opens its network (see *Network*). Each delivery
path reads it off that one declaration, on a first turn, a resumed one and a
retry alike:

| Mode | Network | `codex exec` | `codex exec resume` | Controlled `sandboxPolicy` |
| --- | --- | --- | --- | --- |
| `default` | closed | `-s workspace-write` | `-c sandbox_mode=workspace-write` | `{"type":"workspaceWrite","writableRoots":["<live>"],"networkAccess":false,"excludeSlashTmp":true,"excludeTmpdirEnvVar":true}` |
| `default` | open | `-s workspace-write` | `-c sandbox_mode=workspace-write` | `{"type":"workspaceWrite","writableRoots":["<live>"],"networkAccess":true,"excludeSlashTmp":true,"excludeTmpdirEnvVar":true}` |
| `auto` | closed | `--sandbox workspace-write` | `-c sandbox_mode=workspace-write` | `{"type":"workspaceWrite","writableRoots":["<live>"],"networkAccess":false,"excludeSlashTmp":true,"excludeTmpdirEnvVar":true}` |
| `auto` | open | `--sandbox workspace-write` | `-c sandbox_mode=workspace-write` | `{"type":"workspaceWrite","writableRoots":["<live>"],"networkAccess":true,"excludeSlashTmp":true,"excludeTmpdirEnvVar":true}` |
| `read-only` | closed | `--sandbox read-only` | `-c sandbox_mode=read-only` | `{"type":"readOnly","networkAccess":false}` |
| `read-only` | open | `-c sandbox_mode=read-only -c default_permissions="oneharness_sealed_read_only" -c permissions.oneharness_sealed_read_only.extends=":read-only" -c permissions.oneharness_sealed_read_only.network.enabled=true` | `-c sandbox_mode=read-only -c default_permissions="oneharness_sealed_read_only" -c permissions.oneharness_sealed_read_only.extends=":read-only" -c permissions.oneharness_sealed_read_only.network.enabled=true` | `{"type":"readOnly","networkAccess":true}` |
| `plan` | closed | `--sandbox read-only` | `-c sandbox_mode=read-only` | `{"type":"readOnly","networkAccess":false}` |
| `plan` | open | `-c sandbox_mode=read-only -c default_permissions="oneharness_sealed_read_only" -c permissions.oneharness_sealed_read_only.extends=":read-only" -c permissions.oneharness_sealed_read_only.network.enabled=true` | `-c sandbox_mode=read-only -c default_permissions="oneharness_sealed_read_only" -c permissions.oneharness_sealed_read_only.extends=":read-only" -c permissions.oneharness_sealed_read_only.network.enabled=true` | `{"type":"readOnly","networkAccess":true}` |

`bypass` is refused before spawn on both paths. The table is the code's own
rendering: the core test
`the_documented_sealed_codex_sandbox_table_is_the_one_built` builds each cell
from the sealed turn's argv and `turn/start` policy and fails when this text
differs (`<live>` is the live area).

A `workspace-write` turn's root, exclusions and network come from the sealed
home's `config.toml`, which gains, merged key by key:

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

A read-only `codex exec` turn of an open domain (a judge's, say) keeps its
disk read-only and reaches the network through Codex's own `:read-only`
permission profile with its network enabled (the `default_permissions` and
`permissions.*` overrides in the table's open read-only rows).
Its sandbox is spelled `-c sandbox_mode=read-only` on a fresh turn too,
because the `--sandbox` flag beats a selected permission profile while the
config spelling yields to it (codex-cli 0.177.4 and 0.179.0, measured; Codex
has no other read-only sandbox with a network). A controlled turn needs none
of this: the app-server's `readOnly` policy takes `networkAccess` itself. An
unsealed controlled turn keeps each mode's own policy (`dangerFullAccess`
under `bypass`, `workspaceWrite` on its working directory with no network
under `auto`, `readOnly` otherwise).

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
`mcp_servers`, `tools`, `profile`, `profiles`, and `default_permissions` and
`permissions`, since a selected permission profile replaces the sandbox
outright), a Codex `--enable` or
`--disable` feature switch, a directory the harness would treat as its own
to write (`--add-dir`, Codex's `-C` / `--cd`), a non-empty
`excludedCommands`, `--dangerously-skip-permissions`, `--permission-mode
bypassPermissions` (or `--permission-mode=bypassPermissions`), a Claude Code
`--settings` argument that is not an inline JSON object or that names
`permissions` or a `sandbox` key other than `excludedCommands`, `--search` or a
`web_search` other than `disabled` — or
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
sandbox helper runtime" or (macOS) "failed to prepare Seatbelt sandbox" on its
stderr, in an error event or in a command's output; and, on macOS, a command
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
(outbound traffic is: in a domain whose `network` is `none`, sealed tool
commands reach no host). Claude Code reads
project and local settings beside the per-run `--settings`, so a project's
`.claude/settings.json` inside the area is read too.

### Network

`network = "none"`, or no `network` key, keeps every setting above: a sealed
tool command, and every program it starts, reaches no host, on this machine
or elsewhere. Only the domain's own `network` can open it. No flag, role,
variant, `ONEHARNESS_*` variable, project file or tool call can.
A Claude Code `--settings` argument that names `permissions`, or a `sandbox`
key other than an empty `excludedCommands`, or is not an inline JSON object
(a path), exits 2 naming it. So does a Codex `-c` override of
`sandbox_workspace_write`, as listed under *Refusals*. A project's
`.claude/settings.json`, `.claude/settings.local.json` or `.codex/config.toml`
asking for hosts opens nothing: the per-run settings decide the network.

`network = "open"` lets a sealed turn's shell commands, and the programs they
start (an agent-written script included), make ordinary HTTP and HTTPS
requests to any host, on a first turn and on a resumed one. No host is named
in any configuration. It is the simplest setting each harness's sandbox has:

- **Codex:** `[sandbox_workspace_write] network_access = true` in the sealed
  home's `config.toml`, `networkAccess: true` on a controlled turn's
  `turn/start` policy under every mode, and under `read-only`/`plan` on
  `codex exec` the permission profile above. No proxy is involved: Codex's
  own sandbox lets its commands reach the host directly. Everything else
  above is unchanged: `workspace-write` writable only inside the live area
  (a read-only turn's disk stays read-only), `web_search = "disabled"`, no
  MCP server, and the sealed home's `config.toml` and `hooks.json` read-only
  to the agent under `<live>/.codex/`. Its commands reach servers on this
  machine too.
- **Claude Code:** its own sandbox proxy refuses every host its settings do
  not list, and the list takes no wildcard. So for each run with a sealed
  Claude Code turn in an open domain, oneharness starts a small HTTP proxy
  of its own inside the `oneharness run` process, and the per-run settings
  point the sandbox at it with `sandbox.network.httpProxyPort`. Everything
  else in those settings is unchanged. The proxy:
  - filters no host and no port;
  - passes a `CONNECT` through as a byte tunnel, so HTTPS stays encrypted
    end to end and is never decrypted;
  - sends a plain HTTP request on with `Connection: close`;
  - stores and logs nothing from a request or a response;
  - listens on `127.0.0.1` only, on a port the system picks;
  - starts only for a sealed Claude Code run of an open domain, and stops
    when that run ends, closing every tunnel it holds. Because it lives in
    the run's own process, an interrupted or killed run takes it with it.

  A proxy that cannot start (for example, no loopback connection can be
  made) ends the turn `sandbox` before any prompt leaves, and the chain
  never falls through. A run of a closed domain starts no proxy. Its
  commands cannot reach another run's proxy either: the sandbox lets them
  reach only its own proxy.

  **What Claude Code still blocks under `open`.** Its sandbox sets `no_proxy`
  to `localhost`, `127.0.0.1`, `::1`, `169.254.0.0/16`, `10.0.0.0/8`,
  `172.16.0.0/12` and `192.168.0.0/16`, and a client sends those addresses
  past the proxy, where nothing is reached. So servers on this machine that
  are addressed as `localhost` or `127.0.0.1`, and private network addresses,
  stay unreachable. A server on this machine addressed by a host name
  (such as the machine's own name) does go through the proxy. Clients that
  ignore `no_proxy`'s address ranges (Python's `urllib`, for example) send
  private addresses to the proxy, which reaches them. The proxy carries only
  HTTP and `CONNECT`. Other traffic also stays blocked: raw TCP or UDP
  sockets, and anything sent through the sandbox's SOCKS proxy, which keeps
  Claude Code's own empty host list. A person's `domain exec --harness
  claude-code:…` session keeps the closed network in every domain, because
  the proxy lives only as long as a run.

Nothing else changes under `open`. Writes stay contained to the live area.
The web tools (Claude Code's `WebFetch`/`WebSearch`, Codex's web search) and
MCP stay off. The encrypted store and every outward-shaping rule are as they
are. The settings that hold the run stay as they were written, whatever the
agent tries. The `skill-isolation` journeys against the real CLIs prove all
of it, for both `open` and `none`. Claude Code's journeys address their
servers by this machine's host name, one over HTTP and one over HTTPS. The
`domain_sandbox` journeys prove the proxy's own guarantees.

**An open domain does not limit where an agent sends data.** Any command the
allowlist grants can send whatever the agent reads, the domain's plaintext
included, to any host it names. Declare `open` only for a domain whose
content may leave by the network. A caller that needs a limit must set it in
the agent's instructions and in review.

### Cursor in a domain

oneharness drives Cursor as `cursor-agent`, whose install also links `agent`
to the same binary. No `grok` command is driven.

**Switching it on.** A domain switches Cursor on by naming it in
`harness_billing`:

```toml
[domains.acme.harness_billing]
cursor = "subscription"            # or "api-key"; a harness not named uses `billing`
```

A sealed chain in a domain that does not name `cursor` passes over each
Cursor entry at its place, whether or not a variant is cleared for the
domain. The entry's result is `status: "skipped"`, `failure_kind:
"unsupported_input"`, `failure_kind_source: "domain:not-switched-on"`. No
process is spawned and no prompt leaves, and the chain goes on to its next
entry. A sealed run whose only entries are Cursor ones is refused (exit 2),
as before.

**Its login.** A Cursor variant cleared for a domain that names it has a
scratch configuration of its own in the live area,
`<live>/harness/cursor-<variant>/`, the `XDG_CONFIG_HOME` and
`CURSOR_CONFIG_DIR` a sealed Cursor turn is measured under (with `HOME` at
`<live>/home`), so its login sits at
`<live>/harness/cursor-<variant>/cursor/auth.json`. The person's own Cursor
login and settings are never read, changed or invalidated. Before any prompt
leaves, oneharness proves which login the run would use. In that file an
`apiKey` marks an API-key login, and tokens alone mark a subscription.
`CURSOR_API_KEY` is selected through the same layers as the other sealed
keys.

- No Cursor binary: `skipped` and the chain falls through.
- No login at all: `skipped`, `failure_kind: "auth"`,
  `failure_kind_source: "domain:cursor-login"`. The chain falls through.
- A login other than the declared one, a key and a stored login together,
  or a login file that cannot be read: the run ends `billing` before any
  prompt leaves, and never falls through.
- The declared login: the entry is checked against the sealed guarantees
  below.

**Its guarantees.** A sealed Cursor run must meet every sealed guarantee.
Measured on `cursor-agent` 2026.12.15 against a scripted stand-in for its
service, with `sandbox.mode = "enabled"`, an allowlist approval mode and
`CURSOR_FORCED_SHELL_EGRESS=1` (without it, an allowlisted command runs
unsandboxed):

| Guarantee | `network = "none"` (`sandbox.networkAccess = "user_config_only"`) | `network = "open"` (`"allow_all"`) |
|---|---|---|
| Shell network | met: a shell `curl` to a local server reached nothing | **unmet**: a shell `curl` still reached nothing |
| Web tools off | **unmet**: the service's web fetch runs outside the sandbox and reached a local server under every setting | **unmet**: same |
| Tools contained to the live area | **unmet**: shell and write-tool writes under the temp directory landed outside the area (elsewhere they were refused) | **unmet**: same |
| MCP off | met: a project `.cursor/mcp.json` server did not start | met |
| No project or user setup outside the sandbox | **unmet**: a project `.cursor/hooks.json` `beforeShellExecution` hook wrote outside the working directory | **unmet**: same |
| Resume | met: `--resume` continued the session on the scratch configuration | met |
| Login, settings, sessions and transcripts in the live area | met: the login in `xdg/cursor/auth.json`, transcripts under `home/.cursor/projects/*/agent-transcripts/` | met |
| Export checks read its sessions | **unmet**: no export check reads its transcripts | **unmet**: same |

Because guarantees are unmet under both settings, a domain that names
`cursor`, with its declared login present, still passes Cursor over at its
place. Its result is `skipped`, `unsupported_input`, with
`failure_kind_source: "domain:unmet:web-tools-off"` naming an unmet
guarantee. The service receives no prompt, and the chain goes on. The
`skill-isolation` journey `cursors_sealed_guarantees_tried_on_its_real_command_closed_and_open`
re-measures every row against the installed release and fails when one
changes.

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
- **Limits:** a sealed run whose grant `grant::plan` withholds (on Windows, or a
  harness other than Claude Code and Codex) exits 2 naming the reason. Not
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
run goes on. A Codex run carries its rollouts (`sessions/`) the same way, from
the sibling homes under `<live>/.codex/`; no other harness inherits anything. A run in another live area, of the same domain or another,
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

**Putting a file in from outside.**

```sh
oneharness domain put <DOMAIN> <FILE> --from <PATH|-> [--config <PATH>]...
```

is write-only: it stores the bytes of `--from` (a path, or `-` for standard
input) verbatim as FILE, which must be a name the domain's `files` declares, encrypted as a new version exactly as a close seals
one, so every reader of the store reads it. Under the store's files lock it
checks only whether `<root>/files/FILE` exists, never opening it. When a
version is already stored, it writes nothing and keeps that version; it never
replaces one. Either way the answer is the same — exit 0 and nothing on stdout
or stderr — so a caller cannot tell whether the file was already stored. It is
refused with exit 2 and a one-line reason, before anything is stored, for an
undeclared FILE, an unreadable or missing `--from`, an uninitialized domain or
an unreadable key. It never decrypts or reads a stored file, opens no live
area, runs nothing in the domain, reads no history or audit record and writes
none, and prints no path under the root. Sending work into a domain exposes
nothing it holds, so any session may run `put` and `init`: the guard of a turn
sealed in another domain lets them through (below).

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
network = "none"                       # the default; "open" lets sealed shell commands reach any host (see Network)
skills = ["/abs/skills/sealed-domain"] # copied into each sealed run's fresh config dir
files = ["privateterms.yaml"]          # shared, encrypted; at $ONEHARNESS_DOMAIN_FILES/privateterms.yaml while a live area is open
protect = ["/home/me/.config/chromium"] # more paths protected like the root

[domains.phi.harness_billing]          # a harness not named uses `billing`; naming cursor switches it on
cursor = "subscription"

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
(`export`), the rules each run is handed that keep it off the paths of every
domain but its own, with a guard hook beside them in a turn sealed in another
domain, and the way a cleared person gets in (`exec`). With no domain declared
none of them changes anything.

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
passing its `timeout_secs` or by not starting at all, is an `error`.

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

### Outside every domain

A run outside every domain works on nothing a domain protects, so oneharness
never inspects its tool calls: no shell command and no file write is refused
because of the words in it. While its configuration declares a domain, the run
is handed path rules only, for each declared root, key and `protect` path:

- **Claude Code** gets a per-run `--settings` file with a `Read` and an `Edit`
  deny for each path and everything beneath it, and no hook of oneharness's.
  The file is removed when the run ends.
- **Codex** gets no hook, no hook-trust flag and no rule: it runs on its own
  `CODEX_HOME` with that home's own hooks, exactly as with no domain declared,
  on `exec` and `app-server` alike. A run that carries a run-level grant needs
  a per-run overlay home for its rules anyway (Linux and macOS), so there the
  overlay's rules file also forbids common file commands (`cat`, `ls`, `rm` and
  the like) from taking one of those paths as their first argument. It forbids
  no key-lookup command, and the overlay links the home's own `hooks.json`.

**What is not refused.** Outside a domain, oneharness does not refuse a shell
command that names the domain's key or root, reads its key from the OS keyring,
or steps into it (`oneharness domain exec`, or setting `ONEHARNESS_DOMAIN`). The
path rules above are the harness's own to apply, and stop only what it matches
against them: Claude Code holds a shell command it recognizes as reading a file
to its `Read` denies too, so it refuses `cat <key>` itself, while
`test -s <key>` runs. The domain's records stay encrypted, a decrypting read is still
refused outside the domain (`history show`, above), and one made inside it is
audited. None of that stops a determined process running as the same user, which
can read the key file and decrypt by itself: separate OS accounts or separate
machines are what keep one out.

A declared root, key or `protect` path that is not absolute, is not Unicode or
holds a control character stops every `oneharness run` under that configuration
with exit 2, before any harness starts.

### Keeping a sealed turn out of other domains

A turn sealed in one domain is held out of every other declared one by the
same path rules and by a guard hook that reads its tool calls. Oneharness
registers that hook itself, for sealed turns only; it is no command for a host
to register, and `oneharness domain --help` does not list it. Run outside every
domain (`ONEHARNESS_DOMAIN` unset or empty) and without `--allowlist`, it reads
no configuration, judges nothing, prints nothing and exits 0, so a hook an
earlier release registered refuses nothing. Any other value of
`ONEHARNESS_DOMAIN`, one that is no domain's name included, or an
`--allowlist`, brings every check below.

`oneharness domain guard --format claude-code|codex` reads the harness's
PreToolUse payload on stdin and answers a deny in that harness's own shape
(the nested `hookSpecificOutput` verdict both Claude Code and Codex read), or
nothing at all for a call it allows. It denies a tool call whose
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
  string of the call (a file-writing tool's file text aside, below):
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
  no domain is unchanged. `domain put` and `domain init` read nothing the
  domain holds, so they pass from another domain — unless the call also names a
  guarded path, as a `put --from` under the root or at the key does. Commands are split at shell operators (an operator
  inside quotes splits too, which only ever finds more), so a substitution
  `$(...)` or a chained command is read as its own command.

  This step check is not applied to the text a file-writing tool writes, since
  writing a line starts nothing: Claude Code's `Write` (`content`), `Edit` and
  `MultiEdit` (`old_string`, `new_string`) and `NotebookEdit` (`new_source`),
  and Codex's `apply_patch` (the patch). A script or document that says how to
  enter a domain can so be written from inside another. That text is still denied
  for a guarded path or a keyring lookup, the call's other fields (its file
  path) are checked in full, and a shell command is too, even one that only
  writes such a line into a file (a heredoc, `echo ... > file`): the guard
  cannot tell what a shell runs.

A payload that is not a hook payload carrying a tool's input object, a
configuration it cannot load, or a declared root, key or `protect` path that is
not absolute, is not Unicode or holds a control character is denied: inside a
domain the guard never waves through a call it could not check. A root or key
held by an environment variable that is unset where the guard runs names no
path there, so only that domain's other paths are guarded.
The deny's reason names no path, domain or command.

Isolation is per target domain. While another domain is declared, a sealed
turn is handed rules for each root, key and `protect` path of every declared
domain but its own, plus the guard hook:

- **Claude Code** gets the `Read` and `Edit` denies above and the guard under
  `hooks.PreToolUse` in its per-run `--settings` file, which is inside its live
  area. A mocked run's own hook rides the same file.
- **Codex** gets an overlay of its sealed home (Linux and macOS) whose rules
  file forbids each keyring lookup command and common file commands taking a
  guarded path as their first argument (an exec-policy rule matches whole
  leading words only, so the guard is what matches a path anywhere in a call),
  and whose `hooks.json` registers the guard beside the sealed home's own,
  which holds the turn to its allowlist (above).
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

The guard reloads exactly the configuration files the sealed run loaded (they
ride its command line), because a sealed child's relocated home discovers none
of them. This is a boundary of blocked patterns, not an OS wall: a command that
never names a guarded path in its arguments is not stopped by it.

**Membership is a check on an agent's ordinary commands, not an OS
boundary.** It is one environment variable, decided the same way by the guard
and by every decrypting read. On one machine under one account, a process
outside every domain can set it, and a sealed one can by a route the guard does
not read (a script file it wrote and then runs, another language's environment
API); either can read the key file and decrypt by itself. The check and the
audit make every read through oneharness attributable, and the guard keeps a
sealed turn's ordinary commands out of other domains, while separate OS
accounts or machines are what hold a determined same-user process out.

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
