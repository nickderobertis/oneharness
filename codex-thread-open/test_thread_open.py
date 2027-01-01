"""The thread-open workload and its budget command, over a scripted app-server.

The built `oneharness` runs every measured turn for real: its pool, its
dialogue and its history. Only Codex is scripted (`scripted_codex.py`), so each
step can be withheld and each refusal staged, and the thread's records are laid
down in Codex's shape rather than grown by it.
"""

from __future__ import annotations

import json
import os
import subprocess
import sys
import tempfile
import unittest
from collections.abc import Callable, Mapping
from concurrent.futures import ThreadPoolExecutor
from contextlib import redirect_stderr, redirect_stdout
from functools import partial
from io import StringIO
from pathlib import Path
from typing import Any

import thread_open_workload
from thread_open_budget import figure
from thread_open_codex import Model, standing_in
from thread_open_record import (
    GENERATIONS,
    ROOT,
    TURNS,
    Incomplete,
    Record,
    ThreadId,
    Turn,
    decode,
    encode,
    turn,
)
from thread_open_record import Workload as WorkloadHeld
from thread_open_workload import World, measure

HERE = Path(__file__).resolve().parent
ONEHARNESS = ROOT / "target" / "debug" / "oneharness"


def lay_down(
    generations: int = GENERATIONS, records: int = 24_000, size: int = 5_000_000
) -> thread_open_workload.Grow:
    """Codex's records of a session compacted `generations` times."""

    def grow(
        codex: str, home: Path, env: Mapping[str, str], model: Model, thread: ThreadId
    ) -> ThreadId:
        sessions = home / "sessions" / "2026" / "12" / "31"
        sessions.mkdir(parents=True)
        before = None
        for generation in range(generations + 1):
            own = thread if generation == 0 else f"{generation:08d}-0000-7000-8000-000000000000"
            meta: dict[str, Any] = {"id": own}
            if before is not None:
                meta["forked_from_ordinal_exclusive"] = records * generation // generations
                meta["history_base"] = {"thread_id": before}
            last = generation == generations
            filler = "x" * (size if last else 100)
            (sessions / f"rollout-{own}.jsonl").write_text(
                json.dumps({"type": "session_meta", "payload": meta}) + "\n" + filler + "\n"
            )
            before = own
        (home / "lineage-grown").touch()
        return ThreadId(str(before))

    return grow


def run(
    script: dict[str, Any] | None = None, grow: thread_open_workload.Grow | None = None
) -> Record:
    with (
        tempfile.TemporaryDirectory(prefix="oh-open-test-", dir="/tmp") as root,
        standing_in() as model,
    ):
        world = World(
            Path(root),
            str(HERE / "scripted_codex.py"),
            ONEHARNESS,
            model,
            {"CODEX_SCRIPTED": json.dumps(script or {})},
            linger_ms=1_000,
        )
        record = measure(world, grow or lay_down())
        assert model.answered == TURNS + 1, "every turn asked the stand-in, and nothing else did"
        return record


def side_by_side(*cases: Callable[[], None]) -> None:
    """Run cases at once, each in a world of its own; the first failure is raised."""
    with ThreadPoolExecutor(len(cases)) as pool:
        for finished in [pool.submit(case) for case in cases]:
            finished.result()


@unittest.skipUnless(sys.platform == "linux", "the workload runs on Linux")
class Workload(unittest.TestCase):
    def refused(self, why: str, script: dict[str, Any] | None = None, **held: int) -> None:
        with self.assertRaisesRegex(Incomplete, why):
            run(script, lay_down(**held))

    def test_it_records_the_startup_of_five_resumed_turns_on_the_shared_server(self) -> None:
        record = run()
        self.assertEqual(len(record.turns), TURNS)
        self.assertEqual(decode(json.loads(json.dumps(encode(record)))), record)
        seconds, detail = figure(record)
        self.assertEqual(seconds, max(t.thread_opened_ms for t in record.turns) / 1000)
        for said in ("turn 5: server ready", "behind 60 compactions", "codex-cli 0.177.4"):
            self.assertIn(said, detail)

    def test_a_withheld_step_is_in_the_figure_and_named(self) -> None:
        server = "the server to start and answer initialize"
        withheld = {
            "listen": server,
            "initialize": server,
            "thread/resume": "thread/resume to be answered",
        }

        def held(step: str) -> None:
            seconds, detail = figure(run({"hold": {step: 3.5}}))
            self.assertGreaterEqual(seconds, 3.5, step)
            self.assertRegex(
                detail, rf"^slowest: turn 1, which waited longest for {withheld[step]}"
            )

        side_by_side(*(partial(held, step) for step in withheld))

    def test_a_turn_that_says_nothing_about_the_budget_is_refused(self) -> None:
        side_by_side(
            partial(self.refused, "a turn ended", {"refuse": "thread/resume"}),
            partial(self.refused, "turn 1 opened thread other", {"reopen": "other"}),
            partial(self.refused, "turn 1 sent the stand-in no model request", {"silent": True}),
        )

    def test_a_thread_or_lineage_of_another_size_is_refused(self) -> None:
        side_by_side(
            partial(self.refused, r"holds 3000\d+ bytes", size=3_000_000),
            partial(self.refused, "59 generations", generations=59),
            partial(self.refused, "inherits 15000 records", records=15_000),
        )

    def test_an_absent_or_disordered_instant_is_refused(self) -> None:
        whole = {
            "server_ready_ms": 1,
            "thread_open_sent_ms": 1,
            "thread_opened_ms": 2,
            "turn_started_ms": 3,
        }
        self.assertEqual(turn(whole, "turn 1").thread_opened_ms, 2)
        for missing in whole:
            rest = {name: at for name, at in whole.items() if name != missing}
            with self.assertRaisesRegex(Incomplete, f"recorded no {missing}"):
                turn(rest, "turn 1")
        with self.assertRaisesRegex(Incomplete, "out of order"):
            turn({**whole, "server_ready_ms": 9}, "turn 1")
        with self.assertRaisesRegex(Incomplete, "no startup"):
            turn(None, "turn 1")


