#!/usr/bin/env python3
"""Throwaway spike probe: one real harness turn under a chosen credential.

Runs ONE turn of `claude` or `codex` under strace with the harness's config
directory (CLAUDE_CONFIG_DIR / CODEX_HOME) and TMPDIR routed into one fresh
temporary root, then prints one JSON document with:

  * credential_report  - what the harness itself says about the credential
  * ordering           - when the init event hits stdout versus the first
                         connection to (and first request-sized send on) the
                         model API
  * writes_outside_root - every file/dir the turn's process tree created,
                         wrote, renamed, removed or re-stamped outside the root
  * reads_outside_root_home - files under $HOME outside the root it read
                         (config the routed variables did not catch)

Usage:
  python3 -I explore/auth-writes/probe.py --harness claude --credential api-key
  python3 -I explore/auth-writes/probe.py --harness codex --credential subscription --tool-call

Credential modes:
  subscription  copy the host's login into the routed dir with its refresh
                token stripped (so the probe can never rotate the host login)
  api-key       empty routed dir + ANTHROPIC_API_KEY (claude, read from
                --env-file) or OPENAI_API_KEY (codex, from the environment or
                --openai-key-value for a deliberately invalid key)
  none          empty routed dir, no key
  both          subscription login AND the API key, to see which one wins

Spike code: not part of any gate. Raw strace output stays in --work-dir.
"""

from __future__ import annotations

import argparse
import json
import os
import re
import shutil
import socket
import subprocess
import sys
import tempfile
import time
from pathlib import Path

HOME = Path.home()
WRITE_FLAGS = ("O_WRONLY", "O_RDWR", "O_CREAT", "O_TRUNC", "O_APPEND")
MUTATING = {
    "mkdir", "mkdirat", "rename", "renameat", "renameat2", "unlink", "unlinkat",
    "rmdir", "symlink", "symlinkat", "link", "linkat", "truncate", "chmod",
    "fchmodat", "fchmodat2", "utimensat", "utime", "utimes", "futimesat",
    "chown", "fchownat", "lchown", "setxattr", "lsetxattr",
}
OPENS = {"open", "openat", "openat2", "creat"}
SENDS = {"write", "writev", "sendto", "sendmsg", "sendmmsg", "pwrite64", "pwritev", "pwritev2"}
MODEL_HOSTS = {
    "claude": ["api.anthropic.com"],
    "codex": ["chatgpt.com", "api.openai.com"],
}
OTHER_HOSTS = [
    "statsig.anthropic.com", "claude.ai", "console.anthropic.com",
    "mcp-proxy.anthropic.com", "downloads.claude.ai", "storage.googleapis.com",
    "http-intake.logs.us5.datadoghq.com", "sentry.io", "auth.openai.com",
    "ab.chatgpt.com", "api.github.com",
]
REQUEST_BYTES = 4096  # one send this large is a request body, not a TLS handshake record

LINE_RE = re.compile(r"^(?P<ts>\d+\.\d+) (?P<name>\w+)\((?P<args>.*)\)\s+= (?P<ret>.*)$")
FD_PATH_RE = re.compile(r"^-?\d+<(?P<path>[^>]*)>")
STR_RE = re.compile(r'"((?:[^"\\]|\\.)*)"')
DIRFD_RE = re.compile(r"^(?:AT_FDCWD|\d+)<(?P<dir>[^>]*)>")
TCP_RE = re.compile(r"TCPv?6?:\[(?P<local>[^\]]*?)->(?P<remote>[^\]]*)\]")
INET_RE = re.compile(r'sin6?_port=htons\((?P<port>\d+)\).*?(?:inet_addr\("(?P<v4>[^"]+)"\)|inet_pton\(AF_INET6, "(?P<v6>[^"]+)")')


def unescape(s: str) -> str:
    try:
        return bytes(s, "utf-8").decode("unicode_escape")
    except Exception:  # noqa: BLE001 - best-effort decode of strace escapes
        return s


def resolve(hosts: list[str]) -> dict[str, str]:
    out: dict[str, str] = {}
    for h in hosts:
        try:
            for info in socket.getaddrinfo(h, 443, proto=socket.IPPROTO_TCP):
                out.setdefault(info[4][0], h)
        except OSError:
            pass
    return out


