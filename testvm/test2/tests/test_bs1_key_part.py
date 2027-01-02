"""bs1-key-part, as backshot1 sends it to the rescue stick: the real sfdisk and
mkfs.xfs on sparse files that stand in for the stick and its partition 5, the
kernel's part (sysfs, partx, lsblk, blkid's probing) faked."""
import os
import re
import shutil
import subprocess
import tempfile
import unittest
from pathlib import Path

BS1 = Path(__file__).resolve().parents[2] / "realworld/backshot1"
PATH = f"{os.environ['PATH']}:/usr/sbin:/sbin"
SFDISK, MKFS, XFS_DB = (shutil.which(x, path=PATH) for x in ("sfdisk", "mkfs.xfs", "xfs_db"))
LTS = Path("/usr/share/xfsprogs/mkfs/lts_5.10.conf")
SERIAL = "STICK1"
MIB = 2048      # sectors

HEAD = """label: gpt
label-id: 4EBD2890-9F01-42DF-81A6-187E8A8286E6
unit: sectors
first-lba: 64
last-lba: {last}
table-length: 248
sector-size: 512

start=          64, size=     1944496, type=EBD0A0A2-B9E5-4433-87C0-68B6B72699C7, uuid=4EBD2890-9F01-42DF-81A7-187E8A8286E6, name="ISO9660", attrs="RequiredPartition GUID:60"
start=     1944560, size=       10296, type=C12A7328-F81F-11D2-BA4B-00A0C93EC93B, uuid=4EBD2890-9F01-42DF-81A4-187E8A8286E6, name="Appended2"
start=     1954856, size=      524288, type=EBD0A0A2-B9E5-4433-87C0-68B6B72699C7, uuid=4EBD2890-9F01-42DF-81A5-187E8A8286E6, name="Appended3"
"""
P4 = 'start={}, size={}, type=0FC63DAF-8483-4772-8E79-3D69D8477DE4, uuid=59DB0526-51FE-4E2C-8F77-938A0648C0CD, name="bko-backups"\n'
# The sticks' real tables, 2026-12-31: last sector, partition 4's start and size.
A100 = (243404736, 33554432, 209850305)
X13 = (245759936, 2508800, 242200576)


def exe(path, text):
    path.write_text(text)
    path.chmod(0o755)


