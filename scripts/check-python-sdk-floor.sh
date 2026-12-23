#!/usr/bin/env bash
# Drive scripts/python-sdk-floor.sh — the release's verify-python-sdk install of
# the SDK's minimum Python — through a stand-in `uv`: the floor is read from the
# SDK's real pyproject.toml, the venv it makes is what `python`/`pip` resolve to
# once GITHUB_PATH is applied, and a missing floor, a failing uv, a wrong or
# broken interpreter, a venv without pip and an unwritable GITHUB_PATH each
# refuse loudly instead of verifying on some other Python.
set -euo pipefail

fail() {
  echo "check-python-sdk-floor: $1" >&2
  echo "  Next: re-run with 'bash -x scripts/check-python-sdk-floor.sh'. The stand-in uv records its arguments in \$tmp/calls — a broken assertion here means the release verifies the published SDK on a Python it does not declare as its floor, or fails before verifying anything." >&2
  exit 1
}

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)" || fail "could not resolve the repository root"
cd "$root" || fail "could not enter the repository root $root"

tmp="$(mktemp -d)" || fail "could not create a scratch directory"
trap 'rm -rf "$tmp" || echo "check-python-sdk-floor: could not remove scratch $tmp; delete it by hand" >&2' EXIT
mkdir -p "$tmp/bin" || fail "could not create $tmp/bin"

# Write a fixture file, failing the suite (not just this line) if it cannot.
write() {
  printf '%b' "$2" >"$1" || fail "could not write $1"
}

# A uv that records its argv and makes a venv whose python reports
# STUB_PY_VERSION (default: the requested --python), or cannot run at all
# (STUB_PY_BROKEN), and whose pip exists unless STUB_NO_PIP; or fails like a uv
# that could not download the interpreter (STUB_UV_FAILS).
cat >"$tmp/bin/uv" <<'STUB' || fail "could not write the stand-in uv"
#!/usr/bin/env bash
set -euo pipefail
die() { echo "stub uv: $1" >&2; exit 70; }
printf 'uv %s\n' "$*" >>"$CALL_LOG" || die "could not record argv in $CALL_LOG"
if [ -n "${STUB_UV_FAILS:-}" ]; then
  echo "error: No download found for request: cpython-$4" >&2
  exit 2
fi
[ "$1 $2 $3" = "venv --seed --python" ] || { echo "stub uv: unexpected argv: $*" >&2; exit 64; }
requested="$4"
venv="${!#}"
version="${STUB_PY_VERSION:-$requested.18}"
mkdir -p "$venv/bin" || die "could not create $venv/bin"
if [ -n "${STUB_PY_BROKEN:-}" ]; then
  printf '#!/usr/bin/env bash\necho "error while loading shared libraries" >&2\nexit 127\n' >"$venv/bin/python" ||
    die "could not write $venv/bin/python"
else
  printf '#!/usr/bin/env bash\necho %s\n' "$version" >"$venv/bin/python" ||
    die "could not write $venv/bin/python"
fi
chmod +x "$venv/bin/python" || die "could not make $venv/bin/python executable"
if [ -z "${STUB_NO_PIP:-}" ]; then
  printf '#!/usr/bin/env bash\necho "pip from %s"\n' "$venv" >"$venv/bin/pip" ||
    die "could not write $venv/bin/pip"
  chmod +x "$venv/bin/pip" || die "could not make $venv/bin/pip executable"
fi
STUB
chmod +x "$tmp/bin/uv" || fail "could not make the stand-in uv executable"

export CALL_LOG="$tmp/calls"
stub_path="$tmp/bin:$PATH"

# The SDK's floor read independently of the script's sed, so the two must agree.
sdk_pyproject=python/oneharness-sdk/pyproject.toml
declared="$(awk -F'"' '/^requires-python/ { print $2 }' "$sdk_pyproject")" ||
  fail "could not read $sdk_pyproject"
declared="${declared#>=}"
[ -n "$declared" ] || fail "could not read requires-python from $sdk_pyproject independently"

write "$CALL_LOG" ''
gh_path="$tmp/github_path"
write "$gh_path" ''
venv="$tmp/floor"
out="$(PATH="$stub_path" GITHUB_PATH="$gh_path" bash scripts/python-sdk-floor.sh "$venv" 2>"$tmp/err")" ||
  fail "the real SDK pyproject failed: $(cat "$tmp/err")"
[ "$(cat "$CALL_LOG")" = "uv venv --seed --python $declared --managed-python $venv" ] ||
  fail "uv was not asked for the declared floor $declared: $(cat "$CALL_LOG")"
