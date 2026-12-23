"""Synthetic fixture generator for the judge image-delivery spike.

Writes a set of PNGs, each carrying three marker words (top, middle and bottom
edge) and a distinct shape, plus a Markdown document that references them by
`./<name>.png` links, reusing four "before" files across several before/after
pairs. Everything is generated from fixed seeds: nothing here is, or can carry,
real content.

    uv run --with pillow python fixtures.py <out-dir>
"""
from __future__ import annotations

import json
import sys
from dataclasses import asdict, dataclass
from pathlib import Path

from PIL import Image, ImageDraw, ImageFont

#: Marker words: a word plus a two-digit number, so a model cannot guess one.
WORDS = [
    "ORCHID", "BASALT", "COBALT", "JUNIPER", "MARLIN", "QUARTZ", "TUNDRA", "VELVET",
    "ZEPHYR", "HARBOR", "LANTERN", "PEBBLE", "SAFFRON", "THISTLE", "WALNUT", "CINDER",
    "FALCON", "GLACIER", "INDIGO", "KESTREL", "MEADOW", "NECTAR", "OSPREY", "RAVEN",
]


@dataclass(frozen=True)
class Fixture:
    name: str
    width: int
    height: int
    shape: str
    color: str
    role: str  # "before-reused", "after", "tall", "wide"
    markers: dict  # {"top": .., "middle": .., "bottom": ..}


# (name, width, height, shape, color, role)
SPECS = [
    ("panel_alpha_before.png", 1600, 1000, "circle", "#d9534f", "before-reused"),
    ("panel_beta_before.png", 1200, 900, "square", "#428bca", "before-reused"),
    ("chip_gamma_before.png", 400, 300, "triangle", "#5cb85c", "before-reused"),
    ("chip_delta_before.png", 400, 300, "diamond", "#f0ad4e", "before-reused"),
    ("panel_alpha_after.png", 1600, 1000, "star", "#8e44ad", "after"),
    ("panel_beta_after.png", 1200, 900, "hexagon", "#16a085", "after"),
    ("page_full_after.png", 1280, 4200, "cross", "#2c3e50", "tall"),
    ("strip_wide_after.png", 3200, 800, "ring", "#c0392b", "wide"),
]

#: Before/after pairs: each reused "before" appears in two pairs.
PAIRS = [
    ("panel_alpha_before.png", "panel_alpha_after.png", "Header panel restyle"),
    ("panel_alpha_before.png", "page_full_after.png", "Header panel within the full page"),
    ("panel_beta_before.png", "panel_beta_after.png", "Settings panel spacing"),
    ("panel_beta_before.png", "strip_wide_after.png", "Settings panel as a wide strip"),
    ("chip_gamma_before.png", "panel_alpha_after.png", "Status chip moved into the header"),
    ("chip_gamma_before.png", "panel_beta_after.png", "Status chip moved into settings"),
    ("chip_delta_before.png", "page_full_after.png", "Warning chip on the full page"),
    ("chip_delta_before.png", "strip_wide_after.png", "Warning chip in the wide strip"),
]


#: The legibility sweep: full-page captures of growing height with 16 px marker text, the
#: proportions of a real long page, to find where each harness's downscale erases text.
LONG_SPECS = [
    ("page_h04200.png", 1280, 4200, "cross", "#2c3e50", "tall"),
    ("page_h08000.png", 1280, 8000, "circle", "#8e44ad", "tall"),
    ("page_h12000.png", 1280, 12000, "square", "#16a085", "tall"),
    ("page_h16000.png", 1280, 16000, "triangle", "#c0392b", "tall"),
]
SETS = {"standard": SPECS, "long": LONG_SPECS}
TEXT_SIZE = {"standard": None, "long": 16}


def fixtures(fixture_set: str = "standard") -> list[Fixture]:
    out = []
    for i, (name, w, h, shape, color, role) in enumerate(SETS[fixture_set]):
        words = WORDS[i * 3 : i * 3 + 3]
        nums = [(17 + 29 * (i * 3 + k)) % 90 + 10 for k in range(3)]
        markers = {pos: f"{word}{num}" for pos, word, num in zip(("top", "middle", "bottom"), words, nums)}
        out.append(Fixture(name, w, h, shape, color, role, markers))
    return out


def font(size: int) -> ImageFont.ImageFont:
    return ImageFont.load_default(size=size)