@unittest.skipUnless(SFDISK and MKFS and XFS_DB and LTS.exists(), "needs sfdisk and xfsprogs")
class KeyPart(unittest.TestCase):
    def setUp(self):
        self.t = Path(tempfile.mkdtemp(prefix="bs1-keypart-"))
        self.addCleanup(shutil.rmtree, self.t, True)
        self.root, self.bin = self.t / "root", self.t / "bin"
        self.sys = self.root / "sys/block/disk"
        for d in (self.bin, self.sys, self.root / "cdrom/.disk", self.root / "run", self.root / "usr/share/xfsprogs/mkfs"):
            d.mkdir(parents=True)
        (self.root / "cdrom/.disk/backotter.json").write_text("{}")
        shutil.copy(LTS, self.root / "usr/share/xfsprogs/mkfs/lts_5.10.conf")
        self.disk, self.p5 = self.t / "disk", self.t / "p5.img"
        exe(self.bin / "lsblk", '#!/bin/sh\ncat "$T/lsblk"\n')
        (self.t / "lsblk").write_text(f"{self.disk} {SERIAL} disk usb\n/dev/nvme0n1 INTERNAL disk nvme\n")
        # blkid: -p, T/tags's "DEVICE TAG VALUE" (partition 5's by its image); -t, every device so labelled.
        exe(self.bin / "blkid", """#!/bin/bash
for x; do :; done
case $* in
*' -t LABEL='*) awk -v l="${x#LABEL=}" '$2 == "LABEL" && $3 == l { print $1 }' "$T/tags"
    [ "$(head -c 4 "$T/p5.img" 2>/dev/null)" != XFSB ] || echo /dev/disk5 ;;
*) tag=$5
    if [ "$x" = /dev/disk5 ]; then
        [ "$(head -c 4 "$T/p5.img" 2>/dev/null)" = XFSB ] || exit 2
        [ "$tag" = TYPE ] && echo xfs || dd if="$T/p5.img" bs=1 skip=108 count=12 status=none | tr -d '\\0'
    else awk -v d="$x" -v t="$tag" '$1 == d && $2 == t { print $3 }' "$T/tags"; fi ;;
esac
""")
        (self.t / "tags").write_text("/dev/disk1 LABEL Ubuntu\n/dev/disk3 LABEL BACKOTTER\n/dev/disk4 LABEL bs1-a100\n/dev/disk4 TYPE ext4\n")
        exe(self.bin / "blockdev", '#!/bin/sh\n[ "$1" != --getss ] || echo 512\n')
        exe(self.bin / "udevadm", "#!/bin/sh\n")
        exe(self.bin / "partx", f"""#!/bin/bash
echo "partx $*" >>"$T/log"
[ ! -e "$T/partx-fails" ] || exit 1
l=$({SFDISK} -d "$T/disk" | grep '^[^ ]*disk5 :')
mkdir -p "{self.sys}/disk5"; echo 5 >"{self.sys}/disk5/partition"
sed 's/.*start= *//; s/,.*//' <<<"$l" >"{self.sys}/disk5/start"
sed 's/.*size= *//; s/,.*//' <<<"$l" >"{self.sys}/disk5/size"
""")
        exe(self.bin / "mkfs.xfs", f"""#!/bin/bash
echo "mkfs.xfs $*" >>"$T/log"
[ ! -e "$T/mkfs-fails" ] || exit 1
[ "${{@: -1}}" = /dev/disk5 ] || exit 9
truncate -s "$(($(cat "{self.sys}/disk5/size") * 512))" "$T/p5.img"
exec {MKFS} "${{@:1:$#-1}}" "$T/p5.img"
""")
        # Direct I/O isn't every file system's: the same dd without it.
        exe(self.bin / "dd", f'#!/bin/bash\nexec {shutil.which("dd")} "${{@/#[io]flag=direct/bs=512}}"\n')

    def stick(self, last, start, size, extra=""):
        with open(self.disk, "wb") as f:
            f.truncate((last + 64) * 512)
        r = subprocess.run([SFDISK, "-q", str(self.disk)], input=HEAD.format(last=last) + P4.format(start, size) + extra,
                           capture_output=True, text=True)
        self.assertEqual(r.returncode, 0, r.stderr)
        # The image's hybrid MBR, which sfdisk would replace.
        with open(self.disk, "r+b") as f:
            f.write(bytes(i % 251 for i in range(440)))
            f.seek(462)     # a second entry beside the protective one: active, type 0
            f.write(b"\x80\0\0\0\0\0\0\0\0\0\0\0\1\0\0\0")
        self.s0 = self.sector0()
        for n in range(1, 5 + bool(extra)):
            (self.sys / f"disk{n}").mkdir(exist_ok=True)
            (self.sys / f"disk{n}/partition").write_text(f"{n}\n")

    def go(self, word="make", serial=SERIAL, own="bs1-a100"):
        return subprocess.run(["sh", "-s", "--", word, serial, own], input=(BS1 / "bs1-key-part").read_text(), capture_output=True,
                              text=True, timeout=60, env={"PATH": f"{self.bin}:{PATH}", "T": str(self.t), "BS1_KEY_PART_ROOT": str(self.root)})

    def parts(self):
        out = subprocess.run([SFDISK, "-d", str(self.disk)], capture_output=True, text=True).stdout
        return out.split("\n\n", 1)[0], [re.sub(r" +", " ", x) for x in out.splitlines() if x.startswith("/")]

    def log(self):
        p = self.t / "log"
        return p.read_text().splitlines() if p.exists() else []

    def sector0(self):
        with open(self.disk, "rb") as f:
            return f.read(512)

    def test_both_sticks(self):
        """a100's: before its partition 4, which starts at 16 GiB; x13's: in what
        its partition 4 leaves at the stick's end."""
        for table, want in ((A100, 33554432 - 512 * MIB), (X13, 2508800 + 242200576)):
            with self.subTest(table=table):
                self.stick(*table)
                shutil.rmtree(self.sys / "disk5", True)
                self.p5.unlink(missing_ok=True)
                head, before = self.parts()
                r = self.go("plan")
                self.assertEqual(r.returncode, 0, r.stderr)
                self.assertIn(f"KEY_START={want}\nKEY_SECTORS={512 * MIB}\n", r.stdout)
                self.assertEqual((self.parts(), self.sector0(), self.log()), ((head, before), self.s0, []))
                r = self.go()
                self.assertEqual(r.returncode, 0, r.stderr)
                self.assertTrue(r.stdout.endswith(f"KEY_START={want}\nKEY_SECTORS={512 * MIB}\nKEY_PART=/dev/disk5\n"), r.stdout)
                self.assertIn("T label: gpt\n", r.stdout)
                head2, after = self.parts()
                self.assertEqual((head2, after[:4]), (head, before))
                self.assertEqual(len(after), 5)
                self.assertIn(f"start= {want}, size= {512 * MIB}, type=0FC63DAF-8483-4772-8E79-3D69D8477DE4", after[4])
                self.assertIn('name="bs1-key"', after[4])
                self.assertEqual(self.sector0(), self.s0)
                v = subprocess.run([XFS_DB, "-r", "-c", "version", "-c", "label", str(self.p5)], capture_output=True, text=True).stdout
                self.assertIn('label = "mybig512"', v)
                for new in ("BIGTIME", "NREXT64", "INOBTCNT", "PARENT", "EXCHANGE", "METADIR"):
                    self.assertNotIn(new, v)
                # Again: nothing is made twice.
                n = self.log()
                r = self.go()
                self.assertEqual(r.returncode, 0, r.stderr)
                self.assertTrue(r.stdout.endswith("KEY_PART=/dev/disk5\n"))
                self.assertEqual((self.log(), self.parts()), (n, (head2, after)))
                (self.t / "log").unlink()

    def test_goes_on_from_where_it_stopped(self):
        self.stick(*A100)
        for stop in ("partx-fails", "mkfs-fails"):
            (self.t / stop).touch()
            self.assertEqual(self.go().returncode, 1)
            (self.t / stop).unlink()
        after = self.parts()
        r = self.go()
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(self.parts(), after)
        self.assertEqual(len(after[1]), 5)

    def refused(self, why, **kw):
        before = self.parts(), self.sector0()
        r = self.go(**kw)
        self.assertEqual(r.returncode, 4, r.stdout + r.stderr)
        self.assertIn(why, r.stderr)
        self.assertEqual(((self.parts(), self.sector0()), self.log()), (before, []))

    def test_refused(self):
        self.stick(*A100)
        tags = (self.t / "tags").read_text()
        self.refused("no USB disk has serial OTHER", serial="OTHER")
        self.refused("no USB disk has serial INTERNAL", serial="INTERNAL")
        self.refused("isn't labelled bs1-x13", own="bs1-x13")
        (self.t / "tags").write_text(tags.replace("bs1-a100", "mybig512"))
        self.refused("drive-label own first")
        (self.t / "tags").write_text(tags.replace("BACKOTTER", "X"))
        self.refused("not a rescue stick")
        (self.t / "tags").write_text(tags + "/dev/sdz1 LABEL mybig512\n")
        self.refused("/dev/sdz1 is labelled mybig512 already")
        (self.t / "tags").write_text(tags)
        (self.root / "usr/share/xfsprogs/mkfs/lts_5.10.conf").rename(self.t / "conf")
        self.refused("may be too new")
        (self.t / "conf").rename(self.root / "usr/share/xfsprogs/mkfs/lts_5.10.conf")
        (self.root / "cdrom/.disk/backotter.json").unlink()
        self.refused("isn't the rescue stick's system")

    def test_no_room(self):
        self.stick(A100[0], 2480128, A100[0] - 2480128 - 511 * MIB)
        self.refused("no 512 MiB of free space")

    def test_anothers_partition_5(self):
        last, start, size = X13
        self.stick(last, start, size, f'start={start + size}, size={512 * MIB}, name="bs1-d7-key"\n')
        self.refused("isn't the key's: 5 \"bs1-d7-key\"")


if __name__ == "__main__":
    unittest.main()
