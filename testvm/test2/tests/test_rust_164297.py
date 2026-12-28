"""Rust issue 164297 (docs/rust-fault-164297.md): Rust before 1.100.0 can silently make wrong code,
and one flag stops it.  Every release build of ours must have the flag, and say so in its record.
When the flag goes (the document says when), this file goes with it."""

import os
import re
import shutil
import subprocess
import tempfile
import unittest

WT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__)))))
FLAG = "-C llvm-args=-unroll-runtime=false"
DOC = "docs/rust-fault-164297.md"
# What builds a release with cargo.  A script that isn't here fails test_no_build_without_it.
BUILDERS = {"stick/build-rustic-native.sh", "stick/dragonfly/build-rustic.sh", "stick/haiku/build-rustic.sh",
            "testvm/holttest1d/build-holt.sh", "testvm/holttest1d/holt-cross.sh", "testvm/bko-backup-proof/build.sh",
            "testvm/og2/fuzz/og2-fuzz", "testvm/og2/og2lib/faultguest.py", "testvm/og2/og2lib/layouts.py"}
# These hold the flag's text themselves (faultguest.py and layouts.py take local.py's).
HOLDERS = {f for f in BUILDERS if not f.endswith(".py")} | {"stick/build-round.sh", "testvm/og2/og2lib/local.py"}
GUESTS = {"stick/build-rustic-native.sh": 1, "stick/haiku/build-rustic.sh": 1, "testvm/holttest1d/build-holt.sh": 2}


def rd(rel):
    with open(os.path.join(WT, rel), encoding="utf-8", errors="replace") as f:
        return f.read()


def commands(text):
    """Each command of TEXT that runs a release `cargo build`: a script's line with those it goes on
    in, or a Python list's, to its runner's timeout=.  Comments and log messages are none."""
    out = []
    for c in text.replace("\\\n", " ").splitlines():
        if re.match(r"\s*(#|watch_line|echo)", c):
            continue
        if re.search(r'cargo"? (-v |\+\S+ )?(build|zigbuild|rustc)\b.*--release', c):
            out.append(c)
    for m in re.finditer(r'\["cargo", "(?:build|rustc)"[^\]]*"--release".*?timeout=', text, re.S):
        out.append(m.group(0))
    return out


class EveryBuild(unittest.TestCase):
    def test_one_text(self):
        for f in sorted(HOLDERS):
            with self.subTest(file=f):
                self.assertEqual(re.findall(r"""^UNROLL_FIX ?= ?['"](.*)['"]$""", rd(f), re.M), [FLAG])
                self.assertIn(DOC, rd(f))
                self.assertIn("164297", rd(f))

    def test_no_build_without_it(self):
        found = set()
        for top in ("stick", "testvm", "rescue-gui"):
            for dp, dns, fns in os.walk(os.path.join(WT, top)):
                dns[:] = [d for d in dns if d not in ("target", "tests", "fixtures", "__pycache__", "node_modules")]
                for n in fns:
                    p = os.path.join(dp, n)
                    if n.endswith((".md", ".json", ".tsv", ".txt", ".rs")) or os.path.islink(p) or os.path.getsize(p) > 4 << 20:
                        continue
                    rel = os.path.relpath(p, WT)
                    for c in commands(rd(rel)):
                        found.add(rel)
                        self.assertIn("UNROLL_FIX", c, f"{rel}: a release build without the flag ({DOC})")
        self.assertEqual(found, BUILDERS)

    def test_the_commands_that_people_copy(self):
        for f, n in (("holt/README.md", 2), ("mondo/README.md", 1)):
            text = re.sub(r"\s+", " ", rd(f))
            got = re.findall(r'(?:RUSTFLAGS=(?:"[^"]*"|\'[^\']*\') )?cargo build --release', text)
            self.assertEqual(len(got), n, f)
            for c in got:
                self.assertIn(FLAG, c, f)

    def test_a_guests_shell_hands_it_on_whole(self):
        """The flag has a blank in it: it must reach cargo as one RUSTFLAGS, from sh and from csh."""
        with tempfile.TemporaryDirectory(prefix="t2-164297-") as d:
            cargo = os.path.join(d, "cargo")
            with open(cargo, "w") as f:
                f.write('#!/bin/sh\nprintf "%s|%s" "$RUSTFLAGS" "$1"\n')
            os.chmod(cargo, 0o755)
            env = {"PATH": d + os.pathsep + os.environ["PATH"]}
            for rel, n in GUESTS.items():
                got = re.findall(r"env (?:-u \w+ )?(?:\w+=\w+ )*RUSTFLAGS='\$UNROLL_FIX' .*?cargo build", rd(rel))
                self.assertEqual(len(got), n, rel)
                for c in got:
                    text = subprocess.run(["bash", "-c", f'UNROLL_FIX="$1" fast=; printf %s "{c}"', "x", FLAG],
                                          capture_output=True, text=True, check=True).stdout
                    for sh in filter(shutil.which, ("sh", "bash", "csh", "tcsh")):
                        with self.subTest(file=rel, shell=sh):
                            r = subprocess.run([sh, "-c", text], capture_output=True, text=True, env=env)
                            self.assertEqual((r.stdout, r.stderr), (FLAG + "|build", ""))


class BuiltFlags(unittest.TestCase):
    """build-round.sh takes the flags from what rustic's build-backotter.sh printed, or refuses."""

    T = "x86_64-unknown-linux-musl"

    def built_flags(self, log):
        text = rd("stick/build-round.sh")
        fn = re.search(r"^built_flags\(\) \{\n.*?^\}$", text, re.M | re.S).group(0)
        with tempfile.NamedTemporaryFile("w", suffix=".log") as f:
            f.write(log)
            f.flush()
            r = subprocess.run(["bash", "-euc", f"UNROLL_FIX='{FLAG}'\n{fn}\nbuilt_flags \"$1\" {self.T}", "x", f.name],
                               capture_output=True, text=True)
        return r.returncode, r.stdout.strip()

    def test_the_line_is_taken_whole(self):
        both = "--remap-path-prefix=/a=/b " + FLAG
        self.assertEqual(self.built_flags(f"x\nRUSTFLAGS for {self.T}: {both}\n   Compiling a\ndist/x\n"), (0, both))

    def test_refused_without_it(self):
        for log in ("", "dist/x\n", f"RUSTFLAGS for {self.T}: -C opt-level=3\n",
                    f"RUSTFLAGS for aarch64-unknown-linux-musl: {FLAG}\n", f"RUSTFLAGS for {self.T}: {FLAG}x\n"):
            with self.subTest(log=log):
                rc, out = self.built_flags(log)
                self.assertEqual(rc, 1)
                self.assertIn("164297", out)

    def test_before_anything_lands(self):
        text = rd("stick/build-round.sh")
        i = text.index("if ! flags=$(built_flags ")
        self.assertLess(i, text.index('cp "$tree/rustic/$out" "$BIN/$os/rustic-bko.part"'))
        self.assertIn('"$(rustc --version) $flags"', text[i:])


if __name__ == "__main__":
    unittest.main()
