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
            "testvm/og2/fuzz/og2-fuzz", "testvm/og2/og2lib/faultguest.py", "testvm/og2/og2lib/layouts.py",
            "testvm/backshot2/bs2all"}
# Release builds, or words about one, that go without the flag.
EXCEPT = {"stick/zig-tools.sh": "cargo-zigbuild, a build tool that isn't ours and isn't shipped",
          "testvm/backshot2/bs2-host": "a hint in a message; its README.md has the whole command"}
# These hold the flag's text themselves (faultguest.py and layouts.py take local.py's).
HOLDERS = {f for f in BUILDERS if not f.endswith(".py")} | {"stick/build-round.sh", "testvm/og2/og2lib/local.py"}
GUESTS = {"stick/build-rustic-native.sh": 1, "stick/haiku/build-rustic.sh": 1, "testvm/holttest1d/build-holt.sh": 2}


def rd(rel):
    with open(os.path.join(WT, rel), encoding="utf-8", errors="replace") as f:
        return f.read()


WORDS = {"build", "b", "zigbuild", "rustc", "run", "r", "test", "t", "install", "bench"}


def released(args):
    """Whether cargo with ARGS, in any order, makes a release build (install and bench do by themselves)."""
    does = WORDS & set(args)
    return bool(does & {"install", "bench"} or does and (
        {"--release", "-r", "--profile=release"} & set(args) or "--profile release" in " ".join(args)))


def commands(text):
    """Each command of TEXT that makes a release build with cargo: a script's line with those it goes
    on in, or a Python list's, to its runner's timeout=.  Comments and log messages are none."""
    out = []
    for c in text.replace("\\\n", " ").splitlines():
        if re.match(r"\s*(#|(watch_line|echo|die)\b)", c):
            continue
        if any(released(re.sub("[\"'`]", " ", a).split()) for a in re.findall(r"""(?i)\bcargo\b["'}]*\s([^;|&)]*)""", c)):
            out.append(c)
    for m in re.finditer(r'\[\s*"?cargo"?,([^\]]*)\].*?(?:timeout=|\n\n|\Z)', text, re.S):
        if released(re.findall(r'"([^"]*)"', m.group(1))):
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
                    if rel in EXCEPT:
                        continue
                    for c in commands(rd(rel)):
                        found.add(rel)
                        self.assertIn("UNROLL_FIX", c, f"{rel}: a release build without the flag ({DOC})")
        self.assertEqual(found, BUILDERS)

    def test_the_callers_encoded_flags_dont_beat_ours(self):
        """cargo takes CARGO_ENCODED_RUSTFLAGS, even an empty one, instead of RUSTFLAGS: a script that builds on
        the host clears it first.  (Builds in a guest don't get the host's; local.py's Runner: test_og2_fuzz.py.)"""
        for f in sorted(f for f in BUILDERS - set(GUESTS) if not f.endswith(".py")) + ["testvm/holttest1d/build-holt.sh"]:
            with self.subTest(file=f):
                text = rd(f).replace("\\\n", " ")
                m = re.search(r"^[^#\n]*\bunset CARGO_ENCODED_RUSTFLAGS\b", text, re.M)
                self.assertTrue(m, f"{f}: cargo may take the caller's CARGO_ENCODED_RUSTFLAGS ({DOC})")
                self.assertLess(m.end(), min(text.index(c) + c.rindex("cargo") for c in commands(text)))

    def test_what_counts_as_a_release_build(self):
        for c in ("cargo build --release", "cargo build -r", "cargo --locked build --release", "cargo +1.95.0 b -r",
                  "(cd x && cargo test --no-run --release)", '"$cargo" zigbuild --locked --release', "cargo install x",
                  "vm_ssh 'cd x && cargo build --release'",
                  "cargo build \\\n  --profile release", "${CARGO} run --profile=release",
                  'r.cmd(["cargo", "test", "-r"], env={})', 'a = ["cargo", "--locked", "build",\n "--release"]\nr(a, timeout=1)'):
            self.assertEqual(len(commands(c)), 1, c)
        for c in ("cargo build", "# cargo build --release", "cargo metadata; x --release", "cargo test -- --release-x",
                  'die "cargo build --release failed"', "CARGO_TARGET_DIR=x bs1 test --release", '["cargo", "test"]\n\n["-r"]'):
            self.assertEqual(commands(c), [], c)

    def test_the_search_word_finds_every_place(self):
        """The document says that `git grep 164297` finds all of them: each file with the flag has the word."""
        for top in ("stick", "testvm", "holt", "mondo", "rescue", "backup", "rescue-gui"):
            for dp, dns, fns in os.walk(os.path.join(WT, top)):
                dns[:] = [d for d in dns if d not in ("target", "__pycache__", "node_modules")]
                for n in fns:
                    p = os.path.join(dp, n)
                    if os.path.isfile(p) and not os.path.islink(p) and os.path.getsize(p) <= 4 << 20:
                        text = rd(os.path.relpath(p, WT))
                        if "UNROLL_FIX" in text or "unroll-runtime" in text:
                            self.assertTrue("164297" in text, f"{p}: has the flag, but not the word 164297")

    def test_the_commands_that_people_copy(self):
        for f, n in (("holt/README.md", 2), ("mondo/README.md", 1), ("testvm/backshot2/README.md", 1)):
            text = re.sub(r"\s+", " ", rd(f))
            got = re.findall(r'(?:RUSTFLAGS=(?:"[^"]*"|\'[^\']*\') )?cargo (?:build|test) --release', text)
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
