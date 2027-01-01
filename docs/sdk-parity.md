# CLI ↔ SDK parity

`oneharness` has three consumer surfaces, and they are not the same kind of
thing:

* **Rust** — `oneharness-core` is a real library. A Rust consumer that has to
  spawn the `oneharness` binary and parse its stdout to learn something is the
  gap. Closing it means an entry point that **returns** the value.
* **Python** (`python/oneharness-sdk`) and **TypeScript**
  (`npm/oneharness-sdk`) are typed CLI wrappers. They cannot link a Rust
  library, and the subprocess is not the defect — dropping to raw argv is.
  Closing a gap here means a **typed method** exists, so a caller never
  hand-assembles a command line and never parses stdout itself.

This document is the audit: every capability, every flag, every output field,
every surface. It is generated from
`crates/oneharness-core/src/domain/capability.rs` and the schema bundle (what is
declared) and from each client's own source and checked-in schemas (what is
actually implemented), so a row that says "yes" is a statement about code that
exists.

Regenerate with `just parity-audit`.

## How the coverage is held in place

Three mechanisms, all deriving from the manifest rather than from a list someone
remembers to update:

1. **`tests/capability.rs`** reconciles the manifest against the command tree
   clap actually builds. Every verb must be a capability or carry a written
   reason it is not one; every long flag must be bound to an SDK option, listed
   in the capability's always-sent argv, or declined with a reason. A flag added
   to `src/cli.rs` fails the build until someone decides which of the three it
   is. There is no default and no silence.
2. **`tests/library_surface.rs`** exercises every capability's Rust entry point
   in process — a real config file, real PATH resolution, real probes — with a
   failure path apiece. That is the proof the Rust column is true rather than
   aspirational.
3. **`scripts/check-sdk-coverage.sh`** fails when a capability has no method in
   a language client, reading the declared side from Rust and the defined side
   from each client's own source. The sibling `sdk-check` gates compare schemas
   and types, so they catch a method that *drifted*; this catches the one nobody
   wrote, which is the failure that let five verbs ship uncovered. Its own red
   is behaviorally tested by `scripts/check-sdk-coverage-test.sh` — a gate whose
   entire purpose is to fail is worth nothing unproven.

Which recipe runs each of them is the justfile's to say, not this document's, so
the *Which gate runs them* table below is generated from it. That table is the
one place to look — and to link to — for what a single gate run composes.

## Status

The **Rust core** column is complete: every capability has an
`oneharness-core` entry point that returns what the CLI prints, and
`tests/library_surface.rs` drives each one. In particular
`io::usage::report` is the whole `usage` verb — selection, variant identities,
configured binaries, bounded concurrency, and the single clock read — not just
the single-identity `io::usage::probe` that was already public. A consumer doing
provider health checks (`oneagentgraph/src/health.rs`) can call it directly and
delete its `Command::new(oneharness_bin)`.

The **Python and TypeScript** columns are complete too: every capability has a
typed method, so no consumer of either client has to hand-assemble a command
line or parse stdout for anything the CLI can do. Neither client names a flag of
its own — both render argv from the manifest below (`CAPABILITIES` in
TypeScript, the generated `capabilities.json` in Python) — which is what makes
the per-flag tables a description of both clients at once rather than of one
implementation each.

So there is nothing left uncovered, and no capability is declared deliberately
uncovered: every verb the CLI exposes is worth reaching from a program, which is
what this CLI is for.

## Notes on the deliberately-uncovered

Three kinds of flag are declined rather than bound, each with its reason in the
tables below:

* **`--compact`** and **`--format json`** are always sent on every capability
  whose stdout is a JSON document. The SDKs parse the JSON, so the only sensible
  rendering is the compact one, and the format is stated outright rather than
  left to the CLI's default — which IS the text view: `--format text` is the
  human-readable rendering of data the JSON already carries, which an SDK
  consuming the contract has no use for, and saying `json` on every call is
  what let the CLI's default move to that view without any SDK noticing
  (`--compact` alone also selects `json`, so either flag would do; both are
  sent). `runStream` sends both too: a stream with no `--format` is the
  readable text view, so the NDJSON protocol the SDK parses is asked for by
  name.
* **`--bypass` / `--no-bypass`** are shorthands for `--mode`. One setting with
  two spellings is how a caller ends up passing both, which clap then refuses.

Three verbs' outputs are **text, not a contract**, and the tables say so:
`init` writes a human confirmation line because its deliverable is the file, and
`gate` / `mock` answer with a harness's own native verdict — or with nothing at
all when the call is allowed through. Their typed methods return that text (or
`null`) rather than pretending to have parsed a document.

One option is renamed rather than declined. A TypedDict declares its fields as
class-body annotations, so `sync`'s `--global` cannot be a Python field called
`global` — that is a syntax error, not a field. The generator gives a
keyword-named option the conventional trailing underscore (`global_`) and
`input-keys.json` carries the mapping back, so the CLI still receives its own
spelling and only the Python caller sees the suffix.

