"""Generate Python SDK schemas and public wire types from Rust metadata."""

from __future__ import annotations

import argparse
import asyncio
import copy
import difflib
import json
import keyword
import os
import re
import subprocess
from pathlib import Path
from typing import Any

ROOT = Path(__file__).resolve().parents[3]
OUTPUT = ROOT / "python" / "oneharness-sdk" / "src" / "oneharness_sdk" / "_generated"
# Every option contract the client validates and then renders to argv. A root
# listed here is snake-cased in the emitted schema and gets an entry in
# `input-keys.json`, which is how the client maps a Python key back to the
# camelCase spelling the capability manifest binds.
INPUT_ROOTS = (
    "domain_put_options",
    "domain_options",
    "domain_history_lookup",
    "domain_export_options",
    "run_options",
    "history_lookup",
    "history_list_options",
    "history_watch_options",
    "detect_options",
    "config_options",
    "sync_options",
    "init_options",
    "usage_options",
    "gate_options",
    "mock_options",
    "interrupt_options",
    "compact_options",
    "session_context_options",
    "history_clear_options",
    "history_migrate_options",
    "history_pointers_options",
    "history_reindex_options",
)

# The input roots that become a public TypedDict, and its name. `history_lookup`
# is deliberately absent: it is an overlapping union, which a TypedDict cannot
# express, so the client publishes it as a mapping and the JSON Schema stays the
# thing that validates it.
TYPED_DICTS = (
    ("DomainPutOptions", "domain_put_options"),
    ("DomainOptions", "domain_options"),
    ("DomainHistoryLookup", "domain_history_lookup"),
    ("DomainExportOptions", "domain_export_options"),
    ("RunOptions", "run_options"),
    ("HistoryListOptions", "history_list_options"),
    ("HistoryWatchOptions", "history_watch_options"),
    ("DetectOptions", "detect_options"),
    ("ConfigOptions", "config_options"),
    ("SyncOptions", "sync_options"),
    ("InitOptions", "init_options"),
    ("UsageOptions", "usage_options"),
    ("GateOptions", "gate_options"),
    ("MockOptions", "mock_options"),
    ("InterruptOptions", "interrupt_options"),
    ("CompactOptions", "compact_options"),
    ("SessionContextOptions", "session_context_options"),
    ("HistoryClearOptions", "history_clear_options"),
    ("HistoryMigrateOptions", "history_migrate_options"),
    ("HistoryPointersOptions", "history_pointers_options"),
    ("HistoryReindexOptions", "history_reindex_options"),
)

# Output contracts the client returns. Each is a validated JSON document rather
# than a typed structure: the Python SDK checks the document against the
# generated schema and hands back the mapping, so an additive field a newer CLI
# emits reaches the caller instead of being dropped by a stricter type.
OUTPUT_ALIASES = (
    "HistoryLookup",
    "RunReport",
    "RunStreamEnvelope",
    "HistoryRecord",
    "HistoryShowEntry",
    "IncompleteHistoryRun",
    "HistoryLine",
    "HistoryStreamEnvelope",
    "HarnessInfo",
    "Detection",
    "ConfigReport",
    "SyncReport",
    "UsageReport",
    "InterruptResponse",
    # llmlint: ignore[modern_domain_modeling] CompactOutcome's `status` values are checked by its generated JSON Schema on every call, as for every mapping in this tuple.
    "CompactOutcome",
    # llmlint: ignore[modern_domain_modeling] SessionContext's `status` values are checked by its generated JSON Schema on every call, as for every mapping in this tuple.
    "SessionContext",
    "HistoryClearReport",
    "HistoryMigrateReport",
    "HistoryPointers",
    "HistoryReindexReport",
)


def snake_case(value: str) -> str:
    """Convert the Rust bundle's Node-facing camel case to Python snake case.

    A field whose name is a Python keyword — `sync`'s `--global` — takes the
    conventional trailing underscore. It cannot keep the bare spelling: a
    TypedDict declares its fields as class-body annotations, and `global: bool`
    there is a syntax error rather than a field. The generated `input-keys.json`
    carries the mapping back, so the client still renders the CLI's own name and
    only the Python caller sees the suffix.
    """
    name = re.sub(r"(?<!^)(?=[A-Z])", "_", value).lower()
    return f"{name}_" if keyword.iskeyword(name) else name


