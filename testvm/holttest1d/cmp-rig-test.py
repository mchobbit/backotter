#!/usr/bin/env python3
"""cmp-rig.py's self-test: its judges on records made up here, and cmp-loop.sh's
rescuer boots (r_up) with a fake ssh; no VM.  Anywhere:

  python3 testvm/holttest1d/cmp-rig-test.py
"""

from __future__ import annotations

import contextlib
import importlib.util
import io
import json
import os
import re
import subprocess
import tempfile
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
spec = importlib.util.spec_from_file_location("cmp_rig", os.path.join(HERE, "cmp-rig.py"))
rig = importlib.util.module_from_spec(spec)
spec.loader.exec_module(rig)

SNAP_SUM = "0" * 64
SUMS = {"rawvg/rand": "a" * 64, "rawvg/table": "b" * 64, "rawvg/thin": "c" * 64, "rawvg/snap": "d" * 64}


def dump(lvs=("pool", "rand", "snap", "table", "thin"), raw=("rand", "table", "thin", "snap")):
    return {
        "storage": {
            "lvm": {"volume_groups": [{"name": "rawvg", "logical_volumes": [
                {"name": n, "size_bytes": 104857600} for n in lvs]}]},
            "backup_sources": [{"fstype": "raw", "source": f"/dev/rawvg/{n}", "path": f"/.bko-holt/raw/rawvg/{n}.img"} for n in raw]
            + [{"fstype": "ext4", "source": "/dev/vdb2", "path": "/"}],
        }
    }


def w(path, text):
    os.makedirs(os.path.dirname(path), exist_ok=True)
    with open(path, "w", encoding="utf-8") as f:
        f.write(text)


def lv_lines(table):
    return "".join(f"{n} {sz} {h} {z}\n" for n, (sz, h, z) in sorted(table.items()))


class Loop:
    """A cmp-loop.sh OUT: every side passing, unless a test changes it."""

    def __init__(self, d, case, sides=("fix", "base")):
        self.d, self.case, self.sides = d, case, sides
        w(f"{d}/case", case + "\n")
        w(f"{d}/sides", "\n".join(sides) + "\n")
        b = case == "rawvol-B"
        src = dump() if b else dump(lvs=("pool", "rand", "table", "thin"), raw=("rand", "table", "thin"))
        for s in sides:
            w(f"{d}/src/dump-{s}.json", json.dumps(src))
            w(f"{d}/src/dump-{s}.rc", "0\n")
        w(f"{d}/src/layout.json", json.dumps(src))
        table = {n: ("104857600", h, "no") for n, h in SUMS.items() if b or n != "rawvg/snap"}
        w(f"{d}/src/lv.txt", lv_lines(table))
        for s in sides:
            sd = f"{d}/{s}"
            w(f"{sd}/plan.txt", "the plan\n" + ("rawvg/snap comes back empty\n" if b else ""))
            w(f"{sd}/plan.rc", "4\n" if b and s == "base" else "0\n")
            if not b:
                self.restored(sd, table, src)
                continue
            edges = "vdb 4294967296 x y\nvdc 536870912 x y\n"
            w(f"{sd}/edges-0.txt", edges)
            for k, a in ((1, "none"), (2, "--accept-empty rawvg/thin"), (3, "--accept-empty rawvg/snap")):
                w(f"{sd}/try-{k}.args", a + "\n")
                lv = None if s == "base" or k > 1 else "rawvg/snap"
                w(f"{sd}/try-{k}-plan.json", json.dumps({"plan": {"problems": [{"code": "raw_image_missing", "lv": lv}]}}))
                w(f"{sd}/try-{k}-plan.rc", "4\n")
                if s == "fix" and k == 3:
                    w(f"{sd}/try-{k}.rc", "0\n")
                    break
                w(f"{sd}/try-{k}.rc", "4\n")
                w(f"{sd}/edges-{k}.txt", edges)
            w(f"{sd}/proceeded", "3\n" if s == "fix" else "\n")
            if s == "fix":
                dt = dict(table)
                dt["rawvg/snap"] = ("104857600", SNAP_SUM, "yes")
                self.restored(sd, dt, src, judge_rc=1,
                              judge="DIFF storage.lvm.volume_groups.0.logical_volumes.2.origin: \"thin\" -> null\n"
                                    "DIFF storage.dm_devices.4.dm.dm_name: \"rawvg-snap\" -> \"rawvg-snap\"\n")

    def restored(self, sd, table, dst, judge_rc=0, judge=""):
        for st in rig.STAGES:
            w(f"{sd}/load-{st}.rc", "0\n")
        w(f"{sd}/lv.txt", lv_lines(table))
        w(f"{sd}/dst.json", json.dumps(dst))
        w(f"{sd}/judge.txt", judge + f"{judge.count('DIFF')} differences\n")
        w(f"{sd}/judge.rc", f"{judge_rc}\n")
        w(f"{sd}/fsjudge.txt", "0 differences\n")
        w(f"{sd}/fsjudge.rc", "0\n")