One option reaches Rust through an entry point rather than a field. `sync`'s
`--exact` is `exact` in both SDKs, but `SyncRequest` stays as it was (a field
would break every literal already written), so the Rust spelling is
`io::sync::sync_with(&request, SyncMode::Exact)` — which is why `sync_with`,
not `sync`, is the manifest's Rust entry point. Its report is the same on every
surface: each harness's result names every rule it cannot express in
`unmapped_rules` (`{list, rule, reason}` — today Codex's, whose target is its
own execpolicy file, `.codex/rules/oneharness.rules`), and under `exact` the
entries it added and removed in `added_rules` / `removed_rules`. All three are
omitted when empty, and `exact` when false, so an add-only report is unchanged.

<!-- BEGIN GENERATED: capability-tables -->
<!-- Generated by `just parity-audit`. The capability, flag and output rows come
     from `domain::capability::CAPABILITIES` and the schema bundle; the
     Python/TypeScript columns are read from each client's own source and
     checked-in schemas; the gate table is read from the project definitions
     and the justfile's `check` recipe. Edit those, not this block. -->

### Which gate runs them

Read from the project definitions and the justfile's `check` recipe, so
this is the composition a run actually has rather than a second copy of it.
`just check` runs those targets (`format`, `lint`, `typecheck`, `build`, `test`, `e2e`, `coverage`)
on every project a change can reach, and `just check all` on every project;
each row below also runs alone with `bash scripts/nx run-many -p <project> -t <targets>`.

| Project | Targets | What it holds in place |
| --- | --- | --- |
| `oneharness-integration` | `test` | `tests/capability.rs` and `tests/library_surface.rs` |
| `sdk-conformance` | `test` | `tests/sdk_conformance.rs`, `scripts/check-sdk-coverage.sh` and `scripts/check-parity-audit.sh` |
| `node-sdk` | `lint`, `typecheck`, `test`, `e2e` | the TypeScript client's generated-contract drift check, lint, types, unit suite and packaged-CLI e2e (`just sdk-check`) |
| `python-sdk` | `lint`, `typecheck`, `test`, `e2e` | the same for the Python client, on the oldest supported interpreter (`just python-sdk-check`) |

`just parity-audit` regenerates this document; the `check-parity-audit.sh`
run inside `sdk-conformance`'s `test` is what fails when the checked-in copy
no longer matches either source.

### Capabilities

One row per thing the CLI can do. **Rust core** names the `oneharness-core`
entry point a consumer calls instead of spawning the binary; **Python** and
**TypeScript** say whether that client defines the method today.

| Capability | CLI | Rust core | Python | TypeScript | Output |
| --- | --- | --- | --- | --- | --- |
| `domainPut` | `oneharness domain put` | `oneharness_core::io::confidentiality::Domain::put_file` | yes | yes | text (see notes) |
| `domainInit` | `oneharness domain init` | `oneharness_core::io::confidentiality::Domain::init` | yes | yes | `domain_init_report` |
| `domainShow` | `oneharness domain show` | `oneharness_core::io::confidentiality::Domain::declaration` | yes | yes | `domain_declaration` |
| `domainAudit` | `oneharness domain audit` | `oneharness_core::io::confidentiality::Domain::store` | yes | yes | `domain_audit` |
| `domainExport` | `oneharness domain export` | `oneharness_core::io::confidentiality::Domain::export` | yes | yes | `export_verdict` |
| `run` | `oneharness run` | `oneharness_core::io::run::run` | yes | yes | `run_report` |
| `runStream` | `oneharness run` | `oneharness_core::io::run::run` | yes | yes | `run_stream_envelope` (one per line) |
| `list` | `oneharness list` | `oneharness_core::io::registry::list` | yes | yes | `list_report` |
| `detect` | `oneharness detect` | `oneharness_core::io::detect::detect` | yes | yes | `detect_report` |
| `config` | `oneharness config` | `oneharness_core::domain::config::explain` | yes | yes | `config_report` |
| `sync` | `oneharness sync` | `oneharness_core::io::sync::sync_with` | yes | yes | `sync_report` |
| `init` | `oneharness init` | `oneharness_core::io::init::init` | yes | yes | text (see notes) |
| `usage` | `oneharness usage` | `oneharness_core::io::usage::report` | yes | yes | `usage_report` |
| `gate` | `oneharness gate` | `oneharness_core::domain::gate::render_deny` | yes | yes | text (see notes) |
| `mock` | `oneharness mock` | `oneharness_core::domain::mock::decide` | yes | yes | text (see notes) |
| `interrupt` | `oneharness interrupt` | `oneharness_core::io::control::send` | yes | yes | `interrupt_response` |
| `compact` | `oneharness compact` | `oneharness_core::io::compact::compact_session` | yes | yes | `compact_outcome` |
| `sessionContext` | `oneharness session context` | `oneharness_core::io::context::session_context` | yes | yes | `session_context` |
| `history` | `oneharness history show` | `oneharness_core::io::history::read_session_display` | yes | yes | `history_show_entries`; with `domain`, text (`domain_history_lookup`) |
| `historyList` | `oneharness history list` | `oneharness_core::io::history::list_sessions` | yes | yes | `history_list` |
| `historyWatch` | `oneharness history watch` | `oneharness_core::io::history::HistoryWatcher` | yes | yes | `history_stream_envelope` (one per line) |
| `historyClear` | `oneharness history clear` | `oneharness_core::io::history::remove_sessions` | yes | yes | `history_clear_report` |
| `historyMigrate` | `oneharness history migrate` | `oneharness_core::io::history::migrate` | yes | yes | `history_migrate_report` |
| `historyReindex` | `oneharness history reindex` | `oneharness_core::io::history::reindex` | yes | yes | `history_reindex_report` |
| `historyPointers` | `oneharness history pointers` | `oneharness_core::io::history::read_pointers` | yes | yes | `history_pointers` |

