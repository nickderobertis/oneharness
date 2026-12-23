"""A capturing reverse proxy: plain HTTP on 127.0.0.1, forwarding to one HTTPS upstream.

Every request and response body is written to the capture directory (auth headers are
never written), so the measurement reads what the model's provider was actually sent.
Websocket upgrades are tunnelled and each client->server text frame is logged.
"""
from __future__ import annotations

import gzip
import http.client
import json
import socket
import ssl
import struct
import sys
import threading
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from urllib.parse import urlsplit

#: Headers the proxy adds to every forwarded request (never written to the capture).
EXTRA_HEADERS: dict[str, str] = {}

SECRET_HEADERS = {"authorization", "x-api-key", "cookie", "chatgpt-account-id", "openai-organization"}


def decode_body(body: bytes, encoding: str | None) -> bytes:
    if not encoding:
        return body
    if encoding == "gzip":
        return gzip.decompress(body)
    if encoding == "zstd":
        import zstandard

        return zstandard.ZstdDecompressor().decompressobj().decompress(body)
    return body


class Capture:
    def __init__(self, root: Path) -> None:
        self.root = root
        root.mkdir(parents=True, exist_ok=True)
        self.lock = threading.Lock()
        self.n = 0

    def next(self) -> int:
        with self.lock:
            self.n += 1
            return self.n

    def write(self, n: int, kind: str, data: bytes) -> None:
        (self.root / f"{n:04d}.{kind}").write_bytes(data)


def make_handler(upstream: str, capture: Capture):
    up = urlsplit(upstream)
    host = up.hostname
    port = up.port or 443
    base_path = up.path.rstrip("/")

    class Handler(BaseHTTPRequestHandler):
        protocol_version = "HTTP/1.1"

        def log_message(self, *args):  # quiet
            pass

        def _forward(self) -> None:
            n = capture.next()
            length = int(self.headers.get("content-length") or 0)
            body = self.rfile.read(length) if length else b""
            headers = {k: v for k, v in self.headers.items() if k.lower() not in {"host", "connection", "proxy-connection", "accept-encoding"}}
            meta = {
                "method": self.command,
                "path": self.path,
                "headers": {k: v for k, v in headers.items() if k.lower() not in SECRET_HEADERS},
                "secret_headers_present": sorted(k for k in headers if k.lower() in SECRET_HEADERS),
            }
            try:
                plain = decode_body(body, self.headers.get("content-encoding"))
            except Exception as exc:  # keep the raw body
                plain = body
                meta["decode_error"] = str(exc)
            capture.write(n, "meta.json", json.dumps(meta, indent=1).encode())
            capture.write(n, "req", plain)
            for k, v in EXTRA_HEADERS.items():
                if not any(h.lower() == k.lower() for h in headers):
                    headers[k] = v
            if self.headers.get("upgrade", "").lower() == "websocket":
                self._tunnel(n, headers)
                return
            conn = http.client.HTTPSConnection(host, port, context=ssl.create_default_context(), timeout=900)
            headers["Host"] = host
            headers["Accept-Encoding"] = "identity"
            conn.request(self.command, base_path + self.path, body=body, headers=headers)
            resp = conn.getresponse()
            self.send_response(resp.status)
            for k, v in resp.getheaders():
                if k.lower() in {"transfer-encoding", "connection", "content-length"}:
                    continue
                self.send_header(k, v)
            self.send_header("Transfer-Encoding", "chunked")
            self.send_header("Connection", "close")
            self.end_headers()
            out = bytearray()
            while True:
                chunk = resp.read1(65536) if hasattr(resp, "read1") else resp.read(65536)
                if not chunk:
                    break
                out += chunk
                self.wfile.write(b"%x\r\n%s\r\n" % (len(chunk), chunk))
                self.wfile.flush()
            self.wfile.write(b"0\r\n\r\n")
            self.wfile.flush()
            capture.write(n, "resp", bytes(out))
            capture.write(n, "status", str(resp.status).encode())
            self.close_connection = True

        def _tunnel(self, n: int, headers: dict) -> None:
            raw = socket.create_connection((host, port))
            tls = ssl.create_default_context().wrap_socket(raw, server_hostname=host)
            lines = [f"{self.command} {base_path + self.path} HTTP/1.1", f"Host: {host}"]
            lines += [f"{k}: {v}" for k, v in headers.items() if k.lower() not in {"upgrade", "sec-websocket-extensions"}]
            lines += ["Connection: Upgrade", "Upgrade: websocket"]
            tls.sendall(("\r\n".join(lines) + "\r\n\r\n").encode())
            client = self.connection
            frames: list = []

            def pump(src, dst, log):
                buf = b""
                try:
                    while True:
                        data = src.recv(65536)
                        if not data:
                            break
                        dst.sendall(data)
                        if log is not None:
                            buf += data
                            buf = parse_frames(buf, log)
                except OSError:
                    pass
                finally:
                    try:
                        dst.shutdown(socket.SHUT_WR)
                    except OSError:
                        pass

            t1 = threading.Thread(target=pump, args=(client, tls, frames))
            t2 = threading.Thread(target=pump, args=(tls, client, None))
            t1.start(); t2.start(); t1.join(); t2.join()
            capture.write(n, "ws.jsonl", b"\n".join(frames))
            self.close_connection = True

        do_GET = do_POST = do_PUT = do_DELETE = do_PATCH = _forward

    return Handler


def parse_frames(buf: bytes, out: list) -> bytes:
    """Parse masked client websocket frames, appending each text payload."""
    partial = getattr(parse_frames, "partial", b"")
    while len(buf) >= 2:
        b1, b2 = buf[0], buf[1]
        opcode = b1 & 0x0F
        masked = b2 & 0x80
        ln = b2 & 0x7F
        i = 2
        if ln == 126:
            if len(buf) < 4:
                break
            ln = struct.unpack(">H", buf[2:4])[0]; i = 4
        elif ln == 127:
            if len(buf) < 10:
                break
            ln = struct.unpack(">Q", buf[2:10])[0]; i = 10
        mask = b""
        if masked:
            if len(buf) < i + 4:
                break
            mask = buf[i:i + 4]; i += 4
        if len(buf) < i + ln:
            break
        payload = buf[i:i + ln]
        if masked:
            payload = bytes(c ^ mask[j % 4] for j, c in enumerate(payload))
        buf = buf[i + ln:]
        if opcode in (0x1, 0x0, 0x2):
            partial += payload
            if b1 & 0x80:
                out.append(partial.replace(b"\n", b" "))
                partial = b""
    parse_frames.partial = partial
    return buf


def serve(upstream: str, capture_dir: Path) -> tuple[ThreadingHTTPServer, int]:
    server = ThreadingHTTPServer(("127.0.0.1", 0), make_handler(upstream, Capture(capture_dir)))
    server.daemon_threads = True
    threading.Thread(target=server.serve_forever, daemon=True).start()
    return server, server.server_address[1]


if __name__ == "__main__":
    if len(sys.argv) > 3:
        EXTRA_HEADERS["ChatGPT-Account-Id"] = sys.argv[3]
    srv, port = serve(sys.argv[1], Path(sys.argv[2]))
    print(port, flush=True)
    threading.Event().wait()
