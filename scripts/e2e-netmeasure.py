#!/usr/bin/env python3
"""Run one live-tier launch in a measuring network namespace and record its bytes.

    e2e-netmeasure.py --line-file FILE --launch-id ID [--pending PATH]
                      [--start-line JSON] [--unmeasured REASON] -- ARGV...

The half of the network recorder `scripts/e2e-netshim.sh` execs wherever
python3 can run it (Linux and macOS). Every write this makes for the launch —
its pending marker and `start` line (`--start-line`, which the shim encodes),
the launch itself, and its measurement line — comes from a supervisor in its
own session, so a caller that SIGKILLs this process's group, as oneharness does
100 ms after a SIGTERM, can never land between a `start` line and its
measurement: a kill before the supervisor exists leaves neither.

ARGV runs inside a fresh unprivileged user + network + mount + PID namespace
whose only interface is a `pasta` TAP device; when the launch's whole process tree has exited (every descendant,
detached and double-forked included, inherits the namespace and is reaped by
its init), one measurement line is appended to FILE. A descendant still running
`OH_E2E_NET_DESCENDANT_GRACE` seconds (default 5, 0 for none) after the launch's
own process exited is a resident service, not part of the launch — cursor-agent
leaves its `worker-server` running for later invocations — so the namespace is
stopped then, as at the deadline, rather than holding the launch's exit until
the deadline: unmeasured, the caller would have seen that exit long before. The launch runs as the
measurer's own uid and gid (`become`), not as the root pasta's namespace maps
them to, and a TCP port it listens on answers on the host's loopback too, the
way oneharness dials a control server it started:

    {"launch_id", "method": "netns-pasta", "rx_bytes", "tx_bytes",
     "payload_rx_estimate", "payload_tx_estimate",
     "namespace_tcp_retrans_segs", "seconds", "exit"[, "descendant_grace"][, "stopped"]}

`descendant_grace` is the grace in seconds the namespace gave the launch's
descendants after its own exit, left out when it gave none (0): what the init
held this launch to, which a suite's `--shared-server-grace` can set apart
from the measurer's own.

`stopped` is there only when the measurer stopped the namespace rather than
the tree ending by itself, and says why: `descendant-grace` (a descendant
outstayed the launch's exit by the grace), `deadline`, or `requested` (this
process was signalled, or its supervisor lost it). It is the namespace's own
record of the decision, so a reader can tell a reaped leftover from one that
ran to the deadline without timing the launch. A launch whose stop was requested
before its namespace could start it is never started: its line is the empty
namespace's, `requested`, with the exit SIGTERM gives (143).

`rx_bytes`/`tx_bytes` are the TAP interface's `/proc/net/dev` deltas: bytes at
the namespace boundary — payload plus per-frame Ethernet/IP/TCP headers — not
host-NIC wire bytes (pasta terminates the namespace's TCP and re-originates it
from host sockets). The payload estimates subtract 54 B per frame.

Where the namespace cannot be built (no pasta on PATH, unprivileged user
namespaces refused), or `--unmeasured` says why it is not tried (macOS), the
launch runs directly instead, still under the supervisor, and the line is
`{"launch_id", "method": "unavailable", "reason", "seconds", "exit"}`.

Either way stdin, stdout and stderr are the launch's own — what pasta says
before the launch starts goes to the line's `reason`, never the launch's stderr
— and the exit status is the launch's (128+N for a launch ended by signal N). A supervisor in its own
session owns the namespace and writes the line, so a caller that signals this
process — or SIGKILLs its whole process group, as oneharness does 100 ms after
a SIGTERM — still gets exactly one line: the supervisor sees this process gone,
stops the namespace and records what it measured.

A stop this process receives reaches a launch that runs directly as that same
signal, and SIGKILL 5 s later. Stopping the namespace, at the deadline
(`OH_E2E_NET_DEADLINE` seconds after the launch starts, default 1800, 0 for
none), once the descendant grace after the launch's exit has passed, or because
this process was signalled, sends SIGTERM to every process in it and SIGKILL
5 s later.

The pending marker (`--pending`) holds the pids of the recorder processes
that can still write the launch's line and remove the marker — its
supervisor, then the measurer that forked it — space-separated, so a reader
waiting on it can tell a launch still being recorded from one whose recorder
is gone. The budget step reads only its presence.

`OH_E2E_NET_OBSERVER`, a JSON argv, is the self-check's seam: that command is
started inside the namespace before the counters are first read, with the
interface names as its last argument, and sent SIGTERM after they are read the
last time; the result's counter-read timestamps go to `OH_E2E_NET_WINDOWS`.
"""

from __future__ import annotations

import argparse
import ctypes
import json
import math
import os
import re
import select
import shutil
import signal
import subprocess
import sys
import tempfile
import time
import traceback
from dataclasses import asdict, dataclass, fields
from enum import Enum
from pathlib import Path
from typing import NamedTuple, NewType, Optional

METHOD = "netns-pasta"
# Ethernet 14 + IPv4 20 + TCP 20: what one TAP frame carries beyond its payload.
FRAME_HEADERS = 54
KILL_GRACE = 5.0
# How long a killed direct launch's group gets to be reaped before the
# measurer records it anyway.
REAP_WAIT = 2.0
DEFAULT_DEADLINE = 1800.0
# How long the launch's descendants may run on after its own process exits
# before the namespace is stopped. Detached work that ends on its own (the
# self-check's double-forked transfer, moving 8 MB within a second of the exit)
# finishes well inside it; a resident service (cursor-agent's `worker-server`,
# still running 90 s after its turn's 4 s launch on ubuntu-26.04) never would.
DEFAULT_DESCENDANT_GRACE = 5.0
CLONE_NEWNS = 0x00020000
CLONE_NEWPID = 0x20000000
CLONE_NEWUSER = 0x10000000
# How long after the tree ends the counters are read, so the closing FIN/ACK
# frames of its last connections are counted with it.
SETTLE = 0.2
NAMESPACE_ADVICE = (
    "install passt (`sudo apt-get install -y passt`) and, where AppArmor restricts "
    "unprivileged user namespaces (Ubuntu 24.04), allow them "
    "(`sudo sysctl -w kernel.apparmor_restrict_unprivileged_userns=0`)"
)


