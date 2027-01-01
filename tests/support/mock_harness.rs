// llmlint: ignore-file[comments_earn_their_place] Contradictory rules leave no arrangement that passes both: run 20260730T015003Z-03f66 rejected usage prose duplicated from `docs/harness-usage.md`, and run 20260730T022546Z-ea300 rejected the requested deferral to that document.
//! The deterministic harness responder shared by the shipped CLI and test fixture.
//!
//! A fake harness binary the e2e tests drive via a `--bin` override, so the
//! spawn / capture / parallel / parse path is exercised hermetically and
//! cross-platform — no real CLI, no network. The responder ships as
//! `oneharness mock-harness`; the separate fixture binary remains feature-gated.
//!
//! Behavior is scripted entirely through environment variables:
//!   MOCK_STDOUT     bytes written to stdout (default: a JSON `result` doc)
//!   MOCK_STDERR     bytes written to stderr
//!   MOCK_EXIT       process exit code (default: 0)
//!   `MOCK_EXIT_<n>` with MOCK_ATTEMPT_FILE, process exit code for attempt n
//!   MOCK_EXIT_MARK  once the answer is written, hold the exit — the work an
//!                   exit does (under coverage, writing the profile) — until a
//!                   TERM arrives, then write `exited` to this path and exit,
//!                   so a test sees a TERM land mid-exit and that exit still
//!                   run to its end (Unix; elsewhere it is written at once)
//!   MOCK_OUTPUT_GATE path that must exist before output (bounded to 30s)
//!   MOCK_SLEEP_MS   milliseconds to sleep before exiting (to force a timeout)
//!   MOCK_BILLING_TRANSCRIPT with MOCK_BILLING_ACCOUNT, write native transcript
//!                   bytes to CLAUDE_CONFIG_DIR/session.jsonl after the user frame.
//!                   With MOCK_TURN_LOG, the answered handshake is followed by
//!                   the controlled turn instead of one reply, so a gated run
//!                   can be interrupted; MOCK_SYSTEM_FILE_RECORD is honoured
//!                   before the handshake.
//!   MOCK_BILLING_UNANSWERED with MOCK_BILLING_ACCOUNT, read the handshake and
//!                   never answer it, staying alive until stdin closes; a user
//!                   frame sent anyway is appended to MOCK_BILLING_INPUT.
//!   (`login --with-api-key`)  act like **`codex login`**: read the key from
//!                   stdin, store `{"auth_mode":"apikey","OPENAI_API_KEY":key}`
//!                   (MOCK_CODEX_LOGIN_AUTH, a JSON object, merged over it, a
//!                   null removing its field; MOCK_CODEX_LOGIN_AUTH_RAW, the
//!                   file's whole text instead) in `$CODEX_HOME/auth.json`,
//!                   prepend MOCK_CODEX_LOGIN_CONFIG to `$CODEX_HOME/config.toml`
//!                   (MOCK_CODEX_LOGIN_CONFIG_RAW, its whole text instead),
//!                   write MOCK_CODEX_LOGIN_STDOUT /
//!                   MOCK_CODEX_LOGIN_STDERR, append the argv as one JSON line
//!                   to MOCK_CODEX_LOGIN_LOG, and exit MOCK_CODEX_LOGIN_EXIT
//!                   (default 0); with MOCK_CODEX_LOGIN_AUTH_LINK the login is
//!                   stored beside the home (or at MOCK_CODEX_LOGIN_AUTH_FILE)
//!                   and `auth.json` links to it,
//!                   and MOCK_CODEX_LOGIN_CONFIG_LINK does the same for
//!                   `config.toml`; MOCK_CODEX_LOGIN_BREAK, `FILE:HOW`, then
//!                   leaves that file (`auth.json` or `config.toml`)
//!                   `missing`, a `directory` or `not-utf8` (unreadable as
//!                   text); MOCK_CODEX_LOGIN_HOLD_MS, the login held that
//!                   long after its argv line, then a `{"ended":home}` line
//!                   appended to MOCK_CODEX_LOGIN_LOG as it exits, so two
//!                   logins can be seen overlapping or not; nothing else
//!                   is honoured
//!   MOCK_CODEX_EXEC_COUNT  if set, one line is appended here by every
//!                   invocation whose argv holds `exec` (a Codex turn)
//!   MOCK_ARGV_FILE  if set, the received argv (one per line) is written here
//!   MOCK_INPUT_FILE if set, `{"argv":[…],"stdin":"…"}` is written here: the
//!                   received argv and ALL of stdin, byte-exact (an argument
//!                   holding a newline stays one element), before answering
//!   MOCK_IMAGE_COPY_DIR if set, the file each `--image=<path>` argument names
//!                   is copied here as `<n>.bin` (from 0, in argv order) while the
//!                   harness runs, so a test can decode an image part oneharness
//!                   removes once the run ends
//!   MOCK_HOOK_COMMAND  if set, fire a hook as a harness does before it answers:
//!                   run this command through the platform shell (`sh -c`,
//!                   `%COMSPEC% /C`, verbatim, on Windows, as Codex does) in the inherited
//!                   environment, with the file MOCK_HOOK_PAYLOAD names on its
//!                   stdin, and write
//!                   `{"exit":N,"stdout":"…"}` to MOCK_HOOK_RESULT once it exits
//!   MOCK_ECHO_PWD   if set, write `PWD=<the inherited $PWD>` to stdout and exit
//!                   (used to assert that --cwd keeps $PWD consistent)
//!   MOCK_CODEX_HELPER_REPLY `error`, `no-result` or `silent`: how the stdio
//!                   app-server answers `thread/list` / `thread/read`
//!   MOCK_CODEX_HELPER_ERROR  the message of those `error` answers, in place of
//!                   `the mock refuses <method>`
//!   MOCK_CODEX_SEED_REPLY  with MOCK_CODEX_APP_SERVER_LOG, how each successive
//!                   `thread/list` across processes (counted in that log) is
//!                   answered, comma-separated, the last repeating: `ok`,
//!                   `error`, `no-result`, `silent`, `exit` (end without a
//!                   reply), or a number of milliseconds to answer after
//!   MOCK_CODEX_INDEX if set, create `$CODEX_HOME/state_5.sqlite` when absent, as
//!                   Codex opens its thread index on its first run in a home
//!   MOCK_HOME_WRITE  `relpath=content;…` written under `$CODEX_HOME` while the
//!                   harness runs, replacing a top-level link in the way
//!   MOCK_HOME_SNAPSHOT  if set, what `$CODEX_HOME` holds while the harness
//!                   runs is appended here as one JSON line per invocation
//!   MOCK_INVOCATION_LOG  if set, one JSON line per invocation is APPENDED here
//!                   before answering: `argv`, all of `stdin`, `env` (each
//!                   variable MOCK_RECORD_ENV names, comma-separated), and
//!                   `files`, the contents of every file an argument (or the
//!                   value after an argument's `=`, TOML-decoded) or a recorded
//!                   variable names while the harness runs — so a journey sees
//!                   every attempt of a re-asked run, and a private temp file
//!                   the run removes afterwards. Composes with
//!                   MOCK_CODEX_SESSIONS, which reads the same stdin.
//!   MOCK_ENV_FILE   if set, the whole inherited environment is written here
//!                   as one JSON object before answering
//!   MOCK_CLAUDE_SESSIONS / MOCK_CODEX_SESSIONS / MOCK_COMPACT_BEGUN  act like
//!                   a harness keeping its own session store (see
//!                   `mock_sessions.rs`)
//!   MOCK_ECHO_ENV   if set to a variable NAME, write `NAME=<inherited value>`
//!                   to stdout and exit (used to assert per-harness env injection)
//!   MOCK_CAT_FILE   if set to a path, write that file's current contents to
//!                   stdout and exit — proving what a config file contained
//!                   WHILE the harness ran (the ephemeral mock-hook install,
//!                   restored afterwards, is only observable from inside).
//!   MOCK_CAT_ARG_AFTER  if set to a flag (e.g. `--settings`), find it in the
//!                   received argv and write the contents of the file named by
//!                   the NEXT argument to stdout, then exit — proving an
//!                   argv-delivered temp file existed and what it carried.
//!   MOCK_REPLY_AFTER_LINES  if set to N, read N newline-terminated request
//!                   lines from stdin, then answer with MOCK_STDOUT and exit.
//!                   With MOCK_ATTEMPT_FILE, the invocation is counted and
//!                   `MOCK_STDOUT_<n>` is preferred for attempt n exactly as on
//!                   the default path — so a `usage` probe that asks again can
//!                   be answered differently the second time.
//!   MOCK_REQUEST_FILE  with MOCK_REPLY_AFTER_LINES, the requests read from stdin
//!                   are written here, one per line, and reading continues for a
//!                   short grace past the Nth so a line the caller should NOT
//!                   have sent is recorded too. Answering after N lines cannot
//!                   prove WHICH lines arrived; the `usage` probes' zero-turn
//!                   property is a claim about exactly that, so a test has to
//!                   read the bodies back.
//!   MOCK_REPLY_DELAY_MS  with MOCK_REPLY_AFTER_LINES, act like a server whose
//!                   reply is asynchronous: answer this many ms after the last
//!                   request, and — because such a server shuts down on EOF with
//!                   that reply still in flight — exit WITHOUT answering if stdin
//!                   closes first. This is the codex `app-server` behavior, and
//!                   the only way a test can tell a caller that holds stdin open
//!                   for its answer from one that closes the pipe behind it.
//!                   A delay above `MAX_REPLY_DELAY_MS` is refused.
//!   MOCK_LONG_RECEIPT answers the live helper marker turns; MOCK_LONG_OMIT_SYSTEM
//!                     or MOCK_LONG_OMIT_USER drops one marker to prove the helper fails.
//!   MOCK_LONG_STRUCTURED_SYSTEM replaces the structured turn's system answer,
//!                     `{}` standing for the delivered system marker; MOCK_LONG_TEXT
//!                     replaces a plain turn's whole answer the same way.
//!                     `--openai-logging-dir DIR` records the request as qwen does;
//!                     MOCK_LONG_LOG_OMIT_SYSTEM drops the system marker from it.
//!   MOCK_OPENCODE_STORE with MOCK_LONG_RECEIPT, act like opencode's session store
//!                     in DIR: a `run --format json` turn answers as opencode JSON
//!                     events under a session id and records its user message
//!                     there; `export SID` prints that session as opencode does.
//!                     With MOCK_HTTP_CONTROL_LOG, MOCK_LONG_RECEIPT alone makes the
//!                     controlled turn announce the prompt it admitted and answer it.
//!                     MOCK_LONG_LOG_OMIT_SYSTEM drops the system marker from both.
//!                     MOCK_OPENCODE_EXPORT=fail makes `export` refuse the session,
//!                     =malformed print it cut off mid-JSON; MOCK_OPENCODE_SESSION_ID
//!                     replaces the id a turn's events name (empty: none at all).
//!   MOCK_SYSTEM_FILE_RECORD records the native system file (its flag, appending
//!                   or replacing, its path and contents) before control starts,
//!                   without reading stdin a controlled turn holds open.
//!   MOCK_SETTINGS_RECORD records what the file after `--settings` held while
//!                   the harness ran (a per-run file the run removes), on a
//!                   sealed turn too, without reading stdin.
//!   MOCK_SEALED_RECORD appends one JSON line per invocation of what a sealed
//!                   child is handed: `argv`, `cwd`, its home, git identity
//!                   and configuration variables (`env`), the `--settings`
//!                   document, and what its configuration directory
//!                   (`$CLAUDE_CONFIG_DIR`, else `$CODEX_HOME`) and `$HOME`
//!                   hold while it runs (`config`, `home`), without reading
//!                   stdin.
//!   MOCK_IN_LIVE_WORK runs the argv as a command from the open live area's
//!                   `work` directory (`$_ONEHARNESS_DOMAIN_LIVE/work`) and
//!                   exits with its status, the way a sealed session is
//!                   started, on every platform with no shell. Its JSON
//!                   object's `files` (relative path to text) are written
//!                   there first and its `env` set on the command.
//!   MOCK_CLAUDE_VERSION answers `--version` as Claude Code `<version>`.
//!   MOCK_CRUSH_HTTP_LOG serves the Crush Unix HTTP protocol and logs requests.
//!   MOCK_CRUSH_STORE  act like crush's session store in DIR (or the argv's
//!                   `-D`/`--data-dir`): a `run` records its turn there with
//!                   MOCK_CRUSH_REPLY as the whole reply — a JSON array of
//!                   strings is several assistant messages around tool calls —
//!                   while stdout stays MOCK_STDOUT, so a test can cut it short;
//!                   `session list --json` / `session show <id> --json` print it
//!                   as crush does. MOCK_CRUSH_STORE_READ=fail makes every
//!                   `session` read fail as an unopenable store does; =malformed
//!                   prints the document cut off mid-JSON; =bad-id / =bad-time
//!                   list one session whose id or creation time is invalid;
//!                   =silent-fail exits 1 with nothing on stderr.
//!                   `-c`/`--cwd` moves the store to `<cwd>/.crush`.
//!   MOCK_DELIVERY_FILE appends delivery JSON before normal scripted output.
//!   MOCK_CAPTURE_DELIVERY records stdin and the native Claude system file as JSON.
//!   MOCK_ECHO_STDIN if set, read ALL of stdin and write it verbatim to stdout,
//!                   then exit — proving a prompt delivered on the child's stdin
//!                   (the large-prompt escape hatch) actually arrived, and with
//!                   what content.
//!   MOCK_ATTEMPT_FILE  if set, a counter file: each invocation reads the prior
//!                   count, increments it, writes it back, and (when
//!                   `MOCK_STDOUT_<n>` is set for that 1-based attempt) emits that
//!                   instead of MOCK_STDOUT — used to script the structured-output
//!                   retry loop, where attempt 1 is invalid and a later one valid.
//!   MOCK_TURN_STEPS path to a JSON array the turn plays in order instead of
//!                   answering at once, each entry one step: `{"say": <line>}`
//!                   prints one line of the harness's output (on an app-server
//!                   one notification, whose thread and turn are filled in; on
//!                   the HTTP server one event), `{"sh": <script>}` runs a
//!                   shell script, and `{"snapshots": {"under": <dir>,
//!                   "reach": <n>}}` waits until oneharness has taken `n`
//!                   snapshots of the working directory, which it notes in its
//!                   snapshot directory under `dir`. The CLI, both Codex
//!                   app-servers and the OpenCode HTTP server all play it.
//!                   With MOCK_ATTEMPT_FILE, the CLI plays the turn
//!                   `MOCK_TURN_STEPS_<n>` names in its nth process instead.
//!   MOCK_STREAM_DELAY_MS  if set, emit MOCK_STDOUT one line at a time, flushing
//!                   and sleeping this many ms between lines (so a streaming
//!                   consumer sees events arrive over time). On completion,
//!                   append `COMPLETE\n` to MOCK_LOG_FILE; on a failed write
//!                   (reader gone / killed mid-stream) exit WITHOUT it, so a test
//!                   can prove an early teardown by the sentinel's absence.
//!   MOCK_STREAM_CHUNK_BYTES  if set, emit MOCK_STDOUT in fixed-size byte chunks,
//!                   flushing each chunk and pausing by MOCK_STREAM_DELAY_MS
//!                   between chunks. This models providers that split one JSONL
//!                   record across multiple pipe reads.
//!   MOCK_PRESERVE_STDOUT  if `1`, bypass session-field normalization so a test
//!                   can preserve provider whitespace and framing exactly.
//!   MOCK_FAIL_IF_MODEL  if set to a model name, fail (exit 1) with a
//!                   `model not found` stderr when the received argv carries
//!                   `--model <that name>`; otherwise run normally. Lets a test
//!                   make one model in a fan-out unusable so a fallback run falls
//!                   through it to the next (the `model_not_found` classification).
//!                   MOCK_FAIL_STDERR overrides the emitted stderr (so the same
//!                   hook can simulate a rate limit instead of a missing model).
//!   MOCK_TURN_LOG   if set to a path, act like a *control-capable* harness whose
//!                   stdin is a message stream: emit MOCK_STDOUT immediately (the
//!                   in-turn transcript), then keep reading stdin, appending each
//!                   received line to the log verbatim. A line containing
//!                   `control_request` ends the turn — the log gains an
//!                   `INTERRUPTED` line and MOCK_TURN_RESULT is emitted, then a
//!                   `TURN_ENDED` line. The stream stays open afterwards, so a
//!                   message arriving next opens ANOTHER turn (which is how an
//!                   interrupt's redirection is delivered); EOF ends the process.
//!                   This is the hermetic stand-in for Claude Code's
//!                   `-p --input-format stream-json` control channel: the turn is
//!   MOCK_TURN_RESULT_DELAY_MS  with MOCK_TURN_LOG, wait this many milliseconds
//!                   after receiving a turn message before emitting its result.
//!                   observably in flight (the prompt frame appears in the log),
//!                   so a test can drive a *separate* `oneharness interrupt`
//!                   process against the live run.
//!   MOCK_TURN_RESULT  with MOCK_TURN_LOG, the terminal document emitted when the
//!                   turn ends (default: a stream-json `result` document).
//!   MOCK_TURN_HOLD  with MOCK_TURN_LOG, keep the turn running after the prompt
//!                   instead of completing it, so a test can interrupt a turn
//!                   that is genuinely still in flight.
//!   MOCK_TURN_ONCE  with MOCK_TURN_LOG, exit as soon as the first turn ends
//!                   instead of reading on — the harness that is GONE by the
//!                   time a committed redirection would be written to it, so a
//!                   test can drive the run's recovery from that write failing.
//!                   It closes its stdin BEFORE emitting the turn's result, so
//!                   that write fails every time rather than racing the exit.
//!   MOCK_TURN_DIE_ON_INTERRUPT  with MOCK_TURN_LOG, exit on the control frame
//!                   without ending the turn (no result document), appending
//!                   `DIED_AFTER_INTERRUPT` — the run whose harness is gone
//!                   before an interrupted turn could end.
//!   MOCK_EXIT_ON_REDIRECT  with MOCK_TURN_LOG or MOCK_ACP_LOG, exit as soon as
//!                   the message that replaces an interrupted turn has been
//!                   received (and logged), without emitting another line —
//!                   a harness that took the redirection and then went silent.
//!   MOCK_SLOW_NEXT_READ_MS  with MOCK_TURN_LOG or MOCK_ACP_LOG, once an
//!                   interrupted turn has ended, wait this many milliseconds
//!                   before reading stdin again — a harness slow to take the
//!                   message that replaces the turn, which an answer given on
//!                   the write alone would overtake.
//!   MOCK_INTERRUPT_GATE  a path. With MOCK_TURN_LOG, MOCK_CODEX_APP_SERVER_LOG
//!                   or MOCK_ACP_LOG, an interrupted turn ends only once this
//!                   file exists (logging `GATE_OPENED` as it does), so a test
//!                   can observe the run before the aborted turn is over. The
//!                   shared app-server reads it per thread; the HTTP control
//!                   server holds the admission of a redirected prompt on it.
//!   MOCK_ACP_LOG    if set to a path, act like an **ACP JSON-RPC server** on
//!                   stdio (the shape `copilot --acp` / `goose acp` speak):
//!                   answer `initialize` and `session/new`, hold `session/prompt`
//!                   open, ask one `session/request_permission`, and end the turn
//!                   only when a `session/cancel` NOTIFICATION arrives — reporting
//!                   `stopReason: "end_turn"`, exactly as the real harnesses do
//!                   after a genuine cancellation. Every received line is appended
//!                   to the log, so a test can assert the client answered the
//!                   permission request (without which a real turn never starts)
//!                   and that cancel carried no `id`.
//!   MOCK_ACP_COMPLETE_TURN  with MOCK_ACP_LOG, end the turn on its own once the
//!                   client has answered the permission request, instead of
//!                   waiting for a `session/cancel`.
//!                   After a cancel the session stays open: a `session/prompt`
//!                   arriving next is the turn a redirection opens, and it ends
//!                   on its own once its permission is answered, its text
//!                   echoing the prompt; EOF ends the process.
//!   MOCK_ACP_DIE_ON_CANCEL  with MOCK_ACP_LOG, exit on `session/cancel`
//!                   without ending the turn, appending `DIED_AFTER_INTERRUPT`.
//!   MOCK_ACP_CLOSE_ON_CANCEL  with MOCK_ACP_LOG, close stdin on
//!                   `session/cancel`, end the turn, and exit — gone before a
//!                   redirected prompt can be written to it.
//!   MOCK_CODEX_APP_SERVER_LOG  if set to a path, act like **`codex app-server`**
//!                   on stdio: answer `initialize`, `thread/start` and
//!                   `thread/resume` (which rejoins the thread the client named,
//!                   echoing its id back exactly as the real server does), answer
//!                   `turn/start` with an in-progress turn (which is NOT the end
//!                   of the turn), and end it on `turn/completed` only once a
//!                   `turn/interrupt` naming the thread and turn arrives. Every
//!                   received line is appended to the log. When MOCK_STDOUT
//!                   carries token usage, each turn reports it as Codex does, on
//!                   `thread/tokenUsage/updated` (the thread's running total).
//!                   CODEX_MOCK_STEP_DELAYS and CODEX_MOCK_SERVER_VERSION apply
//!                   to it as to the shared one.
//!   (`app-server --listen unix://PATH`)  act like the shared, multi-client
//!                   app-server a pooled dispatch runs on, whatever else is set;
//!                   its knobs are listed on `listen_server` below.
//!   MOCK_CODEX_PLUGINS_LOG     if set to a path, a launch as `exec` or
//!                              `app-server` resolves Codex's `plugins` feature
//!                              from its argv the way Codex does (on unless
//!                              named; `-c features.plugins=<bool>` last-wins,
//!                              then any `--enable plugins`, then any
//!                              `--disable plugins`) and appends one JSON
//!                              line: `subcommand`, `plugins`, `catalog_fetched`
//!                              and `loaded` — the plugins installed under
//!                              `$CODEX_HOME/plugins/` (one directory each)
//!                              that it loaded, none when the feature is off
//!                              (loading them needs `CODEX_HOME` set). Any
//!                              other launch, `--version` among them, is not
//!                              recorded.
//!                              It then carries on as it otherwise would.
//!   MOCK_CODEX_PLUGINS_LIST_FAULT  with MOCK_CODEX_PLUGINS_LOG, if set, an
//!                              entry of `$CODEX_HOME/plugins/` fails to read
//!                              after the directory opened, so that refusal
//!                              can be driven end to end.
//!   MOCK_CODEX_VERSION         if set, `--version` (alone) answers
//!                              `codex-cli <it>` and the catalog fetch below
//!                              stamps its cache with it. Unset, `--version`
//!                              answers MOCK_STDOUT (else the default document),
//!                              which names no Codex version. Either way a
//!                              `--version` run does nothing else — no hold, no
//!                              attempt count, no log line — beyond writing
//!                              MOCK_ARGV_FILE and exiting with MOCK_EXIT, since
//!                              oneharness asks it before every Codex launch.
//!   MOCK_CODEX_VERSION_DELAY_MS  how long `--version` takes to answer.
//!   MOCK_CODEX_VERSION_STALL   a path: `--version` never answers, as a wedged
//!                              launcher does. It starts a descendant that
//!                              keeps its output, writes its own pid, the
//!                              descendant's and its working directory to the
//!                              path, and waits forever.
//!   MOCK_CODEX_VERSION_EXIT    the exit code `--version` answers with (the
//!                              launch itself keeps MOCK_EXIT).
//!   MOCK_CODEX_CACHE_CORRUPT   with MOCK_CODEX_CATALOG_LOG, a fetch writes a
//!                              cache Codex would not: `json` (not JSON), `time`
//!                              (an unreadable fetched_at), `empty` (no models)
//!                              or `models` (a model that is no object).
//!   MOCK_CODEX_CATALOG_LOG     if set to a path, a launch as `exec` or
//!                              `app-server` acts like Codex about its model
//!                              catalog and appends one JSON line: `subcommand`,
//!                              `pid`, `started_ms`, `codex_home`, `catalog`
//!                              (the `-c model_catalog_json=` path, last one
//!                              winning, else null), `fetch`, `apps` (whether
//!                              it connects to ChatGPT's apps server: Codex's
//!                              `apps` feature, resolved like `plugins`) and
//!                              `argv`. With a catalog
//!                              it reads that file (`catalog_models`, its model
//!                              count, and `catalog_fetch_id`, the `fetch_id`
//!                              of the fetch it came from) and fetches nothing
//!                              (`fetch` null); a
//!                              missing or empty catalog fails the launch, as it
//!                              fails Codex. Without one it fetches: `fetch` is
//!                              `ok` (with `fetched_ms`, and `fetch_id`: a
//!                              stamp unique to that fetch, which every model
//!                              it writes carries as `mock_fetch_id`) after it
//!                              writes
//!                              `$CODEX_HOME/models_cache.json` (Codex's
//!                              default `~/.codex` when CODEX_HOME is unset)
//!                              stamped with MOCK_CODEX_CACHE_VERSION, else
//!                              MOCK_CODEX_VERSION, else the fault's outcome.
//!                              It then carries on as it otherwise would.
//!   MOCK_CODEX_CATALOG_FETCH_MS  with MOCK_CODEX_CATALOG_LOG, how long a fetch
//!                              takes before it writes the cache.
//!   MOCK_CODEX_CATALOG_STALL   with MOCK_CODEX_CATALOG_LOG, a path: an
//!                              `app-server` launch that would fetch never
//!                              does and never exits, its stdin closed or not,
//!                              as a wedged refresh does; otherwise like
//!                              MOCK_CODEX_VERSION_STALL.
//!   MOCK_CODEX_CATALOG_THEN_EXIT  with MOCK_CODEX_CATALOG_LOG, an `app-server`
//!                              launch that fetched exits 0 right after,
//!                              instead of serving its stdin.
//!   MOCK_CODEX_CATALOG_FAULT   with MOCK_CODEX_CATALOG_LOG, `fail` makes every
//!                              fetch fail (`fetch: "failed"`, no cache written);
//!                              `hang` makes it never answer (`fetch: "hung"`,
//!                              no cache written), and an `app-server` launch
//!                              then waits for its stdin to close, as a server
//!                              whose fetch is still in flight does; `exit`
//!                              fails it like `fail`, and an `app-server`
//!                              launch then exits 1 at once, as a Codex
//!                              server that cannot start does.
//!   MOCK_CODEX_THREADS         a directory: act like `codex exec` about its
//!                              threads. A fresh `exec` stores the `thread_id`
//!                              its MOCK_STDOUT announces; `exec resume <id>`
//!                              refuses a `--sandbox` flag (exit 2) and a
//!                              thread it never stored (exit 1, Codex's `no
//!                              rollout found` error), and otherwise answers
//!                              as the default path does.
//!   MOCK_CODEX_ECHO_PROMPT     with MOCK_CODEX_APP_SERVER_LOG, the turn's
//!                              agent message is the text of the `turn/start`
//!                              input instead of a fixed "still working".
//!   MOCK_CODEX_COMPLETE_TURN   with MOCK_CODEX_APP_SERVER_LOG, end the turn on
//!                              its own (`turn/completed`) instead of holding it
//!                              open until an interrupt arrives.
//!   MOCK_CODEX_SHELL_CALLS     newline-separated shell commands a Codex turn
//!                              (`exec`, or the stdio `app-server`'s
//!                              `turn/start`) runs as tool calls, each first
//!                              through its `PreToolUse` command hooks as Codex
//!                              loads them: only with `features.hooks=true`,
//!                              from `$CODEX_HOME/hooks.json`, its
//!                              `config.toml` and the cwd's
//!                              `.codex/hooks.json`, and only when trusted
//!                              (`exec --dangerously-bypass-hook-trust`, or a
//!                              thread whose `config.bypass_hook_trust` is
//!                              true). A deny (`permissionDecision: deny`, or
//!                              exit 2) skips the command. One JSON line per
//!                              call, `{command, home, hooks, denied, output}`,
//!                              is appended to MOCK_CODEX_SHELL_LOG. With
//!                              MOCK_CODEX_ROLLOUT_CALLS an `exec` turn also
//!                              appends its rollout under `$CODEX_HOME/sessions`.
//!   (`app-server --dangerously-bypass-hook-trust`)  refused exactly as
//!                              codex-cli 0.159.2 refuses it: the flag is
//!                              `exec`'s alone, so the server exits 2.
//!   MOCK_CODEX_ROLLOUT_CALLS   with MOCK_CODEX_APP_SERVER_LOG (or a per-thread
//!                              knob of the shared server), a turn that
//!                              completes first appends the captured per-call
//!                              `token_count` events
//!                              (`tests/fixtures/codex-rollout-token-counts.jsonl`)
//!                              to its thread's rollout under
//!                              `$CODEX_HOME/sessions`, as Codex records each
//!                              model call of a turn before ending it.
//!   MOCK_CODEX_OVERLOAD_ATTEMPTS with MOCK_CODEX_APP_SERVER_LOG and
//!                              MOCK_ATTEMPT_FILE, fail this many app-server
//!                              invocations with Codex's terminal
//!                              `serverOverloaded` error before completing.
//!   MOCK_CODEX_KEY_REJECTED    with MOCK_CODEX_APP_SERVER_LOG, answer every
//!                              `turn/start` with an `error` notification
//!                              naming `401` and `invalid_api_key` (a retry)
//!                              and hold the turn open, logging KEY_REJECTED.
//!   MOCK_CODEX_MODEL           with MOCK_CODEX_APP_SERVER_LOG, the model the
//!                              `thread/start` / `thread/resume` response names
//!                              (`ThreadStartResponse.model`, a required string
//!                              on the real server) INSTEAD of echoing the one
//!                              the request asked for — a server that runs the
//!                              thread under something else. Unset, the response
//!                              echoes the requested model, or names
//!                              `mock-codex-default` when the request named none,
//!                              exactly as the real server answers its own default.
//!   MOCK_CODEX_OMIT_MODEL      with MOCK_CODEX_APP_SERVER_LOG, answer
//!                              `thread/start` / `thread/resume` with NO `model`
//!                              field at all — a server that states nothing
//!                              about the model, which the client must take as
//!                              no claim rather than a wrong one.
//!   MOCK_CODEX_TOOL_STARTED_ONLY  with MOCK_CODEX_TOOL_EVENTS, emit only the
//!                              captured `item/started` tool notification.
//!   MOCK_CODEX_ACK_GATE  with MOCK_CODEX_APP_SERVER_LOG, a path: every
//!                   `turn/start` after the first is acknowledged only once
//!                   this file exists (at most 300s), logging `ACK_GATE_OPENED`
//!                   — a server slow to say the replacement turn exists.
//!   MOCK_CODEX_CLOSE_ON_INTERRUPT  with MOCK_CODEX_APP_SERVER_LOG, accept the
//!                   interrupt, close stdin, end the turn and exit — gone before
//!                   the turn that replaces it can be written.
//!   MOCK_CODEX_UNNAMED_SECOND_TURN  with MOCK_CODEX_APP_SERVER_LOG, answer
//!                   every `turn/start` after the first with a result naming no
//!                   turn, and run none, appending `UNNAMED_SECOND_TURN`.
//!   MOCK_CODEX_REFUSE_SECOND_TURN  with MOCK_CODEX_APP_SERVER_LOG (or per
//!                   thread on the shared app-server), answer every
//!                   `turn/start` after the first with an error, appending
//!                   `REFUSED_SECOND_TURN` — a thread that will not take the
//!                   turn that replaces an interrupted one.
//!   MOCK_CODEX_DIE_ON_INTERRUPT  with MOCK_CODEX_APP_SERVER_LOG, acknowledge the
//!                   interrupt and then EXIT without the `turn/completed` that
//!                   ends the turn, appending `DIED_AFTER_INTERRUPT`. The
//!                   conversation is gone holding a redirection it committed, so
//!                   a test can drive the run's report of that loss.
//!   MOCK_HTTP_CONTROL_LOG  if set to a path, act like an **opencode-shaped HTTP
//!                   control server** on the `--port` from its own argv: create a
//!                   session, block the turn on a permission request, and abort it
//!                   on the session's interrupt route. Every request line (and its
//!                   body) is appended to the log.
//!                   The `redirected-turn` fault instead models opencode's real
//!                   redirection shape, measured live: the prompt request is
//!                   HELD OPEN for the whole turn and answered with a refusal
//!                   when the interrupt aborts it, the aborted turn ends
//!                   SILENTLY (no text, no idle — the stream just stops), and
//!                   the session then takes a second prompt and runs it. A
//!                   driver that reads the aborted turn's refusal as the run's
//!                   outcome, or that waits for an end-of-turn event before
//!                   delivering the redirection, loses the message.
//!   MOCK_HTTP_CONTROL_FAULT  with MOCK_HTTP_CONTROL_LOG, break the server the way
//!                   a real one breaks, so the run's user-visible failure can be
//!                   asserted: `never-ready` exits before binding at all (nothing
//!                   ever answers), appending one `LAUNCHED never-ready` line per
//!                   launch so a relaunch is countable, `first-candidate-dies`
//!                   does the same for the first CANDIDATE's two launches (its
//!                   own plus the relaunch it is owed) and then comes up healthy,
//!                   so a chain falls through one pooled candidate onto the
//!                   next, `lose-port` dies on its
//!                   first launch the way a server that lost its reserved port
//!                   does and comes up healthy on the relaunch, `silent-server`
//!                   BINDS its port and stays alive but answers nothing (the
//!                   other half of "not ready": a process that is there and
//!                   quiet, which must be reported against the window and never
//!                   relaunched),
//!                   `refuse-session` answers the session-create
//!                   route `503`, and `no-session-id` answers it `200` with a body
//!                   naming no id, and `foreign-permission` asks permission for a
//!                   session this run does not own, and `close-stream` stops
//!                   the event stream mid-turn, `refuse-prompt` rejects prompt
//!                   submission, and `hang-prompt` never answers that request,
//!                   talking mid-turn with no end-of-turn event, and
//!                   `redirect-interrupt` answers the interrupt route `302`
//!                   without aborting anything, `die-after-interrupt`
//!                   answers the interrupt `204` and exits at once, saying
//!                   nothing more on the stream, and `end-before-interrupt`
//!                   ends the turn on the stream when the interrupt arrives
//!                   and answers it only once the client has closed that
//!                   stream — the turn provably over before its abort landed,
//!                   and `drop-redirect` serves the interrupt and then drops
//!                   every new connection unanswered (appending
//!                   `DROPPED_CONNECTION`) with the stream left open, so the
//!                   redirected prompt's submission fails at the transport.
//!                   Each exits once
//!                   it has served
//!                   its fault, so nothing is left behind for the pool to reclaim.
//!                   An unrecognized value is refused rather than run as no fault.
//!   MOCK_LOG_FILE   if set, an append-only run log: each invocation appends `S\n`
//!                   when it starts (before MOCK_SLEEP_MS) and `E\n` when it ends
//!                   (after the sleep). With a sleep that exceeds spawn latency,
//!                   the interleaving reveals scheduling: concurrent calls all
//!                   write `S` before the first `E`; a barrier (one call, then the
//!                   rest) shows `S E` before any further `S`. Used to pin the
//!                   batch `speed` vs `min-tokens` wave ordering. Small single-byte
//!                   lines + O_APPEND keep cross-process writes from interleaving.
//!   MOCK_NATIVE_GRANDCHILD_MS  Unix/Windows: act like a launcher which starts a
//!                   long-lived native child. The child emits MOCK_STDOUT /
//!                   MOCK_STDERR, then ticks for this many milliseconds while
//!                   inheriting both output pipes; MOCK_TICK_FILE receives one
//!                   byte per tick when set. The launcher waits for it. On Unix
//!                   the child ignores TERM; on Windows it is a second copy of
//!                   this native binary, whose lifetime is independent of its
//!                   direct parent unless the Job Object contains it. This
//!                   reproduces the process-tree timeout boundary of npm shims.
//!   MOCK_HOLD_FILE  if set to a path, block at startup until that file names
//!                   this process's pid on a line of its own. A supervising
//!                   caller asks the OS about the child while the run still
//!                   holds it, and macOS answers nothing about a process that
//!                   has already exited (`getpgid` refuses a zombie), so a test
//!                   that needs the child demonstrably alive across the
//!                   hand-over releases it from that hook instead of sleeping
//!                   long enough to hope. Bounded, so a caller that never
//!                   releases fails its own assertion rather than hanging.

use std::io::Write;

#[path = "mock_sessions.rs"]
mod sessions;

