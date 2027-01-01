"""The thread-open budget's one command: seconds until a resumed thread is open.

    thread_open_budget.py                  the figure, as onebudgetspec reads it
    thread_open_budget.py --not-measured   exit 0 when nothing was to be measured here

It measures nothing itself: `thread_open_workload.py`, this project's `measure`
target, runs the turns and writes the record (`thread_open_record.py`) this
reads. The figure is the slowest turn's time from its `started_at` to Codex
answering that the thread is open.
"""

from __future__ import annotations

import argparse
import json
import os
import sys
from pathlib import Path
from typing import NamedTuple

from thread_open_record import TELEMETRY, Incomplete, Record, Turn, decode


class Figure(NamedTuple):
    """What the budget reports: the seconds, and the detail onebudgetspec shows."""

    seconds: float
    detail: str


def read(path: Path) -> object:
    if not path.is_file():
        raise Incomplete(
            f"no thread-open record at {path}; run the codex-thread-open:measure target"
        )
    try:
        return json.loads(path.read_text(encoding="utf-8"))
    except ValueError as error:
        raise Incomplete(f"{path} is not JSON: {error}") from error


def describe(number: int, turn: Turn) -> str:
    return (
        f"turn {number}: server ready {turn.server_ready_ms / 1000:.3f}s, "
        f"request sent {turn.thread_open_sent_ms / 1000:.3f}s, "
        f"thread open {turn.thread_opened_ms / 1000:.3f}s"
    )


def figure(record: Record) -> Figure:
    slowest = max(record.turns, key=lambda turn: turn.thread_opened_ms)
    step, seconds = max(slowest.steps().items(), key=lambda item: item[1])
    held = record.workload
    load = ", ".join(f"{value:.2f}" for value in record.load_average)
    detail = (
        f"slowest: turn {record.turns.index(slowest) + 1}, which waited longest for {step} "
        f"({seconds:.3f}s); "
        + "; ".join(describe(n, turn) for n, turn in enumerate(record.turns, 1))
        + f"; thread of {held.thread_bytes / 1e6:.1f} MB behind {held.generations} compactions, "
        f"inheriting {held.inherited_records} records, beside {held.state_bytes / 1e6:.0f} MB; "
        f"load average {load}; {record.codex_version}"
    )
    return Figure(slowest.thread_opened_ms / 1000, detail)


def main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--not-measured", action="store_true")
    parser.add_argument("--file", type=Path, default=TELEMETRY, help="read this record instead")
    args = parser.parse_args(argv)
    try:
        raw = read(args.file)
        if args.not_measured:
            reason = raw.get("not_measured") if isinstance(raw, dict) else None
            if reason is None or os.environ.get("OH_THREAD_OPEN_REQUIRED") == "1":
                return 1
            print(f"codex-thread-open: nothing was measured, so nothing is checked: {reason}")
            return 0
        value, detail = figure(decode(raw))
    except Incomplete as error:
        print(f"thread_open_budget: {error}", file=sys.stderr)
        return 1
    result = os.environ.get("ONEBUDGETSPEC_RESULT", "")
    if result:
        Path(result).write_text(json.dumps({"value": value, "detail": detail}), encoding="utf-8")
    else:
        print(f"{value:.3f}\n{detail}")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
