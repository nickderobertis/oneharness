# Testing patterns

## Replace only the paid provider

Use the deterministic harness when a test needs the real oneharness CLI, adapter
argv, subprocess handling, parsing, and SDK contract but not a model's judgment.
It is fast, offline, and deterministic. It differs from `oneharness mock` and
`run --mock-rules`, which mock tool calls while still using a real model.

The responder ships inside the main executable as `oneharness mock-harness`.
`run --mock-harness ID` selects it and supplies adapter argv automatically:

```sh
MOCK_STDOUT='{"result":"fixed answer"}' \
  oneharness run --harness claude-code --mock-harness claude-code \
  --prompt 'ignored by the fake provider' --compact
```

```python
from oneharness_sdk import OneHarness

report = await OneHarness().run_mock(
    "claude-code", {"prompt": "deterministic", "mode": "bypass"},
    {"stdout": '{"result":"fixed answer"}', "exit_code": 0, "latency_ms": 5},
)
```

```ts
import { OneHarness } from "@oneharness/sdk";

const report = await new OneHarness().runMock(
  "claude-code", { prompt: "deterministic", mode: "bypass" },
  { stdout: '{"result":"fixed answer"}', exitCode: 0, latencyMs: 5 },
);
```

### Environment contract

| Variable | Behavior |
| --- | --- |
| `MOCK_STDOUT` | Exact stdout bytes; defaults to `{"result":"mock ok"}`. |
| `MOCK_BILLING_TRANSCRIPT` | With `MOCK_BILLING_ACCOUNT`, write these native transcript bytes to `$CLAUDE_CONFIG_DIR/session.jsonl` after accepting the user frame, separately from stdout. |
| `MOCK_STDERR` | Exact stderr bytes. |
| `MOCK_EXIT` | Exit code; defaults to `0`. |
| `MOCK_OUTPUT_GATE` | Wait before output until this path exists, failing after 30 seconds. |
| `MOCK_SLEEP_MS` | Delay before output/exit, in milliseconds. |
| `MOCK_ARGV_FILE` | Write argv, one argument per line, to this path. |
| `MOCK_INPUT_FILE` | Write `{"argv":[…],"stdin":"…"}` here, byte-exact, before answering. |
| `MOCK_ECHO_PWD` | Emit `PWD=<inherited PWD>` and exit. |
| `MOCK_ECHO_ENV` | Emit the named environment variable and value, then exit. |
| `MOCK_ENV_FILE` | Write the whole inherited environment here as one JSON object, before answering. |
| `MOCK_CLAUDE_SESSIONS` | Act like Claude Code keeping transcripts under `$CLAUDE_CONFIG_DIR/projects/<dir>/`, `<dir>` being the working directory with every character that is not an ASCII letter or digit made `-`: `-p` starts or `--resume`s one and answers `context: [...]` (the prompts the conversation carries), recording its one call's usage on an assistant message (input 3, cache-read 1000×n, cache-write 100+n on the nth call) and in its result's `usage`; `-p /compact --resume ID --fork-session` writes a compacted fork and replays the captured compaction (without `--fork-session`, it compacts in place). |
| `MOCK_CODEX_SESSIONS` | The same for codex under `$CODEX_HOME/sessions/`: `exec [resume ID]` appends the turn and the captured per-call `token_count` events; a stdio `app-server` answers `thread/fork` and `thread/compact/start`. |
| `MOCK_COMPACT_BEGUN` | With either, a compaction writes part of its rewrite, writes its pid to this path, then holds until killed — the compaction a caller cancels mid-rewrite. |
| `MOCK_CAT_FILE` | Emit the current contents of this file and exit. |
| `MOCK_CAT_ARG_AFTER` | Find this argv flag, emit the file named by its next argument, and exit. |
| `MOCK_ECHO_STDIN` | Copy stdin verbatim to stdout and exit. |
| `MOCK_CAPTURE_DELIVERY` | Read stdin and Claude's native system file, emit `{stdin, system, system_path, argv}` as JSON, and exit. |
| `MOCK_DELIVERY_FILE` | Append that delivery record as one JSON line, then continue normal scripted output (including retries). |
| `MOCK_SYSTEM_FILE_RECORD` | Record `{path, contents}` for Claude's native system file before starting a control protocol. |
| `MOCK_SETTINGS_RECORD` | Record what the per-run file after `--settings` held while the harness ran, on a sealed turn too. |
| `MOCK_SEALED_RECORD` | Append one JSON line per invocation of what a sealed child is handed: `argv`, `cwd`, its home, git identity and configuration variables, the `--settings` document, and what its configuration directory and `$HOME` hold while it runs. |
| `MOCK_CRUSH_HTTP_LOG` | On Unix, serve the Crush HTTP workspace/session/turn protocol on the launched socket and record each request as `{path, body}`. |
| `MOCK_CRUSH_STORE` | Keep a crush-style session store in this directory (or the argv's `-D`/`--data-dir`): a `run` records its turn with `MOCK_CRUSH_REPLY` as the whole reply (a JSON array of strings is several assistant messages around tool calls) while stdout stays `MOCK_STDOUT`, and `session list --json` / `session show <id> --json` print it as crush does. `MOCK_CRUSH_STORE_READ=fail` makes every `session` read fail like an unopenable store; `=malformed` prints the document cut off mid-JSON; `=bad-id` / `=bad-time` list one session whose id or creation time is invalid; `=silent-fail` exits 1 with nothing on stderr. `-c`/`--cwd` moves the store to `<cwd>/.crush`, crush's default. The run stores the prompt as crush does (piped stdin, a blank line, the positionals), which is how oneharness tells its session apart. A concurrent session is a second real `oneharness run` on the same store, made while the first waits at `MOCK_OUTPUT_GATE` (which opens after the turn is recorded). |
| `MOCK_LONG_RECEIPT` | Answer the live delivery helper's inert marker turns; `MOCK_LONG_OMIT_USER` / `MOCK_LONG_OMIT_SYSTEM` deliberately omit a marker to verify failure detection. |
| `MOCK_ATTEMPT_FILE` | Increment a counter file and prefer `MOCK_STDOUT_<n>` for that 1-based attempt. |
| `MOCK_STDOUT_<n>` | Attempt-specific stdout used with `MOCK_ATTEMPT_FILE`. |
| `MOCK_STREAM_DELAY_MS` | Emit one line at a time with this delay; in chunk mode, delay between chunks. |
| `MOCK_STREAM_CHUNK_BYTES` | Emit stdout in fixed-size byte chunks; must be positive. |
| `MOCK_FAIL_IF_MODEL` | Exit `1` when argv selects this model. |
| `MOCK_FAIL_STDERR` | Error for `MOCK_FAIL_IF_MODEL`; defaults to model-not-found text. |
| `MOCK_LOG_FILE` | Append `S`/`E` scheduling lines and `COMPLETE` after a completed stream. |
| `MOCK_NATIVE_GRANDCHILD_MS` | Launch a native descendant for this many milliseconds. |
| `MOCK_TICK_FILE` | In native-descendant mode, append one byte per tick. |
| `MOCK_CODEX_PLUGINS_LOG` | Record what each `exec`/`app-server` launch did about Codex plugins, one JSON line per launch; the fields and the feature resolution are documented in the header of `tests/support/mock_harness.rs`. |
| `MOCK_CODEX_VERSION` | Answer `--version` as `codex-cli <it>` and stamp the catalog cache with it; unset, `--version` names no Codex version, so oneharness keeps no shared catalog for the mock. |
| `MOCK_CLAUDE_VERSION` | Answer `--version` as Claude Code `<it>` (`<it> (Claude Code)`), the release a sealed Claude Code turn is held to. |
| `MOCK_CODEX_CATALOG_LOG` | Act like Codex about its model catalog (fetch into `$CODEX_HOME/models_cache.json` unless started with `-c model_catalog_json=`) and record each `exec`/`app-server` launch, one JSON line each; `MOCK_CODEX_CATALOG_FETCH_MS` and `MOCK_CODEX_CATALOG_FAULT` (`fail`, `hang`) shape the fetch. Fields in the header of `tests/support/mock_harness.rs`. |

A `--control` Codex turn under `--mock-harness codex` runs on the mock's
app-server, which reports the token usage `MOCK_STDOUT` carries (Codex exec's
`turn.completed` `usage`, or a top-level `usage` object) the way real Codex does,
on `thread/tokenUsage/updated`. So the stdout that gives an exec turn a measured
`usage` gives a controlled turn the same one, in the report and its history, and
a budget asserted over either holds over both.

The SDK helpers cover stdout, stderr, exit, and latency. Put advanced variables
in the run options' `env` map; explicit helper script values take precedence.

`MOCK_ATTEMPT_FILE` sequences invocations across process boundaries: each new
mock responder reads and increments the shared file before choosing
`MOCK_STDOUT_1`, `MOCK_STDOUT_2`, and so on. This lets a sequential multi-party
test give an agent and its judge different adapter-shaped responses even when
both inherit one process-wide environment. Give both oneharness invocations the
same counter path and numbered responses; the first can select one harness with
`--mock-harness` and the second another. The SDKs expose the same mechanism
through the run options' `env` map.

The counter orders invocations; it does not route by harness id. Do not use it
to assign identities inside one parallel multi-harness invocation, where launch
order is intentionally unspecified.

This deterministic responder replaces a whole paid provider process while
retaining oneharness's real adapter argv and parsing. In contrast,
`oneharness mock` and `run --mock-rules` intercept individual tool calls made by
a real model; the statement that whole-harness mocking is out of scope for that
hook feature does not apply to `run --mock-harness`.
