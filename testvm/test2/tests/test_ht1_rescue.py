"""HT_VARIANT=rescue in ht1.sh and ht1-bsd.sh as HoltTest2's cells GUEST+rescue run it
(docs/design/rescue-tui.md, "The +rescue cells"): which bko-rescue and bko-holt go onto the
pinned image in a Test2 run and by hand, the run's name and variant, when it writes a ledger
row, and what its records say of the two binaries.  The drivers' "# t2-only: rescue" blocks
and ht1-lib.sh's ht_holt_pick run in bash with stub tools: no VM, no root, no host."""

import hashlib
import os
import re
import sys
import tempfile
import unittest
from pathlib import Path

TESTS = Path(__file__).resolve().parent
sys.path.insert(0, str(TESTS))
sys.path.insert(0, str(TESTS.parent))
from t2lib import rows_holt  # noqa: E402
from test_ht1_cmp import BSD, HOLT, HT1, LIB, bash, blocks, function  # noqa: E402


SHA256SUM = 'command -v sha256sum >/dev/null || { sha256sum() { shasum -a 256 "$@"; }; export -f sha256sum; }\n'


def block(path, word):
    """The one rescue block of PATH that has WORD."""
    (b,) = [b for b in blocks(path, "rescue") if word in b]
    return b


def sha(path):
    return hashlib.sha256(Path(path).read_bytes()).hexdigest()


class Case(unittest.TestCase):
    #        driver, guest, platform
    DRIVERS = ((HT1, "debian13", "linux"), (BSD, "netbsd11", "netbsd"))

    def setUp(self):
        t = tempfile.TemporaryDirectory(prefix="ht1-rescue-")
        self.addCleanup(t.cleanup)
        self.t = Path(t.name)
        self.w, self.code = self.t / "work", self.t / "holt-bin" / ("c" * 40)
        self.bin = self.t / "tools"
        for name in ("mmd", "mcopy", "mdir", "qemu-io"):
            self.exe(self.bin / name, "#!/bin/sh\n")
        for _, _, plat in self.DRIVERS:
            self.exe(self.pin(plat) / "bko-rescue", f"the pin's bko-rescue, {plat}\n")
            self.exe(self.pin(plat) / "bko-holt", f"the pin's bko-holt, {plat}\n")
            self.exe(self.w / "rescue-bin" / plat / "bko-rescue", f"rescue-bin's, {plat}\n")
            self.exe(self.code / plat / "bko-holt", f"CODE's bko-holt, {plat}\n")
        self.exe(self.t / "mine" / "bko-rescue", "another bko-rescue\n")
        self.exe(self.t / "mine" / "bko-holt", "another bko-holt\n")

    @staticmethod
    def exe(path, text):
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text)
        path.chmod(0o755)

    def pin(self, plat):
        return self.t / "img-pin" / plat

    def t2_env(self, **more):
        return dict({"T2_CELLS": "/x/cells.json", "HT_HOLT_BIN": str(self.code)}, **more)

    def run_blocks(self, path, guest, plat, env, after=""):
        """The driver's blocks up to its picks, with what comes between them that they read."""
        setup, gv = block(path, "RESCUE_INPUTS=("), block(path, "GV=$G-rescue")
        pick = [b for b in blocks(path, "rescue") if "ht_holt_pick" in b and "RESCUE_INPUTS=(" not in b]
        self.assertEqual(len(pick), 1, path.name)
        lib = "ht_die() { echo \"DIE $*\" >&2; exit 2; }\nht_t2_row() { echo row; }\n" + function(LIB, "ht_holt_pick")
        # (+img's own lines, between the blocks: the pin's binaries, HOLT in ht1.sh; ht1-bsd.sh
        # picks HOLT after them.)
        img = 'export HT_HOLT=$IMG_PIN/bko-holt\n'
        head, tail = ("", "HOLT=$HT_HOLT\n") if path == HT1 else ("VARIANT=${HT_VARIANT:-}\n", "")
        last = "" if path == HT1 else 'ht_holt_pick "$PLAT"\n'
        return bash("set -uo pipefail\n" + lib
                    + f"W={self.w} HERE={HOLT} T={HOLT.parent} G={guest} PLAT={plat} IMG_PIN={self.pin(plat)} RUN=r1 GV={guest}-img\n"
                    + head + setup + gv + img + tail + pick[0] + last
                    + 'echo "GV=$GV"; echo "variant=${HT_VARIANT:-}"; echo "holt=$HOLT"\n'
                    + 'echo "put_rescue=${HT_RESCUE_BIN:-}"; echo "put_holt=${HT_RESCUE_HOLT:-}"; echo "ht_holt=${HT_HOLT:-unset}"\n'
                    + "ht_t2_row\n" + after,
                    dict({"HT_VARIANT": "rescue", "PATH": f"{self.bin}:{os.environ['PATH']}"}, **env))

    def got(self, r):
        self.assertEqual((r.returncode, r.stderr), (0, ""), r)
        return dict(line.split("=", 1) for line in r.stdout.splitlines() if "=" in line), "row" in r.stdout.split()