def verdict(fn, d):
    lines, rc = fn(d)
    return lines, rc, lines[-1]


class TestRaws(unittest.TestCase):
    def test_list_and_leave_out(self):
        with tempfile.TemporaryDirectory() as t:
            w(f"{t}/l.json", json.dumps(dump()))
            got = rig.raws(f"{t}/l.json", ["rawvg/snap"])
            self.assertEqual(got, [f"rawvg {n} 104857600 /.bko-holt/raw/rawvg/{n}.img" for n in ("rand", "table", "thin")])

    def test_odd_source(self):
        with tempfile.TemporaryDirectory() as t:
            d = dump(raw=())
            d["storage"]["backup_sources"].append({"fstype": "raw", "source": "/dev/mapper/x", "path": "/.bko-holt/raw/x.img"})
            w(f"{t}/l.json", json.dumps(d))
            self.assertEqual(rig.raws(f"{t}/l.json"), ["? /dev/mapper/x ? /.bko-holt/raw/x.img"])


class TestMarker(unittest.TestCase):
    def test_found_and_not(self):
        with tempfile.TemporaryDirectory() as t:
            p = f"{t}/bad.raw"
            with open(p, "wb") as f:
                f.truncate(1 << 20)
                f.seek(9 * 512)
                f.write(b"BKO-CMP-ESP-MARK")
            self.assertEqual(rig.marker(p, b"BKO-CMP-ESP-MARK", 4096, 1 << 20), 9)
            self.assertIsNone(rig.marker(p, b"BKO-CMP-ESP-MARK", 8 * 1024, 1 << 20))


class TestLoop(unittest.TestCase):
    def test_a_pass(self):
        with tempfile.TemporaryDirectory() as t:
            Loop(t, "rawvol-A")
            lines, rc, last = verdict(rig.judge_loop, t)
            self.assertEqual((rc, last), (0, "RESULT: PASS"), "\n".join(lines))
            self.assertTrue(any("dump identity" in x and "the same" in x for x in lines))

    def test_a_plan_differs(self):
        with tempfile.TemporaryDirectory() as t:
            Loop(t, "rawvol-A")
            w(f"{t}/base/plan.txt", "another plan\n")
            lines, rc, last = verdict(rig.judge_loop, t)
            self.assertEqual(rc, 1)
            self.assertTrue(any(x.startswith("FAIL the sides' plan.txt") for x in lines), "\n".join(lines))

    def test_a_lv_hash_differs(self):
        with tempfile.TemporaryDirectory() as t:
            Loop(t, "rawvol-A")
            w(f"{t}/fix/lv.txt", lv_lines({"rawvg/rand": ("104857600", "e" * 64, "no"), "rawvg/table": ("104857600", "b" * 64, "no"),
                                           "rawvg/thin": ("104857600", "c" * 64, "no")}))
            lines, rc, _ = verdict(rig.judge_loop, t)
            self.assertEqual(rc, 1)
            self.assertTrue(any(x.startswith("FAIL fix: every LV") and "rawvg/rand" in x for x in lines), "\n".join(lines))

    def test_a_stage_fails(self):
        with tempfile.TemporaryDirectory() as t:
            Loop(t, "rawvol-A")
            w(f"{t}/base/load-restore.rc", "1\n")
            lines, rc, _ = verdict(rig.judge_loop, t)
            self.assertEqual(rc, 1)
            self.assertTrue(any(x.startswith("FAIL base: load --only restore") for x in lines))

    def test_b_pass(self):
        with tempfile.TemporaryDirectory() as t:
            Loop(t, "rawvol-B")
            lines, rc, last = verdict(rig.judge_loop, t)
            self.assertEqual((rc, last), (0, "RESULT: PASS"), "\n".join(lines))

    def test_b_base_writes(self):
        with tempfile.TemporaryDirectory() as t:
            Loop(t, "rawvol-B")
            w(f"{t}/base/edges-2.txt", "vdb 4294967296 CHANGED y\nvdc 536870912 x y\n")
            lines, rc, _ = verdict(rig.judge_loop, t)
            self.assertEqual(rc, 1)
            self.assertTrue(any(x.startswith("FAIL base: try 2 left") for x in lines), "\n".join(lines))

    def test_b_fix_names_no_lv(self):
        with tempfile.TemporaryDirectory() as t:
            Loop(t, "rawvol-B")
            w(f"{t}/fix/try-1-plan.json", json.dumps([{"code": "raw_image_missing", "lv": None}]))
            lines, rc, _ = verdict(rig.judge_loop, t)
            self.assertEqual(rc, 1)
            self.assertTrue(any(x.startswith("FAIL fix: try 1") for x in lines), "\n".join(lines))

    def test_b_fix_other_diff(self):
        with tempfile.TemporaryDirectory() as t:
            Loop(t, "rawvol-B")
            with open(f"{t}/fix/judge.txt", "a", encoding="utf-8") as f:
                f.write("DIFF storage.lvm.volume_groups.0.logical_volumes.1.size_bytes: 1 -> 2\n")
            lines, rc, _ = verdict(rig.judge_loop, t)
            self.assertEqual(rc, 1)
            self.assertTrue(any("1 not rawvg/snap's" in x for x in lines), "\n".join(lines))

    def test_b_snap_not_zero(self):
        with tempfile.TemporaryDirectory() as t:
            Loop(t, "rawvol-B")
            t2 = {n: ("104857600", h, "no") for n, h in SUMS.items()}
            w(f"{t}/fix/lv.txt", lv_lines(t2))
            lines, rc, _ = verdict(rig.judge_loop, t)
            self.assertEqual(rc, 1)
            self.assertTrue(any(x.startswith("FAIL rawvol-B fix: rawvg/snap all zeros") for x in lines), "\n".join(lines))

    def test_harness(self):
        with tempfile.TemporaryDirectory() as t:
            Loop(t, "rawvol-A")
            w(f"{t}/harness.txt", "source: the rescuer's SSH didn't answer\n")
            lines, rc, last = verdict(rig.judge_loop, t)
            self.assertEqual((rc, last), (1, "RESULT: HARNESS: source: the rescuer's SSH didn't answer"))

    def test_missing_side(self):
        with tempfile.TemporaryDirectory() as t:
            Loop(t, "rawvol-A", sides=("fix",))
            w(f"{t}/sides", "fix\nbase\n")
            lines, rc, _ = verdict(rig.judge_loop, t)
            self.assertEqual(rc, 1)