/// How long the request reader keeps listening for a line the caller should not
/// have sent, when a request log is being written and no reply delay sets its
/// own window. A caller writes its whole exchange up front, so an extra line is
/// already in the pipe; this only has to outlast the scheduling of one read.
const EXTRA_REQUEST_GRACE: std::time::Duration = std::time::Duration::from_millis(250);

/// The largest reply delay `MOCK_REPLY_DELAY_MS` accepts. A scripted delay only
/// has to outlast a probe's own timeout, so this cap sits far past any real use,
/// while any larger value is a typo that would otherwise overflow the `Instant`
/// deadline the delay becomes.
const MAX_REPLY_DELAY_MS: u64 = 600_000;

/// All of stdin, read once: MOCK_INVOCATION_LOG records it and a session
/// double answers from it, so whichever asks first reads the pipe.
pub(crate) fn stdin_once() -> String {
    static STDIN: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    STDIN
        .get_or_init(|| {
            let mut text = String::new();
            std::io::Read::read_to_string(&mut std::io::stdin(), &mut text)
                .expect("mock harness: stdin is UTF-8");
            text
        })
        .clone()
}

fn record_invocation(path: &str, argv: &[String]) {
    let recorded: Vec<(String, String)> = std::env::var("MOCK_RECORD_ENV")
        .unwrap_or_default()
        .split(',')
        .filter(|name| !name.is_empty())
        .filter_map(|name| {
            std::env::var(name)
                .ok()
                .map(|value| (name.to_string(), value))
        })
        .collect();
    let named = argv
        .iter()
        .flat_map(|arg| {
            let value = arg.split_once('=').map(|(_, v)| toml_string_or_raw(v));
            std::iter::once(arg.clone()).chain(value)
        })
        .chain(recorded.iter().map(|(_, value)| value.clone()));
    let files: serde_json::Map<String, serde_json::Value> = named
        .filter(|candidate| std::path::Path::new(candidate).is_file())
        .filter_map(|candidate| {
            let text = std::fs::read_to_string(&candidate).ok()?;
            Some((candidate, serde_json::Value::String(text)))
        })
        .collect();
    let env: serde_json::Map<String, serde_json::Value> = recorded
        .into_iter()
        .map(|(name, value)| (name, serde_json::Value::String(value)))
        .collect();
    let line = serde_json::json!({"argv": argv, "stdin": stdin_once(), "env": env, "files": files});
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .expect("open MOCK_INVOCATION_LOG");
    file.write_all(format!("{line}\n").as_bytes())
        .expect("write MOCK_INVOCATION_LOG");
}

/// Per-attempt scripting: with MOCK_ATTEMPT_FILE set, read the prior count,
/// increment it, write it back, and return this invocation's 1-based attempt
/// number — so a test can answer the same caller differently on its second
/// spawn. `None` when the knob is unset.
fn scripted_attempt() -> Option<u32> {
    std::env::var("MOCK_ATTEMPT_FILE").ok().map(|path| {
        let prior = std::fs::read_to_string(&path)
            .ok()
            .map(|text| {
                text.trim()
                    .parse::<u32>()
                    .expect("MOCK_ATTEMPT_FILE must contain an unsigned integer")
            })
            .unwrap_or(0);
        let attempt = prior + 1;
        let _ = std::fs::write(path, attempt.to_string());
        attempt
    })
}

// llmlint: ignore-block[contracts_have_one_source_or_a_drift_gate] Real Codex's precedence can only be read from an installed Codex, which the deterministic gate does not have; this task places that reconciliation in the live codex suite (`oh_codex_feature_flag_order` in scripts/e2e-lib.sh asks real codex every row of tests/fixtures/codex-feature-flag-order.json), and in the gate this model is held to that same one-source matrix by its unit test below.
/// Codex's `plugins` feature as an argv resolves it, by the precedence real
/// codex applies: on when nothing names it; every `-c features.plugins=<bool>`
/// in argv order, the last one winning; then any `--enable plugins`; then any
/// `--disable plugins` — both toggles land after every `-c`, wherever they sit,
/// and `--disable` beats `--enable`. Only those three spellings are modelled;
/// `tests/fixtures/codex-feature-flag-order.json` holds the measured rows this
/// is tested against and `oh_codex_feature_flag_order` (`scripts/e2e-lib.sh`)
/// asks real codex.
fn codex_plugins_enabled(argv: &[String]) -> bool {
    codex_feature_enabled(argv, "plugins")
}

/// Any default-on Codex feature (`plugins`, `apps`) as an argv resolves it, by
/// the precedence [`codex_plugins_enabled`] states — the same for every
/// feature toggle, as `codex features list` shows for `apps` too.
fn codex_feature_enabled(argv: &[String], feature: &str) -> bool {
    let set = format!("features.{feature}=");
    let mut enabled = true;
    let (mut enable, mut disable) = (false, false);
    for pair in argv.windows(2) {
        match (pair[0].as_str(), pair[1].as_str()) {
            ("-c", value) if value.strip_prefix(set.as_str()) == Some("true") => enabled = true,
            ("-c", value) if value.strip_prefix(set.as_str()) == Some("false") => enabled = false,
            ("--enable", name) if name == feature => enable = true,
            ("--disable", name) if name == feature => disable = true,
            _ => {}
        }
    }
    (enabled || enable) && !disable
}
// llmlint: ignore-end[contracts_have_one_source_or_a_drift_gate]

// llmlint: ignore-block[contracts_have_one_source_or_a_drift_gate] `catalog_fetched` follows the feature because spike-network-accounting measured exactly that on every launch path (6.9–32.2 MB a turn with plugins on, 0.74–1.33 MB with `--disable plugins`), and the live tier's `codex-launch-network-bytes` budget, which the `oneharness-live-network-budget` plan node registers, is the drift gate against real Codex; this double is not a second source of that fact. Codex's own plugin storage is not modelled.
/// `MOCK_CODEX_PLUGINS_LOG`: what a Codex process started with `argv` did about
/// plugins — whether it fetched the remote catalog, and which plugins installed
/// under its `CODEX_HOME` it loaded — appended as one JSON line. Only a launch
/// of a subcommand that starts Codex (`exec`, `app-server`) is recorded.
fn record_codex_plugins(path: &str, argv: &[String]) {
    let Some(subcommand) = argv
        .first()
        .filter(|first| matches!(first.as_str(), "exec" | "app-server"))
    else {
        return;
    };
    let enabled = codex_plugins_enabled(argv);
    let loaded = if enabled {
        installed_codex_plugins()
    } else {
        Vec::new()
    };
    let line = serde_json::json!({
        "subcommand": subcommand,
        "plugins": enabled,
        "catalog_fetched": enabled,
        "loaded": loaded,
    });
    let mut log = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .expect("MOCK_CODEX_PLUGINS_LOG could not be opened");
    writeln!(log, "{line}").expect("MOCK_CODEX_PLUGINS_LOG could not be written");
}
// llmlint: ignore-end[contracts_have_one_source_or_a_drift_gate]

// llmlint: ignore-block[contracts_have_one_source_or_a_drift_gate] This layout is not a claim about where real Codex keeps plugins: it is this double's own fixture convention, and its one other reader is the e2e helper that installs a plugin under it (`launch_codex` in `crates/oneharness-e2e/tests/cli.rs`), whose journeys fail if the two disagree.
/// The plugins installed under `$CODEX_HOME/plugins/`, one directory each and
/// sorted; any other file there is not a plugin. No `plugins/` directory is no
/// plugins installed. A launch that loads plugins with no `CODEX_HOME` would
/// read the real `~/.codex`, and an unreadable directory or entry would read as
/// none installed, so each stops the mock rather than record a launch nobody
/// set up.
fn installed_codex_plugins() -> Vec<String> {
    let Some(home) = std::env::var_os("CODEX_HOME") else {
        refuse("MOCK_CODEX_PLUGINS_LOG loads plugins from CODEX_HOME, which is unset");
    };
    // Listing and reading the entries is one fallible step, so a failure part
    // way through the listing takes the same refusal as one opening it.
    let listed =
        std::fs::read_dir(std::path::Path::new(&home).join("plugins")).and_then(|entries| {
            // MOCK_CODEX_PLUGINS_LIST_FAULT: one entry after the real ones fails to
            // read, the fault no real directory can be made to raise on demand.
            let fault = mock_var_os("MOCK_CODEX_PLUGINS_LIST_FAULT")
                .map(|_| Err(std::io::Error::other("injected listing fault")));
            entries.chain(fault).collect::<std::io::Result<Vec<_>>>()
        });
    let entries = match listed {
        Ok(entries) => entries,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Vec::new(),
        Err(err) => refuse(&format!("$CODEX_HOME/plugins could not be read: {err}")),
    };
    // An entry whose type cannot be read is refused rather than read as no
    // plugin, the way `Path::is_dir` would.
    let mut loaded: Vec<String> = entries
        .into_iter()
        .filter(|entry| match std::fs::metadata(entry.path()) {
            Ok(metadata) => metadata.is_dir(),
            // Named by its file name alone: the full path carries the scratch
            // directory's pid, which a `401`/`403` in it reads as an auth refusal.
            Err(err) => refuse(&format!(
                "$CODEX_HOME/plugins entry `{}` could not be read: {err}",
                entry.file_name().to_string_lossy()
            )),
        })
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect();
    loaded.sort();
    loaded
}
// llmlint: ignore-end[contracts_have_one_source_or_a_drift_gate]

/// Stop the mock the way a panic would — its message on stderr, exit 101 —
/// but without a panic's `file:line`, whose digits shift with every edit to
/// this file and, as a `401` or `403`, read as an auth refusal.
fn refuse(message: &str) -> ! {
    let _ = writeln!(std::io::stderr(), "mock harness: {message}");
    std::process::exit(101);
}

/// `--version`, answered with no other effect: `codex-cli <MOCK_CODEX_VERSION>`
/// when that is set, else MOCK_STDOUT (else the default document).
fn answer_version(argv: &[String]) -> ! {
    if let Some(path) = mock_var_os("MOCK_CODEX_VERSION_STALL") {
        stall(std::path::Path::new(&path));
    }
    if let Some(ms) = millis_knob("MOCK_CODEX_VERSION_DELAY_MS") {
        std::thread::sleep(std::time::Duration::from_millis(ms));
    }
    if let Ok(path) = std::env::var("MOCK_ARGV_FILE") {
        let _ = std::fs::write(path, argv.join("\n"));
    }
    let answer = mock_var("MOCK_CODEX_VERSION").map_or_else(
        |_| {
            mock_var("MOCK_CLAUDE_VERSION").map_or_else(
                |_| {
                    std::env::var("MOCK_STDOUT")
                        .unwrap_or_else(|_| "{\"result\":\"mock ok\"}".into())
                },
                |version| format!("{version} (Claude Code)\n"),
            )
        },
        |version| format!("codex-cli {version}\n"),
    );
    // CODEX_MOCK_FAULT=vary-version: a different release on every ask, so no
    // two dispatches can share a server. Not the pid alone: under the live
    // tier's measuring shim each launch runs in a fresh PID namespace, where
    // every probe's pid is the same.
    let answer = if std::env::var("CODEX_MOCK_FAULT").as_deref() == Ok("vary-version") {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |elapsed| elapsed.as_nanos());
        format!(
            "{} build-{}-{nanos}\n",
            answer.trim_end(),
            std::process::id()
        )
    } else {
        answer
    };
    let mut out = std::io::stdout();
    let _ = out.write_all(answer.as_bytes());
    let _ = out.flush();
    let code = mock_var("MOCK_CODEX_VERSION_EXIT").or_else(|_| std::env::var("MOCK_EXIT"));
    std::process::exit(match code {
        Err(_) => 0,
        Ok(code) => code.parse().unwrap_or_else(|_| {
            refuse(&format!(
                "`--version`'s exit code must be a number, got `{code}`"
            ))
        }),
    });
}

/// A milliseconds knob: unset is `None`, and anything but a whole number stops
/// the mock, so a mistyped knob cannot quietly drive a different scenario.
fn millis_knob(name: &str) -> Option<u64> {
    let text = mock_var(name).ok()?;
    match text.parse() {
        Ok(ms) => Some(ms),
        Err(_) => refuse(&format!("{name} must be whole milliseconds, got `{text}`")),
    }
}

/// MOCK_CODEX_VERSION_STALL and MOCK_CODEX_CATALOG_STALL: a launch that never
/// answers, with a descendant (this binary as an app-server helper, which only
/// lives) holding the same output. Both pids and the directory it runs in,
/// which says which of oneharness's launches this is, are written whole, by a
/// rename, once both run.
fn stall(path: &std::path::Path) -> ! {
    let mut descendant = std::process::Command::new(
        std::env::current_exe().unwrap_or_else(|e| refuse(&format!("no current exe: {e}"))),
    )
    .env("ONEHARNESS_MOCK_APP_SERVER_HELPER", "1")
    .stdin(std::process::Stdio::null())
    .spawn()
    .unwrap_or_else(|e| refuse(&format!("cannot start the stalled probe's descendant: {e}")));
    let partial = path.with_extension("partial");
    let cwd =
        std::env::current_dir().unwrap_or_else(|e| refuse(&format!("no working directory: {e}")));
    let pids = format!(
        "{}\n{}\n{}\n",
        std::process::id(),
        descendant.id(),
        cwd.display()
    );
    if let Err(e) = std::fs::write(&partial, pids).and_then(|()| std::fs::rename(&partial, path)) {
        refuse(&format!("cannot write {}: {e}", path.display()));
    }
    // The descendant only lives, so this waits as long as something lets it.
    let _ = descendant.wait();
    loop {
        std::thread::sleep(std::time::Duration::from_secs(3600));
    }
}

/// The last `-c model_catalog_json=<value>` in `argv`, decoded the way Codex
/// reads a `-c` value: as TOML (through the same `toml` parser oneharness
/// writes it with, so a literal `'…'`, a basic `"…"` and every escape decode as
/// they would in Codex), else as the raw text, since Codex reads a `-c` value
/// that is no TOML as a string. A quoted value that is no TOML string stops the
/// mock rather than standing for a path with its quotes in it.
fn codex_model_catalog_arg(argv: &[String]) -> Option<String> {
    let value = argv
        .windows(2)
        .filter(|pair| pair[0] == "-c")
        .filter_map(|pair| pair[1].strip_prefix("model_catalog_json="))
        .next_back()?;
    if let Some(path) = toml_string(value) {
        return Some(path);
    }
    if value.starts_with(['"', '\'']) {
        refuse(&format!(
            "model_catalog_json `{value}` is quoted but no TOML string"
        ));
    }
    Some(value.to_string())
}

/// `value` decoded as a TOML string, as Codex reads a `-c key=<value>`: a
/// literal `'…'` (what oneharness writes for a path with a backslash, so every
/// Windows path) or a basic `"…"`; `None` when it is no TOML string.
fn toml_string(value: &str) -> Option<String> {
    toml::from_str::<toml::Table>(&format!("value = {value}"))
        .ok()
        .and_then(|table| table.get("value")?.as_str().map(str::to_string))
}

/// An argument's `=` value as the path it may name: its TOML string where it
/// is one, else the raw text (a flag's `--x=<path>`).
fn toml_string_or_raw(value: &str) -> String {
    toml_string(value).unwrap_or_else(|| value.to_string())
}

fn epoch_ms() -> u64 {
    let since = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("the clock is past the epoch");
    u64::try_from(since.as_millis()).expect("milliseconds fit")
}

// llmlint: ignore-block[contracts_have_one_source_or_a_drift_gate] The cache's shape (`fetched_at`, `client_version`, `models`) is real Codex's `models_cache.json` as read on this repository's live host; its one other reader is `domain::model_catalog::read_codex_cache`, whose unit tests pin the same fields, and the refresh journeys fail if the two disagree. The fetch itself stands in for Codex's request to its models endpoint, which the live network breakdown (`scripts/codex-network-breakdown.py`) measures.
/// MOCK_CODEX_CATALOG_LOG: what a Codex process started with `argv` did about
/// its model catalog, appended as one JSON line. Only a launch of a subcommand
/// that starts Codex (`exec`, `app-server`) is recorded.
fn codex_model_catalog(path: &str, argv: &[String]) {
    let Some(subcommand) = argv
        .first()
        .filter(|first| matches!(first.as_str(), "exec" | "app-server"))
    else {
        return;
    };
    let started_ms = epoch_ms();
    // Codex's own default when CODEX_HOME is unset: `.codex` in the user's home.
    let home = std::env::var("CODEX_HOME").unwrap_or_else(|_| {
        let user = std::env::var(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
            .expect("MOCK_CODEX_CATALOG_LOG needs CODEX_HOME or a home directory for ~/.codex");
        std::path::Path::new(&user)
            .join(".codex")
            .display()
            .to_string()
    });
    let catalog = codex_model_catalog_arg(argv);
    let mut line = serde_json::json!({
        "subcommand": subcommand,
        "pid": std::process::id(),
        "started_ms": started_ms,
        "codex_home": home,
        "catalog": catalog,
        "fetch": null,
        "apps": codex_feature_enabled(argv, "apps"),
        "argv": argv,
    });
    let fault = mock_var("MOCK_CODEX_CATALOG_FAULT").unwrap_or_default();
    if !matches!(fault.as_str(), "" | "fail" | "hang" | "exit") {
        refuse(&format!(
            "MOCK_CODEX_CATALOG_FAULT must be `fail`, `hang` or `exit`, got `{fault}`"
        ));
    }
    if let Some(catalog) = &catalog {
        let models = std::fs::read_to_string(catalog)
            .ok()
            .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
            .and_then(|value| value["models"].as_array().cloned())
            .filter(|models| !models.is_empty());
        let Some(models) = models else {
            let _ = writeln!(
                std::io::stderr(),
                "mock codex: model_catalog_json `{catalog}` is missing or has no models"
            );
            std::process::exit(1);
        };
        line["catalog_models"] = models.len().into();
        line["catalog_fetch_id"] = models[0]["mock_fetch_id"].clone();
    } else {
        if subcommand == "app-server" {
            if let Some(path) = mock_var_os("MOCK_CODEX_CATALOG_STALL") {
                stall(std::path::Path::new(&path));
            }
        }
        if let Some(ms) = millis_knob("MOCK_CODEX_CATALOG_FETCH_MS") {
            std::thread::sleep(std::time::Duration::from_millis(ms));
        }
        line["fetch"] = match fault.as_str() {
            "fail" | "exit" => "failed".into(),
            "hang" => "hung".into(),
            _ => {
                let now = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .expect("the clock is past the epoch");
                let fetched_at = format!(
                    "{}.{:09}Z",
                    oneharness_core::domain::history::format_rfc3339(
                        i64::try_from(now.as_secs()).expect("seconds fit")
                    )
                    .trim_end_matches('Z'),
                    now.subsec_nanos()
                );
                let version = mock_var("MOCK_CODEX_CACHE_VERSION")
                    .or_else(|_| mock_var("MOCK_CODEX_VERSION"))
                    .unwrap_or_else(|_| "0.0.0".into());
                let mut cache = serde_json::json!({
                    "fetched_at": fetched_at,
                    "etag": "W/\"mock\"",
                    "client_version": version,
                    "models": [
                        {"slug": "mock-model-a", "display_name": "Mock A", "mock_fetch_id": fetched_at},
                        {"slug": "mock-model-b", "display_name": "Mock B", "mock_fetch_id": fetched_at},
                    ],
                });
                let corrupt = mock_var("MOCK_CODEX_CACHE_CORRUPT").unwrap_or_default();
                match corrupt.as_str() {
                    "" | "json" => {}
                    "time" => cache["fetched_at"] = "not a time".into(),
                    "empty" => cache["models"] = serde_json::json!([]),
                    "models" => cache["models"] = serde_json::json!([null]),
                    other => refuse(&format!(
                        "MOCK_CODEX_CACHE_CORRUPT must be `json`, `time`, `empty` or `models`, got `{other}`"
                    )),
                }
                let text = if corrupt == "json" {
                    "{\"models\":".to_string()
                } else {
                    cache.to_string()
                };
                let cache_path = std::path::Path::new(&home).join("models_cache.json");
                let temp = cache_path.with_extension(format!("{}.tmp", std::process::id()));
                std::fs::write(&temp, text)
                    .and_then(|()| std::fs::rename(&temp, &cache_path))
                    .expect("the mock's models_cache.json could not be written");
                line["fetched_ms"] = u64::try_from(now.as_millis())
                    .expect("milliseconds fit")
                    .into();
                line["fetch_id"] = fetched_at.into();
                "ok".into()
            }
        };
    }
    let mut log = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .expect("MOCK_CODEX_CATALOG_LOG could not be opened");
    // One write per line, so launches appending at once never interleave.
    log.write_all(format!("{line}\n").as_bytes())
        .expect("MOCK_CODEX_CATALOG_LOG could not be written");
    drop(log);
    if fault == "exit" && catalog.is_none() && subcommand == "app-server" {
        std::process::exit(1);
    }
    if mock_var_os("MOCK_CODEX_CATALOG_THEN_EXIT").is_some()
        && catalog.is_none()
        && subcommand == "app-server"
    {
        std::process::exit(0);
    }
    if fault == "hang" && catalog.is_none() && subcommand == "app-server" {
        let _ = std::io::copy(&mut std::io::stdin(), &mut std::io::sink());
        std::process::exit(0);
    }
}
// llmlint: ignore-end[contracts_have_one_source_or_a_drift_gate]

/// The stdout scripted for this invocation: MOCK_STDOUT_<attempt> when the
/// attempt is counted and that knob is set, else MOCK_STDOUT, else `default`.
fn scripted_stdout(attempt: Option<u32>, default: &str) -> String {
    attempt
        .and_then(|n| std::env::var(format!("MOCK_STDOUT_{n}")).ok())
        .or_else(|| std::env::var("MOCK_STDOUT").ok())
        .unwrap_or_else(|| default.to_string())
}

/// Read `wanted` newline-terminated request lines from stdin, then keep
/// listening for a window, and report whether stdin reached EOF.
///
/// Reading on a thread is what makes both of those observable at once: a caller
/// may hold stdin open for as long as it waits for an answer, so a blocking read
/// past the last request would never return, and yet the *absence* of an extra
/// line and the arrival of EOF are each something a test has to be able to see.
/// The window is `delay` when a reply delay was asked for (the caller's EOF has
/// to be noticed inside it) and otherwise a short grace when the requests are
/// being logged.
fn read_requests(wanted: usize, delay: u64, recording: bool) -> (Vec<String>, bool) {
    let (sender, receiver) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let stdin = std::io::stdin();
        loop {
            let mut line = String::new();
            match std::io::BufRead::read_line(&mut stdin.lock(), &mut line) {
                Ok(0) | Err(_) => return,
                Ok(_) => {
                    if sender
                        .send(line.trim_end_matches(['\r', '\n']).to_string())
                        .is_err()
                    {
                        return;
                    }
                }
            }
        }
    });

    let mut requests = Vec::new();
    let mut saw_eof = false;
    while requests.len() < wanted && !saw_eof {
        match receiver.recv() {
            Ok(line) => requests.push(line),
            Err(_) => saw_eof = true,
        }
    }

    let window = if delay > 0 {
        std::time::Duration::from_millis(delay)
    } else if recording {
        EXTRA_REQUEST_GRACE
    } else {
        std::time::Duration::ZERO
    };
    let deadline = std::time::Instant::now() + window;
    while !saw_eof {
        let Some(remaining) = deadline.checked_duration_since(std::time::Instant::now()) else {
            break;
        };
        match receiver.recv_timeout(remaining) {
            Ok(line) => requests.push(line),
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => break,
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => saw_eof = true,
        }
    }
    (requests, saw_eof)
}

/// Return the value immediately following `flag`, matching the simple
/// flag/value shapes emitted by every adapter that selects an output format.
fn arg_value_after<'a>(argv: &'a [String], flag: &str) -> Option<&'a str> {
    argv.iter()
        .position(|arg| arg == flag)
        .and_then(|index| argv.get(index + 1))
        .map(String::as_str)
}

