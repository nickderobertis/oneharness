"""The independent observer the recorder's self-check is judged against.

Its verdict must not depend on how much CPU the observer gets: the self-check
reads `drops == 0` as "the capture can vouch for the counters", so a reader the
tests beside it starve must still see every frame. Driven in an unprivileged
user and network namespace, on loopback, with the observer frozen (SIGSTOP)
for the whole transfer — the worst a loaded runner can do to it. Needs Linux
and unprivileged user namespaces; skips saying why elsewhere, unless
OH_NET_NO_SKIP=1 (CI's Linux leg) makes that a failure.
"""

from __future__ import annotations

import json
import os
import shutil
import signal
import socket
import struct
import subprocess
import sys
import threading
import unittest
from pathlib import Path
from typing import NamedTuple, Optional

from observer import Segment, read_capture
from support import OBSERVER, scratch

PAYLOAD = 8_000_000


def namespace_unavailable() -> str:
    if not sys.platform.startswith("linux"):
        return "the observer captures with AF_PACKET, which only Linux has"
    for tool in ("unshare", "ip"):
        if shutil.which(tool) is None:
            return f"`{tool}` is not on PATH"
    probe = subprocess.run(["unshare", "-Urn", "true"], capture_output=True, text=True)
    if probe.returncode != 0:
        return f"unprivileged user namespaces are unavailable: {probe.stderr.strip()}"
    return ""


def packet(
    options: bytes = b"",
    *,
    version_ihl: int = 0x45,
    total: Optional[int] = None,
    fragment: int = 0,
    protocol: int = 6,
    data_offset: Optional[int] = None,
) -> bytes:
    """An IPv4 SYN carrying 3 bytes, sound except where an argument says otherwise."""
    offset = 5 + len(options) // 4 if data_offset is None else data_offset
    tcp = struct.pack("!HHIIBBHHH", 40000, 443, 2**32 - 1, 0, offset << 4, 0x02, 0, 0, 0)
    body = tcp + options + b"abc"
    return (
        struct.pack(
            "!BBHHHBBH4s4s",
            version_ihl,
            0,
            20 + len(body) if total is None else total,
            0,
            fragment,
            64,
            protocol,
            0,
            socket.inet_aton("192.0.2.1"),
            socket.inet_aton("192.0.2.2"),
        )
        + body
    )


def syn(mss: Optional[int]) -> Segment:
    return Segment("192.0.2.1:40000", "192.0.2.2:443", 2**32 - 1, 3, True, False, mss)


class Forged(NamedTuple):
    """A packet put on the wire, and the segment the observer must record for it."""

    what: str
    packet: bytes
    segment: Optional[Segment]


FORGED = (
    Forged("an MSS after padding options", packet(b"\x01\x01\x04\x02\x02\x04\x05\xdc"), syn(1500)),
    Forged("no options", packet(), syn(None)),
    Forged(
        "options that end before an MSS", packet(b"\x00\x00\x00\x00\x02\x04\x05\xdc"), syn(None)
    ),
    Forged("an option too short to step over", packet(b"\x08\x00\x02\x04"), syn(None)),
    Forged("an option with no length", packet(b"\x01\x01\x01\x08"), syn(None)),
    Forged("an MSS cut off by the header's end", packet(b"\x01\x01\x02\x04"), syn(None)),
    Forged("Ethernet padding past the packet", packet() + bytes(17), syn(None)),
    Forged("another protocol", packet(protocol=17), None),
    Forged("a first fragment", packet(fragment=0x2000), None),
    Forged("a later fragment", packet(fragment=8), None),
    Forged("another IP version", packet(version_ihl=0x65), None),
    Forged("fewer bytes than an IP header", packet()[:19], None),
    Forged("an IP header shorter than its minimum", packet(version_ihl=0x44), None),
    Forged("a length past the captured bytes", packet(total=1000), None),
    Forged("a length short of a TCP header", packet(total=39), None),
    Forged("a TCP header shorter than its minimum", packet(data_offset=4), None),
    Forged("a TCP header past the packet", packet(data_offset=15), None),
)


def observe_loopback(observer: str, out: str) -> subprocess.Popen[bytes]:
    """Inside the namespace: the observer, ready, on a loopback just brought up."""
    subprocess.run(["ip", "link", "set", "lo", "up"], check=True)
    watcher = subprocess.Popen([sys.executable, "-I", observer, out, "lo"], stdout=subprocess.PIPE)
    assert watcher.stdout is not None
    if watcher.stdout.readline().strip() != b"ready":
        sys.exit(f"the observer exited {watcher.wait()} without reporting ready")
    return watcher


def forge(observer: str, out: str) -> None:
    """Inside the namespace: send every FORGED packet on loopback, observed."""
    watcher = observe_loopback(observer, out)
    with socket.socket(socket.AF_PACKET, socket.SOCK_RAW) as wire:
        wire.bind(("lo", 0))
        for forged in FORGED:
            # Addressed to no one, so the kernel's own stack answers none.
            wire.send(b"\x02" + bytes(11) + b"\x08\x00" + forged.packet)
    watcher.terminate()
    watcher.wait()


