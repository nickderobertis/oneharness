#!/usr/bin/env python3
"""An independent packet observer on the measuring namespace's TAP interface.

    observer.py OUT IFACE[,IFACE...]

The recorder's self-check runs this through `OH_E2E_NET_OBSERVER`, so
scripts/e2e-netmeasure.py starts it inside the launch's network namespace —
where the unprivileged user namespace grants CAP_NET_RAW, with no host root —
before it first reads the interface counters. It opens one AF_PACKET socket
(every protocol, every frame in either direction) with a TPACKET_V3 receive
ring, prints `ready`, and records each frame on the named interfaces until
SIGTERM: its kernel receive timestamp, its direction and its whole length,
Ethernet header and control traffic included. On SIGTERM it drains the ring,
reads the socket's PACKET_STATISTICS and writes OUT:

    {"ready_ns", "stopped_ns", "drops", "packets_seen", "truncated", "frames"}

A frame is "tx" when the namespace sent it (PACKET_OUTGOING) and "rx" otherwise,
the directions the TAP's tx_bytes/rx_bytes counters count. Each frame is written
as {"stamp_ns", "direction", "length"[, "tcp"]}: `tcp` is there only for a TCP
segment over IPv4, the only family the namespace has (`pasta -4`), as
{"source", "destination", "seq", "payload", "syn", "fin"[, "mss"]} — the
"address:port" endpoints as sent, its sequence number, its payload bytes, its
SYN and FIN flags and the MSS option it carries — which is what lets a reader
tell a segment sent again from one sent once.

Why a ring: a plain packet socket queues frames against SO_RCVBUF, which the
kernel caps at twice net.core.rmem_max — about 416 KiB on a stock runner, a
handful of pasta's 64 KiB frames — and an unprivileged namespace cannot raise
it. A reader starved of CPU for a moment by the tests running beside it then
lost frames (15 and 26 on CI), and the drop count, not the counters, decided
the verdict. The ring is mmap'd memory the kernel fills directly, sized here
(RING_BYTES) to hold every frame the self-check moves even if the reader never
ran until SIGTERM, so a drop it reports is a real one.
"""

from __future__ import annotations

import contextlib
import ipaddress
import json
import mmap
import select
import signal
import socket
import struct
import sys
import time
from dataclasses import asdict, dataclass, field
from pathlib import Path
from typing import Literal, Optional

ETH_P_ALL = 0x0003
SOL_PACKET = 263
PACKET_RX_RING = 5
PACKET_STATISTICS = 6
PACKET_VERSION = 10
TPACKET_V3 = 2
PACKET_OUTGOING = 4
TP_STATUS_KERNEL = 0
TP_STATUS_USER = 1
BLOCK_BYTES = 1 << 20
BLOCKS = 64
RING_BYTES = BLOCK_BYTES * BLOCKS
FRAME_BYTES = 1 << 11
# How long the kernel holds a part-filled block before handing it over (ms).
RETIRE_MS = 10
# struct tpacket_block_desc: version, offset_to_priv, then tpacket_hdr_v1's
# block_status, num_pkts, offset_to_first_pkt.
BLOCK_HEADER = struct.Struct("=IIIII")
# struct tpacket3_hdr: tp_next_offset, tp_sec, tp_nsec, tp_snaplen, tp_len,
# tp_status, then the offsets of the link and network headers, tp_mac, tp_net.
PACKET_HEADER = struct.Struct("=IIIIIIHH")
# struct sockaddr_ll, which follows the 48-byte tpacket3_hdr: family,
# protocol, ifindex, hatype, pkttype.
LINK_ADDRESS = struct.Struct("=HHiHB")
LINK_ADDRESS_AT = 48
IPPROTO_TCP = 6
IPV4_HEADER_MIN = 20
# The more-fragments flag and the fragment offset.
IP_FRAGMENT_MASK = 0x3FFF
TCP_HEADER_MIN = 20
MAX_U16 = 2**16 - 1
MAX_U32 = 2**32 - 1
TCP_FIN = 0x01
TCP_SYN = 0x02
TCP_OPTION_MSS = 2


@dataclass(frozen=True)
class Segment:
    """The TCP header of one captured frame."""

    source: str
    destination: str
    seq: int
    payload: int
    syn: bool
    fin: bool
    mss: Optional[int] = None

    @property
    def seq_length(self) -> int:
        """The sequence space it occupies: its payload, plus one each for SYN and FIN."""
        return self.payload + self.syn + self.fin


@dataclass(frozen=True)
class Frame:
    stamp_ns: int
    direction: Literal["rx", "tx"]
    length: int
    tcp: Optional[Segment] = None

    def to_json(self) -> dict[str, object]:
        """The frame as main() writes it, leaving out what it does not carry."""
        out: dict[str, object] = {
            "stamp_ns": self.stamp_ns,
            "direction": self.direction,
            "length": self.length,
        }
        if self.tcp is not None:
            out["tcp"] = {k: v for k, v in asdict(self.tcp).items() if v is not None}
        return out