/// Remove top-level session handles from a JSON document or JSONL transcript.
/// The fake harness is shared by every adapter, so its scripted stdout must not
/// expose an id in an argv mode where the real harness would omit it.
fn without_session_fields(stdout: &str, fields: &[&str]) -> String {
    fn remove(value: &mut serde_json::Value, fields: &[&str]) {
        match value {
            serde_json::Value::Object(object) => {
                for field in fields {
                    object.remove(*field);
                }
            }
            serde_json::Value::Array(values) => {
                for value in values {
                    remove(value, fields);
                }
            }
            _ => {}
        }
    }

    if let Ok(mut value) = serde_json::from_str::<serde_json::Value>(stdout.trim()) {
        remove(&mut value, fields);
        return serde_json::to_string(&value).unwrap_or_else(|_| stdout.to_string());
    }

    stdout
        .lines()
        .map(|line| {
            let Ok(mut value) = serde_json::from_str::<serde_json::Value>(line.trim()) else {
                return line.to_string();
            };
            remove(&mut value, fields);
            serde_json::to_string(&value).unwrap_or_else(|_| line.to_string())
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Make scripted session output obey the real harness's format contract. In
/// particular, Codex emits `thread_id` only under `exec --json`, and Qwen emits
/// `session_id` only in its JSON output modes. The remaining adapters are kept
/// honest here too so future session tests cannot accidentally prove a text-only
/// invocation captured an id that the real CLI would never print.
fn session_faithful_stdout(argv: &[String], stdout: String) -> String {
    let is_codex = argv.first().is_some_and(|arg| arg == "exec");
    if is_codex {
        return if argv.iter().any(|arg| arg == "--json") {
            without_session_fields(&stdout, &["session_id", "sessionID"])
        } else {
            without_session_fields(&stdout, &["session_id", "sessionID", "thread_id"])
        };
    }

    let format = arg_value_after(argv, "--output-format");
    let is_qwen = argv
        .iter()
        .any(|arg| arg == "--approval-mode" || arg == "--yolo");
    if is_qwen {
        return if matches!(format, Some("json" | "stream-json")) {
            without_session_fields(&stdout, &["sessionID", "thread_id"])
        } else {
            without_session_fields(&stdout, &["session_id", "sessionID", "thread_id"])
        };
    }

    let is_claude = argv.iter().any(|arg| arg == "--permission-mode");
    if is_claude {
        return if matches!(format, Some("json" | "stream-json")) {
            without_session_fields(&stdout, &["sessionID", "thread_id"])
        } else {
            without_session_fields(&stdout, &["session_id", "sessionID", "thread_id"])
        };
    }

    let is_cursor = argv.first().is_some_and(|arg| arg == "-p")
        && argv.iter().any(|arg| arg == "--force" || arg == "--trust")
        && argv.iter().any(|arg| arg == "--output-format");
    if is_cursor {
        return if format == Some("stream-json") {
            without_session_fields(&stdout, &["sessionID", "thread_id"])
        } else {
            without_session_fields(&stdout, &["session_id", "sessionID", "thread_id"])
        };
    }

    let opencode_format = arg_value_after(argv, "--format");
    let is_opencode = argv.first().is_some_and(|arg| arg == "run") && opencode_format.is_some();
    if is_opencode {
        return if opencode_format == Some("json") {
            without_session_fields(&stdout, &["session_id", "thread_id"])
        } else {
            without_session_fields(&stdout, &["session_id", "sessionID", "thread_id"])
        };
    }

    let cannot_emit_session = (argv.first().is_some_and(|arg| arg == "run")
        && argv
            .iter()
            .any(|arg| arg == "--with-builtin" || arg == "-q"))
        || argv.iter().any(|arg| arg == "--no-ask-user");
    if cannot_emit_session {
        return without_session_fields(&stdout, &["session_id", "sessionID", "thread_id"]);
    }

    stdout
}

#[cfg(windows)]
fn run_native_descendant() -> ! {
    let run_for = std::env::var("MOCK_NATIVE_GRANDCHILD_MS")
        .ok()
        .and_then(|value| value.parse::<u64>().ok())
        .unwrap_or(1);
    let mut tick_file = std::env::var("MOCK_TICK_FILE").ok().and_then(|path| {
        std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
            .ok()
    });
    let mut tick = || {
        if let Some(file) = tick_file.as_mut() {
            let _ = file.write_all(b"x");
            let _ = file.flush();
        }
    };

    // Write the durable witness before the first stream line. A streaming
    // consumer can stop on that line and still prove this descendant existed.
    tick();
    if let Ok(text) = std::env::var("MOCK_STDOUT") {
        let _ = std::io::stdout().write_all(text.as_bytes());
        let _ = std::io::stdout().flush();
    }
    if let Ok(text) = std::env::var("MOCK_STDERR") {
        let _ = std::io::stderr().write_all(text.as_bytes());
        let _ = std::io::stderr().flush();
    }

    let deadline = std::time::Instant::now() + std::time::Duration::from_millis(run_for);
    while std::time::Instant::now() < deadline {
        tick();
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    std::process::exit(0);
}

/// How the mock control server is asked to break, parsed at the boundary.
///
/// An enum rather than the raw string: an unrecognized value read as "no fault"
/// would turn a misspelled knob into a passing happy-path run, which is the one
/// outcome a fault test must never quietly produce.
#[derive(Clone, Copy, PartialEq, Eq)]
enum HttpControlFault {
    None,
    NeverReady,
    FirstCandidateDies,
    LosePort,
    SilentServer,
    RefuseSession,
    NoSessionId,
    ForeignPermission,
    CloseStream,
    RefusePrompt,
    HangPrompt,
    SlowTurn,
    TerminalStep,
    RefuseEvents,
    UnreadableEvents,
    RedirectInterrupt,
    RedirectedTurn,
    RefuseRedirect,
    DieAfterInterrupt,
    EndBeforeInterrupt,
    DropRedirect,
}

impl HttpControlFault {
    fn from_env() -> Self {
        match std::env::var("MOCK_HTTP_CONTROL_FAULT")
            .unwrap_or_default()
            .as_str()
        {
            "" => HttpControlFault::None,
            "never-ready" => HttpControlFault::NeverReady,
            "first-candidate-dies" => HttpControlFault::FirstCandidateDies,
            "lose-port" => HttpControlFault::LosePort,
            "silent-server" => HttpControlFault::SilentServer,
            "refuse-session" => HttpControlFault::RefuseSession,
            "no-session-id" => HttpControlFault::NoSessionId,
            "foreign-permission" => HttpControlFault::ForeignPermission,
            "close-stream" => HttpControlFault::CloseStream,
            "refuse-prompt" => HttpControlFault::RefusePrompt,
            "hang-prompt" => HttpControlFault::HangPrompt,
            "slow-turn" => HttpControlFault::SlowTurn,
            "terminal-step" => HttpControlFault::TerminalStep,
            "refuse-events" => HttpControlFault::RefuseEvents,
            "unreadable-events" => HttpControlFault::UnreadableEvents,
            "redirect-interrupt" => HttpControlFault::RedirectInterrupt,
            "redirected-turn" => HttpControlFault::RedirectedTurn,
            "refuse-redirect" => HttpControlFault::RefuseRedirect,
            "die-after-interrupt" => HttpControlFault::DieAfterInterrupt,
            "end-before-interrupt" => HttpControlFault::EndBeforeInterrupt,
            "drop-redirect" => HttpControlFault::DropRedirect,
            other => panic!("mock harness: MOCK_HTTP_CONTROL_FAULT names no fault: `{other}`"),
        }
    }
}

/// Deterministic model reply for the live delivery helper's inert marker turns.
fn long_receipt_text(prompt: &str) -> String {
    let marker = |prefix: &str| {
        prompt
            .split_whitespace()
            .find(|word| word.starts_with(prefix))
            .unwrap_or("")
            .trim_end_matches(['.', ',', ';'])
            .to_string()
    };
    let user = if prompt.contains("SECONDONEHARNESS-LIVE-") {
        marker("SECONDONEHARNESS-LIVE-")
    } else {
        marker("ONEHARNESS-LIVE-")
    };
    let user = if std::env::var_os("MOCK_LONG_OMIT_USER").is_some() {
        String::new()
    } else {
        user
    };
    let system = if std::env::var_os("MOCK_LONG_OMIT_SYSTEM").is_some() {
        String::new()
    } else {
        marker("SYSTEMONEHARNESS-LIVE-")
    };
    if prompt.contains("Return a JSON object") {
        // A recorded model answer for the system field, with `{}` standing for
        // the delivered marker (empty when it was not delivered).
        let system = match std::env::var("MOCK_LONG_STRUCTURED_SYSTEM") {
            Ok(answer) => answer.replace("{}", &system),
            Err(_) => system,
        };
        serde_json::json!({"user":user,"system":system}).to_string()
    } else if let Ok(answer) = std::env::var("MOCK_LONG_TEXT") {
        // A recorded plain answer, `{}` standing for the delivered system marker.
        answer.replace("{}", &system)
    } else {
        format!("{user} {system}")
    }
}

/// Record the model request the way real qwen's `--openai-logging-dir` does:
/// one `openai-*.json` per request, the turn's text in its user message. With
/// MOCK_LONG_LOG_OMIT_SYSTEM the system marker never reaches that request.
fn write_qwen_request_log(dir: &str, prompt: &str) {
    let text = long_request_text(prompt);
    // llmlint: ignore[contracts_have_one_source_or_a_drift_gate] This is the shape real qwen 0.21's --openai-logging-dir writes (OpenAILogger.logInteraction: request.messages, user content as text parts). Real qwen is its drift alarm: `just live-qwen` runs oh_long_prompt_enforce against the real CLI, and a reader that no longer finds the markers in qwen's own log fails that journey closed ("no model request recorded" / "system marker missing"), never a false pass.
    let record = serde_json::json!({
        "request": {"messages": [
            {"role": "system", "content": "mock qwen system prompt"},
            {"role": "user", "content": [{"type": "text", "text": text}]},
        ]},
        "response": null,
    });
    std::fs::create_dir_all(dir).expect("create qwen request log dir");
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let path =
        std::path::Path::new(dir).join(format!("openai-{nanos}-{}.json", std::process::id()));
    std::fs::write(path, record.to_string()).expect("write qwen request log");
}

/// The turn's text as the harness's own record holds it: with
/// MOCK_LONG_LOG_OMIT_SYSTEM the system marker never reached the model request.
fn long_request_text(prompt: &str) -> String {
    if std::env::var_os("MOCK_LONG_LOG_OMIT_SYSTEM").is_none() {
        return prompt.to_string();
    }
    prompt
        .split(' ')
        .filter(|word| !word.starts_with("SYSTEMONEHARNESS-LIVE-"))
        .collect::<Vec<_>>()
        .join(" ")
}

/// Where the opencode session store keeps `sid`. A session id comes off an argv
/// or a URL, so anything but a plain id is refused rather than joined as a path.
fn opencode_session_path(store: &str, sid: &str) -> std::path::PathBuf {
    assert!(
        !sid.is_empty() && sid.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'),
        "mock harness: `{sid}` is not an opencode session id"
    );
    std::path::Path::new(store).join(format!("{sid}.json"))
}

/// Record one answered turn in session `sid` the way opencode's store does: a
/// user message holding the text sent to the model, then the assistant's reply.
fn record_opencode_turn(store: &str, sid: &str, prompt: &str, reply: &str) {
    let path = opencode_session_path(store, sid);
    let mut session = std::fs::read_to_string(&path)
        .ok()
        .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
        .unwrap_or_else(|| serde_json::json!({"info": {"id": sid}, "messages": []}));
    // llmlint: ignore[contracts_have_one_source_or_a_drift_gate] This is the shape real opencode 1.18's `export SID` prints (messages[].info.role, messages[].parts[] of type text). Real opencode is its drift alarm: `just live-opencode` runs oh_long_prompt_enforce against the real CLI, and a reader that no longer finds the markers in that export fails the journey closed ("system marker missing from every recorded model request"), never a false pass.
    let turn = [
        serde_json::json!({"info": {"role": "user", "sessionID": sid},
            "parts": [{"type": "text", "text": long_request_text(prompt)}]}),
        serde_json::json!({"info": {"role": "assistant", "sessionID": sid},
            "parts": [{"type": "text", "text": reply}]}),
    ];
    session["messages"]
        .as_array_mut()
        .expect("the mock opencode session holds a message list")
        .extend(turn);
    std::fs::create_dir_all(store).expect("create the mock opencode session store");
    std::fs::write(path, session.to_string()).expect("write the mock opencode session");
}

/// `opencode export SID`: the stored session on stdout, or opencode's refusal.
fn export_opencode_session(store: &str, sid: Option<&str>) -> ! {
    let Some(sid) = sid else {
        let _ = writeln!(std::io::stderr(), "mock harness: export names no session");
        std::process::exit(1);
    };
    let export = std::env::var("MOCK_OPENCODE_EXPORT").ok();
    if export.as_deref() == Some("fail") {
        let _ = writeln!(std::io::stderr(), "Error: mock export refused {sid}");
        std::process::exit(1);
    }
    match std::fs::read_to_string(opencode_session_path(store, sid)) {
        Ok(session) => {
            let _ = writeln!(std::io::stderr(), "Exporting session: {sid}");
            if export.as_deref() == Some("malformed") {
                // A session cut off mid-JSON, as a drained pipe once delivered it.
                let half = session.chars().count() / 2;
                print!("{}", session.chars().take(half).collect::<String>());
                std::process::exit(0);
            }
            println!("{session}");
            std::process::exit(0);
        }
        Err(_) => {
            let _ = writeln!(std::io::stderr(), "Session not found: {sid}");
            std::process::exit(1);
        }
    }
}

// llmlint: ignore-block[contracts_have_one_source_or_a_drift_gate] The session list and `session show --json` documents below are crush v0.87.0's real shape, captured byte for byte in tests/fixtures/crush-0.87.0-session-*.json, which the engine's reader is unit-tested against; the mock writes those same fields for the turns a test scripts. The producer is gated live: ci.yml's `check` job runs `just live-crush` against the real installed crush on every pull request that changes crates/**, and scripts/e2e-crush.sh fails it when a real run cannot be read back from the store.
/// The value of a crush flag in either spelling (`--flag value` or
/// `--flag=value`, long or short), as crush reads it: nothing past a `--`.
fn crush_flag(argv: &[String], names: [&str; 2]) -> Option<String> {
    let flags = argv
        .iter()
        .position(|arg| arg == "--")
        .map_or(argv, |end| &argv[..end]);
    flags.iter().enumerate().find_map(|(at, arg)| {
        names.iter().find_map(|name| {
            if arg == name {
                flags.get(at + 1).cloned()
            } else {
                arg.strip_prefix(&format!("{name}=")).map(str::to_string)
            }
        })
    })
}

/// Where the mock crush store keeps one session's `session show --json` document.
fn crush_session_path(store: &str, sid: &str) -> std::path::PathBuf {
    assert!(
        !sid.is_empty() && sid.chars().all(|c| c.is_ascii_alphanumeric() || c == '-'),
        "mock harness: `{sid}` is not a crush session id"
    );
    std::path::Path::new(store).join(format!("{sid}.json"))
}

/// The directory holding one list entry per session the mock store created.
/// Each run writes only its own entry and `session list` gathers them, so
/// runs sharing the store at once never overwrite each other's sessions, as
/// crush's database never loses a concurrent insert.
fn crush_listed_dir(store: &str) -> std::path::PathBuf {
    std::path::Path::new(store).join("listed")
}

/// Write `contents` to `path` whole or not at all: a temporary file of this
/// process's own beside it, renamed over it, so a concurrent reader never
/// sees half a document.
fn write_whole(path: &std::path::Path, contents: &str) {
    let mut temporary = path.as_os_str().to_owned();
    temporary.push(format!(".tmp-{}", std::process::id()));
    let temporary = std::path::PathBuf::from(temporary);
    std::fs::write(&temporary, contents).expect("write the mock crush store file");
    std::fs::rename(&temporary, path).expect("publish the mock crush store file");
}

/// The prompt a `crush run` sends, as crush stores it: what was piped to its
/// stdin and a blank line, then its positional arguments joined with spaces,
/// everything past crush's own `--` included (`MaybePrependStdin`). Reading
/// stdin here consumes it, so a run recording a crush turn pipes nothing to
/// the mock's other stdin readers.
fn crush_prompt(argv: &[String]) -> String {
    const VALUED: [&str; 12] = [
        "-m",
        "--model",
        "--small-model",
        "--reasoning-effort",
        "-s",
        "--session",
        "-D",
        "--data-dir",
        "-c",
        "--cwd",
        "-H",
        "--host",
    ];
    let mut words = Vec::new();
    let mut args = argv.iter().skip(1);
    while let Some(arg) = args.next() {
        if arg == "--" {
            words.extend(args.by_ref().cloned());
        } else if !arg.starts_with('-') {
            words.push(arg.clone());
        } else if VALUED.contains(&arg.as_str()) {
            args.next();
        }
    }
    let args = words.join(" ");
    // Crush reads no stdin from a terminal, and neither does the mock.
    if std::io::IsTerminal::is_terminal(&std::io::stdin()) {
        return args;
    }
    let mut piped = String::new();
    std::io::Read::read_to_string(&mut std::io::stdin(), &mut piped)
        .expect("mock harness: read the prompt piped to crush run");
    format!("{piped}\n\n{args}")
}

/// Record one `crush run` turn the way crush's store does: the session it
/// continues (`--session`) or a new one created now, gaining the prompt as a
/// user message and the whole reply as an assistant message — whatever the run
/// then prints.
fn record_crush_turn(store: &str, argv: &[String], reply: &str) {
    let prompt = crush_prompt(argv);
    let listed = crush_listed_dir(store);
    std::fs::create_dir_all(&listed).expect("create the mock crush session store");
    let sid = crush_flag(argv, ["--session", "-s"]).unwrap_or_else(|| {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let sid = format!("mock-{nanos}-{}", std::process::id());
        let created = oneharness_core::domain::history::format_rfc3339(
            i64::try_from(epoch_ms() / 1_000).expect("seconds fit"),
        );
        let entry = serde_json::json!({"id": sid, "uuid": sid, "title": "mock",
            "created": created, "modified": created});
        write_whole(&listed.join(format!("{sid}.json")), &entry.to_string());
        sid
    });
    let path = crush_session_path(store, &sid);
    let mut session = std::fs::read_to_string(&path)
        .ok()
        .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
        .unwrap_or_else(|| serde_json::json!({"meta": {"uuid": sid}, "messages": []}));
    // A JSON array is a turn of several assistant messages, a tool call
    // between each, as crush stores a turn that used tools.
    let replies: Vec<String> =
        serde_json::from_str(reply).unwrap_or_else(|_| vec![reply.to_string()]);
    let messages = session["messages"]
        .as_array_mut()
        .expect("the mock crush session holds a message list");
    messages.push(serde_json::json!({"role": "user", "parts": [{"type": "text", "text": prompt}]}));
    for (index, text) in replies.iter().enumerate() {
        if index > 0 {
            messages.push(
                serde_json::json!({"role": "tool", "parts": [{"type": "tool_result",
                "tool_call_id": format!("call_{index}"), "name": "ls", "content": "."}]}),
            );
        }
        let last = index + 1 == replies.len();
        let finish = if last { "end_turn" } else { "tool_use" };
        let mut parts = vec![serde_json::json!({"type": "text", "text": text})];
        if !last {
            parts.push(serde_json::json!({"type": "tool_call",
                "tool_call_id": format!("call_{}", index + 1), "name": "ls", "input": "{}"}));
        }
        parts.push(serde_json::json!({"type": "finish", "reason": finish}));
        messages.push(serde_json::json!({"role": "assistant", "parts": parts}));
    }
    write_whole(&path, &session.to_string());
}

/// `crush session list --json`'s document: every session the store created,
/// oldest first, or `None` when the store was never created.
fn crush_session_list(store: &str) -> Option<String> {
    let entries = std::fs::read_dir(crush_listed_dir(store)).ok()?;
    let mut listed: Vec<serde_json::Value> = entries
        .filter_map(Result::ok)
        .filter(|entry| entry.path().extension().is_some_and(|ext| ext == "json"))
        .map(|entry| {
            let text = std::fs::read_to_string(entry.path()).expect("read a mock crush listing");
            serde_json::from_str(&text).expect("a mock crush listing is JSON")
        })
        .collect();
    let key = |session: &serde_json::Value| {
        (
            session["created"].as_str().unwrap_or_default().to_string(),
            session["id"].as_str().unwrap_or_default().to_string(),
        )
    };
    listed.sort_by_key(key);
    Some(serde_json::Value::from(listed).to_string())
}

/// `crush session list --json` / `crush session show <id> --json` against the
/// mock store, or crush's refusal when it cannot open it
/// (`MOCK_CRUSH_STORE_READ=fail`), or the document cut off mid-JSON
/// (`MOCK_CRUSH_STORE_READ=malformed`), or a list naming one session with an
/// id crush never mints (`=bad-id`) or a creation time that is no instant
/// (`=bad-time`).
fn answer_crush_session(store: &str, argv: &[String]) -> ! {
    if std::env::var("MOCK_CRUSH_STORE_READ").as_deref() == Ok("silent-fail") {
        std::process::exit(1);
    }
    if std::env::var("MOCK_CRUSH_STORE_READ").as_deref() == Ok("fail") {
        let _ = writeln!(
            std::io::stderr(),
            "Error: failed to connect to database: unable to open database file"
        );
        std::process::exit(1);
    }
    let path = match argv.get(1).map(String::as_str) {
        Some("list") => None,
        Some("show") => Some(crush_session_path(
            store,
            argv.get(2).map_or("", String::as_str),
        )),
        other => {
            let _ = writeln!(
                std::io::stderr(),
                "Error: unknown session command {other:?}"
            );
            std::process::exit(1);
        }
    };
    let now = oneharness_core::domain::history::format_rfc3339(
        i64::try_from(epoch_ms() / 1_000).expect("seconds fit"),
    );
    let listed = |uuid: &str, created: &str| {
        serde_json::json!([{"id": uuid, "uuid": uuid, "title": "mock",
            "created": created, "modified": created}])
        .to_string()
    };
    if argv.get(1).map(String::as_str) == Some("list") {
        match std::env::var("MOCK_CRUSH_STORE_READ").as_deref() {
            Ok("bad-id") => {
                println!("{}", listed("--help", &now));
                std::process::exit(0);
            }
            Ok("bad-time") => {
                println!("{}", listed("mock-1", "yesterday"));
                std::process::exit(0);
            }
            _ => {}
        }
    }
    // A store with no sessions lists none, as crush's own fresh store does.
    let document = match path {
        Some(path) => std::fs::read_to_string(path).ok(),
        None => Some(crush_session_list(store).unwrap_or_else(|| "[]".to_string())),
    };
    match document {
        Some(document) => {
            if std::env::var("MOCK_CRUSH_STORE_READ").as_deref() == Ok("malformed") {
                // A document cut off mid-JSON.
                let half = document.chars().count() / 2;
                println!("{}", document.chars().take(half).collect::<String>());
            } else {
                println!("{document}");
            }
            std::process::exit(0);
        }
        None => {
            let _ = writeln!(std::io::stderr(), "Error: session not found");
            std::process::exit(1);
        }
    }
}

// llmlint: ignore-end[contracts_have_one_source_or_a_drift_gate]

/// Crush wire shapes are the same fixtures as io::http_turn::crush_redirects,
/// reached here through the real CLI's server launch and Unix HTTP transport.
#[cfg(unix)]
fn run_crush_http_server(log: &str, argv: &[String]) -> ! {
    use serde_json::Value;
    use std::io::{BufRead, Read};
    use std::sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    };
    let address = argv
        .windows(2)
        .find(|w| w[0] == "-H")
        .and_then(|w| w[1].strip_prefix("unix://"))
        .expect("crush Unix server address");
    let listener = std::os::unix::net::UnixListener::bind(address).expect("bind crush fixture");
    let admitted = Arc::new(AtomicBool::new(false));
    for stream in listener.incoming() {
        let mut stream = stream.expect("accept crush request");
        let log = log.to_string();
        let admitted = Arc::clone(&admitted);
        std::thread::spawn(move || {
            let mut reader =
                std::io::BufReader::new(stream.try_clone().expect("clone crush stream"));
            let mut line = String::new();
            reader
                .by_ref()
                .take(8192)
                .read_line(&mut line)
                .expect("read request");
            let path = line
                .split_whitespace()
                .nth(1)
                .expect("request path")
                .to_string();
            let mut length = 0;
            let mut complete = false;
            for _ in 0..64 {
                let mut header = String::new();
                reader
                    .by_ref()
                    .take(8192)
                    .read_line(&mut header)
                    .expect("read header");
                if header == "\r\n" {
                    complete = true;
                    break;
                }
                if let Some(value) = header.to_ascii_lowercase().strip_prefix("content-length:") {
                    length = value.trim().parse::<usize>().expect("numeric body length");
                    assert!(length <= 1024 * 1024, "bounded body");
                }
            }
            assert!(complete, "terminated HTTP headers");
            let mut bytes = vec![0; length];
            reader.read_exact(&mut bytes).expect("read body");
            let body: Value = if bytes.is_empty() {
                Value::Null
            } else {
                serde_json::from_slice(&bytes).expect("JSON body")
            };
            let mut file = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(log)
                .expect("open crush log");
            file.write_all(
                format!("{}\n", serde_json::json!({"path":path,"body":body})).as_bytes(),
            )
            .expect("log crush request");
            if path.contains("/events") {
                write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\n\r\n"
                )
                .expect("event headers");
                stream.flush().expect("flush headers");
                let until = std::time::Instant::now() + std::time::Duration::from_secs(20);
                while !admitted.load(Ordering::SeqCst) && std::time::Instant::now() < until {
                    std::thread::sleep(std::time::Duration::from_millis(5));
                }
                assert!(admitted.load(Ordering::SeqCst), "turn admitted");
                write!(stream, "data: {{\"type\":\"message\",\"payload\":{{\"type\":\"created\",\"payload\":{{}}}}}}\n\ndata: {{\"type\":\"run_complete\",\"payload\":{{\"type\":\"created\",\"payload\":{{}}}}}}\n\n").expect("completion event");
                stream.flush().expect("flush completion");
                exit_shortly();
            } else if path.contains("/permissions/skip") {
                // The route crush v0.100 removed in favor of
                // `permissions/mode`, answered as that release's mux does.
                let response = "404 page not found\n";
                write!(stream, "HTTP/1.1 404 Not Found\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{response}", response.len()).expect("HTTP reply");
                stream.flush().expect("flush reply");
            } else {
                let response = if path == "/v1/workspaces" {
                    r#"{"id":"ws-1"}"#
                } else if path.contains("/sessions?") {
                    r#"{"id":"sid-1"}"#
                } else {
                    "{}"
                };
                let status = if path.contains("/agent") {
                    "202 Accepted"
                } else {
                    "200 OK"
                };
                write!(stream, "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{response}", response.len()).expect("HTTP reply");
                stream.flush().expect("flush reply");
                if path.contains("/agent") {
                    assert!(body["prompt"].is_string());
                    admitted.store(true, Ordering::SeqCst);
                }
            }
        });
    }
    std::process::exit(0);
}

/// The largest request body the mock control server will reserve room for. A
/// control request is a small JSON object; the bound exists because the number
/// that sizes the allocation arrives on the socket.
const MAX_REQUEST_BODY: usize = 1 << 20;

/// The largest request line or header line it will hold. Both end at a newline
/// the *peer* sends, so without a bound the peer chooses how much this fixture
/// accumulates before it has validated anything at all.
const MAX_HEAD_LINE: usize = 16 * 1024;

/// Read one head line into `line`, or `None` when it outgrew [`MAX_HEAD_LINE`]
/// before ending. `Some(0)` is the end of the stream.
fn read_bounded_line<R: std::io::BufRead>(reader: &mut R, line: &mut String) -> Option<usize> {
    use std::io::Read;
    match std::io::BufRead::read_line(&mut reader.take(MAX_HEAD_LINE as u64), line) {
        Ok(read) if read == MAX_HEAD_LINE && !line.ends_with('\n') => None,
        Ok(read) => Some(read),
        Err(_) => Some(0),
    }
}

/// Record that a control server launch happened and which fault it was serving,
/// so a test can count the launches a dispatch made. The line is all a fault
/// that exits before binding ever gets to say.
fn note_launch(log_path: &str, fault: &str) {
    if let Ok(mut log) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(log_path)
    {
        let _ = writeln!(log, "LAUNCHED {fault}");
    }
}

/// Act like an opencode-shaped HTTP control server: the third execution model,
/// where the turn is submitted to a server rather than to a CLI.
///
/// Reproduces the two behaviors that decide whether the model works at all: the
/// server blocks on a permission request until the client answers it, and it
/// announces `session.idle` BEFORE the prompt is admitted as well as after the
/// turn ends — so a driver that reads the first one ends the run having done
/// nothing. The port comes off the argv the pool launched it with, exactly as
/// `opencode serve --port N` takes it.
fn run_http_control_server(log_path: &str) -> ! {
    use std::io::Read;
    let args: Vec<String> = std::env::args().collect();
    let fault = HttpControlFault::from_env();
    // A server the pool started and that then never listens — the shape a real
    // one takes when it dies on startup. Exiting before binding is what makes
    // the bring-up, not a route, the thing under test. The launch is logged
    // first, and it is the only thing this fault ever writes: a dispatch that
    // relaunches a server which died leaves one line per attempt, so the log
    // counts the attempts.
    if fault == HttpControlFault::NeverReady {
        note_launch(log_path, "never-ready");
        std::process::exit(0);
    }
    // A server that lost its reserved port to whoever asked the kernel next.
    // The port is reserved by binding and letting go, so the loser dies on
    // `EADDRINUSE` through no fault of its own — and only the FIRST launch
    // does: the relaunch it is owed comes up healthy, which is the whole
    // behavior under test. The log is what tells the two launches apart, since
    // nothing else survives the exit.
    // A server that will not come up for the FIRST candidate of a chain and does
    // for the one behind it. A candidate is owed one relaunch, so it spends the
    // first two launches; the third is the next candidate's and serves normally.
    // Counted out of the shared log because the pool launches these, and a
    // per-candidate environment does not reach a process the pool starts.
    let fault = if fault == HttpControlFault::FirstCandidateDies {
        let launched = std::fs::read_to_string(log_path)
            .unwrap_or_default()
            .lines()
            .filter(|line| *line == "LAUNCHED first-candidate-dies")
            .count();
        if launched < 2 {
            note_launch(log_path, "first-candidate-dies");
            std::process::exit(0);
        }
        HttpControlFault::None
    } else {
        fault
    };
    let fault = if fault == HttpControlFault::LosePort {
        if std::fs::read_to_string(log_path)
            .unwrap_or_default()
            .contains("LAUNCHED lose-port")
        {
            HttpControlFault::None
        } else {
            note_launch(log_path, "lose-port");
            std::process::exit(1);
        }
    } else {
        fault
    };
    // The pool dials the port it put on the argv, so an absent or unreadable
    // one is refused rather than defaulted: binding `0` would listen on some
    // port nobody is going to connect to, which reads as a server that never
    // came up rather than as a launch that was wrong.
    // `0` is refused with the rest: it parses as a `u16` but names no address —
    // the kernel picks one, and the dispatch goes on dialing the port that is
    // written down. Same rule the real [`crate::domain::control::Port`] holds.
    let port: u16 = match args.windows(2).find(|w| w[0] == "--port") {
        Some(pair) => pair[1]
            .parse::<u16>()
            .ok()
            .filter(|port| *port != 0)
            .unwrap_or_else(|| panic!("mock harness: `--port {}` is not a dialable port", pair[1])),
        None => panic!("mock harness: the control server was launched with no --port"),
    };
    let listener = std::net::TcpListener::bind(("127.0.0.1", port))
        .expect("the mock control server could not bind its port");
    // A server that is there and says nothing. It holds the port for the whole
    // readiness window — so the address is demonstrably ITS own, not a
    // stranger's — accepts each dial and closes it without answering, then
    // exits once the caller has stopped dialing so nothing is left for the pool
    // to reclaim. Both waits are bounded; neither polls open-endedly.
    if fault == HttpControlFault::SilentServer {
        note_launch(log_path, "silent-server");
        listener
            .set_nonblocking(true)
            .expect("the mock control server could not poll its listener");
        let started = std::time::Instant::now();
        let mut last_seen = std::time::Instant::now();
        while started.elapsed() < std::time::Duration::from_secs(30)
            && last_seen.elapsed() < std::time::Duration::from_millis(1500)
        {
            match listener.accept() {
                // Closed without a byte of answer: a definite, immediate error
                // for the dialer every time, so the window is the only clock.
                Ok((socket, _)) => {
                    last_seen = std::time::Instant::now();
                    drop(socket);
                }
                Err(_) => std::thread::sleep(std::time::Duration::from_millis(25)),
            }
        }
        std::process::exit(0);
    }
    let log = std::sync::Arc::new(std::sync::Mutex::new(
        std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(log_path)
            .expect("the mock control server could not open its log"),
    ));
    // Shared turn state: whether the prompt was admitted and whether the turn
    // has been aborted. The event stream reads both.
    let admitted = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let aborted = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    // Whether the client has closed the event stream, which the
    // `end-before-interrupt` fault waits for before answering the interrupt.
    let stream_gone = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    // How many prompts this session has taken. A redirection makes a SECOND
    // one, which is the whole thing the redirect fault exercises.
    let prompts = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    // Under MOCK_LONG_RECEIPT the turn answers the live helper the way the CLI
    // fixture does, from the prompt it was submitted, then ends on its own.
    let long_receipt = std::env::var_os("MOCK_LONG_RECEIPT").is_some();
    let received = std::sync::Arc::new(std::sync::Mutex::new(String::new()));

    for connection in listener.incoming() {
        let Ok(mut socket) = connection else { continue };
        // Up, but no longer taking requests: the connection closes unread.
        if fault == HttpControlFault::DropRedirect
            && aborted.load(std::sync::atomic::Ordering::SeqCst)
        {
            drop(socket);
            let mut file = log.lock().unwrap_or_else(|e| e.into_inner());
            let _ = writeln!(file, "DROPPED_CONNECTION");
            let _ = file.flush();
            exit_shortly();
            continue;
        }
        let log = std::sync::Arc::clone(&log);
        let admitted = std::sync::Arc::clone(&admitted);
        let aborted = std::sync::Arc::clone(&aborted);
        let stream_gone = std::sync::Arc::clone(&stream_gone);
        let prompts = std::sync::Arc::clone(&prompts);
        let received = std::sync::Arc::clone(&received);
        std::thread::spawn(move || {
            let mut reader = std::io::BufReader::new(socket.try_clone().expect("clone"));
            let mut request_line = String::new();
            match read_bounded_line(&mut reader, &mut request_line) {
                Some(0) | None => {
                    // Nothing, or more of a request line than this fixture will
                    // hold before it has even seen the end of it.
                    if request_line.len() >= MAX_HEAD_LINE {
                        reply_bad_request(&mut socket);
                    }
                    return;
                }
                Some(_) => {}
            }
            let mut length = 0usize;
            loop {
                let mut header = String::new();
                match read_bounded_line(&mut reader, &mut header) {
                    Some(0) => break,
                    // A header line with no ending in it is the same hazard as
                    // an endless request line, and refused the same way.
                    None => {
                        reply_bad_request(&mut socket);
                        return;
                    }
                    Some(_) => {}
                }
                if let Some(value) = header.to_ascii_lowercase().strip_prefix("content-length:") {
                    // A length that cannot be read is not a zero-length body:
                    // reading none of a body that is there leaves the next
                    // request's bytes in the stream.
                    let Ok(declared) = value.trim().parse::<usize>() else {
                        reply_bad_request(&mut socket);
                        return;
                    };
                    // The declaration is a number off a socket, and it is about
                    // to size an allocation. A control request is a small JSON
                    // object, so anything past the bound is refused rather than
                    // reserved — otherwise the peer, not this fixture, decides
                    // how much memory it commits and how long it then blocks
                    // waiting for a body that is never coming.
                    if declared > MAX_REQUEST_BODY {
                        reply_bad_request(&mut socket);
                        return;
                    }
                    length = declared;
                }
                if header == "\r\n" {
                    break;
                }
            }
            let mut body = vec![0u8; length];
            let _ = reader.read_exact(&mut body);
            let line = request_line.trim().to_string();
            {
                let mut file = log.lock().unwrap_or_else(|e| e.into_inner());
                let _ = writeln!(file, "{line} {}", String::from_utf8_lossy(&body));
                let _ = file.flush();
            }
            let reply = |socket: &mut std::net::TcpStream, status: &str, body: &str| {
                let _ = write!(
                    socket,
                    "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = socket.flush();
            };
            if line.starts_with("GET /api/event") {
                if fault == HttpControlFault::RefuseEvents {
                    reply(
                        &mut socket,
                        "503 Service Unavailable",
                        "{\"error\":\"events unavailable\"}",
                    );
                    exit_shortly();
                    return;
                }
                if fault == HttpControlFault::UnreadableEvents {
                    let _ = write!(
                        socket,
                        "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: 7\r\nContent-Length: 9\r\n\r\ndata: {{}}\n"
                    );
                    let _ = socket.flush();
                    exit_shortly();
                    return;
                }
                // The stream a driver follows. The idle BEFORE admission is the
                // trap: acting on it ends the run before any work happens.
                let send = |socket: &mut std::net::TcpStream, payload: &str| {
                    let _ = write!(socket, "data: {payload}\n\n");
                    let _ = socket.flush();
                };
                let _ = write!(
                    socket,
                    "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: keep-alive\r\n\r\n"
                );
                send(&mut socket, "{\"type\":\"session.idle\",\"data\":{}}");
                let mut asked = false;
                loop {
                    if admitted.load(std::sync::atomic::Ordering::SeqCst) && !asked {
                        asked = true;
                        if long_receipt {
                            // Opencode announces the prompt it admitted, text and all.
                            let prompt = received.lock().unwrap_or_else(|e| e.into_inner()).clone();
                            let admitted = serde_json::json!({"type": "session.next.prompt.admitted",
                                "data": {"sessionID": "ses_mock", "prompt": {"text": long_request_text(&prompt)}}});
                            send(&mut socket, &admitted.to_string());
                            let text = serde_json::json!({"type": "session.next.text.ended",
                                "data": {"text": long_receipt_text(&prompt)}});
                            send(&mut socket, &text.to_string());
                            send(&mut socket, "{\"type\":\"session.idle\",\"data\":{}}");
                            exit_shortly();
                            return;
                        }
                        send(
                            &mut socket,
                            "{\"type\":\"session.next.prompt.admitted\",\"data\":{}}",
                        );
                        if let Some(steps) = turn_steps(std::env::var("MOCK_TURN_STEPS").ok()) {
                            play_turn(&steps, &mut |event| send(&mut socket, &event.to_string()));
                            send(&mut socket, "{\"type\":\"session.idle\",\"data\":{}}");
                            exit_shortly();
                            return;
                        }
                        // A server that stops talking mid-turn: the stream ends
                        // with no end-of-turn event on it at all.
                        if fault == HttpControlFault::CloseStream {
                            exit_shortly();
                            return;
                        }
                        // The shared stream carries every session's asks, so a
                        // faulted server asks about one this run does not own.
                        // Nothing may answer it — and the turn then ends on its
                        // own, rather than leaving the run to its timeout.
                        if fault == HttpControlFault::ForeignPermission {
                            send(
                                &mut socket,
                                "{\"type\":\"permission.requested\",\"data\":{\"id\":\"per_1\",\"sessionID\":\"ses_intruder\"}}",
                            );
                            std::thread::sleep(std::time::Duration::from_millis(400));
                            send(&mut socket, "{\"type\":\"session.idle\",\"data\":{}}");
                            exit_shortly();
                            return;
                        }
                        send(
                            &mut socket,
                            "{\"type\":\"permission.requested\",\"data\":{\"id\":\"per_1\",\"sessionID\":\"ses_mock\"}}",
                        );
                        if fault == HttpControlFault::TerminalStep {
                            // Current OpenCode ends a final model step without
                            // necessarily announcing session.idle. Tool steps
                            // must not terminate the run before the final text.
                            send(
                                &mut socket,
                                r#"{"type":"session.next.step.ended","data":{"finish":"tool-calls"}}"#,
                            );
                            send(
                                &mut socket,
                                r#"{"type":"session.next.text.ended","data":{"text":"final controlled answer"}}"#,
                            );
                            send(
                                &mut socket,
                                r#"{"type":"session.next.step.ended","data":{"finish":"stop"}}"#,
                            );
                            // Keep the SSE stream open as the real server does.
                            std::thread::sleep(std::time::Duration::from_secs(30));
                            return;
                        }
                        if fault == HttpControlFault::SlowTurn {
                            std::thread::sleep(std::time::Duration::from_millis(1500));
                            send(
                                &mut socket,
                                "{\"type\":\"session.next.text.ended\",\"data\":{\"text\":\"slow controlled answer\"}}",
                            );
                            send(&mut socket, "{\"type\":\"session.idle\",\"data\":{}}");
                            exit_shortly();
                            return;
                        }
                    }
                    if aborted.load(std::sync::atomic::Ordering::SeqCst) {
                        // A refused redirection ends the run through the
                        // submission, not the stream: the stream stays silent
                        // exactly as opencode's does after an abort.
                        if fault == HttpControlFault::RefuseRedirect {
                            std::thread::sleep(std::time::Duration::from_secs(30));
                            return;
                        }
                        // The server is exiting, or taking no more requests:
                        // nothing more is said.
                        if matches!(
                            fault,
                            HttpControlFault::DieAfterInterrupt | HttpControlFault::DropRedirect
                        ) {
                            std::thread::sleep(std::time::Duration::from_secs(30));
                            return;
                        }
                        if fault != HttpControlFault::RedirectedTurn {
                            send(
                                &mut socket,
                                "{\"type\":\"session.next.text.ended\",\"data\":{\"text\":\"stopped\"}}",
                            );
                            send(&mut socket, "{\"type\":\"session.idle\",\"data\":{}}");
                            // The turn is over on the stream; the interrupt is
                            // answered only once the client has acted on that
                            // and hung the stream up.
                            if fault == HttpControlFault::EndBeforeInterrupt {
                                let _ = socket
                                    .set_read_timeout(Some(std::time::Duration::from_secs(30)));
                                let mut byte = [0u8; 1];
                                while matches!(socket.read(&mut byte), Ok(n) if n > 0) {}
                                stream_gone.store(true, std::sync::atomic::Ordering::SeqCst);
                            }
                            return;
                        }
                        // Opencode's real shape, measured live: an aborted turn
                        // ends SILENTLY. No text, no idle — the stream just
                        // stops until something else happens on the session. A
                        // driver holding a redirection for an end-of-turn event
                        // would wait here until its timeout, so the served
                        // interrupt has to be what releases it.
                        while prompts.load(std::sync::atomic::Ordering::SeqCst) < 2 {
                            std::thread::sleep(std::time::Duration::from_millis(25));
                        }
                        await_http_gate(&log);
                        send(
                            &mut socket,
                            "{\"type\":\"session.next.prompt.admitted\",\"data\":{}}",
                        );
                        send(
                            &mut socket,
                            "{\"type\":\"session.next.text.ended\",\"data\":{\"text\":\"redirected\"}}",
                        );
                        send(&mut socket, "{\"type\":\"session.idle\",\"data\":{}}");
                        exit_shortly();
                        return;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(50));
                }
            }
            if line.starts_with("POST /api/session/") && line.contains("/interrupt") {
                // A route that answers "ask elsewhere" has not aborted
                // anything: the turn is deliberately left running, so a client
                // that read a redirect as acceptance would report a stop that
                // never happened.
                if fault == HttpControlFault::RedirectInterrupt {
                    let _ = write!(
                        socket,
                        "HTTP/1.1 302 Found\r\nLocation: /v2/session/ses_mock/interrupt\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                    );
                    let _ = socket.flush();
                    exit_shortly();
                    return;
                }
                aborted.store(true, std::sync::atomic::Ordering::SeqCst);
                if fault == HttpControlFault::EndBeforeInterrupt {
                    let until = std::time::Instant::now() + std::time::Duration::from_secs(30);
                    while !stream_gone.load(std::sync::atomic::Ordering::SeqCst)
                        && std::time::Instant::now() < until
                    {
                        std::thread::sleep(std::time::Duration::from_millis(10));
                    }
                }
                reply(&mut socket, "204 No Content", "");
                if fault == HttpControlFault::DieAfterInterrupt {
                    let mut file = log.lock().unwrap_or_else(|e| e.into_inner());
                    let _ = writeln!(file, "DIED_AFTER_INTERRUPT");
                    let _ = file.flush();
                    std::process::exit(0);
                }
                // The redirect fault has a second turn to serve, so the server
                // stays up until the event stream has carried it.
                if !matches!(
                    fault,
                    HttpControlFault::RedirectedTurn
                        | HttpControlFault::RefuseRedirect
                        | HttpControlFault::DropRedirect
                ) {
                    exit_shortly();
                }
            } else if line.starts_with("POST /api/session/") && line.contains("/prompt") {
                match fault {
                    HttpControlFault::RefusePrompt => {
                        reply(
                            &mut socket,
                            "503 Service Unavailable",
                            "{\"error\":\"model unavailable\"}",
                        );
                        exit_shortly();
                    }
                    HttpControlFault::HangPrompt => {
                        // Keep the request blocked past the run's one-second
                        // budget, then let the fixture process exit cleanly so
                        // its coverage profile is complete.
                        std::thread::spawn(|| {
                            std::thread::sleep(std::time::Duration::from_secs(3));
                            std::process::exit(0);
                        });
                        std::thread::sleep(std::time::Duration::from_secs(120));
                    }
                    // The redirected prompt is the one refused: the first
                    // turn runs normally so there is something to interrupt,
                    // and the SECOND submission — the redirection — is what the
                    // server will not take. A run that swallowed that would
                    // report success having done none of the redirected work.
                    HttpControlFault::RefuseRedirect => {
                        let seq = prompts.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
                        if seq == 1 {
                            admitted.store(true, std::sync::atomic::Ordering::SeqCst);
                            while !aborted.load(std::sync::atomic::Ordering::SeqCst) {
                                std::thread::sleep(std::time::Duration::from_millis(25));
                            }
                            reply(
                                &mut socket,
                                "409 Conflict",
                                "{\"error\":\"the turn was aborted\"}",
                            );
                        } else {
                            reply(
                                &mut socket,
                                "503 Service Unavailable",
                                "{\"error\":\"model unavailable\"}",
                            );
                            exit_shortly();
                        }
                    }
                    HttpControlFault::RedirectedTurn => {
                        let seq = prompts.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
                        admitted.store(true, std::sync::atomic::Ordering::SeqCst);
                        if seq == 1 {
                            // Opencode holds the prompt request open for the
                            // whole turn and answers it with a REFUSAL when the
                            // turn is aborted. A driver that reads that refusal
                            // as the run's outcome stops before the redirection
                            // it accepted can become the next turn — the message
                            // lost by another route.
                            while !aborted.load(std::sync::atomic::Ordering::SeqCst) {
                                std::thread::sleep(std::time::Duration::from_millis(25));
                            }
                            reply(
                                &mut socket,
                                "409 Conflict",
                                "{\"error\":\"the turn was aborted\"}",
                            );
                        } else {
                            await_http_gate(&log);
                            reply(&mut socket, "200 OK", "{\"data\":{\"admittedSeq\":2}}");
                        }
                    }
                    _ => {
                        if long_receipt {
                            let prompt = serde_json::from_slice::<serde_json::Value>(&body)
                                .ok()
                                .and_then(|v| {
                                    v.pointer("/prompt/text")?.as_str().map(str::to_string)
                                })
                                .expect("mock harness: the controlled prompt carries no text");
                            *received.lock().unwrap_or_else(|e| e.into_inner()) = prompt;
                        }
                        prompts.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                        admitted.store(true, std::sync::atomic::Ordering::SeqCst);
                        reply(&mut socket, "200 OK", "{\"data\":{\"admittedSeq\":1}}");
                    }
                }
            } else if line.starts_with("POST /api/session/") && line.contains("/permission/") {
                let mut file = log.lock().unwrap_or_else(|e| e.into_inner());
                let _ = writeln!(file, "PERMISSION_ANSWERED");
                let _ = file.flush();
                reply(&mut socket, "200 OK", "{}");
            } else if line.starts_with("POST /api/session") {
                // The two ways session creation fails against a server that IS
                // up: it refuses, or it answers something with no id in it.
                // Either way the run has no turn to drive, and the server then
                // exits rather than lingering as a pooled orphan — a process
                // reclaimed with SIGTERM leaves a truncated coverage profile.
                match fault {
                    HttpControlFault::RefuseSession => {
                        reply(
                            &mut socket,
                            "503 Service Unavailable",
                            "{\"error\":\"no provider configured\"}",
                        );
                        exit_shortly();
                    }
                    HttpControlFault::NoSessionId => {
                        reply(&mut socket, "200 OK", "{\"data\":{\"kind\":\"session\"}}");
                        exit_shortly();
                    }
                    _ => reply(&mut socket, "200 OK", "{\"data\":{\"id\":\"ses_mock\"}}"),
                }
            } else {
                reply(&mut socket, "200 OK", "{}");
            }
        });
    }
    std::process::exit(0);
}

/// [`await_interrupt_gate`] for the HTTP control server, whose log is shared
/// between its connection threads: the gate is waited out, and opened once.
fn await_http_gate(log: &std::sync::Mutex<std::fs::File>) {
    if await_interrupt_gate() {
        let mut file = log.lock().unwrap_or_else(|e| e.into_inner());
        let _ = writeln!(file, "GATE_OPENED");
        let _ = file.flush();
    }
}

/// Refuse a request whose framing this fixture could not read. Answering keeps
/// the client from waiting out a timeout on a connection nobody will write to.
fn reply_bad_request(socket: &mut std::net::TcpStream) {
    let _ = write!(
        socket,
        "HTTP/1.1 400 Bad Request\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
    );
    let _ = socket.flush();
}

/// Shut the mock control server down once it has served what it was standing up
/// for, rather than waiting to be reclaimed: the pool stops a server with
/// SIGTERM, whose default disposition skips the at-exit handlers — including the
/// one that writes this binary's coverage profile, leaving a truncated file that
/// fails the whole coverage merge. The delay lets the answer just written (and,
/// for an aborted turn, its final events) reach the client first.
fn exit_shortly() {
    std::thread::spawn(|| {
        std::thread::sleep(std::time::Duration::from_millis(1500));
        std::process::exit(0);
    });
}

/// Act like `codex app-server`: the JSON-RPC protocol a codex turn is driven
/// over, including the fact that decides whether a controlled run works at all.
///
/// `turn/start` answers IMMEDIATELY with the new turn's id and
/// `status:"inProgress"` — a client that reads that response as the end of the
/// turn finishes in under half a second having done nothing. The turn ends only
/// on the `turn/completed` notification, which this emits once the interrupt
/// naming both the thread and the turn arrives.
/// `MOCK_HOME_WRITE`: `relpath=content` entries, `;`-separated, each written
/// under `$CODEX_HOME` as Codex writes its own files — a top-level link in the
/// way is replaced (as an atomic rename over it would), and parent
/// directories are made. How a journey makes a harness create or replace a
/// file in a run overlay's home.
fn write_into_home(entries: &str) {
    let home = std::path::PathBuf::from(std::env::var("CODEX_HOME").unwrap_or_default());
    for entry in entries.split(';').filter(|e| !e.is_empty()) {
        let (rel, content) = entry
            .split_once('=')
            .expect("MOCK_HOME_WRITE entry is relpath=content");
        let relative = std::path::Path::new(rel);
        assert!(
            !rel.is_empty()
                && relative
                    .components()
                    .all(|part| matches!(part, std::path::Component::Normal(_))),
            "MOCK_HOME_WRITE path `{rel}` must stay inside $CODEX_HOME: relative, with no `..`"
        );
        let path = home.join(rel);
        let top = home.join(rel.split('/').next().unwrap_or(rel));
        if std::fs::symlink_metadata(&top).is_ok_and(|m| m.file_type().is_symlink()) {
            std::fs::remove_file(&top).expect("replace the link in the way");
        }
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).expect("make the entry's directories");
        }
        std::fs::write(&path, content).expect("write the entry");
    }
}

/// `MOCK_HOME_SNAPSHOT`: append, as one JSON line, what the directory
/// `$CODEX_HOME` names holds WHILE the harness runs, as [`describe_tree`]
/// writes it. How a journey proves a run overlay's home links the real one and
/// carries its own rules, though it is gone afterwards.
fn record_home_snapshot(path: &str) {
    let home = std::env::var("CODEX_HOME").unwrap_or_default();
    let snapshot = serde_json::json!({
        "home": home,
        "entries": describe_tree(std::path::Path::new(&home)),
    });
    // One line per invocation: a run's helper app-servers snapshot their own
    // homes beside the turn's, and a journey picks the home it means.
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
    {
        let _ = writeln!(file, "{snapshot}");
    }
}

/// `MOCK_CODEX_INDEX`: what Codex does on its first run in a home, a login
/// included — open its thread index.
fn open_codex_index() {
    if std::env::var_os("MOCK_CODEX_INDEX").is_none() {
        return;
    }
    let home = std::path::PathBuf::from(std::env::var("CODEX_HOME").unwrap_or_default());
    let index = home.join("state_5.sqlite");
    if index.exists() {
        return;
    }
    // Named for the home that built it, so a journey can tell a seeded copy
    // from an index the turn made itself.
    let built_in = home.file_name().map(|n| n.to_string_lossy().into_owned());
    std::fs::write(
        &index,
        format!(
            "mock codex thread index built in {}",
            built_in.unwrap_or_default()
        ),
    )
    .expect("create the thread index");
}

/// `MOCK_CODEX_SEED_REPLY`'s answer to the `thread/list` just logged, once any
/// scripted delay has passed.
fn scripted_seed_reply(log_path: &str) -> Option<String> {
    let script = mock_var("MOCK_CODEX_SEED_REPLY").ok()?;
    let asked = std::fs::read_to_string(log_path)
        .expect("the mock app-server could not read back its log")
        .lines()
        .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
        .filter(|frame| frame["method"] == "thread/list")
        .count();
    let replies: Vec<&str> = script.split(',').collect();
    let reply = replies[asked.clamp(1, replies.len()) - 1];
    if let Ok(ms) = reply.parse() {
        std::thread::sleep(std::time::Duration::from_millis(ms));
    }
    Some(reply.to_string())
}

fn run_codex_app_server(log_path: &str) -> ! {
    use serde_json::{json, Value};
    let attempt = scripted_attempt();
    let overload_attempts = mock_var("MOCK_CODEX_OVERLOAD_ATTEMPTS")
        .ok()
        .map(|text| {
            text.parse::<u32>()
                .expect("MOCK_CODEX_OVERLOAD_ATTEMPTS must be an unsigned integer")
        })
        .unwrap_or(0);
    // Opened once, up front: a log path that cannot be written is a fixture
    // that answers correctly while recording nothing, which reads as a client
    // that never sent the frames the test is looking for.
    let mut log = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(log_path)
        .expect("the mock app-server could not open its log");
    let mut append = |line: &str| {
        // The client appends its redirect trace concurrently. Include the
        // newline in the same write so its record cannot split this one.
        let _ = log.write_all(format!("{line}\n").as_bytes());
        let _ = log.flush();
    };
    let mut out = std::io::stdout();
    let mut send = |value: &Value| {
        let _ = writeln!(out, "{value}");
        let _ = out.flush();
    };

    let mut turns_started = 0u32;
    let turn_tokens = std::env::var("MOCK_STDOUT")
        .ok()
        .and_then(|stdout| mocked_turn_tokens(&stdout));
    let mut thread_tokens = [0u64; 3];
    // The thread the turns run on: the fresh one, or the one a resume named.
    let mut thread = "mock-codex-thread".to_string();
    // Whether the open request trusted the hooks the server loaded.
    let mut thread_trusts_hooks = false;
    let server_argv: Vec<String> = std::env::args().skip(1).collect();
    for line in std::io::BufRead::lines(std::io::stdin().lock()) {
        let Ok(line) = line else { break };
        append(&line);
        // A real frame or nothing: the fixture answers what it can parse rather
        // than scanning the text for fields that may not be there.
        let Ok(message) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        let id = message.get("id").cloned().unwrap_or(Value::Null);
        if matches!(
            message.get("method").and_then(Value::as_str),
            Some("thread/start" | "thread/resume")
        ) {
            thread_trusts_hooks =
                message.pointer("/params/config/bypass_hook_trust") == Some(&json!(true));
        }
        if let Some(step) = message
            .get("method")
            .and_then(Value::as_str)
            .and_then(step_of)
        {
            hold_step(step);
        }
        match message.get("method").and_then(Value::as_str) {
            Some("initialize") => {
                send(&json!({"jsonrpc": "2.0", "id": id, "result": initialized()}));
            }
            Some("turn/start")
                if turns_started > 0 && mock_var_os("MOCK_CODEX_UNNAMED_SECOND_TURN").is_some() =>
            {
                append("UNNAMED_SECOND_TURN");
                send(&json!({"jsonrpc": "2.0", "id": id, "result": {}}));
            }
            Some("turn/start")
                if turns_started > 0 && mock_var_os("MOCK_CODEX_REFUSE_SECOND_TURN").is_some() =>
            {
                append("REFUSED_SECOND_TURN");
                send(&json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "error": {"code": -32600, "message": "thread not found: mock-codex-thread"},
                }));
            }
            Some("thread/start") => send(&json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": open_response("mock-codex-thread", &message),
            })),
            // What a run overlay's helper app-servers ask: an empty listing to
            // build a thread index over, and a read of each thread the granted
            // turn touched. Answered so the exchange ends at once; the frames
            // are in the log a test reads.
            Some(helper @ ("thread/list" | "thread/read")) => {
                // MOCK_CODEX_HELPER_REPLY makes these helper replies misbehave:
                // `error`, `no-result` (an envelope without one), or `silent`.
                let scripted = (helper == "thread/list")
                    .then(|| scripted_seed_reply(log_path))
                    .flatten()
                    .or_else(|| mock_var("MOCK_CODEX_HELPER_REPLY").ok());
                match scripted.as_deref() {
                    Some("exit") => std::process::exit(0),
                    Some("error") => send(&json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "error": {"code": -32600, "message": mock_var("MOCK_CODEX_HELPER_ERROR")
                            .unwrap_or_else(|_| format!("the mock refuses {helper}"))},
                    })),
                    Some("no-result") => send(&json!({"jsonrpc": "2.0", "id": id})),
                    Some("silent") => {}
                    _ if helper == "thread/list" => send(&json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "result": {"data": [], "nextCursor": null},
                    })),
                    _ => send(&json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "result": {"thread": {"id": message["params"]["threadId"]}},
                    })),
                }
            }
            // Rejoining the thread the client named, exactly as the real
            // app-server does: `ThreadResumeResponse` carries the same required
            // `thread` field `ThreadStartResponse` does, so the client reads the
            // conversation's id off one arm either way. Echoing the REQUESTED id
            // is what makes a resumed turn distinguishable from a fresh one in
            // the report — a fixture that minted a new id would hide exactly the
            // bug this exists to catch.
            Some("thread/resume") => {
                // `threadId` is the one REQUIRED field of `ThreadResumeParams`,
                // so a request without a readable one is refused rather than
                // answered with an empty conversation — which would let a client
                // that named no thread pass for one that resumed the right one.
                let requested = message
                    .get("params")
                    .and_then(|params| params.get("threadId"))
                    .and_then(Value::as_str)
                    .filter(|thread| !thread.is_empty());
                let Some(requested) = requested else {
                    append("RESUME_UNADDRESSED");
                    send(&json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "error": {"code": -32602, "message": "thread/resume requires a threadId"},
                    }));
                    continue;
                };
                send(&json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": open_response(requested, &message),
                }));
                thread = requested.to_string();
            }
            Some("turn/start") => {
                turns_started += 1;
                if turns_started > 1 {
                    if let Some(gate) = mock_var_os("MOCK_CODEX_ACK_GATE") {
                        let until = std::time::Instant::now() + std::time::Duration::from_secs(300);
                        while !std::path::Path::new(&gate).exists()
                            && std::time::Instant::now() < until
                        {
                            std::thread::sleep(std::time::Duration::from_millis(20));
                        }
                        append("ACK_GATE_OPENED");
                    }
                }
                send(&json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": {"turn": {"id": "mock-codex-turn", "status": "inProgress"}},
                }));
                // Then the turn's own start, as the real server announces it.
                send(&json!({
                    "jsonrpc": "2.0",
                    "method": "turn/started",
                    "params": {"threadId": thread, "turn": {"id": "mock-codex-turn", "status": "inProgress"}},
                }));
                codex_shell_calls(&server_argv, thread_trusts_hooks);
                // A key the provider refuses mid-turn: Codex reports each
                // retry as an `error` notification and holds the turn open.
                if mock_var_os("MOCK_CODEX_KEY_REJECTED").is_some() {
                    // Logged first: the gate stops the turn, killing this
                    // process, as soon as it reads the frame.
                    append("KEY_REJECTED");
                    send(&json!({
                        "jsonrpc": "2.0",
                        "method": "error",
                        "params": {
                            "error": {"message": "unexpected status 401 Unauthorized: invalid_api_key"},
                            "willRetry": true
                        }
                    }));
                    continue;
                }
                if attempt.is_some_and(|attempt| attempt <= overload_attempts) {
                    if mock_var_os("MOCK_CODEX_OVERLOAD_AFTER_TOOL").is_some() {
                        for frame in
                            include_str!("../fixtures/codex-app-server-command-execution.jsonl")
                                .lines()
                        {
                            send(
                                &serde_json::from_str(frame)
                                    .expect("captured app-server frame is JSON"),
                            );
                        }
                    }
                    send(&json!({
                        "jsonrpc": "2.0",
                        "method": "error",
                        "params": {
                            "error": {
                                "message": "The server is overloaded",
                                "codexErrorInfo": "serverOverloaded"
                            },
                            "willRetry": false
                        }
                    }));
                    send(&json!({
                        "jsonrpc": "2.0",
                        "method": "turn/completed",
                        "params": {
                            "turn": {
                                "id": "mock-codex-turn",
                                "status": "failed",
                                "error": {
                                    "message": "The server is overloaded",
                                    "codexErrorInfo": "serverOverloaded"
                                }
                            }
                        }
                    }));
                    continue;
                }
                // The reply: a fixed "still working", or the turn's own input
                // text when MOCK_CODEX_ECHO_PROMPT asks for a turn that
                // answers what it was sent, as a model echoing a marker does.
                let reply = if mock_var_os("MOCK_CODEX_ECHO_PROMPT").is_some() {
                    message
                        .pointer("/params/input")
                        .and_then(Value::as_array)
                        .map(|input| {
                            input
                                .iter()
                                .filter_map(|item| item.get("text").and_then(Value::as_str))
                                .collect::<Vec<_>>()
                                .join("\n")
                        })
                        .unwrap_or_default()
                } else {
                    "still working".to_string()
                };
                send(&json!({
                    "jsonrpc": "2.0",
                    "method": "item/agentMessage/delta",
                    "params": {"itemId": "item_1", "delta": reply},
                }));
                send(&json!({
                    "method": "item/completed",
                    "params": {"item": {"type": "agentMessage", "id": "item_1", "text": reply}},
                }));
                if let Some(tokens) = turn_tokens {
                    thread_tokens = add_tokens(thread_tokens, tokens);
                    send(&token_usage_frame(
                        &thread,
                        "mock-codex-turn",
                        thread_tokens,
                        tokens,
                    ));
                }
                if mock_var_os("MOCK_CODEX_TOOL_EVENTS").is_some() {
                    let started_only = mock_var_os("MOCK_CODEX_TOOL_STARTED_ONLY").is_some();
                    for (index, frame) in
                        include_str!("../fixtures/codex-app-server-command-execution.jsonl")
                            .lines()
                            .enumerate()
                    {
                        if started_only && index > 0 {
                            break;
                        }
                        let mut frame: Value =
                            serde_json::from_str(frame).expect("captured app-server frame is JSON");
                        if mock_var_os("MOCK_CODEX_NON_STRING_COMMAND").is_some() {
                            frame["params"]["item"]["command"] = json!({"unexpected": "shape"});
                        }
                        send(&frame);
                    }
                }
                let steps = turn_steps(std::env::var("MOCK_TURN_STEPS").ok());
                if let Some(steps) = &steps {
                    play_turn(steps, &mut |frame| {
                        let mut frame = frame.clone();
                        frame["params"]["threadId"] = json!(thread);
                        frame["params"]["turnId"] = json!("mock-codex-turn");
                        send(&frame);
                    });
                }
                // A turn that ends on its own, for the exchanges that are about
                // what the client SENT rather than about interrupting it. The
                // default fixture holds the turn open until an interrupt
                // arrives, which a run nobody interrupts would wait out. Only
                // the run's own turn is held: a later one — the turn a
                // redirection opens — ends as soon as it has its message.
                if mock_var_os("MOCK_CODEX_COMPLETE_TURN").is_some()
                    || turns_started > 1
                    || steps.is_some()
                {
                    if mock_var_os("MOCK_CODEX_ROLLOUT_CALLS").is_some() {
                        append_rollout_calls(std::env::var_os("CODEX_HOME"), &thread);
                    }
                    send(&json!({
                        "jsonrpc": "2.0",
                        "method": "turn/completed",
                        "params": {"turnId": "mock-codex-turn"},
                    }));
                }
            }
            // Only an interrupt that names BOTH coordinates stops the turn:
            // the real app-server takes `{threadId, turnId}`, and a fixture
            // that ends on the method alone would pass a client that addressed
            // no particular turn.
            Some("turn/interrupt") => {
                let params = message.get("params").unwrap_or(&Value::Null);
                let names = |key: &str, expected: &str| {
                    params.get(key).and_then(Value::as_str) == Some(expected)
                };
                if !names("threadId", "mock-codex-thread") || !names("turnId", "mock-codex-turn") {
                    append("INTERRUPT_MISADDRESSED");
                    send(&json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "error": {"code": -32602, "message": "invalid interrupt coordinates"},
                    }));
                    continue;
                }
                send(&json!({"jsonrpc": "2.0", "id": id, "result": {}}));
                // A server that accepts the abort and then dies before saying
                // the turn ended. The client is left holding a redirection it
                // committed to a conversation that will never open its next
                // turn, which is the loss the run has to report.
                if mock_var_os("MOCK_CODEX_DIE_ON_INTERRUPT").is_some() {
                    append("DIED_AFTER_INTERRUPT");
                    std::process::exit(0);
                }
                if await_interrupt_gate() {
                    append("GATE_OPENED");
                }
                let close = mock_var_os("MOCK_CODEX_CLOSE_ON_INTERRUPT").is_some();
                if close {
                    close_stdin();
                }
                send(&json!({
                    "jsonrpc": "2.0",
                    "method": "turn/completed",
                    "params": {"turnId": "mock-codex-turn"},
                }));
                if close {
                    break;
                }
            }
            _ => {}
        }
    }
    std::process::exit(0);
}