class Binaries(Case):
    def test_a_test2_run_puts_the_next_images_two_on_it(self):
        """rescue-bin's bko-rescue and the run's own bko-holt (HT_HOLT_BIN's, CODE's build),
        never the pin's: its PASS is about what the next image will carry."""
        for path, guest, plat in self.DRIVERS:
            with self.subTest(driver=path.name):
                out, row = self.got(self.run_blocks(path, guest, plat, self.t2_env()))
                self.assertEqual(out, {"GV": f"{guest}-rescue", "variant": "rescue",
                                       "holt": f"{self.code}/{plat}/bko-holt", "put_holt": f"{self.code}/{plat}/bko-holt",
                                       "put_rescue": f"{self.w}/rescue-bin/{plat}/bko-rescue",
                                       "ht_holt": "unset"})     # (so the row is CODE's: rows_holt.code_build)
                self.assertTrue(row)

    def test_by_hand_the_pins_own_pair(self):
        for path, guest, plat in self.DRIVERS:
            with self.subTest(driver=path.name):
                out, row = self.got(self.run_blocks(path, guest, plat, {}))
                pin = f"{self.pin(plat)}/bko-holt"
                self.assertEqual(out, {"GV": f"{guest}-rescue", "variant": "rescue", "holt": pin, "put_holt": "", "put_rescue": "",
                                       "ht_holt": pin})
                self.assertTrue(row, "evidence for that image's own pair")

    def test_the_files_named_come_first(self):
        mine = {"HT_RESCUE_BIN": str(self.t / "mine/bko-rescue"), "HT_RESCUE_HOLT": str(self.t / "mine/bko-holt")}
        for path, guest, plat in self.DRIVERS:
            for env in (mine, self.t2_env(**mine)):
                with self.subTest(driver=path.name, t2="T2_CELLS" in env):
                    out, _ = self.got(self.run_blocks(path, guest, plat, env))
                    self.assertEqual((out["put_rescue"], out["put_holt"], out["holt"], out["ht_holt"]),
                                     (mine["HT_RESCUE_BIN"],) + (mine["HT_RESCUE_HOLT"],) * 3)

    def test_a_test2_run_with_no_rescue_bin_refuses(self):
        """Never on with the pin's own instead: the plan keyed the cell to rescue-bin's."""
        for path, guest, plat in self.DRIVERS:
            f = self.w / "rescue-bin" / plat / "bko-rescue"
            for how in ("not executable", "missing"):
                with self.subTest(driver=path.name, how=how):
                    f.chmod(0o644) if how == "not executable" else f.unlink()
                    r = self.run_blocks(path, guest, plat, self.t2_env())
                    self.assertEqual((r.returncode, r.stdout), (2, ""), r)
                    self.assertIn(f"HT_RESCUE_BIN: no executable {f}", r.stderr)
            self.assertEqual(self.run_blocks(path, guest, plat, {}).returncode, 0, "by hand it isn't asked for")

    def test_a_file_that_isnt_one_refuses(self):
        for path, guest, plat in self.DRIVERS:
            for v in ("HT_RESCUE_BIN", "HT_RESCUE_HOLT"):
                r = self.run_blocks(path, guest, plat, {v: str(self.t / "mine")})     # (a directory: -x of it is true)
                self.assertEqual((r.returncode, r.stdout), (2, ""), (path.name, v, r))
                self.assertIn(f"{v}: no executable {self.t}/mine", r.stderr)

    def test_another_variant_has_none_of_it(self):
        for path, guest, plat in self.DRIVERS:
            r = self.run_blocks(path, guest, plat, self.t2_env(HT_VARIANT="img"))
            out, row = self.got(r)
            self.assertEqual((out["GV"], out["variant"], out["put_rescue"], out["put_holt"], out["holt"], row),
                             (f"{guest}-img", "img", "", "", f"{self.pin(plat)}/bko-holt", True), path.name)


