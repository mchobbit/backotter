#!/usr/bin/env python3
"""The whole-disk comparison's self-test: cmp-wd.py's judge on records made up
here, the shapes the three cmp-wd files share, the preps' common lines, ht1.sh's
HT_SOURCE_DISKS and vm-mount's VM_MOUNT_WHOLE_DISKS with the commands they run
stubbed, and that no Test2 cell keys either.  No VM.  Anywhere:

  python3 testvm/holttest1d/cmp-wd-test.py
"""

from __future__ import annotations

import copy
import importlib.util
import json
import os
import re
import subprocess
import sys
import tempfile
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
TESTVM = os.path.dirname(HERE)
HT1, MOUNT = os.path.join(HERE, "ht1.sh"), os.path.join(TESTVM, "vm-mount")
spec = importlib.util.spec_from_file_location("cmp_wd", os.path.join(HERE, "cmp-wd.py"))
wd = importlib.util.module_from_spec(spec)
spec.loader.exec_module(wd)
R = wd.rig()

FAT_SECTOR = bytes(range(256)) + bytes(190) + b"\0\0\0\0\x0c\0\0\0" + bytes(56) + b"\x55\xaa"
assert len(FAT_SECTOR) == 512


def w(path, text):
    os.makedirs(os.path.dirname(path), exist_ok=True)
    with open(path, "w", encoding="utf-8") as f:
        f.write(text if isinstance(text, str) else json.dumps(text))


def text_of(path):
    with open(path, encoding="utf-8") as f:
        return f.read()


def bash(script, env=None):
    return subprocess.run(["bash", "-c", script], capture_output=True, text=True, env=dict({"PATH": os.environ["PATH"]}, **(env or {})))


def blocks(path, name):
    return re.findall(rf"^[ \t]*# t2-only: {name}\n(.*?)^[ \t]*# t2-only-end\n", text_of(path), re.M | re.S)


