"""BackShot1's own Python writes no bytecode into the machine it checks
(docs/design/puppy.md, item 7).  On Puppy (2026-12-12) a python3 run left
the stdlib's __pycache__ in the save layer, and the next bs1-verify counted
those .pyc files as added.  bs1-common exports PYTHONDONTWRITEBYTECODE=1 for
bs1-backup, bs1-restore, bs1-verify, bs1-list and bs1-to-stick (and
bs1-luks, sourced after it); bs1-adopt exports it itself; the driver's PY3,
bs1-release and the FreeBSD rehearsal's guest python carry -B.  Every
python3 invocation in the shell scripts is held to one of those, so a new
one can't slip by.  No root, no target: the scripts' own text, and python3
run here with the same environment or flag."""

import os
import re
import shutil
import subprocess
import tempfile
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
BS1 = HERE.parent.parent / "realworld" / "backshot1"
COMMON, ADOPT, DRIVER, RELEASE = BS1 / "bs1-common", BS1 / "bs1-adopt", BS1 / "backshot1", BS1 / "bs1-release"
BASH = shutil.which("bash")
EXPORT = "export PYTHONDONTWRITEBYTECODE=1"

# A python3 run as a command: python3 (or "$py", $PY3) followed by an option,
# a script, or - for stdin.  Not `command -v python3`, nor a package name.
RUN = re.compile(r"""(?:(?<![\w/.$-])python3|"\$py"|\$PY3)(?=\s+(?:-|"|'|\$|\\))""")
# The BS1 Python tools, run as commands rather than through python3.
DIRECT = re.compile(r"""^\s*(?:exec\s+)?"?\$(?:HERE|here)/bs1-(?:manifest|ostree|efi|steamos|sysupdate|abroot|tools)"?\s""")
# Sourced after bs1-common only (bs1-adopt; bs1-common sources the other).
AFTER_COMMON = {"bs1-luks", "bs1-common-freebsd"}
SOURCES_COMMON = re.compile(r'(?m)^\. "\$\(dirname "\$\(readlink -f "\$0"\)"\)/bs1-common"$')


def code_lines(path):
    """(number, line) for each line that isn't a comment."""
    return [(n, l) for n, l in enumerate(path.read_text().splitlines(), 1) if not l.lstrip().startswith("#")]


def shell_scripts():
    out = []
    for p in sorted(BS1.iterdir()):
        if not p.is_file() or p.suffix or p.name.endswith(".conf"):
            continue
        first = p.read_text(errors="replace").split("\n", 1)[0]
        if p.name.startswith(("bs1-common", "bs1-luks")) or re.match(r"#!.*\b(ba)?sh\b", first):
            out.append(p)
    return out


def clean_env():
    env = dict(os.environ)
    env.pop("PYTHONDONTWRITEBYTECODE", None)
    return env


class Sweep(unittest.TestCase):
    """Every python3 the shell scripts run is covered."""

    def test_scripts_found(self):
        names = {p.name for p in shell_scripts()}
        for n in ("backshot1", "bs1-common", "bs1-backup", "bs1-verify", "bs1-restore", "bs1-adopt",
                  "bs1-list", "bs1-to-stick", "bs1-stick-switch", "bs1-luks", "bs1-release", "bs1-d7"):
            self.assertIn(n, names)

    def test_every_invocation_covered(self):
        py3_b = all("-B" in m for m in re.findall(r"PY3=('[^']*'|\S+)", DRIVER.read_text()))
        for p in shell_scripts():
            lines = code_lines(p)
            runs = [(n, l) for n, l in lines if RUN.search(l)]
            if not runs:
                continue
            t = p.read_text()
            src = SOURCES_COMMON.search(t)
            exp = re.search(rf"(?m)^{re.escape(EXPORT)}$", t)
            for n, l in runs:
                with self.subTest(script=p.name, line=n):
                    if p.name in AFTER_COMMON:
                        continue
                    if src and n > t[:src.start()].count("\n") + 1:
                        continue        # bs1-common's export reaches it
                    if exp and n > t[:exp.start()].count("\n") + 1:
                        continue        # the script's own top-level export
                    if "$PY3" in l and py3_b:
                        continue
                    self.assertRegex(l, r"python3 -B\b", f"{p.name}:{n} runs python3 that may write bytecode: {l.strip()}")

    def test_after_common_really_after(self):
        """bs1-luks is sourced only right after bs1-common; bs1-common-freebsd only by bs1-common."""
        t = ADOPT.read_text().splitlines()
        at = [i for i, l in enumerate(t) if re.match(r'\s*\. "\$here/bs1-luks"', l)]
        self.assertTrue(at)
        for i in at:
            prev = [l for l in t[:i] if l.strip() and not l.lstrip().startswith("#")][-1]
            self.assertRegex(prev, r'^\s*\. "\$here/bs1-common"$')
        for p in shell_scripts():
            if p.name != "bs1-adopt":
                self.assertNotRegex(p.read_text(), r'(?m)^\s*\. .*bs1-luks"', p.name)
            if p.name != "bs1-common":
                self.assertNotRegex(p.read_text(), r'(?m)^\s*\. .*bs1-common-freebsd"', p.name)

    def test_tools_run_through_python3(self):
        """The Python tools run as `python3 TOOL`, not by their shebang, so
        the flag and the variable reach them the same way."""
        for p in shell_scripts():
            for n, l in code_lines(p):
                with self.subTest(script=p.name, line=n):
                    self.assertNotRegex(l, DIRECT)

    def test_rehearsal_guest_python(self):
        """bs1-qemu*.py's python3 on the guest (the drive's tool root) has -B."""
        for p in (BS1 / "bs1-qemu.py", BS1 / "bs1-qemu-bsd.py"):
            for n, l in code_lines(p):
                with self.subTest(script=p.name, line=n):
                    self.assertNotRegex(l, r"python3 -c")
        self.assertIn('$t/bin/python3 -B -c', (BS1 / "bs1-qemu-bsd.py").read_text())


