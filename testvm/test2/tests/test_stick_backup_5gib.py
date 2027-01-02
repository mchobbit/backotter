"""Where bko-stick-backup puts partition 4 (docs/design/stick-backup.md,
"Where partition 4 starts"; the user's decision, 2027-01-01): 5 GiB into the
stick, so that a bigger image can be written in front of the backups later.

The stick here is a sparse file with the superblocks an old btrfs leaves, never
a device: "/dev/$STICK" in the script's text becomes the file.  As in
test_stick_backup_p4.py, the script's "the stick's partitions" block runs with
the functions it calls, the real bko-stick-lib, and a fake for every tool that
could write to a disk.  sgdisk and mkfs.btrfs themselves run on the sparse file
where the machine has them."""

import os
import re
import shutil
import struct
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

from test_stick_backup_p4 import BASH, FAKED, LIB, SCRIPT, exe, function, partitions_block, system_tools

MIB, GIB = 1 << 20, 1 << 30
SB = (64 << 10, 64 * MIB, 256 * GIB)        # a btrfs's superblock and its mirrors
IMAGE_END = 1215 * MIB                      # where partition 3 ends: the 2026 images'
FIVE = 5 * GIB
CHUNKS = (21 * MIB, 29 * MIB)               # where mkfs.btrfs -m dup puts the chunk tree
SGDISK = shutil.which("sgdisk", path=os.environ.get("PATH", "") + ":/usr/sbin:/sbin")
MKFS_BTRFS = shutil.which("mkfs.btrfs", path=os.environ.get("PATH", "") + ":/usr/sbin:/sbin")
BTRFS = shutil.which("btrfs", path=os.environ.get("PATH", "") + ":/usr/sbin:/sbin")
BLKID_REAL = shutil.which("blkid", path=os.environ.get("PATH", "") + ":/usr/sbin:/sbin") if sys.platform == "linux" else None

WIPEFS_REAL = shutil.which("wipefs", path=os.environ.get("PATH", "") + ":/usr/sbin:/sbin") if sys.platform == "linux" else None
TRY_AGAIN = ("The stick is probably failing.  Try once more, perhaps in another USB port; if that fails too, "
             "use another stick for new backups")
FORGET = ("forget_olds", "clear_old", "still_there", "clear_marks")


def crc32c(data):
    crc = 0xffffffff
    for b in data:
        crc ^= b
        for _ in range(8):
            crc = crc >> 1 ^ (0x82f63b78 if crc & 1 else 0)
    return crc ^ 0xffffffff


BLKID = """#!{python}
# blkid -p [-O OFFSET] -s TYPE|LABEL -o value FILE, for btrfs and ext4.
import os, sys
a = sys.argv[1:]
open("{t}/calls", "a").write("blkid " + " ".join(a) + "\\n")
off = int(a[a.index("-O") + 1]) if "-O" in a else 0
tag, path = a[a.index("-s") + 1], a[-1]
if "-O" not in a:
    path = "{t}/p4." + tag
    if os.path.exists("{t}/blkid.rc"):
        sys.exit(int(open("{t}/blkid.rc").read()))
    if os.path.exists(path):
        print(open(path).read())
        sys.exit(0)
    sys.exit(2)
if os.path.exists("{t}/blkid.rc"):
    sys.exit(int(open("{t}/blkid.rc").read()))
with open(path, "rb") as f:
    f.seek(off + 65536)
    sb = f.read(4096)
    f.seek(off + 1024)
    ext = f.read(1024)
if sb[64:72] == b"_BHRfS_M":
    print("btrfs" if tag == "TYPE" else sb[0x12b:0x22b].split(b"\\0")[0].decode())
elif ext[56:58] == b"\\x53\\xef":
    print("ext4" if tag == "TYPE" else "")
else:
    sys.exit(2)
"""