class Out:
    """A cmp-wd.sh OUT of the shapes ONE disk each (vdc, vdd, ...), FIX passing and BASE refusing."""

    def __init__(self, d, case, shapes, sides=("fix", "base")):
        self.d, self.disks = d, {}
        self.src, self.probe, self.dumps, self.plan = {"disks": []}, {}, {}, {}
        w(f"{d}/case", case + "\n")
        w(f"{d}/sides", "\n".join(sides) + "\n")
        names = iter("cdefghijkl")
        rows = []
        for s in shapes:
            self.disks[s] = [f"vd{next(names)}" for _ in range(2 if s in ("md11", "md11s", "md090", "mdauto", "mdhalf", "md12", "copy") else 1)]
            rows.append(f"{s} {' '.join(self.disks[s])}\n")
        w(f"{d}/shapes", "".join(rows))
        fix, base, cmds = [], [], []
        for s, disks in self.disks.items():
            kind = wd.SHAPES[s][0]
            for n in disks:
                old = {"name": n, "partition_table": {"type": "gpt", "primary_ok": False}, "content": None, "partitions": []}
                base.append(old)
                new = {"name": n, "partition_table": None, "content": {"type": kind}, "partitions": []}
                facts, sector = {"a": "1", "b": "2"}, bytes(512).hex()
                if kind == "vfat":
                    new["partition_table"] = {"type": "dos", "whole_disk": True}
                    facts, sector = {"total_sectors": 1228800, "fat32": s.startswith("fat32")}, FAT_SECTOR.hex()
                    if facts["fat32"]:
                        facts |= {"backup_sector": 6, "backup_440_509": "ab" * 70, "backup_differs_at": [], "fsck_rc": 0, "fsck_says": []}
                    cmds.append(["mkfs.fat", "-I", "-b", "6", f"/dev/{n}", "614400"])
                elif kind == "code":
                    new |= {"partition_table": {"type": "dos"}, "content": None, "boot_code": {"code_b64": "AAAA"}}
                    facts = {}
                else:
                    cmds.append([f"mkfs.{kind}", f"/dev/{n}"])
                fix.append(new)
                raw = {"size": 268435456, "sector0": sector, "gpt_head": False, "gpt_tail": True, "head_zero": True, "tail_zero": True,
                       "blkid": {"TYPE": kind, "UUID": "u-" + n}}
                self.probe[n] = {"shape": s, "kind": kind, "raw": raw, "facts": facts}
        w(f"{d}/src/probe.json", self.probe)
        self.warnings = [f"{n}: ext4 is on the disk itself, and an older GPT lists 1 partition: repair the table" for n in self.disks.get("idle", [])] + \
            [f"{n} holds ext4: a restore makes it anew, empty" for n in self.disks.get("idle", [])]
        for x in sides:
            if x.endswith("-grow"):
                continue
            strict = x != "base"
            self.dumps[x] = {"storage": {"disks": copy.deepcopy(fix if strict else base)}, "warnings": self.warnings if strict else []}
            w(f"{d}/src/dump-{x}.json", self.dumps[x])
            w(f"{d}/src/dump-{x}.rc", "0\n")
        for x in sides:
            sd = f"{d}/{x}"
            if x == "base":
                w(f"{sd}/plan.json", {"problems": [{"code": "unsupported", "text": f"{n}: its table in the dump is an MBR with no partition"}
                                                   for n in self.probe]})
                w(f"{sd}/plan.rc", "4\n")
                w(f"{sd}/try.rc", "4\n")
                for k in (0, 1):
                    w(f"{sd}/edges-{k}.txt", "vdb 4294967296 x y\n" + "".join(f"{n} 268435456 x y\n" for n in self.probe))
                continue
            w(f"{sd}/plan.json", {"problems": [], "stages": [{"name": "format", "commands": [{"argv": a} for a in cmds]}]})
            w(f"{sd}/plan.rc", "0\n")
            for st in R.STAGES:
                w(f"{sd}/load-{st}.rc", "0\n")
            w(f"{sd}/use.txt", "".join(f"USE {s} ok\n" for s in self.disks))
            dst = copy.deepcopy(self.probe)
            for n in dst:
                dst[n]["raw"]["gpt_tail"] = False
                if x.endswith("-grow"):
                    dst[n]["raw"]["size"] += 64 << 20
            w(f"{sd}/probe.json", dst)
            idle = "".join(f"DIFF warnings.{i}: \"a\" -> \"b\"\n" for i in range(2)) + f"restored dump's warnings: {self.warnings[1:]}\n" if self.warnings else ""
            w(f"{sd}/judge.txt", idle)
            w(f"{sd}/judge.rc", "1\n" if idle else "0\n")
            w(f"{sd}/fsmeta.txt", "mtime (dirs) 6 e.g. 'boot'\n")
            w(f"{sd}/fsmeta.rc", "1\n")
            w(f"{sd}/fsjudge.txt", "0 differences, 304 from the boot stage\n")
            w(f"{sd}/fsjudge.rc", "0\n")
        if any(x.endswith("-grow") for x in sides):
            w(f"{d}/grow", "67108864\n" + "".join(f"{n}\n" for n in self.probe))

    def edit(self, rel, change):
        """REL, JSON, with CHANGE(its value) applied."""
        p = f"{self.d}/{rel}"
        v = json.loads(text_of(p))
        change(v)
        w(p, v)