/// The token counts a mocked turn reports — `(input, cached input, output)`,
/// read off MOCK_STDOUT exactly as oneharness reads an exec turn's usage, so the
/// one knob scripting a turn's accounting off the app-server scripts it on one.
/// `None` when MOCK_STDOUT carries no token counts.
fn mocked_turn_tokens(stdout: &str) -> Option<[u64; 3]> {
    let usage = oneharness_core::domain::signals::extract_usage(stdout)?.usage;
    if usage.input_tokens.is_none() && usage.output_tokens.is_none() {
        return None;
    }
    Some([
        usage.input_tokens.unwrap_or(0),
        usage.cache_read_tokens.unwrap_or(0),
        usage.output_tokens.unwrap_or(0),
    ])
}

/// How long CODEX_MOCK_STEP_DELAYS holds `step` of a mock app-server's start:
/// comma-separated `step=milliseconds`, a step being `listen` (before it
/// accepts a connection), `initialize` (its answer), `thread` (the answer to
/// `thread/start` or `thread/resume`) or `turn` (the answer to `turn/start`,
/// and with it `turn/started`).
fn hold_step(step: &str) {
    let Ok(raw) = std::env::var("CODEX_MOCK_STEP_DELAYS") else {
        return;
    };
    for entry in raw.split(',') {
        let Some((name, ms)) = entry
            .split_once('=')
            .and_then(|(name, ms)| Some((name, ms.parse::<u64>().ok()?)))
            .filter(|(name, _)| ["listen", "initialize", "thread", "turn"].contains(name))
        else {
            refuse(&format!(
                "CODEX_MOCK_STEP_DELAYS must be `step=milliseconds` pairs, got `{entry}`"
            ));
        };
        if name == step {
            std::thread::sleep(std::time::Duration::from_millis(ms));
        }
    }
}

/// The step of [`hold_step`] a request asks for, if it is one.
fn step_of(method: &str) -> Option<&'static str> {
    match method {
        "initialize" => Some("initialize"),
        "thread/start" | "thread/resume" => Some("thread"),
        "turn/start" => Some("turn"),
        _ => None,
    }
}

/// What a mock app-server answers `initialize` with: the release
/// CODEX_MOCK_SERVER_VERSION names, as real Codex writes its own, else none.
fn initialized() -> serde_json::Value {
    let agent = std::env::var("CODEX_MOCK_SERVER_VERSION").map_or_else(
        |_| "oneharness-mock-app-server".to_string(),
        |release| format!("oneharness/{release} (Mock 1.0; test) unknown (oneharness; 0.0.0)"),
    );
    serde_json::json!({"userAgent": agent})
}

/// Codex's own refusal of a request asking for no turns, which a server whose
/// CODEX_MOCK_SERVER_VERSION is 0.150 or older answers (captured from
/// codex-cli 0.150.0). Only the shared server, which is Unix-only, asks.
#[cfg(unix)]
fn refuses_to_leave_turns_out(request: &serde_json::Value) -> Option<String> {
    let minor = std::env::var("CODEX_MOCK_SERVER_VERSION")
        .ok()?
        .split('.')
        .nth(1)?
        .parse::<u64>()
        .ok()?;
    let asked = request.pointer("/params/excludeTurns") == Some(&serde_json::json!(true));
    (asked && minor <= 150).then(|| {
        format!(
            "{}.excludeTurns requires experimentalApi capability",
            request["method"].as_str().unwrap_or_default()
        )
    })
}

/// Codex's `thread/tokenUsage/updated` notification, in its own schema's
/// shape: `total` is the thread's cumulative `TokenUsageBreakdown`, `last` the
/// latest model call's.
fn token_usage_frame(
    thread: &str,
    turn: &str,
    total: [u64; 3],
    last: [u64; 3],
) -> serde_json::Value {
    let breakdown = |[input, cached, output]: [u64; 3]| {
        serde_json::json!({"totalTokens": input.saturating_add(output), "inputTokens": input,
            "cachedInputTokens": cached, "outputTokens": output,
            "reasoningOutputTokens": 0, "cacheWriteInputTokens": 0})
    };
    serde_json::json!({"jsonrpc": "2.0", "method": "thread/tokenUsage/updated", "params": {
        "threadId": thread, "turnId": turn, "tokenUsage": {
            "total": breakdown(total), "last": breakdown(last), "modelContextWindow": null}}})
}

/// Add one turn's counts into a thread's cumulative total, saturating rather
/// than wrapping on counts a test scripted past `u64`.
fn add_tokens(total: [u64; 3], turn: [u64; 3]) -> [u64; 3] {
    [
        total[0].saturating_add(turn[0]),
        total[1].saturating_add(turn[1]),
        total[2].saturating_add(turn[2]),
    ]
}

/// The `result` of a `thread/start` / `thread/resume` answer: the thread under
/// `thread_id`, plus the model the server says it runs under unless
/// `MOCK_CODEX_OMIT_MODEL` withholds the claim altogether.
fn open_response(thread_id: &str, open_request: &serde_json::Value) -> serde_json::Value {
    let mut result = serde_json::json!({"thread": {"id": thread_id}});
    if mock_var_os("MOCK_CODEX_OMIT_MODEL").is_none() {
        result["model"] = serde_json::Value::String(served_model(open_request));
    }
    result
}

/// The model the mock app-server says a thread runs under: `MOCK_CODEX_MODEL`
/// when set (a server that runs something other than what was asked), else the
/// model the open request named, else a default — the real `ThreadStartResponse`
/// always carries one, and a fixture that omitted it would pass a client that
/// never read it.
fn served_model(open_request: &serde_json::Value) -> String {
    mock_var("MOCK_CODEX_MODEL").ok().unwrap_or_else(|| {
        open_request
            .get("params")
            .and_then(|params| params.get("model"))
            .and_then(serde_json::Value::as_str)
            .unwrap_or("mock-codex-default")
            .to_string()
    })
}