class Rows(Case):
    def test_full_mode_is_no_cells_run(self):
        """Plain mode's directory is the cell's and its hook ht1-lib.sh's; full mode writes no row."""
        for path, guest, plat in self.DRIVERS:
            for env in ({}, self.t2_env()):
                r = self.run_blocks(path, guest, plat, dict(env, HT_RESCUE_UI="full"))
                self.assertEqual(r.returncode, 0, r)
                self.assertIn(f"GV={guest}-rescue-full\n", r.stdout)
                self.assertNotIn("row", r.stdout.split())
                self.assertIn("no Test2 ledger row (HT_RESCUE_UI=full is no cell's run", r.stderr)
            self.assertEqual(self.run_blocks(path, guest, plat, {"HT_RESCUE_UI": "mouse"}).returncode, 2)

    def test_a_run_over_a_rest_server_is_no_cells_run(self):
        """ht1.sh's HT_RESCUE_REST=1 in plain mode: its directory is the cell's, its repository isn't."""
        for name in ("restic-rest-server", "setpriv"):
            self.exe(self.bin / name, "#!/bin/sh\n")
        path, guest, plat = self.DRIVERS[0]
        for env in ({}, self.t2_env()):
            r = self.run_blocks(path, guest, plat, dict(env, HT_RESCUE_REST="1"))
            self.assertEqual(r.returncode, 0, r)
            self.assertIn(f"GV={guest}-rescue\n", r.stdout)
            self.assertNotIn("row", r.stdout.split())
            self.assertIn("no Test2 ledger row (HT_RESCUE_REST=1 is no cell's run", r.stderr)
        self.assertEqual(self.run_blocks(path, guest, plat, {"HT_RESCUE_REST": "yes"}).returncode, 2)

    def test_the_manifest_names_the_one_driven(self):
        """logs/manifest.txt's sha256 lines: the driver's inputs, and the bko-rescue this run drives."""
        for path, guest, plat in self.DRIVERS:
            m = re.search(r"^\[\[ -z \$RESCUE \]\] \|\| for f in .*?^done >>.*?\n", block(path, 'RESCUE_INPUTS[@]}" "'), re.M | re.S).group(0)
            for env, want in ((self.t2_env(), self.w / "rescue-bin" / plat / "bko-rescue"), ({}, self.pin(plat) / "bko-rescue")):
                out = self.t / "r" / "logs"
                out.mkdir(parents=True, exist_ok=True)
                (out / "manifest.txt").write_text("env HT_VARIANT=rescue\n")
                r = self.run_blocks(path, guest, plat, env,
                                    after=f"R={out.parent}\n" + SHA256SUM + m)
                self.assertEqual(r.returncode, 0, r)
                text = (out / "manifest.txt").read_text()
                self.assertIn(f"sha256 {sha(want)} {want}\n", text, path.name)
                self.assertIn(f"sha256 {sha(HOLT / 'rescue-drive.py')} {HOLT / 'rescue-drive.py'}\n", text)


class Verdict(Case):
    def test_a_harness_fault_before_bko_rescue_starts_stays_one(self):
        """verify, on the empty disks, would make the row a FAIL at the sha256 of a bko-rescue that
        never ran, and ImgTest2 refuses that platform's image for one."""
        for path, _, _ in self.DRIVERS:
            line = lambda rx: re.search(rf"^{rx}\n", path.read_text(), re.M | re.S).group(0)
            r = bash("set -uo pipefail\nfails=0 hfails=0 HARNESS_WHY= IMG_HARNESS= VARIANT=img RESCUE=1 RESCUE_FAILED=\n"
                     + 'say() { echo "$*"; }; bad() { say "FAIL $*"; fails=$((fails + 1)); }\n' + line(r"harness\(\) \{[^\n]*")
                     + 'rescue_config() { harness "config partition: x"; return 1; }; ht_phase_start() { :; }; ht_phase_end() { :; }\n'
                     + "phase_rebuild() {\n" + block(path, "rescue_config || return") + "say went on\n}\n"
                     + "phase_verify() {\n" + block(path, "verify not run") + 'bad "restored boots: no SSH"\n}\n'
                     + "PHASES=(rebuild verify)\n" + line(r'for p in "\$\{PHASES\[@\]\}"; do(?: [^\n]*; done|\n.*?^done)')
                     + line(r"\[\[ -n \$IMG_HARNESS \]\] \|\| [^\n]*") + 'say "RESULT: $fails; harness: $IMG_HARNESS"\n')
            self.assertEqual((path.name, r.returncode, r.stderr), (path.name, 0, ""))
            self.assertEqual(r.stdout.splitlines()[-1], "RESULT: 1; harness: config partition: x", (path.name, r.stdout))


