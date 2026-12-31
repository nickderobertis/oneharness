"""The network recorder, driven as a live suite drives it: through the real shim.

The measuring cases need Linux, pasta and unprivileged user namespaces; where
those are absent they skip saying why, unless OH_NET_NO_SKIP=1 (CI's Linux leg)
makes that a failure. The fallback and refusal cases run everywhere.
"""

from __future__ import annotations

import asyncio
import contextlib
import importlib.util
import json
import os
import shlex
import shutil
import signal
import subprocess
import sys
import threading
import time
import unittest
from pathlib import Path
from types import ModuleType
from typing import NamedTuple

from observer import Frame, Segment, read_capture
from support import (
    BASH,
    NETMEASURE,
    NETSHIM,
    OBSERVER,
    SCRIPTS,
    THROUGH,
    TRANSFER,
    WINDOWS,
    LaunchId,
    Record,
    lines,
    measurements,
    need_recorder,
    pasta_stand_in,
    path_without,
    recorder_unavailable,
    run_shim,
    scratch,
    server,
    starts,
    transfer_argv,
)

# The fields of the recorder's own unmeasured line (`Unavailable` in
# scripts/e2e-netmeasure.py), which every unmeasured line the shim writes itself
# must carry exactly. Pinned against the measurer's real output by
# Arguments.test_the_measurer_s_unmeasured_line_carries_exactly_the_pinned_fields.
UNAVAILABLE_FIELDS = frozenset({"launch_id", "reason", "seconds", "exit", "method"})

DOWN = 5_000_000
UP = 3_000_000
UNRELATED = 7_777_777
# The user namespaces Linux nests at most, the initial one's children included
# (`parent_ns->level > 32` refuses a 34th level, kernel/user_namespace.c).
USERNS_LEVELS = 33


# The least MSS Linux sends with (net.ipv4.tcp_min_snd_mss's default), for a
# connection whose SYNs the capture shows no MSS option on.
TCP_MIN_SND_MSS = 48
# The most TCP options a segment carries, which its MSS is reduced by.
TCP_OPTIONS_MAX = 40


def frame_sums(frames: list[Frame], direction: str, low: int, high: int) -> int:
    return sum(f.length for f in frames if f.direction == direction and low <= f.stamp_ns <= high)


class Window(NamedTuple):
    """A counter read's wall-clock bracket (OH_E2E_NET_WINDOWS's start or end)."""

    before_ns: int
    after_ns: int


class SentSpace(NamedTuple):
    """The sequence space one connection has sent so far."""

    first_seq: int
    # One past the furthest sent, as an offset from `first_seq`.
    end_offset: int


class Resent(NamedTuple):
    """A namespace-sent frame whose sequence space was already sent."""

    stamp_ns: int
    # The most segments the kernel can have counted for it: a GSO frame is
    # several, each at least the connection's least MSS long.
    segments: int