/// Act like an ACP server: the protocol `copilot --acp` and `goose acp` speak,
/// including the two behaviors that decide whether a turn works at all or
/// silently never starts — a mandatory `session/request_permission`, and a
/// cancel that is a notification rather than a request.
fn run_acp_server(log_path: &str) -> ! {
    let append = |line: &str| {
        if let Ok(mut file) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(log_path)
        {
            // One write per line: the run appends its own trace lines to this
            // file from another process, and `writeln!` would write the text and
            // its newline separately, letting a trace line land between them.
            let _ = file.write_all(format!("{line}\n").as_bytes());
            let _ = file.flush();
        }
    };
    let mut out = std::io::stdout();
    let mut send = |value: &str| {
        let _ = writeln!(out, "{value}");
        let _ = out.flush();
    };

    let mut prompt_id: Option<String> = None;
    let mut asked_permission = false;
    // Whether a cancel has ended a turn: the next prompt is a redirection's,
    // which runs to its own end rather than waiting for another cancel.
    let mut cancelled = false;
    let mut redirected_text = String::new();
    for line in std::io::BufRead::lines(std::io::stdin().lock()) {
        let Ok(line) = line else { break };
        append(&line);
        // A real frame or nothing: a fixture that scanned the text for its
        // fields would answer something that was never a JSON-RPC message.
        let Ok(message) = serde_json::from_str::<serde_json::Value>(&line) else {
            continue;
        };
        let id = message
            .get("id")
            .filter(|id| id.is_number())
            .map(ToString::to_string);
        let method = message
            .get("method")
            .and_then(serde_json::Value::as_str)
            .map(str::to_string);
        match method.as_deref() {
            Some("initialize") => send(&format!(
                "{{\"jsonrpc\":\"2.0\",\"id\":{},\"result\":{{\"protocolVersion\":1}}}}",
                id.unwrap_or_else(|| "1".to_string())
            )),
            Some("session/new") => send(&format!(
                "{{\"jsonrpc\":\"2.0\",\"id\":{},\"result\":{{\"sessionId\":\"mock-acp-session\"}}}}",
                id.unwrap_or_else(|| "2".to_string())
            )),
            Some("session/prompt") => {
                if std::env::var_os("MOCK_LONG_RECEIPT").is_some() {
                    redirected_text = message.pointer("/params/prompt/0/text").and_then(serde_json::Value::as_str).expect("ACP text turn").to_string();
                }
                prompt_id = id.clone();
                if cancelled && std::env::var_os("MOCK_EXIT_ON_REDIRECT").is_some() {
                    append("EXITED_SILENTLY");
                    std::process::exit(0);
                }
                if cancelled {
                    // A redirection with no text block is the client's bug:
                    // refused as invalid params, never run as an empty turn.
                    let Some(text) = message
                        .pointer("/params/prompt/0/text")
                        .and_then(serde_json::Value::as_str)
                    else {
                        append("MALFORMED_PROMPT");
                        send(&format!(
                            "{{\"jsonrpc\":\"2.0\",\"id\":{},\"error\":{{\"code\":-32602,\"message\":\"session/prompt carries no text block\"}}}}",
                            prompt_id.take().unwrap_or_else(|| "null".to_string())
                        ));
                        continue;
                    };
                    redirected_text = text.to_string();
                }
                // The turn does not begin until the client answers this.
                asked_permission = true;
                send(
                    "{\"jsonrpc\":\"2.0\",\"id\":9001,\"method\":\"session/request_permission\",\"params\":{\"sessionId\":\"mock-acp-session\",\"options\":[{\"optionId\":\"allow\",\"kind\":\"allow_once\"},{\"optionId\":\"deny\",\"kind\":\"reject_once\"}]}}",
                );
            }
            // A cancel carries no `id`. The turn then ends reporting a NORMAL
            // stop reason — the lie oneharness must not read as the truth.
            Some("session/cancel") => {
                if std::env::var_os("MOCK_ACP_DIE_ON_CANCEL").is_some() {
                    append("DIED_AFTER_INTERRUPT");
                    std::process::exit(0);
                }
                if await_interrupt_gate() {
                    append("GATE_OPENED");
                }
                let close = std::env::var_os("MOCK_ACP_CLOSE_ON_CANCEL").is_some();
                if close {
                    close_stdin();
                }
                send("{\"jsonrpc\":\"2.0\",\"method\":\"session/update\",\"params\":{\"sessionId\":\"mock-acp-session\",\"update\":{\"sessionUpdate\":\"agent_message_chunk\",\"content\":{\"type\":\"text\",\"text\":\"Info: Operation cancelled by user\"}}}}");
                if let Some(prompt_id) = prompt_id.take() {
                    send(&format!(
                        "{{\"jsonrpc\":\"2.0\",\"id\":{prompt_id},\"result\":{{\"stopReason\":\"end_turn\"}}}}"
                    ));
                }
                if close {
                    break;
                }
                cancelled = true;
                asked_permission = false;
                slow_next_read();
            }
            _ => {
                // A permission answer arrives as a plain response; record it so
                // a test can assert the client actually sent one.
                if method.is_none() && id.is_some() && asked_permission {
                    append("PERMISSION_ANSWERED");
                    // A turn that ends on its own, for the exchanges that are
                    // about what the client SENT rather than about interrupting
                    // it. The default fixture ends only on a cancel, which a run
                    // nobody interrupts would wait out.
                    if std::env::var_os("MOCK_ACP_COMPLETE_TURN").is_some() {
                        if std::env::var_os("MOCK_LONG_RECEIPT").is_some() {
                            send(&serde_json::json!({"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"mock-acp-session","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":long_receipt_text(&redirected_text)}}}}).to_string());
                        }
                        if let Some(prompt_id) = prompt_id.take() {
                            send(&format!(
                                "{{\"jsonrpc\":\"2.0\",\"id\":{prompt_id},\"result\":{{\"stopReason\":\"end_turn\"}}}}"
                            ));
                            break;
                        }
                    }
                    // The redirected turn runs to its own end, answering with
                    // the message it was sent.
                    if cancelled {
                        if let Some(prompt_id) = prompt_id.take() {
                            send(&serde_json::json!({
                                "jsonrpc": "2.0",
                                "method": "session/update",
                                "params": {"sessionId": "mock-acp-session", "update": {
                                    "sessionUpdate": "agent_message_chunk",
                                    "content": {"type": "text", "text": redirected_text},
                                }},
                            }).to_string());
                            send(&format!(
                                "{{\"jsonrpc\":\"2.0\",\"id\":{prompt_id},\"result\":{{\"stopReason\":\"end_turn\"}}}}"
                            ));
                        }
                    }
                }
            }
        }
    }
    std::process::exit(0);
}

/// Act like a harness whose turn is driven over an open stdin message stream and
/// can be aborted out of band. Emits the in-turn transcript, then blocks reading
/// stdin — so the turn is genuinely still running while a separate process sends
/// the interrupt — and ends on either a control frame or EOF.
fn run_controlled_turn(log_path: &str) -> ! {
    let append = |line: &str| {
        if let Ok(mut file) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(log_path)
        {
            // One write per line: the run appends its own trace lines to this
            // file from another process, and `writeln!` would write the text and
            // its newline separately, letting a trace line land between them.
            let _ = file.write_all(format!("{line}\n").as_bytes());
            let _ = file.flush();
        }
    };
    let mut out = std::io::stdout();
    if let Ok(stdout) = std::env::var("MOCK_STDOUT") {
        if !stdout.is_empty() {
            let _ = writeln!(out, "{}", stdout.trim_end_matches('\n'));
            let _ = out.flush();
        }
    }
    append("TURN_STARTED");

    // A turn that completes on its own ends as soon as it has the prompt (the
    // ordinary case); MOCK_TURN_HOLD keeps it running so a test can interrupt a
    // genuinely in-flight turn.
    let hold = std::env::var_os("MOCK_TURN_HOLD").is_some();
    let mut lines = std::io::BufRead::lines(std::io::stdin().lock());
    // Turns, not one turn: the stream stays open after a turn ends, so a
    // message arriving afterwards opens the next one. That is what an interrupt
    // carrying a redirection depends on, and modelling it here is what lets a
    // hermetic test see the redirected turn actually run.
    let mut index = 0usize;
    loop {
        let mut interrupted = false;
        let mut ended = false;
        for line in lines.by_ref() {
            let Ok(line) = line else { break };
            append(&line);
            // A control frame, not a line that merely mentions one: a prompt
            // whose text says `control_request` would otherwise end the turn
            // nobody asked to stop.
            let control = serde_json::from_str::<serde_json::Value>(&line)
                .ok()
                .is_some_and(|frame| {
                    frame.get("type").and_then(serde_json::Value::as_str) == Some("control_request")
                });
            if control {
                interrupted = true;
                ended = true;
                append("INTERRUPTED");
                if std::env::var_os("MOCK_TURN_DIE_ON_INTERRUPT").is_some() {
                    append("DIED_AFTER_INTERRUPT");
                    std::process::exit(0);
                }
                break;
            }
            // Only the run's own turn is held open; a redirected one ends as
            // soon as it has its message, so a test does not have to interrupt
            // twice to watch a run finish.
            if index > 0 && std::env::var_os("MOCK_EXIT_ON_REDIRECT").is_some() {
                append("EXITED_SILENTLY");
                std::process::exit(0);
            }
            if !hold || index > 0 {
                ended = true;
                break;
            }
        }
        // The stream closed rather than a turn ending: there is nothing further
        // to answer, and emitting another document would invent a turn.
        if !ended {
            break;
        }
        if let Ok(delay) = std::env::var("MOCK_TURN_RESULT_DELAY_MS") {
            let delay = match delay.parse::<u64>() {
                Ok(delay) if delay <= MAX_REPLY_DELAY_MS => delay,
                _ => {
                    let _ = writeln!(
                        std::io::stderr(),
                        "mock harness: MOCK_TURN_RESULT_DELAY_MS must be milliseconds from 0 through {MAX_REPLY_DELAY_MS}"
                    );
                    std::process::exit(2);
                }
            };
            std::thread::sleep(std::time::Duration::from_millis(delay));
        }
        if interrupted && await_interrupt_gate() {
            append("GATE_OPENED");
        }
        let once = std::env::var_os("MOCK_TURN_ONCE").is_some();
        // Gone before the next message can reach it: stdin is closed while the
        // turn is still running, so whatever is written after its result
        // fails rather than landing in a pipe nobody will read.
        if once {
            close_stdin();
        }
        let result = std::env::var("MOCK_TURN_RESULT").unwrap_or_else(|_| {
            format!(
                r#"{{"type":"result","subtype":"{}","session_id":"mock-session","result":"mock turn"}}"#,
                if interrupted {
                    "error_during_execution"
                } else {
                    "success"
                }
            )
        });
        let _ = writeln!(out, "{result}");
        let _ = out.flush();
        append("TURN_ENDED");
        if once {
            break;
        }
        if interrupted {
            slow_next_read();
        }
        index += 1;
    }
    std::process::exit(0);
}

/// MOCK_SYSTEM_FILE_RECORD: what the native system file held while the harness ran.
fn record_system_file(argv: &[String]) {
    if let Ok(record) = std::env::var("MOCK_SYSTEM_FILE_RECORD") {
        let path = argv
            .windows(2)
            .find(|w| w[0] == "--append-system-prompt-file" || w[0] == "--system-prompt-file")
            .expect("native system file flag");
        let contents = std::fs::read_to_string(&path[1]).expect("native system file contents");
        std::fs::write(
            record,
            serde_json::json!({"flag": path[0], "path": path[1], "contents": contents}).to_string(),
        )
        .expect("record native system delivery");
    }
}

/// MOCK_SETTINGS_RECORD: what the per-run `--settings` file held while the harness ran.
fn record_settings_file(argv: &[String]) {
    if let Ok(record) = std::env::var("MOCK_SETTINGS_RECORD") {
        let settings = argv
            .windows(2)
            .find(|pair| pair[0] == "--settings")
            .and_then(|pair| std::fs::read_to_string(&pair[1]).ok())
            .unwrap_or_default();
        std::fs::write(record, settings).expect("record the settings delivery");
    }
}

/// What a directory holds: each entry as `{"link": <target>}`, `{"file":
/// <contents>}` or `{"dir": {…}}`, recursing into real directories only.
/// Sorted by name, since a file system lists them in an order of its own.
fn describe_tree(dir: &std::path::Path) -> serde_json::Value {
    let mut out = serde_json::Map::new();
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let path = entry.path();
        let value = match std::fs::symlink_metadata(&path) {
            Ok(meta) if meta.file_type().is_symlink() => serde_json::json!({
                "link": std::fs::read_link(&path).unwrap_or_default().display().to_string()
            }),
            Ok(meta) if meta.is_dir() => serde_json::json!({ "dir": describe_tree(&path) }),
            _ => serde_json::json!({
                "file": std::fs::read_to_string(&path).unwrap_or_default()
            }),
        };
        out.insert(name, value);
    }
    out.sort_keys();
    serde_json::Value::Object(out)
}

/// MOCK_IN_LIVE_WORK: run the argv from the live area's `work` directory,
/// after writing the plan's `files` there, with its `env` set.
fn in_live_work(plan: &str) -> ! {
    let plan: serde_json::Value =
        serde_json::from_str(plan).unwrap_or_else(|_| refuse("MOCK_IN_LIVE_WORK must be JSON"));
    let live = std::env::var_os("_ONEHARNESS_DOMAIN_LIVE")
        .unwrap_or_else(|| refuse("MOCK_IN_LIVE_WORK needs an open live area"));
    let work = std::path::Path::new(&live).join("work");
    let text = |value: &serde_json::Value| {
        value
            .as_str()
            .unwrap_or_else(|| refuse("MOCK_IN_LIVE_WORK values must be strings"))
            .to_string()
    };
    for (path, content) in plan["files"].as_object().into_iter().flatten() {
        // Only a relative path of plain components stays inside `work`.
        let relative = std::path::Path::new(path);
        if path.is_empty()
            || !relative
                .components()
                .all(|part| matches!(part, std::path::Component::Normal(_)))
        {
            refuse("MOCK_IN_LIVE_WORK files must be relative paths inside the area");
        }
        let path = work.join(relative);
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        std::fs::write(&path, text(content))
            .unwrap_or_else(|_| refuse("MOCK_IN_LIVE_WORK could not write a file"));
    }
    let argv: Vec<String> = std::env::args().skip(1).collect();
    let Some((program, args)) = argv.split_first() else {
        refuse("MOCK_IN_LIVE_WORK needs a command");
    };
    let mut command = std::process::Command::new(program);
    command
        .args(args)
        .current_dir(&work)
        .env_remove("MOCK_IN_LIVE_WORK");
    for (name, value) in plan["env"].as_object().into_iter().flatten() {
        command.env(name, text(value));
    }
    let status = command
        .status()
        .unwrap_or_else(|_| refuse("MOCK_IN_LIVE_WORK could not start its command"));
    std::process::exit(status.code().unwrap_or(1));
}

/// MOCK_SEALED_RECORD: what a sealed harness child is handed, one JSON line
/// per invocation (see the knob's entry above).
fn record_sealed(argv: &[String]) {
    let Ok(record) = std::env::var("MOCK_SEALED_RECORD") else {
        return;
    };
    let env: serde_json::Map<String, serde_json::Value> = [
        "HOME",
        "USERPROFILE",
        "HOMEDRIVE",
        "HOMEPATH",
        "GIT_AUTHOR_NAME",
        "GIT_AUTHOR_EMAIL",
        "GIT_COMMITTER_NAME",
        "GIT_COMMITTER_EMAIL",
        "ONEHARNESS_DOMAIN",
        "ONEHARNESS_DOMAIN_FILES",
        "CLAUDE_CONFIG_DIR",
        "CODEX_HOME",
        "TMPDIR",
    ]
    .iter()
    .filter_map(|name| {
        std::env::var(name)
            .ok()
            .map(|value| ((*name).to_string(), serde_json::Value::String(value)))
    })
    .collect();
    // The first `--settings` naming a file: an inline document beside it is
    // the caller's own, and stays on the recorded argv.
    let settings = argv
        .windows(2)
        .filter(|pair| pair[0] == "--settings")
        .find_map(|pair| std::fs::read_to_string(&pair[1]).ok())
        .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok());
    let config = std::env::var("CLAUDE_CONFIG_DIR")
        .or_else(|_| std::env::var("CODEX_HOME"))
        .map(|dir| describe_tree(std::path::Path::new(&dir)))
        .unwrap_or(serde_json::Value::Null);
    let home = std::env::var("HOME")
        .map(|dir| describe_tree(std::path::Path::new(&dir)))
        .unwrap_or(serde_json::Value::Null);
    let line = serde_json::json!({
        "argv": argv,
        "cwd": std::env::current_dir().map(|dir| dir.display().to_string()).unwrap_or_default(),
        "env": env,
        "settings": settings,
        "config": config,
        "home": home,
    });
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(record)
    {
        // One write, so concurrent invocations' lines never interleave.
        let _ = file.write_all(format!("{line}\n").as_bytes());
    }
}

/// Hold the end of an interrupted turn until the file MOCK_INTERRUPT_GATE
/// names exists: `true` once it did, for the caller to log `GATE_OPENED`, and
/// `false` when no gate was asked for. A gate that never opens ends the
/// process after 30s, so a test that forgot to open it gets its own failure
/// back rather than a hung suite.
fn await_interrupt_gate() -> bool {
    let Some(gate) = std::env::var_os("MOCK_INTERRUPT_GATE") else {
        return false;
    };
    let until = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while !std::path::Path::new(&gate).exists() {
        if std::time::Instant::now() >= until {
            let _ = writeln!(
                std::io::stderr(),
                "mock harness: MOCK_INTERRUPT_GATE never opened"
            );
            std::process::exit(3);
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    true
}

/// Wait MOCK_SLOW_NEXT_READ_MS before the next read of stdin, when set.
fn slow_next_read() {
    if let Some(delay) = millis_knob("MOCK_SLOW_NEXT_READ_MS") {
        std::thread::sleep(std::time::Duration::from_millis(delay));
    }
}

/// Close this process's stdin, so a write the client makes after this fails
/// instead of being buffered for a reader that will never read it.
fn close_stdin() {
    #[cfg(unix)]
    // SAFETY: fd 0 is this process's stdin; nothing reads it after this call.
    unsafe {
        libc::close(0);
    }
}

/// Block until `path` names this process's pid on a line of its own — the
/// release a [`MOCK_HOLD_FILE`](self) caller writes once it has finished asking
/// the OS about this child. It returns only once that release has arrived;
/// waiting past `HOLD_MAX` ends the process instead, so a caller that never
/// releases gets its own assertion back, loudly, rather than a hung suite.
fn wait_until_released(path: &str) {
    const HOLD_MAX: std::time::Duration = std::time::Duration::from_secs(30);
    // The release arrives in this file, so being able to open it is the whole
    // precondition — established by opening it, not inferred from the shape of
    // the path, which cannot tell a writable directory from an unwritable one.
    // A hold nothing can ever release would otherwise spend the entire bound
    // waiting and then hand its caller a child it never held.
    if let Err(error) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
    {
        let _ = writeln!(
            std::io::stderr(),
            "mock harness: MOCK_HOLD_FILE '{path}' cannot be opened for a release to arrive in: {error}"
        );
        std::process::exit(2);
    }
    let me = std::process::id().to_string();
    let deadline = std::time::Instant::now() + HOLD_MAX;
    loop {
        if let Ok(text) = std::fs::read_to_string(path) {
            if text.lines().any(|line| line.trim() == me) {
                return;
            }
        }
        if std::time::Instant::now() >= deadline {
            // Running on regardless would be the very thing the hold exists to
            // stop: a caller that never released this child would get one it
            // had not held, and an assertion about it that means nothing. So
            // the bound ends the process loudly instead — it is there to stop a
            // misuse hanging the suite, not to let one through.
            let _ = writeln!(
                std::io::stderr(),
                "mock harness: MOCK_HOLD_FILE {path} never named pid {me} within {HOLD_MAX:?}"
            );
            std::process::exit(2);
        }
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
}

/// Run `command` as a harness runs a command hook: through the platform shell,
/// the payload on stdin, and its exit code and stdout recorded for the test.
fn fire_hook(command: &str) {
    use std::process::{Command, Stdio};

    let payload = std::env::var("MOCK_HOOK_PAYLOAD")
        .ok()
        .and_then(|path| std::fs::read(path).ok())
        .unwrap_or_default();
    // On Windows the command reaches `cmd` verbatim, as Codex's hook runner
    // hands it over (codex-rs/hooks/src/engine/command_runner.rs,
    // `build_command`: `%COMSPEC%` else `cmd.exe`, `/C`, then the command
    // wrapped in one pair of quotes through `raw_arg`). Rust's own argument
    // quoting would escape a quoted binary path's quotes as `\"`, which `cmd`
    // does not read, so the hook would never start. (Claude Code runs a
    // shell-form hook on Windows through Git Bash, else PowerShell, where the
    // same quoted path is read as one word.)
    #[cfg(windows)]
    let mut shell = {
        use std::os::windows::process::CommandExt;
        let comspec = std::env::var_os("COMSPEC").unwrap_or_else(|| "cmd.exe".into());
        let mut shell = Command::new(comspec);
        shell.arg("/C").raw_arg(format!("\"{command}\""));
        shell
    };
    #[cfg(not(windows))]
    let mut shell = {
        let mut shell = Command::new("sh");
        shell.args(["-c", command]);
        shell
    };
    let child = shell
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn();
    let output = child.and_then(|mut child| {
        if let Some(mut stdin) = child.stdin.take() {
            let _ = stdin.write_all(&payload);
        }
        child.wait_with_output()
    });
    if let Ok(path) = std::env::var("MOCK_HOOK_RESULT") {
        let result = match output {
            Ok(output) => serde_json::json!({
                "exit": output.status.code(),
                "stdout": String::from_utf8_lossy(&output.stdout),
            }),
            Err(error) => serde_json::json!({ "error": error.to_string() }),
        };
        let _ = std::fs::write(path, result.to_string());
    }
}

/// The `codex exec` flag that runs hooks without their persisted trust.
const HOOK_TRUST_FLAG: &str = "--dangerously-bypass-hook-trust";

/// The `PreToolUse` command hooks a Codex invocation of `argv` loads, as
/// Codex loads them, each layer beside the others: none unless
/// `features.hooks=true`; else those of `$CODEX_HOME/hooks.json`, of
/// `$CODEX_HOME/config.toml`'s `[[hooks.PreToolUse]]`, of the project's
/// `.codex/hooks.json` (where `--mock-rules` delivers).
fn codex_pre_tool_use_hooks(argv: &[String]) -> Vec<String> {
    let overrides: Vec<&str> = argv
        .windows(2)
        .filter(|pair| pair[0] == "-c" || pair[0] == "--config")
        .map(|pair| pair[1].as_str())
        .collect();
    if !overrides.contains(&"features.hooks=true") {
        return Vec::new();
    }
    let mut groups = Vec::new();
    let home = std::path::PathBuf::from(std::env::var_os("CODEX_HOME").unwrap_or_default());
    let project = std::env::current_dir().unwrap_or_default().join(".codex");
    for file in [home.join("hooks.json"), project.join("hooks.json")] {
        if let Some(file) = std::fs::read_to_string(file)
            .ok()
            .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
        {
            groups.extend(
                file["hooks"]["PreToolUse"]
                    .as_array()
                    .cloned()
                    .unwrap_or_default(),
            );
        }
    }
    if let Some(config) = std::fs::read_to_string(home.join("config.toml"))
        .ok()
        .and_then(|text| toml::from_str::<toml::Table>(&text).ok())
    {
        let json = serde_json::to_value(&config).unwrap_or_default();
        groups.extend(
            json["hooks"]["PreToolUse"]
                .as_array()
                .cloned()
                .unwrap_or_default(),
        );
    }
    groups
        .iter()
        .flat_map(|group| group["hooks"].as_array().cloned().unwrap_or_default())
        .filter(|hook| hook["type"] == "command")
        .filter_map(|hook| hook["command"].as_str().map(str::to_string))
        .collect()
}

/// MOCK_CODEX_SHELL_CALLS: run each scripted shell command as a Codex turn's
/// tool call, through the turn's `PreToolUse` hooks when they are `trusted`
/// (an untrusted hook is skipped, as Codex skips it), logging each outcome.
fn codex_shell_calls(argv: &[String], trusted: bool) {
    use std::process::{Command, Stdio};
    let Ok(calls) = mock_var("MOCK_CODEX_SHELL_CALLS") else {
        return;
    };
    let hooks = if trusted {
        codex_pre_tool_use_hooks(argv)
    } else {
        Vec::new()
    };
    let home = std::env::var("CODEX_HOME").unwrap_or_default();
    for call in calls.lines().filter(|call| !call.trim().is_empty()) {
        let payload = serde_json::json!({
            "hook_event_name": "PreToolUse",
            "tool_name": "Bash",
            "tool_input": {"command": call},
        })
        .to_string();
        let denied = hooks.iter().any(|hook| {
            let Ok(mut child) = Command::new("sh")
                .args(["-c", hook])
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::inherit())
                .spawn()
            else {
                return false;
            };
            if let Some(mut stdin) = child.stdin.take() {
                let _ = stdin.write_all(payload.as_bytes());
            }
            let Ok(output) = child.wait_with_output() else {
                return false;
            };
            output.status.code() == Some(2)
                || serde_json::from_slice::<serde_json::Value>(&output.stdout).is_ok_and(
                    |verdict| {
                        verdict
                            .pointer("/hookSpecificOutput/permissionDecision")
                            .and_then(serde_json::Value::as_str)
                            == Some("deny")
                    },
                )
        });
        let output = if denied {
            String::new()
        } else {
            Command::new("sh")
                .args(["-c", call])
                .stderr(Stdio::null())
                .output()
                .map(|output| String::from_utf8_lossy(&output.stdout).into_owned())
                .unwrap_or_default()
        };
        if let Ok(path) = mock_var("MOCK_CODEX_SHELL_LOG") {
            if let Ok(mut log) = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(path)
            {
                let line = serde_json::json!({
                    "command": call,
                    "home": home,
                    "hooks": hooks.len(),
                    "denied": denied,
                    "output": output,
                });
                // One write per line: two parallel turns share the log.
                let _ = log.write_all(format!("{line}\n").as_bytes());
            }
        }
    }
}

/// `codex login --with-api-key`: the key on stdin stored in `$CODEX_HOME`.
fn codex_login() -> ! {
    let mut key = String::new();
    let _ = std::io::Read::read_to_string(&mut std::io::stdin(), &mut key);
    let key = key.trim_end_matches(['\r', '\n']);
    if let Ok(path) = std::env::var("MOCK_CODEX_LOGIN_LOG") {
        if let Ok(mut file) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
        {
            let argv: Vec<String> = std::env::args().collect();
            let _ = writeln!(
                file,
                "{}",
                serde_json::json!({ "argv": argv, "home": std::env::var("CODEX_HOME").ok() })
            );
        }
    }
    let hold = std::env::var("MOCK_CODEX_LOGIN_HOLD_MS")
        .ok()
        .and_then(|ms| ms.parse().ok());
    if let Some(ms) = hold {
        std::thread::sleep(std::time::Duration::from_millis(ms));
    }
    let Some(home) = std::env::var_os("CODEX_HOME").map(std::path::PathBuf::from) else {
        eprintln!("CODEX_HOME is not set");
        std::process::exit(1);
    };
    let mut auth = serde_json::json!({"auth_mode": "apikey", "OPENAI_API_KEY": key});
    if let Ok(serde_json::Value::Object(extra)) = std::env::var("MOCK_CODEX_LOGIN_AUTH")
        .map(|text| serde_json::from_str(&text).unwrap_or_default())
    {
        for (name, value) in extra {
            if value.is_null() {
                auth.as_object_mut().map(|auth| auth.remove(&name));
            } else {
                auth[name] = value;
            }
        }
    }
    let auth = std::env::var("MOCK_CODEX_LOGIN_AUTH_RAW").unwrap_or_else(|_| auth.to_string());
    // MOCK_CODEX_LOGIN_AUTH_LINK: store the login beside the home and leave
    // `auth.json` a link to it, a file the sealed check must not follow.
    if std::env::var_os("MOCK_CODEX_LOGIN_AUTH_LINK").is_some() {
        let stored = std::env::var_os("MOCK_CODEX_LOGIN_AUTH_FILE")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| home.with_extension("auth.json"));
        let _ = std::fs::write(&stored, &auth);
        #[cfg(unix)]
        let _ = std::os::unix::fs::symlink(&stored, home.join("auth.json"));
    } else {
        let _ = std::fs::write(home.join("auth.json"), &auth);
    }
    let config = home.join("config.toml");
    if let Ok(whole) = std::env::var("MOCK_CODEX_LOGIN_CONFIG_RAW") {
        let _ = std::fs::write(&config, whole);
    }
    if let Ok(extra) = std::env::var("MOCK_CODEX_LOGIN_CONFIG") {
        let existing = std::fs::read_to_string(&config).unwrap_or_default();
        let _ = std::fs::write(&config, format!("{extra}\n{existing}"));
    }
    // MOCK_CODEX_LOGIN_CONFIG_LINK: the overlay moved beside the home and
    // `config.toml` left a link to it.
    if std::env::var_os("MOCK_CODEX_LOGIN_CONFIG_LINK").is_some() {
        let stored = home.with_extension("config.toml");
        let _ = std::fs::rename(&config, &stored);
        #[cfg(unix)]
        let _ = std::os::unix::fs::symlink(&stored, &config);
    }
    if let Some((file, how)) = std::env::var("MOCK_CODEX_LOGIN_BREAK")
        .ok()
        .as_deref()
        .and_then(|spec| spec.split_once(':'))
        .filter(|(file, _)| matches!(*file, "auth.json" | "config.toml"))
    {
        let path = home.join(file);
        match how {
            "missing" => {
                let _ = std::fs::remove_file(&path);
            }
            "directory" => {
                let _ = std::fs::remove_file(&path);
                let _ = std::fs::create_dir(&path);
            }
            "not-utf8" => {
                let _ = std::fs::write(&path, [0xff, 0xfe, 0x00]);
            }
            _ => {}
        }
    }
    if let Ok(text) = std::env::var("MOCK_CODEX_LOGIN_STDOUT") {
        print!("{text}");
    }
    if let Ok(text) = std::env::var("MOCK_CODEX_LOGIN_STDERR") {
        eprint!("{text}");
    }
    let _ = std::io::stdout().flush();
    if let (Some(_), Ok(path)) = (hold, std::env::var("MOCK_CODEX_LOGIN_LOG")) {
        if let Ok(mut file) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
        {
            let _ = writeln!(file, "{}", serde_json::json!({ "ended": home }));
        }
    }
    std::process::exit(
        std::env::var("MOCK_CODEX_LOGIN_EXIT")
            .ok()
            .and_then(|code| code.parse().ok())
            .unwrap_or(0),
    );
}

pub fn run() -> ! {
    #[cfg(windows)]
    if std::env::var_os("ONEHARNESS_MOCK_NATIVE_DESCENDANT").is_some() {
        run_native_descendant();
    }

    // The long-lived helper a shared app-server starts (CODEX_MOCK_HELPER):
    // it only lives, until something stops it.
    if std::env::var_os("ONEHARNESS_MOCK_APP_SERVER_HELPER").is_some() {
        loop {
            std::thread::sleep(std::time::Duration::from_secs(3600));
        }
    }

    if let Ok(plan) = std::env::var("MOCK_IN_LIVE_WORK") {
        in_live_work(&plan);
    }

    let argv: Vec<String> = std::env::args().skip(1).collect();
    if argv == ["login", "--with-api-key"] {
        open_codex_index();
        codex_login();
    }
    if argv.iter().any(|arg| arg == "exec" || arg == "app-server") {
        if let Ok(expected) = std::env::var("MOCK_CODEX_REQUIRE_LOGIN") {
            let Some(home) = std::env::var_os("CODEX_HOME").map(std::path::PathBuf::from) else {
                eprintln!("Not logged in: CODEX_HOME is missing; select a Codex home before exec.");
                std::process::exit(1);
            };
            let auth = std::fs::read(home.join("auth.json"))
                .ok()
                .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok());
            if let Ok(path) = std::env::var("MOCK_CODEX_TURN_HOME") {
                std::fs::write(path, home.to_string_lossy().as_bytes()).unwrap();
            }
            if auth
                .as_ref()
                .and_then(|auth| auth["OPENAI_API_KEY"].as_str())
                != Some(expected.as_str())
            {
                eprintln!("Not logged in. Run `codex login` or set CODEX_API_KEY.");
                std::process::exit(1);
            }
            if std::env::var_os("MOCK_CODEX_LOGIN_SESSIONS").is_some() {
                codex_exec_threads(&home.join("sessions"), &argv);
            }
            if expected == "sk-rejected" {
                println!(
                    "{}",
                    serde_json::json!({"type":"turn.failed","error":{"message":"401 Unauthorized: Incorrect API key provided", "code":"invalid_api_key"}})
                );
                std::process::exit(1);
            }
        }

        if let Ok(path) = std::env::var("MOCK_CODEX_EXEC_COUNT") {
            if let Ok(mut file) = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(path)
            {
                let _ = writeln!(file, "exec");
            }
        }
    }

    // Replay a prompt-less initialize response before accepting any user frame.
    // A `--version` probe is answered as one below, never as a turn.
    let probing = std::env::args().skip(1).eq(["--version".to_string()]);
    if let (Ok(account), false) = (std::env::var("MOCK_BILLING_ACCOUNT"), probing) {
        if let (Ok(path), Ok(names)) = (
            std::env::var("MOCK_BILLING_ENV_FILE"),
            std::env::var("MOCK_BILLING_ENV_NAMES"),
        ) {
            let env: std::collections::BTreeMap<_, _> = names
                .split(',')
                .filter_map(|name| std::env::var(name).ok().map(|value| (name, value)))
                .collect();
            let _ = std::fs::write(path, serde_json::to_vec(&env).unwrap_or_default());
        }
        if let Ok(path) = std::env::var("MOCK_ENV_FILE") {
            let env: std::collections::BTreeMap<String, String> = std::env::vars().collect();
            let _ = std::fs::write(path, serde_json::to_vec(&env).unwrap_or_default());
        }
        if let Ok(path) = std::env::var("MOCK_ARGV_FILE") {
            let _ = std::fs::write(
                path,
                std::env::args().skip(1).collect::<Vec<_>>().join("\n"),
            );
        }

        record_system_file(&std::env::args().skip(1).collect::<Vec<_>>());
        record_settings_file(&std::env::args().skip(1).collect::<Vec<_>>());
        record_sealed(&std::env::args().skip(1).collect::<Vec<_>>());
        let stdin = std::io::stdin();
        let mut lines = std::io::BufRead::lines(stdin.lock());
        if let Some(Ok(line)) = lines.next() {
            if let Ok(log) = std::env::var("MOCK_BILLING_INPUT") {
                let _ = std::fs::write(log, format!("{line}\n"));
            }
            if std::env::var_os("MOCK_BILLING_UNANSWERED").is_some() {
                for line in lines.map_while(Result::ok) {
                    if let Ok(log) = std::env::var("MOCK_BILLING_INPUT") {
                        if let Ok(mut file) = std::fs::OpenOptions::new().append(true).open(log) {
                            let _ = writeln!(file, "{line}");
                        }
                    }
                }
                std::process::exit(0);
            }
            let request: serde_json::Value = serde_json::from_str(&line).unwrap_or_default();
            let account: serde_json::Value = serde_json::from_str(&account).unwrap_or_default();
            println!(
                "{}",
                serde_json::json!({"type":"control_response","response":{
                "request_id":request["request_id"],"subtype":"success","response":{"account":account}}})
            );
            let _ = std::io::stdout().flush();
            if let Ok(log) = std::env::var("MOCK_TURN_LOG") {
                // The controlled turn takes the stream's lock itself.
                drop(lines);
                run_controlled_turn(&log);
            }
            if let Some(Ok(line)) = lines.next() {
                if let Ok(log) = std::env::var("MOCK_BILLING_INPUT") {
                    if let Ok(mut file) = std::fs::OpenOptions::new().append(true).open(log) {
                        let _ = writeln!(file, "{line}");
                    }
                }
                // Native transcript evidence is separate from the output stream.
                if let Ok(transcript) = std::env::var("MOCK_BILLING_TRANSCRIPT") {
                    let home =
                        std::env::var("CLAUDE_CONFIG_DIR").expect("billing config directory");
                    std::fs::write(
                        std::path::Path::new(&home).join("session.jsonl"),
                        transcript,
                    )
                    .expect("write mock billing transcript");
                }
                if let Some(steps) = turn_steps(std::env::var("MOCK_TURN_STEPS").ok()) {
                    play_turn_and_exit(&steps);
                }
                println!(
                    "{}",
                    std::env::var("MOCK_STDOUT")
                        .unwrap_or_else(|_| "{\"type\":\"result\",\"result\":\"ok\"}".into())
                );
                let _ = std::io::stdout().flush();
                if let Ok(stderr) = std::env::var("MOCK_STDERR") {
                    eprint!("{stderr}");
                }
                if let Ok(delay) = std::env::var("MOCK_SLEEP_MS") {
                    std::thread::sleep(std::time::Duration::from_millis(
                        delay.parse().unwrap_or(0),
                    ));
                }
                std::process::exit(
                    std::env::var("MOCK_EXIT")
                        .ok()
                        .and_then(|value| value.parse().ok())
                        .unwrap_or(0),
                );
            }
        }
        std::process::exit(0);
    }

    let argv: Vec<String> = std::env::args().skip(1).collect();
    if argv == ["--version"] {
        answer_version(&argv);
    }

    if let Ok(path) = std::env::var("MOCK_HOLD_FILE") {
        wait_until_released(&path);
    }

    if let Ok(path) = std::env::var("MOCK_ARGV_FILE") {
        let _ = std::fs::write(path, argv.join("\n"));
    }

    if let Ok(command) = std::env::var("MOCK_HOOK_COMMAND") {
        fire_hook(&command);
    }

    // codex-cli 0.159.2's `app-server` has no hook-trust flag; clap refuses it.
    if argv.first().is_some_and(|first| first == "app-server")
        && argv.iter().any(|arg| arg == HOOK_TRUST_FLAG)
    {
        let _ = write!(
            std::io::stderr(),
            "error: unexpected argument '{HOOK_TRUST_FLAG}' found\n\nUsage: codex app-server [OPTIONS] [COMMAND]\n\nFor more information, try '--help'.\n"
        );
        std::process::exit(2);
    }
    if argv.first().is_some_and(|first| first == "exec") {
        codex_shell_calls(&argv, argv.iter().any(|arg| arg == HOOK_TRUST_FLAG));
        if mock_var_os("MOCK_CODEX_ROLLOUT_CALLS").is_some() {
            if let Some(thread) = std::env::var("MOCK_STDOUT").ok().and_then(|stdout| {
                stdout.lines().find_map(|line| {
                    serde_json::from_str::<serde_json::Value>(line).ok()?["thread_id"]
                        .as_str()
                        .map(str::to_string)
                })
            }) {
                append_rollout_calls(std::env::var_os("CODEX_HOME"), &thread);
            }
        }
    }

    record_system_file(&argv);
    record_settings_file(&argv);
    record_sealed(&argv);
    #[cfg(unix)]
    if let Ok(log) = std::env::var("MOCK_CRUSH_HTTP_LOG") {
        run_crush_http_server(&log, &argv);
    }

    if let Ok(store) = std::env::var("MOCK_CRUSH_STORE") {
        // A `-D`/`--data-dir` moves the store, as it does crush's, and so does
        // `-c`/`--cwd`, to `<cwd>/.crush`, crush's default data directory.
        let store = crush_flag(&argv, ["--data-dir", "-D"])
            .or_else(|| {
                crush_flag(&argv, ["--cwd", "-c"]).map(|cwd| {
                    std::path::Path::new(&cwd)
                        .join(".crush")
                        .display()
                        .to_string()
                })
            })
            .unwrap_or(store);
        match argv.first().map(String::as_str) {
            Some("session") => answer_crush_session(&store, &argv),
            Some("run") => {
                if let Ok(reply) = std::env::var("MOCK_CRUSH_REPLY") {
                    record_crush_turn(&store, &argv, &reply);
                }
            }
            _ => {}
        }
    }

    if let Ok(path) = std::env::var("MOCK_INPUT_FILE") {
        // A recording that dropped or mangled stdin would pass for a delivery
        // that never happened, so an unreadable or non-UTF-8 stdin fails loudly.
        let mut stdin = String::new();
        if let Err(err) = std::io::Read::read_to_string(&mut std::io::stdin(), &mut stdin) {
            let _ = writeln!(
                std::io::stderr(),
                "mock harness: MOCK_INPUT_FILE could not read stdin: {err}"
            );
            std::process::exit(2);
        }
        let input = serde_json::json!({ "argv": argv, "stdin": stdin });
        let _ = std::fs::write(path, input.to_string());
    }

    if let Ok(dir) = std::env::var("MOCK_IMAGE_COPY_DIR") {
        let named = argv.iter().filter_map(|a| a.strip_prefix("--image="));
        for (index, image) in named.enumerate() {
            let copy = std::path::Path::new(&dir).join(format!("{index}.bin"));
            if let Err(err) = std::fs::copy(image, &copy) {
                let _ = writeln!(
                    std::io::stderr(),
                    "mock harness: MOCK_IMAGE_COPY_DIR could not copy {image}: {err}"
                );
                std::process::exit(2);
            }
        }
    }

    open_codex_index();

    if let Ok(entries) = std::env::var("MOCK_HOME_WRITE") {
        write_into_home(&entries);
    }

    if let Ok(path) = std::env::var("MOCK_HOME_SNAPSHOT") {
        record_home_snapshot(&path);
    }

    if let Ok(path) = std::env::var("MOCK_ENV_FILE") {
        // Every inherited variable, as one JSON object: what a journey asserts
        // a setting delivered by environment (and nothing else) reached.
        let env: serde_json::Map<String, serde_json::Value> = std::env::vars()
            .map(|(key, value)| (key, serde_json::Value::String(value)))
            .collect();
        let _ = std::fs::write(path, serde_json::Value::Object(env).to_string());
    }

    if let Ok(path) = mock_var("MOCK_CODEX_PLUGINS_LOG") {
        record_codex_plugins(&path, &argv);
    }

    if let Ok(path) = mock_var("MOCK_INVOCATION_LOG") {
        record_invocation(&path, &argv);
    }

    sessions::run_if_requested(&argv);

    if let Ok(path) = mock_var("MOCK_CODEX_CATALOG_LOG") {
        codex_model_catalog(&path, &argv);
    }

    if let Ok(dir) = mock_var("MOCK_CODEX_THREADS") {
        codex_exec_threads(std::path::Path::new(&dir), &argv);
    }

    // `codex app-server --listen unix://PATH`: the shared server a pooled
    // dispatch's turn runs on.
    #[cfg(unix)]
    if argv.first().is_some_and(|first| first == "app-server")
        && argv.iter().any(|arg| arg == "--listen")
    {
        listen_server::run(&argv);
    }

    // Append one line to the run log (when configured), opening fresh each time so
    // concurrent invocations share the file via the OS's append semantics.
    let log_line = |line: &str| {
        if let Ok(path) = std::env::var("MOCK_LOG_FILE") {
            if let Ok(mut f) = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(path)
            {
                let _ = f.write_all(line.as_bytes());
                let _ = f.flush();
            }
        }
    };

    #[cfg(unix)]
    if let Ok(ms) = std::env::var("MOCK_NATIVE_GRANDCHILD_MS") {
        let count = ms
            .parse::<u64>()
            .ok()
            .map(|value| (value / 50).max(1))
            .unwrap_or(1);
        // The shell receives transcript bytes through inherited environment, not
        // interpolation, so arbitrary JSON remains data. Ignoring TERM forces
        // oneharness to exercise the group-wide KILL fallback after its grace.
        let script = r#"
            trap '' TERM
            printf '%s' "${MOCK_STDOUT:-}"
            printf '%s' "${MOCK_STDERR:-}" >&2
            i=0
            while [ "$i" -lt "$1" ]; do
                if [ -n "${MOCK_TICK_FILE:-}" ]; then
                    printf x >> "$MOCK_TICK_FILE"
                fi
                i=$((i + 1))
                sleep 0.05
            done
        "#;
        let status = std::process::Command::new("sh")
            .args(["-c", script, "oneharness-native-child", &count.to_string()])
            .status();
        std::process::exit(status.ok().and_then(|s| s.code()).unwrap_or(1));
    }

    #[cfg(windows)]
    if std::env::var_os("MOCK_NATIVE_GRANDCHILD_MS").is_some() {
        // Windows does not tie a process's lifetime to its parent. This native
        // child would therefore survive a direct launcher kill and retain the
        // inherited stdout/stderr handles; the runner's Job Object must own it.
        let status = std::env::current_exe()
            .and_then(|executable| {
                std::process::Command::new(executable)
                    .env("ONEHARNESS_MOCK_NATIVE_DESCENDANT", "1")
                    .status()
            })
            .ok();
        std::process::exit(status.and_then(|value| value.code()).unwrap_or(1));
    }

    if std::env::var_os("MOCK_ECHO_PWD").is_some() {
        let pwd = std::env::var("PWD").unwrap_or_default();
        let _ = write!(std::io::stdout(), "PWD={pwd}");
        let _ = std::io::stdout().flush();
        std::process::exit(0);
    }

    if let Ok(name) = std::env::var("MOCK_ECHO_ENV") {
        let value = std::env::var(&name).unwrap_or_default();
        let _ = write!(std::io::stdout(), "{name}={value}");
        let _ = std::io::stdout().flush();
        std::process::exit(0);
    }

    if let Ok(path) = std::env::var("MOCK_CAT_FILE") {
        let contents = std::fs::read_to_string(&path).unwrap_or_default();
        let _ = write!(std::io::stdout(), "{contents}");
        let _ = std::io::stdout().flush();
        std::process::exit(0);
    }

    // An early stdin EOF still answers, so a probe that writes fewer lines than
    // expected sees a real response rather than a hang.
    if let Ok(path) = std::env::var("MOCK_TURN_LOG") {
        run_controlled_turn(&path);
    }

    // A `codex exec` turn beside a run overlay's helper app-servers is no
    // app-server itself.
    if let Some(path) = mock_var("MOCK_CODEX_APP_SERVER_LOG")
        .ok()
        .filter(|_| argv.first().is_none_or(|first| first != "exec"))
    {
        run_codex_app_server(&path);
    }
    if let Ok(path) = std::env::var("MOCK_ACP_LOG") {
        run_acp_server(&path);
    }

    if let Ok(path) = std::env::var("MOCK_HTTP_CONTROL_LOG") {
        run_http_control_server(&path);
    }

    if let Ok(count) = std::env::var("MOCK_REPLY_AFTER_LINES") {
        // Loud on a malformed value: silently reading it as 1 would let a
        // typo'd test drive the wrong exchange and still report success.
        let Ok(wanted) = count.parse::<usize>() else {
            let _ = write!(
                std::io::stderr(),
                "mock harness: MOCK_REPLY_AFTER_LINES must be a whole number of stdin lines, got `{count}`"
            );
            let _ = std::io::stderr().flush();
            std::process::exit(2);
        };
        // Bounded, not merely numeric: the delay becomes an `Instant` deadline
        // further down, and `Instant + Duration` panics rather than saturates
        // once the sum leaves the platform clock's range. Refusing the value
        // here makes a mistyped knob one legible message on every platform,
        // instead of a crash on some and a wait no run outlasts on the rest.
        let raw_delay = std::env::var("MOCK_REPLY_DELAY_MS").unwrap_or_else(|_| "0".to_string());
        let delay = match raw_delay.parse::<u64>() {
            Ok(delay) if delay <= MAX_REPLY_DELAY_MS => delay,
            _ => {
                let _ = write!(
                    std::io::stderr(),
                    "mock harness: MOCK_REPLY_DELAY_MS must be a whole number of milliseconds \
                     from 0 to {MAX_REPLY_DELAY_MS} ({} minutes), got `{raw_delay}`",
                    MAX_REPLY_DELAY_MS / 60_000
                );
                let _ = std::io::stderr().flush();
                std::process::exit(2);
            }
        };
        let record = std::env::var("MOCK_REQUEST_FILE").ok();
        let (requests, saw_eof) = read_requests(wanted, delay, record.is_some());
        if let Some(path) = record {
            let _ = std::fs::write(path, requests.join("\n"));
        }
        // A delayed answer models a server whose reply is asynchronous, and such
        // a server shuts down on EOF with that reply still in flight. Exiting
        // unanswered is the whole point of the mode: a caller that closed stdin
        // behind its request gets silence, exactly as the real one gives it.
        if delay > 0 && saw_eof {
            std::process::exit(0);
        }
        if let Ok(text) = std::env::var("MOCK_STDERR") {
            let _ = write!(std::io::stderr(), "{text}");
            let _ = std::io::stderr().flush();
        }
        let _ = writeln!(
            std::io::stdout(),
            "{}",
            scripted_stdout(scripted_attempt(), "")
        );
        let _ = std::io::stdout().flush();
        std::process::exit(
            std::env::var("MOCK_EXIT")
                .ok()
                .and_then(|code| code.parse().ok())
                .unwrap_or(0),
        );
    }

    if std::env::var_os("MOCK_LONG_RECEIPT").is_some() {
        let store = std::env::var("MOCK_OPENCODE_STORE").ok();
        if let (Some(store), Some("export")) = (&store, argv.first().map(String::as_str)) {
            export_opencode_session(store, argv.get(1).map(String::as_str));
        }
        let mut prompt = String::new();
        std::io::Read::read_to_string(&mut std::io::stdin(), &mut prompt)
            .expect("read long helper input");
        let opencode_run = argv.first().is_some_and(|arg| arg == "run")
            && arg_value_after(&argv, "--format") == Some("json");
        if let (Some(store), true) = (&store, opencode_run) {
            let sid = arg_value_after(&argv, "--session").map_or_else(
                || {
                    let nanos = std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .map_or(0, |d| d.as_nanos());
                    format!("ses_mock{nanos}x{}", std::process::id())
                },
                str::to_string,
            );
            let reply = long_receipt_text(&prompt);
            record_opencode_turn(store, &sid, &prompt, &reply);
            // The turn is stored under `sid`; its events may name another id, or none.
            let named = std::env::var("MOCK_OPENCODE_SESSION_ID").unwrap_or(sid);
            for mut event in [
                serde_json::json!({"type": "step_start", "part": {"type": "step-start"}}),
                serde_json::json!({"type": "text", "part": {"type": "text", "text": reply}}),
                serde_json::json!({"type": "step_finish", "part": {"type": "step-finish", "reason": "stop", "tokens": {"input": 1, "output": 1}}}),
            ] {
                if !named.is_empty() {
                    event["sessionID"] = serde_json::Value::String(named.clone());
                }
                println!("{event}");
            }
            std::process::exit(0);
        }
        if let Some(dir) = argv
            .windows(2)
            .find(|w| w[0] == "--openai-logging-dir")
            .map(|w| w[1].as_str())
        {
            write_qwen_request_log(dir, &prompt);
        }
        println!("{}", long_receipt_text(&prompt));
        std::process::exit(0);
    }

    if std::env::var_os("MOCK_CAPTURE_DELIVERY").is_some()
        || std::env::var_os("MOCK_DELIVERY_FILE").is_some()
    {
        let mut input = String::new();
        std::io::Read::read_to_string(&mut std::io::stdin(), &mut input)
            .expect("read delivery stdin");
        let path = argv
            .windows(2)
            .find(|w| w[0] == "--append-system-prompt-file")
            .map(|w| &w[1]);
        let system = path.map(|p| std::fs::read_to_string(p).expect("read delivered system file"));
        let capture = serde_json::json!({"stdin": input, "system": system, "system_path": path, "argv": argv});
        if let Ok(record) = std::env::var("MOCK_DELIVERY_FILE") {
            let mut file = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(record)
                .expect("open delivery record");
            file.write_all(format!("{capture}\n").as_bytes())
                .expect("write delivery record");
        }
        if std::env::var_os("MOCK_CAPTURE_DELIVERY").is_some() {
            println!("{capture}");
            std::process::exit(0);
        }
    }

    if std::env::var_os("MOCK_ECHO_STDIN").is_some() {
        let mut buf = Vec::new();
        let _ = std::io::Read::read_to_end(&mut std::io::stdin(), &mut buf);
        let _ = std::io::stdout().write_all(&buf);
        let _ = std::io::stdout().flush();
        std::process::exit(0);
    }

    if let Ok(flag) = std::env::var("MOCK_CAT_ARG_AFTER") {
        let path = argv
            .iter()
            .position(|a| *a == flag)
            .and_then(|i| argv.get(i + 1));
        let contents = path
            .map(|p| std::fs::read_to_string(p).unwrap_or_default())
            .unwrap_or_default();
        let _ = write!(std::io::stdout(), "{contents}");
        let _ = std::io::stdout().flush();
        std::process::exit(0);
    }

    // Per-model failure: if the received argv selects the doomed model, fail with
    // a classifiable `model not found` stderr so a fallback fan-out falls through
    // it to the next model. Any other model runs normally.
    if let Ok(bad) = std::env::var("MOCK_FAIL_IF_MODEL") {
        let requested = argv
            .iter()
            .position(|a| a == "--model")
            .and_then(|i| argv.get(i + 1));
        if requested.map(String::as_str) == Some(bad.as_str()) {
            let msg = std::env::var("MOCK_FAIL_STDERR")
                .unwrap_or_else(|_| format!("error: model not found: {bad}"));
            let _ = write!(std::io::stderr(), "{msg}");
            let _ = std::io::stderr().flush();
            std::process::exit(1);
        }
    }

    log_line("S\n");
    if let Some(gate) = std::env::var_os("MOCK_OUTPUT_GATE") {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        while !std::path::Path::new(&gate).exists() {
            if std::time::Instant::now() >= deadline {
                eprintln!("mock harness: MOCK_OUTPUT_GATE never opened");
                std::process::exit(2);
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }
    if let Ok(ms) = std::env::var("MOCK_SLEEP_MS") {
        if let Ok(ms) = ms.parse::<u64>() {
            std::thread::sleep(std::time::Duration::from_millis(ms));
        }
    }
    log_line("E\n");

    if let Ok(text) = std::env::var("MOCK_STDERR") {
        let _ = write!(std::io::stderr(), "{text}");
    }

    // Per-attempt scripting, so a test can make the first response invalid and
    // a later one valid to exercise the structured-output retry loop.
    let attempt = scripted_attempt();
    let stdout = scripted_stdout(attempt, "{\"result\":\"mock ok\"}");
    let stdout = if std::env::var("MOCK_PRESERVE_STDOUT").as_deref() == Ok("1") {
        stdout
    } else {
        session_faithful_stdout(&argv, stdout)
    };

    if let Ok(chunk_bytes) = std::env::var("MOCK_STREAM_CHUNK_BYTES") {
        let chunk_bytes = chunk_bytes.parse::<usize>().unwrap_or(0);
        assert!(chunk_bytes > 0, "MOCK_STREAM_CHUNK_BYTES must be positive");
        let delay = std::env::var("MOCK_STREAM_DELAY_MS")
            .ok()
            .map(|value| {
                value
                    .parse::<u64>()
                    .expect("MOCK_STREAM_DELAY_MS must be an unsigned integer")
            })
            .unwrap_or(0);
        let mut out = std::io::stdout();
        for (index, chunk) in stdout.as_bytes().chunks(chunk_bytes).enumerate() {
            if index > 0 {
                std::thread::sleep(std::time::Duration::from_millis(delay));
            }
            if out.write_all(chunk).is_err() || out.flush().is_err() {
                std::process::exit(0);
            }
        }
        log_line("COMPLETE\n");
        finish(0);
    }

    let steps = attempt
        .and_then(|n| std::env::var(format!("MOCK_TURN_STEPS_{n}")).ok())
        .or_else(|| std::env::var("MOCK_TURN_STEPS").ok());
    if let Some(steps) = turn_steps(steps) {
        play_turn_and_exit(&steps);
    }

    // Incremental streaming mode: with MOCK_STREAM_DELAY_MS set, emit MOCK_STDOUT
    // one line at a time, flushing and sleeping between lines — so a streaming
    // consumer sees events arrive over time and can short-circuit mid-stream. On
    // the FIRST write that fails (the reader — oneharness — was killed or stopped
    // reading, or oneharness forwarded an event to a consumer that closed the
    // pipe and then killed this child), we exit *without* writing the completion
    // sentinel, which is how a test proves the child was torn down early. When the
    // stream runs to completion, "COMPLETE\n" is appended to MOCK_LOG_FILE.
    if let Ok(delay) = std::env::var("MOCK_STREAM_DELAY_MS") {
        let delay = delay.parse::<u64>().unwrap_or(0);
        let mut out = std::io::stdout();
        for (i, line) in stdout.lines().enumerate() {
            if i > 0 {
                std::thread::sleep(std::time::Duration::from_millis(delay));
            }
            if writeln!(out, "{line}").is_err() || out.flush().is_err() {
                std::process::exit(0); // reader gone — do not signal completion
            }
        }
        log_line("COMPLETE\n");
        finish(0);
    }

    // The answer is the run's last act, so a caller that stops after reading
    // part of it may signal the mock any moment from here (see `finish`).
    hold_term();
    let _ = write!(std::io::stdout(), "{stdout}");
    let _ = std::io::stdout().flush();

    let code = attempt
        .and_then(|n| std::env::var(format!("MOCK_EXIT_{n}")).ok())
        .or_else(|| std::env::var("MOCK_EXIT").ok())
        .map(|text| {
            text.parse::<i32>()
                .expect("MOCK_EXIT[_<attempt>] must be an integer")
        })
        .unwrap_or(0);
    finish(code);
}

/// One step of a MOCK_TURN_STEPS turn.
#[derive(serde::Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
enum TurnStep {
    Say(serde_json::Value),
    Sh(String),
    Snapshots {
        under: std::path::PathBuf,
        reach: usize,
    },
}

/// The steps the file MOCK_TURN_STEPS names holds.
fn turn_steps(path: Option<String>) -> Option<Vec<TurnStep>> {
    let text = std::fs::read(path?).expect("MOCK_TURN_STEPS is readable");
    Some(serde_json::from_slice(&text).expect("MOCK_TURN_STEPS holds an array of steps"))
}

/// Play `steps` in order, handing each line said to `say`.
fn play_turn(steps: &[TurnStep], say: &mut dyn FnMut(&serde_json::Value)) {
    for step in steps {
        match step {
            TurnStep::Say(line) => say(line),
            TurnStep::Sh(script) => {
                let status = std::process::Command::new("sh")
                    .args(["-ec", script])
                    .stdin(std::process::Stdio::null())
                    .stdout(std::process::Stdio::null())
                    .status()
                    .expect("mock harness: run a step's script");
                assert!(status.success(), "mock harness: `{script}` {status}");
            }
            TurnStep::Snapshots { under, reach } => {
                let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
                while snapshots_taken(under) < *reach {
                    assert!(
                        std::time::Instant::now() < deadline,
                        "mock harness: snapshot {reach} was never taken"
                    );
                    std::thread::sleep(std::time::Duration::from_millis(5));
                }
            }
        }
    }
}

/// Play `steps` as a harness's own CLI: every line said goes to stdout.
fn play_turn_and_exit(steps: &[TurnStep]) -> ! {
    let mut out = std::io::stdout();
    play_turn(steps, &mut |line| {
        if writeln!(out, "{line}").is_err() || out.flush().is_err() {
            std::process::exit(0); // reader gone
        }
    });
    finish(0);
}

/// How many snapshots the capture keeping its files under `dir` has taken.
fn snapshots_taken(dir: &std::path::Path) -> usize {
    std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| {
            entry
                .file_name()
                .to_string_lossy()
                .starts_with("oneharness-file-changes-")
        })
        .filter_map(|entry| std::fs::read_to_string(entry.path().join("taken")).ok())
        .map(|taken| taken.lines().count())
        .max()
        .unwrap_or(0)
}

/// Exit with `code` once the run's answer is written, finishing that exit
/// whatever the caller sends meanwhile, as a CLI that handles TERM does.
///
/// A caller that stops reading after an early line ends the tree with TERM,
/// then KILL after a grace — often while this process is already exiting.
/// Taking TERM's default there cuts the exit short: under coverage the exit is
/// where this process writes its profile, and one left truncated fails the
/// whole `llvm-profdata merge`. Ignoring TERM lets the exit finish within the
/// grace; KILL still ends one that outlives it.
fn finish(code: i32) -> ! {
    hold_term();
    if let Some(mark) = std::env::var_os("MOCK_EXIT_MARK") {
        await_term();
        let _ = std::fs::write(mark, "exited\n");
    }
    std::process::exit(code)
}

/// The pipe [`note_term`] writes to when `MOCK_EXIT_MARK` holds the exit open
/// for a TERM, read by [`await_term`]; `-1` until [`hold_term`] opens it.
#[cfg(unix)]
static TERM_READ: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(-1);
#[cfg(unix)]
static TERM_WRITE: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(-1);

/// From here on TERM no longer ends this process ([`finish`] says why). Set
/// only once the mock starts no further child, which would inherit it.
///
/// With `MOCK_EXIT_MARK`, TERM is noted rather than ignored, so the held exit
/// learns of it without a timer: one that waited a fixed time instead would
/// pass or fail on whether the host scheduled it inside the caller's grace.
fn hold_term() {
    #[cfg(unix)]
    {
        use std::sync::atomic::Ordering;
        if std::env::var_os("MOCK_EXIT_MARK").is_none() {
            // SAFETY: installs the ignore disposition for one signal.
            unsafe { libc::signal(libc::SIGTERM, libc::SIG_IGN) };
            return;
        }
        if TERM_READ.load(Ordering::SeqCst) != -1 {
            return;
        }
        let mut fds = [-1; 2];
        // SAFETY: `fds` is a two-element array `pipe` fills on success.
        if unsafe { libc::pipe(fds.as_mut_ptr()) } != 0 {
            refuse(&format!(
                "MOCK_EXIT_MARK could not open its TERM pipe: {}",
                std::io::Error::last_os_error()
            ));
        }
        TERM_WRITE.store(fds[1], Ordering::SeqCst);
        TERM_READ.store(fds[0], Ordering::SeqCst);
        // SAFETY: `note_term` only loads an atomic and calls `write`, both
        // async-signal-safe.
        unsafe {
            let mut action: libc::sigaction = std::mem::zeroed();
            action.sa_sigaction = note_term as extern "C" fn(libc::c_int) as usize;
            action.sa_flags = libc::SA_RESTART;
            libc::sigemptyset(&mut action.sa_mask);
            libc::sigaction(libc::SIGTERM, &action, std::ptr::null_mut());
        }
    }
}

#[cfg(unix)]
extern "C" fn note_term(_: libc::c_int) {
    let fd = TERM_WRITE.load(std::sync::atomic::Ordering::SeqCst);
    // SAFETY: one byte from a live buffer to the pipe `hold_term` opened.
    unsafe { libc::write(fd, b"t".as_ptr().cast(), 1) };
}

/// Block until a TERM has arrived (the caller's teardown), however late the
/// host runs this process. A run nobody stops never ends here on its own; the
/// teardown's KILL, or the caller's timeout, ends it.
fn await_term() {
    #[cfg(unix)]
    {
        let fd = TERM_READ.load(std::sync::atomic::Ordering::SeqCst);
        let mut byte = 0u8;
        // SAFETY: reads one byte into a live local from the pipe's read end;
        // the loop retries a read a signal interrupted.
        while unsafe { libc::read(fd, (&raw mut byte).cast(), 1) } != 1 {
            if std::io::Error::last_os_error().kind() != std::io::ErrorKind::Interrupted {
                break;
            }
        }
    }
}

/// `MOCK_CODEX_*` knobs also answer to a `CODEX_MOCK_*` spelling (the
/// `MOCK_CODEX_` prefix replaced): a shared app-server is launched with a
/// scrubbed environment that keeps `CODEX_*` variables and drops the rest, so a
/// knob a pooled server must see at launch travels under that spelling.
fn mock_var(name: &str) -> Result<String, std::env::VarError> {
    std::env::var(name).or_else(|err| match name.strip_prefix("MOCK_CODEX_") {
        Some(rest) => std::env::var(format!("CODEX_MOCK_{rest}")),
        None => Err(err),
    })
}

// llmlint: ignore-block[contracts_have_one_source_or_a_drift_gate] The mock stands in for real Codex, which the deterministic gate cannot run; the refusals are codex-cli 0.163.0's own (`codex exec resume` has no `--sandbox`, and `exec resume` of a thread with no rollout prints `Error: thread/resume: thread/resume failed: no rollout found for thread id <id> (code -32600)` and exits 1, both observed of codex-cli 0.163.0 itself), and the live `oh_resume_mode_enforce` phases are the drift alarm.
/// Act like `codex exec` over a thread store (MOCK_CODEX_THREADS): a fresh
/// `exec` stores the `thread_id` its scripted stdout announces, and `exec
/// resume <id>` refuses what real Codex refuses — a `--sandbox` flag (exit 2,
/// clap's wording) and a thread with no rollout (exit 1) — before carrying on
/// as the default path does for one it knows.
fn codex_exec_threads(dir: &std::path::Path, argv: &[String]) {
    if argv.first().map(String::as_str) != Some("exec") {
        return;
    }
    let refuse = |code: i32, message: String| -> ! {
        let _ = writeln!(std::io::stderr(), "{message}");
        std::process::exit(code);
    };
    // A thread id names a file in the store, so only an id that is one plain
    // path component is ever joined to it.
    let plain = |id: &str| {
        !id.is_empty()
            && !id.starts_with('.')
            && id
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
    };
    if argv.get(1).map(String::as_str) != Some("resume") {
        let stdout = std::env::var("MOCK_STDOUT").unwrap_or_default();
        for line in stdout.lines() {
            let Ok(value) = serde_json::from_str::<serde_json::Value>(line) else {
                continue;
            };
            if let Some(id) = value["thread_id"].as_str().filter(|id| plain(id)) {
                let _ = std::fs::create_dir_all(dir);
                let _ = std::fs::write(dir.join(id), "");
            }
        }
        return;
    }
    let mut positionals = Vec::new();
    let mut args = argv[2..].iter();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--sandbox" | "-s" => refuse(
                2,
                format!(
                    "error: unexpected argument '{arg}' found\n\nUsage: codex exec resume [OPTIONS] [SESSION_ID] [PROMPT]"
                ),
            ),
            "-c" | "--config" | "-m" | "--model" => {
                args.next();
            }
            flag if flag.starts_with('-') && flag != "-" => {}
            positional => positionals.push(positional),
        }
    }
    let Some(id) = positionals.first() else {
        refuse(2, "error: codex exec resume needs a session id".to_string());
    };
    if !plain(id) || !dir.join(id).is_file() {
        refuse(
            1,
            format!(
                "Error: thread/resume: thread/resume failed: no rollout found for thread id {id} (code -32600)"
            ),
        );
    }
}
// llmlint: ignore-end[contracts_have_one_source_or_a_drift_gate]