# The id the shim gave the launch, joining its measurement line to its `start`.
LaunchId = NewType("LaunchId", str)


class Counters(NamedTuple):
    """One interface's — or the namespace's summed — `/proc/net/dev` counters."""

    rx_bytes: int
    rx_frames: int
    tx_bytes: int
    tx_frames: int

    def __sub__(self, earlier: object) -> Counters:
        if not isinstance(earlier, Counters):
            return NotImplemented
        return Counters(*(now - then for now, then in zip(self, earlier)))


class Snapshot(NamedTuple):
    """The namespace's summed counters and its TCP RetransSegs, between the two
    wall-clock instants of the read: the window an independent capture bounds
    both by."""

    before_ns: int
    counters: Counters
    retrans_segs: int
    after_ns: int


@dataclass(frozen=True)
class Measured:
    """The line of a launch the namespace measured."""

    launch_id: LaunchId
    rx_bytes: int
    tx_bytes: int
    payload_rx_estimate: int
    payload_tx_estimate: int
    namespace_tcp_retrans_segs: int
    seconds: float
    exit: Optional[int]
    method: str = METHOD
    # The descendant grace the init held the launch to; None, and left out of
    # the line, when it gave none.
    descendant_grace: Optional[float] = None
    # Why the measurer stopped the namespace (a Stop's value); None, and left
    # out of the line, when the tree ended by itself.
    stopped: Optional[str] = None


@dataclass(frozen=True)
class Unavailable:
    """The line of a launch that ran without the namespace, and why."""

    launch_id: LaunchId
    reason: str
    seconds: float
    exit: Optional[int]
    method: str = "unavailable"


class Stop(Enum):
    """Why a namespace's init stopped the launch's tree."""

    DESCENDANT_GRACE = "descendant-grace"  # a descendant outstayed the launch's exit
    DEADLINE = "deadline"  # OH_E2E_NET_DEADLINE passed
    REQUESTED = "requested"  # the init was signalled, or the supervisor asked


class Ending(Enum):
    """How the supervisor's work ended, as it tells the shim."""

    EXITED = "exited"  # the launch ran and is recorded; `code` is its status
    UNLAUNCHED = "unlaunched"  # the namespace never ran it; `reason` says why
    REFUSED = "refused"  # its marker or start line could not be written; `reason` says why


@dataclass(frozen=True)
class Outcome:
    ending: Ending
    code: int = 0
    reason: str = ""

    def encode(self) -> bytes:
        return json.dumps(
            {"ending": self.ending.value, "code": self.code, "reason": self.reason}
        ).encode()

    @staticmethod
    def decode(message: bytes) -> Optional[Outcome]:
        """The supervisor's report, or None when it ended without a whole one."""
        try:
            fields = json.loads(message)
        except ValueError:
            return None
        if not isinstance(fields, dict):
            return None
        try:
            ending = Ending(fields.get("ending"))
        except ValueError:
            return None
        code, reason = fields.get("code"), fields.get("reason")
        if not is_exit_status(code) or not isinstance(reason, str):
            return None
        return Outcome(ending, code, reason)


def is_exit_status(code: object) -> bool:
    """Whether code is one a shell can report: anything outside 0..255 would
    wrap when passed to sys.exit (256 reads as success)."""
    return isinstance(code, int) and not isinstance(code, bool) and 0 <= code <= 255


@dataclass(frozen=True)
class Window:
    """The wall-clock instants just before and just after one counter read."""

    before_ns: int
    after_ns: int

    @staticmethod
    def read(fields: object) -> Window:
        """A window as to_json wrote it, refusing anything else with ValueError."""
        if not isinstance(fields, dict):
            raise ValueError(f"a counter-read window is not an object: {fields!r}")
        before, after = fields.get("before_ns"), fields.get("after_ns")
        if (
            not isinstance(before, int)
            or not isinstance(after, int)
            or isinstance(before, bool)
            or isinstance(after, bool)
        ):
            raise ValueError(f"a counter-read window is not two nanosecond stamps: {fields!r}")
        if not 0 < before <= after:
            raise ValueError(f"a counter-read window ends before it begins: {fields!r}")
        return Window(before, after)


@dataclass(frozen=True)
class NamespaceResult:
    """What the namespace's init hands the supervisor in `result.json`."""

    moved: Counters
    namespace_tcp_retrans_segs: int
    seconds: float
    exit: Optional[int]
    start: Window
    end: Window
    stopped: Optional[Stop] = None
    descendant_grace: float = 0.0

    def to_json(self) -> str:
        return json.dumps(
            {
                "moved": list(self.moved),
                "namespace_tcp_retrans_segs": self.namespace_tcp_retrans_segs,
                "seconds": self.seconds,
                "exit": self.exit,
                "start": asdict(self.start),
                "end": asdict(self.end),
                "stopped": None if self.stopped is None else self.stopped.value,
                "descendant_grace": self.descendant_grace,
            }
        )

    @staticmethod
    def from_json(text: str) -> NamespaceResult:
        """Read back what to_json wrote, refusing anything else with ValueError."""
        fields = json.loads(text)
        keys = ("moved", "namespace_tcp_retrans_segs", "seconds", "exit", "start", "end")
        if not isinstance(fields, dict) or not all(key in fields for key in keys):
            raise ValueError(f"the result is not an object with {', '.join(keys)}: {text[:200]!r}")
        moved, retrans = fields["moved"], fields["namespace_tcp_retrans_segs"]
        seconds, code = fields["seconds"], fields["exit"]
        counts = [*moved, retrans] if isinstance(moved, list) else []
        if len(counts) != 5 or not all(
            isinstance(n, int) and not isinstance(n, bool) and n >= 0 for n in counts
        ):
            raise ValueError(
                f"counters are not four non-negative integers and a retransmit count: {moved!r}"
            )
        grace = fields.get("descendant_grace", 0.0)
        for name, value in (("seconds", seconds), ("descendant_grace", grace)):
            if (
                isinstance(value, bool)
                or not isinstance(value, (int, float))
                or not math.isfinite(value)
                or value < 0
            ):
                raise ValueError(f"{name} is not a finite non-negative number: {value!r}")
        if code is not None and not is_exit_status(code):
            raise ValueError(f"exit is not an exit status (0 to 255) or null: {code!r}")
        start, end = Window.read(fields["start"]), Window.read(fields["end"])
        if start.after_ns > end.before_ns:
            raise ValueError("the last counter read began before the first one ended")
        stopped = fields.get("stopped")
        try:
            stop = None if stopped is None else Stop(stopped)
        except ValueError:
            raise ValueError(f"stopped is not a reason the init stops for: {stopped!r}") from None
        return NamespaceResult(
            Counters(*moved), retrans, float(seconds), code, start, end, stop, float(grace)
        )

    def line(self, launch_id: LaunchId) -> Measured:
        return Measured(
            launch_id,
            self.moved.rx_bytes,
            self.moved.tx_bytes,
            self.moved.rx_bytes - FRAME_HEADERS * self.moved.rx_frames,
            self.moved.tx_bytes - FRAME_HEADERS * self.moved.tx_frames,
            self.namespace_tcp_retrans_segs,
            self.seconds,
            self.exit,
            descendant_grace=self.descendant_grace or None,
            stopped=None if self.stopped is None else self.stopped.value,
        )


