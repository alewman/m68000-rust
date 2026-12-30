#!/usr/bin/env python3
# SPDX-License-Identifier: MIT
"""Offline tests of the scripts: python3 scripts/test_scripts.py (stdlib and bash, no cargo).

A copy of scripts/ runs in a temporary folder with small stand-ins for cargo, for Python and
for this crate's programs.
"""

from __future__ import annotations

import os
import shutil
import subprocess
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
#: A cargo that builds without doing anything.
CARGO = "#!/bin/sh\n"


class Scripts(unittest.TestCase):
    def setUp(self) -> None:
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.root = Path(folder.name)
        shutil.copytree(ROOT / "scripts", self.root / "scripts")
        self.stand_in("bin/cargo", CARGO)
        self.env = {key: value for key, value in os.environ.items()
                    if key not in ("SST_680X0", "M68000_PYTHON_COMMIT")}  # fmt: skip
        self.env["PATH"] = f"{self.root}/bin{os.pathsep}{os.environ['PATH']}"

    def stand_in(self, name: str, text: str) -> Path:
        path = self.root / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text, encoding="utf-8")
        path.chmod(0o755)
        return path

    def run_it(self, *command: object, **env: str) -> tuple[int, str]:
        done = subprocess.run([str(part) for part in command], cwd=self.root, text=True,
                              env={**self.env, **env}, stdout=subprocess.PIPE,
                              stderr=subprocess.STDOUT, timeout=50)  # fmt: skip
        return done.returncode, done.stdout

    def reference(self) -> Path:
        """A stand-in checkout."""
        root = self.root / "reference"
        self.stand_in("reference/src/m68000_python/__init__.py", "")
        self.stand_in("reference/.gitignore", "__pycache__/\n")
        self.commit(root)
        return root

    def commit(self, root: Path) -> None:
        """Commit the stand-in checkout, and make that commit the pin."""
        git = ["git", "-C", str(root), "-c", "user.name=t", "-c", "user.email=t"]
        for command in (["init", "-q"], ["add", "-A"], ["commit", "-q", "--allow-empty", "-mt"]):
            subprocess.run([*git, *command], check=True)
        done = subprocess.run([*git, "rev-parse", "HEAD"], check=True, stdout=subprocess.PIPE)
        self.env["M68000_PYTHON_COMMIT"] = done.stdout.decode().strip()

    # -- the rungs ---------------------------------------------------------------------

    def test_a_rung_without_its_input_is_not_run(self) -> None:
        for rung in (6, 7):
            with self.subTest(rung=rung):
                code, said = self.run_it(f"scripts/rung{rung}.sh")
                self.assertEqual(code, 2, said)
                self.assertIn(f"rung{rung}: NOT RUN: ", said)

    def test_rung_6_says_which_side_failed(self) -> None:
        reference = self.reference()
        self.stand_in("corpus/A.json.gz", "")
        self.stand_in("reference/scripts/classify_680x0.py", "raise SystemExit(1)\n")
        self.commit(reference)
        for ok, said_by in ((1, "m68k-680x0 failed"), (0, "classify_680x0.py failed")):
            self.stand_in("target/release/m68k-680x0", f"#!/bin/sh\nexit {ok}\n")
            code, said = self.run_it("scripts/rung6.sh", "corpus", reference, "python3")
            self.assertEqual(code, 1, said)
            self.assertIn(said_by, said)

    def test_rung_6_wants_the_whole_set(self) -> None:
        self.stand_in("corpus/A.json.gz", "")
        reference = self.reference()
        for total, wanted, reason in (
            ("", 1, "printed no total"),
            ("0 of 0 cases agree", 2, "NOT RUN"),
            ("393,830 of 500,030 cases agree", 2, "NOT RUN"),
            ("787,660 of 1,000,060 cases agree", 0, "line for line"),
        ):
            with self.subTest(total=total):  # both sides say the same
                says = f"echo '{total}'" if total else ":"
                self.stand_in("target/release/m68k-680x0", f"#!/bin/sh\n{says}\n")
                says = f"print('{total}')" if total else ""
                self.stand_in("reference/scripts/classify_680x0.py", f"{says}\n")
                self.commit(reference)
                code, said = self.run_it("scripts/rung6.sh", "corpus", reference, "python3")
                self.assertEqual(code, wanted, said)
                self.assertIn(reason, said)

    def test_rung_7_wants_every_line(self) -> None:
        reference = self.reference()
        for lines, wanted in ((0, 1), (131069, 1), (131070, 0)):
            with self.subTest(lines=lines):  # both sides say the same
                self.stand_in("lines", "x\n" * lines)
                self.stand_in("target/release/m68k-ipl", "#!/bin/sh\ncat lines\n")
                python = self.stand_in("bin/py", '#!/bin/sh\n[ "$1" != - ] || cat lines\n')
                code, said = self.run_it("scripts/rung7.sh", reference, python)
                self.assertEqual(code, wanted, said)

    def test_a_reference_that_is_not_the_pin_is_not_run(self) -> None:
        self.stand_in("corpus/A.json.gz", "")
        reference = self.reference()
        own = self.env.pop("M68000_PYTHON_COMMIT")
        rungs = (["6", "corpus"], ["7"])
        commands = [[f"scripts/rung{n}.sh", *rest, reference, "python3"] for n, *rest in rungs]
        for command in commands:
            with self.subTest(command=command):
                code, said = self.run_it(*command)
                self.assertEqual(code, 2, said)
                self.assertRegex(said, "NOT RUN: .* not at the pin de163510")
        code, said = self.run_it(*commands[0], M68000_PYTHON_COMMIT=own)
        self.assertNotEqual(code, 2, said)
        self.assertIn("NOT the pin", said)
        self.stand_in("reference/src/m68000_python/more.py", "")
        code, said = self.run_it(*commands[0], M68000_PYTHON_COMMIT=own)
        self.assertEqual(code, 2, said)
        self.assertIn("more.py", said)


if __name__ == "__main__":
    unittest.main()