def pythonize(node: Any) -> Any:
    """Rename object property declarations without touching map keys."""
    if isinstance(node, list):
        return [pythonize(item) for item in node]
    if not isinstance(node, dict):
        return node
    result: dict[str, Any] = {}
    for key, value in node.items():
        if key == "properties":
            result[key] = {snake_case(name): pythonize(child) for name, child in value.items()}
        elif key == "required":
            result[key] = [snake_case(name) for name in value]
        else:
            result[key] = pythonize(value)
    return result


def property_map(node: Any, result: dict[str, str]) -> None:
    """Collect the inverse top-level spelling map used when building CLI argv."""
    if isinstance(node, list):
        for item in node:
            property_map(item, result)
        return
    if not isinstance(node, dict):
        return
    for name in node.get("properties", {}):
        python = snake_case(name)
        previous = result.setdefault(python, name)
        if previous != name:
            raise RuntimeError(f"input properties {previous!r} and {name!r} collide as {python!r}")
    for value in node.values():
        property_map(value, result)


def type_expression(schema: dict[str, Any] | bool) -> str:
    """Render the useful subset needed by strict SDK input TypedDicts."""
    if schema is True:
        # A bare `true` subschema takes any JSON: the caller's own content.
        return "Any"
    if not isinstance(schema, dict):
        raise RuntimeError(
            f"unsupported input schema {schema!r}; extend type_expression for it and rerun "
            "just python-sdk-generate"
        )
    if "$ref" in schema:
        name = schema["$ref"].rsplit("/", 1)[-1]
        return "dict[str, str]" if name == "HistoryLabels" else "str"
    kind = schema.get("type")
    if kind == "string":
        return "str"
    if kind == "boolean":
        return "bool"
    if kind == "integer":
        return "int"
    if kind == "number":
        return "float"
    if kind == "array":
        return f"Sequence[{type_expression(schema['items'])}]"
    if kind == "object":
        additional = schema.get("additionalProperties")
        if isinstance(additional, dict):
            return f"dict[str, {type_expression(additional)}]"
        return "dict[str, Any]"
    if "oneOf" in schema and all(item.get("const") is not None for item in schema["oneOf"]):
        return "str"
    return "Any"


def typed_dict(name: str, schema: dict[str, Any]) -> list[str]:
    """Generate one TypedDict while keeping required fields statically required."""
    properties = schema.get("properties", {})
    required = set(schema.get("required", []))
    optional_name = f"_{name}Optional"
    lines = [f"class {optional_name}(TypedDict, total=False):"]
    optional = [(key, value) for key, value in properties.items() if key not in required]
    if optional:
        lines.extend(f"    {key}: {type_expression(value)}" for key, value in optional)
    else:
        lines.append("    pass")
    lines.extend(("", "", f"class {name}({optional_name}):"))
    required_fields = [(key, value) for key, value in properties.items() if key in required]
    if required_fields:
        lines.extend(f"    {key}: {type_expression(value)}" for key, value in required_fields)
    else:
        lines.append("    pass")
    return lines


