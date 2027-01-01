"""stick/licences.py, the licences of rustic-bko's Rust libraries (docs/design/distribution.md, "Built (DI6)").

A small made-up fork and its crates, with a cargo and a rustc of the test's own.
"""

import json
import os
import shutil
import subprocess
import sys
import tempfile
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
STICK = os.path.join(os.path.dirname(os.path.dirname(os.path.dirname(HERE))), "stick")
TOOL = os.path.join(STICK, "licences.py")
sys.path.insert(0, STICK)

import licences as L  # noqa: E402

CORE = "d" * 40
MIT = "The above copyright notice and\nthis permission notice"    # the words that its text is known by
BSD = "Redistribution and use in source and binary forms"
CARGO = """#!/bin/sh
case "$*" in "metadata --format-version 1 --locked --offline --features mimalloc --filter-platform "*) ;; *) echo "$*" >&2; exit 1 ;; esac
[ -f Cargo.toml ] || exit 1
for target; do :; done
sed "s|@SRC@|$(pwd)|" "$HOME/$target.json"
"""
RUSTC = """#!/bin/sh
case $1$2 in --version) echo "rustc 1.95.0 (59807616e 2026-04-14)" ;; --printsysroot) echo "$HOME/rust" ;; *) exit 1 ;; esac
"""


def wr(path, data, mode=0o644):
    os.makedirs(os.path.dirname(path), exist_ok=True)
    with open(path, "wb") as f:
        f.write(data if isinstance(data, bytes) else data.encode())
    os.chmod(path, mode)


class Choose(unittest.TestCase):
    def test_choices(self):
        for text, want in (
                ("MIT", ["MIT"]), ("Apache-2.0 OR MIT", ["MIT"]), ("Apache-2.0/MIT", ["MIT"]), ("Apache-2.0 / MPL-2.0", ["Apache-2.0"]),
                ("GPL-2.0-only OR ISC", ["ISC"]), ("GPL-2.0-only", None), ("MPL-2.0", None), ("MIT AND GPL-2.0-only", None),
                ("ISC AND (Apache-2.0 OR ISC) AND MIT", ["ISC", "Apache-2.0", "MIT"]), ("MIT AND GPL-2.0-only OR Zlib", ["Zlib"]),
                ("MIT OR ISC AND GPL-2.0-only", ["MIT"]), ("(MIT OR Apache-2.0) AND Unicode-DFS-2016", ["MIT", "Unicode-DFS-2016"]),
                ("Apache-2.0 WITH LLVM-exception", None), ("Apache-2.0 WITH LLVM-exception OR Apache-2.0", ["Apache-2.0"]),
                ("(ISC AND Zlib) OR BSD-2-Clause", ["BSD-2-Clause"])):
            with self.subTest(text=text):
                self.assertEqual(L.choose(text, L.ALLOWED), want)

    def test_what_it_cant_read(self):
        for text in ("", "MIT OR", "(MIT", "MIT)", "MIT ISC", "AND MIT", "MIT or ISC", "MIT AND WITH"):
            with self.subTest(text=text), self.assertRaises(L.Refused):
                L.choose(text, L.ALLOWED)


