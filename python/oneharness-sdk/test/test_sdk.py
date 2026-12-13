"""Public Python SDK tests across real subprocess boundaries."""

from __future__ import annotations

import asyncio
import json
import os
import re
import sys
import tempfile
import unittest
from collections.abc import AsyncGenerator, Generator
from contextlib import contextmanager
from datetime import datetime, timedelta, timezone
from pathlib import Path
from typing import Any, Optional, cast

from oneharness_sdk import (
    CompactOptions,
    ContractError,
    DomainHistoryLookup,
    DomainOptions,
    DomainPutOptions,
    HistoryListOptions,
    HistoryLookup,
    HistoryNotFoundError,
    HistoryWatchOptions,
    OneHarness,
    OneHarnessProcessError,
    RunReport,
    SyncOptions,
)
from oneharness_sdk._client import (
    _CAPABILITIES,
    _capability_arguments,
    _input,
    _states_a_choice,
    _validate,
)
from oneharness_sdk._client import (
    _SCHEMAS as SCHEMAS,
)

from .scratch import control_scratch, scratch


@contextmanager
def without_ambient_overrides() -> Generator[None, None, None]:
    """Hide the machine's own `ONEHARNESS_*` overrides from the spawned CLI.

    The client passes the parent environment through, so a developer box — or an
    orchestrator that exports `ONEHARNESS_HARNESSES` — would otherwise reshape
    the very layering the config and sync tests assert on. `ONEHARNESS_NO_CONFIG`
    is the usual escape hatch and is unavailable here: those verbs *are* the
    layering.
    """
    saved = {key: value for key, value in os.environ.items() if key.startswith("ONEHARNESS_")}
    for key in saved:
        del os.environ[key]
    try:
        yield
    finally:
        os.environ.update(saved)


ROOT = Path(__file__).resolve().parents[3]
SUFFIX = ".exe" if os.name == "nt" else ""
BINARY = ROOT / "target" / "debug" / f"oneharness{SUFFIX}"
MOCK = ROOT / "target" / "debug" / f"oneharness-mock-harness{SUFFIX}"
HISTORY_TRACE = "\n".join(
    (
        '{"type":"turn.started"}',
        '{"type":"item.completed","item":{"id":"m1","type":"agent_message","text":"hello from python"}}',
        '{"type":"turn.completed"}',
    )
)
FIXTURE = Path(__file__).with_name("fixture_cli.py")
CONTRACT_MATRIX = json.loads(
    (ROOT / "tests" / "fixtures" / "sdk-contract-matrix.json").read_text(encoding="utf-8")
)
INPUT_KEYS = json.loads(
    (
        ROOT
        / "python"
        / "oneharness-sdk"
        / "src"
        / "oneharness_sdk"
        / "_generated"
        / "input-keys.json"
    ).read_text(encoding="utf-8")
)


# One schema-valid value per option the manifest binds, keyed by the option's
# own name so an option shared across verbs is populated the same way in each.
# A binding with no entry here fails
# `test_every_bound_option_is_a_field_of_its_options_contract` by name, which is
# what keeps this table from going stale as the CLI grows flags.
# `Any`: the values span every option type the verbs take (strings, lists,
# maps, booleans, numbers); each is checked against its own contract below.
POPULATED: dict[str, Any] = {
    "after": "0198f0d0-7b31-7000-8000-000000000001",
    "all": True,
    "allProjects": False,
    "autoCompactTokens": 120000,
    "batchPrompts": ["first", "second"],
    "batchStrategy": "speed",
    "bins": {"codex": "/bin/codex"},
    "check": True,
    "config": ["/nowhere/defaults.toml", "/nowhere/oneharness.toml"],
    "content": {"text": "fine"},
    "control": True,
    "cwd": "/nowhere",
    "denyIfContains": "rm -rf",
    "domain": "sealed",
    "source": {"kind": "path", "path": "/nowhere/input.txt"},
    "env": {"MOCK_STDOUT": "hi"},
    "event": "{}",
    "events": True,
    "exact": True,
    "exclude": ["goose"],
    "file": "/nowhere/pointers.jsonl",
    "force": True,
    "fork": True,
    "global": False,
    "harness": "claude-code",
    "harnesses": ["codex"],
    "history": True,
    "historyDir": "/nowhere/history",
    "historyIds": ["0198f0d0-7b31-7000-8000-000000000001"],
    "historyLabels": {"run": "sdk"},
    "historyName": "session",
    "historyPointerFile": "/nowhere/pointers.jsonl",
    "images": ["/nowhere/frame.png"],
    "input": "do this instead",
    "kind": "note",
    "labels": {"run": "sdk"},
    "last": False,
    "liveHistory": True,
    "maxParallel": 2,
    "mockHarnesses": ["codex"],
    "mockRules": "/nowhere/rules.json",
    "mode": "bypass",
    "model": "gpt-5",
    "models": ["gpt-5"],
    "name": "sealed",
    "noConfig": False,
    "noHistory": False,
    "noMcp": True,
    "noSkills": True,
    "outputDir": "/nowhere/out",
    "outputFormat": "json",
    "passthrough": ["--verbose"],
    "path": "/nowhere/oneharness.toml",
    "permitPrompts": True,
    "printCommand": True,
    "project": "oneharness",
    "prompt": "hello",
    "promptFiles": ["/nowhere/prompt.txt"],
    "reason": "policy",
    "reasoning": "high",
    "replaceSystem": True,
    "requireAvailable": True,
    "requireSkills": ["deploy", "lint"],
    "resume": "prior-session",
    "rules": "/nowhere/rules.json",
    "runMode": "parallel",
    "schema": "/nowhere/schema.json",
    "schemaMaxRetries": 2,
    "serverOverloadedMaxRetries": 3,
    "session": "work",
    "sessionDir": "/nowhere/sessions",
    "spyFile": "/nowhere/spy.jsonl",
    "system": "be terse",
    "systemFile": "/nowhere/system.txt",
    "timeoutSeconds": 30,
    "toolSet": ["shell", "read"],
    "variant": "claude-code:work",
    "window": {"since": "2026-01-01"},
    "yes": True,
}


def _contradicts(bound: dict[str, Any], option: str) -> bool:
    """Would populating this option and its suppressor be a refused pair?

    Asked with the client's own predicate rather than a second copy of the rule:
    a table that decided contradictions differently from the code under test
    would drift into asserting nothing.

    `bound` carries `Any` values because it holds rows of the generated
    `capabilities.json` as they were deserialized — the same boundary
    `_states_a_choice` reads them at, and this helper only forwards them there.
    """
    binding = bound.get(option)
    if binding is None or binding["unless"] is None:
        return False
    if binding.get("unless_resolution", "refuse") == "prefer":
        return False
    return _states_a_choice(binding, POPULATED.get(option)) and _states_a_choice(
        bound[binding["unless"]], POPULATED.get(binding["unless"])
    )


def python_input(root: str, value: Any) -> Any:
    """Translate the shared camelCase contract fixture to Python public names."""
    if not isinstance(value, dict):
        return value
    inverse = {camel: snake for snake, camel in INPUT_KEYS.get(root, {}).items()}
    return {inverse.get(key, key): item for key, item in value.items()}