class Unrecorded(Exception):
    """A launch's measurement line could not be written; already reported on stderr."""


# The exit status of a launch that ran but could not be recorded, as the
# shim's own fallback reports it.
UNRECORDED = 125


def append_line(path: str, record: Measured | Unavailable) -> None:
    """Append one JSON line in a single write, so concurrent launches never interleave.

    Raises Unrecorded, having said on stderr which file, why, and what to do."""
    fields = asdict(record)
    # A tree that ended by itself, or a launch given no grace: the line says
    # nothing of either.
    for optional in ("descendant_grace", "stopped"):
        if fields.get(optional, "") is None:
            del fields[optional]
    data = (json.dumps(fields, separators=(",", ":")) + "\n").encode()
    try:
        fd = os.open(path, os.O_WRONLY | os.O_APPEND | os.O_CREAT, 0o644)
        try:
            os.write(fd, data)
        finally:
            os.close(fd)
    except OSError as error:
        print(
            f"e2e-netmeasure: cannot append launch {record.launch_id}'s measurement line to {path} "
            f"({error}); check that its directory is writable and has space, then rerun the suite",
            file=sys.stderr,
        )
        raise Unrecorded(path) from error


def exit_code(status: int) -> int:
    """A wait status as a shell reports it: the exit code, or 128+N for signal N."""
    code = os.waitstatus_to_exitcode(status)
    return 128 - code if code < 0 else code


def env_seconds(name: str, default: float) -> float:
    """A finite, non-negative number of seconds from `name`, else `default`; a
    bad value is a usage error naming the variable."""
    text = os.environ.get(name, "")
    if not text:
        return default
    try:
        value = float(text)
    except ValueError:
        value = -1.0
    if not math.isfinite(value) or value < 0:
        sys.exit(
            f"e2e-netmeasure: {name} must be a finite, non-negative number of seconds, "
            f"got {text!r}; unset it for the {default:.0f} s default, or 0 for none"
        )
    return value


def deadline_seconds() -> float:
    return env_seconds("OH_E2E_NET_DEADLINE", DEFAULT_DEADLINE)


def descendant_grace_seconds() -> float:
    return env_seconds("OH_E2E_NET_DESCENDANT_GRACE", DEFAULT_DESCENDANT_GRACE)


def observer_argv() -> Optional[list[str]]:
    """The self-check's observer command (`OH_E2E_NET_OBSERVER`), validated."""
    text = os.environ.get("OH_E2E_NET_OBSERVER")
    if text is None:
        return None
    try:
        decoded: object = json.loads(text)
    except ValueError:
        decoded = None
    words: list[str] = (
        [str(w) for w in decoded if isinstance(w, str) and w] if isinstance(decoded, list) else []
    )
    if not words or not isinstance(decoded, list) or len(words) != len(decoded):
        sys.exit(
            f"e2e-netmeasure: OH_E2E_NET_OBSERVER must be a JSON array of non-empty strings "
            f"(an argv), got {text!r}; unset it outside the recorder's self-check"
        )
    return words


def remove_pending(path: Optional[str]) -> None:
    """Remove the launch's pending marker once its line is in; a marker that
    cannot be removed is reported, since the budget step would wait on it."""
    if path is None:
        return
    try:
        os.unlink(path)
    except FileNotFoundError:
        pass
    except OSError as error:
        print(
            f"e2e-netmeasure: could not remove the pending marker {path} ({error}); the budget "
            f"step will wait its bound for it — delete it by hand (rm -f '{path}')",
            file=sys.stderr,
        )


def remove_scratch(scratch: Path) -> None:
    """Remove the supervisor's scratch directory, naming any part left behind."""

    def report(_function: object, path: str, error: tuple[object, BaseException, object]) -> None:
        print(
            f"e2e-netmeasure: could not remove {path} ({error[1]}); delete {scratch} by hand (rm -rf '{scratch}')",
            file=sys.stderr,
        )

    shutil.rmtree(scratch, onerror=report)


def read_counters() -> dict[str, Counters]:
    """Every non-loopback interface's byte and frame counters in this network namespace."""
    counters: dict[str, Counters] = {}
    for line in Path("/proc/net/dev").read_text().splitlines()[2:]:
        name, _, rest = line.partition(":")
        name = name.strip()
        if name == "lo":
            continue
        fields = [int(x) for x in rest.split()]
        counters[name] = Counters(fields[0], fields[1], fields[8], fields[9])
    return counters


def tcp_retrans() -> int:
    rows = [
        r.split() for r in Path("/proc/net/snmp").read_text().splitlines() if r.startswith("Tcp:")
    ]
    return int(dict(zip(rows[0][1:], rows[1][1:]))["RetransSegs"])


def snapshot() -> Snapshot:
    before = time.time_ns()
    counters = read_counters()
    # Read inside the bracket, so a capture's window bounds it too. No test
    # lands a resend between these two reads: they are microseconds apart, so
    # it would take a loop of whole launches to hit, and flake. That the figure
    # read here is a launch's resends is proved by test_recorder.py's
    # test_a_launch_whose_segments_are_resent_records_what_the_capture_shows.
    retrans = tcp_retrans()
    after = time.time_ns()
    summed = (
        Counters(*(sum(column) for column in zip(*counters.values())))
        if counters
        else Counters(0, 0, 0, 0)
    )
    return Snapshot(before, summed, retrans, after)