@unittest.skipUnless(shutil.which("git"), "needs git")
class Make(unittest.TestCase):
    maxDiff = None

    def setUp(self):
        self.t = os.path.realpath(tempfile.mkdtemp(prefix="t2-licences-"))
        self.addCleanup(shutil.rmtree, self.t, True)
        wr(f"{self.t}/.cargo/bin/cargo", CARGO, 0o755)
        wr(f"{self.t}/.cargo/bin/rustc", RUSTC, 0o755)
        for n in ("MIT", "Apache-2.0"):
            wr(f"{self.t}/rust/share/doc/rust/licenses/{n}.txt", f"The standard {n}.\n")
        self.repo = f"{self.t}/rustic"
        wr(f"{self.repo}/Cargo.toml", "")
        wr(f"{self.repo}/LICENSE-MIT", f"rustic's: {MIT}\n")
        self.git("init", "-q")
        self.git("add", ".")
        self.git("commit", "-q", "-m", "x")
        self.rev = self.git("rev-parse", "HEAD").strip()
        wr(f"{self.repo}/LICENSE-MIT", "not committed\n")
        self.out = f"{self.t}/out.txt"
        self.crates = {}
        self.crate("rustic-rs", "MIT OR Apache-2.0", {}, source=None, path="@SRC@", needs=["rustic_core", "zoo", "derive", ("cc", "build"), ("t", "dev")])
        self.crate("rustic_core", "Apache-2.0 OR MIT", {}, source=f"git+https://example.org/rustic_core.git?branch=backotter#{CORE}",
                   path="git/d/crates/core", needs=["alpha"])
        wr(f"{self.t}/git/d/.cargo-ok", "")
        wr(f"{self.t}/git/d/LICENSE-MIT", f"core's: {MIT}\n")
        wr(f"{self.t}/git/d/other/LICENSE", "another package's\n")
        self.crate("zoo", "MIT", {"LICENSE": MIT.replace("\n", "  \r\n  ") + ", zoo's\r\n"})
        self.crate("alpha", "BSD-3-Clause AND (MIT OR GPL-2.0-only)", {"licence.md": f"{MIT},\nzoo's\n", "NOTICE": b"caf\xe9\n",
                                                                       "c/COPYING": f"# {BSD}\n", "tests/LICENSE": "a test's\n", "src/lib.rs": "x"})
        # What only the build runs, whatever its licence: a macro with what it needs, and a build script's crate.
        self.crate("derive", "GPL-3.0-only", {}, kind="proc-macro", needs=["quote"])
        for n in ("quote", "cc", "t"):
            self.crate(n, "GPL-3.0-only", {})

    def git(self, *args):
        return subprocess.run(["git", "-C", self.repo, "-c", "user.name=t", "-c", "user.email=t@example.org", *args],
                              check=True, capture_output=True, text=True).stdout

    def crate(self, name, licence, files, source="registry+x", path=None, needs=(), kind="lib", authors=("A. Author <a@example.org>",)):
        path = path or f"crates/{name}-1.0.0"
        for f, data in files.items():
            wr(f"{self.t}/{path}/{f}", data)
        self.crates[name] = {
            "package": {"id": name + "#1", "name": name, "version": "1.0.0", "license": licence, "source": source, "authors": list(authors),
                        "repository": f"https://example.org/{name}", "targets": [{"kind": [kind]}],
                        "manifest_path": (path if path[0] == "@" else f"{self.t}/{path}") + "/Cargo.toml"},
            "node": {"id": name + "#1", "deps": [
                {"pkg": (n if isinstance(n, str) else n[0]) + "#1", "dep_kinds": [{"kind": None if isinstance(n, str) else n[1]}]} for n in needs]}}

    def needs(self, name, by="zoo"):
        self.crates[by]["node"]["deps"].append({"pkg": name + "#1", "dep_kinds": [{"kind": "build"}, {"kind": None}]})

    def make(self, rev=None, only=None):
        for target in L.TARGETS:
            crates = [c for n, c in self.crates.items() if only is None or n != only or target.startswith("aarch64")]
            names = {c["package"]["id"] for c in crates}
            wr(f"{self.t}/{target}.json", json.dumps({"packages": [c["package"] for c in crates], "resolve": {"root": "rustic-rs#1", "nodes": [
                dict(c["node"], deps=[d for d in c["node"]["deps"] if d["pkg"] in names]) for c in crates]}}))
        env = {k: v for k, v in os.environ.items() if k != "RUSTUP_TOOLCHAIN"}
        return subprocess.run([sys.executable, TOOL, "make", "--rustic", self.repo, "--rev", rev or self.rev, "--out", self.out],
                              env=dict(env, HOME=self.t), capture_output=True, text=True, timeout=60)

    def made(self, **kw):
        r = self.make(**kw)
        self.assertEqual((r.returncode, r.stdout, r.stderr), (0, "", ""))
        with open(self.out, newline="", encoding="utf-8") as f:
            return f.read()

    def refused(self, *lines, **kw):
        r = self.make(**kw)
        self.assertEqual((r.returncode, r.stdout), (2, ""))
        for line in lines:
            self.assertIn(f"licences: {line}", r.stderr)
        self.assertEqual(len(r.stderr.splitlines()), len(lines), r.stderr)
        self.assertFalse(os.path.exists(self.out))

    def test_the_file(self):
        text = self.made(rev="HEAD")
        rule = "\n" + "-" * 78 + "\n\n"
        head, *texts = text.split(rule)
        self.assertEqual(head, f"""rustic {self.rev}
rustic_core {CORE}
rust 1.95.0
licences: MIT BSD-3-Clause

The Rust libraries in rustic-bko, each with its version, its licence in its author's words, and
the numbers of its texts below. Where there is a choice, BackOtter takes the first of these that
is offered: MIT, Apache-2.0, then the others.

alpha 1.0.0 (BSD-3-Clause AND (MIT OR GPL-2.0-only)): 1, 2, 3
rustic-rs 1.0.0 (MIT OR Apache-2.0): 4
rustic_core 1.0.0 (Apache-2.0 OR MIT): 5
zoo 1.0.0 (MIT): 2
""")
        # (Each text once, spacing ignored; the committed one of rustic's.)
        self.assertEqual(texts, ["[1]\n\ncaf\u00e9\n", f"[2]\n\n{MIT},\nzoo's\n", f"[3]\n\n# {BSD}\n", f"[4]\n\nrustic's: {MIT}\n", f"[5]\n\ncore's: {MIT}\n", ""])
        self.assertEqual(self.made(), text)

    def test_one_architectures_library(self):
        self.crate("arm", "Zlib", {"LICENSE": "Altered source versions must be plainly marked as such\n"})
        self.needs("arm")
        self.assertIn("\narm 1.0.0 (Zlib): 4\n", self.made(only="arm"))

    def test_no_text(self):
        """None at all, or a file of such a name that isn't the text of the licence that is taken."""
        for i, (licence, files, what) in enumerate((
                ("MIT", {"README.md": "x"}, "MIT"), ("MIT", {"NOTICE": "by A. Author\n"}, "MIT"), ("MIT", {"LICENSE": ""}, "MIT"),
                ("MIT", {"src/license.rs": "fn x() {}\n"}, "MIT"), ("GPL-3.0-only OR MIT", {"LICENSE": "the GPL\n"}, "MIT"),
                ("MIT AND BSD-3-Clause", {"LICENSE": MIT}, "BSD-3-Clause"), ("MIT AND BSD-3-Clause", {}, "MIT and BSD-3-Clause"))):
            with self.subTest(licence=licence, files=files):
                self.crate(f"new{i}", licence, files)
                self.needs(f"new{i}")
                self.refused(f"new{i} 1.0.0 ({licence}) doesn't ship the text of {what}, and NO_TEXT has no line for it that fits")
                self.crates["zoo"]["node"]["deps"].pop()

    def test_no_text_and_a_line_for_it(self):
        self.crate("binrw", "MIT", {})
        self.crate("opentelemetry", "Apache-2.0", {}, authors=())
        self.needs("binrw")
        self.needs("opentelemetry")
        text = self.made()
        self.assertIn("\nbinrw 1.0.0 (MIT): 4\n    It doesn't ship the text of MIT; the standard one stands for it. Authors: A. Author <a@example.org>. "
                      "https://example.org/binrw\n", text)
        self.assertIn("\nopentelemetry 1.0.0 (Apache-2.0): 5\n    It doesn't ship the text of Apache-2.0; the standard one stands for it. Authors: not named. ", text)
        self.assertIn("\n[4]\n\nThe standard MIT.\n", text)
        # One that ships only the text of its other licence keeps that, too.
        self.crate("dunce", "CC0-1.0 OR Apache-2.0", {"LICENSE": "the CC0\n"})
        self.needs("dunce")
        self.assertIn("\ndunce 1.0.0 (CC0-1.0 OR Apache-2.0): 5, 6\n    It doesn't ship the text of Apache-2.0; the", self.made())
        # Its licence changed since somebody looked at it.
        self.crate("binrw", "ISC", {})
        os.remove(self.out)
        self.refused("binrw 1.0.0 (ISC) doesn't ship the text of ISC")

    def test_copyleft(self):
        self.crate("gpl", "GPL-3.0-or-later", {"LICENSE": "x"})
        self.crate("mpl", "MPL-2.0", {"LICENSE": "x"})
        self.crate("none", None, {"LICENSE": "x"})
        for n in ("gpl", "mpl", "none"):
            self.needs(n)
        self.refused("gpl 1.0.0 has the licence 'GPL-3.0-or-later', which isn't one of ALLOWED's", "mpl 1.0.0 has the licence 'MPL-2.0'",
                     "none 1.0.0: can't read the licence ''")

    def test_the_one_with_the_mpl(self):
        self.crate("option-ext", "MPL-2.0", {"LICENSE.txt": "Mozilla Public License Version 2.0\n"})
        self.needs("option-ext")
        text = self.made()
        self.assertIn("\nlicences: MIT BSD-3-Clause MPL-2.0\n", text)
        self.assertIn("\noption-ext 1.0.0 (MPL-2.0): 4\n    Its source: https://static.crates.io/crates/option-ext/option-ext-1.0.0.crate\n", text)

    def test_zstds_second_choice(self):
        self.crate("zstd-sys", "BSD-3-Clause", {"LICENSE": BSD, "zstd/LICENSE": "zstd's\n", "zstd/COPYING": "the GPL 2\n"})
        self.needs("zstd-sys")
        text = self.made()
        self.assertIn("zstd's", text)
        self.assertNotIn("GPL 2\n", text)

    def test_a_wrong_revision(self):
        for rev in ("e" * 40, "none"):
            with self.subTest(rev=rev):
                self.refused("git -C", rev=rev)

    def test_rustic_core_from_elsewhere(self):
        self.crates["rustic_core"]["package"]["source"] = "registry+x"
        self.refused("rustic_core 1.0.0 (Apache-2.0 OR MIT) doesn't ship the text of MIT")
        wr(f"{self.t}/git/d/crates/core/LICENSE", MIT)
        self.refused("rustic_core isn't a library from git here")

    def test_cargo_fails(self):
        os.remove(f"{self.t}/.cargo/bin/rustc")
        wr(f"{self.t}/.cargo/bin/rustc", "#!/bin/sh\necho 'error: no such toolchain' >&2; exit 1\n", 0o755)
        self.refused("rustc --version ...: error: no such toolchain")