class Judge(unittest.TestCase):
    def setUp(self):
        t = tempfile.TemporaryDirectory()
        self.addCleanup(t.cleanup)
        self.t = t.name

    def out(self, case, shapes, **kw):
        return Out(os.path.join(self.t, "out"), case, shapes, **kw)

    def judged(self, o):
        lines, rc = wd.judge(o.d)
        self.assertEqual(rc, 0 if lines[-1] == "RESULT: PASS" else 1)
        return lines

    def fails(self, o, *said):
        """Exactly these FAIL lines (a part of each), in order."""
        lines = self.judged(o)
        got = [x for x in lines if x.startswith("FAIL")]
        self.assertEqual(len(got), len(said), "\n".join(got))
        for x, s in zip(got, said):
            self.assertIn(s, x)
        self.assertEqual(lines[-1], f"RESULT: FAIL ({len(said)} FAIL)")
        return lines

    def passes(self, o):
        lines = self.judged(o)
        self.assertEqual([x for x in lines if x.startswith(("FAIL", "HARNESS"))], [])
        self.assertEqual(lines[-1], "RESULT: PASS")
        return lines

    def test_every_restored_case_passes(self):
        for case, shapes in (("wd-A", ("ext4", "f2fs", "swap", "pv", "luks", "auto")), ("wd-B", ("md12", "pext4", "pbtrfs")),
                             ("wd-M", ("md11", "md090")), ("wd-C", ("code", "idle")), ("wd-W", ("autopath", "mdauto"))):
            with self.subTest(case):
                self.passes(Out(os.path.join(self.t, case), case, shapes))

    def test_the_dump(self):
        o = self.out("wd-A", ("ext4", "swap"))
        o.edit("src/dump-fix.json", lambda v: v["storage"]["disks"][0].update(partition_table={"type": "gpt"}))
        self.fails(o, "fix: ext4 vdc: the dump has gpt, 0 partitions, content ext4")
        o.edit("src/dump-fix.json", lambda v: v["storage"]["disks"][0].update(partition_table=None, content={"type": "btrfs"}))
        self.fails(o, "fix: ext4 vdc: the dump has no table, 0 partitions, content btrfs")
        o.edit("src/dump-fix.json", lambda v: (v["storage"]["disks"][0].update(content={"type": "ext4"}), v.update(warnings=["vdd: swap: a word"])))
        self.fails(o, "fix: swap vdd: no warning names it")

    def test_a_warning_of_another_disk_is_not_this_ones(self):
        o = self.out("wd-A", ("ext4",))
        o.edit("src/dump-fix.json", lambda v: v.update(warnings=["vdca: x", "/dev/mapper/wd-vdc-x: y"]))
        self.passes(o)

    def test_the_plan(self):
        o = self.out("wd-A", ("ext4",))
        o.edit("fix/plan.json", lambda v: v["stages"].insert(0, {"name": "partition", "commands": [{"argv": ["sfdisk", "/dev/vdc"]}]}))
        self.fails(o, "fix: ext4 vdc: the plan makes no table on it")
        w(f"{o.d}/fix/plan.rc", "4\n")
        w(f"{o.d}/fix/try.rc", "4\n")
        for k in (0, 1):
            w(f"{o.d}/fix/edges-{k}.txt", "vdc 1 x y\n")
        self.fails(o, "fix: plan exit 4")

    def test_a_stage(self):
        o = self.out("wd-A", ("ext4",))
        w(f"{o.d}/fix/load-format.rc", "1\n")
        w(f"{o.d}/fix/load-format.err", "mke2fs: no\n")
        lines = self.fails(o, "fix: load --only format --commit exit 1")
        self.assertIn("NOTE fix:   mke2fs: no", lines)

    def test_in_use_by_its_own_lines(self):
        o = self.out("wd-A", ("ext4", "luks"))
        w(f"{o.d}/fix/use.txt", "USE ext4 FAIL BAD ext4: mount UUID=x\nUSE luks ok\n")
        self.fails(o, "fix: ext4: the restored system's own lines start it: FAIL BAD ext4: mount UUID=x")
        w(f"{o.d}/fix/use.txt", "USE ext4 ok\nUSE luks ok\nluks: the passphrase does NOT open it\n")
        self.fails(o, "fix: luks: the restored system's own lines start it")

    def test_the_restored_disk(self):
        for what, change, said in (
                ("size", lambda d: d["raw"].update(size=1), "1 bytes"),
                ("old GPT", lambda d: d["raw"].update(gpt_tail=True), "no copy of a GPT on it"),
                ("UUID", lambda d: d["raw"]["blkid"].update(UUID="other"), "blkid's UUID other, the source's u-vdc"),
                ("facts", lambda d: d["facts"].update(b="3"), "its own tools say of it")):
            with self.subTest(what):
                o = Out(os.path.join(self.t, what), "wd-A", ("ext4",))
                o.edit("fix/probe.json", lambda v, c=change: c(v["vdc"]))
                self.fails(o, said)

    def test_judge_py(self):
        o = self.out("wd-A", ("ext4",))
        w(f"{o.d}/fix/judge.rc", "1\n")
        w(f"{o.d}/fix/judge.txt", "DIFF storage.disks.1.content.uuid: 1 -> 2\n")
        self.fails(o, "fix: judge.py src dst exit 1, 1 DIFF lines")
        w(f"{o.d}/fix/judge.txt", "Traceback\n")
        self.fails(o, "fix: judge.py src dst exit 1, 0 DIFF lines")

    def test_the_md_lines_judge_py_has(self):
        o = self.out("wd-M", ("md11", "md090"))
        ok = ('DIFF storage.disks.1.content.device_uuid: "a" -> "b"\n', "DIFF storage.disks.3.content.md_minor: 9 -> 127\n")
        w(f"{o.d}/fix/judge.rc", "1\n")
        w(f"{o.d}/fix/judge.txt", "".join(ok))
        self.assertIn("NOTE fix: judge.py, as mdadm has it: " + ok[1].strip(), self.passes(o))
        w(f"{o.d}/fix/judge.txt", "".join(ok) + 'DIFF storage.disks.1.content.uuid: "a" -> "b"\n')
        self.fails(o, "1 DIFF lines but 2 that are as they should be")
        # (Neither is any other shape's.)
        o = Out(os.path.join(self.t, "A"), "wd-A", ("ext4",))
        w(f"{o.d}/fix/judge.rc", "1\n")
        w(f"{o.d}/fix/judge.txt", "".join(ok))
        self.fails(o, "2 DIFF lines")

    def test_idles_warnings(self):
        o = self.out("wd-C", ("code", "idle"))
        lines = self.passes(o)
        self.assertTrue(any("the restored dump warns of it once" in x for x in lines))
        both = f"restored dump's warnings: {o.warnings}\n"
        w(f"{o.d}/fix/judge.txt", 'DIFF warnings.0: "a" -> "b"\n' + both)
        self.fails(o, "the restored dump warns of it once")
        w(f"{o.d}/fix/judge.txt", 'DIFF warnings.0: "a" -> "b"\nDIFF warnings.1: "a" -> "b"\nDIFF boot.x: 1 -> 2\n'
          + f"restored dump's warnings: {o.warnings[1:]}\n")
        self.fails(o, "1 DIFF lines but 2 that are as they should be")
        # The source's dump without one of the two.
        o = Out(os.path.join(self.t, "one"), "wd-C", ("code", "idle"))
        o.edit("src/dump-fix.json", lambda v: v.update(warnings=v["warnings"][:1]))
        self.fails(o, "fix: idle vdd: 1 warnings")

    def test_the_files(self):
        o = self.out("wd-A", ("ext4",))
        w(f"{o.d}/fix/fsmeta.txt", "content 1: 'srv/wd-ext4/noise.bin'\n")
        self.fails(o, "nothing under /srv/wd-* differs")
        w(f"{o.d}/fix/fsmeta.txt", "same\n")
        w(f"{o.d}/fix/fsjudge.rc", "1\n")
        w(f"{o.d}/fix/fsjudge.txt", "DIFF extra: 1: etc/x\n")
        self.fails(o, "judge.py fs exit 1")

    def test_a_refusal_writes_nothing(self):
        o = self.out("wd-A", ("ext4",))
        w(f"{o.d}/base/edges-1.txt", "vdc 268435456 z y\n")
        self.fails(o, "base: the targets' first and last MiB as they were")
        w(f"{o.d}/base/edges-1.txt", text_of(f"{o.d}/base/edges-0.txt"))
        w(f"{o.d}/base/try.rc", "0\n")
        self.fails(o, "base: load --only partition --commit refused too: exit 0")

    def test_what_base_restores_is_notes(self):
        o = self.out("wd-A", ("swap",))
        shutil_copy = text_of(f"{o.d}/fix/probe.json")
        w(f"{o.d}/base/plan.rc", "0\n")
        w(f"{o.d}/base/probe.json", shutil_copy.replace("u-vdc", "none"))
        for st in R.STAGES:
            w(f"{o.d}/base/load-{st}.rc", "0\n")
        lines = self.passes(o)
        self.assertTrue(any(x.startswith("NOTE base: NO: swap vdc: blkid's UUID none") for x in lines), "\n".join(lines))

    def test_code(self):
        o = self.out("wd-C", ("code",))
        o.edit("fix/probe.json", lambda v: v["vdc"]["raw"].update(sector0="01" + v["vdc"]["raw"]["sector0"][2:], tail_zero=False))
        self.fails(o, "its first sector is the source's; differs at bytes 0", "the rest of its first 4 MiB and its last 1 MiB zero")

    def test_fats(self):
        sides = ("fix", "fixnobb", "base", "fix-grow")
        o = self.out("wd-F", ("fat16", "fat32"), sides=sides)
        self.passes(o)
        # The backup boot sector: FIX is held to the source's, FIX without its commit is noted.
        def other(v):
            v["vdd"]["facts"].update(backup_440_509="00" * 70, backup_differs_at=[440, 441], fsck_rc=0, fsck_says=["There are differences"])
        o.edit("fixnobb/probe.json", other)
        lines = self.passes(o)
        self.assertTrue(any(x.startswith("NOTE fixnobb: without 5a05cd20a: fat32 vdd") and "There are differences" in x for x in lines), "\n".join(lines))
        # One elsewhere than at 6, which is mkfs.fat's without that commit's -b.
        def moved(v):
            v["vdd"]["facts"].update(backup_sector=6)
            v["vdd"]["raw"].update(sector0=(FAT_SECTOR[:50] + b"\x06" + FAT_SECTOR[51:]).hex())
        o2 = Out(os.path.join(self.t, "b"), "wd-F", ("fat16", "fat32"), sides=("fix", "fixnobb", "base"))
        for f in ("src/probe.json", "fix/probe.json", "fixnobb/probe.json"):
            o2.edit(f, lambda v: v["vdd"]["facts"].update(backup_sector=12))
        o2.edit("fixnobb/probe.json", moved)
        w(f"{o2.d}/fixnobb/judge.rc", "1\n")
        w(f"{o2.d}/fixnobb/judge.txt", "DIFF storage.disks.2.content.backup_boot_sector: 12 -> 6\nDIFF storage.disks.2.partitions.0.content.backup_boot_sector: 12 -> 6\n")
        lines = self.passes(o2)
        self.assertEqual(sum(x.startswith("NOTE fixnobb: judge.py, without 5a05cd20a: ") for x in lines), 2)
        o2.edit("fix/probe.json", moved)
        self.fails(o2, "fix: fat32 vdd: its first sector is the source's; differs at bytes 50", "fix: fat32 vdd: the backup boot sector is at 6 (the source: 12)")
        o.edit("fix/probe.json", other)
        self.fails(o, "fix: fat32 vdd: the backup boot sector is at 6 (the source: 6); its bytes 440 to 509 NOT the source's")
        # A bigger target's: the source's own size and first sector, the disk 64 MiB more.
        o = Out(os.path.join(self.t, "grow"), "wd-F", ("fat16",), sides=sides)
        o.edit("fix-grow/probe.json", lambda v: (v["vdc"]["raw"].update(size=268435456), v["vdc"]["facts"].update(total_sectors=1)))
        self.fails(o, "fix-grow: fat16 vdc: 268435456 bytes, 67108864 more than the source", "fix-grow: fat16 vdc: its own tools say")
        o = Out(os.path.join(self.t, "I"), "wd-F", ("fat16",), sides=sides)
        o.edit("fix/plan.json", lambda v: v["stages"][0]["commands"][0].update(argv=["mkfs.fat", "/dev/vdc"]))
        self.fails(o, "fix: fat16 vdc: mkfs.fat -I")

    def test_harness(self):
        o = self.out("wd-A", ("ext4",))
        w(f"{o.d}/harness.txt", "shape ext4 isn't what it stands for\n")
        w(f"{o.d}/fix/judge.rc", "1\n")
        self.assertEqual(self.judged(o)[-1], "RESULT: HARNESS: shape ext4 isn't what it stands for")
        os.remove(f"{o.d}/sides")
        self.assertTrue(self.judged(o)[-1].startswith("RESULT: HARNESS: "))

    def test_a_side_with_no_records(self):
        o = self.out("wd-A", ("ext4",))
        subprocess.run(["rm", "-r", f"{o.d}/fix"], check=True)
        self.fails(o, "fix: no records")


