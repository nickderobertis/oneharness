#!/usr/bin/env python3
"""A scripted `codex` for this project's tests: `--version`, and the shared
app-server (`app-server --listen unix://PATH`) as far as one resumed turn
needs it. Each turn asks the model its home's config names, as Codex does.

CODEX_SCRIPTED, a JSON object, makes it misbehave, once per home:
  hold     {"listen" | "initialize" | "thread/resume": seconds}
  refuse   a method it answers with an error
  reopen   the id `thread/resume` answers with instead of the one asked for
  silent   true: a turn that asks no model
"""

from __future__ import annotations

import base64
import hashlib
import json
import os
import re
import socket
import struct
import sys
import threading
import time
import urllib.request
from dataclasses import dataclass, field
from pathlib import Path
from typing import Any

HOME = Path(os.environ.get("CODEX_HOME", "."))


@dataclass(frozen=True)
class Script:
    """How this Codex misbehaves (the module docstring)."""

    hold: dict[str, float] = field(default_factory=dict)
    refuse: str | None = None
    reopen: str | None = None
    silent: bool = False


SCRIPT = Script(**json.loads(os.environ.get("CODEX_SCRIPTED", "{}")))
THREAD = "00000000-0000-7000-8000-000000000000"


def hold(step: str) -> None:
    """Hold `step` the first time it is reached once the lineage is in place."""
    seconds = SCRIPT.hold.get(step)
    once = HOME / f"held-{step.replace('/', '-')}"
    if seconds is not None and (HOME / "lineage-grown").exists() and not once.exists():
        once.touch()
        time.sleep(seconds)


def ask_model() -> None:
    url = re.search(r'^base_url = "(.+)"$', (HOME / "config.toml").read_text(), re.MULTILINE)
    if url is None:
        raise SystemExit("the home names no model provider")
    request = urllib.request.Request(f"{url[1]}/responses", data=b"{}", method="POST")
    # llmlint: ignore[async_typed_clients_at_boundaries] A test double posting one fixed body to the test's own loopback stand-in and discarding the answer: there is nothing to type or to run meanwhile.
    urllib.request.urlopen(request, timeout=10).read()


class Connection:
    def __init__(self, stream: socket.socket) -> None:
        self.stream = stream
        self.reader = stream.makefile("rb")

    def upgrade(self) -> None:
        key = b""
        while (line := self.reader.readline().strip()) != b"":
            name, _, value = line.partition(b":")
            if name.lower() == b"sec-websocket-key":
                key = value.strip()
        accept = hashlib.sha1(key + b"258EAFA5-E914-47DA-95CA-C5AB0DC85B11").digest()
        self.stream.sendall(
            b"HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n"
            b"Sec-WebSocket-Accept: " + base64.b64encode(accept) + b"\r\n\r\n"
        )

    def receive(self) -> dict[str, Any] | None:
        """The next message; `None` once the client closes."""
        while True:
            head = self.reader.read(2)
            if len(head) < 2 or head[0] & 0x0F == 8:
                return None
            length = head[1] & 0x7F
            if length >= 126:
                wide = length == 127
                length = struct.unpack("!Q" if wide else "!H", self.reader.read(8 if wide else 2))[
                    0
                ]
            mask = self.reader.read(4) if head[1] & 0x80 else b"\0\0\0\0"
            body = bytes(b ^ mask[i % 4] for i, b in enumerate(self.reader.read(length)))
            if head[0] & 0x0F == 1:
                return json.loads(body)

    def send(self, frame: dict[str, Any]) -> None:
        body = json.dumps({"jsonrpc": "2.0", **frame}).encode()
        size = (
            struct.pack("!BBH", 0x81, 126, len(body))
            if len(body) > 125
            else bytes([0x81, len(body)])
        )
        self.stream.sendall(size + body)

    def serve(self) -> None:
        self.upgrade()
        while (request := self.receive()) is not None:
            if "id" in request and "method" in request:
                self.answer(request["id"], request["method"], request.get("params") or {})

    def answer(self, number: int, method: str, params: dict[str, Any]) -> None:
        hold(method)
        if SCRIPT.refuse == method:
            self.send({"id": number, "error": {"code": -32600, "message": f"refused {method}"}})
            return
        if method == "turn/start":
            self.turn(number, params["threadId"])
            return
        results: dict[str, dict[str, Any]] = {
            "initialize": {"userAgent": "oneharness/0.177.4 (scripted)"},
            "thread/start": {"thread": {"id": THREAD}},
            "thread/resume": {"thread": {"id": SCRIPT.reopen or params.get("threadId")}},
            "thread/unsubscribe": {"status": "unsubscribed"},
        }
        self.send({"id": number, "result": results.get(method, {})})

    def turn(self, number: int, thread: str) -> None:
        turn = {"id": f"turn-{number}"}
        named = {"threadId": thread, "turnId": turn["id"]}
        self.send({"id": number, "result": {"turn": turn}})
        self.send({"method": "turn/started", "params": {"threadId": thread, "turn": turn}})
        if not SCRIPT.silent:
            ask_model()
        said = {"type": "agentMessage", "id": "m", "text": "done"}
        self.send({"method": "item/completed", "params": {**named, "item": said}})
        ended = {**turn, "status": "completed"}
        self.send({"method": "turn/completed", "params": {"threadId": thread, "turn": ended}})


def main(argv: list[str]) -> None:
    if argv == ["--version"]:
        print("codex-cli 0.177.4")
        return
    (path,) = (arg[len("unix://") :] for arg in argv if arg.startswith("unix://"))
    hold("listen")
    listener = socket.socket(socket.AF_UNIX)
    listener.bind(path)
    listener.listen()
    while True:
        stream, _ = listener.accept()
        threading.Thread(target=Connection(stream).serve, daemon=True).start()


if __name__ == "__main__":
    main(sys.argv[1:])
