"""What the network recorder's and budgets' hermetic tests share.

Every test drives the real thing a live run uses — scripts/e2e-netshim.sh,
scripts/e2e-netmeasure.py, scripts/e2e-lib.sh's helpers, the suites
themselves, live/pr-matrix/harness/codex/network_budget.py and the
`onebudgetspec check` step — with a double standing in only for the paid
harness and a loopback server for the internet.
"""

from __future__ import annotations

import importlib.util
import json
import math
import os
import re
import shlex
import shutil
import socket
import subprocess
import sys
import tempfile
import threading
import time
import unittest
from pathlib import Path
from types import ModuleType
from typing import Any, Literal, NamedTuple, NewType

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
SCRIPTS = ROOT / "scripts"
NETSHIM = SCRIPTS / "e2e-netshim.sh"
NETMEASURE = SCRIPTS / "e2e-netmeasure.py"
LIB = SCRIPTS / "e2e-lib.sh"
CHECK_STEP = SCRIPTS / "e2e-network-budget.sh"
CODEX_DIR = ROOT / "live" / "pr-matrix" / "harness" / "codex"
BUDGET = CODEX_DIR / "network_budget.py"
BUDGETS = CODEX_DIR / "budgets.yaml"
DOUBLE = HERE / "harness_double.sh"
TRANSFER = HERE / "transfer.py"
OBSERVER = HERE / "observer.py"
WINDOWS = os.name == "nt" or sys.platform == "cygwin"
EXE = ".exe" if WINDOWS else ""
ONEHARNESS = ROOT / "target" / "debug" / f"oneharness{EXE}"
MOCK = ROOT / "target" / "debug" / f"oneharness-mock-harness{EXE}"
BASH = shutil.which("bash") or "bash"
CHUNK = 64 * 1024
# One telemetry line, as JSON decodes it.
# llmlint: ignore[modern_domain_modeling] Deliberately untyped: the tests write lines the recorder never would (negative or string bytes, missing fields, an unavailable method beside byte fields) to prove the budget command refuses them, which typed record variants could not express; the typed model of a valid line is network_budget.py's own, the code under test.
Record = dict[str, Any]


def scratch(test: unittest.TestCase) -> Path:
    """A directory the test owns and gives back however it ends."""
    path = Path(tempfile.mkdtemp(prefix="oh-net-test-"))
    test.addCleanup(shutil.rmtree, path, True)
    # Where a shim a test names as `--self` lives, as oh_telemetry_setup's would.
    (path / "shims").mkdir()
    return path


def lines(path: Path) -> list[Record]:
    if not path.exists():
        return []
    return [
        json.loads(line) for line in path.read_text(encoding="utf-8").splitlines() if line.strip()
    ]


def starts(records: list[Record]) -> list[Record]:
    return [r for r in records if "argv" in r]


# The id the shim gave a launch, as its telemetry lines carry it.
LaunchId = NewType("LaunchId", str)


def measurements(records: list[Record], launch_id: LaunchId) -> list[Record]:
    return [r for r in records if r.get("launch_id") == launch_id and "argv" not in r]


def measured_line(records: list[Record], launch_id: LaunchId) -> Record:
    """The one measurement of a launch that must have been measured. Fails
    naming the launch, its phase and what its line says instead — the recorded
    reason, for one that ran without the namespace — so a test that needs its
    bytes never ends in a KeyError that loses it."""
    phase = next((s["phase"] for s in starts(records) if s["launch_id"] == launch_id), "unknown")
    launch = f"launch {launch_id} (phase {phase})"
    found = measurements(records, launch_id)
    if len(found) != 1:
        raise AssertionError(f"{launch} has {len(found)} measurement lines, not one: {found}")
    (line,) = found
    if line.get("method") != "netns-pasta":
        raise AssertionError(
            f"{launch} was not measured: {line.get('reason', 'no reason recorded')} ({line})"
        )
    missing = [field for field in ("rx_bytes", "tx_bytes") if field not in line]
    if missing:
        raise AssertionError(f"{launch} has no {' or '.join(missing)} in its line: {line}")
    return line


def write_lines(path: Path, records: list[Record]) -> None:
    path.write_text("".join(json.dumps(r) + "\n" for r in records), encoding="utf-8")


_UNMEASURABLE: list[str] = []