### Flags, per capability

Every long flag each verb declares, and the SDK option that renders it. This
is the **declared binding** — what a method must send once it exists — not a
claim that a client implements it; the capability table above is what says
which clients do. `tests/capability.rs` fails if a flag appears in
`src/cli.rs` and in neither column here.

#### `domainPut` — `oneharness domain put`

| CLI flag | SDK option | How it is sent |
| --- | --- | --- |
| _(positional)_ | `name` | positional argument |
| _(positional)_ | `file` | positional argument |
| `--from` | `source` | `--flag VALUE` |
| `--config` | `config` | `--flag VALUE` per element |

#### `domainInit` — `oneharness domain init`

| CLI flag | SDK option | How it is sent |
| --- | --- | --- |
| `--json` | _(always sent)_ | fixed |
| _(positional)_ | `name` | positional argument |
| `--config` | `config` | `--flag VALUE` per element |

#### `domainShow` — `oneharness domain show`

| CLI flag | SDK option | How it is sent |
| --- | --- | --- |
| `--json` | _(always sent)_ | fixed |
| _(positional)_ | `name` | positional argument |
| `--config` | `config` | `--flag VALUE` per element |

#### `domainAudit` — `oneharness domain audit`

| CLI flag | SDK option | How it is sent |
| --- | --- | --- |
| `--json` | _(always sent)_ | fixed |
| _(positional)_ | `name` | positional argument |
| `--config` | `config` | `--flag VALUE` per element |

#### `domainExport` — `oneharness domain export`

| CLI flag | SDK option | How it is sent |
| --- | --- | --- |
| `--json` | _(always sent)_ | fixed |
| `--input` | _(always sent)_ | fixed |
| `--domain` | `domain` | `--flag VALUE` |
| `--kind` | `kind` | `--flag VALUE` |
| `--live-history` | `liveHistory` | `--flag` when true |
| `--config` | `config` | `--flag VALUE` per element |

#### `run` — `oneharness run`