def drive(observer: str, out: str) -> None:
    """Inside the namespace: start the observer on loopback, freeze it, move
    PAYLOAD bytes over TCP, then thaw and stop it so it writes `out`."""
    watcher = observe_loopback(observer, out)
    os.kill(watcher.pid, signal.SIGSTOP)
    listener = socket.create_server(("127.0.0.1", 0))
    received = 0

    def receive() -> None:
        nonlocal received
        conn, _ = listener.accept()
        with conn:
            while data := conn.recv(1 << 16):
                received += len(data)

    reader = threading.Thread(target=receive)
    reader.start()
    with socket.create_connection(listener.getsockname()) as sender:
        sender.sendall(b"x" * PAYLOAD)
    reader.join()
    listener.close()
    if received != PAYLOAD:
        sys.exit(f"the transfer moved {received} of {PAYLOAD} bytes")
    os.kill(watcher.pid, signal.SIGCONT)
    watcher.terminate()
    watcher.wait()


class Observer(unittest.TestCase):
    def capture(self, mode: str) -> Path:
        """What the observer wrote for this file's MODE run in a fresh namespace."""
        why = namespace_unavailable()
        if why:
            if os.environ.get("OH_NET_NO_SKIP") == "1" and sys.platform.startswith("linux"):
                self.fail(f"the observer cannot be driven here and OH_NET_NO_SKIP=1: {why}")
            self.skipTest(why)
        tmp = scratch(self)
        out = tmp / "capture.json"
        run = subprocess.run(
            ["unshare", "-Urn", sys.executable, __file__, mode, str(OBSERVER), str(out)],
            capture_output=True,
            text=True,
            timeout=120,
        )
        self.assertEqual(run.returncode, 0, run.stderr)
        return out

    def test_a_segment_is_recorded_only_for_a_whole_sound_one(self) -> None:
        captured = read_capture(self.capture("forge"))
        self.assertEqual((captured.drops, captured.truncated), (0, 0))
        sent = [frame.tcp for frame in captured.frames if frame.direction == "tx"]
        self.assertEqual(len(sent), len(FORGED))
        for forged, segment in zip(FORGED, sent):
            with self.subTest(forged.what):
                self.assertEqual(segment, forged.segment)

    def test_a_reader_frozen_for_the_whole_transfer_still_drops_no_frame(self) -> None:
        captured = read_capture(self.capture("drive"))
        self.assertEqual(captured.drops, 0, "a reader that fell behind lost frames")
        self.assertEqual(captured.truncated, 0)
        # Loopback shows every frame twice (sent, then received), headers in.
        seen = sum(frame.length for frame in captured.frames)
        self.assertGreater(seen, 2 * PAYLOAD, "the capture holds less than the transfer")
        self.assertEqual(captured.packets_seen, len(captured.frames))
        # Each frame's TCP header is decoded: the sender's FIN, at the end of
        # whatever data rides with it, sits exactly the payload past its SYN
        # whatever a busy host made it resend, its data segments carry at
        # least the payload, and both SYNs offer an MSS.
        segments = [f.tcp for f in captured.frames if f.direction == "tx" and f.tcp is not None]
        syns = [segment for segment in segments if segment.syn]
        self.assertEqual(len(syns), 2, syns)
        self.assertTrue(all(syn.mss for syn in syns), syns)
        sender = next(
            syn
            for syn in syns
            if not any(s.payload for s in segments if s.source == syn.destination)
        )
        fins = {
            (s.seq + s.payload) % 2**32 for s in segments if s.fin and s.source == sender.source
        }
        self.assertEqual(fins, {(sender.seq + 1 + PAYLOAD) % 2**32})
        self.assertGreaterEqual(
            sum(s.payload for s in segments if s.source == sender.source), PAYLOAD
        )


class ReadCapture(unittest.TestCase):
    """A capture file whose TCP the observer could not have written is refused."""

    def test_a_segment_no_header_could_hold_is_refused_naming_the_field(self) -> None:
        path = scratch(self) / "capture.json"
        sound = {
            "source": "10.0.2.15:40000",
            "destination": "10.0.2.2:65535",
            "seq": 2**32 - 1,
            "payload": 0,
            "syn": True,
            "fin": False,
        }

        def write(tcp: object) -> None:
            frame = {"stamp_ns": 1, "direction": "tx", "length": 54, "tcp": tcp}
            counts = dict.fromkeys(
                ("ready_ns", "stopped_ns", "packets_seen", "drops", "truncated"), 0
            )
            path.write_text(json.dumps({**counts, "frames": [frame]}))

        write(sound)
        (frame,) = read_capture(path).frames
        self.assertEqual(
            frame.tcp, Segment("10.0.2.15:40000", "10.0.2.2:65535", 2**32 - 1, 0, True, False)
        )
        write([])
        with self.assertRaisesRegex(ValueError, "tcp is .*not an object"):
            read_capture(path)
        for key, value in (
            ("source", 7),
            ("source", "10.0.2.15"),
            ("source", "10.0.2.256:1"),
            ("destination", "10.0.2.2:65536"),
            ("destination", "10.0.2.2:x"),
            ("seq", 2**32),
            ("seq", -1),
            ("payload", 2**16),
            ("mss", 2**16),
            ("mss", None),
            ("syn", 1),
            ("fin", None),
        ):
            with self.subTest(key=key, value=value):
                write({**sound, key: value})
                with self.assertRaisesRegex(ValueError, f"{key} is "):
                    read_capture(path)


if __name__ == "__main__":
    {"drive": drive, "forge": forge}[sys.argv[1]](sys.argv[2], sys.argv[3])
