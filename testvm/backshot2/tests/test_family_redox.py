"""families/redox.py's tier 1 (A6, 2026-12-20): Redox, read off its disks, runs its tiers 1
through bs2-offline.sh as Sculpt OS does: built, not tier 0 only; 20 tier 1 cases and no
tier 2 (BIOS); its driver, preparation and room; bs2-host apply on its cases; the
BackShot2All plan with the hosts stood in; and bs2-offline.sh's Redox path as far as it goes
without a VM (its refusals, the checks its verdict reads).  Nothing here reaches a host."""

import contextlib
import io
import os
import subprocess
import tempfile
import unittest
from unittest import mock

import corpus_cases as K
from bs2lib import allrun as AR, case as C, families as F, reuse as RU, room as RM, sources as S, tier1 as T1
from test_bs2_all import B, HOSTS, RUN_HOSTS, fake_held
from test_family_sculpt import _bash

G_ = "redox"
BS2 = K.BS2
SH = os.path.join(BS2, "bs2-offline.sh")


class Family(unittest.TestCase):
    def test_hooks(self):
        h = F.hooks(G_, K.dump(G_))
        self.assertEqual((h.names, h.tier0, h.tier1, h.grow_only), (["redox"], "plan", "offline", True))
        self.assertIsNone(h.recipe(K.dump(G_)))   # (no RedoxFS recipe: the module's docstring says why)

    def test_its_cases_carry_what_bs2_offline_takes(self):
        # One disk, a target never smaller, no --reformat, --fit-largest, --new-uuids or content:
        # what phase_source's checks of bs2-info.sh refuse otherwise.
        d = K.dump(G_)
        for c in K.cases(G_):
            o = c["load_options"]
            self.assertFalse({"--reformat", "--fit-largest", "--new-uuids", "--no-nvram", "--removable"} & set(o), c)
            self.assertIsNone(c.get("content"), c)
            self.assertLessEqual(set((c.get("target") or {})), {"vdb"})
        self.assertEqual(len(d["storage"]["disks"]), 1)
        self.assertTrue(any(c.get("snapshots") for c in K.cases(G_)), "some --snapshot cases (changes between)")


class Sources(unittest.TestCase):
    def test_built_and_read_offline(self):
        c = S.classify(G_)
        self.assertEqual((c.status, c.piece), (S.BUILT, None))
        self.assertIn("read off it (redox)", c.why)
        self.assertTrue(S.offline(G_))
        self.assertFalse(S.uefi(G_))
        self.assertNotIn(G_, S.tier0_only())
        self.assertIn(G_, S.others())

    def test_counts_and_room(self):
        self.assertIn(G_, B.OTHER_SOURCES)
        self.assertNotIn(G_, B.TIER0_SOURCES)
        self.assertEqual((B.n_of(20, G_), B.tier2_of(G_, list(B.SOURCES))), (20, 0))
        self.assertEqual(AR.counts(B.SOURCES, B.tier2_of, B.ALPINE_SOURCES)[G_], (1000, 20, 0))
        self.assertEqual(S.secs(G_, 1), (120, "est."))      # (0.7 of HoltTest1's 150 s, at least 120)
        self.assertEqual(RM.need(G_), (2, 4))               # (holttest1d/ram-sizes.tsv's row)

    def test_not_skipped(self):
        sk = AR.skipped(S.table())
        self.assertNotIn(G_, {x["name"] for x in sk})


class Driver(unittest.TestCase):
    def test_which_driver(self):
        self.assertEqual(T1.driver(G_, "/t", "/b"), "/b/bs2-offline.sh")
        self.assertEqual((RU.drivers(G_), RU.prep_files(G_)), (RU.OFFLINE_DRIVERS, RU.OFFLINE_PREP_FILES))

    def test_apply_on_a_snapshot_case(self):
        c = next(c for c in K.cases(G_) if c.get("snapshots"))
        with tempfile.TemporaryDirectory() as t:
            C.write(f"{t}/c.case", c)
            r = subprocess.run(["python3", os.path.join(BS2, "bs2-host"), "apply", f"{t}/c.case",
                                os.path.join(S.CORPUS, G_, "src.json"), f"{t}/drifted.json", "--tier", "1", "--uefi", "0"],
                               capture_output=True, text=True)
        self.assertEqual(r.returncode, 0, r.stderr)
        out = r.stdout.splitlines()
        self.assertIn(f"BS2_SNAPS={c['snapshots']['count']} BS2_RESTORE={c['snapshots']['restore']}", out)
        for want in ("BS2_REFORMAT=()", "BS2_CONTENT=0", "BS2_SHARE_BACKUP=0"):
            self.assertIn(want, out)
        self.assertTrue(any(l.startswith("BS2_TARGETS=(") and len(l.split()) == 1 for l in out), out)