@dataclass
class Capture:
    ready_ns: int
    stopped_ns: int = 0
    drops: int = 0
    packets_seen: int = 0
    truncated: int = 0
    frames: list[Frame] = field(default_factory=list)


def _count(raw: dict[str, object], key: str, path: Path) -> int:
    value = raw.get(key)
    if not isinstance(value, int) or isinstance(value, bool) or value < 0:
        raise ValueError(
            f"{path}: {key} is {value!r}, not a non-negative integer; rerun observer.py to rewrite it"
        )
    return value


def _wire(raw: dict[str, object], key: str, path: Path, most: int) -> int:
    value = _count(raw, key, path)
    if value > most:
        raise ValueError(
            f"{path}: a segment's {key} is {value}, above the {most} its header field holds; rerun observer.py to rewrite it"
        )
    return value


def _endpoint(raw: dict[str, object], key: str, path: Path) -> str:
    value = raw.get(key)
    if isinstance(value, str):
        address, _, port = value.rpartition(":")
        with contextlib.suppress(ValueError):
            ipaddress.IPv4Address(address)
            if port.isascii() and port.isdigit() and int(port) <= MAX_U16:
                return value
    raise ValueError(
        f"{path}: a segment's {key} is {value!r}, not an IPv4 address:port; rerun observer.py to rewrite it"
    )


def _flag(raw: dict[str, object], key: str, path: Path) -> bool:
    value = raw.get(key)
    if not isinstance(value, bool):
        raise ValueError(
            f"{path}: a segment's {key} is {value!r}, not a boolean; rerun observer.py to rewrite it"
        )
    return value


def _segment(raw: object, path: Path) -> Optional[Segment]:
    if raw is None:
        return None
    if not isinstance(raw, dict):
        raise ValueError(
            f"{path}: a frame's tcp is {raw!r}, not an object; rerun observer.py to rewrite it"
        )
    return Segment(
        _endpoint(raw, "source", path),
        _endpoint(raw, "destination", path),
        _wire(raw, "seq", path, MAX_U32),
        _wire(raw, "payload", path, MAX_U16),
        _flag(raw, "syn", path),
        _flag(raw, "fin", path),
        _wire(raw, "mss", path, MAX_U16) if "mss" in raw else None,
    )


def read_capture(path: Path) -> Capture:
    """The capture main() wrote to `path`, read back into its own types.

    Raises ValueError naming the field when the file is not such a capture.
    """
    raw = json.loads(path.read_text())
    if not isinstance(raw, dict) or not isinstance(raw.get("frames"), list):
        raise ValueError(
            f"{path} is not an observer capture (no frames list); rerun observer.py to rewrite it"
        )
    frames: list[Frame] = []
    for frame in raw["frames"]:
        if not isinstance(frame, dict):
            raise ValueError(
                f"{path}: a frame is {frame!r}, not an object; rerun observer.py to rewrite it"
            )
        direction = frame.get("direction")
        if direction != "rx" and direction != "tx":
            raise ValueError(
                f"{path}: a frame's direction is {direction!r}, not rx or tx; rerun observer.py to rewrite it"
            )
        frames.append(
            Frame(
                _count(frame, "stamp_ns", path),
                direction,
                _count(frame, "length", path),
                _segment(frame.get("tcp"), path),
            )
        )
    return Capture(
        ready_ns=_count(raw, "ready_ns", path),
        stopped_ns=_count(raw, "stopped_ns", path),
        drops=_count(raw, "drops", path),
        packets_seen=_count(raw, "packets_seen", path),
        truncated=_count(raw, "truncated", path),
        frames=frames,
    )


def parse_segment(packet: bytes) -> Optional[Segment]:
    """The TCP header of PACKET (starting at its IP header), or None when it is
    not a whole IPv4 TCP segment: another protocol, a fragment, or lengths that
    contradict each other or run past what was captured."""
    if len(packet) < IPV4_HEADER_MIN or packet[0] >> 4 != 4:
        return None
    header = (packet[0] & 0x0F) * 4
    total, fragment = struct.unpack_from("!H2xH", packet, 2)
    if packet[9] != IPPROTO_TCP or fragment & IP_FRAGMENT_MASK:
        return None
    if header < IPV4_HEADER_MIN or not header + TCP_HEADER_MIN <= total <= len(packet):
        return None
    # `total` ends the packet: a short frame is padded past it.
    tcp = packet[header:total]
    sport, dport, seq, offset, flags = struct.unpack_from("!HHI4xBB", tcp)
    tcp_header = (offset >> 4) * 4
    if not TCP_HEADER_MIN <= tcp_header <= len(tcp):
        return None
    return Segment(
        f"{socket.inet_ntoa(packet[12:16])}:{sport}",
        f"{socket.inet_ntoa(packet[16:20])}:{dport}",
        seq,
        len(tcp) - tcp_header,
        bool(flags & TCP_SYN),
        bool(flags & TCP_FIN),
        _mss(tcp[TCP_HEADER_MIN:tcp_header]),
    )


