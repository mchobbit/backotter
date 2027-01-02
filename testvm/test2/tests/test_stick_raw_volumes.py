"""Raw volumes and raw partitions in a stick's backup (stick-backup.md, "Raw
volumes"; audit 2026-12-22, issue 01): bko-store's raw-list, raw-room,
raw-stored, raw-read, raw-check, raw-leftovers and gaps; bko-stick-backup's
functions around them, cut out and run against fakes; bko-stick-restore's list
and questions; and bko-stick-lib's meta_compare.

Nothing here can reach a disk: the "devices" are files.  RealArchiver needs a
rustic-bko in $BKO_TEST_RUSTIC, else it is skipped."""

import hashlib
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

if os.geteuid() == 0:
    raise unittest.SkipTest("bko-stick-backup's tests don't run as root")

TESTS = Path(__file__).resolve().parent
ROOT = TESTS.parent.parent.parent
BIN = ROOT / "stick" / "layer" / "usr" / "local" / "bin"
BACKUP, RESTORE, LIB, STOREPY = (BIN / n for n in ("bko-stick-backup", "bko-stick-restore", "bko-stick-lib", "bko-store"))
CORPUS = ROOT / "holt" / "tests" / "corpus"
BASH = shutil.which("bash")
GIB = 1 << 30
ZERO = "0" * 64


def exe(path, text):
    Path(path).write_text(text)
    os.chmod(path, 0o755)


def function(text, name):
    m = re.search(rf"^{name}\(\) \{{.*?^\}}\n|^{name}\(\) \{{.*\}}\n", text, re.M | re.S)
    assert m, f"no {name}()"
    return m.group(0)


def stat_line(word, what, path):
    """A shell command that prints WORD and PATH's mode or mtime (GNU's stat
    and BSD's have no format in common)."""
    value = {"mode": "'%o' % (s.st_mode & 0o7777)", "mtime": "int(s.st_mtime)"}[what]
    return f"""{sys.executable} -c "import os, sys; s = os.stat(sys.argv[1]); print('{word}', {value})" "{path}"\n"""


def between(text, start, end):
    i = text.index(start)
    return text[i:text.index(end, i)]


def corpus(guest):
    return json.loads((CORPUS / guest / "src.json").read_text())


def volume(vg, lv, size=4096, name="dm-1", table=None, **raw):
    node = "%s-%s" % (vg.replace("-", "--"), lv.replace("-", "--"))
    return {"name": name, "size_bytes": size, "partition_table": table,
            "dm": {"vg": vg, "lv": lv, "dm_name": node},
            "raw_volume": {"image": f"/.bko-holt/raw/{vg}/{lv}.img", "why": "nothing recognised", **raw}}


def lv(name, kind="thin", active=None, size=8 * GIB, **over):
    return {"name": name, "status": ["READ", "WRITE", "VISIBLE"], "active_device": active, "size_bytes": size,
            "segments": [{"type": kind}], **over}


def layout(dms=(), lvs=None, **storage):
    st = {"dm_devices": list(dms), **storage}
    if lvs:
        st["lvm"] = {"volume_groups": [{"name": g, "logical_volumes": v} for g, v in lvs.items()]}
    return {"format": "bko-holt", "storage": st}


def snap(n, label=None, tags=(), size=None):
    return {"id": f"{n:064x}", "tree": "t", "time": f"2026-12-22T10:00:{n:02d}Z", "label": label or "", "hostname": "h",
            "tags": list(tags), "paths": ["/"], "summary": {"total_bytes_processed": size}}


class Base(unittest.TestCase):
    def setUp(self):
        self.t = t = Path(tempfile.mkdtemp(prefix="bko-stick-raw-"))
        self.addCleanup(shutil.rmtree, t, True)
        for d in ("bin", "work", "run/log", "m"):
            (t / d).mkdir(parents=True)

    def file(self, name, v):
        p = self.t / name
        p.write_text(v if isinstance(v, str) else json.dumps(v))
        return p

    def cli(self, *args, rc=0, **kw):
        r = subprocess.run([sys.executable, str(STOREPY), *map(str, args)], capture_output=True, timeout=60, **kw)
        r.out, r.err = r.stdout.decode(errors="replace"), r.stderr.decode()
        self.assertEqual(r.returncode, rc, r.err)
        return r

    def rows(self, d, opened=None, rc=0):
        r = self.cli("raw-list", self.file("layout.json", d), self.file("open.json", opened) if opened else "-", rc=rc)
        return [l.split("\t") for l in r.out.splitlines()] if rc == 0 else r.err


class RawList(Base):
    def test_volume_line(self):
        r = self.rows(layout([volume("my-vg", "vm-1", 1 << 20, table={"type": "gpt"})]))
        self.assertEqual(r, [["volume", "my-vg/vm-1", "/.bko-holt/raw/my-vg/vm-1.img", "/dev/mapper/my--vg-vm--1",
                              str(1 << 20), str(1 << 20), "-", "yes", "nothing recognised"]])

    def test_thin_room_is_what_is_in_it(self):
        d = layout([volume("v", "a", 1 << 40), volume("v", "b", 4096)],
                   {"v": [lv("a", mapped_bytes=3 * GIB), lv("b", "striped", mapped_bytes=None)]})
        self.assertEqual([r[4:6] for r in self.rows(d)], [[str(1 << 40), str(3 * GIB)], ["4096", "4096"]])

    def test_partitions_of_gnome_os(self):
        r = self.rows(corpus("gnomeos51"))
        self.assertEqual([x[0] for x in r], ["partition"] * 4)
        for x in r:
            self.assertRegex(x[3], r"^/dev/disk/by-partuuid/[0-9a-f-]{36}$")
            self.assertRegex(x[6], r"^[0-9a-f]{64}$")

    def test_an_empty_slot_needs_none(self):
        p = {"name": "vda3", "uuid": "11111111-1111-1111-1111-111111111111", "raw_partition": {"empty": True}}
        self.assertEqual(self.rows(layout(disks=[{"name": "vda", "partitions": [p]}])), [])

    def test_what_cant_be_an_image_fails(self):
        self.assertIn("no image this program can make", self.rows(layout([volume("v", "a", image="/etc/passwd")]), rc=1))
        self.assertIn("no image this program can make", self.rows(layout([volume("..", "a")]), rc=1))
        self.assertIn("no size of raw volume v/a", self.rows(layout([volume("v", "a", None)]), rc=1))
        self.assertIn("asks for an image this program can't make",
                      self.rows(layout(backup_sources=[{"fstype": "raw", "path": "/x", "source": "/dev/y"}]), rc=1))

    def test_random_key_swap_says_so(self):
        d = layout([volume("v", "swap")], crypttab=[{"key_file": "/dev/urandom", "options": ["swap"], "resolves_to": "dm-1"}])
        self.assertIn("--leave-out v/swap loses nothing", self.rows(d)[0][8])

    def test_in_use_by_a_btrfs_or_pool(self):
        d = layout([volume("v", "a")], btrfs=[{"uuid": "u", "devices": ["dm-1", "vdb"]}])
        self.assertIn("the btrfs u lies on it and on vdb", self.rows(d, rc=1))
        # A guest's own, wholly inside raw volumes: its images bring it back.
        d = layout([volume("v", "a"), volume("v", "b", name="dm-2")], btrfs=[{"uuid": "u", "devices": ["dm-1", "dm-2"]}])
        self.assertEqual(len(self.rows(d)), 2)
        d = layout([volume("v", "a")], zfs={"pools_from_labels": [{"name": "tank", "member_devices": ["dm-1"]}]})
        self.assertEqual(len(self.rows(d)), 1)
        self.assertIn("the ZFS pool tank lies on it", self.rows(d, {"opened": [{"kind": "pool", "pool": "tank"}]}, rc=1))
        # A guest's pool with the host's pool's name is another one.
        d["storage"]["zfs"]["pools_from_labels"][0]["pool_guid"] = 222
        self.assertEqual(len(self.rows(d, {"opened": [{"kind": "pool", "pool": "tank", "id": "111"}]})), 1)
        self.assertIn("the ZFS pool tank lies on it", self.rows(d, {"opened": [{"kind": "pool", "pool": "tank", "id": "222"}]}, rc=1))