class Plans(unittest.TestCase):
    """wd-V: dumps and plans alone."""

    def setUp(self):
        t = tempfile.TemporaryDirectory()
        self.addCleanup(t.cleanup)
        self.d = t.name
        w(f"{self.d}/case", "wd-V\n")
        w(f"{self.d}/sides", "fix\nbase\n")

    def shape(self, s, disks=("vdc",), fix=None, warnings=(), rc=4, problem="x", tried=4):
        w(f"{self.d}/shapes", f"{s} {' '.join(disks)}\n")
        old = {"name": disks[0], "partition_table": {"type": "dos"}, "content": None}
        for x in ("fix", "base"):
            dump = {"storage": {"disks": [dict(old, **(fix or {})) if x == "fix" else old] + [{"name": n, "content": {"type": "btrfs"}} for n in disks[1:]]},
                    "warnings": list(warnings) if x == "fix" else []}
            w(f"{self.d}/src/{s}-{x}.json", dump)
            w(f"{self.d}/src/{s}-{x}.rc", "0\n")
            w(f"{self.d}/{x}/{s}-plan.json", {"problems": [{"code": "unsupported", "text": problem}] if rc else []})
            w(f"{self.d}/{x}/{s}-plan.rc", f"{rc}\n")
            w(f"{self.d}/{x}/{s}-try.rc", f"{tried}\n")
            for k in (0, 1):
                w(f"{self.d}/{x}/{s}-edges-{k}.txt", "vdc 1 a b\n")
        return wd.judge(self.d)[0]

    def test_same_and_refused(self):
        self.assertEqual(self.shape("stage")[-1], "RESULT: PASS")
        lines = self.shape("stage", fix={"content": {"type": "x"}})
        self.assertEqual(lines[-1], "RESULT: FAIL (1 FAIL)")
        self.assertTrue(any(x.startswith("FAIL stage: fix: vdc: the dump has of it what BASE's has") for x in lines))
        self.assertEqual(self.shape("stage", rc=0)[-1], "RESULT: FAIL (1 FAIL)")
        # Refused, but the partition stage wasn't: on both sides.
        self.assertEqual(self.shape("stage", tried=0)[-1], "RESULT: FAIL (2 FAIL)")

    def test_refused_for_what_it_is(self):
        self.assertEqual(self.shape("fatgrow", problem="mkfs.fat 4.2 sizes a FAT in KiB")[-1], "RESULT: PASS")
        self.assertEqual(self.shape("fatgrow", problem="another")[-1], "RESULT: FAIL (1 FAIL)")

    def test_ok(self):
        self.assertEqual(self.shape("md11s", ("vdc", "vdd"), rc=0)[-1], "RESULT: PASS")
        self.assertEqual(self.shape("md11s", ("vdc", "vdd"))[-1], "RESULT: FAIL (1 FAIL)")

    def test_what_is_on_the_disk_itself(self):
        c = {"type": "xfs", "uuid": "7d15-1", "label": "wd-xfs"}
        itself = {"partition_table": None, "content": c, "partitions": []}
        mk = ["mkfs.xfs", "-f", "-m", "crc=1,uuid=7d15-1", "-L", "wd-xfs", "/dev/vdc"]
        def judged(argv, **kw):
            self.shape("xfs", rc=0, **kw)
            w(f"{self.d}/fix/xfs-plan.json", {"problems": [], "stages": [{"name": "format", "commands": [{"argv": x} for x in argv]}]})
            return wd.judge(self.d)[0][-1]
        self.assertEqual(judged([mk], fix=itself), "RESULT: PASS")
        self.assertEqual(judged([], fix=itself), "RESULT: FAIL (1 FAIL)")
        self.assertEqual(judged([mk[:4] + mk[6:]], fix=itself), "RESULT: FAIL (1 FAIL)")
        self.assertEqual(judged([["sfdisk", "/dev/vdc"], mk], fix=itself), "RESULT: FAIL (1 FAIL)")
        self.assertEqual(judged([mk], fix=itself, warnings=["vdc: xfs is on it"]), "RESULT: FAIL (1 FAIL)")
        # As BASE has it: refused, with the old table.
        self.assertNotEqual(self.shape("xfs")[-1], "RESULT: PASS")

    def test_the_halves_of_an_array_that_does_not_run(self):
        says = ["vdc: linux_raid_member is on it: this dump has linux_raid_member and not the table, nor the array, which isn't running"]
        half = {"partition_table": None, "content": {"type": "linux_raid_member"}}
        disks = ("vdc", "vdd")
        self.shape("mdhalf", disks, fix=half, warnings=says, rc=0)
        def edit(rel, change):
            v = json.loads(text_of(f"{self.d}/{rel}"))
            change(v)
            w(f"{self.d}/{rel}", v)
            return wd.judge(self.d)[0]
        # (The fixture's second disk is a btrfs, with no word of its table.)
        self.assertEqual(edit("src/mdhalf-fix.json", lambda v: v["storage"]["disks"][1].update(half))[-1], "RESULT: PASS")
        lines = edit("fix/mdhalf-plan.json", lambda v: v.update(stages=[{"name": "format", "commands": [{"argv": ["mke2fs", "-F", "/dev/vdd"]}]}]))
        self.assertEqual(lines[-1], "RESULT: FAIL (1 FAIL)")
        self.assertTrue(any(x.startswith("FAIL mdhalf: fix: vdd: the plan makes nothing on it") for x in lines), lines)
        self.assertEqual(edit("src/mdhalf-fix.json", lambda v: v["storage"]["disks"][0].update(content={"type": "ext4"}))[-1], "RESULT: FAIL (2 FAIL)")

    def test_warned_of(self):
        w1 = "vdc: btrfs is on vdc itself too, in use by nothing here"
        self.assertEqual(self.shape("p1", warnings=[w1], rc=0)[-1], "RESULT: PASS")
        self.assertEqual(self.shape("p1", rc=0)[-1], "RESULT: FAIL (1 FAIL)")
        self.assertEqual(self.shape("copy", ("vdc", "vdd"), warnings=[w1], rc=0)[-1], "RESULT: PASS")


