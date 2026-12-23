"""og2-wt, the overlay and the leak guard (ottergrind2.md §4.1, §5.1)."""

import os
import re
import subprocess
import unittest

import og2test
from og2lib import Og2Error, read_json, wt as W


class Wt(og2test.Og2Case):
    def checkout(self, git=True):
        c = os.path.join(self.tmp, "co")
        self.write("holt/src/lib.rs", "pub mod json;\n", base=c)
        self.write("holt/src/json.rs", "pub fn parse() {}\n", base=c)
        self.write("holt/target/debug/junk.rs", "// OG2-PLANT in a build dir is no leak\n", base=c)
        self.write("rescue/src/lib.rs", "pub mod text;", base=c)
        self.write("testvm/og2/og2", "#!/bin/sh\n", base=c)
        if git:
            g = ["git", "-C", c, "-c", "user.name=t", "-c", "user.email=t@t", "-c", "commit.gpgsign=false"]
            subprocess.run(["git", "init", "-q", c], check=True)
            self.write(".gitignore", "target/\n", base=c)
            subprocess.run(g + ["add", "-A"], check=True)
            subprocess.run(g + ["commit", "-qm", "init"], check=True)
        return c

    def overlay(self):
        o = os.path.join(self.tmp, "overlay")
        self.write("holt/fuzz_api.rs", "pub fn parse_udev() {}\n", base=o)
        return o

    def test_real_checkout_is_clean(self):
        self.assertEqual(W.leak_check(og2test.REPO), [])

    def test_leak_refused(self):
        c = self.checkout(git=False)
        self.assertEqual(W.leak_check(c), [])
        self.write("rescue/src/text.rs", "// OG2-PLANT\n", base=c)
        self.write("holt/src/lib.rs", "pub mod json;\n" + W.OVERLAY_LINE + "\n", base=c)
        hits = W.leak_check(c)
        self.assertEqual(sorted(hits), [("holt/src/lib.rs", "OG2-OVERLAY"), ("rescue/src/text.rs", "OG2-PLANT")])
        with self.assertRaises(Og2Error):
            W.refuse_leaks(c)
        with self.assertRaises(Og2Error):
            W.make(os.path.join(self.tmp, "wt"), checkout=c)

    def test_overlay_into_a_copy_once(self):
        c = self.checkout(git=False)
        o = self.overlay()
        got = W.apply_overlay(c, o)
        self.assertEqual(got, {"holt": ["fuzz_api.rs"]})
        W.apply_overlay(c, o)
        with open(os.path.join(c, "holt", "src", "lib.rs")) as f:
            self.assertEqual(f.read().count(W.OVERLAY_LINE), 1)
        self.assertTrue(os.path.isfile(os.path.join(c, "holt", "src", "fuzz_api.rs")))
        with open(os.path.join(c, "rescue", "src", "lib.rs")) as f:
            self.assertNotIn("OG2-OVERLAY", f.read())
        with self.assertRaises(Og2Error):
            W.apply_overlay(og2test.REPO, o)
        self.assertEqual(W.apply_overlay(c, os.path.join(self.tmp, "none")), {})

    def test_overlay_by_apply_sh_when_there(self):
        c = self.checkout(git=False)
        o = os.path.join(self.tmp, "ov2")
        self.write("apply.sh", 'echo "// OG2-OVERLAY" >>"$1/holt/src/lib.rs"; echo "apply.sh: $1 overlaid"\n', base=o)
        got = W.apply_overlay(c, o)
        self.assertEqual(got, {"apply.sh": f"apply.sh: {c} overlaid"})
        self.write("apply.sh", "echo no >&2; exit 1\n", base=o)
        with self.assertRaises(Og2Error):
            W.apply_overlay(c, o)

    def test_make_frozen_head_or_worktree(self):
        c = self.checkout()
        self.write("holt/src/json.rs", "pub fn parse() { /* edited */ }\n", base=c)
        dest = os.path.join(self.tmp, "og2-wt")
        rec = W.make(dest, checkout=c, overlay=self.overlay())
        self.assertRegex(rec["commit"], r"^[0-9a-f]{40}$")
        self.assertFalse(rec["worktree"])
        with open(os.path.join(dest, "holt", "src", "json.rs")) as f:
            self.assertNotIn("edited", f.read())
        with open(os.path.join(dest, "holt", "src", "lib.rs")) as f:
            self.assertIn(W.OVERLAY_LINE, f.read())
        self.assertFalse(os.path.exists(os.path.join(dest, "holt", "target")))
        rec = read_json(os.path.join(dest, ".og2-wt.json"))
        self.assertEqual(rec["overlay"], {"holt": ["fuzz_api.rs"]})
        from og2lib import ledger
        self.assertNotEqual(rec["holt_code"], ledger.holt_code(dest))   # the code's before the overlay
        self.assertEqual(W.leak_check(c), [])                   # the checkout itself untouched
        rec = W.make(dest, checkout=c, worktree=True, overlay=self.overlay())
        self.assertTrue(rec["worktree"])
        self.assertEqual(rec["holt_code"], ledger.holt_code(c))
        with open(os.path.join(dest, "holt", "src", "json.rs")) as f:
            self.assertIn("edited", f.read())
        self.assertFalse(os.path.exists(os.path.join(dest, "holt", "target")))

    def test_push(self):
        rem = og2test.FakeRemote()
        got = W.push(rem, ["copland", "cage"], "/x/og2-wt")
        self.assertEqual(got, {"copland": (0, ""), "cage": (0, "")})
        self.assertEqual([c[1] for c in rem.calls], ["copland", "cage"])


class TargetsLock(unittest.TestCase):
    def test_the_inventory_step_needs_no_lock_and_no_dependency(self):
        """og2-targets' Cargo.lock is not in git, so `og2 self-test` can't ask for it (--locked); it stays offline,
        and pinned with nothing to pin: og2-targets has path dependencies alone, holt and rescue none."""
        argv = og2test.load_cli().inventory_argv()
        self.assertIn("--offline", argv)
        self.assertNotIn("--locked", argv)
        want = {"testvm/og2/targets": {"bko-holt": "holt", "bko-rescue": "rescue"}, "holt": {}, "rescue": {}}
        for crate, deps in want.items():
            d, got, sec = os.path.join(og2test.REPO, crate), {}, ""
            with open(os.path.join(d, "Cargo.toml"), encoding="utf-8") as f:
                for ln in (x.split("#")[0].strip() for x in f):
                    if ln.startswith("["):
                        sec = ln.strip("[]")
                        self.assertNotRegex(sec, r"dependencies\.", crate)       # [dependencies.NAME]
                    elif ln and sec.endswith("dependencies"):
                        m = re.fullmatch(r'([\w-]+) = \{ path = "([^"]+)" \}', ln)
                        self.assertTrue(m, f"{crate}: {ln}: not a path dependency alone")
                        got[m.group(1)] = os.path.relpath(os.path.join(d, m.group(2)), og2test.REPO)
            self.assertEqual(got, deps, crate)


if __name__ == "__main__":
    unittest.main()