/// [`mock_var`] for a presence knob.
/// Append the captured per-call `token_count` events to `thread`'s rollout
/// under `home`'s `sessions`, as Codex records each model call of a turn.
fn append_rollout_calls(home: Option<std::ffi::OsString>, thread: &str) {
    let Some(home) = home.filter(|home| !home.is_empty()) else {
        return;
    };
    let dir = std::path::Path::new(&home).join("sessions");
    let _ = std::fs::create_dir_all(&dir);
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join(format!("rollout-{thread}.jsonl")))
    {
        for line in include_str!("../fixtures/codex-rollout-token-counts.jsonl").lines() {
            let _ = writeln!(file, "{line}");
        }
    }
}

fn mock_var_os(name: &str) -> Option<std::ffi::OsString> {
    std::env::var_os(name).or_else(|| {
        name.strip_prefix("MOCK_CODEX_")
            .and_then(|rest| std::env::var_os(format!("CODEX_MOCK_{rest}")))
    })
}

// llmlint: ignore-block[contracts_have_one_source_or_a_drift_gate] The mock stands in for real Codex, which the deterministic gate cannot run; each behaviour it imitates is one spike-shared-app-server observed of codex-cli 0.159.2 (or this node's own no-turn probes: the unload delay — 60 s by default on 0.159.2, 1800 s on 0.163.0, the `thread_unload_delay_secs` override honoured on both — and the refused resume of a never-turned thread), and the live phases scripts/e2e-control.sh runs against real Codex (pooled-env, pooled-kill, pooled-reuse) are the drift alarm that fails when the two part.
/// Act like `codex app-server --listen unix://PATH`: the shared,
/// multi-client app-server a pooled dispatch's turn runs on, imitating real
/// Codex as `spike-shared-app-server-report` observed it. Unix only, like the
/// controlled-run journeys that drive it.
///
/// What it imitates:
/// - a WebSocket endpoint on the socket; a path too long for `sun_path` bound
///   as a short target in Codex's rendezvous directory with a symlink left
///   at the path; a second server on a live path exits 1;
/// - per-thread settings, and commands run under the thread's
///   `shell_environment_policy` (`set` over the server's own environment, minus
///   `exclude`) in their own process group, outliving `turn/interrupt`;
/// - `thread/status/changed` broadcast to every connection;
/// - a finished thread kept loaded until its last subscriber sends
///   `thread/unsubscribe`, then unloaded with `thread/closed` once
///   `thread_unload_delay_secs` has passed with no subscriber back (a
///   `-c thread_unload_delay_secs=N` launch argument, else
///   CODEX_MOCK_UNLOAD_DELAY_SECS, else 0: at once);
/// - no answer to an interrupt naming a turn that already ended.
///
/// Its per-thread knobs are the dispatch's own `MOCK_*` variables, read off
/// the thread's `shell_environment_policy.set`; its server-wide knobs are
/// `CODEX_MOCK_*` variables of its own environment:
///
///   CODEX_MOCK_DIR        records: `server-<pid>.json` (pid, argv, env),
///                         `conn-<pid>-<n>.jsonl` (every frame in and out per
///                         connection) and `state-<pid>.json` (loaded threads,
///                         turns with their effective context, commands,
///                         approvals, interrupts, catalog fetches).
///   CODEX_MOCK_SHIM       act like Codex's Node launcher: run the server as a
///                         child and wait for it (a SIGKILLed launcher leaves the
///                         child serving).
///   CODEX_MOCK_HELPER     the server starts a long-lived helper child.
///   CODEX_MOCK_BROADCAST  send every thread's frames to every connection.
///   CODEX_MOCK_IGNORE_UNSUBSCRIBE  answer `thread/unsubscribe` but keep the
///                         thread loaded.
///   CODEX_MOCK_UNLOAD_DELAY_SECS  the `thread_unload_delay_secs` default of
///                         the Codex imitated (1800 for codex-cli 0.163.0),
///                         which a `-c` launch argument overrides.
///   CODEX_MOCK_SERVER_BYTES  allocate and touch this many bytes for the
///                         server's life, its own resident footprint.
///   CODEX_MOCK_STARTUP_UNTIL  the server's initialization — committing that
///                         footprint, on a loaded host — lasts until this path
///                         exists.
///   CODEX_MOCK_LISTEN_BEFORE_READY  bind before initializing, as this double
///                         once did: a connection made meanwhile waits on its
///                         WebSocket upgrade until initialization ends.
///   CODEX_MOCK_THREAD_BYTES  allocate and touch this many bytes per loaded
///                         thread, freed when it unloads.
///   CODEX_MOCK_FAULT      `leak-env` runs every command under the first opened
///                         thread's environment (its own dispatch marker
///                         aside); `rollout-env` writes thread
///                         environments into rollout files; `escape-marker`
///                         drops the dispatch marker from commands;
///                         `late-listener` (with CODEX_MOCK_SHIM) has the serving
///                         child drop the server marker and, once its launcher
///                         is gone, keep its listener open for 3 s accepting
///                         nothing, as an exiting server's socket outlives the
///                         environment a marker scan reads; `loaded-cycle`
///                         answers every `thread/loaded/list` page with the
///                         first page's cursor as the next; `loaded-endless`
///                         names a fresh cursor on every page; `refuse-thread-start`
///                         refuses `thread/start`; `early-frames` sends the
///                         new thread's (CODEX_MOCK_EARLY_FRAMES of them, 1 by
///                         default) and another thread's notice before
///                         `thread/start`'s reply; `refuse-shell` / `fail-shell`
///                         refuse a shell turn or end it failed;
///                         `silent-shell` / `shell-no-completion` /
///                         `shell-hangup` leave a shell command unanswered,
///                         answer it with no completion, or drop the
///                         connection under it; `thread-start-no-thread` /
///                         `thread-start-bad-id` answer `thread/start` with no
///                         thread or an empty id; `unsubscribe-odd-status`
///                         answers `thread/unsubscribe` with status `pending`;
///                         `malformed-thread-frames` sends agent messages whose
///                         thread field is no id during a turn;
///                         `ping-pong` pings each connection and handles
///                         nothing on it until it answers with a pong;
///                         `shell-completes-first` ends a shell turn before
///                         replying to the request that ran it;
///                         `refuse-loaded` / `loaded-bad-id` /
///                         `loaded-cursor-number` refuse `thread/loaded/list` or
///                         answer it with a non-string id or cursor;
///                         `no-usage-replay` resumes a thread without
///                         replaying its token totals;
///                         `refuse-initialize` refuses
///                         `initialize`; `never-listen` stays alive and never
///                         binds; `exit-at-start` writes 200 lines of
///                         start-up chatter and then why it cannot start to
///                         stderr, and exits 7 before binding;
///                         `exit-silently` exits 3 before binding having
///                         written nothing; `exit-blank` exits 5 having
///                         written only whitespace; `exit-non-utf8` exits 9
///                         having written more than 2 KiB that is not UTF-8,
///                         whose last 2 KiB start inside a character;
///                         `exit-first-thread` (Linux) ends its first thread
///                         before binding, reading as stopped while a second
///                         thread holds the process uncollectable, then exits
///                         11 (`CODEX_MOCK_HOLD_UNTIL`, `CODEX_MOCK_RELEASE_ON`);
///                         `stall-upgrade`
///                         reads a connection's upgrade request and never
///                         answers it; `inheritable-connections` hands every
///                         command the server's end of the connection that
///                         started its turn (as its stdin), as Darwin leaves a
///                         command started while another thread was accepting
///                         a connection holding that one — its `accept` cannot
///                         set close-on-exec atomically.
///   CODEX_MOCK_EXIT_FIRST  a path: the first launch creates it and exits before
///                         listening.
///   CODEX_MOCK_RELEASE_ON  under `exit-first-thread`, a path: the second
///                         thread holds the process until it exists, then
///                         removes it.
///   CODEX_MOCK_HOLD_UNTIL  under `exit-first-thread`, a path: the second
///                         thread holds the process until it exists.
///   CODEX_MOCK_LOADED_PAGE  answer `thread/loaded/list` in pages of this many.
///   CODEX_MOCK_OPEN_DELAYS_MS  comma-separated: the n-th `thread/start` is
///                         answered after the n-th delay.
///   CODEX_MOCK_STEP_DELAYS  hold steps of a turn's start ([`hold_step`]).
///   CODEX_MOCK_SERVER_VERSION  the release `initialize` names; one of 0.150 or
///                         older refuses `excludeTurns`, as that Codex does.
///   CODEX_MOCK_STARTUP_FETCH  `PORT BYTES`: download that many bytes from the
///                         network tests' loopback server once at startup.
///
/// Per-thread knobs: MOCK_CODEX_APP_SERVER_LOG (raw frames this connection
/// sent), MOCK_CODEX_COMPLETE_TURN, MOCK_CODEX_ROLLOUT_CALLS (a completed turn
/// first records the captured per-call `token_count` events in its thread's
/// rollout), MOCK_CODEX_HOLD_UNTIL (end the turn once
/// this file exists, so a test holds two turns live at once),
/// MOCK_CODEX_HOLD_OPEN_UNTIL (answer `thread/start` once this file exists),
/// MOCK_CODEX_TICK_MS (with MOCK_CODEX_HOLD_UNTIL, an agent message this often
/// while the held turn is live),
/// MOCK_CODEX_SHUT_READ_ON_APPROVAL (stop reading the connection as its
/// approval request goes out), MOCK_CODEX_SHUT_READ_DISCARDS (with it, the
/// shut read side discards what the client writes, as Darwin's does, instead
/// of refusing it, as Linux's does),
/// MOCK_CODEX_UNSUBSCRIBE_DELAY_MS, MOCK_CODEX_UNSUBSCRIBE_REFUSE (answer
/// `thread/unsubscribe` with an error), MOCK_CODEX_ECHO_PROMPT,
/// MOCK_STDOUT (unless MOCK_CODEX_HOLD_UNTIL holds it, the turn answers the
/// text oneharness extracts from it as Codex's stdout — else it verbatim — and
/// ends on its own, as the same MOCK_STDOUT answers a turn off the pool; token
/// usage it carries is reported on `thread/tokenUsage/updated` as the thread's
/// running total, and replayed to a connection that resumes the thread),
/// MOCK_CODEX_OVERLOAD_ATTEMPTS with MOCK_ATTEMPT_FILE (the first N turns,
/// counted in that file, fail as an overload), MOCK_CODEX_EXIT_AFTER_OVERLOAD
/// (with them, the whole server exits, unanswered, when asked to release a
/// thread whose turn was overloaded — after its client has read the turn's
/// end, so the server is gone between that turn and its retry),
/// MOCK_CODEX_UNLISTEN_AFTER_OVERLOAD (instead, the server stops accepting
/// connections there and keeps running until the leases held on it then are
/// released, so the retry's reconnection is refused by a running server),
/// MOCK_CODEX_TOOL_EVENTS, MOCK_TURN_STEPS, MOCK_CODEX_MODEL, MOCK_CODEX_RUN_COMMAND (a `sh -c`
/// command each turn runs), MOCK_CODEX_REQUEST_APPROVAL (ask for approval of
/// that command first), MOCK_CODEX_INTERRUPT_SILENT (never answer
/// `turn/interrupt`), MOCK_CODEX_INTERRUPT_THREAD_NOT_FOUND (answer it with
/// `thread not found`), MOCK_INTERRUPT_GATE (accept `turn/interrupt` at once
/// but end the turn only once this file exists), MOCK_CODEX_DIE_ON_INTERRUPT
/// (accept it and exit the whole server before the turn ends),
/// MOCK_CODEX_REFUSE_SECOND_TURN (refuse every `turn/start` on the thread
/// after its first).
#[cfg(unix)]
mod listen_server {
    use std::collections::{BTreeMap, BTreeSet, HashMap};
    use std::io::{BufRead, Read, Write};
    use std::os::unix::net::{UnixListener, UnixStream};
    use std::path::{Path, PathBuf};
    use std::sync::{Arc, Mutex};

    use serde_json::{json, Value};

    type Shared = Arc<Mutex<Server>>;

    struct Conn {
        /// The connection's stream, for what is done to the connection
        /// itself — shutting it, handing a command its end. Frames go through
        /// [`Conn::outbox`], never a write here.
        writer: Arc<Mutex<UnixStream>>,
        /// The frames queued for the connection's own writer thread
        /// ([`deliver`]), which writes them outside the server's lock.
        outbox: std::sync::mpsc::Sender<Vec<u8>>,
        record: Option<std::fs::File>,
        /// The dispatch's own raw frame log, once its thread names one, and
        /// the frames received before it did.
        log: Option<std::fs::File>,
        unlogged: Vec<String>,
        /// Its reads were stopped (MOCK_CODEX_SHUT_READ_ON_APPROVAL).
        read_shut: bool,
    }

    #[derive(Clone, Default)]
    struct Settings {
        cwd: String,
        model: Option<String>,
        approval: Option<String>,
        sandbox: Option<String>,
        set: BTreeMap<String, String>,
        exclude: Vec<String>,
    }

    struct Thread {
        settings: Settings,
        subscribers: BTreeSet<u64>,
        active_turn: Option<String>,
        turns: u64,
        commands_running: usize,
        memory: Vec<u8>,
        approval_pending: Option<u64>,
        /// Bumped on every subscription, so an unload timer armed before it
        /// stands down.
        subscribed: u64,
    }

    impl Thread {
        fn knob(&self, name: &str) -> Option<&str> {
            self.settings.set.get(name).map(String::as_str)
        }
    }

    struct Server {
        pid: u32,
        dir: Option<PathBuf>,
        /// The socket this server listens on.
        socket: PathBuf,
        broadcast: bool,
        ignore_unsubscribe: bool,
        /// How long a thread with no subscriber stays loaded.
        unload_delay: std::time::Duration,
        thread_bytes: usize,
        fault: String,
        conns: HashMap<u64, Conn>,
        next_conn: u64,
        threads: HashMap<String, Thread>,
        known: HashMap<String, Settings>,
        /// Each thread's cumulative token totals and the turn that last moved
        /// them — kept past an unload, as Codex's rollout keeps them, so a
        /// resume replays them.
        token_usage: HashMap<String, ([u64; 3], String)>,
        next_thread: u64,
        next_request: u64,
        first_opened: Option<String>,
        turns: Vec<Value>,
        commands: Vec<Value>,
        approvals: Vec<Value>,
        interrupts: Vec<Value>,
        releases: Vec<Value>,
        /// Every `thread/unsubscribe` as it arrives, before anything holds its
        /// answer: a dispatch sends it only once its own turn is over, so a
        /// reader waiting on it waits on the dispatch rather than the server.
        unsubscribing: Vec<Value>,
        /// The server's own resident memory after each thread it opened.
        open_rss: Vec<u64>,
    }

    /// This process's resident memory, in bytes, as /proc says.
    fn own_rss() -> u64 {
        std::fs::read_to_string("/proc/self/status")
            .ok()
            .and_then(|status| {
                status
                    .lines()
                    .find_map(|line| line.strip_prefix("VmRSS:"))
                    .and_then(|kb| kb.trim().trim_end_matches("kB").trim().parse::<u64>().ok())
            })
            .map_or(0, |kb| kb * 1024)
    }