class OnTheImage(Case):
    """rescue_rebuild up to its note, with a directory for the image: the two binaries go onto it
    whole, and logs/rescue-image.txt says which it had and which the run drove."""

    def rebuild(self, path, plat, env, fail="none"):
        image, r = self.t / f"image-{plat}", self.t / f"r-{plat}"
        for n in ("bko-rescue", "bko-holt", "console", "bko-store"):
            self.exe(image / n, f"#!/bin/sh\necho {n} 0.1.0\n")
        (r / "logs").mkdir(parents=True, exist_ok=True)
        body = function(path, "rescue_rebuild")
        # (The image's paths; stick/layer's own are this copy's files.)
        body = re.sub(r"(?<!layer)/usr/(?:local/bin|lib/backotter|local/lib/backotter)/", f"{image}/", body)
        # sshk KEY COMMAND runs it here, but for the root's remount and the put FAIL names; put KEY FILE PATH.
        out = bash("set -uo pipefail\n" + SHA256SUM
                   + f'sshk() {{ case $2 in "mount "*) echo "$2" ;; *"/{fail}.rt14"*) return 1 ;; *) bash -c "$2" ;; esac; }}\n'
                   + f'put() {{ [[ $3 != */{fail}.rt14 ]] || return 1; cat "$2" >"$3" && chmod 755 "$3"; }}\n'
                   + 'harness() { echo "HARNESS $*"; }; vm_down() { echo down; }; say() { echo "$*"; exit 0; }\n'
                   + f"rkey=k T={HOLT.parent} PLAT={plat} R={r} IMG_BIN={image} RHOLT={image}/bko-holt geli= sr= map=()\n"
                   + body + "rescue_rebuild decoy 1\n", env)
        return out, image, (r / "logs" / "rescue-image.txt").read_text()

    def new(self, plat):
        for n in ("bko-rescue", "bko-holt"):
            self.exe(self.t / f"new-{plat}" / n, f"#!/bin/sh\necho {n} 0.1.1\n")
        return {"HT_RESCUE_BIN": f"{self.t}/new-{plat}/bko-rescue", "HT_RESCUE_HOLT": f"{self.t}/new-{plat}/bko-holt"}

    def test_the_two_go_onto_it_and_the_record_says_so(self):
        for path, _, plat in self.DRIVERS:
            env = self.new(plat)
            r, image, text = self.rebuild(path, plat, env)
            self.assertEqual((path.name, r.returncode, r.stderr), (path.name, 0, ""))
            self.assertIn(f"HT_RESCUE_HOLT's bko-holt ({env['HT_RESCUE_HOLT']}", r.stdout)
            for n, v in (("bko-rescue", "HT_RESCUE_BIN"), ("bko-holt", "HT_RESCUE_HOLT")):
                self.assertEqual((image / n).read_text(), Path(env[v]).read_text(), (path.name, n))
            self.assertTrue(text.startswith("image: bko-rescue 0.1.0\n"), text)
            # (rows_holt reads the lines from "now:" on: the row's two sha256s)
            self.assertEqual(rows_holt.rescue_drove(text), {"version": "bko-rescue 0.1.1", "bko-rescue": sha(env["HT_RESCUE_BIN"]),
                                                            "bko-holt": sha(env["HT_RESCUE_HOLT"])}, (path.name, text))

    def test_by_hand_the_images_own_stay(self):
        for path, _, plat in self.DRIVERS:
            r, image, text = self.rebuild(path, plat, {})
            self.assertEqual((path.name, r.returncode, r.stderr), (path.name, 0, ""))
            own = {"version": "bko-rescue 0.1.0", "bko-rescue": sha(image / "bko-rescue"), "bko-holt": sha(image / "bko-holt")}
            self.assertEqual(rows_holt.rescue_drove(text), own, (path.name, text))
            self.assertIn("0.1.0", (image / "bko-holt").read_text())

    def test_one_that_doesnt_go_on_ends_it(self):
        """The harness's FAIL, never a run that drives the other one: no "now:", so no digest in the row."""
        for path, _, plat in self.DRIVERS:
            for n, v in (("bko-rescue", "HT_RESCUE_BIN"), ("bko-holt", "HT_RESCUE_HOLT")):
                r, image, text = self.rebuild(path, plat, self.new(plat), fail=n)
                self.assertIn(f"HARNESS rescue image: {v}'s {n} couldn't be put on it (logs/rescuer-setup.log)\ndown\n", r.stdout, path.name)
                self.assertEqual(rows_holt.rescue_drove(text), {}, (path.name, n, text))
                self.assertIn("0.1.0", (image / n).read_text())


if __name__ == "__main__":
    unittest.main()
