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
SGDISK = shutil.which("sgdisk", path=os.environ.get("PATH", "") + ":/usr/sbin:/sbin")
MKFS_BTRFS = shutil.which("mkfs.btrfs", path=os.environ.get("PATH", "") + ":/usr/sbin:/sbin")
BLKID_REAL = shutil.which("blkid", path=os.environ.get("PATH", "") + ":/usr/sbin:/sbin") if sys.platform == "linux" else None

BLKID = """#!{python}
# blkid -p [-O OFFSET] -s TYPE|LABEL -o value FILE, for btrfs and ext4.
import os, sys
a = sys.argv[1:]
open("{t}/calls", "a").write("blkid " + " ".join(a) + "\\n")
off = int(a[a.index("-O") + 1]) if "-O" in a else 0
tag, path = a[a.index("-s") + 1], a[-1]
if "-O" not in a:
    path = "{t}/p4." + tag
    if os.path.exists(path):
        print(open(path).read())
        sys.exit(0)
    sys.exit(2)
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

    def put(self, at, data):
        with open(self.disk, "r+b") as f:
            f.seek(at)
            f.write(data)

    def get(self, at, n=4096):
        with open(self.disk, "rb") as f:
            f.seek(at)
            return f.read(n)

    def old_btrfs(self, at, label="BKOBACKUP", used=3 * GIB, mirrors=(0, 1, 2)):
        """The superblocks of a btrfs that starts AT, those of MIRRORS that fit."""
        for m in mirrors:
            if at + SB[m] + 4096 > self.size:
                continue
            sb = bytearray(4096)
            sb[0x30:0x38] = SB[m].to_bytes(8, "little")
            sb[64:72] = b"_BHRfS_M"
            sb[0x78:0x80] = used.to_bytes(8, "little")
            sb[0x12b:0x12b + len(label)] = label.encode()
            self.put(at + SB[m], sb)

    def old_gpt(self, p4, name="BKOBACKUP"):
        """The grown stick's own GPT backup at its end, which lists a partition 4 at P4."""
        ss = self.sector
        head, entries = bytearray(ss), bytearray(128 * 128)
        head[:8] = b"EFI PART"
        table = self.size - ss - len(entries)
        head[72:80] = (table // ss).to_bytes(8, "little")
        head[80:84], head[84:88] = (128).to_bytes(4, "little"), (128).to_bytes(4, "little")
        e = 3 * 128
        entries[e + 32:e + 40] = (p4 // ss).to_bytes(8, "little")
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
{block_funcs}{''.join(function(text, n) for n in funcs)}{body}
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
        # The image's tail over the first superblock; a smaller image's partition 4, up to
        # 64 MiB before the end of this one; and a tail over the superblock at 5 GiB.
        for at in (IMAGE_END, IMAGE_END - 20 * MIB, IMAGE_END - 63 * MIB, FIVE):
            with self.subTest(at=at):
                self.stick(64 * GIB)
                self.old_btrfs(at, mirrors=(1,))
                why = self.refused()
                self.assertIn(f"at byte {at}, which the stick's partition table no longer lists: the image was written", why)
                self.assertRegex(why, r"To copy its files off first \(this writes nothing to the stick\): mkdir -p DIR && "
                                      rf"l=\$\(losetup -r -f --show -o {at} \S+\) && btrfs restore -u 1 \$l DIR, with DIR .* that has 3 GiB free")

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
        self.assertIn("btrfs restore -u 2 ", why)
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
        self.assertIn(f"at byte {FIVE}, which the stick's partition table no longer lists: the image was written", self.refused())

    def test_the_old_table_alone_names_no_backups_that_never_were(self):
        # A first run stopped before the format, then the image again: nothing lost.
        self.stick(64 * GIB)
        self.old_gpt(FIVE)
        self.passes(f"first={FIVE} room={59 * GIB - MIB} new=yes half= olds=0")
        # Another name isn't bko-stick-backup's; what the old table lists is told once.
        self.stick(64 * GIB, image_end=3 * GIB)
        self.old_gpt(IMAGE_END, "DATA")
        self.passes(f"first={FIVE} room={59 * GIB - MIB} new=yes half= olds=0")
        self.stick(64 * GIB)
        self.old_btrfs(FIVE)
        self.old_gpt(FIVE)
        self.assertNotIn("It also holds", self.refused())

    def test_other_file_systems(self):
        for at, place in ((IMAGE_END, "after the image's partitions"), (FIVE, "where partition 4 would go")):
            with self.subTest(at=at):
                self.stick(64 * GIB)
                self.put(at + 1024 + 56, b"\x53\xef")
                self.assertIn(f"the stick holds a ext4 filesystem at byte {at}, {place}.  This won't format over it.", self.refused())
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

    # ---- after --wipe-old-backups -------------------------------------------------

    def test_wiped_backups_arent_found_again(self):
        # Partition 4 starts past an older one's superblocks, so mkfs.btrfs leaves those.
        self.stick(300 * GIB)
        self.old_btrfs(IMAGE_END)
        self.old_btrfs(IMAGE_END - 20 * MIB, mirrors=(0, 1))    # its first one: the image's bytes now
        under = self.get(IMAGE_END - 20 * MIB + SB[0])
        self.passes(f"first={FIVE} room={295 * GIB - MIB} new=yes half= olds=2", wipe="yes",
                    more="must forget_olds\n", funcs=("forget_olds",))
        for m in SB:
            self.assertEqual(self.get(IMAGE_END + m), bytes(4096))
        self.assertEqual(self.get(IMAGE_END - 20 * MIB + SB[0]), under, "a byte of the image's partitions was written")
        self.passes(f"first={FIVE} room={295 * GIB - MIB} new=yes half= olds=0")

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
                self.assertIn("btrfs restore -u 1 ", self.refused())
                self.passes(f"first={FIVE} room={59 * GIB - MIB} new=yes half= olds=1", wipe="yes",
                            more="must forget_olds\n", funcs=("forget_olds",))
                self.passes(f"first={FIVE} room={59 * GIB - MIB} new=yes half= olds=0")


if __name__ == "__main__":
    unittest.main()
