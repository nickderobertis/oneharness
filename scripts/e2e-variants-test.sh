#!/usr/bin/env bash
# Hermetic boundary coverage for e2e-variants.sh; no provider API is contacted.
# llmlint: ignore-file[e2e_not_mocked] This deterministic test drives the real built oneharness CLI and the complete live-variants shell workflow. Only paid model-provider processes are replaced by the repository's shipped subprocess double, which is necessary to exercise provider failure and malformed-report recovery paths reliably without credentials, network calls, or billable CI; scripts/e2e-variants.sh remains the separate real-provider drift alarm.
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT
mkdir -p "$tmp/bin"
mkdir -p "$tmp/live"
mkdir -p "$tmp/state" || {
  echo "e2e-variants-test: cannot create $tmp/state; check temporary-directory permissions and free disk space" >&2
  exit 1
}
state="$tmp/state"
if [ "${OS:-}" = Windows_NT ]; then
  state="$(cygpath -m "$state")" || {
    echo "e2e-variants-test: cannot convert $tmp/state; verify Git Bash cygpath is installed and accepts that path" >&2
    exit 1
  }
fi

fail() {
  echo "e2e-variants-test: $1; rerun with 'bash -x scripts/e2e-variants-test.sh' to inspect the failing boundary" >&2
  exit 1
}

assert_contains() {
  local file="$1" pattern="$2" description="$3"
  grep -q "$pattern" "$file" ||
    fail "$description; inspect the captured output by running: bash -x scripts/e2e-variants-test.sh"
}

resolve_executable() {
  local path="$1"
  if [ -x "$path" ]; then
    printf '%s' "$path"
  elif [ -x "$path.exe" ]; then
    printf '%s' "$path.exe"
  else
    return 1
  fi
}

oh="$(resolve_executable "$root/target/debug/oneharness" || true)"
mock="$(resolve_executable "$root/target/debug/oneharness-mock-harness" || true)"
[ -x "$oh" ] || fail "built oneharness binary is missing; run 'just check' and retry"
[ -x "$mock" ] ||
  fail "provider subprocess double is missing; run 'just check' and retry"

# The real oneharness process launches these provider-boundary adapters. Each
# adapter delegates to the repository's shipped subprocess double with the
# provider's real output shape, derived from the prompt oneharness delivered.
if [ "${OS:-}" = "Windows_NT" ]; then
  provider="$tmp/bin/e2e-variants-provider-double.sh"
  cp "$root/scripts/e2e-variants-provider-double.sh" "$provider"
  chmod +x "$provider"
  bash_windows="$(cygpath -w "$(command -v bash)")"
  provider_windows="$(cygpath -w "$provider")"
  for tool in claude codex; do
    # Git Bash's command lookup needs an extensionless executable, while
    # the native Rust child lookup selects the PATHEXT-backed .cmd shim.
    cp "$provider" "$tmp/bin/$tool"
    chmod +x "$tmp/bin/$tool"
    printf '@"%s" "%s" "--provider-tool=%s" %%*\r\n' \
      "$bash_windows" "$provider_windows" "$tool" >"$tmp/bin/$tool.cmd"
  done
else
  for tool in claude codex; do
    cp "$root/scripts/e2e-variants-provider-double.sh" "$tmp/bin/$tool"
    chmod +x "$tmp/bin/$tool"
  done
fi

common_env=(
  PATH="$tmp/bin:$PATH"
  ONEHARNESS_BIN="$oh"
  OH_E2E_PROVIDER_DOUBLE="$mock"
  TMPDIR="$tmp/live"
  XDG_STATE_HOME="$state"
  LOCALAPPDATA="$state"
  ANTHROPIC_API_KEY="test-anthropic-material"
  OPENAI_API_KEY="test-openai-material"
  OH_E2E_VARIANTS_API_ONLY=1
  OH_E2E_VARIANTS_CORE_ONLY=1
  OH_E2E_TELEMETRY_DIR="$tmp/telemetry"
  # The recorder's portable fallback: these journeys are about the variants,
  # and measuring namespaces are tools/network-telemetry's to exercise.
  OH_E2E_OS=unmeasured
)

for selector in OH_E2E_VARIANTS_RUN_OPENCODE OH_E2E_VARIANTS_RUN_QWEN; do
  if env "${common_env[@]}" "$selector=invalid" \
    bash "$root/scripts/e2e-variants.sh" >"$tmp/selector.out" 2>"$tmp/selector.err"; then
    fail "invalid $selector value unexpectedly succeeded"
  fi
  assert_contains "$tmp/selector.err" \
    'OH_E2E_VARIANTS_RUN_OPENCODE and OH_E2E_VARIANTS_RUN_QWEN must each be 0 or 1' \
    "invalid $selector value omitted its validation diagnostic"
done

