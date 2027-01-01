"""The stand-in for the model, and the real Codex growing a much-compacted thread."""

from __future__ import annotations

import http.server
import json
import subprocess
import threading
from collections.abc import Generator, Mapping
from contextlib import contextmanager
from pathlib import Path
from typing import TYPE_CHECKING, Any, Protocol, TypeVar

from thread_open_record import GENERATIONS, Incomplete, ThreadId

if TYPE_CHECKING:
    from typing_extensions import override
else:
    Method = TypeVar("Method")

    def override(method: Method) -> Method:
        """`typing.override`, which the plain Python this runs on may lack."""
        return method


class Model(Protocol):
    """What the workload asks of whatever answers for the model."""

    messages: int
    """How many messages each answer holds from now on."""
    chars: int
    """How long each of them is."""
    answered: int
    """How many requests it has answered."""

    @property
    def url(self) -> str: ...


class StandIn(http.server.ThreadingHTTPServer):
    """Answers every Responses request with `messages` messages of `chars` characters."""

    daemon_threads = True

    def __init__(self) -> None:
        super().__init__(("127.0.0.1", 0), Answer)
        self.messages = 1
        self.chars = 20
        self.answered = 0

    @property
    def url(self) -> str:
        return f"http://127.0.0.1:{self.server_port}/v1"


class Answer(http.server.BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"
    server: StandIn

    @override
    def log_message(self, format: str, *args: object) -> None:
        """Say nothing: a request log is no part of the workload's output."""

    def do_GET(self) -> None:
        self.send_error(404)

    def do_POST(self) -> None:
        self.rfile.read(int(self.headers.get("content-length", "0")))
        if not self.path.endswith("/responses"):
            self.send_error(404)
            return
        self.server.answered += 1
        name = f"{self.server.answered}"
        events: list[dict[str, Any]] = [
            {"type": "response.created", "response": {"id": f"resp_{name}"}}
        ]
        text = "x" * self.server.chars
        events += [
            {
                "type": "response.output_item.done",
                "output_index": index,
                "item": {
                    "type": "message",
                    "role": "assistant",
                    "id": f"msg_{name}_{index}",
                    "content": [{"type": "output_text", "text": f"{index} {text}"}],
                },
            }
            for index in range(self.server.messages)
        ]
        usage = {"input_tokens": 100, "output_tokens": 10, "total_tokens": 110}
        events.append(
            {"type": "response.completed", "response": {"id": f"resp_{name}", "usage": usage}}
        )
        body = "".join(f"event: {e['type']}\ndata: {json.dumps(e)}\n\n" for e in events).encode()
        self.send_response(200)
        self.send_header("content-type", "text/event-stream")
        self.send_header("content-length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)


@contextmanager
def standing_in() -> Generator[StandIn]:
    server = StandIn()
    thread = threading.Thread(target=server.serve_forever, daemon=True)
    thread.start()
    try:
        yield server
    finally:
        server.shutdown()
        server.server_close()


# llmlint: ignore-block[async_typed_clients_at_boundaries] The lineage is one strictly ordered script, each request needing the answer before it, in a process with nothing else to run: an event loop would add a runtime and no concurrency. What leaves the class is typed (`ThreadId`).
class AppServer:
    """`codex app-server` over its own stdio, one request at a time."""

    def __init__(self, codex: str, home: Path, env: Mapping[str, str]) -> None:
        with (home / "lineage.log").open("ab") as log:
            self.process = subprocess.Popen(
                [codex, "app-server"],
                stdin=subprocess.PIPE,
                stdout=subprocess.PIPE,
                stderr=log,
                cwd=home,
                env=dict(env),
            )
        self.requests = 0
        client = {"name": "codex-thread-open", "title": "codex-thread-open", "version": "0"}
        self._ask("initialize", {"clientInfo": client})
        self._write({"method": "initialized", "params": {}})

    def _write(self, frame: dict[str, Any]) -> None:
        if self.process.stdin is None:
            raise Incomplete("codex app-server has no stdin")
        self.process.stdin.write(json.dumps({"jsonrpc": "2.0", **frame}).encode() + b"\n")
        self.process.stdin.flush()

    def _read(self) -> dict[str, Any]:
        line = self.process.stdout.readline() if self.process.stdout else b""
        if not line:
            raise Incomplete("codex app-server ended while the lineage was written")
        frame = json.loads(line)
        return frame if isinstance(frame, dict) else {}

    def _ask(self, method: str, params: dict[str, Any]) -> dict[str, Any]:
        self.requests += 1
        self._write({"id": self.requests, "method": method, "params": params})
        while True:
            frame = self._read()
            if frame.get("id") == self.requests and "method" not in frame:
                if "result" not in frame:
                    raise Incomplete(f"codex refused {method}: {frame.get('error')}")
                return frame["result"]

    def _await_turn(self) -> None:
        while True:
            frame = self._read()
            if frame.get("method") == "turn/completed":
                status = frame["params"]["turn"]["status"]
                if status != "completed":
                    raise Incomplete(f"a turn of the lineage ended {status}")
                return

    def _open(self, method: str, thread: ThreadId) -> ThreadId:
        """The thread a request without past turns answers with."""
        answer = self._ask(method, {"threadId": thread, "excludeTurns": True})
        opened = (answer.get("thread") or {}).get("id")
        if not isinstance(opened, str) or not opened:
            raise Incomplete(f"codex named no thread in its answer to {method}")
        return ThreadId(opened)

    def resume(self, thread: ThreadId) -> None:
        self._open("thread/resume", thread)

    def turn(self, thread: ThreadId) -> None:
        text = {"type": "text", "text": "go on"}
        self._ask("turn/start", {"threadId": thread, "input": [text]})
        self._await_turn()

    def compacted_fork(self, thread: ThreadId) -> ThreadId:
        """What `oneharness compact` does to a session's thread."""
        fork = self._open("thread/fork", thread)
        self._ask("thread/compact/start", {"threadId": fork})
        self._await_turn()
        return fork

    def close(self) -> None:
        if self.process.stdin:
            self.process.stdin.close()
        try:
            self.process.wait(timeout=30)
        except subprocess.TimeoutExpired:
            self.process.kill()
            self.process.wait()


# llmlint: ignore-end[async_typed_clients_at_boundaries]


def grow(
    codex: str, home: Path, env: Mapping[str, str], model: Model, thread: ThreadId
) -> ThreadId:
    """Give `thread` turns and compact it, over and over, as a long-lived
    session is; answer the last fork, filled to the size the budget states."""
    server = AppServer(codex, home, env)
    try:
        server.resume(thread)
        model.messages, model.chars = 130, 2_000
        for _ in range(GENERATIONS):
            server.turn(thread)
            thread = server.compacted_fork(thread)
        model.messages, model.chars = 100, 24_000
        server.turn(thread)
    finally:
        model.messages, model.chars = 1, 20
        server.close()
    return thread
