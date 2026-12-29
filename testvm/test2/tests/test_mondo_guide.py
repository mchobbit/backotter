"""bko-mondo-guide (docs/design/mondo-guided.md, mondo-guided-interfaces.md section 3).

fixtures/mondo-guide has excerpts of real documents of bko-mondo: four layouts (Debian 12, Rocky
Linux 10 with LVM, Ubuntu 24.04 with UEFI, Debian 13 with btrfs), refusals, and `check` and `unpack`
of one backup, once as it was made and once with eight bytes of set 20 overwritten.  The host names
are made up.  `room` is real in layout-ext4-bios.json and in check-good.json and check-damaged.json;
in the other layouts it is made up, since they are older than that field.  The disks, the search's
documents, bko-holt's plans and its events are made up here, in the shape of
testvm/rescue/scenarios and of `bko-store scan --mondo`."""

import ast
import contextlib
import copy
import io
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import time
import unittest
from importlib.machinery import SourceFileLoader
from pathlib import Path
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parent))
import test_stick_backup_stacks as stacks  # noqa: E402

GUIDE = stacks.LIB.parent / "bko-mondo-guide"
FIX = Path(__file__).resolve().parent / "fixtures/mondo-guide"
SCENARIOS = Path(__file__).resolve().parents[2] / "rescue/scenarios"
LAYOUTS = ("layout-ext4-bios.json", "layout-lvm-bios.json", "layout-ext4-uefi.json", "layout-btrfs-bios.json")
_wrote = sys.dont_write_bytecode
sys.dont_write_bytecode = True
g = SourceFileLoader("bko_mondo_guide", str(GUIDE)).load_module()
sys.dont_write_bytecode = _wrote

GB = 1 << 30
SERIAL = "0a7e50a9250b06f0d842049d40b764071c102a96...word."
MADE = "Sun Dec 27 11:35:28 UTC 2026"
HASH = "5" * 64
# The IDs of the ext4 layout's file systems are in its fixture.
OLD = json.loads((FIX / LAYOUTS[0]).read_text())
OLD_BYTES = OLD["layout"]["storage"]["disks"][0]["size_bytes"]
OLD_ID = OLD["layout"]["storage"]["disks"][0]["partitions"][2]["content"]["uuid"]


def fix(name):
    return json.loads((FIX / name).read_text())


def part(dev, size, fstype=None, label=None, uuid=None, at=(), kind="part", children=()):
    return {"name": dev, "kname": dev, "maj:min": "8:1", "type": kind, "size": size, "log-sec": 512, "tran": None, "ro": False,
            "model": None, "serial": None, "fstype": fstype, "label": label, "uuid": uuid, "partuuid": None, "pttype": None,
            "ptuuid": None, "mountpoints": list(at) or [None], "children": list(children)}


def disk(name, model, serial, size, tran, *parts, over=None):
    d = dict(part("/dev/" + name, size, kind="disk", children=parts), model=model, serial=serial, tran=tran, pttype="gpt",
             ptuuid="id-of-" + name)
    d.update(over or {})
    return d


def world():
    """The disks of the design's screen 5."""
    return [
        disk("sda", "Samsung SSD 870", "S5Y1", 500107862016, "sata", part("/dev/sda1", 200 * GB, "ntfs", "Windows", "W1"),
             part("/dev/sda2", 200 * GB, "ext4", None, "aa-2")),
        disk("nvme0n1", "KINGSTON NV2", "50026B", 1000204886016, "nvme"),
        disk("sdb", "WD Elements", "WX1234", 2000398934016, "usb",
             part("/dev/sdb1", 2000397795328, "ext4", "backups", "bb-1", ["/run/bko-store/mondo/fs/sdb1"])),
        disk("sdc", "Samsung T7", "S6X2", 1000204886016, "usb", part("/dev/sdc1", 1000203837440, "exfat", "old", "cc-1")),
        disk("sdd", "SanDisk Ultra", "4C53", 61530439680, "usb", part("/dev/sdd1", GB, "iso9660", "stick", "dd-1", ["/cdrom"]),
             part("/dev/sdd3", 8 * GB, "vfat", "BACKOTTER", "dd-3")),
        disk("sde", "Kingston DT", "60A4", 15483273216, "usb", part("/dev/sde1", 15 * GB, "vfat", "NOTES", "ee-1")),
        disk("sdf", "SATA DOM", "3JV1", 8012390400, "sata"),
    ]


def medium(i, number, last, device="/dev/sdb1", folder="/backups", **over):
    name = "mondorescue-%d.iso" % number
    m = {"id": i, "kind": "iso_file", "device": device, "fstype": "ext4", "label": "backups", "disks": [device[:8]],
         "folder": folder, "name": name, "size_bytes": 1000, "mtime_ns": 5, "mounted_at": "/run/bko-store/mondo/iso/%d" % i,
         "fs_mounted_at": "/run/bko-store/mondo/fs/" + device[5:], "loop": "/dev/loop%d" % i, "number": number, "last": last,
         "serial": SERIAL, "hostname": "alder", "made": MADE, "records": True}
    m.update(over)
    return m


def disc(i, number, last, **over):
    at = "/run/bko-store/mondo/fs/sr0"
    return medium(i, number, last, **dict({"kind": "disc", "device": "/dev/sr0", "disks": ["/dev/sr0"], "folder": None, "name": None,
                                           "loop": None, "mounted_at": at, "fs_mounted_at": at, "size_bytes": None,
                                           "mtime_ns": None}, **over))


def scan(*media, **over):
    disks = [{"name": n, "type": "disk", "model": m, "serial": s, "size_bytes": b, "tran": "usb"} for n, m, s, b in (
        ("/dev/sdb", "WD Elements", "WX1234", 2000398934016), ("/dev/sdc", "Samsung T7", "S6X2", 1000204886016),
        ("/dev/sda", "Samsung SSD 870", "S5Y1", 500107862016))]
    disks.append({"name": "/dev/sr0", "type": "rom", "model": "DVD", "serial": None, "size_bytes": 700 << 20, "tran": "sata"})
    d = {"format": "bko-store-mondo", "schema": 1, "base": "/run/bko-store/mondo", "drives": 1, "disks": disks,
         "looked_at": [{"device": "/dev/sdb1", "fstype": "ext4", "label": "backups", "uuid": "bb-1", "size_bytes": 1,
                        "disks": ["/dev/sdb"], "how": "mount", "iso_files": 3, "media": 3},
                       {"device": "/dev/sdc1", "fstype": "exfat", "label": "old", "uuid": "cc-1", "size_bytes": 1,
                        "disks": ["/dev/sdc"], "how": "mount", "iso_files": 0, "media": 0}],
         "not_looked_at": [{"device": "/dev/sda3", "fstype": "crypto_LUKS", "label": None, "size_bytes": 1, "disks": ["/dev/sda"],
                            "code": "encrypted", "why": "encrypted, not looked at"}],
         "limits": [], "bad_isos": [], "media": list(media)}
    d.update(over)
    return d


def three(start=0, **over):
    return [medium(start + n - 1, n, n == 3, **over) for n in (1, 2, 3)]


TWO_PLACES = three() + three(3, device="/dev/sdc1", folder="/old")


class Base(unittest.TestCase):

    def setUp(self):
        self.t = Path(tempfile.mkdtemp(prefix="bko-mondo-guide-"))
        self.addCleanup(shutil.rmtree, self.t, True)
        self.n = 0
        for name in ("SYS_BLOCK", "DEV_DISK", "UDEV_DATA", "MOUNTINFO"):
            p = mock.patch.object(g, name, str(self.t / name.lower()))
            p.start()
            self.addCleanup(p.stop)
        for d in ("sys_block", "dev_disk", "udev_data"):
            (self.t / d).mkdir()

    def put(self, d):
        self.n += 1
        p = self.t / ("in-%d.json" % self.n)
        p.write_text(d if isinstance(d, str) else json.dumps(d))
        return str(p)

    def run_main(self, *argv):
        class Out(io.StringIO):
            buffer = None
        out, err = Out(), io.StringIO()
        out.buffer = io.BytesIO()
        with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
            code = g.main([str(a) for a in argv])
        return code, out.getvalue() + out.buffer.getvalue().decode("utf-8", "surrogateescape"), err.getvalue()

    def word(self, *argv):
        """The document of a word, which has to be one that the command can show and use."""
        code, out, err = self.run_main(*argv)
        self.assertEqual((code, err), (0, ""))
        d = json.loads(out)
        self.assertEqual((d["format"], d["schema"], d["word"]), ("bko-mondo-guide", 1, argv[0]))
        self.fit_to_show(d)
        for q in d.get("questions") or []:
            self.fit_to_show(q)
        if d.get("warning"):
            self.fit_to_show(d["warning"])
        return d

    def fit_to_show(self, q):
        for line in q["screen"] + [q["again"] or ""]:
            self.assertTrue(line.isprintable(), repr(line))
            self.assertLessEqual(g.width(line), 80, line)
        self.assertEqual(q["prompt"] is None, not q["answers"])
        self.assertEqual(len({a["key"] for a in q["answers"]}), len(q["answers"]))

    def fails(self, code, *argv):
        got, out, err = self.run_main(*argv)
        self.assertEqual((got, out), (code, ""))
        self.assertRegex(err, r"\Abko-mondo-guide: .*\n\Z")
        return err

    def text(self, d):
        return "\n".join(d["screen"])

    def flat(self, d):
        return " ".join(self.text(d).split())

    def do(self, d, typed, field=None):
        code, out, _ = self.run_main("answer", self.put(d), typed, *([field] if field else []))
        return out[:-1].split("\t") if code == 0 else code

    # ---- the documents of a run, one after the other

    def facts(self, disks=None, pvs="", *more):
        """The facts of the machine DISKS, with the /sys that belongs to it."""
        disks = world() if disks is None else disks
        for d in disks:
            sysfs = self.t / "sys_block" / d["kname"][5:]
            if not d["kname"].startswith("/dev/zram"):
                (sysfs / "device").mkdir(parents=True, exist_ok=True)
                if d["serial"]:
                    (sysfs / "device/serial").write_text(d["serial"] + "\n")

        def output_of(argv):
            return (pvs if isinstance(pvs, tuple) else (pvs, True)) if argv[0] == "pvs" else (json.dumps({"blockdevices": disks}), True)
        with mock.patch.object(g, "output_of", output_of):
            code, out, err = self.run_main("facts", *more)
        self.assertEqual((code, err), (0, ""))
        return json.loads(out)

    def group(self, d=None, *more):
        return self.word("group", self.put(d or scan(*three())), *more)

    def pick(self, *picks, layout=None, facts=None, found=None, stick="/dev/sdd"):
        argv = ["disks", self.put(layout or OLD), "--facts", self.put(facts or self.facts())]
        for f in found or [self.group()]:
            argv += ["--found", self.put(f)]
        argv += ["--stick", stick] if stick else []
        for p in picks:
            argv += ["--pick", p]
        return argv

    def choice(self, *picks, **over):
        d = self.word(*self.pick(*(picks or ("vda=/dev/nvme0n1,vda=fill",)), **over))
        self.assertEqual(d["next"], "done")
        return d

    def plan(self, choice, facts, problems=(), **over):
        """bko-holt's plan for CHOICE, in the shape of a recorded one."""
        d = json.loads((SCENARIOS / "app-lovelace-bystander/13/stdout").read_text())
        row, disks = d["disks"][0], {x["name"]: x for x in facts["disks"]}
        d["disks"] = []
        for p in choice["picks"]:
            r, x = copy.deepcopy(row), disks[p["disk"]]
            r["source"].update(name=p["old"], size_bytes=p["old_bytes"])
            r["target"].update(node=p["disk"][5:], path=p["disk"], by_id=p["by_id"], size_bytes=x["size_bytes"], serial=x["serial"])
            d["disks"].append(r)
        options = choice["load_options"]
        d.update(ok=not problems, exit=4 if problems else 0, problems=list(problems), plan_sha256=HASH,
                 erase=[options[i + 1] for i, o in enumerate(options) if o == "--erase"])
        d.update(over)
        return d


class TheProgram(Base):

    def test_it_writes_nothing_and_starts_only_lsblk_and_pvs(self):
        """It won't write a file, mount anything or start anything but `lsblk` and `pvs`."""
        tree = ast.parse(GUIDE.read_text())
        imported = {a.name for n in ast.walk(tree) if isinstance(n, ast.Import) for a in n.names}
        self.assertFalse(any(isinstance(n, ast.ImportFrom) for n in ast.walk(tree)))
        self.assertEqual(imported, {"calendar", "hashlib", "json", "mmap", "os", "re", "shlex", "subprocess", "sys", "time",
                                    "unicodedata"})
        used = {(n.value.id, n.attr) for n in ast.walk(tree) if isinstance(n, ast.Attribute) and isinstance(n.value, ast.Name)
                and n.value.id in ("os", "subprocess", "mmap")}
        self.assertEqual({a for m, a in used if m == "subprocess"}, {"run", "DEVNULL", "PIPE", "SubprocessError"})
        self.assertEqual({a for m, a in used if m == "os"},
                         {"path", "listdir", "stat", "open", "close", "lseek", "preadv", "fsencode", "fsdecode", "environ",
                          "O_RDONLY", "O_DIRECT", "O_CLOEXEC", "SEEK_END"})
        calls = [n for n in ast.walk(tree) if isinstance(n, ast.Call)]
        opened = [c for c in calls if isinstance(c.func, ast.Name) and c.func.id == "open"]
        self.assertTrue(opened)
        for c in opened:
            self.assertEqual(ast.unparse(c.args[1]), "'rb'")
        os_open = [ast.unparse(c.args[1]) for c in calls if ast.unparse(c.func) == "os.open"]
        self.assertEqual(os_open, ["os.O_RDONLY | os.O_DIRECT | os.O_CLOEXEC"])
        self.assertEqual({ast.unparse(c.args[0]) for c in calls if ast.unparse(c.func) == "output_of"}, {"LSBLK", "PVS"})
        self.assertEqual([ast.unparse(c.args[0]) for c in calls if ast.unparse(c.func) == "subprocess.run"], ["argv"])
        self.assertEqual((g.LSBLK[0], g.PVS[:2]), ("lsblk", ["pvs", "--readonly"]))
        self.assertTrue(os.access(GUIDE, os.X_OK))

    def test_it_runs_as_a_program(self):
        r = subprocess.run([sys.executable, "-B", str(GUIDE), "limits"], capture_output=True, text=True)
        self.assertEqual((r.returncode, r.stderr), (0, ""))
        self.assertTrue(r.stdout.startswith("This version can't restore:\n"))
        design = (GUIDE.parents[5] / "docs/design/mondo-guided.md").read_text()
        self.assertIn("```\n%s```" % r.stdout, design)

    def test_usage(self):
        l, f = self.put(OLD), self.put(self.group())
        for argv in (["nothing"], ["guesses"], ["guesses", l, l], ["guesses", l, "--facts", l], ["there"], ["there", "--found"],
                     ["describe", l, "--found", f, "--booted", "efi"], ["layout-said", l, "--exit", "x"],
                     ["layout-said", l, "--exit", "0", "--exit", "0"], ["group", l, "--backup", ""],
                     ["failure", "--cause", "odd", "--step", "", "--reason", "", "--choice", l, "--found", f, "--erased", "yes"]):
            self.fails(2, *argv)

    def test_a_file_that_isnt_what_it_should_be_is_an_error(self):
        """Never a guess: exit 1, and nothing on standard output."""
        good = self.group()
        for bad in ("", "{", "[]", "null", '{"format": "bko-mondo-guide"}', {"format": "bko-mondo-guide", "schema": 2, "word": "group"},
                    {"format": "bko-mondo-guide", "schema": True, "word": "group"}, '{"format": "bko-mondo-guide", "schema": NaN}',
                    dict(good, word="disks"), "[" * 100000):
            p = self.put(bad)
            self.fails(1, "describe", self.put(OLD), "--found", p, "--booted", "bios")
            self.fails(1, "group", p)
            self.fails(1, "guesses", p)
            self.fails(1, "there", "--found", p)
            self.fails(1, "ids", self.put(OLD), "--facts", p, "--choice", p, "--found", p)
        self.fails(1, "group", str(self.t / "none"))

    def test_a_field_that_is_missing_is_an_error(self):
        for path in ("mondo.open", "storage.disks", "storage.disks.0.size_bytes", "storage.disks.0.name", "mondo",
                     "storage.disks.0.logical_sector_size", "storage.mounts", "storage.disks.0.partitions"):
            d = copy.deepcopy(OLD)
            at = d["layout"]
            *way, last = path.split(".")
            for k in way:
                at = at[int(k)] if k.isdigit() else at[k]
            del at[last]
            self.fails(1, "guesses", self.put(d))
        d = copy.deepcopy(OLD)
        del d["room"]
        self.fails(1, *self.pick(layout=d))
        f = self.facts()
        for k in ("size_bytes", "sector", "usb", "read_only", "real", "contents"):
            bad = copy.deepcopy(f)
            del bad["disks"][1][k]
            self.fails(1, *self.pick(facts=bad))
        for k in ("disks", "number", "last", "device", "kind", "mounted_at", "id"):
            m = medium(0, 1, True)
            del m[k]
            self.fails(1, "group", self.put(scan(m)))
        self.fails(1, "group", self.put(scan(medium(0, 1, True, disks=["/dev/sdz"]))))
        self.fails(1, "group", self.put(scan(medium(0, 1, True, disks=[]))))

    def test_nothing_that_moves_the_cursor_gets_through(self):
        """It won't let a control character through, or a line over 80 columns."""
        nasty = "x\x1b[2J\x07\r\n\x9b1m\u202e" + "\udcff" + "\u6f22" * 50 + "y" * 200
        media = three(hostname=nasty, made=nasty, label=nasty)
        for m in media:
            m["name"] = nasty + m["name"]
        s = scan(*media, *three(3, device="/dev/sdc1", folder="/" + nasty))
        s["disks"][0].update(model=nasty)
        s["looked_at"][0]["label"] = nasty
        s["not_looked_at"][0].update(why=nasty, device="/dev/mapper/" + nasty)
        s["bad_isos"] = [{"device": "/dev/sdb1", "path": "/" + nasty, "why": nasty}]
        s["limits"] = [{"device": nasty, "what": "iso_files", "max": 200}]
        f = self.word("group", self.put(s))
        self.assertEqual(f["next"], "several")
        self.word("group", self.put(scan(*media[:2])))
        found = self.word("group", self.put(s), "--backup", f["backups"][0]["key"])
        lay = copy.deepcopy(OLD)
        lay["layout"]["host"]["hostname"] = nasty
        lay["layout"]["mondo"]["backup"].update(system=nasty, made=nasty)
        lay["layout"]["mondo"]["grade"]["text"] = nasty
        lay["layout"]["mondo"]["open"] += [{"code": "new", "level": x, "what": nasty} for x in ("stop", "loss", nasty)]
        lay["layout"]["storage"]["mounts"].append({"device": "vda3", "target": "/" + nasty, "fstype": "ext4"})
        lay["room"][0].update(mounted_at="/" + nasty, on=nasty)
        disks = world()
        disks[1].update(model=nasty, children=[part("/dev/nvme0n1p1", GB, "ext4", nasty, "u")])
        disks[2].update(model=nasty)
        disks[4].update(model=nasty)
        facts = self.facts(disks)
        self.word("describe", self.put(lay), "--found", self.put(found), "--booted", "uefi")
        self.word("guesses", self.put(lay))
        over = dict(layout=lay, facts=facts, found=[found])
        self.word(*self.pick(**over))
        self.word(*self.pick("vda=/dev/nvme0n1", **over))
        choice = self.choice(**over)
        base = ["--choice", self.put(choice), "--found", self.put(found)]
        self.word("failure", "--cause", "step", "--step", nasty, "--reason", nasty, "--erased", "yes", *base)
        self.word("cannot", "--reason", nasty, "--found", self.put(found))
        self.word("layout-said", self.put({"format": "bko-mondo-error", "schema": 1, "exit": 3, "code": "needs_answer", "text": nasty,
                                           "needs": [{"name": "os", "why": nasty, "offer": nasty}]}), "--exit", 3)
        check = fix("check-damaged.json")
        check["incomplete"]["items"][2].update(path="/etc/" + nasty, text=nasty)
        self.word("check", self.put(check), "--exit", 4, "--checked", self.put(lay), *base, "--there", self.put(
            {"format": "bko-mondo-guide", "schema": 1, "word": "there", "next": "yes"}), "--dmesg", self.put(""), "--since", 0)
        self.word("confirm", "--plan", self.put(self.plan(choice, facts)), "--exit", 0, "--facts", self.put(facts), *base,
                  "--checked", self.put(lay), "--check", self.put(check), "--ids", self.put(
                      {"format": "bko-mondo-guide", "schema": 1, "word": "ids", "next": "ok", "same": []}))
        code, out, _ = self.run_main("list", self.put(check))
        self.assertEqual(code, 0)
        self.assertTrue(all(line.isprintable() for line in out.splitlines()))


    def test_fold(self):
        for first in ("", "  ", " " * 90, "x" * 90):
            lines = g.fold("some words, and " + "z" * 200, first)
            self.assertTrue(all(g.width(x) <= g.TEXT for x in lines), lines)
            self.assertEqual("".join("".join(lines).split()).lstrip("x"), "somewords,and" + "z" * 200)

    def test_the_last_look_at_each_line(self):
        """Whatever made a screen: `safe` is what it goes through."""
        for line in ("x" * 300, "  " + "word " * 60, "\u6f22" * 90, "a\x1b[2Jb\tc\nd"):
            for out in g.safe([line]):
                self.assertTrue(out.isprintable() and g.width(out) <= 80, repr(out))

    def test_sizes(self):
        for n, a, b in ((17179869184, "16G", "16 GiB"), (1023, "1023B", "1023 bytes"), (1000204886016, "931.5G", "931.5 GiB"),
                        (2000398934016, "1.8T", "1.8 TiB"), (1024 ** 2 - 1, "1024K", "1024 KiB"), (0, "0B", "0 bytes")):
            self.assertEqual((g.lsblk_size(n), g.size(n)), (a, b))