class Files(unittest.TestCase):
    """The shapes, the cases and the preps."""

    def test_the_same_shapes(self):
        guest, host = text_of(f"{HERE}/cmp-wd-guest.sh"), text_of(f"{HERE}/cmp-wd.sh")
        every = re.search(r'^WD_ALL="(.*)"$', guest, re.M).group(1).split()
        self.assertEqual(sorted(every), sorted(wd.SHAPES))
        self.assertEqual(len(set(every)), len(every))
        cases = [x for m in re.findall(r'^    wd-[A-Z]\) WANTED="(.*?)"', host, re.M) for x in m.split()]
        self.assertEqual(sorted(cases), sorted(every))
        for s in every:
            r = bash(f'bash "{HERE}/cmp-wd-guest.sh" sizes {s}')
            self.assertEqual(r.returncode, 0, r.stderr)
            self.assertTrue(all(int(x) % 512 == 0 for x in r.stdout.split()) and r.stdout.split())
        self.assertNotEqual(bash(f'bash "{HERE}/cmp-wd-guest.sh" sizes none').returncode, 0)
        v = re.search(r'^    wd-V\) WANTED="(.*?)"', host, re.M).group(1).split()
        self.assertEqual(sorted(v), sorted(s for s, x in wd.SHAPES.items() if x[2]))

    def test_the_syntax(self):
        for f in ("cmp-wd.sh", "cmp-wd-guest.sh"):
            self.assertEqual(bash(f'bash -n "{HERE}/{f}"').returncode, 0, f)
        for f in ("wd-luks.sh", "wd-md.sh", "wd-mixed.sh"):
            for sh in ("sh", "dash"):
                r = bash(f'command -v {sh} >/dev/null || exit 0; {sh} -n "{HERE}/prep/{f}"')
                self.assertEqual((r.returncode, r.stderr), (0, ""), f)

    def test_the_preps_common_lines(self):
        common = [re.search(r"^# --- the same lines in .*?^# --- to here ---$", text_of(f"{HERE}/prep/{f}"), re.M | re.S).group(0)
                  for f in ("wd-luks.sh", "wd-md.sh", "wd-mixed.sh")]
        self.assertEqual(len(set(common)), 1)

    def test_ranges(self):
        a = bytes(512)
        b = bytearray(a)
        b[3] = 1
        b[440:444] = b"abcd"
        self.assertEqual(wd.ranges(a.hex(), bytes(b).hex()), "3, 440-443")