def output_types(name: str, schema: dict[str, Any]) -> list[str]:
    """Render structured domain results from their Rust schema, including nested unions."""
    definitions = schema.get("$defs", {})
    emitted: set[str] = set()
    lines: list[str] = []

    # llmlint: ignore-block[structural_pattern_matching] This generator runs and is linted at the Python SDK's 3.9 floor (requires-python >=3.9, ruff target py39), where `match` is a syntax error; the key-presence and type chain is the 3.9 spelling of the schema alternatives.
    def render(node: dict[str, Any], label: str, annotation: bool = False) -> str:
        if "$ref" in node:
            reference: object = node["$ref"]
            if not isinstance(reference, str):
                raise ValueError(
                    f"invalid schema reference in {label}; fix the Rust schema reference and rerun just python-sdk-generate"
                )
            ref = reference.rsplit("/", 1)[-1]
            target = name + ref
            if target not in emitted:
                emitted.add(target)
                value = render(definitions[ref], target)
                if value != target:
                    lines.extend((f"{target} = {value}", "", ""))
            return target
        if "const" in node:
            return f"Literal[{node['const']!r}]"
        if "enum" in node:
            return "Literal[" + ", ".join(repr(value) for value in node["enum"]) + "]"
        arms = node.get("oneOf", node.get("anyOf"))
        if arms:
            values = [
                render(arm, f"{label}Case{index}", annotation) for index, arm in enumerate(arms)
            ]
            return (
                "(" + " | ".join(values) + ")" if annotation else "Union[" + ", ".join(values) + "]"
            )
        kind = node.get("type")
        if isinstance(kind, list):
            values = [render({**node, "type": item}, label, annotation) for item in kind]
            return (
                "(" + " | ".join(values) + ")" if annotation else "Union[" + ", ".join(values) + "]"
            )
        primitives = {
            "string": "str",
            "integer": "int",
            "number": "float",
            "boolean": "bool",
            "null": "None",
        }
        if kind in primitives:
            return primitives[kind]
        if kind == "array":
            return f"list[{render(node['items'], label + 'Item')}]"
        if kind == "object":
            properties = node.get("properties")
            if properties is None:
                additional = node.get("additionalProperties")
                return (
                    f"dict[str, {render(additional, label + 'Value')}]"
                    if isinstance(additional, dict)
                    else "dict[str, Any]"
                )
            required = set(node.get("required", []))
            fields = [
                (key, render(value, label + key.title().replace("_", ""), True))
                for key, value in properties.items()
            ]
            invalid = [key for key, _ in fields if not key.isidentifier() or keyword.iskeyword(key)]
            if invalid:
                raise ValueError(
                    f"unsupported Python result fields {invalid} in {label}; add a TypedDict field-name renderer and rerun just python-sdk-generate"
                )
            for class_name, base, selected in [
                (
                    "_" + label + "Optional",
                    "TypedDict, total=False",
                    [(key, value) for key, value in fields if key not in required],
                ),
                (
                    label,
                    "_" + label + "Optional",
                    [(key, value) for key, value in fields if key in required],
                ),
            ]:
                lines.append(f"class {class_name}({base}):")
                lines.extend([f"    {key}: {value}" for key, value in selected] or ["    pass"])
                lines.extend(("", ""))
            return label
        if not node or set(node) <= {"description", "title"}:
            return "Any"
        raise ValueError(
            f"unsupported domain result schema in {label}: {node}; extend output_types for that Rust schema and rerun just python-sdk-generate"
        )

    # llmlint: ignore-end[structural_pattern_matching]

    result = render(schema, name)
    if result != name:
        lines.append(f"{name} = {result}")
    return lines


async def format_types(source: str) -> str:
    """Apply the pinned Python formatter to emitted declarations."""
    try:
        process = await asyncio.create_subprocess_exec(
            "ruff",
            "format",
            "--stdin-filename",
            str(OUTPUT.parent / "_generated_types.py"),
            "-",
            stdin=asyncio.subprocess.PIPE,
            stdout=asyncio.subprocess.PIPE,
            stderr=asyncio.subprocess.PIPE,
        )
    except OSError as error:
        raise SystemExit(
            f"python-sdk-generate: could not start the Python formatter: {error}; "
            "run just bootstrap to restore pinned tools, then rerun just python-sdk-generate"
        ) from None

    stdout, stderr = await process.communicate(source.encode("utf-8"))
    if process.returncode != 0:
        raise RuntimeError(
            f"Python declaration formatting failed: {stderr.decode('utf-8', errors='replace')}; fix the emitted Python declarations and rerun just python-sdk-generate"
        )
    return stdout.decode("utf-8")