class ForTheShell(Base):

    def test_get(self):
        d = self.put({"a": {"b": ["x", "y"]}, "yes": True, "no": False, "none": None, "n": 5, "o": {}, "l": [], "q": [{"name": "os"}],
                      "line": "x\ny", "odd": "a\udcffb"})
        for field, want in (("a.b", "x\ny\n"), ("a.b.1", "y\n"), ("yes", "yes\n"), ("no", "no\n"), ("none", ""), ("n", "5\n"),
                            ("l", ""), ("nothing.there", ""), ("q.0.name", "os\n"), ("a.b.7", ""), ("odd", "a\udcffb\n")):
            self.assertEqual(self.run_main("get", d, field)[:2], (0, want), field)
        for field in ("o", "line", "q", "a"):
            self.fails(1, "get", d, field)

    def test_show_and_answer(self):
        d = self.word("guesses", str(FIX / LAYOUTS[0]))
        p = self.put(d)
        self.assertEqual(self.run_main("show", p)[1], self.text(d) + "\n")
        self.assertEqual(self.run_main("answer", p, "accept")[:2], (0, "accept\t\n"))
        for typed in ("Accept", "accept ", "", "ERASE", "--help", "y"):
            self.assertEqual(self.run_main("answer", p, typed)[:2], (3, ""), typed)

    def test_free_text_is_one_printable_line(self):
        d = self.word("layout-said", self.put({"format": "bko-mondo-error", "schema": 1, "exit": 3, "code": "needs_answer", "text": "x",
                                               "needs": [{"name": "disk.vda", "why": "how large?", "offer": None}]}), "--exit", 3)
        p = self.put(d)
        for typed, want in (("16 GiB", (0, "text\t16 GiB\n")), ("--x", (0, "text\t--x\n")), ("q", (0, "stop\t\n")), ("", (3, "")),
                            ("a\tb", (3, "")), ("a\x1b", (3, "")), ("x" * 200, (0, "text\t" + "x" * 200 + "\n")), ("x" * 201, (3, ""))):
            self.assertEqual(self.run_main("answer", p, typed, "questions.0")[:2], want, typed)

    def test_list(self):
        code, out, _ = self.run_main("list", FIX / "check-damaged.json")
        self.assertEqual(code, 0)
        self.assertIn("data_damaged  /usr/lib/modules/6.1.0-58-amd64/modules.symbols  damaged gzip data (its CRC is wrong)\n", out)
        for i in fix("check-damaged.json")["incomplete"]["items"] + fix("check-damaged.json")["notes"]["items"]:
            self.assertIn(i["text"], out)
        d = fix("unpack-damaged.json")
        d["incomplete"]["unlisted"] = 12
        out = self.run_main("list", self.put(d))[1]
        self.assertTrue(out.startswith("12 not listed\n"))
        self.assertNotIn("look here", out)
        d["check_now"] = [{"what": "look here", "risk": "it may not start"}]
        self.assertTrue(self.run_main("list", self.put(d))[1].endswith("look here  it may not start\n"))
        self.fails(1, "list", self.put(OLD))

    def test_systems(self):
        out = self.run_main("systems", FIX / "systems.json")[1]
        self.assertEqual(" ".join(out.split()).split(", "), [s["name"] for s in fix("systems.json")["systems"]])
        self.assertLessEqual(max(map(len, out.splitlines())), 80)


class Facts(Base):

    def test_each_disk_and_what_is_on_it(self):
        (self.t / "sys_block/nvme0n1").mkdir()
        (self.t / "sys_block/nvme0n1/wwid").write_text("eui.0025\n")
        for link, to in (("ata-Samsung_S5Y1", "sda"), ("wwn-0x5", "sda"), ("wwn-0x5-part1", "sda1"), ("nvme-other", "nvme0n1"),
                         ("nvme-x_50026B", "nvme0n1"), ("usb-gone", "sdz")):
            os.symlink(str(self.t / "dev" / to), self.t / "dev_disk" / link)
        disks = world() + [disk("zram0", None, None, GB, None), part("/dev/loop0", GB, "squashfs", kind="loop"),
                           part("/dev/sr0", GB, "iso9660", kind="rom")]
        systems = self.put("/dev/sda2\tUbuntu 22.04.5 LTS\n")
        f = self.facts(disks, "", "--systems", systems)
        by = {d["name"]: d for d in f["disks"]}
        self.assertEqual(list(by), ["/dev/" + n for n in ("sda", "nvme0n1", "sdb", "sdc", "sdd", "sde", "sdf", "zram0")])
        self.assertEqual((by["/dev/sda"]["by_id"], by["/dev/nvme0n1"]["by_id"], by["/dev/sdf"]["by_id"]),
                         ("/dev/disk/by-id/wwn-0x5", "/dev/disk/by-id/nvme-x_50026B", None))
        self.assertEqual((by["/dev/nvme0n1"]["wwid"], by["/dev/nvme0n1"]["serial"], by["/dev/zram0"]["real"]), ("eui.0025", "50026B", False))
        self.assertEqual([c["system"] for c in by["/dev/sda"]["contents"]], [None, "Ubuntu 22.04.5 LTS"])
        self.assertEqual(f["probe"], ["/dev/sda2"])
        self.assertEqual([d for d in by if by[d]["usb"]], ["/dev/sdb", "/dev/sdc", "/dev/sdd", "/dev/sde"])

    def test_groups(self):
        lv = part("/dev/mapper/vg--x-root", GB, "ext4", None, "lv-1", kind="lvm")
        disks = [disk("sda", "A", "1", 9 * GB, "sata", part("/dev/sda1", GB, "LVM2_member", None, "pv-1", children=[lv]),
                      part("/dev/sda2", GB, "btrfs", "two", "bt-1")),
                 disk("sdb", "A", "2", 9 * GB, "sata", part("/dev/sdb1", GB, "LVM2_member", None, "pv-2", children=[lv]),
                      part("/dev/sdb2", GB, "btrfs", "two", "bt-1"), part("/dev/sdb3", GB, "btrfs", "one", "bt-2")),
                 disk("sdc", "A", "3", 9 * GB, "sata", part("/dev/sdc1", GB, "linux_raid_member", "h:0", "md-1"),
                      part("/dev/sdc2", GB, "zfs_member", "tank", "5"), part("/dev/sdc3", GB, "LVM2_member", None, "pv-3")),
                 disk("sdd", "A", "4", 9 * GB, "sata", part("/dev/sdd1", GB, "linux_raid_member", "h:0", "md-1"))]
        for pvs in ("  /dev/sda1\tvg-x\tID1\n  /dev/sdb1\tvg-x\tID1\n  /dev/sdc3\tvg-x\tID2\n", ""):
            f = self.facts(disks, pvs)
            got = {c["device"]: (c["group"], c["also_on"]) for d in f["disks"] for c in d["contents"]}
            self.assertEqual(got["/dev/sda1"], ("vg-x", ["/dev/sdb"]))
            self.assertEqual(got["/dev/sda2"], ("two", ["/dev/sdb"]))
            self.assertEqual(got["/dev/sdb3"], (None, []))
            self.assertEqual(got["/dev/sdc1"], ("h:0", ["/dev/sdd"]))
            self.assertEqual(got["/dev/sdc2"], ("tank", []))
            # Another group of the same name isn't this one.
            self.assertEqual(got["/dev/sdc3"], ("vg-x" if pvs else None, []))
            self.assertEqual(f["probe"], ["/dev/mapper/vg--x-root", "/dev/sda2", "/dev/sdb3"])

    def test_what_lsblk_doesnt_say_is_an_error(self):
        for bad in (None, "", "{}", '{"blockdevices": 1}', json.dumps({"blockdevices": [dict(world()[0], ro=None)]}),
                    json.dumps({"blockdevices": [dict(world()[0], size=None)]})):
            with mock.patch.object(g, "output_of", lambda argv, bad=bad: (bad or "", bad is not None) if argv[0] == "lsblk" else ("", False)):
                self.fails(1, "facts")

    @unittest.skipUnless(shutil.which("lsblk"), "needs lsblk")
    def test_the_real_lsblk_takes_these_options(self):
        """It reads this machine's list and goes by its form only."""
        out, well = g.output_of(g.LSBLK)
        if not well:
            self.skipTest("lsblk can't list the devices here")
        for d in json.loads(out)["blockdevices"]:
            self.assertLessEqual({"name", "kname", "maj:min", "type", "size", "log-sec", "ro", "mountpoints", "pttype"}, set(d))


class Group(Base):

    def test_one(self):
        d = self.group()
        self.assertEqual((d["next"], d["answers"], d["held_disks"]), ("one", [], ["/dev/sdb"]))
        b = d["chosen"]
        self.assertEqual((b["state"], b["count"], b["here"], b["media"], b["disks"], b["hostname"], b["kind"]),
                         ("complete", 3, [1, 2, 3], [0, 1, 2], ["/dev/sdb"], "alder", "iso_file"))
        self.assertEqual(b["media_dirs"], ["/run/bko-store/mondo/iso/%d" % i for i in range(3)])
        self.assertEqual(d["screen"][:3], ["  /dev/sdb1  (ext4, labelled backups)  ... a Mondo backup",
                                           "  /dev/sdc1  (exfat, labelled old)     ... none",
                                           "  /dev/sda3  (LUKS)                    ... encrypted, not looked at"])

    def test_several(self):
        d = self.group(scan(*TWO_PLACES))
        self.assertEqual((d["next"], len(d["backups"]), d["chosen"]), ("several", 2, None))
        self.assertEqual(d["held_disks"], ["/dev/sdb", "/dev/sdc"])
        self.assertEqual(d["backups"][1]["copy_of"], d["backups"][0]["key"])
        self.assertIn("""Found 2 Mondo backups:

  1. alder, made Sun Dec 27 11:35:28 UTC 2026
     3 ISO files in backups/ on /dev/sdb (WD Elements, 1.8T, serial WX1234)
     all 3 discs are there
  2. alder, made Sun Dec 27 11:35:28 UTC 2026: another copy of 1
     3 ISO files in old/ on /dev/sdc (Samsung T7, 931.5G, serial S6X2)
     all 3 discs are there

Which one?  1-2, or q to stop:""", self.text(d))
        self.assertEqual(self.do(d, "2"), ["backup", d["backups"][1]["key"]])
        self.assertEqual((self.do(d, "3"), self.do(d, ""), self.do(d, "Q")), (3, 3, ["stop", ""]))
        again = self.group(scan(*TWO_PLACES), "--backup", d["backups"][1]["key"])
        self.assertEqual((again["next"], again["chosen"]["disks"]), ("one", ["/dev/sdc"]))
        self.assertIn("  /dev/sda3  (LUKS)                    ... encrypted, not looked at", again["screen"])

    def test_a_backup_that_isnt_there_any_more(self):
        d = self.group(scan(*TWO_PLACES))
        key = d["backups"][1]["key"]
        for s in (scan(*three()), scan(), scan(*three(), *three(3, device="/dev/sdc1", folder="/old")[:2])):
            d = self.group(s, "--backup", key)
            self.assertEqual((d["next"], d["chosen"], self.do(d, "")), ("gone", None, ["look", ""]))

    def test_a_key_stays_the_same_with_other_names(self):
        one = self.group()
        s = scan(*three(device="/dev/sdc1"))
        s["looked_at"][0]["uuid"], s["looked_at"][1]["uuid"] = "cc-1", "bb-1"
        self.assertEqual(self.group(s)["chosen"]["key"], one["chosen"]["key"])

    def test_something_is_missing(self):
        d = self.group(scan(medium(0, 1, False), medium(1, 3, False)))
        b = d["backups"][0]
        self.assertEqual((d["next"], b["state"], b["missing"], b["more_after"], b["count"]), ("incomplete", "missing", [2], 3, None))
        self.assertIn("""This backup isn't complete.

  alder, made Sun Dec 27 11:35:28 UTC 2026""", self.text(d))
        self.assertIn("""  here:     disc 1, disc 3
  missing:  disc 2, and the ones after disc 3

BackOtter can't restore from part of a backup.  Copy the missing ISO files to
the same folder, or connect the disk that has them.

Enter: look again   q: stop""", self.text(d))
        self.assertEqual(self.do(d, ""), ["look", ""])
        self.assertEqual(d["held_disks"], ["/dev/sdb"])

    def test_very_many_missing(self):
        d = self.group(scan(medium(0, 4294967295, True)))
        self.assertEqual((d["next"], d["backups"][0]["state"], d["backups"][0]["count"]), ("incomplete", "missing", 4294967295))
        self.assertLess(len(d["screen"]), 25)

    def test_the_same_number_twice_and_a_wrong_last_one(self):
        d = self.group(scan(*three(), medium(3, 2, False, name="b-2.iso")))
        self.assertEqual((d["next"], d["backups"][0]["state"], d["backups"][0]["twice"]),
                         ("incomplete", "twice", [{"number": 2, "names": ["mondorescue-2.iso", "b-2.iso"]}]))
        d = self.group(scan(medium(0, 1, True), medium(1, 2, False)))
        self.assertEqual((d["next"], d["backups"][0]["state"]), ("incomplete", "not_last"))
        d = self.group(scan(medium(0, 1, True), medium(1, 2, True)))
        self.assertEqual((d["next"], d["backups"][0]["state"]), ("incomplete", "not_last"))

    def test_parts_in_two_folders_are_one_backup(self):
        d = self.group(scan(medium(0, 1, False), medium(1, 3, True), medium(2, 2, False, device="/dev/sdc1", folder="/old")))
        self.assertEqual((d["next"], d["chosen"]["media"], d["chosen"]["disks"]), ("one", [0, 2, 1], ["/dev/sdb", "/dev/sdc"]))
        # But not if a number is there twice.
        d = self.group(scan(medium(0, 1, False), medium(1, 1, False, device="/dev/sdc1"), medium(2, 2, True, device="/dev/sdc1")))
        self.assertEqual((d["next"], [b["state"] for b in d["backups"]]), ("several", ["missing", "complete"]))
        self.assertEqual(self.do(d, "2"), 3)
        self.assertIn("Not complete, so these can't be chosen:", self.text(d))
        self.assertIn("ISO files to the same folder, or connect the disk that has them. Which one?", self.flat(d))

    def test_without_a_serial_the_names_tell(self):
        media = [medium(0, 1, False, name="x-1.iso", serial=None), medium(1, 2, True, name="x-2.iso", serial=None),
                 medium(2, 1, True, name="y-1.iso", serial=None),
                 medium(3, 1, True, kind="folder", name="copied", loop=None, serial=None)]
        d = self.group(scan(*media))
        self.assertEqual([b["media"] for b in d["backups"]], [[0, 1], [2], [3]])

    def test_discs(self):
        d = self.group(scan(disc(0, 1, False)))
        self.assertEqual(d["next"], "discs")
        self.assertIn("this computer has 1 drive", self.flat(d))
        self.assertIn("dd if=/dev/sr0 of=mondo-1.iso bs=1M", self.text(d))
        self.assertEqual(self.group(scan(disc(0, 1, False), drives=2))["next"], "incomplete")
        self.assertEqual(self.group(scan(disc(0, 1, True)))["next"], "one")

    def test_folders_that_are_too_far_down(self):
        """It won't say "none" of a file system of which it searched only the first folders."""
        s = scan(*three(), limits=[{"device": "/dev/sdc1", "what": "folders", "max": 4}, {"device": "/dev/sdb1", "what": "folders", "max": 4}])
        d = self.group(s)
        self.assertEqual(d["screen"][:2], ["  /dev/sdb1  (ext4, labelled backups)  ... a Mondo backup",
                                           "  /dev/sdc1  (exfat, labelled old)     ... none up to 4 folders down"])
        self.assertNotIn("the search stopped", self.text(d))
        self.assertIn({"disk": "/dev/sdc", "what": "sdc1 (only up to 4 folders down)", "folders": 4}, d["doubts"])

    def test_none(self):
        d = self.group(scan())
        self.assertEqual(d["next"], "none")
        self.assertIn("No Mondo backup was found on any disk or disc.", self.text(d))
        self.assertEqual((self.do(d, ""), self.do(d, "?"), self.do(d, "q")), (["look", ""], ["limits", ""], ["stop", ""]))


