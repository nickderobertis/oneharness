#!/usr/bin/env bash
#
# Install the Python SDK's declared minimum interpreter into a virtualenv and
# put it first on the release job's PATH.
#
#   scripts/python-sdk-floor.sh <venv-dir> [pyproject.toml]
#
# The floor is the SDK's own `requires-python = ">=X.Y"`, never restated in a
# workflow, so the published SDK is verified on exactly the oldest Python it
# claims to support. uv installs it as a managed python-build-standalone build
# because actions/setup-python offers only what the runner image's manifest
# lists, and Ubuntu 26.04's dropped 3.9. The venv is seeded so `pip` resolves to
# the same interpreter. Its bin directory is appended to `$GITHUB_PATH` when
# that is set (later steps see it first), and printed on stdout either way.
#
# Exits non-zero, naming the file, when the floor cannot be read, uv fails, or
# the interpreter it produced is not the floor.
set -euo pipefail

if [ "$#" -lt 1 ] || [ "$#" -gt 2 ] || [ -z "$1" ]; then
  echo "usage: scripts/python-sdk-floor.sh <venv-dir> [pyproject.toml]" >&2
  exit 2
fi
venv="$1"
pyproject="${2:-python/oneharness-sdk/pyproject.toml}"

if [ ! -f "$pyproject" ]; then
  echo "python-sdk-floor: $pyproject does not exist." >&2
  echo "  fix: pass the SDK's pyproject.toml, or run from the repository root." >&2
  exit 1
fi

floor="$(sed -n 's/^requires-python = ">=\([0-9][0-9.]*\)"$/\1/p' "$pyproject")"
if [ -z "$floor" ]; then
  echo "python-sdk-floor: no 'requires-python = \">=X.Y\"' line in $pyproject to read the SDK's minimum Python from." >&2
  echo "  fix: declare the floor in that form, or teach this script the new form." >&2
  exit 1
fi

if ! uv venv --seed --python "$floor" --managed-python "$venv"; then
  echo "python-sdk-floor: uv could not create a Python $floor virtualenv at $venv (from $pyproject)." >&2
  exit 1
fi

bin="$venv/bin"
actual="$("$bin/python" -c 'import sys; print("%d.%d.%d" % sys.version_info[:3])')" || {
  echo "python-sdk-floor: $bin/python did not run after uv created it." >&2
  exit 1
}
case "$actual." in
  "$floor."*) ;;
  *)
    echo "python-sdk-floor: uv produced Python $actual at $bin/python, not the declared floor $floor ($pyproject)." >&2
    exit 1
    ;;
esac
if [ ! -x "$bin/pip" ]; then
  echo "python-sdk-floor: $bin/pip is missing; the venv was not seeded with pip." >&2
  exit 1
fi

if [ -n "${GITHUB_PATH:-}" ]; then
  echo "$bin" >>"$GITHUB_PATH"
fi
echo "$bin"