class Committed(unittest.TestCase):
    """The two committed texts."""

    def test_rustics(self):
        with open(os.path.join(STICK, "licences-rustic.txt"), encoding="utf-8") as f:
            text = f.read()
        self.assertRegex(text, r"\Arustic [0-9a-f]{40}\nrustic_core [0-9a-f]{40}\nrust \d+\.\d+\.\d+\nlicences: MIT Apache-2.0 [^\n]*\n\n")
        for licence in text.splitlines()[3].split()[1:]:
            self.assertIn(licence, L.ALLOWED + ("MPL-2.0",))
        for name in ("rustic-rs", "rustic_core", "aws-lc-sys", "zstd-sys", "option-ext", *L.NO_TEXT):
            self.assertRegex(text, rf"(?m)^{name} \d")

    def test_the_others(self):
        with open(os.path.join(STICK, "licences-other.txt"), encoding="utf-8") as f:
            text = f.read()
        for words in ("Copyright notices for The Rust Standard Library", "LLVM Exceptions to the Apache 2.0 License", "Rich Felker, et al.",
                      "Copyright (c) Zig contributors", "copyright owners other than the Free\nSoftware Foundation",
                      "GNU LESSER GENERAL PUBLIC LICENSE", "GCC RUNTIME LIBRARY EXCEPTION"):
            self.assertIn(words, text)


if __name__ == "__main__":
    unittest.main()