[ "$out" = "$venv/bin" ] || fail "stdout was '$out', not the venv bin $venv/bin"
[ "$(cat "$gh_path")" = "$venv/bin" ] || fail "GITHUB_PATH got '$(cat "$gh_path")', not $venv/bin"
# A later step's PATH: GITHUB_PATH entries are prepended by the runner.
resolved_python="$(PATH="$(cat "$gh_path"):$PATH" command -v python)" || fail "a later step found no python"
[ "$resolved_python" = "$venv/bin/python" ] || fail "a later step's python resolved to $resolved_python"
resolved_pip="$(PATH="$(cat "$gh_path"):$PATH" command -v pip)" || fail "a later step found no pip"
[ "$resolved_pip" = "$venv/bin/pip" ] || fail "a later step's pip resolved to $resolved_pip"

out="$(PATH="$stub_path" env -u GITHUB_PATH bash scripts/python-sdk-floor.sh "$tmp/local" 2>"$tmp/err")" ||
  fail "a run without GITHUB_PATH failed: $(cat "$tmp/err")"
[ "$out" = "$tmp/local/bin" ] || fail "a run without GITHUB_PATH printed '$out'"

# A two-digit minor floor is passed through whole, and 3.1 is not satisfied by 3.10.
write "$tmp/p310.toml" '[project]\nname = "x"\nrequires-python = ">=3.10"\n'
write "$CALL_LOG" ''
PATH="$stub_path" env -u GITHUB_PATH bash scripts/python-sdk-floor.sh "$tmp/v310" "$tmp/p310.toml" >/dev/null 2>"$tmp/err" ||
  fail "a >=3.10 floor failed: $(cat "$tmp/err")"
grep -q -- '--python 3.10 ' "$CALL_LOG" || fail "a >=3.10 floor asked uv for: $(cat "$CALL_LOG")"

expect_refusal() {
  local name="$1" pattern="$2"
  shift 2
  write "$CALL_LOG" ''
  if PATH="$stub_path" env -u GITHUB_PATH "$@" >"$tmp/out" 2>"$tmp/err"; then
    fail "$name: exited 0 (stdout: $(cat "$tmp/out"))"
  fi
  grep -q -- "$pattern" "$tmp/err" || fail "$name: stderr lacks '$pattern': $(cat "$tmp/err")"
}

expect_refusal "no arguments" "usage:" bash scripts/python-sdk-floor.sh
expect_refusal "empty venv dir" "usage:" bash scripts/python-sdk-floor.sh ""
expect_refusal "excess arguments" "usage:" bash scripts/python-sdk-floor.sh a b c
[ ! -s "$CALL_LOG" ] || fail "a usage error ran uv anyway: $(cat "$CALL_LOG")"

write "$tmp/nofloor.toml" '[project]\nname = "x"\n'
expect_refusal "missing floor" "no 'requires-python" \
  bash scripts/python-sdk-floor.sh "$tmp/v1" "$tmp/nofloor.toml"
[ ! -s "$CALL_LOG" ] || fail "missing floor: uv ran anyway: $(cat "$CALL_LOG")"

write "$tmp/bounded.toml" '[project]\nrequires-python = ">=3.9,<4"\n'
expect_refusal "unreadable floor form" "teach this script the new form" \
  bash scripts/python-sdk-floor.sh "$tmp/v2" "$tmp/bounded.toml"

expect_refusal "absent pyproject" "does not exist" \
  bash scripts/python-sdk-floor.sh "$tmp/v3" "$tmp/absent.toml"

# An unreadable pyproject; root reads through mode 000, so only where it bites.
write "$tmp/locked.toml" 'requires-python = ">=3.9"\n'
chmod 000 "$tmp/locked.toml" || fail "could not lock $tmp/locked.toml"
if ! cat "$tmp/locked.toml" >/dev/null 2>&1; then
  expect_refusal "unreadable pyproject" "could not read $tmp/locked.toml" \
    bash scripts/python-sdk-floor.sh "$tmp/v3b" "$tmp/locked.toml"
fi

expect_refusal "uv failure" "uv could not create a Python $declared" \
  env STUB_UV_FAILS=1 bash scripts/python-sdk-floor.sh "$tmp/v4"

expect_refusal "wrong interpreter" "not the declared floor $declared" \
  env STUB_PY_VERSION=3.12.1 bash scripts/python-sdk-floor.sh "$tmp/v5"

write "$tmp/p31.toml" 'requires-python = ">=3.1"\n'
expect_refusal "3.10 for a 3.1 floor" "not the declared floor 3.1 " \
  env STUB_PY_VERSION=3.10.2 bash scripts/python-sdk-floor.sh "$tmp/v5b" "$tmp/p31.toml"

expect_refusal "broken interpreter" "did not run after uv created it" \
  env STUB_PY_BROKEN=1 bash scripts/python-sdk-floor.sh "$tmp/v6"

expect_refusal "venv without pip" "pip is missing" \
  env STUB_NO_PIP=1 bash scripts/python-sdk-floor.sh "$tmp/v7"

mkdir -p "$tmp/not-a-file" || fail "could not create $tmp/not-a-file"
expect_refusal "unwritable GITHUB_PATH" "could not append" \
  env GITHUB_PATH="$tmp/not-a-file" bash scripts/python-sdk-floor.sh "$tmp/v8"