| CLI flag | SDK option | How it is sent |
| --- | --- | --- |
| `--compact` | _(always sent)_ | fixed |
| `--format` | _(always sent)_ | fixed |
| `--no-stream` | _(always sent)_ | fixed |
| `--prompt` | `prompt` | `--flag VALUE` |
| `--prompt` | `batchPrompts` | `--flag VALUE` per element |
| `--prompt-file` | `promptFiles` | `--flag VALUE` per element |
| `--harness` | `harnesses` | `--flag VALUE` per element |
| `--mock-harness` | `mockHarnesses` | `--flag VALUE` per element |
| `--all` | `all` | `--flag` when true (refused beside `harnesses`) |
| `--exclude` | `exclude` | `--flag VALUE` per element |
| `--model` | `models` | `--flag VALUE` per element |
| `--system` | `system` | `--flag VALUE` |
| `--system-file` | `systemFile` | `--flag VALUE` (refused beside `system`) |
| `--reasoning` | `reasoning` | `--flag VALUE` |
| `--resume` | `resume` | `--flag VALUE` |
| `--fork` | `fork` | `--flag` when true |
| `--session` | `session` | `--flag VALUE` |
| `--session-dir` | `sessionDir` | `--flag VALUE` |
| `--control` | `control` | `--flag` when true |
| `--output-format` | `outputFormat` | `--flag VALUE` |
| `--events` | `events` | `--flag` when true |
| `--mock-rules` | `mockRules` | `--flag VALUE` |
| `--spy-file` | `spyFile` | `--flag VALUE` |
| `--schema` | `schema` | `--flag VALUE` |
| `--schema-max-retries` | `schemaMaxRetries` | `--flag VALUE` |
| `--server-overloaded-max-retries` | `serverOverloadedMaxRetries` | `--flag VALUE` |
| `--output-dir` | `outputDir` | `--flag VALUE` |
| `--timeout` | `timeoutSeconds` | `--flag VALUE` |
| `--auto-compact-tokens` | `autoCompactTokens` | `--flag VALUE` |
| `--tool-set` | `toolSet` | `--flag VALUE` per element |
| `--no-skills` | `noSkills` | `--flag` when true |
| `--no-mcp` | `noMcp` | `--flag` when true |
| `--replace-system` | `replaceSystem` | `--flag` when true |
| `--image` | `images` | `--flag VALUE` per element |
| `--require-skill` | `requireSkills` | `--flag VALUE` per element |
| `--cwd` | `cwd` | `--flag VALUE` |
| `--env` | `env` | `--flag KEY=VALUE` per entry |
| `--mode` | `mode` | `--flag VALUE` |
| `--permit-prompts` | `permitPrompts` | `--flag` when true |
| `--config` | `config` | `--flag VALUE` per element (refused beside `noConfig`) |
| `--no-config` | `noConfig` | `--flag` when true |
| `--max-parallel` | `maxParallel` | `--flag VALUE` |
| `--batch-strategy` | `batchStrategy` | `--flag VALUE` |
| `--run-mode` | `runMode` | `--flag VALUE` |
| `--print-command` | `printCommand` | `--flag` when true |
| `--bin` | `bins` | `--flag KEY=VALUE` per entry |
| `--require-available` | `requireAvailable` | `--flag` when true |
| `--history` | `history` | `--flag` when true (refused beside `noHistory`) |
| `--no-history` | `noHistory` | `--flag` when true |
| `--history-dir` | `historyDir` | `--flag VALUE` |
| `--history-pointer-file` | `historyPointerFile` | `--flag VALUE` |
| `--history-name` | `historyName` | `--flag VALUE` |
| `--history-label` | `historyLabels` | `--flag KEY=VALUE` per entry |
| _(after `--`)_ | `passthrough` | appended verbatim |
| `--bypass` | **deliberately none** | `mode: "bypass"` is the same request |
| `--no-bypass` | **deliberately none** | `mode: "default"` is the same request |
| `--stream` | **deliberately none** | `runStream()` is the streaming method; this one returns one report |

#### `runStream` — `oneharness run`

| CLI flag | SDK option | How it is sent |
| --- | --- | --- |
| `--compact` | _(always sent)_ | fixed |
| `--format` | _(always sent)_ | fixed |
| `--stream` | _(always sent)_ | fixed |
| `--prompt` | `prompt` | `--flag VALUE` |
| `--prompt` | `batchPrompts` | `--flag VALUE` per element |
| `--prompt-file` | `promptFiles` | `--flag VALUE` per element |
| `--harness` | `harnesses` | `--flag VALUE` per element |
| `--mock-harness` | `mockHarnesses` | `--flag VALUE` per element |
| `--all` | `all` | `--flag` when true (refused beside `harnesses`) |
| `--exclude` | `exclude` | `--flag VALUE` per element |
| `--model` | `models` | `--flag VALUE` per element |
| `--system` | `system` | `--flag VALUE` |
| `--system-file` | `systemFile` | `--flag VALUE` (refused beside `system`) |
| `--reasoning` | `reasoning` | `--flag VALUE` |
| `--resume` | `resume` | `--flag VALUE` |
| `--fork` | `fork` | `--flag` when true |
| `--session` | `session` | `--flag VALUE` |
| `--session-dir` | `sessionDir` | `--flag VALUE` |
| `--control` | `control` | `--flag` when true |
| `--output-format` | `outputFormat` | `--flag VALUE` |
| `--events` | `events` | `--flag` when true |
| `--mock-rules` | `mockRules` | `--flag VALUE` |
| `--spy-file` | `spyFile` | `--flag VALUE` |
| `--schema` | `schema` | `--flag VALUE` |
| `--schema-max-retries` | `schemaMaxRetries` | `--flag VALUE` |
| `--server-overloaded-max-retries` | `serverOverloadedMaxRetries` | `--flag VALUE` |
| `--output-dir` | `outputDir` | `--flag VALUE` |
| `--timeout` | `timeoutSeconds` | `--flag VALUE` |
| `--auto-compact-tokens` | `autoCompactTokens` | `--flag VALUE` |
| `--tool-set` | `toolSet` | `--flag VALUE` per element |
| `--no-skills` | `noSkills` | `--flag` when true |
| `--no-mcp` | `noMcp` | `--flag` when true |
| `--replace-system` | `replaceSystem` | `--flag` when true |
| `--image` | `images` | `--flag VALUE` per element |
| `--require-skill` | `requireSkills` | `--flag VALUE` per element |
| `--cwd` | `cwd` | `--flag VALUE` |
| `--env` | `env` | `--flag KEY=VALUE` per entry |
| `--mode` | `mode` | `--flag VALUE` |
| `--permit-prompts` | `permitPrompts` | `--flag` when true |
| `--config` | `config` | `--flag VALUE` per element (refused beside `noConfig`) |
| `--no-config` | `noConfig` | `--flag` when true |
| `--max-parallel` | `maxParallel` | `--flag VALUE` |
| `--batch-strategy` | `batchStrategy` | `--flag VALUE` |
| `--run-mode` | `runMode` | `--flag VALUE` |
| `--print-command` | `printCommand` | `--flag` when true |
| `--bin` | `bins` | `--flag KEY=VALUE` per entry |
| `--require-available` | `requireAvailable` | `--flag` when true |
| `--history` | `history` | `--flag` when true (refused beside `noHistory`) |
| `--no-history` | `noHistory` | `--flag` when true |
| `--history-dir` | `historyDir` | `--flag VALUE` |
| `--history-pointer-file` | `historyPointerFile` | `--flag VALUE` |
| `--history-name` | `historyName` | `--flag VALUE` |
| `--history-label` | `historyLabels` | `--flag KEY=VALUE` per entry |
| _(after `--`)_ | `passthrough` | appended verbatim |
| `--bypass` | **deliberately none** | `mode: "bypass"` is the same request |
| `--no-bypass` | **deliberately none** | `mode: "default"` is the same request |
| `--no-stream` | **deliberately none** | this method streams by definition, so the negative half cannot apply |