def private_resolver() -> None:
    """Give the mount namespace a resolv.conf whose nameservers are reachable off-host.

    A host resolving through systemd-resolved's 127.0.0.53 stub has, inside the
    namespace, only its own empty loopback there; the upstream list is the same
    configuration without the stub."""
    subprocess.run(["mount", "--make-rprivate", "/"], check=True)
    current = Path("/etc/resolv.conf").read_text()
    words = [line.split() for line in current.splitlines()]
    servers = [w[1] for w in words if len(w) >= 2 and w[0] == "nameserver"]
    upstream = Path("/run/systemd/resolve/resolv.conf")
    if servers and all(s.startswith("127.") for s in servers) and upstream.exists():
        subprocess.run(["mount", "--bind", str(upstream), "/etc/resolv.conf"], check=True)


# (uid_t)-1 is the kernel's "no id"; every id below it can be mapped.
MAX_ID = 2**32 - 2
# A user id and a group id: both numbers, never one for the other.
Uid = NewType("Uid", int)
Gid = NewType("Gid", int)


def mappable_id(name: str, text: str) -> int:
    if not text.isascii() or not text.isdigit() or int(text) > MAX_ID:
        raise ValueError(f"{name} {text!r} is not a decimal id from 0 to {MAX_ID}")
    return int(text)


class Identity(NamedTuple):
    """The user and group the measurer runs as, which the launch must run as too."""

    uid: Uid
    gid: Gid

    @staticmethod
    def parse(text: str) -> Identity:
        """`UID:GID`, each a decimal id a user namespace can map (0 to 2**32 - 2).

        Raises ValueError naming what is wrong, for the caller to report."""
        uid, colon, gid = text.partition(":")
        if not colon:
            raise ValueError(f"{text!r} is not UID:GID")
        return Identity(Uid(mappable_id("uid", uid)), Gid(mappable_id("gid", gid)))

    def encode(self) -> str:
        return f"{self.uid}:{self.gid}"


def become(identity: Identity, libc: ctypes.CDLL) -> None:
    """In the launch's process, before its exec: be `identity` again.

    pasta's user namespace maps the measurer's user to root, so a launch run
    straight in it reads uid 0 — and a harness that refuses root then refuses
    the run (claude: "--dangerously-skip-permissions cannot be used with
    root/sudo privileges"). A nested user namespace mapping `identity` onto
    that root gives the launch the uid and gid it would have had unmeasured,
    and the same host identity for every file it touches. The namespace's init
    stays root in pasta's namespace, so it can still signal the whole tree."""
    if libc.unshare(CLONE_NEWUSER) != 0:
        raise OSError(
            ctypes.get_errno(), f"unshare(CLONE_NEWUSER): {os.strerror(ctypes.get_errno())}"
        )
    # An unprivileged gid_map needs setgroups denied first.
    Path("/proc/self/setgroups").write_text("deny")
    Path("/proc/self/uid_map").write_text(f"{identity.uid} 0 1\n")
    Path("/proc/self/gid_map").write_text(f"{identity.gid} 0 1\n")


def namespace_init(
    scratch: Path, deadline: float, grace: float, identity: Identity, argv: list[str]
) -> int:
    """Inside pasta's user and network namespace: run the launch as PID 1's child.

    Writes `launched` just before the launch starts — once it runs as
    `identity` — and `result.json` once the whole tree has exited; the
    supervisor asks for a stop by creating `stop`. A stop asked for before the
    launch starts leaves it unstarted, as `result.json` then says: the caller
    has gone, perhaps with the executable. Descendants still running
    `grace` seconds after the launch's own exit are stopped (0: never)."""
    observer = None
    observing = observer_argv()
    if observing is not None:
        # Outside the launch's PID namespace, so it is not part of the tree the
        # init waits for, but inside the network namespace it observes.
        observer = subprocess.Popen(
            [*observing, ",".join(sorted(read_counters()))],
            stdin=subprocess.DEVNULL,
            stdout=subprocess.PIPE,
        )
        if observer.stdout is None or observer.stdout.readline().strip() != b"ready":
            observer.kill()
            sys.exit(
                f"e2e-netmeasure: the observer {observing[0]} exited {observer.wait()} without "
                "reporting ready; run it alone inside `pasta --config-net -- ...` to see its error"
            )
    libc = ctypes.CDLL(None, use_errno=True)
    if libc.unshare(CLONE_NEWNS | CLONE_NEWPID) != 0:
        sys.exit(
            f"e2e-netmeasure: unshare(CLONE_NEWNS|CLONE_NEWPID): "
            f"{os.strerror(ctypes.get_errno())}; {NAMESPACE_ADVICE}"
        )
    child = os.fork()
    if child:
        _, status = os.waitpid(child, 0)
        if observer is not None:
            time.sleep(SETTLE)
            observer.terminate()
            observer.wait()
        return exit_code(status)

    # PID 1 of the launch's PID namespace from here on.
    private_resolver()
    subprocess.run(["mount", "-t", "proc", "proc", "/proc"], check=True)
    stop_requested = False

    def request_stop(*_: object) -> None:
        nonlocal stop_requested
        stop_requested = True

    signal.signal(signal.SIGTERM, request_stop)
    start = snapshot()
    t0 = time.monotonic()

    def as_identity() -> None:
        try:
            become(identity, libc)
        except OSError as error:
            # Held by the supervisor as the reason the launch ran unmeasured.
            os.write(
                2,
                f"e2e-netmeasure: cannot run the launch as uid {identity.uid}: {error}\n".encode(),
            )
            raise
        (scratch / "launched").touch()

    def asked_to_stop() -> bool:
        return stop_requested or (scratch / "stop").exists()

    launch: Optional[subprocess.Popen[bytes]] = None
    launch_exit: Optional[int] = None
    stopped: Optional[Stop] = None
    try:
        if asked_to_stop():
            # Recorded as the stop ending it, which is what its caller asked for.
            stopped, launch_exit = Stop.REQUESTED, 128 + signal.SIGTERM
        else:
            launch = subprocess.Popen(argv, preexec_fn=as_identity)
    except subprocess.SubprocessError:
        # Nothing ran, and `launched` was never written: the supervisor runs
        # the launch directly, its line naming this init's stderr as the reason.
        sys.exit(
            f"e2e-netmeasure: the launch could not be given its own identity; {NAMESPACE_ADVICE}"
        )
    stop_at = t0 + deadline if deadline > 0 else None
    # When the launch's descendants have outstayed it (set once it exits).
    outstayed_at: Optional[float] = None
    kill_at: Optional[float] = None
    while True:
        try:
            pid, status = os.waitpid(-1, os.WNOHANG)
        except ChildProcessError:
            break  # nothing left in the namespace: the tree is over
        if launch is not None and pid == launch.pid:
            launch_exit = exit_code(status)
            launch.returncode = launch_exit
            if grace > 0:
                outstayed_at = time.monotonic() + grace
        if pid:
            continue
        now = time.monotonic()
        if kill_at is None:
            if asked_to_stop():
                stopped = Stop.REQUESTED
            elif stop_at is not None and now >= stop_at:
                stopped = Stop.DEADLINE
            elif outstayed_at is not None and now >= outstayed_at:
                stopped = Stop.DESCENDANT_GRACE
        if kill_at is None and stopped is not None:
            os.kill(-1, signal.SIGTERM)
            kill_at = now + KILL_GRACE
        elif kill_at is not None and now >= kill_at:
            os.kill(-1, signal.SIGKILL)
            kill_at = now + 3600
        time.sleep(0.02)
    seconds = time.monotonic() - t0
    time.sleep(SETTLE)
    end = snapshot()
    result = NamespaceResult(
        end.counters - start.counters,
        end.retrans_segs - start.retrans_segs,
        round(seconds, 3),
        launch_exit,
        Window(start.before_ns, start.after_ns),
        Window(end.before_ns, end.after_ns),
        stopped,
        grace,
    )
    partial = scratch / "result.json.partial"
    partial.write_text(result.to_json())
    os.replace(partial, scratch / "result.json")
    return 0