class BudgetCommand(unittest.TestCase):
    def test_it_hands_onebudgetspec_the_slowest_open_and_prints_it_otherwise(self) -> None:
        quick, slow = Turn(10, 11, 60, 70), Turn(20, 21, 1_250, 1_260)
        held = WorkloadHeld(5_000_000, GENERATIONS, 24_000, 150_000_000)
        record = Record("codex-cli 0.177.4", (1.0, 2.0, 3.0), held, (quick, slow, *[quick] * 3))
        with tempfile.TemporaryDirectory() as scratch:
            file, result = Path(scratch) / "record.json", Path(scratch) / "result.json"
            file.write_text(json.dumps(encode(record)))
            command = [sys.executable, str(HERE / "thread_open_budget.py"), "--file", str(file)]
            env = {**os.environ, "ONEBUDGETSPEC_RESULT": str(result)}
            subprocess.run(command, env=env, check=True)
            reported = json.loads(result.read_text())
            env["ONEBUDGETSPEC_RESULT"] = ""
            printed = subprocess.run(command, env=env, capture_output=True, text=True, check=True)
        self.assertEqual(reported["value"], 1.25)
        self.assertRegex(reported["detail"], "^slowest: turn 2, .*thread/resume to be answered")
        self.assertEqual(printed.stdout, f"1.250\n{reported['detail']}\n")


class WhereNothingIsMeasured(unittest.TestCase):
    def record_file(self) -> Path:
        scratch = tempfile.TemporaryDirectory()
        self.addCleanup(scratch.cleanup)
        return Path(scratch.name) / "record.json"

    def workload(self, record: Path, required: str, codex: str = "no-such-codex") -> int:
        os.environ["OH_THREAD_OPEN_REQUIRED"] = required
        self.addCleanup(os.environ.pop, "OH_THREAD_OPEN_REQUIRED", None)
        with redirect_stdout(StringIO()), redirect_stderr(StringIO()):
            return thread_open_workload.main(["--codex", codex, "--telemetry", str(record)])

    def check(self, record: Path, *args: str) -> subprocess.CompletedProcess[str]:
        command = [sys.executable, str(HERE / "thread_open_budget.py"), "--file", str(record)]
        return subprocess.run([*command, *args], capture_output=True, text=True, check=False)

    def test_a_machine_without_the_pinned_codex_says_so_and_checks_nothing(self) -> None:
        record = self.record_file()
        self.assertEqual(self.workload(record, required=""), 0)
        os.environ.pop("OH_THREAD_OPEN_REQUIRED")
        skipped = self.check(record, "--not-measured")
        self.assertEqual(skipped.returncode, 0, skipped.stderr)
        self.assertIn("nothing was measured", skipped.stdout)

    @unittest.skipUnless(sys.platform == "linux", "off Linux the platform is refused first")
    def test_another_release_than_the_pinned_codex_is_never_measured(self) -> None:
        record = self.record_file()
        other = record.parent / "codex"
        other.write_text("#!/bin/sh\necho codex-cli 0.1.0\n")
        other.chmod(0o755)
        self.assertEqual(self.workload(record, required="1", codex=str(other)), 1)
        self.assertFalse(record.exists())
        self.assertEqual(self.workload(record, required="", codex=str(other)), 0)
        self.assertIn("codex-cli 0.1.0", json.loads(record.read_text())["not_measured"])

    def test_where_it_is_required_a_missing_codex_or_record_fails(self) -> None:
        record = self.record_file()
        self.assertEqual(self.workload(record, required="1"), 1)
        self.assertFalse(record.exists())
        for args in ((), ("--not-measured",)):
            missing = self.check(record, *args)
            self.assertEqual(missing.returncode, 1)
            self.assertIn("no thread-open record", missing.stderr)
        record.write_text(json.dumps({"not_measured": "no Codex"}))
        self.assertEqual(self.check(record, "--not-measured").returncode, 1)


if __name__ == "__main__":
    unittest.main()