class Text(unittest.TestCase):
    def test_common_exports_first(self):
        t = COMMON.read_text()
        exp = t.index(f"\n{EXPORT}\n")
        first = min(n for n, l in code_lines(COMMON) if RUN.search(l))
        self.assertLess(t[:exp].count("\n") + 2, first)

    def test_adopt_exports_before_its_python(self):
        t = ADOPT.read_text()
        exp = t.index(f"\n{EXPORT}\n")
        first = min(n for n, l in code_lines(ADOPT) if RUN.search(l))
        self.assertLess(t[:exp].count("\n") + 2, first)
        # After the plain-sh part, which re-execs bash and runs no python.
        self.assertLess(t.index('exec bash "$0" "$@"'), exp)

    def test_driver_py3(self):
        t = DRIVER.read_text()
        self.assertIn("HBASH=bash PY3='python3 -B' ", t)
        self.assertIn("HBASH=/usr/local/bin/bash PY3='/usr/local/bin/python3 -B' ", t)
        # The on_host python (stage's and tools' bs1-tools, cycle's layout read) is $PY3.
        self.assertGreaterEqual(t.count("$PY3 "), 3)
        self.assertIn('exec $PY3 \\"\\$d/backshot1/bs1-tools\\"', t)
        self.assertIn("$PY3 -c 'import json, sys; print(\"firmware\"", t)

    def test_release(self):
        self.assertIn("python3 -B -c 'import errno, os, sys", RELEASE.read_text())


@unittest.skipUnless(BASH, "needs bash")
class Writes(unittest.TestCase):
    """python3, run as each script runs it, leaves no __pycache__ beside a module it imports."""

    def setUp(self):
        self.t = Path(tempfile.mkdtemp(prefix="bs1-nopyc."))
        self.addCleanup(shutil.rmtree, self.t, True)
        (self.t / "bs1probe.py").write_text("X = 1\n")

    def run_bash(self, prelude, py3='python3'):
        script = f'{prelude}\ncd "{self.t}"\n{py3} -c "import sys, bs1probe; print(sys.flags.dont_write_bytecode)"\n'
        return subprocess.run([BASH, "-c", script], capture_output=True, text=True, env=clean_env(), timeout=60)

    def assert_none_written(self, r):
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(r.stdout.strip(), "1", r.stderr)
        self.assertFalse((self.t / "__pycache__").exists(), "bytecode written")

    def test_control(self):
        """Without the variable or the flag, python3 does write it (or the others prove nothing)."""
        r = self.run_bash("")
        self.assertEqual(r.stdout.strip(), "0", r.stderr)
        self.assertTrue((self.t / "__pycache__").exists())

    def test_common_head(self):
        head = COMMON.read_text()
        head = head[:head.index(f"\n{EXPORT}\n") + len(EXPORT) + 2]
        self.assert_none_written(self.run_bash(head))

    def test_adopt_export(self):
        self.assert_none_written(self.run_bash(EXPORT))
        self.assertIn(f"\n{EXPORT}\n", ADOPT.read_text())

    def test_driver_py3(self):
        line = next(l for l in DRIVER.read_text().splitlines() if l.startswith("HBASH=bash PY3="))
        self.assert_none_written(self.run_bash(line, "$PY3"))

    def test_release_flag(self):
        self.assert_none_written(self.run_bash("", "python3 -B"))


if __name__ == "__main__":
    unittest.main()