def build_env(args: argparse.Namespace, root: Path) -> dict[str, str]:
    env = {k: os.environ[k] for k in ("PATH", "HOME", "USER", "LOGNAME", "LANG", "SHELL") if k in os.environ}
    env["TERM"] = "dumb"
    env["TMPDIR"] = str(root / "tmp")
    if args.harness == "claude":
        env["CLAUDE_CONFIG_DIR"] = str(root / "config")
        if args.credential in ("api-key", "both"):
            env["ANTHROPIC_API_KEY"] = read_env_file(args.env_file, "ANTHROPIC_API_KEY")
    else:
        env["CODEX_HOME"] = str(root / "config")
        if args.credential in ("api-key", "both"):
            key = args.openai_key_value or os.environ.get("OPENAI_API_KEY") or os.environ.get("CODEX_API_KEY")
            if not key:
                sys.exit("api-key mode for codex needs OPENAI_API_KEY or --openai-key-value")
            if args.codex_store_key:
                # `codex login --with-api-key` writes the key into CODEX_HOME/auth.json
                subprocess.run(["codex", "login", "--with-api-key"], input=key, text=True, capture_output=True,
                               env={**env, "CODEX_HOME": str(root / "config")}, timeout=60, check=True)
            else:
                env[args.openai_key_env] = key
    return env


def read_env_file(path: str, name: str) -> str:
    for line in Path(path).read_text().splitlines():
        if line.startswith(name + "="):
            val = line.split("=", 1)[1].strip().strip('"').strip("'")
            if val:
                return val
    sys.exit(f"{name} not found in {path}")


def seed_subscription(args: argparse.Namespace, cfg: Path) -> dict:
    """Copy the host login with its refresh token blanked; report the shape only."""
    if args.harness == "claude":
        src = json.loads((HOME / ".claude" / ".credentials.json").read_text())
        oauth = dict(src["claudeAiOauth"])
        oauth["refreshToken"] = ""
        (cfg / ".credentials.json").write_text(json.dumps({"claudeAiOauth": oauth}))
        (cfg / ".credentials.json").chmod(0o600)
        return {"seeded": ".credentials.json", "subscriptionType": oauth.get("subscriptionType"),
                "expiresAt": oauth.get("expiresAt"), "refreshToken": "stripped"}
    src = json.loads((HOME / ".codex" / "auth.json").read_text())
    tokens = dict(src.get("tokens") or {})
    tokens["refresh_token"] = ""
    src["tokens"] = tokens
    (cfg / "auth.json").write_text(json.dumps(src))
    (cfg / "auth.json").chmod(0o600)
    return {"seeded": "auth.json", "auth_mode": src.get("auth_mode"), "refresh_token": "stripped"}