class RoomAndStored(Base):
    LINES = ("volume\tv/a\t/.bko-holt/raw/v/a.img\t/dev/mapper/v-a\t1000\t400\t-\tno\twhy\n"
             "volume\tv/b\t/.bko-holt/raw/v/b.img\t/dev/mapper/v-b\t500\t500\t-\tno\twhy\n")

    def test_stored_and_what_is_new(self):
        l, s = self.file("raw.tsv", self.LINES), self.t / "raw-stored.tsv"
        self.assertEqual(self.cli("raw-room", l, "/dev/null").out, "- 900 900\nv/a 400 400\nv/b 500 500\n")
        self.cli("raw-stored", s, "tree", self.file("s.json", [snap(1, size=77)]), snap(1)["id"])
        self.cli("raw-stored", s, "image", "/.bko-holt/raw/v/a.img", 1000, 100)
        self.cli("raw-stored", s, "image", "/.bko-holt/raw/v/b.img", 400, 400)
        # a grew by 300 inside; b has another size, so it counts whole.
        self.assertEqual(self.cli("raw-room", l, s).out, "77 900 800\nv/a 400 300\nv/b 500 500\n")
        self.cli("raw-stored", s, "image", "/.bko-holt/raw/v/a.img", 1000, 400)
        self.assertEqual(s.read_text(), "tree\t77\nimage\t/.bko-holt/raw/v/a.img\t1000\t400\nimage\t/.bko-holt/raw/v/b.img\t400\t400\n")

    def test_a_damaged_list_fails(self):
        self.cli("raw-room", self.file("raw.tsv", "volume\tv/a\n"), "/dev/null", rc=1)


class RawRead(Base):
    def test_bytes_and_sum(self):
        data = os.urandom(5 << 20) + b"\0" * 4096
        (self.t / "dev").write_bytes(data)
        r = self.cli("raw-read", self.t / "dev", len(data), self.t / "sum")
        self.assertEqual(r.stdout, data)
        self.assertEqual((self.t / "sum").read_text(), "%s %d\n" % (hashlib.sha256(data).hexdigest(), len(data)))

    def test_another_length_or_no_device(self):
        (self.t / "dev").write_bytes(b"x" * 100)
        self.assertEqual(self.cli("raw-read", self.t / "dev", 101, self.t / "sum", rc=5).err, "100 bytes\n")
        self.assertEqual(self.cli("raw-read", self.t / "dev", 99, self.t / "sum", rc=5).err, "more than 99 bytes\n")
        self.assertIn("0 bytes: No such file", self.cli("raw-read", self.t / "none", 1, self.t / "sum", rc=3).err)
        self.assertFalse((self.t / "sum").exists())

    def test_nobody_takes_the_bytes(self):
        (self.t / "dev").write_bytes(b"x" * (1 << 20))
        rd, wr = os.pipe()
        os.close(rd)
        r = subprocess.run([sys.executable, str(STOREPY), "raw-read", str(self.t / "dev"), str(1 << 20), str(self.t / "sum")],
                           stdout=wr, stderr=subprocess.PIPE, timeout=60)
        os.close(wr)
        self.assertEqual((r.returncode, r.stderr), (4, b""))
        self.assertFalse((self.t / "sum").exists())


class RawCheckAndLeftovers(Base):
    def check(self, *files, rc=0):
        l = self.file("raw.tsv", "volume\tv/a\t/.bko-holt/raw/v/a.img\t/d\t10\t10\t-\tno\tw\n"
                      f"partition\tvda2\t/.bko-holt/rawpart/u.img\t/d\t20\t20\t{ZERO}\tno\tw\n")
        ls = [{"path": p, "type": "file", "size": n} for p, n in files]
        return self.cli("raw-check", l, self.file("ls.json", ls), rc=rc).err

    def test_whole_missing_short(self):
        good = [("raw/v/a.img", 10), ("raw/v/a.img.sha256", 72), ("rawpart/u.img", 20)]
        self.check(*good)
        self.assertIn("no image of v/a", self.check(*good[1:], rc=1))
        self.assertIn("no checksum of v/a", self.check(good[0], good[2], rc=1))
        self.assertIn("the image of vda2 is 19 bytes, not 20", self.check(*good[:2], ("rawpart/u.img", 19), rc=1))

    def test_only_the_images_of_a_stopped_run(self):
        f = self.file("s.json", [snap(1), snap(2, tags=["bko-unchecked"]), snap(3, "bko-raw", ["bko-unchecked"]), snap(4, "bko-raw")])
        self.assertEqual(self.cli("raw-leftovers", f).out, snap(3)["id"] + "\n")

    def test_backups_txt_has_no_image(self):
        self.cli("backups-txt", self.file("s.json", [snap(1), snap(3, "bko-raw", ["bko-unchecked"])]), self.t / "b.txt")
        self.assertEqual(len([l for l in (self.t / "b.txt").read_text().splitlines() if not l.startswith("#")]), 1)


class Gaps(Base):
    SRC = "/mnt/bko-src"

    def gaps(self, d, targets, raw="", opened=None):
        """TARGETS: the installed system's mounts, as findmnt shows them on the stick."""
        targets = [self.SRC + ("" if t == "/" else t) for t in targets]
        r = self.cli("gaps", self.file("layout.json", d), self.file("raw.tsv", raw),
                     self.file("targets.txt", "".join(t + "\n" for t in targets)), self.file("open.json", opened) if opened else "-", self.SRC)
        return [l.split("\t") for l in r.out.splitlines()]

    def test_recorded_layouts(self):
        for guest in ("leap16", "proxmox9-mirror"):
            d = corpus(guest)
            src = [b["from"] for b in d["storage"]["backup_sources"]]
            self.assertGreater(len(src), 1, guest)
            self.assertEqual(self.gaps(d, src), [], guest)
            gone = d["storage"]["backup_sources"][-1]
            got = self.gaps(d, [x for x in src if x != gone["from"]])
            self.assertEqual([g[:2] for g in got], [["path", gone["path"]]], guest)

    def test_names_as_findmnt_writes_them(self):
        d = layout(backup_sources=[{"path": p, "from": p, "source": "/dev/vdb1", "fstype": "ext4"} for p in ("/", "/Donn\u00e9es", "/my disk")])
        self.assertEqual(self.gaps(d, ["/", r"/Donn\xc3\xa9es", r"/my\x20disk"]), [])
        # What the stick itself has open there isn't the installed system's.
        self.SRC = "/mnt/other"
        r = self.cli("gaps", self.t / "layout.json", self.t / "raw.tsv", self.t / "targets.txt", "-", self.SRC)
        self.assertEqual(len(r.out.splitlines()), 3)

    def test_what_the_opener_has_elsewhere_or_named(self):
        d = layout(backup_sources=[{"path": "/data", "from": None, "device": "vdb1", "source": "/dev/vdb1", "fstype": "ext4"}])
        self.assertEqual(self.gaps(d, ["/mnt"]), [["path", "/data", "0", "/dev/vdb1, ext4"]])
        self.assertEqual(self.gaps(d, ["/mnt"], opened={"extra": [{"target": "/data"}]}), [])
        self.assertEqual(self.gaps(d, ["/mnt"], opened={"unmounted": [{"name": "/dev/vdb1"}]}), [])
        # A boot environment's row has its datasets, or its device (ABRoot's).
        for row in {"name": "vos-a", "device": "/dev/vdb1"}, {"name": "rpool/ROOT/old", "datasets": ["rpool/ROOT/old", "/dev/vdb1"]}:
            self.assertEqual(self.gaps(d, ["/mnt"], opened={"unmounted": [row]}), [])

    def test_unread_volume_matched_whole(self):
        d = layout(lvs={"v": [lv("a"), lv("a-b"), lv("r", "raid1"), lv("on", active="dm-1")]})
        d["warnings"] = ["LV v/a-b isn't active: load refuses this layout", "LV v/r: load refuses this layout", "v/on load refuses"]
        self.assertEqual([g[:3] for g in self.gaps(d, [])], [["unread", "v/a-b", str(8 * GIB)]])
        d["warnings"] = ["LV v/a-b isn't active"]
        self.assertEqual(self.gaps(d, []), [])