def types_module(bundle: dict[str, Any]) -> str:
    """Generate public Python input shapes and validated output aliases."""
    lines = [
        '"""Generated from oneharness-core. Do not edit."""',
        "",
        "from __future__ import annotations",
        "",
        "from collections.abc import Sequence",
        "from typing import Any, Literal, TypedDict, Union",
    ]
    for name, root in TYPED_DICTS:
        render = output_types if root == "domain_put_options" else typed_dict
        lines.extend(("", "", *render(name, pythonize(bundle[root]))))
    for name, root in [
        ("DomainInitReport", "domain_init_report"),
        ("DomainDeclaration", "domain_declaration"),
        ("ExportVerdict", "export_verdict"),
    ]:
        lines.extend(("", "", *output_types(name, bundle[root])))
    # The record's own fields refer to the root's other definitions (its outcome).
    audit = bundle["domain_audit"]["$defs"]
    lines.extend(
        ("", "", *output_types("DomainAuditRecord", {**audit["AuditRecord"], "$defs": audit}))
    )
    lines.extend(("", ""))
    lines.extend(f"{alias} = dict[str, Any]" for alias in OUTPUT_ALIASES)
    lines.append("")
    return asyncio.run(format_types("\n".join(lines)))


def check_manifest_is_covered(capabilities: list[dict[str, Any]]) -> None:
    """Refuse to generate an SDK missing an input root the manifest names.

    The lists above map a schema root to a Python spelling; the manifest is what
    says which roots must be there at all. Checking only what is listed leaves
    the other direction open — a capability whose option root nobody added
    generates a client that cannot validate or spell that verb's options.

    Only the input lists can drift. An output root needs no entry: the client
    validates against `schemas.json`, which carries the whole bundle, so a new
    output contract is already there to check a response with — `OUTPUT_ALIASES`
    publishes element types (`Detection`) rather than envelope roots.
    """
    inputs = {item["options"] for item in capabilities if item["options"]}
    # A second form's input root is held to the same lists as the first's.
    inputs |= {item["alternate"]["options"] for item in capabilities if "alternate" in item}
    for missing, listing in (
        (inputs - set(INPUT_ROOTS), "INPUT_ROOTS"),
        # `history_lookup` is deliberately not a TypedDict: it is an overlapping
        # union, which a TypedDict cannot express.
        (inputs - {root for _, root in TYPED_DICTS} - {"history_lookup"}, "TYPED_DICTS"),
    ):
        if missing:
            raise RuntimeError(
                f"the capability manifest names root(s) absent from {listing}: "
                f"{', '.join(sorted(missing))}; add them in "
                "python/oneharness-sdk/scripts/generate.py and rerun just python-sdk-generate"
            )


# Keep the quoted cause to the tail, where a cargo error actually is.
_CAUSE_LINES = 20


def _tail(text: str) -> list[str]:
    lines = [line for line in (text or "").splitlines() if line.strip()]
    if len(lines) <= _CAUSE_LINES:
        return lines
    omitted = len(lines) - _CAUSE_LINES
    return [
        f"… {omitted} earlier line(s) omitted; run the command below for all of it",
        *lines[-_CAUSE_LINES:],
    ]


def _schema_bundle() -> dict[str, Any]:
    """Return the Rust contract bundle, or exit with a bounded diagnostic.

    `Any` because the bundle is JSON Schema: an open, recursive shape whose
    roots are whatever Rust declares, which is exactly what this script exists
    to learn rather than to type ahead of time.

    `check_output` raises on a failed build, and an uncaught `CalledProcessError`
    prints a Python traceback through this script's own frames — a stack trace
    for a Rust compile error, naming neither the generator nor what to run next.
    `SystemExit` carries the message without the traceback.
    """
    argv = [
        "cargo",
        "run",
        "-q",
        "-p",
        "oneharness-sdk-contract",
        "--features",
        "sdk-schema",
        "--example",
        "generate_sdk_schema",
    ]
    try:
        # Warnings deny here as in every compile the gate makes — the same flags
        # as the `build` targets, so target/debug is not rebuilt between them.
        # llmlint: ignore-block[async_typed_clients_at_boundaries] This is a one-shot codegen script run by `just python-sdk-generate`, not a service: it makes exactly one blocking cargo call and cannot proceed until the bundle exists, with no event loop and no other work to overlap, so an async client would only wrap the same wait.
        completed = subprocess.run(
            argv,
            cwd=ROOT,
            encoding="utf-8",
            text=True,
            capture_output=True,
            check=True,
            env={**os.environ, "RUSTFLAGS": os.environ.get("RUSTFLAGS", "-D warnings")},
        )
        # llmlint: ignore-end[async_typed_clients_at_boundaries]
    except FileNotFoundError:
        raise SystemExit(
            "python-sdk-generate: cargo is not on PATH, so the contract bundle cannot be built.\n"
            "  fix: install the pinned Rust toolchain (just bootstrap), then rerun "
            "`just python-sdk-generate`."
        ) from None
    except subprocess.CalledProcessError as error:
        cause = "\n".join(f"    {line}" for line in _tail(error.stderr))
        said = f"  cargo said:\n{cause}\n" if cause else ""
        raise SystemExit(
            "python-sdk-generate: the Rust schema generator failed, so there is no "
            f"contract to generate from.\n{said}"
            "  fix: make the bundle build, then rerun `just python-sdk-generate`.\n"
            f"       See it in full with: {' '.join(argv)}"
        ) from None
    try:
        bundle: dict[str, Any] = json.loads(completed.stdout)
    except json.JSONDecodeError as error:
        raise SystemExit(
            "python-sdk-generate: the schema generator succeeded but did not emit JSON "
            f"({error}).\n"
            "  fix: `generate_sdk_schema` must print the bundle and nothing else — a stray\n"
            "       `println!` in the example or in `sdk_schema::bundle` corrupts it. Then\n"
            "       rerun `just python-sdk-generate`."
        ) from None
    return bundle


