![oneharness](docs/assets/oneharness-banner.png)

# oneharness

One CLI across many agentic coding harnesses. `oneharness` drives **Claude Code,
Codex, OpenCode, Goose, Qwen Code, Crush, GitHub Copilot CLI, and Cursor** through
a single non-interactive interface, runs them as a **fallback chain** (the first
that can run does; `--run-mode parallel` runs them all at once), and returns
**one stable JSON shape** built for programmatic consumers — behind a
human-readable default view for the person at the terminal.

It exists to make cross-harness automation boring: instead of hand-rolling a
`run_agent()` for each tool — different flags, different output, different
"don't prompt me" switch, different skip-if-not-installed dance — you call one
command and read one JSON document (`--format json`, or `--compact`).

```console
$ oneharness run --all --run-mode parallel --prompt "Reply with the single word: pong" --model haiku --format json
```

```jsonc
{
  "schema_version": "…", // the contract version this binary emits
  "oneharness_version": "0.1.0",
  "prompt": "Reply with the single word: pong",
  "model": "haiku",
  "resume": null,
  "fork": false,
  "bypass_permissions": true,
  "dry_run": false,
  "config_files": ["/home/me/.config/oneharness/config.toml"],
  "results": [
    {
      "harness": "claude-code",
      "bin": "claude",
      "available": true,
      "status": "ok",
      "exit_code": 0,
      "duration_ms": 1840,
      "command": ["claude", "-p", "Reply with…", "--permission-mode", "bypassPermissions", "--output-format", "json"],
      "output_format": "json",
      "text": "pong",
      "text_source": "json:result",
      "usage": { "input_tokens": 1234, "output_tokens": 8, "cache_read_tokens": 7, "cache_write_tokens": null, "cost_usd": 0.0095 },
      "usage_source": "json",
      "session_id": "0f3c…",
      "observed_model": null,
      "events": null,
      "events_source": null,
      "skills_invoked": null,
      "failure_kind": null,
      "work": null,
      "failure_kind_source": null,
      "stdout": "{\"type\":\"result\",\"result\":\"pong\"…}",
      "stderr": "",
      "error": null
    },
    { "harness": "codex", "available": false, "status": "skipped", "error": "`codex` not found on PATH; harness skipped. Install it: npm install -g @openai/codex", "…": "…" }
  ]
}
```

## Supported harnesses

The table doubles as the **config support matrix**: each column after the
binary is a unified setting (CLI flag and/or `oneharness.toml` field) and shows
how — or whether — it reaches that harness.

| id | CLI | default binary | auth identity axis | `model` | `system` | `reasoning` | bypass mode requested | synced config file | allow / deny | hooks | output format | `--resume` (continue / fork) | `usage` headroom |
|----|-----|----------------|--------------------|:-------:|----------|-------------|-----------------------|--------------------|:------------:|:-----:|:-------------:|:---------:|-------------|
| `claude-code` | Claude Code | `claude` | `CLAUDE_CONFIG_DIR`, `ANTHROPIC_API_KEY` (live-proven) | ✓ | native flag | `--effort` | `--permission-mode bypassPermissions` | `.claude/settings.json` | ✓ / ✓ | ✓ | ✓ | `--resume` + `--fork-session` | `headroom` (`get_usage`) |
| `codex` | OpenAI Codex CLI | `codex` | `CODEX_HOME`, `CODEX_API_KEY` (live-proven) | ✓ | prepended | `model_reasoning_effort` | `--dangerously-bypass-approvals-and-sandbox` | `.codex/rules/oneharness.rules` | ✓ / ✓ (`Bash` prefix rules) | — | ✓ | `exec resume <id>` (linear) | `headroom` (app-server) |
| `opencode` | OpenCode | `opencode` | `ANTHROPIC_API_KEY` (live-proven); stored auth (mapped, unproven) | ✓ | prepended | config only | `--dangerously-skip-permissions` | `opencode.json` | via `settings` | — | ✓ | `--session` + `--fork` | no plan quota |
| `goose` | Goose | `goose` | `GOOSE_PROVIDER` + `OPENAI_API_KEY` (live-proven); stored auth (mapped, unproven) | — | prepended | — | (runs unattended) | — | — | — | — | `--resume --name` (linear)¹ | no plan quota |
| `qwen` | Qwen Code | `qwen` | `OPENAI_API_KEY` + base URL (live-proven); OAuth/Coding Plan (mapped, unproven) | ✓ | prepended | config only | `--yolo` | `.qwen/settings.json` | ✓ / ✓ (interactive) | — | ✓ | `--resume` (linear) | no reader |
| `crush` | Crush | `crush` | `ANTHROPIC_API_KEY` (live-proven); stored login (mapped, unproven) | ✓ | prepended | config only | `run -q` (non-interactive) | `crush.json` | ✓ / ✓ | — | — | `--session` (linear) | no reader |
| `copilot` | GitHub Copilot CLI | `copilot` | token/BYOK/stored login (mapped, unproven; no usable host quota) | ✓ | prepended | `--reasoning-effort` | `--allow-all-tools --allow-all-paths --no-ask-user` | — | — | — | — | `--resume` (linear)¹ | `headroom` (GitHub API) |
| `cursor` | Cursor CLI | `cursor-agent` | API key/browser login (mapped, unproven; credentials absent) | ✓ | prepended | `--model 'M-<effort>'` | `--force` (`--trust` under `--no-bypass`) | `.cursor/cli.json` | ✓ / ✓ | — | ✓ | `--resume` (linear) | plan tier only |