def recorder_unavailable() -> str:
    """Why the recorder cannot measure on this host, or "" when it can (cached)."""
    if not _UNMEASURABLE:
        if not sys.platform.startswith("linux"):
            _UNMEASURABLE.append(f"the recorder measures on Linux only, and this is {sys.platform}")
        else:
            with tempfile.TemporaryDirectory(prefix="oh-net-probe-") as probe:
                out = Path(probe) / "probe.jsonl"
                subprocess.run(
                    [
                        sys.executable,
                        str(NETMEASURE),
                        "--line-file",
                        str(out),
                        "--launch-id",
                        "probe",
                        "--",
                        "true",
                    ],
                    capture_output=True,
                    check=False,
                )
                got = lines(out)
                method = got[0].get("method") if got else None
                _UNMEASURABLE.append(
                    ""
                    if method == "netns-pasta"
                    else (got[0].get("reason", "") if got else "no line written")
                )
    return _UNMEASURABLE[0]


def need_recorder(test: unittest.TestCase) -> None:
    """Skip a measuring test where the recorder cannot measure, saying why —
    a failure instead when OH_NET_NO_SKIP=1 (CI's Linux leg)."""
    why = recorder_unavailable()
    if why:
        if os.environ.get("OH_NET_NO_SKIP") == "1" and sys.platform.startswith("linux"):
            test.fail(f"the network recorder cannot measure here and OH_NET_NO_SKIP=1: {why}")
        test.skipTest(why)


def need_builds(test: unittest.TestCase) -> None:
    for binary in (ONEHARNESS, MOCK):
        if not binary.exists():
            test.fail(
                f"{binary} is missing; build it with 'just build' and 'just build-mock-harness'"
            )


class Request(NamedTuple):
    verb: Literal["GET", "PUT"]
    size: int
    pace: float

    @staticmethod
    def parse(line: bytes) -> Request | None:
        """`GET n [pace]` or `PUT n`, n a non-negative integer and pace a finite,
        non-negative number of seconds; None for anything else."""
        words = line.decode(errors="replace").split()
        if (
            not words
            or words[0] not in ("GET", "PUT")
            or len(words) > (3 if words[0] == "GET" else 2)
        ):
            return None
        try:
            size = int(words[1]) if len(words) > 1 else -1
            pace = float(words[2]) if len(words) > 2 else 0.0
        except ValueError:
            return None
        if size < 0 or not math.isfinite(pace) or pace < 0:
            return None
        return Request("GET" if words[0] == "GET" else "PUT", size, pace)