class LayoutSaid(Base):

    def said(self, d, code, *more):
        return self.word("layout-said", self.put(d), "--exit", code, *more)

    def error(self, code, exit=3, **over):
        return dict({"format": "bko-mondo-error", "schema": 1, "exit": exit, "code": code, "text": "the reason", "needs": None,
                     "faults": None}, **over)

    def test_a_layout(self):
        for name in LAYOUTS:
            d = fix(name)
            self.assertEqual(self.said(d, d["exit"])["next"], "check")
        for d, code in ((OLD, 0), (dict(OLD, exit=1), 1), (dict(OLD, layout=None), 4), ("", 0), ("{", 4)):
            self.assertEqual(self.said(d, code)["next"], "stop")

    def test_the_real_refusals(self):
        d = self.said(fix("refused-os.json"), 3)
        self.assertEqual((d["next"], d["code"], d["reason"]), ("cannot", "os_unsupported", fix("refused-os.json")["text"]))
        d = self.said(fix("refused-missing.json"), 3)
        self.assertEqual((d["next"], self.do(d, "")), ("media", ["look", ""]))
        self.assertIn("medium 5 isn't the last one; the ones after it are missing", self.flat(d))
        self.assertEqual(self.said(fix("refused-partial.json"), 3)["next"], "cannot")

    def test_every_code(self):
        """It will take a problem or refusal that it doesn't know for `stop` (or, for layout's exit 3, for a system that can't
        be restored whole)."""
        for code in ("not_a_medium", "medium_missing", "medium_twice", "mixed_backups", "no_records", "set_missing", "set_twice",
                     "differential", "media_type", "unknown_suffix", "slice0", "unreadable"):
            self.assertEqual(self.said(self.error(code), 3)["next"], "media", code)
        for code in ("os_unsupported", "luks", "md", "zfs", "multipath", "dmraid", "partial_backup", "partition_image", "arch",
                     "loader", "fs_unsupported", "no_program", "something_new"):
            d = self.said(self.error(code), 3)
            self.assertEqual(d["next"], "cannot", code)
            self.assertIn("the reason", d["reason"])
        for d, code in ((self.error("usage", 2), 2), (self.error("os_unknown", 1), 1), (self.error("luks"), 4), (self.error(None), 3),
                        (self.error("needs_answer"), 3), (self.error("needs_answer", needs=[]), 3),
                        (self.error("needs_answer", needs=[{"name": "a b", "why": "x"}]), 3),
                        (self.error("needs_answer", needs=[{"name": "a=b", "why": "x"}]), 3)):
            self.assertEqual(self.said(d, code)["next"], "stop")

    def test_which_system(self):
        d = self.said(self.error("os_unknown"), 3, "--systems", FIX / "systems.json")
        self.assertEqual(d["next"], "system")
        for i, s in enumerate(fix("systems.json")["systems"], 1):
            self.assertIn("%2d. %s" % (i, s["name"]), self.text(d))
            self.assertEqual(self.do(d, str(i)), ["set", "os=" + s["os"]])
        self.assertEqual(self.said(self.error("os_unknown"), 3)["next"], "cannot")

    def test_questions(self):
        needs = [{"name": "boot.disk", "why": "which disk did it start from?", "offer": "vda"}, {"name": "x", "why": "why", "offer": None}]
        d = self.said(self.error("needs_answer", needs=needs), 3)
        self.assertEqual((d["next"], [q["name"] for q in d["questions"]]), ("questions", ["boot.disk", "x"]))
        self.assertIn("perhaps: vda", self.text(d["questions"][0]))
        self.assertEqual(self.do(d, "vdb", "questions.0"), ["text", "vdb"])
        self.assertEqual(self.do(d, "Q", "questions.1"), ["stop", ""])
        d = self.said(self.error("usage", 2), 2, "--asked")
        self.assertEqual((d["next"], self.text(d)), ("again", "That can't be right: the reason"))


class OldComputer(Base):

    def describe(self, name, booted):
        return self.word("describe", FIX / name, "--found", self.put(self.group()), "--booted", booted)

    def test_the_page(self):
        d = self.describe(LAYOUTS[0], "bios")
        self.assertIn("""3 ISO files in backups/ on /dev/sdb (WD Elements, 1.8T, serial WX1234)
Restores of this system from Mondo backups have been tested.
BIOS, GRUB

Disk vda, 16 GiB, MBR, starts the machine
""", self.text(d))
        self.assertTrue(self.flat(d).startswith("Backup of alder: Debian GNU/Linux 12 (bookworm), made "))
        self.assertRegex(self.text(d), r"\n  vda1 +[0-9.]+ MiB  Linux +ext4  /boot\n")
        self.assertRegex(self.text(d), r"\n  vda3 +[0-9.]+ GiB  Linux +ext4  /\n")
        self.assertEqual((self.do(d, ""), self.do(d, "y"), self.do(d, "Y"), self.do(d, "n"), self.do(d, "q")),
                         (["no", ""], ["yes", ""], ["yes", ""], ["no", ""], ["stop", ""]))
        self.assertIsNone(d["warning"])

    def test_every_partition_volume_and_mount_is_there(self):
        for name in LAYOUTS:
            lay, text = fix(name)["layout"], self.text(self.describe(name, "bios"))
            for x in lay["storage"]["disks"][0]["partitions"]:
                self.assertRegex(text, r"\n  %s " % x["name"])
            for x in lay["storage"]["dm_devices"]:
                self.assertRegex(text, r"\n  %s/%s " % (x["dm"]["vg"], x["dm"]["lv"]))
            for m in lay["storage"]["mounts"]:
                if m["device"].startswith(("vd", "dm")):
                    self.assertIn(m["target"], text)
            self.assertIn("starts the machine", text)

    def test_bios_and_uefi(self):
        for name, booted, words in ((LAYOUTS[0], "uefi", 'choose "Legacy" or "CSM" start'), (LAYOUTS[2], "bios", 'choose "UEFI" start')):
            d = self.describe(name, booted)
            self.assertIn("The restored system may not start here.", self.flat(d["warning"]))
            self.assertIn(words, self.flat(d["warning"]))
            self.assertEqual((self.do(d, "", "warning"), self.do(d, "y", "warning")), (["no", ""], ["yes", ""]))
            self.assertEqual("can't make a start entry" in self.flat(d["warning"]), booted == "bios")
        self.assertIsNone(self.describe(LAYOUTS[2], "uefi")["warning"])
        bad = copy.deepcopy(OLD)
        bad["layout"]["firmware"]["mode"] = "coreboot"
        self.fails(1, "describe", self.put(bad), "--found", self.put(self.group()), "--booted", "bios")


class Guesses(Base):

    def shown(self, point, d):
        """Whether POINT is on the page D, in its own words or in the line that takes several together."""
        flat = self.flat(d)
        if " ".join(g.clean(point["what"]).split()) in flat:
            return True
        if point["code"] not in g.MADE:
            return False
        devices = [m.group(0) for p in point["paths"] for m in [re.match(r"/storage/(disks/\d+/partitions|dm_devices)/\d+", p)] if m]
        self.assertTrue(devices)
        return "how the file system" in flat

    def test_every_point_of_real_backups(self):
        """It will show every guess, also one whose code it doesn't know."""
        for name in LAYOUTS:
            points = fix(name)["layout"]["mondo"]["open"]
            d = self.word("guesses", FIX / name)
            self.assertEqual((d["next"], d["points"]), ("accept", len(points)))
            self.assertIn("filled in %d point" % len(points), self.flat(d))
            for p in points:
                self.assertTrue(self.shown(p, d), p["code"])
        self.assertIn("- how the file systems on vda1 and vda3 were made (2 points)",
                      self.text(self.word("guesses", FIX / LAYOUTS[3])))

    def test_unknown_codes_and_levels(self):
        d = copy.deepcopy(OLD)
        d["layout"]["mondo"]["open"] = [
            {"code": "brand_new", "level": "differs", "what": "something " + "long " * 60 + "end"},
            {"code": "other_new", "level": "worse", "what": "of a level that isn't known"},
            {"code": "ext_features", "level": "start", "what": "a point with a strange path", "paths": ["/boot/x"]},
            {"code": "ext_features", "level": "start", "what": "a point with a lost path", "paths": ["/storage/disks/9/partitions/0/x"]},
            {"code": "no_words", "level": "loss"}, {"level": None}]
        out = self.word("guesses", self.put(d))
        flat = self.flat(out)
        self.assertEqual(out["points"], 6)
        for words in ("something " + "long " * 60 + "end", "a point with a strange path", "a point with a lost path", "(no_words)", "(no code)"):
            self.assertIn(words, flat)
        stop = flat.index("can stop halfway")
        self.assertTrue(stop < flat.index("of a level that isn't known") < flat.index("may not start:"))

    def test_none(self):
        self.assertEqual(self.word("guesses", self.put(dict(OLD, accepted=True, exit=0)))["next"], "none")
        d = copy.deepcopy(OLD)
        d["layout"]["mondo"]["open"] = []
        self.assertEqual(self.word("guesses", self.put(d))["next"], "none")
        d = copy.deepcopy(OLD)
        d["layout"]["mondo"]["open"] = ["a text"]
        self.fails(1, "guesses", self.put(d))
        d = copy.deepcopy(OLD)
        del d["accepted"]
        self.fails(1, "guesses", self.put(d))

    def test_tested_only_if_proven(self):
        for grade, want in (("proven", True), ("proven_other_disks", False), ("modelled", False), (None, False)):
            d = copy.deepcopy(OLD)
            d["layout"]["mondo"]["grade"] = {"name": grade, "text": "x"} if grade else None
            self.assertEqual("have been tested" in self.flat(self.word("guesses", self.put(d))), want, grade)

    def test_only_the_word(self):
        d = self.word("guesses", FIX / LAYOUTS[0])
        self.assertEqual((self.do(d, "accept"), self.do(d, "d"), self.do(d, "q")), (["accept", ""], ["details", ""], ["stop", ""]))
        for typed in ("", "y", "yes", "Accept", "a", "ACCEPT"):
            self.assertEqual(self.do(d, typed), 3)