class OneHarnessTests(unittest.IsolatedAsyncioTestCase):
    """Exercise every public method through the built CLI."""

    async def test_domain_put_is_write_only_and_refuses_invalid_input(self) -> None:
        directory = scratch(self, "domain-put-sdk")
        with without_ambient_overrides():
            root = directory / "sealed"
            config = directory / "domain.toml"
            config.write_text(
                f"[domains.hidden]\nroot = '{root}'\nkey = {{file = '{directory / 'key'}'}}\n"
                "files = ['path.txt', 'stdin.txt', 'dash.txt']\n",
                encoding="utf-8",
            )
            client = OneHarness(executable=str(BINARY))
            domain: DomainOptions = {"name": "hidden", "config": [str(config)]}
            await client.domain_init(domain)
            source = directory / "input"
            source.write_bytes(bytes([0, 255, 10, 42]))
            options: DomainPutOptions = {
                "name": "hidden",
                "config": [str(config)],
                "file": "path.txt",
                "source": {"kind": "path", "path": str(source)},
            }
            self.assertIsNone(await client.domain_put(options))
            (directory / "-").write_text("literal dash", encoding="utf-8")
            previous_cwd = Path.cwd()
            try:
                os.chdir(directory)
                await client.domain_put(
                    {**options, "file": "dash.txt", "source": {"kind": "path", "path": "-"}}
                )
            finally:
                os.chdir(previous_cwd)
            stored = root / "files" / "path.txt"
            earlier = stored.read_bytes()
            source.write_text("different", encoding="utf-8")
            self.assertIsNone(await client.domain_put(options))
            self.assertEqual(stored.read_bytes(), earlier)
            self.assertIsNone(
                await client.domain_put(
                    {
                        **options,
                        "file": "stdin.txt",
                        "source": {"kind": "stdin", "input": "synthetic\n"},
                    }
                )
            )
            reader = await asyncio.create_subprocess_exec(
                str(BINARY),
                "domain",
                "exec",
                "hidden",
                "--config",
                str(config),
                "--",
                sys.executable,
                "-c",
                "import os,json;from pathlib import Path;"
                "print(json.dumps([(Path(os.environ['ONEHARNESS_DOMAIN_FILES'])/n).read_bytes().hex() "
                "for n in ['path.txt','stdin.txt','dash.txt']]))",
                stdout=asyncio.subprocess.PIPE,
            )
            materialized, _ = await reader.communicate()
            self.assertEqual(reader.returncode, 0)
            self.assertEqual(
                json.loads(materialized), ["00ff0a2a", b"synthetic\n".hex(), b"literal dash".hex()]
            )
            stored.write_text("undecryptable", encoding="utf-8")
            self.assertIsNone(await client.domain_put(options))
            self.assertEqual(stored.read_text(encoding="utf-8"), "undecryptable")
            self.assertEqual(await client.domain_audit(domain), [])
            with self.assertRaisesRegex(OneHarnessProcessError, "not one this domain declares"):
                await client.domain_put({**options, "file": "unknown"})
            with self.assertRaisesRegex(OneHarnessProcessError, "source cannot be read"):
                await client.domain_put(
                    {**options, "source": {"kind": "path", "path": str(directory / "missing")}}
                )
            with self.assertRaisesRegex(ContractError, "invalid oneharness domain put options"):
                await client.domain_put({**options, "source": {"kind": "path", "path": ""}})
            for source_value in [
                {"kind": "path", "path": str(source), "input": "ignored"},
                {"kind": "stdin"},
            ]:
                with self.assertRaisesRegex(ContractError, "invalid oneharness domain put options"):
                    # cast: deliberately bypass static checks to test invalid external options.
                    await client.domain_put(
                        cast("DomainPutOptions", {**options, "source": source_value})
                    )

    async def test_domain_administration_round_trip_and_refuses_overwrite(self) -> None:
        directory = scratch(self, "domain-sdk")
        with without_ambient_overrides():
            # Short, under `/tmp` on unix: a sealed Claude Code turn binds its
            # sandbox socket inside the live area, within a `sun_path` budget.
            root = control_scratch(self, "d") / "s"
            config = directory / "domain.toml"
            config.write_text(
                f"[domains.hidden]\nroot = '{root}'\nkey = {{ file = '{directory / 'key'}' }}\n",
                encoding="utf-8",
            )
            client = OneHarness(executable=str(BINARY))
            options: DomainOptions = {"name": "hidden", "config": [str(config)]}
            self.assertEqual(
                await client.domain_init(options), {"domain": "hidden", "initialized": True}
            )
            self.assertEqual((await client.domain_show(options))["root"], str(root))
            self.assertEqual(await client.domain_audit(options), [])
            with self.assertRaisesRegex(
                OneHarnessProcessError, "confidentiality domain operation failed"
            ):
                await client.domain_init(options)
            self.assertEqual(await client.domain_audit(options), [])

            # Export: a check that passes unless the content of the request it
            # reads on stdin holds `reject` or its `history_ids` name
            # `blocked-id`, and prints what the verdict must never carry. It
            # runs on this interpreter, so the journey needs no shell.
            check = [
                sys.executable,
                "-c",
                "import json, sys; request = json.load(sys.stdin); print('check-output-marker'); "
                "sys.exit(1 if 'reject' in json.dumps(request['content']) "
                "or 'blocked-id' in request['history_ids'] else 0)",
            ]
            config.write_text(
                f"[domains.hidden]\nroot = '{root}'\nkey = {{ file = '{directory / 'key'}' }}\n"
                f"[[domains.hidden.export.note]]\nname = 'scan'\ncommand = {json.dumps(check)}\n",
                encoding="utf-8",
            )
            exported = await client.domain_export(
                {
                    "domain": "hidden",
                    "kind": "note",
                    "content": {"text": "fine"},
                    "config": [str(config)],
                }
            )
            self.assertEqual(
                exported, {"verdict": "pass", "checks": [{"name": "scan", "verdict": "pass"}]}
            )
            # A fail is the answer, with the check's output nowhere in it.
            failed = await client.domain_export(
                {
                    "domain": "hidden",
                    "kind": "note",
                    "content": ["reject"],
                    "config": [str(config)],
                }
            )
            self.assertEqual(
                failed, {"verdict": "fail", "checks": [{"name": "scan", "verdict": "fail"}]}
            )
            # The history ids reach the check as the request's `history_ids`:
            # the same content passes beside an id the check accepts and fails
            # beside the one it rejects.
            for history_ids, verdict in ((["an-id"], "pass"), (["an-id", "blocked-id"], "fail")):
                named = await client.domain_export(
                    {
                        "domain": "hidden",
                        "kind": "note",
                        "content": {"text": "fine"},
                        "history_ids": history_ids,
                        "config": [str(config)],
                    }
                )
                self.assertEqual(
                    named, {"verdict": verdict, "checks": [{"name": "scan", "verdict": verdict}]}
                )
            undeclared = await client.domain_export(
                {"domain": "hidden", "kind": "undeclared", "content": 1, "config": [str(config)]}
            )
            self.assertEqual(undeclared, {"verdict": "fail", "checks": []})
            # An error is neither verdict: outside a live area there is no ledger.
            with self.assertRaisesRegex(OneHarnessProcessError, "needs a live area of this domain"):
                await client.domain_export(
                    {
                        "domain": "hidden",
                        "kind": "note",
                        "content": 1,
                        "live_history": True,
                        "config": [str(config)],
                    }
                )
            config.write_text(
                f"domain = 'hidden'\n[domains.hidden]\nroot = '{root}'\nbilling = 'api-key'\nkey = {{file = '{directory / 'key'}'}}\n"
                "[harness.claude-code.variant.cleared]\nbilling = 'api-key'\ncleared_domains = ['hidden']\n",
                encoding="utf-8",
            )
            # A sealed run works only inside a live area of its domain: one
            # `domain exec` holds open while its command waits on stdin.
            holder = await asyncio.create_subprocess_exec(
                str(BINARY),
                "domain",
                "exec",
                "hidden",
                "--config",
                str(config),
                "--",
                sys.executable,
                "-c",
                "import os, sys; print(os.environ['_ONEHARNESS_DOMAIN_LIVE'], flush=True); "
                "sys.stdin.read()",
                stdin=asyncio.subprocess.PIPE,
                stdout=asyncio.subprocess.PIPE,
            )
            assert holder.stdin is not None and holder.stdout is not None
            live = (await holder.stdout.readline()).decode().strip()
            runner = OneHarness(
                executable=str(BINARY),
                env={
                    "_ONEHARNESS_DOMAIN_LIVE": live,
                    # A sealed Claude Code turn spawns only a release that
                    # names a sandbox-capable version.
                    "MOCK_CLAUDE_VERSION": "2.1.337",
                    "ANTHROPIC_API_KEY": "synthetic-key",
                    "MOCK_BILLING_ACCOUNT": json.dumps(
                        {
                            "apiKeySource": "ANTHROPIC_API_KEY",
                            "apiProvider": "firstParty",
                            "tokenSource": "none",
                        }
                    ),
                },
            )
            # A decrypting read is made only from inside the domain.
            member = OneHarness(executable=str(BINARY), env={"ONEHARNESS_DOMAIN": "hidden"})
            unavailable = OneHarness(executable=str(directory / "missing-cli"))
            for malformed in [
                {"domain": "Bad Domain", "session": "session"},
                {"domain": "hidden", "session": ""},
                {"domain": "hidden", "session": "../escape"},
                {"domain": "hidden", "session": "session", "last": True},
            ]:
                with self.assertRaisesRegex(ContractError, "invalid oneharness history options"):
                    await unavailable.history(malformed)
            lookup: DomainHistoryLookup = {
                "domain": "hidden",
                "session": "missing",
                "config": [str(config)],
            }
            with self.assertRaises(OneHarnessProcessError):
                await member.history(lookup)
            pointer = directory / "pointer"
            await runner.run(
                {
                    "prompt": "domain-sdk-prompt",
                    "harnesses": ["claude-code:cleared"],
                    "config": [str(config)],
                    "history": True,
                    "history_dir": str(directory / "shared"),
                    "history_pointer_file": str(pointer),
                    "bins": {"claude-code": str(MOCK)},
                    "timeout_seconds": 5,
                    "cwd": live,
                    "env": {"MOCK_STDOUT": '{"type":"result","result":"domain-sdk-reply"}'},
                }
            )
            holder.stdin.close()
            self.assertEqual(await holder.wait(), 0)
            lookup["session"] = json.loads(pointer.read_text(encoding="utf-8"))["history_id"]
            with self.assertRaises(OneHarnessProcessError):
                await runner.history(lookup)
            archive = await member.history(lookup)
            # Returning the archive as text is the manifest's declaration, not a
            # rule of this client: the form `domain` selects is declared there.
            self.assertEqual(
                _CAPABILITIES["history"]["alternate"],
                {
                    "when": "domain",
                    "options": "domain_history_lookup",
                    "output": None,
                    "stdout": "text",
                },
            )
            self.assertIsInstance(archive, str)
            self.assertIn("domain-sdk-prompt", archive)
            self.assertIn("domain-sdk-reply", archive)
            self.assertTrue(
                any(
                    entry["reader"] == "oneharness history show"
                    for entry in await runner.domain_audit(options)
                )
            )

    def client(self) -> OneHarness:
        """Return a hermetic client for the real development binary."""
        return OneHarness(executable=str(BINARY), env={"ONEHARNESS_NO_CONFIG": "1"})

    def test_variant_composed_id_is_a_typed_run_input(self) -> None:
        value = {
            "prompt": "typed variant",
            "harnesses": ["codex:apikey"],
        }
        self.assertEqual(_validate("run_options", value, "variant options"), value)

    async def test_run_mock_uses_shipped_responder(self) -> None:
        report = await self.client().run_mock(
            "claude-code",
            {"prompt": "deterministic", "mode": "bypass"},
            {"stdout": '{"result":"python mock"}', "exit_code": 0, "latency_ms": 1},
        )
        self.assertEqual(report["results"][0]["text"], "python mock")

    async def test_run_delivers_required_skills_and_reports_them(self) -> None:
        """``require_skills`` reaches the CLI: the skill is delivered and recorded."""
        repo = scratch(self, "required-skills")
        (repo / ".git").mkdir()
        skill = repo / ".agents" / "skills" / "deploy"
        skill.mkdir(parents=True)
        (skill / "SKILL.md").write_text("DEPLOY-INSTRUCTION: say SHIPPED.\n", encoding="utf-8")
        log = repo / "invocations.jsonl"
        report = await self.client().run(
            {
                "prompt": "status?",
                "harnesses": ["codex"],
                "mode": "bypass",
                "cwd": str(repo),
                "require_skills": ["deploy"],
                "env": {"MOCK_INVOCATION_LOG": str(log)},
                "bins": {"codex": str(MOCK)},
            }
        )
        record = report["results"][0]["skills"][0]
        self.assertEqual(record["name"], "deploy")
        self.assertEqual(record["delivery"], "prompt")
        # Resolved on both sides: macOS's temp dir is a link (`/var` to
        # `/private/var`) the CLI may report either side of.
        self.assertEqual(Path(record["skill_md"]).resolve(), (skill / "SKILL.md").resolve())
        self.assertIn("DEPLOY-INSTRUCTION", log.read_text(encoding="utf-8"))
        with self.assertRaisesRegex(OneHarnessProcessError, "skill `absent` was not found"):
            await self.client().run(
                {
                    "prompt": "status?",
                    "harnesses": ["codex"],
                    "cwd": str(repo),
                    "require_skills": ["absent"],
                    "bins": {"codex": str(MOCK)},
                }
            )

    def fixture(self, mode: str) -> OneHarness:
        """Return an external fixture process for malformed-contract tests."""
        return OneHarness(
            executable=sys.executable,
            executable_args=(str(FIXTURE),),
            env={"PYTHON_SDK_FIXTURE_MODE": mode},
        )

    def test_generated_validators_match_the_shared_sdk_acceptance_matrix(self) -> None:
        """Keep Python acceptance identical to the Rust and Node contracts."""
        self.assertGreater(len(CONTRACT_MATRIX["cases"]), 0)
        for fixture in CONTRACT_MATRIX["cases"]:
            root = fixture["root"]
            value = python_input(root, fixture["value"])
            with self.subTest(case=fixture["name"]):
                if fixture["accepted"]:
                    self.assertEqual(_validate(root, value, "shared SDK fixture"), value)
                else:
                    with self.assertRaises(ContractError):
                        _validate(root, value, "shared SDK fixture")

    async def test_run_list_detect_and_history_cross_the_cli_boundary(self) -> None:
        """Cover every bounded method with observable real CLI behavior."""
        history_dir = str(scratch(self, "history"))
        client = self.client()
        report = await client.run(
            {
                "prompt": "python sdk boundary",
                "harnesses": ["codex"],
                "mode": "bypass",
                "history": True,
                "history_name": "python-session",
                "history_dir": history_dir,
                "history_labels": {"graph": "release"},
                "events": True,
                "timeout_seconds": 30,
                "env": {"MOCK_STDOUT": HISTORY_TRACE},
                "bins": {"codex": str(MOCK)},
            }
        )
        self.assertEqual(report["results"][0]["text"], "hello from python")
        self.assertIsNone(report["results"][0]["usage"]["input_tokens"])

        listed = await client.list()
        self.assertIn("claude-code", {item["id"] for item in listed})
        detected = await client.detect(("claude-code",))
        self.assertEqual(detected[0]["id"], "claude-code")

        records = await client.history(
            {
                "session": "python-session",
                "project": str(ROOT),
                "history_dir": history_dir,
            }
        )
        self.assertEqual(records[0]["labels"], {"graph": "release"})
        exact = await client.history(
            {"session": records[0]["history_id"], "history_dir": history_dir}
        )
        self.assertEqual(len(exact), 1)
        self.assertEqual(exact[0]["history_id"], records[0]["history_id"])
        sessions = await client.history_list({"history_dir": history_dir, "all_projects": True})
        self.assertEqual(sessions[0]["name"], "python-session")
        project_sessions = await client.history_list(
            {"history_dir": history_dir, "project": str(ROOT)}
        )
        self.assertEqual(project_sessions[0]["name"], "python-session")

        await client.run(
            {
                "prompt": "python history without timing",
                "harnesses": ["claude-code"],
                "history": True,
                "history_name": "python-session-unmeasured",
                "history_dir": history_dir,
                "env": {"MOCK_STDOUT": '{"type":"result","result":"done"}'},
                "bins": {"claude-code": str(MOCK)},
            }
        )
        unmeasured = await client.history(
            {"session": "python-session-unmeasured", "history_dir": history_dir}
        )
        self.assertEqual(unmeasured[0]["schema_version"], "1.1")
        self.assertNotIn("model_ms", unmeasured[0])
        unmeasured_event = json.loads(json.dumps(unmeasured[0]))
        unmeasured_event["events"] = [
            {
                "kind": "tool_call",
                "name": "shell",
                "input": {},
                "output": None,
                "index": 0,
                "tool_call_id": "unmeasured-call",
            }
        ]
        self.assertEqual(
            _validate("history_record", unmeasured_event, "history record"),
            unmeasured_event,
        )
        unmeasured_event["events"][0]["started_at"] = "2026-07-19T00:00:00Z"
        with self.assertRaises(ContractError):
            _validate("history_record", unmeasured_event, "history record")

        resumed = await client.run(
            {
                "prompt": "fork from python",
                "harnesses": ["claude-code"],
                "mode": "bypass",
                "resume": "python-sdk-session",
                "fork": True,
                "bins": {"claude-code": str(MOCK)},
            }
        )
        self.assertEqual(resumed["results"][0]["status"], "ok")

    async def test_run_stream_validates_each_envelope(self) -> None:
        """Yield normalized events followed by the complete report."""
        envelopes = []
        async for envelope in self.client().run_stream(
            {
                "prompt": "python stream",
                "harnesses": ["opencode"],
                "mode": "bypass",
                "env": {
                    "MOCK_STDOUT": "\n".join(
                        (
                            '{"type":"tool_use","part":{"type":"tool","tool":"bash","state":{"input":{"command":"echo hi"}}}}',
                            '{"type":"text","part":{"type":"text","text":"stream done"}}',
                        )
                    )
                },
                "bins": {"opencode": str(MOCK)},
            }
        ):
            envelopes.append(envelope)
        self.assertEqual([item["type"] for item in envelopes], ["event", "event", "result"])
        self.assertEqual(envelopes[0]["event"]["name"], "bash")
        self.assertEqual(envelopes[1]["event"]["kind"], "message")
        self.assertEqual(envelopes[1]["event"]["output"], "stream done")
        self.assertEqual(envelopes[2]["report"]["results"][0]["text"], "stream done")

    async def test_run_stream_cancellation_terminates_the_subprocess(self) -> None:
        """Closing early prevents the provider fixture from completing its stream."""
        directory = scratch(self, "cancel")
        log = directory / "mock.log"
        stream = self.client().run_stream(
            {
                "prompt": "stop after one action",
                "harnesses": ["opencode"],
                "mode": "bypass",
                "env": {
                    "MOCK_LOG_FILE": str(log),
                    "MOCK_STREAM_DELAY_MS": "500",
                    "MOCK_STDOUT": "\n".join(
                        (
                            '{"type":"tool_use","part":{"type":"tool","tool":"first","state":{"input":{}}}}',
                            '{"type":"tool_use","part":{"type":"tool","tool":"second","state":{"input":{}}}}',
                            '{"type":"tool_use","part":{"type":"tool","tool":"third","state":{"input":{}}}}',
                        )
                    ),
                },
                "bins": {"opencode": str(MOCK)},
            }
        )
        first = await stream.__anext__()
        self.assertEqual(first["event"]["name"], "first")
        assert isinstance(stream, AsyncGenerator)
        await stream.aclose()
        await asyncio.sleep(0.7)
        self.assertNotIn("COMPLETE", log.read_text(encoding="utf-8"))

    async def test_history_shows_a_streamed_session_still_in_flight(self) -> None:
        """A session whose run has not finished reads as its events so far."""
        history_dir = str(scratch(self, "in-flight"))
        client = self.client()
        # The events land first; the filler lines hold the run open long after
        # them, so the lookup below reads a session with no closing record yet.
        trace = (
            '{"type":"thread.started","thread_id":"in-flight-thread"}',
            '{"type":"item.completed","item":{"id":"r1","type":"reasoning","text":"weighing it"}}',
            '{"type":"item.started","item":{"id":"c1","type":"command_execution",'
            '"command":"echo hi","status":"in_progress"}}',
            '{"type":"item.completed","item":{"id":"c1","type":"command_execution",'
            '"command":"echo hi","aggregated_output":"hi","exit_code":0,"status":"completed"}}',
            '{"type":"item.completed","item":{"id":"m1","type":"agent_message","text":"still going"}}',
            *(['{"type":"turn.progress"}'] * 40),
            '{"type":"turn.completed"}',
        )
        stream = client.run_stream(
            {
                "prompt": "in flight",
                "harnesses": ["codex"],
                "mode": "bypass",
                "history": True,
                "history_name": "python-in-flight",
                "history_dir": history_dir,
                "env": {"MOCK_STREAM_DELAY_MS": "300", "MOCK_STDOUT": "\n".join(trace)},
                "bins": {"codex": str(MOCK)},
            }
        )
        try:
            streamed: list[str] = []
            while "message" not in streamed:
                envelope = await stream.__anext__()
                if envelope["type"] == "event":
                    streamed.append(envelope["event"]["kind"])

            entries = await client.history(
                {"session": "python-in-flight", "history_dir": history_dir}
            )
            self.assertEqual(len(entries), 1)
            entry = entries[0]
            self.assertEqual(entry["type"], "incomplete")
            self.assertEqual(entry["harness"], "codex")
            self.assertRegex(entry["run_id"], r"^[0-9a-f-]{36}$")
            self.assertEqual(
                [event["kind"] for event in entry["events"]],
                ["reasoning", "tool_call", "message"],
            )
            self.assertEqual(entry["events"][1]["input"]["command"], "echo hi")
            self.assertEqual(entry["events"][2]["output"], "still going")
        finally:
            # `run_stream` is typed as an `AsyncIterator`, which declares no
            # `aclose`; the generator it returns has one, and closing it ends
            # the still-running subprocess.
            assert isinstance(stream, AsyncGenerator)
            await stream.aclose()

    async def test_history_watch_filters_records_and_closes(self) -> None:
        """Resume after one record and filter later records without duplication."""
        history_dir = str(scratch(self, "watch"))
        client = self.client()
        records: list[Any] = []
        for name, prompt, graph in (
            ("cursor-record", "cursor record", "release"),
            ("filtered-record", "filtered record", "other"),
            ("resumed-record", "resumed record", "release"),
        ):
            await client.run(
                {
                    "prompt": prompt,
                    "harnesses": ["codex"],
                    "mode": "bypass",
                    "history": True,
                    "history_name": name,
                    "history_dir": history_dir,
                    "history_labels": {"graph": graph, "task": "python"},
                    "env": {"MOCK_STDOUT": HISTORY_TRACE},
                    "bins": {"codex": str(MOCK)},
                }
            )
            records.extend(await client.history({"session": name, "history_dir": history_dir}))
        watch = client.history_watch(
            {
                "after": records[0]["history_id"],
                "all_projects": True,
                "history_dir": history_dir,
                "labels": {"graph": "release", "task": "python"},
            }
        )
        envelope = await watch.__anext__()
        self.assertEqual(envelope["record"]["prompt"], "resumed record")
        self.assertEqual(envelope["record"]["history_id"], records[2]["history_id"])
        self.assertNotEqual(envelope["record"]["history_id"], records[0]["history_id"])
        assert isinstance(watch, AsyncGenerator)
        await watch.aclose()

    async def test_history_lookup_and_watch_read_exactly_the_window_named(self) -> None:
        """Find a dated record inside its lookup or watch window and never outside it."""
        client = self.client()

        async def record_today(history_dir: str, name: str) -> RunReport:
            return await client.run(
                {
                    "prompt": name,
                    "harnesses": ["codex"],
                    "mode": "bypass",
                    "history": True,
                    "history_name": name,
                    "history_dir": history_dir,
                    "env": {"MOCK_STDOUT": HISTORY_TRACE},
                    "bins": {"codex": str(MOCK)},
                }
            )

        # One real run supplies the closing line every dated fixture copies, so
        # only the id, name and timestamp this test turns on are hand-set.
        template = await record_today(str(scratch(self, "window-template")), "template")
        template_file = Path(template["history_file"])
        # cast: `json.loads` returns Any; every history line is a JSON object,
        # which the `["type"]` read selecting this one already relied on.
        line = cast(
            "dict[str, object]",
            next(
                json.loads(candidate)
                for candidate in template_file.read_text(encoding="utf-8").splitlines()
                if json.loads(candidate)["type"] == "run"
            ),
        )
        history_dir = str(scratch(self, "window"))
        slug = template_file.parent.name
        (Path(history_dir) / slug).mkdir()

        def record_at(name: str, day: str, seq: int) -> tuple[dict[str, object], str]:
            # A UUIDv7 minted at `day`, so the dated index files it under that date.
            instant = datetime.strptime(day, "%Y-%m-%d").replace(tzinfo=timezone.utc)
            hex_ms = f"{int(instant.timestamp() * 1000):012x}"
            stem = f"{name}-{day.replace('-', '')}T000000Z-00000{seq}"
            record = {
                **line,
                "history_id": f"{hex_ms[:8]}-{hex_ms[8:]}-7000-8000-00000000000{seq}",
                "session": stem,
                "name": name,
                "prompt": name,
                "timestamp": f"{day}T00:00:00Z",
            }
            (Path(history_dir) / slug / f"{stem}.jsonl").write_text(
                json.dumps(record) + "\n", encoding="utf-8"
            )
            return record, f"{slug}/{stem}.jsonl"

        # Two runs on dates of their own, both older than the default 7 days,
        # and one two UTC days ago: inside the default week and a 3-day window,
        # outside a 2-day one...
        record_at("win-a", "2020-01-05", 1)
        record_at("win-b", "2020-01-15", 2)
        now = datetime.now(timezone.utc)
        today = now.strftime("%Y-%m-%d")
        record_at("win-recent", (now - timedelta(days=2)).strftime("%Y-%m-%d"), 4)
        reindexed = await client.history_reindex({"history_dir": history_dir})
        self.assertEqual(reindexed["entries_added"], 3)
        # ...and the newest one known only to the legacy index an older core
        # kept, which only the all-time window reads.
        legacy, legacy_path = record_at("win-c", "2020-02-01", 3)
        legacy_record = {key: value for key, value in legacy.items() if key != "type"}
        (Path(history_dir) / ".index.jsonl").write_text(
            json.dumps({"session_path": legacy_path, "record": legacy_record}) + "\n",
            encoding="utf-8",
        )

        def since(date: str) -> dict[str, object]:
            return {"since": date}

        def recent(days: int) -> dict[str, object]:
            return {"recent": {"days": days}}

        lookups: list[tuple[HistoryLookup, Optional[str]]] = [
            # By name: a `since` window reads from its date on, inclusive, and
            # never the legacy index; a `recent` one the last N UTC days, today
            # included; the default window (the last 7) reaches no 2020 date.
            ({"session": "win-a", "history_dir": history_dir}, None),
            ({"session": "win-recent", "history_dir": history_dir}, "win-recent"),
            (
                {"session": "win-a", "history_dir": history_dir, "window": since("2020-01-05")},
                "win-a",
            ),
            ({"session": "win-a", "history_dir": history_dir, "window": since("2020-01-06")}, None),
            (
                {"session": "win-b", "history_dir": history_dir, "window": since("2020-01-06")},
                "win-b",
            ),
            ({"session": "win-c", "history_dir": history_dir, "window": since("2020-01-01")}, None),
            (
                {"session": "win-recent", "history_dir": history_dir, "window": recent(3)},
                "win-recent",
            ),
            ({"session": "win-recent", "history_dir": history_dir, "window": recent(2)}, None),
            ({"session": "win-b", "history_dir": history_dir, "window": recent(3)}, None),
            ({"session": "win-a", "history_dir": history_dir, "window": "allTime"}, "win-a"),
            ({"session": "win-c", "history_dir": history_dir, "window": "allTime"}, "win-c"),
            # By last: the newest session inside the window, never beyond it.
            ({"last": True, "history_dir": history_dir}, "win-recent"),
            (
                {"last": True, "history_dir": history_dir, "window": since("2020-01-01")},
                "win-recent",
            ),
            ({"last": True, "history_dir": history_dir, "window": since(today)}, None),
            ({"last": True, "history_dir": history_dir, "window": recent(3)}, "win-recent"),
            ({"last": True, "history_dir": history_dir, "window": recent(2)}, None),
            ({"last": True, "history_dir": history_dir, "window": "allTime"}, "win-recent"),
        ]
        for lookup, expected in lookups:
            with self.subTest(lookup=lookup):
                found: Optional[str] = None
                try:
                    name = (await client.history(lookup))[0]["name"]
                    assert isinstance(name, str)
                    found = name
                except HistoryNotFoundError:
                    pass
                self.assertEqual(found, expected)

        # A run recorded now lands in today's segment: what every watch window
        # reaches, and so the proof a window opened at all.
        await record_today(history_dir, "win-today")
        # A watch emits its whole opening read before anything newer, so a run
        # recorded once the first record arrives marks where that read ended:
        # what came before it is exactly the range the window read.
        windows: list[tuple[HistoryWatchOptions, list[str]]] = [
            ({}, ["win-today"]),
            ({"window": recent(1)}, ["win-today"]),
            ({"window": recent(3)}, ["win-recent", "win-today"]),
            ({"window": since("2020-01-06")}, ["win-b", "win-recent", "win-today"]),
            ({"window": "allTime"}, ["win-a", "win-b", "win-c", "win-recent", "win-today"]),
        ]
        for index, (options, names) in enumerate(windows):
            # A session name is recorded as a lowercase slug, so the marker is one.
            marker = f"end-{index}"
            watch = client.history_watch(
                {**options, "all_projects": True, "history_dir": history_dir}
            )
            seen: list[str] = []
            marked = False
            try:
                async for envelope in watch:
                    name = envelope["record"]["name"]
                    if name == marker:
                        break
                    # An earlier window's marker is today's too; it is not a fixture.
                    if not name.startswith("end-"):
                        seen.append(name)
                    if not marked:
                        marked = True
                        await record_today(history_dir, marker)
            finally:
                # The client builds its iterator as an async generator; asserting
                # that narrows the type to one `aclose` is declared on.
                assert isinstance(watch, AsyncGenerator)
                await watch.aclose()
            self.assertEqual(sorted(seen), names, options)

    async def test_history_label_precedence_crosses_the_cli_boundary(self) -> None:
        """Apply CLI labels over environment and project configuration."""
        directory = scratch(self, "labels")
        project = directory / "project"
        project.mkdir()
        (project / "oneharness.toml").write_text(
            'history_labels = { graph = "project", project = "kept" }\n', encoding="utf-8"
        )
        user_config = directory / "user.toml"
        user_config.write_text("", encoding="utf-8")
        history_dir = str(directory / "history")
        client = OneHarness(
            executable=str(BINARY),
            env={
                "ONEHARNESS_CONFIG": str(user_config),
                "ONEHARNESS_HISTORY_LABELS": "graph=environment,env=kept",
                "ONEHARNESS_NO_CONFIG": "0",
            },
        )
        await client.run(
            {
                "prompt": "label precedence",
                "cwd": str(project),
                "harnesses": ["codex"],
                "mode": "bypass",
                "history": True,
                "history_name": "label-precedence",
                "history_dir": history_dir,
                "history_labels": {"graph": "cli", "cli": "kept"},
                "env": {"MOCK_STDOUT": HISTORY_TRACE},
                "bins": {"codex": str(MOCK)},
            }
        )
        records = await client.history(
            {
                "session": "label-precedence",
                "all_projects": True,
                "history_dir": history_dir,
            }
        )
        self.assertEqual(
            records[0]["labels"],
            {"cli": "kept", "env": "kept", "graph": "cli", "project": "kept"},
        )

    async def test_missing_history_raises_the_typed_error(self) -> None:
        """Map both bounded lookups and missing watch cursors to one error type."""
        history_dir = str(scratch(self, "missing"))
        client = self.client()
        with self.assertRaises(HistoryNotFoundError):
            await client.history({"session": "missing", "history_dir": history_dir})
        watch = client.history_watch(
            {
                "after": "00000000-0000-7000-8000-000000000000",
                "all_projects": True,
                "history_dir": history_dir,
            }
        )
        with self.assertRaises(HistoryNotFoundError):
            await watch.__anext__()

    async def test_inputs_are_strict_before_spawning(self) -> None:
        """Reject unknown and malformed fields without reaching a missing binary."""
        # cast: each `cast("Any", ...)` in this test hands a method the input its
        # typed options forbid, since the runtime refusal is what is under test.
        client = OneHarness(executable=str(ROOT / "missing-oneharness"))
        with self.assertRaisesRegex(ContractError, "invalid oneharness run options"):
            await client.run(cast("Any", {"prompt": "typo", "harneses": ["codex"]}))
        with self.assertRaisesRegex(ContractError, "invalid oneharness history options"):
            await client.history(cast("Any", {}))
        # Not a mapping at all: refused by the same validator, never by the
        # dispatch that asks a lookup which arm it is.
        for shapeless in [None, 3, "session", ["domain"]]:
            with self.assertRaisesRegex(ContractError, "invalid oneharness history options"):
                await client.history(cast("Any", shapeless))
        with self.assertRaisesRegex(ContractError, "invalid oneharness history list options"):
            await client.history_list(cast("Any", {"all_project": True}))
        # A `since` window is a real calendar date, as the CLI parses it, and a
        # window is one value: a since-date beside a day count, an empty day
        # count, or the separate keys a window replaced, are refused. Each is
        # typed as the plain JSON it is and cast only at the call, since the
        # point is to pass `history_list` what its typed options forbid.
        bad_windows: list[dict[str, object]] = [
            {"window": {"since": "2026-02-30"}},
            {"window": {"since": "2026-01-01\n"}},
            {"window": {"since": "2026-01-01", "recent": {"days": 3}}},
            {"window": {"recent": {"days": 0}}},
            {"window": "all_time"},
            {"since": "2026-01-01"},
            {"all_time": True},
        ]
        for bad in bad_windows:
            with (
                self.subTest(bad=bad),
                self.assertRaisesRegex(ContractError, "invalid oneharness history list options"),
            ):
                await client.history_list(cast("Any", bad))
        with self.assertRaisesRegex(ContractError, "invalid oneharness history watch options"):
            client.history_watch(cast("Any", {"all_project": True}))
        with self.assertRaisesRegex(ContractError, "invalid oneharness detect options"):
            await client.detect(cast("Any", "codex"))
        with self.assertRaisesRegex(ContractError, "invalid mock harness"):
            await client.run_mock("", {"prompt": "no harness"})
        with self.assertRaisesRegex(ContractError, "invalid oneharness gate options"):
            await client.gate(cast("Any", {"harness": "claude-code"}))
        with self.assertRaisesRegex(ContractError, "invalid oneharness mock options"):
            await client.mock(cast("Any", {"event": "{}"}))
        with self.assertRaisesRegex(ContractError, "invalid oneharness interrupt options"):
            await client.interrupt(cast("Any", {}))

    async def test_malformed_external_contracts_are_rejected(self) -> None:
        """Validate bounded values and every stream line from an external process."""
        cases = (
            ("run", self.fixture("run").run({"prompt": "bad"})),
            ("history", self.fixture("history").history({"last": True})),
            ("history list", self.fixture("history-list").history_list()),
            ("list", self.fixture("list").list()),
            ("detect", self.fixture("detect").detect()),
        )
        for label, operation in cases:
            with self.subTest(label=label), self.assertRaises(ContractError):
                await operation

        with self.assertRaises(ContractError):
            await self.fixture("run-stream").run_stream({"prompt": "bad"}).__anext__()
        with self.assertRaises(ContractError):
            await self.fixture("history-watch").history_watch().__anext__()

        with self.assertRaisesRegex(OneHarnessProcessError, "fixture process failed"):
            await self.fixture("process-error").list()
        with self.assertRaisesRegex(ContractError, "returned invalid JSON"):
            await self.fixture("invalid-json").list()
        with self.assertRaisesRegex(OneHarnessProcessError, "fixture invalid response"):
            await self.fixture("invalid-json-nonzero").run({"prompt": "bad"})
        with self.assertRaisesRegex(ContractError, "invalid JSON"):
            await self.fixture("invalid-json-stream").run_stream({"prompt": "bad"}).__anext__()

    async def test_default_executable_is_resolved_from_path(self) -> None:
        """The package default executes an installed oneharness command."""
        directory = scratch(self, "path")
        installed = directory / f"oneharness{SUFFIX}"
        try:
            installed.symlink_to(BINARY)
        except OSError:
            self.skipTest("creating an executable symlink is unavailable")
        old_path = os.environ.get("PATH")
        os.environ["PATH"] = os.pathsep.join((str(directory), old_path or ""))
        try:
            listed = await OneHarness(env={"ONEHARNESS_NO_CONFIG": "1"}).list()
        finally:
            if old_path is None:
                os.environ.pop("PATH", None)
            else:
                os.environ["PATH"] = old_path
        self.assertIn("codex", {item["id"] for item in listed})

    def layered(self, project: Path) -> OneHarness:
        """Return a client that reads config files but only the ones under test.

        `no_config` cannot be used here — the verbs under test are about the
        layering — so the machine's own user config is displaced by an empty
        file instead, leaving the project layer as the only one with content.
        """
        empty = project / "user.toml"
        empty.write_text("", encoding="utf-8")
        return OneHarness(
            executable=str(BINARY),
            env={"ONEHARNESS_NO_CONFIG": "0", "ONEHARNESS_CONFIG": str(empty)},
        )

    async def test_config_reports_the_layered_values_and_their_sources(self) -> None:
        """Attribute a project-file value to the file it came from."""
        project = scratch(self, "config")
        (project / "oneharness.toml").write_text(
            'harnesses = ["codex"]\nmode = "bypass"\n'
            '[sync.harness.claude-code]\ndenied_tools = ["Bash(rm:*)"]\n',
            encoding="utf-8",
        )
        with without_ambient_overrides():
            report = await self.layered(project).config({"cwd": str(project)})
        self.assertEqual(report["harnesses"]["value"], ["codex"])
        self.assertIn("oneharness.toml", report["harnesses"]["source"])
        self.assertEqual(report["mode"]["value"], "bypass")
        denied = report["sync"]["harness"]["claude-code"]["denied_tools"]
        self.assertEqual(denied["value"], ["Bash(rm:*)"])
        self.assertIn("oneharness.toml", denied["source"])
        self.assertIsNone(report["allowed_tools"]["value"])

    async def test_config_layers_each_path_as_its_own_config_later_winning(self) -> None:
        """Pass each config path as its own `--config`, a later file winning."""
        directory = scratch(self, "config-layers")
        defaults = directory / "defaults.toml"
        user = directory / "user-layer.toml"
        defaults.write_text('mode = "read-only"\ntimeout = 9\n', encoding="utf-8")
        user.write_text('mode = "auto"\n', encoding="utf-8")
        with without_ambient_overrides():
            report = await self.layered(directory).config(
                {"cwd": str(directory), "config": [str(defaults), str(user)]}
            )
        self.assertEqual(report["config_files"], [str(defaults), str(user)])
        self.assertEqual(report["mode"], {"value": "auto", "source": str(user)})
        self.assertEqual(report["timeout"], {"value": 9, "source": str(defaults)})

    async def test_sync_plans_then_writes_a_harness_policy_file(self) -> None:
        """Report what a check would change, write it, then change nothing."""
        project = scratch(self, "sync")
        (project / "oneharness.toml").write_text(
            '[sync]\nallowed_tools = ["Bash(echo:*)"]\n', encoding="utf-8"
        )
        client = self.layered(project)
        options: SyncOptions = {"cwd": str(project), "harnesses": ["claude-code"]}
        with without_ambient_overrides():
            # `--check` exits non-zero precisely because a file *would* change,
            # and the method has to surface that as the report rather than as a
            # raise.
            planned = await client.sync({**options, "check": True})
            self.assertEqual(self.claude(planned), "created")
            # Still `created` on the real write, which is what proves the check
            # reported the status a write would reach while writing nothing.
            self.assertEqual(self.claude(await client.sync(options)), "created")
            # Idempotent, so a second sync of the same policy changes nothing.
            self.assertEqual(self.claude(await client.sync(options)), "unchanged")

    async def test_sync_exact_holds_the_lists_to_the_source(self) -> None:
        """Under `exact`, a hand-added entry is pending, named, then removed."""
        project = scratch(self, "sync-exact")
        (project / "oneharness.toml").write_text(
            '[sync]\nallowed_tools = ["Bash(echo:*)"]\n', encoding="utf-8"
        )
        (project / ".claude").mkdir()
        settings = project / ".claude" / "settings.json"
        settings.write_text('{"permissions":{"allow":["Bash(curl:*)"]}}\n', encoding="utf-8")
        client = self.layered(project)
        cwd = str(project)
        with without_ambient_overrides():
            add_only = await client.sync({"cwd": cwd, "harnesses": ["claude-code"], "check": True})
            self.assertNotIn("exact", add_only)
            checked = await client.sync(
                {"cwd": cwd, "harnesses": ["claude-code"], "check": True, "exact": True}
            )
            self.assertIs(checked.get("exact"), True)
            result = checked["results"][0]
            self.assertEqual(result["status"], "updated")
            removed = [change["rule"] for change in result.get("removed_rules", [])]
            self.assertEqual(removed, ["Bash(curl:*)"])
            await client.sync({"cwd": cwd, "harnesses": ["claude-code"], "exact": True})
        written = json.loads(settings.read_text(encoding="utf-8"))
        self.assertEqual(written["permissions"]["allow"], ["Bash(echo:*)"])

    def claude(self, report: Any) -> str:
        """Return the claude-code result's status from one sync report."""
        results = [item for item in report["results"] if item["harness"] == "claude-code"]
        status = results[0]["status"]
        assert isinstance(status, str)
        return status

    def test_a_python_keyword_option_still_renders_its_cli_flag(self) -> None:
        """`sync --global` reaches argv through the `global_` public spelling.

        A TypedDict cannot declare a field called `global`, so the generator
        suffixes it; this is the proof the suffix is undone on the way out
        rather than becoming an option a caller can set and the CLI never sees.
        """
        parsed = _input("sync_options", {"global_": True}, "sync options")
        self.assertIn("--global", _capability_arguments("sync", parsed))

    async def test_a_suppression_waits_for_its_suppressor_to_render(self) -> None:
        """An option that carries nothing suppresses nothing.

        An `unless` encodes a clap conflict, and clap conflicts on a flag being
        *present*, so the test is whether the named option renders — not whether
        the value looks true. `{"all": True, "harnesses": []}` sends no
        `--harness`, so it must keep the `--all` that is the call's only
        selection; `{"system": ""}` does send `--system ""`, so it must suppress
        the `--system-file` clap refuses beside it.
        """
        client = self.client()
        registry = sorted(item["id"] for item in await client.list())
        everything = await client.run(
            {
                "prompt": "empty suppressor keeps --all",
                "all": True,
                "harnesses": [],
                "mode": "bypass",
                "print_command": True,
            }
        )
        self.assertTrue(everything["dry_run"])
        self.assertEqual(sorted(result["harness"] for result in everything["results"]), registry)

        prompt = "empty system still suppresses --system-file"
        empty_system = await client.run(
            {
                "prompt": prompt,
                "harnesses": ["codex"],
                "system": "",
                "system_file": str(Path(tempfile.gettempdir()) / "never-read.txt"),
                "mode": "bypass",
                "print_command": True,
            }
        )
        self.assertEqual(
            empty_system["results"][0]["command"],
            [
                "codex",
                "exec",
                "-c",
                "features.plugins=false",
                "-c",
                "features.apps=false",
                "-c",
                "analytics.enabled=false",
                "-c",
                'model_catalog_json="<shared model catalog>"',
                "--dangerously-bypass-approvals-and-sandbox",
                "--json",
                "-",
            ],
        )

    def test_a_preferred_pair_still_resolves_instead_of_refusing(self) -> None:
        """`{session, last}` is one request, and `--last` is what it means.

        The lookup union deliberately accepts both halves and defines them as
        "the most recent", so this is the pair the manifest annotates `prefer`.
        Refusing it the way a contradiction is refused would break the very
        lookup the suppression mechanism was written for.
        """
        parsed = _input("history_lookup", {"session": "older", "last": True}, "lookup")
        rendered = _capability_arguments("history", parsed)
        self.assertIn("--last", rendered)
        self.assertNotIn("older", rendered)

    async def test_a_contradiction_is_refused_rather_than_edited_out(self) -> None:
        """A caller who asked for two different things is told, not answered.

        `{"all": True, "harnesses": ["codex"]}` asks for every harness and for
        one harness at once. Suppression alone answers it by running `codex` — a
        paid turn on an identity nobody chose, reported as a success — so the
        manifest annotates the pair `refuse` and the call ends before a spawn.
        """
        client = self.client()
        with self.assertRaisesRegex(
            ContractError,
            r"invalid oneharness run options: `all` and `harnesses` are mutually exclusive",
        ):
            await client.run(
                {
                    "prompt": "never spawned",
                    "all": True,
                    "harnesses": ["codex"],
                    "mode": "bypass",
                    "print_command": True,
                }
            )

        # The same pair the empty-`system` suppression turns on, read from its
        # other side: two non-empty system sources are two answers to "what
        # instructs this turn", and suppression picks the file silently. Only the
        # stated choice refuses — `system: ""` still suppresses, unchanged.
        with self.assertRaisesRegex(
            ContractError,
            r"invalid oneharness run options: `system_file` and `system` are mutually "
            r"exclusive",
        ):
            await client.run(
                {
                    "prompt": "never spawned",
                    "harnesses": ["codex"],
                    "system": "be terse",
                    "system_file": str(Path(tempfile.gettempdir()) / "never-read.txt"),
                    "mode": "bypass",
                    "print_command": True,
                }
            )

        # Every refuse pair, not just the selectors: two answers to "which config
        # layers", "is this run recorded", "which project's store". The Python
        # spelling is the caller's own, not the manifest's camelCase.
        with self.assertRaisesRegex(
            ContractError, r"`config` and `no_config` are mutually exclusive"
        ):
            await client.run(
                {"prompt": "never spawned", "config": ["oneharness.toml"], "no_config": True}
            )
        with self.assertRaisesRegex(
            ContractError, r"`history` and `no_history` are mutually exclusive"
        ):
            await client.run({"prompt": "never spawned", "history": True, "no_history": True})
        with self.assertRaisesRegex(
            ContractError,
            r"invalid oneharness history list options: `project` and `all_projects` are "
            r"mutually exclusive",
        ):
            await client.history_list({"project": "somewhere", "all_projects": True})

        # The switch half is a value like any other: `False` renders nothing, so
        # there is no second answer and the call proceeds on the one it has.
        one = await client.run(
            {
                "prompt": "an unset switch contradicts nothing",
                "all": False,
                "harnesses": ["codex"],
                "mode": "bypass",
                "print_command": True,
            }
        )
        self.assertEqual([result["harness"] for result in one["results"]], ["codex"])

    async def test_init_scaffolds_a_config_and_refuses_to_clobber_it(self) -> None:
        """Write a starter file, then treat an existing one as a refusal."""
        project = scratch(self, "init")
        path = str(project / "oneharness.toml")
        client = self.client()
        self.assertEqual(await client.init({"path": path}), path)
        self.assertIn("run_mode", Path(path).read_text(encoding="utf-8"))

        with self.assertRaises(OneHarnessProcessError):
            await client.init({"path": path})
        self.assertEqual(await client.init({"path": path, "force": True}), path)

    async def test_usage_reports_an_honest_tier_for_an_unprobeable_binary(self) -> None:
        """Report a state rather than a fabricated headroom number."""
        # `oneharness-mock-harness` is a real executable answering no usage
        # protocol, so this drives the whole probe path.
        report = await self.client().usage(
            {
                "harnesses": ["claude-code"],
                "bins": {"claude-code": str(MOCK)},
                "timeout_seconds": 20,
            }
        )
        self.assertEqual(report["schema_version"], "0.1")
        claude = [item for item in report["identities"] if item["harness"] == "claude-code"]
        self.assertIn(claude[0]["availability"]["state"], {"known", "unknown", "unavailable"})

    async def test_gate_answers_a_hook_event_with_the_harness_verdict(self) -> None:
        """Deny a marked call and say an allowed one with silence."""
        client = self.client()
        blocked = await client.gate(
            {
                "harness": "claude-code",
                "deny_if_contains": "BLOCKED",
                "reason": "policy",
                "event": json.dumps(
                    {"tool_name": "Bash", "tool_input": {"command": "echo BLOCKED"}}
                ),
            }
        )
        assert blocked is not None
        self.assertEqual(json.loads(blocked)["hookSpecificOutput"]["permissionDecision"], "deny")

        # An allowed call is said with silence, so `None` is the answer rather
        # than a missing one.
        allowed = await client.gate(
            {
                "harness": "claude-code",
                "deny_if_contains": "BLOCKED",
                "event": json.dumps({"tool_name": "Bash", "tool_input": {"command": "echo fine"}}),
            }
        )
        self.assertIsNone(allowed)

    async def test_mock_applies_a_ruleset_and_spies_the_original_call(self) -> None:
        """Deny through a rules file while recording the call as observed."""
        directory = scratch(self, "mock")
        rules = directory / "rules.json"
        spy = directory / "spy.jsonl"
        rules.write_text(
            json.dumps(
                {
                    "rules": [
                        {
                            "match": {"tool": "Bash", "input": {"command": {"contains": "secret"}}},
                            "action": {"deny": {"message": "no secrets"}},
                        }
                    ]
                }
            ),
            encoding="utf-8",
        )
        verdict = await self.client().mock(
            {
                "harness": "claude-code",
                "rules": str(rules),
                "spy_file": str(spy),
                "event": json.dumps({"tool_name": "Bash", "tool_input": {"command": "cat secret"}}),
            }
        )
        assert verdict is not None
        self.assertEqual(json.loads(verdict)["hookSpecificOutput"]["permissionDecision"], "deny")
        self.assertIn("cat secret", spy.read_text(encoding="utf-8"))

    async def test_lean_options_reach_the_harness_and_compact_continues_the_fork(self) -> None:
        """Forward the lean-session options, then compact a kept session."""
        root = scratch(self, "lean")
        argv_file = root / "argv"
        client = self.client()
        await client.run(
            {
                "prompt": "hi",
                "harnesses": ["claude-code"],
                "mode": "bypass",
                "auto_compact_tokens": 90000,
                "tool_set": ["shell", "read"],
                "no_skills": True,
                "no_mcp": True,
                "system": "You are the print supervisor.",
                "replace_system": True,
                "env": {"MOCK_ARGV_FILE": str(argv_file)},
                "bins": {"claude-code": str(MOCK)},
            }
        )
        argv = argv_file.read_text(encoding="utf-8").split("\n")
        at = argv.index("--tools")
        self.assertEqual(argv[at : at + 3], ["--tools", "Bash", "Read"])
        self.assertIn("--disable-slash-commands", argv)
        self.assertIn("--strict-mcp-config", argv)
        self.assertIn("--system-prompt-file", argv)
        self.assertNotIn("--append-system-prompt-file", argv)

        store, home = str(root / "store"), str(root / "home")
        env = {"CLAUDE_CONFIG_DIR": home, "MOCK_CLAUDE_SESSIONS": "1"}
        bins = {"claude-code": str(MOCK)}

        async def turn(prompt: str) -> RunReport:
            return await client.run(
                {
                    "prompt": prompt,
                    "harnesses": ["claude-code"],
                    "mode": "bypass",
                    "session": "watch",
                    "session_dir": store,
                    "cwd": str(root),
                    "env": env,
                    "bins": bins,
                }
            )

        def compact_options(name: str) -> CompactOptions:
            return {
                "session": name,
                "session_dir": store,
                "cwd": str(root),
                "env": env,
                "bins": bins,
            }

        for prompt in ("alpha", "beta"):
            await turn(prompt)
        outcome = await client.compact(compact_options("watch"))
        self.assertEqual(outcome["status"], "completed")
        self.assertEqual(outcome["context_tokens_before"], 6809)
        after = await turn("gamma")
        self.assertEqual(after["results"][0]["text"], "context: [summary of: alpha, beta, gamma]")
        # The name continues the fork, whose one call so far is `gamma`'s.
        reader = OneHarness(
            executable=str(BINARY),
            env={"ONEHARNESS_NO_CONFIG": "1", "CLAUDE_CONFIG_DIR": home},
        )
        context = await reader.session_context(
            {"session": "watch", "session_dir": store, "cwd": str(root)}
        )
        self.assertEqual(context["status"], "resumable")
        self.assertEqual(context["token"], outcome["token"])
        self.assertEqual(context["context_tokens"], 3 + 1000 + 101)
        nobody = await reader.session_context(
            {"session": "nobody", "session_dir": store, "cwd": str(root)}
        )
        self.assertEqual(nobody["status"], "not-resumable")
        self.assertIn("no conversation is recorded", nobody["reason"])
        with self.assertRaises(OneHarnessProcessError):
            await client.compact(compact_options("nobody"))

        refusing = compact_options("watch")
        refusing["env"] = {**env, "MOCK_COMPACT_FAIL": "refuse"}
        refused = await client.compact(refusing)
        self.assertEqual(refused["status"], "failed")
        self.assertIn("Not enough messages", refused["error"])
        self.assertEqual(refused["token"], outcome["token"])

        await client.run(
            {
                "prompt": "hi",
                "harnesses": ["opencode"],
                "mode": "bypass",
                "session": "other",
                "session_dir": store,
                "cwd": str(root),
                "env": {
                    "MOCK_STDOUT": '{"type":"text","sessionID":"ses_1","part":{"type":"text","text":"ok"}}'
                },
                "bins": {"opencode": str(MOCK)},
            }
        )
        unsupported = await client.compact(
            {
                "session": "other",
                "session_dir": store,
                "cwd": str(root),
                "bins": {"opencode": str(MOCK)},
            }
        )
        self.assertEqual(unsupported["status"], "unsupported")
        self.assertIn("opencode", unsupported["error"])

    async def test_interrupt_refuses_a_session_no_run_is_serving(self) -> None:
        """Return the refusal frame instead of raising on a non-zero exit."""
        session_dir = str(control_scratch(self, "interrupt"))
        response = await self.client().interrupt(
            {"session": "no-such-session", "session_dir": session_dir}
        )
        self.assertIs(response["ok"], False)
        self.assertEqual(response["reason"], "not_running")

    async def test_history_clear_is_a_dry_run_until_confirmed(self) -> None:
        """Migrate, report what a clear would remove, then remove it."""
        history_dir = str(scratch(self, "clear"))
        client = self.client()
        await client.run(
            {
                "prompt": "history clear from python",
                "harnesses": ["codex"],
                "mode": "bypass",
                "history": True,
                "history_dir": history_dir,
                "env": {"MOCK_STDOUT": HISTORY_TRACE},
                "bins": {"codex": str(MOCK)},
            }
        )
        self.assertEqual(len(await client.history_list({"history_dir": history_dir})), 1)

        migrated = await client.history_migrate({"history_dir": history_dir})
        self.assertIsInstance(migrated["files_processed"], int)
        # The run this client recorded is already in the dated index, so a
        # reindex finds nothing to add; the windows read it back.
        reindexed = await client.history_reindex({"history_dir": history_dir})
        self.assertEqual(reindexed["entries_added"], 0)
        self.assertEqual(reindexed["files_read"], 1)
        self.assertEqual(reindexed["unreadable"], [])
        windows: list[tuple[HistoryListOptions, int]] = [
            ({"history_dir": history_dir, "window": {"since": "2000-01-01"}}, 1),
            ({"history_dir": history_dir, "window": "allTime"}, 1),
            ({"history_dir": history_dir, "window": {"since": "9999-12-31"}}, 0),
        ]
        for options, expected in windows:
            self.assertEqual(len(await client.history_list(options)), expected, options)

        dry = await client.history_clear({"history_dir": history_dir})
        self.assertIs(dry["dry_run"], True)
        self.assertEqual(dry["would_remove"], 1)
        # Nothing was removed, which the session still being listed proves.
        self.assertEqual(len(await client.history_list({"history_dir": history_dir})), 1)

        cleared = await client.history_clear({"history_dir": history_dir, "yes": True})
        self.assertIs(cleared["dry_run"], False)
        self.assertEqual(cleared["removed"], 1)
        self.assertEqual(await client.history_list({"history_dir": history_dir}), [])

    async def test_history_pointer_file_names_the_session_a_run_wrote(self) -> None:
        """Point a run at a file, then read the pointer back through the SDK."""
        directory = scratch(self, "pointers")
        history_dir = str(directory / "history")
        pointer_file = str(directory / "run" / "pointers.jsonl")
        client = self.client()
        self.assertEqual(
            await client.history_pointers({"file": pointer_file}),
            {"pointers": [], "skipped": 0},
        )
        report = await client.run(
            {
                "prompt": "pointer from python",
                "harnesses": ["codex"],
                "mode": "bypass",
                "history": True,
                "history_name": "python-pointer",
                "history_dir": history_dir,
                "history_pointer_file": pointer_file,
                "history_labels": {"graph": "sdk"},
                "env": {"MOCK_STDOUT": HISTORY_TRACE},
                "bins": {"codex": str(MOCK)},
            }
        )
        [record] = await client.history({"session": "python-pointer", "history_dir": history_dir})
        read = await client.history_pointers({"file": pointer_file})
        self.assertEqual(read["skipped"], 0)
        self.assertEqual(len(read["pointers"]), 1)
        [pointer] = read["pointers"]
        self.assertEqual(pointer["schema_version"], "1.1")
        self.assertEqual(pointer["history_id"], record["history_id"])
        self.assertEqual(pointer["history_file"], report["history_file"])
        self.assertEqual(pointer["history_session"], record["session"])
        self.assertEqual(pointer["name"], "python-pointer")
        self.assertEqual(pointer["harness"], "codex")
        self.assertEqual(pointer["harness_id"], "codex")
        self.assertNotIn("variant", pointer)
        self.assertEqual(pointer["labels"], {"graph": "sdk"})
        self.assertEqual(
            str(
                Path(pointer["history_dir"])
                / pointer["history_project"]
                / f"{pointer['history_session']}.jsonl"
            ),
            report["history_file"],
        )
        [exact] = await client.history(
            {"session": pointer["history_id"], "history_dir": history_dir}
        )
        self.assertEqual(exact["history_id"], record["history_id"])
        torn = Path(pointer_file).read_text(encoding="utf-8")
        Path(pointer_file).write_text(
            torn + '{"schema_version":"1.0","history_id":"0192', encoding="utf-8"
        )
        self.assertEqual((await client.history_pointers({"file": pointer_file}))["skipped"], 1)
        with self.assertRaises(ContractError):
            await client.history_pointers({"file": ""})

    async def test_detect_accepts_the_whole_verb_not_only_a_harness_list(self) -> None:
        """Reach the rest of `detect`'s flags through the options mapping."""
        detected = await self.client().detect({"all": True, "exclude": ["codex"]})
        identifiers = {item["id"] for item in detected}
        self.assertIn("claude-code", identifiers)
        self.assertNotIn("codex", identifiers)

    def test_every_capability_the_manifest_declares_has_a_method(self) -> None:
        """The client-side half of the coverage gate.

        `scripts/sdk-coverage.mjs` enforces this across both languages in
        `just check`; asserting it here too means a missing method fails the
        package's own suite rather than only a repo-level script.
        """
        client = self.client()
        for method in _CAPABILITIES:
            name = re.sub(r"(?<!^)(?=[A-Z])", "_", method).lower()
            self.assertTrue(callable(getattr(client, name, None)), f"{name} is missing")

    def test_every_bound_option_is_a_field_of_its_options_contract(self) -> None:
        """Reject a manifest binding no caller could ever set.

        One populated value per contract, so each validator is walked over every
        option the manifest binds rather than the handful a happy-path call
        happens to set — which is how a flag bound in Rust and absent from the
        Python contract is caught here rather than by a consumer.
        """
        for method, capability in _CAPABILITIES.items():
            root = capability["options"]
            if root is None:
                continue
            inverse = {camel: snake for snake, camel in INPUT_KEYS[root].items()}
            # Bound options, plus any the contract requires without binding —
            # `gate`/`mock` take their event on stdin rather than in argv.
            names = {binding["option"] for binding in capability["bindings"]}
            names.update(INPUT_KEYS[root][key] for key in SCHEMAS[root].get("required", []))
            # A sealed read is its own arm of the lookup union, closed to every
            # ordinary selector, so "every option at once" is two documents
            # there: the sealed arm's own fields, and everything else. Between
            # them each bound option is still walked exactly once or more.
            sealed = SCHEMAS[root].get("$defs", {}).get("DomainHistoryLookup")
            if sealed is None:
                documents = [names]
            else:
                arm = {INPUT_KEYS[root][key] for key in sealed["properties"]}
                documents = [names & arm, names - {"domain"}]
                self.assertEqual(names, documents[0] | documents[1])
            bound = {binding["option"]: binding for binding in capability["bindings"]}
            for document in documents:
                populated = {inverse.get(name, name): POPULATED[name] for name in document}
                # Every option at once is a legal *document* but not a legal
                # *call*: the manifest annotates mutually exclusive pairs
                # `refuse`, and a caller setting both halves is the
                # contradiction the client now rejects. So the contract is still
                # walked over everything, while the argv walk drops the
                # suppressed half of each refusing pair — the request the CLI
                # itself would accept.
                renderable = {
                    inverse.get(name, name): POPULATED[name]
                    for name in document
                    if not _contradicts(bound, name)
                }
                with self.subTest(method=method, options=sorted(document)):
                    self.assertEqual(_validate(root, populated, "populated options"), populated)
                    rendered = _capability_arguments(method, _input(root, renderable, "populated"))
                    self.assertEqual(rendered[: len(capability["argv"])], capability["argv"])

    async def test_additive_output_fields_are_preserved(self) -> None:
        """Accept a newer compatible CLI response without erasing its additions."""
        client = OneHarness(
            executable=sys.executable,
            executable_args=(str(FIXTURE),),
            env={
                "ONEHARNESS_NO_CONFIG": "1",
                "PYTHON_SDK_FIXTURE_MODE": "additive",
                "PYTHON_SDK_REAL_CLI": str(BINARY),
            },
        )
        listed = await client.list()
        self.assertEqual(listed[0]["future_harness_field"], 7)
        report = await client.run(
            {
                "prompt": "future CLI",
                "harnesses": ["claude-code"],
                "mode": "bypass",
                "bins": {"claude-code": str(MOCK)},
            }
        )
        self.assertEqual(report["future_output_field"], {"preserved": True})
        self.assertEqual(report["results"][0]["future_result_field"], 7)


if __name__ == "__main__":
    unittest.main()