FAKE_RUSTIC = r"""#!/usr/bin/env python3
import json, os, sys
t, a = os.environ["FAKE_T"], sys.argv[1:]
open(t + "/calls", "a").write(" ".join(a) + "\n")
p = t + "/snaps.json"
s = json.load(open(p))
if "snapshots" in a:
    print(json.dumps(s))
elif "backup" in a:
    n = len(sys.stdin.buffer.read()) if "-" in a else 0
    rc = int(os.environ.get("RUSTIC_RC", "0"))
    if rc:
        sys.exit(rc)
    s.append({"id": "%064x" % (len(s) + 100), "tree": "t", "time": "2026-12-22T11:00:00Z",
              "label": a[a.index("--label") + 1], "tags": ["bko-unchecked"], "paths": ["/"], "read": n})
    json.dump(s, open(p, "w"))
elif "forget" in a:
    ids = a[a.index("forget") + 1:]
    json.dump([x for x in s if x["id"] not in ids], open(p, "w"))
"""


@unittest.skipUnless(BASH, "needs bash")
class Shell(Base):
    """bko-stick-backup's own functions, with files as devices."""

    TEXT = BACKUP.read_text()

    def setUp(self):
        super().setUp()
        exe(self.t / "bin" / "rustic-bko", FAKE_RUSTIC)
        exe(self.t / "bin" / "findmnt", f"#!/bin/sh\nprintf '%s\\n' {self.t}/src {self.t}/src/boot\n")
        # (BSD's wc pads the number.)
        exe(self.t / "bin" / "blockdev", '#!/bin/sh\nwc -c <"$2" | tr -d " "\n')
        if sys.platform == "darwin":
            # Of the stick's GNU tools: df's --output, touch's -d @SECONDS.
            exe(self.t / "bin" / "df", "#!/bin/sh\necho Avail\necho 1073741824\n")
            exe(self.t / "bin" / "touch", '#!/bin/sh\n[ "$1" = -d ] || exec /usr/bin/touch "$@"\n'
                f'exec {sys.executable} -c "import os, sys; os.utime(sys.argv[2], (int(sys.argv[1][1:]),) * 2)" "$2" "$3"\n')
        self.file("snaps.json", [snap(1, tags=["bko-unchecked"], size=5 * GIB)])
        self.file("work/snapshots-tree.json", [snap(1, tags=["bko-unchecked"], size=5 * GIB)])
        (self.t / "work" / "bko").mkdir()
        self.file("work/bko/system.json", "{}")
        (self.t / "src").mkdir()

    def sh(self, snippet, stdin="", tty=False, **env):
        t, x = self.t, self.TEXT
        funcs = between(x, "# vol_size BYTES", "# partial_words: what a PARTIAL")
        funcs += "".join(function(x, n) for n in ("estimate", "raw_room", "partial_words", "partial_list", "partial_rest", "lacks", "result_partial", "restore_whys", "excl_bytes", "excl_text", "far_run", "stick_gone", "stick_full", "log_to_ram", "why_fail", "result_lines"))
        funcs += between(x, "FITS=()\n", "# A new repository's estimate needs no password")
        if tty:
            funcs = funcs.replace("[[ -t 0 ]]", "true").replace("! -t 0 ]]", "1 == 2 ]]")
        exe(t / "s.sh", f"""set -uo pipefail
export LC_ALL=C PATH={t}/bin:$PATH FAKE_T={t}
. {LIB}
RUN={t}/run WORK={t}/work LOG={t}/work/run.log LOGDIR={t}/work BIN={t}/bin SRC={t}/src BK={t} MDIR={t}/m THIS=bko-stick-backup
STOREPY={STOREPY} DRY=no TRY=no STEP=test REASON= SRC_DOC= SNAP_BYTES= GIB={GIB} STACKED=no ON_STICK=no SNAP_ID= PARTIAL=0 LEFT_OUT=0 PARTIAL_UNNAMED=no RESTORE=
FAR=no
{between(x, "RAWS=() RAW_ALL=0", "KEYS=()")}
EXCL=() PREV=() SNAPOPTS=(--tag excluded:x --host h) merged=() prev_json=$WORK/snapshots-tree.json tree_snap=({snap(1)["id"]})
declare -A CAND=()
SYSFS={t}/sys
RUSTIC=("$BIN/rustic-bko")
trap 'echo "REASON=$REASON"' EXIT
{funcs}
raw_there() {{ [[ -f $1 ]]; }}
candidates() {{ :; }}
{snippet}
""")
        return subprocess.run([BASH, str(t / "s.sh")], input=stdin, capture_output=True, text=True, timeout=60,
                              env={**os.environ, **env})

    def calls(self):
        p = self.t / "calls"
        return p.read_text().splitlines() if p.exists() else []

    def vols(self, *names, size=4096, **kw):
        """A layout with raw volumes v/NAME; bko-store is asked for their
        devices as files t/v-NAME."""
        dms = [volume("v", n, size, name=f"dm-{i}", **kw) for i, n in enumerate(names)]
        self.file("work/layout.json", layout(dms))
        exe(self.t / "bin" / "store", f'#!/bin/bash\nset -o pipefail\n{sys.executable} {STOREPY} "$@" | sed "s#/dev/mapper/#{self.t}/#"\n')
        for n in names:
            (self.t / f"v-{n}").write_bytes(os.urandom(size))
        return f"STOREPY={self.t}/bin/store\n"

    def reason(self, r):
        return r.stdout.split("REASON=")[-1].strip()

    # ---- raw_check -------------------------------------------------------------

    SHOW = '\nprintf "RAW %s\\n" "${RAWS[@]%%$\'\\t\'/*}"; printf "LEFT %s\\n" "${LEFT[@]}"; printf "GAP %s\\n" "${GAPS[@]}"'

    def test_open_volumes_are_stored(self):
        r = self.sh(self.vols("a", "b") + "raw_check" + self.SHOW)
        self.assertIn("RAW volume\tv/a\nRAW volume\tv/b\n", r.stdout, r.stdout + r.stderr)
        self.assertIn("LEFT \nGAP \n", r.stdout)
        self.assertEqual(self.calls(), [], "nothing is written")

    def test_closed_volume_stops_and_names_the_ways_out(self):
        pre = self.vols("a", "b", table={"type": "gpt"})
        os.unlink(self.t / "v-a")
        r = self.sh(pre + "raw_check" + self.SHOW)
        why = self.reason(r)
        self.assertEqual(r.returncode, 1)
        self.assertIn("v/a can't be stored", why)
        self.assertIn("bko-stick-backup --leave-out v/a", why)
        self.assertIn("lvchange --setactivationskip n v/a", why)
        self.assertNotIn("v/b", why)
        pre = self.vols("a")
        os.unlink(self.t / "v-a")
        self.assertNotIn("setactivationskip", self.reason(self.sh(pre + "raw_check")))

    def test_left_out_by_name(self):
        pre = self.vols("a", "b")
        os.unlink(self.t / "v-a")
        r = self.sh(pre + "LEAVE=(v/a); raw_check" + self.SHOW)
        self.assertIn("RAW volume\tv/b\nLEFT v/a\t4096\n", r.stdout, r.stdout + r.stderr)
        self.assertEqual(len((self.t / "work/raw.tsv").read_text().splitlines()), 1, "raw.tsv is what is stored")
        r = self.sh(pre + "LEAVE=(v/a v/c); raw_check")
        self.assertIn("--leave-out v/c: not a volume this can leave out (v/a v/b)", self.reason(r))

    def test_asked_one_by_one_enter_stops(self):
        pre = self.vols("a", "b")
        os.unlink(self.t / "v-a")
        os.unlink(self.t / "v-b")
        r = self.sh(pre + "raw_check" + self.SHOW, "y\ny\n", tty=True)
        self.assertIn("LEFT v/a\t4096\nLEFT v/b\t4096\n", r.stdout, r.stdout + r.stderr)
        for answers in ("y\n\n", "\n", "y\nn\n", "y\n"):
            r = self.sh(pre + "raw_check" + self.SHOW, answers, tty=True)
            self.assertEqual(r.returncode, 1, answers)
            self.assertNotIn("LEFT ", r.stdout, answers)

    def test_dry_run_asks_nothing(self):
        pre = self.vols("a")
        os.unlink(self.t / "v-a")
        r = self.sh(pre + "DRY=yes; raw_check" + self.SHOW)
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertIn("without one it needs --leave-out v/a", r.stdout)

    def test_another_size_stops(self):
        pre = self.vols("a")
        (self.t / "v-a").write_bytes(b"x" * 512)
        self.assertIn("v/a is 512 bytes here and 4096 in the layout", self.reason(self.sh(pre + "raw_check")))

    def test_partition_without_a_checksum_stops(self):
        d = corpus("gnomeos51")
        for disk in d["storage"]["disks"]:
            for p in disk["partitions"]:
                if p.get("raw_partition"):
                    p["raw_partition"]["sha256"] = None
        self.file("work/layout.json", d)
        r = self.sh("raw_there() { true; }\nraw_check")
        self.assertIn("no checksum of raw partition", self.reason(r), r.stderr)

    def test_in_use_stops_even_when_named(self):
        for made, said in ((f"class/block/v-a/holders/dm-9", "own dm-9 is open on it"),
                           ("fs/btrfs/uu/devices/v-a", "the btrfs uu is open over it")):
            shutil.rmtree(self.t / "sys", True)
            (self.t / "sys" / made).mkdir(parents=True)
            r = self.sh(self.vols("a") + "LEAVE=(v/a); raw_check")
            self.assertIn(said, self.reason(r), r.stdout + r.stderr)
        shutil.rmtree(self.t / "sys")
        d = self.t / "sys/fs/bcachefs/cc/dev-0"
        d.mkdir(parents=True)
        (d / "block").symlink_to("../../../../block/v-a")
        self.assertIn("the bcachefs cc is open over it", self.reason(self.sh(self.vols("a") + "raw_check")))

    def test_open_file_systems_are_no_gap(self):
        src = [{"path": p, "from": p, "source": "/dev/vda%d" % i, "fstype": "ext4"} for i, p in enumerate(("/", "/boot", "/data"), 1)]
        self.file("work/layout.json", layout(backup_sources=src[:2]))
        r = self.sh('raw_check; echo "GAPS=${#GAPS[@]}"')
        self.assertIn("GAPS=0\n", r.stdout, r.stderr)
        self.file("work/layout.json", layout(backup_sources=src))
        r = self.sh('raw_check; echo "GAPS=${#GAPS[@]} ${GAPS[*]}"')
        self.assertIn("GAPS=1 ", r.stdout, r.stderr)
        self.assertIn("/data", r.stdout)

    def test_a_gap_is_tagged_whatever_its_name(self):
        # Untagged, bko-rescue would list the backup as whole.  A blank, comma
        # or backslash is written as fstab writes it (tag_name), so that
        # neither rustic-bko (commas) nor bko-stick-restore (blanks) splits it.
        src = [{"path": p, "from": p, "source": "/dev/vda%d" % i, "fstype": "ext4"}
               for i, p in enumerate(("/", "/mnt/My Data", "/srv/a,b\\c"), 1)]
        self.file("work/layout.json", layout(backup_sources=src))
        loop = between(self.TEXT, "# A volume left out (VG/LV), or a file system", "# /.bko-holt is the backup tool's own name.")
        r = self.sh(f"raw_check\nLEFT=($'pve/a\\t0') opts=() SNAPOPTS=()\n{loop}" + 'printf "TAG %s\\n" "${opts[@]}" -- "${SNAPOPTS[@]}"')
        tags = ["excluded:pve/a", r"excluded:/mnt/My\040Data", r"excluded:/srv/a\054b\134c"]
        # bko-rescue says "you left this out" only of what was a choice.
        why = ["chosen:", "not-open:", "not-open:"]
        tags = [x for t, w in zip(tags, why) for x in (t, w + t.split(":", 1)[1])]
        want = [x for t in tags for x in ("--tag", t)]
        self.assertEqual([l[4:] for l in r.stdout.splitlines() if l.startswith("TAG ")], want + ["--"] + want, r.stdout + r.stderr)
        # bko-stick-restore's list reads each back whole.
        f, x = self.file("s.json", [snap(1, tags=["bko-unchecked", *tags])]), RESTORE.read_text()
        r = subprocess.run([BASH, "-c", function(x, "snapshot_list") + function(x, "snap_text")
                            + f"IFS=$'\\t' read -r _ _ _ b t _ < <(snapshot_list {f}); snap_text \"$b\" \"$t\""],
                           capture_output=True, text=True, timeout=60)
        self.assertEqual(r.stdout, r" (left out: pve/a, left out: /mnt/My\040Data, left out: /srv/a\054b\134c)" "\n", r.stderr)

    def test_no_mount_list_stops(self):
        exe(self.t / "bin" / "findmnt", "#!/bin/sh\nexit 1\n")
        self.assertIn("can't list what is open", self.reason(self.sh(self.vols("a") + "raw_check")))

    def test_before_the_first_write(self):
        x = self.TEXT
        call = x.index("\nraw_check\n")
        self.assertLess(call, x.index("Type YES"))
        self.assertLess(call, x.index("\n    WROTE=yes") if "\n    WROTE=yes" in x else x.index("WROTE=yes\n"))

    # ---- room ------------------------------------------------------------------

    def room(self, rows, body, stored="/dev/null"):
        raw = "".join(f"volume\tv/{n}\t/.bko-holt/raw/v/{n}.img\t/d\t{b}\t{r}\t-\tno\tw\n" for n, b, r in rows)
        self.file("work/raw.tsv", raw)
        self.file("work/candidates.txt", f"{3 * GIB}\t/home\n")
        return self.sh(f'mapfile -t RAWS <"$WORK/raw.tsv"; CAND[/home]={3 * GIB}\n' + body.replace("STORED", str(stored)))

    def test_no_raw_volumes_the_old_numbers(self):
        r = self.room([], f"raw_room STORED; estimate {10 * GIB}; SNAP_BYTES={9 * GIB}; estimate {10 * GIB}")
        self.assertEqual(r.stdout.split("\n")[:2], [str(15 * GIB), str(5 * GIB + 10 * GIB // 20)], r.stderr)

    def test_new_and_later_run(self):
        r = self.room([("a", 100 * GIB, 100 * GIB)], f"raw_room STORED; estimate {10 * GIB}")
        self.assertEqual(r.stdout.split("\n")[0], str(125 * GIB), r.stderr)
        s = self.file("m/raw-stored.tsv", f"tree\t{10 * GIB}\nimage\t/.bko-holt/raw/v/a.img\t{100 * GIB}\t{100 * GIB}\n")
        r = self.room([("a", 100 * GIB, 100 * GIB)], f"SNAP_BYTES={110 * GIB}; raw_room STORED; estimate {10 * GIB}", s)
        self.assertEqual(r.stdout.split("\n")[0], str(4 * GIB + 110 * GIB // 20), r.stderr)

    def test_what_would_make_it_fit_is_named(self):
        body = f"used={10 * GIB} room={20 * GIB}; raw_room STORED; check_room"
        why = self.reason(self.room([("small", GIB, GIB), ("big", 8 * GIB, 8 * GIB)], body))
        self.assertIn("(it counts 9216 MiB of raw volumes)", why)
        self.assertIn("Leaving out one of these would be enough: the volume v/big (8.0 GiB).", why)
        self.assertIn("NOT saved), --leave-out VG/LV (", why)
        why = self.reason(self.room([], f"used={16 * GIB} room={20 * GIB}; raw_room STORED; check_room"))
        self.assertIn("Leaving out one of these would be enough: /home (3.0 GiB).", why)
        self.assertNotIn("raw volumes", why)
        self.assertNotIn("--leave-out", why)

    FOLDERS = ((3 * GIB, "/home"), (2 * GIB, "/srv"), (2 * GIB, "/var/www"))

    def asked(self, answers, body, rows=(), folders=FOLDERS, tty=True):
        """ask_prev and check_room, as they come before the confirm screen, with ANSWERS
        typed: the run, EXCL and LEFT in its output."""
        self.file("work/raw.tsv", "".join(f"volume\tv/{n}\t/.bko-holt/raw/v/{n}.img\t/d\t{b}\t{r}\t-\tno\tw\n" for n, b, r in rows))
        self.file("work/candidates.txt", "".join(f"{b}\t{p}\n" for b, p in folders))
        cand = "".join(f"CAND[{p}]={b}\n" for b, p in folders)
        return self.sh(f'mapfile -t RAWS <"$WORK/raw.tsv"; {cand}raw_room /dev/null\n{body}\nask_prev\ncheck_room\n'
                       'echo "EXCL ${EXCL[*]}"; echo "WENT ON"' + self.SHOW, answers, tty=tty)

    def test_enter_alone_never_answers(self):
        # Until 2027 "Leave out /home again" was the default, and started the backup.
        for body in ("PREV=(/home)", f"used={14 * GIB} room={16 * GIB}"):
            for typed in ("\n", "", "9\n", "x\n", "0\n", "01\n"):
                r = self.asked(typed, body if "used" in body else f"used={GIB} room={100 * GIB} {body}")
                self.assertEqual(self.reason(r), "no number of the list was typed", (body, typed))
                self.assertNotIn("WENT ON", r.stdout)
        self.assertNotIn("[1]", r.stdout + r.stderr)

    def test_the_last_backups_folders_are_asked_about_before_the_confirm_screen(self):
        fits = f"used={GIB} room={100 * GIB} PREV=(/home /gone /srv)"
        r = self.asked("1\n", fits)
        self.assertIn("EXCL /home /srv\nWENT ON\n", r.stdout, r.stderr)
        self.assertIn("The last backup left out /home, /srv.\n  1. Leave out /home, /srv again\n  2. Save everything\n  3. Stop\n", r.stdout)
        self.assertIn("EXCL \nWENT ON\n", self.asked("2\n", fits).stdout)
        self.assertEqual(self.reason(self.asked("3\n", fits)), "you chose to stop")
        # Nothing to ask: told otherwise (--exclude), or no terminal.
        self.assertIn("EXCL /srv\nWENT ON\n", self.asked("", fits + " EXCL=(/srv)").stdout)
        r = self.asked("", fits, tty=False)
        self.assertIn("This one saves everything, unless you use --exclude.", r.stdout)
        self.assertIn("EXCL \nWENT ON\n", r.stdout)

    def test_room_is_asked_about_until_it_fits(self):
        # 15 GiB + 10% + 4 GiB = 20.5: /home alone (16.7 left) isn't enough for 16 GiB,
        # /home and /srv (15) are.
        short = f"used={15 * GIB} room={16 * GIB}"
        r = self.asked("1\n1\n", short)
        self.assertIn("EXCL /home /srv\nWENT ON\n", r.stdout, r.stderr)
        first, second = r.stdout.split("It may not fit: ")[1:]
        self.assertIn("No one folder is enough.", first)
        self.assertIn("  1. Leave out what is in /home (3.0 GiB): it is then NOT saved\n", first)
        self.assertIn("  5. Stop\n", first)
        self.assertNotIn("No one folder is enough.", second)
        self.assertNotIn("in /home", second)
        self.assertIn("  1. Leave out what is in /srv (2.0 GiB): it is then NOT saved\n", second)
        # One isn't enough, and that is all that was answered.
        self.assertEqual(self.reason(self.asked("1\n", short)), "no number of the list was typed")
        self.assertEqual(self.reason(self.asked("5\n", short)), "you chose to stop")
        self.assertIn("EXCL \nWENT ON\n", self.asked("4\n", short).stdout)
        self.assertIn("EXCL \nWENT ON\n", self.asked("", short + " TRY=yes").stdout)
        # Last time's folders first, and then room by what was answered.
        self.assertIn("EXCL /home /srv\nWENT ON\n", self.asked("1\n1\n", short + " PREV=(/home)").stdout)
        # No terminal: refused, as ever.
        why = self.reason(self.asked("1\n", short, tty=False))
        self.assertIn("Leaving out any one folder wouldn't be enough", why)
        self.assertIn("--exclude FOLDER", why)

    def test_a_folder_in_one_left_out_isnt_offered_again(self):
        r = self.asked("1\n", f"used={15 * GIB} room={10 * GIB} EXCL=(/home)",
                       folders=((3 * GIB, "/home"), (2 * GIB, "/home/m"), (2 * GIB, "/home2")))
        self.assertNotIn("/home/m", r.stdout)
        self.assertIn("in /home2", r.stdout)

    def test_a_volume_chosen_counts_no_more(self):
        r = self.asked("1\n", f"used={2 * GIB} room={10 * GIB}", rows=[("big", 8 * GIB, 8 * GIB), ("a", GIB, GIB)])
        self.assertIn("  1. Leave out the volume v/big (8.0 GiB): a restore then gives it back EMPTY\n", r.stdout)
        self.assertIn("WENT ON\nRAW volume\tv/a\n", r.stdout, r.stderr)
        self.assertIn(f"LEFT v/big\t{8 * GIB}\n", r.stdout)

    def test_nothing_is_written_before_yes(self):
        """The one way to the first write is YES at the confirm screen, whatever was asked,
        answered or given as an option before."""
        x = self.TEXT
        end = x.index("# ---- 5. The stick, first run only")
        gate = between(x, "if [[ $DRY == yes ]]; then\n    STEP=done RESULT=DRY", "# ---- 5. The stick, first run only")
        calls = [m.start() for m in re.finditer(r"^ *(ask_prev|check_room)$", x, re.M)]
        self.assertEqual(len(calls), 3)
        self.assertLess(max(calls), x.index('STEP="waiting for confirmation"'))
        self.assertLess(x.index('STEP="waiting for confirmation"'), x.index(gate))
        self.assertNotIn("WROTE=yes", x[:end])
        for state in ("", "EXCL=(/home); CAND[/home]=5", "TRY=yes", "PREV=(/home)", "LEFT=($'v/a\\t5')"):
            for typed in ("\n", "", "yes\n", "y\n", "1\n"):
                r = self.sh(f"{state}\n{gate}\necho STARTS", typed)
                self.assertNotIn("STARTS", r.stdout, (state, typed))
                self.assertEqual(self.reason(r), "YES wasn't typed", (state, typed))
            self.assertIn("STARTS", self.sh(f"{state}\n{gate}\necho STARTS", "YES\n").stdout, state)
            self.assertNotIn("STARTS", self.sh(f"DRY=yes\n{state}\n{gate}\necho STARTS", "YES\n").stdout, state)

    def test_dropped_from_the_menu(self):
        r = self.room([("a", GIB, GIB), ("b", GIB, GIB)], "raw_drop v/a" + self.SHOW)
        self.assertIn(f"RAW volume\tv/b\nLEFT v/a\t{GIB}\n", r.stdout, r.stdout + r.stderr)
        self.assertNotIn("v/a", (self.t / "work/raw.tsv").read_text())

    # ---- raw_stream --------------------------------------------------------------

    def stream(self, pre="", names=("a",), after="", **env):
        return self.sh(self.vols(*names) + "raw_check\n" + pre + "\nraw_stream\n"
                       'echo "MERGED ${merged[*]}"; echo "DIRTY $RAW_DIRTY"\n' + after, **env)

    def test_each_volume_whole_with_its_checksum(self):
        r = self.stream(names=("a", "b"), after=stat_line("MODE", "mode", "$WORK/raw"))
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        made = [c for c in self.calls() if " backup " in c]
        self.assertEqual(len(made), 3)
        for c, n in zip(made, "ab"):
            self.assertIn(f"backup - --force --label bko-raw --tag bko-unchecked --tag excluded:x --host h --stdin-filename /.bko-holt/raw/v/{n}.img", c)
            h = hashlib.sha256((self.t / f"v-{n}").read_bytes()).hexdigest()
            self.assertEqual((self.t / f"work/raw/v/{n}.img.sha256").read_text(), f"{h}  {n}.img\n")
        self.assertIn("--as-path /.bko-holt/raw", made[2])
        snaps = json.loads((self.t / "snaps.json").read_text())
        self.assertEqual([s.get("read") for s in snaps], [None, 4096, 4096, 0])
        self.assertIn("MERGED " + " ".join(s["id"] for s in snaps[1:]), r.stdout)
        self.assertIn("MODE 700", r.stdout)
        self.assertEqual((self.t / "m/raw-stored.tsv").read_text().splitlines()[0], f"tree\t{5 * GIB}")

    def test_a_dead_reader_beats_a_happy_archiver(self):
        # The archiver takes the end of the bytes for the image's, and exits 0.
        r = self.stream(pre=f'rm {self.t}/v-a')
        why = self.reason(r)
        self.assertIn("reading v/a failed after 0 bytes of 4096", why)
        self.assertIn("is a disk failing?", why)
        self.assertIn("bko-stick-backup --leave-out v/a", why)
        self.assertNotIn("MERGED", r.stdout)
        r = self.stream(pre=f'truncate -s 1024 {self.t}/v-a')
        self.assertIn("v/a gave 1024 bytes, not its 4096", self.reason(r))

    def test_the_archivers_failure_isnt_the_disks(self):
        for rc in ("1", "3"):
            why = self.reason(self.stream(RUSTIC_RC=rc))
            self.assertIn(f"storing v/a failed (rustic-bko exit {rc})", why)
            self.assertNotIn("is a disk failing", why)

    def test_partition_that_changed_stops(self):
        (self.t / "p").write_bytes(b"x" * 100)
        line = f"partition\\tvda2\\t/.bko-holt/rawpart/u.img\\t{self.t}/p\\t100\\t100\\t{ZERO}\\tno\\tw"
        r = self.sh(f"RAWS=($'{line}'); raw_stream")
        self.assertIn("vda2 changed since its layout was read", self.reason(r), r.stderr)
        self.assertNotIn("--leave-out", self.reason(r))

    def test_the_folder_of_the_installed_system_wins(self):
        show = stat_line("TIME", "mtime", "$WORK/raw") + stat_line("JSON", "mtime", "$WORK/bko/system.json")
        r = self.stream(after=show)
        t = dict(re.findall(r"(TIME|JSON) (\d+)", r.stdout))
        self.assertEqual(t["TIME"], t["JSON"])
        self.file("snaps.json", [snap(1, tags=["bko-unchecked"], size=5 * GIB)])
        (self.t / "src/.bko-holt/raw").mkdir(parents=True)
        self.assertIn("TIME 0\n", self.stream(after=show).stdout)

    def test_leftovers_go_and_nothing_else(self):
        self.file("snaps.json", [snap(1), snap(2, "bko-raw", ["bko-unchecked"]), snap(3, tags=["bko-unchecked"])])
        r = self.sh(f"raw_forget {self.t}/snaps.json")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(self.calls(), ["forget " + snap(2)["id"]])
        self.assertNotIn("--prune", self.TEXT)

    # ---- the order in the script ---------------------------------------------------

    def test_checked_before_it_counts_as_checked(self):
        x = self.TEXT
        self.assertLess(x.index('"$STOREPY" raw-check "$WORK/raw.tsv"'), x.index("tag --remove bko-unchecked"))
        self.assertLess(x.index("check --read-data"), x.index('"$STOREPY" raw-check "$WORK/raw.tsv"'))
        self.assertLess(x.index("|| raw_stream\n"), x.index("merge --delete"))
        self.assertLess(x.index("merge --delete"), x.index("SNAP_ID= RAW_DIRTY=no"))
        self.assertIn('${#RAWS[@]} -gt 0 ]]; then\n    # The ESPs', x)

    # ---- how it ends ------------------------------------------------------------------

    def finish(self, setup):
        r = self.sh(function(self.TEXT, "finish") + f"""
release_mnt() {{ :; }}
S0_PENDING=no OWN_MNT=no HDR_DIR= RAW_DIRTY=no DEGRADED=() STICK= PW_OURS=no PW= POWEROFF=no WROTE=yes SNAP_CHECKED=yes STORING=yes LOG_REST= RESULT=PASS
trap - EXIT
{setup}
finish""")
        return r.returncode, r.stdout

    def test_left_out_volume_ends_partial(self):
        rc, out = self.finish(f"LEFT=($'pve/a\\t{32 * GIB}') RESULT=PARTIAL")
        self.assertEqual(rc, 3)
        self.assertIn("but it lacks:\n  the volume pve/a (32.0 GiB): you left it out, and a restore gives it back EMPTY\n", out)
        self.assertNotIn("RESULT: PASS", out)
        self.assertIn("[[ -z $(lacks) ]] || RESULT=PARTIAL\n", self.TEXT)

    def test_with_unread_files_too(self):
        self.file("work/unreadable.txt", "/x\tleft out: Input/output error\n")
        rc, out = self.finish("LEFT=($'pve/a\\t0' $'pve/b\\t0') PARTIAL=1 LEFT_OUT=1 RESULT=PARTIAL")
        self.assertEqual(rc, 3)
        self.assertIn("  1 path(s) couldn't be read whole, and are NOT in the backup\n    Left out, NOT in the backup:\n      /x: Input/output error\n"
                      "  the volume pve/a: you left it out", out)
        self.assertIn("  the volume pve/b: you left it out", out)

    def test_nothing_left_out_as_before(self):
        rc, out = self.finish("")
        self.assertEqual((rc, out.rstrip().split("\n")[-1]),
                         (0, "You can turn this PC off now, and then take the stick out."))

    def test_a_failure_removes_the_images_snapshots(self):
        self.file("snaps.json", [snap(1, tags=["bko-unchecked"]), snap(2, "bko-raw", ["bko-unchecked"])])
        rc, _ = self.finish("RAW_DIRTY=yes RESULT=FAIL REASON=x")
        self.assertEqual(rc, 1)
        self.assertEqual([s["id"] for s in json.loads((self.t / "snaps.json").read_text())], [snap(1)["id"]])

    def test_option_takes_only_volume_names(self):
        for bad in ("a", "/dev/v/a", "v/a/b", "v/a;x", ""):
            r = subprocess.run([BASH, str(BACKUP), "--leave-out", bad], capture_output=True, text=True, timeout=60)
            self.assertEqual(r.returncode, 2, bad)


@unittest.skipUnless(BASH, "needs bash")
class Restore(Base):
    TEXT = RESTORE.read_text()

    def missing(self, d, *problems, accept=""):
        self.file("layout.json", d)
        self.file("plan.json", {"problems": list(problems)})
        exe(self.t / "bin/bko-holt", f'#!/bin/sh\necho "$@" >>{self.t}/calls\ncat {self.t}/plan.json\nexit 4\n')
        funcs = "".join(function(self.TEXT, n) for n in ("volumes_missing", "accept_empty_words"))
        exe(self.t / "s.sh", f"""set -uo pipefail
WORK={self.t}/work LOG=/dev/null LAYOUT={self.t}/layout.json ACCEPT=({accept}) ACC_WORDS=()
LOAD=({self.t}/bin/bko-holt load)
say() {{ :; }}
{funcs}
volumes_missing
accept_empty_words
echo "LOAD ${{LOAD[*]:1}}"
printf 'WORDS %s\\n' "${{ACC_WORDS[@]}}"
""")
        r = subprocess.run([BASH, str(self.t / "s.sh")], capture_output=True, text=True, timeout=60)
        self.assertEqual(r.returncode, 0, r.stderr)
        return r.stdout

    def test_each_missing_volume_is_asked_about_by_name(self):
        d = layout([volume("v", "a")], {"v": [lv("a")]})
        out = self.missing(d, {"code": "raw_image_missing", "lv": "v/a"}, {"code": "lv_unread", "lv": "v/b"},
                           {"code": "raw_image_missing", "image": "/.bko-holt/rawpart/u.img"}, {"code": "x", "lv": "v/c"}, accept="v/b")
        self.assertIn("LOAD load --accept-empty v/b --accept-empty v/a\n", out)
        self.assertIn("WORDS the volume v/a isn't in the backup, which has no image of it.  It comes back EMPTY", out)
        self.assertNotIn("v/c", out)

    def test_a_volume_load_makes_something_on_is_not_asked_about(self):
        # load's refusal of one has no lv: --accept-empty is no answer
        # (holt/src/load/rawvol.rs raw_stack_problems).
        stacked = {"code": "raw_image_missing", "path": "/.bko-holt/raw/v/a.img", "why": "missing",
                   "text": "raw volume v/a (the origin of thin snapshots): its raw image /.bko-holt/raw/v/a.img isn't in snapshot latest, and "
                           "it can't come back empty, as load makes the LUKS container it had open as data (dm-6) on it: the source must be "
                           "dumped and backed up again (...)"}
        d = layout([volume("v", "a"), volume("v", "b")], {"v": [lv("a"), lv("b")]})
        out = self.missing(d, stacked)
        self.assertIn("LOAD load\n", out)
        self.assertNotIn("v/a", out)
        out = self.missing(d, stacked, {"code": "raw_image_missing", "lv": "v/b", "mount": None})
        self.assertIn("LOAD load --accept-empty v/b\n", out)
        self.assertNotIn("v/a", out)

    def test_an_fstab_line_is_told(self):
        d = layout([volume("v", "a")], {"v": [lv("a")]})
        self.assertNotIn("fstab", self.missing(d, {"code": "raw_image_missing", "lv": "v/a", "mount": None}))
        self.assertIn("lost.  The restored fstab still names it, for /data: make its filesystem",
                      self.missing(d, {"code": "raw_image_missing", "lv": "v/a", "mount": "/data"}))

    def test_looked_for_with_the_whole_load_before_the_plan(self):
        at = [self.TEXT.index(x) for x in ("LOAD+=(--accept-luks-defaults", "\nvolumes_missing\naccept_empty_words\n",
                                           '"${LOAD[@]}" --json >"$WORK/plan-keys.json"', "\naccept_empty_confirm\n")]
        self.assertEqual(at, sorted(at))
        self.assertNotIn("LOAD+=", self.TEXT[at[1]:])

    def test_nothing_missing_nothing_asked(self):
        out = self.missing(layout([volume("v", "a")], {"v": [lv("a")]}))
        self.assertIn("LOAD load\n", out)
        self.missing(layout())
        self.assertEqual(len((self.t / "calls").read_text().splitlines()), 1, "no plan without LVM")

    def test_a_scripts_y_is_not_for_a_volume_it_never_named(self):
        f = f"""set -uo pipefail
LOG=/dev/null REASON= ACCEPT=(sda3 v/a) MISSING=(v/a) ACC_HOW=(EMPTY EMPTY)
say() {{ echo "$*"; }}
die() {{ echo "DIED: $*"; exit 1; }}
{function(self.TEXT, "accept_empty_confirm")}
accept_empty_confirm; read -r e; echo "NEXT=$e"
"""
        def run(stdin, text=f):
            r = subprocess.run([BASH, "-c", text], input=stdin, capture_output=True, text=True, timeout=60)
            return r.returncode, r.stdout
        rc, out = run("y\nERASE\n")
        self.assertEqual(rc, 1)
        self.assertIn("not confirmed; nothing was changed", out)
        rc, out = run("y\ny\nERASE\n")
        self.assertIn("restoring with sda3 EMPTY, the files on them lost\n", out)
        self.assertIn("v/a come back empty\nNEXT=ERASE\n", out.replace("answer: y\n", ""))
        self.assertEqual(rc, 0)
        # Only the one the plan found, or only the one named: one question.
        for text in (f.replace("ACCEPT=(sda3 v/a)", "ACCEPT=(v/a)"), f.replace("MISSING=(v/a)", "MISSING=()")):
            self.assertIn("NEXT=ERASE\n", run("y\nERASE\n", text)[1])

    def test_the_list_skips_images(self):
        f = self.file("s.json", [snap(1), snap(2, "bko-raw", ["bko-unchecked"])])
        r = subprocess.run([BASH, "-c", function(self.TEXT, "snapshot_list") + f"snapshot_list {f}"], capture_output=True, text=True, timeout=60)
        self.assertEqual([l.split("\t")[0] for l in r.stdout.splitlines()], [snap(1)["id"]], r.stderr)

    def test_words_for_a_folder_and_a_volume(self):
        r = subprocess.run([BASH, "-c", function(self.TEXT, "left_words") + "left_words /home; left_words v/a; left_words /dev/vdb1; left_words /boot/efi"], capture_output=True, text=True, timeout=60)
        self.assertEqual(r.stdout, "This backup left out the contents of /home: it comes back as an empty folder.\n"
                                   "This backup doesn't have what is in v/a: it comes back EMPTY.\n"
                                   "This backup doesn't have what is on /dev/vdb1: the restore doesn't bring it back.\n"
                                   "This backup holds no files of /boot/efi: the restore puts only a boot loader in it.\n")


@unittest.skipUnless(BASH, "needs bash")
class Compare(Base):
    """meta_compare against load's rule for /.bko-holt."""

    BOTH = "raw_volumes=yes raw_partitions=yes"
    VOLS = "raw_volumes=yes raw_partitions=no"

    def compare(self, snapshot, tree, raw):
        def ls(names, root=""):
            return [{"path": root + n, "type": "dir" if n.endswith("raw") or n.endswith("bko-holt") or n.endswith("rawpart") else "file",
                     "mode": m, "uid": 0, "gid": 0, "size": 1, "mtime": "2026-12-22T10:00:00Z"} for n, m in sorted(names.items())]
        self.file("snap.ls", ls(snapshot))
        self.file("tree.ls", ls(tree, "/tgt/"))
        exe(self.t / "bin/rustic-bko", f'#!/bin/sh\ncase "$*" in *--recursive*) cat {self.t}/snap.ls ;; *) cat {self.t}/tree.ls ;; esac\n')
        exe(self.t / "bin/findmnt", "#!/bin/sh\nexit 1\n")
        r = subprocess.run([BASH, "-c", f'. {LIB}; PATH={self.t}/bin:$PATH LOG=/dev/null BIN={self.t}/bin; '
                            f'meta_compare r p s /tgt {self.t}/work "{raw}"'], capture_output=True, text=True, timeout=60)
        un = self.t / "work/compare-unexpected.txt"
        return r.returncode, un.read_text() if un.exists() else r.stdout + r.stderr

    SNAP = {".bko-holt": 1, ".bko-holt/raw": 1, ".bko-holt/raw/v.img": 1, ".bko-holt/system.json": 1, "etc": 1}

    def test_the_two_folders_come_back(self):
        tree = {".bko-holt": 1, ".bko-holt/raw": 1, "etc": 1}
        self.assertEqual(self.compare(self.SNAP, tree, self.VOLS), (0, ""))
        self.assertEqual(self.compare(self.SNAP, dict(tree, **{".bko-holt/raw": 2}), self.VOLS)[0], 1)
        # Load made none: the volumes were on a disk left out of the restore.
        self.assertEqual(self.compare(self.SNAP, {"etc": 1}, self.VOLS), (0, ""))
        self.assertEqual(self.compare(self.SNAP, {}, self.VOLS)[0], 1)

    def test_the_tools_own_files_never_do(self):
        for f in (".bko-holt/system.json", ".bko-holt/raw/v.img"):
            rc, un = self.compare(self.SNAP, {".bko-holt": 1, ".bko-holt/raw": 1, "etc": 1, f: 1}, self.VOLS)
            self.assertEqual(rc, 1)
            self.assertIn(f + ": restored, but it is a backup tool file", un)

    def test_rawpart_by_the_layout(self):
        s = dict(self.SNAP, **{".bko-holt/rawpart": 1})
        tree = {".bko-holt": 1, ".bko-holt/raw": 1, ".bko-holt/rawpart": 1, "etc": 1}
        self.assertEqual(self.compare(s, tree, self.VOLS)[0], 0)
        self.assertEqual(self.compare(s, tree, self.BOTH)[0], 1)

    def test_without_raw_volumes_as_before(self):
        for raw in ("", "raw_volumes=no raw_partitions=yes"):
            self.assertEqual(self.compare(self.SNAP, {"etc": 1}, raw), (0, ""))
            self.assertEqual(self.compare(self.SNAP, {".bko-holt": 1, "etc": 1}, raw)[0], 1)

    def test_the_restore_passes_it(self):
        self.assertIn('raw-of "$LAYOUT"', RESTORE.read_text())


@unittest.skipUnless(os.environ.get("BKO_TEST_RUSTIC"), "needs a rustic-bko in $BKO_TEST_RUSTIC")
class RealArchiver(Base):
    def rustic(self, *a, **kw):
        r = subprocess.run([os.environ["BKO_TEST_RUSTIC"], "-P", str(self.t / "p.toml"), "-r", str(self.t / "repo"), "--password-file",
                            str(self.t / "pw"), "--no-progress", "--no-cache", *map(str, a)], capture_output=True, timeout=120, **kw)
        self.assertEqual(r.returncode, 0, r.stderr.decode())
        return r.stdout

    def ids(self):
        out = []

        def walk(v):
            if isinstance(v, dict) and "tree" in v and "id" in v:
                out.append(v)
            else:
                for x in (v.values() if isinstance(v, dict) else v if isinstance(v, list) else []):
                    walk(x)
        walk(json.loads(self.rustic("snapshots", "--json")))
        return [s["id"] for s in sorted(out, key=lambda s: s["time"])]

    def image(self, data, *opts):
        self.rustic("backup", "-", *opts, "--label", "bko-raw", "--tag", "bko-unchecked", "--stdin-filename", "/.bko-holt/raw/v/a.img", input=data)

    def setUp(self):
        super().setUp()
        self.file("p.toml", "")
        self.file("pw", "x")
        self.rustic("init")

    def test_a_stopped_runs_empty_image_isnt_the_next_ones(self):
        data = os.urandom(3 << 20)
        self.image(b"", "--force")
        self.image(data, "--force")
        self.assertEqual(self.rustic("dump", self.ids()[-1] + ":/.bko-holt/raw/v/a.img"), data)

    def test_merged_with_the_tree_and_found_as_load_looks(self):
        data = os.urandom(1 << 20)
        src, raw = self.t / "src", self.t / "work/raw"
        (src / "etc").mkdir(parents=True)
        (src / "etc/fstab").write_text("x")
        self.rustic("backup", "--as-path", "/", "--tag", "bko-unchecked", "--add-file", f"/.bko-holt/system.json={self.file('sys.json', '{}')}", src)
        self.image(data, "--force")
        (raw / "v").mkdir(parents=True, mode=0o700)
        raw.chmod(0o700)
        (raw / "v/a.img.sha256").write_text(hashlib.sha256(data).hexdigest() + "  a.img\n")
        os.utime(raw, (1700000000, 1700000000))
        self.rustic("backup", "--force", "--label", "bko-raw", "--tag", "bko-unchecked", "--as-path", "/.bko-holt/raw", raw)
        self.rustic("merge", "--delete", "--tag", "bko-unchecked", *self.ids())
        one = self.ids()
        self.assertEqual(len(one), 1)
        ls = self.rustic("ls", "--json", "--long", "--recursive", one[0] + ":/.bko-holt")
        l = self.file("raw.tsv", f"volume\tv/a\t/.bko-holt/raw/v/a.img\t/d\t{1 << 20}\t{1 << 20}\t-\tno\tw\n")
        self.cli("raw-check", l, self.file("ls.json", ls.decode()))
        self.assertEqual(self.rustic("dump", one[0] + ":/.bko-holt/raw/v/a.img"), data)
        self.assertEqual(self.rustic("dump", one[0] + ":/etc/fstab"), b"x")
        self.assertEqual(self.rustic("dump", one[0] + ":/.bko-holt/system.json"), b"{}")
        self.assertEqual(json.loads(self.rustic("snapshots", "--json", one[0]).decode() or "[]") != [], True)
        node = {e["path"]: e for e in json.loads(ls)}["raw"]
        self.assertEqual(node["mode"] & 0o777, 0o700)
        self.assertTrue(node["mtime"].startswith("2023-11-1"), node)


if __name__ == "__main__":
    unittest.main()