#### `list` — `oneharness list`

| CLI flag | SDK option | How it is sent |
| --- | --- | --- |
| `--compact` | _(always sent)_ | fixed |
| `--format` | _(always sent)_ | fixed |

#### `detect` — `oneharness detect`

| CLI flag | SDK option | How it is sent |
| --- | --- | --- |
| `--compact` | _(always sent)_ | fixed |
| `--format` | _(always sent)_ | fixed |
| `--harness` | `harnesses` | `--flag VALUE` per element |
| `--all` | `all` | `--flag` when true (refused beside `harnesses`) |
| `--exclude` | `exclude` | `--flag VALUE` per element |
| `--bin` | `bins` | `--flag KEY=VALUE` per entry |
| `--config` | `config` | `--flag VALUE` per element (refused beside `noConfig`) |
| `--no-config` | `noConfig` | `--flag` when true |
| `--require-available` | `requireAvailable` | `--flag` when true |

#### `config` — `oneharness config`

| CLI flag | SDK option | How it is sent |
| --- | --- | --- |
| `--compact` | _(always sent)_ | fixed |
| `--format` | _(always sent)_ | fixed |
| `--cwd` | `cwd` | `--flag VALUE` |
| `--config` | `config` | `--flag VALUE` per element (refused beside `noConfig`) |
| `--no-config` | `noConfig` | `--flag` when true |

#### `sync` — `oneharness sync`

| CLI flag | SDK option | How it is sent |
| --- | --- | --- |
| `--compact` | _(always sent)_ | fixed |
| `--format` | _(always sent)_ | fixed |
| `--cwd` | `cwd` | `--flag VALUE` |
| `--harness` | `harnesses` | `--flag VALUE` per element |
| `--check` | `check` | `--flag` when true |
| `--exact` | `exact` | `--flag` when true |
| `--global` | `global` | `--flag` when true |
| `--config` | `config` | `--flag VALUE` per element (refused beside `noConfig`) |
| `--no-config` | `noConfig` | `--flag` when true |

#### `init` — `oneharness init`

| CLI flag | SDK option | How it is sent |
| --- | --- | --- |
| _(positional)_ | `path` | positional argument |
| `--force` | `force` | `--flag` when true |

#### `usage` — `oneharness usage`

| CLI flag | SDK option | How it is sent |
| --- | --- | --- |
| `--compact` | _(always sent)_ | fixed |
| `--format` | _(always sent)_ | fixed |
| `--harness` | `harnesses` | `--flag VALUE` per element |
| `--all` | `all` | `--flag` when true (refused beside `harnesses`) |
| `--exclude` | `exclude` | `--flag VALUE` per element |
| `--bin` | `bins` | `--flag KEY=VALUE` per entry |
| `--cwd` | `cwd` | `--flag VALUE` |
| `--timeout` | `timeoutSeconds` | `--flag VALUE` |
| `--config` | `config` | `--flag VALUE` per element (refused beside `noConfig`) |
| `--no-config` | `noConfig` | `--flag` when true |

#### `gate` — `oneharness gate`

| CLI flag | SDK option | How it is sent |
| --- | --- | --- |
| _(positional)_ | `harness` | positional argument |
| `--deny-if-contains` | `denyIfContains` | `--flag VALUE` |
| `--reason` | `reason` | `--flag VALUE` |

#### `mock` — `oneharness mock`

| CLI flag | SDK option | How it is sent |
| --- | --- | --- |
| _(positional)_ | `harness` | positional argument |
| `--rules` | `rules` | `--flag VALUE` |
| `--spy-file` | `spyFile` | `--flag VALUE` |

