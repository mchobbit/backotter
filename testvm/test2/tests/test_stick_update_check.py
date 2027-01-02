"""testvm/stick-update-check.py's own eyes: what it says of a stick that is a file.  The QEMU runs are the
driver's; here a sparse file with real tables and, where mtools is, a real FAT stands for the stick, and each
damage that the driver exists to find must be found."""

import importlib.util
import json
import os
import shutil
import struct
import subprocess
import sys
import tempfile
import unittest
import uuid
from pathlib import Path

TOP = Path(__file__).resolve().parents[3]
MIB, SECTOR = 1 << 20, 512
PATH = os.environ.get("PATH", "") + ":/usr/sbin:/sbin"
TOOLS = all(shutil.which(p, path=PATH) for p in ("mcopy", "mkfs.vfat"))
ID = "11111111-2222-4333-8444-555555555555"


def load():
    spec = importlib.util.spec_from_file_location("stick_update_check", TOP / "testvm" / "stick-update-check.py")
    mod = importlib.util.module_from_spec(spec)
    sys.modules[spec.name] = mod
    spec.loader.exec_module(mod)
    return mod


suc = load()
OLD = {1: (64, 4095), 2: (4096, 6143), 3: (6144, 10239)}       # partition 3: 2 MiB
NEW = {1: (64, 6143), 2: (6144, 8191), 3: (8192, 12287)}
P4 = (20 * MIB // SECTOR, 28 * MIB // SECTOR - 1)
SIZE = 32 * MIB


def tables_on(path, parts, seed):
    """Both tables of PATH, with PARTS {number: (first, last)}: 248 entries, as xorriso makes them."""
    last = os.path.getsize(path) // SECTOR - 1
    ents = bytearray(248 * 128)
    for n, (a, z) in parts.items():
        ids = uuid.uuid5(uuid.NAMESPACE_DNS, f"{seed} {n}").bytes_le
        name = ("BKOBACKUP" if n == 4 else f"{seed}{n}").encode("utf-16-le")
        ents[(n - 1) * 128:n * 128] = b"T" * 16 + ids + struct.pack("<QQQ", a, z, 0) + name.ljust(72, b"\0")
    with open(path, "r+b") as f:
        for me, other, at in ((1, last, 2), (last, 1, last - 62)):
            raw = bytearray(SECTOR)
            struct.pack_into("<8sIIIIQQQQ16sQIII", raw, 0, b"EFI PART", 0x10000, 92, 0, 0, me, other, 64, last - 63,
                             uuid.uuid5(uuid.NAMESPACE_DNS, seed).bytes_le, at, 248, 128, 0)
            head = suc.gpt._finish({"raw": raw, "size": 92}, ents)
            f.seek(at * SECTOR)
            f.write(ents)
            f.seek(me * SECTOR)
            f.write(head)


def system(path, parts, seed, files):
    """An image's sector 0 and partitions 1 to 3 on PATH; FILES are partition 3's."""
    with open(path, "r+b") as f:
        f.write(seed.encode().ljust(510, b"B") + b"\x55\xaa")
        f.seek(parts[1][0] * SECTOR)
        f.write(seed.encode() * 4000)
    at, n = parts[3][0], parts[3][1] + 1 - parts[3][0]
    subprocess.run(["mkfs.vfat", "-F", "12", "-n", "BACKOTTER", "--offset", str(at), path, str(n // 2)], check=True,
                   capture_output=True, env=dict(os.environ, PATH=PATH))
    with tempfile.TemporaryDirectory() as d:
        for p, text in files.items():
            Path(d, p).parent.mkdir(parents=True, exist_ok=True)
            Path(d, p).write_bytes(text)
        suc.put_in(path, d)


def blank(path, size=SIZE):
    with open(path, "wb") as f:
        f.truncate(size)
    return str(path)


def stick_json(image, stick_id=None):
    return json.dumps({"format": "backotter-stick", "image_id": image, "stick_id": stick_id}).encode()


OWN = {"backotter/settings.json": b"mine", "backotter/.hidden": b"h", "backotter/reports/a long report.txt": b"r" * 9000}


@unittest.skipUnless(TOOLS, "mtools or mkfs.vfat isn't here")
class Updated(unittest.TestCase):
    def setUp(self):
        self.dir = tempfile.TemporaryDirectory()
        self.addCleanup(self.dir.cleanup)
        d = self.d = Path(self.dir.name)
        shipped = {"README.txt": b"top", "backotter/README.txt": b"about", "backotter/bin/bko-holt": b"new", "backotter/settings.json": b"empty"}
        self.image = blank(d / "new.img", 14 * MIB)
        tables_on(self.image, NEW, "new")
        system(self.image, NEW, "new", {**shipped, "backotter/stick.json": stick_json("new")})
        self.before = blank(d / "before.img")
        tables_on(self.before, {**OLD, 4: P4}, "old")
        system(self.before, OLD, "old", {"backotter/stick.json": stick_json("old", ID), "backotter/stick-backup/gpt": b"x", "lost.txt": b"l", **OWN})
        with open(self.before, "r+b") as f:
            for at in (P4[0] * SECTOR, 23 * MIB, P4[1] * SECTOR):
                f.seek(at)
                f.write(b"backups")
        # What a right update leaves: the old disk's IDs, the image's places and names.
        self.stick = shutil.copy(self.before, d / "stick.img")
        with open(self.stick, "r+b") as f:
            f.write(Path(self.image).read_bytes()[:SECTOR])
            f.seek(64 * SECTOR)
            f.write(Path(self.image).read_bytes()[64 * SECTOR:NEW[3][0] * SECTOR])
        system3 = {**shipped, **OWN, "backotter/stick.json": stick_json("new", ID)}
        scratch = blank(d / "scratch.img")
        tables_on(scratch, NEW, "new")
        system(scratch, NEW, "new", system3)
        with open(self.stick, "r+b") as f:
            f.seek(NEW[3][0] * SECTOR)
            f.write(Path(scratch).read_bytes()[NEW[3][0] * SECTOR:(NEW[3][1] + 1) * SECTOR])
        self.entries({**NEW, 4: P4})

    def entries(self, parts, guid=None):
        """Both tables: PARTS, with the image's names and the old GUIDs, or GUID."""
        was, new = suc.tables(self.before)["start"], suc.tables(self.image)["start"]
        ents = bytearray(len(was["entries"]))
        for n in parts:
            e = suc.entry(was, n) if n == 4 else suc.entry(new, n)[:16] + (guid or suc.entry(was, n)[16:32]) + suc.entry(new, n)[32:]
            ents[(n - 1) * 128:n * 128] = e
        with open(self.stick, "r+b") as f:
            for name, lba in (("start", 1), ("end", SIZE // SECTOR - 1)):
                h = suc.tables(self.before)[name]
                head = suc.gpt._finish(h, ents)
                f.seek(h["entries_lba"] * SECTOR)
                f.write(ents)
                f.seek(lba * SECTOR)
                f.write(head)

    def own(self):
        return suc.kept(suc.tree(self.before, str(self.d / "t")))

    def wrong(self, own=None, **more):
        return suc.update_wrong(self.stick, self.before, self.image, self.own() if own is None else own, ID, str(self.d / "t"), **more)

    def spoil(self, at, b=b"!"):
        with open(self.stick, "r+b") as f:
            f.seek(at)
            f.write(b)

    def test_a_right_update_passes(self):
        self.assertEqual(self.own(), OWN)
        self.assertEqual(self.wrong(), [])

    def test_each_byte_counts(self):
        for what, at in (("boot sector", 300), ("partitions 1 and 2", 70 * SECTOR), ("between partitions 3 and 4", 13 * MIB),
                         ("PARTITION 4 CHANGED", 27 * MIB), ("PARTITION 4 CHANGED", P4[1] * SECTOR + 511), ("after partition 4", 29 * MIB)):
            with self.subTest(what=what, at=at):
                with open(self.stick, "rb") as f:
                    f.seek(at)
                    was = f.read(1)
                self.spoil(at)
                bad = self.wrong()
                self.assertEqual(len(bad), 1, bad)
                self.assertIn(what, bad[0])
                self.assertIn(f"(byte {at})", bad[0])
                self.spoil(at, was)

    def test_tables_and_settings_count(self):
        self.assertEqual(self.wrong({**self.own(), "backotter/boot.env": b"e"}), ["backotter/boot.env is missing"])
        self.assertIn("backotter/settings.json has other bytes", self.wrong({}))
        self.entries({**NEW})
        self.assertTrue(any("partition 4's entry changed" in b for b in self.wrong()))
        self.spoil(SECTOR + 88)
        self.assertEqual(self.wrong(), ["its tables: start bad, end 1,2,3"])

    def test_new_guids(self):
        self.assertEqual(len(self.wrong(new_guids=True)), 6)    # the old ones aren't new
        self.entries({**NEW, 4: P4}, guid=b"n" * 16)
        self.assertEqual(self.wrong(new_guids=True), [])
        self.assertEqual(len(self.wrong()), 6)

    def test_after_a_cut(self):
        self.entries({4: P4})
        self.assertEqual(suc.cut_wrong(self.stick, self.before), [])
        self.assertEqual(suc.awaited(self.stick, "4", "4", 1), 0)
        self.assertEqual(suc.awaited(self.stick, suc.ALL4, "4", 0), 1)
        self.assertTrue(suc.settings_gone(self.stick))
        self.assertFalse(suc.starts_nothing(self.stick))
        self.spoil(0, bytes(440))
        self.assertTrue(suc.starts_nothing(self.stick))
        self.spoil(SECTOR + 88)                                 # one table bad: the other names them
        self.assertEqual(suc.cut_wrong(self.stick, self.before), [])
        self.spoil(SIZE - SECTOR + 88)
        self.spoil(24 * MIB)
        bad = suc.cut_wrong(self.stick, self.before)
        self.assertEqual([b.split(" (")[0].split(":")[0] for b in bad], ["PARTITION 4 CHANGED", "NO GOOD TABLE NAMES PARTITION 4"])

    def test_an_old_layout(self):
        start = 6 * MIB
        moved = suc.relaid(self.before, str(self.d / "moved.img"), start)
        t = suc.tables(moved)
        self.assertEqual({k: suc.listed(v) for k, v in t.items()}, {"start": "1,2,3,4", "end": "1,2,3,4"})
        self.assertEqual(suc.span(suc.entry(t["end"], 4)), (start, start + 8 * MIB))
        self.assertEqual(os.path.getsize(moved), SIZE - 14 * MIB)
        self.assertIsNone(suc.first_difference(self.before, P4[0] * SECTOR, moved, start, 8 * MIB))
        self.assertEqual(suc.kept(suc.tree(moved, str(self.d / "t"))), OWN)
        with self.assertRaises(suc.Wrong):
            suc.relaid(self.before, str(self.d / "moved.img"), 4 * MIB)     # into partition 3

    def test_the_fingerprint(self):
        was = suc.fingerprint(self.stick)
        full = self.d / "full.img"
        full.write_bytes(Path(self.stick).read_bytes())         # (no hole any more)
        self.assertEqual(suc.fingerprint(str(full)), was)
        self.spoil(SIZE - 1)
        self.assertNotEqual(suc.fingerprint(self.stick), was)


class Cases(unittest.TestCase):
    def test_each_has_words_and_code(self):
        for c in suc.WHAT:
            if c.startswith("cut-"):
                how, when = c.split("-")[1:]
                steps = suc.moment("a", when, 1000 * MIB, "/t/a.img")
                self.assertEqual(steps.count("type:UPDATE\\n"), 1, c)
                self.assertRegex(suc.cut_exit(how, when), r"^[0-9|]+$")
            else:
                self.assertTrue(hasattr(suc.Check, "case_" + c.replace("-", "_")), c)
        for guest, cases in suc.GUESTS.items():
            self.assertLessEqual(set(cases), set(suc.WHAT), guest)
        self.assertEqual(set(suc.GUESTS["debian13"]), set(suc.WHAT))

    def test_chosen(self):
        self.assertEqual(suc.chosen("debian13", ["refuse"]), suc.REFUSALS)
        self.assertEqual(suc.chosen("debian13", ["cut-pull-save", "update"]), ["update", "cut-pull-save"])
        self.assertEqual(len(suc.chosen("debian13", ["cut"])), 36)
        self.assertEqual(suc.chosen("alpine325", []), suc.FEW)
        for guest, word in (("debian13", "cut-pul"), ("alpine325", "after")):
            with self.assertRaises(SystemExit):
                suc.chosen(guest, [word])

    def test_only_a_plain_file_is_a_stick(self):
        with self.assertRaises(SystemExit):
            suc.raw_usb("/dev/null")
        with tempfile.NamedTemporaryFile() as f:
            self.assertIn(f"format=raw,file={f.name}", suc.raw_usb(f.name)[1])


if __name__ == "__main__":
    unittest.main()
