# Confidentiality domains

A named `domain` seals a configuration. Domain names match `[a-z0-9-]+`. `ONEHARNESS_DOMAIN` applies the same
selection to nested calls. Configuration and `extends` retain their normal
layering. The report schema is 0.19 and history schema is 1.14. Without a domain,
behavior is unchanged apart from schema versions.

A `[domains.NAME]` declaration supplies exactly one absolute `root` or
`root_from` environment variable, and a `key` containing exactly one `keyring`
(service and account), absolute `file`, or `file_from` variable. Optional
`billing` selects `api-key` or `subscription` for every run. `protect` contains
absolute protected paths and defaults to empty. Export kinds are arbitrary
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
Only a harness whose credential oneharness can verify runs sealed, and today
that is Claude Code alone. A sealed run of Codex, OpenCode, Goose, Qwen, Crush,
Copilot or Cursor ends `billing` before any process is spawned, whatever
billing the domain declares (`api-key`, `subscription` or none), builds no
per-run overlay, leaves no live area of its own, and never falls through to a
later chain entry; `domain::billing::prepare` refuses the same variants. The
separate Codex authentication integration replaces Codex's refusal with its
own check.
`domain::billing::prepare` returns child environment for a cleared variant;
interactive Claude sessions use a prompt-less Anthropic `GET /v1/models`
check, with `ONEHARNESS_ANTHROPIC_KEY_CHECK_URL` as its test seam.
The Anthropic key a sealed run checks and hands its child is selected through
the layers an unsealed child's environment is: `[env]`, then
`[harness.<id>.env]`, then the cleared variant's `env_file`, `env` and
`env_from`, then the run's `--env`, the last one naming it winning and the
ambient `ANTHROPIC_API_KEY` used only when none does. A relative `env_file`
resolves against the run's `--cwd` (for `prepare` itself, the process
directory), and one that cannot be read ends the turn `billing`.

Every harness starts with a fresh login-free configuration directory. Child
environments remove `ANTHROPIC_AUTH_TOKEN`, `CLAUDE_CODE_OAUTH_TOKEN`,
`CLAUDE_CODE_USE_BEDROCK`, `CLAUDE_CODE_USE_VERTEX`,
`CLAUDE_CODE_USE_FOUNDRY`, `CODEX_API_KEY`, `CODEX_ACCESS_TOKEN`, and
`OPENAI_BASE_URL`, and set `CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC=1`.
On macOS, the Anthropic key travels by environment, never the Keychain.

Plaintext lives in `<root>/live/<id>`. `Domain::open_live` creates a live area;
`LiveArea` exposes `path`, `tmp`, `harness_dir`, `work_dir`, `child_env`, and
`close`. `child_env` propagates the domain and an internal area reference;
`Domain::inherited_live` accepts only areas under that domain's live directory.
Inherited areas remain owned by their caller; a run removes its own area.
TMPDIR, harness configuration, the four XDG home directories, and the Codex
overlay are inside it, as is a `--control` run's socket, owner-only, whatever
the root's depth: where its address would pass the platform's unix-socket
limit (104 bytes on macOS, 108 on Linux) the run binds it, and `oneharness
interrupt` dials it, through a private alias under `/tmp` (a `0700` directory
holding one symlink) that is removed at once. Routing does not contain an agent's arbitrary tool
writes: the boundary guard and safety instructions do that. **macOS sealed
writes were not measured.** Concurrent adversarial symlink swaps by
another process running as the same user are out of scope: guard rules,
instructions and encryption address this local model, rather than a hard OS
boundary.

Every outward string carries classification and activity only: failure kind,
exit status or signal, identity, kinds, counts, usage and timing. No content,
child output, or path under the root leaves through CLI stdout/stderr,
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
appended line. Key files require Unix mode 0600. OS keyrings use macOS
Keychain, Windows Credential Manager, or Linux Secret Service when available.
`Domain::store` opens the configured backend; `DomainKey::from_bytes` and
`store_with` support a caller-held key. `put(kind,name,bytes)` returns the safe
opaque reference `<domain>:<kind>/<id>`. Each `get(reference,reader)` appends
an audit record with time, reader label, pid and reference, including supplied-key
history reads. A wrong key cannot decrypt.

Before spawn, each run appends its sealed history id to the live area's ledger.
`LiveArea::history_ids` returns these ids, once each. Sessions append encrypted
lines as events arrive, so a running session can be read through domain history.
The boundary's live-history export reads this ledger.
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
support JSON output. The boundary integration adds export, guard and exec;
it owns export policies, cache, guard enforcement and live-history export.
