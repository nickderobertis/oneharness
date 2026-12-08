"""Drift tests for Rust-to-Python contract generation."""

from __future__ import annotations

import os
import shutil
import subprocess
import sys
import unittest
from pathlib import Path

from .scratch import scratch

ROOT = Path(__file__).resolve().parents[3]
SDK = ROOT / "python" / "oneharness-sdk"


class GenerationTests(unittest.TestCase):
    """Pin deterministic generated assets and actionable drift failures."""

    def test_checked_in_contracts_match_rust(self) -> None:
        """Run the generator's public check mode."""
        subprocess.run(
            [sys.executable, str(SDK / "scripts" / "generate.py"), "--check"],
            cwd=ROOT,
            check=True,
        )

    def test_missing_formatter_names_the_tool_and_repair_command(self) -> None:
        """The real generator fails usefully when its pinned formatter is absent."""
        env = os.environ.copy()
        env["PATH"] = os.pathsep.join(
            entry
            for entry in env.get("PATH", "").split(os.pathsep)
            if shutil.which("ruff", path=entry) is None
        )
        self.assertIsNone(shutil.which("ruff", path=env["PATH"]))
        completed = subprocess.run(
            [sys.executable, str(SDK / "scripts" / "generate.py"), "--check"],
            cwd=ROOT,
            env=env,
            capture_output=True,
            text=True,
            check=False,
        )
        self.assertNotEqual(completed.returncode, 0)
        self.assertIn("could not start the Python formatter", completed.stderr)
        self.assertIn("just bootstrap", completed.stderr)
        self.assertIn("just python-sdk-generate", completed.stderr)

    def test_missing_generated_file_is_reported_as_stale(self) -> None:
        """A clean checkout missing one artifact must fail without recreating it."""
        checkout = scratch(self, "generate")
        subprocess.run(
            ["git", "checkout-index", f"--prefix={checkout.as_posix()}/", "-a"],
            cwd=ROOT,
            check=True,
        )
        shutil.copytree(SDK, checkout / "python" / "oneharness-sdk", dirs_exist_ok=True)
        missing = (
            checkout
            / "python"
            / "oneharness-sdk"
            / "src"
            / "oneharness_sdk"
            / "_generated"
            / "schemas.json"
        )
        missing.unlink()
        completed = subprocess.run(
            [
                sys.executable,
                str(checkout / "python" / "oneharness-sdk" / "scripts" / "generate.py"),
                "--check",
            ],
            cwd=checkout,
            check=False,
            capture_output=True,
            text=True,
            env={**dict(os.environ), "CARGO_TARGET_DIR": str(ROOT / "target")},
        )
        self.assertEqual(completed.returncode, 1)
        self.assertIn("generated Python SDK contracts are stale", completed.stdout)
        self.assertFalse(missing.exists())


if __name__ == "__main__":
    unittest.main()
