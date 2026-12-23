#!/usr/bin/env bash
# Drive scripts/python-sdk-floor.sh — the release's verify-python-sdk install of
# the SDK's minimum Python — through a stand-in `uv`: the floor is read from the
# SDK's real pyproject.toml, the venv it makes is what `python`/`pip` resolve to
# once GITHUB_PATH is applied, and a missing floor, a failing uv, or a wrong
# interpreter each refuse loudly instead of verifying on some other Python.
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$root"

tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT
mkdir -p "$tmp/bin"

fail() {
  echo "check-python-sdk-floor: $1" >&2
  echo "  Next: re-run with 'bash -x scripts/check-python-sdk-floor.sh'. The stand-in uv records its arguments in \$tmp/calls — a broken assertion here means the release verifies the published SDK on a Python it does not declare as its floor, or fails before verifying anything." >&2
  exit 1
}

# A uv that records its argv and makes a venv whose python reports
# STUB_PY_VERSION (default: the requested --python) and whose pip exists, or
# fails like a uv that could not download the interpreter.
cat >"$tmp/bin/uv" <<'STUB'
#!/usr/bin/env bash
set -euo pipefail
printf 'uv %s\n' "$*" >>"$CALL_LOG"
if [ -n "${STUB_UV_FAILS:-}" ]; then
  echo "error: No download found for request: cpython-$4" >&2
  exit 2
fi
[ "$1 $2 $3" = "venv --seed --python" ] || { echo "stub uv: unexpected argv: $*" >&2; exit 64; }
requested="$4"
venv="${!#}"
version="${STUB_PY_VERSION:-$requested.18}"
mkdir -p "$venv/bin"
printf '#!/usr/bin/env bash\necho %s\n' "$version" >"$venv/bin/python"
printf '#!/usr/bin/env bash\necho "pip from %s"\n' "$venv" >"$venv/bin/pip"
chmod +x "$venv/bin/python" "$venv/bin/pip"
STUB
chmod +x "$tmp/bin/uv"

export CALL_LOG="$tmp/calls"
stub_path="$tmp/bin:$PATH"

# The SDK's floor read independently of the script's sed, so the two must agree.
sdk_pyproject=python/oneharness-sdk/pyproject.toml
declared="$(awk -F'"' '/^requires-python/ { print $2 }' "$sdk_pyproject")"
declared="${declared#>=}"
[ -n "$declared" ] || fail "could not read requires-python from $sdk_pyproject independently"

# Happy path: the real SDK pyproject, as the release job runs it.
: >"$CALL_LOG"
gh_path="$tmp/github_path"
: >"$gh_path"
venv="$tmp/floor"
out="$(PATH="$stub_path" GITHUB_PATH="$gh_path" bash scripts/python-sdk-floor.sh "$venv" 2>"$tmp/err")" ||
  fail "the real SDK pyproject failed: $(cat "$tmp/err")"
[ "$(cat "$CALL_LOG")" = "uv venv --seed --python $declared --managed-python $venv" ] ||
  fail "uv was not asked for the declared floor $declared: $(cat "$CALL_LOG")"
[ "$out" = "$venv/bin" ] || fail "stdout was '$out', not the venv bin $venv/bin"
[ "$(cat "$gh_path")" = "$venv/bin" ] || fail "GITHUB_PATH got '$(cat "$gh_path")', not $venv/bin"
# A later step's PATH: GITHUB_PATH entries are prepended by the runner.
resolved_python="$(PATH="$(cat "$gh_path"):$PATH" command -v python)"
[ "$resolved_python" = "$venv/bin/python" ] || fail "a later step's python resolved to $resolved_python"
resolved_pip="$(PATH="$(cat "$gh_path"):$PATH" command -v pip)"
[ "$resolved_pip" = "$venv/bin/pip" ] || fail "a later step's pip resolved to $resolved_pip"

# Without GITHUB_PATH (a local run) the bin directory is still printed.
out="$(PATH="$stub_path" env -u GITHUB_PATH bash scripts/python-sdk-floor.sh "$tmp/local" 2>"$tmp/err")" ||
  fail "a run without GITHUB_PATH failed: $(cat "$tmp/err")"
[ "$out" = "$tmp/local/bin" ] || fail "a run without GITHUB_PATH printed '$out'"

# A two-digit minor floor is passed through whole, not truncated.
printf '[project]\nname = "x"\nrequires-python = ">=3.10"\n' >"$tmp/p310.toml"
: >"$CALL_LOG"
PATH="$stub_path" env -u GITHUB_PATH bash scripts/python-sdk-floor.sh "$tmp/v310" "$tmp/p310.toml" >/dev/null 2>"$tmp/err" ||
  fail "a >=3.10 floor failed: $(cat "$tmp/err")"
grep -q -- '--python 3.10 ' "$CALL_LOG" || fail "a >=3.10 floor asked uv for: $(cat "$CALL_LOG")"

# Refusals: each exits non-zero with a message naming what is wrong.
expect_refusal() {
  local name="$1" pattern="$2"
  shift 2
  : >"$CALL_LOG"
  if PATH="$stub_path" env -u GITHUB_PATH "$@" >"$tmp/out" 2>"$tmp/err"; then
    fail "$name: exited 0 (stdout: $(cat "$tmp/out"))"
  fi
  grep -q -- "$pattern" "$tmp/err" || fail "$name: stderr lacks '$pattern': $(cat "$tmp/err")"
}

printf '[project]\nname = "x"\n' >"$tmp/nofloor.toml"
expect_refusal "missing floor" "no 'requires-python" \
  bash scripts/python-sdk-floor.sh "$tmp/v1" "$tmp/nofloor.toml"
[ ! -s "$CALL_LOG" ] || fail "missing floor: uv ran anyway: $(cat "$CALL_LOG")"

printf '[project]\nrequires-python = ">=3.9,<4"\n' >"$tmp/bounded.toml"
expect_refusal "unreadable floor form" "teach this script the new form" \
  bash scripts/python-sdk-floor.sh "$tmp/v2" "$tmp/bounded.toml"

expect_refusal "absent pyproject" "does not exist" \
  bash scripts/python-sdk-floor.sh "$tmp/v3" "$tmp/absent.toml"

expect_refusal "uv failure" "uv could not create a Python $declared" \
  env STUB_UV_FAILS=1 bash scripts/python-sdk-floor.sh "$tmp/v4"

expect_refusal "wrong interpreter" "not the declared floor $declared" \
  env STUB_PY_VERSION=3.12.1 bash scripts/python-sdk-floor.sh "$tmp/v5"

expect_refusal "no arguments" "usage:" bash scripts/python-sdk-floor.sh