def _mss(options: bytes) -> Optional[int]:
    at = 0
    while at < len(options):
        kind = options[at]
        if kind == 0:
            return None
        if kind == 1:
            at += 1
            continue
        if at + 1 >= len(options) or options[at + 1] < 2:
            return None
        size = options[at + 1]
        if kind == TCP_OPTION_MSS and size == 4 and at + 4 <= len(options):
            return int.from_bytes(options[at + 2 : at + 4], "big")
        at += size
    return None


def main() -> int:
    if len(sys.argv) != 3 or not [name for name in sys.argv[2].split(",") if name]:
        print(
            "usage: observer.py OUT IFACE[,IFACE...] (e2e-netmeasure.py appends the interfaces)",
            file=sys.stderr,
        )
        return 2
    out, names = sys.argv[1], [name for name in sys.argv[2].split(",") if name]
    indices = {socket.if_nametoindex(name) for name in names}
    # llmlint: ignore[async_typed_clients_at_boundaries] The acceptance criteria's independent observer: a raw AF_PACKET capture summing Ethernet frame lengths on the pasta TAP, not a client of any service. No typed or async API exists for kernel frames, and polling its ring with a short timeout is what lets its capture window stop on SIGTERM without losing frames.
    sock = socket.socket(socket.AF_PACKET, socket.SOCK_RAW, socket.htons(ETH_P_ALL))
    sock.setsockopt(SOL_PACKET, PACKET_VERSION, TPACKET_V3)
    sock.setsockopt(
        SOL_PACKET,
        PACKET_RX_RING,
        struct.pack(
            "=7I",
            BLOCK_BYTES,
            BLOCKS,
            FRAME_BYTES,
            RING_BYTES // FRAME_BYTES,
            RETIRE_MS,
            0,
            0,
        ),
    )
    ring = mmap.mmap(sock.fileno(), RING_BYTES, mmap.MAP_SHARED, mmap.PROT_READ | mmap.PROT_WRITE)
    stopping = False

    def stop(*_: object) -> None:
        nonlocal stopping
        stopping = True

    signal.signal(signal.SIGTERM, stop)
    poller = select.poll()
    poller.register(sock.fileno(), select.POLLIN | select.POLLERR)
    capture = Capture(ready_ns=time.time_ns())
    print("ready", flush=True)
    block = 0

    def drain() -> None:
        nonlocal block
        while True:
            base = block * BLOCK_BYTES
            _, _, status, count, offset = BLOCK_HEADER.unpack_from(ring, base)
            if not status & TP_STATUS_USER:
                return
            at = base + offset
            for _ in range(count):
                step, seconds, nanoseconds, snapped, length, _, mac, net = (
                    PACKET_HEADER.unpack_from(ring, at)
                )
                _, _, index, _, kind = LINK_ADDRESS.unpack_from(ring, at + LINK_ADDRESS_AT)
                if index in indices:
                    if snapped < length:
                        capture.truncated += 1
                    capture.frames.append(
                        Frame(
                            seconds * 1_000_000_000 + nanoseconds,
                            "tx" if kind == PACKET_OUTGOING else "rx",
                            length,
                            parse_segment(ring[at + net : at + mac + snapped]),
                        )
                    )
                at += step
            # Hand the block back to the kernel.
            struct.pack_into("=I", ring, base + 8, TP_STATUS_KERNEL)
            block = (block + 1) % BLOCKS

    while not stopping:
        try:
            poller.poll(50)
        except InterruptedError:
            continue
        drain()
    # A part-filled block reaches the reader only once the kernel retires it.
    time.sleep(RETIRE_MS * 5 / 1000)
    drain()
    capture.stopped_ns = time.time_ns()
    # tpacket_stats_v3's tp_packets, tp_drops: reading them also resets them,
    # once, here.
    capture.packets_seen, capture.drops, _ = struct.unpack(
        "III", sock.getsockopt(SOL_PACKET, PACKET_STATISTICS, 12)
    )
    with open(out, "w") as handle:
        json.dump(
            {
                **{k: v for k, v in asdict(capture).items() if k != "frames"},
                "frames": [frame.to_json() for frame in capture.frames],
            },
            handle,
        )
    return 0


if __name__ == "__main__":
    sys.exit(main())