def bsd_dump(boot_code, disk="vtbd1", warnings=()):
    return {"warnings": list(warnings), "storage": {"disks": [
        {"name": "vtbd0", "partitions": [{"name": "vtbd0p1", "start_bytes": 20480}]},
        {"name": disk, "serial": "BKOBAD", "partitions": [
            {"name": f"{disk}p1", "start_bytes": 4096 * 512, "type": "freebsd-boot", "boot_code": boot_code},
            {"name": f"{disk}p2", "start_bytes": 16384 * 512, "type": "efi", "esp_image": "AAAA"}]}]}}


class Blk:
    def __init__(self, d, fix_bc=None, base_bc=None, fix_warn=("vtbd1p1: unread: --accept-empty vtbd1p1 to load without it",)):
        w(f"{d}/disk", "vtbd1\n")
        w(f"{d}/p1-start", "4096\n")
        fix_bc = fix_bc if fix_bc is not None else {"kind": "unread", "image_b64": None, "error": "reading stopped at byte 65536 of 524288"}
        base_bc = base_bc if base_bc is not None else {"kind": "gptzfsboot", "image_b64": "QUJD"}
        for s, bc, warn in (("base", base_bc, ()), ("fix", fix_bc, fix_warn)):
            w(f"{d}/src-{s}.json", json.dumps(bsd_dump(bc, warnings=warn)))
            w(f"{d}/{s}.rc", "0\n")
            w(f"{d}/{s}.err", "")
            w(f"{d}/src-{s}-clean.json", json.dumps(bsd_dump({"kind": "gptzfsboot", "image_b64": "QUJD"})))


