"""stick/prep-rustic-src.sh: every package that rustic's [patch.crates-io] takes from the fork's git comes
from the rustic_core beside it, in Cargo.toml and in Cargo.lock.  With small trees and a cargo that is a
script; the real thing is every round's build."""

import os
import shutil
import subprocess
import tempfile
import unittest

SCRIPT = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "..", "..", "stick", "prep-rustic-src.sh")
URL = "https://github.com/mchobbit/rustic_core.git"
GIT = f"git+{URL}?branch=backotter#0123abcd"
CRATES_IO = "registry+https://github.com/rust-lang/crates.io-index"
TWO = {"rustic_core": "crates/core", "walkdir": "vendor/walkdir"}
# as rustic 0.12.0+backotter.16
ALL = {**TWO, "rustic_backend": "crates/backend", "quick-xml": "vendor/quick-xml"}

# `update --workspace --locked` says whether the lock fits: the file FITS.  Any other update writes down
# its arguments and puts the file UPDATED in the lock's place.
CARGO = """#!/bin/sh
cd "$PWD" && t=$(dirname "$0")
if [ "$*" = "update --workspace --locked" ]; then [ -e "$t/FITS" ]; exit; fi
echo "$*" >>"$t/ran"
cp "$t/UPDATED" Cargo.lock
: >"$t/FITS"
"""


def lock(*packages):
    """A Cargo.lock of (name, version, source or None)."""
    out = ["version = 4\n"]
    for name, version, source in packages:
        out.append(f'[[package]]\nname = "{name}"\nversion = "{version}"\n'
                   + (f'source = "{source}"\n' if source else "") + 'dependencies = [\n "log",\n]\n')
    return "\n".join(out)


class Prep(unittest.TestCase):
    def setUp(self):
        self.d = tempfile.mkdtemp(prefix="t2-prep-rustic-")
        self.addCleanup(shutil.rmtree, self.d, ignore_errors=True)
        self.write("cargo", CARGO)
        os.chmod(os.path.join(self.d, "cargo"), 0o755)

    def write(self, path, text):
        path = os.path.join(self.d, path)
        os.makedirs(os.path.dirname(path), exist_ok=True)
        with open(path, "w", encoding="utf-8") as f:
            f.write(text)

    def read(self, path):
        with open(os.path.join(self.d, path), encoding="utf-8") as f:
            return f.read()

    def trees(self, patched, crates=ALL, packages=(), fits=True):
        for name, at in crates.items():
            self.write(f"rustic_core/{at}/Cargo.toml",
                       f'[lib]\nname = "not_this"\n[package]\nname = "{name}"\n[dependencies]\n')
        self.write("rustic/Cargo.toml",
                   '[package]\nname = "rustic-rs"\n[dependencies]\nwalkdir = "2"\n[patch.crates-io]\n# why\n'
                   + "".join(f'{n} = {{ git = "{URL}", branch = "backotter" }}\n' for n in patched)
                   + '[profile.release]\nlto = "fat"\n')
        self.write("rustic/Cargo.lock", lock(*((n, "0.1.0", GIT) for n in patched), *packages))
        if fits:
            self.write("FITS", "")

    def prep(self, ok=True):
        r = subprocess.run(["sh", SCRIPT, self.d], env={**os.environ, "CARGO": os.path.join(self.d, "cargo")},
                           stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, check=False)
        self.assertEqual(r.returncode == 0, ok, r.stdout)
        self.assertEqual(sorted(os.listdir(os.path.join(self.d, "rustic"))), ["Cargo.lock", "Cargo.toml"])
        return r.stdout

    def assert_paths(self, names):
        toml = self.read("rustic/Cargo.toml")
        for n in names:
            self.assertIn(f'\n{n} = {{ path = "../rustic_core/{ALL[n]}" }}\n', toml)
        self.assertEqual(toml.count("../rustic_core/"), len(names))
        self.assertNotIn(URL, toml)
        self.assertIn('[dependencies]\nwalkdir = "2"\n', toml)
        self.assertTrue(toml.endswith('[profile.release]\nlto = "fat"\n'))
        self.assertNotIn(URL, self.read("rustic/Cargo.lock"))

    def test_every_package_of_the_fork(self):
        other = [("quick-xml", "0.41.0", CRATES_IO), ("log", "0.4.0", CRATES_IO)]
        self.trees(ALL, packages=other)
        self.prep()
        self.assert_paths(ALL)
        self.assertEqual(self.read("rustic/Cargo.lock"), lock(*((n, "0.1.0", None) for n in ALL), *other))
        self.assertFalse(os.path.exists(os.path.join(self.d, "ran")))   # no cargo update
        before = self.read("rustic/Cargo.toml"), self.read("rustic/Cargo.lock")
        self.assertIn("already takes rustic_core walkdir rustic_backend quick-xml", self.prep())
        self.assertEqual((self.read("rustic/Cargo.toml"), self.read("rustic/Cargo.lock")), before)

    def test_an_older_rustic_with_two(self):
        self.trees(TWO, crates=TWO)
        self.prep()
        self.assert_paths(TWO)

    def test_an_older_rustic_on_a_newer_core(self):
        self.trees(TWO)
        self.prep()
        self.assert_paths(TWO)

    def test_a_package_the_core_lacks(self):
        self.trees(ALL, crates=TWO)
        before = self.read("rustic/Cargo.toml"), self.read("rustic/Cargo.lock")
        said = self.prep(ok=False)
        self.assertIn("no package rustic_backend", said)
        self.assertIn("no package quick-xml", said)
        self.assertEqual((self.read("rustic/Cargo.toml"), self.read("rustic/Cargo.lock")), before)

    def test_a_lock_that_does_not_fit_is_updated(self):
        self.trees(ALL, fits=False)
        self.write("UPDATED", lock(*((n, "0.2.0", None) for n in ALL)))
        self.prep()
        self.assertEqual(self.read("ran"), "update -p rustic_core -p walkdir\n")
        self.assert_paths(ALL)
        self.prep()
        self.assertEqual(self.read("ran").count("\n"), 1)

    def test_an_update_that_leaves_one_behind(self):
        for source, says in ((GIT, "rustic_backend still comes from"), (CRATES_IO, "rustic_backend is not taken")):
            with self.subTest(source):
                self.setUp()
                self.trees(ALL, fits=False)
                self.write("UPDATED", lock(*((n, "0.2.0", source if n == "rustic_backend" else None) for n in ALL)))
                self.assertIn(says, self.prep(ok=False))

    def test_a_second_walkdir(self):
        self.trees(ALL, fits=False)
        self.write("UPDATED", lock(*((n, "0.2.0", None) for n in ALL), ("walkdir", "3.0.0", CRATES_IO)))
        self.assertIn("walkdir still comes from", self.prep(ok=False))


if __name__ == "__main__":
    unittest.main()
