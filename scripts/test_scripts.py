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

    def reference(self, manifests: int, folder: str = "") -> Path:
        """A stand-in checkout: `diff` says identical whatever it reads."""
        root = self.root / "reference"
        self.stand_in("reference/src/m68000_python/__init__.py", "")
        self.stand_in("reference/src/m68000_python/conformance.py",
                      "import sys; sys.stdin.read(); print('traces are identical')\n")  # fmt: skip
        for number in range(manifests):
            self.stand_in(f"reference/examples/conformance/{folder}{number}.json", "{}")
        self.stand_in("target/release/m68k-trace", "#!/bin/sh\necho '{}'\n")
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
        for rung in (1, 2, 5, 6, 7):
            with self.subTest(rung=rung):
                code, said = self.run_it(f"scripts/rung{rung}.sh")
                self.assertEqual(code, 2, said)
                self.assertIn(f"rung{rung}: NOT RUN: ", said)

    def test_a_python_that_cannot_run_the_reference_is_not_run(self) -> None:
        reference = self.reference(3)
        code, said = self.run_it("scripts/rung1.sh", reference)  # it has no .venv
        self.assertEqual(code, 2, said)
        self.assertIn("NOT RUN", said)

    def test_too_few_manifests_are_not_run(self) -> None:
        for rung, folder, wanted in ((1, "", 3), (5, "interrupts/", 20)):
            with self.subTest(rung=rung):
                reference = self.reference(wanted - 1, folder)
                code, said = self.run_it(f"scripts/rung{rung}.sh", reference, "python3")
                self.assertEqual(code, 2, said)
                self.assertIn(f"{wanted - 1} of the {wanted}", said)
                reference = self.reference(wanted, folder)
                code, said = self.run_it(f"scripts/rung{rung}.sh", reference, "python3")
                self.assertEqual(code, 0, said)

    def test_a_partial_corpus_is_not_run(self) -> None:
        self.stand_in("target/release/m68k-vectors", "#!/bin/sh\necho 'TOTAL: all passed'\n")
        for count in range(126):
            self.stand_in(f"corpus/{count}.json.bin", "")
        code, said = self.run_it("scripts/rung2.sh", "corpus")
        self.assertEqual(code, 2, said)
        self.assertIn("126 of the 127", said)
        self.stand_in("corpus/126.json.bin", "")
        self.assertEqual(self.run_it("scripts/rung2.sh", "corpus")[0], 0)

    def test_rung_6_says_which_side_failed(self) -> None:
        reference = self.reference(0)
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
        reference = self.reference(0)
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
        reference = self.reference(0)
        for lines, wanted in ((0, 1), (131069, 1), (131070, 0)):
            with self.subTest(lines=lines):  # both sides say the same
                self.stand_in("lines", "x\n" * lines)
                self.stand_in("target/release/m68k-ipl", "#!/bin/sh\ncat lines\n")
                python = self.stand_in("bin/py", '#!/bin/sh\n[ "$1" != - ] || cat lines\n')
                code, said = self.run_it("scripts/rung7.sh", reference, python)
                self.assertEqual(code, wanted, said)

    def test_a_reference_that_is_not_the_pin_is_not_run(self) -> None:
        self.stand_in("corpus/A.json.gz", "")
        self.reference(20)
        reference = self.reference(20, "interrupts/")
        own = self.env.pop("M68000_PYTHON_COMMIT")
        rungs = (["1"], ["5"], ["6", "corpus"], ["7"])
        commands = [[f"scripts/rung{n}.sh", *rest, reference, "python3"] for n, *rest in rungs]
        commands.append(["python3", "scripts/reference_sweep.py", "--reference", reference])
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

    # -- the sweep ---------------------------------------------------------------------

    def test_the_sweep_without_the_reference_is_not_run(self) -> None:
        code, said = self.run_it("python3", "scripts/reference_sweep.py")
        self.assertEqual(code, 2, said)
        self.assertIn("NOT RUN", said)

    # -- the faults --------------------------------------------------------------------

    def test_every_rule_fault_still_fits(self) -> None:
        text = (ROOT / "scripts/rule_faults.txt").read_text(encoding="utf-8")
        faults = text.split("\n== ")[1:]
        self.assertEqual(len({fault.split(" | ")[0] for fault in faults}), 118)
        for fault in faults:
            head, *lines = fault.rstrip("\n").split("\n")
            name, _, path = head.split(" | ")
            old, new = ("\n".join(x[1:] for x in lines if x[0] == sign) for sign in "-+")
            with self.subTest(name=name):
                self.assertNotEqual(old, new)
                self.assertEqual((ROOT / path).read_text(encoding="utf-8").count(old), 1)


if __name__ == "__main__":
    unittest.main()
