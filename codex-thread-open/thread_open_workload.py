"""Opens a large, much-compacted Codex thread the way a dispatched turn does.

    thread_open_workload.py [--codex PATH] [--oneharness PATH] [--telemetry FILE]

Five turns of one session, each a resumed `oneharness run --control` of the
built binary on the shared app-server, over a real Codex at the release
`.harness-cli-versions` pins, in a scratch home whose only model provider is a
local stand-in. Each turn's figure is the `startup` its own history record
carries. No model is paid for and no login is needed.

The resumed thread carries what made such an open slow: sixty compactions, each
of them a fork, so it inherits the records of sixty threads before it.

Off Linux, or without the pinned Codex, it says that nothing was measured;
`OH_THREAD_OPEN_REQUIRED=1` (ci.yml) makes that a failure.
"""

from __future__ import annotations

import argparse
import json
import os
import shutil
import subprocess
import sys
import tempfile
import time
from collections.abc import Mapping
from dataclasses import dataclass, field
from pathlib import Path
from typing import NamedTuple, Protocol

from thread_open_codex import Model, grow, standing_in
from thread_open_record import (
    ROOT,
    TELEMETRY,
    TURNS,
    Incomplete,
    Record,
    ThreadId,
    Turn,
    Workload,
    check_workload,
    encode,
    turn,
)

SESSION = "opened"


class Grow(Protocol):
    """Gives a thread the lineage the workload states; answers its last fork."""

    def __call__(
        self, codex: str, home: Path, env: Mapping[str, str], model: Model, thread: ThreadId, /
    ) -> ThreadId: ...


class Ran(NamedTuple):
    """What the workload reads off one run's report and history."""

    thread: ThreadId
    server: int
    startup: object


class Measured(NamedTuple):
    turn: Turn
    server: int


def ran(stdout: str) -> Ran:
    """One finished `oneharness run`, refused unless it ran on the shared server."""
    report = json.loads(stdout)
    result = report["results"][0]
    if result["status"] != "ok" or not result["session_id"]:
        raise Incomplete(f"a turn ended {result['status']}: {result['error']}")
    server = (report.get("control") or {}).get("app_server")
    if not server:
        raise Incomplete("a turn did not run on the shared app-server")
    lines = Path(report["history_file"]).read_text(encoding="utf-8").splitlines()
    runs = [line for line in map(json.loads, lines) if line.get("type") == "run"]
    return Ran(
        ThreadId(result["session_id"]),
        int(server["pid"]),
        runs[-1].get("startup") if runs else None,
    )


@dataclass(frozen=True)
class World:
    """One scratch home, and the programs that run in it."""

    root: Path
    codex: str
    oneharness: Path
    model: Model
    extra_env: Mapping[str, str] = field(default_factory=dict)
    linger_ms: int = 5_000
    """How long the shared server outlives a turn: long enough for the next one."""

    @property
    def home(self) -> Path:
        return self.root / "home"

    @property
    def env(self) -> dict[str, str]:
        return {
            "PATH": os.environ.get("PATH", os.defpath),
            "HOME": str(self.home),
            "CODEX_HOME": str(self.home),
            "XDG_STATE_HOME": str(self.root / "state"),
            **self.extra_env,
        }

    def prepare(self) -> None:
        self.home.mkdir(parents=True)
        (self.root / "work").mkdir()
        (self.home / "config.toml").write_text(
            'model = "stand-in"\n'
            'model_provider = "stand-in"\n'
            "[model_providers.stand-in]\n"
            'name = "stand-in"\n'
            f'base_url = "{self.model.url}"\n'
            'wire_api = "responses"\n'
            "requires_openai_auth = false\n",
            encoding="utf-8",
        )
        # The shared catalog is refreshed by a Codex of its own, from OpenAI.
        (self.root / "oneharness.toml").write_text(
            "[harness.codex]\nshared_model_catalog = false\n", encoding="utf-8"
        )

    def run_turn(self, linger_ms: int | None = None) -> Ran:
        """One `oneharness run --control` of the session."""
        argv = [str(self.oneharness), "run", "--config", str(self.root / "oneharness.toml")]
        argv += ["--harness", "codex", "--bin", f"codex={self.codex}", "--control"]
        argv += ["--session", SESSION, "--session-dir", str(self.root / "sessions")]
        argv += ["--history", "--history-dir", str(self.root / "history")]
        argv += ["--mode", "bypass", "--timeout", "180", "--format", "json", "--prompt", "go on"]
        linger = self.linger_ms if linger_ms is None else linger_ms
        env = {**self.env, "ONEHARNESS_INTERNAL_APP_SERVER_LINGER_MS": str(linger)}
        process = subprocess.run(
            argv, cwd=self.root / "work", env=env, capture_output=True, text=True, check=False
        )
        try:
            return ran(process.stdout)
        except ValueError as error:
            raise Incomplete(f"oneharness printed no report: {process.stderr[-2000:]}") from error

    def bind(self, thread: ThreadId) -> None:
        """Have the session continue `thread`, as `oneharness compact` rebinds it."""
        (stored,) = (self.root / "sessions").rglob(f"{SESSION}.json")
        record = json.loads(stored.read_text(encoding="utf-8"))
        record["token"] = thread
        stored.write_text(json.dumps(record), encoding="utf-8")