def resent(frames: list[Frame]) -> list[Resent]:
    """Every frame the namespace sent (tx) that carries sequence space its
    connection had already sent, in capture order: what /proc/net/snmp's
    RetransSegs counts. A segment occupying no sequence space (a pure ACK, a
    keepalive or zero-window probe, a RST) is never one."""
    sent: dict[tuple[str, str], SentSpace] = {}  # by (source, destination)
    mss: dict[frozenset[str], int] = {}
    out: list[Resent] = []
    for frame in sorted(frames, key=lambda f: f.stamp_ns):
        segment = frame.tcp
        if segment is None:
            continue
        if segment.syn and segment.mss is not None:
            pair = frozenset((segment.source, segment.destination))
            mss[pair] = min(mss.get(pair, segment.mss), segment.mss)
        if frame.direction != "tx" or segment.seq_length == 0:
            continue
        key = (segment.source, segment.destination)
        space = sent.get(key, SentSpace(segment.seq, 0))
        # Sequence numbers wrap modulo 2**32.
        offset = (segment.seq - space.first_seq) % 2**32
        if offset < space.end_offset:
            least = mss.get(frozenset(key), TCP_MIN_SND_MSS + TCP_OPTIONS_MAX) - TCP_OPTIONS_MAX
            least = max(least, TCP_MIN_SND_MSS)
            out.append(Resent(frame.stamp_ns, max(1, -(-segment.seq_length // least))))
        sent[key] = space._replace(end_offset=max(space.end_offset, offset + segment.seq_length))
    return out


def assert_retransmissions_bounded(
    case: unittest.TestCase, frames: list[Frame], recorded: int, start: Window, end: Window
) -> None:
    """The recorded RetransSegs delta against the capture, bounded as the byte
    counters are: at least one segment for each resent frame stamped between
    the two counter reads (inner), at most the segments of those stamped from
    the start of the first read to the end of the last (outer)."""
    again = resent(frames)
    inner = sum(1 for r in again if start.after_ns <= r.stamp_ns <= end.before_ns)
    outer = sum(r.segments for r in again if start.before_ns <= r.stamp_ns <= end.after_ns)
    case.assertLessEqual(
        inner, recorded, "retransmits: the counter missed segments the capture shows resent"
    )
    case.assertLessEqual(
        recorded, outer, "retransmits: the counter exceeds every segment the capture shows resent"
    )


async def read_from_loopback(port: int, *, deadline: float) -> int:
    """Every byte a listener on host loopback PORT sends, dialing it until it
    answers: a refused or reset dial is retried every 0.2 s until DEADLINE (a
    `time.monotonic()` reading), when what was read so far is returned. Each
    dial and read is held to 5 s, and each connection is closed before the
    next is opened."""
    received = 0
    while True:
        try:
            reader, writer = await asyncio.wait_for(
                asyncio.open_connection("127.0.0.1", port), timeout=5
            )
        except (ConnectionRefusedError, ConnectionResetError):
            if time.monotonic() > deadline:
                return received
            await asyncio.sleep(0.2)
            continue
        try:
            while data := await asyncio.wait_for(reader.read(65536), timeout=5):
                received += len(data)
            return received
        except ConnectionResetError:
            if time.monotonic() > deadline:
                return received
        finally:
            writer.close()
            # A peer that reset the connection has nothing left to flush.
            with contextlib.suppress(ConnectionError):
                await writer.wait_closed()
        await asyncio.sleep(0.2)


class MeasuredLaunch(unittest.TestCase):
    def test_a_started_namespace_preserves_early_and_late_harness_stderr(self) -> None:
        need_recorder(self)
        tmp = scratch(self)
        real = tmp / "stderr-double"
        real.write_text(
            "#!/usr/bin/env bash\n"
            "set -euo pipefail\n"
            "printf 'early harness diagnostic\\n' >&2\n"
            "sleep 0.1\n"
            "printf 'late harness diagnostic\\n' >&2\n"
            "exit 7\n"
        )
        real.chmod(0o755)
        run = run_shim(tmp, [str(real)], ["exec", "probe"])
        self.assertEqual(run.returncode, 7, run.stderr)
        self.assertEqual(run.stderr, b"early harness diagnostic\nlate harness diagnostic\n")
        records = lines(tmp / "codex.jsonl")
        (start,) = starts(records)
        (line,) = measurements(records, start["launch_id"])
        self.assertEqual((line["method"], line["exit"]), ("netns-pasta", 7))

    def test_the_launch_runs_as_the_measurer_s_own_user_not_the_namespace_s_root(self) -> None:
        # pasta's user namespace maps this user to root; a launch that read
        # uid 0 there was refused by claude ("--dangerously-skip-permissions
        # cannot be used with root/sudo privileges").
        need_recorder(self)
        tmp = scratch(self)
        run = run_shim(tmp, ["/bin/sh", "-c", "id -u; id -g"], ["exec", "probe"])
        self.assertEqual(run.returncode, 0, run.stderr)
        self.assertEqual(run.stdout.decode().split(), [str(os.getuid()), str(os.getgid())])
        records = lines(tmp / "codex.jsonl")
        (start,) = starts(records)
        (line,) = measurements(records, start["launch_id"])
        self.assertEqual(line["method"], "netns-pasta", line)

    def test_a_launch_that_cannot_be_given_its_own_identity_runs_directly_once_saying_why(
        self,
    ) -> None:
        # The shim runs USERNS_LEVELS - 1 user namespaces deep, so pasta's is
        # the deepest the kernel allows and the nested one `become` asks for
        # is refused (ENOSPC): the launch must not run as the namespace's root
        # instead, nor twice, and its line must say why it went unmeasured.
        need_recorder(self)
        if shutil.which("unshare") is None:
            self.fail("unshare (util-linux) is not on PATH; install it to nest user namespaces")
        tmp = scratch(self)
        ran = tmp / "ran"
        real = tmp / "counting-double"
        real.write_text(f"#!/usr/bin/env bash\nid -u >>{shlex.quote(str(ran))}\n")
        real.chmod(0o755)
        nest = ["unshare", "--user", "--map-current-user"] * (USERNS_LEVELS - 1)
        run = run_shim(tmp, [str(real)], ["exec", "x"], prefix=nest, env={"TMPDIR": str(tmp)})
        self.assertEqual(run.returncode, 0, run.stderr)
        self.assertEqual(ran.read_text().split(), [str(os.getuid())], "not run once as this user")
        records = lines(tmp / "codex.jsonl")
        (start,) = starts(records)
        (line,) = measurements(records, start["launch_id"])
        self.assertEqual(line["method"], "unavailable", line)
        self.assertIn(f"cannot run the launch as uid {os.getuid()}", line["reason"])
        self.assertIn("unshare(CLONE_NEWUSER)", line["reason"])
        self.assertNotIn(b"cannot run the launch as uid", run.stderr)
        self.assertFalse(list((tmp / ".pending").glob("*")))
        self.assertEqual(list(tmp.glob("oh-netmeasure-*")), [])

    def test_a_port_the_launch_listens_on_answers_on_host_loopback_and_is_not_counted(
        self,
    ) -> None:
        # oneharness dials opencode's control server (`opencode serve`, which
        # the shim measures) on 127.0.0.1; with no inbound forwarding that
        # port existed only in the namespace and every dial was refused, and a
        # newer pasta forwarding to the namespace's external address reset it.
        need_recorder(self)
        tmp = scratch(self)
        import socket

        with socket.socket() as reserve:
            reserve.bind(("127.0.0.1", 0))
            port = reserve.getsockname()[1]
        body = 4_000_000
        listener = tmp / "listener.py"
        listener.write_text(
            "import socket, sys\n"
            "with socket.socket() as s:\n"
            "    s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)\n"
            "    s.bind(('127.0.0.1', int(sys.argv[1])))\n"
            "    s.listen(1)\n"
            "    s.settimeout(60)\n"
            "    conn, _ = s.accept()\n"
            f"    conn.sendall(b'x' * {body})\n"
            "    conn.close()\n"
        )
        result: dict[str, subprocess.CompletedProcess[bytes]] = {}
        launch = threading.Thread(
            target=lambda: result.update(
                run=run_shim(tmp, [sys.executable, str(listener), str(port)], ["serve", "probe"])
            )
        )
        launch.start()
        received = asyncio.run(read_from_loopback(port, deadline=time.monotonic() + 30))
        launch.join()
        run = result["run"]
        self.assertEqual(received, body, "the launch's listener never answered on host loopback")
        self.assertEqual(run.returncode, 0, run.stderr)
        records = lines(tmp / "codex.jsonl")
        (start,) = starts(records)
        (line,) = measurements(records, start["launch_id"])
        self.assertEqual(line["method"], "netns-pasta", line)
        # Spliced socket to socket, the served bytes never crossed the TAP.
        self.assertLess(line["rx_bytes"] + line["tx_bytes"], body // 100, line)

    def test_counts_exactly_what_crossed_the_namespace_boundary_against_an_independent_capture(
        self,
    ) -> None:
        need_recorder(self)
        tmp = scratch(self)
        serving = server(self)
        heartbeat = tmp / "heartbeat"
        unrelated: dict[str, int] = {}

        # llmlint: ignore-block[async_typed_clients_at_boundaries] An unrelated host process moving opaque bytes from the tests' own loopback server, which the recorder must not count; no service API exists for a typed client to model.
        def unrelated_download() -> None:
            # A host process outside the launch, moving more than the launch
            # does across the whole of it, through the same server.
            import socket

            with socket.create_connection(("127.0.0.1", serving.port)) as conn:
                conn.sendall(f"GET {UNRELATED} 4.0\n".encode())
                got = 0
                while got < UNRELATED:
                    data = conn.recv(65536)
                    if not data:
                        break
                    got += len(data)
            unrelated["received"] = got

        # llmlint: ignore-end[async_typed_clients_at_boundaries]

        other = threading.Thread(target=unrelated_download)
        other.start()
        time.sleep(0.3)
        capture, windows = tmp / "capture.json", tmp / "windows.json"
        run = run_shim(
            tmp,
            transfer_argv(serving.port, DOWN, UP, "--detach", "--heartbeat", str(heartbeat)),
            ["exec", "--json", "probe"],
            env={
                "OH_E2E_PHASE": "self-check",
                "OH_E2E_NET_OBSERVER": json.dumps([sys.executable, str(OBSERVER), str(capture)]),
                "OH_E2E_NET_WINDOWS": str(windows),
            },
        )
        other.join()
        self.assertEqual(run.returncode, 0, run.stderr)
        self.assertEqual(unrelated.get("received"), UNRELATED)
        records = lines(tmp / "codex.jsonl")
        (start,) = starts(records)
        self.assertEqual(
            (start["phase"], start["kind"], start["harness"], start["suite"]),
            ("self-check", "exec", "codex", "codex"),
        )
        (line,) = measurements(records, start["launch_id"])
        self.assertEqual(line["method"], "netns-pasta", line)
        # The detached child moved its payloads after the launch's own process
        # had exited, and they are in the figure.
        beats = heartbeat.read_text().splitlines()
        self.assertGreater(len(beats), 2)
        observed = read_capture(capture)
        frames = observed.frames
        window = json.loads(windows.read_text())
        start, end = window["start"], window["end"]
        self.assertEqual(
            observed.drops, 0, "the capture dropped frames, so it cannot vouch for the counters"
        )
        self.assertEqual(observed.truncated, 0)
        self.assertLess(
            observed.ready_ns,
            start["before_ns"],
            "the capture began after the first counter read",
        )
        self.assertGreater(
            observed.stopped_ns,
            end["after_ns"],
            "the capture ended before the last counter read",
        )
        for direction, recorded, payload in (
            ("rx", line["rx_bytes"], DOWN),
            ("tx", line["tx_bytes"], UP),
        ):
            outer = frame_sums(frames, direction, start["before_ns"], end["after_ns"])
            inner = frame_sums(frames, direction, start["after_ns"], end["before_ns"])
            self.assertLessEqual(
                inner, recorded, f"{direction}: the counters missed captured frames"
            )
            self.assertLessEqual(
                recorded, outer, f"{direction}: the counters exceed every captured frame"
            )
            # Headers and control frames are in it: payload-only accounting
            # would sit below even the inner bound.
            self.assertGreater(
                inner, payload, f"{direction}: capture holds no more than the payload"
            )
        self.assertLess(
            line["rx_bytes"], DOWN + UNRELATED // 2, "the unrelated transfer was counted"
        )
        self.assertLess(line["tx_bytes"], UP + UNRELATED // 2)
        # The payload estimates are the counters less 54 B per captured frame.
        # A resent segment is a frame like any other here: it adds its bytes
        # and one frame, so these hold with retransmits as without them.
        for direction, total, estimate in (
            ("rx", "rx_bytes", "payload_rx_estimate"),
            ("tx", "tx_bytes", "payload_tx_estimate"),
        ):
            counted = [
                f
                for f in frames
                if f.direction == direction and start["before_ns"] <= f.stamp_ns <= end["after_ns"]
            ]
            inner = [f for f in counted if start["after_ns"] <= f.stamp_ns <= end["before_ns"]]
            if len(inner) == len(counted):
                self.assertEqual(line[estimate], line[total] - 54 * len(counted), direction)
        self.assertGreaterEqual(line["payload_rx_estimate"], DOWN)
        self.assertGreaterEqual(line["payload_tx_estimate"], UP)
        # The capture decoded the launch's TCP, so it can vouch for resends.
        self.assertGreaterEqual(
            sum(f.tcp.payload for f in frames if f.direction == "tx" and f.tcp is not None),
            UP,
            "the capture decoded less TCP payload than the launch sent",
        )
        # A loaded host resends segments even on the namespace's lossless link
        # (seven on one hosted runner), so the figure is held to what the
        # capture shows resent in the same window, not to zero.
        assert_retransmissions_bounded(
            self,
            frames,
            line["namespace_tcp_retrans_segs"],
            Window(start["before_ns"], start["after_ns"]),
            Window(end["before_ns"], end["after_ns"]),
        )
        self.assertFalse(list((tmp / ".pending").glob("*")), "a pending marker outlived its line")

    def test_a_launch_whose_segments_are_resent_records_what_the_capture_shows(self) -> None:
        # The launch dials a host listener whose accept queue is full, so the
        # host drops pasta's onward dial, the launch's SYN goes unanswered and
        # its kernel resends it (first after 1 s) until it gives up.
        need_recorder(self)
        tmp = scratch(self)
        import socket

        listener = socket.create_server(("127.0.0.1", 0), backlog=0)
        self.addCleanup(listener.close)
        filler = socket.create_connection(listener.getsockname())
        self.addCleanup(filler.close)
        dialer = tmp / "dialer.py"
        dialer.write_text(
            "import socket, sys\n"
            f"sys.path.insert(0, {str(TRANSFER.parent)!r})\n"
            "from transfer import gateway\n"
            "try:\n"
            "    socket.create_connection((gateway(), int(sys.argv[1])), timeout=2.5)\n"
            "except socket.timeout:\n"
            "    sys.exit(0)\n"
            "sys.exit('the full listener answered')\n"
        )
        capture, windows = tmp / "capture.json", tmp / "windows.json"
        run = run_shim(
            tmp,
            [sys.executable, str(dialer), str(listener.getsockname()[1])],
            ["exec", "probe"],
            env={
                "OH_E2E_NET_OBSERVER": json.dumps([sys.executable, str(OBSERVER), str(capture)]),
                "OH_E2E_NET_WINDOWS": str(windows),
            },
        )
        self.assertEqual(run.returncode, 0, run.stderr)
        records = lines(tmp / "codex.jsonl")
        (began,) = starts(records)
        (line,) = measurements(records, began["launch_id"])
        self.assertEqual(line["method"], "netns-pasta", line)
        observed = read_capture(capture)
        self.assertEqual((observed.drops, observed.truncated), (0, 0))
        window = json.loads(windows.read_text())
        start, end = Window(**window["start"]), Window(**window["end"])
        recorded = line["namespace_tcp_retrans_segs"]
        self.assertGreaterEqual(recorded, 1, "the unanswered SYN was never resent")
        assert_retransmissions_bounded(self, observed.frames, recorded, start, end)
        with self.assertRaisesRegex(AssertionError, "missed segments the capture shows resent"):
            assert_retransmissions_bounded(self, observed.frames, 0, start, end)

    def test_the_launch_resolves_through_the_hosts_upstream_resolvers(self) -> None:
        # Inside the namespace the host's 127.0.0.53 stub is the namespace's
        # own empty loopback; the recorder binds the upstream list over it.
        need_recorder(self)
        tmp = scratch(self)
        reader = tmp / "resolv-reader"
        reader.write_text("#!/usr/bin/env bash\ncat /etc/resolv.conf\n")
        reader.chmod(0o755)
        run = run_shim(tmp, [str(reader)], ["exec", "x"])
        self.assertEqual(run.returncode, 0, run.stderr)
        inside = [
            w.split()[1] for w in run.stdout.decode().splitlines() if w.startswith("nameserver")
        ]
        host = [
            w.split()[1]
            for w in Path("/etc/resolv.conf").read_text().splitlines()
            if w.startswith("nameserver")
        ]
        upstream = Path("/run/systemd/resolve/resolv.conf")
        self.assertTrue(inside, "the namespace has no nameserver")
        if host and all(server.startswith("127.") for server in host) and upstream.exists():
            self.assertFalse([s for s in inside if s.startswith("127.")], inside)
            want = [
                w.split()[1]
                for w in upstream.read_text().splitlines()
                if w.startswith("nameserver")
            ]
            self.assertEqual(inside, want)
        else:
            self.assertEqual(inside, host)

    def test_binary_stdin_and_stdout_and_the_exit_status_pass_through(self) -> None:
        need_recorder(self)
        tmp = scratch(self)
        blob = bytes(range(256)) * 512 + b"\x00\r\n\xff"
        run = run_shim(
            tmp, transfer_argv(0, 0, 0, "--echo", "--exit", "7"), ["exec", "-"], stdin=blob
        )
        self.assertEqual(run.returncode, 7, run.stderr)
        self.assertEqual(run.stdout, blob)
        records = lines(tmp / "codex.jsonl")
        (start,) = starts(records)
        (line,) = measurements(records, start["launch_id"])
        self.assertEqual((line["method"], line["exit"]), ("netns-pasta", 7))
        self.assertNotIn("stopped", line, "a tree that ended by itself was recorded as stopped")
        self.assertEqual(line.get("descendant_grace"), 5, "the default grace went unrecorded")

    def test_a_detached_descendant_is_stopped_at_the_deadline_and_recorded_once(self) -> None:
        need_recorder(self)
        tmp = scratch(self)
        heartbeat = tmp / "heartbeat"
        deadline, linger = 2, 600
        run = run_shim(
            tmp,
            transfer_argv(
                0,
                0,
                0,
                "--detach",
                "--stubborn",
                "--linger",
                str(linger),
                "--heartbeat",
                str(heartbeat),
            ),
            ["exec", "stay"],
            env={"OH_E2E_NET_DEADLINE": str(deadline)},
        )
        self.assertEqual(run.returncode, 0, run.stderr)
        size = heartbeat.stat().st_size
        time.sleep(0.5)
        self.assertEqual(heartbeat.stat().st_size, size, "the detached child is still alive")
        records = lines(tmp / "codex.jsonl")
        (start,) = starts(records)
        (line,) = measurements(records, start["launch_id"])
        self.assertEqual(line["method"], "netns-pasta")
        self.assertEqual(line.get("stopped"), "deadline", line)
        # Told apart by the namespace's own record, never the caller's clock: SIGTERM
        # at the deadline is ignored, so the tree can only have ended at SIGKILL, 5 s
        # later; ending by itself would take the whole linger.
        self.assertGreaterEqual(line["seconds"], deadline + 5, "the stubborn child had no grace")
        self.assertLess(line["seconds"], linger, "the stubborn child ended by itself, unkilled")

    def test_a_descendant_outstaying_its_launch_is_stopped_after_the_grace(self) -> None:
        # A resident service the launch leaves behind (cursor-agent's
        # `worker-server`) never ends on its own; the launch's exit must not
        # wait out the namespace's deadline for it.
        need_recorder(self)
        linger = 600
        for grace, stubborn in ((1.0, False), (1.0, True)):
            with self.subTest(stubborn=stubborn):
                tmp = scratch(self)
                heartbeat = tmp / "heartbeat"
                flags = ["--detach", "--linger", str(linger), "--heartbeat", str(heartbeat)]
                run = run_shim(
                    tmp,
                    transfer_argv(
                        0, 0, 0, *flags, *(["--stubborn"] if stubborn else []), "--exit", "3"
                    ),
                    ["exec", "stay"],
                    env={"OH_E2E_NET_DESCENDANT_GRACE": str(grace)},
                )
                self.assertEqual(run.returncode, 3, run.stderr)
                size = heartbeat.stat().st_size
                time.sleep(0.5)
                self.assertEqual(heartbeat.stat().st_size, size, "the service is still alive")
                records = lines(tmp / "codex.jsonl")
                (start,) = starts(records)
                (line,) = measurements(records, start["launch_id"])
                self.assertEqual((line["method"], line["exit"]), ("netns-pasta", 3), line)
                self.assertEqual(line.get("stopped"), "descendant-grace", line)
                self.assertEqual(line.get("descendant_grace"), grace, line)
                # SIGTERM at the grace; a service ignoring it gets SIGKILL 5 s later.
                # Read from the namespace's record rather than the caller's clock.
                kill = 5 if stubborn else 0
                self.assertGreaterEqual(
                    line["seconds"], grace + kill, "the service was not given its grace"
                )
                self.assertLess(line["seconds"], linger, "the service ended by itself, unstopped")

    def test_a_zero_grace_follows_the_descendants_until_the_deadline(self) -> None:
        # The opt-out: OH_E2E_NET_DESCENDANT_GRACE=0 measures a resident
        # service past the default grace, until the namespace's deadline.
        need_recorder(self)
        tmp = scratch(self)
        heartbeat = tmp / "heartbeat"
        deadline, linger = 8, 600
        run = run_shim(
            tmp,
            transfer_argv(
                0, 0, 0, "--detach", "--linger", str(linger), "--heartbeat", str(heartbeat)
            ),
            ["exec", "stay"],
            env={"OH_E2E_NET_DESCENDANT_GRACE": "0", "OH_E2E_NET_DEADLINE": str(deadline)},
        )
        self.assertEqual(run.returncode, 0, run.stderr)
        beats = [float(b.split()[1]) for b in heartbeat.read_text().splitlines()]
        self.assertGreater(beats[-1] - beats[0], 6, "the service did not outlive the default grace")
        size = heartbeat.stat().st_size
        time.sleep(0.5)
        self.assertEqual(heartbeat.stat().st_size, size, "the service is still alive")
        records = lines(tmp / "codex.jsonl")
        (start,) = starts(records)
        (line,) = measurements(records, start["launch_id"])
        self.assertEqual(line["method"], "netns-pasta", line)
        self.assertEqual(line.get("stopped"), "deadline", line)
        self.assertNotIn("descendant_grace", line, "a launch given no grace recorded one")
        self.assertGreaterEqual(line["seconds"], deadline, "stopped before the deadline")
        self.assertLess(line["seconds"], linger, "the service ended by itself, unstopped")

    def test_a_shim_its_caller_kills_with_its_process_group_still_records_once(self) -> None:
        # oneharness ends a launch it stops by SIGTERM to the process group
        # and SIGKILL 100 ms later; the line must survive the shim's death.
        need_recorder(self)
        tmp = scratch(self)
        heartbeat = tmp / "heartbeat"
        real = tmp / "real"
        real.write_text(
            f"#!/usr/bin/env bash\nexec {' '.join(transfer_argv(0, 0, 0, '--linger', '600', '--heartbeat', str(heartbeat)))}\n"
        )
        real.chmod(0o755)
        file = tmp / "codex.jsonl"
        shim = subprocess.Popen(
            [
                BASH,
                str(NETSHIM),
                "--suite",
                "codex",
                "--harness",
                "codex",
                "--real",
                str(real),
                "--self",
                str(tmp / "shims" / "codex"),
                "--file",
                str(file),
                "--",
                "app-server",
                "--stdio",
            ],
            start_new_session=True,
            stdin=subprocess.DEVNULL,
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
        )
        for _ in range(100):
            if heartbeat.exists():
                break
            time.sleep(0.1)
        os.killpg(shim.pid, signal.SIGTERM)
        time.sleep(0.1)
        try:
            os.killpg(shim.pid, signal.SIGKILL)
        except ProcessLookupError:
            pass
        shim.wait()
        for _ in range(100):
            records = lines(file)
            if len(records) == 2:
                break
            time.sleep(0.1)
        (start,) = starts(records)
        (line,) = measurements(records, start["launch_id"])
        self.assertEqual(line["method"], "netns-pasta", line)
        # Its caller gone, the recorder stopped the launch: neither the grace
        # (the launch itself still ran) nor the 1800 s default deadline did.
        self.assertEqual(line.get("stopped"), "requested", line)
        size = heartbeat.stat().st_size
        time.sleep(0.5)
        self.assertEqual(heartbeat.stat().st_size, size, "the launch outlived the stop")
        time.sleep(0.5)
        self.assertEqual(len(lines(file)), 2, "the launch was recorded more than once")

    def test_a_launch_that_writes_to_its_gone_caller_s_stderr_while_stopping_still_records(
        self,
    ) -> None:
        # oneharness reads the launch's stderr and is SIGKILLed with the suite;
        # the launch then writes to stderr as it obeys the stop. The supervisor
        # relays that onto a pipe nobody reads: its write fails with EPIPE, and
        # the launch must still get its line and lose its pending marker.
        need_recorder(self)
        tmp = scratch(self)
        ready = tmp / "ready"
        real = tmp / "real"
        real.write_text(
            "#!/usr/bin/env bash\n"
            "trap 'echo stopping >&2; exit 0' TERM\n"
            f"echo up >&2; : >{shlex.quote(str(ready))}\n"
            "sleep 600 & wait\n"
        )
        real.chmod(0o755)
        file = tmp / "codex.jsonl"
        reader, writer = os.pipe()
        shim = subprocess.Popen(
            [
                BASH,
                str(NETSHIM),
                "--suite",
                "codex",
                "--harness",
                "codex",
                "--real",
                str(real),
                "--self",
                str(tmp / "shims" / "codex"),
                "--file",
                str(file),
                "--",
                "exec",
                "x",
            ],
            start_new_session=True,
            stdin=subprocess.DEVNULL,
            stdout=subprocess.DEVNULL,
            stderr=writer,
        )
        os.close(writer)
        for _ in range(100):
            if ready.exists():
                break
            time.sleep(0.1)
        self.assertTrue(ready.exists(), "the launch never started")
        # The caller is gone: nothing reads the recorder's stderr from here on.
        os.close(reader)
        os.killpg(shim.pid, signal.SIGTERM)
        time.sleep(0.1)
        try:
            os.killpg(shim.pid, signal.SIGKILL)
        except ProcessLookupError:
            pass
        shim.wait()
        pending = tmp / ".pending"
        for _ in range(300):
            records = lines(file)
            if len(records) == 2 and not any(pending.iterdir()):
                break
            time.sleep(0.1)
        (start,) = starts(records)
        left = sorted(marker.name for marker in pending.iterdir())
        written = measurements(records, start["launch_id"])
        self.assertEqual(len(written), 1, f"lines {written}; pending markers left: {left}")
        self.assertEqual(written[0]["method"], "netns-pasta", written)
        self.assertEqual(written[0].get("stopped"), "requested", written)
        self.assertEqual(left, [], "its marker was left")


def tx(stamp_ns: int, seq: int, payload: int, *, syn: bool = False, fin: bool = False) -> Frame:
    """A frame the namespace sent on one connection, as the observer records it."""
    segment = Segment(
        "10.0.2.15:40000", "10.0.2.2:8080", seq, payload, syn, fin, 65480 if syn else None
    )
    return Frame(stamp_ns, "tx", 54 + payload, segment)


def ack(stamp_ns: int, seq: int, *, syn: bool = False) -> Frame:
    """A frame the namespace received on that connection carrying no data."""
    segment = Segment("10.0.2.2:8080", "10.0.2.15:40000", seq, 0, syn, False, 1500 if syn else None)
    return Frame(stamp_ns, "rx", 54, segment)


# The counter reads' windows the frames below are judged in.
START, END = Window(100, 200), Window(900, 1000)
# SYN, the answering SYN-ACK (MSS 1500), then three 1000-byte segments.
SENT_ONCE = [
    tx(10, 4_294_967_000, 0, syn=True),
    ack(20, 7, syn=True),
    tx(300, 4_294_967_001, 1000),
    tx(310, 705, 1000),  # its sequence number wrapped past 2**32
    ack(320, 8),
    tx(330, 1705, 1000),
]


class RetransmissionBounds(unittest.TestCase):
    """The self-check's retransmission comparison, given frames whose resends are known."""

    def test_a_resent_segment_inside_the_window_fails_a_figure_of_zero(self) -> None:
        frames = [*SENT_ONCE, tx(500, 4_294_967_001, 1000)]
        with self.assertRaisesRegex(AssertionError, "missed segments the capture shows resent"):
            assert_retransmissions_bounded(self, frames, 0, START, END)
        assert_retransmissions_bounded(self, frames, 1, START, END)

    def test_a_figure_above_every_resent_segment_fails(self) -> None:
        frames = [*SENT_ONCE, tx(500, 705, 1000)]
        with self.assertRaisesRegex(AssertionError, "exceeds every segment"):
            assert_retransmissions_bounded(self, frames, 2, START, END)
        with self.assertRaisesRegex(AssertionError, "exceeds every segment"):
            assert_retransmissions_bounded(self, SENT_ONCE, 1, START, END)

    def test_data_sent_once_and_segments_occupying_no_sequence_space_bound_zero(self) -> None:
        # A keepalive re-sends the last acknowledged byte's sequence number
        # with no data: it is not a retransmission.
        frames = [*SENT_ONCE, tx(500, 2704, 0), ack(510, 8)]
        assert_retransmissions_bounded(self, frames, 0, START, END)
        with self.assertRaisesRegex(AssertionError, "exceeds every segment"):
            assert_retransmissions_bounded(self, frames, 1, START, END)

    def test_a_resend_inside_only_the_outer_window_may_or_may_not_be_counted(self) -> None:
        frames = [*SENT_ONCE, tx(950, 705, 1000)]
        assert_retransmissions_bounded(self, frames, 0, START, END)
        assert_retransmissions_bounded(self, frames, 1, START, END)

    def test_a_resent_gso_frame_may_count_as_each_segment_it_carries(self) -> None:
        # 3000 bytes at the connection's least MSS (1500 less 40 B of options)
        # are at most three segments.
        frames = [*SENT_ONCE, tx(500, 4_294_967_001, 3000)]
        assert_retransmissions_bounded(self, frames, 3, START, END)
        with self.assertRaisesRegex(AssertionError, "exceeds every segment"):
            assert_retransmissions_bounded(self, frames, 4, START, END)

    def test_a_resent_syn_and_fin_count(self) -> None:
        frames = [
            tx(150, 50, 0, syn=True),
            tx(300, 50, 0, syn=True),
            tx(400, 51, 10, fin=True),
            tx(600, 61, 0, fin=True),
        ]
        with self.assertRaisesRegex(AssertionError, "missed segments"):
            assert_retransmissions_bounded(self, frames, 1, START, END)
        assert_retransmissions_bounded(self, frames, 2, START, END)


class EarlyStop(unittest.TestCase):
    """A stop can reach a launch's process group at any moment of the
    recorder's own start — while the shim encodes the start line, while the
    recorder's interpreter starts, before its namespace exists — as a suite
    stopped mid-phase does. Whenever it lands, a launch that wrote a start line
    gets exactly one measurement line and leaves no pending marker: one the
    stop reached is recorded as it ends, one stopped while the recorder still
    defers stops runs its course and is recorded then, and one stopped before
    its start line records nothing at all."""

    # Each launch in a process group of its own (bash job control), stopped
    # by SIGTERM to that group from bash's own `kill`: what a suite's runner
    # does, and on every platform the shim runs on — Git Bash delivers it to
    # its own processes on Windows.
    DRIVER = """set -m
shim=$1 real=$2 self=$3 file=$4
shift 4
pids=()
for delay in "$@"; do
  "$BASH" "$shim" --suite codex --harness codex --real "$real" --self "$self" \\
    --file "$file" -- exec x </dev/null >/dev/null 2>&1 &
  pid=$!
  sleep "$delay"
  kill -TERM -- "-$pid" 2>/dev/null || true
  pids+=("$pid")
done
for pid in "${pids[@]}"; do
  wait "$pid" || true
done
"""

    def test_a_stop_at_any_moment_of_the_recorders_start_leaves_each_start_line_one_line(
        self,
    ) -> None:
        tmp = scratch(self)
        real = tmp / "real"
        # A launch that outlives every stop but ends on its own: one whose
        # stop the recorder dropped runs to here and is recorded then.
        real.write_text("#!/usr/bin/env bash\nexec sleep 3\n")
        real.chmod(0o755)
        file = tmp / "codex.jsonl"
        # 0 to 145 ms: from the shim's first line to well past the recorder's
        # interpreter start, staggered across the launches.
        delays = [f"{step * 0.005:.3f}" for step in range(30)]
        driver = subprocess.run(
            [
                BASH,
                "-c",
                self.DRIVER,
                "driver",
                str(NETSHIM),
                str(real),
                str(tmp / "shims" / "codex"),
                str(file),
                *delays,
            ],
            stdin=subprocess.DEVNULL,
            capture_output=True,
            text=True,
            timeout=120,
            check=False,
        )
        self.assertEqual(driver.returncode, 0, driver.stderr)
        pending = tmp / ".pending"
        deadline = time.monotonic() + 60
        while any(pending.glob("*")) and time.monotonic() < deadline:
            time.sleep(0.1)
        self.assertEqual(list(pending.glob("*")), [], "a stopped launch's marker outlived it")
        records = lines(file)
        for start in starts(records):
            (line,) = measurements(records, start["launch_id"])
            if line["method"] == "unavailable":
                self.assertEqual(set(line), UNAVAILABLE_FIELDS, line)

    @unittest.skipIf(WINDOWS, "SIGKILL to a process group is POSIX")
    def test_a_caller_that_kills_its_launch_s_group_at_any_moment_leaves_each_start_line_one_line(
        self,
    ) -> None:
        # oneharness stops a launch by SIGTERM to its process group and
        # SIGKILL 100 ms later. Nothing in that group can write a line after
        # the SIGKILL, so whatever writes a start line must be out of its
        # reach first — on a loaded host the recorder's own start alone
        # outlasts the 100 ms. Each leg the recorder takes is driven: the
        # measuring one (where this host can measure), the one without pasta,
        # and the macOS one.
        legs = {
            "no-pasta": {"PATH": path_without(scratch(self), "pasta")},
            "macos": {"OH_E2E_OS": "Darwin"},
        }
        if sys.platform.startswith("linux") and not recorder_unavailable():
            legs["measured"] = {}
        for leg, env in legs.items():
            with self.subTest(leg=leg):
                tmp = scratch(self)
                real = tmp / "real"
                real.write_text("#!/usr/bin/env bash\nexec sleep 30\n")
                real.chmod(0o755)
                file = tmp / "codex.jsonl"
                # 0 to 290 ms before the SIGTERM: from the shim's first line
                # to well past the recorder's interpreter start.
                delays = [f"{step * 0.01:.2f}" for step in range(30)]
                driver = subprocess.run(
                    [
                        BASH,
                        "-c",
                        self.DRIVER.replace(
                            'kill -TERM -- "-$pid" 2>/dev/null || true',
                            'kill -TERM -- "-$pid" 2>/dev/null || true\n'
                            '  sleep 0.1\n  kill -KILL -- "-$pid" 2>/dev/null || true',
                        ),
                        "driver",
                        str(NETSHIM),
                        str(real),
                        str(tmp / "shims" / "codex"),
                        str(file),
                        *delays,
                    ],
                    stdin=subprocess.DEVNULL,
                    capture_output=True,
                    text=True,
                    timeout=120,
                    check=False,
                    env={**os.environ, **env},
                )
                self.assertEqual(driver.returncode, 0, driver.stderr)
                pending = tmp / ".pending"
                deadline = time.monotonic() + 60
                while any(pending.glob("*")) and time.monotonic() < deadline:
                    time.sleep(0.1)
                records = lines(file)
                lost = [
                    start["launch_id"]
                    for start in starts(records)
                    if len(measurements(records, start["launch_id"])) != 1
                ]
                self.assertEqual(lost, [], "a killed launch's start line has no one line")
                self.assertEqual(
                    list(pending.glob("*")), [], "a killed launch's marker outlived it"
                )


class Concurrency(unittest.TestCase):
    def test_launches_recorded_at_once_each_get_one_whole_line(self) -> None:
        need_recorder(self)
        tmp = scratch(self)
        serving = server(self)
        file = tmp / "codex.jsonl"
        real = tmp / "real"
        real.write_text(
            "#!/usr/bin/env bash\nexec "
            + " ".join(transfer_argv(serving.port, 300_000, 100_000))
            + "\n"
        )
        real.chmod(0o755)
        shims = [
            subprocess.Popen(
                [
                    BASH,
                    str(NETSHIM),
                    "--suite",
                    "codex",
                    "--harness",
                    "codex",
                    "--real",
                    str(real),
                    "--self",
                    str(tmp / "shims" / "codex"),
                    "--file",
                    str(file),
                    "--",
                    "exec",
                    str(n),
                ],
                stdin=subprocess.DEVNULL,
                stdout=subprocess.DEVNULL,
                stderr=subprocess.DEVNULL,
            )
            for n in range(8)
        ]
        self.assertEqual([shim.wait(timeout=120) for shim in shims], [0] * 8)
        records = lines(file)  # every line parses: none was interleaved
        launched = starts(records)
        self.assertEqual(len(launched), 8)
        self.assertEqual(len(records), 16)
        for launch in launched:
            (line,) = measurements(records, launch["launch_id"])
            self.assertGreater(line["rx_bytes"], 300_000)


class Cleanup(unittest.TestCase):
    def test_a_marker_or_scratch_the_recorder_cannot_remove_is_named(self) -> None:
        need_recorder(self)
        tmp = scratch(self)
        file = tmp / "codex.jsonl"
        own_tmp = tmp / "own-tmp"
        own_tmp.mkdir()
        real = tmp / "locking-double"
        real.write_text(f'#!/usr/bin/env bash\nchmod a-w "{tmp / ".pending"}" "{own_tmp}"\n')
        real.chmod(0o755)
        run = run_shim(tmp, [str(real)], ["exec", "x"], file=file, env={"TMPDIR": str(own_tmp)})
        (tmp / ".pending").chmod(0o755)
        own_tmp.chmod(0o755)
        self.assertEqual(run.returncode, 0, run.stderr)
        self.assertIn(b"could not remove the pending marker", run.stderr)
        self.assertIn(b"by hand (rm -rf", run.stderr)
        (start,) = starts(lines(file))
        (line,) = measurements(lines(file), start["launch_id"])
        self.assertEqual(line["method"], "netns-pasta", "a cleanup failure cost the measurement")


class SupervisorLoss(unittest.TestCase):
    def test_a_supervisor_that_dies_still_leaves_the_launch_one_line(self) -> None:
        # The measuring supervisor is the line's writer; if it is lost, the
        # shim records that the launch went unmeasured and clears its marker.
        need_recorder(self)
        tmp = scratch(self)
        heartbeat = tmp / "heartbeat"
        real = tmp / "real"
        real.write_text(
            "#!/usr/bin/env bash\nexec "
            + " ".join(transfer_argv(0, 0, 0, "--linger", "3", "--heartbeat", str(heartbeat)))
            + "\n"
        )
        real.chmod(0o755)
        file = tmp / "codex.jsonl"
        shim = subprocess.Popen(
            [
                BASH,
                str(NETSHIM),
                "--suite",
                "codex",
                "--harness",
                "codex",
                "--real",
                str(real),
                "--self",
                str(tmp / "shims" / "codex"),
                "--file",
                str(file),
                "--",
                "exec",
                "x",
            ],
            stdin=subprocess.DEVNULL,
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
            env={**os.environ, "TMPDIR": str(tmp)},
        )
        for _ in range(100):
            if heartbeat.exists():
                break
            time.sleep(0.1)
        # The supervisor: the shim's child that leads its own session.
        supervisors = []
        for stat in Path("/proc").glob("[0-9]*/stat"):
            try:
                fields = stat.read_text().rsplit(")", 1)[1].split()
            except OSError:
                continue
            pid = int(stat.parent.name)
            if int(fields[1]) == shim.pid and int(fields[3]) == pid:
                supervisors.append(pid)
        self.assertEqual(len(supervisors), 1, supervisors)
        os.kill(supervisors[0], signal.SIGKILL)
        self.assertEqual(shim.wait(timeout=30), 137)
        self.assertTrue(file.exists())
        records = lines(file)
        (start,) = starts(records)
        (line,) = measurements(records, start["launch_id"])
        self.assertEqual(line["method"], "unavailable")
        self.assertIn("the measuring supervisor ended without reporting", line["reason"])
        self.assertFalse(list((tmp / ".pending").glob("*")), "the pending marker outlived the line")
        time.sleep(3.5)  # the orphaned launch finishes its linger and the namespace goes

    def test_a_supervisor_that_fails_after_the_launch_records_it_unmeasured(self) -> None:
        # Any failure in the supervisor once the launch has run (here: the
        # self-check's windows file cannot be written) is recorded, not lost.
        need_recorder(self)
        tmp = scratch(self)
        (tmp / "a-directory").mkdir()
        run = run_shim(
            tmp,
            transfer_argv(0, 0, 0, "--exit", "3"),
            ["exec", "x"],
            env={"OH_E2E_NET_WINDOWS": str(tmp / "a-directory"), "TMPDIR": str(tmp)},
        )
        self.assertEqual(run.returncode, 137, run.stderr)
        self.assertIn(b"Traceback", run.stderr)
        records = lines(tmp / "codex.jsonl")
        (start,) = starts(records)
        (line,) = measurements(records, start["launch_id"])
        self.assertEqual(line["method"], "unavailable")
        self.assertIn("the measuring supervisor failed (IsADirectoryError", line["reason"])
        self.assertFalse(list((tmp / ".pending").glob("*")))


class Deadline(unittest.TestCase):
    def test_a_zero_deadline_leaves_the_launch_running_and_one_second_ends_it(self) -> None:
        need_recorder(self)
        for deadline, ran_out in (("0", False), ("1", True)):
            with self.subTest(deadline=deadline):
                tmp = scratch(self)
                run = run_shim(
                    tmp,
                    transfer_argv(0, 0, 0, "--linger", "3"),
                    ["exec", "x"],
                    env={"OH_E2E_NET_DEADLINE": deadline},
                )
                (start,) = starts(lines(tmp / "codex.jsonl"))
                (line,) = measurements(lines(tmp / "codex.jsonl"), start["launch_id"])
                if ran_out:
                    self.assertEqual(run.returncode, 128 + signal.SIGTERM, run.stderr)
                    self.assertLess(line["seconds"], 2.5)
                else:
                    self.assertEqual(run.returncode, 0, run.stderr)
                    self.assertGreaterEqual(line["seconds"], 3)


# e2e-netmeasure.py's grace between the relayed stop and SIGKILL.
KILL_GRACE = 5.0


def start_line(launch_id: str) -> str:
    """A start line of the shape scripts/e2e-netshim.sh writes."""
    return json.dumps(
        {
            "suite": "codex",
            "phase": "",
            "harness": "codex",
            "kind": "exec",
            "launch_id": launch_id,
            "argv": ["exec", "x"],
        }
    )


def measure_argv(tmp: Path, start: str, launch: list[str]) -> list[str]:
    """The measurer as the shim execs it on an unmeasured leg, for launch `L`."""
    return [
        sys.executable,
        str(NETMEASURE),
        "--line-file",
        str(tmp / "codex.jsonl"),
        "--launch-id",
        "L",
        "--pending",
        str(tmp / ".pending" / "L"),
        "--start-line",
        start,
        "--unmeasured",
        "a test's direct launch",
        "--",
        *launch,
    ]


def measure_directly(
    tmp: Path, start: str, launch: list[str]
) -> subprocess.CompletedProcess[bytes]:
    return subprocess.run(
        measure_argv(tmp, start, launch),
        stdin=subprocess.DEVNULL,
        capture_output=True,
        timeout=60,
        check=False,
    )


def children(pid: int) -> list[int]:
    """The pids whose parent is `pid`, as `ps` lists them now."""
    listing = subprocess.run(
        ["ps", "-A", "-o", "pid=,ppid="], capture_output=True, text=True, check=True
    ).stdout
    return [
        int(child)
        for child, parent in (row.split() for row in listing.splitlines() if row.strip())
        if int(parent) == pid
    ]


def running(pid: int) -> bool:
    """Whether `pid` is a process that has not yet exited: a zombie awaiting
    its reaper counts as gone."""
    state = subprocess.run(
        ["ps", "-o", "stat=", "-p", str(pid)], capture_output=True, text=True, check=False
    ).stdout.strip()
    return bool(state) and not state.startswith("Z")


class Arguments(unittest.TestCase):
    @unittest.skipIf(WINDOWS, "the legs are named through OH_E2E_OS on unix")
    def test_a_long_argument_is_recorded_cut_and_passed_whole(self) -> None:
        tmp = scratch(self)
        got = tmp / "got"
        real = tmp / "argv-double"
        real.write_text(f'#!/usr/bin/env bash\nprintf "%s" "$2" >"{got}"\n')
        real.chmod(0o755)
        prompt = "p" * 199 + "Q" + "r" * 300
        run_shim(tmp, [str(real)], ["exec", prompt], env={"OH_E2E_OS": "Darwin"})
        self.assertEqual(got.read_text(), prompt, "the harness did not get the whole argument")
        (start,) = starts(lines(tmp / "codex.jsonl"))
        self.assertEqual(start["argv"], ["exec", "p" * 199 + "Q" + "…"])

    @unittest.skipIf(WINDOWS, "the measurer forks its supervisor, which Git Bash's python3 cannot")
    def test_the_measurer_s_unmeasured_line_carries_exactly_the_pinned_fields(self) -> None:
        # The shim's own unmeasured lines are held to UNAVAILABLE_FIELDS; this
        # holds that set to the line the measurer itself writes.
        tmp = scratch(self)
        run = measure_directly(tmp, start_line("L"), ["true"])
        self.assertEqual(run.returncode, 0, run.stderr)
        (line,) = measurements(lines(tmp / "codex.jsonl"), LaunchId("L"))
        self.assertEqual(line["method"], "unavailable")
        self.assertEqual(set(line), UNAVAILABLE_FIELDS, line)

    @unittest.skipIf(WINDOWS, "the measurer forks its supervisor, which Git Bash's python3 cannot")
    def test_a_start_line_is_refused_unless_it_is_the_shim_s_record_and_is_written_on_one_line(
        self,
    ) -> None:
        # A start line the budget step could not place — a field missing or
        # added, a non-string where a string goes — is refused before anything
        # is written or run; the shim's record, however it is spelled, lands as
        # one JSONL line.
        start = {
            "suite": "codex",
            "phase": "p",
            "harness": "codex",
            "kind": "exec",
            "launch_id": "L",
            "argv": ["exec", "x"],
        }
        refused = {
            "a field missing": {k: v for k, v in start.items() if k != "suite"},
            "a field added": {**start, "extra": 1},
            "a non-string kind": {**start, "kind": 3},
            "argv not of strings": {**start, "argv": ["exec", 1]},
            "another launch's id": {**start, "launch_id": "M"},
        }
        for case, record in refused.items():
            with self.subTest(case=case):
                tmp = scratch(self)
                ran = tmp / "ran"
                run = measure_directly(tmp, json.dumps(record), ["touch", str(ran)])
                self.assertEqual(run.returncode, 2, run.stderr)
                self.assertIn(b"--start-line must be the shim's start record", run.stderr)
                self.assertFalse(ran.exists(), "the launch ran with its start refused")
                self.assertFalse((tmp / "codex.jsonl").exists(), "a refused start was written")
        tmp = scratch(self)
        run = measure_directly(tmp, json.dumps(start, indent=2), ["true"])
        self.assertEqual(run.returncode, 0, run.stderr)
        first = (tmp / "codex.jsonl").read_text(encoding="utf-8").splitlines()[0]
        self.assertEqual(json.loads(first), start)

    def test_a_start_line_without_its_pending_marker_is_refused_before_anything_runs(
        self,
    ) -> None:
        # The marker is made before the start line so that no start line is
        # ever written without one: with no --pending to name it, neither is
        # written and the launch never runs.
        tmp = scratch(self)
        ran = tmp / "ran"
        argv = measure_argv(
            tmp, start_line("L"), [sys.executable, "-c", f"open({str(ran)!r}, 'w')"]
        )
        pending = argv.index("--pending")
        del argv[pending : pending + 2]
        run = subprocess.run(
            argv, stdin=subprocess.DEVNULL, capture_output=True, timeout=60, check=False
        )
        self.assertEqual(run.returncode, 2, run.stderr)
        self.assertIn(b"--start-line needs --pending, the marker made before it", run.stderr)
        self.assertFalse(ran.exists(), "the launch ran with no marker for its start")
        self.assertFalse((tmp / "codex.jsonl").exists(), "a start line was written")
        self.assertFalse((tmp / ".pending").exists(), "a marker was made")


class IdentityArgument(unittest.TestCase):
    """`--_as UID:GID`, which the supervisor hands the namespace's init."""

    def test_an_identity_no_user_namespace_can_map_is_a_usage_error_before_anything_runs(
        self,
    ) -> None:
        tmp = scratch(self)
        ran = tmp / "ran"
        for value, said in (
            ("1000", "'1000' is not UID:GID"),
            ("abc:1000", "uid 'abc' is not a decimal id"),
            ("1000:-1", "gid '-1' is not a decimal id"),
            ("1000:", "gid '' is not a decimal id"),
            (f"{2**32 - 1}:1000", f"uid '{2**32 - 1}' is not a decimal id from 0 to {2**32 - 2}"),
            ("\u0661:1000", "uid '\u0661' is not a decimal id"),
        ):
            with self.subTest(value=value):
                run = subprocess.run(
                    [
                        sys.executable,
                        str(NETMEASURE),
                        "--_init",
                        str(tmp),
                        "--_as",
                        value,
                        "--",
                        "touch",
                        str(ran),
                    ],
                    stdin=subprocess.DEVNULL,
                    capture_output=True,
                    # The non-ASCII digit must reach this test as itself: pin
                    # the child's stdio and this side's decoding to UTF-8, or
                    # a Windows leg's console code page writes it as \u0661.
                    env={**os.environ, "PYTHONIOENCODING": "utf-8"},
                    encoding="utf-8",
                    timeout=60,
                    check=False,
                )
                self.assertEqual(run.returncode, 2, run.stderr)
                self.assertIn(f"--_as: {said}", run.stderr)
                self.assertNotIn("Traceback", run.stderr)
                self.assertFalse(ran.exists(), "the launch ran on a bad identity")


def netmeasure_module(test: unittest.TestCase) -> ModuleType:
    """The recorder's own module, loaded from its script."""
    spec = importlib.util.spec_from_file_location("netmeasure", NETMEASURE)
    assert spec is not None and spec.loader is not None
    module = importlib.util.module_from_spec(spec)
    # Its dataclasses resolve their annotations through sys.modules.
    sys.modules["netmeasure"] = module
    test.addCleanup(sys.modules.pop, "netmeasure", None)
    spec.loader.exec_module(module)
    return module


class InboundTcp(unittest.TestCase):
    """Which inbound TCP spelling the supervisor gives pasta: the newest that a
    trial namespace starts with, tried in order (`inbound_tcp`)."""

    def trial_pasta(self, plan: list[str]) -> tuple[Path, Path]:
        """A stand-in pasta whose Nth start does plan[N] (`ok`, `refuse` or
        `hang`), each logging its arguments as one line; and that log."""
        tmp = scratch(self)
        log = tmp / "trials"
        pasta = tmp / "pasta"
        does = {
            "ok": "exit 0",
            "refuse": "echo 'Invalid port specifier' >&2; exit 1",
            "hang": "exec sleep 60",
        }
        cases = "".join(f"  {n}) {does[step]} ;;\n" for n, step in enumerate(plan))
        pasta.write_text(
            "#!/usr/bin/env bash\n"
            f'printf "%s\\n" "$*" >>{shlex.quote(str(log))}\n'
            f"n=$(($(wc -l <{shlex.quote(str(log))}) - 1))\n"
            'case "$n" in\n'
            f"{cases}"
            "  *) echo 'more trials than planned' >&2; exit 99 ;;\n"
            "esac\n"
        )
        pasta.chmod(0o755)
        return pasta, log

    def trials(self, netmeasure: ModuleType, spellings: list[tuple[str, ...]]) -> list[str]:
        return [
            " ".join(
                [
                    "--config-net",
                    "--quiet",
                    "-4",
                    *s,
                    *netmeasure.OTHER_PORTS,
                    "--",
                    *netmeasure.TRIAL,
                ]
            )
            for s in spellings
        ]

    @unittest.skipIf(WINDOWS, "the recorder measures on Linux; its stand-in pasta is bash")
    def test_the_newest_spelling_that_starts_is_taken_without_trying_older_ones(self) -> None:
        netmeasure = netmeasure_module(self)
        pasta, log = self.trial_pasta(["ok"])
        got = netmeasure.inbound_tcp(str(pasta), timeout=5)
        self.assertEqual(got, list(netmeasure.INBOUND_TCP[0]))
        self.assertEqual(
            log.read_text().splitlines(), self.trials(netmeasure, [netmeasure.INBOUND_TCP[0]])
        )

    @unittest.skipIf(WINDOWS, "the recorder measures on Linux; its stand-in pasta is bash")
    def test_a_refused_or_hung_trial_falls_back_to_the_next_spelling_in_order(self) -> None:
        netmeasure = netmeasure_module(self)
        pasta, log = self.trial_pasta(["refuse", "hang", "ok"])
        started = time.monotonic()
        got = netmeasure.inbound_tcp(str(pasta), timeout=1)
        self.assertLess(time.monotonic() - started, 30, "the hung trial was not cut off")
        self.assertEqual(got, list(netmeasure.INBOUND_TCP[2]))
        self.assertEqual(
            log.read_text().splitlines(), self.trials(netmeasure, list(netmeasure.INBOUND_TCP))
        )

    @unittest.skipIf(WINDOWS, "the recorder measures on Linux; its stand-in pasta is bash")
    def test_when_every_trial_is_refused_the_oldest_spelling_is_left(self) -> None:
        netmeasure = netmeasure_module(self)
        pasta, log = self.trial_pasta(["refuse"] * len(netmeasure.INBOUND_TCP))
        self.assertEqual(
            netmeasure.inbound_tcp(str(pasta), timeout=5), list(netmeasure.INBOUND_TCP[-1])
        )
        self.assertEqual(
            log.read_text().splitlines(), self.trials(netmeasure, list(netmeasure.INBOUND_TCP))
        )

    @unittest.skipIf(WINDOWS, "the recorder measures on Linux; its stand-in pasta is bash")
    def test_a_pasta_that_cannot_be_spawned_leaves_the_oldest_spelling(self) -> None:
        netmeasure = netmeasure_module(self)
        tmp = scratch(self)
        unspawnable = tmp / "pasta"
        unspawnable.write_text("#!/nonexistent/interpreter\n")
        unspawnable.chmod(0o755)
        self.assertEqual(
            netmeasure.inbound_tcp(str(unspawnable), timeout=5), list(netmeasure.INBOUND_TCP[-1])
        )


REFUSED = "echo 'Invalid port specifier' >&2; exit 1"


class InboundTcpThroughTheShim(unittest.TestCase):
    """The same negotiation as InboundTcp, through the shim a suite runs, in
    front of the real pasta: what a refused trial leaves the measured launch."""

    def wrapping_pasta(self, tmp: Path, refuse: str, does: str) -> tuple[Path, Path]:
        """A directory holding a pasta that logs each start's arguments and
        runs the bash DOES for a trial (a start of `-- /bin/bash -c :`)
        matching the bash pattern REFUSE — refusing it, the way an older build
        refuses a spelling it does not know, or hanging; any other start is
        the real pasta's. And its log."""
        real = shutil.which("pasta")
        assert real is not None  # need_recorder found it
        wrapper = tmp / "wrapping-pasta"
        wrapper.mkdir()
        log = tmp / "starts"
        (wrapper / "pasta").write_text(
            "#!/usr/bin/env bash\n"
            f'printf "%s\\n" "$*" >>{shlex.quote(str(log))}\n'
            'case "$*" in\n'
            f"  {refuse}*' -- /bin/bash -c :') {does} ;;\n"
            "esac\n"
            f'exec {shlex.quote(real)} "$@"\n'
        )
        (wrapper / "pasta").chmod(0o755)
        return wrapper, log

    def launch(self, refuse: str, does: str = REFUSED) -> tuple[list[str], str, Record]:
        """One measured launch through the shim: the spellings its trials
        tried, in order, the one its launch was given, and its line."""
        need_recorder(self)
        netmeasure = netmeasure_module(self)
        tmp = scratch(self)
        wrapper, log = self.wrapping_pasta(tmp, refuse, does)
        env = {"PATH": f"{wrapper}{os.pathsep}{os.environ['PATH']}", "TMPDIR": str(tmp)}
        run = run_shim(tmp, ["/bin/sh", "-c", "exit 0"], ["exec", "x"], env=env)
        self.assertEqual(run.returncode, 0, run.stderr)
        others = " ".join(netmeasure.OTHER_PORTS)
        spellings = [
            line.split(" -4 ", 1)[1].split(f" {others} --", 1)[0]
            for line in log.read_text().splitlines()
        ]
        records = lines(tmp / "codex.jsonl")
        (start,) = starts(records)
        (line,) = measurements(records, start["launch_id"])
        return spellings[:-1], spellings[-1], line

    def test_a_refused_newest_spelling_leaves_the_launch_the_next_one_pasta_starts_with(
        self,
    ) -> None:
        netmeasure = netmeasure_module(self)
        ordered = [" ".join(s) for s in netmeasure.INBOUND_TCP]
        tried, given, line = self.launch(refuse=f"*{shlex.quote(ordered[0])}")
        self.assertEqual(line["method"], "netns-pasta", line)
        # Newest first, each refused one passed over, stopping at the first
        # this pasta took: the one the launch then ran with.
        self.assertEqual(tried, ordered[: len(tried)])
        self.assertGreaterEqual(len(tried), 2, tried)
        self.assertEqual(given, tried[-1])

    def test_a_hung_trial_is_cut_off_and_the_launch_is_given_the_next_spelling(self) -> None:
        netmeasure = netmeasure_module(self)
        ordered = [" ".join(s) for s in netmeasure.INBOUND_TCP]
        started = time.monotonic()
        tried, given, line = self.launch(
            refuse=f"*{shlex.quote(ordered[0])}", does="exec sleep 600"
        )
        # One trial's timeout, not the hang's length.
        self.assertLess(time.monotonic() - started, netmeasure.TRIAL_TIMEOUT + 60)
        self.assertEqual(line["method"], "netns-pasta", line)
        self.assertEqual(tried, ordered[: len(tried)])
        self.assertGreaterEqual(len(tried), 2, tried)
        self.assertEqual(given, tried[-1])

    def test_when_every_trial_is_refused_the_launch_is_given_the_oldest_spelling(self) -> None:
        netmeasure = netmeasure_module(self)
        ordered = [" ".join(s) for s in netmeasure.INBOUND_TCP]
        tried, given, line = self.launch(refuse="*")
        self.assertEqual(tried, ordered)
        self.assertEqual(given, ordered[-1])
        # The oldest spelling every pasta knows still measures the launch.
        self.assertEqual(line["method"], "netns-pasta", line)


class MalformedResult(unittest.TestCase):
    @unittest.skipUnless(
        sys.platform.startswith("linux"), "the recorder's namespace path is Linux's"
    )
    def test_a_malformed_namespace_result_is_recorded_as_unmeasured(self) -> None:
        # A stand-in pasta runs the launch itself and leaves a result the
        # supervisor must refuse, the way a namespace that wrote garbage would.
        tmp = scratch(self)
        fake = tmp / "fake-pasta-bin"
        fake.mkdir()
        (fake / "pasta").write_text(
            "#!/usr/bin/env bash\n"
            'while [ "$1" != --_init ]; do shift; done\n'
            'scratch="$2"; while [ "$1" != -- ]; do shift; done; shift\n'
            ': >"$scratch/launched"\n'
            '"$@"\n'
            'printf \'{"moved": "garbage"}\' >"$scratch/result.json"\n'
        )
        (fake / "pasta").chmod(0o755)
        ran = tmp / "ran"
        real = tmp / "real"
        real.write_text(f'#!/usr/bin/env bash\ntouch "{ran}"\n')
        real.chmod(0o755)
        env = {"PATH": f"{fake}{os.pathsep}{os.environ['PATH']}", "TMPDIR": str(tmp)}
        run = run_shim(tmp, [str(real)], ["exec", "x"], env=env)
        self.assertEqual(run.returncode, 137, run.stderr)
        self.assertTrue(ran.exists())
        (start,) = starts(lines(tmp / "codex.jsonl"))
        (line,) = measurements(lines(tmp / "codex.jsonl"), start["launch_id"])
        self.assertEqual(line["method"], "unavailable")
        self.assertIn("the measuring supervisor failed (ValueError", line["reason"])
        self.assertFalse(list((tmp / ".pending").glob("*")))
        self.assertEqual(list(tmp.glob("oh-netmeasure-*")), [])


def confined_pasta(tmp: Path) -> Path:
    """A directory holding a stand-in for Ubuntu 26.04's confined pasta: it
    starts only a program whose resolved path is under /usr/bin or /bin
    (26.04's /usr/bin/env resolves into uutils' /usr/lib/cargo/bin), and drops
    what a secure exec drops."""
    confined = tmp / "confined-pasta"
    confined.mkdir()
    (confined / "pasta").write_text(
        "#!/usr/bin/env bash\n"
        'while [ "$1" != -- ]; do shift; done\n'
        "shift\n"
        'case "$1" in\n'
        "  /usr/bin/env | /bin/env) target=/usr/lib/cargo/bin/coreutils/env ;;\n"
        '  *) target=$(realpath -- "$(command -v -- "$1")") ;;\n'
        "esac\n"
        'case "$target" in\n'
        "  /usr/bin/* | /bin/*) ;;\n"
        '  *) echo "Failed to start command or shell: Permission denied" >&2; exit 1 ;;\n'
        "esac\n"
        'exec env -u TMPDIR -u LD_LIBRARY_PATH "$@"\n'
    )
    (confined / "pasta").chmod(0o755)
    return confined


class ConfinedPasta(unittest.TestCase):
    @unittest.skipUnless(
        sys.platform.startswith("linux"), "the recorder's namespace path is Linux's"
    )
    def test_a_pasta_confined_to_starting_system_binaries_reaches_the_init_with_its_environment(
        self,
    ) -> None:
        # Ubuntu 26.04's passt confines pasta (`usr.bin.pasta`): it may start
        # only a program whose resolved path is under /usr/bin or /bin
        # (`/{usr/,}bin/** Ux`), and that secure exec drops TMPDIR,
        # LD_LIBRARY_PATH and the like. 26.04's /usr/bin/env is a symlink to
        # uutils' /usr/lib/cargo/bin/coreutils/env (coreutils-from-uutils), so
        # pasta refuses it there as it refuses a toolcache python. A stand-in
        # pasta enforcing all of that must still reach the namespace's init,
        # which then sees the caller's environment whole.
        tmp = scratch(self)
        confined = confined_pasta(tmp)
        seen = tmp / "init-environment"
        ran = tmp / "ran"
        real = tmp / "counting-double"
        real.write_text(f"#!/usr/bin/env bash\necho run >>{shlex.quote(str(ran))}\n")
        real.chmod(0o755)
        file = tmp / "codex.jsonl"
        kept_library_path = str(tmp / "no-such-library-dir")
        env = {
            "PATH": f"{confined}{os.pathsep}{os.environ['PATH']}",
            "TMPDIR": str(tmp),
            "LD_LIBRARY_PATH": kept_library_path,
            # No shell can export this name; it must cross in the environment.
            "OH_NET.NOT_AN_IDENTIFIER": "kept",
            # Started by the init before anything needs privilege: what it
            # sees is the init's own environment.
            "OH_E2E_NET_OBSERVER": json.dumps(["bash", "-c", 'env >"$0"; echo ready', str(seen)]),
        }
        run = run_shim(tmp, [str(real)], ["exec", "x"], file=file, env=env)
        self.assertEqual(run.returncode, 0, run.stderr)
        self.assertEqual(ran.read_text().splitlines(), ["run"], "the launch ran other than once")
        (start,) = starts(lines(file))
        (line,) = measurements(lines(file), start["launch_id"])
        self.assertNotIn("Permission denied", line.get("reason", ""), line)
        self.assertTrue(seen.exists(), f"pasta never started the namespace's init: {line}")
        environment = dict(
            entry.split("=", 1) for entry in seen.read_text().splitlines() if "=" in entry
        )
        self.assertEqual(environment.get("TMPDIR"), str(tmp))
        self.assertEqual(environment.get("LD_LIBRARY_PATH"), kept_library_path)
        self.assertEqual(environment.get("OH_NET.NOT_AN_IDENTIFIER"), "kept")
        self.assertFalse(list((tmp / ".pending").glob("*")))
        self.assertEqual(list(tmp.glob("oh-netmeasure-*")), [])

    @unittest.skipUnless(
        sys.platform.startswith("linux"), "the recorder's namespace path is Linux's"
    )
    def test_the_namespace_bash_runs_no_startup_file_or_inherited_function(self) -> None:
        # The bash pasta starts runs only the recorder's restore-and-exec: a
        # caller's $BASH_ENV, or an exported function shadowing the `exec` it
        # ends in, must not run there. Each acts only in that bash (its -c
        # string), since every other bash on the way legitimately reads it.
        for channel in ("BASH_ENV", "BASH_FUNC_exec%%"):
            with self.subTest(channel):
                tmp = scratch(self)
                hijacked = tmp / "hijacked"
                caller_code = (
                    "case ${BASH_EXECUTION_STRING:-} in *'export \"$1\"'*) "
                    f"echo ran >>{shlex.quote(str(hijacked))} ;; esac"
                )
                if channel == "BASH_ENV":
                    startup = tmp / "bash-env"
                    startup.write_text(caller_code + "\n")
                    planted = str(startup)
                else:
                    planted = "() { " + caller_code + '; builtin exec "$@"; }'
                real = tmp / "true-double"
                real.write_text("#!/usr/bin/env bash\nbuiltin exit 0\n")
                real.chmod(0o755)
                file = tmp / "codex.jsonl"
                env = {
                    "PATH": f"{confined_pasta(tmp)}{os.pathsep}{os.environ['PATH']}",
                    "TMPDIR": str(tmp),
                    channel: planted,
                }
                run = run_shim(tmp, [str(real)], ["exec", "x"], file=file, env=env)
                self.assertEqual(run.returncode, 0, run.stderr)
                (start,) = starts(lines(file))
                (line,) = measurements(lines(file), start["launch_id"])
                self.assertNotIn("Permission denied", line.get("reason", ""), line)
                self.assertFalse(hijacked.exists(), f"the namespace bash ran {channel}'s code")


PREFLIGHT = SCRIPTS / "network-recorder-preflight.sh"


class LineCase(NamedTuple):
    """A recorder line file the preflight must refuse, and what it must say."""

    name: str
    content: str | None  # None: the recorder wrote no file at all
    expected: str


@unittest.skipIf(WINDOWS, "the preflight guards CI's Linux runners")
class Preflight(unittest.TestCase):
    def run_preflight(self, path: str) -> subprocess.CompletedProcess[str]:
        return subprocess.run(
            [BASH, str(PREFLIGHT), sys.executable],
            capture_output=True,
            text=True,
            env={**os.environ, "PATH": path},
            check=False,
        )

    def test_it_fails_naming_the_refusal_when_pasta_cannot_start_the_recorder(self) -> None:
        # What 26.04's confined pasta said to the recorder's toolcache python,
        # while it still started the bare `true` the old preflight ran.
        tmp = scratch(self)
        refusing = tmp / "refusing-pasta"
        refusing.mkdir()
        (refusing / "pasta").write_text(
            "#!/usr/bin/env bash\n"
            'echo "Failed to start command or shell: Permission denied" >&2\n'
            "exit 1\n"
        )
        (refusing / "pasta").chmod(0o755)
        run = self.run_preflight(f"{refusing}{os.pathsep}{os.environ['PATH']}")
        self.assertEqual(run.returncode, 1, run.stdout + run.stderr)
        self.assertIn("the network recorder cannot measure here", run.stderr)
        self.assertIn("Failed to start command or shell: Permission denied", run.stderr)

    def test_it_fails_naming_each_line_the_recorder_should_never_write(self) -> None:
        # A python standing in for the recorder's alone, writing CONTENT (or no
        # file) as its line file: the preflight's own check of that line runs
        # under the real python, and must name the fault and the next step.
        by_hand = "by hand and read its stderr"
        for name, content, expected in (
            LineCase("no file", None, "left no readable JSON lines"),
            LineCase("not JSON", "{not json\n", "left no readable JSON lines"),
            LineCase("no line", "", "wrote 0 lines for one launch, not 1"),
            LineCase("two lines", '{"a": 1}\n{"a": 2}\n', "wrote 2 lines for one launch, not 1"),
            LineCase("not an object", '["netns-pasta"]\n', "is not a JSON object: ['netns-pasta']"),
            LineCase(
                "no reason",
                '{"method": "unavailable"}\n',
                "cannot measure here: it recorded method 'unavailable' without a reason",
            ),
        ):
            with self.subTest(name):
                tmp = scratch(self)
                write = "" if content is None else f"  printf '%s' {shlex.quote(content)} >\"$4\"\n"
                python = tmp / "python"
                python.write_text(
                    "#!/usr/bin/env bash\n"
                    'if [ "${2##*/}" = e2e-netmeasure.py ]; then  # -I SCRIPT --line-file FILE\n'
                    f"{write}"
                    "  exit 0\n"
                    "fi\n"
                    f'exec {shlex.quote(sys.executable)} "$@"\n'
                )
                python.chmod(0o755)
                run = subprocess.run(
                    [BASH, str(PREFLIGHT), str(python)],
                    capture_output=True,
                    text=True,
                    env={**os.environ, "TMPDIR": str(tmp)},
                    check=False,
                )
                self.assertEqual(run.returncode, 1, run.stdout + run.stderr)
                self.assertIn(expected, run.stderr)
                self.assertIn(by_hand, run.stderr)
                self.assertNotIn("Traceback", run.stderr)
                self.assertEqual(list(tmp.glob("oh-net-preflight-*")), [], "scratch was left")

    def test_it_fails_naming_scratch_space_it_cannot_create(self) -> None:
        tmp = scratch(self)
        run = subprocess.run(
            [BASH, str(PREFLIGHT), sys.executable],
            capture_output=True,
            text=True,
            env={**os.environ, "TMPDIR": str(tmp / "missing")},
            check=False,
        )
        self.assertEqual(run.returncode, 1, run.stdout + run.stderr)
        self.assertIn(f"cannot create scratch space under {tmp / 'missing'}", run.stderr)

    def test_it_fails_naming_an_interpreter_it_cannot_run(self) -> None:
        missing = scratch(self) / "no-such-python"
        run = subprocess.run(
            [BASH, str(PREFLIGHT), str(missing)],
            capture_output=True,
            text=True,
            check=False,
        )
        self.assertEqual(run.returncode, 1, run.stdout + run.stderr)
        self.assertIn(f"cannot run the interpreter `{missing}`", run.stderr)
        self.assertIn("pass a working one as the first argument", run.stderr)

    def test_it_fails_naming_the_exit_of_a_recorder_that_does_not_finish(self) -> None:
        tmp = scratch(self)
        python = tmp / "python"
        python.write_text(
            "#!/usr/bin/env bash\n"
            'if [ "${2##*/}" = e2e-netmeasure.py ]; then echo "recorder broke" >&2; exit 3; fi\n'
            f'exec {shlex.quote(sys.executable)} "$@"\n'
        )
        python.chmod(0o755)
        run = subprocess.run(
            [BASH, str(PREFLIGHT), str(python)],
            capture_output=True,
            text=True,
            env={**os.environ, "TMPDIR": str(tmp)},
            check=False,
        )
        self.assertEqual(run.returncode, 1, run.stdout + run.stderr)
        self.assertIn("recorder broke", run.stderr)
        self.assertIn("the recorder launch of `true` exited 3", run.stderr)
        self.assertIn("by hand and read its stderr", run.stderr)
        self.assertEqual(list(tmp.glob("oh-net-preflight-*")), [], "scratch was left")

    def test_it_fails_where_there_is_no_pasta(self) -> None:
        run = self.run_preflight(path_without(scratch(self), "pasta"))
        self.assertEqual(run.returncode, 1, run.stdout + run.stderr)
        self.assertIn("the network recorder cannot measure here: no pasta on PATH", run.stderr)

    def test_it_passes_where_the_recorder_measures_a_launch_in_the_namespace(self) -> None:
        need_recorder(self)
        run = self.run_preflight(os.environ["PATH"])
        self.assertEqual(run.returncode, 0, run.stdout + run.stderr)
        self.assertIn("measured a launch in pasta's namespace", run.stdout)


class Unstarted(unittest.TestCase):
    def test_an_observer_that_never_reports_ready_falls_back_to_running_the_launch_once(
        self,
    ) -> None:
        # The self-check's observer exits without its `ready`: the namespace
        # never starts the launch, so it runs directly — once — unmeasured.
        need_recorder(self)
        tmp = scratch(self)
        ran = tmp / "ran"
        real = tmp / "counting-double"
        real.write_text(f"#!/usr/bin/env bash\necho run >>{shlex.quote(str(ran))}\n")
        real.chmod(0o755)
        file = tmp / "codex.jsonl"
        run = run_shim(
            tmp,
            [str(real)],
            ["exec", "x"],
            file=file,
            env={"OH_E2E_NET_OBSERVER": '["false"]', "TMPDIR": str(tmp)},
        )
        self.assertEqual(run.returncode, 0, run.stderr)
        # The namespace's own error is the line's to carry, not the launch's
        # stderr, which stays the harness's alone.
        self.assertNotIn(b"without reporting ready", run.stderr)
        self.assertEqual(ran.read_text().splitlines(), ["run"], "the launch ran other than once")
        (start,) = starts(lines(file))
        (line,) = measurements(lines(file), start["launch_id"])
        self.assertEqual(line["method"], "unavailable")
        self.assertIn("the measuring namespace could not start", line["reason"])
        self.assertIn("without reporting ready", line["reason"])
        self.assertFalse(list((tmp / ".pending").glob("*")))
        self.assertEqual(
            sorted(p.name for p in tmp.glob("oh-netmeasure-*")),
            [],
            "the supervisor left its scratch",
        )

    @unittest.skipUnless(
        sys.platform.startswith("linux"), "the recorder's namespace path is Linux's"
    )
    def test_a_pasta_that_cannot_be_spawned_falls_back_to_running_the_launch_once(self) -> None:
        # Every inbound-TCP trial (`inbound_tcp`) fails to spawn first, so this
        # is also the supervisor's recovery from unspawnable trials: it goes on
        # to the launch, whose own spawn failure runs it directly, once.
        tmp = scratch(self)
        unspawnable = tmp / "unspawnable-pasta"
        unspawnable.mkdir()
        (unspawnable / "pasta").write_text("#!/nonexistent/interpreter\n")
        (unspawnable / "pasta").chmod(0o755)
        ran = tmp / "ran"
        real = tmp / "counting-double"
        real.write_text(f"#!/usr/bin/env bash\necho run >>{shlex.quote(str(ran))}\n")
        real.chmod(0o755)
        file = tmp / "codex.jsonl"
        env = {"PATH": f"{unspawnable}{os.pathsep}{os.environ['PATH']}", "TMPDIR": str(tmp)}
        run = run_shim(tmp, [str(real)], ["exec", "x"], file=file, env=env)
        self.assertEqual(run.returncode, 0, run.stderr)
        self.assertEqual(ran.read_text().splitlines(), ["run"], "the launch ran other than once")
        (start,) = starts(lines(file))
        (line,) = measurements(lines(file), start["launch_id"])
        self.assertEqual(line["method"], "unavailable")
        self.assertIn("cannot start pasta", line["reason"])
        self.assertFalse(list((tmp / ".pending").glob("*")))
        self.assertEqual(list(tmp.glob("oh-netmeasure-*")), [])

    def test_a_harness_that_cannot_start_inside_the_namespace_is_recorded_unmeasured(self) -> None:
        # The namespace is up and has begun the launch when the harness turns
        # out not to start: no measurement exists, and the line says so.
        need_recorder(self)
        tmp = scratch(self)
        real = tmp / "broken-interpreter"
        real.write_text("#!/nonexistent/interpreter\n")
        real.chmod(0o755)
        file = tmp / "codex.jsonl"
        run = run_shim(tmp, [str(real)], ["exec", "x"], file=file, env={"TMPDIR": str(tmp)})
        self.assertEqual(run.returncode, 137, run.stderr)
        self.assertIn(b"interpreter", run.stderr)
        (start,) = starts(lines(file))
        (line,) = measurements(lines(file), start["launch_id"])
        self.assertEqual(line["method"], "unavailable")
        self.assertIn("the measuring namespace ended without a measurement", line["reason"])
        self.assertFalse(list((tmp / ".pending").glob("*")))
        self.assertEqual(list(tmp.glob("oh-netmeasure-*")), [])

    @unittest.skipUnless(sys.platform.startswith("linux"), "a Linux host without pasta")
    def test_a_direct_launch_that_cannot_start_is_recorded_as_127(self) -> None:
        tmp = scratch(self)
        real = tmp / "broken-interpreter"
        real.write_text("#!/nonexistent/interpreter\n")
        real.chmod(0o755)
        file = tmp / "codex.jsonl"
        no_pasta = path_without(tmp, "pasta")
        run = run_shim(tmp, [str(real)], ["exec", "x"], file=file, env={"PATH": no_pasta})
        self.assertEqual(run.returncode, 127, run.stderr)
        self.assertIn(b"cannot start", run.stderr)
        (start,) = starts(lines(file))
        (line,) = measurements(lines(file), start["launch_id"])
        self.assertEqual((line["method"], line["exit"]), ("unavailable", 127))
        self.assertFalse(list((tmp / ".pending").glob("*")))


class Unwritable(unittest.TestCase):
    def test_a_measured_launch_whose_line_cannot_be_written_fails_the_shim(self) -> None:
        # The launch makes the telemetry file read-only; the supervisor, on the
        # host, cannot append its line, says which file and why, and the shim
        # exits 125 rather than pass the launch off as recorded.
        need_recorder(self)
        tmp = scratch(self)
        file = tmp / "codex.jsonl"
        real = tmp / "locking-double"
        real.write_text(f'#!/usr/bin/env bash\nchmod a-w "{file}"\nexit 4\n')
        real.chmod(0o755)
        run = run_shim(tmp, [str(real)], ["exec", "x"], file=file, env={"TMPDIR": str(tmp)})
        file.chmod(0o644)
        self.assertEqual(run.returncode, 125, run.stderr)
        self.assertIn(f"measurement line to {file}".encode(), run.stderr)
        (start,) = starts(lines(file))
        self.assertEqual(measurements(lines(file), start["launch_id"]), [])
        self.assertFalse(
            list((tmp / ".pending").glob("*")), "the pending marker outlived the failure"
        )

    def test_a_start_line_or_marker_that_cannot_be_written_refuses_the_launch(self) -> None:
        # The recorder writes the marker, then the start line, before the
        # launch — the measuring recorder on Linux, the shim's own fallback
        # elsewhere; where either cannot be written it says which and why, and
        # neither runs the launch nor leaves a marker the budget would wait on.
        for blocked, said in (("line", "cannot append to"), ("marker", "cannot create")):
            with self.subTest(blocked=blocked):
                tmp = scratch(self)
                ran = tmp / "ran"
                real = tmp / "real"
                real.write_text(f'#!/usr/bin/env bash\ntouch "{ran}"\n')
                real.chmod(0o755)
                file = tmp / "codex.jsonl"
                # A directory where the line file goes, or a file where the
                # markers' directory goes.
                if blocked == "line":
                    file.mkdir()
                else:
                    (tmp / ".pending").write_text("")
                run = run_shim(tmp, [str(real)], ["exec", "x"], file=file)
                self.assertNotEqual(run.returncode, 0, run.stderr)
                self.assertIn(said.encode(), run.stderr)
                self.assertFalse(ran.exists(), "the launch ran with nothing recorded for it")
                if blocked == "line":
                    self.assertFalse(
                        list((tmp / ".pending").glob("*")), "the marker outlived the refusal"
                    )
                else:
                    self.assertFalse(file.exists(), "a start line was written with no marker")

    def test_a_refused_start_line_whose_marker_cannot_be_removed_says_how_to_recover(
        self,
    ) -> None:
        # The line cannot be appended and the marker it already made cannot be
        # removed (an `rm` first on PATH that fails, so the shim's own
        # recording, with no python3 to hand it to): the refusal names the
        # marker the budget step would wait on, and how to clear it.
        tmp = scratch(self)
        ran = tmp / "ran"
        real = tmp / "real"
        real.write_text(f'#!/usr/bin/env bash\ntouch "{ran}"\n')
        real.chmod(0o755)
        failing = tmp / "failing-rm"
        failing.mkdir()
        (failing / "rm").write_text("#!/usr/bin/env bash\nexit 1\n")
        (failing / "rm").chmod(0o755)
        file = tmp / "codex.jsonl"
        file.mkdir()
        run = run_shim(
            tmp,
            [str(real)],
            ["exec", "x"],
            file=file,
            env={"PATH": f"{failing}{os.pathsep}{path_without(tmp, 'python3')}"},
        )
        self.assertEqual(run.returncode, 126, run.stderr)
        (marker,) = (tmp / ".pending").glob("*")
        # As the shim spells it: the line file's directory, then `/`, whatever
        # separator that directory was given in (`\` on Windows).
        spelled = f"{tmp}/.pending/{marker.name}"
        self.assertIn(f"nor remove its pending marker {spelled}".encode(), run.stderr)
        self.assertIn(b"remove the marker, then rerun", run.stderr)
        self.assertFalse(ran.exists(), "the launch ran with nothing recorded for it")


class SupervisorStart(unittest.TestCase):
    """The measuring supervisor's own refusals and losses before the launch,
    where the shim hands the start line to it."""

    @unittest.skipIf(WINDOWS, "the measurer forks its supervisor, which Git Bash's python3 cannot")
    def test_a_start_line_it_cannot_append_whose_marker_it_cannot_remove_says_how_to_recover(
        self,
    ) -> None:
        # The marker is made (its file already there and writable), the line
        # cannot be appended (a directory where the file goes), and the marker
        # cannot then be removed (its directory is read-only): the refusal
        # names the marker the budget step would wait on and how to clear it.
        tmp = scratch(self)
        markers = tmp / ".pending"
        markers.mkdir()
        pending = markers / "L"
        pending.write_text("")
        markers.chmod(0o555)
        self.addCleanup(markers.chmod, 0o755)
        (tmp / "codex.jsonl").mkdir()
        ran = tmp / "ran"
        run = measure_directly(tmp, start_line("L"), ["touch", str(ran)])
        self.assertEqual(run.returncode, 126, run.stderr)
        self.assertIn(f"nor remove its pending marker {pending}".encode(), run.stderr)
        self.assertIn(b"remove the marker, then rerun", run.stderr)
        self.assertFalse(ran.exists(), "the launch ran with nothing recorded for it")

    @unittest.skipIf(WINDOWS, "SIGKILL and a FIFO are POSIX")
    def test_a_supervisor_lost_before_its_start_line_runs_nothing_and_clears_its_marker(
        self,
    ) -> None:
        # The line file is a FIFO nobody reads, so the supervisor blocks
        # opening it once its marker is made, and is SIGKILLed there. The
        # measurer then finds no start line (it opens the FIFO and reads its
        # end), so it records nothing — a measurement line would block on the
        # FIFO and time this test out — removes the marker, says the launch did
        # not run, and exits 137.
        tmp = scratch(self)
        file = tmp / "codex.jsonl"
        os.mkfifo(file)
        pending = tmp / ".pending" / "L"
        ran = tmp / "ran"
        measurer = subprocess.Popen(
            measure_argv(tmp, start_line("L"), ["touch", str(ran)]),
            stdin=subprocess.DEVNULL,
            stdout=subprocess.DEVNULL,
            stderr=subprocess.PIPE,
        )
        self.addCleanup(measurer.kill)
        deadline = time.monotonic() + 30
        while not pending.exists() and time.monotonic() < deadline:
            time.sleep(0.02)
        self.assertTrue(pending.exists(), "the supervisor never made its marker")
        (supervisor,) = children(measurer.pid)
        os.kill(supervisor, signal.SIGKILL)
        # Let the measurer's read of the FIFO end: a writer that opens once it
        # is reading, and closes having written nothing.
        while time.monotonic() < deadline:
            try:
                os.close(os.open(file, os.O_WRONLY | os.O_NONBLOCK))
                break
            except OSError:
                time.sleep(0.02)
        _, stderr = measurer.communicate(timeout=30)
        self.assertEqual(measurer.returncode, 137, stderr)
        self.assertIn(b"ended before recording it, so it did not run", stderr)
        self.assertFalse(pending.exists(), "the marker outlived the lost supervisor")
        self.assertFalse(ran.exists(), "the launch ran with nothing recorded for it")


class LostResult(unittest.TestCase):
    def test_a_namespace_that_ran_the_launch_but_left_no_result_records_it_unmeasured(self) -> None:
        # The launch plants a directory where the namespace's init writes its
        # result (the scratch path is in the init's argv), so the init cannot
        # write it: the launch ran, and the supervisor records that it went
        # unmeasured. (A chmod would not do: the launch is root in its user
        # namespace.)
        need_recorder(self)
        tmp = scratch(self)
        own_tmp = tmp / "own-tmp"
        own_tmp.mkdir()
        real = tmp / "result-blocking-double"
        real.write_text(
            "#!/usr/bin/env bash\n"
            "scratch=\"$(tr '\\0' '\\n' </proc/1/cmdline | sed -n '/^--_init$/{n;p;q}')\"\n"
            'mkdir "$scratch/result.json.partial"\n'
        )
        real.chmod(0o755)
        file = tmp / "codex.jsonl"
        run = run_shim(tmp, [str(real)], ["exec", "x"], file=file, env={"TMPDIR": str(own_tmp)})
        self.assertEqual(run.returncode, 137, run.stderr)
        (start,) = starts(lines(file))
        (line,) = measurements(lines(file), start["launch_id"])
        self.assertEqual(line["method"], "unavailable")
        self.assertIn("the measuring namespace ended without a measurement", line["reason"])
        self.assertFalse(list((tmp / ".pending").glob("*")), "the pending marker outlived the line")
        self.assertEqual(list(own_tmp.iterdir()), [], "the supervisor left its scratch behind")


class Fallback(unittest.TestCase):
    """Where the method cannot run, the launch still runs, unmeasured and said so."""

    def assert_unavailable(
        self, tmp: Path, run: subprocess.CompletedProcess[bytes], blob: bytes, reason: str
    ) -> None:
        self.assertEqual(run.returncode, 5, run.stderr)
        self.assertEqual(run.stdout, blob)
        records = lines(tmp / "codex.jsonl")
        (start,) = starts(records)
        (line,) = measurements(records, start["launch_id"])
        self.assertEqual(line["method"], "unavailable")
        self.assertEqual(set(line), UNAVAILABLE_FIELDS, line)
        self.assertIn(reason, line["reason"])
        self.assertEqual(line["exit"], 5)
        for field in ("rx_bytes", "tx_bytes", "payload_rx_estimate", "payload_tx_estimate"):
            self.assertNotIn(field, line)

    def echo(self, tmp: Path) -> Path:
        real = tmp / "echo-double"
        real.write_text("#!/usr/bin/env bash\ncat\nexit 5\n")
        real.chmod(0o755)
        return real

    @unittest.skipIf(WINDOWS, "the legs' platforms are named through OH_E2E_OS on unix")
    def test_macos_and_windows_legs_run_the_launch_unmeasured(self) -> None:
        for leg in ("Darwin", "MINGW64_NT-10.0-20348"):
            with self.subTest(leg=leg):
                tmp = scratch(self)
                blob = os.urandom(70_000) + b"\x00\r\n"
                run = run_shim(
                    tmp, [str(self.echo(tmp))], ["exec", "-"], stdin=blob, env={"OH_E2E_OS": leg}
                )
                self.assert_unavailable(tmp, run, blob, f"this leg is {leg}")

    @unittest.skipIf(WINDOWS, "the legs' platforms are named through OH_E2E_OS on unix")
    def test_a_native_binary_is_wrapped_under_a_utf8_locale(self) -> None:
        # A native harness (opencode's Mach-O on macOS) starts with bytes no
        # UTF-8 decodes, which BSD tr refuses under a UTF-8 locale; the
        # self-wrap check must still read them and run the launch.
        tmp = scratch(self)
        real = tmp / "native-double"
        real.write_bytes(b"#!/usr/bin/env bash\n# \xcf\xfa\xed\xfe\x80\xff\ncat\nexit 5\n")
        real.chmod(0o755)
        blob = os.urandom(4_096)
        run = run_shim(
            tmp,
            [str(real)],
            ["run", "hi"],
            harness="opencode",
            stdin=blob,
            env={"OH_E2E_OS": "Darwin", "LC_ALL": "en_US.UTF-8"},
        )
        self.assert_unavailable(tmp, run, blob, "this leg is Darwin")

    @unittest.skipUnless(sys.platform.startswith("linux"), "a Linux host without pasta")
    def test_a_linux_host_without_pasta_runs_the_launch_unmeasured(self) -> None:
        tmp = scratch(self)
        bare = tmp / "bare-path"
        bare.mkdir()
        for tool in (
            "bash",
            "jq",
            "python3",
            "cat",
            "od",
            "tr",
            "dirname",
            "uname",
            "date",
            "head",
            "grep",
            "mkdir",
            "rm",
        ):
            found = subprocess.run(
                ["bash", "-c", f"command -v {tool}"], capture_output=True, text=True
            ).stdout.strip()
            if found:
                (bare / tool).symlink_to(found)
        blob = os.urandom(70_000)
        run = run_shim(
            tmp, [str(self.echo(tmp))], ["exec", "-"], stdin=blob, env={"PATH": str(bare)}
        )
        self.assert_unavailable(tmp, run, blob, "no pasta on PATH")

    @unittest.skipIf(WINDOWS, "the legs are named through OH_E2E_OS on unix")
    def test_a_signal_to_the_fallbacks_process_group_ends_the_launch_and_is_recorded(self) -> None:
        # The macOS/Windows fallback runs the launch in the shim's own process
        # group; oneharness's SIGTERM to that group ends it, and the shim
        # still records it.
        tmp = scratch(self)
        heartbeat = tmp / "heartbeat"
        real = tmp / "real"
        real.write_text(
            "#!/usr/bin/env bash\nexec "
            + " ".join(transfer_argv(0, 0, 0, "--linger", "60", "--heartbeat", str(heartbeat)))
            + "\n"
        )
        real.chmod(0o755)
        file = tmp / "codex.jsonl"
        shim = subprocess.Popen(
            [
                BASH,
                str(NETSHIM),
                "--suite",
                "codex",
                "--harness",
                "codex",
                "--real",
                str(real),
                "--self",
                str(tmp / "shims" / "codex"),
                "--file",
                str(file),
                "--",
                "exec",
                "x",
            ],
            stdin=subprocess.DEVNULL,
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
            env={**os.environ, "OH_E2E_OS": "Darwin"},
            start_new_session=True,
        )
        for _ in range(100):
            if heartbeat.exists():
                break
            time.sleep(0.1)
        os.killpg(shim.pid, signal.SIGTERM)
        self.assertEqual(shim.wait(timeout=30), 128 + signal.SIGTERM)
        (start,) = starts(lines(file))
        (line,) = measurements(lines(file), start["launch_id"])
        self.assertEqual((line["method"], line["exit"]), ("unavailable", 128 + signal.SIGTERM))
        size = heartbeat.stat().st_size
        time.sleep(0.5)
        self.assertEqual(heartbeat.stat().st_size, size, "the launch outlived the signal")

    @unittest.skipUnless(sys.platform.startswith("linux"), "a Linux host without pasta")
    def test_a_signal_to_an_unmeasured_launch_reaches_it_and_is_recorded(self) -> None:
        tmp = scratch(self)
        heartbeat = tmp / "heartbeat"
        real = tmp / "real"
        real.write_text(
            "#!/usr/bin/env bash\nexec "
            + " ".join(transfer_argv(0, 0, 0, "--linger", "60", "--heartbeat", str(heartbeat)))
            + "\n"
        )
        real.chmod(0o755)
        file = tmp / "codex.jsonl"
        no_pasta = path_without(tmp, "pasta")
        shim = subprocess.Popen(
            [
                BASH,
                str(NETSHIM),
                "--suite",
                "codex",
                "--harness",
                "codex",
                "--real",
                str(real),
                "--self",
                str(tmp / "shims" / "codex"),
                "--file",
                str(file),
                "--",
                "exec",
                "x",
            ],
            stdin=subprocess.DEVNULL,
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
            env={**os.environ, "PATH": no_pasta},
        )
        for _ in range(100):
            if heartbeat.exists():
                break
            time.sleep(0.1)
        shim.send_signal(signal.SIGTERM)
        self.assertEqual(shim.wait(timeout=30), 128 + signal.SIGTERM)
        (start,) = starts(lines(file))
        (line,) = measurements(lines(file), start["launch_id"])
        self.assertEqual((line["method"], line["exit"]), ("unavailable", 128 + signal.SIGTERM))
        size = heartbeat.stat().st_size
        time.sleep(0.5)
        self.assertEqual(heartbeat.stat().st_size, size, "the launch outlived the signal")

    @unittest.skipIf(
        WINDOWS, "the measurer forks its supervisor and SIGKILLs the launch's process group"
    )
    def test_an_unmeasured_launch_that_ignores_the_stop_is_killed_after_the_grace(self) -> None:
        # The supervisor relays the shim's stop to the direct launch's group;
        # a launch that ignores it is SIGKILLed KILL_GRACE later and recorded
        # with that exit, and runs no further.
        tmp = scratch(self)
        heartbeat = tmp / "heartbeat"
        real = tmp / "real"
        real.write_text(
            "#!/usr/bin/env bash\ntrap '' TERM\n"
            f'while :; do printf . >>"{heartbeat}"; sleep 0.1; done\n'
        )
        real.chmod(0o755)
        file = tmp / "codex.jsonl"
        shim = subprocess.Popen(
            [
                BASH,
                str(NETSHIM),
                "--suite",
                "codex",
                "--harness",
                "codex",
                "--real",
                str(real),
                "--self",
                str(tmp / "shims" / "codex"),
                "--file",
                str(file),
                "--",
                "exec",
                "x",
            ],
            stdin=subprocess.DEVNULL,
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
            env={**os.environ, "OH_E2E_OS": "Darwin"},
        )
        self.addCleanup(shim.kill)
        for _ in range(100):
            if heartbeat.exists():
                break
            time.sleep(0.1)
        stopped = time.monotonic()
        shim.send_signal(signal.SIGTERM)
        self.assertEqual(shim.wait(timeout=30), 128 + signal.SIGKILL)
        self.assertGreaterEqual(time.monotonic() - stopped, KILL_GRACE - 0.5)
        (start,) = starts(lines(file))
        (line,) = measurements(lines(file), start["launch_id"])
        self.assertEqual((line["method"], line["exit"]), ("unavailable", 128 + signal.SIGKILL))
        size = heartbeat.stat().st_size
        time.sleep(0.5)
        self.assertEqual(heartbeat.stat().st_size, size, "the launch outlived the kill")

    @unittest.skipIf(
        WINDOWS, "the measurer forks its supervisor and SIGKILLs the launch's process group"
    )
    def test_a_descendant_that_ignores_the_stop_its_launch_obeys_is_killed_after_the_grace(
        self,
    ) -> None:
        # The launch exits on the relayed stop at once, but a child it started
        # in its group ignores it: the supervisor must not take the leader's
        # exit for the group's, and SIGKILLs what is left KILL_GRACE later.
        # The leader becomes a plain `sleep`, which the stop ends by default,
        # whatever a shell's own `wait` does with it.
        tmp = scratch(self)
        heartbeat = tmp / "heartbeat"
        pids = tmp / "pids"
        real = tmp / "real"
        real.write_text(
            "#!/usr/bin/env bash\n"
            f"(trap '' TERM; while :; do printf . >>\"{heartbeat}\"; sleep 0.1; done) &\n"
            f'echo "$!" >"{pids}"\n'
            "exec sleep 60\n"
        )
        real.chmod(0o755)
        file = tmp / "codex.jsonl"
        said = tmp / "stderr"
        err = said.open("wb")
        self.addCleanup(err.close)
        shim = subprocess.Popen(
            [
                BASH,
                str(NETSHIM),
                "--suite",
                "codex",
                "--harness",
                "codex",
                "--real",
                str(real),
                "--self",
                str(tmp / "shims" / "codex"),
                "--file",
                str(file),
                "--",
                "exec",
                "x",
            ],
            stdin=subprocess.DEVNULL,
            stdout=subprocess.DEVNULL,
            stderr=err,
            env={**os.environ, "OH_E2E_OS": "Darwin"},
        )
        self.addCleanup(shim.kill)
        for _ in range(100):
            if heartbeat.exists() and pids.exists() and pids.read_text().strip():
                break
            time.sleep(0.1)
        descendant = int(pids.read_text())
        # Only the pid this test's launch reported is ever signalled.
        self.addCleanup(lambda: running(descendant) and os.kill(descendant, signal.SIGKILL))
        stopped = time.monotonic()
        shim.send_signal(signal.SIGTERM)
        self.assertEqual(shim.wait(timeout=30), 128 + signal.SIGTERM, said.read_text())
        self.assertFalse(running(descendant), "the launch's descendant outlived the measurer")
        self.assertGreaterEqual(time.monotonic() - stopped, KILL_GRACE - 0.5)
        (start,) = starts(lines(file))
        (line,) = measurements(lines(file), start["launch_id"])
        self.assertEqual((line["method"], line["exit"]), ("unavailable", 128 + signal.SIGTERM))
        size = heartbeat.stat().st_size
        time.sleep(0.5)
        self.assertEqual(heartbeat.stat().st_size, size, "the descendant outlived the kill")

    @unittest.skipUnless(sys.platform.startswith("linux"), "a Linux host without python3")
    def test_a_linux_host_without_python3_runs_the_launch_unmeasured(self) -> None:
        tmp = scratch(self)
        bare = tmp / "bare-path"
        bare.mkdir()
        for tool in (
            "bash",
            "jq",
            "cat",
            "od",
            "tr",
            "dirname",
            "uname",
            "date",
            "mkdir",
            "rm",
            "head",
            "grep",
            "pasta",
        ):
            found = subprocess.run(
                ["bash", "-c", f"command -v {tool}"], capture_output=True, text=True
            ).stdout.strip()
            if found:
                (bare / tool).symlink_to(found)
        blob = os.urandom(70_000)
        run = run_shim(
            tmp, [str(self.echo(tmp))], ["exec", "-"], stdin=blob, env={"PATH": str(bare)}
        )
        self.assert_unavailable(tmp, run, blob, "no python3 on PATH")

    @unittest.skipIf(WINDOWS, "the legs are named through OH_E2E_OS on unix")
    def test_a_launch_whose_line_cannot_be_written_fails_the_shim(self) -> None:
        # The launch ran, but an unrecorded launch must not pass for a
        # recorded one: the recorder exits 125, saying why — the measurer
        # where python3 runs it, the shim itself where none does.
        for leg, said in (
            ("measurer", b"cannot append launch "),
            ("no-python3", b"exited 4, but its measurement line could not be written"),
        ):
            with self.subTest(leg=leg):
                tmp = scratch(self)
                env = {"OH_E2E_OS": "Darwin"}
                if leg == "no-python3":
                    env["PATH"] = path_without(tmp, "python3")
                file = tmp / "codex.jsonl"
                real = tmp / "locking-double"
                real.write_text(f'#!/usr/bin/env bash\nchmod a-w "{file}"\nexit 4\n')
                real.chmod(0o755)
                run = run_shim(tmp, [str(real)], ["exec", "x"], file=file, env=env)
                file.chmod(0o644)
                self.assertEqual(run.returncode, 125, run.stderr)
                self.assertIn(said, run.stderr)
                (start,) = starts(lines(file))
                self.assertEqual(measurements(lines(file), start["launch_id"]), [])

    def test_this_platform_records_every_launch_once(self) -> None:
        # Whatever this host is, a launch through the shim gets one start and
        # one measurement line, measured or not.
        tmp = scratch(self)
        run = run_shim(tmp, [str(self.echo(tmp))], ["--version"], stdin=b"x")
        self.assertEqual(run.returncode, 5, run.stderr)
        records = lines(tmp / "codex.jsonl")
        (start,) = starts(records)
        self.assertEqual(start["kind"], "local")
        self.assertEqual(len(measurements(records, start["launch_id"])), 1)

    def test_a_leg_named_unmeasured_on_a_windows_host_runs_the_launch_without_python(
        self,
    ) -> None:
        # scripts/e2e-variants-test.sh names its leg `unmeasured` on every
        # platform. The name picks the recorder's method, never whether the
        # host's python3 can run the measurer: Git Bash's cannot fork, so on a
        # host whose `uname -s` is Windows the shim records the launch itself.
        # The host is played by doubles: that `uname`, and a python3 that fails
        # as one that cannot fork does.
        tmp = scratch(self)
        host = tmp / "windows-host"
        host.mkdir()
        (host / "uname").write_text("#!/usr/bin/env bash\necho MINGW64_NT-10.0-20348\n")
        (host / "python3").write_text(
            "#!/usr/bin/env bash\necho 'python3: os.fork is unavailable here' >&2\nexit 1\n"
        )
        for double in ("uname", "python3"):
            (host / double).chmod(0o755)
        blob = os.urandom(4_096)
        run = run_shim(
            tmp,
            [str(self.echo(tmp))],
            ["exec", "-"],
            stdin=blob,
            env={"OH_E2E_OS": "unmeasured", "PATH": f"{host}{os.pathsep}{os.environ['PATH']}"},
        )
        self.assert_unavailable(tmp, run, blob, "this leg is unmeasured")


def stops() -> tuple[signal.Signals, ...]:
    """The stops the shim and the measurer defer while the launch starts,
    read when a test runs: SIGHUP is POSIX-only, and this module is imported
    on Windows too."""
    return (signal.SIGTERM, signal.SIGINT, signal.SIGHUP)


@unittest.skipUnless(sys.platform.startswith("linux"), "the measurer the shim execs runs on Linux")
class StoppedWhileStarting(unittest.TestCase):
    """A suite stopped by its caller signals the whole group; one stop that
    lands after the shim's start line but before the measurer's handlers are
    in place must not leave that start without a line. A python3 first on
    PATH holds the shim in that window long enough to aim at."""

    def python(self) -> str:
        return subprocess.run(
            ["bash", "-c", "command -v python3"], capture_output=True, text=True, check=True
        ).stdout.strip()

    def start(self, tmp: Path, held: Path, real: Path, path: str) -> subprocess.Popen[bytes]:
        shim = subprocess.Popen(
            [
                BASH,
                str(NETSHIM),
                "--suite",
                "codex",
                "--harness",
                "codex",
                "--real",
                str(real),
                "--self",
                str(tmp / "shims" / "codex"),
                "--file",
                str(tmp / "codex.jsonl"),
                "--",
                "exec",
                "x",
            ],
            stdin=subprocess.DEVNULL,
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
            env={**os.environ, "PATH": f"{held.parent}{os.pathsep}{path}"},
            start_new_session=True,
        )

        def reap() -> None:
            if shim.poll() is None:
                os.killpg(shim.pid, signal.SIGKILL)
                shim.wait()

        self.addCleanup(reap)
        return shim

    def stop_when_reached(
        self, shim: subprocess.Popen[bytes], reached: Path, stop: int = signal.SIGTERM
    ) -> None:
        for _ in range(300):
            if reached.exists():
                break
            time.sleep(0.05)
        self.assertTrue(reached.exists(), "the shim never reached its measurer")
        os.killpg(shim.pid, stop)

    def only_line(self, tmp: Path) -> Record:
        records = lines(tmp / "codex.jsonl")
        (start,) = starts(records)
        (line,) = measurements(records, start["launch_id"])
        self.assertEqual(list((tmp / ".pending").glob("*")), [], "a pending marker was left")
        return line

    def lingering(self, tmp: Path) -> Path:
        real = tmp / "real"
        real.write_text(
            "#!/usr/bin/env bash\nexec "
            + " ".join(transfer_argv(0, 0, 0, "--linger", "600"))
            + "\n"
        )
        real.chmod(0o755)
        return real

    def blocking_python(self, tmp: Path, stop: int) -> tuple[Path, Path]:
        # Holds `stop` blocked until the test's stop is pending, then execs
        # the real interpreter, so that stop reaches the measurer already
        # pending at its first instruction.
        reached = tmp / "reached"
        held = tmp / "held-python" / "python3"
        held.parent.mkdir()
        held.write_text(
            f"#!{self.python()} -I\n"
            "import os, signal, sys, time\n"
            f"signal.pthread_sigmask(signal.SIG_BLOCK, {{{int(stop)}}})\n"
            f"open({str(reached)!r}, 'w').close()\n"
            f"while {int(stop)} not in signal.sigpending():\n"
            "    time.sleep(0.01)\n"
            f"os.execv({self.python()!r}, [{self.python()!r}, *sys.argv[1:]])\n"
        )
        held.chmod(0o755)
        return held, reached

    def test_a_stop_before_the_measurer_is_ready_still_leaves_the_launch_one_line(self) -> None:
        tmp = scratch(self)
        reached = tmp / "reached"
        held = tmp / "slow-python" / "python3"
        held.parent.mkdir()
        held.write_text(
            f'#!/usr/bin/env bash\n: >"{reached}"\nsleep 1\nexec "{self.python()}" "$@"\n'
        )
        held.chmod(0o755)
        real = tmp / "echo-double"
        real.write_text("#!/usr/bin/env bash\ncat\nexit 5\n")
        real.chmod(0o755)
        shim = self.start(tmp, held, real, os.environ["PATH"])
        self.stop_when_reached(shim, reached)
        # Dropped, the stop leaves the launch to run its course and be recorded.
        self.assertEqual(shim.wait(timeout=60), 5)
        self.assertEqual(self.only_line(tmp)["exit"], 5)

    def test_a_stop_pending_as_a_direct_launch_starts_reaches_it_and_is_recorded(self) -> None:
        for stop in stops():
            with self.subTest(stop=stop.name):
                tmp = scratch(self)
                held, reached = self.blocking_python(tmp, stop)
                shim = self.start(tmp, held, self.lingering(tmp), path_without(tmp, "pasta"))
                self.stop_when_reached(shim, reached, stop)
                # The stop itself reaches the launch, which ends by it.
                self.assertEqual(shim.wait(timeout=60), 128 + stop)
                line = self.only_line(tmp)
                self.assertEqual((line["method"], line["exit"]), ("unavailable", 128 + stop))

    def test_a_stop_pending_as_a_measured_launch_starts_stops_its_namespace_and_is_recorded(
        self,
    ) -> None:
        need_recorder(self)
        for stop in stops():
            with self.subTest(stop=stop.name):
                tmp = scratch(self)
                held, reached = self.blocking_python(tmp, stop)
                shim = self.start(tmp, held, self.lingering(tmp), os.environ["PATH"])
                self.stop_when_reached(shim, reached, stop)
                # Any stop stops the namespace, whose line carries SIGTERM's exit
                # whether its init ended the launch or never started it.
                self.assertEqual(shim.wait(timeout=60), 128 + signal.SIGTERM)
                line = self.only_line(tmp)
                self.assertEqual(
                    (line["method"], line["exit"]), ("netns-pasta", 128 + signal.SIGTERM)
                )

    def test_a_launch_stopped_before_its_namespace_is_up_is_never_started_and_is_measured(
        self,
    ) -> None:
        # The caller that stopped the launch has gone, and taken the
        # executable with it, before the namespace could start it.
        need_recorder(self)
        tmp = scratch(self)
        reached, gone = tmp / "reached", tmp / "gone"
        # Held until the supervisor has asked this namespace to stop, too.
        hold = (
            f": >{shlex.quote(str(reached))}; "
            'for arg; do case "$arg" in */oh-netmeasure-*) own="$arg" ;; esac; done; '
            f'until [ -e {shlex.quote(str(gone))} ] && [ -e "$own/stop" ]; '
            f"do sleep 0.05; done; {THROUGH}"
        )
        stand_in = pasta_stand_in(tmp, hold, hold)
        real = self.lingering(tmp)
        shim = self.start(tmp, stand_in / "pasta", real, os.environ["PATH"])
        self.stop_when_reached(shim, reached)
        real.unlink()
        gone.touch()
        # The status a launch the stop did reach would have ended with.
        self.assertEqual(shim.wait(timeout=60), 128 + signal.SIGTERM)
        line = self.only_line(tmp)
        self.assertEqual(
            (line["method"], line["exit"], line["stopped"]),
            ("netns-pasta", 128 + signal.SIGTERM, "requested"),
        )


class Refusal(unittest.TestCase):
    def test_the_shim_refuses_to_wrap_itself_or_another_shim(self) -> None:
        tmp = scratch(self)
        own = tmp / "shims" / "codex"
        own.parent.mkdir(parents=True, exist_ok=True)
        own.write_text("#!/usr/bin/env bash\n# oneharness-network-shim suite=codex\nexit 0\n")
        own.chmod(0o755)
        other = tmp / "other-shim"
        other.write_text(own.read_text())
        other.chmod(0o755)
        for real in (own, other):
            with self.subTest(real=real.name):
                run = run_shim(tmp, [str(real)], ["exec", "x"])
                self.assertEqual(run.returncode, 126)
                self.assertIn(b"refusing to wrap", run.stderr)
                self.assertEqual(lines(tmp / "codex.jsonl"), [], "a refused launch was recorded")


class KindCase(NamedTuple):
    harness: str
    argv: list[str]
    kind: str


class Kinds(unittest.TestCase):
    """The launch kind each argv is recorded under (on the fallback, which is quick)."""

    CASES = tuple(
        KindCase(*case)
        for case in (
            ("codex", ["exec", "--json", "hi"], "exec"),
            ("codex", ["exec", "resume", "-c", "sandbox_mode=read-only", "th", "hi"], "exec"),
            ("codex", ["-c", "features.hooks=true", "exec", "hi"], "exec"),
            ("codex", ["app-server", "--disable", "plugins", "--stdio"], "app-server"),
            ("codex", ["app-server", "--listen", "unix:///tmp/s"], "shared-app-server"),
            ("codex", ["app-server", "--listen=unix:///tmp/s"], "shared-app-server"),
            ("codex", ["--version"], "local"),
            ("codex", ["features", "list", "-c", "features.hooks=true"], "local"),
            ("codex", ["execpolicy", "check", "--rules", "r", "rm"], "local"),
            ("codex", ["sandbox", "-c", "sandbox_mode=read-only", "--", "bash"], "local"),
            ("codex", ["login", "status"], "local"),
            ("codex", ["mcp", "list"], "mcp"),
            ("claude-code", ["-p", "hi", "--output-format", "json"], "turn"),
            ("claude-code", ["--version"], "local"),
            ("claude-code", ["auth", "status", "--json"], "local"),
        )
    )

    @unittest.skipIf(WINDOWS, "the fallback leg is named through OH_E2E_OS on unix")
    def test_each_argv_is_recorded_under_its_launch_kind(self) -> None:
        tmp = scratch(self)
        true = tmp / "true-double"
        true.write_text("#!/usr/bin/env bash\nexit 0\n")
        true.chmod(0o755)
        for case in self.CASES:
            run_shim(tmp, [str(true)], case.argv, harness=case.harness, env={"OH_E2E_OS": "Darwin"})
        recorded = [
            KindCase(s["harness"], s["argv"], s["kind"]) for s in starts(lines(tmp / "codex.jsonl"))
        ]
        self.assertEqual(recorded, list(self.CASES))


if __name__ == "__main__":
    unittest.main()