# llmlint: ignore-block[async_typed_clients_at_boundaries] The tests' stand-in for the internet: a loopback server moving opaque generated bytes so the recorder has traffic to count. There is no service API or response shape for a typed client to model, and blocking threads cannot reorder or buffer the bytes the counters are compared against.
class LoopbackServer:
    """`GET n [pace]` sends n generated bytes; `PUT n` reads n and answers `OK n`."""

    def __init__(self) -> None:
        self.listener = socket.socket()
        self.listener.bind(("127.0.0.1", 0))
        self.listener.listen()
        self.port = self.listener.getsockname()[1]
        threading.Thread(target=self._accept, daemon=True).start()

    def _accept(self) -> None:
        while True:
            try:
                conn, _ = self.listener.accept()
            except OSError:
                return
            threading.Thread(target=self._serve, args=(conn,), daemon=True).start()

    @staticmethod
    def _serve(conn: socket.socket) -> None:
        with conn:
            line = b""
            while not line.endswith(b"\n"):
                byte = conn.recv(1)
                if not byte:
                    return
                line += byte
            request = Request.parse(line)
            if request is None:
                conn.sendall(b"ERR expected GET n [pace] or PUT n\n")
                return
            n, pace = request.size, request.pace
            if request.verb == "GET":
                block = os.urandom(CHUNK)
                sent, steps = 0, max(1, n // CHUNK)
                while sent < n:
                    piece = block[: min(CHUNK, n - sent)]
                    conn.sendall(piece)
                    sent += len(piece)
                    if pace:
                        time.sleep(pace / steps)
            else:
                got = 0
                while got < n:
                    data = conn.recv(min(CHUNK, n - got))
                    if not data:
                        break
                    got += len(data)
                conn.sendall(f"OK {got}\n".encode())

    def close(self) -> None:
        self.listener.close()


# llmlint: ignore-end[async_typed_clients_at_boundaries]


def server(test: unittest.TestCase) -> LoopbackServer:
    serving = LoopbackServer()
    test.addCleanup(serving.close)
    return serving


def run_shim(
    tmp: Path,
    real: list[str],
    args: list[str],
    *,
    file: Path | None = None,
    harness: str = "codex",
    suite: str = "codex",
    env: dict[str, str] | None = None,
    stdin: bytes = b"",
    timeout: float = 120,
    prefix: list[str] | None = None,
) -> subprocess.CompletedProcess[bytes]:
    """One launch through the real shim. `real` is the executable it wraps;
    an argv of more than one word is written to a script first. `prefix` is
    an argv the shim runs under, as `prefix... bash shim ...`."""
    executable = Path(real[0])
    if len(real) > 1:
        executable = tmp / f"real-{len(list(tmp.glob('real-*')))}"
        executable.write_text(
            "#!/usr/bin/env bash\nexec " + " ".join(f"'{w}'" for w in real) + ' "$@"\n'
        )
        executable.chmod(0o755)
    file = file or tmp / f"{suite}.jsonl"
    command = [
        *(prefix or []),
        BASH,
        str(NETSHIM),
        "--suite",
        suite,
        "--harness",
        harness,
        "--real",
        str(executable),
        "--self",
        str(tmp / "shims" / harness),
        "--file",
        str(file),
        "--",
        *args,
    ]
    return subprocess.run(
        command,
        input=stdin,
        capture_output=True,
        env={**os.environ, **(env or {})},
        timeout=timeout,
        check=False,
    )


def path_without(tmp: Path, tool: str) -> str:
    """The test's PATH with `tool` gone and every other executable kept.

    A directory holding `tool` is not dropped, since on a runner that is
    /usr/bin and every coreutil the shim needs would go with it; it is
    mirrored as symlinks to everything in it but `tool`.
    """
    kept: list[str] = []
    for index, entry in enumerate(os.environ["PATH"].split(os.pathsep)):
        directory = Path(entry)
        if not (directory / tool).exists():
            kept.append(entry)
            continue
        mirror = tmp / f"path-without-{tool}-{index}"
        mirror.mkdir()
        for item in directory.iterdir():
            if item.name != tool:
                (mirror / item.name).symlink_to(item)
        kept.append(str(mirror))
    return os.pathsep.join(kept)


def transfer_argv(port: int, down: int, up: int, *flags: str) -> list[str]:
    return [sys.executable, str(TRANSFER), "client", str(port), str(down), str(up), *flags]


def double_bin(tmp: Path, *tools: str) -> Path:
    """A PATH directory where each named harness executable is the double."""
    directory = tmp / "double-bin"
    directory.mkdir(exist_ok=True)
    for tool in tools:
        path = directory / tool
        # The mock is named in the script too: a shared app-server starts from
        # a scrubbed environment that keeps no OH_TEST_MOCK.
        # Every path is shell-quoted: a scratch directory under TMPDIR may hold
        # anything, and inside double quotes a `$(...)` in it would run.
        default = shlex.quote(str(MOCK))
        mock = '"${OH_TEST_MOCK:-$default}"'
        path.write_text(
            "#!/usr/bin/env bash\n"
            f"default={default}\n"
            f"OH_TEST_MOCK={mock} exec bash {shlex.quote(str(DOUBLE))} "
            f'--double-tool={shlex.quote(tool)} "$@"\n'
        )
        path.chmod(0o755)
    return directory


def suite_env(tmp: Path, *tools: str, **extra: str) -> dict[str, str]:
    """The environment a suite runs a double under: the double first on PATH,
    the built binaries, telemetry and every home in the test's own scratch."""
    home = tmp / "home"
    (home / ".codex").mkdir(parents=True, exist_ok=True)
    (home / ".codex" / "auth.json").write_text("{}")
    live = tmp / "live-tmp"
    live.mkdir(exist_ok=True)
    env = {
        **os.environ,
        "PATH": f"{double_bin(tmp, *tools)}{os.pathsep}{os.environ['PATH']}",
        "HOME": str(home),
        "CODEX_HOME": str(home / ".codex"),
        "TMPDIR": str(live),
        "ONEHARNESS_BIN": str(ONEHARNESS),
        "OH_TEST_MOCK": str(MOCK),
        "OH_E2E_PROVIDER_DOUBLE": str(MOCK),
        "OH_E2E_TELEMETRY_DIR": str(tmp / "telemetry"),
        "OH_TIMEOUT": "60",
        "XDG_STATE_HOME": str(tmp / "state"),
        "XDG_CONFIG_HOME": str(tmp / "config"),
        # A controlled codex turn's shared app-server is measured over its
        # whole life; a one-second linger lets a suite wait it out quickly.
        "ONEHARNESS_INTERNAL_APP_SERVER_LINGER_MS": "1000",
    }
    for name in (
        "OH_E2E_NO_SKIP",
        "OH_E2E_PHASE",
        "OH_E2E_PHASE_LIMIT",
        "OH_E2E_OS",
        "ONEHARNESS_CONFIG",
    ):
        env.pop(name, None)
    env.update(extra)
    return env


def run_suite(
    name: str, env: dict[str, str], timeout: float = 600
) -> subprocess.CompletedProcess[str]:
    return subprocess.run(
        [BASH, str(SCRIPTS / f"e2e-{name}.sh")],
        capture_output=True,
        text=True,
        env=env,
        timeout=timeout,
        check=False,
    )


def check_step(telemetry_dir: Path, os_name: str = "Linux") -> subprocess.CompletedProcess[str]:
    """The live-codex recipe's budget step, as `just live-codex` runs it."""
    return subprocess.run(
        [BASH, str(CHECK_STEP), "codex"],
        capture_output=True,
        text=True,
        env={**os.environ, "OH_E2E_TELEMETRY_DIR": str(telemetry_dir), "OH_E2E_OS": os_name},
        timeout=600,
        check=False,
    )


def budget(*args: str, telemetry_dir: Path) -> subprocess.CompletedProcess[str]:
    """The budgets' command, run as budgets.yaml runs it, outside a check."""
    return subprocess.run(
        ["uv", "run", "--quiet", "--locked", "--script", str(BUDGET), *args],
        capture_output=True,
        text=True,
        cwd=CODEX_DIR,
        env={
            **{k: v for k, v in os.environ.items() if k != "ONEBUDGETSPEC_RESULT"},
            "OH_E2E_TELEMETRY_DIR": str(telemetry_dir),
        },
        timeout=300,
        check=False,
    )


# llmlint: ignore-block[shared_internals_are_a_project_not_a_reach_in] scripts/e2e-netmeasure.py is this project's own code under test, not a sibling's internals: network-telemetry declares it as an input and formats, lints and type-checks it in its own targets, and its existing tests load it by path the same way (test_recorder's netmeasure_module). The hang guard must be derived from the bounds the recorder itself enforces, so it reads them from the recorder rather than restating them.
def recorder_bounds() -> ModuleType:
    """The recorder's own module, loaded once from its script, for the bounds
    it enforces on itself."""
    name = "netmeasure_bounds"
    if name not in sys.modules:
        spec = importlib.util.spec_from_file_location(name, NETMEASURE)
        if spec is None or spec.loader is None:
            raise AssertionError(f"cannot load {NETMEASURE} as a module; check that it exists")
        module = importlib.util.module_from_spec(spec)
        # Its dataclasses resolve their annotations through sys.modules.
        sys.modules[name] = module
        spec.loader.exec_module(module)
    return sys.modules[name]


# llmlint: ignore-end[shared_internals_are_a_project_not_a_reach_in]


def recorder_lifetime() -> float:
    """The longest a stopped launch's recorder can take to write its line, by
    the recorder's own constants: every inbound-TCP trial timing out, then the
    stopped tree's kill grace — or a direct launch's grace and reaping — and
    the counters' settle."""
    bounds = recorder_bounds()
    return float(
        len(bounds.INBOUND_TCP) * bounds.TRIAL_TIMEOUT
        + bounds.KILL_GRACE
        + bounds.REAP_WAIT
        + bounds.SETTLE
    )


# The one fixed bound on waiting for a stopped suite's launches to be
# recorded: a hang guard against a recorder that never exits. Twice the
# recorder's own maximum, so a loaded runner's scheduling cannot make it
# reject a launch the recorder can still record.
HANG_GUARD = 2 * recorder_lifetime()


# A pid as a marker spells it: ASCII decimal, positive — 0 would name a
# process group, not a recorder — and within pid_t.
PID = re.compile(r"[1-9][0-9]{0,9}")
PID_MAX = 2**31 - 1


def owners(marker: Path) -> list[int] | None:
    """The pids a pending marker names as able to still record its launch, or
    None while that is not known: the marker is still being written, is no
    longer there to read, or names anything but pids."""
    try:
        words = marker.read_text().split()
    except OSError:
        return None
    pids = [int(word) for word in words if PID.fullmatch(word) and int(word) <= PID_MAX]
    return pids if pids and len(pids) == len(words) else None


def running(pid: int) -> bool:
    """Whether `pid` is still running; a zombie has already exited."""
    try:
        os.kill(pid, 0)
    except ProcessLookupError:
        return False
    except PermissionError:
        return True
    try:
        stat = Path(f"/proc/{pid}/stat").read_text()
    except FileNotFoundError:
        # Gone between the two looks where there is a procfs; without one
        # (macOS), kill's answer stands.
        return not Path("/proc/self/stat").exists()
    except OSError:
        return True
    return stat.rsplit(")", 1)[-1].split()[:1] not in (["Z"], ["X"])


def wait_until_recorded(telemetry: Path, suite: str) -> None:
    """Return once every launch the stopped suite started is recorded — its
    pending marker gone — however long the recorder takes. Fail at once, naming
    them, on the launches whose markers outlived every recorder process they
    name, which can no longer record them, whatever other launches are still
    being recorded; and at HANG_GUARD on a recorder that has not exited."""
    pending = telemetry / ".pending"
    deadline = time.monotonic() + HANG_GUARD
    while True:
        markers = sorted(pending.glob("*"))
        if not markers:
            return
        named = {marker.name: owners(marker) for marker in markers}
        # Looked for again once its owners are seen gone: a recorder removes
        # the marker before it exits, so one still there now is lost.
        lost = {
            launch: pids
            for launch, pids in named.items()
            if pids is not None
            and not any(running(pid) for pid in pids)
            and (pending / launch).exists()
        }
        if lost:
            # Each lost launch's start line, so the failure says which launch
            # (phase, kind, argv) went unrecorded, not only its id.
            launched = [
                s for s in starts(lines(telemetry / f"{suite}.jsonl")) if s["launch_id"] in lost
            ]
            raise AssertionError(
                f"{suite}: launch(es) {', '.join(lost)} never recorded: every recorder process "
                f"their pending markers name ({lost}) has exited with the marker still there; "
                f"their start lines: {launched}"
            )
        if time.monotonic() >= deadline:
            raise AssertionError(
                f"{suite}: launch(es) {', '.join(named)} still pending {HANG_GUARD:.0f} s after "
                f"the suite stopped, over the recorder's own {recorder_lifetime():.0f} s maximum "
                f"(the pids each marker names: {named})"
            )
        time.sleep(0.1)


# The stand-in pasta's way of starting a namespace as pasta itself would.
THROUGH = 'exec "$real" "$@"'


def pasta_stand_in(tmp: Path, first: str, later: str) -> Path:
    """A directory holding a `pasta` to put in front of the real one: it does
    `first` with the first namespace and `later` with every one after it, each
    a bash command with the real pasta as `$real`. A test drives the real shim,
    recorder and suite through it to reach a recorder timing it chooses."""
    real = shutil.which("pasta")
    if real is None:
        raise AssertionError("no pasta on PATH to stand in front of; call need_recorder first")
    stand_in = tmp / "pasta-bin"
    stand_in.mkdir()
    claimed = shlex.quote(str(tmp / "first-namespace"))
    (stand_in / "pasta").write_text(
        "#!/usr/bin/env bash\n"
        f"real={shlex.quote(real)}\n"
        "# The recorder's inbound-TCP trials run `:`; they are pasta's own.\n"
        f'if [ "${{*: -1}}" = : ]; then {THROUGH}; fi\n'
        f"if mkdir {claimed} 2>/dev/null; then {first}; fi\n"
        f"{later}\n"
    )
    (stand_in / "pasta").chmod(0o755)
    return stand_in
