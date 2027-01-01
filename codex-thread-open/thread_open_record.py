"""The thread-open workload's record: its one shape, and what makes it whole.

`thread_open_workload.py` writes it and `thread_open_budget.py` reads it. A
figure exists only for a complete record, so both go through `decode`, which
refuses a run that says nothing about the budget: a turn that failed, opened
another thread or lacks an instant, or a thread or lineage not of the size the
budget states.
"""

from __future__ import annotations

from dataclasses import asdict, dataclass
from pathlib import Path
from typing import Any, NewType

ThreadId = NewType("ThreadId", str)

ROOT = Path(__file__).resolve().parents[1]
TELEMETRY = ROOT / "target" / "e2e-telemetry" / "codex-thread-open" / "thread-open.json"

TURNS = 5
GENERATIONS = 60
INHERITED_RECORDS = 20_000
THREAD_BYTES = (4_500_000, 6_000_000)
STATE_BYTES_MAX = 1_000_000_000

INSTANTS = ("server_ready_ms", "thread_open_sent_ms", "thread_opened_ms", "turn_started_ms")


class Incomplete(Exception):
    """Why there is no figure to report."""


@dataclass(frozen=True)
class Workload:
    """What the resumed thread and the state around it held."""

    thread_bytes: int
    generations: int
    inherited_records: int
    state_bytes: int


@dataclass(frozen=True)
class Turn:
    """One measured turn: the `startup` its history record carries."""

    server_ready_ms: int
    thread_open_sent_ms: int
    thread_opened_ms: int
    turn_started_ms: int

    def steps(self) -> dict[str, float]:
        """Seconds each step before the open thread took."""
        return {
            "the server to start and answer initialize": self.server_ready_ms / 1000,
            "the thread request to be sent": (self.thread_open_sent_ms - self.server_ready_ms)
            / 1000,
            "thread/resume to be answered": (self.thread_opened_ms - self.thread_open_sent_ms)
            / 1000,
        }


@dataclass(frozen=True)
class Record:
    codex_version: str
    load_average: tuple[float, ...]
    workload: Workload
    turns: tuple[Turn, ...]


def check_workload(workload: Workload) -> None:
    low, high = THREAD_BYTES
    if not low <= workload.thread_bytes <= high:
        raise Incomplete(
            f"the resumed thread holds {workload.thread_bytes} bytes, not {low} to {high}"
        )
    if workload.generations != GENERATIONS:
        raise Incomplete(
            f"the resumed thread has {workload.generations} generations behind it, not {GENERATIONS}"
        )
    if workload.inherited_records < INHERITED_RECORDS:
        raise Incomplete(
            f"the resumed thread inherits {workload.inherited_records} records, "
            f"fewer than {INHERITED_RECORDS}"
        )
    if workload.state_bytes > STATE_BYTES_MAX:
        raise Incomplete(
            f"the state beside the thread holds {workload.state_bytes} bytes, over 1 GB"
        )


def turn(startup: object, name: str) -> Turn:
    """The turn a `startup` object describes, refused unless whole and in order."""
    if not isinstance(startup, dict):
        raise Incomplete(f"{name} recorded no startup")
    instants: list[int] = []
    for instant in INSTANTS:
        value = startup.get(instant)
        if not isinstance(value, int) or isinstance(value, bool) or value < 0:
            raise Incomplete(f"{name} recorded no {instant}")
        instants.append(value)
    if instants != sorted(instants):
        raise Incomplete(f"{name} recorded its instants out of order: {instants}")
    return Turn(*instants)


def encode(record: Record) -> dict[str, Any]:
    return {"schema": 1, **asdict(record)}


def decode(raw: object) -> Record:
    if not isinstance(raw, dict) or raw.get("schema") != 1:
        raise Incomplete("the record is not a thread-open record of schema 1")
    held = raw.get("workload")
    fields = tuple(Workload.__dataclass_fields__)
    if not isinstance(held, dict) or not all(type(held.get(field)) is int for field in fields):
        raise Incomplete("the record does not say what the workload held")
    workload = Workload(**{field: held[field] for field in fields})
    check_workload(workload)
    turns = raw.get("turns")
    if not isinstance(turns, (list, tuple)) or len(turns) != TURNS:
        raise Incomplete(f"the record does not hold {TURNS} turns")
    version, load = raw.get("codex_version"), raw.get("load_average")
    if not isinstance(version, str) or not isinstance(load, (list, tuple)):
        raise Incomplete("the record does not name its Codex and the load it ran under")
    return Record(
        codex_version=version,
        load_average=tuple(float(value) for value in load),
        workload=workload,
        turns=tuple(turn(each, f"turn {n}") for n, each in enumerate(turns, 1)),
    )