class TestBlkdebug(unittest.TestCase):
    def test_accept(self):
        with tempfile.TemporaryDirectory() as t:
            Blk(t)
            lines, rc, last = verdict(rig.judge_blkdebug, t)
            self.assertEqual((rc, last), (0, "RESULT: PASS"), "\n".join(lines))
            with open(f"{t}/shape-fix.json", encoding="utf-8") as f:
                self.assertEqual(json.load(f)["boot_code"]["kind"], "unread")

    def test_warning_on_stderr_counts(self):
        with tempfile.TemporaryDirectory() as t:
            Blk(t, fix_warn=())
            w(f"{t}/fix.err", "warning: vtbd1p1 couldn't be read: load it with --accept-empty vtbd1p1\n")
            lines, rc, _ = verdict(rig.judge_blkdebug, t)
            self.assertEqual(rc, 0, "\n".join(lines))

    def test_no_warning(self):
        with tempfile.TemporaryDirectory() as t:
            Blk(t, fix_warn=())
            lines, rc, _ = verdict(rig.judge_blkdebug, t)
            self.assertEqual(rc, 1)

    def test_reject_image_stored(self):
        with tempfile.TemporaryDirectory() as t:
            Blk(t, fix_bc={"kind": "gptzfsboot", "image_b64": "QUJD"})
            lines, rc, _ = verdict(rig.judge_blkdebug, t)
            self.assertEqual(rc, 1)
            self.assertTrue(any(x.startswith("FAIL fix: no image stored") for x in lines), "\n".join(lines))

    def test_neither_has_the_disk(self):
        with tempfile.TemporaryDirectory() as t:
            Blk(t)
            for s in ("base", "fix"):
                w(f"{t}/src-{s}.json", json.dumps({"storage": {"disks": [{"name": "vtbd0", "partitions": []}]}}))
            lines, rc, _ = verdict(rig.judge_blkdebug, t)
            self.assertEqual(rc, 1)
            self.assertTrue(any(x.startswith("FAIL vtbd1 is in a dump") for x in lines), "\n".join(lines))

    def test_esp_notes(self):
        with tempfile.TemporaryDirectory() as t:
            Blk(t)
            w(f"{t}/esp", "")
            for s in ("base", "fix"):
                d = bsd_dump({"kind": "gptzfsboot", "image_b64": "QUJD"})
                if s == "fix":
                    p = d["storage"]["disks"][1]["partitions"][1]
                    del p["esp_image"]
                    p["esp_image_error"] = "reading stopped at byte 4096 of 16777216"
                w(f"{t}/src-esp-{s}.json", json.dumps(d))
            lines, rc, _ = verdict(rig.judge_blkdebug, t)
            self.assertEqual(rc, 0, "\n".join(lines))
            self.assertTrue(any(x.startswith("NOTE esp: fix:") and "esp_image none" in x for x in lines), "\n".join(lines))

    def test_no_disk_record(self):
        with tempfile.TemporaryDirectory() as t:
            lines, rc, last = verdict(rig.judge_blkdebug, t)
            self.assertEqual(rc, 1)
            self.assertTrue(last.startswith("RESULT: HARNESS"))


class TestRescuerBoots(unittest.TestCase):
    """cmp-loop.sh's r_up: /mnt a private mount of its own in the source boot alone (B6-X.1);
    the rebuild and verify boots keep the rescuer's own propagation, so that load's mounts
    and close's cleanup of their copies in the services' namespaces are as on a rescuer."""

    def boot(self, name):
        with open(os.path.join(HERE, "cmp-loop.sh"), encoding="utf-8") as f:
            body = re.search(r"^r_up\(\) {.*?^}\n", f.read(), re.M | re.S).group(0)
        script = ('set -uo pipefail\nWORK=$1 OUT=$1 PORT=1 RESCUER=/r T=/t\n'
                  "qemu_pid() { :; }; ss() { :; }; qemu-img() { :; }; chmod() { :; }; setsid() { :; }\n"
                  "sleep() { :; }; say() { :; }; harness() { echo \"HARNESS $*\"; }; r_down() { :; }\n"
                  "sshk() { [[ $* == true ]] || printf 'ssh %s\\n' \"$*\"; }\n"
                  + body + f'r_up {name} "$WORK/a.raw" "$WORK/b.raw"; echo rc=$?\n')
        with tempfile.TemporaryDirectory() as work:
            os.mkdir(os.path.join(work, "logs"))
            r = subprocess.run(["bash", "-c", script, "x", work], capture_output=True, text=True, timeout=60)
        self.assertEqual(r.stderr, "", r)
        return r.stdout

    def test_private_in_the_source_boot_alone(self):
        share = "mkdir -p /mnt/share && mount -t 9p -o trans=virtio,version=9p2000.L,ro bkoshare /mnt/share"
        self.assertEqual(self.boot("source"),
                         f"ssh mount --bind /mnt /mnt && mount --make-private /mnt && {share}\nrc=0\n")
        for name in ("rebuild-A", "rebuild-B", "verify-A"):
            self.assertEqual(self.boot(name), f"ssh {share}\nrc=0\n", name)


class TestMain(unittest.TestCase):
    def test_usage(self):
        with contextlib.redirect_stderr(io.StringIO()) as e:
            self.assertEqual(rig.main([]), 2)
        self.assertIn("cmp-rig.py loop OUT", e.getvalue())


if __name__ == "__main__":
    unittest.main()