@unittest.skipUnless(BASH, "needs bash")
class FirstFiveGiB(unittest.TestCase):

    def setUp(self):
        self.t = t = Path(tempfile.mkdtemp(prefix="bko-stick-backup-5gib-"))
        self.addCleanup(shutil.rmtree, t, True)
        self.disk = t / "stick.img"
        self.bin = b = t / "bin"
        b.mkdir()
        system_tools(t / "sysbin")
        os.symlink(sys.executable, b / "python3")
        for n in FAKED:
            exe(b / n, f'#!/bin/sh\necho "{n} $*" >>{t}/calls\nexit 1\n')
        exe(b / "blkid", BLKID.format(python=sys.executable, t=t))
        exe(b / "df", '#!/bin/sh\necho Avail\necho 7000000000\n')
        for n in ("sync", "mount", "btrfs"):
            exe(b / n, f'#!/bin/sh\necho "{n} $*" >>{t}/calls\n')
        for n in range(1, 5):
            (t / f"sys/class/block/sdz/sdz{n}").mkdir(parents=True)
            (t / f"sys/class/block/sdz/sdz{n}/partition").write_text(f"{n}\n")
        for n in ("work", "run", "bk"):
            (t / n).mkdir()

    # ---- the stick ---------------------------------------------------------------

    def stick(self, size, image_end=IMAGE_END, p4=None, name="BKOBACKUP", sector=512):
        """A stick of SIZE bytes, its image ending at IMAGE_END, partition 4 at P4 or none."""
        self.size, self.sector = size, sector
        with open(self.disk, "wb") as f:
            f.truncate(size)
        at = [(1, 64 * sector, 900 * MIB), (2, 901 * MIB, 4 * MIB), (3, 905 * MIB, image_end - 905 * MIB)]
        rows = [(n, s // sector, z // sector, "x") for n, s, z in at]
        with open(self.t / "p4.img", "wb") as f:
            f.truncate(size - p4 if p4 else MIB)
        if p4 is not None:
            rows.append((4, p4 // sector, (size - p4) // sector - 34, name))
        parts = ", ".join(f'{{"node": "/dev/sdz{n}", "start": {s}, "size": {z}, "type": "T", "uuid": "U{n}", "name": "{nm}"}}'
                          for n, s, z, nm in rows)
        (self.t / "table.json").write_text(f'{{"partitiontable": {{"label": "gpt", "partitions": [{parts}]}}}}')
        exe(self.bin / "sfdisk", f'#!/bin/sh\necho "sfdisk $*" >>{self.t}/calls\ncat {self.t}/table.json\n')
        exe(self.bin / "blockdev", f"""#!/bin/sh
echo "blockdev $*" >>{self.t}/calls
case "$1" in --getss) echo {sector} ;; --getsize64) echo {size} ;; esac
""")

    def put(self, at, data, to=None):
        with open(to or self.disk, "r+b") as f:
            f.seek(at)
            f.write(data)

    def get(self, at, n=4096):
        with open(self.disk, "rb") as f:
            f.seek(at)
            return f.read(n)

    def old_btrfs(self, at, label="BKOBACKUP", used=3 * GIB, mirrors=(0, 1, 2), to=None):
        """The superblocks of a btrfs that starts AT, those of MIRRORS that fit."""
        for m in mirrors:
            if at + SB[m] + 4096 > self.size:
                continue
            sb = bytearray(4096)
            sb[0x30:0x38] = SB[m].to_bytes(8, "little")
            sb[64:72] = b"_BHRfS_M"
            sb[0x78:0x80] = used.to_bytes(8, "little")
            sb[0x12b:0x12b + len(label)] = label.encode()
            # The chunk tree: 64 KiB into the system chunk, which has two copies, as mkfs.btrfs puts them.
            root = CHUNKS[0] + 65536
            sb[0x58:0x60], sb[0x94:0x98] = root.to_bytes(8, "little"), (16384).to_bytes(4, "little")
            item = bytes(8) + b"\xe4" + CHUNKS[0].to_bytes(8, "little") + (8 * MIB).to_bytes(8, "little") + bytes(36) + b"\2\0\0\0"
            item += b"".join(bytes(8) + c.to_bytes(8, "little") + bytes(16) for c in CHUNKS)
            sb[0xa0:0xa4] = len(item).to_bytes(4, "little")
            sb[0x32b:0x32b + len(item)] = item
            sb[:4] = crc32c(sb[32:]).to_bytes(4, "little")
            self.put(at + SB[m], sb, to)
        for c in CHUNKS:
            self.put(at + c + 65536, bytes(0x30) + (CHUNKS[0] + 65536).to_bytes(8, "little") + bytes(45), to)

    def bad_spots(self, *spots, write=()):
        """Reads of the bytes at SPOTS fail, and writes to those at WRITE, in the script's Python."""
        d = self.t / "faulty"
        d.mkdir(exist_ok=True)
        (d / "sitecustomize.py").write_text(f"""import errno, os
pread, pwrite = os.pread, os.pwrite
def r(fd, n, at):
    if any(at <= b < at + n for b in {spots!r}):
        raise OSError(errno.EIO, "Input/output error")
    return pread(fd, n, at)
def w(fd, data, at):
    if any(at <= b < at + len(data) for b in {tuple(write)!r}):
        raise OSError(errno.EIO, "Input/output error")
    return pwrite(fd, data, at)
os.pread, os.pwrite = r, w
""")
        (self.bin / "python3").unlink()
        exe(self.bin / "python3", f'#!/bin/sh\nPYTHONDONTWRITEBYTECODE=1 PYTHONPATH={d} exec {sys.executable} "$@"\n')

    def old_gpt(self, p4, name="BKOBACKUP"):
        """The grown stick's own GPT backup at its end, which lists a partition 4 at P4."""
        ss = self.sector
        head, entries = bytearray(ss), bytearray(128 * 128)
        head[:8] = b"EFI PART"
        table = self.size - ss - len(entries)
        head[72:80] = (table // ss).to_bytes(8, "little")
        head[80:84], head[84:88] = (128).to_bytes(4, "little"), (128).to_bytes(4, "little")
        e = 3 * 128
        entries[e:e + 16] = b"T" * 16
        entries[e + 32:e + 40] = (p4 // ss).to_bytes(8, "little")
        entries[e + 40:e + 48] = (table // ss - 1).to_bytes(8, "little")
        entries[e + 56:e + 56 + 2 * len(name)] = name.encode("utf-16-le")
        self.put(table, entries)
        self.put(self.size - ss, head)

    # ---- the script --------------------------------------------------------------

    def sh(self, body, wipe="no", funcs=()):
        head, block_funcs, _ = partitions_block()
        t, text = self.t, SCRIPT.read_text()
        script = f"""set -uo pipefail
. {LIB}
{head}RUN={t}/run WORK={t}/work BK={t}/bk CFG={t}/cfg SRC={t}/src
LOG=$WORK/run.log LOGDIR=$WORK STEP=starting REASON=
STICK=sdz cfg_no=3 WIPE={wipe} STICK_ID=S1
release_store_mounts() {{ :; }}
{block_funcs}{''.join(function(text, n) for n in funcs)}part_dev() {{ echo {t}/p4.img; }}
{body}
"""
        script = re.sub(r"/dev/\$STICK\b", str(self.disk), script).replace("/sys/", f"{t}/sys/")
        exe(t / "block.sh", script)
        (t / "calls").unlink(missing_ok=True)
        env = {"PATH": f"{self.bin}:{t}/sysbin", "LC_ALL": "C", "TMPDIR": str(t)}
        r = subprocess.run([BASH, str(t / "block.sh")], capture_output=True, text=True, timeout=120, env=env,
                           stdin=subprocess.DEVNULL)
        self.assertEqual(r.stderr, "")
        return r

    def block(self, wipe="no", more="", funcs=()):
        """The partitions block, then what it settled on."""
        return self.sh(partitions_block()[2] +
                       'echo "PAST first=$((first * SECTOR)) room=$room new=$NEW_PART half=$HALF olds=${#OLDS[@]}"\n' + more, wipe, funcs)

    def passes(self, want, **kw):
        r = self.block(**kw)
        self.assertEqual(r.returncode, 0, r.stdout)
        self.assertIn(f"PAST {want}", r.stdout)
        return r.stdout

    def refused(self, **kw):
        """The refusal; nothing but reads were run."""
        r = self.block(**kw)
        self.assertEqual(r.returncode, 1, r.stdout)
        self.assertNotIn("PAST", r.stdout)
        calls = (self.t / "calls").read_text().splitlines()
        self.assertEqual([c for c in calls if not c.startswith(("sfdisk -J", "blockdev --get", "blkid -p", "sync", "mount -t btrfs -o ro,"))], [])
        return r.stdout.split("STOPPED: ", 1)[1]

    # ---- a new partition 4 -------------------------------------------------------

    def test_it_starts_at_5_gib(self):
        self.stick(64 * GIB)
        out = self.passes(f"first={FIVE} room={59 * GIB - MIB} new=yes half= olds=0")
        self.assertIn(f"it would start 5 GiB into the stick, with {59 * 1024 - 1} MiB from there to the stick's end", out)

    def test_4096_byte_sectors(self):
        self.stick(64 * GIB, sector=4096)
        self.passes(f"first={FIVE} room={59 * GIB - 8 * MIB} new=yes half= olds=0")
        # Past 5 GiB, on a MiB that isn't one of sgdisk's 2048 sectors of 4096 bytes.
        self.stick(64 * GIB, image_end=FIVE + 2 * MIB + 4096, sector=4096)
        self.passes(f"first={FIVE + 3 * MIB} ")

    def test_an_image_that_ends_at_or_past_5_gib(self):
        self.stick(64 * GIB, image_end=FIVE)
        self.passes(f"first={FIVE} ")
        self.stick(64 * GIB, image_end=FIVE + 512)
        out = self.passes(f"first={FIVE + MIB} room={59 * GIB - 2 * MIB} new=yes")
        self.assertIn("right after the image, which ends past 5 GiB", out)

    def test_a_stick_too_small(self):
        for size in (4 * GIB, FIVE, FIVE + 200 * MIB):
            with self.subTest(size=size):
                self.stick(size)
                why = self.refused()
                left = max(size - FIVE - MIB, 0) // MIB
                self.assertIn("the stick hasn't room: backups start 5 GiB into the stick", why)
                self.assertIn(f"has {left} MiB after it.  Use a bigger stick (16 GB or more)", why)
        # No option gets past it: there is no partition to make.
        self.stick(4 * GIB)
        self.assertIn("hasn't room", self.refused(wipe="yes"))
        self.stick(FIVE + 300 * MIB)
        self.passes(f"first={FIVE} room={299 * MIB} ")

    def test_old_backups_come_before_the_size(self):
        self.stick(4 * GIB)
        self.old_btrfs(IMAGE_END)
        self.assertIn("OLD BACKUPS ARE STILL ON THE STICK", self.refused())

    def test_the_estimates_refusal_names_the_5_gib(self):
        # An 8 GB stick: 2.4 GiB after the first 5, and the estimate alone is 4 and more.
        room = ("candidates() { : >$WORK/candidates.txt; }\nexcl_bytes() { echo 0; }\nexcl_text() { :; }\n"
                "MENU= FITS=() RAWS=() RAW_ALL=0 RAW_NEW=0 EXCL=() PREV=(); used=$GIB; check_room\n")
        self.stick(8_000_000_000 // MIB * MIB)
        r = self.block(more=room, funcs=("estimate", "check_room"))
        self.assertEqual(r.returncode, 1, r.stdout)
        why = r.stdout.split("STOPPED: ", 1)[1]
        self.assertIn("the stick hasn't room: the estimate is 5222 MiB, and it has 2508 MiB (backups start 5 GiB into the stick: "
                      "the space before that is kept for the rescue system)", why)
        # A stick with its partition 4: the room is that partition's, nothing to say of 5 GiB.
        self.stick(64 * GIB, p4=IMAGE_END)
        r = self.block(more="room=0\n" + room, funcs=("estimate", "check_room"))
        self.assertEqual(r.returncode, 1, r.stdout)
        self.assertNotIn("5 GiB into the stick", r.stdout)

    # ---- a partition 4 that is there ---------------------------------------------

    def p4(self, **tags):
        for n in ("TYPE", "LABEL"):
            (self.t / f"p4.{n}").unlink(missing_ok=True)
            if n in tags:
                (self.t / f"p4.{n}").write_text(tags[n])

    def test_a_used_stick_keeps_its_partition_4_wherever_it_starts(self):
        (self.t / "bk/backotter-backup.json").write_text('{"stick_id": "S1"}')
        for at in (IMAGE_END, FIVE, 16 * GIB):
            with self.subTest(at=at):
                self.stick(64 * GIB, p4=at)
                self.p4(TYPE="btrfs", LABEL="BKOBACKUP")
                out = self.passes(f"first={FIVE} room=7000000000 new=no half= olds=0")
                self.assertIn("is this stick's: 6675 MiB free", out)
        # An image that was bigger than the 5 GiB, and its partition 4.
        self.stick(64 * GIB, image_end=6 * GIB, p4=6 * GIB)
        self.passes("first=%d room=7000000000 new=no" % (6 * GIB))

    def test_a_stopped_first_runs_partition_is_finished_at_both_places(self):
        for at in (IMAGE_END, FIVE):
            with self.subTest(at=at):
                self.stick(64 * GIB, p4=at)
                self.p4()
                size = (64 * GIB - at) // 512 - 34
                self.passes(f"first={FIVE} room={(size - 2048) * 512} new=no half=nofs olds=0")
                self.p4(TYPE="btrfs", LABEL="BKOBACKUP")
                self.passes(f"first={FIVE} room=7000000000 new=no half=empty olds=0")

    def test_anywhere_else_it_is_left_alone(self):
        self.stick(64 * GIB, p4=3 * GIB)
        self.p4()
        self.assertIn("holds no filesystem labelled '', not a btrfs labelled BKOBACKUP: this leaves it alone", self.refused())
        self.p4(TYPE="btrfs", LABEL="BKOBACKUP")
        self.assertIn("isn't provably bko-stick-backup's", self.refused())

    # ---- old backups under an image written again --------------------------------

    def test_old_backups_at_both_places_are_found(self):
        for at in (IMAGE_END, FIVE):
            with self.subTest(at=at):
                self.stick(64 * GIB)
                self.old_btrfs(at)
                why = self.refused()
                self.assertIn(f"(labelled BKOBACKUP) at byte {at}, which the stick's partition table no longer lists (was the image", why)
                self.assertIn("OLD BACKUPS ARE STILL ON THE STICK", why)
                self.assertIn(f"mount -o ro,offset={at} ", why)
                self.assertIn("To overwrite it, run again with --wipe-old-backups", why)
                self.assertNotIn("It also holds", why)

    def test_only_the_mirror_is_left(self):
        # The image's tail over the first superblock; a smaller image's partition 4, just
        # before the end of this one; and a tail over the superblock at 5 GiB.
        for at in (IMAGE_END, IMAGE_END - 12 * MIB, FIVE):
            with self.subTest(at=at):
                self.stick(64 * GIB)
                self.old_btrfs(at, mirrors=(1,))
                why = self.refused()
                self.assertIn(f"at byte {at}, which the stick's partition table no longer lists", why)
                self.assertIn("can perhaps be read through the superblock's mirror.  How much is lost isn't known" if at >= IMAGE_END else
                              "can most likely be read through the superblock's mirror", why)
                self.assertRegex(why, r"To copy its files off first \(this writes nothing to the stick\): mkdir -p DIR && "
                                      rf"l=\$\(losetup -r -f --show -o {at} \S+\) && btrfs restore( -i)? -u 1 \$l DIR, with DIR .* that has 3 GiB free")

    def test_the_search_still_reaches_4_gib_past_the_image_and_past_5_gib(self):
        for at in (IMAGE_END + 100 * MIB, IMAGE_END + 4 * GIB - MIB, FIVE + 4 * GIB - MIB):
            with self.subTest(at=at):
                self.stick(64 * GIB)
                self.old_btrfs(at)
                self.assertIn(f"at byte {at}, ", self.refused())

    def test_an_image_bigger_than_the_old_one(self):
        # Partition 3 now ends 2 GiB past the old partition 4's start: its superblocks at
        # 64 KiB and 64 MiB are under the image.  On a big stick the third is left.
        self.stick(300 * GIB, image_end=IMAGE_END + 2 * GIB)
        self.old_btrfs(IMAGE_END)
        why = self.refused()
        self.assertIn(f"at byte {IMAGE_END}, ", why)
        self.assertIn("over its first 2048 MiB", why)
        self.assertIn("btrfs can't open it any more", why)
        # On a small one only the partition table at the stick's end tells.
        self.stick(64 * GIB, image_end=IMAGE_END + 2 * GIB)
        self.old_btrfs(IMAGE_END, mirrors=())
        self.old_gpt(IMAGE_END)
        why = self.refused()
        self.assertIn(f"(named BKOBACKUP) at byte {IMAGE_END}, which only the old partition table at the stick's end still lists", why)
        self.assertIn("Parts of the OLD BACKUPS may still be on the stick", why)
        self.passes(f"first={FIVE} room={59 * GIB - MIB} new=yes half= olds=1", wipe="yes")
        # So for backups at 5 GiB, under an image that ends past that.
        self.stick(64 * GIB, image_end=6 * GIB)
        self.old_gpt(FIVE)
        self.assertIn(f"at byte {FIVE}, which only the old partition table", self.refused())
        self.stick(64 * GIB, image_end=FIVE + 20 * MIB)
        self.old_btrfs(FIVE, mirrors=(1,))
        self.assertIn(f"at byte {FIVE}, which the stick's partition table no longer lists: an image was written", self.refused())

    def test_the_old_table_alone_names_no_backups_that_never_were(self):
        # A first run stopped before the format (or bs1-d7's emptied partition), then the
        # image again: a superblock place the image can't have reached is blank.
        for at in (IMAGE_END, FIVE):
            self.stick(64 * GIB)
            self.old_gpt(at)
            self.passes(f"first={FIVE} room={59 * GIB - MIB} new=yes half= olds=0")
        # Not blank: a bigger image was there in between, and took the superblocks.
        self.put(FIVE + SB[1], b"squashfs")
        self.assertIn(f"(named BKOBACKUP) at byte {FIVE}, which only the old partition table", self.refused())
        # Another name isn't bko-stick-backup's; what the old table lists is told once.
        self.stick(64 * GIB, image_end=3 * GIB)
        self.old_gpt(IMAGE_END, "DATA")
        self.passes(f"first={FIVE} room={59 * GIB - MIB} new=yes half= olds=0")
        self.stick(64 * GIB)
        self.old_btrfs(FIVE)
        self.old_gpt(FIVE)
        self.assertNotIn("It also holds", self.refused())

    def test_the_old_table_tells_unless_a_place_the_image_did_not_reach_is_blank(self):
        # The image ends where the second superblock was, or a little before it, its tail over it.
        for end in (IMAGE_END + 64 * MIB, IMAGE_END + 64 * MIB + 4096, IMAGE_END + 64 * MIB - 4096, IMAGE_END + 63 * MIB + 4096):
            with self.subTest(end=end):
                self.stick(64 * GIB, image_end=end)
                self.old_gpt(IMAGE_END)
                self.assertIn(f"at byte {IMAGE_END}, which only the old partition table", self.refused())
                self.passes(f"first={FIVE} ", wipe="yes")
        # The image's own GPT backup tells where its tail ends.
        self.stick(64 * GIB, image_end=IMAGE_END + 50 * MIB)
        self.old_gpt(IMAGE_END)
        self.passes(f"first={FIVE} ")
        self.put(512, b"EFI PART" + bytes(24) + ((IMAGE_END + 64 * MIB) // 512).to_bytes(8, "little"))
        self.assertIn(f"at byte {IMAGE_END}, which only the old partition table", self.refused())

    def test_the_old_table_leads_to_backups_anywhere(self):
        for at in (16 * GIB, 16 * GIB + 512, 40 * GIB):
            for mirrors in ((0, 1), (1,)):
                with self.subTest(at=at, mirrors=mirrors):
                    self.stick(64 * GIB)
                    self.old_gpt(at)
                    self.old_btrfs(at, mirrors=mirrors)
                    self.assertIn(f"(labelled BKOBACKUP) at byte {at}, which the stick's partition table no longer lists", self.refused())
        # Whatever the partition is named; and both superblocks lost, the name is enough.
        self.stick(64 * GIB)
        self.old_gpt(16 * GIB, "DATA")
        self.old_btrfs(16 * GIB)
        self.assertIn(f"at byte {16 * GIB}, ", self.refused())
        self.stick(64 * GIB)
        self.old_gpt(16 * GIB)
        self.put(16 * GIB + SB[0], b"junk")
        self.assertIn(f"at byte {16 * GIB}, which only the old", self.refused())

    def test_the_words_go_by_how_much_is_lost(self):
        # The image's end over the first LOST bytes of it: the chunk tree's copies are at 21 and 29 MiB.
        for lost, want, command in ((12, "can most likely be read through", True), (20, "can perhaps be read through", True),
                                    (28, "can perhaps be read through", True), (38, "btrfs can't open it any more", False),
                                    (60, "btrfs can't open it any more", False)):
            with self.subTest(lost=lost):
                self.stick(64 * GIB)
                self.old_btrfs(IMAGE_END - lost * MIB, mirrors=(1,))
                why = self.refused()
                self.assertIn(f"over its first {lost} MiB", why)
                self.assertIn(want, why)
                self.assertEqual(f"btrfs restore{'' if lost == 12 else ' -i'} -u 1 " in why, command)
                self.assertEqual("STILL ON THE STICK" in why, lost == 12)
        # Lost to an earlier, bigger image: what is there decides, not this image's end.
        self.stick(64 * GIB)
        self.old_btrfs(FIVE, mirrors=(1,))
        for c in CHUNKS:
            self.put(FIVE + c + 65536, bytes(4096))
        self.assertIn("btrfs can't open it any more", self.refused())

    def test_a_damaged_first_superblock(self):
        # Its magic is there, its checksum is wrong: mount would fail.
        for at in (IMAGE_END, FIVE):
            with self.subTest(at=at):
                self.stick(64 * GIB)
                self.old_btrfs(at)
                self.put(at + SB[0] + 0x200, b"\xa5\x5a")
                why = self.refused()
                self.assertNotIn("mount -o ro", why)
                self.assertIn("(was the image written to it again?).  Its first superblock is lost or damaged.  "
                              "The OLD BACKUPS ARE STILL ON THE STICK, and can most likely be read through the superblock's mirror", why)
                self.assertIn("btrfs restore -u 1 $l DIR", why)
                # The mirror damaged too, or none: nothing opens it.
                for mirror in (b"\x5a\xa5", bytes(4096)):
                    self.put(at + SB[1] + (0x200 if len(mirror) == 2 else 0), mirror)
                    why = self.refused()
                    self.assertIn("Its superblocks are damaged, and btrfs can't open it any more.  Parts of the OLD BACKUPS may still be", why)
                    self.assertIn("No command can copy its files off", why)
                    self.assertNotIn("btrfs restore", why)
                self.passes(f"first={FIVE} ", wipe="yes", more="forget_olds\n", funcs=FORGET)
                self.passes(f"first={FIVE} room={59 * GIB - MIB} new=yes half= olds=0")
        # One without the label, which isn't backups for certain.
        self.stick(64 * GIB)
        self.old_btrfs(FIVE, label="photos")
        self.put(FIVE + SB[0] + 0x200, b"\xa5\x5a")
        self.assertIn("whose first superblock is lost or damaged (was the image written over it?), but not its mirror.  Its files can most likely", self.refused())
        # A checksum of a kind this can't work out is taken for right.
        self.stick(64 * GIB)
        self.old_btrfs(FIVE)
        self.put(FIVE + SB[0] + 0xc4, b"\2")
        self.assertIn(f"mount -o ro,offset={FIVE} ", self.refused())

    def test_a_damaged_superblocks_pointers_lead_nowhere(self):
        # A chunk tree copy at an offset no disk has, in the only superblock left.
        stripe = 0x32b + 17 + 48 + 8
        for what, kind, want in (("its checksum wrong", 0, "Its superblocks are damaged, and btrfs can't open it"),
                                 ("its checksum of a kind not checked", 2, "btrfs can't open it any more")):
            with self.subTest(what=what):
                def damaged(at, to=None):
                    self.old_btrfs(at, mirrors=(1,), to=to)
                    self.put(at + SB[1] + 0xc4, bytes([kind]), to)
                    for n in range(2):
                        self.put(at + SB[1] + stripe + 32 * n, b"\xff" * 8, to)
                self.stick(64 * GIB)
                damaged(FIVE)
                self.assertIn(want, self.refused())
                self.passes(f"first={FIVE} ", wipe="yes", more="forget_olds\n", funcs=FORGET)
                self.passes(f"first={FIVE} room={59 * GIB - MIB} new=yes half= olds=0")
                # In a partition 4 that looks empty.
                self.stick(64 * GIB, p4=FIVE)
                self.p4()
                damaged(0, self.t / "p4.img")
                self.assertIn("ask somebody who recovers data", self.refused())
        # The old table's own numbers, which have no checksum here either.
        for field in (slice(32, 40), slice(40, 48)):
            self.stick(64 * GIB)
            self.old_gpt(FIVE)
            at = 64 * GIB - 512 - 128 * 128 + 3 * 128
            self.put(at + field.start, b"\xff" * 8)
            self.passes(f"first={FIVE} ")
        self.stick(64 * GIB)
        self.old_gpt(FIVE)
        self.put(64 * GIB - 512 + 72, b"\xff" * 8)
        self.passes(f"first={FIVE} ")

    def test_an_earlier_bigger_image_may_have_taken_more(self):
        def made(tail, chunks=CHUNKS):
            self.stick(64 * GIB)
            self.old_btrfs(IMAGE_END, mirrors=(1,))
            self.put(512, b"EFI PART" + bytes(24) + ((IMAGE_END + tail) // 512).to_bytes(8, "little"))
            for c in set(CHUNKS) - set(chunks):
                self.put(IMAGE_END + c + 65536, bytes(4096))
            return self.refused()
        # This image took the first superblock: no sign of another.
        self.assertIn("The OLD BACKUPS ARE STILL ON THE STICK, and can most likely be read", made(MIB))
        # This one didn't, or the chunk tree's first copy is gone too, far past its end.
        for tail, chunks in ((32 << 10, CHUNKS), (MIB, CHUNKS[1:])):
            why = made(tail, chunks)
            self.assertIn("The OLD BACKUPS ARE STILL ON THE STICK, at least in part, and can perhaps be read through the superblock's mirror", why)
            self.assertIn("an earlier, bigger image may have been written over more of it than this one", why)
            self.assertIn("btrfs restore -i -u 1 ", why)

    # ---- what can't be read ------------------------------------------------------

    def test_a_read_error_in_the_search_stops_it(self):
        for what, at in (("the old table's header", 64 * GIB - 512), ("the old table", 64 * GIB - 512 - 128 * 128 + 384),
                         ("a superblock's place", FIVE + SB[0]), ("its mirror's place", FIVE + SB[1]),
                         ("where blkid looks", IMAGE_END + 1024), ("the image's own GPT", 512),
                         ("a place of no other interest", 3 * GIB + SB[0])):
            for wipe in ("no", "yes"):
                with self.subTest(what=what, wipe=wipe):
                    self.stick(64 * GIB)
                    self.old_gpt(FIVE)
                    self.bad_spots(at)
                    why = self.refused(wipe=wipe)
                    self.assertIn("the stick can't be read near byte ", why)
                    self.assertIn("can't tell whether older backups are there", why)
                    self.assertIn(f"also with --wipe-old-backups.  {TRY_AGAIN}", why)
        # What is found is told all the same.  A bad spot nothing looks at stops nothing.
        self.stick(64 * GIB)
        self.old_btrfs(FIVE)
        self.bad_spots(3 * GIB + SB[0])
        self.assertIn(f"But the stick holds an earlier bko-stick-backup partition's btrfs (labelled BKOBACKUP) at byte {FIVE}", self.refused())
        self.stick(64 * GIB)
        self.bad_spots(3 * GIB + 300000)
        self.passes(f"first={FIVE} ")

    def test_blkids_own_failures(self):
        self.stick(64 * GIB)
        (self.t / "blkid.rc").write_text("4")
        for wipe in ("no", "yes"):
            why = self.refused(wipe=wipe)
            self.assertIn("blkid ends with status 4", why)
            self.assertIn(TRY_AGAIN, why)
        (self.t / "blkid.rc").write_text("8")       # more than one file system's signs
        self.assertIn(f"a file system (unclear) at byte {FIVE}, where partition 4 would go", self.refused())
        self.passes(f"first={FIVE} room={59 * GIB - MIB} new=yes half= olds=2", wipe="yes")

    def test_a_partition_4_that_looks_empty_may_hold_backups(self):
        for at in (IMAGE_END, FIVE):
            for mirrors in ((1,), (2,), (1, 2), (0,)):      # (0: blkid sees nothing in a damaged one)
                for wipe in ("no", "yes"):
                    with self.subTest(at=at, mirrors=mirrors, wipe=wipe):
                        self.stick(300 * GIB, p4=at)
                        self.p4()
                        self.old_btrfs(0, mirrors=mirrors, to=self.t / "p4.img")
                        why = self.refused(wipe=wipe)
                        self.assertIn("holds a btrfs whose first superblock is damaged.  There may be BACKUPS on it, so this doesn't format it", why)
                        self.assertIn("write the image to the stick again (with another tool than bko-backup stick write, which "
                                      "refuses a stick that holds backups), and then run this with --wipe-old-backups", why)
                        self.assertNotIn("USB port", why)
                        self.assertEqual(f"btrfs restore -u {mirrors[0]} {self.t}/p4.img DIR" in why, mirrors != (0,))
                        self.assertEqual(f"Once they are copied, this may repair it: btrfs rescue super-recover {self.t}/p4.img" in why, mirrors != (0,))
                        self.assertEqual("no command can copy its files off: if you need them, stop here, and ask somebody who recovers data" in why,
                                         mirrors == (0,))
            for spot in (1024, *SB):
                with self.subTest(at=at, spot=spot):
                    self.stick(300 * GIB, p4=at)
                    self.p4()
                    self.bad_spots(spot)
                    why = self.refused()
                    self.assertIn(f"so this can't tell whether it holds backups, and doesn't format it.  {TRY_AGAIN}", why)
                    self.assertNotIn("--wipe-old-backups", why)
            # No mirror that opens it: a wrong checksum, or no chunk tree.
            for what, spots in (("checksum", [SB[1] + 0x200, SB[2] + 0x200]), ("chunk tree", [c + 65536 + 0x30 for c in CHUNKS])):
                with self.subTest(at=at, what=what):
                    self.bad_spots()
                    self.stick(300 * GIB, p4=at)
                    self.p4()
                    self.old_btrfs(0, mirrors=(1, 2), to=self.t / "p4.img")
                    for spot in spots:
                        self.put(spot, b"\xa5\x5a", to=self.t / "p4.img")
                    why = self.refused()
                    self.assertIn("ask somebody who recovers data", why)
                    self.assertNotIn("btrfs re", why)
            # A bad spot where the first superblock was: the mirror still tells, and nothing is to be written.
            self.stick(300 * GIB, p4=at)
            self.p4()
            self.old_btrfs(0, to=self.t / "p4.img")
            self.bad_spots(SB[0])
            why = self.refused()
            self.assertIn(f"btrfs restore -u 1 {self.t}/p4.img DIR", why)
            self.assertIn(TRY_AGAIN, why)
            self.assertNotIn("--wipe-old-backups", why)
            self.assertNotIn("super-recover", why)
            self.bad_spots()
            for rc in (4, 8):
                with self.subTest(at=at, rc=rc):
                    self.stick(300 * GIB, p4=at)
                    (self.t / "blkid.rc").write_text(str(rc))
                    why = self.refused()
                    self.assertRegex(why, rf"blkid ends with status {rc}(: signs of more than one file system)?\).  It may hold older backups")
                    self.assertEqual((TRY_AGAIN in why, "--wipe-old-backups" in why), (rc == 4, rc == 8))
                    (self.t / "blkid.rc").unlink()
        # Something old and unrelated in it, no superblock: a stopped run's, as before.
        self.stick(64 * GIB, p4=FIVE)
        self.put(SB[1], b"photos" * 99, to=self.t / "p4.img")
        self.passes(f"first={FIVE} room={59 * GIB - 34 * 512 - MIB} new=no half=nofs olds=0")

    def test_other_file_systems(self):
        for at, place in ((IMAGE_END, "after the image's partitions"), (FIVE, "where partition 4 would go")):
            with self.subTest(at=at):
                self.stick(64 * GIB)
                self.put(at + 1024 + 56, b"\x53\xef")
                self.assertIn(f"the stick holds a file system (ext4) at byte {at}, {place}.", self.refused())
        # A btrfs from before the stick was a BackOtter stick, by its mirror at 256 GiB
        # alone: not backups, and no reason to stop.
        self.stick(300 * GIB)
        self.old_btrfs(MIB, label="photos", mirrors=(2,))
        self.passes(f"first={FIVE} room={295 * GIB - MIB} new=yes half= olds=0")

    def test_all_of_them_are_named(self):
        self.stick(64 * GIB)
        self.old_btrfs(IMAGE_END)
        self.old_btrfs(FIVE)
        why = self.refused()
        self.assertEqual(why.count("OLD BACKUPS ARE STILL ON THE STICK"), 2)
        for at in (IMAGE_END, FIVE):
            self.assertIn(f"mount -o ro,offset={at} ", why)
        self.assertIn("To overwrite them all, run again", why)

    def test_a_failed_search_stops_it(self):
        self.stick(64 * GIB)
        r = self.sh("python3() { return 1; }\nSECTOR=512 total=$((64 * GIB / 512))\nprobe_old 10485760 2488320 2488320\necho PAST\n")
        self.assertEqual(r.returncode, 1)
        self.assertIn("STOPPED: can't look for older backups", r.stdout)

    # ---- --wipe-old-backups -------------------------------------------------------

    def wipe(self, olds, image_end=IMAGE_END, sector=512):
        """forget_olds alone, on OLDS."""
        rows = " ".join(f'"{at} {what} - 0 0 ok 0"' for at, what in olds)
        return self.sh(f"SECTOR={sector} total={self.size // sector} last_end={image_end // sector}\nOLDS=({rows})\nforget_olds\necho CLEARED\n",
                       wipe="yes", funcs=FORGET)

    def test_wiped_backups_arent_found_again(self):
        # Partition 4 starts past an older one's superblocks, so mkfs.btrfs leaves those.
        self.stick(300 * GIB)
        self.old_btrfs(IMAGE_END)
        self.old_btrfs(IMAGE_END - 20 * MIB, mirrors=(0, 1))    # its first one: the image's bytes now
        under = self.get(IMAGE_END - 20 * MIB + SB[0])
        self.passes(f"first={FIVE} room={295 * GIB - MIB} new=yes half= olds=2", wipe="yes",
                    more="forget_olds\n", funcs=FORGET)
        for m in SB:
            self.assertEqual(self.get(IMAGE_END + m), bytes(4096))
        self.assertEqual(self.get(IMAGE_END - 20 * MIB + SB[0]), under, "a byte of the image's partitions was written")
        self.passes(f"first={FIVE} room={295 * GIB - MIB} new=yes half= olds=0")

    def test_any_other_file_system_is_cleared_too(self):
        for at in (IMAGE_END, FIVE):
            with self.subTest(at=at):
                self.stick(64 * GIB)
                self.put(IMAGE_END - 4096, b"i" * 4096)
                self.put(at + 1024 + 56, b"\x53\xef")
                self.put(at + MIB, b"next")
                self.passes(f"first={FIVE} room={59 * GIB - MIB} new=yes half= olds=1", wipe="yes",
                            more="forget_olds\n", funcs=FORGET)
                self.assertEqual(self.get(at, MIB), bytes(MIB))
                self.assertEqual(self.get(at + MIB, 4), b"next")
                self.assertEqual(self.get(IMAGE_END - 4096), b"i" * 4096, "a byte of the image's partitions was written")
                self.passes(f"first={FIVE} room={59 * GIB - MIB} new=yes half= olds=0")
        # The image's tail, past its partitions (its GPT's backup), stays: the table is not written yet.
        self.stick(64 * GIB)
        self.put(512, b"EFI PART" + bytes(24) + (IMAGE_END // 512 + 400).to_bytes(8, "little"))
        self.put(IMAGE_END, b"t" * 401 * 512 + b"old")
        self.assertIn("CLEARED", self.wipe([(IMAGE_END, "xfs")]).stdout)
        self.assertEqual(self.get(IMAGE_END, 401 * 512 + 3), b"t" * 401 * 512 + bytes(3))
        # Still seen after that: stopped.
        self.put(IMAGE_END + 1024 + 56, b"\x53\xef")
        r = self.wipe([(IMAGE_END, "ext4")])
        self.assertEqual(r.returncode, 0, r.stdout)
        self.assertIn("blkid still sees an old signature (ext4)", r.stdout)
        # A btrfs, though, stops it.
        exe(self.bin / "blkid", "#!/bin/sh\necho btrfs\n")
        r = self.wipe([(IMAGE_END, "btrfs")])
        self.assertEqual(r.returncode, 1)
        self.assertIn("is still found after it was cleared.  The stick's partition table is as it was", r.stdout)
        exe(self.bin / "blkid", "#!/bin/sh\nexit 4\n")
        r = self.wipe([(IMAGE_END, "btrfs")])
        self.assertEqual(r.returncode, 1)
        self.assertIn(f"blkid ends with status 4 at byte {IMAGE_END}).  The stick's partition table is as it was.  {TRY_AGAIN}", r.stdout)

    def raid(self, size=1):
        """What Linux RAID metadata 0.90 leaves near the stick's end.  Returns its place."""
        at = self.size // 65536 * 65536 - 65536
        sb = struct.pack("<16I", 0xa92b4efc, 0, 90, 0, 0, 0x11223344, 1700000000, 1, size, 2, 2, 0, 0, 1, 2, 3)
        self.put(at, sb)
        return at

    @unittest.skipUnless(BLKID_REAL and WIPEFS_REAL, "needs util-linux's blkid and wipefs")
    def test_a_raids_signature_at_the_sticks_end_goes_too(self):
        for n, real in (("blkid", BLKID_REAL), ("wipefs", WIPEFS_REAL)):
            (self.bin / n).unlink()
            os.symlink(real, self.bin / n)
        for what in ("alone", "with a btrfs"):
            with self.subTest(what=what):
                self.stick(64 * GIB)
                # The image's own signatures, which stay: an ISO9660's, and its GPT's.
                iso, gpt = b"\1CD001\1" + bytes(120), b"EFI PART" + bytes(24) + (IMAGE_END // 512 + 400).to_bytes(8, "little")
                self.put(32768, iso)
                self.put(512, gpt)
                self.old_gpt(FIVE, "DATA")
                end = self.get(self.size - 33 * 512, 33 * 512)
                at = self.raid()
                if what != "alone":
                    self.old_btrfs(FIVE)
                self.assertIn(f"a file system (linux_raid_member) at byte {IMAGE_END}" if what == "alone" else "STILL ON THE STICK", self.refused())
                out = self.passes(f"first={FIVE} ", wipe="yes", more="forget_olds\n", funcs=FORGET)
                self.assertIn(f"zeroed 4 bytes at byte {at}", out)
                self.assertNotIn("still sees", out)
                self.assertEqual(self.get(at, 64), bytes(4) + self.get(at + 4, 60))
                self.assertNotEqual(self.get(at + 4, 60), bytes(60), "more than the signature was written")
                self.assertEqual((self.get(32768, len(iso)), self.get(512, len(gpt))), (iso, gpt))
                self.assertEqual(self.get(self.size - 33 * 512, 33 * 512), end)
                self.passes(f"first={FIVE} room={59 * GIB - MIB} new=yes half= olds=0")
        # wipefs fails, or finds nothing: it goes on all the same.
        for body in ("exit 1", "exit 0"):
            self.stick(64 * GIB)
            self.raid()
            (self.bin / "wipefs").unlink()
            exe(self.bin / "wipefs", f"#!/bin/sh\n{body}\n")
            out = self.passes(f"first={FIVE} ", wipe="yes", more="forget_olds\necho ON\n", funcs=FORGET)
            self.assertIn(f"blkid still sees an old signature (linux_raid_member) at byte {FIVE}", out)
            self.assertIn("\nON\n", out)

    def test_no_mark_of_the_images_is_cleared(self):
        # Whatever wipefs names: in the image's partitions, in its tail, across its end, past the stick's.
        self.stick(64 * GIB)
        self.put(512, b"EFI PART" + bytes(24) + (IMAGE_END // 512 + 400).to_bytes(8, "little"))
        tail = IMAGE_END + 401 * 512
        self.put(IMAGE_END - 8, b"i" * (401 * 512 + 16))
        marks = [(IMAGE_END - 8, 4), (IMAGE_END + 8, 8), (tail - 4, 8), (tail, 4), (self.size - 2, 4)]
        rows = "".join(f"0x{at:x},{n},filesystem\n" for at, n in marks) + f"0x{tail + 4:x},4,partition-table\n"
        (self.bin / "wipefs").unlink()
        exe(self.bin / "wipefs", f"#!/bin/sh\ncat <<X\n# offset,length,usage\n{rows}X\n")
        r = self.sh(f"SECTOR=512 total={self.size // 512} last_end={IMAGE_END // 512}\nclear_marks && echo CLEARED\n", funcs=FORGET)
        self.assertIn("CLEARED", r.stdout)
        self.assertEqual(self.get(IMAGE_END - 8, 401 * 512 + 16), b"i" * (401 * 512 + 8) + bytes(4) + b"i" * 4)

    def test_what_cant_be_cleared_stops_it_before_the_table(self):
        for kind in ("read", "write"):
            for m in (0, 1):
                with self.subTest(kind=kind, m=m):
                    self.stick(64 * GIB)
                    self.old_btrfs(IMAGE_END)
                    self.bad_spots(*([IMAGE_END + SB[m]] if kind == "read" else []), write=[IMAGE_END + SB[m]] if kind == "write" else [])
                    r = self.wipe([(IMAGE_END, "btrfs")])
                    self.assertEqual(r.returncode, 1, r.stdout)
                    self.assertIn("STOPPED: can't clear the older backups: the stick ", r.stdout)
                    self.assertIn(f"The stick's partition table is as it was.  {TRY_AGAIN}", r.stdout)
                    # A read error comes before the first write; the first superblock is the last to go.
                    self.assertNotEqual(self.get(IMAGE_END + SB[0]), bytes(4096))
                    self.assertEqual(self.get(IMAGE_END + SB[1]) == bytes(4096), (kind, m) == ("write", 0))

    def test_the_old_ones_are_cleared_before_the_table_is_written(self):
        text = SCRIPT.read_text()
        m = re.search(r"^mkfs_opts=\(.*?^    add_p4\n", text, re.M | re.S)
        self.assertIsNotNone(m, "the step that adds partition 4 moved")
        body = partitions_block()[2] + "add_p4() { echo TABLE; exit 7; }\n" + m.group(0) + "fi\n"
        self.stick(64 * GIB)
        self.old_btrfs(IMAGE_END)
        r = self.sh(body, wipe="yes", funcs=FORGET)
        self.assertEqual((r.returncode, "\nTABLE\n" in r.stdout), (7, True), r.stdout)
        self.assertEqual(self.get(IMAGE_END + SB[0]) + self.get(IMAGE_END + SB[1]), bytes(8192))
        self.old_btrfs(IMAGE_END)
        self.bad_spots(write=[IMAGE_END + SB[1]])
        r = self.sh(body, wipe="yes", funcs=FORGET)
        self.assertEqual((r.returncode, "TABLE" in r.stdout), (1, False), r.stdout)
        # The formatting comes after both.
        self.assertLess(m.end(), text.index('must mkfs.btrfs "${mkfs_opts[@]}"'))

    def test_a_power_cut_at_any_point_leaves_a_stick_that_a_run_can_finish(self):
        # An older one before partition 4's place, one in it, one under the image, and an ext4.
        layouts = {
            "before": (IMAGE_END, lambda: self.old_btrfs(IMAGE_END)),
            "in place": (FIVE, lambda: self.old_btrfs(FIVE)),
            "under": (IMAGE_END - 20 * MIB, lambda: self.old_btrfs(IMAGE_END - 20 * MIB, mirrors=(1, 2))),
            "ext4": (FIVE, lambda: self.put(FIVE + 1024 + 56, b"\x53\xef")),
            "only listed": (IMAGE_END - 200 * MIB, lambda: None),
        }
        for name, (at, make) in layouts.items():
            for cut in range(6):        # after this many writes of forget_olds
                with self.subTest(layout=name, cut=cut):
                    self.stick(300 * GIB)
                    self.bad_spots()
                    make()
                    if name != "ext4":
                        self.old_gpt(at)
                    d = self.t / "faulty/sitecustomize.py"
                    whole = d.read_text()
                    d.write_text(whole + f"""
left = [{cut}]
def cut(fd, data, at):
    if not left[0]:
        os._exit(99)
    left[0] -= 1
    return pwrite(fd, data, at)
os.pwrite = cut
""")
                    r = self.block(wipe="yes", more="forget_olds\n", funcs=FORGET)
                    done = r.returncode == 0
                    d.write_text(whole)
                    # A btrfs that is still found opens as it did: its first superblock goes last.
                    if name in ("before", "in place") and cut and not done and self.get(at + SB[1]) != bytes(4096):
                        self.assertNotEqual(self.get(at + SB[0]), bytes(4096))
                    # Run again without the option: it refuses, or there is nothing left to lose.
                    r = self.block()
                    if r.returncode:
                        self.assertIn("run again with --wipe-old-backups", r.stdout)
                    else:
                        self.assertIn(" olds=0", r.stdout)
                    # With it: always through, and then nothing is found but what the old table says.
                    self.assertIn(" new=yes ", self.passes(f"first={FIVE} ", wipe="yes", more="forget_olds\n", funcs=FORGET))
                    self.old_gpt(FIVE)      # sgdisk's table, at the stick's end too
                    self.passes(f"first={FIVE} room={295 * GIB - MIB} new=yes half= olds=0")
                    # A cut after sgdisk: partition 4 is there, its bytes the stick's.
                    self.stick_p4_from_disk()
                    self.passes(f"first={FIVE} room={295 * GIB - 34 * 512 - MIB} new=no half=nofs olds=0")
                if done:
                    break

    def stick_p4_from_disk(self):
        """The table gets partition 4 at 5 GiB, which holds what the stick holds there."""
        keep = {at: self.get(FIVE + at, 1 << 16) for at in (0, *SB)}
        self.stick(self.size, p4=FIVE)
        for at, data in keep.items():
            self.put(at, data, to=self.t / "p4.img")

    @unittest.skipUnless(SGDISK, "needs sgdisk")
    def test_sgdisk_makes_it_there(self):
        (self.bin / "sgdisk").unlink()
        os.symlink(SGDISK, self.bin / "sgdisk")
        for sector, size, image_end, want in ((512, 64 * GIB, IMAGE_END, FIVE), (512, 64 * GIB, FIVE + 512, FIVE + MIB),
                                              (512, FIVE + 300 * MIB, IMAGE_END, FIVE)):
            with self.subTest(size=size, image_end=image_end):
                self.stick(size, image_end=image_end)
                subprocess.run([SGDISK, "-a", "1", "-n", f"3:{905 * 2048}:{image_end // sector - 1}", str(self.disk)],
                               check=True, capture_output=True)
                out = self.passes(f"first={want} ", more="add_p4 && echo ADDED\n", funcs=("add_p4",))
                self.assertIn("\nADDED\n", out)
                r = subprocess.run([SGDISK, "-i", "4", str(self.disk)], capture_output=True, text=True, check=True)
                self.assertIn(f"First sector: {want // sector} ", r.stdout)
                self.assertIn("Partition name: 'BKOBACKUP'", r.stdout)
                # The room it told isn't more than the partition has.
                room = int(re.search(r"PAST first=\d+ room=(\d+)", out).group(1))
                self.assertLessEqual(room, int(re.search(r"Partition size: (\d+) sectors", r.stdout).group(1)) * sector)

    @unittest.skipUnless(MKFS_BTRFS, "needs mkfs.btrfs")
    def test_the_smallest_partition_takes_a_btrfs(self):
        small = self.t / "small.img"
        with open(small, "wb") as f:
            f.truncate(256 * MIB)
        r = subprocess.run([MKFS_BTRFS, "-L", "BKOBACKUP", "-m", "dup", "-d", "single", str(small)], capture_output=True, text=True)
        self.assertEqual(r.returncode, 0, r.stderr)

    @unittest.skipUnless(MKFS_BTRFS and BLKID_REAL, "needs mkfs.btrfs and util-linux's blkid")
    def test_a_real_btrfs_is_found(self):
        # mkfs.btrfs's own superblocks and the real blkid, at both places; then a tail over the first one.
        small = self.t / "small.img"
        with open(small, "wb") as f:
            f.truncate(300 * MIB)
        subprocess.run([MKFS_BTRFS, "-L", "BKOBACKUP", "-m", "dup", "-d", "single", str(small)], check=True, capture_output=True)
        (self.bin / "blkid").unlink()
        os.symlink(BLKID_REAL, self.bin / "blkid")
        for at in (IMAGE_END, FIVE):
            with self.subTest(at=at):
                self.stick(64 * GIB)
                self.put(at, small.read_bytes())
                why = self.refused()
                self.assertIn(f"at byte {at}, which the stick's partition table no longer lists (was the image", why)
                self.put(at, bytes(128 << 10))
                why = self.refused()
                self.assertIn("can perhaps be read", why)
                self.assertIn("btrfs restore -i -u 1 ", why)
                self.passes(f"first={FIVE} room={59 * GIB - MIB} new=yes half= olds=1", wipe="yes",
                            more="forget_olds\n", funcs=FORGET)
                self.passes(f"first={FIVE} room={59 * GIB - MIB} new=yes half= olds=0")


    @unittest.skipUnless(MKFS_BTRFS and BLKID_REAL, "needs mkfs.btrfs and util-linux's blkid")
    def test_a_real_btrfs_with_a_damaged_first_superblock_isnt_formatted(self):
        small = self.t / "small.img"
        with open(small, "wb") as f:
            f.truncate(300 * MIB)
        subprocess.run([MKFS_BTRFS, "-L", "BKOBACKUP", "-m", "dup", "-d", "single", str(small)], check=True, capture_output=True)
        (self.bin / "blkid").unlink()
        os.symlink(BLKID_REAL, self.bin / "blkid")
        for what, at, data in (("lost", SB[0], bytes(4096)), ("a byte of its checksum", SB[0], b"\xa5\x5a")):
            with self.subTest(what=what):
                self.stick(FIVE + 300 * MIB, p4=FIVE)
                shutil.copyfile(small, self.t / "p4.img")
                self.put(at, data, to=self.t / "p4.img")
                seen = subprocess.run([BLKID_REAL, "-p", "-s", "TYPE", "-o", "value", str(self.t / "p4.img")], capture_output=True, text=True)
                if seen.stdout.strip():     # a blkid that doesn't look at the checksum: no stopped run's either
                    self.assertEqual(seen.stdout.strip(), "btrfs")
                    continue
                self.assertIn("holds a btrfs whose first superblock is damaged", self.refused())

    @unittest.skipUnless(MKFS_BTRFS and BTRFS, "needs btrfs-progs")
    def test_super_recover_repairs_it(self):
        # What half_check offers once the files are copied off: the same bytes as before the damage.
        src = self.t / "files"
        src.mkdir()
        (src / "f").write_bytes(os.urandom(6 * MIB))
        good, cut, out = self.t / "good.img", self.t / "p4.img", self.t / "out"
        with open(good, "wb") as f:
            f.truncate(300 * MIB)
        subprocess.run([MKFS_BTRFS, "-L", "BKOBACKUP", "-m", "dup", "-d", "single", "--rootdir", str(src), str(good)],
                       check=True, capture_output=True)
        for data in (bytes(4096), b"\xa5\x5a"):
            with self.subTest(n=len(data)):
                self.stick(FIVE + 300 * MIB, p4=FIVE)
                self.p4()
                shutil.copyfile(good, cut)
                self.put(SB[0], data, to=cut)
                why = self.refused()
                restore, recover = re.search(r"&& (btrfs restore -u 1 \S+) DIR,", why), re.search(r"repair it: (btrfs rescue super-recover \S+) ", why)
                out.mkdir()
                subprocess.run([BTRFS, *restore.group(1).split()[1:], str(out)], check=True, capture_output=True)
                self.assertEqual((out / "f").read_bytes(), (src / "f").read_bytes())
                shutil.rmtree(out)
                r = subprocess.run([BTRFS, *recover.group(1).split()[1:]], input="y\n", capture_output=True, text=True)
                self.assertEqual(r.returncode, 2, r.stdout + r.stderr)      # its "recovered"
                self.assertEqual(cut.read_bytes(), good.read_bytes())

    @unittest.skipUnless(MKFS_BTRFS and BTRFS, "needs btrfs-progs")
    def test_the_words_match_what_btrfs_restore_brings_back(self):
        # A real btrfs with files, its first MiBs overwritten as by an image's end.
        src = self.t / "files"
        src.mkdir()
        for n in range(4):
            (src / f"f{n}").write_bytes(os.urandom(6 * MIB))
        small = self.t / "small.img"
        with open(small, "wb") as f:
            f.truncate(600 * MIB)
        subprocess.run([MKFS_BTRFS, "-L", "BKOBACKUP", "-m", "dup", "-d", "single", "--rootdir", str(src), str(small)],
                       check=True, capture_output=True)
        for lost in (1, 12, 20, 28, 38, 60):
            with self.subTest(lost=lost):
                cut = self.t / "cut.img"
                shutil.copyfile(small, cut)
                with open(cut, "r+b") as f:
                    f.write(os.urandom(lost * MIB))
                out = self.t / f"out{lost}"
                out.mkdir()
                subprocess.run([BTRFS, "restore", "-i", "-u", "1", str(cut), str(out)], capture_output=True)
                good = sum((out / f.name).is_file() and (out / f.name).read_bytes() == f.read_bytes() for f in src.iterdir())
                self.stick(64 * GIB)
                self.put(IMAGE_END - lost * MIB, cut.read_bytes())
                why = self.refused()
                if os.environ.get("BKO_TEST_SAY"):
                    print(f"lost {lost} MiB: {good} of 4 files; {why}", file=sys.stderr)
                if "can most likely be read" in why:
                    self.assertEqual(good, 4)
                elif "btrfs can't open it any more" in why:
                    self.assertEqual(good, 0)
                else:
                    self.assertIn("can perhaps be read", why)


if __name__ == "__main__":
    unittest.main()