class Disks(Base):

    def refused(self, facts=None, **over):
        d = self.word(*self.pick(facts=facts, **over))
        return d, {r["disk"]: r["code"] for r in d["refused"]}

    def test_the_page(self):
        found = self.group(scan(*TWO_PLACES), "--backup", self.group(scan(*TWO_PLACES))["backups"][0]["key"])
        f = self.facts(None, "", "--systems", self.put("/dev/sda2\tUbuntu 22.04.5 LTS\n"))
        d, codes = self.refused(f, found=[found])
        self.assertEqual((d["next"], d["about"], d["offered"]), ("disk", "vda", ["/dev/sda", "/dev/nvme0n1"]))
        self.assertEqual(codes, {"/dev/sdb": "backup", "/dev/sdc": "medium", "/dev/sdd": "stick", "/dev/sde": "usb", "/dev/sdf": "smaller"})
        self.assertEqual(self.text(d), """The old computer had 1 disk.  Choose the disk that takes its place.
Everything on the disk that you choose will be erased.

  1. /dev/sda (Samsung SSD 870, 465.8G, serial S5Y1, SATA)
       sda1 ntfs "Windows"
       sda2 ext4, holds Ubuntu 22.04.5 LTS
       It can hold a Mondo backup that wasn't seen: sda3 (encrypted, not
         looked at).
  2. /dev/nvme0n1 (KINGSTON NV2, 931.5G, serial 50026B, NVMe)
       nothing that is recognised

Not offered:
  /dev/sdb (WD Elements, 1.8T, serial WX1234): it holds the backup
  /dev/sdc (Samsung T7, 931.5G, serial S6X2): it holds a Mondo backup too
  /dev/sdd (SanDisk Ultra, 57.3G, serial 4C53): the BackOtter stick
  /dev/sde (Kingston DT, 14.4G, serial 60A4): connected by USB
  /dev/sdf (SATA DOM, 7.5G, serial 3JV1): smaller than the old disk (16 GiB)

Old disk vda (16 GiB, starts the machine) goes onto:  1-2, or q to stop""")
        self.assertEqual((self.do(d, "2"), self.do(d, ""), self.do(d, "3"), self.do(d, "b")), (["disk", "/dev/nvme0n1"], 3, 3, 3))

    def test_a_medium_of_any_search_is_held(self):
        """It won't offer the stick, or a disk on which any search of this run found any Mondo medium."""
        disks = world()
        disks[1]["children"] = [part("/dev/nvme0n1p1", GB, "ext4", None, "n1")]
        s = scan(*three(), medium(3, 2, False, device="/dev/nvme0n1p1", disks=["/dev/nvme0n1"], serial="another"))
        s["disks"].append({"name": "/dev/nvme0n1", "type": "disk", "model": "KINGSTON NV2", "serial": "50026B",
                           "size_bytes": 1000204886016, "tran": "nvme"})
        first = self.word("group", self.put(s))
        self.assertEqual((first["next"], first["held_disks"]), ("several", ["/dev/sdb", "/dev/nvme0n1"]))
        second = self.group()
        d, codes = self.refused(self.facts(disks), found=[first, second])
        self.assertEqual((d["offered"], codes["/dev/nvme0n1"]), (["/dev/sda"], "medium"))
        # Also when the kernel gave it another name since.
        disks[0], disks[1] = (dict(disks[1], name="/dev/sda", kname="/dev/sda", children=[]),
                              dict(disks[0], name="/dev/nvme0n1", kname="/dev/nvme0n1", children=[]))
        shutil.rmtree(self.t / "sys_block")
        d, codes = self.refused(self.facts(disks), found=[first, second])
        self.assertEqual((codes["/dev/sda"], codes["/dev/nvme0n1"]), ("medium", "medium"))

    def test_the_backups_disk_under_another_name_is_held(self):
        disks = [d for d in world() if d["name"] != "/dev/sdb"] + [dict(world()[2], name="/dev/sdx", kname="/dev/sdx", tran="sata")]
        d, codes = self.refused(self.facts(disks))
        self.assertEqual(codes["/dev/sdx"], "backup")
        # And if it isn't found at all, nothing is offered.
        self.fails(1, *self.pick(facts=self.facts(disks[:-1])))

    def test_a_disk_is_known_again_by_its_size_and_model_too(self):
        """Without a serial number these are all that there is.  Another disk isn't held for the lack of one."""
        s = scan(*three(), medium(3, 2, False, device="/dev/sdz1", disks=["/dev/sdz"], serial="another"))
        s["disks"].append({"name": "/dev/sdz", "type": "disk", "model": "M", "serial": None, "size_bytes": 32 * GB, "tran": "sata"})
        found = self.group(s, "--backup", self.group(s)["backups"][0]["key"])
        for model, size, code in (("M", 32 * GB, "medium"), ("N", 32 * GB, None), ("M", 33 * GB, None)):
            shutil.rmtree(self.t / "sys_block")
            f = self.facts(world() + [disk("sdg", model, None, size, "sata")])
            d, codes = self.refused(f, found=[found])
            self.assertEqual((codes.get("/dev/sdg"), "/dev/sdg" in d["offered"]), (code, code is None), (model, size))

    def test_what_is_only_a_container_has_no_doubt(self):
        """A disk that was connected after the search: what is on it could have been searched, or not."""
        for fstype, doubt in (("ext4", True), ("vfat", True), ("swap", False), ("LVM2_member", False), ("crypto_LUKS", False),
                              ("linux_raid_member", False), ("zfs_member", False)):
            shutil.rmtree(self.t / "sys_block")
            f = self.facts(world() + [disk("sdg", "M", "9", 32 * GB, "sata", part("/dev/sdg1", GB, fstype, None, "g1"))])
            self.assertEqual("It wasn't searched for a Mondo backup." in self.flat(self.refused(f)[0]), doubt, fstype)

    def test_a_backup_on_a_disc(self):
        """An optical drive is no disk that could be missing."""
        d = self.word(*self.pick(found=[self.group(scan(disc(0, 1, True)))]))
        self.assertEqual((d["next"], d["offered"]), ("disk", ["/dev/sda", "/dev/nvme0n1"]))

    def test_each_reason(self):
        """It won't offer a USB disk, an SD card, a read-only disk, a smaller one, one with other sectors, or one that can't be
        told from another."""
        old = OLD_BYTES
        kinds = [
            ("sdg", dict(ro=True), "read_only"), ("sdh", dict(tran="usb"), "usb"), ("mmcblk0", {}, "usb"),
            ("sdi", {"log-sec": 4096}, "sector"), ("sdj", dict(size=old - 1), "smaller"), ("sdk", dict(size=old), None),
            ("sdl", dict(size=old + 1), None)]
        disks = world() + [disk(n, "M", "serial-" + n, 32 * GB, "sata", over=over) for n, over, _ in kinds]
        d, codes = self.refused(self.facts(disks))
        for n, _, code in kinds:
            self.assertEqual(codes.get("/dev/" + n), code, n)
            self.assertEqual("/dev/" + n in d["offered"], code is None)
            self.assertIn("/dev/%s (M" % n, self.text(d))
        self.assertIn("by 1 bytes", self.flat(d))

    def test_twins(self):
        for serials, codes in ((("", None), "twin"), (("same", "same"), "twin"), (("one", "two"), None)):
            shutil.rmtree(self.t / "sys_block")
            disks = world() + [disk("sdg", "M", serials[0], 32 * GB, "sata"), disk("sdh", "M ", serials[1], 32 * GB, "sata")]
            got = self.refused(self.facts(disks))[1]
            self.assertEqual((got.get("/dev/sdg"), got.get("/dev/sdh")), (codes, codes))
        # Of another size, or another model, they can be told apart.
        for other in (disk("sdh", "M", None, 33 * GB, "sata"), disk("sdh", "N", None, 32 * GB, "sata")):
            shutil.rmtree(self.t / "sys_block")
            got = self.refused(self.facts(world() + [disk("sdg", "M", None, 32 * GB, "sata"), other]))[1]
            self.assertEqual((got.get("/dev/sdg"), got.get("/dev/sdh")), (None, None))
        # A twin that isn't offered itself counts as well.
        disks = world() + [disk("sdg", "M", None, 32 * GB, "sata"), disk("sdh", "M", None, 32 * GB, "usb")]
        shutil.rmtree(self.t / "sys_block")
        self.assertEqual(self.refused(self.facts(disks))[1]["/dev/sdg"], "twin")

    def test_no_disk_disappears(self):
        """It will name each disk that isn't offered, with the reason.  Only what isn't a real disk is left out."""
        disks = world() + [disk("zram0", None, None, 32 * GB, None), disk("sdg", "Card reader", "9", 0, "usb")]
        f = self.facts(disks)
        d, codes = self.refused(f)
        self.assertEqual(sorted(d["offered"] + list(codes)), sorted(x["name"] for x in world()))
        for r in d["refused"]:
            self.assertIn(": " + " ".join(r["why"].split()), self.flat(d))

    def test_no_stick(self):
        """A system started from a disc has none: then it is a USB disk like another."""
        self.assertEqual(self.refused(stick=None)[1]["/dev/sdd"], "usb")
        self.assertEqual(self.refused(stick="sdd")[1]["/dev/sdd"], "stick")

    def test_the_old_computers_own_disk(self):
        disks = world()
        disks[0]["children"][1]["uuid"] = OLD_ID.upper()
        text = self.text(self.refused(self.facts(disks))[0])
        self.assertEqual(text.count("looks like the old computer's own disk"), 1)
        self.assertLess(text.index("looks like"), text.index("2. /dev/nvme0n1"))

    def test_the_new_room(self):
        d = self.word(*self.pick("vda=/dev/nvme0n1"))
        self.assertEqual((d["next"], self.text(d)), ("room", """/dev/nvme0n1 is 915 GiB larger than the old disk.

  1. Give the new room to / (ext4 on vda3)
  2. Leave the new room unused

b: choose another disk   q: stop   Choose 1-2:"""))
        self.assertEqual((self.do(d, "1"), self.do(d, "2"), self.do(d, "b")), (["room", "vda=fill"], ["room", "unused"], ["back", ""]))
        d = self.choice()
        self.assertEqual(d["load_options"], ["--map", "vda=/dev/nvme0n1", "--only-disk", "/dev/nvme0n1", "--erase", "/dev/nvme0n1",
                                             "--fit", "vda=fill"])
        self.assertEqual((d["targets"], d["picks"][0]["fit_for"]), (["/dev/nvme0n1"], "/ (ext4 on vda3)"))
        d = self.choice("vda=/dev/nvme0n1,unused")
        self.assertNotIn("--fit", d["load_options"])
        self.assertIsNone(d["picks"][0]["fit"])

    def test_the_link_is_what_bko_holt_gets(self):
        os.symlink(str(self.t / "nvme0n1"), self.t / "dev_disk/wwn-0x0025")
        link = "/dev/disk/by-id/wwn-0x0025"
        self.assertEqual(self.choice("vda=/dev/nvme0n1,unused")["load_options"],
                         ["--map", "vda=" + link, "--only-disk", link, "--erase", link])

    def test_when_the_room_isnt_asked_for(self):
        for more, want in ((GB - 1, "done"), (GB, "room"), (0, "done")):
            shutil.rmtree(self.t / "sys_block")
            f = self.facts(world() + [disk("sdg", "M", "9", OLD_BYTES + more, "sata")])
            self.assertEqual(self.word(*self.pick("vda=/dev/sdg", facts=f))["next"], want, more)
        lay = copy.deepcopy(OLD)
        for r in lay["room"]:
            r["fit"] = None
        d = self.word(*self.pick("vda=/dev/nvme0n1", layout=lay))
        self.assertEqual(d["next"], "done")
        self.assertIn("The new room stays unused", self.text(d))

    def test_a_pick_that_wasnt_offered(self):
        for pick in ("vda=/dev/sdb", "vda=/dev/sde", "vda=/dev/sdf", "vda=/dev/none", "vdb=/dev/sda", "vda", "vda=",
                     "vda=/dev/nvme0n1,vda=grow", "vda=/dev/nvme0n1,"):
            self.fails(2, *self.pick(pick))

    def two(self):
        lay = copy.deepcopy(OLD)
        lay["layout"]["storage"]["disks"].append({"name": "vdb", "size_bytes": 20 * GB, "logical_sector_size": 512, "boot_code": None,
                                                  "partition_table": {"type": "gpt"}, "partitions": []})
        return lay

    def test_two_old_disks(self):
        d = self.word(*self.pick(layout=self.two()))
        self.assertEqual((d["about"], self.do(d, "b")), ("vda", 3))
        d = self.word(*self.pick("vda=/dev/sda,vda=fill", layout=self.two()))
        self.assertEqual((d["next"], d["about"], d["offered"], self.do(d, "b")), ("disk", "vdb", ["/dev/nvme0n1"], ["back", ""]))
        self.assertIn("it takes the place of vda", self.text(d))
        self.fails(2, *self.pick("vda=/dev/sda,vda=fill", "vdb=/dev/sda", layout=self.two()))
        self.fails(2, *self.pick("vda=/dev/sda,vda=fill", "vda=/dev/nvme0n1", layout=self.two()))
        d = self.word(*self.pick("vda=/dev/sda,vda=fill", "vdb=/dev/nvme0n1", layout=self.two()))
        self.assertEqual((d["next"], d["targets"]), ("done", ["/dev/sda", "/dev/nvme0n1"]))
        self.assertEqual(d["load_options"].count("--erase"), 2)
        self.assertIn("The new room stays unused", self.text(d))

    def test_none_can_be_offered(self):
        few = [d for d in world() if d["name"] not in ("/dev/sda", "/dev/nvme0n1")]
        d = self.word(*self.pick(facts=self.facts(few)))
        self.assertEqual((d["next"], self.do(d, ""), self.do(d, "q")), ("none", ["look", ""], ["stop", ""]))
        self.assertIn("/dev/sdf (SATA DOM", self.text(d))
        # The case isn't to be opened while the computer runs.
        self.assertIn("Switch the computer off, put in a disk that is at least as large as the old one, start BackOtter again,", self.flat(d))
        d = self.word(*self.pick(facts=self.facts(few + [world()[0]]), layout=self.two()))
        self.assertEqual(d["next"], "none")
        self.assertIn("The old computer had 2 disks, and only 1 here can be used.", self.flat(d))
        # Two that can be used, but only for the same old disk.
        lay = self.two()
        lay["layout"]["storage"]["disks"][1]["size_bytes"] = 1200000000000
        self.assertEqual(self.word(*self.pick(layout=lay))["next"], "none")


@unittest.skipUnless(stacks.BASH, "needs bash")
class LikeFindDisks(Base, stacks.LibBase):
    """It will give the same internal disks as `find_disks` in bko-stick-lib."""

    def setUp(self):
        Base.setUp(self)
        for d in ("bin", "work", "run"):
            (self.t / d).mkdir(exist_ok=True)

    def test_the_same_disks(self):
        disks = world() + [
            disk("sdg", "RO", "g", 32 * GB, "sata", over={"ro": True}), disk("mmcblk0", "Card", "h", 32 * GB, None),
            disk("mmcblk1", "Card", "h1", 32 * GB, None, over={"ro": True}), disk("vda", None, "i", 32 * GB, None),
            disk("zram0", None, None, 32 * GB, None), disk("sdj", "FW", "j", 32 * GB, "ieee1394"),
            disk("sdk", "USB", "k", 32 * GB, "usb", over={"ro": True}), part("/dev/loop0", 32 * GB, kind="loop"), part("/dev/sr0", GB, kind="rom")]
        f = self.facts(disks)
        lines = "".join("%s %s %s %d\n" % (d["name"][5:], d["type"], d["tran"] or "", d["ro"]) for d in disks)
        stacks.exe(self.t / "bin/lsblk", '#!/bin/bash\n[[ "$*" == "-dnro NAME,TYPE,TRAN,RO" ]] || exit 1\ncat %s\n' % self.put(lines))
        r = self.run_bash('real_disk() { [[ -e %s/$1/device ]]; }\nSTICK=sdd HOLD_DISKS=(sdb)\nfind_disks\n'
                          'echo "I: ${INTERNAL[*]}"; echo "E: ${EXTERNALS[*]}"' % (self.t / "sys_block"))
        internal = ["/dev/" + n for n in re.search(r"^I: (.*)$", r.stdout, re.M).group(1).split()]
        external = ["/dev/" + n for n in re.search(r"^E: (.*)$", r.stdout, re.M).group(1).split()]
        self.assertEqual(internal, ["/dev/sda", "/dev/nvme0n1", "/dev/sdf", "/dev/vda", "/dev/sdj"], r.stderr)
        lay = copy.deepcopy(OLD)
        lay["layout"]["storage"]["disks"][0]["size_bytes"] = 1       # find_disks doesn't look at the size
        d = self.word(*self.pick(facts=f, layout=lay))
        self.assertEqual(d["offered"], internal)
        self.assertEqual([x["disk"] for x in d["refused"] if x["code"] == "usb"], external)


class Ids(Base):

    def ids(self, disks, layout=None, picks=("vda=/dev/nvme0n1,unused",), *more):
        f, found = self.facts(disks), self.group()
        c = self.choice(*picks, facts=f, layout=layout)
        return self.word("ids", self.put(layout or OLD), "--facts", self.put(f), "--choice", self.put(c), "--found", self.put(found), *more)

    def test_none_and_the_target(self):
        self.assertEqual(self.ids(world())["next"], "ok")
        disks = world()
        disks[1]["children"] = [part("/dev/nvme0n1p1", GB, "ext4", None, OLD_ID.upper())]
        d = self.ids(disks)
        self.assertEqual((d["next"], d["same"]), ("ok", ["/dev/nvme0n1"]))

    def test_another_disk(self):
        for at in (0, 5):
            disks = world()
            disks[at]["children"][0]["uuid"] = OLD_ID
            d = self.ids(disks)
            self.assertEqual((d["next"], d["others"]), ("other_disk", [disks[at]["name"]]))
            self.assertIn("%s has the same file system IDs as the backup: it looks like the old computer's own disk." % disks[at]["name"],
                          self.flat(d))
            self.assertEqual((self.do(d, "b"), self.do(d, "q"), self.do(d, "")), (["back", ""], ["stop", ""], 3))
        d = self.ids(disks, None, ("vda=/dev/nvme0n1,unused",), "--restored", "/dev/sde")
        self.assertIn("an earlier restore of this backup is on it", self.flat(d))

    def test_the_backups_own_disk_wins(self):
        disks = world()
        disks[0]["children"][0]["uuid"] = disks[2]["children"][0]["uuid"] = OLD_ID
        d = self.ids(disks)
        self.assertEqual((d["next"], {a["do"] for a in d["answers"]}), ("backup_disk", {"stop"}))

    def test_volumes_count_too(self):
        lay = fix(LAYOUTS[1])
        for x in lay["layout"]["storage"]["dm_devices"] + lay["layout"]["storage"]["disks"][0]["partitions"]:
            disks = world()
            disks[0]["children"][0]["uuid"] = x["content"]["uuid"] if x["content"] else None
            want = "other_disk" if x["content"] and x["content"]["uuid"] else "ok"
            self.assertEqual(self.ids(disks, lay)["next"], want)