#### `interrupt` — `oneharness interrupt`

| CLI flag | SDK option | How it is sent |
| --- | --- | --- |
| `--compact` | _(always sent)_ | fixed |
| `--format` | _(always sent)_ | fixed |
| `--session` | `session` | `--flag VALUE` |
| `--input` | `input` | `--flag VALUE` |
| `--session-dir` | `sessionDir` | `--flag VALUE` |
| `--cwd` | `cwd` | `--flag VALUE` |

#### `compact` — `oneharness compact`

| CLI flag | SDK option | How it is sent |
| --- | --- | --- |
| `--compact` | _(always sent)_ | fixed |
| `--format` | _(always sent)_ | fixed |
| `--session` | `session` | `--flag VALUE` |
| `--session-dir` | `sessionDir` | `--flag VALUE` |
| `--harness` | `harness` | `--flag VALUE` |
| `--cwd` | `cwd` | `--flag VALUE` |
| `--model` | `model` | `--flag VALUE` |
| `--timeout` | `timeoutSeconds` | `--flag VALUE` |
| `--env` | `env` | `--flag KEY=VALUE` per entry |
| `--bin` | `bins` | `--flag KEY=VALUE` per entry |
| `--config` | `config` | `--flag VALUE` per element (refused beside `noConfig`) |
| `--no-config` | `noConfig` | `--flag` when true |

#### `sessionContext` — `oneharness session context`

| CLI flag | SDK option | How it is sent |
| --- | --- | --- |
| `--compact` | _(always sent)_ | fixed |
| `--format` | _(always sent)_ | fixed |
| `--session` | `session` | `--flag VALUE` |
| `--cwd` | `cwd` | `--flag VALUE` |
| `--session-dir` | `sessionDir` | `--flag VALUE` |
| `--config` | `config` | `--flag VALUE` per element (refused beside `noConfig`) |
| `--no-config` | `noConfig` | `--flag` when true |

#### `history` — `oneharness history show`

| CLI flag | SDK option | How it is sent |
| --- | --- | --- |
| `--compact` | _(always sent)_ | fixed |
| `--format` | _(always sent)_ | fixed |
| `--domain` | `domain` | `--flag VALUE` |
| _(positional)_ | `session` | positional argument (suppressed by `last`) |
| `--last` | `last` | `--flag` when true |
| `--all` | `all` | `--flag` when true |
| `--project` | `project` | `--flag VALUE` (refused beside `allProjects`) |
| `--all-projects` | `allProjects` | `--flag` when true |
| `--days` / `--since` / `--all-time` | `window` | one of them: `{"recent": {"days": N}}` as `--days N`, `{"since": D}` as `--since D`, `"allTime"` as `--all-time` |
| `--history-dir` | `historyDir` | `--flag VALUE` |
| `--config` | `config` | `--flag VALUE` per element (refused beside `noConfig`) |
| `--no-config` | `noConfig` | `--flag` when true |

#### `historyList` — `oneharness history list`

| CLI flag | SDK option | How it is sent |
| --- | --- | --- |
| `--compact` | _(always sent)_ | fixed |
| `--format` | _(always sent)_ | fixed |
| `--variant` | `variant` | `--flag VALUE` |
| `--project` | `project` | `--flag VALUE` (refused beside `allProjects`) |
| `--all-projects` | `allProjects` | `--flag` when true |
| `--days` / `--since` / `--all-time` | `window` | one of them: `{"recent": {"days": N}}` as `--days N`, `{"since": D}` as `--since D`, `"allTime"` as `--all-time` |
| `--history-dir` | `historyDir` | `--flag VALUE` |
| `--config` | `config` | `--flag VALUE` per element (refused beside `noConfig`) |
| `--no-config` | `noConfig` | `--flag` when true |

#### `historyWatch` — `oneharness history watch`

| CLI flag | SDK option | How it is sent |
| --- | --- | --- |
| `--format` | _(always sent)_ | fixed |
| `--after` | `after` | `--flag VALUE` (refused beside `window`) |
| `--label` | `labels` | `--flag KEY=VALUE` per entry |
| `--variant` | `variant` | `--flag VALUE` |
| `--session` | `session` | `--flag VALUE` |
| `--project` | `project` | `--flag VALUE` (refused beside `allProjects`) |
| `--all-projects` | `allProjects` | `--flag` when true |
| `--history-dir` | `historyDir` | `--flag VALUE` |
| `--events` | `events` | `--flag` when true |
| `--days` / `--since` / `--all-time` | `window` | one of them: `{"recent": {"days": N}}` as `--days N`, `{"since": D}` as `--since D`, `"allTime"` as `--all-time` |
| `--config` | `config` | `--flag VALUE` per element (refused beside `noConfig`) |
| `--no-config` | `noConfig` | `--flag` when true |

#### `historyClear` — `oneharness history clear`