evidence="$tmp/evidence.log"
if ! env "${common_env[@]}" OH_E2E_EVIDENCE_FILE="$evidence" \
  bash "$root/scripts/e2e-variants.sh" >"$tmp/success.out" 2>"$tmp/success.err"; then
  fail "successful boundary run failed: $(tail -1 "$tmp/success.err")"
fi
assert_contains "$evidence" 'IDENTITY claude-code:apikey' \
  "successful run omitted Claude API identity evidence"
assert_contains "$evidence" 'ASSERT fallback: first_failure_kind=auth' \
  "successful run omitted same-harness fallback evidence"
assert_contains "$tmp/success.err" 'live variants: ok' \
  "successful run omitted its completion diagnostic"
[ ! -s "$tmp/success.out" ] ||
  fail "successful live workflow wrote unexpected stdout; keep machine-readable evidence in OH_E2E_EVIDENCE_FILE"

env "${common_env[@]}" OH_E2E_EVIDENCE=1 \
  bash "$root/scripts/e2e-variants.sh" >"$tmp/legacy.out" 2>"$tmp/legacy.err"
assert_contains "$tmp/legacy.out" 'IDENTITY claude-code:apikey' \
  "legacy OH_E2E_EVIDENCE mode omitted its sanitized stdout evidence"

if env "${common_env[@]}" OH_E2E_EVIDENCE_FILE=$'bad\npath' \
  bash "$root/scripts/e2e-variants.sh" >"$tmp/path.out" 2>"$tmp/path.err"; then
  fail "multiline evidence target unexpectedly succeeded"
fi
assert_contains "$tmp/path.err" 'must be a single-line file path' \
  "multiline evidence target omitted its validation diagnostic"

if env "${common_env[@]}" OH_E2E_EVIDENCE_FILE="$tmp/bin" \
  bash "$root/scripts/e2e-variants.sh" >"$tmp/path.out" 2>"$tmp/path.err"; then
  fail "directory evidence target unexpectedly succeeded"
fi
assert_contains "$tmp/path.err" 'remove the non-file target or choose a new file path' \
  "invalid evidence target omitted its recovery action"

touch "$tmp/read-only-evidence"
chmod 400 "$tmp/read-only-evidence"
if env "${common_env[@]}" OH_E2E_EVIDENCE_FILE="$tmp/read-only-evidence" \
  bash "$root/scripts/e2e-variants.sh" >"$tmp/path.out" 2>"$tmp/path.err"; then
  fail "unwritable evidence target unexpectedly succeeded"
fi
assert_contains "$tmp/path.err" 'run chmod u+w on it or choose another path' \
  "unwritable evidence target omitted its recovery action"

if env "${common_env[@]}" OH_E2E_EVIDENCE_FILE="$tmp/missing/evidence.log" \
  bash "$root/scripts/e2e-variants.sh" >"$tmp/path.out" 2>"$tmp/path.err"; then
  fail "missing evidence parent unexpectedly succeeded"
fi
assert_contains "$tmp/path.err" 'create it with mkdir -p' \
  "missing evidence parent omitted its recovery action"

if env "${common_env[@]}" OH_E2E_DOUBLE_VALID_FAILURE=1 \
  bash "$root/scripts/e2e-variants.sh" >"$tmp/report.out" 2>"$tmp/report.err"; then
  fail "nonzero provider report unexpectedly succeeded"
fi
assert_contains "$tmp/report.err" 'exited nonzero (status=nonzero exit_code=7' \
  "valid nonzero report omitted its structured status diagnostic"

if env "${common_env[@]}" \
  ONEHARNESS_BIN="$root/scripts/e2e-variants-invalid-report-double.sh" \
  bash "$root/scripts/e2e-variants.sh" >"$tmp/failure.out" 2>"$tmp/failure.err"; then
  fail "invalid provider report unexpectedly succeeded"
fi
assert_contains "$tmp/failure.err" 'before producing a valid report' \
  "invalid provider report omitted its exit diagnostic"

if env "${common_env[@]}" OH_E2E_VARIANTS_API_ONLY= \
  OH_CLAUDE_CONFIG_A="$tmp/missing" OH_CLAUDE_CONFIG_B="$tmp" \
  bash "$root/scripts/e2e-variants.sh" >"$tmp/config.out" 2>"$tmp/config.err"; then
  fail "missing Claude config directory unexpectedly succeeded"
fi
assert_contains "$tmp/config.err" 'must name an existing directory' \
  "missing Claude config directory omitted its validation diagnostic"

if env "${common_env[@]}" OH_E2E_VARIANTS_API_ONLY= \
  OH_CLAUDE_CONFIG_A=$'bad\npath' OH_CLAUDE_CONFIG_B="$tmp" \
  bash "$root/scripts/e2e-variants.sh" >"$tmp/config.out" 2>"$tmp/config.err"; then
  fail "multiline Claude config directory unexpectedly succeeded"
fi
assert_contains "$tmp/config.err" 'must be a non-empty single-line directory path' \
  "multiline Claude config directory omitted its validation diagnostic"

echo "e2e-variants-test: ok"