class Plan(Base):

    def setUp(self):
        super().setUp()
        self.f = self.facts()
        self.c = self.choice(facts=self.f)

    def judge(self, plan, code):
        return self.word("plan", self.put(plan), "--exit", code, "--choice", self.put(self.c), "--facts", self.put(self.f))

    def test_ok(self):
        d = self.judge(self.plan(self.c, self.f), 0)
        self.assertEqual((d["next"], d["hash"]), ("ok", HASH))

    def test_a_firmware_that_cant_be_written_to(self):
        """It won't ask about a UEFI restore whose boot step has to fail: it plans it without a start entry."""
        uefi = fix(LAYOUTS[2])
        f = self.facts()
        old = uefi["layout"]["storage"]["disks"][0]["name"]
        fit = next((r["fit"] for r in uefi["room"] if r["fit"]), "unused")
        pick = "%s=/dev/nvme0n1,%s" % (old, fit)
        for layout, choose, efivars, want in ((uefi, (), False, "no_entry"), (uefi, (), True, "ok"), (uefi, (), None, "ok"),
                                              (uefi, ("--no-entry",), False, "ok"), (OLD, (), False, "ok")):
            c = self.word(*self.pick(pick if layout is uefi else "vda=/dev/nvme0n1,vda=fill", facts=f, layout=layout), *choose)
            p = self.plan(c, f)
            p["here"]["efivars"] = efivars
            d = self.word("plan", self.put(p), "--exit", 0, "--choice", self.put(c), "--facts", self.put(f))
            self.assertEqual((d["next"], d["hash"] is None), (want, want != "ok"))
            self.assertEqual((c["load_options"][-2:] == ["--no-nvram", "--removable"], c["no_entry"]), (bool(choose), bool(choose)))
        # The two always go together.
        c["no_entry"] = True
        self.fails(1, "plan", self.put(p), "--exit", 0, "--choice", self.put(c), "--facts", self.put(f))

    def test_a_plan_for_other_disks_stops(self):
        def change(f):
            p = self.plan(self.c, self.f)
            f(p)
            return p
        sda = {"path": "/dev/sda", "serial": "S5Y1", "size_bytes": 500107862016}
        for f in (lambda p: p["disks"][0]["target"].update(sda), lambda p: p["disks"][0]["target"].update(serial="other"),
                  lambda p: p["disks"][0]["target"].update(serial=None), lambda p: p["disks"][0]["target"].update(size_bytes=1),
                  lambda p: p["disks"][0]["source"].update(name="vdb"), lambda p: p["disks"].append(copy.deepcopy(p["disks"][0])),
                  lambda p: p["disks"].clear(), lambda p: p["erase"].append("/dev/sda"), lambda p: p["erase"].clear(),
                  lambda p: p["disks"][0].update(target=None), lambda p: p.update(plan_sha256=None), lambda p: p.pop("disks"),
                  lambda p: p.update(ok=False), lambda p: p.update(disks=[1])):
            d = self.judge(change(f), 0)
            self.assertEqual((d["next"], d["hash"]), ("stop", None))

    def test_every_problem(self):
        """It will take a problem that it doesn't know for `stop`."""
        def problem(c):
            return {"code": c, "text": "text of " + str(c), "disks": ["sda", "nvme0n1"]}
        rows = (("choose", ("target_too_small", "sector_size", "read_only", "boot_disk", "running_root", "no_such_disk")),
                ("in_use", ("in_use", "held_unreleasable")), ("same_ids", ("duplicate_vg",)), ("close", ("ours_busy",)),
                ("stop", ("kernel_cannot_mount", "tool_missing", "lvm_too_old", "bystander_touched", "something_new", None)))
        does = {"choose": {"back", "stop"}, "in_use": {"look", "back", "stop"}, "same_ids": {"back", "stop"}, "close": set(), "stop": set()}
        for want, codes in rows:
            for c in codes:
                d = self.judge(self.plan(self.c, self.f, [problem(c)]), 4)
                self.assertEqual((d["next"], {a["do"] for a in d["answers"]}, d["hash"]), (want, does[want], None), c)
                if want != "close":
                    self.assertIn("text of", self.flat(d))
        for codes, want in ((("ours_busy", "in_use"), "in_use"), (("sector_size", "in_use"), "in_use"), (("in_use", "duplicate_vg"), "same_ids"),
                            (("duplicate_vg", "new"), "stop"), (("ours_busy", "new"), "stop"), (("read_only", "ours_busy"), "choose")):
            self.assertEqual(self.judge(self.plan(self.c, self.f, [problem(c) for c in codes]), 4)["next"], want, codes)
        self.assertIn("/dev/sda has the same", self.flat(self.judge(self.plan(self.c, self.f, [problem("duplicate_vg")]), 4)))

    def test_odd_ends(self):
        good, bad = self.plan(self.c, self.f), self.plan(self.c, self.f, [{"code": "in_use", "text": "x"}])
        for d, code in ((good, 4), (good, 1), (bad, 0), (dict(good, exit=4), 4), ("", 0), ("{", 4),
                        ({"format": "bko-holt-error", "schema": 1, "exit": 2, "code": "usage", "text": "no"}, 2),
                        (dict(good, exit=0, problems=[{"code": "in_use"}]), 0), (dict(good, schema=2), 0)):
            self.assertEqual(self.judge(d, code)["next"], "stop")

    def test_the_plans_own_exit_status_has_to_be_the_programs(self):
        """Each of these would be a usual answer if the two agreed."""
        good, bad = self.plan(self.c, self.f), self.plan(self.c, self.f, [{"code": "in_use", "text": "x"}])
        for d, agrees, want in ((good, 0, "ok"), (bad, 4, "in_use")):
            self.assertEqual(self.judge(d, agrees)["next"], want)
            for exit in (0, 1, 4, None):
                if exit != agrees:
                    self.assertEqual(self.judge(dict(d, exit=exit), agrees)["next"], "stop", (want, exit))

    def test_a_plan_after_the_erase_may_not_erase_again(self):
        """It won't take a plan that erases a disk after the question about the erase is over."""
        argv = ["--exit", 0, "--choice", self.put(self.c), "--facts", self.put(self.f)]
        for will, want in ((True, "stop"), (None, "stop"), ("no", "stop"), (False, "ok")):
            p = self.plan(self.c, self.f)
            p["disks"][0]["target"]["will_erase"] = will
            d = self.word("plan", self.put(p), *argv, "--after-erase")
            self.assertEqual((d["next"], d["hash"]), (want, HASH if want == "ok" else None), will)
            if want == "stop":
                self.assertEqual(d["reason"], "/dev/nvme0n1 doesn't have the partitions that were just made, so bko-holt would erase it again.")
            # Before the erase that is as it should be.
            self.assertEqual(self.word("plan", self.put(p), *argv)["next"], "ok")
        # Of two disks one is enough.
        lay = Disks.two(self)
        c = self.choice("vda=/dev/sda,vda=fill", "vdb=/dev/nvme0n1", layout=lay, facts=self.f)
        p = self.plan(c, self.f)
        for row, will in zip(p["disks"], (False, True)):
            row["target"]["will_erase"] = will
        d = self.word("plan", self.put(p), "--exit", 0, "--choice", self.put(c), "--facts", self.put(self.f), "--after-erase")
        self.assertEqual((d["next"], d["reason"][:12]), ("stop", "/dev/nvme0n1"))

    def test_an_odd_end_keeps_the_problems_text(self):
        """Both are shown: that the end is odd, and what bko-holt said."""
        d = self.judge(self.plan(self.c, self.f, [{"code": "in_use", "text": "the disk is held"}], exit=1), 1)
        self.assertIn("ended in a way that this program doesn't know (exit code 1)", self.flat(d))
        self.assertIn("- the disk is held", self.flat(d))

    def test_a_real_plan_with_a_problem(self):
        d = json.loads((SCENARIOS / "app-lovelace-bystander/13/stdout").read_text())
        out = self.judge(d, 4)
        self.assertEqual((out["next"], out["codes"]), ("stop", ["bystander_touched"]))


class There(Base):

    def world(self):
        """Two ISO files on a disk, as the mounts and /sys show them: bko-store mounts an ext4 through a loop device."""
        top = self.t / "fs/sdb1"
        (top / "my backups").mkdir(parents=True)
        self.lines, media = ["40 1 7:7 / %s ro - ext4 /dev/loop7 ro" % top], []
        self.backing("loop7", "/dev/sdb1")
        for n in (1, 2):
            f = top / "my backups" / ("mondorescue-%d.iso" % n)
            f.write_bytes(b"x" * n)
            st = f.stat()
            at = "/run/bko-store/mondo/iso/%d" % (n - 1)
            media.append(medium(n - 1, n, n == 2, folder="/my backups", fs_mounted_at=str(top), size_bytes=st.st_size,
                                mtime_ns=st.st_mtime_ns))
            self.lines.append("4%d 1 7:%d / %s ro - iso9660 /dev/loop%d ro" % (n, n - 1, at, n - 1))
        self.top = top
        return self.group(scan(*media))

    def backing(self, loop, to):
        d = self.t / "sys_block" / loop / "loop"
        d.mkdir(parents=True, exist_ok=True)
        (d / "backing_file").write_text(to + "\n")

    def there(self, found, lines=None, read=lambda *a: None):
        (self.t / "mountinfo").write_text("\n".join(self.lines if lines is None else lines) + "\n")
        with mock.patch.object(g, "blocks_read", read):
            return self.word("there", "--found", self.put(found))

    def test_yes_and_every_way_to_be_gone(self):
        f, asked = self.world(), []
        self.assertEqual(self.there(f, read=lambda *a: asked.append(a))["next"], "yes")
        self.assertEqual(asked, [("/dev/sdb", "disk", 2000398934016)])
        for lines in (self.lines[1:], self.lines[:-1], [self.lines[0].replace("/dev/loop7", "/dev/loop8")] + self.lines[1:],
                      [self.lines[0].replace("/dev/loop7", "/dev/sdx1")] + self.lines[1:],
                      [x.replace("/dev/loop1", "/dev/loop9") for x in self.lines],
                      self.lines + ["50 1 0:9 / %s ro - tmpfs tmpfs ro" % self.top]):
            d = self.there(f, lines)
            self.assertEqual(d["next"], "gone", lines)
            self.assertTrue(d["why"])
        self.assertEqual(self.there(f, read=lambda *a: "it can't be read")["why"], "it can't be read")
        iso = self.top / "my backups/mondorescue-1.iso"
        st = iso.stat()
        os.utime(iso, ns=(st.st_atime_ns, st.st_mtime_ns + 1))
        self.assertEqual(self.there(f)["next"], "gone")
        iso.write_bytes(b"longer")
        os.utime(iso, ns=(st.st_atime_ns, st.st_mtime_ns))
        self.assertEqual(self.there(f)["next"], "gone")
        iso.unlink()
        self.assertEqual(self.there(f)["next"], "gone")

    def test_what_the_mount_shows(self):
        """The disk's file system through a loop device, as bko-store mounts ext4, XFS, F2FS and NTFS, or by itself as the others;
        and a btrfs that names another one of its devices.  Not another file system, though it is on the same disk."""
        f = self.world()
        for d in ("sdb/sdb1", "sdb/sdb2", "sdc/sdc1", "sdx/sdx1", "dm-4/slaves/sdc1", "dm-5/slaves/sdx1"):
            (self.t / "sys_block" / d).mkdir(parents=True)

        def next_of(source, fstype="ext4", disks=None):
            found = copy.deepcopy(f)
            for m in found["scan"]["media"] if disks else ():
                m["disks"] = disks
            line = self.lines[0].replace("- ext4 /dev/loop7", "- %s %s" % (fstype, source))
            return self.there(found, [line] + self.lines[1:])["next"]
        self.assertEqual((next_of("/dev/loop7"), next_of("/dev/sdb1", "exfat")), ("yes", "yes"))
        for to in ("/dev/sdx1", "/dev/sdb2"):
            self.backing("loop7", to)
            self.assertEqual((next_of("/dev/loop7"), next_of(to)), ("gone", "gone"), to)
        two = ["/dev/sdb", "/dev/sdc"]
        for source, want in (("/dev/sdb1", "yes"), ("/dev/sdc1", "yes"), ("/dev/sdc", "yes"), ("/dev/dm-4", "yes"), ("/dev/sdx1", "gone"),
                             ("/dev/dm-5", "gone")):
            self.assertEqual(next_of(source, "btrfs", two), want, source)
        self.assertEqual(next_of("/dev/sdc1", "ext4", two), "gone")

    def test_an_iso_file_without_a_loop_device(self):
        """The search couldn't tell which one it is, so nothing says that it is still there."""
        f = self.world()
        f["scan"]["media"][0]["loop"] = None
        self.assertEqual(self.there(f)["next"], "gone")
        self.assertEqual(self.there(f, self.lines[:1] + self.lines[2:])["next"], "gone")

    def test_blocks(self):
        """The reads themselves, on a file: it takes the first, a middle and the last block."""
        p = self.t / "disk"
        p.write_bytes(b"d" * (4096 * 1000))
        size, real, at = p.stat().st_size, os.preadv, []

        def preadv(fd, bufs, offset):
            at.append(offset)
            return real(fd, bufs, offset)
        try:
            os.close(os.open(p, os.O_RDONLY | os.O_DIRECT))
        except OSError:
            self.skipTest("no O_DIRECT here")
        with mock.patch.object(g.os, "preadv", preadv):
            self.assertIsNone(g.blocks_read(str(p), "disk", size))
        self.assertEqual(at, [0, 4096 * 500, 4096 * 999])
        self.assertTrue(g.blocks_read(str(p), "disk", size + 1))
        self.assertTrue(g.blocks_read(str(self.t / "none"), "disk", size))

        def broken(fd, bufs, offset):
            raise OSError(5, "Input/output error")
        with mock.patch.object(g.os, "preadv", broken):
            self.assertIn("Input/output error", g.blocks_read(str(p), "disk", size))


class KernelErrors(Base):

    def test_the_lines_of_these_disks_since_then(self):
        log = """[   99.0] I/O error, dev nvme0n1, sector 1 op 0x1:(WRITE)
[  101.0] I/O error, dev nvme0n1, sector 2 op 0x1:(WRITE)
[  102.0] Buffer I/O error on dev nvme0n1p3, logical block 5, lost async page write
[  103.0] I/O error, dev nvme0n10, sector 3
[  104.0] I/O error, dev sdb, sector 4 op 0x0:(READ)
[  105.0] EXT4-fs (nvme0n1p3): mounted filesystem with ordered data mode. Opts: errors=remount-ro
[  106.0] nvme0n1: p1 p2 p3
"""
        code, out, err = self.run_main("kernel-errors", "--dmesg", self.put(log), "--since", "100.5", "--disk", "/dev/nvme0n1", "--disk", "/dev/sda")
        self.assertEqual((code, err), (0, ""))
        self.assertEqual(out.splitlines(), log.splitlines()[1:3])
        self.assertEqual(self.run_main("kernel-errors", "--dmesg", self.put(""), "--since", "0", "--disk", "/dev/sda"), (0, "", ""))
        self.fails(2, "kernel-errors", "--dmesg", self.put(log), "--since", "0")