# Restores, in the namespace's first process, each NAME=VALUE before `--` that
# the exec dropped, then execs what follows. A variable the shell still holds
# came through the exec whole and is left as it is: re-exporting it would undo
# bash's own SHLVL bookkeeping and trip on its read-only UID and the like.
RESTORE_ENVIRONMENT = (
    'while [ "$1" != -- ]; do [[ -v ${1%%=*} ]] || export "$1"; shift; done; shift; exec "$@"'
)
# What bash can export: the restore loop's NAME is a shell identifier. Any
# other name crosses the exec in the environment itself (bash keeps it), since
# a secure exec scrubs only the loader's own variables, all identifiers.
SHELL_NAME = re.compile(rb"[A-Za-z_][A-Za-z0-9_]*")


def through_bash(argv: list[str]) -> list[bytes]:
    """The command pasta starts in the namespace: ARGV, by way of /bin/bash.

    Ubuntu 26.04's passt confines /usr/bin/pasta under its own AppArmor
    profile (`usr.bin.pasta`; 24.04's has none) whose one exec rule is
    `/{usr/,}bin/** Ux`, matched against the path the exec resolves to: pasta
    may start a program that IS under /usr/bin or /bin, so a toolcache or uv
    python is refused with "Failed to start command or shell: Permission
    denied", and so is 26.04's /usr/bin/env, a symlink into
    /usr/lib/cargo/bin/coreutils/ (coreutils-from-uutils). bash is a file in
    /usr/bin there. `Ux` is a secure exec, whose loader drops LD_LIBRARY_PATH,
    TMPDIR and the like, so bash re-sets those from its arguments before it
    execs the interpreter; `-p` keeps it from sourcing $BASH_ENV or importing
    functions on the way. Linux hosts the recorder measures on all have
    /bin/bash (/usr/bin/bash where /bin is merged into /usr); one without it is
    told so by pasta's own "Failed to start command or shell", the line's
    reason."""
    pairs = [k + b"=" + v for k, v in os.environb.items() if SHELL_NAME.fullmatch(k)]
    command = [os.fsencode(word) for word in argv]
    return [
        b"/bin/bash",
        b"-p",
        b"-c",
        RESTORE_ENVIRONMENT.encode(),
        b"bash",
        *pairs,
        b"--",
        *command,
    ]


HOST_LO_TO_NS_LO = "--host-lo-to-ns-lo"
# pasta's inbound TCP rule, one spelling per generation, newest first: each
# makes a port the launch binds — any port — answer on host loopback, landing
# on the namespace's loopback. Only the first that pasta starts with is used.
#   * 20260728 on: `auto` alone leaves out the ephemeral range, where every
#     port reserved by binding port 0 comes from (oneharness's control ports
#     among them), so the range is named, host loopback only, still only once
#     bound (`,auto`). Earlier ones refuse the spelling, or (2025's) take it as
#     "bind every port now" and fail on port 1, which this user may not bind.
#   * 2025 to 20260120 (Ubuntu 26.04's): `auto` covers every port, but a
#     forward lands on the namespace's external address, where a server on
#     127.0.0.1 (`opencode serve`) answers with a reset, unless told the flag.
#   * Before (Ubuntu 24.04's): no such flag; `auto` already lands on loopback.
INBOUND_TCP = (
    ("-t", "127.0.0.1/1-65535,auto", HOST_LO_TO_NS_LO),
    ("-t", "auto", HOST_LO_TO_NS_LO),
    ("-t", "auto"),
)
OTHER_PORTS = ("-u", "none", "-T", "none", "-U", "none")
TRIAL = ("/bin/bash", "-c", ":")
# Far above the fraction of a second a namespace takes to start and run `:`.
TRIAL_TIMEOUT = 10.0


def inbound_tcp(pasta: str, timeout: float = TRIAL_TIMEOUT) -> list[str]:
    """The first INBOUND_TCP spelling this pasta starts a namespace with.

    Tried rather than read off `--help`, which does not list the flag on every
    build that takes it. The trial runs bash, which 26.04's confined pasta may
    start (`through_bash`). A trial that cannot be spawned, exits non-zero or
    outlasts TIMEOUT seconds rules its spelling out. None starting leaves the
    oldest, so the real launch fails on whatever stopped them and says so in
    its line."""
    for spelling in INBOUND_TCP:
        try:
            trial = subprocess.run(
                [pasta, "--config-net", "--quiet", "-4", *spelling, *OTHER_PORTS, "--", *TRIAL],
                stdin=subprocess.DEVNULL,
                stdout=subprocess.DEVNULL,
                stderr=subprocess.DEVNULL,
                timeout=timeout,
            )
        except (OSError, subprocess.TimeoutExpired):
            continue
        if trial.returncode == 0:
            return list(spelling)
    return list(INBOUND_TCP[-1])