def rollout(home: Path, thread: ThreadId) -> Path:
    found = list((home / "sessions").rglob(f"*{thread}.jsonl"))
    if len(found) != 1:
        raise Incomplete(f"the home holds {len(found)} records of thread {thread}, not one")
    return found[0]


def inspect(home: Path, thread: ThreadId) -> Workload:
    """What the home really holds, read from Codex's own records of it."""
    own = rollout(home, thread)
    generations, inherited, at = 0, 0, own
    while True:
        with at.open(encoding="utf-8") as lines:
            meta = json.loads(next(lines))["payload"]
        base = meta.get("history_base")
        if not base:
            break
        generations += 1
        inherited = max(inherited, int(meta["forked_from_ordinal_exclusive"]))
        at = rollout(home, ThreadId(base["thread_id"]))
    held = sum(path.stat().st_size for path in home.rglob("*") if path.is_file())
    size = own.stat().st_size
    return Workload(size, generations, inherited, held - size)


def measured_turn(world: World, thread: ThreadId, number: int) -> Measured:
    """One measured turn and the shared server it ran on."""
    name = f"turn {number}"
    answered = world.model.answered
    finished = world.run_turn()
    if finished.thread != thread:
        raise Incomplete(f"{name} opened thread {finished.thread}, not the prepared {thread}")
    if world.model.answered == answered:
        raise Incomplete(f"{name} sent the stand-in no model request")
    return Measured(turn(finished.startup, name), finished.server)


def measure(world: World, grow_lineage: Grow = grow) -> Record:
    world.prepare()
    # Gone before the lineage grows: Codex gives a thread one live writer.
    first = world.run_turn(linger_ms=1)
    await_gone({first.server})
    thread = grow_lineage(world.codex, world.home, world.env, world.model, first.thread)
    world.bind(thread)
    workload = inspect(world.home, thread)
    check_workload(workload)
    turns: list[Turn] = []
    servers: set[int] = set()
    try:
        for number in range(1, TURNS + 1):
            taken, server = measured_turn(world, thread, number)
            turns.append(taken)
            servers.add(server)
        check_workload(inspect(world.home, thread))
    finally:
        await_gone(servers)
    version = subprocess.run(
        [world.codex, "--version"], env=world.env, capture_output=True, text=True, check=False
    )
    return Record(version.stdout.strip(), os.getloadavg(), workload, tuple(turns))


def await_gone(servers: set[int]) -> None:
    """Let each shared server linger out, so nothing writes the home as it goes."""
    until = time.monotonic() + 60
    while any(Path(f"/proc/{pid}").exists() for pid in servers) and time.monotonic() < until:
        time.sleep(0.1)


def pinned_codex() -> str:
    for line in (ROOT / ".harness-cli-versions").read_text(encoding="utf-8").splitlines():
        package, _, version = line.partition(" ")
        if package == "@openai/codex":
            return version.strip()
    raise Incomplete(".harness-cli-versions pins no @openai/codex")


def unmeasurable(codex: str) -> str | None:
    """Why this machine cannot measure the budget, if it cannot."""
    if sys.platform != "linux":
        return f"the workload runs on Linux, not {sys.platform}"
    found = shutil.which(codex)
    if found is None:
        return f"no Codex at `{codex}`; install @openai/codex@{pinned_codex()}"
    asked = subprocess.run([found, "--version"], capture_output=True, text=True, check=False)
    if asked.stdout.split()[-1:] != [pinned_codex()]:
        return f"`{codex}` is {asked.stdout.strip()!r}, not the pinned {pinned_codex()}"
    return None


def main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--codex", default=os.environ.get("OH_THREAD_OPEN_CODEX", "codex"))
    parser.add_argument("--oneharness", type=Path, default=ROOT / "target" / "debug" / "oneharness")
    parser.add_argument("--telemetry", type=Path, default=TELEMETRY)
    args = parser.parse_args(argv)
    args.telemetry.unlink(missing_ok=True)
    args.telemetry.parent.mkdir(parents=True, exist_ok=True)
    why = unmeasurable(args.codex)
    if why is not None:
        if os.environ.get("OH_THREAD_OPEN_REQUIRED") == "1":
            print(f"codex-thread-open: {why}", file=sys.stderr)
            return 1
        print(f"codex-thread-open: nothing measured: {why}")
        args.telemetry.write_text(json.dumps({"not_measured": why}), encoding="utf-8")
        return 0
    codex = str(Path(shutil.which(args.codex) or args.codex).resolve())
    # Under /tmp: the session's control socket is an address of at most 108 bytes.
    with (
        tempfile.TemporaryDirectory(prefix="oh-thread-open-", dir="/tmp") as root,
        standing_in() as model,
    ):
        try:
            record = measure(World(Path(root), codex, args.oneharness, model))
        except Incomplete as error:
            print(f"codex-thread-open: no figure: {error}", file=sys.stderr)
            return 1
    args.telemetry.write_text(json.dumps(encode(record), indent=1), encoding="utf-8")
    print(f"codex-thread-open: measured {TURNS} turns on {record.codex_version}")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