class Check(Base):

    def setUp(self):
        super().setUp()
        self.f = self.facts()
        self.found = self.group()

    def judge(self, doc, code, *more, choice=None, there="yes", dmesg="", found=None, layout=None):
        t = {"format": "bko-mondo-guide", "schema": 1, "word": "there", "next": there}
        return self.word("check", self.put(doc), "--exit", code, "--checked", self.put(layout or OLD), "--choice",
                         self.put(choice or self.choice(facts=self.f)), "--found", self.put(found or self.found), "--there", self.put(t),
                         "--dmesg", self.put(dmesg), "--since", "100.5", *more)

    def short(self, doc, fits="no", larger=2 * GB, exit=7, **over):
        d = copy.deepcopy(doc)
        d["room"][0].update(dict(fits=fits, larger_by_bytes=larger, remedy="the remedy"), **over)
        d["exit"] = exit
        return d

    def test_the_real_good_one(self):
        d = self.judge(fix("check-good.json"), 4)
        self.assertEqual((d["next"], d["damaged_files"], d["not_saved"]), ("ok", 0, 2))
        self.assertEqual([self.do(d, k) for k in ("", "q", "ERASE")], [["go_on", ""], ["stop", ""], 3])
        self.assertIn("No damage was found.  The files fit:\n  /      (ext4 on vda3)  the files take about 1.8 GiB, and it holds 12.8 GiB\n",
                      self.text(d))
        self.assertEqual(self.text(d).count("the files take about"), 2)
        self.assertIn("Mondo saved 15,935 files without a checksum. Damage in those can't be seen.", self.flat(d))
        self.assertIn("2 files weren't saved when the backup was made: they were gone, or couldn't be read. This is common.", self.flat(d))
        self.assertIn("... and 1 more: ", self.flat(d))

    def test_the_real_damaged_one(self):
        d = self.judge(fix("check-damaged.json"), 4)
        self.assertEqual((d["next"], d["damaged_files"], d["not_saved"]), ("damage", 1, 2))
        self.assertIn("PART OF THIS BACKUP IS DAMAGED.\n\n  damaged: 1 file, in /usr\n  WARNING: files in /usr are among them.", self.text(d))
        self.assertIn("/usr/lib/modules/6.1.0-58-amd64/modules.symbols: damaged gzip data (its CRC is wrong)", self.flat(d))
        self.assertEqual((self.do(d, "damaged"), self.do(d, "o"), self.do(d, "q")), (["damaged", ""], 3, ["stop", ""]))
        for typed in ("", "y", "Damaged", "accept", "ERASE"):
            self.assertEqual(self.do(d, typed), 3)

    def test_every_code(self):
        """It will take a loss with a code that it doesn't know for damage."""
        for code, damage in ([(c, False) for c in ("not_in_set", "newline_name", "big_file_missing", "partition_image")]
                             + [(c, False) for c in ("bad_name", "unsupported", "not_created", "link_target", "type_conflict", "owner", "mode",
                                                     "times", "xattr", "acl", "unknown_name", "no_such_path")]
                             + [(c, True) for c in ("set_damaged", "after_damage", "data_damaged", "mismatch", "list_damaged", "something_new")]):
            d = fix("check-good.json")
            d["incomplete"]["items"] = [{"code": code, "path": "/home/x", "path_hex": None, "set": 1, "text": "t"}]
            self.assertEqual(self.judge(d, 4)["next"], "damage" if damage else "ok", code)
        d = fix("check-good.json")
        d["incomplete"]["unlisted"] = 3
        out = self.judge(d, 4)
        self.assertEqual((out["next"], out["damaged_files"]), ("damage", 3))
        self.assertIn("The system may not start.", self.flat(out))

    def test_sets_are_counted_and_not_listed_file_by_file(self):
        d = fix("check-damaged.json")
        d["incomplete"]["items"] = [{"code": "set_damaged", "path": None, "path_hex": None, "set": 7, "text": "can't be read past a point"}] + [
            {"code": "after_damage", "path": "/home/ann/%d" % i, "path_hex": None, "set": 7, "text": "t"} for i in range(312)]
        out = self.judge(d, 4)
        self.assertEqual(out["damaged_files"], 312)
        self.assertIn("set 7: can't be read past a point: 312 files", self.text(out))
        self.assertLess(len(out["screen"]), 20)

    def test_a_copy_can_be_used_instead(self):
        both = self.group(scan(*TWO_PLACES))
        found = self.group(scan(*TWO_PLACES), "--backup", both["backups"][0]["key"])
        d = self.judge(fix("check-damaged.json"), 4, found=found)
        self.assertIn("Another copy of this backup is on /dev/sdc.", self.text(d))
        self.assertEqual(self.do(d, "o"), ["other", both["backups"][1]["key"]])

    def test_a_cable(self):
        bad = fix("check-damaged.json")
        error = "[  200.000001] %s, sector 5 op 0x0:(READ)"
        for line, want in ((error % "I/O error, dev sdb", "cable"), (error % "critical medium error, dev sdb", "cable"),
                           (error % "I/O error, dev loop1", "cable"), (error % "Buffer I/O error on dev sdb1", "cable"),
                           ("[   99.000001] I/O error, dev sdb, sector 5", "damage"), (error % "I/O error, dev sda", "damage"),
                           (error % "I/O error, dev sdbc", "damage"), ("[  200.0] sdb: no fault", "damage"),
                           ("I/O error, dev sdb", "cable")):
            d = self.judge(bad, 4, dmesg="first\n" + line + "\n")
            self.assertEqual(d["next"], want, line)
        d = self.judge(bad, 4, dmesg=error % "I/O error, dev sdb")
        self.assertEqual([self.do(d, k) for k in ("1", "2", "3")], [["again", ""], ["go_on", ""], ["stop", ""]])
        self.assertEqual(self.judge(bad, 4, "--go-on", dmesg=error % "I/O error, dev sdb")["next"], "damage")
        d = self.judge(bad, 4, "--go-on", there="gone")
        self.assertEqual((d["next"], self.do(d, "2"), self.do(d, "3")), ("cable", ["stop", ""], 3))
        # Without damage the log doesn't matter: every byte was read and is right.
        self.assertEqual(self.judge(fix("check-good.json"), 4, dmesg=error % "I/O error, dev sdb")["next"], "ok")

    def test_the_disk_makes_up_for_it(self):
        """It will take "doesn't fit" for good only if the picked disk is large enough and its new room goes there."""
        good = fix("check-good.json")
        fill, unused = self.choice(facts=self.f), self.choice("vda=/dev/nvme0n1,unused", facts=self.f)
        much = fill["picks"][0]["larger_by_bytes"]
        for fits in ("no", "unsure"):
            stays = {"no": "bigger", "unsure": "unsure"}[fits]
            for larger, choice, want in ((2 * GB, fill, "ok"), (much, fill, "ok"), (much + 1, fill, stays), (2 * GB, unused, stays)):
                self.assertEqual(self.judge(self.short(good, fits, larger), 7, choice=choice)["next"], want, (fits, larger))
            self.assertEqual(self.judge(self.short(good, fits, fit=None), 7, choice=fill)["next"], stays)
            self.assertEqual(self.judge(self.short(good, fits, fit="vda=other"), 7, choice=fill)["next"], stays)

    def test_the_files_dont_fit(self):
        unused = self.choice("vda=/dev/nvme0n1,unused", facts=self.f)
        d = self.judge(self.short(fix("check-good.json")), 7, choice=unused)
        self.assertIn("This needs a disk that is at least 2 GiB larger than the old one, and its new room must go to /.", self.flat(d))
        self.assertEqual((self.do(d, "1"), self.do(d, "2")), (["back", ""], ["stop", ""]))
        d = self.judge(self.short(fix("check-good.json"), "unsure"), 7, choice=unused)
        self.assertIs(d["damage"], False)
        self.assertEqual([self.do(d, k) for k in ("1", "2", "3")], [["back", ""], ["go_on", ""], ["stop", ""]])
        self.assertEqual(self.judge(self.short(fix("check-good.json"), "unsure"), 7, "--fits-asked", choice=unused)["next"], "ok")
        self.assertEqual(self.judge(self.short(fix("check-good.json"), "no"), 7, "--fits-asked", choice=unused)["next"], "bigger")
        d = self.judge(self.short(fix("check-good.json"), larger=None), 7)
        self.assertEqual((d["next"], {a["do"] for a in d["answers"]}), ("inodes", {"stop"}))
        self.assertIn("A larger disk doesn't help: BackOtter makes the file systems as they were in the old computer, and knows no "
                      "way to give / more room.", self.flat(d))
        self.assertIn("bko-mondo unpack --target", self.text(d))
        self.assertNotIn("mkfs", self.text(d))
        d = self.judge(self.short(fix("check-good.json"), "unsure", None), 7)
        self.assertIn("A larger disk doesn't change that.", self.flat(d))

    def test_too_many_files(self):
        """It will say so where a file system can't hold so many files, with both numbers, and how to make one that can."""
        d = self.judge(self.short(fix("check-good.json"), larger=None, needs_inodes=900000), 7)
        self.assertEqual(d["next"], "inodes")
        self.assertIn("too many files for it: there are 900,000, and it can hold about 861,556", self.flat(d))
        self.assertNotIn("the files take about", self.text(d))
        # Those of /boot as well (346), and a tenth more.
        self.assertIn("It needs room for so many files: mkfs.ext4 -N 990380.", self.flat(d))

    def test_each_system_folder_is_named(self):
        """It will warn when a damaged file is one that the system needs to start, and name its folder."""
        for path, folder in (("/bin/sh", "/bin"), ("/boot/vmlinuz-6.1", "/boot"), ("/etc/fstab", "/etc"), ("/lib/ld.so", "/lib"),
                             ("/lib64/ld.so", "/lib64"), ("/sbin/init", "/sbin"), ("/usr/bin/bash", "/usr"), ("/home/etc/x", None),
                             ("/etcetera", None), ("/srv/usr", None)):
            d = fix("check-good.json")
            d["incomplete"]["items"] = [{"code": "data_damaged", "path": path, "path_hex": None, "set": 1, "text": "t"}]
            flat = self.flat(self.judge(d, 4))
            if folder:
                self.assertIn("WARNING: files in %s are among them. The system may not start without them." % folder, flat, path)
            else:
                self.assertNotIn("WARNING", flat, path)

    def test_the_other_notes(self):
        """It will show the check's notes about Mondo's own records."""
        d = fix("check-good.json")
        self.assertNotIn("Also:", self.judge(d, 4)["screen"])
        d["notes"]["items"].append({"code": "records", "path": None, "path_hex": None, "set": None, "text": "the list of files has two names"})
        out = self.judge(d, 4)
        self.assertIn("  - the list of files has two names", out["screen"])
        self.assertLess(out["screen"].index("Also:"), out["screen"].index("  - the list of files has two names"))
        self.assertNotIn("split_link", self.text(out))

    def test_damage_and_lack_of_room_together(self):
        """It will show damage and lack of room together."""
        unused = self.choice("vda=/dev/nvme0n1,unused", facts=self.f)
        for fits, larger, want in (("no", GB, "bigger"), ("unsure", GB, "unsure"), ("no", None, "inodes")):
            d = self.judge(self.short(fix("check-damaged.json"), fits, larger), 7, choice=unused)
            self.assertEqual(d["next"], want)
            self.assertIn("PART OF THIS BACKUP IS DAMAGED.", self.text(d))
        d = self.judge(self.short(fix("check-damaged.json"), "unsure"), 7, "--fits-asked", choice=unused)
        self.assertEqual(d["next"], "damage")

    def test_what_isnt_understood_stops(self):
        good = fix("check-good.json")
        clean = copy.deepcopy(good)
        clean["incomplete"]["items"] = []
        clean["exit"] = 0
        self.assertEqual(self.judge(clean, 0)["next"], "ok")
        for d, code in ((good, 0), (dict(good, exit=0), 0), (clean, 4), (dict(good, exit=1), 1), (dict(good, stopped="read error"), 4),
                        (dict(good, exit=7), 7), (self.short(good, exit=4), 4), (self.short(good, "perhaps"), 7), ("", 0), ("{", 4),
                        (dict(good, room=None), 4), (dict(good, incomplete=None), 4), (dict(good, format="bko-mondo-unpack"), 4),
                        ({"format": "bko-mondo-error", "schema": 1, "exit": 3, "code": "not_a_layout", "text": "why"}, 3)):
            self.assertEqual(self.judge(d, code)["next"], "stop")
        # An older bko-mondo's document has no room: it can't be said whether the files fit.
        self.assertEqual(self.judge(fix("check-media.json"), fix("check-media.json")["exit"])["next"], "stop")