def supervise(args: argparse.Namespace, pasta: str, scratch: Path, life: int) -> Outcome:
    """In its own session: run pasta, stop the namespace if the shim goes, write the line."""
    t0 = time.monotonic()
    inner = through_bash(
        [
            sys.executable,
            os.path.abspath(__file__),
            "--_init",
            str(scratch),
            "--_as",
            Identity(Uid(os.getuid()), Gid(os.getgid())).encode(),
            "--",
            *args.argv,
        ]
    )
    # Inbound TCP (`inbound_tcp`): a port a launch listens on inside the
    # namespace is forwarded from the host's, so a control server oneharness
    # dials on loopback (opencode's `serve`) answers there. A host-loopback connection
    # is spliced socket to socket, never through the TAP, so it adds nothing
    # to the counters. Nothing else crosses: no UDP, nothing outbound to the
    # host's own ports.
    port_rules = [*inbound_tcp(pasta), *OTHER_PORTS]
    try:
        pasta_run = subprocess.Popen(
            [
                os.fsencode(pasta),
                b"--config-net",
                b"--quiet",
                b"-4",
                *map(os.fsencode, port_rules),
                b"--",
                *inner,
            ],
            stderr=subprocess.PIPE,
        )
    except OSError as error:
        return Outcome(
            Ending.UNLAUNCHED, reason=f"cannot start pasta ({pasta}): {error}; {NAMESPACE_ADVICE}"
        )
    if pasta_run.stderr is None:  # stderr=PIPE always gives one; this narrows the type
        raise RuntimeError("pasta started without its stderr pipe")
    stderr_tail = b""
    # What pasta and the namespace's init say before the launch starts is the
    # recorder's, not the launch's: held back, it reaches stderr only once the
    # launch starts, and a namespace that never starts it leaves it to the
    # line's `reason` alone — else a harness run directly after a refused
    # namespace (`Couldn't write to /proc/self/uid_map` where AppArmor
    # restricts user namespaces) would carry pasta's errors as its own.
    held: Optional[bytes] = b""
    # The caller reading this stderr may be gone — oneharness SIGKILLed with
    # the suite — while the launch still writes during its stop. A relay that
    # cannot write is dropped, not raised: the line is still this process's
    # to write, and its marker to remove.
    relaying = True

    def relay(data: bytes) -> None:
        nonlocal relaying
        if relaying:
            try:
                os.write(2, data)
            except OSError:
                relaying = False

    errors = pasta_run.stderr.fileno()
    watched = [life, errors]
    # Until pasta's stderr closes — the namespace's last process has exited —
    # relay it, and watch the shim: its end of `life` closing is the cue to stop.
    while errors in watched:
        ready, _, _ = select.select(watched, [], [])
        for stream in ready:
            chunk = os.read(stream, 65536)
            if stream == life:
                if not chunk:
                    (scratch / "stop").touch()
                    watched.remove(life)
            elif chunk:
                stderr_tail = (stderr_tail + chunk)[-2000:]
                if held is None:
                    relay(chunk)
                elif (scratch / "launched").exists():
                    relay(held + chunk)
                    held = None
                else:
                    held += chunk
            else:
                watched.remove(stream)
    if held is not None and (scratch / "launched").exists():
        relay(held)
    pasta_code = pasta_run.wait()
    result_path = scratch / "result.json"
    if result_path.exists():
        # An unreadable result raises here, into the supervisor's one failure
        # path (in measure), which records the launch as unmeasured, saying why.
        result = NamespaceResult.from_json(result_path.read_text())
        windows = os.environ.get("OH_E2E_NET_WINDOWS")
        if windows is not None:
            Path(windows).write_text(
                json.dumps({"start": asdict(result.start), "end": asdict(result.end)})
            )
        append_line(args.line_file, result.line(args.launch_id))
        return Outcome(Ending.EXITED, code=result.exit if result.exit is not None else 137)
    said = stderr_tail.decode(errors="replace").strip().replace("\n", " | ")[-500:] or "no message"
    if not (scratch / "launched").exists():
        return Outcome(
            Ending.UNLAUNCHED,
            reason=f"the measuring namespace could not start (pasta exit {pasta_code}: {said}); {NAMESPACE_ADVICE}",
        )
    append_line(
        args.line_file,
        Unavailable(
            args.launch_id,
            f"the measuring namespace ended without a measurement (pasta exit {pasta_code}: {said}); "
            "rerun the launch, and if it recurs run scripts/e2e-netmeasure.py by hand around it",
            round(time.monotonic() - t0, 3),
            None,
        ),
    )
    return Outcome(Ending.EXITED, code=137)


# The stops a caller sent while the launch's own signal handling was not yet in
# place. The shim ignores TERM/INT/HUP from its `start` line until `defer_stops`
# replaces that here, before anything is spawned (an inherited ignore would
# reach the launch): a stop sent while the shim or this interpreter is still
# starting would otherwise end the launch with a `start` and no line. One sent
# before the replacement is dropped, so the launch runs and is recorded; one
# sent after it, or sent while a caller had it blocked, is held here and
# delivered once the handlers below exist.
DEFERRED_STOPS: list[int] = []


def stops() -> tuple[signal.Signals, ...]:
    # A function, not a constant: SIGHUP is POSIX-only, and the tests import
    # this module on Windows too.
    return (signal.SIGTERM, signal.SIGINT, signal.SIGHUP)


def defer_stops() -> None:
    for signum in stops():
        signal.signal(signum, lambda n, _f: DEFERRED_STOPS.append(n))
    # A blocked mask survives exec and would pass to the launch, which then
    # could not be stopped; unblocked, a stop already pending is held above.
    signal.pthread_sigmask(signal.SIG_UNBLOCK, stops())