def draw_shape(d: ImageDraw.ImageDraw, shape: str, cx: int, cy: int, r: int, color: str) -> None:
    import math

    def poly(n: int, rot: float = -math.pi / 2, rr=None):
        pts = []
        for k in range(n):
            a = rot + 2 * math.pi * k / n
            rad = r if rr is None else rr[k % len(rr)]
            pts.append((cx + rad * math.cos(a), cy + rad * math.sin(a)))
        return pts

    if shape == "circle":
        d.ellipse([cx - r, cy - r, cx + r, cy + r], fill=color)
    elif shape == "ring":
        d.ellipse([cx - r, cy - r, cx + r, cy + r], outline=color, width=max(4, r // 5))
    elif shape == "square":
        d.rectangle([cx - r, cy - r, cx + r, cy + r], fill=color)
    elif shape == "triangle":
        d.polygon(poly(3), fill=color)
    elif shape == "diamond":
        d.polygon(poly(4, 0), fill=color)
    elif shape == "hexagon":
        d.polygon(poly(6), fill=color)
    elif shape == "star":
        d.polygon(poly(10, rr=[r, r // 2]), fill=color)
    elif shape == "cross":
        t = r // 3
        d.rectangle([cx - r, cy - t, cx + r, cy + t], fill=color)
        d.rectangle([cx - t, cy - r, cx + t, cy + r], fill=color)


def render(fx: Fixture, text_size: int | None = None) -> Image.Image:
    w, h = fx.width, fx.height
    img = Image.new("RGB", (w, h), "#fbfbf8")
    d = ImageDraw.Draw(img)
    small = min(w, h) <= 400
    size = text_size or (18 if small else 22)
    f = font(size)
    # Page-like filler: grey content bars, so a downscale has texture to blur.
    step = 46 if not small else 30
    for y in range(size * 3, h - size * 3, step):
        if abs(y - h // 2) < max(80, h // 10):
            continue
        bar = int(w * (0.35 + 0.5 * ((y * 7919) % 97) / 97))
        d.rectangle([w * 0.06, y, w * 0.06 + bar * 0.85, y + max(6, step // 5)], fill="#e3e3de")
    # The shape, centred, beside the middle marker.
    r = min(w, h) // (8 if not small else 6)
    draw_shape(d, fx.shape, w // 2 - r - 20 - (0 if small else 40), h // 2, r, fx.color)
    # Markers: top, middle and bottom edges, small text in a boxed label.
    margin = 10 if small else 16
    for pos, word in fx.markers.items():
        tw = d.textlength(word, font=f)
        if pos == "top":
            x, y = (w - tw) / 2, margin
        elif pos == "middle":
            x, y = w / 2 + (10 if small else 20), h / 2 - size / 2
        else:
            x, y = (w - tw) / 2, h - margin - size - 4
        d.rectangle([x - 6, y - 4, x + tw + 6, y + size + 6], outline="#333333", width=1, fill="#ffffff")
        d.text((x, y), word, fill="#111111", font=f)
    return img


def document(fxs: list[Fixture], fixture_set: str = "standard") -> str:
    if fixture_set != "standard":
        lines = ["# Long pages: synthetic legibility sweep", "", "Each full-page capture once:", ""]
        for fx in fxs:
            lines += [f"![{fx.name}](./{fx.name})", ""]
        return "\n".join(lines)
    lines = [
        "# Visual changes: synthetic review document",
        "",
        "This document is synthetic. It shows eight before/after pairs and then a gallery.",
        "Each image is referenced by its relative path.",
        "",
    ]
    for i, (before, after, title) in enumerate(PAIRS, 1):
        lines += [
            f"## Change {i}: {title}",
            "",
            "**Before**",
            "",
            f"![Before: {title}](./{before})",
            "",
            "**After**",
            "",
            f"![After: {title}](./{after})",
            "",
        ]
    lines += ["## Gallery", "", "Every image once more, in file order:", ""]
    for fx in fxs:
        lines += [f"![{fx.name}](./{fx.name})", ""]
    return "\n".join(lines)


def reference_count(doc: str) -> int:
    return doc.count("](./")


def generate(out: Path, fixture_set: str = "standard") -> dict:
    out.mkdir(parents=True, exist_ok=True)
    fxs = fixtures(fixture_set)
    files = []
    for fx in fxs:
        path = out / fx.name
        render(fx, TEXT_SIZE[fixture_set]).save(path, format="PNG", optimize=True)
        files.append({**asdict(fx), "bytes": path.stat().st_size})
    doc = document(fxs, fixture_set)
    (out / "doc.md").write_text(doc)
    manifest = {"fixture_set": fixture_set, "document": "doc.md", "references": reference_count(doc), "files": files}
    (out / "manifest.json").write_text(json.dumps(manifest, indent=1))
    return manifest


def probe_image(path: Path, width: int, height: int, label: str) -> None:
    """A limit probe: a grid image whose corners carry `label` so a crop is visible."""
    img = Image.new("RGB", (width, height), "#ffffff")
    d = ImageDraw.Draw(img)
    for x in range(0, width, 100):
        d.line([x, 0, x, height], fill="#dddddd")
    for y in range(0, height, 100):
        d.line([0, y, width, y], fill="#dddddd")
    f = font(min(28, max(10, min(width, height) // 6)))
    d.text((4, 4), label, fill="#000000", font=f)
    tw = d.textlength(label, font=f)
    d.text((max(0, width - tw - 4), max(0, height - 34)), label, fill="#000000", font=f)
    img.save(path, format="PNG", optimize=True)


if __name__ == "__main__":
    print(json.dumps(generate(Path(sys.argv[1]), sys.argv[2] if len(sys.argv) > 2 else "standard"), indent=1))


SHAPE_WORDS = {"circle": "a red circle", "square": "a blue square", "triangle": "a green triangle",
               "diamond": "an orange diamond", "star": "a purple star", "hexagon": "a teal hexagon",
               "cross": "a dark cross", "ring": "a red ring"}


def caption(fx: Fixture) -> str:
    m = fx.markers
    return (f"`{fx.name}` shows {SHAPE_WORDS[fx.shape]} beside the boxed marker {m['middle']}, "
            f"with {m['top']} boxed at its top edge and {m['bottom']} at its bottom edge.")


def report_document(fxs: list[Fixture]) -> str:
    """A spike-report-shaped document whose visual changes describe each image truthfully."""
    by = {fx.name: fx for fx in fxs}
    lines = ["---", '{"id":"synthetic:spike-visual-report","title":"Spike spike-visual"}', "---",
             "# Spike `spike-visual`", "", "- **Branch:** `synthetic/plan/spike-visual`", "",
             "## Harness", "", "`scripts/capture.sh` renders each view and captures it.", "",
             "## Method", "", "Each view was captured before and after the change at 1x.", "",
             "## Candidate budgets", "", "This spike measured no candidate budget itself.", "",
             "## Design findings", "", "This spike found no problem with the plan's design beyond its budgets.", "",
             "## Visual changes", ""]
    for before, after, title in PAIRS:
        lines += [f"### {title}", "", f"{caption(by[before])} After the change, {caption(by[after])}", "",
                  "**Before**", "", f"![Before: {title}](./{before})", "", "**After**", "",
                  f"![After: {title}](./{after})", ""]
    return "\n".join(lines)


def plan_context(root: Path) -> list[Path]:
    """Synthetic plan records beside the report, as a plan review lays them out."""
    tasks = root / "tasks"
    tasks.mkdir(parents=True, exist_ok=True)
    for i, name in enumerate(("restyle-header", "settings-spacing", "status-chips"), 1):
        (tasks / f"{name}.md").write_text(
            f'---\n{{"id":"synthetic:{name}","title":"Task {i}","depends_on":[]}}\n---\n'
            f"## What\n\nImplement the {name.replace('-', ' ')} change the visual spike shows.\n\n"
            "## Acceptance criteria\n\n- The view matches the spike's after image.\n")
    (root / "delivered").mkdir(exist_ok=True)
    projects = root / "projects"
    projects.mkdir(exist_ok=True)
    (projects / "plan.md").write_text("# Synthetic plan\n\nRestyle three views; the visual spike shows each change.\n")
    (root / "graph.json").write_text('{"edges": []}\n')
    return [tasks, root / "delivered", projects / "plan.md", root / "graph.json"]


def code_checkout(root: Path, n: int) -> Path:
    """A synthetic source tree of `n` small modules, standing in for a repository checkout."""
    src = root / "src" / "views"
    src.mkdir(parents=True, exist_ok=True)
    for i in range(n):
        (src / f"view_{i:03d}.ts").write_text(
            f"// Synthetic view {i}.\nexport function renderView{i}(props: {{ title: string }}): string {{\n"
            f"  return `<section class=\"view-{i}\"><h2>${{props.title}}</h2></section>`;\n}}\n")
    (root / "README.md").write_text("# Synthetic views\n\nEach view renders a titled section.\n")
    return root
