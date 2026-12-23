#!/usr/bin/env bash
# One measurement of the judge image-delivery spike; see measure.py's docstring.
#   spikes/judge-image-delivery/measure.sh trial --harness codex --path judge --reps 5 --out codex-judge.json
set -euo pipefail
here=$(CDPATH='' cd -- "$(dirname -- "$0")" && pwd -P)
exec uv run --quiet --no-project --with pillow --with zstandard python "$here/measure.py" "$@"