The `usage` column shows how much subscription headroom
[`oneharness usage`](#subscription-headroom-oneharness-usage) can report for that
harness. Three expose real remaining-quota windows and one exposes a plan tier;
the other four cannot, and the column distinguishes *why*: **no plan quota**
means the quantity does not exist (OpenCode Zen is pay-as-you-go, Goose has no
first-party plan), while **no reader** means a real quota exists that the CLI
exposes no non-interactive way to read (Crush's Hyper credits, Qwen's weekly
Coding Plan quota).

The `--resume` column shows each harness's headless continuation flag and whether
it can **fork** (`run --resume <id> --fork`: branch a new session from the resumed
one, leaving the original — and its cached prefix — untouched). Only Claude Code
(`--fork-session`) and OpenCode (`--fork`) fork headlessly; the rest *resume
linearly* (append in place), and `--fork` is a usage error for them, never a
silent linear resume. ¹ Goose and Copilot emit no session id to stdout headlessly,
so their continuation handle is **caller-supplied** (a `--name`, or a minted UUID
respectively) and reused on the next run — `session_id` stays `null` for them
(nothing to extract); every other harness reports an id oneharness captures.

Above `--resume` sits the higher-level **`--session <name>`** (see the *Session
handle* section): a stable, caller-owned name oneharness maps to the harness's
native session id in a small store, so a consumer threads **one name** across
turns instead of extracting and re-passing the id itself. It is supported exactly
for the harnesses that expose a session id headlessly — `claude-code`, `opencode`,
`codex`, `cursor`, `qwen` (`session_capable: true` in `oneharness list`); for the
rest (which have no id to bind a name to) `--session` is a loud usage error. A
named session automatically selects that harness's session-id-bearing output
format unless you explicitly set `--output-format`/config `output_format`; an
explicit format remains authoritative only when it can emit the id, otherwise the
run fails with a usage error before spawning.

**Cursor's command is `cursor-agent`.** That is the binary oneharness resolves
and the one its sealed journeys drive (release 2026.12.15; the install also
links `agent` to the same binary). No `grok` command is driven. In a
[confidentiality domain](docs/confidentiality-domains.md#cursor-in-a-domain)
Cursor is off unless the domain's `[domains.NAME.harness_billing]` names
`cursor`. A chain passes over an entry that is off, says so in its result, and
sends that entry no prompt. Measured on its real command, `cursor-agent` misses
some sealed guarantees under either `network` setting, so even a domain that
names it passes it over at its place, naming the guarantee it misses
(`web-tools-off`). Before that, an absent Cursor or one with no login falls
through (`auth`), and a login other than the declared one ends the run
`billing` before any prompt leaves.

**A domain's network.** A domain with `network = "open"` lets a sealed run's
shell commands make ordinary HTTP and HTTPS requests to any host. Codex does
this through its own sandbox setting. Claude Code does it through a proxy that
oneharness runs on `127.0.0.1` for that run alone. The proxy filters nothing,
passes HTTPS through undecrypted, and keeps nothing. Claude Code still sends
`localhost`, `127.0.0.1` and private addresses past it, so those stay blocked.
`network = "none"`, or no key, reaches no host. Only the domain's own
declaration can open it. An open domain does not limit where an agent sends
data, so a caller that needs a limit must set it in the agent's instructions
and in review. See
[Network](docs/confidentiality-domains.md#network).

- **`model`** — ✓ means the harness takes a model flag. Goose selects its model
  from its own provider config, so `model` is intentionally not mapped for it.
- **`system`** — "native flag" means the system prompt maps to a real flag
  (Claude Code's `--append-system-prompt-file`); "prepended"
  means the text is folded into the user prompt —
  it always reaches the model, never silently dropped.
- **`reasoning`** — reasoning / thinking effort (`--reasoning <effort>` /
  `ONEHARNESS_REASONING` / config `reasoning`, and per harness next to its
  `model`), an opaque string forwarded verbatim in each harness's native shape:
  Claude Code's `--effort` (low/medium/high/max/auto), Codex's `-c
  model_reasoning_effort=` (minimal…xhigh), Copilot's `--reasoning-effort`
  (low/medium/high), and Cursor's model-id tier suffix (`--model claude-opus-4-8`
  + `--reasoning high` → `--model claude-opus-4-8-high`; cursor-agent bakes the
  effort into the model name and rejects a bracketed `[effort=…]`, so Cursor needs
  a base model whose family accepts the tier suffix, and a loud usage error when
  no model is set). Effort is a provider/model capability with no shared spelling, so
  oneharness does not interpret the value — an effort the model rejects surfaces
  as that harness's own error, never a guess. The remaining harnesses set effort
  only in their own config file (OpenCode, Qwen, Crush) or expose no headless
  knob at all (Goose), so `--reasoning` is a **loud usage error** for those rather
  than a silent drop; scope the setting per harness when a selection mixes capable
  and incapable ones. (`supports_reasoning` in `oneharness list`; each capable
  harness's delivery is drift-alarmed live by `oh_reasoning_enforce`.)
- **synced config file** — the project-scoped file `oneharness sync` merges the
  unified settings into. Because the policy lands in each harness's *own*
  config, it also governs the tools when used directly — oneharness is not in
  the loop at run time. Codex's target is not a config file but its own
  execpolicy rules file, which oneharness owns and rewrites whole (Codex reads
  it once the project is trusted — see *Syncing harness configs*). Goose reads
  only user-global config, and Copilot takes permission rules only as flags
  (deliverable via `[harness.copilot] args`), so they have no sync target.
- **allow / deny** — whether `allowed_tools` / `denied_tools` lists have a
  place in that file, in each harness's own rule syntax: Claude Code, Qwen, and
  Cursor use `permissions.allow` / `permissions.deny`. Qwen's rules govern its
  *interactive* approval flow only — live testing showed its headless mode
  never auto-approves from settings (only the `-y` CLI flag executes
  approval-gated tools), so synced qwen rules protect regular usage, not
  headless runs. Crush uses
  `permissions.allowed_tools`, with deny mapped to `options.disabled_tools`
  (the tool is hidden entirely — its strongest deny). Codex takes the same
  Claude-dialect lists, translated rule by rule into `prefix_rule(...)`
  statements (`allow` / `forbidden`); a rule its patterns cannot express is
  reported per rule in `unmapped_rules`, never widened. OpenCode's `permission`
  is a policy map, not a list, so the lists are rejected for it — express it
  with `[sync.harness.opencode.settings]` instead. A rule aimed at a harness
  with no mapping is a parse error (`[sync.harness.<id>]` fields) or reported
  `unmapped` (the top of `[sync]`) — never silently dropped.
- **hooks** — Claude Code's `hooks` table in `.claude/settings.json`. Other
  harnesses keep hooks in places oneharness doesn't manage yet (Copilot's
  `.github/hooks/`, Cursor's `hooks.json`, OpenCode's JS plugins).
- **output format** — ✓ means the harness takes a format flag the
  `output_format` setting maps onto; a `—` harness emits plain text and the
  setting only changes how `text` is extracted. Codex defaults to its `--json`
  stream so plain runs capture `thread_id`; Qwen remains text by default and is
  upgraded to `stream-json` automatically when `--session` needs its id.
- **`--resume`** — the flag each adapter maps `run --resume <session>` onto
  (every harness supports headless continuation). The cell also shows whether the
  harness can **fork** (`--fork`): Claude Code and OpenCode branch a new session
  from the resumed one; the rest *resume linearly* (append in place), so `--fork`
  is a usage error for them, never a silent linear resume.

The remaining unified settings — `timeout`, `env`, `bin`, per-harness `args`,
`cwd`, selection — are enforced by oneharness itself at run time, so they work
for **every** harness — as does `--schema` ([structured output](#structured-output),
prompt-based where a harness has no native schema flag).
`oneharness list --format json` prints this registry as JSON, including each
adapter's exact command, its `sync_file`, and `supports_resume` /
`supports_fork` / `supports_native_schema` / `supports_replace_system` /
`supports_reasoning` / `supports_allowed_tools` / `supports_denied_tools` /
`supports_hooks` capability flags.

## Install

```console
# from PyPI (per-platform wheel wrapping the prebuilt binary — no Rust toolchain)
pip install oneharness-cli          # installs the `oneharness` command
# or from npm (per-platform package wrapping the prebuilt binary — same promise)
npm install -g oneharness-cli       # also installs the `oneharness` command
# typed Node API (includes the matching CLI package)
npm install @oneharness/sdk
# typed Python API (includes the exact matching CLI package)
pip install oneharness-sdk
# or the latest prebuilt release for your platform via the install script
curl -fsSL https://raw.githubusercontent.com/nickderobertis/oneharness/main/scripts/install.sh | sh
# or pin a release tag / install directory
curl -fsSL https://raw.githubusercontent.com/nickderobertis/oneharness/main/scripts/install.sh \
  | sh -s -- --version v0.1.0 --to ~/.local/bin
# or from crates.io / a published release tag
cargo install oneharness --locked
cargo install --git https://github.com/nickderobertis/oneharness --tag v0.1.0 --locked
# or from a clone
cargo install --path .
# or just build the release binary
just build-release            # -> target/release/oneharness
```

A tagged release ships five ways: **PyPI** wheels (`pip install oneharness-cli`,
the distribution is `oneharness-cli`, the command is `oneharness`), **npm**
per-platform packages (`npm install -g oneharness-cli`, same distribution name,
same command), **crates.io** (`cargo install oneharness`), prebuilt checksummed
binaries on its
[GitHub Releases](https://github.com/nickderobertis/oneharness/releases) page, and
`cargo install --git`. Every channel covers every platform
[`release-platforms.toml`](release-platforms.toml) declares — the one list, which
a drift gate holds each channel to. Among them is **Windows ARM64**: the
`aarch64-pc-windows-msvc` release binary (`oneharness.exe` in a `.zip`, which
`install.sh` selects on a Windows ARM64 host even from an x64-emulated shell),
the `win_arm64` `oneharness-cli` wheel, and the `@oneharness/cli-win32-arm64` npm
package. The PyPI and npm CLI packages
both wrap the **prebuilt** binary — no Rust toolchain, no compile — carrying the
platform-specific binary in a per-platform artifact (a wheel; an
`@oneharness/cli-<platform>-<arch>` optional dependency) that the package manager
selects for your OS and CPU. Building from source requires a stable Rust
toolchain and [`just`](https://github.com/casey/just).
The same release publishes matching `@oneharness/sdk` and `oneharness-sdk`
language clients; each pins its packaged CLI dependency to that exact version.

Applications can use `@oneharness/sdk` (Node 20+) or `oneharness-sdk` / the
`oneharness_sdk` import (Python 3.9+) for the same complete surface: `run`,
streaming run, registry `list`/`detect`, and history lookup/list/watch. Both
streaming methods are async iterators; every JSONL envelope is validated before
it is yielded, and breaking or cancelling an iterator terminates the subprocess.
Both SDK distributions are stamped from the root Cargo version and depend on the
exact matching `oneharness-cli` package.

The SDK declarations, input contracts, and runtime validation schemas are
generated from one Rust JSON Schema bundle and drift-checked on every gate run.
Outputs preserve unknown fields for additive forward compatibility; inputs are
strict, so unknown option names and misspellings fail before a subprocess starts.
`HistoryStreamEnvelope` has no independent schema version: its event variant is
an opt-in additive capability behind history watch's `events` option. Existing
callers that omit that option continue to receive only `record` envelopes, while
the nested event/run lines remain governed by the current history schema;
readers also accept prior event-sourced versions.
Missing history records, sessions, and watch cursors raise a typed
`HistoryNotFoundError`. See the [Node SDK guide](npm/oneharness-sdk/README.md) and
[Python SDK guide](python/oneharness-sdk/README.md).

Both clients cover every verb this CLI exposes, and both build their command
lines from the same declared manifest rather than naming flags of their own, so
no consumer has to drop to raw argv for anything. A Rust consumer does not need
the subprocess at all: `oneharness-core` returns each verb's report directly.
Every gate run re-derives all of that from the capability manifest and from each
client's own source, so none of it can quietly stop being true.

History distinguishes provider timing from tool intervals observed by
oneharness. `model_ms` and `tool_ms` remain reserved for harnesses with explicit
provider lifecycle boundaries. Anthropic-envelope harnesses instead emit
`observed_tool_ms`, and each timed tool call carries
`timing_source: "stdout_observed"`; `model_ms` stays absent. These intervals run
from the pipe-read observation of a `tool_use` JSON record to its matching
`tool_result`, not from provider or harness-internal timestamps. They can include
error from JSON-line buffering, CLI flush timing, OS pipe and reader scheduling,
and delay between the model selecting a tool and the CLI emitting the record.
If no start boundary is observed, the fields are omitted—unknown is never
reported as zero.

The install script honors `ONEHARNESS_VERSION`, `ONEHARNESS_INSTALL_DIR`,
`ONEHARNESS_RELEASE_BASE_URL`/`--base-url`, `ONEHARNESS_CHECKSUM_BASE_URL`, and
`GITHUB_TOKEN` (for higher GitHub API rate limits when resolving the latest
release).

### Supply-chain verification

The install script never trusts a mirror to attest its own download. It verifies
every archive against a trust root **independent of where it was downloaded**,
and aborts if nothing independent can vouch for it. Two roots, tried in order:

1. **Sigstore build-provenance attestation (preferred).** Each release ships a
   keyless [Sigstore](https://www.sigstore.dev/) bundle beside the archive
   (`oneharness-<tag>-<target>.sigstore.json`), logged to the public Rekor
   transparency log and bound to this repo's release workflow's OIDC identity —
   no signing key or secret. When a verifier is present —
   [`cosign`](https://github.com/sigstore/cosign),
   [`sigstore`](https://pypi.org/project/sigstore/) (`pip install sigstore`), or
   [`gh`](https://cli.github.com/) — the installer verifies the archive against
   the bundle **offline**. The trusted digest comes from the signed attestation
   itself (no checksum file is consulted), so a mirror cannot forge it, and it
   works behind a mirror that can't reach github.com. Where github.com is
   unreachable a verifier is one registry install away (`pip install sigstore`,
   `npm i -g @sigstore/cli`, or `go install …/cosign@latest`).
2. **SHA-256 checksum from canonical GitHub (fallback, only when no verifier is
   installed).** The `.sha256` is fetched from github.com, never from the mirror.
   A checksum that shares the mirror's origin is no trust root at all — the mirror
   would just serve a matching tampered checksum — so the installer **refuses**
   it and tells you to install a verifier, rather than trust the mirror to vouch
   for its own download.

Serve the archive from a mirror with `ONEHARNESS_RELEASE_BASE_URL` (or
`--base-url`) — for a network that can reach a mirror but not github.com, ship
the `.sigstore.json` bundle on the mirror too and install a verifier, and the
whole flow works offline. `ONEHARNESS_CHECKSUM_BASE_URL` points the checksum
fallback at a specific independent root. You can also verify any archive out of
band:

```console
cosign verify-blob-attestation --new-bundle-format \
  --bundle oneharness-v0.1.0-x86_64-unknown-linux-gnu.sigstore.json \
  --type https://slsa.dev/provenance/v1 \
  --certificate-oidc-issuer https://token.actions.githubusercontent.com \
  --certificate-identity-regexp '^https://github.com/nickderobertis/oneharness/\.github/workflows/release\.yml@' \
  oneharness-v0.1.0-x86_64-unknown-linux-gnu.tar.gz
# or, more simply:
gh attestation verify oneharness-v0.1.0-x86_64-unknown-linux-gnu.tar.gz \
  --repo nickderobertis/oneharness
```

Every release runs a `verify-attestation` CI job that installs real `cosign` and
`sigstore-python` and runs these exact commands against the just-published
bundle, so a drift in the signing identity or flags reddens the release instead
of silently degrading installs to the checksum fallback.

## Usage

`list`/`detect`/`config`/`sync`/`run`/`usage`/`interrupt` and the bounded
`history` subcommands print a human-readable **text** view to stdout by default
(diagnostics go to **stderr**) and take `--format json` — or `--compact`, which
implies it — for the JSON report that is the programmatic contract (see
*`--format` and `--compact`* below), `gate` speaks a harness's hook protocol on
stdin/stdout, and `init` scaffolds a starter config with a plain confirmation
line.

```console
oneharness init                                   # scaffold a starter oneharness.toml (refuses to overwrite; --force to replace)
oneharness init oneharness.judge.toml             # scaffold under a specific name
oneharness list                                   # describe the registry
oneharness detect --all                           # which harnesses are installed (+ versions)
oneharness config                                 # effective layered config + where each value came from
oneharness sync                                   # merge the unified settings into each harness's own config file
oneharness sync --global                          # install [[sync.hooks]] into the user-global config instead of the project
oneharness run --all --prompt "…"                 # a fallback chain over every harness: the first that can run does
oneharness run --all --run-mode parallel --prompt "…"  # run everywhere at once
oneharness run --harness claude-code,codex --prompt-file task.md
oneharness run --harness claude-code --system "$(cat ctx.md)" \
  --prompt "Q1" --prompt "Q2" --prompt "Q3" --batch-strategy min-tokens  # batch: one harness, N prompts, shared cache prefix
oneharness run --all --print-command --prompt "…" # dry run: show commands, run nothing
oneharness gate claude-code --deny-if-contains X  # the pre-tool gate an installed hook invokes (reads stdin)
oneharness usage                                  # how much subscription headroom is left (costs no model turn)
oneharness usage --format json                    # …the same, as the JSON contract (text is the default)
oneharness run --harness codex --prompt "…" --compact  # one-line JSON: --compact alone selects json
```

Useful `run` flags:

- `--all` / `--harness <id,…>` / `--exclude <id,…>` — selection.
- `--prompt <text>` or `--prompt-file <path|->` — the prompt (file or stdin). Both
  are **repeatable**; passing more than one prompt switches to a [batch
  run](#batch-runs-same-prefix-prompt-caching) (one harness, N prompts). Each
  `--prompt-file` is read whole as one prompt (not split per line); `-` (stdin)
  may appear once. Combined order is every `--prompt`, then every `--prompt-file`.
  Every prompt is delivered to the harness off the argv (piped to its stdin)
  so it never trips the OS argument limit at the harness spawn either — see
  [Large prompts](#large-prompts-off-argv-delivery).
- `--batch-strategy <speed|min-tokens>` — for a batch run, how the calls are
  scheduled to exploit the shared prefix cache (`speed`, the default, or
  `min-tokens`); see [batch runs](#batch-runs-same-prefix-prompt-caching). No
  effect on a single-prompt run.
- `--run-mode <fallback|parallel>` — how the selected harnesses are run
  (`fallback`, the default, or `parallel`, the opt-in); also `run_mode` in
  config / `ONEHARNESS_RUN_MODE`. See [Fallback mode](#fallback-mode-first-that-runs-wins).
- `--server-overloaded-max-retries <N>` — retry a zero-work Codex
  `server_overloaded` refusal on the same identity before fallback (default 2;
  `0` disables retries). Waits use exponential backoff from 100 ms, capped at
  1 second per retry. Also `server_overloaded_max_retries` in config /
  `ONEHARNESS_SERVER_OVERLOADED_MAX_RETRIES`.
- `--model <m>` — passed to each harness that supports a model flag. **Repeatable**:
  pass it more than once (or set config `models` / `ONEHARNESS_MODELS`) to fan out
  over several models — see [Multiple models](#multiple-models-fan-out-over-the-model-axis).
  A CLI value overrides config `model`/`models`.
- `--system <text>` or `--system-file <path|->` — portable system prompt for
  **every** harness: delivered through Claude Code's native
  `--append-system-prompt-file`, and folded into the user prompt elsewhere
  (Goose loses native system-slot priority), so the instructions always reach
  the model. The two are **two spellings of one input** and mutually exclusive; config `system` is the fallback
  for both. Use `--system-file` (the file-based counterpart to `--prompt-file`,
  `-` for stdin) for a system prompt too large to pass as an argv string — a big
  `--system` value can trip the OS single-argument limit and fail at spawn with
  `Argument list too long` (E2BIG) before any harness runs. Only one input may
  read stdin, so `--system-file -` cannot combine with `--prompt-file -`. However
  the system prompt reaches oneharness, it is always delivered to the
  harness off the argv (a temp file on Claude Code, folded into the stdin prompt
  elsewhere), so it clears the harness-spawn ceiling too — see
  [Large prompts](#large-prompts-off-argv-delivery).
- `--resume <session>` — continue a prior session, sending the prompt as its next
  turn. **Single-harness only** (a session belongs to one harness); every harness
  supports it, but multi-harness selections are still a usage error. The continued
  `session_id` is surfaced on each result (see below). Harnesses that emit no id
  headlessly (Goose, Copilot) take a **caller-supplied** handle you reuse across
  runs (a `--name`, or a minted UUID).
- `--fork` — with `--resume`, branch a **new** session from the resumed one
  instead of appending to it, leaving the original (and its cached prefix)
  untouched — so one expensive initial prompt can seed many independent follow-ups
  that each reuse the cached prefix. Only Claude Code (`--fork-session`) and
  OpenCode (`--fork`) fork headlessly (`supports_fork` in `oneharness list`);
  requesting it for any other harness is a usage error, never a silent linear
  resume. Requires `--resume`.
- `--session <name>` — continue (or start) a named conversation by a stable,
  caller-owned handle: oneharness maps `<name>` to the harness's native session id
  in a small store, so you thread **one name** across turns instead of extracting
  and re-passing the id yourself. The first `--session <name>` run starts fresh and
  captures the id; later runs with the same name resume it. Under the default
  `fallback` mode it binds to the first session-capable harness in the chain;
  under `--run-mode parallel` it is **single-harness**. Only for harnesses that expose a session id
  headlessly (`session_capable` in `oneharness list`) — others are a loud usage
  error. Without an explicit format, oneharness selects the harness's
  session-id-bearing format automatically; an explicitly pinned incompatible
  `--output-format`/config `output_format` is a usage error instead of a silent
  empty store. The higher-level counterpart to `--resume`; mutually exclusive
  with `--resume`/`--fork`/`--all` and with a batch. Under `--control` the flag
  also **names the control channel**, and whether it still continues a
  conversation is the mechanism's question: a driven turn builds no argv, so one
  without a resume request (`opencode-http`, `acp-cancel`, `crush-http`) refuses
  a continue rather than starting over in silence. See
  [Session handle](#session-handle).
- `--session-dir <dir>` — directory the `--session` store lives in (default:
  `<platform state dir>/oneharness/sessions`). Like `--resume`/`--fork`, a
  per-invocation knob with no config/env layer; mainly for isolating the store in
  tests and scripts.
- `--output-format <text|json|stream-json>` — override the format requested from
  each harness (default: per-harness); affects the emitted flag and how `text` is
  extracted. With `--session`, the explicit choice must be one of that harness's
  session-id-bearing formats or the run is rejected before spawning.
- `--schema <path>` / `--schema-max-retries <n>` — **structured output**:
  constrain each harness's final answer to a JSON Schema, validate it, and
  re-prompt on failure. See [Structured output](#structured-output) below.
- `--output-dir <dir>` — also write each harness's raw stdout/stderr to
  `<dir>/<harness>.stdout` and `<dir>/<harness>.stderr` (read transcripts from
  files without a JSON parser).
- `-- <args…>` — extra arguments appended verbatim to each harness command (for
  single-harness runs, since flags differ per harness).
- `--timeout <secs>` — optional per-harness timeout; by default a run has no
  deadline. `0` remains an explicit synonym for that default. With a positive
  limit, a hang becomes a `timeout` result that names
  the harness and enforced deadline, not a provider failure. oneharness owns the launcher's whole
  process tree, terminates descendants too, and bounds final pipe draining, so a
  native child cannot survive an npm/Node wrapper or hold the report open.
- `--auto-compact-tokens <N>`, `--tool-set <shell,read>`, `--no-skills`,
  `--no-mcp`, `--image <path>` (repeatable) — keep a long continued session
  cheap: compact at a size, load only the shell and file reading, no skills
  list, no MCP, and hand the model its picture up front. See
  [Long sessions](#long-sessions-compaction-a-lean-tool-set-images-and-per-call-usage).
- `--require-skill <name>` (repeatable) — put a repository skill's `SKILL.md`
  in every candidate's context before it starts, so the agent uses that skill
  rather than deciding whether to. Each is located from `--cwd` up to the
  repository root, a missing one refuses the run (exit 2), and each result
  records what it delivered in `skills`. See
  [Required skills](#required-skills).
- `--cwd <dir>` / `--env KEY=VALUE` — run each harness in a directory / with extra
  env (useful for sandboxed e2e).
- `--max-parallel <n>` — cap concurrency (default: all selected at once).
- `--mode <read-only|plan|default|edit|auto|bypass>` — the approval mode
  requested from each harness (default `default`; see *Approval modes* below). A
  mode a selected harness **can't express** is a loud usage error before anything
  spawns; one that **may block on a prompt** headlessly is warned about and run,
  with a 120-second approval-wait safety deadline when no timeout was selected.
  Choosing `--timeout 0` explicitly removes that safety valve, makes any such
  approval wait unbounded, and produces a strengthened warning.
- `--no-bypass` / `--bypass` — shorthands for `--mode default` / `--mode bypass`;
  `--bypass` forces bypass on over a config's `mode` / `bypass`.
- `--permit-prompts` — silence the "may block on a prompt" warning for the chosen
  mode (use once allow-rules are synced so the prompt never fires).
- `--require-available` — treat a not-installed harness as a failure under
  `--run-mode parallel` (see [Exit codes](#exit-codes)).
<!-- llmlint: ignore-block[contracts_have_one_source_or_a_drift_gate] This is the user-facing statement of the resolution order the task requires here; its drift gate is the behavior, pinned claim by claim through the real binary (`base_bin_flag_covers_a_variant_qualified_selection_and_outranks_the_other_layers`, `base_env_var_bin_override_covers_a_variant_qualified_selection`) and in `io::detect`'s unit tests. -->
- `--bin <id>=<path>` — override a harness binary (also via `ONEHARNESS_BIN_<ID>`,
  the id upper-cased with `-` and `:` as `_`). Every layer falls back the same
  way for a variant-qualified selection (`claude-code:work`): the id's own
  spelling first, then its base harness's, so one base override covers every
  member of that harness, and an entry naming the exact variant is the more
  deliberate one and wins. The layers are read in order — the flag (and
  `--mock-harness`, which is the same map), then `ONEHARNESS_BIN_*`
  (`ONEHARNESS_BIN_CLAUDE_CODE_WORK`, then `ONEHARNESS_BIN_CLAUDE_CODE`), then a
  config-file `bin` — and each layer is exhausted before the next is consulted,
  so `--bin claude-code=<path>` covers `claude-code:work` and still beats that
  variant's own env key and config-file `bin`.
<!-- llmlint: ignore-end[contracts_have_one_source_or_a_drift_gate] -->
- `--config <path>` / `--no-config` — choose the config files to load / ignore
  all config files (see [Configuration](#configuration)).
- `--format <text|json>` / `--compact` — see the next section.

### `--format` and `--compact`

Every verb whose stdout is a JSON document takes the same `--format
<text|json>` flag (its `--help` names it, with the default). **`text` is the
default** — wherever stdout points, a pipe or a file the same as a terminal;
there is no TTY heuristic — and **`--format json` is the programmatic
contract**, the document every verb printed by default before the flip. `--format
text` renders the same report for a person — for `run`, each candidate with its
status, exit code, duration, the normalized `text` (or a line saying it is
`null` and why), the failure classification and error when present, the
structured value under `--schema`, the `session` and `fallback` blocks, and
each command under `--print-command`; for `config`, every field with its value
and source; for `sync`, each file and what changed plus the check-mode verdict;
and so on. The text view never invents a value the JSON does not carry, and a
control character a harness wrote is flattened before it is drawn. Exit codes
and stderr are the same under either format. Any other value is a usage error.

`--format` is a printing choice, not a setting: it has no `oneharness.toml` key
and no `ONEHARNESS_FORMAT` override. A program that wants the JSON says
`--format json` (or `--compact`) — the SDKs do.

`--compact` selects single-line JSON, and it is a JSON rendering choice: alone
it selects `--format json` (so a consumer that already passed it stays on the
contract), and beside an explicit `--format text` it is a usage error (exit 2)
naming both flags.

A **streaming run** prints by `--format` alone, whichever route turned the
stream on (`--stream`, `stream = true` in config, or `ONEHARNESS_STREAM`). By
default — and under `--format text` — it is the readable stream a person
watches: one line per event as it happens, then the text report. A program
that reads the stream asks for the NDJSON event/result protocol by name with
`--format json` (or `--compact`) ([Streaming](#streaming-events)).

```text
› I'll compare the products, then run both commands.
(thinking) **Proceeding with 391–399**
$ cat note.txt
✎ src/lib.rs
$ ls does-not-exist ✗ exit 2: ls: cannot access 'does-not-exist': No such file or directory
› Done: the file holds two lines.

prompt: …
```

Each line is what the public
[`oneharness_core::domain::render::render_event`](https://docs.rs/oneharness-core/latest/oneharness_core/domain/render/fn.render_event.html)
returns for that event — its documentation is the one statement of the form,
and the example above is test-pinned to it — so an embedder prints exactly
what the CLI does. Earlier releases printed NDJSON for a stream with no
`--format`; a program that parses the stream passes `--format json`.

### Configuration

Most `run` flags have a persistent counterpart in **`oneharness.toml`**, so a
project (or a user) states its defaults once instead of repeating flags.
**`oneharness init`** scaffolds a commented starter `oneharness.toml` (a
fallback-mode chain) to edit from; it refuses to overwrite an existing file
unless `--force`, and takes an explicit path (`oneharness init oneharness.judge.toml`)
to scaffold a differently named config. Several sources layer per field, lowest
precedence first:

1. **Built-in defaults.**
2. **User-level** — `~/.config/oneharness/config.toml` (honoring
   `$XDG_CONFIG_HOME`; `%APPDATA%\oneharness\config.toml` on Windows), or the
   file named by `$ONEHARNESS_CONFIG`, with its [`extends`](#inheriting-a-parent-config-extends)
   chain.
3. **Project-level** — the nearest `oneharness.toml` (or `.oneharness.toml`),
   discovered by walking up from the directory the harnesses run in (`--cwd`,
   else the current directory), with its `extends` chain.
4. **Environment overrides** — `ONEHARNESS_<FIELD>` variables (see below); beat
   every config file.
5. **CLI flags** — always win.

<!-- llmlint: ignore-block[contracts_have_one_source_or_a_drift_gate] This is the one user-facing statement of the repeatable `--config` contract the task requires in this README (the flag bullet and the opt-out paragraph point here rather than restating it); its source is `io::config::load_layers`, and its drift gate is the behavior, pinned claim by claim through the real binary in `crates/oneharness-e2e/tests/cli.rs` (`repeated_config_files_layer_in_order_beneath_env_and_flags`, `config_command_lists_repeated_files_in_layering_order_with_each_value_attributed`, `a_run_reports_repeated_config_files_in_the_order_config_lists_them`) and in-process in `tests/library_config_layers.rs`. -->
Naming files with `--config` replaces steps 2 and 3. The flag is repeatable,
and the named files are the only file layers, in the order given: `built-ins →
--config A (A's own extends chain immediately beneath A) → --config B (B's
chain beneath B) → … → ONEHARNESS_* → flags`. So a program wrapping oneharness
can put its defaults first and its user's config after (`--config
wrapper-defaults.toml --config user.toml`), and the user's values win without
the wrapper forcing any flag. `$ONEHARNESS_CONFIG` stays the single user-level
file of discovery; several files come only from `--config` (or `config:
Vec<PathBuf>` on the library's request structs, where an empty list means
discovery). `config_files` and `oneharness config` list every file in this
layering order, each value attributed to the file that set it.
<!-- llmlint: ignore-end[contracts_have_one_source_or_a_drift_gate] -->

Every top-level field with a `run` flag also has a standard
**`ONEHARNESS_<FIELD>`** environment override, the field name upper-snake-cased
so the env var, config key, and flag stay in sync (`model` → `ONEHARNESS_MODEL`,
`schema_max_retries` → `ONEHARNESS_SCHEMA_MAX_RETRIES`). List fields are
comma-separated like their repeatable flags (`ONEHARNESS_HARNESSES=claude-code,codex`,
`ONEHARNESS_MODELS=opus,sonnet` for the model fan-out),
booleans take `true`/`false` (or `1`/`0`), and an empty value counts as unset. A
malformed value (bad boolean/integer/format, unknown harness id) is the same
loud usage error a file would raise. The `[sync]` section (every sync-policy
field), the run-level `allowed_tools`, the `[env]` table, and the
`[harness.<id>]` overrides have no env form by design.

```console
ONEHARNESS_MODEL=gpt-5 ONEHARNESS_TIMEOUT=300 oneharness run --harness codex --prompt hi
ONEHARNESS_HARNESSES=claude-code,codex oneharness run --prompt hi   # selection from the env
```

Within one file, a `[harness.<id>]` value beats the top-level value for that
harness. Every field is optional, and an unknown field or harness id is a loud
usage error (exit 2), never silently ignored. The run report's `config_files`
array records exactly which files shaped a run.

#### Inheriting a parent config (`extends`)

<!-- llmlint: ignore-block[contracts_have_one_source_or_a_drift_gate] This is the user-facing statement of the `extends` contract the task requires here; its drift gate is the behavior, pinned claim by claim in `io::config`'s chain tests (the 32-file bound against this text), `domain::config`'s `extends` and merge tests, and the `extends` journeys through the real binary in `crates/oneharness-e2e/tests/cli.rs`. -->
A config file may name one parent with a top-level `extends = "<path>"` and
state only what differs from it:

```toml
# roles/reviewer.toml
extends = "../shared/identities.toml"
harnesses = ["codex", "claude-code"]   # replaces the parent's order whole
[harness.claude-code]
model = "claude-opus-4-8"
```

- **Resolution.** A relative path resolves against the directory of the file
  that declares it — never the process's working directory — so the same file
  resolves the same parent however it is reached (`--config`, discovery,
  `$ONEHARNESS_CONFIG`). An absolute path is used as written.
- **Merge.** The parent is a layer immediately below the declaring file,
  folded by the same rule that layers a project file over the user file:
  scalars take the child's value and fall through to the parent's when the
  child omits them; `[env]`, `[harness.<id>].env`, a variant's `env` and
  `env_from`, and `history_labels` merge key-wise with the child winning per
  key (a key the parent sets can be overridden but not removed); a variant's
  non-empty `unset_env` replaces the parent's list whole, and an empty one
  inherits it; `harnesses` and `all` move as a unit, so a child that states
  either replaces the parent's selection entirely; `[harness.<id>]` and its
  variants merge per id, per name and then per field.
- **Chains.** A parent may extend another; the chain is layered deepest
  ancestor first. A cycle is a usage error naming the file that closes it and
  the chain that reached it, as is a chain longer than 32 files. A parent that
  is missing or cannot be read is a usage error naming the declaring file and
  the resolved parent path — unlike a discovered file, which is simply absent,
  a file that names its parent has asserted it exists.
- **Scope.** `extends` is top-level only: inside `[harness.<id>]` or a variant
  it is an unknown field and refused. Precedence is otherwise unchanged — the
  environment overrides and CLI flags beat every file, parents included — and
  each `--config <file>` loads that file and its chain with no discovery.
- **Provenance.** Each file of a chain is its own layer, so `oneharness config`
  attributes an inherited value to the parent file it was written in, and
  `config_files` (in `config` and in the run report) lists every file of the
  chain in layering order, parent first.
- **Library.** The chain is followed only by `oneharness_core::io::config::load`
  / `load_layers`, which hold the declaring file's path.
  `domain::config::parse` reads one document, follows nothing, and returns its
  `extends` unresolved on `FileConfig::extends` — so a caller holding config
  text with no filesystem location (fetched over a URL, say) can see that the
  document asked for a parent it cannot reach and decide what to do about it.
<!-- llmlint: ignore-end[contracts_have_one_source_or_a_drift_gate] -->

A `[harness.<id>.variant.<name>]` section is an opt-in named preset selected
everywhere as `<id>:<name>`. `--all` selects base harnesses only; variants never
silently join an all-run. Names match `[A-Za-z0-9][A-Za-z0-9_-]{0,63}`.
Variants accept the same model/bin/args/env/reasoning fields as their base
section; a variant's sync policy sits in `[sync.harness.<id>.variant.<name>]`
(either table declares the variant). Precedence is built-ins → top level → base
harness → variant → CLI. Each report result retains the base `harness`, and also records `variant`
and the composed `harness_id`.

Credential values stay outside committed config. Within a variant child,
ordinary top-level/base environment is applied first, then `env_file`, variant
`env`, and `env_from` indirection; CLI `--env` follows, and `unset_env` masking
is final. `env_file` is a `KEY=VALUE` file (relative to the project unless
absolute). `env_from = { ANTHROPIC_API_KEY = "ANTHROPIC_API_KEY_WORK" }` maps a
differently named parent variable without changing the parent. `unset_env`
removes even an ambient canonical key, which is required for subscription
variants. These operations affect only the spawned child, so variants run
concurrently without credential leakage.

**Codex: stored login or environment key.** An unsealed Codex turn whose
environment holds a non-empty `OPENAI_API_KEY` (and no `CODEX_API_KEY`) is
logged in with that key, through `codex login --with-api-key`, into a
oneharness-owned home, and bills the key. A variant that declares
`billing = "subscription"` runs on the stored login in the `CODEX_HOME` it
selects (its `env`, else the ambient one) instead: oneharness runs no
`codex login`, and `OPENAI_API_KEY` stays in the environment of the commands
the turn runs, for a tool that calls the OpenAI API itself. Its resume, usage
probe, compaction and `session context` follow the same login. Undeclared, or
`billing = "api-key"`, keeps the environment-key login. `unset_env` is the way
to take the key from the commands too
([docs/harness-auth.md](docs/harness-auth.md#codex)).

An `env_from` value that is an **absolute path** names the identity's home
directory (`CODEX_HOME`, `CLAUDE_CONFIG_DIR`, …). When that directory is **not on
disk**, nothing has been provisioned there, so oneharness does not run the
harness: the result is `status: "skipped"` with `available: true` and
`failure_kind: "auth"` — the same classification an *empty* home directory earns
from the harness itself, and one a [fallback chain](#fallback-mode-first-that-runs-wins)
routes around. So a second account can sit in a committed chain before anyone
logs into it, costing nothing and leaving no config directory behind for it.
Authenticate the path to activate the candidate. Only absolute values are checked
(a credential is never probed on disk), and only `env_from` — a committed `env`
path is the config author's own declaration, where a typo should stay loud.

Variants share the base harness's one native project config file. Selecting two
variants with conflicting sync fields is therefore a usage error, not
last-writer-wins.

```toml
# oneharness.toml — every field optional; shown with its CLI counterpart
harnesses = ["claude-code", "codex"]  # --harness (or `all = true` for --all)
exclude = ["cursor"]            # --exclude (applies to an `all` selection)
model = "gpt-5"                 # --model (single model, per harness)
models = ["opus", "sonnet"]     # repeated --model: fan out over the model axis
system = "Be terse."            # --system
bypass = true                   # legacy --bypass toggle (opt-in; default false)
mode = "default"                # --mode; beats `bypass` (default: "default")
# timeout = 300                # --timeout, in seconds; omitted or 0 means none
# auto_compact_tokens = 120000 # --auto-compact-tokens: compact at this many tokens
# tool_set = ["shell", "read"] # --tool-set: load only these built-in tool classes
# load_skills = false          # --no-skills: load no skills list
# load_mcp = false             # --no-mcp: load no MCP server or MCP tool
# replace_system = true        # --replace-system: `system` replaces the harness's own prompt
output_format = "json"          # --output-format
stream = false                  # --stream / --no-stream (incremental events)
schema_file = "person.json"     # --schema (structured output; relative to project)
schema_max_retries = 2          # --schema-max-retries (default 2)
server_overloaded_max_retries = 2 # --server-overloaded-max-retries (default 2)
max_parallel = 4                # --max-parallel
run_mode = "parallel"           # --run-mode ("fallback", the default, or "parallel")
require_available = false       # --require-available
history = false                 # --history / --no-history (opt-in run history)
history_file_changes = true     # no flag: record each turn's file changes, with content, in the history
history_dir = "~/logs/oh"       # --history-dir (default: platform state dir)
history_pointer_file = "run/pointers.jsonl"  # --history-pointer-file (see Run history)
# allowed_tools = ["Bash($TOOL)"] # the run-level allowlist: applied to each run
#                               # alone, never synced (see "The run-level allowlist")

[env]                           # --env, for every harness
RUST_LOG = "warn"

[harness.claude-code]           # per-harness: beats the top level for this id
model = "claude-sonnet-4-5"     # each harness can name its own model
bin = "/opt/claude"             # like --bin (the flag and ONEHARNESS_BIN_* win)
args = ["--max-turns", "6"]     # extra argv appended for this harness only
env = { ANTHROPIC_LOG = "debug" }

[harness.claude-code.variant.work]
env_file = "/home/me/.config/oneharness/work.env"
env_from = { ANTHROPIC_API_KEY = "ANTHROPIC_API_KEY_WORK" }

[harness.claude-code.variant.subscription]
env = { CLAUDE_CONFIG_DIR = "/home/me/.claude-work" }
unset_env = ["ANTHROPIC_API_KEY", "CLAUDE_CODE_OAUTH_TOKEN"]

[harness.codex]
plugins = true                  # codex only: keep Codex plugins on (default off)
apps = true                     # codex only: keep ChatGPT apps/connectors on (default off)
skip_git_repo_check = true      # codex only: `exec` turns run outside a git repo (default false)
analytics = true                # codex only: let Codex send analytics (default off)
shared_model_catalog = false    # codex only: Codex fetches its own catalog per launch (default true)
model_catalog_refresh_seconds = 600  # codex only: shared catalog's age limit (default 3600)
app_server = "per-dispatch"     # codex only: a --control turn on its own app-server child (default "shared")

[harness.codex.variant.sub]     # a Codex identity billed to its stored login
billing = "subscription"        # never log in with an ambient OPENAI_API_KEY (below)

# Everything `oneharness sync` writes into each harness's own config file lives
# in `[sync]`, and nothing else does (see *Syncing harness configs* below).
[sync]
allowed_tools = ["Bash(git log:*)"]  # synced into each harness's allow list
denied_tools = ["Bash(rm:*)"]        # synced into each harness's deny list

# A normalized pre-tool hook, fanned across every synced harness and rendered
# into each one's native shape (a shared config file, a dedicated hooks file,
# or a plugin). `{harness}` is replaced with the harness id. Unlike the
# verbatim `[sync.harness.<id>.hooks]` table below, this reaches ALL harnesses.
[[sync.hooks]]
command = "mygate hook {harness}"   # required; {harness} → claude-code, codex, …
# event = "post-tool"               # optional; pre-tool (default), post-tool,
#                                   # user-prompt, user-answer, turn-end
matcher = "Bash"                    # optional tool-name matcher (harness dialect)
timeout = 10                        # optional; honored where the schema has one
# plugin_name = "mygate"            # optional identity for plugin/Copilot files
# harnesses = ["claude-code"]       # optional; default = every synced harness

[sync.harness.claude-code]      # per-harness sync policy: beats the top of [sync]
allowed_tools = ["Bash(git status --short)", "Bash(git diff --check)"]

# Lifecycle hooks, in the harness's own hooks schema, synced into its config
# file (Claude Code's .claude/settings.json `hooks` key) uninterpreted.
[sync.harness.claude-code.hooks]
PreToolUse = [{ matcher = "Bash", hooks = [{ type = "command", command = "./validate.sh" }] }]

# A variant's sync policy beats its harness's for a sync selecting it.
[sync.harness.claude-code.variant.work]
denied_tools = ["Bash(git push:*)"]

# Raw settings merged verbatim into a harness's config file — the escape
# hatch for shapes the unified fields don't model, like OpenCode's
# permission policy map.
[sync.harness.opencode.settings.permission]
edit = "deny"
bash = { "git *" = "allow" }
```

### Syncing harness configs

The **`[sync]` section** holds the sync settings, and nothing else does: instead
of being passed on each invocation, **`oneharness sync`** merges them into each
harness's *own* project config file (the *synced config file* column in the
matrix). That makes oneharness a config-sync dev tool: state the policy once in
`oneharness.toml`, run `sync`, and it governs Claude Code, Codex, Cursor, Qwen,
crush, and OpenCode even when they're used directly — oneharness is not needed
at run time. A key's place says where it takes effect: inside `[sync]` it is
written into harness files; outside it, it applies to a run.

| table | fields |
|-------|--------|
| `[sync]` | `allowed_tools`, `denied_tools` (rule lists), and `[[sync.hooks]]` (normalized hooks) |
| `[sync.harness.<id>]` | `allowed_tools`, `denied_tools`, `hooks` (the harness's verbatim hooks table), `settings` (a raw settings table) |
| `[sync.harness.<id>.variant.<name>]` | the same four |

A variant's value beats its harness's, which beats the top of `[sync]`; files
layer (and `extends` folds) per field exactly as the rest of the config does.
`sync` reads its policy from `[sync]` alone, and `[sync]` has no env form or
flag. A config that sets no sync-policy field and no `allowed_tools` needs no
edit: it loads, runs, and syncs exactly as before.

**Outside `[sync]`, `allowed_tools` is the run-level allowlist** — at the top
level, in `[harness.<id>]`, or in a variant, with the same rule syntax,
precedence, and `extends` folding, and reported by `oneharness config` with its
source. `sync` never writes it, and `run` applies it to each run alone (below).
One config may set both: `sync` writes only `[sync]`'s lists, and each run
applies only the run-level one.

**`denied_tools`, `hooks` / `[[hooks]]`, and `settings` outside `[sync]` are
refused.** Every command — `run`, `sync` in every mode, `config`, and the
library's config load — stops with exit 2 before anything is written or
spawned, naming the file, each misplaced field, and its `[sync]` spelling. That
holds in every file of an `extends` chain. There is one config shape and no
version key: a key such as `config_version` is an unknown field like any other.

#### The run-level allowlist

`oneharness run` applies the run-level `allowed_tools` to that run alone and
writes it nowhere that outlives the run: not into the worktree, the project, or
the user's own harness home (`CODEX_HOME`, `CLAUDE_CONFIG_DIR`, …). Each harness
gets it through per-run flags or a per-run overlay (below), with the
translation `sync` uses. `denied_tools`, `hooks` and `settings` stay sync-only.
A config with no run-level allowlist runs exactly as before, whatever `[sync]`
holds.

```toml
allowed_tools = ["Bash($DECLINE)"]   # this run may run the executable $DECLINE names
[env]
DECLINE = "/opt/judge/bin/decline-ruling"
[sync]
allowed_tools = ["Bash(git log:*)"]  # what `sync` writes; never applied to a run
```

- **A command written `$NAME`** in `Bash(<cmd>)` or `Bash(<cmd>:*)` is resolved
  to an absolute path before any harness rule is built, from the run's own
  environment after `env`, `env_from` and `unset_env` apply; every rule a
  harness receives names only the resolved path. (A rule over a variable's text
  matches nothing on Claude Code and Codex and any executable on OpenCode.) A
  variable that is unset or empty, or whose value is not one absolute path, is
  a usage error (exit 2) naming the rule, before anything spawns.
- **Under `--mode read-only` it may name only executables:** each rule must be
  `Bash(<absolute path>)` or `Bash(<absolute path>:*)` (the path may be written
  `$NAME`). Anything else — a tool name such as `Edit`, `Write` or `Read`, a
  wildcard, a command prefix of several words, a relative command — is a usage
  error naming the rule and the mode. The run may then run each named
  executable, typed as its absolute path as one plain command, with any
  arguments, and gains nothing else: compound, chained or substituted commands,
  redirections, any other executable, a reassigned variable or a shadowing
  function or alias, delegation to a subagent, and every write tool stay
  refused. The payload form every granting harness admits is **one quoted
  argument**, multi-line included (double quotes when it holds an apostrophe).
- **The turn is told the exact spelling.** Wherever a run-level `Bash` rule is
  applied, in any mode, the turn's system instructions (the harness's own
  `system` mapping) gain a short statement naming each granted executable by
  its absolute path and how to type it. A withheld grant adds nothing.
- **A granted executable runs with full write access** — outside Codex's
  sandbox, and unrestricted on Claude Code, which has none — because that is
  what lets it record anything. Grant only an executable that writes nothing but
  its own record, whatever arguments it is given.
- **The overlay is the run's alone.** What a harness needs on disk lives in a
  per-run directory under oneharness's state directory
  (`$XDG_STATE_HOME/oneharness/run-overlays/`, else
  `~/.local/state/oneharness/run-overlays/`), locked while the run lives and
  removed when it ends — on success, a harness failure, a timeout, and
  SIGINT/SIGTERM. A run killed outright (SIGKILL) leaves its directory with its
  lock released; the next `oneharness run` stops every process still carrying
  its marker (`ONEHARNESS_RUN_OVERLAY`), returns what the harness recorded to the
  real home, and removes it, leaving a live run's overlay alone. No other
  session — a concurrent or later run without the grant, or the harness CLI run
  directly — gains it. Sessions, `--session`/`--resume` turns, usage and the
  history store behave as for the same run without one.
- **In the report**, a result run through an overlay carries `overlay_env` (what
  the overlay set on the harness) and `overlay_timings` (`build_ms`,
  `teardown_ms`), and `codex_reindex` when Codex had to index the real sessions
  itself (below); `run --print-command` shows the overlaid argv and
  `overlay_env` with `<run-overlay>` standing in for the directory, creating
  nothing. A harness that withholds the grant runs exactly as it would with no
  run-level allowlist and reports it in `diagnostics` (`setting:
  "allowed_tools"`, naming the harness and the withheld rules). `oneharness
  list` reports `supports_run_allowed_tools` per harness, for the platform it
  runs on.
- **It applies on Linux and macOS only; on Windows and every other platform
  every harness withholds it.** The real Claude Code and Codex CLIs are driven
  under a grant on both, against a local scripted model, by the
  `oneharness-e2e` project's `skill-isolation` journeys, which `check
  (ubuntu-latest)` and `check (macos-latest)` run: a granted executable runs, an
  ungranted one is denied and the turn goes on, through `run` and `domain exec
  --harness` alike (beside `just live-run-allowlist`, the live-control suite's
  run-overlay phase and `spike-command-grant` on Linux). None has run on
  Windows. So a run there with a run-level allowlist runs exactly as it would
  with none — same argv, environment and files — and its report carries the
  withheld diagnostic, naming the harness and the platform; `oneharness list`
  reports `supports_run_allowed_tools: false` for every harness there. The table
  below is the Linux and macOS behaviour. Rules are still validated first, so a
  rule refused before spawn is refused on every platform.

| Harness | run-level `allowed_tools` (Linux and macOS; every harness withholds it elsewhere) |
|---|---|
| Claude Code | **Applied**, on per-run flags; nothing is written. Under `read-only` the run uses `--permission-mode dontAsk` (not `bypassPermissions`) with `--tools Read Grep Glob WebFetch WebSearch Bash` and `--allowedTools` the same read tools plus each `Bash(<absolute path>:*)`, so reads outside the worktree behave as before; in other modes the rules join `--allowedTools`. Type the absolute path. Besides one quoted argument it admits the payload on stdin as a quoted here-document, a here-string, or a `printf`/`echo` pipe (`spike-command-grant`, Claude Code 2.1.323). |
| Codex | **Applied**, through a per-run `CODEX_HOME` overlay: every entry but `rules/` and the thread index links to the home the run would use (the identity's own, `env_from` honoured), `rules/` links the user's rule files beside one file of the run's `prefix_rule(pattern=["<absolute path>"], decision="allow")` rules, and `--sandbox read-only` is unchanged — a matching plain command runs outside the sandbox, every other command stays sandboxed. Type the absolute path. One quoted argument is the only payload form: every stdin form runs sandboxed. Outside `read-only`, a rule Codex cannot express as a prefix rule is reported and the rest applied. Withheld for a login in the OS keyring (`cli_auth_credentials_store = "keyring"` or `"auto"`; Codex keys it by the home's path), a home that does not exist, and a run with no per-user state directory to hold the overlay (neither an absolute `XDG_STATE_HOME` nor `HOME`; it is never made in the shared temp dir or under the working directory); on Windows every harness withholds it (above). |
| OpenCode | **Withheld.** Its `read-only` mapping (`--agent plan`) is not a no-mutation guarantee on opencode 1.18.22 — a redirection or an arbitrary executable wrote the worktree under it — and a permission override reaches only the plan agent, not a subagent it delegates to (`spike-command-grant`, 216 probes; `just live-run-allowlist` holds the withheld run equal to an ungranted one on the real CLI). |
| Copilot | **Withheld.** Its `read-only` denies the shell outright (`--deny-tool shell`, and deny beats allow), so a grant would have to lift that deny and rest on `--allow-tool 'shell(<cmd>)'` matching command text; no test against its real CLI proves that refuses a compound or a redirection. |
| Cursor | **Withheld.** `cursor-agent` has no per-run command allowlist; its permissions live in config files every session reads (`oneharness sync`'s territory). |
| Qwen | **Withheld.** Its `read-only` is behavioral (`--approval-mode plan`), so there is no enforced no-mutation posture for a grant to narrow. |
| Goose | **Withheld.** It has no `read-only` mode and no per-run, per-command allowlist (`GOOSE_MODE` alone). |
| Crush | **Withheld.** `crush run` cannot gate tools (it auto-approves the session), so a grant has nothing to narrow. |

**Codex's overlay, in detail.** The login stays the real home's: `auth.json`
is a link, and Codex resolves it and renames a refreshed file over the real
one, so a refresh in a granted run leaves the real home logged in and current;
a keyring login is withheld (above). Rollouts, logs, history and every other
store are written through the links into the real home, SQLite resolving each
database's link so its `-wal`/`-shm` companions sit beside the real file. A
file Codex creates or replaces at the home's top level is moved into the real
home when the run ends. The one store the overlay keeps for itself is the
thread index (`state_<n>.sqlite`): Codex records each rollout's path as it
spelled `CODEX_HOME`, and codex-cli 0.159.2 refuses to resume a thread whose
recorded path no longer exists. So the overlay's index is seeded from one
Codex builds over an empty home (already backfilled, so the run never rescans
the real `sessions/` tree), and once the turn ends a short-lived app-server on
the real home reads the thread, which Codex then indexes under its real path, so
a granted thread resumes like any other.

That seed is worth waiting for: without it Codex indexes every saved session
itself before the turn, silently, for an hour or more and into a second index as
large as the real one where there are many. The helper Codex that builds it
usually answers in under a second and is given up to 120 seconds, then replaced
once by a second one with the same limit, before the turn starts and outside
`--timeout`. A helper that ends or answers with an error is given up at once.
When the seed is given up the run goes on and says so:

- **As it starts**, a streamed run (`--stream --format json`) prints one line
  right before that Codex is launched, so after its `run-started` line (with
  history on), ahead of every event of its turn and while it is still silent:
  `{"type":"codex-reindex","harness_id":"codex","reindex":{"reason":"helper_timeout","detail":"no reply to `thread/list` within 120s","real_index_bytes":29000000000}}`.
  The text stream prints the same as a sentence, and a library caller's
  `EventSink::codex_reindex` is called at that moment, streaming or not. A
  caller that stops there, or has closed the output, keeps that Codex from
  starting.
- **In the report**, that result carries the same record as `codex_reindex`.
  The field is absent from every other result, a chain's Codex that never
  started included.
- **On stderr**, a warning names the reason and the size.

`reason` is `helper_ended` (it ended, or could not be started, before it
answered), `helper_error` (it answered with an error or no result),
`helper_timeout` (both helpers missed the limit) or `seed_unusable` (it built no
index, or one that could not be copied). `detail` says what failed in words, and
a sealed run's outward stream and report leave it out. `real_index_bytes` is the
size of the real home's current index: about what Codex is about to write. An
index file that cannot be read counts as 0.

A granted `--control` turn
runs on its own app-server, started on its overlay home and retired with the
run, never the pooled one (a pooled server's rules are its home's); turns
without a run-level rule keep the pooled server.

#### Migrating from top-level sync settings

Before this release every sync-policy field sat at the top level or in
`[harness.<id>]`. Move each into `[sync]`:

```toml
# Old spelling — now refused (and a top-level allowed_tools no longer syncs):
allowed_tools = ["Bash(git log:*)"]
denied_tools = ["Bash(rm:*)"]
[[hooks]]
command = "mygate hook {harness}"
[harness.claude-code]
model = "claude-sonnet-4-5"
allowed_tools = ["Read"]
[harness.opencode.settings.permission]
edit = "deny"
```

```toml
# New spelling — what `sync` writes is byte-for-byte what the old spelling wrote:
[sync]
allowed_tools = ["Bash(git log:*)"]
denied_tools = ["Bash(rm:*)"]
[[sync.hooks]]
command = "mygate hook {harness}"
[sync.harness.claude-code]
allowed_tools = ["Read"]
[sync.harness.opencode.settings.permission]
edit = "deny"
[harness.claude-code]           # run-level fields stay where they were
model = "claude-sonnet-4-5"
```

**A top-level (or per-harness) `allowed_tools` changed meaning.** It no longer
syncs: it is the run-level allowlist, which `run` now applies to each run, so
it must move to `[sync] allowed_tools` (or `[sync.harness.<id>]
allowed_tools`) to keep being synced. An old synced `Bash(<absolute path>)` rule
left at the top level now grants every `read-only` run that executable — and
on Codex runs it outside the read-only sandbox.

**The sync guard** keeps an unmoved file from silently erasing what an earlier
release synced from it. In every mode, `sync` refuses with exit 2, writing
nothing, when a rule it would remove from a harness's allow list — or rewrite
out of the Codex rules file, which even a plain `sync` rewrites whole — is the
translation of a rule in the resolved run-level `allowed_tools`; the error
names the file and `[sync] allowed_tools`. `--exact` is the other mode that
removes allow-list entries, so it meets the guard on the JSON harnesses too;
`--global` writes no permission file and never does. The guard fires only on
that evidence, so a config whose run-level rules were never synced never sees
it. It recognizes an entry only in the spelling `sync` writes: a hand-edited
harness file holding the same rule in another spelling is not caught.

**Codex** takes the permission lists into its own execpolicy rules file,
`.codex/rules/oneharness.rules` under the project. Codex loads
`<layer>/rules/*.rules` for every active config layer, the project's `.codex/`
included (Codex 0.80.0 and later; verified against 0.156.1) — but only once the
project is **trusted** (`[projects."<path>"] trust_level = "trusted"` in the
user's `config.toml`; a linked worktree inherits its main checkout's trust).
oneharness owns that file wholly: it starts with a generated-do-not-edit
comment, and every sync that changes it rewrites it whole, in either mode.
Nothing else is written under `.codex/` beyond the `[[sync.hooks]]` file below. The
source stays the Claude-dialect strings; each rule's words are split the way a
POSIX shell splits them:

| rule | Codex rule |
|------|------------|
| `Bash(git status:*)` / `Bash(git status *)` in `allowed_tools` | `prefix_rule(pattern=["git", "status"], decision="allow")` |
| `Bash(rm -rf:*)` in `denied_tools` | `prefix_rule(pattern=["rm", "-rf"], decision="forbidden")` |
| `Bash(just check)` (an exact command) | unmapped: a prefix rule cannot bound a command's length, and it is never widened into one |
| `Bash(git -C * log*)`, `Bash(git status*)` | unmapped: Codex patterns have no wildcards |
| `Read`, `Edit(...)`, any non-`Bash` rule | unmapped: execpolicy governs shell commands only |

Every unmapped rule is left out of the file and reported, rule by rule, in that
harness's `unmapped_rules: [{list, rule, reason}]` in the JSON report (and the
text view), with a stderr warning naming it; a sync whose only gap is unmapped
rules still succeeds, and `--check` treats the file as in sync when it equals
the translatable subset. The rules are proven honored by a directly started
Codex (not through `oneharness run`) by the `oh_codex_rules_enforce` live phase.

Hooks come in two forms. A `[sync.harness.<id>.hooks]` table is written
*verbatim* in that harness's own hooks schema, so it only reaches harnesses
whose hooks live in the config file oneharness already syncs (Claude Code). A
`[[sync.hooks]]` entry is **normalized**: oneharness renders it into each harness's
native shape and delivers it the right way for that harness — merged into a
shared file (Claude Code, Qwen, crush), written to a dedicated hooks file
(Codex, Cursor, Copilot), or installed as a plugin (Goose's manifest +
`hooks.json`, OpenCode's JS shim). One `[[sync.hooks]]` entry therefore installs the
same gate into **all eight** harnesses. The per-harness install appears under a
`hooks` array in each entry of the `sync` JSON report.

An entry fires on one **`event`**. `pre-tool`, the default, is the gate above,
rendered exactly as an entry with no `event` always was. The others land on
the harness's own native event, beside any hook the project already declares
there (a project's own `Stop` hook stays as it was):

| `event` | fires | Claude Code | Codex |
| --- | --- | --- | --- |
| `pre-tool` | before a tool call | `PreToolUse` | `PreToolUse` |
| `post-tool` | after a tool call completes | `PostToolUse` | `PostToolUse` |
| `user-prompt` | when the user submits a prompt | `UserPromptSubmit` | `UserPromptSubmit` |
| `user-answer` | after the user answers the harness's question tool | `PostToolUse` matched to `AskUserQuestion` | `PostToolUse` matched to `request_user_input` |
| `turn-end` | when the agent finishes responding | `Stop` | `Stop` |

oneharness chooses the matcher for `user-prompt`, `user-answer` and `turn-end`,
so a `matcher` beside one of them is a usage error (exit 2); beside `post-tool`
it means what it means beside `pre-tool`. Only Claude Code and Codex install
the four new events today. Every other harness installs nothing for such an
entry: its entry in the JSON report lists it under **`unsupported_hooks:
[{event, reason}]`** (empty otherwise), stderr warns naming it, and the sync
still succeeds, `--check` included, as `unmapped_rules` are treated. Project and
`--global` syncs install the new events alike. Codex runs its hooks only with
its hooks feature on (`codex -c features.hooks=true`, or `[features] hooks =
true` in its config) and asks you to trust a new hook the first time it starts.

**Recording a session you start yourself.** Four entries make a person's own
Claude Code or Codex session (such as the one that launches an orchestration
run) record itself into oneharness's history as a regular session, one turn per
prompt and per question-tool answer, each holding that turn's tool calls:

```toml
[[sync.hooks]]
command = "oneharness history record {harness}"
event = "user-prompt"

[[sync.hooks]]
command = "oneharness history record {harness}"
event = "user-answer"

[[sync.hooks]]
command = "oneharness history record {harness}"
event = "post-tool"

[[sync.hooks]]
command = "oneharness history record {harness}"
event = "turn-end"
```

```console
oneharness sync            # this project; or `oneharness sync --global` for every project
```

**`oneharness history record <harness>`** reads one native hook payload of
that harness (`claude-code` or `codex`) on stdin and records it into the
history session whose id is the harness's own session id (`session_id` in the
payload — what the harness exports to its tools as `CLAUDE_CODE_SESSION_ID` or
`CODEX_THREAD_ID`). A prompt begins a turn whose prompt is the typed text, byte
for byte; a question-tool answer begins one turn per answer (the picked
option's label, or the text typed in its place); a pre- or post-tool payload
adds the open turn's tool events; a turn end closes the turn; anything else
records nothing. One payload delivered by two matching entries — an
`AskUserQuestion` completion reaches both the `user-answer` and the matcher-less
`post-tool` entry — records once. It writes to the store `history list` reads
with no flags (`ONEHARNESS_HISTORY_DIR`, else `history_dir`, else the default),
never writes stdout (a prompt hook's stdout joins the model's context), exits 0
when it recorded or deliberately recorded nothing, and exits 1 with a one-line
reason on stderr for input that is not a payload of that harness or a store it
cannot write. It never exits 2, which a harness reads as blocking the prompt.
Inside a harness session `oneharness run` launched it records nothing: that run
keeps its own history, and a prompt oneharness delivered is no person's input.

```console
oneharness sync                  # write/merge the harness config files in this project
oneharness sync --check          # CI mode: exit 1 (writing nothing) if out of sync
oneharness sync --exact          # hold every allow/deny list to exactly the config's
oneharness sync --check --exact  # CI mode for that: extras in a list are out of sync too
oneharness sync --harness claude-code --cwd ~/proj
oneharness sync --global         # install [[sync.hooks]] into the user-global config (~ / $XDG_CONFIG_HOME)
```

By default `sync` writes the **project** config files. `--global` instead
installs the normalized `[[sync.hooks]]` into each harness's **user-global** location
(`~/.claude/settings.json`, `~/.codex/hooks.json`, `~/.copilot/hooks/…`,
`$XDG_CONFIG_HOME/crush/crush.json`, `$XDG_CONFIG_HOME/opencode/plugin/…`, etc.),
so the gate applies to every project. Permission rules and raw `settings` are
project-scoped only (Codex's rules file included), so configuring them under
`--global` is a loud usage error rather than a silent half-write.

`sync` is **add-only** by default (see the merge rules below): a rule removed
from `oneharness.toml` stays in the harness's file, and a rule hand-added there
passes `--check`. **`--exact`** holds the list at each harness's allow/deny
path to exactly the configured list, in source order — stale and hand-added
entries are removed — while every other key (hooks, `env`, every
non-permission setting) is merged exactly as without it. A list the config
leaves empty is emptied where the file already has one, and never invented
where it does not. Under `--check --exact` any difference in those lists,
extras included, exits 1, and each harness's entry in the report names the
entries in `added_rules` / `removed_rules` (`[{list, rule}]`). The same mode is
`exact: true` in the Node and Python SDKs and `sync_with(&request,
SyncMode::Exact)` in `oneharness-core`.

#### The runtime gate (`oneharness gate`)

A normalized `[[sync.hooks]]` entry's `command` is what each harness runs before a
tool call. **`oneharness gate <id>`** is a ready-made such command: it reads the
harness's pre-tool hook event on **stdin**, and — when the event matches
`--deny-if-contains <substr>` — emits that harness's native *deny* verdict on
**stdout** (otherwise nothing, so the call proceeds). It always exits 0, so a
gate never blocks a call on its own error. The per-harness deny shapes are
sourced from each CLI's hook protocol. The decision is a deliberately trivial
substring match: `gate` exists to prove a synced hook is honored end to end (the
live e2e drives a real harness through it), not to be a policy engine — that is
[allowlister](https://github.com/nickderobertis/allowlister)'s role, which
consumes `oneharness-core`'s installer as a library.

#### The mock/spy responder (`oneharness mock`)

**`oneharness mock <id>`** is the gate's read-write sibling, for behavioral
test suites (the [skilltest](https://github.com/nickderobertis/skilltest)
consumer — see `docs/mock-spy-design.md`): the same stdin/stdout hook loop,
but driven by a `--rules <file>` JSON ruleset that can **intercept** tool calls,
not just deny them. Every observed event is also appended to a `--spy-file`
JSONL log (or `$ONEHARNESS_SPY_FILE`) — the **spy** channel, which records the
*original* tool call even when a rewrite substituted its input (the transcript
`events` can only show post-rewrite reality).

```jsonc
// rules.json — first matching rule wins; no match = allow through (spy-only)
{
  "rules": [
    {
      // all listed criteria must hold (AND). `tool_regex` spans a harness's
      // tool-name casing; `input` matches specific argument fields.
      "match": {
        "tool_regex": "^(?i)bash$",
        "input": { "command": { "regex": "git\\s+push" } }
      },
      "action": { "deny": { "message": "pushes are mocked in this test" } }
    },
    {
      // fake a shell result by declaring ONLY the output: oneharness generates
      // a safely-quoted printf stub itself, so no user-authored command — and
      // nothing real — executes; the model receives this text (+ trailing
      // newline) as the tool's genuine result. `exit_code` fakes a failure.
      "match": { "input": { "command": { "contains": "git status" } } },
      "action": { "stub": { "output": "nothing to commit, working tree clean" } }
    },
    {
      // the general rewrite: substitute any input fields — here redirecting a
      // file read to a fixture (shell stubs are better written with `stub`)
      "match": { "tool": "Read", "input": { "file_path": { "equals": "/etc/prod.yaml" } } },
      "action": { "rewrite": { "input": { "file_path": "/tmp/ws/fixtures/config.yaml" } } }
    }
  ]
}
```

**Matching** — a rule's `match` combines any of these criteria (all present
ones must hold): `tool` (case-insensitive exact tool name) or `tool_regex`;
`event_contains` (substring of the raw hook event — the portable, harness-
agnostic option) or `event_regex`; and `input`, a map from an argument name
(`command`, `file_path`, …) to a predicate — `equals`, `contains`, or `regex`
— so you can match on the *specific* tool input rather than the whole event. An
absent input field fails the rule (never fabricated); a non-string argument is
compared against its compact JSON, so a predicate can still target an array or
object. Regexes are RE2 (linear-time — a caller-supplied pattern can't hang the
responder), unanchored (use `^…$` for exact); an invalid pattern, an empty
needle, or a match with no criteria is a loud usage error before anything runs.

**Actions**: `deny` (the model reads the message as the tool's failure),
`stub` (declare a shell call's output — compiled to a safe printf rewrite, so
it needs the same `mock_rewrite` capability), and `rewrite` (substitute raw
input fields — the primitive under `stub`, and the way to mock file reads).
The model never perceives the substitution: its own tool call (the original)
is already in its context when the hook fires, and what it receives back is
just the result — keep canned output *plausible for what was asked*, since a
self-inconsistent result (a fixture whose content names a different file) is
the one thing a model has been observed to notice.

Per-harness capability — `deny` works wherever the gate does; `rewrite` (and
therefore `stub`, which compiles to one) needs the harness's `mock_rewrite`
shape (see `supports_mock_deny` / `mock_rewrite` in `oneharness list`; a rule
using an action the harness can't express is a loud usage error, never a silent
allow):

| harness | deny | input rewrite (`mock_rewrite`) |
| --- | --- | --- |
| `claude-code` | ✅ | ✅ `claude-nested` (PreToolUse `updatedInput`; also honored for `Read` — file-read mocking) — verified live |
| `codex` | ✅ | ✅ `claude-nested` — verified live, but its hooks engine needs the run to opt in: pass `-c features.hooks=true --dangerously-bypass-hook-trust` (via `--` passthrough or `[harness.codex] args`); the `trust_level` config route loads no hooks |
| `crush` | ✅ | ✅ `crush-flat` (`updated_input`, shallow-merged) — verified live |
| `opencode` | ✅ | ✅ `opencode-shim` (the synced plugin merges the args) — verified live |
| `cursor` | ✅ | ✅ `cursor-permission` (`preToolUse` `updated_input`) — verified live on Linux/macOS (its Windows hook bug applies to mocks too) |
| `qwen` | ✅ | ❌ its documented `updatedInput` is **not honored live** (hook fires, verdict emitted, original ran — measured on all three OSes); deny-only until re-sourced |
| `copilot` | ✅* | ❌ probe-refuted: its repo hooks produced **zero events** headlessly (`-p`), so neither verb can fire through `oneharness run` today |
| `goose` | ✅ | ❌ its hook protocol has no rewrite verdict |

**The single-flag path — `run --mock-rules` (and/or `--spy-file`)** delivers
the hook **for one invocation**, works in an *original* workspace whose
existing config keeps applying (the mock is layered on top), and leaves no
trace afterwards:

```console
$ oneharness run --harness claude-code --cwd ~/proj \
    --mock-rules rules.json --spy-file spy.jsonl --prompt "…"
```

Per-harness delivery (all live-verified; see `mock_delivery` in the registry):
Claude Code takes the hook **on the argv** via a per-run `--settings` temp
file — zero workspace mutation, project/user settings untouched and still in
effect. The others get a **project-scope install through the non-destructive
merge** (existing hooks and unrelated keys preserved), with every touched file
snapshotted before and restored byte-identically after the run — files the
install created are deleted, directories it created are pruned. Codex's
hook-engine opt-in flags (`-c features.hooks=true
--dangerously-bypass-hook-trust`) are appended to its argv automatically; a
`--control` turn's `codex app-server` takes no hook-trust flag, so it gets
`-c features.hooks=true` and its thread carries `bypass_hook_trust` instead.
`--spy-file` alone (no ruleset) installs a pure observer. A selected harness
whose hooks can't fire this way is refused loudly before anything is touched:
qwen (user-scope-only hooks — use the `sync --global` + redirected-HOME
pattern instead) and copilot (hooks never fire headlessly). The report records
`mock_rules` and `spy_file` so a mocked run is distinguishable from a clean
one. One caveat: the restore runs on the normal exit path, so a hard kill
(SIGKILL) mid-run can leave the hook installed — re-running any oneharness
mock/sync in that workspace, or `git checkout`, puts it back; prefer throwaway
workspaces for suites.

<!-- llmlint: ignore-block[contracts_have_one_source_or_a_drift_gate] The user-facing statement of the precedence the task requires here; its source is tests/fixtures/codex-feature-flag-order.json, and the live phase `oh_codex_feature_flag_order` checks it against real Codex. -->
**Codex plugins are off by default.** Codex downloads its whole remote plugin
catalog (about 29 MB from chatgpt.com) on every process start, uncached between
processes, so a host launching Codex hundreds of times a day spends gigabytes
on it — and no oneharness run or probe needs a plugin. So every Codex turn
oneharness starts passes `-c features.plugins=false` right after its subcommand
(`codex exec -c features.plugins=false …`, `codex app-server -c
features.plugins=false`), ahead of the config `args` and the `--` passthrough.
That spelling, not `--disable plugins`, is deliberate: Codex applies
`-c features.plugins=` last-wins, then any `--enable plugins`, then any
`--disable plugins` (both toggles after every `-c`, wherever they sit), so a
caller's own later `-c features.plugins=true` or an `--enable plugins` still
turns plugins on, where nothing could override a `--disable plugins`. The live
codex suite pins that precedence model-free (`oh_codex_feature_flag_order`).
To turn plugins back on from config, set
`plugins = true` under `[harness.codex]` or one `[harness.codex.variant.<name>]`
(the variant's value beats the harness's; a later config layer or `extends`
child beats an earlier one, and one that leaves `plugins` unset keeps it).
oneharness then adds no plugins flag at all, leaving Codex's own configuration
in charge. The opt-in is a typed key resolved apart from `args`, so it survives
a variant or worker that supplies its own `args`. `plugins` under any other
harness is refused at load. The [`oneharness usage`](#subscription-headroom-oneharness-usage)
probe never loads plugins, whatever the config says (it starts `codex app-server
--disable plugins --disable apps -c analytics.enabled=false --stdio`), and `oneharness config`
shows the resolved `plugins` for each codex harness and variant.
<!-- llmlint: ignore-end[contracts_have_one_source_or_a_drift_gate] -->

**Codex's ChatGPT apps are off by default too.** With its `apps` feature on,
every Codex session connects to ChatGPT's apps (connectors) MCP server and
downloads its tool list — about 580 KB, held open for the whole session (table
below) — and no oneharness run uses a connector. So every Codex turn passes
`-c features.apps=false` right after the plugins setting, with the same
precedence: a caller's later `-c features.apps=true` or an `--enable apps` turns
apps back on. What a launch loses is the ChatGPT apps/connectors you linked
(Drive, GitHub and the like): they are not offered to the model as tools. To
keep them, set `apps = true` under `[harness.codex]` or one
`[harness.codex.variant.<name>]`; it resolves exactly like `plugins` (variant
over harness, a later layer or `extends` child over an earlier one, apart from
`args`), is refused under any other harness, and shows in `oneharness config`.
The usage probe and the catalog refresh below always run with apps off.

**Codex's git-repository check can be skipped for one-shot turns.** Codex
refuses a working directory that is neither a git repository nor trusted unless
it is given `--skip-git-repo-check`, and `codex app-server` rejects that flag —
so passing it in `args`, which reach both launch modes, breaks every
`--control` turn. Set `skip_git_repo_check = true` under `[harness.codex]` or
one `[harness.codex.variant.<name>]` instead: `codex exec` and `codex exec
resume` then carry `--skip-git-repo-check`, while a controlled turn's
app-server argv, the pooled server's launch and its pool key stay exactly as
they were, so dispatches differing only in this setting share one server. It
resolves like `plugins` (variant over harness, apart from `args`), defaults to
`false`, is refused under any other harness, and shows in `oneharness config`.

**Codex's model catalog is shared, and its analytics are off, by default.**
Codex fetches its whole model catalog (about 623 KB measured) on every process
start, ignoring the cache it writes, and `codex exec` uploads analytics — product
events and, the biggest part, an OTLP metrics export of about 670 KB measured.
No orchestrated run reads either. So:

- **Analytics:** every Codex launch — `exec`, the `--control` app-server and the
  usage probe — passes `-c analytics.enabled=false` beside the plugins and apps
  settings, ahead of the config `args` and the `--` passthrough, so a caller's
  own later `-c analytics.enabled=true` still wins. Nothing a user sees changes.
  `analytics = true` under `[harness.codex]` or a variant drops the flag (the
  usage probe keeps it whatever the config says).
- **Model catalog:** oneharness keeps one catalog file per Codex home and Codex
  version, `<state>/oneharness/codex-model-catalog/<digest>.json` (`<state>` is
  `$XDG_STATE_HOME`, else `~/.local/state`; `%LOCALAPPDATA%` on Windows; the
  digest is of the resolved `CODEX_HOME` and the executable's `--version`), and
  starts Codex with `-c model_catalog_json="<that file>"` in the same position,
  so the launch fetches no catalog. The file is refreshed once it is older than
  `model_catalog_refresh_seconds` (default `3600`, an hour; at least `1`): one
  oneharness process takes a per-file lock and starts a short `codex app-server
  --disable plugins --disable apps -c analytics.enabled=false --stdio` under the
  launch's environment, sends it `initialize` and nothing else, waits — at most
  10 s — for Codex to write a `$CODEX_HOME/models_cache.json` whose
  `fetched_at` is at or after the millisecond the refresh started, stamped with
  its own version, copies that file's `models` atomically into the catalog
  file, and stops it. oneharness never calls the models endpoint or handles a
  ChatGPT credential itself.
- **The trade-off:** new models, changed defaults and updated model
  instructions reach a launch only when the catalog file next refreshes —
  within the interval. Set `shared_model_catalog = false` under `[harness.codex]`
  or a variant for Codex's own per-launch fetch (no catalog flag, no refresh, no
  wait), or shorten `model_catalog_refresh_seconds`. Both resolve like `plugins`,
  apart from `args`, so a variant's or worker's own `args` never change them.
- **The bounded wait:** a cold or stale burst of launches costs one catalog
  fetch in total. The launch that takes the lock refreshes; every other launch
  that needs the file waits for that one result — at most 12 s, the refresh
  deadline plus the helper's start — and starts with the refreshed file; none
  uses the stale one while a refresh is under way.
- **The failure fallback:** when the refresh fails or times out, or the wait
  ends with no fresh file, the refreshing process records the failure beside
  the catalog file, and for 5 minutes from it every launch goes without a fresh
  catalog — with the existing stale file when there is one, else with Codex's
  own per-launch fetch — prints one warning, and starts no further refresh. A
  run never fails over its catalog. An executable whose `--version` names no
  Codex version, or a launch with no Codex home, gets no shared catalog.
- `oneharness config` shows the resolved `shared_model_catalog`,
  `model_catalog_refresh_seconds`, `analytics`, `apps` and
  `skip_git_repo_check` for each codex harness
  and variant; `--print-command` shows the catalog flag with a
  `<shared model catalog>` placeholder, since a dry run cannot ask the
  executable for the version the path is keyed by.

#### What a Codex launch downloads

Every request a default launch and a one-command turn make, measured on
**codex-cli 0.159.2** (Linux, ChatGPT Pro sign-in, 2026-10-13) with
[`scripts/codex-network-breakdown.py`](scripts/codex-network-breakdown.py), which
runs one launch in a rootless network namespace behind a byte-counting CONNECT
proxy and names each tunnel's request from Codex's own `RUST_LOG` trace. Bytes
are the payload relayed through each tunnel (TLS included), received / sent,
per launch:

| Request | Endpoint | Removed by this node's defaults? | Switch | What a launch loses without it | Measured received / sent per launch |
|---|---|---|---|---|---|
| Model catalog | `GET chatgpt.com/backend-api/codex/models` | yes — the launch reads the shared catalog file | `shared_model_catalog = false` restores it | new models, changed defaults and model instructions arrive only at the next refresh, within the interval | 0 / 0 under the defaults; 622,993 / 3,723 on `exec` and twice (623,006 / 3,727 and 622,124 / 4,464) on a `--control` launch without them; one refresh per interval per Codex home and version costs 626,985 / 7,389 |
| Analytics | `POST chatgpt.com/backend-api/codex/analytics-events/events`; OTLP metrics to `ab.chatgpt.com` | yes | `analytics = true` | nothing a user sees | 0 / 0 under the defaults; on `exec` without them three event posts, 17,127 / 18,526, and the OTLP export, 5,935 / 669,587; on `--control`, 6,450 / 4,437 |
| ChatGPT apps (connectors) MCP | MCP over HTTP to `chatgpt.com`, held for the session (the trace names no path) | yes | `apps = true` | linked ChatGPT apps/connectors are not offered to the model as tools | 0 / 0 under the defaults; 580,312 / 9,865 on `exec`, 580,522 / 9,841 on `--control` without them |
| Responses websocket: prewarm and turn | `wss://chatgpt.com/backend-api/codex/responses` | no — not avoidable from config (the built-in provider's websocket transport) | none | the turn itself; the prewarm uploads the prompt prefix the turn then reuses | 112,253 / 28,908 (`exec`), 112,537 / 28,908 (`--control`) |
| Git-attribution read | `GET chatgpt.com/backend-api/wham/settings/user` (by Codex's source; the trace names no path for this thread-start tunnel) | no — not avoidable from config, once per thread | none | Codex's commit-attribution settings | 7,175 / 3,687 |
| In-turn read | `chatgpt.com`, opened inside the turn's `world_state.build` (the trace names no path) | no — not avoidable from config | none | unknown; found by the measurement, not the source reading | 5,891 / 4,317 |
| Cloud config bundle | `chatgpt.com` cloud config (Business, Edu and Enterprise plans only) | no — conditional | none | those plans' managed configuration | 0 / 0 measured: this plan loads none (`Cloud config bundle load completed (none)`) |
| OAuth refresh | `auth.openai.com` (only past 8 days, or after a 401) | no — conditional | none | the session's credentials | 0 / 0 measured: no refresh was due |
| Usage probe's reads | `chatgpt.com`, three short reads around `account/rateLimits/read` (the trace names no path) | no — the probe's purpose | none | the headroom figures | 22,058 / 11,059 in total |

Each figure comes from one run of

```console
$ XDG_STATE_HOME=<scratch>/state ONEHARNESS_CONFIG=<config.toml> \
  scripts/codex-network-breakdown.py --label <name> --trace \
    --rust-log "debug,hyper=info,hyper_util=info,h2=info,rustls=info,tokio_tungstenite=info,tungstenite=info" \
    -- oneharness run --harness codex --format json --compact \
       --prompt 'Run the shell command `echo oneharness-network-measure` and reply with only its output.'
```

with `--control --session <name> --session-dir <short dir>` added for the
`--control` turn, `oneharness usage --harness codex --format json --compact` for
the probe, an empty config for the defaults and `[harness.codex]
shared_model_catalog = false`, `analytics = true`, `apps = true` for "without",
from a git repository so `codex exec` runs. The host's own Codex config set
`[features] plugins = false` (oneharness passes `-c features.plugins=false`
either way), `approval_policy = "never"` and `sandbox_mode =
"danger-full-access"`.

**Before and after**, namespace totals received / sent per launch:

- the usage probe: **24,206 / 13,317** under this node's defaults with a fresh
  catalog, against **650,868 / 19,150** without them (a probe that refreshes a
  cold catalog first: 655,022 / 23,190);
- a one-command `codex exec` turn: **129,303 / 41,396** against
  **1,375,674 / 751,971**;
- a one-command `--control` turn: **129,751 / 41,556** against
  **1,986,067 / 79,719**.

The tunnels left 4,484 B (10.8 %) of the defaults `exec` turn's sent bytes
unaccounted, and 12,250 B (1.6 %) without the defaults — the namespace's own
framing and DNS. The half a megabyte or more a turn sent that Codex's request
bodies could not explain was the OTLP metrics export: 669,587 B to
`ab.chatgpt.com`, which `analytics = false` removes. Under the defaults with a
fresh catalog file Codex's trace shows no catalog request: its refresh worker's
`list_models{refresh_strategy=online}` span completes in well under a
millisecond from the static file and opens no connection, where without the
defaults the trace names `GET /backend-api/codex/models` (twice on a `--control`
launch). The measurement corrected the source reading in four places: the
catalog is about 623 KB, at the top of its estimate; a `--control` launch
fetches it twice; the apps MCP connection, which the reading missed, is the
largest request a session makes; and the cloud config bundle made no request.

**The standing-policy path** — a `[[sync.hooks]]` entry synced into the harness's
own config — remains available for policies that should persist (and is how
qwen's user-scope delivery works):

```toml
[[sync.hooks]]
command = "oneharness mock {harness} --rules /tmp/ws/rules.json --spy-file /tmp/ws/spy.jsonl"
```

The rewrite path AND the ephemeral delivery are drift-alarmed live per harness
by the `oh_mock_enforce` e2e phases (driven through `run --mock-rules`: the
substituted command must run, the original must not, the spy log must keep the
original event, and the workspace must carry no trace of the hook afterwards).

The merge is deliberately conservative:

- **Unrelated keys are never touched** — objects merge per key, and only the
  keys oneharness manages are written.
- **Lists union** — existing entries keep their order and place; missing ones
  are appended. Re-syncing is therefore idempotent (`sync` adds and updates,
  it never removes — run `sync --exact` to hold the allow/deny lists to the
  config, or delete by hand). The Codex rules file is the exception: it is
  oneharness's alone, so it is replaced whole in both modes.
- **Scalars oneharness manages take the config's value** — the unified config
  is the source of truth for the keys you declared, and only those.
- **Unparseable files are refused, untouched** — a JSONC file with comments,
  say, fails loudly rather than being rewritten without them. Writes are
  atomic (temp file + rename), and an existing higher-precedence variant
  (crush's `.crush.json`) is merged into rather than shadowed.
- **Nothing is dropped silently** — a setting with no mapping for a harness is
  a parse error (per-harness fields) or surfaced as `unmapped` in the JSON
  report plus a stderr warning (top-level fields); an individual rule a harness
  cannot express (Codex) is surfaced the same way in `unmapped_rules`.

To opt out: name the files to load with `--config` (see
[Configuration](#configuration)); `--no-config` (or
`ONEHARNESS_NO_CONFIG=1` for wrappers and hermetic test suites) ignores every
config file **and** the env overrides, leaving only flags and defaults. `detect`
honors the configured `bin`s too, so it probes the same binaries `run` would
invoke.

**`oneharness config`** is the debugging surface for the layering: it prints
the effective configuration with every value's provenance — the config file
path that supplied it, `"environment"` for an `ONEHARNESS_*` override, or
`"default"` for a built-in — plus per-key attribution
for `[env]` and per-field attribution for each `[harness.<id>]` section. It
takes the same `--cwd`, `--config`, and `--no-config` as `run`, so it shows
exactly what a run from that directory would load:

```console
$ oneharness config --cwd ~/proj | jq '{config_files, model, timeout}'
{
  "config_files": ["/home/me/.config/oneharness/config.toml", "/home/me/proj/oneharness.toml"],
  "model": { "value": "gpt-5", "source": "/home/me/proj/oneharness.toml" },
  "timeout": { "value": 30, "source": "/home/me/.config/oneharness/config.toml" }
}
```

Its JSON also carries `answer_settings`: for each candidate the selection can
reach, the harness, its effective model and every setting that can change its
answer, without provenance and in canonical order, so a tool that fingerprints
a judge can ignore changes that only route a run. Its shape and the
classification of every setting are in [docs/contract.md](docs/contract.md#answer-settings);
the text view omits it.

Which settings can reach which harness is the support table above: `model`,
`system`, bypass, and output format are per-harness capabilities; `timeout`,
`env`, `bin`, and `args` are enforced by oneharness and work everywhere.

### Exit codes

<!-- llmlint: ignore-block[contracts_have_one_source_or_a_drift_gate] This section is the one place the documentation states `run`'s exit-code rule (the `--require-available` and chain passages link here rather than restating it); its drift gate is the behavior, pinned per shape through the real binary (`a_missing_only_candidate_stops_the_default_chain_and_exits_1`, `a_missing_only_candidate_exits_1_under_a_batch_and_a_continuation_too`, `missing_binary_is_skipped_not_failed`). -->
One invariant holds whatever the run's shape: **the process exits `1` whenever
no selected harness could do the requested work.** A missing harness is still
`skipped` data in its result (never a crash), but `skipped` is never a
successful process outcome on its own.

- `0` — the harness that ran succeeded (or it was a dry run).
- `1` — the harness that ran `nonzero`/`timeout`/`spawn-error`ed or was
  `cancelled`, never produced a schema-conforming answer under `--schema`, or
  **no selected harness could run at all** (not installed, or unable to
  start).
- `2` — usage/configuration error (bad args, unknown harness, no prompt, an
  unreadable or invalid `--schema` file).

Under the default [`fallback`](#fallback-mode-first-that-runs-wins) mode that
is the whole rule: `0` when the harness that ran succeeded, `1` when it ran but
failed **or** when no candidate could run — the fallen-through candidates never
count against the run. A chain of exactly one candidate follows it too, whether
it carries a plain prompt, a [batch](#batch-runs-same-prefix-prompt-caching) or
a `--resume`/`--fork` continuation: a missing only harness exits `1` on every
one of those.

[`--run-mode parallel`](#fallback-mode-first-that-runs-wins) is the one
explicit opt-out: every selected harness runs, `0` means every one was `ok` or
`skipped`, and `1` means at least one failed — a missing harness is tolerated
there unless `--require-available` makes it a failure.

<!-- llmlint: ignore-end[contracts_have_one_source_or_a_drift_gate] -->

### Cancelling a run (Ctrl-C, SIGINT/SIGTERM)

A harness launcher runs in its **own process group** (Unix) / Job Object
(Windows), so killing `oneharness` outright would not take the harness with it —
and an agent left running keeps working and billing. `oneharness run` therefore
handles `SIGINT`/`SIGTERM` itself while harnesses are in flight:

1. every running harness — **including one that has printed nothing at all** —
   and its whole descendant tree is terminated, the same teardown a `--timeout`
   performs;
2. any harnesses still queued are left unspawned;
3. the ordinary JSON report is still written to stdout, with each cut-short
   result as `"status": "cancelled"` (and an `error` saying so). Whatever output
   the harness had already produced is still normalized into `text`/`usage`/
   `events`, exactly as it is for a timeout;
4. the process exits `1`.

`cancelled` is distinct from `timeout` (the harness was given its whole deadline
and exceeded it): nothing was exceeded, the run was stopped. A **second**
`SIGINT`/`SIGTERM` exits immediately with `130` without waiting for teardown.

Library consumers get the same guarantee without touching process signals:
`oneharness_core::io::cancel::CancelToken` is passed as `RunControls::cancel` to
`io::run::run` (see [Driving a run from Rust](#driving-a-run-from-rust-no-oneharness-process)),
or directly to `runner::run_job_cancellable`, `run_job_streaming_cancellable`, or
`run_jobs_with_cancel`, and cancelling it tears the tree down through the same
path. `io::cancel::install_signal_cancel()` is the opt-in that wires the host's
signals to it (the CLI calls it for `run`).

### The result envelope vs. the normalized signals

The execution envelope — `command`, `exit_code`, `duration_ms`, `status`,
`stdout`, `stderr` — is **guaranteed and identical** across harnesses.

Alongside it, oneharness lifts a few **best-effort** signals out of each
harness's bespoke stdout so consumers don't have to parse it per harness. Each is
`null`/empty when it can't be found, is **never fabricated**, and (where there's
more than one possible method) records how it was found. This also applies to
bytes captured before a `timeout` or a cancellation: the result stays
`timeout`/`cancelled`, while complete records can still populate `text`, `usage`,
`session_id`, and `events` (a truncated final JSONL record is ignored rather than
invalidating earlier ones):

- `text` / `text_source` — the final assistant message, normalized to one clean
  string across harnesses (`json:result` for Claude Code's terminal event,
  `json:opencode-parts` for OpenCode's JSONL text parts, `stream-json:result` for
  Cursor, `raw` for a plain-text harness, …). **`text` is a convenience, not a
  guarantee: it is `null` whenever extraction isn't possible, and `text_source`
  is then `null` too.** A consumer that needs certainty reads the guaranteed
  `stdout` — when `text` is `null`, `stdout` is the fallback that always carries
  the harness's real output.

  **Crush's text can come from its session store.** `crush run` prints its
  reply as it streams and can exit before printing the last deltas (crush
  v0.102.0 races its printer against the agent finishing), so its stdout can be
  only the start of the reply. After an `ok` plain (not `--control`) crush run,
  oneharness reads the run's turn back from crush's own store (`crush session
  show <id> --json`, against the run's cwd and `--data-dir`, i.e.
  `<data-dir>/crush.db`). Crush names the session a `run` creates nowhere it
  prints, so the run's session is identified by the prompt oneharness sent: of
  the sessions crush created since the run began (or the run's `--session`
  when it continued one), the one whose last turn's user message is that prompt
  (what was piped to crush's stdin, then its positional arguments, compared
  without surrounding whitespace). A session someone else creates in the same
  store meanwhile — a parallel run or batch in the same directory, or a
  person's own crush — sent another prompt and is passed over, and that
  session's id is reported as the run's `session_id`. When stdout is a strict
  prefix of that turn's assistant text, `text` is the stored reply and
  `text_source` is `crush-session`; otherwise `text` is stdout's and
  `text_source` is `raw`. When the store cannot be read it is
  `raw:crush-session-unavailable`, and when the run's session cannot be told
  apart — no session, or more than one, created since the run began holds its
  prompt (two runs sending the same prompt into one store at once), a
  `--schema` re-ask (a fresh `crush run` with a prompt of its own), or
  `--continue` — it is `raw:crush-session-unidentified`; both keep stdout's
  text, never another session's, and say why on stderr. `stdout` itself is
  always what crush printed.
- `usage` / `usage_source` — `{ input_tokens, output_tokens, cache_read_tokens,
  cache_write_tokens, cost_usd }`, each field independently `null` when the harness
  doesn't report it (cost is commonly absent on subscription auth). The `usage`
  object is always present so the shape is stable for cross-harness cost/latency
  tables. `usage_source` records the method: `json` for a harness that reports a
  whole-run total in one event (Claude Code), `json:summed-steps` for one that
  reports per-step usage that oneharness sums (OpenCode), and
  `jsonrpc:codex-app-server` for a Codex [`--control`](#turn-control-interrupt-a-running-turn)
  turn, read off the app-server's own `thread/tokenUsage/updated` for that
  turn's thread into the same fields a `codex exec` turn fills (on a resumed
  thread, only this run's turns count: the totals the server replays on resume
  are subtracted). The two cache fields
  surface **provider-side prompt-cache** counts — `cache_read_tokens` is prefix
  tokens served cheaply from cache, `cache_write_tokens` is tokens written to it
  (a.k.a. cache creation) — so a consumer can confirm a repeated/forked run
  actually hit the cache. Cache-reporting support today (the rest leave both cache
  fields `null` — never `0` as a guess):

  | harness | cache fields | source field(s) |
  |---------|:------------:|-----------------|
  | `claude-code` | ✓ read + write | `usage.cache_read_input_tokens` / `usage.cache_creation_input_tokens` |
  | `opencode` | ✓ read + write | summed `part.tokens.cache.{read,write}` |
  | all others | — | (no cache counts emitted; `cursor` emits no usage at all) |

  Each supported harness has a live drift alarm (`oh_cache_assert` in its
  `scripts/e2e-<id>.sh`): a second run within the cache TTL must surface
  `cache_read_tokens > 0`, proving the extraction matches the real output shape.
- `telemetry` — the measured execution telemetry for the run, `null` when nothing
  was measured (never estimated). Internally tagged by `source`, so a consumer
  switches on one value:
  - `provider_measured` — the harness's transcript carried a complete provider
    trace: `{ started_at, finished_at, model_ms, tool_ms,
    time_to_first_token_ms }`, the model/tool split of the run's wall clock.
  - `stdout_observed` — `{ tool_ms }`, the union of tool intervals observed at
    the stdout pipe, for a harness whose transcript has no provider trace to
    split. Not provider-measured, and with no model-latency counterpart.
  - `partial_invocation` — `{ started_at }` only: a trace-capable run that failed
    before its trace completed. When it began is measured; a split read out of a
    transcript that stopped mid-turn would not be.

  The same numbers are frozen into the history record; the field is on the result
  so a consumer reading a run it just made never has to re-open the history file
  for them.
- `session_id` — the handle a harness exposes for continuation, read from the
  snake_case `session_id` (Claude Code, Cursor, Qwen), camelCase `sessionID`
  (OpenCode), or Codex's `thread_id`; feed it back via `run --resume <session>`
  (single-harness) to drive a faithful multi-turn against the real agent, or add
  `--fork` (Claude Code / OpenCode) to branch independent follow-ups off one cached
  prefix. `null` for a harness that emits no id headlessly (Goose, Copilot) — their
  handle is caller-supplied, never scraped (see the support matrix).
- `observed_model` — the model the harness **itself** reported the conversation
  would run under, read off its own protocol before any token was spent. Today
  only codex's app-server reports one (a [`--control`](#turn-control-interrupt-a-running-turn) turn:
  `result.model` of its `thread/start` / `thread/resume` response, which names
  the thread's model before the turn is submitted); every other path reports
  `null`. Never inferred and never copied from `model`: where both are set they
  are the requested model and the served one, and when the two differ the turn is
  **refused before it starts** as `model_mismatch` (below) rather than spent on
  the wrong one — which is what a per-harness `[harness.codex] model` silently
  did while codex ran its own default (issue #1283).
- `startup` — how a Codex turn driven over an app-server (a
  [`--control`](#turn-control-interrupt-a-running-turn) turn, on the shared
  server or its own) got going: `server_ready_ms` (the server answered
  `initialize`), `thread_open_sent_ms` (`thread/start` or `thread/resume` sent),
  `thread_opened_ms` (its answer read) and `turn_started_ms` (Codex said the turn
  began), each in whole milliseconds after the run's `started_at`. What a turn
  waited for before its model was asked anything is the difference between two
  of them. An instant a failed turn never reached is absent, as is the object on
  a run that has no such steps or reached none; the history record carries the
  same object.
- `session` — the uniform `--session` handle in play (else `null`): `{name, phase
  (create|continue), token, store_file}`. Lets a consumer thread one stable name
  across turns while oneharness maps it to the harness's `session_id` above. See
  [Session handle](#session-handle).
- `events` / `events_source` — a **normalized array of tool-call / action
  events** the harness took, in order, so a consumer can assert on *behavior*
  (`ran bash with a command matching /…/`, `edited exactly config.yaml`, `used ≤
  3 tool calls`), not just the final `text`. Each entry is an `ActionEvent` —
  `{ kind, name, input, output, index, … }` — whose fields are described once,
  on the Rust struct, and carried from there into the generated SDK schemas
  (`npm/oneharness-sdk/src/generated/schemas.json`, drift-checked by `just
  sdk-check`). Not every entry is a tool call: `kind` also names the agent's
  own `message` and `reasoning` text, so a consumer counting tool calls filters
  on `kind`. `events` is `null` (never `[]`) when the harness's
  output carries no machine-readable trace — a plain-text harness (Goose, Qwen,
  Crush, Copilot), or Claude Code's single-document `json` result, which
  omits the intermediate transcript — with `events_source` then also `null`, so a
  consumer tells "harness doesn't expose it" from "no tools were used." Like
  `text`, it is best-effort and never fabricated; consumers needing certainty
  parse `stdout`.

  Events require the harness to run in a format that carries a **tool
  transcript**. Some emit one in the format oneharness already uses; the rest
  need a richer format, which **`--events`** (and `--stream`) selects
  automatically per harness (`HarnessSpec.events_format`) without you knowing the
  quirk — and without breaking text extraction. Every shape below was **sourced
  from a real transcript** captured from the live CLI (never guessed) and is
  drift-alarmed by a per-harness live e2e (`oh_events_assert`):

  <!-- llmlint: ignore-block[contracts_have_one_source_or_a_drift_gate] This is the user-facing statement of where each Claude Code `calls` entry's figures come from, which the task requires here; its drift gate is the behavior, pinned through the real binary by `crates/oneharness-e2e/tests/lean_session.rs` (the one-call, two-call, schema re-ask and malformed-stream journeys assert the flag in argv and each call's figures). -->

  | harness | events via | `events_source` | `skills_invoked` |
  |---------|------------|-----------------|------------------|
  | `opencode` | `json` (default) | `json:opencode-parts` | reported |
  | `cursor` | `stream-json` (default) | `stream-json:cursor-tool-calls` | reported |
  | `claude-code` | `--events` → `stream-json` (adds the required `--verbose`, and `--include-partial-messages` for per-call usage) | `stream-json:content-blocks` | reported |
  | `codex` | `exec --json` (default; `--events` needs no upgrade) | `json:codex-items` | reported |
  | `qwen` | `--events` → `--output-format stream-json` | `stream-json:content-blocks` | reported |
  | `goose`, `crush`, `copilot` | no machine-readable transcript headlessly | — (null) | — (null) |

  <!-- llmlint: ignore-end[contracts_have_one_source_or_a_drift_gate] -->

  Four recognizers cover these, each harness-agnostic: OpenCode parts (a `tool`
  part is a `tool_call`; a completed `text` part a `message` and a completed
  `reasoning` part a `reasoning`, one per part id), the Anthropic content-block
  shape (Claude Code + Qwen), Cursor's `tool_call` events, and Codex's
  `command_execution` items. `goose`, `crush`, and `copilot`
  emit only decorative TUI text headlessly (confirmed by probing the live CLIs),
  so `events` stays `null` for them — the honest answer, not a gap.

  **Streaming** (`oneharness run --stream <one harness> --format json` — without
  `--format json` a stream is the readable text view instead) emits
  each event as an NDJSON `{"type":"event","event":{…}}` line as it finishes,
  then a terminal `{"type":"result","report":{…}}` line with the full envelope.
  With history on, a `run-started` line opens each candidate; a granted Codex
  that must index the real sessions itself is announced by a `codex-reindex`
  line before it starts ([Codex's overlay](#the-run-level-allowlist)). A
  consumer can **short-circuit** the moment it sees a disallowed action by
  closing the stream — oneharness's next write fails (broken pipe) and it tears
  the harness down, so a bad turn is cut off instead of paid for in full. Stream
  runs one harness at a time (no batch, no `--schema`); `--stream` implies the
  `--events` format selection. In `parallel` mode that means exactly one
  selected harness — several would interleave their streams on one stdout —
  but a whole [fallback](#fallback-mode-first-that-runs-wins) chain (the default)
  is allowed, because only the candidate that runs ever publishes events.
  Streaming is also settable declaratively as `stream = true` in config (or
  `ONEHARNESS_STREAM`), so a consumer that always reads events does not have to
  inject the flag per invocation; `--stream` / `--no-stream` beat it either way.
  A config that asks for streaming on a selection that cannot stream raises the
  same loud usage error the flag does — turn it off for that call with
  `--no-stream`.
- `skills_invoked` — the **skills the agent invoked** during the run, so a
  consumer can ask "did this prompt make the agent pick skill X" without
  knowing how each harness shows it. `null`, or an array of strings: each is
  the `name` a skill's `SKILL.md` front matter declares, in order of first
  invocation, each name at most once, and `[]` when oneharness read the run's
  transcript and found no skill invoked. It is `null` when the run carries no
  transcript oneharness reads (`events_source` is `null`), or when oneharness
  recognizes no skill-invocation shape for that harness, so a non-null value
  needs the transcript asked for the way `events` does (`--events` or
  `--stream`). The last column of the table above marks the harnesses that
  report it, each held to its real CLI by the same live e2e
  (`oh_events_assert`); every other harness reports `null`, never a
  misleading `[]`.

  Claude Code and Codex identify a skill by its directory, so the declared
  name is taken from the front matter the transcript itself shows, else from the `SKILL.md`
  the transcript points at, read once the run has ended. It is the string YAML
  reads there, in whichever style it is written (plain, single- or
  double-quoted, or a literal or folded block scalar), exactly as decoded: a
  block scalar written `>` or `|` keeps its final line feed, and `>-` or `|-`
  does not. When neither yields
  one (the file is gone, or declares no string `name`), the string is the name
  of the skill's directory, which is the same name for any skill following the
  Agent Skills rule that `name` matches its directory. A recognized invocation
  is never dropped. Qwen Code's and OpenCode's `skill` tools name the skill by
  its declared `name` directly, and Cursor's read of a `SKILL.md` shows the
  front matter it declares that name in.
- `failure_kind` / `failure_kind_source` — on a non-zero run, a coarse reason
  (`auth`, `rate_limit`, `model_not_found`, `quota`, `session_not_found`,
  `untrusted_directory`, `input_too_large`, `model_mismatch`) so a
  caller can tell a retryable condition from a broken request. `session_not_found`
  is the harness refusing to continue a session its identity has never seen — a
  resumed token belongs to exactly one identity's session store, so it is a
  provisioning miss like `auth`, not a task failure. `untrusted_directory` and
  `input_too_large` are **precondition** refusals: the harness's own check failed
  before it made the request at all (Codex declining a directory it does not
  trust, or an input past the provider's character cap), so no model was called
  and no tokens were spent. When the provider states the cause in machine-readable
  terms — Codex's `{"input_error_code":"input_too_large","max_chars":…,
  "actual_chars":…}` — that object is quoted **verbatim** into the result's
  `error` and into the fallback block's `detail`, so a caller can shard against
  the real cap instead of re-parsing raw stdout. `model_mismatch` is the third
  precondition refusal, and the one oneharness answers itself: the harness
  reported (in `observed_model`) that it would run the conversation under a model
  other than the requested one, so no turn was submitted — no work done, no token
  spent — and the `error` names both models as the config and the server spelled
  them (`codex would run this turn under "gpt-6-astra", not the requested
  "gpt-5.6-sol"`). This is **distinct from `status`**,
  which only records oneharness's relationship to the process. One kind,
  `tool_deferred`, is reported even on a `status: ok` run: the harness exited
  cleanly but only **deferred** a builtin tool call (`Read`, `Bash`, …) instead
  of executing it, so it produced no result. This happens in **bridged/managed
  Claude Code deployments** (where `tengu_non_deferrable_builtins` is empty and
  every builtin is deferred) — a tool-using run there silently dead-ends. When
  detected, oneharness sets `failure_kind: "tool_deferred"`, writes an actionable
  `error` naming the tool, and fails the run (non-zero exit) instead of letting it
  look like an empty or schema-invalid answer. **Agentic / tool-using runs against
  `claude-code` require a deployment that executes tools inline** (a standalone
  environment or CI); a deferring deployment is unsupported for them, and there is
  no consumer-side flag to force inline execution.

  **A run that completed and did the work carries no `failure_kind`.** A refusal
  classification says the harness or its provider would not run the task, and a
  process that exited `0` having recorded a tool call or billed tokens is that
  claim's own refutation — so the envelope wins and the classification is not
  stamped. Either kind of evidence is enough on its own: a harness that reported
  no accounting at all and ran a tool did the task just as decisively. The
  classification is read one record at a time out of a transcript, while the
  envelope is what the harness said about the whole run: a 94-minute Claude Code
  turn that exited 0 having billed $12.11 published `failure_kind: "rate_limit"`,
  read off an intermediate `is_error` record it had already retried past, and the
  supervisor consuming that field killed the finished dispatch and threw the
  completed work away. `tool_deferred` is unaffected, being the one kind that is
  not a refusal: it describes what a run that *did* complete produced, so a clean,
  billed exit is its shape rather than a contradiction of it.
- `work` — what a run that failed with **nothing classified** has to show for
  itself: `"done"` where the harness recorded a tool call or billed usage,
  `"none"` where nothing says it got that far. `null` on every other run (a
  success raises no such question, and a classified failure has already answered
  it). It is the reading the fallback verdict itself consults, published rather
  than left to be re-derived: without it a candidate that never got started — a
  launcher shim that could not resolve the binary, say, exiting in 60ms — looks
  exactly like one that tried the task and failed it, and a chain that stopped at
  the first reads like a chain that stopped at the second. Publishing it changes
  no verdict: a candidate reading `"none"` still stops a chain (see
  [fallback mode](#fallback-mode-first-that-runs-wins)), and one reading `"done"`
  still never falls through it.

Coverage is keyed off each harness's documented output shape — Claude Code's
`result` JSON, OpenCode's JSONL (`text` parts for the answer, `step_finish` for
usage), Cursor's `stream-json` — and widens as more shapes are sourced; an absent
signal is the honest answer, not an error. Consumers that need certainty should
parse `stdout` themselves.

#### Streaming events

The CLI already emits the normalized events incrementally with `run --stream
--format json`, using the Rust-owned `RunStreamEnvelope` contract described
above (a bare `run --stream` prints the same events as readable text lines). Non-streaming
runs still return the same events at the end in `RunReport.results[].events`. It
composes with [`--run-mode fallback`](#fallback-mode-first-that-runs-wins), so a
consumer that needs a chain surviving a subscription limit does not have to give
up watching the turn.

The Node and Python SDKs expose this contract as `runStream` / `run_stream` async
iterators. A behavioral consumer such as `skilltest` can **short-circuit the
moment it observes bad behavior** (a forbidden `rm -rf`, an out-of-scope network
call), killing the run instead of paying for a full turn before judging it.

### Structured output

`run --schema <path>` constrains each harness's final answer to a [JSON
Schema](https://json-schema.org/) and validates it, so a programmatic consumer
gets a checked JSON value instead of prose to parse. The schema is delivered two
ways, chosen per harness:

- **Native** where the CLI supports it. `supports_native_schema` in `oneharness
  list` flags these, read from the `schema` column of the translation table
  under [Long sessions](#long-sessions-compaction-a-lean-tool-set-images-and-per-call-usage).
  - **Claude Code**, every schema: `--json-schema`. With `--output-format`
    unset or `stream-json`, with or without `--image`, the run is
    `--output-format stream-json` (with `--image`, stream-json in too: the
    image rides a stream-json input frame). The value is the stream's `result`
    event's `structured_output`, and the result's `calls` lists every model
    call with the usage Claude Code reported for it. Only an explicit other
    format (`json`, `text`) runs `--output-format json`, where the value is the
    result document's `structured_output` and `calls` is absent (`diagnostics`
    says why): that document carries no per-call usage. Beside `--image` such
    a format is refused before any harness starts. There is no fallback to the
    prompt path on Claude Code.
  - **Codex**, only a schema OpenAI strict mode accepts: written to a private
    temp file for the run and passed as `--output-schema <file>` (on `exec` and
    `exec resume`, beside any `--image=`); the value is the final
    `agent_message`. Codex sends the schema as a *strict* `json_schema`
    response format, which the API refuses (HTTP 400 `invalid_json_schema`)
    for any other schema, so the choice is made from the schema's shape before
    the run — never as a retry after a failure, and no schema is rewritten.
    Native means all of: the root is `type: object`; every object node has
    `additionalProperties: false` and lists every property in `required`;
    every node states a `type` (or is a `$ref` or an `anyOf`); and every
    keyword is in the probed whitelist, `STRICT_KEYWORDS` in
    [`crates/oneharness-core/src/domain/structured.rs`](crates/oneharness-core/src/domain/structured.rs)
    (its one source: the annotations, the structural keywords, `anyOf`,
    `$ref`/`$defs`, a typed `enum`/`const`, and the string, numeric and array
    bounds). Any other schema —
    an optional property, `allOf`, `oneOf`, `not`, `if`, `format`, an untyped
    `enum`/`const`, a non-object root — keeps the prompt-based path below,
    exactly as before.
- **Prompt-based** for every other harness (and codex's non-strict schemas) —
  the schema is appended to the prompt as an instruction to emit only a
  conforming JSON value, which oneharness then recovers from the final text
  (unwrapping a ```` ```json ```` fence or an object embedded in prose).

Either way oneharness **validates the result itself** (with the
[`jsonschema`](https://crates.io/crates/jsonschema) crate), so a native flag the
harness ignores is still caught. On a validation failure it re-prompts the
harness with the prior answer and the exact errors, up to `--schema-max-retries`
times (default 2 — so at most `1 + N` invocations per harness). The loop runs
**per harness**, so a `--schema` run across many harnesses under `--run-mode
parallel` is still concurrent.

> Codex's `--output-schema` was [reported ignored once the agent uses
> tools](https://github.com/openai/codex/issues/15451). On codex 0.159.2 it was
> not: real runs with and without `--image`, in a turn that ran no tool and in
> one that ran a shell command first, all ended on a final `agent_message`
> that conformed to the schema.

Each result gains four fields (all `null` when no `--schema` was given):

- `structured` — the JSON value extracted from the answer and validated. Carries
  the **last-attempted** value even when it failed, so you can see what the
  harness produced; `null` only when no JSON could be extracted at all (never
  fabricated).
- `schema_valid` — `true`/`false` for the final attempt. A `false` here makes the
  run a failure (exit `1`), so you can gate on "did I actually get conforming
  output".
- `schema_attempts` — how many times the harness was invoked under the loop
  (`1 + retries`). Each re-ask is a fresh run, and where the harness reports
  per-call usage the result's `calls` lists every attempt's model calls, oldest
  first.
- `schema_error` — the validation errors from the final attempt, joined for
  display; `null` when valid.

The top-level report echoes the applied `schema` and `schema_max_retries`. Both
the schema path and the retry budget are also configurable
(`schema_file` / `schema_max_retries` in `oneharness.toml`).

```console
oneharness run --harness claude-code --prompt "extract the person from auth.py" \
  --schema person.json --compact | jq '.results[0].structured'
```

**Windows note.** A JSON Schema is quote-heavy, and a harness installed as an npm
`.cmd` shim receives its arguments through cmd.exe's `%*` forwarding, which
mangles quote-containing arguments. So on Windows the native `--json-schema`
delivery (and a schema appended to the prompt) may not reach a `.cmd`-shim
harness intact — structured output is most reliable on Linux/macOS, or on Windows
against a real `.exe` harness. oneharness's own argv construction and validation
are exercised on Windows by the hermetic test suite regardless.

### Session handle

Driving a faithful multi-turn conversation against a real agent means continuing
the *same* harness session each turn. The low-level way is `--resume <id>`: run
once, read `session_id` from the report, pass it back next turn. That works, but
the caller carries per-harness bookkeeping — extract the id, thread it, and know
which harnesses even emit one.

`--session <name>` removes that. You pick a stable name and pass it every turn;
oneharness maps the name to the harness's native session id in a small store
(`<state dir>/oneharness/sessions/<project-slug>/<name>.json`, or `--session-dir`),
so:

```bash
# Turn 1 — starts fresh, captures the harness's session id under the name "triage".
oneharness run --harness claude-code --session triage --prompt "Investigate the flaky test."
# Turn 2 — same name resumes the same session; you never touched the native id.
oneharness run --harness claude-code --session triage --prompt "Now propose a fix."
```

The report's `session` block echoes `{name, phase, token, store_file}` — `phase`
is `create` on the first run and `continue` after, `token` is the bound native id.
A named session is **bound to one identity** — the variant-qualified harness id
(`claude-code:alternate`), because each [variant](#configuration) points its
harness at its own home directory and therefore keeps a disjoint session
namespace, so a token minted under one is meaningless under another. Reusing the
name on a different harness *or a sibling variant* is a loud error. It cannot
combine with `--resume`/`--fork`/`--all` or a batch, and is
supported only for harnesses that expose a session id headlessly (`session_capable`
in `oneharness list`: `claude-code`, `opencode`, `codex`, `cursor`, `qwen`) — for
the rest, `--session` is a usage error rather than a silent fresh start. Session
ids are format-dependent: with no explicit format oneharness selects the
harness's preferred session-bearing format (notably Qwen `stream-json`; Codex now
defaults to `--json` for every run). An explicit `--output-format` or config
`output_format` still wins only when that format can emit the id; pairing
`--session` with an incompatible format such as `text` is a usage error before
the harness runs, never a warning after a lost capture. Under
`--run-mode parallel` it is single-harness; under the default
[fallback](#fallback-mode-first-that-runs-wins) mode it is allowed on a
multi-harness chain and binds to the **anchor** — the candidate the stored record
already belongs to when it is still in the chain, else the first session-capable
one in priority order. The token is applied to the anchor's argv only, so no other
candidate is ever handed an id its identity cannot resolve. When the anchor falls
through (its quota is spent, or it can no longer resolve the token) the next
candidate does the turn *fresh* and the handle follows it: the store rebinds to
whoever ran, with a warning on stderr, because a native token cannot move between
identities. Continuity costs one conversation; the dispatch keeps going.

**Under `--control` the mechanism decides, not the output format.** A control
mechanism that *drives the turn* over its own protocol
([Turn control](#turn-control-interrupt-a-running-turn)) negotiates the prompt,
model, working directory and approvals on the wire and builds no argv at all, so
the harness's `--resume` mapping is never reached and the only way to continue
one conversation is the protocol's own resume request. One driven mechanism has
one — `codex-app-server`'s `thread/resume` — and `claude-control-request` needs
none, because it rides the harness's ordinary `-p` run whose `--resume` argv
carries the handle exactly as it does without `--control`. On the mechanisms
without one (`opencode-http`, `acp-cancel`, `crush-http`) a **create** still runs — a new
conversation is what was asked for — and says on stderr that this handle will not
continue; the next `--control --session <name>` turn on it is then a **loud usage
error** naming the mechanism, never a silent fresh start. Note the sharp edge
this closes for `opencode`, whose ordinary run *does* carry a session id: the
same name that continues fine without `--control` cannot be continued with it.

Records written before oneharness bound sessions to the variant-qualified id
(store `schema_version` `0.1`) name only the base harness, so which identity minted
their token is unrecoverable. Such a record starts a **fresh** session rather than
resuming a guessed identity — once, on the next run of that name.
This is the substrate a multi-turn driver (e.g. a simulated-user / skill-testing
framework) builds on: thread one handle, get faithful state, read `events` for what
the agent *did*.

### Turn control (interrupt a running turn)

A dispatched turn can run for many minutes. Without a control channel the only
way to redirect one that has gone the wrong way is to kill the dispatch — which
throws away the whole turn *and* its session. `--control` gives a supervisor a
lever that keeps the session:

```bash
# The dispatch. Opens <session-dir>/control/triage.sock for the run's lifetime.
oneharness run --harness claude-code --control --session triage \
  --prompt "Refactor the parser." &

# A SEPARATE process, whenever the supervisor decides to redirect it.
oneharness interrupt --session triage

# The turn aborted, the session survived: the next turn continues with full context.
oneharness run --harness claude-code --session triage --prompt "Stop there — do X instead."
```

Those last two steps are one operation with `--input`: the turn stops **and**
the message becomes the next turn, on the same live dispatch.

```bash
oneharness interrupt --session triage --input "Stop there — do X instead."
```

The answer says the message was delivered (see the frames below), and is given
only once it was: `redirected: true` means the message has been written as the
prompt of the turn that replaces the stopped one. *Atomic* here
means **committed with the abort, delivered at the turn boundary**: every one of
these protocols drops a message sent into a turn already in flight (Claude Code
silently discards a mid-turn `user` frame; codex and ACP refuse a second turn on
a busy thread; both HTTP servers queue against the turn they are still running),
so a supervisor doing this by hand has to stop, wait, and then send — and each of
those waits is a window where the turn is dead and the message is nobody's.
Instead the run takes ownership in the same request that aborts the turn: parked
before the abort goes out, handed back if the abort fails, and written by the run
itself the moment the turn ends. `interrupt` answers once the harness has taken
it — on codex, once the server acknowledged the new turn; on the HTTP servers,
once the session admitted it; on Claude Code and ACP, once the prompt frame is
written to the harness — so it answers later than a plain stop, and waits as long
as that takes rather than giving up on a message that may still land. If the stopped turn
ends before the message can be written, or the run exits first, the answer is a
refusal — `no_active_turn` or `not_running`, exit 1 — whose error says the
redirection was not delivered, and the run never writes it into any later turn;
the run's report records the same refusal. A message still unwritten after 60s is
taken back the same way. So the two answers a supervisor can read are "stopped,
and your message is now the next turn" and "your message was not delivered, and
is still yours" — never a third where it is lost or delivered twice. The redirected turn
runs on the same session in the same posture, working directory and model, and
the run's report covers both turns.

A redirection is spliced into another program's protocol frame, so it has to be a
message rather than bytes: `--input` is refused as a **usage error** (exit 2,
nothing sent) when it is blank, past the bound the refusal itself names, or
carrying characters that are not message text.

`interrupt` being a separate process is the whole point, and is why the channel
is a socket rather than a flag. The protocol is one newline-terminated JSON
request per connection, one response, connection closed:

<!-- Every frame below is reconciled against the type that encodes it by
     `the_readme_documents_the_control_protocol_frames_in_force` (crates/oneharness-e2e/tests/cli.rs),
     so this block cannot drift from `domain::control` unnoticed. -->
```jsonc
→ {"v":2,"verb":"interrupt"}
→ {"v":2,"verb":"interrupt","input":"<redirection>"}
← {"v":2,"ok":true,"mechanism":"<shape-id>"}
← {"v":2,"ok":true,"mechanism":"<shape-id>","redirected":true}
← {"v":2,"ok":false,"error":"<msg>","reason":"unsupported"|"no_active_turn"|"not_running"}
```

`interrupt` is the only verb; `v` is what leaves room to add one later (some
harnesses can also *steer* a turn without ending it, which is deliberately out of
scope). The optional fields above are omitted when absent, so a plain stop gains
no field a supervisor did not ask for — `v` is the only thing that changed about
it. And `v` itself is checked strictly in both directions, so an older
`oneharness interrupt` against a newer run (or the reverse) is told which side
speaks what rather than having a field it does not understand silently dropped. The three refusal reasons are distinct
because a supervisor reacts differently to each: `unsupported` is permanent for
the harness, `not_running` means the dispatch is gone, `no_active_turn` means the
run is alive but between turns. `interrupt` exits 0 when the request was served
and 1 when it was refused.

Requirements, all loud usage errors before anything spawns — a control lever that
silently is not there is worse than none:

- **`--session <NAME>` is required.** The socket is addressed by the caller-owned
  handle; oneharness never infers one, because a run nobody can name is a run
  nobody can interrupt. That handle is also a *conversation*, and a mechanism
  that drives the turn over its own protocol can only continue one by asking the
  protocol to — so **continuing a stored handle over a mechanism with no resume
  request is refused**, naming the mechanism. Creating one on such a mechanism
  still runs, and says on stderr that it will not continue. See
  [Session handle](#session-handle).
- **Exactly one live turn.** In `parallel` mode that means exactly one
  harness, which must declare a control mechanism (`control` in `oneharness
  list`). A fallback chain — the default mode — starts its candidates one at a
  time — it reaches candidate N+1 only because candidate N has finished — so it
  is already one turn and is accepted whatever its length, **whatever mechanisms
  its candidates use**. Candidates do *not* have to declare the same one, and one
  may declare none (`cursor`) as long as at least one other candidate does; a
  chain where no candidate declares one is refused like a single harness without
  one. A candidate without a mechanism that ends up serving **runs without turn
  control**, and the result says so: its own `stderr` carries the line
  ``oneharness: `<harness>` has no out-of-band turn control; this candidate ran
  without it`` (also printed on the run's stderr as the candidate starts). An
  interrupt that arrives while it serves finds nothing bound and is recorded as
  refused with `no_active_turn` in the run's existing `control` block. The other
  candidates keep their control. The report has no field for it, so the stderr
  line is the signal.
  The mechanism is **late-bound**: the socket address is the run's for its whole
  lifetime, and what sits behind it is whichever candidate is serving — bound as
  that candidate takes the turn, released when the turn ends, and re-bound by the
  next one if the chain falls through. So a chain may mix `claude-code`'s stdin
  frame, `codex`'s app-server and a **server-submitted** mechanism
  (`opencode-http`, `crush-http`) freely; falling through a pooled-server turn
  releases its lease before the next candidate leases anything, so there is never
  a second live turn.

  An interrupt is therefore answered by whatever is bound when it arrives, and
  the answer names *that* mechanism. In the window where nothing is bound —
  before the first candidate opens a turn, across a fall-through, after the last
  one ends — it is `no_active_turn`. That is deliberate: queuing the abort for
  whichever candidate binds next would land a supervisor's stop on a turn they
  never saw start, and reaching back to the candidate that just finished would
  write at a mechanism nobody is on. The run's `control.mechanism` reports the
  one that served (before any turn opens, the one the chain starts on).
- **Unix only** (the socket has no Windows equivalent in `std`). Checked last, so
  a request that is *also* wrong in a platform-independent way — an unsupported
  harness, mode, or output format — is refused with that reason instead, which is
  the one that survives changing machines. `--print-command` is exempt: it opens
  no socket and spawns nothing, and the argv it prints is the same everywhere.
- **No `--mode edit` on OpenCode's controlled turn.** OpenCode carries `edit`
  in its own config environment (`OPENCODE_CONFIG_CONTENT`), which belongs to the
  pooled `opencode serve` process a controlled turn is submitted to — not to the
  turn — so the mode cannot travel with it. It is refused before anything spawns
  rather than run under whatever policy that server already had. Use `--mode
  default` (deny and continue) or `--mode bypass`. Every other harness supports
  under `--control` whatever it supports without it, at the same policy.
- **No `--stream` on a server-submitted mechanism** (`opencode-http`,
  `crush-http`): those turns never spawn the harness CLI, so there is no stdout
  to publish line by line — and accepting the flag would silently select the
  ordinary run, whose interrupt does not reach the turn. The report still
  carries the whole event transcript as the result's `stdout`. On a chain this
  is refused if *any* candidate declares one: `--stream` is a promise about the
  run's stdout made before a candidate is chosen, and discovering mid-chain that
  the serving one cannot keep it is the silent downgrade the flag prevents.

The socket is created mode `0600` under a `0700` directory and removed when the
run exits. A dispatch killed with `SIGKILL` cannot run its cleanup, so a stale
socket file can survive; a client then gets `ECONNREFUSED` and reports
`not_running`, the same answer as a missing file. The run report gains a
`control` block recording the socket, the mechanism, and every request served, so
a consumer can tell an interrupted turn from one that simply ended.

**Without `--control` nothing changes**: no socket, no extra process, and a
byte-identical argv.

#### Approval modes under control

`--control` is a lever on a turn, not a policy. **For every harness that declares
a mechanism and every `--mode` that harness supports, a controlled run is under
exactly the policy the same mode gives without `--control`** — pinned cell by
cell as a unit assertion (`domain::control`'s `control_mode_parity`), which reads
both postures out of the real code rather than out of a second table.

That is an invariant with a history. `--control --mode bypass` once asked codex's
app-server for a `workspaceWrite` sandbox where `codex exec` under the same mode
asks for none at all, so the controlled run was *more* restricted than the
uncontrolled one — and on a host without unprivileged user namespaces every shell
call failed before running, so the turn did no work whatsoever.

It holds because the control path delivers the harness's **own** mapping wherever
one exists, rather than deriving a second policy for the protocol:

| Harness | How the mode reaches a controlled turn |
| --- | --- |
| Claude Code | Its control frame rides the ordinary `-p` run, so the mode's flags are the ordinary ones, byte for byte |
| Copilot | Its permission flags are top-level options that sit beside `--acp`, so the ACP launch carries the same `--allow-tool`/`--deny-tool`/`--mode` arguments `-p` gets |
| Goose | `GOOSE_MODE` is injected into the ACP child exactly as into an ordinary run — the control child *is* an ordinary job |
| OpenCode | The wire posture, for every mode the wire can carry. A mode whose only mapping is `OPENCODE_CONFIG_CONTENT` (its `edit`) is **a known gap**, refused as a usage error — see below |
| Codex | The app-server negotiates the sandbox per turn, so its `SandboxPolicy` is asserted equal to the sandbox `codex exec` selects for that mode |
| Crush | `crush run` cannot gate at all, so its `default` acts without asking — and a controlled turn declares the same `yolo` posture rather than gating what the CLI would not |

Where a harness answers permission requests on the wire, the answer is the
harness's own posture for that mode (`ModeSpec::posture`), not the
normalized spectrum's — which is what lets crush's ungated `default` be expressed
instead of refused.

**One known gap, named rather than hidden.** A mode delivered *only* through the
harness's own config environment cannot reach a turn submitted to a pooled
server. Handing that environment to the server was tried and reverted: it made
the approval mode a component of the pool key, and the controlled `--mode
default` turn it was meant to prove ended in `status=timeout` on OpenCode across
four consecutive CI cycles. So OpenCode's `edit` is a loud usage error under
`--control`, the grid carries the cell as
`known-gap:mode-env-not-delivered-to-a-pooled-server`, and `scripts/e2e-control.sh`
reports OpenCode's mode phase as a known gap instead of running it. A cell
dropped from the grid would read as coverage; a named one reads as the hole it
is. For every other harness that suite proves the delivered policy is *honored*,
by driving a controlled turn under the gating `--mode default` and requiring it
to end.

#### Control support matrix

Every entry is sourced from a real interrupt against the real CLI —
`scripts/explore-control.sh <id>` stands up each harness's control path, drives a
multi-step turn, interrupts it, and reports whether work actually *stopped*
(measured on the filesystem, because several harnesses report a normal
`end_turn` after a genuine cancellation). `LIVE` means an interrupt through
**oneharness** was proven end to end by `scripts/e2e-control.sh`; a mechanism
that is only probe-verified is **not** declared in the registry, so
`oneharness interrupt` can never report success on a path nobody exercised.

`--session` continues under `--control`? is the mechanism's own question, not the
harness's: a driven turn builds no argv, so a mechanism with no resume request
cannot reopen a conversation and a continue over it is refused
([Session handle](#session-handle)).

| Harness | `control` | Mechanism | Continues a `--session`? | Status |
| --- | --- | --- | --- | --- |
| Claude Code | `claude-control-request` | A `control_request` frame on the run's own stdin (`-p --input-format stream-json`) | ✓ (the ordinary `-p` run's `--resume` argv) | **LIVE** through oneharness |
| Codex | `codex-app-server` | `turn/interrupt {threadId,turnId}` over the dispatch's own connection to a pooled `codex app-server --listen` ([shared](#shared-codex-app-server)), or over its own stdio child under `app_server = "per-dispatch"` | ✓ `thread/resume` | **LIVE** through oneharness |
| Copilot | `acp-cancel` | The ACP `session/cancel` **notification** over `copilot --acp` | — (loud usage error) | **LIVE** through oneharness |
| Goose | `acp-cancel` | The same ACP `session/cancel` **notification** over `goose acp` | — (loud usage error) | **LIVE** through oneharness |
| OpenCode | `opencode-http` | `POST /api/session/{id}/interrupt` against a pooled `opencode serve` | — (loud usage error) | **LIVE** through oneharness |
| Crush | `crush-http` | `POST /v1/workspaces/{id}/agent/sessions/{sid}/cancel` against a pooled `crush server` | — (loud usage error) | **LIVE** through oneharness |
| Cursor | — | none | n/a | cursor-agent exposes no headless control surface |
| Qwen | — | none | n/a | qwen exposes no headless control surface |

Every declared mechanism carries a redirection, so `--input` is never refused for
being unsupported: each one delivers it through **the same frame or route that
opened the turn in the first place**, on a session that already exists (the
per-mechanism spelling is on `ControlShape` and its dialogue/HTTP route
functions, which are what actually send it). There is no mechanism that can abort
a turn but not open the next one, so there is no harness that has to emulate this
with a racy stop-then-send — and `scripts/e2e-control.sh` proves the redirected
work is really done, per harness, on the filesystem.

What differs between them is *when* the run knows the aborted turn is over, and
it is measured rather than assumed. Most announce it — Claude Code's `result`,
codex's `turn/completed`, ACP's prompt response, crush's `run_complete` — so the
redirection rides that. **Opencode announces nothing**: an aborted turn's event
stream simply stops, with no `session.idle`, so a run waiting for one waits out
its whole timeout. Its interrupt route is synchronous, so there the served
interrupt *is* the ending and the redirection goes out as soon as the abort
lands. Either way the message is the run's from the moment the interrupt is
accepted, and it is never submitted before the abort it rides has landed.

**Crush needs a provider its server can actually call.** It resolves one from the
ambient environment, and no single variable selects it, so a host carrying AWS
selectors and no `ANTHROPIC_API_KEY` falls through to Bedrock — where a role
without `bedrock:InvokeModelWithResponseStream` answers `403 Forbidden`, the
agent never runs a tool, and there is no work whose freeze could be measured.
That is an unusable *credential*, not an absent mechanism: with
`ANTHROPIC_API_KEY` present crush picks Anthropic even alongside an `AWS_PROFILE`,
and the cancel route then freezes the turn. `oh_control_enforce crush` is what
holds that proof.

**Copilot's phase asks copilot, not the environment.** `copilot login` stores its
token in the OS credential store, so a host with no `GH_TOKEN`/`GITHUB_TOKEN`
runs copilot perfectly well — and a token check retires the phase on exactly such
a host, which is how copilot's control path came to ship with no live alarm at
all. The gate is a zero-turn ACP `session/new` (`oh_copilot_login_ready`): a
session that opens is a usable login, `Authentication required` is not, and
neither spends AI credits. Copilot also blocks until the client answers
`session/request_permission`, so the step files the freeze assertion counts exist
only because oneharness answered it — the permission path is proven by the same
run rather than assumed.

A declared mechanism means oneharness **drives the turn** over that protocol
rather than through the harness's ordinary headless run: it spawns
`codex app-server` / `copilot --acp` / `goose acp` as the run's own child,
negotiates the thread or session, sends the prompt, and holds that same stdin
open so the interrupt reaches the live turn. Model, working directory, sandbox
and approvals are negotiated on the wire, so they leave the argv entirely —
which is also why Copilot and Goose can take `--session` under `--control` even
though none of their ordinary output formats carries a session id. That handle
**names the channel**; whether it also *continues a conversation* is the
mechanism's own question, answered in the table above and enforced before
anything spawns.

**OpenCode and Crush turns are submitted to their servers, not to their CLIs.**
This is the third execution model, and the only one their interrupt reaches.
Interrupting an ordinary `opencode run` was REFUTED both ways it can be pointed
at a server: `run --port <n>` binds nothing (the port never appears in `ss
-ltn`), and `run --attach http://…` leaves the attached server's
`/api/session/active` **empty while the run is creating files** — so the
interrupt answers `2xx` while the work continues (measured: 3 → 9 step files in
the 15s after a "successful" interrupt). Crush's `run` has no attach flag at
all. So under `--control` oneharness never spawns either CLI: it leases the
harness's server from the pool, creates a session on it, follows its event
stream, and answers what the server blocks on. The recorded `command` is
therefore the *server's* launch argv, and the run's `stdout` is the event
transcript oneharness actually saw.

Four things that path has to get right, each learned from a run that got it
wrong:

- **Both servers block on a permission decision**, exactly as ACP does. Crush
  emits `permission_request` and waits; opencode emits `permission.*`. A
  permissive run tells crush once (`permissions/mode` set to `yolo` from crush
  v0.100; `permissions/skip` on the earlier releases that serve no `mode`
  route) and answers opencode's per request (`…/permission/{id}/reply`).
  Without an answer the agent never runs a single tool.
- **Opencode announces `session.idle` before the prompt is admitted**, not only
  after the turn ends — and its `/wait` route returns immediately in the same
  window. A driver that treats either as the end of the turn finishes every run
  in under a second having done nothing. The end of the turn is idle *after*
  `session.next.prompt.admitted`.
- **The working directory is per turn on both** (opencode's
  `location.directory`, crush's workspace `path`), which is what lets one server
  be shared across dispatches in different projects without the cwd widening the
  pool key.
- **Opencode's model is per turn too, and the session is the only place it takes
  one.** `POST /api/session` accepts `{"providerID": …, "id": …}` (both required
  by the server's own `/doc` schema), and the session it answers with runs its
  steps on exactly that. The server's config is NOT that place: `opencode serve`
  loads a `model` from `OPENCODE_CONFIG_CONTENT` and echoes it back on `/config`
  while creating sessions on its own choice regardless (measured against 1.18.5).
  A session opened without a model therefore runs on whatever the server picked —
  live that was `wandb/nvidia/NVIDIA-Nemotron-3.5-Lightning-30B-A3B` on one host
  and `ling-3.0-tiny-free` in CI, both answering `Provider request failed with
  HTTP 401`. Only the first `/` splits the id: opencode's own model ids contain
  slashes, so a `--model` naming no provider is refused rather than guessed at.
- **Crush's routes are not where they look.** A session is created on the
  *workspace* (`POST /v1/workspaces/{id}/sessions`; `/agent/sessions` answers a
  bare `404 page not found`) and the prompt goes to `POST
  /v1/workspaces/{id}/agent` with the session in the **body**
  (`/agent/sessions/{sid}` is GET-only and answers `405`), returning `202` with
  the turn running in the background.

**Goose takes its provider and model from the environment, in ACP too.**
`goose acp` resolves `GOOSE_PROVIDER` / `GOOSE_MODEL` (plus the matching
provider key) exactly as an ordinary `goose run` does, and neither travels on
the argv or the wire — so with none set, `session/new` fails `-32603 Internal
error: Failed to resolve provider` and the run never reaches a turn to
interrupt. `scripts/e2e-control.sh` exports them for the goose phase like
`e2e-goose.sh` does.

Notes worth keeping, all from the probe rather than documentation:

- Claude Code **silently drops** a plain user message written mid-turn, so the
  `control_request` frame is the only mechanism that works.
- The ACP client **must answer `session/request_permission`** — goose and copilot
  block indefinitely and never begin work otherwise, which is easy to mistake for
  a slow or broken harness — and cancel must be sent as a **notification** (with
  an `id`, goose answers `-32601 Method not found`).
- **Opencode does not honor `Connection: close`** on every route — it answers in
  full and leaves the socket open. A client that reads until EOF therefore times
  out on an answer that already arrived, and reports the server as unreachable:
  `--control` failed readiness against a server that was up and answering `200`.
  The answer ends where its own framing says it does (the terminating chunk, or
  `Content-Length` bytes), and only a server that framed it neither way is read
  to EOF.
- Crush's `client_id` is a self-assigned UUID that travels in the request **body**
  when creating a workspace but as a **query parameter** on every other route; a
  mismatch yields a bare `{"message":"invalid client_id"}`. Its prompt POST
  returns `202` immediately, so control is fire-and-forget against the event
  stream rather than request-scoped, and its server answers
  `Transfer-Encoding: chunked` (an HTTP client that skips de-chunking reports a
  JSON decode error where the harness in fact answered correctly).
- Codex must **not** be driven through `codex app-server daemon`: it requires a
  managed standalone install this project does not use and self-updates from a
  fixed path, which conflicts with pinning an exact version.
- Codex answers `turn/start` **immediately** with the new turn's id and
  `status: "inProgress"`. That response is the acknowledgement, not the end of
  the turn — reading it as terminal ends every controlled run in under half a
  second, before the agent does anything. `turn/completed` is the end.

#### Shared Codex app-server

A `--control` Codex dispatch runs its turn on a **pooled `codex app-server`**,
shared by every concurrent dispatch with the same pool key, rather than on a
child of its own. It is the default on every platform where a dispatch reaches
the app-server — today Linux and macOS: `--control` is refused on Windows, so no
Windows dispatch reaches one yet. `app_server = "per-dispatch"` under
`[harness.codex]` or a `[harness.codex.variant.<name>]` keeps the old
per-dispatch stdio child exactly as before; `oneharness config` shows the
resolved value. The `usage` probe is always a child of its own.

**The server.** oneharness starts its own `codex app-server --listen unix://PATH`
— never Codex's `daemon` or `proxy` (one daemon per Codex home ignores process
arguments, auto-updates under the pool, and lives outside any lease), and never a
TCP port any local user could reach. `PATH` sits in a directory only you can
enter (mode 0700) under the pool's state (`$XDG_STATE_HOME/oneharness/servers/`,
`%LOCALAPPDATA%` on Windows); Codex binds a path longer than `sun_path` as a
symlink to a short target under `/tmp/codex-daemon-<uid>/`, which oneharness
follows. Each dispatch speaks WebSocket JSON-RPC over its own connection, sends
everything thread-level — `cwd`, model, approval policy, sandbox, its prompt — in
its own `thread/start`, `thread/resume` and `turn/start`, and reads only frames
naming its own thread (`thread/status/changed` is broadcast to every
connection). A run's report names the server in `control.app_server`
(`{pid, pool_key}`) and its result's `command` is the server's launch argv.

**The pool key** is everything fixed when the server starts: the Codex
executable's resolved path and its `--version` output, a digest of the server's
launch environment, every process-level argument (the `-c` settings above —
plugins, apps, analytics and the shared model catalog — and the config `args`),
and the resolved `plugins`. Dispatches differing only in thread-level settings,
in `skip_git_repo_check` (an `exec`-only flag), or in a variable outside the
server's environment, share one server.

**The server's environment is scrubbed**, because a server's own environment
reaches every thread's commands, whichever dispatch they belong to. It is
launched with only the platform's base variables (Unix: `PATH`, `HOME`, `USER`,
`LOGNAME`, `SHELL`, `LANG`, `LC_*`, `TMPDIR`, `TERM`; Windows: `SystemRoot`,
`USERPROFILE`, `APPDATA`, `LOCALAPPDATA`, `TEMP`, `TMP`, `PATH`, `PATHEXT`,
`ComSpec`), the variables Codex reads for itself (`CODEX_SERVER_ENV`:
`CODEX_HOME`, every `CODEX_*`, `OPENAI_API_KEY`, `OPENAI_BASE_URL`, `HTTPS_PROXY`,
`HTTP_PROXY`, `ALL_PROXY`, `NO_PROXY` and their lower-case spellings,
`SSL_CERT_FILE`, `SSL_CERT_DIR`) as the launching dispatch's variant environment
resolves them, and its marker `ONEHARNESS_APP_SERVER_MARKER`. A `--mock-harness`
dispatch's server also keeps the mock marker `ONEHARNESS_INTERNAL_MOCK_HARNESS`,
so it starts as the mock harness and never shares a pool entry with a real
Codex server.

**A dispatch's own environment reaches its own commands** through its thread:
`thread/start` and `thread/resume` carry `config.shell_environment_policy` with
`set` holding every variable of the dispatch's environment the server lacks or
holds differently, plus a fresh `ONEHARNESS_DISPATCH_MARKER`, and `exclude`
naming every server variable the dispatch lacks or removes with `unset_env` — so
a thread's commands see exactly its dispatch's environment, never another's.

**Lifecycle.** Each dispatch holds a lease; the server starts with the first and
stops once the last has ended and the linger (60 s) has passed. Whenever a lease
ends — its dispatch finishing, or its holder found dead — the pool stops every
process carrying that dispatch's marker (a dead holder's live turn is
interrupted first) and releases its thread with **`thread/unsubscribe`**
(`ThreadUnsubscribeParams { threadId }` in openai/codex's app-server v2
protocol, `codex-rs/app-server-protocol`), because Codex keeps a finished thread
loaded. The release takes effect after Codex's `thread_unload_delay_secs`:
`thread/unsubscribe` answers `unsubscribed`, and once the thread has had no
subscriber and no activity for that delay the server sends
`thread/status/changed` → `notLoaded` and `thread/closed` — 60 s by default on
codex-cli 0.159.2, 30 minutes (1800 s) on codex-cli 0.163.0, so a server there
holds every thread released in the last 30 minutes. A connection that closes
releases its threads the same way, so a dispatch killed before its first turn
leaves its thread loaded only for that window. A pool-owned sweeper beside
the server finds a dead holder within 2 s (`DEAD_LEASE_SWEEP_INTERVAL`) even with
no other dispatch alive, and stops its commands within 5 s of that
(`DEAD_LEASE_STOP_DEADLINE`). Stopping the server reaps every lease's marked
commands, then stops every process carrying its marker within 10 s
(`SERVER_STOP_DEADLINE`) — the npm launcher and the native server it starts
alike. An interrupt is answered from oneharness's own record of the thread's
turn (`no_active_turn` sends nothing; the server answers an interrupt for an
ended turn with nothing at all) and waits at most 5 s for the server
(`INTERRUPT_REPLY_DEADLINE`).

**`app_server_lost`.** If the shared server crashes or restarts under a live turn
— the connection closes, or refuses a write, while the turn has started and not
completed — the result is `failure_kind: "app_server_lost"`: not a turn failure,
and retryable, so a fallback chain moves to its next candidate
(`"app-server-lost"`) and history records it (schema 1.10).

**What sharing buys** a dispatch that finds its server already running, measured
on codex-cli 0.159.2 (Linux):

- **Time** — a fresh server reached a ready thread in 0.66–0.74 s, a warm one in
  0.21–0.29 s, about 0.4 s saved per dispatch; the model's first token came at
  about 4.25 s either way (`spike-shared-app-server`).
- **Network** — a fresh dispatch received 785,907 B, a second dispatch on the
  warm server 669,279 B: up to about 0.6 MB of per-process startup saved per
  dispatch, while each `thread/start` still costs about 0.63 MB either way
  (`spike-shared-app-server`).
- **Memory** — one server holding one thread was 347,783,168 B resident (the
  `codex` launcher and its native server); a second thread on it added
  41,000,960 B, where a second server would cost the whole first figure again
  ([`scripts/measure-app-server-sharing.sh`](scripts/measure-app-server-sharing.sh),
  one run in [`live/control/evidence/app-server-sharing.json`](live/control/evidence/app-server-sharing.json)).
  Under reuse the server's memory is budgeted: after five sequential leases —
  each a thread started, given one `thread/shellCommand` of `true`, resumed once,
  held 1 s and released, with no model call and no `turn/start` (the shell
  command is there because codex-cli writes a thread's rollout only after a
  turn and refuses to resume a thread without one; a dispatch itself never sends
  `thread/shellCommand`; its server is launched with a 1 s
  `thread_unload_delay_secs` so each released thread is unloaded before the
  reading) — on codex-cli 0.163.0 it held 1.027x what it held after the first
  ([`live/control/evidence/app-server-reuse.md`](live/control/evidence/app-server-reuse.md);
  `codex-shared-server-rss-growth`, at most 1.5x).

### Fallback mode (first that runs wins)

By default `run` runs the selected harnesses in **priority order** and stops at
the **first harness that actually runs the task** — falling through only the
candidates that *cannot run at all*. This is graceful degradation across a set
of harnesses a repo declares it supports: list a few, and whichever one a given
contributor (or CI runner) has installed and authenticated is the one that runs.
`--run-mode parallel` (or `run_mode = "parallel"` in config /
`ONEHARNESS_RUN_MODE=parallel`) is the opt-in that instead drives every
selected harness at once and reports them all; `--run-mode fallback` names the
default explicitly.

```console
# Try claude-code first; if it isn't set up, fall through to codex, then opencode.
oneharness run --harness claude-code,codex,opencode \
  --prompt "Explain the failing test" --compact | jq '.fallback, .results[].status'
```

**What falls through vs. what stops.** The distinction is deliberate: a *setup*
problem tries the next harness; a *real run* — success or failure — stops the
chain, so a long, genuine run can never be mistaken for "try the next one".

| Outcome | Fallback? |
| --- | --- |
| Did the task's work (a tool call, or billed tokens/cost) | ⛔ stop — it ran, whatever its record says |
| Not installed (`skipped`) | ✅ fall through — `not-installed` |
| Installed, but the variant's [`env_from`](#configuration) home directory is absent (`skipped`, `auth`) | ✅ fall through — `auth` |
| Resolved but unspawnable (`spawn-error`) | ✅ fall through — `spawn-error` |
| Ran, exited zero or non-zero, classified `auth`, no work done | ✅ fall through — `auth` |
| Ran, exited zero or non-zero, classified `quota` (no credit), no work done | ✅ fall through — `quota` |
| Ran, exited zero or non-zero, classified `rate_limit`, no work done | ✅ fall through — `rate-limit` |
| Codex reported `server_overloaded`, no work done, and same-identity retries were exhausted | ✅ fall through — `server-overloaded` |
| A pooled Codex dispatch's shared app-server went away under its live turn, classified `app_server_lost`, no work done | ✅ fall through — `app-server-lost` |
| The run attaches images and this harness has no image input, classified `unsupported_input` before it starts | ✅ fall through — `unsupported-input` |
| Refused a resume it cannot resolve, classified `session_not_found`, no work done | ✅ fall through — `session-not-found` |
| Refused the directory it was pointed at, classified `untrusted_directory`, no work done | ✅ fall through — `untrusted-directory` |
| Refused the input as too large, classified `input_too_large`, no work done | ✅ fall through — `input-too-large` |
| Reported it would run under a model other than the requested one, refused before the turn started as `model_mismatch`, no work done | ✅ fall through — `model-mismatch` |
| Refused the model for the account it is signed in with — Codex's `400 invalid_request_error` "The '<model>' model is not supported when using Codex with a ChatGPT account." — classified `model_not_found`, no work done | ✅ fall through — `model-not-found` |
| Ran and succeeded (`ok`) | ⛔ stop — this is the answer |
| Ran and failed the task (`nonzero`, incl. any other `model_not_found`) | ⛔ stop¹ |
| Timed out (`timeout`) — a slow but genuine run | ⛔ stop |
| Never produced a schema-conforming answer (`--schema`) | ⛔ stop (the harness ran) |

¹ **Exception — a model list.** When the run is fanning out over several models
(repeated `--model` / config `models`; see [Multiple models](#multiple-models-fan-out-over-the-model-axis)),
a per-model rejection means "try the next model", so `model_not_found` (fall
through — `model-not-found`) *does* fall through. With a single model it still
stops the chain, as above — an unknown model is a configuration mistake the user
should see rather than one oneharness silently routes around. A model the
harness's *account* may not use is the one single-model exception (the row
above): the refusal is the identity's, not the configuration's, so the next
harness or account can still run the task. It is matched on the refusal's stable
parts — status `400`, `invalid_request_error`, and the "not supported when using
Codex with" wording — never on the model it names; any other `400` stops the
chain as before. That refusal hands on from a clean exit too, since Codex can
exit 0 after a refused turn; any other `model_not_found` is read off a non-zero
exit only, as before.

> **Behavior change.** A `rate_limit` used to fall through only under a model
> list, and to stop the chain otherwise. It now falls through on any chain, with
> reason `rate-limit`. A rate limit is a property of whoever is being billed, not
> of the model: one rate-limited identity ended a dispatch that four further
> identities could have served. It also falls through from a clean exit, as
> `auth` and `quota` do: a harness that reports the provider's `429` in its
> terminal record and exits 0 has still been refused, and stopping there left a
> chain on an identity whose neighbour had quota. The zero-work rule below is
> unchanged and still bounds it — a `429` that spent tokens describes a run,
> and still stops.

**An unresolvable resume falls through too.** A native session token lives in one
identity's session store — each `claude-code` variant points the CLI at its own
`CLAUDE_CONFIG_DIR`, so their namespaces are disjoint — and a harness handed a
token it has never seen refuses in about a second with no output and no usage
(`No conversation found with session ID …`, `no rollout found for thread id …`,
`Session not found`, `No saved session found with title …`). That is a
provisioning miss, not a task failure: the task is untouched and the next
candidate can still do it, so it classifies as `session_not_found` and falls
through. Left unclassified it read as a real failure and stopped the chain at the
one identity that could never serve it.

A **subscription/usage-limit** rejection classifies as `quota` and falls through
whichever way its CLI reports it: Claude Code's session or weekly limit, and
Codex's usage limit — the latter arriving as a `turn.failed` event on stdout
after the turn started, so it falls through on a clean exit too. A turn driven
under [`--control`](#turn-control-interrupt-a-running-turn) is read as well,
where the same refusal arrives over the `codex app-server` protocol instead: an
`error` notification and a `turn/completed` frame reporting `status: "failed"`,
both carrying `codexErrorInfo: "usageLimitExceeded"`. Only the limit does; an
ordinary failed turn is a real run and stops the chain, whichever transport it
came over.

That holds however the harness dresses the rejection up. Claude Code reports a
session limit in a terminal record that may say `subtype: "success"` with no
`is_error`, declaring the failure through `terminal_reason: "api_error"` and an
`api_error_status` of `429` instead — and the limit message still wins over that
embedded `429`, so the rejection reads as `quota` (fall through) rather than the
transient `rate_limit` (stop).

It also holds however the harness **words** the rejection, because the wording is
not what the classification rests on. A record declaring `api_error_status: 429`
whose own accounting shows it did nothing reads as `quota` whatever prose it
carries: a `429` is the provider saying *this identity may not run right now*,
which is exactly the condition the next candidate can serve, and a rejection that
did no work has nothing to lose by trying it. The limit phrases (`hit your
<session|weekly|…> limit`, `usage limit reached`) remain a fast path for the
surfaces with no record to read — a bare limit line on stderr, or a limit
reported without a status code. Only `429` gets this treatment: a zero-work `500`
is a provider fault the next candidate would hit too, and `401`/`403` already
have their own `auth` fall-through.

> **Behavior change.** A zero-work `429` *without* a recognized limit message
> used to stay a plain `rate_limit` and stop the chain. It now reads as `quota`
> and falls through. The two failure modes are not symmetric: an unrecognized
> phrase kills the run outright, while reading a transient `429` as quota merely
> hands the task to the next candidate — which is what the chain is configured
> for. A `429` that spent tokens is unaffected and still stops (below).

**A limit — or a `429` — only falls through when the run did no work.** `quota`
means the candidate could not run the task *at all*, so the discriminator is the
harness's own accounting, not the error text: a record reporting any non-zero
invocation token count, tool/delegation activity, or current-turn cost describes
work, and falling through it would burn the next candidate's quota re-running it.
Claude can report historical session dollars and `modelUsage` on a refused resume:
a recognized subscription refusal with complete explicit-zero invocation tokens
and a zero-usage assistant frame or zero per-result delta can exclude those
historical totals from work evidence, while retaining them in reported billing.
Positive assistant usage, tool/delegation activity, or a positive delta vetoes
handoff. Missing, malformed, truncated or inconsistent cost-bearing evidence stays
conservative. So the same limit message with tokens spent is an ordinary run — with the embedded `429` it lands as `rate_limit`, without one it
stays unclassified, and either way the chain stops. A limit with **no** accounting
at all (a bare `You've hit your session limit` line on stderr) still falls
through: absent accounting is not evidence of work.

> **Behavior change.** A Claude session/weekly limit that arrived *mid-run* used
> to fall through as `quota`. It now stops the chain. Only zero-work rejections
> fall through. This affects the limit signature specifically — the generic
> `insufficient_quota` / `credit balance` vocabulary means the account is out of
> money rather than out of session, and is unchanged.

> **Behavior change.** That zero-work discriminator is now applied to *every*
> fall-through reason, not just the Claude limit signature: any candidate whose
> result shows a tool call or billed usage stops the chain. A generic `auth`
> classification scanned out of a transcript, or a Codex `turn.failed` usage
> limit, no longer falls through once the candidate has done work. Rejections
> that did no work — the overwhelming majority, and the ones a fallback chain
> exists for — are unaffected.

The report gains a `fallback` block, `{ "ran", "fell_through": [{ "harness",
"reason", "detail" }], "stopped_without_work" }`: `ran` is the harness that
executed (or `null` when every
candidate failed to start), and `results` holds only the harnesses **attempted**
— the fallen-through ones in priority order, then the one that ran. Priority
order is the `--harness` / config `harnesses` order (registry order under
`--all`). Each fallen-through entry's `detail` is that candidate's own account of
why it could not run — the provider's machine-readable refusal verbatim when it
named one, else the result's `error` text, and `null` when it said nothing — so a
supervisor reading only this block never has to re-derive the cause from stdout.
`stopped_without_work` is the other half of that: `true` when the candidate the
chain stopped at failed with nothing classified *and* nothing to show it did any
of the task (its result's [`work`](#the-result-envelope-vs-the-normalized-signals) read `"none"`). The chain still
stops there — re-running a task that may genuinely have failed for free would
burn the next identity's quota on the same failure — but a reader is told which
kind of stop it was, instead of seeing untried candidates and no reason. Under
`--print-command` nothing executes, so the block is `null` and
every candidate's command is printed in priority order.

**The command must be valid for the whole set.** Every listed harness is
validated up front, so a flag no candidate could honor (an approval `--mode` a
listed harness can't express, an unsupported `--mock-rules` action, …) is a loud
usage error **before anything spawns** — even for a harness that is never
reached. This keeps people and agents writing commands that work for every
harness the fallback config supports, not just the one that happens to run.

A chain is single-outcome by nature, so over **two or more candidates** it
refuses a [batch](#batch-runs-same-prefix-prompt-caching) run and the low-level
`--resume` / `--fork` continuations (each pins one specific harness's native id)
as loud usage errors — the diagnostic says whether the mode was the default or
`--run-mode fallback`, and names `--run-mode parallel` and selecting one harness
as the ways out. A chain of **exactly one** candidate has nothing to fall through
to, so it carries both shapes as the single-harness run they are (its report's
`fallback` block is `null`, since no chain ran): a bare
`run --harness claude-code --resume <id>` or `--prompt a --prompt b` keeps
working under the default. The higher-level [`--session`](#session-handle) handle
**is** allowed on any chain: it binds to the anchor (the first session-capable
harness in the chain), so a named conversation degrades gracefully across the
same priority set. The exit code follows the one [exit-code rule](#exit-codes)
whatever the chain carries.

**Work evidence decides, so streaming changes nothing.** Before any of the
reasons above are consulted, a candidate whose result carries **evidence it did
the task's work** — a recorded tool call, or usage accounting with a non-zero
token count or dollar cost — is treated as having run, whatever its terminal
record then said. This is the "work done, not error text" rule the Claude
session-limit classifier already applied, lifted to the whole verdict so it also
covers the surfaces with no accounting of their own (a generic `401` scanned out
of a transcript, Codex's `turn.failed` usage limit). Falling through a candidate
that worked would burn the next one's quota re-running what already happened. A
rejection that did *no* work — the zero-token 429, bad credentials, a missing
binary — still falls through exactly as before.

**Streaming a fallback chain.** [`--stream`](#streaming-events) is allowed — over
harnesses and over [models](#multiple-models-fan-out-over-the-model-axis) alike —
and is how a supervising process watches a long turn while keeping the chain that
survives a 429. The candidates run one at a time, so nothing interleaves, and the
verdict comes from the same rule over the same normalized result — **a streamed
chain and a buffered chain always select the same candidate**, which the suite
pins end to end across zero-work rejections, a missing binary, a candidate that
worked before being rejected, a real task failure, and a timeout. Publishing is
safe under that rule because a candidate that publishes an event has a tool event
in its result, which is work evidence, so it cannot then be discarded; a candidate
that *does* fall through has published nothing a consumer could act on. Its whole
transcript is still in `results` — withheld from the live stream, not discarded.

```console
# Watch the turn while keeping the fallback chain (the default mode):
oneharness run --harness claude-code,codex --prompt "Fix the failing test" --stream
```

### Multiple models (fan out over the model axis)

By default a run uses one model per harness — a single `--model` (or config
`model`, overridable per harness with `[harness.<id>].model`). Pass `--model` **more
than once** (or set config `models = [...]` / `ONEHARNESS_MODELS`) and `run` fans
out over the **model axis**, and it composes with the two run modes exactly as you
would expect:

- **`fallback` (the default) — the (harness, model) priority chain.** The
  cross-product is the fallback order (harness-major, model-minor); the run stops
  at the first pair that actually runs. Here a **per-model rejection falls
  through**: an unavailable model (`model_not_found` → `model-not-found`) or an
  over-limit one (`rate_limit` → `rate-limit`) tries the next model, exactly as a
  missing harness tries the next harness — graceful degradation across models.
  (With a single model those still stop the chain — see the
  [fallback table](#fallback-mode-first-that-runs-wins).)

  ```console
  # Prefer opus; if it's unavailable or rate-limited, fall through to sonnet:
  oneharness run --harness claude-code --model opus --model sonnet \
    --prompt "Explain this diff" --compact | jq '.fallback'
  ```

- **`--run-mode parallel` — the harness × model cross-product.** Every selected
  harness runs once per model, all concurrently, and `results` holds one entry per
  `(harness, model)` pair (harness-major, then model-minor). One harness × three
  models is three runs; `--all` × two models is every harness twice.

  ```console
  # Compare two models across two harnesses — 4 runs in parallel:
  oneharness run --run-mode parallel --harness claude-code,codex --model opus --model sonnet \
    --prompt "Explain this diff" --compact | jq '.results[] | {harness, model, status}'
  ```

Each result carries its own `model` (the value put on the harness's model flag,
also visible in `command`), and the report gains a `models` list — the presence of
which is the signal a consumer keys on to read each result's `model`. The top-level
`model` is the first of the list. A one-element list is **not** a fan-out (it
behaves like a single `--model`). Because a fan-out multiplies the run into several
units, more than one model is a loud usage error with a [batch](#batch-runs-same-prefix-prompt-caching)
(its cache prefix is per harness/model) and with the single-unit continuations
`--resume` / `--fork` / `--session`. [`--stream`](#streaming-events) is refused
only in `parallel` mode, where the fan-out really is several concurrent results
whose event streams would interleave; under the default `fallback` mode the
pairs are a priority chain with one outcome, so the chain streams like a harness
chain does.

### Batch runs (same-prefix prompt caching)

A common workload is **many prompts that share a prefix** — the same `--system`
context (a spec, a big reference doc, few-shot examples) with a different question
each time. Pass more than one prompt and `run` switches to a **batch**: it drives
**one** harness over each prompt and returns one report with a result per prompt
(in order), each tagged with its own `prompt`. The top-level report gains a
`batch` block (`{ "strategy", "prompt_count", "forked" }`); `results[].prompt` is
authoritative, and the top-level `prompt` repeats the first for back-compat.

```console
# 3 questions over one shared context, warming it once then forking:
oneharness run --harness claude-code --system "$(cat reference.md)" \
  --prompt "Summarize section 2" \
  --prompt "List the open questions" \
  --prompt "What changed since v1?" \
  --batch-strategy min-tokens --compact | jq '.batch, .results[].usage'
```

Two strategies:

- **`speed`** — **the default** — fire all prompts at once for minimum wall-clock.
  Every call is independent; this optimizes latency, not tokens. It is the default
  precisely because the token-saving alternative only helps one harness today (see
  the support matrix below) and never *hurts* — `speed` is the safe choice for any
  harness.
- **`min-tokens`** — minimize redundant token spend on the shared prefix. On a
  harness whose fork **reuses the cache** (today Claude Code only; see the matrix
  below) it runs the first prompt as a warm-up that establishes a session carrying
  the shared `--system`, then **forks that session** for the remaining prompts, so
  each fanned-out call *reuses* the warmed cached prefix instead of re-sending it.
  The report sets `batch.forked: true`, and the fanned-out results report
  `usage.cache_read_tokens > 0` with a lower `cache_write_tokens` than the warm-up.
  oneharness never claims a saving it can't measure — read the counts. On every
  other harness `min-tokens` falls back to order-only (no saving) with a stderr
  warning, so it is never worse than `speed`.

Why fork rather than just repeating `--system`: provider prompt caching keys on
the harness's byte-exact request prefix, but these CLIs inject per-invocation
content (Claude Code, for instance, re-creates a user-supplied
`--append-system-prompt` on every separate `claude -p` process — only its *own*
global prefix gets cross-process cache reads). So a static `--system` repeated
across processes is **not** reused; the reliable cross-call reuse is a warmed
**session**, which is exactly what `--fork` branches from (see
[`--fork`](#usage)). `min-tokens` operationalizes that.

**Support matrix — where `min-tokens` reduces tokens.** The saving needs a
*cache-reusing fork* (`fork_reuses_cache` in `oneharness list`), which today is
**Claude Code only**:

| harness | token reduction | status |
| --- | --- | --- |
| **claude-code** | yes — warm-then-fork, cache reuse | ✅ **confirmed** (live-proven by `oh_batch_fork_enforce`; the underlying provider caching is itself best-effort — see *Caveats*) |
| opencode | no — its `--fork` re-sends the prefix cold (forking would *raise* tokens), so oneharness keeps it order-only | ⚠️ **known not to help** (measured live) |
| codex, goose, qwen, crush, copilot, cursor | no — no cache-reusing fork, and no cache-count reporting to even measure one | ⛔ **order-only** (no saving) |

So exactly one harness is confirmed to save tokens; every other harness runs
`min-tokens` as a plain scheduler (results are correct, just no token reduction)
and oneharness prints a stderr warning rather than implying a saving. Two findings
shape this (both measured live, not assumed):

- **A static `--system` is not reused across separate harness processes.** Even on
  Claude Code (a *native* `--system` harness) a repeated `--append-system-prompt`
  is re-created on every `claude -p` — only the harness's *own* global prefix gets
  cross-process cache reads. The other five non-Goose harnesses merely *prepend*
  `--system` (no cacheable breakpoint), and the six non-fork harnesses report no
  cache counts at all (so a saving couldn't even be observed). So a system-prompt
  approach saves nothing on them.
- **Only a *cache-reusing* fork helps.** Claude Code's `--fork-session` branches
  from the warmed session and reuses its cached prefix (the fan-out reads it and
  writes little). OpenCode's `--fork` instead re-sends the branched conversation
  cold (the fan-out reads no cache and re-writes the whole prefix — so forking it
  would *raise* tokens), so oneharness leaves OpenCode's `min-tokens` order-only.

On every order-only harness `min-tokens` just orders the calls, and oneharness
says so on stderr rather than implying a saving.

**Caveats.** A batch is **single-harness** by nature (a session/cache prefix is
per harness/model/tools) — selecting more than one harness (or `--all`), or
combining with `--resume`/`--fork`, is a usage error. The token saving needs a
harness with a **cache-reusing fork** (`fork_reuses_cache` in `oneharness list` —
today Claude Code only); on any other harness `min-tokens` only *orders* the calls
(no reuse) and oneharness says so on stderr. Note that where it does fork, this
changes the fan-out's semantics: because the fan-out branches from the warm-up's
turn, the later prompts share the first prompt's context (the fork model — "one
initial prompt seeds independent follow-ups"), rather than being fully independent
questions. Caching itself is best-effort and provider-side (a ~5-min TTL refreshed
on hit, a minimum prefix length, a byte-identical prefix), so the reuse only lands
when the warmed session's prefix clears the minimum and the fan-out runs within
its TTL. Use `speed` when you want N strictly-independent answers with no shared
context.

### Long sessions: compaction, a lean tool set, images and per-call usage

A caller that keeps one session across many turns — a supervisor checking a
print every two minutes for hours — pays at every model call for everything
the session has loaded, the harness's own general-purpose system prompt
included. Six settings, stated once and translated for whichever harness runs,
keep that cost bounded:

| Setting | Config / env / flag | What it does |
|---|---|---|
| `auto_compact_tokens` | `auto_compact_tokens = N` / `ONEHARNESS_AUTO_COMPACT_TOKENS` / `--auto-compact-tokens N` | The harness compacts the session's context once it reaches N tokens (a positive integer). |
| `tool_set` | `tool_set = ["shell", "read"]` / `ONEHARNESS_TOOL_SET=shell,read` / `--tool-set shell,read` | A turn loads only these built-in tool classes (`shell` runs commands, `read` reads files); every other built-in tool is not loaded. |
| `load_skills` | `load_skills = false` / `ONEHARNESS_LOAD_SKILLS` / `--no-skills` | `false` loads no skills list. |
| `load_mcp` | `load_mcp = false` / `ONEHARNESS_LOAD_MCP` / `--no-mcp` | `false` loads no MCP server or MCP tool. |
| `images` | `--image PATH` (repeatable; `RunRequest::images`) | Each file reaches the model as an image, not as a path it must open, labelled with the path it was named by and never resampled (see *Images* below). |
| `replace_system` | `replace_system = true` / `ONEHARNESS_REPLACE_SYSTEM` / `--replace-system` | The run's system text (`system` / `--system` / `--system-file`) replaces the harness's own system prompt instead of being appended to it. Without system text it changes nothing. |

Each layers exactly like `timeout` (user config under project config, each
under its `extends` parents, under `ONEHARNESS_*`, under the flag) and sits on
the library's `RunRequest`. Absent, nothing changes. Out of range is a usage
error naming the setting: zero, negative or not an integer for
`auto_compact_tokens`, an unknown class for `tool_set`, not a boolean for the
other three. A `RunRequest` value beats every layer; its `None` defers to them,
so `replace_system: Some(false)` appends even under a config or environment
`true`. They are not `allowed_tools`/`denied_tools`: those are permission
rules `sync` writes, deciding what may *run*; these decide what is *loaded*,
and reach a `--no-config` run too.

**Reporting, never silence.** A harness that cannot apply
`auto_compact_tokens`, `tool_set`, `load_skills` or `load_mcp` still runs, and
its result's `diagnostics` names the harness and the setting. A harness with no
image input is refused for an image run (`status: skipped`, `failure_kind:
"unsupported_input"`, an `error` naming `images`), so a fallback chain moves on
(`"unsupported-input"`) rather than answering without the picture. A missing or
unreadable image file is refused before any harness starts. A harness with no
knob that replaces its system prompt is refused for a `replace_system` run the
same way (`failure_kind_source: "request:replace_system"`, an `error` naming
`replace_system`): it is never handed the text to append instead. Codex and
Qwen set their replacing knob when they launch, so a `replace_system` run with
`--control` on either is a usage error (exit 2); Claude Code's controlled turn
takes its flag as any run does. `oneharness list` reports per adapter
`supports_auto_compact`, `supports_compact_now`, `supports_tool_set`,
`supports_skills_off`, `supports_mcp_off`, `supports_images`,
`supports_call_usage`, `supports_replace_system` and
`supports_required_skills`.

**Images: labelled, at full resolution, counted.** Images are delivered in the
order named; a path named more than once (the same absolute path, `./a.png`
and `a.png` alike) is delivered once, at its first position. Each delivered
image is labelled with the path exactly as the caller named it, by one
function, `oneharness_core::domain::lean::image_label`: a whole image is
labelled `Image: <path>`, and a part
`Image: <path> (part <i> of <n>: x <x0>-<x1>, y <y0>-<y1> of <W>x<H> px)`
(each end exclusive). No label is drawn into an image's pixels. On Claude
Code the label is a text block immediately before its image block in the one
stream-json user message, and the prompt's text follows the last image. Codex
(`exec --image`), OpenCode and Copilot attach files with no text between
them, so their prompt opens with every label in attachment order, one
numbered line per image (`1. Image: …`), the n-th line naming the n-th image,
then a blank line.

A harness resamples an image past its largest unscaled size, so each
harness's measured limits are declared in its `images` translation:
- Claude Code: 2000 px per edge and 3,600,000 px of area; at most 478 images per turn (its client refuses 479 before any request).
- Codex: 6000 px per edge and 10,240,000 px of area; at most 5461 images per turn on `exec --image` (its provider caps a message at 16,384 content items, three per image plus the prompt).

An image over any of its harness's limits is cut into parts within all of
them, in reading order (left to right, then top to bottom), each overlapping
its neighbour by 256 px so text crossing a seam is whole in at least one
part. Parts are cropped from the original's pixels and encoded losslessly as
PNG, never resampled; an image within the limits is sent as its own file,
byte for byte. A harness with no measured limit (OpenCode, Copilot) is sent
its images uncut and uncounted.

When a run's images, counted after cutting, exceed a harness's per-turn
count, that harness is refused the way a harness without image input is
(`unsupported_input`, `failure_kind_source: "request:images"`, an `error`
naming the count and the cap), and a chain falls through. When no
image-capable harness of the run can carry them, the run fails before any
harness starts with `OneharnessError::ImageCountExceeded` (exit 2), naming
each harness's count and cap. No image is ever dropped.
`oneharness_core::io::lean::images_fitting(harnesses, paths)` answers how many
of `paths`, taken from the front and counted after cutting, every harness of a
chain carries in one turn (harnesses without image input left out), so a
caller never restates a limit or the cutting rule.

**Per-call usage.** Each result's `calls` lists one usage per model call the
turn made, in order (input, output, cache reads and writes), read from the
harness's own stream or session record; the run's `usage` total is unchanged.
Where the harness exposes no per-call figures it is absent and `diagnostics`
says why.

<!-- llmlint: ignore-block[contracts_have_one_source_or_a_drift_gate] This is the user-facing statement of where each Claude Code `calls` entry's figures come from, which the task requires here; its drift gate is the behavior, pinned through the real binary by `crates/oneharness-e2e/tests/lean_session.rs` (the one-call, two-call, schema re-ask and malformed-stream journeys assert the flag in argv and each call's figures). -->

On Claude Code (`--output-format stream-json`) a call's input and cache
figures are its `assistant` event's, and its `output_tokens` is the call's
final figure: the `message_delta` stream event that ends the call. Claude Code
streams that event only under `--include-partial-messages`, so every
stream-json run passes it; the `assistant` event's own `output_tokens` is
`message_start`'s placeholder (a few tokens), not the call's output. A stream
without `message_delta` events settles only the call the `result` event's
`usage.iterations` lists (the last); any earlier call keeps the placeholder.
The flag grows the raw `stdout` by one `stream_event` line per streamed chunk
of each call's output, in proportion to the tokens the run generates: 65 to
80 bytes per output token in the captured runs (9,847 bytes for 151 tokens on
2.1.330; 38,519 for 504 in `tests/fixtures/claude-stream-json-turn.jsonl`), so
about 80 KB per 1,000 output tokens. `text`, `usage` and `events` are
unaffected: they are read from the `result` and `assistant` events, never the
partial lines.

<!-- llmlint: ignore-end[contracts_have_one_source_or_a_drift_gate] -->

**`oneharness compact --session NAME [--session-dir DIR] [--harness ID]`**
compacts a named session now (library: `oneharness_core::io::compact::
compact_session`). It compacts a **fork** of the session and rebinds the name
to the fork only once the harness reports the compaction complete, so a
cancelled one (SIGINT/SIGTERM, or `RunControls::cancel`) ends the harness
process and answers `cancelled` with the session's stored files exactly as they
were, and the next `run --session NAME` continues it uncompacted. `status` is
`completed` (exit 0), `cancelled`, `failed` (a harness refusal, non-zero exit or
timeout; `error` says which) or `unsupported` (exit 1), with
`context_tokens_before`/`context_tokens_after` where the harness reports them
and the compaction's own `usage`. A session unknown to the store, or bound to
another identity than `--harness`, is refused (exit 2) as `run` refuses it.

**`oneharness session context --session NAME [--cwd DIR] [--session-dir DIR]
[--config FILE]... [--no-config] [--format json]`** reads a named session
without changing anything (library: `oneharness_core::io::context::
session_context`; SDKs: `sessionContext` / `session_context`), so a caller can
decide, before continuing it, whether to `compact` it first or to start fresh.
`--cwd` is the project the session was run in (default: the current
directory): it keys both the session store and the harness's own. The answer:

```json
{"schema_version": "0.1", "session": "watch", "harness": "claude-code",
 "token": "9e02ec47-…", "status": "resumable", "context_tokens": 2105, "reason": null}
```

- **`status`** is `resumable` when the record's conversation is still in the
  harness's store, and `not-resumable` when nothing is recorded for `NAME` in
  `--cwd`, when the record outlives its conversation (the transcript or rollout
  is gone, which a `run --session` would hit as `session_not_found`), or when
  it is bound to a harness other than Claude Code or Codex, whose stored
  conversation oneharness does not read. `reason` says which, naming the path
  it looked under.
- **`context_tokens`** is the conversation's size at its last model call, read
  from the harness's own store. Claude Code: the input + cache-read +
  cache-write tokens of the last assistant message in
  `<config dir>/projects/<cwd, every non-alphanumeric character as ->/<token>.jsonl`.
  Codex: `info.last_token_usage.input_tokens` of the last `event_msg`
  `token_count` in `$CODEX_HOME/sessions/**/rollout-*-<thread>.jsonl`, which
  already counts its `cached_input_tokens`. It is `null`, with `reason` saying
  why, when that usage cannot be read — or when the conversation was compacted
  after its last call — and the status stays `resumable`.
- The config dir is the bound identity's environment, as for `run` and
  `compact`: a variant's `CLAUDE_CONFIG_DIR` or `CODEX_HOME`, else the
  process's, else `~/.claude` / `~/.codex`.
- **Exit codes:** `0` for both statuses (an answer, not a failure); `2` for a
  refused invocation (an empty `--session`, an invalid config).

The translation, from one table in the source (`domain::lean::TRANSLATIONS`,
which also cites the evidence for each entry):

<!-- llmlint: ignore-block[contracts_have_one_source_or_a_drift_gate] This matrix's drift gate is `domain::lean`'s `the_readme_translation_matrix_matches_the_table`, which holds every row to the source table: its release, which cells claim a knob, and every knob each cell names. -->

| Harness (release) | `auto_compact_tokens` | compact now | `tool_set` | `load_skills = false` | `load_mcp = false` | `images` | `calls` | run-level `allowed_tools` | `replace_system` | `schema` | `required_skills` |
|---|---|---|---|---|---|---|---|---|---|---|---|
| Claude Code (2.1.316) | `CLAUDE_CODE_AUTO_COMPACT_WINDOW` = N + 33000; below 67000, the 100000 window floor plus `CLAUDE_AUTOCOMPACT_PCT_OVERRIDE` = N / 80000 × 100 | `-p /compact --resume ID --fork-session` | `--tools Bash Read` (intersected with read-only's set under `--mode read-only`) | `--disable-slash-commands` | `--strict-mcp-config` | per image or part, its label's `text` block then its base64 `image` block, in one stream-json user frame (`--input-format stream-json`); cut past 2000 px per edge or 3,600,000 px of area; at most 478 images per turn | one `assistant.message.usage` per `message.id` under `--output-format stream-json`, which adds `--include-partial-messages`: each call's `output_tokens` is its `message_delta`'s final figure (2.1.330) | `--allowedTools` per rule; under read-only `--permission-mode dontAsk`, `--tools` gains `Bash` (Linux and macOS; withheld elsewhere) | `--system-prompt-file FILE` in place of `--append-system-prompt-file` (2.1.329) | `--json-schema`; the stream-json `result` event's `structured_output`, with `calls`; only an explicit `json`/`text` reads the `json` result's `structured_output`, without `calls`, and is refused beside images (2.1.329) | appended to the system text in `--append-system-prompt-file FILE` (the replacing file under `replace_system`), passed again on each resume (2.1.337) |
| Codex (0.159.2) | `-c model_auto_compact_token_limit=N` | app-server `thread/fork` + `thread/compact/start` | partial: `features.goals`, `features.view_image`, `features.sleep_tool` off, `web_search="disabled"`, and `features.shell_tool` off only for a set naming neither `shell` nor `read` (codex's shell also reads files); `apply_patch`, `request_user_input`, the multi-agent `collaboration` tools and `clock__curr_time` stay loaded (no setting removes them) and the run says so | `-c skills.include_instructions=false` | each configured server overridden `-c mcp_servers.<name>={command="true",enabled=false}`, plus `features.apps=false` | `--image=PATH` per image or part, the prompt opening with their numbered labels; cut past 6000 px per edge or 10,240,000 px of area; at most 5461 images per turn | the rollout record's `event_msg token_count info.last_token_usage`, one per event | a per-run overlay `CODEX_HOME` whose `rules/` adds one `prefix_rule` per rule (Linux and macOS; withheld elsewhere) | `-c model_instructions_file="FILE"`, not folded into the prompt; usage error under `--control` | `--output-schema FILE` for a schema strict mode accepts (else prompt-based); the final `agent_message` | folded into the user turn (into `model_instructions_file` under `replace_system`); not again on a resume that already holds it |
| OpenCode (1.18.5) | — | — | — | — | — | `-f PATH` | one per `step_finish` event (`step_finish.part.tokens`, `part.cost`) of `--format json` | withheld | refused | prompt-based | folded into the user turn |
| Copilot (1.0.78) | — | — | — | — | — | `--attachment PATH` | — | withheld | refused | prompt-based | folded into the user turn |
| Qwen (0.21.0) | — | — | — | — | — | refused | — | withheld | `QWEN_SYSTEM_MD=FILE` on the qwen process, not folded into the prompt; usage error under `--control` | prompt-based | folded into the user turn |
| Goose, Crush, Cursor | — | — | — | — | — | refused | — | withheld | refused | prompt-based | folded into the user turn |

<!-- llmlint: ignore-end[contracts_have_one_source_or_a_drift_gate] -->

How the Claude Code and Codex rows were settled, against the installed
releases:

- **`CLAUDE_CODE_AUTO_COMPACT_WINDOW` is the knob, because it is in tokens.**
  Claude Code 2.1.316's bundled source clamps it to 100000–1000000, takes
  `effectiveWindow = window − min(maxOutputTokens, 20000)`, and compacts at
  `effectiveWindow − 13000`; so a window of N + 33000 compacts at N.
  `CLAUDE_AUTOCOMPACT_PCT_OVERRIDE` is a percentage of that effective window
  (capped at the same threshold), so it is used only below the floor, where the
  window is pinned at 100000.
- **`CLAUDE_CODE_IDLE_COMPACT_MIN_TOKENS` and `CLAUDE_CODE_SLEEP_COMPACT` do not
  compact on demand.** The first is the minimum context size for Claude Code's
  *idle* compaction (it compacts while a session waits, before the prompt cache
  expires; floored at 60000); the second turns on a host-side sleep compactor
  that fires at 90% of the cache lifetime between turns of a long-lived
  process. Both are timed by Claude Code itself and neither is a request, so
  `compact` uses `/compact` instead.
- **Compaction runs on a fork on both harnesses.** Claude Code appends its
  compaction to the session's transcript; codex 0.159.2 also indexes each
  thread's turns by byte offset in shared SQLite stores, which restoring one
  file could not undo. A captured fork compaction on each left the original
  session byte for byte unchanged.
- The lean-tool, skills, MCP and image rows were confirmed by capturing each
  harness's outbound API request at a local stub endpoint (no model call), and
  `codex debug prompt-input` for codex's skills block.
- **`replace_system`** was confirmed the same way. Claude Code 2.1.329 sent
  7064 characters of system text with `--append-system-prompt-file` and 165
  with `--system-prompt-file` or `--system-prompt` (the caller's text beside a
  one-line SDK identity). Codex 0.159.2's `-c model_instructions_file=` replaced
  its 22163-byte "You are Codex" base-instructions message with the file's
  text; its skills and multi-agent messages stay (`load_skills = false` drops
  the first). Qwen 0.21.0's bundled source reads `QWEN_SYSTEM_MD` as the file
  whose text is its base prompt. Goose's `--system` only adds instructions, and
  OpenCode's only replacing prompt is an agent's, which oneharness's modes
  already choose; neither is used.
- **`schema`**: a real Claude Code 2.1.329 run with an image in its stream-json
  frame and `--json-schema` answered through its `StructuredOutput` tool, its
  `result` event carrying the validated `structured_output`; and a real 2.1.330
  run with no image under `--output-format stream-json`, its `result` event
  carrying `structured_output` beside one `assistant` usage per model call. The codex rule is
  stated under [Structured output](#structured-output).
- **`required_skills`**: a real `oneharness run --require-skill` on Claude Code
  2.1.337 (`delivery: "system"`) and on Codex 0.159.2 (`delivery: "prompt"`),
  each in a scratch repository whose `SKILL.md` alone told the agent to end
  every answer with a marker line the prompt never mentioned; both answers
  ended with it, and on Claude Code the same prompt without the flag did not. The other
  harnesses' rows rest on the same user-turn path as their prompt.
- **The Claude Code and Codex rows are drift-alarmed live** by
  `oh_lean_session_enforce` (`just live-claude`, `just live-codex`). On one
  real session it checks that a lean turn's own `system/init` line loads
  exactly `Bash` and `Read`, with no skill, slash command or MCP server (Claude
  Code), or that the run reports `tool_set` alone as applied in part (Codex).
  It also checks that the model names the attached image's colour, that
  `calls` is filled, that a turn under a small `auto_compact_tokens` starts
  the harness's own compaction (Claude Code's `compacting` status, a
  `compacted` record in Codex's rollout), that `oneharness compact` answers
  `completed`, and that the next turn still recalls the first. The other rows
  are checked only against the documentation they cite.

### Required skills

`--require-skill NAME` (repeatable; `RunRequest::required_skills`, the SDKs'
`requireSkills` / `require_skills`) names a repository skill the run must use.
oneharness finds it, hands its instructions to every candidate up front, and
records exactly what it handed over, so a caller never depends on the agent
noticing a skill exists and choosing to load it. It is a request field only:
there is no `oneharness.toml` key and no `ONEHARNESS_*` variable.

**Lookup.** A name must follow the Agent Skills rule: 1 to 64 characters of
`a-z` and `0-9`, with single hyphens only between them. From `--cwd` (else the
current directory) up to the repository root — the nearest ancestor holding a
`.git` entry, or the starting directory alone when there is none — each
directory is checked for `.agents/skills/NAME/SKILL.md`, then
`.claude/skills/NAME/SKILL.md`; the first regular file wins, so a nearer skill
shadows one higher up and `.agents` beats `.claude` in the same directory.
Nothing above the root is searched. Every skill is located before anything
spawns; an invalid name, a skill found nowhere, or a `SKILL.md` that cannot be
read or is not UTF-8 text is a usage error (exit 2) naming the skill — for a missing
one, every path searched — and nothing runs:

```text
oneharness: required skill `deploy` was not found; searched: /repo/pkg/.agents/skills/deploy/SKILL.md /repo/pkg/.claude/skills/deploy/SKILL.md /repo/.agents/skills/deploy/SKILL.md /repo/.claude/skills/deploy/SKILL.md; nothing was run
```

The same lookup is a library call, `oneharness_core::skills::locate(start,
name)`, returning a `LocatedSkill { name, dir, skill_md, sha256 }` or a
`SkillLookupError` (`InvalidName`, `NotFound { searched }`, `Unreadable`).

**Delivery.** Every candidate — each harness of a fan-out, each step of a
fallback chain — receives every required skill, in the order given, as one
block per skill carrying its name, its directory (so the agent can open any
file the skill refers to) and its whole `SKILL.md`. The block rides the
harness's system channel where it has one, and the user turn otherwise:
Claude Code appends it to the system text in `--append-system-prompt-file`
(the replacing file under `replace_system`); Codex, OpenCode, Goose, Qwen
Code, Crush, Copilot CLI and Cursor fold it into the prompt (Codex and Qwen
into their replacing file under `replace_system`). A run with required skills
runs each harness as its own process even under `--batch`.

**The record.** Each result that ran (`ok`, `nonzero` or `timeout`) lists
what it delivered in `skills`, one entry per skill in order, omitted when the
run required none:

```json
"skills": [
  {
    "name": "deploy",
    "skill_md": "/repo/.agents/skills/deploy/SKILL.md",
    "sha256": "4c1f…",
    "delivery": "prompt"
  }
]
```

`skill_md` is absolute and `sha256` is the lowercase hex digest of that
file's bytes, the body delivered. `delivery` is `system`, `prompt`, or `session` — the session
already held this exact skill (same name and digest) from an earlier turn.
The history record carries the same `skills` field (history schema 1.13).

**One copy per session.** A resumed session holds each skill once. oneharness
keeps a small ledger of which skills (by name and digest) each harness session
has received, under the session store's directory (`--session-dir`, else
`<state dir>/oneharness/sessions`) in `skills/`. On a resume, a skill the
session already holds is recorded as `session`: on the user-turn channel it
is not sent again, while on the system channel (Claude Code, and Codex or Qwen
under `replace_system`), whose text is not part of the saved session, it is
passed again on every turn. A skill whose `SKILL.md`
changed since is delivered again. When the ledger cannot be read the skills
are delivered again and recorded as delivered — a duplicate copy is safe; a
missing skill is not.

**Refusal.** A harness with no channel for a required skill is refused the way
an image run refuses a harness without image input: `status: skipped`,
`failure_kind: "unsupported_input"`, `failure_kind_source:
"request:required_skills"`, an `error` naming `required_skills`, and a
fallback chain moves on (`"unsupported-input"`). Every registered harness has
a channel today; `oneharness list` reports `supports_required_skills` per
adapter.

### Large prompts (off-argv delivery)

Every supported harness receives user and supplied system text **off argv**, for
all input sizes. `--prompt-file` / `--system-file` also keep text off the
caller → oneharness command line, which matters on Windows where the entire
command line is limited to approximately 32K characters. There is no size cutoff
or delivery option.

| Harness | User prompt | Supplied system prompt |
| --- | --- | --- |
| claude-code | stdin (`-p --input-format text`) | private temp file (`--append-system-prompt-file`; `--system-prompt-file` under `replace_system`) |
| codex | stdin (`codex exec -`) | folded into the stdin prompt (a private temp file on `-c model_instructions_file=` under `replace_system`) |
| opencode | stdin (positional omitted) | folded into the stdin prompt |
| qwen | stdin (`-p` omitted) | folded into the stdin prompt (a private temp file in `QWEN_SYSTEM_MD` under `replace_system`) |
| crush | stdin (positional omitted) | folded into the stdin prompt |
| copilot | stdin (`-p` omitted) | folded into the stdin prompt |
| cursor | stdin (`-p`, positional omitted) | folded into the stdin prompt |
| goose | stdin (`-i -`) | folded into the stdin prompt |

Nonempty folded system text uses `system + "\n\n" + user`, preserving the existing separators.
Goose consequently loses the priority of its native system slot: supplied system
text is user-turn content. Claude retains its native system delivery. Mode,
schema and retry instructions keep their existing assembly; schema flags and
unrelated passthrough arguments are unchanged.

Control-enabled runs deliver the assembled text in the first protocol frame or
HTTP turn payload, leaving the control transport available for later messages.
`--print-command` shows the same delivery flags or server command, launches no
child, and creates no prompt file. Its `<private-system-prompt-file>` path is a
symbolic placeholder. Real system files use unpredictable exclusive creation,
owner-only permissions on Unix and an owner-only protected DACL on Windows, and
are removed after every attempt has finished, including errors and cancellation.
The report envelope is unchanged. `oneharness list` exposes
`supports_prompt_stdin` / `supports_system_file` from the registry.

### Run history

Every harness keeps its own session history in its own place and shape (Claude
Code under `~/.claude/projects/`, Codex under its sessions dir, …). `run
--history` records a **standardized, cross-harness** history instead: one
normalized record per harness run — the same signals the JSON report carries
(`harness`, `prompt`, `model`, `status`, `usage`, `session_id`, `events`, `text`),
and *only* those (no raw stdout/stderr) — streamed to disk as the run finalizes.
If a run times out after emitting parseable records, their normalized signals are
preserved here just as they are in the report; the record's status remains
`timeout`.

**A run that failed is recorded too.** A run killed at launch or cut short
mid-turn has no complete provider trace *because* it failed, and history keeps it
anyway rather than fabricating one — a history that could only hold successes
would hide exactly the runs an operator has to see. Its timing is whichever of
two honest shapes applies: **partial**, the invocation start the runner itself
watched, with no model/tool split (a split read out of a transcript that stopped
mid-turn is not a measurement); or **absent**, for a harness that was never
spawned at all. Such a record carries `status`, `exit_code`, the classified
`failure_kind`, the measured `duration_ms`, whatever partial transcript the
failure left (`events`, `usage`, any salvaged `text`), and `error`: the harness's own account of the failure as
captured on its stderr, or oneharness's own message when it generated one (a
spawn failure, a timeout, a binary that is not installed). `error` is trimmed,
bounded to 2048 characters (Unicode code points, like every other bounded string
here), omitted entirely when there is nothing to report, and never written for a
run that succeeded — so a working harness's stderr chatter stays out of history.
It is the one place a record quotes the process's own bytes, and it is never
taken from stdout, so it can never stand in for provider output the run did not
produce. It and partial timing both arrived in history schema **v1.3**;
a record's `schema_version` names the oldest reader that can understand it, so a
record carrying either declares `1.3` while a provider-measured success still declares `1.1`.
The same rule versions the enums a reader has to know: a `cancelled` run declares
**v1.4**, one classified `session_not_found` declares **v1.5**, and one classified
`untrusted_directory` or `input_too_large` declares **v1.6**. A record whose run
failed with **nothing classified** also carries `work` — the same `"done"` /
`"none"` reading the report publishes, and the only thing that tells a candidate
which never got started apart from one that ran the task and lost — and declares
**v1.7** for it. A record carrying `observed_model` — the model the harness
itself reported it would run under, omitted when the path reported none — or
classified `model_mismatch` declares **v1.8**. Its `model` keeps meaning the
*requested* one; on a completed app-server turn the two are equal, because a turn
whose reported model differed was refused before it ran, so a completed record can
no longer say one model while another was billed. A record carrying `startup`,
when each step of starting a Codex app-server turn ended, declares **v1.16**.

It is **off by default** and opt-in three ways, layered like every other setting
(CLI > env > project file > user file):

```bash
oneharness run --harness claude-code --prompt "…" --history          # this run
```
```toml
# ~/.config/oneharness/config.toml — the per-user opt-in: on for all your
# projects, without committing anything to any project's own config.
history = true
history_dir = "~/logs/oneharness"   # optional; default below
```
```bash
ONEHARNESS_HISTORY=1 ONEHARNESS_HISTORY_DIR=/data/oh oneharness run …  # env
```

Records can carry validated task-graph labels. Labels merge by key with the same
precedence (CLI > environment > project file > user file), so a nearer layer can
replace one key without discarding the others:

```toml
history_labels = { graph = "release", owner = "platform" }
```

```bash
ONEHARNESS_HISTORY_LABELS='graph=release,owner=ci' oneharness run … \
  --history-label owner=agent --history-label task=verify
```

Keys are 1–64 ASCII letters/digits/`.`/`_`/`-` and must start alphanumeric;
values are non-empty, at most 256 characters (Unicode code points, so a
multibyte value is bounded by what you can read, not by its encoded size), and
contain no control characters — every character Unicode calls `Cc`, which is C0,
DEL, and C1. The CLI and the language SDKs enforce this one contract identically.
Malformed config, environment, and CLI values are rejected before a run starts.

`--no-history` (or `history = false` in a nearer layer) turns it back off. Nothing
is written under `--print-command` (nothing runs).

**File changes, with their content.** A recorded turn also holds what it changed
on disk, however the change was made: a `files_changed` event lists the files,
the lines added and removed, and carries the diff (at most 256 KiB per event and
16 MiB per session). It lasts as long as the session file. `history_file_changes =
false` turns it off. [`docs/file-changes.md`](docs/file-changes.md) has the
event's shape, what is and is not recorded, and how credentials are masked.

**Layout.** `<history_dir>/<project-slug>/<session>.jsonl` — one file per
`oneharness run` invocation ("session"), partitioned by a slug of the project
directory. `history_dir` defaults to `<platform state dir>/oneharness/history`
(`$XDG_STATE_HOME` or `~/.local/state` on Linux, `~/.local/state` on macOS,
`%LOCALAPPDATA%` on Windows); set it with `--history-dir`, `history_dir`, or
`ONEHARNESS_HISTORY_DIR`. Relative project/cwd paths are canonicalized before
the record and slug are written, so later `list`/`show` lookups resolve the same
project even when the original run used `..`.

Each v0.2 record has a time-ordered UUIDv7 `history_id`, which is both an exact
lookup key and a watch cursor; empty `labels` are omitted. Readers continue to
accept v0.1 records, assigning deterministic UUIDv5 IDs and empty labels so the
same legacy line always migrates to the same identity. A `history_id` is
canonical hyphenated UUID text (`8-4-4-4-12` hex, either case) carrying the
RFC 4122 variant and a defined version; the unhyphenated, braced, and
`urn:uuid:` spellings are not the contract and are refused, as they are by the
SDKs' schema.

**Session name.** Each session has a human-meaningful `name` shown next to its
`id`. Harnesses don't expose a readable title headlessly (only an opaque
`session_id`, which oneharness already records per run), so the name is derived
from the session's first prompt — or set explicitly with `--history-name <NAME>`.

**Programmatic handoff.** The run report echoes the session file as
`history_file` (absolute), so a consumer captures it and reads the session back
later. The `oneharness history` verb views and manages the store — a human
view on stdout by default, `--format json` (or `--compact`) for the programmatic
contract, on every bounded subcommand:

<!-- llmlint: ignore-block[contracts_have_one_source_or_a_drift_gate] This synopsis has a drift gate: `cli::tests::the_readme_history_synopsis_names_only_real_flags_and_values` reads every `oneharness history` line here against the clap definition and fails on a verb, flag or value clap does not accept. -->
```bash
oneharness history list [--project <dir> | --all-projects] [--days <N> | --since <YYYY-MM-DD> | --all-time]  # sessions, newest first
oneharness history show <session-id-or-name> [--last] [--all] [--days <N> | --since <YYYY-MM-DD> | --all-time] # a session's records
oneharness history show <history-id> [--all-time]            # one exact record
oneharness history watch [--session <name|id>] [--label key=value] [--after <history-id> | --days <N> | --since <YYYY-MM-DD> | --all-time] [--events] [--format jsonl|text]
oneharness history reindex                                    # index what the dated index lacks
oneharness history clear [--all-projects] [--yes]            # dry-run unless --yes
```
<!-- llmlint: ignore-end[contracts_have_one_source_or_a_drift_gate] -->

**Index.** Beside the sessions, `<history_dir>/.index.d/` holds a dated,
append-only index, so recording a run costs the same however large the store
grows. Run `history reindex` after copying session files in from another store
or upgrading from an older oneharness.
<!-- llmlint: ignore-block[no_redundant_instruction_pointers] The task this section implements requires the README's history section to point at the one contract declaration rather than restate it; README.md is read by people and SDK consumers, not loaded as agent instructions, so AGENTS.md naming the same file does not reach them. -->
The layout, the entry fields, which segments each reader reads and how an older
core sharing the directory behaves are declared in
[`docs/history-index.md`](docs/history-index.md).
<!-- llmlint: ignore-end[no_redundant_instruction_pointers] -->

`show` resolves its argument against a session **id or name** (name is
non-unique — the newest match wins, or `--all` shows every match); a UUID
`history_id` instead performs an exact record lookup across projects. `watch`
first emits matching records after its optional cursor, then follows the index
as it grows. Reusing the last emitted `history_id` with `--after` resumes
without duplication; repeated `--label` filters are ANDed; `oneharness history
watch --help` describes `--session`, `--events` and `--format`. `clear` reports
what it *would* remove and deletes nothing until `--yes`, so it is safe to run
non-interactively first; it deletes session files only, never the index.

**Pointer file.** `history_file` reaches only the process that ran that one
turn. A consumer that starts many runs — an orchestrator fanning out agents,
some of them in-process library calls that spawn no `oneharness` at all — names
one **pointer file** instead, and every harness run begun with history on
appends one line there saying where its session went, so "which sessions did
this run launch, and where" is a read of one small file, wherever the store
lives. The store itself stays exactly where `history_dir` puts it. The setting
is layered like every other one (CLI > env > project file > user file; an empty
value is unset, as `ONEHARNESS_HISTORY_DIR` is):

```bash
oneharness run … --history --history-pointer-file run/pointers.jsonl
ONEHARNESS_HISTORY=1 ONEHARNESS_HISTORY_POINTER_FILE=run/pointers.jsonl oneharness run …
```
```toml
history_pointer_file = "run/pointers.jsonl"
```

Each line is one JSON object (`schema_version` `1.1`, its own contract) written
at the moment the run's `history_id` is minted, **before the harness is
spawned** — on the CLI and on the library path alike:

| field | meaning |
| --- | --- |
| `history_id` | the run's history id — what `history show <history-id>` resolves |
| `history_dir` / `history_project` / `history_session` | the store (absolute), the project slug, the session id — the session file's parent directory name and stem, spelled as the `oneharness-session` artifact spells them, so `<history_dir>/<history_project>/<history_session>.jsonl` is the file |
| `history_file` | that session file, absolute — the same path the report echoes |
| `name`, `project` | the session's name and the canonical project directory |
| `harness`, `variant`, `harness_id` | the harness id's base, its variant (omitted for a bare harness), and the whole id |
| `started` | RFC3339 UTC, when this harness run began |
| `labels` | the session's validated labels, omitted when empty |

A sealed run's line also names its confidentiality `domain` (added in `1.1`,
omitted for an unsealed run) and points at the shared shape session.

One line per harness run the pipeline begins: an ordinary session writes one; a
fallback chain writes one per candidate it tries, each sharing the session's
fields, and a candidate the chain never reaches gets none; a parallel run or a
batch writes one per entry — a harness whose binary is missing is `skipped` in
the store and gets its line too, so the file names every record the session
holds. The file is append-only
and shared by every process a consumer starts concurrently — each line goes out
as **one write** on a file opened for append, so lines never interleave, and a
reader tolerates a torn final line from an interrupted writer: a line counts only
once its newline has landed, so unterminated final bytes are skipped even when
they parse. It is best-effort
like the store: a pointer file that cannot be opened or written warns on stderr
once and skips the line, never failing the run. `--no-history` (or `history =
false` in a nearer layer) writes no line, `--print-command` writes nothing, a run
with history on and no pointer file named writes nothing new, and a hermetic run
(`--no-config` / `ONEHARNESS_NO_CONFIG=1`) loads no environment overrides, so it
sees no `ONEHARNESS_HISTORY_POINTER_FILE` — the rule every `ONEHARNESS_*`
setting already follows. Read it back typed, never by parsing the JSONL:

```bash
oneharness history pointers run/pointers.jsonl [--format json]
oneharness history show <history_session> --project <project> --history-dir <history_dir>  # a line's session, any age, no index
oneharness history show <history-id>            # a run the dated index holds
```

Opening a line's session by name reads that one file and no index, so it works
for a run of any age — recorded before the dated index, or never reindexed.

**Recorded sessions.** A harness session oneharness did not launch can record
itself into the same store through synced hooks (see *Recording a session you
start yourself* under *Syncing harness configs*). It is a regular session:
`<history_dir>/<project-slug>/<harness session id>.jsonl`, holding the same
`run-started`, `event` and `run` lines a launched session holds, so every
reader shows it unchanged. Each turn's `prompt` is the person's words, its
events are the tool calls made during it, and a turn still open (a session that
ended without a turn end) reads as a run in flight. `history list` lists it
beside the runs with the reserved label `oneharness.recorded: hooks` (so
`--label oneharness.recorded=hooks` selects them), `history show <session id>`
prints its turns in the order they began, and `find_session_path(dir, None,
<session id>)` returns its file. Launched runs are reported exactly as before.

`oneharness_core::io::history` is the one authoritative reading of the record:

| name | does |
| --- | --- |
| `resolve_history_dir()` | the directory `history list` reads with no flags, from this process's environment and layered config |
| `record_payload(dir, harness, payload)` | what `history record` itself calls with the stdin it read — how a test seeds a store through the real writer |
| `record_user_turn(dir, harness, session_id, text, labels)` | append one complete turn whose prompt is `text`, byte for byte, read back with source `Recorded` and the caller's labels; creates the session file when none exists, and never closes, splits or reorders a turn the hooks hold open |
| `read_user_turns(dir, session_id)` | every turn of that recorded session in the order they began, the open one included: `text`, `source` (`Prompt`, `Answer` or `Recorded`), `at` (UTC) and `labels`; a missing directory or session reads as empty |

`record_user_turn` is how a program other than the harness records words a
person gave that session elsewhere, such as an answer to an action item about
it. Concurrent recorders — many sessions at once, or a hook and
`record_user_turn` writing one session — take the store's record lock
(`.index.d/recorded.lock`), so no line is lost or interleaved.

`oneharness_core::io::history::read_pointers(path)` is the same read for a Rust
consumer (`historyPointers()` / `history_pointers()` in the SDKs): the lines in
file order, a missing file as empty, and a torn or foreign line counted in
`skipped` rather than failing the read. `history watch --label key=value` on the
store is unchanged and still the way to follow the store by label.

### Subscription headroom (`oneharness usage`)

`oneharness usage` reports how much plan quota each harness identity has left,
**without any harness taking a model turn** — so it is the pre-flight check to
run *before* launching a long job, rather than the thing you learn after one
fails on quota.

```console
$ oneharness usage --harness claude-code,copilot,goose
usage as of 2026-07-29T16:41:13Z

claude-code [CLAUDE_CONFIG_DIR=/home/u/.claude] · plan max · auth subscription
  five_hour: 42% used · resets 2026-07-29T18:30:00Z
  seven_day: 61% used · resets 2026-08-02T13:00:00Z ← binding
  weekly_scoped/Opus 5: 17% used · resets 2026-08-02T13:00:00Z
  reset credits: unknown — not read for this harness

copilot [GH_TOKEN=<secret>] · plan individual · auth subscription
  chat: unlimited · resets 2026-08-01T00:00:00Z
  premium_interactions: 100% used (13518 of 1500 AI credits used, -12019 left · exhausted and blocked) · resets 2026-08-01T00:00:00Z
  reset credits: unknown — not read for this harness

goose [ambient] · auth unknown
  no headroom to report: no first-party plan quota exists to report
  reset credits: unknown — not read for this harness
```

Every identity also carries its banked **reset credits** — capacity a window at
100% used does not show. Codex reports them (`reset credits: 3 available ·
soonest expires …`); every other harness says it was not read, which is never
“none”. The JSON field, its states, and the expiry rule are in
[`docs/harness-usage.md`](docs/harness-usage.md#reset-credits).

`--format json` on stdout is the contract (the view above is the default); it
carries its own `schema_version`, independent of the run report's.

Three things it will not do:

- **It never invents a number.** An identity with no readable headroom carries
  no percentage *at all* — the JSON has no field to hold one — so nothing can
  render as “0% used / plenty of room”. An unlimited quota reports `unlimited`
  rather than a full bar, and a window the harness reported as `null` (“not
  applicable to this plan”) is omitted rather than zero-filled.
- **It never takes a harness down.** A missing binary, an unauthenticated
  harness, a malformed payload, and a probe timeout are all reported as data;
  only a genuine usage error (an unknown id, an undeclared variant) exits
  non-zero.
- **It never authenticates anything.** Every probe reads existing credentials.
  In particular the Cursor probe reads a plan tier only from a **pre-existing**
  login and masks `CURSOR_API_KEY` from its child: Cursor's API-key path is not a
  per-process selector but a *login* that exchanges the key for tokens and writes
  them to the shared credential store, which has been observed overwriting a real
  user login. Absence of a login is reported, never resolved by authenticating.

Useful flags: `--all` / `--harness <id,…>` / `--exclude <id,…>` (selection,
defaulting to every harness — `--exclude` drops ids from that sweep and is
refused alongside `--harness`, which already names the selection),
`--format <text|json>` (text is the default), `--compact`,
`--timeout <secs>` (per probe, default 60), plus the usual `--bin`, `--cwd`,
`--config`, and `--no-config`.

**Per-identity attribution.** A composed id selects a *distinct identity* using
the same variant machinery `run` uses, so two subscriptions of one harness are
reported separately — each entry carrying its variant name and the credential
directory that selected it (never the credential):

```console
$ oneharness usage --harness claude-code:work,claude-code:personal --compact
```

**Copilot needs a GitHub token, and nothing else.** It is read out of band from
GitHub's API, so it answers even where the Copilot CLI is not installed. The
token comes from `COPILOT_GITHUB_TOKEN`, then `GH_TOKEN`, then `GITHUB_TOKEN`
(Copilot's own documented precedence); with none of them set, the result is
`unknown` naming the variables rather than a claim about headroom. The probe
shells out to `curl` (the token rides its stdin config, never the argv), and
`ONEHARNESS_COPILOT_API_BASE` points it at a GitHub Enterprise host — an HTTPS
one, since the request carries the token: a plaintext `http://` base is refused
as a named probe failure unless it names a loopback host.

**Both upstream payloads are experimental**, so the drift guards are explicit:
codex's contract is snapshotted from `codex app-server generate-json-schema` and
diffed in `just check`, while Claude — which publishes no schema — is guarded by
asserting on `rate_limits_available` and the expected `limits[].kind` values, so
a shape change degrades to `unknown` instead of to zero.

### Safety note: bypass by default

A headless agent run hangs waiting for a human to approve tool calls. `run`'s
default mode (`default`) maps each harness to its cleanest *non-interactive*
variant — deny-and-continue, fail-closed, or auto-deny — so it neither hangs nor
blanket-approves; an agent in `default` mode can read and answer but is denied
the tools it would otherwise prompt for. To let it take real actions, pass
`--mode bypass` (or `--bypass`) — the "allow everything" mode — ideally against a
throwaway sandbox (see `--cwd`). `--mode` (below) selects any other point on the
spectrum.

### Approval modes

Every harness has its own approval vocabulary (Claude Code's `--permission-mode`,
Codex's `--sandbox`, Qwen's `--approval-mode`, Goose's `GOOSE_MODE`, …).
`--mode <m>` is oneharness's single spectrum across all of them, from least to
most autonomy:

- **`read-only`** — no mutations; the agent may read but not edit files or run
  commands. *No* plan workflow — it just does whatever read-only work the task
  allows. Mapped to each harness's strongest per-run no-mutation enforcement.
- **`plan`** — like `read-only`, but additionally engages the harness's native
  *plan* workflow (research the task, write a plan, don't act).
- **`default`** — the harness's ask flow, mapped to its cleanest non-interactive
  variant.
- **`edit`** — auto-approve edits, gate commands.
- **`auto`** — auto-approve what the harness deems safe.
- **`bypass`** — approve everything (the default).

The default when nothing is passed is **`default`**. Each mode is mapped to the
harness's own mechanism; `oneharness list` shows the per-harness `modes` (each
tagged `clean` or `hangs`), and the report echoes `permission_mode`. A harness
that **can't express** a requested mode is a loud usage error *before* anything
spawns (there's no command to build). A mode that **may block on a prompt**
headlessly (a `hangs` tag) is warned about on stderr but still run. When the
caller omitted a general timeout, this case alone receives a 120-second
approval-wait safety deadline, so an unattended prompt cannot silently stall
forever. An explicit `--timeout 0` removes that backstop and strengthens
the warning to say the wait is unbounded; `--permit-prompts` silences it once
allow-rules are synced so the prompt never fires.

| `--mode` | claude-code | codex | opencode | goose | qwen | crush | copilot | cursor |
|------------|:-----------:|:-----:|:--------:|:-----:|:----:|:-----:|:-------:|:------:|
| `read-only`| ✓ᵈ | ✓ˢ | ✓ᵖ | — | ✓ᵖ | — | ✓ᵈ | ✓ |
| `plan`     | ✓ | ✓ⁱ | ✓ | — | ✓ | — | ✓ | ✓ |
| `default`  | ✓ | ✓ | ✓ | ✓ | ✓ | ✓¹ | ✓ | ⚠ |
| `edit`     | ✓ | — | ✓ᵉ | — | ✓ | — | ✓ | — |
| `auto`     | ✓ | ✓ | — | ✓ | ✓ | — | — | — |
| `bypass`   | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ |

✓ supported & clean headless · ⚠ supported but may block on a prompt headlessly
(warns + runs; an omitted timeout gets the 120-second approval-wait safety
deadline, while `--timeout 0` opts out and `--permit-prompts` silences the warning) ·
— unsupported (refused). `read-only` is **enforced** where marked — ˢ Codex's
read-only sandbox (OS-enforced), ᵈ tool rules (Claude's `--tools Read Grep Glob
WebFetch WebSearch`, which narrows the built-in set to the tools that only read;
Copilot's `--deny-tool shell/write` — deny beats allow) — and ᵖ behavioral where
its only mechanism is the plan agent (OpenCode
`--agent plan`, Qwen `--approval-mode plan`, so `read-only` and `plan` coincide
there). Codex's sandbox (`read-only` and `plan` → `read-only`, `auto` →
`workspace-write`) rides `--sandbox` on a fresh `codex exec`; a continued turn
(`--resume`/`--session`) carries it as `-c sandbox_mode=<value>` instead, since
`codex exec resume` has no `--sandbox` option. On a fresh turn codex lets
`--sandbox` outrank any `-c sandbox_mode=` in `[harness.codex] args`; on a
continued turn the last `-c` wins, so oneharness restates the mode's override
after such caller args. Under either spelling the mode governs, and under
`default` the caller's override does. Cursor's `read-only` is native `--mode ask`. Codex has no *native* plan
mode in `exec`, so `plan` (ⁱ) is synthesized — the read-only sandbox enforces
no-mutation and a plan instruction is prepended to the prompt, reproducing
Codex's own interactive Plan mode (= read-only sandbox + a plan template). Goose
has no plan workflow and its only no-mutation option (`chat`) disables reads too,
so it offers neither plan nor read-only (a plan *instruction* alone can't help —
it has no read-only *enforcement* to stop the agent acting); Crush's `run` can't
gate, so
it supports only `default`/`bypass` (¹ it auto-approves the whole session, so the
two are identical). Only **Cursor's `default`** can still block on a prompt (no
fail-fast deny) — every other harness's `default` is clean: it maps to that
harness's cleanest non-interactive variant — Claude Code's `dontAsk`
(deny-and-continue), Codex's read-only exec, Goose's fail-closed `approve`,
Copilot's auto-deny, and OpenCode/Qwen auto-*reject* gated tools and continue
rather than hang. Modes ride the argv except: Goose carries the whole spectrum in
`GOOSE_MODE`, and OpenCode's `edit` (ᵉ) rides the inline-config env var
`OPENCODE_CONFIG_CONTENT` (its per-tool `permission` map has no argv flag).
Copilot's `edit` is a composed `--allow-tool write --allow-tool read` list (shell
omitted → auto-denied); `edit`/`auto` for Cursor remain a `permission` config
concern (`oneharness sync`), not `--mode`.

Under `read-only`, a [run-level `allowed_tools`](#the-run-level-allowlist) can
permit a short list of named executables and nothing else, on the harnesses
that enforce it (Claude Code and Codex, on Linux and macOS); every other harness,
and every harness on Windows or any other platform, withholds it and says so.

Relatedly, a harness can carry a small **default environment** so headless runs
stay clean — e.g. oneharness sets `QWEN_CODE_SUPPRESS_YOLO_WARNING=1` for Qwen
Code so its `--yolo`/no-sandbox startup warning doesn't litter `stderr`. These
defaults are per-harness data in the registry, and an explicit `--env KEY=VALUE`
always overrides them.

## Why it exists

[`nickderobertis/allowlister`](https://github.com/nickderobertis/allowlister)
verifies its policy engine against **every** real agent CLI. Each check had its
own bash `run_agent()` — Claude wants `-p … --permission-mode bypassPermissions
--output-format stream-json`, OpenCode wants `run --dangerously-skip-permissions
--format json`, Codex wants `exec --dangerously-bypass-approvals-and-sandbox`, and
so on — plus
its own timeout, output capture, and skip-if-missing logic.

`oneharness` collapses that to one call per check:

```bash
# before: ~40 lines of harness-specific bash per agent
# after:
result="$(oneharness run --harness claude-code \
  --prompt "$prompt" --cwd "$proj" --timeout 150 --compact)"
status="$(jq -r '.results[0].status' <<<"$result")"
```

The same uniform interface is the intended driver for a future **cross-harness
skill-testing framework**: set up a sandbox, fire one prompt at every harness via
`oneharness run --all`, and assert on the JSON.

### Driving a run from Rust (no `oneharness` process)

A Rust consumer does not have to spawn the CLI and parse its stdout: the whole
run is a call on the engine crate, and it **returns** the report.

```rust
use oneharness_core::io::cancel::CancelToken;
use oneharness_core::io::run::{run, EventSink, RunControls, RunRequest, SinkStep};

let request = RunRequest {
    harness: vec!["claude-code".to_string()],
    prompt: vec!["summarize this repo".to_string()],
    timeout: Some(300),
    ..RunRequest::default()
};

let cancel = CancelToken::new();          // hand a clone to your supervisor
let outcome = run(&request, RunControls { cancel: cancel.clone(), ..Default::default() })?;
println!("{}", outcome.report.results[0].text.as_deref().unwrap_or(""));
# Ok::<(), oneharness_core::errors::OneharnessError>(())
```

`RunRequest` is the `oneharness run` flag surface as plain data (everything
optional; the same `oneharness.toml` / `ONEHARNESS_*` layering applies unless you
set `no_config`). `RunOutcome` carries the `RunReport`, the exit code the CLI
would have returned, whether the run streamed, and the one-line failure summary
the CLI prints to stderr. `Err` means the *request* was refused before anything
spawned — a harness's own failure is always a `RunResult`, never an error.

Four things the CLI does for itself, which an in-process caller now chooses
(three on `RunControls`, the fourth through `run_supervised`):

- **Where events go.** Set `stream: Some(true)` and pass an `EventSink`; its `event`
  method is called as each normalized event arrives, and returning
  `SinkStep::Stop` short-circuits the turn (the CLI's own sink is the one that
  writes the NDJSON protocol to stdout — nothing inside the engine does).
- **How it is cancelled.** Each harness leads its own process group / Job Object,
  so no signal you send your own group reaches one; `RunControls::cancel` is the
  handle that does, tearing the whole tree down and still returning a report with
  `"status": "cancelled"`. Cancel and then *wait for the call to return* — killing
  your own process instead orphans a live, billing harness.
- **Who else owns the harness processes.** `run_supervised(&request, controls,
  Some(&supervisor))` takes a `ProcessSupervisor`, whose `spawning(&mut Command)`
  / `spawned(&Child)` hooks put each harness child into the process group (POSIX)
  or job object (Windows) **you** supervise — the grouping the subprocess hop
  used to provide, without which your activity watchdog cannot see the harness
  subtree as one unit and your own kill does not reap it. Observing hooks change
  nothing else: oneharness still tears the whole descendant tree down. A
  `spawning` hook that re-parents the child's process group takes that tree over
  — oneharness will not signal a group it did not create, since yours may hold
  your own processes, so it then confines its teardown to the direct child. (Its
  own entry point rather than a `RunControls` field: that struct is exhaustively
  constructible, so a field would break every literal already written for a
  capability that is otherwise purely additive.)
- **Whose signals apply.** `RunControls::signal_cancel` is off by default, so the
  engine never takes over your `SIGINT`/`SIGTERM` disposition; the CLI sets it.

Warnings (a history file that could not be opened, a mode that may block) go to
**your** stderr, exactly as they did from the CLI.

## Development

```console
just bootstrap   # toolchain components + every locked install (works from a clean clone)
just check       # the gate over what your change reaches (Nx affected, vs origin/main)
just check all   # the full sweep: every project's format, lint, typecheck, build, test, e2e, coverage
just test        # tests only (affected; `just test all` for every project)
just smoke       # hermetic end-to-end smoke of the built binary
just run -- list # run the CLI through cargo
```

The repository is an [Nx](https://nx.dev) project graph over one Cargo
workspace, one Bun workspace and one uv workspace (`python/`); `bash scripts/nx
show projects` lists the projects, and each one's `project.json` names its
targets.

The gate uses [`just`](https://github.com/casey/just) (pinned in `.tool-versions`
for asdf/mise users) and [`shellcheck`](https://github.com/koalaman/shellcheck)
for the shell scripts; CI installs both, so install `shellcheck`
(`apt-get`/`brew install shellcheck`) to run the full gate locally.

Tests are hermetic: the subprocess path is exercised against a mock harness
fixture (no network, no real CLI), and every adapter's command construction is
pinned with `--print-command` assertions. The gate also runs
`scripts/smoke.sh`, an end-to-end smoke of the *built* binary, and a
local-release installer check that drives `scripts/install.sh` without network.
To exercise the real harnesses you have installed, run `just smoke-live` — it
makes real model calls, skips any harness that isn't installed, and is
intentionally never part of the gate or CI.

Released CLI and SDK consumers can use that same deterministic provider seam;
see [Testing patterns](docs/testing-patterns.md) for the stable `MOCK_*`
contract and CLI, Python, and Node examples.

## Live end-to-end testing

Live variant coverage selects Claude subscription identities with isolated
`CLAUDE_CONFIG_DIR` values and selects API identities for Claude, Codex,
OpenCode, Qwen, and Crush with child-only key injection. A local Goose probe
separately proved its API-key axis and provider/model banner. The suite also masks
ambient keys for subscription runs and live-proves OpenCode child isolation.
Every phase requires both the marker assertion and provider-specific identity
evidence.
Set `OH_E2E_EVIDENCE_FILE` to an external file path when a sanitized
command/assertion transcript is needed; successful runs keep stdout concise and
append the identity evidence to that file.

The extended-adapter CI matrix deliberately omits Qwen 0.21.0 on macOS: its
tool-enabled run exited successfully without the required exact marker (the
same version can treat a marker request as a file-write task), so that platform
cannot satisfy the live contract. It also omits the OpenCode
isolation phase on Windows because the probe's temporary Bash wrapper is not a
native Windows executable and oneharness correctly reports it unavailable.
Linux runs every extended phase; macOS still runs OpenCode and Crush, while
Windows still runs Qwen and Crush. These are matrix selections, not runtime
skips, so `OH_E2E_NO_SKIP=1` remains strict for every selected adapter.

`just smoke-live` is the quick "does any installed harness work" check. The
**per-harness** suite is the allowlister-style counterpart: each
`scripts/e2e-<harness>.sh` drives one *real* harness through `oneharness` with
that provider's model/auth and asserts the JSON contract end to end — it plants
a high-entropy marker, asks the harness (via `oneharness run`) to echo exactly
that marker, and asserts `status == ok`, `exit_code == 0`, and that the marker
surfaced. So a pass means the model genuinely ran, not just that the process
exited. A missing CLI or missing auth is a **skip**, never a failure.

For the sync-capable harnesses (Claude Code, OpenCode, Qwen, Crush, Cursor)
the live check also proves **sync enforcement** end to end: it syncs an
allow + deny policy into the harness's own config file, then drives the real
CLI with `--no-bypass` — the allowed `touch` must execute (the positive
control) and the denied one must not. This is the only tier that can prove a
synced file is *honored*, not merely written; it doubles as the drift alarm
for the encoded config formats.

For **Codex** the same proof runs against Codex started **directly**, the way a
user starts it, rather than through `oneharness run` (`oh_codex_rules_enforce`):
`sync` writes `.codex/rules/oneharness.rules` into a scratch project that a
scratch `CODEX_HOME` trusts (its `auth.json` copied from the existing login —
the user's own `~/.codex` is never written), and each half runs one command
before and after the sync. A synced `denied_tools` `Bash(mkdir <dir>:*)` must refuse
a `mkdir` that ran before it, and a synced `allowed_tools` rule must run a forced
delete that Codex's own dangerous-command check refused before it — spelled
`rm -f <file>` on Linux/macOS and `Remove-Item -Force <file>` on Windows, where
Codex runs commands in PowerShell (whose `rm` alias rejects `-f`) and checks a
rule against the words it parses the `pwsh -Command` script into. Neither
half leans on Codex's OS sandbox, so the proof holds on runners without
unprivileged user namespaces. A model-free phase (`oh_codex_rules_match`) asks
`codex execpolicy check` whether the synced rules match both the POSIX argv and
that Windows argv, so a Linux run proves the Windows match as well.

The live check also proves **hook enforcement** the same way: it syncs a
`[[sync.hooks]]` entry whose command is `oneharness gate <id>` into the harness's own
config, then drives the real CLI under bypass (so the hook is the sole decider)
through a marked command (the gate must block it) and an unmarked one (the gate
must let it run). For **Qwen** the gate is synced with `--global` — Qwen only
fires user-scoped hooks headlessly — which also exercises `sync --global` live.
Two harnesses are excluded by design: **Codex** (`codex exec` loads hooks only
when the invocation opts in with `-c features.hooks=true
--dangerously-bypass-hook-trust` — probe-verified; the `oh_mock_enforce codex`
phase passes those flags and is the live proof its hooks load, so the plain
gate phase stays omitted) and **Copilot** (its project hooks sit behind a
trusted-folder + prompt-mode setup that belongs in allowlister's adapter e2e);
both keep their hermetic install coverage.

Alongside the per-harness checks there is a **per-feature** one for structured
output: `scripts/e2e-schema.sh` (`just live-schema`) drives the real Claude Code
CLI through `oneharness run --schema` and asserts a schema-**valid** round-trip —
it plants a marker, asks for a conforming JSON object carrying it, and checks
`schema_valid == true` with the marker in `.structured`. claude-code is chosen
because it is the one with *native* delivery (`--json-schema` →
`structured_output`); this is the live drift alarm for that flag and field, which
the hermetic suite can only mock. (The portable prompt-based path is harness-
agnostic; any per-harness script can add a live leg by calling
`oh_schema_enforce <id>`.)

```console
just live-claude     # one harness (installs the release binary, runs the live check)
just live-schema     # the structured-output feature (drives claude-code via --schema)
just live-run-allowlist  # the run-level allowed_tools on the real Claude Code, Codex and OpenCode
                         # (a scripted model endpoint: no credentials, no model quota)
just live-all        # every harness + feature in sequence; skips pass, only real failures fail
```

Each harness needs its CLI installed and that provider's auth in the environment:

| harness | install | auth env var(s) |
|---------|---------|-----------------|
| `claude-code` | `npm i -g @anthropic-ai/claude-code` | `CLAUDE_CODE_OAUTH_TOKEN` (or `ANTHROPIC_API_KEY`) |
| `codex` | `npm i -g @openai/codex` | an existing `codex login`, else `OPENAI_API_KEY` |
| `opencode` | `npm i -g opencode-ai` | `ANTHROPIC_API_KEY` (or `OPENAI_API_KEY`) |
| `goose` | [installer](https://block.github.io/goose/docs/getting-started/installation) | `OPENAI_API_KEY` + `GOOSE_PROVIDER`/`GOOSE_MODEL` |
| `qwen` | `npm i -g @qwen-code/qwen-code` | `OPENAI_API_KEY` (+ optional `OPENAI_BASE_URL`) |
| `crush` | `npm i -g @charmland/crush` | `ANTHROPIC_API_KEY` (or `OPENAI_API_KEY`) |
| `copilot` | `npm i -g @github/copilot` | `COPILOT_GITHUB_TOKEN` |
| `cursor` | [installer](https://docs.cursor.com/en/cli/overview) | `CURSOR_API_KEY` |

Per-harness CI workflows (`.github/workflows/e2e-*.yml`) run the same checks,
each gated to the canonical repo and non-fork PRs so secrets are never exposed.
The structured-output feature has its own (`e2e-schema.yml`), reusing the Claude
auth secret. Locally a missing CLI or auth is a clean **skip**, but those
workflows set `OH_E2E_NO_SKIP=1`, which turns any skip into a hard **failure**:
in CI the harness is installed and auth verified up front, so a skip there can
only mean detection/install/spawn silently broke (classically an unresolved npm
`.cmd` shim on Windows) and the job would otherwise go green having run zero
model calls. A genuine per-platform gap is therefore expressed as a matrix
exclude or an `if`-guarded phase, never a runtime skip.
Every workflow runs a `fail-fast: false` matrix across **Linux, macOS, and
Windows** (`ubuntu-latest`, `macos-latest`, `windows-latest`), so the adapter
argv, JSON contract, and sync/hook enforcement are proven on each platform
independently — the scripts run under bash everywhere (Git Bash on Windows),
and the two `curl | bash` installers (cursor, goose) use their PowerShell
equivalents on Windows. A per-harness model can be overridden with
`<HARNESS>_E2E_MODEL` (e.g. `CLAUDE_E2E_MODEL`, `OPENCODE_E2E_MODEL`).

The one per-platform gap is **cursor hook enforcement on Windows**: cursor-agent
builds its hook command as a PowerShell wrapper but executes it through bash
(Git Bash on `PATH`), so the wrapper dies on a syntax error and cursor blocks
every command. This is an [acknowledged cursor-agent bug][cursor-shell-bug] with
no shell flag, config field, or env lever (`$SHELL` and `$COMSPEC` are ignored;
the only workaround is WSL), so that single phase is skipped on `windows-latest`.
Cursor's echo and sync enforcement still run on Windows, and hook enforcement is
still proven on Linux and macOS. Every other harness's hook enforcement runs on
all three platforms.

[cursor-shell-bug]: https://forum.cursor.com/t/agent-cli-on-windows-no-way-to-configure-shell-hardcoded-to-powershell-no-shell-flag-or-config-option/151858

### Secrets

The auth above is managed with [`gh-secrets`](https://github.com/nickderobertis/github-secrets):
[`gh-secrets.json`](gh-secrets.json) is a committed manifest that pulls each
secret from Bitwarden (secure notes) and pushes it to two destinations — a local
`.env` (for `just live-*`) and the repo's GitHub Actions secrets (for the
workflows). `COPILOT_GITHUB_TOKEN` is sourced from the `GH_TOKEN` vault item.

```console
just secrets-sync    # gh-secrets manifest sync: Bitwarden -> .env + GitHub Actions
```

The manifest names *which* secrets go *where*; the values never touch the repo.
`.env` and the sync-state file are gitignored.

`just live-variants` does not globally export keys. It prefers an explicitly
set phase variable, otherwise reads `KEY=VALUE` material from
`$OH_LIVE_AUTH_FILE` (default
`~/.config/oneharness/live-auth.env`, required mode 0600), and passes the value
only to the child phase that needs it. The justfile deliberately has no
`set dotenv-load`: gh-secrets' repo `.env` destination is not automatically
loaded. Likewise, `scripts/e2e-lib.sh`'s `need_env` reads only the current
process environment.

The Codex ChatGPT-subscription phase is local-only and guarded by
`OH_E2E_CODEX_SUBSCRIPTION=1`; interactive `codex login` cannot run in CI. CI
therefore excludes that phase by configuration rather than runtime-skipping
under `OH_E2E_NO_SKIP=1`.

## Releasing

Releases are automated from [conventional commits](https://www.conventionalcommits.org)
by [release-plz](https://release-plz.dev) — do not hand-bump the version or
`CHANGELOG.md`. Land commits on `main` (`feat` → minor, `fix`/`perf` → patch,
`!`/`BREAKING` → major; `docs`/`test`/`chore`/`ci` do not release), and
release-plz opens a `release vX.Y.Z` PR that bumps `Cargo.toml`/`Cargo.lock` and
writes the changelog. That PR auto-merges once the gate is green, then:

1. release-plz tags `vX.Y.Z` and cuts the GitHub Release;
2. that Release fires `.github/workflows/release.yml`, which reads the
   verdict of the full sweep CI ran over the tagged tree — on the release PR,
   whose CI runs the whole gate (`just check all`) where every other PR and
   push runs only what its diff can reach: a failed check job refuses release; only a complete check matrix whose
   jobs successfully swept or whose Mac carrier authorized omission skips
   the release gate; once CI ends, a non-Ubuntu check job without either
   verdict refuses release, and an Ubuntu one alone runs the sweep on the
   Ubuntu release runner. It then
   publishes both Cargo crates idempotently in dependency order
   (`oneharness-core` first, then the `oneharness` binary that depends on it),
   attaches archived, sha256-checksummed binaries for Linux, macOS, and Windows,
   signs each archive with a keyless Sigstore build-provenance attestation and
   publishes its `.sigstore.json` bundle (see
   [Supply-chain verification](#supply-chain-verification)), builds per-platform
   PyPI wheels with maturin and publishes them to
   [PyPI](https://pypi.org/project/oneharness-cli/) via Trusted Publishing, and
   builds the per-platform npm packages and publishes them to
   [npm](https://www.npmjs.com/package/oneharness-cli).

So each release ships five ways: [PyPI](https://pypi.org/project/oneharness-cli/)
(`pip install oneharness-cli`), [npm](https://www.npmjs.com/package/oneharness-cli)
(`npm install -g oneharness-cli`), crates.io (`cargo install oneharness`), the
GitHub Release binaries, and `cargo install --git`. Only the binary gets a
`vX.Y.Z` tag and GitHub Release; `oneharness-core` is published to crates.io and
tagged in its own `oneharness-core-v*` namespace (no GitHub Release) so its
version never collides with the binary's `vX.Y.Z` tags.

PyPI publishing is keyless [Trusted Publishing](https://docs.pypi.org/trusted-publishers/)
(OIDC — no token secret), and stays dormant until the `PYPI_PUBLISH` repo
variable is set to `true`; the wheels still build on every release so a packaging
break surfaces early. Activating it requires the PyPI project `oneharness-cli` to
register this repo's `release.yml` as a Trusted Publisher (no GitHub Actions
environment).

npm packaging mirrors the wheels: maturin's `bindings = "bin"` wraps the prebuilt
binary in per-platform wheels; `scripts/npm-build.mjs` wraps the same binary in
per-platform npm packages (`@oneharness/cli-<platform>-<arch>`), pulled in as
optional dependencies of the `oneharness-cli` launcher so npm installs only the
one matching the host. npm publishing stays dormant until the `NPM_PUBLISH` repo
variable is `true` (the packages still build on every release, so a break
surfaces early) and authenticates with an npm token in the `NPM_TOKEN` secret (an
automation or granular-access token with publish rights to `oneharness-cli` and
the `@oneharness` scope).

Two repo secrets gate the automation (the workflow no-ops until both are set):
`RELEASE_PLZ_TOKEN` (a PAT with `contents: write` + `pull-requests: write`) and
`CARGO_REGISTRY_TOKEN` (a crates.io API token). Creating a GitHub Release by hand
(`gh release create vX.Y.Z`) is the supported fallback if the automation is
wedged; it triggers the same idempotent registry publication and artifact jobs.

## License

MIT — see [LICENSE](LICENSE).