    /// CODEX_MOCK_FAULT=exit-first-thread: say why on stderr and end the
    /// first thread before binding, while a second thread keeps the process
    /// until its release, then exits 11. It is released once the
    /// `CODEX_MOCK_HOLD_UNTIL` path exists, or once the `CODEX_MOCK_RELEASE_ON`
    /// path does — which it removes, so the next launch is held afresh — and
    /// after two minutes regardless.
    ///
    /// Linux shows a process whose first thread has ended as a zombie, but no
    /// wait collects it while another thread runs — the order macOS shows
    /// every exiting process in, a server read as stopped before its parent
    /// can collect it, held here until the journey's release.
    #[cfg(target_os = "linux")]
    fn exit_first_thread() -> ! {
        let until = std::env::var_os("CODEX_MOCK_HOLD_UNTIL").map(PathBuf::from);
        let release = std::env::var_os("CODEX_MOCK_RELEASE_ON").map(PathBuf::from);
        eprintln!("Error: mock codex: its first thread is gone");
        std::thread::spawn(move || {
            let started = std::time::Instant::now();
            while started.elapsed() < std::time::Duration::from_secs(120) {
                if until.as_ref().is_some_and(|path| path.exists()) {
                    break;
                }
                if let Some(path) = release.as_ref().filter(|path| path.exists()) {
                    let _ = std::fs::remove_file(path);
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            std::process::exit(11);
        });
        // SAFETY: `SYS_exit` ends only the calling thread, which owns nothing
        // the thread spawned above reads.
        unsafe { libc::syscall(libc::SYS_exit, 0) };
        unreachable!("SYS_exit returned");
    }

    #[cfg(not(target_os = "linux"))]
    fn exit_first_thread() -> ! {
        super::refuse("CODEX_MOCK_FAULT=exit-first-thread needs Linux's thread-group exit")
    }

    /// The birth identity of `pid`, as the pool reads one, recorded beside
    /// every pid this server writes down so a teardown signals that pid only
    /// while it is still this incarnation; `null` where none can be read,
    /// which such a teardown never signals.
    fn birth_identity(pid: u32) -> Value {
        // llmlint: ignore[shared_internals_are_a_project_not_a_reach_in] This file is library code of the oneharness binary crate (src/lib.rs includes it by path), which already depends on oneharness-core by Cargo and graph edge, so nothing it uses here can change unseen; mock-responder cannot restate that edge itself — tools/workspace/boundaries.json lets a type:lib depend only on type:contract — and the mock already read oneharness_core::domain::history this way before this change.
        use oneharness_core::io::server_pool::{process_identity, Pid};
        Pid::new(pid)
            .ok()
            .and_then(process_identity)
            .map_or(Value::Null, |identity| json!(identity))
    }

    pub fn run(argv: &[String]) -> ! {
        if std::env::var_os("CODEX_MOCK_SHIM").is_some()
            && std::env::var_os("ONEHARNESS_MOCK_SHIM_CHILD").is_none()
        {
            run_shim(argv);
        }
        let path = argv
            .windows(2)
            .find(|pair| pair[0] == "--listen")
            .and_then(|pair| pair[1].strip_prefix("unix://"))
            .map(PathBuf::from)
            .unwrap_or_else(|| super::refuse("--listen must name a unix:// path"));
        // CODEX_MOCK_EXIT_FIRST: the first launch to find this file absent
        // creates it and exits before listening, as a server that dies at
        // start does; every later launch serves.
        if let Ok(first) = std::env::var("CODEX_MOCK_EXIT_FIRST") {
            if std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&first)
                .is_ok()
            {
                std::process::exit(1);
            }
        }
        // CODEX_MOCK_FAULT=exit-at-start: say why on stderr and exit before
        // binding, as a Codex server refusing its launch does.
        if std::env::var("CODEX_MOCK_FAULT").as_deref() == Ok("exit-at-start") {
            for step in 0..200 {
                eprintln!("mock codex: warming up {step:03}");
            }
            eprintln!("Error: mock codex refuses to listen on {}", path.display());
            std::process::exit(7);
        }
        // CODEX_MOCK_FAULT=exit-silently: exit before binding, saying nothing.
        if std::env::var("CODEX_MOCK_FAULT").as_deref() == Ok("exit-silently") {
            std::process::exit(3);
        }
        // CODEX_MOCK_FAULT=exit-blank: exit before binding, having written
        // only whitespace.
        if std::env::var("CODEX_MOCK_FAULT").as_deref() == Ok("exit-blank") {
            let _ = std::io::stderr().write_all(b"  \n\t\n   \n");
            std::process::exit(5);
        }
        // CODEX_MOCK_FAULT=exit-non-utf8: exit before binding, having written a
        // stray byte, 1500 two-byte characters and a 35-byte last line holding
        // another stray byte — so the last 2 KiB begin on a character's second
        // byte.
        if std::env::var("CODEX_MOCK_FAULT").as_deref() == Ok("exit-non-utf8") {
            let mut said = vec![0xff];
            said.extend("\u{e9}".repeat(1500).into_bytes());
            said.extend(b"Error: mock codex: bad byte \xff here\n");
            let _ = std::io::stderr().write_all(&said);
            std::process::exit(9);
        }
        // CODEX_MOCK_FAULT=exit-first-thread: exit before binding the way a
        // server reads as stopped before it can be collected.
        if std::env::var("CODEX_MOCK_FAULT").as_deref() == Ok("exit-first-thread") {
            exit_first_thread();
        }
        // CODEX_MOCK_FAULT=never-listen: stay alive, marked, and never bind.
        if std::env::var("CODEX_MOCK_FAULT").as_deref() == Ok("never-listen") {
            loop {
                std::thread::sleep(std::time::Duration::from_secs(1));
            }
        }
        // The server initializes before it listens, so a connection it
        // accepts is one it can serve at once. Listening first left every
        // client that connected during startup waiting on its WebSocket
        // upgrade, past the handshake's deadline whenever startup was slow;
        // CODEX_MOCK_LISTEN_BEFORE_READY keeps that ordering, to stage it.
        let early = std::env::var_os("CODEX_MOCK_LISTEN_BEFORE_READY")
            .is_some()
            .then(|| bind(&path));
        //
        // CODEX_MOCK_SERVER_BYTES: a resident footprint of the server's own,
        // touched and held for its life, as a real server has one.
        let _footprint: Vec<u8> = vec![
            1u8;
            std::env::var("CODEX_MOCK_SERVER_BYTES")
                .map_or(0, |n| whole("CODEX_MOCK_SERVER_BYTES", &n))
        ];
        // CODEX_MOCK_STARTUP_UNTIL: initialization — committing that footprint,
        // on a loaded host — lasts until this path exists, so a journey ends it
        // on something it has observed rather than after a guessed time.
        if let Some(gate) = std::env::var_os("CODEX_MOCK_STARTUP_UNTIL") {
            let gate = std::path::PathBuf::from(gate);
            while !gate.exists() {
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
        }
        super::hold_step("listen");
        let listener = early.unwrap_or_else(|| bind(&path));
        // Started once listening: a launch refused here — its socket already
        // in use — must leave no helper behind.
        if std::env::var_os("CODEX_MOCK_HELPER").is_some() {
            if let Ok(exe) = std::env::current_exe() {
                let helper = std::process::Command::new(exe)
                    .env("ONEHARNESS_MOCK_APP_SERVER_HELPER", "1")
                    .stdin(std::process::Stdio::null())
                    .spawn();
                if let Ok(mut helper) = helper {
                    std::thread::spawn(move || {
                        let _ = helper.wait();
                    });
                }
            }
        }
        if let Ok(url) = std::env::var("CODEX_MOCK_STARTUP_FETCH") {
            startup_fetch(&url);
        }
        let dir = std::env::var_os("CODEX_MOCK_DIR").map(PathBuf::from);
        let pid = std::process::id();
        if let Some(dir) = &dir {
            let _ = std::fs::create_dir_all(dir);
        }
        let server: Shared = Arc::new(Mutex::new(Server {
            pid,
            dir: dir.clone(),
            socket: path.clone(),
            broadcast: std::env::var_os("CODEX_MOCK_BROADCAST").is_some(),
            ignore_unsubscribe: std::env::var_os("CODEX_MOCK_IGNORE_UNSUBSCRIBE").is_some(),
            unload_delay: unload_delay(argv),
            thread_bytes: std::env::var("CODEX_MOCK_THREAD_BYTES")
                .map_or(0, |n| whole("CODEX_MOCK_THREAD_BYTES", &n)),
            fault: std::env::var("CODEX_MOCK_FAULT").unwrap_or_default(),
            conns: HashMap::new(),
            next_conn: 1,
            threads: HashMap::new(),
            known: HashMap::new(),
            token_usage: HashMap::new(),
            next_thread: 1,
            next_request: 1 << 50,
            first_opened: None,
            turns: Vec::new(),
            commands: Vec::new(),
            approvals: Vec::new(),
            interrupts: Vec::new(),
            releases: Vec::new(),
            unsubscribing: Vec::new(),
            open_rss: Vec::new(),
        }));
        lock(&server).save();
        // The server's record after its first state: a reader that finds the
        // server always finds its state too.
        if let Some(dir) = &dir {
            let env: BTreeMap<String, String> = std::env::vars().collect();
            let _ = std::fs::write(
                dir.join(format!("server-{pid}.json")),
                json!({"pid": pid, "identity": birth_identity(pid), "argv": argv, "env": env})
                    .to_string(),
            );
        }
        let orphaned = late_listener();
        let mut held = Vec::new();
        for stream in listener.incoming() {
            let Ok(stream) = stream else { continue };
            if orphaned.load(std::sync::atomic::Ordering::SeqCst) {
                held.push(stream);
                continue;
            }
            let server = Arc::clone(&server);
            std::thread::spawn(move || serve(&server, stream));
        }
        std::process::exit(0);
    }

    /// The knob `name`'s whole-number value `raw`; anything else is a fixture
    /// error, refused rather than read as some default.
    /// The `thread_unload_delay_secs` this launch serves with: its last
    /// `-c thread_unload_delay_secs=N`, else CODEX_MOCK_UNLOAD_DELAY_SECS,
    /// else none.
    fn unload_delay(argv: &[String]) -> std::time::Duration {
        let set = argv
            .windows(2)
            .filter(|pair| pair[0] == "-c")
            .filter_map(|pair| pair[1].strip_prefix("thread_unload_delay_secs="))
            .next_back()
            .map(|n| whole("thread_unload_delay_secs", n));
        let secs = set.unwrap_or_else(|| {
            std::env::var("CODEX_MOCK_UNLOAD_DELAY_SECS")
                .map_or(0, |n| whole("CODEX_MOCK_UNLOAD_DELAY_SECS", &n))
        });
        std::time::Duration::from_secs(secs)
    }

    fn whole<T: std::str::FromStr>(name: &str, raw: &str) -> T {
        raw.trim().parse().unwrap_or_else(|_| {
            super::refuse(&format!("{name} must be a whole number, got `{raw}`"))
        })
    }

    fn lock(server: &Shared) -> std::sync::MutexGuard<'_, Server> {
        server
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// CODEX_MOCK_FAULT=late-listener, in the launcher's serving child: a flag
    /// raised once the launcher is gone, after which the process exits 3 s
    /// later; until then its listener stays open and accepts into nothing.
    fn late_listener() -> Arc<std::sync::atomic::AtomicBool> {
        let orphaned = Arc::new(std::sync::atomic::AtomicBool::new(false));
        if std::env::var_os("ONEHARNESS_MOCK_SHIM_CHILD").is_none()
            || std::env::var("CODEX_MOCK_FAULT").as_deref() != Ok("late-listener")
        {
            return orphaned;
        }
        let launcher = std::os::unix::process::parent_id();
        let flag = Arc::clone(&orphaned);
        std::thread::spawn(move || loop {
            if std::os::unix::process::parent_id() != launcher {
                flag.store(true, std::sync::atomic::Ordering::SeqCst);
                std::thread::sleep(std::time::Duration::from_secs(3));
                std::process::exit(0);
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        });
        orphaned
    }

    /// The launcher: the server as a child, waited on. Nothing forwards a
    /// SIGKILL, so a killed launcher leaves the child serving.
    fn run_shim(argv: &[String]) -> ! {
        let exe = std::env::current_exe().unwrap_or_else(|_| super::refuse("no executable"));
        let mut child = std::process::Command::new(exe);
        child.args(argv).env("ONEHARNESS_MOCK_SHIM_CHILD", "1");
        if std::env::var("CODEX_MOCK_FAULT").as_deref() == Ok("late-listener") {
            // llmlint: ignore[shared_internals_are_a_project_not_a_reach_in] This file is library code of the oneharness binary crate (src/lib.rs includes it by path), which already depends on oneharness-core by Cargo and graph edge, so nothing it uses here can change unseen; mock-responder cannot restate that edge itself — tools/workspace/boundaries.json lets a type:lib depend only on type:contract — and the mock already read oneharness_core::domain::history this way before this change.
            child.env_remove(oneharness_core::domain::app_server::SERVER_MARKER_VAR);
        }
        let status = child.status();
        std::process::exit(status.ok().and_then(|s| s.code()).unwrap_or(1));
    }

    /// Bind the socket the way Codex does: a path too long for `sun_path` gets
    /// a short target in Codex's rendezvous directory (`codex_daemon_dir`;
    /// CODEX_MOCK_DAEMON_DIR instead, when set) and a symlink at the path. That
    /// directory is created private, and one Codex would not accept is refused
    /// at start, as Codex refuses it. A path a live server answers on
    /// is refused; a stale one replaced.
    fn bind(path: &Path) -> UnixListener {
        if UnixStream::connect(super::dial_target(path)).is_ok() {
            let _ = writeln!(
                std::io::stderr(),
                "app-server control socket is already in use"
            );
            std::process::exit(1);
        }
        let too_long = path.as_os_str().len() >= 100;
        let target = if too_long {
            use std::os::unix::fs::MetadataExt;
            let uid = std::fs::metadata(path.parent().unwrap_or(Path::new("/")))
                .map(|meta| meta.uid())
                .unwrap_or(0);
            let dir = std::env::var_os("CODEX_MOCK_DAEMON_DIR")
                .map(PathBuf::from)
                .unwrap_or_else(|| {
                    // llmlint: ignore[shared_internals_are_a_project_not_a_reach_in] This file is library code of the oneharness binary crate (src/lib.rs includes it by path), which already depends on oneharness-core by Cargo and graph edge, so nothing it uses here can change unseen; mock-responder cannot restate that edge itself — tools/workspace/boundaries.json lets a type:lib depend only on type:contract — and reading Codex's rendezvous from its one source is what keeps this model from drifting from the launch that prepares it.
                    oneharness_core::domain::app_server::codex_daemon_dir(Path::new("/tmp"), uid)
                });
            daemon_dir(&dir, uid);
            let digest = path
                .as_os_str()
                .as_encoded_bytes()
                .iter()
                .fold(0xcbf2_9ce4_8422_2325u64, |hash, byte| {
                    (hash ^ u64::from(*byte)).wrapping_mul(0x1000_0000_01b3)
                });
            dir.join(format!("{digest:016x}"))
        } else {
            path.to_path_buf()
        };
        let _ = std::fs::remove_file(&target);
        if too_long {
            let _ = std::fs::remove_file(path);
        }
        let listener = UnixListener::bind(&target).unwrap_or_else(|err| {
            super::refuse(&format!("cannot bind {}: {err}", target.display()))
        });
        if too_long {
            if let Err(err) = std::os::unix::fs::symlink(&target, path) {
                super::refuse(&format!("cannot link {}: {err}", path.display()));
            }
        }
        listener
    }

    /// Codex's socket rendezvous directory: created at the one mode Codex
    /// accepts when absent, and refused — Codex's own message, exit 1 — when it
    /// is not a directory owned by `uid` (the user whose socket this is) at
    /// exactly that mode.
    fn daemon_dir(dir: &Path, uid: u32) {
        // llmlint: ignore[shared_internals_are_a_project_not_a_reach_in] This file is library code of the oneharness binary crate (src/lib.rs includes it by path), which already depends on oneharness-core by Cargo and graph edge, so nothing it uses here can change unseen; mock-responder cannot restate that edge itself — tools/workspace/boundaries.json lets a type:lib depend only on type:contract — and reading Codex's rendezvous from its one source is what keeps this model from drifting from the launch that prepares it.
        use oneharness_core::domain::app_server::CODEX_DAEMON_DIR_MODE as MODE;
        use std::os::unix::fs::{DirBuilderExt, MetadataExt};
        let _ = std::fs::DirBuilder::new().mode(MODE).create(dir);
        let usable = std::fs::symlink_metadata(dir)
            .is_ok_and(|meta| meta.is_dir() && meta.uid() == uid && meta.mode() & 0o777 == MODE);
        if !usable {
            eprintln!(
                "Error: app-server socket directory must be a user-owned directory with mode 0700"
            );
            std::process::exit(1);
        }
    }

    /// Download `BYTES` generated bytes from the network tests' loopback
    /// server on `PORT` (`GET <BYTES>`), as a server's startup fetch: reached
    /// at the default route's gateway, which inside the recorder's namespace
    /// stands for the host's loopback, else at 127.0.0.1.
    fn startup_fetch(spec: &str) {
        let mut words = spec.split_whitespace();
        let (Some(port), Some(bytes)) = (words.next(), words.next()) else {
            super::refuse("CODEX_MOCK_STARTUP_FETCH must be `PORT BYTES`");
        };
        let host = std::fs::read_to_string("/proc/net/route")
            .ok()
            .and_then(|routes| {
                routes.lines().skip(1).find_map(|line| {
                    let fields: Vec<&str> = line.split_whitespace().collect();
                    (fields.get(1) == Some(&"00000000"))
                        .then(|| u32::from_str_radix(fields.get(2)?, 16).ok())
                        .flatten()
                })
            })
            .map_or_else(
                || "127.0.0.1".to_string(),
                |gateway| std::net::Ipv4Addr::from(gateway.to_le_bytes()).to_string(),
            );
        let Ok(mut stream) = std::net::TcpStream::connect(format!("{host}:{port}")) else {
            super::refuse(&format!(
                "CODEX_MOCK_STARTUP_FETCH could not reach {host}:{port}"
            ));
        };
        let _ = writeln!(stream, "GET {bytes}");
        let mut sink = Vec::new();
        let _ = stream.read_to_end(&mut sink);
    }

    impl Server {
        fn save(&self) {
            let Some(dir) = &self.dir else { return };
            let threads: BTreeMap<&String, Value> = self
                .threads
                .iter()
                .map(|(id, thread)| {
                    (
                        id,
                        json!({
                            "subscribers": thread.subscribers,
                            "active_turn": thread.active_turn,
                            "memory_bytes": thread.memory.len(),
                            "commands_running": thread.commands_running,
                        }),
                    )
                })
                .collect();
            let state = json!({
                "pid": self.pid,
                "connections": self.conns.keys().collect::<Vec<_>>(),
                "loaded": threads,
                "known": self.known.keys().collect::<Vec<_>>(),
                "turns": self.turns,
                "commands": self.commands,
                "approvals": self.approvals,
                "interrupts": self.interrupts,
                "releases": self.releases,
                "unsubscribing": self.unsubscribing,
                "open_rss": self.open_rss,
            });
            let tmp = dir.join(format!("state-{}.json.tmp", self.pid));
            if std::fs::write(&tmp, state.to_string()).is_ok() {
                let _ = std::fs::rename(tmp, dir.join(format!("state-{}.json", self.pid)));
            }
        }

        fn record(&mut self, conn: u64, direction: &str, frame: &Value) {
            if let Some(file) = self.conns.get_mut(&conn).and_then(|c| c.record.as_mut()) {
                let _ = writeln!(file, "{}", json!({direction: frame}));
            }
        }

        /// Queue `frame` for `conn`. Never a write under the server's lock: a
        /// client that stops reading would otherwise stop every connection.
        fn send(&mut self, conn: u64, frame: &Value) {
            self.record(conn, "out", frame);
            if let Some(c) = self.conns.get(&conn) {
                let _ = c.outbox.send(encode_frame(frame.to_string().as_bytes()));
            }
        }

        /// Send a thread's frame to its subscribers, or to every connection
        /// when broadcasting.
        fn emit(&mut self, thread: &str, frame: &Value) {
            let targets: Vec<u64> = if self.broadcast {
                self.conns.keys().copied().collect()
            } else {
                self.threads
                    .get(thread)
                    .map(|t| t.subscribers.iter().copied().collect())
                    .unwrap_or_default()
            };
            for conn in targets {
                self.send(conn, frame);
            }
        }

        /// `thread/status/changed`, which real Codex sends every connection.
        fn status(&mut self, thread: &str, status: &str) {
            let frame = json!({"jsonrpc": "2.0", "method": "thread/status/changed",
                "params": {"threadId": thread, "status": {"type": status}}});
            let conns: Vec<u64> = self.conns.keys().copied().collect();
            for conn in conns {
                self.send(conn, &frame);
            }
        }

        fn complete_turn(&mut self, thread_id: &str, status: &str) {
            let Some(thread) = self.threads.get_mut(thread_id) else {
                return;
            };
            let Some(turn) = thread.active_turn.take() else {
                return;
            };
            if status == "completed" && thread.knob("MOCK_CODEX_ROLLOUT_CALLS").is_some() {
                super::append_rollout_calls(std::env::var_os("CODEX_HOME"), thread_id);
            }
            if let Some(record) = self
                .turns
                .iter_mut()
                .rev()
                .find(|t| t["turn"] == json!(turn))
            {
                record["status"] = json!(status);
            }
            self.emit(
                thread_id,
                &json!({"jsonrpc": "2.0", "method": "turn/completed",
                    "params": {"threadId": thread_id, "turn": {"id": turn, "status": status}}}),
            );
            self.status(thread_id, "idle");
            self.save();
        }

        /// End the thread's turn once nothing holds it: no command running, no
        /// approval waiting, and either MOCK_CODEX_COMPLETE_TURN, the file
        /// MOCK_CODEX_HOLD_UNTIL names present, or MOCK_STDOUT with no
        /// MOCK_CODEX_HOLD_UNTIL.
        fn maybe_complete(&mut self, thread_id: &str) {
            let Some(thread) = self.threads.get(thread_id) else {
                return;
            };
            let hold = thread.knob("MOCK_CODEX_HOLD_UNTIL");
            let released = thread.knob("MOCK_CODEX_COMPLETE_TURN").is_some()
                || hold.is_some_and(|path| Path::new(path).exists())
                || (hold.is_none() && thread.knob("MOCK_STDOUT").is_some());
            if thread.active_turn.is_some()
                && thread.commands_running == 0
                && thread.approval_pending.is_none()
                && released
            {
                self.complete_turn(thread_id, "completed");
            }
        }

        fn rollout(&self, thread: &str, line: &Value) {
            let Ok(home) = std::env::var("CODEX_HOME") else {
                return;
            };
            let dir = Path::new(&home).join("sessions");
            let _ = std::fs::create_dir_all(&dir);
            if let Ok(mut file) = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(dir.join(format!("rollout-{thread}.jsonl")))
            {
                let _ = writeln!(file, "{line}");
            }
        }
    }

    /// How long one write to a connection may wait for its client to read.
    /// Past it the client is not reading, as no dispatch stops doing mid-turn,
    /// and the connection is ended rather than left to hold its writer.
    const WRITE_BOUND: std::time::Duration = std::time::Duration::from_secs(10);

    /// A connection's writer thread: every frame queued for it, in order,
    /// each write bounded by [`WRITE_BOUND`]. A write past the bound ends the
    /// connection — its client reads the end of what was sent — and whatever
    /// is queued after it is dropped.
    fn deliver(mut stream: UnixStream, queued: std::sync::mpsc::Receiver<Vec<u8>>) {
        if stream.set_write_timeout(Some(WRITE_BOUND)).is_err() {
            let _ = stream.shutdown(std::net::Shutdown::Both);
            return;
        }
        for frame in queued {
            if stream.write_all(&frame).is_err() {
                let _ = stream.shutdown(std::net::Shutdown::Both);
                return;
            }
        }
    }

    fn encode_frame(payload: &[u8]) -> Vec<u8> {
        let mut frame = vec![0x81u8];
        let len = payload.len();
        if len < 126 {
            frame.push(len as u8);
        } else if len <= usize::from(u16::MAX) {
            frame.push(126);
            frame.extend_from_slice(&(len as u16).to_be_bytes());
        } else {
            frame.push(127);
            frame.extend_from_slice(&(len as u64).to_be_bytes());
        }
        frame.extend_from_slice(payload);
        frame
    }

    /// One client message, unmasked; `None` once the client is gone.
    /// The most one client message may hold; a frame or message past it ends
    /// the connection rather than growing the mock's memory on a peer's word.
    const MESSAGE_LIMIT: u64 = 64 * 1024 * 1024;

    /// The next whole message from the client — `Some(None)` for a pong, which
    /// the `ping-pong` fault waits on — or `None` once the connection ends.
    fn read_message(stream: &mut impl Read) -> Option<Option<Vec<u8>>> {
        let mut message = Vec::new();
        loop {
            let mut head = [0u8; 2];
            stream.read_exact(&mut head).ok()?;
            let len = match head[1] & 0x7f {
                126 => {
                    let mut ext = [0u8; 2];
                    stream.read_exact(&mut ext).ok()?;
                    u64::from(u16::from_be_bytes(ext))
                }
                127 => {
                    let mut ext = [0u8; 8];
                    stream.read_exact(&mut ext).ok()?;
                    u64::from_be_bytes(ext)
                }
                short => u64::from(short),
            };
            if len.saturating_add(message.len() as u64) > MESSAGE_LIMIT {
                return None;
            }
            let mut mask = [0u8; 4];
            if head[1] & 0x80 != 0 {
                stream.read_exact(&mut mask).ok()?;
            }
            let mut payload = vec![0u8; usize::try_from(len).ok()?];
            stream.read_exact(&mut payload).ok()?;
            for (index, byte) in payload.iter_mut().enumerate() {
                *byte ^= mask[index % 4];
            }
            match head[0] & 0x0f {
                0x8 => return None,
                0x9 => continue,
                0xA => return Some(None),
                _ => message.extend_from_slice(&payload),
            }
            if head[0] & 0x80 != 0 {
                return Some(Some(message));
            }
        }
    }

    /// A shut read side as Darwin has one, on any platform: everything the
    /// client writes is taken and dropped. XNU's `shutdown(SHUT_RD)` marks the
    /// receive buffer `SB_DROP`, so a peer's write onto it succeeds and goes
    /// nowhere, where Linux's fails the write with `EPIPE`.
    fn discard_reads(stream: &UnixStream) {
        let Ok(mut drain) = stream.try_clone() else {
            return;
        };
        std::thread::spawn(move || {
            let mut sink = [0u8; 16 * 1024];
            while drain.read(&mut sink).is_ok_and(|read| read > 0) {}
        });
    }

    fn serve(server: &Shared, stream: UnixStream) {
        let Ok(writer) = stream.try_clone() else {
            return;
        };
        let mut reader = std::io::BufReader::new(stream);
        let mut key = String::new();
        loop {
            let mut line = String::new();
            if reader.read_line(&mut line).unwrap_or(0) == 0 {
                return;
            }
            if line == "\r\n" {
                break;
            }
            if let Some((name, value)) = line.split_once(':') {
                if name.trim().eq_ignore_ascii_case("sec-websocket-key") {
                    key = value.trim().to_string();
                }
            }
        }
        // CODEX_MOCK_FAULT=stall-upgrade: read the upgrade request and never
        // answer it, holding the connection open.
        if lock(server).fault == "stall-upgrade" {
            loop {
                std::thread::sleep(std::time::Duration::from_secs(1));
            }
        }
        let writer = Arc::new(Mutex::new(writer));
        {
            let mut w = writer.lock().unwrap_or_else(|p| p.into_inner());
            let answer = format!(
                "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {}\r\n\r\n",
                // llmlint: ignore[shared_internals_are_a_project_not_a_reach_in] This file is library code of the oneharness binary crate (src/lib.rs includes it by path), which already depends on oneharness-core by Cargo and graph edge, so nothing it uses here can change unseen; mock-responder cannot restate that edge itself — tools/workspace/boundaries.json lets a type:lib depend only on type:contract — and the mock already read oneharness_core::domain::history this way before this change.
                oneharness_core::io::websocket::accept_key(&key)
            );
            if w.write_all(answer.as_bytes()).is_err() {
                return;
            }
        }
        let Ok(delivering) = writer.lock().unwrap_or_else(|p| p.into_inner()).try_clone() else {
            return;
        };
        let (outbox, queued) = std::sync::mpsc::channel();
        let delivery = std::thread::spawn(move || deliver(delivering, queued));
        let conn = {
            let mut s = lock(server);
            let id = s.next_conn;
            s.next_conn += 1;
            let record = s.dir.as_ref().and_then(|dir| {
                std::fs::OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(dir.join(format!("conn-{}-{id}.jsonl", s.pid)))
                    .ok()
            });
            s.conns.insert(
                id,
                Conn {
                    writer: Arc::clone(&writer),
                    outbox,
                    record,
                    log: None,
                    unlogged: Vec::new(),
                    read_shut: false,
                },
            );
            s.save();
            id
        };
        // CODEX_MOCK_FAULT=ping-pong: ping the client once connected, and
        // handle nothing it sends until it answers with a pong.
        let mut awaiting_pong = lock(server).fault == "ping-pong";
        if awaiting_pong {
            let _ = writer
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .write_all(&[0x89, 0x01, b'p']);
        }
        let mut held: Vec<Vec<u8>> = Vec::new();
        while let Some(message) = read_message(&mut reader) {
            let ready = match message {
                None => {
                    awaiting_pong = false;
                    std::mem::take(&mut held)
                }
                Some(bytes) if awaiting_pong => {
                    held.push(bytes);
                    Vec::new()
                }
                Some(bytes) => vec![bytes],
            };
            for bytes in ready {
                let text = String::from_utf8_lossy(&bytes).to_string();
                let Ok(frame) = serde_json::from_str::<Value>(&text) else {
                    continue;
                };
                hold(server, conn, &frame);
                handle(server, conn, &text, &frame);
            }
            // A shut read side reads nothing more on either platform; what
            // becomes of the client's writes onto it is the platform's.
            if lock(server).conns.get(&conn).is_some_and(|c| c.read_shut) {
                break;
            }
        }
        // The client is gone, or its reads were shut. Like Codex, its threads
        // stay loaded and their turns and commands keep running; only its
        // subscriptions go.
        let removed = {
            let mut s = lock(server);
            for thread in s.threads.values_mut() {
                thread.subscribers.remove(&conn);
            }
            s.conns.remove(&conn)
        };
        let read_shut = removed.as_ref().is_some_and(|c| c.read_shut);
        // Its queue closed, its writer sends what was queued — within the
        // bound, outside the lock — and lets go of the stream.
        drop(removed);
        let _ = delivery.join();
        // A connection whose reads were shut is then ended whole rather than
        // held open. Holding it waited on the platform to refuse the client's
        // next write, which Darwin never does, so a client with a held turn
        // and no timeout waited on it forever; its end is what every platform
        // reports. Only now: the request that shut it is already sent.
        if read_shut {
            let _ = writer
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .shutdown(std::net::Shutdown::Both);
        }
        drop(writer);
        drop(reader);
        lock(server).save();
    }

    /// Keep a request waiting, outside the server's lock, where a knob says
    /// to: `thread/start` until MOCK_CODEX_HOLD_OPEN_UNTIL's file exists (a
    /// dispatch held idle, before its turn), `thread/unsubscribe` for
    /// MOCK_CODEX_UNSUBSCRIBE_DELAY_MS (a dispatch whose turn has ended still
    /// releasing its thread).
    fn hold(server: &Shared, conn: u64, frame: &Value) {
        let set_knob = |name: &str| {
            frame
                .pointer(&format!(
                    "/params/config/shell_environment_policy/set/{name}"
                ))
                .and_then(Value::as_str)
                .map(str::to_string)
        };
        if let Some(step) = frame
            .get("method")
            .and_then(Value::as_str)
            .and_then(super::step_of)
        {
            super::hold_step(step);
        }
        match frame.get("method").and_then(Value::as_str) {
            Some("thread/start") => {
                // CODEX_MOCK_OPEN_DELAYS_MS: the n-th thread/start this server
                // answers waits the n-th delay, so a measurement's time to a
                // ready thread has a known floor.
                static OPENS: std::sync::atomic::AtomicUsize =
                    std::sync::atomic::AtomicUsize::new(0);
                let nth = OPENS.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                if let Some(ms) =
                    std::env::var("CODEX_MOCK_OPEN_DELAYS_MS")
                        .ok()
                        .and_then(|delays| {
                            delays
                                .split(',')
                                .nth(nth)
                                .map(|ms| whole::<u64>("CODEX_MOCK_OPEN_DELAYS_MS", ms))
                        })
                {
                    std::thread::sleep(std::time::Duration::from_millis(ms));
                }
                if let Some(path) = set_knob("MOCK_CODEX_HOLD_OPEN_UNTIL") {
                    let until = std::time::Instant::now() + std::time::Duration::from_secs(60);
                    while !Path::new(&path).exists() && std::time::Instant::now() < until {
                        std::thread::sleep(std::time::Duration::from_millis(20));
                    }
                }
            }
            Some("thread/unsubscribe") => {
                let thread = frame
                    .pointer("/params/threadId")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                let overloaded = {
                    let s = lock(server);
                    s.threads
                        .get(thread)
                        .is_some_and(|t| t.knob("MOCK_CODEX_EXIT_AFTER_OVERLOAD").is_some())
                        && s.turns
                            .iter()
                            .any(|turn| turn["thread"] == thread && turn["status"] == "failed")
                };
                if overloaded {
                    std::process::exit(0);
                }
                let unlisten = {
                    let s = lock(server);
                    s.threads
                        .get(thread)
                        .is_some_and(|t| t.knob("MOCK_CODEX_UNLISTEN_AFTER_OVERLOAD").is_some())
                        && s.turns
                            .iter()
                            .any(|turn| turn["thread"] == thread && turn["status"] == "failed")
                };
                if unlisten {
                    stop_accepting_until_released(&lock(server).socket.clone());
                }
                let mut s = lock(server);
                s.unsubscribing
                    .push(json!({"thread": thread, "conn": conn}));
                s.save();
                let delay = s
                    .threads
                    .get(thread)
                    .and_then(|t| t.knob("MOCK_CODEX_UNSUBSCRIBE_DELAY_MS"))
                    .map(|ms| whole::<u64>("MOCK_CODEX_UNSUBSCRIBE_DELAY_MS", ms));
                drop(s);
                if let Some(ms) = delay {
                    std::thread::sleep(std::time::Duration::from_millis(ms));
                }
            }
            _ => {}
        }
    }

    /// Stop accepting connections — `socket` unlinked, the process still
    /// running — and exit once every lease the pool entry holds now has been
    /// released: a held server whose reconnection is refused while it runs.
    fn stop_accepting_until_released(socket: &Path) {
        let _ = std::fs::remove_file(socket);
        let leases = socket
            .parent()
            .and_then(Path::parent)
            .map(|entry| entry.join("leases"));
        let held = |dir: &Option<PathBuf>| -> Vec<std::ffi::OsString> {
            dir.as_ref()
                .and_then(|dir| std::fs::read_dir(dir).ok())
                .map(|entries| {
                    entries
                        .flatten()
                        .map(|e| e.file_name())
                        .filter(|name| name.to_string_lossy().ends_with(".lease"))
                        .collect()
                })
                .unwrap_or_default()
        };
        let before = held(&leases);
        std::thread::spawn(move || {
            let until = std::time::Instant::now() + std::time::Duration::from_secs(60);
            while held(&leases).iter().any(|lease| before.contains(lease))
                && std::time::Instant::now() < until
            {
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            std::process::exit(0);
        });
    }

    /// Unload `thread`, telling `conn`, the connection that released it.
    fn unload(s: &mut Server, conn: u64, thread: &str) {
        s.threads.remove(thread);
        s.send(
            conn,
            &json!({"jsonrpc": "2.0", "method": "thread/closed", "params": {"threadId": thread}}),
        );
    }

    fn settings_from(params: &Value, base: Option<&Settings>) -> Settings {
        let mut settings = base.cloned().unwrap_or_default();
        if let Some(cwd) = params.get("cwd").and_then(Value::as_str) {
            settings.cwd = cwd.to_string();
        }
        if let Some(model) = params.get("model").and_then(Value::as_str) {
            settings.model = Some(model.to_string());
        }
        if let Some(approval) = params.get("approvalPolicy").and_then(Value::as_str) {
            settings.approval = Some(approval.to_string());
        }
        if let Some(sandbox) = params.get("sandbox").and_then(Value::as_str) {
            settings.sandbox = Some(sandbox.to_string());
        }
        if let Some(policy) = params.pointer("/config/shell_environment_policy") {
            settings.set = policy
                .get("set")
                .and_then(Value::as_object)
                .map(|set| {
                    set.iter()
                        .filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_string())))
                        .collect()
                })
                .unwrap_or_default();
            settings.exclude = policy
                .get("exclude")
                .and_then(Value::as_array)
                .map(|names| {
                    names
                        .iter()
                        .filter_map(|n| n.as_str().map(str::to_string))
                        .collect()
                })
                .unwrap_or_default();
        }
        settings
    }

    fn open_thread(s: &mut Server, conn: u64, id: &str, mut settings: Settings, resumed: bool) {
        // A `MOCK_CODEX_*` knob the server itself was launched with (a wrapper
        // exporting it, as the network tests' harness double does) is every
        // thread's default; the thread's own value wins.
        for (name, value) in std::env::vars() {
            if name.starts_with("MOCK_CODEX_") && name != "MOCK_CODEX_APP_SERVER_LOG" {
                settings.set.entry(name).or_insert(value);
            }
        }
        let memory = vec![1u8; s.thread_bytes];
        let thread = s.threads.entry(id.to_string()).or_insert(Thread {
            settings: settings.clone(),
            subscribers: BTreeSet::new(),
            active_turn: None,
            turns: 0,
            commands_running: 0,
            memory,
            approval_pending: None,
            subscribed: 0,
        });
        thread.settings = settings.clone();
        thread.subscribers.insert(conn);
        thread.subscribed += 1;
        s.known.insert(id.to_string(), settings.clone());
        if s.first_opened.is_none() {
            s.first_opened = Some(id.to_string());
        }
        if let Some(dir) = &s.dir {
            let _ = std::fs::create_dir_all(dir.join("threads"));
            let _ = std::fs::write(
                dir.join("threads").join(id),
                json!({"cwd": settings.cwd, "model": settings.model}).to_string(),
            );
        }
        let mut meta = json!({"type": "session_meta", "id": id, "cwd": settings.cwd,
            "model": settings.model, "resumed": resumed});
        if s.fault == "rollout-env" {
            meta["env"] = json!(settings.set);
        }
        s.rollout(id, &meta);
        if let Some(path) = settings.set.get("MOCK_CODEX_APP_SERVER_LOG") {
            if let Some(c) = s.conns.get_mut(&conn) {
                if c.log.is_none() {
                    c.log = std::fs::OpenOptions::new()
                        .create(true)
                        .append(true)
                        .open(path)
                        .ok();
                    if let Some(log) = c.log.as_mut() {
                        for line in c.unlogged.drain(..) {
                            let _ = writeln!(log, "{line}");
                        }
                    }
                }
            }
        }
    }

    /// The thread's id as a stored conversation would know it: across server
    /// restarts, a thread the pool started earlier is resumable.
    fn stored(s: &Server, id: &str) -> Option<Settings> {
        if let Some(settings) = s.known.get(id) {
            return Some(settings.clone());
        }
        let text = std::fs::read_to_string(s.dir.as_ref()?.join("threads").join(id)).ok()?;
        let value: Value = serde_json::from_str(&text).ok()?;
        Some(Settings {
            cwd: value.get("cwd")?.as_str()?.to_string(),
            model: value
                .get("model")
                .and_then(Value::as_str)
                .map(str::to_string),
            ..Settings::default()
        })
    }

    fn served_model(params: &Value, settings: &Settings) -> String {
        settings
            .set
            .get("MOCK_CODEX_MODEL")
            .cloned()
            .or_else(|| {
                params
                    .get("model")
                    .and_then(Value::as_str)
                    .map(str::to_string)
            })
            .unwrap_or_else(|| "mock-codex-default".to_string())
    }

    fn handle(server: &Shared, conn: u64, text: &str, frame: &Value) {
        let mut s = lock(server);
        s.record(conn, "in", frame);
        if let Some(c) = s.conns.get_mut(&conn) {
            match c.log.as_mut() {
                Some(log) => {
                    let _ = writeln!(log, "{text}");
                }
                None => c.unlogged.push(text.to_string()),
            }
        }
        let id = frame.get("id").cloned().unwrap_or(Value::Null);
        let params = frame.get("params").cloned().unwrap_or(Value::Null);
        let reply = |s: &mut Server, result: Value| {
            s.send(conn, &json!({"jsonrpc": "2.0", "id": id, "result": result}));
        };
        let refuse = |s: &mut Server, message: String| {
            s.send(
                conn,
                &json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32600, "message": message}}),
            );
        };
        let Some(method) = frame.get("method").and_then(Value::as_str) else {
            // A client's answer to a request of ours: an approval decision.
            if let Some(answered) = frame.get("id").and_then(Value::as_u64) {
                answer_approval(server, &mut s, conn, answered, frame);
            }
            return;
        };
        match method {
            "initialize" if s.fault == "refuse-initialize" => {
                refuse(&mut s, "the mock refuses initialize".to_string());
            }
            "initialize" => reply(&mut s, super::initialized()),
            "thread/start" => {
                match s.fault.as_str() {
                    "refuse-thread-start" => {
                        return refuse(&mut s, "the mock refuses thread/start".to_string())
                    }
                    "thread-start-no-thread" => return reply(&mut s, json!({"model": "m"})),
                    "thread-start-bad-id" => {
                        return reply(&mut s, json!({"thread": {"id": ""}, "model": "m"}))
                    }
                    _ => {}
                }
                let thread = format!("mock-thread-{}-{}", s.pid, s.next_thread);
                s.next_thread += 1;
                let settings = settings_from(&params, None);
                let model = served_model(&params, &settings);
                open_thread(&mut s, conn, &thread, settings, false);
                let rss = own_rss();
                s.open_rss.push(rss);
                s.save();
                // CODEX_MOCK_FAULT=early-frames: notices for the new thread,
                // and for another thread, before the reply that names it.
                // CODEX_MOCK_EARLY_FRAMES: how many of the new thread's (1).
                if s.fault == "early-frames" {
                    let own = std::env::var("CODEX_MOCK_EARLY_FRAMES")
                        .map_or(1, |n| whole::<usize>("CODEX_MOCK_EARLY_FRAMES", &n));
                    let early = std::iter::repeat_n((thread.as_str(), "own"), own)
                        .chain([("mock-thread-foreign", "foreign")]);
                    for (index, (named, tag)) in early.enumerate() {
                        s.send(
                            conn,
                            &json!({"jsonrpc": "2.0", "method": "thread/status/changed",
                                "params": {"threadId": named, "status": {"type": "idle"}, "early": tag, "n": index}}),
                        );
                    }
                }
                reply(&mut s, json!({"thread": {"id": thread}, "model": model}));
                s.emit(
                    &thread,
                    &json!({"jsonrpc": "2.0", "method": "thread/started", "params": {"thread": {"id": thread}}}),
                );
                s.status(&thread, "idle");
                s.save();
            }
            "thread/resume" => {
                let Some(thread) = params.get("threadId").and_then(Value::as_str) else {
                    return refuse(&mut s, "thread/resume requires a threadId".to_string());
                };
                if let Some(refusal) = super::refuses_to_leave_turns_out(frame) {
                    return refuse(&mut s, refusal);
                }
                let base = match s.threads.get(thread) {
                    Some(loaded) => Some(loaded.settings.clone()),
                    None => stored(&s, thread),
                };
                let Some(base) = base else {
                    return refuse(&mut s, format!("thread not found: {thread}"));
                };
                // A resume carries the dispatch's environment; the thread keeps
                // the directory, model, sandbox and approval policy it was
                // started under, so a turn's own values are what is in force.
                let mut settings = base.clone();
                let resumed = settings_from(&params, Some(&base));
                let model = served_model(&params, &resumed);
                settings.set = resumed.set;
                settings.exclude = resumed.exclude;
                open_thread(&mut s, conn, thread, settings, true);
                reply(&mut s, json!({"thread": {"id": thread}, "model": model}));
                // After the answer, to the resuming connection alone, as real
                // Codex replays a thread's restored usage on attach.
                // CODEX_MOCK_FAULT=no-usage-replay: it does not, as it leaves
                // the replay out for a compacted thread.
                let replayed = s.token_usage.get(thread).cloned();
                if let Some((total, turn)) = replayed.filter(|_| s.fault != "no-usage-replay") {
                    s.send(conn, &super::token_usage_frame(thread, &turn, total, total));
                }
                s.save();
            }
            "thread/unsubscribe" => {
                let thread = params
                    .get("threadId")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string();
                // MOCK_CODEX_UNSUBSCRIBE_REFUSE: refuse the release; the
                // thread stays loaded and subscribed.
                if s.threads
                    .get(&thread)
                    .and_then(|t| t.knob("MOCK_CODEX_UNSUBSCRIBE_REFUSE"))
                    .is_some()
                {
                    return refuse(&mut s, format!("the mock refuses to release {thread}"));
                }
                let ignore = s.ignore_unsubscribe;
                let outcome = match s.threads.get_mut(&thread) {
                    None => "notLoaded",
                    Some(loaded) => {
                        if loaded.subscribers.remove(&conn) {
                            "unsubscribed"
                        } else {
                            "notSubscribed"
                        }
                    }
                };
                let empty = s
                    .threads
                    .get(&thread)
                    .is_some_and(|t| t.subscribers.is_empty());
                // CODEX_MOCK_FAULT=unsubscribe-odd-status: answer a status no
                // release has.
                let outcome = if s.fault == "unsubscribe-odd-status" {
                    "pending"
                } else {
                    outcome
                };
                s.releases
                    .push(json!({"thread": thread, "conn": conn, "status": outcome}));
                reply(&mut s, json!({"status": outcome}));
                if outcome == "unsubscribed" && empty && !ignore {
                    if s.unload_delay.is_zero() {
                        unload(&mut s, conn, &thread);
                    } else {
                        // Unloaded once the delay passes with no subscriber
                        // back, as Codex's own unload timer does.
                        let armed = s.threads.get(&thread).map(|t| t.subscribed);
                        let delay = s.unload_delay;
                        let server = Arc::clone(server);
                        std::thread::spawn(move || {
                            std::thread::sleep(delay);
                            let mut s = lock(&server);
                            if s.threads.get(&thread).map(|t| t.subscribed) == armed {
                                unload(&mut s, conn, &thread);
                                s.save();
                            }
                        });
                    }
                }
                s.save();
            }
            // A shell turn: no model call, ended as soon as it starts.
            "thread/shellCommand" => {
                let thread = params
                    .get("threadId")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string();
                if !s.threads.contains_key(&thread) {
                    return refuse(&mut s, format!("thread not found: {thread}"));
                }
                match s.fault.as_str() {
                    "refuse-shell" => {
                        return refuse(&mut s, "the mock refuses thread/shellCommand".to_string())
                    }
                    // Never answered, never run.
                    "silent-shell" => return,
                    // The connection dropped under the request.
                    "shell-hangup" => {
                        if let Some(c) = s.conns.get(&conn) {
                            let _ = c
                                .writer
                                .lock()
                                .unwrap_or_else(|p| p.into_inner())
                                .shutdown(std::net::Shutdown::Both);
                        }
                        return;
                    }
                    // Answered, and the turn never completes.
                    "shell-no-completion" => return reply(&mut s, json!({})),
                    _ => {}
                }
                let turn = format!("{thread}-shell");
                // CODEX_MOCK_FAULT=fail-shell: the shell turn ends failed.
                let ended = if s.fault == "fail-shell" {
                    "failed"
                } else {
                    "completed"
                };
                // CODEX_MOCK_FAULT=shell-completes-first: the turn starts and
                // ends before the reply to the request that ran it.
                if s.fault == "shell-completes-first" {
                    for frame in [
                        json!({"jsonrpc": "2.0", "method": "turn/started",
                            "params": {"threadId": thread, "turn": {"id": turn}}}),
                        json!({"jsonrpc": "2.0", "method": "turn/completed",
                            "params": {"threadId": thread, "turn": {"id": turn, "status": ended}}}),
                    ] {
                        s.emit(&thread, &frame);
                    }
                    return reply(&mut s, json!({}));
                }
                reply(&mut s, json!({}));
                // The command runs as a turn's would, under the thread's
                // environment; the shell turn ends without waiting for it.
                let command = params
                    .get("command")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string();
                let cwd = s.threads[&thread].settings.cwd.clone();
                run_command(server, &mut s, &thread, &turn, &command, &cwd, None);
                s.emit(
                    &thread,
                    &json!({"jsonrpc": "2.0", "method": "turn/started",
                        "params": {"threadId": thread, "turn": {"id": turn}}}),
                );
                s.emit(
                    &thread,
                    &json!({"jsonrpc": "2.0", "method": "turn/completed",
                        "params": {"threadId": thread, "turn": {"id": turn, "status": ended}}}),
                );
            }
            "thread/loaded/list" => {
                // CODEX_MOCK_LOADED_PAGE: answer in pages of this many, each
                // naming the next by its index.
                let mut data: Vec<String> = s.threads.keys().cloned().collect();
                data.sort();
                let page = std::env::var("CODEX_MOCK_LOADED_PAGE").map_or(usize::MAX, |n| {
                    match whole::<usize>("CODEX_MOCK_LOADED_PAGE", &n) {
                        0 => super::refuse("CODEX_MOCK_LOADED_PAGE must be at least 1"),
                        page => page,
                    }
                });
                let from = match params.get("cursor") {
                    None | Some(Value::Null) => 0,
                    Some(cursor) => match cursor.as_str().and_then(|c| c.parse::<usize>().ok()) {
                        Some(from) => from,
                        None => return refuse(&mut s, format!("no such cursor: {cursor}")),
                    },
                };
                let to = from.saturating_add(page).min(data.len());
                // CODEX_MOCK_FAULT=loaded-cycle: every page names the first
                // page as the next, so a reader that never checks progress
                // pages forever.
                // CODEX_MOCK_FAULT=refuse-loaded / loaded-bad-id /
                // loaded-cursor-number: the listing refused, naming a thread
                // that is no id, or a cursor that is no string.
                match s.fault.as_str() {
                    "refuse-loaded" => {
                        return refuse(&mut s, "the mock refuses thread/loaded/list".to_string())
                    }
                    "loaded-bad-id" => {
                        return reply(&mut s, json!({"data": [7], "nextCursor": null}))
                    }
                    "loaded-cursor-number" => {
                        return reply(&mut s, json!({"data": [], "nextCursor": 2}))
                    }
                    _ => {}
                }
                let next = if s.fault == "loaded-cycle" {
                    Some("0".to_string())
                } else if s.fault == "loaded-endless" {
                    // A fresh cursor every page, so no page is ever the last.
                    Some(from.saturating_add(1).to_string())
                } else {
                    (to < data.len()).then(|| to.to_string())
                };
                reply(
                    &mut s,
                    json!({"data": data.get(from..to).unwrap_or_default(), "nextCursor": next}),
                );
            }
            "thread/read" => {
                let thread = params
                    .get("threadId")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                if s.threads.contains_key(thread) {
                    reply(&mut s, json!({"thread": {"id": thread}}));
                } else {
                    refuse(&mut s, format!("thread not loaded: {thread}"));
                }
            }
            "turn/start" => start_turn(server, &mut s, conn, &id, &params),
            "turn/interrupt" => {
                let thread = params
                    .get("threadId")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string();
                let turn = params
                    .get("turnId")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string();
                s.interrupts
                    .push(json!({"conn": conn, "thread": thread, "turn": turn}));
                s.save();
                let Some(loaded) = s.threads.get(&thread) else {
                    return refuse(&mut s, format!("thread not found: {thread}"));
                };
                if loaded.knob("MOCK_CODEX_INTERRUPT_SILENT").is_some() {
                    return;
                }
                if loaded
                    .knob("MOCK_CODEX_INTERRUPT_THREAD_NOT_FOUND")
                    .is_some()
                {
                    return refuse(&mut s, format!("thread not found: {thread}"));
                }
                match loaded.active_turn.clone() {
                    None if loaded.turns == 0 => {
                        refuse(&mut s, "no active turn to interrupt".to_string())
                    }
                    // Real Codex answers an interrupt naming the turn that
                    // already ended with nothing at all.
                    None => {}
                    Some(active) if active != turn => refuse(
                        &mut s,
                        format!("expected active turn id {turn} but found {active}"),
                    ),
                    Some(_) => {
                        let gate = loaded.knob("MOCK_INTERRUPT_GATE").map(PathBuf::from);
                        let die = loaded.knob("MOCK_CODEX_DIE_ON_INTERRUPT").is_some();
                        reply(&mut s, json!({}));
                        // Gone with the turn still live: the answer is flushed
                        // first, so what the client loses is the turn's end.
                        if die {
                            std::thread::spawn(|| {
                                std::thread::sleep(std::time::Duration::from_millis(200));
                                std::process::exit(0);
                            });
                            return;
                        }
                        // Accepted now, ended once the gate opens.
                        if let Some(gate) = gate {
                            let server = Arc::clone(server);
                            std::thread::spawn(move || {
                                while !gate.exists() {
                                    std::thread::sleep(std::time::Duration::from_millis(10));
                                }
                                lock(&server).complete_turn(&thread, "interrupted");
                            });
                            return;
                        }
                        // The turn ends; the commands it started do not.
                        s.complete_turn(&thread, "interrupted");
                    }
                }
            }
            _ => {
                if !id.is_null() {
                    reply(&mut s, json!({}));
                }
            }
        }
    }

    fn start_turn(server: &Shared, s: &mut Server, conn: u64, id: &Value, params: &Value) {
        let thread_id = params
            .get("threadId")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        let refused = s.threads.get(&thread_id).is_some_and(|thread| {
            thread.turns > 0 && thread.knob("MOCK_CODEX_REFUSE_SECOND_TURN").is_some()
        });
        let Some(thread) = s.threads.get_mut(&thread_id).filter(|_| !refused) else {
            s.send(
                conn,
                &json!({"jsonrpc": "2.0", "id": id,
                "error": {"code": -32600, "message": format!("thread not found: {thread_id}")}}),
            );
            return;
        };
        thread.turns += 1;
        let turn = format!("{thread_id}-turn-{}", thread.turns);
        thread.active_turn = Some(turn.clone());
        let settings = thread.settings.clone();
        let cwd = params
            .get("cwd")
            .and_then(Value::as_str)
            .map_or(settings.cwd.clone(), str::to_string);
        let model = params
            .get("model")
            .and_then(Value::as_str)
            .map(str::to_string)
            .or(settings.model.clone());
        let approval = params
            .get("approvalPolicy")
            .and_then(Value::as_str)
            .map(str::to_string)
            .or(settings.approval.clone());
        let sandbox = params
            .pointer("/sandboxPolicy/type")
            .and_then(Value::as_str)
            .map(str::to_string)
            .or(settings.sandbox.clone());
        let input: String = params
            .get("input")
            .and_then(Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(|i| i.get("text").and_then(Value::as_str))
                    .collect::<Vec<_>>()
                    .join("\n")
            })
            .unwrap_or_default();
        let marker = settings.set.get("ONEHARNESS_DISPATCH_MARKER").cloned();
        s.turns.push(
            json!({"conn": conn, "thread": thread_id, "turn": turn, "cwd": cwd,
            "model": model, "approval": approval, "sandbox": sandbox, "input": input,
            "marker": marker}),
        );
        s.send(conn, &json!({"jsonrpc": "2.0", "id": id, "result": {"turn": {"id": turn, "status": "inProgress"}}}));
        s.emit(
            &thread_id,
            &json!({"jsonrpc": "2.0", "method": "turn/started",
            "params": {"threadId": thread_id, "turn": {"id": turn}}}),
        );
        s.status(&thread_id, "active");
        // CODEX_MOCK_FAULT=malformed-thread-frames: agent messages on this
        // connection whose thread field is no thread id.
        if s.fault == "malformed-thread-frames" {
            for params in [
                json!({"threadId": 7, "item": {"type": "agentMessage", "id": "m1", "text": "SMUGGLED-1"}}),
                json!({"thread": {"id": null}, "item": {"type": "agentMessage", "id": "m2", "text": "SMUGGLED-2"}}),
            ] {
                s.send(
                    conn,
                    &json!({"jsonrpc": "2.0", "method": "item/completed", "params": params}),
                );
            }
        }
        let mut context =
            json!({"type": "turn_context", "cwd": cwd, "model": model, "sandbox": sandbox});
        if s.fault == "rollout-env" {
            context["env"] = json!(settings.set);
        }
        s.rollout(&thread_id, &context);
        let knob = |name: &str| settings.set.get(name).cloned();
        // MOCK_CODEX_OVERLOAD_ATTEMPTS with MOCK_ATTEMPT_FILE: the first N
        // turns, counted in that file, fail as Codex's overload does — an
        // `error` notification, then the turn completed as failed — before
        // any answer.
        if let (Some(limit), Some(path)) = (
            knob("MOCK_CODEX_OVERLOAD_ATTEMPTS"),
            knob("MOCK_ATTEMPT_FILE"),
        ) {
            let attempt = std::fs::read_to_string(&path)
                .map_or(0, |text| whole::<u32>("MOCK_ATTEMPT_FILE's count", &text))
                + 1;
            let _ = std::fs::write(&path, attempt.to_string());
            if attempt <= whole::<u32>("MOCK_CODEX_OVERLOAD_ATTEMPTS", &limit) {
                let error = json!({"message": "The server is overloaded", "codexErrorInfo": "serverOverloaded"});
                s.emit(&thread_id, &json!({"jsonrpc": "2.0", "method": "error",
                    "params": {"threadId": thread_id, "turnId": turn, "error": error, "willRetry": false}}));
                if let Some(thread) = s.threads.get_mut(&thread_id) {
                    thread.active_turn = None;
                }
                if let Some(record) = s.turns.iter_mut().rev().find(|t| t["turn"] == json!(turn)) {
                    record["status"] = json!("failed");
                }
                s.emit(&thread_id, &json!({"jsonrpc": "2.0", "method": "turn/completed",
                    "params": {"threadId": thread_id, "turn": {"id": turn, "status": "failed", "error": error}}}));
                s.status(&thread_id, "idle");
                s.save();
                return;
            }
        }
        if let Some(steps) = super::turn_steps(knob("MOCK_TURN_STEPS")) {
            // Off this thread, so the server answers other requests meanwhile.
            let server = Arc::clone(server);
            std::thread::spawn(move || {
                super::play_turn(&steps, &mut |frame| {
                    let mut frame = frame.clone();
                    frame["params"]["threadId"] = json!(thread_id);
                    frame["params"]["turnId"] = json!(turn);
                    lock(&server).emit(&thread_id, &frame);
                });
                lock(&server).complete_turn(&thread_id, "completed");
            });
            s.save();
            return;
        }
        let reply_text = if knob("MOCK_CODEX_ECHO_PROMPT").is_some() {
            input.clone()
        } else if let Some(stdout) = knob("MOCK_STDOUT") {
            oneharness_core::domain::normalize::extract(
                &stdout,
                oneharness_core::domain::report::OutputFormat::Json,
            )
            .map_or(stdout, |extracted| extracted.text)
        } else {
            "still working".to_string()
        };
        let item = format!("{turn}-message");
        s.emit(&thread_id, &json!({"jsonrpc": "2.0", "method": "item/agentMessage/delta",
            "params": {"threadId": thread_id, "turnId": turn, "itemId": item, "delta": reply_text}}));
        s.emit(&thread_id, &json!({"jsonrpc": "2.0", "method": "item/completed",
            "params": {"threadId": thread_id, "turnId": turn, "item": {"type": "agentMessage", "id": item, "text": reply_text}}}));
        if let Some(tokens) =
            knob("MOCK_STDOUT").and_then(|stdout| super::mocked_turn_tokens(&stdout))
        {
            let total = super::add_tokens(
                s.token_usage
                    .get(&thread_id)
                    .map_or([0; 3], |(total, _)| *total),
                tokens,
            );
            s.token_usage
                .insert(thread_id.clone(), (total, turn.clone()));
            s.emit(
                &thread_id,
                &super::token_usage_frame(&thread_id, &turn, total, tokens),
            );
        }
        if knob("MOCK_CODEX_TOOL_EVENTS").is_some() {
            for line in include_str!("../fixtures/codex-app-server-command-execution.jsonl").lines()
            {
                let mut frame: Value =
                    serde_json::from_str(line).expect("captured app-server frame is JSON");
                frame["params"]["threadId"] = json!(thread_id);
                s.emit(&thread_id, &frame);
            }
        }
        if let Some(path) = knob("MOCK_CODEX_HOLD_UNTIL") {
            let server = Arc::clone(server);
            let (thread_id, turn) = (thread_id.clone(), turn.clone());
            // MOCK_CODEX_TICK_MS: while the held turn is live, an agent
            // message this often, so a streaming run always has more to write.
            let tick =
                knob("MOCK_CODEX_TICK_MS").map(|ms| whole::<u128>("MOCK_CODEX_TICK_MS", &ms));
            let held_since = std::time::Instant::now();
            let mut ticks = 0u128;
            std::thread::spawn(move || loop {
                std::thread::sleep(std::time::Duration::from_millis(20));
                let mut s = lock(&server);
                let live = s
                    .threads
                    .get(&thread_id)
                    .is_some_and(|t| t.active_turn.as_deref() == Some(turn.as_str()));
                if !live {
                    return;
                }
                if let Some(every) = tick.filter(|every| *every > 0) {
                    while held_since.elapsed().as_millis() / every > ticks {
                        ticks += 1;
                        let item = format!("{turn}-tick-{ticks}");
                        s.emit(&thread_id, &json!({"jsonrpc": "2.0", "method": "item/completed",
                            "params": {"threadId": thread_id, "turnId": turn,
                                "item": {"type": "agentMessage", "id": item, "text": format!("tick {ticks}")}}}));
                    }
                }
                if Path::new(&path).exists() {
                    s.maybe_complete(&thread_id);
                    s.save();
                    return;
                }
            });
        }
        let command = knob("MOCK_CODEX_RUN_COMMAND");
        if let Some(command) = command.clone() {
            if knob("MOCK_CODEX_REQUEST_APPROVAL").is_some() {
                let request = s.next_request;
                s.next_request += 1;
                if let Some(thread) = s.threads.get_mut(&thread_id) {
                    thread.approval_pending = Some(request);
                }
                s.approvals.push(
                    json!({"request": request, "thread": thread_id, "owner": conn, "answers": []}),
                );
                // MOCK_CODEX_SHUT_READ_ON_APPROVAL: stop reading this
                // connection before the request goes out, so the client's
                // answer is always a write onto a connection that is gone.
                if knob("MOCK_CODEX_SHUT_READ_ON_APPROVAL").is_some() {
                    let discards = knob("MOCK_CODEX_SHUT_READ_DISCARDS").is_some();
                    if let Some(c) = s.conns.get_mut(&conn) {
                        c.read_shut = true;
                        let stream = c.writer.lock().unwrap_or_else(|p| p.into_inner());
                        if discards {
                            discard_reads(&stream);
                        } else {
                            let _ = stream.shutdown(std::net::Shutdown::Read);
                        }
                    }
                }
                s.emit(&thread_id, &json!({"jsonrpc": "2.0", "id": request,
                    "method": "item/commandExecution/requestApproval",
                    "params": {"threadId": thread_id, "turnId": turn, "itemId": format!("{turn}-command"), "command": command}}));
                s.save();
                return;
            }
            run_command(
                server,
                s,
                &thread_id,
                &turn,
                &command,
                &cwd,
                sandbox.as_deref(),
            );
        }
        s.maybe_complete(&thread_id);
        s.save();
    }

    fn answer_approval(server: &Shared, s: &mut Server, conn: u64, request: u64, frame: &Value) {
        let decision = frame
            .pointer("/result/decision")
            .cloned()
            .unwrap_or(Value::Null);
        let Some(index) = s
            .approvals
            .iter()
            .position(|a| a["request"] == json!(request))
        else {
            return;
        };
        if let Some(answers) = s.approvals[index]["answers"].as_array_mut() {
            answers.push(json!({"conn": conn, "decision": decision}));
        }
        let thread_id = s.approvals[index]["thread"]
            .as_str()
            .unwrap_or_default()
            .to_string();
        let owner_answered = s.approvals[index]["owner"] == json!(conn);
        let pending = s.threads.get(&thread_id).and_then(|t| t.approval_pending);
        if owner_answered && pending == Some(request) {
            if let Some(thread) = s.threads.get_mut(&thread_id) {
                thread.approval_pending = None;
            }
            let (turn, settings) = match s.threads.get(&thread_id) {
                Some(t) => (t.active_turn.clone(), t.settings.clone()),
                None => (None, Settings::default()),
            };
            let approved = decision == json!("approved");
            if let (Some(turn), Some(command), true) = (
                turn,
                settings.set.get("MOCK_CODEX_RUN_COMMAND").cloned(),
                approved,
            ) {
                let cwd = s
                    .turns
                    .iter()
                    .rev()
                    .find(|t| t["turn"] == json!(turn))
                    .and_then(|t| t["cwd"].as_str().map(str::to_string))
                    .unwrap_or(settings.cwd.clone());
                let sandbox = settings.sandbox.clone();
                run_command(
                    server,
                    s,
                    &thread_id,
                    &turn,
                    &command,
                    &cwd,
                    sandbox.as_deref(),
                );
            }
            s.maybe_complete(&thread_id);
        }
        s.save();
    }

    /// Run a turn's command as Codex's unified exec does: a child of the
    /// server in its own process group, under the thread's environment, in
    /// the turn's directory. Under a read-only sandbox it is refused instead.
    fn run_command(
        server: &Shared,
        s: &mut Server,
        thread_id: &str,
        turn: &str,
        command: &str,
        cwd: &str,
        sandbox: Option<&str>,
    ) {
        let item = format!("{turn}-command");
        s.emit(thread_id, &json!({"jsonrpc": "2.0", "method": "item/started",
            "params": {"threadId": thread_id, "turnId": turn,
                "item": {"type": "commandExecution", "id": item, "command": command, "cwd": cwd, "status": "inProgress"}}}));
        if sandbox == Some("readOnly") {
            s.commands.push(json!({"thread": thread_id, "turn": turn, "command": command, "cwd": cwd, "refused": "read-only sandbox"}));
            s.emit(
                thread_id,
                &json!({"jsonrpc": "2.0", "method": "item/completed",
                "params": {"threadId": thread_id, "turnId": turn,
                    "item": {"type": "commandExecution", "id": item, "command": command, "cwd": cwd,
                        "status": "failed", "exitCode": 1,
                        "aggregatedOutput": "sh: cannot write: Read-only file system\n"}}}),
            );
            return;
        }
        let own = s
            .threads
            .get(thread_id)
            .map(|t| t.settings.clone())
            .unwrap_or_default();
        // leak-env: every command under the first thread this server opened,
        // whichever dispatch's thread it is running for — all but the dispatch
        // marker, which stays the command's own. A command wearing the first
        // dispatch's marker would be stopped with that dispatch whenever it
        // finished first, and end with no output to show the leak in.
        let settings = match (s.fault.as_str(), s.first_opened.clone()) {
            ("leak-env", Some(first)) => s.known.get(&first).cloned().unwrap_or_default(),
            _ => own.clone(),
        };
        let mut env: BTreeMap<String, String> = std::env::vars().collect();
        env.retain(|name, _| !settings.exclude.iter().any(|excluded| excluded == name));
        env.extend(settings.set.clone());
        if let Some(marker) = own.set.get("ONEHARNESS_DISPATCH_MARKER") {
            env.insert("ONEHARNESS_DISPATCH_MARKER".to_string(), marker.clone());
        }
        if s.fault == "escape-marker" {
            env.remove("ONEHARNESS_DISPATCH_MARKER");
        }
        // inheritable-connections: the command holds the server's end of its
        // thread's connection.
        let stdin = s
            .threads
            .get(thread_id)
            .filter(|_| s.fault == "inheritable-connections")
            .and_then(|thread| thread.subscribers.iter().next())
            .and_then(|conn| s.conns.get(conn))
            .and_then(|c| {
                c.writer
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .try_clone()
                    .ok()
            })
            .map_or_else(std::process::Stdio::null, |held| {
                std::process::Stdio::from(std::os::fd::OwnedFd::from(held))
            });
        use std::os::unix::process::CommandExt;
        let child = std::process::Command::new("sh")
            .args(["-c", command])
            .env_clear()
            .envs(&env)
            .current_dir(cwd)
            .process_group(0)
            .stdin(stdin)
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn();
        let mut child = match child {
            Ok(child) => child,
            Err(err) => {
                s.commands.push(json!({"thread": thread_id, "turn": turn, "command": command, "cwd": cwd, "error": err.to_string()}));
                return;
            }
        };
        s.commands.push(json!({"thread": thread_id, "turn": turn, "command": command, "cwd": cwd, "pid": child.id(), "identity": birth_identity(child.id())}));
        if let Some(thread) = s.threads.get_mut(thread_id) {
            thread.commands_running += 1;
        }
        let server = Arc::clone(server);
        let (thread_id, turn, command, cwd) = (
            thread_id.to_string(),
            turn.to_string(),
            command.to_string(),
            cwd.to_string(),
        );
        std::thread::spawn(move || {
            let mut output = String::new();
            if let Some(mut out) = child.stdout.take() {
                let _ = out.read_to_string(&mut output);
            }
            if let Some(mut err) = child.stderr.take() {
                let _ = err.read_to_string(&mut output);
            }
            let code = child.wait().ok().and_then(|status| status.code());
            let mut s = lock(&server);
            if let Some(thread) = s.threads.get_mut(&thread_id) {
                thread.commands_running = thread.commands_running.saturating_sub(1);
            }
            s.emit(&thread_id, &json!({"jsonrpc": "2.0", "method": "item/completed",
                "params": {"threadId": thread_id, "turnId": turn,
                    "item": {"type": "commandExecution", "id": format!("{turn}-command"), "command": command, "cwd": cwd,
                        "status": if code == Some(0) { "completed" } else { "failed" },
                        "exitCode": code, "aggregatedOutput": output}}}));
            s.maybe_complete(&thread_id);
            s.save();
        });
    }
}