def harness_argv(args: argparse.Namespace, work: Path) -> tuple[list[str], str]:
    if args.tool_call:
        prompt = ("Use your shell tool exactly once to run: echo probe > probe.txt && cat probe.txt"
                  " -- then reply with the single word done.")
    else:
        prompt = "Reply with the single word ok. Do not use any tools."
    if args.prompt_pad:
        # incompressible padding: whichever socket grows by this much carries the prompt
        import base64
        pad = base64.b64encode(os.urandom(args.prompt_pad * 3 // 4)).decode()
        prompt += " Ignore this padding block: " + pad
    if args.harness == "claude":
        argv = ["claude", "-p", prompt, "--output-format", "stream-json", "--verbose",
                "--model", args.model or "haiku", "--max-budget-usd", "0.25"]
        argv += ["--permission-mode", "bypassPermissions"] if args.tool_call else ["--tools", ""]
        return argv, prompt
    argv = ["codex", "exec", "--json", "--skip-git-repo-check", "-C", str(work)]
    if args.model:
        argv += ["-m", args.model]
    if args.tool_call:
        argv.append("--dangerously-bypass-approvals-and-sandbox")
    argv.append(prompt)
    return argv, prompt


def parse_strace(trace_dir: Path, root: Path, ipmap: dict[str, str], harness: str) -> dict:
    model_ips = {ip for ip, h in ipmap.items() if h in MODEL_HOSTS[harness]}
    writes: dict[tuple[str, str], dict] = {}
    reads: dict[str, dict] = {}
    connects: list[dict] = []
    sockets: dict[tuple[int, str], dict] = {}
    dns: list[dict] = []
    init_ts = None
    first_stdout_ts = None
    io_uring = 0
    exes: dict[int, str] = {}
    root_s = str(root)

    def outside(p: str) -> bool:
        return bool(p) and p.startswith("/") and not (
            p == root_s or p.startswith(root_s + "/") or p.startswith(("/dev/", "/proc/", "/sys/"))
            or p in ("/dev", "/proc", "/sys"))

    def record(op: str, path: str, pid: int, ts: float) -> None:
        if outside(path):
            writes.setdefault((op, path), {"op": op, "path": path, "pid": pid,
                                           "exe": exes.get(pid), "first_ts": ts})

    # -ff writes one file per thread; merge them into one timeline so a socket
    # written by several threads accumulates its bytes in order
    lines = []
    for f in sorted(trace_dir.glob("trace.*")):
        pid = int(f.suffix[1:])
        for raw in f.read_text(errors="replace").splitlines():
            m = LINE_RE.match(raw)
            if m:
                lines.append((float(m["ts"]), pid, m))
    lines.sort(key=lambda x: x[0])
    for ts, pid, m in lines:
        if True:
            name, a, ret = m["name"], m["args"], m["ret"]
            ok = not ret.startswith("-1") and not ret.startswith("?")
            if name == "execve" and ok:
                s = STR_RE.search(a)
                if s:
                    exes[pid] = s.group(1)
            if name == "io_uring_setup":
                io_uring += 1
            if name in OPENS and ok:
                rp = FD_PATH_RE.match(ret)
                path = rp["path"] if rp else None
                flags = a
                if path and any(fl in flags for fl in WRITE_FLAGS):
                    op = "open(" + "|".join(fl for fl in WRITE_FLAGS if fl in flags) + ")"
                    record(op, path, pid, ts)
                elif path and path.startswith(str(HOME)) and outside(path):
                    # O_PATH resolves a path without reading its content
                    kind = "O_PATH" if "O_PATH" in flags else ("O_DIRECTORY" if "O_DIRECTORY" in flags else "read")
                    reads.setdefault(path, {"path": path, "open": kind, "exe": exes.get(pid), "first_ts": ts})
            elif name in MUTATING and ok:
                strs = [unescape(x) for x in STR_RE.findall(a)]
                dm = DIRFD_RE.match(a)
                base = dm["dir"] if dm else None
                for s in strs[-1:] if name.startswith(("rename", "link", "symlink")) else strs[:1]:
                    p = s if s.startswith("/") or not base else os.path.normpath(os.path.join(base, s))
                    record(name, p, pid, ts)
                if name.startswith("rename") and strs:
                    p = strs[0] if strs[0].startswith("/") or not base else os.path.normpath(os.path.join(base, strs[0]))
                    record(name + "(source)", p, pid, ts)
            elif name == "connect":
                im = INET_RE.search(a)
                if im:
                    ip = im["v4"] or im["v6"]
                    port = int(im["port"])
                    entry = {"ts": ts, "pid": pid, "ip": ip, "port": port, "host": ipmap.get(ip),
                             "model_api": ip in model_ips, "ret": ret.split(" ")[0]}
                    connects.append(entry)
            if name in SENDS:
                fdm = re.match(r"(\d+)<((?:->|[^>])*)>", a)  # a socket's "->" holds a ">"
                if not fdm:
                    continue
                fd, desc = fdm.group(1), fdm.group(2)
                # claude reopens stdout and writes it with pwritev2 on another fd,
                # so the init line is found by content on any pipe write
                if "pipe:" in desc and ok and '{\\"type\\":' in a:
                    first_stdout_ts = first_stdout_ts or ts
                    if init_ts is None and ('\\"subtype\\":\\"init' in a or 'thread.started' in a):
                        init_ts = ts
                if ("UDP" in desc and ":53]" in desc) or "resolve" in desc:
                    dns.append({"ts": ts, "raw": a[:200]})
                # key a TCP socket by its local->remote tuple (-yy decodes it),
                # which is unique per connection where fd numbers are reused
                sk = None
                tm = TCP_RE.search(desc)
                if tm:
                    remote = tm["remote"]
                    ip, _, port = remote.rpartition(":")
                    ip = ip.strip("[]")
                    sk = sockets.setdefault(tm["local"] + "->" + remote, {
                        "ip": ip, "port": int(port or 0), "host": ipmap.get(ip), "model_api": ip in model_ips,
                        "sent": 0, "sent_before_init": 0, "first_send_ts": None, "request_ts": None})
                if sk is not None and ok:
                    try:
                        n = int(ret.split(" ")[0])
                    except ValueError:
                        n = 0
                    sk["first_send_ts"] = sk["first_send_ts"] or ts
                    sk["sent"] += n
                    if init_ts is None:
                        sk["sent_before_init"] += n
                    if sk["request_ts"] is None and n >= REQUEST_BYTES:
                        sk["request_ts"] = ts

    model_connects = sorted((c for c in connects if c["model_api"]), key=lambda c: c["ts"])
    model_socks = sorted((s for s in sockets.values() if s["model_api"] and s["request_ts"]),
                         key=lambda s: s["request_ts"])
    first_connect = model_connects[0] if model_connects else None
    first_request = model_socks[0] if model_socks else None
    any_outbound = sorted((c for c in connects if c["port"] != 53 and not c["ip"].startswith("127.")),
                          key=lambda c: c["ts"])

    def rel(t):
        return None if t is None or init_ts is None else round((t - init_ts) * 1000, 1)

    ordering = {
        "init_event_written_ts": init_ts,
        "first_stdout_write_ts": first_stdout_ts,
        "first_model_api_connect": first_connect and {**first_connect, "ms_after_init": rel(first_connect["ts"])},
        "first_model_api_request_sized_send": first_request and {
            "ts": first_request["request_ts"], "ip": first_request["ip"], "host": first_request["host"],
            "ms_after_init": rel(first_request["request_ts"])},
        "first_outbound_connect_any_host": any_outbound[0] if any_outbound else None,
        "init_before_first_model_connect": None if not (init_ts and first_connect) else init_ts < first_connect["ts"],
        "init_before_first_model_request": None if not (init_ts and first_request) else init_ts < first_request["request_ts"],
        "outbound_connects": [{**c, "ms_after_init": rel(c["ts"])} for c in any_outbound],
        "socket_send_totals": sorted(({"ip": s["ip"], "host": s["host"], "sent": s["sent"],
                                       "sent_before_init": s["sent_before_init"],
                                       "first_send_ms_after_init": rel(s["first_send_ts"]),
                                       "request_ms_after_init": rel(s["request_ts"])}
                                      for s in sockets.values() if s["sent"]), key=lambda s: -s["sent"])[:15],
        "max_bytes_any_socket_sent_before_init": max((s["sent_before_init"] for s in sockets.values()), default=0),
        "model_api_bytes_before_init": sum(s["sent_before_init"] for s in sockets.values() if s["model_api"]),
        "model_api_bytes_after_init": sum(s["sent"] - s["sent_before_init"] for s in sockets.values() if s["model_api"]),
        "dns_sends": len(dns),
    }
    return {
        "ordering": ordering,
        "writes_outside_root": sorted(writes.values(), key=lambda w: w["first_ts"]),
        "reads_outside_root_home": sorted(reads.values(), key=lambda r: r["first_ts"]),
        "io_uring_setup_calls": io_uring,
    }


def claude_initialize(env: dict, cwd: Path) -> dict:
    """Ask claude for its account over the stream-json `initialize` control
    request, sending no user message (so no prompt can leave the machine)."""
    import select
    p = subprocess.Popen(["claude", "-p", "--input-format", "stream-json", "--output-format", "stream-json",
                          "--verbose", "--tools", ""], stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                         stderr=subprocess.PIPE, env=env, cwd=cwd)
    req = {"type": "control_request", "request_id": "probe-init", "request": {"subtype": "initialize"}}
    p.stdin.write((json.dumps(req) + "\n").encode())
    p.stdin.flush()
    started = time.time()
    ready, _, _ = select.select([p.stdout], [], [], 30)
    line = p.stdout.readline() if ready else b""
    elapsed = round((time.time() - started) * 1000)
    p.stdin.close()
    p.communicate(timeout=30)
    try:
        resp = json.loads(line)
    except json.JSONDecodeError:
        return {"raw": line.decode(errors="replace")[:500], "ms": elapsed}
    inner = (resp.get("response") or {}).get("response") or {}
    return {"ms": elapsed, "subtype": (resp.get("response") or {}).get("subtype"),
            "account": inner.get("account"), "full_response": resp}


def credential_report(args, events: list[dict], env: dict, cfg: Path) -> dict:
    authish = re.compile(r"auth|key|account|login|subscription|plan|billing|source|org|credential|token|email|provider", re.I)
    rep: dict = {}
    if args.harness == "claude":
        init = next((e for e in events if e.get("type") == "system" and e.get("subtype") == "init"), None)
        rep["initialize_handshake"] = claude_initialize(env, cfg.parent / "work")
        rep["init_event_present"] = init is not None
        if init:
            rep["init_auth_fields"] = {k: v for k, v in init.items() if authish.search(k)}
            rep["init_keys"] = sorted(init)
        res = next((e for e in events if e.get("type") == "result"), None)
        if res:
            rep["result"] = {k: res.get(k) for k in ("subtype", "is_error", "result", "total_cost_usd",
                                                      "num_turns", "api_error_status", "terminal_reason")}
            rep["result"]["modelUsage_models"] = sorted((res.get("modelUsage") or {}).keys())
        rep["other_auth_mentions"] = [e for e in events if e is not init and e is not res
                                      and authish.search(json.dumps(e)[:4000]) and e.get("type") != "assistant"][:5]
    else:
        rep["event_types"] = [e.get("type") for e in events]
        rep["auth_mentions"] = [e for e in events if authish.search(json.dumps(e))][:8]
        status = subprocess.run(["codex", "login", "status"], env=env, capture_output=True, text=True, timeout=60)
        rep["login_status"] = {"exit": status.returncode, "stdout": status.stdout.strip(), "stderr": status.stderr.strip()[-600:]}
        af = cfg / "auth.json"
        if af.exists():
            d = json.loads(af.read_text())
            rep["auth_file_after_turn"] = {"auth_mode": d.get("auth_mode"),
                                           "OPENAI_API_KEY_set": bool(d.get("OPENAI_API_KEY")),
                                           "tokens_present": sorted(k for k, v in (d.get("tokens") or {}).items() if v)}
        else:
            rep["auth_file_after_turn"] = None
    return rep


def claude_transcript_marks(root: Path, init_ts: float | None) -> dict:
    """Claude's own transcript stamps each model request (`api-request`) and the
    credential route it took (`api-request-route`); time them against init."""
    from datetime import datetime
    marks: dict = {"api_requests_ms_after_init": [], "api_request_routes": []}
    for f in (root / "config" / "projects").glob("*/*.jsonl"):
        for line in f.read_text().splitlines():
            try:
                e = json.loads(line)
            except json.JSONDecodeError:
                continue
            if e.get("type") == "api-request-route":
                marks["api_request_routes"].append({k: e.get(k) for k in ("provider", "credential")})
            if e.get("type") == "api-request" and e.get("timestamp") and init_ts:
                t = datetime.fromisoformat(e["timestamp"].replace("Z", "+00:00")).timestamp()
                marks["api_requests_ms_after_init"].append(round((t - init_ts) * 1000, 1))
    return marks


EMAIL_RE = re.compile(r"[A-Za-z0-9._%+-]+@[A-Za-z0-9.-]+\.[A-Za-z]{2,}")


def redact(text: str, secrets: list[str]) -> str:
    for s in secrets:
        if s:
            text = text.replace(s, "<redacted>")
    return EMAIL_RE.sub("<email>", text)  # the subscription account's email/org name


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--harness", choices=["claude", "codex"], required=True)
    ap.add_argument("--credential", choices=["subscription", "api-key", "none", "both"], required=True)
    ap.add_argument("--tool-call", action="store_true", help="prompt for exactly one shell tool call")
    ap.add_argument("--model")
    ap.add_argument("--env-file", default=str(HOME / "ai-orchestrator" / ".env"))
    ap.add_argument("--openai-key-env", default="OPENAI_API_KEY", choices=["OPENAI_API_KEY", "CODEX_API_KEY"],
                    help="which variable carries the codex key")
    ap.add_argument("--codex-store-key", action="store_true", help="store the key with `codex login --with-api-key`")
    ap.add_argument("--openai-key-value", help="explicit (e.g. deliberately invalid) OpenAI key")
    ap.add_argument("--work-dir", help="where raw strace/stdout land (default: a fresh dir beside the root)")
    ap.add_argument("--capture-dir", help="save the raw stdout events (secrets redacted) here")
    ap.add_argument("--extra-env", action="append", default=[], metavar="K=V",
                    help="extra variable for the harness; {root} expands to the routed root "
                         "(e.g. XDG_CACHE_HOME={root}/cache)")
    ap.add_argument("--prompt-pad", type=int, default=0, metavar="BYTES",
                    help="append this many bytes of random base64 to the prompt (max ~120000: one argv string)")
    ap.add_argument("--label", default="", help="suffix for capture file names")
    ap.add_argument("--timeout", type=int, default=300)
    ap.add_argument("--keep-root", action="store_true")
    args = ap.parse_args()

    root = Path(tempfile.mkdtemp(prefix="oh-sealed-root-")).resolve()
    for d in ("config", "tmp", "work"):
        (root / d).mkdir()
    rawdir = Path(args.work_dir or tempfile.mkdtemp(prefix="oh-probe-raw-", dir=os.environ.get("ONEPIPELINE_NODE_SCRATCH_DIR")))
    rawdir.mkdir(parents=True, exist_ok=True)
    seeded = seed_subscription(args, root / "config") if args.credential in ("subscription", "both") else {"seeded": None}
    env = build_env(args, root)
    env.update(kv.replace("{root}", str(root)).split("=", 1) for kv in args.extra_env)
    secrets = [env.get("ANTHROPIC_API_KEY", ""), env.get("OPENAI_API_KEY", ""), env.get("CODEX_API_KEY", ""),
               args.openai_key_value or ""]
    ipmap = resolve(MODEL_HOSTS[args.harness] + OTHER_HOSTS)
    argv, prompt = harness_argv(args, root / "work")
    trace_prefix = rawdir / "trace"
    strace = ["strace", "-f", "-ff", "-ttt", "-yy", "-s", "160", "-o", str(trace_prefix),
              "-e", "trace=%file,%network,write,writev,pwrite64,pwritev,pwritev2,io_uring_setup,chdir"]
    started = time.time()
    proc = subprocess.run(strace + argv, cwd=root / "work", env=env, capture_output=True, text=True,
                          stdin=subprocess.DEVNULL, timeout=args.timeout)
    duration = time.time() - started
    events = []
    for line in proc.stdout.splitlines():
        try:
            events.append(json.loads(line))
        except json.JSONDecodeError:
            pass
    (rawdir / "stdout.jsonl").write_text(redact(proc.stdout, secrets))
    (rawdir / "stderr.txt").write_text(redact(proc.stderr, secrets))
    parsed = parse_strace(rawdir, root, ipmap, args.harness)
    report = {
        "harness": args.harness,
        "credential": args.credential,
        "tool_call": args.tool_call,
        "argv": [a if a != prompt else "<prompt>" for a in argv],
        "prompt": prompt[:200],
        "prompt_bytes": len(prompt),
        "routed_root": str(root),
        "routed_env": {k: env[k] for k in ("CLAUDE_CONFIG_DIR", "CODEX_HOME", "TMPDIR") if k in env},
        "env_passed": sorted(env),
        "extra_env": args.extra_env,
        "seeded": seeded,
        "exit_code": proc.returncode,
        "duration_s": round(duration, 2),
        "stdout_line_count": len(proc.stdout.splitlines()),
        "stdout_head_nonjson": [line for line in proc.stdout.splitlines() if not line.startswith("{")][:10],
        "stderr_tail": redact(proc.stderr, secrets)[-1500:],
        "credential_report": credential_report(args, events, env, root / "config"),
        **parsed,
        "transcript_marks": claude_transcript_marks(root, parsed["ordering"]["init_event_written_ts"])
        if args.harness == "claude" else None,
        "files_under_root": sorted(str(p.relative_to(root)) for p in root.rglob("*") if p.is_file())[:200],
        "raw_dir": str(rawdir),
    }
    if args.capture_dir:
        cap = Path(args.capture_dir)
        cap.mkdir(parents=True, exist_ok=True)
        stem = f"{args.harness}-{args.credential}{'-tool' if args.tool_call else ''}{'-' + args.label if args.label else ''}"
        (cap / f"{stem}.stdout.jsonl").write_text(redact(proc.stdout, secrets))
        (cap / f"{stem}.report.json").write_text(redact(json.dumps(report, indent=2), secrets) + "\n")
    print(redact(json.dumps(report, indent=2), secrets))
    if not args.keep_root:
        shutil.rmtree(root, ignore_errors=True)
    return 0


if __name__ == "__main__":
    sys.exit(main())