class Plan(unittest.TestCase):
    def test_backshot2all_plan_runs_its_tiers(self):
        have = {h: set(B.SOURCES) for h in HOSTS}
        out, err = io.StringIO(), io.StringIO()
        with mock.patch.object(B, "RUN_HOSTS", RUN_HOSTS), mock.patch.object(B, "held", fake_held(have)), \
                mock.patch.dict(B.LISTED, clear=True), mock.patch.dict(B.CEILINGS, clear=True), \
                mock.patch.dict(B.SCRATCH, clear=True), mock.patch.dict(B.COUNTS, {"sweep": AR.T0}), \
                mock.patch.object(B, "rooms_of", lambda so: {h: {"free": 500 << 30, "sources": {}} for h in so}), \
                mock.patch.object(RM, "GROW_SAMPLE", 5), \
                contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
            # (GROW_SAMPLE: the largest cases' room estimated over 5 seeds a source and tier, not
            # 200, which was 40 s of CPU here: test_bs2_lane.py holds that estimate to bs2-host's.)
            B.all_plan()
        t = out.getvalue()
        self.assertRegex(t, r"(?m)^redox +\S+ +1000 +20 +0 ")
        self.assertRegex(t, r"(?m)^haiku6 +\S+ +1000 +20 +0 ")   # (Haiku's tier 1 too, 2026-12-20)
        self.assertFalse([l for l in t.splitlines() if l.startswith("SKIPPED (A6")], "nothing of A6 SKIPPED")


class OfflineScript(unittest.TestCase):
    def env(self, **kw):
        e = {k: v for k, v in os.environ.items() if not k.startswith(("BS2_", "HT_"))}
        e.update(HT_VARIANT="bs2", HT_HOLT="/bin/sh", BS2_NAME="x", BS2_HOST="y", BS2_CASE="z")
        e.update(kw)
        return e

    def run_sh(self, g, env):
        return subprocess.run([_bash(), SH, g, "t"], env=env, capture_output=True, text=True)

    def test_refusals(self):
        with tempfile.TemporaryDirectory() as t:
            tools, vms = f"{t}/tools", f"{t}/vms"
            os.makedirs(tools)
            os.makedirs(f"{vms}/redox")
            r = self.run_sh("haiku6", self.env())
            self.assertEqual(r.returncode, 2, r.stderr)
            self.assertIn("Sculpt OS or Redox only", r.stderr)
            r = self.run_sh(G_, self.env(BS2_REDOX_TOOLS=tools))
            self.assertEqual(r.returncode, 2, r.stderr)
            self.assertIn("needs redoxfs and redoxfs-mkfs in " + tools, r.stderr)
            for n in ("redoxfs", "redoxfs-mkfs"):
                with open(f"{tools}/{n}", "w") as f:
                    f.write("#!/bin/sh\nexit 0\n")
                os.chmod(f"{tools}/{n}", 0o755)
            env = self.env(BS2_REDOX_TOOLS=tools, BS2_VMS=vms, HT_RECORDS=f"{t}/rec", HT_WORK=f"{t}/work", HT_RAM="0")
            r = self.run_sh(G_, env)
            self.assertEqual(r.returncode, 2, r.stderr)
            self.assertIn(f"no {vms}/redox/redox.qcow2 or no vm-run-options", r.stderr)
            open(f"{vms}/redox/redox.qcow2", "w").close()
            with open(f"{vms}/redox/vm-run-options", "w") as f:
                f.write("--q35 --no-vga --disk-bus sata --nic e1000\n")
            r = self.run_sh(G_, env)
            self.assertEqual(r.returncode, 2, r.stderr)
            self.assertIn(f"no {vms}/redox/root-password", r.stderr)
            # (With it, the run goes on to ht1-lib.sh's run lock in /run/lock: a test host's, not here.)
            self.assertFalse(os.path.exists(f"{t}/rec") or os.path.exists(f"{t}/work"), "nothing written before the refusals")

    def test_the_redox_path(self):
        subprocess.run(["bash", "-n", SH], check=True)
        with open(SH) as f:
            text = f.read()
        for want in ('"$REDOX_TOOLS/redoxfs" -d "$loop" "$3"',          # (FUSE, in the foreground of its own job)
                     'fusermount3 -u "$1"', 'wait "$FS_PID"',              # (its writes done before the loop device goes)
                     'python3 "$T/redox/console.py" "$sock" "$gdir/root-password"',
                     "uname -s; cat /etc/hostname", "grep -qx Redox",
                     "install -m 755 /mnt/share/\\$t /usr/local/sbin/\\$t",  # (load's redoxfs-mkfs in the rescuer)
                     "na=(--no-atime)", "umask 022"):
            self.assertIn(want, text)
        # What the verdict reads of the Redox path's lines: the rig's (tier1.HARNESS) or a FAIL.
        for line, v in (("FAIL source boots under BIOS: no root login on its serial console in 600 s: x (logs/source-*)", "HARNESS"),
                        ("FAIL mount the source by redoxfs (logs/backup-mount.log)", "HARNESS"),
                        ("FAIL mount the source: it didn't unmount (logs/backup-mount.log)", "HARNESS"),
                        ("FAIL rescuer setup", "HARNESS"),
                        ("FAIL the restored disk boots by itself under BIOS: x (logs/restored-*)", "FAIL"),
                        ("FAIL mount the restored root here (logs/verify-mount.log)", "FAIL")):
            rep = f"HoltTest1 x, run y, z, phases: source\n== source: x\n{line}\nRESULT: FAIL (1)\n"
            self.assertEqual(T1.verdict_of(rep)[0], v, line)


if __name__ == "__main__":
    unittest.main()