| CLI flag | SDK option | How it is sent |
| --- | --- | --- |
| `--compact` | _(always sent)_ | fixed |
| `--format` | _(always sent)_ | fixed |
| `--project` | `project` | `--flag VALUE` (refused beside `allProjects`) |
| `--all-projects` | `allProjects` | `--flag` when true |
| `--yes` | `yes` | `--flag` when true |
| `--history-dir` | `historyDir` | `--flag VALUE` |
| `--config` | `config` | `--flag VALUE` per element (refused beside `noConfig`) |
| `--no-config` | `noConfig` | `--flag` when true |

#### `historyMigrate` — `oneharness history migrate`

| CLI flag | SDK option | How it is sent |
| --- | --- | --- |
| `--compact` | _(always sent)_ | fixed |
| `--format` | _(always sent)_ | fixed |
| `--history-dir` | `historyDir` | `--flag VALUE` |
| `--config` | `config` | `--flag VALUE` per element (refused beside `noConfig`) |
| `--no-config` | `noConfig` | `--flag` when true |

#### `historyReindex` — `oneharness history reindex`

| CLI flag | SDK option | How it is sent |
| --- | --- | --- |
| `--compact` | _(always sent)_ | fixed |
| `--format` | _(always sent)_ | fixed |
| `--history-dir` | `historyDir` | `--flag VALUE` |
| `--config` | `config` | `--flag VALUE` per element (refused beside `noConfig`) |
| `--no-config` | `noConfig` | `--flag` when true |

#### `historyPointers` — `oneharness history pointers`

| CLI flag | SDK option | How it is sent |
| --- | --- | --- |
| `--compact` | _(always sent)_ | fixed |
| `--format` | _(always sent)_ | fixed |
| _(positional)_ | `file` | positional argument |

### Output contracts, field by field

One row per document the CLI prints. **Fields** are the ones on the document
itself, past any array or union wrapper; **all** counts every field reachable
through it, nested ones included, and that whole set is what the coverage
marks are computed over — a nested field a client's bundle is missing shows
up here as surely as a top-level one.

There is one source: `sdk_schema::bundle` generates the Rust type's schema,
and each client checks in what it was handed. **Rust core** returns the typed
value itself, so it carries every field by construction. Neither client
strips what it validates, so an additive field a newer CLI emits reaches a
caller rather than being dropped.

| Output | Fields on the document | All | Rust core | Python | TypeScript |
| --- | --- | --- | --- | --- | --- |
| `domain_init_report` | `domain`, `initialized` | 2 | yes | yes | yes |
| `domain_declaration` | `billing`, `export`, `files`, `harness_billing`, `key`, `network`, `protect`, `root`, `root_from`, `skills` | 21 | yes | yes | yes |
| `domain_audit` | `at`, `membership`, `outcome`, `pid`, `reader`, `ref`, `run_id`, `session` | 8 | yes | yes | yes |
| `export_verdict` | `checks`, `verdict` | 3 | yes | yes | yes |
| `run_report` | `batch`, `bypass_permissions`, `config_files`, `control`, `dry_run`, `fallback`, `fork`, `history_file`, `mock_rules`, `model`, `models`, `oneharness_version`, `permission_mode`, `prompt`, `results`, `resume`, `schema`, `schema_max_retries`, `schema_version`, `session`, `spy_file` | 113 | yes | yes | yes |
| `run_stream_envelope` | `domain`, `event`, `harness_id`, `history_dir`, `history_id`, `history_project`, `history_session`, `reindex`, `report`, `type` | 121 | yes | yes | yes |
| `list_report` | `harnesses`, `schema_version` | 46 | yes | yes | yes |
| `detect_report` | `detected`, `schema_version` | 7 | yes | yes | yes |
| `config_report` | `all`, `allowed_tools`, `answer_settings`, `auto_compact_tokens`, `bypass`, `config_files`, `domain`, `domain_replacements`, `domains`, `env`, `exclude`, `harness`, `harnesses`, `history`, `history_dir`, `history_file_changes`, `history_labels`, `history_pointer_file`, `load_mcp`, `load_skills`, `max_parallel`, `mode`, `model`, `models`, `output_format`, `reasoning`, `replace_system`, `require_available`, `run_mode`, `schema_file`, `schema_max_retries`, `schema_version`, `server_overloaded_max_retries`, `stream`, `sync`, `system`, `timeout`, `tool_set` | 85 | yes | yes | yes |
| `sync_report` | `check`, `config_files`, `exact`, `results`, `schema_version` | 18 | yes | yes | yes |
| `usage_report` | `identities`, `observed_at`, `schema_version` | 42 | yes | yes | yes |
| `interrupt_response` | `error`, `mechanism`, `ok`, `reason`, `redirected`, `v` | 6 | yes | yes | yes |
| `compact_outcome` | `context_tokens_after`, `context_tokens_before`, `error`, `harness`, `schema_version`, `session`, `status`, `token`, `usage` | 14 | yes | yes | yes |
| `session_context` | `context_tokens`, `harness`, `reason`, `schema_version`, `session`, `status`, `token` | 7 | yes | yes | yes |
| `history_show_entries` | `events`, `harness`, `run_id`, `type` | 58 | yes | yes | yes |
| `history_list` | `harnesses`, `id`, `labels`, `name`, `path`, `project`, `record_count`, `running`, `started` | 9 | yes | yes | yes |
| `history_stream_envelope` | `line`, `record`, `type` | 61 | yes | yes | yes |
| `history_clear_report` | `dry_run`, `files`, `hint`, `removed`, `would_remove` | 5 | yes | yes | yes |
| `history_migrate_report` | `files`, `files_processed` | 6 | yes | yes | yes |
| `history_reindex_report` | `entries_added`, `files_read`, `segments`, `unreadable` | 8 | yes | yes | yes |
| `history_pointers` | `pointers`, `skipped` | 16 | yes | yes | yes |