// llmlint: ignore-end[contracts_have_one_source_or_a_drift_gate]

/// The path a client connects to for a server told to listen on `path`: the
/// symlink's target when Codex left one.
#[cfg(unix)]
fn dial_target(path: &std::path::Path) -> std::path::PathBuf {
    match std::fs::read_link(path) {
        Ok(target) => target,
        Err(_) => path.to_path_buf(),
    }
}

#[cfg(test)]
mod tests {
    use super::{
        add_tokens, codex_feature_enabled, codex_model_catalog_arg, codex_plugins_enabled,
        mocked_turn_tokens, token_usage_frame,
    };

    /// The usage notification the mock app-servers send is Codex's own: its
    /// params validate against the schema codex-cli generates for
    /// `ThreadTokenUsageUpdatedNotification`, and its counts are the ones
    /// MOCK_STDOUT carries.
    #[test]
    fn the_mocked_usage_notification_speaks_codex_s_schema() {
        let schema: serde_json::Value = serde_json::from_str(include_str!(
            "../fixtures/codex-thread-token-usage.schema.json"
        ))
        .unwrap();
        let validator = jsonschema::validator_for(&schema).unwrap();
        let stdout = r#"{"type":"turn.completed","usage":{"input_tokens":10,"cached_input_tokens":4,"output_tokens":2}}"#;
        let turn = mocked_turn_tokens(stdout).expect("the stdout carries usage");
        assert_eq!(turn, [10, 4, 2]);
        let total = add_tokens(turn, turn);
        let frame = token_usage_frame("th", "tu", total, turn);
        assert_eq!(frame["method"], "thread/tokenUsage/updated");
        let errors: Vec<String> = validator
            .iter_errors(&frame["params"])
            .map(|error| error.to_string())
            .collect();
        assert!(errors.is_empty(), "{errors:?}: {frame}");
        assert_eq!(frame["params"]["tokenUsage"]["total"]["inputTokens"], 20);
        assert_eq!(add_tokens([u64::MAX, 0, 0], [1, 0, 0])[0], u64::MAX);
        assert_eq!(mocked_turn_tokens(r#"{"result":"no usage"}"#), None);
    }

    fn argv(args: &[&str]) -> Vec<String> {
        args.iter().map(|arg| (*arg).to_string()).collect()
    }

    #[test]
    fn a_catalog_path_decodes_back_from_the_toml_oneharness_writes_it_as() {
        // Encoded as `domain::harness::codex_model_catalog_setting` encodes it:
        // the path as a TOML string, whatever it holds.
        for path in [
            "/state/oneharness/codex-model-catalog/0f.json",
            r"C:\Users\a b\AppData\Local\oneharness\0f.json",
            "/tmp/it's \"quoted\"\tand\u{e9}\u{1f600}.json",
            "/tmp/a line\nbreak.json",
        ] {
            let setting = format!(
                "model_catalog_json={}",
                toml::Value::String(path.to_string())
            );
            let args = argv(&["exec", "-c", &setting, "go"]);
            assert_eq!(codex_model_catalog_arg(&args).as_deref(), Some(path));
        }
        // A literal string, a value that is no TOML (raw text, as Codex reads
        // it), the last setting winning, and none at all.
        for (args, want) in [
            (
                &["exec", "-c", "model_catalog_json='C:\\x\\y.json'"][..],
                Some(r"C:\x\y.json"),
            ),
            (
                &["exec", "-c", "model_catalog_json=/a b/c.json"],
                Some("/a b/c.json"),
            ),
            (
                &[
                    "exec",
                    "-c",
                    "model_catalog_json=\"/a\"",
                    "-c",
                    "model_catalog_json=\"/b\"",
                ],
                Some("/b"),
            ),
            (&["exec", "-c", "analytics.enabled=false"], None),
        ] {
            assert_eq!(
                codex_model_catalog_arg(&argv(args)).as_deref(),
                want,
                "{args:?}"
            );
        }
    }

    #[test]
    fn codex_plugins_resolve_by_codexs_measured_precedence() {
        // The rows `oh_codex_feature_flag_order` asks real codex, from the one
        // matrix both read.
        let matrix: serde_json::Value =
            serde_json::from_str(include_str!("../fixtures/codex-feature-flag-order.json"))
                .expect("the codex plugins matrix is JSON");
        let rows = matrix["rows"].as_array().expect("rows");
        assert!(rows.len() >= 12, "{rows:?}");
        for row in rows {
            let mut args = argv(&["exec"]);
            args.extend(
                row["args"]
                    .as_array()
                    .expect("args")
                    .iter()
                    .map(|arg| arg.as_str().expect("an arg is text").to_string()),
            );
            let want = row["plugins"].as_bool().expect("plugins is a bool");
            assert_eq!(codex_plugins_enabled(&args), want, "{args:?}");
        }
        // Other features, and other spellings, leave it alone.
        for (args, want) in [
            (
                &["exec", "--disable", "apps", "-c", "features.hooks=false"][..],
                true,
            ),
            (
                &["exec", "--disable", "plugins", "--enable", "hooks"],
                false,
            ),
        ] {
            assert_eq!(codex_plugins_enabled(&argv(args)), want, "{args:?}");
        }
    }

    #[test]
    fn codex_apps_resolve_by_the_same_precedence() {
        // `codex features list` gives `apps` the plugins rows' answers with the
        // feature name swapped (measured on codex-cli 0.159.2), and neither
        // feature's toggles move the other.
        let matrix: serde_json::Value =
            serde_json::from_str(include_str!("../fixtures/codex-feature-flag-order.json"))
                .expect("the codex plugins matrix is JSON");
        for row in matrix["rows"].as_array().expect("rows") {
            let mut args = argv(&["exec"]);
            args.extend(row["args"].as_array().expect("args").iter().map(|arg| {
                arg.as_str()
                    .expect("an arg is text")
                    .replace("plugins", "apps")
            }));
            let want = row["plugins"].as_bool().expect("plugins is a bool");
            assert_eq!(codex_feature_enabled(&args, "apps"), want, "{args:?}");
            assert!(codex_plugins_enabled(&args), "{args:?}");
        }
    }
}
