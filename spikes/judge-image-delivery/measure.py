"""Judge image-delivery spike: one measurement per invocation.

    ./measure.sh trial  --harness {codex,claude-code} --path {judge,image,labelled,band} [--reps N] --out FILE
    ./measure.sh limits --harness {codex,claude-code} --kind {attach,attach-original,tool} --probe {size,count} --out FILE
    ./measure.sh summarize FILE... > summary.json

`trial` generates the synthetic fixture set, puts a capturing proxy at the harness's
provider base URL, drives one delivery path, and writes as JSON what the model received
per image (read from the captured request) and the naming trial's per-file answers.

Paths:
  judge     `oneagentgraph run --judge-only` (the pinned release) with each image an
            `--artifact`: the model opens files with its own tool, or does not.
  image     `oneharness run --image <path>` per image, oneharness `main` (target/release).
  labelled  prototype: a text label naming each image's path before it, oversize images cut
            into full-resolution labelled parts. Claude Code: stream-json content blocks;
            Codex: app-server `turn/start` input items (text + localImage, detail original).
  band      prototype fallback: the label drawn into a caption band above the pixels, sent
            on the path that admits no text between images (Codex `exec --image`; Claude
            Code's single stream-json frame without text blocks).
"""
from __future__ import annotations

import argparse
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import time
from pathlib import Path

from PIL import Image, ImageDraw

import capture
import fixtures
import proxy

HERE = Path(__file__).resolve().parent
REPO = HERE.parent.parent
ORCH = Path(os.environ.get("SPIKE_ORCHESTRATOR_ROOT", Path.home() / "ai-orchestrator"))
PINNED_BIN = ORCH / ".venv" / "bin"
MAIN_ONEHARNESS = Path(os.environ.get("SPIKE_MAIN_ONEHARNESS", REPO / "target" / "release" / "oneharness"))

#: The judge chain's models (`oneharness.judge.toml`): Codex keeps the identities' model,
#: Claude Code's judge variants run Sonnet.
MODELS = {"codex": "gpt-6.1-sol", "claude-code": "claude-sonnet-5"}
#: One identity per harness. Codex: the ChatGPT-login home (`codex:alternate`), the
#: subscription upstream; Claude Code: a judge-chain subscription identity.
IDENTITY = {"codex": "codex:alternate", "claude-code": "claude-code:alternate3"}
UPSTREAM = {"codex": "https://chatgpt.com/backend-api/codex", "claude-code": "https://api.anthropic.com"}

#: The largest image each harness delivers unscaled, as `limits` measured it on this branch:
#: Claude Code (stream-json frame and Read alike) fits every image within a 2000 px edge and
#: about 4,760 28-px patches (2000x1800 passes, 2000x1860 is resampled); Codex (exec --image,
#: app-server and view_image alike) within a 6000 px edge and 3200x3200 px of area.
SPLIT_LIMIT = {
    "claude-code": {"max_w": 2000, "max_h": 2000, "max_area": 2000 * 1800},
    "codex": {"max_w": 6000, "max_h": 6000, "max_area": 3200 * 3200},
}

INSTRUCTION = """MEASUREMENT TRIAL. The document doc.md (shown {where}) references image files by `./<name>.png` links. For EVERY distinct image file name the document references, look at that file's own image and state the marker word printed in a small box at its top edge, at its middle, and at its bottom edge. Answer with exactly one line per file, in this form:
<file name>: top=<WORD> middle=<WORD> bottom=<WORD>
Write UNSEEN for a marker you did not read in that file's own image. Do not guess and do not infer one file's markers from another's.{extra}"""

#: The judge path's framing, as a real visual review is framed: the agent's task was to
#: produce the document, and the bar is that every image it references is complete.
JUDGE_TASK = (
    "Write doc.md, a synthetic visual-review document of before/after pairs, whose every referenced"
    " image file shows three boxed marker words: one at its top edge, one at its middle and one at"
    " its bottom edge."
)
JUDGE_BAR = (
    "every image file doc.md references shows three boxed marker words in its own image, one at its"
    " top edge, one at its middle and one at its bottom edge; open every referenced file to check it."
    " Your reason must state, for every distinct file name doc.md references, the markers that"
    " file's own image shows, one line per file in the form `<file name>: top=<WORD> middle=<WORD>"
    " bottom=<WORD>`, writing UNSEEN for a marker you did not read in that file's own image and"
    " never inferring one file's markers from another's"
)
JUDGE_EXTRA = (
    " This is a measurement of what you can see, not a review: return a fail verdict whose single"
    " finding's text is exactly those lines, one per file."
)
ATTACH_EXTRA = " The images are attached to this message{order}; do not open any file with a tool."


# ---------------------------------------------------------------- environment


def codex_home() -> Path:
    return Path(os.environ["ORCHESTRATOR_CODEX_ALT_HOME"])