<!-- END GENERATED: capability-tables -->

## Session context

`sessionContext` (`oneharness session context --session NAME [--cwd DIR]
[--session-dir DIR] [--config FILE]... [--no-config]`; Rust
`io::context::session_context`) is the read-only companion of `compact`: it
answers whether a named session's conversation can still be resumed and how
large its context is, writing nothing.

- **Statuses.** `resumable` when the conversation the record names is still in
  the harness's store; `not-resumable` when nothing is recorded for the name in
  `cwd`, the transcript or rollout is gone, or the record belongs to a harness
  other than Claude Code or Codex. `reason` says which.
- **Context size.** `context_tokens` is the size at the last model call:
  Claude Code's last assistant message's input + cache-read + cache-write
  tokens, from its transcript in the `cwd` project directory of its config
  directory; Codex's last `token_count` event's
  `info.last_token_usage.input_tokens` (which already counts its cached
  tokens), from the thread's rollout. `null`, with a `reason`, when it cannot
  be read; the status is then still `resumable`.
- **Exit codes.** `0` for both statuses, so the SDK methods return either as an
  answer; `2` for a refused invocation, which the SDKs raise.

Both of its additions stay inside the published crates' current minor line:
`session` joins the clap tree through the builder rather than as a new
`Command` variant, and the schema bundle emits `session_context_options` and
`session_context` from its hand-written `Serialize` rather than as new
`SdkSchemaBundle` fields — each of those would be a breaking change to a public
type.

## Prompt delivery

CLI and SDK runs always deliver user and supplied system text outside the child
argv, regardless of size. Claude Code receives user text on stdin and system
text via a private `--append-system-prompt-file`; the other seven harnesses fold
nonempty system text into the stdin or control turn (`system + "\n\n" + user`). Goose
therefore loses native system-slot priority. Mode, schema and retry additions
retain their assembly. Control uses its first protocol frame or HTTP payload.
Dry runs show these routes without spawning or writing prompt files;
`<private-system-prompt-file>` is symbolic. The report shape is unchanged.

## Required skills

`requireSkills` (Node) / `require_skills` (Python) is `--require-skill NAME`,
once per element, and `RunRequest::required_skills` in Rust. It has no
`oneharness.toml` key and no `ONEHARNESS_*` variable, so it reaches a run only
through the request.

- **Lookup.** Each name follows the Agent Skills rule (1 to 64 characters of
  `a-z` and `0-9`, single hyphens only between them). From the run's `cwd` up
  to the repository root (the nearest ancestor with a `.git` entry, or `cwd`
  alone without one), each directory is checked for
  `.agents/skills/NAME/SKILL.md`, then `.claude/skills/NAME/SKILL.md`; the
  first regular file wins. Rust exposes the lookup itself as
  `oneharness_core::skills::locate`, returning a `LocatedSkill` or a
  `SkillLookupError`.
- **Refusal.** An invalid name, a skill found nowhere, or an unreadable or
  non-UTF-8 `SKILL.md` is a usage error (exit 2) before anything spawns; its
  stderr names the skill and, when not found, every path searched. The SDKs
  raise it as `OneHarnessProcessError` with that stderr; Rust returns
  `OneharnessError::RequiredSkill` carrying the `SkillLookupError`. A harness
  with no channel for a skill is a `skipped` result with `failure_kind:
  "unsupported_input"` and `failure_kind_source: "request:required_skills"`;
  every registered harness has one (`supports_required_skills` in `list`).
- **Delivery record.** Each result that ran carries `skills` (`RunResult.skills`,
  omitted when empty): per skill, in request order, its `name`, the absolute
  `skill_md` path, the lowercase hex `sha256` of that file, and `delivery` —
  `system` (Claude Code's system text, or a replacing system file under
  `replaceSystem`), `prompt` (folded into the user turn), or `session` (a
  resumed session already held that skill). Report schema 0.17 adds the field;
  the history record carries it from history schema 1.13.