def generated_files() -> dict[str, bytes]:
    """Run the Rust generator and return deterministic package files."""
    bundle = _schema_bundle()
    check_manifest_is_covered(bundle["capabilities"])
    schemas = copy.deepcopy(bundle)
    # The capability manifest travels beside the schemas rather than inside them:
    # it is a table of argv bindings, not something a document is validated
    # against, and the client keys it by method to render one call's arguments.
    capabilities = {item["method"]: item for item in schemas.pop("capabilities")}
    input_keys: dict[str, dict[str, str]] = {}
    for root in INPUT_ROOTS:
        keys: dict[str, str] = {}
        property_map(bundle[root], keys)
        input_keys[root] = dict(sorted(keys.items()))
        schemas[root] = pythonize(bundle[root])
    # Rust's untagged enum schema is `anyOf`, matching the generated Zod union:
    # the deliberately overlapping `{session, last: true}` selector is valid and
    # the clients give `last` priority when constructing argv.
    if "oneOf" in schemas["history_lookup"]:  # pragma: no cover - drift guard
        raise RuntimeError("HistoryLookup must remain a non-exclusive anyOf union")
    return {
        "__init__.py": b'"""Rust-generated Python SDK assets."""\n',
        "schemas.json": (json.dumps(schemas, indent=2, sort_keys=True) + "\n").encode(),
        "capabilities.json": (json.dumps(capabilities, indent=2, sort_keys=True) + "\n").encode(),
        "input-keys.json": (json.dumps(input_keys, indent=2, sort_keys=True) + "\n").encode(),
        "../_generated_types.py": types_module(bundle).encode(),
    }


def drift(path: Path, expected: bytes) -> str:
    """Render why one generated file differs, so --check names the exact change."""
    if not path.exists():
        return f"{path}: missing"
    actual = path.read_bytes()
    try:
        lines = difflib.unified_diff(
            actual.decode().splitlines(),
            expected.decode().splitlines(),
            fromfile=f"{path} (checked in)",
            tofile=f"{path} (generated)",
            lineterm="",
            n=2,
        )
        return "\n".join(lines)
    except UnicodeDecodeError:  # pragma: no cover - generated assets are text
        return f"{path}: {len(actual)} bytes on disk, {len(expected)} generated"


def main() -> int:
    """Write generated files, or report drift under --check."""
    parser = argparse.ArgumentParser()
    parser.add_argument("--check", action="store_true")
    args = parser.parse_args()
    stale: list[str] = []
    for relative, content in generated_files().items():
        path = OUTPUT / relative
        if args.check:
            if not path.exists() or path.read_bytes() != content:
                stale.append(drift(path, content))
        else:
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_bytes(content)
    if stale:
        print("\n".join(stale))
        print("generated Python SDK contracts are stale; run just python-sdk-generate")
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