@dataclass(frozen=True)
class StartRecord:
    """A launch's `start` line, in the fields and order scripts/e2e-netshim.sh
    writes them."""

    suite: str
    phase: str
    harness: str
    kind: str
    launch_id: LaunchId
    argv: tuple[str, ...]

    @staticmethod
    def parse(text: str, launch_id: str) -> Optional[StartRecord]:
        """`text` as the shim's start record for `launch_id`, or None when it is
        anything else — the budget step could not place a start of another
        shape."""
        try:
            start = json.loads(text)
        except ValueError:
            return None
        names = [field.name for field in fields(StartRecord)]
        if not isinstance(start, dict) or set(start) != set(names):
            return None
        strings = [start[name] for name in names if name != "argv"]
        argv = start["argv"]
        if not all(isinstance(value, str) for value in strings):
            return None
        if not isinstance(argv, list) or not all(isinstance(word, str) for word in argv):
            return None
        if start["launch_id"] != launch_id:
            return None
        suite, phase, harness, kind, _ = strings
        return StartRecord(suite, phase, harness, kind, LaunchId(launch_id), tuple(argv))

    def line(self) -> str:
        """The record as one JSONL line, whatever the caller's spelling."""
        return json.dumps(asdict(self), ensure_ascii=False, separators=(",", ":"))


def record_start(args: argparse.Namespace, owners: tuple[int, ...] = ()) -> Optional[str]:
    """Make the launch's pending marker, naming its `owners`' pids, then append
    its `start` line — in that order, so no start line is ever written without
    one. None once both are in (or there is no start line to write); otherwise
    why not, with neither left behind where that can be helped."""
    if args.start_line is None:
        return None
    pending = args.pending
    markers = os.path.dirname(pending)
    try:
        os.makedirs(markers, exist_ok=True)
        with open(pending, "w") as marker:
            marker.write(" ".join(map(str, owners)))
    except OSError as error:
        return (
            f"cannot create {pending} ({error}); check that "
            f"{os.path.dirname(args.line_file)} is writable, then rerun"
        )
    try:
        fd = os.open(args.line_file, os.O_WRONLY | os.O_APPEND | os.O_CREAT, 0o644)
        try:
            os.write(fd, (args.start_line + "\n").encode())
        finally:
            os.close(fd)
    except OSError as error:
        try:
            os.unlink(pending)
        except OSError:
            return (
                f"cannot append to {args.line_file} ({error}), nor remove its pending marker "
                f"{pending}, which the budget step would wait on; check that "
                f"{os.path.dirname(args.line_file)} is writable, remove the marker, then rerun"
            )
        return f"cannot append to {args.line_file} ({error}); check that its directory is writable"
    return None


def start_recorded(args: argparse.Namespace) -> bool:
    """Whether the launch's `start` line is in its file: a measurement line
    with no start would be one the budget step cannot place."""
    if args.start_line is None:
        return True
    try:
        text = Path(args.line_file).read_text(errors="replace")
    except OSError:
        return False
    for line in text.splitlines():
        try:
            record = json.loads(line)
        except ValueError:
            continue
        if (
            isinstance(record, dict)
            and "suite" in record
            and record.get("launch_id") == args.launch_id
        ):
            return True
    return False


def run_direct(args: argparse.Namespace, reason: str, life: int) -> Outcome:
    """In the supervisor: run the launch without the namespace, in a process
    group of its own, and record why it was not measured. The stop the shim
    relays over `life` reaches the launch's group as the same signal, and
    SIGKILL follows KILL_GRACE later if any of the group is still there —
    whether or not the launch itself has exited by then."""
    t0 = time.monotonic()
    try:
        launch = subprocess.Popen(args.argv, start_new_session=True)
    except OSError as error:
        append_line(args.line_file, Unavailable(args.launch_id, reason, 0.0, 127))
        remove_pending(args.pending)
        print(
            f"e2e-netshim: cannot start {args.argv[0]}: {error}; check that the harness is still "
            "installed there (the shim resolved it at setup), then rerun the suite to resolve it again",
            file=sys.stderr,
        )
        return Outcome(Ending.EXITED, code=127)
    stop = signal.SIGTERM
    watching = True
    kill_at: Optional[float] = None
    while True:
        try:
            code = launch.wait(timeout=0.05)
            break
        except subprocess.TimeoutExpired:
            pass
        if watching and select.select([life], [], [], 0)[0]:
            chunk = os.read(life, 64)
            if chunk:
                stop = signal.Signals(chunk[0])
                continue
            watching = False
            signal_group(launch.pid, stop)
            kill_at = time.monotonic() + KILL_GRACE
        elif kill_at is not None and time.monotonic() >= kill_at:
            signal_group(launch.pid, signal.SIGKILL)
            kill_at = None
    if kill_at is not None:
        # The leader obeyed the stop, but what it started in its group may
        # not have: they get the rest of the grace, then the same SIGKILL.
        while group_alive(launch.pid) and time.monotonic() < kill_at:
            time.sleep(0.05)
        signal_group(launch.pid, signal.SIGKILL)
        # SIGKILL lands asynchronously; return once the group is reaped, so
        # nothing the launch started outlives this record of it.
        settled = time.monotonic() + REAP_WAIT
        while group_alive(launch.pid) and time.monotonic() < settled:
            time.sleep(0.02)
    code = 128 - code if code < 0 else code
    append_line(
        args.line_file, Unavailable(args.launch_id, reason, round(time.monotonic() - t0, 3), code)
    )
    remove_pending(args.pending)
    return Outcome(Ending.EXITED, code=code)


def signal_group(group: int, signum: int) -> None:
    try:
        os.killpg(group, signum)
    except (ProcessLookupError, PermissionError):
        pass  # the whole group is already gone, or only its unreaped members are left


def group_alive(group: int) -> bool:
    """Whether any of `group` is still running. On Darwin a group whose
    members have all exited but are not yet reaped answers EPERM, not ESRCH:
    kill(2) fails a group "if any members of the group could not be
    signaled", and XNU signals no zombie. Every member here is this user's
    own launch, so EPERM means only those exited members are left."""
    try:
        os.killpg(group, 0)
    except (ProcessLookupError, PermissionError):
        return False
    return True