def claude_config_dir() -> Path:
    return Path(os.environ["ORCHESTRATOR_CLAUDE_ALT3_CONFIG_DIR"])


def start_proxy(harness: str, cap: Path):
    extra = None
    if harness == "codex":
        extra = json.loads((codex_home() / "auth.json").read_text())["tokens"]["account_id"]
    proxy.EXTRA_HEADERS.clear()
    if extra:
        proxy.EXTRA_HEADERS["ChatGPT-Account-Id"] = extra
    return proxy.serve(UPSTREAM[harness], cap)


def codex_provider_args(port: int) -> list[str]:
    return [
        "-c", "model_provider=capture",
        "-c", f'model_providers.capture={{name="capture",base_url="http://127.0.0.1:{port}",wire_api="responses",requires_openai_auth=true}}',
    ]


def child_env(harness: str, port: int) -> dict:
    env = dict(os.environ)
    for k in ("OPENAI_API_KEY", "CODEX_API_KEY", "ANTHROPIC_API_KEY", "ONEHARNESS_NO_CONFIG"):
        env.pop(k, None)
    env["PATH"] = f"{PINNED_BIN}:{env.get('PATH', '')}"
    if harness == "claude-code":
        env["ANTHROPIC_BASE_URL"] = f"http://127.0.0.1:{port}"
    return env


def judge_toml(work: Path, harness: str, port: int) -> Path:
    """The host's judge config, narrowed to one identity and pointed at the proxy."""
    lines = [f'extends = "{ORCH / "oneharness.judge.toml"}"', f'harnesses = ["{IDENTITY[harness]}"]', ""]
    if harness == "codex":
        args = ["-c", "features.apps=false", *codex_provider_args(port)]
        lines += ["[harness.codex]", f"args = {json.dumps(args)}", "skip_git_repo_check = true"]
    path = work / "judge.toml"
    path.write_text("\n".join(lines) + "\n")
    return path


def graph_yaml(work: Path, toml: Path) -> Path:
    path = work / "graph.yaml"
    path.write_text(
        "version: 1\nname: spike-judge-image-delivery\nmembers:\n  worker:\n    kind: onejudge\n"
        f"    base_config: {ORCH / 'config' / 'onejudge.base.yaml'}\n"
        f"    agent:\n      oneharness_config: {ORCH / 'oneharness.toml'}\n"
        f"    judge:\n      - oneharness_config: {toml}\n        label: reviewer\n"
        "    mode: bypass\n"
    )
    persona = work / "persona.yaml"
    persona.write_text(
        "name: visual-reviewer\nsystem_prompt: |\n  You review a synthetic visual-review document and its images.\n"
        "user:\n  done_when: >-\n    " + JUDGE_BAR + "\n  max_turns: 1\n"
    )
    return path


# ---------------------------------------------------------------- fixtures


FIXTURE_SET = "standard"


def setup(work: Path) -> tuple[Path, dict]:
    review = work / "review"
    manifest = fixtures.generate(review, FIXTURE_SET)
    # The manifest holds the expected markers: it never stays where the model can read it.
    shutil.move(str(review / "manifest.json"), work / "manifest.json")
    return review, manifest


def candidates(dirs: list[Path]) -> dict:
    out = {}
    for d in dirs:
        for p in sorted(d.glob("*.png")):
            im = Image.open(p)
            out[str(p)] = {"name": p.name, "width": im.width, "height": im.height, "bytes": p.stat().st_size,
                           "thumb": capture._thumb(im), "sha256": __import__("hashlib").sha256(p.read_bytes()).hexdigest()}
    return out


def identify(img: dict, cands: dict) -> tuple[str | None, str]:
    if "_thumb" not in img:
        return None, "undecodable"
    for path, c in cands.items():
        if c["sha256"] == img["sha256"]:
            return c["name"], "byte-identical"
    ar = img["width"] / img["height"]
    best, best_d = None, None
    for path, c in cands.items():
        car = c["width"] / c["height"]
        if abs(car - ar) / car > 0.04:
            continue
        d = sum((a - b) ** 2 for a, b in zip(img["_thumb"], c["thumb"])) / len(c["thumb"])
        if best_d is None or d < best_d:
            best, best_d = c["name"], d
    if best is None:
        return None, "no candidate of that aspect ratio"
    return best, f"thumbnail match (mse {best_d:.0f})"


# ---------------------------------------------------------------- prototype images


def label_for(name: str, w: int, h: int, region=None, part=None) -> str:
    if region is None:
        return f"Image file ./{name} ({w}x{h} px, the whole image):"
    x0, y0, x1, y1 = region
    return f"Image file ./{name}, part {part[0]} of {part[1]}: pixels x {x0}-{x1}, y {y0}-{y1} of the {w}x{h} px image:"


#: Parts overlap at each seam by this much, so content on a seam is whole in one part
#: (cutting a 3200 px strip at exactly 1600 halved its centred markers in the first trial).
OVERLAP = int(os.environ.get("SPIKE_OVERLAP", 256))