class SourceDisks(unittest.TestCase):
    """ht1.sh's HT_SOURCE_DISKS and HT_SOURCE_PREP_KEY, vm-mount's VM_MOUNT_WHOLE_DISKS."""

    def test_no_cell_keys_them(self):
        sys.path.insert(0, os.path.join(TESTVM, "test2"))
        from t2lib import keys
        for path, name, said, n in ((HT1, "source-disks", ("HT_SOURCE_DISKS", "HT_SOURCE_PREP_KEY", "SDISKS", "prep_key", "VM_MOUNT_WHOLE_DISKS"), 6),
                                    (MOUNT, "whole-disks", ("VM_MOUNT_WHOLE_DISKS",), 1)):
            data = text_of(path).encode()
            self.assertEqual(len(blocks(path, name)), n, path)
            for variant in (None, "bigger", "oneshot", "degraded", "img", "reformat-ext4", "bs2", "json", "rescue", "espfmt", "refuse"):
                left = keys.only_text(data, variant)
                for x in said:
                    self.assertIn(x.encode(), data)
                    self.assertNotIn(x.encode(), left, (path, x, variant))

    BEFORE = ('set -uo pipefail\nVARIANT=${VARIANT:-} RF_VARIANT="" JSON_RUN="" RESCUE="" ROLOG="" LUNREAD=""\nG=guest R=/r SBUS=${SBUS:-virtio}; SBLK=()\n'
              'HT_BULK=(); gpass=${GPASS:-}; ht_note() { echo "note $*"; }\nimgs=(${IMGS:-a.qcow2})\n')

    def settings(self, **env):
        b = blocks(HT1, "source-disks")
        return bash(self.BEFORE + b[0] + b[1] + b[2] + 'echo "imgs ${imgs[*]}; bulk ${HT_BULK[*]:-}; ${VM_MOUNT_WHOLE_DISKS:-unset}"\n', env)

    def test_settings(self):
        r = self.settings()
        self.assertEqual((r.stdout, r.stderr, r.returncode), ("imgs a.qcow2; bulk ; unset\n", "", 0))
        r = self.settings(HT_SOURCE_DISKS="1G,512M", HT_NO_T2_ROW="1")
        self.assertEqual((r.stdout, r.returncode), ("note set for a test: HT_SOURCE_DISKS=1G,512M\n"
                                                    "imgs a.qcow2 /r/blank-0.qcow2 /r/blank-1.qcow2; bulk blank-*.qcow2; 1\n", 0), r)
        r = self.settings(HT_SOURCE_PREP_KEY="1", HT_NO_T2_ROW="1", GPASS="/k")
        self.assertEqual((r.stdout, r.returncode), ("note set for a test: HT_SOURCE_PREP_KEY=1\nimgs a.qcow2; bulk ; unset\n", 0), r)
        row = {"HT_NO_T2_ROW": "1"}
        for env, said in (({"HT_SOURCE_DISKS": "1G"}, "go with HT_NO_T2_ROW=1"),
                          ({"HT_SOURCE_DISKS": "1T", **row}, "not '1T'"), ({"HT_SOURCE_DISKS": "0G", **row}, "not '0G'"),
                          ({"HT_SOURCE_DISKS": "1G,;x", **row}, "HT_SOURCE_DISKS: sizes"),
                          ({"HT_SOURCE_DISKS": "1G", "VARIANT": "bigger", **row}, "go with a plain run"),
                          ({"HT_SOURCE_DISKS": "1G", "HT_RESUME": "x", **row}, "go with a plain run"),
                          ({"HT_SOURCE_DISKS": "1G", "SBUS": "scsi", **row}, "virtio disks of 512-byte ones only"),
                          ({"HT_SOURCE_DISKS": "1G,1G", "IMGS": "a b c d e", **row}, "too many: 6 at most"),
                          ({"HT_SOURCE_PREP_KEY": "yes", **row}, "1 or unset, not yes"),
                          ({"HT_SOURCE_PREP_KEY": "1", **row}, "guest has no passphrase")):
            with self.subTest(env):
                r = self.settings(**env)
                self.assertEqual(r.returncode, 2, r)
                self.assertIn(said, r.stderr)
        self.assertEqual(self.settings(HT_SOURCE_DISKS="1G,1G", IMGS="a b c d", **row).returncode, 0)

    def test_where_they_are(self):
        t = text_of(HT1)
        at = [t.index(x) for x in ("SDISKS=()\n", 'imgs+=("$R/blank-$i.qcow2")', "n=${#imgs[@]}\nsrc=()", "HT_BULK+=('blank-*.qcow2')", 'ht_begin; mkdir -p "$S"\n',
                                   '|| qemu-img create -q -f qcow2 "$R/blank-$i.qcow2"', "prep_key put || {", "sh /root/ht-source-prep; r=$?", "\n            prep_key drop\n")]
        self.assertEqual(at, sorted(at))
        self.assertLess(t.index("local prc=$?\n            # t2-only: source-disks"), at[-1])

    def test_the_passphrase(self):
        with tempfile.TemporaryDirectory() as d:
            w(f"{d}/pass", "a secret\n")
            b = blocks(HT1, "source-disks")[0]
            r = bash(self.BEFORE + b + f'gpass={d}/pass gkey=gk\nsshk() {{ echo "$1|$2|$(cat)"; }}\nprep_key put; prep_key drop </dev/null\n',
                     {"HT_SOURCE_PREP_KEY": "1", "HT_NO_T2_ROW": "1"})
            self.assertEqual(r.stdout, "gk|umask 077; cat > /run/ht-prep-pass|a secret\ngk|rm -f /run/ht-prep-pass|\n", r)
            r = bash(self.BEFORE + b + 'sshk() { echo no; }\nprep_key put; prep_key drop\n')
            self.assertEqual((r.stdout, r.returncode), ("", 0))

    def test_vm_mount(self):
        with tempfile.TemporaryDirectory() as d:
            for f in ("nbd0", "nbd0p1", "nbd0p2", "nbd1", "nbd2", "nbd3"):
                w(f"{d}/{f}", "")
            script = ('set -euo pipefail\ncompgen() { ls $2 2>/dev/null; }\n'
                      f'blkid() {{ case ${{@: -1}} in {d}/nbd0) echo ext4 ;; {d}/nbd1) echo crypto_LUKS ;; {d}/nbd2) return 2 ;; *) echo zfs_member ;; esac; }}\n'
                      f'devs=({d}/nbd0 {d}/nbd1 {d}/nbd2 {d}/nbd3) parts=({d}/nbd0p1 {d}/nbd0p2)\n' + blocks(MOUNT, "whole-disks")[0]
                      + 'printf "%s\\n" "${parts[@]##*/}"\n')
            self.assertEqual(bash(script).stdout.split(), ["nbd0p1", "nbd0p2"])
            r = bash(script, {"VM_MOUNT_WHOLE_DISKS": "1"})
            self.assertEqual((r.stdout.split(), r.returncode), (["nbd0p1", "nbd0p2", "nbd1"], 0), r)


if __name__ == "__main__":
    unittest.main()