def run_launch(args: argparse.Namespace, life: int, owners: tuple[int, ...] = ()) -> Outcome:
    """The supervisor's whole work: record the start, run the launch —
    measured where the namespace can be built, else directly — and record it.
    `owners` are the pids its pending marker names."""
    refusal = record_start(args, owners)
    if refusal is not None:
        return Outcome(Ending.REFUSED, code=126, reason=refusal)
    if args.unmeasured is not None:
        return run_direct(args, args.unmeasured, life)
    pasta = shutil.which("pasta")
    if pasta is None:
        return run_direct(args, f"no pasta on PATH; {NAMESPACE_ADVICE}", life)
    scratch = Path(tempfile.mkdtemp(prefix="oh-netmeasure-"))
    try:
        try:
            outcome = supervise(args, pasta, scratch, life)
        except Unrecorded:
            outcome = Outcome(Ending.EXITED, code=UNRECORDED)
        except Exception as error:
            # The launch still gets a line: run it directly if it never
            # started, else record why it went unmeasured.
            traceback.print_exc()
            reason = (
                f"the measuring supervisor failed ({error!r}; its traceback is on stderr); rerun "
                "the launch, and if it recurs report that traceback against scripts/e2e-netmeasure.py"
            )
            if (scratch / "launched").exists():
                try:
                    append_line(args.line_file, Unavailable(args.launch_id, reason, 0.0, None))
                    outcome = Outcome(Ending.EXITED, code=137)
                except Unrecorded:
                    outcome = Outcome(Ending.EXITED, code=UNRECORDED)
            else:
                outcome = Outcome(Ending.UNLAUNCHED, reason=reason)
    finally:
        remove_scratch(scratch)
    if outcome.ending is Ending.UNLAUNCHED:
        return run_direct(args, outcome.reason, life)
    return outcome


def measure(args: argparse.Namespace) -> int:
    life_r, life_w = os.pipe()
    done_r, done_w = os.pipe()
    # Either may still write the launch's line, so the marker names both.
    measurer = os.getpid()
    supervisor = os.fork()
    if supervisor == 0:
        # Out of the caller's process group before anything is written: a
        # group SIGKILL from here on cannot reach the writer, and one before
        # this leaves nothing written.
        os.setsid()
        os.close(life_w)
        os.close(done_r)
        try:
            try:
                outcome = run_launch(args, life_r, (os.getpid(), measurer))
            except Unrecorded:
                outcome = Outcome(Ending.EXITED, code=UNRECORDED)
            if outcome.ending is Ending.EXITED:
                remove_pending(args.pending)
            try:
                os.write(done_w, outcome.encode())
            except BrokenPipeError:
                pass  # the shim is gone — signalled away — and the line already recorded
        finally:
            os._exit(0)
    os.close(life_r)
    os.close(done_w)

    def let_go(signum: int = signal.SIGTERM, _frame: object = None) -> None:
        # The stop, then the pipe's close — the supervisor's cue to stop the
        # launch; this process keeps waiting for the launch's exit status.
        try:
            os.write(life_w, bytes([signum]))
            os.close(life_w)
        except OSError:
            pass

    for signum in stops():
        signal.signal(signum, let_go)
    if DEFERRED_STOPS:
        let_go(DEFERRED_STOPS[0])
    message = b""
    while True:
        try:
            chunk = os.read(done_r, 4096)
        except InterruptedError:
            continue
        if not chunk:
            break
        message += chunk
    os.waitpid(supervisor, 0)
    outcome = Outcome.decode(message)
    # llmlint: ignore[structural_pattern_matching] Linted and type-checked at the uv workspace's Python 3.9 floor, where `match` does not parse; the outcome is a closed Enum told apart by identity.
    if outcome is None:
        if not start_recorded(args):
            # Lost before its start line: nothing was launched or recorded.
            remove_pending(args.pending)
            print(
                f"e2e-netmeasure: launch {args.launch_id}: the measuring supervisor ended before "
                "recording it, so it did not run; rerun it",
                file=sys.stderr,
            )
            return 137
        reason = (
            "the measuring supervisor ended without reporting, so this launch's bytes are "
            "unknown; rerun it, and if it recurs run scripts/e2e-netmeasure.py by hand around it"
        )
        print(f"e2e-netmeasure: launch {args.launch_id}: {reason}", file=sys.stderr)
        append_line(args.line_file, Unavailable(args.launch_id, reason, 0.0, None))
        remove_pending(args.pending)
        return 137
    if outcome.ending is Ending.REFUSED:
        print(f"e2e-netshim: {outcome.reason}", file=sys.stderr)
        return 126
    return outcome.code


def main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--line-file")
    parser.add_argument("--launch-id")
    parser.add_argument("--pending", help="a marker file to remove once the line is written")
    parser.add_argument("--start-line", help="the launch's start line, written before it runs")
    parser.add_argument("--unmeasured", help="run the launch directly, recording this reason")
    parser.add_argument("--_init", dest="init", help=argparse.SUPPRESS)
    parser.add_argument("--_as", dest="identity", help=argparse.SUPPRESS)
    parser.add_argument("argv", nargs=argparse.REMAINDER)
    args = parser.parse_args(argv)
    if args.argv[:1] == ["--"]:
        args.argv = args.argv[1:]
    if not args.argv:
        parser.error("give the launch's argv after --")
    if args.init:
        if args.identity is None:
            parser.error("--_init needs --_as UID:GID, the identity the launch runs as")
        try:
            identity = Identity.parse(args.identity)
        except ValueError as error:
            parser.error(f"--_as: {error}")
        return namespace_init(
            Path(args.init), deadline_seconds(), descendant_grace_seconds(), identity, args.argv
        )
    if not args.line_file or not args.launch_id:
        parser.error("--line-file and --launch-id are required")
    if args.start_line is not None:
        start = StartRecord.parse(args.start_line, args.launch_id)
        if start is None:
            parser.error(
                "--start-line must be the shim's start record: a JSON object of exactly "
                "suite, phase, harness, kind and launch_id (strings) and argv (a list of "
                "strings), whose launch_id is --launch-id"
            )
        args.start_line = start.line()
        if not args.pending:
            parser.error("--start-line needs --pending, the marker made before it")
    defer_stops()
    # Refuse a bad value before anything runs, not inside the namespace.
    deadline_seconds()
    descendant_grace_seconds()
    observer_argv()
    try:
        return measure(args)
    except Unrecorded:
        # The launch ran but its line is not in (append_line said why): an
        # unrecorded launch must not pass for a recorded one.
        remove_pending(args.pending)
        return UNRECORDED


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