class Confirm(Base):

    def make(self, disks=None, layout=None, picks=("vda=/dev/nvme0n1,vda=fill",), check=None, facts=None, ids=None, plan=None, more=(),
             found=None, options=()):
        f, layout = facts or self.facts(disks), layout or OLD
        c = self.word(*self.pick(*picks, facts=f, layout=layout), *options)
        i = ids or self.word("ids", self.put(layout), "--facts", self.put(f), "--choice", self.put(c), "--found", self.put(self.group()))
        plan = plan or self.plan(c, f)
        return ["confirm", "--plan", self.put(plan), "--exit", plan["exit"], "--choice", self.put(c), "--facts", self.put(f),
                *(x for d in found or [self.group()] for x in ("--found", self.put(d))), "--checked", self.put(layout), "--check", self.put(check or fix("check-good.json")), "--ids", self.put(i),
                "--stick", "/dev/sdd", *more]

    def test_the_page(self):
        disks = world()
        disks[1]["children"] = [part("/dev/nvme0n1p1", 512 << 20, "vfat", None, "n1"), part("/dev/nvme0n1p2", 931 * GB, "ext4", "data", OLD_ID)]
        f = self.facts(disks, "", "--systems", self.put("/dev/nvme0n1p2\tDebian GNU/Linux 13 (trixie)\n"))
        check = dict(fix("check-good.json"), generated=time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime(time.time() - 200)))
        d = self.word(*self.make(facts=f, check=check))
        self.assertEqual((d["next"], d["hash"], d["targets"]), ("ask", HASH, ["/dev/nvme0n1"]))
        self.assertIn("""THIS DISK WILL BE ERASED

  /dev/nvme0n1
     model      KINGSTON NV2
     serial     50026B
     size       931.5G
     connected  NVMe
     on it now:
       nvme0n1p1  512M  vfat
       nvme0n1p2  931G  ext4 "data"   holds Debian GNU/Linux 13 (trixie)

  This looks like the old computer's own disk.  The backup was made""", self.text(d))
        for line in ("  vda (16 GiB) -> /dev/nvme0n1, the new room goes to /", "  The backup was read 3 minutes ago: no damage was found.",
                     "  /dev/sdb (the backup)", "  /dev/sdd (the stick)", "  /dev/sda (Samsung SSD 870, 465.8G, serial S5Y1)",
                     "Everything on /dev/nvme0n1 will be erased.  This can't be undone.",
                     "b: choose another disk   q: stop   Type ERASE to go on:"):
            self.assertIn(line, d["screen"])
        self.assertEqual((self.do(d, "ERASE"), self.do(d, "b"), self.do(d, "q")), (["erase", ""], ["back", ""], ["stop", ""]))
        for typed in ("erase", "Erase", "ERASE ", "", "y", "accept", "damaged"):
            self.assertEqual(self.do(d, typed), 3, typed)
        self.assertEqual([x["name"] for x in d["shown"]], ["/dev/nvme0n1", "/dev/sdb"])
        self.assertNotIn('"system"', json.dumps(d["shown"]))

    def test_what_wasnt_searched(self):
        """It will name on the ERASE screen what on the disk couldn't be searched for a Mondo backup."""
        disks = world()
        disks[1]["children"] = [part("/dev/nvme0n1p1", GB, "ext4", None, "n1")]
        nvme = {"name": "/dev/nvme0n1", "type": "disk", "model": "KINGSTON NV2", "serial": "50026B", "size_bytes": 1000204886016, "tran": "nvme"}
        s = scan(*three())
        s["disks"].append(nvme)
        s["looked_at"].append(dict(s["looked_at"][1], device="/dev/nvme0n1p1", disks=["/dev/nvme0n1"]))
        f = self.facts(disks)
        for size_bytes, seen in ((5, True), (0, False), (None, True)):
            s["bad_isos"] = [{"device": "/dev/nvme0n1p1", "path": "/old/m-1.iso", "why": "wrong fs type", "size_bytes": size_bytes}]
            page = self.word(*self.make(facts=f, found=[self.group(s)]))
            said = "It can hold a Mondo backup that wasn't seen: /old/m-1.iso on nvme0n1p1 (it can't be opened)."
            self.assertEqual(said in self.flat(page), seen)
            self.assertEqual(said in self.flat(self.word(*self.pick(facts=f, found=[self.group(s)]))), seen)
        s["bad_isos"], s["limits"] = [], [{"device": "/dev/nvme0n1p1", "what": "iso_files", "max": 200}]
        self.assertIn("wasn't seen: nvme0n1p1 (only its first 200 ISO files were looked into).",
                      self.flat(self.word(*self.make(facts=f, found=[self.group(s)]))))
        # What is so with nearly every system disk has a sentence of its own.
        s["limits"] = [{"device": "/dev/nvme0n1p1", "what": "folders", "max": 4}]
        deep = "It was searched for a Mondo backup only up to 4 folders down."
        for page in self.make(facts=f, found=[self.group(s)]), self.pick(facts=f, found=[self.group(s)]):
            flat = self.flat(self.word(*page))
            self.assertIn(deep, flat)
            self.assertNotIn("wasn't seen: nvme0n1p1", flat)
        s["bad_isos"] = [{"device": "/dev/nvme0n1p1", "path": "/m.iso", "why": "x", "size_bytes": 5}]
        self.assertIn("wasn't seen: /m.iso on nvme0n1p1 (it can't be opened). " + deep, self.flat(self.word(*self.make(facts=f, found=[self.group(s)]))))
        s["bad_isos"], s["limits"] = [], []
        for n in range(1, 7):
            s["not_looked_at"].append({"device": "/dev/nvme0n1p%d" % (n + 1), "fstype": "x", "label": None, "size_bytes": 1,
                                       "disks": ["/dev/nvme0n1"], "code": "partial", "why": "why %d" % n})
        flat = self.flat(self.word(*self.make(facts=f, found=[self.group(s)])))
        self.assertIn("wasn't seen: nvme0n1p2 (why 1); nvme0n1p3 (why 2); nvme0n1p4 (why 3); nvme0n1p5 (why 4); and 2 more.", flat)
        # The last search that saw this disk counts, and one that saw another disk of that name doesn't.
        clear = copy.deepcopy(s)
        clear["not_looked_at"] = []
        self.assertNotIn("Mondo backup that wasn't seen", self.flat(self.word(*self.make(facts=f, found=[self.group(s), self.group(clear)]))))
        clear["disks"][-1] = dict(nvme, serial="another")
        self.assertIn("wasn't seen", self.flat(self.word(*self.make(facts=f, found=[self.group(s), self.group(clear)]))))
        self.assertIn("It wasn't searched for a Mondo backup.", self.flat(self.word(*self.make(facts=f, found=[self.group(clear)]))))
        self.assertNotIn("searched", self.flat(self.word(*self.make())), "nothing is on it")

    def test_a_held_disk_or_the_stick_is_never_a_target(self):
        """It won't ask about a disk that holds the backup, that any search found a Mondo medium on, or that is the stick."""
        good = self.make()
        self.assertEqual(self.word(*good)["next"], "ask")
        nvme = {"name": "/dev/nvme0n1", "type": "disk", "model": "KINGSTON NV2", "serial": "50026B", "size_bytes": 1000204886016, "tran": "nvme"}

        def held_on(node, **more):
            m = three() + [medium(3, 2, False, device=node + "p1", disks=[node], serial="another")]
            s = scan(*m)
            s["disks"].append(dict(nvme, name=node, **more))
            return self.group(s)
        first = [held_on("/dev/nvme0n1"), self.group()]
        renamed = [held_on("/dev/nvme7n1"), self.group()]
        only = scan(*three(device="/dev/nvme0n1p1", disks=["/dev/nvme0n1"]))
        only["disks"].append(nvme)
        for argv in (self.make(found=first), self.make(found=renamed), self.make(found=[self.group(), self.group(only)]),
                     good[:good.index("--stick")] + ["--stick", "/dev/nvme0n1"]):
            self.assertIn("holds a backup, or is the BackOtter stick", self.fails(1, *argv))

    def test_the_plans_warnings(self):
        """It will show the WARNING notes of bko-holt's plan before the erase."""
        f = self.facts()
        p = self.plan(self.choice(facts=f), f)
        self.assertNotIn("bko-holt, which makes the disk", self.text(self.word(*self.make(facts=f, plan=p))))
        p["notes"] += [{"code": "x", "text": "vda: WARNING: vda's MBR holds a boot manager, which isn't written back"},
                       {"code": "y", "text": "only to be known"}]
        d = self.word(*self.make(facts=f, plan=p))
        self.assertIn("bko-holt, which makes the disk, warns of this:", d["screen"])
        self.assertIn("- vda: WARNING: vda's MBR holds a boot manager, which isn't written back", self.flat(d))
        self.assertNotIn("only to be known", self.text(d))
        self.assertLess(self.text(d).index("WARNING"), self.text(d).index("Type ERASE"))

    def test_a_second_try_says_that_more_isnt_erased(self):
        """In a second try it won't say that nothing was erased."""
        for more, want in (((), "Nothing was erased. "), (("--erased", "yes"), "Nothing more was erased. ")):
            d = self.word(*self.make(more=more))
            self.assertTrue(d["again"].startswith(want), d["again"])
            shown = self.put(d)
            f = self.facts()
            f["disks"][1]["serial"] = "other"
            self.assertIn(want.strip(), self.flat(self.word("same-disks", "--shown", shown, "--facts", self.put(f), *more)))
            self.assertIn(want.strip(), self.flat(self.still(f, *more)))

    def still(self, f, *more, before=None, stick="/dev/sdd", found=None):
        before = before or self.facts()
        c = self.choice(facts=before)
        return self.word("still-chosen", "--checked", self.put(OLD), "--choice", self.put(c), "--before", self.put(before), "--facts",
                         self.put(f), *(x for d in found or [self.group()] for x in ("--found", self.put(d))), "--stick", stick, *more)

    def test_still_chosen(self):
        """It will notice when the chosen disk was changed for another one, also without a serial number or a link."""
        disks = world()
        disks[1].update(serial=None)
        disks[1]["children"] = [part("/dev/nvme0n1p1", GB, "ext4", "data", "n1", at=["/x"], children=[
            part("/dev/mapper/vg-lv", GB, "ext4", None, "lv", kind="lvm")])]
        before = self.facts(disks)
        self.assertEqual(self.still(before, before=before)["next"], "same")

        def other(**over):
            now = copy.deepcopy(before)
            now["disks"][1].update(over)
            return now
        for field, value in (("model", "KINGSTON NV3"), ("serial", "1"), ("lsblk_serial", "1"), ("wwid", "w"), ("by_id", "/dev/disk/by-id/x"),
                             ("size_bytes", 1000204886017), ("sector", 4096), ("table", {"type": "gpt", "id": "z"}), ("contents", [])):
            d = self.still(other(**{field: value}), before=before)
            self.assertEqual((d["next"], len(d["changed"])), ("changed", 1), field)
        for k, v, want in (("uuid", "n2", "changed"), ("fstype", "xfs", "changed"), ("label", "x", "changed"), ("size_bytes", 5, "changed"),
                           ("mounted", False, "same"), ("system", "Debian", "same")):
            now = other()
            now["disks"][1]["contents"][0][k] = v
            self.assertEqual(self.still(now, before=before)["next"], want, k)
        # The volumes of an earlier run, which was closed since.
        now = other()
        del now["disks"][1]["contents"][1]
        self.assertEqual(self.still(now, before=before)["next"], "same")
        # After the erase its contents are others.
        for over, want in ((dict(table=None, contents=[], by_id=None), "same"), (dict(model="other"), "changed")):
            self.assertEqual(self.still(other(**over), "--after-erase", before=before)["next"], want)
        gone = other()
        del gone["disks"][1]
        d = self.still(gone, before=before)
        self.assertIn("isn't there any more", self.flat(d))
        # Whose fault it is: a disk that is gone or takes no writes is failing.
        self.assertEqual([x["cause"] for x in (d, self.still(before, before=before), self.still(other(model="other"), before=before),
                                               self.still(other(read_only=True), before=before))], ["target", None, "other", "target"])

    def test_still_chosen_looks_at_the_rules_again(self):
        """It won't go on with a disk that couldn't be chosen now."""
        f = self.facts()
        self.assertIn("the BackOtter stick", self.flat(self.still(f, stick="/dev/nvme0n1")))
        twin = copy.deepcopy(f)
        twin["disks"].append(dict(f["disks"][1], name="/dev/nvme1n1"))
        self.assertIn("it can't be told from /dev/nvme1n1", self.flat(self.still(twin)))
        self.assertEqual(self.still(dict(f, disks=[dict(x, read_only=x["name"] == "/dev/nvme0n1" or x["read_only"]) for x in f["disks"]]))["next"],
                         "changed")

    def test_a_group_that_pvs_couldnt_name(self):
        """It will say that data on other disks may be lost too, where it couldn't be read which disks an LVM group is on."""
        disks = world()
        disks[1]["children"] = [part("/dev/nvme0n1p1", GB, "LVM2_member", None, "pv1")]
        disks.append(disk("sdg", "M", "g", 32 * GB, "sata", part("/dev/sdg1", GB, "LVM2_member", None, "pv2")))
        known = "  /dev/nvme0n1p1\tdata\tid-1\n  /dev/sdg1\tdata\tid-1\n"
        lost = "Part of an LVM group that couldn't be read."
        for pvs, shared, unknown in (((known, True), True, False), ((known, False), True, False), (("", False), False, True), (("", True), False, False),
                                     (("  /dev/nvme0n1p1\t\t\n", False), False, True)):
            flat = self.flat(self.word(*self.make(facts=self.facts(disks, pvs))))
            self.assertEqual(("Part of a group with /dev/sdg." in flat, lost in flat), (shared, unknown), pvs)

    def test_a_group_and_what_cant_be_read(self):
        disks = world()
        disks[1]["children"] = [part("/dev/nvme0n1p1", GB, "btrfs", "pool", "bt")]
        disks.append(disk("sdg", "M", "g", 32 * GB, "sata", part("/dev/sdg1", GB, "btrfs", "pool", "bt")))
        f = self.facts(disks)
        p = self.plan(self.choice(facts=f), f)
        p["disks"][0]["target"]["unread"] = ["the last MiB"]
        flat = self.flat(self.word(*self.make(facts=f, plan=p)))
        self.assertIn("Part of a group with /dev/sdg. What the group holds is lost on both.", flat)
        self.assertIn("Couldn't be read everywhere: there may be more on it than is shown.", flat)

    def test_two_disks(self):
        lay = Disks.two(self)
        d = self.word(*self.make(layout=lay, picks=("vda=/dev/sda,vda=fill", "vdb=/dev/nvme0n1")))
        self.assertEqual(d["screen"][0], "THESE 2 DISKS WILL BE ERASED")
        self.assertIn("No Mondo backup of a computer with several disks has been restored by us yet.", self.flat(d))
        self.assertIn("Everything on /dev/sda and /dev/nvme0n1 will be erased.", self.flat(d))

    def test_the_damage_is_named_again(self):
        flat = self.flat(self.word(*self.make(check=fix("check-damaged.json"))))
        self.assertIn('part of it is damaged, 1 file (you typed "damaged").', flat)

    def test_unsure_is_no_damage(self):
        for then, damage, words in (("unsure", False, "no damage was found."), ("ok", False, "no damage was found."),
                                    ("damage", True, 'part of it is damaged (you typed "damaged").')):
            check = {"format": "bko-mondo-guide", "schema": 1, "word": "check", "next": then, "damage": damage, "damaged_files": 0}
            self.assertIn("The backup was read: " + words, self.flat(self.word(*self.make(check=check))))

    def test_no_question_without_a_good_plan_a_check_and_the_ids(self):
        f = self.facts()
        c = self.choice(facts=f)
        d = self.word(*self.make(facts=f, plan=self.plan(c, f, [{"code": "in_use", "text": "x"}])))
        self.assertEqual((d["next"], d["answers"], d["hash"]), ("stop", [], None))
        guide = {"format": "bko-mondo-guide", "schema": 1}
        self.fails(1, *self.make(ids=dict(guide, word="ids", next="other_disk", same=[])))
        for check in (dict(guide, word="check", next="stop", damaged_files=0), dict(guide, word="check", next="bigger", damaged_files=0, damage=False),
                      dict(guide, word="check", next="unsure", damaged_files=1, damage=True),
                      dict(guide, word="check", next="ok", damaged_files=1, damage=True),
                      dict(guide, word="check", next="cable", damaged_files=1, damage=True),
                      dict(fix("check-good.json"), exit=1), OLD, {"a": 1}):
            self.fails(1, *self.make(check=check))

    def test_the_restored_disk_of_this_run(self):
        disks = world()
        disks[1]["children"] = [part("/dev/nvme0n1p1", GB, "ext4", None, OLD_ID)]
        self.assertIn("or an earlier restore of this backup", self.flat(self.word(*self.make(disks, more=("--restored", "/dev/nvme0n1")))))

    def test_same_disks(self):
        """It will say `changed` if any field of a target or held disk differs."""
        f = self.facts(None, "", "--systems", self.put("/dev/sda2\tUbuntu\n"))
        shown = self.put(self.word(*self.make(facts=f)))

        def again(f):
            return self.word("same-disks", "--shown", shown, "--facts", self.put(f))
        self.assertEqual(again(f)["next"], "same")
        plain = self.facts()
        self.assertEqual(again(plain)["next"], "same")
        by = {d["name"]: i for i, d in enumerate(plain["disks"])}
        for disk_name in ("/dev/nvme0n1", "/dev/sdb"):
            for field in plain["disks"][by[disk_name]]:
                bad = copy.deepcopy(plain)
                x = bad["disks"][by[disk_name]]
                v = x[field]
                x[field] = not v if isinstance(v, bool) else v + 1 if isinstance(v, int) else {"type": "dos", "id": "x"} if isinstance(v, dict) \
                    else v + [{"device": "/dev/x", "size_bytes": 1, "also_on": []}] if isinstance(v, list) else "other"
                d = again(bad)
                self.assertEqual(d["next"], "changed", (disk_name, field))
                self.assertTrue(d["changed"])
        for field in plain["disks"][by["/dev/sdb"]]["contents"][0]:
            if field == "system":
                continue
            bad = copy.deepcopy(plain)
            x = bad["disks"][by["/dev/sdb"]]["contents"][0]
            x[field] = ["/dev/x"] if field == "also_on" else 7 if field == "size_bytes" else "other"
            self.assertEqual(again(bad)["next"], "changed", field)
        gone = copy.deepcopy(plain)
        del gone["disks"][by["/dev/sdb"]]
        self.assertEqual(again(gone)["next"], "changed")
        twin = copy.deepcopy(plain)
        twin["disks"].append(dict(plain["disks"][by["/dev/nvme0n1"]], name="/dev/nvme1n1"))
        self.assertEqual(again(twin)["next"], "changed")
        # Another disk that is neither: no matter.
        other = copy.deepcopy(plain)
        other["disks"][by["/dev/sde"]]["contents"] = []
        self.assertEqual(again(other)["next"], "same")
        self.fails(1, "same-disks", "--shown", self.put({"format": "bko-mondo-guide", "schema": 1, "word": "confirm", "next": "stop",
                                                         "targets": [], "shown": []}), "--facts", self.put(plain))


class Events(Base):

    def real(self, which):
        lines = (SCENARIOS / which / "events").read_text().splitlines()
        return [json.loads(x) for x in lines if x.startswith("{")]

    def judge(self, events, code, *stages):
        text = events if isinstance(events, str) else "".join(json.dumps(e) + "\n" for e in events)
        argv = [x for s in stages for x in ("--stage", s)]
        return self.word("events", self.put(text), "--exit", code, *argv)

    def test_real_ones(self):
        for which, stage in (("app-rec-start-again/31-partition", "partition"), ("app-rec-wiped/33-close", "close"),
                             ("app-rec-wiped/35-boot", "boot")):
            e = self.real(which)
            code = e[-1]["exit"]
            d = self.judge(e, code, stage)
            self.assertEqual((d["next"], d["began"]), ("ok", [stage]), which)
            self.assertEqual(self.judge(e, 1, stage)["next"], "failed")
            self.assertEqual(self.judge(e[:-1], 0, stage)["next"], "failed")
            self.assertEqual(self.judge(e, 0, stage, "mount")["next"], "failed")
            cut = "".join(json.dumps(x) + "\n" for x in e)[:-20]
            self.assertEqual(self.judge(cut, 0, stage)["next"], "failed")

    def test_a_stream_that_isnt_whole(self):
        """It ended with 0, and all that was asked for is done; but its end, or a step that began, is missing."""
        e = self.real("app-rec-start-again/31-partition")
        end = e.pop()
        self.assertEqual((end["event"], end["exit"], self.judge(e + [end], 0, "partition")["next"]), ("end", 0, "ok"))
        self.assertEqual(self.judge(e, 0, "partition")["next"], "failed")
        self.assertEqual(self.judge(e + [{"event": "cmd_done", "exit": 0}], 0, "partition")["next"], "failed")
        d = self.judge(e + [{"event": "stage", "stage": "format", "commands": 1}, end], 0, "partition")
        self.assertEqual((d["next"], d["step"]), ("failed", "format"))

    def test_a_command_without_a_stage_is_something_begun(self):
        start, end = self.real("app-rec-start-again/31-partition")[0], {"event": "end", "exit": 1, "stopped": False}
        self.assertEqual(self.judge([start, end], 1, "partition")["next"], "untouched")
        for event in ("cmd", "cmd_done", "progress", "stage_done"):
            self.assertEqual(self.judge([start, {"event": event}, end], 1, "partition")["next"], "failed", event)

    def test_nothing_was_begun(self):
        start, end = self.real("app-rec-start-again/31-partition")[0], {"event": "end", "exit": 4, "stopped": False}
        problems = {"event": "problems", "exit": 4, "problems": [{"code": "plan_changed", "text": "the plan has changed"}]}
        d = self.judge([start, problems, end], 4, "partition")
        self.assertEqual((d["next"], d["code"], d["reason"], d["began"]), ("untouched", "plan_changed", "the plan has changed", []))
        error = {"format": "bko-holt-error", "schema": 1, "exit": 4, "code": "in_use", "text": "in use"}
        self.assertEqual(self.judge(json.dumps(error, indent=1), 4, "partition")["next"], "untouched")
        # What was lost can't show that nothing was begun.
        for events, code in (("", 1), ("", 0), ([start], 1), ([start, end], 1), ([end], 4), ([start, "x", end], 4), (error, 1),
                             (json.dumps(error), 0), ([dict(start, format="other"), end], 4)):
            self.assertEqual(self.judge(events if not isinstance(events, dict) else json.dumps(events), code, "partition")["next"], "failed")

    def test_the_warnings_of_a_step(self):
        """It will give what bko-holt warned of, in a step that ended well too."""
        e = self.real("app-rec-wiped/35-boot")
        warn = [{"event": "warning", "stage": "boot", "n": 3, "source": "cmd", "text": t} for t in ("a\nb", "c", "c", "")]
        d = self.judge(e[:-2] + warn + e[-2:], e[-1]["exit"], "boot")
        self.assertEqual((d["next"], d["warnings"]), ("ok", ["a b", "c"]))
        self.assertEqual(self.judge(e, e[-1]["exit"], "boot")["warnings"], [])

    def test_the_start_entry_failed(self):
        e = self.real("app-rec-wiped/35-boot")
        for code, program, stage, want in (("efi_vars", "efibootmgr", "boot", True), ("efi_vars", None, "boot", True),
                                           ("cmd_failed", "efibootmgr", "boot", True), ("cmd_failed", "grub-install", "boot", False),
                                           ("efi_vars", None, "close", False), ("cmd_failed", None, "boot", False)):
            bad = e[:9] + [{"event": "failed", "stage": stage, "code": code, "program": program, "text": "x"},
                           {"event": "end", "exit": 1, "stopped": False}]
            self.assertIs(self.judge(bad, 1, "boot")["entry_failed"], want, (code, program, stage))

    def test_a_step_that_failed(self):
        e = self.real("app-rec-wiped/35-boot")
        bad = e[:9] + [{"event": "failed", "stage": "boot", "code": "command_failed", "text": "grub-install failed"},
                       {"event": "end", "exit": 6, "stopped": False}]
        d = self.judge(bad, 6, "boot")
        self.assertEqual((d["next"], d["step"], d["reason"], d["code"]), ("failed", "boot", "grub-install failed", "command_failed"))
        d = self.judge(e[:9], 137, "boot")
        self.assertEqual((d["next"], d["step"], d["reason"]), ("failed", "boot", "bko-holt ended without saying why"))

    def test_skipped(self):
        start, end = self.real("app-rec-wiped/35-boot")[0], {"event": "end", "exit": 0, "stopped": False}
        for state, stage, want in (("done", "close", "ok"), ("nothing", "close", "ok"), ("other", "close", "failed"),
                                   (None, "close", "failed"), ("done", "partition", "failed")):
            d = self.judge([start, {"event": "skip", "stage": stage, "state": state}, end], 0, stage)
            self.assertEqual(d["next"] == "ok", want == "ok", (state, stage))


