"""Read a proxy capture directory back as what the model was sent and what it answered.

Anthropic Messages API (Claude Code) and OpenAI Responses API (Codex) requests are
both flattened into one ordered sequence of items — text, image, tool call — so each
image's position, adjacent text and the tool call that produced it read the same way.
"""
from __future__ import annotations

import base64
import hashlib
import io
import json
import re
from pathlib import Path

from PIL import Image


def _load(path: Path):
    try:
        return json.loads(path.read_bytes())
    except (ValueError, OSError):
        return None


def requests(cap: Path) -> list[dict]:
    """Every model call captured, in order: {n, api, body, resp_path}."""
    out = []
    for meta_path in sorted(cap.glob("*.meta.json")):
        n = meta_path.name.split(".")[0]
        meta = _load(meta_path) or {}
        path = meta.get("path", "")
        body = _load(cap / f"{n}.req")
        if not isinstance(body, dict):
            continue
        if path.startswith("/v1/messages") and "count_tokens" not in path and "messages" in body:
            api = "anthropic"
        elif path.startswith("/responses") and "input" in body:
            api = "openai"
        else:
            continue
        status = (cap / f"{n}.status").read_text() if (cap / f"{n}.status").exists() else None
        out.append({"n": n, "api": api, "body": body, "resp": cap / f"{n}.resp", "status": status})
    return out


def _image_from_data(data_b64: str) -> dict:
    raw = base64.b64decode(data_b64)
    info = {"bytes": len(raw), "sha256": hashlib.sha256(raw).hexdigest()}
    try:
        im = Image.open(io.BytesIO(raw))
        info.update(width=im.width, height=im.height, format=im.format)
        info["_thumb"] = _thumb(im)
    except Exception as exc:  # an undecodable image is itself a finding
        info["decode_error"] = str(exc)
    return info


def _thumb(im: Image.Image) -> list[int]:
    return list(im.convert("L").resize((24, 24)).getdata())


def _text(t: str) -> dict:
    return {"kind": "text", "text": t}


def flatten_anthropic(body: dict) -> list[dict]:
    items: list[dict] = []

    def blocks(content, role, msg):
        if isinstance(content, str):
            items.append({**_text(content), "role": role, "msg": msg})
            return
        for b in content or []:
            t = b.get("type")
            if t == "text":
                items.append({**_text(b.get("text", "")), "role": role, "msg": msg})
            elif t == "image":
                src = b.get("source", {})
                img = _image_from_data(src["data"]) if src.get("type") == "base64" else {"url": src.get("url")}
                items.append({"kind": "image", "role": role, "msg": msg, **img})
            elif t == "tool_use":
                items.append({"kind": "tool_call", "role": role, "msg": msg, "name": b.get("name"), "input": b.get("input"), "id": b.get("id")})
            elif t == "tool_result":
                items.append({"kind": "tool_result", "role": role, "msg": msg, "tool_use_id": b.get("tool_use_id")})
                blocks(b.get("content"), role, msg)

    for i, m in enumerate(body.get("messages", [])):
        blocks(m.get("content"), m.get("role"), i)
    return items


def flatten_openai(body: dict) -> list[dict]:
    items: list[dict] = []

    def content(parts, role, msg):
        if isinstance(parts, str):
            items.append({**_text(parts), "role": role, "msg": msg})
            return
        for p in parts or []:
            t = p.get("type")
            if t in ("input_text", "output_text", "text"):
                items.append({**_text(p.get("text", "")), "role": role, "msg": msg})
            elif t == "input_image":
                url = p.get("image_url") or ""
                if url.startswith("data:"):
                    img = _image_from_data(url.split(",", 1)[1])
                else:
                    img = {"url": url[:200]}
                items.append({"kind": "image", "role": role, "msg": msg, "detail": p.get("detail"), **img})

    for i, it in enumerate(body.get("input", [])):
        t = it.get("type")
        if t == "message":
            content(it.get("content"), it.get("role"), i)
        elif t in ("function_call", "custom_tool_call"):
            args = it.get("arguments") or it.get("input")
            items.append({"kind": "tool_call", "role": "assistant", "msg": i, "name": it.get("name"), "input": args, "id": it.get("call_id")})
        elif t in ("function_call_output", "custom_tool_call_output"):
            items.append({"kind": "tool_result", "role": "tool", "msg": i, "tool_use_id": it.get("call_id")})
            content(it.get("output"), "tool", i)
    return items


def flatten(req: dict) -> list[dict]:
    return flatten_anthropic(req["body"]) if req["api"] == "anthropic" else flatten_openai(req["body"])


def sse_events(path: Path) -> list[dict]:
    if not path.exists():
        return []
    raw = path.read_bytes().decode("utf-8", "replace")
    out = []
    for line in raw.splitlines():
        if line.startswith("data:"):
            try:
                out.append(json.loads(line[5:].strip()))
            except ValueError:
                pass
    if not out:
        try:
            out.append(json.loads(raw))
        except ValueError:
            pass
    return out


def answer_and_usage(req: dict) -> tuple[str, dict]:
    """The text a model call answered with, and its usage."""
    events = sse_events(req["resp"])
    text = []
    usage: dict = {}
    if req["api"] == "anthropic":
        for e in events:
            t = e.get("type")
            if t == "message_start":
                usage.update(e.get("message", {}).get("usage", {}))
            elif t == "message_delta":
                usage.update(e.get("usage", {}))
            elif t == "content_block_delta" and e.get("delta", {}).get("type") == "text_delta":
                text.append(e["delta"].get("text", ""))
            elif t == "error":
                text.append(f"[error] {json.dumps(e.get('error'))[:300]}")
            elif "error" in e and isinstance(e.get("error"), dict):
                text.append(f"[error] {json.dumps(e.get('error'))[:300]}")
        u = {
            "input": usage.get("input_tokens", 0),
            "cache_read": usage.get("cache_read_input_tokens", 0),
            "cache_write": usage.get("cache_creation_input_tokens", 0),
            "output": usage.get("output_tokens", 0),
        }
    else:
        done = None
        for e in events:
            t = e.get("type")
            if t == "response.output_text.delta":
                text.append(e.get("delta", ""))
            elif t in ("response.completed", "response.done", "response.failed", "response.incomplete"):
                done = e.get("response", {})
            elif "error" in e and isinstance(e.get("error"), dict):
                text.append(f"[error] {json.dumps(e.get('error'))[:300]}")
        uu = (done or {}).get("usage") or {}
        if done and done.get("error"):
            text.append(f"[error] {json.dumps(done.get('error'))[:300]}")
        u = {
            "input": uu.get("input_tokens", 0),
            "cache_read": (uu.get("input_tokens_details") or {}).get("cached_tokens", 0),
            "cache_write": 0,
            "output": uu.get("output_tokens", 0),
        }
    return "".join(text), u


def safe_snippet(text: str, limit: int = 140) -> str:
    """Adjacent text as recorded: a harness's injected context is named, never copied."""
    s = text.strip()
    if s.startswith("<system-reminder>") or s.startswith("# AGENTS.md") or s.startswith("<environment_context>"):
        return s.split(">", 1)[0][:40] + "> (harness context, not copied)"
    s = re.sub(r"\s+", " ", s)
    return s[:limit] + ("…" if len(s) > limit else "")
