# auth-writes spike probe (throwaway)

Measurement harness for the spike `spike-harness-auth-writes` of the plan
`confidentiality-domains-hidden-node-history`. Not part of any gate and not an
Nx project; nothing here is meant to land as product code.

One command runs one real turn of a harness under strace, with its config
directory (`CLAUDE_CONFIG_DIR` / `CODEX_HOME`) and `TMPDIR` routed into one
fresh temporary root, and prints JSON: the credential report, the
init-versus-model-connection ordering, and every write outside the root.

    python3 -I explore/auth-writes/probe.py --harness claude --credential api-key
    python3 -I explore/auth-writes/probe.py --harness codex  --credential subscription --tool-call

`--help` lists the rest (`--credential none|subscription|api-key|both`,
`--extra-env K=V` with `{root}` expansion, `--prompt-pad BYTES`,
`--codex-store-key`, `--openai-key-env`, `--capture-dir`). The Claude API key is
read from `~/ai-orchestrator/.env`; subscription mode copies the host login with
its refresh token blanked, so a probe can never rotate the host's login.

**Codex API-key deliveries** (spike `spike-codex-api-key`): one real
`codex exec --json` turn with `CODEX_HOME`, `TMPDIR` and
`XDG_{CONFIG,DATA,STATE,CACHE}_HOME` routed into one fresh root, the key
(`OPENAI_API_KEY` from `--env-file`, given only to the child) delivered as
`CODEX_API_KEY` (`env`) or by `codex login --with-api-key` into the routed
`CODEX_HOME` with `forced_login_method = "api"` and
`cli_auth_credentials_store = "file"` (`login`, the login itself traced too):

    python3 -I explore/auth-writes/probe.py --harness codex --credential api-key --codex-delivery login --model gpt-5-nano
    python3 -I explore/auth-writes/probe.py --harness codex --credential api-key --codex-delivery env --invalid-key
    python3 -I explore/auth-writes/probe.py --harness codex --credential subscription --predicate-only

The report adds `pre_spawn_predicate` (evaluated on the routed state before
spawning), `codex_delivery` (the login's output and writes) and the turn's
usage; `--predicate-only` evaluates the predicate without any turn, and
`--codex-config K=V` passes `-c K=V` (e.g. `analytics.enabled=false`).
Captures: `codex-delivery-*` and `predicate-*`.

`captures/` holds, per run, the harness's raw stdout (`*.stdout.jsonl`: Claude's
`system`/`init` event and Codex's `thread.started` stream, for replay through a
mock harness) and the probe's JSON report (`*.report.json`), with the API key and
the account email redacted.

`seal-bench/` times sealing and opening a ~20 MB JSONL transcript line by line
with `chacha20poly1305` (XChaCha20-Poly1305) and `aes-gcm`:

    cd explore/auth-writes/seal-bench && cargo run --release -- 3