class TheEnd(Base):

    def setUp(self):
        super().setUp()
        self.f, self.found = self.facts(), self.group()
        self.c = self.choice(facts=self.f)

    def copied(self, d, code, check="check-good.json", there="yes", dmesg="", more=()):
        t = {"format": "bko-mondo-guide", "schema": 1, "word": "there", "next": there}
        return self.word("copied", self.put(d), "--exit", code, "--check", self.put(fix(check) if isinstance(check, str) else check),
                         "--choice", self.put(self.c), "--found", self.put(self.found), "--there", self.put(t), "--dmesg", self.put(dmesg),
                         "--since", "5", *more)

    def test_new_damage_that_looks_like_the_old(self):
        """It will take new damage for a backup that can't be read, also where the check found the same kind at the same place."""
        def lost(n, *paths):
            d = fix(n)
            d["incomplete"]["items"] = [{"code": "set_damaged", "path": None, "path_hex": None, "set": 7, "text": "t"}] + [
                {"code": "after_damage", "path": p, "path_hex": None, "set": 7, "text": "t"} for p in paths]
            return d
        check = lost("check-damaged.json", "/a", None)
        error = "[   10.0] I/O error, dev sdb, sector 1"
        for paths, there, dmesg, more, want in (
                (("/a", None), "yes", "", (), "not_all"), (("/a", None, None), "yes", "", (), "unread"), (("/a", "/b"), "yes", "", (), "unread"),
                (("/a",), "yes", "", (), "not_all"), (("/a", None), "gone", "", (), "unread"), (("/a", None), "yes", error, (), "unread"),
                (("/a", None), "yes", error, ("--go-on",), "not_all"), (("/a", None), "gone", error, ("--go-on",), "unread")):
            d = self.copied(lost("unpack-damaged.json", *paths), 4, check, there, dmesg, more)
            self.assertEqual(d["next"], want, (paths, there, dmesg, more))
        # Without any damage each byte was read and is right.
        good = fix("unpack-damaged.json")
        good["incomplete"]["items"] = []
        good["exit"] = 0
        self.assertEqual(self.copied(good, 0, there="gone", dmesg=error)["next"], "ok")

    def test_a_backup_that_cant_be_opened_any_more(self):
        """It will give the advice about the cable where the backup can't be opened after the erase."""
        def error(code):
            return {"format": "bko-mondo-error", "schema": 1, "exit": 3, "code": code, "text": "why"}
        line = "[   10.0] I/O error, dev sdb, sector 1"
        for code in g.MEDIA_CODES:
            d = self.copied(error(code), 3)
            self.assertEqual((d["next"], d["cause"], d["reason"]), ("failed", "backup", "the backup (on /dev/sdb) can't be read any more: why"))
        for out, code, there, dmesg, cause in ((error("other"), 3, "yes", "", "other"), (error("other"), 3, "gone", "", "backup"),
                                               ("", 137, "yes", line, "backup"), ("", 137, "yes", "", "other"),
                                               (error("no_room"), 3, "gone", "", "full"),
                                               (dict(fix("unpack-damaged.json"), exit=1, stopped="/mnt/x: Input/output error"), 1, "gone", "", "target")):
            self.assertEqual(self.copied(out, code, there=there, dmesg=dmesg)["cause"], cause, (code, there, dmesg))

    def test_the_end_tells_of_warnings(self):
        """It will show on the last screen what the boot step warned of."""
        ok = {"format": "bko-mondo-guide", "schema": 1, "word": "copied", "next": "ok", "losses": [], "list": None}
        self.assertNotIn("warning", self.text(self.finished(ok)))
        p = self.put("one of them\n" + "x" * 300 + "\n")
        d = self.finished(ok, "--warnings", p)
        self.assertEqual(d["result"], "RESTORED")
        self.assertIn("The step that makes the system start gave 2 warnings:\n  - one of them\n", self.text(d))
        self.assertIn("They are in " + p, self.flat(d).replace(" ", "").replace("Theyarein", "They are in "))
        # The file's name follows on this line or on the next, however long it is here.
        for p in "w", "x" * 100:
            (self.t / p).write_text("a\nb\nc\nd\ne\n")
            d = self.finished(ok, "--warnings", str(self.t / p))
            self.assertRegex(self.text(d), r"\n  - c\n  \.\.\. and 2 more:\s")
            self.assertNotIn("- d", self.text(d))

    def test_the_end_without_a_start_entry(self):
        ok = {"format": "bko-mondo-guide", "schema": 1, "word": "copied", "next": "ok", "losses": [], "list": None}
        words = "No start entry was made in this computer's firmware."
        self.assertNotIn(words, self.flat(self.finished(ok)))
        self.assertIn(words, self.flat(self.finished(ok, "--no-entry")))
        self.c = self.word(*self.pick("vda=/dev/nvme0n1,vda=fill", facts=self.f), "--no-entry")
        self.assertIn(words, self.flat(self.finished(ok)))

    def test_the_real_copy_of_a_damaged_backup(self):
        """`check` and `unpack` name the same damage in the same way, but for the text."""
        a, b = ([i for i in fix(n)["incomplete"]["items"] if i["code"] == "data_damaged"][0] for n in ("check-damaged.json", "unpack-damaged.json"))
        self.assertNotEqual(a["text"], b["text"])
        d = self.copied(fix("unpack-damaged.json"), 4, "check-damaged.json")
        self.assertEqual((d["next"], d["cause"]), ("not_all", None))
        self.assertIn('  1 file is damaged or lost (you typed "damaged")', d["losses"])
        self.assertIn("  2 files weren't saved when the backup was made", d["losses"])
        # The same copy after a check without damage: the backup couldn't be read this time.
        d = self.copied(fix("unpack-damaged.json"), 4, "check-good.json")
        self.assertEqual((d["next"], d["cause"], d["reason"]), ("unread", "backup", "the disk with the backup (/dev/sdb) couldn't be read any more"))

    def test_a_list_that_isnt_whole(self):
        def cut(n):
            d = fix(n)
            d["incomplete"]["unlisted"] = 5
            return d
        bad, check = cut("unpack-damaged.json"), cut("check-damaged.json")
        error = "[   10.0] I/O error, dev sdb, sector 1"
        self.assertEqual(self.copied(bad, 4, check)["next"], "not_all")
        self.assertEqual(self.copied(bad, 4, check, there="gone")["next"], "unread")
        self.assertEqual(self.copied(bad, 4, check, dmesg=error)["next"], "unread")
        self.assertEqual(self.copied(bad, 4, "check-damaged.json")["next"], "unread")

    def test_how_a_copy_ends(self):
        good = fix("unpack-damaged.json")
        good["incomplete"]["items"] = []
        good["exit"] = 0
        self.assertEqual(self.copied(good, 0)["next"], "ok")
        error = {"format": "bko-mondo-error", "schema": 1, "exit": 3, "code": "target", "text": "it isn't empty"}
        for d, code, cause in ((dict(good, exit=1, stopped="/mnt/x: No space left on device (os error 28)"), 1, "full"),
                               (dict(good, exit=1, stopped="/mnt/x: Input/output error (os error 5)"), 1, "target"),
                               (error, 3, "other"), (dict(error, code="no_room"), 3, "full"), (dict(error, exit=2), 2, "other"),
                               ("", 137, "other"), ("{", 0, "other"), (good, 4, "other"), (dict(good, exit=4), 4, "other")):
            out = self.copied(d, code)
            self.assertEqual((out["next"], out["cause"]), ("failed", cause))
            self.assertTrue(out["reason"])

    def finished(self, v, *more, layout=None, booted="bios", ram="yes"):
        return self.word("finished", "--checked", self.put(layout or OLD), "--choice", self.put(self.c), "--facts", self.put(self.f), "--found",
                         self.put(self.found), "--copied", self.put(v), "--booted", booted, "--ram", ram, "--run", "/run/w", *more)

    def test_finished(self):
        ok = {"format": "bko-mondo-guide", "schema": 1, "word": "copied", "next": "ok", "losses": [], "list": None}
        d = self.finished(ok)
        self.assertEqual(d["result"], "RESTORED")
        self.assertEqual(self.text(d), """RESTORED: alder, onto /dev/nvme0n1.

1. Take the BackOtter stick out.
2. Unplug the backup's disk, and the old computer's disk if it is connected.
3. Press Enter to start the restored system.

If it doesn't start (take a photo of this screen):
  - In the firmware's start menu, choose KINGSTON NV2.
  - In the firmware's settings, choose "Legacy" or "CSM" start: the old
    computer started with BIOS.
  - Start BackOtter again.  Your backup is unchanged, and you can restore
    again.
  - To ask for help, you need the logs of this run.  They are gone when the
    computer restarts.  Press l to save them now.

Enter: start it   l: save the logs   p: power off   m: menu""")
        self.assertEqual([self.do(d, k) for k in ("", "l", "p", "m", "q")], [["start", ""], ["logs", ""], ["poweroff", ""], ["menu", ""], 3])
        self.assertIn("Leave the BackOtter stick in until the screen goes dark", self.flat(self.finished(ok, ram="no")))
        self.assertIn("This computer was started with UEFI just now", self.flat(self.finished(ok, booted="uefi")))
        v = self.copied(fix("unpack-damaged.json"), 4, "check-damaged.json")
        d = self.finished(v)
        self.assertEqual(d["result"], "PARTLY")
        self.assertTrue(d["screen"][0].startswith("RESTORED, BUT NOT EVERYTHING: alder"))
        for line in v["losses"]:
            self.assertIn(line, d["screen"])
        bad = dict(ok, next="failed")
        self.fails(1, "finished", "--checked", self.put(OLD), "--choice", self.put(self.c), "--facts", self.put(self.f), "--found",
                   self.put(self.found), "--copied", self.put(bad), "--booted", "bios", "--ram", "yes", "--run", "/run/w")

    def failure(self, cause, *more, erased="yes"):
        return self.word("failure", "--cause", cause, "--step", "copy the files", "--reason", "the reason", "--choice", self.put(self.c),
                         "--found", self.put(self.found), "--erased", erased, *more)

    def test_failure(self):
        advice = {"backup": "Try another cable", "target": "This disk seems to be failing", "full": "Use a larger disk", "step": "Run it again",
                  "other": "Save the logs, and ask for help with them."}
        for cause, words in advice.items():
            d = self.failure(cause, "--copy-ended")
            self.assertIn(words, self.flat(d))
            self.assertIn("It stopped at: copy the files\nWhy: the reason\n", self.text(d))
            self.assertIn("/dev/nvme0n1 was erased and won't start as it is. Your backup wasn't changed.", self.flat(d))
            self.assertEqual((self.do(d, ""), self.do(d, "g")), (["again", ""], ["go_on", ""] if cause == "backup" else 3))
            self.assertEqual([self.do(d, k) for k in ("l", "m", "p", "q")], [["logs", ""], ["menu", ""], ["poweroff", ""], 3])
        self.assertEqual(self.do(self.failure("backup"), "g"), 3)
        self.assertIn("/dev/nvme0n1 may have been erased.", self.flat(self.failure("other", erased="maybe")))
        # The disk there now can be another one: nothing says that it was erased.
        for erased, words in (("yes", "The disk was erased and won't start as it is."), ("maybe", "The disk may have been erased.")):
            d = self.flat(self.failure("target", "--in-doubt", erased=erased))
            self.assertIn(words + " Your backup wasn't changed.", d)
            self.assertIn("If you run it again, it searches the disks for backups first, in case /dev/nvme0n1 is another disk now.", d)
            self.assertIn(advice["target"], d)
            self.assertNotRegex(d, "nvme0n1 (was|may have been) erased")
        d = self.failure("target", "--count", 2)
        self.assertEqual((self.do(d, ""), self.do(d, "r")), (3, ["again", ""]))
        self.assertIn("This has happened 2 times now", self.flat(d))

    def test_cannot(self):
        reason = fix("refused-partial.json")["text"]
        media = three()
        media[1]["mounted_at"] = "/run/bko-store/mondo/fs/sdb1/ann's $(discs) " + "x" * 90
        media[2]["mounted_at"] = "/run/bko-store/mondo/fs/sdb1/caf\u00e9 \udcff"
        found = self.group(scan(*media))
        d = self.word("cannot", "--reason", reason, "--found", self.put(found))
        text = self.text(d)
        self.assertIn("BackOtter can't make this computer again.", text)
        self.assertIn("a kernel in /boot with its modules", self.flat(d))
        self.assertEqual(text.count("bko-mondo unpack"), 1)
        self.assertEqual(self.do(d, ""), ["stop", ""])
        self.assertFalse(re.search("[^\x20-\x7e\n]", text))
        # The shell reads the command as it is meant.
        if stacks.BASH:
            command = text[text.index("  bko-mondo unpack"):text.index("\n\nsdX1 is")]
            r = subprocess.run([stacks.BASH, "-c", "bko-mondo() { printf '%s\\0' \"$@\"; }\n" + command], capture_output=True)
            want = ["unpack", "--target", "/mnt/bko-target"]
            for m in media:
                want += ["--media", m["mounted_at"]]
            self.assertEqual(r.stdout.split(b"\0")[:-1], [os.fsencode(w) for w in want], command)

    def test_places(self):
        argv = ["places", "--facts", self.put(self.f), "--found", self.put(self.found), "--choice", self.put(self.c)]
        d = self.word(*argv, "--stick", "/dev/sdd")
        self.assertEqual((d["next"], d["places"]), ("ask", ["/dev/sdd3", "/dev/sdc1", "/dev/sde1"]))
        self.assertEqual([self.do(d, k) for k in ("1", "3", "4", "5")], [["save", "/dev/sdd3"], ["save", "/dev/sde1"], ["stop", ""], 3])
        # The search saw sdc.  Someone connected sde after it.
        flat = self.flat(d)
        self.assertEqual(flat.count("It wasn't searched for a Mondo backup."), 1)
        self.assertLess(flat.index("3. sde1"), flat.index("It wasn't searched"))
        s = scan(*three())
        s["bad_isos"] = [{"device": "/dev/sdc1", "path": "/m.iso", "why": "x", "size_bytes": 5}]
        d = self.word("places", "--facts", self.put(self.f), "--found", self.put(self.group(s)), "--stick", "/dev/sdd")
        self.assertIn("serial S6X2). It can hold a Mondo backup that wasn't seen: /m.iso on sdc1 (it can't be opened).", self.flat(d))
        # Before any search as well.
        self.assertEqual(self.word("places", "--facts", self.put(self.f), "--stick", "/dev/sdd")["places"], ["/dev/sdd3", "/dev/sdc1", "/dev/sde1"])
        both = self.put(self.group(scan(*TWO_PLACES)))
        d = self.word("places", "--facts", self.put(self.f), "--found", both)
        # Without --stick it is one more USB disk; sdb and sdc hold media.
        self.assertEqual(d["places"], ["/dev/sdd3", "/dev/sde1"])
        # Not on a disk that can't be written to, and on the stick only on its own partition for that.
        disks = world()
        disks[3]["ro"] = True
        disks[4]["children"].append(part("/dev/sdd4", GB, "vfat", "MORE", "dd-4"))
        disks[5]["children"] = [part("/dev/sde1", GB, "btrfs", "pool", "p")]
        disks[4]["children"].append(part("/dev/sdd5", GB, "btrfs", "pool", "p"))
        disks.append(disk("sdg", "M", "g", 32 * GB, "usb", part("/dev/sdg1", GB, "vfat", "BACKOTTER", "g1")))
        d = self.word("places", "--facts", self.put(self.facts(disks)), "--found", self.put(self.found), "--stick", "/dev/sdd")
        self.assertEqual(d["places"], ["/dev/sdd3", "/dev/sdg1"])
        self.assertIn("2. sdg1, vfat", self.flat(d))
        disks = [d for d in world() if d["name"] in ("/dev/sda", "/dev/nvme0n1", "/dev/sdb")]
        d = self.word("places", "--facts", self.put(self.facts(disks)), "--found", self.put(self.found))
        self.assertEqual((d["next"], d["places"], self.do(d, "")), ("none", [], ["stop", ""]))

    def test_same_place(self):
        """It won't take another disk for the place that was chosen for the logs, though it has its name."""
        more = ["--found", self.put(self.found), "--choice", self.put(self.c), "--stick", "/dev/sdd"]
        shown = self.put(self.word("places", "--facts", self.put(self.f), *more))

        def now(device, change=lambda disks: None):
            disks = world()
            change({d["name"]: d for d in disks})
            shutil.rmtree(self.t / "sys_block")
            d = self.word("same-place", "--shown", shown, "--device", device, "--facts", self.put(self.facts(disks)), *more)
            self.assertEqual(d["next"] == "changed", bool(d["screen"]))
            return d["next"], d["fstype"]
        self.assertEqual((now("/dev/sde1"), now("/dev/sdc1"), now("/dev/sdd3")), (("same", "vfat"), ("same", "exfat"), ("same", "vfat")))
        # What another disk is now doesn't matter.
        self.assertEqual(now("/dev/sde1", lambda d: d["/dev/sdc"].update(serial="other")), ("same", "vfat"))
        for change in (dict(model="other"), dict(serial="other"), dict(size=1), dict(children=[]), dict(tran="sata"), {"log-sec": 4096}):
            for disk_, part_ in (("/dev/sde", "/dev/sde1"), ("/dev/sdd", "/dev/sdd3")):
                self.assertEqual(now(part_, lambda d: d[disk_].update(change)), ("changed", None), (disk_, change))
        self.assertEqual(now("/dev/sde1", lambda d: d["/dev/sde"].update(ro=True)), ("changed", None))
        for change in (dict(uuid="other"), dict(fstype="ext4"), dict(label="other"), dict(size=5), dict(partuuid="x"), dict(mountpoints=["/x"])):
            self.assertEqual(now("/dev/sde1", lambda d: d["/dev/sde"]["children"][0].update(change)), ("changed", None), change)
        # The backup's disk got that name.
        def swap(d):
            old = dict(d["/dev/sde"])
            d["/dev/sde"].update(d["/dev/sdb"], name="/dev/sde", kname="/dev/sde", children=[part("/dev/sde1", 2000397795328, "ext4", "backups", "bb-1")])
            d["/dev/sdb"].update(old, name="/dev/sdb", kname="/dev/sdb", children=[part("/dev/sdb1", 15 * GB, "vfat", "NOTES", "ee-1")])
        self.assertEqual(now("/dev/sde1", swap), ("changed", None))
        self.fails(1, "same-place", "--shown", shown, "--device", "/dev/sda1", "--facts", self.put(self.f), *more)


if __name__ == "__main__":
    unittest.main()