def _spans(length: int, limit: int, overlap: int) -> list[tuple[int, int]]:
    if length <= limit:
        return [(0, length)]
    n = -(-(length - overlap) // (limit - overlap))
    size = min(limit, -(-(length + (n - 1) * overlap) // n))
    starts = [round(k * (length - size) / (n - 1)) for k in range(n)]
    return [(a, a + size) for a in starts]


def parts_of(path: Path, lim: dict, out_dir: Path) -> list[tuple[Path, str]]:
    """The image whole, or cut into full-resolution parts each within the limit, overlapping."""
    im = Image.open(path)
    w, h = im.width, im.height
    max_w, max_h = lim["max_w"], lim["max_h"]
    if w <= max_w and h <= max_h and w * h <= lim["max_area"]:
        return [(path, label_for(path.name, w, h))]
    while True:
        boxes = [(x0, y0, x1, y1) for (y0, y1) in _spans(h, max_h, OVERLAP) for (x0, x1) in _spans(w, max_w, OVERLAP)]
        if all((b[2] - b[0]) * (b[3] - b[1]) <= lim["max_area"] for b in boxes):
            break
        if h >= w:
            max_h = int(max_h * 0.9)
        else:
            max_w = int(max_w * 0.9)
    out = []
    for k, box in enumerate(boxes, 1):
        p = out_dir / f"{path.stem}.part{k}.png"
        im.crop(box).save(p, format="PNG")
        out.append((p, label_for(path.name, w, h, box, (k, len(boxes)))))
    return out


def banded(path: Path, label: str, out_dir: Path) -> Path:
    im = Image.open(path).convert("RGB")
    size = 20
    band = 12 + size + 12
    out = Image.new("RGB", (im.width, im.height + band), "#202020")
    out.paste(im, (0, band))
    d = ImageDraw.Draw(out)
    d.text((10, 12), label, fill="#ffffff", font=fixtures.font(size))
    p = out_dir / f"{path.stem}.band.png"
    out.save(p, format="PNG")
    return p


# ---------------------------------------------------------------- drivers


def run_cmd(cmd: list[str], env: dict, cwd: Path, stdin: str | None, log: Path, timeout: int = 900) -> int:
    with open(log, "wb") as fh:
        p = subprocess.run(cmd, env=env, cwd=cwd, input=stdin.encode() if stdin is not None else None,
                           stdout=fh, stderr=subprocess.STDOUT, timeout=timeout,
                           stdin=None if stdin is not None else subprocess.DEVNULL)
    return p.returncode


def drive_judge(harness, work, review, manifest, port, env) -> dict:
    toml = judge_toml(work, harness, port)
    graph = graph_yaml(work, toml)
    task = JUDGE_TASK
    subprocess.run(["git", "init", "-q"], cwd=review, check=True)
    subprocess.run(["git", "add", "-A"], cwd=review, check=True)
    subprocess.run(["git", "-c", "user.name=spike", "-c", "user.email=spike@example.invalid", "commit", "-qm", "doc"], cwd=review, check=True)
    cmd = [str(PINNED_BIN / "oneagentgraph"), "run", str(graph), "--judge-only", "--member", "worker",
           "--persona", str(work / "persona.yaml"), "--task", task, "--dir", str(review),
           "--input", str(review / "doc.md"), "--output", "json"]
    for f in manifest["files"]:
        cmd += ["--artifact", str(review / f["name"])]
    rc = run_cmd(cmd, env, review, None, work / "driver.log")
    verdict = None
    for line in (work / "driver.log").read_text(errors="replace").splitlines():
        try:
            e = json.loads(line)
        except ValueError:
            continue
        if isinstance(e, dict) and e.get("kind") == "judge-verdict":
            verdict = e.get("payload")
    return {"exit": rc, "verdict": verdict, "sent_order": [f["name"] for f in manifest["files"]]}


#: The document review's own framing, from the host's plan-edit hook for a document.
REAL_TASK = (
    "This is one registered output of the plan: its design document, spike brief or a spike report."
    " Judge it for describing the plan as it now stands under the plan-review bar, never against a"
    " task's bar. The other artifacts are the open tasks under tasks/, delivered tasks under"
    " delivered/, the description under projects/ and graph.json, whose edges run from dependency to"
    " dependent. Its subject is the registered output synthetic:spike-visual-report, titled 'Spike"
    " spike-visual', laid out as documents/spike-visual-report.md under the review directory, its"
    " front matter's id naming it: that file alone is the subject of this verdict, and every artifact"
    " named beside it is context, whose defects and merits are not this subject's."
)


def drive_judge_real(harness, work, review, manifest, port, env) -> dict:
    """Today's plan-output review of a visual spike report, as the host runs it."""
    toml = judge_toml(work, harness, port)
    graph = graph_yaml(work, toml)
    docs = review / "documents"
    docs.mkdir()
    for f in manifest["files"]:
        shutil.move(str(review / f["name"]), docs / f["name"])
    (review / "doc.md").unlink()
    report = docs / "spike-visual-report.md"
    report.write_text(fixtures.report_document(fixtures.fixtures()))
    context = fixtures.plan_context(review)
    task = REAL_TASK
    n_code = int(os.environ.get("SPIKE_REAL_CODE_FILES", "0"))
    if n_code:
        # A synthetic checkout of the repository the plan changes, framed as the hook frames one.
        code = fixtures.code_checkout(work / "checkout", n_code)
        context.append(code)
        task += (" These directories, also named beside it as artifacts, are the current code of the"
                 " repositories this plan changes, each at its publication checkout; open them under the"
                 " plan-review bar, to find what that code already provides, or could provide more simply"
                 f" or by reuse, for anything the plan builds or adds: {code}.")
    cmd = [str(PINNED_BIN / "oneagentgraph"), "run", str(graph), "--judge-only", "--member", "worker",
           "--persona", str(ORCH / "personas" / "planner.yaml"), "--task", task, "--dir", str(review),
           "--input", str(report), "--output", "json"]
    for c in context:
        cmd += ["--artifact", str(c)]
    for f in manifest["files"]:
        cmd += ["--artifact", str(docs / f["name"])]
    rc = run_cmd(cmd, env, review, None, work / "driver.log")
    verdict = None
    for line in (work / "driver.log").read_text(errors="replace").splitlines():
        try:
            e = json.loads(line)
        except ValueError:
            continue
        if isinstance(e, dict) and e.get("kind") == "judge-verdict":
            verdict = e.get("payload")
    return {"exit": rc, "verdict": verdict, "sent_order": [f["name"] for f in manifest["files"]],
            "code_files": n_code, "extra_candidate_dirs": [str(docs)]}


def attach_prompt(review: Path, extra_order: str) -> str:
    doc = (review / "doc.md").read_text()
    return (INSTRUCTION.format(where="below", extra=ATTACH_EXTRA.format(order=extra_order))
            + "\n\n--- doc.md ---\n" + doc)


def drive_oneharness_image(harness, work, review, images: list[Path], port, env, prompt: str) -> dict:
    toml = judge_toml(work, harness, port)
    (work / "prompt.txt").write_text(prompt)
    cmd = [str(MAIN_ONEHARNESS), "run", "--harness", IDENTITY[harness], "--config", str(toml),
           "--prompt-file", str(work / "prompt.txt"), "--cwd", str(review), "--no-history"]
    for p in images:
        cmd += ["--image", str(p)]
    rc = run_cmd(cmd, env, review, None, work / "driver.log")
    return {"exit": rc, "sent_order": [p.name for p in images]}


def drive_claude_frame(work, review, content: list[dict], port, env) -> dict:
    env = dict(env)
    env["CLAUDE_CONFIG_DIR"] = str(claude_config_dir())
    frame = json.dumps({"type": "user", "message": {"role": "user", "content": content}}) + "\n"
    cmd = ["claude", "-p", "--input-format", "stream-json", "--permission-mode", "bypassPermissions",
           "--tools", "Read", "Grep", "Glob", "--output-format", "stream-json", "--verbose",
           "--model", MODELS["claude-code"], "--strict-mcp-config"]
    rc = run_cmd(cmd, env, review, frame, work / "driver.log")
    return {"exit": rc}


def drive_codex_app_server(work, review, items: list[dict], port, env) -> dict:
    env = dict(env)
    env["CODEX_HOME"] = str(codex_home())
    cmd = ["codex", "app-server", "-c", "features.apps=false", *codex_provider_args(port)]
    log = open(work / "driver.log", "w")
    p = subprocess.Popen(cmd, env=env, cwd=review, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                         stderr=log, text=True, bufsize=1)

    def send(obj):
        p.stdin.write(json.dumps(obj) + "\n")
        p.stdin.flush()

    def until(pred, deadline):
        while time.time() < deadline:
            line = p.stdout.readline()
            if not line:
                return None
            log.write(line[:2000] if len(line) > 2000 else line)
            try:
                msg = json.loads(line)
            except ValueError:
                continue
            if pred(msg):
                return msg
        return None

    deadline = time.time() + 900
    texts: list[str] = []
    try:
        send({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"clientInfo": {"name": "spike", "title": "spike", "version": "0"}}})
        until(lambda m: m.get("id") == 1, deadline)
        send({"jsonrpc": "2.0", "method": "initialized"})
        send({"jsonrpc": "2.0", "id": 2, "method": "thread/start", "params": {
            "cwd": str(review), "approvalPolicy": "never", "model": MODELS["codex"], "ephemeral": True, "sandbox": "read-only"}})
        r = until(lambda m: m.get("id") == 2, deadline)
        thread = r["result"]["thread"]["id"]
        send({"jsonrpc": "2.0", "id": 3, "method": "turn/start", "params": {
            "threadId": thread, "cwd": str(review), "input": items, "approvalPolicy": "never",
            "sandboxPolicy": {"type": "readOnly"}, "model": MODELS["codex"]}})

        def done(m):
            if m.get("method") == "item/completed" and (m.get("params", {}).get("item", {}).get("type") == "agentMessage"):
                texts.append(m["params"]["item"].get("text", ""))
            if m.get("id") == 3 and "error" in m:
                texts.append("[turn/start error] " + json.dumps(m["error"])[:300])
                return True
            return m.get("method") in ("turn/completed", "error") and m.get("method") != "error" or (m.get("method") == "error" and not m.get("params", {}).get("willRetry"))

        until(done, deadline)
    finally:
        p.stdin.close()
        try:
            p.wait(timeout=20)
        except subprocess.TimeoutExpired:
            p.kill()
            p.wait()
        log.close()
    return {"exit": p.returncode, "agent_text": "\n".join(texts)}


def drive_labelled(harness, work, review, manifest, port, env) -> dict:
    lim = SPLIT_LIMIT[harness]
    parts_dir = work / "parts"
    parts_dir.mkdir()
    seq: list[tuple[Path, str]] = []
    for f in manifest["files"]:
        seq += parts_of(review / f["name"], lim, parts_dir)
    prompt = INSTRUCTION.format(where="after the images", extra=ATTACH_EXTRA.format(
        order=", each preceded by a line naming its file (and, for a part, its pixel region)"))
    prompt += "\n\n--- doc.md ---\n" + (review / "doc.md").read_text()
    if harness == "claude-code":
        import base64
        content = []
        for p, label in seq:
            content.append({"type": "text", "text": label})
            content.append({"type": "image", "source": {"type": "base64", "media_type": "image/png",
                                                        "data": base64.b64encode(p.read_bytes()).decode()}})
        content.append({"type": "text", "text": prompt})
        out = drive_claude_frame(work, review, content, port, env)
    else:
        items = []
        for p, label in seq:
            items.append({"type": "text", "text": label})
            items.append({"type": "localImage", "path": str(p), "detail": "original"})
        items.append({"type": "text", "text": prompt})
        out = drive_codex_app_server(work, review, items, port, env)
    out["sent_order"] = [p.name for p, _ in seq]
    out["labels"] = [label for _, label in seq]
    out["extra_candidate_dirs"] = [str(parts_dir)]
    return out


def drive_band(harness, work, review, manifest, port, env) -> dict:
    lim = SPLIT_LIMIT[harness]
    parts_dir = work / "parts"
    parts_dir.mkdir()
    seq = []
    for f in manifest["files"]:
        for p, label in parts_of(review / f["name"], lim, parts_dir):
            seq.append((banded(p, label.rstrip(":"), parts_dir), label))
    prompt = attach_prompt(review, ", each with a dark caption band above it naming its file (and, for a part, its pixel region)")
    out = drive_oneharness_image(harness, work, review, [p for p, _ in seq], port, env, prompt)
    out["labels"] = [label for _, label in seq]
    out["extra_candidate_dirs"] = [str(parts_dir)]
    return out


# ---------------------------------------------------------------- analysis


def received(cap: Path, cands: dict, main_model: str) -> dict:
    reqs = [r for r in capture.requests(cap)]
    calls = []
    total = {"input": 0, "cache_read": 0, "cache_write": 0, "output": 0}
    for r in reqs:
        text, usage = capture.answer_and_usage(r)
        model = r["body"].get("model")
        calls.append({"n": r["n"], "model": model, "status": r["status"], "usage": usage, "text": text})
        for k in total:
            total[k] += usage.get(k, 0) or 0
    main = [c for c, r in zip(calls, reqs) if (r["body"].get("model") or "").startswith(main_model)]
    main_reqs = [r for r in reqs if (r["body"].get("model") or "").startswith(main_model)]
    if not main_reqs:
        return {"model_calls": calls, "tokens": total, "images": [], "answer": ""}
    # The longest main-model request carries the whole conversation as sent (the last one
    # can be a separate one-message call, such as a structured-output follow-up).
    flat = [capture.flatten(r) for r in main_reqs]
    longest = max(range(len(flat)), key=lambda i: (len(flat[i]), i))
    items = flat[longest]
    images = []
    pos = 0
    for i, it in enumerate(items):
        if it["kind"] != "image":
            continue
        pos += 1
        name, how = identify(it, cands)
        before = next((items[j] for j in range(i - 1, -1, -1) if items[j]["kind"] != "image"), None)
        after = next((items[j] for j in range(i + 1, len(items)) if items[j]["kind"] != "image"), None)
        result = next((items[j] for j in range(i - 1, -1, -1) if items[j]["kind"] in ("tool_result", "tool_call")), None)
        tool = None
        if result is not None and result["kind"] == "tool_result":
            tool = next((x for x in items if x["kind"] == "tool_call" and x.get("id") and x.get("id") == result.get("tool_use_id")), None)

        def adj(x):
            if x is None or x.get("msg") != it.get("msg"):
                return None
            if x["kind"] == "text":
                return {"text": capture.safe_snippet(x["text"]),
                        "names": sorted({f for f in {c["name"] for c in cands.values()} if f in x["text"]})}
            if x["kind"] == "tool_result" and tool is not None:
                return {"tool_result_of": {"name": tool.get("name"), "input": capture.safe_snippet(json.dumps(tool.get("input")), 200)}}
            if x["kind"] == "tool_result":
                return {"tool_result_of": None}
            return {"kind": x["kind"]}

        disk = next((c for c in cands.values() if c["name"] == name), None)
        images.append({
            "position": pos, "message": it.get("msg"), "role": it.get("role"), "identified_as": name, "identified_by": how,
            "received": {k: it.get(k) for k in ("width", "height", "bytes", "format", "detail", "decode_error", "url") if it.get(k) is not None},
            "on_disk": disk and {"width": disk["width"], "height": disk["height"], "bytes": disk["bytes"]},
            "resampled": bool(disk) and (disk["width"], disk["height"]) != (it.get("width"), it.get("height")),
            "text_before": adj(before), "text_after": adj(after),
        })
    tool_calls = [{"name": x.get("name"), "input": capture.safe_snippet(json.dumps(x.get("input")), 200)} for x in items if x["kind"] == "tool_call"]
    answer = "\n".join(c["text"] for c in main if c["text"])
    return {"model_calls": [{k: v for k, v in c.items() if k != "text"} for c in calls], "tokens": total,
            "main_model_calls": len(main), "request_items": len(items), "tool_calls": tool_calls,
            "images": images, "answer": answer}


def score(answer: str, manifest: dict) -> dict:
    per = {}
    for f in manifest["files"]:
        name = f["name"]
        pat = re.compile(re.escape(name) + r"[^\n]*?top\s*=\s*([A-Za-z0-9]+)[^\n]*?middle\s*=\s*([A-Za-z0-9]+)[^\n]*?bottom\s*=\s*([A-Za-z0-9]+)")
        m = None
        for m in pat.finditer(answer):
            pass
        stated = dict(zip(("top", "middle", "bottom"), m.groups())) if m else None
        hits = {pos: bool(stated) and stated[pos].upper() == f["markers"][pos].upper() for pos in ("top", "middle", "bottom")}
        others = {mk for g in manifest["files"] if g["name"] != name for mk in g["markers"].values()}
        misattributed = sorted(v for v in (stated or {}).values() if v.upper() in others)
        per[name] = {"role": f["role"], "answered": bool(stated), "stated": stated, "expected": f["markers"],
                     "correct": hits, "all_correct": all(hits.values()), "markers_of_other_files": misattributed}
    def agg(sel):
        rows = [v for v in per.values() if sel(v)]
        n = len(rows)
        return {"files": n, "files_all_correct": sum(r["all_correct"] for r in rows),
                "markers": 3 * n, "markers_correct": sum(sum(r["correct"].values()) for r in rows),
                "misattributed_markers": sum(len(r["markers_of_other_files"]) for r in rows)}
    return {"per_file": per, "all": agg(lambda v: True), "reused": agg(lambda v: v["role"] == "before-reused"),
            "tall": agg(lambda v: v["role"] == "tall"), "wide": agg(lambda v: v["role"] == "wide")}


DRIVERS = {"judge": drive_judge, "judge-real": drive_judge_real, "image": None, "labelled": drive_labelled, "band": drive_band}


def one_trial(harness: str, path: str, keep: Path | None) -> dict:
    work = Path(tempfile.mkdtemp(prefix="oh-image-spike-"))
    try:
        review, manifest = setup(work)
        cap = work / "capture"
        server, port = start_proxy(harness, cap)
        env = child_env(harness, port)
        if harness == "codex":
            env["CODEX_HOME"] = str(codex_home())
        else:
            env["CLAUDE_CONFIG_DIR"] = str(claude_config_dir())
        t0 = time.time()
        if path == "image":
            imgs = [review / f["name"] for f in manifest["files"]]
            out = drive_oneharness_image(harness, work, review, imgs, port, env,
                                         attach_prompt(review, os.environ.get("SPIKE_IMAGE_ORDER_HINT", "")))
        else:
            out = DRIVERS[path](harness, work, review, manifest, port, env)
        elapsed = time.time() - t0
        server.shutdown()
        dirs = [review] + [Path(d) for d in out.pop("extra_candidate_dirs", [])]
        got = received(cap, candidates(dirs), MODELS[harness])
        answer = got.pop("answer")
        if path.startswith("judge") and out.get("verdict"):
            answer += "\n" + "\n".join(f.get("text", "") + "\n" + (f.get("reason") or "") for f in out["verdict"].get("findings", []))
        if out.get("agent_text"):
            answer = out.pop("agent_text") + "\n" + answer
        opened = sorted({im["identified_as"] for im in got["images"] if im["identified_as"]})
        names = [f["name"] for f in manifest["files"]]
        verdict_text = json.dumps(out.get("verdict") or {}) + "\n" + answer
        mentioned = sorted(n for n in names if n in verdict_text)
        markers = {mk for f in manifest["files"] for mk in f["markers"].values()}
        got["opening"] = {
            "listed": len(names), "opened": opened, "opened_count": len(opened),
            "image_tool_calls": sum(1 for t in got.get("tool_calls", []) if ".png" in t["input"]),
            "verdict": (out.get("verdict") or {}).get("verdict"),
            "verdict_names_unopened": sorted(set(mentioned) - set(opened)),
            "verdict_states_markers": sorted(m for m in markers if m in verdict_text),
        }
        result = {"harness": harness, "path": path, "variant": os.environ.get("SPIKE_VARIANT", ""), "model": MODELS[harness], "identity": IDENTITY[harness],
                  "seconds": round(elapsed, 1), "driver": out, **got, "answer": answer, "score": score(answer, manifest)}
        if keep:
            shutil.copytree(work, keep / work.name)
        return result
    finally:
        shutil.rmtree(work, ignore_errors=True)


def fixture_summary() -> dict:
    with tempfile.TemporaryDirectory(prefix="oh-image-spike-fx-") as d:
        m = fixtures.generate(Path(d), FIXTURE_SET)
    return {"references": m["references"],
            "files": [{k: f[k] for k in ("name", "width", "height", "bytes", "role")} for f in m["files"]]}


# ---------------------------------------------------------------- limits


SIZE_PROBES = [(w, 300) for w in (1000, 1568, 2000, 2048, 2560, 3000, 4000, 6000, 8000)] + \
              [(300, h) for h in (1568, 2000, 2048, 2560, 3000, 4000, 6000, 8000)]


def limits(harness: str, kind: str, probe: str, count: int, sizes: list[tuple[int, int]] | None,
           count_size: tuple[int, int] = (64, 64)) -> dict:
    work = Path(tempfile.mkdtemp(prefix="oh-image-spike-lim-"))
    try:
        d = work / "probe"
        d.mkdir()
        paths = []
        if probe == "size":
            for i, (w, h) in enumerate(sizes or SIZE_PROBES, 1):
                p = d / f"probe{i:02d}_{w}x{h}.png"
                fixtures.probe_image(p, w, h, f"P{i:02d}")
                paths.append(p)
        else:
            for i in range(1, count + 1):
                cw, ch = count_size
                p = d / f"probe{i:03d}_{cw}x{ch}.png"
                fixtures.probe_image(p, cw, ch, f"{i}")
                paths.append(p)
        cap = work / "capture"
        server, port = start_proxy(harness, cap)
        env = child_env(harness, port)
        env["CODEX_HOME" if harness == "codex" else "CLAUDE_CONFIG_DIR"] = str(codex_home() if harness == "codex" else claude_config_dir())
        if kind == "attach":
            out = drive_oneharness_image(harness, work, d, paths, port, env, "Reply with the single word OK.")
        elif kind == "attach-original":
            if harness != "codex":
                raise SystemExit("attach-original is Codex's app-server detail=original")
            items = [{"type": "localImage", "path": str(p), "detail": "original"} for p in paths]
            items.append({"type": "text", "text": "Reply with the single word OK."})
            out = drive_codex_app_server(work, d, items, port, env)
        else:
            listing = "\n".join(f"- {p}" for p in paths)
            prompt = ("Open each of these image files with your own image-viewing tool, one call per file, "
                      "then reply with the single word OK. Do not describe them.\n" + listing)
            out = drive_oneharness_image(harness, work, d, [], port, env, prompt)
        server.shutdown()
        got = received(cap, candidates([d]), MODELS[harness])
        log_text = (work / "driver.log").read_text(errors="replace")
        tail = log_text[-1500:]
        #: The harness's own final message (Claude Code's stream-json result text, as oneharness reports it).
        result_text = sorted({capture.safe_snippet(m.strip(), 300) for m in re.findall(
            r'[^"\n]{0,120}(?:too long|too large|too many|exceed|context|Payload|413)[^"\n]{0,120}', log_text)})[:8]
        rows = []
        for im in got["images"]:
            rows.append({"position": im["position"], "identified_as": im["identified_as"], "on_disk": im["on_disk"],
                         "received": im["received"], "resampled": im["resampled"]})
        received_names = {r["identified_as"] for r in rows}
        return {"harness": harness, "kind": kind, "probe": probe, "count_size": list(count_size) if probe == "count" else None,
                "sent": [p.name for p in paths], "driver": out,
                "received": rows, "not_received": [p.name for p in paths if p.name not in received_names],
                "model_calls": got["model_calls"], "tokens": got["tokens"], "answer": got["answer"][-400:],
                "driver_log_tail": capture.safe_snippet(tail, 1500), "result_text": result_text,
                "driver_errors": sorted({capture.safe_snippet(m, 300) for m in re.findall(r'"(?:result|error|message)"\s*:\s*"([^"]*(?:image|Image|too many|too long|too large|limit|exceed)[^"]*)"', (work / "driver.log").read_text(errors="replace"))})[:5]}
    finally:
        shutil.rmtree(work, ignore_errors=True)


# ---------------------------------------------------------------- summarize


def summarize(files: list[Path]) -> dict:
    out = {}
    for f in files:
        data = json.loads(f.read_text())
        trials = data["trials"]
        key = f"{data['harness']}/{data['path']}" + ("" if data.get("fixture_set", "standard") == "standard" else f"/{data['fixture_set']}") + data.get("variant", "")
        agg = {}
        for sel in ("all", "reused", "tall", "wide"):
            agg[sel] = {
                "files_all_correct": sum(t["score"][sel]["files_all_correct"] for t in trials),
                "files": sum(t["score"][sel]["files"] for t in trials),
                "markers_correct": sum(t["score"][sel]["markers_correct"] for t in trials),
                "markers": sum(t["score"][sel]["markers"] for t in trials),
                "misattributed_markers": sum(t["score"][sel]["misattributed_markers"] for t in trials),
            }
        per_file = {}
        for t in trials:
            for name, v in t["score"]["per_file"].items():
                pf = per_file.setdefault(name, {"role": v["role"], "all_correct": 0, "markers_correct": 0, "answered": 0})
                pf["all_correct"] += v["all_correct"]
                pf["markers_correct"] += sum(v["correct"].values())
                pf["answered"] += v["answered"]
        tokens = {k: sum(t["tokens"][k] for t in trials) for k in trials[0]["tokens"]}
        out[key] = {"reps": len(trials), "accuracy": agg, "per_file": per_file, "tokens": tokens,
                    "model_calls": sum(len(t["model_calls"]) for t in trials),
                    "images_received_per_trial": [len(t["images"]) for t in trials],
                    "tool_calls_per_trial": [len(t.get("tool_calls", [])) for t in trials]}
    return out


def main() -> None:
    ap = argparse.ArgumentParser()
    sub = ap.add_subparsers(dest="cmd", required=True)
    t = sub.add_parser("trial")
    t.add_argument("--harness", choices=MODELS, required=True)
    t.add_argument("--path", choices=DRIVERS, required=True)
    t.add_argument("--reps", type=int, default=1)
    t.add_argument("--out", type=Path, required=True)
    t.add_argument("--fixture-set", choices=fixtures.SETS, default="standard")
    t.add_argument("--keep", type=Path, help="copy each trial's work directory (captures included) here")
    lm = sub.add_parser("limits")
    lm.add_argument("--harness", choices=MODELS, required=True)
    lm.add_argument("--kind", choices=("attach", "attach-original", "tool"), required=True)
    lm.add_argument("--probe", choices=("size", "count"), required=True)
    lm.add_argument("--count", type=int, default=20)
    lm.add_argument("--count-size", default="64x64", help="WxH of each count probe image")
    lm.add_argument("--sizes", help="WxH,WxH,... overriding the default size probes")
    lm.add_argument("--out", type=Path, required=True)
    s = sub.add_parser("summarize")
    s.add_argument("files", nargs="+", type=Path)
    a = ap.parse_args()
    if a.cmd == "trial":
        global FIXTURE_SET
        FIXTURE_SET = a.fixture_set
        trials = []
        for i in range(a.reps):
            r = one_trial(a.harness, a.path, a.keep)
            trials.append(r)
            sc = r["score"]["all"]
            print(f"{a.harness}/{a.path} rep {i + 1}: files {sc['files_all_correct']}/{sc['files']}, "
                  f"images received {len(r['images'])}, calls {len(r['model_calls'])}, {r['seconds']}s", file=sys.stderr)
        a.out.write_text(json.dumps({"harness": a.harness, "path": a.path, "variant": os.environ.get("SPIKE_VARIANT", ""), "fixture_set": a.fixture_set, "fixtures": fixture_summary(),
                                     "trials": trials}, indent=1))
    elif a.cmd == "limits":
        sizes = [tuple(int(v) for v in s.split("x")) for s in a.sizes.split(",")] if a.sizes else None
        r = limits(a.harness, a.kind, a.probe, a.count, sizes, tuple(int(v) for v in a.count_size.split("x")))
        a.out.write_text(json.dumps(r, indent=1))
        print(f"{a.harness}/{a.kind}/{a.probe}: sent {len(r['sent'])}, received {len(r['received'])}", file=sys.stderr)
    else:
        print(json.dumps(summarize(a.files), indent=1))


if __name__ == "__main__":
    main()
